//! `dataset.rs` with a stand-in for the Hub's list.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use super::*;

const HUB: &str = "hub-1";

/// `count` rows, and the answers that come instead of a page.
struct Hub {
    count: usize,
    schema: Value,
    instead: Mutex<VecDeque<DbRowsError>>,
    /// More rows than this are too large.
    fits: u32,
    asked: Mutex<Vec<DbPageRequest>>,
    /// Asked to stop once this many pages were asked for.
    stop: Option<(usize, Arc<DatasetExport>)>,
}

fn field(name: &str, data_type: &str, nullable: bool) -> Value {
    json!({ "name": name, "type": data_type, "nullable": nullable,
        "maxBytes": (data_type == "string").then_some(64),
        "precision": (data_type == "decimal").then_some(8),
        "scale": (data_type == "decimal").then_some(2) })
}

fn hub(count: usize) -> Hub {
    Hub {
        count,
        schema: json!({
            "name": "batches", "contractVersion": "v-1", "mode": "page", "maxRows": 4,
            "operations": ["schema", "rows"],
            "args": [field("line", "string", true)],
            "columns": [field("id", "int64", false), field("note", "string", true)],
            "page": { "key": ["id"], "maxPageSize": 4,
                "filters": [{ "column": "id", "ops": ["gte", "isNull"] }],
                "sorts": [[{ "column": "id", "direction": "asc" }]] },
        }),
        instead: Mutex::default(),
        fits: 500,
        asked: Mutex::default(),
        stop: None,
    }
}

fn rejected(code: &str) -> DbRowsError {
    DbRowsError::Rejected { code: code.into() }
}

impl Hub {
    fn failing(self, errors: &[DbRowsError]) -> Self {
        self.instead.lock().unwrap().extend(errors.iter().cloned());
        self
    }
    /// Where each page asked for began.
    fn begins(&self) -> Vec<Option<String>> {
        let asked = self.asked.lock().unwrap();
        asked.iter().map(|request| request.cursor.clone()).collect()
    }
}

impl DatasetReader for Hub {
    fn names(&self) -> BatchFuture<'_, Result<Vec<String>, ErrorKind>> {
        Box::pin(async { Ok(vec!["recipe".into(), "batches".into()]) })
    }

    fn dataset<'a>(&'a self, _: &'a str) -> BatchFuture<'a, Result<DbDatasetSchema, ErrorKind>> {
        Box::pin(async { Ok(serde_json::from_value(self.schema.clone()).unwrap()) })
    }

    fn page<'a>(
        &'a self,
        _: &'a DbDatasetSchema,
        request: &'a DbPageRequest,
    ) -> BatchFuture<'a, Result<DatasetRows, DbRowsError>> {
        Box::pin(async move {
            let asked = {
                let mut asked = self.asked.lock().unwrap();
                asked.push(request.clone());
                asked.len()
            };
            if let Some((_, export)) = self.stop.as_ref().filter(|(at, _)| *at == asked) {
                export.cancel();
            }
            let size = request.page_size.unwrap();
            if size > self.fits {
                return Err(rejected("result_too_large"));
            }
            // The page itself comes first, so that a file is begun.
            if request.cursor.is_some() {
                if let Some(error) = self.instead.lock().unwrap().pop_front() {
                    return Err(error);
                }
            }
            let from: usize = request.cursor.as_ref().map_or(0, |c| c.parse().unwrap());
            let to = (from + size as usize).min(self.count);
            let row = |n: usize| {
                let note = match n {
                    0 => DbValue::Null,
                    n => DbValue::String(format!("n{n}")),
                };
                vec![DbValue::Int64(n as i64), note]
            };
            Ok(DatasetRows {
                rows: (from..to).map(row).collect(),
                next_cursor: (to < self.count).then(|| to.to_string()),
            })
        })
    }
}

fn query() -> DatasetQuery {
    serde_json::from_value(json!({
        "hubId": HUB, "key": "k-1", "name": "batches", "contractVersion": "v-1",
        "args": [{ "name": "line", "value": null }], "filters": [], "sort": 0,
    }))
    .unwrap()
}

