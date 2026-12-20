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
    exercise_midnight_boundary(200).await;
    exercise_midnight_boundary(500).await;
}

fn completed_day(overnight_end_ms: i64, change_at: Option<&str>) -> (Fixture, Request) {
    covered_day(overnight_end_ms, change_at, None, -500)
}

fn covered_day(
    overnight_end_ms: i64,
    change_at: Option<&str>,
    stopped_at: Option<i64>,
    successor_offset: i64,
) -> (Fixture, Request) {
    use h::evidence::ClockStamp;
    let mut f = Fixture::new();
    let mut req = Fixture::request();
    let db = f.db();
    let close = |at_ms| ClockStamp {
        clock_epoch: "clock".into(),
        at_ms,
    };
    if let Some(at) = stopped_at {
        let status = f.writer.session_status("test").unwrap().unwrap();
        f.writer
            .record_stopped_clock(
                "test",
                status.begin_commit_version,
                status.committed_through,
                &close(at),
            )
            .unwrap();
        f.writer.interrupt_session("test").unwrap();
    } else {
        f.writer.close_timed_session("test", close(2000)).unwrap();
    }
    let base = 86_400_000;
    req.date = LocalDate::from_epoch_ms(base, 0);
    let spec: String = db
        .query_row(
            "SELECT spec_json FROM sessions WHERE session_id='test'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let spec: SessionSpec = serde_json::from_str(&spec).unwrap();
    register_day_plan(&mut f.writer, spec.clone(), 1);
    req.mapping_version = 1;
    let mut revision = 1;
    for (id, start, end) in [
        (
            "overnight",
            base + successor_offset,
            base + overnight_end_ms,
        ),
        ("am", base + overnight_end_ms, base + 43_200_000),
        ("pm", base + 43_200_000, 2 * base),
    ] {
        let control =
            h::query::QueryControl::with_timeout(std::time::Duration::from_secs(10)).unwrap();
        if Some(id) == change_at {
            let mut afternoon = spec.clone();
            for member in &mut afternoon.members {
                member.period_ms = 2000;
                member.segment_id = "seg2".into();
                if member.series_id == "b" {
                    member.series_id = "c".into();
                    member.incarnation_id = "life-c".into();
                    member.external_name = "Plant.c".into();
                }
            }
            register_day_plan(&mut f.writer, afternoon, 2);
            revision = 2;
        }
        f.writer
            .activate_recording_plan(
                &h::recording_plan::ActivateRecordingPlanRequest {
                    activation_id: format!("start-{id}"),
                    expected_applied_revision: revision,
                    expected_mapping_revision: revision,
                    expected_retention_applied_revision: 1,
                    session_id: id.into(),
                    start: ClockStamp {
                        clock_epoch: id.into(),
                        at_ms: start,
                    },
                },
                &control,
            )
            .unwrap();
        let mut sample = tick(1, start);
        sample.session_id = id.into();
        sample.clock_epoch = id.into();
        if revision == 2 {
            sample.observations[1].series_id = "c".into();
        }
        f.writer.append_tick(sample).unwrap();
        if start + 1000 * (revision as i64) < end {
            f.writer
                .record_gap(GapEvidence {
                    session_id: id.into(),
                    gap_id: "loss".into(),
                    clock_epoch: id.into(),
                    from_ms: start + 1000 * (revision as i64),
                    to_ms: end,
                    observed_at_ms: end,
                    reason: GapReason::StorageLoss,
                })
                .unwrap();
        }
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
    (f, req)
}

async fn exercise_midnight_boundary(overnight_end_ms: i64) {
    use h::evidence::ClockStamp;
    let (mut f, mut req) = completed_day(overnight_end_ms, None);
    let base = 86_400_000;
    let mut db = f.db();
    // Moving the overnight end past its next slot makes the missing 00:00:00.500
    // sample an error. Keep the same partition boundary in both sessions.
    {
        let tx = db.transaction().unwrap();
        tx.execute(
            "UPDATE session_evidence SET end_ms=?1 WHERE session_id='overnight'",
            [base + 600],
        )
        .unwrap();
        tx.execute(
            "UPDATE session_evidence SET start_ms=?1 WHERE session_id='am'",
            [base + 600],
        )
        .unwrap();
        assert_eq!(
            projection::project_segments(&tx, &mut req, "desired:1")
                .unwrap_err()
                .to_string(),
            "scheduled sample without observation or explicit gap"
        );
        tx.rollback().unwrap();
    }
    let candidates = || {
        let mut db = Connection::open(f.source.join("store.sqlite3")).unwrap();
        let tx = db.transaction().unwrap();
        let version = tx
            .query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))
            .unwrap();
        let mut req = Fixture::request();
        req.date = LocalDate::from_epoch_ms(base, 0);
        req.mapping_version = 1;
        let (day, expected) = projection::project_segments(&tx, &mut req, "desired:1")
            .unwrap()
            .pop()
            .unwrap();
        assert_eq!(day.session_members.len(), 6);
        assert_eq!(day.gaps.len(), 4);
        assert_eq!(day.observations.len(), 4);
        assert!(day.unknown_coverage.is_empty());
        tx.commit().unwrap();
        (db, version, day, expected)
    };
    let (db1, v, day, e) = candidates();
    let limit = day.commit_limit;
    let first = seal::stage(db1, v, &f.stage, &req, "desired:1", day, e.clone())
        .await
        .unwrap();
    let pointer = f.stage.join("published.json");
    assert!(!pointer.exists());
    let owner = serde_json::json!({"ownerEpoch":1});
    let auto_parent = f.stage.join("automatic");
    let automatic = seal::AutomaticDay {
        store: &f.source,
        root: &f.stage,
        parent: &auto_parent,
        plan: "desired:1",
        owner: &owner,
        request: req.clone(),
    };
    let writer = crate::durable::open_lock_file(&f.stage, "writer.lock").unwrap();
    writer.try_lock().unwrap();
    let check = || automatic.check(|verify| verify(), |write| write());
    assert!(check().await.is_err());
    assert!(!auto_parent.exists());
    drop(writer);
    // Run the startup scan against the real database and the private generation store.
    let scheduler = schedule::Schedule::parse(
        r#"{"projectId":"p","planId":"desired:1","firstDay":"19700102","utcOffsetMinutes":0}"#,
    )
    .unwrap();
    let startup = || async {
        let (stop, rx) = tokio::sync::watch::channel(false);
        scheduler
            .run_with_clock(
                rx,
                || 2 * base,
                |date| {
                    let stop = stop.clone();
                    async move {
                        assert_eq!(date, req.date);
                        check().await.unwrap();
                        stop.send_replace(true);
                        Ok(())
                    }
                },
            )
            .await;
    };
    startup().await;
    let auto_pointer = auto_parent.join("published.json");
    let auto_position = fs::read(&auto_pointer).unwrap();
    let files = fs::read_dir(&auto_parent).unwrap().count();
    startup().await;
    assert_eq!(fs::read(&auto_pointer).unwrap(), auto_position);
    assert_eq!(fs::read_dir(&auto_parent).unwrap().count(), files);
    let dir = first.publish(&owner, |write| write()).unwrap();
    assert_eq!(c::read_day(&dir, req.date).await.unwrap(), e.day);
    let saved = fs::read(&pointer).unwrap();
    let mut resumed = Fixture::request();
    resumed.date = req.date;
    let current = seal::resume(
        &f.source,
        &f.stage,
        resumed,
        "desired:1",
        &owner,
        |verify| verify(),
    )
    .await
    .unwrap();
    let (lease, resume_limit) = current.unwrap();
    assert_eq!((lease.path(), resume_limit), (dir.as_path(), limit));
    drop(lease);
    if overnight_end_ms == 200 {
        crash::check_writer_recovery(&f, req.date, &owner, limit).await;
    }
    // The Day rows and watermark are unchanged, but the seal binds the real start.
    db.execute(
        "UPDATE session_evidence SET start_ms=start_ms+1 WHERE session_id='overnight'",
        [],
    )
    .unwrap();
    let mut shifted = Fixture::request();
    assert!(check().await.is_err());
    assert_eq!(fs::read(&auto_pointer).unwrap(), auto_position);
    shifted.date = req.date;
    assert!(seal::resume(
        &f.source,
        &f.stage,
        shifted,
        "desired:1",
        &owner,
        |verify| verify()
    )
    .await
    .is_err());
    assert_eq!(fs::read(&pointer).unwrap(), saved);
    db.execute(
        "UPDATE session_evidence SET start_ms=start_ms-1 WHERE session_id='overnight'",
        [],
    )
    .unwrap();
    verify_resume_bindings(&f.stage, req.date, &saved, &owner, &e, &dir).await;
    let position: serde_json::Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(position["commit_limit"], limit);
    assert_eq!(f.stage.join(position["generation"].as_str().unwrap()), dir);
    check_seal_at_same_watermark(&f, req.date, &dir, &saved, &owner, &e).await;
    // Old receipts carried a watermark but no content seal or frozen layout.
    let mut legacy = position.clone();
    for field in ["seal", "layout"] {
        legacy.as_object_mut().unwrap().remove(field);
    }
    let legacy = serde_json::to_vec(&legacy).unwrap();
    fs::write(&pointer, &legacy).unwrap();
    fs::write(dir.join("publication.json"), &legacy).unwrap();
    assert!(
        seal::verify_position(&f.stage, req.date, &legacy, &owner, e.clone())
            .await
            .is_err()
    );
    let (conn, v, day, expected) = candidates();
    let rebuilt = seal::stage(conn, v, &f.stage, &req, "desired:1", day, expected)
        .await
        .unwrap()
        .publish(&owner, |write| write())
        .unwrap();
    let saved = fs::read(&pointer).unwrap();
    assert_eq!(
        seal::verify_position(&f.stage, req.date, &saved, &owner, e.clone())
            .await
            .unwrap(),
        (rebuilt, limit)
    );
    let (stale_db, v, day, expected) = candidates();
    let stale = seal::stage(stale_db, v, &f.stage, &req, "desired:1", day, expected)
        .await
        .unwrap();
    assert!(stale
        .publish(&owner, |_| Err("owner retired".into()))
        .is_err());
    assert_eq!(fs::read(&pointer).unwrap(), saved);
    // Two verified candidates observe the same predecessor. Only one may switch it.
    let (conn, v, day, expected) = candidates();
    let contender = seal::stage(conn, v, &f.stage, &req, "desired:1", day, expected)
        .await
        .unwrap();
    let (conn, v, day, expected) = candidates();
    let winner = seal::stage(conn, v, &f.stage, &req, "desired:1", day, expected)
        .await
        .unwrap();
    let winner_dir = winner.publish(&owner, |write| write()).unwrap();
    let saved = fs::read(&pointer).unwrap();
    assert_eq!(
        contender
            .publish(&owner, |write| write())
            .unwrap_err()
            .to_string(),
        "publication predecessor changed"
    );
    assert_eq!(fs::read(&pointer).unwrap(), saved);
    // Even a writer that observed the new pointer cannot replace it with a lower watermark.
    let (conn, v, mut day, mut expected) = candidates();
    day.commit_limit -= 1;
    expected.day.commit_limit -= 1;
    let behind = seal::stage(conn, v, &f.stage, &req, "desired:1", day, expected)
        .await
        .unwrap();
    assert_eq!(
        behind
            .publish(&owner, |write| write())
            .unwrap_err()
            .to_string(),
        "source precedes published resume position"
    );
    assert_eq!(fs::read(&pointer).unwrap(), saved);
    assert_eq!(
        seal::verify_position(&f.stage, req.date, &saved, &owner, e.clone())
            .await
            .unwrap()
            .0,
        winner_dir
    );
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Force the real pointer rename to fail after the generation is durable.
        // The reader permits reading and writing but denies delete sharing.
        let pin = fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(&pointer)
            .unwrap();
        let (conn, v, day, expected) = candidates();
        let pending = seal::stage(conn, v, &f.stage, &req, "desired:1", day, expected)
            .await
            .unwrap();
        let orphan = pending.directory();
        let failure = pending.publish(&owner, |write| write()).unwrap_err();
        assert!(failure.downcast_ref::<std::io::Error>().is_some());
        drop(pin);
        assert!(orphan.join("publication.json").exists());
        assert_eq!(fs::read(&pointer).unwrap(), saved);
        assert_eq!(
            seal::verify_position(&f.stage, req.date, &saved, &owner, e.clone())
                .await
                .unwrap()
                .0,
            winner_dir
        );
    }
    // The stored receipt alone would still match the published artifact.
    db.execute(
        "UPDATE observations SET number_value=0.5 WHERE series_id='a' AND session_id='am'",
        [],
    )
    .unwrap();
    let mut resume = Fixture::request();
    resume.date = req.date;
    let err = seal::resume(&f.source, &f.stage, resume, "desired:1", &owner, |finish| {
        finish()
    })
    .await
    .unwrap_err();
    assert_eq!(
        err.to_string(),
        "historian rows differ from commit receipts"
    );
    db.execute(
        "UPDATE observations SET number_value=0.125 WHERE series_id='a' AND session_id='am'",
        [],
    )
    .unwrap();
    // Keep collecting on the next day between the frozen snapshot and publication.
    let live = seal::prepare(&f.source, &f.stage, &auto_parent, req.clone(), "desired:1")
        .await
        .unwrap();
    let control = h::query::QueryControl::with_timeout(std::time::Duration::from_secs(10)).unwrap();
    f.writer
        .activate_recording_plan(
            &h::recording_plan::ActivateRecordingPlanRequest {
                activation_id: "start-next".into(),
                expected_applied_revision: 1,
                expected_mapping_revision: 1,
                expected_retention_applied_revision: 1,
                session_id: "next".into(),
                start: ClockStamp {
                    clock_epoch: "next".into(),
                    at_ms: 2 * base,
                },
            },
            &control,
        )
        .unwrap();
    for sequence in 1..=3 {
        let mut sample = tick(sequence, 2 * base + (sequence as i64 - 1) * 1000);
        sample.session_id = "next".into();
        sample.clock_epoch = "next".into();
        f.writer.append_tick(sample).unwrap();
    }
    drop(live.publish(&owner, |write| write()).unwrap());
    check().await.unwrap();
    let fenced = seal::prepare(&f.source, &f.stage, &auto_parent, req.clone(), "desired:1")
        .await
        .unwrap();
    let published = fs::read(&auto_pointer).unwrap();
    db.execute(
        "UPDATE retention_state SET cutoff_ms=?,revision_commit=1 WHERE singleton=1",
        [base + 1],
    )
    .unwrap();
    assert_eq!(
        fenced
            .publish(&owner, |write| write())
            .unwrap_err()
            .to_string(),
        "requested interval intersects retention cutoff"
    );
    assert_eq!(fs::read(&auto_pointer).unwrap(), published);
    db.execute(
        "UPDATE retention_state SET cutoff_ms=NULL,revision_commit=0 WHERE singleton=1",
        [],
    )
    .unwrap();
    let (db2, v, day, e) = candidates();
    let second = seal::stage(db2, v, &f.stage, &req, "desired:1", day, e)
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
    assert!(projection::project_segments(&tx, &mut req, "desired:1").is_err());
    drop(tx);
    drop(db);
    f.finish();
}

