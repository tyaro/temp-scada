//! Native settings and protected read credential for the embedded SCADA host.
//! Neither the Project nor the UI receives an API key.
pub mod alarm_buzzer;
pub mod alarm_db;
pub mod alarm_project;
pub mod alarm_runtime;
pub mod alarm_service;
pub mod alarm_terminal;
pub mod auth;
pub mod auth_phase;
#[cfg(feature = "committed-day")]
pub mod committed_day;
pub mod db_key;
pub mod desktop_auth;
pub mod desktop_recording;
mod durable;
pub mod live_trend;
pub mod operation_db;
pub mod operation_key;
pub mod operation_write;
pub mod personal_language;
pub mod project_file;
pub mod recording_control;
pub mod recording_epoch;
pub mod recording_gate;
pub mod recording_runtime;
pub mod shared_identity;
pub mod tagout_access;
mod user_admin;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The user-management and auth-settings wire shapes (Banto's), for the
/// Tauri commands that return them.
pub use banto_admin_services::settings::AuthSettings;
pub use banto_admin_services::users::UserSummary;
use banto_hub_bootstrap::{BootstrapState, Error, ErrorKind, HubRecord};
pub use banto_hub_bootstrap::{
    Bootstrapper, CredentialIdentity, HubStatus, KeyStore, UnreachableCause,
};
pub use user_admin::UserEntry;

pub const DEFAULT_HUB_ENDPOINT: &str = "http://127.0.0.1:8722";

/// The app data dir of the embedded host: the Hub read record, the
/// installation ID, and the auth phase, auth DB and recording epoch
/// (host-gate design §2, §6, §7).
pub fn local_data_dir() -> Result<PathBuf, &'static str> {
    Ok(
        PathBuf::from(std::env::var("LOCALAPPDATA").map_err(|_| "no app data directory")?)
            .join("temp-scada"),
    )
}

pub fn local_bootstrap() -> Result<Bootstrapper, &'static str> {
    let root = local_data_dir()?;
    let id = installation_id(&root)?;
    Ok(Bootstrapper::new(
        "temp-scada",
        id,
        local_read_keys(),
        Arc::new(FileState(root.join("hub-read.json"))),
    ))
}

/// The keyring of the Hub read key that [`local_bootstrap`] uses: the
/// server's reader copies the key from it when it is given
/// ([`AppliedHubRead::capture`]).
pub fn local_read_keys() -> Arc<dyn KeyStore> {
    Arc::new(WindowsKeys)
}

/// The saved Hub read record and its key, copied at the moment they are
/// applied to the server's reader (PR-R3, terminal connection design §7.1
/// の 5, #516 owner). Every client is made from this copy, never from the
/// saved record read again: trying another Hub in Editor, which saves a
/// new record, does not change where the server reads until the record is
/// applied again (Runtime's Hub connection or the next start).
pub struct AppliedHubRead {
    endpoint: String,
    /// The read key copied with the record; `None` when it was missing or
    /// invalid. Compared by [`Self::matches_saved`], never returned.
    key: Option<String>,
    frozen: Bootstrapper,
}

