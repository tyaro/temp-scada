//! What a user decides about the kept batches.

use super::super::batches::tests::{answer, applied_with, entry, held, keep, next, row, HUB};
use super::super::batches::{Answered, BatchRow, Kept};
use super::super::tests::Dir;
use super::*;
use crate::automation::batch_db::{BATCH_ANSWER_LOST, BATCH_CONTRACT_CHANGED};

const USER: &str = "管理者";

fn confirmed(shown: &BatchRow, version: &str) -> ResendConfirmed {
    ResendConfirmed {
        changes: shown.changes,
        contract_version: version.into(),
    }
}

fn same(ledger: &Ledger, from: &str, to: &str) -> SameDestination {
    SameDestination {
        hub_id: HUB.into(),
        revision: ledger.revision().unwrap(),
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
        &confirmed(&row(&ledger, "r1"), "v-1"),
        USER
    )));
    assert!(refused(ledger.drop_batch(
        "r1",
        row(&ledger, "r1").changes,
        USER
    )));
    answer(&mut ledger, "r1", held(true));
    answer(&mut ledger, "r2", held(false));
    let shown = row(&ledger, "r1");
    for (changes, version) in [(0, "v-1"), (shown.changes, "v-2")] {
        let confirmed = ResendConfirmed {
            changes,
            contract_version: version.into(),
        };
        assert!(refused(ledger.resend_batch("r1", &confirmed, USER)));
    }
    assert!(refused(ledger.drop_batch("r2", 0, USER)));
    assert!(refused(ledger.drop_batch("none", 0, USER)));
    assert_eq!(decided(&row(&ledger, "r1")), None);

    ledger
        .resend_batch("r1", &confirmed(&row(&ledger, "r1"), "v-1"), USER)
        .unwrap();
    assert_eq!(next(&ledger), ["r1"]);
    ledger
        .drop_batch("r2", row(&ledger, "r2").changes, USER)
        .unwrap();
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
    assert!(refused(ledger.hold_batch(
        "r1",
        row(&ledger, "r1").changes,
        USER
    )));
    let busy = Answered::Again("busy".into());
    ledger.settle_batch(&shown, &busy).unwrap();
    ledger
        .hold_batch("r1", row(&ledger, "r1").changes, USER)
        .unwrap();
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
    for wrong in [same(&ledger, "v-1", "v-1"), same(&ledger, "v-1", "v-2")] {
        assert!(ledger.move_batches(&wrong, USER).is_err());
    }
    // The columns in another order are the same.
    applied_with(&mut ledger, "v-2", ["b", "a"]);
    assert!(next(&ledger).is_empty());
    let mut newer = entry("r4", 4, 1.0);
    newer.contract_version = "v-2".into();
    keep(&mut ledger, &newer);
    let done = ledger
        .move_batches(&same(&ledger, "v-1", "v-2"), USER)
        .unwrap();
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
        &confirmed(&row(&ledger, "r1"), "v-1"),
        USER
    )));
    ledger
        .resend_batch("r1", &confirmed(&row(&ledger, "r1"), "v-2"), USER)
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
    let done = ledger
        .move_batches(&same(&ledger, "v-1", "v-2"), USER)
        .unwrap();
    assert_eq!(done, BatchesMoved { moved: 0, held: 2 });
    let held = row(&ledger, "r1");
    assert_eq!(held.reason.as_deref(), Some(BATCH_COLUMNS_CHANGED));
    assert_eq!(held.contract_version, "v-1");
    assert_eq!(decided(&held), None);
    let to = confirmed(&row(&ledger, "r1"), "v-2");
    assert!(refused(ledger.resend_batch("r1", &to, USER)));
    // With the first one in effect again it goes as it is.
    applied_with(&mut ledger, "v-1", ["a", "b"]);
    ledger
        .resend_batch("r1", &confirmed(&row(&ledger, "r1"), "v-1"), USER)
        .unwrap();
    assert_eq!(next(&ledger), ["r1"]);
}

#[test]
fn a_batch_of_another_hub_is_sent_to_no_version_of_this_one() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    applied_with(&mut ledger, "v-1", ["a", "b"]);
    keep(&mut ledger, &entry("r1", 1, 1.0));
    ledger
        .hold_batch("r1", row(&ledger, "r1").changes, USER)
        .unwrap();
    let conn = ledger.conn().unwrap();
    conn.execute_batch("UPDATE batches SET hub_id = 'hub-2';")
        .unwrap();
    applied_with(&mut ledger, "v-2", ["a", "b"]);
    let shown = row(&ledger, "r1");
    let to = |version| confirmed(&shown, version);
    assert!(refused(ledger.resend_batch("r1", &to("v-2"), USER)));
    ledger.resend_batch("r1", &to("v-1"), USER).unwrap();
    assert!(next(&ledger).is_empty());
    assert_eq!(ledger.batches_to_send("HUB-2").unwrap()[0].0, "r1");
    assert_ne!(HUB, "HUB-2");
    let done = ledger
        .move_batches(&same(&ledger, "v-1", "v-2"), USER)
        .unwrap();
    assert_eq!(done, BatchesMoved { moved: 0, held: 0 });
}