mod crash;
mod reclamation;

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

async fn verify_resume_bindings(
    parent: &Path,
    date: LocalDate,
    bytes: &[u8],
    owner: &serde_json::Value,
    expected: &seal::DayEvidence,
    dir: &Path,
) {
    let verified = seal::verify_position(parent, date, bytes, owner, expected.clone())
        .await
        .unwrap();
    assert_eq!(verified, (dir.to_owned(), expected.day.commit_limit));
    for field in [
        "deployment_id",
        "store_id",
        "plan_id",
        "owner_generation",
        "mapping_version",
        "utc_offset_ms",
    ] {
        let mut altered = serde_json::to_value(&expected.day).unwrap();
        // The shared evidence wire format uses snake_case.
        let value = altered.get_mut(field).unwrap();
        *value = if let Some(n) = value.as_i64() {
            (n + 1).into()
        } else {
            "another".into()
        };
        let mut different = expected.clone();
        different.day = serde_json::from_value(altered).unwrap();
        assert!(
            seal::verify_position(parent, date, bytes, owner, different)
                .await
                .is_err(),
            "{field}"
        );
    }
    assert!(seal::verify_position(
        parent,
        date,
        bytes,
        &serde_json::Value::Null,
        expected.clone()
    )
    .await
    .is_err());
    assert!(seal::verify_position(
        parent,
        LocalDate::from_epoch_ms(0, 0),
        bytes,
        owner,
        expected.clone()
    )
    .await
    .is_err());
    let mut swapped: serde_json::Value = serde_json::from_slice(bytes).unwrap();
    swapped["generation"] = uuid::Uuid::new_v4().to_string().into();
    assert!(seal::verify_position(
        parent,
        date,
        &serde_json::to_vec(&swapped).unwrap(),
        owner,
        expected.clone()
    )
    .await
    .is_err());
}

