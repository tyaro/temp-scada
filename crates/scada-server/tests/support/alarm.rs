//! A fake alarm server (axum) for the alarm mirror's contract tests
//! (#480 P6b-1b): the stream plays one script per WebSocket (the last one
//! repeats), and the definitions answer the version every snapshot names
//! (`a1` with `ackMode` `none`). Shaped like the mirror's unit-test fake.
//!
//! The relays (#480 P6b-1b-2b): the history and `status/detail` answer
//! the read key only ([`READ_KEY`], else 401); the history refuses
//! `limit=0` with a 400 like upstream. Any other request is recorded with
//! its headers ([`FakeAlarmServer::relayed`]) and answered 200.
//! [`FakeAlarmServer::refuse_reads`] makes the history, definitions and
//! `status/detail` answer 401/403 whatever the key (the stream stays);
//! [`FakeAlarmServer::hold_next_read`] holds the next history or
//! `status/detail` answer until released.
//!
//! The person's session (#480 P6b-3): the fallback also answers
//! `/api/auth/login` ([`SESSION_TOKEN`] by default), `/api/auth/identity`
//! (`alarm.ack` by default), `/api/auth/logout` and `/api/v1/alarms/ack`
//! (`{"results": []}` by default) with what [`FakeAlarmServer::answer`]
//! set, after [`FakeAlarmServer::delay`] if one is set. The definitions
//! `PUT` and takeover (#480 P6b-4a) are recorded the same way, with their
//! `If-Match` / `If-None-Match`.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, RawQuery, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

/// The read key the tests configure.
pub const READ_KEY: &str = "al_contract_read_key_0123456789";

/// The applied version the snapshots name when they carry conditions.
pub const PROJECT: &str = "p1";
pub const REVISION: u64 = 1;
pub const HASH: &str = "h1";

#[derive(Debug, Clone)]
pub enum Step {
    Send(Value),
    Wait(u64),
}

/// A request the fake answered with its fallback (the session relays).
#[derive(Debug, Clone)]
pub struct Relayed {
    pub method: String,
    pub path: String,
    pub authorization: Option<String>,
    pub banto_client: Option<String>,
    pub if_match: Option<String>,
    pub if_none_match: Option<String>,
    pub body: Vec<u8>,
}

#[derive(Debug, Default)]
struct Inner {
    connections: Mutex<VecDeque<Vec<Step>>>,
    upgrades: AtomicUsize,
    relayed: Mutex<Vec<Relayed>>,
    history_queries: Mutex<Vec<String>>,
    not_applied: AtomicBool,
    project: Mutex<Option<String>>,
    refused: Mutex<Option<StatusCode>>,
    hold: Mutex<Option<(oneshot::Sender<()>, oneshot::Receiver<()>)>>,
    answers: Mutex<std::collections::HashMap<String, (u16, Value)>>,
    delays: Mutex<std::collections::HashMap<String, Duration>>,
    /// `hub_id` of `status/detail` when set ([`FakeAlarmServer::set_detail_hub`]).
    detail_hub: Mutex<Option<Option<String>>>,
}

/// The token the fake's login hands out by default.
pub const SESSION_TOKEN: &str = "banto_session_token_from_login_42";

/// A held read: [`Self::arrived`] once the request came, then
/// [`Self::release`] lets its answer go.
pub struct HeldRead {
    arrived: oneshot::Receiver<()>,
    release: oneshot::Sender<()>,
}

impl HeldRead {
    pub async fn arrived(&mut self) {
        (&mut self.arrived).await.expect("the fake is gone");
    }

    pub fn release(self) {
        let _ = self.release.send(());
    }
}

#[derive(Debug, Clone, Default)]
pub struct FakeAlarmServer(Arc<Inner>);

impl FakeAlarmServer {
    /// Adds the script of one more WebSocket.
    pub fn connection(&self, steps: Vec<Step>) {
        self.0.connections.lock().unwrap().push_back(steps);
    }

    pub fn upgrades(&self) -> usize {
        self.0.upgrades.load(Ordering::SeqCst)
    }

    /// Makes the definitions answer 404 `not_applied` from now.
    pub fn set_not_applied(&self) {
        self.0.not_applied.store(true, Ordering::SeqCst);
    }

    /// The Project the definitions name instead of [`PROJECT`]; the script's
    /// snapshot must name the same one.
    pub fn set_project(&self, project: &str) {
        *self.0.project.lock().unwrap() = Some(project.to_owned());
    }

    /// Makes the history, definitions and `status/detail` answer `status`
    /// (401 or 403) from now, whatever the key.
    pub fn refuse_reads(&self, status: u16) {
        *self.0.refused.lock().unwrap() = Some(StatusCode::from_u16(status).unwrap());
    }

