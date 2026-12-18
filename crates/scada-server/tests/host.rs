//! host 1 with the HTTP route (S9b-3b): the embedded server listens on
//! loopback, a shared terminal registered by a pairing (段階 3) stays
//! subscribed, reconnects, and stops reconnecting once its key is revoked
//! (#485 owner).

mod support;

use std::sync::Arc;
use std::time::Duration;

use std::net::{IpAddr, Ipv4Addr};

use scada_server::{
    load_connection_setting, save_connection_setting, Caller, CertificateFingerprint,
    ConnectionSetting, EmbeddedHost, ErrorCode, HostPaths, LanApplied, LanListen, LinkState,
    MemoryKeyStore, NoServiceHost, PlaceTag, ServiceId, SharedKeys, TerminalId,
    TerminalServerState, CONNECTION_FILE,
};
use support::TempProfile;
use tokio::sync::watch;

/// A terminal's data directory with its own server profile.
fn paths(dir: &TempProfile) -> HostPaths {
    HostPaths {
        terminal_dir: dir.path().to_path_buf(),
        profile_dir: dir.path().join("server"),
    }
}

async fn server_terminal(dir: &TempProfile) -> EmbeddedHost {
    let mut host = EmbeddedHost::launch(&paths(dir), &NoServiceHost);
    host.start_services(Arc::new(MemoryKeyStore::default()), 0)
        .await;
    host
}

async fn shared_terminal(
    dir: &TempProfile,
    url: &str,
    service_id: ServiceId,
    keys: SharedKeys,
) -> EmbeddedHost {
    pinned_terminal(dir, url, service_id, None, keys).await
}

/// A shared terminal whose setting holds `certificate_fingerprint` (an
/// `https://` URL needs it).
async fn pinned_terminal(
    dir: &TempProfile,
    url: &str,
    service_id: ServiceId,
    certificate_fingerprint: Option<CertificateFingerprint>,
    keys: SharedKeys,
) -> EmbeddedHost {
    std::fs::create_dir_all(dir.path()).unwrap();
    save_connection_setting(
        dir.path(),
        &ConnectionSetting::Shared {
            url: url.into(),
            service_id,
            certificate_fingerprint,
            terminal_id: None,
        },
    )
    .unwrap();
    let mut host = EmbeddedHost::launch(&paths(dir), &NoServiceHost);
    host.start_services(keys, 0).await;
    host
}

/// Registers a terminal named `name` with the server terminal `a` (served
/// at `url`) by a pairing, and keeps its key in `keys` as a shared
/// terminal's setting without `terminalId` names it. Start the shared
/// terminal afterwards: it connects with the kept key.
async fn paired(a: &EmbeddedHost, url: &str, name: &str, keys: &SharedKeys) -> TerminalId {
    let core = a.core().unwrap();
    let registration = support::register(core, url, name).await;
    keys.set(&core.service_id().into(), &registration).unwrap();
    registration.terminal_id
}

async fn wait_for(state: &mut watch::Receiver<LinkState>, wanted: fn(&LinkState) -> bool) {
    tokio::time::timeout(Duration::from_secs(10), state.wait_for(wanted))
        .await
        .expect("the link did not reach the state")
        .expect("the link ended");
}

#[tokio::test]
async fn the_embedded_server_listens_on_loopback_and_reports_it() {
    let a = TempProfile::new();
    let host = server_terminal(&a).await;
    let url = host.listen_url().expect("listening").to_owned();
    assert!(url.starts_with("http://127.0.0.1:"), "{url}");
    let status = host.status().await;
    assert_eq!(status.state, TerminalServerState::Embedded);
    assert_eq!(status.server.unwrap().listen, vec![url]);
    assert!(status.listen_error.is_none());
}

