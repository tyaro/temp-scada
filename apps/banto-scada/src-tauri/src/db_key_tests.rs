//! The commands of the key of the Hub's DB Commands (S10b B3-2) through the
//! IPC, against a Hub that takes one key.
use crate::app_mode::AppMode;
use crate::auth::AuthState;
use crate::automation::BATCH_TRIALS;
use crate::mode_tests::{app, invoke, TempDir};
use crate::native_tests::{db_key, give_reader, MockHub, HUB_ID};
use crate::operation::{self, OperationState};
use crate::project::ProjectFileState;
use crate::server::ServerHost;
use crate::settings_admin_tests::{operate, PASSWORD};
use serde_json::{json, Value};
use std::sync::mpsc;
use std::time::Duration;
use tauri::async_runtime::block_on;
use tauri::test::MockRuntime;
use tauri::{Manager, WebviewWindow};

fn hub_seen(webview: &WebviewWindow<MockRuntime>) {
    for _ in 0..400 {
        if invoke(webview, "server_db_key", json!({})).unwrap()["hubId"] == json!(HUB_ID) {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("the server did not see the Hub");
}

fn batch_project() -> Value {
    let mut project: Value =
        serde_json::from_str(include_str!("../../../../examples/minimal.project.json")).unwrap();
    project["automations"] = json!([{
        "id": "0199f900-0000-7000-8000-000000000001", "name": "記録", "enabled": true,
        "trigger": {"kind": "risingEdge", "tag": "Demo.Bool"},
        "handshake": {"done": "Demo.Done", "requestOffTimeoutMs": 10000},
        "action": {"kind": "batchRecord", "command": "batch_log", "batchId": "Demo.Lot",
            "values": [{"column": "a", "tag": "Demo.Number"}]},
    }]);
    project
}

/// Why the server does not apply a batch record.
fn apply_batch(
    app: &tauri::App<MockRuntime>,
    webview: &WebviewWindow<MockRuntime>,
    dir: &TempDir,
) -> Value {
    let path = dir.0.join("plant.json");
    std::fs::write(&path, batch_project().to_string()).unwrap();
    let files = app.state::<ProjectFileState>();
    let file_id = files.0.read(&path).unwrap().file_id;
    let file = json!({ "fileId": file_id });
    let saved = invoke(webview, "server_automations_saved", file).unwrap();
    let args = json!({"fileId": file_id, "revision": 0, "hubId": HUB_ID,
        "projectDigest": saved["saved"]["projectDigest"]});
    invoke(webview, "server_automations_apply", args).unwrap()["error"].clone()
}

#[test]
fn a_key_the_hub_takes_is_registered_for_that_hub_and_deleted() {
    let hub = block_on(MockHub::start());
    let dir = TempDir::new();
    let (app, webview) = app(&dir, AppMode::Editor, "editor");
    let call = |command: &str, args: Value| invoke(&webview, command, args);
    let register = |secret: &str| call("server_db_key_register", json!({ "secret": secret }));
    let none = json!({"registered": null, "hubId": null, "usable": false});
    assert_eq!(call("server_db_key", json!({})), Ok(none));
    assert_eq!(register(&db_key()), Err(json!("no_hub")));

    give_reader(&app, &hub);
    hub_seen(&webview);

    // What the apply says without a key, and with one.
    let apply = || apply_batch(&app, &webview, &dir);
    let refused = apply();
    assert!(refused["message"]
        .as_str()
        .unwrap()
        .contains("DB 操作専用キー"));

    assert_eq!(register("bh_read"), Err(json!("invalid_secret")));
    let other = format!("bdb_{}", "6f".repeat(32));
    assert_eq!(register(&other), Err(json!("db_key_refused")));
    let registered = json!({
        "registered": {"endpoint": hub.url, "hubId": HUB_ID}, "hubId": HUB_ID, "usable": true,
    });
    let answer = register(&format!(" {}\n", db_key())).unwrap();
    assert_eq!(
        answer,
        json!({"status": registered, "commands": ["batch_log"]})
    );
    // It goes on to the tags, which this Hub does not have.
    assert_eq!(apply()["kind"], json!("types"));

    // One that is refused does not replace it, and it is found again at the
    // next application of the Hub.
    assert_eq!(register(&other), Err(json!("db_key_refused")));
    assert_eq!(call("server_db_key", json!({})), Ok(registered));
    block_on(operation::apply_hub_record(
        &app.state::<OperationState>(),
        &app.state::<ServerHost>(),
        &app.state(),
    ));
    hub_seen(&webview);
    assert_eq!(apply()["kind"], json!("types"));

    let deleted = call("server_db_key_delete", json!({})).unwrap();
    assert_eq!(deleted["registered"], json!(null));
    assert_eq!(deleted["usable"], json!(false));
    assert_eq!(apply()["kind"], json!("invalid"));
}

#[test]
fn a_key_of_another_hub_is_not_used() {
    let hub = block_on(MockHub::start());
    let dir = TempDir::new();
    let (app, webview) = app(&dir, AppMode::Editor, "editor");
    give_reader(&app, &hub);
    hub_seen(&webview);
    let secret = json!({ "secret": db_key() });
    invoke(&webview, "server_db_key_register", secret).unwrap();

    let other = "1c20ad2f-6e6b-4e68-9a1f-4c2b3d5e6f70";
    let second = block_on(MockHub::start_as(other, 1.0));
    give_reader(&app, &second);
    for _ in 0..400 {
        let now = invoke(&webview, "server_db_key", json!({})).unwrap();
        if now["hubId"] == json!(other) {
            assert_eq!(now["registered"]["hubId"], json!(HUB_ID));
            assert_eq!(now["usable"], json!(false));
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("the server did not see the other Hub");
}

#[test]
fn in_operation_only_an_admin_changes_the_key() {
    let dir = TempDir::new();
    let (app, webview) = app(&dir, AppMode::Editor, "editor");
    operate(app.state::<AuthState>().get().unwrap());
    for (command, args) in [
        ("server_db_key_register", json!({ "secret": db_key() })),
        ("server_db_key_delete", json!({})),
    ] {
        assert_eq!(invoke(&webview, command, args), Err(json!("unauthorized")));
    }
    assert!(invoke(&webview, "server_db_key", json!({})).is_ok());
}

/// A registration that waits for the Hub does not bring back a key deleted
/// meanwhile, nor replace one registered meanwhile.
#[test]
fn a_registration_overtaken_by_another_change_keeps_nothing() {
    let hub = block_on(MockHub::start());
    let dir = TempDir::new();
    let (app, webview) = app(&dir, AppMode::Editor, "editor");
    give_reader(&app, &hub);
    hub_seen(&webview);
    let webview = &webview;
    let register = || {
        let secret = json!({ "secret": db_key() });
        invoke(webview, "server_db_key_register", secret)
    };
    let entry = || {
        let state = app.state::<OperationState>();
        state.db_keys().as_ref().unwrap().get("db").unwrap()
    };
    register().unwrap();
    let overtaken_by = |change: &dyn Fn()| {
        let (told, asked) = mpsc::channel();
        let (go, wait) = mpsc::channel::<()>();
        hub.before_next_commands(move || {
            told.send(()).unwrap();
            let _ = wait.recv();
        });
        std::thread::scope(|scope| {
            let registering = scope.spawn(register);
            asked.recv_timeout(Duration::from_secs(20)).unwrap();
            change();
            go.send(()).unwrap();
            assert_eq!(registering.join().unwrap(), Err(json!("db_key_changed")));
        });
        invoke(webview, "server_db_key", json!({})).unwrap()["usable"].clone()
    };
    let deleted = overtaken_by(&|| {
        invoke(webview, "server_db_key_delete", json!({})).unwrap();
    });
    assert_eq!((deleted, entry()), (json!(false), None));
    // Nothing was given to the server either.
    let refused = apply_batch(&app, webview, &dir);
    assert!(refused["message"].as_str().unwrap().contains("登録して"));

    let other = overtaken_by(&|| {
        register().unwrap();
    });
    assert_eq!(other, json!(true));
    assert!(entry().is_some());
    assert_eq!(apply_batch(&app, webview, &dir)["kind"], json!("types"));
}

/// Only of the file the screen showed; what the Hub's tags say comes back.
#[test]
fn a_batch_record_of_the_shown_file_is_tried() {
    let hub = block_on(MockHub::start());
    let dir = TempDir::new();
    let (app, webview) = app(&dir, AppMode::Editor, "editor");
    give_reader(&app, &hub);
    hub_seen(&webview);
    let path = dir.0.join("plant.json");
    std::fs::write(&path, batch_project().to_string()).unwrap();
    let files = app.state::<ProjectFileState>();
    let file_id = files.0.read(&path).unwrap().file_id;
    let call = |command: &str, args: Value| invoke(&webview, command, args).unwrap();
    let digest = call("server_automations_saved", json!({ "fileId": file_id }))["saved"]
        ["projectDigest"]
        .clone();
    let attempt = |file_id: u64, digest: &Value| {
        let id = "0199f900-0000-7000-8000-000000000001";
        let args = json!({"fileId": file_id, "projectDigest": digest, "automationId": id});
        call("server_automation_batch_try", args)
    };
    let refused = |reason: &str| json!({"kind": "refused", "reason": reason});
    // This Hub has not all the tags.
    let answer = attempt(file_id, &digest);
    assert_eq!(answer["kind"], json!("rejected"));
    assert_eq!(answer["error"]["kind"], json!("types"));
    assert_eq!(attempt(999, &digest), refused("unknownFile"));
    assert_eq!(attempt(file_id, &json!("other")), refused("projectChanged"));
}

/// What changes while a trial waits for its turn is seen before the Hub is
/// asked, and a right lost while it is asked keeps the answer back.
#[test]
fn a_waiting_trial_is_of_the_session_and_the_file_of_its_turn() {
    let hub = block_on(MockHub::start());
    let dir = TempDir::new();
    let (app, webview) = app(&dir, AppMode::Editor, "editor");
    give_reader(&app, &hub);
    hub_seen(&webview);
    let path = dir.0.join("plant.json");
    std::fs::write(&path, batch_project().to_string()).unwrap();
    let file_id = app.state::<ProjectFileState>().0.read(&path).unwrap();
    let file = json!({ "fileId": file_id.file_id });
    let saved = invoke(&webview, "server_automations_saved", file.clone()).unwrap();
    let args = json!({"fileId": file["fileId"],
        "projectDigest": saved["saved"]["projectDigest"],
        "automationId": "0199f900-0000-7000-8000-000000000001"});
    let auth = app.state::<AuthState>();
    let desktop = auth.get().unwrap();
    let chief = operate(desktop);
    let login = |name: &str| assert!(block_on(desktop.login(name, PASSWORD)).unwrap().success);
    let logout = || assert!(block_on(desktop.logout()).is_ok());
    let handover = || {
        logout();
        login("second");
    };
    let demote = || {
        let viewer = scada_host::auth::Role::Viewer;
        block_on(desktop.users_update(chief, "chief", viewer, None)).unwrap();
    };
    let save = || std::fs::write(&path, format!("{} ", batch_project())).unwrap();
    // Whether the Hub was asked for its tags, and the answer.
    let waited = |meanwhile: &dyn Fn()| {
        login("chief");
        let (told, asked) = mpsc::channel();
        hub.before_next_catalog(move || told.send(()).unwrap_or_default());
        let turn = block_on(BATCH_TRIALS.acquire()).unwrap();
        let answer = std::thread::scope(|scope| {
            let trial =
                scope.spawn(|| invoke(&webview, "server_automation_batch_try", args.clone()));
            std::thread::sleep(Duration::from_millis(300));
            meanwhile();
            assert!(!trial.is_finished());
            drop(turn);
            trial.join().unwrap()
        });
        (asked.try_recv().is_ok(), answer)
    };
    let (asked, answer) = waited(&|| {});
    assert!(asked);
    assert_eq!(answer.unwrap()["kind"], json!("rejected"));
    assert_eq!(waited(&logout), (false, Err(json!("unauthorized"))));
    assert_eq!(waited(&handover), (false, Err(json!("auth_changed"))));

    // Once the Hub is asked, nothing waits for the trial.
    logout();
    login("chief");
    let (told, asked) = mpsc::channel();
    let (go, wait) = mpsc::channel::<()>();
    hub.before_next_catalog(move || {
        told.send(()).unwrap();
        let _ = wait.recv();
    });
    let answer = std::thread::scope(|scope| {
        let trial = scope.spawn(|| invoke(&webview, "server_automation_batch_try", args.clone()));
        asked.recv_timeout(Duration::from_secs(20)).unwrap();
        logout();
        assert!(!trial.is_finished());
        go.send(()).unwrap();
        trial.join().unwrap()
    });
    assert_eq!(answer, Err(json!("unauthorized")));

    let changed = json!({"kind": "refused", "reason": "projectChanged"});
    assert_eq!(waited(&save), (false, Ok(changed)));
    std::fs::write(&path, batch_project().to_string()).unwrap();
    let (asked, answer) = waited(&demote);
    assert!(!asked && answer.unwrap_err().is_string());
    block_on(app.state::<ServerHost>().stop());
}
