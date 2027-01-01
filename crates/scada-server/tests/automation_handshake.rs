//! The handshake of the automations and its recovery (S10b A2-4,
//! server-automation design §4.2, §4.9) through the public core with a mock
//! plant: what the server writes is what it reads back.
//!
//! The clock is paused, so [`settle`] sees all that a change causes.
mod support;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use banto_tagclient::TagClientConnectionState;
use scada_server::{
    Caller, CloseNote, ExecutionLease, ExecutionState, HubAnswer, HubIdFuture, HubWrite,
    HubWriteFuture, HubWriter, OpenExecution, PlaceTag, ResultWrite, RunOutcome, RunRecord,
    ServerCore, StandingReason, TagUser, WriteValue, AUTOMATION_DB, CLEAR_NOT_READ, CLEAR_STILL_ON,
    RUN_INTERRUPTED,
};
use serde_json::{json, Value};
use support::reader::{catalog_json, hub_status, MockReader};
use support::{TempProfile, HUB_A, HUB_B};
use tokio::sync::Semaphore;

const A1: &str = "0199f900-0000-7000-8000-000000000001";
const A2: &str = "0199f900-0000-7000-8000-000000000002";
const BITS: [&str; 4] = ["REQ", "DONE", "NG", "REQ2"];

/// A write (the target, on or off) and the permits its answer waits for.
type Held = (&'static str, bool, Arc<Semaphore>);

/// The Hub and the PLC behind it.
#[derive(Clone)]
struct Plant {
    reader: MockReader,
    hub_id: &'static str,
    calls: Arc<Mutex<Vec<(String, WriteValue)>>>,
    /// The answer to a write of the target with the value; accepted unless
    /// set.
    answers: Arc<Mutex<HashMap<(&'static str, bool), HubAnswer>>>,
    /// The bits the PLC keeps on whatever is written.
    stuck: Arc<Mutex<Vec<&'static str>>>,
    /// Holds the answer to a write of the target, after it took effect.
    hold: Arc<Mutex<Option<Held>>>,
    /// Holds every write just before it is sent.
    hold_send: Arc<Mutex<Option<Arc<Semaphore>>>>,
}

impl Plant {
    fn new() -> Self {
        Self::of(HUB_A)
    }

    fn of(hub_id: &'static str) -> Self {
        let reader = MockReader::connected();
        reader.set_status(Ok(hub_status(Some(hub_id), true)));
        let mut catalog = catalog_json(&["REQ", "DONE", "NG", "REQ2", "ERR", "T1", "T2"]);
        for i in 0..4 {
            catalog["tags"][i]["data_type"] = json!("bit");
        }
        catalog["tags"][4]["data_type"] = json!("i16");
        reader.script().catalog = serde_json::from_value(catalog).unwrap();
        let plant = Self {
            reader,
            hub_id,
            calls: Arc::default(),
            answers: Arc::default(),
            stuck: Arc::default(),
            hold: Arc::default(),
            hold_send: Arc::default(),
        };
        for bit in BITS {
            plant.put(bit, 0.0);
        }
        plant
    }

    /// The PLC's value changes.
    fn put(&self, tag: &str, v: f64) {
        self.reader.script().read_values.insert(tag.into(), v);
        self.reader.set_value(tag, v);
    }

    async fn set(&self, tag: &str, v: f64) {
        self.put(tag, v);
        settle().await;
    }

    fn value(&self, tag: &str) -> f64 {
        self.reader.script().read_values[tag]
    }

    /// The writes since the last call, `TAG=value`.
    fn writes(&self) -> Vec<String> {
        let calls = std::mem::take(&mut *self.calls.lock().unwrap());
        calls
            .into_iter()
            .map(|(tag, value)| match value {
                WriteValue::Bool(v) => format!("{tag}={}", u8::from(v)),
                WriteValue::Num(v) => format!("{tag}={v}"),
                WriteValue::Text(v) => format!("{tag}={v:?}"),
            })
            .collect()
    }

    fn answer(&self, tag: &'static str, on: bool, answer: HubAnswer) {
        self.answers.lock().unwrap().insert((tag, on), answer);
    }

    fn hold(&self, tag: &'static str, on: bool) -> Arc<Semaphore> {
        let permits = Arc::new(Semaphore::new(0));
        *self.hold.lock().unwrap() = Some((tag, on, Arc::clone(&permits)));
        permits
    }

    fn start(&self, profile: &TempProfile) -> ServerCore {
        let core = ServerCore::start(profile.config()).unwrap();
        self.connect(&core);
        core
    }

    fn connect(&self, core: &ServerCore) {
        core.set_hub_reader(Some(self.reader.reader()));
        core.set_hub_writer(Some(Arc::new(self.clone())));
    }
}

impl HubWriter for Plant {
    fn hub_id(&self) -> HubIdFuture {
        let hold = self.hold_send.lock().unwrap().clone();
        let id = self.hub_id.to_owned();
        Box::pin(async move {
            if let Some(hold) = hold {
                hold.acquire().await.unwrap().forget();
            }
            Ok(Some(id))
        })
    }

    fn write(&self, write: HubWrite) -> HubWriteFuture {
        let (number, on) = match write.value {
            WriteValue::Bool(v) => (f64::from(u8::from(v)), v),
            WriteValue::Num(v) => (v, true),
            WriteValue::Text(_) => panic!("no automation writes a text"),
        };
        let target = write.target.clone();
        self.calls.lock().unwrap().push((write.target, write.value));
        let answers = self.answers.lock().unwrap();
        let answer = answers
            .iter()
            .find(|((tag, v), _)| *tag == target && *v == on)
            .map_or(HubAnswer::Accepted { audit_id: None }, |(_, a)| a.clone());
        drop(answers);
        let stuck = self.stuck.lock().unwrap().iter().any(|tag| *tag == target);
        if !matches!(answer, HubAnswer::Rejected { .. }) && !stuck {
            self.put(&target, number);
        }
        let held = self.hold.lock().unwrap().clone();
        let held = held.filter(|(tag, v, _)| *tag == target && *v == on);
        Box::pin(async move {
            if let Some((_, _, permits)) = held {
                permits.acquire().await.unwrap().forget();
            }
            answer
        })
    }
}

fn rejected() -> HubAnswer {
    HubAnswer::Rejected {
        reason: "write_rejected".into(),
        audit_id: None,
    }
}

fn unknown() -> HubAnswer {
    HubAnswer::Uncertain {
        reason: "transport".into(),
        audit_id: None,
    }
}

/// The Hub's own answer that it does not know, which names its audit row.
fn told_unknown() -> HubAnswer {
    HubAnswer::Uncertain {
        reason: "write_uncertain".into(),
        audit_id: Some(1),
    }
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(100)).await;
}

async fn resubscribed() {
    tokio::time::sleep(scada_server::SWITCH_LIMIT + Duration::from_secs(1)).await;
}

/// Writes 3 to `T1` on the request `REQ`.
fn automation() -> Value {
    json!({
        "id": A1, "name": "処理1", "enabled": true,
        "trigger": { "kind": "risingEdge", "tag": "REQ" },
        "handshake": {
            "done": "DONE", "ng": "NG", "errorCode": "ERR", "requestOffTimeoutMs": 30000,
        },
        "action": { "kind": "write", "target": "T1", "value": { "constant": 3 } },
    })
}

async fn apply_only(core: &ServerCore, automations: &Value) {
    let mut project: Value = serde_json::from_str(include_str!(
        "../../../examples/read-presentation.project.json"
    ))
    .unwrap();
    project["automations"] = automations.clone();
    core.apply_automations(&project.to_string(), "sha256:1", "管理者")
        .await
        .expect("applied");
}

async fn apply(core: &ServerCore, automations: &Value) {
    apply_only(core, automations).await;
    resubscribed().await;
}

/// A core that runs [`automation`], its request seen off.
async fn running(profile: &TempProfile, plant: &Plant) -> ServerCore {
    let core = plant.start(profile);
    apply(&core, &json!([automation()])).await;
    core
}

async fn restart(core: ServerCore, profile: &TempProfile, plant: &Plant) -> ServerCore {
    core.stop();
    let core = plant.start(profile);
    resubscribed().await;
    core
}

fn open(core: &ServerCore) -> Option<OpenExecution> {
    let mut open = core.open_automation_executions().unwrap();
    assert!(open.len() <= 1);
    open.pop()
}

fn state(core: &ServerCore) -> Option<(ExecutionState, Option<ResultWrite>)> {
    open(core).map(|open| (open.state, open.result_write))
}

/// Oldest first.
fn runs(core: &ServerCore) -> Vec<RunRecord> {
    let mut runs = core.automation_runs(100).unwrap();
    runs.reverse();
    runs
}

#[tokio::test(start_paused = true)]
async fn a_handshake_goes_round_and_round() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running(&profile, &plant).await;
    for round in 0..2 {
        plant.set("REQ", 1.0).await;
        assert_eq!(plant.writes(), ["T1=3", "DONE=1"]);
        let accepted = Some((ExecutionState::Done, Some(ResultWrite::Accepted)));
        assert_eq!(state(&core), accepted);
        // Other changes meanwhile do nothing.
        plant.set("T2", 2.0).await;
        assert!(plant.writes().is_empty());
        plant.set("REQ", 0.0).await;
        assert_eq!(plant.writes(), ["DONE=0"]);
        assert_eq!(state(&core), None);
        let runs = runs(&core);
        assert_eq!(runs.len(), round + 1);
        assert_eq!(runs[round].outcome, RunOutcome::Succeeded);
        assert_eq!(runs[round].writes, 1);
        assert_eq!(runs[round].close_note, Some(CloseNote::Cleared));
        assert_eq!(runs[round].request_late_at_ms, None);
    }
    let relayed = core.write_records(10).unwrap();
    assert!(relayed
        .iter()
        .all(|r| r.on_behalf_of.as_deref() == Some("自動:処理1")));
}

