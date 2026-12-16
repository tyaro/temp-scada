//! 部 C（docs/project/browser-terminal-acceptance.md）の、使い捨ての VM の用意。
//! 秘密は標準入力だけで受け、HTTP の本文・鍵・トークンは表示しない。失敗は行番号だけを出す。
//!
//! - `hub`（管理者）: 試験用のタグと利用者、警報サーバーの設定と参加
//! - `hubrest`（管理者）: `hub` のうち、警報サーバーの設定と参加だけ
//! - `scada`（SCADA を動かす利用者。昇格しない）: SCADA の参加・鍵・権限・警報定義・Project
//! - `on` / `off`: 試験用の警報の信号
//! - `reset`: 試験用のタグの値を初めの値にする（Hub を起動し直した後）
//! - `audit`: Hub の書込みの監査のうち、SCADA の鍵による件数
use base64::Engine;
use futures_util::FutureExt;
use reqwest::{Client, RequestBuilder};
use scada_server::ServerCore;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, SystemTime},
};

const GUEST: &str = "SCADA-TEST";
const HUB: &str = "https://127.0.0.1:8723";
const READ: &str = "http://127.0.0.1:8722";
const ALARM: &str = "http://127.0.0.1:8725";
const ADMIN: &str = "i8admin";
const VIEWER: &str = "partc-view";
const OPERATOR: &str = "partc-op";
const GROUP: &str = "partc";
const TRIP: &str = "mem.partc.trip";
const SETPOINT: &str = "mem.partc.setpoint";
const RUN: &str = "mem.partc.run";
const WRITE_KEY: &str = "partc-scada-write";
const CERT: &str = r"C:\ProgramData\BantoHub\tls\hub-cert.pem";
const KEYS: &str = r"C:\ProgramData\BantoHub\identity\public-keys.json";
const CONF: &str = r"C:\ProgramData\BantoAlarmServer\banto-alarm-server.toml";
const ALARM_EXE: &str = r"C:\Program Files\BantoAlarmServer\banto-alarm-server.exe";
const PROJECT_FILE: &str = r"C:\PartC\part-c.project.json";
const PROJECT: &str = include_str!("../part-c.project.json");

async fn call(step: &str, req: RequestBuilder) -> Value {
    let res = req.header("X-Banto-Client", "banto").send().await.unwrap();
    let status = res.status();
    println!("HTTP {step} {}", status.as_u16());
    let bytes = res.bytes().await.unwrap();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    assert!(status.is_success());
    value
}
fn text(v: &Value, name: &str) -> String {
    let s = v[name].as_str().unwrap();
    assert!(!s.is_empty() && !s.contains(['\r', '\n']));
    s.to_owned()
}
fn line() -> String {
    let mut s = String::new();
    std::io::stdin().read_line(&mut s).unwrap();
    let s = s.trim_end_matches(['\r', '\n']).to_owned();
    assert!(!s.is_empty());
    s
}

