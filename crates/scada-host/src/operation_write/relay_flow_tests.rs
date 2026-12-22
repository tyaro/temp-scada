//! The send through the terminal's server (S9b-5b) on the mock Hub of
//! `flow_tests`: the terminal's record and the server's relay record are
//! both written, the Hub sees the server's key only, and a write the server
//! refuses, cannot be asked or loses its answer is recorded as such.
use scada_server::{
    ErrorCode, PlaceTag, RelayOutcome, ServerClient, ServerError, WriteRequest,
    EMBEDDED_TERMINAL_NAME,
};

use super::*;

/// The server's write key in [`Fixture::through_server_key`]: another
/// than the terminal's own (`WRITE_KEY`).
const SERVER_KEY: &str = "server-write-test-only-key";

impl Fixture {
    /// The server writes with [`SERVER_KEY`] while the terminal's record
    /// still points at its own key (`WRITE_KEY`), which the Hub revoked.
    fn through_server_key(&self) {
        let client = Arc::new(self.hub.client(SERVER_KEY, LONG));
        self.server
            .set_hub_writer(Some(Arc::new(scada_server::RestHubWriter::new(
                client,
                self.hub.status_source(),
            ))));
        self.hub
            .state
            .revoked
            .lock()
            .unwrap()
            .push(WRITE_KEY.into());
    }

    fn relay_records(&self) -> Vec<scada_server::RelayRecord> {
        let mut rows = self.server.write_records(100).unwrap();
        rows.sort_by_key(|row| row.seq);
        rows
    }

    /// The context with `relay` as the terminal's way to its server.
    async fn run_through(
        &self,
        relay: Arc<dyn WriteRelay>,
        request: &OperationWriteRequest,
    ) -> WriteResult {
        let mut context = self.context();
        context.hub.relay = Some(relay);
        operation_write(&context, &self.bound(request).await).await
    }
}

/// A relay that asks the real server, then loses the answer: the request
/// reached the server (and the Hub), the terminal never hears back, as a
/// connection cut after the request (`write_uncertain`).
struct LostAnswer(Arc<dyn WriteRelay>);

impl WriteRelay for LostAnswer {
    fn write(&self, request: WriteRequest) -> RelayFuture {
        let sent = self.0.write(request);
        Box::pin(async move {
            let _ = sent.await;
            Err(ServerError::new(ErrorCode::WriteUncertain, "lost"))
        })
    }

    fn check(&self, request: scada_server::CheckWrite) -> CheckFuture {
        self.0.check(request)
    }
}

#[tokio::test]
async fn a_write_reaches_the_hub_through_the_server_and_both_record_it() {
    let fx = Fixture::new().await;
    fx.through_server_key();
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::Ok, "{result:?}");
    assert_eq!(result.audit_id, Some(42));
    let record_id = result.record_id.clone().unwrap();
    // The Hub saw one write, with the server's key, the terminal's record
    // id as the correlation id and the user named with the terminal.
    let writes = fx.hub.writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(*fx.hub.state.write_keys.lock().unwrap(), [SERVER_KEY]);
    assert_eq!(writes[0].1["correlation_id"], json!(record_id));
    assert_eq!(
        writes[0].1["on_behalf_of"],
        json!(scada_server::on_behalf_of(
            NOT_LOGGED_IN,
            EMBEDDED_TERMINAL_NAME
        ))
    );
    // The server's relay record and the terminal's row.
    let relays = fx.relay_records();
    assert_eq!(relays.len(), 1);
    assert_eq!(relays[0].correlation_id, record_id);
    assert_eq!(relays[0].outcome, RelayOutcome::Accepted);
    assert_eq!(relays[0].equipment_id, PUMP);
    assert_eq!(relays[0].target, COMMAND_TAG);
    assert_eq!(relays[0].audit_id, Some(42));
    let finish = fx.finished("command").await;
    assert_eq!((finish.outcome, finish.audit_id), (Outcome::Ok, Some(42)));
}

