//! The ledger `automation.db` (S10b A2-1): its schema version, the
//! revision, the open executions' changes across a reopen, the starts in
//! the window, the stopped automations and the timers.

use super::*;
use std::path::PathBuf;

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "scada-automation-{}",
            crate::ids::InstanceId::generate()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn open(&self) -> Ledger {
        Ledger::open(&self.0)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

static NO_TARGETS: super::BatchTargets = super::BatchTargets::new();

fn definition(automations: &Value) -> NewDefinition<'_> {
    NewDefinition {
        applied_by: "管理者",
        hub_id: "hub-1",
        project_id: "p1",
        project_digest: "sha256:0",
        automations,
        batch_targets: &NO_TARGETS,
        zero_first: &[],
    }
}

fn run<'a>(id: &'a str, automation: &'a str, at: u64) -> NewRun<'a> {
    NewRun {
        id,
        automation_id: automation,
        automation_name: "処理1",
        revision: 1,
        trigger_value: Some(1.0),
        triggered_at_ms: at,
        correlation_id: id,
    }
}

fn tags(request: &str) -> HandshakeTags {
    HandshakeTags {
        request: request.into(),
        done: format!("{request}.DONE"),
        ng: Some(format!("{request}.NG")),
        error_code: None,
    }
}

#[test]
fn an_unsupported_ledger_is_left_untouched_and_refuses() {
    let dir = Dir::new();
    let conn = Connection::open(dir.0.join(AUTOMATION_DB)).unwrap();
    conn.execute_batch("PRAGMA user_version = 99;").unwrap();
    drop(conn);
    let mut ledger = dir.open();
    assert_eq!(ledger.revision().unwrap_err().code, ErrorCode::RecordFailed);
    let automations = serde_json::json!([]);
    assert_eq!(
        ledger
            .append_definition(&definition(&automations))
            .unwrap_err()
            .code,
        ErrorCode::RecordFailed
    );
    let conn = Connection::open(dir.0.join(AUTOMATION_DB)).unwrap();
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 99);
}

#[test]
fn a_new_ledger_has_this_schema_version() {
    let dir = Dir::new();
    drop(dir.open());
    let conn = Connection::open(dir.0.join(AUTOMATION_DB)).unwrap();
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, SCHEMA_VERSION);
}

#[test]
fn a_ledger_of_form_1_is_brought_up_and_its_requests_must_be_seen_off() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    let old = serde_json::json!([
        { "id": "a", "trigger": { "tag": "OLD" }, "handshake": {} },
    ]);
    let now = serde_json::json!([
        { "id": "a", "trigger": { "tag": "REQ" }, "handshake": {} },
        { "id": "b", "trigger": { "tag": "PLAIN" } },
        { "id": "c", "trigger": { "kind": "timer" } },
    ]);
    ledger.append_definition(&definition(&old)).unwrap();
    ledger.append_definition(&definition(&now)).unwrap();
    ledger
        .insert_run(&run("r1", "b", 1000), RunOutcome::Skipped, None)
        .unwrap();
    drop(ledger);
    let conn = Connection::open(dir.0.join(AUTOMATION_DB)).unwrap();
    conn.execute_batch(
        "DROP TABLE zero_first;
         ALTER TABLE executions DROP COLUMN request_late_at_ms;
         ALTER TABLE executions DROP COLUMN request_fell_at_ms;
         ALTER TABLE executions DROP COLUMN request_lost_at_ms;
         ALTER TABLE executions DROP COLUMN code_accepted;
         ALTER TABLE executions DROP COLUMN put_off;
         ALTER TABLE runs DROP COLUMN request_late_at_ms;
         PRAGMA user_version = 1;",
    )
    .unwrap();
    drop(conn);

    let ledger = dir.open();
    assert_eq!(ledger.revision().unwrap(), 2);
    assert_eq!(ledger.zero_first().unwrap(), ["REQ"]);
    assert_eq!(ledger.runs(10).unwrap()[0].request_late_at_ms, None);
    ledger.clear_zero_first("REQ").unwrap();
    drop(ledger);
    // Once only.
    assert!(dir.open().zero_first().unwrap().is_empty());
}

