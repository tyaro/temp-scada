//! The owner's acceptance of the tag-out check (#315 T2b, equipment-tagout
//! §11) on the mock Hub of `flow_tests` and the real server core, with two
//! terminals: the core's own (in process) and a shared terminal over the
//! LAN listener (HTTPS with the terminal key), each placing or writing.
//!
//! - A tag placed from the other terminal stops the faceplate, the screen
//!   entry and the batch rows of its equipment: no Hub write, the tag's
//!   content in the answer, and the view says so before the confirmation.
//! - A server the terminal cannot use stops every entry with `tag_unknown`
//!   and the original reason (3a).
//! - #492: another Project's tag on a common target names its content.
//! - #505: a tag placed after the backup, lost by the restore, placed
//!   again while reconciliation is pending; after the reconciliation only
//!   that equipment gets no write.
use scada_server::{
    HttpClient, LanListen, LanListener, RemoveTag, ServerConfig, ServerCore, ServerError,
    SharedTarget, TerminalClient, TerminalKey, TAGOUT_DB, TAGOUT_REVISION_FILE,
};

use super::super::tests::SPEED_TAG;
use super::batch_flow_tests::{batch, batch_fixture, outcomes, OTHER_COMMAND_TAG};
use super::tagout_flow_tests::tag_of;
use super::*;

/// The LAN listener of the fixture's core, for shared terminals.
pub(super) struct Lan {
    _listener: LanListener,
    pub(super) target: SharedTarget,
}

impl Lan {
    pub(super) async fn bind(server: &ServerCore) -> Self {
        let fingerprint = server
            .set_lan_listen(LanListen {
                enabled: true,
                address: std::net::Ipv4Addr::LOCALHOST.into(),
                port: 0,
            })
            .expect("enable the LAN listener")
            .expect("a fingerprint");
        let listener = LanListener::bind(server).await.expect("bind");
        let target = SharedTarget {
            url: listener.url().to_owned(),
            service_id: server.service_id(),
            certificate_fingerprint: Some(fingerprint),
        };
        Self {
            _listener: listener,
            target,
        }
    }

    /// A shared terminal registered as `name` by a pairing (段階 3:
    /// approved on the server, confirmed on the terminal), holding its key.
    pub(super) async fn terminal(&self, server: &ServerCore, name: &str) -> TerminalClient {
        let url = self.target.url.clone();
        self.terminal_through(server, name, &url).await
    }

    /// [`Self::terminal`], its requests sent to `url` (a proxy in front of
    /// the listener).
    pub(super) async fn terminal_through(
        &self,
        server: &ServerCore,
        name: &str,
        url: &str,
    ) -> TerminalClient {
        let clock: scada_server::PairingClock = std::sync::Arc::new(std::time::Instant::now);
        let mut pairing = scada_server::TerminalPairing::start(&self.target.url, name, clock())
            .await
            .unwrap();
        let shown = server.pairings().unwrap();
        let request = shown.iter().find(|p| p.terminal_name == name).unwrap();
        server.approve_pairing(request.pairing_id).unwrap();
        let key = pairing
            .confirm(&clock)
            .await
            .expect("registered")
            .terminal_key;
        let target = SharedTarget {
            url: url.to_owned(),
            ..self.target.clone()
        };
        let client = HttpClient::new(&target).unwrap();
        TerminalClient::Shared(client.with_key(key))
    }
}

/// Which terminal places the tag and which one writes.
#[derive(Clone, Copy, Debug)]
enum Pair {
    /// B is a shared terminal, A is the server's terminal.
    SharedPlacesEmbeddedWrites,
    /// B is the server's terminal, A is a shared terminal.
    EmbeddedPlacesSharedWrites,
}

impl Pair {
    const ALL: [Self; 2] = [
        Self::SharedPlacesEmbeddedWrites,
        Self::EmbeddedPlacesSharedWrites,
    ];

