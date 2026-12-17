//! The terminal's side of a pairing (段階 3 A2, design §5.4.10 の A2 の受入):
//! with the real core, with a fake server that approves at once and hands
//! the key before the confirmation, and with keys and settings that fail.

use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use axum::extract::State;
use axum::http::{Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

use super::*;
use crate::core::{ServerConfig, ServerCore};
use crate::lan::LanListen;
use crate::launch::{
    load_connection_setting, save_connection_setting, ConnectionSetting, EmbeddedHost, HostPaths,
    NoServiceHost, TerminalServerState, CONNECTION_FILE,
};
use crate::link::{KeyName, LinkState, TerminalKeyStore};
use crate::listen::{LanListener, Listener};
use crate::pairing_keys::tests::{FakeKeys, TempDir};
use crate::pairing_keys::{StopAt, KEY_NOTE_FILE};
use crate::terminals::TerminalKey;
use crate::tls::ServerIdentity;

// ---- the real core ----

struct Server {
    core: ServerCore,
    url: String,
    _listener: Option<Listener>,
    _lan: Option<LanListener>,
    _profile: TempDir,
}

async fn loopback_server() -> Server {
    let profile = TempDir::new("pairing-core");
    let core = ServerCore::start(ServerConfig::new(&profile.0)).unwrap();
    let listener = Listener::bind(&core, 0).await.unwrap();
    Server {
        url: listener.url().to_owned(),
        core,
        _listener: Some(listener),
        _lan: None,
        _profile: profile,
    }
}

async fn lan_server() -> (Server, CertificateFingerprint) {
    let profile = TempDir::new("pairing-lan");
    let core = ServerCore::start(ServerConfig::new(&profile.0)).unwrap();
    let fingerprint = core
        .set_lan_listen(LanListen {
            enabled: true,
            address: std::net::Ipv4Addr::LOCALHOST.into(),
            port: 0,
        })
        .unwrap()
        .unwrap();
    let lan = LanListener::bind(&core).await.unwrap();
    let server = Server {
        url: lan.url().to_owned(),
        core,
        _listener: None,
        _lan: Some(lan),
        _profile: profile,
    };
    (server, fingerprint)
}

/// The terminal's pairings over `dir` and `keys`, on the real clock.
fn terminal(dir: &Path, keys: &Arc<FakeKeys>) -> TerminalPairings {
    TerminalPairings::new(dir.to_path_buf(), keys.clone())
}

/// A host that lets everyone pair.
struct Anyone;

impl PairingPermit for Anyone {
    fn check(&self) -> PermitFuture<'_, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }

    fn store<'a>(
        &'a self,
        store: PermitFuture<'a, Result<(), ServerError>>,
    ) -> PermitFuture<'a, Result<(), ServerError>> {
        store
    }
}

fn anyone() -> Arc<dyn PairingPermit> {
    Arc::new(Anyone)
}

/// A host whose permission ended by the time the registration came.
struct Ended;

impl PairingPermit for Ended {
    fn check(&self) -> PermitFuture<'_, Result<(), String>> {
        Box::pin(async { Err("unauthorized".to_owned()) })
    }

    fn store<'a>(
        &'a self,
        _: PermitFuture<'a, Result<(), ServerError>>,
    ) -> PermitFuture<'a, Result<(), ServerError>> {
        Box::pin(async {
            Err(ServerError::new(
                ErrorCode::PairingNotPermitted,
                "unauthorized",
            ))
        })
    }
}

/// Server-settings-permission design §4: a registration that comes after
/// the permission ended is not stored, and the terminal to revoke is named.
#[tokio::test]
async fn a_registration_is_not_stored_after_the_permission_ended() {
    let server = loopback_server().await;
    let dir = TempDir::new("pairing-not-permitted");
    let keys = Arc::new(FakeKeys::default());
    let pairings = terminal(&dir.0, &keys);
    let view = pairings
        .start(&server.url, "panel-1", None, Arc::new(Ended))
        .await
        .unwrap();
    let permit = pairings.permit(view.attempt).await.unwrap();
    assert_eq!(permit.check().await, Err("unauthorized".to_owned()));
    assert_eq!(
        pairings.permit(view.attempt + 1).await.err().unwrap().code,
        ErrorCode::PairingUnknown
    );
    let shown = server.core.pairings().unwrap();
    server.core.approve_pairing(shown[0].pairing_id).unwrap();
    let done = pairings.confirm(view.attempt).await.unwrap();
    assert_eq!(done.phase, PairingPhase::Failed);
    let made = server.core.terminals().unwrap()[0].id;
    assert_eq!(done.terminal_id, Some(made));
    assert_eq!(done.error.unwrap().code, ErrorCode::PairingNotPermitted);
    assert!(!dir.0.join(CONNECTION_FILE).exists(), "no setting");
    assert!(!dir.0.join(KEY_NOTE_FILE).exists(), "no key");
}

/// Pairs with the real core: the numbers match, the server's operator
/// approves, the terminal's user confirms.
async fn pair(pairings: &TerminalPairings, server: &Server, name: &str) -> PairingView {
    let view = pairings
        .start(&server.url, name, None, anyone())
        .await
        .unwrap();
    assert_eq!(view.phase, PairingPhase::Comparing);
    let shown = server.core.pairings().unwrap();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].number, view.number, "both screens show one number");
    assert_eq!(view.service_short, short_id(&server.core.service_id()));
    server.core.approve_pairing(shown[0].pairing_id).unwrap();
    // The server's approval alone does not register.
    let waiting = pairings.state().await.unwrap();
    assert_eq!(waiting.phase, PairingPhase::Comparing);
    assert_eq!(waiting.server_state, PairingState::Approved);
    pairings.confirm(view.attempt).await.unwrap()
}

