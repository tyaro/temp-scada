//! The client of this terminal's server, whichever way it is reached
//! (#315 T1b2): the embedded core in process, or a shared server over HTTP
//! with this terminal's key. The host takes one from
//! [`crate::EmbeddedHost::server_client`] and asks it outside the host's
//! lock.

use crate::client::{InProcessClient, ServerClient};
use crate::error::ServerError;
use crate::http_client::HttpClient;
use crate::hub_read::{HubCatalog, HubRead, HubReadRequest};
use crate::relay::{WriteRequest, WriteResult};
use crate::tagout::{CheckWrite, EquipmentTag, PlaceTag, RemoveTag, TagEvent, TagList, WriteCheck};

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

    pub async fn place_tag(&self, request: &PlaceTag) -> Result<EquipmentTag, ServerError> {
        match self {
            Self::Embedded(client) => client.place_tag(request).await,
            Self::Shared(client) => client.place_tag(request).await,
        }
    }

    pub async fn remove_tag(&self, request: &RemoveTag) -> Result<EquipmentTag, ServerError> {
        match self {
            Self::Embedded(client) => client.remove_tag(request).await,
            Self::Shared(client) => client.remove_tag(request).await,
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

    pub async fn tag_history(&self, limit: u32) -> Result<Vec<TagEvent>, ServerError> {
        match self {
            Self::Embedded(client) => client.tag_history(limit).await,
            Self::Shared(client) => client.tag_history(limit).await,
        }
    }
}
