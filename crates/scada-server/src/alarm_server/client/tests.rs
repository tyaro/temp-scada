//! The read-key client against a fake alarm server (axum, in the test)
//! that records every request it got.

use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message as WsMessage, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode as AxumStatus, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

use super::*;
use crate::alarm_server::wire::{ResyncReason, StreamMessage};
use crate::pairing_keys::tests::TempDir;
use crate::tls::ServerIdentity;

const KEY: &str = "al_secret_read_key_0123456789";

#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    path: String,
    query: Option<String>,
    auth: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Applied {
    #[default]
    Yes,
    No,
}

#[derive(Debug, Default)]
struct Script {
    /// The status of every keyed request (the upgrade included).
    refuse: Option<u16>,
    /// Text frames sent after the upgrade.
    frames: Vec<String>,
    /// The close code after the frames.
    close: Option<u16>,
    applied: Applied,
}

#[derive(Clone, Default)]
struct Fake(Arc<FakeInner>);

#[derive(Default)]
struct FakeInner {
    seen: Mutex<Vec<Seen>>,
    script: Mutex<Script>,
}

impl Fake {
    fn seen(&self) -> Vec<Seen> {
        self.0.seen.lock().unwrap().clone()
    }

    fn script(&self, f: impl FnOnce(&mut Script)) {
        f(&mut self.0.script.lock().unwrap());
    }

    fn record(&self, uri: &Uri, headers: &HeaderMap) {
        self.0.seen.lock().unwrap().push(Seen {
            path: uri.path().to_owned(),
            query: uri.query().map(str::to_owned),
            auth: headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned),
        });
    }

    fn refusal(&self) -> Option<Response> {
        let status = self.0.script.lock().unwrap().refuse?;
        let kind = if status == 401 {
            "unauthorized"
        } else {
            "forbidden"
        };
        Some(
            (
                AxumStatus::from_u16(status).unwrap(),
                Json(json!({ "kind": kind })),
            )
                .into_response(),
        )
    }

    fn router(&self) -> Router {
        Router::new()
            .route(STREAM_PATH, get(stream))
            .fallback(rest)
            .with_state(self.clone())
    }
}

fn engine() -> Value {
    json!({ "state": "running" })
}

fn snapshot_body() -> Value {
    json!({ "generation": 1, "session_id": "s1", "seq": 5, "version": 7,
            "hub_id": "hub-1", "engine": engine(), "applied": null, "conditions": [] })
}

fn not_found(kind: &str) -> Response {
    (
        AxumStatus::NOT_FOUND,
        Json(json!({ "kind": kind, "message": "fake" })),
    )
        .into_response()
}

async fn rest(State(fake): State<Fake>, uri: Uri, headers: HeaderMap) -> Response {
    fake.record(&uri, &headers);
    let path = uri.path();
    if path == STATUS_PATH {
        return Json(json!({ "version": "0.1.0", "engine": engine() })).into_response();
    }
    if let Some(refused) = fake.refusal() {
        return refused;
    }
    match path {
        STATUS_DETAIL_PATH => Json(json!({
            "version": "0.1.0", "hub_id": "hub-1", "history_id": "h1",
            "session": { "id": "s1", "generation": 1 }, "engine": engine() }))
        .into_response(),
        SNAPSHOT_PATH => Json(snapshot_body()).into_response(),
        HISTORY_PATH => {
            Json(json!({ "history_id": "h1", "events": [], "next_before": null })).into_response()
        }
        EVENTS_PATH => Json(json!({ "history_id": "h1", "reset": false, "events": [],
                                    "next": "h1:0", "more": false }))
        .into_response(),
        "/api/v1/definitions/hub-1" => match fake.0.script.lock().unwrap().applied {
            Applied::No => not_found("not_applied"),
            Applied::Yes => (
                [("etag", "\"h1-3-0123456789abcdef\"")],
                Json(
                    json!({ "hub_id": "hub-1", "project_id": "p1", "revision": 4,
                             "hash": "0123456789abcdef", "applied_at_ms": 1000,
                             "applied_by": "admin", "apply_generation": 3,
                             "definitions": [{ "id": "a1" }] }),
                ),
            )
                .into_response(),
        },
        p if p.starts_with(DEFINITIONS_PATH_PREFIX) => not_found("unknown_hub"),
        _ => not_found("not_found"),
    }
}

