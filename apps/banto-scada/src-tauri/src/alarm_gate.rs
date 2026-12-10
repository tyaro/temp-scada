//! The provisional Engine's gate against the alarm server (#480 P6b-5a,
//! design `docs/design/runtime/alarm-server-connection.md` §7, §9 Q9).
//!
//! The provisional Engine (`alarm.rs`, `scada_host::alarm_service`) reads
//! the Hub with this terminal's own saved Hub record; only this computer's
//! terminal (the one that runs the server) has it. Beside it, the alarm
//! server may judge the same Hub. The gate keeps one judge:
//!
//! - source `provisional` with an alarm server configured: the definitions
//!   `GET` for the relayed Hub decides. 200 → held (`alarmServerJudging`),
//!   404 `not_applied` → runs, anything unconfirmed (`unknown_hub`, the
//!   read key refused, unreachable, no Hub id) → held (`pendingUnverified`).
//!   No alarm server configured or no embedded server → runs as before.
//! - source `alarmServer`: held. Switched until a `GET` reads the monitored
//!   Project applied, `switchPending` stays set (§7 ① to ③).
//!
//! Checked at start-up (held until then when anything could judge beside
//! it), when the server's mirror reaches the alarm server, when its applied
//! version changes, after an apply and on the screen's re-check. The
//! switch to `alarmServer` counts the Engine's unacked after it stopped
//! (§7 ②); the way back is allowed only on a confirmed `not_applied` (③).
use std::sync::Mutex as StdMutex;

use scada_server::{
    AlarmDefinitions, AlarmDefinitionsState, AlarmSettingView, AlarmSource, ErrorCode, ServerError,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use tokio::sync::{Mutex, Notify};

use crate::alarm::{self, AlarmState};
use crate::app_mode::{AppMode, Guarded};
use crate::server::ServerHost;
use crate::NativeHost;

/// Sent to every window with the [`GateStatus`] when it changes.
pub const GATE_EVENT: &str = "server_alarm_gate";

/// Whether the provisional Engine may run, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ProvisionalGate {
    /// No alarm server can judge beside it (none configured, or this
    /// terminal runs no server): it runs as before.
    NotConfigured,
    /// The alarm server has nothing applied for the Hub: it runs.
    Running,
    /// The alarm server has a version applied for the Hub: held.
    AlarmServerJudging,
    /// Not confirmed (`reason`): held, so two judges never run (Q9).
    PendingUnverified,
    /// The source is the alarm server: held.
    AlarmServer,
}

impl ProvisionalGate {
    fn runs(self) -> bool {
        matches!(self, Self::NotConfigured | Self::Running)
    }
}

/// What the webview reads (`server_alarm_snapshot.gate`, [`GATE_EVENT`],
/// [`server_alarm_gate_recheck`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GateStatus {
    pub gate: ProvisionalGate,
    /// The switch to the alarm server is pending (§7 ① to ③): no `GET` has
    /// read the monitored Project applied yet. The screens show
    /// 「切替保留・判定状態未確認」, never 「判定停止」.
    pub switch_pending: bool,
    /// Why it is not confirmed: the server's error code or `unknown_hub`,
    /// `unchecked` before the first check.
    pub reason: Option<String>,
}

impl Default for GateStatus {
    fn default() -> Self {
        Self {
            gate: ProvisionalGate::NotConfigured,
            switch_pending: false,
            reason: None,
        }
    }
}

/// The embedded server's stored alarm setting, as a check reads it.
#[derive(Debug, Clone, PartialEq)]
pub enum Setting {
    /// This terminal runs no server.
    NoServer,
    /// The setting could not be read (its code).
    Unreadable(String),
    Stored {
        source: AlarmSource,
        configured: bool,
    },
}

impl Setting {
    fn of(read: Option<Result<AlarmSettingView, ServerError>>) -> Self {
        match read {
            None => Self::NoServer,
            Some(Err(error)) => Self::Unreadable(error.code.as_str().to_owned()),
            Some(Ok(view)) => Self::Stored {
                source: view.alarm_source,
                configured: view.server.is_some(),
            },
        }
    }

    /// The definitions `GET` tells something for this setting.
    fn reads(&self) -> bool {
        matches!(
            self,
            Self::Stored {
                configured: true,
                ..
            }
        )
    }
}

/// What the Engine is told after a check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateAction {
    /// End the hold and resume it (once: it was held).
    Release,
    /// Hold it stopped with this status.
    Hold(&'static str),
    Keep,
}

