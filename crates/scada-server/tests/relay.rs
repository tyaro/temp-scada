//! The relay of writes (S9b-5a, design §6) with a mock Hub: the order of
//! writes and tag operations under the server's gate, the section bound,
//! the record before the send, and the refusals that send nothing.
mod support;

use std::fs;
use std::time::Duration;

use scada_server::WriterStatus;
use scada_server::{
    Caller, ErrorCode, HttpClient, HubAnswer, PlaceTag, RelayOutcome, RemoveTag, ServerClient,
    ServerConfig, ServerCore, TagoutState, WriteValue, EMBEDDED_TERMINAL_NAME, INTERRUPTED,
    SECTION_TIMEOUT, TAGOUT_DB,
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

/// Waits until the gate has `tags` tag operations and `writes` writes
/// waiting.
async fn until_waiting(core: &ServerCore, tags: usize, writes: usize) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while core.write_gate_waiting() != (tags, writes) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("expected {tags} tags and {writes} writes waiting"));
}

async fn until_entered(hub: &MockHub) {
    tokio::time::timeout(Duration::from_secs(5), hub.entered.notified())
        .await
        .expect("the hub was asked");
}

fn short_bound(profile: &TempProfile, bound: Duration) -> ServerConfig {
    ServerConfig {
        write_section_bound: bound,
        ..profile.config()
    }
}

#[tokio::test]
async fn a_tag_placed_during_a_write_is_established_only_after_the_hub_answers() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (_hub, seen) = support::seen(&core, support::HUB_A).await;
    let hub = MockHub::holding();
    core.set_hub_writer(Some(hub.writer()));
    let a = core.client();
    let write = tokio::spawn(async move { a.write(&seen.request("e1", "T1", "a-1")).await });
    until_entered(&hub).await;

    let b = core.client();
    let mut tag = tokio::spawn(async move {
        b.place_tag(
            &place("e1", &["T1"]),
            &scada_server::TagOperator::Unauthenticated,
        )
        .await
    });
    until_waiting(&core, 1, 0).await;
    // Not established while A waits for the Hub.
    assert!(
        tokio::time::timeout(Duration::from_millis(200), &mut tag)
            .await
            .is_err(),
        "the tag was established before the write was answered"
    );
    assert!(core.tags().unwrap().tags.is_empty());

    hub.release();
    let result = write.await.unwrap().expect("write");
    assert_eq!(result.outcome, RelayOutcome::Accepted);
    assert_eq!(result.audit_id, Some(7));
    tag.await.unwrap().expect("tag");
    assert_eq!(hub.calls().len(), 1);
}

/// #505 Codex: the restore entry is established under the write gate like
/// a tag operation: it waits only for the write in flight, goes before a
/// waiting write, and once it returns no write reaches the Hub.
#[tokio::test]
async fn the_restore_entry_waits_for_the_write_in_flight_and_stops_the_waiting_ones() {
    // The write in flight was already sent: its answer is lost (uncertain)
    // and stays uncertain; the restore entry does not take it back. The
    // write still waiting for the gate was not sent: it is refused.
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (_hub, seen) = support::seen(&core, support::HUB_A).await;
    let hub = MockHub::holding_answering(HubAnswer::Uncertain {
        reason: "transport".into(),
        audit_id: None,
    });
    core.set_hub_writer(Some(hub.writer()));
    let first = core.client();
    let first = tokio::spawn(async move { first.write(&seen.request("e9", "T9", "w-0")).await });
    until_entered(&hub).await;
    let a = core.client();
    let a = tokio::spawn(async move { a.write(&seen.request("e1", "T1", "a-1")).await });
    until_waiting(&core, 0, 1).await;

    let mut restore = Box::pin(core.mark_tagout_restore());
    // Not established while the write in flight waits for the Hub.
    assert!(
        tokio::time::timeout(Duration::from_millis(200), &mut restore)
            .await
            .is_err(),
        "the restore entry returned before the write in flight was answered"
    );
    assert_eq!(core.write_gate_waiting(), (1, 1));

    hub.release();
    assert_eq!(
        first.await.unwrap().expect("first").outcome,
        RelayOutcome::Uncertain
    );
    restore.await.expect("restore");
    // The waiting write went after the restore entry: refused, never sent.
    let refused = a.await.unwrap().unwrap_err();
    assert_eq!(refused.code, ErrorCode::TagUnknown);
    assert_eq!(hub.calls().len(), 1);
}

