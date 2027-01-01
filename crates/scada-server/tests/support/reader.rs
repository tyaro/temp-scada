//! The Hub reader of the tests (PR-R1): a scripted mock, and a loopback
//! Hub answering the REST reads for [`scada_server::RestHubReader`].

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};

use axum::extract::{RawQuery, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use banto_tagclient::{
    BindingResolution, CatalogSnapshot, GenerationSnapshot, HubStatus, ReadValue,
    TagClientConnectionState, ValuesSnapshot,
};
use scada_server::{
    HubFeed, HubFeedState, HubReadError, HubReadFuture, HubReader, ReadTogetherError,
    ReadTogetherFuture,
};
use serde_json::{json, Value};
use tokio::sync::watch;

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

/// Answers the read of several tags together, by how many came before it.
pub type Together =
    Arc<dyn Fn(usize, &[String]) -> Result<Vec<ReadValue>, ReadTogetherError> + Send + Sync>;

/// What [`MockReader`] answers.
pub struct ReaderScript {
    pub status: Result<HubStatus, HubReadError>,
    /// Replaces `status` once the catalog has been read: another Hub
    /// answers at the same place between the reads.
    pub status_after_catalog: Option<HubStatus>,
    pub catalog: CatalogSnapshot,
    pub read_values: std::collections::HashMap<String, f64>,
    pub value_reads: Vec<Vec<String>>,
    /// Called without the script locked: it may change what comes next.
    pub together: Option<Together>,
    pub together_reads: Vec<Vec<String>>,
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
    /// The subscriptions (PR-R2).
    pub feeds: Arc<Mutex<FeedScript>>,
}

/// The subscriptions of [`MockReader`]: each one is live at once with the
/// values of its tags (`1.5` unless set).
#[derive(Default)]
pub struct FeedScript {
    /// The tags of every subscription started, in order.
    pub subscribes: Vec<Vec<String>>,
    /// The subscriptions not stopped yet: number, tags, state.
    pub live: Vec<(usize, Vec<String>, watch::Sender<HubFeedState>)>,
    pub values: std::collections::HashMap<String, f64>,
    /// The tags whose quality is bad.
    pub bad: std::collections::HashSet<String>,
    /// The SDK generation of the next subscription.
    pub next_generation: u64,
    /// Every start fails with this while set (still counted in
    /// `subscribes`).
    pub refuse: Option<HubReadError>,
    /// New subscriptions start connecting, without a snapshot, until
    /// released.
    pub hold: bool,
}

impl FeedScript {
    fn state(&self, tags: &[String], generation: u64, catalog: &CatalogSnapshot) -> HubFeedState {
        let values: Vec<Value> = tags
            .iter()
            .map(|name| {
                let v = self.values.get(name).copied().unwrap_or(1.5);
                let q = if self.bad.contains(name) {
                    "bad"
                } else {
                    "good"
                };
                json!({ "tag": name, "v": v, "q": q, "t": 1000, "value_source": "real" })
            })
            .collect();
        let values: ValuesSnapshot = serde_json::from_value(json!({
            "revision": 3, "t": 1000, "run_id": 1, "collection_mode": "configured", "values": values
        }))
        .expect("values");
        HubFeedState {
            connection: TagClientConnectionState::Live,
            snapshot: Some(Arc::new(GenerationSnapshot {
                generation,
                catalog: Arc::new(catalog.clone()),
                resolution: Arc::new(BindingResolution {
                    resolved: Vec::new(),
                    unresolved: Vec::new(),
                }),
                values: Some(Arc::new(values)),
            })),
            last_error: None,
        }
    }
}

/// One subscription of [`MockReader`].
struct MockFeed {
    number: usize,
    feeds: Arc<Mutex<FeedScript>>,
    state: watch::Receiver<HubFeedState>,
}

impl HubFeed for MockFeed {
    fn state(&self) -> watch::Receiver<HubFeedState> {
        self.state.clone()
    }

    fn stop(self: Box<Self>) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
        self.feeds
            .lock()
            .unwrap()
            .live
            .retain(|(number, _, _)| *number != self.number);
        Box::pin(async {})
    }
}

