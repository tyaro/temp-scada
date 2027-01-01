//! The server's automations (S10b, server-automation design): the ledger
//! `automation.db`, the apply of the definitions (A2-1) and the engine that
//! runs them (A2-3) with their handshakes and recovery (A2-4), which follows
//! the applied revision through [`AutomationSide::revision`], and the sender of
//! the batches they kept (B4-4, [`queue`]).

pub(crate) mod apply;
pub(crate) mod batch;
pub(crate) mod batch_db;
pub(crate) mod dataset;
mod definition;
pub(crate) mod done_id;
pub(crate) mod engine;
pub(crate) mod ledger;
pub(crate) mod queue;
pub(crate) mod restore;
mod schedule;
mod signal;
pub(crate) mod status;
pub(crate) mod trial;

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use tokio::sync::{watch, Notify};
use tokio::task::JoinHandle;

use serde::{Deserialize, Serialize};

use crate::core::Shared;
use crate::error::{ErrorCode, ServerError};
use crate::ids::ServiceId;
use batch_db::BatchRecorder;
use definition::Definition;
use engine::{ExecutionLease, SoleServer};
use ledger::batch_restore::BatchSending;
use ledger::{now_ms, ExecutionState, Ledger, StoppedAutomation};
use restore::{Compared, LedgerNumberStore, BATCH_RESTORE_MARKER};

/// The key of the Hub's database, as it was registered.
#[derive(Clone)]
pub(crate) struct Registered {
    pub recorder: Arc<dyn BatchRecorder>,
    /// Another one at every registration, also of the same key: tells what
    /// was read with this one. Says nothing of the key itself.
    pub key: String,
}

/// The automations of one core: the ledger, the revision in effect and the
/// engine.
pub(crate) struct AutomationSide {
    ledger: Mutex<Ledger>,
    // The applied revision; bumped after every apply is stored. The engine
    // (A2-3) swaps its definitions on a change.
    revision: watch::Sender<u64>,
    lease: Mutex<Arc<dyn ExecutionLease>>,
    engine: Mutex<EngineSlot>,
    // Where batch records go (§4.5); none refuses such a definition.
    recorder: Mutex<Option<Registered>>,
    // When each automation was resumed last, by id. Changed and read only
    // with the ledger locked. One with a handshake goes by `zero_first`.
    resumed: Mutex<HashMap<String, Resumed>>,
    // The ledger's `zero_first`: the request tags that must be seen off
    // before a request is taken (§4.2), and the state of the Hub's values
    // published last when that was asked. An off before it does not count.
    // Changed only with the ledger locked.
    zero_first: Mutex<HashMap<String, u64>>,
    // The engine has something to look at again: a resume, a retry, a writer.
    wake: Notify,
    // The queue of the kept batches has something to look at again.
    batches: Notify,
    // Taken before the ledger's lock.
    compared: Mutex<Compared>,
}

/// The moment of a resume. What came up to it came while stopped.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Resumed {
    /// The state of the Hub's values published last.
    pub(crate) seq: u64,
    pub(crate) at_ms: u64,
}

#[derive(Debug, Default)]
struct EngineSlot {
    // The engine and the sender of the kept batches.
    tasks: Option<[JoinHandle<()>; 2]>,
    closed: bool,
}

impl std::fmt::Debug for AutomationSide {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AutomationSide")
            .field("revision", &*self.revision.borrow())
            .finish_non_exhaustive()
    }
}

