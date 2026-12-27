//! Who may change the server's settings (server-settings-permission design
//! §3, §7), through the IPC: login-free before operation (the other tests
//! change them so), an Admin only in operation, and the Admin who asked.
use crate::app_mode::AppMode;
use crate::auth::AuthState;
use crate::mode_tests::{app, invoke, TempDir};
use crate::native_tests::{MockHub, KEY};
use crate::operation::{self, OperationState};
use crate::server::ServerHost;
use crate::settings_admin::SettingsAdmin;
use crate::NativeHost;
use scada_host::auth::Role;
use scada_host::desktop_auth::DesktopAuth;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;
use tauri::async_runtime::block_on;
use tauri::Manager;

pub(crate) const PASSWORD: &str = "Passw0rd!Passw0rd";
const ID: &str = "0190a0b0-0000-7000-8000-000000000001";
const REFUSALS: &[&str] = &["unauthorized", "forbidden", "auth_changed"];

/// Moves `desktop` to operation with two Admins and one of each other role,
/// and leaves nobody logged in. The id of `chief`.
pub(crate) fn operate(desktop: &DesktopAuth) -> i64 {
    block_on(async {
        let mut chief = 0;
        for (name, role) in [
            ("chief", Role::Admin),
            ("second", Role::Admin),
            ("editor", Role::Editor),
            ("viewer", Role::Viewer),
        ] {
            let made = desktop
                .users_create(name, PASSWORD, name, role)
                .await
                .unwrap();
            if name == "chief" {
                chief = made.id;
            }
        }
        desktop
            .transition_to_operational("chief", PASSWORD)
            .await
            .unwrap();
        desktop.logout().await.unwrap();
        chief
    })
}

/// The setting files of the server's profile.
fn files(dir: &TempDir) -> BTreeMap<String, Vec<u8>> {
    std::fs::read_dir(dir.0.join("server"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "json"))
        .map(|path| {
            (
                path.file_name().unwrap().to_string_lossy().into_owned(),
                std::fs::read(&path).unwrap(),
            )
        })
        .collect()
}

fn lan(enabled: bool) -> Value {
    json!({"setting": {"enabled": enabled, "address": "127.0.0.1", "port": 0}})
}

fn refused_by_login(answer: &Result<Value, Value>) -> bool {
    matches!(answer, Err(Value::String(reason)) if REFUSALS.contains(&reason.as_str()))
}

