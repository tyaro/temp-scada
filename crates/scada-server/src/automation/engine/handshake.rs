//! The steps of a handshake after its action, and the recovery (S10b A2-4,
//! server-automation design §4.9).
//!
//! Every open execution is a row of the ledger. What to do next is decided
//! from that row and from whether its request is on ([`Engine::step`]): the
//! same for a row whose action just ended and for one found after a
//! restart, a reconnection or an apply, so the design's table is the code.
//!
//! - Each change is stored before what it stands for is done. A row a task
//!   works on (`busy`) is left to the task.
//! - A fall of the request is kept (`fell`) whatever the execution is doing:
//!   once it fell, the result is never sent, also not by a write already
//!   waiting in the relay, as the PLC may raise the next request.
//! - The engine decides only once it has read every state published, so a
//!   fall it has not read yet is not missed.
//! - The result is written once. Only a bit that may be on is cleared.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use banto_tagclient::ValueQuality;
use tokio::time::Instant;

use super::{on_hub, Engine, Task, NOT_EXECUTING, SOURCE_NOT_GOOD};
use crate::api::{HubLink, HubLinkState};
use crate::automation::definition::Definition;
use crate::automation::ledger::{
    now_ms, CloseNote, ExecutionState, OpenExecution, ResultWrite, RunOutcome, RUN_INTERRUPTED,
};
use crate::automation::signal::Signal;
use crate::core::Shared;
use crate::error::{ErrorCode, ServerError};
use crate::hub_read::HubReadRequest;
use crate::relay::{AutomationWrite, RelayOutcome, Withdrawn, WriteValue};
use crate::values::{self, TapView};

/// The reason of a clean-up whose bit was still on when read back.
pub const CLEAR_STILL_ON: &str = "still_on";
/// The reason of a clean-up whose bits could not be read back.
pub const CLEAR_NOT_READ: &str = "not_read_back";

/// How long the cleared bits may take to be read back as 0: the Hub reads
/// the PLC at its own period.
const CLEAR_READ_LIMIT: Duration = Duration::from_secs(10);
const CLEAR_READ_AGAIN: Duration = Duration::from_millis(250);

/// The wait after a change of a row that could not be stored.
const STORE_RETRY: Duration = Duration::from_secs(5);

/// What `errorCode` says of a failed action (§4.1).
mod error_code {
    pub(super) const OTHER: i32 = 1;
    pub(super) const SOURCE_NOT_GOOD: i32 = 2;
    pub(super) const REJECTED: i32 = 3;
    pub(super) const TAGGED_OUT: i32 = 4;
    pub(super) const HUB: i32 = 5;
}

/// One open execution, as the engine keeps it.
#[derive(Debug)]
pub(super) struct Open {
    row: OpenExecution,
    // The definition the request was taken under.
    origin: Arc<Definition>,
    signal: Signal,
    // The request was seen off since it was taken.
    fell: Withdrawn,
    // A task works on it.
    busy: bool,
    // Not before this, after a change that could not be stored.
    wait: Option<Instant>,
    // Since when the request is only waited for to fall.
    waiting: Option<Instant>,
}

/// How a task of the engine ended.
#[derive(Debug)]
pub(super) enum StepEnd {
    /// What it did is in the ledger, as far as it could be stored.
    Stored,
    /// Nothing was done: the change before could not be stored.
    NotStored,
    /// `done`／`ng` were read back 0.
    Cleared,
    ClearFailed(String),
    /// The Hub was lost meanwhile: the clean-up goes on once it is back.
    HubLost,
}

/// What the row needs next.
enum Change {
    /// The server stopped in the action: what it wrote is not known.
    Interrupted,
    /// It stopped while the result was sent: the PLC may have it.
    AnswerUnknown,
    /// The request fell.
    Clearing,
    Late,
}

impl Open {
    pub(super) fn taken(row: OpenExecution, origin: Arc<Definition>, signal: Signal) -> Self {
        Self {
            busy: true,
            ..Self::found(row, origin, signal)
        }
    }

    fn found(row: OpenExecution, origin: Arc<Definition>, signal: Signal) -> Self {
        Self {
            row,
            origin,
            signal,
            fell: Arc::new(AtomicBool::new(false)),
            busy: false,
            wait: None,
            waiting: None,
        }
    }

    pub(super) fn forget(&mut self) {
        self.signal.forget();
    }

    fn fell(&self) -> bool {
        self.fell.load(Ordering::SeqCst)
    }

