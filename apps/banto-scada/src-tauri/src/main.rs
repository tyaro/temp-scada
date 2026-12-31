//! One embedded read-only host. Hub services and PLC connections stay external.
mod alarm;
mod alarm_gate;
mod app_mode;
mod auth;
mod automation;
mod buzzer;
mod close;
mod connection_admin;
mod control;
mod dataset;
#[cfg(feature = "committed-day")]
mod day_schedule;
mod db_key;
mod discover;
mod firewall;
mod history;
mod hub_apply;
mod operation;
mod operation_batch;
mod personal_language;
mod project;
mod recording;
mod runtime;
mod server;
mod server_alarm;
mod server_alarm_apply;
mod server_alarm_feed;
mod server_alarm_session;
mod server_alarm_texts;
mod settings_admin;
mod tagout;

use app_mode::AppMode;
use auth::AuthState;
use scada_host::desktop_recording::DesktopRecording;
use scada_host::recording_gate::NO_RECORDING_RUN;
use scada_host::recording_runtime::{RecordingRuntime, NO_DATA_DIR, STORE_UNAVAILABLE};
use scada_host::{local_bootstrap, local_data_dir, local_installation_id, Bootstrapper, HubStatus};
use scada_model::Project;
use scada_runtime::{
    CatalogHost, ReadDisplayStream, ReadHost, ReadHostFrame, RelayFuture, RelayMessage, RelayOpen,
    RelayReadHost, RelaySnapshot, RelayStream, RelayValues,
};
use serde::Serialize;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Emitter, Manager, RunEvent, Runtime, State, WindowEvent};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

struct NativeHost {
    bootstrap: Arc<Bootstrapper>,
    /// The keyring `bootstrap` keeps the read key in: the server's reader
    /// copies the key from it when the record is applied
    /// (`operation::give_server_reader`).
    read_keys: Arc<dyn scada_host::KeyStore>,
    active: Mutex<Active>,
    alarm_operation: Mutex<()>,
    exiting: AtomicBool,
    read_revision: Arc<ReadRevision>,
}

/// The frames of the current read subscription, kept outside [`Active`]
/// (whose lock is held across Hub calls) so the operation write reads the
/// catalog revision the subscription resolved against without waiting
/// (operation stage-3 design §4.1).
#[derive(Default)]
struct ReadRevision(std::sync::Mutex<Option<tokio::sync::watch::Receiver<Arc<ReadHostFrame>>>>);

impl ReadRevision {
    fn set(&self, frames: Option<tokio::sync::watch::Receiver<Arc<ReadHostFrame>>>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = frames;
    }

    /// The revision of the latest frame; `None` with no subscription or no
    /// catalog yet (`catalog_pending`).
    fn get(&self) -> Option<u64> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(|frames| frames.borrow().catalog_revision)
    }
}

#[derive(Default)]
struct Active {
    connected: bool,
    owner: Option<String>,
    retired: HashSet<String>,
    read: Option<ReadOwner>,
    pump: Option<JoinHandle<()>>,
}

/// The owner of the read subscription: Editor reads the Hub directly
/// (`hub_read_start`), Runtime through its scada-server (PR-R3, terminal
/// connection design §7.1 の 1・2).
enum ReadOwner {
    Direct(ReadHost),
    Relay(RelayReadHost),
}

impl ReadOwner {
    fn state_watch(&self) -> tokio::sync::watch::Receiver<Arc<ReadHostFrame>> {
        match self {
            Self::Direct(read) => read.state_watch(),
            Self::Relay(read) => read.state_watch(),
        }
    }

    fn state(&self) -> Arc<ReadHostFrame> {
        match self {
            Self::Direct(read) => read.state(),
            Self::Relay(read) => read.state(),
        }
    }

    /// The frame without values shown between two Hubs; `None` for the
    /// direct read (its frames carry no Hub).
    fn switch_frame(&self) -> Option<Arc<ReadHostFrame>> {
        match self {
            Self::Direct(_) => None,
            Self::Relay(read) => Some(read.switch_frame()),
        }
    }

    async fn stop(&mut self) {
        match self {
            Self::Direct(read) => {
                let _ = read.stop().await;
            }
            Self::Relay(read) => read.stop().await,
        }
    }
}