impl AppliedHubRead {
    /// The saved record of `bootstrap` and the key `keys` holds for it now;
    /// `None` with no record. A record whose key is missing still applies:
    /// its clients are `None`, as `Bootstrapper::rest_client` answers.
    pub fn capture(bootstrap: &Bootstrapper, keys: &dyn KeyStore) -> Option<Self> {
        use banto_hub_bootstrap::state::memory::{MemoryKeyStore, MemoryState};
        let record = bootstrap.record().ok().flatten()?;
        let frozen_keys = MemoryKeyStore::new();
        let key = keys.get(&record.keyring_account).ok().flatten();
        if let Some(key) = &key {
            frozen_keys.set(&record.keyring_account, key).ok()?;
        }
        let state = MemoryState::new();
        state.save(&record).ok()?;
        Some(Self {
            endpoint: record.endpoint,
            key,
            // The same construction as `local_bootstrap` (plain HTTP, no
            // pin): only `rest_client` is called on it.
            frozen: Bootstrapper::new(
                "temp-scada",
                "applied",
                Arc::new(frozen_keys),
                Arc::new(state),
            ),
        })
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// Whether the saved record of `bootstrap` and the key `keys` holds for
    /// it now are the copy: the same endpoint and the same read key (both
    /// missing counts as the same, a key given later or changed does not).
    /// `false` with no readable record. The key is compared here only.
    pub fn matches_saved(&self, bootstrap: &Bootstrapper, keys: &dyn KeyStore) -> bool {
        let Some(record) = bootstrap.record().ok().flatten() else {
            return false;
        };
        record.endpoint == self.endpoint
            && keys.get(&record.keyring_account).ok().flatten() == self.key
    }

    /// Whether `other` (a copy taken from the saved record) is this copy:
    /// the same endpoint and read key. The key is compared here only.
    /// Unlike [`Self::matches_saved`] it reads nothing, so a view can be made
    /// from one saved copy (#521 owner).
    pub fn same_as(&self, other: &AppliedHubRead) -> bool {
        self.endpoint == other.endpoint && self.key == other.key
    }

    /// An opaque stamp of the copy (endpoint and key), for telling whether
    /// a record is the one that was shown (PR-E2, #521 Codex). It is two
    /// SipHash values keyed by `secret` (random per process, never leaving
    /// it), so the stamp reveals neither the key nor anything to guess it
    /// from outside; it only compares equal for the same endpoint and key.
    pub fn stamp(&self, secret: &std::hash::RandomState) -> String {
        use std::hash::{BuildHasher, Hash, Hasher};
        let mut out = String::new();
        for salt in [0u8, 1u8] {
            let mut hasher = secret.build_hasher();
            salt.hash(&mut hasher);
            self.endpoint.hash(&mut hasher);
            self.key.hash(&mut hasher);
            out.push_str(&format!("{:016x}", hasher.finish()));
        }
        out
    }

    /// A new client of the copied endpoint and key.
    pub fn rest_client(&self) -> Option<banto_tagclient::RestClient> {
        self.frozen.rest_client().ok().flatten()
    }
}

/// The installation ID of this host (`installation-id` in the app data dir),
/// created on first use. The recording store records it as its deployment.
pub fn local_installation_id() -> Result<String, &'static str> {
    installation_id(&local_data_dir()?)
}

fn installation_id(root: &Path) -> Result<String, &'static str> {
    let path = root.join("installation-id");
    match fs::read_to_string(&path) {
        Ok(id) => {
            return uuid::Uuid::parse_str(id.trim())
                .map(|id| id.to_string())
                .map_err(|_| "invalid installation id");
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err("cannot read installation id"),
    }
    fs::create_dir_all(root).map_err(|_| "cannot create settings directory")?;
    let id = uuid::Uuid::new_v4().to_string();
    fs::write(&path, &id).map_err(|_| "cannot save installation id")?;
    Ok(id)
}

struct FileState(PathBuf);

impl BootstrapState for FileState {
    fn load(&self) -> banto_hub_bootstrap::Result<Option<HubRecord>> {
        match fs::read(&self.0) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|_| Error::new(ErrorKind::State)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(Error::new(ErrorKind::State)),
        }
    }

    fn save(&self, record: &HubRecord) -> banto_hub_bootstrap::Result<()> {
        let bytes = serde_json::to_vec(record).map_err(|_| Error::new(ErrorKind::State))?;
        let parent = self
            .0
            .parent()
            .ok_or_else(|| Error::new(ErrorKind::State))?;
        fs::create_dir_all(parent).map_err(|_| Error::new(ErrorKind::State))?;
        fs::write(&self.0, bytes).map_err(|_| Error::new(ErrorKind::State))
    }

    fn clear(&self) -> banto_hub_bootstrap::Result<()> {
        match fs::remove_file(&self.0) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(Error::new(ErrorKind::State)),
        }
    }
}

/// The keyring of the write key (operation design §7): its own service,
/// one entry per registration (`<installation id>/<entry id>`).
pub fn local_write_key_store() -> Result<Arc<dyn operation_key::WriteKeyStore>, &'static str> {
    keyring_of(operation_key::WRITE_KEY_SERVICE)
}