#[tokio::test]
async fn the_terminals_own_key_is_never_used_even_when_registered() {
    // The terminal's record still points at its key (valid on the Hub), but
    // the server has none: nothing reaches the Hub.
    let fx = Fixture::new().await;
    assert!(fx.log.key().is_some());
    fx.server.set_hub_writer(None);
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::NotSent);
    assert_eq!(result.reason.as_deref(), Some("hub_unavailable"));
    assert!(fx.hub.writes().is_empty());
    let finish = fx.finished("command").await;
    assert_eq!(finish.outcome, Outcome::NotSent);
    assert_eq!(fx.relay_records()[0].outcome, RelayOutcome::Refused);
    // The old key, revoked on the Hub, would be refused there; the server's
    // key is what writes.
    fx.through_server_key();
    let direct = fx
        .write
        .write_tag(
            COMMAND_TAG,
            RequestedValue::Bool(true),
            banto_tagclient::WriteOptions::default(),
        )
        .await;
    assert_eq!(direct.unwrap_err().kind(), ErrorKind::Unauthorized);
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::Ok, "{result:?}");
    assert_eq!(*fx.hub.state.write_keys.lock().unwrap(), [SERVER_KEY]);
}

/// An unreachable server cannot check the tags (#315 T2): the host's
/// check refuses `tag_unknown` before the Hub is read; nothing is sent.
#[tokio::test]
async fn an_unreachable_server_sends_nothing_and_records_tag_unknown() {
    let fx = Fixture::new().await;
    let unreachable = Arc::new(NoServer(ServerError::new(
        ErrorCode::Unreachable,
        "cannot connect",
    )));
    let result = fx
        .run_through(unreachable, &button("command", 0, json!(true)))
        .await;
    assert_eq!(result.outcome, Outcome::Refused);
    assert_eq!(result.reason.as_deref(), Some("tag_unknown"));
    assert!(result.record_id.is_some());
    assert!(fx.hub.writes().is_empty());
    assert!(fx.relay_records().is_empty());
    let finish = fx.finished("command").await;
    assert_eq!(finish.outcome, Outcome::Refused);
    assert!(!fx.log.is_sending());
}

#[tokio::test]
async fn an_answer_lost_after_the_send_is_uncertain() {
    let fx = Fixture::new().await;
    let lost = Arc::new(LostAnswer(fx.relay.clone()));
    let result = fx
        .run_through(lost, &button("command", 0, json!(true)))
        .await;
    assert_eq!(result.outcome, Outcome::Uncertain);
    assert_eq!(result.reason.as_deref(), Some("write_uncertain"));
    // It did reach the Hub; the terminal records it uncertain, never sent
    // again.
    assert_eq!(fx.hub.writes().len(), 1);
    assert_eq!(fx.relay_records()[0].outcome, RelayOutcome::Accepted);
    assert_eq!(fx.finished("command").await.outcome, Outcome::Uncertain);
}

/// #315 T2: the host asks the server after step 3, in process and over
/// the LAN route alike; the tagged equipment is refused with the tag and
/// nothing reaches the server's relay or the Hub.
#[tokio::test]
async fn a_tagged_out_equipment_is_not_sent() {
    let fx = Fixture::new().await;
    let tag = ServerClient::place_tag(
        &fx.server.client(),
        &PlaceTag {
            project_id: PROJECT_ID.into(),
            project_digest: DIGEST.into(),
            equipment_id: PUMP.into(),
            equipment_code: "P-101".into(),
            targets: vec![COMMAND_TAG.into()],
            reason: "点検中".into(),
        },
        &scada_server::TagOperator::Unauthenticated,
    )
    .await
    .unwrap();
    let (_listener, shared) = fx.shared_relay().await;
    let paths: [(&str, Arc<dyn WriteRelay>); 2] =
        [("in-process", fx.relay.clone()), ("shared", shared)];
    for (path, relay) in paths {
        let result = fx
            .run_through(relay, &button("command", 0, json!(true)))
            .await;
        assert_eq!(result.outcome, Outcome::Refused, "{path}: {result:?}");
        assert_eq!(result.reason.as_deref(), Some("tagged_out"), "{path}");
        assert_eq!(result.tagged_out.as_deref(), Some(&tag), "{path}");
        assert_eq!(fx.finished("command").await.outcome, Outcome::Refused);
    }
    assert!(fx.hub.writes().is_empty());
    assert!(fx.relay_records().is_empty());
}

