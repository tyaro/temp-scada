//! The recording control commands of the desktop host (product-owner design
//! §5): the management context, the inspection and the registry slot, the
//! first setup and start, the resume, the stopped reconfiguration, the
//! stop and the owner rebind; and the exit sequence (§6). Thin adapters
//! only: the behavior is `scada_host::recording_control`, tested there with
//! plain `cargo test`.
use crate::app_mode::{AppMode, Guarded};
use crate::auth::AuthState;
use crate::runtime::StartupProject;
use crate::NativeHost;
use banto_tagclient::RestClient;
use scada_host::recording_control::{self, ControlError};
use scada_host::recording_runtime::{ExitOutcome, RecordingRuntime};
use scada_host::{Bootstrapper, KeyStore};
use scada_model::Project;
use serde_json::Value;
use std::time::Duration;
use tauri::{AppHandle, Manager, Runtime, State};

fn project(project_json: &str) -> Result<Project, ControlError> {
    Project::from_json(project_json).map_err(|_| ControlError::Refused("invalid_project"))
}

/// The clients of one resolution and the recording that follows it, both
/// from one reading of the saved Hub: a reconnection saved between two
/// readings would give them different keys or Hubs. `None` without a saved
/// Hub or its key.
fn hub_clients(bootstrap: &Bootstrapper, keys: &dyn KeyStore) -> Option<(RestClient, RestClient)> {
    let saved = scada_host::AppliedHubRead::capture(bootstrap, keys)?;
    saved.rest_client().zip(saved.rest_client())
}

/// The RecordingManagementContext v1 of this host for the Project (Viewer).
#[tauri::command]
pub async fn recording_context(
    mode: State<'_, AppMode>,
    auth: State<'_, AuthState>,
    runtime: State<'_, RecordingRuntime>,
    project_json: String,
) -> Result<Value, Guarded<ControlError>> {
    mode.require_editor()?;
    let project = project(&project_json)?;
    Ok(recording_control::context(auth.get()?, &runtime, &project).await?)
}

/// `runtime_recording_context`: `recording_context` for the startup Project.
#[tauri::command]
pub async fn runtime_recording_context(
    mode: State<'_, AppMode>,
    startup: State<'_, StartupProject>,
    auth: State<'_, AuthState>,
    runtime: State<'_, RecordingRuntime>,
) -> Result<Value, Guarded<ControlError>> {
    mode.require_runtime()?;
    let project = startup
        .project()
        .map_err(|reason| Guarded::Inner(ControlError::Refused(reason)))?;
    Ok(recording_control::context(auth.get()?, &runtime, project).await?)
}

/// One RecordingInspectionResponse v1 for `request` (Viewer).
#[tauri::command]
pub async fn recording_status(
    auth: State<'_, AuthState>,
    runtime: State<'_, RecordingRuntime>,
    request: Value,
) -> Result<Value, ControlError> {
    recording_control::status(auth.get()?, &runtime, request).await
}

/// The first setup and start of the Project's recording plan (Admin). The
/// resolution and the recording each take a new client of the saved Hub;
/// neither is the read host's, and disconnecting the Hub does not stop the
/// recording (design §8-6).
#[tauri::command]
pub async fn recording_initial_setup(
    mode: State<'_, AppMode>,
    auth: State<'_, AuthState>,
    runtime: State<'_, RecordingRuntime>,
    native: State<'_, NativeHost>,
    project_json: String,
) -> Result<Value, Guarded<ControlError>> {
    mode.require_editor()?;
    let project = project(&project_json)?;
    let clients = hub_clients(&native.bootstrap, native.read_keys.as_ref());
    Ok(recording_control::initial_setup(auth.get()?, &runtime, &project, clients).await?)
}

/// Resume the plan the store has applied (Admin), after the registry's
/// apply or a restart: an installed root is handed off first, and the new
/// recording gets a new root. Like the first setup, the resolution and the
/// recording each take a new client of the saved Hub.
#[tauri::command]
pub async fn recording_resume(
    mode: State<'_, AppMode>,
    auth: State<'_, AuthState>,
    runtime: State<'_, RecordingRuntime>,
    native: State<'_, NativeHost>,
    project_json: String,
) -> Result<Value, Guarded<ControlError>> {
    mode.require_editor()?;
    let project = project(&project_json)?;
    let clients = hub_clients(&native.bootstrap, native.read_keys.as_ref());
    Ok(recording_control::resume(auth.get()?, &runtime, &project, clients).await?)
}

/// Apply the Project's recording plan while recording is stopped and no
/// root is installed (Admin). Never starts recording; the Hub is read only
/// when the plan's members need a new mapping.
#[tauri::command]
pub async fn recording_reconfigure(
    mode: State<'_, AppMode>,
    auth: State<'_, AuthState>,
    runtime: State<'_, RecordingRuntime>,
    native: State<'_, NativeHost>,
    project_json: String,
) -> Result<Value, Guarded<ControlError>> {
    mode.require_editor()?;
    let project = project(&project_json)?;
    let client = native.bootstrap.rest_client().ok().flatten();
    Ok(recording_control::reconfigure(auth.get()?, &runtime, &project, client).await?)
}

/// The registry slot (Viewer): `{"state": "installed", "generation",
/// "scope"}` or `{"state": "empty", "reason"}`.
#[tauri::command]
pub async fn recording_slot(
    auth: State<'_, AuthState>,
    runtime: State<'_, RecordingRuntime>,
) -> Result<Value, ControlError> {
    recording_control::slot(auth.get()?, &runtime).await
}

