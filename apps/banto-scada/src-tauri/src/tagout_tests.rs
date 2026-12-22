//! The tag-out commands through the IPC (#315 T1b2): the Runtime window
//! places a tag on an equipment of the applied Project with the code and
//! targets the host resolved, both windows read the list, a shared
//! terminal reads its server's tags with its key, and the server's terminal
//! records a reconciliation after the tags were lost.
use crate::app_mode::AppMode;
use crate::mode_tests::{app, app_with_auth_in, invoke, runtime_mode, TempDir};
use crate::operation_tests::{project_bytes, COMMAND_TAG, PUMP};
use crate::server::ServerHost;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tauri::Manager;

/// Writes the startup Project and returns its id and digest.
fn startup(mode: &AppMode) -> (Value, String) {
    let AppMode::Runtime { project_path } = mode else {
        unreachable!()
    };
    let bytes = project_bytes();
    std::fs::write(project_path, &bytes).unwrap();
    let doc: Value = serde_json::from_slice(&bytes).unwrap();
    (
        doc["manifest"]["projectId"].clone(),
        scada_host::alarm_project::file_hash(&bytes),
    )
}

/// The server's terminal started again as Editor on the same directory.
fn editor_again(
    dir: &TempDir,
) -> (
    tauri::App<tauri::test::MockRuntime>,
    tauri::WebviewWindow<tauri::test::MockRuntime>,
) {
    static STARTS: AtomicUsize = AtomicUsize::new(0);
    let start = STARTS.fetch_add(1, Ordering::Relaxed);
    let auth_dir = dir.0.join(format!("auth-{start}"));
    std::fs::create_dir(&auth_dir).unwrap();
    let keys = Arc::new(scada_server::MemoryKeyStore::default());
    app_with_auth_in(dir, &auth_dir, AppMode::Editor, "editor", keys)
}

fn place(project_id: &Value, digest: &str, equipment: &str) -> Value {
    json!({"request": {
        "projectId": project_id, "projectDigest": digest,
        "equipmentId": equipment, "reason": "点検中"},
        "operator": scada_host::tagout_access::NO_OPERATOR_KEY})
}

#[test]
fn the_runtime_places_and_removes_a_tag_resolved_from_its_project() {
    let dir = TempDir::new();
    let mode = runtime_mode(&dir);
    let (project_id, digest) = startup(&mode);
    let (app, webview) = app(&dir, mode, "runtime");

    let tag = invoke(&webview, "tagout_place", place(&project_id, &digest, PUMP)).unwrap();
    assert_eq!(tag["equipmentId"], json!(PUMP));
    assert_eq!(
        tag["placedFrom"]["name"],
        json!(scada_server::EMBEDDED_TERMINAL_NAME)
    );
    assert!(!tag["equipmentCode"].as_str().unwrap().is_empty());
    // The targets come from the host's Project, never from the webview.
    let targets = tag["targets"].as_array().unwrap();
    assert!(targets.contains(&json!(COMMAND_TAG)), "{targets:?}");

    let list = invoke(&webview, "tagout_list", json!({})).unwrap();
    assert_eq!(list["tagout"], json!({"state": "ready"}));
    assert_eq!(list["tags"], json!([tag]));

    // The host refuses before asking the server, and records nothing.
    let refused = invoke(
        &webview,
        "tagout_place",
        place(&project_id, &digest, "nope"),
    );
    assert_eq!(refused.unwrap_err()["code"], json!("unknown_equipment"));
    let refused = invoke(&webview, "tagout_place", place(&project_id, "other", PUMP));
    assert_eq!(refused.unwrap_err()["code"], json!("project_changed"));
    // The server's refusals come back with their code (and are recorded).
    let refused = invoke(&webview, "tagout_place", place(&project_id, &digest, PUMP));
    assert_eq!(refused.unwrap_err()["code"], json!("already_tagged"));
    // Not the user the dialog showed (nobody before operation): refused,
    // nothing changed (tagout-operator-identity §7).
    let mut other = place(&project_id, &digest, PUMP);
    other["operator"] = json!("local:1");
    let refused = invoke(&webview, "tagout_place", other);
    assert_eq!(refused.unwrap_err()["code"], json!("alarm_session_expired"));

    let removed = invoke(
        &webview,
        "tagout_remove",
        json!({"request": {
            "projectId": project_id, "equipmentId": PUMP, "tagId": tag["id"]},
            "operator": scada_host::tagout_access::NO_OPERATOR_KEY}),
    )
    .unwrap();
    assert_eq!(removed["id"], tag["id"]);
    let history = invoke(&webview, "tagout_history", json!({"limit": 10})).unwrap();
    let kinds: Vec<_> = history
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].clone())
        .collect();
    // The mismatch is refused before the server is asked: no row.
    assert_eq!(kinds, [json!("removed"), json!("refused"), json!("placed")]);
    tauri::async_runtime::block_on(app.state::<ServerHost>().stop());
}

