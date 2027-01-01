//! The batch records of the automations (S10b B2, server-automation design
//! §4.5) through the public core with a mock Hub and a mock recorder: what is
//! read in groups, what is kept before the PLC is answered, and what is sent of it.
//!
//! The clock is paused, so [`settle`] sees all that a change causes.
mod support;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use banto_tagclient::{
    CatalogTag, DbBatchId, DbCommandRequest, DbCommandSchema,
    DbDuplicateContent::{self, Match, Mismatch, NotReported, Unverified},
    DbExecuteOutcome, DbNotSentReason, DbResendPolicy, DbUnknownReason, DbValue, ErrorKind,
    ReadValue, TagClientConnectionState,
};
use scada_server::{
    AutomationApplyError, BatchFuture, BatchRecorder, BatchRow, BatchSending, BatchState,
    BatchesMoved, ErrorCode, ExecutionLease, ExecutionState, HubAnswer, HubIdFuture, HubWrite,
    HubWriteFuture, HubWriter, LedgerNumber, LedgerNumberStore, MaySend, MemoryLedgerNumbers,
    ReadTogetherError, ResendConfirmed, ResultWrite, RunOutcome, RunRecord, SameDestination,
    SendingStop, SendingStopReason, ServerCore, ServerError, ServiceId, WriteValue, AUTOMATION_DB,
    BATCH_ANSWER_LOST, BATCH_CONTRACT_CHANGED, BATCH_DUPLICATE, BATCH_DUPLICATE_DIFFERS,
    BATCH_DUPLICATE_UNVERIFIED, BATCH_ID_CHANGED, BATCH_ID_NOT_EXACT, BATCH_ID_ZERO,
    BATCH_KEPT_BEFORE, BATCH_NO_KEY, BATCH_OTHER_VALUES, BATCH_QUEUE_FULL, BATCH_RESTORE_MARKER,
    BATCH_RESULT_UNKNOWN, BATCH_TAG_MOVED, BATCH_TAG_TYPE_CHANGED, BATCH_VALUE_NOT_FIT,
    HUB_SETTINGS_CHANGED, RUN_INTERRUPTED,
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
    /// The writes of 0 still to come that do not reach the PLC now, and whose
    /// answer is lost.
    late: Arc<Mutex<usize>>,
    /// The writes that do not reach the PLC either, each once.
    lost: Arc<Mutex<Vec<&'static str>>>,
    /// The bit that is on again whatever 0 is accepted.
    stuck: Arc<Mutex<Option<&'static str>>>,
    /// The bits written as ones left on.
    left: Arc<Mutex<Vec<String>>>,
    /// Holds the next write to the PLC.
    slow: Arc<Mutex<Option<Arc<Semaphore>>>>,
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
        names.push("DONE_ID");
        let mut catalog = catalog_json(&names);
        for i in 0..3 {
            catalog["tags"][i]["data_type"] = json!("bit");
        }
        for i in 3..5 {
            catalog["tags"][i]["data_type"] = json!("i32");
        }
        let done_id = &mut catalog["tags"][names.len() - 1];
        done_id["data_type"] = json!("i32");
        done_id["address"] = json!("D200");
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
            late: Arc::default(),
            lost: Arc::default(),
            stuck: Arc::default(),
            slow: Arc::default(),
            left: Arc::default(),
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

    /// The next batch the PLC has.
    fn lot(&self, lot: i16) {
        self.read_as(move |_, _, tags| {
            let read = |tag: &String| match tag.as_str() {
                "LOT" => ReadValue::Num(lot.into()),
                tag => good(tag),
            };
            Ok(tags.iter().map(read).collect())
        });
    }

    /// The PLC asks for a batch and takes the answer; what was written.
    async fn ask(&self, lot: i16) -> Vec<String> {
        self.lot(lot);
        self.set("REQ", 1.0).await;
        let answer = self.writes();
        self.set("REQ", 0.0).await;
        self.writes();
        answer
    }

    fn answers(&self, answer: DbExecuteOutcome) {
        *self.answer.lock().unwrap() = answer;
    }

    fn fails(&self, code: &str) {
        self.answers(DbExecuteOutcome::Failed { code: code.into() });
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
        let written = format!("{}={v}", write.target);
        if write.correlation_id.contains(":left-") {
            self.left.lock().unwrap().push(write.target.clone());
        }
        let mut lost = self.lost.lock().unwrap();
        let is_lost = lost.iter().position(|lost| *lost == written);
        let is_lost = is_lost.map(|at| lost.remove(at)).is_some();
        self.writes.lock().unwrap().push(written);
        let mut late = self.late.lock().unwrap();
        if is_lost || v == 0.0 && *late > 0 {
            *late -= usize::from(!is_lost);
            let reason = "write_uncertain".into();
            return Box::pin(async {
                HubAnswer::Uncertain {
                    reason,
                    audit_id: None,
                }
            });
        }
        if *self.stuck.lock().unwrap() != Some(write.target.as_str()) {
            self.put(&write.target, v);
        }
        let slow = self.slow.lock().unwrap().take();
        Box::pin(async move {
            if let Some(slow) = slow {
                slow.acquire().await.unwrap().forget();
            }
            HubAnswer::Accepted { audit_id: None }
        })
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

fn duplicate(content: DbDuplicateContent) -> DbExecuteOutcome {
    DbExecuteOutcome::Duplicate { content }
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

/// The batch of the run `back` runs before the last one.
fn batch(core: &ServerCore, back: usize) -> BatchRow {
    let run = &core.automation_runs(100).unwrap()[back];
    core.automation_batch(&run.id).unwrap().expect("kept")
}

fn states<const N: usize>(core: &ServerCore) -> [BatchState; N] {
    let mut states = std::array::from_fn(|back| batch(core, back).state);
    states.reverse();
    states
}

fn is_lot(entry: &DbCommandRequest, lot: i16) -> bool {
    entry.batch_id == DbBatchId::int16(lot)
}

fn runs(core: &ServerCore) -> usize {
    core.automation_runs(100).unwrap().len()
}

fn state(core: &ServerCore) -> Option<ExecutionState> {
    let open = core.open_automation_executions().unwrap();
    open.first().map(|open| open.state)
}

#[tokio::test(start_paused = true)]
async fn a_batch_is_read_in_groups_kept_answered_and_recorded() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    for lot in [42, 43] {
        plant.lot(lot);
        plant.set("REQ", 1.0).await;
        let groups = plant.reader.script().together_reads.clone();
        let sizes: Vec<usize> = groups.iter().map(Vec::len).collect();
        assert_eq!(sizes, [64, 40]);
        assert!(groups.iter().all(|g| g[..2] == ["REQ", "LOT"]));

        let (run, batch) = last(&core);
        let batch = batch.expect("kept");
        let entry = plant.entries().pop().expect("sent");
        assert_eq!(Some(&entry.correlation_id), batch.correlation_id.as_ref());
        assert_ne!(entry.correlation_id, run.id);
        assert_eq!(entry.contract_version, "v-1");
        assert_eq!(entry.record_name, "line_a");
        assert!(is_lot(&entry, lot));
        let at = i64::try_from(run.triggered_at_ms).unwrap();
        let sent = chrono::DateTime::parse_from_rfc3339(&entry.triggered_at).unwrap();
        assert_eq!(sent.timestamp_millis(), at);
        assert_eq!(entry.values.len(), COLUMNS);
        for (i, value) in entry.values.iter().enumerate() {
            assert!(value == &(format!("c{i}"), DbValue::Float32(i as f32)));
        }
        assert_eq!(plant.writes(), ["DONE=1"]);
        assert_eq!((run.outcome, run.writes), (RunOutcome::Succeeded, 0));
        assert_eq!(batch.batch_id, json!(lot));
        assert_eq!(
            (batch.contract_version, batch.record_name),
            ("v-1".into(), "line_a".into())
        );
        assert!(batch.sent_at_ms.is_some());
        assert_eq!((batch.state, batch.tries), (BatchState::Recorded, 1));
        // The database has them.
        assert_eq!(batch.values, None);

        plant.set("REQ", 0.0).await;
        assert_eq!(plant.writes(), ["DONE=0"]);
        assert_eq!(state(&core), None);
    }
    assert_eq!(runs(&core), 2);
}

/// Whatever keeps the database from taking them: the PLC is answered, and
/// all go in, the oldest first, once it does.
#[tokio::test(start_paused = true)]
async fn batches_wait_for_the_database_and_go_in_in_order() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let mut core = plant.running(&profile).await;
    let reason = DbNotSentReason::Connect;
    let not_sent = DbExecuteOutcome::NotSent { reason };
    let failed = |code: &str| DbExecuteOutcome::Failed { code: code.into() };
    let mut lot = 0;
    for (answer, reason) in [
        (failed("registration_stopped"), "db_registration_stopped"),
        // A column was taken off: not every batch is held for it.
        (failed("database_error"), "db_database_error"),
        (not_sent, "hub_unreachable"),
    ] {
        plant.answers(answer);
        for next in 1..=3 {
            assert_eq!(plant.ask(lot + next).await, ["DONE=1"]);
        }
        let first = batch(&core, 2);
        assert_eq!(states(&core), [BatchState::Waiting; 3]);
        assert_eq!(first.reason.as_deref(), Some(reason));
        assert_eq!((first.sent_at_ms, first.tries), (None, 1));
        tokio::time::sleep(Duration::from_secs(600)).await;
        // Never the second one before the first, nor more often than this.
        let tried = plant.entries();
        assert!(tried.iter().all(|entry| is_lot(entry, lot + 1)));
        assert!((12..=15).contains(&tried.len()), "{}", tried.len());

        // Kept over a restart too.
        core.stop();
        core = plant.start(&profile);
        resubscribed().await;
        plant.answers(DbExecuteOutcome::Success);
        tokio::time::sleep(Duration::from_secs(62)).await;
        let sent = plant.entries();
        let sent = &sent[sent.len() - 3..];
        for (entry, next) in sent.iter().zip(1..) {
            assert!(is_lot(entry, lot + next));
            assert_eq!(entry.values.len(), COLUMNS);
        }
        assert_ne!(sent[0].correlation_id, tried[0].correlation_id);
        assert_eq!(sent[0].triggered_at, tried[0].triggered_at);
        assert!(sent[0].values == tried[0].values);
        assert_eq!(states(&core), [BatchState::Recorded; 3]);
        lot += 3;
    }
}

/// Of a DB Command that does not allow it to be sent again: that one is for a
/// user, and the others go on.
#[tokio::test(start_paused = true)]
async fn what_may_be_recorded_or_is_a_duplicate_is_held_and_the_next_goes_on() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let mut core = plant.running(&profile).await;
    let unknown = |reason| DbExecuteOutcome::Unknown { reason, code: None };
    let cases = [
        (
            unknown(DbUnknownReason::ConnectionLost),
            BATCH_ANSWER_LOST,
            true,
        ),
        (
            unknown(DbUnknownReason::ReportedByHub),
            BATCH_RESULT_UNKNOWN,
            true,
        ),
        (duplicate(NotReported), BATCH_DUPLICATE, false),
        (duplicate(Mismatch), BATCH_DUPLICATE_DIFFERS, false),
    ];
    for (lot, (answer, reason, sent)) in (10..).step_by(2).zip(cases) {
        plant.answers(answer);
        assert_eq!(plant.ask(lot).await, ["DONE=1"]);
        plant.answers(DbExecuteOutcome::Success);
        assert_eq!(plant.ask(lot + 1).await, ["DONE=1"]);
        core.stop();
        core = plant.start(&profile);
        resubscribed().await;
        tokio::time::sleep(Duration::from_secs(600)).await;
        assert_eq!(plant.entries().len(), 2);
        assert_eq!(states(&core), [BatchState::Held, BatchState::Recorded]);
        let held = batch(&core, 1);
        assert_eq!(held.reason.as_deref(), Some(reason));
        assert_eq!(held.sent_at_ms.is_some(), sent);
        assert_eq!(held.values.map(|v| v.len()), Some(COLUMNS));
    }
}

