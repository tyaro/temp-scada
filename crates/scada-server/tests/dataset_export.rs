//! The key a CSV file is read with is deleted or replaced while the second page
//! is on its way (S10b B5, batch-record-list design §3), through the public
//! core.
mod support;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use banto_tagclient::{
    DbCommandRequest, DbCommandSchema, DbDatasetSchema, DbExecuteOutcome, DbPageRequest,
    DbRowsError, DbValue, ErrorKind,
};
use scada_server::{
    BatchFuture, BatchRecorder, DatasetError, DatasetExport, DatasetQuery, DatasetReader,
    DatasetRows, MaySend, ServerCore,
};
use serde_json::json;
use support::{TempProfile, HUB_A, HUB_B};
use tokio::sync::Semaphore;

/// A list of three pages, one row each. The second is answered when it may be.
struct Key {
    hub: &'static str,
    asked: AtomicUsize,
    second: Semaphore,
}

fn key(hub: &'static str) -> Arc<Key> {
    Arc::new(Key {
        hub,
        asked: AtomicUsize::new(0),
        second: Semaphore::new(0),
    })
}

impl BatchRecorder for Key {
    fn hub_id(&self) -> &str {
        self.hub
    }
    fn schema<'a>(&'a self, _: &'a str) -> BatchFuture<'a, Result<DbCommandSchema, ErrorKind>> {
        unreachable!("nothing is recorded")
    }
    fn record<'a>(
        &'a self,
        _: &'a str,
        _: &'a DbCommandRequest,
        _: MaySend<'a>,
    ) -> BatchFuture<'a, DbExecuteOutcome> {
        unreachable!("nothing is recorded")
    }
    fn datasets(&self) -> Option<&dyn DatasetReader> {
        Some(self)
    }
}

impl DatasetReader for Key {
    fn names(&self) -> BatchFuture<'_, Result<Vec<String>, ErrorKind>> {
        Box::pin(async { Ok(vec!["batches".into()]) })
    }
    fn dataset<'a>(&'a self, _: &'a str) -> BatchFuture<'a, Result<DbDatasetSchema, ErrorKind>> {
        let schema = json!({
            "name": "batches", "contractVersion": "v-1", "mode": "page", "maxRows": 1,
            "operations": ["schema", "rows"], "args": [],
            "columns": [{ "name": "id", "type": "int32", "nullable": false }],
            "page": { "key": ["id"], "filters": [], "maxPageSize": 1,
                "sorts": [[{ "column": "id", "direction": "asc" }]] },
        });
        Box::pin(async { Ok(serde_json::from_value(schema).unwrap()) })
    }
    fn page<'a>(
        &'a self,
        _: &'a DbDatasetSchema,
        _: &'a DbPageRequest,
    ) -> BatchFuture<'a, Result<DatasetRows, DbRowsError>> {
        Box::pin(async move {
            let at = self.asked.fetch_add(1, Ordering::SeqCst) + 1;
            if at == 2 {
                self.second.acquire().await.unwrap().forget();
            }
            Ok(DatasetRows {
                rows: vec![vec![DbValue::Int32(at as i32)]],
                next_cursor: (at < 3).then(|| at.to_string()),
            })
        })
    }
}

fn query(key: &str) -> DatasetQuery {
    serde_json::from_value(json!({
        "hubId": HUB_A, "key": key, "name": "batches", "contractVersion": "v-1",
        "args": [], "filters": [], "sort": 0,
    }))
    .unwrap()
}

#[tokio::test]
async fn a_file_ends_with_the_key_it_was_begun_with() {
    let changes: [Option<Option<&'static str>>; 4] =
        [None, Some(None), Some(Some(HUB_A)), Some(Some(HUB_B))];
    for change in changes {
        let profile = TempProfile::new();
        let core = ServerCore::start(profile.config()).unwrap();
        let first = key(HUB_A);
        core.set_batch_recorder(Some(first.clone()));
        let shown = core.datasets().await.unwrap().key;
        let files = TempProfile::new();
        std::fs::create_dir_all(files.path()).unwrap();
        let file = files.path().join("list.csv");
        std::fs::write(&file, "old").unwrap();
        let progress = Arc::new(DatasetExport::default());
        let export = tokio::spawn(core.export_dataset(query(&shown), file.clone(), progress));
        tokio::time::timeout(Duration::from_secs(10), async {
            while first.asked.load(Ordering::SeqCst) < 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the second page is asked for");
        if let Some(next) = change {
            core.set_batch_recorder(next.map(|hub| key(hub) as Arc<dyn BatchRecorder>));
        }
        first.second.add_permits(1);
        let done = export.await.unwrap();
        let now = std::fs::read_to_string(&file).unwrap();
        let asked = first.asked.load(Ordering::SeqCst);
        if change.is_none() {
            assert_eq!(done.unwrap().rows, 3);
            assert_eq!((now.as_str(), asked), ("\u{feff}id\r\n1\r\n2\r\n3\r\n", 3));
        } else {
            assert_eq!(done, Err(DatasetError::KeyChanged), "{change:?}");
            assert_eq!((now.as_str(), asked), ("old", 2));
        }
        assert_eq!(std::fs::read_dir(files.path()).unwrap().count(), 1);
    }
}

/// The key is replaced by one of the same Hub, or deleted, after the list was
/// shown: its conditions are not used with the new one.
#[tokio::test]
async fn what_was_shown_with_a_key_is_not_asked_with_the_next() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let status = || core.automation_status().unwrap().database_key;
    assert_eq!(status(), None);
    core.set_batch_recorder(Some(key(HUB_A)));
    let shown = core.datasets().await.unwrap().key;
    assert_eq!(status().as_ref(), Some(&shown));
    let list = core.dataset_list("batches".into()).await.unwrap();
    assert_eq!(list.key, shown);

    let next = key(HUB_A);
    core.set_batch_recorder(Some(next.clone()));
    assert_ne!(status(), Some(shown.clone()));
    let file = profile.path().join("list.csv");
    let export = || core.export_dataset(query(&shown), file.clone(), Arc::default());
    let page = core.dataset_page(query(&shown), None).await.err();
    assert_eq!(page, Some(DatasetError::KeyChanged));
    assert_eq!(export().await, Err(DatasetError::KeyChanged));
    assert_eq!(next.asked.load(Ordering::SeqCst), 0);
    core.set_batch_recorder(None);
    assert_eq!(status(), None);
    assert_eq!(export().await, Err(DatasetError::NoKey));
    assert!(!file.exists());
}
