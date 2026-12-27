//! The batch records of the automations (S10b B2, server-automation design
//! §4.5) through the public core with a mock Hub and a mock recorder: what is
//! read in groups, what is stored before it is sent, and when nothing is.
//!
//! The clock is paused, so [`settle`] sees all that a change causes.
mod support;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use banto_tagclient::{
    DbBatchId, DbCommandRequest, DbCommandSchema, DbExecuteOutcome, DbNotSentReason,
    DbUnknownReason, DbValue, ErrorKind, ReadValue, TagClientConnectionState,
};
use scada_server::{
    AutomationApplyError, BatchFuture, BatchRecorder, BatchRow, ExecutionLease, ExecutionState,
    HubAnswer, HubIdFuture, HubWrite, HubWriteFuture, HubWriter, MaySend, ReadTogetherError,
    RunOutcome, RunRecord, ServerCore, WriteValue, AUTOMATION_DB, BATCH_ANSWER_LOST,
    BATCH_CONTRACT_CHANGED, BATCH_DUPLICATE, BATCH_ID_CHANGED, BATCH_ID_NOT_EXACT, BATCH_NO_KEY,
    BATCH_TAG_TYPE_CHANGED, BATCH_VALUE_NOT_FIT, HUB_SETTINGS_CHANGED, RUN_INTERRUPTED,
};
use serde_json::{json, Value};
use support::reader::{catalog_json, status_json, MockReader};
use support::{TempProfile, HUB_A, HUB_B};
use tokio::sync::Semaphore;

const A1: &str = "0199f900-0000-7000-8000-000000000001";
/// So many that they are read in two groups.
const COLUMNS: usize = 100;

fn status(hub_id: &str) -> banto_tagclient::HubStatus {
    let mut status = status_json(Some(hub_id), true);
    let capabilities = status["capabilities"].as_array_mut().unwrap();
    capabilities.push(json!("read_now_together_v1"));
    serde_json::from_value(status).unwrap()
}

type Change = fn(&Plant);

/// The Hub, the PLC behind it and the database.
#[derive(Clone)]
struct Plant {
    hub: &'static str,
    reader: MockReader,
    writes: Arc<Mutex<Vec<String>>>,
    entries: Arc<Mutex<Vec<DbCommandRequest>>>,
    schema: Arc<Mutex<DbCommandSchema>>,
    answer: Arc<Mutex<DbExecuteOutcome>>,
    /// Holds the answer of the database.
    hold: Arc<Mutex<Option<Arc<Semaphore>>>>,
    /// What changes while the next record waits for its connection.
    connect: Arc<Mutex<Option<Change>>>,
}

fn good(tag: &str) -> ReadValue {
    match tag {
        "REQ" => ReadValue::Bool(true),
        "LOT" => ReadValue::Num(42.0),
        _ => ReadValue::Num(tag[1..].parse().unwrap()),
    }
}

fn all_good(tags: &[String]) -> Result<Vec<ReadValue>, ReadTogetherError> {
    Ok(tags.iter().map(|tag| good(tag)).collect())
}

impl Plant {
    fn new() -> Self {
        Self::of(HUB_A)
    }

    fn of(hub: &'static str) -> Self {
        let reader = MockReader::answering(Ok(status(hub)));
        let values: Vec<String> = (0..COLUMNS).map(|i| format!("V{i}")).collect();
        let mut names = vec!["REQ", "DONE", "NG", "ERR", "LOT"];
        names.extend(values.iter().map(String::as_str));
        let mut catalog = catalog_json(&names);
        for i in 0..3 {
            catalog["tags"][i]["data_type"] = json!("bit");
        }
        for i in 3..5 {
            catalog["tags"][i]["data_type"] = json!("i32");
        }
        reader.script().catalog = serde_json::from_value(catalog).unwrap();
        let plant = Self {
            hub,
            reader,
            writes: Arc::default(),
            entries: Arc::default(),
            schema: Arc::new(Mutex::new(schema())),
            answer: Arc::new(Mutex::new(DbExecuteOutcome::Success)),
            hold: Arc::default(),
            connect: Arc::default(),
        };
        plant.read_as(|_, _, tags| all_good(tags));
        for bit in ["REQ", "DONE", "NG"] {
            plant.put(bit, 0.0);
        }
        plant
    }

    /// What the reads in groups answer, by how many came before since now.
    fn read_as(
        &self,
        answer: impl Fn(&Plant, usize, &[String]) -> Result<Vec<ReadValue>, ReadTogetherError>
            + Send
            + Sync
            + 'static,
    ) {
        let plant = self.clone();
        let mut script = self.reader.script();
        script.together_reads.clear();
        script.together = Some(Arc::new(move |before, tags| answer(&plant, before, tags)));
    }

    fn reads(&self) -> usize {
        self.reader.script().together_reads.len()
    }

    fn put(&self, tag: &str, v: f64) {
        self.reader.script().read_values.insert(tag.into(), v);
        self.reader.set_value(tag, v);
    }

    async fn set(&self, tag: &str, v: f64) {
        self.put(tag, v);
        settle().await;
    }

    /// The writes to the PLC since the last call.
    fn writes(&self) -> Vec<String> {
        std::mem::take(&mut *self.writes.lock().unwrap())
    }