/// The definitions `GET` → the gate of a `provisional` source (§7).
pub fn judge(read: &Result<AlarmDefinitions, ServerError>) -> (ProvisionalGate, Option<String>) {
    match read {
        Ok(read) => match read.state {
            AlarmDefinitionsState::Applied(_) => (ProvisionalGate::AlarmServerJudging, None),
            AlarmDefinitionsState::NotApplied => (ProvisionalGate::Running, None),
            AlarmDefinitionsState::UnknownHub => (
                ProvisionalGate::PendingUnverified,
                Some("unknown_hub".into()),
            ),
        },
        // Removed in between: nothing judges beside it.
        Err(error) if error.code == ErrorCode::AlarmNotConfigured => {
            (ProvisionalGate::NotConfigured, None)
        }
        Err(error) => (
            ProvisionalGate::PendingUnverified,
            Some(error.code.as_str().to_owned()),
        ),
    }
}

/// The read shows `project` applied (any Project when none is monitored).
fn confirms(read: Option<&Result<AlarmDefinitions, ServerError>>, project: Option<&str>) -> bool {
    match read {
        Some(Ok(AlarmDefinitions {
            state: AlarmDefinitionsState::Applied(applied),
            ..
        })) => project.is_none_or(|project| applied.project_id == project),
        _ => false,
    }
}

/// The gate's state: what it decided and what the Engine was last told.
#[derive(Debug)]
pub struct Gate {
    status: GateStatus,
    /// The Engine is not held (as at launch, before any check).
    released: bool,
    held_as: Option<&'static str>,
    checked: bool,
}

impl Default for Gate {
    fn default() -> Self {
        Self {
            status: GateStatus::default(),
            released: true,
            held_as: None,
            checked: false,
        }
    }
}

impl Gate {
    pub fn status(&self) -> GateStatus {
        self.status.clone()
    }

    /// One check: `read` is the definitions `GET` (`None`: not read, at
    /// start-up or without a connection), `project` the Engine's monitored
    /// Project.
    pub fn check(
        &mut self,
        setting: &Setting,
        read: Option<&Result<AlarmDefinitions, ServerError>>,
        project: Option<&str>,
    ) -> GateAction {
        let (gate, reason) = match setting {
            Setting::NoServer => (ProvisionalGate::NotConfigured, None),
            Setting::Unreadable(code) => (ProvisionalGate::PendingUnverified, Some(code.clone())),
            Setting::Stored {
                source: AlarmSource::AlarmServer,
                ..
            } => (ProvisionalGate::AlarmServer, None),
            Setting::Stored {
                configured: false, ..
            } => (ProvisionalGate::NotConfigured, None),
            Setting::Stored { .. } => match read {
                Some(read) => judge(read),
                None => (ProvisionalGate::PendingUnverified, Some("unchecked".into())),
            },
        };
        let switch_pending = gate == ProvisionalGate::AlarmServer
            && !confirms(read, project)
            && (self.status.switch_pending || !self.checked);
        self.checked = true;
        self.status = GateStatus {
            gate,
            switch_pending,
            reason,
        };
        self.decide()
    }

    /// The switch to the alarm server began (§7 ①): the Engine was held
    /// as [`SWITCH_PENDING`].
    fn switched(&mut self) {
        self.checked = true;
        self.status = GateStatus {
            gate: ProvisionalGate::AlarmServer,
            switch_pending: true,
            reason: None,
        };
        self.released = false;
        self.held_as = Some(SWITCH_PENDING);
    }

    fn decide(&mut self) -> GateAction {
        if self.status.gate.runs() {
            self.held_as = None;
            if std::mem::replace(&mut self.released, true) {
                GateAction::Keep
            } else {
                GateAction::Release
            }
        } else {
            let reason = hold_reason(&self.status);
            self.released = false;
            if self.held_as.replace(reason) == Some(reason) {
                GateAction::Keep
            } else {
                GateAction::Hold(reason)
            }
        }
    }
}

/// The Engine's status while the switch is pending.
pub const SWITCH_PENDING: &str = "switchPending";

/// The provisional Engine's `status` while held.
fn hold_reason(status: &GateStatus) -> &'static str {
    match status.gate {
        ProvisionalGate::AlarmServerJudging => "alarmServerJudging",
        ProvisionalGate::AlarmServer if status.switch_pending => SWITCH_PENDING,
        ProvisionalGate::AlarmServer => "alarmServer",
        _ => "pendingUnverified",
    }
}

/// What a check, a switch and a revert reach (the app's states; fakes in
/// the tests).
pub(crate) trait Ports {
    async fn setting(&self) -> Setting;
    async fn read(&self) -> Result<AlarmDefinitions, ServerError>;
    async fn set_source(&self, source: AlarmSource) -> Result<AlarmSettingView, ServerError>;
    /// Holds the Engine, then counts its unacked (after the stop).
    /// `None` when the Engine was not running until this hold.
    async fn hold_and_count(&self, reason: &str) -> Result<Option<usize>, String>;
    async fn act(&self, action: GateAction);
    fn project(&self) -> Option<String>;
}

