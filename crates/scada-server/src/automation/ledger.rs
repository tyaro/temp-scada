//! `automation.db` (S10b A2-1, server-automation design §4.2, §4.8〜§4.10):
//! the ledger of the server's automations in the profile directory.
//!
//! - `definitions`: every applied definition, one row per apply. The
//!   revision only goes up; the newest row is the one in effect.
//! - `executions`: the open executions of handshake automations (§4.9),
//!   keyed by the request tag's external name. A row stays until it is
//!   closed, and reserves its tags meanwhile.
//! - `runs`: the run record (§4.8), one row per run; the starts within
//!   [`START_WINDOW_MS`] are counted from it (§4.10). The newest
//!   [`RUNS_KEPT`] are kept ([`prune_runs`]).
//! - `stopped`: the stopped automations (§4.10), by id and, for handshake
//!   ones, also by request tag.
//! - `batches`, `batch_ids`, `batch_stops`: the batch records kept to be sent
//!   (§4.5, [`batches`]).
//! - `timers`: the last scheduled time each timer fired at (§4.10).
//! - `zero_first`: the request tags that must be seen off before a request
//!   of theirs is taken (§4.2): of an automation newly applied, enabled or
//!   resumed, or whose execution was closed because the Hub changed.
//!
//! Every change is a transaction that either stores or answers an error:
//! the engine (A2-3) acts only after the change is stored (log-before-act).
//! A database that cannot be opened, or whose schema is not this version,
//! is left untouched and refuses everything with `record_failed`.

pub(crate) mod batch_decisions;
pub(crate) mod batch_restore;
pub(crate) mod batch_view;
pub(crate) mod batches;

use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use self::batches::BatchRow;
use super::batch_db::BatchTargets;
use super::schedule::LATEST_MS;
use crate::error::{ErrorCode, ServerError};

/// The ledger in the profile directory.
pub const AUTOMATION_DB: &str = "automation.db";
const SCHEMA_VERSION: i64 = 6;
/// How long one statement waits for a lock of the ledger.
pub const AUTOMATION_DB_BUSY_TIMEOUT: Duration = Duration::from_secs(2);
/// The reason of a run the server stopped in the middle of.
pub const RUN_INTERRUPTED: &str = "interrupted";
/// The window the starts of an automation are counted in (§4.10).
pub const START_WINDOW_MS: u64 = 60_000;
/// The most rows one read of the run record returns.
pub const MAX_AUTOMATION_RUN_ROWS: u32 = 1000;
/// The runs kept in the record (§4.8, the owner's decision of 2026-12-19).
const RUNS_KEPT: i64 = 100_000;
/// The older ones are deleted once per this many new runs.
const PRUNE_EVERY: i64 = 100;
/// The runs of this long are kept whatever their number: the starts are
/// counted from them. A timer counts back from its scheduled time, which
/// may be [`LATEST_MS`] ago when it fires; a minute more is for taking it.
const COUNTED_FOR_MS: u64 = START_WINDOW_MS + LATEST_MS + 60_000;

/// One applied definition (§4.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppliedDefinition {
    pub revision: u64,
    pub applied_at_ms: u64,
    /// The user who applied it, as the host names them.
    pub applied_by: String,
    /// The Hub whose catalog the definition was checked against.
    pub hub_id: String,
    pub project_id: String,
    pub project_digest: String,
    /// The Project's `automations`, as applied (a JSON array).
    pub automations: Value,
    /// What the apply fixed of the DB Commands of its batch records (§4.5).
    #[serde(default, skip_serializing_if = "BatchTargets::is_empty")]
    pub batch_targets: BatchTargets,
}

/// What an apply stores.
pub(crate) struct NewDefinition<'a> {
    pub applied_by: &'a str,
    pub hub_id: &'a str,
    pub project_id: &'a str,
    pub project_digest: &'a str,
    pub automations: &'a Value,
    pub batch_targets: &'a BatchTargets,
    /// The request tags that must be seen off first (§4.2).
    pub zero_first: &'a [String],
}

/// The state of an open execution (§4.9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionState {
    Running,
    Done,
    Ng,
    Uncertain,
    Clearing,
    ClearFailed,
}

impl ExecutionState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Done => "done",
            Self::Ng => "ng",
            Self::Uncertain => "uncertain",
            Self::Clearing => "clearing",
            Self::ClearFailed => "clear_failed",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        [
            Self::Running,
            Self::Done,
            Self::Ng,
            Self::Uncertain,
            Self::Clearing,
            Self::ClearFailed,
        ]
        .into_iter()
        .find(|state| state.as_str() == text)
    }
}

/// The write of the result bit of a `done`／`ng` execution (§4.9 の 2):
/// 未送信・送信中・受理・拒否・不明.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultWrite {
    Unsent,
    Sending,
    Accepted,
    Rejected,
    Unknown,
}

impl ResultWrite {
    fn as_str(self) -> &'static str {
        match self {
            Self::Unsent => "unsent",
            Self::Sending => "sending",
            Self::Accepted => "accepted",
            Self::Rejected => "rejected",
            Self::Unknown => "unknown",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        [
            Self::Unsent,
            Self::Sending,
            Self::Accepted,
            Self::Rejected,
            Self::Unknown,
        ]
        .into_iter()
        .find(|write| write.as_str() == text)
    }
}

/// The handshake tags an execution copies from its definition (§4.9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandshakeTags {
    pub request: String,
    pub done: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ng: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    /// Where the number of the batch kept is told before `done`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_id: Option<String>,
}

impl HandshakeTags {
    /// The request, `done`, `ng`, `errorCode` and `doneId`, those present.
    pub fn all(&self) -> impl Iterator<Item = &str> {
        [
            Some(&self.request),
            Some(&self.done),
            self.ng.as_ref(),
            self.error_code.as_ref(),
            self.done_id.as_ref(),
        ]
        .into_iter()
        .flatten()
        .map(String::as_str)
    }
}

/// One open execution (§4.9), keyed by its request tag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenExecution {
    /// The run of the run record this execution belongs to.
    pub run_id: String,
    pub automation_id: String,
    pub automation_name: String,
    pub revision: u64,
    pub hub_id: String,
    pub tags: HandshakeTags,
    pub state: ExecutionState,
    /// Set from the result on (`done`・`ng`); absent before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_write: Option<ResultWrite>,
    pub started_at_ms: u64,
    pub updated_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// When the request was found still on after its `requestOffTimeoutMs`
    /// (§4.1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_late_at_ms: Option<u64>,
    /// When the request was seen off before the clean-up began: the result
    /// is not given any more, also not by the next server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_fell_at_ms: Option<u64>,
    /// When values were lost while it was open: the request on since then
    /// may be another one, so the result is not given any more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_lost_at_ms: Option<u64>,
    /// The number before the bit (`errorCode` or `doneId`) was accepted and the
    /// bit put off.
    #[serde(default)]
    pub code_accepted: bool,
    /// How often the result was put off before it was sent.
    #[serde(default)]
    pub put_off: u32,
    /// The number of the batch its run kept, stored with that: only this is
    /// told as `doneId`, never what the PLC has now.
    #[serde(skip)]
    pub done_id: Option<i64>,
    /// A write of 0 was begun whose result is not known: it may reach the PLC
    /// after a later one.
    #[serde(skip)]
    pub clear_unsure: bool,
    /// Of a batch record that was kept (§4.5): whether it may have been sent.
    /// `false`: certainly not recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_sent: Option<bool>,
}

