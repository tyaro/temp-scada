//! The terminal's boundary between a pairing's new key and its connection
//! setting (段階 3 A2, design §5.4.5 「鍵と設定の保存の境界」).
//!
//! The key store cannot be listed, so before a new key is put, the names of
//! the new key and of the key the setting points to now are noted in
//! [`KEY_NOTE_FILE`]. Then: (1) the note, (2) the new key under its own name
//! (`<serviceId>/<terminalId>`), (3) the setting with the new `terminalId`
//! (the one point where the terminal switches), (4) the old key removed,
//! (5) the note removed. Until (3) the old pair stays usable; a start after
//! an interruption removes the key the setting does not point to
//! ([`settle_pending_keys`]).
//!
//! Only one note exists. A note left behind is settled before a new one is
//! written; when it cannot be, the new registration is not started
//! (`pairing_cleanup_pending`), so the note is never overwritten (#526
//! owner). [`PairingStorage`] runs every step under one lock.

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::error::{ErrorCode, ServerError};
use crate::http_client::HttpClient;
use crate::ids::{ServiceId, TerminalId};
use crate::launch::{
    read_connection_setting, save_connection_setting, ConnectionSetting, SharedTarget,
};
use crate::link::{KeyName, SharedKeys, StoredRegistration, TerminalKeyStore};
use crate::tls::CertificateFingerprint;

/// The note of the key names a pairing's storing touches.
pub const KEY_NOTE_FILE: &str = "server-connection.keys.json";
const KEY_NOTE_TMP_FILE: &str = "server-connection.keys.json.tmp";
const KEY_NOTE_FORMAT_VERSION: u64 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct KeyNote {
    format_version: u64,
    /// The key put by this storing.
    new_key: KeyName,
    /// The key the setting pointed to before it (none on a local terminal).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    old_key: Option<KeyName>,
}

/// The last 8 digits of an id (`serviceId`, `terminalId`): what the screens
/// show and the operator compares with the server's terminal list
/// (design §5.4.5, §5.4.7).
pub fn short_id(id: &impl std::fmt::Display) -> String {
    let text = id.to_string();
    let start = text.len().saturating_sub(8);
    text.get(start..).unwrap_or(&text).to_owned()
}

/// A registration a pairing received, to be stored with its setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRegistration {
    pub url: String,
    pub service_id: ServiceId,
    /// The fingerprint received at the pairing's first contact; none on
    /// loopback's plain HTTP.
    pub certificate_fingerprint: Option<CertificateFingerprint>,
    pub registration: StoredRegistration,
}

impl NewRegistration {
    fn setting(&self) -> ConnectionSetting {
        ConnectionSetting::Shared {
            url: self.url.clone(),
            service_id: self.service_id,
            certificate_fingerprint: self.certificate_fingerprint,
            terminal_id: Some(self.registration.terminal_id),
        }
    }

    fn key_name(&self) -> KeyName {
        KeyName::new(self.service_id, self.registration.terminal_id)
    }
}

/// The terminal's storing of settings and keys, one step at a time (design
/// §5.4.5: one lock over the whole storing; a second pairing does not start
/// until the first one's storing is over).
#[derive(Debug, Clone)]
pub struct PairingStorage {
    dir: PathBuf,
    keys: SharedKeys,
    lock: Arc<tokio::sync::Mutex<()>>,
    /// Where a test stops the storing, as if the terminal stopped there.
    stop: Option<StopAt>,
}

impl PairingStorage {
    pub fn new(dir: PathBuf, keys: SharedKeys) -> Self {
        Self {
            dir,
            keys,
            lock: Arc::new(tokio::sync::Mutex::new(())),
            stop: None,
        }
    }

