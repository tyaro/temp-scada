//! Contract tests of the server's alarm mirror for terminals (#480 P6b-1b,
//! alarm server connection design §5.1): `GET /api/v1/alarms/stream` and
//! [`ServerClient::alarms`], in process and over HTTP, against a fake
//! alarm server.
//!
//! The fake runs on real sockets, so these tests use real time with wide
//! margins (the mirror waits 1 s before it connects again after `resync`).

mod support;

use std::time::Duration;

use scada_server::{
    AlarmEvents, ErrorCode, HubLinkState, MirrorEvent, MirrorSnapshot, MirrorState, MirrorStatus,
    ServerClient, ServerCore, TerminalAlarms, TerminalClient,
};
use serde_json::json;
use support::alarm::{change, resync, snapshot, FakeAlarmServer, Step, READ_KEY};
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