fn register_day_plan(writer: &mut SqliteStore, spec: SessionSpec, revision: u64) {
    use h::recording_plan::*;
    use h::retention::{
        application::{PolicyApplyRequest, PolicyPreparationRequest},
        clock_guard::RetentionClockPolicy,
        policy::CutoffRule,
    };
    let control = h::query::QueryControl::with_timeout(std::time::Duration::from_secs(10)).unwrap();
    let members = spec
        .members
        .into_iter()
        .map(|identity| RecordingMappingMember {
            member_id: format!("m:{}", identity.series_id),
            identity,
        })
        .collect::<Vec<_>>();
    let desired = serde_json::json!({"version":1,"kind":"recordingPlan","planId":"desired:1","revision":revision,"enabled":true,
        "group":{"groupId":"group:1","hubRef":"hub:1","periodMs":members[0].identity.period_ms,"members":members.iter().map(|m|serde_json::json!({"memberId":m.member_id,"externalName":m.identity.external_name,"valueType":m.identity.value_type})).collect::<Vec<_>>()}});
    writer
        .register_recording_mapping(
            &RegisterMappingRequest {
                request_id: format!("register-{revision}"),
                expected_mapping_revision: (revision > 1).then_some(revision - 1),
                mapping: RecordingMapping {
                    hub_ref: "hub:1".into(),
                    hub_instance_id: "hub".into(),
                    members,
                },
            },
            &control,
        )
        .unwrap();
    if revision == 1 {
        let policy = RetentionClockPolicy {
            policy_id: "retain".into(),
            revision: 1,
            cutoff_rule: CutoffRule::Elapsed {
                retain_for_ms: 1000,
            },
            tolerance_ms: 10,
            max_observation_gap_ms: 1000,
            max_cutoff_advance_ms: 500,
            initial_cutoff_ceiling_ms: Some(2000),
        };
        let preview = writer
            .preview_retention_policy_application(
                &PolicyPreparationRequest {
                    proposed_policy: policy.clone(),
                    reference_wall_ms: 3000,
                },
                &control,
            )
            .unwrap();
        writer
            .apply_retention_policy(
                &PolicyApplyRequest {
                    request_id: "retention".into(),
                    expected_applied_revision: None,
                    expected_preview_snapshot_commit: preview.snapshot_commit,
                    reference_wall_ms: 3000,
                    proposed_policy: policy,
                },
                &control,
            )
            .unwrap();
    }
    writer
        .apply_recording_plan(
            &ApplyRecordingPlanRequest {
                request_id: format!("apply-{revision}"),
                expected_applied_revision: (revision > 1).then_some(revision - 1),
                desired,
                expected_mapping_revision: Some(revision),
                expected_retention_applied_revision: Some(1),
            },
            &control,
        )
        .unwrap();
}