    /// What the database was sent since the last call.
    fn entries(&self) -> Vec<DbCommandRequest> {
        std::mem::take(&mut *self.entries.lock().unwrap())
    }

    fn start(&self, profile: &TempProfile) -> ServerCore {
        let core = ServerCore::start(profile.config()).unwrap();
        core.set_batch_recorder(Some(Arc::new(self.clone())));
        core.set_hub_reader(Some(self.reader.reader()));
        core.set_hub_writer(Some(Arc::new(self.clone())));
        core
    }

    /// A core with the batch record applied, its request seen off.
    async fn running(&self, profile: &TempProfile) -> ServerCore {
        let core = self.start(profile);
        apply(&core).await.expect("applied");
        resubscribed().await;
        core
    }
}

impl HubWriter for Plant {
    fn hub_id(&self) -> HubIdFuture {
        let hub = self.hub.to_owned();
        Box::pin(async { Ok(Some(hub)) })
    }

    fn write(&self, write: HubWrite) -> HubWriteFuture {
        let v = match write.value {
            WriteValue::Bool(v) => f64::from(u8::from(v)),
            WriteValue::Num(v) => v,
            WriteValue::Text(_) => panic!("no automation writes a text"),
        };
        self.writes
            .lock()
            .unwrap()
            .push(format!("{}={v}", write.target));
        self.put(&write.target, v);
        Box::pin(async { HubAnswer::Accepted { audit_id: None } })
    }
}

/// The DB Command: its values are of the type `float32`.
fn schema() -> DbCommandSchema {
    let field = |name: Option<String>, data_type: &str| json!({ "name": name, "type": data_type, "nullable": false });
    let values: Vec<Value> = (0..COLUMNS)
        .map(|i| field(Some(format!("c{i}")), "float32"))
        .collect();
    serde_json::from_value(json!({
        "name": "batch_log", "contractVersion": "v-1", "recordName": "line_a",
        "batchId": field(None, "int16"), "values": values,
        "operations": ["schema", "execute"],
    }))
    .unwrap()
}

impl BatchRecorder for Plant {
    fn hub_id(&self) -> &str {
        self.hub
    }

    fn schema<'a>(
        &'a self,
        command: &'a str,
    ) -> BatchFuture<'a, Result<DbCommandSchema, ErrorKind>> {
        assert_eq!(command, "batch_log");
        let schema = self.schema.lock().unwrap().clone();
        Box::pin(async { Ok(schema) })
    }

    fn record<'a>(
        &'a self,
        command: &'a str,
        request: &'a DbCommandRequest,
        may_send: MaySend<'a>,
    ) -> BatchFuture<'a, DbExecuteOutcome> {
        assert_eq!(command, "batch_log");
        Box::pin(async move {
            // The wait for the connection.
            let connect = self.connect.lock().unwrap().take();
            if let Some(change) = connect {
                change(self);
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            if !may_send().await {
                let reason = DbNotSentReason::Cancelled;
                return DbExecuteOutcome::NotSent { reason };
            }
            self.entries.lock().unwrap().push(request.clone());
            let answer = self.answer.lock().unwrap().clone();
            let hold = self.hold.lock().unwrap().clone();
            if let Some(hold) = hold {
                hold.acquire().await.unwrap().forget();
            }
            answer
        })
    }
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(100)).await;
}

async fn resubscribed() {
    tokio::time::sleep(scada_server::SWITCH_LIMIT + Duration::from_secs(1)).await;
}

async fn apply(core: &ServerCore) -> Result<(), AutomationApplyError> {
    core.apply_automations(&project(), "sha256:1", "管理者")
        .await
        .map(|_| ())
}

fn project() -> String {
    let mut project: Value = serde_json::from_str(include_str!(
        "../../../examples/read-presentation.project.json"
    ))
    .unwrap();
    let values: Vec<Value> = (0..COLUMNS)
        .map(|i| json!({ "column": format!("c{i}"), "tag": format!("V{i}") }))
        .collect();
    project["automations"] = json!([{
        "id": A1, "name": "記録", "enabled": true,
        "trigger": { "kind": "risingEdge", "tag": "REQ" },
        "handshake": {
            "done": "DONE", "ng": "NG", "errorCode": "ERR", "requestOffTimeoutMs": 30000,
        },
        "action": {
            "kind": "batchRecord", "command": "batch_log", "batchId": "LOT", "values": values,
        },
    }]);
    project.to_string()
}

fn last(core: &ServerCore) -> (RunRecord, Option<BatchRow>) {
    let run = core.automation_runs(1).unwrap().pop().expect("a run");
    let batch = core.automation_batch(&run.id).unwrap();
    (run, batch)
}

fn runs(core: &ServerCore) -> usize {
    core.automation_runs(100).unwrap().len()
}

fn state(core: &ServerCore) -> Option<ExecutionState> {
    let open = core.open_automation_executions().unwrap();
    open.first().map(|open| open.state)
}

