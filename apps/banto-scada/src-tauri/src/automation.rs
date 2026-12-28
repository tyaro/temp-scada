//! The commands of the server's automations (S10b A3, server-automation
//! design §4 の 13, §5). All are operations of the server's terminal:
//! `not_embedded` on a shared terminal, and not offered over HTTP.
//!
//! - `server_automations` / `server_automation_runs` (both windows): reading
//!   needs no permission.
//! - `server_automation_stop` / `server_automation_resume` /
//!   `server_automation_cleanup_retry` (both windows): an Admin's in
//!   operation, login-free before it (`settings_admin`).
//! - `server_automation_batches` (both windows): the kept batch records to
//!   decide about; reading needs no permission.
//! - `server_automation_batch_resend` / `_drop` / `_hold`,
//!   `server_automation_batches_move` and
//!   `server_automation_batch_sending_resume` (both windows; S10b B4-5): what an
//!   Admin, as above, decides about them. The name is kept with the batches.
//! - `server_automations_saved` / `server_automations_apply` (Editor only):
//!   the automations of the **saved** Project the webview names by `fileId`,
//!   read here again for the apply; a file that is not the one the screen
//!   showed (`projectDigest`) is refused, and so is an apply over another
//!   revision than the one it showed (`revision`) or for another Hub
//!   (`hubId`). An Admin's as above, whose name is
//!   kept with the definition. The Hub is asked for its catalog with neither
//!   the host's lock nor the auth's transition lock held; the file and the
//!   applied revision are checked again before the definition is stored.
//! - `server_automation_batch_try` (Editor only): reads the tags of one batch
//!   record of the saved Project once and compares its DB Command (S10b
//!   B4-2). Nothing is written, but the PLC is read and the key of the DB
//!   Commands used: an Admin's as above.

use std::io::Read;
use std::path::Path;
use std::time::Duration;

use scada_host::alarm_project::{file_hash, project_document};
use scada_host::project_file::FILE_LIMIT;
use scada_model::Project;
use scada_server::{
    AutomationApplyError, AutomationBatch, AutomationStatus, AutomationsApplied, BatchTrial,
    BatchesMoved, QueuedBatches, ResendConfirmed, ResumeConfirmed, RunRecord, SameDestination,
    ServerError, StoppedAutomation,
};
use serde::Serialize;
use serde_json::Value;
use tauri::State;
use tokio::sync::Semaphore;

use crate::app_mode::{AppMode, Guarded};
use crate::auth::AuthState;
use crate::project::ProjectFileState;
use crate::server::ServerHost;
use crate::settings_admin::SettingsAdmin;

/// The most runs a window lists.
const RUNS_SHOWN: u32 = 200;
/// How long the disk is waited for the saved file (it may be on a share that
/// does not answer). Checking what was read is not counted: the first check
/// of the process builds the schema, which takes seconds on a slow machine.
pub(crate) const FILE_WAIT: Duration = Duration::from_secs(5);
/// The reads of saved files at one time, those given up included.
static FILE_READS: Semaphore = Semaphore::const_new(4);
/// The saved files held at one time, from before the read to the end of the
/// check. A turn is waited for without a limit: who has one gives it back
/// after [`FILE_WAIT`] and a check at the longest, so a wait says nothing
/// about the disk.
static FILES_HELD: Semaphore = Semaphore::const_new(4);

/// The automations of the saved Project, as the apply screen shows them.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedAutomations {
    pub project_id: String,
    /// The SHA-256 of the file.
    pub project_digest: String,
    /// The Project's `automations`; an empty array without any.
    pub automations: Value,
}

/// Why the saved file gives nothing to apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SavedRefusal {
    /// The `fileId` names no file of this process.
    UnknownFile,
    /// The saved file is not a readable Project.
    InvalidProject,
    /// The saved file is not the one the screen showed.
    ProjectChanged,
    /// The file could not be read within [`FILE_WAIT`].
    NotRead,
}

/// The answer of `server_automations_saved`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SavedAnswer {
    Saved { saved: SavedAutomations },
    Refused { reason: SavedRefusal },
}

