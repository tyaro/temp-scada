//! The terminal-side port of the server (design §3-2, §4).

use std::future::Future;
use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::api::{ServerEvent, StatusResponse};
use crate::core::{Shared, Subscription};
use crate::error::{ErrorBody, ErrorCode, ServerError};
use crate::hub_read::{HubCatalog, HubRead, HubReadRequest};
use crate::relay::{relay_write, WriteRequest, WriteResult};
use crate::tagout::{
    Caller, CheckWrite, EquipmentTag, PlaceTag, RemoveTag, TagEvent, TagList, WriteCheck,
};

/// What a terminal can ask of the server. Implemented in process
/// ([`InProcessClient`]) and over HTTP (S9b-3); both pass the same contract
/// tests.
pub trait ServerClient: Send + Sync {
    type Events: EventStream;

    /// `GET /api/v1/status`.
    fn status(&self) -> impl Future<Output = Result<StatusResponse, ServerError>> + Send;

    /// `GET /api/v1/events`: a snapshot, then the changes.
    fn subscribe(&self) -> impl Future<Output = Result<Self::Events, ServerError>> + Send;

    /// `GET /api/v1/tagout`: the tags placed now and whether they can be
    /// trusted (#315 T1b).
    fn tags(&self) -> impl Future<Output = Result<TagList, ServerError>> + Send;

    /// `POST /api/v1/tagout/place`. The server records this terminal by its
    /// own name for it (the embedded terminal, or the registered name).
    fn place_tag(
        &self,
        request: &PlaceTag,
    ) -> impl Future<Output = Result<EquipmentTag, ServerError>> + Send;

    /// `POST /api/v1/tagout/remove`.
    fn remove_tag(
        &self,
        request: &RemoveTag,
    ) -> impl Future<Output = Result<EquipmentTag, ServerError>> + Send;

    /// `POST /api/v1/tagout/check`: may this write be sent?
    fn check_write(
        &self,
        request: &CheckWrite,
    ) -> impl Future<Output = Result<WriteCheck, ServerError>> + Send;

    /// `GET /api/v1/tagout/history?limit=`: the newest rows, at most
    /// [`crate::MAX_TAG_HISTORY_ROWS`].
    fn tag_history(
        &self,
        limit: u32,
    ) -> impl Future<Output = Result<Vec<TagEvent>, ServerError>> + Send;

    /// `POST /api/v1/writes`: relays one write to the Hub (S9b-5a, design
    /// §6). A write that was sent answers `accepted`, `rejected` or
    /// `uncertain`; one refused before any send is an error. An answer lost
    /// after the request may have reached the server is `write_uncertain`:
    /// the caller records it so and never sends it again.
    fn write(
        &self,
        request: &WriteRequest,
    ) -> impl Future<Output = Result<WriteResult, ServerError>> + Send;

    /// `GET /api/v1/hub/catalog`: the Hub's catalog read by the server,
    /// with its `hubId` and the server's Hub generation (PR-R1).
    fn hub_catalog(&self) -> impl Future<Output = Result<HubCatalog, ServerError>> + Send;

    /// `POST /api/v1/hub/read`: the catalog rows and values of the named
    /// tags read by the server, with its `hubId` and generation (PR-R1).
    fn hub_read(
        &self,
        request: &HubReadRequest,
    ) -> impl Future<Output = Result<HubRead, ServerError>> + Send;
}

/// The events of one subscription.
pub trait EventStream: Send {
    /// The next event; `Ok(None)` when the subscription has ended (the
    /// server stopped or the connection closed). After a stop, events not
    /// read yet are discarded, not delivered first: every implementation
    /// ends the same way an HTTP subscription does when its connection
    /// closes.
    fn next_event(
        &mut self,
    ) -> impl Future<Output = Result<Option<ServerEvent>, ServerError>> + Send;
}

/// The client for a terminal embedded in the same process as the core.
/// It asks as the server's own terminal ([`Caller::Embedded`]).
///
/// Every response is passed through its JSON form, so the embedded terminal
/// sees exactly what an HTTP terminal would (design §4).
#[derive(Debug, Clone)]
pub struct InProcessClient {
    shared: Arc<Shared>,
}

impl InProcessClient {
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        Self { shared }
    }
}

impl ServerClient for InProcessClient {
    type Events = InProcessEvents;

    async fn status(&self) -> Result<StatusResponse, ServerError> {
        wire_result(self.shared.status())
    }

    async fn subscribe(&self) -> Result<InProcessEvents, ServerError> {
        wire_error(self.shared.subscribe()).map(|inner| InProcessEvents { inner })
    }

    async fn tags(&self) -> Result<TagList, ServerError> {
        wire_result(self.shared.tag_list())
    }

    async fn place_tag(&self, request: &PlaceTag) -> Result<EquipmentTag, ServerError> {
        let request = through_wire(request)?;
        wire_result(self.shared.place_tag(&Caller::Embedded, &request).await)
    }

    async fn remove_tag(&self, request: &RemoveTag) -> Result<EquipmentTag, ServerError> {
        let request = through_wire(request)?;
        wire_result(self.shared.remove_tag(&Caller::Embedded, &request).await)
    }

    async fn check_write(&self, request: &CheckWrite) -> Result<WriteCheck, ServerError> {
        let request = through_wire(request)?;
        wire_result(self.shared.check_write(&request))
    }

    async fn tag_history(&self, limit: u32) -> Result<Vec<TagEvent>, ServerError> {
        wire_result(self.shared.tag_history(limit))
    }

    async fn write(&self, request: &WriteRequest) -> Result<WriteResult, ServerError> {
        let request = through_wire(request)?;
        let shared = Arc::clone(&self.shared);
        wire_result(relay_write(shared, &Caller::Embedded, request).await)
    }

    async fn hub_catalog(&self) -> Result<HubCatalog, ServerError> {
        wire_result(self.shared.hub_catalog().await)
    }

    async fn hub_read(&self, request: &HubReadRequest) -> Result<HubRead, ServerError> {
        let request = through_wire(request)?;
        wire_result(self.shared.hub_read(&request).await)
    }
}

/// The in-process [`EventStream`].
#[derive(Debug)]
pub struct InProcessEvents {
    inner: Subscription,
}

impl EventStream for InProcessEvents {
    async fn next_event(&mut self) -> Result<Option<ServerEvent>, ServerError> {
        match self.inner.next().await {
            Some(event) => through_wire(&event).map(Some),
            None => Ok(None),
        }
    }
}

fn wire_result<T: Serialize + DeserializeOwned>(
    result: Result<T, ServerError>,
) -> Result<T, ServerError> {
    wire_error(result).and_then(|value| through_wire(&value))
}

fn wire_error<T>(result: Result<T, ServerError>) -> Result<T, ServerError> {
    result.map_err(|error| match through_wire(&error.into_body()) {
        Ok(ErrorBody { error }) => error,
        Err(encoding) => encoding,
    })
}

fn through_wire<T: Serialize + DeserializeOwned>(value: &T) -> Result<T, ServerError> {
    serde_json::to_vec(value)
        .and_then(|bytes| serde_json::from_slice(&bytes))
        .map_err(|e| ServerError::new(ErrorCode::Internal, format!("wire encoding failed: {e}")))
}