/// A Hub whose DB Command allows it: the same batch is sent again until the Hub
/// tells what became of it, and the next one waits for that.
#[tokio::test(start_paused = true)]
async fn what_may_be_recorded_is_sent_again_when_the_command_allows_it() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    plant.schema.lock().unwrap().resend = DbResendPolicy::Automatic;
    let core = plant.running(&profile).await;
    let unknown = |reason| DbExecuteOutcome::Unknown { reason, code: None };
    plant.answers(unknown(DbUnknownReason::ReportedByHub));
    assert_eq!(plant.ask(1).await, ["DONE=1"]);
    assert_eq!(plant.ask(2).await, ["DONE=1"]);
    let first = batch(&core, 1);
    assert_eq!((first.state, first.tries), (BatchState::Waiting, 1));
    assert_eq!(first.reason.as_deref(), Some(BATCH_RESULT_UNKNOWN));
    assert!(first.sent_at_ms.is_some() && first.values.is_some());

    // Certainly not recorded by this one: the one before may have been.
    plant.fails("busy");
    tokio::time::sleep(Duration::from_secs(6)).await;
    let second = batch(&core, 1);
    assert_eq!(second.tries, 2);
    assert_eq!(second.correlation_id, first.correlation_id);
    assert_eq!(second.sent_at_ms, first.sent_at_ms);

    plant.answers(duplicate(Match));
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(states(&core), [BatchState::Recorded; 2]);
    let sent = plant.entries();
    let [a, b, c, next] = &sent[..] else {
        panic!("{}", sent.len());
    };
    assert!(is_lot(next, 2));
    for again in [b, c] {
        assert_ne!(again.correlation_id, a.correlation_id);
        let same = DbCommandRequest {
            correlation_id: a.correlation_id.clone(),
            ..again.clone()
        };
        assert!(same == *a);
    }
}

/// The Hub could not compare: tried again, but not for ever.
#[tokio::test(start_paused = true)]
async fn a_duplicate_not_compared_is_held_after_three_in_a_row() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    plant.schema.lock().unwrap().resend = DbResendPolicy::Automatic;
    let core = plant.running(&profile).await;
    plant.answers(duplicate(Unverified));
    plant.ask(1).await;
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(batch(&core, 0).tries, 2);
    // Another answer between them: counted anew.
    plant.fails("busy");
    tokio::time::sleep(Duration::from_secs(11)).await;
    plant.answers(duplicate(Unverified));
    tokio::time::sleep(Duration::from_secs(600)).await;
    let held = batch(&core, 0);
    assert_eq!((held.state, held.tries), (BatchState::Held, 6));
    assert_eq!(held.reason.as_deref(), Some(BATCH_DUPLICATE_UNVERIFIED));
    assert_eq!(held.sent_at_ms, None);
}

/// The PLC may ask again when it missed `done`.
#[tokio::test(start_paused = true)]
async fn the_same_batch_is_answered_again_and_another_of_its_number_is_not() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let mut core = plant.running(&profile).await;
    plant.fails("busy");
    for recorded in [false, true] {
        if recorded {
            plant.answers(DbExecuteOutcome::Success);
            tokio::time::sleep(Duration::from_secs(62)).await;
            core.stop();
            core = plant.start(&profile);
            resubscribed().await;
        }
        assert_eq!(plant.ask(7).await, ["DONE=1"]);
        plant.entries();
        assert_eq!(plant.ask(7).await, ["DONE=1"]);
        let (run, batch) = last(&core);
        assert_eq!(run.reason.as_deref(), Some(BATCH_KEPT_BEFORE));
        assert_eq!(batch, None);

        plant.read_as(|_, _, tags| {
            let read = |tag: &String| match tag.as_str() {
                "LOT" => ReadValue::Num(7.0),
                "V70" => ReadValue::Num(0.5),
                tag => good(tag),
            };
            Ok(tags.iter().map(read).collect())
        });
        plant.set("REQ", 1.0).await;
        assert_eq!(plant.writes(), ["ERR=6", "NG=1"]);
        assert_eq!(last(&core).0.reason.as_deref(), Some(BATCH_OTHER_VALUES));
        plant.set("REQ", 0.0).await;
        plant.writes();
        assert!(plant.entries().is_empty());
    }
}

/// The write that clears `done` gets no answer, and reaches the PLC only when
/// the next batch is answered: the PLC asks for that one again, and it is kept
/// once.
#[tokio::test(start_paused = true)]
async fn a_late_clear_of_done_costs_no_batch() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    *plant.late.lock().unwrap() = 1;
    assert_eq!(plant.ask(7).await, ["DONE=1"]);
    assert_eq!(state(&core), Some(ExecutionState::Clearing));
    // Without a user, also by the next server.
    core.stop();
    let core = plant.start(&profile);
    resubscribed().await;
    assert_eq!(plant.writes(), ["DONE=0"]);
    assert_eq!(state(&core), None);

    plant.lot(8);
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.writes(), ["DONE=1"]);
    plant.set("DONE", 0.0).await;
    assert!(plant.writes().is_empty());
    // The PLC did not see `done`, gives up and asks again.
    plant.set("REQ", 0.0).await;
    plant.writes();
    assert_eq!(plant.ask(8).await, ["DONE=1"]);
    assert_eq!(last(&core).0.reason.as_deref(), Some(BATCH_KEPT_BEFORE));
    assert_eq!(state(&core), None);
    let entries = plant.entries();
    assert_eq!(entries.len(), 2);
    assert!(is_lot(&entries[0], 7) && is_lot(&entries[1], 8));
}