/// The answer of `server_automations_apply`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ApplyAnswer {
    Applied {
        applied: AutomationsApplied,
    },
    /// The file gives nothing to apply; nothing was stored.
    Refused {
        reason: SavedRefusal,
    },
    /// The server refused it; nothing was stored.
    Rejected {
        error: AutomationApplyError,
    },
}

/// The answer of `server_automation_batch_try`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum BatchTryAnswer {
    Tried { trial: BatchTrial },
    Refused { reason: SavedRefusal },
    Rejected { error: AutomationApplyError },
}

/// One trial at a time: each reads up to 256 tags of the PLC.
pub(crate) static BATCH_TRIALS: Semaphore = Semaphore::const_new(1);

/// All of `from`; `None` over `limit`, of which no more than one byte is read.
fn read_within(from: impl Read, limit: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    from.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

fn read_file(path: &Path) -> Option<Vec<u8>> {
    let file = std::fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > FILE_LIMIT {
        return None;
    }
    // It can grow after the length was asked.
    let bytes = read_within(file, FILE_LIMIT)?;
    #[cfg(test)]
    crate::automation_tests::file_was_read(path);
    Some(bytes)
}

/// What the saved file holds: its document as JSON text, and what is shown
/// of it.
fn check_saved(path: &Path, bytes: &[u8]) -> Option<(String, SavedAutomations)> {
    #[cfg(test)]
    crate::automation_tests::file_is_checked(path);
    let text = project_document(path, bytes).ok()?.to_string();
    let project = Project::from_json(&text).ok()?;
    let automations = project.as_value().get("automations").cloned();
    let saved = SavedAutomations {
        project_id: project.id().to_owned(),
        project_digest: file_hash(bytes),
        automations: automations.unwrap_or_else(|| Value::Array(Vec::new())),
    };
    Some((text, saved))
}

/// Waits for the disk, so it is never asked with a lock held.
async fn saved_of(
    files: &ProjectFileState,
    file_id: u64,
) -> Result<(String, SavedAutomations), SavedRefusal> {
    let path = files.0.path(file_id).ok_or(SavedRefusal::UnknownFile)?;
    let held = FILES_HELD
        .acquire()
        .await
        .map_err(|_| SavedRefusal::NotRead)?;
    let of = path.clone();
    let read = async {
        let turn = FILE_READS.acquire().await.ok()?;
        tauri::async_runtime::spawn_blocking(move || {
            let _turn = turn;
            read_file(&of)
        })
        .await
        .ok()?
    };
    let bytes = tokio::time::timeout(FILE_WAIT, read)
        .await
        .map_err(|_| SavedRefusal::NotRead)?
        .ok_or(SavedRefusal::InvalidProject)?;
    let check = tauri::async_runtime::spawn_blocking(move || {
        let _held = held;
        let bytes = bytes;
        check_saved(&path, &bytes)
    });
    check
        .await
        .ok()
        .flatten()
        .ok_or(SavedRefusal::InvalidProject)
}

#[cfg(test)]
#[test]
fn a_file_that_grew_over_the_limit_is_not_read_whole() {
    let mut from = std::io::Cursor::new([0; 9]);
    assert_eq!(read_within(&mut from, 4), None);
    assert_eq!(from.position(), 5);
    assert_eq!(read_within(&[1; 4][..], 4), Some(vec![1; 4]));
}

#[tauri::command]
pub async fn server_automations(
    server: State<'_, ServerHost>,
) -> Result<AutomationStatus, ServerError> {
    server
        .with_core(scada_server::ServerCore::automation_status)
        .await
}

/// The newest runs, at most `limit` (capped at [`RUNS_SHOWN`]).
#[tauri::command]
pub async fn server_automation_runs(
    server: State<'_, ServerHost>,
    limit: u32,
) -> Result<Vec<RunRecord>, ServerError> {
    server
        .with_core(|core| core.automation_runs(limit.min(RUNS_SHOWN)))
        .await
}

/// What the run's batch record sent, or was about to; `None` when it made no
/// record or is not kept any more. As open as the runs are.
#[tauri::command]
pub async fn server_automation_batch(
    server: State<'_, ServerHost>,
    run_id: String,
) -> Result<Option<AutomationBatch>, ServerError> {
    server
        .with_core(|core| core.automation_batch_shown(&run_id))
        .await
}

#[tauri::command]
pub async fn server_automation_batches(
    server: State<'_, ServerHost>,
) -> Result<QueuedBatches, ServerError> {
    server
        .with_core(scada_server::ServerCore::queued_automation_batches)
        .await
}

#[tauri::command]
pub async fn server_automation_batch_resend(
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    run_id: String,
    confirmed: ResendConfirmed,
) -> Result<(), Guarded<ServerError>> {
    let admin = SettingsAdmin::server(&auth).await?;
    let user = admin.tag_user().name();
    server
        .change_core(&admin, |core| {
            core.resend_automation_batch(&run_id, &confirmed, user)
        })
        .await
}

/// `changes` is the batch's as the screen showed it.
#[tauri::command]
pub async fn server_automation_batch_drop(
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    run_id: String,
    changes: u32,
) -> Result<(), Guarded<ServerError>> {
    let admin = SettingsAdmin::server(&auth).await?;
    let user = admin.tag_user().name();
    server
        .change_core(&admin, |core| {
            core.drop_automation_batch(&run_id, changes, user)
        })
        .await
}

/// `changes` as of [`server_automation_batch_drop`].
#[tauri::command]
pub async fn server_automation_batch_hold(
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    run_id: String,
    changes: u32,
) -> Result<(), Guarded<ServerError>> {
    let admin = SettingsAdmin::server(&auth).await?;
    let user = admin.tag_user().name();
    server
        .change_core(&admin, |core| {
            core.hold_automation_batch(&run_id, changes, user)
        })
        .await
}

#[tauri::command]
pub async fn server_automation_batches_move(
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    same: SameDestination,
) -> Result<BatchesMoved, Guarded<ServerError>> {
    let admin = SettingsAdmin::server(&auth).await?;
    let user = admin.tag_user().name();
    server
        .change_core(&admin, |core| core.move_automation_batches(&same, user))
        .await
}

/// `stop_id` is the stop's the screen showed.
#[tauri::command]
pub async fn server_automation_batch_sending_resume(
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    stop_id: String,
) -> Result<(), Guarded<ServerError>> {
    let admin = SettingsAdmin::server(&auth).await?;
    let user = admin.tag_user().name();
    server
        .change_core(&admin, |core| core.resume_batch_sending(&stop_id, user))
        .await
}

#[tauri::command]
pub async fn server_automation_stop(
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    automation_id: String,
) -> Result<StoppedAutomation, Guarded<ServerError>> {
    let admin = SettingsAdmin::server(&auth).await?;
    let user = admin.tag_user().name();
    server
        .change_core(&admin, |core| core.stop_automation(&automation_id, user))
        .await
}

/// `false` when it was not stopped. `confirmed` is the definition and the
/// stops the screen showed.
#[tauri::command]
pub async fn server_automation_resume(
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    automation_id: String,
    confirmed: ResumeConfirmed,
) -> Result<bool, Guarded<ServerError>> {
    let admin = SettingsAdmin::server(&auth).await?;
    server
        .change_core(&admin, |core| {
            core.resume_automation(&automation_id, &confirmed)
        })
        .await
}

/// `run_id` is the execution's the screen showed.
#[tauri::command]
pub async fn server_automation_cleanup_retry(
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    request_tag: String,
    run_id: String,
) -> Result<(), Guarded<ServerError>> {
    let admin = SettingsAdmin::server(&auth).await?;
    server
        .change_core(&admin, |core| {
            core.retry_automation_cleanup(&request_tag, &run_id)
        })
        .await
}

#[tauri::command]
pub async fn server_automations_saved(
    mode: State<'_, AppMode>,
    files: State<'_, ProjectFileState>,
    file_id: u64,
) -> Result<SavedAnswer, Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    Ok(match saved_of(&files, file_id).await {
        Ok((_, saved)) => SavedAnswer::Saved { saved },
        Err(reason) => SavedAnswer::Refused { reason },
    })
}

