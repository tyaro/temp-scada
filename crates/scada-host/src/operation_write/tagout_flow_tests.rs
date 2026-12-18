//! The host's tag-out check after step 3 (#315 T2, equipment-tagout §5
//! 「3 の後」) on the mock Hub of `flow_tests` and the real server core: a
//! tagged equipment or target is refused before the Hub is read, with the
//! tag; a server that cannot answer is `tag_unknown`; a tag placed after
//! this check is still refused by the server's relay under its write gate.
//! In every case the Hub receives no write.
use scada_server::{
    CheckWrite, ErrorCode, InProcessClient, PlaceTag, RelayOutcome, ServerClient, ServerError,
    WriteRequest,
};

use super::super::tests::OTHER_PUMP;
use super::*;

/// A tag of `equipment` in `project` on `targets`.
pub(super) fn tag_of(project: &str, equipment: &str, targets: &[&str]) -> PlaceTag {
    PlaceTag {
        project_id: project.into(),
        project_digest: DIGEST.into(),
        equipment_id: equipment.into(),
        equipment_code: "P-101".into(),
        targets: targets.iter().map(|t| (*t).to_owned()).collect(),
        reason: "点検中".into(),
    }
}

/// A relay that places `tag` on the server just before it passes a write
/// of `equipment` on: the tag comes after the host's check (it answered
/// clear), before the relay's own check under the gate.
pub(super) struct TagBeforeSend {
    pub inner: Arc<dyn WriteRelay>,
    pub server: InProcessClient,
    pub equipment: &'static str,
    pub tag: PlaceTag,
}

impl WriteRelay for TagBeforeSend {
    fn write(&self, request: WriteRequest) -> RelayFuture {
        let inner = self.inner.clone();
        let server = self.server.clone();
        let tag = (request.equipment_id == self.equipment).then(|| self.tag.clone());
        Box::pin(async move {
            if let Some(tag) = tag {
                let _ = ServerClient::place_tag(
                    &server,
                    &tag,
                    &scada_server::TagOperator::Unauthenticated,
                )
                .await;
            }
            inner.write(request).await
        })
    }

    fn check(&self, request: CheckWrite) -> CheckFuture {
        self.inner.check(request)
    }
}

/// A relay whose check never answers (a server that hangs).
struct SilentCheck(Arc<dyn WriteRelay>);

impl WriteRelay for SilentCheck {
    fn write(&self, request: WriteRequest) -> RelayFuture {
        self.0.write(request)
    }

    fn check(&self, _request: CheckWrite) -> CheckFuture {
        Box::pin(std::future::pending())
    }
}

/// A relay whose check is clear but whose send the server refuses
/// `tag_unknown` (the tags became untrusted in between).
pub(super) struct UnknownAtSend;

impl WriteRelay for UnknownAtSend {
    fn write(&self, _request: WriteRequest) -> RelayFuture {
        Box::pin(async { Err(ServerError::new(ErrorCode::TagUnknown, "restored")) })
    }

    fn check(&self, _request: CheckWrite) -> CheckFuture {
        Box::pin(async { Ok(scada_server::WriteCheck::Clear) })
    }
}

impl Fixture {
    pub(super) async fn place(&self, tag: &PlaceTag) -> scada_server::EquipmentTag {
        ServerClient::place_tag(
            &self.server.client(),
            tag,
            &scada_server::TagOperator::Unauthenticated,
        )
        .await
        .unwrap()
    }

    pub(super) async fn run_via(
        &self,
        relay: Arc<dyn WriteRelay>,
        timeout: Duration,
    ) -> WriteResult {
        let mut context = self.context();
        context.hub.relay = Some(relay);
        context.hub.timeout = timeout;
        operation_write(
            &context,
            &self.bound(&button("command", 0, json!(true))).await,
        )
        .await
    }
}

