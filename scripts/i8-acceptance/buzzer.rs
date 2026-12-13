// Staged under target/i8-acceptance/src. Use the same reducer as Runtime.
// No audio device is opened. The UI's choice of ACK items is tested in Playwright.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn i8_buzzer_acceptance() {
    exercise(Scenario::Buzzer).await;
}

use runtime_mirror::tests::Terminal as BuzzerTerminal;

impl BuzzerTerminal {
    async fn until(
        &mut self,
        stream: &mut impl AlarmEvents,
        expected: &[(bool, bool); 4],
    ) -> runtime_mirror::ViewMirror {
        tokio::time::timeout(WAIT, async {
            loop {
                let outcome = self.on(stream
                    .next_event()
                    .await
                    .unwrap()
                    .expect("alarm feed ended"));
                assert!(!outcome.resubscribe);
                if let Some(view) = self.feed.view() {
                    if [ALARM, MANUAL, AUTO, NO_ACK]
                        .iter()
                        .zip(expected)
                        .all(|(id, state)| {
                            view.conditions.iter().any(|r| {
                                r.condition.id == *id
                                    && (r.condition.active, r.condition.acked) == *state
                            })
                        })
                    {
                        return view;
                    }
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("did not receive {expected:?}"))
    }
}

const AUTO: &str = "alarm-auto";
const NO_ACK: &str = "alarm-none";
const MANUAL: &str = "alarm-manual";

async fn mixed_buzzer(
    plant: &mut Plant,
    core: &ServerCore,
    a: &HttpClient,
    b: &HttpClient,
    cid: scada_server::AlarmConnectionId,
) {
    use scada_host::alarm_buzzer::BuzzerStatus::{Quiet, Ringing, Silenced};
    use scada_server::{
        AlarmApplyPrecondition, AlarmDefinitionsPut, AlarmDefinitionsState, AlarmSource,
    };
    core.set_alarm_source(AlarmSource::AlarmServer).unwrap();
    let editor = core.client();
    let mut initial = editor.alarms().await.unwrap();
    current_snapshot(&mut initial).await;
    let grant = editor
        .alarm_login(&AlarmLoginRequest {
            connection_id: cid,
            username: "eng".into(),
            password: AlarmPassword::new("eng-password-1"),
        })
        .await
        .unwrap();
    let read = editor.alarm_definitions().await.unwrap();
    let AlarmDefinitionsState::Applied(version) = read.state else {
        panic!("missing fixture definitions")
    };
    let mut linked = version.definitions[0].clone();
    let mut manual = linked.clone();
    linked["ackOnSilence"] = json!(true);
    manual["id"] = json!(MANUAL);
    manual["name"] = json!("手動確認");
    let mut auto = manual.clone();
    auto["id"] = json!(AUTO);
    auto["name"] = json!("自動復旧");
    auto["ackMode"] = json!("autoOnReturn");
    let mut none = manual.clone();
    none["id"] = json!(NO_ACK);
    none["name"] = json!("ACK不要");
    none["ackMode"] = json!("none");
    let sent = scada_server::alarm_sending_list(&json!([linked, manual, auto, none])).unwrap();
    editor
        .alarm_definitions_put(
            &AlarmDefinitionsPut {
                connection_id: cid,
                hub_id: read.hub_id,
                project_id: version.project_id,
                revision: version.revision + 1,
                hash: sent.hash,
                definitions: sent.definitions,
                precondition: AlarmApplyPrecondition::IfMatch { etag: version.etag },
            },
            &grant.token,
        )
        .await
        .unwrap();
    let _sa = a.subscribe().await.unwrap();
    let _sb = b.subscribe().await.unwrap();
    let mut left = a.alarms().await.unwrap();
    let mut right = b.alarms().await.unwrap();
    let mut local = BuzzerTerminal::default();
    let mut peer = BuzzerTerminal::default();
    let normal = [(false, true); 4];
    local.until(&mut left, &normal).await;
    peer.until(&mut right, &normal).await;
    plant.plc_at(T_ON);
    let raised = [(true, false), (true, false), (true, false), (true, true)];
    let view = local.until(&mut left, &raised).await;
    peer.until(&mut right, &raised).await;
    assert_eq!(
        (local.buzzer.status(), peer.buzzer.status()),
        (Ringing, Ringing)
    );
    use scada_host::alarm_buzzer::BuzzerCommand::{Loop, Stop};
    assert_eq!(local.sounds(), vec![Loop]);
    assert_eq!(peer.sounds(), vec![Loop]);
    assert_eq!(local.buzzer.silence(), vec![Stop]);
    assert_eq!(
        (local.buzzer.status(), peer.buzzer.status()),
        (Silenced, Ringing)
    );
    let item = |id: &str| {
        let c = &view
            .conditions
            .iter()
            .find(|r| r.condition.id == id)
            .unwrap()
            .condition;
        AlarmAckItem {
            id: id.into(),
            occurrence: c.occurrence.clone().unwrap(),
            recurrence: c.recurrence,
        }
    };
    let linked = item(ALARM);
    let manual = item(MANUAL);
    let ack = |item| AlarmAckRequest {
        connection_id: cid,
        items: vec![item],
    };
    let result = a.desktop_ack(&ack(linked.clone()), None).await.unwrap();
    assert_eq!(result.results[0].result, AlarmAckOutcome::Accepted);
    let partial = [(true, true), (true, false), (true, false), (true, true)];
    local.until(&mut left, &partial).await;
    peer.until(&mut right, &partial).await;
    assert_eq!(
        (local.buzzer.status(), peer.buzzer.status()),
        (Silenced, Ringing)
    );
    plant.plc_at(T_OFF);
    let returned = [(false, true), (false, false), (false, true), (false, true)];
    local.until(&mut left, &returned).await;
    peer.until(&mut right, &returned).await;
    assert_eq!(
        (local.buzzer.status(), peer.buzzer.status()),
        (Quiet, Quiet)
    );
    let result = b.desktop_ack(&ack(manual.clone()), None).await.unwrap();
    assert_eq!(result.results[0].result, AlarmAckOutcome::Accepted);
    local.until(&mut left, &normal).await;
    peer.until(&mut right, &normal).await;
    // Include intermediate playback commands even if both end up quiet.
    assert_eq!(local.sounds(), vec![]);
    assert_eq!(peer.sounds(), vec![Stop]);
    for client in [a, b] {
        let history = client
            .alarm_history(&AlarmHistoryQuery::default())
            .await
            .unwrap();
        for (item, terminal, kinds) in [
            (&linked, "試験端末", ["returned", "acked", "occurred"]),
            (&manual, "試験端末B", ["acked", "returned", "occurred"]),
        ] {
            let rows: Vec<_> = history
                .events
                .iter()
                .filter(|e| e.occurrence.as_ref() == Some(&item.occurrence))
                .collect();
            assert_eq!(
                rows.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(),
                kinds
            );
            let confirmed = rows.iter().find(|e| e.kind == "acked").unwrap();
            assert_eq!(confirmed.actor_terminal.as_deref(), Some(terminal));
            assert!(confirmed.actor_scada_id.is_none());
        }
    }
}
