//! The engine of the automations (S10b A2-3, server-automation design
//! §4.1, §4.3, §4.4, §4.8, §4.10, §4.11).
//!
//! One task per core. It follows the applied revision, watches the trigger
//! tags in the server's one Hub subscription ([`crate::values::tap`]) and
//! the timers, and starts each run in its own task.
//!
//! - A trigger is taken only while this server may execute
//!   ([`ExecutionLease`]), the Hub is the one the definition was applied
//!   for, and the automation is not stopped. The run's row is stored
//!   before anything is done; without it nothing is.
//! - One run at a time per automation, also across an apply: a trigger
//!   meanwhile is dropped, with a `skipped` row.
//! - A trigger beyond the limit of a minute stops the automation (§4.10).
//!   The stop is kept in the ledger and only a user resumes it. The run in
//!   progress goes on to its end; the others and the terminals' writes are
//!   not touched.
//! - A run fixes the definition, the `hub_id` and the Hub generation when
//!   it starts. Its write goes through the relay
//!   ([`crate::relay::relay_automation_write`]), with the target of that
//!   same definition. Nothing is tried again.
//!
//! - An automation with a handshake goes by its request being on, not by the
//!   edge: one raised while the server was away, or while the one before was
//!   cleaned up, is taken too. What keeps a request from being run twice is
//!   its open execution in the ledger, and `zero_first` (§4.2). Its steps
//!   after the action, and the recovery, are in [`handshake`] (§4.9, A2-4).
//!
//! Not here yet: a run of `showScreen` is recorded as failed
//! (`unsupported_action`) until stage D.

pub(crate) mod handshake;
mod leftover;

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use banto_tagclient::ValueQuality;
use tokio::sync::watch;
use tokio::task::{Id, JoinError, JoinSet};
use tokio::time::Instant;

use self::handshake::{Open, StepEnd, Watching};
use self::leftover::Leftover;
use super::batch::{self, BatchId, BatchPlan, BATCH_ID_ZERO};
use super::batch_db::{
    BATCH_CONTRACT_CHANGED, BATCH_NO_KEY, BATCH_OTHER_VALUES, BATCH_QUEUE_FULL,
    BATCH_TAG_TYPE_CHANGED, BATCH_VALUE_NOT_FIT,
};
use super::definition::{Action, Automation, BatchColumn, Constant, Definition, Source, Trigger};
use super::done_id::BATCH_TAG_MOVED;
use super::ledger::batches::{Kept, OPEN_BATCHES};
use super::ledger::{
    now_ms, NewRun, OpenExecution, RunOutcome, StoppedAutomation, RUN_INTERRUPTED,
};
use super::schedule::{Schedule, Timer};
use super::signal::Signal;
use crate::api::{HubLink, HubLinkState};
use crate::core::Shared;
use crate::error::{ErrorCode, ServerError};
use crate::hub_read::{self, GroupsFailed, HubRead, HubReadRequest};
use crate::relay::{same_hub_id, AutomationWrite, RelayOutcome, WriteValue};
use crate::values::{self, TapNext, TapSource, TapView, ValuesTap};

/// Whether this server is the one that executes the automations (§4.11).
/// Asked before a trigger is taken and before a run's write.
pub trait ExecutionLease: Send + Sync + 'static {
    fn may_execute(&self) -> bool;
}

/// The only server there is (v1.1): it always executes.
pub(crate) struct SoleServer;

impl ExecutionLease for SoleServer {
    fn may_execute(&self) -> bool {
        true
    }
}

/// The reason of a trigger dropped while the run before had not ended.
pub const RUN_OVERLAPPED: &str = "previous_run_not_finished";
/// The reason of a run whose source tag had no good value.
pub const SOURCE_NOT_GOOD: &str = "source_not_good";
/// The reason of a run whose action this server does not carry out yet.
pub const UNSUPPORTED_ACTION: &str = "unsupported_action";
/// The reason of a run given up because another server executes now.
pub const NOT_EXECUTING: &str = "not_executing";

/// The longest wait before the wall clock is read again for the timers, so
/// that a clock that was set, or a computer that slept, is noticed.
const CLOCK_CHECK: Duration = Duration::from_secs(1);

/// The wait before the engine tries again to watch its tags.
const WATCH_RETRY: Duration = Duration::from_secs(5);

