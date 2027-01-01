//! The kept batches in the ledger: one per identity, the order they are sent
//! in, what each answer makes of them, and a ledger of form 2.

use rusqlite::Connection;
use serde_json::json;

use super::super::tests::{definition, run, tags, Dir};
use super::super::{prune_runs, HandshakeTags, NewDefinition, AUTOMATION_DB};
use super::*;
use crate::automation::batch_db::{BatchFit, BatchTargets, BatchType};

pub(in crate::automation::ledger) const HUB: &str = "HUB-1";

pub(in crate::automation::ledger) fn entry(run_id: &str, id: i64, value: f64) -> BatchEntry {
    let value = |column: &str| SentValue {
        column: column.into(),
        value: json!(value),
    };
    BatchEntry {
        run_id: run_id.into(),
        command: "batch_log".into(),
        contract_version: "v-1".into(),
        resend: false,
        record_name: "line_a".into(),
        batch_id: json!(id),
        values: vec![value("a"), value("b")],
    }
}

fn begin(ledger: &mut Ledger, run_id: &str) {
    let tags: HandshakeTags = tags(run_id);
    ledger
        .begin_execution(&run(run_id, "a1", 1), HUB, &tags)
        .unwrap();
}

fn keep_up_to(ledger: &mut Ledger, entry: &BatchEntry, limit: i64) -> Kept {
    begin(ledger, &entry.run_id);
    ledger
        .keep_batch(&entry.run_id, HUB, entry, None, limit)
        .unwrap()
}

pub(in crate::automation::ledger) fn keep(ledger: &mut Ledger, entry: &BatchEntry) -> Kept {
    keep_up_to(ledger, entry, OPEN_BATCHES)
}

/// The runs whose batches may be sent.
pub(in crate::automation::ledger) fn next(ledger: &Ledger) -> Vec<String> {
    let runs = ledger.batches_to_send(HUB).unwrap();
    runs.into_iter().map(|(run, _)| run).collect()
}

pub(in crate::automation::ledger) fn row(ledger: &Ledger, run_id: &str) -> BatchRow {
    ledger.batch(run_id).unwrap().expect("kept")
}

/// One try of the batch and its answer.
pub(in crate::automation::ledger) fn answer(ledger: &mut Ledger, run_id: &str, answered: Answered) {
    let batch = row(ledger, run_id);
    ledger.note_batch_sent(&batch, "try").unwrap();
    ledger.settle_batch(&batch, &answered).unwrap();
}

pub(in crate::automation::ledger) fn held(unknown: bool) -> Answered {
    Answered::Held {
        reason: "why".into(),
        unknown,
    }
}

#[test]
fn a_batch_is_kept_with_the_end_of_its_run_or_not_at_all() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    let first = entry("r1", 12, 0.1 + 0.2);
    assert_eq!(keep(&mut ledger, &first), Kept::Stored);
    drop(ledger);
    let mut ledger = dir.open();
    let kept = row(&ledger, "r1");
    assert_eq!(kept.values, Some(first.values.clone()));
    assert_eq!((kept.state, kept.sent_at_ms), (BatchState::Waiting, None));
    let open = ledger.open_execution("r1").unwrap().unwrap();
    assert_eq!(open.state, ExecutionState::Done);
    assert_eq!(open.result_write, Some(ResultWrite::Unsent));
    let outcome = |ledger: &Ledger, run| ledger.run_outcome(run).unwrap().unwrap();
    assert_eq!(outcome(&ledger, "r1"), RunOutcome::Succeeded);

    // The run is not one that keeps any more: neither is changed.
    let other = entry("r1", 13, 1.0);
    assert!(ledger
        .keep_batch("r1", HUB, &other, None, OPEN_BATCHES)
        .is_err());
    let unknown = entry("none", 14, 1.0);
    begin(&mut ledger, "r2");
    assert!(ledger
        .keep_batch("r2", HUB, &unknown, None, OPEN_BATCHES)
        .is_err());
    assert_eq!(ledger.batch("none").unwrap(), None);
    assert_eq!(outcome(&ledger, "r2"), RunOutcome::Running);
    assert_eq!(
        ledger
            .keep_batch("r2", HUB, &entry("r2", 14, 1.0), None, OPEN_BATCHES)
            .unwrap(),
        Kept::Stored
    );
}

