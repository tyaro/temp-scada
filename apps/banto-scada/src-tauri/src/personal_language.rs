//! The Runtime window's own-language commands (#607 L4b-2). Thin adapters:
//! the behavior is `scada_host::personal_language`.
//!
//! `operator` is the person the window shows (`auth_resolve`'s
//! `operatorKey`). It selects nobody: another person logged in now is
//! refused, so a late save never lands on the next user.
use scada_server::{DisplayLocale, ServerError};
use tauri::State;

use crate::app_mode::{AppMode, Guarded};
use crate::auth::AuthState;
use crate::server::ServerHost;

async fn run(
    mode: &AppMode,
    server: &ServerHost,
    auth: &AuthState,
    operator: &str,
    change: Option<Option<DisplayLocale>>,
) -> Result<Option<DisplayLocale>, Guarded<ServerError>> {
    mode.require_runtime().map_err(Guarded::Mode)?;
    scada_host::personal_language::personal_language(
        auth.auth_host().as_deref(),
        server.client().await,
        operator,
        change,
    )
    .await
    .map_err(Guarded::Inner)
}

#[tauri::command]
pub async fn personal_language_get(
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    operator: String,
) -> Result<Option<DisplayLocale>, Guarded<ServerError>> {
    run(&mode, &server, &auth, &operator, None).await
}

/// `locale` is `null` to follow the terminal's default again.
#[tauri::command]
pub async fn personal_language_set(
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    operator: String,
    locale: Option<DisplayLocale>,
) -> Result<Option<DisplayLocale>, Guarded<ServerError>> {
    run(&mode, &server, &auth, &operator, Some(locale)).await
}