/// Runs until the core stops.
pub(crate) async fn run(shared: Arc<Shared>) {
    let mut revision = shared.automation.revision();
    let mut engine = Engine::new(shared);
    revision.borrow_and_update();
    engine.load_open();
    engine.load();
    engine.advance();
    loop {
        match engine.next(&mut revision).await {
            Next::Definition => engine.load(),
            Next::Values(view) => engine.look(&view),
            Next::Gap => engine.gap(),
            Next::Timers => engine.poll_timers(now_ms()),
            Next::Ended(ended) => engine.ended(ended),
            Next::Watch => engine.watch(),
            Next::Wake => engine.reload_failed(),
            Next::Rows => {}
            Next::Stop => return,
        }
        engine.advance();
    }
}

enum Next {
    Definition,
    Values(TapView),
    Gap,
    Timers,
    Ended(Result<(Id, StepEnd), JoinError>),
    Watch,
    /// A user resumed an automation or asked a clean-up again, or the Hub
    /// writer was set.
    Wake,
    /// Something of an open execution, or a bit left on, is due.
    Rows,
    Stop,
}

/// What the engine keeps of one automation of the definition in effect.
#[derive(Debug, Default)]
struct Watched {
    signal: Signal,
    // The state published last when it started: a change up to it came
    // before, and only moves the signal.
    after: u64,
    timer: Option<Timer>,
    // The request now on was refused: not asked again until it was off, or
    // the subscription was lost.
    tried: bool,
    leftover: Leftover,
}

/// What a task of the engine does.
#[derive(Debug)]
enum Task {
    /// The action of a run; with a handshake, for its request.
    Run {
        automation: String,
        run: String,
        request: Option<String>,
    },
    /// The answer to a request, or its clean-up.
    Step { request: String },
    /// The clean-up of a bit left on.
    Leftover { automation: String },
}

struct Engine {
    shared: Arc<Shared>,
    definition: Option<Arc<Definition>>,
    // Of the automations that run, by id.
    watched: HashMap<String, Watched>,
    tap: Option<ValuesTap>,
    // When to ask for the tags again, after it was refused.
    watch_again: Option<Instant>,
    // The stretch of the subscription the signals are of.
    source: Option<TapSource>,
    tasks: JoinSet<StepEnd>,
    running: HashMap<Id, Task>,
    // The open executions (§4.9), by request tag.
    open: HashMap<String, Open>,
    // The number of the state looked at last, told once the open executions
    // know of it.
    read: watch::Sender<u64>,
}