#[tokio::test]
async fn a_rejected_answer_of_the_hub_is_mapped_like_the_terminals_own() {
    let fx = Fixture::new().await;
    fx.hub
        .reply(Reply::Status(403, r#"{"error":"key_tripped"}"#));
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::Stopped, "{result:?}");
    assert_eq!(result.reason, kind(ErrorKind::KeyTripped));
    assert_eq!(fx.relay_records()[0].outcome, RelayOutcome::Rejected);
    // The terminal that holds the server's key stops, as before.
    assert_eq!(fx.log.write_status().state, WriteState::Stopped);
}

#[tokio::test]
async fn a_write_checked_on_one_hub_is_never_sent_to_another() {
    let fx = Fixture::new().await;
    // The terminal checks on Hub A (its read connection); the server
    // writes to Hub B, which has the same tag names.
    let other = Hub::new().await;
    fx.server
        .set_hub_writer(Some(Arc::new(scada_server::RestHubWriter::new(
            Arc::new(other.client(SERVER_KEY, LONG)),
            other.status_source(),
        ))));
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::NotSent, "{result:?}");
    assert_eq!(result.reason.as_deref(), Some("hub_mismatch"));
    assert!(fx.hub.writes().is_empty());
    assert!(other.writes().is_empty());
    let relays = fx.relay_records();
    assert_eq!(relays.len(), 1);
    assert_eq!(relays[0].outcome, RelayOutcome::Refused);
    assert_eq!(relays[0].reason.as_deref(), Some("hub_mismatch"));
    let finish = fx.finished("command").await;
    assert_eq!(finish.outcome, Outcome::NotSent);

    // The server's writer on Hub A: sent exactly once, to A.
    fx.through_server_key();
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::Ok, "{result:?}");
    assert_eq!(fx.hub.writes().len(), 1);
    assert!(other.writes().is_empty());
}

impl Fixture {
    /// The server writes to this fixture's Hub by its very endpoint, but
    /// the Hub that answers the server there is `there` (its status): the
    /// owner's case of two machines each running a Hub at `localhost` on
    /// one port, which two listeners cannot share in a test.
    fn server_writes_here_but_meets(&self, there: &Hub) {
        self.server
            .set_hub_writer(Some(Arc::new(scada_server::RestHubWriter::new(
                Arc::new(self.hub.client(SERVER_KEY, LONG)),
                there.status_source(),
            ))));
    }

    /// A shared terminal's way to the server: registered with a one-time
    /// code over the LAN route (HTTPS with the pinned certificate). Keep
    /// the listener while it is used.
    async fn shared_relay(&self) -> (scada_server::LanListener, Arc<dyn WriteRelay>) {
        let (listener, client) = self.shared_terminal().await;
        (listener, Arc::new(client))
    }

    /// [`Self::shared_relay`]'s client itself, for both the write and the
    /// Hub reads of a shared terminal (PR-R4).
    pub(super) async fn shared_terminal(
        &self,
    ) -> (scada_server::LanListener, scada_server::TerminalClient) {
        let (listener, client, _) =
            crate::shared_identity::tests::registered_client(&self.server).await;
        (listener, scada_server::TerminalClient::Shared(client))
    }
}

