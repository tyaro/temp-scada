//! The relay record of the server (S9b-5a, design §6-2): one row of
//! `relay_writes` in `relay.db` per write a terminal asked the server to
//! send to the Hub.
//!
//! The row of a write that is sent is stored `pending` before the Hub
//! request starts (log-before-send) and finished with the Hub's answer
//! afterwards. A write refused before any send (`tagged_out`, `tag_unknown`,
//! `hub_unavailable`) is stored finished as `refused`. A row still `pending`
//! when the store opens belongs to a run that stopped in the middle of a
//! send: it is finished `uncertain` (`interrupted`) and never sent again.
//!
//! An automation's write (S10b A2-2, server-automation design §4.12) has
//! its row here too, with the automation's id and name and no terminal of
//! its own (the terminal is [`AUTOMATION_TERMINAL_NAME`]).
//!
//! A store that cannot be opened (or whose schema is neither this version
//! nor version 1, which is brought up to this one when opened) is left
//! untouched and refuses every write with `record_failed`: no write is
//! sent without its row.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::error::{ErrorCode, ServerError};
use crate::ids::RelayId;
use crate::relay::{RelayOutcome, WriteRequest, WriteValue, RELAY_DB_BUSY_TIMEOUT};
use crate::tagout::TagTerminal;
#[cfg(doc)]
use crate::tagout::AUTOMATION_TERMINAL_NAME;

/// The relay record in the profile directory.
pub const RELAY_DB: &str = "relay.db";
/// 2: the automation's columns (S10b A2-2). Version 1 is brought up to it
/// when opened.
const SCHEMA_VERSION: i64 = 2;
/// The most rows one read of the record returns.
pub const MAX_RELAY_RECORD_ROWS: u32 = 1000;
/// The reason of a row left `pending` by a run that stopped (design §6-9).
pub const INTERRUPTED: &str = "interrupted";

/// One row of the relay record, newest first when listed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayRecord {
    pub seq: i64,
    pub id: RelayId,
    pub requested_at_ms: u64,
    /// The terminal that asked, by the name the server knows it by.
    pub terminal: TagTerminal,
    /// The terminal's record id, sent to the Hub as the correlation id.
    pub correlation_id: String,
    /// The user name as the terminal claimed it (not verified, §6-6).
    pub user: String,
    pub project_id: String,
    pub project_digest: String,
    pub equipment_id: String,
    pub target: String,
    pub value: WriteValue,
    /// What was sent to the Hub as `on_behalf_of`; absent when not sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_behalf_of: Option<String>,
    pub outcome: RelayOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at_ms: Option<u64>,
    /// The automation that wrote, for an automation's write (S10b A2-2);
    /// its `equipmentId` is empty and its `user` is what was sent as
    /// `on_behalf_of`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation: Option<RelayAutomation>,
}

/// The automation of an automation's write, as named when it wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayAutomation {
    pub id: String,
    pub name: String,
}

/// What a row starts with.
pub(crate) struct NewRow<'a> {
    pub id: RelayId,
    pub terminal: &'a TagTerminal,
    pub request: &'a WriteRequest,
    pub on_behalf_of: Option<&'a str>,
    /// The automation, for an automation's write.
    pub automation: Option<&'a RelayAutomation>,
}

#[derive(Debug)]
pub(crate) struct RelayLog {
    conn: Option<Connection>,
    /// Why the store cannot be used, when it cannot.
    unavailable: Option<String>,
}

impl RelayLog {
    /// Opens the record in the profile directory. It never fails: a record
    /// that cannot be used refuses writes (`record_failed`).
    pub(crate) fn open(dir: &Path) -> Self {
        match open_conn(dir) {
            Ok(conn) => Self {
                conn: Some(conn),
                unavailable: None,
            },
            Err(error) => Self {
                conn: None,
                unavailable: Some(error.message),
            },
        }
    }

    /// Refuses every later operation (the core's stop). A row a send in
    /// progress cannot finish stays `pending` and is finished `uncertain`
    /// at the next start.
    pub(crate) fn close(&mut self) {
        self.conn = None;
        self.unavailable = Some("the server core has been stopped".into());
    }