#[tokio::test(start_paused = true)]
async fn a_batch_is_read_in_groups_recorded_and_answered() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    for _ in 0..2 {
        plant.read_as(|_, _, tags| all_good(tags));
        plant.set("REQ", 1.0).await;
        let groups = plant.reader.script().together_reads.clone();
        let sizes: Vec<usize> = groups.iter().map(Vec::len).collect();
        assert_eq!(sizes, [64, 40]);
        assert!(groups.iter().all(|g| g[..2] == ["REQ", "LOT"]));

        let (run, batch) = last(&core);
        let entry = plant.entries().pop().expect("sent");
        assert_eq!(entry.correlation_id, run.id);
        assert_eq!(entry.contract_version, "v-1");
        assert_eq!(entry.record_name, "line_a");
        assert!(entry.batch_id == DbBatchId::int16(42));
        assert_eq!(entry.values.len(), COLUMNS);
        for (i, value) in entry.values.iter().enumerate() {
            assert!(value == &(format!("c{i}"), DbValue::Float32(i as f32)));
        }
        assert_eq!(plant.writes(), ["DONE=1"]);
        assert_eq!((run.outcome, run.writes), (RunOutcome::Succeeded, 0));
        let batch = batch.expect("stored");
        assert_eq!(batch.batch_id, json!(42));
        assert_eq!(
            (batch.contract_version, batch.record_name),
            ("v-1".into(), "line_a".into())
        );
        assert!(batch.sent_at_ms.is_some());
        // The database has them.
        assert_eq!(batch.values, None);

        plant.set("REQ", 0.0).await;
        assert_eq!(plant.writes(), ["DONE=0"]);
        assert_eq!(state(&core), None);
    }
    assert_eq!(runs(&core), 2);
}

#[tokio::test(start_paused = true)]
async fn what_was_sent_is_kept_when_it_was_not_recorded_or_is_not_known() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    let kept = |core: &ServerCore| {
        let (run, batch) = last(core);
        let batch = batch.expect("stored");
        assert!(batch.sent_at_ms.is_some());
        assert_eq!(batch.values.map(|v| v.len()), Some(COLUMNS));
        (run.outcome, run.reason)
    };
    let code = "busy".to_owned();
    for (answer, error_code, reason) in [
        (DbExecuteOutcome::Failed { code }, 3, "db_busy"),
        (DbExecuteOutcome::Duplicate, 6, BATCH_DUPLICATE),
    ] {
        *plant.answer.lock().unwrap() = answer;
        plant.set("REQ", 1.0).await;
        assert_eq!(plant.writes(), [format!("ERR={error_code}"), "NG=1".into()]);
        assert_eq!(kept(&core), (RunOutcome::Failed, Some(reason.into())));
        plant.set("REQ", 0.0).await;
        plant.writes();
    }

    *plant.answer.lock().unwrap() = DbExecuteOutcome::Unknown {
        reason: DbUnknownReason::ConnectionLost,
        code: None,
    };
    plant.entries();
    plant.set("REQ", 1.0).await;
    // Neither `done` nor `ng`, and not sent again.
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert!(plant.writes().is_empty());
    assert_eq!(plant.entries().len(), 1);
    assert_eq!(state(&core), Some(ExecutionState::Uncertain));
    let lost = Some(BATCH_ANSWER_LOST.to_owned());
    assert_eq!(kept(&core), (RunOutcome::Uncertain, lost));
    plant.set("REQ", 0.0).await;
    assert_eq!(state(&core), None);
}

/// Whatever is found while reading: nothing is stored nor sent, and the PLC
/// is told with this code.
#[tokio::test(start_paused = true)]
async fn a_batch_not_read_whole_is_not_recorded() {
    type Change = fn(&Plant, &mut [ReadValue]) -> Option<ErrorKind>;
    let cases: [(&str, u8, Change); 8] = [
        (BATCH_ID_CHANGED, 2, |_, read| {
            read[1] = ReadValue::Num(43.0);
            None
        }),
        (BATCH_ID_NOT_EXACT, 2, |_, read| {
            read[1] = ReadValue::Num(9_007_199_254_740_992.0);
            None
        }),
        ("read_not_one_request", 2, |_, _| {
            Some(ErrorKind::ReadNotOneRequest)
        }),
        ("read_failed", 2, |_, _| Some(ErrorKind::ReadFailed)),
        (HUB_SETTINGS_CHANGED, 5, |_, _| {
            Some(ErrorKind::ReadTargetChanged)
        }),
        ("hub_unreachable", 5, |_, _| Some(ErrorKind::Transport)),
        (HUB_SETTINGS_CHANGED, 5, |plant, _| {
            plant.reader.script().catalog.revision += 1;
            None
        }),
        (HUB_SETTINGS_CHANGED, 5, |plant, _| {
            plant.reader.script().catalog.run_id = Some(99);
            None
        }),
    ];
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    for (reason, code, change) in cases {
        // Only the second group finds it.
        plant.read_as(move |plant, before, tags| {
            let mut read = all_good(tags)?;
            match (before == 1).then(|| change(plant, &mut read)).flatten() {
                Some(kind) => Err(ReadTogetherError::Failed(kind)),
                None => Ok(read),
            }
        });
        plant.set("REQ", 1.0).await;
        assert_eq!(plant.reads(), 2, "{reason}");
        let (run, batch) = last(&core);
        assert_eq!(run.reason.as_deref(), Some(reason));
        assert_eq!((run.outcome, batch), (RunOutcome::Failed, None));
        assert_eq!(plant.writes(), [format!("ERR={code}"), "NG=1".into()]);
        plant.set("REQ", 0.0).await;
        assert_eq!(plant.writes(), ["NG=0"], "{reason}");
        assert_eq!(state(&core), None);
    }
    assert!(plant.entries().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_hub_that_cannot_read_together_is_not_asked() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    let old = support::reader::hub_status(Some(HUB_A), true);
    plant.reader.set_status(Ok(old));
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.reads(), 0);
    let reason = last(&core).0.reason;
    assert_eq!(reason.as_deref(), Some("read_not_supported"));
    assert_eq!(plant.writes(), ["ERR=2", "NG=1"]);
}