#[test]
fn changing_the_server_settings_needs_an_admin_in_operation() {
    let dir = TempDir::new();
    let (app, webview) = app(&dir, AppMode::Editor, "editor");
    let server = app.state::<ServerHost>();
    let auth = app.state::<AuthState>();
    let desktop = auth.get().unwrap();
    let service = invoke(&webview, "server_status", json!({})).unwrap()["server"]["serviceId"]
        .as_str()
        .unwrap()
        .to_owned();
    // The LAN runs, so its certificate and the browser CA are there to keep.
    invoke(&webview, "server_lan_set", lan(true)).unwrap();
    operate(desktop);

    let commands = [
        ("server_lan_set", lan(false)),
        ("server_lan_certificate_regenerate", json!({})),
        ("server_browser_ca_regenerate", json!({})),
        (
            "server_browser_mode",
            json!({"serviceId": service, "setting": "fullOperationWithoutLogin"}),
        ),
        ("server_pairing_approve", json!({"pairingId": ID})),
        ("server_terminal_revoke", json!({"id": ID})),
        (
            "server_alarm_server_save",
            json!({"url": "http://127.0.0.1:9", "readKey": "a-read-key"}),
        ),
        ("server_alarm_server_reapply", json!({})),
        ("server_alarm_source_set", json!({"source": "alarmServer"})),
        ("server_alarm_source_revert", json!({})),
        ("server_alarm_server_remove", json!({})),
        (
            "server_automations_apply",
            json!({"fileId": 1, "projectDigest": "d", "revision": 0, "hubId": "h"}),
        ),
        (
            "server_automation_batch_try",
            json!({"fileId": 1, "projectDigest": "d", "automationId": ID}),
        ),
        ("server_automation_stop", json!({"automationId": ID})),
        (
            "server_automation_resume",
            json!({"automationId": ID, "confirmed": {"revision": 0, "stops": []}}),
        ),
        (
            "server_automation_cleanup_retry",
            json!({"requestTag": "REQ", "runId": ID}),
        ),
        (
            "server_automation_batch_resend",
            json!({"runId": ID, "confirmed": {"changes": 0, "contractVersion": "v"}}),
        ),
        (
            "server_automation_batch_drop",
            json!({"runId": ID, "changes": 0}),
        ),
        (
            "server_automation_batch_hold",
            json!({"runId": ID, "changes": 0}),
        ),
        (
            "server_automation_batches_move",
            json!({"same": {
                "hubId": "h", "revision": 0, "command": "c", "from": "a", "to": "b"
            }}),
        ),
        (
            "server_automation_batch_sending_resume",
            json!({"stopId": ID}),
        ),
        ("server_tagout_restore", json!({})),
        ("server_tagout_reconcile", json!({"note": "照合した"})),
    ];
    let before = files(&dir);
    let seen = || {
        (
            invoke(&webview, "server_status", json!({})).unwrap()["lan"].clone(),
            invoke(&webview, "server_alarm_setting_get", json!({})).unwrap(),
            invoke(&webview, "tagout_list", json!({})).unwrap()["tagout"].clone(),
        )
    };
    let shown = seen();
    for (who, reason) in [
        ("nobody", "unauthorized"),
        ("viewer", "forbidden"),
        ("editor", "forbidden"),
    ] {
        if who != "nobody" {
            assert!(block_on(desktop.login(who, PASSWORD)).unwrap().success);
        }
        for (command, args) in &commands {
            assert_eq!(
                invoke(&webview, command, args.clone()),
                Err(json!(reason)),
                "{who}: {command}"
            );
        }
        assert_eq!(files(&dir), before, "{who}");
        assert_eq!(seen(), shown, "{who}");
    }

    // What changes no setting stays open: reading it, refusing a pairing.
    block_on(desktop.logout()).unwrap();
    assert_eq!(
        invoke(
            &webview,
            "server_browser_mode",
            json!({"serviceId": service})
        ),
        Ok(json!("loginRequired"))
    );
    let refuse = invoke(&webview, "server_pairing_refuse", json!({"pairingId": ID}));
    assert_eq!(refuse.unwrap_err()["code"], json!("pairing_unknown"));

    // The Admin gets the server's own answer to each.
    assert!(block_on(desktop.login("chief", PASSWORD)).unwrap().success);
    for (command, args) in &commands {
        let answer = invoke(&webview, command, args.clone());
        assert!(!refused_by_login(&answer), "{command}: {answer:?}");
    }
    assert_ne!(files(&dir), before);
    // The reconciliation names the Admin.
    let history = invoke(&webview, "tagout_history", json!({"limit": 1})).unwrap();
    assert_eq!(history[0]["kind"], json!("reconciled"));
    assert_eq!(history[0]["user"], json!("chief"));
    // By the account's row, not the name alone (tagout-operator-identity §5).
    assert_eq!(history[0]["userSource"], json!("local"));
    assert!(history[0]["userId"].is_string());
    block_on(server.stop());
}

#[test]
fn without_the_auth_no_server_setting_changes() {
    let auth = AuthState::unavailable("test");
    let refused = block_on(SettingsAdmin::server(&auth))
        .map(|_| ())
        .unwrap_err();
    assert_eq!(
        serde_json::to_value(refused).unwrap(),
        json!("auth_unavailable")
    );
}

