//! The HTTP [`ServerClient`] of a shared terminal (design §3-6, §3-10;
//! S9b-3).
//!
//! Before it sends its terminal key, the client asks
//! the server's identity (`GET /api/v1/identity`, which needs neither) and
//! refuses with `wrong_service` when the `serviceId` is not the configured
//! one. The status itself is then asked with the key when the client has
//! one: on the LAN it is for registered terminals only (#496 owner).
//!
//! How a revocation reaches the terminal (#485 owner): an open subscription
//! ends with `unknown_terminal` when the server could send the close frame
//! 4401. When it could not (the terminal was not reading, or the connection
//! broke first), the subscription ends with `unreachable`, like any lost
//! connection. A terminal therefore subscribes again after `unreachable`,
//! and treats `unknown_terminal` from `subscribe` (HTTP 401) as the
//! revocation confirmed: it stops reconnecting with that key and asks for a
//! new registration (the terminal's connection state, S9b-3b).
//!
//! The routes (design §5.1, S9b-4a):
//!
//! - `http://` to a loopback IP address (this computer, the S9b-3 route);
//! - `https://` to an IP address, with the server certificate's SHA-256
//!   fingerprint in the target. The TLS handshake accepts only that
//!   certificate; any other ends the connection before a request is written,
//!   as `certificate_mismatch`, so a wrong server never receives an
//!   terminal key, a subscription or a write. The
//!   `serviceId` is checked after the fingerprint, as on loopback.
//!
//! Anything else (plain HTTP to another computer, a host name, HTTPS without
//! a fingerprint) is refused by [`HttpClient::new`], before any connection.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use serde::Serialize;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::TlsConnector;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::WebSocketStream;
use url::{Host, Url};

use crate::ack_access::desktop;
use crate::alarm_server::client::{AlarmSessionToken, HistoryQuery as AlarmHistoryQuery};
use crate::alarm_server::mirror::MirrorEvent;
use crate::alarm_server::relay::{AlarmHistory, AlarmServerStatus};
use crate::alarm_server::session::{
    AlarmAckAnswer, AlarmAckRequest, AlarmLoggedOut, AlarmLogin, AlarmLoginRequest,
    AlarmLogoutRequest,
};
use crate::alarm_server::texts::AlarmTextsSet;
use crate::api::{IdentityResponse, ServerEvent, StatusResponse};
use crate::client::{AlarmEvents, EventStream, ServerClient, ValueStream};
use crate::error::{ErrorBody, ErrorCode, ServerError};
use crate::http::{
    ALARMS_ACK_PATH, ALARMS_HISTORY_PATH, ALARMS_LOGIN_PATH, ALARMS_LOGOUT_PATH,
    ALARMS_STATUS_PATH, ALARMS_STREAM_PATH, ALARMS_TEXTS_PATH, ALARM_SESSION_HEADER,
    CLOSE_UNKNOWN_TERMINAL, EVENTS_PATH, HUB_CATALOG_PATH, HUB_READ_PATH, IDENTITY_PATH,
    SEND_TIMEOUT, STATUS_PATH, TAGOUT_CHECK_PATH, TAGOUT_HISTORY_PATH, TAGOUT_PATH,
    TAGOUT_PLACE_PATH, TAGOUT_REMOVE_PATH, VALUES_PATH, WRITES_PATH,
};
use crate::hub_read::{HubCatalog, HubRead, HubReadRequest};
use crate::ids::ServiceId;
use crate::launch::SharedTarget;
use crate::relay::{WriteRequest, WriteResult, WRITE_SECTION_BOUND};
use crate::tagout::{CheckWrite, EquipmentTag, PlaceTag, RemoveTag, TagEvent, TagList, WriteCheck};
use crate::tagout_access::{TagOperator, CLAIMED_BY, TAG_CHECK_BOUND};
use crate::terminals::{unknown_terminal, TerminalKey};
use crate::tls::{
    certificate_mismatch, is_certificate_refusal, pinned_client_config, CertificateFingerprint,
};
use crate::values::{ValuesMessage, ValuesRequest};

/// The longest one request may take: status, register, or establishing a
/// subscription (status and the WebSocket handshake together). After it the
/// request is `unreachable`, so a server that accepts but never answers
/// holds neither the host nor the reconnection loop (#486 owner, Codex).
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a relayed write waits for the server's answer (S9b-5a): the
/// write holding the server's gate ([`WRITE_SECTION_BOUND`]), this write's
/// own section, and margin for waiting tag operations and the network.
/// Past it the write is `write_uncertain`, never sent again. A tag place or
/// remove waits the same (#315 T2b): it too waits for the write holding the
/// gate.
pub const WRITE_REQUEST_TIMEOUT: Duration =
    Duration::from_secs(WRITE_SECTION_BOUND.as_secs() * 2 + 6);

/// The client of a server reached over HTTP.
#[derive(Debug, Clone)]
pub struct HttpClient {
    base: Url,
    /// The server's address (the URL names an IP address, never a name).
    addr: SocketAddr,
    /// The pinned TLS config of an `https://` target.
    tls: Option<Arc<rustls::ClientConfig>>,
    service_id: ServiceId,
    key: Option<TerminalKey>,
    http: reqwest::Client,
    timeout: Duration,
    write_timeout: Duration,
}