#[tokio::test(start_paused = true)]
async fn a_failure_answers_its_code_then_ng() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running(&profile, &plant).await;
    plant.answer("T1", true, rejected());
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.writes(), ["T1=3", "ERR=3", "NG=1"]);
    assert_eq!(runs(&core)[0].outcome, RunOutcome::Failed);
    plant.set("REQ", 0.0).await;
    // The code stays.
    assert_eq!(plant.writes(), ["NG=0"]);
    assert_eq!(state(&core), None);

    // Tagged out: the target is not written, the answer is.
    let tag = PlaceTag {
        project_id: "project-1".into(),
        project_digest: "sha256:0".into(),
        equipment_id: "e1".into(),
        equipment_code: "e1".into(),
        targets: vec!["T1".into()],
        reason: "点検中".into(),
    };
    core.place_tag(&Caller::Embedded, &tag, &TagUser::unauthenticated())
        .await
        .unwrap();
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.writes(), ["ERR=4", "NG=1"]);
    plant.set("REQ", 0.0).await;
    assert_eq!(plant.writes(), ["NG=0"]);

    // A code the Hub refuses is not followed by `ng`.
    plant.answer("ERR", true, rejected());
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.writes(), ["ERR=4"]);
    let refused = Some((ExecutionState::Ng, Some(ResultWrite::Rejected)));
    assert_eq!(state(&core), refused);
    plant.set("REQ", 0.0).await;
    assert!(plant.writes().is_empty());
    assert_eq!(state(&core), None);
}

#[tokio::test(start_paused = true)]
async fn a_failure_without_ng_and_code_only_waits() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.start(&profile);
    let mut automation = automation();
    automation["handshake"] = json!({ "done": "DONE", "requestOffTimeoutMs": 1000 });
    apply(&core, &json!([automation])).await;
    plant.answer("T1", true, rejected());
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.writes(), ["T1=3"]);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(runs(&core)[0].request_late_at_ms.is_some());
    plant.set("REQ", 0.0).await;
    assert!(plant.writes().is_empty());
    assert_eq!(state(&core), None);
}

#[tokio::test(start_paused = true)]
async fn an_unknown_write_is_not_answered_and_a_late_request_is_noted_once() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running(&profile, &plant).await;
    plant.answer("T1", true, unknown());
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.writes(), ["T1=3"]);
    assert_eq!(state(&core), Some((ExecutionState::Uncertain, None)));
    assert_eq!(open(&core).unwrap().reason.as_deref(), Some("transport"));
    tokio::time::sleep(Duration::from_secs(29)).await;
    assert_eq!(open(&core).unwrap().request_late_at_ms, None);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let late = open(&core).unwrap().request_late_at_ms;
    assert!(late.is_some());
    assert_eq!(runs(&core)[0].request_late_at_ms, late);
    // It goes on waiting.
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(open(&core).unwrap().request_late_at_ms, late);
    assert!(plant.writes().is_empty());
    plant.set("REQ", 0.0).await;
    assert!(plant.writes().is_empty());
    assert_eq!(state(&core), None);
    let run = &runs(&core)[0];
    assert_eq!(run.outcome, RunOutcome::Uncertain);
    assert_eq!(run.close_note, Some(CloseNote::Cleared));
}

#[tokio::test(start_paused = true)]
async fn the_answer_is_sent_once_and_cleared_if_it_may_be_on() {
    // Rejected: nothing to clear. Unknown: it may be on.
    for (answer, write, cleared) in [
        (rejected(), ResultWrite::Rejected, &[][..]),
        (unknown(), ResultWrite::Unknown, &["DONE=0"][..]),
    ] {
        let (profile, plant) = (TempProfile::new(), Plant::new());
        let core = running(&profile, &plant).await;
        plant.answer("DONE", true, answer);
        plant.set("REQ", 1.0).await;
        assert_eq!(plant.writes(), ["T1=3", "DONE=1"]);
        assert_eq!(state(&core), Some((ExecutionState::Done, Some(write))));
        assert!(open(&core).unwrap().reason.is_some());
        let core = restart(core, &profile, &plant).await;
        assert!(plant.writes().is_empty());
        plant.set("REQ", 0.0).await;
        assert_eq!(plant.writes(), cleared);
        assert_eq!(state(&core), None);
    }
}

/// A row of §4.9's table, put into the ledger of a stopped server.
fn leave(profile: &TempProfile, state: &str, write: Option<&str>, outcome: &str) {
    let db = rusqlite::Connection::open(profile.path().join(AUTOMATION_DB)).unwrap();
    db.execute(
        "INSERT INTO runs (id, automation_id, automation_name, revision, trigger_value, \
         triggered_at_ms, outcome, writes, correlation_id) \
         VALUES ('left', ?1, '処理1', 1, 1, 1000, ?2, 0, 'left')",
        [A1, outcome],
    )
    .unwrap();
    db.execute(
        "INSERT INTO executions (request_tag, run_id, automation_id, automation_name, revision, \
         hub_id, done_tag, ng_tag, error_code_tag, state, result_write, started_at_ms, \
         updated_at_ms) VALUES ('REQ', 'left', ?1, '処理1', 1, ?2, 'DONE', 'NG', 'ERR', ?3, ?4, \
         1000, 1000)",
        rusqlite::params![A1, HUB_A, state, write],
    )
    .unwrap();
}

