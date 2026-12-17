//! Deleting the records past the retention period
//! (historian-retention-compaction design §4, §5.1): what an administrator
//! confirms, then the deletion itself while nothing records.
//!
//! A request names exactly what was confirmed: a new deletion up to a cutoff
//! over a known fence, or the end of one unfinished job. If the DB holds
//! anything else, nothing is deleted (`retention_changed`) and the caller
//! reads the preview again.
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use scada_historian::store::query::QueryError;
use scada_historian::store::retention::clock_guard::{
    ClockSample, CutoffRule, GuardState, RetentionAction,
};
use scada_historian::store::retention::coordinator::{
    CoordinatorInput, CoordinatorIntent, CoordinatorOutcome,
};
use scada_historian::store::retention::jobs::{JobRequest, JobStepRequest};
use scada_historian::store::retention::overview::RetentionOverview;
use scada_historian::store::retention::policy::derive_cutoff;
use scada_historian::store::{SqliteStore, StoreError};
use scada_runtime::recording_host::RecordingSupervisor;
use serde::Deserialize;
use serde_json::{json, Value};

use super::resume::{join_ended, settled};
use super::setup::{self, SetupFailure};
use super::{blocking, lock, InspectFailure, RecordingRuntime};
use crate::auth_phase::PhaseGuard;
use crate::recording_gate::RecordingGate;

/// No further job starts after this long.
const RUN_LIMIT_MS: u64 = 4 * 60 * 1000;
/// Between the two clock samples that the first job needs.
const SAMPLE_PAUSE: Duration = Duration::from_secs(1);
/// The ticks of a step; halved while a step does not fit the store's limits.
/// 512 ticks of the most series a session may have (8) fit.
const STEP_TICKS: u32 = 512;

/// The id of one `recording_retention_run`, for its audit rows and jobs.
pub fn new_retention_run_id() -> String {
    setup::new_id("retention")
}

/// The `number`th job of a run, from 1.
fn job_id(run_id: &str, number: u32) -> String {
    format!("{run_id}:{number}")
}

/// What an administrator confirmed.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum RetentionRequest {
    /// Delete the records before `confirmed_cutoff_ms`; the preview showed
    /// `expected_fence_ms` as the current fence.
    New {
        confirmed_cutoff_ms: i64,
        expected_fence_ms: Option<i64>,
    },
    /// Finish the unfinished job `job_id`, up to its own cutoff.
    Resume { job_id: String, cutoff_ms: i64 },
}