impl HttpClient {
    pub async fn desktop_enabled(&self) -> Result<bool, ServerError> {
        self.keyed(reqwest::Method::GET, self.url(desktop::POLICY), None::<&()>)
            .await
    }
    pub async fn desktop_login(
        &self,
        username: &str,
        password: &str,
    ) -> Result<desktop::Handle, ServerError> {
        self.keyed(
            reqwest::Method::POST,
            self.url(desktop::LOGIN),
            Some(&desktop::Login {
                username: username.into(),
                password: crate::AlarmPassword::new(password),
            }),
        )
        .await
    }
    pub async fn desktop_ack(
        &self,
        request: &AlarmAckRequest,
        handle: Option<&desktop::Handle>,
    ) -> Result<AlarmAckAnswer, ServerError> {
        let actor = match handle {
            Some(h) => desktop::AckActor::Account(h.clone()),
            None => desktop::AckActor::Viewer,
        };
        self.keyed(
            reqwest::Method::POST,
            self.url(desktop::ACK),
            Some(&desktop::Ack {
                request: request.clone(),
                actor,
            }),
        )
        .await
    }
    pub async fn desktop_check(
        &self,
        handle: &desktop::Handle,
    ) -> Result<desktop::Identity, ServerError> {
        self.keyed(
            reqwest::Method::POST,
            self.url(desktop::CHECK),
            Some(handle),
        )
        .await
    }
    /// The own language of the person of `handle`, after storing `change`
    /// when given.
    pub async fn desktop_language(
        &self,
        handle: &desktop::Handle,
        change: Option<Option<crate::DisplayLocale>>,
    ) -> Result<Option<crate::DisplayLocale>, ServerError> {
        self.keyed(
            reqwest::Method::POST,
            self.url(desktop::LANGUAGE),
            Some(&desktop::Language {
                handle: handle.clone(),
                change: change.map(|locale| desktop::LanguageChange { locale }),
            }),
        )
        .await
    }
    pub async fn desktop_logout(&self, handle: &desktop::Handle) -> Result<(), ServerError> {
        self.keyed(
            reqwest::Method::POST,
            self.url(desktop::LOGOUT),
            Some(handle),
        )
        .await
    }

    pub async fn scada_ack_login(
        &self,
        request: &AlarmLoginRequest,
    ) -> Result<AlarmLogin, ServerError> {
        self.keyed(
            reqwest::Method::POST,
            self.url(crate::ack_access::LOGIN),
            Some(request),
        )
        .await
    }

    /// A client for `target`, without a terminal key yet. Accepts plain
    /// HTTP to a loopback IP address, and HTTPS to an IP address with the
    /// certificate's fingerprint (see the module docs); refuses anything
    /// else with `invalid_setting`, before any connection. Redirects are not
    /// followed, so every request (status, register, events) goes to that
    /// address.
    pub fn new(target: &SharedTarget) -> Result<Self, ServerError> {
        let route = connection_route(&target.url, target.certificate_fingerprint)?;
        let (base, ip) = (route.base, route.ip);
        let tls = match route.pin {
            Some(pin) => Some(pinned_client_config(pin)?),
            None => None,
        };
        let port = base
            .port_or_known_default()
            .ok_or_else(|| invalid(format!("{}: no port", target.url)))?;
        let http = route_http_client(tls.as_ref())?;
        Ok(Self {
            base,
            addr: SocketAddr::new(ip, port),
            tls,
            service_id: target.service_id,
            key: None,
            http,
            timeout: REQUEST_TIMEOUT,
            write_timeout: WRITE_REQUEST_TIMEOUT,
        })
    }

    /// The same client with another request time limit (tests).
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// The same client with another time limit for a relayed write and a
    /// tag operation (tests).
    pub fn with_write_timeout(mut self, timeout: Duration) -> Self {
        self.write_timeout = timeout;
        self
    }

    /// The same client sending `key`.
    pub fn with_key(mut self, key: TerminalKey) -> Self {
        self.key = Some(key);
        self
    }

    pub fn service_id(&self) -> ServiceId {
        self.service_id
    }

    /// Runs `request` within the time limit; past it, `unreachable`.
    async fn bounded<T>(
        &self,
        request: impl std::future::Future<Output = Result<T, ServerError>>,
    ) -> Result<T, ServerError> {
        self.bounded_by(self.timeout, request).await
    }

    /// Runs `request` within `limit`; past it, `unreachable`.
    async fn bounded_by<T>(
        &self,
        limit: Duration,
        request: impl std::future::Future<Output = Result<T, ServerError>>,
    ) -> Result<T, ServerError> {
        tokio::time::timeout(limit, request)
            .await
            .unwrap_or_else(|_| {
                Err(ServerError::new(
                    ErrorCode::Unreachable,
                    format!("the server at {} did not answer in time", self.base),
                ))
            })
    }

    /// The status, refused with `wrong_service` when it is another server.
    async fn verify_identity(&self) -> Result<(), ServerError> {
        let response = self
            .http
            .get(self.url(IDENTITY_PATH))
            .send()
            .await
            .map_err(|e| self.send_error(e))?;
        let identity: IdentityResponse = read_json(response).await?;
        if identity.service_id != self.service_id {
            return Err(ServerError::new(
                ErrorCode::WrongService,
                format!(
                    "the server at {} is service {}, not the configured {}",
                    self.base, identity.service_id, self.service_id
                ),
            ));
        }
        Ok(())
    }

    /// The status after the identity matched, with the key when there is
    /// one (the LAN asks for it). Checked again against the configured
    /// `serviceId`, in case the server changed in between.
    async fn verified_status(&self) -> Result<StatusResponse, ServerError> {
        self.verify_identity().await?;
        let mut request = self.http.get(self.url(STATUS_PATH));
        if let Some(key) = &self.key {
            request = request.bearer_auth(key.as_str());
        }
        let response = request.send().await.map_err(|e| self.send_error(e))?;
        let status: StatusResponse = read_json(response).await?;
        if status.service_id != self.service_id {
            return Err(ServerError::new(
                ErrorCode::WrongService,
                format!(
                    "the server at {} is service {}, not the configured {}",
                    self.base, status.service_id, self.service_id
                ),
            ));
        }
        Ok(status)
    }

    /// `certificate_mismatch` when the handshake refused the server's
    /// certificate, otherwise `unreachable`.
    fn send_error(&self, error: reqwest::Error) -> ServerError {
        if is_certificate_refusal(&error) {
            certificate_mismatch(&self.base)
        } else {
            unreachable(error)
        }
    }

    fn url(&self, path: &str) -> Url {
        let mut url = self.base.clone();
        url.set_path(path);
        url.set_query(None);
        url.set_fragment(None);
        url
    }
}

impl ServerClient for HttpClient {
    type Events = HttpEvents;
    type Values = HttpValues;
    type Alarms = HttpAlarms;

    async fn status(&self) -> Result<StatusResponse, ServerError> {
        self.bounded(self.verified_status()).await
    }

