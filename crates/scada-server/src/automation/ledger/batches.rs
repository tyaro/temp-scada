//! The queue of batch records in the ledger (S10b B4-4, batch-record-queue
//! design §3).
//!
//! - `batches`: one row per batch kept to be sent, in the order they came. A
//!   row is stored in the same change that ends its run, so `done` is told to
//!   the PLC only for one that is kept.
//! - `batch_ids`: which identities were kept, with a hash of their values: a
//!   request repeated is told from another batch of the same identity, also
//!   once the values were dropped.
//! - `batch_stops`: the DB Commands, by version, nothing is sent to until a
//!   user has put them right.

use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::batch_decisions::{BatchDecision, BatchDecisionKind};
use super::{
    add_column, bad_row, finish_run, ms, now_ms, record_failed, transition, unsigned,
    ExecutionState, Ledger, ResultWrite, RunOutcome, RUN_INTERRUPTED,
};
use crate::automation::batch::{BatchEntry, SentValue};
use crate::automation::batch_db::{
    BatchTarget, BATCH_ANSWER_LOST, BATCH_CONTRACT_CHANGED, BATCH_KEY_REFUSED,
};
use crate::error::{ErrorCode, ServerError};

/// The batches not done with that are kept at most (§3.4).
pub(crate) const OPEN_BATCHES: i64 = 10_000;
/// The identities remembered (§3.1).
const IDS_KEPT: i64 = 1_000_000;
/// The older ones are deleted once per this many new ones.
const IDS_PRUNE_EVERY: i64 = 100;
/// A batch not done with.
pub(super) const OPEN: &str = "state IN ('waiting', 'held')";

/// Where a kept batch stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchState {
    /// To be sent.
    Waiting,
    /// Not sent any more until a user decides.
    Held,
    /// The database has it.
    Recorded,
    /// Of a server that sent before it answered the PLC: it was not
    /// recorded, and the PLC was told so.
    NotRecorded,
    /// A user gave it up.
    Dropped,
}

impl BatchState {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Held => "held",
            Self::Recorded => "recorded",
            Self::NotRecorded => "not_recorded",
            Self::Dropped => "dropped",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        [
            Self::Waiting,
            Self::Held,
            Self::Recorded,
            Self::NotRecorded,
            Self::Dropped,
        ]
        .into_iter()
        .find(|state| state.as_str() == text)
    }
}

/// A batch record as it was kept (§4.5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchRow {
    pub run_id: String,
    pub command: String,
    /// The version and the record's name it is sent with.
    pub contract_version: String,
    /// Whether that version allows it to be sent again by itself after a result
    /// that is not known.
    pub resend: bool,
    pub record_name: String,
    /// As it is sent, in JSON, and so are the values.
    pub batch_id: Value,
    /// Absent once it was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values: Option<Vec<SentValue>>,
    pub stored_at_ms: u64,
    /// Just before it was sent; absent: certainly not recorded by a send of
    /// this server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at_ms: Option<u64>,
    /// Its answer is awaited, or not stored yet.
    pub sending: bool,
    pub state: BatchState,
    /// Counts every change of this row: what a user decides is of the row as
    /// it was shown.
    pub changes: u32,
    /// How often it was tried.
    pub tries: u32,
    /// Of the last try, another one each time; of the one that may have
    /// recorded it, when no later one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub correlation_id: Option<String>,
    /// Why it was not recorded the last time, or is held.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// What a user decided last about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<BatchDecision>,
}

/// What became of a batch to be kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kept {
    /// It is in the queue, or was with the same values, and its run succeeded.
    Stored,
    /// The identity was kept with other values. Nothing was changed.
    OtherValues,
    /// Nothing was changed.
    Full,
}

/// A batch about to be sent.
#[derive(Debug)]
pub(crate) struct ToSend {
    pub triggered_at_ms: u64,
    pub batch: BatchRow,
    /// What the apply fixed of its DB Command.
    pub target: Option<BatchTarget>,
}

/// What an answer makes of the batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Answered {
    Recorded,
    /// Certainly not recorded: tried again later.
    Again(String),
    /// It may have been recorded, and is sent again as it is: its DB Command
    /// allows that.
    Unsettled(String),
    /// Not sent any more until a user decides. `unknown`: it may have been
    /// recorded.
    Held {
        reason: String,
        unknown: bool,
    },
    /// Certainly not recorded, and nothing goes to this DB Command until a user
    /// has put it right.
    Stopped(String),
}

