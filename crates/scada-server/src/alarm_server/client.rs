//! The read-key client of the alarm server (#480 P6b-1a, design
//! `docs/design/runtime/alarm-server-connection.md` §2, §3.2–§3.4, §5.1,
//! §5.3).
//!
//! [`AlarmServerTarget`] is the server's one setting: the URL, the
//! certificate fingerprint and the read key `al_…`. The URL follows the route
//! rules of the terminal's own client ([`connection_route`]): plain HTTP to a
//! loopback IP address, or HTTPS to an IP address with the fingerprint (the
//! certificate is pinned, not checked against a CA). A refused certificate
//! fails before anything is written, so the key never reaches another
//! listener.
//!
//! [`AlarmServerClient`] reads with the key only: the status, the snapshot,
//! the history, the catch-up events, the applied definitions and the stream.
//! Human sessions, ACK, `PUT` and takeover come in later stages. The key goes
//! in the `Authorization` header only, never in a URL, an error or a
//! `Debug` output.
//!
//! The errors stay module-local ([`AlarmClientError`]); mapping them to the
//! server's `ErrorCode` (`alarm_key_invalid` and others) is P6b-1b.

use std::fmt;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::{HeaderMap, ETAG};
use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::WebSocketStream;
use url::Url;

use super::catchup::{fold_events, CatchUpPage, EventCursor};
use super::wire::{
    AppliedVersion, ErrorBody, EventsResponse, HistoryResponse, PublicStatus, Snapshot,
    StatusDetail, StreamMessage, DEFINITIONS_PATH_PREFIX, EVENTS_PATH, HISTORY_PATH, SNAPSHOT_PATH,
    STATUS_DETAIL_PATH, STATUS_PATH, STREAM_PATH,
};
use crate::error::{ErrorCode, ServerError};
use crate::http_client::{
    connection_route, open_connection, route_http_client, Io, REQUEST_TIMEOUT,
};
use crate::tls::CertificateFingerprint;
use crate::tls::{certificate_mismatch, is_certificate_refusal, pinned_client_config};

/// The first wait before reconnecting the stream (design §5.1).
pub(crate) const RECONNECT_FIRST: Duration = Duration::from_secs(1);
/// The longest wait before reconnecting the stream (design §5.1).
pub(crate) const RECONNECT_MAX: Duration = Duration::from_secs(30);

/// WebSocket close code of a key that is no longer valid (upstream
/// `CLOSE_UNAUTHORIZED`).
const CLOSE_POLICY_VIOLATION: u16 = 1008;

/// The read key `al_…` (scope `alarm.read`). `Debug` does not show it, and
/// it is only ever written into the `Authorization` header.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ReadKey(String);

impl ReadKey {
    /// A key that can be sent as `Bearer <key>`: not empty, visible ASCII
    /// only. The refusal does not repeat the key.
    pub(crate) fn new(key: impl Into<String>) -> Result<Self, AlarmClientError> {
        let key = key.into();
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(AlarmClientError::InvalidSetting(
                "the alarm server read key must be non-empty visible ASCII".into(),
            ));
        }
        Ok(Self(key))
    }

    fn bearer(&self) -> Result<HeaderValue, AlarmClientError> {
        let mut value = HeaderValue::from_str(&format!("Bearer {}", self.0)).map_err(|_| {
            AlarmClientError::InvalidSetting("the read key is not a valid header value".into())
        })?;
        value.set_sensitive(true);
        Ok(value)
    }
}

impl fmt::Debug for ReadKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ReadKey(<redacted>)")
    }
}

/// Where the alarm server is and how it is read: checked with the route
/// rules before any connection.
#[derive(Debug, Clone)]
pub(crate) struct AlarmServerTarget {
    base: Url,
    addr: SocketAddr,
    fingerprint: Option<CertificateFingerprint>,
    read_key: ReadKey,
}

impl AlarmServerTarget {
    pub(crate) fn new(
        url: &str,
        fingerprint: Option<CertificateFingerprint>,
        read_key: ReadKey,
    ) -> Result<Self, AlarmClientError> {
        let route = connection_route(url, fingerprint)
            .map_err(|e| AlarmClientError::InvalidSetting(e.message))?;
        let port = route
            .base
            .port_or_known_default()
            .ok_or_else(|| AlarmClientError::InvalidSetting(format!("{}: no port", route.base)))?;
        Ok(Self {
            addr: SocketAddr::new(route.ip, port),
            base: route.base,
            fingerprint: route.pin,
            read_key,
        })
    }