/// The write was refused with `code` and recorded; nothing reached the
/// Hub or the server's relay.
async fn assert_refused_unsent(fx: &Fixture, result: &WriteResult, code: &str) {
    assert_eq!(result.outcome, Outcome::Refused, "{result:?}");
    assert_eq!(result.reason.as_deref(), Some(code));
    assert!(result.record_id.is_some());
    assert!(fx.hub.writes().is_empty(), "no write reaches the Hub");
    assert!(fx.server.write_records(10).unwrap().is_empty());
    let finish = fx.finished("command").await;
    assert_eq!(
        (finish.outcome, finish.reason.as_deref()),
        (Outcome::Refused, Some(code))
    );
    assert!(!fx.log.is_sending());
}

#[tokio::test]
async fn a_tagged_equipment_is_refused_before_the_hub_with_the_tag() {
    let fx = Fixture::new().await;
    let tag = fx.place(&tag_of(PROJECT_ID, PUMP, &[COMMAND_TAG])).await;
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_refused_unsent(&fx, &result, reason::TAGGED_OUT).await;
    // Who placed it, when and why, for the dialog and the batch row.
    let shown = result.tagged_out.as_deref().unwrap();
    assert_eq!(shown, &tag);
    assert_eq!(shown.reason, "点検中");
    let value = serde_json::to_value(&result).unwrap();
    assert_eq!(value["taggedOut"]["reason"], json!("点検中"));
    assert_eq!(value["taggedOut"]["placedBy"], json!(tag.placed_by));
}

/// #478 owner: a rebuilt equipment (a new id), another id naming the same
/// target and a tag of another Project on the target are all refused by
/// the target's name; the equipment's id alone refuses too.
#[tokio::test]
async fn a_tag_is_matched_by_the_equipment_id_and_by_the_target_name() {
    for (case, tag) in [
        ("same id, no target", tag_of(PROJECT_ID, PUMP, &[])),
        (
            "rebuilt with a new id",
            tag_of(
                PROJECT_ID,
                "0199d301-0000-7000-8000-0000000000ff",
                &[COMMAND_TAG],
            ),
        ),
        (
            "another equipment's id",
            tag_of(PROJECT_ID, OTHER_PUMP, &[COMMAND_TAG]),
        ),
        (
            "another Project",
            tag_of("0199d300-0000-7000-8000-0000000000ee", "x", &[COMMAND_TAG]),
        ),
    ] {
        let fx = Fixture::new().await;
        fx.place(&tag).await;
        let result = fx.run(&button("command", 0, json!(true))).await;
        assert_eq!(result.reason.as_deref(), Some(reason::TAGGED_OUT), "{case}");
        assert_refused_unsent(&fx, &result, reason::TAGGED_OUT).await;
        assert_eq!(
            result.tagged_out.as_deref().unwrap().equipment_id,
            tag.equipment_id,
            "{case}"
        );
    }
    // A tag of another target of another equipment does not refuse.
    let fx = Fixture::new().await;
    fx.place(&tag_of(PROJECT_ID, OTHER_PUMP, &["WWT.P102.Command"]))
        .await;
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::Ok, "{result:?}");
    assert_eq!(fx.hub.writes().len(), 1);
}

#[tokio::test]
async fn a_server_that_cannot_be_reached_or_answer_is_tag_unknown() {
    let fx = Fixture::new().await;
    let unreachable = Arc::new(NoServer(ServerError::new(
        ErrorCode::Unreachable,
        "cannot connect",
    )));
    let result = fx.run_via(unreachable, LONG).await;
    assert_refused_unsent(&fx, &result, reason::TAG_UNKNOWN).await;
    assert!(result.tagged_out.is_none());
    assert_eq!(result.tag_unknown_cause.as_deref(), Some("unreachable"));

    // No answer within the bound.
    let fx = Fixture::new().await;
    let silent = Arc::new(SilentCheck(fx.relay.clone()));
    let result = fx.run_via(silent, Duration::from_millis(300)).await;
    assert_refused_unsent(&fx, &result, reason::TAG_UNKNOWN).await;
    assert_eq!(result.tag_unknown_cause.as_deref(), Some(TAG_CHECK_TIMEOUT));
}

