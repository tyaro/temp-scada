//! Explicit, quiescent maintenance of query observations, not physical erasure.
pub mod application;
pub mod clock_guard;
pub mod coordinator;
pub mod jobs;
pub mod overview;
pub mod policy;
pub mod preview;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use super::{
    id, invalid, next_commit,
    query::{control::Budget, QueryControl},
    Boundary, SessionSpec, SqliteStore, StoreError, StoreResult, MAX_SAFE,
};

/// The most ticks that one step of a retention job may remove.
pub const MAX_STEP_TICKS: usize = 1024;

impl From<super::query::QueryError> for StoreError {
    fn from(error: super::query::QueryError) -> Self {
        Self::Control(error)
    }
}

fn safe(time: i64) -> bool {
    (-(MAX_SAFE as i64)..=MAX_SAFE as i64).contains(&time)
}

pub(super) fn check_tick(connection: &Connection, time: i64) -> StoreResult<()> {
    let (cutoff, _) = fence(connection)?;
    if cutoff.is_some_and(|cutoff| time < cutoff) {
        return Err(StoreError::RetentionCutoff);
    }
    Ok(())
}

/// Returns a validated current fence and revision; required singleton rows cannot disappear in a join.
pub(super) fn fence(connection: &Connection) -> StoreResult<(Option<i64>, i64)> {
    let (cutoff, revision): (Option<i64>, i64) = connection
        .query_row(
            "SELECT cutoff_ms, revision_commit FROM retention_state WHERE singleton = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or(StoreError::CorruptData)?;
    let snapshot: i64 = connection
        .query_row(
            "SELECT last_commit FROM store_meta WHERE singleton = 1",
            [],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(StoreError::CorruptData)?;
    if snapshot < 0 || revision < 0 || revision > snapshot {
        return Err(StoreError::CorruptData);
    }
    let latest: Option<(i64, i64)> = connection.query_row(
        "SELECT cutoff_ms, completion_commit FROM retention_jobs WHERE state = 'complete' ORDER BY completion_commit DESC LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?)),
    ).optional()?;
    match cutoff {
        None if revision == 0 && latest.is_none() => {}
        Some(cutoff) if safe(cutoff) && revision > 0 && latest == Some((cutoff, revision)) => {}
        _ => return Err(StoreError::CorruptData),
    }
    Ok((cutoff, revision))
}

type TargetRow = (
    String,
    String,
    i64,
    Option<i64>,
    Option<String>,
    i64,
    Option<i64>,
    i64,
    Option<i64>,
);

/// What a step removes of one series in one session. `to` is the end of the last
/// tick's period, never past the cutoff or the known end of the recording.
struct Removed {
    from: i64,
    to: i64,
    records: usize,
}
/// By (series, session), and the total of observations.
type DeletionCounts = (BTreeMap<(String, String), Removed>, usize);

fn validate_ticks(
    connection: &Connection,
    ticks: &[(String, i64)],
    cutoff_ms: i64,
    budget: &mut Budget,
) -> StoreResult<DeletionCounts> {
    let mut removed = BTreeMap::<(String, String), Removed>::new();
    let mut observations = 0;
    for (session_id, sequence) in ticks {
        budget.work.statement()?;
        let (text, state, last_sequence, receipt_commit, payload, begin, end, snapshot, ended_ms): TargetRow = connection.query_row(
            "SELECT s.spec_json, s.state, s.last_sequence, c.commit_version, c.payload_json, s.begin_commit, s.end_commit, m.last_commit, e.end_ms FROM sessions s LEFT JOIN commits c ON c.session_id = s.session_id AND c.sequence = ?2 LEFT JOIN session_evidence e ON e.session_id = s.session_id CROSS JOIN store_meta m WHERE s.session_id = ?1 AND m.singleton = 1",
            params![session_id, sequence], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?)),
        ).optional()?.ok_or(StoreError::CorruptData)?;
        budget.row()?;
        budget.evidence_text(&text)?;
        let spec: SessionSpec = serde_json::from_str(&text).map_err(|_| StoreError::CorruptData)?;
        let spec = spec.validated().map_err(|_| StoreError::CorruptData)?;
        let payload = payload.ok_or(StoreError::CorruptData)?;
        budget.evidence_text(&payload)?;
        let payload: serde_json::Value =
            serde_json::from_str(&payload).map_err(|_| StoreError::CorruptData)?;
        if !matches!(state.as_str(), "closed" | "interrupted")
            || spec.session_id != *session_id
            || *sequence <= 0
            || *sequence > last_sequence
            || last_sequence > MAX_SAFE as i64
            || begin <= 0
            || end.is_none_or(|e| e <= begin || e > snapshot)
            || receipt_commit
                .is_none_or(|c| c <= begin || c > snapshot || end.is_some_and(|e| c >= e))
            || payload["sessionId"].as_str() != Some(session_id)
            || payload["sequence"].as_i64() != Some(*sequence)
            || payload["observations"]
                .as_array()
                .is_none_or(|a| a.len() != spec.members.len())
        {
            return Err(StoreError::CorruptData);
        }
        budget.work.statement()?;
        let mut statement = connection.prepare("SELECT series_id, segment_id, sample_time_ms, clock_epoch, commit_version FROM observations WHERE session_id = ?1 AND sequence = ?2 ORDER BY series_id")?;
        let mut rows = statement.query(params![session_id, sequence])?;
        let mut seen = 0;
        let mut stamp = None;
        while let Some(row) = rows.next()? {
            budget.row()?;
            let series: String = row.get(0)?;
            let segment: String = row.get(1)?;
            let time: i64 = row.get(2)?;
            let clock: String = row.get(3)?;
            let commit: i64 = row.get(4)?;
            let member = spec.members.get(seen).ok_or(StoreError::CorruptData)?;
            if member.series_id != series
                || member.segment_id != segment
                || !safe(time)
                || time >= cutoff_ms
                || ended_ms.is_some_and(|end| time >= end)
                || !id(&clock)
                || Some(commit) != receipt_commit
                || payload["sampleTimeMs"].as_i64() != Some(time)
                || payload["clockEpoch"].as_str() != Some(&clock)
                || payload["observations"][seen]["seriesId"].as_str() != Some(&series)
                || stamp
                    .as_ref()
                    .is_some_and(|old| old != &(time, clock.clone(), commit))
            {
                return Err(StoreError::CorruptData);
            }
            stamp = Some((time, clock, commit));
            // Time after the recording stopped was never recorded, so it cannot
            // expire.
            let to = time
                .saturating_add(member.period_ms as i64)
                .min(cutoff_ms)
                .min(ended_ms.unwrap_or(i64::MAX));
            let range = removed
                .entry((series, session_id.clone()))
                .or_insert(Removed {
                    from: time,
                    to,
                    records: 0,
                });
            range.from = range.from.min(time);
            range.to = range.to.max(to);
            range.records += 1;
            seen += 1;
        }
        if seen != spec.members.len() {
            return Err(StoreError::CorruptData);
        }
        observations += seen;
    }
    Ok((removed, observations))
}