    /// (B, A's relay).
    async fn terminals(self, fx: &Fixture, lan: &Lan) -> (TerminalClient, Arc<dyn WriteRelay>) {
        let embedded = TerminalClient::Embedded(fx.server.client());
        let shared = lan.terminal(&fx.server, "B 端末").await;
        match self {
            Self::SharedPlacesEmbeddedWrites => (shared, Arc::new(embedded)),
            Self::EmbeddedPlacesSharedWrites => (embedded, Arc::new(shared)),
        }
    }
}

impl Fixture {
    async fn view_via(&self, relay: Arc<dyn WriteRelay>) -> OperationView {
        let mut context = self.view_context();
        context.hub.relay = Some(relay);
        view_with(&context).await
    }
}

fn slot_view<'a>(view: &'a OperationView, name: &str) -> &'a SlotView {
    view.slots
        .iter()
        .find(|slot| slot.slot == name)
        .expect("a write slot")
}

/// Every Hub write was to `allowed` (the untagged equipment), never to the
/// tagged pump's targets.
fn assert_only_written(fx: &Fixture, allowed: &[&str]) {
    for (path, _) in fx.hub.writes() {
        assert!(
            allowed
                .iter()
                .any(|tag| path == format!("/api/v1/values/{tag}")),
            "an unexpected Hub write: {path}"
        );
    }
}

#[tokio::test]
async fn a_tag_from_the_other_terminal_stops_the_faceplate_the_screen_entry_and_the_batch() {
    for pair in Pair::ALL {
        let mut fx = batch_fixture().await;
        let lan = Lan::bind(&fx.server).await;
        let (b, relay) = pair.terminals(&fx, &lan).await;
        let tag = b
            .place_tag(
                &tag_of(PROJECT_ID, PUMP, &[COMMAND_TAG]),
                &scada_server::TagOperator::Unauthenticated,
            )
            .await
            .unwrap();

        // Before the confirmation: the view names the tag on every bound
        // slot of the pump (its id), and the faceplate never opens it.
        let view = fx.view_via(relay.clone()).await;
        assert_eq!(view.blocked, None, "{pair:?}");
        let command = slot_view(&view, "command");
        assert_eq!(command.blocked, Some(reason::TAGGED_OUT), "{pair:?}");
        assert_eq!(command.tagged_out.as_deref(), Some(&tag), "{pair:?}");
        let value = serde_json::to_value(&view).unwrap();
        assert_eq!(value["slots"][0]["taggedOut"]["reason"], json!("点検中"));

        // The faceplate.
        let result = fx.run_via(relay.clone(), LONG).await;
        assert_eq!(
            (result.outcome, result.reason.as_deref()),
            (Outcome::Refused, Some(reason::TAGGED_OUT)),
            "{pair:?}"
        );
        assert_eq!(result.tagged_out.as_deref(), Some(&tag), "{pair:?}");

        // The batch: the pump's rows are refused with the tag, the other
        // pump's row is sent.
        let batch_result = fx.run_batch_via(relay.clone(), &batch(0, &[1, 2, 3])).await;
        assert_eq!(batch_result.stopped_at, None, "{pair:?}");
        assert_eq!(
            outcomes(&batch_result),
            [
                (1, Outcome::Refused, Some(reason::TAGGED_OUT)),
                (2, Outcome::Ok, None),
                (3, Outcome::Refused, Some(reason::TAGGED_OUT)),
            ],
            "{pair:?}"
        );
        assert_eq!(
            batch_result.rows[0].result.tagged_out.as_deref(),
            Some(&tag)
        );

        // The screen entry (a pressed table cell of the pump's speedSp).
        fx.project = table_project();
        let mut context = fx.context();
        context.hub.relay = Some(relay.clone());
        let result = operation_write(
            &context,
            &fx.bound(&cell_input("10", json!(10), 0, 1)).await,
        )
        .await;
        assert_eq!(
            (result.outcome, result.reason.as_deref()),
            (Outcome::Refused, Some(reason::TAGGED_OUT)),
            "{pair:?}"
        );
        assert_eq!(result.tag.as_deref(), Some(SPEED_TAG));

        // The pump received nothing; only the other pump's row was sent.
        assert_eq!(fx.hub.writes().len(), 1, "{pair:?}");
        assert_only_written(&fx, &[OTHER_COMMAND_TAG]);

        // B removes the tag: A writes again.
        b.remove_tag(
            &RemoveTag {
                project_id: tag.project_id.clone(),
                equipment_id: tag.equipment_id.clone(),
                tag_id: tag.id,
                reason: None,
            },
            &scada_server::TagOperator::Unauthenticated,
        )
        .await
        .unwrap();
        let result = operation_write(
            &context,
            &fx.bound(&cell_input("10", json!(10), 0, 1)).await,
        )
        .await;
        assert_eq!(result.outcome, Outcome::Ok, "{pair:?}: {result:?}");
    }
}

