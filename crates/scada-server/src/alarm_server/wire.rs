//! What the alarm server (banto-industrial `banto-alarm-server`, #1439)
//! sends and receives, as read from its source at `16fec37b` (design
//! `docs/design/runtime/alarm-server-connection.md` §2).
//!
//! The field names follow the upstream structs (`alarms.rs`, `api.rs`,
//! `history.rs`, `ack.rs`, `apply.rs`, `store.rs`). Responses are read
//! tolerantly: unknown fields are ignored (the upstream may add some), and
//! every enum the stream depends on has an `Unknown` fallback so a new value
//! does not break the connection. `detail` and `value` stay raw JSON.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

/// `GET /api/v1/status` (no authentication).
pub(crate) const STATUS_PATH: &str = "/api/v1/status";
/// `GET /api/v1/status/detail` (`alarm.read`).
pub(crate) const STATUS_DETAIL_PATH: &str = "/api/v1/status/detail";
/// `GET /api/v1/alarms/snapshot` (`alarm.read`).
pub(crate) const SNAPSHOT_PATH: &str = "/api/v1/alarms/snapshot";
/// WebSocket `/api/v1/alarms/stream` (`alarm.read`).
pub(crate) const STREAM_PATH: &str = "/api/v1/alarms/stream";
/// `POST /api/v1/alarms/ack` (a login session with `alarm.ack` only).
pub(crate) const ACK_PATH: &str = "/api/v1/alarms/ack";
/// `GET /api/v1/alarms/history` (`alarm.read`), newest first.
pub(crate) const HISTORY_PATH: &str = "/api/v1/alarms/history";
/// `GET /api/v1/alarms/events` (`alarm.read`), oldest first.
pub(crate) const EVENTS_PATH: &str = "/api/v1/alarms/events";
/// `GET` / `PUT /api/v1/definitions/{hubId}`, followed by the Hub's id.
pub(crate) const DEFINITIONS_PATH_PREFIX: &str = "/api/v1/definitions/";

/// `engine.state`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineState {
    /// No definitions applied (not judging).
    NotApplied,
    /// Judging the first values of the tags after a start or an outage
    /// (`pending_reconcile` tags left).
    Reconciling,
    Running,
    /// Engine-wide unavailable (`reason`).
    Unavailable,
    #[serde(other)]
    Unknown,
}

/// `engine.reason` (only with `unavailable`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineUnavailableReason {
    Disconnected,
    ReceiveLost,
    /// The Hub it reached reported another `hub_id`.
    HubMismatch,
    #[serde(other)]
    Unknown,
}

/// `engine.unavailable_conditions`: per-condition unavailability counted by
/// reason.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UnavailableConditions {
    pub initial_value: u64,
    pub stale: u64,
    pub bad: u64,
    pub unresolved: u64,
    pub no_value: u64,
    pub type_mismatch: u64,
    pub non_finite: u64,
}

/// `engine` of the snapshot, the stream and `status/detail`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineStatus {
    pub state: EngineState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<EngineUnavailableReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_reconcile: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable_conditions: Option<UnavailableConditions>,
    /// Why the last result could not be stored ("履歴に書けません").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store_error: Option<String>,
}

/// A condition's `display`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConditionDisplay {
    Normal,
    /// Waiting for the on-delay.
    Pending,
    ActiveUnacked,
    ActiveAcked,
    ReturnedUnacked,
    #[serde(other)]
    Unknown,
}

/// A condition's running `delay`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DelayKind {
    OnDelay,
    OffDelay,
    #[serde(other)]
    Unknown,
}

/// A condition's `unavailable` reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConditionUnavailable {
    InitialValue,
    Stale,
    Bad,
    Unresolved,
    NoValue,
    TypeMismatch,
    NonFinite,
    #[serde(other)]
    Unknown,
}

/// `severity` (the Project's `AlarmSeverity`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    High,
    Medium,
    Low,
    #[serde(other)]
    Unknown,
}

/// `order_key`: the order of occurrences (session generation, Engine seq).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct OrderKey {
    pub generation: u64,
    pub seq: u64,
}

