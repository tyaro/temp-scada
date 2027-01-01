//! `batch_db.rs`: the check of the schema, the values as the database's types
//! and the meaning of the answers. The last test is the product's recorder
//! against a stand-in for the Hub on a socket.

use std::sync::{Arc, Mutex};

use banto_tagclient::{DbApiKey, Endpoint};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::*;
use crate::automation::dataset;

fn schema(id: Value, values: Value) -> DbCommandSchema {
    serde_json::from_value(json!({
        "name": "batch_log", "contractVersion": "v-1", "recordName": "line_a",
        "batchId": id, "values": values, "operations": ["schema", "execute"],
    }))
    .unwrap()
}

fn field(name: Option<&str>, data_type: &str) -> Value {
    json!({ "name": name, "type": data_type, "nullable": false,
        "maxBytes": (data_type == "string").then_some(4),
        "precision": (data_type == "decimal").then_some(5),
        "scale": (data_type == "decimal").then_some(2) })
}

fn check(id: (&str, &str), values: &[(&str, &str)]) -> Result<BatchTarget, String> {
    let names = ["a", "b", "c", "d"];
    let fields: Vec<Value> = values
        .iter()
        .zip(names)
        .map(|((db, _), name)| field(Some(name), db))
        .collect();
    let columns: Vec<BatchColumn> = values
        .iter()
        .zip(names)
        .map(|(_, name)| BatchColumn {
            column: name.into(),
            tag: name.to_uppercase(),
        })
        .collect();
    let tags = columns.iter().map(|c| c.tag.clone());
    let mut tags: HashMap<String, String> = tags
        .zip(values.iter().map(|(_, tag)| tag.to_string()))
        .collect();
    tags.insert("LOT".into(), id.1.into());
    let schema = schema(field(None, id.0), json!(fields));
    BatchTarget::of(&schema, "LOT", &columns, &tags).map_err(|all| all.join("\n"))
}

#[test]
fn a_tag_goes_only_into_a_type_that_holds_it() {
    let tags = [
        "bit", "i16", "u16", "i32", "u32", "i64", "u64", "f32", "f64", "string",
    ];
    let numbers = &tags[1..9];
    let cases: [(&str, &[&str]); 11] = [
        ("bool", &["bit"]),
        ("int16", &tags[1..7]),
        ("int32", &tags[1..7]),
        ("int64", &tags[1..7]),
        ("decimal", numbers),
        ("float32", &["i16", "u16", "f32"]),
        ("float64", numbers),
        ("string", &["string"]),
        ("timestamp", &[]),
        ("json", &[]),
        ("", &[]),
    ];
    for (db, taken) in cases {
        for tag in tags {
            let checked = check(("int32", "i32"), &[(db, tag)]);
            assert_eq!(checked.is_ok(), taken.contains(&tag), "{db} {tag}");
        }
    }
    let refused = check(("string", "i32"), &[]).unwrap_err();
    assert!(refused.contains("バッチの識別"), "{refused}");
    assert!(check(("string", "string"), &[]).is_ok());
}

#[test]
fn the_columns_are_all_those_of_the_command() {
    let schema = |operations: Value| {
        let mut schema = schema(
            field(None, "int32"),
            json!([field(Some("a"), "bool"), field(Some("b"), "float64")]),
        );
        schema.operations = serde_json::from_value(operations).unwrap();
        schema
    };
    let tags: HashMap<String, String> = [("LOT", "i32"), ("A", "bit"), ("B", "f32")]
        .map(|(tag, t)| (tag.to_owned(), t.to_owned()))
        .into();
    let check = |columns: &[&str], operations: Value| {
        let columns: Vec<BatchColumn> = columns
            .iter()
            .map(|name| BatchColumn {
                column: name.to_string(),
                tag: name.to_uppercase(),
            })
            .collect();
        BatchTarget::of(&schema(operations), "LOT", &columns, &tags).map_err(|all| all.join("\n"))
    };
    let both = || json!(["schema", "execute"]);
    // In the definition's order, not the schema's.
    let target = check(&["b", "a"], both()).unwrap();
    let columns: Vec<BatchType> = target.values.iter().map(|v| v.column).collect();
    assert_eq!(columns, [BatchType::Float64, BatchType::Bool]);
    let tags: Vec<&str> = target.values.iter().map(|v| v.tag.as_str()).collect();
    assert_eq!(tags, ["f32", "bit"]);
    assert_eq!(
        (
            target.contract_version.as_str(),
            target.record_name.as_str()
        ),
        ("v-1", "line_a")
    );
    assert!(check(&["a"], both()).unwrap_err().ends_with(": b"));
    assert!(check(&["a", "b", "c"], both())
        .unwrap_err()
        .contains("「c」"));
    assert!(check(&["a", "b"], json!(["schema"]))
        .unwrap_err()
        .contains("許可"));
}