/// The same, but a write takes the place of the batch record before it is
/// cleared: its second run would do harm, so the clean-up is left to the user.
#[tokio::test(start_paused = true)]
async fn a_late_clear_is_left_to_the_user_once_the_automation_is_another() {
    for in_the_middle in [false, true] {
        let (profile, plant) = (TempProfile::new(), Plant::new());
        let core = plant.running(&profile).await;
        *plant.late.lock().unwrap() = 1;
        assert_eq!(plant.ask(7).await, ["DONE=1"]);
        assert_eq!(state(&core), Some(ExecutionState::Clearing));
        if in_the_middle {
            // The next 0 is accepted, and not read back before the change.
            plant.reader.set_bad("DONE", true);
            tokio::time::sleep(Duration::from_secs(5)).await;
            assert_eq!(plant.writes(), ["DONE=0"]);
        }

        let mut project: Value = serde_json::from_str(&project()).unwrap();
        project["automations"][0]["action"] =
            json!({ "kind": "write", "target": "V0", "value": { "constant": 3 } });
        core.apply_automations(&project.to_string(), "sha256:2", "管理者")
            .await
            .expect("applied");
        plant.reader.set_bad("DONE", false);
        plant.set("REQ", 1.0).await;
        tokio::time::sleep(Duration::from_secs(120)).await;
        assert!(plant.writes().is_empty());
        assert_eq!(state(&core), Some(ExecutionState::ClearFailed));
        assert_eq!(runs(&core), 1);

        // The user goes on.
        plant.set("REQ", 0.0).await;
        let run = last(&core).0.id;
        core.retry_automation_cleanup("REQ", &run).unwrap();
        settle().await;
        assert_eq!(plant.writes(), ["DONE=0"]);
        assert_eq!(state(&core), None);
    }
}

#[tokio::test(start_paused = true)]
async fn a_full_queue_is_told_and_keeps_what_it_has() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    plant.fails("busy");
    plant.ask(1).await;
    let db = rusqlite::Connection::open(profile.path().join(AUTOMATION_DB)).unwrap();
    db.execute_batch(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 9999)
         INSERT INTO batches (run_id, hub_id, command, contract_version, record_name, batch_id,
             stored_at_ms, state)
         SELECT 'x' || i, 'h', 'c', 'v', 'r', i, 0, 'held' FROM n;",
    )
    .unwrap();
    assert_eq!(plant.ask(2).await, ["ERR=7", "NG=1"]);
    assert_eq!(last(&core).0.reason.as_deref(), Some(BATCH_QUEUE_FULL));
    db.execute_batch("DELETE FROM batches WHERE run_id = 'x1';")
        .unwrap();
    assert_eq!(plant.ask(2).await, ["DONE=1"]);
    assert_eq!(batch(&core, 2).state, BatchState::Waiting);
}

/// The definition may change or go: what was kept is still sent, as it was.
#[tokio::test(start_paused = true)]
async fn a_kept_batch_is_sent_after_its_automation_is_gone() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    plant.fails("busy");
    plant.ask(5).await;
    let mut none: Value = serde_json::from_str(&project()).unwrap();
    none.as_object_mut().unwrap().remove("automations");
    core.apply_automations(&none.to_string(), "sha256:2", "管理者")
        .await
        .unwrap();
    plant.entries();
    plant.answers(DbExecuteOutcome::Success);
    tokio::time::sleep(Duration::from_secs(62)).await;
    assert!(is_lot(&plant.entries()[0], 5));
    assert_eq!(states(&core), [BatchState::Recorded]);
}

/// Another Hub may have a DB Command of the same name.
#[tokio::test(start_paused = true)]
async fn a_kept_batch_is_sent_to_no_other_hub() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    plant.fails("busy");
    plant.ask(5).await;
    core.stop();

    let other = Plant::of(HUB_B);
    let core = other.running(&profile).await;
    assert_eq!(other.ask(5).await, ["DONE=1"]);
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(other.entries().len(), 1);
    assert_eq!(states(&core), [BatchState::Waiting, BatchState::Recorded]);
    core.stop();

    plant.entries();
    plant.answers(DbExecuteOutcome::Success);
    let _core = plant.start(&profile);
    resubscribed().await;
    assert_eq!(plant.entries().len(), 1);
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
        plant.lot(off_in as i16);
        plant.set("REQ", 1.0).await;
        assert_eq!(plant.writes(), ["DONE=1"]);
        assert_eq!(plant.entries().len(), 1);
    }
}

/// The values were read whole, but the request fell or the values were lost
/// before the record was kept.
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
        assert_eq!(batch, None);
        assert!(plant.entries().is_empty());
        assert!(plant.writes().is_empty());
    }
}

/// The PLC was answered: its request does not matter to the record any more.
#[tokio::test(start_paused = true)]
async fn a_request_off_while_connecting_does_not_keep_the_record_back() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    *plant.connect.lock().unwrap() = Some(|plant| {
        plant.put("REQ", 0.0);
    });
    plant.set("REQ", 1.0).await;
    settle().await;
    assert_eq!(plant.entries().len(), 1);
    assert_eq!(states(&core), [BatchState::Recorded]);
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
/// read, kept nor sent, also after a restart, until the definition is applied
/// again. What was kept for the old version is not sent for the new one.
#[tokio::test(start_paused = true)]
async fn a_changed_command_is_not_sent_to_before_the_next_apply() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let mut core = plant.running(&profile).await;
    plant.fails("contract_changed");
    assert_eq!(plant.ask(1).await, ["DONE=1"]);
    assert_eq!(plant.entries().len(), 1);
    for restarted in [false, true] {
        if restarted {
            core.stop();
            core = plant.start(&profile);
            resubscribed().await;
        }
        assert_eq!(plant.ask(2).await, ["ERR=3", "NG=1"]);
        assert_eq!(plant.reads(), 0);
        let reason = last(&core).0.reason;
        assert_eq!(reason.as_deref(), Some(BATCH_CONTRACT_CHANGED));
    }
    plant.answers(DbExecuteOutcome::Success);
    plant.schema.lock().unwrap().contract_version = "v-2".into();
    apply(&core).await.unwrap();
    resubscribed().await;
    assert_eq!(plant.ask(2).await, ["DONE=1"]);
    tokio::time::sleep(Duration::from_secs(600)).await;
    let sent = plant.entries();
    assert_eq!(sent.len(), 1);
    assert!(is_lot(&sent[0], 2) && sent[0].contract_version == "v-2");
    assert_eq!(batch(&core, 3).state, BatchState::Waiting);

    // The old one is the one in the Hub again.
    plant.schema.lock().unwrap().contract_version = "v-1".into();
    apply(&core).await.unwrap();
    settle().await;
    let sent = plant.entries();
    assert_eq!(sent.len(), 1);
    assert!(is_lot(&sent[0], 1) && sent[0].contract_version == "v-1");
}

/// The key is told to be no good: tried again with the next one only.
#[tokio::test(start_paused = true)]
async fn a_refused_key_keeps_the_batches_for_the_next_one() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    plant.fails("unauthorized");
    for lot in [1, 2] {
        assert_eq!(plant.ask(lot).await, ["DONE=1"]);
    }
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(plant.entries().len(), 1);
    plant.answers(DbExecuteOutcome::Success);
    core.set_batch_recorder(Some(Arc::new(plant.clone())));
    settle().await;
    assert_eq!(plant.entries().len(), 2);
    assert_eq!(states(&core), [BatchState::Recorded; 2]);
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
    plant.lot(43);
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.entries()[0].contract_version, "v-2");
}

#[tokio::test(start_paused = true)]
async fn nothing_is_told_or_sent_that_could_not_be_stored() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    let db = rusqlite::Connection::open(profile.path().join(AUTOMATION_DB)).unwrap();
    let refuse = |on: &str| {
        db.execute_batch(&format!(
            "CREATE TRIGGER refuse BEFORE {on} BEGIN SELECT RAISE(ABORT, 'no'); END;"
        ))
        .unwrap();
    };
    let allow = || db.execute_batch("DROP TRIGGER refuse;").unwrap();
    // The batch, or the end of its run with it.
    for (on, lot) in [("INSERT ON batches", 1), ("INSERT ON batch_ids", 2)] {
        refuse(on);
        assert_eq!(plant.ask(lot).await, ["ERR=1", "NG=1"], "{on}");
        assert_eq!(last(&core).0.reason.as_deref(), Some("record_failed"));
        assert_eq!(last(&core).1, None);
        allow();
    }
    // The mark that it is sent.
    refuse("UPDATE ON batches");
    assert_eq!(plant.ask(3).await, ["DONE=1"]);
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert!(plant.entries().is_empty());
    allow();
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(plant.entries().len(), 1);

    // The answer: it is not sent again, and stored once it can be.
    let hold = Arc::new(Semaphore::new(0));
    *plant.hold.lock().unwrap() = Some(Arc::clone(&hold));
    plant.ask(4).await;
    refuse("UPDATE ON batches");
    hold.add_permits(1);
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(states(&core), [BatchState::Waiting]);
    allow();
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(states(&core), [BatchState::Recorded]);
    assert_eq!(plant.entries().len(), 1);
}

