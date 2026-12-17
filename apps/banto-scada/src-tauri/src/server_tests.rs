//! host 1 of the scada-server through the IPC (S9b-2, scada-server core
//! design §7): a local terminal embeds the core in both modes, a shared
//! terminal embeds nothing and is not connected, and a saved setting takes
//! effect only at the next start.
use crate::app_mode::AppMode;
use crate::mode_tests::{app, app_with_auth_in, app_with_keys, invoke, runtime_mode, TempDir};
use crate::server::ServerHost;
use serde_json::{json, Value};
use std::sync::mpsc;
use std::time::Duration;
use tauri::{Listener, Manager};

const SERVICE_ID: &str = "0190a0b0-0000-7000-8000-000000000001";
const FINGERPRINT: &str = "AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB";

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
        // Loopback only: nobody else is served, no LAN question (S9b-4b3).
        assert!(!app.state::<ServerHost>().lan_serving(), "{label}");
        assert_eq!(status["server"]["phase"], json!("commissioning"));
        assert!(dir.0.join("server").join("service.json").is_file());
        // No write key: the server cannot relay writes (S9b-5c). An
        // Editor's server says the same as Runtime's (PR-E1): it relays
        // writes once a key and a record are applied.
        assert_eq!(status["server"]["writer"], json!("no_writer"), "{label}");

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
    let shared = json!({"mode": "shared", "url": "https://192.168.1.10:8740", "serviceId": SERVICE_ID, "certificateFingerprint": FINGERPRINT});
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
    // The pinned https URL is usable; this terminal is not registered yet.
    assert_eq!(status["reason"], json!("not_registered"));
    assert_eq!(status["target"]["serviceId"], json!(SERVICE_ID));
    assert!(status.get("server").is_none());
    assert!(!dir.0.join("server").exists());
}

