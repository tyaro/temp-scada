// P6b-6 §8.13. The terminal keeps its original credential and certificate pin.
async fn expect_mismatch(stream: &mut impl AlarmEvents) {
    tokio::time::timeout(WAIT, async {
        loop {
            match stream.next_event().await.unwrap().unwrap() {
                MirrorEvent::State(state)
                    if state.state == scada_server::MirrorState::AlarmHubMismatch =>
                {
                    assert!(!state.has_mirror && !state.current);
                    return;
                }
                MirrorEvent::State(_) => (),
                _ => panic!("alarm data delivered with the wrong Hub"),
            }
        }
    })
    .await
    .expect("missing Hub mismatch");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn i8_restart_acceptance() {
    use scada_server::{AlarmSource, LanListener, MemoryAlarmKeys, ServerConfig};
    let _ = tokio_rustls::rustls::crypto::aws_lc_rs::default_provider().install_default();
    let mut plant = Plant::new().await;
    let dir = tempfile::tempdir().unwrap();
    let start = || ServerCore::start(ServerConfig::new(dir.path().join("server"))).unwrap();
    let keys = Arc::new(MemoryAlarmKeys::default());
    let core = start();
    let (listener, client, terminal_id) = terminal(&core, None).await;
    let addr = listener.local_addr();
    let service = core.service_id();
    attach_test_hub(&core, plant.hub());
    core.use_alarm_keys(keys.clone()).unwrap();
    let saved = core
        .save_alarm_server(&format!("http://{}", plant.addr()), None, &plant.key)
        .unwrap();
    let cid = saved.server.unwrap().connection_id;
    core.set_alarm_source(AlarmSource::AlarmServer).unwrap();
    let subscription = client.subscribe().await.unwrap();
    let mut stream = client.alarms().await.unwrap();
    let first = current_snapshot(&mut stream).await;
    assert_eq!(first.connection_id, cid);
    assert_eq!(first.instance_id, core.instance_id());
    plant.plc_at(T_ON);
    let raised = next_alarm(&mut stream, "occurred").await;
    drop(listener);
    core.stop();
    assert!(client.alarm_status().await.is_err());
    drop((subscription, stream));

    // A return missed while the SCADA server is down must survive in the alarm service.
    plant.plc_at(T_OFF);
    plant
        .wait_snapshot("復帰", |s| {
            condition(s, ALARM)["display"] == "returned_unacked"
        })
        .await;
    let core = start();
    assert_eq!(service, core.service_id());
    assert_ne!(first.instance_id, core.instance_id());
    assert!(core
        .terminals()
        .unwrap()
        .iter()
        .any(|t| t.id == terminal_id && t.revoked_at_ms.is_none()));
    attach_test_hub(&core, plant.hub());
    core.use_alarm_keys(keys).unwrap();
    core.set_lan_listen(scada_server::LanListen {
        enabled: true,
        address: addr.ip(),
        port: addr.port(),
    })
    .unwrap();
    let listener = LanListener::bind(&core).await.unwrap();
    let subscription = client.subscribe().await.unwrap();
    let mut stream = client.alarms().await.unwrap();
    let fresh = current_snapshot(&mut stream).await;
    assert_eq!(fresh.instance_id, core.instance_id());
    assert_eq!(fresh.connection_id, cid);
    let row = &fresh
        .conditions
        .iter()
        .find(|r| r.condition.id == ALARM)
        .unwrap()
        .condition;
    assert_eq!(row.occurrence, raised.occurrence);
    assert!(!row.active && !row.acked);

    let other = test_hub(builtin_drivers()).await;
    assert_ne!(other.hub_id, plant.hub().hub_id);
    attach_test_hub(&core, &other);
    expect_mismatch(&mut stream).await;
    let mut late = client.alarms().await.unwrap();
    expect_mismatch(&mut late).await;
    plant.plc_at(T_ON);
    plant
        .wait_snapshot("再発報", |s| {
            condition(s, ALARM)["display"] == "active_unacked"
        })
        .await;
    // Both subscriptions must withhold alarm data even when the upstream changes.
    assert!(tokio::time::timeout(Duration::from_millis(750), async {
        loop {
            let event = tokio::select! {
                e = stream.next_event() => e,
                e = late.next_event() => e,
            };
            assert!(matches!(event.unwrap().unwrap(), MirrorEvent::State(_)));
        }
    })
    .await
    .is_err());
    let blocked = client.alarm_status().await.unwrap().mirror;
    assert_eq!(blocked.state, scada_server::MirrorState::AlarmHubMismatch);
    assert!(!blocked.current && !blocked.has_mirror);
    attach_test_hub(&core, plant.hub());
    for snapshot in [
        current_snapshot(&mut stream).await,
        current_snapshot(&mut late).await,
    ] {
        assert_eq!(snapshot.connection_id, cid);
        assert!(snapshot.mirror_generation > fresh.mirror_generation);
        assert_eq!(snapshot.hub_id.as_ref(), Some(&plant.hub().hub_id));
        let live = &snapshot
            .conditions
            .iter()
            .find(|r| r.condition.id == ALARM)
            .unwrap()
            .condition;
        assert!(live.active && !live.acked);
        assert_eq!(live.occurrence, raised.occurrence);
        assert!(live.recurrence > row.recurrence);
    }
    plant.plc_at(T_OFF);
    next_alarm(&mut stream, "returned").await;
    let page = client
        .alarm_history(&AlarmHistoryQuery::default())
        .await
        .unwrap();
    let kinds: Vec<_> = page
        .events
        .iter()
        .filter(|e| e.occurrence == raised.occurrence)
        .map(|e| e.kind.as_str())
        .collect();
    assert_eq!(kinds, ["returned", "reoccurred", "returned", "occurred"]);
    drop((stream, late, subscription, listener));
    core.stop();
    other.shutdown().await;
    plant.shutdown().await;
}