#[test]
fn the_revision_goes_up_and_survives_a_reopen() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    assert_eq!(ledger.revision().unwrap(), 0);
    assert!(ledger.current().unwrap().is_none());
    let first = serde_json::json!([{ "id": "a" }]);
    let second = serde_json::json!([]);
    assert_eq!(ledger.append_definition(&definition(&first)).unwrap(), 1);
    assert_eq!(ledger.append_definition(&definition(&second)).unwrap(), 2);
    drop(ledger);

    let mut ledger = dir.open();
    assert_eq!(ledger.revision().unwrap(), 2);
    let current = ledger.current().unwrap().unwrap();
    assert_eq!(current.revision, 2);
    assert_eq!(current.automations, second);
    assert_eq!(current.applied_by, "管理者");
    assert_eq!(current.hub_id, "hub-1");
    assert_eq!(ledger.append_definition(&definition(&first)).unwrap(), 3);
}

#[test]
fn a_stopped_ledger_refuses() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    ledger.close();
    assert_eq!(ledger.revision().unwrap_err().code, ErrorCode::RecordFailed);
}

#[test]
fn an_execution_goes_through_its_states_and_each_survives_a_reopen() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    ledger
        .begin_execution(&run("r1", "a1", 1000), "hub-1", &tags("REQ"))
        .unwrap();
    // One open execution per request tag.
    assert_eq!(
        ledger
            .begin_execution(&run("r2", "a1", 1001), "hub-1", &tags("REQ"))
            .unwrap_err()
            .code,
        ErrorCode::InvalidRequest
    );
    let reopen = |ledger: Ledger| {
        drop(ledger);
        dir.open()
    };
    let mut ledger = reopen(ledger);
    let open = ledger.open_execution("REQ").unwrap().unwrap();
    assert_eq!(open.state, ExecutionState::Running);
    assert_eq!(open.result_write, None);
    assert_eq!(open.run_id, "r1");
    assert_eq!(open.tags, tags("REQ"));
    assert_eq!(open.hub_id, "hub-1");
    assert_eq!(ledger.runs(10).unwrap()[0].outcome, RunOutcome::Running);

    // Not before a result.
    assert!(ledger.set_clearing("REQ", "r1").is_err());
    assert!(ledger
        .set_result_write("REQ", "r1", ResultWrite::Sending, None)
        .is_err());
    ledger
        .finish_execution("REQ", "r1", RunOutcome::Failed, 2, Some("札"))
        .unwrap();
    let ledger = reopen(ledger);
    let open = ledger.open_execution("REQ").unwrap().unwrap();
    assert_eq!(open.state, ExecutionState::Ng);
    assert_eq!(open.result_write, Some(ResultWrite::Unsent));

    // unsent → sending → an answer, once.
    assert!(ledger
        .set_result_write("REQ", "r1", ResultWrite::Accepted, None)
        .is_err());
    ledger
        .set_result_write("REQ", "r1", ResultWrite::Sending, None)
        .unwrap();
    let mut ledger = reopen(ledger);
    assert_eq!(
        ledger.open_execution("REQ").unwrap().unwrap().result_write,
        Some(ResultWrite::Sending)
    );
    ledger
        .set_result_write("REQ", "r1", ResultWrite::Unknown, None)
        .unwrap();
    assert!(ledger
        .set_result_write("REQ", "r1", ResultWrite::Accepted, None)
        .is_err());
    assert!(ledger
        .finish_execution("REQ", "r1", RunOutcome::Succeeded, 1, None)
        .is_err());

    // Not closed before clearing.
    assert!(ledger
        .close_execution("REQ", "r1", CloseNote::Cleared)
        .is_err());
    ledger.set_clearing("REQ", "r1").unwrap();
    ledger
        .set_clear_failed("REQ", "r1", "読み直して 1")
        .unwrap();
    let mut ledger = reopen(ledger);
    let open = ledger.open_execution("REQ").unwrap().unwrap();
    assert_eq!(open.state, ExecutionState::ClearFailed);
    assert_eq!(open.result_write, Some(ResultWrite::Unknown));
    assert_eq!(open.reason.as_deref(), Some("読み直して 1"));
    // The administrator's retry.
    ledger.set_clearing("REQ", "r1").unwrap();
    ledger
        .close_execution("REQ", "r1", CloseNote::Cleared)
        .unwrap();
    let ledger = reopen(ledger);
    assert!(ledger.open_execution("REQ").unwrap().is_none());
    assert!(ledger.open_executions().unwrap().is_empty());
    let record = &ledger.runs(10).unwrap()[0];
    assert_eq!(record.close_note, Some(CloseNote::Cleared));
    assert_eq!(record.outcome, RunOutcome::Failed);
    assert_eq!(record.writes, 2);
    assert_eq!(record.reason.as_deref(), Some("札"));
    // Finished once.
    assert!(ledger
        .finish_run("r1", RunOutcome::Succeeded, 0, None)
        .is_err());
}