/// The refusal of the key, or of the version, comes after another key was
/// registered, or the definition applied again: it is asked once more.
#[tokio::test(start_paused = true)]
async fn a_refusal_from_before_stops_nothing() {
    for applied in [false, true] {
        let (profile, plant) = (TempProfile::new(), Plant::new());
        let core = plant.running(&profile).await;
        let hold = Arc::new(Semaphore::new(0));
        *plant.hold.lock().unwrap() = Some(Arc::clone(&hold));
        plant.fails(if applied {
            "contract_changed"
        } else {
            "unauthorized"
        });
        plant.ask(1).await;
        *plant.hold.lock().unwrap() = None;
        plant.answers(DbExecuteOutcome::Success);
        if applied {
            apply(&core).await.unwrap();
        } else {
            core.set_batch_recorder(Some(Arc::new(plant.clone())));
        }
        hold.add_permits(1);
        settle().await;
        assert_eq!(states(&core), [BatchState::Recorded]);
        assert_eq!(plant.entries().len(), 2);
    }
}

/// The mark that a batch is sent must stay over a power failure: none is sent,
/// also of those kept before, while the ledger cannot promise that.
#[tokio::test(start_paused = true)]
async fn a_batch_kept_before_waits_for_a_ledger_that_keeps_its_mark() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    plant.fails("busy");
    plant.ask(1).await;
    core.stop();
    plant.entries();
    plant.answers(DbExecuteOutcome::Success);
    // Someone else holds it in another journal mode.
    let db = rusqlite::Connection::open(profile.path().join(AUTOMATION_DB)).unwrap();
    let mode = |mode: &str| {
        db.query_row(&format!("PRAGMA journal_mode = {mode}"), [], |row| {
            row.get::<_, String>(0)
        })
    };
    assert_eq!(mode("WAL").unwrap(), "wal");
    db.query_row("SELECT COUNT(*) FROM runs", [], |row| row.get::<_, i64>(0))
        .unwrap();

    let core = plant.start(&profile);
    resubscribed().await;
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert!(plant.entries().is_empty());
    let waits = batch(&core, 0);
    assert_eq!((waits.state, waits.sent_at_ms), (BatchState::Waiting, None));
    assert_eq!(plant.ask(2).await, ["ERR=1", "NG=1"]);
    core.stop();

    drop(db);
    let core = plant.start(&profile);
    resubscribed().await;
    assert_eq!(plant.entries().len(), 1);
    assert_eq!(batch(&core, 1).state, BatchState::Recorded);
}

/// What a user decides is done at once, not at the end of the wait.
#[tokio::test(start_paused = true)]
async fn a_user_holds_sends_again_and_gives_up() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    let id = |back: usize| core.automation_runs(100).unwrap()[back].id.clone();
    plant.fails("busy");
    plant.ask(1).await;
    plant.ask(2).await;
    let first = id(1);
    // Tried until the wait is the longest.
    tokio::time::sleep(Duration::from_secs(600)).await;
    plant.entries();
    plant.answers(DbExecuteOutcome::Success);
    let shown = batch(&core, 1).changes;
    core.hold_automation_batch(&first, shown, "管理者").unwrap();
    settle().await;
    let sent = plant.entries();
    assert!(sent.len() == 1 && is_lot(&sent[0], 2));

    let again = ResendConfirmed {
        changes: batch(&core, 1).changes,
        contract_version: "v-1".into(),
    };
    assert!(core.resend_automation_batch(&first, &again, " ").is_err());
    core.resend_automation_batch(&first, &again, "管理者")
        .unwrap();
    settle().await;
    let sent = plant.entries();
    assert!(sent.len() == 1 && is_lot(&sent[0], 1));
    assert_eq!(states(&core), [BatchState::Recorded; 2]);

    // Held and sent again before the queue looks: the wait ends too.
    plant.fails("busy");
    plant.ask(4).await;
    tokio::time::sleep(Duration::from_secs(600)).await;
    plant.entries();
    plant.answers(DbExecuteOutcome::Success);
    let (run, shown) = (id(0), batch(&core, 0).changes);
    core.hold_automation_batch(&run, shown, "管理者").unwrap();
    let changes = batch(&core, 0).changes;
    let again = ResendConfirmed { changes, ..again };
    core.resend_automation_batch(&run, &again, "管理者")
        .unwrap();
    settle().await;
    assert_eq!(plant.entries().len(), 1);

    plant.answers(duplicate(NotReported));
    plant.ask(3).await;
    let shown = batch(&core, 0).changes;
    core.drop_automation_batch(&id(0), shown, "管理者").unwrap();
    assert_eq!(batch(&core, 0).state, BatchState::Dropped);
}

/// Why nothing is sent is told whatever the batches wait for themselves.
#[tokio::test(start_paused = true)]
async fn the_status_tells_what_keeps_the_batches_back() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    let queue = || core.automation_status().unwrap().batches;
    assert_eq!(queue().sending, BatchSending::Allowed);
    assert!(queue().keeps_changes && queue().not_sent.is_none());
    assert!(queue().lines.is_empty());

    plant.fails("busy");
    plant.ask(1).await;
    let line = queue().lines.remove(0);
    assert_eq!((line.waiting, line.held), (1, 0));
    assert_eq!(line.first_reason.as_deref(), Some("db_busy"));
    core.set_batch_recorder(None);
    assert_eq!(queue().not_sent.as_deref(), Some("batch_no_key"));
    core.set_batch_recorder(Some(Arc::new(plant.clone())));
    assert_eq!(queue().not_sent, None);

    let batches = core.queued_automation_batches().unwrap();
    let first = &batches.first[0];
    assert_eq!(first.resend_to.as_deref(), Some("v-1"));
    core.hold_automation_batch(&first.batch.run_id, first.batch.changes, "管理者")
        .unwrap();
    let batches = core.queued_automation_batches().unwrap();
    assert!(batches.first.is_empty() && batches.held.len() == 1);
    core.stop();

    // Not compared yet: no key to send with.
    let core = ServerCore::start(profile.config()).unwrap();
    let batches = core.automation_status().unwrap().batches;
    assert_eq!(batches.sending, BatchSending::NotCompared { error: None });
    assert_eq!(batches.lines[0].held, 1);
}

/// What was kept for the version before is sent to the new one once a user
/// has confirmed it, the oldest first.
#[tokio::test(start_paused = true)]
async fn a_user_sends_the_batches_of_the_version_before_to_the_new_one() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    plant.fails("busy");
    for lot in 1..=3 {
        plant.ask(lot).await;
    }
    plant.fails("contract_changed");
    tokio::time::sleep(Duration::from_secs(600)).await;
    plant.entries();
    plant.answers(DbExecuteOutcome::Success);
    plant.schema.lock().unwrap().contract_version = "v-2".into();
    apply(&core).await.unwrap();
    settle().await;
    assert!(plant.entries().is_empty());
    let same = SameDestination {
        hub_id: HUB_A.into(),
        revision: 2,
        command: "batch_log".into(),
        from: "v-1".into(),
        to: "v-2".into(),
    };
    let done = core.move_automation_batches(&same, "管理者").unwrap();
    assert_eq!(done, BatchesMoved { moved: 3, held: 0 });
    settle().await;
    let sent = plant.entries();
    assert_eq!(sent.len(), 3);
    for (lot, sent) in (1..).zip(&sent) {
        assert!(is_lot(sent, lot) && sent.contract_version == "v-2");
    }
    assert_eq!(states(&core), [BatchState::Recorded; 3]);
}

