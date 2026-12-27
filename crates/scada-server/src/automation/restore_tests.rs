//! What is taken for a restore of the ledger, and what is not: also when the
//! server stopped, or a store failed, between the two places of the number.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::super::ledger::AUTOMATION_DB;
use super::*;

struct Profile {
    dir: PathBuf,
    server: ServiceId,
    numbers: Failing,
}

/// Refuses the change after `left` ones.
#[derive(Debug, Default)]
struct Failing {
    store: MemoryLedgerNumbers,
    left: Option<AtomicUsize>,
}

impl LedgerNumberStore for Failing {
    fn get(&self, server: ServiceId) -> Result<Option<LedgerNumber>, ServerError> {
        self.store.get(server)
    }

    fn set(&self, server: ServiceId, number: LedgerNumber) -> Result<(), ServerError> {
        if let Some(left) = &self.left {
            if left.load(Ordering::SeqCst) == 0 {
                return Err(refused("full"));
            }
            left.fetch_sub(1, Ordering::SeqCst);
        }
        self.store.set(server, number)
    }
}

impl Profile {
    fn new() -> Self {
        let name = format!("scada-server-restore-{}", uuid::Uuid::now_v7());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        Self {
            dir,
            server: ServiceId::generate(),
            numbers: Failing::default(),
        }
    }

    fn try_start(&self) -> Result<Option<SendingStopReason>, ServerError> {
        let mut ledger = Ledger::open(&self.dir);
        compare(&mut ledger, &self.dir, self.server, Some(&self.numbers))?;
        Ok(ledger.sending_stop()?.map(|stop| stop.reason))
    }

    /// Starts the server: why it does not send, if so.
    fn start(&self) -> Option<SendingStopReason> {
        self.try_start().unwrap()
    }

    fn resume(&self) {
        let ledger = Ledger::open(&self.dir);
        let stop = ledger.sending_stop().unwrap().expect("stopped");
        ledger.resume_sending(&stop.id, "管理者").unwrap();
        assert!(ledger.resume_sending(&stop.id, "管理者").is_err());
    }

    fn copy(&self) -> Vec<u8> {
        std::fs::read(self.dir.join(AUTOMATION_DB)).unwrap()
    }

    fn restore(&self, copy: &[u8]) {
        std::fs::write(self.dir.join(AUTOMATION_DB), copy).unwrap();
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_copy_of_before_the_last_start_is_told_until_a_user_resumes() {
    let profile = Profile::new();
    assert_eq!(profile.start(), None);
    let first = profile.copy();
    assert_eq!(profile.start(), None);
    let second = profile.copy();
    assert_eq!(profile.start(), None);
    for copy in [&first, &second, &first] {
        profile.restore(copy);
        for _ in 0..2 {
            assert_eq!(profile.start(), Some(SendingStopReason::NumberDiffers));
        }
        profile.resume();
        assert_eq!(profile.start(), None);
    }
    // Lost, or brought to a PC that does not know it.
    std::fs::remove_file(profile.dir.join(AUTOMATION_DB)).unwrap();
    assert_eq!(profile.start(), Some(SendingStopReason::NumberDiffers));
    profile.resume();
    let elsewhere = Profile::new();
    elsewhere.restore(&profile.copy());
    assert_eq!(elsewhere.start(), Some(SendingStopReason::NumberDiffers));
}

#[test]
fn the_marker_stops_whatever_the_numbers_say() {
    let profile = Profile::new();
    assert_eq!(profile.start(), None);
    std::fs::write(profile.dir.join(BATCH_RESTORE_MARKER), "").unwrap();
    for _ in 0..2 {
        assert_eq!(profile.start(), Some(SendingStopReason::Restored));
    }
    // Also without a store.
    let other = Profile::new();
    std::fs::write(other.dir.join(BATCH_RESTORE_MARKER), "").unwrap();
    let mut ledger = Ledger::open(&other.dir);
    compare(&mut ledger, &other.dir, other.server, None).unwrap();
    assert!(ledger.sending_stop().unwrap().is_some());
}

/// Stopped after any of the changes, the next start goes on, or still tells
/// of the restore.
#[test]
fn a_start_that_failed_in_between_changes_what_is_told_in_nothing() {
    for restored in [false, true] {
        for left in [0, 1] {
            let mut profile = Profile::new();
            profile.start();
            let copy = profile.copy();
            profile.start();
            if restored {
                profile.restore(&copy);
            }
            for _ in 0..2 {
                profile.numbers.left = Some(AtomicUsize::new(left));
                assert!(profile.try_start().is_err());
            }
            profile.numbers.left = None;
            let told = restored.then_some(SendingStopReason::NumberDiffers);
            assert_eq!(profile.start(), told, "{left}");
        }
    }
}

/// First the last change outside failed, then the one of the ledger.
#[test]
fn failures_one_after_the_other_are_not_taken_for_a_restore() {
    let mut profile = Profile::new();
    profile.start();
    for _ in 0..3 {
        profile.numbers.left = Some(AtomicUsize::new(1));
        assert!(profile.try_start().is_err());
        // The ledger as if it had not taken the number.
        let before = profile.copy();
        profile.numbers.left = Some(AtomicUsize::new(1));
        assert!(profile.try_start().is_err());
        profile.restore(&before);
    }
    profile.numbers.left = None;
    assert_eq!(profile.start(), None);
}

#[test]
fn a_ledger_of_form_4_is_numbered_from_the_next_start() {
    let profile = Profile::new();
    drop(Ledger::open(&profile.dir));
    let conn = rusqlite::Connection::open(profile.dir.join(AUTOMATION_DB)).unwrap();
    conn.execute_batch(
        "DROP TABLE ledger_number; DROP TABLE sending_stops; PRAGMA user_version = 4;",
    )
    .unwrap();
    drop(conn);
    let before = profile.copy();
    assert_eq!(profile.start(), None);
    assert_eq!(profile.start(), None);
    profile.restore(&before);
    assert_eq!(profile.start(), Some(SendingStopReason::NumberDiffers));
}
