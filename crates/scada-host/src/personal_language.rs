//! The display language of the person logged in on this desktop
//! (project-localization §4, #607 L4b-2). It changes the display only.
//!
//! - A local account: Banto's `ui_settings` of the auth DB, owned by
//!   `users.id`, so another account that reuses the name reads nothing.
//! - The shared identity: the store of the server (issuer and subject), the
//!   one the browser terminals use. A shared terminal asks with the proof of
//!   its login, which the server checks again; it names no person.
//! - Nobody logged in, the login-free mode included: refused.
use banto_admin_services::ui_settings::UiSettingsOwner;
use scada_server::{DisplayLocale, ErrorCode, ServerError, TerminalClient};

use crate::auth::DesktopSession;
use crate::auth_phase::AuthHost;
use crate::tagout_access::operator_key;

const KEY: &str = "scada.display-locale";

/// Reads the person's language, after storing `change` when given (`None`
/// inside: the person follows the terminal again). `expected` is the
/// [`operator_key`] of the person the window shows and `generation` that
/// login's slot generation: another person, or the same one logged in again,
/// is refused and nothing is read or stored.
pub async fn personal_language(
    auth: Option<&AuthHost>,
    server: Result<TerminalClient, ServerError>,
    expected: &str,
    generation: u64,
    change: Option<Option<DisplayLocale>>,
) -> Result<Option<DisplayLocale>, ServerError> {
    let auth = auth.ok_or_else(unavailable)?.auth();
    // In order: a save that passed the check below ends before a later login
    // reads or saves, so it never lands on what that login chose.
    let _turn = auth.language.lock().await;
    let current = auth.current().await.map_err(|_| unavailable())?;
    let (session, seq) = match current {
        Some(current) => (Some(current.session), current.seq),
        None => (None, 0),
    };
    if operator_key(session.as_ref()) != expected {
        return Err(changed());
    }
    // From here on every step is bound to `session`, not to the slot: a
    // login that changes meanwhile is never read or written.
    match session {
        Some(DesktopSession::Shared(_) | DesktopSession::Account(_)) if seq != generation => {
            Err(changed())
        }
        Some(DesktopSession::Shared(shared)) => shared.language(server, change).await,
        Some(DesktopSession::Account(account)) => {
            let owner = UiSettingsOwner::Account(account.id);
            let settings = auth.settings();
            match change {
                Some(Some(locale)) => settings
                    .ui_put(&owner, KEY, locale.as_str(), None)
                    .await
                    .map(drop),
                Some(None) => settings.ui_delete(&owner, KEY, None).await.map(drop),
                None => Ok(()),
            }
            .map_err(storage)?;
            let stored = settings.ui_get(&owner, KEY).await.map_err(storage)?;
            Ok(stored.value.as_deref().and_then(DisplayLocale::parse))
        }
        Some(DesktopSession::AuthDisabledLocal(_)) | None => Err(ServerError::new(
            ErrorCode::AlarmPermissionDenied,
            "a personal language needs a logged-in user",
        )),
    }
}

fn changed() -> ServerError {
    ServerError::new(
        ErrorCode::AlarmSessionExpired,
        "the login is not the one the window showed; nothing was changed",
    )
}

fn unavailable() -> ServerError {
    ServerError::new(ErrorCode::AuthUnavailable, "the user could not be checked")
}

fn storage(error: impl std::fmt::Display) -> ServerError {
    ServerError::new(
        ErrorCode::StorageFailed,
        format!("personal language: {error}"),
    )
}
