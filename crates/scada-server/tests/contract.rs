//! Contract tests of [`ServerClient`] (design §4, §7 S9b-1).
//!
//! Every check is a function over a [`Fixture`]; the in-process client and
//! the HTTP client (S9b-3, a registered terminal on a loopback router; S9b-4a,
//! the same over the LAN listener's TLS with the pinned certificate) run the
//! same functions.

mod support;

use std::fs;
use std::future::Future;
use std::time::Duration;

use scada_server::{
    CheckWrite, PlaceTag, RemoveTag, TagEventKind, TagoutState, WriteCheck, EMBEDDED_TERMINAL_NAME,
    MAX_TAG_HISTORY_ROWS,
};
use scada_server::{
    CursorStep, ErrorCode, EventStream, HttpClient, InProcessClient, ResnapshotReason,
    ServerClient, ServerConfig, ServerCore, ServerError, ServerEvent, ServerPhase, ServerState,
    SubscriptionCursor, SERVICE_FILE,
};
use scada_server::{
    HubLink, HubLinkState, HubReadError, HubReadRequest, HubReader, ReadTogetherError,
    RestHubReader, StateChange,
};
use scada_server::{RelayOutcome, WriteValue};
use support::reader::{hub_status, MockReader};
use support::{MockHub, TempProfile};

/// A started core and a client connected to it.
struct Running<C> {
    core: ServerCore,
    client: C,
}

trait Fixture {
    type Client: ServerClient;

    /// The name the server records this client's terminal by.
    fn terminal_name(&self) -> &'static str;

    fn start(
        &self,
        config: ServerConfig,
    ) -> impl Future<Output = Result<Running<Self::Client>, ServerError>>;
}

struct InProcessFixture;

impl Fixture for InProcessFixture {
    type Client = InProcessClient;

    fn terminal_name(&self) -> &'static str {
        EMBEDDED_TERMINAL_NAME
    }

    async fn start(&self, config: ServerConfig) -> Result<Running<InProcessClient>, ServerError> {
        let core = ServerCore::start(config)?;
        let client = core.client();
        Ok(Running { core, client })
    }
}

/// A terminal registered over HTTP by a pairing, holding its key.
struct HttpFixture;

impl Fixture for HttpFixture {
    type Client = HttpClient;

    fn terminal_name(&self) -> &'static str {
        "contract"
    }

    async fn start(&self, config: ServerConfig) -> Result<Running<HttpClient>, ServerError> {
        let core = ServerCore::start(config)?;
        let url = support::serve(&core).await;
        let client = HttpClient::new(&support::target(&core, &url))?;
        let registered = support::register(&core, &url, "contract").await;
        let client = client.with_key(registered.terminal_key);
        Ok(Running { core, client })
    }
}

/// The same terminal over the LAN route: HTTPS and WSS with the pinned
/// certificate (S9b-4a, design §5.1).
struct TlsFixture;

impl Fixture for TlsFixture {
    type Client = HttpClient;

    fn terminal_name(&self) -> &'static str {
        "contract"
    }

    async fn start(&self, config: ServerConfig) -> Result<Running<HttpClient>, ServerError> {
        let core = ServerCore::start(config)?;
        let (listener, target) = support::serve_lan(&core).await;
        // Serves for the rest of the test, like the loopback router.
        std::mem::forget(listener);
        let client = HttpClient::new(&target)?;
        let registered = support::register(&core, &target.url, "contract").await;
        let client = client.with_key(registered.terminal_key);
        Ok(Running { core, client })
    }
}

async fn next<E: EventStream>(events: &mut E) -> ServerEvent {
    events
        .next_event()
        .await
        .expect("the subscription failed")
        .expect("the subscription ended")
}

fn refused<T>(result: Result<T, ServerError>, what: &str) -> ServerError {
    match result {
        Ok(_) => panic!("{what}: expected an error"),
        Err(error) => error,
    }
}

// ---- checks over any fixture ----

async fn a_second_start_on_the_same_profile_is_refused<F: Fixture>(fixture: &F) {
    let profile = TempProfile::new();
    let first = fixture.start(profile.config()).await.expect("first start");

    let second = refused(fixture.start(profile.config()).await, "second start");
    assert_eq!(second.code, ErrorCode::AlreadyRunning);
    // The refused start must not disturb the running one.
    first.client.status().await.expect("first still answers");

    first.core.stop();
    let again = fixture
        .start(profile.config())
        .await
        .expect("start after stop");
    again.core.stop();
}

async fn the_service_id_survives_a_restart_and_the_instance_id_does_not<F: Fixture>(fixture: &F) {
    let profile = TempProfile::new();
    let first = fixture.start(profile.config()).await.expect("first start");
    let before = first.client.status().await.expect("status");
    assert_eq!(before.phase, ServerPhase::Commissioning);
    assert_eq!(before.version, env!("CARGO_PKG_VERSION"));
    // The test routers record no URL; the LAN listener records its own.
    assert!(
        before.listen.iter().all(|url| url.starts_with("https://")),
        "{:?}",
        before.listen
    );
    assert_eq!(before.service_id, first.core.service_id());
    assert_eq!(before.instance_id, first.core.instance_id());
    assert!(profile.path().join(SERVICE_FILE).is_file());
    first.core.stop();

    let second = fixture.start(profile.config()).await.expect("second start");
    let after = second.client.status().await.expect("status");
    assert_eq!(after.service_id, before.service_id);
    assert_ne!(after.instance_id, before.instance_id);
    second.core.stop();
}

async fn a_corrupt_service_file_is_left_untouched<F: Fixture>(fixture: &F) {
    let cases: [&[u8]; 4] = [
        b"",
        b"{ not json",
        br#"{ "formatVersion": 2, "serviceId": "0190a0b0-0000-7000-8000-000000000001" }"#,
        // A v4 UUID: not an id this server created.
        br#"{ "formatVersion": 1, "serviceId": "9b2f7c1e-3a4d-4e5f-8a6b-7c8d9e0f1a2b" }"#,
    ];
    for body in cases {
        let profile = TempProfile::new();
        fs::create_dir_all(profile.path()).unwrap();
        let file = profile.path().join(SERVICE_FILE);
        fs::write(&file, body).unwrap();

        let error = refused(fixture.start(profile.config()).await, "refused");
        assert_eq!(error.code, ErrorCode::ProfileCorrupt, "{error}");
        assert_eq!(fs::read(&file).unwrap(), body);
        // The exclusion is released after the refused start.
        fs::remove_file(&file).unwrap();
        fixture
            .start(profile.config())
            .await
            .expect("start")
            .core
            .stop();
    }
}

