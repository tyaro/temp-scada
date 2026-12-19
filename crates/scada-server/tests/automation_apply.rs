//! The apply of the automations (S10b A2-1, server-automation design §4.2)
//! through the public core with the tests' mock Hub: the revision kept in
//! `automation.db` across a restart, and an apply refused while the Hub is
//! out of reach. The reservations and the ledger's states are tested in
//! `src/automation/`.
mod support;

use scada_server::{AutomationApplyError, ErrorCode, HubReadError, ServerCore, AUTOMATION_DB};
use serde_json::{json, Value};
use support::reader::{catalog_json, hub_status, MockReader};
use support::TempProfile;

fn project(automations: Value) -> String {
    let mut base: Value = serde_json::from_str(include_str!(
        "../../../examples/read-presentation.project.json"
    ))
    .unwrap();
    base["automations"] = automations;
    base.to_string()
}

/// `T1` is a bit, `T2` and `T3` are `f32` (the mock's catalog).
fn hub() -> MockReader {
    let hub = MockReader::connected();
    let mut catalog = catalog_json(&["T1", "T2", "T3"]);
    catalog["tags"][0]["data_type"] = json!("bit");
    hub.script().catalog = serde_json::from_value(catalog).unwrap();
    hub
}

fn automations() -> Value {
    json!([{
        "id": "0199f900-0000-7000-8000-000000000001", "name": "立ち上がりで書く", "enabled": true,
        "trigger": { "kind": "risingEdge", "tag": "T1" },
        "action": { "kind": "write", "target": "T2", "value": { "tag": "T3" } },
    }])
}

#[tokio::test]
async fn an_apply_is_kept_across_a_restart_and_refused_without_the_hub() {
    let profile = TempProfile::new();
    let hub = hub();
    let core = ServerCore::start(profile.config()).unwrap();
    core.set_hub_reader(Some(hub.reader()));
    let applied = core
        .apply_automations(&project(automations()), "sha256:1", "管理者")
        .await
        .unwrap();
    assert_eq!(applied.revision, 1);
    assert_eq!(applied.hub_id, support::HUB_A);
    assert!(profile.path().join(AUTOMATION_DB).exists());
    core.stop();

    let core = ServerCore::start(profile.config()).unwrap();
    core.set_hub_reader(Some(hub.reader()));
    let stored = core.applied_automations().unwrap().unwrap();
    assert_eq!(stored.revision, 1);
    assert_eq!(stored.automations, automations());
    assert_eq!(*core.automation_revision().borrow(), 1);

    hub.set_status(Err(HubReadError::Unreachable("off".into())));
    let error = core
        .apply_automations(&project(json!([])), "sha256:2", "管理者")
        .await
        .unwrap_err();
    assert!(matches!(error, AutomationApplyError::Hub { .. }));
    assert_eq!(error.code(), ErrorCode::HubUnreachable);
    assert_eq!(core.applied_automations().unwrap().unwrap().revision, 1);
    core.stop();
}

/// The Hub's answer to A comes after B was applied: B stays.
#[tokio::test]
async fn a_late_answer_of_the_hub_does_not_put_an_older_definition_back() {
    let profile = TempProfile::new();
    let hub = hub();
    let core = ServerCore::start(profile.config()).unwrap();
    core.set_hub_reader(Some(hub.reader()));

    let release = hub.hold_next_catalog();
    let older = core.prepare_automations(project(automations()), "sha256:a".into());
    let older = tokio::spawn(older);
    while hub.script().held_catalog.is_some() {
        tokio::task::yield_now().await;
    }
    let newer = core
        .apply_automations(&project(json!([])), "sha256:b", "管理者")
        .await
        .unwrap();
    assert_eq!(newer.revision, 1);
    release.send(()).unwrap();

    let older = older.await.unwrap().unwrap();
    assert_eq!(
        core.store_automations(older, "管理者").unwrap_err(),
        AutomationApplyError::Superseded { revision: 1 }
    );
    let stored = core.applied_automations().unwrap().unwrap();
    assert_eq!((stored.revision, stored.automations), (1, json!([])));
    assert_eq!(stored.project_digest, "sha256:b");
    core.stop();
}

/// The Hub is switched after the definition was checked: it is not stored,
/// whether the other Hub is known already or not.
#[tokio::test]
async fn a_hub_switched_before_the_store_refuses_the_definition() {
    let profile = TempProfile::new();
    let hub = hub();
    let core = ServerCore::start(profile.config()).unwrap();
    assert_eq!(core.automation_status().unwrap().hub_id, None);
    core.set_hub_reader(Some(hub.reader()));
    let prepare = || core.prepare_automations(project(automations()), "sha256:1".into());
    let (first, second) = (prepare().await.unwrap(), prepare().await.unwrap());
    let shown = core.automation_status().unwrap().hub_id;
    assert_eq!(shown.as_deref(), Some(support::HUB_A));
    first.confirm_hub(support::HUB_A).unwrap();
    assert_eq!(
        first.confirm_hub("another").unwrap_err(),
        AutomationApplyError::HubChanged { hub_id: shown }
    );

    let other = MockReader::answering(Ok(hub_status(Some(support::HUB_B), true)));
    other.script().catalog = hub.script().catalog.clone();
    core.set_hub_reader(Some(other.reader()));
    assert_eq!(
        core.store_automations(first, "管理者").unwrap_err(),
        AutomationApplyError::HubChanged { hub_id: None }
    );
    core.hub_catalog().await.unwrap();
    assert_eq!(
        core.store_automations(second, "管理者").unwrap_err(),
        AutomationApplyError::HubChanged {
            hub_id: Some(support::HUB_B.into())
        }
    );
    assert_eq!(core.applied_automations().unwrap(), None);
    core.stop();
}
