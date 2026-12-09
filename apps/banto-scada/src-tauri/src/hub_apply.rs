//! Editor's explicit application of the saved Hub record to operation
//! (PR-E2, terminal connection design §7.1 の 5「E2 で決めたこと」).
//!
//! Editor's `hub_connect` only tries a Hub and saves its record; the server
//! keeps reading and writing with the record applied before (PR-R3, PR-E1).
//! `server_hub_apply` applies the saved record to the server the same way
//! the start and Runtime's Hub connection do ([`operation::apply_hub_record`]:
//! the key lock, the writer off, the reader swapped, the writer given), so
//! the shared terminals' reads and writes move to the saved Hub.
//!
//! - Editor only. In Runtime `runtime_hub_connect` already applies the saved
//!   record (it is its one Hub operation), and Runtime has no Hub setting to
//!   save another record with: a second way would only apply the same record.
//! - A terminal that runs no server (a shared terminal, or a server that did
//!   not launch) answers `no_server`; nothing is applied.
//! - No saved record answers `no_saved_hub`, an unreadable one
//!   `saved_hub_unreadable`; nothing is applied (the server keeps the Hub
//!   applied before instead of losing its reader).
//! - No permission is checked (local editing stays login-free, the 2026-10-18
//!   postponement). The application is logged with its time and endpoint
//!   (stderr, like the server's other notes); it is not in `operations.db`,
//!   whose rows are writes.
//! - `server_hub_applied` answers what the window shows: the endpoint applied
//!   to the server, the saved one, and the endpoint the write key was
//!   registered for (a key for another endpoint gives no writer after the
//!   application, `no_writer`). Never a key.

use crate::app_mode::AppMode;
use crate::operation::{self, OperationState};
use crate::server::ServerHost;
use crate::NativeHost;
use serde::Serialize;
use tauri::State;

/// The terminal runs no server (a shared terminal, or none launched).
pub(crate) const NO_SERVER: &str = "no_server";
/// No Hub record is saved on this computer.
pub(crate) const NO_SAVED_HUB: &str = "no_saved_hub";
/// The saved Hub record could not be read.
pub(crate) const SAVED_HUB_UNREADABLE: &str = "saved_hub_unreadable";
/// The saved record is not the one the window showed (a Hub was tried
/// since); nothing is applied (#521 Codex).
pub(crate) const SAVED_HUB_CHANGED: &str = "saved_hub_changed";

/// The secret of the saved record's stamps: random per process, never
/// leaving it (see [`scada_host::AppliedHubRead::stamp`]).
pub(crate) fn stamp_secret() -> &'static std::hash::RandomState {
    static SECRET: std::sync::OnceLock<std::hash::RandomState> = std::sync::OnceLock::new();
    SECRET.get_or_init(std::hash::RandomState::new)
}

/// The applied and the saved Hub of the server's terminal. Endpoints and
/// whether they match; never a key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubApplyView {
    /// The endpoint the server reads and writes with now; `None` when no
    /// record was applied.
    applied_endpoint: Option<String>,
    /// The endpoint of the saved record; `None` when none is saved.
    saved_endpoint: Option<String>,
    /// The endpoint the registered write key is for; `None` when no key is
    /// registered or the record is not open.
    write_key_endpoint: Option<String>,
    /// Whether the saved record (endpoint and read key) is the copy the
    /// server uses. The key is compared here and never returned: a key
    /// issued again for the same endpoint is a difference too.
    saved_matches_applied: bool,
    /// An opaque stamp of the saved record (endpoint and read key), `None`
    /// with none saved. `server_hub_apply` takes it back and applies only
    /// while the saved record still has it (#521 Codex). Never the key.
    saved_token: Option<String>,
}

async fn view(server: &ServerHost, host: &NativeHost, operations: &OperationState) -> HubApplyView {
    HubApplyView {
        applied_endpoint: server
            .applied()
            .map(|applied| applied.endpoint().to_owned()),
        saved_endpoint: host
            .bootstrap
            .record()
            .ok()
            .flatten()
            .map(|record| record.endpoint),
        write_key_endpoint: operations.log().ok().and_then(|log| log.key_endpoint()),
        saved_matches_applied: server
            .applied()
            .is_some_and(|applied| applied.matches_saved(&host.bootstrap, host.read_keys.as_ref())),
        saved_token: scada_host::AppliedHubRead::capture(&host.bootstrap, host.read_keys.as_ref())
            .map(|saved| saved.stamp(stamp_secret())),
    }
}

/// `server_hub_applied`: the applied and the saved Hub (Editor only).
#[tauri::command]
pub async fn server_hub_applied(
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    host: State<'_, NativeHost>,
    operations: State<'_, OperationState>,
) -> Result<HubApplyView, String> {
    mode.require_editor()?;
    if !server.runs_server().await {
        return Err(NO_SERVER.to_owned());
    }
    Ok(view(&server, &host, &operations).await)
}

/// `server_hub_apply`: applies the saved Hub record to the server (Editor
/// only), and answers the view after it.
#[tauri::command]
pub async fn server_hub_apply(
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    host: State<'_, NativeHost>,
    operations: State<'_, OperationState>,
    saved_token: String,
) -> Result<HubApplyView, String> {
    mode.require_editor()?;
    apply_saved(&server, &host, &operations, &saved_token).await
}

/// The body of `server_hub_apply`: applies the saved record only while it
/// still has `saved_token`, the stamp the window showed. The stamp is
/// compared under the key lock, right after the record is taken (a Hub
/// tried meanwhile saves another record: `saved_hub_changed`, nothing
/// applied, the server keeps the Hub it had).
pub(crate) async fn apply_saved(
    server: &ServerHost,
    host: &NativeHost,
    operations: &OperationState,
    saved_token: &str,
) -> Result<HubApplyView, String> {
    if !server.runs_server().await {
        return Err(NO_SERVER.to_owned());
    }
    let saved = match host.bootstrap.record() {
        Ok(Some(record)) => record.endpoint,
        Ok(None) => return Err(NO_SAVED_HUB.to_owned()),
        Err(_) => return Err(SAVED_HUB_UNREADABLE.to_owned()),
    };
    if !operation::apply_hub_record_checked(operations, server, host, Some(saved_token), async {})
        .await
    {
        return Err(SAVED_HUB_CHANGED.to_owned());
    }
    let after = view(server, host, operations).await;
    eprintln!(
        "[banto-scada] Editor applied the saved Hub record to the server at {} ms: {}",
        operation::now_ms(),
        after.applied_endpoint.as_deref().unwrap_or(&saved)
    );
    Ok(after)
}
