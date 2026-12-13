//! Pairing a shared terminal by comparing numbers (段階 3 A1, design §5.4).
//!
//! A terminal asks for a pairing with a commitment to its nonce
//! (`POST /api/v1/pairings`), receives the server's nonce, then reveals its
//! nonce. The server checks the commitment against its own certificate's
//! fingerprint and shows the number both sides compute
//! ([`pairing_number`]). The terminal is registered only when the server's
//! operator approved **and** the terminal's user confirmed the number,
//! whichever comes first; the key is issued only then.
//!
//! [`Pairings`] keeps the requests in memory and takes the time as an
//! argument, as [`crate::terminals::Registry`] does, so the tests drive a
//! fake clock. [`Desk`] joins it with the terminal log
//! ([`crate::terminal_log`]) and the registry.

use std::collections::HashMap;
use std::fmt;
use std::net::IpAddr;
use std::time::{Duration, Instant};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::{ErrorCode, ServerError};
use crate::ids::{PairingId, ServiceId, TerminalId};
use crate::terminal_log::{LogKind, LogRow, Registration, TerminalBook};
use crate::terminals::{constant_time_eq, hex, random, sha256, valid_name, Registry, TerminalKey};

/// The protocol version of the pairing routes and of [`pairing_number`].
pub const PAIRING_PROTO: u32 = 1;
/// How long a pairing waits, counted from its request; approving and
/// confirming do not extend it (design §5.4.1 の 3).
pub const PAIRING_LIFETIME: Duration = Duration::from_secs(120);
/// How long a finished pairing stays readable (a registered one: its key)
/// before it is dropped (design §5.4.3).
pub const PAIRING_RETENTION: Duration = Duration::from_secs(30);
/// Finished pairings of one address (refused, expired, cancelled, mismatch,
/// superseded) within [`PAIRING_LOCKOUT_WINDOW`] that lock it out
/// (未決 5.4.11 の 5, the recommended values).
pub const PAIRING_LOCKOUT_FAILURES: usize = 3;
pub const PAIRING_LOCKOUT_WINDOW: Duration = Duration::from_secs(10 * 60);
/// How long a locked-out address may not ask.
pub const PAIRING_LOCKOUT: Duration = Duration::from_secs(5 * 60);
/// Open pairings of the whole server; more are `pairing_busy`.
pub const MAX_OPEN_PAIRINGS: usize = 8;
/// The fingerprint both sides use on the loopback route, which has no
/// certificate (未決 5.4.11 の 7: allowed).
pub const LOOPBACK_FINGERPRINT: [u8; 32] = [0; 32];

const COMMIT_LABEL: &[u8] = b"temp-scada pairing commit v1";
const NUMBER_LABEL: &[u8] = b"temp-scada pairing v1";

/// `SHA-256("temp-scada pairing commit v1" ‖ 0x00 ‖ fp ‖ Nt)` (design
/// §5.4.3).
pub fn pairing_commitment(fingerprint: &[u8; 32], terminal_nonce: &[u8; 32]) -> [u8; 32] {
    let mut input = Vec::with_capacity(COMMIT_LABEL.len() + 1 + 64);
    input.extend_from_slice(COMMIT_LABEL);
    input.push(0);
    input.extend_from_slice(fingerprint);
    input.extend_from_slice(terminal_nonce);
    sha256(&input)
}

/// The number both sides show (design §5.4.3): `u64be(h[0..8]) mod 10^6`
/// of `h = SHA-256("temp-scada pairing v1" ‖ 0x00 ‖ fp ‖ serviceId ‖
/// pairingId ‖ u16be(len(name)) ‖ name ‖ Nt ‖ Ns)`. `name` is the trimmed
/// name the server registers.
pub fn pairing_number(
    fingerprint: &[u8; 32],
    service_id: ServiceId,
    pairing_id: PairingId,
    name: &str,
    terminal_nonce: &[u8; 32],
    server_nonce: &[u8; 32],
) -> u32 {
    let name = name.as_bytes();
    let mut input = Vec::with_capacity(NUMBER_LABEL.len() + 1 + 32 + 32 + 2 + name.len() + 64);
    input.extend_from_slice(NUMBER_LABEL);
    input.push(0);
    input.extend_from_slice(fingerprint);
    input.extend_from_slice(service_id.as_uuid().as_bytes());
    input.extend_from_slice(pairing_id.as_uuid().as_bytes());
    // A name is at most 64 characters (256 bytes).
    input.extend_from_slice(&u16::try_from(name.len()).unwrap_or(u16::MAX).to_be_bytes());
    input.extend_from_slice(name);
    input.extend_from_slice(terminal_nonce);
    input.extend_from_slice(server_nonce);
    let h = sha256(&input);
    let mut first = [0u8; 8];
    first.copy_from_slice(&h[..8]);
    // The remainder is below 10^6.
    u32::try_from(u64::from_be_bytes(first) % 1_000_000).unwrap_or(0)
}

/// The 6 digits of a number, zeros in front (`"012345"`). The screens show
/// them in two groups of 3.
pub fn format_pairing_number(number: u32) -> String {
    format!("{number:06}")
}

/// 32 bytes as 64 hex digits: a nonce, a commitment.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PairingBytes(pub [u8; 32]);

impl fmt::Debug for PairingBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&hex(&self.0))
    }
}

impl Serialize for PairingBytes {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&hex(&self.0))
    }
}

impl<'de> Deserialize<'de> for PairingBytes {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        parse_hex32(&text)
            .map(Self)
            .ok_or_else(|| serde::de::Error::custom("expected 64 hexadecimal digits"))
    }
}

