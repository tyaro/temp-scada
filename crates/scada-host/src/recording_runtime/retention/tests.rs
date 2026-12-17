//! The deletion itself over a temporary store with a clock that only moves
//! when asked; the commands are tested in `recording_control`.
use super::*;
use scada_historian::store::retention::application::{
    PolicyApplyRequest, PolicyPreparationRequest,
};
use scada_historian::store::{
    IdentityDescriptor, ObservationValue, Quality, SessionSpec, Source, SourceEpoch, StoreIdentity,
    Tick, TickObservation, ValueType,
};

const DAY: i64 = 24 * 60 * 60 * 1000;
/// The retention period of these stores: one day.
const RETAIN: i64 = DAY;

struct TempStore {
    dir: std::path::PathBuf,
    store: Option<SqliteStore>,
}
impl Drop for TempStore {
    fn drop(&mut self) {
        self.store.take();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A clock at `wall`; every sample moves it by `step` ms, and a pause by its
/// length. `jump` is added to the wall clock alone from sample `jump_at` on.
struct TestClock {
    wall: i64,
    mono: u64,
    step: u64,
    samples: usize,
    jump_at: usize,
    jump: i64,
}
impl TestClock {
    fn at(wall: i64) -> Self {
        Self {
            wall,
            mono: 0,
            step: 10,
            samples: 0,
            jump_at: usize::MAX,
            jump: 0,
        }
    }
}
impl RetentionClock for TestClock {
    fn sample(&mut self) -> ClockSample {
        self.samples += 1;
        self.pause(Duration::from_millis(self.step));
        let jump = if self.samples >= self.jump_at {
            self.jump
        } else {
            0
        };
        ClockSample {
            clock_epoch: "epoch".into(),
            wall_time_ms: self.wall + jump,
            monotonic_ms: self.mono,
            trusted: true,
        }
    }
    fn pause(&mut self, time: Duration) {
        self.wall += time.as_millis() as i64;
        self.mono += time.as_millis() as u64;
    }
}

fn descriptor(series: usize) -> IdentityDescriptor {
    IdentityDescriptor {
        series_id: format!("series-{series:02}"),
        hub_instance_id: "hub-a".into(),
        incarnation_id: format!("incarnation-{series:02}"),
        external_name: format!("Line1.Temperature{series:02}"),
        segment_id: format!("segment-{series:02}"),
        value_type: ValueType::Number,
        unit: None,
        period_ms: 1000,
        source: Source::Real,
    }
}

fn record(store: &mut SqliteStore, session: &str, times: &[i64]) {
    record_series(store, session, times, 1);
}

fn record_series(store: &mut SqliteStore, session: &str, times: &[i64], series: usize) {
    store
        .begin_session(SessionSpec {
            session_id: session.into(),
            members: (0..series).map(descriptor).collect(),
        })
        .unwrap();
    for (n, at) in times.iter().enumerate() {
        store
            .append_tick(Tick {
                session_id: session.into(),
                sequence: n as u64 + 1,
                clock_epoch: "epoch".into(),
                sample_time_ms: *at,
                ingested_at_ms: *at,
                observations: (0..series)
                    .map(|series| TickObservation {
                        series_id: format!("series-{series:02}"),
                        source_time_ms: Some(*at),
                        quality: Some(Quality::Good),
                        source: Some(Source::Real),
                        value: Some(ObservationValue::Number(n as f64)),
                        reason: None,
                        source_epoch: Some(SourceEpoch {
                            hub_instance_id: "hub-a".into(),
                            run_id: Some(1),
                            catalog_revision: 1,
                            sdk_generation: 1,
                        }),
                    })
                    .collect(),
            })
            .unwrap();
    }
}

fn store(times: &[i64]) -> TempStore {
    let dir = std::env::temp_dir().join(format!("scada-host-retention-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let identity = StoreIdentity {
        store_id: "store".into(),
        deployment_id: "deployment".into(),
    };
    let mut store = SqliteStore::create(dir.join("db"), identity).unwrap();
    let mut policy = setup::default_retention_policy();
    policy.cutoff_rule = CutoffRule::Elapsed {
        retain_for_ms: RETAIN as u64,
    };
    let preview = store
        .preview_retention_policy_application(
            &PolicyPreparationRequest {
                proposed_policy: policy.clone(),
                reference_wall_ms: 0,
            },
            &setup::control(),
        )
        .unwrap();
    store
        .apply_retention_policy(
            &PolicyApplyRequest {
                request_id: "policy".into(),
                expected_applied_revision: preview.expected_applied_revision,
                expected_preview_snapshot_commit: preview.snapshot_commit,
                proposed_policy: policy,
                reference_wall_ms: 0,
            },
            &setup::control(),
        )
        .unwrap();
    if !times.is_empty() {
        record(&mut store, "recording", times);
        store.close_session("recording").unwrap();
    }
    TempStore {
        dir,
        store: Some(store),
    }
}

fn new(confirmed_cutoff_ms: i64, expected_fence_ms: Option<i64>) -> RetentionRequest {
    RetentionRequest::New {
        confirmed_cutoff_ms,
        expected_fence_ms,
    }
}

fn go(
    store: &mut TempStore,
    request: RetentionRequest,
    clock: &mut TestClock,
) -> Result<RetentionRun, Refused> {
    run(
        store.store.as_mut().unwrap(),
        &new_retention_run_id(),
        request,
        clock,
        &AtomicBool::new(false),
    )
}

fn view(store: &mut TempStore) -> RetentionOverview {
    overview(store.store.as_mut().unwrap()).unwrap()
}

/// Begins a job up to `cutoff` and removes one tick of it.
fn interrupt(store: &mut TempStore, cutoff: i64) {
    let store = store.store.as_mut().unwrap();
    store
        .begin_retention_job(
            JobRequest {
                job_id: "job".into(),
                cutoff_ms: cutoff,
                expected_cutoff_ms: None,
            },
            &setup::control(),
        )
        .unwrap();
    let step = JobStepRequest {
        job_id: "job".into(),
        step: 1,
        max_ticks: 1,
    };
    let receipt = store.step_retention_job(step, &setup::control()).unwrap();
    assert!(!receipt.completed);
}

#[test]
fn the_first_deletion_reaches_the_confirmed_cutoff_a_day_at_a_time() {
    // One record every six hours for five days.
    let times: Vec<i64> = (0..20).map(|n| n * DAY / 4).collect();
    let mut db = store(&times);
    let mut clock = TestClock::at(5 * DAY);
    let cutoff = 3 * DAY + 1;
    let done = go(&mut db, new(cutoff, None), &mut clock).unwrap();
    assert_eq!(done.end, RetentionEnd::Completed);
    assert_eq!((done.deleted_ticks, done.fence_ms), (13, Some(cutoff)));
    assert!(!done.job_pending);
    let after = view(&mut db);
    assert_eq!(after.oldest_sample_ms, Some(3 * DAY + DAY / 4));
    // Days 0, 1 and 2, then the last millisecond: four begins and four steps
    // after the policy, 20 ticks, a session start and an end.
    assert_eq!(after.recovery.snapshot_commit, 1 + 22 + 8);
}

#[test]
fn a_hundred_days_without_records_are_crossed() {
    let mut db = store(&[0, 1000]);
    let mut clock = TestClock::at(2 * DAY);
    let first = go(&mut db, new(DAY, None), &mut clock).unwrap();
    assert_eq!(
        (first.end, first.deleted_ticks),
        (RetentionEnd::Completed, 2)
    );
    record(db.store.as_mut().unwrap(), "later", &[101 * DAY, 103 * DAY]);
    db.store.as_mut().unwrap().close_session("later").unwrap();
    let mut clock = TestClock::at(103 * DAY);
    let done = go(&mut db, new(102 * DAY, Some(DAY)), &mut clock).unwrap();
    assert_eq!(done.end, RetentionEnd::Completed);
    assert_eq!((done.deleted_ticks, done.fence_ms), (1, Some(102 * DAY)));
    assert_eq!(view(&mut db).oldest_sample_ms, Some(103 * DAY));
}

#[test]
fn only_what_was_confirmed_is_deleted() {
    let mut db = store(&[0, 1000, DAY]);
    let mut clock = TestClock::at(2 * DAY);
    for request in [
        // More than the period allows at this clock.
        new(DAY + 60_000, None),
        // A fence that is not there.
        new(1500, Some(500)),
        // No job is unfinished.
        RetentionRequest::Resume {
            job_id: "job".into(),
            cutoff_ms: 1500,
        },
    ] {
        assert_eq!(go(&mut db, request, &mut clock), Err(Refused::Changed));
    }
    interrupt(&mut db, 1500);
    let before = view(&mut db);
    for request in [
        // A new deletion does not finish the other job.
        new(DAY, None),
        RetentionRequest::Resume {
            job_id: "other".into(),
            cutoff_ms: 1500,
        },
        RetentionRequest::Resume {
            job_id: "job".into(),
            cutoff_ms: DAY,
        },
    ] {
        assert_eq!(go(&mut db, request, &mut clock), Err(Refused::Changed));
    }
    assert_eq!(view(&mut db), before);

    // The job ends at its own cutoff, and no new one starts.
    let resume = RetentionRequest::Resume {
        job_id: "job".into(),
        cutoff_ms: 1500,
    };
    let done = go(&mut db, resume.clone(), &mut clock).unwrap();
    assert_eq!(done.end, RetentionEnd::Completed);
    assert_eq!((done.deleted_ticks, done.fence_ms), (1, Some(1500)));
    assert_eq!(view(&mut db).oldest_sample_ms, Some(DAY));
    // Confirmed again after it ended, or a cutoff already passed.
    assert_eq!(go(&mut db, resume, &mut clock), Err(Refused::Changed));
    assert_eq!(
        go(&mut db, new(1500, Some(1500)), &mut clock),
        Err(Refused::Changed)
    );
}

#[test]
fn a_recording_session_is_not_touched() {
    let mut db = store(&[]);
    record(db.store.as_mut().unwrap(), "active", &[0]);
    let mut clock = TestClock::at(2 * DAY);
    assert_eq!(
        go(&mut db, new(DAY, None), &mut clock),
        Err(Refused::NotAllowed)
    );
}

#[test]
fn a_clock_that_jumps_starts_no_job() {
    for jump in [DAY, -1_500, 60_000] {
        let mut db = store(&[0, 1000]);
        let mut clock = TestClock {
            jump_at: 2,
            jump,
            ..TestClock::at(2 * DAY)
        };
        let before = view(&mut db);
        let done = go(&mut db, new(DAY, None), &mut clock).unwrap();
        assert_eq!(done.end, RetentionEnd::Failed("clock_unstable"), "{jump}");
        assert_eq!((done.deleted_ticks, done.job_pending), (0, false));
        assert_eq!(view(&mut db), before);
    }
}

#[test]
fn time_and_exit_stop_between_two_jobs() {
    let times: Vec<i64> = (0..5).map(|n| n * DAY).collect();
    // Each sample takes two minutes: the first job starts, the second does not.
    let mut db = store(&times);
    let mut clock = TestClock {
        step: 2 * 60 * 1000,
        ..TestClock::at(5 * DAY)
    };
    let done = go(&mut db, new(4 * DAY, None), &mut clock).unwrap();
    assert_eq!(done.end, RetentionEnd::Remaining("time"));
    assert_eq!((done.deleted_ticks, done.fence_ms), (1, Some(DAY)));
    assert!(!done.job_pending);
    // The rest is confirmed again over the new fence.
    let done = go(
        &mut db,
        new(4 * DAY, Some(DAY)),
        &mut TestClock::at(5 * DAY),
    )
    .unwrap();
    assert_eq!((done.end, done.deleted_ticks), (RetentionEnd::Completed, 3));

    let mut db = store(&times);
    let done = run(
        db.store.as_mut().unwrap(),
        &new_retention_run_id(),
        new(4 * DAY, None),
        &mut TestClock::at(5 * DAY),
        &AtomicBool::new(true),
    )
    .unwrap();
    assert_eq!(done.end, RetentionEnd::Remaining("cancelled"));
    assert_eq!((done.deleted_ticks, done.job_pending), (0, false));
}

#[test]
fn the_preview_shows_a_new_deletion_or_the_unfinished_one() {
    let mut db = store(&[0, 1000, DAY]);
    let seen = preview(&view(&mut db), 2 * DAY);
    assert_eq!(
        seen,
        json!({"kind": "new", "nowMs": 2 * DAY, "cutoffMs": DAY, "fenceMs": null,
            "oldestMs": 0, "latestMs": DAY, "policyId": "retention:default",
            "retainForMs": RETAIN})
    );
    interrupt(&mut db, 1500);
    assert_eq!(
        preview(&view(&mut db), 2 * DAY),
        json!({"kind": "resume", "jobId": "job", "nowMs": 2 * DAY, "cutoffMs": 1500,
            "fenceMs": null, "oldestMs": 1000, "latestMs": DAY, "deletedTicks": 1,
            "policyId": "retention:default", "retainForMs": RETAIN})
    );
}

#[test]
fn a_request_names_its_kind_and_nothing_else() {
    let parse = |value: Value| serde_json::from_value::<RetentionRequest>(value).ok();
    assert_eq!(
        parse(json!({"kind": "new", "confirmedCutoffMs": 5, "expectedFenceMs": null})),
        Some(new(5, None))
    );
    assert_eq!(
        parse(json!({"kind": "resume", "jobId": "job", "cutoffMs": 5})),
        Some(RetentionRequest::Resume {
            job_id: "job".into(),
            cutoff_ms: 5
        })
    );
    for refused in [
        json!({}),
        json!({"kind": "new"}),
        json!({"kind": "resume", "jobId": "job", "cutoffMs": 5, "confirmedCutoffMs": 9}),
    ] {
        assert_eq!(parse(refused), None);
    }
}

#[test]
fn a_step_past_the_stores_limits_is_retried_with_fewer_ticks() {
    // 1024 ticks of 8 series are more rows than one step may read; 512 fit.
    let times: Vec<i64> = (0..1100).collect();
    let mut db = store(&[]);
    let store = db.store.as_mut().unwrap();
    record_series(store, "wide", &times, 8);
    store.close_session("wide").unwrap();
    let job = JobRequest {
        job_id: "job".into(),
        cutoff_ms: 1100,
        expected_cutoff_ms: None,
    };
    store.begin_retention_job(job, &setup::control()).unwrap();
    let full = JobStepRequest {
        job_id: "job".into(),
        step: 1,
        max_ticks: 1024,
    };
    let refused = store.step_retention_job(full, &setup::control());
    assert!(
        matches!(refused, Err(StoreError::Control(QueryError::WorkLimit))),
        "{refused:?}"
    );
    let mut deleted = 0;
    assert_eq!(finish(store, "job", 1, 1024, &mut deleted), Ok(()));
    assert_eq!(deleted, 1100);
    let after = view(&mut db);
    assert_eq!(
        (after.oldest_sample_ms, after.recovery.active_job),
        (None, None)
    );
}

/// The audit rows of the deletions, oldest first: actor, action, entity and
/// the detail.
async fn audit_rows(dir: &std::path::Path) -> Vec<(String, String, String, Value)> {
    let options =
        sqlx::sqlite::SqliteConnectOptions::new().filename(dir.join(crate::auth::AUTH_DB_FILE));
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    let rows: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT actor_username, action, entity_id, detail FROM audit_log \
         WHERE action LIKE 'retention_run%' ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    pool.close().await;
    rows.into_iter()
        .map(|(who, action, entity, detail)| {
            (who, action, entity, serde_json::from_str(&detail).unwrap())
        })
        .collect()
}

#[tokio::test]
async fn a_deletion_cut_off_by_the_exit_keeps_who_started_it() {
    use crate::auth::Role;
    use crate::auth_phase::AuthHost;
    use crate::desktop_auth::DesktopAuth;
    use crate::recording_control;
    use std::sync::Arc;
    const PASSWORD: &str = "test-password-1";

    let temp = TempStore {
        dir: std::env::temp_dir().join(format!("scada-host-retention-{}", uuid::Uuid::new_v4())),
        store: None,
    };
    let dir = &temp.dir;
    std::fs::create_dir_all(dir).unwrap();
    let runtime = RecordingRuntime::start(dir, "deployment");
    let identity = runtime.identity().unwrap().store_identity();
    drop(runtime);

    // Admin a confirms; one step is committed and the process ends.
    let auth = DesktopAuth::new(Arc::new(AuthHost::start(dir).await.unwrap()));
    for name in ["admin-a", "admin-b"] {
        auth.users_create(name, PASSWORD, name, Role::Admin)
            .await
            .unwrap();
    }
    auth.transition_to_operational("admin-a", PASSWORD)
        .await
        .unwrap();
    let confirmed = json!({"kind": "new", "confirmedCutoffMs": 1500, "expectedFenceMs": null});
    let run_a = new_retention_run_id();
    let actor = auth
        .auth()
        .auth()
        .require_role(Role::Admin, "recording")
        .await
        .unwrap();
    let who = actor.session.identity();
    assert!(recording_control::retention_started(&auth, who, &run_a, &confirmed).await);
    let store_dir = dir.join(crate::recording_runtime::STORE_DIR);
    let mut store = SqliteStore::open_existing(&store_dir, &identity).unwrap();
    record(&mut store, "recording", &[0, 1000, 2000]);
    store.close_session("recording").unwrap();
    let job = job_id(&run_a, 1);
    let begin = JobRequest {
        job_id: job.clone(),
        cutoff_ms: 1500,
        expected_cutoff_ms: None,
    };
    store.begin_retention_job(begin, &setup::control()).unwrap();
    let step = JobStepRequest {
        job_id: job.clone(),
        step: 1,
        max_ticks: 1,
    };
    store.step_retention_job(step, &setup::control()).unwrap();
    drop((store, actor, auth));

    // After the restart admin b ends it.
    let auth = DesktopAuth::new(Arc::new(AuthHost::start(dir).await.unwrap()));
    assert!(auth.login("admin-b", PASSWORD).await.unwrap().success);
    let runtime = RecordingRuntime::start(dir, "deployment");
    let seen = recording_control::retention_preview(&auth, &runtime)
        .await
        .unwrap();
    assert_eq!(seen["jobId"], json!(job));
    let resume = json!({"kind": "resume", "jobId": job, "cutoffMs": 1500});
    let done = recording_control::retention_run(&auth, &runtime, resume.clone(), None)
        .await
        .unwrap();
    assert_eq!(done["run"]["outcome"], "completed");

    let rows = audit_rows(dir).await;
    let seen: Vec<_> = rows
        .iter()
        .map(|(who, action, _, _)| (who.as_str(), action.as_str()))
        .collect();
    assert_eq!(
        seen,
        [
            ("admin-a", "retention_run_start"),
            ("admin-b", "retention_run_start"),
            ("admin-b", "retention_run"),
        ]
    );
    // a's run has no outcome; b's request names the job of a's run.
    assert_eq!((&rows[0].2, &rows[0].3["request"]), (&run_a, &confirmed));
    assert_eq!(rows[1].3["request"], resume);
    assert!(job.starts_with(&run_a));
    assert_eq!(rows[1].2, rows[2].2);
    assert_ne!(rows[1].2, run_a);
    drop((runtime, auth));
}
