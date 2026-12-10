use std::sync::Mutex as StdMutex;

use scada_server::{AlarmAppliedVersion, AlarmConnectionId};
use serde_json::json;

use super::*;

fn id() -> AlarmConnectionId {
    serde_json::from_value(json!("00000000-0000-0000-0000-000000000001")).unwrap()
}

fn definitions(state: AlarmDefinitionsState) -> Result<AlarmDefinitions, ServerError> {
    Ok(AlarmDefinitions {
        connection_id: id(),
        hub_id: "hub-1".into(),
        state,
    })
}

fn applied(project_id: &str) -> Result<AlarmDefinitions, ServerError> {
    definitions(AlarmDefinitionsState::Applied(AlarmAppliedVersion {
        project_id: project_id.into(),
        revision: 1,
        hash: "h".into(),
        etag: "\"h-1\"".into(),
        applied_at_ms: 1,
        applied_by: Some("op".into()),
        apply_generation: 1,
        definitions: Vec::new(),
    }))
}

fn not_applied() -> Result<AlarmDefinitions, ServerError> {
    definitions(AlarmDefinitionsState::NotApplied)
}

fn failed(code: ErrorCode) -> Result<AlarmDefinitions, ServerError> {
    Err(ServerError::new(code, "x"))
}

fn stored(source: AlarmSource) -> Setting {
    Setting::Stored {
        source,
        configured: true,
    }
}

#[test]
fn the_definitions_get_decides_whether_the_provisional_engine_runs() {
    use ProvisionalGate::*;
    let rows = [
        (applied("p"), AlarmServerJudging, None),
        (not_applied(), Running, None),
        (
            definitions(AlarmDefinitionsState::UnknownHub),
            PendingUnverified,
            Some("unknown_hub"),
        ),
        // 401 / 403 of the read key.
        (
            failed(ErrorCode::AlarmKeyInvalid),
            PendingUnverified,
            Some("alarm_key_invalid"),
        ),
        (
            failed(ErrorCode::AlarmUnreachable),
            PendingUnverified,
            Some("alarm_unreachable"),
        ),
        (
            failed(ErrorCode::AlarmCertificateMismatch),
            PendingUnverified,
            Some("alarm_certificate_mismatch"),
        ),
        // No Hub id relayed yet.
        (
            failed(ErrorCode::HubUnidentified),
            PendingUnverified,
            Some("hub_unidentified"),
        ),
        (failed(ErrorCode::AlarmNotConfigured), NotConfigured, None),
    ];
    for (read, gate, reason) in rows {
        assert_eq!(judge(&read), (gate, reason.map(str::to_owned)), "{read:?}");
    }
}

#[test]
fn without_a_configured_alarm_server_the_engine_runs_as_before() {
    for setting in [
        Setting::NoServer,
        Setting::Stored {
            source: AlarmSource::Provisional,
            configured: false,
        },
    ] {
        let mut gate = Gate::default();
        // Not held at launch: nothing to release either.
        assert_eq!(gate.check(&setting, None, None), GateAction::Keep);
        assert_eq!(gate.status().gate, ProvisionalGate::NotConfigured);
        assert!(!setting.reads());
    }
}

#[test]
fn a_configured_alarm_server_holds_the_engine_until_checked_and_releases_it_once() {
    let setting = stored(AlarmSource::Provisional);
    let mut gate = Gate::default();
    // Launch: held before any read.
    assert_eq!(
        gate.check(&setting, None, None),
        GateAction::Hold("pendingUnverified")
    );
    assert_eq!(gate.status().reason.as_deref(), Some("unchecked"));
    let unreachable = failed(ErrorCode::AlarmUnreachable);
    assert_eq!(
        gate.check(&setting, Some(&unreachable), None),
        GateAction::Keep
    );
    let none = not_applied();
    assert_eq!(gate.check(&setting, Some(&none), None), GateAction::Release);
    // Re-checks never start a second Engine.
    for _ in 0..3 {
        assert_eq!(gate.check(&setting, Some(&none), None), GateAction::Keep);
    }
    assert_eq!(gate.status().gate, ProvisionalGate::Running);
    // Applied elsewhere while it runs: stopped.
    let other = applied("p");
    assert_eq!(
        gate.check(&setting, Some(&other), None),
        GateAction::Hold("alarmServerJudging")
    );
    assert_eq!(gate.check(&setting, Some(&other), None), GateAction::Keep);
    // Unconfirmed after that: still held, under the other status.
    assert_eq!(
        gate.check(&setting, Some(&unreachable), None),
        GateAction::Hold("pendingUnverified")
    );
    assert_eq!(gate.check(&setting, Some(&none), None), GateAction::Release);
}

#[test]
fn an_unreadable_setting_holds_the_engine() {
    let mut gate = Gate::default();
    assert_eq!(
        gate.check(&Setting::Unreadable("storage_failed".into()), None, None),
        GateAction::Hold("pendingUnverified")
    );
    assert_eq!(gate.status().reason.as_deref(), Some("storage_failed"));
}

