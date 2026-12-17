use std::time::Duration;

use banto_tagclient::ErrorKind;
use serde_json::json;

use super::*;

fn temp_file() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("operation-db-{}%-data", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("operations.db")
}

fn request(slot: &str) -> RequestRecord {
    RequestRecord {
        requested_at_ms: 1_000,
        user: "未ログイン".into(),
        phase: "setup".into(),
        hub_id: Some("0b9f3c1e-7a2d-4e5f-8a6b-1c2d3e4f5a6b".into()),
        hub_generation: Some(1),
        project_id: "4f6c1b0e-6d0e-4b8a-9f00-000000000001".into(),
        project_digest: "a".repeat(64),
        screen_id: "main".into(),
        object_id: "pump1".into(),
        equipment_id: "eq-1".into(),
        equipment_code: Some("P-101".into()),
        slot: slot.into(),
        tag: Some("Line1.P101.Command".into()),
        value: json!(true),
    }
}

/// A log whose record points at a write key (in memory only), as the
/// terminal that runs the server has: its answers move the write state.
fn keyed(db: OperationDb) -> OperationLog {
    let log = OperationLog::new(db);
    {
        let mut in_flight = log.in_flight.lock().unwrap();
        if in_flight.key.is_none() {
            in_flight.key = Some(key_ref("k0"));
        }
    }
    log
}

fn finish(outcome: Outcome, at: i64) -> Finish {
    Finish {
        outcome,
        reason: None,
        audit_id: None,
        finished_at_ms: at,
    }
}

async fn fail_updates(db: &OperationDb, fail: bool) {
    let sql = if fail {
        "CREATE TRIGGER fail_update BEFORE UPDATE ON operation BEGIN SELECT RAISE(ABORT, 'disk full'); END"
    } else {
        "DROP TRIGGER fail_update"
    };
    sqlx::query(sql).execute(&db.pool).await.unwrap();
}

async fn fail_inserts(db: &OperationDb, fail: bool) {
    let sql = if fail {
        "CREATE TRIGGER fail_insert BEFORE INSERT ON operation BEGIN SELECT RAISE(ABORT, 'disk full'); END"
    } else {
        "DROP TRIGGER fail_insert"
    };
    sqlx::query(sql).execute(&db.pool).await.unwrap();
}

#[test]
fn write_errors_map_to_the_design_outcomes() {
    use ErrorKind::*;
    for kind in [
        Unauthorized,
        WriteForbidden,
        WriteUnavailable,
        Transport,
        InvalidEndpoint,
        InvalidWriteOptions,
        InvalidTagSelection,
        // Refused before sending (404・409・422・429・501).
        WriteRejected,
    ] {
        assert_eq!(classify_write_error(kind), Outcome::NotSent, "{kind:?}");
    }
    assert_eq!(classify_write_error(KeyTripped), Outcome::Stopped);
    // 502 `write_failed`: not effected, but whether it was sent is not known,
    // so never "not sent".
    assert_eq!(classify_write_error(WriteFailed), Outcome::Failed);
    // Time-outs, cuts and any kind the table does not name: the operator
    // checks the current value.
    for kind in [WriteUncertain, ProtocolError, KeyRevoked, Stopped] {
        assert_eq!(classify_write_error(kind), Outcome::Uncertain, "{kind:?}");
    }
}

#[tokio::test]
async fn a_row_is_pending_until_finished_once() {
    let file = temp_file();
    let (db, recovered) = OperationDb::open(&file, 0).await.unwrap();
    assert_eq!(recovered, 0);
    let request = request("command");
    db.insert_pending("row-1", &request).await.unwrap();
    let row = db.row("row-1").await.unwrap().unwrap();
    assert_eq!(row.request, request);
    assert_eq!(row.repeat_count, 1);
    assert_eq!(row.finish, None);

    let done = Finish {
        outcome: Outcome::Ok,
        reason: None,
        audit_id: Some(42),
        finished_at_ms: 1_200,
    };
    db.finish("row-1", &done).await.unwrap();
    assert_eq!(db.row("row-1").await.unwrap().unwrap().finish, Some(done));
    // An outcome is written once.
    assert!(matches!(
        db.finish("row-1", &finish(Outcome::Failed, 1_300)).await,
        Err(OperationDbError::InvalidRow)
    ));
    assert!(matches!(
        db.finish("missing", &finish(Outcome::Ok, 1_300)).await,
        Err(OperationDbError::InvalidRow)
    ));
    db.close().await;
}

#[tokio::test]
async fn reopening_finishes_rows_an_earlier_process_left_pending() {
    let file = temp_file();
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    db.insert_pending("lost", &request("command"))
        .await
        .unwrap();
    db.insert_finished("kept", &request("command"), &finish(Outcome::Ok, 1_100))
        .await
        .unwrap();
    db.close().await;

    let (db, recovered) = OperationDb::open(&file, 9_000).await.unwrap();
    assert_eq!(recovered, 1);
    assert_eq!(
        db.row("lost").await.unwrap().unwrap().finish,
        Some(Finish {
            outcome: Outcome::Uncertain,
            reason: Some(INTERRUPTED.into()),
            audit_id: None,
            finished_at_ms: 9_000,
        })
    );
    assert_eq!(
        db.row("kept").await.unwrap().unwrap().finish,
        Some(finish(Outcome::Ok, 1_100))
    );
    db.close().await;
}

#[tokio::test]
async fn a_file_of_another_format_is_refused_without_changing_it() {
    // A file of a later format, and a foreign SQLite file without our
    // version, both in rollback-journal mode.
    for setup in ["PRAGMA user_version = 10", "CREATE TABLE foreign_data (x)"] {
        let file = temp_file();
        let mut connection = <sqlx::sqlite::SqliteConnection as sqlx::Connection>::connect_with(
            &SqliteConnectOptions::new()
                .filename(&file)
                .create_if_missing(true)
                .journal_mode(sqlx::sqlite::SqliteJournalMode::Delete),
        )
        .await
        .unwrap();
        sqlx::raw_sql(setup).execute(&mut connection).await.unwrap();
        sqlx::Connection::close(connection).await.unwrap();

        assert!(
            matches!(
                OperationDb::open(&file, 0).await,
                Err(OperationDbError::UnsupportedFormat)
            ),
            "{setup}"
        );
        // The refused file keeps its journal mode (WAL would be persistent).
        let mut connection = <sqlx::sqlite::SqliteConnection as sqlx::Connection>::connect_with(
            &SqliteConnectOptions::new().filename(&file).read_only(true),
        )
        .await
        .unwrap();
        let mode: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&mut connection)
            .await
            .unwrap();
        assert_eq!(mode, "delete", "{setup}");
        sqlx::Connection::close(connection).await.unwrap();
    }
}

