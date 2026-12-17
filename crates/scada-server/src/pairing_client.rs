//! The shared terminal's side of a pairing (段階 3 A2, design §5.4.3,
//! §5.4.5).
//!
//! [`TerminalPairing`] asks one server for a pairing and follows it:
//!
//! - The first contact is a TLS handshake only, accepting any certificate
//!   and recording its fingerprint (the received fingerprint). Every request
//!   after it, the pairing's first `POST` included, is pinned to that
//!   fingerprint; another certificate drops the pairing
//!   (`certificate_mismatch`). Loopback's plain HTTP has no certificate: the
//!   fingerprint is 32 zero bytes, and none is stored.
//! - Until the terminal's user confirms the number, nothing is stored and no
//!   route needing a terminal key is sent: only the pairing routes are ever
//!   called. A key before the confirmation, or a `registered` state before
//!   it, is a server that does not follow the pairing: the pairing is
//!   dropped and the key neither used nor stored (`pairing_protocol`).
//! - The 2 minutes are counted on the terminal's clock from the start, not
//!   from the server's `expiresInSecs`.
//!
//! [`TerminalPairings`] holds this terminal's one pairing and stores the
//! registration with its setting through [`PairingStorage`] once the key
//! arrives after the confirmation. The connection uses it from the next
//! start (S9b §3 の 4).

use std::fmt;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::net::TcpStream;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::TlsConnector;
use url::Url;

use crate::error::{ErrorCode, ServerError};
use crate::http::PAIRINGS_PATH;
use crate::http_client::{connection_route, read_json, unreachable, REQUEST_TIMEOUT};
use crate::ids::{PairingId, ServiceId, TerminalId};
use crate::link::{SharedKeys, StoredRegistration};
use crate::pairing::{
    format_pairing_number, pairing_commitment, pairing_number, PairingBytes, PairingReveal,
    PairingStart, PairingStarted, PairingState, PairingStatus, PairingToken, LOOPBACK_FINGERPRINT,
    PAIRING_LIFETIME, PAIRING_PROTO,
};
use crate::pairing_keys::{short_id, NewRegistration, PairingStorage};
use crate::terminals::{random, valid_name};
use crate::tls::{
    certificate_mismatch, first_contact_client_config, is_certificate_refusal,
    pinned_client_config, CertificateFingerprint,
};

/// Where the terminal's pairing stands, as its screen shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PairingPhase {
    /// The numbers are to be compared; the user has not confirmed yet.
    Comparing,
    /// The user confirmed; the server's approval is awaited.
    Confirmed,
    /// Registered, and the key and setting stored: the next start connects.
    Registered,
    /// Ended without a registration kept (`error` says why).
    Failed,
}

/// What the webview reads: the number, the server's name, the short
/// `serviceId`, the states and the seconds left. Never the nonces, the
/// token, the key or the fingerprint (design §5.4.5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingView {
    /// This terminal's own generation of the pairing: a new one for every
    /// start (never sent to the server). Confirming and cancelling name it,
    /// so a screen left over from an earlier pairing never acts on the one
    /// that replaced it (design §5.4.5).
    pub attempt: u64,
    pub phase: PairingPhase,
    /// 6 digits ([`format_pairing_number`]).
    pub number: String,
    pub server_name: String,
    /// The last 8 digits of the server's `serviceId`.
    pub service_short: String,
    /// The server's state as last read (shown small, §5.4.7).
    pub server_state: PairingState,
    /// On the terminal's clock.
    pub seconds_left: u64,
    /// Why the pairing failed, or the last poll's error while it goes on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ServerError>,
    /// The registered terminal (also on a failure after registration: the
    /// one to revoke).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_id: Option<TerminalId>,
}

/// What ending a pairing did (design §5.4.5): it was cancelled, or a read
/// that came first had already stored its registration (the key and the
/// setting stay; cancelling took nothing back). Never the key or the token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum PairingCancel {
    Cancelled,
    /// The registered pairing's view (`phase` `registered`, `terminal_id`).
    Registered(PairingView),
}