/// The Admin is asked again after the waits for the other locks, and only
/// the one who asked goes on.
#[test]
fn a_server_change_waiting_while_the_admin_loses_the_right_changes_nothing() {
    for (meanwhile, expected) in [
        ("logout", Some("unauthorized")),
        ("demotion", None),
        ("handover", Some("auth_changed")),
        ("nothing", None),
    ] {
        let dir = TempDir::new();
        let (app, webview) = app(&dir, AppMode::Editor, "editor");
        let server = app.state::<ServerHost>();
        let native = app.state::<NativeHost>();
        let auth = app.state::<AuthState>();
        let desktop = auth.get().unwrap();
        let chief = operate(desktop);
        assert!(block_on(desktop.login("chief", PASSWORD)).unwrap().success);
        let before = files(&dir);

        let held_alarm = block_on(native.alarm_operation.lock());
        let held_host = block_on(server.hold_for_test());
        let answers = std::thread::scope(|scope| {
            let waiting = [
                ("server_lan_set", lan(true)),
                (
                    "server_alarm_server_save",
                    json!({"url": "http://127.0.0.1:9", "readKey": "a-read-key"}),
                ),
            ]
            .map(|(command, args)| {
                let webview = &webview;
                scope.spawn(move || invoke(webview, command, args))
            });
            std::thread::sleep(Duration::from_millis(500));
            block_on(async {
                match meanwhile {
                    "logout" => {
                        desktop.logout().await.unwrap();
                    }
                    "handover" => {
                        desktop.logout().await.unwrap();
                        assert!(desktop.login("second", PASSWORD).await.unwrap().success);
                    }
                    "demotion" => {
                        desktop
                            .users_update(chief, "chief", Role::Viewer, None)
                            .await
                            .unwrap();
                    }
                    _ => {}
                }
            });
            drop(held_host);
            drop(held_alarm);
            waiting.map(|thread| thread.join().unwrap())
        });
        for answer in &answers {
            assert_eq!(
                refused_by_login(answer),
                meanwhile != "nothing",
                "{meanwhile}: {answer:?}"
            );
            if let Some(reason) = expected {
                assert_eq!(answer, &Err(json!(reason)), "{meanwhile}");
            }
        }
        if meanwhile == "nothing" {
            assert_ne!(files(&dir), before);
        } else {
            assert_eq!(files(&dir), before, "{meanwhile}");
        }
        block_on(server.stop());
    }
}

/// The lock order of `settings_admin`: applying the Hub waits for the
/// server's host before the transition lock, so it never holds the one that
/// a change of the LAN, holding the host, waits for.
#[test]
fn applying_the_hub_waits_for_the_host_without_the_transition_lock() {
    let dir = TempDir::new();
    let (app, _webview) = app(&dir, AppMode::Editor, "editor");
    let server = app.state::<ServerHost>();
    let native = app.state::<NativeHost>();
    let operations = app.state::<OperationState>();
    let auth = app.state::<AuthState>();
    let desktop = auth.get().unwrap();
    block_on(async {
        // With a saved record whose stamp matches, the application goes on
        // to the host.
        let hub = MockHub::start().await;
        native
            .bootstrap
            .adopt_manual_key(&hub.url, KEY.to_owned())
            .await
            .unwrap();
        let stamp =
            scada_host::AppliedHubRead::capture(&native.bootstrap, native.read_keys.as_ref())
                .unwrap()
                .stamp(crate::hub_apply::stamp_secret());
        let admin = SettingsAdmin::hub(&auth).await.unwrap();
        let held = server.hold_for_test().await;
        let applying =
            operation::apply_hub_record_checked(&admin, &operations, &server, &native, &stamp);
        tokio::pin!(applying);
        assert!(
            tokio::time::timeout(Duration::from_millis(300), &mut applying)
                .await
                .is_err(),
            "it waits for the host"
        );
        tokio::time::timeout(Duration::from_secs(5), desktop.phase())
            .await
            .expect("the transition lock is free")
            .unwrap();
        drop(held);
        assert!(applying.await.unwrap());
    });
    block_on(server.stop());
}
