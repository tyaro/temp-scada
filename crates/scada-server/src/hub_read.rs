//! The server's reads of the Hub (PR-R1, terminal connection design §3,
//! §7.1).
//!
//! The server reads the Hub with one reader ([`HubReader`]): the product
//! uses [`RestHubReader`] over banto's `RestClient`, made from the stored
//! Hub record of the computer running the server (§7.1 の 1); tests use a
//! mock. A watch reads the Hub's status every [`HUB_WATCH_INTERVAL`] and
//! keeps the server's [`HubLink`] (state, `hub_id`, generation), shown in
//! the status and the subscription.
//!
//! The queries (`GET /api/v1/hub/catalog`, `POST /api/v1/hub/read`) read
//! `status → catalog (and values) → status` and answer only when both
//! statuses name the same `hub_id` within one generation; otherwise
//! `hub_changed` and nothing is returned. Every query is bounded by
//! [`HUB_QUERY_TIMEOUT`]. The core does not know whether its host runs
//! in an Editor: the reads go on alike (§7.1 の 5).
//!
//! Invariants:
//! - `hub_unsupported` only for a Hub that answered its status without the
//!   write contract; no answer (refused, out of reach, timed out) is
//!   `hub_unreachable`, a refused key (401 / 403) `hub_key_invalid`.
//! - The generation advances only when the `hub_id` changes, when the link
//!   was lost and is back, or when the reader is replaced (§7.1 の 3).
//! - An answer read with a replaced reader changes nothing, nor one that
//!   started before the answer the link was last set from.
//! - One query observes all its steps (both statuses, a failed catalog or
//!   values read, its time-out) with the one start number taken at its
//!   start: once a read started later has set the link, the rest of an
//!   older query (pinned to an older place) changes nothing.
//! - One query reads all its steps at one place ([`HubReader::pinned`]).

use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use banto_tagclient::{
    BindingRequest, CatalogSnapshot, CatalogTag, ErrorKind, GenerationSnapshot, HubStatus,
    ReadValue, RestClient, TagClientConnectionState, TagClientHandle, TagClientState,
    ValuesSnapshot,
};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::api::{HubLink, HubLinkState, StateChange};
use crate::core::Shared;
use crate::error::{ErrorCode, ServerError};
use crate::ids::InstanceId;
use crate::relay::same_hub_id;

/// The bound of one query of the server to the Hub (§7.1 の 8), and of
/// one status read of the watch.
pub const HUB_QUERY_TIMEOUT: Duration = Duration::from_secs(5);

/// How often the server's Hub watch reads the Hub's status.
pub const HUB_WATCH_INTERVAL: Duration = Duration::from_secs(5);

/// The most tags one `POST /api/v1/hub/read` may name (§7.1 の 8: one
/// terminal asks at most 4096).
pub const MAX_HUB_READ_TAGS: usize = 4096;

/// Why a read of the Hub failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubReadError {
    /// No answer: refused, out of reach, an answer that is not the Hub's,
    /// or any failure that is not the key's.
    Unreachable(String),
    /// The Hub refused the key (401 / 403, revoked, expired).
    KeyInvalid(String),
    /// There is nothing to read with now (no stored Hub record).
    NoConnection,
}

/// Why several tags were not read together ([`HubReader::read_together`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadTogetherError {
    /// There is nothing to read with now (no stored Hub record).
    NoConnection,
    /// As banto's client names it.
    Failed(ErrorKind),
}

pub type ReadTogetherFuture =
    Pin<Box<dyn Future<Output = Result<Vec<ReadValue>, ReadTogetherError>> + Send + 'static>>;

pub type HubReadFuture<T> = Pin<Box<dyn Future<Output = Result<T, HubReadError>> + Send + 'static>>;

/// The port the server reads the Hub through. The product uses
/// [`RestHubReader`]; tests use a mock.
pub trait HubReader: Send + Sync + 'static {
    /// `GET /api/v1/status` of the Hub.
    fn status(&self) -> HubReadFuture<HubStatus>;
    /// `GET /api/v1/tags` of the Hub.
    fn catalog(&self) -> HubReadFuture<CatalogSnapshot>;
    /// `GET /api/v1/values?tags=` of the Hub.
    fn values(&self, tags: Vec<String>) -> HubReadFuture<ValuesSnapshot>;
    /// `POST /api/v1/values/read-now` of the Hub: the values of `tags` now, in
    /// their order, read with one request to the PLC, or none of them. The
    /// default (a reader that cannot) answers `ReadNotSupported`.
    fn read_together(&self, tags: Vec<String>) -> ReadTogetherFuture {
        let _ = tags;
        Box::pin(async { Err(ReadTogetherError::Failed(ErrorKind::ReadNotSupported)) })
    }
    /// The reader one query reads all its steps with, fixed at the query's
    /// start: a reader whose place can change between reads (the stored
    /// Hub record) answers one that keeps the place of now. `None` (the
    /// default) reads with this reader itself.
    fn pinned(&self) -> Option<Arc<dyn HubReader>> {
        None
    }
    /// Starts one subscription of the Hub to the tags `tags` (external
    /// names, at least one), banto's `RestClient::start` in the product
    /// (PR-R2). The set of tags is fixed for the subscription's life: the
    /// server starts another one to change it. The default (a reader
    /// without subscriptions) answers [`HubReadError::NoConnection`].
    fn subscribe(&self, tags: Vec<String>) -> Result<Box<dyn HubFeed>, HubReadError> {
        let _ = tags;
        Err(HubReadError::NoConnection)
    }
}

