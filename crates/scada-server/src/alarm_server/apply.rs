//! The relays of applying the alarm definitions (#480 P6b-4a, design
//! `docs/design/runtime/alarm-server-connection.md` §3.3, §4): the
//! definitions `PUT` and the takeover to another Project, with a person's
//! session (`alarm.define`).
//!
//! - In process only, like the definitions `GET` (§3.1: the Editor of the
//!   server's computer is their only user): [`crate::InProcessClient`]
//!   methods, not a [`crate::ServerClient`] call and not a route.
//! - Before anything is sent: the connection id the terminal's `GET` was
//!   read under is the current one (`alarm_connection_changed`), the
//!   server's alarm source is the alarm server (`alarm_source_provisional`),
//!   the server knows its Hub's id (`hub_unidentified`), and the alarm
//!   server's `status/detail` names that same Hub (`hub_mismatch`; §4).
//!   The `{hubId}` of the request is the Hub the server relays.
//! - The body is the terminal's (`project_id`, `revision`, `hash`,
//!   `definitions`; the takeover adds `from_project_id`), sent as given:
//!   the server neither computes nor checks the hash (the alarm server
//!   does). `If-Match` / `If-None-Match: *` pass through as given.
//! - A list with `labels` in any definition goes only to an alarm server
//!   whose snapshot, read again right before the send, has the history's
//!   position (`docs/design/runtime/alarm-labels.md` §5): an older one takes
//!   the labels but cannot list by them (`alarm_labels_unsupported`), and
//!   one that could not be read is not known (`alarm_labels_unconfirmed`).
//!   The mirror is not asked: it keeps its last state after a disconnect.
//! - Nothing is sent again. No answer is `alarm_uncertain` (the result is
//!   unknown: the terminal reads the definitions again); a 401 is
//!   `alarm_session_expired`, a 403 `alarm_permission_denied`; every other
//!   error answer is `alarm_rejected` with the alarm server's status and
//!   body unchanged ([`AlarmApplyRejection`] reads it).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::client::{AlarmServerClient, AlarmSessionToken};
use super::relay::{alarm_error, read_error, send_with_session};
use super::session::{session_refusal, uncertain, unknown_result, SESSION_UPSTREAM_TIMEOUT};
use super::wire::DEFINITIONS_PATH_PREFIX;
use crate::alarm_setting::AlarmSource;
use crate::core::Shared;
use crate::error::{AlarmUpstreamError, ErrorCode, ServerError};
use crate::ids::AlarmConnectionId;
use crate::relay::same_hub_id;

/// The version precondition of a definitions `PUT`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AlarmApplyPrecondition {
    /// The first apply: `If-None-Match: *` (the `GET` said `not_applied`).
    NoneApplied,
    /// `If-Match: <etag>`: the `ETag` of the `GET` the screen showed.
    IfMatch { etag: String },
}

/// `PUT /api/v1/definitions/{hubId}`: the list to apply, under the
/// connection of the `GET` it was compared with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AlarmDefinitionsPut {
    pub connection_id: AlarmConnectionId,
    /// The Hub id of the `GET` the screen showed: sent only while the
    /// server still relays that Hub (#549 owner).
    pub hub_id: String,
    pub project_id: String,
    pub revision: u64,
    /// The hash of `definitions` the terminal computed (passed through).
    pub hash: String,
    pub definitions: Vec<Value>,
    pub precondition: AlarmApplyPrecondition,
}

/// `POST /api/v1/definitions/{hubId}/takeover`: the list of another Project
/// replacing the applied one (`from_project_id`), with `If-Match` only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AlarmDefinitionsTakeover {
    pub connection_id: AlarmConnectionId,
    /// As [`AlarmDefinitionsPut::hub_id`].
    pub hub_id: String,
    pub from_project_id: String,
    pub project_id: String,
    pub revision: u64,
    pub hash: String,
    pub definitions: Vec<Value>,
    /// The `ETag` of the `GET` the screen showed.
    pub if_match: String,
}

