//! The production command owner, Tauri event bus and SDK run against a loopback Hub.
use super::*;
use banto_hub_bootstrap::state::memory::{MemoryKeyStore, MemoryState};
use banto_hub_bootstrap::state::{BootstrapState, KeyStore};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tauri::{Listener, Manager};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_tungstenite::{accept_async, tungstenite::Message, WebSocketStream};

pub(crate) const KEY: &str = "c2-test-only-read-key";
const ROTATED_KEY: &str = "c2-test-rotated-read-key";
pub(crate) const NUMBER: &str = "Demo.Number";
const BOOL: &str = "Demo.Bool";
pub(crate) const HUB_ID: &str = "0b7c4f9e-1d2a-4c3b-8e5f-6a7b8c9d0e1f";

/// The view without its stamp (the stamp differs by record).
fn without_token(view: &Value) -> Value {
    let mut view = view.clone();
    view.as_object_mut().unwrap().remove("savedToken");
    view
}

/// The saved record's stamp of a `server_hub_applied` view.
fn token(view: &Value) -> String {
    view["savedToken"]
        .as_str()
        .expect("a saved stamp")
        .to_owned()
}

/// The window's change of the Hub: the check, then the connection with the
/// permit it answered.
fn change_hub(
    webview: &tauri::WebviewWindow<tauri::test::MockRuntime>,
    endpoint: &str,
) -> Result<Value, Value> {
    let permit =
        crate::mode_tests::invoke(webview, "hub_change_check", json!({"endpoint": endpoint}))?;
    connect_permitted(webview, endpoint, &permit)
}

fn connect_permitted(
    webview: &tauri::WebviewWindow<tauri::test::MockRuntime>,
    endpoint: &str,
    permit: &Value,
) -> Result<Value, Value> {
    crate::mode_tests::invoke(
        webview,
        "hub_connect",
        json!({"endpoint": endpoint, "explicitReconnect": true, "changePermit": permit}),
    )
}

/// [`change_hub`] without a window.
async fn connect_explicitly(
    app: &tauri::App<tauri::test::MockRuntime>,
    endpoint: &str,
) -> Result<HubStatus, String> {
    let permit =
        crate::hub_apply::hub_change_check(app.state(), app.state(), endpoint.to_owned()).await?;
    hub_connect(
        app.state(),
        app.state(),
        app.state(),
        app.state(),
        app.state(),
        endpoint.to_owned(),
        Some(true),
        Some(permit),
    )
    .await
}

/// `server_hub_apply` with the stamp the window showed.
fn apply(
    webview: &tauri::WebviewWindow<tauri::test::MockRuntime>,
    token: &str,
) -> Result<Value, Value> {
    crate::mode_tests::invoke(webview, "server_hub_apply", json!({"savedToken": token}))
}

/// The auth of initial setup: the local Admin needs no login, so an explicit
/// `hub_connect` passes.
async fn initial_auth(dir: &crate::mode_tests::TempDir) -> crate::auth::AuthState {
    crate::auth::AuthState::start(&dir.0, "no_recording_run")
        .await
        .0
}

/// A host without a server (no data directory): `set_hub_reader` sets
/// nothing.
fn no_server() -> crate::server::ServerHost {
    crate::server::ServerHost::launch_with(
        Err("test"),
        Arc::new(scada_server::MemoryKeyStore::default()),
        0,
    )
}

fn catalog() -> Value {
    let tags: Vec<_> = [(NUMBER, "f64", "D100"), (BOOL, "bit", "M1000")]
        .into_iter()
        .enumerate()
        .map(|(index, (name, data_type, address))| {
            json!({
                "external_name": name, "tag_key": name, "ids": [1, 2, index + 1],
                "connection": "PLC01", "group": "Fast", "name": name,
                "address": address, "data_type": data_type, "unit": "",
                "decimals": 0, "period_ms": 100, "enabled": true,
                "writable": false, "tag_kind": "plc", "expression": null,
                "retain": false, "simulation": false, "configured_simulation": false,
                "effective_simulation": false, "value_source": "real"
            })
        })
        .collect();
    json!({"revision": 3, "run_id": 7, "collection_mode": "configured", "tags": tags})
}

fn rows(quality: &str, time: i64) -> Value {
    rows_of(quality, time, 0.0)
}

/// The two rows, `Demo.Number` at `number`.
fn rows_of(quality: &str, time: i64, number: f64) -> Value {
    json!([
        {"tag": NUMBER, "v": number, "q": quality, "t": time, "value_source": "real"},
        {"tag": BOOL, "v": 0, "q": quality, "t": time, "value_source": "real"}
    ])
}

async fn request_head(stream: &mut TcpStream) -> String {
    let mut bytes = Vec::new();
    while !bytes.ends_with(b"\r\n\r\n") {
        bytes.push(stream.read_u8().await.unwrap());
        assert!(bytes.len() < 16_384);
    }
    String::from_utf8(bytes).unwrap()
}

async fn request(stream: &mut TcpStream) -> String {
    let request = request_head(stream).await;
    let lower = request.to_lowercase();
    assert!(
        lower.contains(&format!("authorization: bearer {KEY}"))
            || lower.contains(&format!("authorization: bearer {ROTATED_KEY}"))
    );
    request
}

async fn reply(stream: &mut TcpStream, body: &Value) {
    reply_status(stream, "200 OK", body).await;
}

async fn reply_status(stream: &mut TcpStream, status: &str, body: &Value) {
    let body = body.to_string();
    stream
        .write_all(
            format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        )
        .await
        .unwrap();
}

/// A write the Hub took (PR-E1): its path and the bearer key it came with.
type HubWrites = Arc<std::sync::Mutex<Vec<(String, String)>>>;

/// A write to the Hub (`POST /api/v1/values/<tag>`): recorded with its key,
/// answered as accepted.
async fn take_write(stream: &mut TcpStream, writes: &HubWrites) {
    let mut bytes = Vec::new();
    while !bytes.ends_with(b"\r\n\r\n") {
        bytes.push(stream.read_u8().await.unwrap());
        assert!(bytes.len() < 16_384);
    }
    let head = String::from_utf8(bytes).unwrap();
    let header = |name: &str| {
        head.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim()
                .eq_ignore_ascii_case(name)
                .then(|| value.trim().to_owned())
        })
    };
    let length: usize = header("content-length").map_or(0, |n| n.parse().unwrap());
    let mut body = vec![0_u8; length];
    stream.read_exact(&mut body).await.unwrap();
    let key = header("authorization")
        .unwrap_or_default()
        .trim_start_matches("Bearer ")
        .to_owned();
    let path = head.split(' ').nth(1).unwrap_or_default().to_owned();
    writes.lock().unwrap().push((path, key));
    reply(stream, &json!({"audit_id": 42})).await;
}

/// The key of the DB Commands [`MockHub`] takes.
pub(crate) fn db_key() -> String {
    format!("bdb_{}", "5e".repeat(32))
}

pub(crate) struct MockHub {
    pub(crate) url: String,
    sockets: mpsc::UnboundedReceiver<WebSocketStream<TcpStream>>,
    task: JoinHandle<()>,
    writes: HubWrites,
    before_catalog: BeforeCatalog,
    before_commands: BeforeCatalog,
}

/// Run once, before the next catalog (or list of DB Commands) is answered.
type BeforeCatalog = Arc<std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>>;

impl MockHub {
    pub(crate) fn before_next_catalog(&self, run: impl FnOnce() + Send + 'static) {
        *self.before_catalog.lock().unwrap() = Some(Box::new(run));
    }

    pub(crate) fn before_next_commands(&self, run: impl FnOnce() + Send + 'static) {
        *self.before_commands.lock().unwrap() = Some(Box::new(run));
    }

    pub(crate) async fn start() -> Self {
        Self::start_as(HUB_ID, 0.0).await
    }

