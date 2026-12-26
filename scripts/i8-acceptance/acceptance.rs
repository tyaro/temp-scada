// Compiled inside the pinned industrial e2e_plc_sim test module by run.ps1.
// The only PLC here is Plant's loopback simulator. No installed service is used.
use scada_server::{
    AlarmAckItem, AlarmAckOutcome, AlarmAckRequest, AlarmEvents, AlarmHistoryQuery,
    AlarmLoginRequest, AlarmPassword, HttpClient, MirrorEvent, ServerClient, ServerCore,
};

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

async fn serve_issuer(
    router: axum::Router,
) -> (String, String, String, tokio::task::JoinHandle<()>) {
    use hyper_util::{
        rt::{TokioExecutor, TokioIo},
        server::conn::auto::Builder,
        service::TowerToHyperService,
    };
    use tokio_rustls::{
        rustls::{pki_types::PrivatePkcs8KeyDer, ServerConfig},
        TlsAcceptor,
    };
    let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
    let tls = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.cert.der().clone()],
            PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der()).into(),
        )
        .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(tls));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("https://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let service = TowerToHyperService::new(router.clone());
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                if let Ok(stream) = acceptor.accept(socket).await {
                    let _ = Builder::new(TokioExecutor::new())
                        .serve_connection(TokioIo::new(stream), service)
                        .await;
                }
            });
        }
    });
    (
        origin,
        cert.cert.pem(),
        sha256_hex(cert.cert.der().as_ref()),
        task,
    )
}

async fn terminal(
    core: &ServerCore,
    lan: Option<std::net::Ipv4Addr>,
) -> (
    scada_server::LanListener,
    HttpClient,
    scada_server::TerminalId,
) {
    let pin = core
        .set_lan_listen(scada_server::LanListen {
            enabled: true,
            address: lan.unwrap_or(std::net::Ipv4Addr::LOCALHOST).into(),
            port: if lan.is_some() { 18735 } else { 0 },
        })
        .unwrap()
        .unwrap();
    let listener = scada_server::LanListener::bind(core).await.unwrap();
    let (client, id) = pair_terminal(core, &listener, "試験端末").await;
    if lan.is_some() {
        eprintln!("PIN {pin}");
    }
    (listener, client, id)
}

async fn pair_terminal(
    core: &ServerCore,
    listener: &scada_server::LanListener,
    label: &str,
) -> (HttpClient, scada_server::TerminalId) {
    let pin = core.lan_certificate_fingerprint().unwrap().unwrap();
    let target = scada_server::SharedTarget {
        url: listener.url().into(),
        service_id: core.service_id(),
        certificate_fingerprint: Some(pin),
    };
    let clock: scada_server::PairingClock = Arc::new(std::time::Instant::now);
    let mut pairing = scada_server::TerminalPairing::start(&target.url, label, clock())
        .await
        .unwrap();
    core.approve_pairing(core.pairings().unwrap()[0].pairing_id)
        .unwrap();
    let registered = pairing.confirm(&clock).await.unwrap();
    let client = HttpClient::new(&target)
        .unwrap()
        .with_key(registered.terminal_key);
    (client, registered.terminal_id)
}

async fn join(
    scenario: &Scenario,
    plant: &Plant,
    core: &ServerCore,
    id: scada_server::TerminalId,
    auth: &scada_host::auth_phase::AuthHost,
) -> tokio::task::JoinHandle<()> {
    let (draft, secret, server) = registration(plant, Some((core, id))).await;
    match scenario {
        #[cfg(windows)]
        Scenario::WindowsCredential => {
            windows_credential::install_windows_fixture(core, auth, &draft, &secret).await
        }
        _ => scada_host::shared_identity::install_loopback_fixture(core, auth, &draft, secret)
            .await
            .unwrap(),
    }
    grant_operator(plant).await;
    server
}

