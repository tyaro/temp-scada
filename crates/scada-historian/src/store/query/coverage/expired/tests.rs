use super::*;
use crate::store::{
    evidence::{ClockStamp, GapEvidence, GapReason, PlanRef, TimedStart},
    query::{Boundary, QueryControl},
    test_support::*,
    SqliteStore,
};
use std::time::Duration;

fn control() -> QueryControl {
    QueryControl::with_timeout(Duration::from_secs(10)).unwrap()
}
fn request(from: i64, to: i64, mode: &str, points: i64) -> Value {
    json!({"version":1,"kind":"query","requestId":"q","seriesIds":["number"],"fromMs":from,"toMs":to,"mode":mode,"maxPointsPerSeries":points})
}
fn range(from: i64, to: i64, reason: &str) -> Value {
    json!({"fromMs":from,"toMs":to,"reason":reason})
}
fn query(reader: &mut crate::store::query::HistoryReader, q: &Value) -> Result<Value, QueryError> {
    if q["mode"] == "raw" {
        reader.query_raw(q, &control())
    } else {
        reader.query_minmax(q, &control())
    }
}
fn begin(store: &mut SqliteStore, session: &str, at: i64) {
    store
        .begin_timed_session(
            spec(session),
            TimedStart {
                clock_epoch: "clock-a".into(),
                at_ms: at,
                plan: PlanRef {
                    plan_id: "plan".into(),
                    revision: 1,
                },
            },
        )
        .unwrap();
}
fn close(store: &mut SqliteStore, session: &str, at: i64) {
    store
        .close_timed_session(
            session,
            ClockStamp {
                clock_epoch: "clock-a".into(),
                at_ms: at,
            },
        )
        .unwrap();
}

#[test]
fn expiry_is_one_range_per_session_even_with_untimed_sessions() {
    let directory = TempStore::new();
    let mut store = directory.create();
    store.begin_session(spec("a")).unwrap();
    for (sequence, time) in [(1, 10), (2, 11), (3, 13), (4, 20)] {
        store.append_tick(tick("a", sequence, time)).unwrap();
    }
    store.close_session("a").unwrap();
    expire(&mut store, "job", 20, None);
    let mut reader = store.reader().unwrap();
    let expected = json!([
        range(0, 10, "unknownCoverage"),
        range(10, 20, "expired"),
        range(20, 30, "unknownCoverage")
    ]);
    for mode in ["raw", "minmax"] {
        let result = query(&mut reader, &request(0, 30, mode, 1)).unwrap();
        assert_eq!(result["series"][0]["coverage"], expected);
        assert_eq!(result["series"][0]["watermark"]["committedThrough"], 4);
        if mode == "minmax" {
            assert_eq!(result["series"][0]["bins"][0]["validCount"], 1);
            assert_eq!(result["series"][0]["bins"][0]["state"], "partial");
        }
    }
    assert_eq!(
        query(&mut reader, &request(10, 12, "minmax", 1)).unwrap()["series"][0]["coverage"],
        json!([range(10, 12, "expired")])
    );
}

#[test]
fn old_snapshot_keeps_raw_and_new_snapshot_sees_expiry_atomically() {
    let directory = TempStore::new();
    let mut store = directory.create();
    store.begin_session(spec("a")).unwrap();
    store.append_tick(tick("a", 1, 10)).unwrap();
    store.close_session("a").unwrap();
    let mut reader = store.reader().unwrap();
    let q = request(0, 20, "raw", 10);
    let old = reader
        .query_with_hook(&q, &control(), &mut |b| {
            if b == Boundary::Snapshot {
                expire(&mut store, "job", 11, None);
            }
            Ok(())
        })
        .unwrap();
    assert_eq!(old["series"][0]["raw"].as_array().unwrap().len(), 1);
    assert_eq!(
        old["series"][0]["coverage"],
        json!([range(0, 20, "unknownCoverage")])
    );
    let new = query(&mut reader, &q).unwrap();
    assert!(new["series"][0]["raw"].as_array().unwrap().is_empty());
    assert_eq!(
        new["series"][0]["coverage"],
        json!([
            range(0, 10, "unknownCoverage"),
            range(10, 11, "expired"),
            range(11, 20, "unknownCoverage")
        ])
    );
}