/// Restored from a copy: batches are kept and answered, and nothing is sent
/// until a user resumes it.
#[tokio::test(start_paused = true)]
async fn a_restored_ledger_sends_nothing_until_a_user_resumes_it() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let numbers = Arc::new(MemoryLedgerNumbers::default());
    let start = || {
        let core = ServerCore::start(profile.config()).unwrap();
        core.use_ledger_numbers(numbers.clone());
        core.set_batch_recorder(Some(Arc::new(plant.clone())));
        core.set_hub_reader(Some(plant.reader.reader()));
        core.set_hub_writer(Some(Arc::new(plant.clone())));
        core
    };
    let core = start();
    apply(&core).await.unwrap();
    resubscribed().await;
    plant.fails("busy");
    plant.ask(1).await;
    core.stop();
    let db = profile.path().join(AUTOMATION_DB);
    let copy = std::fs::read(&db).unwrap();

    // Sent since the copy.
    plant.answers(DbExecuteOutcome::Success);
    let core = start();
    resubscribed().await;
    assert_eq!(batch(&core, 0).state, BatchState::Recorded);
    assert_eq!(core.batch_sending().unwrap(), BatchSending::Allowed);
    core.stop();
    plant.entries();

    let marker = profile.path().join(BATCH_RESTORE_MARKER);
    for reason in [
        SendingStopReason::NumberDiffers,
        SendingStopReason::Restored,
    ] {
        std::fs::write(&db, &copy).unwrap();
        if reason == SendingStopReason::Restored {
            std::fs::write(&marker, "").unwrap();
        }
        let mut core = start();
        resubscribed().await;
        assert_eq!(plant.ask(2).await, ["DONE=1"]);
        core.stop();
        core = start();
        resubscribed().await;
        tokio::time::sleep(Duration::from_secs(600)).await;
        assert!(plant.entries().is_empty());
        let stop = stopped(&core);
        assert_eq!(stop.reason, reason);
        assert!(core.resume_batch_sending("other", "管理者").is_err());
        assert!(core.resume_batch_sending(&stop.id, " ").is_err());
        core.resume_batch_sending(&stop.id, "管理者").unwrap();
        assert!(!marker.exists());
        settle().await;
        assert_eq!(plant.entries().len(), 2);
        assert_eq!(states(&core), [BatchState::Recorded; 2]);
        core.stop();
    }
}

fn stopped(core: &ServerCore) -> SendingStop {
    match core.batch_sending().unwrap() {
        BatchSending::Stopped { stop } => stop,
        other => panic!("{other:?}"),
    }
}

/// A store that does not answer until it is told to.
#[derive(Debug, Default)]
struct Locked(MemoryLedgerNumbers, AtomicBool);

impl LedgerNumberStore for Locked {
    fn get(&self, server: ServiceId) -> Result<Option<LedgerNumber>, ServerError> {
        if self.1.load(Ordering::SeqCst) {
            return Err(ServerError::new(ErrorCode::StorageFailed, "locked"));
        }
        self.0.get(server)
    }

    fn set(&self, server: ServiceId, number: LedgerNumber) -> Result<(), ServerError> {
        self.0.set(server, number)
    }
}

/// The copy has a stop of its own: its id does not resume what was restored
/// since, before the ledger was compared or after.
#[tokio::test(start_paused = true)]
async fn a_stop_that_came_with_the_copy_resumes_nothing() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let numbers = Arc::new(Locked::default());
    let marker = profile.path().join(BATCH_RESTORE_MARKER);
    let start = || {
        std::fs::create_dir_all(profile.path()).unwrap();
        std::fs::write(&marker, "").unwrap();
        let core = ServerCore::start(profile.config()).unwrap();
        core.use_ledger_numbers(numbers.clone());
        core.set_batch_recorder(Some(Arc::new(plant.clone())));
        core
    };
    let core = start();
    settle().await;
    let old = stopped(&core);
    core.stop();
    let db = profile.path().join(AUTOMATION_DB);
    let copy = std::fs::read(&db).unwrap();

    std::fs::write(&db, &copy).unwrap();
    numbers.1.store(true, Ordering::SeqCst);
    let core = start();
    let resume = |id: &str| core.resume_batch_sending(id, "管理者");
    assert!(resume(&old.id).is_err());
    settle().await;
    let error = Some("locked".into());
    let sending = core.batch_sending().unwrap();
    assert_eq!(sending, BatchSending::NotCompared { error });
    assert!(resume(&old.id).is_err());
    assert!(marker.exists());

    numbers.1.store(false, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(10)).await;
    let now = stopped(&core);
    assert_ne!(now.id, old.id);
    assert!(resume(&old.id).is_err());
    assert!(marker.exists());
    resume(&now.id).unwrap();
    assert!(!marker.exists());
    assert_eq!(core.batch_sending().unwrap(), BatchSending::Allowed);
}

struct Lease(Arc<AtomicBool>);

impl ExecutionLease for Lease {
    fn may_execute(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Another server took over while the batch waited for its connection.
#[tokio::test(start_paused = true)]
async fn a_server_that_does_not_execute_any_more_sends_nothing() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    let allowed = Arc::new(AtomicBool::new(true));
    core.set_execution_lease(Arc::new(Lease(Arc::clone(&allowed))));
    *plant.connect.lock().unwrap() = Some(|_| {});
    plant.put("REQ", 1.0);
    while plant.connect.lock().unwrap().is_some() {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    allowed.store(false, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert!(plant.entries().is_empty());
    let waits = batch(&core, 0);
    assert_eq!((waits.state, waits.sent_at_ms), (BatchState::Waiting, None));
    assert_eq!(waits.reason.as_deref(), Some("not_executing"));
    allowed.store(true, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(plant.entries().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_server_stopped_while_recording_does_not_send_again() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    *plant.hold.lock().unwrap() = Some(Arc::new(Semaphore::new(0)));
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.entries().len(), 1);
    // The PLC does not wait for the database.
    assert_eq!(plant.writes(), ["DONE=1"]);
    core.stop();

    *plant.hold.lock().unwrap() = None;
    let core = plant.start(&profile);
    resubscribed().await;
    assert!(plant.entries().is_empty());
    let (run, held) = last(&core);
    assert_eq!(run.outcome, RunOutcome::Succeeded);
    assert_eq!(run.batch_sent, Some(true));
    let held = held.expect("kept");
    assert_eq!(held.state, BatchState::Held);
    assert_eq!(held.values.as_ref().map(Vec::len), Some(COLUMNS));
    // To compare with the database, and to name to the Hub.
    assert!(held.correlation_id.is_some());
    let shown = core.automation_batch_shown(&run.id).unwrap().unwrap();
    assert_eq!(shown.source_id, core.service_id().to_string());
    assert_eq!((&shown.run, &shown.batch), (&run, &held));
    assert_eq!(core.automation_batch_shown("other").unwrap(), None);
    plant.set("REQ", 0.0).await;
    assert_eq!(state(&core), None);
    plant.writes();
    assert_eq!(plant.ask(43).await, ["DONE=1"]);
    assert_eq!(plant.entries().len(), 1);
}

/// Not at once: the Hub may still be at the one from before.
#[tokio::test(start_paused = true)]
async fn a_server_stopped_while_recording_sends_again_after_a_while_when_allowed() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    plant.schema.lock().unwrap().resend = DbResendPolicy::Automatic;
    let core = plant.running(&profile).await;
    *plant.hold.lock().unwrap() = Some(Arc::new(Semaphore::new(0)));
    plant.set("REQ", 1.0).await;
    let first = plant.entries();
    assert_eq!(first.len(), 1);
    core.stop();

    *plant.hold.lock().unwrap() = None;
    plant.answers(duplicate(Match));
    let core = plant.start(&profile);
    tokio::time::sleep(Duration::from_millis(4900)).await;
    assert!(plant.entries().is_empty());
    assert_eq!(batch(&core, 0).state, BatchState::Waiting);
    resubscribed().await;
    let again = plant.entries();
    assert_eq!(again.len(), 1);
    assert!(again[0].values == first[0].values);
    assert_eq!(batch(&core, 0).state, BatchState::Recorded);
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
    assert_eq!(status.applied.unwrap().hub_id, HUB_B);
    let shown = core.automation_batch_shown(&last(&core).0.id);
    assert_eq!(shown.unwrap().unwrap().hub_id.as_deref(), Some(HUB_A));
    assert!(other.entries().is_empty());
}

/// Stopped before it kept the batch: the PLC, still asking, is told to ask
/// again, and one that gave up is not.
#[tokio::test(start_paused = true)]
async fn a_server_stopped_before_it_kept_the_batch_says_so() {
    for asks in [true, false] {
        let (profile, plant) = (TempProfile::new(), Plant::new());
        let core = plant.running(&profile).await;
        let _held = plant.reader.hold_next_status(Ok(status(HUB_A)));
        plant.set("REQ", 1.0).await;
        assert_eq!(last(&core).0.outcome, RunOutcome::Running);
        core.stop();
        plant.put("REQ", f64::from(u8::from(asks)));

        let core = plant.start(&profile);
        resubscribed().await;
        let (run, batch) = last(&core);
        assert_eq!((run.outcome, batch), (RunOutcome::Failed, None));
        assert_eq!(run.reason.as_deref(), Some(RUN_INTERRUPTED));
        let expected: &[&str] = if asks { &["ERR=1", "NG=1"] } else { &[] };
        assert_eq!(plant.writes(), expected);
        assert!(plant.entries().is_empty());
        assert!(core.automation_status().unwrap().uncertain_runs.is_empty());
        plant.set("REQ", 0.0).await;
        plant.writes();
        assert_eq!(plant.ask(42).await, ["DONE=1"]);
        assert_eq!(plant.entries().len(), 1);
    }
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
async fn a_key_taken_off_sends_nothing_more_before_the_next_one() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.running(&profile).await;
    *plant.connect.lock().unwrap() = Some(|_| {});
    plant.put("REQ", 1.0);
    while plant.connect.lock().unwrap().is_some() {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    core.set_batch_recorder(None);
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert!(plant.entries().is_empty());
    assert_eq!(plant.writes(), ["DONE=1"]);
    let waits = batch(&core, 0);
    assert_eq!(waits.reason.as_deref(), Some(BATCH_NO_KEY));
    assert_eq!((waits.state, waits.sent_at_ms), (BatchState::Waiting, None));
    core.set_batch_recorder(Some(Arc::new(plant.clone())));
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(plant.entries().len(), 1);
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
        json!({ "kind": "fits", "contractVersion": "v-1", "resend": false, "recordName": "line_a" })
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

/// [`project`] with the number told before `done`.
fn with_done_id() -> Value {
    let mut project: Value = serde_json::from_str(&project()).unwrap();
    project["automations"][0]["handshake"]["doneId"] = json!("DONE_ID");
    project
}

async fn running_with_done_id(plant: &Plant, profile: &TempProfile) -> ServerCore {
    plant.put("DONE_ID", 0.0);
    let core = plant.start(profile);
    core.apply_automations(&with_done_id().to_string(), "sha256:1", "管理者")
        .await
        .expect("applied");
    resubscribed().await;
    core
}

#[tokio::test(start_paused = true)]
async fn the_number_kept_is_told_before_done() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running_with_done_id(&plant, &profile).await;
    // Also when it was kept before.
    for _ in 0..2 {
        assert_eq!(plant.ask(7).await, ["DONE_ID=7", "DONE=1"]);
    }
    assert_eq!(last(&core).0.reason.as_deref(), Some(BATCH_KEPT_BEFORE));
    // Not when it is not kept: other values, and the number the PLC starts with.
    plant.read_as(|_, _, tags| {
        let read = |tag: &String| match tag.as_str() {
            "LOT" => ReadValue::Num(7.0),
            "V1" => ReadValue::Num(0.5),
            tag => good(tag),
        };
        Ok(tags.iter().map(read).collect())
    });
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.writes(), ["ERR=6", "NG=1"]);
    plant.set("REQ", 0.0).await;
    plant.writes();
    assert_eq!(plant.ask(0).await, ["ERR=2", "NG=1"]);
    assert_eq!(last(&core).0.reason.as_deref(), Some(BATCH_ID_ZERO));
}

/// What the ladder of the signal sheet sees: its batch is done with. With the
/// number compared, it must be so; `bits` is what one without it would see.
struct Ladder<'a> {
    plant: &'a Plant,
    db: rusqlite::Connection,
    lot: i16,
    bits: bool,
}

impl Ladder<'_> {
    fn look(&mut self, at: &str) {
        let on = |tag: &str| self.plant.reader.script().read_values[tag];
        let kept: bool = self
            .db
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM batch_ids WHERE batch_id = ?1)",
                [self.lot.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        let bits = on("REQ") == 1.0 && on("DONE") == 1.0 && on("NG") == 0.0;
        assert!(
            !bits || on("DONE_ID") != f64::from(self.lot) || kept,
            "{at}"
        );
        self.bits |= bits && !kept;
    }

    async fn set(&mut self, tag: &str, v: f64, at: &str) {
        self.plant.put(tag, v);
        self.look(at);
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(5)).await;
            self.look(at);
        }
    }
}

