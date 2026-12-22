//! The terminal host's feed of the scada-server's alarm mirror (#480
//! P6b-2b, design `docs/design/runtime/alarm-server-connection.md` §5.1,
//! §5.2, §5.3).
//!
//! One task per terminal subscribes the server's alarms
//! (`TerminalClient::alarms`, embedded or shared), keeps the copy
//! ([`ServerAlarmFeed`]), drives the mirror's buzzer and tells the webview:
//! [`CHANGED_EVENT`] for an applied change, [`LAGGED_EVENT`] when it must
//! read [`server_alarm_snapshot`] again, [`SOURCE_EVENT`] when the server's
//! alarm source changes. The stream is opened again after an end or a
//! failure, waiting 1 s doubling to 30 s (reset by a frame). The sound
//! output follows the source (`alarmServer`: this buzzer; else the
//! provisional Engine's, as before). Silencing is this terminal's only.
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use scada_host::alarm_buzzer::{BuzzerDriver, BuzzerStatus};
use scada_host::alarm_service::{AlarmService, BuzzerSound};
use scada_model::alarms::AlarmTexts;
use scada_server::{
    AlarmEvents, AlarmHistory, AlarmHistoryQuery, AlarmSource, MirrorEvent, MirrorStatus,
    ServerError,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime, State};

use crate::alarm::AlarmState;
use crate::alarm_gate::{self, GateStatus, ProvisionalGateState};
use crate::server::ServerHost;
use crate::server_alarm::{
    only_additions_changed, Awaiting, BuzzerStep, Outcome, ServerAlarmFeed, ViewMirror,
};
use crate::server_alarm_session::{ServerAlarmSessionState, SESSION_EVENT};
use crate::server_alarm_texts::{self as texts, AlarmTextsCopy};

pub const CHANGED_EVENT: &str = "server_alarm_changed";
pub const LAGGED_EVENT: &str = "server_alarm_lagged";
pub const SOURCE_EVENT: &str = "server_alarm_source";
/// The server PC's provisional-Engine gate as the server delivered it
/// (`MirrorStatus::provisional_gate`, or `null`), when it changes (#480
/// P6b-5c): a shared terminal shows the server PC's pending switch.
pub const DELIVERED_GATE_EVENT: &str = "server_alarm_delivered_gate";

const RETRY_FIRST: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(30);

#[derive(Debug, Default)]
struct Inner {
    feed: ServerAlarmFeed,
    // Origin of the actual subscription, independent of the server's mirror.
    embedded: bool,
    /// The subscription is open (its snapshot may still be awaited: an open
    /// stream alone does not make the mirror current).
    connected: bool,
    /// Why it is not (the server's error code), or why it ended.
    error: Option<String>,
}

/// The host's copy of the server's alarm mirror, and of the applied
/// translations of its texts.
#[derive(Debug, Default)]
pub struct ServerAlarmState(Arc<Mutex<Inner>>, Arc<AlarmTextsCopy>);

impl ServerAlarmState {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        lock(&self.0)
    }
}

fn lock(inner: &Mutex<Inner>) -> MutexGuard<'_, Inner> {
    inner
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What the webview reads (`server_alarm_snapshot`).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerAlarmSnapshot {
    /// The server's alarm source; none before its first state.
    pub source: Option<AlarmSource>,
    /// The server's last state of its mirror.
    pub status: Option<MirrorStatus>,
    /// This terminal's subscription is open.
    pub connected: bool,
    /// This in-process client has no terminal registration for SCADA ACK.
    pub embedded: bool,
    /// The kept mirror is this open subscription's: its snapshot was
    /// applied (the server's own `status.current` still applies).
    pub current: bool,
    /// Why it is not current while the snapshot is awaited (`connecting`:
    /// no old mirror; `reconnecting` / `resyncing`: the old one is kept
    /// only for reference).
    pub awaiting: Option<Awaiting>,
    pub error: Option<String>,
    /// The kept mirror (also while not current), at the screen's position.
    pub mirror: Option<ViewMirror>,
    /// The applied translations of this mirror's alarms (#607 L5b-2). The
    /// mirror itself keeps the original texts.
    pub texts: Option<AlarmTexts>,
    pub buzzer: BuzzerStatus,
    pub buzzer_sound: Option<BuzzerSound>,
    /// How often this terminal missed events with a kept mirror (#480
    /// P6b-2c); the screen shows the gap once it is current again.
    pub missed: u64,
    /// The latest misses with the host's times (#547 owner).
    pub missed_gaps: Vec<crate::server_alarm::MissedGap>,
    /// Whether this terminal's provisional Engine may run beside the alarm
    /// server, and the pending switch (#480 P6b-5a, `alarm_gate`).
    pub gate: GateStatus,
}

