//! The engine of the automations (S10b A2-3, server-automation design §4.3,
//! §4.4, §4.8, §4.10, §4.11) through the public core with a mock Hub.
//!
//! The clock is paused except in the timer's test: a sleep then ends only
//! once every task waits, so [`settle`] sees all that a change causes.
mod support;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use banto_tagclient::TagClientConnectionState;
use scada_server::{
    Caller, ExecutionLease, HubAnswer, PlaceTag, RelayOutcome, RunOutcome, RunRecord, ServerClient,
    ServerCore, TagUser, WriteValue, RUN_INTERRUPTED, RUN_OVERLAPPED, UNSUPPORTED_ACTION,
};
use serde_json::{json, Value};
use support::reader::{catalog_json, hub_status, MockReader};
use support::{MockHub, Seen, TempProfile, HUB_A, HUB_B};

const A1: &str = "0199f900-0000-7000-8000-000000000001";
const A2: &str = "0199f900-0000-7000-8000-000000000002";
const A3: &str = "0199f900-0000-7000-8000-000000000003";

/// `B1`–`B3` are bits, `T1`–`T3` are `f32` (1.5 unless set).
fn reader() -> MockReader {
    let hub = MockReader::connected();
    let mut catalog = catalog_json(&["B1", "B2", "B3", "T1", "T2", "T3"]);
    for i in 0..3 {
        catalog["tags"][i]["data_type"] = json!("bit");
    }
    hub.script().catalog = serde_json::from_value(catalog).unwrap();
    for bit in ["B1", "B2", "B3"] {
        hub.set_value(bit, 0.0);
    }
    hub
}

fn project(automations: &Value) -> String {
    let mut base: Value = serde_json::from_str(include_str!(
        "../../../examples/read-presentation.project.json"
    ))
    .unwrap();
    base["automations"] = automations.clone();
    base.to_string()
}

/// Writes 3 to `target` on the rising edge of `tag`.
fn rising(id: &str, tag: &str, target: &str) -> Value {
    json!({
        "id": id, "name": format!("処理{}", &id[id.len() - 1..]), "enabled": true,
        "trigger": { "kind": "risingEdge", "tag": tag },
        "action": { "kind": "write", "target": target, "value": { "constant": 3 } },
    })
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(50)).await;
}

/// Longer than a change of the wanted tags takes to replace the
/// subscription: the mock's is live from the start, which the server only
/// notices at its limit for a switch.
async fn resubscribed() {
    tokio::time::sleep(scada_server::SWITCH_LIMIT + Duration::from_secs(1)).await;
}

async fn apply(core: &ServerCore, automations: &Value) {
    core.apply_automations(&project(automations), "sha256:1", "管理者")
        .await
        .expect("applied");
    resubscribed().await;
}

fn start(profile: &TempProfile, reader: &MockReader, hub: &MockHub) -> ServerCore {
    let core = ServerCore::start(profile.config()).unwrap();
    core.set_hub_reader(Some(reader.reader()));
    core.set_hub_writer(Some(hub.writer()));
    core
}

async fn set(reader: &MockReader, tag: &str, value: f64) {
    reader.set_value(tag, value);
    settle().await;
}

async fn pulse(reader: &MockReader, tag: &str) {
    set(reader, tag, 1.0).await;
    set(reader, tag, 0.0).await;
}

/// Oldest first.
fn runs(core: &ServerCore) -> Vec<RunRecord> {
    let mut runs = core.automation_runs(100).unwrap();
    runs.reverse();
    runs
}

