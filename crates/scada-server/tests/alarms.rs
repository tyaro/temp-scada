//! Contract tests of the server's alarm mirror for terminals (#480 P6b-1b,
//! alarm server connection design §5.1): `GET /api/v1/alarms/stream` and
//! [`ServerClient::alarms`], in process and over HTTP, against a fake
//! alarm server.
//!
//! The relays of the history and the status (both ways), the Editor's
//! definitions (in process only) and the connection-id guard of the
//! session relays come last (#480 P6b-1b-2b).
//!
//! The fake runs on real sockets, so these tests use real time with wide
//! margins (the mirror waits 1 s before it connects again after `resync`).

mod support;

use std::time::Duration;

use scada_server::{
    AlarmConnectionId, AlarmDefinitionsState, AlarmEvents, AlarmHistoryQuery, AlarmSessionToken,
    AlarmSource, ErrorCode, HubLinkState, HubReadError, MirrorEvent, MirrorSnapshot, MirrorState,
    MirrorStatus, ProvisionalGate, ProvisionalGateStatus, ResyncReason, ServerClient, ServerCore,
    TerminalAlarms, TerminalClient,
};
use serde_json::json;
use support::alarm::{change, resync, snapshot, FakeAlarmServer, Step, HISTORY_ID, READ_KEY};
use support::reader::MockReader;
use support::{TempProfile, HUB_A, HUB_B};

const WAIT: Duration = Duration::from_secs(20);

#[derive(Clone, Copy)]
enum Way {
    InProcess,
    Http,
}

/// A terminal's client of `core`: embedded, or registered over HTTP.
async fn terminal(way: Way, core: &ServerCore) -> TerminalClient {
    match way {
        Way::InProcess => TerminalClient::Embedded(core.client()),
        Way::Http => {
            let url = support::serve(core).await;
            let target = support::target(core, &url);
            let registered = support::register(core, &target.url, "alarms").await;
            let client = scada_server::HttpClient::new(&target).expect("client");
            TerminalClient::Shared(client.with_key(registered.terminal_key))
        }
    }
}