#[tokio::test]
async fn an_accepted_file_is_in_wal_mode() {
    let (db, _) = OperationDb::open(&temp_file(), 0).await.unwrap();
    let mode: String = sqlx::query_scalar("PRAGMA journal_mode")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(mode, "wal");
    db.close().await;
}

#[tokio::test]
async fn a_row_finished_between_the_read_and_the_lock_reads_as_finished() {
    let (db, _) = OperationDb::open(&temp_file(), 0).await.unwrap();
    let log = keyed(db);
    let other = request("speedSp");
    let request = request("command");

    // `latest` reads the row while it is pending; `complete` then writes the
    // outcome and frees the send slot before `latest` takes the lock.
    let id = log.begin(&request, Duration::ZERO).await.unwrap();
    let stale = log
        .db()
        .latest(&request.project_id, "eq-1", "command")
        .await
        .unwrap()
        .unwrap();
    assert!(stale.finish.is_none());
    log.complete(&id, finish(Outcome::Ok, 1_300)).await.unwrap();
    let (row, state) = log.resolve(stale).await.unwrap();
    assert_eq!(state, RecordState::Finished(finish(Outcome::Ok, 1_300)));
    assert_eq!(row.finish, Some(finish(Outcome::Ok, 1_300)));

    // The same when a kept outcome is rewritten between the read and the lock.
    let id = log.begin(&request, Duration::ZERO).await.unwrap();
    fail_updates(log.db(), true).await;
    assert!(log
        .complete(&id, finish(Outcome::Failed, 1_400))
        .await
        .is_err());
    let stale = log
        .db()
        .latest(&request.project_id, "eq-1", "command")
        .await
        .unwrap()
        .unwrap();
    fail_updates(log.db(), false).await;
    log.refuse(&other, "too_soon", 1_500).await.unwrap();
    let (_, state) = log.resolve(stale).await.unwrap();
    assert_eq!(state, RecordState::Finished(finish(Outcome::Failed, 1_400)));
    log.close().await;
}

#[tokio::test]
async fn latest_is_the_newest_row_of_the_slot() {
    let file = temp_file();
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = keyed(db);
    assert!(log.latest("p", "eq-1", "command").await.unwrap().is_none());

    let command = request("command");
    log.refuse(&command, "phase_unavailable", 1_010)
        .await
        .unwrap();
    let mut other = request("speedSp");
    other.value = json!({"value": 12.5, "input": "12.5"});
    log.refuse(&other, "out_of_range", 1_020).await.unwrap();

    let (row, state) = log
        .latest(&command.project_id, "eq-1", "command")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.request.slot, "command");
    assert_eq!(
        state,
        RecordState::Finished(Finish {
            outcome: Outcome::Refused,
            reason: Some("phase_unavailable".into()),
            audit_id: None,
            finished_at_ms: 1_010,
        })
    );
    let (row, _) = log
        .latest(&command.project_id, "eq-1", "speedSp")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.request.value, json!({"value": 12.5, "input": "12.5"}));
    // Another Project with the same ids has its own rows.
    assert!(log
        .latest("other", "eq-1", "command")
        .await
        .unwrap()
        .is_none());
    log.close().await;
}

#[tokio::test]
async fn one_write_is_in_flight_per_terminal() {
    let (db, _) = OperationDb::open(&temp_file(), 0).await.unwrap();
    let log = keyed(db);
    let request = request("command");
    let id = log.begin(&request, Duration::ZERO).await.unwrap();
    assert_eq!(id.len(), 36);
    let (_, state) = log
        .latest(&request.project_id, "eq-1", "command")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(state, RecordState::Sending);
    assert!(matches!(
        log.begin(&request, Duration::ZERO).await,
        Err(BeginError::Busy)
    ));

    log.complete(&id, finish(Outcome::Uncertain, 1_500))
        .await
        .unwrap();
    let (_, state) = log
        .latest(&request.project_id, "eq-1", "command")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        state,
        RecordState::Finished(finish(Outcome::Uncertain, 1_500))
    );
    // The slot is free again.
    let next = log.begin(&request, Duration::ZERO).await.unwrap();
    assert_ne!(next, id);
    log.close().await;
}

#[tokio::test]
async fn nothing_is_sent_when_the_pending_row_cannot_be_written() {
    let (db, _) = OperationDb::open(&temp_file(), 0).await.unwrap();
    fail_inserts(&db, true).await;
    let log = keyed(db);
    let request = request("command");
    assert!(matches!(
        log.begin(&request, Duration::ZERO).await,
        Err(BeginError::Record(_))
    ));
    // The send slot was released.
    fail_inserts(log.db(), false).await;
    log.begin(&request, Duration::ZERO).await.unwrap();
    log.close().await;
}

#[tokio::test]
async fn an_outcome_that_could_not_be_written_is_shown_and_rewritten_later() {
    let file = temp_file();
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = keyed(db);
    let request = request("command");
    let id = log.begin(&request, Duration::ZERO).await.unwrap();

    fail_updates(log.db(), true).await;
    let sent = Finish {
        outcome: Outcome::Ok,
        reason: None,
        audit_id: Some(7),
        finished_at_ms: 1_400,
    };
    assert!(log.complete(&id, sent.clone()).await.is_err());
    // Not "sending" any more: the send ended and the process has its outcome.
    let (row, state) = log
        .latest(&request.project_id, "eq-1", "command")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.id, id);
    assert_eq!(
        state,
        RecordState::Unrecorded {
            finish: Some(sent.clone())
        }
    );
    // A write while the DB still fails keeps it for a later try.
    let other = log.refuse(&request, "too_soon", 1_450).await.unwrap();
    assert!(log.db().row(&id).await.unwrap().unwrap().finish.is_none());

    // The next successful write rewrites the row; the request is never re-sent.
    fail_updates(log.db(), false).await;
    log.refuse(&request, "too_soon", 1_500).await.unwrap();
    assert_eq!(log.db().row(&id).await.unwrap().unwrap().finish, Some(sent));
    assert!(log.db().row(&other).await.unwrap().is_some());
    log.close().await;
}