/// How a read subscription starts: the Hub directly with this terminal's
/// read key (Editor), or the server's values relay (Runtime).
enum ReadStart<'a> {
    Direct(&'a Project),
    Relay(&'a Project, Arc<dyn RelayOpen>),
}

impl Active {
    fn claim(&mut self, subscription_id: &str) -> bool {
        !self.retired.remove(subscription_id)
    }

    fn retire(&mut self, subscription_id: &str) -> bool {
        if self.owner.as_deref() == Some(subscription_id) {
            true
        } else {
            self.retired.insert(subscription_id.to_owned());
            false
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReadPacket {
    subscription_id: String,
    update: scada_runtime::ReadDisplayUpdate,
}

async fn stop_read(state: &NativeHost, active: &mut Active) {
    state.read_revision.set(None);
    if let Some(pump) = active.pump.take() {
        pump.abort();
        let _ = pump.await;
    }
    if let Some(mut read) = active.read.take() {
        read.stop().await;
    }
    active.owner = None;
}

/// Stops the read, reconnects with `connect` and resumes the alarm Engine
/// with the saved Hub: the one path of `hub_connect` and
/// `runtime_hub_connect`, which differ only in how they reach the Hub. The
/// Engine stays held until the gate checks the Hub it reads now
/// (`alarm_gate`, #551).
///
/// With `admin` the connection changes the Hub: after the waits for the
/// other locks, that Admin's session is checked and the auth's transition
/// lock is held until the connection is done (`SettingsAdmin::run`). A
/// refusal leaves the read and the connection as they are. The lock order:
/// `alarm_operation`, `active`, then the transition lock.
async fn reconnect<F, Fut>(
    state: &NativeHost,
    alarm: &alarm::AlarmState,
    gate: &alarm_gate::ProvisionalGateState,
    admin: Option<settings_admin::SettingsAdmin<'_>>,
    connect: F,
) -> Result<HubStatus, String>
where
    F: FnOnce(Arc<Bootstrapper>) -> Fut,
    Fut: std::future::Future<Output = Result<HubStatus, String>>,
{
    let _alarm_operation = state.alarm_operation.lock().await;
    if state.exiting.load(Ordering::SeqCst) {
        return Err("exiting".into());
    }
    let mut active = state.active.lock().await;
    let change = async {
        stop_read(state, &mut active).await;
        active.connected = false;
        connect(state.bootstrap.clone()).await
    };
    let result = match admin {
        Some(admin) => admin.run(|| async move { Ok(change.await) }).await?,
        None => change.await,
    };
    active.connected = result.as_ref().is_ok_and(HubStatus::is_connected);
    drop(active);
    // After the record changed, before the Engine restarts on it: a check
    // that began before (and read the old Hub) cannot release it.
    gate.hub_changed(alarm).await;
    if !state.exiting.load(Ordering::SeqCst) {
        alarm::after_hub_connect(state, alarm).await;
    }
    result
}

/// `hub_connect`: connects Editor. Without `explicitReconnect` it uses the
/// saved Hub and changes nothing, so it needs no login (the start of the
/// window, a retry). An explicit reconnect may save another endpoint and
/// issue the read key again: an Admin only, checked before any wait and again
/// where the Hub is changed ([`reconnect`]). It takes the `changePermit` that
/// `hub_change_check` answered for the same operation of the window: another
/// session or endpoint by now is refused (`auth_changed`). When nothing answers at the
/// endpoint it is refused (`hub_no_answer`) and the connection, the read and
/// the alarm Engine go on as they are.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn hub_connect(
    mode: State<'_, AppMode>,
    auth: State<'_, AuthState>,
    state: State<'_, NativeHost>,
    alarm: State<'_, alarm::AlarmState>,
    gate: State<'_, alarm_gate::ProvisionalGateState>,
    endpoint: String,
    explicit_reconnect: Option<bool>,
    change_permit: Option<String>,
) -> Result<HubStatus, String> {
    mode.require_editor()?;
    let explicit = explicit_reconnect == Some(true);
    let admin = if explicit {
        Some(hub_apply::admit_connection(&auth, change_permit.as_deref(), &endpoint).await?)
    } else {
        None
    };
    // Trying a Hub here does not give the server's reader the new record:
    // the shared terminals keep the Hub applied before (§7.1 の 5, #516
    // owner). It is applied at the next start, Runtime's Hub connection or
    // Editor's explicit application (`server_hub_apply`, PR-E2).
    reconnect(&state, &alarm, &gate, admin, |bootstrap| async move {
        if explicit {
            let limit = hub_apply::HUB_CHANGE_LIMIT;
            return hub_apply::reconnect_within(&bootstrap, &endpoint, limit).await;
        }
        bootstrap
            .status()
            .await
            .map_err(|error| error.kind().as_str().to_owned())
    })
    .await
}

/// Why `runtime_hub_connect` did not connect: the saved Hub cannot be used
/// without Editor (`{"reason": "reconnectInEditor", "status"}`), or the
/// reason string of `hub_connect`.
#[derive(Debug)]
enum RuntimeHubFailure {
    ReconnectInEditor(HubStatus),
    Failed(String),
}

impl Serialize for RuntimeHubFailure {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::ReconnectInEditor(status) => {
                serde_json::json!({"reason": "reconnectInEditor", "status": status})
                    .serialize(serializer)
            }
            Self::Failed(reason) => serializer.serialize_str(reason),
        }
    }
}

/// `runtime_hub_connect`: connects with the saved endpoint and the saved key
/// and never issues a key (`Bootstrapper::status`, not `reconnect`, which may
/// re-issue through the local-admin grant). The saved record and the
/// keyring are left as they are. An unconfigured Hub or a key Runtime cannot
/// renew (`notConfigured`, `authFailed`, `forbidden`, `needsPairing`) is
/// `reconnectInEditor`; an unreachable Hub or a tripped key is answered as
/// its status, like `hub_connect`, and may be retried.
#[tauri::command]
async fn runtime_hub_connect(
    mode: State<'_, AppMode>,
    state: State<'_, NativeHost>,
    alarm: State<'_, alarm::AlarmState>,
    gate: State<'_, alarm_gate::ProvisionalGateState>,
    server: State<'_, server::ServerHost>,
    operations: State<'_, operation::OperationState>,
) -> Result<HubStatus, app_mode::Guarded<RuntimeHubFailure>> {
    mode.require_runtime()?;
    let status = reconnect(&state, &alarm, &gate, None, |bootstrap| async move {
        bootstrap
            .status()
            .await
            .map_err(|error| error.kind().as_str().to_owned())
    })
    .await;
    // Runtime's Hub connection applies the saved record to the server's
    // reader and writer (PR-R3, PR-E1, §7.1 の 5, #516 owner); Runtime
    // issues no key for it.
    operation::apply_hub_record(&operations, &server, &state).await;
    let status =
        status.map_err(|reason| app_mode::Guarded::Inner(RuntimeHubFailure::Failed(reason)))?;
    match status {
        HubStatus::NotConfigured
        | HubStatus::AuthFailed
        | HubStatus::Forbidden
        | HubStatus::NeedsPairing => Err(app_mode::Guarded::Inner(
            RuntimeHubFailure::ReconnectInEditor(status),
        )),
        status => Ok(status),
    }
}

#[tauri::command]
async fn hub_disconnect(state: State<'_, NativeHost>) -> Result<(), String> {
    let mut active = state.active.lock().await;
    active.connected = false;
    stop_read(&state, &mut active).await;
    Ok(())
}

#[tauri::command]
fn hub_saved_endpoint(state: State<'_, NativeHost>) -> Result<Option<String>, String> {
    state
        .bootstrap
        .record()
        .map(|record| record.map(|record| record.endpoint))
        .map_err(|error| error.kind().as_str().to_owned())
}

#[tauri::command]
async fn hub_read_start<R: Runtime>(
    app: AppHandle<R>,
    mode: State<'_, AppMode>,
    state: State<'_, NativeHost>,
    project_json: String,
    subscription_id: String,
) -> Result<(), String> {
    mode.require_editor()?;
    let project = Project::from_json(&project_json).map_err(|_| "invalid_project".to_owned())?;
    start_read(app, &state, ReadStart::Direct(&project), subscription_id).await
}

/// `runtime_read_start`: the startup Project's read through this terminal's
/// scada-server (PR-R3, terminal connection design §3, §7.1 の 1・2): the
/// embedded core in process, or the shared server. It starts whether or not
/// this window reached the Hub; the frames say why there are no values
/// (`unreachable`, `hub_unreachable`, ...). Runtime never reads the Hub
/// directly.
#[tauri::command]
async fn runtime_read_start<R: Runtime>(
    app: AppHandle<R>,
    mode: State<'_, AppMode>,
    state: State<'_, NativeHost>,
    startup: State<'_, runtime::StartupProject>,
    subscription_id: String,
) -> Result<(), String> {
    mode.require_runtime()?;
    let project = startup.project()?;
    let opener = Arc::new(ServerValues(app.clone()));
    start_read(
        app,
        &state,
        ReadStart::Relay(project, opener),
        subscription_id,
    )
    .await
}

/// The values subscription of this terminal's server (`GET /api/v1/values`).
struct ServerValues<R: Runtime>(AppHandle<R>);

impl<R: Runtime> RelayOpen for ServerValues<R> {
    fn open(&self) -> RelayFuture<'_, Result<Box<dyn RelayStream>, String>> {
        Box::pin(async move {
            let server = self.0.state::<server::ServerHost>();
            let client = server.client().await.map_err(code)?;
            let values = client.values().await.map_err(code)?;
            Ok(Box::new(ServerValueStream(values)) as Box<dyn RelayStream>)
        })
    }
}

