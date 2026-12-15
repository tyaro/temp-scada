//! The LAN listener as a browser sees it (design
//! `scada-server-terminal-connection.md` §6): trusted by name through the
//! server's own CA, next to the native terminals' pinned certificate.

mod support;

use std::fs;
use std::sync::Arc;

use rustls::pki_types::ServerName;
use scada_server::{
    BrowserAccess, CertificateFingerprint, ErrorCode, HttpClient, LanListener, ServerClient,
    ServerCore, SharedTarget, BROWSER_CA_FILE,
};
use support::{serve_lan, TempProfile};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;

/// Connects as a browser that has only `access`'s CA installed.
async fn browse(
    listener: &LanListener,
    access: &BrowserAccess,
    name: &str,
) -> std::io::Result<TlsStream<TcpStream>> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(access.ca_certificate.clone().into()).unwrap();
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let address = listener.url().strip_prefix("https://").unwrap();
    let stream = TcpStream::connect(address).await?;
    tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(ServerName::try_from(name.to_owned()).unwrap(), stream)
        .await
}

fn served(stream: &TlsStream<TcpStream>) -> CertificateFingerprint {
    CertificateFingerprint::of(&stream.get_ref().1.peer_certificates().unwrap()[0])
}

/// An unregistered native terminal gets past its pinned certificate: the answer
/// is the server's, not `certificate_mismatch`.
async fn native_pin_holds(target: &SharedTarget) {
    let error = HttpClient::new(target).unwrap().status().await.unwrap_err();
    assert_eq!(error.code, ErrorCode::UnknownTerminal);
}

#[tokio::test]
async fn a_browser_trusts_the_name_and_the_native_pin_stays() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    assert_eq!(core.browser_access().unwrap(), None);
    let (listener, target) = serve_lan(&core).await;
    let access = core.browser_access().unwrap().expect("a browser CA");
    let pin = target.certificate_fingerprint.unwrap();

    let mut stream = browse(&listener, &access, &access.host).await.unwrap();
    assert_ne!(served(&stream), pin);
    stream
        .write_all(
            format!(
                "GET /browser HTTP/1.1\r\nhost: {}\r\nconnection: close\r\n\r\n",
                access.host
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    let mut head = [0u8; 12];
    stream.read_exact(&mut head).await.unwrap();
    assert_eq!(&head, b"HTTP/1.1 200");

    // Neither the address nor another name is trusted.
    assert!(browse(&listener, &access, "127.0.0.1").await.is_err());
    assert!(browse(&listener, &access, "scada-server.local")
        .await
        .is_err());
    // The native terminal still sees the certificate it pinned.
    native_pin_holds(&target).await;
    drop(listener);
    drop(core);

    // The same CA after a restart: nothing to install again.
    let core = ServerCore::start(profile.config()).unwrap();
    assert_eq!(core.browser_access().unwrap(), Some(access.clone()));
    let (listener, again) = serve_lan(&core).await;
    assert_eq!(again.certificate_fingerprint, Some(pin));
    browse(&listener, &access, &access.host).await.unwrap();
}

#[tokio::test]
async fn two_servers_are_not_mistaken_for_each_other() {
    let (a, b) = (TempProfile::new(), TempProfile::new());
    let a = ServerCore::start(a.config()).unwrap();
    let b = ServerCore::start(b.config()).unwrap();
    let (to_a, _) = serve_lan(&a).await;
    let (to_b, _) = serve_lan(&b).await;
    let of_a = a.browser_access().unwrap().unwrap();
    let of_b = b.browser_access().unwrap().unwrap();
    assert_ne!(of_a.host, of_b.host);

    browse(&to_a, &of_a, &of_a.host).await.unwrap();
    browse(&to_b, &of_b, &of_b.host).await.unwrap();
    // A's name leading to B (a stale address), and A's CA used for B.
    assert!(browse(&to_b, &of_a, &of_a.host).await.is_err());
    assert!(browse(&to_b, &of_a, &of_b.host).await.is_err());
}

#[tokio::test]
async fn an_unusable_ca_leaves_the_native_terminals_served_until_it_is_replaced() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    fs::create_dir_all(profile.path()).unwrap();
    let path = profile.path().join(BROWSER_CA_FILE);
    fs::write(&path, "{").unwrap();
    let (listener, target) = serve_lan(&core).await;

    native_pin_holds(&target).await;
    let error = core.browser_access().unwrap_err();
    assert_eq!(error.code, ErrorCode::ProfileCorrupt);
    assert_eq!(fs::read_to_string(&path).unwrap(), "{");

    let first = core.regenerate_browser_ca().unwrap();
    assert_eq!(core.browser_access().unwrap(), Some(first.clone()));
    let mut open = browse(&listener, &first, &first.host).await.unwrap();

    // A replaced CA cuts what was open, and the old one is of no use.
    let second = core.regenerate_browser_ca().unwrap();
    assert_eq!(second.host, first.host);
    assert_ne!(second.ca_fingerprint, first.ca_fingerprint);
    let mut byte = [0u8; 1];
    let read = tokio::time::timeout(std::time::Duration::from_secs(5), open.read(&mut byte));
    assert!(!matches!(read.await.expect("the connection is cut"), Ok(1)));
    assert!(browse(&listener, &first, &first.host).await.is_err());
    browse(&listener, &second, &second.host).await.unwrap();
    // The native terminals keep their pin.
    native_pin_holds(&target).await;
}
