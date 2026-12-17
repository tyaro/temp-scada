//! The table of server-settings-permission design §4, through the IPC of a
//! shared terminal and a real server on loopback.
use super::*;
use crate::app_mode::AppMode;
use crate::mode_tests::{app, app_with_keys, invoke, paired_keys, TempDir};
use crate::settings_admin_tests::{operate, PASSWORD};
use scada_server::{MemoryKeyStore, SharedKeys, CONNECTION_FILE};
use serde_json::{json, Value};
use tauri::async_runtime::block_on;
use tauri::test::MockRuntime;
use tauri::{App, Manager, WebviewWindow};

type Window = WebviewWindow<MockRuntime>;

/// The server's terminal, its loopback URL and its `serviceId`.
fn server(dir: &TempDir) -> (App<MockRuntime>, Window, String, String) {
    let (app, webview) = app(dir, AppMode::Editor, "editor");
    let status = invoke(&webview, "server_status", json!({})).unwrap();
    let url = status["server"]["listen"][0].as_str().unwrap().to_owned();
    let id = status["server"]["serviceId"].as_str().unwrap().to_owned();
    (app, webview, url, id)
}

fn shared(url: &str, service: &str) -> Value {
    json!({"mode": "shared", "url": url, "serviceId": service})
}

/// A terminal in operation with nobody logged in, launched with `setting`
/// (`null`: a file that cannot be read).
fn terminal(dir: &TempDir, setting: &Value, keys: SharedKeys) -> (App<MockRuntime>, Window) {
    if setting.is_null() {
        std::fs::write(dir.0.join(CONNECTION_FILE), "{").unwrap();
    } else {
        let setting = serde_json::from_value(setting.clone()).unwrap();
        scada_server::save_connection_setting(&dir.0, &setting).unwrap();
    }
    let (app, webview) = app_with_keys(dir, AppMode::Editor, "editor", keys);
    operate(app.state::<AuthState>().get().unwrap());
    (app, webview)
}

fn recovery(username: &str, password: &str) -> Value {
    json!({"username": username, "password": password})
}

/// Saves a local setting, as `who` when given.
fn save(webview: &Window, who: Option<Value>) -> Result<Value, Value> {
    invoke(
        webview,
        "server_connection_set",
        json!({"setting": {"mode": "local"}, "recovery": who}),
    )
}

fn start(webview: &Window, url: &str, who: Option<Value>) -> Result<Value, Value> {
    invoke(
        webview,
        "server_pairing_start",
        json!({"url": url, "name": "B 端末", "recovery": who}),
    )
}

fn stored(dir: &TempDir) -> Vec<u8> {
    std::fs::read(dir.0.join(CONNECTION_FILE)).unwrap()
}

/// Only a local Admin gets through, for one save, and is logged in nowhere.
fn assert_recovers(case: &str, dir: &TempDir, app: &App<MockRuntime>, webview: &Window) {
    let before = stored(dir);
    assert_eq!(save(webview, None), Err(json!("unauthorized")), "{case}");
    for (who, password) in [
        ("viewer", PASSWORD),
        ("editor", PASSWORD),
        ("chief", "wrong"),
        ("gone", PASSWORD),
    ] {
        assert_eq!(
            save(webview, Some(recovery(who, password))),
            Err(json!(CREDENTIALS)),
            "{case}: {who}"
        );
    }
    assert_eq!(stored(dir), before, "{case}");
    assert_eq!(
        save(webview, Some(recovery("chief", PASSWORD))),
        Ok(Value::Null),
        "{case}"
    );
    assert_ne!(stored(dir), before, "{case}");
    let auth = app.state::<AuthState>();
    let desktop = auth.get().unwrap();
    assert!(
        block_on(desktop.resolve()).unwrap().identity.is_none(),
        "{case}"
    );
    assert!(
        block_on(desktop.authorize_project_save()).is_err(),
        "{case}"
    );
    assert!(block_on(desktop.authorize_hub_change()).is_err(), "{case}");
    // Not kept for the next one.
    assert_eq!(save(webview, None), Err(json!("unauthorized")), "{case}");
}