/// One check (see [`Gate::check`]), acted on.
pub(crate) async fn check(gate: &mut Gate, ports: &impl Ports) -> GateStatus {
    let setting = ports.setting().await;
    let read = if setting.reads() {
        Some(ports.read().await)
    } else {
        None
    };
    let action = gate.check(&setting, read.as_ref(), ports.project().as_deref());
    ports.act(action).await;
    gate.status()
}

/// Stores the alarm source. To `alarmServer` from `provisional` (§7 ①②):
/// stored, the Engine held and stopped, then its unacked counted; any left
/// (or not countable) puts `provisional` back and refuses with
/// `provisional_unacked_remain`. Counted only when the Engine was running
/// until the switch: a held one (the alarm server judges) is not counted
/// (#551, owner's decision).
pub(crate) async fn switch(
    gate: &mut Gate,
    ports: &impl Ports,
    source: AlarmSource,
) -> Result<AlarmSettingView, ServerError> {
    let from = match ports.setting().await {
        Setting::Stored { source, .. } => Some(source),
        _ => None,
    };
    let view = ports.set_source(source).await?;
    if source != AlarmSource::AlarmServer || from != Some(AlarmSource::Provisional) {
        check(gate, ports).await;
        return Ok(view);
    }
    let counted = ports.hold_and_count(SWITCH_PENDING).await;
    gate.switched();
    let left = match counted {
        Ok(None | Some(0)) => return Ok(view),
        Ok(Some(count)) => Some(count as u64),
        Err(_) => None,
    };
    let back = ports.set_source(AlarmSource::Provisional).await;
    check(gate, ports).await;
    back?;
    let mut refusal = ServerError::new(
        ErrorCode::ProvisionalUnackedRemain,
        match left {
            Some(count) => format!(
                "the provisional Engine keeps {count} unacked occurrences; acknowledge them first"
            ),
            None => "the provisional Engine's unacked occurrences could not be counted".into(),
        },
    );
    refusal.unacked_count = left;
    Err(refusal)
}

/// Puts the source back to `provisional` after a failed apply (§7 ③):
/// only when the `GET` confirms `not_applied`; otherwise refused with
/// `provisional_revert_unconfirmed` and the switch stays pending.
pub(crate) async fn revert(
    gate: &mut Gate,
    ports: &impl Ports,
) -> Result<AlarmSettingView, ServerError> {
    let read = ports.read().await;
    let found = match &read {
        Ok(AlarmDefinitions {
            state: AlarmDefinitionsState::NotApplied,
            ..
        }) => None,
        Ok(AlarmDefinitions {
            state: AlarmDefinitionsState::Applied(_),
            ..
        }) => Some("applied".to_owned()),
        Ok(_) => Some("unknown_hub".to_owned()),
        Err(error) => Some(error.code.as_str().to_owned()),
    };
    if let Some(found) = found {
        check(gate, ports).await;
        return Err(ServerError::new(
            ErrorCode::ProvisionalRevertUnconfirmed,
            format!("the alarm server's definitions were not confirmed not applied ({found})"),
        ));
    }
    let view = ports.set_source(AlarmSource::Provisional).await?;
    check(gate, ports).await;
    Ok(view)
}

/// The gate of this terminal.
#[derive(Default)]
pub struct ProvisionalGateState {
    gate: Mutex<Gate>,
    /// The last status, for synchronous reads.
    status: StdMutex<GateStatus>,
    wake: Notify,
}

impl ProvisionalGateState {
    pub fn status(&self) -> GateStatus {
        self.status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

/// The app's states behind [`Ports`].
struct AppPorts<'a, R: Runtime> {
    app: &'a AppHandle<R>,
}

impl<R: Runtime> Ports for AppPorts<'_, R> {
    async fn setting(&self) -> Setting {
        Setting::of(
            self.app
                .state::<ServerHost>()
                .embedded_alarm_setting()
                .await,
        )
    }

    async fn read(&self) -> Result<AlarmDefinitions, ServerError> {
        self.app
            .state::<ServerHost>()
            .client()
            .await?
            .alarm_definitions()
            .await
    }

    async fn set_source(&self, source: AlarmSource) -> Result<AlarmSettingView, ServerError> {
        self.app
            .state::<ServerHost>()
            .set_alarm_source(source)
            .await
    }

