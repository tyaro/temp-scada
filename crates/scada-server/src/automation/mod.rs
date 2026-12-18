//! The server's automations (S10b, server-automation design): the ledger
//! `automation.db` and the apply of the definitions (A2-1). The engine
//! (A2-3) follows the applied revision through [`AutomationSide::revision`].

pub(crate) mod apply;
// The runs, the open executions' changes, the stops and the timers are
// used by the engine (A2-3); A2-1 tests them only.
#[allow(dead_code)]
pub(crate) mod ledger;

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use tokio::sync::watch;

use ledger::Ledger;

/// The automations of one core: the ledger, and the revision in effect.
#[derive(Debug)]
pub(crate) struct AutomationSide {
    ledger: Mutex<Ledger>,
    // The applied revision; bumped after every apply is stored. The engine
    // (A2-3) swaps its definitions on a change.
    revision: watch::Sender<u64>,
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

    pub(crate) fn close(&self) {
        self.lock().close();
    }
}