async fn the_subscription_starts_with_a_snapshot_then_changes<F: Fixture>(fixture: &F) {
    let profile = TempProfile::new();
    let running = fixture.start(profile.config()).await.expect("start");
    running.core.post_notice(Some("a".into())).unwrap();

    let mut events = running.client.subscribe().await.expect("subscribe");
    let mut cursor = SubscriptionCursor::new();

    let first = next(&mut events).await;
    assert_eq!(cursor.accept(&first), CursorStep::Replace);
    let mut state: ServerState = match first {
        ServerEvent::Snapshot {
            instance_id,
            seq,
            state,
        } => {
            assert_eq!(instance_id, running.core.instance_id());
            assert_eq!(seq, 1);
            assert_eq!(state.notice.as_deref(), Some("a"));
            state
        }
        other => panic!("expected a snapshot, got {other:?}"),
    };

    assert_eq!(running.core.post_notice(Some("b".into())).unwrap(), 2);
    assert_eq!(running.core.post_notice(None).unwrap(), 3);
    for expected_seq in [2, 3] {
        let event = next(&mut events).await;
        assert_eq!(event.seq(), expected_seq);
        assert_eq!(cursor.accept(&event), CursorStep::Apply);
        if let ServerEvent::Change { change, .. } = &event {
            state.apply(change);
        }
    }
    assert_eq!(state.notice, None);
    assert_eq!(cursor.seq(), Some(3));
    running.core.stop();
}

async fn a_skipped_seq_leads_to_a_new_snapshot<F: Fixture>(fixture: &F) {
    let profile = TempProfile::new();
    let mut config = profile.config();
    config.event_capacity = 2;
    let running = fixture.start(config).await.expect("start");

    let mut events = running.client.subscribe().await.expect("subscribe");
    let mut cursor = SubscriptionCursor::new();
    assert_eq!(cursor.accept(&next(&mut events).await), CursorStep::Replace);

    // More changes than the subscriber's buffer: the oldest are lost.
    for n in 1..=5 {
        running.core.post_notice(Some(format!("n{n}"))).unwrap();
    }
    let event = next(&mut events).await;
    assert!(
        matches!(
            cursor.accept(&event),
            CursorStep::Resnapshot(ResnapshotReason::SeqGap { expected: 1, .. })
        ),
        "{event:?}"
    );

    let mut events = running.client.subscribe().await.expect("subscribe again");
    match next(&mut events).await {
        ServerEvent::Snapshot { seq, state, .. } => {
            assert_eq!(seq, 5);
            assert_eq!(state.notice.as_deref(), Some("n5"));
        }
        other => panic!("expected a snapshot, got {other:?}"),
    }
    running.core.stop();
}

async fn a_new_instance_leads_to_a_new_snapshot<F: Fixture>(fixture: &F) {
    let profile = TempProfile::new();
    let first = fixture.start(profile.config()).await.expect("first start");
    let mut events = first.client.subscribe().await.expect("subscribe");
    let mut cursor = SubscriptionCursor::new();
    assert_eq!(cursor.accept(&next(&mut events).await), CursorStep::Replace);
    let first_client = first.client;
    first.core.stop();

    // The stopped core ends the subscription and refuses requests.
    assert!(events.next_event().await.expect("clean end").is_none());
    let stopped = refused(first_client.status().await, "stopped");
    assert_eq!(stopped.code, ErrorCode::ServerStopped);

    let second = fixture.start(profile.config()).await.expect("second start");
    let mut events = second.client.subscribe().await.expect("subscribe");
    let snapshot = next(&mut events).await;
    second.core.post_notice(Some("x".into())).unwrap();
    let change = next(&mut events).await;

    // A change from the new instance does not continue the old position,
    // even though its seq would.
    assert_eq!(
        cursor.accept(&change),
        CursorStep::Resnapshot(ResnapshotReason::InstanceChanged)
    );
    assert_eq!(cursor.accept(&snapshot), CursorStep::Replace);
    assert_eq!(cursor.instance_id(), Some(second.core.instance_id()));
    assert_eq!(cursor.accept(&change), CursorStep::Apply);
    second.core.stop();
}

/// A stop ends the subscription: nothing after the stop is delivered, and
/// the stream ends cleanly instead of waiting. Over HTTP, events already on
/// the wire before the stop may still arrive (the in-process client discards
/// them too, see [`in_process_a_stop_discards_unread_events`]).
async fn a_stop_ends_the_subscription<F: Fixture>(fixture: &F) {
    let profile = TempProfile::new();
    let running = fixture.start(profile.config()).await.expect("start");
    let mut events = running.client.subscribe().await.expect("subscribe");
    next(&mut events).await;
    running.core.post_notice(Some("a".into())).unwrap();
    running.core.post_notice(Some("b".into())).unwrap();
    running.core.stop();
    let mut last = 0;
    loop {
        let event = tokio::time::timeout(Duration::from_secs(5), events.next_event())
            .await
            .expect("the subscription must end after the stop")
            .expect("clean end");
        match event {
            Some(event) => {
                assert!(event.seq() > last && event.seq() <= 2, "{event:?}");
                last = event.seq();
            }
            None => break,
        }
    }
}

/// In process, a stop ends the subscription at once: unread events (the
/// snapshot, or changes already buffered) are discarded, not delivered first.
async fn a_stop_discards_unread_events<F: Fixture>(fixture: &F) {
    let profile = TempProfile::new();

    // Nothing read yet: not even the snapshot comes out after the stop.
    let running = fixture.start(profile.config()).await.expect("start");
    let mut unread = running.client.subscribe().await.expect("subscribe");
    running.core.stop();
    assert!(unread.next_event().await.expect("clean end").is_none());

    // The snapshot read, two changes buffered and unread.
    let running = fixture.start(profile.config()).await.expect("restart");
    let mut events = running.client.subscribe().await.expect("subscribe");
    next(&mut events).await;
    running.core.post_notice(Some("a".into())).unwrap();
    running.core.post_notice(Some("b".into())).unwrap();
    running.core.stop();
    assert!(events.next_event().await.expect("clean end").is_none());
}

