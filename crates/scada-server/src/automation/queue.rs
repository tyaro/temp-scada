//! Sends the batches kept in the ledger to the Hub's DB Commands (S10b B4-4,
//! batch-record-queue design §3.2): one at a time and apart from the PLC's
//! requests, which were answered when their batch was kept.
//!
//! What may have been recorded is not sent again by itself: today's Hub does
//! not allow that, nor does it tell whether a duplicate has the same values
//! (banto-industrial#1711). Both are held for a user.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::time::Instant;

use super::batch_db::{self, BatchRecorder, BATCH_NO_KEY, BATCH_REQUEST_INVALID};
use super::engine::{on_hub, NOT_EXECUTING};
use super::ledger::batches::{Answered, ToSend};
use crate::core::Shared;
use crate::error::ErrorCode;

/// The wait after the first failure; it doubles with each one.
const FIRST_WAIT: Duration = Duration::from_secs(5);
const LONGEST_WAIT: Duration = Duration::from_secs(60);
/// How soon it is looked again whether the Hub is there, or the time has come.
const LOOK_AGAIN: Duration = Duration::from_secs(1);
/// The wait after a change of the ledger that could not be stored.
const STORE_RETRY: Duration = Duration::from_secs(5);

enum Next {
    /// Look at once.
    Now,
    After(Duration),
    /// When something is kept, applied or registered.
    Told,
}

/// When the batches that failed are tried again, by run. Not by the wall
/// clock, which may be set; a server that starts tries at once. With the
/// changes of the batch until then: a user's decision since ends the wait.
type Waits = HashMap<String, (Instant, u32)>;

/// Runs until the core stops.
pub(crate) async fn run(shared: Arc<Shared>) {
    let told = &shared.automation.batches;
    let mut waits = Waits::new();
    let mut last_error = String::new();
    loop {
        match step(&shared, &mut waits, &mut last_error).await {
            Next::Now => {}
            Next::After(wait) => {
                let _ = tokio::time::timeout(wait, told.notified()).await;
            }
            Next::Told => told.notified().await,
        }
    }
}

/// Sends the next batch, if there is one to send now.
async fn step(shared: &Shared, waits: &mut Waits, told: &mut String) -> Next {
    let side = &shared.automation;
    let Some(recorder) = side.recorder() else {
        return Next::Told;
    };
    let profile = &shared.profile;
    match side.may_send(profile.dir(), profile.service_id()) {
        Ok(true) => told.clear(),
        Ok(false) => return Next::Told,
        Err(error) => {
            // Told once: it is tried again until it succeeds.
            if *told != error.message {
                eprintln!("scada-server: no batch is sent yet: {error}");
                told.clone_from(&error.message);
            }
            return Next::After(STORE_RETRY);
        }
    }
    let runs = side.lock().batches_to_send(recorder.hub_id());
    if let Ok(runs) = &runs {
        waits.retain(|run, (_, changes)| runs.iter().any(|(r, c)| r == run && c == changes));
    }
    let due = |(run, _): &&(String, _)| {
        let wait = waits.get(run);
        wait.is_none_or(|(at, _)| *at <= Instant::now())
    };
    let next = match runs {
        Ok(runs) if runs.is_empty() => return Next::Told,
        Ok(runs) => match runs.iter().find(due) {
            Some((run, _)) => side.lock().to_send(run),
            None => return Next::After(LOOK_AGAIN),
        },
        Err(error) => Err(error),
    };
    let next = match next {
        Ok(next) => next,
        Err(error) => {
            eprintln!("scada-server: the kept batches cannot be read: {error}");
            return Next::After(STORE_RETRY);
        }
    };
    if refusal(shared, &recorder).is_some() {
        return Next::After(LOOK_AGAIN);
    }
    send(shared, &recorder, &next, waits).await
}

/// Why nothing is sent now, for the screens.
pub(super) fn not_sent(shared: &Shared) -> Option<&'static str> {
    let Some(recorder) = shared.automation.recorder() else {
        return Some(BATCH_NO_KEY);
    };
    refusal(shared, &recorder)
}

