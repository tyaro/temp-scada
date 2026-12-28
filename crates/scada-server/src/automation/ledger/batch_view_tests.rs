//! What is shown of the kept batches: also that what is offered is what the
//! ledger takes.

use super::super::batch_decisions::{ResendConfirmed, SameDestination};
use super::super::batches::tests::{answer, applied_with, entry, held, keep, row, HUB};
use super::super::batches::Answered;
use super::super::tests::Dir;
use super::*;
use crate::automation::batch_db::BATCH_CONTRACT_CHANGED;

fn queue(ledger: &Ledger) -> BatchQueue {
    ledger.batch_queue(BatchSending::Allowed, None).unwrap()
}

fn runs(batches: &[QueuedBatch]) -> Vec<(&str, Option<&str>)> {
    batches
        .iter()
        .map(|b| (b.batch.run_id.as_str(), b.resend_to.as_deref()))
        .collect()
}

#[test]
fn the_batches_are_counted_by_the_version_they_were_kept_for() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    assert_eq!(queue(&ledger).lines, []);
    applied_with(&mut ledger, "v-1", ["a", "b"]);
    for (run, id) in [("r1", 1), ("r2", 2), ("r3", 3), ("r4", 4), ("r5", 5)] {
        keep(&mut ledger, &entry(run, id, 1.0));
    }
    answer(&mut ledger, "r1", held(true));
    answer(&mut ledger, "r5", Answered::Recorded);
    answer(&mut ledger, "r2", Answered::Again("busy".into()));
    let shown = queue(&ledger);
    assert!(shown.keeps_changes);
    assert_eq!(shown.limit, 10_000);
    let line = BatchLine {
        hub_id: HUB.to_ascii_lowercase(),
        command: "batch_log".into(),
        contract_version: "v-1".into(),
        waiting: 3,
        never_sent: 3,
        held: 1,
        first_stored_at_ms: Some(row(&ledger, "r2").stored_at_ms),
        first_reason: Some("busy".into()),
        stopped: None,
        applied_version: Some("v-1".into()),
    };
    assert_eq!(shown.lines, [line]);

    // Its answer is awaited: it may have been recorded.
    let waiting = row(&ledger, "r2");
    ledger.note_batch_sent(&waiting, "try").unwrap();
    assert_eq!(queue(&ledger).lines[0].never_sent, 2);
    let changed = Answered::Stopped(BATCH_CONTRACT_CHANGED.into());
    ledger.settle_batch(&waiting, &changed).unwrap();
    applied_with(&mut ledger, "v-2", ["a", "b"]);
    let mut new = entry("r6", 6, 1.0);
    new.contract_version = "v-2".into();
    keep(&mut ledger, &new);
    let lines = queue(&ledger).lines;
    let seen: Vec<_> = lines
        .iter()
        .map(|l| (l.contract_version.as_str(), l.waiting, l.stopped.is_some()))
        .collect();
    assert_eq!(seen, [("v-1", 3, true), ("v-2", 1, false)]);
    let reason = lines[0].stopped.as_ref().map(|stop| stop.reason.as_str());
    assert_eq!(reason, Some(BATCH_CONTRACT_CHANGED));
    let to = |line: &BatchLine| line.applied_version.clone();
    assert_eq!(to(&lines[0]).as_deref(), Some("v-2"));

    let batches = ledger.queued_batches().unwrap();
    assert_eq!(runs(&batches.held), [("r1", Some("v-2"))]);
    let first = [("r2", Some("v-2")), ("r6", Some("v-2"))];
    assert_eq!(runs(&batches.first), first);
    assert_eq!(batches.held[0].batch.values, None);
    assert!(row(&ledger, "r1").values.is_some());

    // What was counted as never sent is what goes to the applied version.
    let same = SameDestination {
        hub_id: HUB.into(),
        revision: ledger.revision().unwrap(),
        command: "batch_log".into(),
        from: "v-1".into(),
        to: "v-2".into(),
    };
    let moved = ledger.move_batches(&same, "管理者").unwrap();
    assert_eq!((moved.moved, moved.held), (lines[0].never_sent, 0));
}

/// The version offered is the one the ledger takes, and none is offered when it
/// takes none.
#[test]
fn a_batch_is_offered_only_a_version_it_can_be_sent_to() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    applied_with(&mut ledger, "v-1", ["a", "b"]);
    for (run, id) in [("r1", 1), ("r2", 2), ("r3", 3)] {
        keep(&mut ledger, &entry(run, id, 1.0));
        answer(&mut ledger, run, held(false));
    }
    assert_eq!(ledger.queued_batches_up_to(2).unwrap().held.len(), 2);
    for (version, columns, offered) in [
        ("v-1", ["a", "b"], Some("v-1")),
        ("v-2", ["b", "a"], Some("v-2")),
        ("v-3", ["a", "c"], None),
    ] {
        applied_with(&mut ledger, version, columns);
        let batches = ledger.queued_batches().unwrap();
        let shown = &batches.held[0];
        assert_eq!(shown.resend_to.as_deref(), offered);
        let confirmed = ResendConfirmed {
            changes: shown.batch.changes,
            contract_version: version.into(),
        };
        let sent = ledger.resend_batch(&shown.batch.run_id, &confirmed, "管理者");
        assert_eq!(sent.is_ok(), offered.is_some(), "{version}");
    }
}

/// A version nothing is kept of is shown only while it is the applied one.
#[test]
fn a_stop_is_shown_as_long_as_it_keeps_new_batches_back() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    applied_with(&mut ledger, "v-1", ["a", "b"]);
    keep(&mut ledger, &entry("r1", 1, 1.0));
    answer(
        &mut ledger,
        "r1",
        Answered::Stopped(BATCH_CONTRACT_CHANGED.into()),
    );
    let shown = row(&ledger, "r1").changes;
    ledger.hold_batch("r1", shown, "管理者").unwrap();
    let shown = row(&ledger, "r1").changes;
    ledger.drop_batch("r1", shown, "管理者").unwrap();
    let lines = queue(&ledger).lines;
    assert_eq!(lines.len(), 1);
    assert!((lines[0].waiting, lines[0].held) == (0, 0) && lines[0].stopped.is_some());
    applied_with(&mut ledger, "v-2", ["a", "b"]);
    assert_eq!(queue(&ledger).lines, []);
}

/// Never the whole table, whose rows are large: it is asked with the ledger
/// locked.
#[test]
fn what_is_asked_often_is_told_by_the_indexes() {
    let ledger = Dir::new().open();
    let first = format!("SELECT b.seq FROM batches b WHERE {FIRST}").replace("?1", "1");
    for sql in [LINES, &first] {
        let conn = ledger.conn().unwrap();
        let mut plan = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        let steps: Vec<String> = plan
            .query_map([], |row| row.get(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        for step in &steps {
            let of_batches =
                step.contains("batches") || step.contains(" b ") || step.contains(" n ");
            let told = step.contains("COVERING INDEX") || step.contains("INTEGER PRIMARY KEY");
            assert!(!of_batches || told, "{steps:#?}");
        }
    }
}
