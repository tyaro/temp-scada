//! The server's relays of the alarm server for terminals (#480 P6b-1b-2b,
//! design `docs/design/runtime/alarm-server-connection.md` §3.1, §3.3, §5.1,
//! §5.3).
//!
//! - The history and the status are read with the server's read key and
//!   offered to every terminal (loopback, LAN, in process). The history
//!   passes only the fields of §2, re-encoded from the typed answer; the
//!   status is the mirror's state plus, when the alarm server answers,
//!   the parts of `status/detail` a terminal shows.
//! - The applied definitions are read for the Editor only: in process,
//!   never on a route (§3.1).
//! - Every relay that acts for a person (ACK, definitions `PUT`, takeover,
//!   logout; P6b-3/4) goes through [`relay_with_session`]: the terminal's
//!   `connectionId` is checked against the current setting under its lock
//!   before anything is sent ([`Shared::alarm_connection_of`]), and the
//!   token goes in the `Authorization` header only.
//!
//! Every [`AlarmClientError`] becomes a server error in [`alarm_error`]
//! alone. Each answer names the connection it was read under.
//!
//! A 401/403 of the read key on the history, definitions or
//! `status/detail` `GET` is also the mirror's `alarm_key_invalid` (§5.1):
//! it is reported to the mirror under the id it was read with, and only a
//! still-current id stops the mirror ([`read_error`]).
//!
//! The status is one connection's: its `connectionId`, `mirror` and
//! detail always belong to the same setting. It waits (at most
//! [`MIRROR_FOLLOW`]) until the mirror runs the current setting, reads the
//! detail of that setting, and answers it only if the setting is still the
//! same afterwards; otherwise it answers the mirror it read with no detail
//! and `alarm_connection_changed` as `detailError` (read again for the new
//! connection).

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::client::{
    AlarmClientError, AlarmRelayed, AlarmServerClient, AlarmSessionToken, DefinitionsRead,
    HistoryQuery,
};
use super::mirror::{AlarmConnection, MirrorStatus};
use super::wire::{EngineStatus, ErrorBody, EventRow, StatusDetail};
use crate::core::Shared;
use crate::error::{AlarmUpstreamError, ErrorCode, ServerError};
use crate::ids::AlarmConnectionId;

/// One page of the alarm server's history, newest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlarmHistory {
    /// The connection the page was read under.
    pub connection_id: AlarmConnectionId,
    /// The alarm server's history id, unchanged: when it changes between
    /// pages, the history was rebuilt (§5.3).
    pub history_id: String,
    /// The rows as the alarm server has them.
    pub events: Vec<EventRow>,
    /// Pass as `before` for older rows; none when there are none.
    pub next_before: Option<i64>,
}

/// The alarm server as the server sees it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlarmServerStatus {
    /// The mirror's state (connection id, state, reason, last received).
    pub mirror: MirrorStatus,
    /// What the alarm server says of itself, read now under
    /// [`Self::connection_id`]; none when it cannot be read.
    pub detail: Option<AlarmServerDetail>,
    /// Why [`Self::detail`] is absent (`alarm_not_configured`,
    /// `alarm_unreachable`, `alarm_key_invalid`, …).
    pub detail_error: Option<ServerError>,
    /// The setting the detail was read under (none: not configured).
    pub connection_id: Option<AlarmConnectionId>,
}