    async fn subscribe(&self) -> Result<HttpEvents, ServerError> {
        let key = self.key.as_ref().ok_or_else(unknown_terminal)?;
        self.bounded(self.open_events(key)).await
    }

    async fn tags(&self) -> Result<TagList, ServerError> {
        self.keyed(reqwest::Method::GET, self.url(TAGOUT_PATH), None::<&()>)
            .await
    }

    async fn place_tag(
        &self,
        request: &PlaceTag,
        operator: &TagOperator,
    ) -> Result<EquipmentTag, ServerError> {
        self.tag_change(
            self.url(TAGOUT_PLACE_PATH),
            request,
            operator,
            std::future::ready(Ok(())),
        )
        .await
    }

    async fn remove_tag(
        &self,
        request: &RemoveTag,
        operator: &TagOperator,
    ) -> Result<EquipmentTag, ServerError> {
        self.tag_change(
            self.url(TAGOUT_REMOVE_PATH),
            request,
            operator,
            std::future::ready(Ok(())),
        )
        .await
    }

    async fn check_write(&self, request: &CheckWrite) -> Result<WriteCheck, ServerError> {
        self.keyed(
            reqwest::Method::POST,
            self.url(TAGOUT_CHECK_PATH),
            Some(request),
        )
        .await
    }

    async fn tag_history(&self, limit: u32) -> Result<Vec<TagEvent>, ServerError> {
        let mut url = self.url(TAGOUT_HISTORY_PATH);
        url.set_query(Some(&format!("limit={limit}")));
        self.keyed(reqwest::Method::GET, url, None::<&()>).await
    }

    async fn hub_catalog(&self) -> Result<HubCatalog, ServerError> {
        self.keyed(
            reqwest::Method::GET,
            self.url(HUB_CATALOG_PATH),
            None::<&()>,
        )
        .await
    }

    async fn hub_read(&self, request: &HubReadRequest) -> Result<HubRead, ServerError> {
        self.keyed(
            reqwest::Method::POST,
            self.url(HUB_READ_PATH),
            Some(request),
        )
        .await
    }

    async fn values(&self) -> Result<HttpValues, ServerError> {
        let key = self.key.as_ref().ok_or_else(unknown_terminal)?;
        let stream = self.bounded(self.open_socket(key, VALUES_PATH)).await?;
        Ok(HttpValues {
            stream: Some(stream),
        })
    }

    async fn alarms(&self) -> Result<HttpAlarms, ServerError> {
        let key = self.key.as_ref().ok_or_else(unknown_terminal)?;
        let stream = self
            .bounded(self.open_socket(key, ALARMS_STREAM_PATH))
            .await?;
        Ok(HttpAlarms {
            stream: Some(stream),
        })
    }

    async fn alarm_history(&self, query: &AlarmHistoryQuery) -> Result<AlarmHistory, ServerError> {
        let mut url = self.url(ALARMS_HISTORY_PATH);
        let pairs = query.pairs();
        if !pairs.is_empty() {
            url.query_pairs_mut().extend_pairs(pairs);
        }
        self.keyed(reqwest::Method::GET, url, None::<&()>).await
    }

    async fn alarm_status(&self) -> Result<AlarmServerStatus, ServerError> {
        self.keyed(
            reqwest::Method::GET,
            self.url(ALARMS_STATUS_PATH),
            None::<&()>,
        )
        .await
    }

    async fn alarm_texts(&self) -> Result<Option<AlarmTextsSet>, ServerError> {
        self.keyed(
            reqwest::Method::GET,
            self.url(ALARMS_TEXTS_PATH),
            None::<&()>,
        )
        .await
    }

    async fn alarm_login(&self, request: &AlarmLoginRequest) -> Result<AlarmLogin, ServerError> {
        self.keyed(
            reqwest::Method::POST,
            self.url(ALARMS_LOGIN_PATH),
            Some(request),
        )
        .await
    }

    async fn alarm_logout(
        &self,
        request: &AlarmLogoutRequest,
        token: &AlarmSessionToken,
    ) -> Result<AlarmLoggedOut, ServerError> {
        self.keyed_session(self.url(ALARMS_LOGOUT_PATH), token, request)
            .await
    }

    async fn alarm_ack(
        &self,
        request: &AlarmAckRequest,
        token: &AlarmSessionToken,
    ) -> Result<AlarmAckAnswer, ServerError> {
        self.keyed_session(self.url(ALARMS_ACK_PATH), token, request)
            .await
    }

    /// The identity is checked first (unsent on failure). After the request
    /// may have reached the server, a lost connection, a time out or an
    /// answer that cannot be read is `write_uncertain` (design §6-4).
    async fn write(&self, request: &WriteRequest) -> Result<WriteResult, ServerError> {
        self.write_as(request, None).await
    }
}
impl HttpClient {
    /// A tag operation with its user (design `tagout-operator-identity.md`
    /// §4): the proof in `X-Scada-Desktop`, or the statement in the body's
    /// `claimedBy`. A host-checked user is the server's PC's, never sent.
    ///
    /// A tag operation waits behind the write holding the server's gate
    /// (#315 T2b, #506 owner): the write's limit, so the 10 s limit does
    /// not run out first. A longer wait settles nothing: past it the
    /// change is still `unreachable` (result unknown).
    /// Places a tag as [`ServerClient::place_tag`], started only once
    /// `start` answers (design `tagout-operator-identity.md` §4 2).
    ///
    /// `start` is awaited just before the request is handed to the
    /// connection, after the server's identity was checked; its guard (the
    /// terminal's auth lock, say) is held until the request has been handed
    /// over and released before the answer is awaited. A refusal of `start`
    /// sends nothing. So a change the guard orders (a logout) is either
    /// before the decision, and nothing is sent, or after the send started.
    pub async fn place_tag_started<G>(
        &self,
        request: &PlaceTag,
        operator: &TagOperator,
        start: impl std::future::Future<Output = Result<G, ServerError>>,
    ) -> Result<EquipmentTag, ServerError> {
        self.tag_change(self.url(TAGOUT_PLACE_PATH), request, operator, start)
            .await
    }