    fn conn(&self) -> Result<&Connection, ServerError> {
        self.conn.as_ref().ok_or_else(|| {
            ServerError::new(
                ErrorCode::RecordFailed,
                format!(
                    "the relay record cannot be used, so nothing is sent: {}",
                    self.unavailable.as_deref().unwrap_or("not open")
                ),
            )
        })
    }

    /// Whether this terminal (or, with `automation`, any automation)
    /// already asked a write with this correlation id. The terminal that
    /// embeds the server and the automations both have no terminal id;
    /// their ids never meet.
    pub(crate) fn seen(
        &self,
        terminal: &TagTerminal,
        correlation_id: &str,
        automation: bool,
    ) -> Result<bool, ServerError> {
        self.conn()?
            .query_row(
                "SELECT 1 FROM relay_writes WHERE terminal_id IS ?1 AND correlation_id = ?2 \
                 AND (automation_id IS NOT NULL) = ?3 LIMIT 1",
                params![
                    terminal.id.map(|t| t.to_string()),
                    correlation_id,
                    automation
                ],
                |_| Ok(()),
            )
            .optional()
            .map(|row| row.is_some())
            .map_err(|e| record_failed(&e))
    }

    /// Stores the `pending` row of a write about to be sent.
    pub(crate) fn insert_pending(&self, row: &NewRow<'_>) -> Result<(), ServerError> {
        self.insert(row, RelayOutcome::Pending, None)
    }

    /// Stores the row of a write refused before any send.
    pub(crate) fn insert_refused(
        &self,
        row: &NewRow<'_>,
        code: ErrorCode,
    ) -> Result<(), ServerError> {
        self.insert(row, RelayOutcome::Refused, Some(code.as_str()))
    }

    fn insert(
        &self,
        row: &NewRow<'_>,
        outcome: RelayOutcome,
        reason: Option<&str>,
    ) -> Result<(), ServerError> {
        let now = ms(now_ms());
        let finished = (outcome != RelayOutcome::Pending).then_some(now);
        let request = row.request;
        self.conn()?
            .execute(
                "INSERT INTO relay_writes (id, requested_at_ms, terminal_id, terminal, \
                 correlation_id, user, project_id, project_digest, equipment_id, target, value, \
                 on_behalf_of, outcome, reason, finished_at_ms, automation_id, automation_name) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
                params![
                    row.id.to_string(),
                    now,
                    row.terminal.id.map(|t| t.to_string()),
                    json(row.terminal),
                    request.correlation_id,
                    request.user,
                    request.project_id,
                    request.project_digest,
                    request.equipment_id,
                    request.target,
                    json(&request.value),
                    row.on_behalf_of,
                    outcome.as_str(),
                    reason,
                    finished,
                    row.automation.map(|a| a.id.as_str()),
                    row.automation.map(|a| a.name.as_str()),
                ],
            )
            .map(|_| ())
            .map_err(|e| record_failed(&e))
    }

    /// Finishes a `pending` row with the Hub's answer.
    pub(crate) fn finish(
        &self,
        id: RelayId,
        outcome: RelayOutcome,
        reason: Option<&str>,
        audit_id: Option<i64>,
    ) -> Result<(), ServerError> {
        let changed = self
            .conn()?
            .execute(
                "UPDATE relay_writes SET outcome = ?2, reason = ?3, audit_id = ?4, \
                 finished_at_ms = ?5 WHERE id = ?1 AND outcome = 'pending'",
                params![
                    id.to_string(),
                    outcome.as_str(),
                    reason,
                    audit_id,
                    ms(now_ms())
                ],
            )
            .map_err(|e| record_failed(&e))?;
        if changed == 1 {
            Ok(())
        } else {
            Err(ServerError::new(
                ErrorCode::RecordFailed,
                format!("the relay row {id} is not pending"),
            ))
        }
    }