/// The parts of `status/detail` a terminal shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlarmServerDetail {
    pub version: String,
    pub hub_id: Option<String>,
    pub history_id: String,
    /// The Engine's state, as the alarm server has it.
    pub engine: EngineStatus,
    /// The alarm server's own Hub subscription.
    pub hub: Option<AlarmServerHubLink>,
    /// The certificate's expiry (none without `tls_listen`).
    pub tls: Option<AlarmServerTls>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlarmServerHubLink {
    pub connection: String,
    pub last_error: Option<String>,
    pub observed_hub_id: Option<String>,
    pub hub_id_matches: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlarmServerTls {
    pub not_after_ms: i64,
    pub expires_soon: bool,
    pub expired: bool,
}

impl From<StatusDetail> for AlarmServerDetail {
    fn from(detail: StatusDetail) -> Self {
        Self {
            version: detail.version,
            hub_id: detail.hub_id,
            history_id: detail.history_id,
            engine: detail.engine,
            hub: detail.hub.map(|hub| AlarmServerHubLink {
                connection: hub.connection,
                last_error: hub.last_error,
                observed_hub_id: hub.observed_hub_id,
                hub_id_matches: hub.hub_id_matches,
            }),
            tls: detail.tls.map(|tls| AlarmServerTls {
                not_after_ms: tls.not_after_ms,
                expires_soon: tls.expires_soon,
                expired: tls.expired,
            }),
        }
    }
}

/// The definitions applied on the alarm server for the server's Hub, read
/// for the Editor (in process only, §3.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlarmDefinitions {
    /// The connection they were read under: a later `PUT` or takeover
    /// sends it back (§3.3).
    pub connection_id: AlarmConnectionId,
    /// The Hub id asked for (the Hub the server relays).
    pub hub_id: String,
    pub state: AlarmDefinitionsState,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AlarmDefinitionsState {
    Applied(AlarmAppliedVersion),
    /// Nothing applied yet (a normal state).
    NotApplied,
    /// The alarm server is set up for another Hub.
    UnknownHub,
}

/// The applied version, with the `ETag` a `PUT` names in `If-Match`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlarmAppliedVersion {
    pub project_id: String,
    pub revision: u64,
    pub hash: String,
    pub etag: String,
    pub applied_at_ms: i64,
    pub applied_by: Option<String>,
    pub apply_generation: u64,
    pub definitions: Vec<Value>,
}

/// The one mapping of the alarm client's errors to the server's codes.
/// The read key's 401/403 is `alarm_key_invalid`; another error answer is
/// `alarm_rejected` with the alarm server's status and body unchanged.
pub(crate) fn alarm_error(error: AlarmClientError) -> ServerError {
    let message = error.to_string();
    match error {
        // A saved setting without its stored key is told as the key's
        // refusal: the remedy is the same (save the key again).
        AlarmClientError::KeyInvalid | AlarmClientError::KeyMissing => {
            ServerError::new(ErrorCode::AlarmKeyInvalid, message)
        }
        // The key may be stored, but the store could not be read: nothing
        // was sent.
        AlarmClientError::KeyUnreadable => ServerError::new(ErrorCode::StorageFailed, message),
        AlarmClientError::CertificateMismatch => {
            ServerError::new(ErrorCode::AlarmCertificateMismatch, message)
        }
        AlarmClientError::Unreachable(_)
        | AlarmClientError::Closed { .. }
        | AlarmClientError::Malformed(_) => ServerError::new(ErrorCode::AlarmUnreachable, message),
        AlarmClientError::InvalidSetting(_) => ServerError::new(ErrorCode::InvalidSetting, message),
        AlarmClientError::Upstream {
            status,
            kind,
            message: upstream_message,
            extra,
        } => {
            let body = serde_json::to_value(ErrorBody {
                kind,
                message: upstream_message,
                extra,
            })
            .unwrap_or(Value::Null);
            let mut error = ServerError::new(ErrorCode::AlarmRejected, message);
            error.upstream = Some(Box::new(AlarmUpstreamError { status, body }));
            error
        }
    }
}

/// How long the status waits for the mirror to run a new setting.
const MIRROR_FOLLOW: Duration = Duration::from_secs(2);

/// The budget of one read-key `GET` a terminal waits for (history,
/// `status/detail`). With [`MIRROR_FOLLOW`] and the key check it stays
/// under the terminal's own [`crate::http_client::REQUEST_TIMEOUT`], so a
/// stalled alarm server comes back as `alarm_unreachable` (or a status
/// without detail), not as a scada-server that does not answer (#544
/// Codex).
pub(crate) const RELAY_UPSTREAM_TIMEOUT: Duration = Duration::from_secs(5);

