//! One acceptance guest. Run only through the checked PowerShell Direct wrapper.
mod runtime_guest;
mod shared_vm;
use reqwest::{Client, RequestBuilder};
use scada_server::ServerCore;
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
    sync::Arc,
    time::Duration,
};
const HUB: &str = "https://127.0.0.1:8723";
const ALARM: &str = "http://127.0.0.1:8725";
const ADMIN: &str = "i8admin";
const TAG: &str = "calc.I8.Trip";
const ID: &str = "ca567a6a-bdad-4f19-9848-b57ce8cc67ee";
const ISS: &str = "4277087c9957ceac690dc3ad75da1635";
const TLS: &str = "0D52C2752C5DC222B1786DB633A8F7EB259620C83BC00029309B45AD839774B9";
const KEY: &str = "D95E532BF6B0B2B0B54B79C52F03A79B839A8C7AA4922304BC4D867CB809F94F";
const BUNDLE: &str = r"C:\Program Files\Banto-I8-4f0ce6dd-e1db6098";
const CONF: &str = r"C:\ProgramData\BantoAlarmServer\banto-alarm-server.toml";

async fn call(step: &str, req: RequestBuilder) -> Value {
    let res = req.header("X-Banto-Client", "banto").send().await.unwrap();
    println!("HTTP {step} {}", res.status().as_u16());
    assert!(res.status().is_success());
    let bytes = res.bytes().await.unwrap();
    if bytes.is_empty() {
        return Value::Null;
    }
    serde_json::from_slice(&bytes).unwrap()
}
fn field(v: &Value, name: &str) -> String {
    let s = v[name].as_str().unwrap();
    assert!(!s.is_empty() && !s.contains(['\r', '\n']));
    s.to_owned()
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
            token: field(&r, "token"),
        }
    }
    async fn post(&self, path: &str, data: Value) -> Value {
        call(
            path,
            self.c
                .post(format!("{}/api/{path}", self.origin))
                .bearer_auth(&self.token)
                .json(&data),
        )
        .await
    }
    async fn issue(&self, name: &str, scopes: &[&str]) -> String {
        field(
            &self
                .post("api-keys", json!({"name":name,"scopes":scopes}))
                .await,
            "key",
        )
    }
    async fn register(&self, aud: &str, label: &str) -> String {
        field(
            &self
                .post("identity/apps", json!({"aud":aud,"label":label}))
                .await,
            "secret",
        )
    }
}
fn cli(args: &[&str], input: String) {
    let mut child = Command::new(Path::new(BUNDLE).join("banto-alarm-server.exe"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
    println!("PASS {}", args[0]);
}
fn reserved_calc(list: &Value) -> Option<i64> {
    let rows = list.as_array()?;
    if rows.len() != 2
        || !rows
            .iter()
            .all(|r| r["protocol"] == "virtual" && r["enabled"] == true && r["simulation"] == false)
    {
        return None;
    }
    let id = |name: &str| rows.iter().find(|r| r["name"] == name)?.get("id")?.as_i64();
    let calc = id("calc")?;
    (calc > 0 && calc != id("mem")?).then_some(calc)
}
#[test]
fn only_reserved_connections() {
    let mut list = json!([{"name":"mem","id":1,"protocol":"virtual","enabled":true,"simulation":false},{"name":"calc","id":2,"protocol":"virtual","enabled":true,"simulation":false}]);
    assert_eq!(reserved_calc(&list), Some(2));
    list[1]["protocol"] = json!("modbus-tcp");
    assert_eq!(reserved_calc(&list), None);
    assert_eq!(reserved_calc(&json!([])), None);
}
fn matches_input(actual: &Value, expected: &Value) -> bool {
    expected
        .as_object()
        .unwrap()
        .iter()
        .all(|(k, v)| actual[k] == *v)
}
fn pending_id(row: &Value, source: &str, expected: &Value) -> Option<i64> {
    (row["state"] == "pending"
        && row["source"] == source
        && row["requestedByUsername"] == ADMIN
        && matches_input(&row["payload"]["input"], expected))
    .then(|| row["id"].as_i64())
    .flatten()
}
#[test]
fn refuses_unrelated_changes() {
    let mut row = json!({"state":"pending","id":7,"source":"collection_groups.create","requestedByUsername":ADMIN,"payload":{"input":{"name":"I8","plcConnectionId":2}}});
    let check = |r: &Value| {
        pending_id(
            r,
            "collection_groups.create",
            &json!({"name":"I8","plcConnectionId":2}),
        )
    };
    assert_eq!(check(&row), Some(7));
    row["payload"]["input"]["plcConnectionId"] = json!(3);
    assert_eq!(check(&row), None);
    row["payload"]["input"]["plcConnectionId"] = json!(2);
    row["requestedByUsername"] = json!("other");
    assert_eq!(check(&row), None);
}
async fn apply(hub: &Api<'_>, row: &Value, source: &str, expected: &Value) {
    let id = pending_id(row, source, expected).unwrap();
    let applied = hub
        .post(&format!("pending-changes/{id}/apply"), json!({}))
        .await;
    assert_eq!(applied["state"], "applied");
}
async fn setup(hub: &Api<'_>, pw: &str) {
    assert!(!Path::new(CONF).try_exists().unwrap());
    let list = call(
        "connections",
        hub.c
            .get(format!("{HUB}/api/plc-connections"))
            .bearer_auth(&hub.token),
    )
    .await;
    let calc = reserved_calc(&list).expect("expected only the two reserved virtual connections");
    let tags = call(
        "tags",
        hub.c.get(format!("{HUB}/api/tags")).bearer_auth(&hub.token),
    )
    .await;
    assert_eq!(tags, json!([]));
    let get = |route: &str| {
        hub.c
            .get(format!("{HUB}/api/{route}"))
            .bearer_auth(&hub.token)
    };
    let groups = call("groups", get("collection-groups")).await;
    assert_eq!(groups, json!([]));
    let changes = call("pending", get("pending-changes")).await;
    let expected = json!({"name":"I8","enabled":true,"plcConnectionId":calc,"periodMs":1000,"defaultWritable":true,"querySql":null});
    match changes.as_array().unwrap().as_slice() {
        [] => {
            let group = hub.post("collection-groups", expected.clone()).await;
            if group["queued"] == true {
                apply(
                    hub,
                    &group["pending"],
                    "collection_groups.create",
                    &expected,
                )
                .await;
            }
        }
        [pending] => apply(hub, pending, "collection_groups.create", &expected).await,
        _ => panic!("unexpected changes"),
    }
    let groups = call("groups", get("collection-groups")).await;
    assert_eq!(groups.as_array().unwrap().len(), 1);
    let group = &groups[0];
    assert_eq!(group["name"], "I8");
    assert_eq!(group["plcConnectionId"], calc);
    let tag = json!({"name":"Trip","collectionGroupId":group["id"].as_i64().unwrap(),"address":"","dataType":"bit","tagKind":"computed","expression":"true","enabled":true,"writable":false});
    let created = hub.post("tags", tag.clone()).await;
    if created["queued"] == true {
        apply(hub, &created["pending"], "tags.create", &tag).await;
    }
    let tags = call("tags", get("tags")).await;
    assert_eq!(tags.as_array().unwrap().len(), 1);
    assert!(matches_input(&tags[0], &tag));
    let read = hub.issue("i8-alarm-read", &["read"]).await;
    let status = call(
        "status",
        hub.c.get(format!("{HUB}/api/v1/status")).bearer_auth(&read),
    )
    .await;
    let id = field(&status, "hub_id");
    assert!(banto_hub_core::hub_id::is_valid_hub_id(&id));
    let pem = fs::read_to_string(r"C:\ProgramData\BantoHub\tls\hub-cert.pem").unwrap();
    let config=format!("listen = \"127.0.0.1:8725\"\nhub_id = \"{id}\"\n[hub]\nurl = \"{HUB}\"\napi_key = {}\ntls_pinned_certs = [{}]\n",json!(read),json!(pem));
    fs::File::create_new(CONF)
        .unwrap()
        .write_all(config.as_bytes())
        .unwrap();
    cli(&["prepare-place"], String::new());
    let aud = format!("alarm:{ISS}");
    let secret = hub.register(&aud, "I8 Alarm").await;
    cli(
        &["join-identity", "--aud", &aud, "--username", ADMIN],
        format!("{secret}\n{pw}\n"),
    );
}
// The issuer keeps alarm.define separate even for an administrator.
// Restore the original permission set even when definition upload fails.
async fn publish_once(
    c: &Client,
    pw: &str,
    id: &str,
    takeover: Option<reqwest::header::HeaderValue>,
    mixed: Option<(reqwest::header::HeaderValue, bool)>,
) {
    with_define(c, pw, async {
        let alarm = Api::login(c, ALARM, pw).await;
        if let Some((tag, enable)) = mixed {
            runtime_guest::put_modes(&alarm, id, tag, enable).await;
        } else if let Some(tag) = takeover {
            runtime_guest::takeover(&alarm, id, tag).await;
        } else {
            publish(&alarm, id).await;
        }
    })
    .await;
}

async fn with_define(c: &Client, pw: &str, action: impl std::future::Future<Output = ()>) {
    use futures_util::FutureExt;
    let hub = Api::login(c, HUB, pw).await;
    let users = call(
        "users",
        c.get(format!("{HUB}/api/users")).bearer_auth(&hub.token),
    )
    .await;
    let user = users
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["username"] == ADMIN)
        .unwrap();
    assert_eq!(user["role"], "admin");
    assert_eq!(user["permissions"], json!([]));
    let account = user["id"].as_i64().unwrap();
    let url = format!("{HUB}/api/identity/accounts/{account}/permissions");
    let update = |token: &str, version: i64, permissions: Value| {
        c.put(&url).bearer_auth(token).json(&json!({
            "kind":"alarm","version":version,"permissions":permissions
        }))
    };
    let granted = call(
        "grant define",
        update(
            &hub.token,
            user["version"].as_i64().unwrap(),
            json!(["alarm.define"]),
        ),
    )
    .await;
    let result = std::panic::AssertUnwindSafe(action).catch_unwind().await;
    let fresh = Api::login(c, HUB, pw).await;
    let latest = call(
        "users",
        c.get(format!("{HUB}/api/users")).bearer_auth(&fresh.token),
    )
    .await;
    let updated = latest
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == account)
        .unwrap();
    assert_eq!(updated["permissions"], json!(["alarm.define"]));
    let restored = call(
        "restore permissions",
        update(
            &fresh.token,
            updated["version"].as_i64().unwrap(),
            user["permissions"].clone(),
        ),
    )
    .await;
    assert_eq!(restored["removed"], json!(["alarm.define"]));
    assert_eq!(granted["added"], json!(["alarm.define"]));
    println!("PASS restored permissions");
    if let Err(e) = result {
        std::panic::resume_unwind(e)
    }
}
async fn publish(alarm: &Api<'_>, id: &str) {
    let list = json!([{"id":ID,"name":"I8 Trip","enabled":true,"severity":"high","source":{"kind":"bit","tag":TAG,"activeWhen":true},"ackMode":"manual"}]);
    let hash = scada_server::alarm_definitions_hash(list.as_array().unwrap()).unwrap();
    call("definitions",alarm.c.put(format!("{ALARM}/api/v1/definitions/{id}")).bearer_auth(&alarm.token).header("If-None-Match","*").json(&json!({"project_id":"aca7c627-9df0-4a34-9734-5acf216c2207","revision":1,"hash":hash,"definitions":list}))).await;
}