    /// Removes a tag as [`ServerClient::remove_tag`], started only once
    /// `start` answers ([`Self::place_tag_started`]).
    pub async fn remove_tag_started<G>(
        &self,
        request: &RemoveTag,
        operator: &TagOperator,
        start: impl std::future::Future<Output = Result<G, ServerError>>,
    ) -> Result<EquipmentTag, ServerError> {
        self.tag_change(self.url(TAGOUT_REMOVE_PATH), request, operator, start)
            .await
    }

    async fn tag_change<B: Serialize, G>(
        &self,
        url: Url,
        request: &B,
        operator: &TagOperator,
        start: impl std::future::Future<Output = Result<G, ServerError>>,
    ) -> Result<EquipmentTag, ServerError> {
        let key = self.key.as_ref().ok_or_else(unknown_terminal)?;
        let mut body = serde_json::to_value(request)
            .map_err(|e| ServerError::new(ErrorCode::InvalidRequest, e.to_string()))?;
        let mut header = None;
        match operator {
            TagOperator::Unauthenticated => {}
            TagOperator::Desktop(handle) => header = Some(handle.0.header_value()?),
            TagOperator::Claimed(claimed) => {
                let claimed = serde_json::to_value(claimed)
                    .map_err(|e| ServerError::new(ErrorCode::InvalidRequest, e.to_string()))?;
                if let Some(fields) = body.as_object_mut() {
                    fields.insert(CLAIMED_BY.to_owned(), claimed);
                }
            }
            TagOperator::Host(_) => {
                return Err(ServerError::new(
                    ErrorCode::InvalidRequest,
                    "a host-checked user is not sent to a shared server",
                ))
            }
        }
        self.bounded_by(self.write_timeout, async {
            self.verify_identity().await?;
            let mut builder = self.http.post(url).bearer_auth(key.as_str());
            if let Some(header) = header {
                builder = builder.header(desktop::HEADER, header);
            }
            let bytes = serde_json::to_vec(&body)
                .map_err(|e| ServerError::new(ErrorCode::InvalidRequest, e.to_string()))?;
            let (body, handed) = HandOffBody::new(bytes);
            let builder = builder
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(reqwest::Body::wrap(body));
            // The decision to send and the hand-over of the whole request to
            // the connection under `start`'s guard (§4-2); the answer awaited
            // without it. The guard is released once the connection took the
            // body's only chunk after the headers (it asks for more, or drops
            // the body at the declared length), or when the send ended first
            // (failed, or answered). Not at the first poll of the send, which
            // may still be connecting (3b review). A hand-over that does not
            // come within TAG_CHECK_BOUND is abandoned before the guard is
            // released, so a logout never waits longer.
            let guard = start.await?;
            let (sending, early) =
                hand_over(Box::pin(builder.send()), handed, TAG_CHECK_BOUND).await;
            drop(guard);
            let response = match (sending, early) {
                (_, Some(sent)) => sent,
                (Some(sending), None) => sending.await,
                (None, None) => return Err(hand_over_lost(&self.base)),
            }
            .map_err(|e| self.send_error(e))?;
            read_json(response).await
        })
        .await
    }

    pub async fn write_as(
        &self,
        request: &WriteRequest,
        handle: Option<&desktop::Handle>,
    ) -> Result<WriteResult, ServerError> {
        let key = self.key.as_ref().ok_or_else(unknown_terminal)?;
        self.bounded(self.verify_identity()).await?;
        let sent = async {
            let mut builder = self
                .http
                .post(self.url(WRITES_PATH))
                .bearer_auth(key.as_str());
            if let Some(handle) = handle {
                builder = builder.header(desktop::HEADER, handle.0.header_value()?)
            }
            let response = builder
                .json(request)
                .send()
                .await
                .map_err(|e| self.write_send_error(e))?;
            read_write_answer(response).await
        };
        self.write_answer_within(sent).await
    }

    /// A write as [`Self::write_as`], started only once `start` answers:
    /// the order of a tag change ([`Self::place_tag_started`], design
    /// `tagout-operator-identity.md` §4 2) for the shared terminal's write
    /// in operation, so a logout, a role change or a revoked permission
    /// either comes before the decision to send, and nothing is sent, or
    /// after the request was handed to the connection.
    ///
    /// The outer `Err` is `start`'s refusal: nothing was sent. Before it,
    /// the server's identity is checked (unsent on failure, as
    /// [`Self::write_as`]). `start`'s guard is held until the whole request
    /// was handed to the connection or the send ended, at most
    /// [`TAG_CHECK_BOUND`]; a hand-over not made by then is abandoned before
    /// the guard is released and is `write_uncertain` (part of the request
    /// may have reached the server). The answer is awaited without the
    /// guard, within the write's limit counted from the send's start.
    pub async fn write_started<G, E>(
        &self,
        request: &WriteRequest,
        handle: Option<&desktop::Handle>,
        start: impl std::future::Future<Output = Result<G, E>>,
    ) -> Result<Result<WriteResult, ServerError>, E> {
        let prepared = async {
            let key = self.key.as_ref().ok_or_else(unknown_terminal)?;
            let mut builder = self
                .http
                .post(self.url(WRITES_PATH))
                .bearer_auth(key.as_str());
            if let Some(handle) = handle {
                builder = builder.header(desktop::HEADER, handle.0.header_value()?)
            }
            let bytes = serde_json::to_vec(request)
                .map_err(|e| ServerError::new(ErrorCode::InvalidRequest, e.to_string()))?;
            self.bounded(self.verify_identity()).await?;
            let (body, handed) = HandOffBody::new(bytes);
            let builder = builder
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(reqwest::Body::wrap(body));
            Ok((builder, handed))
        };
        let (builder, handed) = match prepared.await {
            Ok(prepared) => prepared,
            Err(error) => return Ok(Err(error)),
        };
        let guard = start.await?;
        Ok(self
            .handed_write(Box::pin(builder.send()), handed, guard)
            .await)
    }

