//! The Hub as the write's checks read it (PR-R4, scada-server-terminal
//! connection §3.3, §7.1 9): the terminal asks its server
//! (`GET /api/v1/hub/catalog`, `POST /api/v1/hub/read`), never the Hub
//! itself. Every answer names the Hub it was read from (`hubId`) and the
//! server's Hub generation, so step 4 and step 8 of a write can be bound to
//! one Hub (#503 P2).
//!
//! The product's implementations are the terminal's server clients (the
//! embedded core in process, or the shared server with the terminal key)
//! and [`NoServer`] for a terminal whose server cannot be asked. A direct
//! read of the Hub with a read key is test support only.
use std::future::Future;
use std::pin::Pin;

use scada_server::{
    ErrorCode, HubCatalog, HubRead, HubReadRequest, InProcessClient, ServerClient, ServerError,
    TerminalClient,
};

use super::reason;
use super::relay::NoServer;

/// The server's answer to `GET /api/v1/hub/catalog`.
pub type HubCatalogFuture = Pin<Box<dyn Future<Output = Result<HubCatalog, ServerError>> + Send>>;

/// The server's answer to `POST /api/v1/hub/read`.
pub type HubReadFuture = Pin<Box<dyn Future<Output = Result<HubRead, ServerError>> + Send>>;

/// The terminal's way to ask its server about the Hub.
pub trait HubQuery: Send + Sync + 'static {
    /// The whole catalog, with the `hubId` and generation it was read at.
    fn catalog(&self) -> HubCatalogFuture;
    /// The catalog rows and values of `tags` (at least one), with the
    /// `hubId` and generation they were read at.
    fn read(&self, tags: Vec<String>) -> HubReadFuture;
}

impl HubQuery for TerminalClient {
    fn catalog(&self) -> HubCatalogFuture {
        let client = self.clone();
        Box::pin(async move { client.hub_catalog().await })
    }

    fn read(&self, tags: Vec<String>) -> HubReadFuture {
        let client = self.clone();
        Box::pin(async move { client.hub_read(&HubReadRequest { tags }).await })
    }
}

impl HubQuery for InProcessClient {
    fn catalog(&self) -> HubCatalogFuture {
        let client = self.clone();
        Box::pin(async move { ServerClient::hub_catalog(&client).await })
    }

    fn read(&self, tags: Vec<String>) -> HubReadFuture {
        let client = self.clone();
        Box::pin(async move { ServerClient::hub_read(&client, &HubReadRequest { tags }).await })
    }
}

impl HubQuery for NoServer {
    fn catalog(&self) -> HubCatalogFuture {
        let error = self.0.clone();
        Box::pin(async move { Err(error) })
    }

    fn read(&self, _tags: Vec<String>) -> HubReadFuture {
        let error = self.0.clone();
        Box::pin(async move { Err(error) })
    }
}

/// The refusal code of a query the server did not answer with the Hub:
/// the server's Hub codes as the host's reasons (§7.1 9), `hub_changed`
/// (the Hub changed while the server read it) as `hub_mismatch`, and any
/// other error (the server not reachable, not registered, ...) as
/// `server_unavailable`. `hub_unsupported` is only the server's own
/// `hub_unsupported`: the Hub answered without the write contract.
pub fn query_reason(error: &ServerError) -> &'static str {
    match error.code {
        ErrorCode::HubUnreachable => reason::HUB_UNREACHABLE,
        ErrorCode::HubKeyInvalid => reason::HUB_KEY_INVALID,
        ErrorCode::HubNoReader => reason::HUB_NO_READER,
        ErrorCode::HubUnsupported => reason::HUB_UNSUPPORTED,
        ErrorCode::HubUnidentified => reason::HUB_UNIDENTIFIED,
        ErrorCode::HubChanged => reason::HUB_MISMATCH,
        _ => reason::SERVER_UNAVAILABLE,
    }
}

/// Test support: the Hub read directly with a read key, answering like the
/// server's query (`hub_read.rs`): the status before and after the reads,
/// the contract and the `hubId` checked, a Hub changed in between is
/// `hub_changed`. The generation is fixed at 1, the test server's first
/// one ([`Fixture`](super::flow_tests) gives it a reader of the same Hub).
/// Never used by the product.
#[cfg(test)]
pub(crate) struct DirectHubQuery(
    pub std::sync::Arc<banto_tagclient::RestClient>,
    /// The server start it answers with (the test's server core).
    pub scada_server::InstanceId,
);

#[cfg(test)]
impl DirectHubQuery {
    /// As the server's `classify`: a refused key is the key's, anything
    /// else is no answer.
    fn failed(error: banto_tagclient::Error) -> ServerError {
        use banto_tagclient::ErrorKind;
        let code = match error.kind() {
            ErrorKind::Unauthorized
            | ErrorKind::InvalidSecret
            | ErrorKind::KeyRevoked
            | ErrorKind::KeyExpired
            | ErrorKind::KeyTripped
            | ErrorKind::KeyNotFound
            | ErrorKind::CredentialRejected => ErrorCode::HubKeyInvalid,
            _ => ErrorCode::HubUnreachable,
        };
        ServerError::new(code, error.kind().as_str())
    }

    async fn checked_id(client: &banto_tagclient::RestClient) -> Result<String, ServerError> {
        let status = client.fetch_status().await.map_err(Self::failed)?;
        if !status.supports_write_contract() {
            return Err(ServerError::new(ErrorCode::HubUnsupported, "no contract"));
        }
        status
            .hub_id
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| ServerError::new(ErrorCode::HubUnidentified, "no hub_id"))
    }

    async fn query(
        client: std::sync::Arc<banto_tagclient::RestClient>,
        tags: Option<Vec<String>>,
    ) -> Result<
        (
            String,
            banto_tagclient::CatalogSnapshot,
            Option<banto_tagclient::ValuesSnapshot>,
        ),
        ServerError,
    > {
        let before = Self::checked_id(&client).await?;
        let catalog = client.fetch_catalog().await.map_err(Self::failed)?;
        let values = match &tags {
            Some(tags) => {
                let tags: Vec<&str> = tags.iter().map(String::as_str).collect();
                Some(client.fetch_values(&tags).await.map_err(Self::failed)?)
            }
            None => None,
        };
        let after = Self::checked_id(&client).await?;
        if !scada_server::same_hub_id(&before, &after) {
            return Err(ServerError::new(ErrorCode::HubChanged, "changed"));
        }
        Ok((after, catalog, values))
    }
}

#[cfg(test)]
impl HubQuery for DirectHubQuery {
    fn catalog(&self) -> HubCatalogFuture {
        let (client, instance_id) = (self.0.clone(), self.1);
        Box::pin(async move {
            let (hub_id, catalog, _) = Self::query(client, None).await?;
            Ok(HubCatalog {
                instance_id,
                hub_id,
                hub_generation: 1,
                catalog,
            })
        })
    }

    fn read(&self, tags: Vec<String>) -> HubReadFuture {
        let (client, instance_id) = (self.0.clone(), self.1);
        Box::pin(async move {
            let (hub_id, mut catalog, values) = Self::query(client, Some(tags.clone())).await?;
            catalog.tags.retain(|row| tags.contains(&row.external_name));
            Ok(HubRead {
                instance_id,
                hub_id,
                hub_generation: 1,
                catalog,
                values: values.expect("values were read"),
            })
        })
    }
}
