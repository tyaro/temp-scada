//! The resume and the stopped reconfiguration (product-owner design §5,
//! C5-4): after a stop, after a restart and after the registry's apply.
use super::owner::{admission, owned, stage_lease, until_phase, Owned};
use super::*;
use crate::auth_phase::AuthHost;
use crate::recording_gate::{RecordingGate, WorkflowStage, NO_RECORDING_RUN};
use scada_model::recording_operations::RecordingChangeRequest;
use scada_runtime::recording_operations::OperationsPhase;

async fn resume(o: &Owned) -> Result<&'static str, SetupFailure> {
    let lock = o.auth.gate().await;
    o.runtime
        .resume(Some(&o.gate), &lock, o._hub.client(), o._hub.client())
        .await
}

/// Resume, then install the new root as the command does.
async fn resume_installed(o: &Owned) -> u64 {
    assert_eq!(resume(o).await, Ok("running"));
    let lock = o.auth.gate().await;
    o.runtime
        .install_owner(&o.gate, &lock, &o.project)
        .await
        .unwrap()
}

async fn reconfigure(
    o: &Owned,
    project: &Project,
    resolve: Option<RestClient>,
) -> Result<Reconfigured, SetupFailure> {
    let lock = o.auth.gate().await;
    o.runtime
        .reconfigure(Some(&o.gate), &lock, project, resolve)
        .await
}

async fn stop(o: &Owned) {
    let lock = o.auth.gate().await;
    assert_eq!(o.runtime.stop(&o.gate, &lock).await, Ok("joined"));
}