fn parse_hex32(text: &str) -> Option<[u8; 32]> {
    let digits = text.as_bytes();
    if digits.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, pair) in digits.chunks(2).enumerate() {
        let high = char::from(pair[0]).to_digit(16)?;
        let low = char::from(pair[1]).to_digit(16)?;
        out[i] = u8::try_from(high * 16 + low).ok()?;
    }
    Some(out)
}

/// The secret of one pairing (`Authorization: Pairing <token>`): only the
/// terminal that asked reads its state and acts on it. The server keeps its
/// SHA-256 only.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PairingToken(String);

impl PairingToken {
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for PairingToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PairingToken(..)")
    }
}

/// `POST /api/v1/pairings`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PairingStart {
    pub proto: u32,
    pub terminal_name: String,
    /// [`pairing_commitment`] of the terminal's nonce.
    pub commitment: PairingBytes,
}

/// The answer to [`PairingStart`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingStarted {
    pub pairing_id: PairingId,
    pub pairing_token: PairingToken,
    pub server_nonce: PairingBytes,
    pub service_id: ServiceId,
    /// As the mDNS TXT `name` (the computer's name, else `scada-server`).
    pub server_name: String,
    pub expires_in_secs: u64,
}

/// `POST /api/v1/pairings/{pairingId}/reveal`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PairingReveal {
    pub terminal_nonce: PairingBytes,
}

/// The state of a pairing (design §5.4.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PairingState {
    AwaitingReveal,
    AwaitingApproval,
    Approved,
    Registered,
    Refused,
    Expired,
    Cancelled,
    Mismatch,
    Superseded,
    Failed,
}

impl PairingState {
    /// Not finished: counted by the limits and shown while revealed.
    pub fn is_open(self) -> bool {
        matches!(
            self,
            Self::AwaitingReveal | Self::AwaitingApproval | Self::Approved
        )
    }
}

/// What the terminal reads (`GET /api/v1/pairings/{pairingId}`, and the
/// answer of reveal, confirm and cancel). The key only when `registered`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingStatus {
    pub state: PairingState,
    pub terminal_confirmed: bool,
    pub seconds_left: u64,
    /// Why a `failed` pairing failed (`record_failed`, `storage_failed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<ErrorCode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_id: Option<TerminalId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_key: Option<TerminalKey>,
}

/// A revealed pairing as the server's terminal lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingPairing {
    pub pairing_id: PairingId,
    pub terminal_name: String,
    /// The TCP peer (`127.0.0.1` on loopback).
    pub peer: IpAddr,
    /// [`format_pairing_number`].
    pub number: String,
    pub state: PairingState,
    pub terminal_confirmed: bool,
    pub seconds_left: u64,
    /// An active terminal is registered with the same name (an old
    /// registration to revoke when the terminal was rebuilt, §5.4.7).
    pub name_registered: bool,
}

/// The listener a pairing request came in on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PairingRoute {
    /// Plain HTTP on loopback: the peer is this computer.
    Loopback,
    /// HTTPS on the LAN, with the TCP peer's address.
    Lan(IpAddr),
    Browser(IpAddr),
}

/// Where a pairing request came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Peer {
    pub browser: bool,
    pub addr: IpAddr,
    /// The server's certificate fingerprint on this route
    /// ([`LOOPBACK_FINGERPRINT`] on loopback).
    pub fingerprint: [u8; 32],
}

#[derive(Debug)]
struct Entry {
    id: PairingId,
    token_hash: [u8; 32],
    peer: Peer,
    service_id: ServiceId,
    name: String,
    commitment: [u8; 32],
    server_nonce: [u8; 32],
    created: Instant,
    state: PairingState,
    terminal_confirmed: bool,
    number: Option<u32>,
    ended: Option<Instant>,
    reason: Option<ErrorCode>,
    issued: Option<(TerminalId, TerminalKey)>,
}

impl Entry {
    fn deadline(&self) -> Instant {
        self.created + PAIRING_LIFETIME
    }

    fn seconds_left(&self, now: Instant) -> u64 {
        if !self.state.is_open() {
            return 0;
        }
        let left = self.deadline().saturating_duration_since(now);
        left.as_secs() + u64::from(left.subsec_nanos() > 0)
    }

    fn status(&self, now: Instant) -> PairingStatus {
        let issued = self
            .issued
            .as_ref()
            .filter(|_| self.state == PairingState::Registered);
        PairingStatus {
            state: self.state,
            terminal_confirmed: self.terminal_confirmed,
            seconds_left: self.seconds_left(now),
            reason: self.reason,
            terminal_id: issued.map(|(id, _)| *id),
            terminal_key: issued.map(|(_, key)| key.clone()),
        }
    }

    fn row(&self, kind: LogKind) -> LogRow {
        LogRow {
            pairing_id: Some(self.id),
            terminal_name: Some(self.name.clone()),
            peer: Some(self.peer.addr.to_string()),
            number: self.number.map(format_pairing_number),
            ..LogRow::new(kind)
        }
    }

    fn registration(&self) -> Registration {
        Registration {
            pairing_id: self.id,
            browser: self.peer.browser,
            name: self.name.clone(),
            peer: self.peer.addr.to_string(),
            number: self.number.map(format_pairing_number).unwrap_or_default(),
        }
    }

    /// The error of acting on a finished pairing.
    fn finished_error(&self) -> ServerError {
        let (code, message) = match self.state {
            PairingState::Expired => (ErrorCode::PairingExpired, "the pairing has expired"),
            PairingState::Refused => (ErrorCode::PairingRefused, "the server refused the pairing"),
            PairingState::Mismatch => (
                ErrorCode::PairingMismatch,
                "the commitment did not match the server's certificate",
            ),
            PairingState::Cancelled => (ErrorCode::PairingUnknown, "the pairing was cancelled"),
            PairingState::Superseded => (
                ErrorCode::PairingUnknown,
                "a newer pairing from the same address replaced this one",
            ),
            PairingState::Failed => (
                self.reason.unwrap_or(ErrorCode::Internal),
                "the registration could not be completed",
            ),
            _ => (ErrorCode::InvalidRequest, "the pairing is not in that step"),
        };
        ServerError::new(code, message)
    }
}

