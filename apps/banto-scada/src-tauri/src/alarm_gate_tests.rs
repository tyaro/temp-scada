use std::sync::Mutex as StdMutex;

use scada_server::{AlarmAppliedVersion, AlarmConnectionId};
use serde_json::json;

use super::*;

fn id() -> AlarmConnectionId {
    serde_json::from_value(json!("00000000-0000-0000-0000-000000000001")).unwrap()
}

fn other_id() -> AlarmConnectionId {
    serde_json::from_value(json!("00000000-0000-0000-0000-000000000002")).unwrap()
}

/// The Hub the Engine reads (the one the `GET`s below answer for).
const HUB: Option<&str> = Some("hub-1");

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
        connection: Some(id()),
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
        assert_eq!(
            judge(&read, HUB),
            (gate, reason.map(str::to_owned)),
            "{read:?}"
        );
    }
}

#[test]
fn not_applied_releases_only_for_the_hub_the_engine_reads() {
    use ProvisionalGate::*;
    // Hub ids compare as the server does (case, spaces).
    assert_eq!(judge(&not_applied(), Some(" HUB-1 ")), (Running, None));
    // Old Hub A not applied says nothing of the Engine's new Hub B (#551).
    assert_eq!(
        judge(&not_applied(), Some("hub-2")),
        (PendingUnverified, Some("hub_mismatch".into()))
    );
    assert_eq!(
        judge(&not_applied(), None),
        (PendingUnverified, Some("engine_hub_unknown".into()))
    );
    // Applied for another Hub still holds it.
    // An applied version of another or an unknown Hub confirms no handover
    // (its unacked stay counted): held unverified (#551).
    assert_eq!(
        judge(&applied("p"), Some("hub-2")),
        (PendingUnverified, Some("hub_mismatch".into()))
    );
    assert_eq!(
        judge(&applied("p"), None),
        (PendingUnverified, Some("engine_hub_unknown".into()))
    );
    assert_eq!(judge(&applied("p"), Some("HUB-1")).0, AlarmServerJudging);
}

#[test]
fn without_a_configured_alarm_server_the_engine_runs_as_before() {
    for setting in [
        Setting::NoServer,
        Setting::Stored {
            source: AlarmSource::Provisional,
            connection: None,
        },
    ] {
        let mut gate = Gate::default();
        // Not held at launch: nothing to release either.
        assert_eq!(gate.check(&setting, None, None, HUB), GateAction::Keep);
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
        gate.check(&setting, None, None, HUB),
        GateAction::Hold("pendingUnverified")
    );
    assert_eq!(gate.status().reason.as_deref(), Some("unchecked"));
    let unreachable = failed(ErrorCode::AlarmUnreachable);
    assert_eq!(
        gate.check(&setting, Some(&unreachable), None, HUB),
        GateAction::Keep
    );
    let none = not_applied();
    assert_eq!(
        gate.check(&setting, Some(&none), None, HUB),
        GateAction::Release
    );
    // Re-checks never start a second Engine.
    for _ in 0..3 {
        assert_eq!(
            gate.check(&setting, Some(&none), None, HUB),
            GateAction::Keep
        );
    }
    assert_eq!(gate.status().gate, ProvisionalGate::Running);
    // Applied elsewhere while it runs: stopped.
    let other = applied("p");
    assert_eq!(
        gate.check(&setting, Some(&other), None, HUB),
        GateAction::Hold("alarmServerJudging")
    );
    assert_eq!(
        gate.check(&setting, Some(&other), None, HUB),
        GateAction::Keep
    );
    // Unconfirmed after that: still held, under the other status.
    assert_eq!(
        gate.check(&setting, Some(&unreachable), None, HUB),
        GateAction::Hold("pendingUnverified")
    );
    assert_eq!(
        gate.check(&setting, Some(&none), None, HUB),
        GateAction::Release
    );
}