fn code(error: scada_server::ServerError) -> String {
    error.code.as_str().to_owned()
}

struct ServerValueStream(scada_server::TerminalValues);

impl RelayStream for ServerValueStream {
    fn want(&mut self, tags: Vec<String>) -> RelayFuture<'_, Result<(), String>> {
        Box::pin(async move {
            scada_server::ValueStream::want(&mut self.0, tags)
                .await
                .map_err(code)
        })
    }

    fn next(&mut self) -> RelayFuture<'_, Result<Option<RelayMessage>, String>> {
        Box::pin(async move {
            let message = scada_server::ValueStream::next_message(&mut self.0)
                .await
                .map_err(code)?;
            Ok(message.map(relay_message))
        })
    }
}

/// The server's frame in the runtime crate's form (it does not depend on
/// the server).
fn relay_message(message: scada_server::ValuesMessage) -> RelayMessage {
    use scada_server::ValuesMessage;
    match message {
        ValuesMessage::Snapshot(snapshot) => {
            let snapshot = *snapshot;
            RelayMessage::Snapshot(Box::new(RelaySnapshot {
                instance_id: snapshot.instance_id.to_string(),
                hub_id: snapshot.hub_id,
                hub_generation: snapshot.hub_generation,
                snapshot_seq: snapshot.snapshot_seq,
                part: snapshot.part,
                parts: snapshot.parts,
                link: serde_json::to_value(snapshot.link.state)
                    .ok()
                    .and_then(|state| state.as_str().map(str::to_owned))
                    .unwrap_or_else(|| "unknown".into()),
                connection: snapshot.connection,
                last_error: snapshot.last_error,
                catalog: snapshot
                    .catalog
                    .map(|catalog| banto_tagclient::CatalogSnapshot {
                        revision: catalog.revision,
                        run_id: catalog.run_id,
                        collection_mode: catalog.collection_mode,
                        tags: catalog.tags,
                    }),
                values: snapshot.values,
            }))
        }
        ValuesMessage::Values(change) => RelayMessage::Values(RelayValues {
            instance_id: change.instance_id.to_string(),
            hub_generation: change.hub_generation,
            snapshot_seq: change.snapshot_seq,
            values: change.values,
        }),
        ValuesMessage::Refused(refused) => RelayMessage::Refused {
            code: refused.code.as_str().to_owned(),
        },
    }
}

