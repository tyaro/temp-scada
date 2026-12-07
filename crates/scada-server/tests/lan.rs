//! The LAN route (S9b-4a, design §3-5, §5.1): the listener is off unless
//! enabled, serves HTTPS and WSS with the server's self-signed certificate,
//! and a terminal sends nothing (no enrollment code, no terminal key, no
//! subscription, no tag request) to a server whose certificate is not the
//! pinned one, nor to a plain HTTP server on another computer.

mod support;

use std::fs;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use scada_server::{
    CertificateFingerprint, CheckWrite, EnrollmentCode, ErrorCode, EventStream, HttpClient,
    LanListen, LanListener, ServerClient, ServerCore, ServerError, SharedTarget, TerminalKey,
    DEFAULT_LAN_PORT, LAN_CERTIFICATE_FILE, LAN_LISTEN_FILE,
};
use support::{serve_lan, TempProfile};
use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;

fn refused<T>(result: Result<T, ServerError>, what: &str) -> ServerError {
    match result {
        Ok(_) => panic!("{what}: expected an error"),
        Err(error) => error,
    }
}

fn check() -> CheckWrite {
    CheckWrite {
        project_id: "p".into(),
        equipment_id: "e".into(),
        target: "t".into(),
    }
}

/// Every call a terminal can make, each expected to fail with `code`.
async fn every_call_fails(client: &HttpClient, code: ErrorCode) {
    let enrollment = EnrollmentCode::new("ABCD-EFGH-JKLM");
    let error = refused(client.register(&enrollment, "b").await, "register");
    assert_eq!(error.code, code, "register");
    let error = refused(client.status().await, "status");
    assert_eq!(error.code, code, "status");
    let error = refused(client.subscribe().await, "subscribe");
    assert_eq!(error.code, code, "subscribe");
    let error = refused(client.tags().await, "tags");
    assert_eq!(error.code, code, "tags");
    let error = refused(client.check_write(&check()).await, "check_write");
    assert_eq!(error.code, code, "check_write");
    let error = refused(client.tag_history(10).await, "tag_history");
    assert_eq!(error.code, code, "tag_history");
}

fn some_key() -> TerminalKey {
    TerminalKey::new("k".repeat(43))
}

#[tokio::test]
async fn the_lan_listener_is_off_until_enabled() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();

    assert_eq!(core.lan_listen().unwrap(), LanListen::default());
    assert!(!LanListen::default().enabled);
    assert_eq!(LanListen::default().port, DEFAULT_LAN_PORT);
    assert_eq!(core.lan_certificate_fingerprint().unwrap(), None);
    let error = refused(LanListener::bind(&core).await, "bind while off");
    assert_eq!(error.code, ErrorCode::InvalidSetting);
    // Nothing is made for a listener that is off.
    assert!(!profile.path().join(LAN_CERTIFICATE_FILE).exists());
    assert!(core.status().unwrap().listen.is_empty());
}

#[tokio::test]
async fn the_setting_and_the_certificate_survive_a_restart() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let setting = LanListen {
        enabled: true,
        address: "0.0.0.0".parse().unwrap(),
        port: 18740,
    };
    let fingerprint = core.set_lan_listen(setting).unwrap().expect("fingerprint");
    assert_eq!(
        core.lan_certificate_fingerprint().unwrap(),
        Some(fingerprint)
    );
    core.stop();

    let core = ServerCore::start(profile.config()).unwrap();
    assert_eq!(core.lan_listen().unwrap(), setting);
    assert_eq!(
        core.lan_certificate_fingerprint().unwrap(),
        Some(fingerprint)
    );
    // Turning it off keeps the certificate for the next time.
    let off = LanListen {
        enabled: false,
        ..setting
    };
    assert_eq!(core.set_lan_listen(off).unwrap(), None);
    assert_eq!(core.lan_listen().unwrap(), off);
    assert_eq!(
        core.lan_certificate_fingerprint().unwrap(),
        Some(fingerprint)
    );
    assert_eq!(core.set_lan_listen(setting).unwrap(), Some(fingerprint));
}