async fn tags_are_placed_checked_and_removed<F: Fixture>(fixture: &F) {
    let profile = TempProfile::new();
    let running = fixture.start(profile.config()).await.expect("start");
    let client = &running.client;
    let place = PlaceTag {
        project_id: "project-1".into(),
        project_digest: "sha256:0".into(),
        equipment_id: "e1".into(),
        equipment_code: "P-101".into(),
        targets: vec!["T1".into()],
        reason: "  点検中 ".into(),
    };
    let tag = client
        .place_tag(&place, &scada_server::TagOperator::Unauthenticated)
        .await
        .expect("place");
    assert_eq!(tag.reason, "点検中");
    assert_eq!(tag.placed_from.name, fixture.terminal_name());

    let list = client.tags().await.expect("list");
    assert_eq!(list.tagout, TagoutState::Ready);
    assert_eq!(list.tags, std::slice::from_ref(&tag));
    let check = |equipment: &str, target: &str| CheckWrite {
        project_id: "project-1".into(),
        equipment_id: equipment.into(),
        target: target.into(),
    };
    assert_eq!(
        client.check_write(&check("e1", "X")).await.expect("check"),
        WriteCheck::TaggedOut {
            tag: Box::new(tag.clone())
        }
    );
    assert_eq!(
        client.check_write(&check("e2", "X")).await.expect("check"),
        WriteCheck::Clear
    );

    // An identifier the terminal did not resolve is refused, not `clear`,
    // while a resolved target without a tag is `clear` (#489 owner).
    let too_long = "x".repeat(scada_server::MAX_TAG_FIELD_CHARS + 1);
    for (project, equipment, target) in [
        ("", "e2", "X"),
        ("project-1", "", "X"),
        ("project-1", "e2", ""),
        ("project-1", "e2", "  "),
        ("project-1", "e2", "X\n"),
        ("project-1", "e2", too_long.as_str()),
    ] {
        let request = CheckWrite {
            project_id: project.into(),
            equipment_id: equipment.into(),
            target: target.into(),
        };
        let error = refused(client.check_write(&request).await, "unresolved");
        assert_eq!(error.code, ErrorCode::InvalidRequest, "{request:?}");
    }

    // Refusals come back with their code, the same over every client.
    let error = refused(
        client
            .place_tag(&place, &scada_server::TagOperator::Unauthenticated)
            .await,
        "placed twice",
    );
    assert_eq!(error.code, ErrorCode::AlreadyTagged);
    let error = refused(
        client
            .place_tag(
                &PlaceTag {
                    reason: " ".into(),
                    ..place.clone()
                },
                &scada_server::TagOperator::Unauthenticated,
            )
            .await,
        "empty reason",
    );
    assert_eq!(error.code, ErrorCode::InvalidRequest);
    let remove = |tag_id| RemoveTag {
        project_id: "project-1".into(),
        equipment_id: "e1".into(),
        tag_id,
        reason: None,
    };
    let other = scada_server::TagId::generate();
    let error = refused(
        client
            .remove_tag(&remove(other), &scada_server::TagOperator::Unauthenticated)
            .await,
        "another tag",
    );
    assert_eq!(error.code, ErrorCode::TagChanged);

    let removed = client
        .remove_tag(&remove(tag.id), &scada_server::TagOperator::Unauthenticated)
        .await
        .expect("remove");
    assert_eq!(removed.id, tag.id);
    assert!(client.tags().await.expect("list").tags.is_empty());
    assert_eq!(
        client.check_write(&check("e1", "T1")).await.expect("check"),
        WriteCheck::Clear
    );

    // placed, refused (already tagged), refused (tag changed), removed; the
    // malformed request is not recorded.
    let history = client.tag_history(10).await.expect("history");
    let kinds: Vec<_> = history.iter().map(|e| e.kind).collect();
    assert_eq!(
        kinds,
        [
            TagEventKind::Removed,
            TagEventKind::Refused,
            TagEventKind::Refused,
            TagEventKind::Placed
        ]
    );
    assert!(history
        .iter()
        .all(|e| e.terminal.name == fixture.terminal_name()));
    assert_eq!(client.tag_history(1).await.expect("history").len(), 1);
    let error = refused(
        client.tag_history(MAX_TAG_HISTORY_ROWS + 1).await,
        "too many rows",
    );
    assert_eq!(error.code, ErrorCode::InvalidRequest);
    running.core.stop();
}

// ---- the in-process client ----

async fn writes_are_relayed_or_refused<F: Fixture>(fixture: &F) {
    let profile = TempProfile::new();
    let running = fixture.start(profile.config()).await.expect("start");
    let (core, client) = (&running.core, &running.client);
    let (_hub, seen) = support::seen(core, support::HUB_A).await;

    // No writer yet: refused, nothing sent.
    let error = refused(
        client.write(&seen.request("e1", "T1", "w-1")).await,
        "without a writer",
    );
    assert_eq!(error.code, ErrorCode::HubUnavailable);

    let hub = MockHub::accepting();
    core.set_hub_writer(Some(hub.writer()));
    let mut request = seen.request("e1", "T1", "w-2");
    request.value = WriteValue::Bool(true);
    let result = client.write(&request).await.expect("write");
    assert_eq!(result.outcome, RelayOutcome::Accepted);
    assert_eq!(result.audit_id, Some(7));
    let records = core.write_records(10).expect("records");
    assert_eq!(records[0].id, result.relay_id);
    assert_eq!(records[0].terminal.name, fixture.terminal_name());
    assert_eq!(records[0].value, WriteValue::Bool(true));
    let sent = hub.calls();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].on_behalf_of,
        format!("山田（{}）", fixture.terminal_name())
    );

    let error = refused(client.write(&request).await, "the same record id");
    assert_eq!(error.code, ErrorCode::AlreadyRelayed);

    // The Hub the terminal checked travels with the request: another one
    // than the writer's is refused unsent (S9b-5b).
    let mut elsewhere = seen.request("e1", "T1", "w-4");
    elsewhere.hub_id = support::HUB_B.into();
    let error = refused(client.write(&elsewhere).await, "another Hub");
    assert_eq!(error.code, ErrorCode::HubMismatch);

    client
        .place_tag(
            &PlaceTag {
                project_id: "project-1".into(),
                project_digest: "sha256:0".into(),
                equipment_id: "e1".into(),
                equipment_code: "P-101".into(),
                targets: vec!["T1".into()],
                reason: "点検中".into(),
            },
            &scada_server::TagOperator::Unauthenticated,
        )
        .await
        .expect("place");
    let error = refused(
        client.write(&seen.request("e1", "T1", "w-3")).await,
        "tagged out",
    );
    assert_eq!(error.code, ErrorCode::TaggedOut);
    let error = refused(
        client.write(&seen.request("e1", "T1", "bad id")).await,
        "an invalid record id",
    );
    assert_eq!(error.code, ErrorCode::InvalidRequest);
    assert_eq!(hub.calls().len(), 1, "nothing else reached the Hub");
}

// ---- the confirmation bound to the Hub (§7.1 の 7) ----

/// A server restarted under the same Hub: its Hub generation may count to
/// the same number again, so only the `instanceId` refuses a confirmation
/// made before the restart. Nothing is sent until the terminal confirms
/// again on the new start's values.
async fn a_write_with_an_old_instance_is_not_sent<F: Fixture>(fixture: &F) {
    let profile = TempProfile::new();
    let first = fixture.start(profile.config()).await.expect("first start");
    let (_hub, old) = support::seen(&first.core, support::HUB_A).await;
    first.core.stop();

    let second = fixture.start(profile.config()).await.expect("second start");
    let (core, client) = (&second.core, &second.client);
    let (_hub, now) = support::seen(core, support::HUB_A).await;
    assert_eq!(
        (now.hub_id, now.generation),
        (old.hub_id, old.generation),
        "the same Hub and the same generation number after the restart"
    );
    let hub = MockHub::accepting();
    core.set_hub_writer(Some(hub.writer()));
    let error = refused(client.write(&old.request("e1", "T1", "w-1")).await, "old");
    assert_eq!(error.code, ErrorCode::HubMismatch);
    assert!(hub.calls().is_empty(), "nothing from the old confirmation");

    let result = client
        .write(&now.request("e1", "T1", "w-2"))
        .await
        .expect("confirmed again");
    assert_eq!(result.outcome, RelayOutcome::Accepted);
    assert_eq!(hub.calls().len(), 1);
    second.core.stop();
}