/// Starts the read subscription `subscription_id` as `start` says and
/// pumps its updates as `scada:read`.
async fn start_read<R: Runtime>(
    app: AppHandle<R>,
    state: &NativeHost,
    start: ReadStart<'_>,
    subscription_id: String,
) -> Result<(), String> {
    let mut active = state.active.lock().await;
    if !active.claim(&subscription_id) {
        return Err("subscription_retired".into());
    }
    stop_read(state, &mut active).await;
    let read = match start {
        ReadStart::Direct(project) => {
            if !active.connected {
                return Err("not_connected".into());
            }
            let client = state
                .bootstrap
                .rest_client()
                .map_err(|error| error.kind().as_str().to_owned())?
                .ok_or("not_configured")?;
            let mut read = ReadHost::new(project).map_err(|_| "invalid_read_plan")?;
            read.replace(project, Some(client))
                .await
                .map_err(|_| "read_start_failed")?;
            ReadOwner::Direct(read)
        }
        ReadStart::Relay(project, opener) => ReadOwner::Relay(
            RelayReadHost::start(project, opener).map_err(|_| "invalid_read_plan")?,
        ),
    };
    let mut receiver = read.state_watch();
    let frame = read.state();
    let mut stream = ReadDisplayStream::new(&frame);
    let update = stream.next(&frame).map_err(|_| "display_failed")?;
    app.emit(
        "scada:read",
        ReadPacket {
            subscription_id: subscription_id.clone(),
            update,
        },
    )
    .map_err(|_| "delivery_failed")?;
    let pump_id = subscription_id.clone();
    // The `watch` keeps only the latest frame: the gate puts the frame
    // without values between two Hubs here, where it is emitted (#516
    // owner), so old values are never followed directly by new ones.
    let mut gate = scada_runtime::HubSwitchGate::new(read.switch_frame(), &frame);
    let pump = tokio::spawn(async move {
        'pump: while receiver.changed().await.is_ok() {
            let latest = receiver.borrow_and_update().clone();
            for frame in gate.pass(latest) {
                let Ok(update) = stream.next(&frame) else {
                    break 'pump;
                };
                if app
                    .emit(
                        "scada:read",
                        ReadPacket {
                            subscription_id: pump_id.clone(),
                            update,
                        },
                    )
                    .is_err()
                {
                    break 'pump;
                }
            }
        }
    });
    state.read_revision.set(Some(read.state_watch()));
    active.owner = Some(subscription_id);
    active.read = Some(read);
    active.pump = Some(pump);
    Ok(())
}

