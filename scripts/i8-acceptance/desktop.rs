// The coordinator and the test-only desktop share public pairing metadata
// and stage markers only. Registration and alarm secrets stay in memory.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires the WebView2 desktop coordinator"]
async fn i8_desktop_acceptance() {
    let root = std::path::PathBuf::from(std::env::var_os("I8_DESKTOP").unwrap());
    let cancel = async {
        while !root.join("cancel").exists() {
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    };
    tokio::select! {
        result = tokio::time::timeout(Duration::from_secs(210), exercise(Scenario::Desktop)) => result.expect("WebView2 acceptance timeout"),
        _ = cancel => panic!("WebView2 coordinator cancelled"),
    }
}

async fn desktop_alarm(
    plant: &mut Plant,
    core: &ServerCore,
    client: &HttpClient,
    listener: scada_server::LanListener,
) {
    let root = std::path::PathBuf::from(std::env::var_os("I8_DESKTOP").unwrap());
    let wait = |name: &str| {
        let file = root.join(name);
        async move {
            while !file.exists() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    };
    let addr = listener.local_addr();
    assert!(addr.ip().is_loopback());
    let pin = core.lan_certificate_fingerprint().unwrap().unwrap();
    std::fs::write(root.join("pin"), pin.to_string()).unwrap();
    std::fs::write(root.join("port"), addr.port().to_string()).unwrap();
    let id = wait_for_peer(
        core,
        std::net::Ipv4Addr::LOCALHOST,
        "I8-WebView",
        &root.join("number"),
    )
    .await;
    let _subscription = client.subscribe().await.unwrap();
    let mut stream = client.alarms().await.unwrap();
    let first = current_snapshot(&mut stream).await;
    let embedded = core.client();
    let mut local = embedded.alarms().await.unwrap();
    assert_eq!(
        current_snapshot(&mut local).await.connection_id,
        first.connection_id
    );
    let admin = client
        .scada_ack_login(&AlarmLoginRequest {
            connection_id: first.connection_id,
            username: issuer::OWNER.into(),
            password: AlarmPassword::new(issuer::PASSWORD),
        })
        .await
        .unwrap();
    wait("raise").await;
    plant.plc_at(T_ON);
    let event = next_alarm(&mut stream, "occurred").await;
    assert_eq!(next_alarm(&mut local, "occurred").await, event);
    wait("return").await;
    plant.plc_at(T_OFF);
    let returned = next_alarm(&mut stream, "returned").await;
    assert_eq!(returned.occurrence, event.occurrence);
    assert_eq!(next_alarm(&mut local, "returned").await, returned);
    wait("signed-in").await;
    // A live administrator grant on the registered client must not allow
    // the unregistered in-process client to confirm the same occurrence.
    let request = AlarmAckRequest {
        connection_id: first.connection_id,
        items: vec![AlarmAckItem {
            id: ALARM.into(),
            occurrence: returned.occurrence.clone().unwrap(),
            recurrence: returned.recurrence.unwrap().try_into().unwrap(),
        }],
    };
    assert_eq!(
        embedded
            .alarm_ack(&request, &admin.token)
            .await
            .unwrap_err()
            .code,
        scada_server::ErrorCode::AlarmPermissionDenied
    );
    assert_eq!(
        condition(&plant.snapshot().await, ALARM)["display"],
        "returned_unacked"
    );
    // Logging out another terminal must not invalidate the desktop user's grant.
    client
        .alarm_logout(
            &scada_server::AlarmLogoutRequest {
                connection_id: first.connection_id,
            },
            &admin.token,
        )
        .await
        .unwrap();
    std::fs::write(root.join("logged-out"), "").unwrap();
    wait("confirm").await;
    let ack = next_alarm(&mut stream, "acked").await;
    assert_eq!(next_alarm(&mut local, "acked").await, ack);
    let history = embedded
        .alarm_history(&AlarmHistoryQuery::default())
        .await
        .unwrap();
    // History adds the upstream source and Hub to the live event.
    let mut stored = ack.clone();
    stored.source = Some("alarmServer".into());
    stored.hub_id = Some(plant.hub().hub_id.clone());
    assert!(history.events.contains(&stored));
    let uid = plant
        .server
        .as_ref()
        .unwrap()
        .issuer
        .account("op1")
        .await
        .account_uid
        .unwrap();
    assert_eq!(ack.occurrence, event.occurrence);
    assert_eq!(ack.actor_scada_id.as_deref(), Some(uid.as_str()));
    assert_eq!(ack.actor_terminal.as_deref(), Some("I8-WebView"));
    assert_eq!(ack.actor_source.as_deref(), Some("scada"));
    std::fs::write(root.join("acked"), "").unwrap();
    wait("cut").await;
    drop((stream, _subscription, listener));
    wait("resume").await;
    plant.plc_at(T_ON);
    plant
        .wait_snapshot("offline alarm", |s| {
            condition(s, ALARM)["display"] == "active_unacked"
        })
        .await;
    let offline = next_alarm(&mut local, "occurred").await;
    assert_ne!(offline.occurrence, event.occurrence);
    println!("PASS embedded subscription, ACK history and new occurrence during shared disconnect");
    core.set_lan_listen(scada_server::LanListen {
        enabled: true,
        address: addr.ip(),
        port: addr.port(),
    })
    .unwrap();
    let _restored = scada_server::LanListener::bind(core).await.unwrap();
    wait("verified").await;
    assert!(core
        .terminals()
        .unwrap()
        .iter()
        .any(|t| t.id == id && t.connections > 0));
    assert_eq!(
        condition(&plant.snapshot().await, ALARM)["display"],
        "active_unacked"
    );
    wait("closed").await;
    plant.plc_at(T_OFF);
    let back = next_alarm(&mut local, "returned").await;
    assert_eq!(back.occurrence, offline.occurrence);
    plant.plc_at(T_ON);
    let again = next_alarm(&mut local, "reoccurred").await;
    assert_eq!(again.occurrence, offline.occurrence);
    assert!(again.recurrence > offline.recurrence);
    plant.plc_at(T_OFF);
    let end = next_alarm(&mut local, "returned").await;
    assert_eq!(end.recurrence, again.recurrence);
    std::fs::write(root.join("cycle"), "").unwrap();
    wait("history").await;
    core.revoke_terminal(id).unwrap();
}