#[test]
fn expired_overrides_a_later_local_gap_without_inventing_other_expired_times() {
    let directory = TempStore::new();
    let mut store = directory.create();
    begin(&mut store, "old", 10);
    store.append_tick(tick("old", 1, 10)).unwrap();
    close(&mut store, "old", 11);
    expire(&mut store, "job", 11, None);
    begin(&mut store, "gap", 0);
    store
        .record_gap(GapEvidence {
            session_id: "gap".into(),
            gap_id: "g".into(),
            clock_epoch: "clock-a".into(),
            from_ms: 0,
            to_ms: 20,
            observed_at_ms: 20,
            reason: GapReason::SamplingMissed,
        })
        .unwrap();
    close(&mut store, "gap", 20);
    let mut reader = store.reader().unwrap();
    for mode in ["raw", "minmax"] {
        let result = query(&mut reader, &request(0, 20, mode, 1)).unwrap();
        assert_eq!(
            result["series"][0]["coverage"],
            json!([
                range(0, 10, "samplingMissed"),
                range(10, 11, "expired"),
                range(11, 20, "samplingMissed")
            ])
        );
    }
}

#[test]
fn final_interval_limit_and_input_evidence_limit_are_separate() {
    let directory = TempStore::new();
    let mut store = directory.create();
    // 128 recordings of one 1000 ms period each, 1000 ms apart: with the unknown
    // time between them exactly 256 intervals.
    for n in 0..128 {
        let session = format!("s{n}");
        store.begin_session(spec(&session)).unwrap();
        store.append_tick(tick(&session, 1, n * 2000)).unwrap();
        store.close_session(&session).unwrap();
    }
    expire(&mut store, "job", 256_000, None);
    let mut reader = store.reader().unwrap();
    assert_eq!(
        query(&mut reader, &request(0, 256_000, "raw", 1)).unwrap()["series"][0]["coverage"]
            .as_array()
            .unwrap()
            .len(),
        256
    );
    assert_eq!(
        query(&mut reader, &request(-1, 256_000, "raw", 1)),
        Err(QueryError::CoverageLimit)
    );
    assert!(reader.connection.as_ref().unwrap().is_autocommit());
    drop(reader);
    // Dense adjacent evidence is aggregated in SQL, including over 1024 points.
    let directory = TempStore::new();
    let mut store = directory.create();
    store.begin_session(spec("a")).unwrap();
    for sequence in 1..=1024 {
        store
            .append_tick(tick("a", sequence, sequence as i64))
            .unwrap();
    }
    store.close_session("a").unwrap();
    expire(&mut store, "first", 1025, None);
    store.begin_session(spec("b")).unwrap();
    store.append_tick(tick("b", 1, 1025)).unwrap();
    store.close_session("b").unwrap();
    expire(&mut store, "second", 1026, Some(1025));
    let mut reader = store.reader().unwrap();
    assert_eq!(
        query(&mut reader, &request(1, 1025, "raw", 1)).unwrap()["series"][0]["coverage"],
        json!([range(1, 1025, "expired")])
    );
    assert_eq!(
        query(&mut reader, &request(1, 1026, "raw", 1)).unwrap()["series"][0]["coverage"],
        json!([range(1, 1026, "expired")])
    );
}