/// Each write of a batch gets lost and reaches the PLC at any later step: a
/// batch that was not kept is never taken for done.
#[tokio::test(start_paused = true)]
async fn a_late_write_never_tells_of_a_batch_that_was_not_kept() {
    let mut without_the_number = 0;
    for (lost, tag, v) in [
        ("DONE_ID=7", "DONE_ID", 7.0),
        ("DONE=1", "DONE", 1.0),
        ("DONE=0", "DONE", 0.0),
    ] {
        for arrives in 0..6 {
            let at = format!("{lost} at {arrives}");
            let (profile, plant) = (TempProfile::new(), Plant::new());
            let core = running_with_done_id(&plant, &profile).await;
            let db = rusqlite::Connection::open(profile.path().join(AUTOMATION_DB)).unwrap();
            let mut plc = Ladder {
                plant: &plant,
                db,
                lot: 7,
                bits: false,
            };
            plant.lost.lock().unwrap().push(lost);
            plant.lot(7);
            plc.set("REQ", 1.0, &at).await;
            plc.set("REQ", 0.0, &at).await;
            tokio::time::sleep(Duration::from_secs(20)).await;
            assert_eq!(state(&core), None, "{at}");
            assert!(plant.lost.lock().unwrap().is_empty(), "{at}");
            // Again, as if the PLC had seen nothing.
            plc.set("REQ", 1.0, &at).await;
            assert_eq!(plant.reader.script().read_values["DONE"], 1.0, "{at}");
            plc.set("REQ", 0.0, &at).await;

            // The next is refused at first, then kept; the late one comes.
            plc.lot = 8;
            plant.read_as(|_, _, tags| {
                let read = |tag: &String| match tag.as_str() {
                    "LOT" => ReadValue::Num(8.5),
                    tag => good(tag),
                };
                Ok(tags.iter().map(read).collect())
            });
            for step in 0..6 {
                if step == arrives {
                    plc.set(tag, v, &at).await;
                }
                match step {
                    0 | 3 => plant.put("REQ", 1.0),
                    1 | 4 => settle().await,
                    _ => {
                        plc.set("REQ", 0.0, &at).await;
                        plant.lot(8);
                    }
                }
                plc.look(&at);
            }
            without_the_number += usize::from(plc.bits);
            core.stop();
        }
    }
    // The steps do reach what the number is for.
    assert!(without_the_number > 0);
}

/// A number that did not arrive for certain is not followed by `done`: the PLC
/// asks again.
#[tokio::test(start_paused = true)]
async fn done_waits_for_its_number() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running_with_done_id(&plant, &profile).await;
    plant.lost.lock().unwrap().push("DONE_ID=7");
    assert_eq!(plant.ask(7).await, ["DONE_ID=7"]);
    tokio::time::sleep(Duration::from_secs(20)).await;
    plant.writes();
    assert_eq!(state(&core), None);
    assert_eq!(plant.ask(7).await, ["DONE_ID=7", "DONE=1"]);
    assert_eq!(plant.entries().len(), 1);
}