/// Keeps a `null` apart from a field that is not there (`None`).
fn present<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

/// One condition of the snapshot or a `change` (upstream `ConditionView`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Condition {
    /// The alarm's id.
    pub id: String,
    pub display: ConditionDisplay,
    pub active: bool,
    pub acked: bool,
    /// The current occurrence (UUID v7); null if it never occurred.
    #[serde(default)]
    pub occurrence: Option<String>,
    #[serde(default)]
    pub recurrence: u32,
    #[serde(default)]
    pub delay: Option<DelayKind>,
    #[serde(default)]
    pub awaiting_reoccurrence: bool,
    #[serde(default)]
    pub unavailable: Option<ConditionUnavailable>,
    #[serde(default)]
    pub order_key: Option<OrderKey>,
    #[serde(default)]
    pub occurred_at_ms: Option<i64>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub severity: Option<Severity>,
    /// The classification keys of the definition applied now, as they came
    /// (`{}`, `null`); absent from an alarm server without them.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub labels: Option<Value>,
}

/// `applied` of the snapshot and a `change`: the applied version.
///
/// Unlike the `GET /api/v1/definitions/{hubId}` body ([`AppliedVersion`])
/// it carries no `apply_generation`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedDefinitions {
    pub project_id: String,
    pub revision: u64,
    pub hash: String,
    pub applied_at_ms: i64,
    #[serde(default)]
    pub applied_by: Option<String>,
    /// The number of enabled definitions being judged.
    #[serde(default)]
    pub alarms: u64,
}

/// `GET /api/v1/alarms/snapshot`, and the first `snapshot` of the stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Snapshot {
    pub(crate) generation: u64,
    pub(crate) session_id: String,
    pub(crate) seq: u64,
    pub(crate) version: u64,
    #[serde(default)]
    pub(crate) hub_id: Option<String>,
    /// The history's id and the last serial number this state includes: the
    /// `events` of the changes that follow continue from `history_seq` + 1
    /// without a hole. Missing before upstream #1672 (`v0.3.0-alpha.11`).
    #[serde(default)]
    pub(crate) history_id: Option<String>,
    #[serde(default)]
    pub(crate) history_seq: Option<i64>,
    pub(crate) engine: EngineStatus,
    #[serde(default)]
    pub(crate) applied: Option<AppliedDefinitions>,
    #[serde(default)]
    pub(crate) conditions: Vec<Condition>,
}

impl Snapshot {
    /// The history position, when the alarm server gives both parts.
    pub(crate) fn history(&self) -> Option<(&str, i64)> {
        self.history_id.as_deref().zip(self.history_seq)
    }
}

/// One stored result (`change` of the stream): `seq` is the previous + 1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Change {
    pub(crate) generation: u64,
    pub(crate) session_id: String,
    pub(crate) seq: u64,
    pub(crate) version: u64,
    pub(crate) engine: EngineStatus,
    /// The changed conditions after the result.
    #[serde(default)]
    pub(crate) conditions: Vec<Condition>,
    /// The ids of conditions that ended and are gone.
    #[serde(default)]
    pub(crate) removed: Vec<String>,
    /// The events written by this result, in order.
    #[serde(default)]
    pub(crate) events: Vec<EventRow>,
    /// Present only when the result is an apply (left out otherwise).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) applied: Option<AppliedDefinitions>,
}

/// An Engine status change that does not advance `seq` (`status`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StatusUpdate {
    pub(crate) generation: u64,
    pub(crate) session_id: String,
    pub(crate) seq: u64,
    pub(crate) version: u64,
    pub(crate) engine: EngineStatus,
}

/// `reason` of `resync`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ResyncReason {
    /// The receiver fell behind (closed with 1013).
    Lagged,
    /// The sender found a skipped `seq`.
    Gap,
    #[default]
    #[serde(other)]
    Unknown,
}

/// One text message of the WebSocket stream, told apart by `type`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum StreamMessage {
    Snapshot(Box<Snapshot>),
    Change(Box<Change>),
    Status(StatusUpdate),
    Resync {
        #[serde(default)]
        reason: ResyncReason,
    },
    /// A `type` this client does not know: ignored.
    #[serde(other)]
    Unknown,
}