#[tokio::test]
async fn a_completion_that_is_written_also_rewrites_an_earlier_unrecorded_outcome() {
    let (db, _) = OperationDb::open(&temp_file(), 0).await.unwrap();
    let log = keyed(db);
    let request = request("command");
    let first = log.begin(&request, Duration::ZERO).await.unwrap();
    fail_updates(log.db(), true).await;
    let kept = Finish {
        outcome: Outcome::Ok,
        reason: None,
        audit_id: Some(9),
        finished_at_ms: 1_400,
    };
    assert!(log.complete(&first, kept.clone()).await.is_err());
    // The next request starts while updates still fail (its INSERT works).
    let second = log.begin(&request, Duration::ZERO).await.unwrap();
    assert!(log
        .db()
        .row(&first)
        .await
        .unwrap()
        .unwrap()
        .finish
        .is_none());

    // The DB recovers before the second completes: its write rewrites the
    // first too, so ending the process now would not lose it.
    fail_updates(log.db(), false).await;
    log.complete(&second, finish(Outcome::Failed, 1_600))
        .await
        .unwrap();
    assert_eq!(
        log.db().row(&first).await.unwrap().unwrap().finish,
        Some(kept)
    );
    log.close().await;
}

#[tokio::test]
async fn a_pending_row_of_an_earlier_process_reads_as_unrecorded_without_outcome() {
    let (db, _) = OperationDb::open(&temp_file(), 0).await.unwrap();
    // A row no in-process state knows of (left by a process whose recovery
    // has not run on this file).
    let request = request("command");
    db.insert_pending("old", &request).await.unwrap();
    let log = keyed(db);
    let (_, state) = log
        .latest(&request.project_id, "eq-1", "command")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(state, RecordState::Unrecorded { finish: None });
    log.close().await;
}

#[tokio::test]
async fn a_dropped_begin_frees_the_send_slot() {
    let (db, _) = OperationDb::open(&temp_file(), 0).await.unwrap();
    let log = keyed(db);
    let request = request("command");
    {
        let mut begin = Box::pin(log.begin(&request, Duration::ZERO));
        // Hold the pool's only connection, so the INSERT surely waits.
        let held = log.db().pool.acquire().await.unwrap();
        let first = futures_util::poll!(begin.as_mut());
        assert!(first.is_pending());
        assert!(log.in_flight.lock().unwrap().sending.is_some());
        drop(begin);
        drop(held);
    }
    assert!(log.in_flight.lock().unwrap().sending.is_none());
    log.begin(&request, Duration::ZERO).await.unwrap();
    log.close().await;
}

#[tokio::test]
async fn identical_refusals_of_a_slot_are_one_row_for_a_minute() {
    let file = temp_file();
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = keyed(db);
    let mut first = request("command");
    let id = log.refuse(&first, "write_stopped", 1_010).await.unwrap();
    let mut again = first.clone();
    again.requested_at_ms = 1_000 + FOLD_WINDOW_MS - 1;
    assert_eq!(
        log.refuse(&again, "write_stopped", 61_000).await.unwrap(),
        id
    );
    let row = log.db().row(&id).await.unwrap().unwrap();
    assert_eq!(row.repeat_count, 2);
    // The first request's time stays; the end is the last refusal's.
    assert_eq!(row.request.requested_at_ms, 1_000);
    assert_eq!(row.finish.unwrap().finished_at_ms, 61_000);
    // A minute after the row's first request: a new row.
    again.requested_at_ms = 1_000 + FOLD_WINDOW_MS;
    let next = log.refuse(&again, "write_stopped", 61_010).await.unwrap();
    assert_ne!(next, id);
    assert_eq!(log.db().row(&next).await.unwrap().unwrap().repeat_count, 1);
    // A clock that went back does not fold into a later row.
    first.requested_at_ms = 900;
    assert_ne!(
        log.refuse(&first, "write_stopped", 61_020).await.unwrap(),
        next
    );
    log.close().await;
}

#[tokio::test]
async fn a_clock_that_went_back_inside_the_window_starts_a_new_row() {
    let file = temp_file();
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = keyed(db);
    let mut refusal = request("command");
    refusal.requested_at_ms = 1_000;
    let id = log.refuse(&refusal, "write_stopped", 1_000).await.unwrap();
    refusal.requested_at_ms = 20_000;
    assert_eq!(
        log.refuse(&refusal, "write_stopped", 20_000).await.unwrap(),
        id
    );
    // Back to 15 s: after the row's first request, but before its end.
    refusal.requested_at_ms = 15_000;
    let back = log.refuse(&refusal, "write_stopped", 15_000).await.unwrap();
    assert_ne!(back, id);
    let row = log.db().row(&id).await.unwrap().unwrap();
    assert_eq!(row.repeat_count, 2);
    assert_eq!(row.finish.unwrap().finished_at_ms, 20_000);
    // The same end as the row's still folds.
    assert_eq!(
        log.refuse(&refusal, "write_stopped", 15_000).await.unwrap(),
        back
    );
    log.close().await;
}

/// One field of a request changed.
type Change = fn(&mut RequestRecord);