fn series(runtime: &RecordingRuntime, project: &Project) -> Vec<(String, String)> {
    let context = runtime.history_context(project).unwrap().unwrap();
    let mut series: Vec<_> = context["series"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["label"].as_str().unwrap().to_owned(),
                s["seriesId"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    series.sort();
    series
}

#[tokio::test]
async fn a_stopped_recording_resumes_under_a_new_root() {
    let o = owned().await;
    // A recording that runs is not resumed, and its root stays.
    assert_eq!(resume(&o).await, Err(SetupFailure::NotAllowed));
    assert_eq!(o.gate.slot().map(|i| i.generation), Ok(1));

    stop(&o).await;
    assert_eq!(resume_installed(&o).await, 2);
    let after = inspect(&o.runtime, &o.project).await;
    assert_eq!(after["host"]["phase"], "running");
    assert_eq!(after["host"]["runRef"], "run:2");
    assert_eq!(after["database"]["latestActivation"]["state"], "active");
    // The plan is the same one: no new revision.
    assert_eq!(after["database"]["applied"]["appliedRevision"], 1);
    let scope = o.gate.slot().unwrap().scope;
    assert_eq!(scope["context"]["recordingRunRef"], "run:2");
    assert_eq!(scope["context"]["sessionId"], after["host"]["sessionId"]);
    wait_points(&o.runtime, &o.project, 1).await;
}

#[tokio::test]
async fn a_restarted_host_resumes_the_applied_plan() {
    let o = owned().await;
    let lock = o.auth.gate().await;
    o.runtime
        .exit(Some(&o.gate), &lock, Duration::from_secs(10))
        .await;
    drop(lock);
    let Owned {
        dir,
        _hub: hub,
        project,
        runtime,
        gate,
        auth,
    } = o;
    let before = series(&runtime, &project);
    drop((gate, auth, runtime));

    let auth = Arc::new(AuthHost::start(&dir.0).await.unwrap());
    let gate = Arc::new(RecordingGate::empty(auth.clone(), NO_RECORDING_RUN));
    let runtime = RecordingRuntime::start(&dir.0, "deployment-a");
    assert_eq!(inspect(&runtime, &project).await["host"]["phase"], "idle");
    let o = Owned {
        dir,
        _hub: hub,
        auth,
        gate,
        runtime,
        project,
    };
    assert_eq!(resume_installed(&o).await, 1);
    let after = inspect(&o.runtime, &o.project).await;
    assert_eq!(after["host"]["phase"], "running");
    assert_eq!(after["database"]["latestActivation"]["state"], "active");
    // The same series continue.
    assert_eq!(series(&o.runtime, &o.project), before);
    wait_points(&o.runtime, &o.project, 1).await;
}

#[tokio::test]
async fn a_disabled_plan_is_not_resumed_until_it_is_enabled_again() {
    let o = owned().await;
    stop(&o).await;
    let before = series(&o.runtime, &o.project);
    let mut disabled = plan(false);
    disabled["revision"] = json!(2);
    let applied = reconfigure(&o, &project(Some(disabled.clone())), None).await;
    assert_eq!(
        applied,
        Ok(Reconfigured {
            changed: true,
            enabled: false
        })
    );
    // A repeated call finds it applied.
    assert_eq!(
        reconfigure(&o, &project(Some(disabled.clone())), None).await,
        Ok(Reconfigured {
            changed: false,
            enabled: false
        })
    );
    assert_eq!(resume(&o).await, Err(SetupFailure::PlanDisabled));
    // The same plan ID and revision with other content is refused.
    let mut altered = disabled.clone();
    altered["enabled"] = json!(true);
    assert_eq!(
        reconfigure(&o, &project(Some(altered.clone())), Some(o._hub.client())).await,
        Err(SetupFailure::PlanConflict)
    );

    // Enabled again with the same members: the registered mapping is bound
    // and the Hub is not read.
    altered["revision"] = json!(3);
    let subscriptions = o._hub.subscriptions.load(Ordering::SeqCst);
    assert_eq!(
        reconfigure(&o, &project(Some(altered)), None).await,
        Ok(Reconfigured {
            changed: true,
            enabled: true
        })
    );
    assert_eq!(o._hub.subscriptions.load(Ordering::SeqCst), subscriptions);
    let db = &inspect(&o.runtime, &o.project).await["database"];
    assert_eq!(db["applied"]["appliedRevision"], 3);
    assert_eq!(db["applied"]["mappingRevision"], 1);
    assert_eq!(db["applied"]["retentionAppliedRevision"], 1);
    resume_installed(&o).await;
    let project3 = project(Some(db["applied"]["desired"].clone()));
    assert_eq!(series(&o.runtime, &project3), before);
}

#[tokio::test]
async fn changed_members_register_a_mapping_that_keeps_the_unchanged_identities() {
    let o = owned().await;
    // Not while recording.
    let mut fewer = plan(true);
    fewer["revision"] = json!(2);
    fewer["group"]["members"] = json!([
        {"memberId": "member-level", "externalName": LEVEL, "valueType": "number"}]);
    assert_eq!(
        reconfigure(&o, &project(Some(fewer.clone())), Some(o._hub.client())).await,
        Err(SetupFailure::NotAllowed)
    );
    // The root over the running recording stays.
    assert_eq!(o.gate.slot().map(|i| i.generation), Ok(1));
    stop(&o).await;
    let before = series(&o.runtime, &o.project);
    // A new mapping needs the Hub.
    assert_eq!(
        reconfigure(&o, &project(Some(fewer.clone())), None).await,
        Err(SetupFailure::HubNotConfigured)
    );
    let fewer = project(Some(fewer));
    assert_eq!(
        reconfigure(&o, &fewer, Some(o._hub.client())).await,
        Ok(Reconfigured {
            changed: true,
            enabled: true
        })
    );
    let db = &inspect(&o.runtime, &fewer).await["database"];
    assert_eq!(db["applied"]["appliedRevision"], 2);
    assert_eq!(db["currentMappingRevision"], 2);
    assert_eq!(db["applied"]["mappingRevision"], 2);
    // The level keeps its series; the History host follows the new plan.
    let level: Vec<_> = before.into_iter().filter(|(l, _)| l == LEVEL).collect();
    assert_eq!(series(&o.runtime, &fewer), level);
    let o = Owned {
        project: fewer,
        ..o
    };
    resume_installed(&o).await;
    wait_points(&o.runtime, &o.project, 1).await;
}

#[tokio::test]
async fn a_store_without_an_applied_plan_is_not_reconfigured_or_resumed() {
    let dir = TempDir::new();
    let hub = Hub::new(&both()).await;
    let auth = Arc::new(AuthHost::start(&dir.0).await.unwrap());
    let runtime = RecordingRuntime::start(&dir.0, "deployment-a");
    let lock = auth.gate().await;
    assert_eq!(
        runtime
            .reconfigure(None, &lock, &project(Some(plan(true))), Some(hub.client()))
            .await,
        Err(SetupFailure::NotAllowed)
    );
    assert_eq!(
        runtime
            .resume(None, &lock, hub.client(), hub.client())
            .await,
        Err(SetupFailure::NoRecordingPlan)
    );
    assert_eq!(hub.subscriptions.load(Ordering::SeqCst), 0);
}

/// The registry's change of the running plan to `desired` (same members),
/// through the gate: preflight, pause/join and apply.
async fn registry_apply(o: &Owned, desired: Value) {
    let scope = o.gate.slot().unwrap().scope;
    // A disabled plan binds no mapping or retention policy.
    let bound = match desired["enabled"] == true {
        true => json!(1),
        false => Value::Null,
    };
    let change = RecordingChangeRequest::from_value(json!({
        "version":1, "kind":"recordingChangeRequest", "changeId":"resume-change",
        "context":scope["context"],
        "apply":{"requestId":"apply:resume-change", "desired":desired,
            "expectedAppliedRevision":1, "expectedMappingRevision":bound,
            "expectedRetentionAppliedRevision":bound}
    }))
    .unwrap();
    o.gate.workflow_reserve(change.clone()).await.unwrap();
    let lease = o
        .gate
        .workflow_lease(WorkflowStage::Preflight, stage_lease(&scope, "preflight"))
        .await
        .unwrap();
    let accepted = o
        .gate
        .admission(admission(
            &scope,
            "preflight",
            lease.reply.as_value(),
            json!({"kind":"preflight", "change":change.as_value()}),
        ))
        .await
        .unwrap();
    let accepted = accepted.reply.as_value().clone();
    until_phase(&o.gate, OperationsPhase::Candidate).await;
    let operation = |id: &str, stage: &str| {
        json!({"version":1, "kind":"recordingOperationRequest", "operationId":id,
            "stage":stage, "change":change.as_value()})
    };
    let lease = o
        .gate
        .workflow_lease(
            WorkflowStage::PauseJoin {
                operation_id: "pause:resume".into(),
            },
            stage_lease(&scope, "pause"),
        )
        .await
        .unwrap();
    let paused = o
        .gate
        .admission(admission(
            &scope,
            "pause",
            lease.reply.as_value(),
            json!({"kind":"pauseJoin", "changeRef":accepted["outcome"]["handle"]["changeRef"],
                "operation":operation("pause:resume", "pauseJoin")}),
        ))
        .await
        .unwrap();
    let paused = paused.reply.as_value().clone();
    assert_eq!(paused["outcome"]["kind"], "accepted", "{paused}");
    until_phase(&o.gate, OperationsPhase::Paused).await;
    let lease = o
        .gate
        .workflow_lease(
            WorkflowStage::Apply {
                operation_id: "apply:resume".into(),
            },
            stage_lease(&scope, "apply"),
        )
        .await
        .unwrap();
    let applied = o
        .gate
        .admission(admission(
            &scope,
            "apply",
            lease.reply.as_value(),
            json!({"kind":"apply", "changeRef":paused["outcome"]["handle"]["changeRef"],
                "operation":operation("apply:resume", "apply")}),
        ))
        .await
        .unwrap();
    assert_eq!(
        applied.reply.as_value()["outcome"]["kind"],
        "accepted",
        "{:?}",
        applied.reply.as_value()
    );
    until_phase(&o.gate, OperationsPhase::Completed).await;
}

#[tokio::test]
async fn the_registry_apply_is_resumed_by_taking_the_root_back() {
    let o = owned().await;
    let mut desired = plan(true);
    desired["revision"] = json!(2);
    desired["group"]["groupId"] = json!("group-2");
    registry_apply(&o, desired).await;
    // The apply left the recording stopped and the root installed.
    let lent = inspect(&o.runtime, &o.project).await;
    assert_eq!(lent["database"]["applied"]["appliedRevision"], 2);
    assert_eq!(lent["database"]["activeSessionId"], Value::Null);
    assert_eq!(o.gate.slot().map(|i| i.generation), Ok(1));
    assert_eq!(resume_installed(&o).await, 2);
    let after = inspect(&o.runtime, &o.project).await;
    assert_eq!(after["host"]["phase"], "running");
    assert_eq!(after["database"]["latestActivation"]["appliedRevision"], 2);
    assert_eq!(after["database"]["latestActivation"]["state"], "active");
    wait_points(&o.runtime, &o.project, 1).await;
}

#[tokio::test]
async fn a_disabled_registry_apply_is_reconfigured_by_taking_the_root_back() {
    let o = owned().await;
    let mut disabled = plan(false);
    disabled["revision"] = json!(2);
    registry_apply(&o, disabled).await;
    assert_eq!(o.gate.slot().map(|i| i.generation), Ok(1));
    assert_eq!(resume(&o).await, Err(SetupFailure::PlanDisabled));

    // The stopped plan is enabled again: the root is taken back first.
    let mut enabled = plan(true);
    enabled["revision"] = json!(3);
    let enabled = project(Some(enabled));
    assert_eq!(
        reconfigure(&o, &enabled, None).await,
        Ok(Reconfigured {
            changed: true,
            enabled: true
        })
    );
    assert_eq!(o.gate.slot().map(|i| i.generation), Err(NO_RECORDING_RUN));
    let db = &inspect(&o.runtime, &enabled).await["database"];
    assert_eq!(db["applied"]["appliedRevision"], 3);
    assert_eq!(db["applied"]["mappingRevision"], 1);
    let o = Owned {
        project: enabled,
        ..o
    };
    assert_eq!(resume_installed(&o).await, 2);
    wait_points(&o.runtime, &o.project, 1).await;
}

/// The live mapping of each series (historian-live-trend §1.3), by label.
fn live(runtime: &RecordingRuntime, project: &Project) -> Vec<(String, Value)> {
    let context = runtime.history_context(project).unwrap().unwrap();
    assert_eq!(context["version"], 3);
    let mut series: Vec<_> = context["series"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            let live = s.get("live").cloned();
            let unavailable = s.get("liveUnavailable").cloned();
            // Exactly one of the two.
            assert!(live.is_some() != unavailable.is_some(), "{s}");
            (
                s["label"].as_str().unwrap().to_owned(),
                live.unwrap_or_else(|| unavailable.unwrap()),
            )
        })
        .collect();
    series.sort_by(|a, b| a.0.cmp(&b.0));
    series
}

fn all_stopped(runtime: &RecordingRuntime, project: &Project) -> bool {
    let series = live(runtime, project);
    !series.is_empty() && series.iter().all(|(_, l)| l == "recorderStopped")
}

/// The applied identities the runtime holds, by external name.
fn identities(runtime: &RecordingRuntime) -> Vec<scada_historian::store::IdentityDescriptor> {
    let ready = runtime.state.as_ref().unwrap();
    let mut series = lock(&ready.catalog).as_ref().unwrap().series.clone();
    series.sort_by(|a, b| a.external_name.cmp(&b.external_name));
    series
}

fn assert_mapped(runtime: &RecordingRuntime, project: &Project) {
    let series = live(runtime, project);
    let identities = identities(runtime);
    assert_eq!(series.len(), 2);
    for ((label, live), identity) in series.iter().zip(&identities) {
        assert_eq!(label, &identity.external_name);
        assert_eq!(
            live,
            &json!({"segmentId": identity.segment_id, "valueType": identity.value_type,
                "unit": identity.unit, "periodMs": 100}),
            "{label}"
        );
        let wanted = if label == LEVEL { "number" } else { "bool" };
        assert_eq!(live["valueType"], wanted);
    }
}

#[tokio::test]
async fn a_running_plan_maps_each_series_to_its_recorded_segment() {
    // The Supervisor held by the runtime (no root installed).
    let dir = TempDir::new();
    let hub = Hub::new(&both()).await;
    let runtime = RecordingRuntime::start(&dir.0, "deployment-a");
    let project = project(Some(plan(true)));
    let phase = runtime
        .initial_setup(&project, hub.client(), hub.client())
        .await
        .unwrap();
    assert_eq!(phase, "running");
    assert_mapped(&runtime, &project);

    // And the installed root's recording.
    let o = owned().await;
    assert_mapped(&o.runtime, &o.project);
    let context = o.runtime.history_context(&o.project).unwrap().unwrap();
    assert_eq!(context["contextId"], "applied:1");
    // Only identity, type, unit and period: no endpoint, credentials, SDK
    // run, Hub instance or activation pin.
    let text = context.to_string();
    for identity in identities(&o.runtime) {
        assert!(!text.contains(&identity.hub_instance_id));
        assert!(!text.contains(&identity.incarnation_id));
    }
    for leaked in [
        o._hub.url.as_str(),
        KEY,
        "activation",
        "hubInstance",
        "runId",
        "pin",
    ] {
        assert!(!text.contains(leaked), "{leaked} in {text}");
    }
    for s in context["series"].as_array().unwrap() {
        let mut keys: Vec<_> = s.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["label", "live", "seriesId"]);
    }
}

