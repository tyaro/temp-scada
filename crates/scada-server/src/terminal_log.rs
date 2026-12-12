//! The terminal log of the server (段階 3 A1, design §5.4.6): one row of
//! `terminal_events` in `terminal-log.db` per pairing decision, registration
//! and revocation.
//!
//! The list of terminals is `terminals.json`; the log follows it. A
//! registration (and a revocation) is one sequence: the **attempt row**,
//! then `terminals.json` is stored, then the **commit row**. When storing
//! fails the **abort row** is written. An attempt row that has neither when
//! the core starts is settled against `terminals.json` before the pairing
//! and the revocation are offered (rows marked `recovered`), so the log never
//! stays at odds with the list:
//!
//! - stopped after the attempt row, before the list was stored: the terminal
//!   is not listed → aborted;
//! - stopped after the list was stored, before the commit row: the terminal
//!   is listed → committed.
//!
//! A log that cannot be opened, whose schema is not this version, or whose
//! settling rows cannot be written is left untouched and refuses approvals
//! with `record_failed`. A revocation is not refused (#527 owner: closing
//! comes before the log): without its rows the terminal is revoked with the
//! unlogged mark in `terminals.json`, and the start-up check (or the next
//! logged change) adds its `revoke_committed` row, marked `recovered`, and
//! clears the mark.

use std::collections::HashMap;
use std::fmt;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OpenFlags};

use crate::error::{ErrorCode, ServerError};
use crate::ids::{PairingId, TerminalId};
use crate::tagout::UNAUTHENTICATED_USER;
use crate::terminals::{Registry, Revocation, TerminalKey};

/// The terminal log in the profile directory (未決 5.4.11 の 2: a new file,
/// apart from the write record).
pub const TERMINAL_LOG_DB: &str = "terminal-log.db";
const SCHEMA_VERSION: i64 = 2;
const BUSY_TIMEOUT: Duration = Duration::from_secs(2);
/// The hex digits of the key hash a row keeps (design §5.4.6).
const KEY_DIGEST_CHARS: usize = 8;

/// The kind of a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum LogKind {
    PairingApproved,
    PairingRefused,
    PairingExpired,
    PairingCancelled,
    PairingMismatch,
    PairingSuperseded,
    PairingLocked,
    RegisterAttempt,
    RegisterAborted,
    RegisterCommitted,
    RevokeAttempt,
    RevokeAborted,
    RevokeCommitted,
}

impl LogKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::PairingApproved => "pairing_approved",
            Self::PairingRefused => "pairing_refused",
            Self::PairingExpired => "pairing_expired",
            Self::PairingCancelled => "pairing_cancelled",
            Self::PairingMismatch => "pairing_mismatch",
            Self::PairingSuperseded => "pairing_superseded",
            Self::PairingLocked => "pairing_locked",
            Self::RegisterAttempt => "register_attempt",
            Self::RegisterAborted => "register_aborted",
            Self::RegisterCommitted => "register_committed",
            Self::RevokeAttempt => "revoke_attempt",
            Self::RevokeAborted => "revoke_aborted",
            Self::RevokeCommitted => "revoke_committed",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        [
            Self::PairingApproved,
            Self::PairingRefused,
            Self::PairingExpired,
            Self::PairingCancelled,
            Self::PairingMismatch,
            Self::PairingSuperseded,
            Self::PairingLocked,
            Self::RegisterAttempt,
            Self::RegisterAborted,
            Self::RegisterCommitted,
            Self::RevokeAttempt,
            Self::RevokeAborted,
            Self::RevokeCommitted,
        ]
        .into_iter()
        .find(|kind| kind.as_str() == text)
    }
}

/// One row. `attempt_seq` names the attempt row a commit or abort row
/// settles (an added column: the design's list of columns has no link
/// between them).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct LogRow {
    pub kind: Option<LogKind>,
    pub attempt_seq: Option<i64>,
    pub pairing_id: Option<PairingId>,
    pub terminal_name: Option<String>,
    pub terminal_id: Option<TerminalId>,
    /// The first 8 hex digits of the key's SHA-256 in `terminals.json`.
    pub key_digest: Option<String>,
    pub peer: Option<String>,
    /// The 6 digits of the pairing's number.
    pub number: Option<String>,
    /// `revokedAtMs` of the revocation a `revoke_committed` row keeps: with
    /// `terminal_id`, it tells whether the log already holds a revocation
    /// (#527 owner; an added column).
    pub revoked_at_ms: Option<u64>,
    /// Settled by the start-up check rather than by the sequence itself.
    pub recovered: bool,
}

impl LogRow {
    pub(crate) fn new(kind: LogKind) -> Self {
        Self {
            kind: Some(kind),
            ..Self::default()
        }
    }

    fn kind(&self) -> LogKind {
        self.kind.unwrap_or(LogKind::RegisterAttempt)
    }

    /// The settling row of this attempt row (`seq`).
    fn settle(&self, seq: i64, kind: LogKind, recovered: bool) -> Self {
        Self {
            kind: Some(kind),
            attempt_seq: Some(seq),
            recovered,
            ..self.clone()
        }
    }
}

/// Where rows go: `terminal-log.db`, or the tests' fake.
pub(crate) trait LogStore: Send + fmt::Debug {
    /// Appends a row and returns its `seq`.
    fn append(&mut self, row: &LogRow) -> Result<i64, ServerError>;
    /// The attempt rows no commit or abort row settles, oldest first.
    fn unsettled(&self) -> Result<Vec<(i64, LogRow)>, ServerError>;
    /// Whether a `revoke_committed` row keeps the revocation of `id` at
    /// `revoked_at_ms`.
    fn has_revocation(&self, id: TerminalId, revoked_at_ms: u64) -> Result<bool, ServerError>;
    /// Whether a `revoke_attempt` row of `id` is settled by no commit or
    /// abort row, so the start-up check will settle it.
    fn has_unsettled_revoke_attempt(&self, id: TerminalId) -> Result<bool, ServerError>;
}

/// The registration a pairing completes.
#[derive(Debug, Clone)]
pub(crate) struct Registration {
    pub browser: bool,
    pub pairing_id: PairingId,
    pub name: String,
    pub peer: String,
    pub number: String,
}

/// Test-only stops in the middle of a sequence, standing in for a crash.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Halt {
    AfterAttempt,
    AfterSave,
    /// After the row of an unlogged revocation, before its mark is cleared.
    BeforeMarkCleared,
}

/// The log and the sequences that keep it in step with `terminals.json`.
#[derive(Debug)]
pub(crate) struct TerminalBook {
    store: Option<Box<dyn LogStore>>,
    /// Why approvals and revocations are refused, when they are.
    unusable: Option<String>,
    /// Revocation attempts whose abort row could not be written, by
    /// terminal (#526 Codex): settled before the next revocation of the
    /// same terminal.
    unsettled_revokes: HashMap<TerminalId, (i64, LogRow)>,
    #[cfg(test)]
    pub(crate) halt: Option<Halt>,
}

impl TerminalBook {
    /// Opens `terminal-log.db` of the profile. It never fails: a log that
    /// cannot be used refuses approvals and revocations.
    pub(crate) fn open(dir: &Path) -> Self {
        match SqliteLog::open(dir) {
            Ok(log) => Self::with_store(Box::new(log)),
            Err(error) => Self {
                store: None,
                unusable: Some(error.message),
                unsettled_revokes: HashMap::new(),
                #[cfg(test)]
                halt: None,
            },
        }
    }

