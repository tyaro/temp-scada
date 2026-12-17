use super::*;
use crate::store::{query::QueryControl, recovery::FenceSource, test_support::*, SqliteStore};
use serde_json::json;
use std::time::Duration;

fn control() -> QueryControl {
    QueryControl::with_timeout(Duration::from_secs(10)).unwrap()
}

/// A format 7 store with the records of a closed and an interrupted session.
fn format_7() -> TempStore {
    let directory = TempStore::new();
    let mut store = directory.create();
    for (session, time) in [("a", 1000), ("b", 5000)] {
        store.begin_session(spec(session)).unwrap();
        store.append_tick(tick(session, 1, time)).unwrap();
        store.append_tick(tick(session, 2, time + 1000)).unwrap();
        if session == "a" {
            store.close_session(session).unwrap();
        } else {
            store.interrupt_session(session).unwrap();
        }
    }
    drop(store);
    let current = directory.0.join("current.sqlite3");
    std::fs::rename(directory.0.join("store.sqlite3"), &current).unwrap();
    let old = Connection::open(directory.0.join("store.sqlite3")).unwrap();
    old.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = OFF")
        .unwrap();
    old.execute_batch(include_str!("format_7.sql")).unwrap();
    old.execute("ATTACH ?1 AS current", [current.to_str().unwrap()])
        .unwrap();
    old.execute_batch(
        "INSERT INTO store_meta SELECT singleton, 7, store_id, deployment_id, last_commit FROM current.store_meta;
         INSERT INTO series SELECT * FROM current.series;
         INSERT INTO segments SELECT * FROM current.segments;
         INSERT INTO sessions SELECT * FROM current.sessions;
         INSERT INTO session_members SELECT * FROM current.session_members;
         INSERT INTO source_epochs SELECT * FROM current.source_epochs;
         INSERT INTO commits SELECT * FROM current.commits;
         INSERT INTO observations SELECT * FROM current.observations;
         DETACH current",
    )
    .unwrap();
    drop(old);
    std::fs::remove_file(current).unwrap();
    directory
}
fn version(directory: &TempStore) -> i64 {
    Connection::open(directory.0.join("store.sqlite3"))
        .unwrap()
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap()
}
fn edit(directory: &TempStore, sql: &str) {
    Connection::open(directory.0.join("store.sqlite3"))
        .unwrap()
        .execute_batch(sql)
        .unwrap();
}
/// Every object, without layout and the quotes that a rename leaves.
fn schema(store: &SqliteStore) -> Vec<(String, String)> {
    let mut statement = store
        .connection
        .prepare("SELECT name, coalesce(sql, '') FROM sqlite_schema ORDER BY name")
        .unwrap();
    let rows = statement
        .query_map([], |r| {
            let sql: String = r.get(1)?;
            let sql = sql
                .chars()
                .filter(|c| !c.is_whitespace() && *c != '"')
                .collect();
            Ok((r.get(0)?, sql))
        })
        .unwrap();
    rows.map(Result::unwrap).collect()
}

#[test]
fn a_format_7_store_without_retention_opens_with_the_same_records() {
    let directory = format_7();
    assert_eq!(version(&directory), 7);
    let mut store = directory.open();
    let fresh = TempStore::new();
    assert_eq!(schema(&store), schema(&fresh.create()));
    for (table, rows) in [("sessions", 2), ("commits", 4), ("observations", 8)] {
        assert_eq!(count(&store, table), rows);
    }
    let state = store.recovery_state(&control()).unwrap();
    assert_eq!(state.retention_fence.source, FenceSource::Initial);
    let query = json!({"version":1,"kind":"query","requestId":"q","seriesIds":["number"],"fromMs":0,"toMs":10000,"mode":"raw","maxPointsPerSeries":10});
    let mut reader = store.reader().unwrap();
    let result = reader.query_raw(&query, &control()).unwrap();
    assert_eq!(result["series"][0]["raw"].as_array().unwrap().len(), 4);
    drop(reader);
    drop(store);

    // The second opening finds the current format, and retention works on it.
    assert_eq!(version(&directory), 8);
    let mut store = directory.open();
    assert_eq!(expire(&mut store, "job", 2000, None).deleted_ticks, 1);
    store.begin_session(spec("c")).unwrap();
    store.append_tick(tick("c", 1, 8000)).unwrap();
}

#[test]
fn a_format_7_store_that_ran_retention_is_refused_unchanged() {
    for used in [
        "INSERT INTO retention_operations VALUES('trim','{}',100,1,0,0)",
        "INSERT INTO retention_jobs VALUES('job','{}',100,NULL,'active',1,0,0,0,NULL,NULL)",
        "UPDATE retention_state SET cutoff_ms=100,revision_commit=1",
    ] {
        let directory = format_7();
        edit(&directory, used);
        let path = directory.0.join("store.sqlite3");
        let before = std::fs::read(&path).unwrap();
        assert!(matches!(
            reopen_unowned(&directory.0, &identity()),
            Err(StoreError::UnsupportedStore)
        ));
        assert_eq!(std::fs::read(&path).unwrap(), before, "{used}");
        assert_eq!(version(&directory), 7);
    }
}

#[test]
fn a_failed_migration_leaves_format_7_and_can_be_repeated() {
    let directory = format_7();
    // The last table of the change already exists, after the old ones are dropped.
    edit(&directory, "CREATE TABLE expired_ranges (x)");
    assert!(matches!(
        reopen_unowned(&directory.0, &identity()),
        Err(StoreError::Sqlite(_))
    ));
    assert_eq!(version(&directory), 7);
    edit(
        &directory,
        "SELECT * FROM expired_samples; DROP TABLE expired_ranges",
    );
    let store = directory.open();
    assert_eq!(count(&store, "observations"), 8);
}

#[test]
fn another_identity_does_not_migrate_a_store() {
    let directory = format_7();
    let mut other = identity();
    other.store_id = "store-b".into();
    assert!(matches!(
        reopen_unowned(&directory.0, &other),
        Err(StoreError::IdentityMismatch)
    ));
    assert_eq!(version(&directory), 7);
}