/// The time source of the terminal's 2 minutes (a fake one in tests).
pub type PairingClock = Arc<dyn Fn() -> Instant + Send + Sync>;

pub type PermitFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// Who asked for a pairing, kept with it from the request to the storing of
/// its registration (server-settings-permission design §4). The host gives
/// it; this crate knows no logins.
pub trait PairingPermit: Send + Sync {
    /// Whether the pairing may still go on, or the host's reason.
    fn check(&self) -> PermitFuture<'_, Result<(), String>>;

    /// Runs `store` with the permission held until it is done, or answers
    /// `pairing_not_permitted` without starting it. `store` makes no
    /// request, so nothing waits for a server under the permission's lock.
    fn store<'a>(
        &'a self,
        store: PermitFuture<'a, Result<(), ServerError>>,
    ) -> PermitFuture<'a, Result<(), ServerError>>;
}

/// The pairing routes of one server, pinned to the received fingerprint.
#[derive(Debug, Clone)]
struct PairingHttp {
    base: Url,
    http: reqwest::Client,
}

impl PairingHttp {
    fn new(url: &str, pin: Option<CertificateFingerprint>) -> Result<Self, ServerError> {
        let route = connection_route(url, pin)?;
        // No redirects: every request goes to the address checked here. No
        // kept connections: every request makes its own handshake, so each
        // one is checked against the pin (a certificate that changes
        // mid-way drops the pairing).
        let mut builder = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .pool_max_idle_per_host(0);
        if let Some(pin) = route.pin {
            let tls = pinned_client_config(pin)?;
            builder = builder.tls_backend_preconfigured(rustls::ClientConfig::clone(&tls));
        }
        let http = builder
            .build()
            .map_err(|e| ServerError::new(ErrorCode::Internal, format!("http client: {e}")))?;
        Ok(Self {
            base: route.base,
            http,
        })
    }

    fn url(&self, path: &str) -> Url {
        let mut url = self.base.clone();
        url.set_path(path);
        url.set_query(None);
        url.set_fragment(None);
        url
    }