impl AutomationSide {
    /// Opens the ledger. Never fails: a ledger that cannot be used refuses
    /// every apply and change (`record_failed`).
    pub(crate) fn open(dir: &Path) -> Self {
        let ledger = Ledger::open(dir);
        let revision = ledger.revision().unwrap_or(0);
        // One that cannot be read refuses every request too.
        let zero_first = ledger.zero_first().unwrap_or_default();
        Self {
            ledger: Mutex::new(ledger),
            revision: watch::channel(revision).0,
            lease: Mutex::new(Arc::new(SoleServer)),
            engine: Mutex::default(),
            recorder: Mutex::default(),
            resumed: Mutex::default(),
            zero_first: Mutex::new(zero_first.into_iter().map(|tag| (tag, 0)).collect()),
            wake: Notify::new(),
            batches: Notify::new(),
            compared: Mutex::default(),
        }
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Ledger> {
        // Every change is one transaction; nothing in memory to keep whole.
        self.ledger.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn revision(&self) -> watch::Receiver<u64> {
        self.revision.subscribe()
    }

    pub(crate) fn applied(&self, revision: u64) {
        self.revision.send_replace(revision);
        self.batches.notify_one();
    }

    /// Whether this server executes the automations now (§4.11).
    pub(crate) fn may_execute(&self) -> bool {
        let lease = Arc::clone(&self.lease.lock().unwrap_or_else(|e| e.into_inner()));
        lease.may_execute()
    }

    pub(crate) fn set_lease(&self, lease: Arc<dyn ExecutionLease>) {
        *self.lease.lock().unwrap_or_else(|e| e.into_inner()) = lease;
    }

    pub(crate) fn recorder(&self) -> Option<Arc<dyn BatchRecorder>> {
        self.registered().map(|now| now.recorder)
    }

    pub(crate) fn registered(&self) -> Option<Registered> {
        let recorder = self.recorder.lock().unwrap_or_else(|e| e.into_inner());
        recorder.clone()
    }

    /// Runs `change` unless `recorder` is not the one to record with any more;
    /// it stays until the end of `change`. Taken inside the ledger's lock,
    /// never around it.
    pub(crate) fn while_recording_with<T>(
        &self,
        recorder: &Arc<dyn BatchRecorder>,
        change: impl FnOnce() -> T,
    ) -> Option<T> {
        let now = self.recorder.lock().unwrap_or_else(|e| e.into_inner());
        now.as_ref()
            .is_some_and(|now| Arc::ptr_eq(&now.recorder, recorder))
            .then(change)
    }

    /// Whether `recorder` is still the one to record with.
    pub(crate) fn records_with(&self, recorder: &Arc<dyn BatchRecorder>) -> bool {
        self.recorder()
            .is_some_and(|now| Arc::ptr_eq(&now, recorder))
    }

    pub(crate) fn set_recorder(&self, recorder: Option<Arc<dyn BatchRecorder>>) {
        let registered = recorder.is_some();
        let recorder = recorder.map(|recorder| Registered {
            recorder,
            key: uuid::Uuid::now_v7().to_string(),
        });
        *self.recorder.lock().unwrap_or_else(|e| e.into_inner()) = recorder;
        if registered {
            if let Err(error) = self.lock().clear_key_stops() {
                eprintln!("scada-server: what was stopped for its key stays so: {error}");
            }
            self.batches.notify_one();
        }
    }

    /// Where the ledger's number is kept outside: compared anew before the
    /// next batch is sent.
    pub(crate) fn set_ledger_numbers(&self, numbers: Arc<dyn LedgerNumberStore>) {
        *self.compared.lock().unwrap_or_else(|e| e.into_inner()) = Compared {
            numbers: Some(numbers),
            ..Compared::default()
        };
        self.batches.notify_one();
    }

    /// Whether batches may be sent: the ledger was compared, and no stop is in
    /// effect.
    fn may_send(&self, dir: &Path, server: ServiceId) -> Result<bool, ServerError> {
        let mut compared = self.compared.lock().unwrap_or_else(|e| e.into_inner());
        let mut ledger = self.lock();
        if !compared.done {
            let numbers = compared.numbers.as_deref();
            let result = restore::compare(&mut ledger, dir, server, numbers);
            compared.error = result.as_ref().err().map(|e| e.message.clone());
            result?;
            compared.done = true;
            if let Some(stop) = ledger.sending_stop()? {
                eprintln!(
                    "scada-server: no batch is sent until a user resumes it: {:?}",
                    stop.reason
                );
            }
        }
        Ok(ledger.sending_stop()?.is_none())
    }

    pub(crate) fn batch_sending(&self) -> Result<BatchSending, ServerError> {
        self.lock_with_sending().map(|(_, sending)| sending)
    }

    /// The ledger locked, and whether its batches are sent.
    fn lock_with_sending(&self) -> Result<(MutexGuard<'_, Ledger>, BatchSending), ServerError> {
        let compared = self.compared.lock().unwrap_or_else(|e| e.into_inner());
        let ledger = self.lock();
        let sending = if compared.done {
            let stop = ledger.sending_stop()?;
            stop.map_or(BatchSending::Allowed, |stop| BatchSending::Stopped { stop })
        } else {
            let error = compared.error.clone();
            BatchSending::NotCompared { error }
        };
        Ok((ledger, sending))
    }

    /// When the automation was resumed last, by this process.
    pub(crate) fn resumed(&self, automation_id: &str) -> Option<Resumed> {
        let resumed = self.resumed.lock().unwrap_or_else(|e| e.into_inner());
        resumed.get(automation_id).copied()
    }

    fn zero_first(&self) -> MutexGuard<'_, HashMap<String, u64>> {
        self.zero_first.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The engine looks again at what waits.
    pub(crate) fn wake(&self) {
        self.wake.notify_one();
    }

    /// `requests` must be seen off in the state `seq` or a later one (§4.2),
    /// as the ledger, locked by the caller, has stored.
    pub(crate) fn see_off_first<'a>(
        &self,
        requests: impl IntoIterator<Item = &'a String>,
        seq: u64,
    ) {
        let mut zero_first = self.zero_first();
        for request in requests {
            zero_first.insert(request.clone(), seq);
        }
    }

    /// Whether the request must be seen off first. Asked with the ledger
    /// locked.
    pub(crate) fn is_zero_first(&self, request: &str) -> bool {
        self.zero_first().contains_key(request)
    }

    /// The request is off in the state `seq`.
    pub(crate) fn seen_off(&self, request: &str, seq: u64) {
        let counts = || {
            let zero_first = self.zero_first();
            zero_first.get(request).is_some_and(|from| seq >= *from)
        };
        if !counts() {
            return;
        }
        let ledger = self.lock();
        if !counts() {
            return;
        }
        match ledger.clear_zero_first(request) {
            Ok(()) => {
                self.zero_first().remove(request);
            }
            Err(error) => {
                eprintln!("scada-server: the request {request} seen off was not stored: {error}");
            }
        }
    }

    /// Ends the engine and the sender, and refuses every later change. A run
    /// in progress is cut off; a write it sent goes on in the relay. Its row stays
    /// `running` and is `uncertain` at the next start.
    pub(crate) fn close(&self) {
        let tasks = {
            let mut slot = self.engine.lock().unwrap_or_else(|e| e.into_inner());
            slot.closed = true;
            slot.tasks.take()
        };
        for task in tasks.into_iter().flatten() {
            task.abort();
        }
        self.lock().close();
    }
}

/// Starts the engine on the current Tokio runtime, the first time there is
/// one: the core may be started without (its reader is then given on one).
pub(crate) fn start(shared: &Arc<Shared>) {
    let side = &shared.automation;
    let mut slot = side.engine.lock().unwrap_or_else(|e| e.into_inner());
    if slot.closed || slot.tasks.is_some() {
        return;
    }
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        slot.tasks = Some([
            runtime.spawn(engine::run(Arc::clone(shared))),
            runtime.spawn(queue::run(Arc::clone(shared))),
        ]);
    }
}

