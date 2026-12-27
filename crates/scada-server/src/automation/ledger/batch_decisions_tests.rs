//! What a user decides about the kept batches.

use super::super::batches::tests::{answer, applied_with, entry, held, keep, next, row, HUB};
use super::super::batches::{Answered, BatchRow, Kept};
use super::super::tests::Dir;
use super::*;
use crate::automation::batch_db::{BATCH_ANSWER_LOST, BATCH_CONTRACT_CHANGED};

const USER: &str = "管理者";

fn confirmed(tries: u32, version: &str) -> ResendConfirmed {
    ResendConfirmed {
        tries,
        contract_version: version.into(),
    }
}

fn same(from: &str, to: &str) -> SameDestination {
    SameDestination {
        command: "batch_log".into(),
        from: from.into(),
        to: to.into(),
    }
}

fn decided(row: &BatchRow) -> Option<(BatchDecisionKind, &str)> {
    let decision = row.decision.as_ref()?;
    assert!(decision.at_ms > 0);
    Some((decision.kind, &decision.user))
}

fn refused(result: Result<(), ServerError>) -> bool {
    result.is_err_and(|error| error.code == ErrorCode::InvalidRequest)
}

#[test]
fn a_held_batch_is_sent_again_or_given_up_as_it_was_shown() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    for (run, id) in [("r1", 1), ("r2", 2), ("r3", 3)] {
        keep(&mut ledger, &entry(run, id, 1.0));
    }
    // Only a held one.
    assert!(refused(ledger.resend_batch(
        "r1",
        &confirmed(0, "v-1"),
        USER
    )));
    assert!(refused(ledger.drop_batch("r1", 0, USER)));
    answer(&mut ledger, "r1", held(true));
    answer(&mut ledger, "r2", held(false));
    for (tries, version) in [(0, "v-1"), (1, "v-2")] {
        let confirmed = confirmed(tries, version);
        assert!(refused(ledger.resend_batch("r1", &confirmed, USER)));
    }
    assert!(refused(ledger.drop_batch("r2", 0, USER)));
    assert!(refused(ledger.drop_batch("none", 0, USER)));
    assert_eq!(decided(&row(&ledger, "r1")), None);

    ledger
        .resend_batch("r1", &confirmed(1, "v-1"), USER)
        .unwrap();
    assert_eq!(next(&ledger), ["r1"]);
    ledger.drop_batch("r2", 1, USER).unwrap();
    drop(ledger);
    // It is still to be sent after a start, though it may have been before.
    let mut ledger = dir.open();
    let again = row(&ledger, "r1");
    assert_eq!((again.state, again.sending), (BatchState::Waiting, false));
    assert!(again.sent_at_ms.is_some());
    assert_eq!(decided(&again), Some((BatchDecisionKind::Resent, USER)));
    let dropped = row(&ledger, "r2");
    assert_eq!(dropped.state, BatchState::Dropped);
    assert_eq!(dropped.reason.as_deref(), Some("why"));
    assert!(dropped.values.is_some());
    assert_eq!(decided(&dropped), Some((BatchDecisionKind::Dropped, USER)));
    // The PLC asking for it again changes nothing.
    assert_eq!(keep(&mut ledger, &entry("r4", 2, 1.0)), Kept::Stored);
    assert_eq!(ledger.batch("r4").unwrap(), None);
    answer(&mut ledger, "r1", Answered::Recorded);
    assert_eq!(next(&ledger), ["r3"]);
}

#[test]
fn a_waiting_batch_is_held_unless_its_answer_is_awaited() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    for (run, id) in [("r1", 1), ("r2", 2)] {
        keep(&mut ledger, &entry(run, id, 1.0));
    }
    let shown = row(&ledger, "r1");
    ledger.note_batch_sent(&shown, "one").unwrap();
    assert!(row(&ledger, "r1").sending);
    assert!(refused(ledger.hold_batch("r1", 1, USER)));
    let busy = Answered::Again("busy".into());
    ledger.settle_batch(&shown, &busy).unwrap();
    ledger.hold_batch("r1", 1, USER).unwrap();
    assert_eq!(next(&ledger), ["r2"]);
    let held = row(&ledger, "r1");
    assert_eq!(held.reason.as_deref(), Some(BATCH_HELD_BY_USER));
    assert_eq!(decided(&held), Some((BatchDecisionKind::Held, USER)));
    // Not sent by who read it before that.
    assert!(ledger.note_batch_sent(&shown, "two").is_err());
}

