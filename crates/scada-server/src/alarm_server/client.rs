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
//! The errors stay module-local ([`AlarmClientError`]); they become the
//! server's `ErrorCode` (`alarm_key_invalid` and others) in
//! [`super::relay::alarm_error`] only. A person's session request
//! ([`AlarmServerClient::send_session`], P6b-1b-2b) carries the session
//! token instead of the key, with the same care.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::{HeaderMap, ETAG};
use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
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
/// it is only ever written into the `Authorization` header. A saved setting
/// whose key is not in the credential store holds [`ReadKey::missing`]: no
/// read-key request is sent ([`AlarmClientError::KeyMissing`]); one whose
/// key could not be read from the store holds [`ReadKey::unreadable`]
/// ([`AlarmClientError::KeyUnreadable`]).
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ReadKey(KeySlot);

#[derive(Clone, PartialEq, Eq)]
enum KeySlot {
    Present(String),
    Missing,
    Unreadable,
}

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
        Ok(Self(KeySlot::Present(key)))
    }

    /// No key is stored for the saved setting (#480 P6b-2a).
    pub(crate) fn missing() -> Self {
        Self(KeySlot::Missing)
    }

    /// The credential store could not be read for the saved setting's key
    /// (#480 P6b-2a review): it may be there, but nothing can be sent.
    pub(crate) fn unreadable() -> Self {
        Self(KeySlot::Unreadable)
    }

    /// Why no key can be sent, when none can.
    pub(crate) fn absent(&self) -> Option<AlarmClientError> {
        match self.0 {
            KeySlot::Present(_) => None,
            KeySlot::Missing => Some(AlarmClientError::KeyMissing),
            KeySlot::Unreadable => Some(AlarmClientError::KeyUnreadable),
        }
    }

    fn bearer(&self) -> Result<HeaderValue, AlarmClientError> {
        let KeySlot::Present(key) = &self.0 else {
            return Err(self.absent().unwrap_or(AlarmClientError::KeyMissing));
        };
        let mut value = HeaderValue::from_str(&format!("Bearer {key}")).map_err(|_| {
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

/// The CSRF marker banto asks of every session request (design §2).
const BANTO_CLIENT_HEADER: &str = "x-banto-client";
const BANTO_CLIENT: &str = "banto";

/// A person's banto login session token for the alarm server, relayed per
/// request and never kept (design §3.3). `Debug` does not show it, no
/// error carries it, and it is only written into the `Authorization`
/// header (marked sensitive).
#[derive(Clone, PartialEq, Eq)]
pub struct AlarmSessionToken(String);

impl AlarmSessionToken {
    pub(super) fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn is_scada(&self) -> bool {
        self.0.starts_with("scada_")
    }

    /// A token that can be sent as `Bearer <token>`: not empty, visible
    /// ASCII only. The refusal does not repeat the token.
    pub fn new(token: impl Into<String>) -> Result<Self, ServerError> {
        let token = token.into();
        if token.is_empty() || !token.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(ServerError::new(
                ErrorCode::InvalidRequest,
                "the alarm session token must be non-empty visible ASCII",
            ));
        }
        Ok(Self(token))
    }

    fn bearer(&self) -> Result<HeaderValue, AlarmClientError> {
        let mut value = HeaderValue::from_str(&format!("Bearer {}", self.0)).map_err(|_| {
            AlarmClientError::InvalidSetting("the session token is not a valid header value".into())
        })?;
        value.set_sensitive(true);
        Ok(value)
    }

    /// The token alone as a sensitive header value: how a terminal carries
    /// it to the server (`X-Alarm-Session`, #480 P6b-3). Visible ASCII, so
    /// it always is one.
    pub(crate) fn header_value(&self) -> Result<HeaderValue, ServerError> {
        let mut value = HeaderValue::from_str(&self.0).map_err(|_| {
            ServerError::new(
                ErrorCode::InvalidRequest,
                "the alarm session token is not a valid header value",
            )
        })?;
        value.set_sensitive(true);
        Ok(value)
    }
}

/// On the wire between the server and a terminal's host only (the login's
/// answer); a token that could not be sent is refused without repeating
/// it.
impl Serialize for AlarmSessionToken {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for AlarmSessionToken {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let token = String::deserialize(deserializer)?;
        Self::new(token).map_err(|e| serde::de::Error::custom(e.message))
    }
}

impl fmt::Debug for AlarmSessionToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AlarmSessionToken(<redacted>)")
    }
}

/// The alarm server's answer to a relayed session request, as it came: the
/// server neither reads nor changes the body (design §3.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlarmRelayed {
    pub status: u16,
    pub etag: Option<String>,
    pub body: Vec<u8>,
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

    /// Why no read key can be sent for this setting (not stored, or the
    /// store could not be read), when none can.
    pub(crate) fn read_key_absent(&self) -> Option<AlarmClientError> {
        self.read_key.absent()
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
    /// The setting is saved but its read key is not in the credential
    /// store (#480 P6b-2a); nothing was sent. Waits for the setting to be
    /// saved again.
    KeyMissing,
    /// The setting is saved but its read key could not be read from the
    /// credential store at startup (#480 P6b-2a review); nothing was sent.
    /// Waits for the key to be read again (`reapply_alarm_server`).
    KeyUnreadable,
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
    /// An error answer of the alarm server, kept as it came (`extra`: the
    /// body's other fields, such as `current_etag`).
    Upstream {
        status: u16,
        kind: String,
        message: Option<String>,
        extra: Map<String, Value>,
    },
    /// A body that does not parse as the expected shape.
    Malformed(String),
}