/// One subscription of the Hub ([`HubReader::subscribe`]).
pub trait HubFeed: Send + 'static {
    /// The latest state of the subscription.
    fn state(&self) -> watch::Receiver<HubFeedState>;
    /// Stops the subscription and waits for it to end.
    fn stop(self: Box<Self>) -> Pin<Box<dyn Future<Output = ()> + Send>>;
}

/// The state of one Hub subscription, as banto's `TagClientState` says it.
#[derive(Debug, Clone, PartialEq)]
pub struct HubFeedState {
    pub connection: TagClientConnectionState,
    /// The SDK's generation: its catalog, and its values once read.
    pub snapshot: Option<Arc<GenerationSnapshot>>,
    pub last_error: Option<ErrorKind>,
}

impl HubFeedState {
    pub fn of(state: &TagClientState) -> Self {
        Self {
            connection: state.connection_state(),
            snapshot: state.snapshot().cloned(),
            last_error: state.last_error(),
        }
    }
}

/// Where [`RestHubReader`] makes the client of a new subscription: from the
/// stored Hub record of the computer running the server, like
/// [`HubReadClient`]. `RestClient::start` takes the client, so each
/// subscription needs its own.
pub type HubFeedClient = Arc<dyn Fn() -> Option<RestClient> + Send + Sync>;

/// Where [`RestHubReader`] gets its read-key client at each read: from the
/// stored Hub record of the computer running the server. `None` (no record
/// now) reads as [`HubReadError::NoConnection`].
pub type HubReadClient = Arc<dyn Fn() -> Option<Arc<RestClient>> + Send + Sync>;

/// The reader over banto's `RestClient` (a read key).
pub struct RestHubReader {
    client: HubReadClient,
    feed: Option<HubFeedClient>,
}

impl RestHubReader {
    pub fn new(client: HubReadClient) -> Self {
        Self { client, feed: None }
    }

    /// The reader with subscriptions ([`HubReader::subscribe`]) made from
    /// `feed`.
    pub fn with_feed(mut self, feed: HubFeedClient) -> Self {
        self.feed = Some(feed);
        self
    }

    fn read<T, F, Fut>(&self, read: F) -> HubReadFuture<T>
    where
        T: Send + 'static,
        F: FnOnce(Arc<RestClient>) -> Fut + Send + 'static,
        Fut: Future<Output = banto_tagclient::Result<T>> + Send + 'static,
    {
        let client = (self.client)();
        Box::pin(async move {
            let client = client.ok_or(HubReadError::NoConnection)?;
            read(client).await.map_err(|error| classify(error.kind()))
        })
    }
}

impl HubReader for RestHubReader {
    fn status(&self) -> HubReadFuture<HubStatus> {
        self.read(|client| async move { client.fetch_status().await })
    }

    fn catalog(&self) -> HubReadFuture<CatalogSnapshot> {
        self.read(|client| async move { client.fetch_catalog().await })
    }

    fn values(&self, tags: Vec<String>) -> HubReadFuture<ValuesSnapshot> {
        self.read(move |client| async move {
            let names: Vec<&str> = tags.iter().map(String::as_str).collect();
            client.fetch_values(&names).await
        })
    }

    fn read_together(&self, tags: Vec<String>) -> ReadTogetherFuture {
        let client = (self.client)();
        Box::pin(async move {
            let client = client.ok_or(ReadTogetherError::NoConnection)?;
            let names: Vec<&str> = tags.iter().map(String::as_str).collect();
            match client.read_tags_now(&names).await {
                Ok(read) => Ok(read.values().to_vec()),
                Err(error) => Err(ReadTogetherError::Failed(error.kind())),
            }
        })
    }

    /// The client of now, for every step of one query: a record changed
    /// in the middle does not mix another Hub's answer into it.
    fn pinned(&self) -> Option<Arc<dyn HubReader>> {
        let client = (self.client)();
        Some(Arc::new(RestHubReader::new(Arc::new(move || {
            client.clone()
        }))))
    }