/// A shared terminal whose server cannot be reached.
fn unreachable_terminal(fx: &Fixture) -> TerminalClient {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let target = SharedTarget {
        url,
        service_id: fx.server.service_id(),
        certificate_fingerprint: None,
    };
    TerminalClient::Shared(
        HttpClient::new(&target)
            .unwrap()
            .with_key(TerminalKey::new("not-a-key")),
    )
}

/// A terminal's way to its server, made for a fixture.
type RelayOf = fn(&Fixture) -> Arc<dyn WriteRelay>;

#[tokio::test]
async fn a_server_the_terminal_cannot_use_stops_every_entry_and_says_why() {
    let causes: [(&str, RelayOf); 3] = [
        ("unreachable", |fx| Arc::new(unreachable_terminal(fx))),
        ("not_registered", |_| {
            Arc::new(NoServer(ServerError::new(
                scada_server::ErrorCode::NotRegistered,
                "no registration",
            )))
        }),
        ("unknown_terminal", |_| {
            Arc::new(NoServer(ServerError::new(
                scada_server::ErrorCode::UnknownTerminal,
                "revoked",
            )))
        }),
    ];
    for (cause, relay_of) in causes {
        let mut fx = batch_fixture().await;
        let relay = relay_of(&fx);

        // Before the confirmation: the whole view is blocked with the cause.
        let view = fx.view_via(relay.clone()).await;
        assert_eq!(view.blocked, Some(reason::TAG_UNKNOWN), "{cause}");
        assert_eq!(view.tag_unknown_cause.as_deref(), Some(cause));
        assert!(view.slots.iter().all(|slot| slot.tagged_out.is_none()));

        let result = fx.run_via(relay.clone(), LONG).await;
        assert_eq!(
            result.reason.as_deref(),
            Some(reason::TAG_UNKNOWN),
            "{cause}"
        );
        assert_eq!(result.tag_unknown_cause.as_deref(), Some(cause));

        let batch_result = fx.run_batch_via(relay.clone(), &batch(0, &[1, 2, 3])).await;
        assert_eq!(
            outcomes(&batch_result)[0],
            (1, Outcome::Refused, Some(reason::TAG_UNKNOWN)),
            "{cause}"
        );
        assert_eq!(batch_result.stopped_at, Some(1), "{cause}");
        assert_eq!(
            batch_result.rows[0].result.tag_unknown_cause.as_deref(),
            Some(cause)
        );

        fx.project = table_project();
        let mut context = fx.context();
        context.hub.relay = Some(relay);
        let result = operation_write(
            &context,
            &fx.bound(&cell_input("10", json!(10), 0, 1)).await,
        )
        .await;
        assert_eq!(
            result.reason.as_deref(),
            Some(reason::TAG_UNKNOWN),
            "{cause}"
        );

        assert!(fx.hub.writes().is_empty(), "{cause}: nothing is sent");
        assert!(fx.server.write_records(10).unwrap().is_empty());
    }
}