    /// The newest rows, at most [`MAX_RELAY_RECORD_ROWS`].
    pub(crate) fn records(&self, limit: u32) -> Result<Vec<RelayRecord>, ServerError> {
        if limit > MAX_RELAY_RECORD_ROWS {
            return Err(ServerError::new(
                ErrorCode::InvalidRequest,
                format!("limit {limit} is above {MAX_RELAY_RECORD_ROWS}"),
            ));
        }
        let conn = self.conn()?;
        let mut statement = conn
            .prepare(
                "SELECT seq, id, requested_at_ms, terminal, correlation_id, user, project_id, \
                 project_digest, equipment_id, target, value, on_behalf_of, outcome, reason, \
                 audit_id, finished_at_ms, automation_id, automation_name FROM relay_writes \
                 ORDER BY seq DESC LIMIT ?1",
            )
            .map_err(|e| corrupt("cannot read", e))?;
        let rows = statement
            .query_map(params![i64::from(limit)], |row| {
                Ok(StoredRow {
                    seq: row.get(0)?,
                    id: row.get(1)?,
                    requested_at_ms: row.get(2)?,
                    terminal: row.get(3)?,
                    correlation_id: row.get(4)?,
                    user: row.get(5)?,
                    project_id: row.get(6)?,
                    project_digest: row.get(7)?,
                    equipment_id: row.get(8)?,
                    target: row.get(9)?,
                    value: row.get(10)?,
                    on_behalf_of: row.get(11)?,
                    outcome: row.get(12)?,
                    reason: row.get(13)?,
                    audit_id: row.get(14)?,
                    finished_at_ms: row.get(15)?,
                    automation_id: row.get(16)?,
                    automation_name: row.get(17)?,
                })
            })
            .map_err(|e| corrupt("cannot read", e))?;
        let mut records = Vec::new();
        for row in rows {
            records.push(row.map_err(|e| corrupt("cannot read", e))?.decode()?);
        }
        Ok(records)
    }
}

struct StoredRow {
    seq: i64,
    id: String,
    requested_at_ms: i64,
    terminal: String,
    correlation_id: String,
    user: String,
    project_id: String,
    project_digest: String,
    equipment_id: String,
    target: String,
    value: String,
    on_behalf_of: Option<String>,
    outcome: String,
    reason: Option<String>,
    audit_id: Option<i64>,
    finished_at_ms: Option<i64>,
    automation_id: Option<String>,
    automation_name: Option<String>,
}

impl StoredRow {
    fn decode(self) -> Result<RelayRecord, ServerError> {
        Ok(RelayRecord {
            seq: self.seq,
            id: self.id.parse().map_err(|_| bad_row())?,
            requested_at_ms: u64::try_from(self.requested_at_ms).unwrap_or(0),
            terminal: serde_json::from_str(&self.terminal).map_err(|_| bad_row())?,
            correlation_id: self.correlation_id,
            user: self.user,
            project_id: self.project_id,
            project_digest: self.project_digest,
            equipment_id: self.equipment_id,
            target: self.target,
            value: serde_json::from_str(&self.value).map_err(|_| bad_row())?,
            on_behalf_of: self.on_behalf_of,
            outcome: serde_json::from_value(serde_json::Value::String(self.outcome))
                .map_err(|_| bad_row())?,
            reason: self.reason,
            audit_id: self.audit_id,
            finished_at_ms: self.finished_at_ms.map(|v| u64::try_from(v).unwrap_or(0)),
            automation: match (self.automation_id, self.automation_name) {
                (Some(id), Some(name)) => Some(RelayAutomation { id, name }),
                (None, None) => None,
                _ => return Err(bad_row()),
            },
        })
    }
}

/// Opens (or creates) the database and finishes the rows a stopped run
/// left `pending`.
fn open_conn(dir: &Path) -> Result<Connection, ServerError> {
    let conn = open_file(dir)?;
    // A locked record fails well within the section bound (§6-8).
    conn.busy_timeout(RELAY_DB_BUSY_TIMEOUT)
        .map_err(|e| record_failed(&e))?;
    finish_interrupted(&conn)?;
    Ok(conn)
}

fn open_file(dir: &Path) -> Result<Connection, ServerError> {
    let path = dir.join(RELAY_DB);
    let exists = path
        .try_exists()
        .map_err(|e| ServerError::storage("cannot look for the relay record", e))?;
    if !exists {
        let conn = Connection::open(&path)
            .map_err(|e| ServerError::storage("cannot create the relay record", e))?;
        create_schema(&conn)?;
        return Ok(conn);
    }
    let conn = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| corrupt("cannot open", e))?;
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|e| corrupt("cannot read", e))?;
    if version == 1 {
        upgrade_from_1(&conn)?;
        return Ok(conn);
    }
    if version != SCHEMA_VERSION {
        return Err(ServerError::new(
            ErrorCode::ProfileCorrupt,
            format!("{RELAY_DB} has an unsupported schema version {version}"),
        ));
    }
    Ok(conn)
}

