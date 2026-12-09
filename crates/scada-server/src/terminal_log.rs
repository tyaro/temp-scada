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
//! and revocations with `record_failed`. Registrations by the enrollment
//! code (removed in A5) are not logged.

use std::collections::HashMap;
use std::fmt;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OpenFlags};

use crate::error::{ErrorCode, ServerError};
use crate::ids::{PairingId, TerminalId};
use crate::tagout::UNAUTHENTICATED_USER;
use crate::terminals::{Registry, TerminalKey};

/// The terminal log in the profile directory (未決 5.4.11 の 2: a new file,
/// apart from the write record).
pub const TERMINAL_LOG_DB: &str = "terminal-log.db";
const SCHEMA_VERSION: i64 = 1;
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
}

/// The registration a pairing completes.
#[derive(Debug, Clone)]
pub(crate) struct Registration {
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

    /// Settles the attempt rows a stopped run left (design §5.4.6). Runs
    /// before the pairing and the revocation are offered.
    pub(crate) fn reconcile(&mut self, registry: &Registry) {
        if let Err(error) = self.try_reconcile(registry) {
            self.unusable = Some(format!(
                "the terminal log could not be checked against the terminal registry: {}",
                error.message
            ));
        }
    }

    fn try_reconcile(&mut self, registry: &Registry) -> Result<(), ServerError> {
        let attempts = self.store()?.unsettled()?;
        for (seq, attempt) in attempts {
            let committed = match (attempt.kind(), attempt.terminal_id) {
                (LogKind::RegisterAttempt, Some(id)) => registry.entry(id).is_some_and(|entry| {
                    attempt
                        .key_digest
                        .as_deref()
                        .is_some_and(|digest| entry.key_hash.starts_with(digest))
                }),
                (LogKind::RevokeAttempt, Some(id)) => {
                    registry.entry(id).is_some_and(|entry| entry.revoked)
                }
                _ => false,
            };
            let kind = match (attempt.kind(), committed) {
                (LogKind::RegisterAttempt, true) => LogKind::RegisterCommitted,
                (LogKind::RegisterAttempt, false) => LogKind::RegisterAborted,
                (_, true) => LogKind::RevokeCommitted,
                (_, false) => LogKind::RevokeAborted,
            };
            self.append(&attempt.settle(seq, kind, true))?;
        }
        Ok(())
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
        if let Err(error) = registry.add(new.id, &registration.name, &new.key_hash) {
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
    /// first; while it cannot be, the revocation is refused (#526 Codex).
    pub(crate) fn revoke(
        &mut self,
        registry: &mut Registry,
        id: TerminalId,
    ) -> Result<(), ServerError> {
        self.usable()?;
        let entry = registry.entry(id).ok_or_else(|| {
            ServerError::new(ErrorCode::UnknownTerminal, format!("no terminal {id}"))
        })?;
        if entry.revoked {
            return Ok(());
        }
        let key_digest = entry.key_hash[..KEY_DIGEST_CHARS.min(entry.key_hash.len())].to_owned();
        if let Some((seq, previous)) = self.unsettled_revokes.get(&id).cloned() {
            self.append(&previous.settle(seq, LogKind::RevokeAborted, false))?;
            self.unsettled_revokes.remove(&id);
        }
        let attempt = LogRow {
            kind: Some(LogKind::RevokeAttempt),
            terminal_id: Some(id),
            key_digest: Some(key_digest),
            ..LogRow::default()
        };
        let seq = self.append(&attempt)?;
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
        if let Err(log) = self.append(&attempt.settle(seq, LogKind::RevokeCommitted, false)) {
            eprintln!("scada-server: the terminal log did not keep a revoke_committed row: {log}");
        }
        Ok(())
    }
}

#[cfg(test)]
fn halted() -> ServerError {
    ServerError::new(ErrorCode::Internal, "the test stopped the sequence here")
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
                 terminal_id, key_digest, peer, number, user, recovered) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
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
                        recovered: false,
                    },
                ))
            })
            .map_err(failed)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(failed)
    }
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
             recovered INTEGER NOT NULL DEFAULT 0
         );
         CREATE INDEX terminal_events_attempt ON terminal_events (attempt_seq);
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
            name: "panel-1".into(),
            peer: "192.0.2.10".into(),
            number: "012345".into(),
        }
    }

    fn book(log: &FakeLog) -> TerminalBook {
        TerminalBook::with_store(Box::new(log.clone()))
    }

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
        let registry = Registry::open(&dir.0).unwrap();
        let mut book = book(&log);
        book.reconcile(&registry);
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
        let registry = Registry::open(&dir.0).unwrap();
        let mut book = book(&log);
        book.reconcile(&registry);
        assert_eq!(registry.list().len(), 1);
        assert_eq!(
            log.kinds(),
            vec![(RegisterAttempt, false), (RegisterCommitted, true)]
        );
        // Settled once: another start adds nothing.
        let mut again = TerminalBook::with_store(Box::new(log.clone()));
        again.reconcile(&registry);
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
        let registry = Registry::open(&dir.0).unwrap();
        book(&log).reconcile(&registry);
        assert_eq!(
            log.kinds(),
            vec![(RegisterAttempt, false), (RegisterCommitted, true)]
        );
    }

    fn registered(dir: &Dir) -> (Registry, TerminalId) {
        let mut registry = Registry::open(&dir.0).unwrap();
        let new = Registry::new_key().unwrap();
        registry.add(new.id, "panel-1", &new.key_hash).unwrap();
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

    #[test]
    fn no_attempt_row_no_revocation() {
        let dir = Dir::new();
        let (mut registry, id) = registered(&dir);
        let log = FakeLog::default();
        log.fail(RevokeAttempt);
        let error = book(&log).revoke(&mut registry, id).unwrap_err();
        assert_eq!(error.code, ErrorCode::RecordFailed);
        assert!(!registry.entry(id).unwrap().revoked);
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
            let registry = Registry::open(&dir.0).unwrap();
            book(&log).reconcile(&registry);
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
        let registry = Registry::open(&dir.0).unwrap();
        book(&log).reconcile(&registry);
        assert_eq!(
            log.kinds(),
            vec![(RevokeAttempt, false), (RevokeCommitted, true)]
        );
    }

    /// #526 Codex: after both the store and the abort row failed, the next
    /// revocation of the same terminal settles that attempt first, or is
    /// refused; a later success never makes the start-up check take the
    /// failed attempt for committed.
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

        // The abort row still cannot be written: refused, no new attempt.
        registry.fail_persist = false;
        let error = book.revoke(&mut registry, id).unwrap_err();
        assert_eq!(error.code, ErrorCode::RecordFailed);
        assert!(!registry.entry(id).unwrap().revoked);
        assert_eq!(log.kinds(), vec![(RevokeAttempt, false)]);

        // Once it can be: the old attempt is aborted, then the new one runs.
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
        let registry = Registry::open(&dir.0).unwrap();
        TerminalBook::with_store(Box::new(log.clone())).reconcile(&registry);
        assert_eq!(log.kinds().len(), 4);
    }

    #[test]
    fn a_settling_row_that_cannot_be_written_refuses_approvals_and_revocations() {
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
        book.reconcile(&registry);
        assert_eq!(book.usable().unwrap_err().code, ErrorCode::RecordFailed);
        let id = registry.list()[0].id;
        let error = book.revoke(&mut registry, id).unwrap_err();
        assert_eq!(error.code, ErrorCode::RecordFailed);
        assert!(!registry.entry(id).unwrap().revoked);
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