/// #492 owner: a tag of another Project on a target this Project writes
/// too refuses the write with the tag's content, before the confirmation
/// and at the write; the other slots stay writable.
#[tokio::test]
async fn another_projects_tag_on_a_common_target_names_its_content() {
    let fx = Fixture::new().await;
    let lan = Lan::bind(&fx.server).await;
    let b = lan.terminal(&fx.server, "B 端末").await;
    let other_project = "0199d300-0000-7000-8000-0000000000ee";
    let tag = b
        .place_tag(
            &tag_of(other_project, "other-pump", &[COMMAND_TAG]),
            &scada_server::TagOperator::Unauthenticated,
        )
        .await
        .unwrap();
    let relay: Arc<dyn WriteRelay> = Arc::new(fx.server.client());

    let view = fx.view_via(relay.clone()).await;
    assert_eq!(view.blocked, None);
    let command = slot_view(&view, "command");
    assert_eq!(command.blocked, Some(reason::TAGGED_OUT));
    let shown = command.tagged_out.as_deref().unwrap();
    assert_eq!(
        (shown.project_id.as_str(), shown.placed_from.name.as_str()),
        (other_project, "B 端末")
    );
    // The speed setpoint is bound to another target: not tagged.
    assert_ne!(
        slot_view(&view, "speedSp").blocked,
        Some(reason::TAGGED_OUT)
    );

    let result = fx.run_via(relay, LONG).await;
    assert_eq!(result.reason.as_deref(), Some(reason::TAGGED_OUT));
    assert_eq!(result.tagged_out.as_deref(), Some(&tag));
    assert!(fx.hub.writes().is_empty());
}

impl Fixture {
    pub(super) fn server_dir(&self) -> std::path::PathBuf {
        self._dir.0.join("server")
    }

    /// Stops the core, runs `between` on its directory, and starts it again
    /// with the Hub writer.
    async fn restart_server(&mut self, between: impl FnOnce(&std::path::Path)) {
        let scratch = TempDir::new();
        let placeholder = ServerCore::start(ServerConfig::new(scratch.0.join("server"))).unwrap();
        std::mem::replace(&mut self.server, placeholder).stop();
        between(&self.server_dir());
        let core = ServerCore::start(ServerConfig::new(self.server_dir())).unwrap();
        std::mem::replace(&mut self.server, core).stop();
        self.server
            .set_hub_writer(Some(Arc::new(scada_server::RestHubWriter::new(
                self.write.clone(),
                self.hub.status_source(),
            ))));
        // A new start of the server reads the same Hub: the screen's next
        // confirmation names this start (§7.1 の 7).
        self.server
            .set_hub_reader(Some(Arc::new(scada_server::RestHubReader::new(
                self.hub.status_source(),
            ))));
        let _ = self.server.hub_catalog().await;
        self.relay = Arc::new(self.server.client());
    }
}

/// #511 owner: with the Hub out of the server's reach (`hub_unreachable`,
/// PR-R4) and a tag of another Project on a common target, the tag still
/// comes first: the slot keeps its `tagged_out` and shows the tag's reason,
/// and the write is refused as `tagged_out` (not `hub_unreachable`) with
/// nothing sent to the Hub or recorded by the server. The order is tag,
/// server, Hub.
#[tokio::test]
async fn a_tag_comes_before_the_hubs_reason_when_the_hub_cannot_be_read() {
    let fx = Fixture::new().await;
    let lan = Lan::bind(&fx.server).await;
    let b = lan.terminal(&fx.server, "B 端末").await;
    let other_project = "0199d300-0000-7000-8000-0000000000ee";
    let tag = b
        .place_tag(
            &tag_of(other_project, "other-pump", &[COMMAND_TAG]),
            &scada_server::TagOperator::Unauthenticated,
        )
        .await
        .unwrap();
    let relay: Arc<dyn WriteRelay> = Arc::new(fx.server.client());
    fx.hub_status(500, WITH_CONTRACT);

    let view = fx.view_via(relay.clone()).await;
    // The Hub's reason stays on the view as a whole ...
    assert_eq!(view.blocked, Some(reason::HUB_UNREACHABLE));
    // ... but the tagged slot keeps the tag and shows the tag's reason.
    let command = slot_view(&view, "command");
    assert_eq!(command.blocked, Some(reason::TAGGED_OUT));
    let shown = command.tagged_out.as_deref().unwrap();
    assert_eq!(
        (shown.project_id.as_str(), shown.placed_from.name.as_str()),
        (other_project, "B 端末")
    );
    assert_ne!(
        slot_view(&view, "speedSp").blocked,
        Some(reason::TAGGED_OUT)
    );

    let result = fx.run_via(relay, LONG).await;
    assert_eq!(result.reason.as_deref(), Some(reason::TAGGED_OUT));
    assert_eq!(result.tagged_out.as_deref(), Some(&tag));
    assert!(fx.hub.writes().is_empty());
    assert!(fx.server.write_records(10).unwrap().is_empty());
}