#[test]
fn an_uncertain_execution_and_a_hub_change() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    ledger
        .begin_execution(&run("r1", "a1", 1000), "hub-1", &tags("A"))
        .unwrap();
    ledger
        .begin_execution(&run("r2", "a2", 1000), "hub-1", &tags("B"))
        .unwrap();
    ledger
        .finish_execution("A", "r1", RunOutcome::Uncertain, 1, Some("write_uncertain"))
        .unwrap();
    assert!(ledger
        .finish_execution("A", "r1", RunOutcome::Uncertain, 1, Some("again"))
        .is_err());
    assert!(ledger
        .finish_execution("A", "r1", RunOutcome::Succeeded, 1, None)
        .is_err());
    ledger.set_clearing("A", "r1").unwrap();
    ledger
        .close_execution("A", "r1", CloseNote::ClearedAfterChange)
        .unwrap();
    // A changed Hub closes from any state.
    ledger
        .close_execution("B", "r2", CloseNote::HubChanged)
        .unwrap();
    drop(ledger);
    let ledger = dir.open();
    assert!(ledger.open_executions().unwrap().is_empty());
    let notes: Vec<_> = ledger
        .runs(10)
        .unwrap()
        .into_iter()
        .map(|r| (r.id, r.close_note))
        .collect();
    assert_eq!(
        notes,
        vec![
            ("r2".to_owned(), Some(CloseNote::HubChanged)),
            ("r1".to_owned(), Some(CloseNote::ClearedAfterChange)),
        ]
    );
}

#[test]
fn the_starts_are_counted_from_the_record_within_60_seconds() {
    let dir = Dir::new();
    let ledger = dir.open();
    let now = 1_000_000;
    for (i, at) in [now - 60_000, now - 59_999, now - 1, now]
        .iter()
        .enumerate()
    {
        let id = format!("r{i}");
        ledger
            .insert_run(&run(&id, "a1", *at), RunOutcome::Running, None)
            .unwrap();
    }
    ledger
        .insert_run(
            &run("s1", "a1", now - 10),
            RunOutcome::Skipped,
            Some("前の実行が終わっていない"),
        )
        .unwrap();
    ledger
        .insert_run(&run("o1", "other", now), RunOutcome::Running, None)
        .unwrap();
    // The row exactly 60 s old is out; the skipped one counts.
    assert_eq!(ledger.starts_within("a1", now).unwrap(), 4);
    drop(ledger);
    // A restart keeps them.
    let ledger = dir.open();
    assert_eq!(ledger.starts_within("a1", now).unwrap(), 4);
    assert_eq!(ledger.starts_within("a1", now + 59_999).unwrap(), 1);
    assert_eq!(ledger.starts_within("other", now).unwrap(), 1);
    let skipped = ledger
        .runs(10)
        .unwrap()
        .into_iter()
        .find(|r| r.id == "s1")
        .unwrap();
    assert_eq!(skipped.outcome, RunOutcome::Skipped);
    assert!(skipped.finished_at_ms.is_some());
}