#[tauri::command]
async fn hub_read_stop(
    state: State<'_, NativeHost>,
    subscription_id: String,
) -> Result<(), String> {
    let mut active = state.active.lock().await;
    if active.retire(&subscription_id) {
        stop_read(&state, &mut active).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::Active;

    #[test]
    fn retired_start_cannot_replace_a_newer_owner() {
        let mut active = Active::default();
        assert!(!active.retire("old"));
        active.owner = Some("new".into());
        assert!(!active.claim("old"));
        assert_eq!(active.owner.as_deref(), Some("new"));
        assert!(active.claim("new"));
    }
}

#[cfg(test)]
mod native_tests;

#[cfg(test)]
mod auth_tests;

#[cfg(test)]
mod automation_tests;
#[cfg(test)]
mod dataset_tests;
#[cfg(test)]
mod db_key_tests;

#[cfg(test)]
mod recording_tests;

#[cfg(test)]
mod history_tests;

#[cfg(test)]
mod control_tests;

#[cfg(test)]
mod project_tests;

#[cfg(test)]
mod mode_tests;

#[cfg(test)]
mod operation_tests;

#[cfg(test)]
mod server_tests;
#[cfg(test)]
mod settings_admin_tests;
#[cfg(test)]
mod tagout_tests;

/// The commands by mode (`command_list.rs`, also read by `build.rs`).
#[cfg(test)]
mod command_list {
    include!("../command_list.rs");
}

#[tauri::command]
async fn hub_catalog(
    mode: State<'_, AppMode>,
    state: State<'_, NativeHost>,
    project_json: String,
) -> Result<scada_runtime::CatalogView, String> {
    mode.require_editor()?;
    let project = Project::from_json(&project_json).map_err(|_| "invalid_project".to_owned())?;
    let active = state.active.lock().await;
    if !active.connected {
        return Err("not_connected".into());
    }
    let client = state
        .bootstrap
        .rest_client()
        .map_err(|error| error.kind().as_str().to_owned())?
        .ok_or("not_configured")?;
    drop(active);
    let mut catalog = CatalogHost::new(&project);
    catalog.replace(&project, Some(client));
    let request = catalog.request().ok_or("not_connected")?;
    catalog
        .accept(request.fetch().await)
        .map_err(|_| "catalog_failed".to_owned())?
        .ok_or("obsolete_catalog".to_owned())
}

/// Every command of the desktop host, registered once for the app and its
/// IPC tests, with the page hooks that stop the recording pumps of a page
/// that is gone, and the confirmation before the window closes.
fn commands<R: Runtime>(builder: tauri::Builder<R>) -> tauri::Builder<R> {
    builder
        .manage(recording::Pages::default())
        .manage(close::CloseGuard::default())
        .manage(dataset::DatasetExports::default())
        .manage(project::ProjectFileState::default())
        .manage(server_alarm_feed::ServerAlarmState::default())
        .manage(alarm_gate::ProvisionalGateState::default())
        .manage(server_alarm_session::ServerAlarmSessionState::default())
        .on_page_load(|webview, payload| {
            if payload.event() == PageLoadEvent::Started {
                recording::end_page(webview, webview.label());
                server_alarm_session::forget_page(webview.app_handle(), webview.label());
            }
        })
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. } => close::requested(window, api),
            WindowEvent::Destroyed => {
                recording::end_page(window, window.label());
                server_alarm_session::forget_page(window.app_handle(), window.label());
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            app_mode::app_mode,
            runtime::runtime_project,
            runtime::runtime_alarm_status,
            runtime_hub_connect,
            runtime_read_start,
            history::runtime_history_context,
            history::runtime_history_live_start,
            control::runtime_recording_context,
            hub_connect,
            hub_disconnect,
            hub_saved_endpoint,
            hub_read_start,
            hub_read_stop,
            hub_catalog,
            close::app_close_reply,
            operation::operation_write,
            operation_batch::operation_write_batch,
            operation_batch::operation_write_batch_cancel,
            operation::operation_view,
            operation::operation_history,
            operation::operation_key_status,
            operation::operation_key_register,
            operation::operation_key_delete,
            operation::operation_write_resume,
            operation::operation_min_interval_set,
            operation::operation_retention_set,
            operation::operation_record_size,
            server::server_status,
            hub_apply::server_hub_applied,
            hub_apply::server_hub_apply,
            hub_apply::hub_change_check,
            server::server_connection_get,
            server::server_connection_set,
            server::server_terminal_revoke,
            server::server_identity_preview,
            server::server_lan_set,
            server::server_browser_mode,
            server::server_lan_certificate_regenerate,
            server::server_browser_ca_export,
            server::server_browser_ca_regenerate,
            server::server_alarm_setting_get,
            server::server_alarm_server_save,
            server::server_alarm_server_remove,
            server::server_alarm_source_set,
            alarm_gate::server_alarm_source_revert,
            alarm_gate::server_alarm_gate_recheck,
            server::server_alarm_server_reapply,
            server::server_alarm_status,
            server::server_terminals,
            server::server_relay_records,
            discover::server_discover_start,
            discover::server_discover_list,
            discover::server_discover_stop,
            firewall::server_firewall_info,
            firewall::server_firewall_status,
            server::server_pairing_start,
            server::server_pairing_state,
            server::server_pairing_confirm,
            server::server_pairing_cancel,
            server::server_pairings,
            server::server_pairing_approve,
            server::server_pairing_refuse,
            tagout::tagout_list,
            tagout::tagout_history,
            personal_language::personal_language_get,
            personal_language::personal_language_set,
            tagout::tagout_place,
            tagout::tagout_remove,
            tagout::server_tagout_reconcile,
            tagout::server_tagout_restore,
            automation::server_automations,
            automation::server_automation_runs,
            automation::server_automation_batch,
            automation::server_automation_batches,
            automation::server_automation_batch_resend,
            automation::server_automation_batch_drop,
            automation::server_automation_batch_hold,
            automation::server_automation_batches_move,
            automation::server_automation_batch_sending_resume,
            automation::server_automation_stop,
            automation::server_automation_resume,
            automation::server_automation_cleanup_retry,
            dataset::server_datasets,
            dataset::server_dataset,
            dataset::server_dataset_page,
            dataset::server_dataset_export,
            dataset::server_dataset_export_rows,
            dataset::server_dataset_export_cancel,
            automation::server_automations_saved,
            automation::server_automations_apply,
            automation::server_automation_batch_try,
            db_key::server_db_key,
            db_key::server_db_key_register,
            db_key::server_db_key_delete,
            project::project_open,
            project::project_save,
            alarm::alarm_apply,
            alarm::alarm_snapshot,
            alarm::alarm_ack,
            alarm::alarm_buzzer_silence,
            server_alarm_feed::server_alarm_snapshot,
            server_alarm_feed::server_alarm_source,
            server_alarm_feed::server_alarm_history,
            server_alarm_feed::server_alarm_buzzer_silence,
            server_alarm_session::server_alarm_login,
            server_alarm_session::server_alarm_logout,
            server_alarm_session::server_alarm_session,
            server_alarm_session::server_alarm_ack,
            server_alarm_session::server_alarm_session_watch,
            server_alarm_session::server_alarm_session_unwatch,
            server_alarm_apply::server_alarm_definitions_status,
            server_alarm_apply::server_alarm_definitions_apply,
            server_alarm_apply::server_alarm_definitions_takeover,
            server_alarm_apply::server_alarm_translations_apply,
            alarm::alarm_history,
            alarm::alarm_settings_get,
            alarm::alarm_settings_set,
            alarm::alarm_sound_import,
            alarm::alarm_sound_reset,
            alarm::alarm_sound_test,
            auth::auth_status,
            auth::auth_phase,
            auth::auth_login,
            auth::auth_logout,
            auth::auth_resolve,
            auth::auth_change_password,
            auth::auth_transition_to_operational,
            auth::users_list,
            auth::users_create,
            auth::users_update,
            auth::users_reset_password,
            auth::users_delete,
            auth::auth_config_get,
            auth::auth_config_apply,
            history::history_context,
            history::history_query,
            history::history_cancel,
            history::history_live_start,
            history::history_live_stop,
            control::recording_context,
            control::recording_status,
            control::recording_initial_setup,
            control::recording_slot,
            control::recording_stop,
            control::recording_retention_preview,
            control::recording_retention_run,
            control::recording_resume,
            control::recording_reconfigure,
            control::recording_owner_rebind,
            recording::recording_workflow_reserve,
            recording::recording_workflow_resumption,
            recording::recording_workflow_lease,
            recording::recording_lease,
            recording::recording_admission,
            recording::recording_admission_inspection,
            recording::recording_observation,
            recording::recording_cancel,
            recording::recording_call_inspection,
            recording::recording_attach,
            recording::recording_control
        ])
}