#[test]
fn a_value_that_does_not_fit_is_not_changed_to_one_that_does() {
    use BatchType::*;
    let num = |t: BatchType, v: f64| t.value(&WriteValue::Num(v));
    assert_eq!(num(Int16, -32768.0), Some(DbValue::Int16(-32768)));
    assert_eq!(num(Int16, 32768.0), None);
    assert_eq!(num(Int32, 65535.0), Some(DbValue::Int32(65535)));
    assert_eq!(num(Int32, 1.5), None);
    assert_eq!(
        num(Int64, MAX_EXACT),
        Some(DbValue::Int64(MAX_EXACT as i64))
    );
    assert_eq!(num(Int64, MAX_EXACT + 1.0), None);
    assert_eq!(num(Float32, 0.5), Some(DbValue::Float32(0.5)));
    assert_eq!(num(Float32, 1e300), None);
    assert_eq!(num(Float32, 1e-50), None);
    assert_eq!(num(Float32, 0.0), Some(DbValue::Float32(0.0)));
    assert_eq!(num(Float64, 1e300), Some(DbValue::Float64(1e300)));
    for t in [Int64, Float32, Float64] {
        assert_eq!(num(t, f64::NAN), None);
        assert_eq!(num(t, f64::INFINITY), None);
    }
    assert_eq!(num(Bool, 1.0), None);
    assert_eq!(
        Bool.value(&WriteValue::Bool(true)),
        Some(DbValue::Bool(true))
    );
    let text = String { max_bytes: Some(4) };
    // Bytes, not characters.
    assert!(text.value(&WriteValue::Text("赤1".into())).is_some());
    assert!(text.value(&WriteValue::Text("赤赤".into())).is_none());

    let decimal = |v: f64| match num(
        Decimal {
            precision: 5,
            scale: 2,
        },
        v,
    ) {
        Some(DbValue::Decimal(text)) => text,
        None => "-".into(),
        other => panic!("{other:?}"),
    };
    assert_eq!(decimal(11.25), "11.25");
    assert_eq!(decimal(f64::from(0.1_f32)), "0.10");
    assert_eq!(decimal(-0.001), "0.00");
    assert_eq!(decimal(-7.0), "-7.00");
    assert_eq!(decimal(999.99), "999.99");
    // Rounded first.
    assert_eq!(decimal(999.996), "-");
    assert_eq!(decimal(f64::NAN), "-");
    let small = |v| {
        num(
            Decimal {
                precision: 2,
                scale: 2,
            },
            v,
        )
    };
    assert_eq!(small(0.25), Some(DbValue::Decimal("0.25".into())));
    assert_eq!(small(1.0), None);
    let whole = num(
        Decimal {
            precision: 3,
            scale: 0,
        },
        12.0,
    );
    assert_eq!(whole, Some(DbValue::Decimal("12".into())));

    // An integer the Hub's numbers may have changed goes into no column.
    let next = MAX_EXACT + 1.0;
    for column in [
        Int64,
        Float64,
        Decimal {
            precision: 20,
            scale: 0,
        },
    ] {
        let from = |tag: &str, v: f64| {
            let tag = tag.to_owned();
            BatchFit { column, tag }
                .value(&WriteValue::Num(v))
                .is_some()
        };
        for tag in ["i64", "u64"] {
            assert!(from(tag, MAX_EXACT) && !from(tag, next), "{column:?}");
        }
        assert!(!from("i64", -next));
        // Not one that is a float itself.
        assert_eq!(from("f64", next), column != Int64);
    }

    assert!(Int16.batch_id(&BatchId::Int(40_000)).is_none());
    assert_eq!(
        Int32.batch_id(&BatchId::Int(40_000)),
        Some(DbBatchId::int32(40_000))
    );
    assert!(Int64.batch_id(&BatchId::Text("1".into())).is_none());
    assert!(text.batch_id(&BatchId::Text("".into())).is_none());
    assert!(text.batch_id(&BatchId::Text("00001".into())).is_none());
    assert!(text.batch_id(&BatchId::Text("0001".into())).is_some());
}