#[test]
fn a_batch_asked_again_is_told_by_its_values_also_once_they_are_dropped() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    keep(&mut ledger, &entry("r1", 12, 1.0));
    for (again, sent) in [("r2", false), ("r3", true)] {
        if sent {
            answer(&mut ledger, "r1", Answered::Recorded);
            assert_eq!(row(&ledger, "r1").values, None);
        }
        // The columns in another order, and the identity as a text.
        let mut same = entry(again, 12, 1.0);
        same.values.reverse();
        same.batch_id = json!("12");
        assert_eq!(keep(&mut ledger, &same), Kept::Stored);
        assert_eq!(ledger.batch(again).unwrap(), None);
        assert_eq!(
            ledger.run_outcome(again).unwrap(),
            Some(RunOutcome::Succeeded)
        );
        let other = format!("{again}x");
        assert_eq!(
            keep(&mut ledger, &entry(&other, 12, 2.0)),
            Kept::OtherValues
        );
        assert_eq!(
            ledger.run_outcome(&other).unwrap(),
            Some(RunOutcome::Running)
        );
    }
    // Another record's name, or another Hub's.
    let mut other = entry("r4", 12, 2.0);
    other.record_name = "line_b".into();
    assert_eq!(keep(&mut ledger, &other), Kept::Stored);
    begin(&mut ledger, "r5");
    let there = entry("r5", 12, 2.0);
    assert_eq!(
        ledger.keep_batch("r5", "hub-2", &there, None, 9).unwrap(),
        Kept::Stored
    );
    // Only what is of the Hub is sent there, however its id is written.
    assert_eq!(next(&ledger), ["r4"]);
    let of = |hub| ledger.batches_to_send(hub).unwrap();
    assert!(of("hub-3").is_empty());
    assert_eq!(of(" Hub-2 ")[0].0, "r5");
}

#[test]
fn a_full_queue_takes_no_more_and_keeps_the_old_ones() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    keep(&mut ledger, &entry("r1", 1, 1.0));
    keep(&mut ledger, &entry("r2", 2, 1.0));
    answer(&mut ledger, "r1", held(false));
    assert_eq!(keep_up_to(&mut ledger, &entry("r3", 3, 1.0), 2), Kept::Full);
    // One of those kept is told as kept all the same.
    assert_eq!(
        keep_up_to(&mut ledger, &entry("r4", 1, 1.0), 2),
        Kept::Stored
    );
    answer(&mut ledger, "r2", Answered::Recorded);
    assert_eq!(
        keep_up_to(&mut ledger, &entry("r5", 3, 1.0), 2),
        Kept::Stored
    );
    assert_eq!(row(&ledger, "r1").state, BatchState::Held);
}

#[test]
fn the_oldest_of_each_command_is_the_one_to_send() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    for (run, id) in [("r1", 1), ("r2", 2)] {
        keep(&mut ledger, &entry(run, id, 1.0));
    }
    let mut other = entry("s1", 1, 1.0);
    (other.command, other.record_name) = ("other".into(), "line_b".into());
    keep(&mut ledger, &other);

    assert_eq!(next(&ledger), ["r1", "s1"]);
    answer(&mut ledger, "r1", Answered::Again("busy".into()));
    let waits = row(&ledger, "r1");
    assert_eq!((waits.tries, waits.sent_at_ms), (1, None));
    assert_eq!(waits.reason.as_deref(), Some("busy"));
    answer(&mut ledger, "s1", Answered::Recorded);
    assert_eq!(next(&ledger), ["r1"]);
    // One held makes way.
    answer(&mut ledger, "r1", held(true));
    assert_eq!(next(&ledger), ["r2"]);
    assert!(row(&ledger, "r1").values.is_some());
    assert!(ledger.note_batch_sent(&row(&ledger, "r1"), "try").is_err());
}

#[test]
fn a_mark_from_before_stays_when_a_later_try_recorded_nothing() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    keep(&mut ledger, &entry("r1", 1, 1.0));
    ledger.note_batch_sent(&row(&ledger, "r1"), "one").unwrap();
    let before = row(&ledger, "r1");
    assert!(before.sent_at_ms.is_some());
    ledger.note_batch_sent(&row(&ledger, "r1"), "two").unwrap();
    ledger
        .settle_batch(&before, &Answered::Again("busy".into()))
        .unwrap();
    let kept = row(&ledger, "r1");
    assert_eq!((kept.sent_at_ms, kept.tries), (before.sent_at_ms, 2));
    // The try to look into, not the one that recorded nothing.
    assert_eq!(kept.correlation_id.as_deref(), Some("one"));
}