/// The same Hub met again (lost and back): the generation advanced, so a
/// confirmation made before is refused even if its notice has not reached
/// the terminal.
async fn a_write_with_an_old_hub_generation_is_not_sent<F: Fixture>(fixture: &F) {
    let profile = TempProfile::new();
    let running = fixture.start(profile.config()).await.expect("start");
    let (core, client) = (&running.core, &running.client);
    let (reader, old) = support::seen(core, support::HUB_A).await;
    let hub = MockHub::accepting();
    core.set_hub_writer(Some(hub.writer()));

    reader.set_status(Err(HubReadError::Unreachable("transport".into())));
    refused(client.hub_catalog().await, "lost");
    reader.set_status(Ok(hub_status(Some(support::HUB_A), true)));
    let back = client.hub_catalog().await.expect("back");
    assert_eq!(back.hub_id, support::HUB_A);
    assert_eq!(back.hub_generation, old.generation + 1);

    let error = refused(client.write(&old.request("e1", "T1", "w-1")).await, "old");
    assert_eq!(error.code, ErrorCode::HubMismatch);
    assert!(hub.calls().is_empty(), "nothing from the old confirmation");

    let now = support::Seen {
        generation: back.hub_generation,
        ..old
    };
    let result = client
        .write(&now.request("e1", "T1", "w-2"))
        .await
        .expect("confirmed again");
    assert_eq!(result.outcome, RelayOutcome::Accepted);
    assert_eq!(hub.calls().len(), 1);
}

/// Another Hub with a tag of the same external name: a confirmation made
/// on the old Hub's values is never sent to the new one.
async fn a_write_confirmed_on_the_old_hub_is_not_sent_to_the_new_one<F: Fixture>(fixture: &F) {
    let profile = TempProfile::new();
    let running = fixture.start(profile.config()).await.expect("start");
    let (core, client) = (&running.core, &running.client);
    let (reader, old) = support::seen(core, support::HUB_A).await;
    let hub_b = MockHub {
        hub_id: Some(support::HUB_B.into()),
        ..MockHub::accepting()
    };
    // The server is moved to Hub B (both its reader and its writer).
    reader.set_status(Ok(hub_status(Some(support::HUB_B), true)));
    core.set_hub_writer(Some(hub_b.writer()));
    let new = client.hub_catalog().await.expect("the new Hub");
    assert_eq!(new.hub_id, support::HUB_B);
    assert!(new.catalog.tags.iter().any(|row| row.external_name == "T1"));

    let error = refused(
        client.write(&old.request("e1", "T1", "w-1")).await,
        "old Hub",
    );
    assert_eq!(error.code, ErrorCode::HubMismatch);
    assert!(hub_b.calls().is_empty(), "nothing reached the new Hub");

    let now = support::Seen {
        instance_id: new.instance_id,
        hub_id: support::HUB_B,
        generation: new.hub_generation,
    };
    let result = client
        .write(&now.request("e1", "T1", "w-2"))
        .await
        .expect("confirmed on the new Hub");
    assert_eq!(result.outcome, RelayOutcome::Accepted);
    assert_eq!(hub_b.calls().len(), 1);
}

/// A request without the Hub its confirmation saw is malformed: refused
/// before any record, nothing sent. (The HTTP body without the fields at
/// all is in `http.rs`.)
async fn a_write_without_the_hub_binding_is_invalid<F: Fixture>(fixture: &F) {
    let profile = TempProfile::new();
    let running = fixture.start(profile.config()).await.expect("start");
    let (core, client) = (&running.core, &running.client);
    let (_hub, seen) = support::seen(core, support::HUB_A).await;
    let hub = MockHub::accepting();
    core.set_hub_writer(Some(hub.writer()));
    let mut blank = seen.request("e1", "T1", "w-1");
    blank.hub_id = String::new();
    let error = refused(client.write(&blank).await, "no hubId");
    assert_eq!(error.code, ErrorCode::InvalidRequest);
    assert!(hub.calls().is_empty());
    assert!(core.write_records(10).expect("records").is_empty());
}

#[tokio::test]
async fn in_process_a_write_with_an_old_instance_is_not_sent() {
    a_write_with_an_old_instance_is_not_sent(&InProcessFixture).await;
}

#[tokio::test]
async fn http_a_write_with_an_old_instance_is_not_sent() {
    a_write_with_an_old_instance_is_not_sent(&HttpFixture).await;
}

#[tokio::test]
async fn tls_a_write_with_an_old_instance_is_not_sent() {
    a_write_with_an_old_instance_is_not_sent(&TlsFixture).await;
}

#[tokio::test]
async fn in_process_a_write_with_an_old_hub_generation_is_not_sent() {
    a_write_with_an_old_hub_generation_is_not_sent(&InProcessFixture).await;
}

#[tokio::test]
async fn http_a_write_with_an_old_hub_generation_is_not_sent() {
    a_write_with_an_old_hub_generation_is_not_sent(&HttpFixture).await;
}

#[tokio::test]
async fn tls_a_write_with_an_old_hub_generation_is_not_sent() {
    a_write_with_an_old_hub_generation_is_not_sent(&TlsFixture).await;
}

#[tokio::test]
async fn in_process_a_write_confirmed_on_the_old_hub_is_not_sent_to_the_new_one() {
    a_write_confirmed_on_the_old_hub_is_not_sent_to_the_new_one(&InProcessFixture).await;
}

#[tokio::test]
async fn http_a_write_confirmed_on_the_old_hub_is_not_sent_to_the_new_one() {
    a_write_confirmed_on_the_old_hub_is_not_sent_to_the_new_one(&HttpFixture).await;
}

#[tokio::test]
async fn tls_a_write_confirmed_on_the_old_hub_is_not_sent_to_the_new_one() {
    a_write_confirmed_on_the_old_hub_is_not_sent_to_the_new_one(&TlsFixture).await;
}

#[tokio::test]
async fn in_process_a_write_without_the_hub_binding_is_invalid() {
    a_write_without_the_hub_binding_is_invalid(&InProcessFixture).await;
}

#[tokio::test]
async fn http_a_write_without_the_hub_binding_is_invalid() {
    a_write_without_the_hub_binding_is_invalid(&HttpFixture).await;
}

#[tokio::test]
async fn tls_a_write_without_the_hub_binding_is_invalid() {
    a_write_without_the_hub_binding_is_invalid(&TlsFixture).await;
}

#[tokio::test]
async fn in_process_writes_are_relayed_or_refused() {
    writes_are_relayed_or_refused(&InProcessFixture).await;
}

#[tokio::test]
async fn http_writes_are_relayed_or_refused() {
    writes_are_relayed_or_refused(&HttpFixture).await;
}

#[tokio::test]
async fn tls_writes_are_relayed_or_refused() {
    writes_are_relayed_or_refused(&TlsFixture).await;
}

#[tokio::test]
async fn in_process_a_second_start_on_the_same_profile_is_refused() {
    a_second_start_on_the_same_profile_is_refused(&InProcessFixture).await;
}

#[tokio::test]
async fn in_process_the_service_id_survives_a_restart_and_the_instance_id_does_not() {
    the_service_id_survives_a_restart_and_the_instance_id_does_not(&InProcessFixture).await;
}