    /// A Hub of `hub_id` whose `Demo.Number` reads `number`.
    pub(crate) async fn start_as(hub_id: &str, number: f64) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (sender, sockets) = mpsc::unbounded_channel();
        let hub_id = hub_id.to_owned();
        let writes = HubWrites::default();
        let taken = Arc::clone(&writes);
        let before_catalog = BeforeCatalog::default();
        let before = Arc::clone(&before_catalog);
        let before_commands = BeforeCatalog::default();
        let commands = Arc::clone(&before_commands);
        let task = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let sender = sender.clone();
                let hub_id = hub_id.clone();
                let taken = Arc::clone(&taken);
                let before = Arc::clone(&before);
                let commands = Arc::clone(&commands);
                tokio::spawn(async move {
                    let mut peek = [0_u8; 1024];
                    let first_line = loop {
                        let n = stream.peek(&mut peek).await.unwrap();
                        if let Some(end) = peek[..n].windows(2).position(|x| x == b"\r\n") {
                            break String::from_utf8_lossy(&peek[..end]).into_owned();
                        }
                    };
                    if first_line.starts_with("GET /api/v1/db-commands ") {
                        let head = request_head(&mut stream).await.to_lowercase();
                        let run = commands.lock().unwrap().take();
                        if let Some(run) = run {
                            run();
                        }
                        if head.contains(&format!("authorization: bearer {}\r\n", db_key())) {
                            let one = json!({"name": "batch_log", "contractVersion": "v-1"});
                            reply(&mut stream, &json!([one])).await;
                        } else {
                            let body = json!({"code": "unauthorized"});
                            reply_status(&mut stream, "401 Unauthorized", &body).await;
                        }
                    } else if first_line.starts_with("POST /api/v1/values/") {
                        take_write(&mut stream, &taken).await;
                    } else if first_line.starts_with("GET /api/v1/status ") {
                        // The server's Hub watch (PR-R3): the write contract
                        // and a `hub_id`, so its link is `connected`.
                        request(&mut stream).await;
                        reply(
                            &mut stream,
                            &json!({"version": "1.0.0", "hub_id": hub_id,
                                "capabilities": [banto_tagclient::WRITE_CONTRACT_V1]}),
                        )
                        .await;
                    } else if first_line.starts_with("GET /api/v1/tags ") {
                        request(&mut stream).await;
                        let run = before.lock().unwrap().take();
                        if let Some(run) = run {
                            run();
                        }
                        reply(&mut stream, &catalog()).await;
                    } else if first_line.starts_with("GET /api/v1/values?") {
                        request(&mut stream).await;
                        reply(
                            &mut stream,
                            &json!({
                                "revision": 3, "run_id": 7, "collection_mode": "configured",
                                "t": 100, "values": rows_of("good", 100, number)
                            }),
                        )
                        .await;
                    } else {
                        let mut socket = accept_async(stream).await.unwrap();
                        let first: Value = serde_json::from_str(
                            socket.next().await.unwrap().unwrap().to_text().unwrap(),
                        )
                        .unwrap();
                        assert_eq!(first["op"], "subscribe");
                        assert!(
                            first["tags"] == json!([BOOL, NUMBER])
                                || first["tags"] == json!([BOOL]),
                            "unexpected subscription: {first}"
                        );
                        socket
                            .send(Message::Text(
                                json!({
                                    "op": "data", "id": 1, "t": 100, "values": rows_of("good", 100, number)
                                })
                                .to_string()
                                .into(),
                            ))
                            .await
                            .unwrap();
                        sender.send(socket).unwrap();
                    }
                });
            }
        });
        Self {
            url,
            sockets,
            task,
            writes,
            before_catalog,
            before_commands,
        }
    }

    /// The writes this Hub took so far (path, key).
    pub(crate) fn writes(&self) -> Vec<(String, String)> {
        self.writes.lock().unwrap().clone()
    }
}

impl Drop for MockHub {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[tokio::test]
async fn editor_explicitly_issues_published_keys_and_runtime_never_issues() {
    const PUBLISHED_KEY: &str = "local-stage4-test-published";
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let issued_scopes = Arc::new(std::sync::Mutex::new(Vec::new()));
    let grants = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let recorded_scopes = issued_scopes.clone();
    let recorded_grants = grants.clone();
    let server_task = tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            // The explicit connection first asks whether the endpoint
            // answers (`hub_apply::reachable`): connected, nothing sent.
            if stream.peek(&mut [0]).await.map_or(true, |read| read == 0) {
                continue;
            }
            let head = request_head(&mut stream).await;
            let route = head.lines().next().unwrap().split_whitespace();
            let request: Vec<_> = route.take(2).collect();
            let header = |name: &str| {
                head.lines().find_map(|line| {
                    let (key, value) = line.split_once(':')?;
                    key.eq_ignore_ascii_case(name).then(|| value.trim())
                })
            };
            let body = match request.as_slice() {
                ["GET", "/api/v1/tags"] => {
                    let bearer = header("authorization").and_then(|h| h.strip_prefix("Bearer "));
                    let authorized = matches!(bearer, Some(KEY | PUBLISHED_KEY));
                    if !authorized {
                        reply_status(&mut stream, "401 Unauthorized", &json!({})).await;
                        continue;
                    }
                    catalog()
                }
                ["GET", "/api/local-admin/status"] => json!({"lockedDown": false}),
                ["POST", "/api/auth/grant/localAdmin"] => {
                    recorded_grants.fetch_add(1, Ordering::SeqCst);
                    json!({"success": true, "token": "local-stage4-test-grant"})
                }
                ["POST", "/api/api-keys"] => {
                    let size = header("content-length").unwrap().parse().unwrap();
                    let mut bytes = vec![0; size];
                    stream.read_exact(&mut bytes).await.unwrap();
                    let request: Value =
                        serde_json::from_slice(&bytes).expect("expected a JSON key request");
                    let mut scopes = recorded_scopes.lock().unwrap();
                    scopes.push(request["scopes"].clone());
                    json!({"id": scopes.len(), "name": request["name"], "key": PUBLISHED_KEY})
                }
                ["POST", "/api/auth/logout"] => json!({}),
                _ => {
                    reply_status(&mut stream, "404 Not Found", &json!({})).await;
                    continue;
                }
            };
            reply(&mut stream, &body).await;
        }
    });

    let keys = Arc::new(MemoryKeyStore::default());
    let state = Arc::new(MemoryState::default());
    let bootstrap = Arc::new(Bootstrapper::new(
        "temp-scada",
        "stage4-test",
        keys.clone(),
        state.clone(),
    ));
    let auth_dir = crate::mode_tests::TempDir::new();
    let auth = initial_auth(&auth_dir).await;
    let app = |mode, auth: crate::auth::AuthState| {
        tauri::test::mock_builder()
            .manage(mode)
            .manage(auth)
            .manage(no_server())
            .manage(operation::OperationState::unavailable("test"))
            .manage(alarm_gate::ProvisionalGateState::default())
            .manage(alarm::AlarmState::unavailable())
            .manage(NativeHost {
                bootstrap: bootstrap.clone(),
                read_keys: keys.clone(),
                active: Mutex::new(Active::default()),
                alarm_operation: Mutex::new(()),
                exiting: AtomicBool::new(false),
                read_revision: Default::default(),
            })
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap()
    };
    let editor = app(AppMode::Editor, auth);
    let runtime = app(
        AppMode::Runtime {
            project_path: "fixture.project.json".into(),
        },
        crate::auth::AuthState::unavailable("test"),
    );
    let (editor_ref, endpoint_ref) = (&editor, &endpoint);
    let editor_connect = |explicit: Option<bool>| async move {
        let (editor, endpoint) = (editor_ref, endpoint_ref);
        if explicit == Some(true) {
            return connect_explicitly(editor, endpoint).await;
        }
        hub_connect(
            editor.state(),
            editor.state(),
            editor.state(),
            editor.state(),
            editor.state(),
            endpoint.clone(),
            None,
            None,
        )
        .await
    };
    let runtime_check = || {
        runtime_hub_connect(
            runtime.state(),
            runtime.state(),
            runtime.state(),
            runtime.state(),
            runtime.state(),
            runtime.state(),
        )
    };

    // Starting either mode on a new installation cannot take a grant.
    assert!(matches!(
        editor_connect(None).await.unwrap(),
        HubStatus::NotConfigured
    ));
    assert!(matches!(
        runtime_check().await,
        Err(app_mode::Guarded::Inner(
            RuntimeHubFailure::ReconnectInEditor(HubStatus::NotConfigured)
        ))
    ));
    assert_eq!(grants.load(Ordering::SeqCst), 0);
    assert!(issued_scopes.lock().unwrap().is_empty());
    assert!(editor_connect(Some(true)).await.unwrap().is_connected());
    assert_eq!(*issued_scopes.lock().unwrap(), [json!([])]);

    // An installed legacy key still works and even an explicit reconnect reuses it.
    let adopted = bootstrap
        .adopt_manual_key(&endpoint, KEY.to_owned())
        .await
        .unwrap();
    assert!(adopted.status.is_connected());
    let legacy = bootstrap.stored_credential().unwrap().unwrap();
    assert!(editor_connect(None).await.unwrap().is_connected());
    assert!(matches!(
        runtime_check().await,
        Ok(HubStatus::Connected { .. })
    ));
    assert!(editor_connect(Some(true)).await.unwrap().is_connected());
    assert!(bootstrap.stored_credential().unwrap() == Some(legacy));
    assert_eq!(grants.load(Ordering::SeqCst), 1);

    let record = state.load().unwrap().unwrap();
    keys.delete(&record.keyring_account).unwrap();
    assert!(matches!(
        editor_connect(None).await.unwrap(),
        HubStatus::AuthFailed
    ));
    assert!(matches!(
        runtime_check().await,
        Err(app_mode::Guarded::Inner(
            RuntimeHubFailure::ReconnectInEditor(HubStatus::AuthFailed)
        ))
    ));
    assert_eq!(*issued_scopes.lock().unwrap(), [json!([])]);
    assert_eq!(grants.load(Ordering::SeqCst), 1);
    assert!(editor_connect(Some(true)).await.unwrap().is_connected());
    assert_eq!(*issued_scopes.lock().unwrap(), [json!([]), json!([])]);
    assert_eq!(grants.load(Ordering::SeqCst), 2);
    server_task.abort();
}

async fn next_packet(
    receiver: &mut mpsc::UnboundedReceiver<Value>,
    predicate: impl Fn(&Value) -> bool,
) -> Value {
    timeout(Duration::from_secs(5), async {
        loop {
            let packet = receiver.recv().await.expect("read event stream ended");
            if predicate(&packet) {
                return packet;
            }
        }
    })
    .await
    .expect("native host did not emit expected state")
}