    /// Holds the answer of the next history or `status/detail` request.
    pub fn hold_next_read(&self) -> HeldRead {
        let (arrived_tx, arrived) = oneshot::channel();
        let (release, release_rx) = oneshot::channel();
        *self.0.hold.lock().unwrap() = Some((arrived_tx, release_rx));
        HeldRead { arrived, release }
    }

    /// Makes the fallback answer `path` with `status` and `body` from now.
    pub fn answer(&self, path: &str, status: u16, body: Value) {
        self.0
            .answers
            .lock()
            .unwrap()
            .insert(path.to_owned(), (status, body));
    }

    /// Makes `status/detail` name `hub_id` (`hub-x` until set).
    pub fn set_detail_hub(&self, hub_id: Option<&str>) {
        *self.0.detail_hub.lock().unwrap() = Some(hub_id.map(str::to_owned));
    }

    /// Makes the fallback wait `delay` before it answers `path`.
    pub fn delay(&self, path: &str, delay: Duration) {
        self.0.delays.lock().unwrap().insert(path.to_owned(), delay);
    }

    /// The requests the fallback answered to `path`.
    pub fn relayed_to(&self, path: &str) -> Vec<Relayed> {
        self.relayed()
            .into_iter()
            .filter(|r| r.path == path)
            .collect()
    }

    /// The requests the fallback answered, in order.
    pub fn relayed(&self) -> Vec<Relayed> {
        self.0.relayed.lock().unwrap().clone()
    }

    /// The query strings of the history requests, in order.
    pub fn history_queries(&self) -> Vec<String> {
        self.0.history_queries.lock().unwrap().clone()
    }

    /// Serves on loopback; the URL to configure.
    pub async fn serve(&self) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let router = Router::new()
            .route("/api/v1/alarms/stream", get(stream))
            .route("/api/v1/definitions/{hub_id}", get(definitions).put(record))
            .route("/api/v1/alarms/history", get(history))
            .route("/api/v1/status/detail", get(status_detail))
            .fallback(record)
            .with_state(self.clone());
        tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        url
    }
}

/// The history's history id.
pub const HISTORY_ID: &str = "hist-1";

/// Waits while a held read is held (see [`FakeAlarmServer::hold_next_read`]).
async fn held(fake: &FakeAlarmServer) {
    let hold = fake.0.hold.lock().unwrap().take();
    if let Some((arrived, release)) = hold {
        let _ = arrived.send(());
        let _ = release.await;
    }
}

fn refused(fake: &FakeAlarmServer) -> Option<Response> {
    let status = (*fake.0.refused.lock().unwrap())?;
    Some((status, Json(json!({ "kind": "unauthorized" }))).into_response())
}

fn read_key_refused(headers: &HeaderMap) -> Option<Response> {
    let expected = format!("Bearer {READ_KEY}");
    let given = headers.get("authorization").and_then(|v| v.to_str().ok());
    (given != Some(expected.as_str())).then(|| {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "kind": "unauthorized" })),
        )
            .into_response()
    })
}

async fn history(
    State(fake): State<FakeAlarmServer>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    held(&fake).await;
    if let Some(refused) = refused(&fake).or_else(|| read_key_refused(&headers)) {
        return refused;
    }
    let query = query.unwrap_or_default();
    fake.0.history_queries.lock().unwrap().push(query.clone());
    if query.split('&').any(|pair| pair == "limit=0") {
        return (
            StatusCode::BAD_REQUEST,
            Json(
                json!({ "kind": "bad_request", "message": "limit must be 1..=1000",
                         "field": "limit" }),
            ),
        )
            .into_response();
    }
    Json(json!({
        "history_id": HISTORY_ID,
        "events": [{ "seq": 12, "event_id": "e12", "wall_time_ms": 1000,
                     "observed_time_ms": 999, "source": "engine", "hub_id": "hub-x",
                     "kind": "acked", "alarm_id": "a1", "occurrence": "o1",
                     "recurrence": 2, "actor": "op1", "project_id": PROJECT,
                     "project_revision": 1, "labels": { "class": "major" },
                     "detail": { "note": "n" },
                     "upstream_only": "dropped" }],
        "next_before": 12,
        "unknown_top": true
    }))
    .into_response()
}

async fn status_detail(State(fake): State<FakeAlarmServer>, headers: HeaderMap) -> Response {
    held(&fake).await;
    if let Some(refused) = refused(&fake).or_else(|| read_key_refused(&headers)) {
        return refused;
    }
    let hub_id = fake
        .0
        .detail_hub
        .lock()
        .unwrap()
        .clone()
        .unwrap_or_else(|| Some("hub-x".into()));
    Json(json!({
        "version": "0.1.0", "hub_id": hub_id, "history_id": HISTORY_ID,
        "session": { "id": "s1", "generation": 1 },
        "engine": { "state": "running" },
        "hub": { "connection": "connected", "observed_hub_id": "hub-x",
                 "hub_id_matches": true },
        "tls": { "listen": "0.0.0.0:8726", "fingerprint": "AA", "not_after_ms": 5,
                 "expires_soon": true, "expired": false }
    }))
    .into_response()
}