#[tokio::test]
async fn a_write_stopped_before_the_gate_sends_nothing_after_the_tag() {
    // (1) of §6: A is held before the gate (behind a write in flight), B's
    // tag is established first, and A then sends nothing.
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (_hub, seen) = support::seen(&core, support::HUB_A).await;
    let hub = MockHub::holding();
    core.set_hub_writer(Some(hub.writer()));
    let first = core.client();
    let first = tokio::spawn(async move { first.write(&seen.request("e9", "T9", "w-0")).await });
    until_entered(&hub).await;

    let a = core.client();
    let a = tokio::spawn(async move { a.write(&seen.request("e1", "T1", "a-1")).await });
    until_waiting(&core, 0, 1).await;
    let b = core.client();
    let tag = tokio::spawn(async move {
        b.place_tag(
            &place("e1", &["T1"]),
            &scada_server::TagOperator::Unauthenticated,
        )
        .await
    });
    until_waiting(&core, 1, 1).await;

    let held_since = tokio::time::Instant::now();
    hub.release();
    first.await.unwrap().expect("first write");
    tag.await.unwrap().expect("tag");
    // (3b) Blocked by the write in flight for less than its bound.
    assert!(held_since.elapsed() < scada_server::WRITE_SECTION_BOUND);
    let error = a.await.unwrap().unwrap_err();
    assert_eq!(error.code, ErrorCode::TaggedOut);
    let calls = hub.calls();
    assert_eq!(calls.len(), 1, "only the first write reached the Hub");
    assert_eq!(calls[0].correlation_id, "w-0");

    let records = core.write_records(10).unwrap();
    assert_eq!(records[0].correlation_id, "a-1");
    assert_eq!(records[0].outcome, RelayOutcome::Refused);
    assert_eq!(records[0].reason.as_deref(), Some("tagged_out"));
}

#[tokio::test]
async fn tag_operations_are_established_in_the_order_they_came() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (_hub, seen) = support::seen(&core, support::HUB_A).await;
    let hub = MockHub::holding();
    core.set_hub_writer(Some(hub.writer()));
    let a = core.client();
    let write = tokio::spawn(async move { a.write(&seen.request("e9", "T9", "w-0")).await });
    until_entered(&hub).await;

    let c1 = core.client();
    let c1 = tokio::spawn(async move {
        c1.place_tag(
            &place("e1", &[]),
            &scada_server::TagOperator::Unauthenticated,
        )
        .await
    });
    until_waiting(&core, 1, 0).await;
    let c2 = core.client();
    let c2 = tokio::spawn(async move {
        c2.place_tag(
            &place("e2", &[]),
            &scada_server::TagOperator::Unauthenticated,
        )
        .await
    });
    until_waiting(&core, 2, 0).await;
    hub.release();
    write.await.unwrap().unwrap();
    let first = c1.await.unwrap().unwrap();
    let second = c2.await.unwrap().unwrap();
    assert!(first.placed_at_ms <= second.placed_at_ms);
    let history = core.tag_history(10).unwrap();
    assert_eq!(history[1].equipment_id.as_deref(), Some("e1"));
    assert_eq!(history[0].equipment_id.as_deref(), Some("e2"));
}

