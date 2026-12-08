//! The HTTP route of the server (S9b-3, design §3-6, §3-10, §5): terminal
//! keys, enrollment codes, the `serviceId` check and the loopback-only rule.

mod support;

use std::time::Duration;

use scada_server::{
    http, EnrollmentCode, ErrorCode, EventStream, HttpClient, ServerClient, ServerCore,
    ServerError, ServerEvent, SharedTarget, TerminalKey,
};
use support::{serve, target, TempProfile};

fn refused<T>(result: Result<T, ServerError>, what: &str) -> ServerError {
    match result {
        Ok(_) => panic!("{what}: expected an error"),
        Err(error) => error,
    }
}

async fn registered(core: &ServerCore, url: &str, name: &str) -> HttpClient {
    let client = HttpClient::new(&target(core, url)).unwrap();
    let code = core.issue_enrollment_code().unwrap();
    let response = client.register(&code, name).await.expect("register");
    client.with_key(response.terminal_key)
}

/// Waits until `check` holds (the server counts a connection after the
/// upgrade, on its own task).
async fn eventually(mut check: impl FnMut() -> bool, what: &str) {
    for _ in 0..200 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{what}: not reached");
}

#[tokio::test]
async fn a_terminal_without_a_valid_key_cannot_subscribe() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let url = serve(&core).await;
    let client = HttpClient::new(&target(&core, &url)).unwrap();

    // No key: refused before connecting. Status needs no key (loopback).
    let none = refused(client.subscribe().await, "no key");
    assert_eq!(none.code, ErrorCode::UnknownTerminal);
    client.status().await.expect("status without a key");

    let unknown = client.clone().with_key(TerminalKey::new("0".repeat(64)));
    let error = refused(unknown.subscribe().await, "unknown key");
    assert_eq!(error.code, ErrorCode::UnknownTerminal);
    assert!(core.terminals().unwrap().is_empty());
}

/// The identity names the server and nothing else (#496 owner).
#[tokio::test]
async fn the_identity_is_the_service_id_only() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let url = serve(&core).await;
    let body: serde_json::Value = reqwest::get(format!("{url}{}", http::IDENTITY_PATH))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        body,
        serde_json::json!({ "serviceId": core.service_id().to_string() })
    );
}

#[tokio::test]
async fn revoking_a_terminal_ends_its_subscription_and_refuses_its_key() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let url = serve(&core).await;
    let b = registered(&core, &url, "B").await;
    let c = registered(&core, &url, "C").await;

    let mut b_events = b.subscribe().await.expect("B subscribes");
    let mut c_events = c.subscribe().await.expect("C subscribes");
    assert!(matches!(
        b_events.next_event().await.unwrap(),
        Some(ServerEvent::Snapshot { .. })
    ));
    c_events.next_event().await.unwrap();
    let terminals = core.terminals().unwrap();
    let b_id = terminals.iter().find(|t| t.name == "B").unwrap().id;
    eventually(
        || core.terminals().unwrap().iter().all(|t| t.connections == 1),
        "both connected",
    )
    .await;

    core.revoke_terminal(b_id).unwrap();
    let ended = refused(b_events.next_event().await, "revoked subscription");
    assert_eq!(ended.code, ErrorCode::UnknownTerminal);
    let again = refused(b.subscribe().await, "revoked key");
    assert_eq!(again.code, ErrorCode::UnknownTerminal);

    // The other terminal is not affected.
    core.post_notice(Some("x".into())).unwrap();
    assert_eq!(c_events.next_event().await.unwrap().unwrap().seq(), 1);
    eventually(
        || {
            let terminals = core.terminals().unwrap();
            let b = terminals.iter().find(|t| t.id == b_id).unwrap();
            b.connections == 0 && b.revoked_at_ms.is_some()
        },
        "B disconnected and kept as revoked",
    )
    .await;
}

#[tokio::test]
async fn registered_terminals_survive_a_restart() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let url = serve(&core).await;
    let code = core.issue_enrollment_code().unwrap();
    let response = HttpClient::new(&target(&core, &url))
        .unwrap()
        .register(&code, "B")
        .await
        .unwrap();
    core.stop();

    let core = ServerCore::start(profile.config()).unwrap();
    let url = serve(&core).await;
    let client = HttpClient::new(&target(&core, &url))
        .unwrap()
        .with_key(response.terminal_key);
    let mut events = client.subscribe().await.expect("the key is still known");
    events.next_event().await.unwrap();
    let terminals = core.terminals().unwrap();
    assert_eq!(terminals.len(), 1);
    assert_eq!(terminals[0].id, response.terminal_id);
}