#[tokio::test(start_paused = true)]
async fn a_rising_edge_writes_the_source_read_then_and_is_recorded() {
    let (profile, reader, hub) = (TempProfile::new(), reader(), MockHub::accepting());
    // On before it is first seen: not an edge.
    reader.set_value("B1", 1.0);
    let core = start(&profile, &reader, &hub);
    let mut automation = rising(A1, "B1", "T2");
    automation["action"]["value"] = json!({ "tag": "T3" });
    apply(&core, &json!([automation])).await;
    set(&reader, "B1", 0.0).await;
    assert!(runs(&core).is_empty() && hub.calls().is_empty());

    reader.script().read_values.insert("T3".into(), 7.25);
    set(&reader, "B1", 1.0).await;
    let runs = runs(&core);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].outcome, RunOutcome::Succeeded);
    assert_eq!((runs[0].writes, runs[0].revision), (1, 1));
    assert_eq!(runs[0].automation_id, A1);
    assert_eq!(runs[0].trigger_value, Some(1.0));
    assert!(runs[0].finished_at_ms.is_some());

    let calls = hub.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].target, "T2");
    assert_eq!(calls[0].value, WriteValue::Num(7.25));
    assert_eq!(calls[0].on_behalf_of, "自動:処理1");
    assert_eq!(
        calls[0].correlation_id,
        format!("{}:1", runs[0].correlation_id)
    );
    let record = &core.write_records(10).unwrap()[0];
    assert_eq!(record.correlation_id, calls[0].correlation_id);
    assert_eq!(record.project_digest, "sha256:1");
}

#[tokio::test(start_paused = true)]
async fn a_bit_is_copied_as_a_boolean_and_every_signal_kind_triggers() {
    let (profile, reader, hub) = (TempProfile::new(), reader(), MockHub::accepting());
    let core = start(&profile, &reader, &hub);
    let mut falling = rising(A1, "B1", "B2");
    falling["trigger"]["kind"] = json!("fallingEdge");
    falling["action"]["value"] = json!({ "tag": "B3" });
    let mut changed = rising(A2, "T1", "T2");
    changed["trigger"]["kind"] = json!("valueChanged");
    apply(&core, &json!([falling, changed])).await;
    reader.script().read_values.insert("B3".into(), 1.0);
    set(&reader, "B1", 1.0).await;
    assert!(hub.calls().is_empty());
    set(&reader, "B1", 0.0).await;
    assert_eq!(hub.calls()[0].value, WriteValue::Bool(true));
    set(&reader, "T1", 2.5).await;
    assert_eq!(hub.calls()[1].target, "T2");
    assert_eq!(runs(&core)[1].trigger_value, Some(2.5));
}

#[tokio::test(start_paused = true)]
async fn an_apply_keeps_what_ran_and_starts_the_new_ones_anew() {
    let (profile, reader, hub) = (TempProfile::new(), reader(), MockHub::accepting());
    let core = start(&profile, &reader, &hub);
    apply(&core, &json!([rising(A1, "B1", "T1")])).await;
    // B2 is on already when the second automation first watches it; the rise
    // of B1 is first seen in the subscription that replaces this one for B2.
    reader.set_value("B2", 1.0);
    core.apply_automations(
        &project(&json!([rising(A1, "B1", "T2"), rising(A2, "B2", "T3")])),
        "sha256:2",
        "管理者",
    )
    .await
    .unwrap();
    reader.set_value_for_new_subscriptions("B1", 1.0);
    resubscribed().await;
    let first = runs(&core);
    assert_eq!(first.len(), 1, "{first:?}");
    assert_eq!(
        (first[0].automation_id.as_str(), first[0].revision),
        (A1, 2)
    );
    // The target of the definition the run started with.
    assert_eq!(hub.calls()[0].target, "T2");

    set(&reader, "B2", 0.0).await;
    set(&reader, "B2", 1.0).await;
    assert_eq!(hub.calls()[1].target, "T3");

    // Disabled, then enabled again with the tag on: 0 must be seen first.
    let mut off = rising(A1, "B1", "T2");
    off["enabled"] = json!(false);
    set(&reader, "B1", 0.0).await;
    apply(&core, &json!([off])).await;
    set(&reader, "B1", 1.0).await;
    apply(&core, &json!([rising(A1, "B1", "T2")])).await;
    assert_eq!(runs(&core).len(), 2);
    set(&reader, "B1", 0.0).await;
    set(&reader, "B1", 1.0).await;
    assert_eq!(runs(&core).len(), 3);
}