#[test]
fn an_answer_says_whether_the_batch_is_done_waits_or_is_for_a_user() {
    use DbExecuteOutcome::{Duplicate, Failed, NotSent, Rejected, Success, Unknown};
    let again = |reason: &str| Answered::Again(reason.into());
    let stopped = |reason: &str| Answered::Stopped(reason.into());
    let held = |reason: &str, unknown| Answered::Held {
        reason: reason.into(),
        unknown,
    };
    let manual = |outcome| super::answered(outcome, false);
    // The same whether it may be sent again or not.
    let answered = |outcome: DbExecuteOutcome| {
        let answer = manual(outcome.clone());
        assert_eq!(super::answered(outcome, true), answer);
        answer
    };
    let failed = |code: &str| answered(Failed { code: code.into() });
    assert_eq!(answered(Success), Answered::Recorded);
    let duplicate = |content| Duplicate { content };
    assert_eq!(
        answered(duplicate(DbDuplicateContent::Match)),
        Answered::Recorded
    );
    assert_eq!(
        answered(duplicate(DbDuplicateContent::Mismatch)),
        held("batch_duplicate_differs", false)
    );
    assert_eq!(
        answered(duplicate(DbDuplicateContent::NotReported)),
        held("batch_duplicate", false)
    );
    let unverified = duplicate(DbDuplicateContent::Unverified);
    assert_eq!(
        manual(unverified.clone()),
        held("batch_duplicate_unverified", false)
    );
    assert_eq!(
        super::answered(unverified, true),
        again("batch_duplicate_unverified")
    );
    assert_eq!(failed("invalid_request"), held("db_invalid_request", false));
    for code in [
        "contract_changed",
        "schema_changed",
        "unauthorized",
        "forbidden",
    ] {
        assert_eq!(failed(code), stopped(&format!("db_{code}")));
    }
    for code in ["registration_stopped", "database_error", "timeout", "new"] {
        assert_eq!(failed(code), again(&format!("db_{code}")));
    }
    // One of this server's codes too.
    let early = Rejected {
        code: "internal".into(),
    };
    assert_eq!(answered(early), again("db_internal"));
    assert_eq!(failed("a b"), again("db_refused"));
    assert_eq!(failed(""), again("db_refused"));
    let not_sent = |reason| answered(NotSent { reason });
    assert_eq!(not_sent(DbNotSentReason::Tls), again("hub_unreachable"));
    assert_eq!(
        not_sent(DbNotSentReason::ConnectionLost),
        again("hub_unreachable")
    );
    for (reason, told) in [
        (DbUnknownReason::ReportedByHub, "batch_result_unknown"),
        (DbUnknownReason::ResponseTimeout, "batch_answer_lost"),
    ] {
        let unknown = Unknown { reason, code: None };
        assert_eq!(manual(unknown.clone()), held(told, true));
        let resent = super::answered(unknown, true);
        assert_eq!(resent, Answered::Unsettled(told.into()));
    }
}

