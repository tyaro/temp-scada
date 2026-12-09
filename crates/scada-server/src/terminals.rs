//! Terminal registration and keys (design §3-6, S9b-3).
//!
//! A terminal of a shared server enters a one-time enrollment code issued on
//! the server's terminal, and receives a terminal id and key. The server keeps
//! only the SHA-256 of each key in `terminals.json` of the profile. A revoked
//! terminal stays in the file (its name is still needed by records) but its
//! key is refused with `unknown_terminal`.
//!
//! The embedded terminal uses the in-process client and needs no key.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use crate::error::{ErrorCode, ServerError};
use crate::ids::TerminalId;
use crate::profile::write_atomically;

/// File name of the terminal registry inside the profile directory.
pub const TERMINALS_FILE: &str = "terminals.json";
const TERMINALS_TMP_FILE: &str = "terminals.json.tmp";
const FORMAT_VERSION: u64 = 1;

/// How long an enrollment code can be used after it is issued.
pub const ENROLLMENT_CODE_LIFETIME: Duration = Duration::from_secs(10 * 60);
/// Wrong codes tolerated before the pending code is dropped.
pub const ENROLLMENT_ATTEMPTS: u32 = 5;
/// The longest terminal name, in characters.
pub const MAX_TERMINAL_NAME_CHARS: usize = 64;

// 32 symbols without 0 / O / 1 / I, so a code read from a screen is typed
// back correctly. 12 symbols = 60 bits.
const CODE_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const CODE_SYMBOLS: usize = 12;

macro_rules! secret_string {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, PartialEq, Eq)]
        pub struct $name(String);

        impl $name {
            pub fn new(text: impl Into<String>) -> Self {
                Self(text.into())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        // Never printed by `{:?}` (logs, panics).
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(concat!(stringify!($name), "(..)"))
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(&self.0)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                String::deserialize(deserializer).map(Self)
            }
        }
    };
}

secret_string!(
    /// The key a registered terminal sends as `Authorization: Bearer <key>`.
    TerminalKey
);

secret_string!(
    /// A one-time code shown on the server's terminal (`XXXX-XXXX-XXXX`).
    EnrollmentCode
);

/// `POST /api/v1/terminals/register`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RegisterRequest {
    pub enrollment_code: EnrollmentCode,
    pub name: String,
}

/// The answer to [`RegisterRequest`]. The key is shown only here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterResponse {
    pub terminal_id: TerminalId,
    pub terminal_key: TerminalKey,
}

/// A registered terminal as the server's terminal lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalInfo {
    pub id: TerminalId,
    pub name: String,
    /// Milliseconds since the Unix epoch.
    pub registered_at_ms: u64,
    pub revoked_at_ms: Option<u64>,
    /// Subscriptions of this terminal open now.
    pub connections: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TerminalsFile {
    format_version: u64,
    terminals: Vec<StoredTerminal>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StoredTerminal {
    id: TerminalId,
    name: String,
    /// Lowercase hex SHA-256 of the key.
    key_hash: String,
    registered_at_ms: u64,
    revoked_at_ms: Option<u64>,
    /// Revoked while the terminal log could not keep the revocation
    /// (#527 owner): the start-up check (or the next logged change) adds
    /// the `revoke_committed` row and clears the mark.
    #[serde(default, skip_serializing_if = "is_false")]
    revoke_unlogged: bool,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_false(value: &bool) -> bool {
    !*value
}

/// What a revocation answers (#527 owner): the terminal is revoked either
/// way. `logged` is `true` only when the terminal log holds the
/// revocation's `revoke_committed` row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Revocation {
    pub logged: bool,
    /// With `logged: false`: `true` only when the log was asked and holds
    /// the terminal's unsettled attempt row, which the start-up check
    /// settles with the committed row. `false` otherwise:
    /// `terminals.json` keeps the unlogged mark (the row is added at the
    /// next start or before the next logged change), or nothing is known
    /// to add the row (revoked before the log existed, or the log cannot
    /// be asked).
    pub settles_at_start: bool,
}

#[derive(Debug)]
struct PendingCode {
    hash: [u8; 32],
    expires: Instant,
    failures: u32,
}

#[derive(Debug)]
pub(crate) struct Registry {
    dir: PathBuf,
    terminals: Vec<StoredTerminal>,
    pending: Option<PendingCode>,
    connections: HashMap<TerminalId, u32>,
    // Bumped on every revocation; open subscriptions re-check their key.
    revocations: watch::Sender<u64>,
    // Bumped on every change of the list (registration, revocation, a
    // subscription opened or closed), for the server terminal's view
    // (S9b-3b2).
    changes: watch::Sender<u64>,
    // Set by the core's stop under the registry's lock, after any update in
    // progress has been stored; no update starts afterwards (#485 owner).
    closed: bool,
    // Test-only: every store of `terminals.json` fails (the fake storage
    // of the pairing log's tests, design §5.4.10 A1).
    #[cfg(test)]
    pub(crate) fail_persist: bool,
}

/// A new terminal's id and key, made before anything is stored: the pairing
/// log's attempt row names them first (design §5.4.6).
#[derive(Debug)]
pub(crate) struct NewKey {
    pub id: TerminalId,
    pub key: TerminalKey,
    /// Lowercase hex SHA-256 of the key, as `terminals.json` keeps it.
    pub key_hash: String,
}

/// What the pairing log needs to know of one registered terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Entry<'a> {
    pub key_hash: &'a str,
    pub revoked: bool,
    /// `revokedAtMs`: with the terminal's id, names the revocation in the
    /// terminal log (#527 owner).
    pub revoked_at_ms: Option<u64>,
    /// Revoked without a row of the terminal log (#527 owner).
    pub revoke_unlogged: bool,
}

