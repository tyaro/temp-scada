//! The Hub reader of the tests (PR-R1): a scripted mock, and a loopback
//! Hub answering the three REST reads for [`scada_server::RestHubReader`].

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};

use axum::extract::{RawQuery, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use banto_tagclient::{CatalogSnapshot, HubStatus, ValuesSnapshot};
use scada_server::{HubReadError, HubReadFuture, HubReader};
use serde_json::{json, Value};

use super::HUB_A;

/// The Hub's status as JSON: the write contract when `contract`, and
/// `hub_id` when given.
pub fn status_json(hub_id: Option<&str>, contract: bool) -> Value {
    let capabilities: Vec<&str> = if contract {
        vec![banto_tagclient::WRITE_CONTRACT_V1]
    } else {
        vec![]
    };
    json!({ "version": "1.0.0", "capabilities": capabilities, "hub_id": hub_id })
}

pub fn hub_status(hub_id: Option<&str>, contract: bool) -> HubStatus {
    serde_json::from_value(status_json(hub_id, contract)).expect("a Hub status")
}

pub fn catalog_json(names: &[&str]) -> Value {
    let tags: Vec<Value> = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            json!({
                "external_name": name,
                "tag_key": format!("c.g.{name}"),
                "ids": [1, 1, i as i64 + 1],
                "connection": "c",
                "group": "g",
                "name": name,
                "address": "D100",
                "data_type": "f32",
                "unit": null,
                "decimals": 1,
                "period_ms": 1000,
                "enabled": true,
                "writable": true,
                "tag_kind": "device",
                "expression": null,
                "retain": false,
                "simulation": false,
                "configured_simulation": false,
                "effective_simulation": false,
                "value_source": "real",
            })
        })
        .collect();
    json!({ "revision": 3, "run_id": 1, "collection_mode": "configured", "tags": tags })
}

/// A catalog of the Hub with the tags `names` (external names).
pub fn catalog_of(names: &[&str]) -> CatalogSnapshot {
    serde_json::from_value(catalog_json(names)).expect("a catalog")
}

pub fn values_json(names: &[String]) -> Value {
    let values: Vec<Value> = names
        .iter()
        .map(
            |name| json!({ "tag": name, "v": 1.5, "q": "good", "t": 1000, "value_source": "real" }),
        )
        .collect();
    json!({ "revision": 3, "t": 1000, "run_id": 1, "collection_mode": "configured", "values": values })
}

/// The values of `names`, each `1.5` and good.
pub fn values_of(names: &[String]) -> ValuesSnapshot {
    serde_json::from_value(values_json(names)).expect("values")
}

/// What [`MockReader`] answers.
pub struct ReaderScript {
    pub status: Result<HubStatus, HubReadError>,
    /// Replaces `status` once the catalog has been read: another Hub
    /// answers at the same place between the reads.
    pub status_after_catalog: Option<HubStatus>,
    pub catalog: CatalogSnapshot,
    pub value_reads: Vec<Vec<String>>,
    /// The next status read answers this, but only once released: a read
    /// that started first and finishes last.
    pub held: Option<(
        Result<HubStatus, HubReadError>,
        tokio::sync::oneshot::Receiver<()>,
    )>,
    /// The next catalog read answers only once released.
    pub held_catalog: Option<tokio::sync::oneshot::Receiver<()>>,
    /// Set when the held read has answered.
    pub held_answered: Arc<std::sync::atomic::AtomicBool>,
}

/// A Hub reader answering as scripted.
#[derive(Clone)]
pub struct MockReader(pub Arc<Mutex<ReaderScript>>);

impl MockReader {
    /// A connected Hub [`HUB_A`] with the tags `T1`, `T2`, `T3`.
    pub fn connected() -> Self {
        Self::answering(Ok(hub_status(Some(HUB_A), true)))
    }

    pub fn answering(status: Result<HubStatus, HubReadError>) -> Self {
        Self(Arc::new(Mutex::new(ReaderScript {
            status,
            status_after_catalog: None,
            catalog: catalog_of(&["T1", "T2", "T3"]),
            value_reads: Vec::new(),
            held: None,
            held_catalog: None,
            held_answered: Arc::default(),
        })))
    }