impl Drop for MockFeed {
    fn drop(&mut self) {
        if let Ok(mut feeds) = self.feeds.lock() {
            feeds.live.retain(|(number, _, _)| *number != self.number);
        }
    }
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
            read_values: Default::default(),
            value_reads: Vec::new(),
            together: None,
            together_reads: Vec::new(),
            held: None,
            held_catalog: None,
            held_answered: Arc::default(),
            feeds: Arc::default(),
        })))
    }

    /// How many subscriptions were started, and how many live now.
    pub fn subscriptions(&self) -> (usize, usize) {
        let feeds = self.script().feeds.clone();
        let feeds = feeds.lock().unwrap();
        (feeds.subscribes.len(), feeds.live.len())
    }

    /// The tags of every subscription started.
    pub fn subscribed(&self) -> Vec<Vec<String>> {
        let feeds = self.script().feeds.clone();
        let subscribed = feeds.lock().unwrap().subscribes.clone();
        subscribed
    }

    /// The Hub's value of `tag` changes: every live subscription with it
    /// says so, in the same SDK generation.
    pub fn set_value(&self, tag: &str, v: f64) {
        let catalog = self.script().catalog.clone();
        let feeds = self.script().feeds.clone();
        let mut feeds = feeds.lock().unwrap();
        feeds.values.insert(tag.to_owned(), v);
        for (_, tags, sender) in &feeds.live {
            if tags.iter().any(|t| t == tag) {
                let generation = sender
                    .borrow()
                    .snapshot
                    .as_ref()
                    .map_or(0, |s| s.generation);
                sender.send_replace(feeds.state(tags, generation, &catalog));
            }
        }
    }

    /// The quality of `tag` is bad from its next change on, or good again.
    pub fn set_bad(&self, tag: &str, bad: bool) {
        let feeds = self.script().feeds.clone();
        let mut feeds = feeds.lock().unwrap();
        if bad {
            feeds.bad.insert(tag.to_owned());
        } else {
            feeds.bad.remove(tag);
        }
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

    /// Another Hub's value of `tag`: only subscriptions started from now
    /// on have it; the live ones keep theirs.
    pub fn set_value_for_new_subscriptions(&self, tag: &str, v: f64) {
        let feeds = self.script().feeds.clone();
        feeds.lock().unwrap().values.insert(tag.to_owned(), v);
    }

    /// Every live subscription goes to `connection` with `last_error` and
    /// no snapshot, as the SDK's worker says when it reconnects or ends.
    pub fn set_connection(
        &self,
        connection: TagClientConnectionState,
        last_error: Option<banto_tagclient::ErrorKind>,
    ) {
        let feeds = self.script().feeds.clone();
        let feeds = feeds.lock().unwrap();
        for (_, _, sender) in &feeds.live {
            sender.send_replace(HubFeedState {
                connection,
                snapshot: None,
                last_error,
            });
        }
    }

    /// Every subscription start fails with `error` while it is set.
    pub fn refuse_subscriptions(&self, error: Option<HubReadError>) {
        let feeds = self.script().feeds.clone();
        feeds.lock().unwrap().refuse = error;
    }

    /// New subscriptions start connecting and stay so while `hold` is
    /// set; released, the held ones go live in a new SDK generation.
    pub fn hold_subscriptions(&self, hold: bool) {
        let catalog = self.script().catalog.clone();
        let feeds = self.script().feeds.clone();
        let mut feeds = feeds.lock().unwrap();
        feeds.hold = hold;
        if hold {
            return;
        }
        let held: Vec<usize> = feeds
            .live
            .iter()
            .filter(|(_, _, sender)| sender.borrow().snapshot.is_none())
            .map(|(number, _, _)| *number)
            .collect();
        for number in held {
            feeds.next_generation += 1;
            let generation = 100 + feeds.next_generation;
            let (_, tags, sender) = feeds
                .live
                .iter()
                .find(|(n, _, _)| *n == number)
                .expect("held");
            sender.send_replace(feeds.state(tags, generation, &catalog));
        }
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
        let bad = script.feeds.lock().unwrap().bad.clone();
        script.value_reads.push(tags.clone());
        let answer = match &script.status {
            Ok(_) => {
                let mut data = values_json(&tags);
                for row in data["values"].as_array_mut().unwrap() {
                    if let Some(value) = script.read_values.get(row["tag"].as_str().unwrap()) {
                        row["v"] = json!(value);
                    }
                    if bad.contains(row["tag"].as_str().unwrap()) {
                        row["q"] = json!("bad");
                    }
                }
                Ok(serde_json::from_value(data).unwrap())
            }
            Err(error) => Err(error.clone()),
        };
        Box::pin(async move { answer })
    }

    fn read_together(&self, tags: Vec<String>) -> ReadTogetherFuture {
        let (together, before) = {
            let mut script = self.script();
            script.together_reads.push(tags.clone());
            (script.together.clone(), script.together_reads.len() - 1)
        };
        let answer = together.expect("a script")(before, &tags);
        Box::pin(async move {
            // The PLC takes a while: what the script changed is published.
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            answer
        })
    }

    /// Live at once while the status answers; reconnecting otherwise.
    fn subscribe(&self, tags: Vec<String>) -> Result<Box<dyn HubFeed>, HubReadError> {
        let (reachable, catalog, feeds) = {
            let script = self.script();
            (
                script.status.is_ok(),
                script.catalog.clone(),
                Arc::clone(&script.feeds),
            )
        };
        let mut script = feeds.lock().unwrap();
        script.subscribes.push(tags.clone());
        if let Some(error) = &script.refuse {
            return Err(error.clone());
        }
        let number = script.subscribes.len();
        script.next_generation += 1;
        let generation = 100 + script.next_generation;
        let state = if script.hold {
            HubFeedState {
                connection: TagClientConnectionState::Connecting,
                snapshot: None,
                last_error: None,
            }
        } else if reachable {
            script.state(&tags, generation, &catalog)
        } else {
            HubFeedState {
                connection: TagClientConnectionState::Reconnecting,
                snapshot: None,
                last_error: Some(banto_tagclient::ErrorKind::Transport),
            }
        };
        let (sender, receiver) = watch::channel(state);
        script.live.push((number, tags, sender));
        Ok(Box::new(MockFeed {
            number,
            feeds: Arc::clone(&feeds),
            state: receiver,
        }))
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
    // Every tag `1.5`, except one named `far`: not read with one request.
    async fn read_now(
        State(hub): State<Hub>,
        headers: axum::http::HeaderMap,
        Json(request): Json<Value>,
    ) -> Response {
        if !authorized(&hub, &headers) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        let tags = request["tags"].as_array().unwrap();
        if tags.contains(&json!("far")) {
            let refused = Json(json!({ "error": "not_one_request" }));
            return (StatusCode::UNPROCESSABLE_ENTITY, refused).into_response();
        }
        let values: Vec<Value> = tags.iter().map(|t| json!({ "tag": t, "v": 1.5 })).collect();
        Json(json!({ "t": 1000, "values": values })).into_response()
    }
    // The subscription (PR-R2): one data frame of the tags subscribed,
    // then pongs.
    async fn stream(ws: axum::extract::ws::WebSocketUpgrade) -> Response {
        use axum::extract::ws::Message;
        ws.on_upgrade(|mut socket| async move {
            while let Some(Ok(message)) = socket.recv().await {
                let Message::Text(text) = message else {
                    continue;
                };
                let request: Value = serde_json::from_str(text.as_str()).unwrap_or_default();
                let answer = match request["op"].as_str() {
                    Some("subscribe") => {
                        let values: Vec<Value> = request["tags"]
                            .as_array()
                            .cloned()
                            .unwrap_or_default()
                            .iter()
                            .map(|tag| json!({ "tag": tag, "v": 1.5, "q": "good", "t": 1000 }))
                            .collect();
                        json!({ "op": "data", "id": request["id"], "t": 1000, "values": values })
                    }
                    Some("ping") => json!({ "op": "pong" }),
                    _ => continue,
                };
                if socket
                    .send(Message::Text(answer.to_string().into()))
                    .await
                    .is_err()
                {
                    return;
                }
            }
        })
    }
    let app = Router::new()
        .route("/api/v1/stream", get(stream))
        .route("/api/v1/status", get(status))
        .route("/api/v1/tags", get(tags))
        .route("/api/v1/values", get(values))
        .route("/api/v1/values/read-now", axum::routing::post(read_now))
        .with_state(Hub { key, hub_id, names });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    addr
}
