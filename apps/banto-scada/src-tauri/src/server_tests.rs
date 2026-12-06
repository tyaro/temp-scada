//! host 1 of the scada-server through the IPC (S9b-2, scada-server core
//! design §7): a local terminal embeds the core in both modes, a shared
//! terminal embeds nothing and is not connected, and a saved setting takes
//! effect only at the next start.
use crate::app_mode::AppMode;
use crate::mode_tests::{app, invoke, runtime_mode, TempDir};
use crate::server::ServerHost;
use serde_json::{json, Value};
use std::sync::mpsc;
use std::time::Duration;
use tauri::{Listener, Manager};

const SERVICE_ID: &str = "0190a0b0-0000-7000-8000-000000000001";

/// Counts [`crate::server::STATUS_CHANGED_EVENT`] emitted by `app`.
fn status_events(app: &tauri::App<tauri::test::MockRuntime>) -> mpsc::Receiver<()> {
    let (sender, receiver) = mpsc::channel();
    app.listen_any(crate::server::STATUS_CHANGED_EVENT, move |_| {
        let _ = sender.send(());
    });
    crate::server::start_events(app.handle().clone());
    receiver
}

/// Waits for at least one event and drops the ones already queued.
fn expect_event(events: &mpsc::Receiver<()>, what: &str) {
    events
        .recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|_| panic!("no status event for {what}"));
    while events.try_recv().is_ok() {}
}

fn status(webview: &tauri::WebviewWindow<tauri::test::MockRuntime>) -> Value {
    invoke(webview, "server_status", json!({})).unwrap()
}

#[test]
fn a_local_terminal_embeds_the_core_in_both_modes() {
    for (mode, label) in [
        (AppMode::Editor, "editor"),
        (runtime_mode(&TempDir::new()), "runtime"),
    ] {
        let dir = TempDir::new();
        let (app, webview) = app(&dir, mode, label);
        let status = status(&webview);
        assert_eq!(status["mode"], json!("local"), "{label}");
        assert_eq!(status["state"], json!("embedded"), "{label}");
        assert_eq!(status["server"]["phase"], json!("commissioning"));
        assert!(dir.0.join("server").join("service.json").is_file());

        // At exit the core stops and the profile is released.
        tauri::async_runtime::block_on(app.state::<ServerHost>().stop());
        let stopped = invoke(&webview, "server_status", json!({})).unwrap();
        assert_eq!(stopped["state"], json!("failed"));
        assert_eq!(stopped["reason"], json!("server_stopped"));
    }
}

#[test]
fn a_shared_setting_is_saved_for_the_next_start_and_never_embeds() {
    let dir = TempDir::new();
    let shared =
        json!({"mode": "shared", "url": "https://scada-a.local:8740", "serviceId": SERVICE_ID});
    {
        let (app, webview) = app(&dir, AppMode::Editor, "editor");
        assert_eq!(
            invoke(&webview, "server_connection_get", json!({})),
            Ok(json!({"setting": {"mode": "local"}}))
        );
        assert_eq!(
            invoke(
                &webview,
                "server_connection_set",
                json!({"setting": shared})
            ),
            Ok(Value::Null)
        );
        assert_eq!(
            invoke(&webview, "server_connection_get", json!({})),
            Ok(json!({"setting": shared}))
        );
        // The running terminal does not switch.
        assert_eq!(status(&webview)["state"], json!("embedded"));
        tauri::async_runtime::block_on(app.state::<ServerHost>().stop());
    }

    // The next start: nothing embedded, shown as not connected.
    std::fs::remove_dir_all(dir.0.join("server")).unwrap();
    let (_app, webview) = app(&dir, runtime_mode(&dir), "runtime");
    let status = status(&webview);
    assert_eq!(status["mode"], json!("shared"));
    assert_eq!(status["state"], json!("disconnected"));
    // An https URL waits for the TLS route (S9b-4).
    assert_eq!(status["reason"], json!("invalid_setting"));
    assert_eq!(status["target"]["serviceId"], json!(SERVICE_ID));
    assert!(status.get("server").is_none());
    assert!(!dir.0.join("server").exists());
}

#[test]
fn a_shared_terminal_that_lost_its_setting_embeds_nothing_until_it_is_stored_again() {
    let dir = TempDir::new();
    let shared =
        json!({"mode": "shared", "url": "https://scada-a.local:8740", "serviceId": SERVICE_ID});
    {
        // A first start stores the default (local) and embeds.
        let (app, webview) = app(&dir, AppMode::Editor, "editor");
        assert_eq!(status(&webview)["state"], json!("embedded"));
        assert!(dir.0.join(scada_server::CONFIGURED_MARKER).is_file());
        assert_eq!(
            invoke(
                &webview,
                "server_connection_set",
                json!({"setting": shared})
            ),
            Ok(Value::Null)
        );
        tauri::async_runtime::block_on(app.state::<ServerHost>().stop());
    }
    {
        // Restarted as shared.
        let (_app, webview) = app(&dir, runtime_mode(&dir), "runtime");
        assert_eq!(status(&webview)["mode"], json!("shared"));
    }

    // The setting is lost (e.g. not restored): the terminal stays held,
    // in both modes, and does not reuse the old local profile.
    std::fs::remove_file(dir.0.join(scada_server::CONNECTION_FILE)).unwrap();
    for (mode, label) in [(runtime_mode(&dir), "runtime"), (AppMode::Editor, "editor")] {
        let (_app, webview) = app(&dir, mode, label);
        let status = status(&webview);
        assert_eq!(status["state"], json!("disconnected"), "{label}");
        assert_eq!(status["reason"], json!("setting_missing"), "{label}");
        assert!(status.get("server").is_none(), "{label}");
    }

    // Stored again explicitly in Editor: the next start follows it.
    {
        let (_app, webview) = app(&dir, AppMode::Editor, "editor");
        let view = invoke(&webview, "server_connection_get", json!({})).unwrap();
        assert_eq!(view["error"]["code"], json!("setting_missing"));
        assert_eq!(
            invoke(
                &webview,
                "server_connection_set",
                json!({"setting": {"mode": "local"}})
            ),
            Ok(Value::Null)
        );
    }
    let (_app, webview) = app(&dir, AppMode::Editor, "editor");
    assert_eq!(status(&webview)["state"], json!("embedded"));
}