#[tokio::test]
async fn in_process_a_corrupt_service_file_is_left_untouched() {
    a_corrupt_service_file_is_left_untouched(&InProcessFixture).await;
}

#[tokio::test]
async fn in_process_the_subscription_starts_with_a_snapshot_then_changes() {
    the_subscription_starts_with_a_snapshot_then_changes(&InProcessFixture).await;
}

#[tokio::test]
async fn in_process_a_skipped_seq_leads_to_a_new_snapshot() {
    a_skipped_seq_leads_to_a_new_snapshot(&InProcessFixture).await;
}

#[tokio::test]
async fn in_process_a_new_instance_leads_to_a_new_snapshot() {
    a_new_instance_leads_to_a_new_snapshot(&InProcessFixture).await;
}

#[tokio::test]
async fn in_process_a_stop_ends_the_subscription() {
    a_stop_ends_the_subscription(&InProcessFixture).await;
}

#[tokio::test]
async fn in_process_a_stop_discards_unread_events() {
    a_stop_discards_unread_events(&InProcessFixture).await;
}

// ---- the HTTP client (S9b-3) ----

#[tokio::test]
async fn http_a_second_start_on_the_same_profile_is_refused() {
    a_second_start_on_the_same_profile_is_refused(&HttpFixture).await;
}

#[tokio::test]
async fn http_the_service_id_survives_a_restart_and_the_instance_id_does_not() {
    the_service_id_survives_a_restart_and_the_instance_id_does_not(&HttpFixture).await;
}

#[tokio::test]
async fn http_a_corrupt_service_file_is_left_untouched() {
    a_corrupt_service_file_is_left_untouched(&HttpFixture).await;
}

#[tokio::test]
async fn http_the_subscription_starts_with_a_snapshot_then_changes() {
    the_subscription_starts_with_a_snapshot_then_changes(&HttpFixture).await;
}

#[tokio::test]
async fn http_a_skipped_seq_leads_to_a_new_snapshot() {
    a_skipped_seq_leads_to_a_new_snapshot(&HttpFixture).await;
}

#[tokio::test]
async fn http_a_new_instance_leads_to_a_new_snapshot() {
    a_new_instance_leads_to_a_new_snapshot(&HttpFixture).await;
}

#[tokio::test]
async fn http_a_stop_ends_the_subscription() {
    a_stop_ends_the_subscription(&HttpFixture).await;
}

#[tokio::test]
async fn in_process_tags_are_placed_checked_and_removed() {
    tags_are_placed_checked_and_removed(&InProcessFixture).await;
}

#[tokio::test]
async fn http_tags_are_placed_checked_and_removed() {
    tags_are_placed_checked_and_removed(&HttpFixture).await;
}

#[tokio::test]
async fn tls_a_second_start_on_the_same_profile_is_refused() {
    a_second_start_on_the_same_profile_is_refused(&TlsFixture).await;
}

#[tokio::test]
async fn tls_the_service_id_survives_a_restart_and_the_instance_id_does_not() {
    the_service_id_survives_a_restart_and_the_instance_id_does_not(&TlsFixture).await;
}

#[tokio::test]
async fn tls_a_corrupt_service_file_is_left_untouched() {
    a_corrupt_service_file_is_left_untouched(&TlsFixture).await;
}

#[tokio::test]
async fn tls_the_subscription_starts_with_a_snapshot_then_changes() {
    the_subscription_starts_with_a_snapshot_then_changes(&TlsFixture).await;
}

#[tokio::test]
async fn tls_a_skipped_seq_leads_to_a_new_snapshot() {
    a_skipped_seq_leads_to_a_new_snapshot(&TlsFixture).await;
}

#[tokio::test]
async fn tls_a_new_instance_leads_to_a_new_snapshot() {
    a_new_instance_leads_to_a_new_snapshot(&TlsFixture).await;
}

#[tokio::test]
async fn tls_a_stop_ends_the_subscription() {
    a_stop_ends_the_subscription(&TlsFixture).await;
}

#[tokio::test]
async fn tls_tags_are_placed_checked_and_removed() {
    tags_are_placed_checked_and_removed(&TlsFixture).await;
}

// ---- the Hub reads through the server (PR-R1) ----

fn read_request(tags: &[&str]) -> HubReadRequest {
    HubReadRequest {
        tags: tags.iter().map(|t| (*t).to_owned()).collect(),
    }
}

/// The next change of the server's Hub link, skipping other changes.
async fn next_hub_change<E: EventStream>(events: &mut E) -> HubLink {
    loop {
        let event = tokio::time::timeout(Duration::from_secs(5), next(events))
            .await
            .expect("a Hub change in time");
        if let ServerEvent::Change {
            change: StateChange::Hub { hub },
            ..
        } = event
        {
            return hub;
        }
    }
}

async fn the_hub_catalog_comes_with_its_hub_id<F: Fixture>(fixture: &F) {
    let profile = TempProfile::new();
    let running = fixture.start(profile.config()).await.expect("start");
    let (core, client) = (&running.core, &running.client);
    let hub = MockReader::connected();
    core.set_hub_reader(Some(hub.reader()));

    let catalog = client.hub_catalog().await.expect("catalog");
    assert_eq!(catalog.hub_id, support::HUB_A);
    let names: Vec<&str> = catalog
        .catalog
        .tags
        .iter()
        .map(|t| t.external_name.as_str())
        .collect();
    assert_eq!(names, ["T1", "T2", "T3"]);
    let status = client.status().await.expect("status");
    assert_eq!(status.hub.state, HubLinkState::Connected);
    assert_eq!(status.hub.hub_id.as_deref(), Some(support::HUB_A));
    assert_eq!(catalog.hub_generation, status.hub.generation);

    // A read answers only the catalog rows of the names asked.
    let read = client
        .hub_read(&read_request(&["T2", "missing"]))
        .await
        .expect("read");
    assert_eq!(read.hub_id, support::HUB_A);
    assert_eq!(read.hub_generation, catalog.hub_generation);
    assert_eq!(read.catalog.tags.len(), 1);
    assert_eq!(read.catalog.tags[0].external_name, "T2");
    assert_eq!(read.values.values.len(), 2);
    assert_eq!(hub.script().value_reads, [vec!["T2", "missing"]]);

    let error = refused(client.hub_read(&read_request(&[])).await, "no tags");
    assert_eq!(error.code, ErrorCode::InvalidRequest);
    let error = refused(client.hub_read(&read_request(&["a,b"])).await, "a comma");
    assert_eq!(error.code, ErrorCode::InvalidRequest);
}