#[tokio::test]
async fn a_taken_port_is_reported_and_the_server_still_serves_this_terminal() {
    let blocker = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = blocker.local_addr().unwrap().port();
    let a = TempProfile::new();
    let mut host = EmbeddedHost::launch(&paths(&a), &NoServiceHost);
    host.start_services(Arc::new(MemoryKeyStore::default()), port)
        .await;
    let status = host.status().await;
    assert_eq!(status.state, TerminalServerState::Embedded);
    assert_eq!(status.listen_error.unwrap().code, ErrorCode::ListenFailed);
    assert!(status.server.unwrap().listen.is_empty());
}

#[tokio::test]
async fn a_shared_terminal_registers_connects_and_stops_after_revocation() {
    let a_dir = TempProfile::new();
    let a = server_terminal(&a_dir).await;
    let url = a.listen_url().unwrap().to_owned();
    let service_id = a.core().unwrap().service_id();

    let b_dir = TempProfile::new();
    let keys: SharedKeys = Arc::new(MemoryKeyStore::default());
    let mut b = shared_terminal(&b_dir, &url, service_id, keys.clone()).await;
    let status = b.status().await;
    assert_eq!(status.state, TerminalServerState::Disconnected);
    assert_eq!(status.reason.as_deref(), Some("not_registered"));

    // Operations of the server's terminal are refused on a shared terminal.
    assert_eq!(b.pairings().unwrap_err().code, ErrorCode::NotEmbedded);

    let id = paired(&a, &url, "B", &keys).await;
    b.stop();
    let mut b = shared_terminal(&b_dir, &url, service_id, keys.clone()).await;
    let mut link = b.link_state().unwrap();
    wait_for(&mut link, |s| *s == LinkState::Connected).await;
    let status = b.status().await;
    assert_eq!(status.state, TerminalServerState::Connected);
    assert_eq!(status.terminal_id, Some(id));
    assert_eq!(status.server.unwrap().service_id, service_id);
    assert_eq!(
        keys.get(&service_id.into()).unwrap().unwrap().terminal_id,
        id
    );
    let terminals = a.terminals().unwrap();
    assert_eq!(terminals[0].name, "B");

    // A restarted shared terminal reconnects with the kept key.
    b.stop();
    let mut b = shared_terminal(&b_dir, &url, service_id, keys.clone()).await;
    let mut link = b.link_state().unwrap();
    wait_for(&mut link, |s| *s == LinkState::Connected).await;

    // Revoked: the subscription ends, the next subscribe is refused (401),
    // and the link stops reconnecting with that key.
    a.revoke_terminal(id).unwrap();
    wait_for(&mut link, |s| *s == LinkState::Revoked).await;
    let status = b.status().await;
    assert_eq!(status.reason.as_deref(), Some("unknown_terminal"));
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(*link.borrow(), LinkState::Revoked);
    assert_eq!(a.terminals().unwrap()[0].connections, 0);

    // Registering again (a new pairing) replaces the key and connects at
    // the next start.
    let new_id = paired(&a, &url, "B", &keys).await;
    assert_ne!(new_id, id);
    b.stop();
    let mut b = shared_terminal(&b_dir, &url, service_id, keys.clone()).await;
    let mut link = b.link_state().unwrap();
    wait_for(&mut link, |s| *s == LinkState::Connected).await;
    assert_eq!(b.status().await.terminal_id, Some(new_id));
    b.stop();
}