/// The buzzer of the mirror and its pump's token.
struct Buzzer {
    driver: Arc<BuzzerDriver>,
    token: u64,
}

impl Buzzer {
    fn run(&mut self, step: BuzzerStep, inner: &Mutex<Inner>) {
        #[cfg(feature = "i8-buzzer-trace")]
        crate::buzzer::trace(format_args!("before={:?} {step:?}", self.driver.status()));
        match step {
            BuzzerStep::Sync { session, seq, rows } => {
                self.driver.sync_rows(self.token, &session, seq, rows);
            }
            BuzzerStep::Apply {
                session,
                seq,
                rows,
                once,
            } => {
                if !self
                    .driver
                    .apply_rows(self.token, &session, seq, rows, once)
                {
                    let again = lock(inner).feed.buzzer_sync();
                    self.run(again, inner);
                }
            }
            BuzzerStep::Stop => self.token = self.driver.begin(),
        }
        #[cfg(feature = "i8-buzzer-trace")]
        crate::buzzer::trace(format_args!("after={:?}", self.driver.status()));
    }
}

/// Starts the task (once, after `ServerHost` and `AlarmState` are managed).
pub fn start<R: Runtime>(app: AppHandle<R>) {
    let inner = app.state::<ServerAlarmState>().0.clone();
    let service = app.state::<AlarmState>().get().ok().cloned();
    if let Some(service) = &service {
        let mut changes = service.server_buzzer_changes();
        let events = app.clone();
        tauri::async_runtime::spawn(async move {
            while let Ok(()) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) =
                changes.recv().await
            {
                let _ = events.emit(LAGGED_EVENT, ());
            }
        });
    }
    let copy = app.state::<ServerAlarmState>().1.clone();
    let events = app.clone();
    tauri::async_runtime::spawn(async move {
        let read = || async {
            let client = events.state::<ServerHost>().client().await?;
            client.alarm_texts().await
        };
        copy.follow((texts::RETRY_FIRST, texts::RETRY_MAX), read, || {
            let _ = events.emit(LAGGED_EVENT, ());
        })
        .await;
    });
    tauri::async_runtime::spawn(run(app, inner, service));
}

async fn run<R: Runtime>(
    app: AppHandle<R>,
    inner: Arc<Mutex<Inner>>,
    service: Option<Arc<AlarmService>>,
) {
    let mut buzzer = service.as_ref().map(|service| {
        let driver = service.server_buzzer();
        Buzzer {
            token: driver.begin(),
            driver,
        }
    });
    let mut delay = RETRY_FIRST;
    loop {
        let opened = match app.state::<ServerHost>().client().await {
            Ok(client) => {
                let embedded = !matches!(&client, scada_server::TerminalClient::Shared(_));
                client.alarms().await.map(|stream| (stream, embedded))
            }
            Err(error) => Err(error),
        };
        let mut again_now = false;
        match opened {
            Err(error) => {
                let mut state = lock(&inner);
                state.connected = false;
                state.error = Some(error.code.as_str().to_owned());
            }
            Ok((mut alarms, embedded)) => {
                {
                    let mut state = lock(&inner);
                    state.embedded = embedded;
                    state.connected = true;
                    state.error = None;
                }
                let _ = app.emit(LAGGED_EVENT, ());
                loop {
                    let event = match alarms.next_event().await {
                        Ok(Some(event)) => event,
                        Ok(None) => {
                            lock(&inner).error = Some("ended".into());
                            break;
                        }
                        Err(error) => {
                            lock(&inner).error = Some(error.code.as_str().to_owned());
                            break;
                        }
                    };
                    delay = RETRY_FIRST;
                    if handle(&app, &inner, service.as_deref(), buzzer.as_mut(), event) {
                        again_now = true;
                        break;
                    }
                }
                let outcome = {
                    let mut state = lock(&inner);
                    state.connected = false;
                    state.feed.disconnected()
                };
                deliver(&app, outcome, &inner, service.as_deref(), buzzer.as_mut());
            }
        }
        let _ = app.emit(LAGGED_EVENT, ());
        if !again_now {
            tokio::time::sleep(delay).await;
            delay = (delay * 2).min(RETRY_MAX);
        }
    }
}

