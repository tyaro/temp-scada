//! Request / response types shared by every [`crate::ServerClient`]
//! implementation (design §4: the in-process client uses the same types as
//! HTTP). JSON field names are camelCase (design §5).

use serde::{Deserialize, Serialize};

use crate::ids::{InstanceId, ServiceId, TagId};
use crate::tagout::{EquipmentTag, TagoutState};

/// The server's phase (design §3-7). The phase belongs to the server's
/// settings, not to the terminal. Until those settings exist (S9b-2 and
/// later) the core always reports [`ServerPhase::Commissioning`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerPhase {
    /// Development and initial setup: no login required.
    Commissioning,
    /// Operation.
    Operational,
}

/// Whether the server can relay a write to the Hub now (S9b-5c, design §6-7):
/// it has a Hub writer (the server's write key) or why not. For display only;
/// a write is still decided by the server (`hub_unavailable`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WriterStatus {
    /// The server has a Hub writer (whether the Hub takes the key is known
    /// only when it writes).
    Ready,
    /// No Hub writer: the server's terminal has no write key registered, or
    /// the key is for another Hub endpoint than the record applied to the
    /// server (PR-E1). Whether the server runs in an Editor or in Runtime
    /// does not matter: both relay writes with the applied writer.
    NoWriter,
    /// An older server that does not say, or a value this build does not
    /// know.
    #[default]
    #[serde(other)]
    Unknown,
}

/// The state of the server's link to the Hub it reads (PR-R1, terminal
/// connection design §3.3, §7.1 の 9). The server's Hub watch reads the
/// Hub's status every [`crate::HUB_WATCH_INTERVAL`]; the queries
/// (`/api/v1/hub/*`) update it too.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HubLinkState {
    /// The Hub answered its status with the write contract and a `hub_id`.
    Connected,
    /// The Hub did not answer: refused, out of reach, or not within
    /// [`crate::HUB_QUERY_TIMEOUT`] (「server から Hub に届きません」).
    Unreachable,
    /// The Hub refused the server's read key (401 / 403).
    KeyInvalid,
    /// The Hub answered its status without the write contract. Only a Hub
    /// that answered is `unsupported`.
    Unsupported,
    /// The Hub answered with the write contract but without a `hub_id`, so
    /// what it answers cannot be tied to one Hub.
    Unidentified,
    /// The server has no Hub reader (or no stored Hub record to read with).
    NoReader,
    /// Not checked yet since the reader was set, an older server that does
    /// not say, or a value this build does not know.
    #[default]
    #[serde(other)]
    Unknown,
}

/// The server's link to the Hub, in the status and the subscription.
///
/// `generation` is counted by the server and advances only when the
/// `hub_id` changes, when the link was lost and is back, or when the
/// reader is replaced (§7.1 の 3).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HubLink {
    pub state: HubLinkState,
    /// The `hub_id` the Hub answered last while connected or unsupported;
    /// `None` otherwise.
    pub hub_id: Option<String>,
    pub generation: u64,
}

/// `GET /api/v1/identity` (design §5.1, #496 owner): which server this is,
/// and nothing more. A terminal reads it before it sends its key; it needs
/// none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdentityResponse {
    pub service_id: ServiceId,
}

/// `GET /api/v1/status` (design §5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusResponse {
    pub service_id: ServiceId,
    pub instance_id: InstanceId,
    /// The `scada-server` crate version.
    pub version: String,
    /// Milliseconds since this instance started.
    pub uptime_ms: u64,
    pub phase: ServerPhase,
    /// Listening URLs; empty when the host does not listen.
    pub listen: Vec<String>,
    /// Whether the server can relay writes now (S9b-5c). Absent from an
    /// older server: [`WriterStatus::Unknown`].
    #[serde(default)]
    pub writer: WriterStatus,
    /// The server's link to the Hub (PR-R1). Absent from an older server:
    /// [`HubLinkState::Unknown`].
    #[serde(default)]
    pub hub: HubLink,
}

/// The state a subscriber mirrors. It is for display only; decisions are
/// made by querying the server (design §3-9).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerState {
    /// A generic notice posted to the core; it lets the subscription be
    /// tested.
    pub notice: Option<String>,
    /// Whether the tags can be trusted (#315 T1).
    #[serde(default)]
    pub tagout: TagoutState,
    /// The tags placed now, in placing order (#315 T1). For display only:
    /// a write is checked by asking the server.
    #[serde(default)]
    pub tags: Vec<EquipmentTag>,
    /// The server's link to the Hub (PR-R1). For display only.
    #[serde(default)]
    pub hub: HubLink,
}

impl ServerState {
    /// Applies one change in `seq` order.
    pub fn apply(&mut self, change: &StateChange) {
        match change {
            StateChange::Notice { text } => self.notice = text.clone(),
            StateChange::TagPlaced { tag } => self.tags.push(EquipmentTag::clone(tag)),
            StateChange::TagRemoved { tag_id } => self.tags.retain(|t| t.id != *tag_id),
            StateChange::Tagout { tagout } => self.tagout = tagout.clone(),
            StateChange::Hub { hub } => self.hub = hub.clone(),
        }
    }
}

/// One change of [`ServerState`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StateChange {
    Notice {
        text: Option<String>,
    },
    TagPlaced {
        /// Boxed: a tag is far larger than the other changes (the JSON is
        /// the same).
        tag: Box<EquipmentTag>,
    },
    #[serde(rename_all = "camelCase")]
    TagRemoved {
        tag_id: TagId,
    },
    Tagout {
        tagout: TagoutState,
    },
    /// The server's link to the Hub changed (PR-R1).
    Hub {
        hub: HubLink,
    },
}