    pub(crate) fn with_store(store: Box<dyn LogStore>) -> Self {
        Self {
            store: Some(store),
            unusable: None,
            unsettled_revokes: HashMap::new(),
            #[cfg(test)]
            halt: None,
        }
    }

    /// Refuses everything later (the core's stop).
    pub(crate) fn close(&mut self) {
        self.store = None;
        self.unusable = Some("the server core has been stopped".into());
    }

    /// `record_failed` while approvals and revocations are refused.
    pub(crate) fn usable(&self) -> Result<(), ServerError> {
        match (&self.store, &self.unusable) {
            (Some(_), None) => Ok(()),
            (_, reason) => Err(record_failed(
                reason.as_deref().unwrap_or("the terminal log is not open"),
            )),
        }
    }

    fn store(&mut self) -> Result<&mut Box<dyn LogStore>, ServerError> {
        self.usable()?;
        self.store
            .as_mut()
            .ok_or_else(|| record_failed("the terminal log is not open"))
    }

    fn append(&mut self, row: &LogRow) -> Result<i64, ServerError> {
        self.store()?.append(row)
    }

    /// A row whose loss changes nothing but the log (a decision, an
    /// expiry): a failure is reported on standard error.
    pub(crate) fn note(&mut self, row: &LogRow) {
        if let Err(error) = self.append(row) {
            eprintln!(
                "scada-server: the terminal log did not keep a {} row: {error}",
                row.kind().as_str()
            );
        }
    }

    /// Settles the attempt rows a stopped run left, then the revocations
    /// `terminals.json` marks as unlogged (design §5.4.6, #527 owner). Runs
    /// before the pairing and the revocation are offered.
    pub(crate) fn reconcile(&mut self, registry: &mut Registry) {
        if self.usable().is_err() {
            return;
        }
        if let Err(error) = self
            .try_reconcile(registry)
            .and_then(|()| self.settle_unlogged(registry))
        {
            self.unusable = Some(format!(
                "the terminal log could not be checked against the terminal registry: {}",
                error.message
            ));
        }
    }

    fn try_reconcile(&mut self, registry: &Registry) -> Result<(), ServerError> {
        let attempts = self.store()?.unsettled()?;
        for (seq, mut attempt) in attempts {
            let committed = match (attempt.kind(), attempt.terminal_id) {
                (LogKind::RegisterAttempt, Some(id)) => registry.entry(id).is_some_and(|entry| {
                    attempt
                        .key_digest
                        .as_deref()
                        .is_some_and(|digest| entry.key_hash.starts_with(digest))
                }),
                // A terminal is revoked once. When `terminals.json` marks
                // its revocation as unlogged, that revocation is not this
                // attempt's: this attempt failed (#527 owner, #526 Codex).
                (LogKind::RevokeAttempt, Some(id)) => registry
                    .entry(id)
                    .is_some_and(|entry| entry.revoked && !entry.revoke_unlogged),
                _ => false,
            };
            let kind = match (attempt.kind(), committed) {
                (LogKind::RegisterAttempt, true) => LogKind::RegisterCommitted,
                (LogKind::RegisterAttempt, false) => LogKind::RegisterAborted,
                (_, true) => LogKind::RevokeCommitted,
                (_, false) => LogKind::RevokeAborted,
            };
            if kind == LogKind::RevokeCommitted {
                attempt.revoked_at_ms = attempt
                    .terminal_id
                    .and_then(|id| registry.entry(id))
                    .and_then(|entry| entry.revoked_at_ms);
            }
            self.append(&attempt.settle(seq, kind, true))?;
        }
        Ok(())
    }

    /// Adds the `revoke_committed` row (marked `recovered`) of each
    /// revocation `terminals.json` marks as unlogged, then clears the mark
    /// (#527 owner). A previous attempt on the same terminal whose abort
    /// row is still owed is aborted first: the revocation was not its. The
    /// log tells whether it already holds the row, by the terminal's id and
    /// `revokedAtMs`: a mark a stop or a failed store left after the row is
    /// only cleared, its row never written again.
    fn settle_unlogged(&mut self, registry: &mut Registry) -> Result<(), ServerError> {
        for id in registry.unlogged_revocations() {
            let Some(entry) = registry.entry(id) else {
                continue;
            };
            let Some(revoked_at_ms) = entry.revoked_at_ms else {
                continue;
            };
            let key_digest = key_digest(entry.key_hash);
            if !self.store()?.has_revocation(id, revoked_at_ms)? {
                if let Some((seq, previous)) = self.unsettled_revokes.get(&id).cloned() {
                    self.append(&previous.settle(seq, LogKind::RevokeAborted, false))?;
                    self.unsettled_revokes.remove(&id);
                }
                self.append(&LogRow {
                    kind: Some(LogKind::RevokeCommitted),
                    terminal_id: Some(id),
                    key_digest: Some(key_digest),
                    revoked_at_ms: Some(revoked_at_ms),
                    recovered: true,
                    ..LogRow::default()
                })?;
            }
            #[cfg(test)]
            if self.halt == Some(Halt::BeforeMarkCleared) {
                return Err(halted());
            }
            if let Err(error) = registry.clear_unlogged(id) {
                eprintln!(
                    "scada-server: the revocation of terminal {id} is logged, but its mark in the terminal registry stays: {error}"
                );
            }
        }
        Ok(())
    }

    /// Before a logged change: settles the unlogged revocations once the
    /// log can be written again. A failure leaves the marks for later.
    fn settle_unlogged_now(&mut self, registry: &mut Registry) {
        if self.usable().is_err() {
            return;
        }
        if let Err(error) = self.settle_unlogged(registry) {
            eprintln!(
                "scada-server: the terminal log still cannot keep an unlogged revocation: {error}"
            );
        }
    }

    /// Registers the terminal of a pairing both sides accepted: attempt row
    /// → `terminals.json` → commit row (design §5.4.6). Nothing is listed
    /// when the attempt row or the store fails.
    pub(crate) fn register(
        &mut self,
        registry: &mut Registry,
        registration: &Registration,
    ) -> Result<(TerminalId, TerminalKey), ServerError> {
        self.usable()?;
        self.settle_unlogged_now(registry);
        let new = Registry::new_key()?;
        let attempt = LogRow {
            kind: Some(LogKind::RegisterAttempt),
            pairing_id: Some(registration.pairing_id),
            terminal_name: Some(registration.name.clone()),
            terminal_id: Some(new.id),
            key_digest: Some(new.key_hash[..KEY_DIGEST_CHARS].to_owned()),
            peer: Some(registration.peer.clone()),
            number: Some(registration.number.clone()),
            ..LogRow::default()
        };
        let seq = self.append(&attempt)?;
        #[cfg(test)]
        if self.halt == Some(Halt::AfterAttempt) {
            return Err(halted());
        }
        if let Err(error) = registry.add(
            new.id,
            &registration.name,
            &new.key_hash,
            registration.browser,
        ) {
            if let Err(log) = self.append(&attempt.settle(seq, LogKind::RegisterAborted, false)) {
                // Settled at the next start: the terminal is not listed.
                eprintln!(
                    "scada-server: the terminal log did not keep a register_aborted row: {log}"
                );
            }
            return Err(error);
        }
        #[cfg(test)]
        if self.halt == Some(Halt::AfterSave) {
            return Err(halted());
        }
        if let Err(log) = self.append(&attempt.settle(seq, LogKind::RegisterCommitted, false)) {
            // The terminal is listed: the key is issued, and the row is
            // settled at the next start.
            eprintln!(
                "scada-server: the terminal log did not keep a register_committed row: {log}"
            );
        }
        Ok((new.id, new.key))
    }

