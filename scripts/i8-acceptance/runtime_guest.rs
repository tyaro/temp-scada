//! Guest-only regular Runtime. No desktop credentials or test hooks.
use super::*;
use scada_server::{AlarmKeyStore, AlarmServerSetting, WindowsAlarmKeys};

const OLD: &str = "aca7c627-9df0-4a34-9734-5acf216c2207";
const PROJECT: &str = "01a80000-0000-7000-8000-000000000001";
const TRIP: &str = "01a80000-0000-7000-8000-000000000002";
const FILE: &str = "I8-runtime.project.json";

fn definitions(id: &str) -> Value {
    json!([{"id":id,"name":"I8 Trip","enabled":true,"severity":"high","source":{"kind":"bit","tag":TAG,"activeWhen":true},"ackMode":"manual"}])
}
pub(super) fn project() -> String {
    let screen = "01a80000-0000-7000-8000-000000000003";
    let data = json!({
    "manifest":{"product":"banto-scada","schemaVersion":"0.37.0","minRuntimeVersion":"0.37.0","projectId":PROJECT,"projectRevision":1,"name":"I8 警報試験"},
    "screens":[{"id":screen,"name":"警報試験","width":960,"height":540,"background":"#0b1220","folders":[],"groups":[],"objects":[
    {"id":"01a80000-0000-7000-8000-000000000004","order":1,"x":60,"y":55,"width":840,"height":46,"rotation":0,"fill":"#e2f0ff","shape":{"type":"text","text":"I8   /   警報の発報・復帰試験","style":{"fontSize":30,"fontWeight":"bold","align":"left"}}},
    {"id":"01a80000-0000-7000-8000-000000000005","order":2,"x":60,"y":111,"width":840,"height":35,"rotation":0,"fill":"#b0c7d9","shape":{"type":"text","text":"模擬信号   calc.I8.Trip     /     実設備への接続なし","style":{"fontSize":19,"fontWeight":"normal","align":"left"}}},
    {"id":"01a80000-0000-7000-8000-000000000006","order":3,"x":60,"y":200,"width":380,"height":96,"rotation":0,"shape":{"type":"alarmBadge","alarmId":TRIP,"text":"I8 Trip","style":{"fontSize":26,"fontWeight":"bold"}}},
    {"id":"01a80000-0000-7000-8000-000000000007","order":4,"x":60,"y":366,"width":840,"height":45,"rotation":0,"fill":"#b0c7d9","shape":{"type":"text","text":"「アラーム一覧」で状態を確認し、ブザーを停止してください。","style":{"fontSize":20,"fontWeight":"normal","align":"left"}}}
    ]}],"symbols":[],"assets":[],"operatorFrame":{"startScreenId":screen},"alarms":{"definitions":definitions(TRIP)}
    });
    let text = data.to_string();
    let parsed = scada_model::Project::from_json(&text).unwrap();
    assert_eq!(
        parsed.as_value()["alarms"]["definitions"],
        definitions(TRIP)
    );
    text
}
/// Only the disposable peer layout changes. The guest Project and alarm definitions stay intact.
pub(super) fn active_peer_project() -> String {
    let mut data: Value = serde_json::from_str(&project()).unwrap();
    let objects = data["screens"][0]["objects"].as_array_mut().unwrap();
    objects[3]["shape"]["text"] =
        json!("発報中の I8 Trip を選択して ACK。ブザー停止は押さないでください。");
    objects.push(json!({
        "id":"01a80000-0000-7000-8000-000000000008", "order":5,
        "x":60, "y":307, "width":840, "height":42, "rotation":0,
        "shape":{"type":"alarmBanner","style":{"fontSize":18,"fontWeight":"bold"}}
    }));
    let text = data.to_string();
    scada_model::Project::from_json(&text).unwrap();
    text
}

#[test]
fn active_layout_preserves_alarm_and_adds_banner() {
    let p = scada_model::Project::from_json(&active_peer_project()).unwrap();
    assert_eq!(p.id(), PROJECT);
    assert_eq!(p.revision(), 1);
    assert_eq!(p.as_value()["alarms"]["definitions"], definitions(TRIP));
    let objects = p.as_value()["screens"][0]["objects"].as_array().unwrap();
    assert!(objects
        .iter()
        .any(|o| o["shape"]["type"] == "alarmBadge" && o["shape"]["alarmId"] == TRIP));
    assert!(objects.iter().any(|o| o["shape"]["type"] == "alarmBanner"));
}