/// How a run ended (§4.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunOutcome {
    /// Started and not finished yet.
    Running,
    Succeeded,
    Failed,
    /// What was written is not known (§4.1).
    Uncertain,
    /// The trigger came while the previous run had not ended, so it was
    /// dropped (§4.1, without a handshake).
    Skipped,
}

impl RunOutcome {
    fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Uncertain => "uncertain",
            Self::Skipped => "skipped",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        [
            Self::Running,
            Self::Succeeded,
            Self::Failed,
            Self::Uncertain,
            Self::Skipped,
        ]
        .into_iter()
        .find(|outcome| outcome.as_str() == text)
    }
}

/// One row of the run record (§4.8), newest first when listed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunRecord {
    pub seq: i64,
    pub id: String,
    pub automation_id: String,
    pub automation_name: String,
    pub revision: u64,
    /// The trigger's value (a bit as 0／1); absent for a timer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger_value: Option<f64>,
    pub triggered_at_ms: u64,
    pub outcome: RunOutcome,
    /// How many writes were sent (the result bits not included).
    pub writes: u32,
    /// The base of the correlation ids of its writes (`<id>:<n>`, §4.12).
    pub correlation_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at_ms: Option<u64>,
    /// Why the open execution was closed, when it had one (§4.9).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_note: Option<CloseNote>,
    /// When its request was found still on after `requestOffTimeoutMs`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_late_at_ms: Option<u64>,
    /// Of a batch record that was kept (§4.5): whether it may have been sent.
    /// `false`: certainly not recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_sent: Option<bool>,
}

/// What a run starts with.
pub(crate) struct NewRun<'a> {
    pub id: &'a str,
    pub automation_id: &'a str,
    pub automation_name: &'a str,
    pub revision: u64,
    pub trigger_value: Option<f64>,
    pub triggered_at_ms: u64,
    pub correlation_id: &'a str,
}

/// Why an open execution was closed (§4.9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloseNote {
    /// `done`／`ng` were cleared and read back 0.
    Cleared,
    /// Cleared after the definition changed (the automation is gone or its
    /// request tag changed).
    ClearedAfterChange,
    /// The Hub is not the row's any more; nothing was written.
    HubChanged,
}

impl CloseNote {
    fn as_str(self) -> &'static str {
        match self {
            Self::Cleared => "cleared",
            Self::ClearedAfterChange => "cleared_after_change",
            Self::HubChanged => "hub_changed",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        [Self::Cleared, Self::ClearedAfterChange, Self::HubChanged]
            .into_iter()
            .find(|note| note.as_str() == text)
    }
}

/// One stopped automation (§4.10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoppedAutomation {
    /// This stop: another one of the same automation has another id.
    pub stop_id: String,
    pub automation_id: String,
    pub automation_name: String,
    /// The request tag, for a handshake automation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_tag: Option<String>,
    pub stopped_at_ms: u64,
    /// The starts counted when it was stopped (0 for a manual stop).
    pub starts: u32,
    /// The administrator who stopped it; absent when the limit did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_by: Option<String>,
}

#[derive(Debug)]
pub(crate) struct Ledger {
    conn: Option<Connection>,
    /// A change stored stays over a power failure: without it no batch is
    /// kept, as the PLC would be told that one is, nor sent, as its mark may
    /// be lost.
    durable: bool,
    /// Why the ledger cannot be used, when it cannot.
    unavailable: Option<String>,
}

impl Ledger {
    /// Opens the ledger in the profile directory. It never fails: a ledger
    /// that cannot be used refuses everything (`record_failed`).
    pub(crate) fn open(dir: &Path) -> Self {
        match open_conn(dir) {
            Ok(conn) => {
                let durable = make_durable(&conn).unwrap_or(false);
                // Only faster with it.
                let _ = conn.execute_batch(batch_view::INDEX);
                Self {
                    durable,
                    conn: Some(conn),
                    unavailable: None,
                }
            }
            Err(error) => Self {
                conn: None,
                durable: false,
                unavailable: Some(error.message),
            },
        }
    }

    /// Refuses every later operation (the core's stop).
    pub(crate) fn close(&mut self) {
        self.conn = None;
        self.unavailable = Some("the server core has been stopped".into());
    }

    fn conn(&self) -> Result<&Connection, ServerError> {
        self.conn.as_ref().ok_or_else(|| {
            ServerError::new(
                ErrorCode::RecordFailed,
                format!(
                    "the automation ledger cannot be used: {}",
                    self.unavailable.as_deref().unwrap_or("not open")
                ),
            )
        })
    }

    fn conn_mut(&mut self) -> Result<&mut Connection, ServerError> {
        if self.conn.is_none() {
            return Err(self.conn().unwrap_err());
        }
        Ok(self.conn.as_mut().expect("checked"))
    }

    // ---- definitions ----

    /// The revision in effect; 0 before the first apply.
    pub(crate) fn revision(&self) -> Result<u64, ServerError> {
        self.conn()?
            .query_row(
                "SELECT COALESCE(MAX(revision), 0) FROM definitions",
                [],
                |row| row.get::<_, i64>(0),
            )
            .map(unsigned)
            .map_err(|e| record_failed(&e))
    }

    /// The definition in effect, if any.
    pub(crate) fn current(&self) -> Result<Option<AppliedDefinition>, ServerError> {
        self.one_definition("ORDER BY revision DESC LIMIT 1", [])
    }

    /// The definition of a revision: what an open execution was taken under.
    pub(crate) fn definition(
        &self,
        revision: u64,
    ) -> Result<Option<AppliedDefinition>, ServerError> {
        self.one_definition("WHERE revision = ?1", [ms(revision)])
    }