/// Starts the terminal again from `dir` and `keys`: the registration its
/// link reads, once connected (or `None` when it does not connect).
async fn next_start(dir: &Path, keys: &Arc<FakeKeys>) -> (EmbeddedHost, Option<TerminalId>) {
    let paths = HostPaths {
        terminal_dir: dir.to_path_buf(),
        profile_dir: dir.join("server"),
    };
    let mut host = EmbeddedHost::launch(&paths, &NoServiceHost);
    host.start_services(keys.clone(), 0).await;
    let mut link = host.link_state().expect("a shared terminal");
    let connected = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if *link.borrow_and_update() == LinkState::Connected {
                return;
            }
            link.changed().await.unwrap();
        }
    })
    .await;
    let status = host.status().await;
    let id = connected
        .ok()
        .filter(|_| status.state == TerminalServerState::Connected)
        .and(status.terminal_id);
    (host, id)
}

fn stored_key_name(dir: &Path) -> Option<KeyName> {
    load_connection_setting(dir).unwrap().key_name()
}

/// A terminal registered before A5 with an enrollment code (removed): the
/// setting without `terminalId` and the key under the account `<serviceId>`.
/// Made here by a pairing whose registration is stored in that old form.
async fn legacy_registration(server: &Server, dir: &Path, keys: &FakeKeys) -> TerminalId {
    let clock: PairingClock = Arc::new(Instant::now);
    let mut pairing = TerminalPairing::start(&server.url, "old", clock())
        .await
        .unwrap();
    let shown = server.core.pairings().unwrap();
    let old = shown.iter().find(|p| p.terminal_name == "old").unwrap();
    server.core.approve_pairing(old.pairing_id).unwrap();
    let answer = pairing.confirm(&clock).await.expect("registered");
    keys.set(
        &KeyName::from(server.core.service_id()),
        &StoredRegistration {
            terminal_id: answer.terminal_id,
            terminal_key: answer.terminal_key.clone(),
        },
    )
    .unwrap();
    save_connection_setting(
        dir,
        &ConnectionSetting::Shared {
            url: server.url.clone(),
            service_id: server.core.service_id(),
            certificate_fingerprint: None,
            terminal_id: None,
        },
    )
    .unwrap();
    answer.terminal_id
}

#[tokio::test]
async fn a_pairing_with_the_core_stores_the_pair_and_the_next_start_connects() {
    let server = loopback_server().await;
    let dir = TempDir::new("pairing-ok");
    let keys = Arc::new(FakeKeys::default());
    let pairings = terminal(&dir.0, &keys);
    let done = pair(&pairings, &server, "panel-1").await;
    assert_eq!(done.phase, PairingPhase::Registered, "{done:?}");
    let id = done.terminal_id.unwrap();
    assert_eq!(server.core.terminals().unwrap()[0].id, id);
    let setting = load_connection_setting(&dir.0).unwrap();
    assert_eq!(
        setting,
        ConnectionSetting::Shared {
            url: server.url.clone(),
            service_id: server.core.service_id(),
            certificate_fingerprint: None,
            terminal_id: Some(id),
        }
    );
    assert_eq!(
        keys.names(),
        vec![KeyName::new(server.core.service_id(), id)]
    );
    assert!(!dir.0.join(KEY_NOTE_FILE).exists());
    let (_host, connected) = next_start(&dir.0, &keys).await;
    assert_eq!(connected, Some(id));
}

#[tokio::test]
async fn a_replaced_pairing_is_neither_confirmed_nor_cancelled_by_its_old_screen() {
    let server = loopback_server().await;
    let dir = TempDir::new("pairing-replaced");
    let keys = Arc::new(FakeKeys::default());
    let pairings = terminal(&dir.0, &keys);
    let a = pairings
        .start(&server.url, "panel-1", None, anyone())
        .await
        .unwrap();
    let b = pairings
        .start(&server.url, "panel-1", None, anyone())
        .await
        .unwrap();
    assert_ne!(a.attempt, b.attempt, "a new generation for every start");
    let shown = server.core.pairings().unwrap();
    assert_eq!(shown.len(), 1, "A ended when B was asked for");
    server.core.approve_pairing(shown[0].pairing_id).unwrap();

    let error = pairings.confirm(a.attempt).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::PairingUnknown);
    let error = pairings.cancel(a.attempt).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::PairingUnknown);
    // B is as it was: not confirmed, not ended, still on the server.
    let read = pairings.state().await.unwrap();
    assert_eq!(read.attempt, b.attempt);
    assert_eq!(read.phase, PairingPhase::Comparing);
    assert_eq!(read.number, b.number);
    assert_eq!(server.core.pairings().unwrap().len(), 1);
    assert!(server.core.terminals().unwrap().is_empty());

    let done = pairings.confirm(b.attempt).await.unwrap();
    assert_eq!(done.attempt, b.attempt);
    assert_eq!(done.phase, PairingPhase::Registered, "{done:?}");
    let ended = pairings.cancel(b.attempt).await.unwrap();
    assert_eq!(ended, PairingCancel::Registered(done));
    assert!(pairings.state().await.is_none());
}