/// Another Hub answers from the second group on.
#[tokio::test(start_paused = true)]
async fn a_batch_of_two_hubs_is_not_recorded() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    plant.read_as(|plant, before, tags| {
        if before == 1 {
            plant.reader.set_status(Ok(status(HUB_B)));
        }
        all_good(tags)
    });
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.reads(), 2);
    assert!(plant.entries().is_empty());
    assert!(plant.writes().is_empty());
    assert_eq!(last(&core).0.outcome, RunOutcome::Failed);
}

/// The read says the request is off before the subscription does: it is not
/// answered, nor taken again as if it were the next one.
#[tokio::test(start_paused = true)]
async fn a_request_read_off_is_not_answered_and_waits_for_the_next() {
    for off_in in 0..2 {
        let (profile, plant) = (TempProfile::new(), Plant::new());
        let core = plant.running(&profile).await;
        plant.read_as(move |_, before, tags| {
            let mut read = all_good(tags)?;
            read[0] = ReadValue::Bool(before != off_in);
            Ok(read)
        });
        plant.set("REQ", 1.0).await;
        tokio::time::sleep(Duration::from_secs(10)).await;
        assert_eq!(runs(&core), 1);
        // No more is read: a later group that fails would hide it.
        assert_eq!(plant.reads(), off_in + 1);
        assert_eq!(last(&core).0.reason.as_deref(), Some("request_withdrawn"));
        assert!(plant.writes().is_empty());
        assert_eq!(state(&core), Some(ExecutionState::Ng));

        plant.set("REQ", 0.0).await;
        assert_eq!(state(&core), None);
        assert!(plant.writes().is_empty());
        assert!(plant.entries().is_empty());
        plant.read_as(|_, _, tags| all_good(tags));
        plant.set("REQ", 1.0).await;
        assert_eq!(plant.writes(), ["DONE=1"]);
        assert_eq!(plant.entries().len(), 1);
    }
}

/// The values were read whole, but the request fell or the values were lost
/// before the record was sent: what was read stays, noted as not sent.
#[tokio::test(start_paused = true)]
async fn a_request_lost_while_reading_is_not_recorded() {
    type Change = fn(&Plant);
    let cases: [(Change, &str); 2] = [
        (|plant| plant.put("REQ", 0.0), "request_withdrawn"),
        (
            |plant| {
                let lost = TagClientConnectionState::Reconnecting;
                plant.reader.set_connection(lost, None);
            },
            "request_unknown",
        ),
    ];
    for (change, reason) in cases {
        let (profile, plant) = (TempProfile::new(), Plant::new());
        let core = plant.running(&profile).await;
        plant.read_as(move |plant, before, tags| {
            if before == 1 {
                change(plant);
            }
            all_good(tags)
        });
        plant.set("REQ", 1.0).await;
        let (run, batch) = last(&core);
        assert_eq!(run.reason.as_deref(), Some(reason));
        let batch = batch.expect("stored");
        assert_eq!((batch.sent_at_ms, run.batch_sent), (None, Some(false)));
        assert_eq!(batch.values.map(|v| v.len()), Some(COLUMNS));
        assert!(plant.entries().is_empty());
        assert!(plant.writes().is_empty());
    }
}

/// The same while the record waits for its connection.
#[tokio::test(start_paused = true)]
async fn a_request_lost_while_connecting_is_not_recorded() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    *plant.connect.lock().unwrap() = Some(|plant| {
        plant.put("REQ", 0.0);
    });
    plant.set("REQ", 1.0).await;
    let (run, batch) = last(&core);
    assert_eq!(run.reason.as_deref(), Some("request_withdrawn"));
    assert_eq!(run.outcome, RunOutcome::Failed);
    assert!(batch.expect("stored").values.is_some());
    assert!(plant.entries().is_empty());
    assert!(plant.writes().is_empty());
    assert_eq!(state(&core), None);
}

#[tokio::test(start_paused = true)]
async fn a_value_its_column_does_not_hold_is_not_recorded() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    for (tag, value) in [("LOT", 40_000.0), ("V70", 1e300)] {
        plant.read_as(move |_, _, tags| {
            let read = |t: &String| {
                if t == tag {
                    ReadValue::Num(value)
                } else {
                    good(t)
                }
            };
            Ok(tags.iter().map(read).collect())
        });
        plant.set("REQ", 1.0).await;
        let (run, batch) = last(&core);
        assert_eq!(run.reason.as_deref(), Some(BATCH_VALUE_NOT_FIT));
        assert_eq!(batch, None);
        assert_eq!(plant.writes(), ["ERR=2", "NG=1"]);
        plant.set("REQ", 0.0).await;
        plant.writes();
    }
    assert!(plant.entries().is_empty());
}