/// [`alarm_error`] of a read-key `GET` read under `id`; a 401/403 also
/// stops the mirror when `id` is still the current setting.
pub(crate) fn read_error(
    shared: &Shared,
    id: AlarmConnectionId,
    error: AlarmClientError,
) -> ServerError {
    if matches!(error, AlarmClientError::KeyInvalid) {
        shared.report_alarm_key_refused(id, error.to_string());
    }
    alarm_error(error)
}

fn connection_changed() -> ServerError {
    ServerError::new(
        ErrorCode::AlarmConnectionChanged,
        "the alarm server connection changed while the status was read; read it again",
    )
}

fn not_configured() -> ServerError {
    ServerError::new(
        ErrorCode::AlarmNotConfigured,
        "no alarm server is configured",
    )
}

/// The current setting and its read-key client.
fn current(shared: &Shared) -> Result<(AlarmConnection, AlarmServerClient), ServerError> {
    shared.running()?;
    let connection = shared.alarm_connection().ok_or_else(not_configured)?;
    let client = AlarmServerClient::new(connection.target.clone())
        .map_err(alarm_error)?
        .with_timeout(RELAY_UPSTREAM_TIMEOUT);
    Ok((connection, client))
}

/// `GET /api/v1/alarms/history` with the read key.
pub(crate) async fn history(
    shared: &Shared,
    query: &HistoryQuery,
) -> Result<AlarmHistory, ServerError> {
    let (connection, client) = current(shared)?;
    query
        .check_labels()
        .map_err(|message| ServerError::new(ErrorCode::InvalidRequest, message))?;
    let page = client
        .history(query)
        .await
        .map_err(|e| read_error(shared, connection.id, e))?;
    Ok(AlarmHistory {
        connection_id: connection.id,
        history_id: page.history_id,
        events: page.events,
        next_before: page.next_before,
    })
}

/// The mirror's state and, when it can be read, the alarm server's
/// `status/detail`, all of one connection (see the module notes). A detail
/// that cannot be read does not fail the call.
pub(crate) async fn status(shared: &Shared) -> Result<AlarmServerStatus, ServerError> {
    let answer = |mirror: MirrorStatus, read: Result<StatusDetail, ServerError>| {
        let connection_id = mirror.connection_id;
        let (detail, detail_error) = match read {
            Ok(detail) => (Some(detail.into()), None),
            Err(error) => (None, Some(error)),
        };
        AlarmServerStatus {
            mirror,
            detail,
            detail_error,
            connection_id,
        }
    };
    let (mirror, setting) = match agreeing(shared).await? {
        Ok(pair) => pair,
        Err(mirror) => return Ok(answer(mirror, Err(connection_changed()))),
    };
    let Some(connection) = setting else {
        return Ok(answer(mirror, Err(not_configured())));
    };
    let read = match AlarmServerClient::new(connection.target.clone()) {
        Ok(client) => client
            .with_timeout(RELAY_UPSTREAM_TIMEOUT)
            .status_detail()
            .await
            .map_err(|e| read_error(shared, connection.id, e)),
        Err(e) => Err(alarm_error(e)),
    };
    // The setting may have changed while the detail was read.
    match shared.alarm_connection_of(connection.id) {
        Ok(_) => {}
        Err(error) if error.code == ErrorCode::ServerStopped => return Err(error),
        Err(_) => return Ok(answer(mirror, Err(connection_changed()))),
    }
    let now = shared.alarm_mirror_status()?;
    let mirror = if now.connection_id == mirror.connection_id {
        now
    } else {
        mirror
    };
    Ok(answer(mirror, read))
}