    async fn send<T: DeserializeOwned>(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<T, ServerError> {
        let exchange = async {
            let response = request.send().await.map_err(|e| {
                if is_certificate_refusal(&e) {
                    certificate_mismatch(&self.base)
                } else {
                    unreachable(e)
                }
            })?;
            read_json(response).await
        };
        tokio::time::timeout(REQUEST_TIMEOUT, exchange)
            .await
            .unwrap_or_else(|_| {
                Err(ServerError::new(
                    ErrorCode::Unreachable,
                    format!("the server at {} did not answer in time", self.base),
                ))
            })
    }

    async fn start(&self, body: &PairingStart) -> Result<PairingStarted, ServerError> {
        self.send(self.http.post(self.url(PAIRINGS_PATH)).json(body))
            .await
    }

    async fn post<B: Serialize>(
        &self,
        id: PairingId,
        token: &PairingToken,
        action: &str,
        body: Option<&B>,
    ) -> Result<PairingStatus, ServerError> {
        let mut request = self
            .http
            .post(self.url(&format!("{PAIRINGS_PATH}/{id}/{action}")))
            .header("authorization", format!("Pairing {}", token.as_str()));
        if let Some(body) = body {
            request = request.json(body);
        }
        self.send(request).await
    }

    async fn status(
        &self,
        id: PairingId,
        token: &PairingToken,
    ) -> Result<PairingStatus, ServerError> {
        self.send(
            self.http
                .get(self.url(&format!("{PAIRINGS_PATH}/{id}")))
                .header("authorization", format!("Pairing {}", token.as_str())),
        )
        .await
    }
}

/// The first contact of an `https://` server: a TLS handshake accepting any
/// certificate, closed without a request. The fingerprint of the
/// certificate it presented. `None` for loopback's `http://`.
async fn first_contact(url: &str) -> Result<Option<CertificateFingerprint>, ServerError> {
    crate::launch::validate_url(url)?;
    if url.starts_with("http://") {
        // The route rules (loopback only) are checked by `PairingHttp`.
        connection_route(url, None)?;
        return Ok(None);
    }
    // Any fingerprint checks the route; the real one is read below.
    let route = connection_route(url, Some(CertificateFingerprint::of(b"")))?;
    let port = route
        .base
        .port_or_known_default()
        .ok_or_else(|| ServerError::new(ErrorCode::InvalidSetting, format!("{url}: no port")))?;
    let addr = SocketAddr::new(route.ip, port);
    let handshake = async {
        let tcp = TcpStream::connect(addr).await.map_err(unreachable)?;
        let connector = TlsConnector::from(first_contact_client_config()?);
        let tls = connector
            .connect(ServerName::IpAddress(route.ip.into()), tcp)
            .await
            .map_err(unreachable)?;
        let (_, connection) = tls.get_ref();
        connection
            .peer_certificates()
            .and_then(|chain| chain.first())
            .map(|der| CertificateFingerprint::of(der))
            .ok_or_else(|| {
                ServerError::new(
                    ErrorCode::Unreachable,
                    format!("the server at {url} presented no certificate"),
                )
            })
    };
    tokio::time::timeout(REQUEST_TIMEOUT, handshake)
        .await
        .unwrap_or_else(|_| {
            Err(ServerError::new(
                ErrorCode::Unreachable,
                format!("the server at {url} did not answer in time"),
            ))
        })
        .map(Some)
}

/// How a pairing ended.
#[derive(Debug, Clone)]
enum End {
    Registered(TerminalId),
    Failed(ServerError),
}

/// One pairing of this terminal with one server.
pub struct TerminalPairing {
    http: PairingHttp,
    url: String,
    fingerprint: Option<CertificateFingerprint>,
    pairing_id: PairingId,
    token: PairingToken,
    service_id: ServiceId,
    server_name: String,
    number: String,
    began: Instant,
    /// The terminal's user pressed "matches the server's screen" (the
    /// terminal's own confirmation, never set by the server's answers).
    confirmed: bool,
    /// The server's last answer said it has this terminal's confirmation;
    /// while it has not, a read sends the confirmation again.
    server_confirmed: bool,
    server_state: PairingState,
    /// This terminal's nonce, kept only until the server has taken it (its
    /// state moved past `AwaitingReveal`) or the pairing ended; a reveal that
    /// did not arrive is sent again by a read with it (the same nonce, so the
    /// same number).
    nonce: Option<[u8; 32]>,
    /// The last poll's error while the pairing goes on (`unreachable`).
    hiccup: Option<ServerError>,
    end: Option<End>,
    /// Set by [`TerminalPairings`] (0 for a pairing started on its own).
    attempt: u64,
}

impl fmt::Debug for TerminalPairing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TerminalPairing")
            .field("url", &self.url)
            .field("pairing_id", &self.pairing_id)
            .field("service_id", &self.service_id)
            .field("confirmed", &self.confirmed)
            .field("server_state", &self.server_state)
            .field("end", &self.end)
            .finish_non_exhaustive()
    }
}

impl TerminalPairing {
    /// Asks the server at `url` for a pairing and reveals this terminal's
    /// nonce. `now` starts the terminal's 2 minutes. An error before the
    /// server answered the request is returned; a pairing the server ends
    /// at once comes back ended (see [`Self::view`]).
    pub async fn start(url: &str, name: &str, now: Instant) -> Result<Self, ServerError> {
        let name = valid_name(name)?;
        let fingerprint = first_contact(url).await?;
        let fp = fingerprint.map_or(LOOPBACK_FINGERPRINT, |f| *f.as_bytes());
        let http = PairingHttp::new(url, fingerprint)?;
        let mut nonce = [0u8; 32];
        random(&mut nonce)?;
        let started = http
            .start(&PairingStart {
                proto: PAIRING_PROTO,
                terminal_name: name.clone(),
                commitment: PairingBytes(pairing_commitment(&fp, &nonce)),
            })
            .await?;
        let number = pairing_number(
            &fp,
            started.service_id,
            started.pairing_id,
            &name,
            &nonce,
            &started.server_nonce.0,
        );
        let mut pairing = Self {
            http,
            url: url.to_owned(),
            fingerprint,
            pairing_id: started.pairing_id,
            token: started.pairing_token,
            service_id: started.service_id,
            server_name: started.server_name,
            number: format_pairing_number(number),
            began: now,
            confirmed: false,
            server_confirmed: false,
            server_state: PairingState::AwaitingReveal,
            nonce: Some(nonce),
            hiccup: None,
            end: None,
            attempt: 0,
        };
        let revealed = pairing.reveal().await;
        // A key cannot be kept before the confirmation.
        let _ = pairing.take_answer(revealed);
        Ok(pairing)
    }