    /// The send of [`Self::write_started`] once `start` answered: `guard`
    /// released at the hand-over (or the send's end), or after the send was
    /// abandoned past [`TAG_CHECK_BOUND`] (`write_uncertain`).
    async fn handed_write<F, G>(
        &self,
        sending: std::pin::Pin<Box<F>>,
        handed: tokio::sync::oneshot::Receiver<()>,
        guard: G,
    ) -> Result<WriteResult, ServerError>
    where
        F: std::future::Future<Output = reqwest::Result<reqwest::Response>>,
    {
        let sent = async {
            let (sending, early) = hand_over(sending, handed, TAG_CHECK_BOUND).await;
            drop(guard);
            let response = match (sending, early) {
                (_, Some(sent)) => sent,
                (Some(sending), None) => sending.await,
                (None, None) => {
                    return Err(write_uncertain(format!(
                        "the write to {} was not handed over in time and was abandoned",
                        self.base
                    )))
                }
            }
            .map_err(|e| self.write_send_error(e))?;
            read_write_answer(response).await
        };
        self.write_answer_within(sent).await
    }

    /// `sent` within the write's limit; past it, `write_uncertain`.
    async fn write_answer_within(
        &self,
        sent: impl std::future::Future<Output = Result<WriteResult, ServerError>>,
    ) -> Result<WriteResult, ServerError> {
        tokio::time::timeout(self.write_timeout, sent)
            .await
            .unwrap_or_else(|_| {
                Err(write_uncertain(format!(
                    "the server at {} did not answer the write in time",
                    self.base
                )))
            })
    }

    /// A write's send that failed: refused certificate and no connection
    /// are unsent; anything later may have reached the server.
    fn write_send_error(&self, e: reqwest::Error) -> ServerError {
        if is_certificate_refusal(&e) {
            certificate_mismatch(&self.base)
        } else if e.is_connect() {
            unreachable(e)
        } else {
            write_uncertain(e)
        }
    }
}

/// The server's answer to a write: its result, its error envelope, or
/// `write_uncertain` when it cannot be read.
async fn read_write_answer(response: reqwest::Response) -> Result<WriteResult, ServerError> {
    let status = response.status();
    let body = response.bytes().await.map_err(write_uncertain)?;
    if status == StatusCode::OK {
        return serde_json::from_slice(&body).map_err(write_uncertain);
    }
    match serde_json::from_slice::<ErrorBody>(&body) {
        Ok(ErrorBody { error }) => Err(error),
        Err(_) => Err(write_uncertain(format!(
            "HTTP {status} without the server's error envelope"
        ))),
    }
}

impl HttpClient {
    /// One request with the terminal key, after the `serviceId` matched,
    /// within the time limit (#315 T1b).
    ///
    /// A placement or removal that runs out of time or loses its connection
    /// after it was sent is `unreachable` although the server may have
    /// recorded it: the terminal reads the tags again ([`ServerClient::tags`]
    /// or the subscription) before it says whether the tag holds.
    async fn keyed<B: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        method: reqwest::Method,
        url: Url,
        body: Option<&B>,
    ) -> Result<T, ServerError> {
        self.keyed_within(self.timeout, method, url, body).await
    }

    /// [`Self::keyed`] within `limit`.
    /// A `POST` with the terminal key and a person's alarm session token
    /// in `X-Alarm-Session` (a sensitive header, #480 P6b-3). Sent once.
    async fn keyed_session<B: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        url: Url,
        token: &AlarmSessionToken,
        body: &B,
    ) -> Result<T, ServerError> {
        let key = self.key.as_ref().ok_or_else(unknown_terminal)?;
        let session = token.header_value()?;
        self.bounded_by(self.timeout, async {
            self.verify_identity().await?;
            let response = self
                .http
                .post(url)
                .bearer_auth(key.as_str())
                .header(ALARM_SESSION_HEADER, session)
                .json(body)
                .send()
                .await
                .map_err(|e| self.send_error(e))?;
            read_json(response).await
        })
        .await
    }

    async fn keyed_within<B: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        limit: Duration,
        method: reqwest::Method,
        url: Url,
        body: Option<&B>,
    ) -> Result<T, ServerError> {
        let key = self.key.as_ref().ok_or_else(unknown_terminal)?;
        self.bounded_by(limit, async {
            self.verify_identity().await?;
            let mut request = self.http.request(method, url).bearer_auth(key.as_str());
            if let Some(body) = body {
                request = request.json(body);
            }
            let response = request.send().await.map_err(|e| self.send_error(e))?;
            read_json(response).await
        })
        .await
    }

    async fn open_events(&self, key: &TerminalKey) -> Result<HttpEvents, ServerError> {
        let stream = self.open_socket(key, EVENTS_PATH).await?;
        Ok(HttpEvents {
            stream: Some(stream),
        })
    }

    /// A WebSocket to `path` with the terminal key, after the `serviceId`
    /// matched.
    async fn open_socket(
        &self,
        key: &TerminalKey,
        path: &str,
    ) -> Result<WebSocketStream<Box<dyn Io>>, ServerError> {
        self.verify_identity().await?;

        let mut url = self.url(path);
        let scheme = if self.tls.is_some() { "wss" } else { "ws" };
        url.set_scheme(scheme)
            .map_err(|()| ServerError::new(ErrorCode::Internal, "cannot form the ws URL"))?;
        let mut request = url
            .as_str()
            .into_client_request()
            .map_err(|e| invalid(e.to_string()))?;
        let bearer = HeaderValue::from_str(&format!("Bearer {}", key.as_str()))
            .map_err(|_| invalid("the terminal key is not a valid header value"))?;
        request
            .headers_mut()
            .insert(tungstenite::http::header::AUTHORIZATION, bearer);
        let stream = self.connect_stream().await?;
        match tokio_tungstenite::client_async(request, stream).await {
            Ok((stream, _)) => Ok(stream),
            Err(tungstenite::Error::Http(response)) => Err(error_from_body(
                response.status().as_u16(),
                response.body().as_deref().unwrap_or_default(),
            )),
            Err(e) => Err(unreachable(e)),
        }
    }
}

impl HttpClient {
    /// A connection to the server for the subscription: TCP, then TLS with
    /// the pin on an `https://` target. A refused certificate is
    /// `certificate_mismatch`, before the WebSocket request is written.
    async fn connect_stream(&self) -> Result<Box<dyn Io>, ServerError> {
        open_connection(self.addr, self.tls.as_ref(), &self.base).await
    }
}