#[tokio::test]
async fn a_write_past_the_section_bound_is_uncertain_and_frees_the_gate() {
    let profile = TempProfile::new();
    let bound = Duration::from_millis(300);
    let core = ServerCore::start(short_bound(&profile, bound)).unwrap();
    let (_hub, seen) = support::seen(&core, support::HUB_A).await;
    // Never answers.
    let hub = MockHub::holding();
    core.set_hub_writer(Some(hub.writer()));
    let a = core.client();
    let started = tokio::time::Instant::now();
    let write = tokio::spawn(async move { a.write(&seen.request("e1", "T1", "a-1")).await });
    until_entered(&hub).await;
    let b = core.client();
    let tag = tokio::spawn(async move {
        b.place_tag(
            &place("e1", &[]),
            &scada_server::TagOperator::Unauthenticated,
        )
        .await
    });

    let result = write.await.unwrap().expect("an answer");
    assert_eq!(result.outcome, RelayOutcome::Uncertain);
    assert_eq!(result.reason.as_deref(), Some(SECTION_TIMEOUT));
    assert!(started.elapsed() >= bound);
    tag.await.unwrap().expect("the tag after the bound");
    assert!(started.elapsed() < bound + Duration::from_secs(2));
    let records = core.write_records(10).unwrap();
    assert_eq!(records[0].outcome, RelayOutcome::Uncertain);
    assert_eq!(records[0].reason.as_deref(), Some(SECTION_TIMEOUT));
}

#[tokio::test]
async fn the_row_is_stored_before_the_send_and_finished_after() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (_hub, seen) = support::seen(&core, support::HUB_A).await;
    let hub = MockHub::holding();
    core.set_hub_writer(Some(hub.writer()));
    let a = core.client();
    let mut request = seen.request("e1", "T1", "a-1");
    request.value = WriteValue::Text("運転".into());
    let sent = request.clone();
    let write = tokio::spawn(async move { a.write(&sent).await });
    until_entered(&hub).await;

    let pending = core.write_records(10).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].outcome, RelayOutcome::Pending);
    assert_eq!(pending[0].terminal.name, EMBEDDED_TERMINAL_NAME);
    let on_behalf_of = format!("山田（{EMBEDDED_TERMINAL_NAME}）");
    assert_eq!(
        pending[0].on_behalf_of.as_deref(),
        Some(on_behalf_of.as_str())
    );
    let call = &hub.calls()[0];
    assert_eq!(call.on_behalf_of, on_behalf_of);
    assert_eq!(call.correlation_id, "a-1");
    assert_eq!(call.target, "T1");
    assert_eq!(call.value, WriteValue::Text("運転".into()));

    hub.release();
    let result = write.await.unwrap().unwrap();
    let records = core.write_records(10).unwrap();
    assert_eq!(records[0].id, result.relay_id);
    assert_eq!(records[0].outcome, RelayOutcome::Accepted);
    assert_eq!(records[0].audit_id, Some(7));
    assert!(records[0].finished_at_ms.is_some());
    assert_eq!(records[0].project_digest, request.project_digest);
}