    /// Reveals the kept nonce (the server accepts it only while it awaits it).
    async fn reveal(&self) -> Result<PairingStatus, ServerError> {
        let Some(nonce) = self.nonce else {
            return Err(ServerError::new(
                ErrorCode::Internal,
                "the nonce was already given up",
            ));
        };
        self.http
            .post(
                self.pairing_id,
                &self.token,
                "reveal",
                Some(&PairingReveal {
                    terminal_nonce: PairingBytes(nonce),
                }),
            )
            .await
    }

    pub fn service_id(&self) -> ServiceId {
        self.service_id
    }

    pub fn is_open(&self) -> bool {
        self.end.is_none()
    }

    /// Reads the server's state. A registration (only after the
    /// confirmation) is returned to be stored. A confirmation the server
    /// has not received (its POST was lost) is sent again, only while
    /// `permit` (none for a host without one) stands: otherwise the pairing
    /// is cancelled on the server too, so it registers nothing.
    pub async fn poll(
        &mut self,
        clock: &PairingClock,
        permit: Option<&dyn PairingPermit>,
    ) -> Option<StoredRegistration> {
        if !self.is_open() || self.time_out(clock()).await {
            return None;
        }
        let answer = self.http.status(self.pairing_id, &self.token).await;
        if let Some(registration) = self.answered(answer, clock).await {
            return Some(registration);
        }
        // A reveal that never arrived: the server still awaits it.
        if self.is_open()
            && self.server_state == PairingState::AwaitingReveal
            && self.nonce.is_some()
        {
            let answer = self.reveal().await;
            if let Some(registration) = self.answered(answer, clock).await {
                return Some(registration);
            }
        }
        let waiting = matches!(
            self.server_state,
            PairingState::AwaitingApproval | PairingState::Approved
        );
        if self.is_open() && self.confirmed && !self.server_confirmed && waiting {
            if let Some(permit) = permit {
                if let Err(reason) = permit.check().await {
                    self.cancel().await;
                    self.fail(ServerError::new(ErrorCode::PairingNotPermitted, reason));
                    return None;
                }
            }
            let answer = self
                .http
                .post::<()>(self.pairing_id, &self.token, "confirm", None)
                .await;
            return self.answered(answer, clock).await;
        }
        None
    }

    /// The terminal's user saw the same number on both screens: sets the
    /// terminal's confirmation and tells the server.
    pub async fn confirm(&mut self, clock: &PairingClock) -> Option<StoredRegistration> {
        if !self.is_open() || self.time_out(clock()).await {
            return None;
        }
        self.confirmed = true;
        let answer = self
            .http
            .post::<()>(self.pairing_id, &self.token, "confirm", None)
            .await;
        self.answered(answer, clock).await
    }

    /// Takes the answer of a round trip unless the terminal's 2 minutes
    /// ended while it was under way (then it is dropped unused).
    async fn answered(
        &mut self,
        answer: Result<PairingStatus, ServerError>,
        clock: &PairingClock,
    ) -> Option<StoredRegistration> {
        // A registration that came after the 2 minutes is not kept; when
        // the server made it, the terminal to revoke is named.
        let made = answer.as_ref().ok().and_then(|status| status.terminal_id);
        if self.time_out_with(clock(), made).await {
            return None;
        }
        self.take_answer(answer)
    }