/// The reqwest client of a route: no proxy, no redirects, and the pinned
/// TLS config on an `https://` route. Shared with the alarm server's client
/// (#480 P6b-1a).
pub(crate) fn route_http_client(
    tls: Option<&Arc<rustls::ClientConfig>>,
) -> Result<reqwest::Client, ServerError> {
    // No redirects: a redirect would resend a code or a key to a
    // destination whose address and serviceId were never checked
    // (#485 Codex).
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none());
    if let Some(tls) = tls {
        builder = builder.tls_backend_preconfigured(rustls::ClientConfig::clone(tls));
    }
    builder
        .build()
        .map_err(|e| ServerError::new(ErrorCode::Internal, format!("http client: {e}")))
}

/// A connection to `addr` for a WebSocket: TCP, then TLS with the pin when
/// `tls` is given. A refused certificate is `certificate_mismatch`, before
/// anything is written. Shared with the alarm server's client (#480 P6b-1a).
pub(crate) async fn open_connection(
    addr: SocketAddr,
    tls: Option<&Arc<rustls::ClientConfig>>,
    base: &Url,
) -> Result<Box<dyn Io>, ServerError> {
    let tcp = TcpStream::connect(addr).await.map_err(unreachable)?;
    let _ = tcp.set_nodelay(true);
    let Some(tls) = tls else {
        return Ok(Box::new(tcp));
    };
    let name = ServerName::IpAddress(addr.ip().into());
    match TlsConnector::from(Arc::clone(tls)).connect(name, tcp).await {
        Ok(stream) => Ok(Box::new(stream)),
        Err(e) if is_certificate_refusal(&e) => Err(certificate_mismatch(base)),
        Err(e) => Err(unreachable(e)),
    }
}

/// The connection under a subscription: plain TCP (loopback) or TLS (LAN).
pub(crate) trait Io: AsyncRead + AsyncWrite + Unpin + Send + std::fmt::Debug {}

impl<T: AsyncRead + AsyncWrite + Unpin + Send + std::fmt::Debug> Io for T {}

/// The events of an HTTP subscription.
#[derive(Debug)]
pub struct HttpEvents {
    stream: Option<WebSocketStream<Box<dyn Io>>>,
}

impl EventStream for HttpEvents {
    async fn next_event(&mut self) -> Result<Option<ServerEvent>, ServerError> {
        loop {
            let Some(stream) = self.stream.as_mut() else {
                return Ok(None);
            };
            let message = match stream.next().await {
                Some(Ok(message)) => message,
                Some(Err(e)) => {
                    self.stream = None;
                    return Err(unreachable(e));
                }
                None => {
                    self.stream = None;
                    return Err(ServerError::new(
                        ErrorCode::Unreachable,
                        "the subscription closed without a close frame",
                    ));
                }
            };
            match message {
                Message::Text(text) => {
                    return serde_json::from_str(text.as_str()).map(Some).map_err(|e| {
                        ServerError::new(ErrorCode::Internal, format!("bad event: {e}"))
                    });
                }
                Message::Close(frame) => {
                    self.stream = None;
                    let revoked =
                        frame.is_some_and(|f| f.code == CloseCode::from(CLOSE_UNKNOWN_TERMINAL));
                    return if revoked {
                        Err(unknown_terminal())
                    } else {
                        Ok(None)
                    };
                }
                Message::Binary(_) | Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
            }
        }
    }
}

/// The alarm subscription over HTTP (#480 P6b-1b). Ends like the events:
/// `None` at a normal close, `unknown_terminal` at close 4401.
#[derive(Debug)]
pub struct HttpAlarms {
    stream: Option<WebSocketStream<Box<dyn Io>>>,
}

impl AlarmEvents for HttpAlarms {
    async fn next_event(&mut self) -> Result<Option<MirrorEvent>, ServerError> {
        loop {
            let Some(stream) = self.stream.as_mut() else {
                return Ok(None);
            };
            let message = match stream.next().await {
                Some(Ok(message)) => message,
                Some(Err(e)) => {
                    self.stream = None;
                    return Err(unreachable(e));
                }
                None => {
                    self.stream = None;
                    return Err(ServerError::new(
                        ErrorCode::Unreachable,
                        "the alarm subscription closed without a close frame",
                    ));
                }
            };
            match message {
                Message::Text(text) => {
                    return serde_json::from_str(text.as_str()).map(Some).map_err(|e| {
                        ServerError::new(ErrorCode::Internal, format!("bad alarm frame: {e}"))
                    });
                }
                Message::Close(frame) => {
                    self.stream = None;
                    let revoked =
                        frame.is_some_and(|f| f.code == CloseCode::from(CLOSE_UNKNOWN_TERMINAL));
                    return if revoked {
                        Err(unknown_terminal())
                    } else {
                        Ok(None)
                    };
                }
                Message::Binary(_) | Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
            }
        }
    }
}

/// The values subscription over HTTP (PR-R2).
#[derive(Debug)]
pub struct HttpValues {
    stream: Option<WebSocketStream<Box<dyn Io>>>,
}

impl ValueStream for HttpValues {
    async fn want(&mut self, tags: Vec<String>) -> Result<(), ServerError> {
        let Some(stream) = self.stream.as_mut() else {
            return Err(ServerError::new(
                ErrorCode::Unreachable,
                "the values subscription has ended",
            ));
        };
        let text = serde_json::to_string(&ValuesRequest::Want { tags })
            .map_err(|e| ServerError::new(ErrorCode::Internal, e.to_string()))?;
        match tokio::time::timeout(SEND_TIMEOUT, stream.send(Message::Text(text.into()))).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => {
                self.stream = None;
                Err(unreachable(e))
            }
            Err(_) => {
                self.stream = None;
                Err(unreachable(
                    "the server did not take the wanted tags in time",
                ))
            }
        }
    }

    async fn next_message(&mut self) -> Result<Option<ValuesMessage>, ServerError> {
        loop {
            let Some(stream) = self.stream.as_mut() else {
                return Ok(None);
            };
            let message = match stream.next().await {
                Some(Ok(message)) => message,
                Some(Err(e)) => {
                    self.stream = None;
                    return Err(unreachable(e));
                }
                None => {
                    self.stream = None;
                    return Err(ServerError::new(
                        ErrorCode::Unreachable,
                        "the values subscription closed without a close frame",
                    ));
                }
            };
            match message {
                Message::Text(text) => {
                    return serde_json::from_str(text.as_str()).map(Some).map_err(|e| {
                        ServerError::new(ErrorCode::Internal, format!("bad values frame: {e}"))
                    });
                }
                Message::Close(frame) => {
                    self.stream = None;
                    let revoked =
                        frame.is_some_and(|f| f.code == CloseCode::from(CLOSE_UNKNOWN_TERMINAL));
                    return if revoked {
                        Err(unknown_terminal())
                    } else {
                        Ok(None)
                    };
                }
                Message::Binary(_) | Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
            }
        }
    }
}