    /// Revokes a terminal: attempt row → `revokedAtMs` → commit row. A
    /// revoked terminal is revoked again without a row. A previous attempt
    /// on the same terminal whose abort row could not be written is settled
    /// first (#526 Codex).
    ///
    /// Closing comes before the log (#527 owner): when the log cannot be
    /// used, the previous attempt cannot be settled or the attempt row
    /// cannot be written, no row is written and the terminal is revoked
    /// with the unlogged mark in `terminals.json` (`logged: false`). Only a
    /// failure to store `terminals.json` revokes nothing.
    pub(crate) fn revoke(
        &mut self,
        registry: &mut Registry,
        id: TerminalId,
    ) -> Result<Revocation, ServerError> {
        self.settle_unlogged_now(registry);
        let entry = registry.entry(id).ok_or_else(|| {
            ServerError::new(ErrorCode::UnknownTerminal, format!("no terminal {id}"))
        })?;
        if entry.revoked {
            // Logged only when the log holds the committed row (#527 owner).
            let revoke_unlogged = entry.revoke_unlogged;
            let logged = entry
                .revoked_at_ms
                .is_some_and(|at| self.holds_revocation(id, at));
            return Ok(Revocation {
                logged,
                // Only an attempt row the log actually holds is settled at
                // start; a revocation from before the log (no row, no mark)
                // or an unreadable log is not promised (#527 owner).
                settles_at_start: !logged
                    && !revoke_unlogged
                    && self.holds_unsettled_revoke_attempt(id),
            });
        }
        let attempt = LogRow {
            kind: Some(LogKind::RevokeAttempt),
            terminal_id: Some(id),
            key_digest: Some(key_digest(entry.key_hash)),
            ..LogRow::default()
        };
        let seq = match self.revoke_attempt(id, &attempt) {
            Ok(seq) => seq,
            Err(log) => {
                registry.revoke_unlogged(id)?;
                eprintln!(
                    "scada-server: terminal {id} is revoked, but the terminal log did not keep it (added later): {log}"
                );
                return Ok(Revocation {
                    logged: false,
                    settles_at_start: false,
                });
            }
        };
        #[cfg(test)]
        if self.halt == Some(Halt::AfterAttempt) {
            return Err(halted());
        }
        if let Err(error) = registry.revoke(id) {
            if let Err(log) = self.append(&attempt.settle(seq, LogKind::RevokeAborted, false)) {
                eprintln!(
                    "scada-server: the terminal log did not keep a revoke_aborted row: {log}"
                );
                self.unsettled_revokes.insert(id, (seq, attempt));
            }
            return Err(error);
        }
        #[cfg(test)]
        if self.halt == Some(Halt::AfterSave) {
            return Err(halted());
        }
        let committed = LogRow {
            revoked_at_ms: registry.entry(id).and_then(|entry| entry.revoked_at_ms),
            ..attempt.settle(seq, LogKind::RevokeCommitted, false)
        };
        if let Err(log) = self.append(&committed) {
            // Revoked; the start-up check settles the attempt row.
            eprintln!("scada-server: the terminal log did not keep a revoke_committed row: {log}");
            return Ok(Revocation {
                logged: false,
                settles_at_start: true,
            });
        }
        Ok(Revocation {
            logged: true,
            settles_at_start: false,
        })
    }

    /// Whether the log holds the revocation of `id` at `revoked_at_ms`;
    /// `false` when it cannot be read.
    fn holds_revocation(&mut self, id: TerminalId, revoked_at_ms: u64) -> bool {
        self.store()
            .and_then(|store| store.has_revocation(id, revoked_at_ms))
            .unwrap_or(false)
    }

    /// Whether the log holds an unsettled `revoke_attempt` row of `id`;
    /// `false` when it cannot be read.
    fn holds_unsettled_revoke_attempt(&mut self, id: TerminalId) -> bool {
        self.store()
            .and_then(|store| store.has_unsettled_revoke_attempt(id))
            .unwrap_or(false)
    }

    /// Settles a previous attempt on `id` still owed its abort row, then
    /// writes the attempt row. Nothing else is written on failure.
    fn revoke_attempt(&mut self, id: TerminalId, attempt: &LogRow) -> Result<i64, ServerError> {
        self.usable()?;
        if let Some((seq, previous)) = self.unsettled_revokes.get(&id).cloned() {
            self.append(&previous.settle(seq, LogKind::RevokeAborted, false))?;
            self.unsettled_revokes.remove(&id);
        }
        self.append(attempt)
    }
}

#[cfg(test)]
fn halted() -> ServerError {
    ServerError::new(ErrorCode::Internal, "the test stopped the sequence here")
}

/// The first hex digits of a key hash a row keeps.
fn key_digest(key_hash: &str) -> String {
    key_hash[..KEY_DIGEST_CHARS.min(key_hash.len())].to_owned()
}

pub(crate) fn record_failed(detail: &str) -> ServerError {
    ServerError::new(
        ErrorCode::RecordFailed,
        format!("the terminal log cannot be used, so nothing is changed: {detail}"),
    )
}

/// `terminal-log.db`.
#[derive(Debug)]
struct SqliteLog {
    conn: Connection,
}

impl SqliteLog {
    fn open(dir: &Path) -> Result<Self, ServerError> {
        let path = dir.join(TERMINAL_LOG_DB);
        let exists = path
            .try_exists()
            .map_err(|e| ServerError::storage("cannot look for the terminal log", e))?;
        let conn = if exists {
            let conn = Connection::open_with_flags(
                &path,
                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .map_err(|e| corrupt("cannot open", e))?;
            let version: i64 = conn
                .query_row("PRAGMA user_version", [], |row| row.get(0))
                .map_err(|e| corrupt("cannot read", e))?;
            if version != SCHEMA_VERSION {
                return Err(ServerError::new(
                    ErrorCode::ProfileCorrupt,
                    format!("{TERMINAL_LOG_DB} has an unsupported schema version {version}"),
                ));
            }
            conn
        } else {
            let conn = Connection::open(&path)
                .map_err(|e| ServerError::storage("cannot create the terminal log", e))?;
            create_schema(&conn)?;
            conn
        };
        conn.busy_timeout(BUSY_TIMEOUT)
            .map_err(|e| record_failed(&e.to_string()))?;
        Ok(Self { conn })
    }
}

impl LogStore for SqliteLog {
    fn append(&mut self, row: &LogRow) -> Result<i64, ServerError> {
        self.conn
            .execute(
                "INSERT INTO terminal_events (at_ms, kind, attempt_seq, pairing_id, terminal_name, \
                 terminal_id, key_digest, peer, number, user, recovered, revoked_at_ms) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    i64::try_from(now_ms()).unwrap_or(i64::MAX),
                    row.kind().as_str(),
                    row.attempt_seq,
                    row.pairing_id.map(|id| id.to_string()),
                    row.terminal_name,
                    row.terminal_id.map(|id| id.to_string()),
                    row.key_digest,
                    row.peer,
                    row.number,
                    UNAUTHENTICATED_USER,
                    row.recovered,
                    row.revoked_at_ms.map(sql_ms),
                ],
            )
            .map_err(|e| record_failed(&e.to_string()))?;
        Ok(self.conn.last_insert_rowid())
    }