#[tokio::test(start_paused = true)]
async fn an_edge_over_a_disconnection_is_not_taken() {
    let (profile, reader, hub) = (TempProfile::new(), reader(), MockHub::accepting());
    let core = start(&profile, &reader, &hub);
    apply(&core, &json!([rising(A1, "B1", "T1")])).await;
    reader.set_connection(TagClientConnectionState::Reconnecting, None);
    settle().await;
    set(&reader, "B1", 1.0).await;
    resubscribed().await;
    assert!(runs(&core).is_empty());
    set(&reader, "B1", 0.0).await;
    set(&reader, "B1", 1.0).await;
    assert_eq!(runs(&core).len(), 1);
}

#[tokio::test(start_paused = true)]
async fn only_the_runaway_is_stopped_and_stays_so_until_resumed() {
    let (profile, reader, hub) = (TempProfile::new(), reader(), MockHub::accepting());
    let core = start(&profile, &reader, &hub);
    let mut runaway = rising(A1, "B1", "T1");
    runaway["limit"] = json!({ "perMinute": 2 });
    let automations = json!([runaway, rising(A2, "B2", "T2")]);
    apply(&core, &automations).await;
    for _ in 0..4 {
        pulse(&reader, "B1").await;
    }
    assert_eq!(runs(&core).len(), 2);
    let stopped = core.stopped_automations().unwrap();
    assert_eq!(stopped.len(), 1);
    assert_eq!(
        (stopped[0].automation_id.as_str(), stopped[0].starts),
        (A1, 2)
    );
    assert_eq!(stopped[0].stopped_by, None);

    // The other automation and a terminal's write go on.
    pulse(&reader, "B2").await;
    assert_eq!(runs(&core).len(), 3);
    let catalog = core.hub_catalog().await.unwrap();
    let seen = Seen {
        instance_id: catalog.instance_id,
        hub_id: HUB_A,
        generation: catalog.hub_generation,
    };
    let manual = core
        .client()
        .write(&seen.request("e1", "T3", "m-1"))
        .await
        .unwrap();
    assert_eq!(manual.outcome, RelayOutcome::Accepted);

    // An apply and a restart do not resume it.
    apply(&core, &automations).await;
    pulse(&reader, "B1").await;
    core.stop();
    let core = start(&profile, &reader, &hub);
    resubscribed().await;
    pulse(&reader, "B1").await;
    assert_eq!(runs(&core).len(), 3);
    pulse(&reader, "B2").await;
    assert_eq!(runs(&core).len(), 4);

    // Resumed with the tag on: 0 must be seen first. (The limit is raised:
    // the starts of the last minute still count.)
    let mut raised = automations.clone();
    raised[0]["limit"]["perMinute"] = json!(10);
    apply(&core, &raised).await;
    set(&reader, "B1", 1.0).await;
    assert!(core.resume_automation(A1).unwrap());
    assert!(!core.resume_automation(A1).unwrap());
    settle().await;
    assert_eq!(runs(&core).len(), 4);
    set(&reader, "B1", 0.0).await;
    set(&reader, "B1", 1.0).await;
    assert_eq!(runs(&core).len(), 5);
}

#[tokio::test(start_paused = true)]
async fn a_user_stops_an_applied_automation() {
    let (profile, reader, hub) = (TempProfile::new(), reader(), MockHub::accepting());
    let core = start(&profile, &reader, &hub);
    apply(&core, &json!([rising(A1, "B1", "T1")])).await;
    let stopped = core.stop_automation(A1, "管理者").unwrap();
    assert_eq!(stopped.stopped_by.as_deref(), Some("管理者"));
    pulse(&reader, "B1").await;
    assert!(runs(&core).is_empty());
    assert!(core.stop_automation(A2, "管理者").is_err());
    assert!(core.stop_automation(A1, " ").is_err());
}