impl Registry {
    /// Reads `terminals.json`; a missing file is an empty registry. A file
    /// that cannot be read is [`ErrorCode::ProfileCorrupt`] and left
    /// untouched.
    pub(crate) fn open(dir: &Path) -> Result<Self, ServerError> {
        let path = dir.join(TERMINALS_FILE);
        let terminals = match fs::read(&path) {
            Ok(bytes) => parse(&bytes, &path)?,
            Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(ServerError::storage("cannot read the terminal registry", e)),
        };
        Ok(Self {
            dir: dir.to_path_buf(),
            terminals,
            pending: None,
            connections: HashMap::new(),
            revocations: watch::channel(0).0,
            changes: watch::channel(0).0,
            closed: false,
            #[cfg(test)]
            fail_persist: false,
        })
    }

    /// A fresh terminal id and key from the OS's random source. Nothing is
    /// stored: [`Self::add`] stores it.
    pub(crate) fn new_key() -> Result<NewKey, ServerError> {
        let mut key = [0u8; 32];
        random(&mut key)?;
        let key = hex(&key);
        Ok(NewKey {
            id: TerminalId::generate(),
            key_hash: hex(&sha256(key.as_bytes())),
            key: TerminalKey(key),
        })
    }

    /// Adds a terminal by its name and key hash and stores `terminals.json`;
    /// when storing fails the list is as before (段階 3, shared by the
    /// pairing; the enrollment code is not checked).
    pub(crate) fn add(
        &mut self,
        id: TerminalId,
        name: &str,
        key_hash: &str,
    ) -> Result<(), ServerError> {
        self.terminals.push(StoredTerminal {
            id,
            name: name.to_owned(),
            key_hash: key_hash.to_owned(),
            registered_at_ms: now_ms(),
            revoked_at_ms: None,
            revoke_unlogged: false,
        });
        if let Err(e) = self.persist() {
            self.terminals.pop();
            return Err(e);
        }
        self.changed();
        Ok(())
    }