#[tokio::test]
async fn a_refusal_that_differs_in_any_field_is_its_own_row() {
    let file = temp_file();
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = keyed(db);
    let base = request("command");
    let changes: Vec<(&str, Change)> = vec![
        ("user", |r| r.user = "operator".into()),
        ("phase", |r| r.phase = "operational".into()),
        ("hub_id", |r| r.hub_id = None),
        ("hub_generation", |r| r.hub_generation = Some(2)),
        ("project_digest", |r| r.project_digest = "b".repeat(64)),
        ("screen_id", |r| r.screen_id = "sub".into()),
        ("object_id", |r| r.object_id = "pump2".into()),
        ("equipment_code", |r| r.equipment_code = None),
        ("tag", |r| r.tag = None),
        ("value", |r| r.value = json!(false)),
    ];
    for (field, change) in changes {
        let id = log.refuse(&base, "too_soon", 1_010).await.unwrap();
        let mut other = base.clone();
        change(&mut other);
        assert_ne!(
            log.refuse(&other, "too_soon", 1_020).await.unwrap(),
            id,
            "{field}"
        );
    }
    // The reason, and the typed text of an input with the same value.
    let id = log.refuse(&base, "too_soon", 1_030).await.unwrap();
    assert_ne!(log.refuse(&base, "write_stopped", 1_040).await.unwrap(), id);
    let mut typed = request("speedSp");
    typed.value = json!({"value": 12.5, "input": "12.5"});
    let id = log.refuse(&typed, "too_soon", 1_050).await.unwrap();
    typed.value = json!({"value": 12.5, "input": "12.50"});
    assert_ne!(log.refuse(&typed, "too_soon", 1_060).await.unwrap(), id);
    log.close().await;
}

#[tokio::test]
async fn only_the_newest_row_of_the_slot_is_folded_into() {
    let file = temp_file();
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = keyed(db);
    let run = request("command");
    let mut stop = run.clone();
    stop.value = json!(false);
    // Another slot in between does not matter.
    let id = log.refuse(&run, "write_stopped", 1_010).await.unwrap();
    log.refuse(&request("speedSp"), "write_stopped", 1_020)
        .await
        .unwrap();
    assert_eq!(log.refuse(&run, "write_stopped", 1_030).await.unwrap(), id);
    // 「運転」, 「停止」, 「運転」: three rows, so the slot's last row is the
    // last request.
    log.refuse(&stop, "write_stopped", 1_040).await.unwrap();
    let last = log.refuse(&run, "write_stopped", 1_050).await.unwrap();
    assert_ne!(last, id);
    // A sent request is never folded into.
    let sent = log.begin(&run, Duration::ZERO).await.unwrap();
    log.complete(&sent, finish(Outcome::Ok, 1_060))
        .await
        .unwrap();
    assert_ne!(
        log.refuse(&run, "write_stopped", 1_070).await.unwrap(),
        sent
    );
    log.close().await;
}

#[tokio::test]
async fn a_fold_that_cannot_be_written_is_an_error() {
    let file = temp_file();
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = keyed(db);
    let run = request("command");
    let id = log.refuse(&run, "too_soon", 1_010).await.unwrap();
    fail_updates(log.db(), true).await;
    assert!(log.refuse(&run, "too_soon", 1_020).await.is_err());
    fail_updates(log.db(), false).await;
    assert_eq!(log.db().row(&id).await.unwrap().unwrap().repeat_count, 1);
    log.close().await;
}

fn key_ref(id: &str) -> KeyRef {
    KeyRef {
        endpoint: "http://127.0.0.1:8722".into(),
        id: id.into(),
    }
}

fn hub_error(outcome: Outcome, kind: ErrorKind, at: i64) -> Finish {
    Finish {
        outcome,
        reason: Some(kind.as_str().into()),
        audit_id: None,
        finished_at_ms: at,
    }
}

#[tokio::test]
async fn a_tripped_key_stops_the_terminal_across_restarts_until_resumed() {
    let file = temp_file();
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = keyed(db);
    assert_eq!(log.write_status(), WriteStatus::default());
    let request = request("command");
    let id = log.begin(&request, Duration::ZERO).await.unwrap();
    log.complete(
        &id,
        hub_error(Outcome::Stopped, ErrorKind::KeyTripped, 2_000),
    )
    .await
    .unwrap();
    let stopped = WriteStatus {
        state: WriteState::Stopped,
        changed_at_ms: Some(2_000),
    };
    assert_eq!(log.write_status(), stopped);
    assert_eq!(log.gate(Duration::ZERO), Err(Gate::Stopped));
    assert!(matches!(
        log.begin(&request, Duration::ZERO).await,
        Err(BeginError::Gate(Gate::Stopped))
    ));
    log.close().await;

    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = keyed(db);
    assert_eq!(log.write_status(), stopped);
    assert!(log.resume(3_000).await.unwrap());
    assert_eq!(log.gate(Duration::ZERO), Ok(()));
    // Resuming a ready terminal changes nothing.
    assert!(!log.resume(3_100).await.unwrap());
    log.close().await;

    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = keyed(db);
    assert_eq!(
        log.write_status(),
        WriteStatus {
            state: WriteState::Ready,
            changed_at_ms: Some(3_000),
        }
    );
    log.close().await;
}

#[tokio::test]
async fn a_refused_key_is_cleared_only_by_registering_it_again() {
    let file = temp_file();
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = keyed(db);
    let request = request("command");
    let id = log.begin(&request, Duration::ZERO).await.unwrap();
    log.complete(
        &id,
        hub_error(Outcome::NotSent, ErrorKind::Unauthorized, 2_000),
    )
    .await
    .unwrap();
    assert_eq!(log.gate(Duration::ZERO), Err(Gate::KeyInvalid));
    assert!(!log.resume(2_100).await.unwrap());
    assert_eq!(log.write_status().state, WriteState::KeyInvalid);
    log.key_registered(2_200, &key_ref("k1")).await.unwrap();
    assert_eq!(log.gate(Duration::ZERO), Ok(()));
    // Other outcomes leave the state alone.
    for finish in [
        finish(Outcome::Ok, 2_300),
        hub_error(Outcome::NotSent, ErrorKind::WriteForbidden, 2_400),
        hub_error(Outcome::Uncertain, ErrorKind::WriteUncertain, 2_500),
    ] {
        let id = log.begin(&request, Duration::ZERO).await.unwrap();
        log.complete(&id, finish).await.unwrap();
        assert_eq!(log.write_status().state, WriteState::Ready);
    }
    log.close().await;
}