/// Every state a server can be stopped in, with the request on and off when
/// the next one starts.
#[tokio::test(start_paused = true)]
async fn the_next_server_goes_on_from_every_state() {
    use ExecutionState as S;
    use ResultWrite as W;
    struct Left {
        row: (&'static str, Option<&'static str>, &'static str),
        /// The bits on when the server stopped.
        on: &'static [&'static str],
        /// With the request still on: the writes and the state then.
        held: (&'static [&'static str], Option<(S, Option<W>)>),
        /// The writes once it is off.
        fallen: &'static [&'static str],
    }
    let left = |row, on, held, fallen| Left {
        row,
        on,
        held,
        fallen,
    };
    let cases = [
        left(
            ("running", None, "running"),
            &[],
            (&[], Some((S::Uncertain, None))),
            &[],
        ),
        left(
            ("done", Some("unsent"), "succeeded"),
            &[],
            (&["DONE=1"], Some((S::Done, Some(W::Accepted)))),
            &[],
        ),
        left(
            ("done", Some("sending"), "succeeded"),
            &["DONE"],
            (&[], Some((S::Done, Some(W::Unknown)))),
            &["DONE=0"],
        ),
        left(
            ("done", Some("accepted"), "succeeded"),
            &["DONE"],
            (&[], Some((S::Done, Some(W::Accepted)))),
            &["DONE=0"],
        ),
        left(
            ("done", Some("rejected"), "succeeded"),
            &[],
            (&[], Some((S::Done, Some(W::Rejected)))),
            &[],
        ),
        left(
            ("done", Some("unknown"), "succeeded"),
            &[],
            (&[], Some((S::Done, Some(W::Unknown)))),
            &["DONE=0"],
        ),
        left(
            ("ng", Some("unsent"), "failed"),
            &[],
            (&["ERR=1", "NG=1"], Some((S::Ng, Some(W::Accepted)))),
            &[],
        ),
        left(
            ("ng", Some("sending"), "failed"),
            &["NG"],
            (&[], Some((S::Ng, Some(W::Unknown)))),
            &["NG=0"],
        ),
        left(
            ("ng", Some("accepted"), "failed"),
            &["NG"],
            (&[], Some((S::Ng, Some(W::Accepted)))),
            &["NG=0"],
        ),
        left(
            ("uncertain", None, "uncertain"),
            &[],
            (&[], Some((S::Uncertain, None))),
            &[],
        ),
        // The first request fell before: a request on is the next one.
        left(
            ("clearing", Some("accepted"), "succeeded"),
            &["DONE"],
            (
                &["DONE=0", "T1=3", "DONE=1"],
                Some((S::Done, Some(W::Accepted))),
            ),
            &["DONE=0"],
        ),
        left(
            ("clearing", None, "uncertain"),
            &[],
            (&["T1=3", "DONE=1"], Some((S::Done, Some(W::Accepted)))),
            &[],
        ),
    ];
    for case in cases {
        let (state_left, write, outcome) = case.row;
        let name = format!("{state_left} {write:?}");
        for held in [true, false] {
            let (profile, plant) = (TempProfile::new(), Plant::new());
            let core = running(&profile, &plant).await;
            core.stop();
            leave(&profile, state_left, write, outcome);
            for bit in case.on {
                plant.put(bit, 1.0);
            }
            plant.put("REQ", f64::from(u8::from(held)));
            let core = plant.start(&profile);
            resubscribed().await;
            if !held {
                assert_eq!(plant.writes(), case.fallen, "{name}, fallen");
                assert_eq!(state(&core), None, "{name}, fallen");
                assert_eq!(runs(&core).len(), 1, "{name}, fallen");
                assert_eq!(runs(&core)[0].close_note, Some(CloseNote::Cleared));
                continue;
            }
            assert_eq!(plant.writes(), case.held.0, "{name}, held");
            assert_eq!(state(&core), case.held.1, "{name}, held");
            if state_left == "running" {
                assert_eq!(runs(&core)[0].outcome, RunOutcome::Uncertain);
                assert_eq!(runs(&core)[0].reason.as_deref(), Some(RUN_INTERRUPTED));
            }
            // Once more: nothing is done twice. Then it goes to its end.
            let core = restart(core, &profile, &plant).await;
            assert!(plant.writes().is_empty(), "{name}, again");
            plant.set("REQ", 0.0).await;
            assert_eq!(state(&core), None, "{name}, end");
            assert_eq!((plant.value("DONE"), plant.value("NG")), (0.0, 0.0));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_failed_clean_up_is_left_to_the_user_across_a_restart() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running(&profile, &plant).await;
    plant.answer("DONE", false, rejected());
    plant.set("REQ", 1.0).await;
    plant.writes();
    plant.set("REQ", 0.0).await;
    assert_eq!(plant.writes(), ["DONE=0"]);
    let failed = Some((ExecutionState::ClearFailed, Some(ResultWrite::Accepted)));
    assert_eq!(state(&core), failed);
    let core = restart(core, &profile, &plant).await;
    // Neither request level does anything.
    plant.set("REQ", 1.0).await;
    plant.set("REQ", 0.0).await;
    assert!(plant.writes().is_empty());
    assert_eq!(state(&core), failed);

    let run = open(&core).unwrap().run_id;
    assert!(core.retry_automation_cleanup("REQ", "another").is_err());
    // Accepted now, but the bit stays on.
    plant.answers.lock().unwrap().clear();
    plant.stuck.lock().unwrap().push("DONE");
    core.retry_automation_cleanup("REQ", &run).unwrap();
    tokio::time::sleep(Duration::from_secs(9)).await;
    assert_eq!(open(&core).unwrap().state, ExecutionState::Clearing);
    assert!(core.retry_automation_cleanup("REQ", &run).is_err());
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(plant.writes(), ["DONE=0"]);
    assert_eq!(state(&core), failed);
    assert_eq!(open(&core).unwrap().reason.as_deref(), Some(CLEAR_STILL_ON));

    // A request raised meanwhile is taken once it is cleaned up.
    plant.stuck.lock().unwrap().clear();
    plant.set("REQ", 1.0).await;
    core.retry_automation_cleanup("REQ", &run).unwrap();
    settle().await;
    assert_eq!(plant.writes(), ["DONE=0", "T1=3", "DONE=1"]);
    assert_eq!(runs(&core).len(), 2);
}

/// The Hub or the PLC is not reached while the bit is cleared: 0 is written
/// again until it is accepted, without a user.
#[tokio::test(start_paused = true)]
async fn a_clean_up_that_did_not_reach_the_plc_is_tried_again() {
    let not_sent = |reason: &str| HubAnswer::Rejected {
        reason: reason.into(),
        audit_id: None,
    };
    for answer in [not_sent("write_failed"), not_sent("transport")] {
        let (profile, plant) = (TempProfile::new(), Plant::new());
        let core = running(&profile, &plant).await;
        plant.set("REQ", 1.0).await;
        plant.writes();
        let reason = match &answer {
            HubAnswer::Rejected { reason, .. } => reason.clone(),
            _ => unreachable!(),
        };
        plant.answer("DONE", false, answer);
        plant.set("REQ", 0.0).await;
        assert_eq!(plant.writes(), ["DONE=0"], "{reason}");
        let row = open(&core).unwrap();
        assert_eq!(row.state, ExecutionState::Clearing, "{reason}");
        assert_eq!(row.reason.as_deref(), Some(reason.as_str()));
        // The next request waits, and the waits get longer: 5, 10, 20, 30, 30.
        plant.set("REQ", 1.0).await;
        for wait in [5, 10, 20, 30, 30] {
            tokio::time::sleep(Duration::from_secs(wait - 1)).await;
            assert!(plant.writes().is_empty(), "{reason}, before {wait} s");
            tokio::time::sleep(Duration::from_secs(1)).await;
            assert_eq!(plant.writes(), ["DONE=0"], "{reason}, after {wait} s");
        }
        plant.answers.lock().unwrap().clear();
        tokio::time::sleep(Duration::from_secs(30)).await;
        assert_eq!(plant.writes(), ["DONE=0", "T1=3", "DONE=1"], "{reason}");
        assert_eq!(runs(&core).len(), 2);
        assert_eq!(runs(&core)[0].close_note, Some(CloseNote::Cleared));
    }
}

/// For `done` and `ng`, whether the write the Hub does not know of reached the
/// PLC or not: it may do so later, and is left to the user.
#[tokio::test(start_paused = true)]
async fn an_unknown_clean_up_says_nothing_of_the_bit() {
    for (bit, off) in [("DONE", "DONE=0"), ("NG", "NG=0")] {
        for reached in [true, false] {
            let name = format!("{bit}, reached: {reached}");
            let (profile, plant) = (TempProfile::new(), Plant::new());
            let core = running(&profile, &plant).await;
            if bit == "NG" {
                plant.answer("T1", true, rejected());
            }
            plant.set("REQ", 1.0).await;
            assert_eq!(plant.value(bit), 1.0, "{name}");
            plant.writes();
            plant.answer(bit, false, told_unknown());
            if !reached {
                plant.stuck.lock().unwrap().push(bit);
            }
            plant.set("REQ", 0.0).await;
            assert_eq!(plant.writes(), [off], "{name}");
            assert_eq!(plant.value(bit), f64::from(u8::from(!reached)), "{name}");
            let row = open(&core).unwrap();
            assert_eq!(row.state, ExecutionState::ClearFailed, "{name}");
            tokio::time::sleep(Duration::from_secs(60)).await;
            assert!(plant.writes().is_empty(), "{name}");

            plant.answers.lock().unwrap().remove(&(bit, false));
            plant.stuck.lock().unwrap().clear();
            core.retry_automation_cleanup("REQ", &row.run_id).unwrap();
            settle().await;
            assert_eq!(plant.writes(), [off], "{name}");
            assert_eq!(plant.value(bit), 0.0, "{name}");
            assert_eq!(state(&core), None, "{name}");
            assert_eq!(runs(&core).len(), 1, "{name}");
        }
    }
}

/// That 0 may still reach the PLC and clear the next answer, and the PLC would
/// have the action run twice: also when the Hub itself says so, as it may be on
/// its way from the Hub. It is left to the user.
#[tokio::test(start_paused = true)]
async fn a_clean_up_of_an_unknown_result_is_left_to_the_user() {
    for answer in [unknown(), told_unknown()] {
        let (profile, plant) = (TempProfile::new(), Plant::new());
        let core = running(&profile, &plant).await;
        plant.set("REQ", 1.0).await;
        plant.writes();
        plant.answer("DONE", false, answer);
        plant.set("REQ", 0.0).await;
        plant.set("REQ", 1.0).await;
        tokio::time::sleep(Duration::from_secs(120)).await;
        assert_eq!(plant.writes(), ["DONE=0"]);
        let row = open(&core).unwrap();
        assert_eq!(row.state, ExecutionState::ClearFailed);
        assert_eq!(runs(&core).len(), 1);
    }
}

/// The server stops while 0 is written: the next one knows that it was, and
/// writes nothing before the user says so.
#[tokio::test(start_paused = true)]
async fn a_clean_up_the_server_stopped_in_is_left_to_the_user() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running(&profile, &plant).await;
    plant.set("REQ", 1.0).await;
    plant.writes();
    plant.hold("DONE", false);
    plant.set("REQ", 0.0).await;
    assert_eq!(plant.writes(), ["DONE=0"]);
    *plant.hold.lock().unwrap() = None;
    let core = restart(core, &profile, &plant).await;
    plant.set("REQ", 1.0).await;
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert!(plant.writes().is_empty());
    let row = open(&core).unwrap();
    assert_eq!(row.state, ExecutionState::ClearFailed);
    assert_eq!(row.reason.as_deref(), Some("write_uncertain"));
    core.retry_automation_cleanup("REQ", &row.run_id).unwrap();
    settle().await;
    assert_eq!(plant.writes(), ["DONE=0", "T1=3", "DONE=1"]);
}

