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