#[test]
fn a_shared_terminal_that_lost_its_setting_embeds_nothing_until_it_is_stored_again() {
    let dir = TempDir::new();
    let shared = json!({"mode": "shared", "url": "https://192.168.1.10:8740", "serviceId": SERVICE_ID, "certificateFingerprint": FINGERPRINT});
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

    // Stored again explicitly in Editor: the next start follows it. Saving
    // asks the auth, whose files the first app still holds in this process.
    {
        let auth_dir = TempDir::new();
        let (_app, webview) = app_with_auth_in(
            &dir,
            &auth_dir.0,
            AppMode::Editor,
            "editor",
            std::sync::Arc::new(scada_server::MemoryKeyStore::default()),
        );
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
        // The last two pass the form but the next start would refuse them
        // (a name, plain http to another computer): refused before they are
        // stored, so the setting in use stays (#497 owner).
        for (url, pin) in [
            ("scada-a", None),
            ("https://:8740", None),
            ("https://scada-a.local:8740", Some(FINGERPRINT)),
            ("http://192.168.1.10:8731", None),
        ] {
            let mut setting = json!({"mode": "shared", "url": url, "serviceId": SERVICE_ID});
            if let Some(pin) = pin {
                setting["certificateFingerprint"] = json!(pin);
            }
            let refused = invoke(
                &webview,
                "server_connection_set",
                json!({ "setting": setting }),
            )
            .unwrap_err();
            assert_eq!(refused["code"], json!("invalid_setting"), "{url}");
            assert_eq!(
                invoke(&webview, "server_connection_get", json!({})),
                Ok(json!({"setting": {"mode": "local"}})),
                "{url}"
            );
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

/// S9b-3b: a shared terminal registered with the server's terminal (by a
/// pairing since 段階 3; the pairing through the IPC of both is
/// [`a_terminal_pairs_with_the_server_and_connects_at_the_next_start`])
/// connects at its start, and the server lists and revokes it.
#[test]
fn a_registered_shared_terminal_is_listed_and_revoked_by_the_server_terminal() {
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
            certificate_fingerprint: None,
            terminal_id: None,
        },
    )
    .unwrap();
    let keys: scada_server::SharedKeys =
        std::sync::Arc::new(scada_server::MemoryKeyStore::default());
    let (b_app, b) = app_with_keys(&b_dir, AppMode::Editor, "editor", keys.clone());
    let before = status(&b);
    assert_eq!(before["mode"], json!("shared"), "{before}");
    assert_eq!(before["reason"], json!("not_registered"), "{before}");
    // The pairings to approve are the server's terminal's.
    let refused = invoke(&b, "server_pairings", json!({})).unwrap_err();
    assert_eq!(refused["code"], json!("not_embedded"));
    // The relay record is the server's (S9b-5c): read on its terminal only.
    let refused = invoke(&b, "server_relay_records", json!({"limit": 10})).unwrap_err();
    assert_eq!(refused["code"], json!("not_embedded"));
    assert_eq!(
        invoke(&a, "server_relay_records", json!({"limit": 10})),
        Ok(json!([]))
    );
    let client = tauri::async_runtime::block_on(a_app.state::<ServerHost>().client()).unwrap();
    let written = tauri::async_runtime::block_on(client.write(&scada_server::WriteRequest {
        project_id: "project-1".into(),
        project_digest: "sha256:0".into(),
        equipment_id: "e1".into(),
        target: "T1".into(),
        value: scada_server::WriteValue::Num(1.5),
        correlation_id: "w-1".into(),
        user: "山田".into(),
        instance_id: scada_server::InstanceId::generate(),
        hub_id: "hub-a".into(),
        hub_generation: 1,
    }));
    assert!(written.is_err(), "no write key: the server has no writer");
    let rows = invoke(&a, "server_relay_records", json!({"limit": 10})).unwrap();
    assert_eq!(rows[0]["outcome"], json!("refused"), "{rows}");
    assert_eq!(rows[0]["correlationId"], json!("w-1"));

    tauri::async_runtime::block_on(b_app.state::<ServerHost>().stop());

    // Registered by a pairing, approved on the server's terminal; the
    // shared terminal connects with the key at its next start.
    let (_, registration) = a_app.state::<ServerHost>().pair_for_tests("B 端末");
    keys.set(
        &service_id
            .as_str()
            .unwrap()
            .parse::<scada_server::ServiceId>()
            .unwrap()
            .into(),
        &registration,
    )
    .unwrap();
    let id = json!(registration.terminal_id);
    // The server's window hears of it without polling (#486 owner).
    expect_event(&a_events, "the registration");
    let (b_app, b) = app_with_keys(&b_dir, AppMode::Editor, "editor", keys);
    let b_events = status_events(&b_app);
    wait_until(|| status(&b)["state"] == json!("connected"), "connected");

    let listed = invoke(&a, "server_terminals", json!({})).unwrap();
    assert_eq!(listed[0]["id"], id);
    assert_eq!(listed[0]["name"], json!("B 端末"));
    assert_eq!(
        invoke(&a, "server_terminal_revoke", json!({"id": id})),
        // The terminal log keeps the revocation's committed row (#527).
        Ok(json!({"logged": true, "settlesAtStart": false}))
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

/// S9b-4b1: the server's terminal changes its LAN listener and makes a new
/// certificate through the IPC; both take effect at once and tell both
/// windows. A shared terminal has none to change.
#[test]
fn the_server_terminal_changes_its_lan_listener_at_once() {
    let dir = TempDir::new();
    let (a_app, webview) = app(&dir, AppMode::Editor, "editor");
    let id = status(&webview)["server"]["serviceId"].clone();
    let read = || invoke(&webview, "server_browser_mode", json!({"serviceId": id}));
    assert_eq!(read(), Ok(json!("loginRequired")));
    for value in ["fullOperationWithoutLogin", "loginRequired"] {
        assert_eq!(
            invoke(
                &webview,
                "server_browser_mode",
                json!({"serviceId":id,"setting":value})
            ),
            Ok(json!(value))
        );
        assert_eq!(read(), Ok(json!(value)));
    }
    let events = status_events(&a_app);
    assert_eq!(
        status(&webview)["lan"],
        json!({"enabled": false, "address": "0.0.0.0", "port": 8740})
    );

    let on = json!({"setting": {"enabled": true, "address": "127.0.0.1", "port": 0}});
    let applied = invoke(&webview, "server_lan_set", on.clone()).unwrap();
    let url = applied["url"].as_str().unwrap().to_owned();
    assert!(url.starts_with("https://127.0.0.1:"), "{applied}");
    let first = applied["certificateFingerprint"].clone();
    assert_eq!(first.as_str().unwrap().len(), 95, "{first}");
    assert!(applied.get("listenError").is_none(), "{applied}");
    expect_event(&events, "enabling the LAN");
    // Serving on the LAN: closing the window asks first (S9b-4b3).
    assert!(a_app.state::<ServerHost>().lan_serving());
    let lan = status(&webview)["lan"].clone();
    assert_eq!(lan["enabled"], json!(true));
    assert_eq!(lan["url"], json!(url));
    assert_eq!(lan["certificateFingerprint"], first);

    let second = invoke(&webview, "server_lan_certificate_regenerate", json!({})).unwrap();
    assert_ne!(second, first);
    expect_event(&events, "the new certificate");
    assert_eq!(status(&webview)["lan"]["certificateFingerprint"], second);
    assert!(a_app.state::<ServerHost>().lan_serving());

    // The browser's entry: its URL by name, and the CA certificate (only) to
    // install. A new CA leaves the terminals' certificate alone.
    let browser = || status(&webview)["lan"]["browser"].clone();
    let shown = browser();
    let port = url.rsplit_once(':').unwrap().1;
    let page = shown["url"].as_str().unwrap();
    assert!(page.starts_with("https://scada-"), "{shown}");
    assert!(page.ends_with(&format!(".local:{port}/browser")), "{shown}");
    let file = dir.0.join("exported-ca.cer");
    let meanwhile = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stuck = std::sync::Arc::new(std::sync::Mutex::new(()));
    let writing = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    a_app.manage(crate::server::FixtureCertificate {
        file: file.clone(),
        regenerate_meanwhile: meanwhile.clone(),
        stuck: stuck.clone(),
        writing: writing.clone(),
    });
    let export = || invoke(&webview, "server_browser_ca_export", json!({})).unwrap();
    let saved = export();
    assert_eq!(saved["status"], json!("saved"));
    assert_eq!(saved["fileName"], json!("exported-ca.cer"));
    assert_eq!(saved["caFingerprint"], shown["caFingerprint"]);
    let on_disk = || scada_server::CertificateFingerprint::of(&std::fs::read(&file).unwrap());
    assert_eq!(json!(on_disk()), shown["caFingerprint"]);

    let third = invoke(&webview, "server_browser_ca_regenerate", json!({})).unwrap();
    assert_ne!(third, shown["caFingerprint"]);
    expect_event(&events, "the new browser CA");
    assert_eq!(browser()["caFingerprint"], third);
    assert_eq!(browser()["url"], shown["url"]);
    assert_eq!(status(&webview)["lan"]["certificateFingerprint"], second);
    export();
    assert_eq!(json!(on_disk()), third);

    // A CA made while the dialog was open: nothing is written as if current.
    meanwhile.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(export(), json!({"status": "changed"}));
    assert_eq!(json!(on_disk()), third);
    meanwhile.store(false, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(export()["caFingerprint"], browser()["caFingerprint"]);
    // A place that does not answer holds up a new CA only, not the server.
    let relaxed = std::sync::atomic::Ordering::Relaxed;
    let current = browser()["caFingerprint"].clone();
    writing.store(false, relaxed);
    let held = stuck.lock().unwrap();
    std::thread::scope(|scope| {
        let exporting = scope.spawn(export);
        wait_until(|| writing.load(relaxed), "the export writes");
        let regenerating =
            scope.spawn(|| invoke(&webview, "server_browser_ca_regenerate", json!({})).unwrap());
        for enabled in [false, true] {
            let setting = json!({"enabled": enabled, "address": "127.0.0.1", "port": 0});
            invoke(&webview, "server_lan_set", json!({"setting": setting})).unwrap();
        }
        assert!(!exporting.is_finished() && !regenerating.is_finished());
        assert_eq!(browser()["caFingerprint"], current);
        drop(held);
        assert_eq!(exporting.join().unwrap()["caFingerprint"], current);
        let new = regenerating.join().unwrap();
        assert_ne!(new, current);
        assert_eq!(browser()["caFingerprint"], new);
    });
    assert_eq!(json!(on_disk()), current);
    while events.try_recv().is_ok() {}
    // The chosen place's failure is told apart from the server's store.
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    assert_eq!(export()["status"], json!("write_failed"));

    let off = json!({"setting": {"enabled": false, "address": "127.0.0.1", "port": 0}});
    assert_eq!(invoke(&webview, "server_lan_set", off), Ok(json!({})));
    expect_event(&events, "disabling the LAN");
    assert!(!a_app.state::<ServerHost>().lan_serving());
    // The browser CA is still shown: it stays trusted where it was installed.
    let lan = status(&webview)["lan"].clone();
    let ca = lan["browser"].clone();
    assert!(ca["caFingerprint"].is_string(), "{lan}");
    assert!(ca.get("url").is_none(), "{lan}");
    assert_eq!(
        lan,
        json!({"enabled": false, "address": "127.0.0.1", "port": 0, "browser": ca})
    );
    tauri::async_runtime::block_on(a_app.state::<ServerHost>().stop());

    // A shared terminal runs no server: nothing to change.
    let shared_dir = TempDir::new();
    scada_server::save_connection_setting(
        &shared_dir.0,
        &scada_server::ConnectionSetting::Shared {
            url: "http://127.0.0.1:1".into(),
            service_id: SERVICE_ID.parse().unwrap(),
            certificate_fingerprint: None,
            terminal_id: None,
        },
    )
    .unwrap();
    let (_app, shared) = app(&shared_dir, AppMode::Editor, "editor");
    for (command, args) in [
        (
            "server_browser_mode",
            json!({"serviceId":SERVICE_ID,"setting":"fullOperationWithoutLogin"}),
        ),
        ("server_lan_set", on.clone()),
        ("server_lan_certificate_regenerate", json!({})),
        ("server_browser_ca_export", json!({})),
        ("server_browser_ca_regenerate", json!({})),
    ] {
        let refused = invoke(&shared, command, args).unwrap_err();
        assert_eq!(refused["code"], json!("not_embedded"), "{command}");
    }
    assert!(status(&shared).get("lan").is_none());

    // Runtime refuses both before touching the server.
    let runtime_dir = TempDir::new();
    let (_app, runtime) = app(&runtime_dir, runtime_mode(&runtime_dir), "runtime");
    for (command, args) in [
        (
            "server_browser_mode",
            json!({"serviceId":SERVICE_ID,"setting":"fullOperationWithoutLogin"}),
        ),
        ("server_lan_set", on),
        ("server_lan_certificate_regenerate", json!({})),
        ("server_browser_ca_export", json!({})),
        ("server_browser_ca_regenerate", json!({})),
    ] {
        let refused = invoke(&runtime, command, args).unwrap_err();
        assert_eq!(refused, json!("editorOnly"), "{command}");
    }
    assert_eq!(status(&runtime)["lan"]["enabled"], json!(false));
}

/// PR-R3: the server's Hub reader follows the saved Hub record of its
/// terminal (§7.1 の 1・6): none without a record, the Hub's link once a
/// record is given, none again once the record is gone.
#[test]
fn the_server_reader_follows_the_saved_hub_record() {
    use crate::native_tests::{MockHub, HUB_ID, KEY};
    let hub = tauri::async_runtime::block_on(MockHub::start());
    let dir = TempDir::new();
    let (app, webview) = app(&dir, AppMode::Editor, "editor");
    let host = app.state::<crate::NativeHost>();
    let server = app.state::<ServerHost>();
    let link = || status(&webview)["server"]["hub"].clone();
    tauri::async_runtime::block_on(crate::operation::give_server_reader(&server, &host));
    wait_until(|| link()["state"] == json!("no_reader"), "no reader");

    tauri::async_runtime::block_on(async {
        host.bootstrap
            .adopt_manual_key(&hub.url, KEY.to_owned())
            .await
            .unwrap();
        crate::operation::give_server_reader(&server, &host).await;
    });
    wait_until(|| link()["state"] == json!("connected"), "connected");
    assert_eq!(link()["hubId"], json!(HUB_ID));
    let generation = link()["generation"].as_u64().unwrap();

    // Disconnecting the Hub in the window leaves the server reading.
    assert_eq!(
        invoke(&webview, "hub_disconnect", json!({})),
        Ok(Value::Null)
    );
    assert_eq!(link()["state"], json!("connected"));

    host.bootstrap.disconnect().unwrap();
    tauri::async_runtime::block_on(crate::operation::give_server_reader(&server, &host));
    wait_until(
        || link()["state"] == json!("no_reader"),
        "the record is gone",
    );
    assert!(link()["generation"].as_u64().unwrap() > generation);
    tauri::async_runtime::block_on(server.stop());
}

/// 段階 3 A2: a local terminal pairs with the server's terminal through the
/// IPC. Nothing is stored before the user's confirmation; the setting and
/// the key are stored after it, and the next start connects with them.
#[test]
fn a_terminal_pairs_with_the_server_and_connects_at_the_next_start() {
    let a_dir = TempDir::new();
    let (a_app, a) = app(&a_dir, AppMode::Editor, "editor");
    let a_status = status(&a);
    let url = a_status["server"]["listen"][0].as_str().unwrap().to_owned();
    let service_id = a_status["server"]["serviceId"].as_str().unwrap().to_owned();

    let b_dir = TempDir::new();
    let keys: scada_server::SharedKeys =
        std::sync::Arc::new(scada_server::MemoryKeyStore::default());
    {
        let (b_app, b) = app_with_keys(&b_dir, AppMode::Editor, "editor", keys.clone());
        let setting_before = std::fs::read(b_dir.0.join(scada_server::CONNECTION_FILE)).unwrap();
        let started = invoke(
            &b,
            "server_pairing_start",
            json!({"url": url, "name": "B 端末"}),
        )
        .unwrap();
        assert_eq!(started["phase"], json!("comparing"), "{started}");
        assert_eq!(started["number"].as_str().unwrap().len(), 6);
        assert_eq!(
            started["serviceShort"],
            json!(&service_id[service_id.len() - 8..])
        );
        // Neither the token, the nonces, the key nor the fingerprint.
        for secret in [
            "pairingToken",
            "terminalKey",
            "serverNonce",
            "certificateFingerprint",
        ] {
            assert!(started.get(secret).is_none(), "{secret} in {started}");
        }
        a_app
            .state::<ServerHost>()
            .approve_first_pairing_for_tests();
        let read = invoke(&b, "server_pairing_state", json!({})).unwrap();
        assert_eq!(read["pairing"]["phase"], json!("comparing"), "{read}");
        assert_eq!(read["pairing"]["serverState"], json!("approved"));
        // Approved on the server, not confirmed here: nothing stored.
        assert_eq!(
            std::fs::read(b_dir.0.join(scada_server::CONNECTION_FILE)).unwrap(),
            setting_before
        );

        let done = invoke(
            &b,
            "server_pairing_confirm",
            json!({"attempt": started["attempt"]}),
        )
        .unwrap();
        assert_eq!(done["phase"], json!("registered"), "{done}");
        let id = done["terminalId"].clone();
        let stored = invoke(&b, "server_connection_get", json!({})).unwrap();
        assert_eq!(stored["setting"]["mode"], json!("shared"));
        assert_eq!(stored["setting"]["terminalId"], id);
        // #532 Codex: a draft read before the pairing (local, no terminal)
        // is refused; the stored setting stays (the next start connects
        // with it). One read from the stored setting is saved.
        let refused = invoke(
            &b,
            "server_connection_set",
            json!({"setting": {"mode": "local"}}),
        )
        .unwrap_err();
        assert_eq!(refused["code"], json!("saved_setting_changed"), "{refused}");
        assert_eq!(
            invoke(&b, "server_connection_get", json!({})).unwrap(),
            stored
        );
        assert_eq!(
            invoke(
                &b,
                "server_connection_set",
                json!({"setting": stored["setting"], "expectedTerminalId": id}),
            ),
            Ok(Value::Null)
        );
        // Still local until the next start (S9b §3 の 4).
        assert_eq!(status(&b)["mode"], json!("local"));
        tauri::async_runtime::block_on(b_app.state::<ServerHost>().stop());
    }
    let (b_app, b) = app_with_keys(&b_dir, AppMode::Editor, "editor", keys);
    wait_until(|| status(&b)["state"] == json!("connected"), "connected");
    let listed = invoke(&a, "server_terminals", json!({})).unwrap();
    assert_eq!(status(&b)["terminalId"], listed[0]["id"]);
    assert_eq!(listed[0]["name"], json!("B 端末"));
    tauri::async_runtime::block_on(b_app.state::<ServerHost>().stop());
    tauri::async_runtime::block_on(a_app.state::<ServerHost>().stop());
}

/// #529: confirming and cancelling name the pairing the screen shows. After
/// it was replaced (cancelled and asked again), the old screen's `attempt`
/// changes nothing on the new pairing; the new one's does.
#[test]
fn an_old_screen_neither_confirms_nor_cancels_the_pairing_that_replaced_it() {
    let a_dir = TempDir::new();
    let (a_app, a) = app(&a_dir, AppMode::Editor, "editor");
    let url = status(&a)["server"]["listen"][0]
        .as_str()
        .unwrap()
        .to_owned();
    let b_dir = TempDir::new();
    let (b_app, b) = app(&b_dir, AppMode::Editor, "editor");
    let start = || {
        invoke(
            &b,
            "server_pairing_start",
            json!({"url": url, "name": "B 端末"}),
        )
        .unwrap()
    };
    let first = start();
    invoke(
        &b,
        "server_pairing_cancel",
        json!({"attempt": first["attempt"]}),
    )
    .unwrap();
    let second = start();
    assert_ne!(first["attempt"], second["attempt"], "{first} {second}");
    a_app
        .state::<ServerHost>()
        .approve_first_pairing_for_tests();
    let read = || invoke(&b, "server_pairing_state", json!({})).unwrap()["pairing"].clone();
    let before = read();
    assert_eq!(before["phase"], json!("comparing"), "{before}");
    assert_eq!(before["serverState"], json!("approved"));

    let old = json!({"attempt": first["attempt"]});
    let refused = invoke(&b, "server_pairing_confirm", old.clone()).unwrap_err();
    assert_eq!(refused["code"], json!("pairing_unknown"), "{refused}");
    assert_eq!(read(), before, "not confirmed");
    let refused = invoke(&b, "server_pairing_cancel", old).unwrap_err();
    assert_eq!(refused["code"], json!("pairing_unknown"), "{refused}");
    assert_eq!(read(), before, "not cancelled");
    assert_eq!(before["attempt"], second["attempt"]);
    assert_eq!(before["number"], second["number"]);

    let done = invoke(
        &b,
        "server_pairing_confirm",
        json!({"attempt": second["attempt"]}),
    )
    .unwrap();
    assert_eq!(done["phase"], json!("registered"), "{done}");
    let ended = invoke(
        &b,
        "server_pairing_cancel",
        json!({"attempt": second["attempt"]}),
    )
    .unwrap();
    assert_eq!(ended["outcome"], json!("registered"), "{ended}");
    assert!(invoke(&b, "server_pairing_state", json!({})).unwrap()["pairing"].is_null());
    tauri::async_runtime::block_on(b_app.state::<ServerHost>().stop());
    tauri::async_runtime::block_on(a_app.state::<ServerHost>().stop());
}

/// #532 P2: the read that came before the cancel stored the registration;
/// the cancel takes nothing back, answers `registered` with the terminal,
/// and the stored setting names it. A cancel before that answers
/// `cancelled`. Neither answer carries the key.
#[test]
fn a_cancel_after_the_registration_was_stored_answers_registered() {
    let a_dir = TempDir::new();
    let (a_app, a) = app(&a_dir, AppMode::Editor, "editor");
    let url = status(&a)["server"]["listen"][0]
        .as_str()
        .unwrap()
        .to_owned();
    let b_dir = TempDir::new();
    let (b_app, b) = app(&b_dir, AppMode::Editor, "editor");
    let start = || {
        invoke(
            &b,
            "server_pairing_start",
            json!({"url": url, "name": "B 端末"}),
        )
        .unwrap()
    };
    let first = start();
    let ended = invoke(
        &b,
        "server_pairing_cancel",
        json!({"attempt": first["attempt"]}),
    )
    .unwrap();
    assert_eq!(ended, json!({"outcome": "cancelled"}));

    let second = start();
    let confirmed = invoke(
        &b,
        "server_pairing_confirm",
        json!({"attempt": second["attempt"]}),
    )
    .unwrap();
    assert_eq!(confirmed["phase"], json!("confirmed"), "{confirmed}");
    a_app
        .state::<ServerHost>()
        .approve_first_pairing_for_tests();
    // The read (the screen's poll) stores the registration first.
    let read = invoke(&b, "server_pairing_state", json!({})).unwrap();
    assert_eq!(read["pairing"]["phase"], json!("registered"), "{read}");
    let ended = invoke(
        &b,
        "server_pairing_cancel",
        json!({"attempt": second["attempt"]}),
    )
    .unwrap();
    assert_eq!(ended["outcome"], json!("registered"), "{ended}");
    assert_eq!(ended["phase"], json!("registered"));
    let id = ended["terminalId"].clone();
    assert!(id.is_string(), "{ended}");
    assert!(ended.get("terminalKey").is_none(), "{ended}");
    let stored = invoke(&b, "server_connection_get", json!({})).unwrap();
    assert_eq!(stored["setting"]["mode"], json!("shared"), "{stored}");
    assert_eq!(stored["setting"]["terminalId"], id);
    let listed = invoke(&a, "server_terminals", json!({})).unwrap();
    assert_eq!(listed[0]["id"], id, "not revoked");
    tauri::async_runtime::block_on(b_app.state::<ServerHost>().stop());
    tauri::async_runtime::block_on(a_app.state::<ServerHost>().stop());
}

/// 段階 3 A3: the server's terminal lists the pairing a terminal asked for
/// (its name, address, number, state and seconds left), tells the windows
/// of the change, and approves and refuses the pairing its screen names.
#[test]
fn the_server_terminal_lists_approves_and_refuses_the_pairings_it_shows() {
    let a_dir = TempDir::new();
    let (a_app, a) = app(&a_dir, AppMode::Editor, "editor");
    let events = status_events(&a_app);
    let url = status(&a)["server"]["listen"][0]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(invoke(&a, "server_pairings", json!({})).unwrap(), json!([]));

    let b_dir = TempDir::new();
    let (b_app, b) = app(&b_dir, AppMode::Editor, "editor");
    let first = invoke(
        &b,
        "server_pairing_start",
        json!({"url": url, "name": "B 端末"}),
    )
    .unwrap();
    expect_event(&events, "the pairing");
    let listed = invoke(&a, "server_pairings", json!({})).unwrap();
    assert_eq!(listed.as_array().unwrap().len(), 1, "{listed}");
    let shown = &listed[0];
    assert_eq!(shown["terminalName"], json!("B 端末"));
    assert_eq!(shown["peer"], json!("127.0.0.1"));
    assert_eq!(shown["number"], first["number"]);
    assert_eq!(shown["state"], json!("awaiting_approval"));
    assert_eq!(shown["terminalConfirmed"], json!(false));
    assert_eq!(shown["nameRegistered"], json!(false));
    let left = shown["secondsLeft"].as_u64().unwrap();
    assert!((100..=120).contains(&left), "{left}");

    invoke(
        &a,
        "server_pairing_approve",
        json!({"pairingId": shown["pairingId"]}),
    )
    .unwrap();
    expect_event(&events, "the approval");
    let approved = invoke(&a, "server_pairings", json!({})).unwrap();
    assert_eq!(approved[0]["state"], json!("approved"), "{approved}");
    let read = invoke(&b, "server_pairing_state", json!({})).unwrap();
    assert_eq!(read["pairing"]["serverState"], json!("approved"), "{read}");

    // Refused: off the list, and the terminal is told so.
    invoke(
        &a,
        "server_pairing_refuse",
        json!({"pairingId": shown["pairingId"]}),
    )
    .unwrap();
    expect_event(&events, "the refusal");
    assert_eq!(invoke(&a, "server_pairings", json!({})).unwrap(), json!([]));
    let read = invoke(&b, "server_pairing_state", json!({})).unwrap();
    assert_eq!(read["pairing"]["serverState"], json!("refused"), "{read}");
    assert!(invoke(&a, "server_terminals", json!({}))
        .unwrap()
        .as_array()
        .unwrap()
        .is_empty());
    tauri::async_runtime::block_on(b_app.state::<ServerHost>().stop());
    tauri::async_runtime::block_on(a_app.state::<ServerHost>().stop());
}

/// 段階 3 A3 (as #529 for the terminal's side): approving and refusing name
/// the pairing the server's screen showed. After the terminal asked again,
/// the old screen's `pairingId` changes nothing on the new pairing.
#[test]
fn an_old_screen_neither_approves_nor_refuses_the_pairing_that_replaced_it() {
    let a_dir = TempDir::new();
    let (a_app, a) = app(&a_dir, AppMode::Editor, "editor");
    let url = status(&a)["server"]["listen"][0]
        .as_str()
        .unwrap()
        .to_owned();
    let b_dir = TempDir::new();
    let (b_app, b) = app(&b_dir, AppMode::Editor, "editor");
    let start = || {
        invoke(
            &b,
            "server_pairing_start",
            json!({"url": url, "name": "B 端末"}),
        )
        .unwrap()
    };
    let first = start();
    let old = invoke(&a, "server_pairings", json!({})).unwrap()[0]["pairingId"].clone();
    invoke(
        &b,
        "server_pairing_cancel",
        json!({"attempt": first["attempt"]}),
    )
    .unwrap();
    let second = start();
    let now = invoke(&a, "server_pairings", json!({})).unwrap();
    assert_eq!(now.as_array().unwrap().len(), 1, "{now}");
    assert_ne!(now[0]["pairingId"], old);
    assert_eq!(now[0]["number"], second["number"]);

    for command in ["server_pairing_approve", "server_pairing_refuse"] {
        let refused = invoke(&a, command, json!({"pairingId": old})).unwrap_err();
        assert_eq!(
            refused["code"],
            json!("pairing_unknown"),
            "{command} {refused}"
        );
        let after = invoke(&a, "server_pairings", json!({})).unwrap();
        assert_eq!(after[0]["pairingId"], now[0]["pairingId"], "{command}");
        assert_eq!(
            after[0]["state"],
            json!("awaiting_approval"),
            "{command} changed the new pairing"
        );
    }
    let read = invoke(&b, "server_pairing_state", json!({})).unwrap();
    assert_eq!(
        read["pairing"]["serverState"],
        json!("awaiting_approval"),
        "{read}"
    );

    invoke(
        &a,
        "server_pairing_approve",
        json!({"pairingId": now[0]["pairingId"]}),
    )
    .unwrap();
    assert_eq!(
        invoke(&a, "server_pairings", json!({})).unwrap()[0]["state"],
        json!("approved")
    );
    tauri::async_runtime::block_on(b_app.state::<ServerHost>().stop());
    tauri::async_runtime::block_on(a_app.state::<ServerHost>().stop());
}

/// 段階 3 A3: the Runtime window counts the pairings (its header says
/// "承認待ち n 件") but does not decide them (Editor only).
#[test]
fn the_runtime_window_reads_the_pairings_but_does_not_decide_them() {
    let a_dir = TempDir::new();
    let (a_app, a) = app(&a_dir, runtime_mode(&a_dir), "runtime");
    let url = status(&a)["server"]["listen"][0]
        .as_str()
        .unwrap()
        .to_owned();
    let b_dir = TempDir::new();
    let (b_app, b) = app(&b_dir, AppMode::Editor, "editor");
    invoke(
        &b,
        "server_pairing_start",
        json!({"url": url, "name": "B 端末"}),
    )
    .unwrap();
    let listed = invoke(&a, "server_pairings", json!({})).unwrap();
    assert_eq!(listed[0]["state"], json!("awaiting_approval"), "{listed}");
    let id = json!({"pairingId": listed[0]["pairingId"]});
    for command in ["server_pairing_approve", "server_pairing_refuse"] {
        assert_eq!(
            invoke(&a, command, id.clone()),
            Err(json!("editorOnly")),
            "{command}"
        );
    }
    let after = invoke(&a, "server_pairings", json!({})).unwrap();
    assert_eq!(after[0]["state"], json!("awaiting_approval"), "{after}");
    tauri::async_runtime::block_on(b_app.state::<ServerHost>().stop());
    tauri::async_runtime::block_on(a_app.state::<ServerHost>().stop());
}

/// #480 P6b-2a: the server's terminal saves the alarm server's connection
/// and the alarm source through the IPC; the read key goes in once and
/// never comes back. A shared terminal has none to change.
#[test]
fn the_server_terminal_keeps_the_alarm_server_setting() {
    const KEY: &str = "al_ipc_read_key_never_returned";
    let dir = TempDir::new();
    let (a_app, webview) = app(&dir, AppMode::Editor, "editor");
    assert_eq!(
        invoke(&webview, "server_alarm_setting_get", json!({})),
        Ok(json!({"alarmSource": "provisional", "keyStored": false}))
    );

    let refused = invoke(
        &webview,
        "server_alarm_server_save",
        json!({"url": "http://192.0.2.10:8725", "readKey": KEY}),
    )
    .unwrap_err();
    assert_eq!(refused["code"], json!("invalid_setting"));
    assert!(!refused.to_string().contains(KEY));

    let saved = invoke(
        &webview,
        "server_alarm_server_save",
        json!({"url": "http://127.0.0.1:1", "certificateFingerprint": null, "readKey": KEY}),
    )
    .unwrap();
    assert!(!saved.to_string().contains(KEY), "{saved}");
    assert_eq!(saved["keyStored"], json!(true));
    assert_eq!(saved["server"]["url"], json!("http://127.0.0.1:1"));
    let id = saved["server"]["connectionId"].clone();
    assert!(id.is_string(), "{saved}");

    let switched = invoke(
        &webview,
        "server_alarm_source_set",
        json!({"source": "alarmServer"}),
    )
    .unwrap();
    assert_eq!(switched["alarmSource"], json!("alarmServer"));
    assert_eq!(
        switched["server"]["connectionId"], id,
        "the source keeps the id"
    );

    let status = invoke(&webview, "server_alarm_status", json!({})).unwrap();
    assert_eq!(status["connectionId"], id, "{status}");
    assert!(!status.to_string().contains(KEY));

    // Re-applying reads the saved key again under the same id: no new id,
    // no key in the answer.
    assert_eq!(
        invoke(&webview, "server_alarm_server_reapply", json!({})),
        Ok(json!(null))
    );
    let again = invoke(&webview, "server_alarm_setting_get", json!({})).unwrap();
    assert_eq!(again["server"]["connectionId"], id, "{again}");

    let removed = invoke(&webview, "server_alarm_server_remove", json!({})).unwrap();
    assert_eq!(
        removed,
        json!({"alarmSource": "alarmServer", "keyStored": false})
    );
    tauri::async_runtime::block_on(a_app.state::<ServerHost>().stop());

    let shared_dir = TempDir::new();
    scada_server::save_connection_setting(
        &shared_dir.0,
        &scada_server::ConnectionSetting::Shared {
            url: "http://127.0.0.1:1".into(),
            service_id: SERVICE_ID.parse().unwrap(),
            certificate_fingerprint: None,
            terminal_id: None,
        },
    )
    .unwrap();
    let (_app, shared) = app(&shared_dir, AppMode::Editor, "editor");
    let refused = invoke(&shared, "server_alarm_setting_get", json!({})).unwrap_err();
    assert_eq!(refused["code"], json!("not_embedded"));
    let refused = invoke(&shared, "server_alarm_server_reapply", json!({})).unwrap_err();
    assert_eq!(refused["code"], json!("not_embedded"));
}