#[test]
fn a_batch_sent_again_and_not_answered_is_held_at_the_next_start() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    keep(&mut ledger, &entry("r1", 1, 1.0));
    ledger
        .hold_batch("r1", row(&ledger, "r1").changes, USER)
        .unwrap();
    ledger
        .resend_batch("r1", &confirmed(&row(&ledger, "r1"), "v-1"), USER)
        .unwrap();
    ledger.note_batch_sent(&row(&ledger, "r1"), "one").unwrap();
    drop(ledger);
    let held = row(&dir.open(), "r1");
    assert_eq!((held.state, held.sending), (BatchState::Held, false));
    assert_eq!(held.reason.as_deref(), Some(BATCH_ANSWER_LOST));
}

/// Sent again and held by another user meanwhile: nothing was sent, but it is
/// not the batch that was shown any more.
#[test]
fn a_decision_is_refused_once_another_one_was_made() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    keep(&mut ledger, &entry("r1", 1, 1.0));
    answer(&mut ledger, "r1", held(true));
    let shown = row(&ledger, "r1");
    ledger
        .resend_batch("r1", &confirmed(&shown, "v-1"), "B")
        .unwrap();
    let waiting = row(&ledger, "r1").changes;
    ledger.hold_batch("r1", waiting, "B").unwrap();
    let now = row(&ledger, "r1");
    assert_eq!((now.state, now.tries), (shown.state, shown.tries));
    assert!(refused(ledger.drop_batch("r1", shown.changes, USER)));
    let again = confirmed(&shown, "v-1");
    assert!(refused(ledger.resend_batch("r1", &again, USER)));
    assert_eq!(row(&ledger, "r1"), now);
    ledger.drop_batch("r1", now.changes, USER).unwrap();
}

#[test]
fn the_same_destination_is_confirmed_of_one_hub_and_one_apply() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    applied_with(&mut ledger, "v-1", ["a", "b"]);
    keep(&mut ledger, &entry("r1", 1, 1.0));
    applied_with(&mut ledger, "v-2", ["a", "b"]);
    let shown = same(&ledger, "v-1", "v-2");
    let other_hub = SameDestination {
        hub_id: "hub-2".into(),
        ..shown.clone()
    };
    assert!(ledger.move_batches(&other_hub, USER).is_err());
    applied_with(&mut ledger, "v-2", ["a", "b"]);
    assert!(ledger.move_batches(&shown, USER).is_err());
    assert_eq!(row(&ledger, "r1").contract_version, "v-1");
    let now = same(&ledger, "v-1", "v-2");
    assert_eq!(ledger.move_batches(&now, USER).unwrap().moved, 1);
}

/// A decision told as made must not be gone after a power failure.
#[test]
fn nothing_is_decided_in_a_ledger_that_does_not_keep_its_changes() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    applied_with(&mut ledger, "v-1", ["a", "b"]);
    for (run, id) in [("r1", 1), ("r2", 2)] {
        keep(&mut ledger, &entry(run, id, 1.0));
    }
    answer(&mut ledger, "r1", held(false));
    applied_with(&mut ledger, "v-2", ["a", "b"]);
    let before = ["r1", "r2"].map(|run| row(&ledger, run));
    let same = same(&ledger, "v-1", "v-2");
    ledger.durable = false;
    let failed = |result: Result<(), ServerError>| {
        assert_eq!(result.unwrap_err().code, ErrorCode::RecordFailed);
    };
    failed(ledger.resend_batch("r1", &confirmed(&before[0], "v-2"), USER));
    failed(ledger.drop_batch("r1", before[0].changes, USER));
    failed(ledger.hold_batch("r2", before[1].changes, USER));
    failed(ledger.move_batches(&same, USER).map(|_| ()));
    assert_eq!(["r1", "r2"].map(|run| row(&ledger, run)), before);
}

/// Whether it may be sent again is of the version it goes to.
#[test]
fn a_batch_taken_to_another_version_is_sent_as_that_one_allows() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    applied_with(&mut ledger, "v-1", ["a", "b"]);
    for (run, id) in [("r1", 1), ("r2", 2)] {
        keep(&mut ledger, &entry(run, id, 1.0));
    }
    ledger
        .hold_batch("r1", row(&ledger, "r1").changes, "admin")
        .unwrap();
    applied_with(&mut ledger, "v-auto", ["a", "b"]);
    assert!(!row(&ledger, "r1").resend);
    let held = confirmed(&row(&ledger, "r1"), "v-auto");
    ledger.resend_batch("r1", &held, "admin").unwrap();
    let to = same(&ledger, "v-1", "v-auto");
    assert_eq!(ledger.move_batches(&to, "admin").unwrap().moved, 1);
    assert!(row(&ledger, "r1").resend && row(&ledger, "r2").resend);

    // A hold leaves it as it is.
    ledger
        .hold_batch("r2", row(&ledger, "r2").changes, "admin")
        .unwrap();
    assert!(row(&ledger, "r2").resend);
}