#[test]
fn only_a_command_that_says_so_may_be_sent_to_again() {
    let with = |resend: Option<&str>| {
        let mut schema = json!({
            "name": "batch_log", "contractVersion": "v-1", "recordName": "line_a",
            "batchId": field(None, "int32"), "values": [], "operations": ["execute"],
        });
        if let Some(resend) = resend {
            schema["resend"] = json!(resend);
        }
        let schema = serde_json::from_value(schema).unwrap();
        let tags = HashMap::from([("LOT".to_owned(), "i32".to_owned())]);
        BatchTarget::of(&schema, "LOT", &[], &tags).unwrap()
    };
    assert!(with(Some("automatic")).resend);
    for other in [None, Some("manual"), Some("later")] {
        assert!(!with(other).resend);
    }
    // Applied by a server that did not ask.
    let mut stored = serde_json::to_value(with(Some("automatic"))).unwrap();
    stored.as_object_mut().unwrap().remove("resend");
    assert!(
        !serde_json::from_value::<BatchTarget>(stored)
            .unwrap()
            .resend
    );
}

/// What is sent from the ledger is what was read.
#[test]
fn a_kept_batch_is_sent_as_it_was_read() {
    let types = [
        (BatchType::Bool, DbValue::Bool(true)),
        (BatchType::Int16, DbValue::Int16(-7)),
        (BatchType::Int32, DbValue::Int32(70_000)),
        (BatchType::Int64, DbValue::Int64(9_007_199_254_740_991)),
        (
            BatchType::Decimal {
                precision: 5,
                scale: 2,
            },
            DbValue::Decimal("-1.50".into()),
        ),
        (BatchType::Float32, DbValue::Float32(0.1)),
        (BatchType::Float32, DbValue::Float32(f32::MIN_POSITIVE)),
        (BatchType::Float32, DbValue::Float32(f32::MAX)),
        (BatchType::Float64, DbValue::Float64(0.1 + 0.2)),
        (
            BatchType::String { max_bytes: None },
            DbValue::String("赤".into()),
        ),
    ];
    for (column, value) in types {
        let json = serde_json::to_string(&sent(&value)).unwrap();
        let kept = serde_json::from_str(&json).unwrap();
        assert!(column.kept(&kept) == Some(value), "{json}");
    }
    for (column, id) in [
        (BatchType::Int16, BatchId::Int(12)),
        (BatchType::Int64, BatchId::Int(12)),
        (
            BatchType::String { max_bytes: None },
            BatchId::Text("012".into()),
        ),
    ] {
        let kept = sent_id(&id, column);
        assert!(column.kept_id(&kept).is_some());
        assert!(column.kept_id(&kept) == column.batch_id(&id));
    }
}

/// Answers one request per connection and keeps what came.
async fn hub(answers: Vec<(u16, Value)>) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let came: Arc<Mutex<Vec<String>>> = Arc::default();
    let kept = Arc::clone(&came);
    tokio::spawn(async move {
        for (status, body) in answers {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let whole = |request: &[u8]| {
                let text = String::from_utf8_lossy(request).to_lowercase();
                let Some((head, body)) = text.split_once("\r\n\r\n") else {
                    return false;
                };
                let length = head.split("content-length: ").nth(1);
                let length = length.and_then(|l| l.lines().next()?.parse().ok());
                body.len() >= length.unwrap_or(0)
            };
            while !whole(&request) {
                if stream.read_buf(&mut request).await.unwrap() == 0 {
                    break;
                }
            }
            kept.lock()
                .unwrap()
                .push(String::from_utf8(request).unwrap());
            let body = body.to_string();
            let answer = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\n\
                 content-length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(answer.as_bytes()).await;
        }
    });
    (url, came)
}

