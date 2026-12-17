//! Deleting old records through the runtime
//! (historian-retention-compaction design §5.1): only while nothing records,
//! and an unfinished job keeps recording from starting until it is ended.
use super::owner::{owned, Owned};
use super::*;
use crate::auth_phase::AuthHost;
use crate::recording_gate::{RecordingGate, NO_RECORDING_RUN};
use crate::recording_runtime::{RetentionEnd, RetentionRequest, RetentionRun};
use scada_historian::store::retention::clock_guard::CutoffRule;
use scada_historian::store::retention::jobs::JobRequest;

async fn run(o: &Owned, request: RetentionRequest) -> Result<RetentionRun, SetupFailure> {
    let lock = o.auth.gate().await;
    let run_id = crate::recording_runtime::new_retention_run_id();
    o.runtime
        .retention_run(Some(&o.gate), &lock, &run_id, request)
        .await
}

async fn active_session(o: &Owned) -> Option<String> {
    let ready = o.runtime.state.as_ref().ok().unwrap();
    crate::recording_runtime::with_history_reader(ready, |reader, control| {
        reader.recording_resume_state(control)
    })
    .await
    .unwrap()
    .recovery
    .active_session_id
}

async fn resume(o: &Owned) -> Result<&'static str, SetupFailure> {
    let lock = o.auth.gate().await;
    o.runtime
        .resume(Some(&o.gate), &lock, o._hub.client(), o._hub.client())
        .await
}

/// The host after a restart; `between` changes the DB while no host runs.
async fn restart(o: Owned, between: impl FnOnce(&mut SqliteStore)) -> Owned {
    let lock = o.auth.gate().await;
    o.runtime
        .exit(Some(&o.gate), &lock, Duration::from_secs(10))
        .await;
    drop(lock);
    let identity = o.runtime.identity().unwrap().store_identity();
    let Owned {
        dir,
        _hub,
        project,
        runtime,
        gate,
        auth,
    } = o;
    drop((gate, auth, runtime));
    let mut store = SqliteStore::open_existing(dir.0.join(STORE_DIR), &identity).unwrap();
    between(&mut store);
    drop(store);
    let auth = Arc::new(AuthHost::start(&dir.0).await.unwrap());
    let gate = Arc::new(RecordingGate::empty(auth.clone(), NO_RECORDING_RUN));
    let runtime = RecordingRuntime::start(&dir.0, "deployment-a");
    Owned {
        dir,
        _hub,
        project,
        runtime,
        gate,
        auth,
    }
}

#[tokio::test]
async fn old_records_are_deleted_only_while_nothing_records() {
    let o = owned().await;
    wait_points(&o.runtime, &o.project, 1).await;
    // The preview reads while the recording runs under its root.
    let seen = o.runtime.retention_preview().await.unwrap();
    assert_eq!(seen["kind"], "new");
    assert_eq!(seen["retainForMs"], setup::DEFAULT_RETENTION_MS);
    assert_eq!(seen["fenceMs"], Value::Null);
    let cutoff = seen["cutoffMs"].as_i64().unwrap();
    assert!(seen["oldestMs"].as_i64().unwrap() > cutoff);
    let request = RetentionRequest::New {
        confirmed_cutoff_ms: cutoff,
        expected_fence_ms: None,
    };
    assert_eq!(
        run(&o, request.clone()).await,
        Err(SetupFailure::NotAllowed)
    );
    assert_eq!(o.gate.slot().map(|i| i.generation), Ok(1));

    // Only the recording that was confirmed is stopped.
    let session = active_session(&o).await.unwrap();
    let lock = o.auth.gate().await;
    assert_eq!(
        o.runtime
            .stop_session(&o.gate, &lock, "session:other")
            .await,
        Err(crate::recording_runtime::StopFailure::Changed)
    );
    assert_eq!(o.gate.slot().map(|i| i.generation), Ok(1));
    drop(lock);
    assert_eq!(active_session(&o).await.as_ref(), Some(&session));
    let lock = o.auth.gate().await;
    assert_eq!(
        o.runtime.stop_session(&o.gate, &lock, &session).await,
        Ok("joined")
    );
    // It ended: the same request no longer names a recording.
    assert_eq!(
        o.runtime.stop_session(&o.gate, &lock, &session).await,
        Err(crate::recording_runtime::StopFailure::Changed)
    );
    drop(lock);
    let done = run(&o, request.clone()).await.unwrap();
    assert_eq!(done.end, RetentionEnd::Completed);
    assert_eq!((done.deleted_ticks, done.fence_ms), (0, Some(cutoff)));
    // The same confirmation again: the fence moved.
    assert_eq!(run(&o, request).await, Err(SetupFailure::RetentionChanged));
    // The writer is back: the recording starts again and is read again.
    assert_eq!(resume(&o).await, Ok("running"));
    wait_points(&o.runtime, &o.project, 1).await;
}