/// S9b-5 受入 気づき 1: a Hub out of the server's reach
/// (`hub_unreachable`, PR-R4) still names the server's reason first, in the view
/// as in the write: the server cannot be reached, or its tags wait for the
/// reconciliation. The Hub's reason shows only when the server is clear.
#[tokio::test]
async fn the_servers_reason_comes_before_the_hubs_in_the_view() {
    let fx = Fixture::new().await;
    fx.hub_status(500, WITH_CONTRACT);
    let unreachable: Arc<dyn WriteRelay> = Arc::new(NoServer(ServerError::new(
        ErrorCode::Unreachable,
        "cannot connect",
    )));
    let mut context = fx.view_context();
    context.hub.relay = Some(unreachable.clone());
    let view = view_with(&context).await;
    assert_eq!(view.blocked, Some(reason::TAG_UNKNOWN));
    assert_eq!(view.tag_unknown_cause.as_deref(), Some("unreachable"));
    let result = fx.run_via(unreachable, LONG).await;
    assert_refused_unsent(&fx, &result, reason::TAG_UNKNOWN).await;

    let fx = Fixture::new().await;
    fx.hub_status(500, WITH_CONTRACT);
    fx.server.mark_tagout_restore().await.unwrap();
    let view = fx.view().await;
    assert_eq!(view.blocked, Some(reason::TAG_UNKNOWN));
    assert!(view.tag_unknown_cause.is_some());
    // No way to the server at all: `server_unavailable`, not the Hub's.
    let mut context = fx.view_context();
    context.hub.relay = None;
    assert_eq!(
        view_with(&context).await.blocked,
        Some(reason::SERVER_UNAVAILABLE)
    );
    // Only the reconciliation is done here; a placed tag under the same
    // Hub block is checked in `tagout_acceptance_tests`.
    fx.server
        .confirm_tagout_reconciled(
            "現場の札と照合した",
            &scada_server::TagUser::local("chief", 1),
        )
        .unwrap();
    assert_eq!(fx.view().await.blocked, Some(reason::HUB_UNREACHABLE));
}

/// #490 owner: after the restore entry the server cannot trust its tags;
/// nothing is sent until the reconciliation is recorded.
#[tokio::test]
async fn the_restore_entry_refuses_writes_until_reconciled() {
    let fx = Fixture::new().await;
    fx.server.mark_tagout_restore().await.unwrap();
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_refused_unsent(&fx, &result, reason::TAG_UNKNOWN).await;
    fx.server
        .confirm_tagout_reconciled(
            "現場の札と照合した",
            &scada_server::TagUser::local("chief", 1),
        )
        .unwrap();
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::Ok, "{result:?}");
    assert_eq!(fx.hub.writes().len(), 1);
}

/// A tag placed after the host's check (the check answered clear) is
/// refused by the server's relay under the write gate: `not_sent`
/// (`tagged_out`), nothing reaches the Hub.
#[tokio::test]
async fn a_tag_placed_after_the_hosts_check_is_refused_by_the_relay() {
    let fx = Fixture::new().await;
    let relay = Arc::new(TagBeforeSend {
        inner: fx.relay.clone(),
        server: fx.server.client(),
        equipment: PUMP,
        tag: tag_of(PROJECT_ID, PUMP, &[COMMAND_TAG]),
    });
    let result = fx.run_via(relay, LONG).await;
    assert_eq!(result.outcome, Outcome::NotSent, "{result:?}");
    assert_eq!(result.reason.as_deref(), Some(reason::TAGGED_OUT));
    assert!(result.tagged_out.is_none());
    assert!(fx.hub.writes().is_empty());
    let relays = fx.server.write_records(10).unwrap();
    assert_eq!(relays.len(), 1);
    assert_eq!(relays[0].outcome, RelayOutcome::Refused);
    assert_eq!(relays[0].reason.as_deref(), Some("tagged_out"));
    assert_eq!(fx.finished("command").await.outcome, Outcome::NotSent);
}
