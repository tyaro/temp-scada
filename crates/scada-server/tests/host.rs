//! host 1 with the HTTP route (S9b-3b): the embedded server listens on
//! loopback, a shared terminal registers, stays subscribed, reconnects, and
//! stops reconnecting once its key is revoked (#485 owner).

mod support;

use std::sync::Arc;
use std::time::Duration;

use scada_server::{
    save_connection_setting, ConnectionSetting, EmbeddedHost, ErrorCode, HostPaths, LinkState,
    MemoryKeyStore, NoServiceHost, ServerError, ServiceId, SharedKeys, TerminalServerState,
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
    std::fs::create_dir_all(dir.path()).unwrap();
    save_connection_setting(
        dir.path(),
        &ConnectionSetting::Shared {
            url: url.into(),
            service_id,
        },
    )
    .unwrap();
    let mut host = EmbeddedHost::launch(&paths(dir), &NoServiceHost);
    host.start_services(keys, 0).await;
    host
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
    assert_eq!(
        b.issue_enrollment_code().unwrap_err().code,
        ErrorCode::NotEmbedded
    );

    let code = a.issue_enrollment_code().unwrap();
    let id = b.register(&code, "B").await.expect("register");
    let mut link = b.link_state().unwrap();
    wait_for(&mut link, |s| *s == LinkState::Connected).await;
    let status = b.status().await;
    assert_eq!(status.state, TerminalServerState::Connected);
    assert_eq!(status.terminal_id, Some(id));
    assert_eq!(status.server.unwrap().service_id, service_id);
    assert_eq!(keys.get(service_id).unwrap().unwrap().terminal_id, id);
    let terminals = a.terminals().unwrap();
    assert_eq!(terminals[0].name, "B");

    // While the key is accepted, registering again is refused before the
    // code is sent (#487 owner): the server keeps one record per terminal.
    let spare = a.issue_enrollment_code().unwrap();
    let refused = b.register(&spare, "B").await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::AlreadyRegistered);
    assert_eq!(refused.terminal_id, Some(id));
    assert_eq!(a.terminals().unwrap().len(), 1);
    assert_eq!(keys.get(service_id).unwrap().unwrap().terminal_id, id);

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

    // Registering again replaces the key and connects.
    let code = a.issue_enrollment_code().unwrap();
    let new_id = b.register(&code, "B").await.expect("register again");
    assert_ne!(new_id, id);
    wait_for(&mut link, |s| *s == LinkState::Connected).await;
    b.stop();
}

#[tokio::test]
async fn a_lost_server_is_retried_and_a_wrong_service_is_not_connected() {
    let a_dir = TempProfile::new();
    let mut a = server_terminal(&a_dir).await;
    let url = a.listen_url().unwrap().to_owned();
    let service_id = a.core().unwrap().service_id();

    // Configured for another service: never connected.
    let c_dir = TempProfile::new();
    let mut c = shared_terminal(
        &c_dir,
        &url,
        ServiceId::generate(),
        Arc::new(MemoryKeyStore::default()),
    )
    .await;
    let code = a.issue_enrollment_code().unwrap();
    assert_eq!(
        c.register(&code, "C").await.unwrap_err().code,
        ErrorCode::WrongService
    );

    let b_dir = TempProfile::new();
    let mut b = shared_terminal(
        &b_dir,
        &url,
        service_id,
        Arc::new(MemoryKeyStore::default()),
    )
    .await;
    b.register(&code, "B")
        .await
        .expect("the code was not used up");
    let mut link = b.link_state().unwrap();
    wait_for(&mut link, |s| *s == LinkState::Connected).await;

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
    let b = shared_terminal(
        &b_dir,
        "http://192.168.1.10:8731",
        ServiceId::generate(),
        Arc::new(MemoryKeyStore::default()),
    )
    .await;
    let status = b.status().await;
    assert_eq!(status.state, TerminalServerState::Disconnected);
    assert_eq!(status.reason.as_deref(), Some("invalid_setting"));
}

/// A credential store that reads nothing and refuses to keep a key.
#[derive(Debug)]
struct RefusingKeys;

impl scada_server::TerminalKeyStore for RefusingKeys {
    fn get(&self, _: ServiceId) -> Result<Option<scada_server::StoredRegistration>, ServerError> {
        Ok(None)
    }

    fn set(&self, _: ServiceId, _: &scada_server::StoredRegistration) -> Result<(), ServerError> {
        Err(ServerError::new(ErrorCode::StorageFailed, "refused"))
    }
}

/// A key that cannot be kept names the terminal the server registered, so
/// the operator revokes exactly that one (#487 owner).
#[tokio::test]
async fn a_key_that_cannot_be_kept_names_the_registered_terminal() {
    let a_dir = TempProfile::new();
    let mut a = server_terminal(&a_dir).await;
    let url = a.listen_url().unwrap().to_owned();
    let service_id = a.core().unwrap().service_id();
    let b_dir = TempProfile::new();
    let mut b = shared_terminal(&b_dir, &url, service_id, Arc::new(RefusingKeys)).await;
    let code = a.issue_enrollment_code().unwrap();
    let error = b.register(&code, "B").await.unwrap_err();
    assert_eq!(error.code, ErrorCode::StorageFailed);
    let listed = a.terminals().unwrap();
    assert_eq!(error.terminal_id, Some(listed[0].id));
    assert_eq!(
        serde_json::to_value(&error).unwrap()["terminalId"],
        serde_json::json!(listed[0].id)
    );
    b.stop();
    a.stop();
}
