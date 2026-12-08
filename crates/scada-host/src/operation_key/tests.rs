use std::collections::BTreeMap;
use std::sync::Mutex;

use super::*;
use crate::operation_db::{KeyRef, OperationDb, WriteState};

const HUB: &str = "http://127.0.0.1:8722";
const SECRET: &str = "operation-write-test-only-key";

#[derive(Default)]
struct MemoryStore {
    entries: Mutex<BTreeMap<String, String>>,
    fail: Mutex<bool>,
}

impl MemoryStore {
    fn fail(&self, fail: bool) {
        *self.fail.lock().unwrap() = fail;
    }

    /// The only secret kept, if exactly one entry is there.
    fn only(&self) -> Option<String> {
        let entries = self.entries.lock().unwrap();
        (entries.len() == 1).then(|| entries.values().next().unwrap().clone())
    }

    fn check(&self) -> Result<(), KeyError> {
        if *self.fail.lock().unwrap() {
            Err(KeyError::KeyStore)
        } else {
            Ok(())
        }
    }
}

impl WriteKeyStore for MemoryStore {
    fn get(&self, id: &str) -> Result<Option<String>, KeyError> {
        self.check()?;
        Ok(self.entries.lock().unwrap().get(id).cloned())
    }

    fn set(&self, id: &str, secret: &str) -> Result<(), KeyError> {
        self.check()?;
        self.entries
            .lock()
            .unwrap()
            .insert(id.into(), secret.into());
        Ok(())
    }

    fn delete(&self, id: &str) -> Result<(), KeyError> {
        self.check()?;
        self.entries.lock().unwrap().remove(id);
        Ok(())
    }
}

