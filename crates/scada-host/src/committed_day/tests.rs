use super::*;
use scada_historian::store::{
    self as h,
    evidence::{GapEvidence, GapReason, PlanRef, TimedStart},
    SqliteStore,
};
use std::fs;

struct Fixture {
    root: PathBuf,
    source: PathBuf,
    stage: PathBuf,
    writer: SqliteStore,
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("day-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let stage = root.join("private");
        fs::create_dir(&stage).unwrap();
        let source = root.join("historian");
        let mut writer = SqliteStore::create(&source, Self::request().identity).unwrap();
        let members = ["a", "b"].map(|id| IdentityDescriptor {
            series_id: id.into(),
            segment_id: "seg".into(),
            hub_instance_id: "hub".into(),
            incarnation_id: format!("life-{id}"),
            external_name: format!("Plant.{id}"),
            value_type: ValueType::Number,
            unit: None,
            period_ms: 1000,
            source: h::Source::Real,
        });
        writer
            .begin_timed_session(
                SessionSpec {
                    session_id: "test".into(),
                    members: members.into(),
                },
                TimedStart {
                    clock_epoch: "clock".into(),
                    at_ms: -1000,
                    plan: PlanRef {
                        plan_id: "plan".into(),
                        revision: 2,
                    },
                },
            )
            .unwrap();
        writer
            .record_gap(GapEvidence {
                session_id: "test".into(),
                gap_id: "gap".into(),
                clock_epoch: "clock".into(),
                from_ms: -1000,
                to_ms: 500,
                observed_at_ms: 500,
                reason: GapReason::StorageLoss,
            })
            .unwrap();
        writer.append_tick(tick(1, 1000)).unwrap();
        Self {
            root,
            stage,
            source,
            writer,
        }
    }
    fn request() -> Request {
        Request {
            identity: StoreIdentity {
                store_id: "store".into(),
                deployment_id: "deployment".into(),
            },
            session_id: "test".into(),
            date: LocalDate::from_epoch_ms(0, 0),
            utc_offset_ms: 0,
            mapping_version: 3,
            owner_generation: 4,
        }
    }
    fn db(&self) -> Connection {
        Connection::open(self.source.join("store.sqlite3")).unwrap()
    }
    fn finish(self) {
        let path = self.root.clone();
        drop(self);
        fs::remove_dir_all(path).unwrap();
    }
}
fn tick(seq: u64, time: i64) -> h::Tick {
    let observations = ["a", "b"].map(|id| h::TickObservation {
        series_id: id.into(),
        source_time_ms: Some(time - 10),
        quality: Some(if id == "a" {
            h::Quality::Good
        } else {
            h::Quality::Bad
        }),
        source: Some(h::Source::Real),
        value: (id == "a").then_some(h::ObservationValue::Number(0.125)),
        reason: (id == "b").then_some(h::Reason::Bad),
        source_epoch: Some(h::SourceEpoch {
            hub_instance_id: "hub".into(),
            run_id: Some(u64::MAX),
            catalog_revision: 1,
            sdk_generation: 2,
        }),
    });
    h::Tick {
        session_id: "test".into(),
        sequence: seq,
        clock_epoch: "clock".into(),
        sample_time_ms: time,
        ingested_at_ms: time,
        observations: observations.into(),
    }
}

#[tokio::test]
async fn partially_applied_retention_blocks_staging() {
    use h::{
        evidence::ClockStamp,
        query::QueryControl,
        retention::jobs::{JobRequest, JobStepRequest},
    };
    let mut f = Fixture::new();
    f.writer.append_tick(tick(2, 2000)).unwrap();
    f.writer
        .close_timed_session(
            "test",
            ClockStamp {
                clock_epoch: "clock".into(),
                at_ms: 3000,
            },
        )
        .unwrap();
    let control = QueryControl::with_timeout(std::time::Duration::from_secs(5)).unwrap();
    f.writer
        .begin_retention_job(
            JobRequest {
                job_id: "prune".into(),
                cutoff_ms: 3000,
                expected_cutoff_ms: None,
            },
            &control,
        )
        .unwrap();
    let step = f
        .writer
        .step_retention_job(
            JobStepRequest {
                job_id: "prune".into(),
                step: 1,
                max_ticks: 1,
            },
            &control,
        )
        .unwrap();
    assert_eq!(step.deleted_ticks, 1);
    assert!(!step.completed);
    let error = stage_session_day(&f.source, &f.stage, Fixture::request())
        .await
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "requested interval intersects retention cutoff"
    );
    assert_eq!(fs::read_dir(&f.stage).unwrap().count(), 0);
    f.finish();
}

