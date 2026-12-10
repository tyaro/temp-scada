//! The alarm server's connection setting and the alarm source, kept in the
//! server's profile (#480 P6b-2a, alarm design §3.4, §7, §9 Q4).
//!
//! The profile holds [`ALARM_SETTING_FILE`]: the alarm source
//! (`provisional` by default), and, when set, the alarm server's URL, its
//! certificate fingerprint (https only) and the connection id. The read
//! key is never in the file: it lives in an [`AlarmKeyStore`] (the Windows
//! credential store, service [`ALARM_READ_KEY_SERVICE`], account = the
//! connection id). Every save of the connection takes a new connection id,
//! so the key's name changes with it (design §3.3).

use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::error::{ErrorCode, ServerError};
use crate::ids::AlarmConnectionId;
use crate::profile::write_atomically;
use crate::tls::CertificateFingerprint;

/// File of the alarm setting inside the profile directory.
pub const ALARM_SETTING_FILE: &str = "alarm-server.json";
const ALARM_SETTING_TMP_FILE: &str = "alarm-server.json.tmp";
const FORMAT_VERSION: u64 = 1;

/// The keyring service of the alarm server's read key (design §9 Q4).
pub const ALARM_READ_KEY_SERVICE: &str = "temp-scada-alarm-read";

/// Where the alarms shown come from (design §7). Only stored and reported
/// in P6b-2a; the provisional Engine obeys it from P6b-5.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AlarmSource {
    /// The provisional alarm Engine of the server's terminal (as now).
    #[default]
    Provisional,
    /// The alarm server, through the server's mirror.
    AlarmServer,
}

/// The stored connection to the alarm server (no key).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AlarmServerSetting {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub certificate_fingerprint: Option<CertificateFingerprint>,
    pub connection_id: AlarmConnectionId,
}

/// The whole stored setting.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct AlarmSetting {
    pub(crate) source: AlarmSource,
    pub(crate) server: Option<AlarmServerSetting>,
}

/// What the server's terminal is shown: the setting and whether a read key
/// is stored for it. Never the key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlarmSettingView {
    pub alarm_source: AlarmSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<AlarmServerSetting>,
    /// A read key is stored under the connection id (false without one);
    /// `None` (`null`): the setting is in effect but the key store could
    /// not be read, so whether the key is there is unknown.
    pub key_stored: Option<bool>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AlarmSettingFile {
    format_version: u64,
    alarm_source: AlarmSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    server: Option<AlarmServerSetting>,
}

/// The stored setting; the default (provisional, no server) without the
/// file. A file that cannot be read is [`ErrorCode::ProfileCorrupt`] and
/// left untouched.
pub(crate) fn load(dir: &Path) -> Result<AlarmSetting, ServerError> {
    let path = dir.join(ALARM_SETTING_FILE);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(AlarmSetting::default()),
        Err(e) => return Err(ServerError::storage("cannot read the alarm setting", e)),
    };
    let corrupt = |detail: String| {
        ServerError::new(
            ErrorCode::ProfileCorrupt,
            format!("{} cannot be read: {detail}", path.display()),
        )
    };
    let file: AlarmSettingFile =
        serde_json::from_slice(&bytes).map_err(|e| corrupt(e.to_string()))?;
    if file.format_version != FORMAT_VERSION {
        return Err(corrupt(format!(
            "unsupported format version {}",
            file.format_version
        )));
    }
    Ok(AlarmSetting {
        source: file.alarm_source,
        server: file.server,
    })
}

/// Replaces the stored setting atomically.
pub(crate) fn save(dir: &Path, setting: &AlarmSetting) -> Result<(), ServerError> {
    let body = serde_json::to_vec_pretty(&AlarmSettingFile {
        format_version: FORMAT_VERSION,
        alarm_source: setting.source,
        server: setting.server.clone(),
    })
    .map_err(|e| ServerError::storage("cannot encode the alarm setting", e))?;
    write_atomically(
        dir,
        ALARM_SETTING_TMP_FILE,
        &dir.join(ALARM_SETTING_FILE),
        &body,
    )
    .map_err(|e| ServerError::storage("cannot write the alarm setting", e))
}

/// A read key as stored. `Debug` does not show it.
#[derive(Clone, PartialEq, Eq)]
pub struct StoredReadKey(String);

impl StoredReadKey {
    pub fn new(key: impl Into<String>) -> Self {
        Self(key.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for StoredReadKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StoredReadKey(<redacted>)")
    }
}

/// Where the alarm server's read keys are kept, one per connection id.
pub trait AlarmKeyStore: Send + Sync + fmt::Debug {
    fn get(&self, id: AlarmConnectionId) -> Result<Option<StoredReadKey>, ServerError>;
    fn set(&self, id: AlarmConnectionId, key: &StoredReadKey) -> Result<(), ServerError>;
    /// Removes the entry; a missing one is not an error.
    fn delete(&self, id: AlarmConnectionId) -> Result<(), ServerError>;
}

/// A store in memory, for tests. `Debug` shows the ids only.
#[derive(Default)]
pub struct MemoryAlarmKeys(Mutex<Vec<(AlarmConnectionId, StoredReadKey)>>);

impl MemoryAlarmKeys {
    /// The ids held, for tests.
    pub fn ids(&self) -> Vec<AlarmConnectionId> {
        let entries = self.0.lock().unwrap_or_else(|e| e.into_inner());
        entries.iter().map(|(id, _)| *id).collect()
    }
}

impl fmt::Debug for MemoryAlarmKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("MemoryAlarmKeys").field(&self.ids()).finish()
    }
}