/// The Hub's tag is of another type since the apply: what its column can hold
/// was checked for the old one. Other tags may change.
#[tokio::test(start_paused = true)]
async fn a_tag_of_another_type_than_applied_is_not_recorded() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    let retype = |tag: &str, to: &str| {
        let mut script = plant.reader.script();
        let row = script.catalog.tags.iter_mut();
        let row = row.into_iter().find(|t| t.external_name == tag).unwrap();
        std::mem::replace(&mut row.data_type, to.into())
    };
    for (tag, recorded) in [("V70", false), ("LOT", false), ("ERR", true)] {
        let before = retype(tag, "u16");
        plant.set("REQ", 1.0).await;
        assert_eq!(plant.entries().len(), usize::from(recorded), "{tag}");
        let (run, batch) = last(&core);
        if recorded {
            assert_eq!(plant.writes(), ["DONE=1"]);
        } else {
            assert_eq!(run.reason.as_deref(), Some(BATCH_TAG_TYPE_CHANGED));
            assert_eq!(batch, None);
            assert_eq!(plant.writes(), ["ERR=2", "NG=1"]);
        }
        plant.set("REQ", 0.0).await;
        plant.writes();
        retype(tag, &before);
    }
}

/// The Hub's version is another one: that is asked once, and nothing more is
/// read nor sent, also after a restart, until the definition is applied again.
#[tokio::test(start_paused = true)]
async fn a_changed_command_is_not_sent_to_before_the_next_apply() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let mut core = plant.running(&profile).await;
    let code = "contract_changed".to_owned();
    *plant.answer.lock().unwrap() = DbExecuteOutcome::Failed { code };
    for request in 0..3 {
        if request == 2 {
            core.stop();
            core = plant.start(&profile);
            resubscribed().await;
        }
        plant.read_as(|_, _, tags| all_good(tags));
        plant.set("REQ", 1.0).await;
        assert_eq!(plant.entries().len(), usize::from(request == 0));
        assert_eq!(plant.reads(), if request == 0 { 2 } else { 0 });
        let reason = last(&core).0.reason;
        assert_eq!(reason.as_deref(), Some(BATCH_CONTRACT_CHANGED));
        assert_eq!(plant.writes(), ["ERR=3", "NG=1"]);
        plant.set("REQ", 0.0).await;
        plant.writes();
        if request == 0 {
            // However many runs of others came since: this one is not kept.
            let db = rusqlite::Connection::open(profile.path().join(AUTOMATION_DB)).unwrap();
            db.execute_batch("DELETE FROM runs;").unwrap();
        }
    }
    *plant.answer.lock().unwrap() = DbExecuteOutcome::Success;
    apply(&core).await.unwrap();
    resubscribed().await;
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.entries().len(), 1);
    assert_eq!(plant.writes(), ["DONE=1"]);
}

/// What the apply fixed stays, also over a restart, whatever the DB Command
/// is now; the next apply takes that.
#[tokio::test(start_paused = true)]
async fn the_version_of_the_apply_is_the_one_sent() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    plant.running(&profile).await.stop();
    plant.schema.lock().unwrap().contract_version = "v-2".into();
    let core = plant.start(&profile);
    resubscribed().await;
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.entries()[0].contract_version, "v-1");
    plant.set("REQ", 0.0).await;

    plant.schema.lock().unwrap().values.pop();
    match apply(&core).await.unwrap_err() {
        AutomationApplyError::Invalid { message } => {
            assert!(message.contains("「c99」"), "{message}")
        }
        other => panic!("{other}"),
    }
    *plant.schema.lock().unwrap() = schema();
    plant.schema.lock().unwrap().contract_version = "v-2".into();
    apply(&core).await.unwrap();
    resubscribed().await;
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.entries()[0].contract_version, "v-2");
}

#[tokio::test(start_paused = true)]
async fn nothing_is_sent_that_could_not_be_stored() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    let db = rusqlite::Connection::open(profile.path().join(AUTOMATION_DB)).unwrap();
    // First the record itself, then the note that it is sent.
    for on in ["INSERT", "UPDATE"] {
        db.execute_batch(&format!(
            "CREATE TRIGGER refuse BEFORE {on} ON batches BEGIN SELECT RAISE(ABORT, 'no'); END;"
        ))
        .unwrap();
        plant.set("REQ", 1.0).await;
        assert!(plant.entries().is_empty(), "{on}");
        assert_eq!(last(&core).0.reason.as_deref(), Some("record_failed"));
        assert_eq!(plant.writes(), ["ERR=1", "NG=1"]);
        db.execute_batch("DROP TRIGGER refuse;").unwrap();
        plant.set("REQ", 0.0).await;
        plant.writes();
    }
}

