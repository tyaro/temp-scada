// P6b-6 §8.11–12. Two disposable alarm DBs, one simulated PLC and one Hub.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn i8_switching_acceptance() {
    exercise(Scenario::Switching).await;
}

async fn switched_snapshot(
    stream: &mut impl AlarmEvents,
    cid: scada_server::AlarmConnectionId,
) -> Box<scada_server::MirrorSnapshot> {
    tokio::time::timeout(WAIT, async {
        loop {
            let snapshot = current_snapshot(stream).await;
            if snapshot.connection_id == cid {
                return snapshot;
            }
        }
    })
    .await
    .expect("missing new connection snapshot")
}

async fn switch_servers(
    plant: &mut Plant,
    core: &ServerCore,
    client: &HttpClient,
    first_key: &str,
) {
    use scada_server::{
        AlarmApplyPrecondition as Pre, AlarmDefinitionsPut, AlarmDefinitionsState, AlarmSource,
        ErrorCode, MemoryAlarmKeys, MirrorState,
    };
    let keys = Arc::new(MemoryAlarmKeys::default());
    core.use_alarm_keys(keys.clone()).unwrap();
    let save = |addr: SocketAddr, key: &str| {
        assert!(addr.ip().is_loopback());
        let setting = core
            .save_alarm_server(&format!("http://{addr}"), None, key)
            .unwrap();
        let id = setting.server.unwrap().connection_id;
        assert_eq!(keys.ids(), vec![id]);
        id
    };
    let credentials = |connection_id, name: &str| AlarmLoginRequest {
        connection_id,
        username: name.into(),
        password: AlarmPassword::new(&format!("{name}-password-1")),
    };
    let first = save(plant.addr(), first_key);
    core.set_alarm_source(AlarmSource::AlarmServer).unwrap();
    let _subscription = client.subscribe().await.unwrap();
    let mut stream = client.alarms().await.unwrap();
    switched_snapshot(&mut stream, first).await;
    let editor = core.client();
    let eng = editor
        .alarm_login(&credentials(first, "eng"))
        .await
        .unwrap();
    let read = editor.alarm_definitions().await.unwrap();
    let AlarmDefinitionsState::Applied(original) = read.state else {
        panic!("missing definitions on A")
    };
    let mut put = AlarmDefinitionsPut {
        connection_id: first,
        hub_id: read.hub_id,
        project_id: original.project_id,
        revision: original.revision + 1,
        hash: original.hash,
        definitions: original.definitions,
        precondition: Pre::IfMatch {
            etag: original.etag,
        },
    };
    put.definitions[0]["name"] = json!("炉 1 A 改訂");
    put.hash = definitions::definitions_hash(&put.definitions).unwrap();
    let grant = client
        .scada_ack_login(&credentials(first, "op1"))
        .await
        .unwrap();
    plant.plc_at(T_ON);
    next_alarm(&mut stream, "occurred").await;
    plant.plc_at(T_OFF);
    let returned = next_alarm(&mut stream, "returned").await;
    let mut req = AlarmAckRequest {
        connection_id: first,
        items: vec![AlarmAckItem {
            id: ALARM.into(),
            occurrence: returned.occurrence.unwrap(),
            recurrence: returned.recurrence.unwrap().try_into().unwrap(),
        }],
    };
    let dir = tempfile::tempdir().unwrap();
    let other = start_alarm(dir.path(), plant.hub()).await;
    let addr = other.local_addr();
    let admin = login(addr, issuer::OWNER, issuer::PASSWORD).await;
    other
        .issuer
        .create("eng", &["alarm.read", "alarm.define"])
        .await;
    let key = integration_key(addr, &admin, "SCADA B").await;
    let second = save(addr, key["key"].as_str().unwrap());
    assert_ne!(first, second);
    assert_eq!(
        client.alarm_ack(&req, &grant.token).await.unwrap_err().code,
        ErrorCode::AlarmConnectionChanged
    );
    assert_eq!(
        editor
            .alarm_definitions_put(&put, &eng.token)
            .await
            .unwrap_err()
            .code,
        ErrorCode::AlarmConnectionChanged
    );
    let fresh = switched_snapshot(&mut stream, second).await;
    assert!(fresh.conditions.is_empty());
    assert_eq!(
        editor.alarm_definitions().await.unwrap().state,
        AlarmDefinitionsState::NotApplied
    );
    req.connection_id = second;
    assert_eq!(
        client.alarm_ack(&req, &grant.token).await.unwrap_err().code,
        ErrorCode::AlarmSessionExpired
    );
    let new_eng = editor
        .alarm_login(&credentials(second, "eng"))
        .await
        .unwrap();
    put.connection_id = second;
    put.precondition = Pre::NoneApplied;
    put.definitions[0]["name"] = json!("炉 1 B");
    put.hash = definitions::definitions_hash(&put.definitions).unwrap();
    editor
        .alarm_definitions_put(&put, &new_eng.token)
        .await
        .unwrap();
    let read_key_b = read_key(addr, &admin).await;
    tokio::time::timeout(WAIT, async {
        loop {
            let s = get(addr, &read_key_b, alarms::SNAPSHOT_PATH).await;
            if s["engine"]["state"] == "running" && condition(&s, ALARM)["display"] == "normal" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    // Do not raise the bit until the terminal has caught up with B's apply.
    tokio::time::timeout(WAIT, async {
        loop {
            let applied = match stream.next_event().await.unwrap().unwrap() {
                MirrorEvent::Change(c) if c.connection_id == second => c.applied,
                MirrorEvent::Snapshot(s) if s.connection_id == second => s.applied,
                _ => None,
            };
            if applied.is_some_and(|v| v.revision == put.revision) {
                break;
            }
        }
    })
    .await
    .expect("B's definitions did not reach the terminal");
    let second_grant = client
        .scada_ack_login(&credentials(second, "op1"))
        .await
        .unwrap();
    plant.plc_at(T_ON);
    next_alarm(&mut stream, "occurred").await;
    plant.plc_at(T_OFF);
    let pending = next_alarm(&mut stream, "returned").await;
    req.items[0].occurrence = pending.occurrence.unwrap();
    req.items[0].recurrence = pending.recurrence.unwrap().try_into().unwrap();

    let id = key["id"].as_i64().unwrap();
    let (status, _) = call(
        addr,
        "POST",
        &format!("/api/api-keys/{id}/revoke"),
        &admin,
        &[],
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        client
            .alarm_ack(&req, &second_grant.token)
            .await
            .unwrap_err()
            .code,
        ErrorCode::AlarmKeyInvalid
    );
    tokio::time::timeout(WAIT, async {
        loop {
            let mirror = client.alarm_status().await.unwrap().mirror;
            if mirror.state == MirrorState::AlarmKeyInvalid {
                assert!(!mirror.current);
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("no invalid key warning");
    let limited = save(addr, &read_key_b);
    switched_snapshot(&mut stream, limited).await;
    let page = client
        .alarm_history(&AlarmHistoryQuery::default())
        .await
        .unwrap();
    assert_eq!(page.connection_id, limited);
    assert!(page
        .events
        .iter()
        .any(|event| event.event_id == pending.event_id));
    let read_grant = client
        .scada_ack_login(&credentials(limited, "op1"))
        .await
        .unwrap();
    req.connection_id = limited;
    assert_eq!(
        client
            .alarm_ack(&req, &read_grant.token)
            .await
            .unwrap_err()
            .code,
        ErrorCode::AlarmPermissionDenied
    );
    let replacement = integration_key(addr, &admin, "SCADA B replacement").await;
    let renewed = save(addr, replacement["key"].as_str().unwrap());
    let snapshot = switched_snapshot(&mut stream, renewed).await;
    let row = &snapshot
        .conditions
        .iter()
        .find(|c| c.condition.id == ALARM)
        .unwrap()
        .condition;
    assert!(!row.acked && !row.active);
    assert_eq!(row.occurrence.as_ref(), Some(&req.items[0].occurrence));
    assert_eq!(
        history_kinds(addr, &read_key_b).await,
        ["occurred", "returned"]
    );
    req.connection_id = renewed;
    assert_eq!(
        client
            .alarm_ack(&req, &read_grant.token)
            .await
            .unwrap_err()
            .code,
        ErrorCode::AlarmSessionExpired
    );
    req.items[0].occurrence = row.occurrence.clone().unwrap();
    req.items[0].recurrence = row.recurrence;
    let renewed_grant = client
        .scada_ack_login(&credentials(renewed, "op1"))
        .await
        .unwrap();
    use banto_admin_services::permissions::PermissionKey;
    let operate = PermissionKey::parse("scada.equipment.operate").unwrap();
    let ack_permission = PermissionKey::parse("scada.alarm.ack").unwrap();
    set_operator_permissions(plant, std::slice::from_ref(&operate)).await;
    // Save the permission change at the issuer, then run the next ACK after
    // the signed-in grant is due for the shared identity refresh. An ACK
    // attempted while the previous permissions are still cached could succeed.
    tokio::time::sleep(Duration::from_secs(61)).await;
    assert_eq!(
        client
            .alarm_ack(&req, &renewed_grant.token)
            .await
            .unwrap_err()
            .code,
        ErrorCode::AlarmPermissionDenied
    );
    assert_eq!(
        history_kinds(addr, &read_key_b).await,
        ["occurred", "returned"]
    );
    assert_eq!(
        client
            .scada_ack_login(&credentials(renewed, "op1"))
            .await
            .unwrap_err()
            .code,
        ErrorCode::AlarmPermissionDenied
    );
    set_operator_permissions(plant, &[ack_permission, operate]).await;
    let renewed_grant = client
        .scada_ack_login(&credentials(renewed, "op1"))
        .await
        .unwrap();
    assert_eq!(
        client
            .alarm_ack(&req, &renewed_grant.token)
            .await
            .unwrap()
            .results[0]
            .result,
        AlarmAckOutcome::Accepted
    );
    let ack = next_alarm(&mut stream, "acked").await;
    assert_eq!(ack.actor.as_deref(), Some("op1"));
    assert_eq!(ack.occurrence, row.occurrence);
    let uid = plant
        .server
        .as_ref()
        .unwrap()
        .issuer
        .account("op1")
        .await
        .account_uid
        .unwrap();
    assert_eq!(ack.actor_scada_id.as_deref(), Some(uid.as_str()));
    assert_eq!(ack.actor_terminal.as_deref(), Some("試験端末"));
    let history = client
        .alarm_history(&AlarmHistoryQuery::default())
        .await
        .unwrap();
    assert_eq!(history.connection_id, renewed);
    assert_eq!(history.history_id, page.history_id);
    assert_eq!(
        history
            .events
            .iter()
            .filter(|e| e.event_id == ack.event_id)
            .count(),
        1
    );
    assert_eq!(
        history_kinds(addr, &read_key_b).await,
        ["occurred", "returned", "acked"]
    );
    assert!(!history_kinds(plant.addr(), &plant.key)
        .await
        .contains(&"acked".to_owned()));
    let path = format!("/api/v1/definitions/{}", plant.hub().hub_id);
    let a = get(plant.addr(), &plant.key, &path).await;
    let b = get(addr, &read_key_b, &path).await;
    assert_eq!(a["revision"], 1);
    assert_eq!(a["definitions"][0]["name"], "炉 1 異常");
    assert_eq!(b["revision"], put.revision);
    assert_eq!(b["definitions"][0]["name"], "炉 1 B");
    drop(stream);
    other.shutdown().await.unwrap();
}