#[test]
fn midnight_between_scheduled_samples_checks_the_first_due_sample() {
    let mut fixture = Fixture::new();
    fixture.writer.append_tick(tick(2, 2000)).unwrap();
    let mut db = fixture.db();
    let tx = db.transaction().unwrap();
    let (mut day, _) = snapshot(&tx, &Fixture::request()).unwrap();
    day.gaps.clear();
    for sample in &mut day.observations {
        sample.sample_time_ms -= 500;
    }
    // The -500 sample belongs to yesterday. Today's samples are at 500 and 1500.
    seal::check_slots(&day, -500, 0, 2500, "clock").unwrap();
    day.observations.retain(|o| o.sample_time_ms != 500);
    assert!(seal::check_slots(&day, -500, 0, 2500, "clock").is_err());
    drop(tx);
    drop(db);
    fixture.finish();
}

async fn check_seal_at_same_watermark(
    f: &Fixture,
    date: LocalDate,
    dir: &Path,
    saved: &[u8],
    owner: &serde_json::Value,
    day: &seal::DayEvidence,
) {
    let mut different = day.clone();
    let sample = different
        .day
        .observations
        .iter_mut()
        .find(|o| o.series_id == "a")
        .unwrap();
    sample.value = Some(c::Value::Number(0.75));
    let substitute = f.root.join("substitute");
    c::stage_day(&substitute, date, &config(&different.day), &different.day)
        .await
        .unwrap();
    let name = format!("{}-001.sqlite3", date.to_yyyymmdd());
    let original = fs::read(dir.join(&name)).unwrap();
    fs::copy(substitute.join(&name), dir.join(&name)).unwrap();
    assert!(
        seal::verify_position(&f.stage, date, saved, owner, different)
            .await
            .is_err()
    );
    fs::write(dir.join(&name), original).unwrap();
    let mut layout: serde_json::Value = serde_json::from_slice(saved).unwrap();
    layout["layout"]["V1"][0]["group_key"] = "wrong-group".into();
    let changed = serde_json::to_vec(&layout).unwrap();
    fs::write(dir.join("publication.json"), &changed).unwrap();
    assert!(
        seal::verify_position(&f.stage, date, &changed, owner, day.clone())
            .await
            .is_err()
    );
    fs::write(dir.join("publication.json"), saved).unwrap();
}

