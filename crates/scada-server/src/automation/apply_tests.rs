//! The apply of the automations (S10b A2-1) through the core, with a mock
//! Hub: the revision, the refusals (A1's check, the types, the Hub out of
//! reach, the reservations) and that a refusal stores nothing.

use super::*;
use crate::automation::ledger::{HandshakeTags, NewRun};
use crate::hub_read::{HubReadError, HubReadFuture, HubReader};
use crate::{ServerConfig, ServerCore};
use banto_tagclient::{CatalogSnapshot, HubStatus, ValuesSnapshot};
use serde_json::json;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const HUB: &str = "0b1f9c1e-5d5a-4d57-8f0e-3b1a2c4d5e6f";

/// A Hub answering its status and a catalog of `(name, type)`.
struct Hub {
    reachable: Mutex<bool>,
    tags: Vec<(&'static str, &'static str)>,
}

impl HubReader for Hub {
    fn status(&self) -> HubReadFuture<HubStatus> {
        let answer = if *self.reachable.lock().unwrap() {
            Ok(serde_json::from_value(json!({
                "version": "1.0.0",
                "capabilities": [banto_tagclient::WRITE_CONTRACT_V1],
                "hub_id": HUB,
            }))
            .unwrap())
        } else {
            Err(HubReadError::Unreachable("off".into()))
        };
        Box::pin(async move { answer })
    }

    fn catalog(&self) -> HubReadFuture<CatalogSnapshot> {
        let tags: Vec<Value> = self
            .tags
            .iter()
            .enumerate()
            .map(|(i, (name, data_type))| {
                json!({
                    "external_name": name, "tag_key": format!("c.g.{name}"),
                    "ids": [1, 1, i as i64 + 1], "connection": "c", "group": "g",
                    "name": name, "address": "D100", "data_type": data_type,
                    "unit": null, "decimals": 0, "period_ms": 1000, "enabled": true,
                    "writable": true, "tag_kind": "device", "expression": null,
                    "retain": false, "simulation": false, "configured_simulation": false,
                    "effective_simulation": false, "value_source": "real",
                })
            })
            .collect();
        let answer = if *self.reachable.lock().unwrap() {
            Ok(serde_json::from_value(json!({
                "revision": 3, "run_id": 1, "collection_mode": "configured", "tags": tags,
            }))
            .unwrap())
        } else {
            Err(HubReadError::Unreachable("off".into()))
        };
        Box::pin(async move { answer })
    }

    fn values(&self, _tags: Vec<String>) -> HubReadFuture<ValuesSnapshot> {
        Box::pin(async { Err(HubReadError::NoConnection) })
    }
}

const TAGS: [(&str, &str); 7] = [
    ("REQ", "bit"),
    ("DONE", "bit"),
    ("NG", "bit"),
    ("ERR", "u16"),
    ("OUT", "i16"),
    ("REQ2", "bit"),
    ("DONE2", "bit"),
];

struct Fixture {
    dir: PathBuf,
    core: Option<ServerCore>,
    hub: Arc<Hub>,
}