/// The keyring of the key of the Hub's DB Commands ([`db_key`]).
pub fn local_db_key_store() -> Result<Arc<dyn operation_key::WriteKeyStore>, &'static str> {
    keyring_of(db_key::DB_KEY_SERVICE)
}

fn keyring_of(
    service: &'static str,
) -> Result<Arc<dyn operation_key::WriteKeyStore>, &'static str> {
    let installation = local_installation_id()?;
    Ok(Arc::new(WindowsWriteKey {
        service,
        installation,
    }))
}

struct WindowsWriteKey {
    #[cfg_attr(not(windows), allow(dead_code))]
    service: &'static str,
    /// Read only on Windows; elsewhere the store refuses every call.
    #[cfg_attr(not(windows), allow(dead_code))]
    installation: String,
}

#[cfg(windows)]
impl WindowsWriteKey {
    fn entry(&self, id: &str) -> Result<keyring::Entry, operation_key::KeyError> {
        keyring::Entry::new(self.service, &format!("{}/{id}", self.installation))
            .map_err(|_| operation_key::KeyError::KeyStore)
    }
}

#[cfg(windows)]
impl operation_key::WriteKeyStore for WindowsWriteKey {
    fn get(&self, id: &str) -> Result<Option<String>, operation_key::KeyError> {
        match self.entry(id)?.get_password() {
            Ok(key) => Ok(Some(key)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(operation_key::KeyError::KeyStore),
        }
    }

    fn set(&self, id: &str, secret: &str) -> Result<(), operation_key::KeyError> {
        self.entry(id)?
            .set_password(secret)
            .map_err(|_| operation_key::KeyError::KeyStore)
    }

    fn delete(&self, id: &str) -> Result<(), operation_key::KeyError> {
        match self.entry(id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(operation_key::KeyError::KeyStore),
        }
    }
}

#[cfg(not(windows))]
impl operation_key::WriteKeyStore for WindowsWriteKey {
    fn get(&self, _: &str) -> Result<Option<String>, operation_key::KeyError> {
        Err(operation_key::KeyError::KeyStore)
    }
    fn set(&self, _: &str, _: &str) -> Result<(), operation_key::KeyError> {
        Err(operation_key::KeyError::KeyStore)
    }
    fn delete(&self, _: &str) -> Result<(), operation_key::KeyError> {
        Err(operation_key::KeyError::KeyStore)
    }
}

struct WindowsKeys;

#[cfg(windows)]
impl KeyStore for WindowsKeys {
    fn get(&self, account: &str) -> banto_hub_bootstrap::Result<Option<String>> {
        let entry = keyring::Entry::new("temp-scada-hub-read", account)
            .map_err(|_| Error::new(ErrorKind::KeyStore))?;
        match entry.get_password() {
            Ok(key) => Ok(Some(key)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(Error::new(ErrorKind::KeyStore)),
        }
    }

    fn set(&self, account: &str, secret: &str) -> banto_hub_bootstrap::Result<()> {
        keyring::Entry::new("temp-scada-hub-read", account)
            .and_then(|entry| entry.set_password(secret))
            .map_err(|_| Error::new(ErrorKind::KeyStore))
    }

    fn delete(&self, account: &str) -> banto_hub_bootstrap::Result<()> {
        let entry = keyring::Entry::new("temp-scada-hub-read", account)
            .map_err(|_| Error::new(ErrorKind::KeyStore))?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(Error::new(ErrorKind::KeyStore)),
        }
    }
}

#[cfg(not(windows))]
impl KeyStore for WindowsKeys {
    fn get(&self, _: &str) -> banto_hub_bootstrap::Result<Option<String>> {
        Err(Error::new(ErrorKind::KeyStore))
    }
    fn set(&self, _: &str, _: &str) -> banto_hub_bootstrap::Result<()> {
        Err(Error::new(ErrorKind::KeyStore))
    }
    fn delete(&self, _: &str) -> banto_hub_bootstrap::Result<()> {
        Err(Error::new(ErrorKind::KeyStore))
    }
}
