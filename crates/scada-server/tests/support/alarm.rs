//! A fake alarm server (axum) for the alarm mirror's contract tests
//! (#480 P6b-1b): the stream plays one script per WebSocket (the last one
//! repeats), and the definitions answer the version every snapshot names
//! (`a1` with `ackMode` `none`). Shaped like the mirror's unit-test fake.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};
use tokio::net::TcpListener;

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

#[derive(Debug, Default)]
struct Inner {
    connections: Mutex<VecDeque<Vec<Step>>>,
    upgrades: AtomicUsize,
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

    /// Serves on loopback; the URL to configure.
    pub async fn serve(&self) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let router = Router::new()
            .route("/api/v1/alarms/stream", get(stream))
            .route("/api/v1/definitions/{hub_id}", get(definitions))
            .with_state(self.clone());
        tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        url
    }
}

async fn definitions(Path(hub_id): Path<String>) -> Response {
    (
        [("etag", "\"e\"")],
        Json(
            json!({ "hub_id": hub_id, "project_id": PROJECT, "revision": REVISION,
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