/// Finishes the rows a stopped run left `pending`.
fn finish_interrupted(conn: &Connection) -> Result<(), ServerError> {
    conn.execute(
        "UPDATE relay_writes SET outcome = 'uncertain', reason = ?1, finished_at_ms = ?2 \
         WHERE outcome = 'pending'",
        params![INTERRUPTED, ms(now_ms())],
    )
    .map_err(|e| record_failed(&e))?;
    Ok(())
}

/// Version 1 has no automation's columns: every row of it is a terminal's.
fn upgrade_from_1(conn: &Connection) -> Result<(), ServerError> {
    conn.execute_batch(&format!(
        "BEGIN;
         ALTER TABLE relay_writes ADD COLUMN automation_id TEXT;
         ALTER TABLE relay_writes ADD COLUMN automation_name TEXT;
         PRAGMA user_version = {SCHEMA_VERSION};
         COMMIT;"
    ))
    .map_err(|e| {
        let _ = conn.execute_batch("ROLLBACK;");
        ServerError::storage("cannot bring the relay record up to this version", e)
    })
}

fn create_schema(conn: &Connection) -> Result<(), ServerError> {
    conn.execute_batch(&format!(
        "BEGIN;
         CREATE TABLE relay_writes (
             seq INTEGER PRIMARY KEY AUTOINCREMENT,
             id TEXT NOT NULL UNIQUE,
             requested_at_ms INTEGER NOT NULL,
             terminal_id TEXT,
             terminal TEXT NOT NULL,
             correlation_id TEXT NOT NULL,
             user TEXT NOT NULL,
             project_id TEXT NOT NULL,
             project_digest TEXT NOT NULL,
             equipment_id TEXT NOT NULL,
             target TEXT NOT NULL,
             value TEXT NOT NULL,
             on_behalf_of TEXT,
             outcome TEXT NOT NULL,
             reason TEXT,
             audit_id INTEGER,
             finished_at_ms INTEGER,
             automation_id TEXT,
             automation_name TEXT
         );
         CREATE INDEX relay_writes_correlation ON relay_writes (terminal_id, correlation_id);
         PRAGMA user_version = {SCHEMA_VERSION};
         COMMIT;"
    ))
    .map_err(|e| ServerError::storage("cannot create the relay record", e))
}

fn record_failed(e: &rusqlite::Error) -> ServerError {
    ServerError::new(
        ErrorCode::RecordFailed,
        format!("the relay record could not be stored, so nothing was sent: {e}"),
    )
}

fn corrupt(what: &str, e: rusqlite::Error) -> ServerError {
    ServerError::new(ErrorCode::ProfileCorrupt, format!("{what} {RELAY_DB}: {e}"))
}

fn bad_row() -> ServerError {
    ServerError::new(
        ErrorCode::ProfileCorrupt,
        format!("{RELAY_DB} has a row that cannot be read"),
    )
}

fn json<T: Serialize + ?Sized>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