#[test]
fn a_local_admin_mends_a_broken_connection_once() {
    const OTHER: &str = "0190a0b0-0000-7000-8000-000000000009";
    for case in [
        "unreachable",
        "certificate",
        "service",
        "revoked",
        "no key",
        "unreadable",
    ] {
        let a_dir = TempDir::new();
        let (a_app, a, url, id) = server(&a_dir);
        let mut keys = paired_keys(&a_app, "B");
        let mut setting = shared(&url, &id);
        match case {
            "unreachable" => {
                let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
                let port = free.local_addr().unwrap().port();
                setting = shared(&format!("http://127.0.0.1:{port}"), &id);
            }
            "certificate" => {
                let lan = json!({"setting": {"enabled": true, "address": "127.0.0.1", "port": 0}});
                invoke(&a, "server_lan_set", lan).unwrap();
                let status = invoke(&a, "server_status", json!({})).unwrap();
                let lan = status["server"]["listen"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find_map(|url| url.as_str().filter(|url| url.starts_with("https")))
                    .unwrap()
                    .to_owned();
                setting = shared(&lan, &id);
                setting["certificateFingerprint"] = json!("ab".repeat(32));
            }
            "service" => {
                let known = keys.get(&id.parse::<scada_server::ServiceId>().unwrap().into());
                let other: scada_server::ServiceId = OTHER.parse().unwrap();
                keys.set(&other.into(), &known.unwrap().unwrap()).unwrap();
                setting = shared(&url, OTHER);
            }
            "no key" => keys = Arc::new(MemoryKeyStore::default()),
            "unreadable" => setting = Value::Null,
            _ => {}
        }
        let b_dir = TempDir::new();
        let (b_app, b) = terminal(&b_dir, &setting, keys);
        if case == "revoked" {
            // The server runs on; it only refuses this terminal.
            let listed = invoke(&a, "server_terminals", json!({})).unwrap();
            invoke(&a, "server_terminal_revoke", json!({"id": listed[0]["id"]})).unwrap();
        }
        assert_recovers(case, &b_dir, &b_app, &b);
        block_on(b_app.state::<ServerHost>().stop());
        block_on(a_app.state::<ServerHost>().stop());
    }
}

#[test]
fn a_server_that_answers_leaves_no_exception() {
    let a_dir = TempDir::new();
    let (a_app, _a, url, id) = server(&a_dir);
    let b_dir = TempDir::new();
    let (b_app, b) = terminal(&b_dir, &shared(&url, &id), paired_keys(&a_app, "B"));
    let before = stored(&b_dir);
    let auth = b_app.state::<AuthState>();
    let desktop = auth.get().unwrap();
    for (who, reason) in [
        (None, "unauthorized"),
        (Some("viewer"), "forbidden"),
        (Some("editor"), "forbidden"),
    ] {
        if let Some(who) = who {
            assert!(block_on(desktop.login(who, PASSWORD)).unwrap().success);
        }
        assert_eq!(save(&b, None), Err(json!(reason)));
        assert_eq!(start(&b, &url, None), Err(json!(reason)));
        for password in [PASSWORD, "wrong"] {
            let chief = || Some(recovery("chief", password));
            assert_eq!(save(&b, chief()), Err(json!(ANSWERS)), "{who:?}");
            assert_eq!(start(&b, &url, chief()), Err(json!(ANSWERS)), "{who:?}");
        }
    }
    // A stored setting that is broken does not open it either while this
    // run's registration still lets an Admin log in.
    let away = serde_json::from_value(shared("http://127.0.0.1:9", &id)).unwrap();
    scada_server::save_connection_setting(&b_dir.0, &away).unwrap();
    assert_eq!(
        save(&b, Some(recovery("chief", PASSWORD))),
        Err(json!(ANSWERS))
    );
    std::fs::write(b_dir.0.join(CONNECTION_FILE), &before).unwrap();

    assert!(block_on(desktop.login("chief", PASSWORD)).unwrap().success);
    assert_eq!(save(&b, None), Ok(Value::Null));
    assert_ne!(stored(&b_dir), before);
    block_on(b_app.state::<ServerHost>().stop());
    block_on(a_app.state::<ServerHost>().stop());
}

#[test]
fn the_server_terminal_has_no_exception() {
    let dir = TempDir::new();
    let (app, webview, url, _) = server(&dir);
    operate(app.state::<AuthState>().get().unwrap());
    let before = stored(&dir);
    assert_eq!(save(&webview, None), Err(json!("unauthorized")));
    for answer in [
        save(&webview, Some(recovery("chief", PASSWORD))),
        start(&webview, &url, Some(recovery("chief", PASSWORD))),
    ] {
        assert_eq!(answer, Err(json!(NOT_SHARED)));
    }
    assert_eq!(stored(&dir), before);
    block_on(app.state::<ServerHost>().stop());
}

/// The whole repair of a revoked terminal whose login is its server's: the
/// numbers and the server's approval are still needed, and it ends with
/// nobody logged in.
#[test]
fn a_local_admin_registers_a_revoked_terminal_again_with_the_servers_approval() {
    let a_dir = TempDir::new();
    let (a_app, a, url, id) = server(&a_dir);
    let b_dir = TempDir::new();
    let (b_app, b) = terminal(&b_dir, &shared(&url, &id), paired_keys(&a_app, "B"));
    let auth = b_app.state::<AuthState>();
    block_on(auth.auth_host().unwrap().configure_remote(None));
    let desktop = auth.get().unwrap();
    assert!(block_on(desktop.phase()).unwrap().shared_identity);
    let listed = invoke(&a, "server_terminals", json!({})).unwrap();
    invoke(&a, "server_terminal_revoke", json!({"id": listed[0]["id"]})).unwrap();

    let before = stored(&b_dir);
    assert_eq!(start(&b, &url, None), Err(json!("unauthorized")));
    assert_eq!(
        start(&b, &url, Some(recovery("editor", PASSWORD))),
        Err(json!(CREDENTIALS))
    );
    assert_eq!(invoke(&a, "server_pairings", json!({})), Ok(json!([])));
    let asked = start(&b, &url, Some(recovery("chief", PASSWORD))).unwrap();
    let attempt = json!({"attempt": asked["attempt"]});
    // One confirmation covers this pairing, not a save beside it.
    assert_eq!(save(&b, None), Err(json!("unauthorized")));
    let confirmed = invoke(&b, "server_pairing_confirm", attempt).unwrap();
    assert_eq!(confirmed["phase"], json!("confirmed"), "{confirmed}");
    assert_eq!(stored(&b_dir), before, "not approved yet");
    a_app
        .state::<ServerHost>()
        .approve_first_pairing_for_tests();
    let read = invoke(&b, "server_pairing_state", json!({})).unwrap();
    assert_eq!(read["pairing"]["phase"], json!("registered"), "{read}");
    assert_ne!(stored(&b_dir), before);
    assert!(block_on(desktop.resolve()).unwrap().identity.is_none());
    assert!(!block_on(desktop.login("chief", PASSWORD)).is_ok_and(|login| login.success));
    assert_eq!(start(&b, &url, None), Err(json!("unauthorized")));
    block_on(b_app.state::<ServerHost>().stop());
    block_on(a_app.state::<ServerHost>().stop());
}

/// A server's address that answers nothing until it is opened, then passes
/// everything on to the server at `url`.
fn closed_address(url: &str) -> (String, Arc<std::sync::atomic::AtomicBool>) {
    use std::net::{TcpListener, TcpStream};
    let target = url.strip_prefix("http://").unwrap().to_owned();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let open = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let opened = open.clone();
    std::thread::spawn(move || {
        for incoming in listener.incoming().flatten() {
            if !opened.load(std::sync::atomic::Ordering::SeqCst) {
                continue;
            }
            let Ok(server) = TcpStream::connect(&target) else {
                continue;
            };
            let ways = [
                (incoming.try_clone().unwrap(), server.try_clone().unwrap()),
                (server, incoming),
            ];
            for (mut from, mut to) in ways {
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut from, &mut to);
                    let _ = to.shutdown(std::net::Shutdown::Write);
                });
            }
        }
    });
    (address, open)
}