struct Api<'a> {
    c: &'a Client,
    origin: &'static str,
    token: String,
}
impl<'a> Api<'a> {
    async fn login(c: &'a Client, origin: &'static str, pw: &str) -> Self {
        let r = call(
            "login",
            c.post(format!("{origin}/api/auth/login"))
                .json(&json!({"username":ADMIN,"password":pw})),
        )
        .await;
        Self {
            c,
            origin,
            token: text(&r, "token"),
        }
    }
    async fn get(&self, path: &str) -> Value {
        let url = format!("{}/api/{path}", self.origin);
        call(path, self.c.get(url).bearer_auth(&self.token)).await
    }
    async fn post(&self, path: &str, data: Value) -> Value {
        let url = format!("{}/api/{path}", self.origin);
        call(path, self.c.post(url).bearer_auth(&self.token).json(&data)).await
    }
    /// 収集中の変更は適用待ちになる。この要求が作ったものだけを適用する。
    async fn create(&self, path: &str, data: Value) {
        let made = self.post(path, data).await;
        if made["queued"] == true {
            let id = made["pending"]["id"].as_i64().unwrap();
            let done = self
                .post(&format!("pending-changes/{id}/apply"), json!({}))
                .await;
            assert_eq!(done["state"], "applied");
        }
    }
    /// Hub（industrial #1543 以降）の新しい鍵は範囲を付けず、公開グループの値を読み書きする。
    /// 警報サーバーの鍵には `alarm.*` の範囲を付ける。
    async fn key(&self, name: &str, scopes: &[&str]) -> String {
        let data = json!({"name":name,"scopes":scopes});
        text(&self.post("api-keys", data).await, "key")
    }
    async fn app(&self, aud: &str, label: &str) -> String {
        let data = json!({"aud":aud,"label":label});
        text(&self.post("identity/apps", data).await, "secret")
    }
    async fn user(&self, name: &str) -> Value {
        find(&self.get("users").await, "username", name)
    }
    async fn permit(&self, name: &str, kind: &str, permissions: Value) {
        let user = self.user(name).await;
        let id = user["id"].as_i64().unwrap();
        let url = format!("{}/api/identity/accounts/{id}/permissions", self.origin);
        call(
            "permissions",
            self.c
                .put(url)
                .bearer_auth(&self.token)
                .json(&json!({"kind":kind,"version":user["version"],"permissions":permissions})),
        )
        .await;
    }
    async fn write(&self, tag: &str, value: Value) {
        let name = tag.rsplit('.').next().unwrap();
        let group = find(&self.get("collection-groups").await, "name", GROUP)["id"].clone();
        let tags = self.get("tags").await;
        let rows = tags.as_array().unwrap().iter();
        let id = rows
            .filter(|t| t["name"] == name && t["collectionGroupId"] == group)
            .map(|t| t["id"].as_i64().unwrap())
            .next()
            .unwrap();
        let target = self.get(&format!("tags/{id}/write-target")).await;
        let data = json!({"v":value,"expectedTarget":text(&target, "target")});
        let done = self.post(&format!("tags/{id}/write"), data).await;
        assert_eq!(done["result"], "ok");
        println!("PASS {tag}");
    }
}
/// 仮想のタグは書くまで値が無く（bad）、Hub を起動し直すたびに消える。
impl Api<'_> {
    async fn reset(&self) {
        for (tag, value) in [
            (TRIP, json!(false)),
            (SETPOINT, json!(0)),
            (RUN, json!(false)),
        ] {
            self.write(tag, value).await;
        }
    }
}
/// 実機へつながり得る接続が 1 つでもあれば、収集も書込みも始めない。止めてある接続も後で動かせるので認めない。
fn only_virtual(connections: &Value) -> bool {
    connections
        .as_array()
        .is_some_and(|rows| !rows.is_empty() && rows.iter().all(|r| r["protocol"] == "virtual"))
}
fn find(list: &Value, field: &str, name: &str) -> Value {
    let mut rows = list.as_array().unwrap().iter();
    rows.find(|r| r[field] == name).unwrap().clone()
}

fn alarm_cli(args: &[&str], input: String) {
    let mut child = Command::new(ALARM_EXE)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    assert!(child.wait().unwrap().success());
    println!("PASS {}", args[0]);
}

/// 手元の公開データと、動いている Hub の応答が同じ発行元であることを確かめた参加設定の下書き。
struct Issuer {
    iss: String,
    draft: String,
    tls_pin: String,
    key_pin: String,
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}
async fn issuer(c: &Client, pem: &str) -> Issuer {
    let saved: Value = serde_json::from_str(
        fs::read_to_string(KEYS)
            .unwrap()
            .trim_start_matches('\u{feff}'),
    )
    .unwrap();
    let live = call("bootstrap", c.get(format!("{HUB}/api/identity/bootstrap"))).await;
    for field in ["iss", "key", "keyList"] {
        assert_eq!(saved[field], live[field]);
    }
    let (iss, key) = (text(&saved, "iss"), text(&saved, "key"));
    let der: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
    let der = base64::engine::general_purpose::STANDARD
        .decode(der.trim())
        .unwrap();
    let key: Vec<u8> = (0..key.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&key[i..i + 2], 16).unwrap())
        .collect();
    Issuer {
        draft: json!({"origin":HUB,"certificatePem":pem,"issuer":iss,"publicKey":saved["key"],
            "signedKeys":saved["keyList"],"audience":format!("scada:{iss}"),"viewerTerminals":[]})
        .to_string(),
        tls_pin: hex(&Sha256::digest(der)),
        key_pin: hex(&Sha256::digest(key)),
        iss,
    }
}