    /// The bit that tells the result; none for a failure without `ng`.
    fn bit(&self, outcome: RunOutcome) -> Option<&str> {
        match outcome {
            RunOutcome::Succeeded => Some(&self.row.tags.done),
            _ => self.row.tags.ng.as_deref(),
        }
    }

    /// Whether a result is still to be sent.
    fn to_answer(&self) -> bool {
        let tags = &self.row.tags;
        self.row.result_write == Some(ResultWrite::Unsent)
            && match self.row.state {
                ExecutionState::Done => true,
                ExecutionState::Ng => tags.ng.is_some() || tags.error_code.is_some(),
                _ => false,
            }
    }

    fn timeout(&self) -> Option<Duration> {
        self.origin
            .find(&self.row.automation_id)?
            .request_off_timeout()
    }

    /// When the request is late; `None` while it is not waited for, is not
    /// known to be on, or was noted.
    fn late_at(&self) -> Option<Instant> {
        if self.row.request_late_at_ms.is_some() || self.signal.is_on() != Some(true) {
            return None;
        }
        Some(self.waiting? + self.timeout()?)
    }
}

impl Engine {
    /// The open executions a server before this one left.
    pub(super) fn load_open(&mut self) {
        let ledger = self.shared.automation.lock();
        let rows = ledger.open_executions().unwrap_or_else(|error| {
            eprintln!("scada-server: the open executions cannot be read: {error}");
            Vec::new()
        });
        let mut origins: HashMap<u64, Arc<Definition>> = HashMap::new();
        for row in rows {
            let origin = match origins.get(&row.revision) {
                Some(origin) => Arc::clone(origin),
                None => {
                    let read = ledger
                        .definition(row.revision)
                        .and_then(|applied| applied.map(Definition::of).transpose());
                    let Ok(Some(origin)) = read else {
                        // Its tags stay reserved and its request is not taken.
                        eprintln!(
                            "scada-server: the definition of the open execution {} cannot be read",
                            row.run_id
                        );
                        continue;
                    };
                    let origin = Arc::new(origin);
                    origins.insert(row.revision, Arc::clone(&origin));
                    origin
                }
            };
            let request = row.tags.request.clone();
            self.open
                .insert(request, Open::found(row, origin, Signal::default()));
        }
    }

    /// Reads the rows again that a user's retry may have changed.
    pub(super) fn reload_failed(&mut self) {
        let failed: Vec<String> = self
            .open
            .iter()
            .filter(|(_, open)| open.row.state == ExecutionState::ClearFailed)
            .map(|(request, _)| request.clone())
            .collect();
        for request in failed {
            self.reload(&request);
        }
    }

    /// Whether the requests of the open executions are on in this state.
    pub(super) fn follow_open(&mut self, view: &TapView, switched: bool) {
        for (request, open) in &mut self.open {
            open.signal.follow(view.entry(request), switched);
            if open.signal.is_on() == Some(false) && on_hub(view.link(), &open.row.hub_id) {
                open.fell.store(true, Ordering::SeqCst);
            }
        }
    }

    /// When something of an open execution is due.
    pub(super) fn rows_due(&self) -> Option<Instant> {
        self.open
            .values()
            .filter(|open| !open.busy)
            .filter_map(|open| open.wait.or_else(|| open.late_at()))
            .min()
    }

    /// Takes every open execution as far as it goes now, then the requests
    /// that wait for one closed. Not while states are unread: a fall may be
    /// among them.
    pub(super) fn advance(&mut self) {
        if self.tap.as_ref().is_some_and(|tap| !tap.is_drained()) {
            return;
        }
        let link = self.shared.hub_side().link();
        let view = self.tap.as_ref().and_then(|tap| tap.last());
        // A write is bound to the Hub the request was seen on, and waits for
        // a writer (the host gives it after the reader).
        let writes = self.shared.hub_writer().is_some();
        let live = writes
            && view.as_ref().is_some_and(|view| {
                view.source().is_some() && view.link().generation == link.generation
            });
        let mut requests: Vec<String> = self.open.keys().cloned().collect();
        requests.sort();
        let mut closed = false;
        for request in requests {
            while self.step(&request, &link, live) {}
            closed |= !self.open.contains_key(&request);
        }
        if closed {
            self.watch();
        }
        if let Some(view) = view.filter(|view| view.source().is_some()) {
            self.requests(&view);
        }
    }