async fn stream(
    State(fake): State<Fake>,
    uri: Uri,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    fake.record(&uri, &headers);
    if let Some(refused) = fake.refusal() {
        return refused;
    }
    let (frames, close) = {
        let script = fake.0.script.lock().unwrap();
        (script.frames.clone(), script.close)
    };
    ws.on_upgrade(move |socket| play(socket, frames, close))
}

async fn play(mut socket: WebSocket, frames: Vec<String>, close: Option<u16>) {
    for frame in frames {
        if socket.send(WsMessage::Text(frame.into())).await.is_err() {
            return;
        }
    }
    if let Some(code) = close {
        let _ = socket
            .send(WsMessage::Close(Some(CloseFrame {
                code,
                reason: "fake".into(),
            })))
            .await;
    }
    // Wait for the client's close (or its drop), bounded.
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        while let Some(Ok(message)) = socket.recv().await {
            if matches!(message, WsMessage::Close(_)) {
                break;
            }
        }
    })
    .await;
}

async fn serve(fake: &Fake) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let router = fake.router();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    url
}

fn client(url: &str, pin: Option<CertificateFingerprint>) -> AlarmServerClient {
    let target = AlarmServerTarget::new(url, pin, ReadKey::new(KEY).unwrap()).unwrap();
    AlarmServerClient::new(target)
        .unwrap()
        .with_timeout(Duration::from_secs(5))
}

async fn loopback() -> (Fake, AlarmServerClient) {
    let fake = Fake::default();
    let url = serve(&fake).await;
    (fake, client(&url, None))
}

fn bearer() -> Option<String> {
    Some(format!("Bearer {KEY}"))
}

// ---- the setting ----

#[test]
fn the_target_follows_the_route_rules() {
    let key = || ReadKey::new(KEY).unwrap();
    let pin = CertificateFingerprint::of(b"cert");
    assert!(AlarmServerTarget::new("http://127.0.0.1:8725", None, key()).is_ok());
    assert!(AlarmServerTarget::new("https://192.168.1.20:8726", Some(pin), key()).is_ok());
    for (url, pin) in [
        ("http://192.168.1.20:8725", None),
        ("https://192.168.1.20:8726", None),
        ("http://127.0.0.1:8725", Some(pin)),
        ("http://localhost:8725", None),
        ("https://alarm.example:8726", Some(pin)),
    ] {
        let error = AlarmServerTarget::new(url, pin, key()).unwrap_err();
        assert!(
            matches!(error, AlarmClientError::InvalidSetting(_)),
            "{url}: {error:?}"
        );
        assert!(!error.to_string().contains(KEY));
    }
}

#[test]
fn the_key_is_never_shown() {
    let target = AlarmServerTarget::new(
        "https://192.168.1.20:8726",
        Some(CertificateFingerprint::of(b"cert")),
        ReadKey::new(KEY).unwrap(),
    )
    .unwrap();
    assert!(!format!("{target:?}").contains(KEY));
    let client = AlarmServerClient::new(target).unwrap();
    assert!(!format!("{client:?}").contains(KEY));

    let bad = format!("{KEY} with a blank");
    let error = ReadKey::new(bad.clone()).unwrap_err();
    assert!(!error.to_string().contains(KEY) && !format!("{error:?}").contains(KEY));
    assert!(ReadKey::new("").is_err());

    for error in [
        AlarmClientError::InvalidSetting("x".into()),
        AlarmClientError::KeyInvalid,
        AlarmClientError::CertificateMismatch,
        AlarmClientError::Unreachable("x".into()),
        AlarmClientError::Closed {
            code: Some(1013),
            reason: "lagged".into(),
            retry: true,
        },
        AlarmClientError::Upstream {
            status: 400,
            kind: "bad_request".into(),
            message: Some("x".into()),
            extra: serde_json::Map::new(),
        },
        AlarmClientError::Malformed("x".into()),
    ] {
        assert!(!error.to_string().contains(KEY), "{error}");
    }
}