    /// The same storing, stopping at `stop` (tests).
    #[cfg(test)]
    pub(crate) fn stopping_at(mut self, stop: StopAt) -> Self {
        self.stop = Some(stop);
        self
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Settles a note left behind, under the lock: the check before a
    /// pairing starts. `pairing_cleanup_pending` when it cannot be settled.
    pub async fn settle(&self) -> Result<Option<TerminalId>, ServerError> {
        let _guard = self.lock.lock().await;
        settle_pending_keys(&self.dir, self.keys.as_ref()).map_err(|e| cleanup_pending(None, &e))
    }

    /// Stores a pairing's registration and its setting (the steps of the
    /// module docs), under the lock.
    pub async fn store(&self, new: &NewRegistration) -> Result<(), ServerError> {
        let _guard = self.lock.lock().await;
        store_until(&self.dir, self.keys.as_ref(), new, self.stop)
    }

    /// The client of the stored registration, to ask its server something
    /// now: `None` for a local setting, `not_registered` without its key,
    /// `setting_corrupt` / `setting_missing` when the setting or the key
    /// cannot be read. It makes no request itself.
    pub async fn registered_client(&self) -> Result<Option<HttpClient>, ServerError> {
        let _guard = self.lock.lock().await;
        let setting = read_connection_setting(&self.dir)?.unwrap_or_default();
        let name = setting.key_name();
        let ConnectionSetting::Shared {
            url,
            service_id,
            certificate_fingerprint,
            ..
        } = setting
        else {
            return Ok(None);
        };
        let key = match &name {
            Some(name) => self.keys.get(name)?,
            None => None,
        }
        .ok_or_else(|| {
            ServerError::new(
                ErrorCode::NotRegistered,
                "this terminal has no key for the server of its connection setting",
            )
        })?;
        let target = SharedTarget {
            url,
            service_id,
            certificate_fingerprint,
        };
        Ok(Some(HttpClient::new(&target)?.with_key(key.terminal_key)))
    }

    /// Stores a setting typed by hand (`server_connection_set`), under the
    /// same lock, so it never falls between a pairing's steps.
    ///
    /// `read_from` is the `terminalId` of the stored setting the screen's
    /// draft was made from (none for a local setting, one without a
    /// `terminalId`, or one that could not be read). When the stored setting
    /// now names another terminal, a pairing stored a new key and setting
    /// since the draft was read: `saved_setting_changed`, nothing written, so
    /// an old draft never overwrites the new setting nor points at the key
    /// the pairing removed (design §5.4.5, #532 Codex).
    pub async fn save_setting(
        &self,
        setting: &ConnectionSetting,
        read_from: Option<TerminalId>,
    ) -> Result<(), ServerError> {
        let _guard = self.lock.lock().await;
        if stored_terminal(&self.dir) != read_from {
            return Err(ServerError::new(
                ErrorCode::SavedSettingChanged,
                "the stored connection setting changed since it was read (a pairing stored a new one); read it again before saving",
            ));
        }
        save_connection_setting(&self.dir, setting)
    }
}

/// The `terminalId` of the stored setting; none for a local setting, a
/// first start, or a setting that cannot be read.
fn stored_terminal(dir: &Path) -> Option<TerminalId> {
    match read_connection_setting(dir).ok().flatten() {
        Some(ConnectionSetting::Shared { terminal_id, .. }) => terminal_id,
        _ => None,
    }
}

/// Where a test stops the storing, as if the terminal stopped there.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StopAt {
    /// After the new key, before the setting.
    AfterKey,
    /// After the setting, before the old key is removed.
    AfterSetting,
}

fn store_until(
    dir: &Path,
    keys: &dyn TerminalKeyStore,
    new: &NewRegistration,
    stop: Option<StopAt>,
) -> Result<(), ServerError> {
    let terminal = new.registration.terminal_id;
    let not_kept = |e: &ServerError| {
        let short = short_id(&terminal);
        ServerError::new(
            e.code,
            format!(
                "registered as terminal {short} but the key could not be kept ({}); revoke terminal {short} on the server and pair again",
                e.message
            ),
        )
        .with_terminal(terminal)
    };
    // A note left behind is settled first; it is never overwritten.
    settle_pending_keys(dir, keys).map_err(|e| cleanup_pending(Some(terminal), &e))?;
    let setting = new.setting();
    // A setting the next start would refuse is not stored at all.
    check_setting(&setting).map_err(|e| not_kept(&e))?;
    let new_key = new.key_name();
    let old_key = read_connection_setting(dir)
        .ok()
        .flatten()
        .and_then(|s| s.key_name())
        .filter(|old| *old != new_key);
    // (1)
    write_note(
        dir,
        &KeyNote {
            format_version: KEY_NOTE_FORMAT_VERSION,
            new_key,
            old_key,
        },
    )
    .map_err(|e| not_kept(&e))?;
    // (2)
    if let Err(e) = keys.set(&new_key, &new.registration) {
        undo_new_key(dir, keys, &new_key);
        return Err(not_kept(&e));
    }
    if stop == Some(StopAt::AfterKey) {
        return Ok(());
    }
    // (3) the switch.
    if let Err(e) = save_connection_setting(dir, &setting) {
        undo_new_key(dir, keys, &new_key);
        return Err(not_kept(&e));
    }
    if stop == Some(StopAt::AfterSetting) {
        return Ok(());
    }
    // (4) Registered and switched: a key that cannot be removed stays
    // noted and is removed at the next start.
    if let Some(old) = old_key {
        if let Err(e) = keys.delete(&old) {
            eprintln!(
                "the old terminal key could not be removed; it is removed at the next start: {e}"
            );
            return Ok(());
        }
    }
    // (5)
    if let Err(e) = remove_note(dir) {
        eprintln!("the pairing's key note could not be removed: {e}");
    }
    Ok(())
}