    /// The registered terminal `id`, revoked or not.
    pub(crate) fn entry(&self, id: TerminalId) -> Option<Entry<'_>> {
        self.terminals.iter().find(|t| t.id == id).map(|t| Entry {
            key_hash: &t.key_hash,
            revoked: t.revoked_at_ms.is_some(),
            revoked_at_ms: t.revoked_at_ms,
            revoke_unlogged: t.revoke_unlogged,
        })
    }

    /// Whether a terminal named `name` (as registered) is active.
    pub(crate) fn has_active_name(&self, name: &str) -> bool {
        self.terminals
            .iter()
            .any(|t| t.name == name && t.revoked_at_ms.is_none())
    }

    /// Refuses every later operation with `server_stopped`.
    pub(crate) fn close(&mut self) {
        self.closed = true;
        self.pending = None;
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed
    }

    /// Issues a new enrollment code; the previous one stops working.
    pub(crate) fn issue_code(&mut self, now: Instant) -> Result<EnrollmentCode, ServerError> {
        let mut bytes = [0u8; CODE_SYMBOLS];
        random(&mut bytes)?;
        let mut code = String::with_capacity(CODE_SYMBOLS + 2);
        for (i, byte) in bytes.iter().enumerate() {
            if i > 0 && i % 4 == 0 {
                code.push('-');
            }
            code.push(CODE_ALPHABET[usize::from(byte % 32)] as char);
        }
        self.pending = Some(PendingCode {
            hash: sha256(normalize_code(&code).as_bytes()),
            expires: now + ENROLLMENT_CODE_LIFETIME,
            failures: 0,
        });
        Ok(EnrollmentCode(code))
    }

    /// Registers a terminal with the pending code. The code is used up only
    /// by a registration that was stored.
    pub(crate) fn register(
        &mut self,
        request: &RegisterRequest,
        now: Instant,
    ) -> Result<RegisterResponse, ServerError> {
        let refused = || {
            ServerError::new(
                ErrorCode::EnrollmentRefused,
                "the enrollment code is wrong, used or expired; issue a new one on the server",
            )
        };
        let pending = self.pending.as_mut().ok_or_else(refused)?;
        if now >= pending.expires {
            self.pending = None;
            return Err(refused());
        }
        let offered = sha256(normalize_code(request.enrollment_code.as_str()).as_bytes());
        if !constant_time_eq(&offered, &pending.hash) {
            pending.failures += 1;
            if pending.failures >= ENROLLMENT_ATTEMPTS {
                self.pending = None;
            }
            return Err(refused());
        }
        let name = valid_name(&request.name)?;

        let mut key = [0u8; 32];
        random(&mut key)?;
        let key = hex(&key);
        let terminal = StoredTerminal {
            id: TerminalId::generate(),
            name,
            key_hash: hex(&sha256(key.as_bytes())),
            registered_at_ms: now_ms(),
            revoked_at_ms: None,
            revoke_unlogged: false,
        };
        let id = terminal.id;
        self.terminals.push(terminal);
        if let Err(e) = self.persist() {
            self.terminals.pop();
            return Err(e);
        }
        self.pending = None;
        self.changed();
        Ok(RegisterResponse {
            terminal_id: id,
            terminal_key: TerminalKey(key),
        })
    }

    /// The registered, not revoked terminal holding `key`.
    pub(crate) fn authenticate(&self, key: &str) -> Result<TerminalId, ServerError> {
        let hash = hex(&sha256(key.as_bytes()));
        let mut found = None;
        // Every entry is compared, so the time does not tell which matched.
        for terminal in &self.terminals {
            if constant_time_eq(hash.as_bytes(), terminal.key_hash.as_bytes())
                && terminal.revoked_at_ms.is_none()
            {
                found = Some(terminal.id);
            }
        }
        found.ok_or_else(unknown_terminal)
    }

    /// Whether `id` is registered and not revoked.
    pub(crate) fn is_active(&self, id: TerminalId) -> bool {
        self.terminals
            .iter()
            .any(|t| t.id == id && t.revoked_at_ms.is_none())
    }

    /// Revokes a terminal. Revoking a revoked terminal again changes nothing.
    pub(crate) fn revoke(&mut self, id: TerminalId) -> Result<(), ServerError> {
        self.revoke_marked(id, false)
    }

    /// Revokes a terminal whose revocation the terminal log cannot keep,
    /// storing the mark with `revokedAtMs` (#527 owner). When storing fails
    /// nothing is revoked (`storage_failed`).
    pub(crate) fn revoke_unlogged(&mut self, id: TerminalId) -> Result<(), ServerError> {
        self.revoke_marked(id, true)
    }

    /// The terminals revoked without a row of the terminal log.
    pub(crate) fn unlogged_revocations(&self) -> Vec<TerminalId> {
        self.terminals
            .iter()
            .filter(|t| t.revoke_unlogged)
            .map(|t| t.id)
            .collect()
    }

    /// Clears the mark of a revocation the terminal log now keeps. When
    /// storing fails the mark stays.
    pub(crate) fn clear_unlogged(&mut self, id: TerminalId) -> Result<(), ServerError> {
        let Some(index) = self.terminals.iter().position(|t| t.id == id) else {
            return Ok(());
        };
        if !self.terminals[index].revoke_unlogged {
            return Ok(());
        }
        self.terminals[index].revoke_unlogged = false;
        if let Err(e) = self.persist() {
            self.terminals[index].revoke_unlogged = true;
            return Err(e);
        }
        self.changed();
        Ok(())
    }

    fn revoke_marked(&mut self, id: TerminalId, unlogged: bool) -> Result<(), ServerError> {
        let index = self
            .terminals
            .iter()
            .position(|t| t.id == id)
            .ok_or_else(|| {
                ServerError::new(ErrorCode::UnknownTerminal, format!("no terminal {id}"))
            })?;
        if self.terminals[index].revoked_at_ms.is_some() {
            return Ok(());
        }
        self.terminals[index].revoked_at_ms = Some(now_ms());
        self.terminals[index].revoke_unlogged = unlogged;
        if let Err(e) = self.persist() {
            self.terminals[index].revoked_at_ms = None;
            self.terminals[index].revoke_unlogged = false;
            return Err(e);
        }
        self.revocations.send_modify(|n| *n += 1);
        self.changed();
        Ok(())
    }

    pub(crate) fn list(&self) -> Vec<TerminalInfo> {
        self.terminals
            .iter()
            .map(|t| TerminalInfo {
                id: t.id,
                name: t.name.clone(),
                registered_at_ms: t.registered_at_ms,
                revoked_at_ms: t.revoked_at_ms,
                connections: self.connections.get(&t.id).copied().unwrap_or(0),
            })
            .collect()
    }

    pub(crate) fn connect(&mut self, id: TerminalId) {
        *self.connections.entry(id).or_insert(0) += 1;
        self.changed();
    }

    pub(crate) fn disconnect(&mut self, id: TerminalId) {
        if let Some(count) = self.connections.get_mut(&id) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.connections.remove(&id);
            }
            self.changed();
        }
    }

    pub(crate) fn revocations(&self) -> watch::Receiver<u64> {
        self.revocations.subscribe()
    }

    pub(crate) fn changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    fn changed(&self) {
        self.changes.send_modify(|n| *n = n.wrapping_add(1));
    }

    fn persist(&self) -> Result<(), ServerError> {
        #[cfg(test)]
        if self.fail_persist {
            return Err(ServerError::storage(
                "cannot write the terminal registry",
                "the test's fake storage fails",
            ));
        }
        let body = serde_json::to_vec_pretty(&TerminalsFile {
            format_version: FORMAT_VERSION,
            terminals: self.terminals.clone(),
        })
        .map_err(|e| ServerError::storage("cannot encode the terminal registry", e))?;
        write_atomically(
            &self.dir,
            TERMINALS_TMP_FILE,
            &self.dir.join(TERMINALS_FILE),
            &body,
        )
        .map_err(|e| ServerError::storage("cannot write the terminal registry", e))
    }
}