fn ms(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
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
    use std::path::PathBuf;

    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("scada-relay-{}", RelayId::generate()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn request(correlation_id: &str) -> WriteRequest {
        WriteRequest {
            project_id: "p".into(),
            project_digest: "sha256:0".into(),
            equipment_id: "e1".into(),
            target: "T1".into(),
            value: WriteValue::Num(1.5),
            correlation_id: correlation_id.into(),
            user: "op".into(),
            instance_id: crate::ids::InstanceId::generate(),
            hub_id: "hub-1".into(),
            hub_generation: 1,
        }
    }

    fn here() -> TagTerminal {
        TagTerminal {
            id: None,
            name: "here".into(),
        }
    }

    #[test]
    fn a_pending_row_is_finished_uncertain_when_the_record_opens_again() {
        let dir = Dir::new();
        let log = RelayLog::open(&dir.0);
        let (terminal, request) = (here(), request("r1"));
        let id = RelayId::generate();
        log.insert_pending(&NewRow {
            id,
            terminal: &terminal,
            request: &request,
            on_behalf_of: Some("op（here）"),
            automation: None,
        })
        .unwrap();
        assert_eq!(log.records(10).unwrap()[0].outcome, RelayOutcome::Pending);
        drop(log);

        let log = RelayLog::open(&dir.0);
        let rows = log.records(10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].outcome, RelayOutcome::Uncertain);
        assert_eq!(rows[0].reason.as_deref(), Some(INTERRUPTED));
        assert!(rows[0].finished_at_ms.is_some());
        assert_eq!(rows[0].value, WriteValue::Num(1.5));
        // Never finished again by a late answer.
        assert!(log
            .finish(id, RelayOutcome::Accepted, None, Some(1))
            .is_err());
        assert!(log.seen(&terminal, "r1", false).unwrap());
        assert!(!log.seen(&terminal, "r2", false).unwrap());
    }

    #[test]
    fn an_automations_id_and_the_embedded_terminals_never_meet() {
        // Both have no terminal id (S10b A2-2).
        let dir = Dir::new();
        let log = RelayLog::open(&dir.0);
        let (terminal, request) = (here(), request("run-1:1"));
        let automation = RelayAutomation {
            id: "a1".into(),
            name: "充填".into(),
        };
        log.insert_refused(
            &NewRow {
                id: RelayId::generate(),
                terminal: &terminal,
                request: &request,
                on_behalf_of: None,
                automation: Some(&automation),
            },
            ErrorCode::TaggedOut,
        )
        .unwrap();
        assert!(log.seen(&terminal, "run-1:1", true).unwrap());
        assert!(!log.seen(&terminal, "run-1:1", false).unwrap());
        let rows = log.records(10).unwrap();
        assert_eq!(rows[0].automation.as_ref(), Some(&automation));
    }

    #[test]
    fn a_version_1_record_is_brought_up_with_its_rows() {
        let dir = Dir::new();
        let conn = Connection::open(dir.0.join(RELAY_DB)).unwrap();
        conn.execute_batch(
            "CREATE TABLE relay_writes (
                 seq INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE,
                 requested_at_ms INTEGER NOT NULL, terminal_id TEXT, terminal TEXT NOT NULL,
                 correlation_id TEXT NOT NULL, user TEXT NOT NULL, project_id TEXT NOT NULL,
                 project_digest TEXT NOT NULL, equipment_id TEXT NOT NULL, target TEXT NOT NULL,
                 value TEXT NOT NULL, on_behalf_of TEXT, outcome TEXT NOT NULL, reason TEXT,
                 audit_id INTEGER, finished_at_ms INTEGER);
             CREATE INDEX relay_writes_correlation ON relay_writes (terminal_id, correlation_id);
             PRAGMA user_version = 1;",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO relay_writes (id, requested_at_ms, terminal, correlation_id, user, \
             project_id, project_digest, equipment_id, target, value, outcome) \
             VALUES (?1, 1, '{\"name\":\"here\"}', 'r1', 'op', 'p', 'd', 'e1', 'T1', '1', 'pending')",
            params![RelayId::generate().to_string()],
        )
        .unwrap();
        drop(conn);

        let log = RelayLog::open(&dir.0);
        let rows = log.records(10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].automation, None);
        assert_eq!(rows[0].outcome, RelayOutcome::Uncertain);
        assert!(log.seen(&here(), "r1", false).unwrap());
        drop(log);
        let conn = Connection::open(dir.0.join(RELAY_DB)).unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
    }

    #[test]
    fn an_unsupported_record_is_left_untouched_and_refuses() {
        let dir = Dir::new();
        let conn = Connection::open(dir.0.join(RELAY_DB)).unwrap();
        conn.execute_batch("PRAGMA user_version = 99;").unwrap();
        drop(conn);
        let log = RelayLog::open(&dir.0);
        let error = log.seen(&here(), "r1", false).unwrap_err();
        assert_eq!(error.code, ErrorCode::RecordFailed);
        let conn = Connection::open(dir.0.join(RELAY_DB)).unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, 99);
    }
}