#[derive(Debug, Default)]
struct PeerRecord {
    failures: Vec<Instant>,
    locked_until: Option<Instant>,
}

/// What a terminal is told when it starts a pairing.
#[derive(Debug)]
pub(crate) struct Started {
    pub id: PairingId,
    pub token: PairingToken,
    pub server_nonce: [u8; 32],
}

/// The pairings in memory (design §5.4.4: they end with the server).
#[derive(Debug, Default)]
pub(crate) struct Pairings {
    entries: Vec<Entry>,
    peers: HashMap<IpAddr, PeerRecord>,
    /// Rows for the terminal log, taken by [`Desk`].
    notes: Vec<LogRow>,
}

impl Pairings {
    /// Expires the open pairings past their 2 minutes and drops the
    /// finished ones past their retention.
    pub(crate) fn sweep(&mut self, now: Instant) {
        let mut expired = Vec::new();
        for entry in &mut self.entries {
            if entry.state.is_open() && now >= entry.deadline() {
                entry.state = PairingState::Expired;
                entry.ended = Some(now);
                expired.push((entry.peer.addr, entry.row(LogKind::PairingExpired)));
            }
        }
        for (addr, row) in expired {
            self.notes.push(row);
            self.fail(addr, now);
        }
        self.entries.retain(|entry| {
            entry
                .ended
                .is_none_or(|ended| now < ended + PAIRING_RETENTION)
        });
        self.peers.retain(|_, record| {
            record
                .failures
                .retain(|t| now.saturating_duration_since(*t) < PAIRING_LOCKOUT_WINDOW);
            !record.failures.is_empty() || record.locked_until.is_some_and(|t| now < t)
        });
    }