#[test]
fn an_unreadable_setting_holds_the_engine() {
    let mut gate = Gate::default();
    assert_eq!(
        gate.check(
            &Setting::Unreadable("storage_failed".into()),
            None,
            None,
            HUB
        ),
        GateAction::Hold("pendingUnverified")
    );
    assert_eq!(gate.status().reason.as_deref(), Some("storage_failed"));
}

#[test]
fn the_alarm_server_source_stays_pending_until_the_monitored_project_is_read_applied() {
    let setting = stored(AlarmSource::AlarmServer);
    let mut gate = Gate::default();
    assert_eq!(
        gate.check(&setting, None, Some("p"), HUB),
        GateAction::Hold(SWITCH_PENDING)
    );
    assert!(gate.status().switch_pending);
    let other = applied("q");
    assert_eq!(
        gate.check(&setting, Some(&other), Some("p"), HUB),
        GateAction::Keep
    );
    assert!(gate.status().switch_pending);
    let none = not_applied();
    assert_eq!(
        gate.check(&setting, Some(&none), Some("p"), HUB),
        GateAction::Keep
    );
    assert!(gate.status().switch_pending);
    let mine = applied("p");
    assert_eq!(
        gate.check(&setting, Some(&mine), Some("p"), HUB),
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
        gate.check(&setting, Some(&none), Some("p"), HUB),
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

/// The server's own error of a refused switch or revert.
fn inner(error: &Guarded<ServerError>) -> &ServerError {
    match error {
        Guarded::Inner(error) => error,
        other => panic!("not the server's error: {other:?}"),
    }
}

/// The app's states, recorded.
struct Fake {
    source: StdMutex<AlarmSource>,
    read: StdMutex<Result<AlarmDefinitions, ServerError>>,
    unacked: Result<Option<usize>, String>,
    calls: StdMutex<Vec<String>>,
    engine_hub: Option<String>,
    /// The connection the setting names (changed by `read` when set).
    connection: StdMutex<Option<AlarmConnectionId>>,
    /// Changes the setting's connection while the `GET` is out.
    reconnect_during_read: Option<AlarmConnectionId>,
    /// The login refuses the Admin's store of the source.
    refuse_change: Option<&'static str>,
}

impl Fake {
    fn new(source: AlarmSource, read: Result<AlarmDefinitions, ServerError>) -> Self {
        Self {
            source: StdMutex::new(source),
            read: StdMutex::new(read),
            unacked: Ok(Some(0)),
            calls: StdMutex::new(Vec::new()),
            engine_hub: HUB.map(str::to_owned),
            connection: StdMutex::new(Some(id())),
            reconnect_during_read: None,
            refuse_change: None,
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
        Setting::Stored {
            source: self.source(),
            connection: *self.connection.lock().unwrap(),
        }
    }

    async fn read(&self) -> Result<AlarmDefinitions, ServerError> {
        self.calls.lock().unwrap().push("read".into());
        if let Some(next) = self.reconnect_during_read {
            *self.connection.lock().unwrap() = Some(next);
        }
        self.read.lock().unwrap().clone()
    }

    async fn engine_hub(&self) -> Option<String> {
        self.engine_hub.clone()
    }

    fn hub_epoch(&self) -> u64 {
        0
    }

    async fn change_source(
        &self,
        source: AlarmSource,
    ) -> Result<AlarmSettingView, Guarded<ServerError>> {
        if let Some(reason) = self.refuse_change {
            return Err(Guarded::Auth(reason.to_owned()));
        }
        self.set_source(source).await.map_err(Guarded::Inner)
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
    assert_eq!(inner(&error).code, ErrorCode::ProvisionalUnackedRemain);
    assert_eq!(inner(&error).unacked_count, Some(2));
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
    assert_eq!(inner(&error).code, ErrorCode::ProvisionalUnackedRemain);
    assert_eq!(inner(&error).unacked_count, None);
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
async fn an_applied_version_of_another_hub_holds_the_engine_unverified() {
    // The Engine moved to Hub B while the server relays Hub A, applied:
    // no handover of B is confirmed, so it is held unverified and its
    // unacked stay counted by the switch (#551).
    let mut fake = Fake::new(AlarmSource::Provisional, applied("p"));
    fake.engine_hub = Some("hub-2".into());
    let mut gate = Gate::default();
    check(&mut gate, &fake).await;
    assert_eq!(gate.status().gate, ProvisionalGate::PendingUnverified);
    assert!(fake
        .calls()
        .iter()
        .any(|call| call == "hold pendingUnverified"));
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
            inner(&error).code,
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

/// A login refused at the store leaves the Engine and the source as they
/// were: nothing is held, counted or put back.
#[tokio::test]
async fn a_source_change_refused_by_the_login_touches_nothing() {
    let mut fake = Fake::new(AlarmSource::Provisional, not_applied());
    fake.refuse_change = Some("auth_changed");
    let mut gate = Gate::default();
    let before = gate.status();
    let refused = switch(&mut gate, &fake, AlarmSource::AlarmServer).await;
    assert!(matches!(refused, Err(Guarded::Auth(reason)) if reason == "auth_changed"));
    assert!(fake.calls().is_empty());
    let refused = revert(&mut gate, &fake).await;
    assert!(matches!(refused, Err(Guarded::Auth(_))));
    assert_eq!(fake.calls(), ["read"]);
    assert_eq!(fake.source(), AlarmSource::Provisional);
    assert_eq!(gate.status(), before);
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

#[tokio::test]
async fn an_engine_on_another_hub_than_the_get_asked_about_stays_held() {
    // Old Hub A (`hub-1`) is not applied; the Engine reads Hub B.
    let mut fake = Fake::new(AlarmSource::Provisional, not_applied());
    fake.engine_hub = Some("hub-2".into());
    let mut gate = Gate::default();
    check(&mut gate, &fake).await;
    assert_eq!(
        gate.status(),
        GateStatus {
            gate: ProvisionalGate::PendingUnverified,
            switch_pending: false,
            reason: Some("hub_mismatch".into()),
        }
    );
    assert_eq!(fake.calls(), ["read", "hold pendingUnverified"]);
    // Not determinable: held too.
    fake.engine_hub = None;
    check(&mut gate, &fake).await;
    assert_eq!(gate.status().reason.as_deref(), Some("engine_hub_unknown"));
    assert_eq!(fake.calls(), ["read"]);
    // The same Hub: released.
    fake.engine_hub = Some("hub-1".into());
    check(&mut gate, &fake).await;
    assert_eq!(gate.status().gate, ProvisionalGate::Running);
    assert_eq!(fake.calls(), ["read", "release"]);
}

#[tokio::test]
async fn an_answer_from_a_connection_changed_meanwhile_does_not_release() {
    let mut fake = Fake::new(AlarmSource::Provisional, not_applied());
    fake.reconnect_during_read = Some(other_id());
    let mut gate = Gate::default();
    check(&mut gate, &fake).await;
    // Not read: held until the check the change asked for.
    assert_eq!(gate.status().gate, ProvisionalGate::PendingUnverified);
    assert_eq!(gate.status().reason.as_deref(), Some("unchecked"));
    assert_eq!(fake.calls(), ["read", "hold pendingUnverified"]);
}

#[tokio::test]
async fn a_hub_change_makes_the_next_check_tell_the_engine_again() {
    let fake = Fake::new(AlarmSource::Provisional, not_applied());
    let mut gate = running(&fake).await;
    // `hub_changed` held it: the next check releases it again.
    gate.saw_hub(1);
    check(&mut gate, &fake).await;
    assert_eq!(fake.calls(), ["read", "release"]);
}

#[tokio::test]
async fn a_provisional_apply_is_decided_by_a_fresh_get() {
    // Running on `not_applied`; meanwhile the alarm server got the
    // definitions. A provisional apply holds the Engine and bumps the
    // epoch (`before_provisional_apply`): the fresh check keeps it held.
    let fake = Fake::new(AlarmSource::Provisional, not_applied());
    let mut gate = running(&fake).await;
    *fake.read.lock().unwrap() = applied("p");
    gate.saw_hub(1);
    check(&mut gate, &fake).await;
    assert_eq!(gate.status().gate, ProvisionalGate::AlarmServerJudging);
    assert_eq!(
        fake.calls().last().map(String::as_str),
        Some("hold alarmServerJudging")
    );
    // Still not applied: the fresh check releases the apply's hold.
    let fake = Fake::new(AlarmSource::Provisional, not_applied());
    let mut gate = running(&fake).await;
    gate.saw_hub(1);
    check(&mut gate, &fake).await;
    assert_eq!(fake.calls().last().map(String::as_str), Some("release"));
}

#[tokio::test]
async fn an_engine_held_unconfirmed_after_judging_is_counted_and_the_switch_refused() {
    // It judged, then was held because the alarm server was unreachable:
    // the host still counts its unacked (#551 P2).
    let mut fake = Fake::new(AlarmSource::Provisional, not_applied());
    let mut gate = running(&fake).await;
    *fake.read.lock().unwrap() = failed(ErrorCode::AlarmUnreachable);
    check(&mut gate, &fake).await;
    assert_eq!(fake.calls(), ["read", "hold pendingUnverified"]);
    fake.unacked = Ok(Some(1));
    let error = switch(&mut gate, &fake, AlarmSource::AlarmServer)
        .await
        .unwrap_err();
    assert_eq!(inner(&error).code, ErrorCode::ProvisionalUnackedRemain);
    assert_eq!(inner(&error).unacked_count, Some(1));
    assert_eq!(fake.source(), AlarmSource::Provisional);
    assert_eq!(
        fake.calls(),
        [
            "source AlarmServer",
            "hold and count switchPending",
            "source Provisional",
            "read",
            "hold pendingUnverified",
        ]
    );
    assert_eq!(gate.status().gate, ProvisionalGate::PendingUnverified);
}

#[test]
fn a_stale_check_neither_releases_nor_confirms_a_handover() {
    // Hub A's answer applied after the switch to Hub B (#551 owner P1).
    assert_eq!(unless_stale(GateAction::Release, true), None);
    assert_eq!(
        unless_stale(GateAction::Hold("alarmServerJudging"), true),
        Some(GateAction::Hold("pendingUnverified"))
    );
    assert_eq!(
        unless_stale(GateAction::Hold("pendingUnverified"), true),
        Some(GateAction::Hold("pendingUnverified"))
    );
    assert_eq!(unless_stale(GateAction::Keep, true), Some(GateAction::Keep));
    assert_eq!(
        unless_stale(GateAction::Release, false),
        Some(GateAction::Release)
    );
    assert_eq!(
        unless_stale(GateAction::Hold("alarmServerJudging"), false),
        Some(GateAction::Hold("alarmServerJudging"))
    );
}

/// A published status reaches the embedded server, which delivers it to
/// the terminals in the mirror's state (#480 P6b-5c); the windows' event is
/// unchanged.
#[test]
fn a_published_status_reaches_the_embedded_server() {
    let dir = crate::mode_tests::TempDir::new();
    let app = tauri::test::mock_builder()
        .manage(ProvisionalGateState::default())
        .manage(ServerHost::launch_with(
            Ok(dir.0.clone()),
            std::sync::Arc::new(scada_server::MemoryKeyStore::default()),
            0,
        ))
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    let pending = GateStatus {
        gate: ProvisionalGate::PendingUnverified,
        switch_pending: true,
        reason: Some("alarm_unreachable".into()),
    };
    publish(app.handle(), pending.clone());
    let delivered = tauri::async_runtime::block_on(async {
        for _ in 0..200 {
            let status = app
                .state::<ServerHost>()
                .alarm_mirror_status_for_tests()
                .await;
            if status.provisional_gate.is_some() {
                return status.provisional_gate;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        None
    });
    assert_eq!(delivered, Some(pending));
    tauri::async_runtime::block_on(app.state::<ServerHost>().stop());
}