    fn subscribe(&self, tags: Vec<String>) -> Result<Box<dyn HubFeed>, HubReadError> {
        let client = self
            .feed
            .as_ref()
            .and_then(|feed| feed())
            .ok_or(HubReadError::NoConnection)?;
        let requests = tags
            .into_iter()
            .map(|name| BindingRequest {
                binding_key: name.clone(),
                external_name: name,
            })
            .collect();
        let handle = client
            .start(requests)
            .map_err(|error| classify(error.kind()))?;
        Ok(Box::new(RestFeed::new(handle)))
    }
}

/// A subscription over banto's `TagClientHandle`: its state is copied into
/// a [`HubFeedState`] as it changes.
struct RestFeed {
    handle: TagClientHandle,
    state: watch::Receiver<HubFeedState>,
    copy: JoinHandle<()>,
}

impl RestFeed {
    fn new(handle: TagClientHandle) -> Self {
        let mut source = handle.state_watch();
        let (sender, state) = watch::channel(HubFeedState::of(&source.borrow_and_update()));
        let copy = tokio::spawn(async move {
            while source.changed().await.is_ok() {
                let next = HubFeedState::of(&source.borrow_and_update());
                if sender.send(next).is_err() {
                    return;
                }
            }
        });
        Self {
            handle,
            state,
            copy,
        }
    }
}

impl HubFeed for RestFeed {
    fn state(&self) -> watch::Receiver<HubFeedState> {
        self.state.clone()
    }

    fn stop(self: Box<Self>) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        let Self { handle, copy, .. } = *self;
        Box::pin(async move {
            let _ = handle.shutdown().await;
            copy.abort();
        })
    }
}

/// A refused key is the key's; anything else is no answer.
fn classify(kind: ErrorKind) -> HubReadError {
    let reason = kind.as_str().to_owned();
    match kind {
        ErrorKind::Unauthorized
        | ErrorKind::InvalidSecret
        | ErrorKind::KeyRevoked
        | ErrorKind::KeyExpired
        | ErrorKind::KeyTripped
        | ErrorKind::KeyNotFound
        | ErrorKind::CredentialRejected => HubReadError::KeyInvalid(reason),
        _ => HubReadError::Unreachable(reason),
    }
}

// ---- the query types ----

/// `GET /api/v1/hub/catalog`: the Hub's catalog, with the Hub it was read
/// from and the server's Hub generation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HubCatalog {
    /// The server's start (§7.1 の 7): a terminal's write names the one its
    /// confirmation saw, and its host checks it against this answer.
    pub instance_id: InstanceId,
    pub hub_id: String,
    pub hub_generation: u64,
    /// As the Hub answers it (`GET /api/v1/tags`).
    pub catalog: CatalogSnapshot,
}

/// `POST /api/v1/hub/read`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HubReadRequest {
    /// External names; 1 to [`MAX_HUB_READ_TAGS`], none with a comma.
    pub tags: Vec<String>,
}

/// The answer of `POST /api/v1/hub/read`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HubRead {
    /// The server's start, as [`HubCatalog::instance_id`].
    pub instance_id: InstanceId,
    pub hub_id: String,
    pub hub_generation: u64,
    /// The catalog with only the rows of the names asked.
    pub catalog: CatalogSnapshot,
    /// As the Hub answers it (`GET /api/v1/values`).
    pub values: ValuesSnapshot,
}

// ---- the link ----

/// What one status read says.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Observation {
    Connected(String),
    Unsupported(Option<String>),
    Unidentified,
    Unreachable,
    KeyInvalid,
    NoReader,
}

impl Observation {
    fn of_status(status: &HubStatus) -> Self {
        let hub_id = status
            .hub_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty());
        if !status.supports_write_contract() {
            Self::Unsupported(hub_id.map(str::to_owned))
        } else {
            match hub_id {
                Some(id) => Self::Connected(id.to_owned()),
                None => Self::Unidentified,
            }
        }
    }

    fn of_error(error: &HubReadError) -> Self {
        match error {
            HubReadError::Unreachable(_) => Self::Unreachable,
            HubReadError::KeyInvalid(_) => Self::KeyInvalid,
            HubReadError::NoConnection => Self::NoReader,
        }
    }
}

/// The reader, the link and the watch of the core.
pub(crate) struct HubSide {
    slot: Mutex<Slot>,
    // The link and the reader's epoch, sent under the slot's lock at every
    // change, for the values relay (PR-R2).
    link_now: watch::Sender<LinkNow>,
    // The last `hub_id` the link named, for the alarm mirror's check
    // (#480 P6b-1b): a link of the same reader that is lost keeps it, so a
    // short Hub outage does not drop the alarms; another Hub named
    // replaces it. A new reader ([`set_reader`]: the Hub removed, or its
    // connection setting changed) clears it to `None` (#543 owner): the
    // mirror then serves nothing until the new link names its `hub_id`.
    hub_id_now: watch::Sender<Option<String>>,
}