fn main() {
    // The mode is decided first; a refused command line opens no window
    // (Runtime mode design §3).
    let cwd = std::env::current_dir().unwrap_or_default();
    let mode = match app_mode::parse_args(std::env::args_os().skip(1), &cwd) {
        Ok(mode) => mode,
        Err(error) => {
            app_mode::report_arg_error(&error);
            std::process::exit(2);
        }
    };
    // The single-instance plugin first (design §7). A second launch, whose
    // arguments were checked above, brings the first window forward and
    // exits inside `build`, before the setup below: it opens none of the
    // terminal's stores (settings, recording, auth, alarm - the alarm open
    // also recovers an interrupted switch) and reads no Project.
    let builder = tauri::Builder::default().plugin(tauri_plugin_single_instance::init(
        app_mode::on_second_instance,
    ));
    run_desktop(
        builder,
        mode,
        || Ok((local_bootstrap()?, scada_host::local_read_keys())),
        |auth| server::ServerHost::launch(local_data_dir(), auth.auth_host()),
    );
}

fn run_desktop(
    builder: tauri::Builder<tauri::Wry>,
    mode: AppMode,
    hub: impl FnOnce() -> Result<(Bootstrapper, Arc<dyn scada_host::KeyStore>), &'static str>
        + Send
        + 'static,
    launch: impl FnOnce(&AuthState) -> server::ServerHost + Send + 'static,
) {
    commands(builder)
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            // Only the one process of the terminal gets here (design §7).
            let (bootstrap, read_keys) =
                hub().map_err(|error| format!("SCADA settings store unavailable: {error}"))?;
            // The recording DB and the History host. A store that cannot be opened
            // does not stop the app (product-owner design §3).
            let recording_runtime = match (local_data_dir(), local_installation_id()) {
                (Ok(dir), Ok(deployment)) => RecordingRuntime::start(&dir, &deployment),
                _ => RecordingRuntime::unavailable(NO_DATA_DIR),
            };
            // A failed auth start does not stop the app either: reading and editing
            // still work, and each auth command reports why (host-gate design §6).
            // The auth and the recording registry share one gate, whose slot stays
            // empty until a recording runs (product-owner design §4).
            let empty = match recording_runtime.unavailable_reason() {
                Some(_) => STORE_UNAVAILABLE,
                None => NO_RECORDING_RUN,
            };
            let (auth, recording) = match local_data_dir() {
                Ok(dir) => tauri::async_runtime::block_on(AuthState::start(&dir, empty)),
                Err(_) => (
                    AuthState::unavailable(NO_DATA_DIR),
                    DesktopRecording::unavailable(NO_DATA_DIR),
                ),
            };
            let alarm = tauri::async_runtime::block_on(alarm::AlarmState::open(local_data_dir()));
            // host 1 of the scada-server, in both modes (S9b-2, design §3-3).
            app.manage(launch(&auth));
            server::start_events(app.handle().clone());
            // The LAN browse of the shared setting (段階 2 D2); the IPC tests
            // manage a fake one instead, never the real mDNS.
            app.manage(discover::DiscoveryHost::platform());
            // The firewall rules' information and read-only state (段階 2 D3);
            // the IPC tests manage a fake reader, never PowerShell.
            app.manage(firewall::FirewallHost::platform());
            app.manage(NativeHost {
                bootstrap: std::sync::Arc::new(bootstrap),
                read_keys,
                active: Mutex::new(Active::default()),
                alarm_operation: Mutex::new(()),
                exiting: AtomicBool::new(false),
                read_revision: Default::default(),
            });
            app.manage(auth);
            app.manage(alarm);
            app.manage(recording_runtime);
            app.manage(recording);
            #[cfg(feature = "committed-day")]
            day_schedule::start(app.handle());
            let mode = app.state::<AppMode>();
            // Runtime reads its Project once, here (design §6).
            let startup = runtime::StartupProject::load(&mode);
            if let Some(project) = startup.browser_project() {
                let assets = app.asset_resolver();
                if let (Some(js), Some(css)) = (
                    assets.get("browser/operator.js".into()),
                    assets.get("browser/operator.css".into()),
                ) {
                    if js.mime_type().contains("javascript") && css.mime_type().contains("text/css")
                    {
                        let revision = app.state::<NativeHost>().read_revision.clone();
                        tauri::async_runtime::block_on(
                            app.state::<server::ServerHost>().install_browser_view(
                                project.to_vec(),
                                js.bytes().to_vec(),
                                css.bytes().to_vec(),
                                revision,
                            ),
                        );
                    }
                }
            }
            app.manage(startup);
            app.manage(
                tauri::async_runtime::block_on(operation::OperationState::open(
                    local_data_dir(),
                    scada_host::local_write_key_store(),
                ))
                .with_db_keys(scada_host::local_db_key_store()),
            );
            // S9b-5b: the shared terminal's old write key deleted.
            tauri::async_runtime::block_on(operation::start_server_key(
                &app.state::<operation::OperationState>(),
                &app.state::<server::ServerHost>(),
            ));
            // PR-R3, PR-E1: the saved Hub record applied to the server, its
            // reader and its writer (the write key) from one copy, in both
            // modes (inside the runtime: its Hub watch starts there).
            tauri::async_runtime::block_on(operation::apply_hub_record(
                &app.state::<operation::OperationState>(),
                &app.state::<server::ServerHost>(),
                &app.state::<NativeHost>(),
            ));
            tauri::async_runtime::block_on(
                app.state::<server::ServerHost>()
                    .install_browser_operations(
                        &app.state::<runtime::StartupProject>(),
                        &app.state::<operation::OperationState>(),
                        &app.state::<AuthState>(),
                        &app.state::<NativeHost>(),
                    ),
            );
            app_mode::create_window(app, &mode)?;
            // #480 P6b-5a: held before its first resume when an alarm
            // server could judge beside it, then checked.
            alarm_gate::hold_at_launch(app.handle());
            alarm::start_events(app.handle().clone());
            alarm_gate::start(app.handle().clone());
            server_alarm_feed::start(app.handle().clone());
            server_alarm_session::start_expiry_watch(app.handle().clone());
            Ok(())
        })
        .manage(mode)
        .build(tauri::generate_context!())
        .expect("SCADA desktop failed")
        .run(on_exit());
}