/// `project_digest` is the file's the screen showed the automation of.
///
/// The file and the Admin's session are checked once it is this trial's turn,
/// so that nothing is read for a session or a Project of before the wait, and
/// the session again before the answer.
#[tauri::command]
pub async fn server_automation_batch_try(
    mode: State<'_, AppMode>,
    files: State<'_, ProjectFileState>,
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    file_id: u64,
    project_digest: String,
    automation_id: String,
) -> Result<BatchTryAnswer, Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let admin = SettingsAdmin::server(&auth).await?;
    let _turn = BATCH_TRIALS.acquire().await;
    let text = match saved_of(&files, file_id).await {
        Ok((text, saved)) if saved.project_digest == project_digest => text,
        Ok(_) => {
            return Ok(BatchTryAnswer::Refused {
                reason: SavedRefusal::ProjectChanged,
            })
        }
        Err(reason) => return Ok(BatchTryAnswer::Refused { reason }),
    };
    let trying = server
        .change_core(&admin, |core| {
            Ok(core.try_automation_batch(text, automation_id))
        })
        .await?;
    let answer = match trying.await {
        Ok(trial) => BatchTryAnswer::Tried { trial },
        Err(error) => BatchTryAnswer::Rejected { error },
    };
    admin.hold(async { Ok(answer) }).await
}