#[tokio::test]
async fn another_hub_at_the_same_endpoint_is_never_written_in_process_or_shared() {
    let fx = Fixture::new().await;
    let other = Hub::new().await;
    fx.server_writes_here_but_meets(&other);
    let (_listener, shared) = fx.shared_relay().await;
    let paths: [(&str, Arc<dyn WriteRelay>); 2] =
        [("in-process", fx.relay.clone()), ("shared", shared)];
    for (path, relay) in paths {
        let result = fx
            .run_through(relay, &button("command", 0, json!(true)))
            .await;
        assert_eq!(result.outcome, Outcome::NotSent, "{path}: {result:?}");
        assert_eq!(result.reason.as_deref(), Some("hub_mismatch"), "{path}");
        let finish = fx.finished("command").await;
        assert_eq!(finish.outcome, Outcome::NotSent, "{path}");
        assert_eq!(finish.reason.as_deref(), Some("hub_mismatch"), "{path}");
    }
    assert!(fx.hub.writes().is_empty());
    assert!(other.writes().is_empty());
    let relays = fx.relay_records();
    assert_eq!(relays.len(), 2);
    assert!(
        relays
            .iter()
            .all(|r| r.outcome == RelayOutcome::Refused
                && r.reason.as_deref() == Some("hub_mismatch"))
    );
}

#[tokio::test]
async fn one_hub_reached_by_another_url_is_written_exactly_once() {
    let fx = Fixture::new().await;
    // The terminal reads at `127.0.0.1`; the server writes at `localhost`.
    let port = fx.hub.url.rsplit(':').next().unwrap().to_owned();
    let localhost = format!("http://localhost:{port}");
    let client = |key: &str| {
        Arc::new(
            RestClient::with_request_timeout(
                Endpoint::new(&localhost).unwrap(),
                SecretApiKey::new(key.into()).unwrap(),
                LONG,
            )
            .unwrap(),
        )
    };
    let status = client(READ_KEY);
    fx.server
        .set_hub_writer(Some(Arc::new(scada_server::RestHubWriter::new(
            client(WRITE_KEY),
            Arc::new(move || Some(status.clone())),
        ))));
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::Ok, "{result:?}");
    assert_eq!(fx.hub.writes().len(), 1);
    assert_eq!(fx.relay_records().len(), 1);
}

#[tokio::test]
async fn a_hub_with_no_id_is_never_written_on_either_side() {
    // The terminal's Hub has none: the terminal does not send at all.
    let fx = Fixture::new().await;
    *fx.hub.state.hub_id.lock().unwrap() = None;
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::Refused, "{result:?}");
    assert_eq!(result.reason.as_deref(), Some(reason::HUB_UNIDENTIFIED));
    assert!(fx.hub.writes().is_empty());
    assert!(fx.relay_records().is_empty());
    let view = fx.view().await;
    assert_eq!(view.blocked, Some(reason::HUB_UNIDENTIFIED));

    // The Hub the server meets has none: refused by the server, unsent.
    let fx = Fixture::new().await;
    let old = Hub::new().await;
    *old.state.hub_id.lock().unwrap() = None;
    fx.server_writes_here_but_meets(&old);
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::NotSent, "{result:?}");
    assert_eq!(result.reason.as_deref(), Some("hub_mismatch"));
    assert!(fx.hub.writes().is_empty() && old.writes().is_empty());
    let relays = fx.relay_records();
    assert_eq!(relays.len(), 1);
    assert_eq!(relays[0].outcome, RelayOutcome::Refused);
}

#[tokio::test]
async fn a_hub_the_server_cannot_ask_is_hub_unavailable_and_unsent() {
    let fx = Fixture::new().await;
    fx.server
        .set_hub_writer(Some(Arc::new(scada_server::RestHubWriter::new(
            Arc::new(fx.hub.client(SERVER_KEY, LONG)),
            Arc::new(|| None),
        ))));
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::NotSent, "{result:?}");
    assert_eq!(result.reason.as_deref(), Some("hub_unavailable"));
    assert!(fx.hub.writes().is_empty());
    assert_eq!(fx.relay_records()[0].outcome, RelayOutcome::Refused);
}