#[tokio::test]
async fn a_state_that_could_not_be_saved_holds_and_is_saved_later() {
    let file = temp_file();
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = keyed(db);
    let request = request("command");
    let id = log.begin(&request, Duration::ZERO).await.unwrap();
    log.db()
        .execute_for_test(
            "CREATE TRIGGER fail_state BEFORE INSERT ON terminal_write BEGIN SELECT RAISE(ABORT, 'disk full'); END",
        )
        .await;
    // The row and the state are one transaction: neither is written.
    let tripped = hub_error(Outcome::Stopped, ErrorKind::KeyTripped, 2_000);
    assert!(log.complete(&id, tripped.clone()).await.is_err());
    assert!(log.db().row(&id).await.unwrap().unwrap().finish.is_none());
    // The state holds in this process; the slot is free.
    assert_eq!(log.gate(Duration::ZERO), Err(Gate::Stopped));
    assert!(!log.is_sending());
    // The record takes writes but the state still fails: the trip's row
    // stays pending, so a restart never reads it with `ready`.
    log.refuse(&request, "write_stopped", 2_050).await.unwrap();
    assert!(log.db().row(&id).await.unwrap().unwrap().finish.is_none());
    log.db().execute_for_test("DROP TRIGGER fail_state").await;
    // The next write the DB takes saves both.
    log.refuse(&request, "write_stopped", 2_100).await.unwrap();
    assert_eq!(
        log.db().row(&id).await.unwrap().unwrap().finish,
        Some(tripped)
    );
    log.close().await;
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    assert_eq!(keyed(db).write_status().state, WriteState::Stopped);
}

#[tokio::test]
async fn a_process_that_ends_after_a_trip_restarts_stopped() {
    // The outcome and the state commit together: a process killed right
    // after `complete` (no close) never restarts `ready` with the trip in
    // the record. Both moving outcomes.
    for (outcome, kind, state) in [
        (Outcome::Stopped, ErrorKind::KeyTripped, WriteState::Stopped),
        (
            Outcome::NotSent,
            ErrorKind::Unauthorized,
            WriteState::KeyInvalid,
        ),
    ] {
        let file = temp_file();
        let (db, _) = OperationDb::open(&file, 0).await.unwrap();
        let log = keyed(db);
        let request = request("command");
        let id = log.begin(&request, Duration::ZERO).await.unwrap();
        log.complete(&id, hub_error(outcome, kind, 2_000))
            .await
            .unwrap();
        drop(log);

        let (db, recovered) = OperationDb::open(&file, 0).await.unwrap();
        assert_eq!(recovered, 0, "{state:?}");
        let log = keyed(db);
        assert_eq!(log.write_status().state, state);
        let finish = log.db().row(&id).await.unwrap().unwrap().finish.unwrap();
        assert_eq!(finish.outcome, outcome);
        log.close().await;
    }
}

#[tokio::test]
async fn sends_keep_the_minimum_interval() {
    let file = temp_file();
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = keyed(db);
    let request = request("command");
    let interval = Duration::from_millis(300);
    let id = log.begin(&request, interval).await.unwrap();
    log.complete(&id, finish(Outcome::Ok, 2_000)).await.unwrap();
    assert_eq!(log.gate(interval), Err(Gate::TooSoon));
    assert!(matches!(
        log.begin(&request, interval).await,
        Err(BeginError::Gate(Gate::TooSoon))
    ));
    // The refused begin took no slot and did not move the interval.
    assert!(!log.is_sending());
    assert_eq!(log.gate(Duration::ZERO), Ok(()));
    tokio::time::sleep(interval + Duration::from_millis(100)).await;
    assert_eq!(log.gate(interval), Ok(()));
    log.begin(&request, interval).await.unwrap();
    log.close().await;
}

#[tokio::test]
async fn a_format_1_file_gets_the_write_state_and_keeps_its_rows() {
    let file = temp_file();
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = keyed(db);
    let id = log
        .refuse(&request("command"), "too_soon", 1_010)
        .await
        .unwrap();
    log.db()
        .execute_for_test(
            "DROP TABLE terminal_write; DROP TABLE terminal_settings; PRAGMA user_version = 1;",
        )
        .await;
    log.close().await;

    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(version, 9);
    let log = OperationLog::new(db);
    assert_eq!(log.write_status(), WriteStatus::default());
    assert_eq!(log.key_endpoint(), None);
    assert!(log.db().row(&id).await.unwrap().is_some());
    log.close().await;
}

#[tokio::test]
async fn a_format_2_file_gets_the_key_endpoint_and_keeps_its_state() {
    let file = temp_file();
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = keyed(db);
    let request = request("command");
    let id = log.begin(&request, Duration::ZERO).await.unwrap();
    log.complete(
        &id,
        hub_error(Outcome::Stopped, ErrorKind::KeyTripped, 2_000),
    )
    .await
    .unwrap();
    // Back to format 2: the table without `key_endpoint`.
    log.db()
        .execute_for_test(
            "ALTER TABLE terminal_write DROP COLUMN key_endpoint; ALTER TABLE terminal_write DROP COLUMN key_id; DROP TABLE terminal_settings; PRAGMA user_version = 2;",
        )
        .await;
    log.close().await;

    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = OperationLog::new(db);
    assert_eq!(log.write_status().state, WriteState::Stopped);
    assert_eq!(log.key_endpoint(), None);
    log.key_registered(3_000, &key_ref("k1")).await.unwrap();
    log.close().await;
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = keyed(db);
    assert_eq!(log.key(), Some(key_ref("k1")));
    assert_eq!(log.write_status().state, WriteState::Ready);
    log.close().await;
}

#[tokio::test]
async fn a_deleted_key_keeps_the_state_and_drops_the_endpoint() {
    let file = temp_file();
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = keyed(db);
    log.key_registered(1_000, &key_ref("k1")).await.unwrap();
    let request = request("command");
    let id = log.begin(&request, Duration::ZERO).await.unwrap();
    log.complete(
        &id,
        hub_error(Outcome::Stopped, ErrorKind::KeyTripped, 2_000),
    )
    .await
    .unwrap();
    // A trip keeps the key's endpoint.
    assert_eq!(log.key_endpoint().as_deref(), Some("http://127.0.0.1:8722"));
    assert_eq!(
        log.key_deleted(0, false).await.unwrap(),
        Some(key_ref("k1"))
    );
    assert_eq!(log.key_endpoint(), None);
    log.close().await;
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = OperationLog::new(db);
    assert_eq!(log.key_endpoint(), None);
    assert_eq!(log.write_status().state, WriteState::Stopped);
    log.close().await;
}