impl fmt::Display for AlarmClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSetting(message) => write!(f, "invalid alarm server setting: {message}"),
            Self::KeyInvalid => f.write_str("the alarm server refused the read key"),
            Self::KeyMissing => f.write_str(
                "no read key is stored for the alarm server setting; save the setting with its key again",
            ),
            Self::KeyUnreadable => f.write_str(
                "the read key of the alarm server setting could not be read from the credential store; read it again once the store is back",
            ),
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
                ..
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
            Self::InvalidSetting(_)
            | Self::KeyInvalid
            | Self::KeyMissing
            | Self::KeyUnreadable
            | Self::CertificateMismatch => false,
        }
    }

    fn from_route(error: ServerError) -> Self {
        match error.code {
            ErrorCode::CertificateMismatch => Self::CertificateMismatch,
            _ => Self::Unreachable(error.message),
        }
    }
}

/// The most `label.` and `label_missing` conditions of one history query
/// (upstream #1620, #1672).
const MAX_LABEL_CONDITIONS: usize = 64;

/// The filters of `GET /api/v1/alarms/history`: only the fields upstream
/// accepts (an unknown field is a 400 there). The server's own route
/// (`/api/v1/alarms/history`, #480 P6b-1b-2b) takes the same names.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryQuery {
    /// At or after, UNIX milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Before, UNIX milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alarm: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// Older than this serial number (the cursor of the next page).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// `label.<key>=<value>`: any of the values of a key, all of the keys.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, Vec<String>>,
    /// `label_missing=<key>`: also the rows without the key (upstream
    /// #1672; an older alarm server refuses it).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub label_missing: Vec<String>,
}