async fn record(State(fake): State<FakeAlarmServer>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let header = |name: &str| {
        parts
            .headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    };
    let body = axum::body::to_bytes(body, 1 << 20)
        .await
        .map(|b| b.to_vec())
        .unwrap_or_default();
    let path = parts.uri.path().to_owned();
    fake.0.relayed.lock().unwrap().push(Relayed {
        method: parts.method.to_string(),
        path: path.clone(),
        authorization: header("authorization"),
        banto_client: header("x-banto-client"),
        if_match: header("if-match"),
        if_none_match: header("if-none-match"),
        body,
    });
    let delay = fake.0.delays.lock().unwrap().get(&path).copied();
    if let Some(delay) = delay {
        tokio::time::sleep(delay).await;
    }
    let set = fake.0.answers.lock().unwrap().get(&path).cloned();
    let (status, body) = set.unwrap_or_else(|| match path.as_str() {
        "/api/auth/login" => (200, json!({ "success": true, "token": SESSION_TOKEN })),
        "/api/auth/identity" => (
            200,
            json!({ "id": "u1", "username": "op", "permissions": ["alarm.read", "alarm.ack"] }),
        ),
        "/api/auth/logout" => (200, json!({ "success": true })),
        _ => (200, json!({ "results": [] })),
    });
    (
        StatusCode::from_u16(status).unwrap(),
        [("etag", "\"relayed\"")],
        Json(body),
    )
        .into_response()
}

async fn definitions(State(fake): State<FakeAlarmServer>, Path(hub_id): Path<String>) -> Response {
    if let Some(refused) = refused(&fake) {
        return refused;
    }
    if fake.0.not_applied.load(Ordering::SeqCst) {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "kind": "not_applied", "message": "nothing applied" })),
        )
            .into_response();
    }
    let project = fake.0.project.lock().unwrap().clone();
    let project = project.as_deref().unwrap_or(PROJECT);
    (
        [("etag", "\"e\"")],
        Json(
            json!({ "hub_id": hub_id, "project_id": project, "revision": REVISION,
                 "hash": HASH, "applied_at_ms": 1, "apply_generation": 1,
                 "definitions": [{ "id": "a1", "ackMode": "none" }] }),
        ),
    )
        .into_response()
}

async fn stream(State(fake): State<FakeAlarmServer>, ws: WebSocketUpgrade) -> Response {
    fake.0.upgrades.fetch_add(1, Ordering::SeqCst);
    let steps = {
        let mut connections = fake.0.connections.lock().unwrap();
        if connections.len() > 1 {
            connections.pop_front().unwrap()
        } else {
            connections.front().cloned().unwrap_or_default()
        }
    };
    ws.on_upgrade(move |socket| play(socket, steps))
}

async fn play(mut socket: WebSocket, steps: Vec<Step>) {
    for step in steps {
        match step {
            Step::Send(value) => {
                if socket
                    .send(Message::Text(value.to_string().into()))
                    .await
                    .is_err()
                {
                    return;
                }
            }
            Step::Wait(ms) => tokio::time::sleep(Duration::from_millis(ms)).await,
        }
    }
    // Stays open (silent) until the client leaves.
    while let Some(Ok(message)) = socket.recv().await {
        if matches!(message, Message::Close(_)) {
            break;
        }
    }
}

fn applied() -> Value {
    json!({ "project_id": PROJECT, "revision": REVISION, "hash": HASH, "applied_at_ms": 1 })
}

fn condition(id: &str) -> Value {
    json!({ "id": id, "display": "active_unacked", "active": true, "acked": false })
}

/// An upstream snapshot of `hub_id` with the condition `a1`.
pub fn snapshot(hub_id: &str, generation: u64, session: &str, seq: u64, version: u64) -> Step {
    Step::Send(
        json!({ "type": "snapshot", "generation": generation, "session_id": session,
                       "seq": seq, "version": version, "hub_id": hub_id,
                       "engine": { "state": "running" }, "applied": applied(),
                       "conditions": [condition("a1")] }),
    )
}

/// An upstream change of `a1` with one event.
pub fn change(generation: u64, session: &str, seq: u64, version: u64) -> Step {
    Step::Send(
        json!({ "type": "change", "generation": generation, "session_id": session,
                       "seq": seq, "version": version, "engine": { "state": "running" },
                       "conditions": [condition("a1")], "removed": [],
                       "events": [{ "seq": seq, "event_id": format!("e{seq}"),
                                    "wall_time_ms": 1, "kind": "occurred",
                                    "alarm_id": "a1", "detail": {} }] }),
    )
}

pub fn resync() -> Step {
    Step::Send(json!({ "type": "resync", "reason": "lagged" }))
}