#[test]
fn a_shared_terminal_reads_the_tags_of_its_server_with_its_key() {
    let a_dir = TempDir::new();
    let a_mode = runtime_mode(&a_dir);
    let (project_id, digest) = startup(&a_mode);
    let (a_app, a) = app(&a_dir, a_mode, "runtime");
    let tag = invoke(&a, "tagout_place", place(&project_id, &digest, PUMP)).unwrap();
    let a_status = invoke(&a, "server_status", json!({})).unwrap();
    let url = a_status["server"]["listen"][0].as_str().unwrap().to_owned();
    let service_id = a_status["server"]["serviceId"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let shared = |dir: &TempDir| {
        scada_server::save_connection_setting(
            &dir.0,
            &scada_server::ConnectionSetting::Shared {
                url: url.clone(),
                service_id,
                certificate_fingerprint: None,
                terminal_id: None,
            },
        )
        .unwrap();
    };

    // Not registered: nothing is sent, the reason is told.
    let c_dir = TempDir::new();
    shared(&c_dir);
    let (c_app, c) = app(&c_dir, AppMode::Editor, "editor");
    let refused = invoke(&c, "tagout_list", json!({})).unwrap_err();
    assert_eq!(refused["code"], json!("not_registered"));
    tauri::async_runtime::block_on(c_app.state::<ServerHost>().stop());

    // Registered by a pairing (段階 3) before it starts.
    let b_dir = TempDir::new();
    shared(&b_dir);
    let keys = crate::mode_tests::paired_keys(&a_app, "B 端末");
    let (b_app, b) = crate::mode_tests::app_with_keys(&b_dir, AppMode::Editor, "editor", keys);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while invoke(&b, "server_status", json!({})).unwrap()["state"] != json!("connected") {
        assert!(std::time::Instant::now() < until, "not connected");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    let list = invoke(&b, "tagout_list", json!({})).unwrap();
    assert_eq!(list["tags"], json!([tag]));
    let history = invoke(&b, "tagout_history", json!({"limit": 1})).unwrap();
    assert_eq!(history[0]["kind"], json!("placed"));
    // Recording a reconciliation is the server's terminal's.
    let refused = invoke(&b, "server_tagout_reconcile", json!({"note": "照合した"}));
    assert_eq!(refused.unwrap_err()["code"], json!("not_embedded"));
    let refused = invoke(&b, "server_tagout_restore", json!({}));
    assert_eq!(refused.unwrap_err()["code"], json!("not_embedded"));

    tauri::async_runtime::block_on(b_app.state::<ServerHost>().stop());
    tauri::async_runtime::block_on(a_app.state::<ServerHost>().stop());
}

#[test]
fn the_server_terminal_records_a_reconciliation_after_the_tags_were_lost() {
    let dir = TempDir::new();
    let mode = runtime_mode(&dir);
    let (project_id, digest) = startup(&mode);
    {
        let (app, webview) = app(&dir, mode.clone(), "runtime");
        invoke(&webview, "tagout_place", place(&project_id, &digest, PUMP)).unwrap();
        tauri::async_runtime::block_on(app.state::<ServerHost>().stop());
    }
    std::fs::remove_file(dir.0.join("server").join(scada_server::TAGOUT_DB)).unwrap();

    let (app, editor) = editor_again(&dir);
    let list = invoke(&editor, "tagout_list", json!({})).unwrap();
    assert_eq!(
        list["tagout"],
        json!({"state": "needs_reconcile", "cause": "missing"})
    );
    let blank = invoke(&editor, "server_tagout_reconcile", json!({"note": " "}));
    assert_eq!(blank.unwrap_err()["code"], json!("invalid_request"));
    assert_eq!(
        invoke(
            &editor,
            "server_tagout_reconcile",
            json!({"note": "現場と照合した"})
        ),
        Ok(Value::Null)
    );
    let list = invoke(&editor, "tagout_list", json!({})).unwrap();
    assert_eq!(list["tagout"], json!({"state": "ready"}));
    tauri::async_runtime::block_on(app.state::<ServerHost>().stop());
}

/// #490 owner: the profile's `tagout.db` and `tagout.revision` restored
/// together from one older backup agree; the restore entry of the server's
/// terminal keeps writes answered `tag_unknown` across restarts until the
/// reconciliation is recorded.
#[test]
fn the_restore_entry_keeps_a_restored_pair_unknown_until_reconciled() {
    let dir = TempDir::new();
    let mode = runtime_mode(&dir);
    let (project_id, digest) = startup(&mode);
    let server_dir = dir.0.join("server");
    let backup = TempDir::new();
    {
        let (app, webview) = app(&dir, mode.clone(), "runtime");
        invoke(&webview, "tagout_place", place(&project_id, &digest, PUMP)).unwrap();
        tauri::async_runtime::block_on(app.state::<ServerHost>().stop());
    }
    for file in [scada_server::TAGOUT_DB, scada_server::TAGOUT_REVISION_FILE] {
        std::fs::copy(server_dir.join(file), backup.0.join(file)).unwrap();
    }
    {
        // The restore entry on the server's terminal, before the restore.
        let (app, editor) = editor_again(&dir);
        let state = invoke(&editor, "server_tagout_restore", json!({})).unwrap();
        assert_eq!(
            state,
            json!({"state": "needs_reconcile", "cause": "restored"})
        );
        tauri::async_runtime::block_on(app.state::<ServerHost>().stop());
    }
    for file in [scada_server::TAGOUT_DB, scada_server::TAGOUT_REVISION_FILE] {
        std::fs::copy(backup.0.join(file), server_dir.join(file)).unwrap();
    }
    for _ in 0..2 {
        let (app, editor) = editor_again(&dir);
        let list = invoke(&editor, "tagout_list", json!({})).unwrap();
        assert_eq!(
            list["tagout"],
            json!({"state": "needs_reconcile", "cause": "restored"})
        );
        tauri::async_runtime::block_on(app.state::<ServerHost>().stop());
    }
    let (app, editor) = editor_again(&dir);
    assert_eq!(
        invoke(
            &editor,
            "server_tagout_reconcile",
            json!({"note": "現場と照合した"})
        ),
        Ok(Value::Null)
    );
    let list = invoke(&editor, "tagout_list", json!({})).unwrap();
    assert_eq!(list["tagout"], json!({"state": "ready"}));
    tauri::async_runtime::block_on(app.state::<ServerHost>().stop());
}

/// `personal_language_*` through the IPC (#607 L4b-2): login-free, no person
/// keeps a language, and a key of another login is told apart.
#[test]
fn the_runtime_keeps_no_personal_language_without_a_login() {
    let dir = TempDir::new();
    let mode = runtime_mode(&dir);
    startup(&mode);
    let (app, webview) = app(&dir, mode, "runtime");
    let none = scada_host::tagout_access::NO_OPERATOR_KEY;
    for (command, args) in [
        (
            "personal_language_get",
            json!({"operator": none, "generation": 0}),
        ),
        (
            "personal_language_set",
            json!({"operator": none, "generation": 0, "locale": "en"}),
        ),
    ] {
        let refused = invoke(&webview, command, args).unwrap_err();
        assert_eq!(refused["code"], json!("alarm_permission_denied"));
    }
    let other = json!({"operator": "local:1", "generation": 0, "locale": null});
    let refused = invoke(&webview, "personal_language_set", other).unwrap_err();
    assert_eq!(refused["code"], json!("alarm_session_expired"));
    tauri::async_runtime::block_on(app.state::<ServerHost>().stop());
}