impl Default for HubSide {
    fn default() -> Self {
        Self {
            slot: Mutex::default(),
            link_now: watch::channel(LinkNow {
                link: initial_link(),
                epoch: 0,
            })
            .0,
            hub_id_now: watch::channel(None).0,
        }
    }
}

/// The server's Hub link and the epoch of its reader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinkNow {
    pub(crate) link: HubLink,
    pub(crate) epoch: u64,
}

struct Slot {
    reader: Option<Arc<dyn HubReader>>,
    // Advances with every replacement of the reader; an answer read with
    // an older one is not applied.
    epoch: u64,
    // The start order of the watch's reads and of the queries (one number
    // per query, for all its observations): `started` is the last number
    // handed out, `applied` the number of the observation the link was
    // last set from. An observation started before `applied` is older than
    // the link and is not applied; one of the same number (a later step of
    // the same query) is.
    started: u64,
    applied: u64,
    link: HubLink,
    // Whether this reader has been connected; a connection after a loss
    // advances the generation.
    connected_once: bool,
    watch: Option<JoinHandle<()>>,
}

impl Default for Slot {
    fn default() -> Self {
        Self {
            reader: None,
            epoch: 0,
            started: 0,
            applied: 0,
            link: initial_link(),
            connected_once: false,
            watch: None,
        }
    }
}

/// The link of a core without a reader.
pub(crate) fn initial_link() -> HubLink {
    HubLink {
        state: HubLinkState::NoReader,
        hub_id: None,
        generation: 0,
    }
}

impl fmt::Debug for HubSide {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let slot = self.lock();
        f.debug_struct("HubSide")
            .field("reader", &slot.reader.is_some())
            .field("link", &slot.link)
            .finish()
    }
}

impl HubSide {
    fn lock(&self) -> MutexGuard<'_, Slot> {
        // Every update is a set of assignments after the fallible work.
        self.slot.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn link(&self) -> HubLink {
        self.lock().link.clone()
    }

    /// Follows the link and the reader's epoch.
    pub(crate) fn link_watch(&self) -> watch::Receiver<LinkNow> {
        self.link_now.subscribe()
    }

    /// Follows the last `hub_id` the link named (the alarm mirror's check).
    pub(crate) fn hub_id_watch(&self) -> watch::Receiver<Option<String>> {
        self.hub_id_now.subscribe()
    }

    /// The reader of now and its epoch, unpinned: a subscription follows
    /// the stored record like the reader does.
    pub(crate) fn reader(&self) -> Option<(Arc<dyn HubReader>, u64)> {
        let slot = self.lock();
        slot.reader.clone().map(|reader| (reader, slot.epoch))
    }

    fn publish(&self, slot: &Slot) {
        self.link_now.send_replace(LinkNow {
            link: slot.link.clone(),
            epoch: slot.epoch,
        });
        if let Some(id) = &slot.link.hub_id {
            self.hub_id_now.send_if_modified(|now| {
                let changed = now.as_deref() != Some(id.as_str());
                if changed {
                    *now = Some(id.clone());
                }
                changed
            });
        }
    }

    /// Starts one read (a watch's status read or a whole query): the
    /// reader pinned to the place of now ([`HubReader::pinned`]), its epoch
    /// and its start number. The place is fixed in the same step as the
    /// number, so the start order is the order the places were fixed in.
    fn begin(&self) -> Option<(Arc<dyn HubReader>, u64, u64)> {
        let mut slot = self.lock();
        let reader = slot.reader.clone()?;
        slot.started += 1;
        let pinned = reader.pinned().unwrap_or(reader);
        Some((pinned, slot.epoch, slot.started))
    }

    /// Stops the watch (the core stops).
    pub(crate) fn close(&self) {
        let mut slot = self.lock();
        slot.reader = None;
        if let Some(watch) = slot.watch.take() {
            watch.abort();
        }
    }
}

/// Replaces the reader: the generation advances, and a watch starts for a
/// new reader on the current Tokio runtime (none without a runtime; the
/// queries still keep the link). The alarm mirror's `hub_id` is cleared
/// until the new link names one.
pub(crate) fn set_reader(shared: &Arc<Shared>, reader: Option<Arc<dyn HubReader>>) {
    if shared.running().is_err() {
        return;
    }
    let side = shared.hub_side();
    let mut slot = side.lock();
    if let Some(watch) = slot.watch.take() {
        watch.abort();
    }
    slot.epoch += 1;
    slot.connected_once = false;
    slot.link = HubLink {
        state: if reader.is_some() {
            HubLinkState::Unknown
        } else {
            HubLinkState::NoReader
        },
        hub_id: None,
        generation: slot.link.generation + 1,
    };
    slot.reader = reader;
    // Another setting (or none): the Hub named before is not this one's.
    side.hub_id_now.send_if_modified(|now| now.take().is_some());
    side.publish(&slot);
    let _ = shared.change(StateChange::Hub {
        hub: slot.link.clone(),
    });
    if slot.reader.is_some() {
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let epoch = slot.epoch;
            let weak = Arc::downgrade(shared);
            slot.watch = Some(runtime.spawn(watch(weak, epoch)));
        }
    }
}