/// `GET /api/v1/status` (no authentication: the version and the Engine
/// state only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PublicStatus {
    pub(crate) version: String,
    pub(crate) engine: PublicEngine,
}

/// `engine` of [`PublicStatus`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PublicEngine {
    pub(crate) state: EngineState,
}

/// `session` of `status/detail`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SessionInfo {
    pub(crate) id: String,
    /// Starts at 1 and grows with each start of the alarm server.
    pub(crate) generation: i64,
}

/// `hub` of `status/detail`: the alarm server's own Hub subscription.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct HubLinkStatus {
    pub(crate) connection: String,
    #[serde(default)]
    pub(crate) last_error: Option<String>,
    #[serde(default)]
    pub(crate) observed_hub_id: Option<String>,
    #[serde(default)]
    pub(crate) hub_id_matches: Option<bool>,
}

/// `tls` of `status/detail` (null without `tls_listen`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TlsStatus {
    /// The address it listens on, such as `0.0.0.0:8726`.
    pub(crate) listen: String,
    /// SHA-256 of the certificate (DER), uppercase hex separated by colons.
    pub(crate) fingerprint: String,
    pub(crate) not_after_ms: i64,
    pub(crate) expires_soon: bool,
    pub(crate) expired: bool,
}

/// `GET /api/v1/status/detail` (`alarm.read`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StatusDetail {
    pub(crate) version: String,
    #[serde(default)]
    pub(crate) hub_id: Option<String>,
    pub(crate) history_id: String,
    pub(crate) session: SessionInfo,
    pub(crate) engine: EngineStatus,
    #[serde(default)]
    pub(crate) hub: Option<HubLinkStatus>,
    #[serde(default)]
    pub(crate) tls: Option<TlsStatus>,
}

/// One row of `events`: the `events` of a `change`, and the rows of the
/// history and catch-up responses.
///
/// `kind` stays a string (`occurred`, `ended`, `definitionsApplied`, …):
/// the history shows names it does not know. `source` and `hub_id` come
/// with the history and catch-up rows only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventRow {
    /// The history's serial number (the catch-up cursor's `seq`).
    pub seq: i64,
    /// UUID v7, for removing duplicates.
    pub event_id: String,
    pub wall_time_ms: i64,
    #[serde(default)]
    pub observed_time_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hub_id: Option<String>,
    pub kind: String,
    #[serde(default)]
    pub alarm_id: Option<String>,
    #[serde(default)]
    pub occurrence: Option<String>,
    #[serde(default)]
    pub recurrence: Option<i64>,
    #[serde(default)]
    pub value: Option<Value>,
    #[serde(default)]
    pub quality: Option<String>,
    /// Attribution depends on actor_source. Never infer identity from a name.
    #[serde(default)]
    pub actor: Option<String>,
    #[serde(default)]
    pub actor_account_id: Option<i64>,
    #[serde(default)]
    pub actor_account_uid: Option<String>,
    #[serde(default)]
    pub actor_source: Option<String>,
    #[serde(default)]
    pub actor_scada_id: Option<String>,
    #[serde(default)]
    pub actor_terminal: Option<String>,
    #[serde(default)]
    pub actor_api_key_id: Option<i64>,
    #[serde(default)]
    pub actor_api_key_label: Option<String>,
    /// The Project the event belongs to; null is none or unknown, never the
    /// current Project.
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub project_revision: Option<i64>,
    /// The classification keys of the definition when the event was
    /// written, as they came (`null`: not an alarm's event, or none);
    /// absent from an alarm server without them.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub labels: Option<Value>,
    #[serde(default)]
    pub detail: Value,
}

impl EventRow {
    /// Whether the occurrence, reoccurrence or return happened while the
    /// value could not be evaluated (`detail.changedWhileUnavailable`; the
    /// exact time is unknown).
    pub fn changed_while_unavailable(&self) -> bool {
        self.detail.get("changedWhileUnavailable") == Some(&Value::Bool(true))
    }
}