    /// The user cancelled (or the window closed): tells the server, best
    /// effort, and ends the pairing.
    pub async fn cancel(&mut self) {
        self.nonce = None;
        if self.is_open() {
            self.end = Some(End::Failed(ServerError::new(
                ErrorCode::PairingUnknown,
                "the pairing was cancelled on this terminal",
            )));
            let _ = self
                .http
                .post::<()>(self.pairing_id, &self.token, "cancel", None)
                .await;
        }
    }

    /// The stored registration (after [`TerminalPairings`] kept it).
    fn registered(&mut self, terminal: TerminalId) {
        self.nonce = None;
        self.end = Some(End::Registered(terminal));
    }

    fn fail(&mut self, error: ServerError) {
        self.nonce = None;
        self.end = Some(End::Failed(error));
    }

    /// Past the terminal's 2 minutes: ends the pairing and tells the server
    /// (best effort).
    async fn time_out(&mut self, now: Instant) -> bool {
        self.time_out_with(now, None).await
    }

    /// The same, naming the terminal the server registered meanwhile.
    async fn time_out_with(&mut self, now: Instant, made: Option<TerminalId>) -> bool {
        if now.saturating_duration_since(self.began) < PAIRING_LIFETIME {
            return false;
        }
        self.cancel().await;
        self.fail(match made {
            Some(id) => {
                let short = short_id(&id);
                ServerError::new(
                    ErrorCode::PairingExpired,
                    format!(
                        "the 2 minutes of the pairing were over on this terminal, so the registration that arrived late was not kept; revoke terminal {short} on the server and pair again"
                    ),
                )
                .with_terminal(id)
            }
            None => ServerError::new(
                ErrorCode::PairingExpired,
                "the 2 minutes of the pairing are over on this terminal; ask for a pairing again",
            ),
        });
        true
    }

    fn seconds_left(&self, now: Instant) -> u64 {
        PAIRING_LIFETIME
            .saturating_sub(now.saturating_duration_since(self.began))
            .as_secs()
    }

    /// Takes one answer of the server (design §5.4.5 の 3, 4).
    fn take_answer(
        &mut self,
        answer: Result<PairingStatus, ServerError>,
    ) -> Option<StoredRegistration> {
        let status = match answer {
            Ok(status) => status,
            // A lost answer: the pairing goes on until its 2 minutes.
            Err(error) if error.code == ErrorCode::Unreachable => {
                self.hiccup = Some(error);
                return None;
            }
            // `certificate_mismatch` included: another certificate drops
            // the pairing.
            Err(error) => {
                self.fail(error);
                return None;
            }
        };
        self.hiccup = None;
        let keyed = status.terminal_key.is_some() || status.terminal_id.is_some();
        let registered = status.state == PairingState::Registered;
        if ((keyed || registered) && !self.confirmed) || keyed != registered {
            // Dropped with the key unused (`status` goes out of scope).
            self.fail(ServerError::new(
                ErrorCode::PairingProtocol,
                "the server's answer does not follow the pairing (a key before this terminal confirmed the number); nothing was kept",
            ));
            return None;
        }
        self.server_state = status.state;
        if status.state != PairingState::AwaitingReveal {
            self.nonce = None;
        }
        self.server_confirmed = status.terminal_confirmed;
        let ended = |code, message: &str| ServerError::new(code, message);
        match status.state {
            PairingState::AwaitingReveal
            | PairingState::AwaitingApproval
            | PairingState::Approved => None,
            PairingState::Registered => match (status.terminal_id, status.terminal_key) {
                (Some(terminal_id), Some(terminal_key)) => Some(StoredRegistration {
                    terminal_id,
                    terminal_key,
                }),
                _ => None,
            },
            PairingState::Refused => {
                self.fail(ended(
                    ErrorCode::PairingRefused,
                    "the server's operator refused the pairing",
                ));
                None
            }
            PairingState::Expired => {
                self.fail(ended(
                    ErrorCode::PairingExpired,
                    "the pairing's 2 minutes are over on the server",
                ));
                None
            }
            PairingState::Mismatch => {
                self.fail(ended(
                    ErrorCode::PairingMismatch,
                    "the server did not receive what this terminal sent (another device may be in between)",
                ));
                None
            }
            PairingState::Cancelled | PairingState::Superseded => {
                self.fail(ended(
                    ErrorCode::PairingUnknown,
                    "the server closed the pairing; ask for a pairing again",
                ));
                None
            }
            PairingState::Failed => {
                self.fail(ended(
                    status.reason.unwrap_or(ErrorCode::Internal),
                    "the server could not register this terminal",
                ));
                None
            }
        }
    }