#[tokio::test]
async fn a_late_trip_of_the_previous_key_leaves_the_new_key_ready() {
    // #320 review: a key registered again while a write with the previous
    // key is in flight; the previous key's trip (or 401) comes back late.
    let file = temp_file();
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = OperationLog::new(db);
    let cases = [
        (Outcome::Stopped, ErrorKind::KeyTripped),
        (Outcome::NotSent, ErrorKind::Unauthorized),
    ];
    for (round, (outcome, kind)) in cases.into_iter().enumerate() {
        let old = key_ref(&format!("old-{round}"));
        log.key_registered(1_000, &old).await.unwrap();
        let request = request("command");
        let id = log.begin(&request, Duration::ZERO).await.unwrap();
        log.key_registered(2_000, &key_ref(&format!("new-{round}")))
            .await
            .unwrap();
        log.complete(&id, hub_error(outcome, kind, 3_000))
            .await
            .unwrap();
        // The outcome is recorded as it is; the state stays as the new key
        // made it.
        let (row, _) = log
            .latest(&request.project_id, "eq-1", "command")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.finish.unwrap().outcome, outcome, "{kind:?}");
        assert_eq!(
            log.write_status(),
            WriteStatus {
                state: WriteState::Ready,
                changed_at_ms: Some(2_000),
            },
            "{kind:?}"
        );
        assert!(!log.is_sending());
    }
    log.close().await;
    // The file has `ready` too.
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = OperationLog::new(db);
    assert_eq!(log.write_status().state, WriteState::Ready);
    log.close().await;
}

#[tokio::test]
async fn a_late_trip_after_the_key_was_deleted_leaves_the_state() {
    let (db, _) = OperationDb::open(&temp_file(), 0).await.unwrap();
    let log = OperationLog::new(db);
    log.key_registered(1_000, &key_ref("k1")).await.unwrap();
    let id = log
        .begin(&request("command"), Duration::ZERO)
        .await
        .unwrap();
    log.key_deleted(0, false).await.unwrap();
    log.complete(
        &id,
        hub_error(Outcome::Stopped, ErrorKind::KeyTripped, 3_000),
    )
    .await
    .unwrap();
    assert_eq!(log.write_status().state, WriteState::Ready);
    log.close().await;
}

#[tokio::test]
async fn a_terminal_without_a_key_starts_writes_but_its_answers_move_no_state() {
    // S9b-5b: the terminal sends through its server, so a shared terminal
    // (no key of its own) still takes the send slot. A trip or a 401 of the
    // server's key is recorded in the row but does not stop the terminal:
    // only the terminal holding the key (the server's) can clear it.
    let (db, _) = OperationDb::open(&temp_file(), 0).await.unwrap();
    let log = OperationLog::new(db);
    for (outcome, kind) in [
        (Outcome::Stopped, ErrorKind::KeyTripped),
        (Outcome::NotSent, ErrorKind::Unauthorized),
    ] {
        let id = log
            .begin(&request("command"), Duration::ZERO)
            .await
            .unwrap();
        log.complete(&id, hub_error(outcome, kind, 3_000))
            .await
            .unwrap();
        assert_eq!(log.write_status().state, WriteState::Ready, "{kind:?}");
    }
    log.close().await;
}

#[tokio::test]
async fn a_key_changed_after_the_send_slot_does_not_stop_the_send() {
    // S9b-5b: the key is the server's, so registering it again does not
    // take back a write that holds the slot (the server writes with the
    // key it holds then); the old key's late trip leaves the state.
    let (db, _) = OperationDb::open(&temp_file(), 0).await.unwrap();
    let log = OperationLog::new(db);
    log.key_registered(1_000, &key_ref("k1")).await.unwrap();
    let id = log
        .begin(&request("command"), Duration::ZERO)
        .await
        .unwrap();
    log.key_registered(2_000, &key_ref("k2")).await.unwrap();
    assert!(log.is_sending());
    log.complete(&id, finish(Outcome::Ok, 3_000)).await.unwrap();
    assert!(!log.is_sending());
    log.close().await;
}

#[tokio::test]
async fn the_minimum_interval_is_the_default_until_saved_and_survives_a_restart() {
    let file = temp_file();
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = OperationLog::new(db);
    assert_eq!(log.min_interval(), Duration::ZERO);
    log.set_min_interval(2_500).await.unwrap();
    assert_eq!(log.min_interval(), Duration::from_millis(2_500));
    let status = log.write_status();
    log.close().await;

    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = OperationLog::new(db);
    assert_eq!(log.min_interval(), Duration::from_millis(2_500));
    // Saving the interval never touches the write state or its time.
    assert_eq!(log.write_status(), status);
    log.close().await;
}

#[tokio::test]
async fn a_minimum_interval_out_of_range_or_off_its_step_changes_nothing() {
    let file = temp_file();
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = OperationLog::new(db);
    for ms in [50, 99, 150, 60_100, -100] {
        assert!(matches!(
            log.set_min_interval(ms).await,
            Err(OperationDbError::InvalidSetting)
        ));
    }
    for ms in [0, 100, 60_000] {
        log.set_min_interval(ms).await.unwrap();
    }
    assert_eq!(log.min_interval(), Duration::from_secs(60));
    // The table refuses the same values (#324 owner's review), and a REAL
    // that `%` would truncate.
    for ms in [150.0, 99.0, 60_100.0, 100.5] {
        assert!(
            sqlx::query("UPDATE terminal_settings SET min_interval_ms = ? WHERE id = 1")
                .bind(ms)
                .execute(&log.db().pool)
                .await
                .is_err(),
            "{ms}"
        );
    }
    assert_eq!(log.min_interval(), Duration::from_secs(60));
    log.close().await;
}

#[tokio::test]
async fn a_format_3_file_gets_the_terminal_settings_and_keeps_its_key() {
    let file = temp_file();
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = OperationLog::new(db);
    log.key_registered(1_000, &key_ref("k1")).await.unwrap();
    log.db()
        .execute_for_test("DROP TABLE terminal_settings; PRAGMA user_version = 3;")
        .await;
    log.close().await;

    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(version, 9);
    let log = OperationLog::new(db);
    assert_eq!(log.key(), Some(key_ref("k1")));
    assert_eq!(log.min_interval(), Duration::ZERO);
    log.set_min_interval(3_000).await.unwrap();
    log.close().await;
}