#[test]
fn the_reconnect_delay_doubles_to_30_seconds_and_resets() {
    let mut delay = ReconnectDelay::new();
    let waits: Vec<u64> = (0..7).map(|_| delay.next_delay().as_secs()).collect();
    assert_eq!(waits, vec![1, 2, 4, 8, 16, 30, 30]);
    delay.reset();
    assert_eq!(delay.next_delay(), RECONNECT_FIRST);
    assert_eq!(delay.next_delay(), Duration::from_secs(2));
}

// ---- REST ----

#[tokio::test]
async fn reads_carry_the_bearer_key_and_the_status_goes_without_it() {
    let (fake, client) = loopback().await;
    assert_eq!(client.status().await.unwrap().version, "0.1.0");
    let detail = client.status_detail().await.unwrap();
    assert_eq!(detail.hub_id.as_deref(), Some("hub-1"));
    let snapshot = client.snapshot().await.unwrap();
    assert_eq!((snapshot.generation, snapshot.seq), (1, 5));
    let page = client.events(None, Some(10)).await.unwrap();
    assert!(page.events.is_empty() && !page.more);
    let history = client.history(&HistoryQuery::default()).await.unwrap();
    assert_eq!(history.history_id, "h1");

    let seen = fake.seen();
    assert_eq!(seen.len(), 5);
    assert_eq!(seen[0].path, STATUS_PATH);
    assert_eq!(seen[0].auth, None);
    for request in &seen[1..] {
        assert_eq!(request.auth, bearer(), "{}", request.path);
        assert!(!request.query.as_deref().unwrap_or("").contains(KEY));
    }
    assert_eq!(seen[3].query.as_deref(), Some("limit=10"));
    assert_eq!(seen[4].query, None);
}