#[test]
fn historical_activations_partition_a_changed_plan_and_mapping() {
    let (f, mut req) = completed_day(200, Some("pm"));
    let mut db = f.db();
    let tx = db.transaction().unwrap();
    let segments = projection::project_segments(&tx, &mut req, "desired:1").unwrap();
    assert_eq!(segments.len(), 2);
    let noon = 86_400_000 + 43_200_000;
    for (index, (day, expected)) in segments.iter().enumerate() {
        assert_eq!(*day, expected.day);
        assert_eq!(day.mapping_version, index as u64 + 1);
        assert_eq!(day.mappings[0].period_ms, 1000 * (index as u32 + 1));
    }
    let (morning, evidence) = &segments[0];
    assert_eq!(evidence.windows.len(), 2);
    assert_eq!(morning.mappings[1].series_id, "b");
    assert!(morning
        .observations
        .iter()
        .all(|row| row.sample_time_ms < noon));
    let (afternoon, evidence) = &segments[1];
    assert_eq!(evidence.windows[0].start_ms, noon);
    assert_eq!(afternoon.mappings[1].series_id, "c");
    assert_eq!(afternoon.observations.len(), 2);
    assert!(afternoon
        .observations
        .iter()
        .all(|row| row.sample_time_ms == noon));
    assert_eq!(afternoon.gaps.len(), 2);
    tx.execute_batch("SAVEPOINT original_mapping").unwrap();
    tx.execute("UPDATE recording_mapping_revisions SET request_json=(SELECT request_json FROM recording_mapping_revisions WHERE mapping_revision=2) WHERE mapping_revision=1",[]).unwrap();
    assert!(projection::project_segments(&tx, &mut req, "desired:1").is_err());
    tx.execute_batch("ROLLBACK TO original_mapping; RELEASE original_mapping")
        .unwrap();
    tx.execute(
        "DELETE FROM recording_activations WHERE session_id='am'",
        [],
    )
    .unwrap();
    assert!(projection::project_segments(&tx, &mut req, "desired:1").is_err());
    drop(tx);
    drop(db);
    f.finish();
}