#[tokio::test]
async fn a_lost_server_is_retried_and_a_wrong_service_is_not_connected() {
    let a_dir = TempProfile::new();
    let mut a = server_terminal(&a_dir).await;
    let url = a.listen_url().unwrap().to_owned();
    let service_id = a.core().unwrap().service_id();

    let b_dir = TempProfile::new();
    let b_keys: SharedKeys = Arc::new(MemoryKeyStore::default());
    paired(&a, &url, "B", &b_keys).await;
    let mut b = shared_terminal(&b_dir, &url, service_id, b_keys.clone()).await;
    let mut link = b.link_state().unwrap();
    wait_for(&mut link, |s| *s == LinkState::Connected).await;

    // Configured for another service, even with a key this server knows:
    // never connected.
    let c_dir = TempProfile::new();
    let c_service = ServiceId::generate();
    let c_keys: SharedKeys = Arc::new(MemoryKeyStore::default());
    c_keys
        .set(
            &c_service.into(),
            &b_keys.get(&service_id.into()).unwrap().unwrap(),
        )
        .unwrap();
    let mut c = shared_terminal(&c_dir, &url, c_service, c_keys).await;
    let mut c_link = c.link_state().unwrap();
    wait_for(&mut c_link, |s| {
        matches!(s, LinkState::Retrying(e) | LinkState::Failed(e) if e.code == ErrorCode::WrongService)
    })
    .await;
    assert_eq!(
        a.terminals().unwrap()[0].connections,
        1,
        "only B subscribes"
    );

    a.stop();
    wait_for(
        &mut link,
        |s| matches!(s, LinkState::Retrying(e) if e.code == ErrorCode::Unreachable),
    )
    .await;
    let status = b.status().await;
    assert_eq!(status.state, TerminalServerState::Disconnected);
    assert_eq!(status.reason.as_deref(), Some("unreachable"));
    b.stop();
    c.stop();
}

#[tokio::test]
async fn a_shared_url_on_another_computer_waits_for_tls() {
    let b_dir = TempProfile::new();
    std::fs::create_dir_all(b_dir.path()).unwrap();
    let local = ConnectionSetting::Local;
    save_connection_setting(b_dir.path(), &local).unwrap();
    // Refused before it is stored, so the setting in use stays (#497 owner):
    // plain http to another computer, and https to a name.
    let fingerprint = Some(CertificateFingerprint::of(b"x"));
    for (url, pin) in [
        ("http://192.168.1.10:8731", None),
        ("https://scada-a.local:8740", fingerprint),
    ] {
        let refused = save_connection_setting(
            b_dir.path(),
            &ConnectionSetting::Shared {
                url: url.into(),
                service_id: ServiceId::generate(),
                certificate_fingerprint: pin,
                terminal_id: None,
            },
        )
        .unwrap_err();
        assert_eq!(refused.code, ErrorCode::InvalidSetting, "{url}");
        assert_eq!(load_connection_setting(b_dir.path()).unwrap(), local);
    }
    // A file that breaks the rules anyway (edited by hand) is refused by the
    // connection at start, and nothing is sent.
    std::fs::write(
        b_dir.path().join(CONNECTION_FILE),
        format!(
            r#"{{"formatVersion":1,"mode":"shared","url":"http://192.168.1.10:8731","serviceId":"{}"}}"#,
            ServiceId::generate()
        ),
    )
    .unwrap();
    let mut b = EmbeddedHost::launch(&paths(&b_dir), &NoServiceHost);
    b.start_services(Arc::new(MemoryKeyStore::default()), 0)
        .await;
    let status = b.status().await;
    assert_eq!(status.state, TerminalServerState::Disconnected);
    assert_eq!(status.reason.as_deref(), Some("invalid_setting"));
}

async fn changed(changes: &mut watch::Receiver<u64>) {
    tokio::time::timeout(Duration::from_secs(10), changes.changed())
        .await
        .expect("no tag change in time")
        .expect("the changes ended");
}

#[tokio::test]
async fn both_terminals_hear_of_tag_changes_and_not_of_notices() {
    let a_dir = TempProfile::new();
    let a = server_terminal(&a_dir).await;
    let url = a.listen_url().unwrap().to_owned();
    let core = a.core().unwrap();
    let mut a_tags = a.tag_changes().expect("the embedded core's changes");

    let b_dir = TempProfile::new();
    let keys: SharedKeys = Arc::new(MemoryKeyStore::default());
    paired(&a, &url, "B", &keys).await;
    let mut b = shared_terminal(&b_dir, &url, core.service_id(), keys).await;
    let mut b_tags = b.tag_changes().expect("the link's changes");
    // The snapshot of the new subscription is a change for the shared one.
    changed(&mut b_tags).await;

    // A notice is not about the tags.
    core.post_notice(Some("点検".into())).unwrap();
    assert!(!a_tags.has_changed().unwrap());

    core.place_tag(
        &Caller::Embedded,
        &PlaceTag {
            project_id: "project-1".into(),
            project_digest: "sha256:0".into(),
            equipment_id: "e1".into(),
            equipment_code: "P-1".into(),
            targets: vec!["T1".into()],
            reason: "点検中".into(),
        },
        &scada_server::TagUser::unauthenticated(),
    )
    .await
    .unwrap();
    changed(&mut a_tags).await;
    changed(&mut b_tags).await;
    b.stop();
}