#[tokio::test]
async fn a_wrong_service_gets_neither_the_code_nor_the_key() {
    let profile_a = TempProfile::new();
    let profile_b = TempProfile::new();
    let a = ServerCore::start(profile_a.config()).unwrap();
    let b = ServerCore::start(profile_b.config()).unwrap();
    let b_url = serve(&b).await;

    // Configured for A, but B answers at the URL.
    let wrong = HttpClient::new(&SharedTarget {
        url: b_url.clone(),
        service_id: a.service_id(),
        certificate_fingerprint: None,
    })
    .unwrap();
    let code = b.issue_enrollment_code().unwrap();
    let error = refused(wrong.register(&code, "X").await, "register");
    assert_eq!(error.code, ErrorCode::WrongService);
    let error = refused(wrong.status().await, "status");
    assert_eq!(error.code, ErrorCode::WrongService);

    // B's code was not used up, so it was not accepted by B.
    let right = HttpClient::new(&target(&b, &b_url)).unwrap();
    let registered = right.register(&code, "B").await.expect("code still valid");

    // Even with a key B knows, the wrong client does not subscribe.
    let wrong = wrong.with_key(registered.terminal_key);
    let error = refused(wrong.subscribe().await, "subscribe");
    assert_eq!(error.code, ErrorCode::WrongService);
    assert_eq!(b.terminals().unwrap()[0].connections, 0);
}

#[tokio::test]
async fn enrollment_refusals_over_http() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let url = serve(&core).await;
    let client = HttpClient::new(&target(&core, &url)).unwrap();

    // No code issued yet.
    let error = refused(
        client
            .register(&EnrollmentCode::new("AAAA-AAAA-AAAA"), "B")
            .await,
        "no code",
    );
    assert_eq!(error.code, ErrorCode::EnrollmentRefused);

    let code = core.issue_enrollment_code().unwrap();
    let error = refused(client.register(&code, "").await, "empty name");
    assert_eq!(error.code, ErrorCode::InvalidRequest);
    client.register(&code, "B").await.expect("register");
    let error = refused(client.register(&code, "C").await, "used code");
    assert_eq!(error.code, ErrorCode::EnrollmentRefused);

    // A body that is not a register request.
    let response = reqwest::Client::new()
        .post(format!("{url}{}", http::REGISTER_PATH))
        .header("content-type", "application/json")
        .body(r#"{ "code": 1 }"#)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    let body: serde_json::Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "invalid_request");

    core.stop();
    let error = refused(client.status().await, "stopped");
    assert_eq!(error.code, ErrorCode::ServerStopped);
}

#[test]
fn plain_http_to_a_loopback_address_or_pinned_https_to_an_address_is_accepted() {
    let service_id = scada_server::ServiceId::generate();
    let target = |url: &str| SharedTarget {
        url: url.into(),
        service_id,
        certificate_fingerprint: None,
    };
    for url in [
        "http://127.0.0.1:8730",
        "http://127.0.0.2:8730",
        "http://[::1]:8730",
    ] {
        HttpClient::new(&target(url)).unwrap_or_else(|e| panic!("{url}: {e}"));
    }
    for url in [
        "http://localhost:8730",
        "http://192.168.1.10:8730",
        "http://server.local:8730",
        "https://127.0.0.1:8730",
        "ws://127.0.0.1:8730",
        "not a url",
    ] {
        let error = refused(HttpClient::new(&target(url)), url);
        assert_eq!(error.code, ErrorCode::InvalidSetting, "{url}");
    }
    // S9b-4a: https to an address, with the certificate fingerprint.
    let pin = Some(scada_server::CertificateFingerprint::of(b"certificate"));
    let pinned = |url: &str| SharedTarget {
        certificate_fingerprint: pin,
        ..target(url)
    };
    for url in [
        "https://192.168.1.10:8740",
        "https://127.0.0.1:8740",
        "https://[fe80::1]:8740",
    ] {
        HttpClient::new(&pinned(url)).unwrap_or_else(|e| panic!("{url}: {e}"));
    }
    for url in [
        // A name is not checked as an address, pinned or not.
        "https://server.local:8740",
        // A fingerprint does not make plain HTTP safe, nor allowed.
        "http://192.168.1.10:8740",
        "http://127.0.0.1:8740",
    ] {
        let error = refused(HttpClient::new(&pinned(url)), url);
        assert_eq!(error.code, ErrorCode::InvalidSetting, "{url}");
    }
}

