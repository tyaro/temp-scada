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
                self.hub.url.clone(),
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
        operation_write(&context, request).await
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

#[tokio::test]
async fn an_unreachable_server_sends_nothing_and_records_not_sent() {
    let fx = Fixture::new().await;
    let unreachable = Arc::new(NoServer(ServerError::new(
        ErrorCode::Unreachable,
        "cannot connect",
    )));
    let result = fx
        .run_through(unreachable, &button("command", 0, json!(true)))
        .await;
    assert_eq!(result.outcome, Outcome::NotSent);
    assert_eq!(result.reason.as_deref(), Some("unreachable"));
    assert!(result.record_id.is_some());
    assert!(fx.hub.writes().is_empty());
    assert!(fx.relay_records().is_empty());
    let finish = fx.finished("command").await;
    assert_eq!(finish.outcome, Outcome::NotSent);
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

#[tokio::test]
async fn a_tagged_out_equipment_is_not_sent() {
    let fx = Fixture::new().await;
    ServerClient::place_tag(
        &fx.server.client(),
        &PlaceTag {
            project_id: PROJECT_ID.into(),
            project_digest: DIGEST.into(),
            equipment_id: PUMP.into(),
            equipment_code: "P-101".into(),
            targets: vec![COMMAND_TAG.into()],
            reason: "点検中".into(),
        },
    )
    .await
    .unwrap();
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::NotSent);
    assert_eq!(result.reason.as_deref(), Some("tagged_out"));
    assert!(fx.hub.writes().is_empty());
    assert_eq!(fx.finished("command").await.outcome, Outcome::NotSent);
    let relays = fx.relay_records();
    assert_eq!(relays[0].outcome, RelayOutcome::Refused);
    assert_eq!(relays[0].reason.as_deref(), Some("tagged_out"));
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
            other.url.clone(),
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