/// The format 4 table had no integer CHECK (#324 owner's review): opened,
/// it is made again with it, keeping a value it allows and dropping any
/// other (the default, as it read before).
#[tokio::test]
async fn a_format_4_file_gets_the_integer_check_and_keeps_a_valid_interval() {
    const FORMAT_4: &str = "DROP TABLE terminal_settings;
         CREATE TABLE terminal_settings (
           id INTEGER PRIMARY KEY CHECK (id = 1),
           min_interval_ms INTEGER NOT NULL
             CHECK (min_interval_ms BETWEEN 100 AND 60000 AND min_interval_ms % 100 = 0));
         PRAGMA user_version = 4;";
    for (saved, kept) in [("2500", 2_500), ("100.5", 0)] {
        let file = temp_file();
        let (db, _) = OperationDb::open(&file, 0).await.unwrap();
        let log = OperationLog::new(db);
        log.key_registered(1_000, &key_ref("k1")).await.unwrap();
        log.db()
            .execute_for_test(Box::leak(
                format!("{FORMAT_4} INSERT INTO terminal_settings VALUES (1, {saved});")
                    .into_boxed_str(),
            ))
            .await;
        log.close().await;

        let (db, _) = OperationDb::open(&file, 0).await.unwrap();
        let version: i64 = sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&db.pool)
            .await
            .unwrap();
        assert_eq!(version, 9, "{saved}");
        let log = OperationLog::new(db);
        assert_eq!(log.key(), Some(key_ref("k1")), "{saved}");
        assert_eq!(log.min_interval(), Duration::from_millis(kept), "{saved}");
        log.set_min_interval(3_000).await.unwrap();
        // The rebuilt table has the integer CHECK.
        assert!(
            sqlx::query("UPDATE terminal_settings SET min_interval_ms = 100.5")
                .execute(&log.db().pool)
                .await
                .is_err(),
            "{saved}"
        );
        log.close().await;
        let (db, _) = OperationDb::open(&file, 0).await.unwrap();
        assert_eq!(
            OperationLog::new(db).min_interval(),
            Duration::from_secs(3),
            "{saved}"
        );
    }
}

/// A format 5 file gets the retention columns (O4a): its saved interval is
/// kept and the retention reads as the default until saved.
#[tokio::test]
async fn a_format_5_file_gets_the_retention_and_keeps_its_interval() {
    const FORMAT_5: &str = "DROP INDEX operation_requested;
         DROP INDEX operation_project_seq;
         DROP TABLE terminal_settings;
         CREATE TABLE terminal_settings (
           id INTEGER PRIMARY KEY CHECK (id = 1),
           min_interval_ms INTEGER NOT NULL
             CHECK (typeof(min_interval_ms) = 'integer'
                    AND min_interval_ms BETWEEN 100 AND 60000
                    AND min_interval_ms % 100 = 0));
         INSERT INTO terminal_settings VALUES (1, 2500);
         PRAGMA user_version = 5;";
    let file = temp_file();
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = OperationLog::new(db);
    log.key_registered(1_000, &key_ref("k1")).await.unwrap();
    log.db().execute_for_test(FORMAT_5).await;
    log.close().await;

    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(version, 9);
    let index: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index'
           AND name IN ('operation_requested', 'operation_project_seq')",
    )
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(index, 2);
    let log = OperationLog::new(db);
    assert_eq!(log.key(), Some(key_ref("k1")));
    assert_eq!(log.min_interval(), Duration::from_millis(2_500));
    assert_eq!(log.retention(), OperationRetention::default());
    let saved = OperationRetention {
        days: 30,
        count: 20_000,
    };
    log.set_retention(saved).await.unwrap();
    // The added columns have their CHECK.
    assert!(
        sqlx::query("UPDATE terminal_settings SET retention_days = 0")
            .execute(&log.db().pool)
            .await
            .is_err()
    );
    log.close().await;
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = OperationLog::new(db);
    assert_eq!(log.retention(), saved);
    assert_eq!(log.min_interval(), Duration::from_millis(2_500));
    log.close().await;
}

/// Format 8 to 9 (#561): the table is made again so it takes no interval
/// (zero); a saved interval and the retention are kept.
#[tokio::test]
async fn a_format_8_file_takes_no_interval_and_keeps_its_settings() {
    const FORMAT_8: &str = "DROP TABLE terminal_settings;
         CREATE TABLE terminal_settings (
           id INTEGER PRIMARY KEY CHECK (id = 1),
           min_interval_ms INTEGER NOT NULL
             CHECK (typeof(min_interval_ms) = 'integer'
                    AND min_interval_ms BETWEEN 100 AND 60000
                    AND min_interval_ms % 100 = 0),
           retention_days INTEGER,
           retention_count INTEGER);
         INSERT INTO terminal_settings VALUES (1, 2500, 30, NULL);
         PRAGMA user_version = 8;";
    let file = temp_file();
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    db.execute_for_test(FORMAT_8).await;
    db.close().await;

    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = OperationLog::new(db);
    let kept = OperationRetention {
        days: 30,
        ..OperationRetention::default()
    };
    assert_eq!(log.min_interval(), Duration::from_millis(2_500));
    assert_eq!(log.retention(), kept);
    log.set_min_interval(0).await.unwrap();
    log.close().await;

    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = OperationLog::new(db);
    assert_eq!(log.min_interval(), Duration::ZERO);
    assert_eq!(log.retention(), kept);
    log.close().await;
}