impl StateChange {
    /// Whether the change is about the tags (#315 T3a).
    pub fn is_tagout(&self) -> bool {
        !matches!(self, Self::Notice { .. } | Self::Hub { .. })
    }
}

/// A message of the subscription (`GET /api/v1/events`).
///
/// `seq` increases by one with every change of an instance. A snapshot
/// carries the `seq` of the last change it includes; the next change has
/// `seq + 1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerEvent {
    #[serde(rename_all = "camelCase")]
    Snapshot {
        instance_id: InstanceId,
        seq: u64,
        state: ServerState,
    },
    #[serde(rename_all = "camelCase")]
    Change {
        instance_id: InstanceId,
        seq: u64,
        change: StateChange,
    },
}

impl ServerEvent {
    pub fn instance_id(&self) -> InstanceId {
        match self {
            Self::Snapshot { instance_id, .. } | Self::Change { instance_id, .. } => *instance_id,
        }
    }

    pub fn seq(&self) -> u64 {
        match self {
            Self::Snapshot { seq, .. } | Self::Change { seq, .. } => *seq,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn status_uses_the_documented_camel_case_shape() {
        let status = StatusResponse {
            service_id: "0190a0b0-0000-7000-8000-000000000001".parse().unwrap(),
            instance_id: "0190a0b0-0000-7000-8000-000000000002".parse().unwrap(),
            version: "0.37.0".into(),
            uptime_ms: 12,
            phase: ServerPhase::Commissioning,
            listen: vec![],
            writer: WriterStatus::Ready,
            hub: HubLink {
                state: HubLinkState::Connected,
                hub_id: Some("hub-a".into()),
                generation: 2,
            },
        };
        assert_eq!(
            serde_json::to_value(&status).unwrap(),
            json!({
                "serviceId": "0190a0b0-0000-7000-8000-000000000001",
                "instanceId": "0190a0b0-0000-7000-8000-000000000002",
                "version": "0.37.0",
                "uptimeMs": 12,
                "phase": "commissioning",
                "listen": [],
                "writer": "ready",
                "hub": { "state": "connected", "hubId": "hub-a", "generation": 2 },
            })
        );
    }

    #[test]
    fn a_status_without_the_writer_reads_as_unknown() {
        let status: StatusResponse = serde_json::from_value(json!({
            "serviceId": "0190a0b0-0000-7000-8000-000000000001",
            "instanceId": "0190a0b0-0000-7000-8000-000000000002",
            "version": "0.37.0",
            "uptimeMs": 12,
            "phase": "commissioning",
            "listen": [],
        }))
        .unwrap();
        assert_eq!(status.writer, WriterStatus::Unknown);
        let later: WriterStatus = serde_json::from_value(json!("later_reason")).unwrap();
        assert_eq!(later, WriterStatus::Unknown);
        assert_eq!(status.hub, HubLink::default());
        assert_eq!(status.hub.state, HubLinkState::Unknown);
        let later: HubLinkState = serde_json::from_value(json!("later_reason")).unwrap();
        assert_eq!(later, HubLinkState::Unknown);
    }

    #[test]
    fn a_state_without_the_hub_reads_as_unknown() {
        let mut state: ServerState = serde_json::from_value(json!({ "notice": null })).unwrap();
        assert_eq!(state.hub.state, HubLinkState::Unknown);
        let change: StateChange = serde_json::from_value(json!({
            "kind": "hub",
            "hub": { "state": "unreachable", "hubId": null, "generation": 3 },
        }))
        .unwrap();
        assert!(!change.is_tagout());
        state.apply(&change);
        assert_eq!(state.hub.state, HubLinkState::Unreachable);
        assert_eq!(state.hub.generation, 3);
    }

    #[test]
    fn events_are_tagged_by_type() {
        let id: InstanceId = "0190a0b0-0000-7000-8000-000000000002".parse().unwrap();
        let event = ServerEvent::Change {
            instance_id: id,
            seq: 3,
            change: StateChange::Notice {
                text: Some("x".into()),
            },
        };
        assert_eq!(
            serde_json::to_value(&event).unwrap(),
            json!({
                "type": "change",
                "instanceId": "0190a0b0-0000-7000-8000-000000000002",
                "seq": 3,
                "change": { "kind": "notice", "text": "x" },
            })
        );
    }

    #[test]
    fn errors_map_to_the_error_envelope() {
        let body = crate::ServerError::new(crate::ErrorCode::AlreadyRunning, "busy").into_body();
        assert_eq!(
            serde_json::to_value(&body).unwrap(),
            json!({ "error": { "code": "already_running", "message": "busy" } })
        );
    }

    #[test]
    fn error_code_names_match_their_wire_form() {
        use crate::ErrorCode::*;
        for code in [
            AlreadyRunning,
            ProfileCorrupt,
            StorageFailed,
            ServerStopped,
            SettingCorrupt,
            SettingMissing,
            InvalidSetting,
            UnknownTerminal,
            WrongService,
            InvalidRequest,
            Unreachable,
            ListenFailed,
            NotRegistered,
            NotEmbedded,
            AlreadyRegistered,
            TaggedOut,
            TagUnknown,
            AlreadyTagged,
            TagChanged,
            RecordFailed,
            AuthUnavailable,
            UnknownEquipment,
            ProjectChanged,
            HubUnavailable,
            WriteUncertain,
            AlreadyRelayed,
            SectionTimeout,
            HubMismatch,
            HubUnreachable,
            HubKeyInvalid,
            HubUnsupported,
            HubUnidentified,
            HubChanged,
            HubNoReader,
            AlarmLabelsUnsupported,
            AlarmLabelsUnconfirmed,
            Internal,
        ] {
            assert_eq!(serde_json::to_value(code).unwrap(), json!(code.as_str()));
        }
    }
}