    pub(crate) fn url(&self) -> &Url {
        &self.base
    }

    pub(crate) fn fingerprint(&self) -> Option<CertificateFingerprint> {
        self.fingerprint
    }
}

/// Why a read of the alarm server failed. No variant carries the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AlarmClientError {
    /// The setting breaks the route rules (or the key cannot be a header).
    InvalidSetting(String),
    /// 401 or 403 on a read-key request (the WebSocket upgrade included), or
    /// the stream closed with 1008: the key is revoked or lost
    /// `alarm.read`. Not retried until the setting is saved again.
    KeyInvalid,
    /// The TLS pin refused the certificate; nothing was sent.
    CertificateMismatch,
    /// No connection, or no answer in time.
    Unreachable(String),
    /// The stream ended. `retry` is true for 1001, 1013, other codes and a
    /// lost connection (1008 is [`Self::KeyInvalid`]).
    Closed {
        code: Option<u16>,
        reason: String,
        retry: bool,
    },
    /// An error answer of the alarm server, kept as it came.
    Upstream {
        status: u16,
        kind: String,
        message: Option<String>,
    },
    /// A body that does not parse as the expected shape.
    Malformed(String),
}

impl fmt::Display for AlarmClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSetting(message) => write!(f, "invalid alarm server setting: {message}"),
            Self::KeyInvalid => f.write_str("the alarm server refused the read key"),
            Self::CertificateMismatch => f.write_str(
                "the alarm server presented another certificate than the configured fingerprint; nothing was sent",
            ),
            Self::Unreachable(message) => write!(f, "the alarm server is unreachable: {message}"),
            Self::Closed { code, reason, .. } => match code {
                Some(code) => write!(f, "the alarm stream closed ({code}): {reason}"),
                None => write!(f, "the alarm stream ended: {reason}"),
            },
            Self::Upstream {
                status,
                kind,
                message,
            } => match message {
                Some(message) => write!(f, "the alarm server answered {status} {kind}: {message}"),
                None => write!(f, "the alarm server answered {status} {kind}"),
            },
            Self::Malformed(message) => {
                write!(f, "unexpected answer from the alarm server: {message}")
            }
        }
    }
}

impl std::error::Error for AlarmClientError {}

impl AlarmClientError {
    /// Whether the stream should be opened again after a wait.
    pub(crate) fn retry(&self) -> bool {
        match self {
            Self::Closed { retry, .. } => *retry,
            Self::Unreachable(_) | Self::Malformed(_) | Self::Upstream { .. } => true,
            Self::InvalidSetting(_) | Self::KeyInvalid | Self::CertificateMismatch => false,
        }
    }

    fn from_route(error: ServerError) -> Self {
        match error.code {
            ErrorCode::CertificateMismatch => Self::CertificateMismatch,
            _ => Self::Unreachable(error.message),
        }
    }
}

/// The filters of `GET /api/v1/alarms/history`: only the fields upstream
/// accepts (an unknown field is a 400 there).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct HistoryQuery {
    /// At or after, UNIX milliseconds.
    pub(crate) from: Option<i64>,
    /// Before, UNIX milliseconds.
    pub(crate) to: Option<i64>,
    pub(crate) kind: Option<String>,
    pub(crate) alarm: Option<String>,
    pub(crate) project: Option<String>,
    /// Older than this serial number (the cursor of the next page).
    pub(crate) before: Option<i64>,
    pub(crate) limit: Option<u32>,
}

impl HistoryQuery {
    fn pairs(&self) -> Vec<(&'static str, String)> {
        let mut pairs = Vec::new();
        let mut put = |name, value: Option<String>| {
            if let Some(value) = value {
                pairs.push((name, value));
            }
        };
        put("from", self.from.map(|v| v.to_string()));
        put("to", self.to.map(|v| v.to_string()));
        put("kind", self.kind.clone());
        put("alarm", self.alarm.clone());
        put("project", self.project.clone());
        put("before", self.before.map(|v| v.to_string()));
        put("limit", self.limit.map(|v| v.to_string()));
        pairs
    }
}

/// What `GET /api/v1/definitions/{hubId}` said.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DefinitionsRead {
    /// The applied version and its `ETag`.
    Applied {
        version: Box<AppliedVersion>,
        etag: String,
    },
    /// 404 `not_applied`: nothing applied yet (a normal state).
    NotApplied,
    /// 404 `unknown_hub`: the alarm server is set up for another Hub.
    UnknownHub,
}