#[test]
fn one_marked_as_sent_is_held_at_the_next_start() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    keep(&mut ledger, &entry("r1", 1, 1.0));
    keep(&mut ledger, &entry("r2", 2, 1.0));
    ledger.note_batch_sent(&row(&ledger, "r1"), "one").unwrap();
    drop(ledger);
    let ledger = dir.open();
    let held = row(&ledger, "r1");
    assert_eq!(held.state, BatchState::Held);
    assert_eq!(held.reason.as_deref(), Some(BATCH_ANSWER_LOST));
    assert!(held.sent_at_ms.is_some() && held.values.is_some());
    assert_eq!(next(&ledger), ["r2"]);
}

#[test]
fn one_that_may_be_sent_again_waits_with_its_mark() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    let mut kept = entry("r1", 1, 1.0);
    kept.resend = true;
    keep(&mut ledger, &kept);
    ledger.note_batch_sent(&row(&ledger, "r1"), "one").unwrap();
    drop(ledger);
    let mut ledger = dir.open();
    let first = row(&ledger, "r1");
    assert_eq!((first.state, first.sending), (BatchState::Waiting, false));
    assert_eq!(first.reason.as_deref(), Some(BATCH_ANSWER_LOST));
    assert!(first.sent_at_ms.is_some() && first.resend);
    assert_eq!(next(&ledger), ["r1"]);

    ledger.note_batch_sent(&first, "two").unwrap();
    let unsettled = Answered::Unsettled("lost".into());
    ledger.settle_batch(&first, &unsettled).unwrap();
    let again = row(&ledger, "r1");
    assert_eq!((again.state, again.sending), (BatchState::Waiting, false));
    assert_eq!(again.correlation_id.as_deref(), Some("two"));
    assert!(again.sent_at_ms.is_some() && again.values.is_some());
    // Of another version only a user can tell.
    let changed = Answered::Stopped(BATCH_CONTRACT_CHANGED.into());
    ledger.note_batch_sent(&again, "three").unwrap();
    ledger.settle_batch(&again, &changed).unwrap();
    let held = row(&ledger, "r1");
    assert_eq!(held.state, BatchState::Held);
    assert_eq!(held.correlation_id.as_deref(), Some("two"));
}

/// Kept by a server that did not know whether it may be sent again. Every row
/// stays, and none that may have been recorded is sent.
#[test]
fn a_ledger_of_form_5_keeps_its_batches_and_sends_nothing_again() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    for (run, id) in [("r1", 1), ("r2", 2), ("r3", 3), ("r4", 4)] {
        keep(&mut ledger, &entry(run, id, 1.0));
    }
    answer(&mut ledger, "r3", held(false));
    answer(&mut ledger, "r4", Answered::Recorded);
    ledger.note_batch_sent(&row(&ledger, "r1"), "one").unwrap();
    let before = ["r1", "r2", "r3", "r4"].map(|run| row(&ledger, run));
    let conn = ledger.conn().unwrap();
    conn.execute_batch("ALTER TABLE batches DROP COLUMN resend; PRAGMA user_version = 5;")
        .unwrap();
    drop(ledger);
    for _ in 0..2 {
        let ledger = dir.open();
        let sent = row(&ledger, "r1");
        assert_eq!((sent.state, sent.sending), (BatchState::Held, false));
        assert_eq!(sent.reason.as_deref(), Some(BATCH_ANSWER_LOST));
        assert_eq!(sent.values, before[0].values);
        assert_eq!(sent.sent_at_ms, before[0].sent_at_ms);
        for kept in &before[1..] {
            assert_eq!(&row(&ledger, &kept.run_id), kept);
        }
        assert_eq!(next(&ledger), ["r2"]);
        let version: i64 = ledger
            .conn()
            .unwrap()
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        // The server before this one opens up to form 5.
        assert_eq!(version, 6);
    }
}

fn applied(ledger: &mut Ledger, version: &str) {
    applied_with(ledger, version, ["a", "b"]);
}

pub(in crate::automation::ledger) fn applied_with(
    ledger: &mut Ledger,
    version: &str,
    columns: [&str; 2],
) {
    let fit = |column| BatchFit {
        column,
        tag: "i32".into(),
    };
    let target = BatchTarget {
        contract_version: version.into(),
        // As the tests name them.
        resend: version == "v-auto",
        record_name: "line_a".into(),
        batch_id: fit(BatchType::Int32),
        values: vec![fit(BatchType::Float64), fit(BatchType::Float64)],
        done_id: None,
    };
    let targets = BatchTargets::from([("a1".into(), target)]);
    let automations = json!([
        { "id": "a1", "action": {
            "kind": "batchRecord", "command": "batch_log",
            "values": columns.map(|column| json!({ "column": column })),
        } },
    ]);
    ledger
        .append_definition(&NewDefinition {
            hub_id: HUB,
            batch_targets: &targets,
            ..definition(&automations)
        })
        .unwrap();
}