/// Once armed, the next question whether the server executes is the one just
/// before the note that the record is sent: the ledger is then locked, and
/// the lock goes only after `change`.
struct LockedLease {
    profile: std::path::PathBuf,
    armed: Arc<AtomicBool>,
    allowed: Arc<AtomicBool>,
    change: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl ExecutionLease for LockedLease {
    fn may_execute(&self) -> bool {
        let allowed = self.allowed.load(Ordering::SeqCst);
        if self.armed.swap(false, Ordering::SeqCst) {
            let change = self.change.lock().unwrap().take().expect("once");
            let db = rusqlite::Connection::open(self.profile.join(AUTOMATION_DB)).unwrap();
            db.execute_batch("BEGIN IMMEDIATE;").unwrap();
            std::thread::spawn(move || {
                change();
                std::thread::sleep(Duration::from_millis(500));
                db.execute_batch("COMMIT;").unwrap();
            });
        }
        allowed
    }
}

/// What changes while the ledger waits to note that the record is sent. In
/// real time: the wait is SQLite's, and it holds two workers per case.
#[tokio::test(flavor = "multi_thread", worker_threads = 16)]
async fn a_change_while_the_ledger_waits_is_not_missed() {
    type Change = fn(&Plant, &AtomicBool);
    let cases: [(Change, &str); 4] = [
        (|plant, _| plant.put("REQ", 0.0), "request_withdrawn"),
        (
            |plant, _| {
                plant.put("REQ", 0.0);
                std::thread::sleep(Duration::from_millis(100));
                plant.put("REQ", 1.0);
            },
            "request_withdrawn",
        ),
        (
            |plant, _| {
                let lost = TagClientConnectionState::Reconnecting;
                plant.reader.set_connection(lost, None);
            },
            "request_unknown",
        ),
        (
            |_, allowed| allowed.store(false, Ordering::SeqCst),
            "not_executing",
        ),
    ];
    let mut tasks = tokio::task::JoinSet::new();
    for (change, reason) in cases {
        tasks.spawn(async move {
            let (profile, plant) = (TempProfile::new(), Plant::new());
            let core = plant.running(&profile).await;
            let armed = Arc::new(AtomicBool::new(false));
            let allowed = Arc::new(AtomicBool::new(true));
            let (changed, revoked) = (plant.clone(), Arc::clone(&allowed));
            core.set_execution_lease(Arc::new(LockedLease {
                profile: profile.path().to_owned(),
                armed: Arc::clone(&armed),
                allowed,
                change: Mutex::new(Some(Box::new(move || change(&changed, &revoked)))),
            }));
            plant.read_as(move |_, before, tags| {
                armed.store(before == 1, Ordering::SeqCst);
                all_good(tags)
            });
            plant.put("REQ", 1.0);
            tokio::time::sleep(Duration::from_secs(4)).await;
            // The next request, if one is on, is another run.
            let run = core.automation_runs(100).unwrap().pop().expect("a run");
            assert_eq!(run.reason.as_deref(), Some(reason));
            assert_eq!(run.outcome, RunOutcome::Failed);
            let batch = core.automation_batch(&run.id).unwrap().expect("stored");
            assert!(batch.sent_at_ms.is_some());
            assert!(batch.values.is_some());
            assert!(plant
                .entries()
                .iter()
                .all(|entry| entry.correlation_id != run.id));
            assert!(!plant.writes().contains(&"NG=1".to_owned()));
            core.stop();
        });
    }
    while let Some(ended) = tasks.join_next().await {
        ended.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn a_server_stopped_while_recording_does_not_send_again() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    *plant.hold.lock().unwrap() = Some(Arc::new(Semaphore::new(0)));
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.entries().len(), 1);
    assert_eq!(state(&core), Some(ExecutionState::Running));
    core.stop();

    *plant.hold.lock().unwrap() = None;
    let core = plant.start(&profile);
    resubscribed().await;
    assert!(plant.entries().is_empty());
    assert!(plant.writes().is_empty());
    let (run, batch) = last(&core);
    assert_eq!(run.outcome, RunOutcome::Uncertain);
    assert_eq!(run.reason.as_deref(), Some(RUN_INTERRUPTED));
    // To compare with the database, and to name to the Hub.
    assert_eq!(run.batch_sent, Some(true));
    assert_eq!(
        core.open_automation_executions().unwrap()[0].batch_sent,
        Some(true)
    );
    let shown = core.automation_batch_shown(&run.id).unwrap().unwrap();
    assert_eq!(shown.source_id, core.service_id().to_string());
    assert_eq!((&shown.run, Some(&shown.batch)), (&run, batch.as_ref()));
    assert_eq!(core.automation_batch_shown("other").unwrap(), None);
    let batch = batch.expect("stored");
    assert!(batch.sent_at_ms.is_some());
    assert_eq!(batch.values.map(|v| v.len()), Some(COLUMNS));
    plant.set("REQ", 0.0).await;
    assert_eq!(state(&core), None);
}

/// The answer lost on one Hub is looked into there, not on the one the
/// definition was applied to since.
#[tokio::test(start_paused = true)]
async fn a_batch_keeps_the_hub_it_was_sent_to() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    *plant.hold.lock().unwrap() = Some(Arc::new(Semaphore::new(0)));
    plant.set("REQ", 1.0).await;
    core.stop();

    let other = Plant::of(HUB_B);
    let core = other.running(&profile).await;
    let status = core.automation_status().unwrap();
    assert_eq!(status.hub_id.as_deref(), Some(HUB_B));
    assert_eq!(status.applied.unwrap().hub_id, HUB_B);
    let run = &status.uncertain_runs[0];
    assert_eq!(run.batch_sent, Some(true));
    let shown = core.automation_batch_shown(&run.id).unwrap().unwrap();
    assert_eq!(shown.hub_id.as_deref(), Some(HUB_A));
}

