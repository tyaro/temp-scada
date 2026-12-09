//! The operation write command (operation stage-3 design §4, §9; O2b-2b)
//! through the IPC of a mock app: the Runtime window's requests are checked
//! and recorded in `operations.db` of the data dir, and nothing is sent (no
//! write contract and no write key in the product). The checks themselves
//! are tested in `scada_host::operation_write`.
use crate::app_mode::AppMode;
use crate::mode_tests::{app, invoke, runtime_mode, TempDir};
use crate::operation::{OperationState, OPERATIONS_DB};
use scada_host::operation_db::{Outcome, RecordState};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tauri::Manager;

const SCREEN: &str = "0199d301-0000-7000-8000-000000000001";
const PLACEMENT: &str = "0199d301-0000-7000-8000-000000000047";
pub(crate) const PUMP: &str = "0199d301-0000-7000-8000-000000000022";
pub(crate) const COMMAND_TAG: &str = "WWT.P101.Command";

/// The demo Project with a `command` write slot (bool buttons) on the pump
/// type, bound on the first pump.
pub(crate) fn project_bytes() -> Vec<u8> {
    let mut doc: Value =
        serde_json::from_str(include_str!("../../../../examples/demo-water.project.json")).unwrap();
    let pump_type = doc["equipment"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == PUMP)
        .unwrap()["typeId"]
        .clone();
    doc["equipmentTypes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|kind| kind["id"] == pump_type)
        .unwrap()["slots"]
        .as_array_mut()
        .unwrap()
        .push(
            json!({"name": "command", "type": "bool", "direction": "read",
            "write": {"label": "運転指令", "buttons": [
                {"label": "運転", "value": true}, {"label": "停止", "value": false}]}}),
        );
    doc["equipment"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|item| item["id"] == PUMP)
        .unwrap()["bindings"]
        .as_array_mut()
        .unwrap()
        .push(json!({"slotName": "command", "externalName": COMMAND_TAG}));
    serde_json::to_vec_pretty(&doc).unwrap()
}

/// `request` with its `objectId` back to the placement.
fn startup_request_of(request: &Value) -> Value {
    let mut request = request.clone();
    request["objectId"] = json!(PLACEMENT);
    request
}

/// Writes the startup file and returns the request of the `運転` button.
fn startup(mode: &AppMode) -> Value {
    let AppMode::Runtime { project_path } = mode else {
        unreachable!()
    };
    let bytes = project_bytes();
    std::fs::write(project_path, &bytes).unwrap();
    let doc: Value = serde_json::from_slice(&bytes).unwrap();
    json!({
        "projectId": doc["manifest"]["projectId"],
        "projectDigest": scada_host::alarm_project::file_hash(&bytes),
        "screenId": SCREEN,
        "objectId": PLACEMENT,
        "equipmentId": PUMP,
        "slotName": "command",
        "buttonIndex": 0,
        "expectedValue": true,
        // What the confirmation saw (§7.1 の 7); no server reads a Hub here.
        "hub": {
            "instanceId": "0190a0b0-0000-7000-8000-0000000000aa",
            "hubId": "0b1f9c1e-5d5a-4d57-8f0e-3b1a2c4d5e6f",
            "generation": 1,
        },
    })
}

fn latest(app: &tauri::App<tauri::test::MockRuntime>, request: &Value) -> RecordState {
    let log = app.state::<OperationState>().log().unwrap();
    let (row, state) = tauri::async_runtime::block_on(log.latest(
        request["projectId"].as_str().unwrap(),
        PUMP,
        "command",
    ))
    .unwrap()
    .expect("a recorded row");
    assert_eq!(row.request.slot, "command");
    state
}

/// No saved Hub: the request passes the mode, the phase and the Project and
/// stops at step 4: the embedded server has no Hub reader (`hub_no_reader`, PR-R4). The refusal is recorded; nothing is sent.
#[test]
fn a_runtime_write_without_a_hub_is_refused_and_recorded() {
    let dir = TempDir::new();
    let mode = runtime_mode(&dir);
    let request = startup(&mode);
    let (app, webview) = app(&dir, mode, "runtime");
    assert!(dir.0.join(OPERATIONS_DB).is_file());

    let result = invoke(&webview, "operation_write", json!({"request": request})).unwrap();
    assert_eq!(result["outcome"], "refused", "{result}");
    assert_eq!(result["reason"], "hub_no_reader", "{result}");
    assert_eq!(result["tag"], COMMAND_TAG);
    assert_eq!(result["value"], json!(true));
    assert_eq!(result["unrecorded"], false);
    assert!(result["recordId"].is_string(), "{result}");
    let RecordState::Finished(finish) = latest(&app, &request) else {
        panic!("not finished");
    };
    assert_eq!(finish.outcome, Outcome::Refused);
    assert_eq!(finish.reason.as_deref(), Some("hub_no_reader"));
}

/// The Project the webview confirmed against is not the startup file.
#[test]
fn a_write_against_another_digest_is_project_changed() {
    let dir = TempDir::new();
    let mode = runtime_mode(&dir);
    let mut request = startup(&mode);
    request["projectDigest"] = json!("0".repeat(64));
    let (app, webview) = app(&dir, mode, "runtime");

    let result = invoke(&webview, "operation_write", json!({"request": request})).unwrap();
    assert_eq!(result["reason"], "project_changed", "{result}");
    assert!(result["recordId"].is_string());
    assert!(matches!(latest(&app, &request), RecordState::Finished(_)));
}

/// A startup file that could not be read: there is no applied Project.
#[test]
fn a_write_without_a_startup_project_is_project_changed() {
    let dir = TempDir::new();
    let mode = runtime_mode(&dir);
    let request = startup(&mode);
    let AppMode::Runtime { project_path } = &mode else {
        unreachable!()
    };
    std::fs::write(project_path, b"{not json").unwrap();
    let (app, webview) = app(&dir, mode, "runtime");

    let result = invoke(&webview, "operation_write", json!({"request": request})).unwrap();
    assert_eq!(result["outcome"], "refused");
    assert_eq!(result["reason"], "project_changed", "{result}");
    assert_eq!(result["unrecorded"], false);
    assert!(matches!(latest(&app, &request), RecordState::Finished(_)));
}

/// A malformed request is refused without a record (§4-1); one that does
/// not deserialize is the IPC's error.
#[test]
fn a_malformed_request_is_not_recorded() {
    let dir = TempDir::new();
    let mode = runtime_mode(&dir);
    let mut request = startup(&mode);
    request["objectId"] = json!("");
    let (app, webview) = app(&dir, mode, "runtime");

    let result = invoke(&webview, "operation_write", json!({"request": request})).unwrap();
    assert_eq!(result["reason"], "invalid_request", "{result}");
    assert_eq!(result["recordId"], Value::Null);
    // Without the Hub the confirmation saw (§7.1 の 7): no compatible default.
    let mut unbound = startup_request_of(&request);
    unbound.as_object_mut().unwrap().remove("hub");
    let result = invoke(&webview, "operation_write", json!({"request": unbound})).unwrap();
    assert_eq!(result["reason"], "invalid_request", "{result}");
    assert_eq!(result["recordId"], Value::Null);
    let log = app.state::<OperationState>().log().unwrap();
    assert!(tauri::async_runtime::block_on(log.latest(
        request["projectId"].as_str().unwrap(),
        PUMP,
        "command"
    ))
    .unwrap()
    .is_none());
    assert!(invoke(
        &webview,
        "operation_write",
        json!({"request": {"extra": 1}})
    )
    .is_err());
}

/// The record could not be opened: nothing can be recorded, so nothing is
/// sent, and the screen is told so.
#[test]
fn a_write_without_the_record_is_record_failed_and_unrecorded() {
    let dir = TempDir::new();
    let mode = runtime_mode(&dir);
    let request = startup(&mode);
    let (app, webview) = app(&dir, mode, "runtime");
    tauri::async_runtime::block_on(app.state::<OperationState>().close());

    let result = invoke(&webview, "operation_write", json!({"request": request})).unwrap();
    assert_eq!(result["outcome"], "refused");
    assert_eq!(result["reason"], "record_failed", "{result}");
    assert_eq!(result["unrecorded"], true);
    assert_eq!(result["recordId"], Value::Null);
}

/// Editor mode opens the record too (PR-E1: its server relays writes with
/// the write key the record names) and still refuses the command by mode.
#[test]
fn editor_mode_opens_the_record_and_refuses_the_command() {
    let dir = TempDir::new();
    let request = startup(&runtime_mode(&dir));
    let (app, webview) = app(&dir, AppMode::Editor, "editor");
    assert!(dir.0.join(OPERATIONS_DB).exists());
    assert!(app.state::<OperationState>().log().is_ok());
    assert_eq!(
        invoke(&webview, "operation_write", json!({"request": request})),
        Err(json!("runtimeOnly"))
    );
}

/// The faceplate's operation rows (`operation_view`, O3a): the product build
/// is blocked by the server without a Hub reader (PR-R4), and a recorded refusal is the slot's last
/// request.
#[test]
fn the_view_lists_the_write_slots_and_is_blocked_by_the_hub_contract() {
    let dir = TempDir::new();
    let mode = runtime_mode(&dir);
    let request = startup(&mode);
    let (_app, webview) = app(&dir, mode, "runtime");
    let view_request = json!({"request": {"equipmentId": PUMP}});

    let view = invoke(&webview, "operation_view", view_request.clone()).unwrap();
    assert_eq!(view["projectId"], request["projectId"], "{view}");
    assert_eq!(view["projectDigest"], request["projectDigest"]);
    assert_eq!(view["blocked"], "hub_no_reader");
    assert_eq!(view["phase"], "initializing");
    assert_eq!(
        view["slots"],
        json!([{"slot": "command", "latest": null, "blocked": null}]),
        "{view}"
    );

    invoke(&webview, "operation_write", json!({"request": request})).unwrap();
    let view = invoke(&webview, "operation_view", view_request).unwrap();
    let latest = &view["slots"][0]["latest"];
    assert_eq!(latest["state"], "finished", "{view}");
    assert_eq!(latest["outcome"], "refused");
    assert_eq!(latest["reason"], "hub_no_reader");
    assert_eq!(latest["tag"], COMMAND_TAG);
    assert_eq!(latest["value"], json!(true));
    assert_eq!(latest["auditId"], Value::Null);
}

/// The id is the only argument; an equipment the applied Project does not
/// have is an error, not a record.
#[test]
fn the_view_of_an_unknown_equipment_is_an_error() {
    let dir = TempDir::new();
    let mode = runtime_mode(&dir);
    startup(&mode);
    let (_app, webview) = app(&dir, mode, "runtime");
    assert_eq!(
        invoke(
            &webview,
            "operation_view",
            json!({"request": {"equipmentId": "nope"}})
        ),
        Err(json!("unknown_equipment"))
    );
    assert_eq!(
        invoke(
            &webview,
            "operation_view",
            json!({"request": {"equipmentId": ""}})
        ),
        Err(json!("invalid_request"))
    );
    assert!(invoke(
        &webview,
        "operation_view",
        json!({"request": {"equipmentId": PUMP, "projectId": "p"}})
    )
    .is_err());
}

/// No applied Project: nothing to list, and a write would be
/// `project_changed`. A record that is not open is `record_failed`.
#[test]
fn the_view_without_a_project_or_a_record_says_why() {
    let dir = TempDir::new();
    let mode = runtime_mode(&dir);
    startup(&mode);
    let AppMode::Runtime { project_path } = &mode else {
        unreachable!()
    };
    std::fs::write(project_path, b"{not json").unwrap();
    let (app, webview) = app(&dir, mode, "runtime");
    let view_request = json!({"request": {"equipmentId": PUMP}});

    let view = invoke(&webview, "operation_view", view_request.clone()).unwrap();
    assert_eq!(view["blocked"], "project_changed", "{view}");
    assert_eq!(view["projectId"], Value::Null);
    assert_eq!(view["slots"], json!([]));

    tauri::async_runtime::block_on(app.state::<OperationState>().close());
    let view = invoke(&webview, "operation_view", view_request).unwrap();
    assert_eq!(view["blocked"], "record_failed", "{view}");
}

/// Editor mode refuses the view by mode.
#[test]
fn editor_mode_refuses_the_view() {
    let dir = TempDir::new();
    let (_app, webview) = app(&dir, AppMode::Editor, "editor");
    assert_eq!(
        invoke(
            &webview,
            "operation_view",
            json!({"request": {"equipmentId": PUMP}})
        ),
        Err(json!("runtimeOnly"))
    );
}

/// The operation history (`operation_history`, O4b): the applied Project's
/// rows newest first, narrowed by the request (Editor mode refuses it by
/// mode, `mode_tests`).
#[test]
fn the_history_lists_the_recorded_requests_of_the_applied_project() {
    let dir = TempDir::new();
    let mode = runtime_mode(&dir);
    let request = startup(&mode);
    let (_app, webview) = app(&dir, mode, "runtime");

    let history = invoke(&webview, "operation_history", json!({"request": {}})).unwrap();
    assert_eq!(history["projectId"], request["projectId"], "{history}");
    assert_eq!(history["rows"], json!([]));
    assert_eq!(history["nextBeforeSeq"], Value::Null);

    invoke(&webview, "operation_write", json!({"request": request})).unwrap();
    let history = invoke(&webview, "operation_history", json!({"request": {}})).unwrap();
    let row = &history["rows"][0];
    assert_eq!(row["state"], "finished", "{history}");
    assert_eq!(row["outcome"], "refused");
    assert_eq!(row["reason"], "hub_no_reader");
    assert_eq!(row["equipmentId"], PUMP);
    assert_eq!(row["slot"], "command");
    assert_eq!(row["repeatCount"], 1);

    let narrowed = json!({"request": {"equipmentId": "other", "outcomes": ["ok"]}});
    let history = invoke(&webview, "operation_history", narrowed).unwrap();
    assert_eq!(history["rows"], json!([]), "{history}");
    assert_eq!(
        invoke(
            &webview,
            "operation_history",
            json!({"request": {"limit": 0}})
        ),
        Err(json!("invalid_request"))
    );
}

/// The terminal settings' commands (§7, O2c-3b-2): the status answers the
/// state and no secret; in development / initial setup the local Admin
/// needs no login. With no saved Hub there is no endpoint to pair a key
/// with (`no_hub`), and nothing is written to the keyring or the record.
#[test]
fn the_write_key_commands_work_login_free_before_operation() {
    let dir = TempDir::new();
    let mode = runtime_mode(&dir);
    startup(&mode);
    let (_app, webview) = app(&dir, mode, "runtime");

    let status = invoke(&webview, "operation_key_status", json!({})).unwrap();
    assert_eq!(
        status,
        json!({"keyEndpoint": null, "hubEndpoint": null,
            "write": {"state": "ready", "changedAtMs": null},
            "minIntervalMs": 1_000,
            "retention": {"days": 365, "count": 100_000}})
    );
    // The record size is its own command, not part of the polled status.
    assert_eq!(
        invoke(&webview, "operation_record_size", json!({})).unwrap(),
        json!({"rowCount": 0, "oldestRequestedAtMs": null})
    );
    assert_eq!(
        invoke(
            &webview,
            "operation_key_register",
            json!({"secret": "write-key"})
        ),
        Err(json!("no_hub"))
    );
    assert_eq!(
        invoke(&webview, "operation_key_status", json!({})).unwrap(),
        status
    );
    // Deleting no key and resuming a ready terminal change nothing.
    assert_eq!(
        invoke(&webview, "operation_key_delete", json!({})).unwrap(),
        status
    );
    assert_eq!(
        invoke(&webview, "operation_write_resume", json!({})).unwrap(),
        status
    );
    // The minimum interval (O2c-4b): out of the range or off its step is
    // refused and changes nothing; a valid one is answered and kept.
    for ms in [0, 99, 150, 60_100] {
        assert_eq!(
            invoke(
                &webview,
                "operation_min_interval_set",
                json!({"minIntervalMs": ms})
            ),
            Err(json!("invalid_interval")),
            "{ms}"
        );
    }
    let saved = invoke(
        &webview,
        "operation_min_interval_set",
        json!({"minIntervalMs": 2_500}),
    )
    .unwrap();
    assert_eq!(saved["minIntervalMs"], 2_500);
    assert_eq!(saved["write"], status["write"]);
    assert_eq!(
        invoke(&webview, "operation_key_status", json!({})).unwrap()["minIntervalMs"],
        2_500
    );
    // The retention (O4a): out of either range is refused and changes
    // nothing; a valid one is answered and kept with the interval.
    for (days, count) in [
        (0, 100_000),
        (3_651, 100_000),
        (365, 9_999),
        (365, 10_000_001),
        (-1, 100_000),
    ] {
        assert_eq!(
            invoke(
                &webview,
                "operation_retention_set",
                json!({"retentionDays": days, "retentionCount": count})
            ),
            Err(json!("invalid_retention")),
            "{days} {count}"
        );
    }
    let saved = invoke(
        &webview,
        "operation_retention_set",
        json!({"retentionDays": 30, "retentionCount": 20_000}),
    )
    .unwrap();
    assert_eq!(saved["retention"], json!({"days": 30, "count": 20_000}));
    assert_eq!(saved["minIntervalMs"], 2_500);
    assert_eq!(
        invoke(&webview, "operation_key_status", json!({})).unwrap()["retention"],
        json!({"days": 30, "count": 20_000})
    );
}

/// In operation, changing the key or resuming needs a logged-in Admin; the
/// status is still answered.
#[test]
fn the_write_key_commands_need_an_admin_in_operation() {
    let dir = TempDir::new();
    let mode = runtime_mode(&dir);
    startup(&mode);
    let (app, webview) = app(&dir, mode, "runtime");
    // The move is the Editor's command; the host's own call stands for it.
    let auth = app.state::<crate::auth::AuthState>();
    let host = auth.get().unwrap();
    tauri::async_runtime::block_on(async {
        host.users_create(
            "chief",
            "Passw0rd!Passw0rd",
            "管理者",
            scada_host::auth::Role::Admin,
        )
        .await
        .unwrap();
        host.transition_to_operational("chief", "Passw0rd!Passw0rd")
            .await
            .unwrap();
        host.logout().await.unwrap();
    });
    assert_eq!(
        invoke(&webview, "auth_phase", json!({})).unwrap()["phase"],
        "operational"
    );
    for (command, args) in [
        ("operation_key_register", json!({"secret": "write-key"})),
        ("operation_key_delete", json!({})),
        ("operation_write_resume", json!({})),
        (
            "operation_min_interval_set",
            json!({"minIntervalMs": 2_000}),
        ),
        (
            "operation_retention_set",
            json!({"retentionDays": 30, "retentionCount": 20_000}),
        ),
    ] {
        assert_eq!(
            invoke(&webview, command, args),
            Err(json!("unauthorized")),
            "{command}"
        );
    }
    assert!(invoke(&webview, "operation_key_status", json!({})).is_ok());
    assert!(invoke(&webview, "operation_record_size", json!({})).is_ok());
}

/// The record could not be opened: the settings answer `record_failed`.
#[test]
fn the_write_key_commands_without_the_record_are_record_failed() {
    let dir = TempDir::new();
    let mode = runtime_mode(&dir);
    startup(&mode);
    let (app, webview) = app(&dir, mode, "runtime");
    tauri::async_runtime::block_on(app.state::<OperationState>().close());
    for (command, args) in [
        ("operation_key_status", json!({})),
        ("operation_record_size", json!({})),
        ("operation_key_register", json!({"secret": "write-key"})),
        ("operation_key_delete", json!({})),
        ("operation_write_resume", json!({})),
        (
            "operation_min_interval_set",
            json!({"minIntervalMs": 2_000}),
        ),
        (
            "operation_retention_set",
            json!({"retentionDays": 30, "retentionCount": 20_000}),
        ),
    ] {
        assert_eq!(
            invoke(&webview, command, args),
            Err(json!("record_failed")),
            "{command}"
        );
    }
}

/// #322 review: the Admin is checked after the wait for the key lock and
/// held until the change is done. A deletion that waits while the Admin
/// logs out is refused and changes nothing; one that waits while the
/// Admin stays logged in goes through (the control of the same path).
#[test]
fn a_key_change_waiting_while_the_admin_logs_out_changes_nothing() {
    for log_out in [true, false] {
        let dir = TempDir::new();
        let mode = runtime_mode(&dir);
        startup(&mode);
        let (app, webview) = app(&dir, mode, "runtime");
        let auth = app.state::<crate::auth::AuthState>();
        let host = auth.get().unwrap();
        let operations = app.state::<OperationState>();
        let log = operations.log().unwrap();
        let key = scada_host::operation_db::KeyRef {
            endpoint: "http://127.0.0.1:8722".into(),
            id: "registered".into(),
        };
        tauri::async_runtime::block_on(async {
            // The move signs the new Admin in.
            host.users_create(
                "chief",
                "Passw0rd!Passw0rd",
                "管理者",
                scada_host::auth::Role::Admin,
            )
            .await
            .unwrap();
            host.transition_to_operational("chief", "Passw0rd!Passw0rd")
                .await
                .unwrap();
            log.key_registered(1_000, &key).await.unwrap();
        });
        let held = tauri::async_runtime::block_on(operations.hold_key_lock_for_test());
        let result = std::thread::scope(|scope| {
            let waiting = scope.spawn(|| invoke(&webview, "operation_key_delete", json!({})));
            // Let the deletion reach the key lock.
            std::thread::sleep(std::time::Duration::from_millis(300));
            if log_out {
                tauri::async_runtime::block_on(host.logout()).unwrap();
            }
            drop(held);
            waiting.join().unwrap()
        });
        if log_out {
            assert_eq!(result, Err(json!("unauthorized")));
            assert_eq!(log.key(), Some(key));
        } else {
            assert_eq!(result.unwrap()["keyEndpoint"], Value::Null);
            assert_eq!(log.key(), None);
        }
    }
}

const INSTRUMENT: &str = include_str!("../../../../examples/instrument-faceplate.project.json");

/// Writes the instrument sample as the startup file and returns the batch
/// request of its mode table's 「MAN にする」 for TIC-01 and TIC-02 (#312 W4c).
fn batch_startup(mode: &AppMode) -> Value {
    let AppMode::Runtime { project_path } = mode else {
        unreachable!()
    };
    std::fs::write(project_path, INSTRUMENT).unwrap();
    let doc: Value = serde_json::from_str(INSTRUMENT).unwrap();
    json!({
        "projectId": doc["manifest"]["projectId"],
        "projectDigest": scada_host::alarm_project::file_hash(INSTRUMENT.as_bytes()),
        "screenId": "0199f900-0000-7000-8000-000000000002",
        "objectId": "0199f900-0000-7000-8000-000000000602",
        "actionIndex": 0,
        "rows": [
            {"row": 1, "equipmentId": "0199f900-0000-7000-8000-000000000201",
             "slotName": "mode", "expectedValue": 1},
            {"row": 2, "equipmentId": "0199f900-0000-7000-8000-000000000202",
             "slotName": "mode", "expectedValue": 1},
        ],
        "hub": {
            "instanceId": "0190a0b0-0000-7000-8000-0000000000aa",
            "hubId": "0b1f9c1e-5d5a-4d57-8f0e-3b1a2c4d5e6f",
            "generation": 1,
        },
    })
}

fn collect_progress(app: &tauri::App<tauri::test::MockRuntime>) -> Arc<Mutex<Vec<Value>>> {
    use tauri::Listener;
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    app.listen_any(crate::operation_batch::BATCH_PROGRESS_EVENT, move |event| {
        sink.lock()
            .unwrap()
            .push(serde_json::from_str(event.payload()).unwrap());
    });
    events
}

/// No saved Hub: every row is checked and recorded `hub_no_reader`,
/// which does not stop the batch; each row's start and result are emitted
/// in order.
#[test]
fn a_runtime_batch_without_a_hub_runs_every_row_and_emits_its_progress() {
    let dir = TempDir::new();
    let mode = runtime_mode(&dir);
    let request = batch_startup(&mode);
    let (app, webview) = app(&dir, mode, "runtime");
    let events = collect_progress(&app);

    let result = invoke(
        &webview,
        "operation_write_batch",
        json!({"request": request}),
    )
    .unwrap();
    assert_eq!(result["reason"], Value::Null, "{result}");
    assert_eq!(result["stoppedAt"], Value::Null, "{result}");
    let rows = result["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    for (row, number) in rows.iter().zip([1, 2]) {
        assert_eq!(row["row"], number);
        assert_eq!(row["outcome"], "refused", "{row}");
        assert_eq!(row["reason"], "hub_no_reader", "{row}");
        assert!(row["recordId"].is_string(), "{row}");
    }
    let events = events.lock().unwrap();
    let seen: Vec<(Value, Value, bool)> = events
        .iter()
        .map(|event| {
            assert_eq!(event["total"], 2);
            (
                event["index"].clone(),
                event["row"].clone(),
                event["result"].is_null(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        vec![
            (json!(0), json!(1), true),
            (json!(0), json!(1), false),
            (json!(1), json!(2), true),
            (json!(1), json!(2), false),
        ]
    );
    assert_eq!(events[1]["result"]["reason"], "hub_no_reader");
    // Nothing runs after the command: the cancel has nothing to stop.
    assert_eq!(
        invoke(&webview, "operation_write_batch_cancel", json!({})).unwrap(),
        json!(false)
    );
}

/// The confirmed list was made against another Project: no row is sent,
/// every row is recorded `project_changed`, and no progress is emitted.
#[test]
fn a_batch_against_another_digest_is_refused_whole() {
    let dir = TempDir::new();
    let mode = runtime_mode(&dir);
    let mut request = batch_startup(&mode);
    request["projectDigest"] = json!("0".repeat(64));
    let (app, webview) = app(&dir, mode, "runtime");
    let events = collect_progress(&app);

    let result = invoke(
        &webview,
        "operation_write_batch",
        json!({"request": request}),
    )
    .unwrap();
    assert_eq!(result["reason"], "project_changed", "{result}");
    let rows = result["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows
        .iter()
        .all(|row| row["reason"] == "project_changed" && row["recordId"].is_string()));
    assert!(events.lock().unwrap().is_empty());
}

/// A malformed batch (no rows) is `invalid_request` without rows or record.
#[test]
fn an_empty_batch_is_invalid_request() {
    let dir = TempDir::new();
    let mode = runtime_mode(&dir);
    let mut request = batch_startup(&mode);
    request["rows"] = json!([]);
    let (_app, webview) = app(&dir, mode, "runtime");

    let result = invoke(
        &webview,
        "operation_write_batch",
        json!({"request": request}),
    )
    .unwrap();
    assert_eq!(result["reason"], "invalid_request", "{result}");
    assert_eq!(result["rows"], json!([]));
}

// S9b-5b: the write key is the server's.

fn save_shared(dir: &TempDir) {
    scada_server::save_connection_setting(
        &dir.0,
        &scada_server::ConnectionSetting::Shared {
            url: "http://127.0.0.1:9".into(),
            service_id: scada_server::ServiceId::generate(),
            certificate_fingerprint: None,
            terminal_id: None,
        },
    )
    .unwrap();
}

/// The start of Runtime on a terminal that launched as a shared terminal
/// with a write key left from before: the key is dropped from the record
/// and the keyring, and nothing is given to a server.
#[test]
fn a_shared_terminal_deletes_its_write_key_at_the_start() {
    let dir = TempDir::new();
    save_shared(&dir);
    let store: Arc<dyn scada_host::operation_key::WriteKeyStore> =
        Arc::new(crate::mode_tests::MemoryWriteKeys::default());
    let operations = tauri::async_runtime::block_on(OperationState::open(
        Ok::<_, ()>(&dir.0),
        Ok(store.clone()),
    ));
    let log = operations.log().unwrap();
    tauri::async_runtime::block_on(scada_host::operation_key::register(
        store.as_ref(),
        &log,
        "old-terminal-key",
        Some("http://127.0.0.1:9"),
        1,
    ))
    .unwrap();
    let id = log.key().unwrap().id;
    assert!(store.get(&id).unwrap().is_some());
    let server = crate::server::ServerHost::launch_with(
        Ok(dir.0.clone()),
        Arc::new(scada_server::MemoryKeyStore::default()),
        0,
    );
    tauri::async_runtime::block_on(crate::operation::start_server_key(&operations, &server));
    assert_eq!(log.key(), None);
    assert_eq!(store.get(&id).unwrap(), None);
    tauri::async_runtime::block_on(server.stop());
}

/// A keyring whose removals fail while `fail` is set.
#[derive(Default)]
struct FlakyKeys {
    keys: crate::mode_tests::MemoryWriteKeys,
    fail: std::sync::atomic::AtomicBool,
}

impl scada_host::operation_key::WriteKeyStore for FlakyKeys {
    fn get(&self, id: &str) -> Result<Option<String>, scada_host::operation_key::KeyError> {
        self.keys.get(id)
    }

    fn set(&self, id: &str, secret: &str) -> Result<(), scada_host::operation_key::KeyError> {
        self.keys.set(id, secret)
    }

    fn delete(&self, id: &str) -> Result<(), scada_host::operation_key::KeyError> {
        if self.fail.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(scada_host::operation_key::KeyError::KeyStore);
        }
        self.keys.delete(id)
    }
}

/// The keyring refuses the removal at the first start: the key is dropped
/// from the record (never a writer) and its entry stays marked; the next
/// start removes it and the mark.
#[test]
fn a_shared_terminals_failed_key_removal_is_retried_at_the_next_start() {
    let dir = TempDir::new();
    save_shared(&dir);
    let flaky = Arc::new(FlakyKeys::default());
    let store: Arc<dyn scada_host::operation_key::WriteKeyStore> = flaky.clone();
    let operations = tauri::async_runtime::block_on(OperationState::open(
        Ok::<_, ()>(&dir.0),
        Ok(store.clone()),
    ));
    let log = operations.log().unwrap();
    tauri::async_runtime::block_on(scada_host::operation_key::register(
        store.as_ref(),
        &log,
        "old-terminal-key",
        Some("http://127.0.0.1:9"),
        1,
    ))
    .unwrap();
    let id = log.key().unwrap().id;
    let server = crate::server::ServerHost::launch_with(
        Ok(dir.0.clone()),
        Arc::new(scada_server::MemoryKeyStore::default()),
        0,
    );
    let start =
        || tauri::async_runtime::block_on(crate::operation::start_server_key(&operations, &server));
    flaky.fail.store(true, std::sync::atomic::Ordering::SeqCst);
    start();
    assert_eq!(log.key(), None);
    assert!(store.get(&id).unwrap().is_some());
    assert_eq!(
        tauri::async_runtime::block_on(log.keys_deleting()).unwrap(),
        std::slice::from_ref(&id)
    );
    assert!(scada_host::operation_key::load(store.as_ref(), &log)
        .unwrap()
        .is_none());
    assert_eq!(
        log.write_status().state,
        scada_host::operation_db::WriteState::Ready
    );
    flaky.fail.store(false, std::sync::atomic::Ordering::SeqCst);
    start();
    assert_eq!(store.get(&id).unwrap(), None);
    assert!(tauri::async_runtime::block_on(log.keys_deleting())
        .unwrap()
        .is_empty());
    tauri::async_runtime::block_on(server.stop());
}

/// A shared terminal never registers a write key: `not_embedded`, nothing
/// stored.
#[test]
fn a_shared_terminal_refuses_to_register_a_write_key() {
    let dir = TempDir::new();
    save_shared(&dir);
    let (app, webview) = app(&dir, runtime_mode(&dir), "runtime");
    assert_eq!(
        invoke(
            &webview,
            "operation_key_register",
            json!({"secret": "a-write-key"})
        ),
        Err(json!("not_embedded"))
    );
    let log = app.state::<OperationState>().log().unwrap();
    assert_eq!(log.key(), None);
}

/// PR-R4: a shared terminal keeps no Hub record of its own; its view and its
/// write ask the server for the Hub's contract, `hubId` and catalog. The
/// view is not blocked by the Hub, and the write gets past the Hub to the
/// server's catalog (`catalog_pending`: this window has not started its
/// read, so no revision is subscribed yet), never refused
/// for a Hub this terminal cannot read.
#[test]
fn a_shared_terminal_checks_its_writes_through_the_server_without_a_hub_record() {
    let hub = tauri::async_runtime::block_on(crate::native_tests::MockHub::start());
    let a_dir = TempDir::new();
    let (a_app, a) = app(&a_dir, AppMode::Editor, "editor");
    crate::native_tests::give_reader(&a_app, &hub);
    let a_status = invoke(&a, "server_status", json!({})).unwrap();
    let url = a_status["server"]["listen"][0].as_str().unwrap().to_owned();
    let service_id = a_status["server"]["serviceId"].as_str().unwrap().to_owned();

    let b_dir = TempDir::new();
    scada_server::save_connection_setting(
        &b_dir.0,
        &scada_server::ConnectionSetting::Shared {
            url,
            service_id: service_id.parse().unwrap(),
            certificate_fingerprint: None,
            terminal_id: None,
        },
    )
    .unwrap();
    let mode = runtime_mode(&b_dir);
    let request = startup(&mode);
    // Registered by a pairing (段階 3) before it starts.
    let keys = crate::mode_tests::paired_keys(&a_app, "B");
    let (b_app, b) = crate::mode_tests::app_with_keys(&b_dir, mode, "runtime", keys);
    assert!(b_app
        .state::<crate::NativeHost>()
        .bootstrap
        .record()
        .unwrap()
        .is_none());
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while invoke(&b, "server_status", json!({})).unwrap()["state"] != json!("connected") {
        assert!(std::time::Instant::now() < until, "not connected");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    let view = invoke(
        &b,
        "operation_view",
        json!({"request": {"equipmentId": PUMP}}),
    )
    .unwrap();
    assert_eq!(view["blocked"], Value::Null, "{view}");
    // The confirmation saw the values A's server read (§7.1 の 7).
    let mut request = request;
    let server = &invoke(&a, "server_status", json!({})).unwrap()["server"];
    request["hub"] = json!({
        "instanceId": server["instanceId"],
        "hubId": server["hub"]["hubId"],
        "generation": server["hub"]["generation"],
    });
    let result = invoke(&b, "operation_write", json!({"request": request})).unwrap();
    assert_eq!(result["outcome"], "refused", "{result}");
    assert_eq!(result["reason"], "catalog_pending", "{result}");

    tauri::async_runtime::block_on(b_app.state::<crate::server::ServerHost>().stop());
    tauri::async_runtime::block_on(a_app.state::<crate::server::ServerHost>().stop());
}
