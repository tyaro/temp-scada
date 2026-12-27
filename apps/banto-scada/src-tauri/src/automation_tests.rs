//! The automations' commands (S10b A3) through the IPC: the apply of the
//! saved Project with the name of who applied it, the stop and the resume,
//! and what is refused.
use crate::app_mode::AppMode;
use crate::auth::AuthState;
use crate::automation::FILE_WAIT;
use crate::mode_tests::{app, invoke, runtime_mode, TempDir};
use crate::native_tests::{give_reader, MockHub, HUB_ID};
use crate::project::ProjectFileState;
use crate::server::ServerHost;
use crate::settings_admin_tests::{operate, PASSWORD};
use scada_host::project_file::ProjectFormat;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Mutex};
use std::time::Duration;
use tauri::async_runtime::block_on;
use tauri::Manager;

const OTHER_HUB: &str = "1c20ad2f-6e6b-4e68-9a1f-4c2b3d5e6f70";
const ID: &str = "0199f900-0000-7000-8000-000000000001";

fn project(constant: Value) -> Value {
    let mut project: Value =
        serde_json::from_str(include_str!("../../../../examples/minimal.project.json")).unwrap();
    project["automations"] = json!([{
        "id": ID, "name": "処理1", "enabled": true,
        "trigger": {"kind": "risingEdge", "tag": "Demo.Bool"},
        "action": {"kind": "write", "target": "Demo.Number", "value": {"constant": constant}},
    }]);
    project
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    /// The bytes are read.
    Read,
    /// They are about to be checked.
    Check,
}

/// The files whose next `Step` is held: told by the sender, let go by the
/// receiver.
type Held = (PathBuf, Step, mpsc::Sender<()>, mpsc::Receiver<()>);
static HELD: Mutex<Vec<Held>> = Mutex::new(Vec::new());

fn hold(path: &Path, step: Step) {
    let mut held = HELD.lock().unwrap();
    let Some(at) = held
        .iter()
        .position(|(of, at, ..)| of == path && *at == step)
    else {
        return;
    };
    let (_, _, reached, go) = held.swap_remove(at);
    drop(held);
    reached.send(()).unwrap();
    let _ = go.recv();
}

pub(crate) fn file_was_read(path: &Path) {
    hold(path, Step::Read);
}

pub(crate) fn file_is_checked(path: &Path) {
    hold(path, Step::Check);
}