async fn a_hub_out_of_reach_is_hub_unreachable_not_unsupported<F: Fixture>(fixture: &F) {
    let profile = TempProfile::new();
    let running = fixture.start(profile.config()).await.expect("start");
    let (core, client) = (&running.core, &running.client);
    let hub = MockReader::answering(Err(HubReadError::Unreachable("transport".into())));
    core.set_hub_reader(Some(hub.reader()));

    let error = refused(client.hub_catalog().await, "out of reach");
    assert_eq!(error.code, ErrorCode::HubUnreachable);
    let error = refused(
        client.hub_read(&read_request(&["T1"])).await,
        "out of reach",
    );
    assert_eq!(error.code, ErrorCode::HubUnreachable);
    assert_eq!(
        client.status().await.unwrap().hub.state,
        HubLinkState::Unreachable
    );

    hub.set_status(Err(HubReadError::KeyInvalid("unauthorized".into())));
    let error = refused(client.hub_catalog().await, "a refused key");
    assert_eq!(error.code, ErrorCode::HubKeyInvalid);
    assert_eq!(
        client.status().await.unwrap().hub.state,
        HubLinkState::KeyInvalid
    );
    assert!(hub.script().value_reads.is_empty(), "no values were read");
}

async fn a_hub_without_the_contract_is_hub_unsupported<F: Fixture>(fixture: &F) {
    let profile = TempProfile::new();
    let running = fixture.start(profile.config()).await.expect("start");
    let (core, client) = (&running.core, &running.client);
    let hub = MockReader::answering(Ok(hub_status(Some(support::HUB_A), false)));
    core.set_hub_reader(Some(hub.reader()));

    let error = refused(client.hub_catalog().await, "no contract");
    assert_eq!(error.code, ErrorCode::HubUnsupported);
    let link = client.status().await.unwrap().hub;
    assert_eq!(link.state, HubLinkState::Unsupported);
    assert_eq!(link.hub_id.as_deref(), Some(support::HUB_A));

    // The contract without a `hub_id` cannot be tied to one Hub.
    hub.set_status(Ok(hub_status(None, true)));
    let error = refused(client.hub_read(&read_request(&["T1"])).await, "no hub_id");
    assert_eq!(error.code, ErrorCode::HubUnidentified);
    assert_eq!(
        client.status().await.unwrap().hub.state,
        HubLinkState::Unidentified
    );
    assert!(hub.script().value_reads.is_empty(), "no values were read");
}

async fn a_hub_swapped_between_the_reads_is_hub_changed<F: Fixture>(fixture: &F) {
    let profile = TempProfile::new();
    let running = fixture.start(profile.config()).await.expect("start");
    let (core, client) = (&running.core, &running.client);
    let hub = MockReader::connected();
    core.set_hub_reader(Some(hub.reader()));
    let first = client.hub_catalog().await.expect("catalog");

    hub.script().status_after_catalog = Some(hub_status(Some(support::HUB_B), true));
    let error = refused(client.hub_read(&read_request(&["T1"])).await, "swapped");
    assert_eq!(error.code, ErrorCode::HubChanged);

    let again = client.hub_catalog().await.expect("catalog of the new Hub");
    assert_eq!(again.hub_id, support::HUB_B);
    assert_eq!(again.hub_generation, first.hub_generation + 1);
}

async fn the_status_and_events_say_why_the_hub_is_not_reached<F: Fixture>(fixture: &F) {
    let profile = TempProfile::new();
    let running = fixture.start(profile.config()).await.expect("start");
    let (core, client) = (&running.core, &running.client);
    let mut events = client.subscribe().await.expect("subscribe");
    let link = match next(&mut events).await {
        ServerEvent::Snapshot { state, .. } => state.hub,
        other => panic!("expected a snapshot, got {other:?}"),
    };
    assert_eq!(link.state, HubLinkState::NoReader);
    assert_eq!(client.status().await.unwrap().hub, link);

    // The watch reads the status at once: the reason shows without a query.
    let hub = MockReader::answering(Err(HubReadError::Unreachable("transport".into())));
    core.set_hub_reader(Some(hub.reader()));
    let set = next_hub_change(&mut events).await;
    assert_eq!(set.state, HubLinkState::Unknown);
    assert_eq!(set.generation, link.generation + 1);
    let watched = next_hub_change(&mut events).await;
    assert_eq!(watched.state, HubLinkState::Unreachable);
    assert_eq!(watched.generation, set.generation);
    assert_eq!(client.status().await.unwrap().hub, watched);

    hub.set_status(Ok(hub_status(Some(support::HUB_A), true)));
    client.hub_catalog().await.expect("catalog");
    let connected = next_hub_change(&mut events).await;
    assert_eq!(connected.state, HubLinkState::Connected);
    assert_eq!(connected.hub_id.as_deref(), Some(support::HUB_A));

    core.set_hub_reader(None);
    let none = next_hub_change(&mut events).await;
    assert_eq!(none.state, HubLinkState::NoReader);
    let error = refused(client.hub_catalog().await, "no reader");
    assert_eq!(error.code, ErrorCode::HubNoReader);
}

async fn a_new_hub_id_advances_the_hub_generation<F: Fixture>(fixture: &F) {
    let profile = TempProfile::new();
    let running = fixture.start(profile.config()).await.expect("start");
    let (core, client) = (&running.core, &running.client);
    let hub = MockReader::connected();
    core.set_hub_reader(Some(hub.reader()));
    let first = client.hub_catalog().await.expect("catalog").hub_generation;
    // The same Hub read again keeps its generation.
    let same = client.hub_catalog().await.expect("catalog").hub_generation;
    assert_eq!(same, first);

    hub.set_status(Ok(hub_status(Some(support::HUB_B), true)));
    let other = client.hub_catalog().await.expect("catalog");
    assert_eq!(other.hub_id, support::HUB_B);
    assert_eq!(other.hub_generation, first + 1);

    // Lost and back: the generation advances once.
    hub.set_status(Err(HubReadError::Unreachable("transport".into())));
    refused(client.hub_catalog().await, "lost");
    let back = client.hub_catalog().await;
    assert_eq!(refused(back, "still lost").code, ErrorCode::HubUnreachable);
    hub.set_status(Ok(hub_status(Some(support::HUB_B), true)));
    let back = client.hub_catalog().await.expect("back");
    assert_eq!(back.hub_generation, first + 2);

    // A replaced reader advances it, even for the same Hub.
    core.set_hub_reader(Some(hub.reader()));
    let replaced = client.hub_catalog().await.expect("replaced");
    assert_eq!(replaced.hub_id, support::HUB_B);
    assert_eq!(replaced.hub_generation, first + 3);
}

#[tokio::test]
async fn in_process_the_hub_catalog_comes_with_its_hub_id() {
    the_hub_catalog_comes_with_its_hub_id(&InProcessFixture).await;
}

#[tokio::test]
async fn http_the_hub_catalog_comes_with_its_hub_id() {
    the_hub_catalog_comes_with_its_hub_id(&HttpFixture).await;
}

#[tokio::test]
async fn tls_the_hub_catalog_comes_with_its_hub_id() {
    the_hub_catalog_comes_with_its_hub_id(&TlsFixture).await;
}

#[tokio::test]
async fn in_process_a_hub_out_of_reach_is_hub_unreachable_not_unsupported() {
    a_hub_out_of_reach_is_hub_unreachable_not_unsupported(&InProcessFixture).await;
}

#[tokio::test]
async fn http_a_hub_out_of_reach_is_hub_unreachable_not_unsupported() {
    a_hub_out_of_reach_is_hub_unreachable_not_unsupported(&HttpFixture).await;
}