#[tokio::test]
async fn the_history_query_passes_only_the_allowed_fields() {
    let (fake, client) = loopback().await;
    let query = HistoryQuery {
        from: Some(1000),
        to: Some(2000),
        kind: Some("occurred".into()),
        alarm: Some("a 1&b".into()),
        project: Some("p1".into()),
        before: Some(42),
        limit: Some(50),
        labels: [
            ("area".to_owned(), vec!["A 棟&1".to_owned()]),
            ("class".to_owned(), vec!["major".into(), "minor".into()]),
        ]
        .into(),
        label_missing: vec!["class".into()],
    };
    client.history(&query).await.unwrap();
    let seen = fake.seen();
    let raw = seen[0].query.clone().unwrap();
    let pairs: Vec<(String, String)> = url::form_urlencoded::parse(raw.as_bytes())
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let expected: Vec<(String, String)> = [
        ("from", "1000"),
        ("to", "2000"),
        ("kind", "occurred"),
        ("alarm", "a 1&b"),
        ("project", "p1"),
        ("before", "42"),
        ("limit", "50"),
        ("label.area", "A 棟&1"),
        ("label.class", "major"),
        ("label.class", "minor"),
        ("label_missing", "class"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect();
    assert_eq!(pairs, expected);
    assert_eq!(HistoryQuery::parse(&raw).unwrap(), query, "and back");

    client
        .history(&HistoryQuery {
            kind: Some("acked".into()),
            ..HistoryQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(fake.seen()[1].query.as_deref(), Some("kind=acked"));
}

#[test]
fn label_conditions_follow_the_upstream_rules() {
    let long_key = format!("label.{}=a", "k".repeat(33));
    let long_value = format!("label.area={}", "a".repeat(65));
    let too_many = vec!["label.area=a"; 64].join("&") + "&label_missing=class";
    for refused in [
        "label.=a",
        "label.1a=a",
        "label.%E5%8C%BA=a",
        "label.a%20b=a",
        "label.area=",
        "label_missing=",
        "label_missing=a.b",
        "labels=a",
        &long_key,
        &long_value,
        &too_many,
    ] {
        assert!(HistoryQuery::parse(refused).is_err(), "{refused}");
    }
    let most = vec!["label.area=a"; 63].join("&") + "&label_missing=class";
    assert!(HistoryQuery::parse(&most).is_ok());
    // 64 characters, not bytes.
    let value = "%E6%A3%9F".repeat(64);
    assert!(HistoryQuery::parse(&format!("label.a_b-1={value}")).is_ok());
}

#[tokio::test]
async fn the_events_cursor_goes_as_after() {
    let (fake, client) = loopback().await;
    let cursor = EventCursor {
        history_id: "h1".into(),
        seq: 0,
    };
    client.events(Some(&cursor), None).await.unwrap();
    assert_eq!(fake.seen()[0].query.as_deref(), Some("after=h1%3A0"));
}

#[tokio::test]
async fn definitions_read_the_etag_or_the_two_404s() {
    let (fake, client) = loopback().await;
    match client.definitions("hub-1").await.unwrap() {
        DefinitionsRead::Applied { version, etag } => {
            assert_eq!(etag, "\"h1-3-0123456789abcdef\"");
            assert_eq!((version.revision, version.apply_generation), (4, 3));
            assert_eq!(version.definitions.len(), 1);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        client.definitions("hub-2").await.unwrap(),
        DefinitionsRead::UnknownHub
    );
    fake.script(|s| s.applied = Applied::No);
    assert_eq!(
        client.definitions("hub-1").await.unwrap(),
        DefinitionsRead::NotApplied
    );
    let seen = fake.seen();
    assert_eq!(seen[1].path, "/api/v1/definitions/hub-2");
    assert!(seen.iter().all(|s| s.auth == bearer()));
}

#[tokio::test]
async fn a_hub_id_is_one_path_segment() {
    let (fake, client) = loopback().await;
    assert_eq!(
        client.definitions("a/b?c").await.unwrap(),
        DefinitionsRead::UnknownHub
    );
    let seen = fake.seen();
    assert_eq!(seen[0].path, "/api/v1/definitions/a%2Fb%3Fc");
    assert_eq!(seen[0].query, None);
}

#[tokio::test]
async fn refused_keys_are_key_invalid_on_rest_and_on_the_upgrade() {
    for status in [401, 403] {
        let (fake, client) = loopback().await;
        fake.script(|s| s.refuse = Some(status));
        // The status needs no key.
        client.status().await.unwrap();
        let errors = [
            client.status_detail().await.unwrap_err(),
            client.snapshot().await.unwrap_err(),
            client.history(&HistoryQuery::default()).await.unwrap_err(),
            client.events(None, None).await.unwrap_err(),
            client.definitions("hub-1").await.unwrap_err(),
            client.open_stream().await.unwrap_err(),
        ];
        for error in errors {
            assert_eq!(error, AlarmClientError::KeyInvalid, "{status}");
            assert!(!error.retry());
            assert!(!error.to_string().contains(KEY));
        }
        let seen = fake.seen();
        assert_eq!(seen.last().unwrap().path, STREAM_PATH);
        assert_eq!(seen.last().unwrap().auth, bearer());
    }
}

#[tokio::test]
async fn another_upstream_error_is_kept_as_it_came() {
    let (_fake, client) = loopback().await;
    let mut url = client.url("/api/v1/unknown");
    url.set_query(None);
    let response = client.send(url, true).await.unwrap();
    let error = read_json::<Value>(response).await.unwrap_err();
    assert_eq!(
        error,
        AlarmClientError::Upstream {
            status: 404,
            kind: "not_found".into(),
            message: Some("fake".into()),
            extra: serde_json::Map::new(),
        }
    );
}

// ---- the stream ----

fn frame(value: Value) -> String {
    value.to_string()
}

#[tokio::test]
async fn stream_messages_come_out_in_order() {
    let (fake, client) = loopback().await;
    let mut snapshot = snapshot_body();
    snapshot["type"] = json!("snapshot");
    fake.script(|s| {
        s.frames = vec![
            frame(snapshot),
            frame(
                json!({ "type": "change", "generation": 1, "session_id": "s1",
                          "seq": 6, "version": 8, "engine": engine(),
                          "conditions": [], "removed": ["a1"] }),
            ),
            frame(
                json!({ "type": "status", "generation": 1, "session_id": "s1",
                          "seq": 6, "version": 9, "engine": engine() }),
            ),
            frame(json!({ "type": "resync", "reason": "lagged" })),
        ];
        s.close = Some(1013);
    });
    let mut stream = client.open_stream().await.unwrap();
    match stream.next().await.unwrap() {
        StreamMessage::Snapshot(s) => assert_eq!(s.seq, 5),
        other => panic!("{other:?}"),
    }
    match stream.next().await.unwrap() {
        StreamMessage::Change(c) => {
            assert_eq!(c.seq, 6);
            assert_eq!(c.removed, vec!["a1".to_owned()]);
        }
        other => panic!("{other:?}"),
    }
    match stream.next().await.unwrap() {
        StreamMessage::Status(s) => assert_eq!(s.version, 9),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        stream.next().await.unwrap(),
        StreamMessage::Resync {
            reason: ResyncReason::Lagged
        }
    );
    let end = stream.next().await.unwrap_err();
    assert!(
        matches!(
            end,
            AlarmClientError::Closed {
                code: Some(1013),
                retry: true,
                ..
            }
        ),
        "{end:?}"
    );
    // Ended: every later call says so again.
    assert!(stream.next().await.unwrap_err().retry());
    assert_eq!(fake.seen()[0].auth, bearer());
}

#[tokio::test]
async fn close_1008_is_key_invalid_and_1001_1013_are_retried() {
    for (code, key_invalid) in [(1008, true), (1001, false), (1013, false)] {
        let (fake, client) = loopback().await;
        fake.script(|s| s.close = Some(code));
        let mut stream = client.open_stream().await.unwrap();
        let error = stream.next().await.unwrap_err();
        if key_invalid {
            assert_eq!(error, AlarmClientError::KeyInvalid);
            assert!(!error.retry());
        } else {
            assert!(
                matches!(error, AlarmClientError::Closed { code: Some(c), retry: true, .. } if c == code),
                "{error:?}"
            );
        }
    }
}

// ---- TLS ----

struct Tls {
    tcp: TcpListener,
    config: Arc<rustls::ServerConfig>,
}

impl axum::serve::Listener for Tls {
    type Io = tokio_rustls::server::TlsStream<tokio::net::TcpStream>;
    type Addr = std::net::SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            let Ok((tcp, addr)) = self.tcp.accept().await else {
                continue;
            };
            if let Ok(tls) = TlsAcceptor::from(self.config.clone()).accept(tcp).await {
                return (tls, addr);
            }
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.tcp.local_addr()
    }
}

#[tokio::test]
async fn a_wrong_pin_fails_before_any_request_reaches_the_server() {
    let dir = TempDir::new("alarm-client-cert");
    let identity = ServerIdentity::replace(&dir.0).unwrap();
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("https://{}", tcp.local_addr().unwrap());
    let fake = Fake::default();
    let router = fake.router();
    let listener = Tls {
        tcp,
        config: identity.server_config(None).unwrap(),
    };
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });

    let wrong = client(&url, Some(CertificateFingerprint::of(b"another")));
    for error in [
        wrong.status().await.unwrap_err(),
        wrong.snapshot().await.unwrap_err(),
        wrong.open_stream().await.unwrap_err(),
    ] {
        assert_eq!(error, AlarmClientError::CertificateMismatch);
        assert!(!error.retry());
    }
    assert!(fake.seen().is_empty());

    let right = client(&url, Some(identity.fingerprint()));
    right.status().await.unwrap();
    right.snapshot().await.unwrap();
    fake.script(|s| s.close = Some(1001));
    let mut stream = right.open_stream().await.unwrap();
    assert!(stream.next().await.unwrap_err().retry());
    let seen = fake.seen();
    assert_eq!(seen.len(), 3);
    assert_eq!(seen[1].auth, bearer());
}

// ---- the time limit ----

/// The headers come, then the body stalls: the read must still end at the
/// time limit (#541 Codex).
#[tokio::test]
async fn a_stalled_body_ends_at_the_time_limit() {
    use axum::body::Body;
    use futures_util::stream;

    async fn stalled() -> Response {
        let head = stream::once(async {
            Ok::<_, io::Error>(axum::body::Bytes::from_static(b"{\"generation\":"))
        });
        let body = Body::from_stream(futures_util::StreamExt::chain(head, stream::pending()));
        (AxumStatus::OK, [("content-type", "application/json")], body).into_response()
    }
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let router = Router::new().route(SNAPSHOT_PATH, get(stalled));
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let client = client(&url, None).with_timeout(Duration::from_millis(300));

    let outcome = tokio::time::timeout(Duration::from_secs(5), client.snapshot())
        .await
        .expect("the read must not outlive the time limit");
    assert!(
        matches!(outcome, Err(AlarmClientError::Unreachable(_))),
        "{outcome:?}"
    );
}