/// The mirror's state and the setting of the same connection id (none on
/// both: not configured). The mirror takes up a new setting on its own
/// task, so this waits for it, at most [`MIRROR_FOLLOW`]; past that it is
/// `Err` with the mirror's state as it is.
async fn agreeing(
    shared: &Shared,
) -> Result<Result<(MirrorStatus, Option<AlarmConnection>), MirrorStatus>, ServerError> {
    let mut events = shared.subscribe_alarms()?;
    let deadline = tokio::time::Instant::now() + MIRROR_FOLLOW;
    loop {
        let setting = shared.alarm_connection();
        let mirror = shared.alarm_mirror_status()?;
        if mirror.connection_id == setting.as_ref().map(|c| c.id) {
            return Ok(Ok((mirror, setting)));
        }
        match tokio::time::timeout_at(deadline, events.next()).await {
            Ok(Some(_)) => {}
            Ok(None) => return Err(ServerError::stopped()),
            Err(_) => return Ok(Err(mirror)),
        }
    }
}

/// `GET /api/v1/definitions/{hubId}` of the Hub the server relays, with
/// the read key (the Editor's, in process only).
pub(crate) async fn definitions(shared: &Shared) -> Result<AlarmDefinitions, ServerError> {
    let (connection, client) = current(shared)?;
    let hub_id = shared.relayed_hub_id().ok_or_else(|| {
        ServerError::new(
            ErrorCode::HubUnidentified,
            "the server has no Hub id yet, so the alarm definitions cannot be asked for",
        )
    })?;
    let read = client
        .definitions(&hub_id)
        .await
        .map_err(|e| read_error(shared, connection.id, e))?;
    let state = match read {
        DefinitionsRead::Applied { version, etag } => {
            AlarmDefinitionsState::Applied(AlarmAppliedVersion {
                project_id: version.project_id,
                revision: version.revision,
                hash: version.hash,
                etag,
                applied_at_ms: version.applied_at_ms,
                applied_by: version.applied_by,
                apply_generation: version.apply_generation,
                definitions: version.definitions,
            })
        }
        DefinitionsRead::NotApplied => AlarmDefinitionsState::NotApplied,
        DefinitionsRead::UnknownHub => AlarmDefinitionsState::UnknownHub,
    };
    Ok(AlarmDefinitions {
        connection_id: connection.id,
        hub_id,
        state,
    })
}

/// Relays one request of a person's session (ACK, definitions `PUT`,
/// takeover, logout) to the alarm server of `connection_id`.
///
/// The id is checked against the current setting first: another one is
/// `alarm_connection_changed`, and nothing reaches any alarm server. The
/// request then goes to the target of that very setting with
/// `Authorization: Bearer <token>` and `X-Banto-Client`; the answer comes
/// back as it came (status, `ETag`, body). The token is neither kept nor
/// logged, and no error names it.
pub(crate) async fn relay_with_session(
    shared: &Shared,
    connection_id: AlarmConnectionId,
    method: reqwest::Method,
    path: &str,
    token: &AlarmSessionToken,
    body: Option<Vec<u8>>,
) -> Result<AlarmRelayed, ServerError> {
    let connection = shared.alarm_connection_of(connection_id)?;
    send_with_session(
        &connection,
        super::session::SESSION_UPSTREAM_TIMEOUT,
        method,
        path,
        token,
        &[],
        body,
    )
    .await
}

/// Sends one request of a person's session to the target of `connection`
/// (already checked by the caller), with `headers` (the preconditions of a
/// definitions `PUT` or takeover) as given.
pub(crate) async fn send_with_session(
    connection: &AlarmConnection,
    timeout: Duration,
    method: reqwest::Method,
    path: &str,
    token: &AlarmSessionToken,
    headers: &[(reqwest::header::HeaderName, String)],
    body: Option<Vec<u8>>,
) -> Result<AlarmRelayed, ServerError> {
    let client = AlarmServerClient::new(connection.target.clone())
        .map_err(alarm_error)?
        .with_timeout(timeout);
    client
        .send_session_with(method, path, token, headers, body)
        .await
        .map_err(alarm_error)
}
