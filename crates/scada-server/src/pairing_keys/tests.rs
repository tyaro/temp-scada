//! The key note and the storing's lock (design §5.4.5). The steps against a
//! real server are in `pairing_client::tests`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::*;
use crate::link::MemoryKeyStore;
use crate::terminals::TerminalKey;

/// A key store whose `set` and `delete` can be made to fail, and whose `set`
/// can take a while (to overlap two storings).
#[derive(Debug, Default)]
pub(crate) struct FakeKeys {
    pub(crate) inner: MemoryKeyStore,
    pub(crate) refuse_set: AtomicBool,
    pub(crate) refuse_delete: AtomicBool,
    pub(crate) slow_set: AtomicBool,
}

impl FakeKeys {
    pub(crate) fn names(&self) -> Vec<KeyName> {
        self.inner.names()
    }
}

impl TerminalKeyStore for FakeKeys {
    fn get(&self, name: &KeyName) -> Result<Option<StoredRegistration>, ServerError> {
        self.inner.get(name)
    }

    fn set(&self, name: &KeyName, registration: &StoredRegistration) -> Result<(), ServerError> {
        if self.slow_set.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(200));
        }
        if self.refuse_set.load(Ordering::SeqCst) {
            return Err(ServerError::new(ErrorCode::StorageFailed, "refused to set"));
        }
        self.inner.set(name, registration)
    }

    fn delete(&self, name: &KeyName) -> Result<(), ServerError> {
        if self.refuse_delete.load(Ordering::SeqCst) {
            return Err(ServerError::new(
                ErrorCode::StorageFailed,
                "refused to delete",
            ));
        }
        self.inner.delete(name)
    }
}

/// A terminal data directory removed after the test.
pub(crate) struct TempDir(pub(crate) PathBuf);

impl TempDir {
    pub(crate) fn new(label: &str) -> Self {
        Self(std::env::temp_dir().join(format!(
            "scada-{label}-{}",
            crate::ids::InstanceId::generate()
        )))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn registration(service: ServiceId) -> NewRegistration {
    NewRegistration {
        url: "http://127.0.0.1:8731".into(),
        service_id: service,
        certificate_fingerprint: None,
        registration: StoredRegistration {
            terminal_id: TerminalId::generate(),
            terminal_key: TerminalKey::new("key"),
        },
    }
}

fn note(dir: &Path) -> Option<KeyNote> {
    read_note(dir).unwrap()
}

#[test]
fn short_ids_are_the_last_8_digits() {
    let id: ServiceId = "0190a0b0-0000-7000-8000-0000000000ab".parse().unwrap();
    assert_eq!(short_id(&id), "000000ab");
}

#[test]
fn a_stored_registration_switches_and_leaves_no_note() {
    let dir = TempDir::new("keys-store");
    let keys = FakeKeys::default();
    let service = ServiceId::generate();
    let old = registration(service);
    store_until(&dir.0, &keys, &old, None).unwrap();
    let new = registration(service);
    store_until(&dir.0, &keys, &new, None).unwrap();
    assert_eq!(keys.names(), vec![new.key_name()]);
    assert_eq!(note(&dir.0), None);
    let setting = read_connection_setting(&dir.0).unwrap().unwrap();
    assert_eq!(setting.key_name(), Some(new.key_name()));
}

/// A note that cannot be settled stops the next storing: the note is not
/// overwritten, and the new registration names its terminal to revoke.
#[test]
fn a_pending_note_is_never_overwritten() {
    let dir = TempDir::new("keys-pending");
    let keys = FakeKeys::default();
    let service = ServiceId::generate();
    store_until(&dir.0, &keys, &registration(service), None).unwrap();
    keys.refuse_delete.store(true, Ordering::SeqCst);
    let second = registration(service);
    // Switched, but the old key stays: the note too.
    store_until(&dir.0, &keys, &second, None).unwrap();
    let left = note(&dir.0).unwrap();
    assert_eq!(left.new_key, second.key_name());
    let third = registration(service);
    let error = store_until(&dir.0, &keys, &third, None).unwrap_err();
    assert_eq!(error.code, ErrorCode::PairingCleanupPending);
    assert_eq!(error.terminal_id, Some(third.registration.terminal_id));
    assert!(error
        .message
        .contains(&short_id(&third.registration.terminal_id)));
    assert_eq!(note(&dir.0), Some(left));
    assert!(!keys.names().contains(&third.key_name()));
}

/// Stores on a thread of its own, with its own runtime, so two storings
/// really overlap.
fn on_thread(
    storage: &PairingStorage,
    new: &NewRegistration,
) -> std::thread::JoinHandle<Result<(), ServerError>> {
    let (storage, new) = (storage.clone(), new.clone());
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(storage.store(&new))
    })
}