/// The server stops after the batch was kept, and the PLC has the next one
/// when it goes on: the number is that of the batch kept.
#[tokio::test(start_paused = true)]
async fn the_next_server_tells_the_number_that_was_kept() {
    for (left, told) in [
        ("unsent", &["DONE_ID=7", "DONE=1"][..]),
        ("sending", &[]),
        ("accepted", &[]),
    ] {
        let (profile, plant) = (TempProfile::new(), Plant::new());
        let core = running_with_done_id(&plant, &profile).await;
        plant.lot(7);
        plant.set("REQ", 1.0).await;
        plant.writes();
        core.stop();
        let db = rusqlite::Connection::open(profile.path().join(AUTOMATION_DB)).unwrap();
        // Put off once: the relay takes each correlation id once.
        db.execute(
            "UPDATE executions SET result_write = ?1, put_off = 1",
            [left],
        )
        .unwrap();
        for tag in ["DONE", "DONE_ID"] {
            plant.put(tag, 0.0);
        }
        plant.lot(8);
        let core = plant.start(&profile);
        resubscribed().await;
        assert_eq!(plant.writes(), told, "{left}");
        // The PLC sees another number, gives up and asks again.
        plant.set("REQ", 0.0).await;
        plant.writes();
        assert_eq!(plant.ask(8).await, ["DONE_ID=8", "DONE=1"], "{left}");
        assert_eq!(state(&core), None, "{left}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_done_id_the_server_does_not_have_alone_is_refused() {
    for (change, said) in [("writable", "書込みを許可"), ("address", "同じ番地")] {
        let (profile, plant) = (TempProfile::new(), Plant::new());
        {
            let mut script = plant.reader.script();
            let tags = &mut script.catalog.tags;
            let lot = tags.iter().find(|t| t.external_name == "LOT").unwrap();
            let (connection, address) = (lot.connection.clone(), lot.address.clone());
            let done_id = tags.iter_mut().find(|t| t.external_name == "DONE_ID");
            let done_id = done_id.unwrap();
            if change == "writable" {
                done_id.writable = false;
            } else {
                (done_id.connection, done_id.address) = (connection, address);
            }
        }
        let core = plant.start(&profile);
        let project = with_done_id().to_string();
        let refused = core.apply_automations(&project, "sha256:1", "管理者").await;
        let refused = refused.unwrap_err();
        let AutomationApplyError::Invalid { message } = &refused else {
            panic!("{refused:?}");
        };
        assert!(message.contains(said), "{message}");
    }
}

/// The Hub, still the same one, gets its tags changed after the apply.
fn change_tag(plant: &Plant, name: &str, change: impl FnOnce(&mut CatalogTag)) {
    let mut script = plant.reader.script();
    let mut tags = script.catalog.tags.iter_mut();
    change(tags.find(|t| t.external_name == name).unwrap());
}

/// No number is told where the PLC may not look for it, or keeps its own: not
/// of a batch asked for after the change, nor of one kept before it.
#[tokio::test(start_paused = true)]
async fn a_number_is_not_told_once_the_hub_has_its_tags_elsewhere() {
    type Change = fn(&Plant);
    let changes: [(&str, Change); 5] = [
        ("the address of the number", |p| {
            change_tag(p, "DONE_ID", |t| t.address = "D100".into())
        }),
        ("another address", |p| {
            change_tag(p, "DONE_ID", |t| t.address = "D300".into())
        }),
        ("another type", |p| {
            change_tag(p, "DONE_ID", |t| t.data_type = "i16".into())
        }),
        ("not writable", |p| {
            change_tag(p, "DONE_ID", |t| t.writable = false)
        }),
        ("the number moved", |p| {
            change_tag(p, "LOT", |t| t.address = "D400".into())
        }),
    ];
    for (name, change) in changes {
        let (profile, plant) = (TempProfile::new(), Plant::new());
        let core = running_with_done_id(&plant, &profile).await;
        plant.lot(7);
        plant.set("REQ", 1.0).await;
        plant.writes();
        put_off_once(core, &profile, &plant, "done_id");
        change(&plant);
        let core = plant.start(&profile);
        resubscribed().await;
        assert!(plant.writes().is_empty(), "{name}");
        let row = core.open_automation_executions().unwrap().pop().unwrap();
        assert_eq!(row.result_write, Some(ResultWrite::Rejected), "{name}");
        assert_eq!(row.reason.as_deref(), Some(BATCH_TAG_MOVED), "{name}");
        // The PLC gives up; the next one is not kept.
        plant.set("REQ", 0.0).await;
        assert!(plant.writes().is_empty(), "{name}");
        assert_eq!(plant.ask(8).await, ["ERR=3", "NG=1"], "{name}");
        assert_eq!(last(&core).0.reason.as_deref(), Some(BATCH_TAG_MOVED));
    }
}

/// A ledger that lost the number does not tell `done` alone.
#[tokio::test(start_paused = true)]
async fn done_is_not_told_without_its_number() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running_with_done_id(&plant, &profile).await;
    plant.lot(7);
    plant.set("REQ", 1.0).await;
    plant.writes();
    put_off_once(core, &profile, &plant, "NULL");
    let core = plant.start(&profile);
    resubscribed().await;
    assert!(plant.writes().is_empty());
    plant.set("REQ", 0.0).await;
    assert_eq!(plant.ask(7).await, ["DONE_ID=7", "DONE=1"]);
    assert_eq!(state(&core), None);
}

/// The names of things are not tags, also when the Hub has a tag of that name
/// at the address of `doneId`.
#[tokio::test(start_paused = true)]
async fn only_tags_are_compared_with_the_address_of_done_id() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    for (at, name) in ["記録", "batch_log", "c0"].into_iter().enumerate() {
        let mut script = plant.reader.script();
        let mut tag = script.catalog.tags.last().unwrap().clone();
        tag.external_name = name.into();
        tag.tag_key = format!("c.g.other{at}");
        script.catalog.tags.push(tag);
    }
    let core = running_with_done_id(&plant, &profile).await;
    assert_eq!(plant.ask(7).await, ["DONE_ID=7", "DONE=1"]);
    assert_eq!(state(&core), None);
}

/// Stops the server with the result of its open execution put off once: the
/// relay takes each correlation id once. `done_id` is what is left of it.
fn put_off_once(core: ServerCore, profile: &TempProfile, plant: &Plant, done_id: &str) {
    core.stop();
    plant.put("DONE", 0.0);
    plant.put("DONE_ID", 0.0);
    let db = rusqlite::Connection::open(profile.path().join(AUTOMATION_DB)).unwrap();
    let sql =
        format!("UPDATE executions SET result_write = 'unsent', put_off = 1, done_id = {done_id}");
    db.execute(&sql, []).unwrap();
}

async fn seconds(seconds: u64) {
    tokio::time::sleep(Duration::from_secs(seconds)).await;
}

/// A bit that comes after its clean-up is cleared once it was on for ten
/// seconds, so that the PLC may ask again; `doneId` is left.
#[tokio::test(start_paused = true)]
async fn a_bit_left_on_is_cleared_without_a_user() {
    for bit in ["DONE", "NG"] {
        let (profile, plant) = (TempProfile::new(), Plant::new());
        let core = running_with_done_id(&plant, &profile).await;
        assert_eq!(plant.ask(7).await, ["DONE_ID=7", "DONE=1"]);
        plant.set(bit, 1.0).await;
        seconds(9).await;
        assert!(plant.writes().is_empty(), "{bit}");
        seconds(2).await;
        assert_eq!(plant.writes(), [format!("{bit}=0")]);
        seconds(60).await;
        assert!(plant.writes().is_empty(), "{bit}");
        assert_eq!(plant.reader.script().read_values["DONE_ID"], 7.0);
        assert_eq!(plant.ask(8).await, ["DONE_ID=8", "DONE=1"], "{bit}");

        // Also by the next server.
        core.stop();
        plant.put(bit, 1.0);
        let _core = plant.start(&profile);
        seconds(20).await;
        assert_eq!(plant.writes(), [format!("{bit}=0")]);
    }
}

/// Only for ten seconds on end, with good values, and while no request is on.
#[tokio::test(start_paused = true)]
async fn a_bit_is_not_cleared_before_it_is_known_to_be_left() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running_with_done_id(&plant, &profile).await;
    // It goes off in between.
    plant.set("DONE", 1.0).await;
    seconds(6).await;
    plant.set("DONE", 0.0).await;
    plant.set("DONE", 1.0).await;
    seconds(6).await;
    // Its value is not good in between.
    plant.reader.set_bad("DONE", true);
    plant.set("DONE", 1.0).await;
    seconds(20).await;
    plant.reader.set_bad("DONE", false);
    plant.set("DONE", 1.0).await;
    seconds(6).await;
    assert!(plant.writes().is_empty());
    // A PLC that does not wait for it to be off: the result stays as long as
    // the request is on.
    plant.lot(7);
    plant.set("REQ", 1.0).await;
    seconds(20).await;
    assert_eq!(plant.writes(), ["DONE_ID=7", "DONE=1"]);
    plant.set("REQ", 0.0).await;
    assert_eq!(plant.writes(), ["DONE=0"]);
    assert_eq!(state(&core), None);
}

/// A PLC that does not compare the number could take a batch for done that is
/// not: a user is to see the bit.
#[tokio::test(start_paused = true)]
async fn without_done_id_a_bit_left_on_stays() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let _core = plant.running(&profile).await;
    plant.set("DONE", 1.0).await;
    plant.set("NG", 1.0).await;
    seconds(600).await;
    assert!(plant.writes().is_empty());
}

/// What the Hub has at other addresses by now may be the PLC's own.
#[tokio::test(start_paused = true)]
async fn a_bit_the_hub_has_elsewhere_is_not_cleared() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running_with_done_id(&plant, &profile).await;
    plant.lot(7);
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.writes(), ["DONE_ID=7", "DONE=1"]);
    change_tag(&plant, "NG", |t| t.address = "M500".into());
    plant.set("NG", 1.0).await;
    // Nor in the clean-up of a request, which a user is to see.
    plant.set("REQ", 0.0).await;
    assert_eq!(plant.writes(), ["DONE=0"]);
    let row = core.open_automation_executions().unwrap().pop().unwrap();
    assert_eq!(row.state, ExecutionState::ClearFailed);
    assert_eq!(row.reason.as_deref(), Some(BATCH_TAG_MOVED));

    let (profile, plant) = (TempProfile::new(), Plant::new());
    let _core = running_with_done_id(&plant, &profile).await;
    change_tag(&plant, "NG", |t| t.address = "M500".into());
    plant.set("NG", 1.0).await;
    seconds(600).await;
    assert!(plant.writes().is_empty());
}