pub(crate) async fn read_json<T: DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T, ServerError> {
    let status = response.status();
    let body = response.bytes().await.map_err(unreachable)?;
    if status == StatusCode::OK {
        serde_json::from_slice(&body)
            .map_err(|e| ServerError::new(ErrorCode::Internal, format!("bad response: {e}")))
    } else {
        Err(error_from_body(status.as_u16(), &body))
    }
}

/// The error envelope of a refused request, or `internal` when the body is
/// not one (another program answering on the port).
fn error_from_body(status: u16, body: &[u8]) -> ServerError {
    match serde_json::from_slice::<ErrorBody>(body) {
        Ok(ErrorBody { error }) => error,
        Err(_) => ServerError::new(
            ErrorCode::Internal,
            format!("HTTP {status} without the server's error envelope"),
        ),
    }
}

/// The address and the pin a connection to `url` would use.
pub(crate) struct ConnectionRoute {
    pub(crate) base: Url,
    pub(crate) ip: IpAddr,
    /// `Some` for `https://` (TLS pinned to it), `None` for loopback `http://`.
    pub(crate) pin: Option<CertificateFingerprint>,
}

/// The route rules of [`HttpClient::new`], without connecting: plain HTTP to
/// a loopback IP address, or HTTPS to an IP address with the certificate's
/// fingerprint. The terminal's setting is checked with the same rules before
/// it is stored, so a setting the next start would refuse is never saved
/// over the current one (#497 owner).
pub(crate) fn connection_route(
    url: &str,
    fingerprint: Option<CertificateFingerprint>,
) -> Result<ConnectionRoute, ServerError> {
    let base = Url::parse(url).map_err(|e| invalid(format!("{url}: {e}")))?;
    let ip = match base.host() {
        Some(Host::Ipv4(ip)) => IpAddr::V4(ip),
        Some(Host::Ipv6(ip)) => IpAddr::V6(ip),
        // A name, `localhost` included, may resolve elsewhere (hosts file,
        // DNS): only an address is checked as an address (#485 owner).
        Some(Host::Domain(_)) | None => {
            return Err(invalid(format!(
                "{url}: the server must be given by its IP address"
            )))
        }
    };
    let pin = match (base.scheme(), fingerprint) {
        ("http", None) if ip.is_loopback() => None,
        ("http", None) => {
            return Err(invalid(format!(
                "{url}: another computer needs https with the certificate fingerprint; plain http is for this computer only"
            )))
        }
        ("http", Some(_)) => {
            return Err(invalid(format!(
                "{url}: a certificate fingerprint needs an https URL"
            )))
        }
        ("https", Some(pin)) => Some(pin),
        ("https", None) => {
            return Err(invalid(format!(
                "{url}: https needs the server certificate's fingerprint"
            )))
        }
        _ => {
            return Err(invalid(format!(
                "{url}: the server URL must be http or https"
            )))
        }
    };
    Ok(ConnectionRoute { base, ip, pin })
}

fn invalid(message: impl Into<String>) -> ServerError {
    ServerError::new(ErrorCode::InvalidSetting, message)
}

fn write_uncertain(e: impl std::fmt::Display) -> ServerError {
    ServerError::new(
        ErrorCode::WriteUncertain,
        format!("the answer to the write was lost; whether the Hub applied it is unknown: {e}"),
    )
}

pub(crate) fn unreachable(e: impl std::fmt::Display) -> ServerError {
    ServerError::new(ErrorCode::Unreachable, e.to_string())
}

/// Waits, within `bound`, for the body to be handed over or the send to end
/// first. Answers the send still to await (`None` once abandoned) and its
/// result if it ended. Past `bound` the send is dropped here, before the
/// caller releases its guard: whether part of it reached the server is not
/// known ([`hand_over_lost`] for a tag change, `write_uncertain` for a
/// write).
async fn hand_over<F, T>(
    mut sending: std::pin::Pin<Box<F>>,
    handed: tokio::sync::oneshot::Receiver<()>,
    bound: Duration,
) -> (Option<std::pin::Pin<Box<F>>>, Option<T>)
where
    F: std::future::Future<Output = T>,
{
    let waited = tokio::time::timeout(bound, async {
        tokio::select! {
            biased;
            sent = sending.as_mut() => Some(sent),
            _ = handed => None,
        }
    })
    .await;
    match waited {
        Ok(Some(sent)) => (None, Some(sent)),
        Ok(None) => (Some(sending), None),
        Err(_) => {
            drop(sending);
            (None, None)
        }
    }
}

/// A tag change whose request was not handed to the connection in time and
/// was abandoned: the result is not known (the window reads the tags again).
fn hand_over_lost(base: &Url) -> ServerError {
    ServerError::new(
        ErrorCode::Unreachable,
        format!("the request to {base} was not handed over in time and was abandoned; read the tags again"),
    )
}

/// The body of a tag change or a shared terminal's write started under a
/// guard: one chunk of a known length, and a signal that resolves (sent, or
/// dropped with the body) once the connection took the chunk, that is,
/// when the whole request is handed to the connection (design
/// `tagout-operator-identity.md` §4-2).
struct HandOffBody {
    chunk: Option<bytes::Bytes>,
    len: u64,
    handed: Option<tokio::sync::oneshot::Sender<()>>,
}

impl HandOffBody {
    fn new(bytes: Vec<u8>) -> (Self, tokio::sync::oneshot::Receiver<()>) {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let len = bytes.len() as u64;
        (
            Self {
                chunk: Some(bytes.into()),
                len,
                handed: Some(tx),
            },
            rx,
        )
    }
}