/// Stopped before it stored what to send: known not to be sent, after
/// another apply too.
#[tokio::test(start_paused = true)]
async fn a_batch_not_stored_is_known_unsent_after_another_apply() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    let _held = plant.reader.hold_next_status(Ok(status(HUB_A)));
    plant.set("REQ", 1.0).await;
    assert_eq!(last(&core).0.outcome, RunOutcome::Running);
    core.stop();

    let core = plant.start(&profile);
    resubscribed().await;
    let sent = |core: &ServerCore| {
        let status = core.automation_status().unwrap();
        let open = status.open_executions.first().map(|open| open.batch_sent);
        (open, status.uncertain_runs[0].batch_sent)
    };
    assert_eq!(sent(&core), (Some(Some(false)), Some(false)));
    plant.set("REQ", 0.0).await;
    apply(&core).await.expect("applied");
    assert_eq!(
        core.automation_status().unwrap().applied.unwrap().revision,
        2
    );
    assert_eq!(sent(&core), (None, Some(false)));
    assert!(plant.entries().is_empty());
}

#[tokio::test(start_paused = true)]
async fn without_a_recorder_nothing_is_applied_nor_read() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    core.set_batch_recorder(None);
    let refused = apply(&core).await.unwrap_err();
    assert!(matches!(refused, AutomationApplyError::Invalid { .. }));
    // The one applied before.
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.reads(), 0);
    assert_eq!(last(&core).0.reason.as_deref(), Some(BATCH_NO_KEY));
    assert_eq!(plant.writes(), ["ERR=5", "NG=1"]);
}

/// The key deleted (or registered anew) while the batch waits to be sent.
#[tokio::test(start_paused = true)]
async fn a_key_taken_off_sends_nothing_more() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    *plant.connect.lock().unwrap() = Some(|_| {});
    plant.put("REQ", 1.0);
    while plant.connect.lock().unwrap().is_some() {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    core.set_batch_recorder(None);
    settle().await;
    assert!(plant.entries().is_empty());
    assert_eq!(last(&core).0.reason.as_deref(), Some(BATCH_NO_KEY));
    assert_eq!(plant.writes(), ["ERR=5", "NG=1"]);
}

/// After an answer that was lost, with the server started again: the PLC's
/// next request goes on, the same batch is told as recorded before, and
/// what is not known stays so.
#[tokio::test(start_paused = true)]
async fn the_next_requests_go_on_after_a_result_that_is_not_known() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    *plant.answer.lock().unwrap() = DbExecuteOutcome::Unknown {
        reason: DbUnknownReason::ConnectionLost,
        code: None,
    };
    plant.set("REQ", 1.0).await;
    let sent = plant.entries().pop().expect("sent");
    let unknown = sent.correlation_id.clone();
    core.stop();

    // The request still on is not taken again.
    let core = plant.start(&profile);
    resubscribed().await;
    assert_eq!(state(&core), Some(ExecutionState::Uncertain));
    assert!(plant.entries().is_empty());
    plant.set("REQ", 0.0).await;
    assert_eq!(state(&core), None);
    assert!(plant.writes().is_empty());

    // The same batch: it had been recorded. Then the Hub takes none until
    // its administrator looked, and then the next one.
    let code = "registration_stopped".to_owned();
    for (answer, writes) in [
        (DbExecuteOutcome::Duplicate, ["ERR=6", "NG=1"].as_slice()),
        (DbExecuteOutcome::Failed { code }, &["ERR=3", "NG=1"]),
        (DbExecuteOutcome::Success, &["DONE=1"]),
    ] {
        *plant.answer.lock().unwrap() = answer;
        plant.set("REQ", 1.0).await;
        let next = plant.entries();
        assert_eq!(next.len(), 1);
        assert!(next[0].batch_id == sent.batch_id);
        assert_ne!(next[0].correlation_id, unknown);
        assert_eq!(plant.writes(), writes);
        plant.set("REQ", 0.0).await;
        plant.writes();
        assert_eq!(state(&core), None);
    }
    let runs = core.automation_runs(100).unwrap();
    let run = runs.iter().find(|run| run.id == unknown).unwrap();
    assert_eq!(run.outcome, RunOutcome::Uncertain);
    let batch = core.automation_batch(&unknown).unwrap().unwrap();
    assert_eq!(batch.values.map(|v| v.len()), Some(COLUMNS));
}

/// The key is deleted, or another one, between the check of the DB Commands
/// and the ledger: what was applied stays.
#[tokio::test(start_paused = true)]
async fn an_apply_checked_with_another_key_is_refused() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    let prepare = || core.prepare_automations(project(), "sha256:2".into());
    let revision = || core.applied_automations().unwrap().unwrap().revision;
    let before = revision();
    for key in [None, Some(plant.clone())] {
        core.set_batch_recorder(Some(Arc::new(plant.clone())));
        let prepared = prepare().await.unwrap();
        core.set_batch_recorder(key.map(|key| Arc::new(key) as Arc<dyn BatchRecorder>));
        let refused = core.store_automations(prepared, "管理者").unwrap_err();
        assert!(
            matches!(&refused, AutomationApplyError::Invalid { message } if message.contains("キーが変わりました")),
            "{refused}"
        );
        assert_eq!(revision(), before);
    }
    let prepared = prepare().await.unwrap();
    core.store_automations(prepared, "管理者").unwrap();
    assert_eq!(revision(), before + 1);
}