#[tokio::test]
async fn files_that_cannot_be_read_are_left_untouched() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    fs::write(profile.path().join(LAN_LISTEN_FILE), b"{").unwrap();
    fs::write(profile.path().join(LAN_CERTIFICATE_FILE), b"{").unwrap();

    let error = refused(core.lan_listen(), "lan_listen");
    assert_eq!(error.code, ErrorCode::ProfileCorrupt);
    let error = refused(core.lan_certificate_fingerprint(), "fingerprint");
    assert_eq!(error.code, ErrorCode::ProfileCorrupt);
    let error = refused(
        core.set_lan_listen(LanListen {
            enabled: true,
            ..LanListen::default()
        }),
        "enable",
    );
    assert_eq!(error.code, ErrorCode::ProfileCorrupt);
    assert_eq!(
        fs::read(profile.path().join(LAN_CERTIFICATE_FILE)).unwrap(),
        b"{"
    );

    // Making a new certificate is the explicit way out.
    let fingerprint = core.regenerate_lan_certificate().unwrap();
    assert_eq!(
        core.lan_certificate_fingerprint().unwrap(),
        Some(fingerprint)
    );
}

#[tokio::test]
async fn the_lan_url_is_https_in_the_status_while_bound() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (listener, target) = serve_lan(&core).await;
    assert!(
        target.url.starts_with("https://127.0.0.1:"),
        "{}",
        target.url
    );
    assert_eq!(core.status().unwrap().listen, vec![target.url.clone()]);

    // On the LAN the status is for registered terminals only; the identity
    // the registration checks first needs no key (#496 owner).
    let client = HttpClient::new(&target).unwrap();
    let error = refused(client.status().await, "status without a key");
    assert_eq!(error.code, ErrorCode::UnknownTerminal);
    let code = core.issue_enrollment_code().unwrap();
    let key = client.register(&code, "b").await.unwrap().terminal_key;
    let status = client
        .with_key(key)
        .status()
        .await
        .expect("status over TLS with the key");
    assert_eq!(status.listen, vec![target.url.clone()]);

    drop(listener);
    assert!(core.status().unwrap().listen.is_empty());
}

#[tokio::test]
async fn a_wrong_fingerprint_sends_neither_code_nor_key() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (_listener, target) = serve_lan(&core).await;
    let wrong = SharedTarget {
        certificate_fingerprint: Some(CertificateFingerprint::of(b"another certificate")),
        ..target.clone()
    };
    let client = HttpClient::new(&wrong).unwrap();

    let code = core.issue_enrollment_code().unwrap();
    let error = refused(client.register(&code, "b").await, "register");
    assert_eq!(error.code, ErrorCode::CertificateMismatch);
    assert!(
        error.message.contains("nothing was sent"),
        "{}",
        error.message
    );
    every_call_fails(
        &client.clone().with_key(some_key()),
        ErrorCode::CertificateMismatch,
    )
    .await;

    // The server saw no registration: the code is still unused and no
    // terminal exists.
    assert!(core.terminals().unwrap().is_empty());
    let right = HttpClient::new(&target).unwrap();
    right
        .register(&code, "b")
        .await
        .expect("the code is unused");
}

/// The decrypted bytes a fake TLS server received, over all connections.
#[derive(Clone, Default)]
struct Received(Arc<Mutex<Vec<u8>>>);

/// A TLS server with its own self-signed certificate that records what it
/// receives and answers nothing (S9b-4a acceptance: zero requests).
async fn recording_tls_server() -> (String, CertificateFingerprint, Received) {
    let generated = rcgen::generate_simple_self_signed(vec!["other".to_owned()]).unwrap();
    let fingerprint = CertificateFingerprint::of(generated.cert.der());
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(generated.signing_key.serialize_der().into());
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![generated.cert.der().clone()], key)
    .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("https://{}", listener.local_addr().unwrap());
    let received = Received::default();
    let sink = received.clone();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let acceptor = acceptor.clone();
            let sink = sink.clone();
            tokio::spawn(async move {
                let Ok(mut tls) = acceptor.accept(stream).await else {
                    return;
                };
                let mut buf = [0u8; 4096];
                while let Ok(n) = tls.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    sink.0.lock().unwrap().extend_from_slice(&buf[..n]);
                }
            });
        }
    });
    (url, fingerprint, received)
}

#[tokio::test]
async fn a_server_with_another_certificate_receives_no_request() {
    let (url, its_fingerprint, received) = recording_tls_server().await;
    let service_id = scada_server::ServiceId::generate();
    let pinned = |fingerprint| SharedTarget {
        url: url.clone(),
        service_id,
        certificate_fingerprint: Some(fingerprint),
    };

    let client = HttpClient::new(&pinned(CertificateFingerprint::of(b"the real server")))
        .unwrap()
        .with_key(some_key());
    every_call_fails(&client, ErrorCode::CertificateMismatch).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        received.0.lock().unwrap().is_empty(),
        "the server received {:?}",
        String::from_utf8_lossy(&received.0.lock().unwrap())
    );

    // The control: pinned to this server's own certificate, the request
    // does arrive (and times out unanswered).
    let control = HttpClient::new(&pinned(its_fingerprint))
        .unwrap()
        .with_timeout(Duration::from_millis(500));
    let error = refused(control.status().await, "control");
    assert_eq!(error.code, ErrorCode::Unreachable);
    let seen = String::from_utf8_lossy(&received.0.lock().unwrap()).into_owned();
    assert!(seen.starts_with("GET /api/v1/identity"), "{seen}");
}