/// The new key is removed and, when it was, the note too; otherwise the
/// note stays for the next start.
fn undo_new_key(dir: &Path, keys: &dyn TerminalKeyStore, new_key: &KeyName) {
    match keys.delete(new_key) {
        Ok(()) => {
            if let Err(e) = remove_note(dir) {
                eprintln!("the pairing's key note could not be removed: {e}");
            }
        }
        Err(e) => eprintln!(
            "the new terminal key could not be removed; it is removed at the next start: {e}"
        ),
    }
}

fn check_setting(setting: &ConnectionSetting) -> Result<(), ServerError> {
    setting.validate()?;
    if let ConnectionSetting::Shared {
        url,
        certificate_fingerprint,
        ..
    } = setting
    {
        crate::http_client::connection_route(url, *certificate_fingerprint)?;
    }
    Ok(())
}

/// Settles a note left by an interrupted or partly failed storing: of its
/// two keys, the one the stored setting does not point to is removed (the
/// new key before the switch, the old one after it), then the note. Returns
/// the note's registration when the setting never switched to it: it is on
/// the server's list, and the operator revokes it (design §5.4.5). An error
/// leaves the note for the next try.
pub(crate) fn settle_pending_keys(
    dir: &Path,
    keys: &dyn TerminalKeyStore,
) -> Result<Option<TerminalId>, ServerError> {
    let Some(note) = read_note(dir)? else {
        return Ok(None);
    };
    let pointed = read_connection_setting(dir)?.and_then(|s| s.key_name());
    for name in [Some(note.new_key), note.old_key].into_iter().flatten() {
        if Some(name) != pointed {
            keys.delete(&name)?;
        }
    }
    remove_note(dir)?;
    Ok(if pointed == Some(note.new_key) {
        None
    } else {
        note.new_key.terminal_id
    })
}

fn cleanup_pending(terminal: Option<TerminalId>, cause: &ServerError) -> ServerError {
    let error = ServerError::new(
        ErrorCode::PairingCleanupPending,
        match terminal {
            Some(id) => {
                let short = short_id(&id);
                format!(
                    "the clean-up of the last registration is not done ({cause}); revoke terminal {short} on the server, then try again or restart the app"
                )
            }
            None => format!(
                "the clean-up of the last registration is not done ({cause}); try again or restart the app"
            ),
        },
    );
    match terminal {
        Some(id) => error.with_terminal(id),
        None => error,
    }
}

fn read_note(dir: &Path) -> Result<Option<KeyNote>, ServerError> {
    let path = dir.join(KEY_NOTE_FILE);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(ServerError::storage("cannot read the key note", e)),
    };
    let note: KeyNote = serde_json::from_slice(&bytes).map_err(|e| {
        ServerError::new(
            ErrorCode::SettingCorrupt,
            format!("{} cannot be read: {e}", path.display()),
        )
    })?;
    if note.format_version != KEY_NOTE_FORMAT_VERSION {
        return Err(ServerError::new(
            ErrorCode::SettingCorrupt,
            format!(
                "{} has the unsupported format version {}",
                path.display(),
                note.format_version
            ),
        ));
    }
    Ok(Some(note))
}

fn write_note(dir: &Path, note: &KeyNote) -> Result<(), ServerError> {
    let body = serde_json::to_vec_pretty(note)
        .map_err(|e| ServerError::storage("cannot encode the key note", e))?;
    let tmp = dir.join(KEY_NOTE_TMP_FILE);
    let write = || -> std::io::Result<()> {
        fs::create_dir_all(dir)?;
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)?;
        file.write_all(&body)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, dir.join(KEY_NOTE_FILE))?;
        if let Ok(d) = File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(())
    };
    write().map_err(|e| ServerError::storage("cannot write the key note", e))
}

fn remove_note(dir: &Path) -> Result<(), ServerError> {
    match fs::remove_file(dir.join(KEY_NOTE_FILE)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(ServerError::storage("cannot remove the key note", e)),
    }
}

#[cfg(test)]
pub(crate) mod tests;
