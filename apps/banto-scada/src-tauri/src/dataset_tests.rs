//! The commands of the database's lists (S10b B5b) through the IPC, against a
//! key that reads one list of three pages.
use crate::auth::AuthState;
use crate::dataset::FixtureList;
use crate::mode_tests::{app, invoke, runtime_mode, TempDir};
use crate::server::ServerHost;
use crate::settings_admin_tests::{operate, PASSWORD};
use banto_tagclient::{
    DbCommandRequest, DbCommandSchema, DbDatasetSchema, DbExecuteOutcome, DbPageRequest,
    DbRowsError, DbValue, ErrorKind,
};
use scada_server::{BatchFuture, BatchRecorder, DatasetError, DatasetReader, DatasetRows, MaySend};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::async_runtime::block_on;
use tauri::Manager;
use tokio::sync::Semaphore;

const HUB: &str = "1c20ad2f-6e6b-4e68-9a1f-4c2b3d5e6f70";

/// The pages after the first come one a permit.
struct Key(Semaphore);

impl BatchRecorder for Key {
    fn hub_id(&self) -> &str {
        HUB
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
            "page": { "key": ["id"], "filters": [{ "column": "id", "ops": ["eq"] }],
                "maxPageSize": 1, "sorts": [[{ "column": "id", "direction": "asc" }]] },
        });
        Box::pin(async { Ok(serde_json::from_value(schema).unwrap()) })
    }
    fn page<'a>(
        &'a self,
        _: &'a DbDatasetSchema,
        request: &'a DbPageRequest,
    ) -> BatchFuture<'a, Result<DatasetRows, DbRowsError>> {
        Box::pin(async move {
            let after = request.cursor.as_deref().map(|at| at.parse().unwrap());
            if after.is_some() {
                self.0.acquire().await.unwrap().forget();
            }
            let id: i32 = after.unwrap_or(0) + 1;
            Ok(DatasetRows {
                rows: vec![vec![DbValue::Int32(id)]],
                next_cursor: (id < 3).then(|| id.to_string()),
            })
        })
    }
}

fn query(key: &str) -> Value {
    json!({"hubId": HUB, "key": key, "name": "batches", "contractVersion": "v-1",
        "args": [], "filters": [], "sort": 0})
}

fn picked(file: Option<std::path::PathBuf>) -> FixtureList {
    FixtureList {
        file,
        meanwhile: Mutex::new(None),
    }
}

