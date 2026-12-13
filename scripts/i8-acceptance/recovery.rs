// Cut only the fixture's alarm-server -> Hub sockets. Keep the Hub collecting.
async fn hub_link(hub: &TestHub, listen: SocketAddr) -> (SocketAddr, tokio::task::JoinHandle<()>) {
    loopback_link(hub.server.local_addr(), listen, None).await
}

// Reject connections until the test has inspected both windows. Never
// forward a request that arrived during the simulated outage.
async fn loopback_link(
    dest: SocketAddr,
    listen: SocketAddr,
    resume: Option<std::path::PathBuf>,
) -> (SocketAddr, tokio::task::JoinHandle<()>) {
    assert!(dest.ip().is_loopback() && listen.ip().is_loopback());
    let socket = tokio::net::TcpListener::bind(listen).await.unwrap();
    let bound = socket.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let mut connections = tokio::task::JoinSet::new();
        while let Ok((mut downstream, _)) = socket.accept().await {
            if resume.as_ref().is_some_and(|path| !path.exists()) {
                continue;
            }
            connections.spawn(async move {
                if let Ok(mut upstream) = tokio::net::TcpStream::connect(dest).await {
                    let _ = tokio::io::copy_bidirectional(&mut downstream, &mut upstream).await;
                }
            });
            while connections.try_join_next().is_some() {}
        }
    });
    (bound, task)
}

async fn current_snapshot(stream: &mut impl AlarmEvents) -> Box<scada_server::MirrorSnapshot> {
    tokio::time::timeout(WAIT, async {
        loop {
            if let MirrorEvent::Snapshot(s) = stream.next_event().await.unwrap().unwrap() {
                return s;
            }
        }
    })
    .await
    .expect("no fresh snapshot")
}