/// The applied version in an apply's answer (`applied`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlarmApplyVersion {
    pub project_id: String,
    pub revision: u64,
    pub hash: String,
    pub applied_at_ms: i64,
    pub applied_by: Option<String>,
    pub apply_generation: u64,
}

/// A 200 of the `PUT` or the takeover, as the alarm server gave it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlarmDefinitionsApplied {
    pub connection_id: AlarmConnectionId,
    /// The Hub id the request named.
    pub hub_id: String,
    /// The `ETag` of the version after the apply.
    pub etag: Option<String>,
    /// The same version was already applied: nothing changed.
    pub unchanged: bool,
    pub applied: AlarmApplyVersion,
    /// The ids of the alarms added, changed (round ended and started
    /// again), removed, changed in display only, and whose round ended.
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
    pub display_changed: Vec<String>,
    pub ended: Vec<String>,
}

/// The upstream 200 body.
#[derive(Deserialize)]
struct AppliedAnswer {
    unchanged: bool,
    applied: UpstreamVersion,
    #[serde(default)]
    added: Vec<String>,
    #[serde(default)]
    changed: Vec<String>,
    #[serde(default)]
    removed: Vec<String>,
    #[serde(default)]
    display_changed: Vec<String>,
    #[serde(default)]
    ended: Vec<String>,
}

/// `applied` of the upstream 200 (snake_case).
#[derive(Deserialize)]
struct UpstreamVersion {
    project_id: String,
    revision: u64,
    hash: String,
    applied_at_ms: i64,
    #[serde(default)]
    applied_by: Option<String>,
    apply_generation: u64,
}

impl From<UpstreamVersion> for AlarmApplyVersion {
    fn from(v: UpstreamVersion) -> Self {
        Self {
            project_id: v.project_id,
            revision: v.revision,
            hash: v.hash,
            applied_at_ms: v.applied_at_ms,
            applied_by: v.applied_by,
            apply_generation: v.apply_generation,
        }
    }
}

#[derive(Serialize)]
struct PutBody<'a> {
    project_id: &'a str,
    revision: u64,
    hash: &'a str,
    definitions: &'a [Value],
}

#[derive(Serialize)]
struct TakeoverBody<'a> {
    from_project_id: &'a str,
    project_id: &'a str,
    revision: u64,
    hash: &'a str,
    definitions: &'a [Value],
}

/// One problem of a 400 `invalid_definitions`: `index` is the position in
/// the list sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlarmDefinitionProblem {
    pub index: usize,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub field: String,
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub message: String,
}

/// The alarm server's refusal of a `PUT` or takeover (design §4's table),
/// read from an `alarm_rejected` error. The error keeps the status and the
/// body as they came; this only names them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AlarmApplyRejection {
    /// 404: nothing applied (the takeover's 409 `not_applied` too).
    NotApplied,
    /// 404: the alarm server is for another Hub.
    UnknownHub,
    /// 400: the definitions failed the alarm server's checks.
    InvalidDefinitions {
        problems: Vec<AlarmDefinitionProblem>,
    },
    /// 400: the hash is not the alarm server's of the list (a defect).
    HashMismatch,
    /// 400: the request's shape (a defect).
    BadRequest,
    /// 400: a takeover to the Project already applied.
    SameProject,
    /// 409: the revision was applied with other definitions.
    RevisionReused,
    /// 409: another Project is applied (the takeover is the way).
    OtherProject { current_project_id: Option<String> },
    /// 409: the takeover's `from_project_id` is not the applied Project.
    FromProjectMismatch { current_project_id: Option<String> },
    /// 412: applied elsewhere since the `GET`.
    PreconditionFailed { current_etag: Option<String> },
    /// 428: no precondition was sent (a defect).
    PreconditionRequired,
    /// 503: the alarm server could not store it; nothing changed.
    StoreError,
    /// 503: its judging task is stopped.
    EngineStopped,
    /// Any other answer, kept by its status and `kind`.
    Other { status: u16, upstream_kind: String },
}