#[test]
fn a_list_is_shown_and_an_administrator_saves_it() {
    let dir = TempDir::new();
    let (app, webview) = app(&dir, runtime_mode(&dir), "runtime");
    let call = |command: &str, args: Value| invoke(&webview, command, args);
    let rows = || call("server_dataset_export_rows", json!({})).unwrap();
    let file = dir.0.join("list.csv");
    std::fs::write(&file, "old").unwrap();
    app.manage(picked(Some(file.clone())));

    assert_eq!(
        call("server_datasets", json!({})),
        Err(json!({"kind": "noKey"}))
    );
    let key = Arc::new(Key(Semaphore::new(0)));
    let server = app.state::<ServerHost>();
    block_on(server.with_core(|core| {
        core.set_batch_recorder(Some(key.clone()));
        Ok(())
    }))
    .unwrap();
    let names = call("server_datasets", json!({})).unwrap();
    assert_eq!(names["hubId"], json!(HUB));
    assert_eq!(names["names"], json!(["batches"]));
    let shown = names["key"].as_str().unwrap();
    let query = || query(shown);
    let export = || call("server_dataset_export", json!({"query": query()}));
    let list = call("server_dataset", json!({"name": "batches"})).unwrap();
    assert_eq!(list["columns"][0]["type"], json!("int32"));
    assert_eq!(list["page"]["maxPageSize"], json!(1));
    assert_eq!(
        call(
            "server_dataset_page",
            json!({"query": query(), "cursor": null})
        ),
        Ok(json!({"rows": [["1"]], "next": {"token": "1", "pageSize": 1}}))
    );
    let mut of_text = query();
    of_text["filters"] = json!([{"column": "id", "op": "eq", "value": "x"}]);
    assert_eq!(
        call(
            "server_dataset_page",
            json!({"query": of_text, "cursor": null})
        ),
        Err(json!({"kind": "condition", "name": "id"}))
    );

    // In operation: anyone reads, an Admin saves.
    let auth = app.state::<AuthState>();
    let desktop = auth.get().unwrap();
    operate(desktop);
    assert!(call("server_datasets", json!({})).is_ok());
    assert_eq!(export(), Err(json!("unauthorized")));
    assert!(block_on(desktop.login("viewer", PASSWORD)).unwrap().success);
    assert_eq!(export(), Err(json!("forbidden")));
    assert!(block_on(desktop.login("chief", PASSWORD)).unwrap().success);
    assert_eq!(rows(), Value::Null);

    // What changes while the dialog is open.
    let meanwhile = |change: Box<dyn FnOnce() + Send>| {
        let fixture = app.state::<FixtureList>();
        *fixture.meanwhile.lock().unwrap() = Some(change);
    };
    let nothing_written = || {
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "old");
        assert_eq!(rows(), Value::Null);
    };
    // Logged out, or another Admin's session.
    for (next, reason) in [(None, "unauthorized"), (Some("second"), "auth_changed")] {
        let handle = app.handle().clone();
        meanwhile(Box::new(move || {
            let auth = handle.state::<AuthState>();
            let desktop = auth.get().unwrap();
            block_on(desktop.logout()).unwrap();
            if let Some(next) = next {
                assert!(block_on(desktop.login(next, PASSWORD)).unwrap().success);
            }
        }));
        assert_eq!(export(), Err(json!(reason)), "{next:?}");
        nothing_written();
        assert!(block_on(desktop.login("chief", PASSWORD)).unwrap().success);
    }
    // Logged out while the export waits for the host.
    let (held, holds) = std::sync::mpsc::channel();
    let handle = app.handle().clone();
    meanwhile(Box::new(move || {
        let of = handle.clone();
        std::thread::spawn(move || {
            block_on(of.state::<ServerHost>().hold_host(|| {
                held.send(()).unwrap();
                std::thread::sleep(Duration::from_millis(500));
                let auth = of.state::<AuthState>();
                block_on(auth.get().unwrap().logout()).unwrap();
            }));
        });
        holds.recv().unwrap();
    }));
    assert_eq!(export(), Err(json!("unauthorized")));
    nothing_written();
    assert!(block_on(desktop.login("chief", PASSWORD)).unwrap().success);

    // `then` once the first page is written and the second is waited for.
    let while_written = |then: &dyn Fn()| {
        std::thread::scope(|scope| {
            let written = scope.spawn(export);
            for _ in 0..400 {
                if rows() == json!(1) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            assert_eq!(rows(), json!(1));
            then();
            written.join().unwrap()
        })
    };
    let stopped = while_written(&|| {
        assert_eq!(export(), Err(json!({"kind": "exporting"})));
        call("server_dataset_export_cancel", json!({})).unwrap();
    });
    assert_eq!(stopped, Err(json!({"kind": "cancelled"})));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "old");
    assert_eq!(rows(), Value::Null);
    // Nothing is left to stop, and the next one is not stopped by it.
    call("server_dataset_export_cancel", json!({})).unwrap();
    let written = while_written(&|| key.0.add_permits(2));
    assert_eq!(written, Ok(json!({"rows": 3})));
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(text, "\u{feff}id\r\n1\r\n2\r\n3\r\n");

    // Another key of the same Hub while the dialog is open.
    std::fs::write(&file, "old").unwrap();
    let handle = app.handle().clone();
    meanwhile(Box::new(move || {
        let server = handle.state::<ServerHost>();
        block_on(server.with_core(|core| {
            core.set_batch_recorder(Some(Arc::new(Key(Semaphore::new(9)))));
            Ok(())
        }))
        .unwrap();
    }));
    assert_eq!(export(), Err(json!({"kind": "keyChanged"})));
    nothing_written();
    block_on(server.stop());
}

#[test]
fn nothing_is_written_when_no_file_is_picked_or_on_a_shared_terminal() {
    let dir = TempDir::new();
    let (local, webview) = app(&dir, runtime_mode(&dir), "runtime");
    local.manage(picked(None));
    let export = json!({"query": query("k")});
    let picked = invoke(&webview, "server_dataset_export", export.clone());
    assert_eq!(picked, Ok(Value::Null));
    let rows = invoke(&webview, "server_dataset_export_rows", json!({}));
    assert_eq!(rows, Ok(Value::Null));
    block_on(local.state::<ServerHost>().stop());

    let dir = TempDir::new();
    scada_server::save_connection_setting(
        &dir.0,
        &scada_server::ConnectionSetting::Shared {
            url: "http://127.0.0.1:9".into(),
            service_id: "0190a0b0-0000-7000-8000-000000000001".parse().unwrap(),
            certificate_fingerprint: None,
            terminal_id: None,
        },
    )
    .unwrap();
    let (shared, webview) = app(&dir, runtime_mode(&dir), "runtime");
    for (command, args) in [
        ("server_datasets", json!({})),
        ("server_dataset", json!({"name": "batches"})),
        (
            "server_dataset_page",
            json!({"query": query("k"), "cursor": null}),
        ),
        ("server_dataset_export", export),
    ] {
        let refused = invoke(&webview, command, args).unwrap_err();
        assert_eq!(refused["code"], json!("not_embedded"), "{command}");
    }
    block_on(shared.state::<ServerHost>().stop());
}

/// What the screen tells apart (`datasets.ts`).
#[test]
fn a_refusal_of_the_list_is_told_by_its_kind() {
    let too_large = DatasetError::TooLarge { page_size: Some(2) };
    let refusal = crate::dataset::DatasetRefusal::from(too_large);
    assert_eq!(
        serde_json::to_value(refusal).unwrap(),
        json!({"kind": "tooLarge", "pageSize": 2})
    );
}
