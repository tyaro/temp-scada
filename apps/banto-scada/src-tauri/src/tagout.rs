//! The terminal's tag-out commands (#315 T1b2, equipment tag-out §6, §10).
//! The host asks its server (the embedded core or the shared server with
//! this terminal's key, [`ServerHost::client`]) outside the host's lock.
//!
//! - `tagout_list` / `tagout_history` (both windows): reading needs no
//!   permission (§6 「一覧」). The answer is the server's.
//! - `tagout_place` / `tagout_remove` (Runtime only): the Editor's preview
//!   places simulated tags and never touches the server (§8). Placing
//!   resolves the equipment's code and its write targets from the host's
//!   applied Project, never from the webview (2026-12-07 owner): another
//!   Project is `project_changed`, an equipment not in it
//!   `unknown_equipment`. Removing names the tag as listed, so a tag of an
//!   equipment no longer in the Project can be removed.
//! - `server_tagout_reconcile` (Editor only): records that the tags were
//!   reconciled with the site, an operation of the server's terminal
//!   (`not_embedded` on a shared terminal).
//! - `server_tagout_restore` (Editor only): the restore entry (#490 owner,
//!   T2). The profile is restored (or about to be) from a backup: the
//!   server writes its restore marker and answers `tag_unknown` to every
//!   write, across restarts, until `server_tagout_reconcile`. An operation
//!   of the server's terminal (`not_embedded` on a shared terminal).
//!
//! The last two are an Admin's in operation, login-free before it
//! (`settings_admin`); the reconciliation records the Admin's name.
//! Placing and removing ask, in operation, a logged-in user holding the
//! equipment operation permission (tagout-operator-identity §3, PR 3b),
//! checked by [`scada_host::tagout_access::change_tag`]: in this host for
//! the server's terminal, here and in the server for a shared terminal.
//! `operator` is the user the tag dialog showed when it opened
//! (`auth_resolve`'s `operatorKey`): another user admitted now is refused
//! `alarm_session_expired` (tagout-operator-identity §7).
//!
//! A placement or removal that ends `unreachable` may still have been
//! recorded: the window reads the list again before it says the tag holds
//! or not (#489 owner).
use scada_host::operation_write::{reason, tag_targets};
use scada_host::tagout_access::{change_tag, TagChange};
use scada_server::{
    EquipmentTag, ErrorCode, PlaceTag, RemoveTag, ServerError, TagEvent, TagList, TagoutState,
};
use serde::Deserialize;
use tauri::State;

use crate::app_mode::{AppMode, Guarded};
use crate::auth::AuthState;
use crate::runtime::StartupProject;
use crate::server::ServerHost;
use crate::settings_admin::SettingsAdmin;

/// `tagout_place`: the equipment of the applied Project and the reason.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TagoutPlaceRequest {
    pub project_id: String,
    pub project_digest: String,
    pub equipment_id: String,
    pub reason: String,
}

#[tauri::command]
pub async fn tagout_list(server: State<'_, ServerHost>) -> Result<TagList, ServerError> {
    server.client().await?.tags().await
}

#[tauri::command]
pub async fn tagout_history(
    server: State<'_, ServerHost>,
    limit: u32,
) -> Result<Vec<TagEvent>, ServerError> {
    server.client().await?.tag_history(limit).await
}

#[tauri::command]
pub async fn tagout_place(
    mode: State<'_, AppMode>,
    startup: State<'_, StartupProject>,
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    request: TagoutPlaceRequest,
    operator: String,
) -> Result<EquipmentTag, Guarded<ServerError>> {
    mode.require_runtime().map_err(Guarded::Mode)?;
    let place = place_request(&startup, request).map_err(Guarded::Inner)?;
    let client = server.client().await.map_err(Guarded::Inner)?;
    change_tag(
        auth.auth_host().as_deref(),
        &client,
        TagChange::Place(place),
        &operator,
    )
    .await
    .map_err(Guarded::Inner)
}

#[tauri::command]
pub async fn tagout_remove(
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    request: RemoveTag,
    operator: String,
) -> Result<EquipmentTag, Guarded<ServerError>> {
    mode.require_runtime().map_err(Guarded::Mode)?;
    let client = server.client().await.map_err(Guarded::Inner)?;
    change_tag(
        auth.auth_host().as_deref(),
        &client,
        TagChange::Remove(request),
        &operator,
    )
    .await
    .map_err(Guarded::Inner)
}

#[tauri::command]
pub async fn server_tagout_reconcile(
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    note: String,
) -> Result<(), Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let admin = SettingsAdmin::server(&auth).await?;
    server.reconcile(&admin, &note).await
}

#[tauri::command]
pub async fn server_tagout_restore(
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
) -> Result<TagoutState, Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let admin = SettingsAdmin::server(&auth).await?;
    server.mark_restore(&admin).await
}

/// The placement the server records: the equipment's code and targets as
/// the applied Project resolves them.
pub(crate) fn place_request(
    startup: &StartupProject,
    request: TagoutPlaceRequest,
) -> Result<PlaceTag, ServerError> {
    let applied = startup.applied().ok_or_else(|| {
        ServerError::new(
            ErrorCode::ProjectChanged,
            "no Project is applied on this terminal",
        )
    })?;
    let resolved = tag_targets(
        &applied,
        &request.project_id,
        &request.project_digest,
        &request.equipment_id,
    )
    .map_err(|code| match code {
        reason::UNKNOWN_EQUIPMENT => ServerError::new(
            ErrorCode::UnknownEquipment,
            format!(
                "{} is not an equipment of the applied Project",
                request.equipment_id
            ),
        ),
        _ => ServerError::new(
            ErrorCode::ProjectChanged,
            "the request names another Project than the applied one",
        ),
    })?;
    Ok(PlaceTag {
        project_id: request.project_id,
        project_digest: request.project_digest,
        equipment_id: request.equipment_id,
        equipment_code: resolved.equipment_code,
        targets: resolved.targets,
        reason: request.reason,
    })
}