/// The ledger cannot be read when the result of a 0 is not known: the mark of
/// it is not forgotten, and no other 0 takes it off.
#[tokio::test(start_paused = true)]
async fn an_unknown_clean_up_is_not_forgotten_when_the_ledger_cannot_be_read() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running(&profile, &plant).await;
    plant.set("REQ", 1.0).await;
    plant.writes();
    plant.answer("DONE", false, unknown());
    let held = plant.hold("DONE", false);
    plant.set("REQ", 0.0).await;
    assert_eq!(plant.writes(), ["DONE=0"]);
    let db = rusqlite::Connection::open(profile.path().join(AUTOMATION_DB)).unwrap();
    db.execute_batch("ALTER TABLE executions RENAME TO away;")
        .unwrap();
    *plant.hold.lock().unwrap() = None;
    held.add_permits(1);
    settle().await;
    db.execute_batch("ALTER TABLE away RENAME TO executions;")
        .unwrap();
    assert_eq!(state(&core).unwrap().0, ExecutionState::Clearing);

    // The next would be accepted.
    plant.answers.lock().unwrap().clear();
    plant.set("REQ", 1.0).await;
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert!(plant.writes().is_empty());
    assert_eq!(state(&core).unwrap().0, ExecutionState::ClearFailed);
    assert_eq!(runs(&core).len(), 1);
}

/// 0 was accepted, but the PLC cannot be read after it.
#[tokio::test(start_paused = true)]
async fn a_clean_up_that_cannot_be_read_back_is_tried_again() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running(&profile, &plant).await;
    plant.set("REQ", 1.0).await;
    plant.writes();
    plant.reader.set_bad("DONE", true);
    plant.set("REQ", 0.0).await;
    tokio::time::sleep(Duration::from_secs(11)).await;
    assert_eq!(plant.writes(), ["DONE=0"]);
    let row = open(&core).unwrap();
    assert_eq!(row.state, ExecutionState::Clearing);
    assert_eq!(row.reason.as_deref(), Some(CLEAR_NOT_READ));
    plant.reader.set_bad("DONE", false);
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(plant.writes(), ["DONE=0"]);
    assert_eq!(state(&core), None);
}