/// How an accepted deletion ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetentionEnd {
    /// The confirmed cutoff was reached.
    Completed,
    /// Stopped between two jobs (`time` or `cancelled`); more is left.
    Remaining(&'static str),
    /// `clock_unstable`, `step_limit`, `store_failed` or `refused`.
    Failed(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RetentionRun {
    pub end: RetentionEnd,
    /// Removed by this call, without an earlier run of the same job.
    pub deleted_ticks: u64,
    pub fence_ms: Option<i64>,
    /// An unfinished job is left: recording cannot start before it ends.
    pub job_pending: bool,
    pub elapsed_ms: u64,
}

impl RetentionRun {
    pub fn to_json(&self) -> Value {
        let (outcome, reason) = match self.end {
            RetentionEnd::Completed => ("completed", None),
            RetentionEnd::Remaining(reason) => ("remaining", Some(reason)),
            RetentionEnd::Failed(reason) => ("failed", Some(reason)),
        };
        json!({
            "outcome": outcome,
            "reason": reason,
            "deletedTicks": self.deleted_ticks,
            "fenceMs": self.fence_ms,
            "jobPending": self.job_pending,
            "elapsedMs": self.elapsed_ms,
        })
    }
}

impl RecordingRuntime {
    /// `recording_retention_preview` (design §5.1): what could be deleted
    /// now, or the unfinished job to end first. Reads one snapshot with the
    /// History host's reader, also while recording, and changes nothing.
    pub async fn retention_preview(&self) -> Result<Value, InspectFailure> {
        let ready = self
            .state
            .as_ref()
            .map_err(|_| InspectFailure::Unavailable)?;
        let overview =
            super::with_history_reader(ready, |reader, control| reader.retention_overview(control))
                .await
                .map_err(|_| InspectFailure::Failed)?;
        Ok(preview(&overview, setup::now_ms()))
    }

    /// Ask a running deletion to stop after its current job: the process is
    /// about to exit. Takes no lock, because the deletion holds them.
    pub fn stop_retention(&self) {
        if let Ok(ready) = &self.state {
            ready.retention_stop.store(true, Ordering::SeqCst);
        }
    }

    /// Whether [`Self::stop_retention`] was asked.
    pub fn retention_stopping(&self) -> bool {
        let stopping = |r: &super::Ready| r.retention_stop.load(Ordering::SeqCst);
        self.state.as_ref().is_ok_and(stopping)
    }

    /// `recording_retention_run` (design §5.1), while nothing records. A root
    /// left over an ended recording is taken back first. What was confirmed
    /// is compared after the store is taken, before the first write. The
    /// caller has recorded the start of `run_id`; its jobs are named after it.
    pub async fn retention_run(
        &self,
        gate: Option<&RecordingGate>,
        phase: &PhaseGuard<'_>,
        run_id: &str,
        request: RetentionRequest,
    ) -> Result<RetentionRun, SetupFailure> {
        let ready = self.state.as_ref().map_err(|_| SetupFailure::Unavailable)?;
        // A root over a running recording stays installed.
        let lent = lock(&ready.lent).as_ref().map(|w| w.borrow().phase);
        if lent.is_some_and(|phase| !settled(phase)) {
            return Err(SetupFailure::NotAllowed);
        }
        if let Some(gate) = gate {
            self.take_owner(gate, phase)
                .await
                .map_err(|_| SetupFailure::Busy)?;
        }
        let mut slot = ready.supervisor.lock().await;
        let supervisor = slot.as_mut().ok_or(SetupFailure::Unavailable)?;
        join_ended(supervisor).await?;
        let store = supervisor.take_store().map_err(|_| SetupFailure::Busy)?;
        *slot = None;
        let stop = ready.retention_stop.clone();
        let run_id = run_id.to_owned();
        let Some((store, result)) = blocking(store, move |store| {
            run(store, &run_id, request, &mut SystemClock::new(), &stop)
        })
        .await
        else {
            return Err(SetupFailure::StoreFailed);
        };
        // A store whose state cannot be read is not used again: recording
        // stays unavailable until a restart.
        if result == Err(Refused::StoreLost) {
            return Err(SetupFailure::StoreFailed);
        }
        let mut supervisor =
            RecordingSupervisor::try_new(store).map_err(|_| SetupFailure::StoreFailed)?;
        supervisor.set_commit_tap(ready.live.clone());
        *slot = Some(supervisor);
        result.map_err(|refused| match refused {
            Refused::Changed => SetupFailure::RetentionChanged,
            Refused::NotAllowed => SetupFailure::NotAllowed,
            Refused::StoreLost => SetupFailure::StoreFailed,
        })
    }
}

fn preview(overview: &RetentionOverview, now_ms: i64) -> Value {
    let recovery = &overview.recovery;
    let policy = recovery
        .applied_retention_policy
        .as_ref()
        .map(|p| &p.policy);
    let mut value = json!({
        "nowMs": now_ms,
        "fenceMs": recovery.retention_fence.cutoff_ms,
        "oldestMs": overview.oldest_sample_ms,
        "latestMs": overview.latest_sample_ms,
        "policyId": policy.map(|p| p.policy_id.as_str()),
        "retainForMs": policy.and_then(|p| match p.cutoff_rule {
            CutoffRule::Elapsed { retain_for_ms } => Some(retain_for_ms),
            CutoffRule::ExplicitCandidate => None,
        }),
    });
    if let Some(job) = &recovery.active_job {
        value["kind"] = json!("resume");
        value["jobId"] = json!(job.status.job_id);
        value["cutoffMs"] = json!(job.status.cutoff_ms);
        value["deletedTicks"] = json!(job.status.deleted_ticks);
    } else {
        let derived = policy.and_then(|p| derive_cutoff(p, now_ms).ok());
        value["kind"] = json!("new");
        value["cutoffMs"] = json!(derived.map(|d| d.cutoff_ms));
    }
    value
}

/// The wall and monotonic clock of one deletion.
trait RetentionClock {
    fn sample(&mut self) -> ClockSample;
    fn pause(&mut self, time: Duration);
}

struct SystemClock {
    epoch: String,
    started: Instant,
}
impl SystemClock {
    fn new() -> Self {
        Self {
            epoch: setup::new_id("clock"),
            started: Instant::now(),
        }
    }
}
impl RetentionClock for SystemClock {
    fn sample(&mut self) -> ClockSample {
        ClockSample {
            clock_epoch: self.epoch.clone(),
            wall_time_ms: setup::now_ms(),
            monotonic_ms: self.started.elapsed().as_millis() as u64,
            trusted: true,
        }
    }
    fn pause(&mut self, time: Duration) {
        std::thread::sleep(time);
    }
}

/// Why nothing was deleted, or the store cannot be used any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refused {
    /// The DB does not hold what was confirmed.
    Changed,
    /// A session is active, or no retention period is applied.
    NotAllowed,
    /// The store's state could not be read, before or after the deletion.
    StoreLost,
}

fn overview(store: &mut SqliteStore) -> Result<RetentionOverview, Refused> {
    store
        .retention_overview(&setup::control())
        .map_err(|_| Refused::StoreLost)
}

fn run(
    store: &mut SqliteStore,
    run_id: &str,
    request: RetentionRequest,
    clock: &mut impl RetentionClock,
    stop: &AtomicBool,
) -> Result<RetentionRun, Refused> {
    let before = overview(store)?.recovery;
    if before.active_session_id.is_some() {
        return Err(Refused::NotAllowed);
    }
    let first = clock.sample();
    let started = first.monotonic_ms;
    let mut deleted_ticks = 0;
    let end = match request {
        RetentionRequest::Resume { job_id, cutoff_ms } => {
            let job = before
                .active_job
                .map(|job| job.status)
                .filter(|job| job.job_id == job_id && job.cutoff_ms == cutoff_ms)
                .ok_or(Refused::Changed)?;
            match job.next_step {
                Some(step) => finish(store, &job_id, step, STEP_TICKS, &mut deleted_ticks),
                None => Err("step_limit"),
            }
            .map(|()| RetentionEnd::Completed)
        }
        RetentionRequest::New {
            confirmed_cutoff_ms,
            expected_fence_ms,
        } => {
            let fence = before.retention_fence.cutoff_ms;
            if before.active_job.is_some() || fence != expected_fence_ms {
                return Err(Refused::Changed);
            }
            let policy = before
                .applied_retention_policy
                .ok_or(Refused::NotAllowed)?
                .policy;
            let allowed = derive_cutoff(&policy, first.wall_time_ms)
                .map_err(|_| Refused::NotAllowed)?
                .cutoff_ms;
            // Not what this clock and period allow, or nothing to advance.
            if confirmed_cutoff_ms > allowed || fence.is_some_and(|f| confirmed_cutoff_ms <= f) {
                return Err(Refused::Changed);
            }
            let input = CoordinatorInput {
                policy,
                guard_state: GuardState::Unarmed,
                sample: first,
                candidate_cutoff_ms: None,
                confirmed_cutoff_ms: Some(confirmed_cutoff_ms),
                intent: CoordinatorIntent::Observe,
            };
            advance(store, run_id, input, clock, stop, &mut deleted_ticks)
        }
    }
    .unwrap_or_else(RetentionEnd::Failed);
    let after = overview(store)?.recovery;
    Ok(RetentionRun {
        end,
        deleted_ticks,
        fence_ms: after.retention_fence.cutoff_ms,
        job_pending: after.active_job.is_some(),
        elapsed_ms: clock.sample().monotonic_ms.saturating_sub(started),
    })
}

/// Job after job up to the confirmed cutoff, each with a fresh clock sample
/// compared with the one before.
fn advance(
    store: &mut SqliteStore,
    run_id: &str,
    mut input: CoordinatorInput,
    clock: &mut impl RetentionClock,
    stop: &AtomicBool,
    deleted_ticks: &mut u64,
) -> Result<RetentionEnd, &'static str> {
    let confirmed = input.confirmed_cutoff_ms;
    let started = input.sample.monotonic_ms;
    let primed = store.coordinate_retention_once(&input, &setup::control());
    primed.outcome.map_err(|_| "store_failed")?;
    input.guard_state = primed.next_state;
    clock.pause(SAMPLE_PAUSE);
    let mut number = 0;
    loop {
        if stop.load(Ordering::SeqCst) {
            return Ok(RetentionEnd::Remaining("cancelled"));
        }
        let last = input.sample.monotonic_ms;
        input.sample = clock.sample();
        while input.sample.monotonic_ms == last {
            clock.pause(Duration::from_millis(1));
            input.sample = clock.sample();
        }
        if input.sample.monotonic_ms.saturating_sub(started) >= RUN_LIMIT_MS {
            return Ok(RetentionEnd::Remaining("time"));
        }
        // The proposal and the start use the same state and sample, so the
        // start derives the same cutoff.
        input.intent = CoordinatorIntent::Observe;
        let proposed = store.coordinate_retention_once(&input, &setup::control());
        proposed.outcome.map_err(|_| "store_failed")?;
        let (cutoff_ms, expected_cutoff_ms) = match proposed.assessment.map(|a| a.action) {
            Some(RetentionAction::ProposeJob {
                cutoff_ms,
                expected_cutoff_ms,
                ..
            }) => (cutoff_ms, expected_cutoff_ms),
            Some(RetentionAction::WaitForClock) => return Err("clock_unstable"),
            _ => return Err("refused"),
        };
        number += 1;
        let job_id = job_id(run_id, number);
        input.intent = CoordinatorIntent::Begin(JobRequest {
            job_id: job_id.clone(),
            cutoff_ms,
            expected_cutoff_ms,
        });
        let begun = store.coordinate_retention_once(&input, &setup::control());
        match begun.outcome {
            Ok(CoordinatorOutcome::Begun(_)) => {}
            Ok(_) => return Err("refused"),
            Err(_) => return Err("store_failed"),
        }
        input.guard_state = begun.next_state;
        finish(store, &job_id, 1, STEP_TICKS, deleted_ticks)?;
        if Some(cutoff_ms) == confirmed {
            return Ok(RetentionEnd::Completed);
        }
    }
}

/// Every step left of a job. Never stops on a request, because an unfinished
/// job keeps recording from starting.
fn finish(
    store: &mut SqliteStore,
    job_id: &str,
    mut step: u64,
    mut max_ticks: u32,
    deleted_ticks: &mut u64,
) -> Result<(), &'static str> {
    loop {
        let request = JobStepRequest {
            job_id: job_id.to_owned(),
            step,
            max_ticks,
        };
        match store.step_retention_job(request, &setup::control()) {
            Ok(receipt) => {
                *deleted_ticks += receipt.deleted_ticks as u64;
                if receipt.completed {
                    return Ok(());
                }
                step += 1;
            }
            // Rolled back: the same step again, with less work.
            Err(StoreError::Control(
                QueryError::WorkLimit | QueryError::ByteLimit | QueryError::Deadline,
            )) => {
                if max_ticks == 1 {
                    return Err("step_limit");
                }
                max_ticks /= 2;
            }
            Err(_) => return Err("store_failed"),
        }
    }
}

#[cfg(test)]
mod tests;