#[tokio::test]
async fn a_lan_pairing_keeps_the_received_fingerprint() {
    let (server, fingerprint) = lan_server().await;
    let dir = TempDir::new("pairing-lan-ok");
    let keys = Arc::new(FakeKeys::default());
    let pairings = terminal(&dir.0, &keys);
    let done = pair(&pairings, &server, "panel-2").await;
    assert_eq!(done.phase, PairingPhase::Registered, "{done:?}");
    match load_connection_setting(&dir.0).unwrap() {
        ConnectionSetting::Shared {
            certificate_fingerprint,
            terminal_id,
            ..
        } => {
            assert_eq!(certificate_fingerprint, Some(fingerprint));
            assert_eq!(terminal_id, done.terminal_id);
        }
        other => panic!("{other:?}"),
    }
    let (_host, connected) = next_start(&dir.0, &keys).await;
    assert_eq!(connected, done.terminal_id);
}

#[tokio::test]
async fn a_terminal_connected_to_the_same_server_does_not_pair() {
    let server = loopback_server().await;
    let dir = TempDir::new("pairing-already");
    let keys = Arc::new(FakeKeys::default());
    let error = terminal(&dir.0, &keys)
        .start(
            &server.url,
            "panel-1",
            Some(server.core.service_id()),
            anyone(),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::AlreadyRegistered);
    assert!(server.core.pairings().unwrap().is_empty());
    assert!(!dir.0.join(CONNECTION_FILE).exists());
}

// ---- a fake server ----

/// A server that approves at once and answers `answer` to every read of
/// the pairing, recording every request it receives.
struct Fake {
    paths: Mutex<Vec<String>>,
    started: PairingStarted,
    reveal: PairingStatus,
    answer: PairingStatus,
}

fn status(state: PairingState, key: bool) -> PairingStatus {
    PairingStatus {
        state,
        terminal_confirmed: false,
        seconds_left: 9_999,
        reason: None,
        terminal_id: key.then(TerminalId::generate),
        terminal_key: key.then(|| TerminalKey::new("early-key")),
    }
}

impl Fake {
    fn new(reveal: PairingStatus, answer: PairingStatus) -> Arc<Self> {
        Arc::new(Self {
            paths: Mutex::new(Vec::new()),
            started: PairingStarted {
                pairing_id: PairingId::generate(),
                pairing_token: PairingToken::new("t".repeat(64)),
                server_nonce: PairingBytes([7; 32]),
                service_id: ServiceId::generate(),
                server_name: "fake".into(),
                // Longer than the terminal's 2 minutes: not believed.
                expires_in_secs: 3_600,
            },
            reveal,
            answer,
        })
    }

    fn paths(&self) -> Vec<String> {
        self.paths.lock().unwrap().clone()
    }

    fn router(self: &Arc<Self>) -> Router {
        Router::new().fallback(fake).with_state(self.clone())
    }
}

