use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{ErrorCode, ServerError};
use crate::ids::ServiceId;

/// File name of the service identity inside the profile directory.
pub const SERVICE_FILE: &str = "service.json";
const SERVICE_TMP_FILE: &str = "service.json.tmp";
const FORMAT_VERSION: u64 = 1;

/// The default profile directory: `%LOCALAPPDATA%\temp-scada\server`
/// (design §3-11; S9b only embeds the core, so it lives with the terminal user).
pub fn default_profile_dir() -> Result<PathBuf, ServerError> {
    let base = std::env::var_os("LOCALAPPDATA")
        .ok_or_else(|| ServerError::new(ErrorCode::StorageFailed, "LOCALAPPDATA is not set"))?;
    Ok(PathBuf::from(base).join("temp-scada").join("server"))
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ServiceFile {
    format_version: u64,
    service_id: ServiceId,
}

/// The server's profile directory and the identity stored in it.
///
/// Open it only while holding the profile's exclusion (`ServerCore::start`
/// does both in order).
#[derive(Debug, Clone)]
pub struct ServerProfile {
    dir: PathBuf,
    service_id: ServiceId,
}

impl ServerProfile {
    /// Opens the profile in `dir`, creating the directory and the
    /// `serviceId` on first use. A service file that cannot be read is
    /// reported as [`ErrorCode::ProfileCorrupt`] and never overwritten.
    pub fn open(dir: &Path) -> Result<Self, ServerError> {
        fs::create_dir_all(dir)
            .map_err(|e| ServerError::storage("cannot create the profile directory", e))?;
        let path = dir.join(SERVICE_FILE);
        let service_id = match fs::read(&path) {
            Ok(bytes) => parse_service_file(&bytes, &path)?,
            Err(e) if e.kind() == ErrorKind::NotFound => create_service_file(dir, &path)?,
            Err(e) => return Err(ServerError::storage("cannot read the service file", e)),
        };
        Ok(Self {
            dir: dir.to_path_buf(),
            service_id,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn service_id(&self) -> ServiceId {
        self.service_id
    }
}

fn parse_service_file(bytes: &[u8], path: &Path) -> Result<ServiceId, ServerError> {
    let corrupt = |detail: String| {
        ServerError::new(
            ErrorCode::ProfileCorrupt,
            format!("{} cannot be read: {detail}", path.display()),
        )
    };
    let file: ServiceFile = serde_json::from_slice(bytes).map_err(|e| corrupt(e.to_string()))?;
    if file.format_version != FORMAT_VERSION {
        return Err(corrupt(format!(
            "unsupported format version {}",
            file.format_version
        )));
    }
    if file.service_id.as_uuid().get_version_num() != 7 {
        return Err(corrupt("serviceId is not a UUID v7".into()));
    }
    Ok(file.service_id)
}

/// Writes a new identity to a temporary file and moves it into place, so a
/// crash never leaves a half-written service file behind.
fn create_service_file(dir: &Path, path: &Path) -> Result<ServiceId, ServerError> {
    let service_id = ServiceId::generate();
    let body = serde_json::to_vec_pretty(&ServiceFile {
        format_version: FORMAT_VERSION,
        service_id,
    })
    .map_err(|e| ServerError::storage("cannot encode the service file", e))?;
    write_atomically(dir, SERVICE_TMP_FILE, path, &body)
        .map_err(|e| ServerError::storage("cannot write the service file", e))?;
    Ok(service_id)
}

/// Writes `body` to `dir/tmp_name` and moves it onto `path`, so a crash never
/// leaves a half-written profile file behind.
pub(crate) fn write_atomically(
    dir: &Path,
    tmp_name: &str,
    path: &Path,
    body: &[u8],
) -> std::io::Result<()> {
    let tmp = dir.join(tmp_name);
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&tmp)?;
    finish_atomically(dir, &tmp, path, file, body)
}

/// [`write_atomically`] for a file holding a secret (the LAN certificate's
/// private key, #496 Codex): on Unix the temporary file is created readable
/// and writable by its owner only (0600) before the secret is written, and
/// the rename keeps that mode. A temporary file left by a crash is removed
/// first, since opening it again would keep its old mode.
///
/// On Windows the file inherits the ACL of the profile directory (the
/// user's `%LOCALAPPDATA%`, readable by that user and administrators); the
/// directory's ACL for a service account is the S12b issue (design §7).
pub(crate) fn write_private_atomically(
    dir: &Path,
    tmp_name: &str,
    path: &Path,
    body: &[u8],
) -> std::io::Result<()> {
    let tmp = dir.join(tmp_name);
    match fs::remove_file(&tmp) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(&tmp)?;
    finish_atomically(dir, &tmp, path, file, body)
}

fn finish_atomically(
    dir: &Path,
    tmp: &Path,
    path: &Path,
    mut file: File,
    body: &[u8],
) -> std::io::Result<()> {
    file.write_all(body)?;
    file.sync_all()?;
    drop(file);
    fs::rename(tmp, path)?;
    // Persist the rename itself where the platform allows opening a dir.
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}
