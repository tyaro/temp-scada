//! Contract tests of the values relay (PR-R2, terminal connection design
//! §3.1, §3.2, §7.1 の 3・8): `GET /api/v1/values` and
//! [`ServerClient::values`], in process, over HTTP and over the LAN's TLS,
//! like `tests/contract.rs`.

mod support;

use std::sync::Arc;
use std::time::Duration;

use scada_server::{
    ErrorCode, HubLinkState, HubReadError, RestHubReader, ServerConfig, ServerCore, ServerEvent,
    TerminalClient, TerminalValues, ValueStream, ValuesChange, ValuesMessage,
    ValuesSnapshotMessage, MAX_TERMINAL_WANTED_TAGS,
};
use support::reader::{hub_status, MockReader};
use support::TempProfile;

#[derive(Clone, Copy)]
enum Way {
    InProcess,
    Http,
    Tls,
}

/// A started core and one terminal's client of it.
async fn start(way: Way, config: ServerConfig) -> (ServerCore, TerminalClient) {
    let core = ServerCore::start(config).expect("start");
    let target = match way {
        Way::InProcess => {
            let client = TerminalClient::Embedded(core.client());
            return (core, client);
        }
        Way::Http => {
            let url = support::serve(&core).await;
            support::target(&core, &url)
        }
        Way::Tls => {
            let (listener, target) = support::serve_lan(&core).await;
            // Serves for the rest of the test, like the loopback router.
            std::mem::forget(listener);
            target
        }
    };
    let client = scada_server::HttpClient::new(&target).expect("client");
    let code = core.issue_enrollment_code().expect("code");
    let registered = client.register(&code, "values").await.expect("register");
    (
        core,
        TerminalClient::Shared(client.with_key(registered.terminal_key)),
    )
}

/// A connected Hub [`support::HUB_A`] read by `core`.
async fn connected(core: &ServerCore) -> MockReader {
    let hub = MockReader::connected();
    core.set_hub_reader(Some(hub.reader()));
    wait_until("the link is connected", || {
        core.status().expect("status").hub.state == HubLinkState::Connected
    })
    .await;
    hub
}

async fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what} in time"));
}

async fn next(values: &mut TerminalValues) -> ValuesMessage {
    tokio::time::timeout(Duration::from_secs(10), values.next_message())
        .await
        .expect("a frame in time")
        .expect("the subscription failed")
        .expect("the subscription ended")
}

/// The next snapshot `accept` takes, skipping every other frame.
async fn snapshot_where(
    values: &mut TerminalValues,
    accept: impl Fn(&ValuesSnapshotMessage) -> bool,
) -> ValuesSnapshotMessage {
    loop {
        if let ValuesMessage::Snapshot(snapshot) = next(values).await {
            if accept(&snapshot) {
                return *snapshot;
            }
        }
    }
}

/// The next change, failing on any other frame.
async fn change(values: &mut TerminalValues) -> ValuesChange {
    match next(values).await {
        ValuesMessage::Values(change) => change,
        other => panic!("expected values, got {other:?}"),
    }
}

fn value(snapshot: &ValuesSnapshotMessage, tag: &str) -> Option<f64> {
    snapshot
        .values
        .as_ref()?
        .values
        .iter()
        .find(|entry| entry.tag == tag)
        .and_then(|entry| entry.v)
}

fn tags(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// Runs a check in process, over HTTP and over TLS.
macro_rules! three_ways {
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

            #[tokio::test]
            async fn tls() {
                super::$check(super::Way::Tls).await;
            }
        }
    };
}

// ---- the checks ----