impl Engine {
    fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            definition: None,
            watched: HashMap::new(),
            tap: None,
            watch_again: None,
            source: None,
            tasks: JoinSet::new(),
            running: HashMap::new(),
            open: HashMap::new(),
            read: watch::Sender::new(0),
        }
    }

    /// Waits for the next thing to do. Every wait is cancel-safe.
    async fn next(&mut self, revision: &mut watch::Receiver<u64>) -> Next {
        let due = self.watched.values().filter_map(|w| w.timer?.due()).min();
        let timers = async {
            match due {
                Some(due) => {
                    let wait = Duration::from_millis(due.saturating_sub(now_ms()));
                    tokio::time::sleep(wait.min(CLOCK_CHECK)).await;
                }
                None => std::future::pending().await,
            }
        };
        let rows_due = self.rows_due().into_iter().chain(self.leftovers_due());
        let rows_due = rows_due.min();
        let rows = async {
            match rows_due {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        let wake = &self.shared.automation.wake;
        let watch_again = self.watch_again;
        let again = async {
            match watch_again {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        let tap = &mut self.tap;
        let values = async {
            match tap {
                Some(tap) => tap.next().await,
                None => std::future::pending().await,
            }
        };
        // In this order: a definition applied before a value is in effect
        // for it, and a run that ended makes room before the next trigger.
        tokio::select! {
            biased;
            changed = revision.changed() => {
                if changed.is_ok() { Next::Definition } else { Next::Stop }
            }
            Some(ended) = self.tasks.join_next_with_id() => Next::Ended(ended),
            next = values => match next {
                TapNext::State(view) => Next::Values(view),
                TapNext::Gap => Next::Gap,
                TapNext::Ended => Next::Stop,
            },
            () = wake.notified() => Next::Wake,
            () = timers => Next::Timers,
            () = rows => Next::Rows,
            () = again => Next::Watch,
        }
    }

    /// Takes the definition in effect and watches its tags.
    fn load(&mut self) {
        self.take_definition();
        self.watch();
    }

    /// Takes the definition in effect. An automation that ran before with
    /// the same trigger goes on with what it saw; any other starts anew.
    fn take_definition(&mut self) {
        let applied = self.shared.automation.lock().current();
        let definition = match applied.and_then(|a| a.map(Definition::of).transpose()) {
            Ok(definition) => definition.map(Arc::new),
            Err(error) => {
                eprintln!("scada-server: the automations are not run: {error}");
                None
            }
        };
        let now = now_ms();
        let after = values::published(&self.shared);
        for before in self.watched.values_mut() {
            before.leftover.forget();
        }
        let mut watched = HashMap::new();
        for automation in definition.iter().flat_map(|d| &d.automations) {
            if !automation.runs() {
                continue;
            }
            // The Hub's value query separates names with commas: such a bit
            // could not be read back, so its request is not taken.
            let tags = automation.handshake_tags();
            if tags.is_some_and(|tags| tags.all().any(|tag| tag.contains(','))) {
                eprintln!(
                    "scada-server: the automation {} is not run: a tag of its handshake has a comma",
                    automation.id
                );
                continue;
            }
            let same = self
                .definition
                .as_ref()
                .and_then(|before| before.find(&automation.id))
                .is_some_and(|before| {
                    before.trigger == automation.trigger
                        && before.handshake.is_some() == automation.handshake.is_some()
                });
            let kept = self.watched.remove(&automation.id).filter(|_| same);
            watched.insert(
                automation.id.clone(),
                kept.unwrap_or_else(|| Watched {
                    signal: Signal::default(),
                    after,
                    timer: timer_of(&automation.trigger, now),
                    tried: false,
                    leftover: Leftover::default(),
                }),
            );
        }
        self.watched = watched;
        self.definition = definition;
    }

    /// Asks the server's subscription for the trigger tags.
    fn watch(&mut self) {
        self.watch_again = None;
        let mut tags: BTreeSet<String> = self.open.keys().cloned().collect();
        for automation in self.definition.iter().flat_map(|d| &d.automations) {
            if let (true, Some(tag)) = (automation.runs(), automation.trigger.tag()) {
                // The Hub's value query separates names with commas, so such
                // a name cannot be watched; it must not keep the others
                // from being watched.
                if tag.contains(',') {
                    eprintln!("scada-server: the trigger tag {tag:?} cannot be watched");
                } else {
                    tags.insert(tag.to_owned());
                }
            }
        }
        tags.extend(self.leftover_bits().into_iter().flat_map(|(_, bits)| bits));
        if tags.is_empty() {
            self.tap = None;
            self.source = None;
            return;
        }
        let wanted = match &self.tap {
            Some(tap) => tap.want(tags),
            None => values::tap(&self.shared).and_then(|tap| {
                tap.want(tags)?;
                self.tap = Some(tap);
                Ok(())
            }),
        };
        if let Err(error) = wanted {
            eprintln!("scada-server: the automations' trigger tags are not watched: {error}");
            self.watch_again = Some(Instant::now() + WATCH_RETRY);
        }
        // A tag already in the subscription may not change again soon.
        if let Some(view) = self.tap.as_ref().and_then(ValuesTap::last) {
            self.look(&view);
        }
    }

    /// The engine fell too far behind and states were dropped: what comes
    /// next is only compared with, as after a disconnection.
    fn gap(&mut self) {
        eprintln!("scada-server: the automations fell behind the Hub's values; changes were lost");
        self.source = None;
        self.forget();
        self.lose_requests();
    }

    /// Looks at one state: every trigger in it is taken.
    fn look(&mut self, view: &TapView) {
        let before = std::mem::replace(&mut self.source, view.source());
        let Some(now) = self.source else {
            self.forget();
            if before.is_some() {
                self.lose_requests();
            }
            self.read.send_replace(view.seq());
            return;
        };
        let continues = before.is_some_and(|before| before.continues_in(&now));
        if !continues {
            self.forget();
            // Not at the first state: what an earlier server left is told by
            // the request's value (§4.9).
            if before.is_some() {
                self.lose_requests();
            }
        }
        let switched = continues && before.is_some_and(|before| before.switched(&now));
        let triggered = self.triggered(view, switched);
        self.follow_open(view, switched);
        self.read.send_replace(view.seq());
        for (automation, chosen, value) in triggered {
            self.trigger(
                &automation,
                &chosen,
                view.link(),
                Came::Value(value, view.seq()),
            );
        }
        self.requests(view);
        self.see_leftovers(view);
    }

    /// Takes every request that is on and has no open execution, in the
    /// definition's order (§4.9: also one first seen on), and notes the ones
    /// seen off.
    fn requests(&mut self, view: &TapView) {
        let Some(definition) = self.definition.clone() else {
            return;
        };
        let link = view.link();
        if !on_hub(link, &definition.hub_id) {
            return;
        }
        // At the start the host gives the writer after the reader.
        let writes = self.shared.hub_writer().is_some();
        for automation in &definition.automations {
            let Some(request) = automation.request_tag() else {
                continue;
            };
            let Some(watched) = self.watched.get_mut(&automation.id) else {
                continue;
            };
            match watched.signal.is_on() {
                None => {}
                Some(false) => {
                    watched.tried = false;
                    self.shared.automation.seen_off(request, view.seq());
                }
                Some(true) => {
                    // The PLC holds its request, so one that has to wait is
                    // not lost.
                    if watched.tried
                        || !writes
                        || self.open.contains_key(request)
                        || self.acting(&automation.id)
                        || !self.shared.automation.may_execute()
                    {
                        continue;
                    }
                    self.trigger(&automation.id, &automation.trigger, link, Came::Request);
                    if !self.open.contains_key(request) {
                        if let Some(watched) = self.watched.get_mut(&automation.id) {
                            watched.tried = true;
                        }
                    }
                }
            }
        }
    }

    /// Whether the action of a run of the automation has not ended.
    fn acting(&self, id: &str) -> bool {
        let mut tasks = self.running.values();
        tasks.any(|task| matches!(task, Task::Run { automation, .. } if automation == id))
    }

    /// The automations the values now trigger, in the definition's order.
    fn triggered(&mut self, view: &TapView, switched: bool) -> Vec<(String, Trigger, f64)> {
        let mut out = Vec::new();
        for automation in self.definition.iter().flat_map(|d| &d.automations) {
            let (Some(watched), Some(tag)) = (
                self.watched.get_mut(&automation.id),
                automation.trigger.tag(),
            ) else {
                continue;
            };
            let entry = view.entry(tag);
            let value = watched.signal.see(&automation.trigger, entry, switched);
            if automation.handshake.is_some() {
                // By the request being on (`requests`).
                continue;
            }
            if let Some(value) = value.filter(|_| view.seq() > watched.after) {
                out.push((automation.id.clone(), automation.trigger.clone(), value));
            }
        }
        out
    }

    fn forget(&mut self) {
        for watched in self.watched.values_mut() {
            watched.signal.forget();
            watched.tried = false;
            watched.leftover.forget();
        }
        for open in self.open.values_mut() {
            open.forget();
        }
    }

    fn poll_timers(&mut self, now: u64) {
        let mut due = Vec::new();
        for automation in self.definition.iter().flat_map(|d| &d.automations) {
            let timer = self
                .watched
                .get_mut(&automation.id)
                .and_then(|watched| watched.timer.as_mut());
            if let Some(at) = timer.and_then(|timer| timer.poll(now, &chrono::Local)) {
                due.push((automation.id.clone(), automation.trigger.clone(), at));
            }
        }
        for (automation, chosen, at) in due {
            let link = self.shared.hub_side().link();
            self.trigger(&automation, &chosen, &link, Came::Timer(at));
        }
    }

    /// Takes one trigger: starts the run, or drops or refuses it.
    ///
    /// `chosen` is the trigger that fired: the definition may have been
    /// replaced since, also while another of the same state was taken. A
    /// definition applied since is taken first: the trigger then counts
    /// for the new one, if that still has the automation with the same
    /// trigger, and never for the one replaced.
    fn trigger(&mut self, id: &str, chosen: &Trigger, link: &HubLink, came: Came) {
        while self.trigger_of(id) == Some(chosen) {
            if !self.take_trigger(id, link, came) {
                return;
            }
            // Its tags are watched at the notice of the apply.
            self.take_definition();
        }
    }

    /// The trigger of an automation that runs.
    fn trigger_of(&self, id: &str) -> Option<&Trigger> {
        let automation = self.definition.as_ref()?.find(id)?;
        automation.runs().then_some(&automation.trigger)
    }

    /// Takes the trigger under the definition held; `true` if that is not
    /// the one in effect any more, and nothing was done.
    fn take_trigger(&mut self, id: &str, link: &HubLink, came: Came) -> bool {
        let Some(definition) = self.definition.clone() else {
            return false;
        };
        let Some(automation) = definition.find(id) else {
            return false;
        };
        // The definition applied since has, or has not, a handshake: its
        // request is looked at by itself.
        if matches!(came, Came::Request) != automation.handshake.is_some() {
            return false;
        }
        if !self.shared.automation.may_execute() {
            return false;
        }
        // Another Hub may have tags of the same names: nothing runs until
        // the definition is applied for it.
        if link
            .hub_id
            .as_deref()
            .is_some_and(|hub| !same_hub_id(hub, &definition.hub_id))
        {
            return false;
        }
        let trigger = Accepting {
            run_id: uuid::Uuid::now_v7().to_string(),
            came,
            at: match came {
                Came::Value(..) | Came::Request => now_ms(),
                Came::Timer(at) => at,
            },
            busy: self.acting(id),
        };
        let row = match trigger.accept(&self.shared, &definition, automation, link) {
            Ok(Accepted::Run(row)) => row,
            Ok(Accepted::No) => return false,
            Ok(Accepted::Superseded) => return true,
            Err(error) => {
                eprintln!("scada-server: a trigger of the automation {id} was not taken: {error}");
                return false;
            }
        };
        let request = row.map(|row| {
            let signal = self.watched.get(id).map(|w| w.signal).unwrap_or_default();
            let request = row.tags.request.clone();
            let open = Open::taken(*row, Arc::clone(&definition), signal);
            let watching = open.watching(&self.shared, self.read.subscribe());
            self.open.insert(request.clone(), open);
            (request, watching)
        });
        let (request, watching) = request.unzip();
        let run = Run {
            shared: Arc::clone(&self.shared),
            definition: Arc::clone(&definition),
            automation: id.to_owned(),
            id: trigger.run_id.clone(),
            triggered_at_ms: trigger.at,
            link: link.clone(),
            request: request.clone(),
            watching,
        };
        let task = self.tasks.spawn(run.execute());
        self.running.insert(
            task.id(),
            Task::Run {
                automation: id.to_owned(),
                run: trigger.run_id,
                request,
            },
        );
        false
    }

    fn ended(&mut self, ended: Result<(Id, StepEnd), JoinError>) {
        let (task, end) = match ended {
            Ok((task, end)) => (task, Some(end)),
            // The task stopped in the middle: what it wrote is not known.
            Err(error) => (error.id(), None),
        };
        match self.running.remove(&task) {
            Some(
                Task::Run {
                    request: Some(request),
                    ..
                }
                | Task::Step { request },
            ) => self.step_ended(&request, end),
            Some(Task::Run { run, .. }) if end.is_none() => {
                let reason = Some(RUN_INTERRUPTED);
                finish(&self.shared, &run, None, RunOutcome::Uncertain, 0, reason);
            }
            Some(Task::Leftover { automation }) => {
                if let Some(watched) = self.watched.get_mut(&automation) {
                    watched.leftover.ended();
                }
            }
            Some(Task::Run { .. }) | None => {}
        }
    }
}

fn timer_of(trigger: &Trigger, now: u64) -> Option<Timer> {
    let Trigger::Timer { period_ms, at } = trigger else {
        return None;
    };
    Schedule::of(*period_ms, at.as_deref()).map(|s| Timer::start(s, now, &chrono::Local))
}

/// What fired a trigger.
#[derive(Debug, Clone, Copy)]
enum Came {
    /// The tag's value, in the state of this number.
    Value(f64, u64),
    /// The timer's scheduled time.
    Timer(u64),
    /// A handshake's request is on.
    Request,
}

/// Whether the link is to the Hub `hub_id`. Another Hub may have tags of the
/// same names.
pub(super) fn on_hub(link: &HubLink, hub_id: &str) -> bool {
    link.state == HubLinkState::Connected
        && link
            .hub_id
            .as_deref()
            .is_some_and(|now| same_hub_id(now, hub_id))
}

/// One trigger about to be taken.
struct Accepting {
    run_id: String,
    came: Came,
    // A timer's is its scheduled time, so that a timer at its limit is
    // counted by its schedule and not by how late it woke.
    at: u64,
    // The run before has not ended.
    busy: bool,
}

enum Accepted {
    /// The run's `running` row is stored, with a handshake its open
    /// execution too.
    Run(Option<Box<OpenExecution>>),
    /// A stopped automation, one resumed since, one stopped now at its limit, a scheduled time
    /// that fired already, or a trigger dropped (`skipped`) because the run
    /// before had not ended.
    No,
    /// Another definition is in effect; nothing was stored.
    Superseded,
}

impl Accepting {
    /// Takes it into the ledger, under one lock with the check that the
    /// definition is still the one in effect.
    fn accept(
        &self,
        shared: &Shared,
        definition: &Definition,
        automation: &Automation,
        link: &HubLink,
    ) -> Result<Accepted, ServerError> {
        let mut ledger = shared.automation.lock();
        if ledger.revision()? != definition.revision {
            return Ok(Accepted::Superseded);
        }
        let request = automation.request_tag();
        if ledger.stopped_of(&automation.id, request)?.is_some() {
            return Ok(Accepted::No);
        }
        // Not seen off since the automation was applied, enabled or resumed.
        if request.is_some_and(|request| shared.automation.is_zero_first(request)) {
            return Ok(Accepted::No);
        }
        // It came while stopped, and is only read now.
        if let Some(resumed) = shared.automation.resumed(&automation.id) {
            let before = match self.came {
                Came::Value(_, seq) => seq <= resumed.seq,
                Came::Timer(at) => at <= resumed.at_ms,
                Came::Request => false,
            };
            if before {
                return Ok(Accepted::No);
            }
        }
        let timer = matches!(self.came, Came::Timer(_));
        if timer && !ledger.record_timer_fire(&automation.id, self.at)? {
            return Ok(Accepted::No);
        }
        let starts = ledger.starts_within(&automation.id, self.at)?;
        if starts >= automation.per_minute() {
            ledger.stop(&StoppedAutomation {
                stop_id: uuid::Uuid::now_v7().to_string(),
                automation_id: automation.id.clone(),
                automation_name: automation.name.clone(),
                request_tag: request.map(str::to_owned),
                stopped_at_ms: now_ms(),
                starts,
                stopped_by: None,
            })?;
            eprintln!(
                "scada-server: the automation {} was stopped: {starts} starts within a minute",
                automation.id
            );
            return Ok(Accepted::No);
        }
        let run = NewRun {
            id: &self.run_id,
            automation_id: &automation.id,
            automation_name: &automation.name,
            revision: definition.revision,
            trigger_value: match self.came {
                Came::Value(value, _) => Some(value),
                Came::Timer(_) => None,
                Came::Request => Some(1.0),
            },
            triggered_at_ms: self.at,
            correlation_id: &self.run_id,
        };
        if self.busy {
            ledger.insert_run(&run, RunOutcome::Skipped, Some(RUN_OVERLAPPED))?;
            return Ok(Accepted::No);
        }
        if let Some(tags) = automation.handshake_tags() {
            let hub_id = link.hub_id.as_deref().unwrap_or(&definition.hub_id);
            let row = ledger.begin_execution(&run, hub_id, &tags)?;
            return Ok(Accepted::Run(Some(Box::new(row))));
        }
        ledger.insert_run(&run, RunOutcome::Running, None)?;
        Ok(Accepted::Run(None))
    }
}

/// A run whose end cannot be stored stays `running`, and is `uncertain` at
/// the next start; one with a handshake as soon as the engine sees it.
fn finish(
    shared: &Shared,
    run: &str,
    request: Option<&str>,
    outcome: RunOutcome,
    writes: u32,
    reason: Option<&str>,
) {
    let mut ledger = shared.automation.lock();
    let stored = match request {
        Some(request) => ledger.finish_execution(request, run, outcome, writes, reason),
        None => ledger.finish_run(run, outcome, writes, reason),
    };
    if let Err(error) = stored {
        eprintln!("scada-server: the end of the automation run {run} was not recorded: {error}");
    }
}

/// One run: what it started with, kept to its end.
struct Run {
    shared: Arc<Shared>,
    definition: Arc<Definition>,
    automation: String,
    id: String,
    triggered_at_ms: u64,
    link: HubLink,
    request: Option<String>,
    // Of its request.
    watching: Option<Watching>,
}

/// How a run ended: the outcome, the writes sent and the reason.
type Ending = (RunOutcome, u32, Option<String>);

impl Run {
    async fn execute(self) -> StepEnd {
        let (outcome, writes, reason) = match self.act().await {
            Ok(Some(ending)) => ending,
            // Stored with what it did.
            Ok(None) => return StepEnd::Stored,
            // Refused before any send.
            Err(reason) => (RunOutcome::Failed, 0, Some(reason)),
        };
        finish(
            &self.shared,
            &self.id,
            self.request.as_deref(),
            outcome,
            writes,
            reason.as_deref(),
        );
        StepEnd::Stored
    }

    async fn act(&self) -> Result<Option<Ending>, String> {
        let automation = self
            .definition
            .find(&self.automation)
            .ok_or_else(|| ErrorCode::Internal.as_str().to_owned())?;
        match &automation.action {
            Action::Write { target, value } => {
                self.write(automation, target, value).await.map(Some)
            }
            Action::BatchRecord {
                command,
                batch_id,
                values,
            } => {
                let kept = self.record_batch(command, batch_id, values).await;
                kept.map(|()| None)
            }
            Action::ShowScreen {} => Err(UNSUPPORTED_ACTION.into()),
        }
    }

    async fn write(
        &self,
        automation: &Automation,
        target: &str,
        value: &Source,
    ) -> Result<Ending, String> {
        let hub_id = match (&self.link.state, &self.link.hub_id) {
            (HubLinkState::Connected, Some(hub_id)) => hub_id.clone(),
            _ => return Err(ErrorCode::HubUnavailable.as_str().into()),
        };
        let value = match value {
            Source::Constant(Constant::Bool(v)) => WriteValue::Bool(*v),
            Source::Constant(Constant::Num(v)) => WriteValue::Num(*v),
            Source::Tag(tag) => self.read(tag, &hub_id).await?,
        };
        if !self.shared.automation.may_execute() {
            return Err(NOT_EXECUTING.into());
        }
        let write = AutomationWrite {
            automation_id: automation.id.clone(),
            automation_name: automation.name.clone(),
            project_id: self.definition.project_id.clone(),
            project_digest: self.definition.project_digest.clone(),
            target: target.to_owned(),
            value,
            correlation_id: format!("{}:1", self.id),
            hub_id,
            hub_generation: self.link.generation,
        };
        match crate::relay::relay_automation_write(Arc::clone(&self.shared), write, None).await {
            Ok(result) => Ok(match result.outcome {
                RelayOutcome::Accepted => (RunOutcome::Succeeded, 1, None),
                RelayOutcome::Rejected => (RunOutcome::Failed, 1, result.reason),
                _ => (RunOutcome::Uncertain, 1, result.reason),
            }),
            // The relay's section stopped: it may have sent.
            Err(error) if error.code == ErrorCode::WriteUncertain => {
                Ok((RunOutcome::Uncertain, 1, Some(error.code.as_str().into())))
            }
            Err(error) => Err(error.code.as_str().into()),
        }
    }

    /// Reads a batch's tags in groups and keeps the record to be sent (§4.5),
    /// which ends the run too. Nothing is kept unless every group was read of
    /// one batch, with one setting of the Hub, and the request is still on.
    fn tells_done_id(&self) -> bool {
        let tags = self.definition.find(&self.automation);
        let tags = tags.and_then(|a| a.handshake_tags());
        tags.is_some_and(|tags| tags.done_id.is_some())
    }

    async fn record_batch(
        &self,
        command: &str,
        batch_id: &str,
        columns: &[BatchColumn],
    ) -> Result<(), String> {
        let internal = || ErrorCode::Internal.as_str().to_owned();
        let side = &self.shared.automation;
        let recorder = side.recorder().ok_or(BATCH_NO_KEY)?;
        let target = self.definition.batch_targets.get(&self.automation);
        let target = target.ok_or(UNSUPPORTED_ACTION)?;
        if !same_hub_id(recorder.hub_id(), &self.definition.hub_id) {
            return Err(ErrorCode::HubMismatch.as_str().into());
        }
        // Until the user has checked the new version and applied again.
        let changed = side.lock().contract_changed(
            &self.definition.hub_id,
            command,
            &target.contract_version,
        );
        if changed.map_err(|error| error.code.as_str().to_owned())? {
            return Err(BATCH_CONTRACT_CHANGED.into());
        }
        let asked = self.request.as_deref().ok_or_else(internal)?;
        let watching = self.watching.as_ref().ok_or_else(internal)?;
        let plan = BatchPlan::new(asked, batch_id, columns);
        let goes_on = |read: &[_]| !BatchPlan::is_off(read);
        let read = hub_read::read_groups(&self.shared, plan.groups(), goes_on)
            .await
            .map_err(|failed| {
                if matches!(failed, GroupsFailed::Stopped) {
                    watching.read_off();
                }
                batch::read_reason(failed)
            })?;
        let same_hub = |hub_id: Option<&str>, generation: u64| {
            generation == self.link.generation
                && hub_id.is_some_and(|now| same_hub_id(now, &self.definition.hub_id))
        };
        if !same_hub(Some(&read.hub_id), read.generation) {
            return Err(ErrorCode::HubChanged.as_str().into());
        }
        if !target.has_types(batch_id, columns, &read.types) {
            return Err(BATCH_TAG_TYPE_CHANGED.into());
        }
        if !self.definition.done_id_stays(&self.automation, &read.tags) {
            return Err(BATCH_TAG_MOVED.into());
        }
        let (batch_id, values) = plan.take(&read.values)?;
        let done_id = match batch_id {
            BatchId::Int(0) if self.tells_done_id() => return Err(BATCH_ID_ZERO.into()),
            BatchId::Int(id) => Some(id),
            BatchId::Text(_) => None,
        };
        let request = target.request(&self.id, &batch_id, self.triggered_at_ms, &values);
        let request = request.map_err(|column| {
            eprintln!(
                "scada-server: the batch of the run {} does not fit {command}: {}",
                self.id,
                column.unwrap_or("its identity")
            );
            BATCH_VALUE_NOT_FIT
        })?;
        let entry = target.entry(command, &batch_id, &request);
        if let Some(code) = watching.given_up().await {
            return Err(code.as_str().into());
        }
        let link = self.shared.hub_side().link();
        if link.state != HubLinkState::Connected
            || !same_hub(link.hub_id.as_deref(), link.generation)
        {
            return Err(ErrorCode::HubChanged.as_str().into());
        }
        if !side.may_execute() {
            return Err(NOT_EXECUTING.into());
        }
        let kept = side.lock().keep_batch(
            asked,
            &self.definition.hub_id,
            &entry,
            done_id,
            OPEN_BATCHES,
        );
        match kept {
            Ok(Kept::Stored) => {
                side.batches.notify_one();
                Ok(())
            }
            Ok(Kept::OtherValues) => Err(BATCH_OTHER_VALUES.into()),
            Ok(Kept::Full) => Err(BATCH_QUEUE_FULL.into()),
            Err(error) => {
                eprintln!(
                    "scada-server: the batch record of the run {} was not kept: {error}",
                    self.id
                );
                Err(error.code.as_str().into())
            }
        }
    }

    /// The source tag's value, read now from the Hub the run started with.
    async fn read(&self, tag: &str, hub_id: &str) -> Result<WriteValue, String> {
        let request = HubReadRequest {
            tags: vec![tag.to_owned()],
        };
        let read = self
            .shared
            .hub_read(&request)
            .await
            .map_err(|error| error.code.as_str().to_owned())?;
        if !same_hub_id(&read.hub_id, hub_id) || read.hub_generation != self.link.generation {
            return Err(ErrorCode::HubMismatch.as_str().into());
        }
        source_value(&read, tag).ok_or_else(|| SOURCE_NOT_GOOD.to_owned())
    }
}

/// The value to write from a read of `tag`: a bit as a boolean. `None`
/// unless it is in the catalog with a good value.
fn source_value(read: &HubRead, tag: &str) -> Option<WriteValue> {
    let row = read.catalog.tags.iter().find(|r| r.external_name == tag)?;
    let entry = read.values.values.iter().find(|e| e.tag == tag)?;
    let value = entry.v.filter(|_| entry.q == ValueQuality::Good)?;
    Some(if row.data_type == "bit" {
        WriteValue::Bool(value != 0.0)
    } else {
        WriteValue::Num(value)
    })
}