/// Two storings started at once run one after the other under the lock:
/// the note of the first is not lost when the second starts.
#[test]
fn two_storings_at_once_keep_the_note() {
    let dir = TempDir::new("keys-race");
    let keys = Arc::new(FakeKeys::default());
    let service = ServiceId::generate();
    let storage = PairingStorage::new(dir.0.clone(), keys.clone());
    on_thread(&storage, &registration(service))
        .join()
        .unwrap()
        .unwrap();
    // Each new key takes a while, and no old key can be removed.
    keys.slow_set.store(true, Ordering::SeqCst);
    keys.refuse_delete.store(true, Ordering::SeqCst);
    let (a, b) = (registration(service), registration(service));
    let (first, second) = (on_thread(&storage, &a), on_thread(&storage, &b));
    let (first, second) = (first.join().unwrap(), second.join().unwrap());
    // One registration switched and left its note; the other found that
    // note and stopped without touching it.
    let (done, stopped) = match (&first, &second) {
        (Ok(()), Err(e)) => (&a, (&b, e)),
        (Err(e), Ok(())) => (&b, (&a, e)),
        other => panic!("one storing must stop on the other's note: {other:?}"),
    };
    assert_eq!(stopped.1.code, ErrorCode::PairingCleanupPending);
    let left = note(&dir.0).unwrap();
    assert_eq!(left.new_key, done.key_name());
    assert!(!keys.names().contains(&stopped.0.key_name()));

    // Once keys can be removed, the next storing settles the note first.
    keys.refuse_delete.store(false, Ordering::SeqCst);
    keys.slow_set.store(false, Ordering::SeqCst);
    let last = registration(service);
    on_thread(&storage, &last).join().unwrap().unwrap();
    assert_eq!(keys.names(), vec![last.key_name()]);
    assert_eq!(note(&dir.0), None);
}

#[test]
fn an_unreadable_note_is_kept_and_stops_the_storing() {
    let dir = TempDir::new("keys-corrupt");
    fs::create_dir_all(&dir.0).unwrap();
    fs::write(dir.0.join(KEY_NOTE_FILE), b"{").unwrap();
    let keys = FakeKeys::default();
    let error = store_until(&dir.0, &keys, &registration(ServiceId::generate()), None).unwrap_err();
    assert_eq!(error.code, ErrorCode::PairingCleanupPending);
    assert_eq!(fs::read(dir.0.join(KEY_NOTE_FILE)).unwrap(), b"{");
    assert!(keys.names().is_empty());
}

/// #532 Codex: a setting typed by hand from a draft read before a pairing
/// stored its key and setting is refused, and the stored pair stays. One
/// read from the setting stored now is saved.
#[test]
fn a_hand_setting_read_before_a_pairing_is_refused() {
    let dir = TempDir::new("keys-stale");
    let keys = Arc::new(FakeKeys::default());
    let service = ServiceId::generate();
    let storage = PairingStorage::new(dir.0.clone(), keys.clone());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let file = dir.0.join(crate::launch::CONNECTION_FILE);
    // A first registration; the draft is read from it.
    let first = registration(service);
    store_until(&dir.0, keys.as_ref(), &first, None).unwrap();
    // A pairing stores a new pair meanwhile (the first key is removed).
    let second = registration(service);
    store_until(&dir.0, keys.as_ref(), &second, None).unwrap();
    let stored = fs::read(&file).unwrap();

    for old_draft in [first.setting(), ConnectionSetting::Local] {
        for read_from in [Some(first.registration.terminal_id), None] {
            let error = runtime
                .block_on(storage.save_setting(&old_draft, read_from))
                .unwrap_err();
            assert_eq!(error.code, ErrorCode::SavedSettingChanged);
            assert_eq!(fs::read(&file).unwrap(), stored);
        }
    }
    assert_eq!(keys.names(), vec![second.key_name()]);

    // Read again from the stored setting: saved.
    let again = Some(second.registration.terminal_id);
    runtime
        .block_on(storage.save_setting(&second.setting(), again))
        .unwrap();
    runtime
        .block_on(storage.save_setting(&ConnectionSetting::Local, again))
        .unwrap();
    // Local now: a draft read from it (no terminal) is saved.
    runtime
        .block_on(storage.save_setting(&second.setting(), None))
        .unwrap();
    assert_eq!(
        read_connection_setting(&dir.0).unwrap(),
        Some(second.setting())
    );
}