#[test]
fn a_stopped_command_goes_on_when_the_same_version_is_applied_again() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    let changed =
        |ledger: &Ledger, version| ledger.contract_changed(HUB, "batch_log", version).unwrap();
    for (run, id) in [("r0", 0), ("r1", 1), ("r2", 2)] {
        keep(&mut ledger, &entry(run, id, 1.0));
    }
    // One that may have been sent: only a user can tell for the new version.
    ledger.note_batch_sent(&row(&ledger, "r1"), "one").unwrap();
    answer(
        &mut ledger,
        "r0",
        Answered::Stopped(BATCH_CONTRACT_CHANGED.into()),
    );
    let states = ["r0", "r1", "r2"].map(|run| row(&ledger, run).state);
    assert_eq!(
        states,
        [BatchState::Waiting, BatchState::Held, BatchState::Waiting]
    );
    drop(ledger);
    let mut ledger = dir.open();
    assert!(changed(&ledger, "v-1") && !changed(&ledger, "v-2"));
    assert!(next(&ledger).is_empty());

    applied(&mut ledger, "v-2");
    assert!(next(&ledger).is_empty());
    let mut newer = entry("r3", 3, 1.0);
    newer.contract_version = "v-2".into();
    keep(&mut ledger, &newer);
    assert_eq!(next(&ledger), ["r3"]);

    applied(&mut ledger, "v-1");
    assert!(!changed(&ledger, "v-1"));
    assert_eq!(next(&ledger), ["r0", "r3"]);
}

#[test]
fn a_stop_for_the_key_goes_with_the_key_and_refuses_no_new_batch() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    keep(&mut ledger, &entry("r1", 1, 1.0));
    for (reason, cleared) in [(BATCH_KEY_REFUSED[0], true), ("db_schema_changed", false)] {
        answer(&mut ledger, "r1", Answered::Stopped(reason.into()));
        assert!(!ledger.contract_changed(HUB, "batch_log", "v-1").unwrap());
        assert!(next(&ledger).is_empty());
        ledger.clear_key_stops().unwrap();
        assert_eq!(!next(&ledger).is_empty(), cleared, "{reason}");
    }
}

#[test]
fn what_is_not_done_with_is_kept_however_many_runs_follow() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    for (run, id) in [("r1", 1), ("r2", 2), ("r3", 3), ("r4", 4)] {
        keep(&mut ledger, &entry(run, id, 1.0));
    }
    answer(&mut ledger, "r1", Answered::Recorded);
    answer(&mut ledger, "r2", held(false));
    let conn = ledger.conn().unwrap();
    conn.execute_batch("DELETE FROM executions;").unwrap();
    prune_runs(conn, 0).unwrap();
    assert_eq!(ledger.batch("r1").unwrap(), None);
    for run in ["r2", "r3"] {
        assert!(ledger.batch(run).unwrap().is_some());
        assert!(ledger.run_outcome(run).unwrap().is_some());
    }
    // Its values are still known, and those of the open ones stay longer.
    prune_ids(ledger.conn().unwrap(), 1).unwrap();
    let mut asked = |run: &str, id| keep(&mut ledger, &entry(run, id, 2.0));
    assert_eq!(asked("t1", 1), Kept::Stored);
    assert_eq!(asked("t2", 2), Kept::OtherValues);
}

#[test]
fn no_batch_is_kept_that_a_power_failure_may_take_back() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    assert!(ledger.durable);
    drop(ledger);
    // Held in another journal by someone else: it cannot be changed.
    let path = dir.0.join(AUTOMATION_DB);
    let other = Connection::open(path).unwrap();
    let _: String = other
        .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
        .unwrap();
    let _: i64 = other
        .query_row("SELECT COUNT(*) FROM runs", [], |row| row.get(0))
        .unwrap();
    ledger = dir.open();
    assert!(!ledger.durable);
    begin(&mut ledger, "r1");
    let refused = ledger.keep_batch("r1", HUB, &entry("r1", 1, 1.0), None, 9);
    assert_eq!(refused.unwrap_err().code, ErrorCode::RecordFailed);
    drop((ledger, other));
    assert!(dir.open().durable);
}

