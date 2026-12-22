//! The client of this terminal's server, whichever way it is reached
//! (#315 T1b2): the embedded core in process, or a shared server over HTTP
//! with this terminal's key. The host takes one from
//! [`crate::EmbeddedHost::server_client`] and asks it outside the host's
//! lock.

use crate::alarm_server::apply::{
    AlarmDefinitionsApplied, AlarmDefinitionsPut, AlarmDefinitionsTakeover,
};
use crate::alarm_server::client::{AlarmSessionToken, HistoryQuery as AlarmHistoryQuery};
use crate::alarm_server::mirror::MirrorEvent;
use crate::alarm_server::relay::{AlarmDefinitions, AlarmHistory, AlarmServerStatus};
use crate::alarm_server::session::{
    AlarmAckAnswer, AlarmAckRequest, AlarmLoggedOut, AlarmLogin, AlarmLoginRequest,
    AlarmLogoutRequest,
};
use crate::alarm_server::texts::AlarmTextsSet;
use crate::client::{
    AlarmEvents, InProcessAlarms, InProcessClient, InProcessValues, ServerClient, ValueStream,
};
use crate::error::{ErrorCode, ServerError};
use crate::http_client::{HttpAlarms, HttpClient, HttpValues};
use crate::hub_read::{HubCatalog, HubRead, HubReadRequest};
use crate::relay::{WriteRequest, WriteResult};
use crate::tagout::{CheckWrite, EquipmentTag, PlaceTag, RemoveTag, TagEvent, TagList, WriteCheck};
use crate::tagout_access::TagOperator;
use crate::values::ValuesMessage;

/// The embedded or the shared client, with the same tag-out calls.
#[derive(Debug, Clone)]
pub enum TerminalClient {
    /// This terminal runs the server: it asks as the server's terminal.
    Embedded(InProcessClient),
    /// A registered shared terminal, holding its key.
    Shared(HttpClient),
}

impl TerminalClient {
    pub async fn tags(&self) -> Result<TagList, ServerError> {
        match self {
            Self::Embedded(client) => client.tags().await,
            Self::Shared(client) => client.tags().await,
        }
    }

    /// Places a tag as `operator` (design `tagout-operator-identity.md` §4).
    pub async fn place_tag(
        &self,
        request: &PlaceTag,
        operator: &TagOperator,
    ) -> Result<EquipmentTag, ServerError> {
        match self {
            Self::Embedded(client) => client.place_tag(request, operator).await,
            Self::Shared(client) => client.place_tag(request, operator).await,
        }
    }

    /// Removes a tag as `operator`.
    pub async fn remove_tag(
        &self,
        request: &RemoveTag,
        operator: &TagOperator,
    ) -> Result<EquipmentTag, ServerError> {
        match self {
            Self::Embedded(client) => client.remove_tag(request, operator).await,
            Self::Shared(client) => client.remove_tag(request, operator).await,
        }
    }

    pub async fn check_write(&self, request: &CheckWrite) -> Result<WriteCheck, ServerError> {
        match self {
            Self::Embedded(client) => client.check_write(request).await,
            Self::Shared(client) => client.check_write(request).await,
        }
    }

    pub async fn write(&self, request: &WriteRequest) -> Result<WriteResult, ServerError> {
        match self {
            Self::Embedded(client) => client.write(request).await,
            Self::Shared(client) => client.write(request).await,
        }
    }

    pub async fn hub_catalog(&self) -> Result<HubCatalog, ServerError> {
        match self {
            Self::Embedded(client) => client.hub_catalog().await,
            Self::Shared(client) => client.hub_catalog().await,
        }
    }

    pub async fn hub_read(&self, request: &HubReadRequest) -> Result<HubRead, ServerError> {
        match self {
            Self::Embedded(client) => client.hub_read(request).await,
            Self::Shared(client) => client.hub_read(request).await,
        }
    }

    /// The values subscription (PR-R2), in process or over WebSocket.
    pub async fn values(&self) -> Result<TerminalValues, ServerError> {
        match self {
            Self::Embedded(client) => client.values().await.map(TerminalValues::Embedded),
            Self::Shared(client) => client.values().await.map(TerminalValues::Shared),
        }
    }

    /// One page of the alarm server's history (#480 P6b-1b-2b).
    pub async fn alarm_history(
        &self,
        query: &AlarmHistoryQuery,
    ) -> Result<AlarmHistory, ServerError> {
        match self {
            Self::Embedded(client) => client.alarm_history(query).await,
            Self::Shared(client) => client.alarm_history(query).await,
        }
    }

    /// The mirror's state and the alarm server's detail (#480 P6b-1b-2b).
    pub async fn alarm_status(&self) -> Result<AlarmServerStatus, ServerError> {
        match self {
            Self::Embedded(client) => client.alarm_status().await,
            Self::Shared(client) => client.alarm_status().await,
        }
    }

    /// The applied translations of the alarm texts, or none (#607 L5b-2).
    pub async fn alarm_texts(&self) -> Result<Option<AlarmTextsSet>, ServerError> {
        match self {
            Self::Embedded(client) => client.alarm_texts().await,
            Self::Shared(client) => client.alarm_texts().await,
        }
    }

