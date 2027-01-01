//! A `done` or `ng` left on with no request it could be of (S10b E2b,
//! batch-done-id design §3): a write that reached the PLC after its clean-up.
//! The PLC waits for both to be off before it asks again, so the server clears
//! them.
//!
//! Only of a batch record with `doneId`: its PLC takes a batch for done only
//! by the number, and a 0 that comes late only makes it ask again. `doneId`
//! itself is never written here.
//!
//! - Not before the bit was seen on with a good value, and the request off
//!   without an open execution, for [`LEFT_ON`] without a break.
//! - Not where the Hub has the tags elsewhere than when applied.
//! - One that stays on is cleared again, after longer and longer waits.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use banto_tagclient::ValueQuality;
use tokio::sync::watch;
use tokio::time::Instant;
use uuid::Uuid;

use super::handshake::{caught_up, relay, tags_moved, StepEnd, ToWrite, Unwritten};
use super::{on_hub, Engine, Task};
use crate::api::HubLink;
use crate::automation::definition::Definition;
use crate::automation::ledger::now_ms;
use crate::core::Shared;
use crate::error::ErrorCode;
use crate::relay::{AutomationWrite, GivenUp, WriteValue};
use crate::values::TapView;

/// How long a bit is left on first, then after each 0 that did not help.
const LEFT_ON: [Duration; 4] = [
    Duration::from_secs(10),
    Duration::from_secs(30),
    Duration::from_secs(60),
    Duration::from_secs(300),
];

/// What the engine saw of the bits of one automation.
#[derive(Debug, Default)]
pub(super) struct Leftover {
    // Those on, each by itself: the other may come and go.
    on: BTreeMap<String, On>,
    busy: bool,
}

#[derive(Debug)]
struct On {
    // Seen on since then, or its 0 was sent last.
    since: Instant,
    tries: usize,
    // For the 0 that waits in the relay: not true again once it was not left
    // on any more, as what is on then is another.
    stays: Arc<AtomicBool>,
}

impl Drop for On {
    fn drop(&mut self) {
        self.stays.store(false, Ordering::SeqCst);
    }
}

impl On {
    fn due(&self) -> Instant {
        self.since + LEFT_ON[self.tries.min(LEFT_ON.len() - 1)]
    }
}

impl Leftover {
    /// What comes is only compared with from here on.
    pub(super) fn forget(&mut self) {
        self.on.clear();
    }

    /// Its 0 was sent, or given up.
    pub(super) fn ended(&mut self) {
        self.busy = false;
    }

    fn due(&self) -> Option<Instant> {
        let due = self.on.values().map(On::due).min();
        due.filter(|_| !self.busy)
    }
}

impl Engine {
    /// The bits a server clears though no result of its own is on, by
    /// automation.
    pub(super) fn leftover_bits(&self) -> Vec<(String, Vec<String>)> {
        let automations = self.definition.iter().flat_map(|d| &d.automations);
        automations
            .filter(|automation| self.watched.contains_key(&automation.id))
            .filter_map(|automation| {
                let tags = automation.handshake_tags()?;
                tags.done_id.as_ref()?;
                let bits = [Some(tags.done), tags.ng].into_iter().flatten();
                Some((automation.id.clone(), bits.collect()))
            })
            .collect()
    }

    /// Looks for them in one state.
    pub(super) fn see_leftovers(&mut self, view: &TapView) {
        let Some(definition) = self.definition.clone() else {
            return;
        };
        let here = view.source().is_some() && on_hub(view.link(), &definition.hub_id);
        for (id, mut bits) in self.leftover_bits() {
            let request = definition.find(&id).and_then(|a| a.request_tag());
            let free = request.is_some_and(|request| !self.open.contains_key(request));
            let free = here && free && !self.acting(&id);
            let Some(watched) = self.watched.get_mut(&id) else {
                continue;
            };
            let quiet = free && watched.signal.is_on() == Some(false);
            bits.retain(|bit| {
                let entry = view.entry(bit).filter(|e| e.q == ValueQuality::Good);
                entry.and_then(|e| e.v).is_some_and(|v| v != 0.0)
            });
            let left = &mut watched.leftover;
            left.on.retain(|bit, _| quiet && bits.contains(bit));
            for bit in bits.into_iter().filter(|_| quiet) {
                left.on.entry(bit).or_insert_with(|| On {
                    since: Instant::now(),
                    tries: 0,
                    stays: Arc::new(AtomicBool::new(true)),
                });
            }
        }
    }