/// Stop the recording without changing the plan (Admin). An installed root
/// is handed off first; while it is unsettled the stop is `busy`.
#[tauri::command]
pub async fn recording_stop(
    mode: State<'_, AppMode>,
    auth: State<'_, AuthState>,
    runtime: State<'_, RecordingRuntime>,
) -> Result<Value, Guarded<ControlError>> {
    mode.require_editor()?;
    Ok(recording_control::stop(auth.get()?, &runtime).await?)
}

/// What a deletion of the records past the retention period would cover now
/// (Viewer), or the unfinished deletion to end first. Changes nothing.
#[tauri::command]
pub async fn recording_retention_preview(
    mode: State<'_, AppMode>,
    auth: State<'_, AuthState>,
    runtime: State<'_, RecordingRuntime>,
) -> Result<Value, Guarded<ControlError>> {
    mode.require_editor()?;
    Ok(recording_control::retention_preview(auth.get()?, &runtime).await?)
}

/// Delete what was confirmed on the preview (Admin). With `recording` that
/// recording is stopped first and resumed after, under one transition lock.
#[tauri::command]
pub async fn recording_retention_run(
    mode: State<'_, AppMode>,
    auth: State<'_, AuthState>,
    runtime: State<'_, RecordingRuntime>,
    native: State<'_, NativeHost>,
    request: Value,
    recording: Option<RetentionRecordingArgs>,
) -> Result<Value, Guarded<ControlError>> {
    mode.require_editor()?;
    let auth = auth.get()?;
    let Some(recording) = recording else {
        return Ok(recording_control::retention_run(auth, &runtime, request, None).await?);
    };
    let project = project(&recording.project_json)?;
    let recording = recording_control::RetentionRecording {
        session_id: &recording.session_id,
        project: &project,
        clients: &|| hub_clients(&native.bootstrap, native.read_keys.as_ref()),
    };
    Ok(recording_control::retention_run(auth, &runtime, request, Some(recording)).await?)
}

/// The recording [`recording_retention_run`] stops and resumes.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RetentionRecordingArgs {
    session_id: String,
    project_json: String,
}

/// Give the running recording a new root whose operations context is the
/// Project's current ID and revision (Admin, design §7.2). The recording is
/// not stopped; an unsettled root is `busy`.
#[tauri::command]
pub async fn recording_owner_rebind(
    mode: State<'_, AppMode>,
    auth: State<'_, AuthState>,
    runtime: State<'_, RecordingRuntime>,
    project_json: String,
) -> Result<Value, Guarded<ControlError>> {
    mode.require_editor()?;
    let project = project(&project_json)?;
    Ok(recording_control::owner_rebind(auth.get()?, &runtime, &project).await?)
}

/// How long the exit waits for the recording to stop (design §8-3). Past
/// it the process exits and the next start finds the session interrupted.
pub const EXIT_LIMIT: Duration = Duration::from_secs(10);

/// The exit sequence of `app` (design §6): stop new registry work, hand the
/// root off and stop and join the recording, within [`EXIT_LIMIT`]. A host
/// whose auth did not start never started a recording.
pub async fn exit<R: Runtime>(app: &AppHandle<R>) -> Option<ExitOutcome> {
    let auth = app.state::<AuthState>();
    let runtime = app.state::<RecordingRuntime>();
    let auth = auth.get().ok()?;
    Some(recording_control::exit(auth, &runtime, EXIT_LIMIT).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use banto_hub_bootstrap::state::memory::{MemoryKeyStore, MemoryState};
    use banto_hub_bootstrap::state::{BootstrapState, HubRecord};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    /// Counts the readings of the key.
    struct Counted(MemoryKeyStore, AtomicUsize);

    impl KeyStore for Counted {
        fn get(&self, account: &str) -> banto_hub_bootstrap::Result<Option<String>> {
            self.1.fetch_add(1, Ordering::SeqCst);
            self.0.get(account)
        }
        fn set(&self, account: &str, secret: &str) -> banto_hub_bootstrap::Result<()> {
            self.0.set(account, secret)
        }
        fn delete(&self, account: &str) -> banto_hub_bootstrap::Result<()> {
            self.0.delete(account)
        }
    }

    #[test]
    fn both_clients_come_from_one_reading_of_the_saved_hub() {
        let keys = Arc::new(Counted(MemoryKeyStore::new(), AtomicUsize::new(0)));
        let state = Arc::new(MemoryState::new());
        let bootstrap = Bootstrapper::new("temp-scada", "t", keys.clone(), state.clone());
        assert!(hub_clients(&bootstrap, keys.as_ref()).is_none());
        let record = HubRecord {
            endpoint: "http://127.0.0.1:1".to_owned(),
            installation_id: "t".to_owned(),
            keyring_account: "hub:t".to_owned(),
            ..HubRecord::default()
        };
        state.save(&record).unwrap();
        assert!(hub_clients(&bootstrap, keys.as_ref()).is_none());
        keys.set(&record.keyring_account, "bh_test_only").unwrap();
        keys.1.store(0, Ordering::SeqCst);
        assert!(hub_clients(&bootstrap, keys.as_ref()).is_some());
        assert_eq!(keys.1.load(Ordering::SeqCst), 1);
    }
}