#[test]
fn what_was_never_sent_goes_to_the_applied_version_together() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    applied_with(&mut ledger, "v-1", ["a", "b"]);
    for (run, id) in [("r1", 1), ("r2", 2), ("r3", 3)] {
        keep(&mut ledger, &entry(run, id, 1.0));
    }
    answer(&mut ledger, "r1", held(true));
    let changed = Answered::Stopped(BATCH_CONTRACT_CHANGED.into());
    answer(&mut ledger, "r2", changed);
    let shown = row(&ledger, "r2");
    // Nothing to send them to yet.
    for wrong in [same("v-1", "v-1"), same("v-1", "v-2")] {
        assert!(ledger.move_batches(&wrong, USER).is_err());
    }
    // The columns in another order are the same.
    applied_with(&mut ledger, "v-2", ["b", "a"]);
    assert!(next(&ledger).is_empty());
    let mut newer = entry("r4", 4, 1.0);
    newer.contract_version = "v-2".into();
    keep(&mut ledger, &newer);
    let done = ledger.move_batches(&same("v-1", "v-2"), USER).unwrap();
    assert_eq!(done, BatchesMoved { moved: 2, held: 0 });
    let moved = row(&ledger, "r2");
    assert_eq!(moved.contract_version, "v-2");
    assert_eq!(decided(&moved), Some((BatchDecisionKind::Moved, USER)));
    assert!(ledger.note_batch_sent(&shown, "late").is_err());
    for run in ["r2", "r3", "r4"] {
        assert_eq!(next(&ledger), [run]);
        answer(&mut ledger, run, Answered::Recorded);
    }

    // One that may have been sent is moved by itself, and is told so.
    assert!(refused(ledger.resend_batch(
        "r1",
        &confirmed(1, "v-1"),
        USER
    )));
    ledger
        .resend_batch("r1", &confirmed(1, "v-2"), USER)
        .unwrap();
    assert_eq!(next(&ledger), ["r1"]);
    let moved = row(&ledger, "r1");
    assert_eq!(moved.contract_version, "v-2");
    assert_eq!(decided(&moved), Some((BatchDecisionKind::Moved, USER)));
    // The mark of before stays with it: held when the version changes again.
    let changed = Answered::Stopped(BATCH_CONTRACT_CHANGED.into());
    answer(&mut ledger, "r1", changed);
    assert_eq!(row(&ledger, "r1").state, BatchState::Held);
}

#[test]
fn what_has_other_columns_than_the_applied_version_is_not_sent_to_it() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    applied_with(&mut ledger, "v-1", ["a", "b"]);
    for (run, id) in [("r1", 1), ("r2", 2)] {
        keep(&mut ledger, &entry(run, id, 1.0));
    }
    applied_with(&mut ledger, "v-2", ["a", "c"]);
    let done = ledger.move_batches(&same("v-1", "v-2"), USER).unwrap();
    assert_eq!(done, BatchesMoved { moved: 0, held: 2 });
    let held = row(&ledger, "r1");
    assert_eq!(held.reason.as_deref(), Some(BATCH_COLUMNS_CHANGED));
    assert_eq!(held.contract_version, "v-1");
    assert_eq!(decided(&held), None);
    let to = confirmed(0, "v-2");
    assert!(refused(ledger.resend_batch("r1", &to, USER)));
    // With the first one in effect again it goes as it is.
    applied_with(&mut ledger, "v-1", ["a", "b"]);
    ledger
        .resend_batch("r1", &confirmed(0, "v-1"), USER)
        .unwrap();
    assert_eq!(next(&ledger), ["r1"]);
}

#[test]
fn a_batch_of_another_hub_is_sent_to_no_version_of_this_one() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    applied_with(&mut ledger, "v-1", ["a", "b"]);
    keep(&mut ledger, &entry("r1", 1, 1.0));
    ledger.hold_batch("r1", 0, USER).unwrap();
    let conn = ledger.conn().unwrap();
    conn.execute_batch("UPDATE batches SET hub_id = 'hub-2';")
        .unwrap();
    applied_with(&mut ledger, "v-2", ["a", "b"]);
    let to = |version| confirmed(0, version);
    assert!(refused(ledger.resend_batch("r1", &to("v-2"), USER)));
    ledger.resend_batch("r1", &to("v-1"), USER).unwrap();
    assert!(next(&ledger).is_empty());
    assert_eq!(ledger.batches_to_send("HUB-2").unwrap(), ["r1"]);
    assert_ne!(HUB, "HUB-2");
    let done = ledger.move_batches(&same("v-1", "v-2"), USER).unwrap();
    assert_eq!(done, BatchesMoved { moved: 0, held: 0 });
}

#[test]
fn a_batch_sent_again_and_not_answered_is_held_at_the_next_start() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    keep(&mut ledger, &entry("r1", 1, 1.0));
    ledger.hold_batch("r1", 0, USER).unwrap();
    ledger
        .resend_batch("r1", &confirmed(0, "v-1"), USER)
        .unwrap();
    ledger.note_batch_sent(&row(&ledger, "r1"), "one").unwrap();
    drop(ledger);
    let held = row(&dir.open(), "r1");
    assert_eq!((held.state, held.sending), (BatchState::Held, false));
    assert_eq!(held.reason.as_deref(), Some(BATCH_ANSWER_LOST));
}