/// Applies one frame; `true`: subscribe again now.
fn handle<R: Runtime>(
    app: &AppHandle<R>,
    inner: &Mutex<Inner>,
    service: Option<&AlarmService>,
    buzzer: Option<&mut Buzzer>,
    event: MirrorEvent,
) -> bool {
    // A person's session belongs to one alarm connection (§3.3): another
    // one in the mirror's state drops it.
    if let MirrorEvent::State(status) = &event {
        let session = app.state::<ServerAlarmSessionState>();
        if session.follow_connection(status.connection_id) {
            let _ = app.emit(SESSION_EVENT, None::<()>);
        }
        // Before the screen is told to read the snapshot again.
        app.state::<ServerAlarmState>().1.name(status.alarm_texts);
    }
    // The provisional Engine's gate is checked again when the mirror
    // reaches the alarm server or its applied version may have changed.
    let recheck = match &event {
        // Not when only the delivered gate or the texts moved: that is this host's own
        // check coming back (on the server PC), not news of the alarm server.
        MirrorEvent::State(status) => {
            status.current && !only_additions_changed(lock(inner).feed.status(), status)
        }
        MirrorEvent::Snapshot(_) => true,
        MirrorEvent::Change(change) => change.applied.is_some(),
        _ => false,
    };
    let outcome = lock(inner).feed.on_event(event);
    if recheck {
        alarm_gate::request_check(app);
    }
    let resubscribe = outcome.resubscribe;
    deliver(app, outcome, inner, service, buzzer);
    resubscribe
}

fn deliver<R: Runtime>(
    app: &AppHandle<R>,
    outcome: Outcome,
    inner: &Mutex<Inner>,
    service: Option<&AlarmService>,
    buzzer: Option<&mut Buzzer>,
) {
    if let Some(source) = outcome.source {
        if let Some(service) = service {
            service.route_buzzer_to_server(source == AlarmSource::AlarmServer);
        }
        let _ = app.emit(SOURCE_EVENT, source);
    }
    if let Some(gate) = outcome.gate {
        let _ = app.emit(DELIVERED_GATE_EVENT, gate);
    }
    if let (Some(step), Some(buzzer)) = (outcome.buzzer, buzzer) {
        buzzer.run(step, inner);
    }
    if let Some(change) = outcome.change {
        let _ = app.emit(CHANGED_EVENT, change);
    }
    if outcome.refetch {
        let _ = app.emit(LAGGED_EVENT, ());
    }
}

/// The host's copy of the server's mirror with this terminal's buzzer.
#[tauri::command]
pub fn server_alarm_snapshot(
    feed: State<'_, ServerAlarmState>,
    alarm: State<'_, AlarmState>,
    gate: State<'_, ProvisionalGateState>,
) -> ServerAlarmSnapshot {
    let service = alarm.get().ok();
    let state = feed.lock();
    let mirror = state.feed.view();
    ServerAlarmSnapshot {
        texts: mirror
            .as_ref()
            .and_then(|m| feed.1.shown(m.hub_id.as_deref(), m.applied.as_ref())),
        source: state.feed.source(),
        status: state.feed.status().cloned(),
        connected: state.connected,
        embedded: state.embedded,
        current: state.connected && state.feed.awaiting().is_none(),
        awaiting: state.feed.awaiting(),
        error: state.error.clone(),
        mirror,
        buzzer: service.map_or(BuzzerStatus::Quiet, |s| s.server_buzzer().status()),
        buzzer_sound: service.map(|s| s.buzzer_sound_now()),
        missed: state.feed.missed(),
        missed_gaps: state.feed.missed_gaps(),
        gate: gate.status(),
    }
}

/// The server's alarm source as this terminal last heard it (none before
/// the first state).
#[tauri::command]
pub fn server_alarm_source(feed: State<'_, ServerAlarmState>) -> Option<AlarmSource> {
    feed.lock().feed.source()
}

/// One page of the alarm server's history through the server (§5.3): the
/// query passes as it is; the alarm server's 400 comes back unchanged.
#[tauri::command]
pub async fn server_alarm_history(
    server: State<'_, ServerHost>,
    query: AlarmHistoryQuery,
) -> Result<AlarmHistory, ServerError> {
    server.client().await?.alarm_history(&query).await
}

/// Silences this terminal's buzzer of the mirror (§5.2): nothing is sent to
/// the server or the alarm server.
#[tauri::command]
pub fn server_alarm_buzzer_silence(alarm: State<'_, AlarmState>) -> Result<BuzzerStatus, String> {
    #[cfg(feature = "i8-buzzer-trace")]
    crate::buzzer::trace(format_args!("operator silence"));
    Ok(alarm.get()?.server_buzzer().silence())
}