async fn log() -> (OperationLog, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("operation-key-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("operations.db");
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    (OperationLog::new(db), file)
}

#[tokio::test]
async fn a_registered_key_is_paired_with_the_read_endpoint_and_survives_a_restart() {
    let store = MemoryStore::default();
    let (log, file) = log().await;
    let key = register(&store, &log, SECRET, Some(HUB), 1_000)
        .await
        .unwrap();
    assert_eq!(key.endpoint, HUB);
    assert_eq!(store.only().as_deref(), Some(SECRET));
    assert_eq!(log.write_status().state, WriteState::Ready);
    log.close().await;

    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = OperationLog::new(db);
    let loaded = load(&store, &log).unwrap().unwrap();
    assert_eq!(loaded.endpoint, HUB);
    log.close().await;
}

#[tokio::test]
async fn a_key_is_checked_before_anything_is_kept() {
    let store = MemoryStore::default();
    let (log, _) = log().await;
    for (secret, endpoint, code) in [
        (SECRET, None, "no_hub"),
        ("", Some(HUB), "invalid_secret"),
        ("with space", Some(HUB), "invalid_secret"),
        ("キー", Some(HUB), "invalid_secret"),
        (SECRET, Some("https://127.0.0.1:8722"), "invalid_endpoint"),
        (SECRET, Some("not a url"), "invalid_endpoint"),
    ] {
        let error = register(&store, &log, secret, endpoint, 1_000)
            .await
            .err()
            .unwrap();
        assert_eq!(error.as_str(), code, "{secret:?} {endpoint:?}");
        assert!(store.entries.lock().unwrap().is_empty());
        assert_eq!(log.key_endpoint(), None);
    }
    log.close().await;
}

#[tokio::test]
async fn a_keyring_that_refuses_leaves_no_key() {
    let store = MemoryStore::default();
    let (log, _) = log().await;
    store.fail(true);
    let error = register(&store, &log, SECRET, Some(HUB), 1_000)
        .await
        .err()
        .unwrap();
    assert_eq!(error.as_str(), "key_store");
    assert_eq!(log.key_endpoint(), None);
    store.fail(false);
    assert!(load(&store, &log).unwrap().is_none());
    log.close().await;
}

#[tokio::test]
async fn a_registration_clears_a_stopped_or_invalid_terminal() {
    let store = MemoryStore::default();
    let (log, _) = log().await;
    register(&store, &log, SECRET, Some(HUB), 1_000)
        .await
        .unwrap();
    let id = log
        .begin(&request(), std::time::Duration::ZERO)
        .await
        .unwrap();
    log.complete(
        &id,
        crate::operation_db::Finish {
            outcome: crate::operation_db::Outcome::NotSent,
            reason: Some("unauthorized".into()),
            audit_id: None,
            finished_at_ms: 2_000,
        },
    )
    .await
    .unwrap();
    assert_eq!(log.write_status().state, WriteState::KeyInvalid);
    register(&store, &log, "operation-write-second-key", Some(HUB), 3_000)
        .await
        .unwrap();
    assert_eq!(log.write_status().state, WriteState::Ready);
    log.close().await;
}

#[tokio::test]
async fn a_deleted_key_is_unpaired_first() {
    let store = MemoryStore::default();
    let (log, _) = log().await;
    register(&store, &log, SECRET, Some(HUB), 1_000)
        .await
        .unwrap();
    // The keyring refuses the deletion: the record is already unpaired, so
    // no write finds a key.
    store.fail(true);
    assert_eq!(
        delete(&store, &log, 1_500, false)
            .await
            .err()
            .unwrap()
            .as_str(),
        "key_store"
    );
    store.fail(false);
    assert_eq!(log.key_endpoint(), None);
    assert!(load(&store, &log).unwrap().is_none());
    // The entry the keyring kept stays marked and is removed by the next
    // try (S9b-5b).
    assert_eq!(store.only().as_deref(), Some(SECRET));
    assert_eq!(log.keys_deleting().await.unwrap().len(), 1);
    remove_entries(&store, &log).await.unwrap();
    assert_eq!(store.only(), None);
    assert!(log.keys_deleting().await.unwrap().is_empty());
    // A registered key is removed whole.
    register(&store, &log, SECRET, Some(HUB), 2_000)
        .await
        .unwrap();
    delete(&store, &log, 2_500, false).await.unwrap();
    assert!(store.entries.lock().unwrap().is_empty());
    assert!(load(&store, &log).unwrap().is_none());
    assert!(log.keys_deleting().await.unwrap().is_empty());
    log.close().await;
}

#[tokio::test]
async fn a_failed_removal_is_tried_again_after_a_restart() {
    // S9b-5b: a shared terminal's start deletes its key; the keyring
    // refuses, so the entry stays marked (never a key) and the next start
    // removes it.
    let store = MemoryStore::default();
    let (log, file) = log().await;
    register(&store, &log, SECRET, Some(HUB), 1_000)
        .await
        .unwrap();
    store.fail(true);
    assert!(delete(&store, &log, 1_500, true).await.is_err());
    log.close().await;
    store.fail(false);
    let (db, _) = OperationDb::open(&file, 2_000).await.unwrap();
    let log = OperationLog::new(db);
    assert!(log.key().is_none());
    assert!(load(&store, &log).unwrap().is_none());
    assert!(hub_writer(&store, &log, Some(HUB), no_status())
        .unwrap()
        .is_none());
    assert_eq!(log.keys_deleting().await.unwrap().len(), 1);
    remove_entries(&store, &log).await.unwrap();
    assert!(store.entries.lock().unwrap().is_empty());
    assert!(log.keys_deleting().await.unwrap().is_empty());
    log.close().await;
}

#[tokio::test]
async fn a_shared_terminals_deletion_clears_the_state_of_its_own_key() {
    // A `key_invalid` (or `stopped`) state came from the terminal's own
    // key: deleted as a shared terminal's, the state becomes `ready`; the
    // screen's deletion keeps it.
    for (reset, expected) in [(true, WriteState::Ready), (false, WriteState::KeyInvalid)] {
        let store = MemoryStore::default();
        let (log, file) = log().await;
        register(&store, &log, SECRET, Some(HUB), 1_000)
            .await
            .unwrap();
        log.close().await;
        set_state_for_test(&file, "key_invalid").await;
        let (db, _) = OperationDb::open(&file, 2_000).await.unwrap();
        let log = OperationLog::new(db);
        assert_eq!(log.write_status().state, WriteState::KeyInvalid);
        delete(&store, &log, 3_000, reset).await.unwrap();
        assert_eq!(log.write_status().state, expected);
        log.close().await;
        let (db, _) = OperationDb::open(&file, 4_000).await.unwrap();
        assert_eq!(OperationLog::new(db).write_status().state, expected);
    }
}

async fn set_state_for_test(file: &std::path::Path, state: &str) {
    use sqlx::Connection;
    let mut connection = sqlx::sqlite::SqliteConnection::connect_with(
        &sqlx::sqlite::SqliteConnectOptions::new().filename(file),
    )
    .await
    .unwrap();
    sqlx::query("UPDATE terminal_write SET state = ?")
        .bind(state)
        .execute(&mut connection)
        .await
        .unwrap();
    connection.close().await.unwrap();
}

#[tokio::test]
async fn an_endpoint_without_a_secret_is_no_key() {
    let store = MemoryStore::default();
    let (log, _) = log().await;
    log.key_registered(
        1_000,
        &KeyRef {
            endpoint: HUB.into(),
            id: "missing".into(),
        },
    )
    .await
    .unwrap();
    assert!(load(&store, &log).unwrap().is_none());
    log.close().await;
}

fn request() -> crate::operation_db::RequestRecord {
    crate::operation_db::RequestRecord {
        requested_at_ms: 1_000,
        user: "未ログイン".into(),
        phase: "initializing".into(),
        hub_id: Some("0b9f3c1e-7a2d-4e5f-8a6b-1c2d3e4f5a6b".into()),
        hub_generation: Some(1),
        project_id: "p".into(),
        project_digest: "a".repeat(64),
        screen_id: "main".into(),
        object_id: "pump1".into(),
        equipment_id: "eq-1".into(),
        equipment_code: None,
        slot: "command".into(),
        tag: Some("Line1.P101.Command".into()),
        value: serde_json::json!(true),
    }
}

#[tokio::test]
async fn a_replacement_that_fails_keeps_the_previous_key_whole() {
    const OTHER_HUB: &str = "http://127.0.0.1:9999";
    const OTHER: &str = "operation-write-other-hub-key";
    let store = MemoryStore::default();
    let (log, file) = log().await;
    register(&store, &log, SECRET, Some(HUB), 1_000)
        .await
        .unwrap();
    let first = log.key().unwrap();
    // The record refuses the switch after the keyring took the new secret.
    log.db()
        .execute_for_test(
            "CREATE TRIGGER fail_key BEFORE UPDATE ON terminal_write BEGIN SELECT RAISE(ABORT, 'disk full'); END",
        )
        .await;
    let error = register(&store, &log, OTHER, Some(OTHER_HUB), 2_000)
        .await
        .err()
        .unwrap();
    assert_eq!(error.as_str(), "record_failed");
    // The new entry is dropped; the previous key is as it was.
    assert_eq!(store.only().as_deref(), Some(SECRET));
    assert_eq!(log.key(), Some(first.clone()));
    log.close().await;

    // After a restart too: the previous endpoint with its own secret, never
    // the previous endpoint with the new secret.
    let (db, _) = OperationDb::open(&file, 0).await.unwrap();
    let log = OperationLog::new(db);
    assert_eq!(log.key(), Some(first.clone()));
    assert_eq!(store.get(&first.id).unwrap().as_deref(), Some(SECRET));
    assert_eq!(load(&store, &log).unwrap().unwrap().endpoint, HUB);
    log.close().await;
}

#[tokio::test]
async fn an_exit_before_the_switch_never_pairs_the_new_secret() {
    // The process ends after the keyring took the new secret, before the
    // record switched: the new entry is left behind but never read.
    let store = MemoryStore::default();
    let (log, _) = log().await;
    register(&store, &log, SECRET, Some(HUB), 1_000)
        .await
        .unwrap();
    store.set("left-behind", "operation-write-new-key").unwrap();
    let key = log.key().unwrap();
    assert_ne!(key.id, "left-behind");
    assert_eq!(store.get(&key.id).unwrap().as_deref(), Some(SECRET));
    log.close().await;
}

#[tokio::test]
async fn a_replacement_removes_the_previous_entry() {
    let store = MemoryStore::default();
    let (log, _) = log().await;
    register(&store, &log, SECRET, Some(HUB), 1_000)
        .await
        .unwrap();
    register(&store, &log, "operation-write-second-key", Some(HUB), 2_000)
        .await
        .unwrap();
    assert_eq!(store.only().as_deref(), Some("operation-write-second-key"));
    log.close().await;
}

#[tokio::test]
async fn the_servers_writer_is_made_only_from_a_key_of_the_read_connections_hub() {
    // S9b-5b: the server's Hub writer comes from the registered key, and
    // only for the Hub the key was registered for.
    let store = MemoryStore::default();
    let (log, _) = log().await;
    assert!(hub_writer(&store, &log, Some(HUB), no_status())
        .unwrap()
        .is_none());
    register(&store, &log, SECRET, Some(HUB), 1_000)
        .await
        .unwrap();
    assert!(hub_writer(&store, &log, Some(HUB), no_status())
        .unwrap()
        .is_some());
    assert!(
        hub_writer(&store, &log, Some("http://127.0.0.1:1"), no_status())
            .unwrap()
            .is_none()
    );
    assert!(hub_writer(&store, &log, None, no_status())
        .unwrap()
        .is_none());
    delete(&store, &log, 2_000, false).await.unwrap();
    assert!(hub_writer(&store, &log, Some(HUB), no_status())
        .unwrap()
        .is_none());
}

/// A writer's status source with no read connection.
fn no_status() -> scada_server::StatusClient {
    std::sync::Arc::new(|| None)
}