/// Counts the changes of a row, whoever makes them.
pub(super) const COUNT_CHANGES: &str = "
    CREATE TRIGGER batches_changed AFTER UPDATE ON batches BEGIN
        UPDATE batches SET changes = OLD.changes + 1 WHERE seq = NEW.seq;
    END;";

/// The tables; also of a ledger brought up to this form.
pub(super) const TABLES: &str = "
    CREATE TABLE batches (
        seq INTEGER PRIMARY KEY AUTOINCREMENT,
        run_id TEXT NOT NULL UNIQUE,
        hub_id TEXT NOT NULL,
        command TEXT NOT NULL,
        contract_version TEXT NOT NULL,
        record_name TEXT NOT NULL,
        batch_id TEXT NOT NULL,
        column_values TEXT,
        stored_at_ms INTEGER NOT NULL,
        sent_at_ms INTEGER,
        state TEXT NOT NULL,
        tries INTEGER NOT NULL DEFAULT 0,
        correlation_id TEXT,
        reason TEXT,
        sending INTEGER NOT NULL DEFAULT 0,
        decision TEXT,
        decided_by TEXT,
        decided_at_ms INTEGER,
        changes INTEGER NOT NULL DEFAULT 0,
        resend INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX batches_open ON batches (state, hub_id, command, contract_version, seq)
        WHERE state IN ('waiting', 'held');
    CREATE TABLE batch_ids (
        seq INTEGER PRIMARY KEY AUTOINCREMENT,
        hub_id TEXT NOT NULL,
        record_name TEXT NOT NULL,
        batch_id TEXT NOT NULL,
        values_hash BLOB NOT NULL,
        run_id TEXT NOT NULL,
        UNIQUE (hub_id, record_name, batch_id)
    );
    CREATE TABLE batch_stops (
        hub_id TEXT NOT NULL,
        command TEXT NOT NULL,
        contract_version TEXT NOT NULL,
        reason TEXT NOT NULL,
        stopped_at_ms INTEGER NOT NULL,
        PRIMARY KEY (hub_id, command, contract_version)
    );";

/// The rows of form 2, whose batches were sent before the PLC was answered.
/// None is sent by itself: one whose result is not known is held, as the PLC
/// may have asked for the same batch again since.
pub(super) fn take_over(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO batches (run_id, hub_id, command, contract_version, record_name, batch_id, \
         column_values, stored_at_ms, sent_at_ms, state, tries, correlation_id, reason) \
         SELECT b.run_id, lower(COALESCE(d.hub_id, '')), b.command, b.contract_version, \
         b.record_name, b.batch_id, b.column_values, b.stored_at_ms, b.sent_at_ms, \
         CASE WHEN r.outcome = 'succeeded' THEN 'recorded' \
              WHEN b.sent_at_ms IS NOT NULL AND r.outcome IN ('uncertain', 'running') THEN 'held' \
              ELSE 'not_recorded' END, \
         b.sent_at_ms IS NOT NULL, \
         CASE WHEN b.sent_at_ms IS NOT NULL THEN b.run_id END, \
         CASE WHEN r.outcome = 'running' THEN ?1 ELSE r.reason END \
         FROM batches_2 b JOIN runs r ON r.id = b.run_id \
         LEFT JOIN definitions d ON d.revision = r.revision ORDER BY r.seq",
        [RUN_INTERRUPTED],
    )
    .map(|_| ())
}

/// A ledger of form 3, which knew of no user's decisions: whatever has the mark
/// was being sent.
pub(super) fn add_decisions(conn: &Connection) -> rusqlite::Result<()> {
    add_column(conn, "batches", "sending", "INTEGER NOT NULL DEFAULT 0")?;
    add_column(conn, "batches", "decision", "TEXT")?;
    add_column(conn, "batches", "decided_by", "TEXT")?;
    add_column(conn, "batches", "decided_at_ms", "INTEGER")?;
    add_column(conn, "batches", "changes", "INTEGER NOT NULL DEFAULT 0")?;
    conn.execute_batch(COUNT_CHANGES)?;
    conn.execute(
        "UPDATE batches SET sending = 1 WHERE state = 'waiting' AND sent_at_ms IS NOT NULL",
        [],
    )
    .map(|_| ())
}

