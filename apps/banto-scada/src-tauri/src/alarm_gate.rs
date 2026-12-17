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
//!   404 `not_applied` → runs only when the Hub it answered for is the
//!   Hub the Engine reads (the terminal's saved Hub record, which Editor's
//!   `hub_connect` changes before the server relays it), anything
//!   unconfirmed (`unknown_hub`, another or an unknown Hub, the read key
//!   refused, unreachable, no Hub id, an answer under a connection changed
//!   since) → held (`pendingUnverified`).
//!   No alarm server configured or no embedded server → runs as before.
//! - source `alarmServer`: held. Switched until a `GET` reads the monitored
//!   Project applied, `switchPending` stays set (§7 ① to ③).
//!
//! Checked at start-up (held until then when anything could judge beside
//! it), when the server's mirror reaches the alarm server, when its applied
//! version changes, after an apply, on the screen's re-check and after the
//! terminal's Hub reconnects (held until then, [`ProvisionalGateState::
//! hub_changed`]). The
//! switch to `alarmServer` counts the Engine's unacked after it stopped
//! (§7 ②); the way back is allowed only on a confirmed `not_applied` (③).
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex as StdMutex;

use scada_server::{
    AlarmConnectionId, AlarmDefinitions, AlarmDefinitionsState, AlarmSettingView, AlarmSource,
    ErrorCode, ServerError,
};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use tokio::sync::{Mutex, Notify};

use crate::alarm::{self, AlarmState};
use crate::app_mode::{AppMode, Guarded};
use crate::auth::AuthState;
use crate::server::ServerHost;
use crate::settings_admin::SettingsAdmin;
use crate::NativeHost;
use scada_host::alarm_service::HELD_ALARM_SERVER_JUDGING;

/// Sent to every window with the [`GateStatus`] when it changes.
pub const GATE_EVENT: &str = "server_alarm_gate";

/// Whether the provisional Engine may run, and why; and what the webview
/// reads (`server_alarm_snapshot.gate`, [`GATE_EVENT`],
/// [`server_alarm_gate_recheck`]). Defined in scada-server, which delivers
/// the server PC's status to the shared terminals in the mirror's state
/// (`MirrorStatus::provisional_gate`, #480 P6b-5c).
pub use scada_server::{ProvisionalGate, ProvisionalGateStatus as GateStatus};

/// The embedded server's stored alarm setting, as a check reads it.
#[derive(Debug, Clone, PartialEq)]
pub enum Setting {
    /// This terminal runs no server.
    NoServer,
    /// The setting could not be read (its code).
    Unreadable(String),
    Stored {
        source: AlarmSource,
        /// The configured alarm server's connection (`None`: none).
        connection: Option<AlarmConnectionId>,
    },
}

impl Setting {
    fn of(read: Option<Result<AlarmSettingView, ServerError>>) -> Self {
        match read {
            None => Self::NoServer,
            Some(Err(error)) => Self::Unreadable(error.code.as_str().to_owned()),
            Some(Ok(view)) => Self::Stored {
                source: view.alarm_source,
                connection: view.server.map(|server| server.connection_id),
            },
        }
    }

    /// The definitions `GET` tells something for this setting.
    fn reads(&self) -> bool {
        self.connection().is_some()
    }