    /// The next moment [`Self::sweep`] changes something.
    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        self.entries
            .iter()
            .map(|entry| match entry.ended {
                Some(ended) => ended + PAIRING_RETENTION,
                None => entry.deadline(),
            })
            .min()
    }

    pub(crate) fn take_notes(&mut self) -> Vec<LogRow> {
        std::mem::take(&mut self.notes)
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.peers.clear();
    }

    /// Counts a finished pairing against its address; the third within the
    /// window locks the address out.
    fn fail(&mut self, addr: IpAddr, now: Instant) {
        let record = self.peers.entry(addr).or_default();
        record
            .failures
            .retain(|t| now.saturating_duration_since(*t) < PAIRING_LOCKOUT_WINDOW);
        record.failures.push(now);
        if record.failures.len() >= PAIRING_LOCKOUT_FAILURES {
            record.failures.clear();
            record.locked_until = Some(now + PAIRING_LOCKOUT);
            self.notes.push(LogRow {
                peer: Some(addr.to_string()),
                ..LogRow::new(LogKind::PairingLocked)
            });
        }
    }

    fn locked(&self, addr: IpAddr, now: Instant) -> Result<(), ServerError> {
        let Some(until) = self
            .peers
            .get(&addr)
            .and_then(|record| record.locked_until)
            .filter(|until| now < *until)
        else {
            return Ok(());
        };
        let left = until.saturating_duration_since(now);
        let secs = left.as_secs() + u64::from(left.subsec_nanos() > 0);
        let mut error = ServerError::new(
            ErrorCode::PairingLocked,
            format!(
                "too many pairings from this address ended unregistered; ask again in {secs} s"
            ),
        );
        error.retry_after_secs = Some(secs);
        Err(error)
    }

    pub(crate) fn start(
        &mut self,
        peer: Peer,
        service_id: ServiceId,
        request: &PairingStart,
        now: Instant,
    ) -> Result<Started, ServerError> {
        self.sweep(now);
        if request.proto != PAIRING_PROTO {
            return Err(ServerError::new(
                ErrorCode::InvalidRequest,
                format!("the pairing protocol {} is not supported", request.proto),
            ));
        }
        let name = valid_name(&request.terminal_name)?;
        self.locked(peer.addr, now)?;
        let others = self
            .entries
            .iter()
            .filter(|entry| entry.state.is_open() && entry.peer.addr != peer.addr)
            .count();
        if others >= MAX_OPEN_PAIRINGS {
            return Err(ServerError::new(
                ErrorCode::PairingBusy,
                "the server holds as many open pairings as it takes; ask again later",
            ));
        }
        // One open pairing per address (未決 5.4.11 の 1: the newer one
        // wins, and the older one counts towards the lockout).
        let mut superseded = Vec::new();
        for entry in &mut self.entries {
            if entry.state.is_open() && entry.peer.addr == peer.addr {
                entry.state = PairingState::Superseded;
                entry.ended = Some(now);
                superseded.push(entry.row(LogKind::PairingSuperseded));
            }
        }
        for row in superseded {
            self.notes.push(row);
            self.fail(peer.addr, now);
        }
        self.locked(peer.addr, now)?;

        let mut token = [0u8; 32];
        random(&mut token)?;
        let token = hex(&token);
        let mut server_nonce = [0u8; 32];
        random(&mut server_nonce)?;
        let id = PairingId::generate();
        self.entries.push(Entry {
            id,
            token_hash: sha256(token.as_bytes()),
            peer,
            service_id,
            name,
            commitment: request.commitment.0,
            server_nonce,
            created: now,
            state: PairingState::AwaitingReveal,
            terminal_confirmed: false,
            number: None,
            ended: None,
            reason: None,
            issued: None,
        });
        Ok(Started {
            id,
            token: PairingToken(token),
            server_nonce,
        })
    }

    fn find(&self, id: PairingId) -> Result<usize, ServerError> {
        self.entries
            .iter()
            .position(|entry| entry.id == id)
            .ok_or_else(unknown_pairing)
    }

    /// The pairing `id` when `token` is its token. Every wrong answer is
    /// the same `pairing_unknown`.
    fn authorized(&self, id: PairingId, token: &str) -> Result<usize, ServerError> {
        let index = self.find(id)?;
        let offered = sha256(token.as_bytes());
        if !constant_time_eq(&offered, &self.entries[index].token_hash) {
            return Err(unknown_pairing());
        }
        Ok(index)
    }

    pub(crate) fn reveal(
        &mut self,
        id: PairingId,
        token: &str,
        terminal_nonce: &[u8; 32],
        now: Instant,
    ) -> Result<PairingStatus, ServerError> {
        self.sweep(now);
        let index = self.authorized(id, token)?;
        let entry = &mut self.entries[index];
        if entry.state != PairingState::AwaitingReveal {
            return Err(entry.finished_error());
        }
        let expected = pairing_commitment(&entry.peer.fingerprint, terminal_nonce);
        if !constant_time_eq(&expected, &entry.commitment) {
            entry.state = PairingState::Mismatch;
            entry.ended = Some(now);
            let (addr, row) = (entry.peer.addr, entry.row(LogKind::PairingMismatch));
            let status = entry.status(now);
            self.notes.push(row);
            self.fail(addr, now);
            return Ok(status);
        }
        entry.number = Some(pairing_number(
            &entry.peer.fingerprint,
            entry.service_id,
            entry.id,
            &entry.name,
            terminal_nonce,
            &entry.server_nonce,
        ));
        entry.state = PairingState::AwaitingApproval;
        Ok(entry.status(now))
    }

    pub(crate) fn status(
        &mut self,
        id: PairingId,
        token: &str,
        now: Instant,
    ) -> Result<PairingStatus, ServerError> {
        self.sweep(now);
        let index = self.authorized(id, token)?;
        Ok(self.entries[index].status(now))
    }

    /// The terminal's user saw the same number. The registration to make
    /// when the server's operator has approved already.
    pub(crate) fn confirm(
        &mut self,
        id: PairingId,
        token: &str,
        now: Instant,
    ) -> Result<Option<Registration>, ServerError> {
        self.sweep(now);
        let index = self.authorized(id, token)?;
        let entry = &mut self.entries[index];
        match entry.state {
            PairingState::AwaitingApproval => {
                entry.terminal_confirmed = true;
                Ok(None)
            }
            PairingState::Approved => {
                entry.terminal_confirmed = true;
                Ok(Some(entry.registration()))
            }
            PairingState::Registered => Ok(None),
            _ => Err(entry.finished_error()),
        }
    }

    /// The server's operator approved. The registration to make when the
    /// terminal has confirmed already.
    pub(crate) fn approve(
        &mut self,
        id: PairingId,
        now: Instant,
    ) -> Result<Option<Registration>, ServerError> {
        self.sweep(now);
        let index = self.find(id)?;
        let entry = &mut self.entries[index];
        match entry.state {
            PairingState::AwaitingApproval => {
                entry.state = PairingState::Approved;
                let row = entry.row(LogKind::PairingApproved);
                let registration = entry.terminal_confirmed.then(|| entry.registration());
                self.notes.push(row);
                Ok(registration)
            }
            PairingState::Approved | PairingState::Registered => Ok(None),
            _ => Err(entry.finished_error()),
        }
    }

    pub(crate) fn refuse(&mut self, id: PairingId, now: Instant) -> Result<(), ServerError> {
        self.sweep(now);
        let index = self.find(id)?;
        let entry = &mut self.entries[index];
        match entry.state {
            PairingState::AwaitingApproval | PairingState::Approved => {
                entry.state = PairingState::Refused;
                entry.ended = Some(now);
                let (addr, row) = (entry.peer.addr, entry.row(LogKind::PairingRefused));
                self.notes.push(row);
                self.fail(addr, now);
                Ok(())
            }
            PairingState::Refused => Ok(()),
            _ => Err(entry.finished_error()),
        }
    }

    pub(crate) fn cancel(
        &mut self,
        id: PairingId,
        token: &str,
        now: Instant,
    ) -> Result<PairingStatus, ServerError> {
        self.sweep(now);
        let index = self.authorized(id, token)?;
        let entry = &mut self.entries[index];
        if entry.state.is_open() {
            entry.state = PairingState::Cancelled;
            entry.ended = Some(now);
            let (addr, row) = (entry.peer.addr, entry.row(LogKind::PairingCancelled));
            let status = entry.status(now);
            self.notes.push(row);
            self.fail(addr, now);
            return Ok(status);
        }
        Ok(entry.status(now))
    }

    /// The outcome of the registration a confirm or an approval asked for.
    pub(crate) fn finish(
        &mut self,
        id: PairingId,
        outcome: &Result<(TerminalId, TerminalKey), ServerError>,
        now: Instant,
    ) {
        let Ok(index) = self.find(id) else { return };
        let entry = &mut self.entries[index];
        entry.ended = Some(now);
        match outcome {
            Ok(issued) => {
                entry.state = PairingState::Registered;
                entry.issued = Some(issued.clone());
                let addr = entry.peer.addr;
                // A registration starts the count again (design §5.4.4).
                if let Some(record) = self.peers.get_mut(&addr) {
                    record.failures.clear();
                }
            }
            Err(error) => {
                entry.state = PairingState::Failed;
                entry.reason = Some(error.code);
            }
        }
    }

    /// The revealed pairings, for the server's terminal.
    pub(crate) fn list(&mut self, now: Instant, registry: &Registry) -> Vec<PendingPairing> {
        self.sweep(now);
        self.entries
            .iter()
            .filter(|entry| {
                matches!(
                    entry.state,
                    PairingState::AwaitingApproval | PairingState::Approved
                )
            })
            .map(|entry| PendingPairing {
                pairing_id: entry.id,
                terminal_name: entry.name.clone(),
                peer: entry.peer.addr,
                number: entry.number.map(format_pairing_number).unwrap_or_default(),
                state: entry.state,
                terminal_confirmed: entry.terminal_confirmed,
                seconds_left: entry.seconds_left(now),
                name_registered: registry.has_active_name(&entry.name),
            })
            .collect()
    }
}