    fn unsettled(&self) -> Result<Vec<(i64, LogRow)>, ServerError> {
        let failed = |e: rusqlite::Error| record_failed(&e.to_string());
        let mut statement = self
            .conn
            .prepare(
                "SELECT seq, kind, pairing_id, terminal_name, terminal_id, key_digest, peer, number \
                 FROM terminal_events a \
                 WHERE kind IN ('register_attempt', 'revoke_attempt') \
                 AND NOT EXISTS (SELECT 1 FROM terminal_events b WHERE b.attempt_seq = a.seq) \
                 ORDER BY seq",
            )
            .map_err(failed)?;
        let rows = statement
            .query_map([], |row| {
                let kind: String = row.get(1)?;
                let pairing_id: Option<String> = row.get(2)?;
                let terminal_id: Option<String> = row.get(4)?;
                Ok((
                    row.get::<_, i64>(0)?,
                    LogRow {
                        kind: LogKind::parse(&kind),
                        attempt_seq: None,
                        pairing_id: pairing_id.and_then(|id| id.parse().ok()),
                        terminal_name: row.get(3)?,
                        terminal_id: terminal_id.and_then(|id| id.parse().ok()),
                        key_digest: row.get(5)?,
                        peer: row.get(6)?,
                        number: row.get(7)?,
                        revoked_at_ms: None,
                        recovered: false,
                    },
                ))
            })
            .map_err(failed)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(failed)
    }

    fn has_revocation(&self, id: TerminalId, revoked_at_ms: u64) -> Result<bool, ServerError> {
        self.conn
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM terminal_events \
                 WHERE kind = 'revoke_committed' AND terminal_id = ?1 AND revoked_at_ms = ?2)",
                params![id.to_string(), sql_ms(revoked_at_ms)],
                |row| row.get(0),
            )
            .map_err(|e| record_failed(&e.to_string()))
    }

    fn has_unsettled_revoke_attempt(&self, id: TerminalId) -> Result<bool, ServerError> {
        self.conn
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM terminal_events a                  WHERE kind = 'revoke_attempt' AND terminal_id = ?1                  AND NOT EXISTS (SELECT 1 FROM terminal_events b WHERE b.attempt_seq = a.seq))",
                params![id.to_string()],
                |row| row.get(0),
            )
            .map_err(|e| record_failed(&e.to_string()))
    }
}

fn sql_ms(ms: u64) -> i64 {
    i64::try_from(ms).unwrap_or(i64::MAX)
}

fn create_schema(conn: &Connection) -> Result<(), ServerError> {
    conn.execute_batch(&format!(
        "BEGIN;
         CREATE TABLE terminal_events (
             seq INTEGER PRIMARY KEY AUTOINCREMENT,
             at_ms INTEGER NOT NULL,
             kind TEXT NOT NULL,
             attempt_seq INTEGER,
             pairing_id TEXT,
             terminal_name TEXT,
             terminal_id TEXT,
             key_digest TEXT,
             peer TEXT,
             number TEXT,
             user TEXT NOT NULL,
             recovered INTEGER NOT NULL DEFAULT 0,
             revoked_at_ms INTEGER
         );
         CREATE INDEX terminal_events_attempt ON terminal_events (attempt_seq);
         CREATE INDEX terminal_events_terminal ON terminal_events (terminal_id);
         PRAGMA user_version = {SCHEMA_VERSION};
         COMMIT;"
    ))
    .map_err(|e| ServerError::storage("cannot create the terminal log", e))
}