    fn one_definition(
        &self,
        which: &str,
        params: impl rusqlite::Params,
    ) -> Result<Option<AppliedDefinition>, ServerError> {
        let row = self
            .conn()?
            .query_row(
                &format!(
                    "SELECT revision, applied_at_ms, applied_by, hub_id, project_id, \
                     project_digest, automations, batch_targets FROM definitions {which}"
                ),
                params,
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, String>(6)?,
                        row.get::<_, String>(7)?,
                    ))
                },
            )
            .optional()
            .map_err(|e| record_failed(&e))?;
        row.map(
            |(revision, at, by, hub_id, project_id, digest, automations, targets)| {
                Ok(AppliedDefinition {
                    revision: unsigned(revision),
                    applied_at_ms: unsigned(at),
                    applied_by: by,
                    hub_id,
                    project_id,
                    project_digest: digest,
                    automations: serde_json::from_str(&automations).map_err(|_| bad_row())?,
                    batch_targets: serde_json::from_str(&targets).map_err(|_| bad_row())?,
                })
            },
        )
        .transpose()
    }

    /// Stores a definition with the next revision and answers it.
    pub(crate) fn append_definition(
        &mut self,
        new: &NewDefinition<'_>,
    ) -> Result<u64, ServerError> {
        let tx = self
            .conn_mut()?
            .transaction()
            .map_err(|e| record_failed(&e))?;
        let targets = serde_json::to_string(new.batch_targets).map_err(|_| bad_row())?;
        let next: i64 = tx
            .query_row(
                "SELECT COALESCE(MAX(revision), 0) + 1 FROM definitions",
                [],
                |row| row.get(0),
            )
            .map_err(|e| record_failed(&e))?;
        tx.execute(
            "INSERT INTO definitions (revision, applied_at_ms, applied_by, hub_id, project_id, \
             project_digest, automations, batch_targets) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                next,
                ms(now_ms()),
                new.applied_by,
                new.hub_id,
                new.project_id,
                new.project_digest,
                new.automations.to_string(),
                targets
            ],
        )
        .map_err(|e| record_failed(&e))?;
        for request in new.zero_first {
            insert_zero_first(&tx, request)?;
        }
        for automation in new.automations.as_array().into_iter().flatten() {
            let text = |value: &Value| value.as_str().map(str::to_owned);
            let target = text(&automation["id"]).and_then(|id| new.batch_targets.get(&id));
            if let (Some(target), Some(command)) = (target, text(&automation["action"]["command"]))
            {
                batches::resume_line(&tx, new.hub_id, &command, &target.contract_version)
                    .map_err(|e| record_failed(&e))?;
            }
        }
        tx.commit().map_err(|e| record_failed(&e))?;
        Ok(unsigned(next))
    }

    // ---- open executions (§4.9) ----

    /// Every open execution, by request tag.
    pub(crate) fn open_executions(&self) -> Result<Vec<OpenExecution>, ServerError> {
        let conn = self.conn()?;
        let mut statement = conn
            .prepare(&format!("{EXECUTION_COLUMNS} ORDER BY request_tag"))
            .map_err(|e| record_failed(&e))?;
        let rows = statement
            .query_map([], execution_of)
            .map_err(|e| record_failed(&e))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| record_failed(&e))?;
        rows.into_iter().collect()
    }

    /// The open execution of a request tag, if any.
    pub(crate) fn open_execution(
        &self,
        request: &str,
    ) -> Result<Option<OpenExecution>, ServerError> {
        self.conn()?
            .query_row(
                &format!("{EXECUTION_COLUMNS} WHERE request_tag = ?1"),
                [request],
                execution_of,
            )
            .optional()
            .map_err(|e| record_failed(&e))?
            .transpose()
    }

    /// Step 1 of §4.9: stores the run and its open execution `running`,
    /// before the action. Refused while the request tag has an open row.
    pub(crate) fn begin_execution(
        &mut self,
        run: &NewRun<'_>,
        hub_id: &str,
        tags: &HandshakeTags,
    ) -> Result<OpenExecution, ServerError> {
        let tx = self
            .conn_mut()?
            .transaction()
            .map_err(|e| record_failed(&e))?;
        let open: bool = tx
            .query_row(
                "SELECT 1 FROM executions WHERE request_tag = ?1",
                [&tags.request],
                |_| Ok(()),
            )
            .optional()
            .map_err(|e| record_failed(&e))?
            .is_some();
        if open {
            return Err(wrong_state(&tags.request));
        }
        insert_run(&tx, run, RunOutcome::Running, None)?;
        let now = now_ms();
        tx.execute(
            "INSERT INTO executions (request_tag, run_id, automation_id, automation_name, \
             revision, hub_id, done_tag, ng_tag, error_code_tag, state, result_write, \
             started_at_ms, updated_at_ms, reason, done_id_tag) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'running', NULL, ?10, ?10, NULL, ?11)",
            params![
                tags.request,
                run.id,
                run.automation_id,
                run.automation_name,
                ms(run.revision),
                hub_id,
                tags.done,
                tags.ng,
                tags.error_code,
                ms(now),
                tags.done_id,
            ],
        )
        .map_err(|e| record_failed(&e))?;
        tx.commit().map_err(|e| record_failed(&e))?;
        Ok(OpenExecution {
            run_id: run.id.to_owned(),
            automation_id: run.automation_id.to_owned(),
            automation_name: run.automation_name.to_owned(),
            revision: run.revision,
            hub_id: hub_id.to_owned(),
            tags: tags.clone(),
            state: ExecutionState::Running,
            result_write: None,
            started_at_ms: now,
            updated_at_ms: now,
            reason: None,
            request_late_at_ms: None,
            request_fell_at_ms: None,
            request_lost_at_ms: None,
            code_accepted: false,
            put_off: 0,
            done_id: None,
            clear_unsure: false,
            batch_sent: None,
        })
    }

    /// Step 2 of §4.9: the end of the action, in the run's record and in
    /// its open execution together: `done` or `ng` with the result bit
    /// `unsent`, or `uncertain`. Only from `running`.
    pub(crate) fn finish_execution(
        &mut self,
        request: &str,
        run_id: &str,
        outcome: RunOutcome,
        writes: u32,
        reason: Option<&str>,
    ) -> Result<(), ServerError> {
        let (state, write) = match outcome {
            RunOutcome::Succeeded => (ExecutionState::Done, Some(ResultWrite::Unsent)),
            RunOutcome::Failed => (ExecutionState::Ng, Some(ResultWrite::Unsent)),
            RunOutcome::Uncertain => (ExecutionState::Uncertain, None),
            RunOutcome::Running | RunOutcome::Skipped => return Err(wrong_state(request)),
        };
        let tx = self
            .conn_mut()?
            .transaction()
            .map_err(|e| record_failed(&e))?;
        transition(
            &tx,
            (request, run_id),
            &[ExecutionState::Running],
            false,
            state,
            write,
            reason,
        )?;
        finish_run(&tx, run_id, outcome, writes, reason)?;
        tx.commit().map_err(|e| record_failed(&e))
    }

    /// How the run ended; `None` without such a run.
    pub(crate) fn run_outcome(&self, run_id: &str) -> Result<Option<RunOutcome>, ServerError> {
        let outcome: Option<String> = self
            .conn()?
            .query_row("SELECT outcome FROM runs WHERE id = ?1", [run_id], |row| {
                row.get(0)
            })
            .optional()
            .map_err(|e| record_failed(&e))?;
        outcome
            .map(|text| RunOutcome::parse(&text).ok_or_else(bad_row))
            .transpose()
    }

    /// Notes once that the request was still on after its time (§4.1), in
    /// the execution and in its run.
    pub(crate) fn note_request_late(
        &mut self,
        request: &str,
        run_id: &str,
    ) -> Result<(), ServerError> {
        let now = ms(now_ms());
        let tx = self
            .conn_mut()?
            .transaction()
            .map_err(|e| record_failed(&e))?;
        let changed = tx
            .execute(
                "UPDATE executions SET request_late_at_ms = ?1 \
                 WHERE request_tag = ?2 AND run_id = ?3 AND request_late_at_ms IS NULL",
                params![now, request, run_id],
            )
            .map_err(|e| record_failed(&e))?;
        if changed != 1 {
            return Err(wrong_state(request));
        }
        tx.execute(
            "UPDATE runs SET request_late_at_ms = ?1 WHERE id = ?2",
            params![now, run_id],
        )
        .map_err(|e| record_failed(&e))?;
        tx.commit().map_err(|e| record_failed(&e))
    }

    /// Notes what was seen of the request, whatever the execution is doing: a
    /// server that stops before `clearing` is stored must not let the next
    /// one give the result to the next request. `fell`: it was seen off;
    /// `lost`: values were lost, so it may have been off. Each keeps its
    /// first time.
    pub(crate) fn note_request(
        &self,
        request: &str,
        run_id: &str,
        fell: bool,
        lost: bool,
    ) -> Result<(), ServerError> {
        let changed = self
            .conn()?
            .execute(
                "UPDATE executions SET \
                 request_fell_at_ms = COALESCE(request_fell_at_ms, ?1), \
                 request_lost_at_ms = COALESCE(request_lost_at_ms, ?2) \
                 WHERE request_tag = ?3 AND run_id = ?4",
                params![
                    fell.then(|| ms(now_ms())),
                    lost.then(|| ms(now_ms())),
                    request,
                    run_id
                ],
            )
            .map_err(|e| record_failed(&e))?;
        if changed == 1 {
            Ok(())
        } else {
            Err(wrong_state(request))
        }
    }

    /// From `sending` back to `unsent`: the result bit was certainly not
    /// sent, as the request was not known to be on. `code_accepted` says
    /// `errorCode` was written, which is not written again.
    pub(crate) fn put_result_off(
        &self,
        request: &str,
        run_id: &str,
        code_accepted: bool,
    ) -> Result<(), ServerError> {
        let changed = self
            .conn()?
            .execute(
                "UPDATE executions SET result_write = 'unsent', code_accepted = ?1, \
                 put_off = put_off + 1, updated_at_ms = ?2 \
                 WHERE request_tag = ?3 AND run_id = ?4 AND state IN ('done', 'ng') \
                 AND result_write = 'sending'",
                params![code_accepted, ms(now_ms()), request, run_id],
            )
            .map_err(|e| record_failed(&e))?;
        if changed == 1 {
            Ok(())
        } else {
            Err(wrong_state(request))
        }
    }

    /// Step 2 of §4.9: `sending` just before the result bit is written,
    /// then the answer (`accepted`・`rejected`・`unknown`). `unsent` goes
    /// only to `sending`, `sending` only to an answer; a `sending` found
    /// after a restart goes to `unknown`.
    pub(crate) fn set_result_write(
        &self,
        request: &str,
        run_id: &str,
        write: ResultWrite,
        reason: Option<&str>,
    ) -> Result<(), ServerError> {
        let from = match write {
            ResultWrite::Sending => ResultWrite::Unsent,
            ResultWrite::Accepted | ResultWrite::Rejected | ResultWrite::Unknown => {
                ResultWrite::Sending
            }
            ResultWrite::Unsent => return Err(wrong_state(request)),
        };
        let conn = self.conn()?;
        let changed = conn
            .execute(
                "UPDATE executions SET result_write = ?1, updated_at_ms = ?2, \
                 reason = COALESCE(?6, reason) \
                 WHERE request_tag = ?3 AND run_id = ?5 AND state IN ('done', 'ng') \
                 AND result_write = ?4",
                params![
                    write.as_str(),
                    ms(now_ms()),
                    request,
                    from.as_str(),
                    run_id,
                    reason
                ],
            )
            .map_err(|e| record_failed(&e))?;
        if changed == 1 {
            Ok(())
        } else {
            Err(wrong_state(request))
        }
    }

    /// Step 3 of §4.9: the request was seen off; written before `done`／`ng`
    /// are cleared. From `done`・`ng`・`uncertain`, and from `clear_failed`
    /// for an administrator's retry (§4 の 13).
    pub(crate) fn set_clearing(&self, request: &str, run_id: &str) -> Result<(), ServerError> {
        transition(
            self.conn()?,
            (request, run_id),
            &[
                ExecutionState::Done,
                ExecutionState::Ng,
                ExecutionState::Uncertain,
                ExecutionState::ClearFailed,
            ],
            true,
            ExecutionState::Clearing,
            None,
            None,
        )
    }

    /// A write of 0 begins (§4.9), its result is known, or a user who retries
    /// the clean-up answers for the ones before. Only in `clearing`.
    pub(crate) fn set_clear_unsure(
        &self,
        request: &str,
        run_id: &str,
        unsure: bool,
    ) -> Result<(), ServerError> {
        let changed = self
            .conn()?
            .execute(
                "UPDATE executions SET clear_unsure = ?1 \
                 WHERE request_tag = ?2 AND run_id = ?3 AND state = 'clearing'",
                params![unsure, request, run_id],
            )
            .map_err(|e| record_failed(&e))?;
        if changed == 1 {
            Ok(())
        } else {
            Err(wrong_state(request))
        }
    }

    /// Why the clean-up is tried again; it stays `clearing`.
    pub(crate) fn note_clear_again(
        &self,
        request: &str,
        run_id: &str,
        reason: &str,
    ) -> Result<(), ServerError> {
        transition(
            self.conn()?,
            (request, run_id),
            &[ExecutionState::Clearing],
            true,
            ExecutionState::Clearing,
            None,
            Some(reason),
        )
    }

    /// Step 5 of §4.9: `done`／`ng` could not be cleared. Only from
    /// `clearing`.
    pub(crate) fn set_clear_failed(
        &self,
        request: &str,
        run_id: &str,
        reason: &str,
    ) -> Result<(), ServerError> {
        transition(
            self.conn()?,
            (request, run_id),
            &[ExecutionState::Clearing],
            true,
            ExecutionState::ClearFailed,
            None,
            Some(reason),
        )
    }

    /// Closes an open execution and notes why in its run (§4.9). A cleared
    /// one only from `clearing`; [`CloseNote::HubChanged`] from any state:
    /// the request may still be on there, so it must be seen off before
    /// another is taken, and a run not ended yet is `uncertain`.
    pub(crate) fn close_execution(
        &mut self,
        request: &str,
        run_id: &str,
        note: CloseNote,
    ) -> Result<(), ServerError> {
        let tx = self
            .conn_mut()?
            .transaction()
            .map_err(|e| record_failed(&e))?;
        let row: Option<String> = tx
            .query_row(
                "SELECT state FROM executions WHERE request_tag = ?1 AND run_id = ?2",
                params![request, run_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| record_failed(&e))?;
        let Some(state) = row else {
            return Err(wrong_state(request));
        };
        if note != CloseNote::HubChanged && state != ExecutionState::Clearing.as_str() {
            return Err(wrong_state(request));
        }
        let now = ms(now_ms());
        tx.execute(
            "DELETE FROM executions WHERE request_tag = ?1 AND run_id = ?2",
            params![request, run_id],
        )
        .map_err(|e| record_failed(&e))?;
        tx.execute(
            "UPDATE runs SET close_note = ?1, closed_at_ms = ?2 WHERE id = ?3",
            params![note.as_str(), now, run_id],
        )
        .map_err(|e| record_failed(&e))?;
        if note == CloseNote::HubChanged {
            insert_zero_first(&tx, request)?;
            tx.execute(
                "UPDATE runs SET outcome = 'uncertain', reason = ?1, finished_at_ms = ?2 \
                 WHERE id = ?3 AND outcome = 'running'",
                params![RUN_INTERRUPTED, now, run_id],
            )
            .map_err(|e| record_failed(&e))?;
        }
        tx.commit().map_err(|e| record_failed(&e))
    }

    // ---- the run record (§4.8) ----

    /// Stores a run without a handshake: `running`, or `skipped` with the
    /// reason when the trigger is dropped.
    pub(crate) fn insert_run(
        &self,
        run: &NewRun<'_>,
        outcome: RunOutcome,
        reason: Option<&str>,
    ) -> Result<(), ServerError> {
        insert_run(self.conn()?, run, outcome, reason)
    }

    /// Finishes a `running` run once.
    pub(crate) fn finish_run(
        &self,
        id: &str,
        outcome: RunOutcome,
        writes: u32,
        reason: Option<&str>,
    ) -> Result<(), ServerError> {
        finish_run(self.conn()?, id, outcome, writes, reason)
    }

    /// The newest runs, at most [`MAX_AUTOMATION_RUN_ROWS`].
    pub(crate) fn runs(&self, limit: u32) -> Result<Vec<RunRecord>, ServerError> {
        let conn = self.conn()?;
        let mut statement = conn
            .prepare(&format!("{RUN_COLUMNS} ORDER BY seq DESC LIMIT ?1"))
            .map_err(|e| record_failed(&e))?;
        let rows = statement
            .query_map([limit.min(MAX_AUTOMATION_RUN_ROWS)], run_of)
            .map_err(|e| record_failed(&e))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| record_failed(&e))?;
        rows.into_iter().collect()
    }

    /// The run and what its batch record sent, or was about to, at one
    /// moment; `None` when it made no record or is not kept any more.
    pub(crate) fn batch_of_run(
        &self,
        run_id: &str,
    ) -> Result<Option<(RunRecord, BatchRow)>, ServerError> {
        let run = self
            .conn()?
            .query_row(&format!("{RUN_COLUMNS} WHERE id = ?1"), [run_id], run_of)
            .optional()
            .map_err(|e| record_failed(&e))?
            .transpose()?;
        Ok(run.zip(self.batch(run_id)?))
    }

    /// `batch_sent` of a run that stored no batch: `Some(false)` when it was to
    /// make one, by the definition it ran under (the one in effect may be
    /// another). It ended before it stored what to send, so nothing was sent.
    pub(crate) fn unsent_batch(
        &self,
        revision: u64,
        automation_id: &str,
    ) -> Result<Option<bool>, ServerError> {
        self.conn()?
            .query_row(
                "SELECT 1 FROM definitions d, json_each(d.automations) a \
                 WHERE d.revision = ?1 AND json_extract(a.value, '$.id') = ?2 \
                 AND json_extract(a.value, '$.action.kind') = 'batchRecord'",
                params![ms(revision), automation_id],
                |_| Ok(false),
            )
            .optional()
            .map_err(|e| record_failed(&e))
    }

    /// The last run of the automation whose writes are not known, unless a
    /// later one succeeded.
    pub(crate) fn unresolved_run(
        &self,
        automation_id: &str,
    ) -> Result<Option<RunRecord>, ServerError> {
        self.conn()?
            .query_row(
                &format!(
                    "{RUN_COLUMNS} WHERE automation_id = ?1 AND {RESULTS} ORDER BY seq DESC LIMIT 1"
                ),
                [automation_id],
                run_of,
            )
            .optional()
            .map_err(|e| record_failed(&e))?
            .transpose()
            .map(|run| run.filter(|run| run.outcome == RunOutcome::Uncertain))
    }

    /// The starts of an automation within [`START_WINDOW_MS`] before `now_ms`
    /// (§4.10), counted from the run record so that restarts keep them.
    /// Dropped triggers (`skipped`) count too: a runaway trigger is stopped
    /// whether or not its runs overlap. Rows after `now_ms` (the clock went
    /// back) count as within.
    pub(crate) fn starts_within(
        &self,
        automation_id: &str,
        now_ms: u64,
    ) -> Result<u32, ServerError> {
        let since = ms(now_ms.saturating_sub(START_WINDOW_MS));
        self.conn()?
            .query_row(
                "SELECT COUNT(*) FROM runs WHERE automation_id = ?1 AND triggered_at_ms > ?2",
                params![automation_id, since],
                |row| row.get::<_, i64>(0),
            )
            .map(|count| u32::try_from(count).unwrap_or(u32::MAX))
            .map_err(|e| record_failed(&e))
    }

    // ---- stopped automations (§4.10) ----

    /// Stops an automation, by id and request tag. One already stopped (by
    /// either) stays as it was stopped; its row is answered.
    pub(crate) fn stop(
        &mut self,
        stopped: &StoppedAutomation,
    ) -> Result<StoppedAutomation, ServerError> {
        let tx = self
            .conn_mut()?
            .transaction()
            .map_err(|e| record_failed(&e))?;
        if let Some(existing) =
            find_stopped(&tx, &stopped.automation_id, stopped.request_tag.as_deref())?
        {
            return Ok(existing);
        }
        tx.execute(
            "INSERT INTO stopped (automation_id, automation_name, request_tag, stopped_at_ms, \
             starts, stopped_by, stop_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                stopped.automation_id,
                stopped.automation_name,
                stopped.request_tag,
                ms(stopped.stopped_at_ms),
                stopped.starts,
                stopped.stopped_by,
                stopped.stop_id
            ],
        )
        .map_err(|e| record_failed(&e))?;
        tx.commit().map_err(|e| record_failed(&e))?;
        Ok(stopped.clone())
    }

    /// Whether an automation is stopped, by its id or its request tag.
    pub(crate) fn stopped_of(
        &self,
        automation_id: &str,
        request: Option<&str>,
    ) -> Result<Option<StoppedAutomation>, ServerError> {
        find_stopped(self.conn()?, automation_id, request)
    }

    /// Every stopped automation, oldest first.
    pub(crate) fn stopped(&self) -> Result<Vec<StoppedAutomation>, ServerError> {
        let conn = self.conn()?;
        let mut statement = conn
            .prepare(&format!("{STOPPED_COLUMNS} ORDER BY stopped_at_ms, rowid"))
            .map_err(|e| record_failed(&e))?;
        let rows = statement
            .query_map([], stopped_of)
            .map_err(|e| record_failed(&e))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| record_failed(&e))?;
        Ok(rows)
    }

    /// Resumes an automation: drops the rows that stop it by id or request
    /// tag. `None` when there was none; else the request tags that must now
    /// be seen off first (§4.2), stored with it: its own and the rows'.
    pub(crate) fn resume(
        &mut self,
        automation_id: &str,
        request: Option<&str>,
    ) -> Result<Option<BTreeSet<String>>, ServerError> {
        let tx = self
            .conn_mut()?
            .transaction()
            .map_err(|e| record_failed(&e))?;
        let dropped = tx
            .prepare(
                "DELETE FROM stopped WHERE automation_id = ?1 \
                 OR (?2 IS NOT NULL AND request_tag = ?2) RETURNING request_tag",
            )
            .and_then(|mut statement| {
                statement
                    .query_map(params![automation_id, request], |row| row.get(0))?
                    .collect::<Result<Vec<Option<String>>, _>>()
            })
            .map_err(|e| record_failed(&e))?;
        if dropped.is_empty() {
            return Ok(None);
        }
        let requests: BTreeSet<String> = dropped
            .into_iter()
            .flatten()
            .chain(request.map(str::to_owned))
            .collect();
        for request in &requests {
            insert_zero_first(&tx, request)?;
        }
        tx.commit().map_err(|e| record_failed(&e))?;
        Ok(Some(requests))
    }

    // ---- requests to be seen off first (§4.2) ----

    pub(crate) fn zero_first(&self) -> Result<Vec<String>, ServerError> {
        let conn = self.conn()?;
        let mut statement = conn
            .prepare("SELECT request_tag FROM zero_first")
            .map_err(|e| record_failed(&e))?;
        let rows = statement
            .query_map([], |row| row.get(0))
            .map_err(|e| record_failed(&e))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| record_failed(&e))?;
        Ok(rows)
    }

    /// The request was seen off.
    pub(crate) fn clear_zero_first(&self, request: &str) -> Result<(), ServerError> {
        self.conn()?
            .execute("DELETE FROM zero_first WHERE request_tag = ?1", [request])
            .map(|_| ())
            .map_err(|e| record_failed(&e))
    }

    // ---- timers (§4.10) ----

    /// The scheduled time the timer last fired at.
    #[cfg(test)]
    pub(crate) fn last_timer_fire(&self, automation_id: &str) -> Result<Option<u64>, ServerError> {
        self.conn()?
            .query_row(
                "SELECT scheduled_at_ms FROM timers WHERE automation_id = ?1",
                [automation_id],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map(|at| at.map(unsigned))
            .map_err(|e| record_failed(&e))
    }

    /// Stores the scheduled time a timer is about to fire at, before it
    /// fires. Answers `false`, storing nothing, when it is not after the
    /// last one (the clock went back): the timer then does not fire.
    pub(crate) fn record_timer_fire(
        &self,
        automation_id: &str,
        scheduled_at_ms: u64,
    ) -> Result<bool, ServerError> {
        self.conn()?
            .execute(
                "INSERT INTO timers (automation_id, scheduled_at_ms) VALUES (?1, ?2) \
                 ON CONFLICT (automation_id) DO UPDATE SET scheduled_at_ms = excluded.scheduled_at_ms \
                 WHERE excluded.scheduled_at_ms > timers.scheduled_at_ms",
                params![automation_id, ms(scheduled_at_ms)],
            )
            .map(|changed| changed == 1)
            .map_err(|e| record_failed(&e))
    }
}