#[test]
fn expiry_keeps_recorded_gaps_and_the_time_between_recordings() {
    let directory = TempStore::new();
    let mut store = directory.create();
    let missed = |session: &str, from_ms, to_ms| GapEvidence {
        session_id: session.into(),
        gap_id: "g".into(),
        clock_epoch: "clock-a".into(),
        from_ms,
        to_ms,
        observed_at_ms: to_ms,
        reason: GapReason::SamplingMissed,
    };
    begin(&mut store, "a", 0);
    store.append_tick(tick("a", 1, 0)).unwrap();
    store.record_gap(missed("a", 1000, 3000)).unwrap();
    store.append_tick(tick("a", 2, 3000)).unwrap();
    close(&mut store, "a", 4000);
    begin(&mut store, "b", 10_000);
    for (sequence, time) in [(1, 10_000), (2, 11_000), (3, 12_000)] {
        store.append_tick(tick("b", sequence, time)).unwrap();
    }
    close(&mut store, "b", 13_000);
    let coverage = |store: &SqliteStore| {
        let mut reader = store.reader().unwrap();
        let raw = query(&mut reader, &request(0, 13_000, "raw", 10)).unwrap();
        let bins = query(&mut reader, &request(0, 13_000, "minmax", 10)).unwrap();
        assert_eq!(raw["series"][0]["coverage"], bins["series"][0]["coverage"]);
        raw["series"][0]["coverage"].clone()
    };
    // The cutoff falls inside the period of a tick of "b".
    expire(&mut store, "first", 11_500, None);
    assert_eq!(
        coverage(&store),
        json!([
            range(0, 1000, "expired"),
            range(1000, 3000, "samplingMissed"),
            range(3000, 4000, "expired"),
            range(4000, 10_000, "unknownCoverage"),
            range(10_000, 11_500, "expired"),
            range(11_500, 13_000, "unknownCoverage"),
        ])
    );
    // The next job extends the range of the same session.
    expire(&mut store, "second", 20_000, Some(11_500));
    assert_eq!(
        coverage(&store),
        json!([
            range(0, 1000, "expired"),
            range(1000, 3000, "samplingMissed"),
            range(3000, 4000, "expired"),
            range(4000, 10_000, "unknownCoverage"),
            range(10_000, 13_000, "expired"),
        ])
    );
    let rows: i64 = store
        .connection
        .query_row("SELECT count(*) FROM expired_ranges", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 4); // Two series in two sessions, however many jobs ran.
}

#[test]
fn expiry_ends_where_the_recording_stopped() {
    // The last tick is at 1000, so its period would end at 2000.
    for (stopped, expired_to) in [(1001, 1001), (1500, 1500), (3000, 2000)] {
        let directory = TempStore::new();
        let mut store = directory.create();
        begin(&mut store, "a", 0);
        store.append_tick(tick("a", 1, 0)).unwrap();
        store.append_tick(tick("a", 2, 1000)).unwrap();
        close(&mut store, "a", stopped);
        expire(&mut store, "job", 5000, None);
        let mut reader = store.reader().unwrap();
        for mode in ["raw", "minmax"] {
            assert_eq!(
                query(&mut reader, &request(0, 4000, mode, 4)).unwrap()["series"][0]["coverage"],
                json!([
                    range(0, expired_to, "expired"),
                    range(expired_to, 4000, "unknownCoverage")
                ]),
                "{mode} stopped at {stopped}"
            );
        }
    }
}

#[test]
fn corrupt_job_ledger_state_and_remaining_records_fail_both_query_modes() {
    for corrupt in [
        "DELETE FROM retention_state",
        "DELETE FROM retention_jobs",
        "DELETE FROM retention_job_steps",
        "UPDATE expired_ranges SET deleted_records=999",
        "UPDATE expired_ranges SET to_ms=12",
        "UPDATE expired_ranges SET job_id='other'",
        "UPDATE expired_ranges SET session_id='other'",
        "UPDATE retention_job_steps SET completed=0",
        "UPDATE retention_state SET revision_commit=1",
        // A record that remains before the cutoff.
        "UPDATE observations SET sample_time_ms=10 WHERE sample_time_ms=20",
    ] {
        let directory = TempStore::new();
        let mut store = directory.create();
        store.begin_session(spec("a")).unwrap();
        store.append_tick(tick("a", 1, 10)).unwrap();
        store.append_tick(tick("a", 2, 20)).unwrap();
        store.close_session("a").unwrap();
        expire(&mut store, "job", 11, None);
        store
            .connection
            .execute_batch("PRAGMA foreign_keys=OFF; PRAGMA ignore_check_constraints=ON")
            .unwrap();
        store.connection.execute_batch(corrupt).unwrap();
        let mut reader = store.reader().unwrap();
        for mode in ["raw", "minmax"] {
            assert_eq!(
                query(&mut reader, &request(0, 30, mode, 10)),
                Err(QueryError::CorruptData),
                "{corrupt}"
            );
            assert!(reader.connection.as_ref().unwrap().is_autocommit());
        }
    }
}