#[tokio::test]
async fn the_product_sends_what_was_checked_once_and_only_when_it_may() {
    let command = json!({
        "name": "batch_log", "contractVersion": "v-1", "recordName": "line_a",
        "batchId": field(None, "int32"),
        "values": [field(Some("a"), "decimal"), field(Some("b"), "bool")],
        "operations": ["schema", "execute"],
    });
    let done = json!({
        "contractVersion": "v-1", "correlationId": "run-1", "outcome": "success",
    });
    let refused = json!({ "outcome": "failed" });
    let (url, came) = hub(vec![
        (200, command),
        (403, refused.clone()),
        (200, refused),
        (200, done),
    ])
    .await;
    let key = DbApiKey::new(format!("bdb_{}", "0".repeat(64))).unwrap();
    let client = DbClient::new(Endpoint::new(&url).unwrap(), key).unwrap();
    let recorder = HubBatchRecorder::new("hub-1".into(), client);
    let schema = recorder.schema("batch_log").await.unwrap();
    let forbidden = recorder.schema("batch_log").await;
    assert_eq!(forbidden.unwrap_err(), ErrorKind::DbCommandForbidden);

    let columns = ["a", "b"].map(|name| BatchColumn {
        column: name.into(),
        tag: name.to_uppercase(),
    });
    let tags = [("LOT", "u16"), ("A", "f32"), ("B", "bit")]
        .map(|(tag, t)| (tag.to_owned(), t.to_owned()))
        .into();
    let target = BatchTarget::of(&schema, "LOT", &columns, &tags).unwrap();
    let values =
        [("a", WriteValue::Num(1.5)), ("b", WriteValue::Bool(true))].map(|(column, value)| {
            BatchValue {
                column: column.into(),
                value,
            }
        });
    let request = target
        .request("run-1", &BatchId::Int(42), 1_766_106_000_123, &values)
        .unwrap();
    let kept = target.entry("batch_log", &BatchId::Int(42), &request);
    // The connection is there, and nothing is sent.
    let no: MaySend = Box::new(|| Box::pin(async { false }));
    let cancelled = recorder.record("batch_log", &request, no).await;
    let reason = DbNotSentReason::Cancelled;
    assert_eq!(cancelled, DbExecuteOutcome::NotSent { reason });

    let yes: MaySend = Box::new(|| Box::pin(async { true }));
    let stored = recorder.record("batch_log", &request, yes).await;
    assert_eq!(stored, DbExecuteOutcome::Success);
    let came = came.lock().unwrap();
    assert_eq!(came.len(), 4);
    assert_eq!(came[2], "");
    let (head, body) = came[3].split_once("\r\n\r\n").unwrap();
    assert!(head.starts_with("POST /api/v1/db-commands/batch_log/execute "));
    assert_eq!(
        serde_json::from_str::<Value>(body).unwrap(),
        json!({
            "contractVersion": "v-1", "correlationId": "run-1", "recordName": "line_a",
            "batchId": 42, "triggeredAt": "2025-12-19T01:00:00.123Z",
            "values": { "a": "1.50", "b": true },
        })
    );
    same_as_sent(&kept, body);
}

fn same_as_sent(kept: &BatchEntry, body: &str) {
    let body: Value = serde_json::from_str(body).unwrap();
    assert_eq!(kept.batch_id, body["batchId"]);
    let values = kept
        .values
        .iter()
        .map(|v| (v.column.clone(), v.value.clone()));
    let values: serde_json::Map<std::string::String, Value> = values.collect();
    assert_eq!(Value::Object(values), body["values"]);
}

/// Every type, as the client puts it on the wire.
#[tokio::test]
async fn the_ledger_keeps_what_is_sent() {
    let (url, came) = hub(vec![(200, json!({}))]).await;
    let key = DbApiKey::new(format!("bdb_{}", "0".repeat(64))).unwrap();
    let client = DbClient::new(Endpoint::new(&url).unwrap(), key).unwrap();
    let fit = |column, tag: &str| BatchFit {
        column,
        tag: tag.into(),
    };
    let num = WriteValue::Num;
    let columns = [
        (fit(BatchType::Int16, "i16"), num(-3.0)),
        (fit(BatchType::Int64, "i64"), num(MAX_EXACT)),
        (
            fit(
                BatchType::Decimal {
                    precision: 5,
                    scale: 2,
                },
                "f32",
            ),
            num(1.234),
        ),
        (fit(BatchType::Float32, "f32"), num(f64::from(0.1_f32))),
        (fit(BatchType::Float64, "f64"), num(0.1 + 0.2)),
        (
            fit(BatchType::String { max_bytes: None }, "string"),
            WriteValue::Text("赤".into()),
        ),
    ];
    let values: Vec<BatchValue> = columns
        .iter()
        .enumerate()
        .map(|(i, (_, value))| BatchValue {
            column: format!("c{i}"),
            value: value.clone(),
        })
        .collect();
    let target = BatchTarget {
        contract_version: "v-1".into(),
        resend: false,
        record_name: "line_a".into(),
        batch_id: fit(BatchType::Int64, "i64"),
        values: columns.map(|(fit, _)| fit).into(),
        done_id: None,
    };
    let id = BatchId::Int(42);
    let request = target.request("run-1", &id, 1, &values).unwrap();
    let kept = target.entry("batch_log", &id, &request);
    let sent: Vec<&Value> = kept.values.iter().map(|v| &v.value).collect();
    let max = json!("9007199254740991");
    let float = json!(0.1 + 0.2);
    assert_eq!(
        sent,
        [
            &json!(-3),
            &max,
            &json!("1.23"),
            &json!(0.1),
            &float,
            &json!("赤")
        ]
    );
    let _ = client
        .execute("batch_log", &request, || async { true })
        .await;
    let came = came.lock().unwrap();
    same_as_sent(&kept, came[0].split_once("\r\n\r\n").unwrap().1);
}