/// `GET /api/v1/alarms/history`: newest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct HistoryResponse {
    pub(crate) history_id: String,
    #[serde(default)]
    pub(crate) events: Vec<EventRow>,
    /// Pass as `before` for older events; null when there are none.
    #[serde(default)]
    pub(crate) next_before: Option<i64>,
}

/// `reset_reason` of the catch-up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ResetReason {
    /// The cursor's history id is not the current one (rebuilt, replaced or
    /// restored database).
    HistoryChanged,
    /// The cursor's seq has not been assigned in this history.
    CursorAhead,
    #[default]
    #[serde(other)]
    Unknown,
}

/// `gap` of the catch-up: serial numbers that are gone (both ends
/// included).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Gap {
    pub(crate) from: i64,
    pub(crate) to: i64,
}

/// `GET /api/v1/alarms/events`: oldest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct EventsResponse {
    pub(crate) history_id: String,
    pub(crate) reset: bool,
    #[serde(default)]
    pub(crate) reset_reason: Option<ResetReason>,
    #[serde(default)]
    pub(crate) gap: Option<Gap>,
    #[serde(default)]
    pub(crate) events: Vec<EventRow>,
    /// The next `after`: `<history id>:<seq>`.
    pub(crate) next: String,
    pub(crate) more: bool,
}

/// `GET /api/v1/definitions/{hubId}`: the applied version and its list
/// (`ETag` in the header).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AppliedVersion {
    #[serde(default)]
    pub(crate) hub_id: Option<String>,
    pub(crate) project_id: String,
    pub(crate) revision: u64,
    pub(crate) hash: String,
    pub(crate) applied_at_ms: i64,
    #[serde(default)]
    pub(crate) applied_by: Option<String>,
    /// Grows with each apply that changes the copy (not with `unchanged`).
    pub(crate) apply_generation: u64,
    /// The applied definitions as sent (the Project's JSON).
    #[serde(default)]
    pub(crate) definitions: Vec<Value>,
}

impl AppliedVersion {
    /// Whether this is the version a snapshot or `change` names (same
    /// Project, revision and hash).
    pub(crate) fn is(&self, applied: &AppliedDefinitions) -> bool {
        self.project_id == applied.project_id
            && self.revision == applied.revision
            && self.hash == applied.hash
    }
}

/// One item of an ACK: the occurrence the operator sees.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AckItem {
    pub id: String,
    pub occurrence: String,
    pub recurrence: u32,
}

/// `POST /api/v1/alarms/ack` body: 1 to 1000 items. The upstream refuses
/// unknown fields, so nothing else is sent (never a user name).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct AckRequest {
    pub(crate) items: Vec<AckItem>,
}

/// The result of one ACK item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AckOutcome {
    Accepted,
    /// Another occurrence (including one that is not active).
    OtherOccurrence,
    AlreadyAcknowledged,
    NotFound,
    StoreError,
    EngineStopped,
    HubMismatch,
    InternalError,
    #[serde(other)]
    Unknown,
}

/// One entry of `results`: the item's fields and `result`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AckItemResult {
    #[serde(flatten)]
    pub item: AckItem,
    pub result: AckOutcome,
}

/// `POST /api/v1/alarms/ack` response, in the order sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AckResponse {
    pub(crate) results: Vec<AckItemResult>,
}