const EXECUTION_COLUMNS: &str = "SELECT request_tag, run_id, automation_id, automation_name, \
    revision, hub_id, done_tag, ng_tag, error_code_tag, state, result_write, started_at_ms, \
    updated_at_ms, reason, request_late_at_ms, request_fell_at_ms, code_accepted, put_off, request_lost_at_ms, \
    (SELECT sent_at_ms IS NOT NULL FROM batches WHERE batches.run_id = executions.run_id), \
    clear_unsure, done_id_tag, done_id FROM executions";

fn execution_of(row: &Row<'_>) -> rusqlite::Result<Result<OpenExecution, ServerError>> {
    let state: String = row.get(9)?;
    let write: Option<String> = row.get(10)?;
    let (Some(state), Ok(result_write)) = (
        ExecutionState::parse(&state),
        write.map(|w| ResultWrite::parse(&w).ok_or(())).transpose(),
    ) else {
        return Ok(Err(bad_row()));
    };
    Ok(Ok(OpenExecution {
        tags: HandshakeTags {
            request: row.get(0)?,
            done: row.get(6)?,
            ng: row.get(7)?,
            error_code: row.get(8)?,
            done_id: row.get(21)?,
        },
        run_id: row.get(1)?,
        automation_id: row.get(2)?,
        automation_name: row.get(3)?,
        revision: unsigned(row.get(4)?),
        hub_id: row.get(5)?,
        state,
        result_write,
        started_at_ms: unsigned(row.get(11)?),
        updated_at_ms: unsigned(row.get(12)?),
        reason: row.get(13)?,
        request_late_at_ms: row.get::<_, Option<i64>>(14)?.map(unsigned),
        request_fell_at_ms: row.get::<_, Option<i64>>(15)?.map(unsigned),
        code_accepted: row.get(16)?,
        put_off: row.get(17)?,
        request_lost_at_ms: row.get::<_, Option<i64>>(18)?.map(unsigned),
        batch_sent: row.get(19)?,
        clear_unsure: row.get(20)?,
        done_id: row.get(22)?,
    }))
}