    /// One step of an open execution; `true` when its row changed and is to
    /// be looked at again.
    fn step(&mut self, request: &str, link: &HubLink, live: bool) -> bool {
        let Some(open) = self.open.get_mut(request) else {
            return false;
        };
        if open.busy || open.wait.is_some_and(|until| Instant::now() < until) {
            return false;
        }
        open.wait = None;
        if link.state == HubLinkState::Connected
            && link.hub_id.is_some()
            && !on_hub(link, &open.row.hub_id)
        {
            self.close(request, CloseNote::HubChanged);
            return false;
        }
        let change = match open.row.state {
            ExecutionState::Running => Change::Interrupted,
            ExecutionState::Done | ExecutionState::Ng
                if open.row.result_write == Some(ResultWrite::Sending) =>
            {
                Change::AnswerUnknown
            }
            ExecutionState::Done | ExecutionState::Ng | ExecutionState::Uncertain => {
                if open.fell() {
                    Change::Clearing
                } else if open.to_answer() {
                    let on = open.signal.is_on() == Some(true);
                    if live && on && self.shared.automation.may_execute() {
                        self.answer(request, link);
                    }
                    return false;
                } else {
                    open.waiting.get_or_insert_with(Instant::now);
                    if open.late_at().is_none_or(|at| Instant::now() < at) {
                        return false;
                    }
                    Change::Late
                }
            }
            ExecutionState::Clearing => {
                if live && self.shared.automation.may_execute() {
                    self.clear(request, link);
                }
                return false;
            }
            ExecutionState::ClearFailed => return false,
        };
        let run = open.row.run_id.clone();
        let stored = {
            let mut ledger = self.shared.automation.lock();
            match change {
                Change::Interrupted => {
                    let reason = Some(RUN_INTERRUPTED);
                    ledger.finish_execution(request, &run, RunOutcome::Uncertain, 0, reason)
                }
                Change::AnswerUnknown => {
                    let reason = Some(RUN_INTERRUPTED);
                    ledger.set_result_write(request, &run, ResultWrite::Unknown, reason)
                }
                Change::Clearing => ledger.set_clearing(request, &run),
                Change::Late => ledger.note_request_late(request, &run),
            }
        };
        if let Err(error) = stored {
            self.not_stored(request, &error);
            return false;
        }
        self.reload(request)
    }

    /// Nothing more is done for it until the change can be stored.
    fn not_stored(&mut self, request: &str, error: &ServerError) {
        eprintln!("scada-server: the open execution of {request} was not changed: {error}");
        if let Some(open) = self.open.get_mut(request) {
            open.wait = Some(Instant::now() + STORE_RETRY);
        }
    }

    /// Takes the row as it is stored now; `false` if it cannot be read.
    fn reload(&mut self, request: &str) -> bool {
        let row = self.shared.automation.lock().open_execution(request);
        match (row, self.open.get_mut(request)) {
            (Ok(Some(row)), Some(open)) => {
                if row.state != open.row.state {
                    open.waiting = None;
                }
                open.row = row;
                true
            }
            (Err(error), Some(_)) => {
                self.not_stored(request, &error);
                false
            }
            _ => {
                self.open.remove(request);
                false
            }
        }
    }

    /// Closes the execution. The next request, if on, is taken by
    /// [`Engine::requests`].
    fn close(&mut self, request: &str, note: CloseNote) {
        let Some(open) = self.open.get(request) else {
            return;
        };
        let closed = {
            let side = &self.shared.automation;
            let mut ledger = side.lock();
            let closed = ledger.close_execution(request, &open.row.run_id, note);
            if closed.is_ok() && note == CloseNote::HubChanged {
                side.see_off_first([&open.row.tags.request], values::published(&self.shared));
            }
            closed
        };
        if let Err(error) = closed {
            self.not_stored(request, &error);
            return;
        }
        self.open.remove(request);
    }

    fn step_task(&self, open: &Open, link: &HubLink) -> StepTask {
        StepTask {
            shared: Arc::clone(&self.shared),
            row: open.row.clone(),
            origin: Arc::clone(&open.origin),
            link: link.clone(),
        }
    }

    /// Step 2: sends the result, in its own task.
    fn answer(&mut self, request: &str, link: &HubLink) {
        let Some(open) = self.open.get(request) else {
            return;
        };
        let done = open.row.state == ExecutionState::Done;
        let (outcome, code) = if done {
            (RunOutcome::Succeeded, None)
        } else {
            (RunOutcome::Failed, open.row.tags.error_code.clone())
        };
        let bit = open.bit(outcome).map(str::to_owned);
        let task = self.step_task(open, link);
        let fell = Arc::clone(&open.fell);
        self.spawn(request, task.answer(code, bit, fell));
    }

