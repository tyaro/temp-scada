//! The mirror against a fake alarm server (axum, in the test) that plays a
//! script per WebSocket and per definitions `GET`.
//!
//! The fake runs on real sockets, so these tests use real time with short
//! waits ([`timing`]) and wide margins rather than tokio's paused clock
//! (which would advance past a timer while a socket read is pending).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use axum::extract::ws::{CloseFrame, Message as WsMessage, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::{StatusCode as AxumStatus, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;
use tokio::net::TcpListener;

use super::*;
use crate::alarm_server::client::ReadKey;
use crate::alarm_server::wire::{DEFINITIONS_PATH_PREFIX, STREAM_PATH};

const KEY: &str = "al_secret_read_key_0123456789";
const HUB: &str = "hub-1";
const WAIT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone)]
enum Step {
    Send(Value),
    Ping,
    Wait(u64),
    Close(u16),
}

#[derive(Debug, Clone)]
enum Defs {
    Applied(&'static str, u64, &'static str, Value),
    NotApplied,
    Refuse(u16),
}

#[derive(Debug, Default)]
struct Script {
    /// The status of every upgrade.
    refuse: Option<u16>,
    /// One script per WebSocket; the last one repeats. After its steps a
    /// socket stays open until the client leaves.
    connections: VecDeque<Vec<Step>>,
    /// One answer per `GET`; the last one repeats (`NotApplied` before any).
    definitions: VecDeque<Defs>,
    last_definitions: Option<Defs>,
    /// How long every `GET` waits before it answers.
    definitions_delay_ms: u64,
}

#[derive(Clone, Default)]
struct Fake(Arc<FakeInner>);

#[derive(Default)]
struct FakeInner {
    script: Mutex<Script>,
    upgrades: AtomicUsize,
    gets: AtomicUsize,
}

impl Fake {
    fn script(&self, f: impl FnOnce(&mut Script)) {
        f(&mut self.0.script.lock().unwrap());
    }

    fn upgrades(&self) -> usize {
        self.0.upgrades.load(Ordering::SeqCst)
    }

    fn gets(&self) -> usize {
        self.0.gets.load(Ordering::SeqCst)
    }

    fn router(&self) -> Router {
        Router::new()
            .route(STREAM_PATH, get(stream))
            .fallback(definitions)
            .with_state(self.clone())
    }
}

fn refusal(status: u16) -> Response {
    (
        AxumStatus::from_u16(status).unwrap(),
        Json(json!({ "kind": "unauthorized" })),
    )
        .into_response()
}

async fn definitions(State(fake): State<Fake>, uri: Uri) -> Response {
    assert_eq!(
        uri.path(),
        format!("{DEFINITIONS_PATH_PREFIX}{HUB}"),
        "only the definitions of the snapshot's Hub are read"
    );
    fake.0.gets.fetch_add(1, Ordering::SeqCst);
    let (defs, delay) = {
        let mut script = fake.0.script.lock().unwrap();
        if let Some(defs) = script.definitions.pop_front() {
            script.last_definitions = Some(defs);
        }
        (
            script.last_definitions.clone().unwrap_or(Defs::NotApplied),
            script.definitions_delay_ms,
        )
    };
    tokio::time::sleep(Duration::from_millis(delay)).await;
    match defs {
        Defs::Applied(project, revision, hash, definitions) => (
            [("etag", "\"e\"")],
            Json(
                json!({ "hub_id": HUB, "project_id": project, "revision": revision,
                         "hash": hash, "applied_at_ms": 1, "apply_generation": 1,
                         "definitions": definitions }),
            ),
        )
            .into_response(),
        Defs::NotApplied => (
            AxumStatus::NOT_FOUND,
            Json(json!({ "kind": "not_applied", "message": "fake" })),
        )
            .into_response(),
        Defs::Refuse(status) => refusal(status),
    }
}

async fn stream(State(fake): State<Fake>, ws: WebSocketUpgrade) -> Response {
    fake.0.upgrades.fetch_add(1, Ordering::SeqCst);
    let steps = {
        let mut script = fake.0.script.lock().unwrap();
        if let Some(status) = script.refuse {
            return refusal(status);
        }
        if script.connections.len() > 1 {
            script.connections.pop_front().unwrap()
        } else {
            script.connections.front().cloned().unwrap_or_default()
        }
    };
    ws.on_upgrade(move |socket| play(socket, steps))
}