/// The alarm server read with the read key.
#[derive(Debug, Clone)]
pub(crate) struct AlarmServerClient {
    target: AlarmServerTarget,
    tls: Option<Arc<rustls::ClientConfig>>,
    http: reqwest::Client,
    timeout: Duration,
}

impl AlarmServerClient {
    pub(crate) fn new(target: AlarmServerTarget) -> Result<Self, AlarmClientError> {
        let tls = match target.fingerprint {
            Some(pin) => Some(
                pinned_client_config(pin)
                    .map_err(|e| AlarmClientError::InvalidSetting(e.message))?,
            ),
            None => None,
        };
        let http = route_http_client(tls.as_ref())
            .map_err(|e| AlarmClientError::InvalidSetting(e.message))?;
        Ok(Self {
            target,
            tls,
            http,
            timeout: REQUEST_TIMEOUT,
        })
    }

    pub(crate) fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub(crate) fn target(&self) -> &AlarmServerTarget {
        &self.target
    }

    /// `GET /api/v1/status`, without the key ("does it answer").
    pub(crate) async fn status(&self) -> Result<PublicStatus, AlarmClientError> {
        let response = self.send(self.url(STATUS_PATH), false).await?;
        read_json(response).await
    }

    /// `GET /api/v1/status/detail`.
    pub(crate) async fn status_detail(&self) -> Result<StatusDetail, AlarmClientError> {
        let response = self.send(self.url(STATUS_DETAIL_PATH), true).await?;
        read_json(response).await
    }

    /// `GET /api/v1/alarms/snapshot`.
    pub(crate) async fn snapshot(&self) -> Result<Snapshot, AlarmClientError> {
        let response = self.send(self.url(SNAPSHOT_PATH), true).await?;
        read_json(response).await
    }

    /// `GET /api/v1/alarms/history`, newest first.
    pub(crate) async fn history(
        &self,
        query: &HistoryQuery,
    ) -> Result<HistoryResponse, AlarmClientError> {
        let mut url = self.url(HISTORY_PATH);
        let pairs = query.pairs();
        if !pairs.is_empty() {
            url.query_pairs_mut().extend_pairs(pairs);
        }
        let response = self.send(url, true).await?;
        read_json(response).await
    }

