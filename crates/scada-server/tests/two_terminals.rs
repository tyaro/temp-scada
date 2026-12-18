//! scada-server core §6 acceptance (1)–(4) with two terminal clients
//! (#315 T2b, #479・#481・#502 owner): the server's own terminal (in
//! process) and shared terminals over HTTP with their keys, writing to a
//! mock Hub. Every case runs for each pair of terminals.
//!
//! (1) A is held before the gate; B's tag is established first; A then
//!     sends nothing.
//! (2) A is held in the gate just before the Hub request; B's tag does not
//!     return established until A is answered; A keeps its own outcome;
//!     after the tag no new write of A starts.
//! (3) A is in flight and B's write waits when the tag C comes: C goes
//!     after A and before B (3a), B is refused `tagged_out` and never
//!     reaches the Hub, C is held for less than A's bound (3b), and A's
//!     answer (uncertain) stays its own.
//! (4) C1 and C2 from the two terminals are established in the order they
//!     came; C2 is not established until it is answered.
mod support;

use std::time::Duration;

use scada_server::{
    ErrorCode, HttpClient, HubAnswer, PlaceTag, RelayOutcome, ServerCore, TerminalClient,
    WRITE_SECTION_BOUND,
};
use support::{serve, target, MockHub, TempProfile};

fn place(equipment: &str, targets: &[&str]) -> PlaceTag {
    PlaceTag {
        project_id: "project-1".into(),
        project_digest: "sha256:0".into(),
        equipment_id: equipment.into(),
        equipment_code: format!("{equipment}-code"),
        targets: targets.iter().map(|t| (*t).to_owned()).collect(),
        reason: "点検中".into(),
    }
}

async fn until_waiting(core: &ServerCore, tags: usize, writes: usize) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while core.write_gate_waiting() != (tags, writes) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("expected {tags} tags and {writes} writes waiting"));
}

async fn until(notify: &tokio::sync::Notify) {
    tokio::time::timeout(Duration::from_secs(5), notify.notified())
        .await
        .expect("the hub was asked");
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    Embedded,
    Shared,
}

const PAIRS: [(Kind, Kind); 3] = [
    (Kind::Shared, Kind::Shared),
    (Kind::Embedded, Kind::Shared),
    (Kind::Shared, Kind::Embedded),
];

/// Terminals A and B of `pair` on `core` (shared ones registered over a
/// loopback URL).
async fn terminals(core: &ServerCore, pair: (Kind, Kind)) -> (TerminalClient, TerminalClient) {
    let url = serve(core).await;
    let mut made = Vec::new();
    for (kind, name) in [(pair.0, "A 端末"), (pair.1, "B 端末")] {
        made.push(match kind {
            Kind::Embedded => TerminalClient::Embedded(core.client()),
            Kind::Shared => {
                let client = HttpClient::new(&target(core, &url)).unwrap();
                let key = support::register(core, &url, name).await.terminal_key;
                TerminalClient::Shared(client.with_key(key))
            }
        });
    }
    let b = made.pop().unwrap();
    (made.pop().unwrap(), b)
}

#[tokio::test]
async fn acceptance_1_a_write_held_before_the_gate_sends_nothing_after_the_tag() {
    for pair in PAIRS {
        let profile = TempProfile::new();
        let core = ServerCore::start(profile.config()).unwrap();
        let (_hub, seen) = support::seen(&core, support::HUB_A).await;
        let hub = MockHub::holding();
        core.set_hub_writer(Some(hub.writer()));
        let (a, b) = terminals(&core, pair).await;
        // A write in flight keeps A before the gate.
        let first = core.client();
        let first = tokio::spawn(async move {
            scada_server::ServerClient::write(&first, &seen.request("e9", "T9", "w-0")).await
        });
        until(&hub.entered).await;
        let a = tokio::spawn(async move { a.write(&seen.request("e1", "T1", "a-1")).await });
        until_waiting(&core, 0, 1).await;
        let tag = tokio::spawn(async move {
            b.place_tag(
                &place("e1", &["T1"]),
                &scada_server::TagOperator::Unauthenticated,
            )
            .await
        });
        until_waiting(&core, 1, 1).await;

        hub.release();
        first.await.unwrap().expect("first write");
        tag.await.unwrap().expect("B's tag");
        let error = a.await.unwrap().unwrap_err();
        assert_eq!(error.code, ErrorCode::TaggedOut, "{pair:?}");
        let calls = hub.calls();
        assert_eq!(calls.len(), 1, "{pair:?}: only the first write");
        assert_eq!(calls[0].correlation_id, "w-0");
    }
}