/// What [`run_of`] reads.
const RUN_COLUMNS: &str =
    "SELECT seq, id, automation_id, automation_name, revision, trigger_value, \
     triggered_at_ms, outcome, writes, correlation_id, reason, finished_at_ms, \
     close_note, request_late_at_ms, \
     (SELECT sent_at_ms IS NOT NULL FROM batches WHERE batches.run_id = runs.id) FROM runs";

/// The runs that say whether an unknown write is still unresolved; the
/// condition of the index `runs_results` too.
const RESULTS: &str = "outcome IN ('succeeded', 'uncertain')";

fn run_of(row: &Row<'_>) -> rusqlite::Result<Result<RunRecord, ServerError>> {
    let outcome: String = row.get(7)?;
    let note: Option<String> = row.get(12)?;
    let (Some(outcome), Ok(close_note)) = (
        RunOutcome::parse(&outcome),
        note.map(|n| CloseNote::parse(&n).ok_or(())).transpose(),
    ) else {
        return Ok(Err(bad_row()));
    };
    Ok(Ok(RunRecord {
        seq: row.get(0)?,
        id: row.get(1)?,
        automation_id: row.get(2)?,
        automation_name: row.get(3)?,
        revision: unsigned(row.get(4)?),
        trigger_value: row.get(5)?,
        triggered_at_ms: unsigned(row.get(6)?),
        outcome,
        writes: row.get(8)?,
        correlation_id: row.get(9)?,
        reason: row.get(10)?,
        finished_at_ms: row.get::<_, Option<i64>>(11)?.map(unsigned),
        close_note,
        request_late_at_ms: row.get::<_, Option<i64>>(13)?.map(unsigned),
        batch_sent: row.get(14)?,
    }))
}