#[tokio::test]
async fn a_plain_http_server_receives_no_code_or_key() {
    // A plain server where the terminal expects TLS: the handshake fails on
    // its first answer, and only the TLS client hello was written.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let received = Received::default();
    let sink = received.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let sink = sink.clone();
            tokio::spawn(async move {
                use tokio::io::AsyncWriteExt;
                let mut buf = [0u8; 4096];
                if let Ok(n) = stream.read(&mut buf).await {
                    sink.0.lock().unwrap().extend_from_slice(&buf[..n]);
                }
                let _ = stream
                    .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}")
                    .await;
            });
        }
    });
    let client = HttpClient::new(&SharedTarget {
        url: format!("https://{addr}"),
        service_id: scada_server::ServiceId::generate(),
        certificate_fingerprint: Some(CertificateFingerprint::of(b"the real server")),
    })
    .unwrap()
    .with_key(some_key())
    .with_timeout(Duration::from_secs(2));
    every_call_fails(&client, ErrorCode::Unreachable).await;
    let seen = received.0.lock().unwrap().clone();
    assert!(!seen.is_empty(), "the client connected");
    for secret in [&b"Bearer"[..], b"ABCD-EFGH-JKLM", b"kkkkkkkk", b"HTTP/1.1"] {
        assert!(
            !seen.windows(secret.len()).any(|w| w == secret),
            "the plain server received {:?}",
            String::from_utf8_lossy(secret)
        );
    }

    // Plain HTTP to another computer is refused before any connection.
    let error = refused(
        HttpClient::new(&SharedTarget {
            url: "http://192.0.2.10:8740".into(),
            service_id: scada_server::ServiceId::generate(),
            certificate_fingerprint: None,
        }),
        "plain http to another computer",
    );
    assert_eq!(error.code, ErrorCode::InvalidSetting);
}

#[tokio::test]
async fn a_new_certificate_cuts_the_lan_and_needs_the_new_fingerprint() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (_listener, target) = serve_lan(&core).await;
    let client = HttpClient::new(&target).unwrap();
    let code = core.issue_enrollment_code().unwrap();
    let key = client.register(&code, "b").await.unwrap().terminal_key;
    let client = client.with_key(key.clone());
    let mut events = client.subscribe().await.expect("subscribe");
    events
        .next_event()
        .await
        .expect("snapshot")
        .expect("snapshot");

    let old = target.certificate_fingerprint.unwrap();
    let new = core.regenerate_lan_certificate().unwrap();
    assert_ne!(new, old);
    assert_eq!(core.lan_certificate_fingerprint().unwrap(), Some(new));

    // The open subscription ends: it was made with the old certificate.
    let ended = tokio::time::timeout(Duration::from_secs(5), events.next_event())
        .await
        .expect("the subscription ends");
    assert!(
        !matches!(ended, Ok(Some(_))),
        "an event after the new certificate"
    );
    // The old fingerprint is refused; nothing is sent until it is replaced.
    every_call_fails(&client, ErrorCode::CertificateMismatch).await;

    let renewed = HttpClient::new(&SharedTarget {
        certificate_fingerprint: Some(new),
        ..target
    })
    .unwrap()
    .with_key(key);
    renewed.tags().await.expect("tags with the new fingerprint");
    let mut events = renewed.subscribe().await.expect("subscribe again");
    events
        .next_event()
        .await
        .expect("snapshot")
        .expect("snapshot");
}

#[tokio::test]
async fn dropping_the_lan_listener_ends_its_subscriptions() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (listener, target) = serve_lan(&core).await;
    let client = HttpClient::new(&target).unwrap();
    let code = core.issue_enrollment_code().unwrap();
    let key = client.register(&code, "b").await.unwrap().terminal_key;
    let client = client.with_key(key).with_timeout(Duration::from_secs(2));
    let mut events = client.subscribe().await.expect("subscribe");
    events
        .next_event()
        .await
        .expect("snapshot")
        .expect("snapshot");

    drop(listener);
    let ended = tokio::time::timeout(Duration::from_secs(5), events.next_event())
        .await
        .expect("the subscription ends");
    assert!(!matches!(ended, Ok(Some(_))));
    let error = refused(client.status().await, "status after the drop");
    assert_eq!(error.code, ErrorCode::Unreachable);
}