async fn values_start_with_a_snapshot_then_changes(way: Way) {
    let profile = TempProfile::new();
    let (core, client) = start(way, profile.config()).await;
    let hub = connected(&core).await;
    let mut values = client.values().await.expect("values");

    let ValuesMessage::Snapshot(first) = next(&mut values).await else {
        panic!("the first frame is a snapshot");
    };
    assert_eq!(first.snapshot_seq, 1);
    assert_eq!(first.instance_id, core.instance_id());
    assert!(first.values.is_none() && first.catalog.is_none());

    values.want(tags(&["T1"])).await.expect("want");
    let snapshot = snapshot_where(&mut values, |s| value(s, "T1") == Some(1.5)).await;
    let link = core.status().expect("status").hub;
    assert_eq!(snapshot.hub_id.as_deref(), Some(support::HUB_A));
    assert_eq!(snapshot.hub_generation, link.generation);
    assert_eq!(snapshot.link, link);
    assert_eq!(snapshot.connection.as_deref(), Some("live"));
    let rows: Vec<&str> = snapshot
        .catalog
        .as_ref()
        .expect("catalog")
        .tags
        .iter()
        .map(|row| row.external_name.as_str())
        .collect();
    assert_eq!(rows, ["T1"]);
    assert_eq!(snapshot.values.as_ref().expect("values").values.len(), 1);

    hub.set_value("T1", 2.0);
    let changed = change(&mut values).await;
    assert_eq!(changed.snapshot_seq, snapshot.snapshot_seq);
    assert_eq!(changed.hub_generation, snapshot.hub_generation);
    assert_eq!(changed.instance_id, core.instance_id());
    assert_eq!(changed.values.len(), 1);
    let entry = &changed.values[0];
    assert_eq!(
        (entry.tag.as_str(), entry.v, entry.t),
        ("T1", Some(2.0), 1000)
    );
    assert_eq!(entry.q, banto_tagclient::ValueQuality::Good);

    // Running in an Editor does not stop the relay (§7.1 の 5).
    core.set_in_editor(true);
    hub.set_value("T1", 3.0);
    assert_eq!(change(&mut values).await.values[0].v, Some(3.0));
    core.stop();
}
three_ways!(values_start_with_a_snapshot_then_changes);

async fn a_new_wanted_set_gets_a_new_snapshot(way: Way) {
    let profile = TempProfile::new();
    let (core, client) = start(way, profile.config()).await;
    let _hub = connected(&core).await;
    let mut values = client.values().await.expect("values");
    values.want(tags(&["T1"])).await.expect("want");
    let first = snapshot_where(&mut values, |s| value(s, "T1").is_some()).await;

    values.want(tags(&["T2"])).await.expect("want again");
    let second = snapshot_where(&mut values, |s| value(s, "T2").is_some()).await;
    assert!(second.snapshot_seq > first.snapshot_seq);
    assert_eq!(value(&second, "T1"), None);
    let rows: Vec<&str> = second
        .catalog
        .as_ref()
        .expect("catalog")
        .tags
        .iter()
        .map(|row| row.external_name.as_str())
        .collect();
    assert_eq!(rows, ["T2"]);
    core.stop();
}
three_ways!(a_new_wanted_set_gets_a_new_snapshot);

async fn a_slow_terminal_gets_the_latest_value_per_tag(way: Way) {
    let profile = TempProfile::new();
    let (core, client) = start(way, profile.config()).await;
    let hub = connected(&core).await;
    let mut values = client.values().await.expect("values");
    values.want(tags(&["T1", "T2"])).await.expect("want");
    let snapshot = snapshot_where(&mut values, |s| {
        value(s, "T1").is_some() && value(s, "T2").is_some()
    })
    .await;

    // Within the send interval after the snapshot: only the latest goes.
    for v in [2.0, 3.0, 4.0] {
        hub.set_value("T1", v);
    }
    hub.set_value("T2", 7.0);
    let changed = change(&mut values).await;
    assert_eq!(changed.snapshot_seq, snapshot.snapshot_seq);
    let mut got: Vec<(String, Option<f64>)> = changed
        .values
        .iter()
        .map(|entry| (entry.tag.clone(), entry.v))
        .collect();
    got.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        got,
        [("T1".to_owned(), Some(4.0)), ("T2".to_owned(), Some(7.0))]
    );
    core.stop();
}
three_ways!(a_slow_terminal_gets_the_latest_value_per_tag);