impl AlarmApplyRejection {
    /// The refusal an `alarm_rejected` error carries; none for any other
    /// error.
    pub fn of(error: &ServerError) -> Option<Self> {
        if error.code != ErrorCode::AlarmRejected {
            return None;
        }
        error.upstream.as_deref().map(Self::of_upstream)
    }

    /// Names the alarm server's error answer.
    pub fn of_upstream(upstream: &AlarmUpstreamError) -> Self {
        let body = &upstream.body;
        let kind = body.get("kind").and_then(Value::as_str).unwrap_or_default();
        let text = |field: &str| body.get(field).and_then(Value::as_str).map(str::to_owned);
        match (upstream.status, kind) {
            (404 | 409, "not_applied") => Self::NotApplied,
            (404, "unknown_hub") => Self::UnknownHub,
            (400, "invalid_definitions") => Self::InvalidDefinitions {
                problems: body
                    .get("problems")
                    .cloned()
                    .and_then(|p| serde_json::from_value(p).ok())
                    .unwrap_or_default(),
            },
            (400, "hash_mismatch") => Self::HashMismatch,
            (400, "bad_request") => Self::BadRequest,
            (400, "same_project") => Self::SameProject,
            (409, "revision_reused") => Self::RevisionReused,
            (409, "other_project") => Self::OtherProject {
                current_project_id: text("current_project_id"),
            },
            (409, "from_project_mismatch") => Self::FromProjectMismatch {
                current_project_id: text("current_project_id"),
            },
            (412, "precondition_failed") => Self::PreconditionFailed {
                current_etag: text("current_etag"),
            },
            (428, "precondition_required") => Self::PreconditionRequired,
            (503, "store_error") => Self::StoreError,
            (503, "engine_stopped") => Self::EngineStopped,
            (status, kind) => Self::Other {
                status,
                upstream_kind: kind.to_owned(),
            },
        }
    }
}

fn internal(e: impl std::fmt::Display) -> ServerError {
    ServerError::new(ErrorCode::Internal, e.to_string())
}

/// `/api/v1/definitions/{hubId}` (and `/takeover`), the id as one
/// percent-encoded segment.
fn definitions_path(hub_id: &str, takeover: bool) -> Result<String, ServerError> {
    let mut url = url::Url::parse("http://alarm.invalid").map_err(internal)?;
    {
        let mut segments = url
            .path_segments_mut()
            .map_err(|()| internal("cannot form the definitions path"))?;
        segments.extend(DEFINITIONS_PATH_PREFIX.split('/').filter(|s| !s.is_empty()));
        segments.push(hub_id);
        if takeover {
            segments.push("takeover");
        }
    }
    Ok(url.path().to_owned())
}