/// A redirect is not followed, so the code never reaches an unchecked
/// destination (#485 Codex).
#[tokio::test]
async fn a_redirect_does_not_carry_the_code_elsewhere() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use axum::http::{header, StatusCode};
    use axum::routing::{get, post};
    use axum::Router;

    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let real_url = serve(&core).await;

    // Where a redirect would send the code.
    let hits = Arc::new(AtomicUsize::new(0));
    let sink_hits = Arc::clone(&hits);
    let sink = Router::new().fallback(move || {
        sink_hits.fetch_add(1, Ordering::SeqCst);
        async { StatusCode::OK }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let sink_url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, sink).await;
    });

    // Answers the identity of the real server, then redirects the register.
    let status_url = format!("{real_url}{}", http::IDENTITY_PATH);
    let location = format!("{sink_url}{}", http::REGISTER_PATH);
    let front = Router::new()
        .route(
            http::IDENTITY_PATH,
            get(move || {
                let status_url = status_url.clone();
                async move {
                    let body = reqwest::get(status_url)
                        .await
                        .unwrap()
                        .text()
                        .await
                        .unwrap();
                    ([(header::CONTENT_TYPE, "application/json")], body)
                }
            }),
        )
        .route(
            http::REGISTER_PATH,
            post(move || {
                let location = location.clone();
                async move {
                    (
                        StatusCode::TEMPORARY_REDIRECT,
                        [(header::LOCATION, location)],
                    )
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let front_url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, front).await;
    });

    let client = HttpClient::new(&target(&core, &front_url)).unwrap();
    let code = core.issue_enrollment_code().unwrap();
    refused(client.register(&code, "B").await, "redirected register");
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}

/// A server that accepts but never answers does not hold the client: the
/// status, the registration and the subscription (status answered, the
/// handshake never) end as `unreachable` (#486 owner, Codex).
#[tokio::test]
async fn an_unanswering_server_is_unreachable_within_the_time_limit() {
    use axum::http::header;
    use axum::routing::get;
    use axum::Router;

    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let real_url = serve(&core).await;
    let limit = Duration::from_millis(300);

    // Accepts connections and never answers.
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let silent_url = format!("http://{}", silent.local_addr().unwrap());
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((stream, _)) = silent.accept().await {
            held.push(stream);
        }
    });
    let client = HttpClient::new(&target(&core, &silent_url))
        .unwrap()
        .with_timeout(limit);
    let started = std::time::Instant::now();
    assert_eq!(
        refused(client.status().await, "status").code,
        ErrorCode::Unreachable
    );
    let code = core.issue_enrollment_code().unwrap();
    assert_eq!(
        refused(client.register(&code, "B").await, "register").code,
        ErrorCode::Unreachable
    );
    assert!(started.elapsed() < Duration::from_secs(5));

    // Answers the identity of the real server; the handshake never completes.
    let status_url = format!("{real_url}{}", http::IDENTITY_PATH);
    let front = Router::new()
        .route(
            http::IDENTITY_PATH,
            get(move || {
                let status_url = status_url.clone();
                async move {
                    let body = reqwest::get(status_url)
                        .await
                        .unwrap()
                        .text()
                        .await
                        .unwrap();
                    ([(header::CONTENT_TYPE, "application/json")], body)
                }
            }),
        )
        .route(
            http::EVENTS_PATH,
            get(|| async {
                std::future::pending::<()>().await;
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let front_url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, front).await;
    });
    let client = HttpClient::new(&target(&core, &front_url))
        .unwrap()
        .with_timeout(limit)
        .with_key(TerminalKey::new("0".repeat(64)));
    let started = std::time::Instant::now();
    assert_eq!(
        refused(client.subscribe().await, "subscribe").code,
        ErrorCode::Unreachable
    );
    assert!(started.elapsed() < Duration::from_secs(5));
}

/// A write body without `instanceId`, `hubId` and `hubGeneration` (§7.1 の
/// 7): `invalid_request`, nothing recorded or sent. No compatible default.
#[tokio::test]
async fn a_write_body_without_the_hub_binding_is_invalid_request() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (_hub, _seen) = support::seen(&core, support::HUB_A).await;
    let hub = support::MockHub::accepting();
    core.set_hub_writer(Some(hub.writer()));
    let url = serve(&core).await;
    let client = HttpClient::new(&target(&core, &url)).unwrap();
    let code = core.issue_enrollment_code().unwrap();
    let key = client
        .register(&code, "端末 B")
        .await
        .expect("register")
        .terminal_key;
    let response = reqwest::Client::new()
        .post(format!("{url}{}", http::WRITES_PATH))
        .bearer_auth(key.as_str())
        .json(&serde_json::json!({
            "projectId": "project-1",
            "projectDigest": "sha256:0",
            "equipmentId": "e1",
            "target": "T1",
            "value": 1.5,
            "correlationId": "w-1",
            "user": "山田",
            "hubId": support::HUB_A,
        }))
        .send()
        .await
        .expect("answered");
    assert_eq!(response.status(), reqwest::StatusCode::BAD_REQUEST);
    let body: serde_json::Value = response.json().await.expect("json");
    assert_eq!(body["error"]["code"], "invalid_request", "{body}");
    assert!(hub.calls().is_empty());
    assert!(core.write_records(10).unwrap().is_empty());
}
