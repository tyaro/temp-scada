//! The Runtime window's own-language commands (#607 L4b-2). Thin adapters:
//! the behavior is `scada_host::personal_language`.
//!
//! `operator` is the person the window shows (`auth_resolve`'s
//! `operatorKey`) and `generation` that login (`loginGeneration`). They select
//! nobody: another person, or the same one logged in again, is refused, so a
//! late save never lands on a later login.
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
    generation: u64,
    change: Option<Option<DisplayLocale>>,
) -> Result<Option<DisplayLocale>, Guarded<ServerError>> {
    mode.require_runtime().map_err(Guarded::Mode)?;
    scada_host::personal_language::personal_language(
        auth.auth_host().as_deref(),
        server.client().await,
        operator,
        generation,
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
    generation: u64,
) -> Result<Option<DisplayLocale>, Guarded<ServerError>> {
    run(&mode, &server, &auth, &operator, generation, None).await
}

/// `locale` is `null` to follow the terminal's default again.
#[tauri::command]
pub async fn personal_language_set(
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    operator: String,
    generation: u64,
    locale: Option<DisplayLocale>,
) -> Result<Option<DisplayLocale>, Guarded<ServerError>> {
    run(&mode, &server, &auth, &operator, generation, Some(locale)).await
}