/// #587 owner: the exception ends when the connection it was for is back,
/// also in the middle of a pairing.
#[test]
fn a_local_admins_pairing_ends_when_the_connection_is_back() {
    for confirmed_first in [false, true] {
        let a_dir = TempDir::new();
        let (a_app, a, url, id) = server(&a_dir);
        let keys = paired_keys(&a_app, "B");
        let (address, open) = closed_address(&url);
        let b_dir = TempDir::new();
        let (b_app, b) = terminal(&b_dir, &shared(&address, &id), keys);
        let before = stored(&b_dir);
        let terminals = || {
            let listed = invoke(&a, "server_terminals", json!({})).unwrap();
            listed.as_array().unwrap().clone()
        };
        let known = terminals();
        let asked = start(&b, &url, Some(recovery("chief", PASSWORD))).unwrap();
        let attempt = json!({"attempt": asked["attempt"]});
        let confirm = || invoke(&b, "server_pairing_confirm", attempt.clone());
        let approve = || {
            a_app
                .state::<ServerHost>()
                .approve_first_pairing_for_tests()
        };
        let back = || open.store(true, std::sync::atomic::Ordering::SeqCst);
        if confirmed_first {
            // The registration that comes is not stored, and named.
            assert_eq!(confirm().unwrap()["phase"], json!("confirmed"));
            back();
            approve();
            let read = invoke(&b, "server_pairing_state", json!({})).unwrap();
            let error = &read["pairing"]["error"];
            assert_eq!(error["code"], json!("pairing_not_permitted"), "{read}");
            assert_eq!(error["message"], json!(ANSWERS));
            let now = terminals();
            assert_eq!(now.len(), known.len() + 1);
            assert!(now.iter().any(|one| one["id"] == error["terminalId"]));
            assert!(known.iter().all(|one| one["id"] != error["terminalId"]));
        } else {
            // The server is told nothing.
            back();
            approve();
            assert_eq!(confirm(), Err(json!(ANSWERS)));
            let read = invoke(&b, "server_pairing_state", json!({})).unwrap();
            assert_eq!(read["pairing"]["phase"], json!("comparing"), "{read}");
            assert_eq!(terminals().len(), known.len());
        }
        assert_eq!(stored(&b_dir), before);
        block_on(b_app.state::<ServerHost>().stop());
        block_on(a_app.state::<ServerHost>().stop());
    }
}