async fn tried(core: &ServerCore) -> Value {
    let trial = core.try_automation_batch(project(), A1.into()).await;
    serde_json::to_value(trial.expect("tried")).unwrap()
}

/// Before anything is applied and with the request off: read as a request
/// would be, beside the DB Command, and nothing is written anywhere.
#[tokio::test(start_paused = true)]
async fn a_batch_is_tried_without_a_request_or_a_trace() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.start(&profile);
    resubscribed().await;
    plant.read_as(|_, _, tags| {
        let value = |tag: &String| match tag.as_str() {
            "REQ" => ReadValue::Bool(false),
            "LOT" => ReadValue::Num(40_000.0),
            "V99" => ReadValue::Num(1e300),
            tag => good(tag),
        };
        Ok(tags.iter().map(value).collect())
    });
    let trial = tried(&core).await;
    assert_eq!(trial["hubId"], HUB_A);
    assert_eq!(
        trial["database"],
        json!({ "kind": "fits", "contractVersion": "v-1", "recordName": "line_a" })
    );
    let read = &trial["read"];
    assert_eq!(read["kind"], "read");
    let sizes: Vec<usize> = read["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| group["tags"].as_array().unwrap().len())
        .collect();
    assert_eq!(sizes, [64, 40]);
    assert_eq!(read["groups"][0].get("problem"), None);
    // The identity's column is an `int16`.
    assert_eq!(
        read["batchId"],
        json!({ "tag": "LOT", "value": 40_000.0, "fits": false })
    );
    assert_eq!(read["values"].as_array().unwrap().len(), COLUMNS);
    assert_eq!(
        read["values"][7],
        json!({ "tag": "V7", "value": 7.0, "fits": true })
    );
    assert_eq!(read["values"][99]["fits"], json!(false));

    assert!(plant.writes().is_empty() && plant.entries().is_empty());
    assert_eq!(runs(&core), 0);
    assert_eq!(core.applied_automations().unwrap(), None);
}

/// A group the Hub refuses is told with its tags, and the others are read.
#[tokio::test(start_paused = true)]
async fn a_trial_tells_the_groups_that_are_not_one_request() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.start(&profile);
    resubscribed().await;
    plant.read_as(|_, before, tags| match before {
        0 => Err(ReadTogetherError::Failed(ErrorKind::ReadNotOneRequest)),
        _ => all_good(tags),
    });
    let read = tried(&core).await["read"].take();
    assert_eq!(plant.reads(), 2);
    assert_eq!(read["groups"][0]["problem"], "read_not_one_request");
    assert_eq!(read["groups"][0]["tags"][2], "V0");
    assert_eq!(read["groups"][1].get("problem"), None);
    // The identity is in every group.
    assert_eq!(read["batchId"]["value"], json!(42.0));
    assert_eq!(read["values"][0], json!({ "tag": "V0" }));
    assert_eq!(read["values"][99]["value"], json!(99.0));

    type Change = fn(&Plant) -> ErrorKind;
    let cases: [(Change, &str); 3] = [
        (|_| ErrorKind::Transport, "hub_unreachable"),
        (|_| ErrorKind::ReadTargetChanged, HUB_SETTINGS_CHANGED),
        (
            |plant| {
                plant.reader.script().catalog.revision += 1;
                ErrorKind::ReadFailed
            },
            HUB_SETTINGS_CHANGED,
        ),
    ];
    for (change, reason) in cases {
        plant.read_as(move |plant, _, _| Err(ReadTogetherError::Failed(change(plant))));
        let read = tried(&core).await["read"].take();
        assert_eq!(read, json!({ "kind": "failed", "reason": reason }));
    }
}

/// All that differs from the DB Command is told at once; the reads do not
/// need it.
#[tokio::test(start_paused = true)]
async fn a_trial_tells_all_that_differs_from_the_command() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.start(&profile);
    resubscribed().await;
    {
        let mut schema = plant.schema.lock().unwrap();
        schema.values[0].name = Some("other".into());
        schema.values[1].data_type = "bool".into();
        schema.batch_id.data_type = "string".into();
    }
    let trial = tried(&core).await;
    let problems = trial["database"]["problems"].as_array().unwrap();
    for (problem, said) in problems.iter().zip(["バッチの識別", "c0", "c1", "other"]) {
        assert!(problem.as_str().unwrap().contains(said), "{problem}");
    }
    assert_eq!(problems.len(), 4);
    assert_eq!(
        trial["read"]["values"][5],
        json!({ "tag": "V5", "value": 5.0 })
    );

    core.set_batch_recorder(None);
    let trial = tried(&core).await;
    assert_eq!(trial["database"]["kind"], "differs");
    assert!(trial["database"]["problems"][0]
        .as_str()
        .unwrap()
        .contains("キー"));
    assert_eq!(trial["read"]["kind"], "read");

    let other = core.try_automation_batch(project(), "other".into()).await;
    assert!(matches!(other, Err(AutomationApplyError::Invalid { .. })));
    let mut catalog = plant.reader.script().catalog.clone();
    catalog.tags.retain(|tag| tag.external_name != "V3");
    plant.reader.script().catalog = catalog;
    let missing = core.try_automation_batch(project(), A1.into()).await;
    assert!(matches!(missing, Err(AutomationApplyError::Types { .. })));
}
