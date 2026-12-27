//! The batch records of the automations (S10b B2, server-automation design
//! §4.5) through the public core with a mock Hub and a mock recorder: what is
//! read in groups, what is stored before it is sent, and when nothing is.
//!
//! The clock is paused, so [`settle`] sees all that a change causes.
mod support;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use banto_tagclient::{ErrorKind, ReadValue, TagClientConnectionState};
use scada_server::{
    AutomationApplyError, BatchAnswer, BatchEntry, BatchFuture, BatchId, BatchRecorder, BatchRow,
    ExecutionLease, ExecutionState, HubAnswer, HubIdFuture, HubWrite, HubWriteFuture, HubWriter,
    ReadTogetherError, RunOutcome, RunRecord, ServerCore, WriteValue, AUTOMATION_DB,
    BATCH_ID_CHANGED, BATCH_ID_NOT_EXACT, HUB_SETTINGS_CHANGED, RUN_INTERRUPTED,
    UNSUPPORTED_ACTION,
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

/// The Hub, the PLC behind it and the database.
#[derive(Clone)]
struct Plant {
    reader: MockReader,
    writes: Arc<Mutex<Vec<String>>>,
    entries: Arc<Mutex<Vec<BatchEntry>>>,
    answer: Arc<Mutex<BatchAnswer>>,
    /// Holds the answer of the database.
    hold: Arc<Mutex<Option<Arc<Semaphore>>>>,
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
        let reader = MockReader::connected();
        reader.set_status(Ok(status(HUB_A)));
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
            reader,
            writes: Arc::default(),
            entries: Arc::default(),
            answer: Arc::new(Mutex::new(BatchAnswer::Recorded)),
            hold: Arc::default(),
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
    fn entries(&self) -> Vec<BatchEntry> {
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
        Box::pin(async { Ok(Some(HUB_A.to_owned())) })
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

impl BatchRecorder for Plant {
    fn record(&self, entry: BatchEntry) -> BatchFuture {
        self.entries.lock().unwrap().push(entry);
        let answer = self.answer.lock().unwrap().clone();
        let hold = self.hold.lock().unwrap().clone();
        Box::pin(async move {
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
    core.apply_automations(&project.to_string(), "sha256:1", "管理者")
        .await
        .map(|_| ())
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
        assert_eq!(entry.run_id, run.id);
        assert_eq!(entry.command, "batch_log");
        assert_eq!(entry.batch_id, BatchId::Int(42));
        assert_eq!(entry.triggered_at_ms, run.triggered_at_ms);
        assert_eq!(entry.hub_id, HUB_A);
        assert_eq!(entry.values.len(), COLUMNS);
        for (i, value) in entry.values.iter().enumerate() {
            assert_eq!(value.column, format!("c{i}"));
            assert_eq!(value.value, WriteValue::Num(i as f64));
        }
        assert_eq!(plant.writes(), ["DONE=1"]);
        assert_eq!((run.outcome, run.writes), (RunOutcome::Succeeded, 0));
        let batch = batch.expect("stored");
        assert_eq!(batch.batch_id, BatchId::Int(42));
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
    let reason = || "db".to_owned();
    *plant.answer.lock().unwrap() = BatchAnswer::NotRecorded { reason: reason() };
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.writes(), ["ERR=3", "NG=1"]);
    let kept = |core: &ServerCore| {
        let (run, batch) = last(core);
        let batch = batch.expect("stored");
        assert!(batch.sent_at_ms.is_some());
        assert_eq!(batch.values.map(|v| v.len()), Some(COLUMNS));
        (run.outcome, run.reason)
    };
    assert_eq!(kept(&core), (RunOutcome::Failed, Some(reason())));
    plant.set("REQ", 0.0).await;
    plant.writes();

    *plant.answer.lock().unwrap() = BatchAnswer::Unknown { reason: reason() };
    plant.entries();
    plant.set("REQ", 1.0).await;
    // Neither `done` nor `ng`, and not sent again.
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert!(plant.writes().is_empty());
    assert_eq!(plant.entries().len(), 1);
    assert_eq!(state(&core), Some(ExecutionState::Uncertain));
    assert_eq!(kept(&core), (RunOutcome::Uncertain, Some(reason())));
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
        assert_eq!(batch.sent_at_ms, None);
        assert_eq!(batch.values.map(|v| v.len()), Some(COLUMNS));
        assert!(plant.entries().is_empty());
        assert!(plant.writes().is_empty());
    }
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
            assert!(plant.entries().iter().all(|entry| entry.run_id != run.id));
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
    // To compare with the database.
    let batch = batch.expect("stored");
    assert!(batch.sent_at_ms.is_some());
    assert_eq!(batch.values.map(|v| v.len()), Some(COLUMNS));
    plant.set("REQ", 0.0).await;
    assert_eq!(state(&core), None);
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
    assert_eq!(last(&core).0.reason.as_deref(), Some(UNSUPPORTED_ACTION));
    assert_eq!(plant.writes(), ["ERR=3", "NG=1"]);
}
