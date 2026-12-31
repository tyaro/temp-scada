//! The commands of what was recorded in the Hub's database (S10b B5b,
//! batch-record-list design). Operations of the server's terminal, as the
//! automations are: `not_embedded` on a shared terminal, and not offered over
//! HTTP.
//!
//! - `server_datasets` / `server_dataset` / `server_dataset_page` (both
//!   windows): reading a list needs no permission, as the runs do not.
//! - `server_dataset_export` (both windows): writes a file of this computer
//!   where the user says; an Admin's in operation, login-free before it
//!   (`settings_admin`). One at a time in this process, from the dialog on.
//! - `server_dataset_export_rows` / `server_dataset_export_cancel` (both
//!   windows): how far it is, and stopping it. Only the answer of the export
//!   says whether it was stopped: the file may be about to be complete.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use scada_host::project_file::file_stem;
use scada_server::{
    DatasetCursor, DatasetError, DatasetExport, DatasetExported, DatasetList, DatasetPage,
    DatasetQuery, Datasets, ServerError,
};
use serde::Serialize;
#[cfg(test)]
use tauri::Manager;
use tauri::{Runtime, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

use crate::app_mode::Guarded;
use crate::auth::AuthState;
use crate::server::ServerHost;
use crate::settings_admin::SettingsAdmin;

/// Why a command gave nothing: `kind` for the list's own reasons, `code` or
/// the login's reason for the others.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum DatasetRefusal {
    Dataset(DatasetError),
    Server(Guarded<ServerError>),
    Other { kind: &'static str },
}

impl From<DatasetError> for DatasetRefusal {
    fn from(error: DatasetError) -> Self {
        Self::Dataset(error)
    }
}

impl From<ServerError> for DatasetRefusal {
    fn from(error: ServerError) -> Self {
        Self::Server(Guarded::Inner(error))
    }
}

impl From<Guarded<ServerError>> for DatasetRefusal {
    fn from(error: Guarded<ServerError>) -> Self {
        Self::Server(error)
    }
}

/// The file being written, if any.
#[derive(Default)]
pub struct DatasetExports(Mutex<Option<Arc<DatasetExport>>>);

impl DatasetExports {
    fn now(&self) -> std::sync::MutexGuard<'_, Option<Arc<DatasetExport>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn begin(&self) -> Option<Exporting<'_>> {
        let mut now = self.now();
        if now.is_some() {
            return None;
        }
        let export = Arc::new(DatasetExport::default());
        *now = Some(export.clone());
        Some(Exporting { of: self, export })
    }
}

/// Makes room for the next one however this one ends.
struct Exporting<'a> {
    of: &'a DatasetExports,
    export: Arc<DatasetExport>,
}

impl Drop for Exporting<'_> {
    fn drop(&mut self) {
        *self.of.now() = None;
    }
}

/// Where a test saves the list instead of the dialog's answer; `None` when
/// its user picks nothing.
#[cfg(test)]
pub(crate) struct FixtureList {
    pub file: Option<PathBuf>,
    /// What happens while the dialog is open.
    pub meanwhile: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

const TITLE: &str = "一覧を CSV に保存";

async fn pick_file<R: Runtime>(window: &WebviewWindow<R>, name: &str) -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(fixture) = window.try_state::<FixtureList>() {
        let meanwhile = fixture.meanwhile.lock().unwrap().take();
        if let Some(meanwhile) = meanwhile {
            // It waits for the login of its own.
            let done = tauri::async_runtime::spawn_blocking(meanwhile);
            done.await.unwrap();
        }
        return fixture.file.clone();
    }
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let date = chrono::Local::now().format("%Y%m%d-%H%M%S");
    window
        .dialog()
        .file()
        .set_parent(window)
        .set_title(TITLE)
        .set_file_name(format!("{}-{date}.csv", file_stem(name)))
        .add_filter("CSV", &["csv"])
        .save_file(move |path| {
            let _ = sender.send(path);
        });
    let picked = receiver.await.ok().flatten()?.into_path().ok()?;
    let path = as_csv(&picked);
    // The dialog asked about the picked name only.
    if path != picked
        && path.exists()
        && !crate::project::confirm_overwrite(window, &path, TITLE).await
    {
        return None;
    }
    Some(path)
}

fn as_csv(picked: &Path) -> PathBuf {
    match picked.extension() {
        Some(extension) if extension.eq_ignore_ascii_case("csv") => picked.into(),
        _ => {
            let mut name = picked.as_os_str().to_owned();
            name.push(".csv");
            name.into()
        }
    }
}

/// The lists the key of the Hub's database may read.
#[tauri::command]
pub async fn server_datasets(server: State<'_, ServerHost>) -> Result<Datasets, DatasetRefusal> {
    // The host is not held while the Hub is waited for.
    let names = server.with_core(|core| Ok(core.datasets())).await?;
    Ok(names.await?)
}

#[tauri::command]
pub async fn server_dataset(
    server: State<'_, ServerHost>,
    name: String,
) -> Result<DatasetList, DatasetRefusal> {
    let list = server.with_core(|core| Ok(core.dataset_list(name))).await?;
    Ok(list.await?)
}

#[tauri::command]
pub async fn server_dataset_page(
    server: State<'_, ServerHost>,
    query: DatasetQuery,
    cursor: Option<DatasetCursor>,
) -> Result<DatasetPage, DatasetRefusal> {
    let page = server
        .with_core(|core| Ok(core.dataset_page(query, cursor)))
        .await?;
    Ok(page.await?)
}

/// `None` when no file was picked.
#[tauri::command]
pub async fn server_dataset_export<R: Runtime>(
    window: WebviewWindow<R>,
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    exports: State<'_, DatasetExports>,
    query: DatasetQuery,
) -> Result<Option<DatasetExported>, DatasetRefusal> {
    // No dialog where nothing can come of it.
    server.with_core(|_| Ok(())).await?;
    let admin = SettingsAdmin::server(&auth).await?;
    let exporting = exports
        .begin()
        .ok_or(DatasetRefusal::Other { kind: "exporting" })?;
    let Some(path) = pick_file(&window, &query.name).await else {
        return Ok(None);
    };
    let progress = exporting.export.clone();
    // The dialog may have been open past that Admin's session: another one's
    // does not stand for it.
    let export = server
        .change_core(
            &admin,
            |core| Ok(core.export_dataset(query, path, progress)),
        )
        .await?;
    Ok(Some(export.await?))
}

/// The rows written so far; `None` when no file is being written.
#[tauri::command]
pub fn server_dataset_export_rows(exports: State<'_, DatasetExports>) -> Option<u64> {
    exports.now().as_ref().map(|export| export.rows())
}

/// The export answers `cancelled` when it was still in time.
#[tauri::command]
pub fn server_dataset_export_cancel(exports: State<'_, DatasetExports>) {
    if let Some(export) = exports.now().as_ref() {
        export.cancel();
    }
}

#[cfg(test)]
#[test]
fn the_file_is_a_csv() {
    for (picked, path) in [("a.csv", "a.csv"), ("a.CSV", "a.CSV"), ("a.b", "a.b.csv")] {
        assert_eq!(as_csv(Path::new(picked)), Path::new(path));
    }
}