/// The exit (product-owner design §6): the first exit request is held while
/// the recording is stopped (at most [`control::EXIT_LIMIT`]), then the app
/// exits. Requests meanwhile are held too; the one after it proceeds.
fn on_exit<R: Runtime>() -> impl FnMut(&AppHandle<R>, RunEvent) {
    const RUNNING: u8 = 0;
    const STOPPING: u8 = 1;
    const DONE: u8 = 2;
    let state = Arc::new(AtomicU8::new(RUNNING));
    move |app, event| {
        let RunEvent::ExitRequested { api, .. } = event else {
            return;
        };
        match state.compare_exchange(RUNNING, STOPPING, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => {
                api.prevent_exit();
                #[cfg(feature = "committed-day")]
                if let Some(worker) = app.try_state::<day_schedule::Worker>() {
                    worker.request_stop();
                }
                app.state::<close::CloseGuard>().begin_exit();
                app.state::<NativeHost>()
                    .exiting
                    .store(true, Ordering::SeqCst);
                let app = app.clone();
                let state = state.clone();
                tauri::async_runtime::spawn(async move {
                    #[cfg(feature = "committed-day")]
                    if let Some(worker) = app.try_state::<day_schedule::Worker>() {
                        worker.join().await;
                    }
                    control::exit(&app).await;
                    let host = app.state::<NativeHost>();
                    let _alarm_operation = host.alarm_operation.lock().await;
                    if let Ok(alarm) = app.state::<alarm::AlarmState>().get() {
                        let _ = alarm.stop().await;
                    }
                    app.state::<operation::OperationState>().close().await;
                    server_alarm_session::logout_on_exit(&app).await;
                    app.state::<server::ServerHost>().stop().await;
                    state.store(DONE, Ordering::SeqCst);
                    // A confirmed exit can leave the window open through cleanup.
                    // Let Wry release WebView2 before stopping its event loop.
                    // Destroying the last window requests exit again (now DONE).
                    #[cfg(windows)]
                    {
                        let windows = app.webview_windows();
                        if windows.len() == 1
                            && windows.values().any(|window| window.destroy().is_ok())
                        {
                            return;
                        }
                    }
                    app.exit(0);
                });
            }
            Err(STOPPING) => api.prevent_exit(),
            Err(_) => {}
        }
    }
}