/// The server stops in the middle of each write.
#[tokio::test(start_paused = true)]
async fn nothing_is_written_twice_when_the_server_stops_in_a_write() {
    for (target, on, before, after) in [
        ("T1", true, &["T1=3"][..], &[][..]),
        ("DONE", true, &["T1=3", "DONE=1"][..], &["DONE=0"][..]),
    ] {
        let (profile, plant) = (TempProfile::new(), Plant::new());
        let core = running(&profile, &plant).await;
        plant.hold(target, on);
        plant.set("REQ", 1.0).await;
        assert_eq!(plant.writes(), before);
        let core = restart(core, &profile, &plant).await;
        assert!(plant.writes().is_empty(), "{target}");
        plant.set("REQ", 0.0).await;
        assert_eq!(plant.writes(), after, "{target}");
        assert_eq!(state(&core), None);
        assert_eq!(runs(&core).len(), 1);
    }
}

/// The PLC gives the request up and raises the next one: the answer to the
/// first must not be read as the second's.
#[tokio::test(start_paused = true)]
async fn the_result_of_a_request_that_fell_is_not_given_to_the_next() {
    // While the action runs.
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running(&profile, &plant).await;
    let permits = plant.hold("T1", true);
    plant.set("REQ", 1.0).await;
    plant.set("REQ", 0.0).await;
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.writes(), ["T1=3"]);
    permits.add_permits(1);
    settle().await;
    // The first closed unanswered; the second runs.
    assert_eq!(plant.writes(), ["T1=3"]);
    assert_eq!(runs(&core).len(), 2);
    assert_eq!(runs(&core)[0].close_note, Some(CloseNote::Cleared));
    permits.add_permits(1);
    settle().await;
    assert_eq!(plant.writes(), ["DONE=1"]);

    // While the answer waits in the relay.
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running(&profile, &plant).await;
    let permits = plant.hold("T1", true);
    plant.set("REQ", 1.0).await;
    let send = Arc::new(Semaphore::new(0));
    *plant.hold_send.lock().unwrap() = Some(Arc::clone(&send));
    permits.add_permits(1);
    settle().await;
    let sending = Some((ExecutionState::Done, Some(ResultWrite::Sending)));
    assert_eq!(state(&core), sending);
    plant.set("REQ", 0.0).await;
    plant.hold.lock().unwrap().take();
    send.add_permits(1);
    settle().await;
    assert_eq!(plant.writes(), ["T1=3"]);
    assert_eq!(state(&core), None);
    let refused = &core.write_records(1).unwrap()[0];
    assert_eq!(refused.reason.as_deref(), Some("request_withdrawn"));
}

/// The server stops after the result is stored and before the clean-up is:
/// the PLC, which gave up, has raised the next request meanwhile.
#[tokio::test(start_paused = true)]
async fn a_fall_seen_is_kept_by_the_next_server() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running(&profile, &plant).await;
    let _held = plant.hold("T1", true);
    plant.set("REQ", 1.0).await;
    plant.set("REQ", 0.0).await;
    plant.set("REQ", 1.0).await;
    assert_eq!(state(&core), Some((ExecutionState::Running, None)));
    assert!(open(&core).unwrap().request_fell_at_ms.is_some());
    core.stop();
    assert_eq!(plant.writes(), ["T1=3"]);
    let db = rusqlite::Connection::open(profile.path().join(AUTOMATION_DB)).unwrap();
    db.execute_batch(
        "UPDATE executions SET state = 'done', result_write = 'unsent';
         UPDATE runs SET outcome = 'succeeded';",
    )
    .unwrap();
    drop(db);

    let permits = plant.hold("T1", true);
    let core = plant.start(&profile);
    resubscribed().await;
    // The second request runs; nothing is answered until it has ended.
    assert_eq!(plant.writes(), ["T1=3"]);
    assert_eq!(runs(&core).len(), 2);
    assert_eq!(runs(&core)[0].close_note, Some(CloseNote::Cleared));
    permits.add_permits(1);
    settle().await;
    assert_eq!(plant.writes(), ["DONE=1"]);
}

/// The request gets a bad quality while the answer waits in the relay, the
/// Hub still connected: put off, and sent once it is known to be on.
#[tokio::test(start_paused = true)]
async fn an_answer_in_the_relay_waits_while_the_request_is_not_known() {
    for (fails, restarted) in [(false, false), (true, false), (true, true)] {
        let name = format!("fails {fails}, restarted {restarted}");
        let (profile, plant) = (TempProfile::new(), Plant::new());
        let mut core = running(&profile, &plant).await;
        if fails {
            let mut answers = plant.answers.lock().unwrap();
            answers.insert(("T1", true), rejected());
        }
        let acting = plant.hold("T1", true);
        plant.set("REQ", 1.0).await;
        let send = Arc::new(Semaphore::new(0));
        *plant.hold_send.lock().unwrap() = Some(Arc::clone(&send));
        acting.add_permits(1);
        settle().await;
        if fails {
            // `errorCode` goes out; `ng` is the one that waits.
            send.add_permits(1);
            settle().await;
            assert_eq!(plant.writes(), ["T1=3", "ERR=3"], "{name}");
        } else {
            assert_eq!(plant.writes(), ["T1=3"], "{name}");
        }
        plant.reader.set_bad("REQ", true);
        plant.set("REQ", 1.0).await;
        send.add_permits(1);
        settle().await;
        assert_eq!(plant.writes(), Vec::<String>::new(), "{name}");
        let refused = &core.write_records(1).unwrap()[0];
        assert_eq!(refused.reason.as_deref(), Some("request_unknown"), "{name}");
        let row = open(&core).unwrap();
        assert_eq!(row.result_write, Some(ResultWrite::Unsent), "{name}");
        assert_eq!((row.code_accepted, row.put_off), (fails, 1), "{name}");

        plant.hold_send.lock().unwrap().take();
        if restarted {
            core = restart(core, &profile, &plant).await;
            assert_eq!(plant.writes(), Vec::<String>::new(), "{name}");
        }
        plant.reader.set_bad("REQ", false);
        plant.set("REQ", 1.0).await;
        let (bit, off) = if fails {
            ("NG=1", "NG=0")
        } else {
            ("DONE=1", "DONE=0")
        };
        assert_eq!(plant.writes(), [bit], "{name}");
        plant.set("REQ", 0.0).await;
        assert_eq!(plant.writes(), [off], "{name}");
        assert_eq!(state(&core), None, "{name}");
        assert_eq!(runs(&core).len(), 1, "{name}");
    }
}