#[tokio::test]
async fn real_tauri_commands_and_events_reach_mock_hub_and_clear_denied_values() {
    let auth_dir = crate::mode_tests::TempDir::new();
    let mut hub = MockHub::start().await;
    let keys = Arc::new(MemoryKeyStore::new());
    let state = Arc::new(MemoryState::new());
    let bootstrap = Bootstrapper::new(
        "temp-scada-test",
        "11111111-2222-4333-8444-555555555555",
        keys.clone(),
        state.clone(),
    );
    let adopted = bootstrap
        .adopt_manual_key(&hub.url, KEY.to_owned())
        .await
        .unwrap();
    assert!(adopted.status.is_connected(), "{:?}", adopted.status);
    let app = tauri::test::mock_builder()
        .manage(crate::app_mode::AppMode::Editor)
        .manage(initial_auth(&auth_dir).await)
        .manage(no_server())
        .manage(crate::alarm_gate::ProvisionalGateState::default())
        .manage(alarm::AlarmState::unavailable())
        .manage(NativeHost {
            bootstrap: std::sync::Arc::new(bootstrap),
            read_keys: keys.clone(),
            active: Mutex::new(Active::default()),
            alarm_operation: Mutex::new(()),
            exiting: AtomicBool::new(false),
            read_revision: Default::default(),
        })
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    let (sender, mut receiver) = mpsc::unbounded_channel();
    app.listen("scada:read", move |event| {
        sender
            .send(serde_json::from_str(event.payload()).unwrap())
            .unwrap();
    });
    let status = connect_explicitly(&app, &hub.url).await.unwrap();
    assert!(status.is_connected());
    let project = include_str!("../../../../examples/read-presentation.project.json").to_owned();
    let catalog = hub_catalog(app.state(), app.state(), project.clone())
        .await
        .unwrap();
    assert_eq!(catalog.tags.len(), 2);
    hub_read_start(
        app.handle().clone(),
        app.state(),
        app.state(),
        project,
        "first".into(),
    )
    .await
    .unwrap();
    let mut socket = timeout(Duration::from_secs(5), hub.sockets.recv())
        .await
        .unwrap()
        .unwrap();
    let live = next_packet(&mut receiver, |packet| {
        packet["update"]["text"]["connection"] == "live"
            && packet["update"]["text"]["readings"][NUMBER]["numericValue"] == 0.0
    })
    .await;
    assert_eq!(live["subscriptionId"], "first");
    assert_eq!(
        live["update"]["text"]["readings"][NUMBER]["numericValue"],
        0.0
    );
    assert_eq!(
        live["update"]["slots"]["slots"][1]["reading"]["value"]["value"],
        false
    );
    assert!(!live.to_string().contains(KEY));
    for (time, quality) in [(101, "bad"), (102, "stale")] {
        socket
            .send(Message::Text(
                json!({
                    "op": "data", "id": 1, "t": time, "values": rows(quality, time)
                })
                .to_string()
                .into(),
            ))
            .await
            .unwrap();
        let update = next_packet(&mut receiver, |packet| {
            packet["update"]["text"]["readings"][NUMBER]["quality"] == quality
        })
        .await;
        assert_eq!(
            update["update"]["text"]["readings"][NUMBER]["quality"],
            quality
        );
        assert!(update["update"]["text"]["readings"][NUMBER]["numericValue"].is_null());
    }
    socket
        .send(Message::Close(Some(
            tokio_tungstenite::tungstenite::protocol::CloseFrame {
                code: tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode::Policy,
                reason: "unauthorized".into(),
            },
        )))
        .await
        .unwrap();
    let denied = next_packet(&mut receiver, |packet| {
        packet["update"]["text"]["connection"] == "unauthorized"
    })
    .await;
    assert_eq!(
        denied["update"]["text"]["readings"][NUMBER]["state"],
        "disconnected"
    );
    hub_disconnect(app.state()).await.unwrap();
    assert!(app
        .state::<NativeHost>()
        .active
        .lock()
        .await
        .owner
        .is_none());
    drop(app);

    // A new native owner reuses the protected key and starts with no old stream.
    let auth_dir = crate::mode_tests::TempDir::new();
    let restarted = tauri::test::mock_builder()
        .manage(crate::app_mode::AppMode::Editor)
        .manage(initial_auth(&auth_dir).await)
        .manage(no_server())
        .manage(crate::alarm_gate::ProvisionalGateState::default())
        .manage(alarm::AlarmState::unavailable())
        .manage(NativeHost {
            bootstrap: std::sync::Arc::new(Bootstrapper::new(
                "temp-scada-test",
                "11111111-2222-4333-8444-555555555555",
                keys.clone(),
                state,
            )),
            read_keys: keys,
            active: Mutex::new(Active::default()),
            alarm_operation: Mutex::new(()),
            exiting: AtomicBool::new(false),
            read_revision: Default::default(),
        })
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    let (sender, mut receiver) = mpsc::unbounded_channel();
    restarted.listen("scada:read", move |event| {
        sender
            .send(serde_json::from_str(event.payload()).unwrap())
            .unwrap();
    });
    assert!(connect_explicitly(&restarted, &hub.url)
        .await
        .unwrap()
        .is_connected());
    hub_read_start(
        restarted.handle().clone(),
        restarted.state(),
        restarted.state(),
        include_str!("../../../../examples/read-presentation.project.json").into(),
        "restarted".into(),
    )
    .await
    .unwrap();
    let _socket = timeout(Duration::from_secs(5), hub.sockets.recv())
        .await
        .unwrap()
        .unwrap();
    let live = next_packet(&mut receiver, |packet| {
        packet["subscriptionId"] == "restarted" && packet["update"]["text"]["connection"] == "live"
    })
    .await;
    assert_eq!(
        live["update"]["text"]["readings"][NUMBER]["numericValue"],
        0.0
    );
    hub_read_stop(restarted.state(), "restarted".into())
        .await
        .unwrap();
    assert!(restarted
        .state::<NativeHost>()
        .active
        .lock()
        .await
        .owner
        .is_none());
}

