//! The relay of an automation's writes (S10b A2-2, server-automation design
//! §4.12) with a mock Hub: the same gate, tag-out check and record as a
//! terminal's write, `自動:<name>` as `on_behalf_of`, the tag-out check by
//! the external name alone, and the Hub the run fixed when it started.
mod support;

use std::sync::Arc;
use std::time::Duration;

use scada_server::{
    AutomationWrite, Caller, ErrorCode, PlaceTag, RelayAutomation, RelayOutcome, ServerClient,
    ServerCore, TagUser, WriteValue, AUTOMATION_TERMINAL_NAME,
};
use support::{MockHub, Seen, TempProfile};

fn write(seen: &Seen, target: &str, correlation_id: &str) -> AutomationWrite {
    AutomationWrite {
        automation_id: "a1".into(),
        automation_name: "充填".into(),
        project_id: "project-1".into(),
        project_digest: "sha256:0".into(),
        target: target.into(),
        value: WriteValue::Num(3.0),
        correlation_id: correlation_id.into(),
        hub_id: seen.hub_id.into(),
        hub_generation: seen.generation,
    }
}

fn place(equipment: &str, targets: &[&str]) -> PlaceTag {
    PlaceTag {
        project_id: "project-1".into(),
        project_digest: "sha256:0".into(),
        equipment_id: equipment.into(),
        equipment_code: format!("{equipment}-code"),
        targets: targets.iter().map(|t| (*t).to_owned()).collect(),
        reason: "点検中".into(),
    }
}

fn automation() -> RelayAutomation {
    RelayAutomation {
        id: "a1".into(),
        name: "充填".into(),
    }
}

#[tokio::test]
async fn an_automations_write_is_sent_as_the_automation_and_recorded() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (_reader, seen) = support::seen(&core, support::HUB_A).await;
    let hub = MockHub::accepting();
    core.set_hub_writer(Some(hub.writer()));

    let result = core
        .relay_automation_write(write(&seen, "T1", "run-1:1"))
        .await
        .expect("sent");
    assert_eq!(result.outcome, RelayOutcome::Accepted);
    assert_eq!(result.audit_id, Some(7));
    let calls = hub.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].target, "T1");
    assert_eq!(calls[0].value, WriteValue::Num(3.0));
    assert_eq!(calls[0].correlation_id, "run-1:1");
    // No terminal and no user a terminal claims.
    assert_eq!(calls[0].on_behalf_of, "自動:充填");

    let records = core.write_records(10).unwrap();
    assert_eq!(records.len(), 1);
    let row = &records[0];
    assert_eq!(row.outcome, RelayOutcome::Accepted);
    assert_eq!(row.automation, Some(automation()));
    assert_eq!(row.terminal.id, None);
    assert_eq!(row.terminal.name, AUTOMATION_TERMINAL_NAME);
    assert_eq!(row.equipment_id, "");
    assert_eq!(row.user, "自動:充填");
    assert_eq!(row.on_behalf_of.as_deref(), Some("自動:充填"));
    assert_eq!(row.correlation_id, "run-1:1");
}

#[tokio::test]
async fn a_tagged_out_target_is_refused_by_its_external_name_alone() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (_reader, seen) = support::seen(&core, support::HUB_A).await;
    let hub = MockHub::accepting();
    core.set_hub_writer(Some(hub.writer()));
    core.place_tag(
        &Caller::Embedded,
        &place("e1", &["T1"]),
        &TagUser::unauthenticated(),
    )
    .await
    .unwrap();

    let error = core
        .relay_automation_write(write(&seen, "T1", "run-1:1"))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::TaggedOut);
    // Another external name is clear: the automation has no equipment.
    let result = core
        .relay_automation_write(write(&seen, "T2", "run-1:2"))
        .await
        .expect("sent");
    assert_eq!(result.outcome, RelayOutcome::Accepted);
    let calls = hub.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].target, "T2");

    let records = core.write_records(10).unwrap();
    let refused = records.iter().find(|r| r.target == "T1").unwrap();
    assert_eq!(refused.outcome, RelayOutcome::Refused);
    assert_eq!(refused.reason.as_deref(), Some("tagged_out"));
    assert_eq!(refused.automation, Some(automation()));
}