#[tokio::test]
async fn ready_host_only_stages_on_explicit_request() {
    use crate::recording_runtime::{RecordingRuntime, StoreIdentityFile, STORE_IDENTITY_FILE};
    let Fixture {
        root,
        stage,
        writer,
        ..
    } = Fixture::new();
    drop(writer);
    let identity = StoreIdentityFile {
        version: 1,
        store_id: "store".into(),
        deployment_id: "deployment".into(),
        historian_namespace: "namespace".into(),
    };
    fs::write(
        root.join(STORE_IDENTITY_FILE),
        serde_json::to_vec(&identity).unwrap(),
    )
    .unwrap();
    let host = RecordingRuntime::start(&root, "deployment");
    assert_eq!(host.unavailable_reason(), None);
    assert_eq!(fs::read_dir(&stage).unwrap().count(), 0);
    let out = host
        .stage_committed_day(&stage, Fixture::request())
        .await
        .unwrap();
    assert!(out.join("19700101-001.sqlite3").is_file());
    drop(host);
    fs::remove_dir_all(root).unwrap();
}
#[tokio::test]
async fn live_writer_fixed_snapshot_and_private_file() {
    let mut f = Fixture::new();
    let mut db = f.db();
    let tx = db.transaction().unwrap();
    let req = Fixture::request();
    let (before, _) = snapshot(&tx, &req).unwrap();
    f.writer.append_tick(tick(2, 2000)).unwrap();
    let (actual, expected) = snapshot(&tx, &req).unwrap();
    assert_eq!(before, actual);
    assert_eq!(actual, expected);
    tx.commit().unwrap();
    drop(db);
    f.writer.append_tick(tick(3, 86_400_000)).unwrap();
    let dir = stage_session_day(&f.source, &f.stage, req).await.unwrap();
    let date = Fixture::request().date;
    let day = c::read_day(&dir, date).await.unwrap();
    assert_eq!(day.session_members.len(), 2);
    assert_eq!(day.observations.len(), 4);
    assert_eq!(day.observations[1].reason, Some(c::Reason::Bad));
    assert_eq!(
        day.observations[0].source_epoch.as_ref().unwrap().run_id,
        Some(u64::MAX)
    );
    assert_eq!(day.gaps.len(), 2);
    assert_eq!((day.gaps[0].from_ms, day.gaps[0].to_ms), (0, 500));
    assert!(day.commit_limit > before.commit_limit);
    assert_eq!(day.unknown_coverage, ["a", "b"]);
    let file = dir.join("19700101-001.sqlite3");
    assert!(file.is_file());
    for other in ["19700101-002.sqlite3", "19700102-001.sqlite3"] {
        let extra = dir.join(other);
        fs::copy(&file, &extra).unwrap();
        assert!(c::verify_day(&dir, date, &config(&day), &day)
            .await
            .is_err());
        fs::remove_file(extra).unwrap();
    }
    let mut wrong = day.clone();
    wrong.owner_generation += 1;
    assert!(c::verify_day(&dir, date, &config(&wrong), &wrong)
        .await
        .is_err());
    let retry = stage_session_day(&f.source, &f.stage, Fixture::request())
        .await
        .unwrap();
    assert_ne!(retry, dir);
    assert_eq!(c::read_day(&retry, date).await.unwrap(), day);
    f.finish();
}
#[tokio::test]
async fn independent_receipts_reject_omitted_null_and_gap() {
    for sql in [
        "DELETE FROM observations WHERE series_id='b'",
        "UPDATE observations SET number_value=11 WHERE series_id='a'",
        "UPDATE recording_gaps SET from_ms=86400001,to_ms=86400002,observed_at_ms=86400002",
    ] {
        let f = Fixture::new();
        f.db().execute(sql, []).unwrap();
        let error = stage_session_day(&f.source, &f.stage, Fixture::request())
            .await
            .unwrap_err();
        assert!(error.downcast_ref::<c::Error>().is_some(), "{error}");
        f.finish();
    }
}
#[tokio::test]
async fn reject_wrong_store_and_staging_in_source() {
    let f = Fixture::new();
    let mut req = Fixture::request();
    req.identity.store_id = "other".into();
    assert!(stage_session_day(&f.source, &f.stage, req).await.is_err());
    assert!(stage_session_day(&f.source, &f.source, Fixture::request())
        .await
        .is_err());
    assert_eq!(fs::read_dir(&f.stage).unwrap().count(), 0);
    f.finish();
}