#[tokio::test]
async fn a_terminal_without_a_server_has_no_tag_changes() {
    let dir = TempProfile::new();
    std::fs::create_dir_all(dir.path()).unwrap();
    save_connection_setting(
        dir.path(),
        &ConnectionSetting::Shared {
            url: "http://127.0.0.1:1".into(),
            service_id: ServiceId::generate(),
            certificate_fingerprint: None,
            terminal_id: None,
        },
    )
    .unwrap();
    // Not started: no link yet.
    let host = EmbeddedHost::launch(&paths(&dir), &NoServiceHost);
    assert!(host.tag_changes().is_none());
}

/// The LAN listener on loopback with a free port (S9b-4b1 tests).
const LAN_ON: LanListen = LanListen {
    enabled: true,
    address: IpAddr::V4(Ipv4Addr::LOCALHOST),
    port: 0,
};

/// A server's terminal listening on the LAN, and what enabling it did.
async fn lan_server_terminal(dir: &TempProfile) -> (EmbeddedHost, LanApplied) {
    let mut host = server_terminal(dir).await;
    let applied = host.set_lan_listen(LAN_ON).await.expect("enable the LAN");
    (host, applied)
}

fn is_mismatch(state: &LinkState) -> bool {
    matches!(state, LinkState::Retrying(e) if e.code == ErrorCode::CertificateMismatch)
}

/// The LAN listener is enabled at once (no restart), served over TLS, and
/// a shared terminal pinning its certificate registers, subscribes and is
/// listed on the server's terminal (S9b-4b1).
#[tokio::test]
async fn a_pinned_terminal_registers_and_subscribes_over_the_lan() {
    let a_dir = TempProfile::new();
    let (a, applied) = lan_server_terminal(&a_dir).await;
    let lan_url = applied.url.clone().expect("listening on the LAN");
    assert!(lan_url.starts_with("https://127.0.0.1:"), "{lan_url}");
    assert!(applied.listen_error.is_none());
    let fingerprint = applied.certificate_fingerprint.expect("the certificate");
    assert_eq!(a.lan_url(), Some(lan_url.as_str()));

    let status = a.status().await;
    let lan = status.lan.expect("the LAN view of the server's terminal");
    assert!(lan.enabled);
    assert_eq!(lan.url.as_deref(), Some(lan_url.as_str()));
    assert_eq!(lan.certificate_fingerprint, Some(fingerprint));
    assert!(lan.listen_error.is_none());
    assert!(status.server.unwrap().listen.contains(&lan_url));

    let service_id = a.core().unwrap().service_id();
    let b_dir = TempProfile::new();
    let keys: SharedKeys = Arc::new(MemoryKeyStore::default());
    let id = paired(&a, &lan_url, "B", &keys).await;
    let mut b = pinned_terminal(&b_dir, &lan_url, service_id, Some(fingerprint), keys).await;
    // A shared terminal has no LAN of its own to change.
    assert_eq!(
        b.set_lan_listen(LAN_ON).await.unwrap_err().code,
        ErrorCode::NotEmbedded
    );
    assert_eq!(
        b.regenerate_lan_certificate().await.unwrap_err().code,
        ErrorCode::NotEmbedded
    );
    assert!(b.status().await.lan.is_none());

    let mut link = b.link_state().unwrap();
    wait_for(&mut link, |s| *s == LinkState::Connected).await;
    // The LAN's status asks for the key; the link reads it with the key.
    let status = b.status().await;
    assert_eq!(status.state, TerminalServerState::Connected, "{status:?}");
    assert_eq!(status.terminal_id, Some(id));
    assert_eq!(
        status.target.unwrap().certificate_fingerprint,
        Some(fingerprint)
    );
    let terminals = a.terminals().unwrap();
    assert_eq!(terminals.len(), 1);
    assert_eq!(terminals[0].name, "B");
    assert_eq!(terminals[0].connections, 1);
    b.stop();
}