/// Format 7 to 8 (#517): the row's Hub is the `hubId` the server checked,
/// in columns of its own. An older row keeps its `hub_endpoint` (the
/// terminal's setting then) and reads with no `hub_id`; a new refusal is
/// never folded into it, even with every other field the same.
#[tokio::test]
async fn a_format_7_file_gets_the_checked_hub_and_keeps_its_old_rows_apart() {
    const FORMAT_7: &str = "ALTER TABLE operation DROP COLUMN hub_generation;
         ALTER TABLE operation DROP COLUMN hub_id;
         INSERT INTO operation (id, requested_at_ms, finished_at_ms, user, phase, hub_endpoint, project_id, project_digest, screen_id, object_id, equipment_id, equipment_code, slot, tag, value, outcome, reason)
           VALUES ('old', 1000, 1010, '未ログイン', 'setup', 'http://127.0.0.1:8722',
                   '4f6c1b0e-6d0e-4b8a-9f00-000000000001',
                   'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
                   'main', 'pump1', 'eq-1', 'P-101', 'command', 'Line1.P101.Command', 'true',
                   'refused', 'too_soon');
         PRAGMA user_version = 7;";
    let file = temp_file();
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    db.execute_for_test(FORMAT_7).await;
    db.close().await;

    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(version, 9);
    let mut legacy = request("command");
    legacy.hub_id = None;
    legacy.hub_generation = None;
    let old = db
        .latest(&legacy.project_id, &legacy.equipment_id, "command")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(old.id, "old");
    assert_eq!(old.request, legacy);
    let log = keyed(db);
    let id = log.refuse(&legacy, "too_soon", 1_020).await.unwrap();
    assert_ne!(id, "old");
    // A new row's Hub reads back as written.
    let checked = request("command");
    let id = log.refuse(&checked, "busy", 1_030).await.unwrap();
    let (row, _) = log
        .latest(&checked.project_id, &checked.equipment_id, "command")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.id, id);
    assert_eq!(row.request, checked);
    log.close().await;
}

/// The operation history (§9 照会; O4b): the rows of one Project, newest
/// first, narrowed by the period, the equipment and the stored outcome, and
/// read on from a `seq` cursor.
#[tokio::test]
async fn history_lists_a_projects_rows_newest_first_by_its_conditions() {
    let (db, _) = OperationDb::open(&temp_file(), 0).await.unwrap();
    let project = request("command").project_id;
    let at = |ms: i64, equipment: &str, slot: &str| {
        let mut row = request(slot);
        row.requested_at_ms = ms;
        row.equipment_id = equipment.into();
        row
    };
    db.insert_finished(
        "a",
        &at(1_000, "eq-1", "command"),
        &finish(Outcome::Ok, 1_100),
    )
    .await
    .unwrap();
    db.insert_finished(
        "b",
        &at(2_000, "eq-2", "command"),
        &finish(Outcome::Failed, 2_100),
    )
    .await
    .unwrap();
    db.insert_pending("c", &at(3_000, "eq-1", "speedSp"))
        .await
        .unwrap();
    db.insert_finished(
        "d",
        &at(4_000, "eq-1", "command"),
        &finish(Outcome::Refused, 4_000),
    )
    .await
    .unwrap();
    let mut other = at(5_000, "eq-1", "command");
    other.project_id = "other".into();
    db.insert_finished("e", &other, &finish(Outcome::Ok, 5_100))
        .await
        .unwrap();

    let ids = |rows: Vec<StoredRow>| rows.into_iter().map(|row| row.id).collect::<Vec<_>>();
    let all = HistoryFilter::default();
    let rows = db.history(&project, &all, 10).await.unwrap();
    assert!(rows.windows(2).all(|pair| pair[0].seq > pair[1].seq));
    assert_eq!(ids(rows), ["d", "c", "b", "a"]);

    let period = HistoryFilter {
        from_ms: Some(2_000),
        to_ms: Some(3_000),
        ..HistoryFilter::default()
    };
    assert_eq!(
        ids(db.history(&project, &period, 10).await.unwrap()),
        ["c", "b"]
    );
    let from = HistoryFilter {
        from_ms: Some(3_000),
        ..HistoryFilter::default()
    };
    assert_eq!(
        ids(db.history(&project, &from, 10).await.unwrap()),
        ["d", "c"]
    );
    let equipment = HistoryFilter {
        equipment_id: Some("eq-1".into()),
        ..HistoryFilter::default()
    };
    assert_eq!(
        ids(db.history(&project, &equipment, 10).await.unwrap()),
        ["d", "c", "a"]
    );
    let outcomes = HistoryFilter {
        outcomes: Some(vec!["ok", PENDING]),
        ..HistoryFilter::default()
    };
    assert_eq!(
        ids(db.history(&project, &outcomes, 10).await.unwrap()),
        ["c", "a"]
    );
    let none = HistoryFilter {
        outcomes: Some(Vec::new()),
        ..HistoryFilter::default()
    };
    assert!(db.history(&project, &none, 10).await.unwrap().is_empty());

    // A page of 2, then the rows older than its last `seq`.
    let page = db.history(&project, &all, 2).await.unwrap();
    let cursor = page.last().unwrap().seq;
    assert_eq!(ids(page), ["d", "c"]);
    let next = HistoryFilter {
        before_seq: Some(cursor),
        ..HistoryFilter::default()
    };
    assert_eq!(
        ids(db.history(&project, &next, 2).await.unwrap()),
        ["b", "a"]
    );
    db.close().await;
}

/// The history's SQL holds only the conditions given, so the newest page,
/// the cursor's next page and a period read through an index, not the whole
/// table (#334's review).
#[tokio::test]
async fn history_reads_through_an_index() {
    let (db, _) = OperationDb::open(&temp_file(), 0).await.unwrap();
    let cursor = HistoryFilter {
        before_seq: Some(1_000),
        ..HistoryFilter::default()
    };
    let period = HistoryFilter {
        from_ms: Some(1_000),
        to_ms: Some(2_000),
        ..HistoryFilter::default()
    };
    // The newest page and the next one read in `seq` order with no sort.
    // A period is not read whole either; which index it takes is the
    // planner's choice (with statistics, the period's range then a sort).
    for (filter, unsorted) in [
        (HistoryFilter::default(), true),
        (cursor, true),
        (period, false),
    ] {
        let plan: Vec<String> = history_query("EXPLAIN QUERY PLAN SELECT", "p", &filter, 500)
            .build()
            .fetch_all(&db.pool)
            .await
            .unwrap()
            .iter()
            .map(|row| row.get::<String, _>("detail"))
            .collect();
        assert!(
            plan.iter().all(|step| step != "SCAN operation"),
            "{filter:?}: {plan:?}"
        );
        if unsorted {
            assert!(
                plan.iter().all(|step| !step.contains("TEMP B-TREE")),
                "{filter:?}: {plan:?}"
            );
        }
    }
    db.close().await;
}
