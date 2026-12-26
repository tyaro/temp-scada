//! The pairing routes over HTTP (段階 3 A1, design §5.4.3): loopback (plain,
//! fingerprint 0) and the LAN (TLS, the certificate's fingerprint, the TCP
//! peer), with the token checked on every route after the request.

use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;

use reqwest::{Client, StatusCode};
use serde_json::{json, Value};

use super::{
    format_pairing_number, pairing_commitment, pairing_number, PairingStarted, PairingState,
    PairingStatus, LOOPBACK_FINGERPRINT,
};
use crate::error::{ErrorBody, ErrorCode};
use crate::lan::LanListen;
use crate::listen::LanListener;
use crate::tls::pinned_client_config;
use crate::{http, ServerConfig, ServerCore};

struct Profile(PathBuf);

impl Profile {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!(
            "scada-server-pairing-http-{}",
            uuid::Uuid::now_v7()
        )))
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn serve_loopback(core: &ServerCore) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let router = http::router(core);
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    url
}

async fn serve_lan(core: &ServerCore) -> (LanListener, Client, [u8; 32]) {
    let fingerprint = core
        .set_lan_listen(LanListen {
            enabled: true,
            address: Ipv4Addr::LOCALHOST.into(),
            port: 0,
        })
        .unwrap()
        .unwrap();
    let listener = LanListener::bind(core).await.unwrap();
    let tls = pinned_client_config(fingerprint).unwrap();
    let client = Client::builder()
        .no_proxy()
        .tls_backend_preconfigured(rustls::ClientConfig::clone(&tls))
        .build()
        .unwrap();
    (listener, client, *fingerprint.as_bytes())
}

fn plain() -> Client {
    Client::builder().no_proxy().build().unwrap()
}

const NONCE: [u8; 32] = [0x5a; 32];

