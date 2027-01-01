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
//! - The fall is stored when seen, so the next server keeps to it too.
//! - After values were lost, the request that is on may be another one: the
//!   result is not given, and the request is waited for to fall.
//! - A result is sent only while the request is known to be on; one put off
//!   in the relay was not sent and waits again.
//! - The result is written once. Only a bit that may be on is cleared.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use banto_tagclient::ValueQuality;
use tokio::sync::watch;
use tokio::time::Instant;

use super::{on_hub, Engine, Task, NOT_EXECUTING, SOURCE_NOT_GOOD};
use crate::api::{HubLink, HubLinkState};
use crate::automation::batch::{is_of_the_values, HUB_SETTINGS_CHANGED};
use crate::automation::batch_db::{BATCH_NO_KEY, BATCH_OTHER_VALUES, BATCH_QUEUE_FULL};
use crate::automation::definition::{Action, Definition};
use crate::automation::done_id::BATCH_TAG_MOVED;
use crate::automation::ledger::{
    now_ms, CloseNote, ExecutionState, OpenExecution, ResultWrite, RunOutcome, RUN_INTERRUPTED,
};
use crate::automation::signal::Signal;
use crate::core::Shared;
use crate::error::{ErrorCode, ServerError};
use crate::hub_read::HubReadRequest;
use crate::relay::{
    same_hub_id, AutomationWrite, GivenUp, RelayOutcome, WriteValue, GIVEN_UP_LIMIT,
};
use crate::values::{self, TapView};

/// The reason of a clean-up whose bit was still on when read back.
pub const CLEAR_STILL_ON: &str = "still_on";
/// The reason of a clean-up whose bits could not be read back.
pub const CLEAR_NOT_READ: &str = "not_read_back";

/// How long the cleared bits may take to be read back as 0: the Hub reads
/// the PLC at its own period.
const CLEAR_READ_LIMIT: Duration = Duration::from_secs(10);
const CLEAR_READ_AGAIN: Duration = Duration::from_millis(250);

/// The waits before a clean-up that the Hub or the PLC could not be reached
/// for is tried again; the last one from then on.
const CLEAR_AGAIN: [Duration; 4] = [
    Duration::from_secs(5),
    Duration::from_secs(10),
    Duration::from_secs(20),
    Duration::from_secs(30),
];

/// The wait after a change of a row that could not be stored.
const STORE_RETRY: Duration = Duration::from_secs(5);

/// What `errorCode` says of a failed action (§4.1).
mod error_code {
    pub(super) const OTHER: i32 = 1;
    pub(super) const SOURCE_NOT_GOOD: i32 = 2;
    pub(super) const REJECTED: i32 = 3;
    pub(super) const TAGGED_OUT: i32 = 4;
    pub(super) const HUB: i32 = 5;
    pub(super) const OTHER_VALUES: i32 = 6;
    pub(super) const QUEUE_FULL: i32 = 7;
}

/// What the engine saw of a request, for the write that waits in the relay.
#[derive(Debug, Default)]
struct Seen {
    fell: AtomicBool,
    // Values were lost since it was taken.
    lost: AtomicBool,
    on: AtomicBool,
}

impl Seen {
    /// Why the result is not sent now. Answered once the engine has read
    /// every state published: a fall among the unread ones may be followed
    /// by the next request, which the last state alone does not tell.
    async fn given_up(&self, shared: &Shared, mut read: watch::Receiver<u64>) -> Option<ErrorCode> {
        if !caught_up(shared, &mut read).await {
            return Some(ErrorCode::RequestUnknown);
        }
        if self.fell.load(Ordering::SeqCst) {
            Some(ErrorCode::RequestWithdrawn)
        } else if self.lost.load(Ordering::SeqCst) || !self.on.load(Ordering::SeqCst) {
            Some(ErrorCode::RequestUnknown)
        } else {
            None
        }
    }
}