fn unknown_pairing() -> ServerError {
    ServerError::new(
        ErrorCode::PairingUnknown,
        "no such pairing, or its token is wrong; ask for a pairing again",
    )
}

/// The pairings and the terminal log, taken together under one lock, before
/// the registry's.
#[derive(Debug)]
pub(crate) struct Desk {
    pub pairings: Pairings,
    pub book: TerminalBook,
}

impl Desk {
    pub(crate) fn new(book: TerminalBook) -> Self {
        Self {
            pairings: Pairings::default(),
            book,
        }
    }

    /// The core's stop: the pairings are forgotten (design §5.4.4) and the
    /// log refuses everything later.
    pub(crate) fn close(&mut self) {
        self.pairings.clear();
        self.book.close();
    }

    /// Writes the decisions and expiries noted so far.
    pub(crate) fn flush(&mut self) {
        for row in self.pairings.take_notes() {
            self.book.note(&row);
        }
    }

    pub(crate) fn sweep(&mut self, now: Instant) {
        self.pairings.sweep(now);
        self.flush();
    }

    pub(crate) fn start(
        &mut self,
        peer: Peer,
        service_id: ServiceId,
        request: &PairingStart,
        now: Instant,
    ) -> Result<Started, ServerError> {
        let started = self.pairings.start(peer, service_id, request, now);
        self.flush();
        started
    }

    pub(crate) fn reveal(
        &mut self,
        id: PairingId,
        token: &str,
        terminal_nonce: &[u8; 32],
        now: Instant,
    ) -> Result<PairingStatus, ServerError> {
        let status = self.pairings.reveal(id, token, terminal_nonce, now);
        self.flush();
        status
    }

    pub(crate) fn status(
        &mut self,
        id: PairingId,
        token: &str,
        now: Instant,
    ) -> Result<PairingStatus, ServerError> {
        let status = self.pairings.status(id, token, now);
        self.flush();
        status
    }

    pub(crate) fn confirm(
        &mut self,
        registry: &mut Registry,
        id: PairingId,
        token: &str,
        now: Instant,
    ) -> Result<PairingStatus, ServerError> {
        let confirmed = self.pairings.confirm(id, token, now);
        self.flush();
        if let Some(registration) = confirmed? {
            // A registration that fails is the pairing's `failed` state,
            // with its reason, in the status the terminal is answered.
            let _ = self.complete(registry, &registration, now);
        }
        self.pairings.status(id, token, now)
    }

    /// Approves on the server's terminal. Refused with `record_failed`,
    /// changing nothing, while the terminal log cannot be used.
    pub(crate) fn approve(
        &mut self,
        registry: &mut Registry,
        id: PairingId,
        now: Instant,
    ) -> Result<(), ServerError> {
        self.sweep(now);
        self.book.usable()?;
        let approved = self.pairings.approve(id, now);
        self.flush();
        if let Some(registration) = approved? {
            return self.complete(registry, &registration, now);
        }
        Ok(())
    }

    pub(crate) fn refuse(&mut self, id: PairingId, now: Instant) -> Result<(), ServerError> {
        let refused = self.pairings.refuse(id, now);
        self.flush();
        refused
    }

    pub(crate) fn cancel(
        &mut self,
        id: PairingId,
        token: &str,
        now: Instant,
    ) -> Result<PairingStatus, ServerError> {
        let status = self.pairings.cancel(id, token, now);
        self.flush();
        status
    }

    fn complete(
        &mut self,
        registry: &mut Registry,
        registration: &Registration,
        now: Instant,
    ) -> Result<(), ServerError> {
        let outcome = self.book.register(registry, registration);
        self.pairings.finish(registration.pairing_id, &outcome, now);
        outcome.map(|_| ())
    }
}

#[cfg(test)]
mod http_tests;

#[cfg(test)]
mod tests {
    use std::fs;
    use std::net::Ipv4Addr;
    use std::path::PathBuf;

    use super::*;
    use crate::terminal_log::fake::FakeLog;
    use LogKind::*;

    const SERVICE: &str = "0190a0b0-0000-7000-8000-000000000001";
    const PAIRING: &str = "0190a0b0-0000-7000-8000-000000000002";