/// A terminal pinning another certificate does not send its key: its
/// reconnecting stays `certificate_mismatch` (not `unreachable`) without
/// reaching the server.
#[tokio::test]
async fn a_terminal_pinning_another_certificate_sends_nothing() {
    let a_dir = TempProfile::new();
    let (a, applied) = lan_server_terminal(&a_dir).await;
    let lan_url = applied.url.unwrap();
    let service_id = a.core().unwrap().service_id();
    let wrong: CertificateFingerprint = "00".repeat(32).parse().unwrap();

    let b_dir = TempProfile::new();
    let b_keys: SharedKeys = Arc::new(MemoryKeyStore::default());
    let id = paired(&a, &lan_url, "B", &b_keys).await;
    let mut b = pinned_terminal(
        &b_dir,
        &lan_url,
        service_id,
        applied.certificate_fingerprint,
        b_keys.clone(),
    )
    .await;
    let mut b_link = b.link_state().unwrap();
    wait_for(&mut b_link, |s| *s == LinkState::Connected).await;

    // A terminal holding a valid key but pinning another certificate keeps
    // retrying without ever subscribing with it.
    let d_keys: SharedKeys = Arc::new(MemoryKeyStore::default());
    d_keys
        .set(
            &service_id.into(),
            &b_keys.get(&service_id.into()).unwrap().unwrap(),
        )
        .unwrap();
    let d_dir = TempProfile::new();
    let mut d = pinned_terminal(&d_dir, &lan_url, service_id, Some(wrong), d_keys).await;
    let mut d_link = d.link_state().unwrap();
    wait_for(&mut d_link, is_mismatch).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(is_mismatch(&d_link.borrow()));
    let status = d.status().await;
    assert_eq!(status.state, TerminalServerState::Disconnected);
    assert_eq!(status.reason.as_deref(), Some("certificate_mismatch"));
    let terminals = a.terminals().unwrap();
    assert_eq!(terminals.len(), 1);
    assert_eq!(terminals[0].id, id);
    assert_eq!(terminals[0].connections, 1, "only B subscribes");
    b.stop();
    d.stop();
}