#[tokio::test]
async fn tls_a_hub_out_of_reach_is_hub_unreachable_not_unsupported() {
    a_hub_out_of_reach_is_hub_unreachable_not_unsupported(&TlsFixture).await;
}

#[tokio::test]
async fn in_process_a_hub_without_the_contract_is_hub_unsupported() {
    a_hub_without_the_contract_is_hub_unsupported(&InProcessFixture).await;
}

#[tokio::test]
async fn http_a_hub_without_the_contract_is_hub_unsupported() {
    a_hub_without_the_contract_is_hub_unsupported(&HttpFixture).await;
}

#[tokio::test]
async fn tls_a_hub_without_the_contract_is_hub_unsupported() {
    a_hub_without_the_contract_is_hub_unsupported(&TlsFixture).await;
}

#[tokio::test]
async fn in_process_a_hub_swapped_between_the_reads_is_hub_changed() {
    a_hub_swapped_between_the_reads_is_hub_changed(&InProcessFixture).await;
}

#[tokio::test]
async fn http_a_hub_swapped_between_the_reads_is_hub_changed() {
    a_hub_swapped_between_the_reads_is_hub_changed(&HttpFixture).await;
}

#[tokio::test]
async fn tls_a_hub_swapped_between_the_reads_is_hub_changed() {
    a_hub_swapped_between_the_reads_is_hub_changed(&TlsFixture).await;
}

#[tokio::test]
async fn in_process_the_status_and_events_say_why_the_hub_is_not_reached() {
    the_status_and_events_say_why_the_hub_is_not_reached(&InProcessFixture).await;
}

#[tokio::test]
async fn http_the_status_and_events_say_why_the_hub_is_not_reached() {
    the_status_and_events_say_why_the_hub_is_not_reached(&HttpFixture).await;
}

#[tokio::test]
async fn tls_the_status_and_events_say_why_the_hub_is_not_reached() {
    the_status_and_events_say_why_the_hub_is_not_reached(&TlsFixture).await;
}

#[tokio::test]
async fn in_process_a_new_hub_id_advances_the_hub_generation() {
    a_new_hub_id_advances_the_hub_generation(&InProcessFixture).await;
}

#[tokio::test]
async fn http_a_new_hub_id_advances_the_hub_generation() {
    a_new_hub_id_advances_the_hub_generation(&HttpFixture).await;
}

#[tokio::test]
async fn tls_a_new_hub_id_advances_the_hub_generation() {
    a_new_hub_id_advances_the_hub_generation(&TlsFixture).await;
}

/// Without a key, or with a revoked one, the Hub queries are refused
/// before the Hub is read (over HTTP and TLS; the embedded terminal has
/// no key).
async fn hub_queries_need_the_terminal_key(core: &ServerCore, target: &scada_server::SharedTarget) {
    let hub = MockReader::connected();
    core.set_hub_reader(Some(hub.reader()));
    let keyless = HttpClient::new(target).expect("client");
    let error = refused(keyless.hub_catalog().await, "no key");
    assert_eq!(error.code, ErrorCode::UnknownTerminal);
    let error = refused(keyless.hub_read(&read_request(&["T1"])).await, "no key");
    assert_eq!(error.code, ErrorCode::UnknownTerminal);

    let registered = support::register(core, &target.url, "reader").await;
    let client = keyless.with_key(registered.terminal_key);
    client.hub_catalog().await.expect("with the key");
    core.revoke_terminal(registered.terminal_id)
        .expect("revoke");
    let error = refused(client.hub_read(&read_request(&["T1"])).await, "revoked");
    assert_eq!(error.code, ErrorCode::UnknownTerminal);
    assert!(hub.script().value_reads.is_empty(), "no values were read");
}

#[tokio::test]
async fn http_hub_queries_need_the_terminal_key() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let url = support::serve(&core).await;
    hub_queries_need_the_terminal_key(&core, &support::target(&core, &url)).await;
}

#[tokio::test]
async fn tls_hub_queries_need_the_terminal_key() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let (_listener, target) = support::serve_lan(&core).await;
    hub_queries_need_the_terminal_key(&core, &target).await;
}

/// The product's reader over banto's `RestClient`, against a loopback Hub.
#[tokio::test]
async fn the_rest_reader_reads_a_loopback_hub() {
    use std::sync::Arc;
    let addr = support::reader::serve_rest_hub("reader-test-only-key", support::HUB_A).await;
    let client = |key: &str| {
        Arc::new(
            banto_tagclient::RestClient::with_request_timeout(
                banto_tagclient::Endpoint::new(format!("http://{addr}")).unwrap(),
                banto_tagclient::SecretApiKey::new(key.into()).unwrap(),
                Duration::from_secs(5),
            )
            .unwrap(),
        )
    };
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let good = client("reader-test-only-key");
    let reader = RestHubReader::new(Arc::new(move || Some(Arc::clone(&good))));
    // Several tags with one request to the PLC (S10b B2).
    let together = |tags: &[&str]| {
        HubReader::read_together(&reader, tags.iter().map(|t| t.to_string()).collect())
    };
    let value = banto_tagclient::ReadValue::Num(1.5);
    assert_eq!(
        together(&["T3", "T1"]).await,
        Ok(vec![value.clone(), value])
    );
    let far = ReadTogetherError::Failed(banto_tagclient::ErrorKind::ReadNotOneRequest);
    assert_eq!(together(&["T1", "far"]).await, Err(far));
    core.set_hub_reader(Some(Arc::new(reader)));
    let read = core
        .client()
        .hub_read(&read_request(&["T1", "T3"]))
        .await
        .expect("read");
    assert_eq!(read.hub_id, support::HUB_A);
    assert_eq!(read.catalog.tags.len(), 2);
    let names: Vec<&str> = read.values.values.iter().map(|v| v.tag.as_str()).collect();
    assert_eq!(names, ["T1", "T3"]);

    let wrong = client("another-test-only-key");
    let reader = RestHubReader::new(Arc::new(move || Some(Arc::clone(&wrong))));
    core.set_hub_reader(Some(Arc::new(reader)));
    let error = refused(core.client().hub_catalog().await, "a refused key");
    assert_eq!(error.code, ErrorCode::HubKeyInvalid);

    // Nothing listens there any more: out of reach, not unsupported.
    let closed = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap()
    };
    let gone = Arc::new(
        banto_tagclient::RestClient::with_request_timeout(
            banto_tagclient::Endpoint::new(format!("http://{closed}")).unwrap(),
            banto_tagclient::SecretApiKey::new("reader-test-only-key".into()).unwrap(),
            Duration::from_secs(5),
        )
        .unwrap(),
    );
    let reader = RestHubReader::new(Arc::new(move || Some(Arc::clone(&gone))));
    core.set_hub_reader(Some(Arc::new(reader)));
    let error = refused(core.client().hub_catalog().await, "nothing listens");
    assert_eq!(error.code, ErrorCode::HubUnreachable);
    core.stop();
}