impl Fixture {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "scada-automation-apply-{}",
            crate::ids::InstanceId::generate()
        ));
        let hub = Arc::new(Hub {
            reachable: Mutex::new(true),
            tags: TAGS.to_vec(),
        });
        let mut fixture = Self {
            dir,
            core: None,
            hub,
        };
        fixture.start();
        fixture
    }

    fn start(&mut self) {
        let core = ServerCore::start(ServerConfig::new(&self.dir)).unwrap();
        core.set_hub_reader(Some(Arc::clone(&self.hub) as Arc<dyn HubReader>));
        self.core = Some(core);
    }

    fn restart(&mut self) {
        self.core.take().unwrap().stop();
        self.start();
    }

    fn core(&self) -> &ServerCore {
        self.core.as_ref().unwrap()
    }

    async fn apply(&self, automations: Value) -> Result<AutomationsApplied, AutomationApplyError> {
        self.core()
            .apply_automations(&project(automations), "sha256:abc", "管理者")
            .await
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(core) = self.core.take() {
            core.stop();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn project(automations: Value) -> String {
    let mut base: Value = serde_json::from_str(include_str!(
        "../../../../examples/read-presentation.project.json"
    ))
    .unwrap();
    base["automations"] = automations;
    base.to_string()
}

fn handshake(id: &str, request: &str, done: &str, target: &str) -> Value {
    json!({
        "id": id, "name": format!("処理{id}"), "enabled": true,
        "trigger": { "kind": "risingEdge", "tag": request },
        "handshake": { "done": done, "requestOffTimeoutMs": 30000 },
        "action": { "kind": "write", "target": target, "value": { "constant": 1 } },
    })
}

const A1: &str = "0199f900-0000-7000-8000-000000000001";
const A2: &str = "0199f900-0000-7000-8000-000000000002";

#[tokio::test]
async fn an_apply_stores_the_next_revision_with_the_user_and_the_hub() {
    let mut fixture = Fixture::new();
    let mut revision = fixture.core().automation_revision();
    assert_eq!(*revision.borrow_and_update(), 0);
    let automations = json!([handshake(A1, "REQ", "DONE", "OUT")]);
    let applied = fixture.apply(automations.clone()).await.unwrap();
    assert_eq!(applied.revision, 1);
    assert_eq!(applied.hub_id, HUB);
    assert!(applied.warnings.is_empty());
    assert!(applied.open_executions.is_empty());
    assert!(revision.has_changed().unwrap());
    assert_eq!(*revision.borrow_and_update(), 1);

    let stored = fixture.core().applied_automations().unwrap().unwrap();
    assert_eq!(stored.revision, 1);
    assert_eq!(stored.applied_by, "管理者");
    assert_eq!(stored.hub_id, HUB);
    assert_eq!(stored.project_digest, "sha256:abc");
    assert_eq!(stored.automations, automations);

    // Up across a restart, and an empty list is an apply too.
    fixture.restart();
    assert_eq!(*fixture.core().automation_revision().borrow(), 1);
    assert_eq!(fixture.apply(json!([])).await.unwrap().revision, 2);
    assert_eq!(
        fixture
            .core()
            .applied_automations()
            .unwrap()
            .unwrap()
            .automations,
        json!([])
    );
}

#[tokio::test]
async fn an_apply_answers_a1s_warnings() {
    let fixture = Fixture::new();
    let reader = json!({
        "id": A2, "name": "合図", "enabled": true,
        "trigger": { "kind": "valueChanged", "tag": "OUT" },
        "action": { "kind": "write", "target": "ERR", "value": { "constant": 2 } },
    });
    let applied = fixture
        .apply(json!([handshake(A1, "REQ", "DONE", "OUT"), reader]))
        .await
        .unwrap();
    assert_eq!(
        applied.warnings,
        vec![AutomationApplyWarning {
            automation_id: A1.into(),
            tag: "OUT".into(),
            triggered_automation_id: A2.into(),
        }]
    );
}

#[tokio::test]
async fn a_refused_apply_stores_nothing() {
    let fixture = Fixture::new();
    let core = fixture.core();
    let revision = |c: &ServerCore| *c.automation_revision().borrow();

    // A1's check.
    let twice = json!([
        handshake(A1, "REQ", "DONE", "OUT"),
        handshake(A1, "REQ2", "DONE2", "OUT")
    ]);
    match fixture.apply(twice).await.unwrap_err() {
        AutomationApplyError::Invalid { message } => {
            assert_eq!(message, "処理の id が重複しています")
        }
        other => panic!("{other}"),
    }
    // The schema refuses a kind that is not built.
    let mut recipe = handshake(A1, "REQ", "DONE", "OUT");
    recipe["action"] = json!({ "kind": "recipeWrite" });
    assert!(matches!(
        fixture.apply(json!([recipe])).await.unwrap_err(),
        AutomationApplyError::Invalid { .. }
    ));
    // A batch record is a valid definition this server cannot carry out
    // without a key: refused beside other automations, and when it is off.
    for enabled in [true, false] {
        let mut batch = handshake(A1, "REQ", "DONE", "OUT");
        batch["enabled"] = json!(enabled);
        batch["action"] = json!({
            "kind": "batchRecord", "command": "batch_log", "batchId": "ERR",
            "values": [{ "column": "speed", "tag": "OUT" }]
        });
        let plain = handshake(A2, "REQ2", "DONE2", "OUT");
        match fixture.apply(json!([plain, batch])).await.unwrap_err() {
            AutomationApplyError::Invalid { message } => assert!(
                message.ends_with("先に DB 操作専用キーを登録してください"),
                "{message}"
            ),
            other => panic!("{other}"),
        }
    }
    // The user and the digest.
    let blank = core
        .apply_automations(&project(json!([])), "sha256:abc", " ")
        .await
        .unwrap_err();
    assert!(matches!(blank, AutomationApplyError::Invalid { .. }));
    assert_eq!(blank.code(), ErrorCode::InvalidRequest);
    let long = "x".repeat(MAX_APPLY_FIELD_CHARS + 1);
    assert!(matches!(
        core.apply_automations(&project(json!([])), &long, "管理者")
            .await
            .unwrap_err(),
        AutomationApplyError::Invalid { .. }
    ));

    // The types: not in the catalog, and not a bit.
    match fixture
        .apply(json!([handshake(A1, "REQ", "MISSING", "OUT")]))
        .await
        .unwrap_err()
    {
        AutomationApplyError::Types { message, hub_id } => {
            assert_eq!(message, "カタログにタグがありません: MISSING");
            assert_eq!(hub_id, HUB);
        }
        other => panic!("{other}"),
    }
    assert!(matches!(
        fixture
            .apply(json!([handshake(A1, "OUT", "DONE", "ERR")]))
            .await
            .unwrap_err(),
        AutomationApplyError::Types { .. }
    ));

    // The Hub out of reach.
    *fixture.hub.reachable.lock().unwrap() = false;
    let error = fixture
        .apply(json!([handshake(A1, "REQ", "DONE", "OUT")]))
        .await
        .unwrap_err();
    assert_eq!(error.code(), ErrorCode::HubUnreachable);
    assert!(matches!(error, AutomationApplyError::Hub { .. }));

    assert_eq!(revision(core), 0);
    assert!(core.applied_automations().unwrap().is_none());
}

fn open_execution(core: &ServerCore, request: &str, done: &str, ng: Option<&str>) {
    let shared = core.shared();
    let mut ledger = shared.automation.lock();
    let run_id = format!("run-{request}");
    ledger
        .begin_execution(
            &NewRun {
                id: &run_id,
                automation_id: A1,
                automation_name: "処理1",
                revision: 1,
                trigger_value: Some(1.0),
                triggered_at_ms: 1000,
                correlation_id: &run_id,
            },
            HUB,
            &HandshakeTags {
                request: request.into(),
                done: done.into(),
                ng: ng.map(str::to_owned),
                error_code: None,
                done_id: None,
            },
        )
        .unwrap();
}

#[tokio::test]
async fn the_tags_of_an_open_execution_are_reserved() {
    let fixture = Fixture::new();
    let core = fixture.core();
    fixture
        .apply(json!([handshake(A1, "REQ", "DONE", "OUT")]))
        .await
        .unwrap();
    open_execution(core, "REQ", "DONE", Some("NG"));

    // The same handshake again (here with ng) is not the row's own: the
    // row has `NG`, the definition none.
    match fixture
        .apply(json!([handshake(A1, "REQ", "DONE", "OUT")]))
        .await
        .unwrap_err()
    {
        AutomationApplyError::Reserved { tags } => {
            let uses: Vec<(&str, TagRole)> =
                tags.iter().map(|t| (t.tag.as_str(), t.role)).collect();
            assert_eq!(
                uses,
                vec![("REQ", TagRole::Request), ("DONE", TagRole::Done)]
            );
            assert_eq!(tags[0].execution.tags.request, "REQ");
            assert_eq!(tags[0].automation_id, A1);
        }
        other => panic!("{other}"),
    }
    // Another automation takes a reserved tag as its done, or writes one.
    let mut other = handshake(A2, "REQ2", "NG", "OUT");
    other["name"] = json!("別");
    match fixture.apply(json!([other])).await.unwrap_err() {
        AutomationApplyError::Reserved { tags } => {
            assert_eq!(tags.len(), 1);
            assert_eq!((tags[0].tag.as_str(), tags[0].role), ("NG", TagRole::Done));
            assert_eq!(tags[0].automation_id, A2);
        }
        other => panic!("{other}"),
    }
    let writer = json!({
        "id": A2, "name": "書く", "enabled": true,
        "trigger": { "kind": "timer", "periodMs": 1000 },
        "action": { "kind": "write", "target": "DONE", "value": { "constant": true } },
    });
    match fixture.apply(json!([writer])).await.unwrap_err() {
        AutomationApplyError::Reserved { tags } => {
            assert_eq!(
                (tags[0].tag.as_str(), tags[0].role),
                ("DONE", TagRole::WriteTarget)
            );
        }
        other => panic!("{other}"),
    }
    // The same request kept with the handshake taken away is not the row's
    // own handshake: the trigger is still the reserved request.
    let mut bare = handshake(A1, "REQ", "DONE", "OUT");
    bare.as_object_mut().unwrap().remove("handshake");
    match fixture.apply(json!([bare])).await.unwrap_err() {
        AutomationApplyError::Reserved { tags } => {
            assert_eq!(tags.len(), 1);
            assert_eq!(
                (tags[0].tag.as_str(), tags[0].role),
                ("REQ", TagRole::Request)
            );
        }
        other => panic!("{other}"),
    }
    assert_eq!(*core.automation_revision().borrow(), 1);

    // The row's own handshake, and an apply that does not touch its tags,
    // are applied; the row is answered.
    let mut own = handshake(A1, "REQ", "DONE", "OUT");
    own["handshake"]["ng"] = json!("NG");
    let applied = fixture.apply(json!([own])).await.unwrap();
    assert_eq!(applied.revision, 2);
    assert_eq!(applied.open_executions.len(), 1);
    assert_eq!(applied.open_executions[0].tags.request, "REQ");
    let applied = fixture
        .apply(json!([handshake(A2, "REQ2", "DONE2", "OUT")]))
        .await
        .unwrap();
    assert_eq!(applied.revision, 3);
    assert_eq!(applied.open_executions.len(), 1);
    assert_eq!(core.open_automation_executions().unwrap().len(), 1);

    // A trigger without a handshake only reads its tag: it may watch the
    // row's done, which A1 does not keep to one automation.
    let watcher = json!({
        "id": A2, "name": "見る", "enabled": true,
        "trigger": { "kind": "risingEdge", "tag": "DONE" },
        "action": { "kind": "write", "target": "OUT", "value": { "constant": 1 } },
    });
    assert_eq!(fixture.apply(json!([watcher])).await.unwrap().revision, 4);
}

#[tokio::test]
async fn a_stopped_core_refuses_without_asking_the_hub() {
    let mut fixture = Fixture::new();
    let core = fixture.core.take().unwrap();
    let shared = core.shared();
    core.stop();
    let error = super::apply(&shared, &project(json!([])), "sha256:abc", "管理者")
        .await
        .unwrap_err();
    assert!(matches!(error, AutomationApplyError::Ledger { .. }));
    assert_eq!(error.code(), ErrorCode::RecordFailed);
}

#[test]
fn concurrent_applies_leave_the_notified_revision_equal_to_the_ledger() {
    const THREADS: usize = 8;
    const APPLIES: usize = 6;
    let fixture = Fixture::new();
    let revision = fixture.core().automation_revision();
    let mut seen: Vec<u64> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..THREADS)
            .map(|_| {
                scope.spawn(|| {
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .unwrap();
                    (0..APPLIES)
                        .map(|_| loop {
                            let automations = json!([handshake(A1, "REQ", "DONE", "OUT")]);
                            match runtime.block_on(fixture.apply(automations)) {
                                Ok(applied) => break applied.revision,
                                // Another thread's was stored meanwhile.
                                Err(AutomationApplyError::Superseded { .. }) => {}
                                Err(other) => panic!("{other}"),
                            }
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().unwrap())
            .collect()
    });
    // Every apply took its own revision, and the notified one is the
    // ledger's newest, not an older value written late.
    seen.sort_unstable();
    let total = (THREADS * APPLIES) as u64;
    assert_eq!(seen, (1..=total).collect::<Vec<_>>());
    let stored = fixture.core().applied_automations().unwrap().unwrap();
    assert_eq!(stored.revision, total);
    assert_eq!(*revision.borrow(), stored.revision);
}