/// A connected Hub [`HUB_A`] read by `core`.
async fn connected(core: &ServerCore) -> MockReader {
    let hub = MockReader::connected();
    core.set_hub_reader(Some(hub.reader()));
    tokio::time::timeout(WAIT, async {
        while core.status().expect("status").hub.state != HubLinkState::Connected {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the link is connected in time");
    hub
}

async fn next(alarms: &mut TerminalAlarms) -> MirrorEvent {
    tokio::time::timeout(WAIT, alarms.next_event())
        .await
        .expect("a frame in time")
        .expect("the subscription failed")
        .expect("the subscription ended")
}

/// The frames up to and including the first that `done` accepts.
async fn until(
    alarms: &mut TerminalAlarms,
    mut done: impl FnMut(&MirrorEvent) -> bool,
) -> Vec<MirrorEvent> {
    let mut seen = Vec::new();
    loop {
        let event = next(alarms).await;
        let last = done(&event);
        seen.push(event);
        if last {
            return seen;
        }
    }
}

fn is_snapshot(event: &MirrorEvent) -> bool {
    matches!(event, MirrorEvent::Snapshot(_))
}

fn is_state(state: MirrorState) -> impl FnMut(&MirrorEvent) -> bool {
    move |event| matches!(event, MirrorEvent::State(s) if s.state == state)
}

fn last_snapshot(seen: &[MirrorEvent]) -> &MirrorSnapshot {
    match seen.last() {
        Some(MirrorEvent::Snapshot(snapshot)) => snapshot,
        other => panic!("not a snapshot: {other:?}"),
    }
}

fn first_state(event: &MirrorEvent) -> &MirrorStatus {
    match event {
        MirrorEvent::State(status) => status,
        other => panic!("the first frame is not the state: {other:?}"),
    }
}

/// Runs a check in process and over HTTP.
macro_rules! two_ways {
    ($check:ident) => {
        mod $check {
            #[tokio::test]
            async fn in_process() {
                super::$check(super::Way::InProcess).await;
            }

            #[tokio::test]
            async fn http() {
                super::$check(super::Way::Http).await;
            }
        }
    };
}

// ---- the checks ----

two_ways!(state_then_snapshot_with_the_upstream_order_then_a_change);
async fn state_then_snapshot_with_the_upstream_order_then_a_change(way: Way) {
    let fake = FakeAlarmServer::default();
    fake.connection(vec![
        snapshot(HUB_A, 7, "s1", 40, 12),
        Step::Wait(300),
        change(7, "s1", 41, 13),
    ]);
    let alarm_url = fake.serve().await;
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let _hub = connected(&core).await;
    let client = terminal(way, &core).await;
    let mut alarms = client.alarms().await.expect("alarms");
    let first = next(&mut alarms).await;
    assert_eq!(first_state(&first).state, MirrorState::NotConfigured);

    let connection = core
        .set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set");
    let seen = until(&mut alarms, is_snapshot).await;
    let snap = last_snapshot(&seen);
    assert_eq!(
        (
            snap.generation,
            snap.session_id.as_str(),
            snap.seq,
            snap.version
        ),
        (7, "s1", 40, 12),
        "the upstream order values pass unchanged"
    );
    assert_eq!(snap.instance_id, core.instance_id());
    assert_eq!(snap.connection_id, connection);
    assert!(snap.mirror_generation > 0);
    assert_eq!(snap.hub_id.as_deref(), Some(HUB_A));
    assert_eq!(snap.conditions.len(), 1);
    assert_eq!(snap.conditions[0].condition.id, "a1");
    assert_eq!(snap.conditions[0].ack_mode, json!("none"));
    let mirror_generation = snap.mirror_generation;

    let seen = until(&mut alarms, |e| matches!(e, MirrorEvent::Change(_))).await;
    let Some(MirrorEvent::Change(change)) = seen.last() else {
        unreachable!()
    };
    assert_eq!((change.generation, change.seq, change.version), (7, 41, 13));
    assert_eq!(change.instance_id, core.instance_id());
    assert_eq!(change.mirror_generation, mirror_generation);
    assert_eq!(change.connection_id, connection);
    assert_eq!(change.events.len(), 1, "the events are passed on");

    // A terminal subscribing now gets the state, then the current mirror.
    let mut late = client.alarms().await.expect("alarms");
    let first = next(&mut late).await;
    let status = first_state(&first);
    assert_eq!(status.state, MirrorState::Live);
    assert!(status.has_mirror && status.current);
    match next(&mut late).await {
        MirrorEvent::Snapshot(snap) => {
            assert_eq!(snap.mirror_generation, mirror_generation);
            assert_eq!((snap.seq, snap.version), (41, 13));
        }
        other => panic!("not the snapshot: {other:?}"),
    }
}

two_ways!(an_upstream_resync_sends_a_new_snapshot_of_a_higher_mirror_generation);
async fn an_upstream_resync_sends_a_new_snapshot_of_a_higher_mirror_generation(way: Way) {
    let fake = FakeAlarmServer::default();
    fake.connection(vec![
        snapshot(HUB_A, 5, "s1", 5, 5),
        Step::Wait(300),
        resync(),
    ]);
    fake.connection(vec![snapshot(HUB_A, 5, "s1", 9, 9)]);
    let alarm_url = fake.serve().await;
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let _hub = connected(&core).await;
    let client = terminal(way, &core).await;
    let mut alarms = client.alarms().await.expect("alarms");
    core.set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set");

    let seen = until(&mut alarms, is_snapshot).await;
    let first = last_snapshot(&seen).mirror_generation;
    let seen = until(&mut alarms, is_snapshot).await;
    assert!(seen.iter().any(
        |e| matches!(e, MirrorEvent::State(s) if s.state == MirrorState::Resyncing && !s.current)
    ));
    let second = last_snapshot(&seen);
    assert!(second.mirror_generation > first);
    assert_eq!(second.seq, 9);
    assert_eq!(fake.upgrades(), 2);
}

two_ways!(a_restarted_server_snapshots_under_another_instance_id);
async fn a_restarted_server_snapshots_under_another_instance_id(way: Way) {
    let fake = FakeAlarmServer::default();
    fake.connection(vec![snapshot(HUB_A, 1, "s1", 3, 3)]);
    let alarm_url = fake.serve().await;
    let profile = TempProfile::new();

    let core = ServerCore::start(profile.config()).expect("start");
    let _hub = connected(&core).await;
    let client = terminal(way, &core).await;
    let mut alarms = client.alarms().await.expect("alarms");
    core.set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set");
    let seen = until(&mut alarms, is_snapshot).await;
    let before = last_snapshot(&seen).instance_id;
    assert_eq!(before, core.instance_id());

    core.stop();
    let ended = tokio::time::timeout(WAIT, async {
        loop {
            match alarms.next_event().await {
                Ok(Some(_)) => {}
                ended => return ended,
            }
        }
    })
    .await
    .expect("the subscription ends in time");
    assert!(
        matches!(ended, Ok(None)),
        "a stop ends the subscription: {ended:?}"
    );

    let core = ServerCore::start(profile.config()).expect("restart");
    let _hub = connected(&core).await;
    let client = terminal(way, &core).await;
    let mut alarms = client.alarms().await.expect("alarms");
    core.set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set");
    let seen = until(&mut alarms, is_snapshot).await;
    let after = last_snapshot(&seen);
    assert_eq!(after.instance_id, core.instance_id());
    assert_ne!(after.instance_id, before, "a new run, a new instanceId");
}

two_ways!(an_alarm_server_of_another_hub_is_not_served);
async fn an_alarm_server_of_another_hub_is_not_served(way: Way) {
    let fake = FakeAlarmServer::default();
    fake.connection(vec![snapshot(HUB_B, 1, "s1", 1, 1)]);
    let alarm_url = fake.serve().await;
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let _hub = connected(&core).await;
    let client = terminal(way, &core).await;
    let mut alarms = client.alarms().await.expect("alarms");
    core.set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set");

    let seen = until(&mut alarms, is_state(MirrorState::AlarmHubMismatch)).await;
    assert!(!seen.iter().any(is_snapshot), "no snapshot: {seen:?}");
    let MirrorEvent::State(status) = seen.last().unwrap() else {
        unreachable!()
    };
    assert!(!status.has_mirror && !status.current);
    // The mirror tries again, and never serves a snapshot of another Hub:
    // neither to this terminal nor to one subscribing now (state first).
    let mut late = client.alarms().await.expect("alarms");
    let first = next(&mut late).await;
    first_state(&first);
    let watched = tokio::time::timeout(Duration::from_millis(1500), async {
        loop {
            tokio::select! {
                event = next(&mut alarms) => assert!(!is_snapshot(&event), "{event:?}"),
                event = next(&mut late) => assert!(!is_snapshot(&event), "{event:?}"),
            }
        }
    })
    .await;
    assert!(watched.is_err());
}

two_ways!(without_a_setting_the_state_is_not_configured);
async fn without_a_setting_the_state_is_not_configured(way: Way) {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let client = terminal(way, &core).await;
    let mut alarms = client.alarms().await.expect("alarms");
    let first = next(&mut alarms).await;
    let status = first_state(&first);
    assert_eq!(status.state, MirrorState::NotConfigured);
    assert_eq!(status.instance_id, core.instance_id());
    assert_eq!(status.connection_id, None);
    assert!(!status.has_mirror && !status.current);
    // The mirror may confirm the state once more as it starts; nothing else.
    let rest = tokio::time::timeout(Duration::from_millis(500), async {
        loop {
            let event = next(&mut alarms).await;
            assert!(
                is_state(MirrorState::NotConfigured)(&event),
                "only the state: {event:?}"
            );
        }
    })
    .await;
    assert!(rest.is_err());
}

two_ways!(a_terminal_that_fell_behind_gets_resync_then_the_latest_snapshot);
async fn a_terminal_that_fell_behind_gets_resync_then_the_latest_snapshot(way: Way) {
    let fake = FakeAlarmServer::default();
    let mut steps = vec![snapshot(HUB_A, 7, "s1", 40, 12), Step::Wait(300)];
    for seq in 41..=60 {
        steps.push(change(7, "s1", seq, seq - 28));
        steps.push(Step::Wait(15));
    }
    fake.connection(steps);
    let alarm_url = fake.serve().await;
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    core.set_alarm_buffer(8);
    let _hub = connected(&core).await;
    // Over HTTP the server sends nothing to the slow terminal for a while;
    // in process it simply does not read.
    core.set_alarm_forward_hold(Duration::from_secs(4));
    let slow_client = terminal(way, &core).await;
    let mut slow = slow_client.alarms().await.expect("alarms");
    core.set_alarm_forward_hold(Duration::ZERO);
    let fast_client = terminal(way, &core).await;
    let mut fast = fast_client.alarms().await.expect("alarms");
    let connection = core
        .set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set");

    let seen = until(
        &mut fast,
        |e| matches!(e, MirrorEvent::Change(c) if c.seq == 60),
    )
    .await;
    assert!(
        !seen.iter().any(|e| matches!(e, MirrorEvent::Resync(_))),
        "the terminal that reads never gets resync: {seen:?}"
    );
    let changes = seen
        .iter()
        .filter(|e| matches!(e, MirrorEvent::Change(_)))
        .count();
    assert_eq!(changes, 20, "every change reaches the terminal that reads");

    let seen = until(&mut slow, is_snapshot).await;
    let at = seen
        .iter()
        .position(|e| matches!(e, MirrorEvent::Resync(_)))
        .unwrap_or_else(|| panic!("no resync: {seen:?}"));
    let MirrorEvent::Resync(resync) = &seen[at] else {
        unreachable!()
    };
    assert_eq!(resync.reason, ResyncReason::Lagged);
    assert_eq!(resync.instance_id, core.instance_id());
    assert_eq!(resync.connection_id, Some(connection));
    // The state, then the mirror of now, right after the resync.
    assert_eq!(seen.len(), at + 3, "{seen:?}");
    assert!(is_state(MirrorState::Live)(&seen[at + 1]), "{seen:?}");
    let snap = last_snapshot(&seen);
    assert_eq!((snap.seq, snap.version), (60, 32), "the latest seq");
    assert_eq!(snap.mirror_generation, resync.mirror_generation);
    assert!(
        !seen[..at]
            .iter()
            .any(|e| matches!(e, MirrorEvent::Change(_) | MirrorEvent::Status(_))),
        "no event of the gap before the resync: {seen:?}"
    );
}

/// An upstream stream of Hub A: a snapshot, then a change every 100 ms.
fn steady_stream_of_hub_a() -> Vec<Step> {
    let mut steps = vec![snapshot(HUB_A, 1, "s1", 1, 1)];
    for seq in 2..300 {
        steps.push(Step::Wait(100));
        steps.push(change(1, "s1", seq, seq));
    }
    steps
}

async fn link_state(core: &ServerCore, done: impl Fn(HubLinkState) -> bool) {
    tokio::time::timeout(WAIT, async {
        while !done(core.status().expect("status").hub.state) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the link state in time");
}

two_ways!(a_short_loss_of_the_same_hub_keeps_the_alarms);
async fn a_short_loss_of_the_same_hub_keeps_the_alarms(way: Way) {
    let fake = FakeAlarmServer::default();
    fake.connection(steady_stream_of_hub_a());
    let alarm_url = fake.serve().await;
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let hub = connected(&core).await;
    let client = terminal(way, &core).await;
    let mut alarms = client.alarms().await.expect("alarms");
    core.set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set");
    let seen = until(&mut alarms, is_snapshot).await;
    let mirror_generation = last_snapshot(&seen).mirror_generation;

    // The same reader loses the Hub, then reaches Hub A again.
    hub.set_status(Err(HubReadError::Unreachable("transport".into())));
    link_state(&core, |s| s != HubLinkState::Connected).await;
    hub.set_status(Ok(support::reader::hub_status(Some(HUB_A), true)));
    link_state(&core, |s| s == HubLinkState::Connected).await;

    let seen = until(&mut alarms, |e| matches!(e, MirrorEvent::Change(_))).await;
    assert!(
        !seen.iter().any(|e| matches!(e, MirrorEvent::State(s)
            if s.state == MirrorState::AlarmHubMismatch || !s.has_mirror)),
        "the mirror stays: {seen:?}"
    );
    let Some(MirrorEvent::Change(change)) = seen.last() else {
        unreachable!()
    };
    assert_eq!(change.mirror_generation, mirror_generation);
}

/// After the Hub link is replaced by `replace`, nothing of Hub A's alarm
/// server is served: the terminal is told `alarm_hub_mismatch` and gets
/// no snapshot or change of it, nor does one subscribing now.
async fn no_alarms_of_hub_a_after(way: Way, replace: impl FnOnce(&ServerCore)) {
    let fake = FakeAlarmServer::default();
    fake.connection(steady_stream_of_hub_a());
    let alarm_url = fake.serve().await;
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let _hub = connected(&core).await;
    let client = terminal(way, &core).await;
    let mut alarms = client.alarms().await.expect("alarms");
    core.set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set");
    until(&mut alarms, |e| matches!(e, MirrorEvent::Change(_))).await;

    replace(&core);
    let seen = until(&mut alarms, is_state(MirrorState::AlarmHubMismatch)).await;
    let MirrorEvent::State(status) = seen.last().unwrap() else {
        unreachable!()
    };
    assert!(!status.has_mirror && !status.current, "{status:?}");
    let mut late = client.alarms().await.expect("alarms");
    let first = next(&mut late).await;
    assert!(!first_state(&first).has_mirror);
    let served = |event: &MirrorEvent| {
        matches!(
            event,
            MirrorEvent::Snapshot(_) | MirrorEvent::Change(_) | MirrorEvent::Status(_)
        )
    };
    let watched = tokio::time::timeout(Duration::from_millis(1500), async {
        loop {
            tokio::select! {
                event = next(&mut alarms) => assert!(!served(&event), "{event:?}"),
                event = next(&mut late) => assert!(!served(&event), "{event:?}"),
            }
        }
    })
    .await;
    assert!(watched.is_err());
}

two_ways!(a_removed_hub_stops_its_alarms);
async fn a_removed_hub_stops_its_alarms(way: Way) {
    no_alarms_of_hub_a_after(way, |core| core.set_hub_reader(None)).await;
}

two_ways!(another_hub_not_reached_yet_serves_no_alarms_of_the_old_one);
async fn another_hub_not_reached_yet_serves_no_alarms_of_the_old_one(way: Way) {
    no_alarms_of_hub_a_after(way, |core| {
        let hub_b = MockReader::answering(Err(HubReadError::Unreachable("transport".into())));
        core.set_hub_reader(Some(hub_b.reader()));
    })
    .await;
}

// ---- the key (HTTP; the embedded terminal has no key) ----

#[tokio::test]
async fn the_alarm_port_needs_the_key_and_closes_on_revoke() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let url = support::serve(&core).await;
    let target = support::target(&core, &url);
    let keyless = scada_server::HttpClient::new(&target).expect("client");
    let error = keyless.alarms().await.expect_err("no key");
    assert_eq!(error.code, ErrorCode::UnknownTerminal);

    let registered = support::register(&core, &target.url, "alarms").await;
    let client = keyless.with_key(registered.terminal_key);
    let mut alarms = TerminalAlarms::Shared(Box::new(client.alarms().await.expect("alarms")));
    let first = next(&mut alarms).await;
    assert_eq!(first_state(&first).state, MirrorState::NotConfigured);

    core.revoke_terminal(registered.terminal_id)
        .expect("revoke");
    let error = tokio::time::timeout(WAIT, async {
        loop {
            match alarms.next_event().await {
                Ok(Some(_)) => {}
                Ok(None) => panic!("closed without the revocation"),
                Err(error) => return error,
            }
        }
    })
    .await
    .expect("closed in time");
    assert_eq!(error.code, ErrorCode::UnknownTerminal);
    let error = client.alarms().await.expect_err("revoked");
    assert_eq!(error.code, ErrorCode::UnknownTerminal);
}

// ---- the relays (#480 P6b-1b-2b, alarm design §3.1, §3.3, §5.3) ----

/// A loopback URL nothing listens on.
async fn dead_url() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    url
}

fn full_query() -> AlarmHistoryQuery {
    AlarmHistoryQuery {
        from: Some(1),
        to: Some(2000),
        kind: Some("acked".into()),
        alarm: Some("a1".into()),
        project: Some("p1".into()),
        before: Some(99),
        limit: Some(50),
        labels: [("class".to_owned(), vec!["major".into(), "minor".into()])].into(),
        label_missing: vec!["class".into()],
    }
}

two_ways!(the_history_reaches_the_terminal_with_its_ids_and_section_2_fields);
async fn the_history_reaches_the_terminal_with_its_ids_and_section_2_fields(way: Way) {
    let fake = FakeAlarmServer::default();
    let alarm_url = fake.serve().await;
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let connection = core
        .set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set");
    let client = terminal(way, &core).await;

    let page = client.alarm_history(&full_query()).await.expect("history");
    assert_eq!(page.connection_id, connection);
    assert_eq!(page.history_id, HISTORY_ID);
    assert_eq!(page.next_before, Some(12));
    let row = &page.events[0];
    assert_eq!(
        (row.seq, row.kind.as_str(), row.actor.as_deref()),
        (12, "acked", Some("op1"))
    );
    assert_eq!(row.project_id.as_deref(), Some("p1"));
    assert_eq!(row.detail, json!({ "note": "n" }));
    assert_eq!(row.labels, Some(json!({ "class": "major" })));
    let encoded = serde_json::to_string(&page).unwrap();
    assert!(!encoded.contains("upstream_only"), "{encoded}");
    assert!(!encoded.contains("unknown_top"), "{encoded}");

    let queries = fake.history_queries();
    for pair in [
        "from=1",
        "to=2000",
        "kind=acked",
        "alarm=a1",
        "project=p1",
        "before=99",
        "limit=50",
        "label.class=major",
        "label.class=minor",
        "label_missing=class",
    ] {
        assert!(queries[0].split('&').any(|p| p == pair), "{queries:?}");
    }
}

two_ways!(an_upstream_400_of_the_history_comes_back_as_it_came);
async fn an_upstream_400_of_the_history_comes_back_as_it_came(way: Way) {
    let fake = FakeAlarmServer::default();
    let alarm_url = fake.serve().await;
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    core.set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set");
    let client = terminal(way, &core).await;

    let query = AlarmHistoryQuery {
        limit: Some(0),
        ..AlarmHistoryQuery::default()
    };
    let error = client.alarm_history(&query).await.expect_err("400");
    assert_eq!(error.code, ErrorCode::AlarmRejected);
    let upstream = error.upstream.expect("the upstream answer");
    assert_eq!(upstream.status, 400);
    assert_eq!(
        upstream.body,
        json!({ "kind": "bad_request", "message": "limit must be 1..=1000", "field": "limit" })
    );
}

#[tokio::test]
async fn the_history_route_keeps_the_upstream_status_and_refuses_unknown_fields() {
    let fake = FakeAlarmServer::default();
    let alarm_url = fake.serve().await;
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    core.set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set");
    let url = support::serve(&core).await;
    let registered = support::register(&core, &url, "history").await;
    let http = reqwest::Client::new();
    let get = |query: &str| {
        http.get(format!("{url}/api/v1/alarms/history?{query}"))
            .bearer_auth(registered.terminal_key.as_str())
            .send()
    };

    let response = get("limit=0").await.expect("answer");
    assert_eq!(response.status().as_u16(), 400);
    let body: serde_json::Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "alarm_rejected");
    assert_eq!(body["error"]["upstream"]["body"]["field"], "limit");

    let response = get("shelved=1").await.expect("answer");
    assert_eq!(response.status().as_u16(), 400);
    let body: serde_json::Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "invalid_request");
    assert!(fake
        .history_queries()
        .iter()
        .all(|q| !q.contains("shelved")));

    let response = http
        .get(format!("{url}/api/v1/alarms/history"))
        .send()
        .await
        .expect("answer");
    assert_eq!(response.status().as_u16(), 401);
}

two_ways!(label_conditions_that_break_the_rules_are_not_sent);
async fn label_conditions_that_break_the_rules_are_not_sent(way: Way) {
    let fake = FakeAlarmServer::default();
    let alarm_url = fake.serve().await;
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    core.set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set");
    let client = terminal(way, &core).await;

    let query = AlarmHistoryQuery {
        labels: [("class".to_owned(), vec!["major".to_owned(); 65])].into(),
        ..AlarmHistoryQuery::default()
    };
    let error = client.alarm_history(&query).await.expect_err("too many");
    assert_eq!(error.code, ErrorCode::InvalidRequest);
    assert!(fake.history_queries().is_empty(), "nothing sent");
}

two_ways!(a_refused_read_key_is_alarm_key_invalid);
async fn a_refused_read_key_is_alarm_key_invalid(way: Way) {
    let fake = FakeAlarmServer::default();
    let alarm_url = fake.serve().await;
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    core.set_alarm_server(&alarm_url, None, "al_not_the_read_key")
        .expect("set");
    let client = terminal(way, &core).await;

    let error = client
        .alarm_history(&AlarmHistoryQuery::default())
        .await
        .expect_err("401");
    assert_eq!(error.code, ErrorCode::AlarmKeyInvalid);
    assert!(error.upstream.is_none());
    let status = client.alarm_status().await.expect("status");
    assert!(status.detail.is_none());
    assert_eq!(
        status.detail_error.map(|e| e.code),
        Some(ErrorCode::AlarmKeyInvalid)
    );
}

two_ways!(without_a_setting_the_relays_are_alarm_not_configured);
async fn without_a_setting_the_relays_are_alarm_not_configured(way: Way) {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let client = terminal(way, &core).await;

    let error = client
        .alarm_history(&AlarmHistoryQuery::default())
        .await
        .expect_err("not configured");
    assert_eq!(error.code, ErrorCode::AlarmNotConfigured);
    let status = client.alarm_status().await.expect("status");
    assert_eq!(status.mirror.state, MirrorState::NotConfigured);
    assert_eq!(status.connection_id, None);
    assert!(status.detail.is_none());
    assert_eq!(
        status.detail_error.map(|e| e.code),
        Some(ErrorCode::AlarmNotConfigured)
    );
}

two_ways!(the_status_has_the_mirror_state_and_the_upstream_detail);
async fn the_status_has_the_mirror_state_and_the_upstream_detail(way: Way) {
    let fake = FakeAlarmServer::default();
    let alarm_url = fake.serve().await;
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let connection = core
        .set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set");
    let client = terminal(way, &core).await;

    let status = tokio::time::timeout(WAIT, async {
        loop {
            let status = client.alarm_status().await.expect("status");
            if status.mirror.connection_id == Some(connection) {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the mirror follows the setting in time");
    assert_ne!(status.mirror.state, MirrorState::NotConfigured);
    assert_eq!(status.connection_id, Some(connection));
    assert!(status.detail_error.is_none(), "{:?}", status.detail_error);
    let detail = status.detail.expect("detail");
    assert_eq!(detail.history_id, HISTORY_ID);
    assert_eq!(detail.engine.state, scada_server::AlarmEngineState::Running);
    assert_eq!(detail.hub.and_then(|h| h.hub_id_matches), Some(true));
    let tls = detail.tls.expect("tls");
    assert!(tls.expires_soon && !tls.expired);
}

two_ways!(an_unreachable_alarm_server_leaves_the_state_without_detail);
async fn an_unreachable_alarm_server_leaves_the_state_without_detail(way: Way) {
    let alarm_url = dead_url().await;
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let connection = core
        .set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set");
    let client = terminal(way, &core).await;

    let status = client.alarm_status().await.expect("the call succeeds");
    assert_eq!(status.connection_id, Some(connection));
    assert!(status.detail.is_none());
    assert_eq!(
        status.detail_error.map(|e| e.code),
        Some(ErrorCode::AlarmUnreachable)
    );
    let error = client
        .alarm_history(&AlarmHistoryQuery::default())
        .await
        .expect_err("unreachable");
    assert_eq!(error.code, ErrorCode::AlarmUnreachable);
}

// ---- a refused read key of a relay reaches the mirror (§5.1) ----

/// A live mirror of `fake` (Hub A) under a new setting, and a terminal's
/// subscription that has seen its snapshot.
async fn live(
    core: &ServerCore,
    alarms: &mut TerminalAlarms,
    fake: &FakeAlarmServer,
) -> AlarmConnectionId {
    fake.connection(vec![snapshot(HUB_A, 1, "s1", 1, 1)]);
    let alarm_url = fake.serve().await;
    let connection = core
        .set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set");
    until(
        alarms,
        |e| matches!(e, MirrorEvent::Snapshot(s) if s.connection_id == connection),
    )
    .await;
    connection
}

/// The mirror stops at `alarm_key_invalid` (the mirror kept, not current)
/// and opens no stream again.
async fn halted_at_key_invalid(alarms: &mut TerminalAlarms, fake: &FakeAlarmServer) {
    let seen = until(alarms, is_state(MirrorState::AlarmKeyInvalid)).await;
    let MirrorEvent::State(status) = seen.last().unwrap() else {
        unreachable!()
    };
    assert!(status.has_mirror && !status.current, "{status:?}");
    let upgrades = fake.upgrades();
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(fake.upgrades(), upgrades, "no stream after the refusal");
}

/// No `alarm_key_invalid` among the events of the next `quiet`.
async fn no_key_invalid_within(alarms: &mut TerminalAlarms, quiet: Duration) {
    let until = tokio::time::Instant::now() + quiet;
    while let Ok(event) = tokio::time::timeout_at(until, alarms.next_event()).await {
        let event = event.expect("subscription").expect("open");
        assert!(!is_state(MirrorState::AlarmKeyInvalid)(&event), "{event:?}");
    }
}

two_ways!(a_refused_history_read_stops_the_live_mirror);
async fn a_refused_history_read_stops_the_live_mirror(way: Way) {
    let fake = FakeAlarmServer::default();
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let _hub = connected(&core).await;
    let client = terminal(way, &core).await;
    let mut alarms = client.alarms().await.expect("alarms");
    live(&core, &mut alarms, &fake).await;

    fake.refuse_reads(401);
    let error = client
        .alarm_history(&AlarmHistoryQuery::default())
        .await
        .expect_err("401");
    assert_eq!(error.code, ErrorCode::AlarmKeyInvalid);
    halted_at_key_invalid(&mut alarms, &fake).await;
}

#[tokio::test]
async fn a_refused_definitions_read_stops_the_live_mirror() {
    let fake = FakeAlarmServer::default();
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let _hub = connected(&core).await;
    let client = TerminalClient::Embedded(core.client());
    let mut alarms = client.alarms().await.expect("alarms");
    live(&core, &mut alarms, &fake).await;

    fake.refuse_reads(403);
    let error = client.alarm_definitions().await.expect_err("403");
    assert_eq!(error.code, ErrorCode::AlarmKeyInvalid);
    halted_at_key_invalid(&mut alarms, &fake).await;
}

#[tokio::test]
async fn a_late_refusal_of_an_old_connection_leaves_the_new_one_live() {
    let old_fake = FakeAlarmServer::default();
    let new_fake = FakeAlarmServer::default();
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let _hub = connected(&core).await;
    let client = TerminalClient::Embedded(core.client());
    let mut alarms = client.alarms().await.expect("alarms");
    live(&core, &mut alarms, &old_fake).await;

    old_fake.refuse_reads(401);
    let mut held = old_fake.hold_next_read();
    let query = AlarmHistoryQuery::default();
    let (read, new) = tokio::join!(client.alarm_history(&query), async {
        held.arrived().await;
        let new = live(&core, &mut alarms, &new_fake).await;
        held.release();
        new
    });
    assert_eq!(read.expect_err("401").code, ErrorCode::AlarmKeyInvalid);
    no_key_invalid_within(&mut alarms, Duration::from_millis(1500)).await;
    let status = client.alarm_status().await.expect("status");
    assert_eq!(status.mirror.connection_id, Some(new));
    assert_eq!(status.mirror.state, MirrorState::Live);
    assert!(status.mirror.current);
}

// ---- one status is one connection's ----

#[tokio::test]
async fn a_status_read_across_a_switch_never_mixes_two_connections() {
    let old_fake = FakeAlarmServer::default();
    let new_fake = FakeAlarmServer::default();
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let _hub = connected(&core).await;
    let client = TerminalClient::Embedded(core.client());
    let mut alarms = client.alarms().await.expect("alarms");
    let old = live(&core, &mut alarms, &old_fake).await;

    let mut held = old_fake.hold_next_read();
    let (status, new) = tokio::join!(client.alarm_status(), async {
        held.arrived().await;
        let new = live(&core, &mut alarms, &new_fake).await;
        held.release();
        new
    });
    let status = status.expect("status");
    assert_eq!(status.connection_id, Some(old));
    assert_eq!(status.mirror.connection_id, Some(old));
    assert!(status.detail.is_none(), "the old detail is dropped");
    assert_eq!(
        status.detail_error.map(|e| e.code),
        Some(ErrorCode::AlarmConnectionChanged)
    );

    let status = client.alarm_status().await.expect("status again");
    assert_eq!(status.connection_id, Some(new));
    assert_eq!(status.mirror.connection_id, Some(new));
    assert!(status.detail.is_some(), "{:?}", status.detail_error);
}

#[tokio::test]
async fn a_stalled_alarm_server_still_gives_a_shared_terminal_its_status() {
    let fake = FakeAlarmServer::default();
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let _hub = connected(&core).await;
    // A shared terminal with the default timeouts.
    let client = terminal(Way::Http, &core).await;
    let mut alarms = client.alarms().await.expect("alarms");
    let id = live(&core, &mut alarms, &fake).await;

    // The alarm server takes the request and never answers.
    let _held = fake.hold_next_read();
    let status = client
        .alarm_status()
        .await
        .expect("the scada-server answers before the terminal gives up");
    assert_eq!(status.connection_id, Some(id));
    assert!(status.detail.is_none());
    assert_eq!(
        status.detail_error.map(|e| e.code),
        Some(ErrorCode::AlarmUnreachable)
    );
}

// ---- the definitions: the Editor's, in process only (§3.1) ----

#[tokio::test]
async fn the_editor_reads_the_applied_version_with_its_etag_and_connection() {
    let fake = FakeAlarmServer::default();
    let alarm_url = fake.serve().await;
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let _hub = connected(&core).await;
    let connection = core
        .set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set");

    let read = core
        .client()
        .alarm_definitions()
        .await
        .expect("definitions");
    assert_eq!(read.connection_id, connection);
    assert_eq!(read.hub_id, HUB_A);
    match read.state {
        AlarmDefinitionsState::Applied(version) => {
            assert_eq!(
                (
                    version.project_id.as_str(),
                    version.revision,
                    version.hash.as_str()
                ),
                ("p1", 1, "h1")
            );
            assert_eq!(version.etag, "\"e\"");
            assert_eq!(version.definitions.len(), 1);
        }
        other => panic!("not applied: {other:?}"),
    }

    fake.set_not_applied();
    let read = TerminalClient::Embedded(core.client())
        .alarm_definitions()
        .await
        .expect("definitions");
    assert_eq!(read.state, AlarmDefinitionsState::NotApplied);
    assert_eq!(read.connection_id, connection);
}

#[tokio::test]
async fn a_shared_terminal_has_no_way_to_the_definitions() {
    let fake = FakeAlarmServer::default();
    let alarm_url = fake.serve().await;
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let _hub = connected(&core).await;
    core.set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set");
    let client = terminal(Way::Http, &core).await;
    let error = client.alarm_definitions().await.expect_err("shared");
    assert_eq!(error.code, ErrorCode::NotEmbedded);

    let url = support::serve(&core).await;
    let registered = support::register(&core, &url, "defs").await;
    let http = reqwest::Client::new();
    for path in [
        "/api/v1/alarms/definitions",
        &format!("/api/v1/definitions/{HUB_A}"),
    ] {
        let response = http
            .get(format!("{url}{path}"))
            .bearer_auth(registered.terminal_key.as_str())
            .send()
            .await
            .expect("answer");
        assert_eq!(response.status().as_u16(), 404, "{path}");
    }
}

// ---- the connection-id guard of the session relays (§3.3) ----

const TOKEN: &str = "banto_session_token_secret_0123";

#[tokio::test]
async fn a_stale_connection_id_sends_nothing_to_the_alarm_server() {
    let fake = FakeAlarmServer::default();
    let alarm_url = fake.serve().await;
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let token = AlarmSessionToken::new(TOKEN).expect("token");
    assert!(!format!("{token:?}").contains(TOKEN));

    let old = core
        .set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set");
    let current = core
        .set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set again");
    assert_ne!(old, current);
    let error = core
        .relay_alarm_session(
            old,
            "POST",
            "/api/v1/alarms/ack",
            &token,
            Some(b"{}".to_vec()),
        )
        .await
        .expect_err("stale");
    assert_eq!(error.code, ErrorCode::AlarmConnectionChanged);
    assert!(!format!("{error} {error:?}").contains(TOKEN));

    core.clear_alarm_server();
    let error = core
        .relay_alarm_session(current, "POST", "/api/v1/alarms/ack", &token, None)
        .await
        .expect_err("removed");
    assert_eq!(error.code, ErrorCode::AlarmConnectionChanged);
    assert!(fake.relayed().is_empty(), "{:?}", fake.relayed());
}

#[tokio::test]
async fn the_current_connection_id_relays_with_the_token_and_the_banto_marker() {
    let fake = FakeAlarmServer::default();
    let alarm_url = fake.serve().await;
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let token = AlarmSessionToken::new(TOKEN).expect("token");
    let current = core
        .set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set");

    let body = br#"{"items":[{"id":"a1","occurrence":"o1","recurrence":1}]}"#.to_vec();
    let answer = core
        .relay_alarm_session(
            current,
            "POST",
            "/api/v1/alarms/ack",
            &token,
            Some(body.clone()),
        )
        .await
        .expect("relayed");
    assert_eq!(answer.status, 200);
    assert_eq!(answer.etag.as_deref(), Some("\"relayed\""));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&answer.body).unwrap(),
        json!({ "results": [] })
    );
    let relayed = fake.relayed();
    assert_eq!(relayed.len(), 1);
    let request = &relayed[0];
    assert_eq!(
        (request.method.as_str(), request.path.as_str()),
        ("POST", "/api/v1/alarms/ack")
    );
    assert_eq!(
        request.authorization.as_deref(),
        Some(&*format!("Bearer {TOKEN}"))
    );
    assert_eq!(request.banto_client.as_deref(), Some("banto"));
    assert_eq!(request.body, body);

    // An alarm server that does not answer: the error does not name the token.
    let dead = core
        .set_alarm_server(&dead_url().await, None, READ_KEY)
        .expect("set");
    let error = core
        .relay_alarm_session(dead, "POST", "/api/v1/alarms/ack", &token, None)
        .await
        .expect_err("unreachable");
    assert_eq!(error.code, ErrorCode::AlarmUnreachable);
    assert!(!format!("{error} {error:?}").contains(TOKEN));
}

two_ways!(the_alarm_source_is_in_the_state_and_the_status);
/// The stored alarm source reaches every terminal (shared ones cannot read
/// the setting file) in the mirror's state and in `alarm_status` (#480
/// P6b-2b); a change is a new state of the same mirror generation, and a
/// restarted server carries the stored source.
async fn the_alarm_source_is_in_the_state_and_the_status(way: Way) {
    let profile = TempProfile::new();
    let keys = std::sync::Arc::new(scada_server::MemoryAlarmKeys::default());
    let core = ServerCore::start(profile.config()).expect("start");
    core.use_alarm_keys(keys.clone()).expect("keys");
    let client = terminal(way, &core).await;
    let mut alarms = client.alarms().await.expect("alarms");
    let first = first_state(&next(&mut alarms).await).clone();
    assert_eq!(first.alarm_source, AlarmSource::Provisional);
    let text = serde_json::to_string(&first).unwrap();
    assert!(text.contains("\"alarmSource\":\"provisional\""), "{text}");

    core.set_alarm_source(AlarmSource::AlarmServer)
        .expect("source");
    let seen = until(&mut alarms, |event| {
        matches!(event, MirrorEvent::State(s) if s.alarm_source == AlarmSource::AlarmServer)
    })
    .await;
    let MirrorEvent::State(switched) = seen.last().unwrap() else {
        unreachable!()
    };
    assert_eq!(switched.mirror_generation, first.mirror_generation);
    let status = client.alarm_status().await.expect("status");
    assert_eq!(status.mirror.alarm_source, AlarmSource::AlarmServer);
    drop(alarms);
    drop(client);
    drop(core);

    let core = ServerCore::start(profile.config()).expect("restart");
    core.use_alarm_keys(keys).expect("keys");
    let client = terminal(way, &core).await;
    let mut alarms = client.alarms().await.expect("alarms");
    assert_eq!(
        first_state(&next(&mut alarms).await).alarm_source,
        AlarmSource::AlarmServer
    );
}

two_ways!(the_provisional_gate_is_in_the_state_and_a_change_notifies);
/// The embedding host's provisional-Engine gate reaches every terminal in
/// the mirror's state (#480 P6b-5c, design §5.1): `null` before the host
/// reports one, camelCase on the wire, a change is a new state of the same
/// mirror generation, and one set before a terminal subscribed is in its
/// first state.
async fn the_provisional_gate_is_in_the_state_and_a_change_notifies(way: Way) {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let client = terminal(way, &core).await;
    let mut alarms = client.alarms().await.expect("alarms");
    let first = first_state(&next(&mut alarms).await).clone();
    assert_eq!(first.provisional_gate, None);
    let text = serde_json::to_string(&first).unwrap();
    assert!(text.contains("\"provisionalGate\":null"), "{text}");

    let pending = ProvisionalGateStatus {
        gate: ProvisionalGate::PendingUnverified,
        switch_pending: true,
        reason: Some("alarm_unreachable".into()),
    };
    core.set_provisional_gate(Some(pending.clone()));
    let seen = until(
        &mut alarms,
        |event| matches!(event, MirrorEvent::State(s) if s.provisional_gate.is_some()),
    )
    .await;
    let MirrorEvent::State(changed) = seen.last().unwrap() else {
        unreachable!()
    };
    assert_eq!(changed.provisional_gate.as_ref(), Some(&pending));
    assert_eq!(changed.mirror_generation, first.mirror_generation);
    let wire = serde_json::to_value(changed).unwrap();
    assert_eq!(
        wire["provisionalGate"],
        json!({
            "gate": "pendingUnverified",
            "switchPending": true,
            "reason": "alarm_unreachable",
        })
    );
    let status = client.alarm_status().await.expect("status");
    assert_eq!(status.mirror.provisional_gate.as_ref(), Some(&pending));

    // Another terminal subscribing later starts from it.
    let later = terminal(way, &core).await;
    let mut later_alarms = later.alarms().await.expect("alarms");
    assert_eq!(
        first_state(&next(&mut later_alarms).await).provisional_gate,
        Some(pending)
    );

    core.set_provisional_gate(None);
    until(
        &mut alarms,
        |event| matches!(event, MirrorEvent::State(s) if s.provisional_gate.is_none()),
    )
    .await;
}