async fn prepare_hub(hub: &Api<'_>, pem: &str, iss: &str, pw: &str) {
    assert!(!Path::new(CONF).try_exists().unwrap());
    let (viewer_pw, operator_pw) = (line(), line());
    let mem = find(&hub.get("plc-connections").await, "name", "mem");
    assert!(mem["protocol"] == "virtual" && mem["enabled"] == true);
    hub.create(
        "collection-groups",
        json!({"name":GROUP,"plcConnectionId":mem["id"],"periodMs":500,"enabled":true,
            "defaultWritable":true,"querySql":null}),
    )
    .await;
    let group = find(&hub.get("collection-groups").await, "name", GROUP);
    for (name, kind) in [("trip", "bit"), ("setpoint", "f32"), ("run", "bit")] {
        hub.create(
            "tags",
            json!({"name":name,"collectionGroupId":group["id"],"address":"","dataType":kind,
                "enabled":true,"writable":true,"tagKind":"internal","retain":false}),
        )
        .await;
    }
    hub.post("collection/start", json!({})).await;
    hub.reset().await;
    for (name, label, password) in [
        (VIEWER, "部C 閲覧", viewer_pw),
        (OPERATOR, "部C 操作", operator_pw),
    ] {
        let data = json!({"username":name,"password":password,"displayName":label,"role":"viewer"});
        hub.post("users", data).await;
    }
    join_alarm(hub, pem, iss, pw).await;
}

/// 警報サーバーの設定と共通認証への参加。タグと利用者までできている続きからも行える。
async fn join_alarm(hub: &Api<'_>, pem: &str, iss: &str, pw: &str) {
    assert!(!Path::new(CONF).try_exists().unwrap());
    let read = hub.key("partc-alarm-read", &[]).await;
    let status = call(
        "status",
        hub.c.get(format!("{HUB}/api/v1/status")).bearer_auth(&read),
    )
    .await;
    let config = format!(
        "listen = \"127.0.0.1:8725\"\nhub_id = {}\n[hub]\nurl = \"{HUB}\"\napi_key = {}\ntls_pinned_certs = [{}]\n",
        json!(text(&status, "hub_id")),
        json!(read),
        json!(pem)
    );
    let mut file = fs::File::create_new(CONF).unwrap();
    file.write_all(config.as_bytes()).unwrap();
    drop(file);
    alarm_cli(&["prepare-place"], String::new());
    let aud = format!("alarm:{iss}");
    let secret = hub.app(&aud, "部C 警報サーバー").await;
    alarm_cli(
        &["join-identity", "--aud", &aud, "--username", ADMIN],
        format!("{secret}\n{pw}\n"),
    );
    println!("PASS hub");
}