    /// When the next of them is to be cleared.
    pub(super) fn leftovers_due(&self) -> Option<Instant> {
        let watched = self.watched.values();
        watched.filter_map(|w| w.leftover.due()).min()
    }

    /// Clears the ones that are due, each in its own task.
    pub(super) fn clear_leftovers(&mut self, link: &HubLink, live: bool) {
        let Some(definition) = self.definition.clone() else {
            return;
        };
        let now = Instant::now();
        let may = live && self.shared.automation.may_execute();
        for (id, watched) in &mut self.watched {
            let left = &mut watched.leftover;
            if left.due().is_none_or(|due| now < due) {
                continue;
            }
            let mut bits = Vec::new();
            for (bit, on) in left.on.iter_mut().filter(|(_, on)| on.due() <= now) {
                on.since = now;
                on.tries += usize::from(may);
                bits.push((bit.clone(), Arc::clone(&on.stays)));
            }
            if !may {
                continue;
            }
            left.busy = true;
            let task = clear(
                Arc::clone(&self.shared),
                Arc::clone(&definition),
                id.clone(),
                bits,
                link.clone(),
                self.read.subscribe(),
            );
            let task = self.tasks.spawn(task);
            let automation = id.clone();
            self.running
                .insert(task.id(), Task::Leftover { automation });
        }
    }
}

async fn clear(
    shared: Arc<Shared>,
    definition: Arc<Definition>,
    id: String,
    bits: Vec<(String, Arc<AtomicBool>)>,
    link: HubLink,
    read: watch::Receiver<u64>,
) -> StepEnd {
    let Some(automation) = definition.find(&id) else {
        return StepEnd::Stored;
    };
    for (target, stays) in bits {
        let asked = Asked {
            shared: Arc::clone(&shared),
            definition: Arc::clone(&definition),
            id: id.clone(),
            bit: target.clone(),
            generation: link.generation,
            stays,
            read: read.clone(),
        };
        // First without the gate of the relay, which others wait for.
        if asked.given_up().await.is_some() {
            continue;
        }
        let asked = Arc::new(asked);
        let given_up: GivenUp = Arc::new(move || {
            let asked = Arc::clone(&asked);
            Box::pin(async move { asked.given_up().await })
        });
        let write = AutomationWrite {
            automation_id: id.clone(),
            automation_name: automation.name.clone(),
            project_id: definition.project_id.clone(),
            project_digest: definition.project_digest.clone(),
            correlation_id: format!("{}:left-{}", Uuid::now_v7(), now_ms()),
            value: WriteValue::Bool(false),
            hub_id: definition.hub_id.clone(),
            hub_generation: link.generation,
            target: target.clone(),
        };
        if let Err(
            Unwritten::Unsent(reason) | Unwritten::Rejected(reason) | Unwritten::Unknown(reason),
        ) = relay(&shared, write, Some(given_up)).await
        {
            eprintln!("scada-server: {target} of {id}, left on, was not cleared: {reason}");
        }
    }
    StepEnd::Stored
}

/// What is asked again right before a 0 is sent.
struct Asked {
    shared: Arc<Shared>,
    definition: Arc<Definition>,
    id: String,
    bit: String,
    generation: u64,
    stays: Arc<AtomicBool>,
    read: watch::Receiver<u64>,
}

impl Asked {
    /// Why it is not sent: the bit was not left on all the time since, as far
    /// as the server was told, or the Hub has it elsewhere.
    async fn given_up(&self) -> Option<ErrorCode> {
        let (bit, id) = (self.bit.as_str(), self.id.as_str());
        let bits = ToWrite::Bits(&[bit]);
        let moved = tags_moved(&self.shared, &self.definition, id, self.generation, bits).await;
        if let Some(reason) = moved {
            eprintln!("scada-server: {bit} of {id} stays on: {reason}");
            return Some(ErrorCode::HubChanged);
        }
        let read = caught_up(&self.shared, &mut self.read.clone()).await;
        (!read || !self.stays.load(Ordering::SeqCst)).then_some(ErrorCode::RequestUnknown)
    }
}