    /// The fixed values of design §5.4.3 (試験ベクトル).
    #[test]
    fn the_commitment_and_the_number_are_fixed() {
        let fp = [0x11; 32];
        let nt = [0x22; 32];
        let ns = [0x33; 32];
        let service: ServiceId = SERVICE.parse().unwrap();
        let pairing: PairingId = PAIRING.parse().unwrap();
        assert_eq!(
            hex(&pairing_commitment(&fp, &nt)),
            "ab0d879eda0a9c531710fea995525c0f242080a74775103e41fdcdf8ee1be886"
        );
        assert_eq!(
            hex(&pairing_commitment(&LOOPBACK_FINGERPRINT, &nt)),
            "91c28e07a91380068b2bda31e86777969aaa5d2f43a7f893ad0a58c1c0fbf37b"
        );
        let number = pairing_number(&fp, service, pairing, "panel-1", &nt, &ns);
        assert_eq!(format_pairing_number(number), "825349");
        let number = pairing_number(&LOOPBACK_FINGERPRINT, service, pairing, "panel-1", &nt, &ns);
        assert_eq!(format_pairing_number(number), "405848");
        // Every input changes the number.
        let base = pairing_number(&fp, service, pairing, "panel-1", &nt, &ns);
        assert_ne!(
            pairing_number(&fp, service, pairing, "panel-2", &nt, &ns),
            base
        );
        assert_ne!(
            pairing_number(&fp, service, pairing, "panel-1", &ns, &nt),
            base
        );
        assert_eq!(format_pairing_number(42), "000042");
    }

    #[test]
    fn nonces_and_commitments_are_64_hex_digits() {
        let bytes = PairingBytes([0xab; 32]);
        let text = serde_json::to_string(&bytes).unwrap();
        assert_eq!(text, format!("\"{}\"", "ab".repeat(32)));
        assert_eq!(
            serde_json::from_str::<PairingBytes>(&text.to_uppercase()).unwrap(),
            bytes
        );
        assert!(serde_json::from_str::<PairingBytes>("\"ab\"").is_err());
        assert!(serde_json::from_str::<PairingBytes>(&format!("\"{}\"", "zz".repeat(32))).is_err());
        assert_eq!(
            format!("{:?}", PairingToken::new("secret")),
            "PairingToken(..)"
        );
    }

    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// A desk with a fake log and a registry in a temporary directory,
    /// driven by a fake clock.
    struct Bench {
        desk: Desk,
        registry: Registry,
        log: FakeLog,
        now: Instant,
        _dir: Dir,
    }

    #[derive(Debug)]
    struct Terminal {
        id: PairingId,
        token: PairingToken,
        nonce: [u8; 32],
        server_nonce: [u8; 32],
    }

    fn peer(last: u8) -> Peer {
        Peer {
            browser: false,
            addr: IpAddr::V4(Ipv4Addr::new(192, 0, 2, last)),
            fingerprint: [0x11; 32],
        }
    }

    fn service() -> ServiceId {
        SERVICE.parse().unwrap()
    }

    impl Bench {
        fn new() -> Self {
            let dir =
                std::env::temp_dir().join(format!("scada-server-pairing-{}", uuid::Uuid::now_v7()));
            fs::create_dir_all(&dir).unwrap();
            let log = FakeLog::default();
            Self {
                desk: Desk::new(TerminalBook::with_store(Box::new(log.clone()))),
                registry: Registry::open(&dir).unwrap(),
                log,
                now: Instant::now(),
                _dir: Dir(dir),
            }
        }

        fn wait(&mut self, secs: u64) {
            self.now += Duration::from_secs(secs);
        }

        fn ask(&mut self, from: Peer) -> Result<Terminal, ServerError> {
            let nonce = [0x22; 32];
            let request = PairingStart {
                proto: PAIRING_PROTO,
                terminal_name: " panel-1 ".into(),
                commitment: PairingBytes(pairing_commitment(&from.fingerprint, &nonce)),
            };
            let started = self.desk.start(from, service(), &request, self.now)?;
            Ok(Terminal {
                id: started.id,
                token: started.token,
                nonce,
                server_nonce: started.server_nonce,
            })
        }

        /// Asked and revealed from `from`.
        fn revealed(&mut self, from: Peer) -> Terminal {
            let terminal = self.ask(from).unwrap();
            let status = self.reveal(&terminal).unwrap();
            assert_eq!(status.state, PairingState::AwaitingApproval);
            terminal
        }

        fn reveal(&mut self, t: &Terminal) -> Result<PairingStatus, ServerError> {
            self.desk.reveal(t.id, t.token.as_str(), &t.nonce, self.now)
        }

        fn status(&mut self, t: &Terminal) -> PairingStatus {
            self.desk.status(t.id, t.token.as_str(), self.now).unwrap()
        }

        fn confirm(&mut self, t: &Terminal) -> Result<PairingStatus, ServerError> {
            self.desk
                .confirm(&mut self.registry, t.id, t.token.as_str(), self.now)
        }

        fn approve(&mut self, t: &Terminal) -> Result<(), ServerError> {
            self.desk.approve(&mut self.registry, t.id, self.now)
        }

        fn shown(&mut self) -> Vec<PendingPairing> {
            self.desk.pairings.list(self.now, &self.registry)
        }
    }

    #[test]
    fn both_sides_register_whichever_comes_first() {
        for approve_first in [true, false] {
            let mut bench = Bench::new();
            let terminal = bench.revealed(peer(10));
            // Both sides compute the same number.
            let shown = bench.shown();
            let number = pairing_number(
                &[0x11; 32],
                service(),
                terminal.id,
                "panel-1",
                &terminal.nonce,
                &terminal.server_nonce,
            );
            assert_eq!(shown[0].number, format_pairing_number(number));
            assert_eq!(shown[0].terminal_name, "panel-1");

            let status = if approve_first {
                bench.approve(&terminal).unwrap();
                // Approved only: no key.
                let half = bench.status(&terminal);
                assert_eq!(half.state, PairingState::Approved);
                assert_eq!(half.terminal_key, None);
                assert!(bench.registry.list().is_empty());
                bench.confirm(&terminal).unwrap()
            } else {
                let half = bench.confirm(&terminal).unwrap();
                // Confirmed only: no key.
                assert_eq!(half.state, PairingState::AwaitingApproval);
                assert!(half.terminal_confirmed);
                assert_eq!(half.terminal_key, None);
                assert!(bench.registry.list().is_empty());
                bench.approve(&terminal).unwrap();
                bench.status(&terminal)
            };
            assert_eq!(status.state, PairingState::Registered, "{approve_first}");
            let key = status.terminal_key.expect("the key");
            assert_eq!(
                bench.registry.authenticate(key.as_str()).unwrap(),
                status.terminal_id.unwrap()
            );
            assert_eq!(bench.registry.list()[0].name, "panel-1");
            assert_eq!(
                bench.log.kinds(),
                vec![
                    (PairingApproved, false),
                    (RegisterAttempt, false),
                    (RegisterCommitted, false)
                ]
            );
            // The key can be read again for 30 seconds, then the pairing
            // is gone.
            bench.wait(29);
            assert!(bench.status(&terminal).terminal_key.is_some());
            bench.wait(2);
            let gone = bench
                .desk
                .status(terminal.id, terminal.token.as_str(), bench.now)
                .unwrap_err();
            assert_eq!(gone.code, ErrorCode::PairingUnknown);
        }
    }