async fn registration(
    plant: &Plant,
    viewer: Option<(&ServerCore, scada_server::TerminalId)>,
) -> (String, String, tokio::task::JoinHandle<()>) {
    use banto_admin_services::audit::AuditLogService;
    let role = &plant.server.as_ref().unwrap().issuer.role;
    let issuer = role.issuer();
    let aud = banto_identity::Audience::new("scada", "1234567890abcdef1234567890abcdef").unwrap();
    let app = issuer
        .register_app(&aud, "SCADA integration")
        .await
        .unwrap()
        .value;
    let keys = issuer.key_snapshot().unwrap();
    let router = role.app_router(AuditLogService::new(banto_storage::Db::Sqlite(
        plant.hub().pool.clone(),
    )));
    let (origin, pem, tls_pin, server) = serve_issuer(router).await;
    let draft = json!({"origin":origin,"certificatePem":pem,"issuer":keys.iss,"publicKey":issuer.current_key().to_hex(),"signedKeys":keys.key_list,"audience":aud.to_string(),"viewerTerminals":viewer.map(|(_, id)| id).into_iter().collect::<Vec<_>>()});
    let mut draft = draft.to_string();
    if let Some((core, _)) = viewer {
        // Use the Editor's offline check before handing the exact JSON to the fixture.
        let terminals = core.terminals().unwrap();
        let key_pin = sha256_hex(&issuer.current_key().to_bytes());
        let prepare = |pin: &str| {
            scada_host::shared_identity::preview(
                core.service_id(),
                &terminals,
                &draft,
                pin,
                &key_pin,
            )
        };
        assert!(prepare(&"0".repeat(64)).is_err());
        let prepared = serde_json::to_value(prepare(&tls_pin).unwrap()).unwrap();
        draft = prepared["json"].as_str().unwrap().to_owned();
        assert!(!draft.contains(app.secret.expose()));
        assert_eq!(
            prepared["account"],
            format!("{}/{}", core.service_id(), sha256_hex(draft.as_bytes()))
        );
    }
    (draft, app.secret.expose().to_owned(), server)
}