#[tokio::test]
async fn one_call_stops_deletes_and_resumes_before_a_waiting_logout() {
    use crate::auth::Role;
    use crate::desktop_auth::DesktopAuth;
    use crate::recording_control::{retention_run, RetentionRecording};
    const PASSWORD: &str = "test-password-1";
    let o = owned().await;
    wait_points(&o.runtime, &o.project, 1).await;
    let auth = DesktopAuth::with_gate(o.gate.clone());
    auth.users_create("admin-a", PASSWORD, "admin-a", Role::Admin)
        .await
        .unwrap();
    auth.transition_to_operational("admin-a", PASSWORD)
        .await
        .unwrap();
    let cutoff = o.runtime.retention_preview().await.unwrap()["cutoffMs"].clone();
    let request = json!({"kind": "new", "confirmedCutoffMs": cutoff, "expectedFenceMs": null});
    let session = active_session(&o).await.unwrap();
    let hub = || Some((o._hub.client(), o._hub.client()));
    let recording = |session_id| RetentionRecording {
        session_id,
        project: &o.project,
        clients: &hub,
    };

    // Without a Hub to resume from, the recording is not stopped.
    assert!(retention_run(
        &auth,
        &o.runtime,
        request.clone(),
        Some(RetentionRecording {
            clients: &|| None,
            ..recording(&session)
        })
    )
    .await
    .is_err());
    // Another recording than the confirmed one: neither stopped nor deleted.
    let other = Some(recording("session:other"));
    assert_eq!(
        retention_run(&auth, &o.runtime, request.clone(), other)
            .await
            .unwrap(),
        json!({"stop": {"ok": false, "error": "recording_changed"}, "run": null, "resume": null})
    );
    assert_eq!(active_session(&o).await.as_ref(), Some(&session));

    // A logout asked during the call waits until the recording has resumed.
    // The Hub's key is replaced, and the old one revoked, after the call began:
    // the resume takes the key saved by then.
    const NEW_KEY: &str = "recording-setup-test-only-key-2";
    let before = o.runtime.retention_preview().await.unwrap()["latestMs"].clone();
    let asked = AtomicUsize::new(0);
    let replaced = || {
        let first = asked.fetch_add(1, Ordering::SeqCst) == 0;
        let key = if first { KEY } else { NEW_KEY };
        *o._hub.only_key.lock().unwrap() = Some(NEW_KEY.into());
        Some((o._hub.client_with_key(key), o._hub.client_with_key(key)))
    };
    let running = RetentionRecording {
        clients: &replaced,
        ..recording(&session)
    };
    let (answer, _) = tokio::join!(
        biased;
        retention_run(&auth, &o.runtime, request.clone(), Some(running)),
        o.gate.logout(),
    );
    let answer = answer.unwrap();
    assert_eq!(answer["stop"], json!({"ok": true, "phase": "joined"}));
    assert_eq!(answer["run"]["outcome"], "completed");
    assert_eq!(
        answer["resume"],
        json!({"ok": true, "phase": "running", "owner": "installed"})
    );
    let resumed = active_session(&o).await.unwrap();
    assert_ne!(resumed, session);
    // New values are stored with the new key.
    wait_points(&o.runtime, &o.project, 1).await;
    let latest = o.runtime.retention_preview().await.unwrap()["latestMs"].clone();
    assert!(latest.as_i64() > before.as_i64(), "{before} -> {latest}");
    // The session has ended by now, and the recording goes on.
    assert!(
        retention_run(&auth, &o.runtime, request, Some(recording(&resumed)))
            .await
            .is_err()
    );
    assert_eq!(active_session(&o).await, Some(resumed));
}

#[tokio::test]
async fn an_unfinished_deletion_is_ended_before_recording_again() {
    let o = owned().await;
    wait_points(&o.runtime, &o.project, 1).await;
    let cutoff = setup::now_ms() + 1;
    let o = restart(o, |store| {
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
    })
    .await;
    let seen = o.runtime.retention_preview().await.unwrap();
    assert_eq!(
        (&seen["kind"], &seen["jobId"]),
        (&json!("resume"), &json!("job"))
    );
    assert_eq!(seen["cutoffMs"], cutoff);
    assert!(seen["oldestMs"].as_i64().unwrap() < cutoff);

    assert_eq!(resume(&o).await, Err(SetupFailure::RetentionPending));
    let new = RetentionRequest::New {
        confirmed_cutoff_ms: cutoff,
        expected_fence_ms: None,
    };
    assert_eq!(run(&o, new).await, Err(SetupFailure::RetentionChanged));
    assert_eq!(resume(&o).await, Err(SetupFailure::RetentionPending));

    let end = RetentionRequest::Resume {
        job_id: "job".into(),
        cutoff_ms: cutoff,
    };
    let done = run(&o, end).await.unwrap();
    assert_eq!(done.end, RetentionEnd::Completed);
    assert!(done.deleted_ticks > 0);
    assert!(!done.job_pending);
    assert_eq!(resume(&o).await, Ok("running"));
}

#[test]
fn a_test_period_applies_only_when_it_is_one() {
    for kept in [None, Some(""), Some("0"), Some("-5"), Some("1 day")] {
        assert_eq!(
            setup::first_retention_policy(kept),
            default_retention_policy()
        );
    }
    let test = setup::first_retention_policy(Some("60000"));
    assert_eq!(test.policy_id, setup::TEST_RETENTION_POLICY_ID);
    assert_eq!(
        test.cutoff_rule,
        CutoffRule::Elapsed {
            retain_for_ms: 60_000
        }
    );
}