#[tokio::test]
async fn a_stopped_recorder_reports_every_series_as_recorder_stopped() {
    let o = owned().await;
    let before = series(&o.runtime, &o.project);
    stop(&o).await;
    assert!(all_stopped(&o.runtime, &o.project));
    // The same applied plan and series: only the live mapping goes.
    let context = o.runtime.history_context(&o.project).unwrap().unwrap();
    assert_eq!(context["contextId"], "applied:1");
    assert_eq!(series(&o.runtime, &o.project), before);
    // A resume records again and maps again.
    resume_installed(&o).await;
    assert_mapped(&o.runtime, &o.project);
}

#[tokio::test]
async fn a_disabled_or_unactivated_plan_has_no_live_mapping_until_it_records() {
    let o = owned().await;
    stop(&o).await;
    let before = series(&o.runtime, &o.project);
    let mut disabled = plan(false);
    disabled["revision"] = json!(2);
    let project2 = project(Some(disabled.clone()));
    reconfigure(&o, &project2, None).await.unwrap();
    // A disabled plan still lists the registered mapping's series.
    let context = o.runtime.history_context(&project2).unwrap().unwrap();
    assert_eq!(context["contextId"], "applied:2");
    assert_eq!(series(&o.runtime, &project2), before);
    assert!(all_stopped(&o.runtime, &project2));

    // Enabled and applied, but not activated: still stopped, new context.
    disabled["enabled"] = json!(true);
    disabled["revision"] = json!(3);
    let project3 = project(Some(disabled));
    reconfigure(&o, &project3, None).await.unwrap();
    let context = o.runtime.history_context(&project3).unwrap().unwrap();
    assert_eq!(context["contextId"], "applied:3");
    assert!(all_stopped(&o.runtime, &project3));

    // Recording the new revision maps its series.
    resume_installed(&o).await;
    assert_eq!(
        o.runtime.history_context(&project3).unwrap().unwrap()["contextId"],
        "applied:3"
    );
    assert_mapped(&o.runtime, &project3);
}