/// Turning the LAN listener off closes it at once; on again listens again.
/// A stored setting that cannot be bound stays stored and is reported.
#[tokio::test]
async fn the_lan_listener_opens_and_closes_with_its_setting() {
    let a_dir = TempProfile::new();
    let (mut a, applied) = lan_server_terminal(&a_dir).await;
    let first = applied.url.unwrap();
    let addr = first.trim_start_matches("https://").to_owned();
    assert!(tokio::net::TcpStream::connect(&addr).await.is_ok());

    let off = a
        .set_lan_listen(LanListen {
            enabled: false,
            ..LAN_ON
        })
        .await
        .unwrap();
    assert_eq!(
        off,
        LanApplied {
            url: None,
            certificate_fingerprint: None,
            listen_error: None,
        }
    );
    assert!(a.lan_url().is_none());
    let status = a.status().await;
    let lan = status.lan.unwrap();
    assert!(!lan.enabled && lan.url.is_none() && lan.certificate_fingerprint.is_none());
    assert!(!status.server.unwrap().listen.contains(&first));
    let mut closed = false;
    for _ in 0..40 {
        if tokio::net::TcpStream::connect(&addr).await.is_err() {
            closed = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(closed, "the LAN port is still open");

    let on = a.set_lan_listen(LAN_ON).await.unwrap();
    let second = on.url.expect("listening again");
    assert_eq!(on.certificate_fingerprint, applied.certificate_fingerprint);
    assert!(
        tokio::net::TcpStream::connect(second.trim_start_matches("https://"))
            .await
            .is_ok()
    );

    // A taken port: stored and enabled, not listening, and said so apart
    // from the loopback listener.
    let blocker = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let taken = LanListen {
        port: blocker.local_addr().unwrap().port(),
        ..LAN_ON
    };
    let failed = a.set_lan_listen(taken).await.expect("stored");
    assert!(failed.url.is_none());
    assert_eq!(failed.listen_error.unwrap().code, ErrorCode::ListenFailed);
    assert_eq!(a.core().unwrap().lan_listen().unwrap(), taken);
    let status = a.status().await;
    assert!(status.listen_error.is_none());
    let lan = status.lan.unwrap();
    assert!(lan.enabled && lan.url.is_none());
    assert_eq!(lan.listen_error.unwrap().code, ErrorCode::ListenFailed);
    assert!(lan.certificate_fingerprint.is_some());
}

/// Off and at once on again, on the same fixed port and a single-thread
/// runtime: the disabling call has released the socket, so the enabling one
/// listens (#497 Codex).
#[tokio::test(flavor = "current_thread")]
async fn the_lan_listener_turns_off_and_on_at_once_on_a_fixed_port() {
    let a_dir = TempProfile::new();
    let (mut a, _) = lan_server_terminal(&a_dir).await;
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let fixed = LanListen { port, ..LAN_ON };
    for _ in 0..3 {
        let on = a.set_lan_listen(fixed).await.unwrap();
        assert!(on.listen_error.is_none(), "{:?}", on.listen_error);
        assert!(on.url.is_some());
        let off = a
            .set_lan_listen(LanListen {
                enabled: false,
                ..fixed
            })
            .await
            .unwrap();
        assert!(off.url.is_none());
        // Closed when the call returns, not a moment later.
        assert!(tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_err());
    }
    let on = a.set_lan_listen(fixed).await.unwrap();
    assert!(on.listen_error.is_none(), "{:?}", on.listen_error);
}

/// A new certificate cuts the pinned terminal off: it reconnects into
/// `certificate_mismatch` and stays there until its setting is changed.
#[tokio::test]
async fn a_new_certificate_turns_the_pinned_terminal_to_mismatch() {
    let a_dir = TempProfile::new();
    let (mut a, applied) = lan_server_terminal(&a_dir).await;
    let lan_url = applied.url.unwrap();
    let old = applied.certificate_fingerprint.unwrap();
    let service_id = a.core().unwrap().service_id();
    let b_dir = TempProfile::new();
    let keys: SharedKeys = Arc::new(MemoryKeyStore::default());
    paired(&a, &lan_url, "B", &keys).await;
    let mut b = pinned_terminal(&b_dir, &lan_url, service_id, Some(old), keys).await;
    let mut link = b.link_state().unwrap();
    wait_for(&mut link, |s| *s == LinkState::Connected).await;

    let new = a.regenerate_lan_certificate().await.unwrap();
    assert_ne!(new, old);
    assert_eq!(
        a.status().await.lan.unwrap().certificate_fingerprint,
        Some(new)
    );
    wait_for(&mut link, is_mismatch).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(is_mismatch(&link.borrow()));
    let status = b.status().await;
    assert_eq!(status.reason.as_deref(), Some("certificate_mismatch"));
    assert_eq!(a.terminals().unwrap()[0].connections, 0);
    b.stop();
}

/// Interfaces of the test: one Private network holding the listener's
/// loopback address (the listener of the tests binds 127.0.0.1).
#[derive(Debug)]
struct OnePrivateNetwork;

impl scada_server::NetworkKinds for OnePrivateNetwork {
    fn interfaces(&self) -> Result<Vec<scada_server::NetInterface>, String> {
        Ok(vec![scada_server::NetInterface {
            index: 7,
            name: "LAN".into(),
            category: scada_server::NetworkCategory::Private,
            loopback: false,
            virtual_adapter: false,
            addrs: vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
            prefix_lens: vec![8],
        }])
    }
}

#[derive(Debug)]
struct LoggingAnnouncer(Arc<std::sync::Mutex<Vec<String>>>);

impl scada_server::Announcer for LoggingAnnouncer {
    fn announce(
        &mut self,
        record: &scada_server::ServiceRecord,
        interfaces: &[scada_server::NetInterface],
    ) -> Result<(), String> {
        let txt: Vec<String> = record.txt.iter().map(|(k, v)| format!("{k}={v}")).collect();
        self.0.lock().unwrap().push(format!(
            "announce port={} on={} {}",
            record.port,
            interfaces.len(),
            txt.join(" ")
        ));
        Ok(())
    }
    /// The send is confirmed at once (the status is checked right after).
    fn progress(&mut self) -> scada_server::AnnounceProgress {
        scada_server::AnnounceProgress::Sent
    }
    fn withdraw(&mut self) {
        self.0.lock().unwrap().push("withdraw".into());
    }
}

/// 段階 2 D1: the server's terminal advertises the LAN listener only while
/// it listens, with the bound port, and withdraws it when the LAN is turned
/// off; the status window's `lan.advertise` follows.
#[tokio::test]
async fn the_lan_listener_is_advertised_only_while_it_listens() {
    use scada_server::{AdvertiseSetup, AdvertiseState};
    let dir = TempProfile::new();
    let log = Arc::new(std::sync::Mutex::new(Vec::new()));
    let shared = Arc::clone(&log);
    let mut host = EmbeddedHost::launch(&paths(&dir), &NoServiceHost);
    host.set_advertise(AdvertiseSetup {
        kinds: Arc::new(OnePrivateNetwork),
        announcer: Arc::new(move || Box::new(LoggingAnnouncer(Arc::clone(&shared)))),
        name: "PC-1".into(),
        interval: Duration::from_secs(60),
        confirm_within: Duration::from_secs(60),
    });
    host.start_services(Arc::new(MemoryKeyStore::default()), 0)
        .await;
    let advertise = |status: &scada_server::TerminalServerStatus| {
        status.lan.as_ref().unwrap().advertise.clone().unwrap()
    };
    assert_eq!(
        advertise(&host.status().await).state,
        AdvertiseState::NotListening
    );
    assert!(log.lock().unwrap().is_empty());

    let applied = host.set_lan_listen(LAN_ON).await.expect("enable the LAN");
    let port = applied.url.unwrap().rsplit(':').next().unwrap().to_owned();
    let service_id = host.core().unwrap().service_id();
    let on = advertise(&host.status().await);
    assert_eq!(on.state, AdvertiseState::Advertising);
    assert_eq!(on.interfaces, Some(1));
    assert_eq!(
        *log.lock().unwrap(),
        [format!(
            "announce port={port} on=1 serviceId={service_id} name=PC-1 version={} proto=1",
            env!("CARGO_PKG_VERSION")
        )]
    );

    host.set_lan_listen(LanListen {
        enabled: false,
        ..LAN_ON
    })
    .await
    .expect("disable the LAN");
    assert_eq!(log.lock().unwrap().last().unwrap(), "withdraw");
    assert_eq!(
        advertise(&host.status().await).state,
        AdvertiseState::NotListening
    );
    host.stop();
    assert_eq!(log.lock().unwrap().len(), 2, "withdrawn once");
}

/// One network whose category the test changes.
#[derive(Debug)]
struct SwitchableNetwork(std::sync::Mutex<scada_server::NetworkCategory>);

impl scada_server::NetworkKinds for SwitchableNetwork {
    fn interfaces(&self) -> Result<Vec<scada_server::NetInterface>, String> {
        Ok(vec![scada_server::NetInterface {
            index: 7,
            name: "LAN".into(),
            category: *self.0.lock().unwrap(),
            loopback: false,
            virtual_adapter: false,
            addrs: vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
            prefix_lens: vec![8],
        }])
    }
}

/// 段階 2 D1 (#523 Codex): the host tells a change of the advertisement
/// (Private -> Public -> Private) once each, and a check with the same status
/// tells nothing, so the app can emit `server_status_changed`.
#[tokio::test]
async fn a_change_of_the_advertisement_is_told_once_per_change() {
    use scada_server::{AdvertiseSetup, AdvertiseState, NetworkCategory};
    let dir = TempProfile::new();
    let network = Arc::new(SwitchableNetwork(std::sync::Mutex::new(
        NetworkCategory::Private,
    )));
    let log = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut host = EmbeddedHost::launch(&paths(&dir), &NoServiceHost);
    host.set_advertise(AdvertiseSetup {
        kinds: network.clone(),
        announcer: Arc::new(move || Box::new(LoggingAnnouncer(Arc::clone(&log)))),
        name: "PC-1".into(),
        interval: Duration::from_millis(20),
        confirm_within: Duration::from_secs(60),
    });
    host.start_services(Arc::new(MemoryKeyStore::default()), 0)
        .await;
    let mut changes = host.advertise_changes();
    host.set_lan_listen(LAN_ON).await.expect("enable the LAN");
    changes.borrow_and_update();

    // The same status, checked many times: nothing is told.
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(!changes.has_changed().unwrap(), "same status tells nothing");

    for (category, state) in [
        (NetworkCategory::Public, AdvertiseState::PublicOnly),
        (NetworkCategory::Private, AdvertiseState::Advertising),
    ] {
        *network.0.lock().unwrap() = category;
        tokio::time::timeout(Duration::from_secs(5), changes.changed())
            .await
            .expect("told in time")
            .expect("the host is alive");
        let status = host.status().await;
        assert_eq!(status.lan.unwrap().advertise.unwrap().state, state);
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(!changes.has_changed().unwrap(), "told once per change");
    }
    host.stop();
}

/// Design §6: the status tells how a browser reaches the server by name; an
/// unusable browser CA is told there and does not stop the LAN listener.
#[tokio::test]
async fn the_status_shows_the_browsers_entry() {
    let dir = TempProfile::new();
    let plain = server_terminal(&dir).await;
    assert_eq!(plain.status().await.lan.unwrap().browser, None);
    drop(plain);
    let dir = TempProfile::new();
    let (mut host, applied) = lan_server_terminal(&dir).await;
    let browser = host.status().await.lan.unwrap().browser.unwrap();
    let access = host.browser_access().unwrap().unwrap();
    let url = applied.url.unwrap();
    let port = url.rsplit_once(':').unwrap().1;
    assert_eq!(
        browser.url,
        Some(format!("https://{}:{port}/browser", access.host))
    );
    assert_eq!(browser.ca_fingerprint, Some(access.ca_fingerprint));
    assert_eq!(browser.ca_not_after, Some(access.ca_not_after));
    assert_eq!(browser.error, None);
    host.stop();
    drop(host);

    let ca = paths(&dir).profile_dir.join(scada_server::BROWSER_CA_FILE);
    std::fs::write(&ca, "{").unwrap();
    let host = server_terminal(&dir).await;
    let lan = host.status().await.lan.unwrap();
    assert!(lan.url.is_some() && lan.listen_error.is_none(), "{lan:?}");
    let browser = lan.browser.unwrap();
    assert_eq!(browser.error.unwrap().code, ErrorCode::ProfileCorrupt);
    assert_eq!((browser.url, browser.ca_fingerprint), (None, None));
    let access = host.regenerate_browser_ca().unwrap();
    let browser = host.status().await.lan.unwrap().browser.unwrap();
    assert_eq!(browser.ca_fingerprint, Some(access.ca_fingerprint));
    assert!(browser.url.is_some() && browser.error.is_none());

    // Off: no page to open, but the CA is still trusted where installed.
    let mut host = host;
    let off = LanListen {
        enabled: false,
        ..LanListen::default()
    };
    host.set_lan_listen(off).await.unwrap();
    let browser = host.status().await.lan.unwrap().browser.unwrap();
    assert_eq!(browser.url, None);
    assert_eq!(browser.ca_fingerprint, Some(access.ca_fingerprint));
}