#[test]
fn a_stopped_automation_stays_stopped_by_id_or_request_across_a_reopen() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    let stopped = StoppedAutomation {
        stop_id: "stop-1".into(),
        automation_id: "a1".into(),
        automation_name: "処理1".into(),
        request_tag: Some("REQ".into()),
        stopped_at_ms: 5000,
        starts: 61,
        stopped_by: None,
    };
    assert_eq!(ledger.stop(&stopped).unwrap(), stopped);
    // Stopping again keeps the first.
    let again = StoppedAutomation {
        stop_id: "stop-2".into(),
        stopped_at_ms: 9000,
        stopped_by: Some("管理者".into()),
        starts: 0,
        ..stopped.clone()
    };
    assert_eq!(ledger.stop(&again).unwrap(), stopped);
    drop(ledger);

    let mut ledger = dir.open();
    assert_eq!(ledger.stopped().unwrap(), vec![stopped.clone()]);
    assert!(ledger.stopped_of("a1", None).unwrap().is_some());
    // The id made again, the same request tag: still stopped.
    assert_eq!(
        ledger.stopped_of("a1-new", Some("REQ")).unwrap(),
        Some(stopped)
    );
    assert!(ledger.stopped_of("a2", Some("OTHER")).unwrap().is_none());
    assert!(ledger.stopped_of("a2", None).unwrap().is_none());
    assert!(ledger.resume("a1-new", Some("REQ")).unwrap().is_some());
    assert!(!ledger.resume("a1", Some("REQ")).unwrap().is_some());
    assert!(ledger.stopped().unwrap().is_empty());
}

#[test]
fn a_stop_of_a_ledger_without_ids_is_given_one_that_stays() {
    let dir = Dir::new();
    drop(dir.open());
    let conn = Connection::open(dir.0.join(AUTOMATION_DB)).unwrap();
    conn.execute_batch(
        "ALTER TABLE stopped DROP COLUMN stop_id;
         INSERT INTO stopped (automation_id, automation_name, stopped_at_ms, starts)
         VALUES ('a1', 'A', 1, 0), ('a2', 'B', 1, 0);",
    )
    .unwrap();
    drop(conn);
    let stopped = dir.open().stopped().unwrap();
    assert_eq!(stopped.len(), 2);
    assert!(!stopped[0].stop_id.is_empty());
    assert_ne!(stopped[0].stop_id, stopped[1].stop_id);
    assert_eq!(dir.open().stopped().unwrap(), stopped);
}

#[test]
fn a_timer_fires_once_per_scheduled_time_across_a_reopen() {
    let dir = Dir::new();
    let ledger = dir.open();
    assert_eq!(ledger.last_timer_fire("t1").unwrap(), None);
    assert!(ledger.record_timer_fire("t1", 10_000).unwrap());
    drop(ledger);
    let ledger = dir.open();
    assert_eq!(ledger.last_timer_fire("t1").unwrap(), Some(10_000));
    // The clock went back: the same or an earlier time does not fire.
    assert!(!ledger.record_timer_fire("t1", 10_000).unwrap());
    assert!(!ledger.record_timer_fire("t1", 9_000).unwrap());
    assert_eq!(ledger.last_timer_fire("t1").unwrap(), Some(10_000));
    assert!(ledger.record_timer_fire("t1", 11_000).unwrap());
    assert_eq!(ledger.last_timer_fire("t1").unwrap(), Some(11_000));
    assert_eq!(ledger.last_timer_fire("t2").unwrap(), None);
}