    /// Steps 4 and 5: clears the bit that may be on and reads both back, in
    /// its own task.
    fn clear(&mut self, request: &str, link: &HubLink) {
        let Some(open) = self.open.get(request) else {
            return;
        };
        let may_be_on = matches!(
            open.row.result_write,
            Some(ResultWrite::Sending | ResultWrite::Accepted | ResultWrite::Unknown)
        );
        // The row no longer says which result it was; its run does.
        let outcome = self.shared.automation.lock().run_outcome(&open.row.run_id);
        let bit = match outcome {
            Ok(Some(outcome)) if may_be_on => open.bit(outcome).map(str::to_owned),
            Ok(_) => None,
            Err(error) => {
                self.not_stored(request, &error);
                return;
            }
        };
        let task = self.step_task(open, link);
        self.spawn(request, task.clear(bit));
    }

    fn spawn(
        &mut self,
        request: &str,
        step: impl std::future::Future<Output = StepEnd> + Send + 'static,
    ) {
        let task = self.tasks.spawn(step);
        let request = request.to_owned();
        if let Some(open) = self.open.get_mut(&request) {
            open.busy = true;
        }
        self.running.insert(task.id(), Task::Step { request });
    }

    /// A task of the execution ended; `None` when it stopped in the middle.
    /// What is next is decided by [`Engine::advance`].
    pub(super) fn step_ended(&mut self, request: &str, end: Option<StepEnd>) {
        let Some(open) = self.open.get_mut(request) else {
            return;
        };
        open.busy = false;
        match end {
            Some(StepEnd::Stored | StepEnd::HubLost) => {}
            // Not again at once.
            Some(StepEnd::NotStored) | None => open.wait = Some(Instant::now() + STORE_RETRY),
            Some(StepEnd::Cleared) => {
                let tags = &open.row.tags;
                let same = self
                    .definition
                    .as_ref()
                    .and_then(|d| d.find(&open.row.automation_id))
                    .is_some_and(|a| a.handshake_tags().as_ref() == Some(tags));
                let note = if same {
                    CloseNote::Cleared
                } else {
                    CloseNote::ClearedAfterChange
                };
                self.close(request, note);
                // Its request may be no one's now.
                self.watch();
                return;
            }
            Some(StepEnd::ClearFailed(reason)) => {
                let run = open.row.run_id.clone();
                let ledger = self.shared.automation.lock();
                let stored = ledger.set_clear_failed(request, &run, &reason);
                drop(ledger);
                if let Err(error) = stored {
                    self.not_stored(request, &error);
                    return;
                }
            }
        }
        self.reload(request);
    }
}

/// What one task of an execution works with.
struct StepTask {
    shared: Arc<Shared>,
    row: OpenExecution,
    origin: Arc<Definition>,
    link: HubLink,
}

impl StepTask {
    /// Step 2 of §4.9: `sending` is stored, then `errorCode` and the bit are
    /// written, each once, then the answer is stored. A code that was not
    /// accepted is not followed by `ng`: the PLC would read another one.
    async fn answer(
        self,
        code: Option<String>,
        bit: Option<String>,
        withdrawn: Withdrawn,
    ) -> StepEnd {
        if !self.store(ResultWrite::Sending, None) {
            return StepEnd::NotStored;
        }
        let run = &self.row.run_id;
        let number = WriteValue::Num(error_code_of(self.row.reason.as_deref()).into());
        let writes = [
            (code, number, format!("{run}:2")),
            (bit, WriteValue::Bool(true), format!("{run}:3")),
        ];
        let mut answer = (ResultWrite::Accepted, None);
        for (target, value, correlation_id) in writes {
            let Some(target) = target else { continue };
            let withdrawn = Some(Arc::clone(&withdrawn));
            answer = match self.write(target, value, correlation_id, withdrawn).await {
                Ok(()) => continue,
                Err(Unwritten::Unsent(reason) | Unwritten::Rejected(reason)) => {
                    (ResultWrite::Rejected, Some(reason))
                }
                Err(Unwritten::Unknown(reason)) => (ResultWrite::Unknown, Some(reason)),
            };
            break;
        }
        // Left `sending` when it is not stored: the PLC may have it.
        self.store(answer.0, answer.1.as_deref());
        StepEnd::Stored
    }

    fn store(&self, write: ResultWrite, reason: Option<&str>) -> bool {
        let (request, run) = (&self.row.tags.request, &self.row.run_id);
        let ledger = self.shared.automation.lock();
        let stored = ledger.set_result_write(request, run, write, reason);
        if let Err(error) = &stored {
            eprintln!("scada-server: the answer of the run {run} was not recorded: {error}");
        }
        stored.is_ok()
    }

