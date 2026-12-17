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
//! - An Admin only ([`authorize_hub_change`], the same check as an explicit
//!   `hub_connect`): login-free in development / initial setup, a logged-in
//!   Admin in operation (access policy). Checked before any wait, and again
//!   with the auth's transition lock held until the change is done
//!   ([`HubAdmin::run`]), so a logout, a demotion or the move to operation is
//!   never between the check and the change. The second check is for the
//!   session of the first: another Admin there by then changes nothing.
//! - The application is logged with its time and endpoint
//!   (stderr, like the server's other notes); it is not in `operations.db`,
//!   whose rows are writes.
//! - `server_hub_applied` answers what the window shows: the endpoint applied
//!   to the server, the saved one, and the endpoint the write key was
//!   registered for (a key for another endpoint gives no writer after the
//!   application, `no_writer`). Never a key.

use crate::app_mode::AppMode;
use crate::auth::AuthState;
use crate::operation::{self, OperationState};
use crate::server::ServerHost;
use crate::NativeHost;
use scada_host::{Bootstrapper, HubStatus, UnreachableCause};
use serde::Serialize;
use std::time::Duration;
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

/// Whether the current session may change the Hub: what an explicit
/// `hub_connect` (which saves another endpoint, or issues the read key
/// again) and `server_hub_apply` ask first.
pub(crate) async fn authorize_hub_change(auth: &AuthState) -> Result<HubAdmin<'_>, String> {
    let permit = auth
        .get()
        .map_err(crate::alarm::refusal)?
        .authorize_hub_change()
        .await
        .map_err(operation::settings_refusal)?;
    Ok(HubAdmin { auth, permit })
}

/// The Admin who asked for a Hub change.
pub(crate) struct HubAdmin<'a> {
    auth: &'a AuthState,
    permit: scada_host::desktop_auth::HubPermit,
}

impl HubAdmin<'_> {
    /// What `hub_change_check` answers for `endpoint`.
    fn change_permit(&self, endpoint: &str) -> String {
        format!("{} {endpoint}", self.permit.stamp())
    }

    /// Run `change` while that Admin's session is still the current one
    /// (`auth_changed` when another took its place), with the transition
    /// lock held until it is done. The caller takes its own locks before.
    pub(crate) async fn run<T, F, Fut>(&self, change: F) -> Result<T, String>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<T, String>>,
    {
        self.auth
            .get()
            .map_err(crate::alarm::refusal)?
            .with_hub_change(&self.permit, change)
            .await
            .map_err(operation::settings_refusal)?
    }
}

/// Nothing answers at the endpoint: refused before anything is touched, so
/// the connection and the read there are go on.
pub(crate) const HUB_NO_ANSWER: &str = "hub_no_answer";

/// `hub_change_check`: whether an explicit `hub_connect` to `endpoint` would
/// start: the Admin, then whether the endpoint answers (`hub_no_answer`).
/// The window asks it with its read going on, which it ends only for a
/// change that starts. It changes nothing.
///
/// The answer is the `changePermit` of that `hub_connect`: the two commands
/// are one operation of one person, so the second goes on only for the
/// session, the phase and the endpoint of the first.
#[tauri::command]
pub async fn hub_change_check(
    mode: State<'_, AppMode>,
    auth: State<'_, AuthState>,
    endpoint: String,
) -> Result<String, String> {
    mode.require_editor()?;
    let admin = authorize_hub_change(&auth).await?;
    if !reachable(&endpoint).await {
        return Err(HUB_NO_ANSWER.to_owned());
    }
    Ok(admin.change_permit(&endpoint))
}

/// The checks of an explicit `hub_connect`, asked with no lock held: the
/// Admin, that `permit` is of the same session and endpoint (`auth_changed`
/// otherwise, or with none), then whether the endpoint answers.
pub(crate) async fn admit_connection<'a>(
    auth: &'a AuthState,
    permit: Option<&str>,
    endpoint: &str,
) -> Result<HubAdmin<'a>, String> {
    let admin = authorize_hub_change(auth).await?;
    if permit != Some(admin.change_permit(endpoint).as_str()) {
        return Err(operation::settings_refusal(
            scada_host::desktop_auth::SettingsRefusal::Changed,
        ));
    }
    if !reachable(endpoint).await {
        return Err(HUB_NO_ANSWER.to_owned());
    }
    Ok(admin)
}

/// How long the explicit connection may hold the transition lock: the Hub's
/// HTTP has no limit of its own, and a logout waits for the lock.
pub(crate) const HUB_CHANGE_LIMIT: Duration = Duration::from_secs(20);
/// How long the endpoint may take to accept a connection.
const REACH_LIMIT: Duration = Duration::from_secs(5);

const NO_ANSWER: HubStatus = HubStatus::Unreachable {
    cause: UnreachableCause::Transport,
};

/// Whether something accepts a connection at `endpoint`, asked with no lock
/// held: an address nobody answers is the usual long wait. An endpoint that
/// cannot be read is left to the bootstrap, which refuses it unsent.
async fn reachable(endpoint: &str) -> bool {
    let Ok(url) = tauri::Url::parse(endpoint) else {
        return true;
    };
    let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default()) else {
        return true;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    matches!(
        tokio::time::timeout(REACH_LIMIT, tokio::net::TcpStream::connect((host, port))).await,
        Ok(Ok(_))
    )
}

/// The explicit connection within `limit`. Past it the Hub counts as
/// unreachable: at most a key it issued and never answered with is left on
/// it, as after a lost connection. The key and the record saved here are of
/// one moment (no wait lies between the two).
pub(crate) async fn reconnect_within(
    bootstrap: &Bootstrapper,
    endpoint: &str,
    limit: Duration,
) -> Result<HubStatus, String> {
    match tokio::time::timeout(limit, bootstrap.reconnect(endpoint)).await {
        Ok(connection) => connection
            .map(|connection| connection.status)
            .map_err(|error| error.kind().as_str().to_owned()),
        Err(_) => Ok(NO_ANSWER),
    }
}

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