#[tokio::test]
async fn tagged_out_and_tag_unknown_writes_are_refused_without_a_hub_call() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (_hub, seen) = support::seen(&core, support::HUB_A).await;
    let hub = MockHub::accepting();
    core.set_hub_writer(Some(hub.writer()));
    core.place_tag(
        &Caller::Embedded,
        &place("e1", &["T1"]),
        &scada_server::TagUser::unauthenticated(),
    )
    .await
    .unwrap();
    let client = core.client();
    // By the equipment, and by the target of another equipment.
    for (equipment, target, id) in [("e1", "T5", "r-1"), ("e2", "T1", "r-2")] {
        let error = client
            .write(&seen.request(equipment, target, id))
            .await
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::TaggedOut, "{equipment}/{target}");
    }
    core.stop();

    // The tags may be lost: nothing is sent until reconciled.
    fs::remove_file(profile.path().join(TAGOUT_DB)).unwrap();
    let core = ServerCore::start(profile.config()).unwrap();
    let (_hub, seen) = support::seen(&core, support::HUB_A).await;
    assert!(matches!(
        core.tags().unwrap().tagout,
        TagoutState::NeedsReconcile { .. }
    ));
    core.set_hub_writer(Some(hub.writer()));
    let error = core
        .client()
        .write(&seen.request("e3", "T3", "r-3"))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::TagUnknown);
    assert!(hub.calls().is_empty());
    let reasons: Vec<_> = core
        .write_records(10)
        .unwrap()
        .into_iter()
        .map(|r| (r.outcome, r.reason))
        .collect();
    assert_eq!(
        reasons,
        [
            (RelayOutcome::Refused, Some("tag_unknown".to_owned())),
            (RelayOutcome::Refused, Some("tagged_out".to_owned())),
            (RelayOutcome::Refused, Some("tagged_out".to_owned())),
        ]
    );
}

#[tokio::test]
async fn without_a_writer_a_write_is_refused_hub_unavailable() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (_hub, seen) = support::seen(&core, support::HUB_A).await;
    let error = core
        .client()
        .write(&seen.request("e1", "T1", "a-1"))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::HubUnavailable);
    let records = core.write_records(10).unwrap();
    assert_eq!(records[0].outcome, RelayOutcome::Refused);
    assert_eq!(records[0].reason.as_deref(), Some("hub_unavailable"));
    assert_eq!(records[0].on_behalf_of, None);
}

#[tokio::test]
async fn the_status_says_whether_the_server_has_a_writer() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    assert_eq!(core.status().unwrap().writer, WriterStatus::NoWriter);
    let hub = MockHub::holding();
    core.set_hub_writer(Some(hub.writer()));
    assert_eq!(core.status().unwrap().writer, WriterStatus::Ready);
    core.set_hub_writer(None);
    // Over HTTP the shared terminal reads the same answer.
    let url = serve(&core).await;
    let http = HttpClient::new(&target(&core, &url)).unwrap();
    assert_eq!(http.status().await.unwrap().writer, WriterStatus::NoWriter);
}

#[tokio::test]
async fn a_write_checked_against_another_hub_is_refused_hub_mismatch() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (_hub, seen) = support::seen(&core, support::HUB_A).await;
    // The terminal checked the write against Hub A, which the server
    // reads; its writer writes to B (§7.1 の 7: the reader's link and the
    // writer's answer must agree). Both may answer at the same URL (each machine's own `localhost` at
    // one port): only the `hub_id` tells them apart.
    let hub_a = MockHub::accepting();
    let hub_b = MockHub {
        hub_id: Some(support::HUB_B.into()),
        ..MockHub::accepting()
    };
    core.set_hub_writer(Some(hub_b.writer()));
    let error = core
        .client()
        .write(&seen.request("e1", "T1", "a-1"))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::HubMismatch);
    // A request naming no Hub is malformed (§7.1 の 7), refused before
    // any record.
    let mut blank = seen.request("e1", "T1", "a-2");
    blank.hub_id = "  ".into();
    let error = core.client().write(&blank).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidRequest);
    // A writer's Hub with no `hub_id` (before upstream #1295) is never
    // written through the relay, even for a request naming none.
    core.set_hub_writer(Some(
        MockHub {
            hub_id: None,
            ..MockHub::accepting()
        }
        .writer(),
    ));
    let error = core
        .client()
        .write(&seen.request("e1", "T1", "a-3"))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::HubMismatch);
    let mut none = seen.request("e1", "T1", "a-4");
    none.hub_id = String::new();
    let error = core.client().write(&none).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidRequest);
    assert!(hub_a.calls().is_empty() && hub_b.calls().is_empty());
    let records = core.write_records(10).unwrap();
    // Checked right after the `pending` row (#503 P2), which is closed
    // `refused`, unsent.
    assert!(records.iter().all(|r| r.outcome == RelayOutcome::Refused
        && r.reason.as_deref() == Some("hub_mismatch")
        && r.finished_at_ms.is_some()));
    assert_eq!(records.len(), 2);

    // The same Hub, its id spelled otherwise: sent exactly once.
    core.set_hub_writer(Some(hub_a.writer()));
    let mut same = seen.request("e1", "T1", "a-5");
    same.hub_id = format!(" {} ", support::HUB_A.to_uppercase());
    let result = core.client().write(&same).await.unwrap();
    assert_eq!(result.outcome, RelayOutcome::Accepted);
    assert_eq!(hub_a.calls().len(), 1);
    assert!(hub_b.calls().is_empty());
}