impl http_body::Body for HandOffBody {
    type Data = bytes::Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<http_body::Frame<Self::Data>, Self::Error>>> {
        if let Some(chunk) = self.chunk.take() {
            return std::task::Poll::Ready(Some(Ok(http_body::Frame::data(chunk))));
        }
        if let Some(handed) = self.handed.take() {
            let _ = handed.send(());
        }
        std::task::Poll::Ready(None)
    }

    fn is_end_stream(&self) -> bool {
        self.chunk.is_none() && self.handed.is_none()
    }

    fn size_hint(&self) -> http_body::SizeHint {
        http_body::SizeHint::with_exact(if self.chunk.is_some() { self.len } else { 0 })
    }
}

#[cfg(test)]
mod hand_off_tests {
    use super::HandOffBody;
    use tokio::io::AsyncReadExt;
    use tokio::sync::oneshot::error::TryRecvError;

    /// Polls the body for one frame: `true` a chunk, `false` the end.
    fn poll_once(body: &mut HandOffBody) -> bool {
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        match http_body::Body::poll_frame(std::pin::Pin::new(body), &mut cx) {
            std::task::Poll::Ready(Some(Ok(_))) => true,
            std::task::Poll::Ready(None) => false,
            other => panic!("{other:?}"),
        }
    }

    /// Not handed over before the connection takes the chunk; handed over
    /// when it asks for more, or drops the body once its declared length
    /// is reached (hyper does), never before.
    #[test]
    fn the_hand_over_follows_the_connection_taking_the_chunk() {
        let (mut body, mut handed) = HandOffBody::new(b"{}".to_vec());
        assert_eq!(http_body::Body::size_hint(&body).exact(), Some(2));
        assert_eq!(handed.try_recv(), Err(TryRecvError::Empty));
        assert!(poll_once(&mut body));
        assert_eq!(handed.try_recv(), Err(TryRecvError::Empty));
        assert!(!poll_once(&mut body));
        assert_eq!(handed.try_recv(), Ok(()));

        let (mut body, mut handed) = HandOffBody::new(b"{}".to_vec());
        assert!(poll_once(&mut body));
        drop(body);
        assert_eq!(handed.try_recv(), Err(TryRecvError::Closed));
    }

    /// A hand-over that does not come within the bound drops the send
    /// before the guard is released (3b review).
    #[tokio::test(start_paused = true)]
    async fn a_stuck_hand_over_drops_the_send_within_the_bound() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        struct Dropped(Arc<AtomicBool>);
        impl Drop for Dropped {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let dropped = Arc::new(AtomicBool::new(false));
        let marker = Dropped(Arc::clone(&dropped));
        let sending = Box::pin(async move {
            let _marker = marker;
            std::future::pending::<()>().await
        });
        let (_tx, handed) = tokio::sync::oneshot::channel();
        let started = tokio::time::Instant::now();
        let (rest, early) =
            super::hand_over(sending, handed, std::time::Duration::from_secs(5)).await;
        assert!(rest.is_none() && early.is_none());
        assert!(dropped.load(Ordering::SeqCst), "the send is dropped");
        assert_eq!(started.elapsed(), std::time::Duration::from_secs(5));
    }

    /// A write whose request is not handed over within the bound is dropped
    /// before the guard is released, and its result is not known
    /// (`write_uncertain`: part of it may have reached the server).
    #[tokio::test(start_paused = true)]
    async fn a_write_not_handed_over_in_time_is_dropped_before_the_guard_and_uncertain() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        struct Dropped(Arc<AtomicBool>);
        impl Drop for Dropped {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        /// Released only after the send was dropped.
        struct Guard(Arc<AtomicBool>, Arc<AtomicBool>);
        impl Drop for Guard {
            fn drop(&mut self) {
                assert!(self.0.load(Ordering::SeqCst), "the send dropped first");
                self.1.store(true, Ordering::SeqCst);
            }
        }
        let client = super::HttpClient::new(&crate::launch::SharedTarget {
            url: "http://127.0.0.1:9/".into(),
            service_id: crate::ids::ServiceId::generate(),
            certificate_fingerprint: None,
        })
        .unwrap();
        let dropped = Arc::new(AtomicBool::new(false));
        let released = Arc::new(AtomicBool::new(false));
        let marker = Dropped(Arc::clone(&dropped));
        let sending = Box::pin(async move {
            let _marker = marker;
            std::future::pending::<reqwest::Result<reqwest::Response>>().await
        });
        let (_tx, handed) = tokio::sync::oneshot::channel();
        let guard = Guard(Arc::clone(&dropped), Arc::clone(&released));
        let started = tokio::time::Instant::now();
        let error = client
            .handed_write(sending, handed, guard)
            .await
            .unwrap_err();
        assert_eq!(error.code, crate::error::ErrorCode::WriteUncertain);
        assert!(released.load(Ordering::SeqCst));
        assert_eq!(started.elapsed(), super::TAG_CHECK_BOUND);
        assert!(super::TAG_CHECK_BOUND < super::WRITE_REQUEST_TIMEOUT);
    }

    /// Over a connection, the hand-over resolves and the peer receives the
    /// whole declared body.
    #[tokio::test]
    async fn a_handed_over_body_reaches_the_peer_whole() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let (body, handed) = HandOffBody::new(b"{\"a\":1}".to_vec());
        let send = tokio::spawn(async move {
            reqwest::Client::new()
                .post(url)
                .body(reqwest::Body::wrap(body))
                .send()
                .await
        });
        let (mut socket, _) = listener.accept().await.unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(10), handed)
            .await
            .expect("handed over")
            .ok();
        let mut request = Vec::new();
        let mut buf = [0; 1024];
        while !request.ends_with(b"{\"a\":1}") {
            let n = socket.read(&mut buf).await.unwrap();
            assert!(n > 0);
            request.extend_from_slice(&buf[..n]);
        }
        let text = String::from_utf8_lossy(&request).to_ascii_lowercase();
        assert!(text.contains("content-length: 7"), "{text}");
        send.abort();
    }
}
