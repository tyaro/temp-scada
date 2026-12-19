//! The server's automations (S10b, server-automation design): the ledger
//! `automation.db`, the apply of the definitions (A2-1) and the engine that
//! runs them (A2-3), which follows the applied revision through
//! [`AutomationSide::revision`].

pub(crate) mod apply;
mod definition;
pub(crate) mod engine;
// The open executions' changes are used by the handshake's steps (A2-4);
// until then only their tests call them.
#[allow(dead_code)]
pub(crate) mod ledger;
mod schedule;
mod signal;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::core::Shared;
use crate::error::{ErrorCode, ServerError};
use definition::Definition;
use engine::{ExecutionLease, SoleServer};
use ledger::{now_ms, Ledger, StoppedAutomation};

/// The automations of one core: the ledger, the revision in effect and the
/// engine.
pub(crate) struct AutomationSide {
    ledger: Mutex<Ledger>,
    // The applied revision; bumped after every apply is stored. The engine
    // (A2-3) swaps its definitions on a change.
    revision: watch::Sender<u64>,
    lease: Mutex<Arc<dyn ExecutionLease>>,
    engine: Mutex<EngineSlot>,
    // When each automation was resumed last, by id. Changed and read only
    // with the ledger locked. (Stops are also kept by a handshake's request
    // tag; those automations do not run before A2-4.)
    resumed: Mutex<HashMap<String, Resumed>>,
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
    task: Option<JoinHandle<()>>,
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
        Self {
            ledger: Mutex::new(ledger),
            revision: watch::channel(revision).0,
            lease: Mutex::new(Arc::new(SoleServer)),
            engine: Mutex::default(),
            resumed: Mutex::default(),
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
    }

    /// Whether this server executes the automations now (§4.11).
    pub(crate) fn may_execute(&self) -> bool {
        let lease = Arc::clone(&self.lease.lock().unwrap_or_else(|e| e.into_inner()));
        lease.may_execute()
    }

    pub(crate) fn set_lease(&self, lease: Arc<dyn ExecutionLease>) {
        *self.lease.lock().unwrap_or_else(|e| e.into_inner()) = lease;
    }

    /// When the automation was resumed last, by this process.
    pub(crate) fn resumed(&self, automation_id: &str) -> Option<Resumed> {
        let resumed = self.resumed.lock().unwrap_or_else(|e| e.into_inner());
        resumed.get(automation_id).copied()
    }

    /// Ends the engine and refuses every later change. A run in progress is
    /// cut off; a write it sent goes on in the relay. Its row stays
    /// `running` and is `uncertain` at the next start.
    pub(crate) fn close(&self) {
        let task = {
            let mut slot = self.engine.lock().unwrap_or_else(|e| e.into_inner());
            slot.closed = true;
            slot.task.take()
        };
        if let Some(task) = task {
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
    if slot.closed || slot.task.is_some() {
        return;
    }
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        slot.task = Some(runtime.spawn(engine::run(Arc::clone(shared))));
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
        automation_id: automation.id.clone(),
        automation_name: automation.name.clone(),
        request_tag: automation.request_tag().map(str::to_owned),
        stopped_at_ms: now,
        starts,
        stopped_by: Some(user.to_owned()),
    })
}

/// Resumes a stopped automation, in the definition in effect or not;
/// `false` when it was not stopped. The engine kept watching its trigger,
/// so a tag already on does not start it, nor does a change published, or a
/// timer due, before the resume that it has not read yet. The starts of the
/// last minute still count.
pub(crate) fn resume(shared: &Shared, automation_id: &str) -> Result<bool, ServerError> {
    let ledger = shared.automation.lock();
    let definition = ledger.current()?.map(Definition::of).transpose()?;
    let request = definition
        .as_ref()
        .and_then(|d| d.find(automation_id))
        .and_then(|a| a.request_tag());
    let was_stopped = ledger.resume(automation_id, request)?;
    if was_stopped {
        let now = Resumed {
            seq: crate::values::published(shared),
            at_ms: now_ms(),
        };
        let side = &shared.automation;
        let mut resumed = side.resumed.lock().unwrap_or_else(|e| e.into_inner());
        resumed.insert(automation_id.to_owned(), now);
    }
    Ok(was_stopped)
}

fn invalid(message: String) -> ServerError {
    ServerError::new(ErrorCode::InvalidRequest, message)
}