#[tokio::test(start_paused = true)]
async fn a_trigger_during_a_run_is_dropped_and_recorded() {
    let (profile, reader, hub) = (TempProfile::new(), reader(), MockHub::holding());
    let core = start(&profile, &reader, &hub);
    apply(&core, &json!([rising(A1, "B1", "T1")])).await;
    pulse(&reader, "B1").await;
    pulse(&reader, "B1").await;
    let both = runs(&core);
    assert_eq!(both[0].outcome, RunOutcome::Running);
    assert_eq!(both[1].outcome, RunOutcome::Skipped);
    assert_eq!(both[1].reason.as_deref(), Some(RUN_OVERLAPPED));
    hub.release();
    settle().await;
    assert_eq!(runs(&core)[0].outcome, RunOutcome::Succeeded);
    hub.release();
    pulse(&reader, "B1").await;
    assert_eq!(runs(&core)[2].outcome, RunOutcome::Succeeded);
    assert_eq!(hub.calls().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_run_the_server_stopped_in_is_uncertain_and_not_repeated() {
    let (profile, reader, hub) = (TempProfile::new(), reader(), MockHub::holding());
    let core = start(&profile, &reader, &hub);
    apply(&core, &json!([rising(A1, "B1", "T1")])).await;
    set(&reader, "B1", 1.0).await;
    assert_eq!(runs(&core)[0].outcome, RunOutcome::Running);
    core.stop();

    let core = start(&profile, &reader, &hub);
    resubscribed().await;
    let runs = runs(&core);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].outcome, RunOutcome::Uncertain);
    assert_eq!(runs[0].reason.as_deref(), Some(RUN_INTERRUPTED));
    assert_eq!(hub.calls().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_refused_or_unknown_write_ends_the_run_so() {
    for (answer, outcome, reason) in [
        (
            HubAnswer::Rejected {
                reason: "write_rejected".into(),
                audit_id: None,
            },
            RunOutcome::Failed,
            "write_rejected",
        ),
        (
            HubAnswer::Uncertain {
                reason: "transport".into(),
                audit_id: None,
            },
            RunOutcome::Uncertain,
            "transport",
        ),
    ] {
        let (profile, reader, hub) = (TempProfile::new(), reader(), MockHub::answering(answer));
        let core = start(&profile, &reader, &hub);
        apply(&core, &json!([rising(A1, "B1", "T1")])).await;
        set(&reader, "B1", 1.0).await;
        let run = &runs(&core)[0];
        assert_eq!((run.outcome, run.writes), (outcome, 1));
        assert_eq!(run.reason.as_deref(), Some(reason));
        assert_eq!(hub.calls().len(), 1);
    }

    // Tagged out: nothing is sent.
    let (profile, reader, hub) = (TempProfile::new(), reader(), MockHub::accepting());
    let core = start(&profile, &reader, &hub);
    apply(&core, &json!([rising(A1, "B1", "T1")])).await;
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
    set(&reader, "B1", 1.0).await;
    let run = &runs(&core)[0];
    assert_eq!((run.outcome, run.writes), (RunOutcome::Failed, 0));
    assert_eq!(run.reason.as_deref(), Some("tagged_out"));
    assert!(hub.calls().is_empty());
}

#[tokio::test(start_paused = true)]
async fn nothing_runs_on_another_hub_than_the_applied_one() {
    let (profile, reader, hub) = (TempProfile::new(), reader(), MockHub::accepting());
    let core = start(&profile, &reader, &hub);
    let automations = json!([rising(A1, "B1", "T1")]);
    apply(&core, &automations).await;
    let other = self::reader();
    other.set_status(Ok(hub_status(Some(HUB_B), true)));
    core.set_hub_reader(Some(other.reader()));
    core.hub_catalog().await.unwrap();
    resubscribed().await;
    pulse(&other, "B1").await;
    assert!(runs(&core).is_empty());
    // Applied for it.
    let hub_b = MockHub {
        hub_id: Some(HUB_B.into()),
        ..MockHub::accepting()
    };
    core.set_hub_writer(Some(hub_b.writer()));
    apply(&core, &automations).await;
    pulse(&other, "B1").await;
    assert_eq!(runs(&core).len(), 1);
    assert_eq!(hub_b.calls().len(), 1);
    assert!(hub.calls().is_empty());
}

struct Lease(AtomicBool);

impl ExecutionLease for Lease {
    fn may_execute(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

#[tokio::test(start_paused = true)]
async fn only_the_server_that_may_execute_runs() {
    let (profile, reader, hub) = (TempProfile::new(), reader(), MockHub::accepting());
    let core = start(&profile, &reader, &hub);
    let lease = Arc::new(Lease(AtomicBool::new(false)));
    core.set_execution_lease(lease.clone());
    apply(&core, &json!([rising(A1, "B1", "T1")])).await;
    pulse(&reader, "B1").await;
    assert!(runs(&core).is_empty());
    lease.0.store(true, Ordering::SeqCst);
    pulse(&reader, "B1").await;
    assert_eq!(runs(&core).len(), 1);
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

/// The engine is held at the next trigger: `asked` once it is, until the
/// sender is used.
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

/// On the real clock and several threads, as the engine is held in one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pulse_published_while_the_engine_is_busy_is_not_lost() {
    let (profile, reader, hub) = (TempProfile::new(), reader(), MockHub::accepting());
    let core = start(&profile, &reader, &hub);
    let automations = json!([rising(A1, "B1", "T1"), rising(A2, "B2", "T2")]);
    core.apply_automations(&project(&automations), "sha256:1", "管理者")
        .await
        .unwrap();
    until("subscribed", || !reader.subscribed().is_empty()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (asked, release) = hold_engine(&core);
    reader.set_value("B2", 1.0);
    until("held", || asked.load(Ordering::SeqCst)).await;
    // The relay publishes both while the engine reads nothing.
    for v in [1.0, 0.0] {
        reader.set_value("B1", v);
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    release.send(()).unwrap();
    until("both ran", || {
        runs(&core)
            .iter()
            .filter(|run| run.outcome == RunOutcome::Succeeded)
            .count()
            == 2
    })
    .await;
    assert_eq!(runs(&core)[1].automation_id, A1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_trigger_chosen_before_an_apply_is_not_taken_for_the_old_definition() {
    // The automation goes on with another target, or is gone.
    for (after, target) in [
        (json!([rising(A1, "B1", "T2")]), Some("T2")),
        (json!([rising(A2, "B2", "T3")]), None),
    ] {
        let (profile, reader, hub) = (TempProfile::new(), reader(), MockHub::accepting());
        let core = start(&profile, &reader, &hub);
        core.apply_automations(
            &project(&json!([rising(A1, "B1", "T1")])),
            "sha256:1",
            "管理者",
        )
        .await
        .unwrap();
        until("subscribed", || !reader.subscribed().is_empty()).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let (asked, release) = hold_engine(&core);
        reader.set_value("B1", 1.0);
        until("held", || asked.load(Ordering::SeqCst)).await;
        core.apply_automations(&project(&after), "sha256:2", "管理者")
            .await
            .unwrap();
        release.send(()).unwrap();
        match target {
            Some(target) => {
                until("ran", || !hub.calls().is_empty()).await;
                assert_eq!(hub.calls()[0].target, target);
                assert_eq!(runs(&core)[0].revision, 2);
            }
            None => {
                tokio::time::sleep(Duration::from_millis(500)).await;
                assert!(runs(&core).is_empty() && hub.calls().is_empty());
            }
        }
    }
}

/// One state triggers both automations; the apply that comes while the
/// first is taken gives the second another trigger.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_queued_trigger_is_not_taken_for_the_automations_next_one() {
    let (profile, reader, hub) = (TempProfile::new(), reader(), MockHub::accepting());
    let core = start(&profile, &reader, &hub);
    let before = json!([rising(A1, "B1", "T1"), rising(A2, "B1", "T2")]);
    core.apply_automations(&project(&before), "sha256:1", "管理者")
        .await
        .unwrap();
    until("subscribed", || !reader.subscribed().is_empty()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (asked, release) = hold_engine(&core);
    reader.set_value("B1", 1.0);
    until("held", || asked.load(Ordering::SeqCst)).await;
    let after = json!([rising(A1, "B1", "T1"), rising(A2, "B2", "T3")]);
    core.apply_automations(&project(&after), "sha256:2", "管理者")
        .await
        .unwrap();
    release.send(()).unwrap();
    until("the first ran", || !hub.calls().is_empty()).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let runs = runs(&core);
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert_eq!(runs[0].automation_id, A1);
    assert_eq!(hub.calls().len(), 1);
}

/// The engine is busy while an automation is stopped, triggered and resumed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_came_while_stopped_does_not_run_after_the_resume() {
    let (profile, reader, hub) = (TempProfile::new(), reader(), MockHub::accepting());
    let core = start(&profile, &reader, &hub);
    let mut timer = rising(A3, "B3", "T3");
    timer["trigger"] = json!({ "kind": "timer", "periodMs": 1000 });
    let automations = json!([rising(A1, "B1", "T1"), rising(A2, "B2", "T2"), timer]);
    core.apply_automations(&project(&automations), "sha256:1", "管理者")
        .await
        .unwrap();
    until("subscribed", || !reader.subscribed().is_empty()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    for id in [A1, A3] {
        core.stop_automation(id, "管理者").unwrap();
    }
    let before = runs(&core).len();
    let (asked, release) = hold_engine(&core);
    reader.set_value("B2", 1.0);
    until("held", || asked.load(Ordering::SeqCst)).await;
    reader.set_value("B1", 1.0);
    // Also past a scheduled time of the timer.
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let resumed_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    for id in [A1, A3] {
        assert!(core.resume_automation(id).unwrap());
    }
    release.send(()).unwrap();
    let of = |id: &str| -> Vec<RunRecord> {
        let runs = runs(&core).into_iter().skip(before);
        runs.filter(|run| run.automation_id == id).collect()
    };
    until("the timer went on", || !of(A3).is_empty()).await;
    assert!(of(A3)[0].triggered_at_ms >= resumed_at);
    assert!(of(A1).is_empty(), "{:?}", of(A1));
    assert!(hub.calls().iter().all(|call| call.target != "T1"));
    // A rise after the resume counts.
    for v in [0.0, 1.0] {
        reader.set_value("B1", v);
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    until("ran", || of(A1).len() == 1).await;
}

#[tokio::test(start_paused = true)]
async fn what_is_not_made_yet_writes_nothing() {
    let (profile, reader, hub) = (TempProfile::new(), reader(), MockHub::accepting());
    let core = start(&profile, &reader, &hub);
    let base: Value = serde_json::from_str(&project(&json!([]))).unwrap();
    let mut handshake = rising(A1, "B1", "T1");
    handshake["handshake"] = json!({ "done": "B3", "requestOffTimeoutMs": 30000 });
    let mut screen = rising(A2, "B2", "T1");
    screen["action"] = json!({
        "kind": "showScreen", "screenId": base["screens"][0]["id"], "terminals": "all",
    });
    apply(&core, &json!([handshake, screen])).await;
    // With a handshake: not run at all until A2-4.
    pulse(&reader, "B1").await;
    assert!(runs(&core).is_empty());
    pulse(&reader, "B2").await;
    let runs = runs(&core);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].outcome, RunOutcome::Failed);
    assert_eq!(runs[0].reason.as_deref(), Some(UNSUPPORTED_ACTION));
    assert!(hub.calls().is_empty());
}

/// On the real clock: the timers follow the wall clock.
#[tokio::test]
async fn a_timer_at_its_limit_fires_once_per_period_and_is_not_stopped() {
    let (profile, reader, hub) = (TempProfile::new(), reader(), MockHub::accepting());
    let core = start(&profile, &reader, &hub);
    core.hub_catalog().await.unwrap();
    let mut timer = rising(A1, "B1", "T1");
    timer["trigger"] = json!({ "kind": "timer", "periodMs": 200 });
    timer["limit"] = json!({ "perMinute": 300 });
    core.apply_automations(&project(&json!([timer])), "sha256:1", "管理者")
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(20), async {
        while runs(&core).len() < 4 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the timer fires");
    let at: Vec<u64> = runs(&core).iter().map(|run| run.triggered_at_ms).collect();
    assert!(at.iter().all(|at| at % 200 == 0), "{at:?}");
    assert!(at.windows(2).all(|pair| pair[0] < pair[1]), "{at:?}");
    assert_eq!(runs(&core)[0].trigger_value, None);
    assert!(core.stopped_automations().unwrap().is_empty());
}