    async fn hold_and_count(&self, reason: &str) -> Result<Option<usize>, String> {
        let Ok(service) = self.app.state::<AlarmState>().get().cloned() else {
            // No provisional Engine on this terminal: nothing is left.
            return Ok(None);
        };
        let host = self.app.state::<NativeHost>();
        let _alarm_operation = host.alarm_operation.lock().await;
        service
            .hold_and_count_unacked(reason)
            .await
            .map_err(|error| alarm::reason(&error))
    }

    async fn act(&self, action: GateAction) {
        let alarm = self.app.state::<AlarmState>();
        let Ok(service) = alarm.get().cloned() else {
            return;
        };
        let host = self.app.state::<NativeHost>();
        let _alarm_operation = host.alarm_operation.lock().await;
        match action {
            GateAction::Release => {
                service.release();
                if !host.exiting.load(std::sync::atomic::Ordering::SeqCst) {
                    alarm::after_hub_connect(&host, &alarm).await;
                }
            }
            GateAction::Hold(reason) => {
                if let Err(error) = service.hold(reason).await {
                    eprintln!("the provisional alarm Engine did not stop cleanly: {error:?}");
                }
            }
            GateAction::Keep => {}
        }
    }

    fn project(&self) -> Option<String> {
        let alarm = self.app.state::<AlarmState>();
        alarm.get().ok()?.monitored_project_id().ok().flatten()
    }
}

/// Keeps the status for synchronous reads and tells the windows a change.
fn publish<R: Runtime>(app: &AppHandle<R>, status: GateStatus) {
    let state = app.state::<ProvisionalGateState>();
    let mut kept = state
        .status
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if *kept != status {
        *kept = status.clone();
        drop(kept);
        let _ = app.emit(GATE_EVENT, status);
    }
}

/// At launch, before the provisional Engine's first resume: holds it when
/// anything could judge beside it, until the first check (from [`start`]).
pub fn hold_at_launch<R: Runtime>(app: &AppHandle<R>) {
    let ports = AppPorts { app };
    let state = app.state::<ProvisionalGateState>();
    let status = tauri::async_runtime::block_on(async {
        let setting = ports.setting().await;
        let mut gate = state.gate.lock().await;
        let action = gate.check(&setting, None, None);
        if let (GateAction::Hold(reason), Ok(service)) = (action, app.state::<AlarmState>().get()) {
            // Nothing runs yet: the hold only keeps the first resume off.
            let _ = service.hold(reason).await;
        }
        gate.status()
    });
    publish(app, status);
}

/// Runs the checks: one now, then one per [`request_check`] (requests made
/// during a check coalesce into one more).
pub fn start<R: Runtime>(app: AppHandle<R>) {
    tauri::async_runtime::spawn(async move {
        loop {
            let status = {
                let state = app.state::<ProvisionalGateState>();
                let mut gate = state.gate.lock().await;
                check(&mut gate, &AppPorts { app: &app }).await
            };
            publish(&app, status);
            app.state::<ProvisionalGateState>().wake.notified().await;
        }
    });
}

/// Asks for a check (the mirror reached the alarm server, its applied
/// version changed, an apply ended).
pub fn request_check<R: Runtime>(app: &AppHandle<R>) {
    if let Some(state) = app.try_state::<ProvisionalGateState>() {
        state.wake.notify_one();
    }
}

/// The screen's 「確かめ直す」: checks now and answers the status.
#[tauri::command]
pub async fn server_alarm_gate_recheck<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, ProvisionalGateState>,
) -> Result<GateStatus, String> {
    let status = {
        let mut gate = state.gate.lock().await;
        check(&mut gate, &AppPorts { app: &app }).await
    };
    publish(&app, status.clone());
    Ok(status)
}

/// Stores the alarm source with the switch's checks ([`switch`]).
pub async fn set_source<R: Runtime>(
    app: &AppHandle<R>,
    source: AlarmSource,
) -> Result<AlarmSettingView, ServerError> {
    let state = app.state::<ProvisionalGateState>();
    let mut gate = state.gate.lock().await;
    let answer = switch(&mut gate, &AppPorts { app }, source).await;
    publish(app, gate.status());
    answer
}

/// Puts the source back to `provisional` when the alarm server's
/// definitions are confirmed not applied ([`revert`], §7 ③).
#[tauri::command]
pub async fn server_alarm_source_revert<R: Runtime>(
    app: AppHandle<R>,
    mode: State<'_, AppMode>,
    state: State<'_, ProvisionalGateState>,
) -> Result<AlarmSettingView, Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let mut gate = state.gate.lock().await;
    let answer = revert(&mut gate, &AppPorts { app: &app }).await;
    publish(&app, gate.status());
    answer.map_err(Guarded::Inner)
}

#[cfg(test)]
#[path = "alarm_gate_tests.rs"]
mod tests;