async fn test(core: &ServerCore, pw: &str, hub_id: &str) {
    use scada_server::*;
    struct Cleanup<'a>(&'a ServerCore, Option<TerminalId>);
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            if let Some(id) = self.1 {
                if self.0.revoke_terminal(id).is_err() {
                    println!("FAIL revoke")
                }
            }
            if self
                .0
                .set_lan_listen(LanListen {
                    enabled: false,
                    address: std::net::Ipv4Addr::LOCALHOST.into(),
                    port: 0,
                })
                .is_err()
            {
                println!("FAIL listener cleanup")
            }
        }
    }
    let mut cleanup = Cleanup(core, None);
    let pin = core
        .set_lan_listen(LanListen {
            enabled: true,
            address: std::net::Ipv4Addr::LOCALHOST.into(),
            port: 0,
        })
        .unwrap()
        .unwrap();
    let listener = LanListener::bind(core).await.unwrap();
    let target = SharedTarget {
        url: listener.url().into(),
        service_id: core.service_id(),
        certificate_fingerprint: Some(pin),
    };
    let clock: PairingClock = Arc::new(std::time::Instant::now);
    let mut pairing = TerminalPairing::start(&target.url, "I8-test", clock())
        .await
        .unwrap();
    let pending = core.pairings().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].number, pairing.view(clock()).number);
    assert_eq!(pending[0].terminal_name, "I8-test");
    assert!(pending[0].peer.is_loopback());
    core.approve_pairing(pending[0].pairing_id).unwrap();
    let registered = pairing.confirm(&clock).await.unwrap();
    cleanup.1 = Some(registered.terminal_id);
    let client = HttpClient::new(&target)
        .unwrap()
        .with_key(registered.terminal_key);
    let _sub = client.subscribe().await.unwrap();
    let session = client.desktop_login(ADMIN, pw).await.unwrap();
    let person = client.desktop_check(&session).await.unwrap();
    assert!(!person.sub.is_empty());
    println!("PASS SCADA login");
    let cid = core.alarm_setting().unwrap().server.unwrap().connection_id;
    let query = AlarmHistoryQuery::default();
    let history = || client.alarm_history(&query);
    let raised = loop {
        if let Ok(page) = history().await {
            if let Some(row) = page.events.into_iter().find(|e| {
                e.kind == "occurred"
                    && e.alarm_id.as_deref() == Some(ID)
                    && e.hub_id.as_deref() == Some(hub_id)
            }) {
                break row;
            }
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    println!("PASS occurred");
    let occurrence = raised.occurrence.unwrap();
    let req = AlarmAckRequest {
        connection_id: cid,
        items: vec![AlarmAckItem {
            id: ID.into(),
            occurrence: occurrence.clone(),
            recurrence: raised.recurrence.unwrap().try_into().unwrap(),
        }],
    };
    let grant = client
        .scada_ack_login(&AlarmLoginRequest {
            connection_id: cid,
            username: ADMIN.into(),
            password: AlarmPassword::new(pw),
        })
        .await
        .unwrap();
    let ack = client.alarm_ack(&req, &grant.token).await.unwrap();
    assert_eq!(ack.results[0].result, AlarmAckOutcome::Accepted);
    let event = history()
        .await
        .unwrap()
        .events
        .into_iter()
        .find(|e| e.kind == "acked" && e.occurrence.as_ref() == Some(&occurrence))
        .unwrap();
    assert_eq!(event.actor_source.as_deref(), Some("scada"));
    assert_eq!(event.actor_terminal.as_deref(), Some("I8-test"));
    assert_eq!(event.actor_scada_id.as_deref(), Some(person.sub.as_str()));
    assert!(event.actor_account_uid.is_none());
    core.revoke_terminal(registered.terminal_id).unwrap();
    cleanup.1 = None;
    assert!(client.desktop_check(&session).await.is_err());
    println!("PASS personal ACK history and revocation");
}
async fn run() {
    let mode = std::env::args().nth(1).unwrap();
    if matches!(
        mode.as_str(),
        "serve" | "peer" | "forget" | "undo" | "audit"
    ) {
        return shared_vm::run(&mode).await;
    }
    assert!(matches!(
        mode.as_str(),
        "setup"
            | "ack"
            | "resume"
            | "verify"
            | "hubrelay"
            | "hubidle"
            | "hubdown"
            | "hubback"
            | "hubactive"
            | "closed"
            | "closedcheck"
            | "closedaudit"
            | "conflict"
            | "mixon"
            | "mixoff"
            | "mixraise"
            | "mixclear"
            | "prepare"
            | "raise"
            | "clear"
    ));
    assert_ne!(
        std::env::var("COMPUTERNAME").unwrap().to_uppercase(),
        "MSI-A13"
    );
    assert_eq!(std::env::current_dir().unwrap(), Path::new(BUNDLE));
    let _ = tokio_rustls::rustls::crypto::aws_lc_rs::default_provider().install_default();
    if mode == "hubrelay" {
        return runtime_guest::hub_gap::serve().await;
    }
    let pem = fs::read_to_string(r"C:\ProgramData\BantoHub\tls\hub-cert.pem").unwrap();
    let c = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .tls_certs_only([reqwest::Certificate::from_pem(pem.as_bytes()).unwrap()])
        .build()
        .unwrap();
    let keys = call("bootstrap", c.get(format!("{HUB}/api/identity/bootstrap"))).await;
    assert_eq!(keys["iss"], ISS);
    let aud = format!("scada:{ISS}");
    let draft=json!({"origin":HUB,"certificatePem":pem,"issuer":ISS,"publicKey":keys["key"],"signedKeys":keys["keyList"],"audience":aud,"viewerTerminals":[]}).to_string();
    let preview = |service: String| {
        serde_json::to_value(
            scada_host::shared_identity::preview(service, &[], &draft, TLS, KEY).unwrap(),
        )
        .unwrap()
    };
    let _ = preview("preflight".into());
    let mut pw = String::new();
    std::io::stdin().read_line(&mut pw).unwrap();
    let pw = pw.trim_end_matches(['\r', '\n']);
    assert!(!pw.is_empty());
    let hub = Api::login(&c, HUB, pw).await;
    if matches!(
        mode.as_str(),
        "hubidle"
            | "hubdown"
            | "hubback"
            | "hubactive"
            | "closed"
            | "closedcheck"
            | "closedaudit"
            | "conflict"
            | "mixon"
            | "mixoff"
            | "mixraise"
            | "mixclear"
            | "prepare"
            | "raise"
            | "clear"
    ) {
        return runtime_guest::execute(&hub, pw, &mode).await;
    }
    if mode == "setup" {
        let check =
            keyring::Entry::new("temp-scada-identity", &format!("preflight/{ISS}")).unwrap();
        assert!(matches!(check.get_password(), Err(keyring::Error::NoEntry)));
        setup(&hub, pw).await;
        return;
    }
    let alarm = Api::login(&c, ALARM, pw).await;
    let root = scada_host::local_data_dir().unwrap();
    let enroll = mode == "ack";
    if enroll {
        fs::create_dir(&root).unwrap();
    } else {
        assert!(root.join("server/scada-identity.json").is_file());
    }
    let auth = scada_host::auth_phase::AuthHost::start(&root)
        .await
        .unwrap();
    let core = ServerCore::start(scada_server::ServerConfig::new(root.join("server"))).unwrap();
    let prepared = preview(core.service_id().to_string());
    let path = core.profile().dir().join("scada-identity.json");
    if enroll {
        let entry =
            keyring::Entry::new("temp-scada-identity", &field(&prepared, "account")).unwrap();
        assert!(matches!(entry.get_password(), Err(keyring::Error::NoEntry)));
        let secret = hub.register(&aud, "I8 SCADA").await;
        entry.set_password(&secret).unwrap();
        fs::File::create_new(core.profile().dir().join("scada-identity.json"))
            .unwrap()
            .write_all(field(&prepared, "json").as_bytes())
            .unwrap();
    } else {
        assert_eq!(
            fs::read(&path).unwrap(),
            field(&prepared, "json").as_bytes()
        );
    }
    scada_host::shared_identity::install(&core, Some(&auth))
        .await
        .unwrap();
    println!("PASS SCADA participation");
    let bootstrap = scada_host::local_bootstrap().unwrap();
    if enroll {
        let read = hub.issue("i8-scada-read", &["read"]).await;
        bootstrap
            .adopt_manual_key("http://127.0.0.1:8722", read)
            .await
            .unwrap();
    }
    assert_eq!(
        bootstrap.record().unwrap().unwrap().endpoint,
        "http://127.0.0.1:8722"
    );
    let reader = Arc::new(bootstrap.rest_client().unwrap().unwrap());
    let id = reader.fetch_status().await.unwrap().hub_id.unwrap();
    assert!(banto_hub_core::hub_id::is_valid_hub_id(&id));
    core.set_hub_reader(Some(Arc::new(scada_server::RestHubReader::new(Arc::new(
        move || Some(reader.clone()),
    )))));
    core.use_alarm_keys(Arc::new(scada_server::WindowsAlarmKeys))
        .unwrap();
    if enroll {
        let key = alarm
            .issue("i8-scada-ack", &["alarm.read", "alarm.ack"])
            .await;
        core.save_alarm_server(ALARM, None, &key).unwrap();
        core.set_alarm_source(scada_server::AlarmSource::AlarmServer)
            .unwrap();
    }
    let saved = core.alarm_setting().unwrap();
    assert_eq!(saved.server.unwrap().url, ALARM);
    assert_eq!(saved.key_stored, Some(true));
    assert_eq!(saved.alarm_source, scada_server::AlarmSource::AlarmServer);
    println!("PASS stored keys");
    if mode != "verify" {
        publish_once(&c, pw, &id, None, None).await;
    }
    let done = tokio::time::timeout(Duration::from_secs(65), test(&core, pw, &id)).await;
    core.stop();
    done.unwrap();
}
#[tokio::main]
async fn main() {
    // Never print exception payloads, HTTP bodies, credentials or tokens.
    std::panic::set_hook(Box::new(|p| {
        println!("FAIL line {}", p.location().map_or(0, |l| l.line()))
    }));
    run().await;
}