    /// `GET /api/v1/alarms/events` after `cursor` (`None`: from the
    /// beginning of the current history), folded with the cursor. A page
    /// that does not fit the cursor is [`AlarmClientError::Malformed`].
    pub(crate) async fn events(
        &self,
        cursor: Option<&EventCursor>,
        limit: Option<u32>,
    ) -> Result<CatchUpPage, AlarmClientError> {
        let mut url = self.url(EVENTS_PATH);
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(cursor) = cursor {
                pairs.append_pair("after", &cursor.to_string());
            }
            if let Some(limit) = limit {
                pairs.append_pair("limit", &limit.to_string());
            }
        }
        if url.query() == Some("") {
            url.set_query(None);
        }
        let response = self.send(url, true).await?;
        let body: EventsResponse = read_json(response).await?;
        fold_events(cursor, body)
            .map_err(|e| AlarmClientError::Malformed(format!("events page: {e:?}")))
    }

    /// `GET /api/v1/definitions/{hubId}`.
    pub(crate) async fn definitions(
        &self,
        hub_id: &str,
    ) -> Result<DefinitionsRead, AlarmClientError> {
        let mut url = self.url(DEFINITIONS_PATH_PREFIX.trim_end_matches('/'));
        url.path_segments_mut()
            .map_err(|()| AlarmClientError::Malformed("cannot form the definitions URL".into()))?
            .push(hub_id);
        let response = self.send(url, true).await?;
        match response.status() {
            StatusCode::OK => {
                let etag = etag(response.headers())?;
                let version: AppliedVersion = read_json(response).await?;
                Ok(DefinitionsRead::Applied {
                    version: Box::new(version),
                    etag,
                })
            }
            StatusCode::NOT_FOUND => {
                let error = read_error(StatusCode::NOT_FOUND, response).await;
                match &error {
                    AlarmClientError::Upstream { kind, .. } if kind == "not_applied" => {
                        Ok(DefinitionsRead::NotApplied)
                    }
                    AlarmClientError::Upstream { kind, .. } if kind == "unknown_hub" => {
                        Ok(DefinitionsRead::UnknownHub)
                    }
                    _ => Err(error),
                }
            }
            status => Err(read_error(status, response).await),
        }
    }

    /// Opens WebSocket `/api/v1/alarms/stream` with the key. A refused
    /// certificate fails before the upgrade request is written; 401 and 403
    /// on the upgrade are [`AlarmClientError::KeyInvalid`].
    pub(crate) async fn open_stream(&self) -> Result<AlarmStream, AlarmClientError> {
        let mut url = self.url(STREAM_PATH);
        let scheme = if self.tls.is_some() { "wss" } else { "ws" };
        url.set_scheme(scheme)
            .map_err(|()| AlarmClientError::Malformed("cannot form the ws URL".into()))?;
        let mut request = url
            .as_str()
            .into_client_request()
            .map_err(|e| AlarmClientError::InvalidSetting(e.to_string()))?;
        request.headers_mut().insert(
            tungstenite::http::header::AUTHORIZATION,
            self.target.read_key.bearer()?,
        );
        let opened = async {
            let io = open_connection(self.target.addr, self.tls.as_ref(), &self.target.base)
                .await
                .map_err(AlarmClientError::from_route)?;
            match tokio_tungstenite::client_async(request, io).await {
                Ok((stream, _)) => Ok(AlarmStream {
                    stream: Some(stream),
                }),
                Err(tungstenite::Error::Http(response)) => {
                    let status = response.status().as_u16();
                    Err(error_from_status(
                        status,
                        response.body().as_deref().unwrap_or_default(),
                    ))
                }
                Err(e) => Err(AlarmClientError::Unreachable(e.to_string())),
            }
        };
        tokio::time::timeout(self.timeout, opened)
            .await
            .unwrap_or_else(|_| Err(self.late()))
    }

    fn url(&self, path: &str) -> Url {
        let mut url = self.target.base.clone();
        url.set_path(path);
        url.set_query(None);
        url.set_fragment(None);
        url
    }

    fn late(&self) -> AlarmClientError {
        AlarmClientError::Unreachable(format!(
            "the alarm server at {} did not answer in time",
            self.target.base
        ))
    }

    /// One `GET`, with the key when `keyed`, within the time limit. 401 and
    /// 403 are [`AlarmClientError::KeyInvalid`]; other statuses are left to
    /// the caller.
    ///
    /// The limit is reqwest's per-request timeout, which stays in force until
    /// the body has been read: a server that sends the headers and then
    /// stalls the body cannot hold [`read_json`] past it (#541 Codex). The
    /// outer `tokio` timeout only bounds the wait for the headers.
    async fn send(&self, url: Url, keyed: bool) -> Result<reqwest::Response, AlarmClientError> {
        let mut request = self.http.get(url).timeout(self.timeout);
        if keyed {
            request = request.header(
                reqwest::header::AUTHORIZATION,
                self.target.read_key.bearer()?,
            );
        }
        let response = tokio::time::timeout(self.timeout, request.send())
            .await
            .map_err(|_| self.late())?
            .map_err(|e| {
                if is_certificate_refusal(&e) {
                    AlarmClientError::from_route(certificate_mismatch(&self.target.base))
                } else {
                    AlarmClientError::Unreachable(e.to_string())
                }
            })?;
        match response.status() {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(AlarmClientError::KeyInvalid),
            _ => Ok(response),
        }
    }
}

/// The `ETag` of an applied version (always set by upstream).
fn etag(headers: &HeaderMap) -> Result<String, AlarmClientError> {
    headers
        .get(ETAG)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
        .ok_or_else(|| AlarmClientError::Malformed("the definitions came without an ETag".into()))
}

/// The body of a 200 as `T`, or the error the status and body say.
async fn read_json<T: DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T, AlarmClientError> {
    let status = response.status();
    if status != StatusCode::OK {
        return Err(read_error(status, response).await);
    }
    let body = response.bytes().await.map_err(body_error)?;
    serde_json::from_slice(&body).map_err(|e| AlarmClientError::Malformed(e.to_string()))
}

async fn read_error(status: StatusCode, response: reqwest::Response) -> AlarmClientError {
    match response.bytes().await {
        Ok(body) => error_from_status(status.as_u16(), &body),
        Err(e) => body_error(e),
    }
}