fn corrupt(what: &str, e: rusqlite::Error) -> ServerError {
    ServerError::new(
        ErrorCode::ProfileCorrupt,
        format!("{what} {TERMINAL_LOG_DB}: {e}"),
    )
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
pub(crate) mod fake {
    //! The tests' log: rows in memory, with kinds that fail to be written.

    use std::collections::HashSet;
    use std::sync::{Arc, Mutex};

    use super::{LogKind, LogRow, LogStore};
    use crate::error::{ErrorCode, ServerError};
    use crate::ids::TerminalId;

    #[derive(Debug, Default)]
    pub(crate) struct Inner {
        pub rows: Vec<(i64, LogRow)>,
        /// Rows of these kinds are not written.
        pub failing: HashSet<LogKind>,
        /// No row is written.
        pub broken: bool,
    }

    /// Clones share the rows, so a test keeps one after handing the other
    /// to a book, and a "restarted" book reads the same rows.
    #[derive(Debug, Default, Clone)]
    pub(crate) struct FakeLog(pub Arc<Mutex<Inner>>);

    impl FakeLog {
        pub(crate) fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
            self.0.lock().unwrap()
        }

        pub(crate) fn fail(&self, kind: LogKind) {
            self.inner().failing.insert(kind);
        }

        pub(crate) fn heal(&self) {
            let mut inner = self.inner();
            inner.failing.clear();
            inner.broken = false;
        }

        /// The kinds written, in order, with the recovered mark.
        pub(crate) fn kinds(&self) -> Vec<(LogKind, bool)> {
            self.inner()
                .rows
                .iter()
                .map(|(_, row)| (row.kind.unwrap(), row.recovered))
                .collect()
        }
    }

    impl LogStore for FakeLog {
        fn append(&mut self, row: &LogRow) -> Result<i64, ServerError> {
            let mut inner = self.inner();
            if inner.broken || inner.failing.contains(&row.kind.unwrap()) {
                return Err(ServerError::new(
                    ErrorCode::RecordFailed,
                    "the test's fake log fails",
                ));
            }
            let seq = i64::try_from(inner.rows.len()).unwrap() + 1;
            inner.rows.push((seq, row.clone()));
            Ok(seq)
        }

        fn unsettled(&self) -> Result<Vec<(i64, LogRow)>, ServerError> {
            let inner = self.inner();
            Ok(inner
                .rows
                .iter()
                .filter(|(seq, row)| {
                    matches!(
                        row.kind,
                        Some(LogKind::RegisterAttempt | LogKind::RevokeAttempt)
                    ) && !inner
                        .rows
                        .iter()
                        .any(|(_, other)| other.attempt_seq == Some(*seq))
                })
                .cloned()
                .collect())
        }

        fn has_revocation(&self, id: TerminalId, revoked_at_ms: u64) -> Result<bool, ServerError> {
            let inner = self.inner();
            if inner.broken {
                return Err(ServerError::new(
                    ErrorCode::RecordFailed,
                    "the test's fake log fails",
                ));
            }
            Ok(inner.rows.iter().any(|(_, row)| {
                row.kind == Some(LogKind::RevokeCommitted)
                    && row.terminal_id == Some(id)
                    && row.revoked_at_ms == Some(revoked_at_ms)
            }))
        }

        fn has_unsettled_revoke_attempt(&self, id: TerminalId) -> Result<bool, ServerError> {
            if self.inner().broken {
                return Err(ServerError::new(
                    ErrorCode::RecordFailed,
                    "the test's fake log fails",
                ));
            }
            Ok(self.unsettled()?.iter().any(|(_, row)| {
                row.kind == Some(LogKind::RevokeAttempt) && row.terminal_id == Some(id)
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::fake::FakeLog;
    use super::*;
    use crate::ids::PairingId;

    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "scada-server-terminal-log-{}",
                uuid::Uuid::now_v7()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn registration() -> Registration {
        Registration {
            pairing_id: PairingId::generate(),
            browser: false,
            name: "panel-1".into(),
            peer: "192.0.2.10".into(),
            number: "012345".into(),
        }
    }

    fn book(log: &FakeLog) -> TerminalBook {
        TerminalBook::with_store(Box::new(log.clone()))
    }

    /// The log holds the committed row.
    const LOGGED: Revocation = Revocation {
        logged: true,
        settles_at_start: false,
    };
    /// `terminals.json` keeps the unlogged mark.
    const MARKED: Revocation = Revocation {
        logged: false,
        settles_at_start: false,
    };
    /// The log holds the attempt row only.
    const AT_START: Revocation = Revocation {
        logged: false,
        settles_at_start: true,
    };

    use LogKind::*;

    #[test]
    fn a_registration_writes_the_attempt_then_the_commit() {
        let dir = Dir::new();
        let mut registry = Registry::open(&dir.0).unwrap();
        let log = FakeLog::default();
        let mut book = book(&log);
        let (id, key) = book.register(&mut registry, &registration()).unwrap();
        assert_eq!(registry.authenticate(key.as_str()).unwrap(), id);
        assert_eq!(
            log.kinds(),
            vec![(RegisterAttempt, false), (RegisterCommitted, false)]
        );
        let rows = &log.inner().rows;
        assert_eq!(rows[1].1.attempt_seq, Some(rows[0].0));
        let digest = rows[0].1.key_digest.clone().unwrap();
        assert_eq!(digest.len(), 8);
        assert!(registry.entry(id).unwrap().key_hash.starts_with(&digest));
    }

    #[test]
    fn no_attempt_row_no_registration() {
        let dir = Dir::new();
        let mut registry = Registry::open(&dir.0).unwrap();
        let log = FakeLog::default();
        log.fail(RegisterAttempt);
        let error = book(&log)
            .register(&mut registry, &registration())
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::RecordFailed);
        assert!(registry.list().is_empty());
        assert!(log.kinds().is_empty());
    }

    #[test]
    fn a_failed_store_after_the_attempt_is_aborted_and_not_listed() {
        let dir = Dir::new();
        let mut registry = Registry::open(&dir.0).unwrap();
        registry.fail_persist = true;
        let log = FakeLog::default();
        let error = book(&log)
            .register(&mut registry, &registration())
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::StorageFailed);
        assert!(registry.list().is_empty());
        assert_eq!(
            log.kinds(),
            vec![(RegisterAttempt, false), (RegisterAborted, false)]
        );
    }

    #[test]
    fn a_stop_after_the_attempt_is_aborted_at_the_next_start() {
        let dir = Dir::new();
        let log = FakeLog::default();
        {
            let mut registry = Registry::open(&dir.0).unwrap();
            let mut book = book(&log);
            book.halt = Some(Halt::AfterAttempt);
            book.register(&mut registry, &registration()).unwrap_err();
        }
        // The next start.
        let mut registry = Registry::open(&dir.0).unwrap();
        let mut book = book(&log);
        book.reconcile(&mut registry);
        book.usable().unwrap();
        assert!(registry.list().is_empty());
        assert_eq!(
            log.kinds(),
            vec![(RegisterAttempt, false), (RegisterAborted, true)]
        );
    }

    #[test]
    fn a_stop_after_the_store_is_committed_at_the_next_start() {
        let dir = Dir::new();
        let log = FakeLog::default();
        {
            let mut registry = Registry::open(&dir.0).unwrap();
            let mut book = book(&log);
            book.halt = Some(Halt::AfterSave);
            book.register(&mut registry, &registration()).unwrap_err();
        }
        let mut registry = Registry::open(&dir.0).unwrap();
        let mut book = book(&log);
        book.reconcile(&mut registry);
        assert_eq!(registry.list().len(), 1);
        assert_eq!(
            log.kinds(),
            vec![(RegisterAttempt, false), (RegisterCommitted, true)]
        );
        // Settled once: another start adds nothing.
        let mut again = TerminalBook::with_store(Box::new(log.clone()));
        again.reconcile(&mut registry);
        assert_eq!(log.kinds().len(), 2);
    }

    #[test]
    fn a_lost_commit_row_still_issues_the_key_and_is_settled_later() {
        let dir = Dir::new();
        let log = FakeLog::default();
        let mut registry = Registry::open(&dir.0).unwrap();
        log.fail(RegisterCommitted);
        let (id, key) = book(&log).register(&mut registry, &registration()).unwrap();
        assert_eq!(registry.authenticate(key.as_str()).unwrap(), id);
        assert_eq!(log.kinds(), vec![(RegisterAttempt, false)]);
        log.heal();
        drop(registry);
        let mut registry = Registry::open(&dir.0).unwrap();
        book(&log).reconcile(&mut registry);
        assert_eq!(
            log.kinds(),
            vec![(RegisterAttempt, false), (RegisterCommitted, true)]
        );
    }

    fn registered(dir: &Dir) -> (Registry, TerminalId) {
        let mut registry = Registry::open(&dir.0).unwrap();
        let new = Registry::new_key().unwrap();
        registry
            .add(new.id, "panel-1", &new.key_hash, false)
            .unwrap();
        (registry, new.id)
    }

    #[test]
    fn a_revocation_writes_the_attempt_then_the_commit() {
        let dir = Dir::new();
        let (mut registry, id) = registered(&dir);
        let log = FakeLog::default();
        let mut book = book(&log);
        book.revoke(&mut registry, id).unwrap();
        assert!(registry.entry(id).unwrap().revoked);
        // Revoking again writes nothing.
        book.revoke(&mut registry, id).unwrap();
        assert_eq!(
            log.kinds(),
            vec![(RevokeAttempt, false), (RevokeCommitted, false)]
        );
    }

    fn registered_with_key(dir: &Dir) -> (Registry, TerminalId, TerminalKey) {
        let mut registry = Registry::open(&dir.0).unwrap();
        let new = Registry::new_key().unwrap();
        registry
            .add(new.id, "panel-1", &new.key_hash, false)
            .unwrap();
        (registry, new.id, new.key)
    }

    /// The mark as `terminals.json` keeps it, read from the file.
    fn stored_mark(dir: &Dir, id: TerminalId) -> bool {
        Registry::open(&dir.0)
            .unwrap()
            .entry(id)
            .unwrap()
            .revoke_unlogged
    }

    fn a_log_of_another_version(dir: &Dir) {
        let conn = Connection::open(dir.0.join(TERMINAL_LOG_DB)).unwrap();
        conn.execute_batch("PRAGMA user_version = 99;").unwrap();
    }

    /// #527 owner: closing comes before the log. Without its attempt row
    /// (a log that cannot be opened, or a row that cannot be written) the
    /// terminal is still revoked, its key refused, with the mark in
    /// `terminals.json` and `logged: false` in the answer.
    #[test]
    fn a_revocation_the_log_cannot_keep_still_takes_effect() {
        for broken_file in [false, true] {
            let dir = Dir::new();
            let (mut registry, id, key) = registered_with_key(&dir);
            let log = FakeLog::default();
            let mut book = if broken_file {
                a_log_of_another_version(&dir);
                TerminalBook::open(&dir.0)
            } else {
                log.fail(RevokeAttempt);
                book(&log)
            };
            let answer = book.revoke(&mut registry, id).unwrap();
            assert_eq!(answer, MARKED);
            assert!(registry.entry(id).unwrap().revoked);
            let error = registry.authenticate(key.as_str()).unwrap_err();
            assert_eq!(error.code, ErrorCode::UnknownTerminal);
            assert!(stored_mark(&dir, id));
            let body = fs::read_to_string(dir.0.join(crate::TERMINALS_FILE)).unwrap();
            assert!(body.contains("\"revokeUnlogged\": true"), "{body}");
            assert!(log.kinds().is_empty());
            // Asked again: revoked; unlogged while the log cannot be used,
            // logged once a row can be written (only attempt rows fail).
            let again = book.revoke(&mut registry, id).unwrap();
            assert_eq!(again, if broken_file { MARKED } else { LOGGED });
            if !broken_file {
                assert_eq!(log.kinds(), vec![(RevokeCommitted, true)]);
                assert!(!stored_mark(&dir, id));
            }
        }
    }

    #[test]
    fn an_unlogged_revocation_is_logged_at_the_next_start() {
        let dir = Dir::new();
        let (mut registry, id) = registered(&dir);
        let log = FakeLog::default();
        log.fail(RevokeAttempt);
        book(&log).revoke(&mut registry, id).unwrap();
        drop(registry);

        // A start whose log still cannot keep the row: the mark stays, and
        // approvals are refused.
        log.heal();
        log.fail(RevokeCommitted);
        let mut registry = Registry::open(&dir.0).unwrap();
        let mut restarted = book(&log);
        restarted.reconcile(&mut registry);
        assert_eq!(
            restarted.usable().unwrap_err().code,
            ErrorCode::RecordFailed
        );
        assert!(stored_mark(&dir, id));
        assert!(log.kinds().is_empty());
        drop(registry);

        // The next start that can: the row, marked recovered; the mark goes.
        log.heal();
        let mut registry = Registry::open(&dir.0).unwrap();
        book(&log).reconcile(&mut registry);
        assert_eq!(log.kinds(), vec![(RevokeCommitted, true)]);
        let row = log.inner().rows[0].1.clone();
        assert_eq!(row.terminal_id, Some(id));
        assert_eq!(row.attempt_seq, None);
        assert!(registry
            .entry(id)
            .unwrap()
            .key_hash
            .starts_with(row.key_digest.as_deref().unwrap()));
        assert!(!stored_mark(&dir, id));
        assert!(registry.entry(id).unwrap().revoked);
        // Settled once.
        book(&log).reconcile(&mut registry);
        assert_eq!(log.kinds().len(), 1);
    }

    #[test]
    fn an_unlogged_revocation_with_the_real_log_is_logged_once_it_opens() {
        let dir = Dir::new();
        let (mut registry, id) = registered(&dir);
        a_log_of_another_version(&dir);
        let mut book = TerminalBook::open(&dir.0);
        book.revoke(&mut registry, id).unwrap();
        drop(registry);
        // Still the other version: left untouched, the mark stays.
        let mut registry = Registry::open(&dir.0).unwrap();
        TerminalBook::open(&dir.0).reconcile(&mut registry);
        assert!(stored_mark(&dir, id));
        // The operator set the old log aside: a new one gets the row.
        fs::remove_file(dir.0.join(TERMINAL_LOG_DB)).unwrap();
        TerminalBook::open(&dir.0).reconcile(&mut registry);
        assert!(!stored_mark(&dir, id));
        let log = SqliteLog::open(&dir.0).unwrap();
        let kinds: Vec<(String, bool)> = log
            .conn
            .prepare("SELECT kind, recovered FROM terminal_events ORDER BY seq")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(kinds, vec![("revoke_committed".to_owned(), true)]);
    }

    /// Once the log can be written again in the same run, the next logged
    /// change first adds the unlogged revocation's row. A mark that cannot
    /// be cleared stays without a second row.
    #[test]
    fn an_unlogged_revocation_is_logged_before_the_next_logged_change() {
        let dir = Dir::new();
        let (mut registry, first) = registered(&dir);
        let second = {
            let new = Registry::new_key().unwrap();
            registry
                .add(new.id, "panel-2", &new.key_hash, false)
                .unwrap();
            new.id
        };
        let log = FakeLog::default();
        let mut book = book(&log);
        log.fail(RevokeAttempt);
        book.revoke(&mut registry, first).unwrap();
        log.heal();

        registry.fail_persist = true;
        book.register(&mut registry, &registration()).unwrap_err();
        assert_eq!(log.kinds()[0], (RevokeCommitted, true));
        assert!(registry.entry(first).unwrap().revoke_unlogged);
        registry.fail_persist = false;

        let answer = book.revoke(&mut registry, second).unwrap();
        assert_eq!(answer, LOGGED);
        assert!(!stored_mark(&dir, first));
        assert_eq!(
            log.kinds(),
            vec![
                (RevokeCommitted, true),
                (RegisterAttempt, false),
                (RegisterAborted, false),
                (RevokeAttempt, false),
                (RevokeCommitted, false),
            ]
        );
    }

    fn committed_rows(log: &FakeLog) -> usize {
        log.kinds()
            .iter()
            .filter(|(kind, _)| *kind == RevokeCommitted)
            .count()
    }

    /// #527 owner (P2): a stop after the row of an unlogged revocation and
    /// before its mark is cleared leaves the mark; the next start finds the
    /// row in the log by the terminal and `revokedAtMs`, clears the mark
    /// and writes no second row.
    #[test]
    fn a_stop_before_the_mark_is_cleared_logs_the_revocation_once() {
        let dir = Dir::new();
        let (mut registry, id) = registered(&dir);
        let log = FakeLog::default();
        log.fail(RevokeAttempt);
        book(&log).revoke(&mut registry, id).unwrap();
        log.heal();
        drop(registry);

        let mut registry = Registry::open(&dir.0).unwrap();
        let mut stopped = book(&log);
        stopped.halt = Some(Halt::BeforeMarkCleared);
        stopped.reconcile(&mut registry);
        assert_eq!(log.kinds(), vec![(RevokeCommitted, true)]);
        assert!(stored_mark(&dir, id));
        drop(registry);

        let mut registry = Registry::open(&dir.0).unwrap();
        let mut restarted = book(&log);
        restarted.reconcile(&mut registry);
        restarted.usable().unwrap();
        assert_eq!(log.kinds(), vec![(RevokeCommitted, true)]);
        let row = log.inner().rows[0].1.clone();
        assert_eq!(row.revoked_at_ms, registry.entry(id).unwrap().revoked_at_ms);
        assert!(!stored_mark(&dir, id));
        assert_eq!(restarted.revoke(&mut registry, id).unwrap(), LOGGED);
    }

    /// #527 owner (P2): however often the store that clears the mark fails,
    /// and whatever starts come between, the revocation keeps one row.
    #[test]
    fn a_mark_that_cannot_be_cleared_never_gets_a_second_row() {
        let dir = Dir::new();
        let (mut registry, id) = registered(&dir);
        let log = FakeLog::default();
        log.fail(RevokeAttempt);
        book(&log).revoke(&mut registry, id).unwrap();
        log.heal();
        drop(registry);

        for _ in 0..3 {
            let mut registry = Registry::open(&dir.0).unwrap();
            registry.fail_persist = true;
            let mut book = book(&log);
            book.reconcile(&mut registry);
            // The next logged change in the same run tries again.
            book.register(&mut registry, &registration()).unwrap_err();
            assert_eq!(book.revoke(&mut registry, id).unwrap(), LOGGED);
            assert_eq!(committed_rows(&log), 1);
            assert!(stored_mark(&dir, id));
        }

        let mut registry = Registry::open(&dir.0).unwrap();
        book(&log).reconcile(&mut registry);
        assert_eq!(committed_rows(&log), 1);
        assert!(!stored_mark(&dir, id));
    }

    /// #527 owner (P3): `logged` is `true` only when the log holds the
    /// committed row. Without it the answer says the start-up check
    /// settles the attempt row, also when the terminal is revoked again;
    /// once the check has added the row, revoking again answers logged.
    #[test]
    fn a_revocation_without_its_committed_row_is_not_logged_until_settled() {
        let dir = Dir::new();
        let (mut registry, id) = registered(&dir);
        let log = FakeLog::default();
        log.fail(RevokeCommitted);
        let mut book = book(&log);
        assert_eq!(book.revoke(&mut registry, id).unwrap(), AT_START);
        assert!(registry.entry(id).unwrap().revoked);
        assert!(!stored_mark(&dir, id));
        assert_eq!(book.revoke(&mut registry, id).unwrap(), AT_START);
        log.heal();
        assert_eq!(book.revoke(&mut registry, id).unwrap(), AT_START);
        assert_eq!(log.kinds(), vec![(RevokeAttempt, false)]);
        drop(book);
        drop(registry);

        let mut registry = Registry::open(&dir.0).unwrap();
        let mut restarted = TerminalBook::with_store(Box::new(log.clone()));
        restarted.reconcile(&mut registry);
        assert_eq!(
            log.kinds(),
            vec![(RevokeAttempt, false), (RevokeCommitted, true)]
        );
        assert_eq!(restarted.revoke(&mut registry, id).unwrap(), LOGGED);
        assert_eq!(log.kinds().len(), 2);
    }

    /// #527 owner (P3): a terminal revoked before the log existed has only
    /// `revokedAtMs` in `terminals.json`: no attempt row, no mark. Nothing
    /// adds its row at start, so revoking it again says so.
    #[test]
    fn a_revocation_from_before_the_log_is_not_promised_at_start() {
        let dir = Dir::new();
        let (mut registry, id) = registered(&dir);
        registry.revoke(id).unwrap();
        drop(registry);

        let log = FakeLog::default();
        let expected = Revocation {
            logged: false,
            settles_at_start: false,
        };
        for _ in 0..2 {
            let mut registry = Registry::open(&dir.0).unwrap();
            let entry = registry.entry(id).unwrap();
            assert!(entry.revoked && !entry.revoke_unlogged);
            let mut restarted = book(&log);
            restarted.reconcile(&mut registry);
            assert_eq!(restarted.revoke(&mut registry, id).unwrap(), expected);
            assert!(log.kinds().is_empty());
        }
    }

    /// #527 owner (P3): when the log cannot be asked, the start-up check is
    /// not promised even though an attempt row may exist.
    #[test]
    fn revoking_again_with_an_unreadable_log_does_not_promise_the_start() {
        let dir = Dir::new();
        let (mut registry, id) = registered(&dir);
        let log = FakeLog::default();
        log.fail(RevokeCommitted);
        let mut book = book(&log);
        assert_eq!(book.revoke(&mut registry, id).unwrap(), AT_START);
        log.inner().broken = true;
        assert_eq!(
            book.revoke(&mut registry, id).unwrap(),
            Revocation {
                logged: false,
                settles_at_start: false,
            }
        );
    }

    /// Storing `terminals.json` is what revokes: when it fails nothing is
    /// revoked or marked, logged or not.
    #[test]
    fn a_failed_store_of_an_unlogged_revocation_revokes_nothing() {
        let dir = Dir::new();
        let (mut registry, id, key) = registered_with_key(&dir);
        registry.fail_persist = true;
        let log = FakeLog::default();
        log.fail(RevokeAttempt);
        let error = book(&log).revoke(&mut registry, id).unwrap_err();
        assert_eq!(error.code, ErrorCode::StorageFailed);
        let entry = registry.entry(id).unwrap();
        assert!(!entry.revoked && !entry.revoke_unlogged);
        assert_eq!(registry.authenticate(key.as_str()).unwrap(), id);
        assert!(log.kinds().is_empty());
    }

    #[test]
    fn a_failed_revocation_store_is_aborted_and_the_terminal_stays() {
        let dir = Dir::new();
        let (mut registry, id) = registered(&dir);
        registry.fail_persist = true;
        let log = FakeLog::default();
        let error = book(&log).revoke(&mut registry, id).unwrap_err();
        assert_eq!(error.code, ErrorCode::StorageFailed);
        assert!(!registry.entry(id).unwrap().revoked);
        assert_eq!(
            log.kinds(),
            vec![(RevokeAttempt, false), (RevokeAborted, false)]
        );
    }

    #[test]
    fn a_stopped_revocation_is_settled_by_the_list_at_the_next_start() {
        for (halt, settled) in [
            (Halt::AfterAttempt, RevokeAborted),
            (Halt::AfterSave, RevokeCommitted),
        ] {
            let dir = Dir::new();
            let log = FakeLog::default();
            let id = {
                let (mut registry, id) = registered(&dir);
                let mut book = book(&log);
                book.halt = Some(halt);
                book.revoke(&mut registry, id).unwrap_err();
                id
            };
            let mut registry = Registry::open(&dir.0).unwrap();
            book(&log).reconcile(&mut registry);
            assert_eq!(
                registry.entry(id).unwrap().revoked,
                settled == RevokeCommitted
            );
            assert_eq!(
                log.kinds(),
                vec![(RevokeAttempt, false), (settled, true)],
                "{halt:?}"
            );
        }
    }

    #[test]
    fn a_lost_revocation_commit_row_is_settled_later() {
        let dir = Dir::new();
        let (mut registry, id) = registered(&dir);
        let log = FakeLog::default();
        log.fail(RevokeCommitted);
        book(&log).revoke(&mut registry, id).unwrap();
        assert!(registry.entry(id).unwrap().revoked);
        log.heal();
        drop(registry);
        let mut registry = Registry::open(&dir.0).unwrap();
        book(&log).reconcile(&mut registry);
        assert_eq!(
            log.kinds(),
            vec![(RevokeAttempt, false), (RevokeCommitted, true)]
        );
    }

    /// #526 Codex: after both the store and the abort row failed, the next
    /// revocation of the same terminal settles that attempt first; a later
    /// success never makes the start-up check take the failed attempt for
    /// committed.
    #[test]
    fn an_unsettled_revocation_is_settled_before_the_next_one() {
        let dir = Dir::new();
        let (mut registry, id) = registered(&dir);
        let log = FakeLog::default();
        let mut book = book(&log);
        registry.fail_persist = true;
        log.fail(RevokeAborted);
        book.revoke(&mut registry, id).unwrap_err();
        assert_eq!(log.kinds(), vec![(RevokeAttempt, false)]);

        // Once the abort row can be written: the old attempt is aborted,
        // then the new one runs.
        registry.fail_persist = false;
        log.heal();
        book.revoke(&mut registry, id).unwrap();
        assert!(registry.entry(id).unwrap().revoked);
        assert_eq!(
            log.kinds(),
            vec![
                (RevokeAttempt, false),
                (RevokeAborted, false),
                (RevokeAttempt, false),
                (RevokeCommitted, false),
            ]
        );
        let rows = log.inner().rows.clone();
        assert_eq!(rows[1].1.attempt_seq, Some(rows[0].0));
        assert_eq!(rows[3].1.attempt_seq, Some(rows[2].0));

        // The next start finds nothing unsettled.
        drop(registry);
        let mut registry = Registry::open(&dir.0).unwrap();
        TerminalBook::with_store(Box::new(log.clone())).reconcile(&mut registry);
        assert_eq!(log.kinds().len(), 4);
    }

    /// #527 owner with #526 Codex: while the old attempt's abort row still
    /// cannot be written, the revocation takes effect with the mark and no
    /// new attempt row. The old attempt is never taken for the revocation:
    /// it is aborted, and the mark becomes its own committed row — at the
    /// next start, or before the next logged change of this run.
    #[test]
    fn an_unsettled_attempt_does_not_take_an_unlogged_revocation_for_its_own() {
        for restart in [true, false] {
            let dir = Dir::new();
            let (mut registry, id, key) = registered_with_key(&dir);
            let log = FakeLog::default();
            let mut book = book(&log);
            registry.fail_persist = true;
            log.fail(RevokeAborted);
            book.revoke(&mut registry, id).unwrap_err();
            registry.fail_persist = false;

            let answer = book.revoke(&mut registry, id).unwrap();
            assert_eq!(answer, MARKED);
            assert_eq!(
                registry.authenticate(key.as_str()).unwrap_err().code,
                ErrorCode::UnknownTerminal
            );
            assert!(stored_mark(&dir, id));
            assert_eq!(log.kinds(), vec![(RevokeAttempt, false)]);

            log.heal();
            let recovered = if restart {
                drop(book);
                drop(registry);
                registry = Registry::open(&dir.0).unwrap();
                TerminalBook::with_store(Box::new(log.clone())).reconcile(&mut registry);
                true
            } else {
                book.register(&mut registry, &registration()).unwrap();
                false
            };
            let kinds = log.kinds();
            assert_eq!(
                kinds[..3],
                [
                    (RevokeAttempt, false),
                    (RevokeAborted, recovered),
                    (RevokeCommitted, true),
                ],
                "restart {restart}"
            );
            let rows = log.inner().rows.clone();
            assert_eq!(rows[1].1.attempt_seq, Some(rows[0].0));
            assert_eq!(rows[2].1.attempt_seq, None);
            assert!(!stored_mark(&dir, id));
            // Nothing is left to settle.
            let before = log.kinds().len();
            TerminalBook::with_store(Box::new(log.clone())).reconcile(&mut registry);
            assert_eq!(log.kinds().len(), before);
        }
    }

    #[test]
    fn a_settling_row_that_cannot_be_written_refuses_approvals_not_revocations() {
        let dir = Dir::new();
        let log = FakeLog::default();
        {
            let mut registry = Registry::open(&dir.0).unwrap();
            let mut book = book(&log);
            book.halt = Some(Halt::AfterSave);
            book.register(&mut registry, &registration()).unwrap_err();
        }
        let mut registry = Registry::open(&dir.0).unwrap();
        log.fail(RegisterCommitted);
        let mut book = book(&log);
        book.reconcile(&mut registry);
        assert_eq!(book.usable().unwrap_err().code, ErrorCode::RecordFailed);
        let id = registry.list()[0].id;
        let answer = book.revoke(&mut registry, id).unwrap();
        assert_eq!(answer, MARKED);
        assert!(registry.entry(id).unwrap().revoked);
        assert!(stored_mark(&dir, id));
        let error = book.register(&mut registry, &registration()).unwrap_err();
        assert_eq!(error.code, ErrorCode::RecordFailed);
        assert_eq!(registry.list().len(), 1);
    }

    #[test]
    fn the_sqlite_log_keeps_rows_and_finds_unsettled_attempts() {
        let dir = Dir::new();
        let mut log = SqliteLog::open(&dir.0).unwrap();
        let attempt = LogRow {
            kind: Some(RegisterAttempt),
            pairing_id: Some(PairingId::generate()),
            terminal_name: Some("panel-1".into()),
            terminal_id: Some(TerminalId::generate()),
            key_digest: Some("0123abcd".into()),
            peer: Some("127.0.0.1".into()),
            number: Some("000042".into()),
            ..LogRow::default()
        };
        let first = log.append(&attempt).unwrap();
        let second = log.append(&attempt).unwrap();
        log.append(&attempt.settle(first, RegisterCommitted, false))
            .unwrap();
        log.append(&LogRow::new(PairingRefused)).unwrap();
        drop(log);
        let log = SqliteLog::open(&dir.0).unwrap();
        let unsettled = log.unsettled().unwrap();
        assert_eq!(unsettled.len(), 1);
        assert_eq!(unsettled[0].0, second);
        assert_eq!(unsettled[0].1, attempt);
    }

    #[test]
    fn the_sqlite_log_finds_a_revocation_by_its_terminal_and_time() {
        let dir = Dir::new();
        let mut log = SqliteLog::open(&dir.0).unwrap();
        let id = TerminalId::generate();
        assert!(!log.has_revocation(id, 1_000).unwrap());
        // An attempt row alone is not the revocation.
        log.append(&LogRow {
            kind: Some(RevokeAttempt),
            terminal_id: Some(id),
            revoked_at_ms: Some(1_000),
            ..LogRow::default()
        })
        .unwrap();
        assert!(!log.has_revocation(id, 1_000).unwrap());
        log.append(&LogRow {
            kind: Some(RevokeCommitted),
            terminal_id: Some(id),
            revoked_at_ms: Some(1_000),
            recovered: true,
            ..LogRow::default()
        })
        .unwrap();
        drop(log);
        let log = SqliteLog::open(&dir.0).unwrap();
        assert!(log.has_revocation(id, 1_000).unwrap());
        assert!(!log.has_revocation(id, 1_001).unwrap());
        assert!(!log.has_revocation(TerminalId::generate(), 1_000).unwrap());
    }

    #[test]
    fn a_log_of_another_version_is_left_untouched_and_refuses() {
        let dir = Dir::new();
        let path = dir.0.join(TERMINAL_LOG_DB);
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch("PRAGMA user_version = 99;").unwrap();
        }
        let book = TerminalBook::open(&dir.0);
        let error = book.usable().unwrap_err();
        assert_eq!(error.code, ErrorCode::RecordFailed);
        assert!(error.message.contains("schema version 99"), "{error}");
        let conn = Connection::open(&path).unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, 99);
    }
}