#[tokio::test]
async fn a_hub_other_than_the_one_the_run_fixed_is_refused_unsent() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (_reader, seen) = support::seen(&core, support::HUB_A).await;
    let hub = MockHub::accepting();
    core.set_hub_writer(Some(hub.writer()));

    // The Hub was met again since the run started (another generation).
    let mut older = write(&seen, "T1", "run-1:1");
    older.hub_generation = seen.generation + 1;
    let error = core.relay_automation_write(older).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::HubMismatch);
    // Another Hub.
    let mut other = write(&seen, "T1", "run-1:2");
    other.hub_id = support::HUB_B.into();
    let error = core.relay_automation_write(other).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::HubMismatch);
    // The writer writes to another Hub than the one the server reads.
    core.set_hub_writer(Some(
        MockHub {
            hub_id: Some(support::HUB_B.into()),
            ..MockHub::accepting()
        }
        .writer(),
    ));
    let error = core
        .relay_automation_write(write(&seen, "T1", "run-1:3"))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::HubMismatch);
    assert!(hub.calls().is_empty());
    let records = core.write_records(10).unwrap();
    assert_eq!(records.len(), 3);
    assert!(records.iter().all(|r| r.outcome == RelayOutcome::Refused
        && r.reason.as_deref() == Some("hub_mismatch")
        && r.automation == Some(automation())));
}

#[tokio::test]
async fn one_correlation_id_is_never_sent_twice_and_never_meets_a_terminals() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (_reader, seen) = support::seen(&core, support::HUB_A).await;
    let hub = MockHub::accepting();
    core.set_hub_writer(Some(hub.writer()));

    core.relay_automation_write(write(&seen, "T1", "run-1:1"))
        .await
        .expect("sent");
    let error = core
        .relay_automation_write(write(&seen, "T1", "run-1:1"))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::AlreadyRelayed);
    // The terminal embedding the server has no terminal id either; its
    // record ids are its own.
    let result = core
        .client()
        .write(&seen.request("e1", "T1", "run-1:1"))
        .await
        .expect("the terminal's write");
    assert_eq!(result.outcome, RelayOutcome::Accepted);
    assert_eq!(hub.calls().len(), 2);
}

#[tokio::test]
async fn an_automations_write_waits_its_turn_at_the_gate() {
    // A terminal's write holds the gate until the Hub answers; the
    // automation's write waits behind it, then a tag placed meanwhile goes
    // first and refuses it.
    let profile = TempProfile::new();
    let core = Arc::new(ServerCore::start(profile.config()).unwrap());
    let (_reader, seen) = support::seen(&core, support::HUB_A).await;
    let hub = MockHub::holding();
    core.set_hub_writer(Some(hub.writer()));

    let client = core.client();
    let manual = tokio::spawn(async move { client.write(&seen.request("e9", "T9", "m-1")).await });
    tokio::time::timeout(Duration::from_secs(5), hub.entered.notified())
        .await
        .expect("the hub was asked");
    let auto = {
        let core = Arc::clone(&core);
        tokio::spawn(async move {
            core.relay_automation_write(write(&seen, "T1", "run-1:1"))
                .await
        })
    };
    until_waiting(&core, 0, 1).await;
    let tag = {
        let core = Arc::clone(&core);
        tokio::spawn(async move {
            core.place_tag(
                &Caller::Embedded,
                &place("e1", &["T1"]),
                &TagUser::unauthenticated(),
            )
            .await
        })
    };
    until_waiting(&core, 1, 1).await;

    hub.release();
    assert_eq!(
        manual.await.unwrap().expect("manual").outcome,
        RelayOutcome::Accepted
    );
    tag.await.unwrap().expect("tag");
    let error = auto.await.unwrap().unwrap_err();
    assert_eq!(error.code, ErrorCode::TaggedOut);
    assert_eq!(hub.calls().len(), 1);
}

#[tokio::test]
async fn a_malformed_automations_write_is_refused_before_any_record() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (_reader, seen) = support::seen(&core, support::HUB_A).await;
    let hub = MockHub::accepting();
    core.set_hub_writer(Some(hub.writer()));

    let mut cases = Vec::new();
    let mut blank = write(&seen, " ", "run-1:1");
    cases.push(blank.clone());
    blank = write(&seen, "T1", "run-1:2");
    blank.automation_name = String::new();
    cases.push(blank);
    cases.push(write(&seen, "T1", "run 1/1"));
    cases.push(write(&seen, "T1", &"x".repeat(65)));
    let mut nan = write(&seen, "T1", "run-1:3");
    nan.value = WriteValue::Num(f64::NAN);
    cases.push(nan);
    for case in cases {
        let error = core.relay_automation_write(case).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidRequest);
    }
    assert!(hub.calls().is_empty());
    assert!(core.write_records(10).unwrap().is_empty());
}

async fn until_waiting(core: &ServerCore, tags: usize, writes: usize) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while core.write_gate_waiting() != (tags, writes) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("expected {tags} tags and {writes} writes waiting"));
}