/// One that stays on is cleared again, less and less often.
#[tokio::test(start_paused = true)]
async fn a_bit_that_stays_on_is_cleared_again_after_longer_waits() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let _core = running_with_done_id(&plant, &profile).await;
    plant.stuck.lock().unwrap().replace("DONE");
    plant.set("DONE", 1.0).await;
    for wait in [10, 30, 60, 300, 300] {
        seconds(wait - 1).await;
        assert!(plant.writes().is_empty(), "{wait}");
        seconds(1).await;
        settle().await;
        assert_eq!(plant.writes(), ["DONE=0"], "{wait}");
    }
}

/// The clean-up of a request also clears the bit it did not set, and goes on
/// without a user while one stays on.
#[tokio::test(start_paused = true)]
async fn the_clean_up_clears_both_bits() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running_with_done_id(&plant, &profile).await;
    plant.lot(7);
    plant.set("REQ", 1.0).await;
    plant.set("NG", 1.0).await;
    assert_eq!(plant.writes(), ["DONE_ID=7", "DONE=1"]);
    plant.set("REQ", 0.0).await;
    assert_eq!(plant.writes(), ["DONE=0", "NG=0"]);
    assert_eq!(state(&core), None);

    // The result was not given, and a late one is on.
    plant.lost.lock().unwrap().push("DONE_ID=8");
    plant.lot(8);
    plant.set("REQ", 1.0).await;
    plant.set("DONE", 1.0).await;
    plant.writes();
    plant.set("REQ", 0.0).await;
    settle().await;
    assert_eq!(plant.reader.script().read_values["DONE"], 0.0);
    assert_eq!(state(&core), None);

    // The late one comes while its own 0 is read back.
    plant.writes();
    plant.lot(9);
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.writes(), ["DONE_ID=9", "DONE=1"]);
    plant.stuck.lock().unwrap().replace("DONE");
    plant.set("REQ", 0.0).await;
    seconds(12).await;
    assert_eq!(state(&core), Some(ExecutionState::Clearing));
    *plant.stuck.lock().unwrap() = None;
    seconds(20).await;
    assert_eq!(state(&core), None);
    assert_eq!(plant.reader.script().read_values["DONE"], 0.0);
}

/// The Hub gets the tag elsewhere between two attempts of a clean-up: the next
/// 0 is not sent there.
#[tokio::test(start_paused = true)]
async fn a_clean_up_is_not_tried_again_where_the_hub_has_the_bit_now() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running_with_done_id(&plant, &profile).await;
    plant.lot(7);
    plant.set("REQ", 1.0).await;
    plant.writes();
    plant.stuck.lock().unwrap().replace("DONE");
    plant.set("REQ", 0.0).await;
    seconds(12).await;
    assert_eq!(plant.writes(), ["DONE=0"]);
    assert_eq!(state(&core), Some(ExecutionState::Clearing));
    change_tag(&plant, "DONE", |t| t.address = "M500".into());
    seconds(60).await;
    assert!(plant.writes().is_empty());
    let row = core.open_automation_executions().unwrap().pop().unwrap();
    assert_eq!(row.state, ExecutionState::ClearFailed);
    assert_eq!(row.reason.as_deref(), Some(BATCH_TAG_MOVED));
    assert!(!row.clear_unsure);
}

/// Each bit has its own ten seconds, whatever the other does.
#[tokio::test(start_paused = true)]
async fn a_bit_left_on_does_not_wait_for_the_other() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let _core = running_with_done_id(&plant, &profile).await;
    plant.set("DONE", 1.0).await;
    for at in 0..4 {
        plant.set("NG", f64::from(1 - at % 2)).await;
        seconds(3).await;
    }
    assert_eq!(plant.writes(), ["DONE=0"]);
    plant.set("NG", 1.0).await;
    seconds(11).await;
    assert_eq!(plant.writes(), ["NG=0"]);
}

/// Nothing is written where the Hub has the signal now: neither the first 0
/// after a result, nor the failure of a request.
#[tokio::test(start_paused = true)]
async fn no_signal_is_written_where_the_hub_has_it_now() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running_with_done_id(&plant, &profile).await;
    plant.lot(7);
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.writes(), ["DONE_ID=7", "DONE=1"]);
    change_tag(&plant, "DONE", |t| t.address = "M500".into());
    plant.set("REQ", 0.0).await;
    seconds(60).await;
    assert!(plant.writes().is_empty());
    assert_eq!(state(&core), Some(ExecutionState::ClearFailed));

    for tag in ["NG", "ERR"] {
        let (profile, plant) = (TempProfile::new(), Plant::new());
        let core = running_with_done_id(&plant, &profile).await;
        change_tag(&plant, tag, |t| t.address = "M500".into());
        plant.set("REQ", 1.0).await;
        assert!(plant.writes().is_empty(), "{tag}");
        let row = core.open_automation_executions().unwrap().pop().unwrap();
        assert_eq!(row.result_write, Some(ResultWrite::Rejected), "{tag}");
        plant.set("REQ", 0.0).await;
        assert!(plant.writes().is_empty(), "{tag}");
        assert_eq!(state(&core), None, "{tag}");
    }
}

/// What changes while a 0 waits for its turn ends that attempt, also when all
/// is as before by then: the ten seconds are counted anew.
#[tokio::test(start_paused = true)]
async fn a_waiting_clear_of_a_bit_left_on_is_given_up_for_good() {
    for change in ["nothing", "off", "bad", "request", "applied", "moved"] {
        let (profile, plant) = (TempProfile::new(), Plant::new());
        let core = running_with_done_id(&plant, &profile).await;
        plant.set("DONE", 1.0).await;
        plant.set("NG", 1.0).await;
        // The 0 of `done` is with the Hub, and that of `ng` waits for it.
        let slow = Arc::new(Semaphore::new(0));
        *plant.slow.lock().unwrap() = Some(Arc::clone(&slow));
        seconds(11).await;
        assert_eq!(plant.writes(), ["DONE=0"], "{change}");
        match change {
            "nothing" => {}
            "off" => {
                plant.set("NG", 0.0).await;
                plant.set("NG", 1.0).await;
            }
            "bad" => {
                plant.reader.set_bad("NG", true);
                plant.set("NG", 1.0).await;
                plant.reader.set_bad("NG", false);
                plant.set("NG", 1.0).await;
            }
            "request" => {
                plant.set("REQ", 1.0).await;
                plant.set("REQ", 0.0).await;
            }
            "applied" => {
                core.apply_automations(&with_done_id().to_string(), "sha256:2", "管理者")
                    .await
                    .unwrap();
            }
            _ => change_tag(&plant, "NG", |t| t.address = "M500".into()),
        }
        slow.add_permits(1);
        seconds(2).await;
        let sent = plant.writes();
        if change == "nothing" {
            assert_eq!(sent, ["NG=0"]);
            continue;
        }
        if change == "request" {
            // Its own clean-up clears both.
            assert_eq!(*plant.left.lock().unwrap(), ["DONE"]);
            continue;
        }
        assert!(sent.is_empty(), "{change}");
        seconds(12).await;
        let again: &[&str] = if change == "moved" { &[] } else { &["NG=0"] };
        assert_eq!(plant.writes(), again, "{change}");
    }
}

/// The Hub gets the second signal elsewhere while the first is with it: the
/// second is not sent, and the PLC asks again.
#[tokio::test(start_paused = true)]
async fn the_second_signal_of_a_result_is_not_sent_where_the_hub_has_it_now() {
    for (lot, first, second, moved) in [
        (7, "DONE_ID=7", "DONE=1", "DONE"),
        // The number the PLC compares with.
        (7, "DONE_ID=7", "DONE=1", "LOT"),
        (0, "ERR=2", "NG=1", "NG"),
    ] {
        for moves in [true, false] {
            let (profile, plant) = (TempProfile::new(), Plant::new());
            let core = running_with_done_id(&plant, &profile).await;
            let slow = Arc::new(Semaphore::new(0));
            *plant.slow.lock().unwrap() = Some(Arc::clone(&slow));
            plant.lot(lot);
            plant.set("REQ", 1.0).await;
            assert_eq!(plant.writes(), [first], "{moved}");
            if moves {
                change_tag(&plant, moved, |t| t.address = "M500".into());
            }
            slow.add_permits(1);
            settle().await;
            let row = core.open_automation_executions().unwrap().pop().unwrap();
            if moves {
                assert!(plant.writes().is_empty(), "{moved}");
                assert_eq!(row.result_write, Some(ResultWrite::Rejected), "{moved}");
                assert_eq!(row.reason.as_deref(), Some(BATCH_TAG_MOVED), "{moved}");
            } else {
                assert_eq!(plant.writes(), [second], "{moved}");
            }
            plant.set("REQ", 0.0).await;
            assert_eq!(state(&core), None, "{moved}");
        }
    }
}