/// While the Hub was away the request may have fallen and the next one been
/// raised: no result, no second run, until it was seen off.
#[tokio::test(start_paused = true)]
async fn a_result_is_not_given_across_a_lost_hub() {
    for (bad, restarted) in [(false, false), (false, true), (true, false)] {
        let name = format!("bad {bad}, restarted {restarted}");
        let (profile, plant) = (TempProfile::new(), Plant::new());
        let mut core = running(&profile, &plant).await;
        let permits = plant.hold("T1", true);
        plant.set("REQ", 1.0).await;
        if bad {
            // Its value is not known already when the Hub is lost.
            plant.reader.set_bad("REQ", true);
            plant.set("REQ", 1.0).await;
        }
        plant
            .reader
            .set_connection(TagClientConnectionState::Reconnecting, None);
        settle().await;
        permits.add_permits(1);
        settle().await;
        assert_eq!(plant.writes(), ["T1=3"], "{name}");
        let unsent = Some((ExecutionState::Done, Some(ResultWrite::Unsent)));
        assert_eq!(state(&core), unsent, "{name}");
        assert!(open(&core).unwrap().request_lost_at_ms.is_some(), "{name}");
        // Back, the request on.
        plant.reader.set_bad("REQ", false);
        if restarted {
            core = restart(core, &profile, &plant).await;
        }
        plant.set("REQ", 1.0).await;
        resubscribed().await;
        assert_eq!(plant.writes(), Vec::<String>::new(), "{name}");
        assert_eq!(state(&core), unsent, "{name}");
        assert_eq!(runs(&core).len(), 1, "{name}");
        // Off and on again: the next request, answered as usual.
        plant.set("REQ", 0.0).await;
        assert_eq!(state(&core), None, "{name}");
        permits.add_permits(1);
        plant.set("REQ", 1.0).await;
        assert_eq!(plant.writes(), ["T1=3", "DONE=1"], "{name}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_request_not_known_to_be_on_is_waited_for() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running(&profile, &plant).await;
    let permits = plant.hold("T1", true);
    plant.set("REQ", 1.0).await;
    plant.reader.set_bad("REQ", true);
    plant.set("REQ", 1.0).await;
    permits.add_permits(1);
    settle().await;
    assert_eq!(plant.writes(), ["T1=3"]);
    let unsent = Some((ExecutionState::Done, Some(ResultWrite::Unsent)));
    assert_eq!(state(&core), unsent);
    plant.reader.set_bad("REQ", false);
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.writes(), ["DONE=1"]);
}

/// At the start the host gives the reader first, then the writer.
#[tokio::test(start_paused = true)]
async fn requests_answers_and_clean_ups_wait_for_the_writer() {
    for (left, write, outcome, writes) in [
        ("done", Some("unsent"), "succeeded", &["DONE=1"][..]),
        (
            "clearing",
            Some("accepted"),
            "succeeded",
            &["DONE=0", "T1=3", "DONE=1"][..],
        ),
        ("", None, "", &["T1=3", "DONE=1"][..]),
    ] {
        let (profile, plant) = (TempProfile::new(), Plant::new());
        running(&profile, &plant).await.stop();
        if !left.is_empty() {
            leave(&profile, left, write, outcome);
        }
        plant.put("REQ", 1.0);
        let core = ServerCore::start(profile.config()).unwrap();
        core.set_hub_reader(Some(plant.reader.reader()));
        resubscribed().await;
        plant.set("T2", 2.0).await;
        assert!(plant.writes().is_empty());
        core.set_hub_writer(Some(Arc::new(plant.clone())));
        settle().await;
        assert_eq!(plant.writes(), writes, "{left}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_changed_hub_closes_without_a_write_and_the_request_is_not_run_again() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running(&profile, &plant).await;
    plant.set("REQ", 1.0).await;
    plant.writes();
    let other = Plant::of(HUB_B);
    other.put("REQ", 1.0);
    other.connect(&core);
    core.hub_catalog().await.unwrap();
    resubscribed().await;
    assert_eq!(state(&core), None);
    assert_eq!(runs(&core)[0].close_note, Some(CloseNote::HubChanged));
    // Off there says nothing of the first Hub's request.
    other.set("REQ", 0.0).await;
    // Back on the first Hub with the same request on, also after a restart.
    plant.connect(&core);
    core.hub_catalog().await.unwrap();
    resubscribed().await;
    let core = restart(core, &profile, &plant).await;
    assert!(plant.writes().is_empty() && other.writes().is_empty());
    assert_eq!(runs(&core).len(), 1);
    plant.put("DONE", 0.0);
    plant.set("REQ", 0.0).await;
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.writes(), ["T1=3", "DONE=1"]);
}

#[tokio::test(start_paused = true)]
async fn a_request_raised_while_the_server_was_away_is_taken_once() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running(&profile, &plant).await;
    core.stop();
    plant.put("REQ", 1.0);
    let core = plant.start(&profile);
    resubscribed().await;
    assert_eq!(plant.writes(), ["T1=3", "DONE=1"]);
    let core = restart(core, &profile, &plant).await;
    assert!(plant.writes().is_empty());
    assert_eq!(runs(&core).len(), 1);
}

#[tokio::test(start_paused = true)]
async fn an_old_request_is_not_taken_by_a_new_enabled_or_resumed_automation() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    // On already when applied, and after a restart.
    plant.put("REQ", 1.0);
    let core = running(&profile, &plant).await;
    let core = restart(core, &profile, &plant).await;
    assert!(plant.writes().is_empty());
    plant.set("REQ", 0.0).await;
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.writes(), ["T1=3", "DONE=1"]);
    plant.set("REQ", 0.0).await;
    assert_eq!(plant.writes(), ["DONE=0"]);

    // Disabled, raised, enabled again.
    let mut off = automation();
    off["enabled"] = json!(false);
    apply(&core, &json!([off])).await;
    plant.set("REQ", 1.0).await;
    apply(&core, &json!([automation()])).await;
    let core = restart(core, &profile, &plant).await;
    assert!(plant.writes().is_empty());
    plant.set("REQ", 0.0).await;

    // Stopped, raised, resumed; under another id, stopped by the request.
    core.stop_automation(A1, "管理者").unwrap();
    plant.set("REQ", 1.0).await;
    let mut again = automation();
    again["id"] = json!(A2);
    apply(&core, &json!([again])).await;
    assert!(support::resume(&core, A2).unwrap());
    settle().await;
    let core = restart(core, &profile, &plant).await;
    assert!(plant.writes().is_empty());
    assert!(core.stopped_automations().unwrap().is_empty());
    plant.set("REQ", 0.0).await;
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.writes(), ["T1=3", "DONE=1"]);
    plant.set("REQ", 0.0).await;
    plant.writes();

    // Resumed while off: the next one counts.
    core.stop_automation(A2, "管理者").unwrap();
    assert!(support::resume(&core, A2).unwrap());
    settle().await;
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.writes(), ["T1=3", "DONE=1"]);
}

/// The requests standing in the view, with the reason.
fn standing(core: &ServerCore) -> Vec<(String, StandingReason)> {
    let status = core.automation_status().unwrap();
    let standing = status.standing_requests.into_iter();
    standing.map(|r| (r.request_tag, r.reason)).collect()
}