/// Waits until the engine has read every state published; `false` once it
/// stopped.
pub(super) async fn caught_up(shared: &Shared, read: &mut watch::Receiver<u64>) -> bool {
    loop {
        let published = values::published(shared);
        if *read.borrow_and_update() >= published {
            return true;
        }
        if read.changed().await.is_err() {
            return false;
        }
    }
}

/// What a run sees of its own request meanwhile.
pub(super) struct Watching {
    seen: Arc<Seen>,
    shared: Arc<Shared>,
    read: watch::Receiver<u64>,
    request: String,
    run: String,
}

impl Watching {
    /// Why nothing is to be sent for the request now ([`Seen::given_up`]).
    pub(super) async fn given_up(&self) -> Option<ErrorCode> {
        let answer = self.seen.given_up(&self.shared, self.read.clone());
        let answered = tokio::time::timeout(GIVEN_UP_LIMIT, answer).await;
        answered.unwrap_or(Some(ErrorCode::RequestUnknown))
    }

    /// The PLC was read with the request off, which the subscription may not
    /// say yet: one seen on now may be another. As after lost values, no
    /// result is given and it is waited for to fall.
    pub(super) fn read_off(&self) {
        self.seen.lost.store(true, Ordering::SeqCst);
        let ledger = self.shared.automation.lock();
        // The engine tries again.
        if let Err(error) = ledger.note_request(&self.request, &self.run, false, true) {
            eprintln!(
                "scada-server: what was read of {} was not stored: {error}",
                self.request
            );
        }
    }
}

/// One open execution, as the engine keeps it.
#[derive(Debug)]
pub(super) struct Open {
    row: OpenExecution,
    // The definition the request was taken under.
    origin: Arc<Definition>,
    signal: Signal,
    // Whether the request is on, and was seen off since it was taken.
    seen: Arc<Seen>,
    // Not before this, after what was seen could not be stored.
    seen_wait: Option<Instant>,
    // A task works on it.
    busy: bool,
    // Not before this, after a change that could not be stored.
    wait: Option<Instant>,
    // Since when the request is only waited for to fall.
    waiting: Option<Instant>,
    // The clean-ups in a row that are to be tried again.
    clears: usize,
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
    /// Only a user tries it again.
    ClearFailed(String),
    /// Not known to be cleared, as the Hub or the PLC was not reached: 0 is
    /// written again after a wait.
    ClearAgain(String),
    /// The Hub was lost meanwhile: the clean-up goes on once it is back.
    HubLost,
}