/// The checks before an apply is sent (module doc): the connection of
/// `connection_id`, the Hub id to name, nothing sent to any alarm server
/// but the `status/detail` (and, with `labels`, the snapshot) of that
/// connection with the read key.
async fn checked(
    shared: &Shared,
    connection_id: AlarmConnectionId,
    confirmed_hub: &str,
    labels: bool,
) -> Result<(super::mirror::AlarmConnection, String), ServerError> {
    let connection = shared.alarm_connection_of(connection_id)?;
    source_is_alarm_server(shared)?;
    let hub_id = relayed_hub(shared)?;
    // The Hub the screen confirmed (the `GET`): another Hub under the same
    // connection is not the one the person checked (#549 owner).
    if !same_hub_id(&hub_id, confirmed_hub) {
        return Err(ServerError::new(
            ErrorCode::HubMismatch,
            format!(
                "the server relays the Hub {hub_id}, the screen confirmed {confirmed_hub}; nothing was sent"
            ),
        ));
    }
    let client = AlarmServerClient::new(connection.target.clone())
        .map_err(alarm_error)?
        .with_timeout(SESSION_UPSTREAM_TIMEOUT);
    let detail = client
        .status_detail()
        .await
        // The read key's refusal is the mirror's too (like every read).
        .map_err(|e| read_error(shared, connection.id, e))?;
    match detail.hub_id.as_deref() {
        Some(alarm_hub) if same_hub_id(alarm_hub, &hub_id) => {}
        alarm_hub => {
            return Err(ServerError::new(
                ErrorCode::HubMismatch,
                format!(
                "the alarm server is for the Hub {}, the server relays {hub_id}; nothing was sent",
                alarm_hub.unwrap_or("(none)")
            ),
            ))
        }
    }
    if labels {
        takes_labels(shared, connection.id, &client, &hub_id).await?;
    }
    // The setting may have changed while the detail was read: the apply
    // goes only to the connection the screen read, while the source is
    // still the alarm server (switching the source keeps the connection's
    // id, #549 Codex) and the server still relays the Hub just compared.
    let connection = shared.alarm_connection_of(connection_id)?;
    source_is_alarm_server(shared)?;
    if relayed_hub(shared)? != hub_id {
        return Err(ServerError::new(
            ErrorCode::HubMismatch,
            "the relayed Hub changed while the alarm server was read; nothing was sent",
        ));
    }
    Ok((connection, hub_id))
}

/// Whether any definition of the list carries `labels`.
fn any_labels(definitions: &[Value]) -> bool {
    definitions.iter().any(|d| d.get("labels").is_some())
}

/// Reads the snapshot for the history's position, which only an alarm
/// server that lists by `labels` gives (module doc). Never kept for the
/// next apply.
async fn takes_labels(
    shared: &Shared,
    connection_id: AlarmConnectionId,
    client: &AlarmServerClient,
    hub_id: &str,
) -> Result<(), ServerError> {
    let unconfirmed = |why: String| {
        ServerError::new(
            ErrorCode::AlarmLabelsUnconfirmed,
            format!(
                "whether the alarm server supports labels is not known ({why}); nothing was sent"
            ),
        )
    };
    let snapshot = client.snapshot().await.map_err(|e| {
        let error = read_error(shared, connection_id, e);
        // A refused key has its own way out; any other failure leaves the
        // version unknown.
        match error.code {
            ErrorCode::AlarmKeyInvalid => error,
            _ => unconfirmed(error.message),
        }
    })?;
    match snapshot.hub_id.as_deref() {
        Some(alarm_hub) if same_hub_id(alarm_hub, hub_id) => {}
        alarm_hub => {
            return Err(unconfirmed(format!(
                "its snapshot is of the Hub {}",
                alarm_hub.unwrap_or("(none)")
            )))
        }
    }
    if snapshot.history().is_none() {
        return Err(ServerError::new(
            ErrorCode::AlarmLabelsUnsupported,
            "this version of the alarm server does not support labels; nothing was sent",
        ));
    }
    Ok(())
}

/// `alarm_source_provisional` unless the alarm source is the alarm server.
pub(super) fn source_is_alarm_server(shared: &Shared) -> Result<(), ServerError> {
    if shared.alarm_mirror_status()?.alarm_source != AlarmSource::AlarmServer {
        return Err(ServerError::new(
            ErrorCode::AlarmSourceProvisional,
            "the alarm source is the provisional Engine; switch it to the alarm server before applying; nothing was sent",
        ));
    }
    Ok(())
}

/// The Hub id the server relays, or `hub_unidentified`.
pub(super) fn relayed_hub(shared: &Shared) -> Result<String, ServerError> {
    shared.relayed_hub_id().ok_or_else(|| {
        ServerError::new(
            ErrorCode::HubUnidentified,
            "the server has no Hub id yet, so the alarm definitions cannot be applied; nothing was sent",
        )
    })
}