#[tokio::test(start_paused = true)]
async fn the_view_shows_a_request_that_stands_and_is_not_taken() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.start(&profile);
    assert_eq!(core.automation_status().unwrap().applied, None);
    plant.put("REQ", 1.0);
    apply(&core, &json!([automation()])).await;
    let status = core.automation_status().unwrap();
    assert_eq!(status.applied.unwrap().revision, 1);
    assert_eq!(status.on_applied_hub, Some(true));
    let request = |reason| vec![("REQ".to_owned(), reason)];
    assert_eq!(standing(&core), request(StandingReason::NotSeenOff));
    plant.set("REQ", 0.0).await;
    assert!(standing(&core).is_empty());

    // Taken: an open execution, not a standing request, also when stopped.
    plant.set("REQ", 1.0).await;
    core.stop_automation(A1, "管理者").unwrap();
    let status = core.automation_status().unwrap();
    assert_eq!(status.open_executions.len(), 1);
    assert_eq!(status.stopped.len(), 1);
    assert!(status.standing_requests.is_empty());

    plant.set("REQ", 0.0).await;
    plant.set("REQ", 1.0).await;
    assert_eq!(standing(&core), request(StandingReason::Stopped));
    assert!(support::resume(&core, A1).unwrap());
    settle().await;
    assert_eq!(standing(&core), request(StandingReason::NotSeenOff));
    let mut off = automation();
    off["enabled"] = json!(false);
    apply(&core, &json!([off])).await;
    assert!(standing(&core).is_empty());

    // Nothing is known of the bit on another Hub.
    apply(&core, &json!([automation()])).await;
    assert_eq!(standing(&core), request(StandingReason::NotSeenOff));
    core.stop();
    let other = Plant::of(HUB_B);
    other.put("REQ", 1.0);
    let core = other.start(&profile);
    resubscribed().await;
    assert_eq!(
        core.automation_status().unwrap().on_applied_hub,
        Some(false)
    );
    assert!(standing(&core).is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_unknown_write_stays_in_the_view_until_a_later_run_succeeds() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running(&profile, &plant).await;
    let unresolved = |core: &ServerCore| {
        let status = core.automation_status().unwrap();
        let runs = status.uncertain_runs.into_iter();
        runs.map(|run| run.id).collect::<Vec<_>>()
    };
    let ask = || async {
        plant.set("REQ", 1.0).await;
        plant.set("REQ", 0.0).await;
        settle().await;
    };
    plant.answer("T1", true, unknown());
    ask().await;
    let first = vec![runs(&core)[0].id.clone()];
    assert_eq!(unresolved(&core), first);
    // A refused one changes nothing of it; nor does a restart.
    plant.answer("T1", true, rejected());
    ask().await;
    assert_eq!(runs(&core)[1].outcome, RunOutcome::Failed);
    assert_eq!(unresolved(&core), first);
    let core = restart(core, &profile, &plant).await;
    assert_eq!(unresolved(&core), first);
    plant.answers.lock().unwrap().clear();
    ask().await;
    assert_eq!(runs(&core)[2].outcome, RunOutcome::Succeeded);
    assert!(unresolved(&core).is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_stopped_automation_still_answers_and_cleans_up() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running(&profile, &plant).await;
    let permits = plant.hold("T1", true);
    plant.set("REQ", 1.0).await;
    core.stop_automation(A1, "管理者").unwrap();
    permits.add_permits(1);
    settle().await;
    assert_eq!(plant.writes(), ["T1=3", "DONE=1"]);
    let core = restart(core, &profile, &plant).await;
    plant.set("REQ", 0.0).await;
    assert_eq!(plant.writes(), ["DONE=0"]);
    plant.set("REQ", 1.0).await;
    assert!(plant.writes().is_empty());
    assert_eq!(runs(&core).len(), 1);
}

#[tokio::test(start_paused = true)]
async fn an_execution_outlives_its_automation() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running(&profile, &plant).await;
    plant.set("REQ", 1.0).await;
    plant.writes();
    apply(&core, &json!([])).await;
    assert!(plant.writes().is_empty());
    let core = restart(core, &profile, &plant).await;
    plant.set("REQ", 0.0).await;
    assert_eq!(plant.writes(), ["DONE=0"]);
    let run = &runs(&core)[0];
    assert_eq!(run.close_note, Some(CloseNote::ClearedAfterChange));
    plant.set("REQ", 1.0).await;
    assert!(plant.writes().is_empty());
}

/// `done` on already when an automation first watches it is not its rise.
#[tokio::test(start_paused = true)]
async fn an_answer_on_already_does_not_trigger_the_one_that_watches_it() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = running(&profile, &plant).await;
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.writes(), ["T1=3", "DONE=1"]);
    let watches = json!({
        "id": A2, "name": "処理2", "enabled": true,
        "trigger": { "kind": "risingEdge", "tag": "DONE" },
        "action": { "kind": "write", "target": "T2", "value": { "constant": 5 } },
    });
    apply(&core, &json!([automation(), watches])).await;
    assert!(plant.writes().is_empty());
    plant.set("REQ", 0.0).await;
    assert_eq!(plant.writes(), ["DONE=0"]);
    plant.set("REQ", 1.0).await;
    assert_eq!(plant.writes(), ["T1=3", "DONE=1", "T2=5"]);
}

/// Holds the engine at its first question until released.
struct HeldLease {
    asked: Arc<AtomicBool>,
    release: Mutex<Option<mpsc::Receiver<()>>>,
}

impl ExecutionLease for HeldLease {
    fn may_execute(&self) -> bool {
        let held = self.release.lock().unwrap().take();
        if let Some(held) = held {
            self.asked.store(true, Ordering::SeqCst);
            let _ = held.recv_timeout(Duration::from_secs(20));
        }
        true
    }
}

fn hold_engine(core: &ServerCore) -> (Arc<AtomicBool>, mpsc::Sender<()>) {
    let (release, held) = mpsc::channel();
    let asked = Arc::new(AtomicBool::new(false));
    core.set_execution_lease(Arc::new(HeldLease {
        asked: Arc::clone(&asked),
        release: Mutex::new(Some(held)),
    }));
    (asked, release)
}

async fn until(what: &str, mut holds: impl FnMut() -> bool) {
    let wait = async {
        while !holds() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), wait)
        .await
        .unwrap_or_else(|_| panic!("not in time: {what}"));
}

/// On the real clock and several threads: the action ends while the engine
/// has not read yet that the request fell.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_answer_is_not_begun_before_every_state_is_read() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.start(&profile);
    let other = json!({
        "id": A2, "name": "処理2", "enabled": true,
        "trigger": { "kind": "risingEdge", "tag": "REQ2" },
        "action": { "kind": "write", "target": "T2", "value": { "constant": 5 } },
    });
    apply_only(&core, &json!([automation(), other])).await;
    until("subscribed", || !plant.reader.subscribed().is_empty()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let permits = plant.hold("T1", true);
    plant.put("REQ", 1.0);
    until("acting", || plant.calls.lock().unwrap().len() == 1).await;
    let (asked, release) = hold_engine(&core);
    plant.put("REQ2", 1.0);
    until("held", || asked.load(Ordering::SeqCst)).await;
    permits.add_permits(1);
    until("acted", || runs(&core)[0].outcome == RunOutcome::Succeeded).await;
    plant.put("REQ", 0.0);
    tokio::time::sleep(Duration::from_millis(200)).await;
    release.send(()).unwrap();
    until("closed", || state(&core).is_none()).await;
    until("the other ran", || {
        runs(&core).len() == 2 && runs(&core)[1].outcome == RunOutcome::Succeeded
    })
    .await;
    assert_eq!(plant.writes(), ["T1=3", "T2=5"]);
    // Not even begun.
    assert_eq!(core.write_records(10).unwrap().len(), 2);
}

