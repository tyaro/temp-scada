//! Opt-in real browser test. No production profile or machine trust changes.
#[path = "../../scada-server/tests/support/mod.rs"]
mod support;
use scada_server::{ServerCore, LAN_CERTIFICATE_FILE};
use std::{
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    time::Duration,
};
use support::{serve_lan, TempProfile};

use scada_server::{
    ack_access::{desktop::Identity, Account, Check, Issuer, Principal},
    ErrorCode, ServerError,
};
use std::sync::Arc;
struct Login(std::path::PathBuf);
struct Reader {
    expiry_marker: std::path::PathBuf,
    temporary: bool,
    editor: bool,
}
impl Issuer for Login {
    fn runtime_ack_enabled(&self) -> bool {
        true
    }
    fn login<'a>(&'a self, name: &'a str, password: &'a str) -> Check<'a, Arc<dyn Account>> {
        Box::pin(async move {
            if matches!(name, "reader" | "temporary" | "editor") && password == "fixture" {
                Ok(Arc::new(Reader {
                    expiry_marker: self.0.clone(),
                    temporary: name == "temporary",
                    editor: name == "editor",
                }) as Arc<dyn Account>)
            } else {
                Err(ServerError::new(ErrorCode::AlarmLoginFailed, "denied"))
            }
        })
    }
}
impl Account for Reader {
    fn desktop(&self) -> Check<'_, Identity> {
        Box::pin(async {
            if self.temporary && self.expiry_marker.exists() {
                return Err(ServerError::new(ErrorCode::AlarmSessionExpired, "expired"));
            }
            Ok(Identity {
                issuer: "test".into(),
                sub: "test-id".into(),
                username: if self.editor { "editor" } else { "reader" }.into(),
                role: if self.editor { "editor" } else { "viewer" }.into(),
                display_name: String::new(),
                operate: false,
                alarm_ack: false,
            })
        })
    }
    fn check(&self) -> Check<'_, Principal> {
        Box::pin(async { Ok(Principal::Guest) })
    }
}

fn install_view(core: &ServerCore, changed: std::path::PathBuf) {
    use serde_json::{json, Value};
    let project = include_bytes!("../../../examples/instrument-faceplate.project.json");
    let mut sample: Value = serde_json::from_slice(project).unwrap();
    let banner = json!({"id":"0199f900-0000-7000-8000-0000000009a1","order":14,
        "x":20,"y":490,"width":900,"height":40,"rotation":0,
        "shape":{"type":"alarmBanner","style":{"fontSize":18,"fontWeight":"bold"}}});
    sample["screens"][0]["objects"]
        .as_array_mut()
        .unwrap()
        .extend([
            banner,
            json!({"id":"0199f900-0000-7000-8000-0000000009a2","order":15,
                "x":20,"y":540,"width":900,"height":170,"rotation":0,
                "shape":{"type":"eventList","source":"operationHistory",
                    "columns":["time","user","equipment","operation","value","outcome"],
                    "style":{"fontSize":14}}}),
        ]);
    for key in ["schemaVersion", "minRuntimeVersion"] {
        sample["manifest"][key] = json!("0.38.0");
    }
    scada_model::Project::from_json(&sample.to_string())
        .expect("the sample with a banner and a history");
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("../../../examples/read-display-cases.json")).unwrap();
    let mut update = cases.iter().find(|c| c["name"] == "good").unwrap()["update"].clone();
    for part in ["text", "slots"] {
        for field in ["projectId", "projectRevision"] {
            update[part][field] = sample["manifest"][field].clone();
        }
    }
    update["text"]["readings"] = json!({});
    update["text"]["provenance"] = json!({});
    let template = &update["slots"]["slots"][0];
    let mut rows = vec![];
    for e in sample["equipment"].as_array().unwrap() {
        for b in e["bindings"].as_array().unwrap() {
            let mut row = template.clone();
            row["key"] = json!({"equipmentId":e["id"],"slotName":b["slotName"]});
            row["expectedType"] = json!("number");
            row["externalName"] = b["externalName"].clone();
            let value = match b["slotName"].as_str().unwrap() {
                "pv" => 72.4,
                "sv" => 80.0,
                "mode" => 2.0,
                _ => 0.0,
            };
            row["reading"] = json!({"state":"resolved","quality":"good","value":{"type":"number","value":value}});
            rows.push(row);
        }
    }
    update["slots"]["slots"] = json!(rows);
    let status = core.status().unwrap();
    update["hub"] = json!({"instanceId":status.instance_id,"generation":status.hub.generation,"hubId":status.hub.hub_id});

    let assets = std::path::Path::new("../../apps/banto-scada/dist/browser");
    assert!(core.install_browser_view(
        serde_json::to_vec(&sample).unwrap(),
        std::fs::read(assets.join("operator.js")).expect("pnpm --filter banto-scada build:browser"),
        std::fs::read(assets.join("operator.css")).unwrap(),
        move || {
            let mut frame = update.clone();
            if changed.exists() {
                for row in frame["slots"]["slots"].as_array_mut().unwrap() {
                    if row["externalName"] == "Sample.Loop1.PV" {
                        row["reading"]["value"]["value"] = json!(73.1);
                    }
                }
            }
            Some(frame)
        }
    ));
}