/// The view from one copy of the saved record: the endpoint shown, the
/// match with the applied copy and the stamp all come from `saved`, so the
/// stamp is always of what the window shows (#521 owner).
fn view_from(
    applied: Option<&scada_host::AppliedHubRead>,
    saved: Option<&scada_host::AppliedHubRead>,
    write_key_endpoint: Option<String>,
) -> HubApplyView {
    HubApplyView {
        applied_endpoint: applied.map(|applied| applied.endpoint().to_owned()),
        saved_endpoint: saved.map(|saved| saved.endpoint().to_owned()),
        write_key_endpoint,
        saved_matches_applied: matches!((applied, saved), (Some(a), Some(s)) if a.same_as(s)),
        saved_token: saved.map(|saved| saved.stamp(stamp_secret())),
    }
}

async fn view(server: &ServerHost, host: &NativeHost, operations: &OperationState) -> HubApplyView {
    // The saved record is read once; the applied copy is taken once.
    let saved = scada_host::AppliedHubRead::capture(&host.bootstrap, host.read_keys.as_ref());
    let applied = server.applied();
    view_from(
        applied.as_deref(),
        saved.as_ref(),
        operations.log().ok().and_then(|log| log.key_endpoint()),
    )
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
/// only, an Admin), and answers the view after it.
#[tauri::command]
pub async fn server_hub_apply(
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    host: State<'_, NativeHost>,
    operations: State<'_, OperationState>,
    auth: State<'_, AuthState>,
    saved_token: String,
) -> Result<HubApplyView, String> {
    mode.require_editor()?;
    let admin = authorize_hub_change(&auth).await?;
    apply_saved(&admin, &server, &host, &operations, &saved_token).await
}

/// The body of `server_hub_apply`: applies the saved record only while it
/// still has `saved_token`, the stamp the window showed. The stamp is
/// compared under the key lock, right after the record is taken (a Hub
/// tried meanwhile saves another record: `saved_hub_changed`, nothing
/// applied, the server keeps the Hub it had).
pub(crate) async fn apply_saved(
    admin: &HubAdmin<'_>,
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
    if !operation::apply_hub_record_checked(admin, operations, server, host, saved_token).await? {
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

#[cfg(test)]
mod tests {
    use super::*;
    use banto_hub_bootstrap::state::memory::{MemoryKeyStore, MemoryState};
    use std::sync::Arc;

    /// A copy of the record saved for `endpoint` with `key`, as `capture`
    /// takes it.
    fn copy_of(endpoint: &str, key: &str) -> scada_host::AppliedHubRead {
        use banto_hub_bootstrap::state::{BootstrapState, HubRecord, KeyStore};
        let keys = Arc::new(MemoryKeyStore::new());
        let state = Arc::new(MemoryState::new());
        let record = HubRecord {
            endpoint: endpoint.to_owned(),
            installation_id: "t".to_owned(),
            keyring_account: format!("hub:{endpoint}:t"),
            ..HubRecord::default()
        };
        keys.set(&record.keyring_account, key).unwrap();
        state.save(&record).unwrap();
        let bootstrap = Bootstrapper::new("temp-scada", "t", keys.clone(), state);
        scada_host::AppliedHubRead::capture(&bootstrap, keys.as_ref()).unwrap()
    }

    /// A Hub that accepts and never answers holds the transition lock for the
    /// limit only, and nothing is saved.
    #[tokio::test]
    async fn a_hub_that_never_answers_is_given_up() {
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", silent.local_addr().unwrap());
        let state = Arc::new(MemoryState::new());
        let bootstrap = Bootstrapper::new(
            "temp-scada",
            "t",
            Arc::new(MemoryKeyStore::new()),
            state.clone(),
        );
        assert!(reachable(&endpoint).await);
        let answer = tokio::time::timeout(
            Duration::from_secs(10),
            reconnect_within(&bootstrap, &endpoint, Duration::from_millis(200)),
        )
        .await
        .expect("given up within the limit");
        assert_eq!(answer, Ok(NO_ANSWER));
        assert!(bootstrap.record().unwrap().is_none());
        drop(silent);
        assert!(!reachable(&endpoint).await);
    }

    /// The shown endpoint, the match and the stamp are all made from the one
    /// saved copy: the stamp is the copy's, whatever else was saved (#521
    /// owner).
    #[test]
    fn the_view_is_made_from_one_saved_copy() {
        let applied = copy_of("http://a:1", "k1");
        let saved_b = copy_of("http://b:1", "k2");
        let view = view_from(Some(&applied), Some(&saved_b), None);
        assert_eq!(view.saved_endpoint.as_deref(), Some("http://b:1"));
        assert_eq!(view.saved_token, Some(saved_b.stamp(stamp_secret())));
        assert!(!view.saved_matches_applied);
        let same = copy_of("http://a:1", "k1");
        let view = view_from(Some(&applied), Some(&same), None);
        assert!(view.saved_matches_applied);
        assert_eq!(view.saved_token, Some(applied.stamp(stamp_secret())));
        // Another key for the same endpoint is a difference, with another stamp.
        let rekeyed = copy_of("http://a:1", "k3");
        let view = view_from(Some(&applied), Some(&rekeyed), None);
        assert!(!view.saved_matches_applied);
        assert_ne!(view.saved_token, Some(applied.stamp(stamp_secret())));
        assert_eq!(view_from(Some(&applied), None, None).saved_token, None);
    }
}