#[tokio::test]
async fn intraday_publication_reopens_all_parts_and_preserves_old_pointer_on_failure() {
    let (f, req) = completed_day(200, Some("pm"));
    let parent = f.stage.join("day");
    let owner = serde_json::json!({"ownerEpoch":1});
    let prepare = || seal::prepare(&f.source, &f.stage, &parent, req.clone(), "desired:1");
    let resume = || {
        seal::resume(
            &f.source,
            &parent,
            req.clone(),
            "desired:1",
            &owner,
            |check| check(),
        )
    };
    let lease = prepare()
        .await
        .unwrap()
        .publish(&owner, |write| write())
        .unwrap();
    let root = lease.path().join("parts");
    let morning = c::day_part_dir(&root, 0);
    let afternoon = c::day_part_dir(&root, 1);
    let first = c::read_day(&morning, req.date).await.unwrap();
    let second = c::read_day(&afternoon, req.date).await.unwrap();
    assert_eq!(first.to_ms, second.from_ms);
    assert_ne!(first.plan_version, second.plan_version);
    assert_ne!(first.mapping_version, second.mapping_version);
    let (reader, watermark) = resume().await.unwrap().unwrap();
    assert_eq!(watermark, first.commit_limit);
    assert_eq!(reader.path(), lease.path());
    let file = format!("{}-001.sqlite3", req.date.to_yyyymmdd());
    let data = fs::read(afternoon.join(&file)).unwrap();
    fs::copy(morning.join(&file), afternoon.join(&file)).unwrap();
    assert!(resume().await.is_err());
    fs::write(afternoon.join(&file), data).unwrap();
    let candidate = prepare().await.unwrap();
    let saved = fs::read(parent.join("published.json")).unwrap();
    let db = f.db();
    db.execute(
        "UPDATE session_evidence SET start_ms=start_ms+1 WHERE session_id='pm'",
        [],
    )
    .unwrap();
    assert!(candidate.publish(&owner, |write| write()).is_err());
    assert!(prepare().await.is_err());
    db.execute(
        "UPDATE session_evidence SET start_ms=start_ms-2 WHERE session_id='pm'",
        [],
    )
    .unwrap();
    assert!(prepare().await.is_err());
    db.execute(
        "UPDATE session_evidence SET start_ms=start_ms+1 WHERE session_id='pm'",
        [],
    )
    .unwrap();
    db.execute(
        "DELETE FROM observations WHERE session_id='pm' AND series_id='c'",
        [],
    )
    .unwrap();
    assert!(prepare().await.is_err());
    assert!(resume().await.is_err());
    assert_eq!(fs::read(parent.join("published.json")).unwrap(), saved);
    drop((reader, lease, db));
    f.finish();
}