#[cfg(feature = "committed-day")]
#[tokio::test]
async fn writer_conflict_requires_explicit_recorder_recovery() {
    check_conflict_recovery(false).await;
}

#[cfg(feature = "committed-day")]
#[tokio::test]
async fn writer_conflict_at_join_allows_recording_resume_but_defers_sealing() {
    check_conflict_recovery(true).await;
}

#[cfg(feature = "committed-day")]
async fn check_conflict_recovery(hold_lock_through_join: bool) {
    use rusqlite::Connection;
    fn commits(db: &Connection, session: &str) -> Vec<(i64, i64, String)> {
        db.prepare("SELECT sequence,commit_version,payload_json FROM commits WHERE session_id=? ORDER BY sequence")
            .unwrap().query_map([session], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)))
            .unwrap().collect::<rusqlite::Result<_>>().unwrap()
    }
    let o = owned().await;
    wait_points(&o.runtime, &o.project, 2).await;
    let mut db = Connection::open(o.dir.0.join(STORE_DIR).join("store.sqlite3")).unwrap();
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    let old: String = db
        .query_row("SELECT session_id FROM sessions", [], |r| r.get(0))
        .unwrap();
    let prefix = commits(&db, &old);
    assert!(!prefix.is_empty());
    let failure = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let view = inspect(&o.runtime, &o.project).await;
            if view["host"]["issue"] == "store" && view["host"]["phase"] != "running" {
                break view;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    if !hold_lock_through_join {
        db.execute_batch("ROLLBACK").unwrap();
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(commits(&db, &old), prefix);
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    let retry = resume(&o).await.unwrap_err();
    println!(
        "worker phase={}, issue={}, resume before reopening={retry:?}",
        failure["host"]["phase"], failure["host"]["issue"]
    );
    let lock = o.auth.gate().await;
    assert_eq!(
        o.runtime
            .exit(Some(&o.gate), &lock, Duration::from_secs(10))
            .await,
        ExitOutcome::Stopped
    );
    drop(lock);
    if hold_lock_through_join {
        db.execute_batch("ROLLBACK").unwrap();
    }
    let Owned {
        dir,
        _hub,
        project,
        runtime,
        gate,
        auth,
    } = o;
    drop((runtime, gate, auth));
    let auth = Arc::new(AuthHost::start(&dir.0).await.unwrap());
    let gate = Arc::new(RecordingGate::empty(auth.clone(), NO_RECORDING_RUN));
    let runtime = RecordingRuntime::start(&dir.0, "deployment-a");
    let o = Owned {
        dir,
        _hub,
        project,
        runtime,
        gate,
        auth,
    };
    let view = inspect(&o.runtime, &o.project).await;
    assert_eq!(view["host"]["phase"], "idle");
    assert_eq!(view["database"]["latestActivation"]["state"], "interrupted");
    assert_eq!(commits(&db, &old), prefix);
    resume_installed(&o).await;
    let new: String = db
        .query_row(
            "SELECT session_id FROM sessions WHERE state='active'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_ne!(old, new);
    tokio::time::timeout(Duration::from_secs(10), async {
        while commits(&db, &new).len() < 2 {
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .unwrap();
    stop(&o).await;
    assert_eq!(commits(&db, &old), prefix);
    let suffix = commits(&db, &new);
    for (index, row) in suffix.iter().enumerate() {
        assert_eq!(row.0, index as i64 + 1);
        assert!(row.1 > prefix.last().unwrap().1);
    }
    let last: i64 = db
        .query_row(
            "SELECT MAX(sample_time_ms) FROM observations WHERE session_id=?",
            [&old],
            |r| r.get(0),
        )
        .unwrap();
    let first: i64 = db
        .query_row(
            "SELECT MIN(sample_time_ms) FROM observations WHERE session_id=?",
            [&new],
            |r| r.get(0),
        )
        .unwrap();
    let successor_start: i64 = db
        .query_row(
            "SELECT start_ms FROM session_evidence WHERE session_id=?",
            [&new],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        crate::committed_day::interrupted_before_for_test(&mut db, &old, successor_start).unwrap(),
        !hold_lock_through_join
    );
    if hold_lock_through_join {
        assert!(!db
            .prepare("SELECT 1 FROM sqlite_schema WHERE name='recording_stopped_clocks'")
            .unwrap()
            .exists([])
            .unwrap());
    } else {
        let terminal_ms: i64 = db.query_row("SELECT observed_ms FROM recording_stopped_clocks w JOIN sessions s USING(session_id)
        WHERE w.session_id=? AND w.begin_commit=s.begin_commit AND w.witness_commit<s.end_commit AND w.last_sequence=s.last_sequence", [&old],|r|r.get(0)).unwrap();
        assert!(
            !crate::committed_day::interrupted_before_for_test(&mut db, &old, terminal_ms).unwrap()
        );
        assert!((last..=first).contains(&terminal_ms));
    }
    assert!(first - last >= 500);
    let end: Option<i64> = db
        .query_row(
            "SELECT end_ms FROM session_evidence WHERE session_id=?",
            [&old],
            |r| r.get(0),
        )
        .unwrap();
    assert!(end.is_none());
    let gaps: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM recording_gaps WHERE from_ms < ? AND to_ms > ?",
            [first, last + 1],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(gaps, 0);
    assert_eq!(
        db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "ok"
    );
    assert!(!db
        .prepare("PRAGMA foreign_key_check")
        .unwrap()
        .exists([])
        .unwrap());
    println!(
        "old commits={}, new commits={}, last-to-first={} ms; no explicit gap across downtime",
        prefix.len(),
        suffix.len(),
        first - last
    );
}