/// An error body: `{"kind", "message", …}`.
///
/// Banto's own errors (`unauthorized`, `forbidden`) carry no `message`;
/// the definitions API adds fields by kind (`computed`, `problems`,
/// `current_project_id`, `current_etag`), kept in `extra`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct ErrorBody {
    pub(crate) kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) message: Option<String>,
    #[serde(flatten)]
    pub(crate) extra: Map<String, Value>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn engine_running() -> Value {
        json!({ "state": "running", "unavailable_conditions": {
            "initial_value": 0, "stale": 1, "bad": 0, "unresolved": 0,
            "no_value": 0, "type_mismatch": 0, "non_finite": 0 } })
    }

    #[test]
    fn a_snapshot_reads_every_condition_field() {
        let body = json!({
            "generation": 3, "session_id": "s1", "seq": 7, "version": 9, "hub_id": "hub-1",
            "engine": engine_running(),
            "applied": { "project_id": "p1", "revision": 2, "hash": "ab", "applied_at_ms": 5,
                         "applied_by": "op", "alarms": 1 },
            "conditions": [{
                "id": "a1", "display": "returned_unacked", "active": false, "acked": false,
                "occurrence": "0193", "recurrence": 1, "delay": "off_delay",
                "awaiting_reoccurrence": true, "unavailable": "stale",
                "order_key": { "generation": 3, "seq": 6 }, "occurred_at_ms": 100,
                "name": "炉", "message": "炉 1 異常", "severity": "high",
                "added_later": 1
            }],
            "added_later": true
        });
        let snapshot: Snapshot = serde_json::from_value(body).unwrap();
        assert_eq!(snapshot.engine.state, EngineState::Running);
        assert_eq!(
            snapshot.engine.unavailable_conditions.unwrap().stale,
            1,
            "per-reason counts"
        );
        let applied = snapshot.applied.unwrap();
        assert_eq!((applied.revision, applied.alarms), (2, 1));
        let condition = &snapshot.conditions[0];
        assert_eq!(condition.display, ConditionDisplay::ReturnedUnacked);
        assert_eq!(condition.delay, Some(DelayKind::OffDelay));
        assert_eq!(condition.unavailable, Some(ConditionUnavailable::Stale));
        assert_eq!(
            condition.order_key,
            Some(OrderKey {
                generation: 3,
                seq: 6
            })
        );
        assert_eq!(condition.severity, Some(Severity::High));
    }

    #[test]
    fn labels_keep_absent_null_and_empty_apart() {
        for labels in [
            None,
            Some(Value::Null),
            Some(json!({})),
            Some(json!({ "class": "major", "area": "A棟" })),
        ] {
            let mut condition =
                json!({ "id": "a1", "display": "normal", "active": false, "acked": true });
            let mut event =
                json!({ "seq": 1, "event_id": "e1", "wall_time_ms": 1, "kind": "occurred" });
            if let Some(labels) = &labels {
                condition["labels"] = labels.clone();
                event["labels"] = labels.clone();
            }
            let condition: Condition = serde_json::from_value(condition).unwrap();
            let event: EventRow = serde_json::from_value(event).unwrap();
            assert_eq!((&condition.labels, &event.labels), (&labels, &labels));
            for out in [
                serde_json::to_value(condition).unwrap(),
                serde_json::to_value(event).unwrap(),
            ] {
                assert_eq!(out.get("labels"), labels.as_ref());
            }
        }
    }

    #[test]
    fn a_condition_that_never_occurred_has_nulls() {
        let condition: Condition = serde_json::from_value(json!({
            "id": "a1", "display": "normal", "active": false, "acked": true,
            "occurrence": null, "recurrence": 0, "delay": null, "awaiting_reoccurrence": false,
            "unavailable": null, "order_key": null, "occurred_at_ms": null,
            "name": null, "message": null, "severity": null
        }))
        .unwrap();
        assert_eq!(condition.occurrence, None);
        assert_eq!(condition.severity, None);
    }

    #[test]
    fn unknown_enum_values_do_not_break_the_stream() {
        let condition: Condition = serde_json::from_value(json!({
            "id": "a1", "display": "shelved", "active": true, "acked": false,
            "delay": "hold", "unavailable": "quarantined", "severity": "critical"
        }))
        .unwrap();
        assert_eq!(condition.display, ConditionDisplay::Unknown);
        assert_eq!(condition.delay, Some(DelayKind::Unknown));
        assert_eq!(condition.unavailable, Some(ConditionUnavailable::Unknown));
        assert_eq!(condition.severity, Some(Severity::Unknown));
        let engine: EngineStatus =
            serde_json::from_value(json!({ "state": "paused", "reason": "power" })).unwrap();
        assert_eq!(engine.state, EngineState::Unknown);
        assert_eq!(engine.reason, Some(EngineUnavailableReason::Unknown));
    }

    #[test]
    fn stream_messages_are_told_apart_by_type() {
        let change: StreamMessage = serde_json::from_value(json!({
            "type": "change", "generation": 3, "session_id": "s1", "seq": 8, "version": 10,
            "engine": { "state": "unavailable", "reason": "receive_lost" },
            "conditions": [], "removed": ["a2"],
            "events": [{
                "seq": 41, "event_id": "e1", "wall_time_ms": 1000, "observed_time_ms": null,
                "kind": "occurred", "alarm_id": "a1", "occurrence": "0193", "recurrence": 0,
                "value": true, "quality": "good", "actor": null, "actor_account_id": null,
                "actor_account_uid": null, "project_id": "p1", "project_revision": 2,
                "detail": { "kind": "occurred", "changedWhileUnavailable": true }
            }]
        }))
        .unwrap();
        let StreamMessage::Change(change) = change else {
            panic!("a change");
        };
        assert_eq!(
            change.engine.reason,
            Some(EngineUnavailableReason::ReceiveLost)
        );
        assert_eq!(change.removed, ["a2"]);
        assert_eq!(change.applied, None, "only an apply carries `applied`");
        assert!(change.events[0].changed_while_unavailable());
        assert_eq!(change.events[0].source, None);

        let status: StreamMessage = serde_json::from_value(json!({
            "type": "status", "generation": 3, "session_id": "s1", "seq": 8, "version": 11,
            "engine": { "state": "reconciling", "pending_reconcile": 2 }
        }))
        .unwrap();
        assert!(matches!(status, StreamMessage::Status(ref s) if s.version == 11));

        for (reason, expected) in [
            ("lagged", ResyncReason::Lagged),
            ("gap", ResyncReason::Gap),
            ("other", ResyncReason::Unknown),
        ] {
            let message: StreamMessage =
                serde_json::from_value(json!({ "type": "resync", "reason": reason })).unwrap();
            assert_eq!(message, StreamMessage::Resync { reason: expected });
        }
        let unknown: StreamMessage =
            serde_json::from_value(json!({ "type": "heartbeat", "at": 1 })).unwrap();
        assert_eq!(unknown, StreamMessage::Unknown);
    }

    #[test]
    fn the_status_bodies_read_engine_hub_and_tls() {
        let public: PublicStatus = serde_json::from_value(
            json!({ "version": "0.1.0", "engine": { "state": "not_applied" } }),
        )
        .unwrap();
        assert_eq!(public.engine.state, EngineState::NotApplied);
        let detail: StatusDetail = serde_json::from_value(json!({
            "version": "0.1.0", "hub_id": "hub-1", "history_id": "h1",
            "session": { "id": "s1", "generation": 3 },
            "engine": { "state": "unavailable", "reason": "hub_mismatch" },
            "hub": { "connection": "live", "observed_hub_id": "hub-2", "hub_id_matches": false },
            "tls": { "listen": "0.0.0.0:8726", "fingerprint": "AB:CD", "not_after_ms": 2,
                     "expires_soon": false, "expired": false }
        }))
        .unwrap();
        assert_eq!(detail.session.generation, 3);
        assert_eq!(
            detail.engine.reason,
            Some(EngineUnavailableReason::HubMismatch)
        );
        assert_eq!(detail.hub.unwrap().hub_id_matches, Some(false));
        assert_eq!(detail.tls.unwrap().fingerprint, "AB:CD");
        let plain: StatusDetail = serde_json::from_value(json!({
            "version": "0.1.0", "hub_id": null, "history_id": "h1",
            "session": { "id": "s1", "generation": 1 },
            "engine": { "state": "not_applied" }, "hub": null, "tls": null
        }))
        .unwrap();
        assert_eq!(plain.tls, None);
    }

    #[test]
    fn attribution_round_trips_across_the_mirror_and_catch_up() {
        let row: EventRow = serde_json::from_value(json!({
            "seq": 1, "event_id": "a", "wall_time_ms": 5, "kind": "acked",
            "actor": "op", "actor_source": "scada", "actor_scada_id": "sub1",
            "actor_terminal": "T1", "actor_api_key_id": 2, "actor_api_key_label": "A"
        }))
        .unwrap();
        assert_eq!(row.actor_account_uid, None);
        let out = serde_json::to_value(row).unwrap();
        assert_eq!(out["actor_source"], "scada");
        assert_eq!(out["actor_scada_id"], "sub1");
        assert_eq!(out["actor_terminal"], "T1");
        assert_eq!(out["actor_api_key_id"], 2);
        assert_eq!(out["actor_api_key_label"], "A");
    }

    #[test]
    fn history_and_catch_up_responses_read_their_cursors() {
        let history: HistoryResponse = serde_json::from_value(json!({
            "history_id": "h1", "next_before": 40,
            "events": [{ "seq": 41, "event_id": "e1", "wall_time_ms": 1, "source": "alarmServer",
                         "hub_id": "hub-1", "kind": "acked", "actor": "op", "detail": {} }]
        }))
        .unwrap();
        assert_eq!(history.next_before, Some(40));
        assert_eq!(history.events[0].source.as_deref(), Some("alarmServer"));
        let events: EventsResponse = serde_json::from_value(json!({
            "history_id": "h2", "reset": true, "reset_reason": "history_changed",
            "gap": { "from": 1, "to": 3 }, "events": [], "next": "h2:3", "more": false
        }))
        .unwrap();
        assert_eq!(events.reset_reason, Some(ResetReason::HistoryChanged));
        assert_eq!(events.gap, Some(Gap { from: 1, to: 3 }));
    }

    #[test]
    fn the_applied_version_matches_the_snapshot_by_project_revision_and_hash() {
        let version: AppliedVersion = serde_json::from_value(json!({
            "project_id": "p1", "revision": 2, "hash": "ab", "applied_at_ms": 5,
            "applied_by": null, "apply_generation": 4, "hub_id": "hub-1",
            "definitions": [{ "id": "a1" }]
        }))
        .unwrap();
        assert_eq!(version.apply_generation, 4);
        let mut applied = AppliedDefinitions {
            project_id: "p1".into(),
            revision: 2,
            hash: "ab".into(),
            applied_at_ms: 0,
            applied_by: Some("other".into()),
            alarms: 1,
        };
        assert!(version.is(&applied));
        applied.revision = 3;
        assert!(!version.is(&applied));
    }

    #[test]
    fn an_ack_sends_only_items_and_reads_flat_results() {
        let request = AckRequest {
            items: vec![AckItem {
                id: "a1".into(),
                occurrence: "0193".into(),
                recurrence: 0,
            }],
        };
        assert_eq!(
            serde_json::to_value(&request).unwrap(),
            json!({ "items": [{ "id": "a1", "occurrence": "0193", "recurrence": 0 }] })
        );
        let response: AckResponse = serde_json::from_value(json!({ "results": [
            { "id": "a1", "occurrence": "0193", "recurrence": 0, "result": "accepted" },
            { "id": "a2", "occurrence": "0194", "recurrence": 1, "result": "other_occurrence" },
            { "id": "a3", "occurrence": "0195", "recurrence": 0, "result": "hub_mismatch" },
            { "id": "a4", "occurrence": "0196", "recurrence": 0, "result": "later_kind" }
        ]}))
        .unwrap();
        let results: Vec<AckOutcome> = response.results.iter().map(|r| r.result).collect();
        assert_eq!(
            results,
            [
                AckOutcome::Accepted,
                AckOutcome::OtherOccurrence,
                AckOutcome::HubMismatch,
                AckOutcome::Unknown
            ]
        );
        assert_eq!(response.results[1].item.recurrence, 1);
    }

    #[test]
    fn an_error_body_keeps_the_fields_of_its_kind() {
        let conflict: ErrorBody = serde_json::from_value(json!({
            "kind": "precondition_failed", "message": "…", "current_etag": "\"h1-4-ab\""
        }))
        .unwrap();
        assert_eq!(conflict.kind, "precondition_failed");
        assert_eq!(conflict.extra["current_etag"], json!("\"h1-4-ab\""));
        let forbidden: ErrorBody = serde_json::from_value(json!({ "kind": "forbidden" })).unwrap();
        assert_eq!(forbidden.message, None);
    }
}