#[tokio::test]
async fn first_revision_can_end_before_its_first_sample_of_the_day() {
    let (f, req) = completed_day(500, Some("am"));
    let parent = f.stage.join("day");
    let owner = serde_json::json!({"ownerEpoch":1});
    let published = seal::prepare(&f.source, &f.stage, &parent, req.clone(), "desired:1")
        .await
        .unwrap()
        .publish(&owner, |write| write())
        .unwrap();
    let first = c::read_day(
        &c::day_part_dir(&published.path().join("parts"), 0),
        req.date,
    )
    .await
    .unwrap();
    assert_eq!(first.to_ms - first.from_ms, 500);
    assert_eq!(first.session_members.len(), 2);
    assert!(first.observations.is_empty() && first.gaps.is_empty());
    let second = c::read_day(
        &c::day_part_dir(&published.path().join("parts"), 1),
        req.date,
    )
    .await
    .unwrap();
    assert_eq!(second.from_ms, first.to_ms);
    assert!(second
        .observations
        .iter()
        .any(|o| o.sample_time_ms == first.to_ms));
    let (reader, n) = seal::resume(&f.source, &parent, req, "desired:1", &owner, |check| {
        check()
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(n, first.commit_limit);
    drop((published, reader));
    f.finish();
}

mod load;

#[test]
fn prior_interrupted_session_blocks_even_a_fully_covered_following_day() {
    let (f, mut request) = completed_day(200, None);
    let mut db = f.db();
    let tx = db.transaction().unwrap();
    assert!(projection::project_segments(&tx, &mut request, "desired:1").is_ok());
    // Reproduce the stale session left by reopening the store after a worker failure.
    // Keep the following day's three closed sessions and all their evidence intact.
    assert_eq!(
        tx.execute(
            "UPDATE sessions SET state='interrupted' WHERE session_id='test'",
            []
        )
        .unwrap(),
        1
    );
    assert_eq!(
        tx.execute(
            "UPDATE session_evidence SET end_ms=NULL WHERE session_id='test'",
            []
        )
        .unwrap(),
        1
    );
    for day in [0, 86_400_000] {
        request.date = LocalDate::from_epoch_ms(day, 0);
        assert_eq!(
            projection::project_segments(&tx, &mut request, "desired:1")
                .unwrap_err()
                .to_string(),
            "day seal deferred: interrupted session test has insufficient stop or successor evidence before day start"
        );
    }
    tx.rollback().unwrap();
    drop(db);
    f.finish();
}

#[tokio::test]
async fn terminal_clock_and_successor_protect_following_day_publication() {
    let midnight = 86_400_000;
    let (f, req) = covered_day(200, None, Some(midnight - 501), -500);
    let parent = f.stage.join("day");
    let owner = serde_json::json!({"ownerEpoch":1});
    let prepare = || seal::prepare(&f.source, &f.stage, &parent, req.clone(), "desired:1");
    let resume = || {
        seal::resume(
            &f.source,
            &parent,
            req.clone(),
            "desired:1",
            &owner,
            |check| check(),
        )
    };
    let mut prior = req.clone();
    prior.date = LocalDate::from_epoch_ms(0, 0);
    assert!(
        seal::prepare(&f.source, &f.stage, &parent, prior, "desired:1")
            .await
            .is_err()
    );
    let published = prepare()
        .await
        .unwrap()
        .publish(&owner, |write| write())
        .unwrap();
    let (reader, watermark) = resume().await.unwrap().unwrap();
    assert_eq!(reader.path(), published.path());
    let day = c::read_day(reader.path(), req.date).await.unwrap();
    assert_eq!(day.commit_limit, watermark);
    assert_eq!(
        (
            day.observations.len(),
            day.gaps.len(),
            day.session_members.len()
        ),
        (4, 4, 6)
    );
    let saved = fs::read(parent.join("published.json")).unwrap();
    for change in [
        "UPDATE recording_stopped_clocks SET observed_ms=86400000",
        "UPDATE recording_stopped_clocks SET observed_ms=86399999",
        "UPDATE recording_stopped_clocks SET observed_ms=999",
        "UPDATE recording_stopped_clocks SET last_sequence=last_sequence+1",
        "UPDATE recording_stopped_clocks SET clock_epoch='other'",
        "UPDATE recording_stopped_clocks SET witness_commit=begin_commit",
        "DELETE FROM recording_stopped_clocks",
    ] {
        let candidate = prepare().await.unwrap();
        let db = f.db();
        db.execute_batch("CREATE TEMP TABLE original AS SELECT * FROM recording_stopped_clocks")
            .unwrap();
        db.execute(change, []).unwrap();
        assert!(
            candidate.publish(&owner, |write| write()).is_err(),
            "{change}"
        );
        assert!(resume().await.is_err(), "{change}");
        assert_eq!(fs::read(parent.join("published.json")).unwrap(), saved);
        db.execute_batch("DELETE FROM recording_stopped_clocks; INSERT INTO recording_stopped_clocks SELECT * FROM original").unwrap();
    }
    // An inconsistent end must not hide the interrupted writer from the range scan.
    let db = f.db();
    db.execute(
        "UPDATE session_evidence SET end_ms=2000 WHERE session_id='test'",
        [],
    )
    .unwrap();
    assert!(resume().await.is_err());
    assert_eq!(fs::read(parent.join("published.json")).unwrap(), saved);
    drop(db);
    drop((reader, published));
    f.finish();
}

#[test]
fn resumed_at_midnight_requires_a_strictly_earlier_stop_witness() {
    const MIDNIGHT: i64 = 86_400_000;
    for (observed, allowed) in [
        (MIDNIGHT - 1, true),
        (MIDNIGHT, false),
        (MIDNIGHT + 1, false),
    ] {
        let (f, mut req) = covered_day(200, None, Some(observed), 0);
        let mut db = f.db();
        let tx = db.transaction().unwrap();
        assert_eq!(
            projection::project_segments(&tx, &mut req, "desired:1").is_ok(),
            allowed
        );
        tx.rollback().unwrap();
        drop(db);
        f.finish();
    }
}