/// Stops an automation of the definition in effect for `user` (§4.10). One
/// already stopped stays as it was; its row is answered.
pub(crate) fn stop(
    shared: &Shared,
    automation_id: &str,
    user: &str,
) -> Result<StoppedAutomation, ServerError> {
    apply::field("user", user).map_err(invalid)?;
    let mut ledger = shared.automation.lock();
    let definition = ledger.current()?.map(Definition::of).transpose()?;
    let automation = definition
        .as_ref()
        .and_then(|d| d.find(automation_id))
        .ok_or_else(|| invalid(format!("no automation {automation_id} is applied")))?;
    let now = now_ms();
    let starts = ledger.starts_within(automation_id, now)?;
    ledger.stop(&StoppedAutomation {
        stop_id: uuid::Uuid::now_v7().to_string(),
        automation_id: automation.id.clone(),
        automation_name: automation.name.clone(),
        request_tag: automation.request_tag().map(str::to_owned),
        stopped_at_ms: now,
        starts,
        stopped_by: Some(user.to_owned()),
    })
}

/// What the user confirmed to resume an automation: the definition in
/// effect and every stop the resume drops (its own, and the one of its
/// request tag).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumeConfirmed {
    /// 0 when nothing is applied.
    pub revision: u64,
    /// Their `stop_id`s.
    pub stops: Vec<String>,
}