#[test]
fn an_invalid_setting_is_refused_and_a_corrupt_one_embeds_nothing() {
    let dir = TempDir::new();
    {
        let (app, webview) = app(&dir, AppMode::Editor, "editor");
        for url in ["scada-a", "https://:8740"] {
            let refused = invoke(
                &webview,
                "server_connection_set",
                json!({"setting": {"mode": "shared", "url": url, "serviceId": SERVICE_ID}}),
            )
            .unwrap_err();
            assert_eq!(refused["code"], json!("invalid_setting"), "{url}");
        }
        tauri::async_runtime::block_on(app.state::<ServerHost>().stop());
    }

    std::fs::write(dir.0.join(scada_server::CONNECTION_FILE), "{").unwrap();
    let (_app, webview) = app(&dir, AppMode::Editor, "editor");
    let status = status(&webview);
    assert!(status.get("mode").is_none() || status["mode"].is_null());
    assert_eq!(status["state"], json!("disconnected"));
    assert_eq!(status["reason"], json!("setting_unreadable"));
    let view = invoke(&webview, "server_connection_get", json!({})).unwrap();
    assert_eq!(view["error"]["code"], json!("setting_corrupt"));
}

/// S9b-3b: a shared terminal registers with a code issued on the server's
/// terminal, through the IPC of both, and the server lists and revokes it.
#[test]
fn a_shared_terminal_registers_with_a_code_from_the_server_terminal() {
    let a_dir = TempDir::new();
    let (a_app, a) = app(&a_dir, AppMode::Editor, "editor");
    let a_events = status_events(&a_app);
    let a_status = status(&a);
    let url = a_status["server"]["listen"][0].as_str().unwrap().to_owned();
    assert!(url.starts_with("http://127.0.0.1:"), "{url}");
    let service_id = a_status["server"]["serviceId"].clone();
    assert_eq!(invoke(&a, "server_terminals", json!({})), Ok(json!([])));

    let b_dir = TempDir::new();
    scada_server::save_connection_setting(
        &b_dir.0,
        &scada_server::ConnectionSetting::Shared {
            url: url.clone(),
            service_id: service_id.as_str().unwrap().parse().unwrap(),
        },
    )
    .unwrap();
    let (b_app, b) = app(&b_dir, AppMode::Editor, "editor");
    let b_events = status_events(&b_app);
    let before = status(&b);
    assert_eq!(before["mode"], json!("shared"), "{before}");
    assert_eq!(before["reason"], json!("not_registered"), "{before}");
    let refused = invoke(&b, "server_enrollment_code_issue", json!({})).unwrap_err();
    assert_eq!(refused["code"], json!("not_embedded"));

    let issued = invoke(&a, "server_enrollment_code_issue", json!({})).unwrap();
    assert_eq!(issued["expiresInSecs"], json!(600));
    let wrong = invoke(
        &b,
        "server_register",
        json!({"code": "AAAA-AAAA-AAAA", "name": "B"}),
    )
    .unwrap_err();
    assert_eq!(wrong["code"], json!("enrollment_refused"));
    let registered = invoke(
        &b,
        "server_register",
        json!({"code": issued["code"], "name": "B 端末"}),
    )
    .unwrap();
    let id = registered["terminalId"].clone();
    // Both windows hear of it without polling (#486 owner): the shared
    // terminal's link connects, the server's list gains the terminal and its
    // subscription.
    expect_event(&b_events, "the shared link");
    expect_event(&a_events, "the registration");
    wait_until(|| status(&b)["state"] == json!("connected"), "connected");

    let listed = invoke(&a, "server_terminals", json!({})).unwrap();
    assert_eq!(listed[0]["id"], id);
    assert_eq!(listed[0]["name"], json!("B 端末"));
    assert_eq!(
        invoke(&a, "server_terminal_revoke", json!({"id": id})),
        Ok(Value::Null)
    );
    let listed = invoke(&a, "server_terminals", json!({})).unwrap();
    assert!(listed[0]["revokedAtMs"].is_u64());
    // The revocation reaches the shared terminal's header by an event too.
    expect_event(&b_events, "the revocation");
    wait_until(
        || status(&b)["reason"] == json!("unknown_terminal"),
        "revoked",
    );

    tauri::async_runtime::block_on(b_app.state::<ServerHost>().stop());
    tauri::async_runtime::block_on(a_app.state::<ServerHost>().stop());
}

fn wait_until(mut done: impl FnMut() -> bool, what: &str) {
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(
            std::time::Instant::now() < until,
            "timed out waiting: {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}
