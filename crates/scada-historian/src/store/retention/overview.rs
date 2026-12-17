//! What a person confirms before deleting: the recovery state and how far the
//! records reach, from one snapshot.
use crate::store::{
    query::{control::Budget, HistoryReader, QueryControl},
    recovery::{self, StoreRecoveryState},
    SqliteStore, StoreResult,
};
use rusqlite::Connection;
use serde::Serialize;

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RetentionOverview {
    pub recovery: StoreRecoveryState,
    /// Sample times of the first and last record left, in any session.
    pub oldest_sample_ms: Option<i64>,
    pub latest_sample_ms: Option<i64>,
}

impl SqliteStore {
    pub fn retention_overview(&mut self, control: &QueryControl) -> StoreResult<RetentionOverview> {
        self.run_maintenance(control, true, |connection, budget| {
            budget.work.statement()?;
            connection.execute_batch("BEGIN DEFERRED")?;
            let result = read(connection, budget)?;
            budget.result(&serde_json::to_value(&result)?)?;
            budget.work.statement()?;
            connection.execute_batch("ROLLBACK")?;
            Ok(result)
        })
    }
}
impl HistoryReader {
    /// Read-only, also while another connection records.
    pub fn retention_overview(&mut self, control: &QueryControl) -> StoreResult<RetentionOverview> {
        self.store_snapshot(control, read)
    }
}

fn read(connection: &Connection, budget: &mut Budget) -> StoreResult<RetentionOverview> {
    let recovery = recovery::read_snapshot(connection, budget, &mut || Ok(()))?;
    budget.work.statement()?;
    // Two subqueries: each is one step in the time index.
    let (oldest_sample_ms, latest_sample_ms) = connection.query_row(
        "SELECT (SELECT min(sample_time_ms) FROM observations), (SELECT max(sample_time_ms) FROM observations)",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    budget.row()?;
    Ok(RetentionOverview {
        recovery,
        oldest_sample_ms,
        latest_sample_ms,
    })
}

#[cfg(test)]
mod tests;