/// #505 owner: a tag placed after the backup is lost by the restore. While
/// reconciliation is pending nothing is sent; the tag can be placed again
/// then (the server takes tag operations while pending: only an
/// unreadable table refuses them), and after the reconciliation only that
/// equipment gets no write while the other is sent.
#[tokio::test]
async fn a_tag_placed_after_the_backup_is_placed_again_before_the_reconciliation() {
    let mut fx = batch_fixture().await;
    let server = fx.server.client();
    // Both files exist at the backup (a tag placed and removed before it).
    let before = fx.place(&tag_of(PROJECT_ID, "x", &[])).await;
    scada_server::ServerClient::remove_tag(
        &server,
        &RemoveTag {
            project_id: before.project_id,
            equipment_id: before.equipment_id,
            tag_id: before.id,
            reason: None,
        },
        &scada_server::TagOperator::Unauthenticated,
    )
    .await
    .unwrap();
    let backup = TempDir::new();
    for file in [TAGOUT_DB, TAGOUT_REVISION_FILE] {
        std::fs::copy(fx.server_dir().join(file), backup.0.join(file)).unwrap();
    }

    // After the backup: the pump is tagged out.
    fx.place(&tag_of(PROJECT_ID, PUMP, &[COMMAND_TAG])).await;
    // The restore: the entry, then the older pair over the files.
    fx.server.mark_tagout_restore().await.unwrap();
    fx.restart_server(|dir| {
        for file in [TAGOUT_DB, TAGOUT_REVISION_FILE] {
            std::fs::copy(backup.0.join(file), dir.join(file)).unwrap();
        }
    })
    .await;
    assert!(fx.server.tags().unwrap().tags.is_empty(), "the tag is lost");

    // Pending: nothing is sent to either pump.
    let result = fx.run_batch(&batch(0, &[1, 2, 3])).await;
    assert_eq!(
        outcomes(&result)[0],
        (1, Outcome::Refused, Some(reason::TAG_UNKNOWN))
    );
    assert_eq!(
        result.rows[0].result.tag_unknown_cause.as_deref(),
        Some("tag_unknown")
    );
    assert!(fx.hub.writes().is_empty());

    // Placed again while pending (from the field's list), then reconciled.
    let again = fx.place(&tag_of(PROJECT_ID, PUMP, &[COMMAND_TAG])).await;
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.reason.as_deref(), Some(reason::TAG_UNKNOWN));
    fx.server
        .confirm_tagout_reconciled(
            "現場の札と照合した",
            &scada_server::TagUser::local("chief", 1),
        )
        .unwrap();

    // Only the pump is refused, with the tag placed again.
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.reason.as_deref(), Some(reason::TAGGED_OUT));
    assert_eq!(result.tagged_out.as_deref(), Some(&again));
    let result = fx.run_batch(&batch(0, &[1, 2, 3])).await;
    assert_eq!(
        outcomes(&result),
        [
            (1, Outcome::Refused, Some(reason::TAGGED_OUT)),
            (2, Outcome::Ok, None),
            (3, Outcome::Refused, Some(reason::TAGGED_OUT)),
        ]
    );
    assert_eq!(fx.hub.writes().len(), 1);
    assert_only_written(&fx, &[OTHER_COMMAND_TAG]);
}