#[tokio::test]
async fn a_writer_whose_hub_cannot_be_identified_is_refused_hub_unavailable() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (_hub, seen) = support::seen(&core, support::HUB_A).await;
    let hub = MockHub {
        status_fails: true,
        ..MockHub::accepting()
    };
    core.set_hub_writer(Some(hub.writer()));
    let error = core
        .client()
        .write(&seen.request("e1", "T1", "a-1"))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::HubUnavailable);
    assert!(hub.calls().is_empty());
    let records = core.write_records(10).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].outcome, RelayOutcome::Refused);
    assert_eq!(records[0].reason.as_deref(), Some("hub_unavailable"));
}

/// A Hub behind one address that is replaced by another right after it
/// answers its `hub_id` (#503 P2): the writer's status and its POST reach
/// different Hubs.
struct SwappedAfterStatus {
    /// The `hub_id` the address answers now.
    current: std::sync::Mutex<String>,
    /// The Hub that takes the address once the status was answered.
    next: String,
    /// The `hub_id` of the Hub each write reached.
    reached: std::sync::Mutex<Vec<String>>,
}

impl scada_server::HubWriter for SwappedAfterStatus {
    fn hub_id(&self) -> scada_server::HubIdFuture {
        let mut current = self.current.lock().unwrap();
        let answered = current.clone();
        *current = self.next.clone();
        Box::pin(async move { Ok(Some(answered)) })
    }

    fn write(&self, _: scada_server::HubWrite) -> scada_server::HubWriteFuture {
        let current = self.current.lock().unwrap().clone();
        self.reached.lock().unwrap().push(current);
        Box::pin(async { HubAnswer::Accepted { audit_id: Some(9) } })
    }
}

/// The known limit of S9b-5b (#503 P2, design §7 (7)(d)): a Hub swapped
/// behind the same address between the server's `hub_id` check and the
/// POST receives the write when the key is valid there. The server cannot
/// close it alone; the Hub has to check an expected `hub_id` on the write
/// (upstream; deferred to the Hub redundancy work by the user's
/// decision). This test records today's outcome, so that fix flips it
/// (the write then refused by the new Hub).
#[tokio::test]
async fn a_hub_swapped_between_the_id_check_and_the_post_is_a_known_limit() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (_hub, seen) = support::seen(&core, support::HUB_A).await;
    let hub = std::sync::Arc::new(SwappedAfterStatus {
        current: std::sync::Mutex::new(support::HUB_A.into()),
        next: support::HUB_B.into(),
        reached: Default::default(),
    });
    core.set_hub_writer(Some(hub.clone()));
    let result = core
        .client()
        .write(&seen.request("e1", "T1", "a-1"))
        .await
        .unwrap();
    // Checked against A, written to B.
    assert_eq!(result.outcome, RelayOutcome::Accepted);
    assert_eq!(*hub.reached.lock().unwrap(), [support::HUB_B]);
    let records = core.write_records(10).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].outcome, RelayOutcome::Accepted);
}