async fn two_terminals_share_one_hub_subscription(way: Way) {
    let profile = TempProfile::new();
    let (core, client) = start(way, profile.config()).await;
    let hub = connected(&core).await;
    let mut a = client.values().await.expect("a");
    let mut b = client.values().await.expect("b");
    a.want(tags(&["T1"])).await.expect("a wants");
    b.want(tags(&["T1"])).await.expect("b wants");
    snapshot_where(&mut a, |s| value(s, "T1").is_some()).await;
    snapshot_where(&mut b, |s| value(s, "T1").is_some()).await;
    tokio::time::sleep(scada_server::RESUBSCRIBE_DELAY * 2).await;
    assert_eq!(hub.subscriptions(), (1, 1), "one subscription for both");

    // Another tag: one new subscription replaces the old one.
    b.want(tags(&["T1", "T2"])).await.expect("b wants more");
    snapshot_where(&mut b, |s| value(s, "T2").is_some()).await;
    wait_until("the old subscription stops", || {
        hub.subscriptions() == (2, 1)
    })
    .await;
    assert_eq!(hub.subscribed()[1], tags(&["T1", "T2"]));
    core.stop();
}
three_ways!(two_terminals_share_one_hub_subscription);

async fn a_tag_nobody_wants_leaves_the_hub_subscription_after_the_grace(way: Way) {
    let profile = TempProfile::new();
    let config = ServerConfig {
        values_grace: Duration::from_millis(1500),
        ..profile.config()
    };
    let (core, client) = start(way, config).await;
    let hub = connected(&core).await;
    let mut values = client.values().await.expect("values");
    values.want(tags(&["T1", "T2"])).await.expect("want");
    snapshot_where(&mut values, |s| value(s, "T2").is_some()).await;
    assert_eq!(hub.subscriptions(), (1, 1));

    values.want(tags(&["T1"])).await.expect("want less");
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(hub.subscriptions(), (1, 1), "T2 stays within the grace");

    wait_until("T2 leaves after the grace", || {
        hub.subscriptions() == (2, 1) && hub.subscribed()[1] == tags(&["T1"])
    })
    .await;
    // T1 is still handed out from the new subscription.
    let snapshot = snapshot_where(&mut values, |s| value(s, "T1").is_some()).await;
    assert_eq!(value(&snapshot, "T2"), None);
    core.stop();
}
three_ways!(a_tag_nobody_wants_leaves_the_hub_subscription_after_the_grace);

async fn a_hub_swap_sends_a_snapshot_with_the_new_hub_id_and_generation(way: Way) {
    let profile = TempProfile::new();
    let (core, client) = start(way, profile.config()).await;
    let hub = connected(&core).await;
    let mut values = client.values().await.expect("values");
    values.want(tags(&["T1"])).await.expect("want");
    let before = snapshot_where(&mut values, |s| value(s, "T1").is_some()).await;
    assert_eq!(before.hub_id.as_deref(), Some(support::HUB_A));

    hub.set_status(Ok(hub_status(Some(support::HUB_B), true)));
    // A query sees the new Hub at once (the watch would within 5 s).
    let _ = client.hub_catalog().await;
    let after = snapshot_where(&mut values, |s| {
        s.hub_id.as_deref() == Some(support::HUB_B) && value(s, "T1").is_some()
    })
    .await;
    assert!(after.hub_generation > before.hub_generation);
    assert!(after.snapshot_seq > before.snapshot_seq);
    assert_eq!(
        after.hub_generation,
        core.status().expect("status").hub.generation
    );
    core.stop();
}
three_ways!(a_hub_swap_sends_a_snapshot_with_the_new_hub_id_and_generation);

async fn resubscribing_for_another_terminal_does_not_advance_the_hub_generation(way: Way) {
    let profile = TempProfile::new();
    let (core, client) = start(way, profile.config()).await;
    let hub = connected(&core).await;
    let mut a = client.values().await.expect("a");
    a.want(tags(&["T1"])).await.expect("a wants");
    let before = snapshot_where(&mut a, |s| value(s, "T1").is_some()).await;

    let mut b = client.values().await.expect("b");
    b.want(tags(&["T2"])).await.expect("b wants");
    snapshot_where(&mut b, |s| value(s, "T2").is_some()).await;
    // A gets a new snapshot of the new subscription, of the same Hub
    // generation.
    let after = snapshot_where(&mut a, |s| {
        s.snapshot_seq > before.snapshot_seq && value(s, "T1").is_some()
    })
    .await;
    assert_eq!(hub.subscriptions().0, 2);
    assert_eq!(after.hub_generation, before.hub_generation);
    assert_eq!(after.hub_id, before.hub_id);
    assert_eq!(
        core.status().expect("status").hub.generation,
        before.hub_generation
    );
    core.stop();
}
three_ways!(resubscribing_for_another_terminal_does_not_advance_the_hub_generation);

