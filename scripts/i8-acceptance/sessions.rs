// P6b-6 §8.10. Two distinct registered terminals share one TLS listener.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn i8_sessions_acceptance() {
    exercise(Scenario::Sessions).await;
}

async fn separate_sessions(
    plant: &mut Plant,
    core: &ServerCore,
    id: scada_server::TerminalId,
    a: &HttpClient,
    b: &HttpClient,
    cid: scada_server::AlarmConnectionId,
) {
    use scada_server::ErrorCode::AlarmSessionExpired;
    let mut subscription_a = a.subscribe().await.unwrap();
    let _b = b.subscribe().await.unwrap();
    let mut left = a.alarms().await.unwrap();
    let mut right = b.alarms().await.unwrap();
    assert_eq!(current_snapshot(&mut left).await.connection_id, cid);
    assert_eq!(current_snapshot(&mut right).await.connection_id, cid);

    enum Exit {
        LogoutB,
        LogoutA,
        DisconnectA,
    }
    for exit in [Exit::LogoutB, Exit::LogoutA, Exit::DisconnectA] {
        let op = a.desktop_login("op1", "op1-password-1").await.unwrap();
        let admin = b
            .desktop_login(issuer::OWNER, issuer::PASSWORD)
            .await
            .unwrap();
        let op_id = a.desktop_check(&op).await.unwrap().sub;
        let admin_id = b.desktop_check(&admin).await.unwrap().sub;
        assert_ne!(op_id, admin_id);
        let (leaving, stale, staying, live, name, uid, terminal) = if !matches!(exit, Exit::LogoutB)
        {
            (a, &op, b, &admin, issuer::OWNER, admin_id, "試験端末B")
        } else {
            (b, &admin, a, &op, "op1", op_id, "試験端末")
        };
        plant.plc_at(T_ON);
        let raised = next_alarm(&mut left, "occurred").await;
        assert_eq!(next_alarm(&mut right, "occurred").await, raised);
        let request = AlarmAckRequest {
            connection_id: cid,
            items: vec![AlarmAckItem {
                id: ALARM.into(),
                occurrence: raised.occurrence.clone().unwrap(),
                recurrence: raised.recurrence.unwrap().try_into().unwrap(),
            }],
        };
        if matches!(exit, Exit::DisconnectA) {
            // Close both streams without sending logout. Reconnect with the same
            // terminal credential, but never renew the personal session.
            drop((left, subscription_a));
            tokio::time::timeout(WAIT, async {
                while !core
                    .terminals()
                    .unwrap()
                    .iter()
                    .any(|t| t.id == id && t.connections == 0)
                {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("terminal A did not disconnect");
            subscription_a = a.subscribe().await.unwrap();
            left = a.alarms().await.unwrap();
            let snapshot = current_snapshot(&mut left).await;
            assert!(snapshot.conditions.iter().any(|r| r.condition.id == ALARM
                && r.condition.occurrence == raised.occurrence
                && r.condition.active
                && !r.condition.acked));
        } else {
            leaving.desktop_logout(stale).await.unwrap();
        }
        assert_eq!(
            leaving
                .desktop_check(stale)
                .await
                .err()
                .expect("stale identity accepted")
                .code,
            AlarmSessionExpired
        );
        for handle in [stale, live] {
            assert_eq!(
                leaving
                    .desktop_ack(&request, Some(handle))
                    .await
                    .unwrap_err()
                    .code,
                AlarmSessionExpired
            );
        }
        assert_eq!(staying.desktop_check(live).await.unwrap().sub, uid);
        let result = staying.desktop_ack(&request, Some(live)).await.unwrap();
        assert_eq!(result.results[0].result, AlarmAckOutcome::Accepted);
        let ack = next_alarm(&mut left, "acked").await;
        assert_eq!(next_alarm(&mut right, "acked").await, ack);
        assert_eq!(ack.occurrence, raised.occurrence);
        assert_eq!(ack.actor_terminal.as_deref(), Some(terminal));
        assert_eq!(ack.actor.as_deref(), Some(name));
        assert_eq!(ack.actor_scada_id.as_deref(), Some(uid.as_str()));
        staying.desktop_logout(live).await.unwrap();
        plant.plc_at(T_OFF);
        let returned = next_alarm(&mut left, "returned").await;
        assert_eq!(next_alarm(&mut right, "returned").await, returned);
        for client in [a, b] {
            let history = client
                .alarm_history(&AlarmHistoryQuery::default())
                .await
                .unwrap();
            let ids: Vec<_> = history
                .events
                .iter()
                .filter(|e| e.occurrence == raised.occurrence)
                .map(|e| &e.event_id)
                .collect();
            assert_eq!(ids, [&returned.event_id, &ack.event_id, &raised.event_id]);
            let saved = history
                .events
                .iter()
                .find(|e| e.event_id == ack.event_id)
                .unwrap();
            assert_eq!(saved.actor_terminal, ack.actor_terminal);
            assert_eq!(saved.actor, ack.actor);
            assert_eq!(saved.actor_scada_id, ack.actor_scada_id);
        }
    }
}
