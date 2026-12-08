//! The Hub read through the terminal's server (PR-R4,
//! scada-server-terminal-connection §3.3, §7.1 9) on the mock Hub of
//! `flow_tests`: the terminal asks its server for the catalog and the
//! conditions, never the Hub, and the server's reasons are the write's.
use super::*;

impl Fixture {
    /// The server reads the Hub with `client`, and the terminal asks the
    /// server (in process) for the catalog and the conditions.
    pub(super) fn read_through_server(&self, client: RestClient) -> OperationWrite<'_> {
        let client = Arc::new(client);
        self.server
            .set_hub_reader(Some(Arc::new(scada_server::RestHubReader::new(Arc::new(
                move || Some(client.clone()),
            )))));
        let mut context = self.context();
        context.hub.reader = Arc::new(self.server.client());
        context
    }
}

fn view_of(context: OperationWrite<'_>) -> ViewContext<'_> {
    ViewContext {
        env: context.env,
        auth: context.auth,
        log: Some(context.log),
        project: context.project,
        hub: context.hub,
    }
}

#[tokio::test]
async fn a_hub_out_of_reach_is_hub_unreachable_not_unsupported() {
    let fx = Fixture::new().await;
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", closed.local_addr().unwrap());
    drop(closed);
    let unreachable = || {
        RestClient::with_request_timeout(
            Endpoint::new(&url).unwrap(),
            SecretApiKey::new(READ_KEY.into()).unwrap(),
            LONG,
        )
        .unwrap()
    };
    let command = button("command", 0, json!(true));
    let result = operation_write(
        &fx.read_through_server(unreachable()),
        &fx.bound(&command).await,
    )
    .await;
    assert_eq!(result.outcome, Outcome::Refused, "{result:?}");
    assert_eq!(result.reason.as_deref(), Some(reason::HUB_UNREACHABLE));
    let view = view_with(&view_of(fx.read_through_server(unreachable()))).await;
    assert_eq!(view.blocked, Some(reason::HUB_UNREACHABLE));
    // A read key the Hub refuses is the key's, not the contract's.
    fx.hub_status(401, WITH_CONTRACT);
    let context = fx.read_through_server(fx.hub.client(READ_KEY, LONG));
    let result = operation_write(&context, &fx.bound(&command).await).await;
    assert_eq!(result.reason.as_deref(), Some(reason::HUB_KEY_INVALID));
    assert!(fx.hub.writes().is_empty());
    assert!(fx.server.write_records(10).unwrap().is_empty());
}

#[tokio::test]
async fn a_hub_without_the_contract_is_still_hub_unsupported() {
    let fx = Fixture::new().await;
    let command = button("command", 0, json!(true));
    fx.hub_status(200, BEFORE_CONTRACT);
    let context = fx.read_through_server(fx.hub.client(READ_KEY, LONG));
    let result = operation_write(&context, &fx.bound(&command).await).await;
    assert_eq!(result.reason.as_deref(), Some(reason::HUB_UNSUPPORTED));
    let view = view_with(&view_of(
        fx.read_through_server(fx.hub.client(READ_KEY, LONG)),
    ))
    .await;
    assert_eq!(view.blocked, Some(reason::HUB_UNSUPPORTED));
    assert!(fx.hub.writes().is_empty());
    // With the contract, the same server reads the catalog and it is sent.
    fx.hub_status(200, WITH_CONTRACT);
    let context = fx.read_through_server(fx.hub.client(READ_KEY, LONG));
    let result = operation_write(&context, &fx.bound(&command).await).await;
    assert_eq!(result.outcome, Outcome::Ok, "{result:?}");
    assert_eq!(fx.hub.writes().len(), 1);
}

/// The server no longer has a Hub reader (no Hub record applied): its own
/// code, never `hub_unsupported`.
#[tokio::test]
async fn a_server_without_a_hub_reader_is_hub_no_reader() {
    let fx = Fixture::new().await;
    fx.server.set_hub_reader(None);
    let mut context = fx.context();
    context.hub.reader = Arc::new(fx.server.client());
    let result = operation_write(
        &context,
        &fx.bound(&button("command", 0, json!(true))).await,
    )
    .await;
    assert_eq!(result.reason.as_deref(), Some(reason::HUB_NO_READER));
    assert!(fx.hub.writes().is_empty());
}

/// The server's answers as they would be after the Hub changed once step
/// 4's catalog was read: every later answer names another generation (the
/// same Hub lost and met again) or another `hubId`.
struct ChangedAfterCatalog {
    inner: hub_query::DirectHubQuery,
    other_hub: bool,
    catalogs: AtomicU64,
}

fn shifted(changed: bool, other_hub: bool, hub_id: &mut String, generation: &mut u64) {
    if !changed {
        return;
    }
    if other_hub {
        *hub_id = uuid::Uuid::new_v4().to_string();
    } else {
        *generation += 1;
    }
}

impl HubQuery for ChangedAfterCatalog {
    fn catalog(&self) -> HubCatalogFuture {
        let changed = self.catalogs.fetch_add(1, Ordering::SeqCst) > 0;
        let other_hub = self.other_hub;
        let inner = self.inner.catalog();
        Box::pin(async move {
            let mut answer = inner.await?;
            shifted(
                changed,
                other_hub,
                &mut answer.hub_id,
                &mut answer.hub_generation,
            );
            Ok(answer)
        })
    }

    fn read(&self, tags: Vec<String>) -> HubReadFuture {
        let changed = self.catalogs.load(Ordering::SeqCst) > 0;
        let other_hub = self.other_hub;
        let inner = self.inner.read(tags);
        Box::pin(async move {
            let mut answer = inner.await?;
            shifted(
                changed,
                other_hub,
                &mut answer.hub_id,
                &mut answer.hub_generation,
            );
            Ok(answer)
        })
    }
}

/// #503 P2 and §7.1 3: step 4's catalog and step 8's last read (the
/// condition, or the catalog again) must name one Hub and one generation,
/// or nothing is sent (`hub_mismatch`).
#[tokio::test]
async fn the_catalog_and_the_conditions_come_from_the_same_hub() {
    for other_hub in [false, true] {
        for gated_write in [false, true] {
            let fx = Fixture::gated().await;
            fx.mode(Some(2.0), "good");
            let mut context = fx.context();
            context.hub.reader = Arc::new(ChangedAfterCatalog {
                inner: hub_query::DirectHubQuery(fx.read.clone(), fx.server.instance_id()),
                other_hub,
                catalogs: AtomicU64::new(0),
            });
            let (request, slot) = if gated_write {
                (gated("10", json!(10)), "gated")
            } else {
                (button("command", 0, json!(true)), "command")
            };
            let result = operation_write(&context, &fx.bound(&request).await).await;
            let case = format!("other_hub {other_hub}, gated {gated_write}");
            assert_eq!(result.outcome, Outcome::Refused, "{case}: {result:?}");
            assert_eq!(
                result.reason.as_deref(),
                Some(reason::HUB_MISMATCH),
                "{case}"
            );
            assert!(fx.hub.writes().is_empty(), "{case}: sent");
            assert!(fx.server.write_records(10).unwrap().is_empty(), "{case}");
            let finish = fx.finished(slot).await;
            assert_eq!(finish.reason.as_deref(), Some(reason::HUB_MISMATCH));
            // Unchanged, the same write is sent.
            let result = fx.run(&request).await;
            assert_eq!(result.outcome, Outcome::Ok, "{case}: {result:?}");
        }
    }
}

/// §7.1 の 7: step 4 compares what the confirmation saw (the server's
/// start, the `hubId` and the generation of the values it was opened on)
/// with the server's catalog of now. Any difference is `hub_mismatch`,
/// recorded and never sent; the server is not asked to write. The
/// confirmation of now is sent.
#[tokio::test]
async fn a_confirmation_bound_to_another_start_hub_or_generation_is_hub_mismatch() {
    let fx = Fixture::new().await;
    let seen = fx.seen().await;
    for (case, hub) in [
        (
            "another start of the server",
            HubBinding {
                instance_id: scada_server::InstanceId::generate().to_string(),
                ..seen.clone()
            },
        ),
        (
            "another Hub",
            HubBinding {
                hub_id: uuid::Uuid::new_v4().to_string(),
                ..seen.clone()
            },
        ),
        (
            "another generation",
            HubBinding {
                generation: seen.generation.map(|g| g + 1),
                ..seen.clone()
            },
        ),
    ] {
        let request = OperationWriteRequest {
            hub: Some(hub),
            ..button("command", 0, json!(true))
        };
        let result = fx.run(&request).await;
        assert_eq!(result.outcome, Outcome::Refused, "{case}: {result:?}");
        assert_eq!(
            result.reason.as_deref(),
            Some(reason::HUB_MISMATCH),
            "{case}"
        );
        assert!(result.record_id.is_some(), "{case}: recorded");
    }
    assert!(fx.hub.writes().is_empty());
    assert!(
        fx.server.write_records(10).unwrap().is_empty(),
        "the server was asked"
    );
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::Ok, "{result:?}");
    assert_eq!(fx.hub.writes().len(), 1);
}
