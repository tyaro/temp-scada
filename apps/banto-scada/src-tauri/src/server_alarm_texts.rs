//! The terminal's copy of the applied translations of the alarm texts
//! (#607 L5b-2, design `docs/design/runtime/alarm-translation.md` §5.1).
//!
//! The mirror's state names the version only; the texts are read once per
//! version, from the embedded server or over HTTP, and kept in memory.
//!
//! Invariants:
//! - Only the set whose id was named last is shown. An answer is compared
//!   with the id named when it arrives, not the one it was asked for: an
//!   older one and one newer than the name are both dropped, and it is read
//!   again.
//! - Another name drops the kept set at once: the originals are shown until
//!   the new one is here. The same name (a reconnect, a new read key) keeps
//!   it.
//! - A read that fails is tried again after 5 s doubling to 30 s. Nothing
//!   else waits for it: the list, the buzzer and the ACK go on.
use std::future::Future;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use scada_model::alarms::AlarmTexts;
use scada_server::{
    AlarmAppliedDefinitions, AlarmTextsId, AlarmTextsSet, AlarmTextsVersion, ServerError,
};
use tokio::sync::Notify;

pub const RETRY_FIRST: Duration = Duration::from_secs(5);
pub const RETRY_MAX: Duration = Duration::from_secs(30);

#[derive(Debug, Default)]
struct Copy {
    named: Option<AlarmTextsId>,
    kept: Option<AlarmTextsSet>,
}

#[derive(Debug, Default)]
pub struct AlarmTextsCopy {
    copy: Mutex<Copy>,
    renamed: Notify,
}

impl AlarmTextsCopy {
    fn lock(&self) -> MutexGuard<'_, Copy> {
        self.copy.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The server's state named this version.
    pub fn name(&self, version: Option<AlarmTextsVersion>) {
        let id = version.map(|v| v.id);
        let mut copy = self.lock();
        if copy.named != id {
            copy.named = id;
            copy.kept = None;
            self.renamed.notify_one();
        }
    }

    fn wanted(&self) -> bool {
        let copy = self.lock();
        copy.named.is_some() && copy.kept.is_none()
    }

    /// Keeps an answer when it is the version named now.
    fn keep(&self, set: Option<AlarmTextsSet>) -> bool {
        let mut copy = self.lock();
        let named = set.filter(|set| copy.named == Some(set.id));
        let kept = named.is_some();
        if kept {
            copy.kept = named;
        }
        kept
    }

    /// The translations of a mirror's alarms; none: the originals.
    pub fn shown(
        &self,
        hub_id: Option<&str>,
        applied: Option<&AlarmAppliedDefinitions>,
    ) -> Option<AlarmTexts> {
        self.lock()
            .kept
            .as_ref()
            .filter(|set| set.is_for(hub_id, applied))
            .map(|set| set.texts.clone())
    }

    /// Reads each version named, for as long as the terminal runs. `kept`
    /// is called when there is something new to show.
    pub async fn follow<F, Fut>(&self, (first, max): (Duration, Duration), read: F, kept: impl Fn())
    where
        F: Fn() -> Fut,
        Fut: Future<Output = Result<Option<AlarmTextsSet>, ServerError>>,
    {
        let mut delay = first;
        loop {
            if !self.wanted() {
                self.renamed.notified().await;
                delay = first;
                continue;
            }
            tokio::select! {
                answer = read() => {
                    if answer.is_ok_and(|set| self.keep(set)) {
                        kept();
                        continue;
                    }
                }
                // Another version: this answer would be dropped anyway.
                () = self.renamed.notified() => {
                    delay = first;
                    continue;
                }
            }
            tokio::select! {
                () = tokio::time::sleep(delay) => delay = (delay * 2).min(max),
                () = self.renamed.notified() => delay = first,
            }
        }
    }
}

#[cfg(test)]
#[path = "server_alarm_texts_tests.rs"]
mod tests;