/// The pairing belongs to the Admin who asked for it, to its end.
#[test]
fn a_pairing_ends_with_the_session_that_asked_for_it() {
    let a_dir = TempDir::new();
    let (a_app, a, url, id) = server(&a_dir);
    let b_dir = TempDir::new();
    let (b_app, b) = terminal(
        &b_dir,
        &shared(&url, &id),
        Arc::new(MemoryKeyStore::default()),
    );
    let before = stored(&b_dir);
    let auth = b_app.state::<AuthState>();
    let desktop = auth.get().unwrap();
    let login = |who: &str| assert!(block_on(desktop.login(who, PASSWORD)).unwrap().success);
    let terminals = || {
        let listed = invoke(&a, "server_terminals", json!({})).unwrap();
        listed.as_array().unwrap().len()
    };

    // Before the confirmation: the server is told nothing.
    login("chief");
    let asked = start(&b, &url, None).unwrap();
    let attempt = json!({"attempt": asked["attempt"]});
    block_on(desktop.logout()).unwrap();
    a_app
        .state::<ServerHost>()
        .approve_first_pairing_for_tests();
    for (who, reason) in [(None, "unauthorized"), (Some("second"), "auth_changed")] {
        if let Some(who) = who {
            login(who);
        }
        assert_eq!(
            invoke(&b, "server_pairing_confirm", attempt.clone()),
            Err(json!(reason))
        );
    }
    let read = invoke(&b, "server_pairing_state", json!({})).unwrap();
    assert_eq!(read["pairing"]["phase"], json!("comparing"), "{read}");
    assert_eq!(terminals(), 0);
    // Anyone may cancel.
    block_on(desktop.logout()).unwrap();
    invoke(&b, "server_pairing_cancel", attempt).unwrap();

    // After it: the registration that comes is not stored, and named.
    login("chief");
    let asked = start(&b, &url, None).unwrap();
    let attempt = json!({"attempt": asked["attempt"]});
    invoke(&b, "server_pairing_confirm", attempt).unwrap();
    block_on(desktop.logout()).unwrap();
    a_app
        .state::<ServerHost>()
        .approve_first_pairing_for_tests();
    let read = invoke(&b, "server_pairing_state", json!({})).unwrap();
    let error = &read["pairing"]["error"];
    assert_eq!(error["code"], json!("pairing_not_permitted"), "{read}");
    let listed = invoke(&a, "server_terminals", json!({})).unwrap();
    assert_eq!(error["terminalId"], listed[0]["id"]);
    assert_eq!(stored(&b_dir), before);
    block_on(b_app.state::<ServerHost>().stop());
    block_on(a_app.state::<ServerHost>().stop());
}

/// What cannot be told is refused: another program, an old server without
/// the question, a credential store that does not answer.
#[test]
fn only_the_rows_of_the_table_open_the_exception() {
    for enabled in [true, false] {
        assert_eq!(judged(Ok(enabled)), Err(ANSWERS));
    }
    for (code, expected) in [
        (ErrorCode::Unreachable, Ok(())),
        (ErrorCode::CertificateMismatch, Ok(())),
        (ErrorCode::WrongService, Ok(())),
        (ErrorCode::UnknownTerminal, Ok(())),
        (ErrorCode::NotRegistered, Ok(())),
        (ErrorCode::SettingCorrupt, Ok(())),
        (ErrorCode::SettingMissing, Ok(())),
        (ErrorCode::Internal, Err(UNCLEAR)),
        (ErrorCode::StorageFailed, Err(UNCLEAR)),
        (ErrorCode::ServerStopped, Err(UNCLEAR)),
        (ErrorCode::AuthUnavailable, Err(UNCLEAR)),
    ] {
        assert_eq!(
            judged(Err(ServerError::new(code, ""))),
            expected,
            "{code:?}"
        );
    }
}