pub(crate) fn unknown_terminal() -> ServerError {
    ServerError::new(
        ErrorCode::UnknownTerminal,
        "this terminal is not registered with the server, or it was revoked",
    )
}

fn parse(bytes: &[u8], path: &Path) -> Result<Vec<StoredTerminal>, ServerError> {
    let corrupt = |detail: String| {
        ServerError::new(
            ErrorCode::ProfileCorrupt,
            format!("{} cannot be read: {detail}", path.display()),
        )
    };
    let file: TerminalsFile = serde_json::from_slice(bytes).map_err(|e| corrupt(e.to_string()))?;
    if file.format_version != FORMAT_VERSION {
        return Err(corrupt(format!(
            "unsupported format version {}",
            file.format_version
        )));
    }
    for terminal in &file.terminals {
        let hex_digest = terminal.key_hash.len() == 64
            && terminal
                .key_hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !hex_digest {
            return Err(corrupt(format!(
                "the key hash of terminal {} is not a SHA-256",
                terminal.id
            )));
        }
    }
    Ok(file.terminals)
}

pub(crate) fn valid_name(name: &str) -> Result<String, ServerError> {
    let name = name.trim();
    let chars = name.chars().count();
    if chars == 0 || chars > MAX_TERMINAL_NAME_CHARS || name.chars().any(char::is_control) {
        return Err(ServerError::new(
            ErrorCode::InvalidRequest,
            format!("the terminal name must be 1 to {MAX_TERMINAL_NAME_CHARS} characters without control characters"),
        ));
    }
    Ok(name.to_owned())
}

/// Upper case, without separators: `abcd efgh-JKLM` → `ABCDEFGHJKLM`.
fn normalize_code(code: &str) -> String {
    code.chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .flat_map(char::to_uppercase)
        .collect()
}