async fn grant_operator(plant: &Plant) {
    use banto_admin_services::permissions::PermissionKey;
    let issuer = plant.server.as_ref().unwrap().issuer.role.issuer();
    let aud = banto_identity::Audience::new("scada", "1234567890abcdef1234567890abcdef").unwrap();
    let ack = PermissionKey::parse("scada.alarm.ack").unwrap();
    let operate = PermissionKey::parse("scada.equipment.operate").unwrap();
    tokio::time::timeout(WAIT, async {
        loop {
            let catalogs = issuer.app_permission_catalogs().await.unwrap();
            if catalogs.iter().any(|c| {
                c.app.aud == aud
                    && [&ack, &operate]
                        .iter()
                        .all(|k| c.entries.iter().any(|e| &e.key == *k))
            }) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("SCADA permission catalog did not reach the issuer");
    set_operator_permissions(plant, &[ack, operate]).await;
}

async fn set_operator_permissions(
    plant: &Plant,
    permissions: &[banto_admin_services::permissions::PermissionKey],
) {
    let fixture = &plant.server.as_ref().unwrap().issuer;
    let issuer = fixture.role.issuer();
    let user = fixture.account("op1").await;
    let pool = banto_storage::connect_sqlite(plant.dir.path().join("test-issuer.db"))
        .await
        .unwrap();
    let version: i64 = sqlx::query_scalar("SELECT version FROM users WHERE id = ?")
        .bind(user.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    issuer
        .set_app_permissions(user.id, "scada", permissions, version, issuer::OWNER)
        .await
        .unwrap();
    pool.close().await;
}

async fn next_alarm(stream: &mut impl AlarmEvents, kind: &str) -> scada_server::AlarmEventRow {
    tokio::time::timeout(WAIT, async {
        loop {
            match stream
                .next_event()
                .await
                .unwrap()
                .expect("alarm stream ended")
            {
                MirrorEvent::Change(change) => {
                    if let Some(event) = change.events.into_iter().find(|e| e.kind == kind) {
                        return event;
                    }
                }
                MirrorEvent::State(status) => {
                    eprintln!("mirror {:?} {:?}", status.state, status.reason)
                }
                _ => (),
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("missing alarm event {kind}"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn i8_scada_acceptance() {
    exercise(Scenario::Loopback).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn i8_recovery_acceptance() {
    exercise(Scenario::Recovery).await;
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "temporarily writes one disposable Windows credential"]
async fn i8_windows_credential_acceptance() {
    exercise(Scenario::WindowsCredential).await;
}

#[cfg(windows)]
mod windows_credential;

// hosts.py starts an empty, unjoined Alarm Server in a private console.
// Exercise the real mirror's key refusal without provisioning any API key.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the isolated console host runner"]
async fn i8_host_refusal() {
    let _ = tokio_rustls::rustls::crypto::aws_lc_rs::default_provider().install_default();
    let port: u16 = std::env::var("I8_ALARM_PORT").unwrap().parse().unwrap();
    assert_ne!(port, 0);
    let root = tempfile::tempdir().unwrap();
    let core =
        ServerCore::start(scada_server::ServerConfig::new(root.path().join("server"))).unwrap();
    let (listener, client, _) = terminal(&core, None).await;
    let subscription = client.subscribe().await.unwrap();
    core.set_alarm_server(
        &format!("http://127.0.0.1:{port}"),
        None,
        "al_i8_never_issued_dummy",
    )
    .unwrap();
    tokio::time::timeout(WAIT, async {
        loop {
            let mirror = client.alarm_status().await.unwrap().mirror;
            assert!(!mirror.current);
            if mirror.state == scada_server::MirrorState::AlarmKeyInvalid {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("expected alarm_key_invalid for an unissued key");
    drop((subscription, listener));
    core.stop();
}

enum Scenario {
    #[cfg(windows)]
    WindowsCredential,
    Loopback,
    Recovery,
    Sessions,
    Buzzer,
    Desktop,
    Definitions,
    Labels,
    Rollback,
    Switching,
    Lan(std::net::Ipv4Addr, std::net::Ipv4Addr),
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires an explicitly selected second terminal"]
async fn i8_lan_acceptance() {
    let address = |key| {
        let ip: std::net::Ipv4Addr = std::env::var(key).unwrap().parse().unwrap();
        assert!(ip.is_private() || ip.is_loopback());
        ip
    };
    exercise(Scenario::Lan(address("I8_LISTEN"), address("I8_PEER"))).await;
}

async fn wait_for_peer(
    core: &ServerCore,
    peer: std::net::Ipv4Addr,
    name: &str,
    gate: &std::path::Path,
) -> scada_server::TerminalId {
    let mut approved = false;
    tokio::time::timeout(Duration::from_secs(420), async {
        loop {
            if !approved {
                for p in core.pairings().unwrap() {
                    if p.peer == peer && p.terminal_name == name && p.terminal_confirmed {
                        if let Ok(number) = std::fs::read_to_string(gate) {
                            assert_eq!(number.trim(), p.number);
                            std::fs::remove_file(gate).unwrap();
                            core.approve_pairing(p.pairing_id).unwrap();
                            approved = true;
                            break;
                        }
                    }
                }
            } else if let Some(t) = core
                .terminals()
                .unwrap()
                .into_iter()
                .find(|t| t.name == name && t.connections > 0)
            {
                return t.id;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("second terminal timed out")
}

async fn integration_key(addr: SocketAddr, admin: &str, name: &str) -> Value {
    let (status, key) = call(
        addr,
        "POST",
        "/api/api-keys",
        admin,
        &[],
        Some(&json!({"name":name,"scopes":["alarm.read","alarm.ack"]})),
    )
    .await;
    assert_eq!(status, 201, "create {name}");
    key
}

fn attach_test_hub(core: &ServerCore, hub: &TestHub) {
    let reader = Arc::new(
        banto_tagclient::RestClient::with_request_timeout(
            banto_tagclient::Endpoint::new(hub.url()).unwrap(),
            banto_tagclient::SecretApiKey::new(hub.api_key.clone()).unwrap(),
            Duration::from_secs(5),
        )
        .unwrap(),
    );
    core.set_hub_reader(Some(Arc::new(scada_server::RestHubReader::new(Arc::new(
        move || Some(reader.clone()),
    )))));
}

async fn exercise(scenario: Scenario) {
    let lan = match scenario {
        Scenario::Lan(local, peer) => Some((local, peer)),
        _ => None,
    };
    let _ = tokio_rustls::rustls::crypto::aws_lc_rs::default_provider().install_default();
    let mut plant = Plant::new().await;
    let admin = login(plant.addr(), issuer::OWNER, issuer::PASSWORD).await;
    let key = integration_key(plant.addr(), &admin, "SCADA A").await;
    if matches!(scenario, Scenario::Desktop) && std::env::var_os("I8_EMBEDDED_EXE").is_some() {
        dual_desktop(&mut plant, key["key"].as_str().unwrap()).await;
        plant.shutdown().await;
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let auth = scada_host::auth_phase::AuthHost::start(dir.path())
        .await
        .unwrap();
    let core =
        ServerCore::start(scada_server::ServerConfig::new(dir.path().join("server"))).unwrap();
    let (listener, client, id) = terminal(&core, lan.map(|p| p.0)).await;
    let issuer_task = join(&scenario, &plant, &core, id, &auth).await;
    attach_test_hub(&core, plant.hub());
    if matches!(scenario, Scenario::Switching) {
        switch_servers(&mut plant, &core, &client, key["key"].as_str().unwrap()).await;
        drop(listener);
        core.stop();
        issuer_task.abort();
        plant.shutdown().await;
        return;
    }
    let (address, target) = match scenario {
        Scenario::Labels | Scenario::Rollback => same_address(plant.addr()).await,
        _ => (plant.addr(), Arc::new(std::sync::Mutex::new(plant.addr()))),
    };
    let cid = core
        .set_alarm_server(
            &format!("http://{address}"),
            None,
            key["key"].as_str().unwrap(),
        )
        .unwrap();
    if matches!(scenario, Scenario::Sessions | Scenario::Buzzer) {
        let (other, other_id) = pair_terminal(&core, &listener, "試験端末B").await;
        assert_ne!(id, other_id);
        if matches!(scenario, Scenario::Buzzer) {
            mixed_buzzer(&mut plant, &core, &client, &other, cid).await;
        } else {
            separate_sessions(&mut plant, &core, id, &client, &other, cid).await;
        }
        drop(listener);
        core.stop();
        issuer_task.abort();
        plant.shutdown().await;
        return;
    }
    if matches!(scenario, Scenario::Definitions) {
        apply_definitions(&mut plant, &core, cid).await;
        drop(listener);
        core.stop();
        issuer_task.abort();
        plant.shutdown().await;
        return;
    }
    if matches!(scenario, Scenario::Labels) {
        classes(&mut plant, &core, &client, cid, &target).await;
        drop(listener);
        core.stop();
        issuer_task.abort();
        plant.shutdown().await;
        return;
    }
    if matches!(scenario, Scenario::Rollback) {
        there_and_back(&mut plant, &core, &client, cid, &target).await;
        drop(listener);
        core.stop();
        issuer_task.abort();
        plant.shutdown().await;
        return;
    }
    if matches!(scenario, Scenario::Desktop) {
        core.set_alarm_source(scada_server::AlarmSource::AlarmServer)
            .unwrap();
        #[cfg(windows)]
        if std::env::var_os("I8_RELEASE_EDITOR").is_some() {
            release_editor(&mut plant, &core, cid, key["key"].as_str().unwrap()).await;
            drop(listener);
            core.stop();
            issuer_task.abort();
            plant.shutdown().await;
            return;
        }
        desktop_alarm(&mut plant, &core, &client, listener).await;
        core.stop();
        issuer_task.abort();
        plant.shutdown().await;
        return;
    }
    if matches!(scenario, Scenario::Recovery) {
        recover(
            &mut plant,
            &core,
            &client,
            listener,
            AlarmLoginRequest {
                connection_id: cid,
                username: "op1".into(),
                password: AlarmPassword::new("op1-password-1"),
            },
        )
        .await;
        core.stop();
        issuer_task.abort();
        plant.shutdown().await;
        return;
    }
    let subscription = client.subscribe().await.unwrap();
    let mut stream = client.alarms().await.unwrap();
    tokio::time::timeout(WAIT, async {
        loop {
            match stream.next_event().await.unwrap().unwrap() {
                MirrorEvent::Snapshot(snapshot) => {
                    assert_eq!(
                        snapshot.hub_id.as_deref(),
                        Some(plant.hub().hub_id.as_str())
                    );
                    break;
                }
                MirrorEvent::State(status) => {
                    eprintln!("initial mirror {:?} {:?}", status.state, status.reason)
                }
                _ => (),
            }
        }
    })
    .await
    .expect("no SCADA mirror snapshot");
    let session = client.desktop_login("op1", "op1-password-1").await.unwrap();
    let person = client.desktop_check(&session).await.unwrap();
    let uid = plant
        .server
        .as_ref()
        .unwrap()
        .issuer
        .account("op1")
        .await
        .account_uid
        .unwrap();
    assert_eq!(person.sub, uid);
    assert!(person.operate);
    let credentials = |username: &str, password: &str| AlarmLoginRequest {
        connection_id: cid,
        username: username.into(),
        password: AlarmPassword::new(password),
    };
    assert!(client
        .scada_ack_login(&credentials("eng", "eng-password-1"))
        .await
        .is_err());
    let cursor = get(plant.addr(), &plant.key, EVENTS_PATH).await["next"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut last_ack = None;
    for personal in [true, false] {
        plant.plc_at(T_ON);
        let raised = next_alarm(&mut stream, "occurred").await;
        plant.plc_at(T_OFF);
        let returned = next_alarm(&mut stream, "returned").await;
        assert_eq!(raised.occurrence, returned.occurrence);
        let req = AlarmAckRequest {
            connection_id: cid,
            items: vec![AlarmAckItem {
                id: ALARM.into(),
                occurrence: returned.occurrence.unwrap(),
                recurrence: returned.recurrence.unwrap().try_into().unwrap(),
            }],
        };
        let login = if personal {
            credentials("op1", "op1-password-1")
        } else {
            credentials("", "")
        };
        let grant = client.scada_ack_login(&login).await.unwrap();
        if !personal {
            // A logged-in desktop cannot silently downgrade to an anonymous ACK.
            let denied = client.alarm_ack(&req, &grant.token).await.unwrap_err();
            assert_eq!(denied.code, scada_server::ErrorCode::AlarmPermissionDenied);
            client.desktop_logout(&session).await.unwrap();
            assert!(client.desktop_check(&session).await.is_err());
        }
        let ack = client.alarm_ack(&req, &grant.token).await.unwrap();
        assert_eq!(ack.results[0].result, AlarmAckOutcome::Accepted);
        let mut event = next_alarm(&mut stream, "acked").await;
        assert_eq!(event.actor_source.as_deref(), Some("scada"));
        assert_eq!(event.actor_terminal.as_deref(), Some("試験端末"));
        assert_eq!(
            event.actor.as_deref(),
            Some(if personal { "op1" } else { "閲覧者" })
        );
        assert_eq!(
            event.actor_scada_id.as_deref(),
            personal.then_some(uid.as_str())
        );
        assert!(event.actor_account_uid.is_none());
        // Upstream HistoryEvent adds source and hub_id to StoredEvent.
        assert_eq!(event.source, None);
        assert_eq!(event.hub_id, None);
        event.source = Some("alarmServer".into());
        event.hub_id = Some(plant.hub().hub_id.clone());
        let history = client
            .alarm_history(&AlarmHistoryQuery::default())
            .await
            .unwrap();
        assert_eq!(
            history.events.iter().find(|e| e.event_id == event.event_id),
            Some(&event)
        );
        client
            .alarm_logout(
                &scada_server::AlarmLogoutRequest { connection_id: cid },
                &grant.token,
            )
            .await
            .unwrap();
        last_ack = Some(req);
    }
    let page = get(
        plant.addr(),
        &plant.key,
        &format!("{EVENTS_PATH}?after={cursor}"),
    )
    .await;
    assert_eq!(page["reset"], false);
    assert!(page["gap"].is_null());
    let events = page["events"].as_array().unwrap();
    assert_eq!(
        kinds(events),
        ["occurred", "returned", "acked", "occurred", "returned", "acked"]
    );
    let confirmations: Vec<_> = events.iter().filter(|e| e["kind"] == "acked").collect();
    assert_eq!(confirmations[0]["actor_scada_id"], uid);
    assert_eq!(confirmations[1].get("actor_scada_id"), Some(&Value::Null));
    if matches!(scenario, Scenario::Loopback) {
        // Same two Runtime routes as the witnessed test, using the disposable Plant.
        let server_name = format!(
            "SCADA server {}",
            std::env::var("COMPUTERNAME")
                .ok()
                .filter(|name| !name.is_empty()
                    && name.len() <= 40
                    && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
                .unwrap_or_else(|| core.service_id().to_string())
        );
        let mut previous = None;
        for (embedded, terminal) in [(false, "試験端末"), (true, server_name.as_str())] {
            plant.plc_at(T_ON);
            let raised = next_alarm(&mut stream, "occurred").await;
            assert_ne!(raised.occurrence, previous);
            let req = AlarmAckRequest {
                connection_id: cid,
                items: vec![AlarmAckItem {
                    id: ALARM.into(),
                    occurrence: raised.occurrence.clone().unwrap(),
                    recurrence: raised.recurrence.unwrap().try_into().unwrap(),
                }],
            };
            let answer = if embedded {
                core.client().desktop_ack(req, None).await
            } else {
                client.desktop_ack(&req, None).await
            }
            .unwrap();
            assert_eq!(answer.results[0].result, AlarmAckOutcome::Accepted);
            let ack = next_alarm(&mut stream, "acked").await;
            assert_eq!(ack.occurrence, raised.occurrence);
            plant.plc_at(T_OFF);
            let returned = next_alarm(&mut stream, "returned").await;
            assert_eq!(returned.occurrence, raised.occurrence);
            let history = client
                .alarm_history(&AlarmHistoryQuery::default())
                .await
                .unwrap();
            let round: Vec<_> = history
                .events
                .iter()
                .filter(|e| e.occurrence == raised.occurrence)
                .collect();
            assert_eq!(
                round.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(),
                ["returned", "acked", "occurred"]
            );
            assert_eq!(round[1].event_id, ack.event_id);
            assert_eq!(round[1].actor_terminal.as_deref(), Some(terminal));
            assert_eq!(round[1].actor_source.as_deref(), Some("scada"));
            assert_eq!(round[1].actor.as_deref(), Some("閲覧者"));
            assert!(round[1].actor_scada_id.is_none() && round[1].actor_account_uid.is_none());
            previous = raised.occurrence;
        }
    }
    if let Some((_, peer)) = lan {
        let gate = format!("compare-{}", std::process::id());
        assert!(!std::path::Path::new(&gate).exists());
        eprintln!("READY {gate}");
        let peer_id = wait_for_peer(&core, peer, "I8-peer", std::path::Path::new(&gate)).await;
        plant.plc_at(T_ON);
        let raised = next_alarm(&mut stream, "occurred").await;
        plant.plc_at(T_OFF);
        let returned = next_alarm(&mut stream, "returned").await;
        let ack = next_alarm(&mut stream, "acked").await;
        assert_eq!(raised.occurrence, returned.occurrence);
        assert_eq!(ack.occurrence, raised.occurrence);
        assert_eq!(ack.actor_terminal.as_deref(), Some("I8-peer"));
        assert_eq!(ack.actor_scada_id.as_deref(), Some(uid.as_str()));
        assert_eq!(ack.actor_source.as_deref(), Some("scada"));
        tokio::time::timeout(WAIT, async {
            while core
                .terminals()
                .unwrap()
                .iter()
                .any(|t| t.id == peer_id && t.connections > 0)
            {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .unwrap();
        core.revoke_terminal(peer_id).unwrap();
        eprintln!("PASS peer ACK");
    }
    let key_id = key["id"].as_i64().unwrap();
    let grant = client
        .scada_ack_login(&credentials(issuer::OWNER, issuer::PASSWORD))
        .await
        .unwrap();
    let (status, _) = call(
        plant.addr(),
        "POST",
        &format!("/api/api-keys/{key_id}/revoke"),
        &admin,
        &[],
        None,
    )
    .await;
    assert_eq!(status, 200);
    let req = last_ack.unwrap();
    let failed = client.alarm_ack(&req, &grant.token).await.unwrap_err();
    assert_eq!(failed.code, scada_server::ErrorCode::AlarmKeyInvalid);
    tokio::time::timeout(WAIT, async {
        loop {
            if client.alarm_status().await.unwrap().mirror.state
                == scada_server::MirrorState::AlarmKeyInvalid
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("missing key revocation warning");
    let read_only = core
        .set_alarm_server(&format!("http://{}", plant.addr()), None, &plant.key)
        .unwrap();
    assert!(client.alarm_ack(&req, &grant.token).await.is_err());
    let mut new_req = req;
    new_req.connection_id = read_only;
    let read_grant = client
        .scada_ack_login(&AlarmLoginRequest {
            connection_id: read_only,
            ..credentials(issuer::OWNER, issuer::PASSWORD)
        })
        .await
        .unwrap();
    assert_eq!(
        client
            .alarm_ack(&new_req, &read_grant.token)
            .await
            .unwrap_err()
            .code,
        scada_server::ErrorCode::AlarmPermissionDenied
    );
    let fresh = client.desktop_login("op1", "op1-password-1").await.unwrap();
    assert_eq!(client.desktop_check(&fresh).await.unwrap().sub, uid);
    core.revoke_terminal(id).unwrap();
    assert!(client.desktop_check(&fresh).await.is_err());
    drop((stream, subscription, listener));
    core.stop();
    issuer_task.abort();
    plant.shutdown().await;
}