#[test]
fn the_alarm_server_source_stays_pending_until_the_monitored_project_is_read_applied() {
    let setting = stored(AlarmSource::AlarmServer);
    let mut gate = Gate::default();
    assert_eq!(
        gate.check(&setting, None, Some("p")),
        GateAction::Hold(SWITCH_PENDING)
    );
    assert!(gate.status().switch_pending);
    let other = applied("q");
    assert_eq!(
        gate.check(&setting, Some(&other), Some("p")),
        GateAction::Keep
    );
    assert!(gate.status().switch_pending);
    let none = not_applied();
    assert_eq!(
        gate.check(&setting, Some(&none), Some("p")),
        GateAction::Keep
    );
    assert!(gate.status().switch_pending);
    let mine = applied("p");
    assert_eq!(
        gate.check(&setting, Some(&mine), Some("p")),
        GateAction::Hold("alarmServer")
    );
    assert_eq!(
        gate.status(),
        GateStatus {
            gate: ProvisionalGate::AlarmServer,
            switch_pending: false,
            reason: None,
        }
    );
    // Confirmed once, it does not come back by itself.
    assert_eq!(
        gate.check(&setting, Some(&none), Some("p")),
        GateAction::Keep
    );
    assert!(!gate.status().switch_pending);
}

#[test]
fn the_status_keeps_the_wire_shape_the_webview_reads() {
    assert_eq!(
        serde_json::to_value(GateStatus {
            gate: ProvisionalGate::PendingUnverified,
            switch_pending: true,
            reason: Some("alarm_unreachable".into()),
        })
        .unwrap(),
        json!({"gate": "pendingUnverified", "switchPending": true, "reason": "alarm_unreachable"})
    );
    for (gate, name) in [
        (ProvisionalGate::NotConfigured, "notConfigured"),
        (ProvisionalGate::Running, "running"),
        (ProvisionalGate::AlarmServerJudging, "alarmServerJudging"),
        (ProvisionalGate::AlarmServer, "alarmServer"),
    ] {
        assert_eq!(serde_json::to_value(gate).unwrap(), json!(name));
    }
    let mut refusal = ServerError::new(ErrorCode::ProvisionalUnackedRemain, "x");
    refusal.unacked_count = Some(2);
    assert_eq!(
        serde_json::to_value(&refusal).unwrap(),
        json!({"code": "provisional_unacked_remain", "message": "x", "unackedCount": 2})
    );
}

/// The app's states, recorded.
struct Fake {
    source: StdMutex<AlarmSource>,
    read: StdMutex<Result<AlarmDefinitions, ServerError>>,
    unacked: Result<Option<usize>, String>,
    calls: StdMutex<Vec<String>>,
}

impl Fake {
    fn new(source: AlarmSource, read: Result<AlarmDefinitions, ServerError>) -> Self {
        Self {
            source: StdMutex::new(source),
            read: StdMutex::new(read),
            unacked: Ok(Some(0)),
            calls: StdMutex::new(Vec::new()),
        }
    }

    fn calls(&self) -> Vec<String> {
        std::mem::take(&mut self.calls.lock().unwrap())
    }

    fn source(&self) -> AlarmSource {
        *self.source.lock().unwrap()
    }
}

impl Ports for Fake {
    async fn setting(&self) -> Setting {
        stored(self.source())
    }

    async fn read(&self) -> Result<AlarmDefinitions, ServerError> {
        self.calls.lock().unwrap().push("read".into());
        self.read.lock().unwrap().clone()
    }

    async fn set_source(&self, source: AlarmSource) -> Result<AlarmSettingView, ServerError> {
        *self.source.lock().unwrap() = source;
        self.calls
            .lock()
            .unwrap()
            .push(format!("source {source:?}"));
        Ok(AlarmSettingView {
            alarm_source: source,
            server: None,
            key_stored: Some(true),
        })
    }

    async fn hold_and_count(&self, reason: &str) -> Result<Option<usize>, String> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("hold and count {reason}"));
        self.unacked.clone()
    }

    async fn act(&self, action: GateAction) {
        match action {
            GateAction::Release => self.calls.lock().unwrap().push("release".into()),
            GateAction::Hold(reason) => self.calls.lock().unwrap().push(format!("hold {reason}")),
            GateAction::Keep => {}
        }
    }

    fn project(&self) -> Option<String> {
        Some("p".into())
    }
}

async fn running(fake: &Fake) -> Gate {
    let mut gate = Gate::default();
    check(&mut gate, fake).await;
    assert_eq!(gate.status().gate, ProvisionalGate::Running);
    fake.calls();
    gate
}