#[test]
fn a_stale_run_cannot_change_or_close_a_newer_execution_of_the_same_request() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    // Row A (run a) is closed by a Hub change; row B (run b) takes its tag.
    ledger
        .begin_execution(&run("a", "a1", 1000), "hub-1", &tags("REQ"))
        .unwrap();
    ledger
        .close_execution("REQ", "a", CloseNote::HubChanged)
        .unwrap();
    ledger
        .begin_execution(&run("b", "a1", 1001), "hub-2", &tags("REQ"))
        .unwrap();

    let assert_untouched = |ledger: &Ledger, state: ExecutionState, write| {
        let open = ledger.open_execution("REQ").unwrap().unwrap();
        assert_eq!(open.run_id, "b");
        assert_eq!(open.state, state);
        assert_eq!(open.result_write, write);
    };
    let refused = |result: Result<(), ServerError>| {
        assert_eq!(result.unwrap_err().code, ErrorCode::InvalidRequest);
    };

    // running
    refused(ledger.finish_execution("REQ", "a", RunOutcome::Succeeded, 1, None));
    refused(ledger.finish_execution("REQ", "a", RunOutcome::Uncertain, 1, Some("x")));
    refused(ledger.set_clearing("REQ", "a"));
    refused(ledger.close_execution("REQ", "a", CloseNote::HubChanged));
    assert_untouched(&ledger, ExecutionState::Running, None);

    // done / unsent
    ledger
        .finish_execution("REQ", "b", RunOutcome::Succeeded, 1, None)
        .unwrap();
    refused(ledger.set_result_write("REQ", "a", ResultWrite::Sending, None));
    refused(ledger.set_clearing("REQ", "a"));
    assert_untouched(&ledger, ExecutionState::Done, Some(ResultWrite::Unsent));
    ledger
        .set_result_write("REQ", "b", ResultWrite::Sending, None)
        .unwrap();
    refused(ledger.set_result_write("REQ", "a", ResultWrite::Accepted, None));
    assert_untouched(&ledger, ExecutionState::Done, Some(ResultWrite::Sending));
    ledger
        .set_result_write("REQ", "b", ResultWrite::Accepted, None)
        .unwrap();

    // clearing
    ledger.set_clearing("REQ", "b").unwrap();
    refused(ledger.set_clear_failed("REQ", "a", "x"));
    refused(ledger.close_execution("REQ", "a", CloseNote::Cleared));
    refused(ledger.close_execution("REQ", "a", CloseNote::HubChanged));
    assert_untouched(
        &ledger,
        ExecutionState::Clearing,
        Some(ResultWrite::Accepted),
    );

    // clear_failed
    ledger.set_clear_failed("REQ", "b", "y").unwrap();
    refused(ledger.set_clearing("REQ", "a"));
    refused(ledger.close_execution("REQ", "a", CloseNote::HubChanged));
    assert_untouched(
        &ledger,
        ExecutionState::ClearFailed,
        Some(ResultWrite::Accepted),
    );
    assert_eq!(
        ledger
            .open_execution("REQ")
            .unwrap()
            .unwrap()
            .reason
            .as_deref(),
        Some("y")
    );
}