/// Sends the checked request once and reads its 200.
#[allow(clippy::too_many_arguments)]
async fn send(
    shared: &Shared,
    connection_id: AlarmConnectionId,
    confirmed_hub: &str,
    labels: bool,
    token: &AlarmSessionToken,
    takeover: bool,
    headers: Vec<(reqwest::header::HeaderName, String)>,
    body: Vec<u8>,
) -> Result<AlarmDefinitionsApplied, ServerError> {
    let (connection, hub_id) = checked(shared, connection_id, confirmed_hub, labels).await?;
    let path = definitions_path(&hub_id, takeover)?;
    let method = if takeover {
        reqwest::Method::POST
    } else {
        reqwest::Method::PUT
    };
    let what = if takeover { "takeover" } else { "apply" };
    let answer = send_with_session(
        &connection,
        SESSION_UPSTREAM_TIMEOUT,
        method,
        &path,
        token,
        &headers,
        Some(body),
    )
    .await
    .map_err(|e| unknown_result(e, what))?;
    if answer.status != 200 {
        return Err(session_refusal(answer.status, &answer.body, token));
    }
    // A 200 that cannot be read may still have applied: unknown.
    let read: AppliedAnswer = serde_json::from_slice(&answer.body).map_err(|_| uncertain(what))?;
    Ok(AlarmDefinitionsApplied {
        connection_id: connection.id,
        hub_id,
        etag: answer.etag,
        unchanged: read.unchanged,
        applied: read.applied.into(),
        added: read.added,
        changed: read.changed,
        removed: read.removed,
        display_changed: read.display_changed,
        ended: read.ended,
    })
}

fn non_empty(text: &str, what: &str) -> Result<(), ServerError> {
    if text.trim().is_empty() {
        return Err(ServerError::new(
            ErrorCode::InvalidRequest,
            format!("{what} is required"),
        ));
    }
    Ok(())
}

/// Relays one definitions `PUT` (module doc).
pub(crate) async fn put(
    shared: &Shared,
    token: &AlarmSessionToken,
    request: &AlarmDefinitionsPut,
) -> Result<AlarmDefinitionsApplied, ServerError> {
    non_empty(&request.project_id, "the project id")?;
    let header = match &request.precondition {
        AlarmApplyPrecondition::NoneApplied => (reqwest::header::IF_NONE_MATCH, "*".to_owned()),
        AlarmApplyPrecondition::IfMatch { etag } => {
            non_empty(etag, "the ETag")?;
            (reqwest::header::IF_MATCH, etag.clone())
        }
    };
    let body = serde_json::to_vec(&PutBody {
        project_id: &request.project_id,
        revision: request.revision,
        hash: &request.hash,
        definitions: &request.definitions,
    })
    .map_err(internal)?;
    send(
        shared,
        request.connection_id,
        &request.hub_id,
        any_labels(&request.definitions),
        token,
        false,
        vec![header],
        body,
    )
    .await
}