impl AlarmKeyStore for MemoryAlarmKeys {
    fn get(&self, id: AlarmConnectionId) -> Result<Option<StoredReadKey>, ServerError> {
        let entries = self.0.lock().unwrap_or_else(|e| e.into_inner());
        Ok(entries
            .iter()
            .find(|(n, _)| *n == id)
            .map(|(_, k)| k.clone()))
    }

    fn set(&self, id: AlarmConnectionId, key: &StoredReadKey) -> Result<(), ServerError> {
        let mut entries = self.0.lock().unwrap_or_else(|e| e.into_inner());
        entries.retain(|(n, _)| *n != id);
        entries.push((id, key.clone()));
        Ok(())
    }

    fn delete(&self, id: AlarmConnectionId) -> Result<(), ServerError> {
        let mut entries = self.0.lock().unwrap_or_else(|e| e.into_inner());
        entries.retain(|(n, _)| *n != id);
        Ok(())
    }
}

/// The Windows credential store (service [`ALARM_READ_KEY_SERVICE`],
/// account = the connection id). Refuses every call on other platforms.
#[derive(Debug, Default)]
pub struct WindowsAlarmKeys;

#[cfg(windows)]
impl WindowsAlarmKeys {
    fn entry(id: AlarmConnectionId) -> Result<keyring::Entry, ServerError> {
        keyring::Entry::new(ALARM_READ_KEY_SERVICE, &id.to_string()).map_err(key_store)
    }
}

#[cfg(windows)]
impl AlarmKeyStore for WindowsAlarmKeys {
    fn get(&self, id: AlarmConnectionId) -> Result<Option<StoredReadKey>, ServerError> {
        match Self::entry(id)?.get_password() {
            Ok(key) => Ok(Some(StoredReadKey(key))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(key_store(e)),
        }
    }

    fn set(&self, id: AlarmConnectionId, key: &StoredReadKey) -> Result<(), ServerError> {
        Self::entry(id)?.set_password(&key.0).map_err(key_store)
    }

    fn delete(&self, id: AlarmConnectionId) -> Result<(), ServerError> {
        match Self::entry(id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(key_store(e)),
        }
    }
}

#[cfg(not(windows))]
impl AlarmKeyStore for WindowsAlarmKeys {
    fn get(&self, _: AlarmConnectionId) -> Result<Option<StoredReadKey>, ServerError> {
        Err(key_store("no credential store on this platform"))
    }

    fn set(&self, _: AlarmConnectionId, _: &StoredReadKey) -> Result<(), ServerError> {
        Err(key_store("no credential store on this platform"))
    }

    fn delete(&self, _: AlarmConnectionId) -> Result<(), ServerError> {
        Err(key_store("no credential store on this platform"))
    }
}

/// The keyring's error, which never carries the key.
fn key_store(e: impl fmt::Display) -> ServerError {
    ServerError::new(
        ErrorCode::StorageFailed,
        format!("the credential store refused: {e}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "scada-server-alarm-setting-{}",
                uuid::Uuid::now_v7()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn missing_file_is_provisional_without_server() {
        let dir = TempDir::new();
        assert_eq!(load(dir.path()).unwrap(), AlarmSetting::default());
        assert_eq!(AlarmSetting::default().source, AlarmSource::Provisional);
    }

    #[test]
    fn setting_round_trips_with_camel_case_source() {
        let dir = TempDir::new();
        let setting = AlarmSetting {
            source: AlarmSource::AlarmServer,
            server: Some(AlarmServerSetting {
                url: "https://192.0.2.10:8725".into(),
                certificate_fingerprint: Some(CertificateFingerprint::of(b"cert")),
                connection_id: AlarmConnectionId::generate(),
            }),
        };
        save(dir.path(), &setting).unwrap();
        assert_eq!(load(dir.path()).unwrap(), setting);
        let text = fs::read_to_string(dir.path().join(ALARM_SETTING_FILE)).unwrap();
        assert!(text.contains("\"alarmSource\": \"alarmServer\""), "{text}");
        assert!(text.contains("\"connectionId\""), "{text}");
    }

    #[test]
    fn unreadable_file_is_profile_corrupt() {
        let dir = TempDir::new();
        fs::write(dir.path().join(ALARM_SETTING_FILE), b"{").unwrap();
        assert_eq!(
            load(dir.path()).unwrap_err().code,
            ErrorCode::ProfileCorrupt
        );
    }

    #[test]
    fn memory_store_debug_hides_keys() {
        let keys = MemoryAlarmKeys::default();
        keys.set(
            AlarmConnectionId::generate(),
            &StoredReadKey::new("al_secret"),
        )
        .unwrap();
        assert!(!format!("{keys:?}").contains("al_secret"));
        assert!(!format!("{:?}", StoredReadKey::new("al_secret")).contains("al_secret"));
    }
}