    #[test]
    fn approved_without_the_terminal_expires_unregistered() {
        let mut bench = Bench::new();
        let terminal = bench.revealed(peer(10));
        bench.approve(&terminal).unwrap();
        bench.wait(120);
        let status = bench.status(&terminal);
        assert_eq!(status.state, PairingState::Expired);
        assert_eq!(status.terminal_key, None);
        assert!(bench.registry.list().is_empty());
        let error = bench.confirm(&terminal).unwrap_err();
        assert_eq!(error.code, ErrorCode::PairingExpired);
        assert!(bench.registry.list().is_empty());
    }

    #[test]
    fn an_approval_after_the_time_is_pairing_expired() {
        let mut bench = Bench::new();
        let terminal = bench.revealed(peer(10));
        bench.confirm(&terminal).unwrap();
        bench.wait(119);
        assert_eq!(bench.shown()[0].seconds_left, 1);
        bench.wait(1);
        let error = bench.approve(&terminal).unwrap_err();
        assert_eq!(error.code, ErrorCode::PairingExpired);
        assert!(bench.registry.list().is_empty());
        assert!(bench.shown().is_empty());
        assert_eq!(bench.status(&terminal).state, PairingState::Expired);
        assert_eq!(bench.log.kinds(), vec![(PairingExpired, false)]);
    }

    #[test]
    fn a_refusal_issues_no_key() {
        let mut bench = Bench::new();
        let terminal = bench.revealed(peer(10));
        bench.confirm(&terminal).unwrap();
        bench.desk.refuse(terminal.id, bench.now).unwrap();
        let status = bench.status(&terminal);
        assert_eq!(status.state, PairingState::Refused);
        assert_eq!(status.terminal_key, None);
        let error = bench.approve(&terminal).unwrap_err();
        assert_eq!(error.code, ErrorCode::PairingRefused);
        let error = bench.confirm(&terminal).unwrap_err();
        assert_eq!(error.code, ErrorCode::PairingRefused);
        assert!(bench.registry.list().is_empty());
        assert_eq!(bench.log.kinds(), vec![(PairingRefused, false)]);
    }