async fn start(client: &Client, base: &str, fingerprint: &[u8; 32]) -> PairingStarted {
    let response = client
        .post(format!("{base}{}", http::PAIRINGS_PATH))
        .json(&json!({
            "proto": 1,
            "terminalName": "panel-1",
            "commitment": crate::terminals::hex(&pairing_commitment(fingerprint, &NONCE)),
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    response.json().await.unwrap()
}

/// A request to a pairing route with `token` (none: no header).
async fn call(
    client: &Client,
    base: &str,
    started: &PairingStarted,
    step: &str,
    token: Option<&str>,
) -> (StatusCode, Value) {
    let url = format!("{base}{}/{}{step}", http::PAIRINGS_PATH, started.pairing_id);
    let mut request = if step.is_empty() {
        client.get(url)
    } else {
        client.post(url)
    };
    if step == "/reveal" {
        request = request.json(&json!({ "terminalNonce": crate::terminals::hex(&NONCE) }));
    }
    if let Some(token) = token {
        request = request.header("Authorization", format!("Pairing {token}"));
    }
    let response = request.send().await.unwrap();
    (response.status(), response.json().await.unwrap())
}

fn error_code(body: Value) -> ErrorCode {
    serde_json::from_value::<ErrorBody>(body)
        .unwrap()
        .error
        .code
}

fn status(body: Value) -> PairingStatus {
    serde_json::from_value(body).unwrap()
}

/// Without the token or with another one, no route of the pairing answers.
async fn the_token_is_required(client: &Client, base: &str, started: &PairingStarted) {
    let wrong = "0".repeat(64);
    for step in ["", "/reveal", "/confirm", "/cancel"] {
        for token in [None, Some(wrong.as_str()), Some("")] {
            let (code, body) = call(client, base, started, step, token).await;
            assert_eq!(code, StatusCode::NOT_FOUND, "{step} {token:?}");
            assert_eq!(error_code(body), ErrorCode::PairingUnknown, "{step}");
        }
    }
    let other = client
        .get(format!("{base}{}/not-a-uuid", http::PAIRINGS_PATH))
        .header(
            "Authorization",
            format!("Pairing {}", started.pairing_token.as_str()),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(other.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_loopback_pairing_registers_with_fingerprint_zero() {
    let profile = Profile::new();
    let core = ServerCore::start(ServerConfig::new(&profile.0)).unwrap();
    let base = serve_loopback(&core).await;
    let client = plain();
    let started = start(&client, &base, &LOOPBACK_FINGERPRINT).await;
    assert_eq!(started.service_id, core.service_id());
    assert_eq!(started.expires_in_secs, 120);
    assert!(!started.server_name.is_empty());
    the_token_is_required(&client, &base, &started).await;
    let token = Some(started.pairing_token.as_str());

    let (code, body) = call(&client, &base, &started, "/reveal", token).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(status(body).state, PairingState::AwaitingApproval);
    let shown = core.pairings().unwrap();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].peer, IpAddr::V4(Ipv4Addr::LOCALHOST));
    assert_eq!(
        shown[0].number,
        format_pairing_number(pairing_number(
            &LOOPBACK_FINGERPRINT,
            core.service_id(),
            started.pairing_id,
            "panel-1",
            &NONCE,
            &started.server_nonce.0,
        ))
    );

    let changes = core.pairing_changes();
    let (_, body) = call(&client, &base, &started, "/confirm", token).await;
    let half = status(body);
    assert!(half.terminal_confirmed);
    assert_eq!(half.terminal_key, None);
    core.approve_pairing(started.pairing_id).unwrap();
    assert!(changes.has_changed().unwrap());

    let (_, body) = call(&client, &base, &started, "", token).await;
    let done = status(body);
    assert_eq!(done.state, PairingState::Registered);
    let key = done.terminal_key.unwrap();
    let tagout = client
        .get(format!("{base}{}", http::TAGOUT_PATH))
        .bearer_auth(key.as_str())
        .send()
        .await
        .unwrap();
    assert_eq!(tagout.status(), StatusCode::OK);
    assert_eq!(core.terminals().unwrap()[0].id, done.terminal_id.unwrap());
    assert!(profile.0.join(crate::TERMINAL_LOG_DB).exists());
}

#[tokio::test]
async fn a_lan_pairing_binds_the_certificate_and_the_peer() {
    let profile = Profile::new();
    let core = ServerCore::start(ServerConfig::new(&profile.0)).unwrap();
    let (listener, client, fingerprint) = serve_lan(&core).await;
    let base = listener.url().to_owned();

    // A commitment to fingerprint 0 (the loopback one) does not match the
    // LAN certificate.
    let wrong = start(&client, &base, &LOOPBACK_FINGERPRINT).await;
    let token = Some(wrong.pairing_token.as_str());
    let (_, body) = call(&client, &base, &wrong, "/reveal", token).await;
    assert_eq!(status(body).state, PairingState::Mismatch);
    let (code, body) = call(&client, &base, &wrong, "/confirm", token).await;
    assert_eq!(code, StatusCode::CONFLICT);
    assert_eq!(error_code(body), ErrorCode::PairingMismatch);

    let started = start(&client, &base, &fingerprint).await;
    the_token_is_required(&client, &base, &started).await;
    let token = Some(started.pairing_token.as_str());
    let (_, body) = call(&client, &base, &started, "/reveal", token).await;
    assert_eq!(status(body).state, PairingState::AwaitingApproval);
    let shown = core.pairings().unwrap();
    assert_eq!(shown.len(), 1);
    // The TCP peer (the test connects from this computer).
    assert_eq!(shown[0].peer, IpAddr::V4(Ipv4Addr::LOCALHOST));
    assert_eq!(
        shown[0].number,
        format_pairing_number(pairing_number(
            &fingerprint,
            core.service_id(),
            started.pairing_id,
            "panel-1",
            &NONCE,
            &started.server_nonce.0,
        ))
    );

    core.refuse_pairing(started.pairing_id).unwrap();
    let (_, body) = call(&client, &base, &started, "", token).await;
    let refused = status(body);
    assert_eq!(refused.state, PairingState::Refused);
    assert_eq!(refused.terminal_key, None);
    let (code, body) = call(&client, &base, &started, "/confirm", token).await;
    assert_eq!(code, StatusCode::CONFLICT);
    assert_eq!(error_code(body), ErrorCode::PairingRefused);
    assert!(core.terminals().unwrap().is_empty());

    // Two ended unregistered: a third locks this address out.
    let third = start(&client, &base, &fingerprint).await;
    let (_, body) = call(
        &client,
        &base,
        &third,
        "/cancel",
        Some(third.pairing_token.as_str()),
    )
    .await;
    assert_eq!(status(body).state, PairingState::Cancelled);
    let locked = client
        .post(format!("{base}{}", http::PAIRINGS_PATH))
        .json(&json!({
            "proto": 1,
            "terminalName": "panel-1",
            "commitment": crate::terminals::hex(&pairing_commitment(&fingerprint, &NONCE)),
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(locked.status(), StatusCode::TOO_MANY_REQUESTS);
    let body: ErrorBody = locked.json().await.unwrap();
    assert_eq!(body.error.code, ErrorCode::PairingLocked);
    // 5 minutes from the third end, counted on the real clock here.
    let left = body.error.retry_after_secs.unwrap();
    assert!((290..=300).contains(&left), "{left}");
}

#[tokio::test]
async fn the_servers_terminal_acts_on_known_pairings_only() {
    let profile = Profile::new();
    let core = ServerCore::start(ServerConfig::new(&profile.0)).unwrap();
    let unknown = crate::ids::PairingId::generate();
    assert_eq!(
        core.approve_pairing(unknown).unwrap_err().code,
        ErrorCode::PairingUnknown
    );
    assert_eq!(
        core.refuse_pairing(unknown).unwrap_err().code,
        ErrorCode::PairingUnknown
    );
    // A bad request body is `invalid_request`.
    let base = serve_loopback(&core).await;
    let response = plain()
        .post(format!("{base}{}", http::PAIRINGS_PATH))
        .json(&json!({ "proto": 1, "terminalName": "x", "commitment": "00" }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    core.stop();
}

/// 段階 3 A3 (design §5.4.6): outside commissioning the server's terminal
/// neither approves nor refuses (`auth_unavailable`, until authentication
/// resumes), and the pairing waits as it was.
#[tokio::test]
async fn the_operational_phase_neither_approves_nor_refuses() {
    let profile = Profile::new();
    let core = ServerCore::start(ServerConfig::new(&profile.0)).unwrap();
    let base = serve_loopback(&core).await;
    let client = plain();
    let started = start(&client, &base, &LOOPBACK_FINGERPRINT).await;
    let token = Some(started.pairing_token.as_str());
    let (code, _) = call(&client, &base, &started, "/reveal", token).await;
    assert_eq!(code, StatusCode::OK);
    let before = core.pairings().unwrap();

    crate::core::OPERATIONAL_FOR_TESTS.with(|phase| phase.set(true));
    let approve = core.approve_pairing(started.pairing_id).unwrap_err();
    let refuse = core.refuse_pairing(started.pairing_id).unwrap_err();
    crate::core::OPERATIONAL_FOR_TESTS.with(|phase| phase.set(false));
    assert_eq!(approve.code, ErrorCode::AuthUnavailable);
    assert_eq!(refuse.code, ErrorCode::AuthUnavailable);
    let after = core.pairings().unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].state, PairingState::AwaitingApproval);
    assert_eq!(after[0].pairing_id, before[0].pairing_id);
    core.approve_pairing(started.pairing_id).unwrap();
    assert_eq!(core.pairings().unwrap()[0].state, PairingState::Approved);
    core.stop();
}
fn credential(res: &reqwest::Response, name: &str) -> String {
    let cookie = res
        .headers()
        .get_all("set-cookie")
        .iter()
        .map(|v| v.to_str().unwrap())
        .find(|s| s.starts_with(name))
        .unwrap();
    assert!(cookie.contains("Path=/; HttpOnly; Secure; SameSite=Strict"));
    assert_eq!(res.headers()["cache-control"], "no-store");
    cookie.split(';').next().unwrap().to_string()
}

#[tokio::test]
async fn browser_pairing_is_tls_only_and_sessions_are_not_desktop_keys() {
    let profile = Profile::new();
    let core = ServerCore::start(ServerConfig::new(&profile.0)).unwrap();
    let local = serve_loopback(&core).await;
    assert_eq!(
        plain()
            .get(format!("{local}/browser"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let (listener, client, _) = serve_lan(&core).await;
    let base = listener.url();
    let api = format!("{base}/api/v1/browser");
    let call = |body: Value, cookie: &str| {
        client
            .post(&api)
            .header("origin", base)
            .header("sec-fetch-site", "same-origin")
            .header("cookie", cookie)
            .json(&body)
    };
    let start = json!({"action":"start","name":"Panel"});
    assert_eq!(
        client
            .post(&api)
            .json(&start)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .post(&api)
            .header("origin", "https://other.invalid")
            .header("sec-fetch-site", "same-origin")
            .json(&start)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert!(core.pairings().unwrap().is_empty());
    let response = call(start, "").send().await.unwrap();
    let pair = credential(&response, "__Host-scada-pair=");
    let body = response.json::<Value>().await.unwrap();
    let pending = core.pairings().unwrap().pop().unwrap();
    assert_eq!(pending.terminal_name, "[Web] Panel");
    assert_eq!(body["number"], pending.number);
    assert!(body.get("pairingToken").is_none());
    assert_eq!(
        call(json!({"action":"confirm","number":"wrong"}), &pair)
            .send()
            .await
            .unwrap()
            .status(),
        409
    );
    let confirm = json!({"action":"confirm","number":pending.number});
    assert_eq!(
        call(confirm.clone(), "").send().await.unwrap().status(),
        401
    );
    assert_eq!(
        call(confirm, &pair)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()["confirmed"],
        true
    );
    assert!(core.terminals().unwrap().is_empty());
    core.approve_pairing(pending.pairing_id).unwrap();
    let poll = json!({"action":"poll"});
    let res = call(poll.clone(), &pair).send().await.unwrap();
    let device = credential(&res, "__Host-scada-device=");
    let body = res.json::<Value>().await.unwrap();
    assert_eq!(body["state"], "registered");
    assert!(body.get("terminalKey").is_none());
    assert_eq!(call(poll, &pair).send().await.unwrap().status(), 401);
    let open = json!({"action":"open"});
    let status = json!({"action":"status"});
    let res = call(open.clone(), &device).send().await.unwrap();
    let session = credential(&res, "__Host-scada-session=");
    assert_eq!(res.json::<Value>().await.unwrap()["mode"], "loginRequired");
    for c in [&device, &session] {
        assert_eq!(call(status.clone(), c).send().await.unwrap().status(), 401);
        assert_eq!(
            client
                .get(format!("{base}{}", http::STATUS_PATH))
                .bearer_auth(c.split_once('=').unwrap().1)
                .send()
                .await
                .unwrap()
                .status(),
            401
        );
    }
    let both = format!("{device}; {session}");
    assert!(core.install_browser_view(b"runtime-only".to_vec(), vec![], vec![], || None));
    let subscribe = json!({"action":"subscribe"});
    assert_eq!(
        call(subscribe.clone(), &both)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let project = json!({"action":"project"});
    assert_eq!(
        call(project.clone(), &both).send().await.unwrap().status(),
        403
    );
    let response = call(json!({"action":"monitor"}), &both)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert!(
        response.get("display").is_none()
            && response.get("alarmDisplay").is_none()
            && response.get("hasProject").is_none()
    );
    for request in [
        status.clone(),
        json!({"action":"login","username":"a","password":"test"}),
    ] {
        let data = call(request, &both)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert!(data.get("access").is_none() && data.get("overview").is_none());
    }
    for action in ["ack", "write", "silence"] {
        assert_eq!(
            call(json!({"action":action}), &both)
                .send()
                .await
                .unwrap()
                .status(),
            400
        );
    }
    assert_eq!(
        call(status.clone(), &both).send().await.unwrap().status(),
        200
    );
    assert_eq!(
        call(json!({"action":"logout"}), &both)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        call(status.clone(), &both).send().await.unwrap().status(),
        401
    );
    let fresh = credential(
        &call(open.clone(), &device).send().await.unwrap(),
        "__Host-scada-session=",
    );
    core.set_browser_mode(
        core.service_id(),
        crate::BrowserMode::FullOperationWithoutLogin,
    )
    .unwrap();
    assert_eq!(
        call(status.clone(), &format!("{device}; {fresh}"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let res = call(open.clone(), &device).send().await.unwrap();
    let new_session = credential(&res, "__Host-scada-session=");
    let data = res.json::<Value>().await.unwrap();
    assert_eq!(data["mode"], "fullOperationWithoutLogin");
    assert_eq!(data["hasProject"], true);
    assert_eq!(
        call(project.clone(), &format!("{device}; {new_session}"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "runtime-only"
    );
    assert_eq!(
        data["access"],
        json!({"username":null,"operate":true,"ack":true})
    );
    let cookies = format!("{device}; {new_session}");
    use crate::ack_access::{Account, Check, Issuer};
    use std::sync::atomic::{AtomicBool, Ordering};
    struct TestIssuer(AtomicBool);
    impl Issuer for TestIssuer {
        fn runtime_ack_enabled(&self) -> bool {
            self.0.load(Ordering::Relaxed)
        }
        fn login<'a>(&'a self, _: &'a str, _: &'a str) -> Check<'a, std::sync::Arc<dyn Account>> {
            unreachable!("this terminal operates without personal login")
        }
    }
    let issuer = std::sync::Arc::new(TestIssuer(AtomicBool::new(true)));
    core.enable_scada_ack(issuer.clone(), Default::default())
        .unwrap();
    let mut stream = call(subscribe.clone(), &cookies).send().await.unwrap();
    assert_eq!(stream.headers()["content-type"], "text/event-stream");
    let chunk = stream.chunk().await.unwrap().unwrap();
    let text = std::str::from_utf8(&chunk).unwrap().trim();
    let packet: Value = serde_json::from_str(text.strip_prefix("data:").unwrap().trim()).unwrap();
    assert_eq!(packet["binding"], data["binding"]);
    assert_eq!(packet["full"]["overview"], data["overview"]);
    let polled = call(json!({"action":"monitor"}), &cookies)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(
        call(subscribe, &cookies).send().await.unwrap().status(),
        409
    );
    assert_eq!(polled["sample"], packet["sample"]);
    assert_eq!(polled["instanceId"], packet["full"]["instanceId"]);
    assert_eq!(packet["ackAvailable"], true);
    assert!(packet["operationDigest"].is_null());
    assert!(data["overview"].is_object());
    assert!(
        core.install_browser_operations("a".repeat(64), |op, cmd, _| async move {
            assert!(matches!(cmd, crate::BrowserCommand::Write));
            Some(json!(op.record_name()))
        })
    );
    let read_packet = |chunk: &[u8]| -> Value {
        let text = std::str::from_utf8(chunk).unwrap().trim();
        serde_json::from_str(text.strip_prefix("data:").unwrap().trim()).unwrap()
    };
    let changed = read_packet(
        &tokio::time::timeout(std::time::Duration::from_secs(7), stream.chunk())
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
    );
    assert_eq!(changed["sample"], packet["sample"]);
    assert_eq!(changed["operationDigest"], "a".repeat(64));
    issuer.0.store(false, Ordering::Relaxed);
    let changed = read_packet(
        &tokio::time::timeout(std::time::Duration::from_secs(7), stream.chunk())
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
    );
    assert_eq!(changed["sample"], packet["sample"]);
    assert_eq!(changed["ackAvailable"], false);
    let mut write = json!({"action":"operation","binding":"stale","command":"write","request":{}});
    assert_eq!(
        call(write.clone(), &cookies).send().await.unwrap().status(),
        403
    );
    write["binding"] = data["binding"].clone();
    assert_eq!(
        call(write.clone(), &cookies)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        "未ログイン（[Web] Panel）"
    );
    core.set_browser_mode(core.service_id(), crate::BrowserMode::LoginRequired)
        .unwrap();
    assert_eq!(call(write, &cookies).send().await.unwrap().status(), 401);
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(7), stream.chunk())
            .await
            .unwrap()
            .unwrap()
            .is_none()
    );
    core.set_browser_mode(
        core.service_id(),
        crate::BrowserMode::FullOperationWithoutLogin,
    )
    .unwrap();
    assert_eq!(
        call(status.clone(), &format!("{device}; {new_session}"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let new_session = credential(
        &call(open.clone(), &device).send().await.unwrap(),
        "__Host-scada-session=",
    );
    core.revoke_terminal(core.terminals().unwrap()[0].id)
        .unwrap();
    assert_eq!(
        call(status, &format!("{device}; {new_session}"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        call(project, &format!("{device}; {new_session}"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(call(open, &device).send().await.unwrap().status(), 401);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_browser_person_reads_the_alarm_history_and_only_the_own_language() {
    use crate::ack_access::{
        desktop::{Handle, Identity},
        Account, Check, Issuer, Principal,
    };
    use std::sync::Arc;
    /// Issuer `i`, subject = password: two people may show the same name.
    #[derive(Default)]
    struct Live {
        operate: std::sync::atomic::AtomicBool,
        /// How long the Hub takes to answer about the person.
        delay_ms: std::sync::atomic::AtomicU64,
    }
    struct People(Arc<Live>);
    struct Person(String, Arc<Live>);
    impl Account for Person {
        fn desktop(&self) -> Check<'_, Identity> {
            Box::pin(async {
                let delay = self.1.delay_ms.load(std::sync::atomic::Ordering::Relaxed);
                tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                Ok(Identity {
                    issuer: "i".into(),
                    sub: self.0.clone(),
                    username: "same".into(),
                    display_name: "same".into(),
                    role: "viewer".into(),
                    operate: self.1.operate.load(std::sync::atomic::Ordering::Relaxed),
                    alarm_ack: false,
                })
            })
        }
        fn check(&self) -> Check<'_, Principal> {
            unreachable!("no alarm session here")
        }
    }
    impl Issuer for People {
        fn runtime_ack_enabled(&self) -> bool {
            false
        }
        fn login<'a>(&'a self, _: &'a str, sub: &'a str) -> Check<'a, Arc<dyn Account>> {
            Box::pin(
                async move { Ok(Arc::new(Person(sub.into(), self.0.clone())) as Arc<dyn Account>) },
            )
        }
    }
    let profile = Profile::new();
    let core = ServerCore::start(ServerConfig::new(&profile.0)).unwrap();
    let live = Arc::new(Live::default());
    core.enable_scada_ack(Arc::new(People(live.clone())), Default::default())
        .unwrap();
    let (listener, client, _) = serve_lan(&core).await;
    let base = listener.url();
    let send = async |body: Value, cookie: &str| {
        client
            .post(format!("{base}/api/v1/browser"))
            .header("origin", base)
            .header("sec-fetch-site", "same-origin")
            .header("cookie", cookie)
            .json(&body)
            .send()
            .await
            .unwrap()
    };
    let res = send(json!({"action":"start","name":"Panel"}), "").await;
    let pair = credential(&res, "__Host-scada-pair=");
    let pending = core.pairings().unwrap().pop().unwrap();
    send(json!({"action":"confirm","number":pending.number}), &pair).await;
    core.approve_pairing(pending.pairing_id).unwrap();
    let device = credential(
        &send(json!({"action":"poll"}), &pair).await,
        "__Host-scada-device=",
    );
    let open = async || {
        let res = send(json!({"action":"open"}), &device).await;
        format!("{device}; {}", credential(&res, "__Host-scada-session="))
    };
    let login = async |sub: &str| {
        let body = json!({"action":"login","username":"same","password":sub});
        let res = send(body, &open().await).await;
        let cookies = format!("{device}; {}", credential(&res, "__Host-scada-session="));
        let binding = res.json::<Value>().await.unwrap()["binding"].clone();
        (cookies, binding)
    };

    // The alarm history a screen part draws: the login decides, and the
    // answer has the newest rows without who applied the definitions.
    let queries = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = queries.clone();
    type Hold = Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>;
    let hold = Arc::new(std::sync::Mutex::new(Hold::None));
    let holding = hold.clone();
    let upstream = axum::Router::new().route(
        "/api/v1/alarms/history",
        axum::routing::get(move |axum::extract::RawQuery(query): _| async move {
            seen.lock().unwrap().push(query.unwrap_or_default());
            let held = holding.lock().unwrap().take();
            if let Some((held, go)) = held {
                held.notify_one();
                go.notified().await;
            }
            axum::Json(json!({"history_id": "h1", "next_before": null, "events": [
                {"seq": 9, "event_id": "e9", "wall_time_ms": 2, "kind": "occurred",
                 "alarm_id": "a1", "project_id": "p1"},
                {"seq": 8, "event_id": "e8", "wall_time_ms": 1,
                 "kind": "definitionsApplied", "actor": "someone"}
            ]}))
        }),
    );
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", socket.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(socket, upstream).await });
    let connection = core.set_alarm_server(&url, None, "key").unwrap();
    let history = json!({"action":"alarmHistory","binding":"x","connection":connection});
    assert_eq!(send(history.clone(), &open().await).await.status(), 403);
    let (cookies, binding) = login("1").await;
    assert_eq!(send(history, &cookies).await.status(), 403);
    assert!(queries.lock().unwrap().is_empty());
    let history = json!({"action":"alarmHistory","binding":binding,"connection":connection});
    let page = send(history.clone(), &cookies).await;
    assert_eq!(page.status(), 200);
    let page = page.json::<Value>().await.unwrap();
    assert_eq!(page["connectionId"], json!(connection));
    assert_eq!(page["historyId"], "h1");
    assert_eq!(page["events"][0]["kind"], "occurred");
    assert_eq!(page["events"].as_array().unwrap().len(), 2);
    assert!(!page.to_string().contains("someone"));
    assert_eq!(*queries.lock().unwrap(), ["limit=100"]);
    // A part of a table of classes reads the alarm events of the classes only.
    let mut table = history.clone();
    table["labels"] = json!({"class": ["major", "care"]});
    table["missing"] = json!(["class"]);
    assert_eq!(send(table.clone(), &cookies).await.status(), 200);
    assert_eq!(
        queries.lock().unwrap().pop().unwrap(),
        "kind=occurred%2Creoccurred%2Creturned%2Cacked%2CautoAcked%2CunavailableStarted\
         %2CunavailableEnded%2Cended&limit=100&label.class=major&label.class=care\
         &label_missing=class"
    );
    table["labels"] = json!({"no key": ["major"]});
    assert_eq!(send(table, &cookies).await.status(), 400);
    assert_eq!(queries.lock().unwrap().len(), 1);
    // The screen still shows the earlier connection: nothing is read from the
    // new one, although it would answer.
    let changed = async |body: &Value| {
        let res = send(body.clone(), &cookies).await;
        assert_eq!(
            res.json::<ErrorBody>().await.unwrap().error.code,
            ErrorCode::AlarmConnectionChanged
        );
    };
    let other = core.set_alarm_server(&url, None, "key").unwrap();
    changed(&history).await;
    assert_eq!(queries.lock().unwrap().len(), 1);
    // Changed while the page is read.
    let moving = json!({"action":"alarmHistory","binding":binding,"connection":other});
    let (held, go) = (
        Arc::new(tokio::sync::Notify::new()),
        Arc::new(tokio::sync::Notify::new()),
    );
    *hold.lock().unwrap() = Some((held.clone(), go.clone()));
    tokio::join!(changed(&moving), async {
        held.notified().await;
        core.set_alarm_server(&url, None, "key").unwrap();
        go.notify_one();
    });
    core.clear_alarm_server();
    changed(&moving).await;

    // The operation history: the permission to operate is asked again when the
    // record was read, and a write that was done keeps its result.
    assert!(core.install_browser_view(b"{}".to_vec(), Vec::new(), Vec::new(), || Some(json!({}))));
    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (person, count) = (live.clone(), asked.clone());
    assert!(
        core.install_browser_operations("a".repeat(64), move |_, _, input| {
            let (person, count) = (person.clone(), count.clone());
            async move {
                use std::sync::atomic::Ordering::Relaxed;
                count.fetch_add(1, Relaxed);
                match input["then"].as_str() {
                    Some("revoke") => person.operate.store(false, Relaxed),
                    Some("hang") => std::future::pending().await,
                    _ => {}
                }
                Some(json!({"rows": ["r1"]}))
            }
        })
    );
    let run = async |command: &str, then: &str| {
        let body = json!({"action":"operation","binding":binding,"command":command,
            "request":{"then":then}});
        send(body, &cookies).await.status().as_u16()
    };
    use std::sync::atomic::Ordering::Relaxed;
    assert_eq!(run("history", "").await, 403);
    assert_eq!(asked.load(Relaxed), 0);
    live.operate.store(true, Relaxed);
    assert_eq!(run("history", "").await, 200);
    assert_eq!(run("history", "revoke").await, 403);
    assert_eq!(asked.load(Relaxed), 2);
    live.operate.store(true, Relaxed);
    assert_eq!(run("write", "revoke").await, 200);
    // A slow Hub: the refusal still arrives before the page gives up (10 s),
    // and so does a record that does not answer.
    live.operate.store(true, Relaxed);
    live.delay_ms.store(5_000, Relaxed);
    let started = std::time::Instant::now();
    let answers = tokio::join!(run("history", ""), run("history", "hang"));
    assert_eq!(answers, (403, 503));
    assert!(started.elapsed() < std::time::Duration::from_millis(9_500));
    live.delay_ms.store(0, Relaxed);

    // Nobody logged in: no person to keep a language for.
    let anonymous = open().await;
    for body in [
        json!({"action":"language","binding":"x"}),
        json!({"action":"setLanguage","binding":"x","locale":"en"}),
    ] {
        assert_eq!(send(body, &anonymous).await.status(), 403);
    }

    let (first, binding) = login("1").await;
    let read = json!({"action":"language","binding":binding});
    let write = json!({"action":"setLanguage","binding":binding,"locale":"en"});
    let answer = async |body: &Value, cookies: &str| {
        let res = send(body.clone(), cookies).await;
        assert_eq!(res.status(), 200);
        res.json::<Value>().await.unwrap()
    };
    assert_eq!(answer(&read, &first).await, json!({"locale":null}));
    assert_eq!(answer(&write, &first).await, json!({"locale":"en"}));
    assert_eq!(answer(&read, &first).await, json!({"locale":"en"}));
    let unknown = json!({"action":"setLanguage","binding":binding,"locale":"fr"});
    assert_eq!(send(unknown, &first).await.status(), 400);

    // The same name with another subject is another person, and what the
    // earlier page still sends does not reach the new session.
    let (second, second_binding) = login("2").await;
    assert_eq!(send(write.clone(), &first).await.status(), 401);
    assert_eq!(send(write, &second).await.status(), 403);
    let read = json!({"action":"language","binding":second_binding});
    assert_eq!(answer(&read, &second).await, json!({"locale":null}));

    // Back as the first person: kept, and removed on request.
    let (third, binding) = login("1").await;
    let read = json!({"action":"language","binding":binding});
    assert_eq!(answer(&read, &third).await, json!({"locale":"en"}));
    let clear = json!({"action":"setLanguage","binding":binding,"locale":null});
    assert_eq!(answer(&clear, &third).await, json!({"locale":null}));

    // A save held after its session check, while the same person logs in
    // again and chooses another language: the later choice stays.
    let old = json!({"action":"setLanguage","binding":binding,"locale":"en"});
    let (held, go) = crate::person_locale::held::next(&profile.0);
    let (_, (newest, binding)) = tokio::join!(send(old, &third), async {
        held.await.unwrap();
        // Let go by a thread of its own: the new login may block the workers
        // that run the timers until this save ends.
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(1));
            go.send(()).unwrap();
        });
        let (cookies, binding) = login("1").await;
        let ja = json!({"action":"setLanguage","binding":binding,"locale":"ja"});
        assert_eq!(answer(&ja, &cookies).await, json!({"locale":"ja"}));
        (cookies, binding)
    });
    let read = json!({"action":"language","binding":binding});
    assert_eq!(answer(&read, &newest).await, json!({"locale":"ja"}));

    // The same on a desktop terminal, whose login the server keeps too.
    let (id, _) = core
        .shared
        .browser_terminal(device.split_once('=').unwrap().1)
        .unwrap();
    core.shared.connect_terminal(id);
    let access = &core.shared.ack_access;
    let desktop_login = async || {
        let input = serde_json::from_value(json!({"username":"same","password":"1"})).unwrap();
        access.desktop_login(&core.shared, id, input).await.unwrap()
    };
    let language = async |handle: &Handle, change: Value| {
        let input = serde_json::from_value(json!({"handle":handle,"change":change})).unwrap();
        access.desktop_language(&core.shared, id, input).await
    };
    let earlier = desktop_login().await;
    let (held, go) = crate::person_locale::held::next(&profile.0);
    let run = |handle: &Handle, locale: &str| {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(language(handle, json!({ "locale": locale })))
    };
    tokio::task::block_in_place(|| {
        std::thread::scope(|threads| {
            let old = threads.spawn(|| run(&earlier, "en"));
            held.blocking_recv().unwrap();
            let newer = threads.spawn(|| {
                let runtime = tokio::runtime::Runtime::new().unwrap();
                let handle = runtime.block_on(desktop_login());
                assert_eq!(run(&handle, "ja").unwrap(), Some(crate::DisplayLocale::Ja));
            });
            let until = std::time::Instant::now() + std::time::Duration::from_secs(1);
            while !newer.is_finished() && std::time::Instant::now() < until {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            go.send(()).unwrap();
            old.join().unwrap().unwrap();
            newer.join().unwrap();
        })
    });
    let ended = language(&earlier, Value::Null).await.unwrap_err();
    assert_eq!(ended.code, ErrorCode::AlarmSessionExpired);
    assert_eq!(answer(&read, &newest).await, json!({"locale":"ja"}));
    core.stop();
}