    /// Steps 4 and 5 of §4.9.
    async fn clear(self, bit: Option<String>) -> StepEnd {
        if let Some(bit) = bit {
            // Once per attempt: one after a restart or a retry is another.
            let correlation_id = format!("{}:clear-{}", self.row.run_id, now_ms());
            let written = self
                .write(bit, WriteValue::Bool(false), correlation_id, None)
                .await;
            match written {
                Ok(()) => {}
                Err(Unwritten::Unsent(_)) if self.hub_lost() => return StepEnd::HubLost,
                Err(
                    Unwritten::Unsent(reason)
                    | Unwritten::Rejected(reason)
                    | Unwritten::Unknown(reason),
                ) => return StepEnd::ClearFailed(reason),
            }
        }
        let until = Instant::now() + CLEAR_READ_LIMIT;
        loop {
            let on = self.any_on().await;
            if self.hub_lost() {
                return StepEnd::HubLost;
            }
            if on == Some(false) {
                return StepEnd::Cleared;
            }
            if Instant::now() >= until {
                let reason = match on {
                    Some(_) => CLEAR_STILL_ON,
                    None => CLEAR_NOT_READ,
                };
                return StepEnd::ClearFailed(reason.to_owned());
            }
            tokio::time::sleep(CLEAR_READ_AGAIN).await;
        }
    }

    /// Whether `done` or `ng` is on now; `None` unless both are read with a
    /// good value.
    async fn any_on(&self) -> Option<bool> {
        let tags: Vec<String> = [Some(&self.row.tags.done), self.row.tags.ng.as_ref()]
            .into_iter()
            .flatten()
            .cloned()
            .collect();
        let request = HubReadRequest { tags: tags.clone() };
        let read = self.shared.hub_read(&request).await.ok()?;
        if read.hub_generation != self.link.generation {
            return None;
        }
        let mut on = false;
        for tag in &tags {
            let entry = read.values.values.iter().find(|entry| entry.tag == *tag)?;
            on |= entry.v.filter(|_| entry.q == ValueQuality::Good)? != 0.0;
        }
        Some(on)
    }

    /// Whether the Hub the step started with was lost or changed since.
    fn hub_lost(&self) -> bool {
        let now = self.shared.hub_side().link();
        now.generation != self.link.generation || !on_hub(&now, &self.row.hub_id)
    }

    async fn write(
        &self,
        target: String,
        value: WriteValue,
        correlation_id: String,
        withdrawn: Option<Withdrawn>,
    ) -> Result<(), Unwritten> {
        if !self.shared.automation.may_execute() {
            return Err(Unwritten::Unsent(NOT_EXECUTING.into()));
        }
        let write = AutomationWrite {
            automation_id: self.row.automation_id.clone(),
            automation_name: self.row.automation_name.clone(),
            project_id: self.origin.project_id.clone(),
            project_digest: self.origin.project_digest.clone(),
            target,
            value,
            correlation_id,
            hub_id: self.row.hub_id.clone(),
            hub_generation: self.link.generation,
        };
        let shared = Arc::clone(&self.shared);
        match crate::relay::relay_automation_write(shared, write, withdrawn).await {
            Ok(result) => {
                let reason = result.reason.unwrap_or_default();
                match result.outcome {
                    RelayOutcome::Accepted => Ok(()),
                    RelayOutcome::Rejected => Err(Unwritten::Rejected(reason)),
                    _ => Err(Unwritten::Unknown(reason)),
                }
            }
            Err(error) if error.code == ErrorCode::WriteUncertain => {
                Err(Unwritten::Unknown(error.code.as_str().into()))
            }
            Err(error) => Err(Unwritten::Unsent(error.code.as_str().into())),
        }
    }
}

/// A write that was not accepted, with the reason.
enum Unwritten {
    /// Refused before any send.
    Unsent(String),
    Rejected(String),
    Unknown(String),
}

fn error_code_of(reason: Option<&str>) -> i32 {
    match reason {
        Some(SOURCE_NOT_GOOD) => error_code::SOURCE_NOT_GOOD,
        Some("tagged_out" | "tag_unknown") => error_code::TAGGED_OUT,
        Some(
            "hub_unavailable" | "hub_mismatch" | "hub_unreachable" | "hub_key_invalid"
            | "hub_unsupported" | "hub_unidentified" | "hub_changed" | "hub_no_reader",
        ) => error_code::HUB,
        Some("record_failed" | "section_timeout" | "internal" | NOT_EXECUTING) | None => {
            error_code::OTHER
        }
        Some(_) => error_code::REJECTED,
    }
}