/// Whether a batch may be sent again by itself; of the ones kept before, none.
/// A change of the form: a server that does not know the column would send one
/// that waits with its mark, at once and whatever its DB Command allows.
pub(super) fn add_resend(conn: &Connection) -> rusqlite::Result<()> {
    add_column(conn, "batches", "resend", "INTEGER NOT NULL DEFAULT 0")
}

/// A server that stopped while it sent did not see the answer: it may have been
/// recorded. Only a batch whose DB Command allows that is sent again by itself.
pub(super) fn settle_unanswered(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE batches SET state = CASE WHEN resend THEN 'waiting' ELSE 'held' END, \
         sending = 0, reason = ?1 WHERE state = 'waiting' AND sending = 1",
        [BATCH_ANSWER_LOST],
    )
    .map(|_| ())
}

/// One spelling of a Hub's id ([`crate::relay::same_hub_id`]).
pub(super) fn hub_key(hub_id: &str) -> String {
    hub_id.trim().to_ascii_lowercase()
}

/// The identity whatever the integer's type: an `int64` is sent as a text.
fn id_key(id: &Value) -> String {
    id.as_str().map_or_else(|| id.to_string(), str::to_owned)
}

/// The same for the same values in another order of the columns.
fn values_hash(values: &[SentValue]) -> Result<Vec<u8>, ServerError> {
    let mut values: Vec<&SentValue> = values.iter().collect();
    values.sort_by(|a, b| a.column.cmp(&b.column));
    let json = serde_json::to_vec(&values).map_err(|_| bad_row())?;
    Ok(Sha256::digest(json).to_vec())
}

fn prune_ids(conn: &Connection, kept: i64) -> rusqlite::Result<usize> {
    conn.execute(
        &format!(
            "DELETE FROM batch_ids WHERE seq <= (SELECT MAX(seq) FROM batch_ids) - ?1 \
             AND run_id NOT IN (SELECT run_id FROM batches WHERE {OPEN})"
        ),
        [kept],
    )
}

pub(super) const BATCH_COLUMNS: &str =
    "b.run_id, b.command, b.contract_version, b.record_name, b.batch_id, \
    b.column_values, b.stored_at_ms, b.sent_at_ms, b.state, b.tries, b.correlation_id, b.reason, \
    b.sending, b.decision, b.decided_by, b.decided_at_ms, b.changes, b.resend";

pub(super) fn batch_of(row: &Row<'_>) -> rusqlite::Result<Result<BatchRow, ServerError>> {
    let batch_id: String = row.get(4)?;
    let values: Option<String> = row.get(5)?;
    let state: String = row.get(8)?;
    let values = values.map(|values| serde_json::from_str(&values));
    let decision: Option<String> = row.get(13)?;
    let decision = match decision.map(|kind| BatchDecisionKind::parse(&kind)) {
        Some(Some(kind)) => Some(BatchDecision {
            kind,
            user: row.get(14)?,
            at_ms: unsigned(row.get(15)?),
        }),
        Some(None) => return Ok(Err(bad_row())),
        None => None,
    };
    let (Ok(batch_id), Ok(values), Some(state)) = (
        serde_json::from_str(&batch_id),
        values.transpose(),
        BatchState::parse(&state),
    ) else {
        return Ok(Err(bad_row()));
    };
    Ok(Ok(BatchRow {
        run_id: row.get(0)?,
        command: row.get(1)?,
        contract_version: row.get(2)?,
        record_name: row.get(3)?,
        batch_id,
        values,
        stored_at_ms: unsigned(row.get(6)?),
        sent_at_ms: row.get::<_, Option<i64>>(7)?.map(unsigned),
        state,
        tries: row.get(9)?,
        correlation_id: row.get(10)?,
        reason: row.get(11)?,
        sending: row.get(12)?,
        changes: row.get(16)?,
        resend: row.get(17)?,
        decision,
    }))
}

impl Ledger {
    /// Refuses when a power failure may take a change back: `done` may then be
    /// told for a batch that is gone, or one sent twice whose mark is.
    pub(super) fn keeps_changes(&self) -> Result<(), ServerError> {
        if self.durable {
            return Ok(());
        }
        Err(ServerError::new(
            ErrorCode::RecordFailed,
            "the automation ledger does not keep its changes over a power failure",
        ))
    }