#[tokio::test]
async fn a_hub_swapped_between_the_catalog_and_the_id_check_is_never_written() {
    // #503 P2: the Hub behind the same address is replaced while the
    // terminal fetches the catalog. The id read before the catalog names
    // the old Hub, the one read after it the new: the catalog may be the
    // new Hub's, so nothing is sent, even though the server would accept
    // the new Hub (its writer meets this very Hub).
    let fx = Fixture::new().await;
    fx.through_server_key();
    let swapped =
        run_with_change_at_catalog_fetch(&fx, &button("command", 0, json!(true)), 0, async {
            *fx.hub.state.hub_id.lock().unwrap() = Some(uuid::Uuid::new_v4().to_string());
        })
        .await;
    assert_stopped_before_sending(&fx, &swapped, reason::HUB_MISMATCH).await;
    assert!(fx.relay_records().is_empty(), "the server was asked");

    // A confirmation still bound to the old Hub is not sent (§7.1 の 7):
    // the server's link moves to the new Hub as it reads it.
    let old = fx.bound(&button("command", 0, json!(true))).await;
    fx.server.hub_catalog().await.expect("the new Hub");
    let mut context = fx.context();
    context.hub.reader = Arc::new(fx.server.client());
    let stale = operation_write(&context, &old).await;
    assert_eq!(
        stale.reason.as_deref(),
        Some(reason::HUB_MISMATCH),
        "{stale:?}"
    );
    assert!(fx.hub.writes().is_empty());

    // Confirmed again on the new Hub's values (a new snapshot from the
    // server), the next write checks the new Hub from the start: sent once.
    let result = operation_write(
        &context,
        &fx.bound(&button("command", 0, json!(true))).await,
    )
    .await;
    assert_eq!(result.outcome, Outcome::Ok, "{result:?}");
    assert_eq!(fx.hub.writes().len(), 1);
}

/// No keyring: nothing in it.
struct EmptyKeys;

impl crate::operation_key::WriteKeyStore for EmptyKeys {
    fn get(&self, _: &str) -> Result<Option<String>, crate::operation_key::KeyError> {
        Ok(None)
    }
    fn set(&self, _: &str, _: &str) -> Result<(), crate::operation_key::KeyError> {
        Ok(())
    }
    fn delete(&self, _: &str) -> Result<(), crate::operation_key::KeyError> {
        Ok(())
    }
}