    /// What the webview reads.
    pub fn view(&self, now: Instant) -> PairingView {
        let (phase, error, terminal_id) = match &self.end {
            None if self.confirmed => (PairingPhase::Confirmed, self.hiccup.clone(), None),
            None => (PairingPhase::Comparing, self.hiccup.clone(), None),
            Some(End::Registered(id)) => (PairingPhase::Registered, None, Some(*id)),
            Some(End::Failed(error)) => {
                (PairingPhase::Failed, Some(error.clone()), error.terminal_id)
            }
        };
        PairingView {
            attempt: self.attempt,
            phase,
            number: self.number.clone(),
            server_name: self.server_name.clone(),
            service_short: short_id(&self.service_id),
            server_state: self.server_state,
            seconds_left: if self.end.is_none() {
                self.seconds_left(now)
            } else {
                0
            },
            error,
            terminal_id,
        }
    }
}

/// A pairing with the permission it was asked with.
struct Permitted {
    pairing: TerminalPairing,
    permit: Arc<dyn PairingPermit>,
}

/// This terminal's one pairing and the storing of its registration (the
/// commands `server_pairing_*`, Editor only).
pub struct TerminalPairings {
    storage: PairingStorage,
    current: tokio::sync::Mutex<Option<Permitted>>,
    /// The last [`PairingView::attempt`] given (counted under `current`'s
    /// lock).
    attempts: std::sync::atomic::AtomicU64,
    clock: PairingClock,
}

impl fmt::Debug for TerminalPairings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TerminalPairings")
            .field("storage", &self.storage)
            .finish_non_exhaustive()
    }
}

impl TerminalPairings {
    pub fn new(dir: std::path::PathBuf, keys: SharedKeys) -> Self {
        Self::with_storage(PairingStorage::new(dir, keys))
    }

    pub fn with_storage(storage: PairingStorage) -> Self {
        Self {
            storage,
            current: tokio::sync::Mutex::new(None),
            attempts: std::sync::atomic::AtomicU64::new(0),
            clock: Arc::new(Instant::now),
        }
    }

    /// The same with another clock (tests).
    pub fn with_clock(mut self, clock: PairingClock) -> Self {
        self.clock = clock;
        self
    }

    pub fn storage(&self) -> &PairingStorage {
        &self.storage
    }

    /// Asks `url` for a pairing as `name`, ending the open one first. Not
    /// started while the last registration's clean-up is pending
    /// (`pairing_cleanup_pending`), nor when this terminal is already
    /// registered with the same server and its key is accepted
    /// (`registered_with`: the `serviceId` of the running link while
    /// connected; `already_registered`, design §5.4.8). `permit` stays with
    /// this pairing only.
    pub async fn start(
        &self,
        url: &str,
        name: &str,
        registered_with: Option<ServiceId>,
        permit: Arc<dyn PairingPermit>,
    ) -> Result<PairingView, ServerError> {
        let mut current = self.current.lock().await;
        if let Some(open) = current.as_mut() {
            open.pairing.cancel().await;
        }
        *current = None;
        self.storage.settle().await?;
        let mut pairing = TerminalPairing::start(url, name, (self.clock)()).await?;
        if registered_with == Some(pairing.service_id()) {
            pairing.cancel().await;
            return Err(ServerError::new(
                ErrorCode::AlreadyRegistered,
                "this terminal is registered with this server and its key is accepted; revoke it on the server first",
            ));
        }
        pairing.attempt = self
            .attempts
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            + 1;
        let view = pairing.view((self.clock)());
        *current = Some(Permitted { pairing, permit });
        Ok(view)
    }