    /// Keeps a batch and ends its run with `done` still to be told, in one
    /// change; at most `limit` are kept that are not done with. One of the same
    /// identity and values as before is not kept again. When it is refused
    /// nothing is changed, and the run goes on. `done_id` is the identity, to be
    /// told with `done` if the handshake has a tag for it.
    pub(crate) fn keep_batch(
        &mut self,
        request: &str,
        hub_id: &str,
        entry: &BatchEntry,
        done_id: Option<i64>,
        limit: i64,
    ) -> Result<Kept, ServerError> {
        self.keeps_changes()?;
        let hub_id = hub_key(hub_id);
        let id = id_key(&entry.batch_id);
        let hash = values_hash(&entry.values)?;
        let tx = self
            .conn_mut()?
            .transaction()
            .map_err(|e| record_failed(&e))?;
        let before: Option<Vec<u8>> = tx
            .query_row(
                "SELECT values_hash FROM batch_ids \
                 WHERE hub_id = ?1 AND record_name = ?2 AND batch_id = ?3",
                params![hub_id, entry.record_name, id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| record_failed(&e))?;
        let reason = match before {
            Some(before) if before != hash => return Ok(Kept::OtherValues),
            Some(_) => Some(crate::automation::batch_db::BATCH_KEPT_BEFORE),
            None => {
                let open: i64 = tx
                    .query_row(
                        &format!("SELECT COUNT(*) FROM batches WHERE {OPEN}"),
                        [],
                        |row| row.get(0),
                    )
                    .map_err(|e| record_failed(&e))?;
                if open >= limit {
                    return Ok(Kept::Full);
                }
                insert(&tx, &hub_id, entry, &id, &hash)?;
                None
            }
        };
        transition(
            &tx,
            (request, &entry.run_id),
            &[ExecutionState::Running],
            false,
            ExecutionState::Done,
            Some(ResultWrite::Unsent),
            reason,
        )?;
        tx.execute(
            "UPDATE executions SET done_id = ?1 WHERE request_tag = ?2 AND run_id = ?3",
            params![done_id, request, entry.run_id],
        )
        .map_err(|e| record_failed(&e))?;
        finish_run(&tx, &entry.run_id, RunOutcome::Succeeded, 0, reason)?;
        tx.commit().map_err(|e| record_failed(&e))?;
        Ok(Kept::Stored)
    }

    /// The runs whose batches may be sent to the Hub, the oldest first, and how
    /// often each was changed. Each DB
    /// Command, by version, is a queue of its own: only its oldest one is ever
    /// sent, and one stopped does not keep the others back.
    pub(crate) fn batches_to_send(&self, hub_id: &str) -> Result<Vec<(String, u32)>, ServerError> {
        let conn = self.conn()?;
        let mut statement = conn
            .prepare(
                // Said twice: the index is of both states.
                "SELECT run_id, changes, MIN(seq) AS first FROM batches b \
                 WHERE state IN ('waiting', 'held') AND state = 'waiting' AND hub_id = ?1 \
                 AND NOT EXISTS (SELECT 1 FROM batch_stops s WHERE s.hub_id = b.hub_id \
                   AND s.command = b.command AND s.contract_version = b.contract_version) \
                 GROUP BY command, contract_version ORDER BY first",
            )
            .map_err(|e| record_failed(&e))?;
        let runs = statement
            .query_map([hub_key(hub_id)], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(|e| record_failed(&e))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| record_failed(&e))?;
        Ok(runs)
    }

    /// What to send of the run's batch.
    pub(crate) fn to_send(&self, run_id: &str) -> Result<ToSend, ServerError> {
        self.conn()?
            .query_row(
                &format!(
                    "SELECT {BATCH_COLUMNS}, r.triggered_at_ms, \
                     (SELECT t.value FROM definitions d, json_each(d.batch_targets) t \
                      WHERE d.revision = r.revision AND t.key = r.automation_id) \
                     FROM batches b JOIN runs r ON r.id = b.run_id WHERE b.run_id = ?1"
                ),
                [run_id],
                |row| {
                    let target: Option<String> = row.get(19)?;
                    let triggered_at_ms = unsigned(row.get(18)?);
                    Ok(batch_of(row)?.map(|batch| ToSend {
                        triggered_at_ms,
                        batch,
                        target: target.and_then(|target| serde_json::from_str(&target).ok()),
                    }))
                },
            )
            .map_err(|e| record_failed(&e))?
    }

    /// Notes, just before it is sent, that it may have been; `correlation_id`
    /// names this try. Refused when a user has decided about it since it was
    /// read.
    pub(crate) fn note_batch_sent(
        &self,
        batch: &BatchRow,
        correlation_id: &str,
    ) -> Result<(), ServerError> {
        self.keeps_changes()?;
        let changed = self
            .conn()?
            .execute(
                "UPDATE batches SET sending = 1, sent_at_ms = ?2, tries = tries + 1, \
                 correlation_id = ?3 \
                 WHERE run_id = ?1 AND state = 'waiting' AND contract_version = ?4",
                params![
                    batch.run_id,
                    ms(now_ms()),
                    correlation_id,
                    batch.contract_version
                ],
            )
            .map_err(|e| record_failed(&e))?;
        one_changed(changed, &batch.run_id)
    }

    /// What the answer makes of the batch. `before` is the batch from before
    /// this try: its mark, and the name of the try that left it, are put back
    /// when this one certainly recorded nothing.
    pub(crate) fn settle_batch(
        &mut self,
        before: &BatchRow,
        answered: &Answered,
    ) -> Result<(), ServerError> {
        let run_id = before.run_id.as_str();
        let tried = before.sent_at_ms.and(before.correlation_id.as_deref());
        let before = (before.sent_at_ms.map(ms), tried);
        match answered {
            Answered::Recorded => self.change_waiting(
                run_id,
                "state = 'recorded', column_values = NULL, reason = NULL",
                params![run_id],
            ),
            Answered::Again(reason) => self.change_waiting(
                run_id,
                "sent_at_ms = ?2, correlation_id = COALESCE(?3, correlation_id), reason = ?4",
                params![run_id, before.0, before.1, reason],
            ),
            Answered::Unsettled(reason) => {
                self.change_waiting(run_id, "reason = ?2", params![run_id, reason])
            }
            Answered::Held {
                reason,
                unknown: true,
            } => self.change_waiting(
                run_id,
                "state = 'held', reason = ?2",
                params![run_id, reason],
            ),
            Answered::Held {
                reason,
                unknown: false,
            } => self.change_waiting(
                run_id,
                "state = 'held', sent_at_ms = ?2, \
                 correlation_id = COALESCE(?3, correlation_id), reason = ?4",
                params![run_id, before.0, before.1, reason],
            ),
            Answered::Stopped(reason) => self.stop_line(run_id, before, reason),
        }
    }

    fn stop_line(
        &mut self,
        run_id: &str,
        before: (Option<i64>, Option<&str>),
        reason: &str,
    ) -> Result<(), ServerError> {
        let tx = self
            .conn_mut()?
            .transaction()
            .map_err(|e| record_failed(&e))?;
        let stored = (|| {
            tx.execute(
                "UPDATE batches SET sending = 0, sent_at_ms = ?2, \
                 correlation_id = COALESCE(?3, correlation_id), reason = ?4 \
                 WHERE run_id = ?1 AND state = 'waiting'",
                params![run_id, before.0, before.1, reason],
            )?;
            tx.execute(
                "INSERT OR REPLACE INTO batch_stops \
                 (hub_id, command, contract_version, reason, stopped_at_ms) \
                 SELECT hub_id, command, contract_version, ?2, ?3 FROM batches WHERE run_id = ?1",
                params![run_id, reason, ms(now_ms())],
            )?;
            if reason == BATCH_CONTRACT_CHANGED {
                // It may be in the table of the old version: only a user can tell.
                tx.execute(
                    "UPDATE batches SET state = 'held', reason = ?2 \
                     WHERE state = 'waiting' AND sent_at_ms IS NOT NULL \
                     AND (hub_id, command, contract_version) = \
                     (SELECT hub_id, command, contract_version FROM batches WHERE run_id = ?1)",
                    params![run_id, reason],
                )?;
            }
            Ok(())
        })();
        stored.map_err(|e: rusqlite::Error| record_failed(&e))?;
        tx.commit().map_err(|e| record_failed(&e))
    }

    fn change_waiting(
        &self,
        run_id: &str,
        set: &str,
        params: impl rusqlite::Params,
    ) -> Result<(), ServerError> {
        let changed = self
            .conn()?
            .execute(
                &format!(
                    "UPDATE batches SET sending = 0, {set} \
                     WHERE run_id = ?1 AND state = 'waiting'"
                ),
                params,
            )
            .map_err(|e| record_failed(&e))?;
        one_changed(changed, run_id)
    }

    /// Whether the Hub's DB Command is not of this version any more: a new
    /// batch of it is not kept until the definition is applied again.
    pub(crate) fn contract_changed(
        &self,
        hub_id: &str,
        command: &str,
        contract_version: &str,
    ) -> Result<bool, ServerError> {
        self.conn()?
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM batch_stops WHERE hub_id = ?1 AND command = ?2 \
                 AND contract_version = ?3 AND reason = ?4)",
                params![
                    hub_key(hub_id),
                    command,
                    contract_version,
                    BATCH_CONTRACT_CHANGED
                ],
                |row| row.get(0),
            )
            .map_err(|e| record_failed(&e))
    }

    /// Another key was registered, or the server started with one: what the
    /// Hub refused for its key is tried again.
    pub(crate) fn clear_key_stops(&self) -> Result<(), ServerError> {
        self.conn()?
            .execute(
                &format!(
                    "DELETE FROM batch_stops WHERE reason IN ('{}', '{}')",
                    BATCH_KEY_REFUSED[0], BATCH_KEY_REFUSED[1]
                ),
                [],
            )
            .map(|_| ())
            .map_err(|e| record_failed(&e))
    }

    /// The batch the run kept; `None` when it kept none.
    pub(crate) fn batch(&self, run_id: &str) -> Result<Option<BatchRow>, ServerError> {
        self.conn()?
            .query_row(
                &format!("SELECT {BATCH_COLUMNS} FROM batches b WHERE run_id = ?1"),
                [run_id],
                batch_of,
            )
            .optional()
            .map_err(|e| record_failed(&e))?
            .transpose()
    }
}