/// Reads the Hub's status every [`HUB_WATCH_INTERVAL`] while the core runs
/// and the reader is the one of `epoch`.
async fn watch(shared: Weak<Shared>, epoch: u64) {
    let mut ticks = tokio::time::interval(HUB_WATCH_INTERVAL);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        let Some((reader, seq)) = current_reader(&shared, epoch) else {
            return;
        };
        let observation = match tokio::time::timeout(HUB_QUERY_TIMEOUT, reader.status()).await {
            Ok(Ok(status)) => Observation::of_status(&status),
            Ok(Err(error)) => Observation::of_error(&error),
            Err(_) => Observation::Unreachable,
        };
        drop(reader);
        let Some(shared) = shared.upgrade() else {
            return;
        };
        observe(&shared, epoch, seq, observation);
    }
}

/// The reader of `epoch` and the start number of the read about to start.
fn current_reader(shared: &Weak<Shared>, epoch: u64) -> Option<(Arc<dyn HubReader>, u64)> {
    let shared = shared.upgrade()?;
    shared.running().ok()?;
    match shared.hub_side().begin() {
        Some((reader, current, seq)) if current == epoch => Some((reader, seq)),
        _ => None,
    }
}

/// Applies one status read made with the reader of `epoch` and started as
/// `seq` ([`HubSide::begin`]), and publishes the link when it changed.
/// Returns the link after it, or `None` when the reader has been replaced
/// since.
///
/// A read started before the one the link was last set from (the two
/// finished out of order) changes nothing: it returns what it saw with the
/// current generation when that is not connected, the current link when it
/// saw the same Hub connected, and `None` (changed since) otherwise.
fn observe(shared: &Shared, epoch: u64, seq: u64, observation: Observation) -> Option<HubLink> {
    let side = shared.hub_side();
    let mut slot = side.lock();
    if slot.epoch != epoch || slot.reader.is_none() {
        return None;
    }
    let before = slot.link.clone();
    if seq < slot.applied {
        return stale(&before, observation);
    }
    slot.applied = seq;
    let mut generation = before.generation;
    let next = match observation {
        Observation::Connected(id) => {
            let was_connected = before.state == HubLinkState::Connected;
            let another_hub = was_connected
                && before
                    .hub_id
                    .as_deref()
                    .is_some_and(|old| !same_hub_id(old, &id));
            let back = !was_connected && slot.connected_once;
            if another_hub || back {
                generation += 1;
            }
            slot.connected_once = true;
            HubLink {
                state: HubLinkState::Connected,
                hub_id: Some(id),
                generation,
            }
        }
        Observation::Unsupported(id) => HubLink {
            state: HubLinkState::Unsupported,
            hub_id: id,
            generation,
        },
        other => HubLink {
            state: unconnected(&other),
            hub_id: None,
            generation,
        },
    };
    if next != before {
        slot.link = next.clone();
        side.publish(&slot);
        let _ = shared.change(StateChange::Hub { hub: next.clone() });
    }
    Some(next)
}

/// What an observation older than the link `current` answers, unapplied.
fn stale(current: &HubLink, observation: Observation) -> Option<HubLink> {
    let generation = current.generation;
    match observation {
        Observation::Connected(id) => (current.state == HubLinkState::Connected
            && current
                .hub_id
                .as_deref()
                .is_some_and(|now| same_hub_id(now, &id)))
        .then(|| current.clone()),
        Observation::Unsupported(id) => Some(HubLink {
            state: HubLinkState::Unsupported,
            hub_id: id,
            generation,
        }),
        other => Some(HubLink {
            state: unconnected(&other),
            hub_id: None,
            generation,
        }),
    }
}

/// The state of an observation without a Hub to name.
fn unconnected(observation: &Observation) -> HubLinkState {
    match observation {
        Observation::Unidentified => HubLinkState::Unidentified,
        Observation::KeyInvalid => HubLinkState::KeyInvalid,
        Observation::NoReader => HubLinkState::NoReader,
        _ => HubLinkState::Unreachable,
    }
}

// ---- the queries ----