/// Resumes a stopped automation, in the definition in effect or not;
/// `false` when it was not stopped. The engine kept watching its trigger,
/// so a tag already on does not start it, nor does a change published, or a
/// timer due, before the resume that it has not read yet; a handshake's
/// request must be seen off first, also across a restart (§4.2). The starts
/// of the last minute still count. Refused when what the user confirmed is
/// not what would be resumed now: another definition is applied, or another
/// stop is in effect.
pub(crate) fn resume(
    shared: &Shared,
    automation_id: &str,
    confirmed: &ResumeConfirmed,
) -> Result<bool, ServerError> {
    let mut ledger = shared.automation.lock();
    let definition = ledger.current()?.map(Definition::of).transpose()?;
    let request = definition
        .as_ref()
        .and_then(|d| d.find(automation_id))
        .and_then(|a| a.request_tag());
    let stops: BTreeSet<String> = ledger
        .stopped()?
        .into_iter()
        .filter(|stop| {
            stop.automation_id == automation_id
                || (request.is_some() && stop.request_tag.as_deref() == request)
        })
        .map(|stop| stop.stop_id)
        .collect();
    if stops.is_empty() {
        return Ok(false);
    }
    if ledger.revision()? != confirmed.revision
        || !stops
            .iter()
            .eq(&confirmed.stops.iter().cloned().collect::<BTreeSet<_>>())
    {
        return Err(invalid(format!(
            "the definition or the stop of {automation_id} changed since it was confirmed"
        )));
    }
    let Some(requests) = ledger.resume(automation_id, request)? else {
        return Ok(false);
    };
    let now = Resumed {
        seq: crate::values::published(shared),
        at_ms: now_ms(),
    };
    let side = &shared.automation;
    side.see_off_first(&requests, now.seq);
    let mut resumed = side.resumed.lock().unwrap_or_else(|e| e.into_inner());
    resumed.insert(automation_id.to_owned(), now);
    side.wake();
    Ok(true)
}

/// An administrator's retry of the clean-up of a `clear_failed` execution
/// (§4.9, §4 の 13): the engine writes the 0 once more and reads it back.
pub(crate) fn retry_cleanup(
    shared: &Shared,
    request: &str,
    run_id: &str,
) -> Result<(), ServerError> {
    let side = &shared.automation;
    let ledger = side.lock();
    let failed = ledger
        .open_execution(request)?
        .is_some_and(|open| open.run_id == run_id && open.state == ExecutionState::ClearFailed);
    if !failed {
        return Err(invalid(format!(
            "the execution {run_id} of {request:?} has no clean-up to try again"
        )));
    }
    ledger.set_clearing(request, run_id)?;
    ledger.set_clear_unsure(request, run_id, false)?;
    side.wake();
    Ok(())
}

/// Changes the kept batches as `user` decided, and has the queue look again.
pub(crate) fn decide_batches<T>(
    shared: &Shared,
    user: &str,
    change: impl FnOnce(&mut Ledger) -> Result<T, ServerError>,
) -> Result<T, ServerError> {
    apply::field("user", user).map_err(invalid)?;
    let side = &shared.automation;
    let changed = change(&mut side.lock())?;
    side.batches.notify_one();
    Ok(changed)
}

/// Sends the kept batches again after a restore. The marker goes first: one
/// that stayed would stop the sending at the next start again. Refused before
/// the ledger was compared: a stop it has may be of the copy, not of this
/// restore.
pub(crate) fn resume_sending(shared: &Shared, stop: &str, user: &str) -> Result<(), ServerError> {
    let marker = shared.profile.dir().join(BATCH_RESTORE_MARKER);
    let compared = &shared.automation.compared;
    let compared = compared.lock().unwrap_or_else(|e| e.into_inner());
    if !compared.done {
        return Err(invalid(
            "it is not known yet whether the ledger was restored".into(),
        ));
    }
    decide_batches(shared, user, |ledger| {
        if ledger.sending_stop()?.is_none_or(|now| now.id != stop) {
            return Err(invalid(
                "the sending of batches is not stopped as it was shown any more".into(),
            ));
        }
        match std::fs::remove_file(&marker) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(ServerError::storage(
                "the marker of the restore could not be removed, so nothing was changed",
                e,
            )),
            _ => ledger.resume_sending(stop, user),
        }
    })
}

fn invalid(message: String) -> ServerError {
    ServerError::new(ErrorCode::InvalidRequest, message)
}
