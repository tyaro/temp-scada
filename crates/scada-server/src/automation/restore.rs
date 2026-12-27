//! Whether the ledger was restored from an earlier copy (S10b B4-4c,
//! batch-record-queue design §3.6). The copy does not know what was sent since
//! it was made, so nothing is sent from it until a user has looked; batches are
//! kept, and the PLC answered, all the same.
//!
//! - The restore's procedure puts the marker [`BATCH_RESTORE_MARKER`] into the
//!   profile directory. It stops the sending whatever the ledger says, and is
//!   removed when a user resumes it.
//! - Should it be forgotten: the ledger has a number, which a server takes anew
//!   before it sends anything, and which is kept outside the profile directory
//!   too ([`LedgerNumberStore`]). A copy made before has another one. Not told:
//!   a restore of the whole PC, and a copy put back before the next start.
//!
//! The two places cannot be changed at once, so the one outside is told the
//! next number before the ledger takes it: a server that stops in between finds
//! one of the two, and takes nothing for a restore.

use std::collections::HashMap;
use std::fmt;
use std::path::Path;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use super::ledger::batch_restore::SendingStopReason;
use super::ledger::Ledger;
use crate::error::{ErrorCode, ServerError};
use crate::ids::ServiceId;

/// Put into the profile directory when it was restored from a copy; its
/// content is not read.
pub const BATCH_RESTORE_MARKER: &str = "automation.restore";
/// The service name of the numbers in the Windows credential store.
pub const LEDGER_NUMBER_SERVICE: &str = "temp-scada-batch-ledger";

/// The number of the ledger as it is known outside.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerNumber {
    pub number: u64,
    /// The one the ledger was about to take.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<u64>,
}

/// Where the numbers are kept, by server: not to be restored with the profile
/// directory.
pub trait LedgerNumberStore: Send + Sync + fmt::Debug {
    fn get(&self, server: ServiceId) -> Result<Option<LedgerNumber>, ServerError>;
    fn set(&self, server: ServiceId, number: LedgerNumber) -> Result<(), ServerError>;
}

/// A store in memory, for tests.
#[derive(Debug, Default)]
pub struct MemoryLedgerNumbers(Mutex<HashMap<String, LedgerNumber>>);

impl LedgerNumberStore for MemoryLedgerNumbers {
    fn get(&self, server: ServiceId) -> Result<Option<LedgerNumber>, ServerError> {
        let numbers = self.0.lock().unwrap_or_else(|e| e.into_inner());
        Ok(numbers.get(&server.to_string()).copied())
    }

    fn set(&self, server: ServiceId, number: LedgerNumber) -> Result<(), ServerError> {
        let mut numbers = self.0.lock().unwrap_or_else(|e| e.into_inner());
        numbers.insert(server.to_string(), number);
        Ok(())
    }
}

/// The Windows credential store (service [`LEDGER_NUMBER_SERVICE`], account =
/// the server's id). Refuses every call on other platforms.
#[derive(Debug, Default)]
pub struct WindowsLedgerNumbers;

#[cfg(windows)]
impl LedgerNumberStore for WindowsLedgerNumbers {
    fn get(&self, server: ServiceId) -> Result<Option<LedgerNumber>, ServerError> {
        let entry = keyring::Entry::new(LEDGER_NUMBER_SERVICE, &server.to_string());
        match entry.map_err(refused)?.get_password() {
            Ok(text) => serde_json::from_str(&text).map(Some).map_err(refused),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(refused(e)),
        }
    }

    fn set(&self, server: ServiceId, number: LedgerNumber) -> Result<(), ServerError> {
        let text = serde_json::to_string(&number).map_err(refused)?;
        let entry = keyring::Entry::new(LEDGER_NUMBER_SERVICE, &server.to_string());
        entry.map_err(refused)?.set_password(&text).map_err(refused)
    }
}

#[cfg(not(windows))]
impl LedgerNumberStore for WindowsLedgerNumbers {
    fn get(&self, _: ServiceId) -> Result<Option<LedgerNumber>, ServerError> {
        Err(refused("no credential store on this platform"))
    }

    fn set(&self, _: ServiceId, _: LedgerNumber) -> Result<(), ServerError> {
        Err(refused("no credential store on this platform"))
    }
}

fn refused(e: impl fmt::Display) -> ServerError {
    ServerError::new(
        ErrorCode::StorageFailed,
        format!("the ledger's number could not be compared: {e}"),
    )
}

/// Whether the ledger was compared since the server started.
#[derive(Debug, Default)]
pub(crate) struct Compared {
    pub(crate) numbers: Option<Arc<dyn LedgerNumberStore>>,
    pub(crate) done: bool,
    /// Why the last try failed.
    pub(crate) error: Option<String>,
}

/// Compares the ledger with the marker and the number outside, stops the
/// sending when either tells of a restore, and takes the next number. Nothing
/// may be sent before this succeeded; it may be repeated after any failure.
pub(crate) fn compare(
    ledger: &mut Ledger,
    dir: &Path,
    server: ServiceId,
    numbers: Option<&dyn LedgerNumberStore>,
) -> Result<(), ServerError> {
    let marker = dir
        .join(BATCH_RESTORE_MARKER)
        .try_exists()
        .map_err(|e| ServerError::storage("cannot look for the marker of a restore", e))?;
    let number = ledger.number()?;
    let outside = numbers.map(|numbers| numbers.get(server)).transpose()?;
    let differs = match outside {
        None => false,
        // Of a ledger never sent from by a server that numbers it, or one
        // brought to another PC.
        Some(None) => number != 0,
        Some(Some(known)) => number != known.number && Some(number) != known.next,
    };
    let stop = if marker {
        Some(SendingStopReason::Restored)
    } else {
        differs.then_some(SendingStopReason::NumberDiffers)
    };
    let known = outside.flatten().unwrap_or(LedgerNumber {
        number: 0,
        next: None,
    });
    // Above every number a copy may have.
    let next = number.max(known.number).max(known.next.unwrap_or(0)) + 1;
    // The number a copy is told by stays there until the stop is stored; one
    // that was right is still right when the ledger does not take the next.
    if let Some(numbers) = numbers {
        let about = LedgerNumber {
            number: if differs { known.number } else { number },
            next: Some(next),
        };
        numbers.set(server, about)?;
    }
    ledger.renumber(next, stop)?;
    if let Some(numbers) = numbers {
        let taken = LedgerNumber {
            number: next,
            next: None,
        };
        numbers.set(server, taken)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "restore_tests.rs"]
mod tests;