    /// Holds the next status read with the answer `status` until the
    /// returned sender is used (or dropped).
    pub fn hold_next_status(
        &self,
        status: Result<HubStatus, HubReadError>,
    ) -> tokio::sync::oneshot::Sender<()> {
        let (release, held) = tokio::sync::oneshot::channel();
        self.script().held = Some((status, held));
        release
    }

    /// Holds the next catalog read (a query's middle step) until the
    /// returned sender is used (or dropped).
    pub fn hold_next_catalog(&self) -> tokio::sync::oneshot::Sender<()> {
        let (release, held) = tokio::sync::oneshot::channel();
        self.script().held_catalog = Some(held);
        release
    }

    pub fn script(&self) -> MutexGuard<'_, ReaderScript> {
        self.0.lock().unwrap()
    }

    pub fn set_status(&self, status: Result<HubStatus, HubReadError>) {
        self.script().status = status;
    }

    pub fn reader(&self) -> Arc<dyn HubReader> {
        Arc::new(self.clone())
    }
}

impl HubReader for MockReader {
    fn status(&self) -> HubReadFuture<HubStatus> {
        let mut script = self.script();
        if let Some((status, held)) = script.held.take() {
            let answered = Arc::clone(&script.held_answered);
            return Box::pin(async move {
                let _ = held.await;
                answered.store(true, std::sync::atomic::Ordering::SeqCst);
                status
            });
        }
        let status = script.status.clone();
        Box::pin(async move { status })
    }

    fn catalog(&self) -> HubReadFuture<CatalogSnapshot> {
        let mut script = self.script();
        let answer = match &script.status {
            Ok(_) => Ok(script.catalog.clone()),
            Err(error) => Err(error.clone()),
        };
        if let Some(next) = script.status_after_catalog.take() {
            script.status = Ok(next);
        }
        if let Some(held) = script.held_catalog.take() {
            return Box::pin(async move {
                let _ = held.await;
                answer
            });
        }
        Box::pin(async move { answer })
    }

    fn values(&self, tags: Vec<String>) -> HubReadFuture<ValuesSnapshot> {
        let mut script = self.script();
        script.value_reads.push(tags.clone());
        let answer = match &script.status {
            Ok(_) => Ok(values_of(&tags)),
            Err(error) => Err(error.clone()),
        };
        Box::pin(async move { answer })
    }
}

/// A Hub on loopback answering `GET /api/v1/status`, `/tags` and
/// `/values?tags=` for the key `key`; 401 for any other.
pub async fn serve_rest_hub(key: &'static str, hub_id: &'static str) -> SocketAddr {
    serve_rest_hub_with(key, hub_id, &["T1", "T2", "T3"]).await
}

/// [`serve_rest_hub`] with the tags `names` in its catalog.
pub async fn serve_rest_hub_with(
    key: &'static str,
    hub_id: &'static str,
    names: &'static [&'static str],
) -> SocketAddr {
    #[derive(Clone)]
    struct Hub {
        key: &'static str,
        hub_id: &'static str,
        names: &'static [&'static str],
    }
    fn authorized(hub: &Hub, headers: &axum::http::HeaderMap) -> bool {
        headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v == format!("Bearer {}", hub.key))
    }
    async fn status(State(hub): State<Hub>, headers: axum::http::HeaderMap) -> Response {
        if !authorized(&hub, &headers) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        Json(status_json(Some(hub.hub_id), true)).into_response()
    }
    async fn tags(State(hub): State<Hub>, headers: axum::http::HeaderMap) -> Response {
        if !authorized(&hub, &headers) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        Json(catalog_json(hub.names)).into_response()
    }
    async fn values(
        State(hub): State<Hub>,
        headers: axum::http::HeaderMap,
        RawQuery(query): RawQuery,
    ) -> Response {
        if !authorized(&hub, &headers) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        let query = query.unwrap_or_default();
        let joined = url::form_urlencoded::parse(query.as_bytes())
            .find(|(name, _)| name == "tags")
            .map(|(_, value)| value.into_owned())
            .unwrap_or_default();
        let names: Vec<String> = joined.split(',').map(str::to_owned).collect();
        Json(values_json(&names)).into_response()
    }
    let app = Router::new()
        .route("/api/v1/status", get(status))
        .route("/api/v1/tags", get(tags))
        .route("/api/v1/values", get(values))
        .with_state(Hub { key, hub_id, names });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    addr
}