async fn fake(State(fake): State<Arc<Fake>>, method: Method, uri: Uri) -> Response {
    let path = uri.path().to_owned();
    fake.paths.lock().unwrap().push(format!("{method} {path}"));
    let pairing = format!("{PAIRINGS_PATH}/{}", fake.started.pairing_id);
    if method == Method::POST && path == PAIRINGS_PATH {
        Json(fake.started.clone()).into_response()
    } else if path == format!("{pairing}/reveal") {
        Json(fake.reveal.clone()).into_response()
    } else if path == format!("{pairing}/cancel") {
        Json(status(PairingState::Cancelled, false)).into_response()
    } else if path == pairing || path == format!("{pairing}/confirm") {
        Json(fake.answer.clone()).into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

async fn serve_fake(fake: &Arc<Fake>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let router = fake.router();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    url
}

/// Nothing was stored, and the server received only the pairing's routes.
fn nothing_kept(dir: &Path, keys: &FakeKeys, fake: &Fake) {
    assert!(!dir.join(CONNECTION_FILE).exists());
    assert!(!dir.join(KEY_NOTE_FILE).exists());
    assert!(keys.names().is_empty());
    let paths = fake.paths();
    assert!(!paths.is_empty());
    for path in &paths {
        let route = path.split_once(' ').unwrap().1;
        assert!(
            route.starts_with(PAIRINGS_PATH),
            "{route} was sent before the confirmation"
        );
    }
    for keyed in ["events", "values", "writes", "hub", "tagout", "status"] {
        assert!(
            !paths.iter().any(|p| p.contains(keyed)),
            "{keyed} was sent: {paths:?}"
        );
    }
}

#[tokio::test]
async fn a_key_with_the_reveal_drops_the_pairing() {
    let fake = Fake::new(
        status(PairingState::Approved, true),
        status(PairingState::Registered, true),
    );
    let url = serve_fake(&fake).await;
    let dir = TempDir::new("pairing-early");
    let keys = Arc::new(FakeKeys::default());
    let pairings = terminal(&dir.0, &keys);
    let view = pairings
        .start(&url, "panel-1", None, anyone())
        .await
        .unwrap();
    assert_eq!(view.phase, PairingPhase::Failed);
    assert_eq!(view.error.unwrap().code, ErrorCode::PairingProtocol);
    // Ended: confirming afterwards sends nothing and keeps nothing.
    let after = pairings.confirm(view.attempt).await.unwrap();
    assert_eq!(after.phase, PairingPhase::Failed);
    nothing_kept(&dir.0, &keys, &fake);
}

#[tokio::test]
async fn a_registered_answer_before_the_confirmation_drops_the_pairing() {
    let fake = Fake::new(
        status(PairingState::Approved, false),
        status(PairingState::Registered, true),
    );
    let url = serve_fake(&fake).await;
    let dir = TempDir::new("pairing-early-read");
    let keys = Arc::new(FakeKeys::default());
    let pairings = terminal(&dir.0, &keys);
    let view = pairings
        .start(&url, "panel-1", None, anyone())
        .await
        .unwrap();
    assert_eq!(view.phase, PairingPhase::Comparing);
    assert_eq!(view.server_state, PairingState::Approved);
    let read = pairings.state().await.unwrap();
    assert_eq!(read.phase, PairingPhase::Failed);
    assert_eq!(read.error.unwrap().code, ErrorCode::PairingProtocol);
    nothing_kept(&dir.0, &keys, &fake);
}

#[tokio::test]
async fn the_terminals_clock_ends_the_pairing_after_2_minutes() {
    let fake = Fake::new(
        status(PairingState::AwaitingApproval, false),
        status(PairingState::AwaitingApproval, false),
    );
    let url = serve_fake(&fake).await;
    let dir = TempDir::new("pairing-clock");
    let keys = Arc::new(FakeKeys::default());
    let start = Instant::now();
    let now = Arc::new(Mutex::new(start));
    let clock = now.clone();
    let pairings = terminal(&dir.0, &keys).with_clock(Arc::new(move || *clock.lock().unwrap()));
    let view = pairings
        .start(&url, "panel-1", None, anyone())
        .await
        .unwrap();
    assert_eq!(view.seconds_left, 120);
    *now.lock().unwrap() = start + Duration::from_secs(119);
    let open = pairings.state().await.unwrap();
    assert_eq!(open.phase, PairingPhase::Comparing);
    assert_eq!(open.seconds_left, 1);
    *now.lock().unwrap() = start + PAIRING_LIFETIME;
    let over = pairings.state().await.unwrap();
    assert_eq!(over.phase, PairingPhase::Failed);
    assert_eq!(over.error.unwrap().code, ErrorCode::PairingExpired);
    assert_eq!(over.seconds_left, 0);
    let cancel = format!("POST {PAIRINGS_PATH}/{}/cancel", fake.started.pairing_id);
    assert!(fake.paths().contains(&cancel));
    nothing_kept(&dir.0, &keys, &fake);
}

// ---- a server with a state, a lost confirmation and slow answers ----

type Hook = Arc<dyn Fn(&str) + Send + Sync>;

struct Stateful {
    paths: Mutex<Vec<String>>,
    started: PairingStarted,
    terminal_id: TerminalId,
    approved: AtomicBool,
    confirmed: AtomicBool,
    lose_next_confirm: AtomicBool,
    /// The server has this terminal's nonce (true from the start unless a
    /// test turns it off).
    revealed: AtomicBool,
    lose_next_reveal: AtomicBool,
    /// The bodies of the reveals that arrived.
    reveals: Mutex<Vec<String>>,
    /// Runs when a read or a confirmation arrives (time passes in it).
    hook: Mutex<Option<Hook>>,
}

impl Stateful {
    fn new() -> Arc<Self> {
        let fake = Fake::new(
            status(PairingState::AwaitingApproval, false),
            status(PairingState::AwaitingApproval, false),
        );
        Arc::new(Self {
            paths: Mutex::new(Vec::new()),
            started: fake.started.clone(),
            terminal_id: TerminalId::generate(),
            approved: AtomicBool::new(false),
            confirmed: AtomicBool::new(false),
            lose_next_confirm: AtomicBool::new(false),
            revealed: AtomicBool::new(true),
            lose_next_reveal: AtomicBool::new(false),
            reveals: Mutex::new(Vec::new()),
            hook: Mutex::new(None),
        })
    }

    fn answer(&self) -> PairingStatus {
        let approved = self.approved.load(Ordering::SeqCst);
        let confirmed = self.confirmed.load(Ordering::SeqCst);
        let registered = approved && confirmed;
        PairingStatus {
            state: match (approved, registered) {
                _ if !self.revealed.load(Ordering::SeqCst) => PairingState::AwaitingReveal,
                (_, true) => PairingState::Registered,
                (true, false) => PairingState::Approved,
                _ => PairingState::AwaitingApproval,
            },
            terminal_confirmed: confirmed,
            seconds_left: 9_999,
            reason: None,
            terminal_id: registered.then_some(self.terminal_id),
            terminal_key: registered.then(|| TerminalKey::new("stateful-key")),
        }
    }

    fn count(&self, route: &str) -> usize {
        let suffix = format!("{}{route}", self.started.pairing_id);
        self.paths
            .lock()
            .unwrap()
            .iter()
            .filter(|p| p.ends_with(&suffix))
            .count()
    }
}

async fn stateful(
    State(fake): State<Arc<Stateful>>,
    method: Method,
    uri: Uri,
    body: String,
) -> Response {
    let path = uri.path().to_owned();
    fake.paths.lock().unwrap().push(format!("{method} {path}"));
    let pairing = format!("{PAIRINGS_PATH}/{}", fake.started.pairing_id);
    let hook = fake.hook.lock().unwrap().clone();
    if method == Method::POST && path == PAIRINGS_PATH {
        Json(fake.started.clone()).into_response()
    } else if path == format!("{pairing}/reveal") {
        fake.reveals.lock().unwrap().push(body);
        if fake.lose_next_reveal.swap(false, Ordering::SeqCst) {
            let broken = futures_util::stream::once(async {
                Err::<axum::body::Bytes, io::Error>(io::Error::other("lost"))
            });
            return Response::new(axum::body::Body::from_stream(broken));
        }
        fake.revealed.store(true, Ordering::SeqCst);
        Json(fake.answer()).into_response()
    } else if path == format!("{pairing}/cancel") {
        Json(status(PairingState::Cancelled, false)).into_response()
    } else if path == format!("{pairing}/confirm") {
        if let Some(hook) = hook {
            hook("confirm");
        }
        if fake.lose_next_confirm.swap(false, Ordering::SeqCst) {
            // The body breaks off: the terminal never sees an answer, and
            // this server did not take the confirmation.
            let broken = futures_util::stream::once(async {
                Err::<axum::body::Bytes, io::Error>(io::Error::other("lost"))
            });
            return Response::new(axum::body::Body::from_stream(broken));
        }
        fake.confirmed.store(true, Ordering::SeqCst);
        Json(fake.answer()).into_response()
    } else if path == pairing {
        if let Some(hook) = hook {
            hook("read");
        }
        Json(fake.answer()).into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

async fn serve_stateful(fake: &Arc<Stateful>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let router = Router::new().fallback(stateful).with_state(fake.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    url
}

/// A terminal whose clock the test moves.
fn clocked(dir: &Path, keys: &Arc<FakeKeys>) -> (TerminalPairings, Arc<Mutex<Instant>>) {
    let now = Arc::new(Mutex::new(Instant::now()));
    let clock = now.clone();
    let pairings = terminal(dir, keys).with_clock(Arc::new(move || *clock.lock().unwrap()));
    (pairings, now)
}

fn nothing_stored(dir: &Path, keys: &FakeKeys) {
    assert!(!dir.join(CONNECTION_FILE).exists());
    assert!(!dir.join(KEY_NOTE_FILE).exists());
    assert!(keys.names().is_empty());
}

fn after_2_minutes(now: &Arc<Mutex<Instant>>) -> Hook {
    let now = now.clone();
    Arc::new(move |_| *now.lock().unwrap() += PAIRING_LIFETIME + Duration::from_secs(1))
}

#[tokio::test]
async fn a_read_answered_after_the_2_minutes_keeps_nothing() {
    let fake = Stateful::new();
    let url = serve_stateful(&fake).await;
    let dir = TempDir::new("pairing-late-read");
    let keys = Arc::new(FakeKeys::default());
    let (pairings, now) = clocked(&dir.0, &keys);
    let view = pairings
        .start(&url, "panel-1", None, anyone())
        .await
        .unwrap();
    let confirmed = pairings.confirm(view.attempt).await.unwrap();
    assert_eq!(confirmed.phase, PairingPhase::Confirmed);
    fake.approved.store(true, Ordering::SeqCst);
    // The read starts inside the 2 minutes; its answer comes after them.
    *fake.hook.lock().unwrap() = Some(after_2_minutes(&now));
    let over = pairings.state().await.unwrap();
    assert_eq!(over.phase, PairingPhase::Failed);
    let error = over.error.clone().unwrap();
    assert_eq!(error.code, ErrorCode::PairingExpired);
    assert_eq!(over.terminal_id, Some(fake.terminal_id));
    assert!(
        error.message.contains(&short_id(&fake.terminal_id)),
        "{}",
        error.message
    );
    assert_eq!(fake.count("/cancel"), 1);
    nothing_stored(&dir.0, &keys);
}

#[tokio::test]
async fn a_confirmation_answered_after_the_2_minutes_keeps_nothing() {
    let fake = Stateful::new();
    fake.approved.store(true, Ordering::SeqCst);
    let url = serve_stateful(&fake).await;
    let dir = TempDir::new("pairing-late-confirm");
    let keys = Arc::new(FakeKeys::default());
    let (pairings, now) = clocked(&dir.0, &keys);
    let view = pairings
        .start(&url, "panel-1", None, anyone())
        .await
        .unwrap();
    *fake.hook.lock().unwrap() = Some(after_2_minutes(&now));
    let over = pairings.confirm(view.attempt).await.unwrap();
    assert_eq!(over.phase, PairingPhase::Failed);
    let error = over.error.clone().unwrap();
    assert_eq!(error.code, ErrorCode::PairingExpired);
    assert_eq!(over.terminal_id, Some(fake.terminal_id));
    assert!(
        error.message.contains(&short_id(&fake.terminal_id)),
        "{}",
        error.message
    );
    assert_eq!(fake.count("/cancel"), 1);
    nothing_stored(&dir.0, &keys);
}

#[tokio::test]
async fn a_lost_confirmation_is_sent_again_by_the_next_read() {
    let fake = Stateful::new();
    fake.approved.store(true, Ordering::SeqCst);
    fake.lose_next_confirm.store(true, Ordering::SeqCst);
    let url = serve_stateful(&fake).await;
    let dir = TempDir::new("pairing-lost-confirm");
    let keys = Arc::new(FakeKeys::default());
    let pairings = terminal(&dir.0, &keys);
    let view = pairings
        .start(&url, "panel-1", None, anyone())
        .await
        .unwrap();
    let lost = pairings.confirm(view.attempt).await.unwrap();
    assert_eq!(lost.phase, PairingPhase::Confirmed);
    assert_eq!(lost.error.unwrap().code, ErrorCode::Unreachable);
    assert_eq!(fake.count("/confirm"), 1);
    assert!(!fake.confirmed.load(Ordering::SeqCst));
    let done = pairings.state().await.unwrap();
    assert_eq!(done.phase, PairingPhase::Registered);
    assert_eq!(fake.count("/confirm"), 2);
    // Registered: later reads send nothing more and register nothing more.
    let again = pairings.state().await.unwrap();
    assert_eq!(again.phase, PairingPhase::Registered);
    assert_eq!(again.terminal_id, done.terminal_id);
    assert_eq!(fake.count("/confirm"), 2);
    assert_eq!(keys.names().len(), 1);
}

/// #587 Codex: the confirmation is not sent again after the permission
/// ended; the server is told to drop the pairing and registers nothing.
#[tokio::test]
async fn a_lost_confirmation_is_not_sent_again_after_the_permission_ended() {
    let fake = Stateful::new();
    fake.approved.store(true, Ordering::SeqCst);
    fake.lose_next_confirm.store(true, Ordering::SeqCst);
    let url = serve_stateful(&fake).await;
    let dir = TempDir::new("pairing-lost-confirm-ended");
    let keys = Arc::new(FakeKeys::default());
    let pairings = terminal(&dir.0, &keys);
    let view = pairings
        .start(&url, "panel-1", None, Arc::new(Ended))
        .await
        .unwrap();
    pairings.confirm(view.attempt).await.unwrap();
    assert_eq!(fake.count("/confirm"), 1);
    let ended = pairings.state().await.unwrap();
    assert_eq!(ended.phase, PairingPhase::Failed);
    assert_eq!(ended.error.unwrap().code, ErrorCode::PairingNotPermitted);
    assert_eq!(ended.terminal_id, None);
    pairings.state().await.unwrap();
    assert_eq!(fake.count("/confirm"), 1);
    assert_eq!(fake.count("/cancel"), 1);
    assert!(!fake.confirmed.load(Ordering::SeqCst));
    nothing_stored(&dir.0, &keys);
}

/// #532 P2: a read already under way when the user cancels takes the lock
/// first and stores the registration; the cancel that follows takes
/// nothing back and says the pairing is registered (not cancelled), and
/// the key and the setting stay.
#[tokio::test]
async fn a_cancel_after_a_read_that_stored_the_registration_answers_registered() {
    let fake = Stateful::new();
    let url = serve_stateful(&fake).await;
    let dir = TempDir::new("pairing-cancel-after-store");
    let keys = Arc::new(FakeKeys::default());
    let pairings = Arc::new(terminal(&dir.0, &keys));
    let view = pairings
        .start(&url, "panel-1", None, anyone())
        .await
        .unwrap();
    let confirmed = pairings.confirm(view.attempt).await.unwrap();
    assert_eq!(confirmed.phase, PairingPhase::Confirmed);
    fake.approved.store(true, Ordering::SeqCst);
    // The cancel is asked for once the read is inside the server, holding
    // the lock: it is handled after the read stored the registration.
    let reached = Arc::new(AtomicBool::new(false));
    let seen = reached.clone();
    *fake.hook.lock().unwrap() = Some(Arc::new(move |route| {
        if route == "read" {
            seen.store(true, Ordering::SeqCst);
        }
    }));
    let reader = {
        let pairings = pairings.clone();
        tokio::spawn(async move { pairings.state().await })
    };
    while !reached.load(Ordering::SeqCst) {
        tokio::task::yield_now().await;
    }
    let canceller = {
        let pairings = pairings.clone();
        tokio::spawn(async move { pairings.cancel(view.attempt).await })
    };
    let read = reader.await.unwrap().unwrap();
    assert_eq!(read.phase, PairingPhase::Registered);
    let outcome = canceller.await.unwrap().unwrap();
    let PairingCancel::Registered(done) = outcome else {
        panic!("a stored registration answered as cancelled: {outcome:?}");
    };
    assert_eq!(done.phase, PairingPhase::Registered);
    assert_eq!(done.terminal_id, Some(fake.terminal_id));
    assert_eq!(fake.count("/cancel"), 0, "nothing told to the server");
    assert_eq!(
        load_connection_setting(&dir.0).unwrap().key_name(),
        Some(KeyName::new(fake.started.service_id, fake.terminal_id))
    );
    assert_eq!(keys.names().len(), 1, "the key stays");
    assert!(pairings.state().await.is_none());
}

#[tokio::test]
async fn a_cancel_before_the_registration_answers_cancelled() {
    let fake = Stateful::new();
    let url = serve_stateful(&fake).await;
    let dir = TempDir::new("pairing-cancel-before-store");
    let keys = Arc::new(FakeKeys::default());
    let pairings = terminal(&dir.0, &keys);
    let view = pairings
        .start(&url, "panel-1", None, anyone())
        .await
        .unwrap();
    pairings.confirm(view.attempt).await.unwrap();
    let outcome = pairings.cancel(view.attempt).await.unwrap();
    assert_eq!(outcome, PairingCancel::Cancelled);
    assert_eq!(fake.count("/cancel"), 1);
    nothing_stored(&dir.0, &keys);
}

#[tokio::test]
async fn a_confirmation_the_server_has_is_not_sent_again() {
    let fake = Stateful::new();
    let url = serve_stateful(&fake).await;
    let dir = TempDir::new("pairing-confirm-once");
    let keys = Arc::new(FakeKeys::default());
    let pairings = terminal(&dir.0, &keys);
    let view = pairings
        .start(&url, "panel-1", None, anyone())
        .await
        .unwrap();
    pairings.confirm(view.attempt).await.unwrap();
    for _ in 0..3 {
        let waiting = pairings.state().await.unwrap();
        assert_eq!(waiting.phase, PairingPhase::Confirmed);
    }
    assert_eq!(fake.count("/confirm"), 1);
}

#[tokio::test]
async fn a_lost_reveal_is_sent_again_by_the_next_read() {
    let fake = Stateful::new();
    fake.revealed.store(false, Ordering::SeqCst);
    fake.lose_next_reveal.store(true, Ordering::SeqCst);
    fake.approved.store(true, Ordering::SeqCst);
    let url = serve_stateful(&fake).await;
    let dir = TempDir::new("pairing-lost-reveal");
    let keys = Arc::new(FakeKeys::default());
    let pairings = terminal(&dir.0, &keys);
    let first = pairings
        .start(&url, "panel-1", None, anyone())
        .await
        .unwrap();
    assert_eq!(fake.count("/reveal"), 1);
    assert!(!fake.revealed.load(Ordering::SeqCst));
    let read = pairings.state().await.unwrap();
    assert_eq!(fake.count("/reveal"), 2);
    assert_eq!(read.number, first.number);
    assert_eq!(read.phase, PairingPhase::Comparing);
    {
        let bodies = fake.reveals.lock().unwrap();
        assert_eq!(bodies[0], bodies[1], "the same nonce");
    }
    let confirmed = pairings.confirm(first.attempt).await.unwrap();
    assert_eq!(confirmed.number, first.number);
    let done = pairings.state().await.unwrap();
    assert_eq!(done.phase, PairingPhase::Registered);
    // Revealed once the server has it: nothing more is sent.
    assert_eq!(fake.count("/reveal"), 2);
    assert_eq!(keys.names().len(), 1);
}

#[tokio::test]
async fn a_reveal_the_server_has_is_not_sent_again() {
    let fake = Stateful::new();
    let url = serve_stateful(&fake).await;
    let dir = TempDir::new("pairing-reveal-once");
    let keys = Arc::new(FakeKeys::default());
    let pairings = terminal(&dir.0, &keys);
    pairings
        .start(&url, "panel-1", None, anyone())
        .await
        .unwrap();
    for _ in 0..3 {
        pairings.state().await.unwrap();
    }
    assert_eq!(fake.count("/reveal"), 1);
}

/// A TLS listener whose certificate the test replaces.
struct SwapTls {
    tcp: TcpListener,
    config: Arc<Mutex<Arc<rustls::ServerConfig>>>,
}

impl axum::serve::Listener for SwapTls {
    type Io = tokio_rustls::server::TlsStream<tokio::net::TcpStream>;
    type Addr = std::net::SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            let Ok((tcp, addr)) = self.tcp.accept().await else {
                continue;
            };
            let config = self.config.lock().unwrap().clone();
            if let Ok(tls) = TlsAcceptor::from(config).accept(tcp).await {
                return (tls, addr);
            }
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.tcp.local_addr()
    }
}

#[tokio::test]
async fn another_certificate_mid_way_drops_the_pairing() {
    let (first, second) = (TempDir::new("cert-a"), TempDir::new("cert-b"));
    let a = ServerIdentity::replace(&first.0).unwrap();
    let b = ServerIdentity::replace(&second.0).unwrap();
    let config = Arc::new(Mutex::new(a.server_config(None).unwrap()));
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("https://{}", tcp.local_addr().unwrap());
    let fake = Fake::new(
        status(PairingState::AwaitingApproval, false),
        status(PairingState::Approved, false),
    );
    let router = fake.router();
    let listener = SwapTls {
        tcp,
        config: config.clone(),
    };
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });

    let dir = TempDir::new("pairing-cert");
    let keys = Arc::new(FakeKeys::default());
    let pairings = terminal(&dir.0, &keys);
    let view = pairings
        .start(&url, "panel-1", None, anyone())
        .await
        .unwrap();
    assert_eq!(view.phase, PairingPhase::Comparing);
    assert_eq!(view.number.len(), 6);
    assert_eq!(view.server_name, "fake");
    assert_eq!(
        pairings.state().await.unwrap().phase,
        PairingPhase::Comparing
    );

    *config.lock().unwrap() = b.server_config(None).unwrap();
    let read = pairings.state().await.unwrap();
    assert_eq!(read.phase, PairingPhase::Failed);
    assert_eq!(read.error.unwrap().code, ErrorCode::CertificateMismatch);
    // Ended: the user's confirmation is not sent to the new certificate.
    let sent = fake.paths().len();
    let after = pairings.confirm(view.attempt).await.unwrap();
    assert_eq!(after.phase, PairingPhase::Failed);
    assert_eq!(fake.paths().len(), sent);
    nothing_kept(&dir.0, &keys, &fake);
}

// ---- the key and the setting with an old registration ----

#[tokio::test]
async fn a_key_that_cannot_be_kept_leaves_the_old_pair() {
    let server = loopback_server().await;
    let dir = TempDir::new("pairing-set-fails");
    let keys = Arc::new(FakeKeys::default());
    let old = legacy_registration(&server, &dir.0, &keys).await;
    keys.refuse_set.store(true, Ordering::SeqCst);
    let done = pair(&terminal(&dir.0, &keys), &server, "panel-1").await;
    assert_eq!(done.phase, PairingPhase::Failed);
    let error = done.error.unwrap();
    assert_eq!(error.code, ErrorCode::StorageFailed);
    let new = error.terminal_id.unwrap();
    assert!(error.message.contains(&short_id(&new)), "{}", error.message);
    assert_eq!(done.terminal_id, Some(new));
    assert_eq!(keys.names(), vec![KeyName::from(server.core.service_id())]);
    assert_eq!(
        stored_key_name(&dir.0),
        Some(KeyName::from(server.core.service_id()))
    );
    assert!(!dir.0.join(KEY_NOTE_FILE).exists());
    let (host, connected) = next_start(&dir.0, &keys).await;
    assert_eq!(connected, Some(old));
    assert_eq!(host.unfinished_registration(), None);
}

#[tokio::test]
async fn a_setting_that_cannot_be_saved_removes_the_new_key() {
    let server = loopback_server().await;
    let dir = TempDir::new("pairing-save-fails");
    let keys = Arc::new(FakeKeys::default());
    let old = legacy_registration(&server, &dir.0, &keys).await;
    // The setting's temporary file cannot be written.
    std::fs::create_dir_all(dir.0.join("server-connection.json.tmp")).unwrap();
    let done = pair(&terminal(&dir.0, &keys), &server, "panel-1").await;
    assert_eq!(done.phase, PairingPhase::Failed);
    let error = done.error.unwrap();
    assert_eq!(error.code, ErrorCode::StorageFailed);
    assert!(error
        .message
        .contains(&short_id(&error.terminal_id.unwrap())));
    assert_eq!(keys.names(), vec![KeyName::from(server.core.service_id())]);
    assert!(!dir.0.join(KEY_NOTE_FILE).exists());
    std::fs::remove_dir(dir.0.join("server-connection.json.tmp")).unwrap();
    let (_host, connected) = next_start(&dir.0, &keys).await;
    assert_eq!(connected, Some(old));
}

#[tokio::test]
async fn a_stop_between_the_key_and_the_setting_keeps_the_old_pair() {
    let server = loopback_server().await;
    let dir = TempDir::new("pairing-stop-key");
    let keys = Arc::new(FakeKeys::default());
    let old = legacy_registration(&server, &dir.0, &keys).await;
    let storage = PairingStorage::new(dir.0.clone(), keys.clone()).stopping_at(StopAt::AfterKey);
    let pairings = TerminalPairings::with_storage(storage);
    let done = pair(&pairings, &server, "panel-1").await;
    let new = done.terminal_id.unwrap();
    assert_eq!(keys.names().len(), 2);
    assert!(dir.0.join(KEY_NOTE_FILE).exists());

    let (host, connected) = next_start(&dir.0, &keys).await;
    assert_eq!(connected, Some(old));
    assert_eq!(keys.names(), vec![KeyName::from(server.core.service_id())]);
    assert!(!dir.0.join(KEY_NOTE_FILE).exists());
    // The registration the server holds is named once, to be revoked.
    assert_eq!(host.unfinished_registration(), Some(new));
}

#[tokio::test]
async fn a_stop_after_the_setting_keeps_the_new_pair() {
    let server = loopback_server().await;
    let dir = TempDir::new("pairing-stop-setting");
    let keys = Arc::new(FakeKeys::default());
    legacy_registration(&server, &dir.0, &keys).await;
    let storage =
        PairingStorage::new(dir.0.clone(), keys.clone()).stopping_at(StopAt::AfterSetting);
    let done = pair(&TerminalPairings::with_storage(storage), &server, "panel-1").await;
    let new = done.terminal_id.unwrap();
    assert_eq!(keys.names().len(), 2);

    let (host, connected) = next_start(&dir.0, &keys).await;
    assert_eq!(connected, Some(new));
    assert_eq!(
        keys.names(),
        vec![KeyName::new(server.core.service_id(), new)]
    );
    assert!(!dir.0.join(KEY_NOTE_FILE).exists());
    assert_eq!(host.unfinished_registration(), None);
}

#[tokio::test]
async fn a_pending_clean_up_stops_the_next_pairing_until_it_is_done() {
    let server = loopback_server().await;
    let dir = TempDir::new("pairing-pending");
    let keys = Arc::new(FakeKeys::default());
    let old = legacy_registration(&server, &dir.0, &keys).await;
    keys.refuse_delete.store(true, Ordering::SeqCst);
    let pairings = terminal(&dir.0, &keys);
    let second = pair(&pairings, &server, "panel-1").await;
    // Registered and switched; the old key could not be removed.
    assert_eq!(second.phase, PairingPhase::Registered);
    let note = std::fs::read(dir.0.join(KEY_NOTE_FILE)).unwrap();

    let error = pairings
        .start(&server.url, "panel-1", None, anyone())
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::PairingCleanupPending);
    assert_eq!(std::fs::read(dir.0.join(KEY_NOTE_FILE)).unwrap(), note);
    // Not asked: the server shows no pairing.
    assert!(server.core.pairings().unwrap().is_empty());
    assert_eq!(keys.names().len(), 2);

    keys.refuse_delete.store(false, Ordering::SeqCst);
    let third = pair(&pairings, &server, "panel-1").await;
    assert_eq!(third.phase, PairingPhase::Registered, "{third:?}");
    let id = third.terminal_id.unwrap();
    assert_eq!(
        keys.names(),
        vec![KeyName::new(server.core.service_id(), id)]
    );
    assert!(!keys
        .names()
        .contains(&KeyName::from(server.core.service_id())));
    assert_ne!(Some(old), third.terminal_id);
    let (_host, connected) = next_start(&dir.0, &keys).await;
    assert_eq!(connected, Some(id));
}