const STOPPED_COLUMNS: &str = "SELECT automation_id, automation_name, request_tag, \
    stopped_at_ms, starts, stopped_by, stop_id FROM stopped";

fn stopped_of(row: &Row<'_>) -> rusqlite::Result<StoppedAutomation> {
    Ok(StoppedAutomation {
        automation_id: row.get(0)?,
        automation_name: row.get(1)?,
        request_tag: row.get(2)?,
        stopped_at_ms: unsigned(row.get(3)?),
        starts: row.get(4)?,
        stopped_by: row.get(5)?,
        stop_id: row.get(6)?,
    })
}

fn find_stopped(
    conn: &Connection,
    automation_id: &str,
    request: Option<&str>,
) -> Result<Option<StoppedAutomation>, ServerError> {
    conn.query_row(
        &format!(
            "{STOPPED_COLUMNS} WHERE automation_id = ?1 OR (?2 IS NOT NULL AND request_tag = ?2) \
             ORDER BY stopped_at_ms LIMIT 1"
        ),
        params![automation_id, request],
        stopped_of,
    )
    .optional()
    .map_err(|e| record_failed(&e))
}

/// One state change of an open execution, stored or refused.
/// `keep_write`: the result bit's write is kept as it is.
fn transition(
    conn: &Connection,
    (request, run_id): (&str, &str),
    from: &[ExecutionState],
    keep_write: bool,
    to: ExecutionState,
    write: Option<ResultWrite>,
    reason: Option<&str>,
) -> Result<(), ServerError> {
    let states = from
        .iter()
        .map(|state| format!("'{}'", state.as_str()))
        .collect::<Vec<_>>()
        .join(", ");
    let write_set = if keep_write { "result_write" } else { "?2" };
    let changed = conn
        .execute(
            &format!(
                "UPDATE executions SET state = ?1, result_write = {write_set}, \
                 updated_at_ms = ?3, reason = COALESCE(?4, reason) \
                 WHERE request_tag = ?5 AND run_id = ?6 AND state IN ({states})"
            ),
            params![
                to.as_str(),
                write.map(ResultWrite::as_str),
                ms(now_ms()),
                reason,
                request,
                run_id
            ],
        )
        .map_err(|e| record_failed(&e))?;
    if changed == 1 {
        Ok(())
    } else {
        Err(wrong_state(request))
    }
}

fn finish_run(
    conn: &Connection,
    id: &str,
    outcome: RunOutcome,
    writes: u32,
    reason: Option<&str>,
) -> Result<(), ServerError> {
    if matches!(outcome, RunOutcome::Running | RunOutcome::Skipped) {
        return Err(ServerError::new(
            ErrorCode::InvalidRequest,
            format!("a run is not finished {}", outcome.as_str()),
        ));
    }
    let changed = conn
        .execute(
            "UPDATE runs SET outcome = ?1, writes = ?2, reason = ?3, finished_at_ms = ?4 \
             WHERE id = ?5 AND outcome = 'running'",
            params![outcome.as_str(), writes, reason, ms(now_ms()), id],
        )
        .map_err(|e| record_failed(&e))?;
    if changed == 1 {
        Ok(())
    } else {
        Err(ServerError::new(
            ErrorCode::InvalidRequest,
            format!("the run {id} is not running"),
        ))
    }
}