#[tokio::test]
async fn a_hub_refusal_is_rejected_and_a_record_id_is_never_sent_twice() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (_hub, seen) = support::seen(&core, support::HUB_A).await;
    let hub = MockHub::answering(HubAnswer::Rejected {
        reason: "write_rejected".into(),
        audit_id: None,
    });
    core.set_hub_writer(Some(hub.writer()));
    let client = core.client();
    let result = client
        .write(&seen.request("e1", "T1", "a-1"))
        .await
        .unwrap();
    assert_eq!(result.outcome, RelayOutcome::Rejected);
    assert_eq!(result.reason.as_deref(), Some("write_rejected"));
    let error = client
        .write(&seen.request("e1", "T1", "a-1"))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::AlreadyRelayed);
    assert_eq!(hub.calls().len(), 1);

    // Not resolved on the terminal: refused, nothing recorded.
    let mut invalid = seen.request("e1", "T1", "a 2");
    let error = client.write(&invalid).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidRequest);
    invalid.correlation_id = "a-2".into();
    invalid.target = " ".into();
    let error = client.write(&invalid).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidRequest);
    assert_eq!(core.write_records(10).unwrap().len(), 1);
}

#[tokio::test]
async fn a_row_left_pending_by_a_stop_is_uncertain_after_the_restart() {
    let profile = TempProfile::new();
    let core = ServerCore::start(short_bound(&profile, Duration::from_millis(500))).unwrap();
    let (_hub, seen) = support::seen(&core, support::HUB_A).await;
    let hub = MockHub::holding();
    core.set_hub_writer(Some(hub.writer()));
    let a = core.client();
    let write = tokio::spawn(async move { a.write(&seen.request("e1", "T1", "a-1")).await });
    until_entered(&hub).await;
    core.stop();

    let core = ServerCore::start(profile.config()).unwrap();
    let records = core.write_records(10).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].outcome, RelayOutcome::Uncertain);
    assert_eq!(records[0].reason.as_deref(), Some(INTERRUPTED));
    // The old run's answer neither re-sends nor rewrites the row.
    let _ = write.await;
    assert_eq!(hub.calls().len(), 1);
    assert_eq!(
        core.write_records(10).unwrap()[0].reason.as_deref(),
        Some(INTERRUPTED)
    );
}

#[tokio::test]
async fn an_http_write_without_an_answer_in_time_is_uncertain() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (_hub, seen) = support::seen(&core, support::HUB_A).await;
    let hub = MockHub::holding();
    core.set_hub_writer(Some(hub.writer()));
    let url = serve(&core).await;
    let client = HttpClient::new(&target(&core, &url)).unwrap();
    let key = support::register(&core, &url, "A").await.terminal_key;
    let client = client
        .with_key(key)
        .with_write_timeout(Duration::from_millis(300));
    let error = client
        .write(&seen.request("e1", "T1", "a-1"))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::WriteUncertain);
    // The server still finishes the section.
    hub.release();
    tokio::time::timeout(Duration::from_secs(5), async {
        while core.write_records(1).unwrap()[0].outcome == RelayOutcome::Pending {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let record = &core.write_records(1).unwrap()[0];
    assert_eq!(record.outcome, RelayOutcome::Accepted);
    assert_eq!(record.terminal.name, "A");
    assert_eq!(record.on_behalf_of.as_deref(), Some("山田（A）"));
}

#[tokio::test]
async fn an_http_tag_operation_waits_for_the_write_past_the_request_limit() {
    // #315 T2b (#506 owner): a shared terminal's place waits behind the
    // write holding the gate with the write's limit, not the 10 s one.
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (_hub, seen) = support::seen(&core, support::HUB_A).await;
    let hub = MockHub::holding();
    core.set_hub_writer(Some(hub.writer()));
    let url = serve(&core).await;
    let client = HttpClient::new(&target(&core, &url)).unwrap();
    let key = support::register(&core, &url, "B").await.terminal_key;
    let client = client
        .with_key(key)
        .with_timeout(Duration::from_millis(200))
        .with_write_timeout(Duration::from_secs(5));
    let a = core.client();
    let write = tokio::spawn(async move { a.write(&seen.request("e1", "T1", "a-1")).await });
    until_entered(&hub).await;

    let tag = tokio::spawn(async move {
        client
            .place_tag(
                &place("e1", &["T1"]),
                &scada_server::TagOperator::Unauthenticated,
            )
            .await
    });
    until_waiting(&core, 1, 0).await;
    // Longer than the request limit, then the write is answered.
    tokio::time::sleep(Duration::from_millis(400)).await;
    hub.release();
    write.await.unwrap().unwrap();
    let placed = tag.await.unwrap().expect("the place waited for the write");
    assert_eq!(core.tags().unwrap().tags, vec![placed]);
}

#[tokio::test]
async fn an_unreachable_server_gets_no_write() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (_hub, seen) = support::seen(&core, support::HUB_A).await;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let client = HttpClient::new(&target(&core, &url))
        .unwrap()
        .with_key(scada_server::TerminalKey::new("not-a-key"));
    let error = client
        .write(&seen.request("e1", "T1", "a-1"))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::Unreachable);
}