    #[test]
    fn a_commitment_to_another_fingerprint_is_mismatch() {
        let mut bench = Bench::new();
        // The terminal received another certificate than the server's.
        let nonce = [0x22; 32];
        let request = PairingStart {
            proto: PAIRING_PROTO,
            terminal_name: "panel-1".into(),
            commitment: PairingBytes(pairing_commitment(&[0x99; 32], &nonce)),
        };
        let started = bench
            .desk
            .start(peer(10), service(), &request, bench.now)
            .unwrap();
        let status = bench
            .desk
            .reveal(started.id, started.token.as_str(), &nonce, bench.now)
            .unwrap();
        assert_eq!(status.state, PairingState::Mismatch);
        assert!(bench.shown().is_empty());
        let error = bench
            .desk
            .approve(&mut bench.registry, started.id, bench.now)
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::PairingMismatch);
        assert_eq!(bench.log.kinds(), vec![(PairingMismatch, false)]);
    }

    #[test]
    fn a_missing_or_wrong_token_is_pairing_unknown() {
        let mut bench = Bench::new();
        let terminal = bench.ask(peer(10)).unwrap();
        for token in ["", "00", &"0".repeat(64)] {
            let error = bench
                .desk
                .reveal(terminal.id, token, &terminal.nonce, bench.now)
                .unwrap_err();
            assert_eq!(error.code, ErrorCode::PairingUnknown);
            let error = bench
                .desk
                .status(terminal.id, token, bench.now)
                .unwrap_err();
            assert_eq!(error.code, ErrorCode::PairingUnknown);
        }
        let error = bench
            .desk
            .status(PairingId::generate(), terminal.token.as_str(), bench.now)
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::PairingUnknown);
        // Not revealed: not shown and not approvable.
        assert!(bench.shown().is_empty());
        assert!(bench.approve(&terminal).is_err());
    }

    #[test]
    fn a_second_request_from_the_same_address_supersedes_the_first() {
        let mut bench = Bench::new();
        let first = bench.revealed(peer(10));
        let other = bench.revealed(peer(11));
        let second = bench.revealed(peer(10));
        assert_eq!(bench.status(&first).state, PairingState::Superseded);
        assert_eq!(bench.status(&other).state, PairingState::AwaitingApproval);
        assert_eq!(bench.status(&second).state, PairingState::AwaitingApproval);
        let error = bench.approve(&first).unwrap_err();
        assert_eq!(error.code, ErrorCode::PairingUnknown);
        assert_eq!(bench.shown().len(), 2);
        assert_eq!(bench.log.kinds(), vec![(PairingSuperseded, false)]);
    }

    #[test]
    fn three_unregistered_ends_lock_the_address_out_for_5_minutes() {
        let mut bench = Bench::new();
        let a = bench.revealed(peer(10));
        bench.desk.refuse(a.id, bench.now).unwrap();
        bench.wait(60);
        let b = bench.ask(peer(10)).unwrap();
        bench
            .desk
            .cancel(b.id, b.token.as_str(), bench.now)
            .unwrap();
        bench.wait(60);
        let c = bench.revealed(peer(10));
        bench.wait(120); // expires: the third
        assert_eq!(bench.status(&c).state, PairingState::Expired);

        let error = bench.ask(peer(10)).unwrap_err();
        assert_eq!(error.code, ErrorCode::PairingLocked);
        assert_eq!(error.retry_after_secs, Some(300));
        // Another address is not locked.
        bench.ask(peer(11)).unwrap();
        bench.wait(299);
        let error = bench.ask(peer(10)).unwrap_err();
        assert_eq!(error.retry_after_secs, Some(1));
        bench.wait(1);
        bench.ask(peer(10)).unwrap();
        assert_eq!(
            bench.log.kinds(),
            vec![
                (PairingRefused, false),
                (PairingCancelled, false),
                (PairingExpired, false),
                (PairingLocked, false),
                // The other address's pairing.
                (PairingExpired, false),
            ]
        );
    }

    #[test]
    fn failures_older_than_10_minutes_and_a_registration_start_the_count_again() {
        let mut bench = Bench::new();
        for _ in 0..2 {
            let t = bench.revealed(peer(10));
            bench.desk.refuse(t.id, bench.now).unwrap();
        }
        bench.wait(600);
        let t = bench.revealed(peer(10));
        bench.desk.refuse(t.id, bench.now).unwrap();
        // Only one within the window.
        let t = bench.revealed(peer(10));
        bench.desk.refuse(t.id, bench.now).unwrap();
        // Two now; a registration clears them.
        let t = bench.revealed(peer(10));
        bench.approve(&t).unwrap();
        bench.confirm(&t).unwrap();
        for _ in 0..2 {
            let t = bench.revealed(peer(10));
            bench.desk.refuse(t.id, bench.now).unwrap();
        }
        bench.ask(peer(10)).expect("not locked");
    }

    #[test]
    fn the_server_takes_8_open_pairings() {
        let mut bench = Bench::new();
        for last in 0..8 {
            bench.ask(peer(last)).unwrap();
        }
        let error = bench.ask(peer(100)).unwrap_err();
        assert_eq!(error.code, ErrorCode::PairingBusy);
        // The same address replaces its own.
        bench.ask(peer(0)).unwrap();
        bench.wait(120);
        bench.ask(peer(100)).unwrap();
    }

    #[test]
    fn no_attempt_row_no_registration_and_no_key() {
        let mut bench = Bench::new();
        bench.log.fail(RegisterAttempt);
        let terminal = bench.revealed(peer(10));
        bench.confirm(&terminal).unwrap();
        let error = bench.approve(&terminal).unwrap_err();
        assert_eq!(error.code, ErrorCode::RecordFailed);
        let status = bench.status(&terminal);
        assert_eq!(status.state, PairingState::Failed);
        assert_eq!(status.reason, Some(ErrorCode::RecordFailed));
        assert_eq!(status.terminal_key, None);
        assert!(bench.registry.list().is_empty());
    }

    #[test]
    fn a_failed_store_issues_no_key() {
        let mut bench = Bench::new();
        bench.registry.fail_persist = true;
        let terminal = bench.revealed(peer(10));
        bench.approve(&terminal).unwrap();
        let status = bench.confirm(&terminal).unwrap();
        assert_eq!(status.state, PairingState::Failed);
        assert_eq!(status.reason, Some(ErrorCode::StorageFailed));
        assert_eq!(status.terminal_key, None);
        assert!(bench.registry.list().is_empty());
    }

    #[test]
    fn an_unusable_log_refuses_the_approval_and_changes_nothing() {
        let mut bench = Bench::new();
        let terminal = bench.revealed(peer(10));
        bench.desk.book.close();
        let error = bench.approve(&terminal).unwrap_err();
        assert_eq!(error.code, ErrorCode::RecordFailed);
        assert_eq!(
            bench.status(&terminal).state,
            PairingState::AwaitingApproval
        );
    }

    #[test]
    fn the_name_and_the_protocol_are_checked() {
        let mut bench = Bench::new();
        let mut request = PairingStart {
            proto: 2,
            terminal_name: "panel-1".into(),
            commitment: PairingBytes([0; 32]),
        };
        let error = bench
            .desk
            .start(peer(1), service(), &request, bench.now)
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidRequest);
        request.proto = PAIRING_PROTO;
        request.terminal_name = " ".into();
        let error = bench
            .desk
            .start(peer(1), service(), &request, bench.now)
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidRequest);
    }

    #[test]
    fn the_next_deadline_follows_the_pairings() {
        let mut bench = Bench::new();
        assert_eq!(bench.desk.pairings.next_deadline(), None);
        let start = bench.now;
        bench.ask(peer(1)).unwrap();
        assert_eq!(
            bench.desk.pairings.next_deadline(),
            Some(start + PAIRING_LIFETIME)
        );
        bench.wait(120);
        bench.desk.sweep(bench.now);
        assert_eq!(
            bench.desk.pairings.next_deadline(),
            Some(bench.now + PAIRING_RETENTION)
        );
        bench.wait(30);
        bench.desk.sweep(bench.now);
        assert_eq!(bench.desk.pairings.next_deadline(), None);
    }
}