fn of(hub: &Hub) -> Source<'_> {
    Source {
        reader: hub,
        hub_id: HUB,
        key: "k-1",
        registered: &|| true,
    }
}

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("scada-dataset-{}", Uuid::now_v7()));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn file(&self) -> PathBuf {
        self.0.join("list.csv")
    }
    fn names(&self) -> Vec<String> {
        let files = std::fs::read_dir(&self.0).unwrap();
        files
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn write(hub: &Hub, dir: &Dir) -> Result<u64, DatasetError> {
    let progress = DatasetExport::default();
    let done = export(&of(hub), &query(), &dir.file(), &progress).await;
    done.map(|done| done.rows)
}

fn csv(count: usize) -> String {
    let rows = (0..count).map(|n| match n {
        0 => "0,\r\n".to_owned(),
        n => format!("{n},n{n}\r\n"),
    });
    format!("\u{feff}id,note\r\n{}", rows.collect::<String>())
}

#[tokio::test]
async fn the_screen_reads_page_after_page_of_the_list_it_showed() {
    let hub = hub(6);
    let known = names(&of(&hub)).await.unwrap();
    assert_eq!(known.names, ["batches", "recipe"]);
    let shown = list(&of(&hub), "batches").await.unwrap();
    assert_eq!(shown.contract_version, "v-1");

    let first = page(&of(&hub), &query(), None).await.unwrap();
    assert_eq!(first.rows.len(), 4);
    assert_eq!(first.rows[0], [Some("0".into()), None]);
    let last = page(&of(&hub), &query(), first.next).await.unwrap();
    assert_eq!(last.rows[1], [Some("5".into()), Some("n5".into())]);
    assert!(last.next.is_none());

    let mut other = query();
    other.hub_id = "hub-2".into();
    let refused = page(&of(&hub), &other, None).await.err();
    assert_eq!(refused, Some(DatasetError::OtherHub));
    other = query();
    other.key = "k-0".into();
    let refused = page(&of(&hub), &other, None).await.err();
    assert_eq!(refused, Some(DatasetError::KeyChanged));
    other = query();
    other.contract_version = "v-0".into();
    let refused = page(&of(&hub), &other, None).await.err();
    assert_eq!(refused, Some(DatasetError::Changed));
}

#[tokio::test]
async fn a_page_too_large_is_asked_for_with_fewer_rows_and_goes_on_so() {
    let mut hub = hub(4);
    hub.fits = 1;
    let first = page(&of(&hub), &query(), None).await.unwrap();
    assert_eq!(first.rows.len(), 1);
    let next = first.next.unwrap();
    assert_eq!(next.page_size, 1);
    page(&of(&hub), &query(), Some(next)).await.unwrap();
    let sizes: Vec<_> = {
        let asked = hub.asked.lock().unwrap();
        asked.iter().map(|request| request.page_size).collect()
    };
    assert_eq!(sizes, [Some(4), Some(2), Some(1), Some(1)]);
}

/// Later rows may be larger than those of the pages before.
#[tokio::test]
async fn a_later_page_too_large_is_reached_from_the_first_with_fewer_rows() {
    let hub = hub(9).failing(&[rejected("result_too_large")]);
    let source = of(&hub);
    let first = page(&source, &query(), None).await.unwrap();
    let refused = page(&source, &query(), first.next).await.err();
    let page_size = Some(2);
    assert_eq!(refused, Some(DatasetError::TooLarge { page_size }));
    let again = DatasetCursor {
        token: None,
        page_size: 2,
    };
    let first = page(&source, &query(), Some(again)).await.unwrap();
    assert_eq!((first.rows.len(), hub.begins().last()), (2, Some(&None)));
    let second = page(&source, &query(), first.next).await.unwrap();
    assert_eq!(second.rows[0][0].as_deref(), Some("2"));

    let mut never = self::hub(9);
    never.fits = 0;
    let refused = page(&of(&never), &query(), None).await.err();
    assert_eq!(refused, Some(DatasetError::TooLarge { page_size: None }));
}

/// The key is taken off while the page number `at` is asked for.
#[tokio::test(start_paused = true)]
async fn nothing_is_read_or_finished_with_a_key_taken_off() {
    let dir = Dir::new();
    std::fs::write(dir.file(), "old").unwrap();
    // The first, a later and the last page, and one that would be asked again.
    for (at, errors) in [
        (1, vec![]),
        (2, vec![]),
        (3, vec![]),
        (2, vec![rejected("busy")]),
    ] {
        let hub = hub(9).failing(&errors);
        let registered = || hub.asked.lock().unwrap().len() < at;
        let source = Source {
            registered: &registered,
            ..of(&hub)
        };
        let progress = DatasetExport::default();
        let stopped = export(&source, &query(), &dir.file(), &progress).await;
        assert_eq!(stopped, Err(DatasetError::KeyChanged));
        assert_eq!(hub.begins().len(), at);
        assert_eq!(std::fs::read_to_string(dir.file()).unwrap(), "old");
        assert_eq!(dir.names(), ["list.csv"]);
        // Nor is an answer that came late shown.
        let late = page(&source, &query(), None).await.err();
        assert_eq!(late, Some(DatasetError::KeyChanged));
        assert_eq!(hub.begins().len(), at);
    }
}

#[tokio::test]
async fn only_a_list_can_be_shown() {
    let mut hub = hub(1);
    hub.schema["mode"] = json!("zeroOrOne");
    let refused = list(&of(&hub), "batches").await.err();
    assert_eq!(refused, Some(DatasetError::NotAList));
}

#[tokio::test]
async fn a_condition_goes_as_its_columns_type_or_not_at_all() {
    let hub = hub(1);
    let ask = |op: &str, value: Option<&str>| {
        let mut query = query();
        query.filters = vec![DatasetFilter {
            column: "id".into(),
            op: op.into(),
            value: value.map(str::to_owned),
        }];
        query
    };
    let big = i64::MAX.to_string();
    page(&of(&hub), &ask("gte", Some(&big)), None)
        .await
        .unwrap();
    page(&of(&hub), &ask("isNull", None), None).await.unwrap();
    let sent: Vec<_> = {
        let asked = hub.asked.lock().unwrap();
        asked.iter().map(|r| r.filters[0].op.clone()).collect()
    };
    let bound = DbFilterOp::Gte(DbValue::Int64(i64::MAX));
    assert_eq!(sent, [bound, DbFilterOp::IsNull]);
    let wrong = DatasetError::Condition { name: "id".into() };
    for (op, value) in [
        ("gte", Some("1.5")),
        ("gte", None),
        ("isNull", Some("1")),
        ("like", Some("1")),
    ] {
        let refused = page(&of(&hub), &ask(op, value), None).await.err();
        assert_eq!(refused.as_ref(), Some(&wrong), "{op}");
    }
    assert_eq!(hub.begins().len(), 2);
}

#[tokio::test]
async fn a_file_has_every_page_and_replaces_the_one_there() {
    let dir = Dir::new();
    std::fs::write(dir.file(), "old").unwrap();
    assert_eq!(write(&hub(9), &dir).await, Ok(9));
    assert_eq!(std::fs::read_to_string(dir.file()).unwrap(), csv(9));
    assert_eq!(dir.names(), ["list.csv"]);

    assert_eq!(write(&hub(0), &dir).await, Ok(0));
    assert_eq!(std::fs::read_to_string(dir.file()).unwrap(), csv(0));
}

/// Whatever stops it, the file there before stays and nothing else is left.
#[tokio::test(start_paused = true)]
async fn a_file_that_is_not_whole_is_never_there() {
    let dir = Dir::new();
    std::fs::write(dir.file(), "old").unwrap();
    let expired = rejected("cursor_expired");
    let lost = DbRowsError::Transport;
    let cases = [
        (vec![rejected("contract_changed")], DatasetError::Changed),
        (vec![rejected("unauthorized")], DatasetError::Refused),
        (vec![DbRowsError::Protocol], DatasetError::Protocol),
        (vec![lost; 4], DatasetError::Unreachable),
        (vec![expired; 3], DatasetError::Expired),
    ];
    for (errors, told) in cases {
        let hub = hub(9).failing(&errors);
        assert_eq!(write(&hub, &dir).await, Err(told));
        assert_eq!(std::fs::read_to_string(dir.file()).unwrap(), "old");
        assert_eq!(dir.names(), ["list.csv"]);
    }

    let progress = Arc::new(DatasetExport::default());
    let mut hub = hub(9);
    hub.stop = Some((2, Arc::clone(&progress)));
    let stopped = export(&of(&hub), &query(), &dir.file(), &progress).await;
    assert_eq!(stopped, Err(DatasetError::Cancelled));
    assert_eq!(dir.names(), ["list.csv"]);

    let missing = dir.0.join("missing").join("list.csv");
    let progress = DatasetExport::default();
    let failed = export(&of(&hub), &query(), &missing, &progress).await;
    assert!(matches!(failed, Err(DatasetError::File { .. })));
}

#[tokio::test(start_paused = true)]
async fn a_page_that_did_not_come_is_asked_for_again() {
    let dir = Dir::new();
    let hub = hub(6).failing(&[rejected("busy"), DbRowsError::Transport]);
    assert_eq!(write(&hub, &dir).await, Ok(6));
    assert_eq!(std::fs::read_to_string(dir.file()).unwrap(), csv(6));
    let again = Some("4".to_owned());
    assert_eq!(hub.begins(), [None, again.clone(), again.clone(), again]);
}

#[tokio::test]
async fn a_file_is_begun_anew_without_the_rows_already_read() {
    let dir = Dir::new();
    let expired = rejected("cursor_expired");
    let hub_1 = hub(6).failing(&[expired.clone(), expired]);
    assert_eq!(write(&hub_1, &dir).await, Ok(6));
    assert_eq!(std::fs::read_to_string(dir.file()).unwrap(), csv(6));

    let mut large = hub(6);
    large.fits = 1;
    assert_eq!(write(&large, &dir).await, Ok(6));
    assert_eq!(std::fs::read_to_string(dir.file()).unwrap(), csv(6));
}

#[test]
fn a_value_is_written_so_that_it_reads_back() {
    let text = |value: &str| DbValue::String(value.into());
    let cases = [
        (DbValue::Null, None, ""),
        (text(""), Some(""), "\"\""),
        (text("=1+1"), Some("=1+1"), "'=1+1"),
        (text("\t=1"), Some("\t=1"), "'\t=1"),
        (text("a,\"b\"\n"), Some("a,\"b\"\n"), "\"a,\"\"b\"\"\n\""),
        (DbValue::Bool(true), Some("true"), "true"),
        (DbValue::Int64(i64::MIN), None, "-9223372036854775808"),
        (DbValue::Decimal("-1.50".into()), Some("-1.50"), "-1.50"),
        (DbValue::Float32(0.1), Some("0.1"), "0.1"),
        (DbValue::Float64(12.0), Some("12"), "12"),
        (DbValue::Float64(1e300), Some("1e300"), "1e300"),
    ];
    for (value, shown, written) in cases {
        if shown.is_some() {
            assert_eq!(cell(&value).as_deref(), shown);
        }
        assert_eq!(csv_field(&value), written);
    }
    // The same moment, whatever the zone of this computer.
    let utc = "2026-12-19T01:00:00.123456Z";
    let written = csv_field(&DbValue::Timestamp(utc.into()));
    let back = chrono::NaiveDateTime::parse_from_str(&written, "%Y-%m-%d %H:%M:%S%.f").unwrap();
    let back = back.and_local_timezone(Local).earliest().unwrap();
    assert_eq!(back, DateTime::parse_from_rfc3339(utc).unwrap());
}