fn insert_zero_first(conn: &Connection, request: &str) -> Result<(), ServerError> {
    conn.execute(
        "INSERT OR IGNORE INTO zero_first (request_tag) VALUES (?1)",
        [request],
    )
    .map(|_| ())
    .map_err(|e| record_failed(&e))
}

fn insert_run(
    conn: &Connection,
    run: &NewRun<'_>,
    outcome: RunOutcome,
    reason: Option<&str>,
) -> Result<(), ServerError> {
    let finished = (outcome != RunOutcome::Running).then(|| ms(now_ms()));
    conn.execute(
        "INSERT INTO runs (id, automation_id, automation_name, revision, trigger_value, \
         triggered_at_ms, outcome, writes, correlation_id, reason, finished_at_ms) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8, ?9, ?10)",
        params![
            run.id,
            run.automation_id,
            run.automation_name,
            ms(run.revision),
            run.trigger_value,
            ms(run.triggered_at_ms),
            outcome.as_str(),
            run.correlation_id,
            reason,
            finished
        ],
    )
    .map_err(|e| record_failed(&e))?;
    if conn.last_insert_rowid() % PRUNE_EVERY == 0 {
        // The run is stored: a failure here does not refuse it, and the
        // next one deletes what is left.
        if let Err(error) = prune_runs(conn, RUNS_KEPT) {
            prune_failed(&error);
        }
    }
    Ok(())
}

fn prune_failed(error: &rusqlite::Error) {
    eprintln!("scada-server: old runs of the automations were not deleted: {error}");
}

/// Deletes the runs before the newest `kept`, except those still needed:
/// a `running` one, one of an open execution (§4.9), one the starts are
/// still counted from ([`Ledger::starts_within`]), and the last result of
/// each automation, one whose batch is not done with, so that an unknown write nobody has resolved does not
/// go unseen ([`Ledger::unresolved_run`]).
fn prune_runs(conn: &Connection, kept: i64) -> rusqlite::Result<usize> {
    let deleted = conn.execute(
        &format!(
            "DELETE FROM runs WHERE seq <= (SELECT MAX(seq) FROM runs) - ?1 \
             AND outcome <> 'running' AND triggered_at_ms <= ?2 \
             AND id NOT IN (SELECT run_id FROM executions) \
             AND id NOT IN (SELECT run_id FROM batches WHERE {open}) \
             AND NOT ({RESULTS} AND NOT EXISTS (SELECT 1 FROM runs AS later \
               WHERE later.automation_id = runs.automation_id AND later.seq > runs.seq \
               AND later.{RESULTS}))",
            open = batches::OPEN
        ),
        params![kept, ms(now_ms().saturating_sub(COUNTED_FOR_MS))],
    )?;
    conn.execute(
        "DELETE FROM batches WHERE run_id NOT IN (SELECT id FROM runs)",
        [],
    )?;
    Ok(deleted)
}

fn open_conn(dir: &Path) -> Result<Connection, ServerError> {
    let conn = open_file(dir)?;
    conn.busy_timeout(AUTOMATION_DB_BUSY_TIMEOUT)
        .map_err(|e| record_failed(&e))?;
    finish_interrupted(&conn)?;
    // Not a change of the form: a server without it opens the ledger too.
    conn.execute_batch(&format!(
        "CREATE INDEX IF NOT EXISTS runs_results ON runs (automation_id, seq) WHERE {RESULTS};"
    ))
    .and_then(|()| batches::settle_unanswered(&conn))
    .map_err(|e| record_failed(&e))?;
    // Old rows left behind do not make the ledger unusable.
    if let Err(error) = prune_runs(&conn, RUNS_KEPT) {
        prune_failed(&error);
    }
    give_stop_ids(&conn).map_err(|e| record_failed(&e))?;
    add_clear_unsure(&conn).map_err(|e| record_failed(&e))?;
    for (name, form) in [("done_id_tag", "TEXT"), ("done_id", "INTEGER")] {
        add_column(&conn, "executions", name, form).map_err(|e| record_failed(&e))?;
    }
    Ok(conn)
}

/// Whether a change stored stays also when the power fails right after it, as
/// SQLite tells of the ledger as it is now open.
fn make_durable(conn: &Connection) -> rusqlite::Result<bool> {
    let mode: String = conn.query_row("PRAGMA journal_mode = DELETE", [], |row| row.get(0))?;
    conn.execute_batch("PRAGMA synchronous = EXTRA;")?;
    let synchronous: i64 = conn.query_row("PRAGMA synchronous", [], |row| row.get(0))?;
    Ok(mode == "delete" && synchronous == 3)
}

/// A column a ledger made before may not have. A server that does not know it
/// still writes the table.
fn add_column(conn: &Connection, table: &str, name: &str, form: &str) -> rusqlite::Result<()> {
    let known: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2)",
        [table, name],
        |row| row.get(0),
    )?;
    if !known {
        conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {name} {form};"))?;
    }
    Ok(())
}

/// An id for the stops without one: of a ledger made before the column, or
/// written by a server that does not know it. Not a change of the form.
fn give_stop_ids(conn: &Connection) -> rusqlite::Result<()> {
    add_column(conn, "stopped", "stop_id", "TEXT")?;
    conn.execute_batch(
        "UPDATE stopped SET stop_id = lower(hex(randomblob(16))) WHERE stop_id IS NULL;",
    )
}

/// Whether a write of 0 may be on its way, which a ledger made before did not
/// keep: of what it was clearing, it may be.
fn add_clear_unsure(conn: &Connection) -> rusqlite::Result<()> {
    let name = "clear_unsure";
    let known: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('executions') WHERE name = ?1)",
        [name],
        |row| row.get(0),
    )?;
    if known {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    add_column(&tx, "executions", name, "INTEGER NOT NULL DEFAULT 0")?;
    tx.execute_batch(
        "UPDATE executions SET clear_unsure = 1 WHERE state = 'clearing' \
         AND result_write IN ('sending', 'accepted', 'unknown');",
    )?;
    tx.commit()
}

/// Finishes the runs a stopped server left `running`: what they wrote is
/// not known. A run of an open execution is left to the recovery of §4.9
/// (A2-4).
fn finish_interrupted(conn: &Connection) -> Result<(), ServerError> {
    conn.execute(
        "UPDATE runs SET outcome = 'uncertain', reason = ?1, finished_at_ms = ?2 \
         WHERE outcome = 'running' AND id NOT IN (SELECT run_id FROM executions)",
        params![RUN_INTERRUPTED, ms(now_ms())],
    )
    .map(|_| ())
    .map_err(|e| record_failed(&e))
}

fn open_file(dir: &Path) -> Result<Connection, ServerError> {
    let path = dir.join(AUTOMATION_DB);
    let exists = path
        .try_exists()
        .map_err(|e| ServerError::storage("cannot look for the automation ledger", e))?;
    if !exists {
        let conn = Connection::open(&path)
            .map_err(|e| ServerError::storage("cannot create the automation ledger", e))?;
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
    }
    if matches!(version, 1 | 2) {
        upgrade_from_2(&conn).map_err(upgrade_failed)?;
        return Ok(conn);
    }
    if matches!(version, 3..=5) {
        upgrade_from_3(&conn, version).map_err(upgrade_failed)?;
        return Ok(conn);
    }
    if version != SCHEMA_VERSION {
        return Err(ServerError::new(
            ErrorCode::ProfileCorrupt,
            format!("{AUTOMATION_DB} has an unsupported schema version {version}"),
        ));
    }
    Ok(conn)
}