#[tokio::test]
async fn a_shared_terminals_key_deletion_lets_its_writes_reach_the_server_again() {
    // The terminal's own key was refused (401) before it became a shared
    // terminal: `key_invalid` refused every write. Deleting the key as a
    // shared terminal's start does clears that state, and the next write
    // goes through the server.
    let fx = Fixture::new().await;
    fx.hub
        .reply(Reply::Status(401, r#"{"error":"unauthorized"}"#));
    let command = button("command", 0, json!(true));
    assert_eq!(fx.run(&command).await.outcome, Outcome::NotSent);
    assert_eq!(fx.log.write_status().state, WriteState::KeyInvalid);
    crate::operation_key::delete(&EmptyKeys, &fx.log, 5_000, true)
        .await
        .unwrap();
    assert_eq!(fx.log.write_status().state, WriteState::Ready);
    assert!(fx.log.key().is_none());
    fx.hub.reply(Reply::Status(200, r#"{"audit_id": 42}"#));
    fx.through_server_key();
    let before = fx.hub.writes().len();
    let result = fx.run(&command).await;
    assert_eq!(result.outcome, Outcome::Ok, "{result:?}");
    assert_eq!(fx.hub.writes().len(), before + 1);
}

/// PR-R4: a shared terminal keeps no Hub connection of its own. Its view
/// and its write ask the server for the catalog and the `hubId` over the
/// LAN route, and the write is sent through the server, once.
#[tokio::test]
async fn shared_identity_over_pinned_tls_rechecks_the_desktop_before_writing() {
    let fx = Fixture::new().await;
    fx.transition().await;
    let auth = fx.auth.auth();
    fx.server
        .enable_scada_ack(
            Arc::new(crate::shared_identity::tests::participant(
                auth.audit().clone(),
            )),
            Default::default(),
        )
        .unwrap();
    let (_listener, shared) = fx.shared_terminal().await;
    let scada_server::TerminalClient::Shared(client) = &shared else {
        panic!()
    };
    fx.auth.configure_remote(Some(client.clone())).await;
    assert!(auth.remote_active());
    assert!(auth.current().await.unwrap().is_none());
    let _subscription = client.subscribe().await.unwrap();
    let cmd = button("command", 0, json!(true));
    let relay = Arc::new(shared.clone());
    assert!(matches!(
        auth.login("admin", "test").await.unwrap(),
        crate::auth::LoginOutcome::LoggedIn(_)
    ));
    assert_eq!(
        fx.run_through(relay.clone(), &cmd).await.reason.as_deref(),
        Some(reason::NOT_AUTHORIZED)
    );
    assert!(fx.hub.writes().is_empty());
    let crate::auth::LoginOutcome::LoggedIn(current) =
        auth.login("operator", "test").await.unwrap()
    else {
        panic!()
    };
    let crate::auth::DesktopSession::Shared(session) = current.session else {
        panic!()
    };
    let handle = session.handle().unwrap();
    let answer = fx.run_through(relay, &cmd).await;
    assert_eq!(answer.outcome, Outcome::Ok, "{answer:?}");
    assert_eq!(fx.hub.writes().len(), 1);
    auth.logout().await;
    assert!(client.desktop_check(&handle).await.is_err());
    assert!(auth.current().await.unwrap().is_none());
}

#[tokio::test]
async fn a_shared_terminal_without_a_hub_connection_writes_through_the_server() {
    let fx = Fixture::new().await;
    let client = Arc::new(fx.hub.client(READ_KEY, LONG));
    fx.server
        .set_hub_reader(Some(Arc::new(scada_server::RestHubReader::new(Arc::new(
            move || Some(client.clone()),
        )))));
    let (_listener, shared) = fx.shared_terminal().await;
    let shared_context = || {
        let mut context = fx.context();
        context.hub.relay = Some(Arc::new(shared.clone()));
        context.hub.reader = Arc::new(shared.clone());
        context
    };
    let context = shared_context();
    let view = view_with(&ViewContext {
        env: context.env,
        auth: context.auth,
        log: Some(context.log),
        project: context.project,
        hub: context.hub,
    })
    .await;
    assert_eq!(view.blocked, None, "{view:?}");
    let result = operation_write(
        &shared_context(),
        &fx.bound(&button("command", 0, json!(true))).await,
    )
    .await;
    assert_eq!(result.outcome, Outcome::Ok, "{result:?}");
    assert_eq!(fx.hub.writes().len(), 1);
    assert_eq!(fx.relay_records().len(), 1);
}

/// #517 P2: the record names the Hub the server checked at step 4 and sent
/// to, never the terminal's own connection setting. A shared terminal with
/// no Hub setting, and one whose old setting still names Hub A (running,
/// with the same tag names), write through the same server to Hub B: both
/// successes name B's `hubId` and generation, and the server's relay
/// record carries the terminal's record id to match them by. The
/// terminal's setting is no input of the write (`HubAccess` has no
/// endpoint), so the two terminals are the same context here.
#[tokio::test]
async fn a_shared_terminals_record_names_the_hub_the_server_sent_to() {
    let fx = Fixture::new().await;
    let client = Arc::new(fx.hub.client(READ_KEY, LONG));
    fx.server
        .set_hub_reader(Some(Arc::new(scada_server::RestHubReader::new(Arc::new(
            move || Some(client.clone()),
        )))));
    let hub_b = fx.hub.state.hub_id.lock().unwrap().clone();
    let old_a = Hub::new().await;
    let id_a = old_a.state.hub_id.lock().unwrap().clone();
    assert_ne!(id_a, hub_b);
    let (_listener, shared) = fx.shared_terminal().await;
    let shared_context = || {
        let mut context = fx.context();
        context.hub.relay = Some(Arc::new(shared.clone()));
        context.hub.reader = Arc::new(shared.clone());
        context
    };
    for (case, index, value) in [("no setting", 0, true), ("old setting A", 1, false)] {
        let request = button("command", index, json!(value));
        let result = operation_write(&shared_context(), &fx.bound(&request).await).await;
        assert_eq!(result.outcome, Outcome::Ok, "{case}: {result:?}");
        let id = result.record_id.clone().unwrap();
        let (row, _) = fx.latest("command").await.unwrap();
        assert_eq!(row.id, id, "{case}");
        assert_eq!(row.request.hub_id, hub_b, "{case}");
        assert_ne!(row.request.hub_id, id_a, "{case}");
        assert!(row.request.hub_generation.is_some(), "{case}");
        assert!(
            fx.relay_records()
                .iter()
                .any(|relay| relay.correlation_id == id && relay.outcome == RelayOutcome::Accepted),
            "{case}"
        );
    }
    assert_eq!(fx.hub.writes().len(), 2);
    assert!(old_a.writes().is_empty());
}

/// A shared terminal's writes, its tag-out check asked of the server in
/// process: only the write itself goes through the proxy in front of the
/// shared server.
struct SharedWrites {
    shared: scada_server::TerminalClient,
    check: scada_server::InProcessClient,
}

impl WriteRelay for SharedWrites {
    fn write(&self, request: WriteRequest) -> RelayFuture {
        WriteRelay::write(&self.shared, request)
    }

    fn write_started<'a>(
        &'a self,
        request: WriteRequest,
        handle: Option<scada_server::ack_access::desktop::Handle>,
        start: StartSend<'a>,
    ) -> StartedFuture<'a> {
        self.shared.write_started(request, handle, start)
    }

    fn check(&self, request: scada_server::CheckWrite) -> CheckFuture {
        WriteRelay::check(&self.check, request)
    }
}

/// A logout after the write was checked again but before its send started
/// (the server's identity answer held) sends nothing (design
/// `tagout-operator-identity.md` §4 2): the shared terminal takes the lock
/// and checks again only once the identity answered, just before the
/// request is handed to the connection. Logged in again, the same terminal
/// writes.
#[tokio::test]
async fn a_logout_before_a_shared_terminal_starts_the_write_sends_nothing() {
    use super::tagout_acceptance_tests::Lan;
    use super::tagout_access_flow_tests::holding_proxy;
    let fx = Fixture::new().await;
    let lan = Lan::bind(&fx.server).await;
    let (url, release) = holding_proxy(&lan.target.url).await;
    let shared = lan.terminal_through(&fx.server, "B 端末", &url).await;
    fx.transition().await;
    fx.grant("chief", &[crate::auth::EQUIPMENT_OPERATE]).await;
    let relay: Arc<dyn WriteRelay> = Arc::new(SharedWrites {
        shared,
        check: fx.server.client(),
    });
    let command = button("command", 0, json!(true));
    let (result, ()) = tokio::join!(fx.run_through(relay.clone(), &command), async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        // A logout under the transition lock before the send starts.
        {
            let _lock = fx.auth.gate().await;
            fx.auth.auth().logout().await;
        }
        release.send_replace(true);
    });
    assert_eq!(result.outcome, Outcome::Refused, "{result:?}");
    assert_eq!(result.reason.as_deref(), Some(reason::AUTH_CHANGED));
    // The server never saw it: no relay record, nothing at the Hub.
    assert!(fx.relay_records().is_empty());
    assert!(fx.hub.writes().is_empty());

    assert!(matches!(
        fx.auth
            .auth()
            .login("chief", "correct-horse-1")
            .await
            .unwrap(),
        crate::auth::LoginOutcome::LoggedIn(_)
    ));
    let result = fx.run_through(relay, &command).await;
    assert_eq!(result.outcome, Outcome::Ok, "{result:?}");
    assert_eq!(fx.relay_records().len(), 1);
    assert_eq!(fx.hub.writes().len(), 1);
}