/// A body that could not be read: the time limit ran out while reading it,
/// or the connection broke.
fn body_error(e: reqwest::Error) -> AlarmClientError {
    if e.is_timeout() {
        AlarmClientError::Unreachable("the alarm server did not finish its answer in time".into())
    } else {
        AlarmClientError::Unreachable(e.to_string())
    }
}

/// 401 and 403 are a refused key; another status keeps the upstream error
/// body, or is [`AlarmClientError::Malformed`] without one.
fn error_from_status(status: u16, body: &[u8]) -> AlarmClientError {
    if status == 401 || status == 403 {
        return AlarmClientError::KeyInvalid;
    }
    match serde_json::from_slice::<ErrorBody>(body) {
        Ok(ErrorBody { kind, message, .. }) => AlarmClientError::Upstream {
            status,
            kind,
            message,
        },
        Err(_) => AlarmClientError::Malformed(format!(
            "HTTP {status} without the alarm server's error body"
        )),
    }
}

/// An open alarm stream: `snapshot` first, then `change`, `status` and
/// `resync`, in the order received. Unknown frame kinds are skipped.
#[derive(Debug)]
pub(crate) struct AlarmStream {
    stream: Option<WebSocketStream<Box<dyn Io>>>,
}

impl AlarmStream {
    /// The next message. The end of the stream is an error: close 1008 is
    /// [`AlarmClientError::KeyInvalid`], anything else
    /// [`AlarmClientError::Closed`] with `retry`. After an error, every
    /// call returns `Closed` again.
    pub(crate) async fn next(&mut self) -> Result<StreamMessage, AlarmClientError> {
        loop {
            if let StreamFrame::Message(message) = self.next_frame().await? {
                return Ok(message);
            }
        }
    }

    /// Like [`Self::next`], but a frame without a message (the upstream
    /// WebSocket Ping, a Pong) comes out as [`StreamFrame::Heartbeat`], so
    /// the caller can tell a quiet stream from a silent one.
    pub(crate) async fn next_frame(&mut self) -> Result<StreamFrame, AlarmClientError> {
        let Some(stream) = self.stream.as_mut() else {
            return Err(lost("the stream is already closed"));
        };
        let result = match stream.next().await {
            Some(Ok(Message::Text(text))) => serde_json::from_str::<StreamMessage>(text.as_str())
                .map(StreamFrame::Message)
                .map_err(|e| AlarmClientError::Malformed(e.to_string())),
            Some(Ok(Message::Close(frame))) => Err(match frame {
                Some(frame) if u16::from(frame.code) == CLOSE_POLICY_VIOLATION => {
                    AlarmClientError::KeyInvalid
                }
                Some(frame) => AlarmClientError::Closed {
                    code: Some(u16::from(frame.code)),
                    reason: frame.reason.to_string(),
                    retry: true,
                },
                None => lost("closed without a code"),
            }),
            Some(Ok(_)) => Ok(StreamFrame::Heartbeat),
            Some(Err(e)) => Err(lost(&e.to_string())),
            None => Err(lost("the connection ended")),
        };
        if result.is_err() {
            self.stream = None;
        }
        result
    }
}

/// One frame of [`AlarmStream::next_frame`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum StreamFrame {
    Message(StreamMessage),
    /// A frame that carries no message (Ping, Pong): the stream is alive.
    Heartbeat,
}

fn lost(reason: &str) -> AlarmClientError {
    AlarmClientError::Closed {
        code: None,
        reason: reason.to_owned(),
        retry: true,
    }
}

/// The wait before opening the stream again: 1 s, doubled each time up to
/// 30 s, back to 1 s after a snapshot was received (design §5.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReconnectDelay {
    first: Duration,
    max: Duration,
    next: Duration,
}

impl Default for ReconnectDelay {
    fn default() -> Self {
        Self::new()
    }
}

impl ReconnectDelay {
    pub(crate) fn new() -> Self {
        Self::with_bounds(RECONNECT_FIRST, RECONNECT_MAX)
    }

    /// Other bounds than the design's (tests keep the waits short).
    pub(crate) fn with_bounds(first: Duration, max: Duration) -> Self {
        Self {
            first,
            max,
            next: first,
        }
    }

    /// The wait before this attempt; the next one waits twice as long.
    pub(crate) fn next_delay(&mut self) -> Duration {
        let delay = self.next;
        self.next = (delay * 2).min(self.max);
        delay
    }

    /// After a successful snapshot.
    pub(crate) fn reset(&mut self) {
        self.next = self.first;
    }
}

#[cfg(test)]
mod tests;
