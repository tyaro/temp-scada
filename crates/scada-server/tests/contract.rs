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
use scada_server::{RelayOutcome, WriteValue};
use support::{write_request, MockHub, TempProfile};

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

/// A terminal registered over HTTP with a one-time code, holding its key.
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
        let code = core.issue_enrollment_code()?;
        let registered = client.register(&code, "contract").await?;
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
        let code = core.issue_enrollment_code()?;
        let registered = client.register(&code, "contract").await?;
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
    let tag = client.place_tag(&place).await.expect("place");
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
    let error = refused(client.place_tag(&place).await, "placed twice");
    assert_eq!(error.code, ErrorCode::AlreadyTagged);
    let error = refused(
        client
            .place_tag(&PlaceTag {
                reason: " ".into(),
                ..place.clone()
            })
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
    let error = refused(client.remove_tag(&remove(other)).await, "another tag");
    assert_eq!(error.code, ErrorCode::TagChanged);

    let removed = client.remove_tag(&remove(tag.id)).await.expect("remove");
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

    // No writer yet: refused, nothing sent.
    let error = refused(
        client.write(&write_request("e1", "T1", "w-1")).await,
        "without a writer",
    );
    assert_eq!(error.code, ErrorCode::HubUnavailable);

    let hub = MockHub::accepting();
    core.set_hub_writer(Some(hub.writer()));
    let mut request = write_request("e1", "T1", "w-2");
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
    let mut elsewhere = write_request("e1", "T1", "w-4");
    elsewhere.hub = "http://hub-b.test:8000".into();
    let error = refused(client.write(&elsewhere).await, "another Hub");
    assert_eq!(error.code, ErrorCode::HubMismatch);

    client
        .place_tag(&PlaceTag {
            project_id: "project-1".into(),
            project_digest: "sha256:0".into(),
            equipment_id: "e1".into(),
            equipment_code: "P-101".into(),
            targets: vec!["T1".into()],
            reason: "点検中".into(),
        })
        .await
        .expect("place");
    let error = refused(
        client.write(&write_request("e1", "T1", "w-3")).await,
        "tagged out",
    );
    assert_eq!(error.code, ErrorCode::TaggedOut);
    let error = refused(
        client.write(&write_request("e1", "T1", "bad id")).await,
        "an invalid record id",
    );
    assert_eq!(error.code, ErrorCode::InvalidRequest);
    assert_eq!(hub.calls().len(), 1, "nothing else reached the Hub");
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
