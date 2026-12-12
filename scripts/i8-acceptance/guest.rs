//! One acceptance guest. Run only through the checked PowerShell Direct wrapper.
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
async fn setup(hub: &Api<'_>, pw: &str) {
    assert!(!Path::new(CONF).try_exists().unwrap());
    let list = call(
        "connections",
        hub.c
            .get(format!("{HUB}/api/plc-connections"))
            .bearer_auth(&hub.token),
    )
    .await;
    assert_eq!(list, json!([]));
    let conn = hub
        .post(
            "plc-connections",
            json!({"name":"calc","protocol":"virtual","enabled":true,"settings":{}}),
        )
        .await;
    let group = hub
        .post(
            "collection-groups",
            json!({"name":"I8","enabled":true,"plcConnectionId":conn["id"],"periodMs":1000}),
        )
        .await;
    hub.post("tags",json!({"name":"Trip","collectionGroupId":group["id"],"address":"","dataType":"bit","tagKind":"computed","expression":"true","enabled":true,"writable":false})).await;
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
async fn publish_once(c: &Client, pw: &str, id: &str) {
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
    let url = format!("{HUB}/api/users/{}", user["id"].as_i64().unwrap());
    let update = |token: &str, version: i64, permissions: Value| {
        c.put(&url).bearer_auth(token).json(&json!({
        "role":user["role"],"displayName":user["displayName"],"version":version,"permissions":permissions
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
    let result = std::panic::AssertUnwindSafe(async {
        let alarm = Api::login(c, ALARM, pw).await;
        publish(&alarm, id).await;
    })
    .catch_unwind()
    .await;
    let fresh = Api::login(c, HUB, pw).await;
    let restored = call(
        "restore permissions",
        update(
            &fresh.token,
            granted["version"].as_i64().unwrap(),
            user["permissions"].clone(),
        ),
    )
    .await;
    assert_eq!(restored["permissions"], user["permissions"]);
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
    assert!(matches!(mode.as_str(), "setup" | "ack"));
    assert_ne!(
        std::env::var("COMPUTERNAME").unwrap().to_uppercase(),
        "MSI-A13"
    );
    assert_eq!(std::env::current_dir().unwrap(), Path::new(BUNDLE));
    let _ = tokio_rustls::rustls::crypto::aws_lc_rs::default_provider().install_default();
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
    if mode == "setup" {
        let check =
            keyring::Entry::new("temp-scada-identity", &format!("preflight/{ISS}")).unwrap();
        assert!(matches!(check.get_password(), Err(keyring::Error::NoEntry)));
        setup(&hub, pw).await;
        return;
    }
    let alarm = Api::login(&c, ALARM, pw).await;
    let root = scada_host::local_data_dir().unwrap();
    fs::create_dir(&root).unwrap();
    let auth = scada_host::auth_phase::AuthHost::start(&root)
        .await
        .unwrap();
    let core = ServerCore::start(scada_server::ServerConfig::new(root.join("server"))).unwrap();
    let prepared = preview(core.service_id().to_string());
    let entry = keyring::Entry::new("temp-scada-identity", &field(&prepared, "account")).unwrap();
    assert!(matches!(entry.get_password(), Err(keyring::Error::NoEntry)));
    let secret = hub.register(&aud, "I8 SCADA").await;
    entry.set_password(&secret).unwrap();
    fs::File::create_new(core.profile().dir().join("scada-identity.json"))
        .unwrap()
        .write_all(field(&prepared, "json").as_bytes())
        .unwrap();
    scada_host::shared_identity::install(&core, Some(&auth))
        .await
        .unwrap();
    println!("PASS SCADA participation");
    let read = hub.issue("i8-scada-read", &["read"]).await;
    let status = call(
        "status",
        c.get(format!("{HUB}/api/v1/status")).bearer_auth(&read),
    )
    .await;
    let id = field(&status, "hub_id");
    assert!(banto_hub_core::hub_id::is_valid_hub_id(&id));
    let bootstrap = scada_host::local_bootstrap().unwrap();
    bootstrap
        .adopt_manual_key("http://127.0.0.1:8722", read)
        .await
        .unwrap();
    let reader = Arc::new(bootstrap.rest_client().unwrap().unwrap());
    core.set_hub_reader(Some(Arc::new(scada_server::RestHubReader::new(Arc::new(
        move || Some(reader.clone()),
    )))));
    core.use_alarm_keys(Arc::new(scada_server::WindowsAlarmKeys))
        .unwrap();
    let key = alarm
        .issue("i8-scada-ack", &["alarm.read", "alarm.ack"])
        .await;
    core.save_alarm_server(ALARM, None, &key).unwrap();
    core.set_alarm_source(scada_server::AlarmSource::AlarmServer)
        .unwrap();
    publish_once(&c, pw, &id).await;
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