/// 管理者の `alarm.define` は配信の間だけ付け、失敗しても元へ戻す。
async fn publish(c: &Client, hub: &Api<'_>, pw: &str, hub_id: &str) {
    let mut before = hub.user(ADMIN).await["permissions"]
        .as_array()
        .unwrap()
        .clone();
    before.retain(|p| p.as_str().unwrap().starts_with("alarm."));
    assert!(!before.contains(&json!("alarm.define")));
    let mut during = before.clone();
    during.push(json!("alarm.define"));
    hub.permit(ADMIN, "alarm", json!(during)).await;
    let put = async {
        let alarm = Api::login(c, ALARM, pw).await;
        let project: Value = serde_json::from_str(PROJECT).unwrap();
        let list = &project["alarms"]["definitions"];
        let hash = scada_server::alarm_definitions_hash(list.as_array().unwrap()).unwrap();
        call(
            "definitions",
            c.put(format!("{ALARM}/api/v1/definitions/{hub_id}"))
                .bearer_auth(&alarm.token)
                .header("If-None-Match", "*")
                .json(&json!({"project_id":project["manifest"]["projectId"],
                    "revision":project["manifest"]["projectRevision"],
                    "hash":hash,"definitions":list})),
        )
        .await;
    };
    let result = std::panic::AssertUnwindSafe(put).catch_unwind().await;
    // 権限の変更で前のセッションが終わることがあるので、ログインし直して戻す。
    let fresh = Api::login(c, HUB, pw).await;
    fresh.permit(ADMIN, "alarm", json!(before)).await;
    println!("PASS restored permissions");
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

async fn prepare_scada(c: &Client, hub: &Api<'_>, issuer: &Issuer, pw: &str) {
    let alarm = Api::login(c, ALARM, pw).await;
    let root = scada_host::local_data_dir().unwrap();
    fs::create_dir(&root).unwrap();
    let auth = scada_host::auth_phase::AuthHost::start(&root)
        .await
        .unwrap();
    let core = ServerCore::start(scada_server::ServerConfig::new(root.join("server"))).unwrap();
    let prepared = serde_json::to_value(
        scada_host::shared_identity::preview(
            core.service_id(),
            &[],
            &issuer.draft,
            &issuer.tls_pin,
            &issuer.key_pin,
        )
        .unwrap(),
    )
    .unwrap();
    let entry = keyring::Entry::new("temp-scada-identity", &text(&prepared, "account")).unwrap();
    assert!(matches!(entry.get_password(), Err(keyring::Error::NoEntry)));
    let aud = format!("scada:{}", issuer.iss);
    entry
        .set_password(&hub.app(&aud, "部C SCADA").await)
        .unwrap();
    let path = core.profile().dir().join("scada-identity.json");
    let mut file = fs::File::create_new(path).unwrap();
    file.write_all(text(&prepared, "json").as_bytes()).unwrap();
    drop(file);
    scada_host::shared_identity::install(&core, Some(&auth))
        .await
        .unwrap();
    println!("PASS SCADA participation");

    let read = hub.key("partc-scada-read", &[]).await;
    let bootstrap = scada_host::local_bootstrap().unwrap();
    bootstrap.adopt_manual_key(READ, read).await.unwrap();
    let reader = Arc::new(bootstrap.rest_client().unwrap().unwrap());
    let hub_id = reader.fetch_status().await.unwrap().hub_id.unwrap();
    let source = move || Some(reader.clone());
    core.set_hub_reader(Some(Arc::new(scada_server::RestHubReader::new(Arc::new(
        source,
    )))));

    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let (db, _) = scada_host::operation_db::OperationDb::open(&root.join("operations.db"), now)
        .await
        .unwrap();
    let log = scada_host::operation_db::OperationLog::new(db);
    let write = hub.key(WRITE_KEY, &[]).await;
    let store = scada_host::local_write_key_store().unwrap();
    scada_host::operation_key::register(store.as_ref(), &log, &write, Some(READ), now)
        .await
        .unwrap();

    core.use_alarm_keys(Arc::new(scada_server::WindowsAlarmKeys))
        .unwrap();
    let key = alarm
        .key("partc-scada-ack", &["alarm.read", "alarm.ack"])
        .await;
    core.save_alarm_server(ALARM, None, &key).unwrap();
    core.set_alarm_source(scada_server::AlarmSource::AlarmServer)
        .unwrap();
    println!("PASS stored keys");

    // 参加した SCADA が権限の一覧を届けるまで、発行元は SCADA の権限を付けられない。
    let mut delivered = false;
    for _ in 0..30 {
        let list = hub.get(&format!("identity/apps/{aud}/permissions")).await;
        if list.to_string().contains("scada.equipment.operate") {
            delivered = true;
            break;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    assert!(delivered);
    hub.permit(
        OPERATOR,
        "scada",
        json!(["scada.equipment.operate", "scada.alarm.ack"]),
    )
    .await;
    publish(c, hub, pw, &hub_id).await;
    let mut file = fs::File::create_new(PROJECT_FILE).unwrap();
    file.write_all(PROJECT.as_bytes()).unwrap();
    core.stop();
    println!("PASS scada");
}

async fn run() {
    let mode = std::env::args().nth(1).unwrap();
    assert!(matches!(
        mode.as_str(),
        "hub" | "hubrest" | "scada" | "on" | "off" | "reset" | "audit"
    ));
    // 開発の PC の鍵・証明書・Hub には触れない。
    let pc = std::env::var("COMPUTERNAME").unwrap();
    assert!(pc.eq_ignore_ascii_case(GUEST));
    let pem = fs::read_to_string(CERT).unwrap();
    let c = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .tls_certs_only([reqwest::Certificate::from_pem(pem.as_bytes()).unwrap()])
        .build()
        .unwrap();
    let pw = line();
    let hub = Api::login(&c, HUB, &pw).await;
    if mode != "audit" {
        let virtual_only = only_virtual(&hub.get("plc-connections").await);
        if !virtual_only {
            println!("Hub に仮想でない接続があるか、接続が読めません。始めません。");
        }
        assert!(virtual_only);
    }
    match mode.as_str() {
        "hub" => prepare_hub(&hub, &pem, &issuer(&c, &pem).await.iss, &pw).await,
        "hubrest" => join_alarm(&hub, &pem, &issuer(&c, &pem).await.iss, &pw).await,
        "scada" => prepare_scada(&c, &hub, &issuer(&c, &pem).await, &pw).await,
        "reset" => hub.reset().await,
        "audit" => {
            let page = json!({"pagination":{"offset":0,"limit":100}});
            let list = hub.post("write-audit/list", page).await;
            let rows = list["rows"].as_array().unwrap();
            let mine = rows.iter().filter(|r| r["apiKeyNameSnapshot"] == WRITE_KEY);
            println!("SCADA の鍵による書込みの監査: {} 件", mine.clone().count());
            for r in mine {
                println!(
                    "  id={} {} {} result={} operator={}",
                    r["id"],
                    r["externalNameSnapshot"],
                    r["valueRequested"],
                    r["result"],
                    r["operatorClaim"]
                );
            }
        }
        on => hub.write(TRIP, json!(on == "on")).await,
    }
}

#[tokio::main]
async fn main() {
    std::panic::set_hook(Box::new(|p| {
        println!("FAIL line {}", p.location().map_or(0, |l| l.line()))
    }));
    run().await;
}

#[test]
fn a_hub_with_any_real_connection_is_refused() {
    let mem = json!({"name":"mem","protocol":"virtual","enabled":true});
    assert!(only_virtual(&json!([mem])));
    for enabled in [true, false] {
        let plc = json!({"name":"plc","protocol":"s7","enabled":enabled});
        assert!(!only_virtual(&json!([mem, plc])));
    }
    assert!(!only_virtual(&json!([mem, {"name":"unknown"}])));
    assert!(!only_virtual(&json!([])));
    assert!(!only_virtual(&Value::Null));
}

#[test]
fn project_matches_the_tags_and_the_product_model() {
    let project = scada_model::Project::from_json(PROJECT).unwrap();
    let list = project.as_value()["alarms"]["definitions"].clone();
    let file: Value = serde_json::from_str(PROJECT).unwrap();
    assert_eq!(list, file["alarms"]["definitions"]);
    assert!(scada_server::alarm_definitions_hash(list.as_array().unwrap()).is_ok());
    for tag in [TRIP, SETPOINT, RUN] {
        assert!(PROJECT.contains(&format!("\"{tag}\"")));
    }
}