    /// The pairing's state after reading the server's (`None` without one).
    pub async fn state(&self) -> Option<PairingView> {
        let mut current = self.current.lock().await;
        let Permitted { pairing, permit } = current.as_mut()?;
        if let Some(registration) = pairing.poll(&self.clock, Some(permit.as_ref())).await {
            self.keep(pairing, permit.as_ref(), registration).await;
        }
        Some(pairing.view((self.clock)()))
    }

    /// The permission of the pairing `attempt`, to check before its
    /// confirmation is sent (`pairing_unknown` as in [`Self::confirm`]).
    pub async fn permit(&self, attempt: u64) -> Result<Arc<dyn PairingPermit>, ServerError> {
        let current = self.current.lock().await;
        let open = current.as_ref().ok_or_else(no_pairing)?;
        if open.pairing.attempt != attempt {
            return Err(replaced());
        }
        Ok(open.permit.clone())
    }

    /// The terminal's user confirmed the number of the pairing `attempt`
    /// (its [`PairingView::attempt`]). Compared under the lock: another
    /// pairing (the one shown was replaced) is left as it is
    /// (`pairing_unknown`).
    pub async fn confirm(&self, attempt: u64) -> Result<PairingView, ServerError> {
        let mut current = self.current.lock().await;
        let Permitted { pairing, permit } = current.as_mut().ok_or_else(no_pairing)?;
        if pairing.attempt != attempt {
            return Err(replaced());
        }
        if let Some(registration) = pairing.confirm(&self.clock).await {
            self.keep(pairing, permit.as_ref(), registration).await;
        }
        Ok(pairing.view((self.clock)()))
    }

    /// Ends the pairing `attempt` (the user cancelled or closed the window).
    /// Without a pairing nothing is to end; another pairing (the one shown
    /// was replaced) is left as it is (`pairing_unknown`). When a read that
    /// took the lock first already stored the registration, nothing is taken
    /// back and the answer says so ([`PairingCancel::Registered`]), so the
    /// screen never shows a kept registration as cancelled.
    pub async fn cancel(&self, attempt: u64) -> Result<PairingCancel, ServerError> {
        let mut current = self.current.lock().await;
        let Some(Permitted { pairing, .. }) = current.as_mut() else {
            return Ok(PairingCancel::Cancelled);
        };
        if pairing.attempt != attempt {
            return Err(replaced());
        }
        let outcome = if matches!(pairing.end, Some(End::Registered(_))) {
            PairingCancel::Registered(pairing.view((self.clock)()))
        } else {
            pairing.cancel().await;
            PairingCancel::Cancelled
        };
        *current = None;
        Ok(outcome)
    }

    async fn keep(
        &self,
        pairing: &mut TerminalPairing,
        permit: &dyn PairingPermit,
        registration: StoredRegistration,
    ) {
        let terminal = registration.terminal_id;
        let new = NewRegistration {
            url: pairing.url.clone(),
            service_id: pairing.service_id,
            certificate_fingerprint: pairing.fingerprint,
            registration,
        };
        match permit.store(Box::pin(self.storage.store(&new))).await {
            Ok(()) => pairing.registered(terminal),
            Err(error) if error.code == ErrorCode::PairingNotPermitted => {
                pairing.fail(error.with_terminal(terminal));
            }
            Err(error) => pairing.fail(error),
        }
    }
}

fn no_pairing() -> ServerError {
    ServerError::new(
        ErrorCode::PairingUnknown,
        "this terminal has no pairing; ask for one",
    )
}

fn replaced() -> ServerError {
    ServerError::new(
        ErrorCode::PairingUnknown,
        "this pairing was replaced by another; read the pairing again",
    )
}

#[cfg(test)]
mod tests;