pub(crate) fn random(buf: &mut [u8]) -> Result<(), ServerError> {
    getrandom::fill(buf)
        .map_err(|e| ServerError::new(ErrorCode::Internal, format!("no random source: {e}")))
}

pub(crate) fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "scada-server-terminals-{}",
                crate::ids::InstanceId::generate()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn request(code: &EnrollmentCode, name: &str) -> RegisterRequest {
        RegisterRequest {
            enrollment_code: code.clone(),
            name: name.into(),
        }
    }

    #[test]
    fn a_code_registers_one_terminal_and_is_used_up() {
        let dir = Dir::new();
        let mut registry = Registry::open(&dir.0).unwrap();
        let now = Instant::now();
        let code = registry.issue_code(now).unwrap();
        assert_eq!(code.as_str().len(), 14);

        let response = registry.register(&request(&code, " B 端末 "), now).unwrap();
        assert_eq!(
            registry
                .authenticate(response.terminal_key.as_str())
                .unwrap(),
            response.terminal_id
        );
        assert_eq!(registry.list()[0].name, "B 端末");
        let again = registry.register(&request(&code, "C"), now).unwrap_err();
        assert_eq!(again.code, ErrorCode::EnrollmentRefused);

        // Stored as a hash only, and read back after a restart.
        let text = fs::read_to_string(dir.0.join(TERMINALS_FILE)).unwrap();
        assert!(!text.contains(response.terminal_key.as_str()));
        let reopened = Registry::open(&dir.0).unwrap();
        assert_eq!(
            reopened
                .authenticate(response.terminal_key.as_str())
                .unwrap(),
            response.terminal_id
        );
    }

    #[test]
    fn the_code_is_compared_without_case_or_separators() {
        let dir = Dir::new();
        let mut registry = Registry::open(&dir.0).unwrap();
        let now = Instant::now();
        let code = registry.issue_code(now).unwrap();
        let typed = EnrollmentCode::new(code.as_str().replace('-', " ").to_lowercase());
        registry.register(&request(&typed, "B"), now).unwrap();
    }

    #[test]
    fn a_code_expires_is_replaced_and_is_dropped_after_wrong_attempts() {
        let dir = Dir::new();
        let mut registry = Registry::open(&dir.0).unwrap();
        let now = Instant::now();

        let old = registry.issue_code(now).unwrap();
        let new = registry.issue_code(now).unwrap();
        let replaced = registry.register(&request(&old, "B"), now).unwrap_err();
        assert_eq!(replaced.code, ErrorCode::EnrollmentRefused);

        let late = now + ENROLLMENT_CODE_LIFETIME;
        let expired = registry.register(&request(&new, "B"), late).unwrap_err();
        assert_eq!(expired.code, ErrorCode::EnrollmentRefused);

        let code = registry.issue_code(now).unwrap();
        let wrong = EnrollmentCode::new("AAAA-AAAA-AAAA");
        for _ in 0..ENROLLMENT_ATTEMPTS {
            registry.register(&request(&wrong, "B"), now).unwrap_err();
        }
        let dropped = registry.register(&request(&code, "B"), now).unwrap_err();
        assert_eq!(dropped.code, ErrorCode::EnrollmentRefused);
        assert!(registry.list().is_empty());
    }

    #[test]
    fn an_invalid_name_does_not_use_up_the_code() {
        let dir = Dir::new();
        let mut registry = Registry::open(&dir.0).unwrap();
        let now = Instant::now();
        let code = registry.issue_code(now).unwrap();
        for name in ["", "   ", "a\nb", &"x".repeat(MAX_TERMINAL_NAME_CHARS + 1)] {
            let error = registry.register(&request(&code, name), now).unwrap_err();
            assert_eq!(error.code, ErrorCode::InvalidRequest, "{name:?}");
        }
        registry.register(&request(&code, "B"), now).unwrap();
    }

    #[test]
    fn every_change_of_the_list_is_signalled() {
        let dir = Dir::new();
        let mut registry = Registry::open(&dir.0).unwrap();
        let mut changes = registry.changes();
        let now = Instant::now();
        let code = registry.issue_code(now).unwrap();
        assert!(
            !changes.has_changed().unwrap(),
            "issuing a code is not a change"
        );
        let _ = registry.register(&request(&code, ""), now).unwrap_err();
        assert!(
            !changes.has_changed().unwrap(),
            "a refused registration is not"
        );

        let id = registry
            .register(&request(&code, "B"), now)
            .unwrap()
            .terminal_id;
        assert!(changes.has_changed().unwrap(), "registration");
        changes.mark_unchanged();
        registry.connect(id);
        assert!(changes.has_changed().unwrap(), "connect");
        changes.mark_unchanged();
        registry.disconnect(id);
        assert!(changes.has_changed().unwrap(), "disconnect");
        changes.mark_unchanged();
        registry.disconnect(id);
        assert!(!changes.has_changed().unwrap(), "nothing to disconnect");
        registry.revoke(id).unwrap();
        assert!(changes.has_changed().unwrap(), "revocation");
        changes.mark_unchanged();
        registry.revoke(id).unwrap();
        assert!(
            !changes.has_changed().unwrap(),
            "revoking again changes nothing"
        );
    }

    #[test]
    fn a_revoked_key_is_refused_and_the_terminal_is_kept() {
        let dir = Dir::new();
        let mut registry = Registry::open(&dir.0).unwrap();
        let now = Instant::now();
        let code = registry.issue_code(now).unwrap();
        let response = registry.register(&request(&code, "B"), now).unwrap();
        let revocations = registry.revocations();

        registry.revoke(response.terminal_id).unwrap();
        registry.revoke(response.terminal_id).unwrap();
        assert!(revocations.has_changed().unwrap());
        let error = registry
            .authenticate(response.terminal_key.as_str())
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::UnknownTerminal);
        assert!(!registry.is_active(response.terminal_id));

        let reopened = Registry::open(&dir.0).unwrap();
        assert!(reopened.list()[0].revoked_at_ms.is_some());
        assert!(reopened
            .authenticate(response.terminal_key.as_str())
            .is_err());
        let unknown = registry.revoke(TerminalId::generate()).unwrap_err();
        assert_eq!(unknown.code, ErrorCode::UnknownTerminal);
    }

    #[test]
    fn a_corrupt_registry_is_left_untouched() {
        let cases: [&[u8]; 4] = [
            b"{",
            br#"{ "formatVersion": 2, "terminals": [] }"#,
            br#"{ "formatVersion": 1, "terminals": [], "extra": 1 }"#,
            br#"{ "formatVersion": 1, "terminals": [{ "id": "0190a0b0-0000-7000-8000-000000000001", "name": "B", "keyHash": "plain-key", "registeredAtMs": 1, "revokedAtMs": null }] }"#,
        ];
        for body in cases {
            let dir = Dir::new();
            let path = dir.0.join(TERMINALS_FILE);
            fs::write(&path, body).unwrap();
            let error = Registry::open(&dir.0).unwrap_err();
            assert_eq!(error.code, ErrorCode::ProfileCorrupt);
            assert_eq!(fs::read(&path).unwrap(), body);
        }
    }

    #[test]
    fn a_closed_registry_drops_its_pending_code() {
        let dir = Dir::new();
        let mut registry = Registry::open(&dir.0).unwrap();
        let now = Instant::now();
        let code = registry.issue_code(now).unwrap();
        registry.close();
        assert!(registry.is_closed());
        let error = registry.register(&request(&code, "B"), now).unwrap_err();
        assert_eq!(error.code, ErrorCode::EnrollmentRefused);
        assert!(!dir.0.join(TERMINALS_FILE).exists());
    }

    #[test]
    fn connections_are_counted_per_terminal() {
        let dir = Dir::new();
        let mut registry = Registry::open(&dir.0).unwrap();
        let now = Instant::now();
        let code = registry.issue_code(now).unwrap();
        let id = registry
            .register(&request(&code, "B"), now)
            .unwrap()
            .terminal_id;
        registry.connect(id);
        registry.connect(id);
        registry.disconnect(id);
        assert_eq!(registry.list()[0].connections, 1);
        registry.disconnect(id);
        registry.disconnect(id);
        assert_eq!(registry.list()[0].connections, 0);
    }

    #[test]
    fn secrets_are_not_printed_by_debug() {
        let key = TerminalKey::new("secret");
        assert_eq!(format!("{key:?}"), "TerminalKey(..)");
        let code = EnrollmentCode::new("ABCD-EFGH-JKLM");
        assert!(!format!("{:?}", request(&code, "B")).contains("ABCD"));
    }
}