/// The product's reader, page after page.
#[tokio::test]
async fn the_list_is_read_with_the_same_key() {
    let of = |name: &str, data_type: &str| {
        let mut field = field(Some(name), data_type);
        let field = field.as_object_mut().unwrap();
        field.retain(|_, value| !value.is_null());
        json!(field)
    };
    let schema = json!({
        "name": "batches", "contractVersion": "v-1", "mode": "page", "maxRows": 1,
        "maxFilters": 256, "operations": ["schema", "rows"], "args": [],
        "columns": [of("id", "int64"), of("weight", "decimal")],
        "page": { "key": ["id"], "filters": [], "maxPageSize": 1,
            "sorts": [[{ "column": "id", "direction": "asc" }]] },
    });
    let page = |id: &str, next: Value| {
        json!({ "contractVersion": "v-1", "nextCursor": next,
            "rows": [{ "weight": "1.50", "id": id }] })
    };
    let (url, came) = hub(vec![
        (
            200,
            json!([{ "name": "batches", "contractVersion": "v-1" }]),
        ),
        (200, schema.clone()),
        (200, page("7", json!("next"))),
        (200, schema),
        (200, page("8", Value::Null)),
    ])
    .await;
    let key = DbApiKey::new(format!("bdb_{}", "0".repeat(64))).unwrap();
    let client = DbClient::new(Endpoint::new(&url).unwrap(), key).unwrap();
    let recorder = HubBatchRecorder::new("hub-1".into(), client);
    let registered = crate::automation::Registered {
        recorder: std::sync::Arc::new(recorder),
        key: "k-1".into(),
    };
    let source = dataset::Source::of(Some(&registered), &|| true).unwrap();
    let known = dataset::names(&source).await.unwrap();
    assert_eq!(known.names, ["batches"]);
    let query: dataset::DatasetQuery = serde_json::from_value(json!({
        "hubId": "HUB-1", "key": "k-1", "name": "batches", "contractVersion": "v-1",
        "args": [], "filters": [], "sort": 0,
    }))
    .unwrap();
    let first = dataset::page(&source, &query, None).await.unwrap();
    let text = |text: &str| Some(text.to_owned());
    assert_eq!(first.rows, [[text("7"), text("1.50")]]);
    let last = dataset::page(&source, &query, first.next).await;
    let last = last.unwrap();
    assert_eq!(last.rows, [[text("8"), text("1.50")]]);
    assert!(last.next.is_none());
    let came = came.lock().unwrap();
    let (head, body) = came[4].split_once("\r\n\r\n").unwrap();
    assert!(head.starts_with("POST /api/v1/datasets/batches/rows "));
    let mut body: Value = serde_json::from_str(body).unwrap();
    assert!(body["correlationId"].take().is_string());
    assert_eq!(
        body,
        json!({ "contractVersion": "v-1", "correlationId": null, "args": {}, "pageSize": 1,
            "sort": [{ "column": "id", "direction": "asc" }], "cursor": "next" })
    );
}