/// Why nothing is to be sent now.
fn refusal(shared: &Shared, recorder: &Arc<dyn BatchRecorder>) -> Option<&'static str> {
    let side = &shared.automation;
    if !on_hub(&shared.hub_side().link(), recorder.hub_id()) {
        Some(ErrorCode::HubUnavailable.as_str())
    } else if !side.may_execute() {
        Some(NOT_EXECUTING)
    } else if !side.records_with(recorder) {
        Some(BATCH_NO_KEY)
    } else {
        None
    }
}

async fn send(
    shared: &Shared,
    recorder: &Arc<dyn BatchRecorder>,
    next: &ToSend,
    waits: &mut Waits,
) -> Next {
    let side = &shared.automation;
    let run = &next.batch.run_id;
    let correlation = uuid::Uuid::now_v7().to_string();
    let (revision, noted) = {
        let ledger = side.lock();
        let revision = ledger.revision().ok();
        (revision, ledger.note_batch_sent(&next.batch, &correlation))
    };
    if let Err(error) = noted {
        eprintln!("scada-server: the batch of the run {run} was not sent: {error}");
        return Next::After(STORE_RETRY);
    }
    let request = next
        .target
        .as_ref()
        .and_then(|target| target.kept_request(&correlation, next.triggered_at_ms, &next.batch));
    let answered = match request {
        Some(request) => {
            // Asked just before the first byte: the recorder may have waited
            // for its connection.
            let refused = Mutex::new(None);
            let may_send = || -> batch_db::BatchFuture<'_, bool> {
                Box::pin(async {
                    let refusal = refusal(shared, recorder);
                    *refused.lock().unwrap_or_else(|e| e.into_inner()) = refusal;
                    refusal.is_none()
                })
            };
            let command = &next.batch.command;
            let answer = recorder.record(command, &request, Box::new(may_send)).await;
            let refused = refused.lock().unwrap_or_else(|e| e.into_inner()).take();
            match (batch_db::answered(answer), refused) {
                (Answered::Again(_), Some(refused)) => Answered::Again(refused.into()),
                (answered, _) => answered,
            }
        }
        None => Answered::Held {
            reason: BATCH_REQUEST_INVALID.into(),
            unknown: false,
        },
    };
    tell(next, &answered);
    waits.remove(run);
    // The answer is not asked for again, so it is kept here until it is stored.
    loop {
        let settled = {
            let mut ledger = side.lock();
            // Another key, or a definition applied, since it was sent put right
            // what was refused, and cleared the stops: it is asked again. Both
            // clear them with the ledger locked, so one that comes now clears
            // this one too.
            let stale = || !side.records_with(recorder) || ledger.revision().ok() != revision;
            match &answered {
                Answered::Stopped(reason) if stale() => {
                    let again = Answered::Again(reason.clone());
                    ledger.settle_batch(&next.batch, &again)
                }
                answered => ledger.settle_batch(&next.batch, answered),
            }
            .map(|()| ledger.batch(run))
        };
        let error = match settled {
            Ok(batch) => {
                if let (Answered::Again(_), Ok(Some(batch))) = (&answered, batch) {
                    let until = Instant::now() + wait(next.batch.tries);
                    waits.insert(run.clone(), (until, batch.changes));
                }
                return Next::Now;
            }
            Err(error) => error,
        };
        eprintln!("scada-server: the answer to the batch of the run {run} was not stored: {error}");
        tokio::time::sleep(STORE_RETRY).await;
    }
}

/// The wait after a failure, by the tries before it.
fn wait(tries: u32) -> Duration {
    (FIRST_WAIT * (1 << tries.min(16))).min(LONGEST_WAIT)
}

fn tell(next: &ToSend, answered: &Answered) {
    let (run, command) = (&next.batch.run_id, &next.batch.command);
    match answered {
        Answered::Recorded => {}
        Answered::Again(reason) => {
            if next.batch.reason.as_ref() != Some(reason) {
                eprintln!("scada-server: the batch of the run {run} waits for {command}: {reason}");
            }
        }
        Answered::Held { reason, .. } => {
            eprintln!("scada-server: the batch of the run {run} is held: {reason}");
        }
        Answered::Stopped(reason) => {
            eprintln!("scada-server: nothing more is sent to {command}: {reason}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::wait;

    #[test]
    fn the_wait_doubles_up_to_a_minute() {
        let waits = [0, 1, 2, 3, 4, 5, u32::MAX].map(|tries| wait(tries).as_secs());
        assert_eq!(waits, [5, 10, 20, 40, 60, 60, 60]);
    }
}