fn one_changed(changed: usize, run_id: &str) -> Result<(), ServerError> {
    if changed == 1 {
        Ok(())
    } else {
        Err(ServerError::new(
            ErrorCode::InvalidRequest,
            format!("the run {run_id} has no batch record to send"),
        ))
    }
}

/// The definition applied now was checked against this version: what was
/// stopped for it goes on.
pub(super) fn resume_line(
    conn: &Connection,
    hub_id: &str,
    command: &str,
    contract_version: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM batch_stops WHERE hub_id = ?1 AND command = ?2 AND contract_version = ?3",
        params![hub_key(hub_id), command, contract_version],
    )
    .map(|_| ())
}

fn insert(
    tx: &Transaction<'_>,
    hub_id: &str,
    entry: &BatchEntry,
    id: &str,
    hash: &[u8],
) -> Result<(), ServerError> {
    let json = |value: serde_json::Result<String>| value.map_err(|_| bad_row());
    tx.execute(
        "INSERT INTO batches (run_id, hub_id, command, contract_version, record_name, \
         batch_id, column_values, stored_at_ms, state, resend) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'waiting', ?9)",
        params![
            entry.run_id,
            hub_id,
            entry.command,
            entry.contract_version,
            entry.record_name,
            json(serde_json::to_string(&entry.batch_id))?,
            json(serde_json::to_string(&entry.values))?,
            ms(now_ms()),
            entry.resend
        ],
    )
    .map_err(|e| record_failed(&e))?;
    tx.execute(
        "INSERT INTO batch_ids (hub_id, record_name, batch_id, values_hash, run_id) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![hub_id, entry.record_name, id, hash, entry.run_id],
    )
    .map_err(|e| record_failed(&e))?;
    if tx.last_insert_rowid() % IDS_PRUNE_EVERY == 0 {
        // The batch is kept all the same; the next one deletes what is left.
        if let Err(error) = prune_ids(tx, IDS_KEPT) {
            eprintln!("scada-server: old identities of batches were not deleted: {error}");
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "batches_tests.rs"]
pub(super) mod tests;