async fn play(mut socket: WebSocket, steps: Vec<Step>) {
    for step in steps {
        let sent = match step {
            Step::Send(value) => socket.send(WsMessage::Text(value.to_string().into())).await,
            Step::Ping => socket.send(WsMessage::Ping(Vec::new().into())).await,
            Step::Wait(ms) => {
                tokio::time::sleep(Duration::from_millis(ms)).await;
                Ok(())
            }
            Step::Close(code) => {
                let _ = socket
                    .send(WsMessage::Close(Some(CloseFrame {
                        code,
                        reason: "fake".into(),
                    })))
                    .await;
                return;
            }
        };
        if sent.is_err() {
            return;
        }
    }
    // Stay open (silent) until the client leaves.
    while let Some(Ok(message)) = socket.recv().await {
        if matches!(message, WsMessage::Close(_)) {
            break;
        }
    }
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

fn timing() -> MirrorTiming {
    MirrorTiming {
        stale_limit: Duration::from_secs(5),
        reconnect_first: Duration::from_millis(20),
        reconnect_max: Duration::from_millis(100),
        request_timeout: Duration::from_secs(5),
        buffer: 64,
    }
}

struct Harness {
    fake: Fake,
    url: String,
    instance_id: InstanceId,
    config: watch::Sender<Option<AlarmConnection>>,
    hub: watch::Sender<Option<String>>,
    mirror: AlarmMirror,
}

impl Harness {
    async fn start(fake: Fake, timing: MirrorTiming, hub: Option<&str>) -> Self {
        let url = serve(&fake).await;
        let instance_id = InstanceId::generate();
        let (config, config_rx) = watch::channel(None);
        let (hub, hub_rx) = watch::channel(hub.map(str::to_owned));
        let mirror = AlarmMirror::start_with(instance_id, config_rx, hub_rx, timing);
        Self {
            fake,
            url,
            instance_id,
            config,
            hub,
            mirror,
        }
    }

    /// Saves a new setting; returns its id.
    fn configure(&self) -> AlarmConnectionId {
        let id = AlarmConnectionId::generate();
        let target = AlarmServerTarget::new(&self.url, None, ReadKey::new(KEY).unwrap()).unwrap();
        self.config
            .send(Some(AlarmConnection { id, target }))
            .unwrap();
        id
    }
}

/// The events up to and including the first that `stop` accepts.
async fn until(
    sub: &mut MirrorSubscription,
    mut stop: impl FnMut(&MirrorEvent) -> bool,
) -> Vec<MirrorEvent> {
    let mut seen = Vec::new();
    tokio::time::timeout(WAIT, async {
        loop {
            let event = sub.next().await.expect("the mirror stopped");
            let done = stop(&event);
            seen.push(event);
            if done {
                return;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out; seen {seen:#?}"));
    seen
}

fn is_snapshot(event: &MirrorEvent) -> bool {
    matches!(event, MirrorEvent::Snapshot(_))
}

fn is_state(state: MirrorState) -> impl FnMut(&MirrorEvent) -> bool {
    move |event| matches!(event, MirrorEvent::State(s) if s.state == state)
}

fn snapshot_of(events: &[MirrorEvent]) -> &MirrorSnapshot {
    events
        .iter()
        .rev()
        .find_map(|e| match e {
            MirrorEvent::Snapshot(s) => Some(&**s),
            _ => None,
        })
        .expect("a snapshot")
}

fn applied(version: Option<(&str, u64, &str)>) -> Value {
    match version {
        Some((project, revision, hash)) => json!({ "project_id": project, "revision": revision,
                                                   "hash": hash, "applied_at_ms": 1 }),
        None => Value::Null,
    }
}

fn condition(id: &str) -> Value {
    json!({ "id": id, "display": "active_unacked", "active": true, "acked": false })
}

fn snap(generation: u64, session: &str, seq: u64, version: Option<(&str, u64, &str)>) -> Step {
    let conditions: Vec<Value> = if version.is_some() {
        vec![condition("a1"), condition("a2")]
    } else {
        Vec::new()
    };
    Step::Send(
        json!({ "type": "snapshot", "generation": generation, "session_id": session,
                       "seq": seq, "version": seq, "hub_id": HUB,
                       "engine": { "state": "running" }, "applied": applied(version),
                       "conditions": conditions }),
    )
}

fn change(generation: u64, seq: u64, events: i64, version: Option<(&str, u64, &str)>) -> Step {
    let events: Vec<Value> = (0..events)
        .map(|n| {
            json!({ "seq": n, "event_id": format!("e{seq}-{n}"), "wall_time_ms": 1,
                         "kind": "occurred", "alarm_id": "a1", "detail": {} })
        })
        .collect();
    let mut body = json!({ "type": "change", "generation": generation, "session_id": "s1",
                           "seq": seq, "version": seq, "engine": { "state": "running" },
                           "conditions": [condition("a1")], "removed": [], "events": events });
    if version.is_some() {
        body["applied"] = applied(version);
    }
    Step::Send(body)
}

const V1: (&str, u64, &str) = ("p1", 1, "h1");
const V2: (&str, u64, &str) = ("p1", 2, "h2");

fn defs(version: (&'static str, u64, &'static str), a1: &str) -> Defs {
    Defs::Applied(
        version.0,
        version.1,
        version.2,
        json!([{ "id": "a1", "ackMode": a1 }, { "id": "a2" }]),
    )
}

#[tokio::test]
async fn marked_return_survives_mirror_reread_until_the_next_occurrence() {
    let fake = Fake::default();
    fake.script(|s| {
        let frame=|seq, occurrence:&str, marked:bool| {
            let Step::Send(mut body)=change(1,seq,if marked {1}else{0},None) else { unreachable!() };
            body["conditions"][0]=json!({"id":"a1","display":"returned_unacked","active":false,"acked":false,"occurrence":occurrence});
            if marked {
                let event=&mut body["events"][0];
                event["kind"]=json!("returned");
                event["occurrence"]=json!(occurrence);
                event["detail"]=json!({"changedWhileUnavailable":true});
            }
            Step::Send(body)
        };
        s.connections.push_back(vec![snap(1,"s1",5,Some(V1)),frame(6,"first",true),frame(7,"first",false),frame(8,"second",false)]);
        s.definitions.push_back(defs(V1,"manual"));
    });
    let h = Harness::start(fake, timing(), Some(HUB)).await;
    let mut sub = h.mirror.subscribe();
    h.configure();
    let seen = until(&mut sub, |e| matches!(e,MirrorEvent::Change(c) if c.seq==8)).await;
    let marks: Vec<_> = seen
        .iter()
        .filter_map(|e| match e {
            MirrorEvent::Change(c) => Some(c.conditions[0].changed_while_unavailable),
            _ => None,
        })
        .collect();
    assert_eq!(marks, [true, true, false]);
    assert!(!h.mirror.snapshot().unwrap().conditions[0].changed_while_unavailable);
}

// ---- the place in the history (#480 L1) ----

fn with_history(step: Step, seq: i64) -> Step {
    let Step::Send(mut body) = step else {
        unreachable!()
    };
    body["history_id"] = json!("h");
    body["history_seq"] = json!(seq);
    Step::Send(body)
}

fn change_with(seq: u64, events: &[i64]) -> Step {
    let Step::Send(mut body) = change(1, seq, events.len() as i64, None) else {
        unreachable!()
    };
    for (event, n) in body["events"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .zip(events)
    {
        event["seq"] = json!(n);
    }
    Step::Send(body)
}

#[tokio::test]
async fn a_later_subscriber_continues_the_history_from_the_changes_already_applied() {
    let fake = Fake::default();
    fake.script(|s| {
        s.connections.push_back(vec![
            with_history(snap(1, "s1", 5, Some(V1)), 40),
            change_with(6, &[41, 42]),
            change_with(7, &[]),
        ]);
        s.definitions.push_back(defs(V1, "manual"));
    });
    let h = Harness::start(fake, timing(), Some(HUB)).await;
    let mut first = h.mirror.subscribe();
    h.configure();
    let seen = until(
        &mut first,
        |e| matches!(e, MirrorEvent::Change(c) if c.seq == 7),
    )
    .await;
    let place = |s: &MirrorSnapshot| (s.history_id.clone(), s.history_seq);
    assert_eq!(place(snapshot_of(&seen)), (Some("h".into()), Some(40)));

    let later = until(&mut h.mirror.subscribe(), is_snapshot).await;
    assert_eq!(place(snapshot_of(&later)), (Some("h".into()), Some(42)));
}

#[tokio::test]
async fn a_hole_in_the_history_is_not_published_and_the_mirror_is_taken_again() {
    let fake = Fake::default();
    fake.script(|s| {
        s.connections.push_back(vec![
            with_history(snap(1, "s1", 5, Some(V1)), 40),
            change_with(6, &[42]),
        ]);
        s.connections
            .push_back(vec![with_history(snap(1, "s1", 6, Some(V1)), 42)]);
        s.definitions.push_back(defs(V1, "manual"));
    });
    let h = Harness::start(fake, timing(), Some(HUB)).await;
    let mut sub = h.mirror.subscribe();
    h.configure();
    let seen = until(
        &mut sub,
        |e| matches!(e, MirrorEvent::Snapshot(s) if s.history_seq == Some(42)),
    )
    .await;
    assert!(!seen.iter().any(|e| matches!(e, MirrorEvent::Change(_))));
    assert!(seen
        .iter()
        .any(|e| matches!(e, MirrorEvent::State(s) if s.state == MirrorState::Resyncing)));
}

#[tokio::test]
async fn an_older_alarm_server_gives_no_place_in_the_history() {
    let fake = Fake::default();
    fake.script(|s| {
        s.connections.push_back(vec![
            snap(1, "s1", 5, Some(V1)),
            change_with(6, &[41]),
            change_with(7, &[49]),
        ]);
        s.definitions.push_back(defs(V1, "manual"));
    });
    let h = Harness::start(fake, timing(), Some(HUB)).await;
    let mut sub = h.mirror.subscribe();
    h.configure();
    until(
        &mut sub,
        |e| matches!(e, MirrorEvent::Change(c) if c.seq == 7),
    )
    .await;
    let mirror = h.mirror.snapshot().unwrap();
    assert_eq!((&mirror.history_id, mirror.history_seq), (&None, None));
    let sent = serde_json::to_value(&mirror).unwrap();
    assert!(sent.get("historyId").is_none() && sent.get("historySeq").is_none());
}

// ---- order values, identity and generation ----

#[tokio::test]
async fn order_values_instance_id_and_generation_reach_a_subscriber() {
    let fake = Fake::default();
    fake.script(|s| {
        s.connections.push_back(vec![
            snap(1, "s1", 5, Some(V1)),
            change(1, 6, 2, None),
            Step::Send(
                json!({ "type": "status", "generation": 1, "session_id": "s1",
                               "seq": 6, "version": 9, "engine": { "state": "reconciling" } }),
            ),
        ]);
        s.definitions.push_back(defs(V1, "none"));
    });
    let h = Harness::start(fake, timing(), Some(HUB)).await;
    let mut sub = h.mirror.subscribe();
    let id = h.configure();
    let seen = until(&mut sub, |e| matches!(e, MirrorEvent::Status(_))).await;

    let snapshot = snapshot_of(&seen);
    assert_eq!(snapshot.instance_id, h.instance_id);
    assert_eq!(snapshot.connection_id, id);
    assert_eq!(
        (snapshot.generation, snapshot.session_id.as_str()),
        (1, "s1")
    );
    assert_eq!((snapshot.seq, snapshot.version), (5, 5));
    let acks: Vec<_> = snapshot
        .conditions
        .iter()
        .map(|c| (c.condition.id.as_str(), c.ack_mode.clone()))
        .collect();
    assert_eq!(acks, [("a1", json!("none")), ("a2", json!("manual"))]);
    let generation = snapshot.mirror_generation;

    let MirrorEvent::Change(change) = &seen[seen.len() - 2] else {
        panic!("a change before the status: {seen:#?}");
    };
    assert_eq!(
        (change.mirror_generation, change.connection_id, change.seq),
        (generation, id, 6)
    );
    assert_eq!(change.events.len(), 2, "events are never dropped");
    assert_eq!(change.conditions[0].ack_mode, json!("none"));
    let MirrorEvent::Status(status) = seen.last().unwrap() else {
        unreachable!()
    };
    assert_eq!((status.version, status.seq), (9, 6));
    assert_eq!(status.instance_id, h.instance_id);

    let now = h.mirror.status();
    assert_eq!(now.state, MirrorState::Live);
    assert!(now.current && now.has_mirror);
    assert_eq!(h.mirror.snapshot().unwrap().seq, 6);
}

#[tokio::test]
async fn resync_and_an_older_upstream_generation_rebuild_the_mirror() {
    let fake = Fake::default();
    fake.script(|s| {
        s.connections.push_back(vec![
            snap(5, "s1", 5, None),
            Step::Send(json!({ "type": "resync", "reason": "lagged" })),
        ]);
        // The alarm server was restored: its generation went back.
        s.connections.push_back(vec![snap(3, "s0", 1, None)]);
    });
    let h = Harness::start(fake, timing(), Some(HUB)).await;
    let mut sub = h.mirror.subscribe();
    h.configure();
    let first = until(&mut sub, is_snapshot).await;
    let first = snapshot_of(&first).mirror_generation;
    let seen = until(&mut sub, is_snapshot).await;
    assert!(seen.iter().any(
        |e| matches!(e, MirrorEvent::State(s) if s.state == MirrorState::Resyncing && !s.current)
    ));
    let second = snapshot_of(&seen);
    assert_eq!((second.generation, second.session_id.as_str()), (3, "s0"));
    assert_eq!(second.mirror_generation, first + 1);
    assert_eq!(h.fake.upgrades(), 2);
}

#[tokio::test]
async fn a_new_setting_bumps_the_generation_and_the_connection_id() {
    let fake = Fake::default();
    fake.script(|s| s.connections.push_back(vec![snap(1, "s1", 5, None)]));
    let h = Harness::start(fake, timing(), Some(HUB)).await;
    let mut sub = h.mirror.subscribe();
    let first_id = h.configure();
    let seen = until(&mut sub, is_snapshot).await;
    let first = snapshot_of(&seen).clone();
    assert_eq!(first.connection_id, first_id);

    let second_id = h.configure();
    let seen = until(&mut sub, is_snapshot).await;
    let reset = seen
        .iter()
        .position(|e| matches!(e, MirrorEvent::State(s) if s.connection_id == Some(second_id)))
        .expect("the new setting's state");
    let MirrorEvent::State(reset_state) = &seen[reset] else {
        unreachable!()
    };
    assert!(!reset_state.has_mirror, "the old mirror is dropped at once");
    assert!(reset_state.mirror_generation > first.mirror_generation);
    for event in &seen[reset..] {
        match event {
            MirrorEvent::State(s) => assert_eq!(s.connection_id, Some(second_id)),
            MirrorEvent::Snapshot(s) => assert_eq!(s.connection_id, second_id),
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(snapshot_of(&seen).mirror_generation > reset_state.mirror_generation);
}

// ---- slow subscribers ----

#[tokio::test]
async fn a_lagging_subscriber_gets_a_fresh_snapshot_not_a_gap() {
    let fake = Fake::default();
    let mut steps = vec![snap(1, "s1", 5, None)];
    steps.extend((6..=35).map(|seq| change(1, seq, 1, None)));
    fake.script(|s| s.connections.push_back(steps));
    let h = Harness::start(
        fake,
        MirrorTiming {
            buffer: 4,
            ..timing()
        },
        Some(HUB),
    )
    .await;
    let mut sub = h.mirror.subscribe();
    h.configure();
    tokio::time::timeout(WAIT, async {
        while h.mirror.snapshot().map(|s| s.seq) != Some(35) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the mirror reaches seq 35");

    let seen = until(
        &mut sub,
        |e| matches!(e, MirrorEvent::Snapshot(s) if s.seq == 35),
    )
    .await;
    let mut position: Option<u64> = None;
    for event in &seen {
        match event {
            MirrorEvent::Snapshot(s) => position = Some(s.seq),
            MirrorEvent::Change(c) => {
                assert_eq!(Some(c.seq), position.map(|p| p + 1), "no skipped seq");
                position = Some(c.seq);
            }
            _ => {}
        }
    }
}

// ---- the Hub ----

#[tokio::test]
async fn a_snapshot_of_another_hub_is_never_published() {
    let fake = Fake::default();
    fake.script(|s| s.connections.push_back(vec![snap(1, "s1", 5, None)]));
    // No Hub id yet: a mismatch too.
    let h = Harness::start(fake, timing(), None).await;
    let mut sub = h.mirror.subscribe();
    h.configure();
    let seen = until(&mut sub, is_state(MirrorState::AlarmHubMismatch)).await;
    assert!(!seen.iter().any(is_snapshot));

    h.hub.send(Some("hub-2".into())).unwrap();
    // Wait for the check, not a fixed time: under a loaded test run the
    // reconnect can take longer than a few hundred ms.
    tokio::time::timeout(WAIT, async {
        while h.fake.upgrades() < 2 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("a Hub change is checked again");
    // The new try ends in the same mismatch (hub-2 is not the snapshot's).
    tokio::time::timeout(WAIT, async {
        while h.mirror.status().state != MirrorState::AlarmHubMismatch {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the second try is a mismatch too");
    assert!(h.mirror.snapshot().is_none());

    h.hub.send(Some(HUB.to_ascii_uppercase())).unwrap();
    let seen = until(&mut sub, is_snapshot).await;
    assert!(seen
        .iter()
        .filter(|e| is_snapshot(e))
        .all(|e| matches!(e, MirrorEvent::Snapshot(s) if s.hub_id.as_deref() == Some(HUB))));

    // The relayed Hub moves away: the mirror is dropped, not kept.
    h.hub.send(Some("hub-3".into())).unwrap();
    let seen = until(&mut sub, is_state(MirrorState::AlarmHubMismatch)).await;
    let MirrorEvent::State(state) = seen.last().unwrap() else {
        unreachable!()
    };
    assert!(!state.has_mirror && !state.current);
    assert!(h.mirror.snapshot().is_none());
}

#[tokio::test]
async fn a_hub_change_while_the_definitions_are_read_is_not_published() {
    let fake = Fake::default();
    fake.script(|s| {
        s.connections.push_back(vec![snap(1, "s1", 5, None)]);
        s.definitions_delay_ms = 600;
    });
    let h = Harness::start(fake, timing(), Some(HUB)).await;
    let mut sub = h.mirror.subscribe();
    h.configure();
    // The snapshot passed the Hub check; its GET is still pending.
    tokio::time::timeout(WAIT, async {
        while h.fake.gets() == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    h.hub.send(Some("hub-2".into())).unwrap();
    let seen = until(&mut sub, is_state(MirrorState::AlarmHubMismatch)).await;
    assert!(!seen.iter().any(is_snapshot), "{seen:#?}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(h.mirror.snapshot().is_none());
}

#[tokio::test]
async fn a_hub_change_drops_a_kept_mirror_while_halted() {
    let fake = Fake::default();
    fake.script(|s| {
        s.connections
            .push_back(vec![snap(1, "s1", 5, None), Step::Close(1008)])
    });
    let h = Harness::start(fake, timing(), Some(HUB)).await;
    let mut sub = h.mirror.subscribe();
    h.configure();
    until(&mut sub, is_state(MirrorState::AlarmKeyInvalid)).await;
    let before = h.mirror.status();
    assert!(before.has_mirror && !before.current);

    // Halted: no session watches the Hub, the mirror still goes.
    h.hub.send(Some("hub-2".into())).unwrap();
    let seen = until(
        &mut sub,
        |e| matches!(e, MirrorEvent::State(s) if !s.has_mirror),
    )
    .await;
    let MirrorEvent::State(state) = seen.last().unwrap() else {
        unreachable!()
    };
    assert_eq!(
        state.state,
        MirrorState::AlarmKeyInvalid,
        "the reason stays"
    );
    assert!(state.mirror_generation > before.mirror_generation);
    assert!(h.mirror.snapshot().is_none());
    assert_eq!(h.fake.upgrades(), 1, "still halted");
}

#[tokio::test]
async fn an_old_hub_frame_raced_by_a_hub_change_is_not_published() {
    let fake = Fake::default();
    fake.script(|s| {
        s.connections.push_back(vec![
            snap(1, "s1", 5, None),
            Step::Wait(400),
            change(1, 6, 1, None),
        ])
    });
    let h = Harness::start(fake, timing(), Some(HUB)).await;
    let mut sub = h.mirror.subscribe();
    h.configure();
    until(&mut sub, is_snapshot).await;
    // The Hub moves without waking any watcher: as if the `select!` took
    // the socket's frame first.
    h.hub.send_if_modified(|hub| {
        *hub = Some("hub-2".into());
        false
    });
    let seen = until(&mut sub, is_state(MirrorState::AlarmHubMismatch)).await;
    assert!(
        !seen.iter().any(|e| matches!(e, MirrorEvent::Change(_))),
        "{seen:#?}"
    );
    assert!(h.mirror.snapshot().is_none());
}

// ---- the key ----

#[tokio::test]
async fn a_refusal_queued_with_a_new_setting_halts_a_mirror_of_that_setting() {
    let fake = Fake::default();
    fake.script(|s| s.connections.push_back(vec![snap(1, "s1", 5, None)]));
    let h = Harness::start(fake, timing(), Some(HUB)).await;
    // The refusal is queued right behind the new setting, so the task may
    // take it before the setting's work is first polled.
    for _ in 0..20 {
        let id = h.configure();
        h.mirror.key_refused(id, "refused".into());
        tokio::time::timeout(WAIT, async {
            loop {
                let status = h.mirror.status();
                if status.connection_id == Some(id) && status.state == MirrorState::AlarmKeyInvalid
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("halted under {id:?}: {:?}", h.mirror.status()));
    }
}

#[tokio::test]
async fn a_refused_key_stops_until_the_setting_changes() {
    let fake = Fake::default();
    fake.script(|s| s.refuse = Some(401));
    let h = Harness::start(fake, timing(), Some(HUB)).await;
    let mut sub = h.mirror.subscribe();
    h.configure();
    until(&mut sub, is_state(MirrorState::AlarmKeyInvalid)).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(h.fake.upgrades(), 1, "no reconnect after 401");

    // Close 1008 after a snapshot.
    h.fake.script(|s| {
        s.refuse = None;
        s.connections
            .push_back(vec![snap(1, "s1", 5, None), Step::Close(1008)]);
    });
    h.configure();
    let seen = until(&mut sub, is_state(MirrorState::AlarmKeyInvalid)).await;
    assert!(seen.iter().any(is_snapshot));
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(h.fake.upgrades(), 2, "no reconnect after 1008");
    let status = h.mirror.status();
    assert!(
        status.has_mirror && !status.current,
        "the last mirror stays, not current"
    );

    // 401 on the definitions GET.
    h.fake
        .script(|s| s.definitions.push_back(Defs::Refuse(403)));
    h.configure();
    let seen = until(&mut sub, is_state(MirrorState::AlarmKeyInvalid)).await;
    assert!(!seen.iter().any(is_snapshot));
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(h.fake.upgrades(), 3);
    assert_eq!(h.fake.gets(), 2);
}

// ---- ackMode and the applied version ----

#[tokio::test]
async fn ack_modes_come_from_the_same_version_as_the_mirror() {
    let fake = Fake::default();
    fake.script(|s| {
        s.connections
            .push_back(vec![snap(1, "s1", 5, Some(V1)), change(1, 6, 1, Some(V2))]);
        // Version 2 was applied between the snapshot and the GET.
        s.definitions.push_back(defs(V2, "none"));
        s.definitions.push_back(defs(V1, "none"));
        s.definitions.push_back(defs(V2, "noneWithSound"));
    });
    let h = Harness::start(fake, timing(), Some(HUB)).await;
    let mut sub = h.mirror.subscribe();
    h.configure();
    let seen = until(&mut sub, |e| matches!(e, MirrorEvent::Change(_))).await;
    let mismatch = seen
        .iter()
        .position(is_state(MirrorState::DefinitionsMismatch))
        .expect("the mismatch is shown");
    assert!(!seen[..mismatch].iter().any(is_snapshot), "nothing before");
    assert_eq!(h.fake.upgrades(), 2, "the snapshot was taken again");
    assert_eq!(snapshot_of(&seen).conditions[0].ack_mode, json!("none"));
    let MirrorEvent::Change(change) = seen.last().unwrap() else {
        unreachable!()
    };
    assert_eq!(change.conditions[0].ack_mode, json!("noneWithSound"));
    assert_eq!(h.fake.gets(), 3);
    let mirror = h.mirror.snapshot().unwrap();
    assert_eq!(mirror.applied.unwrap().revision, 2);
    assert_eq!(mirror.conditions[0].ack_mode, json!("noneWithSound"));
}

#[tokio::test]
async fn not_applied_on_both_sides_is_published_and_one_side_is_not() {
    let fake = Fake::default();
    fake.script(|s| {
        s.connections.push_back(vec![snap(1, "s1", 5, Some(V1))]);
        s.connections.push_back(vec![snap(1, "s1", 5, None)]);
        s.definitions.push_back(Defs::NotApplied);
    });
    let h = Harness::start(fake, timing(), Some(HUB)).await;
    let mut sub = h.mirror.subscribe();
    h.configure();
    let seen = until(&mut sub, is_snapshot).await;
    assert!(seen.iter().any(is_state(MirrorState::DefinitionsMismatch)));
    let snapshot = snapshot_of(&seen);
    assert!(snapshot.applied.is_none() && snapshot.conditions.is_empty());
    assert!(h.mirror.status().current);
}

// ---- liveness ----

#[tokio::test]
async fn pings_keep_the_mirror_live_and_silence_makes_it_stale() {
    let fake = Fake::default();
    let mut steps = vec![Step::Wait(300), snap(1, "s1", 5, None)];
    for _ in 0..8 {
        steps.push(Step::Wait(300));
        steps.push(Step::Ping);
    }
    fake.script(|s| {
        s.connections.push_back(steps);
        // The next socket stays silent.
        s.connections.push_back(Vec::new());
    });
    let h = Harness::start(
        fake,
        MirrorTiming {
            stale_limit: Duration::from_secs(1),
            ..timing()
        },
        Some(HUB),
    )
    .await;
    let mut sub = h.mirror.subscribe();
    h.configure();

    // Open, but no snapshot yet: not live.
    let seen = until(&mut sub, is_snapshot).await;
    let awaiting = seen
        .iter()
        .find_map(|e| match e {
            MirrorEvent::State(s) if s.state == MirrorState::AwaitingSnapshot => Some(s),
            _ => None,
        })
        .expect("the open-without-snapshot state");
    assert!(!awaiting.current);
    let live_at = Instant::now();

    let seen = until(&mut sub, is_state(MirrorState::Stale)).await;
    assert!(
        live_at.elapsed() >= Duration::from_millis(2400),
        "pings alone kept it live"
    );
    assert!(!seen.iter().any(|e| matches!(e, MirrorEvent::Change(_))));
    let MirrorEvent::State(stale) = seen.last().unwrap() else {
        unreachable!()
    };
    assert!(stale.has_mirror && !stale.current);
    assert!(stale.last_received_ms.is_some());

    until(&mut sub, is_state(MirrorState::AwaitingSnapshot)).await;
    assert_eq!(h.fake.upgrades(), 2, "a stale stream is opened again");
    let status = h.mirror.status();
    assert!(status.has_mirror && !status.current);
}

#[tokio::test]
async fn pings_without_a_snapshot_do_not_hold_the_socket_open() {
    let fake = Fake::default();
    // Pings every 300 ms, never a snapshot.
    let steps: Vec<Step> = (0..20)
        .flat_map(|_| [Step::Wait(300), Step::Ping])
        .collect();
    fake.script(|s| s.connections.push_back(steps));
    let h = Harness::start(
        fake,
        MirrorTiming {
            stale_limit: Duration::from_secs(1),
            ..timing()
        },
        Some(HUB),
    )
    .await;
    let mut sub = h.mirror.subscribe();
    h.configure();
    let opened = Instant::now();
    let seen = until(&mut sub, is_state(MirrorState::Stale)).await;
    assert!(
        opened.elapsed() < Duration::from_millis(2500),
        "the first snapshot's deadline is not moved by Pings"
    );
    assert!(!seen.iter().any(is_snapshot));
    let MirrorEvent::State(stale) = seen.last().unwrap() else {
        unreachable!()
    };
    assert!(stale
        .reason
        .as_deref()
        .unwrap_or("")
        .contains("no snapshot"));
    until(&mut sub, is_state(MirrorState::AwaitingSnapshot)).await;
    assert!(h.fake.upgrades() >= 2, "opened again");
}
