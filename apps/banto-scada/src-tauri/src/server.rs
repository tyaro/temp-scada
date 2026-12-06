//! host 1 of the scada-server (S9b-2, scada-server core design §3-3, §3-4,
//! §3-12): the embedded core is launched once at start in both modes, from
//! the terminal's connection setting, and stopped at exit.
//!
//! - `server_status` (both windows): the terminal's view of its server, for
//!   the Runtime bar and the status window.
//! - `server_connection_get` / `server_connection_set` (Editor only): the
//!   stored setting. A saved setting takes effect at the next start; the
//!   running terminal never switches (design §3-4).
use scada_server::{
    load_connection_setting, save_connection_setting, ConnectionSetting, EmbeddedHost, HostPaths,
    NoServiceHost, ServerError, TerminalServerStatus,
};
use serde::Serialize;
use std::path::PathBuf;
use tauri::State;
use tokio::sync::RwLock;

use crate::app_mode::{AppMode, Guarded};

/// The launched host, or why it could not be placed (no data directory).
pub struct ServerHost {
    terminal_dir: Option<PathBuf>,
    host: RwLock<Option<EmbeddedHost>>,
    unavailable: Option<&'static str>,
}

impl ServerHost {
    /// Launches host 1 from the terminal's data directory. Never fails: an
    /// outcome that is not a running server is reported by `server_status`.
    pub fn launch(terminal_dir: Result<PathBuf, &'static str>) -> Self {
        match terminal_dir {
            Ok(dir) => {
                let paths = HostPaths {
                    profile_dir: dir.join("server"),
                    terminal_dir: dir.clone(),
                };
                Self {
                    host: RwLock::new(Some(EmbeddedHost::launch(&paths, &NoServiceHost))),
                    terminal_dir: Some(dir),
                    unavailable: None,
                }
            }
            Err(reason) => Self {
                terminal_dir: None,
                host: RwLock::new(None),
                unavailable: Some(reason),
            },
        }
    }

    /// Stops the embedded core (at exit), after the commands in flight.
    pub async fn stop(&self) {
        if let Some(host) = self.host.write().await.as_mut() {
            host.stop();
        }
    }

    fn dir(&self) -> Result<&PathBuf, String> {
        self.terminal_dir.as_ref().ok_or_else(|| {
            self.unavailable
                .unwrap_or("no app data directory")
                .to_owned()
        })
    }
}

#[tauri::command]
pub async fn server_status(server: State<'_, ServerHost>) -> Result<TerminalServerStatus, String> {
    match server.host.read().await.as_ref() {
        Some(host) => Ok(host.status().await),
        None => Err(server.dir().err().unwrap_or_default()),
    }
}

/// The stored setting, or why it cannot be read.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionSettingView {
    #[serde(skip_serializing_if = "Option::is_none")]
    setting: Option<ConnectionSetting>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<ServerError>,
}

#[tauri::command]
pub fn server_connection_get(
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
) -> Result<ConnectionSettingView, String> {
    mode.require_editor()?;
    let dir = server.dir()?;
    Ok(match load_connection_setting(dir) {
        Ok(setting) => ConnectionSettingView {
            setting: Some(setting),
            error: None,
        },
        Err(error) => ConnectionSettingView {
            setting: None,
            error: Some(error),
        },
    })
}

#[tauri::command]
pub fn server_connection_set(
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    setting: ConnectionSetting,
) -> Result<(), Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let dir = server.dir().map_err(|reason| {
        Guarded::Inner(ServerError::new(
            scada_server::ErrorCode::StorageFailed,
            reason,
        ))
    })?;
    save_connection_setting(dir, &setting).map_err(Guarded::Inner)
}