/// The error a query answers for a link that is not connected.
fn link_error(link: &HubLink) -> ServerError {
    match link.state {
        HubLinkState::Connected => ServerError::new(ErrorCode::Internal, "connected"),
        HubLinkState::KeyInvalid => ServerError::new(
            ErrorCode::HubKeyInvalid,
            "the Hub refused the server's read key",
        ),
        HubLinkState::Unsupported => ServerError::new(
            ErrorCode::HubUnsupported,
            "the Hub answered without the write contract",
        ),
        HubLinkState::Unidentified => ServerError::new(
            ErrorCode::HubUnidentified,
            "the Hub answered without a hub_id",
        ),
        HubLinkState::NoReader => no_reader(),
        HubLinkState::Unreachable | HubLinkState::Unknown => unreachable_hub(),
    }
}

fn no_reader() -> ServerError {
    ServerError::new(
        ErrorCode::HubNoReader,
        "the server has no Hub reader (no stored Hub record)",
    )
}

fn unreachable_hub() -> ServerError {
    ServerError::new(ErrorCode::HubUnreachable, "the server cannot reach the Hub")
}

fn hub_changed() -> ServerError {
    ServerError::new(
        ErrorCode::HubChanged,
        "the Hub changed while it was read; read again",
    )
}

/// Reads the status with the reader of `epoch` for the query started as
/// `seq`: the `hub_id` and the generation when connected, the reason
/// otherwise.
async fn checked_status(
    shared: &Shared,
    reader: &Arc<dyn HubReader>,
    epoch: u64,
    seq: u64,
) -> Result<(String, u64), ServerError> {
    observed_status(shared, epoch, seq, reader.status().await)
}

/// [`checked_status`] of a status already read.
fn observed_status(
    shared: &Shared,
    epoch: u64,
    seq: u64,
    status: Result<HubStatus, HubReadError>,
) -> Result<(String, u64), ServerError> {
    let (observation, failure) = match status {
        Ok(status) => (Observation::of_status(&status), None),
        Err(error) => (Observation::of_error(&error), Some(error)),
    };
    match observe(shared, epoch, seq, observation).ok_or_else(hub_changed)? {
        HubLink {
            state: HubLinkState::Connected,
            hub_id: Some(id),
            generation,
        } => Ok((id, generation)),
        link => Err(with_reason(link_error(&link), failure.as_ref())),
    }
}

/// The error with the reader's reason, when it gave one.
fn with_reason(mut error: ServerError, failure: Option<&HubReadError>) -> ServerError {
    if let Some(HubReadError::Unreachable(reason) | HubReadError::KeyInvalid(reason)) = failure {
        error.message = format!("{} ({reason})", error.message);
    }
    error
}

/// Applies a failed catalog or values read of the query started as `seq`
/// and returns its error.
fn read_failed(shared: &Shared, epoch: u64, seq: u64, error: &HubReadError) -> ServerError {
    match observe(shared, epoch, seq, Observation::of_error(error)) {
        None => hub_changed(),
        Some(link) => with_reason(link_error(&link), Some(error)),
    }
}

struct Answer {
    hub_id: String,
    generation: u64,
    catalog: CatalogSnapshot,
    values: Option<ValuesSnapshot>,
}

/// `status → catalog (and values) → status`, bounded by
/// [`HUB_QUERY_TIMEOUT`]. Every observation of the query, its time-out
/// included, carries the one start number taken here.
async fn query(shared: &Shared, tags: Option<Vec<String>>) -> Result<Answer, ServerError> {
    shared.running()?;
    // Every step reads the place of the query's start, and observes with
    // its one start number.
    let (reader, epoch, seq) = shared.hub_side().begin().ok_or_else(no_reader)?;
    let reads = async {
        let (before, generation) = checked_status(shared, &reader, epoch, seq).await?;
        let catalog = reader
            .catalog()
            .await
            .map_err(|e| read_failed(shared, epoch, seq, &e))?;
        let values = match tags {
            Some(tags) => Some(
                reader
                    .values(tags)
                    .await
                    .map_err(|e| read_failed(shared, epoch, seq, &e))?,
            ),
            None => None,
        };
        let (after, generation_after) = checked_status(shared, &reader, epoch, seq).await?;
        if !same_hub_id(&before, &after) || generation != generation_after {
            return Err(hub_changed());
        }
        Ok(Answer {
            hub_id: after,
            generation,
            catalog,
            values,
        })
    };
    match tokio::time::timeout(HUB_QUERY_TIMEOUT, reads).await {
        Ok(answer) => answer,
        Err(_) => {
            observe(shared, epoch, seq, Observation::Unreachable);
            Err(ServerError::new(
                ErrorCode::HubUnreachable,
                format!(
                    "the Hub did not answer within {} s",
                    HUB_QUERY_TIMEOUT.as_secs()
                ),
            ))
        }
    }
}