/// Registers a terminal with `core` (served at a loopback URL) and returns
/// its caller.
async fn registered_terminal(core: &ServerCore) -> Caller {
    let url = serve(core).await;
    let registered = support::register(core, &url, "B 端末").await;
    Caller::Terminal(registered.terminal_id)
}

#[tokio::test]
async fn a_write_whose_terminal_is_revoked_while_waiting_sends_nothing() {
    let profile = TempProfile::new();
    let core = std::sync::Arc::new(ServerCore::start(profile.config()).unwrap());
    let (_hub, seen) = support::seen(&core, support::HUB_A).await;
    let caller = registered_terminal(&core).await;
    let Caller::Terminal(terminal_id) = caller.clone() else {
        unreachable!()
    };
    let hub = MockHub::holding();
    core.set_hub_writer(Some(hub.writer()));
    let first = core.client();
    let first = tokio::spawn(async move { first.write(&seen.request("e9", "T9", "w-0")).await });
    until_entered(&hub).await;

    let queued = {
        let core = std::sync::Arc::clone(&core);
        tokio::spawn(async move { core.write(&caller, seen.request("e1", "T1", "b-1")).await })
    };
    until_waiting(&core, 0, 1).await;
    core.revoke_terminal(terminal_id).unwrap();
    hub.release();
    first.await.unwrap().expect("first write");

    let error = queued.await.unwrap().unwrap_err();
    assert_eq!(error.code, ErrorCode::UnknownTerminal);
    let calls = hub.calls();
    assert_eq!(calls.len(), 1, "only the first write reached the Hub");
    assert_eq!(calls[0].correlation_id, "w-0");
    // Not recorded: the server does not know who asked.
    assert_eq!(core.write_records(10).unwrap().len(), 1);
}