async fn values_while_the_hub_is_out_of_reach_carry_the_link_reason(way: Way) {
    let profile = TempProfile::new();
    let (core, client) = start(way, profile.config()).await;
    let hub = MockReader::answering(Err(HubReadError::Unreachable("refused".into())));
    core.set_hub_reader(Some(hub.reader()));
    let mut values = client.values().await.expect("values");
    values.want(tags(&["T1"])).await.expect("want");
    let snapshot = snapshot_where(&mut values, |s| s.link.state == HubLinkState::Unreachable).await;
    assert!(snapshot.values.is_none());
    assert!(snapshot.catalog.is_none());
    assert_eq!(snapshot.hub_id, None);

    // Back: the values come with the Hub.
    hub.set_status(Ok(hub_status(Some(support::HUB_A), true)));
    let _ = client.hub_catalog().await;
    // The subscription made while out of reach stays reconnecting in the
    // mock: a new want makes a live one.
    values.want(tags(&["T1", "T2"])).await.expect("want again");
    let snapshot = snapshot_where(&mut values, |s| value(s, "T2").is_some()).await;
    assert_eq!(snapshot.link.state, HubLinkState::Connected);
    core.stop();
}
three_ways!(values_while_the_hub_is_out_of_reach_carry_the_link_reason);

async fn events_seq_is_not_moved_by_values(way: Way) {
    let profile = TempProfile::new();
    let (core, client) = start(way, profile.config()).await;
    let hub = connected(&core).await;
    let seq = || async {
        match core.subscribe().expect("subscribe").next().await {
            Some(ServerEvent::Snapshot { seq, .. }) => seq,
            other => panic!("expected a snapshot, got {other:?}"),
        }
    };
    let before = seq().await;

    let mut values = client.values().await.expect("values");
    values.want(tags(&["T1"])).await.expect("want");
    snapshot_where(&mut values, |s| value(s, "T1").is_some()).await;
    hub.set_value("T1", 2.0);
    change(&mut values).await;
    values.want(tags(&["T2"])).await.expect("want again");
    snapshot_where(&mut values, |s| value(s, "T2").is_some()).await;

    assert_eq!(seq().await, before, "values do not move the events' seq");
    core.stop();
}
three_ways!(events_seq_is_not_moved_by_values);

async fn too_many_wanted_tags_are_refused(way: Way) {
    let profile = TempProfile::new();
    let (core, client) = start(way, profile.config()).await;
    let _hub = connected(&core).await;
    let names = |prefix: &str, n: usize| -> Vec<String> {
        (0..n).map(|i| format!("{prefix}{i}")).collect()
    };
    let refused = |message: ValuesMessage| match message {
        ValuesMessage::Refused(refused) => refused,
        other => panic!("expected refused, got {other:?}"),
    };

    let mut a = client.values().await.expect("a");
    next(&mut a).await; // the first snapshot
    a.want(names("a", MAX_TERMINAL_WANTED_TAGS + 1))
        .await
        .expect("want");
    assert_eq!(refused(next(&mut a).await).code, ErrorCode::TooManyTags);
    a.want(names("a", MAX_TERMINAL_WANTED_TAGS))
        .await
        .expect("want");

    let mut b = client.values().await.expect("b");
    next(&mut b).await;
    b.want(names("b", MAX_TERMINAL_WANTED_TAGS))
        .await
        .expect("want");
    // 8192 together now: one more is refused, and the set before stays.
    let mut c = client.values().await.expect("c");
    next(&mut c).await;
    c.want(tags(&["T1"])).await.expect("want");
    let refused_c = refused(next(&mut c).await);
    assert_eq!(refused_c.code, ErrorCode::TooManyTags);
    // A tag someone already wants adds nothing.
    c.want(tags(&["a0"])).await.expect("want");
    let ValuesMessage::Snapshot(snapshot) = next(&mut c).await else {
        panic!("a snapshot of the set taken");
    };
    assert!(snapshot.snapshot_seq >= 2);

    // A name that is not a tag's is refused too.
    c.want(tags(&["a,b"])).await.expect("want");
    loop {
        if let ValuesMessage::Refused(refused) = next(&mut c).await {
            assert_eq!(refused.code, ErrorCode::InvalidRequest);
            break;
        }
    }
    core.stop();
}
three_ways!(too_many_wanted_tags_are_refused);