/// A classification key: an ASCII letter, then letters, digits, `_`, `-`;
/// at most 32.
fn is_label_key(key: &str) -> bool {
    key.len() <= 32
        && key.starts_with(|c: char| c.is_ascii_alphabetic())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

impl HistoryQuery {
    /// The upstream rules of the label conditions: the form of a key, a
    /// value of 1 to 64 characters, at most 64 conditions.
    pub(crate) fn check_labels(&self) -> Result<(), String> {
        let values = self.labels.values().map(Vec::len).sum::<usize>();
        if values + self.label_missing.len() > MAX_LABEL_CONDITIONS {
            return Err(format!(
                "more than {MAX_LABEL_CONDITIONS} label conditions are given"
            ));
        }
        if let Some(key) = self
            .labels
            .keys()
            .chain(&self.label_missing)
            .find(|key| !is_label_key(key))
        {
            return Err(format!("{key:?} is not a label key"));
        }
        for (key, values) in &self.labels {
            if values
                .iter()
                .any(|value| !(1..=64).contains(&value.chars().count()))
            {
                return Err(format!("a value of label.{key} is not 1 to 64 characters"));
            }
        }
        Ok(())
    }

    /// Reads a URL query (`from=…&limit=…`). An unknown, repeated (but the
    /// label conditions, which may repeat) or unparsable field is refused with a message (the range rules, such
    /// as `limit` 0, are left to the alarm server's 400).
    pub(crate) fn parse(query: &str) -> Result<Self, String> {
        let mut out = Self::default();
        fn set<T: std::str::FromStr>(
            slot: &mut Option<T>,
            name: &str,
            value: &str,
        ) -> Result<(), String> {
            if slot.is_some() {
                return Err(format!("{name} is given twice"));
            }
            *slot = Some(
                value
                    .parse()
                    .map_err(|_| format!("{name} {value:?} is not valid"))?,
            );
            Ok(())
        }
        for (name, value) in url::form_urlencoded::parse(query.as_bytes()) {
            match name.as_ref() {
                "from" => set(&mut out.from, &name, &value)?,
                "to" => set(&mut out.to, &name, &value)?,
                "kind" => set(&mut out.kind, &name, &value)?,
                "alarm" => set(&mut out.alarm, &name, &value)?,
                "project" => set(&mut out.project, &name, &value)?,
                "before" => set(&mut out.before, &name, &value)?,
                "limit" => set(&mut out.limit, &name, &value)?,
                "label_missing" => out.label_missing.push(value.into_owned()),
                other => match other.strip_prefix("label.") {
                    Some(key) => out
                        .labels
                        .entry(key.to_owned())
                        .or_default()
                        .push(value.into_owned()),
                    None => return Err(format!("unknown query parameter {other:?}")),
                },
            }
        }
        out.check_labels()?;
        Ok(out)
    }

    pub(crate) fn pairs(&self) -> Vec<(Cow<'static, str>, String)> {
        let mut pairs = Vec::new();
        let mut put = |name: &'static str, value: Option<String>| {
            if let Some(value) = value {
                pairs.push((Cow::Borrowed(name), value));
            }
        };
        put("from", self.from.map(|v| v.to_string()));
        put("to", self.to.map(|v| v.to_string()));
        put("kind", self.kind.clone());
        put("alarm", self.alarm.clone());
        put("project", self.project.clone());
        put("before", self.before.map(|v| v.to_string()));
        put("limit", self.limit.map(|v| v.to_string()));
        for (key, values) in &self.labels {
            let name = format!("label.{key}");
            pairs.extend(
                values
                    .iter()
                    .map(|value| (Cow::Owned(name.clone()), value.clone())),
            );
        }
        pairs.extend(
            self.label_missing
                .iter()
                .map(|key| (Cow::Borrowed("label_missing"), key.clone())),
        );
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

    /// One request with a person's session token and `X-Banto-Client`
    /// instead of the read key (design §3.3). Every status comes back as
    /// it came (401/403 included: the session's, not the key's); only no
    /// answer is an error.
    pub(crate) async fn send_session(
        &self,
        method: reqwest::Method,
        path: &str,
        token: &AlarmSessionToken,
        body: Option<Vec<u8>>,
    ) -> Result<AlarmRelayed, AlarmClientError> {
        self.send_banto(method, path, Some(token), &[], body).await
    }

    /// [`Self::send_session`] with the version preconditions of a
    /// definitions `PUT` or takeover (`If-Match`, `If-None-Match`), passed
    /// as given (#480 P6b-4a).
    pub(crate) async fn send_session_with(
        &self,
        method: reqwest::Method,
        path: &str,
        token: &AlarmSessionToken,
        headers: &[(reqwest::header::HeaderName, String)],
        body: Option<Vec<u8>>,
    ) -> Result<AlarmRelayed, AlarmClientError> {
        self.send_banto(method, path, Some(token), headers, body)
            .await
    }

    /// [`Self::send_session`] without a token: the login (#480 P6b-3),
    /// which carries the CSRF marker but no `Authorization`.
    pub(crate) async fn send_banto(
        &self,
        method: reqwest::Method,
        path: &str,
        token: Option<&AlarmSessionToken>,
        headers: &[(reqwest::header::HeaderName, String)],
        body: Option<Vec<u8>>,
    ) -> Result<AlarmRelayed, AlarmClientError> {
        let bearer = token.map(AlarmSessionToken::bearer).transpose()?;
        self.post_or_get(method, path, bearer, headers, body).await
    }

    pub(crate) async fn send_ack(&self, body: Vec<u8>) -> Result<AlarmRelayed, AlarmClientError> {
        let key = self.target.read_key.bearer()?;
        self.post_or_get(
            reqwest::Method::POST,
            super::wire::ACK_PATH,
            Some(key),
            &[],
            Some(body),
        )
        .await
    }

    async fn post_or_get(
        &self,
        method: reqwest::Method,
        path: &str,
        bearer: Option<HeaderValue>,
        headers: &[(reqwest::header::HeaderName, String)],
        body: Option<Vec<u8>>,
    ) -> Result<AlarmRelayed, AlarmClientError> {
        let mut request = self
            .http
            .request(method, self.url(path))
            .timeout(self.timeout)
            .header(BANTO_CLIENT_HEADER, BANTO_CLIENT);
        if let Some(value) = bearer {
            request = request.header(reqwest::header::AUTHORIZATION, value);
        }
        for (name, value) in headers {
            let value = HeaderValue::from_str(value).map_err(|_| {
                AlarmClientError::Malformed(format!("the {name} value cannot be sent"))
            })?;
            request = request.header(name, value);
        }
        if let Some(body) = body {
            request = request
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body);
        }
        let response = tokio::time::timeout(self.timeout, request.send())
            .await
            .map_err(|_| self.late())?
            .map_err(|e| self.send_error(e))?;
        let status = response.status().as_u16();
        let etag = response
            .headers()
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let body = response.bytes().await.map_err(body_error)?.to_vec();
        Ok(AlarmRelayed { status, etag, body })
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
            .map_err(|e| self.send_error(e))?;
        match response.status() {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(AlarmClientError::KeyInvalid),
            _ => Ok(response),
        }
    }
}

impl AlarmServerClient {
    fn send_error(&self, e: reqwest::Error) -> AlarmClientError {
        if is_certificate_refusal(&e) {
            AlarmClientError::from_route(certificate_mismatch(&self.target.base))
        } else {
            AlarmClientError::Unreachable(e.to_string())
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
pub(crate) fn error_from_status(status: u16, body: &[u8]) -> AlarmClientError {
    if status == 401 || status == 403 {
        return AlarmClientError::KeyInvalid;
    }
    match serde_json::from_slice::<ErrorBody>(body) {
        Ok(ErrorBody {
            kind,
            message,
            extra,
        }) => AlarmClientError::Upstream {
            status,
            kind,
            message,
            extra,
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
