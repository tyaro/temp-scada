//! Explicit in-process lifecycle for one fixed recording group and one writer.
//! SDK work stays on Tokio; synchronous recorder/SQLite work stays off it.
mod plan_turn;
mod supervisor;
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub use supervisor::test_support;
pub use supervisor::{
    operations, CandidatePhase, PreflightCompletion, PreflightPhase, PreflightReport, PreflightRun,
    RecordingSupervisor, ResumeInspectionCompletion, ResumeInspectionPhase, ResumeInspectionRun,
    ResumeResolution, ResumeTicket, SupervisorError, SupervisorInitError, SupervisorState,
};
mod retention;
pub use plan_turn::{
    RecordingPlanGuardSnapshot, RecordingPlanTurnCompletion, RecordingPlanTurnIntent,
    RecordingPlanTurnReceipt, RecordingPlanTurnRun, RecordingPlanTurnSuccess,
};
mod types;
mod worker;
pub use retention::{
    RetentionGuardSnapshot, RetentionTurnCompletion, RetentionTurnInput, RetentionTurnRun,
};
pub use types::*;

use std::sync::Arc;

use banto_tagclient::RestClient;
use scada_historian::{
    recorder::{ManagedRecorderStart, RecorderConfig, SystemRecorderClock},
    store::{
        query::{CancellationToken, QueryControl},
        SqliteStore,
    },
};
use tokio::{runtime::Handle, sync::watch, task::JoinHandle};

use crate::recorder_source::{SdkRecorderPlan, SdkRecorderSource};

/// Owns the writer while idle and exactly one blocking worker while active.
/// Keep the SDK runtime alive through join. Drop requests cancellation without
/// aborting blocking I/O; a detached worker retains the writer until cleanup.
pub struct RecordingHost {
    store: Option<SqliteStore>,
    running: Option<Running>,
    status: watch::Sender<Arc<RecordingHostStatus>>,
    completion: Option<Arc<RecordingCompletion>>,
    retention: retention::RetentionOwner,
    last_clock_epoch: Option<String>,
    plan_turn: plan_turn::PlanOwner,
    commit_tap: Option<Arc<dyn CommitTap>>,
    #[cfg(test)]
    shutdown_gate: Option<Arc<worker::TestShutdownGate>>,
}
struct Running {
    cancel: CancellationToken,
    task: JoinHandle<worker::WorkerResult>,
}

impl RecordingHost {
    pub fn new(store: SqliteStore) -> Self {
        let (status, _) = watch::channel(Arc::new(RecordingHostStatus {
            run: None,
            session_id: None,
            plan: None,
            phase: RecordingPhase::Idle,
            progress: None,
            start_error: None,
            stop_requested: false,
            source_shutdown: None,
        }));
        Self {
            store: Some(store),
            running: None,
            status,
            completion: None,
            retention: retention::RetentionOwner::default(),
            last_clock_epoch: None,
            plan_turn: plan_turn::PlanOwner::default(),
            commit_tap: None,
            #[cfg(test)]
            shutdown_gate: None,
        }
    }

    fn writer_busy(&self) -> bool {
        self.running.is_some()
            || self.retention.running.is_some()
            || self.plan_turn.running.is_some()
    }

    pub fn state(&self) -> Arc<RecordingHostStatus> {
        self.status.borrow().clone()
    }

    /// The live tap of the runs started after this call.
    pub fn set_commit_tap(&mut self, tap: Arc<dyn CommitTap>) {
        self.commit_tap = Some(tap);
    }
    pub fn state_watch(&self) -> watch::Receiver<Arc<RecordingHostStatus>> {
        self.status.subscribe()
    }

    /// Acceptance only: database/clock startup is reported by the worker.
    /// Replacement is explicitly request_stop -> join -> start with a new session.
    /// A finished but unjoined worker remains Busy.
    /// Joined resumes require a clean pause, a different clock epoch, and no
    /// outstanding retention job/uncertainty or explicit-rearm requirement.
    pub fn start(
        &mut self,
        plan: SdkRecorderPlan,
        options: RecordingOptions,
        client: RestClient,
    ) -> Result<RecordingRun, RecordingHostError> {
        self.start_with(plan, options, worker::Start::Manual, client)
    }

    /// Accept a managed start. Activation and store validation run on the owned blocking worker.
    /// The supplied cancellation token also becomes this run's stop token.
    pub fn start_managed(
        &mut self,
        plan: SdkRecorderPlan,
        options: RecordingOptions,
        binding: ManagedRecorderStart,
        control: QueryControl,
        client: RestClient,
    ) -> Result<RecordingRun, RecordingHostError> {
        self.start_with(
            plan,
            options,
            worker::Start::Managed { binding, control },
            client,
        )
    }