// ---- the key (HTTP and TLS; the embedded terminal has no key) ----

async fn the_values_port_needs_the_key_and_closes_on_revoke(
    core: &ServerCore,
    target: &scada_server::SharedTarget,
) {
    use scada_server::ServerClient;
    let _hub = connected(core).await;
    let keyless = scada_server::HttpClient::new(target).expect("client");
    let error = keyless.values().await.expect_err("no key");
    assert_eq!(error.code, ErrorCode::UnknownTerminal);

    let code = core.issue_enrollment_code().expect("code");
    let registered = keyless.register(&code, "values").await.expect("register");
    let client = keyless.with_key(registered.terminal_key);
    let mut values = TerminalValues::Shared(client.values().await.expect("values"));
    values.want(tags(&["T1"])).await.expect("want");
    snapshot_where(&mut values, |s| value(s, "T1").is_some()).await;

    core.revoke_terminal(registered.terminal_id)
        .expect("revoke");
    let error = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match values.next_message().await {
                Ok(Some(_)) => {}
                Ok(None) => panic!("closed without the revocation"),
                Err(error) => return error,
            }
        }
    })
    .await
    .expect("closed in time");
    assert_eq!(error.code, ErrorCode::UnknownTerminal);
    let error = client.values().await.expect_err("revoked");
    assert_eq!(error.code, ErrorCode::UnknownTerminal);
}

#[tokio::test]
async fn http_the_values_port_needs_the_key_and_closes_on_revoke() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let url = support::serve(&core).await;
    the_values_port_needs_the_key_and_closes_on_revoke(&core, &support::target(&core, &url)).await;
}

#[tokio::test]
async fn tls_the_values_port_needs_the_key_and_closes_on_revoke() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let (_listener, target) = support::serve_lan(&core).await;
    the_values_port_needs_the_key_and_closes_on_revoke(&core, &target).await;
}

// ---- the product's subscription ----

/// The product's reader subscribes with banto's `RestClient::start` to a
/// loopback Hub.
#[tokio::test]
async fn the_rest_reader_subscribes_to_a_loopback_hub() {
    let addr = support::reader::serve_rest_hub("values-test-only-key", support::HUB_A).await;
    let client = move || {
        banto_tagclient::RestClient::with_request_timeout(
            banto_tagclient::Endpoint::new(format!("http://{addr}")).unwrap(),
            banto_tagclient::SecretApiKey::new("values-test-only-key".into()).unwrap(),
            Duration::from_secs(5),
        )
        .unwrap()
    };
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let read = Arc::new(client());
    let reader = RestHubReader::new(Arc::new(move || Some(Arc::clone(&read))))
        .with_feed(Arc::new(move || Some(client())));
    core.set_hub_reader(Some(Arc::new(reader)));

    let terminal = TerminalClient::Embedded(core.client());
    let mut values = terminal.values().await.expect("values");
    values.want(tags(&["T1", "T3"])).await.expect("want");
    let snapshot = snapshot_where(&mut values, |s| {
        value(s, "T1").is_some() && value(s, "T3").is_some()
    })
    .await;
    assert_eq!(snapshot.hub_id.as_deref(), Some(support::HUB_A));
    assert_eq!(snapshot.connection.as_deref(), Some("live"));
    assert_eq!(value(&snapshot, "T1"), Some(1.5));
    assert_eq!(snapshot.catalog.as_ref().expect("catalog").tags.len(), 2);
    core.stop();
}