/// The Hub the screen shows, once the server has seen it.
fn hub_shown(webview: &tauri::WebviewWindow<tauri::test::MockRuntime>) -> Value {
    for _ in 0..400 {
        let now = invoke(webview, "server_automations", json!({})).unwrap();
        if now["hubId"].is_string() {
            return now["hubId"].clone();
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("the server did not see the Hub");
}

#[test]
fn a_slow_file_does_not_hold_a_stop_and_a_save_meanwhile_refuses_the_apply() {
    let hub = block_on(MockHub::start());
    let dir = TempDir::new();
    let (app, webview) = app(&dir, AppMode::Editor, "editor");
    let path = dir.0.join("plant.json");
    std::fs::write(&path, project(json!(3)).to_string()).unwrap();
    let files = app.state::<ProjectFileState>();
    let file_id = files.0.read(&path).unwrap().file_id;
    give_reader(&app, &hub);
    let webview = &webview;
    let apply = || {
        let saved = invoke(
            webview,
            "server_automations_saved",
            json!({"fileId": file_id}),
        );
        let digest = saved.unwrap()["saved"]["projectDigest"].clone();
        let now = invoke(webview, "server_automations", json!({})).unwrap();
        let revision = now["applied"]["revision"].as_u64().unwrap_or(0);
        let args = json!({"fileId": file_id, "projectDigest": digest,
            "revision": revision, "hubId": hub_shown(webview)});
        invoke(webview, "server_automations_apply", args).unwrap()
    };
    assert_eq!(apply()["kind"], json!("applied"));

    // Holds the read after the Hub's answer while `meanwhile` runs.
    let applied_while = |meanwhile: &dyn Fn()| {
        let (told, read) = mpsc::channel();
        let (go, wait) = mpsc::channel();
        let of = path.clone();
        hub.before_next_catalog(move || HELD.lock().unwrap().push((of, Step::Read, told, wait)));
        std::thread::scope(|scope| {
            let applying = scope.spawn(apply);
            read.recv_timeout(Duration::from_secs(20)).unwrap();
            meanwhile();
            assert!(!applying.is_finished());
            go.send(()).unwrap();
            applying.join().unwrap()
        })
    };
    let answer = applied_while(&|| {
        let stopped = invoke(
            webview,
            "server_automation_stop",
            json!({"automationId": ID}),
        );
        assert_eq!(stopped.unwrap()["automationId"], json!(ID));
    });
    assert_eq!(answer["applied"]["revision"], json!(2), "{answer}");

    let answer = applied_while(&|| {
        let newer = project(json!(4)).to_string();
        let format = ProjectFormat::of(&path).unwrap();
        files.0.write(&path, format, newer.as_bytes()).unwrap();
    });
    assert_eq!(
        answer,
        json!({"kind": "refused", "reason": "projectChanged"})
    );
    block_on(app.state::<ServerHost>().stop());
}

/// The first check of a process builds the Project's schema, which can take
/// longer than the disk is waited for. No more than four files are held
/// meanwhile, and one waiting for its turn is not one that could not be read.
#[test]
fn slow_checks_are_bounded_and_are_not_files_that_could_not_be_read() {
    let dir = TempDir::new();
    let (app, webview) = app(&dir, AppMode::Editor, "editor");
    let files = app.state::<ProjectFileState>();
    let text = project(json!(3)).to_string();
    let held = |name: String, step: Step| {
        let path = dir.0.join(name);
        std::fs::write(&path, &text).unwrap();
        let file_id = files.0.read(&path).unwrap().file_id;
        let (told, reached) = mpsc::channel();
        let (go, wait) = mpsc::channel();
        HELD.lock().unwrap().push((path, step, told, wait));
        (file_id, reached, go)
    };
    let saved = |file_id: u64| {
        let args = json!({"fileId": file_id});
        invoke(&webview, "server_automations_saved", args).unwrap()
    };
    let saved = &saved;
    std::thread::scope(|scope| {
        let checked: Vec<_> = (0..4)
            .map(|at| {
                let (file_id, reached, go) = held(format!("{at}.json"), Step::Check);
                (scope.spawn(move || saved(file_id)), reached, go)
            })
            .collect();
        for (_, reached, _) in &checked {
            reached.recv_timeout(Duration::from_secs(20)).unwrap();
        }
        let (file_id, read, go) = held("later.json".into(), Step::Read);
        let later = scope.spawn(move || saved(file_id));

        // Neither a stop (nothing is applied) nor the logout waits for them.
        let stopped = invoke(
            &webview,
            "server_automation_stop",
            json!({"automationId": ID}),
        );
        assert_eq!(stopped.unwrap_err()["code"], json!("invalid_request"));
        invoke(&webview, "auth_logout", json!({})).unwrap();

        let waited = read.recv_timeout(FILE_WAIT + Duration::from_millis(500));
        assert_eq!(waited, Err(mpsc::RecvTimeoutError::Timeout));
        for (answer, _, go) in checked {
            go.send(()).unwrap();
            let answer = answer.join().unwrap();
            assert_eq!(answer["kind"], json!("saved"), "{answer}");
        }
        read.recv_timeout(Duration::from_secs(20)).unwrap();
        go.send(()).unwrap();
        let answer = later.join().unwrap();
        assert_eq!(answer["kind"], json!("saved"), "{answer}");
    });
    block_on(app.state::<ServerHost>().stop());
}

#[test]
fn the_saved_automations_are_applied_stopped_and_resumed_by_name() {
    let hub = block_on(MockHub::start());
    let dir = TempDir::new();
    let (app, webview) = app(&dir, AppMode::Editor, "editor");
    let call = |command: &str, args: Value| invoke(&webview, command, args);
    let status = || call("server_automations", json!({})).unwrap();
    assert_eq!(
        status(),
        json!({"openExecutions": [], "stopped": [], "standingRequests": [], "uncertainRuns": [], "batches": {
            "keepsChanges": true, "sending": {"kind": "notCompared"},
            "notSent": "batch_no_key", "limit": 10_000, "lines": []
        }})
    );

    let path = dir.0.join("plant.json");
    let write = |project: &Value| std::fs::write(&path, project.to_string()).unwrap();
    write(&project(json!(3)));
    let files = app.state::<ProjectFileState>();
    let file_id = files.0.read(&path).unwrap().file_id;
    let saved = || call("server_automations_saved", json!({"fileId": file_id})).unwrap();
    let shown = saved();
    assert_eq!(shown["kind"], json!("saved"));
    assert_eq!(
        shown["saved"]["automations"],
        project(json!(3))["automations"]
    );
    let apply_to = |hub: &str, revision: u64, shown: &Value| {
        let digest = &shown["saved"]["projectDigest"];
        call(
            "server_automations_apply",
            json!({"fileId": file_id, "projectDigest": digest, "revision": revision, "hubId": hub}),
        )
    };
    let apply_over = |revision: u64, shown: &Value| apply_to(HUB_ID, revision, shown);
    let apply = |shown: &Value| {
        let revision = status()["applied"]["revision"].as_u64().unwrap_or(0);
        apply_over(revision, shown)
    };

    // The types cannot be checked without the Hub.
    let refused = apply(&shown).unwrap();
    assert_eq!(refused["kind"], json!("rejected"), "{refused}");
    assert_eq!(refused["error"]["kind"], json!("hub"));
    give_reader(&app, &hub);
    assert_eq!(hub_shown(&webview), json!(HUB_ID));

    // Login-free before operation.
    let applied = apply(&shown).unwrap();
    assert_eq!(applied["kind"], json!("applied"), "{applied}");
    assert_eq!(applied["applied"]["revision"], json!(1));
    assert_eq!(status()["applied"]["appliedBy"], json!("未ログイン"));

    let desktop = app.state::<AuthState>();
    let desktop = desktop.get().unwrap();
    operate(desktop);
    assert_eq!(apply(&shown), Err(json!("unauthorized")));
    assert!(block_on(desktop.login("chief", PASSWORD)).unwrap().success);

    // Saved again since the screen showed it, then of a wrong type.
    write(&project(json!(true)));
    assert_eq!(
        apply(&shown).unwrap(),
        json!({"kind": "refused", "reason": "projectChanged"})
    );
    let refused = apply(&saved()).unwrap();
    assert_eq!(refused["error"]["kind"], json!("types"), "{refused}");
    assert_eq!(status()["applied"]["revision"], json!(1));
    write(&project(json!(4)));
    assert_eq!(apply(&saved()).unwrap()["kind"], json!("applied"));
    let now = status();
    assert_eq!(now["applied"]["revision"], json!(2));
    assert_eq!(now["applied"]["appliedBy"], json!("chief"));
    assert_eq!(
        now["applied"]["projectDigest"],
        saved()["saved"]["projectDigest"]
    );

    // The difference was confirmed against an older definition.
    assert_eq!(
        apply_over(1, &saved()).unwrap()["error"],
        json!({"kind": "superseded", "revision": 2})
    );
    assert_eq!(status()["applied"]["revision"], json!(2));

    // The Hub was switched after the confirmation, to one with the same tags:
    // neither the file nor the revision tells.
    let other = block_on(MockHub::start_as(OTHER_HUB, 0.0));
    give_reader(&app, &other);
    let refused = apply(&saved()).unwrap();
    assert_eq!(
        refused,
        json!({"kind": "rejected", "error": {"kind": "hubChanged", "hubId": OTHER_HUB}})
    );
    assert_eq!(status()["applied"]["revision"], json!(2));
    assert_eq!(status()["applied"]["hubId"], json!(HUB_ID));
    // Confirmed again for the Hub of now.
    assert_eq!(hub_shown(&webview), json!(OTHER_HUB));
    let applied = apply_to(OTHER_HUB, 2, &saved()).unwrap();
    assert_eq!(applied["applied"]["hubId"], json!(OTHER_HUB), "{applied}");
    give_reader(&app, &hub);
    assert_eq!(apply(&saved()).unwrap()["applied"]["revision"], json!(4));

    // Saved again while the Hub was asked: the older one is not stored.
    let shown = saved();
    let (later, newer) = (path.clone(), project(json!(5)).to_string());
    hub.before_next_catalog(move || std::fs::write(later, newer).unwrap());
    assert_eq!(
        apply(&shown).unwrap(),
        json!({"kind": "refused", "reason": "projectChanged"})
    );
    assert_eq!(status()["applied"]["revision"], json!(4));

    let id = json!({"automationId": ID});
    let stopped = call("server_automation_stop", id.clone()).unwrap();
    assert_eq!(stopped["stoppedBy"], json!("chief"));
    assert_eq!(status()["stopped"], json!([stopped]));
    let resume = |revision: u64| {
        let confirmed = json!({"revision": revision, "stops": [stopped["stopId"]]});
        let args = json!({"automationId": ID, "confirmed": confirmed});
        call("server_automation_resume", args)
    };
    assert_eq!(resume(3).unwrap_err()["code"], json!("invalid_request"));
    assert_eq!(resume(4), Ok(json!(true)));
    assert_eq!(resume(4), Ok(json!(false)));
    assert_eq!(status()["stopped"], json!([]));
    let refused = call(
        "server_automation_cleanup_retry",
        json!({"requestTag": "Demo.Bool", "runId": ID}),
    );
    assert_eq!(refused.unwrap_err()["code"], json!("invalid_request"));
    assert_eq!(
        call("server_automation_runs", json!({"limit": 10})),
        Ok(json!([]))
    );
    assert_eq!(
        call("server_automation_batch", json!({"runId": ID})),
        Ok(Value::Null)
    );
    assert_eq!(status()["batches"]["lines"], json!([]));
    assert_eq!(
        call("server_automation_batches", json!({})),
        Ok(json!({"held": [], "first": []}))
    );
    for (command, args) in batch_decisions() {
        let refused = call(command, args).unwrap_err();
        assert_eq!(refused["code"], json!("invalid_request"), "{command}");
    }

    // Not a Project, and no file.
    std::fs::write(&path, b"{}").unwrap();
    assert_eq!(
        saved(),
        json!({"kind": "refused", "reason": "invalidProject"})
    );
    assert_eq!(
        call("server_automations_saved", json!({"fileId": 999})).unwrap(),
        json!({"kind": "refused", "reason": "unknownFile"})
    );
    block_on(app.state::<ServerHost>().stop());
}

/// What an Admin decides about the kept batches, of one that is not there.
fn batch_decisions() -> [(&'static str, Value); 5] {
    let changes = json!({"runId": ID, "changes": 0});
    let confirmed = json!({"changes": 0, "contractVersion": "v"});
    let same = json!({"hubId": "h", "revision": 0, "command": "c", "from": "a", "to": "b"});
    [
        (
            "server_automation_batch_resend",
            json!({"runId": ID, "confirmed": confirmed}),
        ),
        ("server_automation_batch_drop", changes.clone()),
        ("server_automation_batch_hold", changes),
        ("server_automation_batches_move", json!({"same": same})),
        (
            "server_automation_batch_sending_resume",
            json!({"stopId": ID}),
        ),
    ]
}

#[test]
fn the_runtime_stops_and_resumes_and_a_shared_terminal_has_no_automations() {
    let dir = TempDir::new();
    let (runtime, webview) = app(&dir, runtime_mode(&dir), "runtime");
    assert!(invoke(&webview, "server_automations", json!({})).is_ok());
    // Past the login: the server's own answer (nothing is applied).
    let refused = invoke(
        &webview,
        "server_automation_stop",
        json!({"automationId": ID}),
    );
    assert_eq!(refused.unwrap_err()["code"], json!("invalid_request"));
    assert_eq!(
        invoke(
            &webview,
            "server_automation_resume",
            json!({"automationId": ID, "confirmed": {"revision": 0, "stops": []}})
        ),
        Ok(json!(false))
    );
    block_on(runtime.state::<ServerHost>().stop());

    let dir = TempDir::new();
    scada_server::save_connection_setting(
        &dir.0,
        &scada_server::ConnectionSetting::Shared {
            url: "http://127.0.0.1:9".into(),
            service_id: "0190a0b0-0000-7000-8000-000000000001".parse().unwrap(),
            certificate_fingerprint: None,
            terminal_id: None,
        },
    )
    .unwrap();
    let (shared, webview) = app(&dir, AppMode::Editor, "editor");
    for (command, args) in [
        ("server_automations", json!({})),
        ("server_automation_runs", json!({"limit": 1})),
        ("server_automation_batch", json!({"runId": ID})),
        ("server_automation_stop", json!({"automationId": ID})),
        (
            "server_automation_resume",
            json!({"automationId": ID, "confirmed": {"revision": 0, "stops": []}}),
        ),
        (
            "server_automation_cleanup_retry",
            json!({"requestTag": "REQ", "runId": ID}),
        ),
        ("server_automation_batches", json!({})),
    ]
    .into_iter()
    .chain(batch_decisions())
    {
        let refused = invoke(&webview, command, args).unwrap_err();
        assert_eq!(refused["code"], json!("not_embedded"), "{command}");
    }
    block_on(shared.state::<ServerHost>().stop());
}