async fn recover(
    plant: &mut Plant,
    core: &ServerCore,
    client: &HttpClient,
    listener: scada_server::LanListener,
    login: AlarmLoginRequest,
) {
    let cid = login.connection_id;
    let subscription = client.subscribe().await.unwrap();
    let mut stream = client.alarms().await.unwrap();
    let initial = current_snapshot(&mut stream).await;
    let grant = client.scada_ack_login(&login).await.unwrap();
    let session = client.desktop_login("op1", "op1-password-1").await.unwrap();

    // The terminal goes away while SCADA and the whole upstream stay up.
    let address = listener.local_addr();
    drop(listener);
    tokio::time::timeout(WAIT, async {
        while core.terminals().unwrap().iter().any(|t| t.connections != 0) {
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("terminal still connected");
    assert!(client.alarm_status().await.is_err());
    drop((subscription, stream));
    plant.plc_at(T_ON);
    let raised = plant
        .wait_snapshot("発報", |s| {
            condition(s, ALARM)["display"] == "active_unacked"
        })
        .await;
    plant.plc_at(T_OFF);
    plant
        .wait_snapshot("復帰", |s| {
            condition(s, ALARM)["display"] == "returned_unacked"
        })
        .await;
    core.set_lan_listen(scada_server::LanListen {
        enabled: true,
        address: address.ip(),
        port: address.port(),
    })
    .unwrap();
    let _listener = scada_server::LanListener::bind(core).await.unwrap();
    let _subscription = client.subscribe().await.unwrap();
    let mut stream = client.alarms().await.unwrap();
    let fresh = current_snapshot(&mut stream).await;
    assert_eq!(fresh.connection_id, cid);
    assert!(fresh.seq > initial.seq);
    let row = &fresh
        .conditions
        .iter()
        .find(|c| c.condition.id == ALARM)
        .unwrap()
        .condition;
    assert!(!row.active && !row.acked);
    assert_eq!(
        row.occurrence.as_deref(),
        condition(&raised, ALARM)["occurrence"].as_str()
    );
    let req = AlarmAckRequest {
        connection_id: cid,
        items: vec![AlarmAckItem {
            id: ALARM.into(),
            occurrence: row.occurrence.clone().unwrap(),
            recurrence: row.recurrence,
        }],
    };
    assert!(client.desktop_check(&session).await.is_err());
    assert_eq!(
        client.alarm_ack(&req, &grant.token).await.unwrap_err().code,
        scada_server::ErrorCode::AlarmSessionExpired
    );
    let history = client
        .alarm_history(&AlarmHistoryQuery::default())
        .await
        .unwrap();
    assert_eq!(
        history
            .events
            .iter()
            .filter(|e| e.occurrence == row.occurrence)
            .map(|e| e.kind.as_str())
            .collect::<Vec<_>>(),
        ["returned", "occurred"]
    );
    let renewed = client.scada_ack_login(&login).await.unwrap();
    assert_eq!(
        client
            .alarm_ack(&req, &renewed.token)
            .await
            .unwrap()
            .results[0]
            .result,
        AlarmAckOutcome::Accepted
    );
    let before = next_alarm(&mut stream, "acked").await;
    assert_eq!(before.occurrence, row.occurrence);
    assert!(before.actor_scada_id.is_some());

    // Restart the alarm server at the same address, with the same DB and read key.
    plant.plc_at(T_ON);
    let pending = next_alarm(&mut stream, "occurred").await;
    let desktop = client.desktop_login("op1", "op1-password-1").await.unwrap();
    let addr = plant.addr();
    plant.server.take().unwrap().shutdown().await.unwrap();
    tokio::time::timeout(WAIT, async {
        loop {
            if let MirrorEvent::State(s) = stream.next_event().await.unwrap().unwrap() {
                if !s.current
                    && matches!(
                        s.state,
                        scada_server::MirrorState::Disconnected
                            | scada_server::MirrorState::Unreachable
                    )
                {
                    break;
                }
            }
        }
    })
    .await
    .expect("outage not reported");
    let offline_ack = AlarmAckRequest {
        connection_id: cid,
        items: vec![AlarmAckItem {
            id: ALARM.into(),
            occurrence: pending.occurrence.clone().unwrap(),
            recurrence: pending.recurrence.unwrap().try_into().unwrap(),
        }],
    };
    assert_eq!(
        client
            .alarm_ack(&offline_ack, &renewed.token)
            .await
            .unwrap_err()
            .code,
        scada_server::ErrorCode::AlarmUncertain
    );
    let (link, task) = hub_link(plant.hub(), "127.0.0.1:0".parse().unwrap()).await;
    let mut config = Config::with_data_dir(plant.dir.path());
    config.listen = addr;
    config.hub_id = Some(plant.hub().hub_id.clone());
    let factory = tagclient_factory(HubConfig {
        url: format!("http://{link}"),
        api_key: plant.hub().api_key.clone(),
        tls_pinned_certs: Vec::new(),
    });
    plant.server = Some(start_with_hub_links(config, factory).await.unwrap());
    // Legacy alarm-server sessions live in the restarted process. The SCADA
    // grant checked earlier belongs to the terminal connection instead.
    let (code, _) = call(
        plant.addr(),
        "GET",
        alarms::SNAPSHOT_PATH,
        &plant.op,
        &[],
        None,
    )
    .await;
    assert_eq!(code, 401);
    let restarted = current_snapshot(&mut stream).await;
    assert_eq!(restarted.connection_id, cid);
    assert!(restarted.mirror_generation > fresh.mirror_generation);
    let held = &restarted
        .conditions
        .iter()
        .find(|c| c.condition.id == ALARM)
        .unwrap()
        .condition;
    assert_eq!(held.occurrence, pending.occurrence);
    assert!(held.active && !held.acked);
    plant
        .wait_snapshot("再照合", |s| {
            s["engine"]["state"] == "running" && condition(s, ALARM)["unavailable"].is_null()
        })
        .await;

    // Check the failed request was not replayed before explicitly confirming
    // the recovered occurrence with the original terminal grant.
    let history = client
        .alarm_history(&AlarmHistoryQuery::default())
        .await
        .unwrap();
    assert!(history
        .events
        .iter()
        .any(|e| e.event_id == pending.event_id));
    assert!(!history
        .events
        .iter()
        .any(|e| e.occurrence == held.occurrence && e.kind == "acked"));
    let retry = AlarmAckRequest {
        connection_id: restarted.connection_id,
        items: vec![AlarmAckItem {
            id: held.id.clone(),
            occurrence: held.occurrence.clone().unwrap(),
            recurrence: held.recurrence.try_into().unwrap(),
        }],
    };
    assert_eq!(
        client
            .alarm_ack(&retry, &renewed.token)
            .await
            .unwrap()
            .results[0]
            .result,
        AlarmAckOutcome::Accepted
    );
    let after = next_alarm(&mut stream, "acked").await;
    assert_eq!(after.occurrence, held.occurrence);
    assert_eq!(after.actor_scada_id, before.actor_scada_id);
    assert_eq!(after.actor.as_deref(), Some("op1"));
    assert_eq!(after.actor_terminal.as_deref(), Some("試験端末"));
    plant.plc_at(T_OFF);
    assert_eq!(
        next_alarm(&mut stream, "returned").await.occurrence,
        held.occurrence
    );
    // An explicit confirmation must refer to the occurrence observed after recovery.
    let viewer_login = AlarmLoginRequest {
        connection_id: cid,
        username: String::new(),
        password: AlarmPassword::new(""),
    };
    // The alarm server restart must not silently downgrade a personal SCADA grant.
    assert_eq!(
        client
            .scada_ack_login(&viewer_login)
            .await
            .unwrap_err()
            .code,
        scada_server::ErrorCode::AlarmPermissionDenied
    );
    client
        .alarm_logout(
            &scada_server::AlarmLogoutRequest { connection_id: cid },
            &renewed.token,
        )
        .await
        .unwrap();
    // Keep the original subscription open after personal logout.
    plant.plc_at(T_ON);
    let pending = next_alarm(&mut stream, "occurred").await;
    assert_ne!(pending.occurrence, held.occurrence);

    client.desktop_check(&desktop).await.unwrap();
    client.desktop_logout(&desktop).await.unwrap();
    assert!(client.desktop_check(&desktop).await.is_err());
    task.abort();
    let _ = task.await;
    plant
        .wait_snapshot("Hub 通信断", |s| s["engine"]["state"] == "unavailable")
        .await;
    plant.plc_at(T_OFF);
    let mut last = plant.hub_last_attempt_ms().unwrap();
    tokio::time::timeout(WAIT, async {
        for _ in 0..2 {
            while plant.hub_last_attempt_ms().unwrap() <= last {
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
            last = plant.hub_last_attempt_ms().unwrap();
        }
    })
    .await
    .unwrap();
    let offline = plant.snapshot().await;
    assert_eq!(condition(&offline, ALARM)["display"], "active_unacked");
    let (_, restored) = hub_link(plant.hub(), link).await;
    let returned = next_alarm(&mut stream, "returned").await;
    assert_eq!(returned.occurrence, pending.occurrence);
    assert!(returned.changed_while_unavailable());
    let history = client
        .alarm_history(&AlarmHistoryQuery::default())
        .await
        .unwrap();
    assert!(history
        .events
        .iter()
        .any(|e| e.event_id == returned.event_id && e.changed_while_unavailable()));
    assert!(!history
        .events
        .iter()
        .any(|e| e.occurrence == pending.occurrence && e.kind == "acked"));
    let request = AlarmAckRequest {
        connection_id: cid,
        items: vec![AlarmAckItem {
            id: ALARM.into(),
            occurrence: returned.occurrence.clone().unwrap(),
            recurrence: returned.recurrence.unwrap().try_into().unwrap(),
        }],
    };
    assert_eq!(
        client
            .alarm_ack(&request, &renewed.token)
            .await
            .unwrap_err()
            .code,
        scada_server::ErrorCode::AlarmSessionExpired
    );
    let viewer = client.scada_ack_login(&viewer_login).await.unwrap();
    let result = client.alarm_ack(&request, &viewer.token).await.unwrap();
    assert_eq!(result.results[0].result, AlarmAckOutcome::Accepted);
    let ack = next_alarm(&mut stream, "acked").await;
    assert_eq!(ack.occurrence, returned.occurrence);
    assert_eq!(ack.actor_terminal.as_deref(), Some("試験端末"));
    assert_eq!(ack.actor.as_deref(), Some("閲覧者"));
    assert!(ack.actor_scada_id.is_none());
    let history = client
        .alarm_history(&AlarmHistoryQuery::default())
        .await
        .unwrap();
    let round: Vec<_> = history
        .events
        .iter()
        .filter(|e| e.occurrence == pending.occurrence)
        .collect();
    assert_eq!(
        round.iter().map(|e| &e.event_id).collect::<Vec<_>>(),
        [&ack.event_id, &returned.event_id, &pending.event_id]
    );
    assert_eq!(round[0].actor_terminal, ack.actor_terminal);
    assert!(round[0].actor_scada_id.is_none());
    restored.abort();
    let _ = restored.await;
}