    fn start_with(
        &mut self,
        plan: SdkRecorderPlan,
        options: RecordingOptions,
        start: worker::Start,
        client: RestClient,
    ) -> Result<RecordingRun, RecordingHostError> {
        if self.writer_busy() {
            return Err(RecordingHostError::Busy);
        }
        if self.state().phase == RecordingPhase::Faulted {
            return Err(RecordingHostError::WorkerFailed);
        }
        if self.store.is_none() {
            return Err(RecordingHostError::NoStore);
        }
        if self.plan_turn.recovery_required {
            return Err(RecordingHostError::PlanRecoveryRequired);
        }
        if self.completion.is_some() && !self.clean_pause() {
            return Err(RecordingHostError::UncleanPause);
        }
        if self.completion.is_some()
            && self.state().session_id.as_deref() == Some(&plan.session().session_id)
        {
            return Err(RecordingHostError::SessionReuse);
        }
        if self.retention.job_pending {
            return Err(RecordingHostError::RetentionPending);
        }
        if self.retention.rearm_required {
            return Err(RecordingHostError::RetentionRearmRequired);
        }
        if self.last_clock_epoch.as_ref() == Some(&options.clock_epoch) {
            return Err(RecordingHostError::ClockEpochReuse);
        }
        if let worker::Start::Managed { binding, .. } = &start {
            binding.validate().map_err(RecordingHostError::Config)?;
        }
        let runtime = Handle::try_current().map_err(|_| RecordingHostError::NoRuntime)?;
        let config = RecorderConfig {
            session: plan.session().clone(),
            plan: options.plan,
            period_ms: plan.session().members[0].period_ms,
            slot_count: options.slot_count,
            max_clock_skew_ms: options.max_clock_skew_ms,
        };
        config.validate().map_err(RecordingHostError::Config)?;
        let clock = SystemRecorderClock::new(options.clock_epoch.clone())
            .map_err(RecordingHostError::Clock)?;
        let source = SdkRecorderSource::start(plan, client).map_err(RecordingHostError::Source)?;
        let run = RecordingRun(Arc::new(()));
        self.status.send_replace(Arc::new(RecordingHostStatus {
            run: Some(run.clone()),
            session_id: Some(config.session.session_id.clone()),
            plan: Some(config.plan.clone()),
            phase: RecordingPhase::Starting,
            progress: None,
            start_error: None,
            stop_requested: false,
            source_shutdown: None,
        }));
        let cancel = match &start {
            worker::Start::Manual => CancellationToken::default(),
            worker::Start::Managed { control, .. } => control.cancellation.clone(),
        };
        self.completion = None;
        self.retention.clear_completion();
        self.plan_turn.clear_completion();
        self.last_clock_epoch = Some(options.clock_epoch);
        let store = self.store.take().expect("idle writer checked above");
        let status = self.status.clone();
        let worker_run = run.clone();
        let worker_cancel = cancel.clone();
        let worker = worker::Worker {
            start,
            store,
            config,
            clock,
            source,
            runtime,
            cancel: worker_cancel,
            status,
            run: worker_run,
            commit_tap: self.commit_tap.clone(),
            #[cfg(test)]
            shutdown_gate: self.shutdown_gate.take(),
        };
        let task = tokio::task::spawn_blocking(move || worker.run());
        self.running = Some(Running { cancel, task });
        Ok(run)
    }

    /// Requests cooperative cancellation. It does not confirm the final write,
    /// SQLite cleanup, SDK shutdown, worker completion, or writer release.
    pub fn request_stop(&mut self) {
        if let Some(running) = &self.running {
            running.cancel.cancel();
            self.status.send_modify(|status| {
                Arc::make_mut(status).stop_requested = true;
                if matches!(
                    status.phase,
                    RecordingPhase::Starting | RecordingPhase::Running
                ) {
                    Arc::make_mut(status).phase = RecordingPhase::Stopping;
                }
            });
        }
    }

    /// Cancellation-safe await: the handle stays owned here while awaiting.
    /// A timeout/cancelled caller may retry join; start stays Busy until then.
    /// Ok confirms worker joining; inspect start_error/report/source_shutdown
    /// separately for startup, storage cleanup and SDK failure.
    pub async fn join(&mut self) -> Result<Arc<RecordingCompletion>, RecordingHostError> {
        if self.retention.running.is_some() || self.plan_turn.running.is_some() {
            return Err(RecordingHostError::Busy);
        }
        let Some(running) = self.running.as_mut() else {
            return match self.state().phase {
                RecordingPhase::Joined => Ok(self.completion.clone().expect("joined completion")),
                RecordingPhase::Faulted => Err(RecordingHostError::WorkerFailed),
                _ => Err(RecordingHostError::NotRunning),
            };
        };
        let result = (&mut running.task).await;
        self.running.take();
        match result {
            Ok(result) => {
                #[cfg(feature = "closed-day-fence")]
                if let (Some(stamp), Some(receipt), Some(report)) = (
                    &result.stopped_clock,
                    &result.completion.activation_receipt,
                    &result.completion.report,
                ) {
                    if let Err(err) = result.store.record_stopped_clock(
                        &receipt.spec.session_id,
                        receipt.commit_version,
                        report.counters.committed_ticks,
                        stamp,
                    ) {
                        eprintln!("[banto-scada] session={} stopped recorder evidence unavailable; subsequent day seals will be deferred: {err}", receipt.spec.session_id);
                    }
                }
                self.store = Some(result.store);
                self.completion = Some(Arc::new(result.completion));
                self.status
                    .send_modify(|status| Arc::make_mut(status).phase = RecordingPhase::Joined);
                Ok(self.completion.clone().expect("joined completion"))
            }
            Err(_) => {
                self.status
                    .send_modify(|status| Arc::make_mut(status).phase = RecordingPhase::Faulted);
                Err(RecordingHostError::WorkerFailed)
            }
        }
    }

    /// Caller may now run retention or transfer/drop the writer. No implicit
    /// stop, join, reopen, policy application, or retry takes place here.
    pub fn take_store(&mut self) -> Result<SqliteStore, RecordingHostError> {
        if self.writer_busy() {
            return Err(RecordingHostError::Busy);
        }
        if self.state().phase == RecordingPhase::Faulted {
            return Err(RecordingHostError::WorkerFailed);
        }
        let store = self.store.take().ok_or(RecordingHostError::NoStore)?;
        self.status
            .send_modify(|status| Arc::make_mut(status).phase = RecordingPhase::NoStore);
        Ok(store)
    }
}
impl Drop for RecordingHost {
    fn drop(&mut self) {
        self.request_stop();
        self.cancel_retention_turn();
        self.cancel_plan_turn_on_drop();
    }
}

#[cfg(test)]
mod tests;