    /// A person's login to the alarm server (#480 P6b-3).
    pub async fn alarm_login(
        &self,
        request: &AlarmLoginRequest,
    ) -> Result<AlarmLogin, ServerError> {
        match self {
            Self::Embedded(client) => client.alarm_login(request).await,
            Self::Shared(client) => client.alarm_login(request).await,
        }
    }

    /// The logout of that login, once.
    pub async fn alarm_logout(
        &self,
        request: &AlarmLogoutRequest,
        token: &AlarmSessionToken,
    ) -> Result<AlarmLoggedOut, ServerError> {
        match self {
            Self::Embedded(client) => client.alarm_logout(request, token).await,
            Self::Shared(client) => client.alarm_logout(request, token).await,
        }
    }

    /// An ACK with the person's login, once.
    pub async fn alarm_ack(
        &self,
        request: &AlarmAckRequest,
        token: &AlarmSessionToken,
    ) -> Result<AlarmAckAnswer, ServerError> {
        match self {
            Self::Embedded(client) => client.alarm_ack(request, token).await,
            Self::Shared(client) => client.alarm_ack(request, token).await,
        }
    }

    /// The alarm definitions applied for the server's Hub (the Editor's,
    /// alarm design §3.1): embedded only; a shared terminal gets
    /// `not_embedded` without asking anything.
    pub async fn alarm_definitions(&self) -> Result<AlarmDefinitions, ServerError> {
        match self {
            Self::Embedded(client) => client.alarm_definitions().await,
            Self::Shared(_) => Err(ServerError::new(
                ErrorCode::NotEmbedded,
                "the alarm definitions are read by the Editor of the server's computer only",
            )),
        }
    }

    /// Applies the alarm definitions with a person's session (#480
    /// P6b-4a, alarm design §3.1, §4): embedded only, like the `GET`; a
    /// shared terminal gets `not_embedded` without sending anything.
    pub async fn alarm_definitions_put(
        &self,
        request: &AlarmDefinitionsPut,
        token: &AlarmSessionToken,
    ) -> Result<AlarmDefinitionsApplied, ServerError> {
        match self {
            Self::Embedded(client) => client.alarm_definitions_put(request, token).await,
            Self::Shared(_) => Err(not_embedded_apply()),
        }
    }

    /// The takeover to another Project, embedded only.
    pub async fn alarm_definitions_takeover(
        &self,
        request: &AlarmDefinitionsTakeover,
        token: &AlarmSessionToken,
    ) -> Result<AlarmDefinitionsApplied, ServerError> {
        match self {
            Self::Embedded(client) => client.alarm_definitions_takeover(request, token).await,
            Self::Shared(_) => Err(not_embedded_apply()),
        }
    }

    /// The server's own client: what only the server's computer may do
    /// (the alarm translations, #607 L5b). `not_embedded` elsewhere.
    pub fn embedded(&self) -> Result<&InProcessClient, ServerError> {
        match self {
            Self::Embedded(client) => Ok(client),
            Self::Shared(_) => Err(not_embedded_apply()),
        }
    }

    /// The alarm mirror (#480 P6b-1b), in process or over WebSocket.
    pub async fn alarms(&self) -> Result<TerminalAlarms, ServerError> {
        match self {
            Self::Embedded(client) => client.alarms().await.map(TerminalAlarms::Embedded),
            Self::Shared(client) => client
                .alarms()
                .await
                .map(|alarms| TerminalAlarms::Shared(Box::new(alarms))),
        }
    }

    pub async fn tag_history(&self, limit: u32) -> Result<Vec<TagEvent>, ServerError> {
        match self {
            Self::Embedded(client) => client.tag_history(limit).await,
            Self::Shared(client) => client.tag_history(limit).await,
        }
    }
}

/// The alarm subscription of [`TerminalClient`].
#[derive(Debug)]
pub enum TerminalAlarms {
    Embedded(InProcessAlarms),
    Shared(Box<HttpAlarms>),
}

impl AlarmEvents for TerminalAlarms {
    async fn next_event(&mut self) -> Result<Option<MirrorEvent>, ServerError> {
        match self {
            Self::Embedded(alarms) => alarms.next_event().await,
            Self::Shared(alarms) => alarms.next_event().await,
        }
    }
}

/// The values subscription of [`TerminalClient`].
#[derive(Debug)]
pub enum TerminalValues {
    Embedded(InProcessValues),
    Shared(HttpValues),
}

impl ValueStream for TerminalValues {
    async fn want(&mut self, tags: Vec<String>) -> Result<(), ServerError> {
        match self {
            Self::Embedded(values) => values.want(tags).await,
            Self::Shared(values) => values.want(tags).await,
        }
    }

    async fn next_message(&mut self) -> Result<Option<ValuesMessage>, ServerError> {
        match self {
            Self::Embedded(values) => values.next_message().await,
            Self::Shared(values) => values.next_message().await,
        }
    }
}

fn not_embedded_apply() -> ServerError {
    ServerError::new(
        ErrorCode::NotEmbedded,
        "the alarm definitions are applied by the Editor of the server's computer only",
    )
}