/// What [`read_groups`] read: the values of each group, in order.
#[derive(Debug)]
pub(crate) struct GroupsRead<T = Vec<ReadValue>> {
    pub hub_id: String,
    pub generation: u64,
    pub values: Vec<T>,
    /// The types of the catalog's tags while they were read, by name.
    pub types: HashMap<String, String>,
    /// The catalog then.
    pub tags: Vec<CatalogTag>,
}

/// Why [`read_groups`] answered nothing.
#[derive(Debug)]
pub(crate) enum GroupsFailed {
    /// The Hub was not read, or is another one now.
    Hub(ServerError),
    /// A group was not read.
    Group(ErrorKind),
    /// The caller stopped at a group.
    Stopped,
    /// The Hub's settings were applied, or its collection started again,
    /// between the first group and the last.
    SettingsChanged,
}

impl From<ServerError> for GroupsFailed {
    fn from(error: ServerError) -> Self {
        Self::Hub(error)
    }
}

/// Reads groups of tags one after the other (S10b B2, server-automation
/// design §4.5): `status → catalog → groups → catalog → status`, all at the
/// place of its start. The Hub checks its settings only within one group, so
/// the catalog's `revision` and `run_id` must be the same around them all.
/// They start anew with the Hub: the caller also checks the generation. Each
/// step is bounded by [`HUB_QUERY_TIMEOUT`]. `goes_on` is asked with each
/// group just read; no more is read once it says no.
pub(crate) async fn read_groups(
    shared: &Shared,
    groups: &[Vec<String>],
    goes_on: impl Fn(&[ReadValue]) -> bool,
) -> Result<GroupsRead, GroupsFailed> {
    let read = read_each_group(shared, groups, |read| match read {
        Ok(read) if goes_on(read) => Ok(()),
        Ok(_) => Err(GroupsFailed::Stopped),
        Err(kind) => Err(GroupsFailed::Group(kind)),
    });
    let read = read.await?;
    let values: Result<_, _> = read.values.into_iter().collect();
    Ok(GroupsRead {
        hub_id: read.hub_id,
        generation: read.generation,
        values: values.map_err(GroupsFailed::Group)?,
        types: read.types,
        tags: read.tags,
    })
}

/// [`read_groups`] with `each` asked about what the Hub answered for a group,
/// also when it did not read it: `Err` ends the reads.
pub(crate) async fn read_each_group(
    shared: &Shared,
    groups: &[Vec<String>],
    mut each: impl FnMut(Result<&[ReadValue], ErrorKind>) -> Result<(), GroupsFailed>,
) -> Result<GroupsRead<Result<Vec<ReadValue>, ErrorKind>>, GroupsFailed> {
    shared.running()?;
    let (reader, epoch, seq) = shared.hub_side().begin().ok_or_else(no_reader)?;
    let status = || async {
        match tokio::time::timeout(HUB_QUERY_TIMEOUT, reader.status()).await {
            Ok(status) => status,
            Err(_) => Err(HubReadError::Unreachable("timeout".into())),
        }
    };
    let settings = || async {
        let read = match tokio::time::timeout(HUB_QUERY_TIMEOUT, reader.catalog()).await {
            Ok(read) => read,
            Err(_) => Err(HubReadError::Unreachable("timeout".into())),
        };
        read.map_err(|error| read_failed(shared, epoch, seq, &error))
    };
    let first = status().await;
    let together = first.as_ref().is_ok_and(HubStatus::supports_read_together);
    let before = observed_status(shared, epoch, seq, first)?;
    if !together {
        return Err(GroupsFailed::Group(ErrorKind::ReadNotSupported));
    }
    let settings_before = settings().await?;
    let mut values = Vec::with_capacity(groups.len());
    for group in groups {
        // A PLC that does not answer says nothing of the Hub: the link is
        // left to the watch.
        let read = tokio::time::timeout(HUB_QUERY_TIMEOUT, reader.read_together(group.clone()));
        match read.await {
            Ok(Ok(read)) => {
                each(Ok(&read))?;
                values.push(Ok(read));
            }
            Ok(Err(ReadTogetherError::Failed(kind))) => {
                each(Err(kind))?;
                values.push(Err(kind));
            }
            Ok(Err(ReadTogetherError::NoConnection)) => return Err(no_reader().into()),
            Err(_) => return Err(unreachable_hub().into()),
        }
    }
    let settings_after = settings().await?;
    let after = observed_status(shared, epoch, seq, status().await)?;
    if !same_hub_id(&before.0, &after.0) || before.1 != after.1 {
        return Err(hub_changed().into());
    }
    let place = |catalog: &CatalogSnapshot| (catalog.revision, catalog.run_id);
    if place(&settings_before) != place(&settings_after) {
        return Err(GroupsFailed::SettingsChanged);
    }
    Ok(GroupsRead {
        hub_id: after.0,
        generation: after.1,
        values,
        types: settings_after
            .tags
            .iter()
            .map(|tag| (tag.external_name.clone(), tag.data_type.clone()))
            .collect(),
        tags: settings_after.tags,
    })
}