#[tokio::test]
async fn acceptance_2_a_tag_is_not_established_while_a_waits_just_before_the_hub_request() {
    for pair in PAIRS {
        let profile = TempProfile::new();
        let core = ServerCore::start(profile.config()).unwrap();
        let (_hub, seen) = support::seen(&core, support::HUB_A).await;
        let hub = MockHub::holding_before_the_request();
        core.set_hub_writer(Some(hub.writer()));
        let (a, b) = terminals(&core, pair).await;
        let a_write = {
            let a = a.clone();
            tokio::spawn(async move { a.write(&seen.request("e1", "T1", "a-1")).await })
        };
        // A holds the gate after its record, reading the Hub's id.
        until(&hub.id_entered).await;
        let mut tag = tokio::spawn(async move {
            b.place_tag(
                &place("e1", &["T1"]),
                &scada_server::TagOperator::Unauthenticated,
            )
            .await
        });
        until_waiting(&core, 1, 0).await;
        assert!(
            tokio::time::timeout(Duration::from_millis(200), &mut tag)
                .await
                .is_err(),
            "{pair:?}: B's tag was established before A was answered"
        );
        assert!(core.tags().unwrap().tags.is_empty());
        assert!(hub.calls().is_empty(), "A has not reached the Hub yet");

        hub.release_id();
        // A keeps its own outcome: it was in the gate before the tag.
        let result = a_write.await.unwrap().expect("A");
        assert_eq!(result.outcome, RelayOutcome::Accepted, "{pair:?}");
        tag.await.unwrap().expect("B's tag after A");
        // After B's tag, A starts nothing new.
        let error = a.write(&seen.request("e1", "T1", "a-2")).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::TaggedOut, "{pair:?}");
        assert_eq!(hub.calls().len(), 1, "{pair:?}");
    }
}

#[tokio::test]
async fn acceptance_3_a_tag_goes_after_the_write_in_flight_and_before_the_waiting_one() {
    for pair in PAIRS {
        let profile = TempProfile::new();
        let core = ServerCore::start(profile.config()).unwrap();
        let (_hub, seen) = support::seen(&core, support::HUB_A).await;
        // A's answer is lost at the Hub: it stays uncertain.
        let hub = MockHub::holding_answering(HubAnswer::Uncertain {
            reason: "transport".into(),
            audit_id: None,
        });
        core.set_hub_writer(Some(hub.writer()));
        let (a, b) = terminals(&core, pair).await;
        let a_write = {
            let a = a.clone();
            tokio::spawn(async move { a.write(&seen.request("e9", "T9", "a-1")).await })
        };
        until(&hub.entered).await;
        let b_write = {
            let b = b.clone();
            tokio::spawn(async move { b.write(&seen.request("e1", "T1", "b-1")).await })
        };
        until_waiting(&core, 0, 1).await;
        let c = tokio::spawn(async move {
            a.place_tag(
                &place("e1", &["T1"]),
                &scada_server::TagOperator::Unauthenticated,
            )
            .await
        });
        until_waiting(&core, 1, 1).await;

        let held_since = tokio::time::Instant::now();
        hub.release();
        let a_result = a_write.await.unwrap().expect("A");
        assert_eq!(a_result.outcome, RelayOutcome::Uncertain, "{pair:?}");
        c.await.unwrap().expect("C");
        // (3b) C was held by A for less than A's bound.
        assert!(held_since.elapsed() < WRITE_SECTION_BOUND, "{pair:?}");
        // (3a) B went after C: refused, never at the Hub.
        let error = b_write.await.unwrap().unwrap_err();
        assert_eq!(error.code, ErrorCode::TaggedOut, "{pair:?}");
        let calls = hub.calls();
        assert_eq!(calls.len(), 1, "{pair:?}");
        assert_eq!(calls[0].correlation_id, "a-1");
        let records = core.write_records(10).unwrap();
        assert_eq!(records[0].correlation_id, "b-1");
        assert_eq!(records[0].outcome, RelayOutcome::Refused);
        assert_eq!(records[1].outcome, RelayOutcome::Uncertain);
        drop(b);
    }
}

#[tokio::test]
async fn acceptance_4_tags_from_two_terminals_are_established_in_the_order_they_came() {
    for pair in PAIRS {
        let profile = TempProfile::new();
        let core = ServerCore::start(profile.config()).unwrap();
        let (_hub, seen) = support::seen(&core, support::HUB_A).await;
        let hub = MockHub::holding();
        core.set_hub_writer(Some(hub.writer()));
        let (a, b) = terminals(&core, pair).await;
        let first = core.client();
        let write = tokio::spawn(async move {
            scada_server::ServerClient::write(&first, &seen.request("e9", "T9", "w-0")).await
        });
        until(&hub.entered).await;

        let c1 = tokio::spawn(async move {
            a.place_tag(
                &place("e1", &[]),
                &scada_server::TagOperator::Unauthenticated,
            )
            .await
        });
        until_waiting(&core, 1, 0).await;
        let mut c2 = tokio::spawn(async move {
            b.place_tag(
                &place("e2", &[]),
                &scada_server::TagOperator::Unauthenticated,
            )
            .await
        });
        until_waiting(&core, 2, 0).await;
        // C2 is not established until it is answered.
        assert!(
            tokio::time::timeout(Duration::from_millis(200), &mut c2)
                .await
                .is_err(),
            "{pair:?}"
        );
        assert!(core.tags().unwrap().tags.is_empty());

        hub.release();
        write.await.unwrap().unwrap();
        let first = c1.await.unwrap().unwrap();
        let second = c2.await.unwrap().unwrap();
        assert!(first.placed_at_ms <= second.placed_at_ms, "{pair:?}");
        let history = core.tag_history(10).unwrap();
        assert_eq!(history[1].equipment_id.as_deref(), Some("e1"), "{pair:?}");
        assert_eq!(history[0].equipment_id.as_deref(), Some("e2"), "{pair:?}");
    }
}