/// The same once the answer waits in the relay: what is published counts
/// there, read by the engine or not, also when the next request is on
/// already.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_answer_is_not_sent_before_the_engine_has_read_every_state() {
    for again in [false, true] {
        let (profile, plant) = (TempProfile::new(), Plant::new());
        let core = plant.start(&profile);
        let other = json!({
            "id": A2, "name": "処理2", "enabled": true,
            "trigger": { "kind": "risingEdge", "tag": "REQ2" },
            "action": { "kind": "write", "target": "T2", "value": { "constant": 5 } },
        });
        apply_only(&core, &json!([automation(), other])).await;
        until("subscribed", || !plant.reader.subscribed().is_empty()).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let permits = plant.hold("T1", true);
        plant.put("REQ", 1.0);
        until("acting", || plant.calls.lock().unwrap().len() == 1).await;
        let send = Arc::new(Semaphore::new(0));
        *plant.hold_send.lock().unwrap() = Some(Arc::clone(&send));
        permits.add_permits(1);
        let sending = Some((ExecutionState::Done, Some(ResultWrite::Sending)));
        until("sending", || state(&core) == sending).await;
        let (asked, release) = hold_engine(&core);
        plant.put("REQ2", 1.0);
        until("held", || asked.load(Ordering::SeqCst)).await;
        // Each published on its own.
        plant.put("REQ", 0.0);
        tokio::time::sleep(Duration::from_millis(200)).await;
        if again {
            plant.put("REQ", 1.0);
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        plant.hold_send.lock().unwrap().take();
        send.add_permits(1);
        // Longer than the relay waits for the engine.
        tokio::time::sleep(Duration::from_millis(1_500)).await;
        assert_eq!(plant.writes(), ["T1=3"], "again {again}");
        release.send(()).unwrap();
        let ran = if again { 3 } else { 2 };
        until("the others", || runs(&core).len() == ran).await;
        until("closed", || {
            runs(&core)[0].close_note == Some(CloseNote::Cleared)
        })
        .await;
        until("the writes", || {
            plant.calls.lock().unwrap().len() == ran - 1
        })
        .await;
        let mut writes = plant.writes();
        writes.sort();
        if !again {
            assert_eq!(writes, ["T2=5"]);
            continue;
        }
        // The next request runs, and has no answer until it has ended.
        assert_eq!(writes, ["T1=3", "T2=5"]);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(plant.writes(), Vec::<String>::new());
        permits.add_permits(1);
        until("answered", || !plant.calls.lock().unwrap().is_empty()).await;
        assert_eq!(plant.writes(), ["DONE=1"]);
    }
}

/// The engine falls behind so far that the fall is among the values lost:
/// the request that is on may be the next one, so it gets no result, also
/// not from the next server, and nothing runs again until it was off.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_result_is_not_given_across_lost_values() {
    for queued in [true, false] {
        let name = format!("queued {queued}");
        let (profile, plant) = (TempProfile::new(), Plant::new());
        let core = plant.start(&profile);
        let other = json!({
            "id": A2, "name": "処理2", "enabled": true,
            "trigger": { "kind": "risingEdge", "tag": "REQ2" },
            "action": { "kind": "write", "target": "T2", "value": { "constant": 5 } },
        });
        apply_only(&core, &json!([automation(), other])).await;
        until("subscribed", || !plant.reader.subscribed().is_empty()).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let permits = plant.hold("T1", true);
        plant.put("REQ", 1.0);
        until("acting", || plant.calls.lock().unwrap().len() == 1).await;
        let send = Arc::new(Semaphore::new(0));
        if queued {
            *plant.hold_send.lock().unwrap() = Some(Arc::clone(&send));
            permits.add_permits(1);
            let sending = Some((ExecutionState::Done, Some(ResultWrite::Sending)));
            until("sending", || state(&core) == sending).await;
        }
        let (asked, release) = hold_engine(&core);
        plant.put("REQ2", 1.0);
        until("held", || asked.load(Ordering::SeqCst)).await;
        plant.put("REQ", 0.0);
        tokio::time::sleep(Duration::from_millis(100)).await;
        // Well over the states kept for the engine; on in every one.
        for v in 1..=1_000 {
            plant.put("REQ", f64::from(v));
            let next = std::time::Instant::now() + Duration::from_millis(1);
            while std::time::Instant::now() < next {
                tokio::task::yield_now().await;
            }
        }
        release.send(()).unwrap();
        until("lost", || {
            open(&core).is_some_and(|row| row.request_lost_at_ms.is_some())
        })
        .await;
        plant.hold_send.lock().unwrap().take();
        send.add_permits(1);
        if !queued {
            permits.add_permits(1);
        }
        let unsent = Some((ExecutionState::Done, Some(ResultWrite::Unsent)));
        until("withheld", || state(&core) == unsent).await;
        until("the other ran", || plant.calls.lock().unwrap().len() == 2).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        let mut writes = plant.writes();
        writes.sort();
        assert_eq!(writes, ["T1=3", "T2=5"], "{name}");
        assert_eq!(state(&core), unsent, "{name}");

        core.stop();
        let core = plant.start(&profile);
        tokio::time::sleep(Duration::from_millis(1_000)).await;
        assert_eq!(plant.writes(), Vec::<String>::new(), "{name}");
        assert_eq!(state(&core), unsent, "{name}");
        // Off and on again: the next request, answered as usual.
        plant.put("REQ", 0.0);
        until("closed", || state(&core).is_none()).await;
        permits.add_permits(1);
        plant.put("REQ", 1.0);
        until("answered", || plant.calls.lock().unwrap().len() == 2).await;
        assert_eq!(plant.writes(), ["T1=3", "DONE=1"], "{name}");
    }
}

/// On the real clock and several threads, as the engine is held in one: an
/// off published before the resume, but read after it, does not count.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_off_from_before_the_resume_does_not_let_the_request_in() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.start(&profile);
    let other = json!({
        "id": A2, "name": "処理2", "enabled": true,
        "trigger": { "kind": "risingEdge", "tag": "REQ2" },
        "action": { "kind": "write", "target": "T2", "value": { "constant": 5 } },
    });
    apply_only(&core, &json!([automation(), other])).await;
    until("subscribed", || !plant.reader.subscribed().is_empty()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    core.stop_automation(A1, "管理者").unwrap();
    plant.put("REQ", 1.0);
    tokio::time::sleep(Duration::from_millis(200)).await;

    let (asked, release) = hold_engine(&core);
    plant.put("REQ2", 1.0);
    until("held", || asked.load(Ordering::SeqCst)).await;
    for v in [0.0, 1.0] {
        plant.put("REQ", v);
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(support::resume(&core, A1).unwrap());
    release.send(()).unwrap();
    until("the other ran", || runs(&core).len() == 1).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(runs(&core).len(), 1);
    for v in [0.0, 1.0] {
        plant.put("REQ", v);
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    until("ran", || runs(&core).len() == 2).await;
    assert_eq!(runs(&core)[1].automation_id, A1);
}

#[tokio::test(start_paused = true)]
async fn a_resume_confirmed_before_a_change_is_refused() {
    let (profile, plant) = (TempProfile::new(), Plant::new());
    let core = plant.start(&profile);
    apply(&core, &json!([automation()])).await;
    core.stop_automation(A1, "管理者").unwrap();
    let refused = |confirmed| {
        let error = core.resume_automation(A1, confirmed).unwrap_err();
        assert_eq!(error.code, scada_server::ErrorCode::InvalidRequest);
        assert_eq!(core.stopped_automations().unwrap().len(), 1);
    };

    // The same automation, applied again with another write.
    let older = support::confirm_resume(&core, A1);
    let mut changed = automation();
    changed["action"]["value"]["constant"] = json!(9);
    apply(&core, &json!([changed])).await;
    refused(&older);

    // Resumed and stopped again: another stop.
    let first = support::confirm_resume(&core, A1);
    assert!(support::resume(&core, A1).unwrap());
    assert!(!core.resume_automation(A1, &first).unwrap());
    core.stop_automation(A1, "管理者").unwrap();
    refused(&first);

    // Under another id the stop of the request is confirmed with it.
    let mut renamed = automation();
    renamed["id"] = json!(A2);
    apply(&core, &json!([renamed])).await;
    let shown = support::confirm_resume(&core, A2);
    let stopped = core.stopped_automations().unwrap();
    assert_eq!(stopped[0].automation_id, A1);
    assert_eq!(shown.stops, [stopped[0].stop_id.clone()]);
    assert!(core.resume_automation(A2, &shown).unwrap());
    core.stop();
}