#[tokio::test]
async fn hub_reconnect_keeps_alarm_session_until_the_credential_changes() {
    let hub = MockHub::start().await;
    let dir = std::env::temp_dir().join(format!(
        "native-alarm-reconnect-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let auth_dir = crate::mode_tests::TempDir::new();
    let saved_state = Arc::new(MemoryState::new());
    let keys = Arc::new(MemoryKeyStore::new());
    let bootstrap = Bootstrapper::new(
        "temp-scada-test",
        "11111111-2222-4333-8444-555555555555",
        keys.clone(),
        saved_state.clone(),
    );
    assert!(bootstrap
        .adopt_manual_key(&hub.url, KEY.to_owned())
        .await
        .unwrap()
        .status
        .is_connected());
    let app = tauri::test::mock_builder()
        .manage(crate::app_mode::AppMode::Editor)
        .manage(initial_auth(&auth_dir).await)
        .manage(no_server())
        .manage(crate::alarm_gate::ProvisionalGateState::default())
        .manage(alarm::AlarmState::open(Ok::<_, ()>(&dir)).await)
        .manage(NativeHost {
            bootstrap: std::sync::Arc::new(bootstrap),
            read_keys: keys,
            active: Mutex::new(Active::default()),
            alarm_operation: Mutex::new(()),
            exiting: AtomicBool::new(false),
            read_revision: Default::default(),
        })
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    assert!(connect_explicitly(&app, &hub.url)
        .await
        .unwrap()
        .is_connected());

    let mut project: Value = serde_json::from_str(include_str!(
        "../../../../examples/read-presentation.project.json"
    ))
    .unwrap();
    project["alarms"] = json!({"definitions": [{
        "id": "0199f6a1-0000-7000-8000-000000000001",
        "name": "Alarm",
        "enabled": true,
        "source": {"kind": "bit", "tag": BOOL, "activeWhen": true},
        "severity": "high",
        "message": "running",
        "ackMode": "manual"
    }]});
    let path = dir.join("alarm.project.json");
    std::fs::write(&path, serde_json::to_vec(&project).unwrap()).unwrap();
    let service = app.state::<alarm::AlarmState>().get().unwrap().clone();
    let host = app.state::<NativeHost>();
    assert!(matches!(
        service
            .apply(
                &path,
                &hub.url,
                {
                    let bootstrap = host.bootstrap.clone();
                    scada_host::alarm_service::HubClients::new(move || {
                        bootstrap.rest_client().ok()?
                    })
                },
                "未ログイン",
                &[],
                scada_host::alarm_service::ApplyMode::Explicit {
                    confirmed_switch_from: None,
                },
            )
            .await
            .unwrap(),
        scada_host::alarm_service::ApplyResult::Applied { .. }
    ));
    let first = service.snapshot().await.unwrap().engine.unwrap().session;

    assert!(connect_explicitly(&app, &hub.url)
        .await
        .unwrap()
        .is_connected());
    assert_eq!(
        service.snapshot().await.unwrap().engine.unwrap().session,
        first
    );

    assert!(host
        .bootstrap
        .adopt_manual_key(&hub.url, ROTATED_KEY.to_owned())
        .await
        .unwrap()
        .status
        .is_connected());
    assert!(connect_explicitly(&app, &hub.url)
        .await
        .unwrap()
        .is_connected());
    let rotated = service.snapshot().await.unwrap().engine.unwrap().session;
    assert_ne!(rotated.id, first.id);
    assert!(rotated.generation > first.generation);

    // A failed connection can leave a newly saved Hub record behind. The old
    // alarm session must stop even though the new Hub is unreachable.
    // Connected with the saved record: an explicit change to a Hub that does
    // not answer is refused before it (`hub_no_answer`) and stops nothing.
    let mut record = saved_state.load().unwrap().unwrap();
    let previous_record = record.clone();
    record.endpoint = "http://127.0.0.1:1".into();
    saved_state.save(&record).unwrap();
    assert!(!hub_connect(
        app.state(),
        app.state(),
        app.state(),
        app.state(),
        app.state(),
        record.endpoint,
        Some(false),
        None,
    )
    .await
    .unwrap()
    .is_connected());
    assert!(service.snapshot().await.unwrap().engine.is_none());

    saved_state.save(&previous_record).unwrap();
    assert!(connect_explicitly(&app, &hub.url)
        .await
        .unwrap()
        .is_connected());
    assert!(service.snapshot().await.unwrap().engine.is_some());
    saved_state.clear().unwrap();
    assert!(!hub_connect(
        app.state(),
        app.state(),
        app.state(),
        app.state(),
        app.state(),
        "http://127.0.0.1:1".into(),
        Some(false),
        None,
    )
    .await
    .unwrap()
    .is_connected());
    let without_record = service.snapshot().await.unwrap();
    assert!(without_record.engine.is_none());
    assert_eq!(without_record.status, "noHub");

    service.stop().await.unwrap();
    drop(service);
    drop(app);
    for _ in 0..100 {
        if std::fs::remove_dir_all(&dir).is_ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("temporary alarm DB handles were not released");
}

// ---- Runtime reads through the scada-server (PR-R3) ----

/// A Runtime window of `dir` whose startup Project reads the two demo tags.
fn relay_runtime(
    dir: &crate::mode_tests::TempDir,
    keys: Option<scada_server::SharedKeys>,
) -> (
    tauri::App<tauri::test::MockRuntime>,
    tauri::WebviewWindow<tauri::test::MockRuntime>,
) {
    let mode = crate::mode_tests::runtime_mode(dir);
    let crate::app_mode::AppMode::Runtime { project_path } = &mode else {
        unreachable!()
    };
    std::fs::write(
        project_path,
        include_str!("../../../../examples/read-presentation.project.json"),
    )
    .unwrap();
    match keys {
        Some(keys) => crate::mode_tests::app_with_keys(dir, mode, "runtime", keys),
        None => crate::mode_tests::app(dir, mode, "runtime"),
    }
}

/// The `scada:read` packets of `app`.
fn read_packets(app: &tauri::App<tauri::test::MockRuntime>) -> std::sync::mpsc::Receiver<Value> {
    let (sender, receiver) = std::sync::mpsc::channel();
    app.listen("scada:read", move |event| {
        let _ = sender.send(serde_json::from_str(event.payload()).unwrap());
    });
    receiver
}

fn wait_packet(
    packets: &std::sync::mpsc::Receiver<Value>,
    what: &str,
    predicate: impl Fn(&Value) -> bool,
) -> Value {
    let until = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        let left = until.saturating_duration_since(std::time::Instant::now());
        let packet = packets
            .recv_timeout(left)
            .unwrap_or_else(|_| panic!("no read packet: {what}"));
        if predicate(&packet) {
            return packet;
        }
    }
}

fn live_with_values(packet: &Value) -> bool {
    packet["update"]["text"]["connection"] == "live"
        && packet["update"]["text"]["readings"][NUMBER]["numericValue"] == 0.0
}

/// Gives the window's server its reader from a record of `hub`.
pub(crate) fn give_reader(app: &tauri::App<tauri::test::MockRuntime>, hub: &MockHub) {
    let host = app.state::<NativeHost>();
    tauri::async_runtime::block_on(async {
        assert!(host
            .bootstrap
            .adopt_manual_key(&hub.url, KEY.to_owned())
            .await
            .unwrap()
            .status
            .is_connected());
        operation::give_server_reader(&app.state::<crate::server::ServerHost>(), &host).await;
    });
}

/// The Runtime of the server's terminal reads through its embedded core
/// (§7.1 の 1): no `runtime_hub_connect` (the window never reached the
/// Hub), values of the server's one Hub subscription, tied to the Hub.
#[test]
fn runtime_reads_through_the_embedded_server() {
    let hub = tauri::async_runtime::block_on(MockHub::start());
    let dir = crate::mode_tests::TempDir::new();
    let (app, webview) = relay_runtime(&dir, None);
    give_reader(&app, &hub);
    let packets = read_packets(&app);
    assert_eq!(
        crate::mode_tests::invoke(
            &webview,
            "runtime_read_start",
            json!({"subscriptionId": "relay"})
        ),
        Ok(Value::Null)
    );
    let live = wait_packet(&packets, "live through the server", live_with_values);
    assert_eq!(live["subscriptionId"], "relay");
    let read_hub = &live["update"]["hub"];
    assert_eq!(read_hub["hubId"], HUB_ID, "{live}");
    assert!(read_hub["instanceId"]
        .as_str()
        .is_some_and(|id| !id.is_empty()));
    assert!(read_hub["generation"].as_u64().is_some_and(|g| g >= 1));
    assert_eq!(
        live["update"]["slots"]["slots"][1]["reading"]["value"]["value"],
        false
    );
    assert!(!live.to_string().contains(KEY));
    // The write check reads the catalog revision the relay resolved against.
    assert_eq!(app.state::<NativeHost>().read_revision.get(), Some(3));

    tauri::async_runtime::block_on(app.state::<crate::server::ServerHost>().stop());
    let lost = wait_packet(&packets, "the server stopped", |packet| {
        packet["update"]["text"]["connection"] != "live"
    });
    assert_eq!(
        lost["update"]["text"]["readings"][NUMBER]["state"],
        "disconnected"
    );
    assert_eq!(lost["update"]["hub"], Value::Null);
}

/// A shared terminal keeps no Hub record and reads through the server's
/// terminal (§7.1 の 2): before it is registered the frames say why.
#[test]
fn a_shared_runtime_reads_without_a_hub_record() {
    let hub = tauri::async_runtime::block_on(MockHub::start());
    let a_dir = crate::mode_tests::TempDir::new();
    let (a_app, a) = crate::mode_tests::app(&a_dir, crate::app_mode::AppMode::Editor, "editor");
    give_reader(&a_app, &hub);
    let a_status = crate::mode_tests::invoke(&a, "server_status", json!({})).unwrap();
    let url = a_status["server"]["listen"][0].as_str().unwrap().to_owned();
    let service_id = a_status["server"]["serviceId"].as_str().unwrap().to_owned();

    let shared = |dir: &crate::mode_tests::TempDir| {
        scada_server::save_connection_setting(
            &dir.0,
            &scada_server::ConnectionSetting::Shared {
                url: url.clone(),
                service_id: service_id.parse().unwrap(),
                certificate_fingerprint: None,
                terminal_id: None,
            },
        )
        .unwrap();
    };

    // Not registered: the frames say why.
    let unregistered_dir = crate::mode_tests::TempDir::new();
    shared(&unregistered_dir);
    let (c_app, c) = relay_runtime(&unregistered_dir, None);
    assert!(c_app
        .state::<NativeHost>()
        .bootstrap
        .record()
        .unwrap()
        .is_none());
    let packets = read_packets(&c_app);
    assert_eq!(
        crate::mode_tests::invoke(&c, "runtime_read_start", json!({"subscriptionId": "c"})),
        Ok(Value::Null)
    );
    let refused = wait_packet(&packets, "not registered yet", |packet| {
        packet["update"]["text"]["lastError"] == "not_registered"
    });
    assert_eq!(
        refused["update"]["text"]["readings"][NUMBER]["state"],
        "disconnected"
    );
    tauri::async_runtime::block_on(c_app.state::<crate::server::ServerHost>().stop());

    // Registered by a pairing (段階 3): started with its key, it reads live.
    let b_dir = crate::mode_tests::TempDir::new();
    shared(&b_dir);
    let keys = crate::mode_tests::paired_keys(&a_app, "B");
    let (b_app, b) = relay_runtime(&b_dir, Some(keys));
    assert!(b_app
        .state::<NativeHost>()
        .bootstrap
        .record()
        .unwrap()
        .is_none());
    let packets = read_packets(&b_app);
    assert_eq!(
        crate::mode_tests::invoke(&b, "runtime_read_start", json!({"subscriptionId": "b"})),
        Ok(Value::Null)
    );
    let live = wait_packet(&packets, "live through the shared server", live_with_values);
    assert_eq!(live["update"]["hub"]["hubId"], HUB_ID);

    tauri::async_runtime::block_on(b_app.state::<crate::server::ServerHost>().stop());
    tauri::async_runtime::block_on(a_app.state::<crate::server::ServerHost>().stop());
}

// ---- The Hub applied to the server, and the switch on the screen (#516) ----

const HUB_B: &str = "1c8d5fa0-2e3b-4d4c-9f60-7b8c9d0e1f2a";

/// The next message of the server's values subscription, as JSON; `None`
/// once `until` has passed.
fn next_value_message(
    values: &mut scada_server::TerminalValues,
    until: std::time::Instant,
) -> Option<Value> {
    let left = until.saturating_duration_since(std::time::Instant::now());
    let message = tauri::async_runtime::block_on(async {
        timeout(left, scada_server::ValueStream::next_message(values)).await
    })
    .ok()?
    .unwrap()
    .unwrap();
    Some(serde_json::to_value(message).unwrap())
}

/// Trying another Hub in Editor does not change where the shared terminals
/// read (§7.1 の 5, #516 owner): the server keeps reading the Hub applied
/// to it (A), though the saved record is now B's, until the record is
/// applied again (the next start or Runtime's Hub connection).
#[test]
fn trying_another_hub_in_editor_keeps_the_server_on_the_applied_hub() {
    let a = tauri::async_runtime::block_on(MockHub::start_as(HUB_ID, 0.0));
    let b = tauri::async_runtime::block_on(MockHub::start_as(HUB_B, 42.0));
    let dir = crate::mode_tests::TempDir::new();
    let (app, webview) = crate::mode_tests::app(&dir, crate::app_mode::AppMode::Editor, "editor");
    give_reader(&app, &a);
    let server = app.state::<crate::server::ServerHost>();
    let mut values = tauri::async_runtime::block_on(async {
        let mut values = server.client().await.unwrap().values().await.unwrap();
        scada_server::ValueStream::want(&mut values, vec![BOOL.into(), NUMBER.into()])
            .await
            .unwrap();
        values
    });
    let until = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        let message = next_value_message(&mut values, until).expect("A's values");
        if message["type"] == "snapshot"
            && message["hubId"] == HUB_ID
            && message["values"]["values"][0]["v"] == 0.0
        {
            break;
        }
    }

    // Editor tries B: the record and the key saved are B's now.
    let host = app.state::<NativeHost>();
    tauri::async_runtime::block_on(host.bootstrap.adopt_manual_key(&b.url, KEY.to_owned()))
        .unwrap();
    let tried = change_hub(&webview, &b.url);
    let connected = tauri::async_runtime::block_on(host.bootstrap.status()).unwrap();
    assert!(connected.is_connected(), "{connected:?}");
    assert_eq!(tried, Ok(serde_json::to_value(connected).unwrap()));
    assert_eq!(host.bootstrap.record().unwrap().unwrap().endpoint, b.url);

    // The shared terminals still get A's values only.
    let until = std::time::Instant::now() + Duration::from_secs(5);
    while let Some(message) = next_value_message(&mut values, until) {
        let text = message.to_string();
        assert!(!text.contains(HUB_B), "B reached the terminals: {text}");
        assert!(
            !text.contains("42"),
            "B's value reached the terminals: {text}"
        );
    }
    let status = crate::mode_tests::invoke(&webview, "server_status", json!({})).unwrap();
    assert_eq!(status["server"]["hub"]["hubId"], HUB_ID, "{status}");

    drop(values);
    tauri::async_runtime::block_on(server.stop());
}

/// The write key of the server's terminal in these tests (PR-E1): another
/// secret than the read key.
const WRITE_KEY: &str = "e1-test-only-write-key";

/// The server's status once its Hub link is `connected` to `hub_id`.
fn connected_to(webview: &tauri::WebviewWindow<tauri::test::MockRuntime>, hub_id: &str) -> Value {
    let until = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        let status = crate::mode_tests::invoke(webview, "server_status", json!({})).unwrap();
        let server = &status["server"];
        if server["hub"]["state"] == "connected" && server["hub"]["hubId"] == hub_id {
            return server.clone();
        }
        assert!(
            std::time::Instant::now() < until,
            "not connected to {hub_id}: {status}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A write the embedded server relays, confirmed on what `seen` (the
/// server's status) shows (§7.1 の 7).
fn relay_write(
    server: &crate::server::ServerHost,
    seen: &Value,
    id: &str,
) -> Result<scada_server::WriteResult, scada_server::ServerError> {
    let request = scada_server::WriteRequest {
        project_id: "project-1".into(),
        project_digest: "sha256:0".into(),
        equipment_id: "e1".into(),
        target: NUMBER.into(),
        value: scada_server::WriteValue::Num(1.5),
        correlation_id: id.into(),
        user: "山田".into(),
        instance_id: seen["instanceId"].as_str().unwrap().parse().unwrap(),
        hub_id: seen["hub"]["hubId"].as_str().unwrap().into(),
        hub_generation: seen["hub"]["generation"].as_u64().unwrap(),
    };
    tauri::async_runtime::block_on(async { server.client().await?.write(&request).await })
}

/// PR-E1 (§7.1 の 5): an Editor's server relays the shared terminals'
/// writes with the record applied to it, and trying another Hub in Editor
/// does not move them: the writes keep going to the applied Hub (A) with
/// the key registered for it, though the saved record is B's now. Applied
/// again (the next start or Runtime's Hub connection), the key registered
/// for A is no writer for B: nothing is sent to either Hub.
#[test]
fn an_editor_server_relays_writes_to_the_applied_hub_only() {
    let a = tauri::async_runtime::block_on(MockHub::start_as(HUB_ID, 0.0));
    let b = tauri::async_runtime::block_on(MockHub::start_as(HUB_B, 42.0));
    let dir = crate::mode_tests::TempDir::new();
    let (app, webview) = crate::mode_tests::app(&dir, crate::app_mode::AppMode::Editor, "editor");
    let host = app.state::<NativeHost>();
    let operations = app.state::<operation::OperationState>();
    let server = app.state::<crate::server::ServerHost>();
    // A's record, and a write key registered for A (in Runtime before).
    tauri::async_runtime::block_on(host.bootstrap.adopt_manual_key(&a.url, KEY.to_owned()))
        .unwrap();
    let log = operations.log().expect("an Editor opens the record");
    tauri::async_runtime::block_on(scada_host::operation_key::register(
        operations.keys_for_test().as_ref(),
        &log,
        WRITE_KEY,
        Some(&a.url),
        1,
    ))
    .unwrap();
    // The start applies the record: the reader and the writer go to A.
    tauri::async_runtime::block_on(operation::apply_hub_record(&operations, &server, &host));
    let seen = connected_to(&webview, HUB_ID);
    assert_eq!(seen["writer"], "ready", "{seen}");
    let written = relay_write(&server, &seen, "e1-1").expect("relayed in an Editor");
    assert_eq!(written.outcome, scada_server::RelayOutcome::Accepted);
    assert_eq!(written.audit_id, Some(42));
    let writes = a.writes();
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert!(writes[0].0.starts_with("/api/v1/values/"), "{writes:?}");
    assert_eq!(writes[0].1, WRITE_KEY);

    // Editor tries B: the record and the key saved are B's now.
    tauri::async_runtime::block_on(host.bootstrap.adopt_manual_key(&b.url, KEY.to_owned()))
        .unwrap();
    change_hub(&webview, &b.url).unwrap();
    assert_eq!(host.bootstrap.record().unwrap().unwrap().endpoint, b.url);
    // The writes still go to A, confirmed on A.
    let still = connected_to(&webview, HUB_ID);
    assert_eq!(still["writer"], "ready", "{still}");
    let written = relay_write(&server, &still, "e1-2").expect("still to A");
    assert_eq!(written.outcome, scada_server::RelayOutcome::Accepted);
    assert_eq!(a.writes().len(), 2);
    assert!(b.writes().is_empty(), "B got a write");

    // Applied again: B is read, but the key is A's: no writer, nothing sent.
    tauri::async_runtime::block_on(operation::apply_hub_record(&operations, &server, &host));
    let now = connected_to(&webview, HUB_B);
    assert_eq!(now["writer"], "no_writer", "{now}");
    let refused = relay_write(&server, &now, "e1-3").unwrap_err();
    assert_eq!(refused.code, scada_server::ErrorCode::HubUnavailable);
    assert_eq!(a.writes().len(), 2);
    assert!(b.writes().is_empty(), "B got a write");

    tauri::async_runtime::block_on(server.stop());
}

/// #520 owner: while an application is half done (the reader shows the new
/// Hub, the writer not given yet) the old Hub's writer is not `ready` beside
/// it, and a write is refused without reaching either Hub.
#[test]
fn a_write_is_refused_while_the_applied_hub_is_switching() {
    let a = tauri::async_runtime::block_on(MockHub::start_as(HUB_ID, 0.0));
    let b = tauri::async_runtime::block_on(MockHub::start_as(HUB_B, 42.0));
    let dir = crate::mode_tests::TempDir::new();
    let (app, webview) = crate::mode_tests::app(&dir, crate::app_mode::AppMode::Editor, "editor");
    let host = app.state::<NativeHost>();
    let operations = app.state::<operation::OperationState>();
    let server = app.state::<crate::server::ServerHost>();
    tauri::async_runtime::block_on(host.bootstrap.adopt_manual_key(&a.url, KEY.to_owned()))
        .unwrap();
    let log = operations.log().expect("an Editor opens the record");
    tauri::async_runtime::block_on(scada_host::operation_key::register(
        operations.keys_for_test().as_ref(),
        &log,
        WRITE_KEY,
        Some(&a.url),
        1,
    ))
    .unwrap();
    tauri::async_runtime::block_on(operation::apply_hub_record(&operations, &server, &host));
    assert_eq!(connected_to(&webview, HUB_ID)["writer"], "ready");
    // The key is registered for B too (the same endpoint as the next record).
    tauri::async_runtime::block_on(scada_host::operation_key::register(
        operations.keys_for_test().as_ref(),
        &log,
        WRITE_KEY,
        Some(&b.url),
        2,
    ))
    .unwrap();
    tauri::async_runtime::block_on(host.bootstrap.adopt_manual_key(&b.url, KEY.to_owned()))
        .unwrap();

    let (swapped_tx, swapped) = std::sync::mpsc::channel::<()>();
    let (go, go_rx) = tokio::sync::oneshot::channel::<()>();
    std::thread::scope(|scope| {
        let apply = scope.spawn(|| {
            tauri::async_runtime::block_on(operation::apply_hub_record_between(
                &operations,
                &server,
                &host,
                async move {
                    swapped_tx.send(()).unwrap();
                    let _ = go_rx.await;
                },
            ));
        });
        swapped.recv_timeout(Duration::from_secs(30)).unwrap();
        // Half done: B is read, the writer is not given.
        let seen = connected_to(&webview, HUB_B);
        assert_eq!(seen["writer"], "no_writer", "{seen}");
        let refused = relay_write(&server, &seen, "e1-mid").unwrap_err();
        assert_eq!(refused.code, scada_server::ErrorCode::HubUnavailable);
        assert!(a.writes().is_empty(), "A got a write");
        assert!(b.writes().is_empty(), "B got a write");
        go.send(()).unwrap();
        apply.join().unwrap();
    });
    // Done: both are B's, and a write goes to B.
    let seen = connected_to(&webview, HUB_B);
    assert_eq!(seen["writer"], "ready", "{seen}");
    let written = relay_write(&server, &seen, "e1-done").expect("relayed to B");
    assert_eq!(written.outcome, scada_server::RelayOutcome::Accepted);
    assert_eq!(b.writes().len(), 1);
    assert!(a.writes().is_empty(), "A got a write");

    tauri::async_runtime::block_on(server.stop());
}

/// PR-E2 (§7.1 の 5「E2 で決めたこと」): Editor applies the saved record to
/// operation on request. Saving B's record (a Hub try) leaves the server on
/// A; `server_hub_apply` moves its reader and its writer to B at once. The
/// key registered for A gives no writer for B (`no_writer`, nothing sent);
/// once a key is registered for B, the next application writes to B.
#[test]
fn an_editor_applies_the_saved_hub_on_request() {
    let a = tauri::async_runtime::block_on(MockHub::start_as(HUB_ID, 0.0));
    let b = tauri::async_runtime::block_on(MockHub::start_as(HUB_B, 42.0));
    let dir = crate::mode_tests::TempDir::new();
    let (app, webview) = crate::mode_tests::app(&dir, crate::app_mode::AppMode::Editor, "editor");
    let host = app.state::<NativeHost>();
    let operations = app.state::<operation::OperationState>();
    let server = app.state::<crate::server::ServerHost>();
    tauri::async_runtime::block_on(host.bootstrap.adopt_manual_key(&a.url, KEY.to_owned()))
        .unwrap();
    let log = operations.log().expect("an Editor opens the record");
    tauri::async_runtime::block_on(scada_host::operation_key::register(
        operations.keys_for_test().as_ref(),
        &log,
        WRITE_KEY,
        Some(&a.url),
        1,
    ))
    .unwrap();
    tauri::async_runtime::block_on(operation::apply_hub_record(&operations, &server, &host));
    assert_eq!(connected_to(&webview, HUB_ID)["writer"], "ready");
    let shown = |what: &str| {
        crate::mode_tests::invoke(&webview, "server_hub_applied", json!({}))
            .unwrap_or_else(|error| panic!("{what}: {error}"))
    };
    let view = |what: &str| without_token(&shown(what));
    assert_eq!(
        view("applied A"),
        json!({"appliedEndpoint": a.url, "savedEndpoint": a.url, "writeKeyEndpoint": a.url, "savedMatchesApplied": true})
    );

    // Editor tries B: saved, not applied. The server stays on A.
    tauri::async_runtime::block_on(host.bootstrap.adopt_manual_key(&b.url, KEY.to_owned()))
        .unwrap();
    change_hub(&webview, &b.url).unwrap();
    assert_eq!(
        view("saved B"),
        json!({"appliedEndpoint": a.url, "savedEndpoint": b.url, "writeKeyEndpoint": a.url, "savedMatchesApplied": false})
    );
    let still = connected_to(&webview, HUB_ID);
    assert_eq!(still["writer"], "ready", "{still}");

    // The window shows B (stamp taken), then a Hub is tried again and a
    // record saved in between: the application with the shown stamp is
    // refused, and the reader and the writer stay on A (#521 Codex).
    let shown_b = token(&shown("shown B"));
    assert!(
        !shown_b.contains(KEY) && !shown_b.contains(&b.url),
        "{shown_b}"
    );
    tauri::async_runtime::block_on(
        host.bootstrap
            .adopt_manual_key(&b.url, ROTATED_KEY.to_owned()),
    )
    .unwrap();
    assert_eq!(
        apply(&webview, &shown_b),
        Err(json!("saved_hub_changed")),
        "an older stamp must not apply"
    );
    let kept = connected_to(&webview, HUB_ID);
    assert_eq!(kept["writer"], "ready", "{kept}");
    assert_eq!(server.applied().unwrap().endpoint(), a.url);
    assert_ne!(token(&shown("saved B again")), shown_b);

    // Applied on request with the current stamp: B is read, and A's key is
    // no writer for B.
    let applied = apply(&webview, &token(&shown("saved B again")));
    assert_eq!(
        applied.as_ref().map(without_token),
        Ok(
            json!({"appliedEndpoint": b.url, "savedEndpoint": b.url, "writeKeyEndpoint": a.url, "savedMatchesApplied": true})
        )
    );
    assert!(!applied.unwrap().to_string().contains(ROTATED_KEY));
    let now = connected_to(&webview, HUB_B);
    assert_eq!(now["writer"], "no_writer", "{now}");
    let refused = relay_write(&server, &now, "e2-1").unwrap_err();
    assert_eq!(refused.code, scada_server::ErrorCode::HubUnavailable);
    assert!(a.writes().is_empty(), "A got a write");
    assert!(b.writes().is_empty(), "B got a write");

    // A key registered for B, applied again: the writes go to B.
    tauri::async_runtime::block_on(scada_host::operation_key::register(
        operations.keys_for_test().as_ref(),
        &log,
        WRITE_KEY,
        Some(&b.url),
        2,
    ))
    .unwrap();
    apply(&webview, &token(&shown("registered B"))).unwrap();
    let ready = connected_to(&webview, HUB_B);
    assert_eq!(ready["writer"], "ready", "{ready}");
    let written = relay_write(&server, &ready, "e2-2").expect("relayed to B");
    assert_eq!(written.outcome, scada_server::RelayOutcome::Accepted);
    let writes = b.writes();
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert_eq!(writes[0].1, WRITE_KEY);
    assert!(a.writes().is_empty(), "A got a write");

    tauri::async_runtime::block_on(server.stop());
}

/// In operation, changing the Hub needs a logged-in Admin: a refused call
/// changes neither the saved record nor what the server uses, and a
/// connection with the saved Hub still needs no login.
#[test]
fn changing_the_hub_needs_an_admin_in_operation() {
    const PASSWORD: &str = "Passw0rd!Passw0rd";
    let a = tauri::async_runtime::block_on(MockHub::start_as(HUB_ID, 0.0));
    let b = tauri::async_runtime::block_on(MockHub::start_as(HUB_B, 42.0));
    let dir = crate::mode_tests::TempDir::new();
    let (app, webview) = crate::mode_tests::app(&dir, crate::app_mode::AppMode::Editor, "editor");
    let host = app.state::<NativeHost>();
    let operations = app.state::<operation::OperationState>();
    let server = app.state::<crate::server::ServerHost>();
    let connect = |endpoint: &str, explicit: bool| {
        if explicit {
            change_hub(&webview, endpoint)
        } else {
            crate::mode_tests::invoke(&webview, "hub_connect", json!({"endpoint": endpoint}))
        }
    };
    tauri::async_runtime::block_on(host.bootstrap.adopt_manual_key(&a.url, KEY.to_owned()))
        .unwrap();
    // Initial setup: login-free.
    connect(&a.url, true).unwrap();
    tauri::async_runtime::block_on(operation::apply_hub_record(&operations, &server, &host));
    // B is saved and not applied, so there is something to apply.
    tauri::async_runtime::block_on(host.bootstrap.adopt_manual_key(&b.url, KEY.to_owned()))
        .unwrap();
    let stamp =
        token(&crate::mode_tests::invoke(&webview, "server_hub_applied", json!({})).unwrap());

    let auth = app.state::<crate::auth::AuthState>();
    let desktop = auth.get().unwrap();
    tauri::async_runtime::block_on(async {
        for (name, role) in [
            ("chief", scada_host::auth::Role::Admin),
            ("second", scada_host::auth::Role::Admin),
            ("viewer", scada_host::auth::Role::Viewer),
        ] {
            desktop
                .users_create(name, PASSWORD, name, role)
                .await
                .unwrap();
        }
        desktop
            .transition_to_operational("chief", PASSWORD)
            .await
            .unwrap();
        desktop.logout().await.unwrap();
    });
    let unchanged = |who: &str| {
        let saved = host.bootstrap.record().unwrap().unwrap();
        assert_eq!(saved.endpoint, b.url, "{who}");
        assert_eq!(server.applied().unwrap().endpoint(), a.url, "{who}");
    };
    // The saved Hub is connected without a login; the read goes on through
    // the refusals that follow.
    assert_eq!(connect(&a.url, false).unwrap()["state"], "connected");
    unchanged("the saved Hub, not the endpoint given");
    for (who, reason) in [("nobody", "unauthorized"), ("viewer", "forbidden")] {
        if who == "viewer" {
            let login = tauri::async_runtime::block_on(desktop.login(who, PASSWORD)).unwrap();
            assert!(login.success);
        }
        assert_eq!(connect(&a.url, true), Err(json!(reason)), "{who}");
        assert_eq!(apply(&webview, &stamp), Err(json!(reason)), "{who}");
        unchanged(who);
        assert!(
            tauri::async_runtime::block_on(host.active.lock()).connected,
            "a refusal leaves the connection: {who}"
        );
    }
    // Auth that did not start refuses too.
    assert_eq!(
        tauri::async_runtime::block_on(crate::settings_admin::SettingsAdmin::hub(
            &crate::auth::AuthState::unavailable("test")
        ))
        .map(|_| ()),
        Err("auth_unavailable".to_owned())
    );
    tauri::async_runtime::block_on(desktop.login("chief", PASSWORD)).unwrap();
    // One press of the window is the check and the connection: a permit of
    // the Admin before, of another endpoint or none at all changes nothing
    // (#584 review).
    let check = |endpoint: &str| {
        crate::mode_tests::invoke(&webview, "hub_change_check", json!({"endpoint": endpoint}))
            .unwrap()
    };
    let before = check(&a.url);
    let key = host.bootstrap.stored_credential().unwrap();
    tauri::async_runtime::block_on(async {
        desktop.logout().await.unwrap();
        assert!(desktop.login("second", PASSWORD).await.unwrap().success);
    });
    let elsewhere = check(&b.url);
    for (what, permit) in [
        ("the Admin before", before),
        ("another endpoint", elsewhere),
        ("none", Value::Null),
    ] {
        assert_eq!(
            connect_permitted(&webview, &a.url, &permit),
            Err(json!("auth_changed")),
            "{what}"
        );
        unchanged(what);
        assert_eq!(host.bootstrap.stored_credential().unwrap(), key, "{what}");
        assert!(
            tauri::async_runtime::block_on(host.active.lock()).connected,
            "{what}"
        );
    }
    connect(&b.url, true).unwrap();
    let stamp =
        token(&crate::mode_tests::invoke(&webview, "server_hub_applied", json!({})).unwrap());
    apply(&webview, &stamp).unwrap();
    assert_eq!(server.applied().unwrap().endpoint(), b.url);

    tauri::async_runtime::block_on(server.stop());
}

/// #584 review: an explicit connection to an endpoint where nothing answers
/// is refused before anything is touched: the read there is delivers on, and
/// the record, the key and the connection stay.
#[test]
fn a_hub_that_does_not_answer_leaves_the_read_going() {
    let a = tauri::async_runtime::block_on(MockHub::start_as(HUB_ID, 0.0));
    let listener = tauri::async_runtime::block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let closed = format!("http://{}", listener.local_addr().unwrap());
    let dir = crate::mode_tests::TempDir::new();
    let (app, webview) = crate::mode_tests::app(&dir, crate::app_mode::AppMode::Editor, "editor");
    let host = app.state::<NativeHost>();
    tauri::async_runtime::block_on(host.bootstrap.adopt_manual_key(&a.url, KEY.to_owned()))
        .unwrap();
    crate::mode_tests::invoke(&webview, "hub_connect", json!({"endpoint": a.url})).unwrap();
    let key = host.bootstrap.stored_credential().unwrap();
    // A pump that only waits stands for the read of the window.
    tauri::async_runtime::block_on(async {
        let mut active = host.active.lock().await;
        active.owner = Some("read-1".to_owned());
        active.pump = Some(tokio::spawn(std::future::pending::<()>()));
    });
    // It answers the check and is gone by the connection.
    let permit =
        crate::mode_tests::invoke(&webview, "hub_change_check", json!({"endpoint": closed}))
            .unwrap();
    drop(listener);
    for (command, args) in [
        ("hub_change_check", json!({"endpoint": closed})),
        (
            "hub_connect",
            json!({"endpoint": closed, "explicitReconnect": true, "changePermit": permit}),
        ),
    ] {
        assert_eq!(
            crate::mode_tests::invoke(&webview, command, args),
            Err(json!("hub_no_answer")),
            "{command}"
        );
        let active = tauri::async_runtime::block_on(host.active.lock());
        assert!(active.connected, "{command}");
        assert_eq!(active.owner.as_deref(), Some("read-1"), "{command}");
        assert!(
            active.pump.as_ref().is_some_and(|p| !p.is_finished()),
            "{command}"
        );
        drop(active);
        assert_eq!(host.bootstrap.record().unwrap().unwrap().endpoint, a.url);
        assert_eq!(host.bootstrap.stored_credential().unwrap(), key);
    }
    // The check alone changes nothing for a Hub that answers either.
    crate::mode_tests::invoke(&webview, "hub_change_check", json!({"endpoint": a.url})).unwrap();
    assert!(tauri::async_runtime::block_on(host.active.lock())
        .pump
        .is_some());
}

/// #584 review: the Admin is checked after the waits for the other locks
/// and held until the Hub is changed. A change that waits while the Admin
/// logs out or is demoted is refused and changes nothing; one that waits
/// while the Admin stays goes through (the control of the same path).
#[test]
fn a_hub_change_waiting_while_the_admin_loses_the_right_changes_nothing() {
    const PASSWORD: &str = "Passw0rd!Passw0rd";
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Meanwhile {
        Nothing,
        Logout,
        Demotion,
        /// Another Admin signs in: the first one's change is not made with
        /// the second one's session.
        Handover,
    }
    let a = tauri::async_runtime::block_on(MockHub::start_as(HUB_ID, 0.0));
    let b = tauri::async_runtime::block_on(MockHub::start_as(HUB_B, 42.0));
    for meanwhile in [
        Meanwhile::Logout,
        Meanwhile::Demotion,
        Meanwhile::Handover,
        Meanwhile::Nothing,
    ] {
        let dir = crate::mode_tests::TempDir::new();
        let (app, webview) =
            crate::mode_tests::app(&dir, crate::app_mode::AppMode::Editor, "editor");
        let host = app.state::<NativeHost>();
        let operations = app.state::<operation::OperationState>();
        let server = app.state::<crate::server::ServerHost>();
        let auth = app.state::<crate::auth::AuthState>();
        let desktop = auth.get().unwrap();
        // A is applied, B is saved and connected; the Admin is signed in.
        let chief = tauri::async_runtime::block_on(async {
            host.bootstrap
                .adopt_manual_key(&a.url, KEY.to_owned())
                .await
                .unwrap();
            operation::apply_hub_record(&operations, &server, &host).await;
            let chief = desktop
                .users_create("chief", PASSWORD, "chief", scada_host::auth::Role::Admin)
                .await
                .unwrap();
            // Another Admin, so that the first may be demoted.
            desktop
                .users_create("other", PASSWORD, "other", scada_host::auth::Role::Admin)
                .await
                .unwrap();
            desktop
                .transition_to_operational("chief", PASSWORD)
                .await
                .unwrap();
            host.bootstrap
                .adopt_manual_key(&b.url, KEY.to_owned())
                .await
                .unwrap();
            chief
        });
        crate::mode_tests::invoke(&webview, "hub_connect", json!({"endpoint": b.url})).unwrap();
        let stamp =
            token(&crate::mode_tests::invoke(&webview, "server_hub_applied", json!({})).unwrap());
        let key_before = host.bootstrap.stored_credential().unwrap();

        // Both changes pass the early check and wait for their locks.
        let held_alarm = tauri::async_runtime::block_on(host.alarm_operation.lock());
        let held_keys = tauri::async_runtime::block_on(operations.hold_key_lock_for_test());
        let (connected, applied) = std::thread::scope(|scope| {
            let connecting = scope.spawn(|| change_hub(&webview, &a.url));
            let applying = scope.spawn(|| apply(&webview, &stamp));
            std::thread::sleep(Duration::from_millis(500));
            tauri::async_runtime::block_on(async {
                match meanwhile {
                    Meanwhile::Nothing => {}
                    Meanwhile::Logout => {
                        desktop.logout().await.unwrap();
                    }
                    Meanwhile::Handover => {
                        desktop.logout().await.unwrap();
                        assert!(desktop.login("other", PASSWORD).await.unwrap().success);
                    }
                    Meanwhile::Demotion => {
                        desktop
                            .users_update(chief.id, "chief", scada_host::auth::Role::Viewer, None)
                            .await
                            .unwrap();
                    }
                }
            });
            // The application first: the connection saves another record.
            drop(held_keys);
            let applied = applying.join().unwrap();
            drop(held_alarm);
            (connecting.join().unwrap(), applied)
        });
        let saved = host.bootstrap.record().unwrap().unwrap().endpoint;
        if meanwhile == Meanwhile::Nothing {
            applied.unwrap();
            connected.unwrap();
            assert_eq!(server.applied().unwrap().endpoint(), b.url);
            assert_eq!(saved, a.url);
        } else {
            for refused in [connected, applied] {
                let reason = refused.unwrap_err();
                let expected: &[&str] = match meanwhile {
                    Meanwhile::Handover => &["auth_changed"],
                    _ => &["unauthorized", "forbidden"],
                };
                assert!(
                    expected.iter().any(|code| reason == json!(code)),
                    "{meanwhile:?}: {reason}"
                );
            }
            assert_eq!(server.applied().unwrap().endpoint(), a.url, "{meanwhile:?}");
            assert_eq!(saved, b.url, "{meanwhile:?}");
            assert_eq!(host.bootstrap.stored_credential().unwrap(), key_before);
            assert!(
                tauri::async_runtime::block_on(host.active.lock()).connected,
                "{meanwhile:?}"
            );
        }
        tauri::async_runtime::block_on(server.stop());
    }
}

/// PR-E2 (#521 Codex): a read key issued again for the same endpoint is a
/// difference too, in both directions (a key missing at the capture, a key
/// changed), and the key itself never leaves Rust.
#[test]
fn a_read_key_issued_again_for_the_same_endpoint_is_a_difference() {
    let a = tauri::async_runtime::block_on(MockHub::start_as(HUB_ID, 0.0));
    let dir = crate::mode_tests::TempDir::new();
    let (app, webview) = crate::mode_tests::app(&dir, crate::app_mode::AppMode::Editor, "editor");
    let host = app.state::<NativeHost>();
    let operations = app.state::<operation::OperationState>();
    let server = app.state::<crate::server::ServerHost>();
    let view = || crate::mode_tests::invoke(&webview, "server_hub_applied", json!({})).unwrap();
    tauri::async_runtime::block_on(host.bootstrap.adopt_manual_key(&a.url, KEY.to_owned()))
        .unwrap();
    // The key is lost before the application: the copy has no key.
    let account = host.bootstrap.record().unwrap().unwrap().keyring_account;
    host.read_keys.delete(&account).unwrap();
    tauri::async_runtime::block_on(operation::apply_hub_record(&operations, &server, &host));
    assert_eq!(view()["savedMatchesApplied"], json!(true));

    // The same endpoint gets a key (as `hub_connect` issues it): different.
    tauri::async_runtime::block_on(host.bootstrap.adopt_manual_key(&a.url, KEY.to_owned()))
        .unwrap();
    let after = view();
    assert_eq!(after["appliedEndpoint"], after["savedEndpoint"]);
    assert_eq!(after["savedMatchesApplied"], json!(false));
    let text = after.to_string();
    assert!(!text.contains(KEY) && !text.contains(ROTATED_KEY), "{text}");
    let applied = apply(&webview, &token(&after)).unwrap();
    assert_eq!(applied["savedMatchesApplied"], json!(true));
    assert!(!applied.to_string().contains(KEY));

    // A key changed under the same endpoint: different, then the same.
    tauri::async_runtime::block_on(
        host.bootstrap
            .adopt_manual_key(&a.url, ROTATED_KEY.to_owned()),
    )
    .unwrap();
    let changed = view();
    assert_eq!(changed["savedMatchesApplied"], json!(false));
    let applied = apply(&webview, &token(&changed)).unwrap();
    assert_eq!(applied["savedMatchesApplied"], json!(true));
    assert!(!applied.to_string().contains(ROTATED_KEY));

    tauri::async_runtime::block_on(server.stop());
}

/// PR-E2: with no saved record the application is refused and the server
/// keeps the Hub applied before; a terminal that runs no server applies
/// nothing.
#[test]
fn the_hub_application_needs_a_saved_record_and_a_server() {
    let a = tauri::async_runtime::block_on(MockHub::start_as(HUB_ID, 0.0));
    let dir = crate::mode_tests::TempDir::new();
    let (app, webview) = crate::mode_tests::app(&dir, crate::app_mode::AppMode::Editor, "editor");
    let host = app.state::<NativeHost>();
    let operations = app.state::<operation::OperationState>();
    let server = app.state::<crate::server::ServerHost>();
    assert_eq!(apply(&webview, "x"), Err(json!("no_saved_hub")));
    assert!(server.applied().is_none());

    give_reader(&app, &a);
    connected_to(&webview, HUB_ID);
    // The record is forgotten: the application is refused, A is kept.
    host.bootstrap.disconnect().unwrap();
    assert_eq!(apply(&webview, "x"), Err(json!("no_saved_hub")));
    assert_eq!(server.applied().unwrap().endpoint(), a.url);
    connected_to(&webview, HUB_ID);

    // No server: nothing applied.
    let none = no_server();
    tauri::async_runtime::block_on(host.bootstrap.adopt_manual_key(&a.url, KEY.to_owned()))
        .unwrap();
    assert_eq!(
        tauri::async_runtime::block_on(async {
            let auth = app.state::<crate::auth::AuthState>();
            let admin = crate::settings_admin::SettingsAdmin::hub(&auth).await?;
            crate::hub_apply::apply_saved(&admin, &none, &host, &operations, "x").await
        }),
        Err("no_server".to_owned())
    );
    assert!(none.applied().is_none());

    tauri::async_runtime::block_on(server.stop());
}

/// The values subscription of a test: the messages it is fed.
struct FedRelay(std::sync::Mutex<Option<mpsc::UnboundedReceiver<RelayMessage>>>);

impl RelayOpen for FedRelay {
    fn open(&self) -> RelayFuture<'_, Result<Box<dyn RelayStream>, String>> {
        let fed = self.0.lock().unwrap().take();
        Box::pin(async move {
            fed.map(|fed| Box::new(FedStream(fed)) as Box<dyn RelayStream>)
                .ok_or_else(|| "unreachable".to_owned())
        })
    }
}

struct FedStream(mpsc::UnboundedReceiver<RelayMessage>);

impl RelayStream for FedStream {
    fn want(&mut self, _: Vec<String>) -> RelayFuture<'_, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }

    fn next(&mut self) -> RelayFuture<'_, Result<Option<RelayMessage>, String>> {
        Box::pin(async move { Ok(self.0.recv().await) })
    }
}

/// A whole server snapshot, in one part, of `hub_id` and `generation`.
fn whole_snapshot(hub_id: &str, generation: u64, number: f64) -> RelayMessage {
    RelayMessage::Snapshot(Box::new(RelaySnapshot {
        instance_id: "instance-a".into(),
        hub_id: Some(hub_id.into()),
        hub_generation: generation,
        snapshot_seq: generation,
        part: 0,
        parts: 1,
        link: "connected".into(),
        connection: Some("live".into()),
        last_error: None,
        catalog: Some(serde_json::from_value(catalog()).unwrap()),
        values: Some(
            serde_json::from_value(json!({
                "revision": 3, "run_id": 7, "collection_mode": "configured",
                "t": 100, "values": rows_of("good", 100, number)
            }))
            .unwrap(),
        ),
    }))
}

/// A new Hub's snapshot that comes in one message still reaches the screen
/// after a frame without values (#516 owner): the `watch` may keep only the
/// new values, so the emitting side puts the empty frame between.
#[test]
fn a_hub_switch_in_one_snapshot_emits_no_values_between() {
    let dir = crate::mode_tests::TempDir::new();
    let (app, _webview) = relay_runtime(&dir, None);
    let packets = read_packets(&app);
    let (feed, fed) = mpsc::unbounded_channel();
    let opener = Arc::new(FedRelay(std::sync::Mutex::new(Some(fed))));
    let startup = app.state::<runtime::StartupProject>();
    tauri::async_runtime::block_on(start_read(
        app.handle().clone(),
        &app.state::<NativeHost>(),
        ReadStart::Relay(startup.project().unwrap(), opener),
        "switch".into(),
    ))
    .unwrap();

    feed.send(whole_snapshot(HUB_ID, 1, 0.0)).unwrap();
    let old = wait_packet(&packets, "A's values", live_with_values);
    assert_eq!(old["update"]["hub"]["hubId"], HUB_ID);

    feed.send(whole_snapshot(HUB_B, 2, 42.0)).unwrap();
    let between = packets
        .recv_timeout(Duration::from_secs(30))
        .expect("a packet after A's values");
    assert_eq!(between["update"]["hub"], Value::Null, "{between}");
    assert_ne!(between["update"]["text"]["connection"], "live", "{between}");
    assert_eq!(
        between["update"]["text"]["readings"][NUMBER]["state"],
        "disconnected"
    );
    let new = packets
        .recv_timeout(Duration::from_secs(30))
        .expect("B's values");
    assert_eq!(new["update"]["hub"]["hubId"], HUB_B, "{new}");
    assert_eq!(
        new["update"]["text"]["readings"][NUMBER]["numericValue"],
        42.0
    );

    let host = app.state::<NativeHost>();
    tauri::async_runtime::block_on(async {
        let mut active = host.active.lock().await;
        stop_read(&host, &mut active).await;
    });
    drop(feed);
    tauri::async_runtime::block_on(app.state::<crate::server::ServerHost>().stop());
}