/// Form 1 (A2-1) had no `zero_first` nor the columns added here; it never had
/// an open execution (nothing ran with a handshake). What the definition in
/// effect may already have on is not known, so each of its requests must be
/// seen off first.
fn upgrade_from_1(conn: &Connection) -> Result<(), ServerError> {
    conn.execute_batch(
        "BEGIN IMMEDIATE;
         ALTER TABLE executions ADD COLUMN request_late_at_ms INTEGER;
         ALTER TABLE executions ADD COLUMN request_fell_at_ms INTEGER;
         ALTER TABLE executions ADD COLUMN request_lost_at_ms INTEGER;
         ALTER TABLE executions ADD COLUMN code_accepted INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE executions ADD COLUMN put_off INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE runs ADD COLUMN request_late_at_ms INTEGER;
         CREATE TABLE zero_first (request_tag TEXT PRIMARY KEY);
         INSERT OR IGNORE INTO zero_first (request_tag)
             SELECT json_extract(a.value, '$.trigger.tag')
             FROM definitions d, json_each(d.automations) a
             WHERE d.revision = (SELECT MAX(revision) FROM definitions)
             AND json_extract(a.value, '$.handshake') IS NOT NULL;
         PRAGMA user_version = 2;
         COMMIT;",
    )
    .map_err(|e| {
        let _ = conn.execute_batch("ROLLBACK;");
        upgrade_failed(e)
    })
}

fn upgrade_failed(e: rusqlite::Error) -> ServerError {
    ServerError::storage("cannot bring the automation ledger up to this version", e)
}

/// Form 2 sent a batch before it answered the PLC, and kept it by its run; a
/// ledger of it may have been made before that, or in the middle.
fn upgrade_from_2(conn: &Connection) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS batches (
             run_id TEXT PRIMARY KEY,
             command TEXT NOT NULL,
             batch_id TEXT NOT NULL,
             column_values TEXT,
             stored_at_ms INTEGER NOT NULL,
             sent_at_ms INTEGER
         );",
    )?;
    let text = "TEXT NOT NULL DEFAULT ''";
    add_column(&tx, "batches", "contract_version", text)?;
    add_column(&tx, "batches", "record_name", text)?;
    let targets = "TEXT NOT NULL DEFAULT '{}'";
    add_column(&tx, "definitions", "batch_targets", targets)?;
    tx.execute_batch("ALTER TABLE batches RENAME TO batches_2;")?;
    tx.execute_batch(batches::TABLES)?;
    tx.execute_batch(batches::COUNT_CHANGES)?;
    tx.execute_batch(batch_restore::TABLES)?;
    batches::take_over(&tx)?;
    tx.execute_batch(&format!(
        "DROP TABLE batches_2;
         DROP TABLE IF EXISTS batch_halts;
         PRAGMA user_version = {SCHEMA_VERSION};"
    ))?;
    tx.commit()
}

/// Form 3 (B4-4a) kept no decisions of a user about the batches, form 4 (B4-4b)
/// had no number, and form 5 (B4-4c) sent nothing again by itself.
fn upgrade_from_3(conn: &Connection, version: i64) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    if version == 3 {
        batches::add_decisions(&tx)?;
    }
    if version < 5 {
        tx.execute_batch(batch_restore::TABLES)?;
    }
    batches::add_resend(&tx)?;
    tx.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION};"))?;
    tx.commit()
}

fn create_schema(conn: &Connection) -> Result<(), ServerError> {
    conn.execute_batch(&format!(
        "BEGIN;
         CREATE TABLE definitions (
             revision INTEGER PRIMARY KEY,
             applied_at_ms INTEGER NOT NULL,
             applied_by TEXT NOT NULL,
             hub_id TEXT NOT NULL,
             project_id TEXT NOT NULL,
             project_digest TEXT NOT NULL,
             automations TEXT NOT NULL,
             batch_targets TEXT NOT NULL DEFAULT '{{}}'
         );
         CREATE TABLE executions (
             request_tag TEXT PRIMARY KEY,
             run_id TEXT NOT NULL UNIQUE,
             automation_id TEXT NOT NULL,
             automation_name TEXT NOT NULL,
             revision INTEGER NOT NULL,
             hub_id TEXT NOT NULL,
             done_tag TEXT NOT NULL,
             ng_tag TEXT,
             error_code_tag TEXT,
             state TEXT NOT NULL,
             result_write TEXT,
             started_at_ms INTEGER NOT NULL,
             updated_at_ms INTEGER NOT NULL,
             reason TEXT,
             request_late_at_ms INTEGER,
             request_fell_at_ms INTEGER,
             request_lost_at_ms INTEGER,
             code_accepted INTEGER NOT NULL DEFAULT 0,
             put_off INTEGER NOT NULL DEFAULT 0,
             clear_unsure INTEGER NOT NULL DEFAULT 0,
             done_id_tag TEXT,
             done_id INTEGER
         );
         CREATE TABLE runs (
             seq INTEGER PRIMARY KEY AUTOINCREMENT,
             id TEXT NOT NULL UNIQUE,
             automation_id TEXT NOT NULL,
             automation_name TEXT NOT NULL,
             revision INTEGER NOT NULL,
             trigger_value REAL,
             triggered_at_ms INTEGER NOT NULL,
             outcome TEXT NOT NULL,
             writes INTEGER NOT NULL,
             correlation_id TEXT NOT NULL,
             reason TEXT,
             finished_at_ms INTEGER,
             close_note TEXT,
             closed_at_ms INTEGER,
             request_late_at_ms INTEGER
         );
         CREATE INDEX runs_starts ON runs (automation_id, triggered_at_ms);
         CREATE TABLE stopped (
             automation_id TEXT NOT NULL UNIQUE,
             automation_name TEXT NOT NULL,
             request_tag TEXT UNIQUE,
             stopped_at_ms INTEGER NOT NULL,
             starts INTEGER NOT NULL,
             stopped_by TEXT,
             stop_id TEXT
         );
         CREATE TABLE timers (
             automation_id TEXT PRIMARY KEY,
             scheduled_at_ms INTEGER NOT NULL
         );
         CREATE TABLE zero_first (request_tag TEXT PRIMARY KEY);
         {batches}
         {count_changes}
         {restore}
         PRAGMA user_version = {SCHEMA_VERSION};
         COMMIT;",
        batches = batches::TABLES,
        count_changes = batches::COUNT_CHANGES,
        restore = batch_restore::TABLES
    ))
    .map_err(|e| ServerError::storage("cannot create the automation ledger", e))
}

fn record_failed(e: &rusqlite::Error) -> ServerError {
    ServerError::new(
        ErrorCode::RecordFailed,
        format!("the automation ledger could not be stored, so nothing was done: {e}"),
    )
}

fn wrong_state(request: &str) -> ServerError {
    ServerError::new(
        ErrorCode::InvalidRequest,
        format!("the open execution of {request:?} is not in a state for this change"),
    )
}

fn corrupt(what: &str, e: rusqlite::Error) -> ServerError {
    ServerError::new(
        ErrorCode::ProfileCorrupt,
        format!("{what} {AUTOMATION_DB}: {e}"),
    )
}

fn bad_row() -> ServerError {
    ServerError::new(
        ErrorCode::ProfileCorrupt,
        format!("{AUTOMATION_DB} has a row that cannot be read"),
    )
}

fn ms(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn unsigned(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
#[path = "ledger_tests.rs"]
mod tests;
