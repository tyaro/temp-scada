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
        AlarmClientError::KeyInvalid => ServerError::new(ErrorCode::AlarmKeyInvalid, message),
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
    let client = AlarmServerClient::new(connection.target.clone()).map_err(alarm_error)?;
    Ok((connection, client))
}

/// `GET /api/v1/alarms/history` with the read key.
pub(crate) async fn history(
    shared: &Shared,
    query: &HistoryQuery,
) -> Result<AlarmHistory, ServerError> {
    let (connection, client) = current(shared)?;
    let page = client.history(query).await.map_err(alarm_error)?;
    Ok(AlarmHistory {
        connection_id: connection.id,
        history_id: page.history_id,
        events: page.events,
        next_before: page.next_before,
    })
}

/// The mirror's state and, when it can be read, the alarm server's
/// `status/detail`. A detail that cannot be read does not fail the call.
pub(crate) async fn status(shared: &Shared) -> Result<AlarmServerStatus, ServerError> {
    let mirror = shared.alarm_mirror_status()?;
    let (connection_id, read) = match current(shared) {
        Ok((connection, client)) => (
            Some(connection.id),
            client.status_detail().await.map_err(alarm_error),
        ),
        Err(error) => (None, Err(error)),
    };
    let (detail, detail_error) = match read {
        Ok(detail) => (Some(detail.into()), None),
        Err(error) if error.code == ErrorCode::ServerStopped => return Err(error),
        Err(error) => (None, Some(error)),
    };
    Ok(AlarmServerStatus {
        mirror,
        detail,
        detail_error,
        connection_id,
    })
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
    let state = match client.definitions(&hub_id).await.map_err(alarm_error)? {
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
    let client = AlarmServerClient::new(connection.target).map_err(alarm_error)?;
    client
        .send_session(method, path, token, body)
        .await
        .map_err(alarm_error)
}
