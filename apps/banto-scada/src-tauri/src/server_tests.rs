//! host 1 of the scada-server through the IPC (S9b-2, scada-server core
//! design §7): a local terminal embeds the core in both modes, a shared
//! terminal embeds nothing and is not connected, and a saved setting takes
//! effect only at the next start.
use crate::app_mode::AppMode;
use crate::mode_tests::{app, invoke, runtime_mode, TempDir};
use crate::server::ServerHost;
use serde_json::{json, Value};
use tauri::Manager;

const SERVICE_ID: &str = "0190a0b0-0000-7000-8000-000000000001";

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
    assert_eq!(status["reason"], json!("not_connected"));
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