/// What the row needs next.
enum Change {
    /// The server stopped in the action: what it wrote is not known.
    Interrupted,
    /// It stopped before it kept the batch: the PLC may ask again.
    NotKept,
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
        let seen = Seen {
            fell: AtomicBool::new(row.request_fell_at_ms.is_some()),
            lost: AtomicBool::new(row.request_lost_at_ms.is_some()),
            on: AtomicBool::new(signal.is_on() == Some(true)),
        };
        Self {
            row,
            origin,
            signal,
            seen: Arc::new(seen),
            seen_wait: None,
            busy: false,
            wait: None,
            waiting: None,
            clears: 0,
        }
    }

    pub(super) fn watching(&self, shared: &Arc<Shared>, read: watch::Receiver<u64>) -> Watching {
        Watching {
            seen: Arc::clone(&self.seen),
            shared: Arc::clone(shared),
            read,
            request: self.row.tags.request.clone(),
            run: self.row.run_id.clone(),
        }
    }

    pub(super) fn forget(&mut self) {
        self.signal.forget();
        self.seen.on.store(false, Ordering::SeqCst);
    }

    fn fell(&self) -> bool {
        self.seen.fell.load(Ordering::SeqCst)
    }

    fn lost(&self) -> bool {
        self.seen.lost.load(Ordering::SeqCst)
    }

    /// Whether what was seen of the request is still to be stored. From
    /// `clearing` on it says nothing new.
    fn seen_unstored(&self) -> bool {
        let fell = self.fell() && self.row.request_fell_at_ms.is_none();
        let lost = self.lost() && self.row.request_lost_at_ms.is_none();
        (fell || lost)
            && !matches!(
                self.row.state,
                ExecutionState::Clearing | ExecutionState::ClearFailed
            )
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
            && !self.lost()
            && match self.row.state {
                ExecutionState::Done => true,
                ExecutionState::Ng => tags.ng.is_some() || tags.error_code.is_some(),
                _ => false,
            }
    }

    /// Whether its action only keeps a batch, which ends its run in the same
    /// change. Not one a server of the ledger's form 2 left, which sent it
    /// first.
    fn keeps_batches(&self) -> bool {
        let automation = self.origin.find(&self.row.automation_id);
        automation.is_some_and(|a| matches!(a.action, Action::BatchRecord { .. }))
            && self.row.batch_sent != Some(true)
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
            let on = open.signal.is_on();
            if on == Some(false) && on_hub(view.link(), &open.row.hub_id) {
                open.seen.fell.store(true, Ordering::SeqCst);
            }
            open.seen.on.store(on == Some(true), Ordering::SeqCst);
        }
        self.store_seen();
    }

    /// Values were lost: each request may have fallen and another be on.
    pub(super) fn lose_requests(&mut self) {
        for open in self.open.values() {
            open.seen.lost.store(true, Ordering::SeqCst);
        }
        self.store_seen();
    }

    /// Stores what was seen of the requests, also of executions a task works
    /// on.
    fn store_seen(&mut self) {
        let now = Instant::now();
        for (request, open) in &mut self.open {
            if !open.seen_unstored() || open.seen_wait.is_some_and(|until| now < until) {
                continue;
            }
            let ledger = self.shared.automation.lock();
            let (fell, lost) = (open.fell(), open.lost());
            match ledger.note_request(request, &open.row.run_id, fell, lost) {
                Ok(()) => {
                    let at = Some(now_ms());
                    let row = &mut open.row;
                    row.request_fell_at_ms = row.request_fell_at_ms.or(at.filter(|_| fell));
                    row.request_lost_at_ms = row.request_lost_at_ms.or(at.filter(|_| lost));
                    open.seen_wait = None;
                }
                Err(error) => {
                    eprintln!("scada-server: what was seen of {request} was not stored: {error}");
                    open.seen_wait = Some(now + STORE_RETRY);
                }
            }
        }
    }

    /// When something of an open execution is due.
    pub(super) fn rows_due(&self) -> Option<Instant> {
        let seen = self
            .open
            .values()
            .filter(|open| open.seen_unstored())
            .filter_map(|open| open.seen_wait);
        self.open
            .values()
            .filter(|open| !open.busy)
            .filter_map(|open| open.wait.or_else(|| open.late_at()))
            .chain(seen)
            .min()
    }

    /// Takes every open execution as far as it goes now, then the requests
    /// that wait for one closed. Not while states are unread: a fall may be
    /// among them.
    pub(super) fn advance(&mut self) {
        self.store_seen();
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
            self.see_leftovers(&view);
        }
        self.clear_leftovers(&link, live);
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
            ExecutionState::Running if open.keeps_batches() => Change::NotKept,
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
                Change::NotKept => {
                    let reason = Some(RUN_INTERRUPTED);
                    ledger.finish_execution(request, &run, RunOutcome::Failed, 0, reason)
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
                    open.clears = 0;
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
        let (tags, number) = (&open.row.tags, open.row.done_id);
        let (outcome, before) = if done {
            (RunOutcome::Succeeded, tags.done_id.as_ref().zip(number))
        } else {
            let code = error_code_of(open.row.reason.as_deref());
            (
                RunOutcome::Failed,
                tags.error_code.as_ref().map(|tag| (tag, code.into())),
            )
        };
        let before = before.filter(|_| !open.row.code_accepted);
        let before = before.map(|(tag, number)| (tag.clone(), number as f64));
        let bit = open.bit(outcome).map(str::to_owned);
        let task = self.step_task(open, link);
        let (seen, shared) = (Arc::clone(&open.seen), Arc::clone(&self.shared));
        let read = self.read.subscribe();
        let given_up: GivenUp = Arc::new(move || {
            let (seen, shared, read) = (Arc::clone(&seen), Arc::clone(&shared), read.clone());
            Box::pin(async move { seen.given_up(&shared, read).await })
        });
        self.spawn(request, task.answer(before, bit, given_up));
    }

    /// Steps 4 and 5: clears the bit that may be on and reads both back, in
    /// its own task.
    fn clear(&mut self, request: &str, link: &HubLink) {
        // As the ledger has it: the mark of a 0 before may not have been read
        // since, and is not to be taken off by what comes of this one.
        if !self.reload(request) {
            return;
        }
        let Some(open) = self.open.get(request) else {
            return;
        };
        if !self.may_clear(&open.row) {
            let ledger = self.shared.automation.lock();
            let reason = ErrorCode::WriteUncertain.as_str();
            let stored = ledger.set_clear_failed(request, &open.row.run_id, reason);
            drop(ledger);
            match stored {
                Ok(()) => drop(self.reload(request)),
                Err(error) => self.not_stored(request, &error),
            }
            return;
        }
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
        // Of what takes the next request: its PLC only looks at the number.
        let now = self.definition.clone().filter(|now| {
            let automation = now.find(&open.row.automation_id);
            let tags = automation.and_then(|a| a.handshake_tags());
            tags.is_some_and(|tags| tags == open.row.tags && tags.done_id.is_some())
        });
        if bit.is_some() {
            // Before it is sent: the next server must know of it.
            let (run, ledger) = (&open.row.run_id, self.shared.automation.lock());
            let stored = ledger.set_clear_unsure(request, run, true);
            drop(ledger);
            if let Err(error) = stored {
                self.not_stored(request, &error);
                return;
            }
        }
        self.spawn(request, task.clear(bit, now));
    }

    /// Whether the clean-up goes on without a user: no 0 before may come late,
    /// or it does no harm.
    fn may_clear(&self, row: &OpenExecution) -> bool {
        !row.clear_unsure || asks_again_safely(self.definition.as_deref(), row)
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
        let cleared = matches!(end, Some(StepEnd::Cleared | StepEnd::ClearAgain(_)));
        if cleared && !self.reload(request) {
            return;
        }
        // Looked at again: a definition applied meanwhile is the one that
        // takes the next request.
        let safe = self
            .open
            .get(request)
            .is_some_and(|open| self.may_clear(&open.row));
        let Some(open) = self.open.get_mut(request) else {
            return;
        };
        let end = match end {
            Some(StepEnd::Cleared) if !safe => {
                let reason = ErrorCode::WriteUncertain.as_str().to_owned();
                Some(StepEnd::ClearFailed(reason))
            }
            Some(StepEnd::ClearAgain(reason)) if !safe => Some(StepEnd::ClearFailed(reason)),
            end => end,
        };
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
            Some(StepEnd::ClearAgain(reason)) => {
                let wait = CLEAR_AGAIN[open.clears.min(CLEAR_AGAIN.len() - 1)];
                open.clears += 1;
                open.wait = Some(Instant::now() + wait);
                let run = open.row.run_id.clone();
                let ledger = self.shared.automation.lock();
                // Only what the user is shown; the state stays `clearing`.
                if let Err(error) = ledger.note_clear_again(request, &run, &reason) {
                    eprintln!("scada-server: the clean-up of {request} was not noted: {error}");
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
    /// Step 2 of §4.9: `sending` is stored, then the number (`errorCode`, or
    /// `doneId`) and the bit are written, each once, then the answer is stored.
    /// A number that was not accepted is not followed by its bit: the PLC would
    /// read another one. While the request is not known to be on, what is left
    /// is put off.
    async fn answer(
        self,
        before: Option<(String, f64)>,
        bit: Option<String>,
        given_up: GivenUp,
    ) -> StepEnd {
        if !self.store(ResultWrite::Sending, None) {
            return StepEnd::NotStored;
        }
        let run = &self.row.run_id;
        // The relay takes a correlation id once, also of a write put off.
        let again = match self.row.put_off {
            0 => String::new(),
            n => format!("-{n}"),
        };
        let number = before.map(|(tag, number)| (tag, WriteValue::Num(number)));
        let bit = bit.map(|tag| (tag, WriteValue::Bool(true)));
        let writes = [
            (number, format!("{run}:2{again}")),
            (bit, format!("{run}:3{again}")),
        ];
        let mut code_accepted = self.row.code_accepted;
        let mut answer = (ResultWrite::Accepted, None);
        let signals: Vec<String> = (writes.iter())
            .filter_map(|(write, _)| Some(write.as_ref()?.0.clone()))
            .collect();
        let mut left: Vec<&str> = signals.iter().map(String::as_str).collect();
        for (write, correlation_id) in writes {
            let Some((target, value)) = write else {
                continue;
            };
            // Before each: the Hub may get them elsewhere while the one before
            // is waited for.
            if let Some(reason) = self.not_to_be_told(&left).await {
                answer = (ResultWrite::Rejected, Some(reason));
                break;
            }
            left.remove(0);
            let is_code = matches!(value, WriteValue::Num(_));
            let given_up = Some(Arc::clone(&given_up));
            answer = match self.write(target, value, correlation_id, given_up).await {
                Ok(()) => {
                    code_accepted |= is_code;
                    continue;
                }
                Err(Unwritten::Unsent(reason)) if reason == ErrorCode::RequestUnknown.as_str() => {
                    return self.put_off(code_accepted);
                }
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

    /// Why the result is not told with `signals`: the Hub has them elsewhere by
    /// now; for `done`, also any tag the PLC compares, or its number is not
    /// known. The PLC asks again.
    async fn not_to_be_told(&self, signals: &[&str]) -> Option<String> {
        self.row.tags.done_id.as_ref()?;
        let done = self.row.state == ExecutionState::Done;
        if done && self.row.done_id.is_none() {
            return Some(ErrorCode::Internal.as_str().into());
        }
        let to_write = if done {
            ToWrite::Number
        } else {
            ToWrite::Bits(signals)
        };
        let id = &self.row.automation_id;
        tags_moved(
            &self.shared,
            &self.origin,
            id,
            self.link.generation,
            to_write,
        )
        .await
    }

    fn put_off(&self, code_accepted: bool) -> StepEnd {
        let (request, run) = (&self.row.tags.request, &self.row.run_id);
        let ledger = self.shared.automation.lock();
        match ledger.put_result_off(request, run, code_accepted) {
            Ok(()) => StepEnd::Stored,
            Err(error) => {
                // Left `sending`: not answered any more.
                eprintln!("scada-server: the answer of the run {run} was not put off: {error}");
                StepEnd::NotStored
            }
        }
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

    /// Steps 4 and 5 of §4.9. It is cleared only when a write of 0 was
    /// accepted. One whose result is not known may still be on its way, to the
    /// Hub or from it to the PLC, and clear the next answer whatever is
    /// accepted after it: the ledger keeps that there is one.
    ///
    /// With `now`, a definition with `doneId`, a bit found on that this
    /// execution did not write is cleared as well, and one that stays on is
    /// cleared again without a user (batch-done-id design §3).
    async fn clear(self, bit: Option<String>, now: Option<Arc<Definition>>) -> StepEnd {
        let mut cleared: Vec<String> = bit.into_iter().collect();
        let applied = now.as_deref().unwrap_or(&self.origin);
        if let Some(bit) = cleared.first() {
            if let Err(end) = self.write_off(bit, applied).await {
                return end;
            }
        }
        let until = Instant::now() + CLEAR_READ_LIMIT;
        loop {
            let on = self.bits_on().await;
            if self.hub_lost() {
                return StepEnd::HubLost;
            }
            if on.as_ref().is_some_and(Vec::is_empty) {
                return StepEnd::Cleared;
            }
            let late = Instant::now() >= until;
            if let (Some(on), true) = (&on, now.is_some()) {
                let other = on.iter().find(|bit| !cleared.contains(bit));
                if let Some(other) = other {
                    if let Err(error) = self.mark_unsure(true) {
                        eprintln!("scada-server: {other} was not cleared: {error}");
                        return StepEnd::NotStored;
                    }
                    if let Err(end) = self.write_off(other, applied).await {
                        return end;
                    }
                    cleared.push(other.clone());
                    continue;
                }
            }
            if late {
                return match on {
                    Some(_) if now.is_some() => StepEnd::ClearAgain(CLEAR_STILL_ON.to_owned()),
                    Some(_) => StepEnd::ClearFailed(CLEAR_STILL_ON.to_owned()),
                    None => StepEnd::ClearAgain(CLEAR_NOT_READ.to_owned()),
                };
            }
            tokio::time::sleep(CLEAR_READ_AGAIN).await;
        }
    }

    /// How the clean-up ends when the Hub does not have `bit` where it was
    /// applied with it.
    async fn not_where_applied(&self, bit: &str, applied: &Definition) -> Option<StepEnd> {
        self.row.tags.done_id.as_ref()?;
        let (id, generation) = (&self.row.automation_id, self.link.generation);
        let bits = ToWrite::Bits(&[bit]);
        let reason = tags_moved(&self.shared, applied, id, generation, bits).await?;
        Some(if reason == BATCH_TAG_MOVED {
            StepEnd::ClearFailed(reason)
        } else if self.hub_lost() {
            StepEnd::HubLost
        } else {
            StepEnd::ClearAgain(reason)
        })
    }

    /// The 0 marked last did not stay on its way. The mark of one before stays.
    fn sure(&self) {
        if self.row.clear_unsure {
            return;
        }
        if let Err(error) = self.mark_unsure(false) {
            let request = &self.row.tags.request;
            eprintln!("scada-server: the clean-up of {request} stays unsure: {error}");
        }
    }

    fn mark_unsure(&self, unsure: bool) -> Result<(), ServerError> {
        let (request, run) = (&self.row.tags.request, &self.row.run_id);
        let ledger = self.shared.automation.lock();
        ledger.set_clear_unsure(request, run, unsure)
    }

    /// Writes a 0, which the ledger has marked as not sure. The mark of one
    /// before stays. Not where the Hub has the bit elsewhere than in `applied`,
    /// which is looked at each time.
    async fn write_off(&self, bit: &str, applied: &Definition) -> Result<(), StepEnd> {
        if let Some(end) = self.not_where_applied(bit, applied).await {
            self.sure();
            return Err(end);
        }
        // Once per attempt: one after a restart or a retry is another.
        let which = if bit == self.row.tags.done {
            "done"
        } else {
            "ng"
        };
        let correlation_id = format!("{}:clear-{which}-{}", self.row.run_id, now_ms());
        let written = self
            .write(
                bit.to_owned(),
                WriteValue::Bool(false),
                correlation_id,
                None,
            )
            .await;
        let known = !matches!(written, Err(Unwritten::Unknown(_)));
        if known {
            self.sure();
        }
        match written {
            Ok(()) => Ok(()),
            Err(Unwritten::Unsent(_)) if self.hub_lost() => Err(StepEnd::HubLost),
            Err(Unwritten::Unknown(reason)) => Err(StepEnd::ClearAgain(reason)),
            Err(Unwritten::Unsent(reason) | Unwritten::Rejected(reason)) => {
                Err(if NOT_REACHED.contains(&reason.as_str()) {
                    StepEnd::ClearAgain(reason)
                } else {
                    StepEnd::ClearFailed(reason)
                })
            }
        }
    }

    /// Which of `done` and `ng` are on now; `None` unless both are read with a
    /// good value.
    async fn bits_on(&self) -> Option<Vec<String>> {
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
        let mut on = Vec::new();
        for tag in &tags {
            let entry = read.values.values.iter().find(|entry| entry.tag == *tag)?;
            if entry.v.filter(|_| entry.q == ValueQuality::Good)? != 0.0 {
                on.push(tag.clone());
            }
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
        given_up: Option<GivenUp>,
    ) -> Result<(), Unwritten> {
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
        relay(&self.shared, write, given_up).await
    }
}

/// Sends one write of the handshake.
pub(super) async fn relay(
    shared: &Arc<Shared>,
    write: AutomationWrite,
    given_up: Option<GivenUp>,
) -> Result<(), Unwritten> {
    if !shared.automation.may_execute() {
        return Err(Unwritten::Unsent(NOT_EXECUTING.into()));
    }
    match crate::relay::relay_automation_write(Arc::clone(shared), write, given_up).await {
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

/// What is about to be written of an automation with `doneId`.
#[derive(Debug, Clone, Copy)]
pub(super) enum ToWrite<'a> {
    /// Its number, then `done`.
    Number,
    /// Only these signals.
    Bits(&'a [&'a str]),
}

/// Why it is not to be written: the Hub has the tags elsewhere than
/// `definition` was applied with, or cannot tell.
pub(super) async fn tags_moved(
    shared: &Shared,
    definition: &Definition,
    automation: &str,
    generation: u64,
    to_write: ToWrite<'_>,
) -> Option<String> {
    let hub = match shared.hub_catalog().await {
        Ok(hub) => hub,
        Err(error) => return Some(error.code.as_str().into()),
    };
    if !same_hub_id(&hub.hub_id, &definition.hub_id) || hub.hub_generation != generation {
        return Some(ErrorCode::HubChanged.as_str().into());
    }
    let catalog = &hub.catalog.tags;
    let stays = match to_write {
        ToWrite::Number => definition.done_id_stays(automation, catalog),
        ToWrite::Bits(signals) => definition.signals_stay(automation, signals, catalog),
    };
    (!stays).then(|| BATCH_TAG_MOVED.into())
}

/// The reasons of a write not made because the Hub or the PLC could not be
/// reached, not because it was refused. The Hub answers `write_failed` while
/// it has no session with the PLC.
const NOT_REACHED: [&str; 4] = [
    "write_failed",
    "transport",
    "hub_unavailable",
    "section_timeout",
];

/// Whether the PLC may ask for the same again when it missed an answer to the
/// next request: a batch already kept is only answered again, another action
/// runs twice. Of what takes that request now, not of what ran.
fn asks_again_safely(now: Option<&Definition>, row: &OpenExecution) -> bool {
    now.is_some_and(|now| {
        now.automations.iter().any(|a| {
            a.handshake_tags().as_ref() == Some(&row.tags)
                && matches!(a.action, Action::BatchRecord { .. })
        })
    })
}

/// A write that was not accepted, with the reason.
pub(super) enum Unwritten {
    /// Refused before any send.
    Unsent(String),
    Rejected(String),
    /// It may be written still, also after a later write.
    Unknown(String),
}

fn error_code_of(reason: Option<&str>) -> i32 {
    match reason {
        Some(SOURCE_NOT_GOOD) => error_code::SOURCE_NOT_GOOD,
        Some(BATCH_OTHER_VALUES) => error_code::OTHER_VALUES,
        Some(BATCH_QUEUE_FULL) => error_code::QUEUE_FULL,
        Some("tagged_out" | "tag_unknown") => error_code::TAGGED_OUT,
        Some(
            "hub_unavailable" | "hub_mismatch" | "hub_unreachable" | "hub_key_invalid"
            | "hub_unsupported" | "hub_unidentified" | "hub_changed" | "hub_no_reader"
            | HUB_SETTINGS_CHANGED | BATCH_NO_KEY,
        ) => error_code::HUB,
        Some(
            "record_failed" | "section_timeout" | "internal" | "request_withdrawn"
            | "request_unknown" | NOT_EXECUTING | RUN_INTERRUPTED,
        )
        | None => error_code::OTHER,
        Some(reason) if is_of_the_values(reason) => error_code::SOURCE_NOT_GOOD,
        Some(_) => error_code::REJECTED,
    }
}