    fn connection(&self) -> Option<AlarmConnectionId> {
        match self {
            Self::Stored { connection, .. } => *connection,
            _ => None,
        }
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
/// `engine_hub` is the Hub id the Engine reads (`None`: not known): a
/// `not_applied` lets it run, and an applied version confirms the handover
/// (which ends counting its unacked), only for that Hub (#551). Another or
/// an unknown Hub keeps it held unverified.
pub fn judge(
    read: &Result<AlarmDefinitions, ServerError>,
    engine_hub: Option<&str>,
) -> (ProvisionalGate, Option<String>) {
    match read {
        Ok(read) => match read.state {
            AlarmDefinitionsState::Applied(_) | AlarmDefinitionsState::NotApplied => {
                match engine_hub {
                    Some(hub) if scada_server::same_hub_id(hub, &read.hub_id) => {
                        if matches!(read.state, AlarmDefinitionsState::NotApplied) {
                            (ProvisionalGate::Running, None)
                        } else {
                            (ProvisionalGate::AlarmServerJudging, None)
                        }
                    }
                    Some(_) => (
                        ProvisionalGate::PendingUnverified,
                        Some("hub_mismatch".into()),
                    ),
                    None => (
                        ProvisionalGate::PendingUnverified,
                        Some("engine_hub_unknown".into()),
                    ),
                }
            }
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
    /// The [`ProvisionalGateState::hub_changed`] count this gate last saw.
    hub_epoch: u64,
}

impl Default for Gate {
    fn default() -> Self {
        Self {
            status: GateStatus::default(),
            released: true,
            held_as: None,
            checked: false,
            hub_epoch: 0,
        }
    }
}

impl Gate {
    pub fn status(&self) -> GateStatus {
        self.status.clone()
    }

    /// One check: `read` is the definitions `GET` (`None`: not read, at
    /// start-up, without a connection or when the answer went stale),
    /// `project` the Engine's monitored Project, `engine_hub` the Hub id it
    /// reads.
    pub fn check(
        &mut self,
        setting: &Setting,
        read: Option<&Result<AlarmDefinitions, ServerError>>,
        project: Option<&str>,
        engine_hub: Option<&str>,
    ) -> GateAction {
        let (gate, reason) = match setting {
            Setting::NoServer => (ProvisionalGate::NotConfigured, None),
            Setting::Unreadable(code) => (ProvisionalGate::PendingUnverified, Some(code.clone())),
            Setting::Stored {
                source: AlarmSource::AlarmServer,
                ..
            } => (ProvisionalGate::AlarmServer, None),
            Setting::Stored {
                connection: None, ..
            } => (ProvisionalGate::NotConfigured, None),
            Setting::Stored { .. } => match read {
                Some(read) => judge(read, engine_hub),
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

    /// The terminal's Hub changed `epoch` times: the Engine was held for it
    /// ([`ProvisionalGateState::hub_changed`]), so the next decision is
    /// told again whatever was told before.
    fn saw_hub(&mut self, epoch: u64) {
        if self.hub_epoch != epoch {
            self.hub_epoch = epoch;
            self.released = false;
            self.held_as = None;
        }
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
/// The Engine's status while held unconfirmed.
pub const PENDING_UNVERIFIED: &str = "pendingUnverified";

/// The provisional Engine's `status` while held.
fn hold_reason(status: &GateStatus) -> &'static str {
    match status.gate {
        ProvisionalGate::AlarmServerJudging => HELD_ALARM_SERVER_JUDGING,
        ProvisionalGate::AlarmServer if status.switch_pending => SWITCH_PENDING,
        ProvisionalGate::AlarmServer => "alarmServer",
        _ => PENDING_UNVERIFIED,
    }
}

/// What a check, a switch and a revert reach (the app's states; fakes in
/// the tests).
pub(crate) trait Ports {
    async fn setting(&self) -> Setting;
    async fn read(&self) -> Result<AlarmDefinitions, ServerError>;
    /// The Hub id the Engine reads (its saved Hub record's `status`).
    async fn engine_hub(&self) -> Option<String>;
    /// The [`ProvisionalGateState::hub_changed`] count when this check
    /// began; a `Release` is not acted on once it moved.
    fn hub_epoch(&self) -> u64;
    /// Stores the source the Admin asked for; refused, nothing changed.
    async fn change_source(
        &self,
        source: AlarmSource,
    ) -> Result<AlarmSettingView, Guarded<ServerError>>;
    /// Puts the source back when the switch is refused: the end of a change
    /// already permitted, so the login is not asked again.
    async fn set_source(&self, source: AlarmSource) -> Result<AlarmSettingView, ServerError>;
    /// Holds the Engine, then counts its unacked (after the stop).
    /// `None` when it has not judged since the alarm server was confirmed
    /// judging (held as `alarmServerJudging`) or never ran.
    async fn hold_and_count(&self, reason: &str) -> Result<Option<usize>, String>;
    async fn act(&self, action: GateAction);
    fn project(&self) -> Option<String>;
}

/// One check (see [`Gate::check`]), acted on.
pub(crate) async fn check(gate: &mut Gate, ports: &impl Ports) -> GateStatus {
    gate.saw_hub(ports.hub_epoch());
    let setting = ports.setting().await;
    let mut read = if setting.reads() {
        Some(ports.read().await)
    } else {
        None
    };
    let engine_hub = match &read {
        Some(Ok(AlarmDefinitions {
            state: AlarmDefinitionsState::NotApplied | AlarmDefinitionsState::Applied(_),
            ..
        })) => ports.engine_hub().await,
        _ => None,
    };
    // The connection changed while the `GET` was out: its answer tells
    // nothing of the alarm server now (#551). Not read; the check the
    // change asked for decides.
    let now = ports.setting().await;
    let answered = match &read {
        Some(Ok(read)) => Some(read.connection_id),
        _ => setting.connection(),
    };
    if read.is_some() && answered != now.connection() {
        read = None;
    }
    let action = gate.check(
        &now,
        read.as_ref(),
        ports.project().as_deref(),
        engine_hub.as_deref(),
    );
    ports.act(action).await;
    gate.status()
}

/// Stores the alarm source. To `alarmServer` from `provisional` (§7 ①②):
/// stored, the Engine held and stopped, then its unacked counted; any left
/// (or not countable) puts `provisional` back and refuses with
/// `provisional_unacked_remain`. Not counted when the Engine was held as
/// the alarm server judging since it last ran (#551, owner's decision); an
/// Engine held only unconfirmed (`pendingUnverified`) after judging is.
pub(crate) async fn switch(
    gate: &mut Gate,
    ports: &impl Ports,
    source: AlarmSource,
) -> Result<AlarmSettingView, Guarded<ServerError>> {
    let from = match ports.setting().await {
        Setting::Stored { source, .. } => Some(source),
        _ => None,
    };
    let view = ports.change_source(source).await?;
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
    back.map_err(Guarded::Inner)?;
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
    Err(Guarded::Inner(refusal))
}

/// Puts the source back to `provisional` after a failed apply (§7 ③):
/// only when the `GET` confirms `not_applied`; otherwise refused with
/// `provisional_revert_unconfirmed` and the switch stays pending.
pub(crate) async fn revert(
    gate: &mut Gate,
    ports: &impl Ports,
) -> Result<AlarmSettingView, Guarded<ServerError>> {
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
        return Err(Guarded::Inner(ServerError::new(
            ErrorCode::ProvisionalRevertUnconfirmed,
            format!("the alarm server's definitions were not confirmed not applied ({found})"),
        )));
    }
    let view = ports.change_source(AlarmSource::Provisional).await?;
    check(gate, ports).await;
    Ok(view)
}

/// The gate of this terminal.
#[derive(Default)]
pub struct ProvisionalGateState {
    gate: Mutex<Gate>,
    /// The last status, for synchronous reads.
    status: StdMutex<GateStatus>,
    /// Hands the status to the embedded server one at a time (P6b-5c).
    sharing: Mutex<()>,
    wake: Notify,
    /// Counts [`Self::hub_changed`].
    hub_epoch: AtomicU64,
}

impl ProvisionalGateState {
    /// The terminal's Hub reconnected (Editor's `hub_connect`, Runtime's
    /// Hub connection), under `host.alarm_operation` before the Engine
    /// restarts on the saved record: the Engine
    /// may restart on another Hub than the one the alarm server was asked
    /// about, so it is held (unless nothing judges beside it) until a check
    /// confirms the new Hub, and a check already out cannot release it.
    pub(crate) async fn hub_changed(&self, alarm: &AlarmState) {
        self.hub_epoch.fetch_add(1, Ordering::SeqCst);
        if self.status().gate != ProvisionalGate::NotConfigured {
            if let Ok(service) = alarm.get() {
                if let Err(error) = service.hold(PENDING_UNVERIFIED).await {
                    eprintln!("the provisional alarm Engine did not stop cleanly: {error:?}");
                }
            }
        }
        self.wake.notify_one();
    }

    /// A provisional apply is about to run (Editor `alarm_apply` or a
    /// Project save): unless no alarm server is configured, the Engine is
    /// held first so the apply cannot start it, and a fresh check (the
    /// definitions `GET`, design §7 "at apply") decides whether it runs
    /// (#551). Call under `alarm_operation`.
    /// The alarm-server connection was saved, removed or its key applied
    /// again: the Engine is held at once (whatever the last status said,
    /// `notConfigured` included) until the check of the new setting
    /// decides, so an apply meanwhile cannot start it (#551). Call under
    /// `alarm_operation`.
    pub(crate) async fn connection_changed(&self, alarm: &AlarmState) {
        self.hub_epoch.fetch_add(1, Ordering::SeqCst);
        if let Ok(service) = alarm.get() {
            if let Err(error) = service.hold(PENDING_UNVERIFIED).await {
                eprintln!("the provisional alarm Engine did not stop cleanly: {error:?}");
            }
        }
        self.wake.notify_one();
    }

    /// `false`: the apply is refused here (`HistoryUnwritable`) and must not
    /// run: never applied without the hold, even if the history recovers
    /// before the apply would look again (#551 owner).
    pub(crate) async fn before_provisional_apply(&self, alarm: &AlarmState) -> bool {
        if self.status().gate == ProvisionalGate::NotConfigured {
            return true;
        }
        // An Engine that cannot write its history keeps running: the apply
        // is refused here, before any stop, and holding would only end its
        // monitoring.
        if let Ok(service) = alarm.get() {
            if service.history_unwritable().await {
                return false;
            }
        }
        // As on a Hub change: the next check tells the Engine again (it
        // releases this hold), and a check already out does not release.
        self.hub_epoch.fetch_add(1, Ordering::SeqCst);
        if let Ok(service) = alarm.get() {
            if let Err(error) = service.hold(PENDING_UNVERIFIED).await {
                eprintln!("the provisional alarm Engine did not stop cleanly: {error:?}");
            }
        }
        true
    }

    /// Asks for a check after a provisional apply.
    pub(crate) fn after_provisional_apply(&self) {
        self.wake.notify_one();
    }

    pub fn status(&self) -> GateStatus {
        self.status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

/// A check's action once the Hub, the connection or an apply changed
/// since it began: it neither releases (`None`) nor confirms a handover
/// (`alarmServerJudging` becomes `pendingUnverified`, so the unacked stay
/// counted); other holds stand (#551).
pub(crate) fn unless_stale(action: GateAction, stale: bool) -> Option<GateAction> {
    match action {
        GateAction::Release if stale => None,
        GateAction::Hold(reason) if stale && reason == HELD_ALARM_SERVER_JUDGING => {
            Some(GateAction::Hold(PENDING_UNVERIFIED))
        }
        action => Some(action),
    }
}

/// The app's states behind [`Ports`].
struct AppPorts<'a, R: Runtime> {
    app: &'a AppHandle<R>,
    hub_epoch: u64,
    /// The Admin of a switch or a revert; a check has none.
    admin: Option<&'a SettingsAdmin<'a>>,
}

impl<'a, R: Runtime> AppPorts<'a, R> {
    fn new(app: &'a AppHandle<R>) -> Self {
        let hub_epoch = app
            .state::<ProvisionalGateState>()
            .hub_epoch
            .load(Ordering::SeqCst);
        Self {
            app,
            hub_epoch,
            admin: None,
        }
    }

    fn changing(app: &'a AppHandle<R>, admin: &'a SettingsAdmin<'a>) -> Self {
        Self {
            admin: Some(admin),
            ..Self::new(app)
        }
    }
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

    async fn engine_hub(&self) -> Option<String> {
        // The record the Engine's clients are made from (`alarm::hub_context`).
        let client = self
            .app
            .state::<NativeHost>()
            .bootstrap
            .rest_client()
            .ok()??;
        let status = client.fetch_status().await.ok()?;
        status.hub_id.filter(|id| !id.trim().is_empty())
    }

    fn hub_epoch(&self) -> u64 {
        self.hub_epoch
    }

    async fn change_source(
        &self,
        source: AlarmSource,
    ) -> Result<AlarmSettingView, Guarded<ServerError>> {
        let Some(admin) = self.admin else {
            return Err(Guarded::Auth("unauthorized".into()));
        };
        self.app
            .state::<ServerHost>()
            .change_alarm_source(admin, source)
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
        // The Hub, the connection or an apply changed since the check began
        // (checked under the apply lock): its answer is of the old one, so
        // it neither releases nor confirms a handover; the check the change
        // asked for decides (#551).
        let stale = self
            .app
            .state::<ProvisionalGateState>()
            .hub_epoch
            .load(Ordering::SeqCst)
            != self.hub_epoch;
        let Some(action) = unless_stale(action, stale) else {
            return;
        };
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

/// Keeps the status for synchronous reads and tells the windows a change;
/// the embedded server gets it too, for the shared terminals (P6b-5c).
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
        share(app);
    }
}

/// Hands the latest status to the embedded server's mirror state (#480
/// P6b-5c, design §5.1), so shared terminals show the server PC's pending
/// switch. Each hand-over reads the status when its turn comes, so the last
/// one is the latest whatever order the tasks run in. A terminal running no
/// server has nowhere to hand it (`not_embedded`, ignored).
fn share<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let (Some(state), Some(server)) = (
            app.try_state::<ProvisionalGateState>(),
            app.try_state::<ServerHost>(),
        ) else {
            return;
        };
        let _turn = state.sharing.lock().await;
        let _ = server.set_provisional_gate(Some(state.status())).await;
    });
}

/// At launch, before the provisional Engine's first resume: holds it when
/// anything could judge beside it, until the first check (from [`start`]).
pub fn hold_at_launch<R: Runtime>(app: &AppHandle<R>) {
    let ports = AppPorts::new(app);
    let state = app.state::<ProvisionalGateState>();
    let status = tauri::async_runtime::block_on(async {
        let setting = ports.setting().await;
        let mut gate = state.gate.lock().await;
        let action = gate.check(&setting, None, None, None);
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
                check(&mut gate, &AppPorts::new(&app)).await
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

/// The alarm-server connection changed (saved, removed, its key applied
/// again): see [`ProvisionalGateState::connection_changed`]. The caller
/// holds `alarm_operation` from before the setting was written.
pub async fn connection_changed_locked<R: Runtime>(app: &AppHandle<R>) {
    let (Some(gate), Some(alarm)) = (
        app.try_state::<ProvisionalGateState>(),
        app.try_state::<AlarmState>(),
    ) else {
        return;
    };
    gate.connection_changed(&alarm).await;
}

/// The screen's 「確かめ直す」: checks now and answers the status.
#[tauri::command]
pub async fn server_alarm_gate_recheck<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, ProvisionalGateState>,
) -> Result<GateStatus, String> {
    let status = {
        let mut gate = state.gate.lock().await;
        check(&mut gate, &AppPorts::new(&app)).await
    };
    publish(&app, status.clone());
    Ok(status)
}

/// Stores the alarm source with the switch's checks ([`switch`]).
pub(crate) async fn set_source<R: Runtime>(
    app: &AppHandle<R>,
    admin: &SettingsAdmin<'_>,
    source: AlarmSource,
) -> Result<AlarmSettingView, Guarded<ServerError>> {
    let state = app.state::<ProvisionalGateState>();
    let mut gate = state.gate.lock().await;
    let answer = switch(&mut gate, &AppPorts::changing(app, admin), source).await;
    publish(app, gate.status());
    answer
}

/// Puts the source back to `provisional` when the alarm server's
/// definitions are confirmed not applied ([`revert`], §7 ③).
#[tauri::command]
pub async fn server_alarm_source_revert<R: Runtime>(
    app: AppHandle<R>,
    mode: State<'_, AppMode>,
    auth: State<'_, AuthState>,
    state: State<'_, ProvisionalGateState>,
) -> Result<AlarmSettingView, Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let admin = SettingsAdmin::server(&auth).await?;
    let mut gate = state.gate.lock().await;
    let answer = revert(&mut gate, &AppPorts::changing(&app, &admin)).await;
    publish(&app, gate.status());
    answer
}

#[cfg(test)]
#[path = "alarm_gate_tests.rs"]
mod tests;