#[test]
fn old_runs_are_deleted_but_for_those_still_needed() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    let ids = |ledger: &Ledger| {
        let mut ids: Vec<String> = ledger.runs(99).unwrap().into_iter().map(|r| r.id).collect();
        ids.reverse();
        ids
    };
    let finished = |ledger: &Ledger, id: &str, automation: &str, outcome| {
        ledger
            .insert_run(&run(id, automation, 1), RunOutcome::Running, None)
            .unwrap();
        ledger.finish_run(id, outcome, 1, None).unwrap();
    };
    ledger
        .insert_run(&run("running", "a", 1), RunOutcome::Running, None)
        .unwrap();
    ledger
        .begin_execution(&run("open", "b", 1), "hub-1", &tags("REQ"))
        .unwrap();
    ledger
        .finish_execution("REQ", "open", RunOutcome::Failed, 0, None)
        .unwrap();
    finished(&ledger, "resolved", "c", RunOutcome::Uncertain);
    finished(&ledger, "success", "c", RunOutcome::Succeeded);
    finished(&ledger, "unresolved", "d", RunOutcome::Uncertain);
    finished(&ledger, "failed", "d", RunOutcome::Failed);
    finished(&ledger, "new-1", "d", RunOutcome::Failed);
    finished(&ledger, "new-2", "d", RunOutcome::Failed);

    prune_runs(ledger.conn().unwrap(), 8).unwrap();
    assert_eq!(ids(&ledger).len(), 8);
    prune_runs(ledger.conn().unwrap(), 2).unwrap();
    let kept = ["running", "open", "success", "unresolved", "new-1", "new-2"];
    assert_eq!(ids(&ledger), kept);
    let unresolved = |id: &str| ledger.unresolved_run(id).unwrap().map(|run| run.id);
    assert_eq!(unresolved("c"), None);
    assert_eq!(unresolved("d").as_deref(), Some("unresolved"));
    ledger
        .finish_run("running", RunOutcome::Succeeded, 1, None)
        .unwrap();
}

#[test]
fn a_batch_is_stored_once_sent_once_and_goes_with_its_run() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    let entry = |run_id: &str| BatchEntry {
        run_id: run_id.into(),
        command: "batch_log".into(),
        contract_version: "v-1".into(),
        record_name: "line_a".into(),
        batch_id: serde_json::json!("12"),
        values: vec![SentValue {
            column: "a".into(),
            value: serde_json::json!(0.1 + 0.2),
        }],
    };
    ledger
        .begin_execution(&run("r1", "a", 1), "hub-1", &tags("REQ"))
        .unwrap();
    assert!(ledger.note_batch_sent("r1").is_err());
    ledger.store_batch(&entry("r1")).unwrap();
    assert!(ledger.store_batch(&entry("r1")).is_err());
    ledger.note_batch_sent("r1").unwrap();
    assert!(ledger.note_batch_sent("r1").is_err());
    drop(ledger);
    let mut ledger = dir.open();
    let row = ledger.batch("r1").unwrap().unwrap();
    assert_eq!(
        (row.contract_version.as_str(), row.record_name.as_str()),
        ("v-1", "line_a")
    );
    // A text stays one, and a number the same.
    assert_eq!(row.batch_id, serde_json::json!("12"));
    assert_eq!(row.values, Some(entry("r1").values));
    assert!(row.sent_at_ms.is_some());
    ledger
        .finish_execution("REQ", "r1", RunOutcome::Failed, 0, Some("db"))
        .unwrap();
    assert!(ledger.batch("r1").unwrap().unwrap().values.is_some());

    // One whose run is not kept any more.
    ledger.store_batch(&entry("gone")).unwrap();
    prune_runs(ledger.conn().unwrap(), 8).unwrap();
    assert_eq!(ledger.batch("gone").unwrap(), None);
    assert!(ledger.batch("r1").unwrap().is_some());
}

#[test]
fn the_record_is_kept_to_its_size_as_runs_come_and_at_the_start() {
    let dir = Dir::new();
    let skipped = |ledger: &Ledger, id: &str| {
        ledger
            .insert_run(&run(id, "a", 1), RunOutcome::Skipped, None)
            .unwrap();
    };
    let next_seq = |ledger: &Ledger, seq: i64| {
        ledger
            .conn()
            .unwrap()
            .execute("UPDATE sqlite_sequence SET seq = ?1 - 1", [seq])
            .unwrap();
    };
    let count = |ledger: &Ledger| ledger.runs(99).unwrap().len();
    let ledger = dir.open();
    skipped(&ledger, "first");
    next_seq(&ledger, RUNS_KEPT + PRUNE_EVERY - 1);
    skipped(&ledger, "before");
    assert_eq!(count(&ledger), 2);
    skipped(&ledger, "hundredth");
    assert_eq!(count(&ledger), 2);

    next_seq(&ledger, 3 * RUNS_KEPT + 1);
    skipped(&ledger, "last");
    assert_eq!(count(&ledger), 3);
    drop(ledger);
    assert_eq!(count(&dir.open()), 1);
}