#[tokio::test]
async fn sealed_sessions_publish_one_generation_with_its_resume_position() {
    use h::evidence::ClockStamp;
    let mut f = Fixture::new();
    let mut req = Fixture::request();
    let plan = PlanRef {
        plan_id: "plan".into(),
        revision: 2,
    };
    let mut db = f.db();
    let tx = db.transaction().unwrap();
    let mappings = snapshot(&tx, &req).unwrap().0.mappings;
    tx.commit().unwrap();
    let close = |at_ms| ClockStamp {
        clock_epoch: "clock".into(),
        at_ms,
    };
    f.writer.close_timed_session("test", close(2000)).unwrap();
    let base = 86_400_000;
    req.date = LocalDate::from_epoch_ms(base, 0);
    let spec: String = db
        .query_row(
            "SELECT spec_json FROM sessions WHERE session_id='test'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    for (id, start, end) in [
        ("am", base, base + 43_200_000),
        ("pm", base + 43_200_000, 2 * base),
    ] {
        let mut members: SessionSpec = serde_json::from_str(&spec).unwrap();
        members.session_id = id.into();
        f.writer
            .begin_timed_session(
                members,
                TimedStart {
                    clock_epoch: id.into(),
                    at_ms: start,
                    plan: plan.clone(),
                },
            )
            .unwrap();
        let mut sample = tick(1, start);
        sample.session_id = id.into();
        sample.clock_epoch = id.into();
        f.writer.append_tick(sample).unwrap();
        f.writer
            .record_gap(GapEvidence {
                session_id: id.into(),
                gap_id: "loss".into(),
                clock_epoch: id.into(),
                from_ms: start + 1000,
                to_ms: end,
                observed_at_ms: end,
                reason: GapReason::StorageLoss,
            })
            .unwrap();
        f.writer
            .close_timed_session(
                id,
                ClockStamp {
                    clock_epoch: id.into(),
                    at_ms: end,
                },
            )
            .unwrap();
    }
    let candidates = || {
        let mut db = f.db();
        let tx = db.transaction().unwrap();
        let version = tx
            .query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))
            .unwrap();
        let mut req = Fixture::request();
        req.date = LocalDate::from_epoch_ms(base, 0);
        let (day, expected) = seal::collect(&tx, &mut req, &plan, &mappings).unwrap();
        assert_eq!(day.session_members.len(), 4);
        assert_eq!(day.gaps.len(), 4);
        assert_eq!(day.observations.len(), 4);
        assert!(day.unknown_coverage.is_empty());
        tx.commit().unwrap();
        (db, version, day, expected)
    };
    let (db1, v, day, e) = candidates();
    let limit = day.commit_limit;
    let first = seal::stage(db1, v, &f.stage, req.date, day, e.clone())
        .await
        .unwrap();
    let pointer = f.stage.join("published.json");
    assert!(!pointer.exists());
    let owner = serde_json::json!({"ownerEpoch":1});
    let dir = first.publish(&owner, |write| write()).unwrap();
    assert_eq!(c::read_day(&dir, req.date).await.unwrap(), e);
    assert_eq!(
        seal::published(&f.stage, req.date).await.unwrap(),
        Some((dir.clone(), limit))
    );
    let saved = fs::read(&pointer).unwrap();
    let position: serde_json::Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(position["commit_limit"], limit);
    assert_eq!(f.stage.join(position["generation"].as_str().unwrap()), dir);
    let (stale_db, v, day, expected) = candidates();
    let stale = seal::stage(stale_db, v, &f.stage, req.date, day, expected)
        .await
        .unwrap();
    assert!(stale
        .publish(&owner, |_| Err("owner retired".into()))
        .is_err());
    assert_eq!(fs::read(&pointer).unwrap(), saved);
    let (db2, v, day, e) = candidates();
    let second = seal::stage(db2, v, &f.stage, req.date, day, e)
        .await
        .unwrap();
    // A concurrent write after verification invalidates the candidate even when
    // the logical commit watermark is unchanged.
    db.execute(
        "UPDATE session_evidence SET end_ms=end_ms+1 WHERE session_id='am'",
        [],
    )
    .unwrap();
    assert!(second.publish(&owner, |write| write()).is_err());
    assert_eq!(fs::read(pointer).unwrap(), saved);
    let tx = db.transaction().unwrap();
    assert!(seal::collect(&tx, &mut req, &plan, &mappings).is_err());
    drop(tx);
    drop(db);
    f.finish();
}

#[test]
fn a_partial_gap_or_a_missing_member_sample_holds_the_day_open() {
    let fixture = Fixture::new();
    let mut db = fixture.db();
    let tx = db.transaction().unwrap();
    let (mut day, _) = snapshot(&tx, &Fixture::request()).unwrap();
    // The gap ends at 500; the sample at 1000 is in the next period.
    assert!(seal::check_slots(&day, -1000, 0, 2000, "clock").is_err());
    for gap in &mut day.gaps {
        gap.to_ms = 1000;
    }
    seal::check_slots(&day, -1000, 0, 2000, "clock").unwrap();
    day.observations.retain(|o| o.series_id == "a");
    assert!(seal::check_slots(&day, -1000, 0, 2000, "clock").is_err());
    drop(tx);
    drop(db);
    fixture.finish();
}
