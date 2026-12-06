//! The terminal-side port of the server (design §3-2, §4).

use std::future::Future;
use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::api::{ServerEvent, StatusResponse};
use crate::core::{Shared, Subscription};
use crate::error::{ErrorBody, ErrorCode, ServerError};

/// What a terminal can ask of the server. Implemented in process
/// ([`InProcessClient`]) and over HTTP (S9b-3); both pass the same contract
/// tests.
pub trait ServerClient: Send + Sync {
    type Events: EventStream;

    /// `GET /api/v1/status`.
    fn status(&self) -> impl Future<Output = Result<StatusResponse, ServerError>> + Send;

    /// `GET /api/v1/events`: a snapshot, then the changes.
    fn subscribe(&self) -> impl Future<Output = Result<Self::Events, ServerError>> + Send;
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
