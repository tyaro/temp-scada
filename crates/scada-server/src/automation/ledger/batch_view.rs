//! What the screens show of the kept batches (S10b B4-5, batch-record-queue
//! design §4). Read-only.

use std::collections::HashMap;

use rusqlite::params;
use serde::{Deserialize, Serialize};

use super::batch_decisions::shape_in;
use super::batch_restore::BatchSending;
use super::batches::{batch_of, hub_key, BatchRow, BATCH_COLUMNS, OPEN_BATCHES};
use super::{record_failed, unsigned, Ledger};
use crate::error::ServerError;

/// The held batches listed at most, the oldest first.
pub const MAX_HELD_SHOWN: u32 = 200;

/// The rows hold up to 256 values each, and there may be 10,000: what is asked
/// every few seconds, with the ledger locked, must be told by the indexes.
/// Added to a ledger of any server; one that does not know it keeps it too.
pub(super) const INDEX: &str = "
    CREATE INDEX IF NOT EXISTS batches_never_sent
        ON batches (hub_id, command, contract_version, state, sent_at_ms)
        WHERE state = 'waiting' AND sent_at_ms IS NULL;";

const LINES: &str = "
    SELECT l.hub_id, l.command, l.contract_version, l.waiting,
        (SELECT COUNT(*) FROM batches n WHERE n.state = 'waiting' AND n.sent_at_ms IS NULL
          AND n.hub_id = l.hub_id AND n.command = l.command
          AND n.contract_version = l.contract_version),
        l.held, b.stored_at_ms, b.reason
    FROM (SELECT hub_id, command, contract_version, SUM(state = 'waiting') AS waiting,
            SUM(state = 'held') AS held, MIN(seq) AS oldest,
            MIN(CASE WHEN state = 'waiting' THEN seq END) AS first
          FROM batches WHERE state IN ('waiting', 'held')
          GROUP BY hub_id, command, contract_version) l
    LEFT JOIN batches b ON b.seq = l.first ORDER BY l.oldest";

const FIRST: &str = "b.seq IN (SELECT MIN(CASE WHEN state = 'waiting' THEN seq END) FROM batches
        WHERE state IN ('waiting', 'held') GROUP BY hub_id, command, contract_version)
    ORDER BY (SELECT MIN(o.seq) FROM batches o WHERE o.state IN ('waiting', 'held')
        AND o.hub_id = b.hub_id AND o.command = b.command
        AND o.contract_version = b.contract_version) LIMIT ?1";

/// The batches not done with, by DB Command and version, and whether they are
/// sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchQueue {
    /// Whether the ledger keeps its changes over a power failure. While it does
    /// not, no batch is kept or sent, and no decision is taken.
    pub keeps_changes: bool,
    pub sending: BatchSending,
    /// Why nothing is sent now, whatever the batch: a reason code, as of a
    /// batch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_sent: Option<String>,
    /// The batches waiting or held at most; with that many no other is kept.
    pub limit: u64,
    /// The one with the oldest batch first.
    pub lines: Vec<BatchLine>,
}

/// The batches of a DB Command's version. The first one is always sent first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchLine {
    /// In lower case. Only sent while this Hub is the one connected.
    pub hub_id: String,
    pub command: String,
    pub contract_version: String,
    pub waiting: u64,
    /// Of the waiting ones, those never sent: what a user can send to the
    /// applied version together.
    pub never_sent: u64,
    pub held: u64,
    /// Of the first one waiting: when it was kept, and why it was not recorded
    /// the last time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_stored_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_reason: Option<String>,
    /// Nothing goes to this version until a user has put this right.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped: Option<LineStop>,
    /// The version of the DB Command in the definition in effect; absent when
    /// that has none of it, or is another Hub's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LineStop {
    pub reason: String,
    pub at_ms: u64,
}

/// The batches a user can decide about one by one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedBatches {
    /// At most [`MAX_HELD_SHOWN`], the oldest first.
    pub held: Vec<QueuedBatch>,
    /// The first one waiting of each line, in the order of the lines.
    pub first: Vec<QueuedBatch>,
}

/// A kept batch without its values, and its run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedBatch {
    pub automation_name: String,
    pub triggered_at_ms: u64,
    /// In lower case.
    pub hub_id: String,
    /// Its `values` are always absent here.
    pub batch: BatchRow,
    /// The version it would be sent to if a user sent it again, to be
    /// confirmed; absent when it cannot be: the applied version has other
    /// columns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resend_to: Option<String>,
}

type LineKey = (String, String, String);