/// One query reads every step at the place of its start: the stored
/// record pointing at another Hub for one step in the middle mixes no
/// answer of that Hub into the query (#514).
#[tokio::test]
async fn a_query_reads_every_step_at_the_place_of_its_start() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    let key = "reader-test-only-key";
    let a = support::reader::serve_rest_hub_with(key, support::HUB_A, &["T1", "T2"]).await;
    let b = support::reader::serve_rest_hub_with(key, support::HUB_B, &["B1"]).await;
    let client = |addr: std::net::SocketAddr| {
        Arc::new(
            banto_tagclient::RestClient::with_request_timeout(
                banto_tagclient::Endpoint::new(format!("http://{addr}")).unwrap(),
                banto_tagclient::SecretApiKey::new(key.into()).unwrap(),
                Duration::from_secs(5),
            )
            .unwrap(),
        )
    };
    let (at_a, at_b) = (client(a), client(b));
    // The record names Hub B only for the second place asked after `armed`.
    let asked = Arc::new(AtomicUsize::new(0));
    let armed = Arc::new(AtomicUsize::new(usize::MAX));
    let place: scada_server::HubReadClient = {
        let (asked, armed) = (Arc::clone(&asked), Arc::clone(&armed));
        Arc::new(move || {
            let n = asked.fetch_add(1, Ordering::SeqCst) + 1;
            let from = armed.load(Ordering::SeqCst);
            if from != usize::MAX && n == from + 2 {
                Some(Arc::clone(&at_b))
            } else {
                Some(Arc::clone(&at_a))
            }
        })
    };
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    core.set_hub_reader(Some(Arc::new(RestHubReader::new(place))));
    // The watch's first read asks the place at once; arm after it.
    let started = std::time::Instant::now();
    while asked.load(Ordering::SeqCst) == 0 {
        assert!(started.elapsed() < Duration::from_secs(5), "the watch read");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    armed.store(asked.load(Ordering::SeqCst), Ordering::SeqCst);

    let catalog = core.client().hub_catalog().await.expect("catalog");
    assert_eq!(catalog.hub_id, support::HUB_A);
    let names: Vec<&str> = catalog
        .catalog
        .tags
        .iter()
        .map(|row| row.external_name.as_str())
        .collect();
    assert_eq!(names, ["T1", "T2"], "no row of Hub B under Hub A's hub_id");
    assert_eq!(
        asked.load(Ordering::SeqCst) - armed.load(Ordering::SeqCst),
        1,
        "the place is asked once for the whole query"
    );
    core.stop();
}

/// A status read that started before the one the link was last set from
/// changes nothing when it finishes last: the link stays, and its
/// generation does not advance (#514).
#[tokio::test]
async fn an_older_status_read_finishing_last_changes_nothing() {
    use std::sync::atomic::Ordering;
    use std::sync::Arc;
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let hub = MockReader::answering(Ok(hub_status(Some(support::HUB_B), true)));
    // The watch's first read starts first and answers Hub A, last.
    let release = hub.hold_next_status(Ok(hub_status(Some(support::HUB_A), true)));
    core.set_hub_reader(Some(hub.reader()));
    let started = std::time::Instant::now();
    while hub.script().held.is_some() {
        assert!(started.elapsed() < Duration::from_secs(5), "the watch read");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    // The query starts later and finishes first.
    let catalog = core.client().hub_catalog().await.expect("catalog");
    assert_eq!(catalog.hub_id, support::HUB_B);
    let link = core.client().status().await.unwrap().hub;
    assert_eq!(link.state, HubLinkState::Connected);

    let answered = Arc::clone(&hub.script().held_answered);
    release.send(()).unwrap();
    while !answered.load(Ordering::SeqCst) {
        assert!(started.elapsed() < Duration::from_secs(5), "the held read");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // Let the watch apply (or drop) what it read.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(core.client().status().await.unwrap().hub, link);
    let again = core.client().hub_catalog().await.expect("catalog");
    assert_eq!(again.hub_id, support::HUB_B);
    assert_eq!(again.hub_generation, catalog.hub_generation);
    core.stop();
}

/// Waits until the watch's first read has set the link (connected).
async fn wait_connected(core: &ServerCore) -> scada_server::HubLink {
    let started = std::time::Instant::now();
    loop {
        let link = core.client().status().await.unwrap().hub;
        if link.state == HubLinkState::Connected {
            return link;
        }
        assert!(started.elapsed() < Duration::from_secs(5), "the watch read");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A query started at Hub A whose last status read starts and finishes
/// after a newer read has set the link to Hub B changes nothing: the link
/// stays at B, its generation does not advance, and the query answers
/// `hub_changed` (#514).
#[tokio::test]
async fn an_old_query_tail_after_the_watch_saw_a_new_hub_changes_nothing() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let hub = MockReader::answering(Ok(hub_status(Some(support::HUB_A), true)));
    core.set_hub_reader(Some(hub.reader()));
    wait_connected(&core).await;

    // The old query reads Hub A and stops in its catalog read.
    let release = hub.hold_next_catalog();
    let client = core.client();
    let old = tokio::spawn(async move { client.hub_catalog().await });
    let started = std::time::Instant::now();
    while hub.script().held_catalog.is_some() {
        assert!(started.elapsed() < Duration::from_secs(5), "the old query");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    // A newer read sees Hub B and sets the link.
    hub.set_status(Ok(hub_status(Some(support::HUB_B), true)));
    let newer = core.client().hub_catalog().await.expect("catalog");
    assert_eq!(newer.hub_id, support::HUB_B);
    let link = core.client().status().await.unwrap().hub;
    assert_eq!(link.hub_id.as_deref(), Some(support::HUB_B));

    // The old query's last status starts now and still sees Hub A (the
    // place it was pinned to).
    hub.set_status(Ok(hub_status(Some(support::HUB_A), true)));
    release.send(()).unwrap();
    let error = old.await.unwrap().expect_err("the old query");
    assert_eq!(error.code, ErrorCode::HubChanged);
    assert_eq!(core.client().status().await.unwrap().hub, link);
    core.stop();
}

/// A query whose time-out comes after a newer read has set the link
/// connected changes nothing: the link stays connected (#514).
#[tokio::test]
async fn an_old_query_timing_out_after_a_newer_watch_changes_nothing() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let hub = MockReader::connected();
    core.set_hub_reader(Some(hub.reader()));
    wait_connected(&core).await;

    // The old query's first status read never answers in time.
    let _release = hub.hold_next_status(Ok(hub_status(Some(support::HUB_A), true)));
    let client = core.client();
    let old = tokio::spawn(async move { client.hub_catalog().await });
    let started = std::time::Instant::now();
    while hub.script().held.is_some() {
        assert!(started.elapsed() < Duration::from_secs(5), "the old query");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    // A newer read succeeds and sets the link.
    core.client().hub_catalog().await.expect("catalog");
    let link = core.client().status().await.unwrap().hub;
    assert_eq!(link.state, HubLinkState::Connected);

    let error = old.await.unwrap().expect_err("the old query");
    assert_eq!(error.code, ErrorCode::HubUnreachable);
    assert_eq!(core.client().status().await.unwrap().hub, link);
    core.stop();
}