#[tokio::test]
async fn the_switch_counts_the_unacked_only_after_the_stop_and_goes_through_with_none() {
    let fake = Fake::new(AlarmSource::Provisional, not_applied());
    let mut gate = running(&fake).await;
    let view = switch(&mut gate, &fake, AlarmSource::AlarmServer)
        .await
        .unwrap();
    assert_eq!(view.alarm_source, AlarmSource::AlarmServer);
    // Stored first (①), then held, stopped and counted in one step (②).
    assert_eq!(
        fake.calls(),
        ["source AlarmServer", "hold and count switchPending"]
    );
    assert_eq!(
        gate.status(),
        GateStatus {
            gate: ProvisionalGate::AlarmServer,
            switch_pending: true,
            reason: None,
        }
    );
    // A re-check before the apply keeps it pending without a second hold.
    check(&mut gate, &fake).await;
    assert_eq!(fake.calls(), ["read"]);
    assert!(gate.status().switch_pending);
    // The apply (③) read back: no longer pending.
    *fake.read.lock().unwrap() = applied("p");
    check(&mut gate, &fake).await;
    assert_eq!(fake.calls(), ["read", "hold alarmServer"]);
    assert!(!gate.status().switch_pending);
}

#[tokio::test]
async fn unacked_left_after_the_stop_put_the_provisional_source_back_and_refuse() {
    let mut fake = Fake::new(AlarmSource::Provisional, not_applied());
    fake.unacked = Ok(Some(2));
    let mut gate = running(&fake).await;
    let error = switch(&mut gate, &fake, AlarmSource::AlarmServer)
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::ProvisionalUnackedRemain);
    assert_eq!(error.unacked_count, Some(2));
    assert_eq!(fake.source(), AlarmSource::Provisional);
    // Back to provisional, the check restarts the Engine (not applied).
    assert_eq!(
        fake.calls(),
        [
            "source AlarmServer",
            "hold and count switchPending",
            "source Provisional",
            "read",
            "release",
        ]
    );
    assert_eq!(gate.status().gate, ProvisionalGate::Running);
    assert!(!gate.status().switch_pending);

    // Uncountable is refused too (without a count).
    fake.unacked = Err("storageFailure".into());
    let error = switch(&mut gate, &fake, AlarmSource::AlarmServer)
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::ProvisionalUnackedRemain);
    assert_eq!(error.unacked_count, None);
    assert_eq!(fake.source(), AlarmSource::Provisional);
}

#[tokio::test]
async fn a_held_engine_is_not_counted_and_the_switch_goes_through() {
    // The alarm server judged, so the Engine was held: its old unacked
    // cannot be acknowledged and does not block the switch (#551).
    let mut fake = Fake::new(AlarmSource::Provisional, applied("p"));
    fake.unacked = Ok(None);
    let mut gate = Gate::default();
    check(&mut gate, &fake).await;
    assert_eq!(gate.status().gate, ProvisionalGate::AlarmServerJudging);
    fake.calls();
    switch(&mut gate, &fake, AlarmSource::AlarmServer)
        .await
        .unwrap();
    assert_eq!(fake.source(), AlarmSource::AlarmServer);
    assert_eq!(
        fake.calls(),
        ["source AlarmServer", "hold and count switchPending"]
    );
}

#[tokio::test]
async fn the_revert_needs_a_confirmed_not_applied() {
    for read in [
        applied("p"),
        definitions(AlarmDefinitionsState::UnknownHub),
        failed(ErrorCode::AlarmUnreachable),
        failed(ErrorCode::AlarmKeyInvalid),
    ] {
        let fake = Fake::new(AlarmSource::AlarmServer, read.clone());
        let mut gate = Gate::default();
        gate.switched();
        let error = revert(&mut gate, &fake).await.unwrap_err();
        assert_eq!(
            error.code,
            ErrorCode::ProvisionalRevertUnconfirmed,
            "{read:?}"
        );
        assert_eq!(fake.source(), AlarmSource::AlarmServer, "{read:?}");
        assert!(
            fake.calls().iter().all(|call| !call.starts_with("source")),
            "{read:?}"
        );
        assert_eq!(gate.status().gate, ProvisionalGate::AlarmServer);
    }
    let fake = Fake::new(AlarmSource::AlarmServer, not_applied());
    let mut gate = Gate::default();
    gate.switched();
    let view = revert(&mut gate, &fake).await.unwrap();
    assert_eq!(view.alarm_source, AlarmSource::Provisional);
    assert_eq!(
        fake.calls(),
        ["read", "source Provisional", "read", "release"]
    );
    assert_eq!(gate.status().gate, ProvisionalGate::Running);
    assert!(!gate.status().switch_pending);
}

#[tokio::test]
async fn other_source_changes_are_stored_and_checked_without_counting() {
    let fake = Fake::new(AlarmSource::AlarmServer, applied("p"));
    let mut gate = Gate::default();
    gate.switched();
    // Back to provisional by the plain setter: the check still holds it
    // while the alarm server judges.
    switch(&mut gate, &fake, AlarmSource::Provisional)
        .await
        .unwrap();
    assert_eq!(
        fake.calls(),
        ["source Provisional", "read", "hold alarmServerJudging"]
    );
    // The same source again: no count.
    switch(&mut gate, &fake, AlarmSource::Provisional)
        .await
        .unwrap();
    assert_eq!(fake.calls(), ["source Provisional", "read"]);
}