#[test]
fn the_starts_of_the_last_minute_are_counted_whatever_the_others_add() {
    let dir = Dir::new();
    let ledger = dir.open();
    let now = now_ms();
    let insert = |id: &str, automation: &str, at: u64| {
        ledger
            .insert_run(&run(id, automation, at), RunOutcome::Skipped, None)
            .unwrap();
    };
    insert("old", "a", now - 2 * COUNTED_FOR_MS);
    // Counted only by a timer that fires late, from its scheduled time.
    let scheduled = now - LATEST_MS;
    insert("by-late", "a", scheduled - START_WINDOW_MS + 1_000);
    insert("recent", "a", now);
    insert("ahead", "a", now + 10 * START_WINDOW_MS);
    insert("other-1", "b", now - 2 * COUNTED_FOR_MS);
    insert("other-2", "b", now - 2 * COUNTED_FOR_MS);
    let counted = || [now, scheduled].map(|at| ledger.starts_within("a", at).unwrap());
    assert_eq!(counted(), [2, 3]);
    prune_runs(ledger.conn().unwrap(), 1).unwrap();
    assert_eq!(counted(), [2, 3]);
    let ids: Vec<String> = ledger.runs(99).unwrap().into_iter().map(|r| r.id).collect();
    assert_eq!(ids, ["other-2", "ahead", "recent", "by-late"]);
}

#[test]
fn a_record_that_cannot_be_shortened_is_still_used() {
    let dir = Dir::new();
    let ledger = dir.open();
    let insert =
        |ledger: &Ledger, id: &str| ledger.insert_run(&run(id, "a", 1), RunOutcome::Skipped, None);
    insert(&ledger, "first").unwrap();
    ledger
        .conn()
        .unwrap()
        .execute_batch(
            "UPDATE sqlite_sequence SET seq = 200000 - 1;
             CREATE TRIGGER keep BEFORE DELETE ON runs BEGIN SELECT RAISE(ABORT, 'no'); END;",
        )
        .unwrap();
    insert(&ledger, "hundredth").unwrap();
    assert!(prune_runs(ledger.conn().unwrap(), RUNS_KEPT).is_err());
    drop(ledger);
    let ledger = dir.open();
    assert_eq!(ledger.runs(99).unwrap().len(), 2);
    insert(&ledger, "after").unwrap();
}

/// The refusal is kept when its run is not, and only for its revision.
#[test]
fn a_changed_command_is_known_after_its_run_is_deleted() {
    let dir = Dir::new();
    let mut ledger = dir.open();
    ledger
        .begin_execution(&run("r1", "a", 1), "hub-1", &tags("REQ"))
        .unwrap();
    let revision = run("r1", "a", 1).revision;
    assert!(!ledger.contract_changed("a", revision).unwrap());
    let reason = Some(BATCH_CONTRACT_CHANGED);
    ledger
        .finish_execution("REQ", "r1", RunOutcome::Failed, 0, reason)
        .unwrap();
    ledger
        .conn()
        .unwrap()
        .execute_batch("DELETE FROM executions;")
        .unwrap();
    // Another automation goes on.
    for i in 0..20 {
        let id = format!("other{i}");
        ledger
            .insert_run(&run(&id, "b", 2), RunOutcome::Succeeded, None)
            .unwrap();
    }
    prune_runs(ledger.conn().unwrap(), 8).unwrap();
    assert_eq!(ledger.run_outcome("r1").unwrap(), None);
    drop(ledger);
    let ledger = dir.open();
    assert!(ledger.contract_changed("a", revision).unwrap());
    assert!(!ledger.contract_changed("a", revision + 1).unwrap());
    assert!(!ledger.contract_changed("b", revision).unwrap());
}