/// A batch was sent before the PLC was answered: none is sent by itself, and
/// one whose result is not known is for a user.
#[test]
fn of_a_ledger_of_form_2_only_what_is_not_known_is_held() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    applied(&mut ledger, "v-1");
    let rows = [
        ("done", "succeeded", true, BatchState::Recorded),
        ("lost", "uncertain", true, BatchState::Held),
        ("stopped", "running", true, BatchState::Held),
        ("refused", "failed", true, BatchState::NotRecorded),
        ("early", "uncertain", false, BatchState::NotRecorded),
    ];
    for (run, ..) in rows {
        begin(&mut ledger, run);
    }
    drop(ledger);
    let conn = Connection::open(dir.0.join(AUTOMATION_DB)).unwrap();
    conn.execute_batch(
        "DROP TABLE ledger_number; DROP TABLE sending_stops; 
         DROP TABLE batches; DROP TABLE batch_ids; DROP TABLE batch_stops;
         CREATE TABLE batch_halts (automation_id TEXT PRIMARY KEY, revision INTEGER NOT NULL);
         CREATE TABLE batches (
             run_id TEXT PRIMARY KEY, command TEXT NOT NULL, batch_id TEXT NOT NULL,
             column_values TEXT, stored_at_ms INTEGER NOT NULL, sent_at_ms INTEGER,
             contract_version TEXT NOT NULL DEFAULT '', record_name TEXT NOT NULL DEFAULT '');
         PRAGMA user_version = 2;",
    )
    .unwrap();
    for (run, outcome, sent, _) in rows {
        conn.execute("UPDATE runs SET outcome = ?1 WHERE id = ?2", [outcome, run])
            .unwrap();
        conn.execute(
            "INSERT INTO batches VALUES (?1, 'batch_log', '7', \
             '[{\"column\":\"a\",\"value\":1.0}]', 5, ?2, 'v-1', 'line_a')",
            params![run, sent.then_some(6)],
        )
        .unwrap();
    }
    drop(conn);
    for _ in 0..2 {
        let mut ledger = dir.open();
        for (run, .., state) in rows {
            let kept = row(&ledger, run);
            assert_eq!(kept.state, state, "{run}");
            assert_eq!(kept.batch_id, json!(7));
        }
        assert_eq!(row(&ledger, "lost").correlation_id.as_deref(), Some("lost"));
        assert!(next(&ledger).is_empty());
        // The same identity asked again is a batch of its own.
        if ledger.batch("new").unwrap().is_none() {
            assert_eq!(keep(&mut ledger, &entry("new", 7, 1.0)), Kept::Stored);
            answer(&mut ledger, "new", Answered::Recorded);
        }
    }
}

/// One being sent is not known of; the others go on as they were.
#[test]
fn a_ledger_of_form_3_is_brought_up() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    for (run, id) in [("r1", 1), ("r2", 2), ("r3", 3)] {
        keep(&mut ledger, &entry(run, id, 1.0));
    }
    answer(&mut ledger, "r3", held(false));
    ledger.note_batch_sent(&row(&ledger, "r1"), "one").unwrap();
    drop(ledger);
    let conn = Connection::open(dir.0.join(AUTOMATION_DB)).unwrap();
    conn.execute_batch(
        "DROP TABLE ledger_number; DROP TABLE sending_stops; 
         DROP TRIGGER batches_changed; ALTER TABLE batches DROP COLUMN sending; ALTER TABLE batches DROP COLUMN decision;
         ALTER TABLE batches DROP COLUMN decided_by;
         ALTER TABLE batches DROP COLUMN decided_at_ms;
         ALTER TABLE batches DROP COLUMN changes;
         PRAGMA user_version = 3;",
    )
    .unwrap();
    drop(conn);
    for _ in 0..2 {
        let ledger = dir.open();
        let held = row(&ledger, "r1");
        assert_eq!(held.reason.as_deref(), Some(BATCH_ANSWER_LOST));
        assert_eq!((held.state, held.sending), (BatchState::Held, false));
        assert_eq!(row(&ledger, "r3").reason.as_deref(), Some("why"));
        assert_eq!(next(&ledger), ["r2"]);
        let before = row(&ledger, "r2").changes;
        ledger.note_batch_sent(&row(&ledger, "r2"), "two").unwrap();
        assert_eq!(row(&ledger, "r2").changes, before + 1);
        ledger
            .conn()
            .unwrap()
            .execute_batch("UPDATE batches SET sending = 0, sent_at_ms = NULL WHERE run_id = 'r2';")
            .unwrap();
    }
}