/// `revision` is the applied one the screen showed, 0 without any: the user
/// confirmed the difference from it. `hub_id` is the Hub the user confirmed.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn server_automations_apply(
    mode: State<'_, AppMode>,
    files: State<'_, ProjectFileState>,
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    file_id: u64,
    project_digest: String,
    revision: u64,
    hub_id: String,
) -> Result<ApplyAnswer, Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let admin = SettingsAdmin::server(&auth).await?;
    let text = match saved_of(&files, file_id).await {
        Ok((text, saved)) if saved.project_digest == project_digest => text,
        Ok(_) => {
            return Ok(ApplyAnswer::Refused {
                reason: SavedRefusal::ProjectChanged,
            })
        }
        Err(reason) => return Ok(ApplyAnswer::Refused { reason }),
    };
    let shown = project_digest.clone();
    let preparing = server
        .with_core(|core| Ok(core.prepare_automations(text, project_digest)))
        .await
        .map_err(Guarded::Inner)?;
    let prepared = match preparing.await {
        Ok(prepared) => prepared,
        Err(error) => return Ok(ApplyAnswer::Rejected { error }),
    };
    if prepared.replaces() != revision {
        return Ok(ApplyAnswer::Rejected {
            error: AutomationApplyError::Superseded {
                revision: prepared.replaces(),
            },
        });
    }
    if let Err(error) = prepared.confirm_hub(&hub_id) {
        return Ok(ApplyAnswer::Rejected { error });
    }
    // Saved again while the Hub was asked: not what is saved now. The file
    // is read before the locks (a stop waits for them too); under them only
    // whether this app saves it or did since then, and no save starts until
    // the definition is stored.
    let saves = files.0.saves(file_id);
    let refusal = match saved_of(&files, file_id).await {
        Ok((_, saved)) if saved.project_digest == shown => None,
        Ok(_) => Some(SavedRefusal::ProjectChanged),
        Err(reason) => Some(reason),
    };
    if let Some(reason) = refusal {
        return Ok(ApplyAnswer::Refused { reason });
    }
    let user = admin.tag_user().name();
    server
        .change_core(&admin, |core| {
            let stored = files
                .0
                .if_unsaved(file_id, saves, || core.store_automations(prepared, user));
            Ok(match stored {
                Some(Ok(applied)) => ApplyAnswer::Applied { applied },
                Some(Err(error)) => ApplyAnswer::Rejected { error },
                None => ApplyAnswer::Refused {
                    reason: SavedRefusal::ProjectChanged,
                },
            })
        })
        .await
}