#[tokio::test]
#[ignore = "needs Node and Playwright Chromium"]
async fn chromium_terminal_registration() {
    check_browser(false).await;
}

#[tokio::test]
#[ignore = "needs Node and Playwright Chromium"]
async fn chromium_registered_terminal_without_personal_login() {
    check_browser(true).await;
}

async fn check_browser(anonymous: bool) {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    if anonymous {
        core.set_browser_mode(
            core.service_id(),
            scada_server::BrowserMode::FullOperationWithoutLogin,
        )
        .unwrap();
    }
    core.enable_scada_ack(
        Arc::new(Login(profile.path().join("expire-reader"))),
        Default::default(),
    )
    .unwrap();
    use support::{
        alarm::{snapshot, FakeAlarmServer, READ_KEY},
        reader::MockReader,
        HUB_A,
    };
    let fake = FakeAlarmServer::default();
    let mut step = snapshot(HUB_A, 7, "s1", 40, 12);
    if let support::alarm::Step::Send(ref mut data) = step {
        data["conditions"][0]["id"] = serde_json::json!("a2");
        data["conditions"][0]["occurrence"] = serde_json::json!("o2");
        data["conditions"][0]["name"] = serde_json::json!("I8 Trip");
        // The banner shows alarms of the running Project only.
        let project = "0199f900-0000-7000-8000-000000000001";
        data["applied"]["project_id"] = serde_json::json!(project);
        fake.set_project(project);
    }
    fake.connection(vec![step]);
    fake.answer("/api/v1/alarms/ack",200,serde_json::json!({"results":[{"id":"a2","occurrence":"o2","recurrence":0,"result":"accepted"}]}));
    let hub = MockReader::connected();
    hub.script().catalog = support::reader::catalog_of(&[
        "Sample.Loop1.SV",
        "Sample.Loop1.MODE",
        "Sample.Loop1.PV",
        "Sample.Loop1.MV",
    ]);
    hub.script()
        .read_values
        .insert("Sample.Loop1.MODE".into(), 2.0);
    core.set_hub_reader(Some(hub.reader()));
    tokio::time::timeout(Duration::from_secs(10), async {
        while core.status().unwrap().hub.state != scada_server::HubLinkState::Connected {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    core.set_alarm_server(&fake.serve().await, None, READ_KEY)
        .unwrap();
    core.set_alarm_source(scada_server::AlarmSource::AlarmServer)
        .unwrap();
    install_view(&core, profile.path().join("change-reading"));
    use scada_host::{
        auth_phase::AuthHost,
        operation_db::{OperationDb, OperationLog},
        operation_write,
    };
    let project = scada_model::Project::from_json(include_str!(
        "../../../examples/instrument-faceplate.project.json"
    ))
    .unwrap();
    let project_id = project.id().to_owned();
    let db_path = profile.path().join("operations.db");
    let (db, _) = OperationDb::open(&db_path, 0).await.unwrap();
    let log = Arc::new(OperationLog::new(db));
    let auth = Arc::new(AuthHost::start(profile.path()).await.unwrap());
    let writer = support::MockHub::accepting();
    core.set_hub_writer(Some(writer.writer()));
    assert!(operation_write::install_browser_operations(
        &core,
        project,
        "a".repeat(64),
        &log,
        auth,
        || Some(3)
    ));
    let (listener, _) = serve_lan(&core).await;
    let file: serde_json::Value =
        serde_json::from_slice(&std::fs::read(profile.path().join(LAN_CERTIFICATE_FILE)).unwrap())
            .unwrap();
    let mut node = Command::new("node")
        .arg("../../scripts/browser-pairing.mjs")
        .arg(listener.url())
        .arg(file["certificate"].as_str().unwrap())
        .arg(if anonymous { "anonymous" } else { "personal" })
        .arg(profile.path())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let out = node.stdout.take().unwrap();
    let read = tokio::task::spawn_blocking(move || BufReader::new(out).lines().next());
    let result = tokio::time::timeout(Duration::from_secs(45), async {
        let number = read.await.unwrap().expect("registration number").unwrap();
        let pending = core.pairings().unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].terminal_name, "[Web] Panel 1");
        assert_eq!(pending[0].number, number);
        assert!(pending[0].terminal_confirmed);
        core.approve_pairing(pending[0].pairing_id).unwrap();
        loop {
            if let Some(exit) = node.try_wait().unwrap() {
                return exit;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    if result.is_err() {
        let _ = node.kill();
        let _ = node.wait();
    }
    assert!(result.unwrap().success());
    assert_eq!(core.terminals().unwrap().len(), 1);
    let calls = fake.relayed();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].path, "/api/v1/alarms/ack");
    let mut ack = serde_json::json!({
        "items":[{"id":"a2","occurrence":"o2","recurrence":0}],
        "actor":"閲覧者","terminal":"[Web] Panel 1"
    });
    if !anonymous {
        ack["actor"] = serde_json::json!("editor");
        ack["actorId"] = serde_json::json!("test-id");
    }
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&calls[0].body).unwrap(),
        ack
    );
    let expected = if anonymous {
        "未ログイン（[Web] Panel 1）"
    } else {
        "editor（[Web] Panel 1）"
    };
    drop(listener);
    let writes = writer.calls();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].target, "Sample.Loop1.SV");
    assert!(matches!(
        writes[0].value,
        scada_server::WriteValue::Num(81.0)
    ));
    // Close explicitly in Runtime shutdown order before reopening the same file.
    Arc::try_unwrap(log)
        .ok()
        .expect("idle browser must release the operation log")
        .close()
        .await;
    core.stop();
    assert_eq!(writes[0].on_behalf_of, expected);
    let (db, pending) = OperationDb::open(&db_path, 0).await.unwrap();
    assert_eq!(pending, 0);
    let log = OperationLog::new(db);
    let history =
        operation_write::operation_history(Some(&log), Some(&project_id), &Default::default())
            .await
            .unwrap();
    assert_eq!(history.rows.len(), 2);
    let denied = &history.rows[0];
    assert_eq!(denied.user, expected);
    assert_eq!(denied.row.reason.as_deref(), Some("out_of_range"));
    assert_eq!(denied.row.audit_id, None);
    let row = &history.rows[1];
    assert_eq!(row.user, expected);
    assert_eq!(row.input.as_deref(), Some("81"));
    assert_eq!(row.slot, "sv");
    assert_eq!(row.row.audit_id, Some(7));
    assert_eq!(row.row.id, writes[0].correlation_id);
    assert_eq!(row.row.outcome.unwrap().as_str(), "ok");
    assert_eq!(denied.row.outcome.unwrap().as_str(), "refused");
    log.close().await;
}