#[tokio::test]
async fn a_tag_operation_whose_terminal_is_revoked_while_waiting_changes_no_tag() {
    let profile = TempProfile::new();
    let core = std::sync::Arc::new(ServerCore::start(profile.config()).unwrap());
    let (_hub, seen) = support::seen(&core, support::HUB_A).await;
    let caller = registered_terminal(&core).await;
    let Caller::Terminal(terminal_id) = caller.clone() else {
        unreachable!()
    };
    let placed = core
        .place_tag(
            &caller,
            &place("e1", &[]),
            &scada_server::TagUser::unauthenticated(),
        )
        .await
        .unwrap();
    let hub = MockHub::holding();
    core.set_hub_writer(Some(hub.writer()));
    let first = core.client();
    let first = tokio::spawn(async move { first.write(&seen.request("e9", "T9", "w-0")).await });
    until_entered(&hub).await;

    let place_queued = {
        let core = std::sync::Arc::clone(&core);
        let caller = caller.clone();
        tokio::spawn(async move {
            core.place_tag(
                &caller,
                &place("e2", &[]),
                &scada_server::TagUser::unauthenticated(),
            )
            .await
        })
    };
    let remove_queued = {
        let core = std::sync::Arc::clone(&core);
        let remove = RemoveTag {
            project_id: "project-1".into(),
            equipment_id: "e1".into(),
            tag_id: placed.id,
            reason: None,
        };
        tokio::spawn(async move {
            core.remove_tag(&caller, &remove, &scada_server::TagUser::unauthenticated())
                .await
        })
    };
    until_waiting(&core, 2, 0).await;
    core.revoke_terminal(terminal_id).unwrap();
    hub.release();
    first.await.unwrap().expect("first write");

    let error = place_queued.await.unwrap().unwrap_err();
    assert_eq!(error.code, ErrorCode::UnknownTerminal);
    let error = remove_queued.await.unwrap().unwrap_err();
    assert_eq!(error.code, ErrorCode::UnknownTerminal);
    let tags = core.tags().unwrap().tags;
    assert_eq!(tags.len(), 1, "the tag of e1 stays and e2 gets none");
    assert_eq!(tags[0].id, placed.id);
    assert_eq!(core.tag_history(10).unwrap().len(), 1);
}

#[tokio::test]
async fn a_write_whose_record_runs_past_the_bound_is_refused_unsent() {
    let profile = TempProfile::new();
    let bound = Duration::from_millis(200);
    let core = ServerCore::start(short_bound(&profile, bound)).unwrap();
    let (_hub, seen) = support::seen(&core, support::HUB_A).await;
    let hub = MockHub::accepting();
    core.set_hub_writer(Some(hub.writer()));
    // The `pending` row is written slower than the whole bound.
    core.set_record_delays(bound + Duration::from_millis(100), Duration::ZERO);

    let error = core
        .client()
        .write(&seen.request("e1", "T1", "a-1"))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::SectionTimeout);
    assert!(hub.calls().is_empty(), "no Hub request after the bound");
    let records = core.write_records(10).unwrap();
    assert_eq!(records[0].outcome, RelayOutcome::Refused);
    assert_eq!(records[0].reason.as_deref(), Some(SECTION_TIMEOUT));
}

/// The gate is released before the closing record. The delay is an async
/// sleep before the record's mutex is taken, so this does not cover a later
/// write waiting on that mutex (a slow DB can still delay tag operations;
/// see `WRITE_SECTION_BOUND`).
#[tokio::test]
async fn the_gate_is_free_while_the_closing_record_is_written() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (_hub, seen) = support::seen(&core, support::HUB_A).await;
    let hub = MockHub::holding();
    core.set_hub_writer(Some(hub.writer()));
    // Finishing the row is slow; the gate must not wait for it.
    core.set_record_delays(Duration::ZERO, Duration::from_secs(4));
    let a = core.client();
    let mut write = tokio::spawn(async move { a.write(&seen.request("e1", "T1", "a-1")).await });
    until_entered(&hub).await;
    let b = core.client();
    let tag = tokio::spawn(async move {
        b.place_tag(
            &place("e2", &[]),
            &scada_server::TagOperator::Unauthenticated,
        )
        .await
    });
    until_waiting(&core, 1, 0).await;

    hub.release();
    tokio::time::timeout(Duration::from_secs(3), tag)
        .await
        .expect("the tag was established while the row was being finished")
        .unwrap()
        .expect("tag");
    assert!(
        tokio::time::timeout(Duration::from_millis(10), &mut write)
            .await
            .is_err(),
        "the answer waits for the closing record"
    );
    let result = write.await.unwrap().expect("write");
    assert_eq!(result.outcome, RelayOutcome::Accepted);
    assert_eq!(
        core.write_records(10).unwrap()[0].outcome,
        RelayOutcome::Accepted
    );
}