#[test]
fn runtime_contract() {
    let p = scada_model::Project::from_json(&project()).unwrap();
    assert_eq!(p.id(), PROJECT);
    assert_eq!(p.revision(), 1);
    banto_alarm_server_core::definitions::parse_definitions(definitions(TRIP).as_array().unwrap())
        .unwrap();
}
fn valid_version(v: &Value, pid: &str, aid: &str) -> bool {
    let list = definitions(aid);
    v["project_id"] == pid
        && v["revision"] == 1
        && v["definitions"] == list
        && v["hash"] == scada_server::alarm_definitions_hash(list.as_array().unwrap()).unwrap()
}
async fn current(c: &Client, key: &str, id: &str) -> (Value, reqwest::header::HeaderValue) {
    let res = c
        .get(format!("{ALARM}/api/v1/definitions/{id}"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let etag = res.headers()[reqwest::header::ETAG].clone();
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["hub_id"], id);
    (body, etag)
}
pub(super) async fn takeover(alarm: &Api<'_>, id: &str, etag: reqwest::header::HeaderValue) {
    let list = definitions(TRIP);
    let hash = scada_server::alarm_definitions_hash(list.as_array().unwrap()).unwrap();
    call("takeover",alarm.c.post(format!("{ALARM}/api/v1/definitions/{id}/takeover")).bearer_auth(&alarm.token).header("If-Match",etag).json(&json!({"from_project_id":OLD,"project_id":PROJECT,"revision":1,"hash":hash,"definitions":list}))).await;
}
fn checked_tag(tags: &Value, calc: i64, groups: &Value) -> Value {
    let [group] = groups.as_array().unwrap().as_slice() else {
        panic!()
    };
    assert_eq!(group["name"], "I8");
    assert_eq!(group["plcConnectionId"], calc);
    let [row] = tags.as_array().unwrap().as_slice() else {
        panic!()
    };
    let expected = json!({"name":"Trip","collectionGroupId":group["id"].as_i64().unwrap(),"tagKind":"computed","dataType":"bit","address":"","enabled":true,"writable":false});
    assert!(matches_input(row, &expected));
    assert!(matches!(row["expression"].as_str(), Some("true" | "false")));
    row.clone()
}
async fn signal(hub: &Api<'_>, value: bool) {
    let get = |path: &str| {
        hub.c
            .get(format!("{HUB}/api/{path}"))
            .bearer_auth(&hub.token)
    };
    let calc = reserved_calc(&call("connections", get("plc-connections")).await).unwrap();
    let groups = call("groups", get("collection-groups")).await;
    let row = checked_tag(&call("tags", get("tags")).await, calc, &groups);
    if row["expression"] == value.to_string() {
        return;
    }
    let id = row["id"].as_i64().unwrap();
    let revision = row["revision"].as_i64().unwrap();
    let mut input = row.clone();
    for field in ["id", "revision", "createdAt", "updatedAt"] {
        input.as_object_mut().unwrap().remove(field);
    }
    input["expression"] = json!(value.to_string());
    input["expectedRevision"] = json!(revision);
    let reply = call(
        "toggle",
        hub.c
            .put(format!("{HUB}/api/tags/{id}"))
            .bearer_auth(&hub.token)
            .json(&input),
    )
    .await;
    if reply["queued"] == true {
        let pending = &reply["pending"];
        assert_eq!(pending["payload"]["id"], id);
        apply(hub, pending, "tags.update", &input).await;
    }
    let after = checked_tag(&call("tags", get("tags")).await, calc, &groups);
    assert_eq!(after["id"], id);
    assert_eq!(after["revision"], revision + 1);
    assert_eq!(after["expression"], value.to_string());
}
async fn history(c: &Client, key: &str, aid: &str) -> Value {
    let url = format!("{ALARM}/api/v1/alarms/history?alarm={aid}&kind=occurred,returned,acked");
    let data: Value = c
        .get(url)
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    data["events"].clone()
}
pub(super) async fn execute(hub: &Api<'_>, pw: &str, mode: &str) {
    let root = scada_host::local_data_dir().unwrap();
    let path = root.join(FILE);
    let data = project();
    if path.try_exists().unwrap() {
        assert_eq!(fs::read(&path).unwrap(), data.as_bytes());
    }
    let secret = alarm_key(&root);
    let key = secret.expose();
    let b = scada_host::local_bootstrap().unwrap();
    assert_eq!(
        b.record().unwrap().unwrap().endpoint,
        "http://127.0.0.1:8722"
    );
    let id = b
        .rest_client()
        .unwrap()
        .unwrap()
        .fetch_status()
        .await
        .unwrap()
        .hub_id
        .unwrap();
    assert!(banto_hub_core::hub_id::is_valid_hub_id(&id));
    let c = hub.c;
    let (v, etag) = current(c, key, &id).await;
    if mode == "prepare" && valid_version(&v, OLD, ID) {
        let events = history(c, key, ID).await;
        assert!(events
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "acked"));
        signal(hub, false).await;
        wait_for(c, key, ID, "returned").await;
        publish_once(c, pw, &id, Some(etag)).await;
    } else {
        assert!(valid_version(&v, PROJECT, TRIP));
    }
    assert!(valid_version(&current(c, key, &id).await.0, PROJECT, TRIP));
    if mode == "prepare" {
        if !path.exists() {
            fs::File::create_new(path)
                .unwrap()
                .write_all(data.as_bytes())
                .unwrap();
        }
        println!("PASS Runtime project");
        return;
    }
    let raise = mode == "raise";
    signal(hub, raise).await;
    wait_for(c, key, TRIP, if raise { "occurred" } else { "returned" }).await;
}
async fn wait_for(c: &Client, key: &str, aid: &str, kind: &str) {
    for _ in 0..35 {
        let events = history(c, key, aid).await;
        if let Some(event) = events
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["kind"] != "acked")
        {
            if event["kind"] == kind {
                println!("PASS history {kind}");
                return;
            }
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    panic!("no transition");
}

fn alarm_key(root: &Path) -> scada_server::StoredReadKey {
    let saved: Value = serde_json::from_slice(
        &fs::read(root.join("server").join(scada_server::ALARM_SETTING_FILE)).unwrap(),
    )
    .unwrap();
    assert_eq!(saved["alarmSource"], "alarmServer");
    let setting: AlarmServerSetting = serde_json::from_value(saved["server"].clone()).unwrap();
    assert_eq!(setting.url, ALARM);
    let secret = WindowsAlarmKeys
        .get(setting.connection_id)
        .unwrap()
        .unwrap();
    secret
}
fn matches_ack(events: &Value, previous: Option<&Value>, label: &str) -> bool {
    let Some(rows) = events.as_array() else {
        return false;
    };
    check_round(rows, previous, label, false)
}

fn check_round(rows: &[Value], previous: Option<&Value>, label: &str, active: bool) -> bool {
    // History is newest first. ACK before recovery and ACK after recovery are separate tests.
    let [first, second, raised, ..] = rows else {
        return false;
    };
    let (ack, returned) = if active {
        (second, first)
    } else {
        (first, second)
    };
    ack["kind"] == "acked"
        && returned["kind"] == "returned"
        && raised["kind"] == "occurred"
        && ack["occurrence"].as_str().is_some_and(|v| !v.is_empty())
        && ack["occurrence"] == returned["occurrence"]
        && ack["occurrence"] == raised["occurrence"]
        && ack["actor_terminal"] == label
        && ack["actor_source"] == "scada"
        && ack["actor_account_uid"].is_null()
        && match previous {
            None => ack["actor"] == "閲覧者" && ack["actor_scada_id"].is_null(),
            Some(history) => {
                ack["actor"] == ADMIN
                    && ack["actor_scada_id"]
                        .as_str()
                        .is_some_and(|v| !v.is_empty())
                    && history.as_array().is_some_and(|events| {
                        events.iter().any(|e| {
                            e["kind"] == "acked"
                                && e["actor_terminal"] == "I8-test"
                                && e["actor_scada_id"] == ack["actor_scada_id"]
                        })
                    })
            }
        }
}
fn dual_ack(events: &Value, server: &str, peer: &str) -> bool {
    let Some(rows) = events.as_array().filter(|rows| rows.len() >= 6) else {
        return false;
    };
    matches_ack(events, None, server)
        && matches_ack(&json!(&rows[3..6]), None, peer)
        && rows[0]["occurrence"] != rows[3]["occurrence"]
}

fn active_dual(events: &Value, server: &str, peer: &str) -> bool {
    let Some(rows) = events.as_array().filter(|rows| rows.len() >= 6) else {
        return false;
    };
    let rows = &rows[..6];
    check_round(rows, None, server, true)
        && check_round(&rows[3..], None, peer, true)
        && rows[0]["occurrence"] != rows[3]["occurrence"]
        && rows.iter().all(|row| row["alarm_id"] == TRIP)
        && rows.windows(2).all(|pair| {
            matches!(
                (pair[0]["seq"].as_u64(), pair[1]["seq"].as_u64()),
                (Some(new), Some(old)) if new > old
            )
        })
}

#[test]
fn active_ack_needs_both_terminals_before_recovery() {
    let mut rows = json!([]);
    for (id, name) in [("2", "server"), ("1", "peer")] {
        for kind in ["returned", "acked", "occurred"] {
            let seq = 15 - rows.as_array().unwrap().len();
            rows.as_array_mut().unwrap().push(json!({
                "seq":seq, "alarm_id":TRIP, "occurrence":id, "kind":kind,
                "actor_terminal":name, "actor":"閲覧者", "actor_source":"scada"
            }));
        }
    }
    assert!(active_dual(&rows, "server", "peer"));
    assert!(!dual_ack(&rows, "server", "peer"));
    assert!(!active_dual(&rows, "peer", "server"));
    for (index, key, value) in [
        (0, "kind", json!("acked")),
        (1, "actor_scada_id", json!("user")),
        (2, "occurrence", json!("3")),
        (3, "alarm_id", json!("other")),
        (4, "seq", json!(12)),
        (5, "seq", Value::Null),
    ] {
        let mut wrong = rows.clone();
        wrong[index][key] = value;
        assert!(!active_dual(&wrong, "server", "peer"));
    }
    rows.as_array_mut().unwrap().swap(3, 4);
    assert!(!active_dual(&rows, "server", "peer"));
}

pub(super) async fn audit_dual(label: &str, active: bool) {
    let c = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let secret = alarm_key(&scada_host::local_data_dir().unwrap());
    let events = history(&c, secret.expose(), TRIP).await;
    let machine = std::env::var("COMPUTERNAME").unwrap();
    let server = format!("SCADA server {machine}");
    if active {
        assert!(active_dual(&events, &server, label));
        println!("PASS active ACK before recovery, terminals and occurrences");
    } else {
        assert!(dual_ack(&events, &server, label));
        println!("PASS dual ACK, terminals and occurrences");
    }
}

#[test]
fn dual_requires_distinct_occurrences_and_expected_terminals() {
    let mut rows = json!([]);
    for (id, name) in [("2", "server"), ("1", "peer")] {
        for kind in ["acked", "returned", "occurred"] {
            rows.as_array_mut().unwrap().push(json!({
                "occurrence":id, "kind":kind, "actor_terminal":name,
                "actor":"閲覧者", "actor_source":"scada"
            }));
        }
    }
    assert!(dual_ack(&rows, "server", "peer"));
    assert!(!dual_ack(&rows, "peer", "server"));
    rows[3]["actor_scada_id"] = json!("someone");
    assert!(!dual_ack(&rows, "server", "peer"));
    rows[3]["actor_scada_id"] = Value::Null;
    for row in &mut rows.as_array_mut().unwrap()[3..] {
        row["occurrence"] = json!("2");
    }
    assert!(!dual_ack(&rows, "server", "peer"));
}

pub(super) async fn audit(label: &str, viewer: bool) {
    let c = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let secret = alarm_key(&scada_host::local_data_dir().unwrap());
    let events = history(&c, secret.expose(), TRIP).await;
    if viewer {
        assert!(matches_ack(&events, None, label));
        println!("PASS viewer ACK, terminal and occurrence");
        return;
    }
    let old = history(&c, secret.expose(), ID).await;
    assert!(matches_ack(&events, Some(&old), label));
    println!("PASS personal ACK, terminal and occurrence");
}
#[test]
fn checks_person_and_occurrence() {
    let mut rows = json!([{"kind":"acked","actor_terminal":"peer","actor_source":"scada","actor":ADMIN,"actor_scada_id":"user","occurrence":"1"},{"kind":"returned","occurrence":"1"},{"kind":"occurred","occurrence":"1"}]);
    let old = json!([{"kind":"acked","actor_terminal":"I8-test","actor_scada_id":"user"}]);
    assert!(matches_ack(&rows, Some(&old), "peer"));
    assert!(!matches_ack(&rows, Some(&old), "other"));
    rows.as_array_mut()
        .unwrap()
        .push(json!({"kind":"acked","occurrence":"prior"}));
    assert!(matches_ack(&rows, Some(&old), "peer"));
    rows[0]["actor_scada_id"] = json!("other");
    assert!(!matches_ack(&rows, Some(&old), "peer"));
    rows[0]["actor_scada_id"] = json!("user");
    rows[2]["occurrence"] = json!("2");
    assert!(!matches_ack(&rows, Some(&old), "peer"));
}

#[test]
fn viewer_has_no_personal_id() {
    let mut rows = json!([{"kind":"acked","actor_terminal":"peer","actor_source":"scada","actor":"閲覧者","occurrence":"2"},{"kind":"returned","occurrence":"2"},{"kind":"occurred","occurrence":"2"},{"kind":"acked","occurrence":"1"}]);
    assert!(matches_ack(&rows, None, "peer"));
    rows[0]["actor_scada_id"] = json!("somebody");
    assert!(!matches_ack(&rows, None, "peer"));
}