impl Ledger {
    pub(crate) fn batch_queue(
        &self,
        sending: BatchSending,
        not_sent: Option<&str>,
    ) -> Result<BatchQueue, ServerError> {
        let conn = self.conn()?;
        let applied = self.current()?;
        let mut stops = HashMap::new();
        let mut statement = conn
            .prepare(
                "SELECT hub_id, command, contract_version, reason, stopped_at_ms FROM batch_stops \
                 ORDER BY stopped_at_ms",
            )
            .map_err(|e| record_failed(&e))?;
        let rows = statement
            .query_map([], |row| {
                let key: LineKey = (row.get(0)?, row.get(1)?, row.get(2)?);
                let reason = row.get(3)?;
                let at_ms = unsigned(row.get(4)?);
                Ok((key, LineStop { reason, at_ms }))
            })
            .map_err(|e| record_failed(&e))?;
        for row in rows {
            let (key, stop) = row.map_err(|e| record_failed(&e))?;
            stops.insert(key, stop);
        }
        let mut statement = conn.prepare(LINES).map_err(|e| record_failed(&e))?;
        let rows = statement
            .query_map([], |row| {
                Ok(BatchLine {
                    hub_id: row.get(0)?,
                    command: row.get(1)?,
                    contract_version: row.get(2)?,
                    waiting: unsigned(row.get(3)?),
                    never_sent: unsigned(row.get(4)?),
                    held: unsigned(row.get(5)?),
                    first_stored_at_ms: row.get::<_, Option<i64>>(6)?.map(unsigned),
                    first_reason: row.get(7)?,
                    stopped: None,
                    applied_version: None,
                })
            })
            .map_err(|e| record_failed(&e))?;
        let mut lines = rows
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| record_failed(&e))?;
        let version_of = |hub_id: &str, command: &str| {
            shape_in(applied.as_ref(), hub_id, command).map(|(version, _)| version)
        };
        for line in &mut lines {
            let key = (
                line.hub_id.clone(),
                line.command.clone(),
                line.contract_version.clone(),
            );
            line.stopped = stops.remove(&key);
            line.applied_version = version_of(&line.hub_id, &line.command);
        }
        // One with nothing kept counts only for the applied version: new
        // batches of it are refused, or will wait.
        let mut idle: Vec<_> = stops
            .into_iter()
            .filter(|((hub_id, command, version), _)| {
                version_of(hub_id, command).as_ref() == Some(version)
            })
            .collect();
        idle.sort_by(|(a, _), (b, _)| a.cmp(b));
        for ((hub_id, command, version), stop) in idle {
            lines.push(BatchLine {
                hub_id,
                command,
                applied_version: Some(version.clone()),
                contract_version: version,
                waiting: 0,
                never_sent: 0,
                held: 0,
                first_stored_at_ms: None,
                first_reason: None,
                stopped: Some(stop),
            });
        }
        Ok(BatchQueue {
            keeps_changes: self.durable,
            sending,
            not_sent: not_sent.map(str::to_owned),
            limit: OPEN_BATCHES.unsigned_abs(),
            lines,
        })
    }

    pub(crate) fn queued_batches(&self) -> Result<QueuedBatches, ServerError> {
        self.queued_batches_up_to(MAX_HELD_SHOWN)
    }

    fn queued_batches_up_to(&self, held: u32) -> Result<QueuedBatches, ServerError> {
        Ok(QueuedBatches {
            held: self.queued(
                "b.state IN ('waiting', 'held') AND b.state = 'held' ORDER BY b.seq LIMIT ?1",
                held,
            )?,
            first: self.queued(FIRST, u32::MAX)?,
        })
    }

    fn queued(&self, which: &str, limit: u32) -> Result<Vec<QueuedBatch>, ServerError> {
        // The values may be 256 of each: not read.
        let columns = BATCH_COLUMNS.replace("b.column_values", "NULL");
        let mut statement = self
            .conn()?
            .prepare(&format!(
                "SELECT {columns}, r.automation_name, r.triggered_at_ms, b.hub_id, r.revision, \
                 r.automation_id FROM batches b JOIN runs r ON r.id = b.run_id WHERE {which}"
            ))
            .map_err(|e| record_failed(&e))?;
        let rows = statement
            .query_map(params![limit], |row| {
                let made: (u64, String) = (unsigned(row.get(20)?), row.get(21)?);
                let (name, at): (String, i64) = (row.get(17)?, row.get(18)?);
                let hub_id: String = row.get(19)?;
                Ok(batch_of(row)?.map(|batch| (made, name, unsigned(at), hub_id, batch)))
            })
            .map_err(|e| record_failed(&e))?;
        let applied = self.current()?;
        // Many are of the same definition.
        let mut kept = HashMap::new();
        let mut out = Vec::new();
        for row in rows {
            let (made, automation_name, triggered_at_ms, hub_id, batch) =
                row.map_err(|e| record_failed(&e))??;
            let resend_to = match shape_in(applied.as_ref(), &hub_id, &batch.command) {
                Some((version, shape)) if version != batch.contract_version => {
                    if !kept.contains_key(&made) {
                        let shape = self.shape_kept(made.0, &made.1)?;
                        kept.insert(made.clone(), shape);
                    }
                    (kept[&made].as_ref() == Some(&shape)).then_some(version)
                }
                _ => Some(batch.contract_version.clone()),
            };
            out.push(QueuedBatch {
                automation_name,
                triggered_at_ms,
                hub_id: hub_key(&hub_id),
                batch,
                resend_to,
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
#[path = "batch_view_tests.rs"]
mod tests;