/// Relays one takeover (module doc).
pub(crate) async fn takeover(
    shared: &Shared,
    token: &AlarmSessionToken,
    request: &AlarmDefinitionsTakeover,
) -> Result<AlarmDefinitionsApplied, ServerError> {
    non_empty(&request.project_id, "the project id")?;
    non_empty(&request.from_project_id, "the project taken over")?;
    non_empty(&request.if_match, "the ETag")?;
    let body = serde_json::to_vec(&TakeoverBody {
        from_project_id: &request.from_project_id,
        project_id: &request.project_id,
        revision: request.revision,
        hash: &request.hash,
        definitions: &request.definitions,
    })
    .map_err(internal)?;
    send(
        shared,
        request.connection_id,
        &request.hub_id,
        any_labels(&request.definitions),
        token,
        true,
        vec![(reqwest::header::IF_MATCH, request.if_match.clone())],
        body,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rejection(status: u16, body: Value) -> AlarmApplyRejection {
        AlarmApplyRejection::of_upstream(&AlarmUpstreamError { status, body })
    }

    #[test]
    fn the_path_names_the_hub_as_one_segment() {
        assert_eq!(
            definitions_path("hub-1", false).unwrap(),
            "/api/v1/definitions/hub-1"
        );
        assert_eq!(
            definitions_path("a/b c", true).unwrap(),
            "/api/v1/definitions/a%2Fb%20c/takeover"
        );
    }

    #[test]
    fn each_refusal_of_the_table_is_named() {
        let cases = [
            (404, "not_applied", AlarmApplyRejection::NotApplied),
            (409, "not_applied", AlarmApplyRejection::NotApplied),
            (404, "unknown_hub", AlarmApplyRejection::UnknownHub),
            (400, "hash_mismatch", AlarmApplyRejection::HashMismatch),
            (400, "bad_request", AlarmApplyRejection::BadRequest),
            (400, "same_project", AlarmApplyRejection::SameProject),
            (409, "revision_reused", AlarmApplyRejection::RevisionReused),
            (
                428,
                "precondition_required",
                AlarmApplyRejection::PreconditionRequired,
            ),
            (503, "store_error", AlarmApplyRejection::StoreError),
            (503, "engine_stopped", AlarmApplyRejection::EngineStopped),
        ];
        for (status, kind, expected) in cases {
            assert_eq!(
                rejection(status, json!({ "kind": kind, "message": "…" })),
                expected
            );
        }
        assert_eq!(
            rejection(
                409,
                json!({ "kind": "other_project", "current_project_id": "p0" })
            ),
            AlarmApplyRejection::OtherProject {
                current_project_id: Some("p0".into())
            }
        );
        assert_eq!(
            rejection(
                409,
                json!({ "kind": "from_project_mismatch", "current_project_id": "p2" })
            ),
            AlarmApplyRejection::FromProjectMismatch {
                current_project_id: Some("p2".into())
            }
        );
        assert_eq!(
            rejection(
                412,
                json!({ "kind": "precondition_failed", "current_etag": "\"h-2-ab\"" })
            ),
            AlarmApplyRejection::PreconditionFailed {
                current_etag: Some("\"h-2-ab\"".into())
            }
        );
        assert_eq!(
            rejection(
                400,
                json!({ "kind": "invalid_definitions", "problems": [
                { "index": 1, "id": "a2", "field": "source.tag", "code": "empty", "message": "空" }
            ] })
            ),
            AlarmApplyRejection::InvalidDefinitions {
                problems: vec![AlarmDefinitionProblem {
                    index: 1,
                    id: Some("a2".into()),
                    field: "source.tag".into(),
                    code: "empty".into(),
                    message: "空".into(),
                }]
            }
        );
        assert_eq!(
            rejection(418, json!({ "kind": "teapot" })),
            AlarmApplyRejection::Other {
                status: 418,
                upstream_kind: "teapot".into()
            }
        );
    }

    #[test]
    fn only_an_alarm_rejected_error_has_a_refusal() {
        let error = ServerError::new(ErrorCode::AlarmUncertain, "x");
        assert_eq!(AlarmApplyRejection::of(&error), None);
    }

    #[test]
    fn the_requests_read_their_wire_form() {
        let put: AlarmDefinitionsPut = serde_json::from_value(json!({
            "connectionId": "00000000-0000-0000-0000-000000000001", "hubId": "hub-1",
            "projectId": "p1", "revision": 2, "hash": "ab", "definitions": [{ "id": "a1" }],
            "precondition": { "kind": "ifMatch", "etag": "\"e\"" }
        }))
        .unwrap();
        assert_eq!(put.hub_id, "hub-1");
        assert_eq!(
            put.precondition,
            AlarmApplyPrecondition::IfMatch {
                etag: "\"e\"".into()
            }
        );
        let first: AlarmApplyPrecondition =
            serde_json::from_value(json!({ "kind": "noneApplied" })).unwrap();
        assert_eq!(first, AlarmApplyPrecondition::NoneApplied);
    }
}