/// One checked status read for the values relay (PR-R2): the `hub_id`,
/// the generation and the reader's epoch when connected, bounded by
/// [`HUB_QUERY_TIMEOUT`]. It observes like a query, so the generation still
/// advances only in [`observe`].
pub(crate) async fn checked_hub(shared: &Shared) -> Result<(String, u64, u64), ServerError> {
    shared.running()?;
    let (reader, epoch, seq) = shared.hub_side().begin().ok_or_else(no_reader)?;
    let read = checked_status(shared, &reader, epoch, seq);
    match tokio::time::timeout(HUB_QUERY_TIMEOUT, read).await {
        Ok(answer) => answer.map(|(id, generation)| (id, generation, epoch)),
        Err(_) => {
            observe(shared, epoch, seq, Observation::Unreachable);
            Err(unreachable_hub())
        }
    }
}

pub(crate) async fn hub_catalog(shared: &Shared) -> Result<HubCatalog, ServerError> {
    let answer = query(shared, None).await?;
    Ok(HubCatalog {
        instance_id: shared.instance_id(),
        hub_id: answer.hub_id,
        hub_generation: answer.generation,
        catalog: answer.catalog,
    })
}

pub(crate) async fn hub_read(
    shared: &Shared,
    request: &HubReadRequest,
) -> Result<HubRead, ServerError> {
    valid_read(request)?;
    let answer = query(shared, Some(request.tags.clone())).await?;
    let values = answer
        .values
        .ok_or_else(|| ServerError::new(ErrorCode::Internal, "the values were not read"))?;
    let asked: std::collections::HashSet<&str> = request.tags.iter().map(String::as_str).collect();
    let mut catalog = answer.catalog;
    catalog
        .tags
        .retain(|row| asked.contains(row.external_name.as_str()));
    Ok(HubRead {
        instance_id: shared.instance_id(),
        hub_id: answer.hub_id,
        hub_generation: answer.generation,
        catalog,
        values,
    })
}

fn valid_read(request: &HubReadRequest) -> Result<(), ServerError> {
    let invalid = |message: String| Err(ServerError::new(ErrorCode::InvalidRequest, message));
    if request.tags.is_empty() {
        return invalid("name at least one tag".into());
    }
    if request.tags.len() > MAX_HUB_READ_TAGS {
        return invalid(format!("name at most {MAX_HUB_READ_TAGS} tags"));
    }
    if let Some(name) = request
        .tags
        .iter()
        .find(|name| name.trim().is_empty() || name.contains(','))
    {
        return invalid(format!("{name:?} is not a tag name"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ServerConfig, ServerCore};

    fn temp_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "scada-server-hub-read-{}",
            crate::InstanceId::generate()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn no_reader_is_no_reader_not_unsupported() {
        let dir = temp_dir();
        let core = ServerCore::start(ServerConfig::new(&dir)).unwrap();
        let status = core.status().unwrap();
        assert_eq!(status.hub.state, HubLinkState::NoReader);
        let error = hub_catalog(&core.shared()).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::HubNoReader);
        let error = hub_read(
            &core.shared(),
            &HubReadRequest {
                tags: vec!["T1".into()],
            },
        )
        .await
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::HubNoReader);

        // A reader without a stored Hub record is no reader either.
        let reader = RestHubReader::new(Arc::new(|| None));
        core.set_hub_reader(Some(Arc::new(reader)));
        let error = hub_catalog(&core.shared()).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::HubNoReader);
        assert_eq!(core.status().unwrap().hub.state, HubLinkState::NoReader);
        core.stop();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_refused_key_is_the_key_and_anything_else_no_answer() {
        assert!(matches!(
            classify(ErrorKind::Unauthorized),
            HubReadError::KeyInvalid(_)
        ));
        for kind in [
            ErrorKind::Transport,
            ErrorKind::ProtocolError,
            ErrorKind::CatalogUnavailable,
            ErrorKind::InvalidEndpoint,
        ] {
            assert!(matches!(classify(kind), HubReadError::Unreachable(_)));
        }
    }

    #[test]
    fn a_read_names_one_to_4096_tags_without_commas() {
        let request = |tags: Vec<String>| HubReadRequest { tags };
        assert!(valid_read(&request(vec!["T1".into()])).is_ok());
        for bad in [
            vec![],
            vec!["a,b".into()],
            vec![" ".into()],
            vec!["T".into(); MAX_HUB_READ_TAGS + 1],
        ] {
            assert_eq!(
                valid_read(&request(bad)).unwrap_err().code,
                ErrorCode::InvalidRequest
            );
        }
    }
}
