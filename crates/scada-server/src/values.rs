//! The values relay of the server (PR-R2, terminal connection design §3.1,
//! §3.2, §7.1 の 3・8).
//!
//! Terminals say which tags they want (`want`, the whole set each time);
//! the server gathers the union into one subscription of the Hub
//! ([`HubReader::subscribe`]) and hands each terminal a `snapshot`, then
//! the changes of its tags (`values`), over `GET /api/v1/values`
//! (WebSocket) or in process ([`crate::ServerClient::values`]).
//!
//! Invariants:
//! - One Hub subscription in the server; two only while one replaces the
//!   other. A replacement starts the new subscription and stops the old
//!   one once the new one is live (or after [`SWITCH_LIMIT`]), so a tag
//!   still wanted keeps its values meanwhile.
//! - A change of the wanted union waits [`RESUBSCRIBE_DELAY`] before the
//!   subscription is replaced; a tag no terminal wants any more stays
//!   subscribed for the grace ([`UNWANTED_TAG_GRACE`] in the product).
//! - `hubGeneration` is the link's generation ([`HubLink::generation`]),
//!   only read here: replacing the subscription does not advance it
//!   (§7.1 の 3). The values of a new SDK generation are handed out only
//!   after a status read made after it named the Hub (the check observes
//!   like a query, so the generation still advances in one place).
//! - When the link's generation moves on (another Hub, or the Hub back),
//!   the values the subscription had are not handed out any more: the
//!   snapshot has none until a new subscription, or an SDK generation
//!   begun after the move, has the Hub's own; a new subscription starts
//!   at once.
//! - Every frame, serialized whole, is at most [`MAX_VALUES_FRAME_BYTES`].
//! - A change of the link, the subscription, the SDK generation, its
//!   connection or catalog is a new `snapshot`, never `values`; `values`
//!   belong to the `snapshotSeq` and `hubGeneration` of the last
//!   `snapshot`. `snapshotSeq` is counted per terminal, apart from the
//!   events' `seq`.
//! - Values, qualities, sources and times are the Hub's, unchanged. Each
//!   terminal is sent at most every [`VALUES_SEND_INTERVAL`]; changes in
//!   between are kept as the latest per tag (nothing queues beyond the
//!   terminal's tags).
//! - No lock is held over a Hub read or a subscription's start.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use banto_tagclient::{
    CatalogSnapshot, CatalogTag, CollectionMode, ErrorKind, TagClientConnectionState, ValueEntry,
    ValuesSnapshot,
};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, watch, Notify};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::api::{HubLink, HubLinkState};
use crate::core::Shared;
use crate::error::{ErrorCode, ServerError};
use crate::hub_read::{
    self, HubFeed, HubFeedState, HubReadError, HUB_QUERY_TIMEOUT, HUB_WATCH_INTERVAL,
};
use crate::ids::InstanceId;

/// The shortest time between two sends to one terminal (§7.1 の 8).
pub const VALUES_SEND_INTERVAL: Duration = Duration::from_millis(200);

/// How long changes of the wanted tags are gathered before the Hub
/// subscription is replaced (§7.1 の 8).
pub const RESUBSCRIBE_DELAY: Duration = Duration::from_millis(500);

/// How long a tag no terminal wants stays in the Hub subscription
/// (§7.1 の 8). [`crate::ServerConfig::values_grace`] sets it.
pub const UNWANTED_TAG_GRACE: Duration = Duration::from_secs(30);

/// The most tags one terminal may want (§7.1 の 8).
pub const MAX_TERMINAL_WANTED_TAGS: usize = 4096;

/// The most tags all terminals together may want (§7.1 の 8).
pub const MAX_SERVER_WANTED_TAGS: usize = 8192;

/// The largest frame the server sends, serialized whole (envelope,
/// catalog and values); a larger snapshot or change is split, and a tag
/// too large for a frame on its own is left out (`lastError` says
/// `frame_too_large`).
pub const MAX_VALUES_FRAME_BYTES: usize = 1 << 20;

/// How long a new subscription may take to go live before it replaces the
/// old one anyway, so that no more than two live at once for long.
pub const SWITCH_LIMIT: Duration = HUB_QUERY_TIMEOUT;

/// After a subscription could not start, or the check of an SDK
/// generation failed, the next try waits this long.
const RETRY_DELAY: Duration = HUB_WATCH_INTERVAL;

/// The wait before a subscription ended on a key the Hub said is gone for
/// good (revoked, expired, unknown, bad secret) is started again: only a
/// key entered anew helps, and each start reads the stored key again.
const GONE_KEY_RETRY_DELAY: Duration = Duration::from_secs(4 * HUB_WATCH_INTERVAL.as_secs());

// ---- the messages ----

/// What a terminal sends on the values subscription.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ValuesRequest {
    /// The whole set of tags (external names) the terminal wants now.
    Want { tags: Vec<String> },
}

/// What the server sends on the values subscription.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ValuesMessage {
    Snapshot(Box<ValuesSnapshotMessage>),
    Values(ValuesChange),
    Refused(ValuesRefused),
}

/// The state of the terminal's tags now. A terminal drops what it held
/// and starts from it. A snapshot over [`MAX_VALUES_FRAME_BYTES`] comes in
/// `parts` frames of the same `snapshotSeq` (`part` 0 first), each with a
/// share of the rows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValuesSnapshotMessage {
    pub instance_id: InstanceId,
    /// The Hub the values were read from (the link's `hub_id`).
    pub hub_id: Option<String>,
    /// The server's Hub generation ([`HubLink::generation`]).
    pub hub_generation: u64,
    /// Counted per subscription, from 1; not the events' `seq`.
    pub snapshot_seq: u64,
    pub part: u32,
    pub parts: u32,
    /// Why the Hub is not reached, when it is not.
    pub link: HubLink,
    /// The Hub subscription's connection (banto's state name), `None`
    /// without a subscription.
    pub connection: Option<String>,
    /// The Hub subscription's last error (banto's `ErrorKind` name);
    /// `frame_too_large` is added when a wanted tag was left out because
    /// its catalog row and value alone exceed [`MAX_VALUES_FRAME_BYTES`].
    pub last_error: Option<String>,
    /// The catalog rows of the wanted tags; `None` while the Hub is not
    /// reached.
    pub catalog: Option<ValuesCatalog>,
    /// The values of the wanted tags, as the Hub answers them; `None`
    /// while the Hub is not reached or not read yet.
    pub values: Option<ValuesSnapshot>,
}

/// The catalog of a snapshot: the rows of the wanted tags only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValuesCatalog {
    pub revision: u64,
    pub run_id: Option<u64>,
    pub collection_mode: CollectionMode,
    pub tags: Vec<CatalogTag>,
}

/// Changes since the last frame: the latest entry of each changed tag.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValuesChange {
    pub instance_id: InstanceId,
    pub hub_generation: u64,
    pub snapshot_seq: u64,
    pub values: Vec<ValueEntry>,
}

/// A `want` the server did not take; the tags wanted before stay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValuesRefused {
    pub code: ErrorCode,
    pub message: String,
}

// ---- what the relay hands the terminals ----

/// The relay's state now, shared by every terminal.
#[derive(Debug, Clone)]
struct Feed {
    // Counts the states published.
    seq: u64,
    stopped: bool,
    link: HubLink,
    // The subscription's number (0: none) and the SDK generation.
    sub: u64,
    sdk_generation: Option<u64>,
    connection: Option<TagClientConnectionState>,
    last_error: Option<String>,
    // Only while connected, and only for a checked SDK generation.
    current: Option<Arc<Current>>,
}

#[derive(Debug)]
struct Current {
    catalog: Arc<CatalogSnapshot>,
    values: Option<Arc<ValuesSnapshot>>,
    rows: HashMap<String, usize>,
    entries: HashMap<String, usize>,
}

impl Current {
    fn new(catalog: Arc<CatalogSnapshot>, values: Option<Arc<ValuesSnapshot>>) -> Self {
        let rows = catalog
            .tags
            .iter()
            .enumerate()
            .map(|(i, row)| (row.external_name.clone(), i))
            .collect();
        let entries = values
            .as_deref()
            .map(|values| {
                values
                    .values
                    .iter()
                    .enumerate()
                    .map(|(i, entry)| (entry.tag.clone(), i))
                    .collect()
            })
            .unwrap_or_default();
        Self {
            catalog,
            values,
            rows,
            entries,
        }
    }

    fn entry(&self, tag: &str) -> Option<&ValueEntry> {
        let values = self.values.as_deref()?;
        self.entries.get(tag).map(|&i| &values.values[i])
    }

    fn row(&self, tag: &str) -> Option<&CatalogTag> {
        self.rows.get(tag).map(|&i| &self.catalog.tags[i])
    }
}

impl Feed {
    fn initial(link: HubLink) -> Self {
        Self {
            seq: 0,
            stopped: false,
            link,
            sub: 0,
            sdk_generation: None,
            connection: None,
            last_error: None,
            current: None,
        }
    }
}

/// What makes a new snapshot when it changes.
#[derive(Debug, Clone, PartialEq)]
struct SnapshotKey {
    link: HubLink,
    sub: u64,
    sdk_generation: Option<u64>,
    connection: Option<TagClientConnectionState>,
    last_error: Option<String>,
    catalog: Option<(u64, Option<u64>, CollectionMode)>,
    values: Option<(u64, Option<u64>, CollectionMode)>,
}

impl SnapshotKey {
    fn of(feed: &Feed) -> Self {
        let current = feed.current.as_deref();
        Self {
            link: feed.link.clone(),
            sub: feed.sub,
            sdk_generation: feed.sdk_generation,
            connection: feed.connection,
            last_error: feed.last_error.clone(),
            catalog: current.map(|c| {
                (
                    c.catalog.revision,
                    c.catalog.run_id,
                    c.catalog.collection_mode.clone(),
                )
            }),
            values: current
                .and_then(|c| c.values.as_deref())
                .map(|v| (v.revision, v.run_id, v.collection_mode.clone())),
        }
    }
}

// ---- the wanted tags ----

/// The relay of one core: the tags every terminal wants, and the state
/// handed to them.
pub(crate) struct ValuesHub {
    wants: Mutex<Wants>,
    wake: Notify,
    feed: watch::Sender<Arc<Feed>>,
    // Every state put in `feed`, in order, for the taps. Sent only while
    // `feed` is locked for the change, so the two never disagree.
    states: broadcast::Sender<TapView>,
    manager: Mutex<Option<JoinHandle<()>>>,
    grace: Duration,
}

impl std::fmt::Debug for ValuesHub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let wants = self.lock();
        f.debug_struct("ValuesHub")
            .field("sessions", &wants.sessions.len())
            .field("wanted", &wants.counts.len())
            .finish()
    }
}

#[derive(Default)]
struct Wants {
    next_session: u64,
    sessions: HashMap<u64, Arc<BTreeSet<String>>>,
    // How many terminals want each tag (> 0).
    counts: HashMap<String, usize>,
    // Tags no terminal wants any more, since when.
    unwanted: HashMap<String, Instant>,
    closed: bool,
}

impl Wants {
    /// The tags to subscribe now, and when the next unwanted tag leaves.
    fn desired(&mut self, grace: Duration, now: Instant) -> (BTreeSet<String>, Option<Instant>) {
        self.unwanted.retain(|_, since| *since + grace > now);
        let mut desired: BTreeSet<String> = self.counts.keys().cloned().collect();
        // The grace never makes the subscription larger than the server's
        // bound: the tags let go most recently stay first.
        let mut kept: Vec<(&String, &Instant)> = self.unwanted.iter().collect();
        kept.sort_by(|a, b| b.1.cmp(a.1));
        let room = MAX_SERVER_WANTED_TAGS.saturating_sub(desired.len());
        let mut next = None;
        for (tag, since) in kept.into_iter().take(room) {
            desired.insert(tag.clone());
            let leaves = *since + grace;
            next = Some(next.map_or(leaves, |n: Instant| n.min(leaves)));
        }
        (desired, next)
    }
}

impl ValuesHub {
    pub(crate) fn new(grace: Duration, link: HubLink) -> Self {
        Self {
            wants: Mutex::default(),
            wake: Notify::new(),
            feed: watch::channel(Arc::new(Feed::initial(link))).0,
            states: broadcast::channel(TAP_BACKLOG).0,
            manager: Mutex::default(),
            grace,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Wants> {
        // Every update is a set of assignments after the checks.
        self.wants.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Stops the relay (the core stops): every session ends.
    pub(crate) fn close(&self) {
        self.lock().closed = true;
        if let Some(manager) = self
            .manager
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            manager.abort();
        }
        self.feed.send_modify(|feed| {
            let mut next = Feed::clone(&**feed);
            next.stopped = true;
            next.seq += 1;
            *feed = Arc::new(next);
            // Nobody may be listening.
            let _ = self.states.send(TapView(Arc::clone(feed)));
        });
    }

    /// Replaces the session's wanted tags. Refused (the tags before stay)
    /// beyond the server's bound.
    fn set_wanted(&self, session: u64, tags: BTreeSet<String>) -> Result<(), ServerError> {
        let now = Instant::now();
        {
            let mut wants = self.lock();
            if wants.closed {
                return Err(ServerError::stopped());
            }
            let before = wants.sessions.get(&session).cloned().unwrap_or_default();
            let added = tags
                .iter()
                .filter(|tag| !wants.counts.contains_key(*tag))
                .count();
            let dropped = before
                .iter()
                .filter(|tag| !tags.contains(*tag) && wants.counts.get(*tag) == Some(&1))
                .count();
            if wants.counts.len() + added - dropped > MAX_SERVER_WANTED_TAGS {
                return Err(too_many(format!(
                    "the server's terminals may want at most {MAX_SERVER_WANTED_TAGS} tags together"
                )));
            }
            for tag in before.difference(&tags) {
                release(&mut wants, tag, now);
            }
            for tag in tags.difference(&before) {
                *wants.counts.entry(tag.clone()).or_insert(0) += 1;
                wants.unwanted.remove(tag);
            }
            wants.sessions.insert(session, Arc::new(tags));
        }
        self.wake.notify_one();
        Ok(())
    }

    fn leave(&self, session: u64) {
        let now = Instant::now();
        {
            let mut wants = self.lock();
            if let Some(tags) = wants.sessions.remove(&session) {
                for tag in tags.iter() {
                    release(&mut wants, tag, now);
                }
            }
        }
        self.wake.notify_one();
    }
}

fn release(wants: &mut Wants, tag: &str, now: Instant) {
    if let Some(count) = wants.counts.get_mut(tag) {
        *count -= 1;
        if *count == 0 {
            wants.counts.remove(tag);
            wants.unwanted.insert(tag.to_owned(), now);
        }
    }
}

/// A `refused` frame with the fixed text of `code`.
fn refused(code: ErrorCode) -> ValuesMessage {
    let message = match code {
        ErrorCode::InvalidRequest => "not a valid values request",
        ErrorCode::TooManyTags => "too many tags wanted",
        other => other.as_str(),
    };
    ValuesMessage::Refused(ValuesRefused {
        code,
        message: message.to_owned(),
    })
}

fn too_many(message: String) -> ServerError {
    ServerError::new(ErrorCode::TooManyTags, message)
}

/// Opens one terminal's values subscription, starting the relay's
/// manager on the current Tokio runtime the first time.
pub(crate) fn open(shared: &Arc<Shared>) -> Result<ValuesSession, ServerError> {
    let id = join(shared)?;
    Ok(ValuesSession {
        shared: Arc::clone(shared),
        id,
        feed: shared.values().feed.subscribe(),
        wanted: Arc::default(),
        fresh: true,
        sent_key: None,
        snapshot_seq: 0,
        hub_generation: 0,
        sent: HashMap::new(),
        left_out: BTreeSet::new(),
        last_send: None,
        outbox: VecDeque::new(),
    })
}

/// Adds one session without wanted tags, starting the manager the first
/// time, and answers its number.
fn join(shared: &Arc<Shared>) -> Result<u64, ServerError> {
    shared.running()?;
    let hub = shared.values();
    {
        let mut manager = hub.manager.lock().unwrap_or_else(|e| e.into_inner());
        if manager.is_none() {
            let runtime = tokio::runtime::Handle::try_current().map_err(|_| {
                ServerError::new(ErrorCode::Internal, "no Tokio runtime for the values relay")
            })?;
            *manager = Some(runtime.spawn(manage(Arc::downgrade(shared))));
        }
    }
    let mut wants = hub.lock();
    if wants.closed {
        return Err(ServerError::stopped());
    }
    wants.next_session += 1;
    let id = wants.next_session;
    wants.sessions.insert(id, Arc::default());
    Ok(id)
}

// ---- the server's own reader ----

/// The automations' engine reading the same Hub subscription (S10b A2-3,
/// server-automation design §4.3): its tags join the terminals' in the one
/// subscription, and it is handed every state the relay publishes, in
/// order, without the terminals' [`VALUES_SEND_INTERVAL`] and frames. A
/// reader that falls [`TAP_BACKLOG`] states behind is told of the gap.
pub(crate) struct ValuesTap {
    shared: Arc<Shared>,
    id: u64,
    states: broadcast::Receiver<TapView>,
    // The state handed out last; none right after a gap.
    last: Option<TapView>,
}

/// The states kept for a [`ValuesTap`] that has not read them yet.
pub(crate) const TAP_BACKLOG: usize = 256;

/// What [`ValuesTap::next`] hands out.
pub(crate) enum TapNext {
    /// The state after the one before.
    State(TapView),
    /// States were dropped: the next one does not follow the last.
    Gap,
    /// The relay has ended.
    Ended,
}

impl Drop for ValuesTap {
    fn drop(&mut self) {
        self.shared.values().leave(self.id);
    }
}

/// Opens a [`ValuesTap`] that wants no tags yet.
pub(crate) fn tap(shared: &Arc<Shared>) -> Result<ValuesTap, ServerError> {
    let id = join(shared)?;
    let hub = shared.values();
    // Under the feed's lock: the first state after `now` is the first one
    // the receiver gets.
    let now = hub.feed.borrow();
    let states = hub.states.subscribe();
    Ok(ValuesTap {
        shared: Arc::clone(shared),
        id,
        states,
        last: Some(TapView(Arc::clone(&now))),
    })
}

impl ValuesTap {
    /// Replaces the wanted tags. Refused (the tags before stay) beyond the
    /// server's bound.
    pub(crate) fn want(&self, tags: BTreeSet<String>) -> Result<(), ServerError> {
        self.shared.values().set_wanted(self.id, tags)
    }

    /// Waits for the next state. Cancel-safe.
    pub(crate) async fn next(&mut self) -> TapNext {
        match self.states.recv().await {
            Ok(view) if !view.0.stopped => {
                self.last = Some(view.clone());
                TapNext::State(view)
            }
            Err(broadcast::error::RecvError::Lagged(_)) => {
                self.last = None;
                TapNext::Gap
            }
            Ok(_) | Err(broadcast::error::RecvError::Closed) => TapNext::Ended,
        }
    }

    /// Whether every state published so far was handed out.
    pub(crate) fn is_drained(&self) -> bool {
        self.states.is_empty()
    }

    /// The state handed out last (at first, the one when it was opened).
    pub(crate) fn last(&self) -> Option<TapView> {
        self.last.clone()
    }
}

/// The number of the state published last ([`TapView::seq`]).
pub(crate) fn published(shared: &Shared) -> u64 {
    shared.values().feed.borrow().seq
}

/// The state published last, which a [`ValuesTap`] may not have read yet.
pub(crate) fn latest(shared: &Shared) -> TapView {
    TapView(Arc::clone(&shared.values().feed.borrow()))
}

/// One state of the subscription, as a [`ValuesTap`] sees it.
#[derive(Clone)]
pub(crate) struct TapView(Arc<Feed>);

/// Which stretch of the subscription a state belongs to. Within one (the
/// same source), a value follows the one before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TapSource {
    hub_generation: u64,
    sub: u64,
    sdk_generation: Option<u64>,
}

impl TapSource {
    #[cfg(test)]
    pub(crate) fn of(hub_generation: u64, sub: u64, sdk_generation: u64) -> Self {
        Self {
            hub_generation,
            sub,
            sdk_generation: Some(sdk_generation),
        }
    }

    /// Whether the values of `next`, seen right after these, follow them:
    /// the same stretch, or another subscription of the same Hub that took
    /// over while this one was live (the wanted tags changed). The same
    /// subscription in another SDK generation was disconnected between.
    pub(crate) fn continues_in(&self, next: &Self) -> bool {
        self.hub_generation == next.hub_generation && (self.sub != next.sub || self == next)
    }

    /// Whether `next` is another subscription than this one.
    pub(crate) fn switched(&self, next: &Self) -> bool {
        self.sub != next.sub
    }
}

impl TapView {
    /// The state's number, in the order published.
    pub(crate) fn seq(&self) -> u64 {
        self.0.seq
    }

    pub(crate) fn link(&self) -> &HubLink {
        &self.0.link
    }

    /// The stretch, while the subscription is live and its values are the
    /// link's Hub's; `None` while no value can be trusted.
    pub(crate) fn source(&self) -> Option<TapSource> {
        let feed = &self.0;
        let values = feed.current.as_deref()?.values.as_deref();
        (feed.link.state == HubLinkState::Connected
            && feed.connection == Some(TagClientConnectionState::Live)
            && values.is_some())
        .then_some(TapSource {
            hub_generation: feed.link.generation,
            sub: feed.sub,
            sdk_generation: feed.sdk_generation,
        })
    }

    pub(crate) fn entry(&self, tag: &str) -> Option<&ValueEntry> {
        self.0.current.as_deref()?.entry(tag)
    }
}

// ---- one terminal ----

/// One terminal's values subscription.
pub(crate) struct ValuesSession {
    shared: Arc<Shared>,
    id: u64,
    feed: watch::Receiver<Arc<Feed>>,
    wanted: Arc<BTreeSet<String>>,
    // A snapshot is due whatever the feed says (opened, or a new `want`).
    fresh: bool,
    sent_key: Option<SnapshotKey>,
    snapshot_seq: u64,
    hub_generation: u64,
    // What the terminal holds of each wanted tag. A tag left out of the
    // snapshot as too large is not here, so no change of it is sent until
    // a snapshot that holds it.
    sent: HashMap<String, ValueEntry>,
    // Tags the last snapshot left out.
    left_out: BTreeSet<String>,
    last_send: Option<Instant>,
    outbox: VecDeque<ValuesMessage>,
}

impl Drop for ValuesSession {
    fn drop(&mut self) {
        self.shared.values().leave(self.id);
    }
}

impl ValuesSession {
    /// Takes a new wanted set (a `want`): the next frame is a snapshot of
    /// it. A set that is not valid or too large is refused with a
    /// `refused` frame, and the set before stays.
    pub(crate) fn want(&mut self, tags: Vec<String>) {
        match self.take_wanted(tags) {
            Ok(()) => self.fresh = true,
            Err(error) => self.refuse(error),
        }
    }

    /// Sends `refused` with `error` next.
    ///
    /// The message is a fixed short text for the code: nothing of the
    /// request (a long tag name, a bad JSON) is put into it.
    pub(crate) fn refuse(&mut self, error: ServerError) {
        self.outbox.push_back(refused(error.code));
    }

    fn take_wanted(&mut self, tags: Vec<String>) -> Result<(), ServerError> {
        if let Some(name) = tags
            .iter()
            .find(|name| name.trim().is_empty() || name.contains(','))
        {
            return Err(ServerError::new(
                ErrorCode::InvalidRequest,
                format!("{name:?} is not a tag name"),
            ));
        }
        let tags: BTreeSet<String> = tags.into_iter().collect();
        if tags.len() > MAX_TERMINAL_WANTED_TAGS {
            return Err(too_many(format!(
                "one terminal may want at most {MAX_TERMINAL_WANTED_TAGS} tags"
            )));
        }
        self.shared.values().set_wanted(self.id, tags.clone())?;
        self.wanted = Arc::new(tags);
        Ok(())
    }

    /// The next frame for the terminal; `None` once the core has stopped.
    /// Cancel-safe: every wait is on the feed or the clock, and the state
    /// is changed only together with the frames put in the outbox.
    pub(crate) async fn next(&mut self) -> Option<ValuesMessage> {
        let message = self.next_frame().await?;
        // The one exit of every frame (in-process and WebSocket): a frame
        // over the limit is never sent. The builders keep every frame
        // under it, so this is a guard, not a path.
        let size = serde_json::to_vec(&message).map_or(usize::MAX, |b| b.len());
        if size > MAX_VALUES_FRAME_BYTES {
            debug_assert!(false, "values frame of {size} bytes");
            eprintln!("scada-server: a values frame of {size} bytes was not sent");
            return Some(ValuesMessage::Refused(ValuesRefused {
                code: ErrorCode::InvalidRequest,
                message: FRAME_TOO_LARGE.to_owned(),
            }));
        }
        Some(message)
    }

    async fn next_frame(&mut self) -> Option<ValuesMessage> {
        loop {
            if let Some(message) = self.outbox.pop_front() {
                return Some(message);
            }
            let feed = Arc::clone(&*self.feed.borrow_and_update());
            if feed.stopped {
                return None;
            }
            let key = SnapshotKey::of(&feed);
            let snapshot_due = self.fresh || self.sent_key.as_ref() != Some(&key);
            let changes = if snapshot_due {
                Vec::new()
            } else {
                self.changes(&feed)
            };
            if snapshot_due || !changes.is_empty() {
                if let Some(at) = self.next_send_at() {
                    tokio::time::sleep_until(at).await;
                    continue;
                }
                if snapshot_due {
                    self.put_snapshot(&feed, key);
                } else {
                    self.put_changes(changes);
                }
                self.last_send = Some(Instant::now());
                continue;
            }
            if self.feed.changed().await.is_err() {
                return None;
            }
        }
    }

    /// When the terminal may be sent the next frame, if not now.
    fn next_send_at(&self) -> Option<Instant> {
        let at = self.last_send? + VALUES_SEND_INTERVAL;
        (at > Instant::now()).then_some(at)
    }

    fn changes(&self, feed: &Feed) -> Vec<ValueEntry> {
        let Some(current) = feed.current.as_deref() else {
            return Vec::new();
        };
        self.wanted
            .iter()
            .filter(|tag| !self.left_out.contains(*tag))
            .filter_map(|tag| current.entry(tag))
            .filter(|entry| self.sent.get(&entry.tag) != Some(*entry))
            .cloned()
            .collect()
    }

    fn put_snapshot(&mut self, feed: &Feed, key: SnapshotKey) {
        self.fresh = false;
        self.sent_key = Some(key);
        self.snapshot_seq += 1;
        self.hub_generation = feed.link.generation;
        self.sent.clear();
        self.left_out.clear();
        let current = feed.current.as_deref();
        let mut tags = Vec::new();
        let mut entries = Vec::new();
        if let Some(c) = current {
            for tag in self.wanted.iter() {
                let row = c.row(tag).cloned();
                let entry = c.entry(tag).cloned();
                if let Some(entry) = &entry {
                    entries.push(entry.clone());
                }
                if row.is_some() || entry.is_some() {
                    tags.push((row, entry));
                }
            }
        }
        let head = ValuesSnapshotMessage {
            instance_id: self.shared.instance_id(),
            hub_id: feed.link.hub_id.clone(),
            hub_generation: feed.link.generation,
            snapshot_seq: self.snapshot_seq,
            part: 0,
            parts: 1,
            link: feed.link.clone(),
            connection: feed.connection.map(|c| c.to_string()),
            last_error: feed.last_error.clone(),
            catalog: current.map(|c| ValuesCatalog {
                revision: c.catalog.revision,
                run_id: c.catalog.run_id,
                collection_mode: c.catalog.collection_mode.clone(),
                tags: Vec::new(),
            }),
            values: current
                .and_then(|c| c.values.as_deref())
                .map(|v| ValuesSnapshot {
                    revision: v.revision,
                    t: v.t,
                    run_id: v.run_id,
                    collection_mode: v.collection_mode.clone(),
                    values: Vec::new(),
                }),
        };
        let frames = snapshot_frames(head, tags);
        // What the frames hold is what the terminal has; a tag left out as
        // too large is not changed until a snapshot holds it.
        let in_frames: BTreeSet<&str> = frames
            .iter()
            .filter_map(|f| f.values.as_ref())
            .flat_map(|v| v.values.iter().map(|e| e.tag.as_str()))
            .collect();
        for entry in entries {
            if in_frames.contains(entry.tag.as_str()) {
                self.sent.insert(entry.tag.clone(), entry);
            } else {
                self.left_out.insert(entry.tag);
            }
        }
        for part in frames {
            self.outbox
                .push_back(ValuesMessage::Snapshot(Box::new(part)));
        }
    }

    fn put_changes(&mut self, changes: Vec<ValueEntry>) {
        for entry in &changes {
            self.sent.insert(entry.tag.clone(), entry.clone());
        }
        let head = ValuesMessage::Values(ValuesChange {
            instance_id: self.shared.instance_id(),
            hub_generation: self.hub_generation,
            snapshot_seq: self.snapshot_seq,
            values: Vec::new(),
        });
        let items = changes
            .into_iter()
            .map(|entry| {
                let size = item_bytes(&entry);
                (entry, size)
            })
            .collect();
        let (parts, dropped) = pack(items, frame_budget(&head));
        for values in parts {
            self.outbox.push_back(ValuesMessage::Values(ValuesChange {
                instance_id: self.shared.instance_id(),
                hub_generation: self.hub_generation,
                snapshot_seq: self.snapshot_seq,
                values,
            }));
        }
        if dropped > 0 {
            // A value too large for a frame: the next frame is a snapshot,
            // which says so in `lastError`.
            self.fresh = true;
        }
    }
}

/// What `lastError` says when a tag was left out of a snapshot because
/// its catalog row and value alone exceed [`MAX_VALUES_FRAME_BYTES`].
const FRAME_TOO_LARGE: &str = "frame_too_large";

/// The frames of one snapshot: `head` (with empty rows) and the wanted
/// tags' catalog row and value, kept together, each frame serialized
/// whole (envelope, catalog and values) at most
/// [`MAX_VALUES_FRAME_BYTES`]. A tag too large for a frame on its own is
/// left out, and `lastError` says [`FRAME_TOO_LARGE`] in every part.
fn snapshot_frames(
    mut head: ValuesSnapshotMessage,
    tags: Vec<(Option<CatalogTag>, Option<ValueEntry>)>,
) -> Vec<ValuesSnapshotMessage> {
    let feed_error = head.last_error.take();
    let with_notice = Some(match &feed_error {
        Some(error) => format!("{error}, {FRAME_TOO_LARGE}"),
        None => FRAME_TOO_LARGE.to_owned(),
    });
    // The envelope at its largest: the longer error and part numbers.
    head.last_error.clone_from(&with_notice);
    head.part = u32::MAX;
    head.parts = u32::MAX;
    let budget = frame_budget(&ValuesMessage::Snapshot(Box::new(head.clone())));
    let items = tags
        .into_iter()
        .map(|(row, entry)| {
            let size = row.as_ref().map_or(0, item_bytes) + entry.as_ref().map_or(0, item_bytes);
            ((row, entry), size)
        })
        .collect();
    let (parts, dropped) = pack(items, budget);
    head.last_error = if dropped > 0 { with_notice } else { feed_error };
    let count = parts.len().max(1);
    let total = u32::try_from(count).unwrap_or(u32::MAX);
    let mut parts = parts.into_iter();
    (0..count)
        .map(|i| {
            let mut frame = head.clone();
            frame.part = u32::try_from(i).unwrap_or(u32::MAX);
            frame.parts = total;
            for (row, entry) in parts.next().unwrap_or_default() {
                if let (Some(row), Some(catalog)) = (row, frame.catalog.as_mut()) {
                    catalog.tags.push(row);
                }
                if let (Some(entry), Some(values)) = (entry, frame.values.as_mut()) {
                    values.values.push(entry);
                }
            }
            frame
        })
        .collect()
}

/// The bytes left for rows in a frame whose envelope (with empty rows) is
/// `head`.
fn frame_budget(head: &ValuesMessage) -> usize {
    let envelope = serde_json::to_vec(head).map_or(MAX_VALUES_FRAME_BYTES, |b| b.len());
    MAX_VALUES_FRAME_BYTES.saturating_sub(envelope)
}

/// The bytes one row adds to an array: itself and a comma.
fn item_bytes<T: Serialize>(item: &T) -> usize {
    serde_json::to_vec(item).map_or(MAX_VALUES_FRAME_BYTES, |b| b.len()) + 1
}

/// Packs items of the given sizes into parts of at most `budget` bytes, in
/// order. An item over the budget on its own is left out; returns the parts
/// and how many were left out.
fn pack<T>(items: Vec<(T, usize)>, budget: usize) -> (Vec<Vec<T>>, usize) {
    let mut parts = Vec::new();
    let mut part = Vec::new();
    let mut size = 0;
    let mut dropped = 0;
    for (item, bytes) in items {
        if bytes > budget {
            dropped += 1;
            continue;
        }
        if !part.is_empty() && size + bytes > budget {
            parts.push(std::mem::take(&mut part));
            size = 0;
        }
        size += bytes;
        part.push(item);
    }
    if !part.is_empty() {
        parts.push(part);
    }
    (parts, dropped)
}

// ---- the Hub subscription ----

/// One Hub subscription of the manager.
struct Sub {
    number: u64,
    epoch: u64,
    tags: BTreeSet<String>,
    feed: Box<dyn HubFeed>,
    state: watch::Receiver<HubFeedState>,
    started: Instant,
    // The link generation the subscription is bound to.
    hub_generation: u64,
    // Set when the link generation moved on while the subscription had a
    // snapshot: that SDK generation (and older) may be the old Hub's, so
    // only a later one is handed out.
    stale_up_to: Option<u64>,
    // When the SDK's worker was first seen ended (see [`restart_wait`]).
    ended_at: Option<Instant>,
}

/// Whether the SDK's worker of a subscription has ended, and so how long
/// to wait before it is started again with the same tags; `None` while the
/// worker goes on by itself.
///
/// As banto-tagclient (`worker.rs` `run_supervisor`) has it, the worker
/// returns, and never connects again, only in two states:
/// - `Unauthorized`: the Hub refused the key (401/403 or close 1008). A
///   tripped key (`KeyTripped`), an unexplained 1008
///   (`CredentialRejected`) or a plain refusal (`Unauthorized`) can come
///   back with the same key once an administrator clears it
///   (banto-hub-client-bootstrap §10.5): started again after
///   [`RETRY_DELAY`]. A revoked, expired or unknown key, or a bad secret,
///   never does: only a new key helps, so after
///   [`GONE_KEY_RETRY_DELAY`].
/// - `Stopped` with an error: a terminal, non-retryable error. `Stopped`
///   without one is the state before the worker starts (§10.5), not an
///   end.
///
/// `Connecting`, `Handshaking`, `Live`, `Unbound`, `Rebinding` and
/// `Reconnecting` are the worker's own: it reconnects with its backoff and
/// rebinds from the catalog itself, and starting it again would only fight
/// that.
fn restart_wait(state: &HubFeedState) -> Option<Duration> {
    match state.connection {
        TagClientConnectionState::Unauthorized => Some(match state.last_error {
            Some(
                ErrorKind::KeyRevoked
                | ErrorKind::KeyExpired
                | ErrorKind::KeyNotFound
                | ErrorKind::InvalidSecret,
            ) => GONE_KEY_RETRY_DELAY,
            _ => RETRY_DELAY,
        }),
        TagClientConnectionState::Stopped if state.last_error.is_some() => Some(RETRY_DELAY),
        _ => None,
    }
}

impl Sub {
    fn sdk_generation(&self) -> Option<u64> {
        self.state.borrow().snapshot.as_ref().map(|s| s.generation)
    }

    /// Follows the link's generation: a move unbinds the values the
    /// subscription has until a later SDK generation comes.
    fn rebind(&mut self, generation: u64) {
        let sdk = self.sdk_generation();
        if self.hub_generation != generation {
            self.hub_generation = generation;
            if sdk.is_some() {
                self.stale_up_to = sdk;
            }
        }
        if let (Some(up_to), Some(sdk)) = (self.stale_up_to, sdk) {
            if sdk > up_to {
                self.stale_up_to = None;
            }
        }
    }

    /// Whether its values are of the link's Hub.
    fn bound(&self) -> bool {
        self.stale_up_to.is_none()
    }

    fn live(&self) -> bool {
        let state = self.state.borrow();
        state.connection == TagClientConnectionState::Live
            && state
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.values.is_some())
    }

    /// Whether the SDK's worker has ended: it is started again once
    /// [`Manager::retry_at`] is over.
    fn ended(&self) -> bool {
        self.ended_at.is_some()
    }

    /// Notes the worker's end the first time it is seen, and the wait
    /// before the start again.
    fn note_end(&mut self, now: Instant) -> Option<Instant> {
        if self.ended_at.is_some() {
            return None;
        }
        let wait = restart_wait(&self.state.borrow())?;
        self.ended_at = Some(now);
        Some(now + wait)
    }

    fn stop(self) {
        tokio::spawn(self.feed.stop());
    }
}

/// A checked SDK generation: the subscription, its SDK generation and the
/// link generation and epoch the status read named the Hub in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Checked {
    sub: u64,
    sdk_generation: u64,
    hub_generation: u64,
    epoch: u64,
}

type CheckFuture = Pin<Box<dyn Future<Output = (u64, u64, Option<(u64, u64)>)> + Send>>;

#[derive(Default)]
struct Manager {
    subs: u64,
    active: Option<Sub>,
    pending: Option<Sub>,
    // The wanted union differs from the subscription's since.
    dirty_since: Option<Instant>,
    retry_at: Option<Instant>,
    // The link generation `retry_at` was set under: a wait for the old
    // Hub's key (or failure) is not kept for another Hub.
    retry_gen: u64,
    checked: Option<Checked>,
    // The (subscription, SDK generation) whose check failed, until when.
    check_failed: Option<(u64, u64, Instant)>,
    checking: Option<(u64, u64)>,
    // Why the last subscription could not start.
    failure: Option<String>,
    // The reader's epoch the last loop saw.
    epoch: u64,
}

/// The manager of the Hub subscription: keeps it on the wanted union and
/// publishes the feed. Ends when the core is gone.
async fn manage(shared: Weak<Shared>) {
    let mut link_rx = match shared.upgrade() {
        Some(shared) => shared.hub_side().link_watch(),
        None => return,
    };
    let mut m = Manager::default();
    let mut check: Option<CheckFuture> = None;
    loop {
        let Some(strong) = shared.upgrade() else {
            return;
        };
        if strong.running().is_err() {
            return;
        }
        let now = Instant::now();
        let link_now = link_rx.borrow_and_update().clone();
        let hub = strong.values();
        let (desired, grace_ends) = hub.lock().desired(hub.grace, now);
        // A worker end not seen yet is noted before the subscription follows
        // the link: its wait belongs to the Hub it ended on, and is dropped
        // below when that is not the link's Hub any more.
        if let Some(sub) = m.pending.as_mut().or(m.active.as_mut()) {
            if let Some(at) = sub.note_end(now) {
                m.retry_at = Some(m.retry_at.map_or(at, |retry| retry.max(at)));
                m.retry_gen = sub.hub_generation;
            }
        }
        for sub in [m.active.as_mut(), m.pending.as_mut()]
            .into_iter()
            .flatten()
        {
            sub.rebind(link_now.link.generation);
        }
        if m.retry_at.is_some() && m.retry_gen != link_now.link.generation {
            // Another Hub: its start is not held back by the old one's wait.
            m.retry_at = None;
        }
        if link_now.epoch != m.epoch {
            // Another reader: a failed start is tried again at once.
            m.epoch = link_now.epoch;
            m.retry_at = None;
            m.failure = None;
        }

        // A replaced reader: start again with the new one at once.
        let stale = |sub: &Option<Sub>| sub.as_ref().is_some_and(|s| s.epoch != link_now.epoch);
        if stale(&m.active) || stale(&m.pending) {
            if let Some(sub) = m.active.take() {
                sub.stop();
            }
            if let Some(sub) = m.pending.take() {
                sub.stop();
            }
            m.retry_at = None;
            m.dirty_since = Some(now.checked_sub(RESUBSCRIBE_DELAY).unwrap_or(now));
        }

        // A new subscription goes live (or ran out of time): it replaces
        // the old one.
        if let Some(pending) = &m.pending {
            let gone_old = m.active.as_ref().is_none_or(|a| !a.live());
            if pending.live() || gone_old || pending.started + SWITCH_LIMIT <= now {
                if let Some(old) = m.active.take() {
                    old.stop();
                }
                m.active = m.pending.take();
            }
        }

        // Wanted back as the live subscription has it: the new one is not
        // needed.
        if m.pending.is_some()
            && m.active
                .as_ref()
                .is_some_and(|a| a.tags == desired && a.bound() && !a.ended())
        {
            if let Some(pending) = m.pending.take() {
                pending.stop();
            }
        }

        // The SDK's worker ended (a refused key, a terminal error): the
        // same tags are subscribed again once the retry wait is over.
        if let Some(sub) = m.pending.as_mut().or(m.active.as_mut()) {
            if let Some(at) = sub.note_end(now) {
                m.retry_at = Some(m.retry_at.map_or(at, |retry| retry.max(at)));
                m.retry_gen = sub.hub_generation;
            }
        }

        // The wanted union moved away from the subscription, or the Hub
        // did (at once: its values are not handed out meanwhile), or its
        // worker ended.
        let target = m.pending.as_ref().or(m.active.as_ref());
        let unbound = target.is_some_and(|s| !s.bound());
        let ended = target.is_some_and(Sub::ended);
        let in_step = target.map_or(desired.is_empty(), |s| {
            s.tags == desired && s.bound() && !s.ended()
        });
        if !in_step {
            let since = *m.dirty_since.get_or_insert(if unbound || ended {
                now.checked_sub(RESUBSCRIBE_DELAY).unwrap_or(now)
            } else {
                now
            });
            let due = since + RESUBSCRIBE_DELAY <= now && m.retry_at.is_none_or(|at| at <= now);
            if due {
                m.dirty_since = None;
                m.retry_at = None;
                if let Some(old) = m.pending.take() {
                    old.stop();
                }
                m.failure = None;
                if desired.is_empty() {
                    if let Some(old) = m.active.take() {
                        old.stop();
                    }
                } else {
                    match strong.hub_side().reader() {
                        Some((reader, epoch)) => {
                            // Outside every lock: the start spawns the
                            // subscription's task.
                            let tags: Vec<String> = desired.iter().cloned().collect();
                            match reader.subscribe(tags) {
                                Ok(feed) => {
                                    m.subs += 1;
                                    let sub = Sub {
                                        number: m.subs,
                                        epoch,
                                        tags: desired.clone(),
                                        state: feed.state(),
                                        feed,
                                        started: now,
                                        hub_generation: link_now.link.generation,
                                        stale_up_to: None,
                                        ended_at: None,
                                    };
                                    if m.active.is_none() {
                                        m.active = Some(sub);
                                    } else {
                                        m.pending = Some(sub);
                                    }
                                }
                                Err(error) => {
                                    // A subscription still good for its
                                    // own tags goes on serving them: only
                                    // the replacement is tried again.
                                    if m.active.as_ref().is_some_and(|a| !a.bound()) {
                                        if let Some(old) = m.active.take() {
                                            old.stop();
                                        }
                                    }
                                    m.retry_at = Some(now + RETRY_DELAY);
                                    m.retry_gen = link_now.link.generation;
                                    m.dirty_since = Some(now);
                                    m.failure = Some(failure_reason(&error));
                                }
                            }
                        }
                        None => {
                            if let Some(old) = m.active.take() {
                                old.stop();
                            }
                            m.retry_at = Some(now + RETRY_DELAY);
                            m.retry_gen = link_now.link.generation;
                            m.dirty_since = Some(now);
                        }
                    }
                }
            }
        } else {
            m.dirty_since = None;
        }

        // Publish, or check the SDK generation first.
        if let Some(failed) = m.check_failed {
            if failed.2 <= now {
                m.check_failed = None;
            }
        }
        if m.active.is_none() {
            let mut feed = Feed::initial(link_now.link.clone());
            feed.last_error = m.failure.clone();
            publish(hub, feed);
        } else if let Some(active) = &m.active {
            match feed_of(active, &link_now, &m) {
                Publish::Now(feed) => publish(hub, feed),
                Publish::AfterCheck(sub, sdk_generation) => {
                    if m.checking != Some((sub, sdk_generation)) {
                        m.checking = Some((sub, sdk_generation));
                        let shared = Arc::clone(&strong);
                        check = Some(Box::pin(async move {
                            let answer = hub_read::checked_hub(&shared)
                                .await
                                .ok()
                                .map(|(_, generation, epoch)| (generation, epoch));
                            (sub, sdk_generation, answer)
                        }));
                    }
                }
            }
        }

        // Wait for the next thing to do.
        let wake_at = wake_at(&m, grace_ends);
        let active_rx = m.active.as_mut().map(|s| &mut s.state);
        let pending_rx = m.pending.as_mut().map(|s| &mut s.state);
        let hub_wake = &hub.wake;
        tokio::select! {
            () = hub_wake.notified() => {}
            changed = link_rx.changed() => {
                if changed.is_err() {
                    return;
                }
            }
            () = state_changed(active_rx) => {}
            () = state_changed(pending_rx) => {}
            answer = maybe(&mut check) => {
                check = None;
                let (sub, sdk_generation, answer) = answer;
                m.checking = None;
                match answer {
                    Some((hub_generation, epoch)) => {
                        m.checked = Some(Checked { sub, sdk_generation, hub_generation, epoch });
                    }
                    None => {
                        m.check_failed = Some((sub, sdk_generation, Instant::now() + RETRY_DELAY));
                    }
                }
            }
            () = sleep_until(wake_at) => {}
        }
    }
}

/// When the manager has something to do by the clock: the grace's end,
/// the start of a subscription (once both the delay and the retry wait are
/// over, so the later of the two), the switch's limit and the check's retry.
fn wake_at(m: &Manager, grace_ends: Option<Instant>) -> Option<Instant> {
    let start = m.dirty_since.map(|since| {
        let after_delay = since + RESUBSCRIBE_DELAY;
        m.retry_at
            .map_or(after_delay, |retry| retry.max(after_delay))
    });
    [
        grace_ends,
        start,
        m.pending.as_ref().map(|p| p.started + SWITCH_LIMIT),
        m.check_failed.map(|failed| failed.2),
    ]
    .into_iter()
    .flatten()
    .min()
}

enum Publish {
    Now(Feed),
    /// The SDK generation must be checked against the Hub first; the feed
    /// published before stays meanwhile.
    AfterCheck(u64, u64),
}

/// The feed of the active subscription under the link `link_now`.
fn feed_of(active: &Sub, link_now: &hub_read::LinkNow, m: &Manager) -> Publish {
    let state = active.state.borrow().clone();
    let link = &link_now.link;
    let mut feed = Feed {
        seq: 0,
        stopped: false,
        link: link.clone(),
        sub: active.number,
        sdk_generation: state.snapshot.as_ref().map(|s| s.generation),
        connection: Some(state.connection),
        last_error: state.last_error.map(|kind| kind.as_str().to_owned()),
        current: None,
    };
    let Some(snapshot) = state
        .snapshot
        .filter(|_| link.state == HubLinkState::Connected)
    else {
        return Publish::Now(feed);
    };
    if !active.bound() {
        // The values may be the old Hub's: none until the new one's come.
        return Publish::Now(feed);
    }
    let checked = Checked {
        sub: active.number,
        sdk_generation: snapshot.generation,
        hub_generation: link.generation,
        epoch: link_now.epoch,
    };
    if m.checked == Some(checked) {
        feed.current = Some(Arc::new(Current::new(
            Arc::clone(&snapshot.catalog),
            snapshot.values.clone(),
        )));
        return Publish::Now(feed);
    }
    if m.check_failed.is_some_and(|(sub, generation, _)| {
        sub == active.number && generation == snapshot.generation
    }) {
        // The check failed: no values until it is tried again.
        return Publish::Now(feed);
    }
    Publish::AfterCheck(active.number, snapshot.generation)
}

fn failure_reason(error: &HubReadError) -> String {
    match error {
        HubReadError::Unreachable(reason) | HubReadError::KeyInvalid(reason) => reason.clone(),
        HubReadError::NoConnection => "no_connection".to_owned(),
    }
}

fn publish(hub: &ValuesHub, mut feed: Feed) {
    hub.feed.send_if_modified(|now| {
        if now.stopped || same_feed(now, &feed) {
            return false;
        }
        feed.seq = now.seq + 1;
        *now = Arc::new(feed);
        let _ = hub.states.send(TapView(Arc::clone(now)));
        true
    });
}

fn same_feed(a: &Feed, b: &Feed) -> bool {
    let same_current = match (&a.current, &b.current) {
        (None, None) => true,
        (Some(x), Some(y)) => {
            Arc::ptr_eq(&x.catalog, &y.catalog)
                && match (&x.values, &y.values) {
                    (None, None) => true,
                    (Some(p), Some(q)) => Arc::ptr_eq(p, q),
                    _ => false,
                }
        }
        _ => false,
    };
    same_current
        && a.link == b.link
        && a.sub == b.sub
        && a.sdk_generation == b.sdk_generation
        && a.connection == b.connection
        && a.last_error == b.last_error
}

async fn state_changed(rx: Option<&mut watch::Receiver<HubFeedState>>) {
    match rx {
        Some(rx) => {
            if rx.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
        }
        None => std::future::pending().await,
    }
}

async fn maybe<T>(future: &mut Option<Pin<Box<dyn Future<Output = T> + Send>>>) -> T {
    match future {
        Some(future) => future.await,
        None => std::future::pending().await,
    }
}

async fn sleep_until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_link() -> HubLink {
        HubLink {
            state: HubLinkState::Connected,
            hub_id: Some("hub-a".into()),
            generation: 1,
        }
    }

    fn row(name: &str) -> CatalogTag {
        serde_json::from_value(serde_json::json!({
            "external_name": name, "tag_key": format!("c.g.{name}"), "ids": [1, 1, 1],
            "connection": "c", "group": "g", "name": name, "address": "D100",
            "data_type": "f32", "unit": null, "decimals": 1, "period_ms": 1000,
            "enabled": true, "writable": true, "tag_kind": "device", "expression": null,
            "retain": false, "simulation": false, "configured_simulation": false,
            "effective_simulation": false, "value_source": "real",
        }))
        .expect("a row")
    }

    fn entry(name: &str) -> ValueEntry {
        serde_json::from_value(serde_json::json!({
            "tag": name, "v": 1.5, "q": "good", "t": 1000, "value_source": "real",
        }))
        .expect("an entry")
    }

    fn head(last_error: Option<&str>) -> ValuesSnapshotMessage {
        let link = HubLink {
            state: crate::HubLinkState::Connected,
            hub_id: Some("hub-a".into()),
            generation: 1,
        };
        ValuesSnapshotMessage {
            instance_id: serde_json::from_value(serde_json::json!(
                "00000000-0000-4000-8000-000000000000"
            ))
            .expect("an instance id"),
            hub_id: link.hub_id.clone(),
            hub_generation: 1,
            snapshot_seq: 1,
            part: 0,
            parts: 1,
            link,
            connection: Some("live".into()),
            last_error: last_error.map(str::to_owned),
            catalog: Some(ValuesCatalog {
                revision: 3,
                run_id: Some(1),
                collection_mode: CollectionMode::Configured,
                tags: Vec::new(),
            }),
            values: Some(ValuesSnapshot {
                revision: 3,
                t: 1000,
                run_id: Some(1),
                collection_mode: CollectionMode::Configured,
                values: Vec::new(),
            }),
        }
    }

    fn frame_bytes(frame: &ValuesSnapshotMessage) -> usize {
        serde_json::to_vec(&ValuesMessage::Snapshot(Box::new(frame.clone())))
            .expect("serialized")
            .len()
    }

    /// Long tag names make both the catalog rows and the values large, so
    /// neither array alone fits the bound, nor do they together.
    #[tokio::test]
    async fn a_tap_gets_every_state_in_order_and_is_told_of_a_gap() {
        let dir = std::env::temp_dir().join(format!("scada-tap-{}", uuid::Uuid::now_v7()));
        let core = crate::ServerCore::start(crate::ServerConfig::new(&dir)).unwrap();
        // No manager: only what is published here.
        let hub = ValuesHub::new(Duration::ZERO, test_link());
        let mut tap = ValuesTap {
            shared: Arc::clone(&core.shared),
            id: 0,
            states: hub.states.subscribe(),
            last: None,
        };
        let state = |sub: u64| Feed {
            sub,
            ..Feed::initial(test_link())
        };
        for sub in [1, 2, 1] {
            publish(&hub, state(sub));
        }
        for (seq, sub) in [(1, 1), (2, 2), (3, 1)] {
            let TapNext::State(view) = tap.next().await else {
                panic!("a state");
            };
            assert_eq!((view.seq(), view.0.sub), (seq, sub));
        }
        for sub in 0..TAP_BACKLOG as u64 + 1 {
            publish(&hub, state(sub + 10));
        }
        assert!(matches!(tap.next().await, TapNext::Gap));
        assert!(tap.last().is_none());
        assert!(matches!(tap.next().await, TapNext::State(view) if view.seq() == 5));
        hub.close();
        // The close drops one more state, then the rest come.
        while !matches!(tap.next().await, TapNext::Ended) {}
        drop(tap);
        core.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn values_follow_only_within_a_stretch_or_a_replaced_subscription() {
        let now = TapSource::of(1, 1, 101);
        assert!(now.continues_in(&now) && !now.switched(&now));
        // Replaced for other tags.
        let replaced = TapSource::of(1, 2, 102);
        assert!(now.continues_in(&replaced) && now.switched(&replaced));
        // Reconnected, and the Hub met again.
        assert!(!now.continues_in(&TapSource::of(1, 1, 102)));
        assert!(!now.continues_in(&TapSource::of(2, 2, 102)));
    }

    #[test]
    fn a_snapshot_with_large_catalog_and_values_frames_under_the_bound_whole() {
        let names: Vec<String> = (0..1000).map(|i| format!("{i:06}").repeat(200)).collect();
        let tags: Vec<_> = names
            .iter()
            .map(|name| (Some(row(name)), Some(entry(name))))
            .collect();
        let rows_bytes = serde_json::to_vec(&tags.iter().map(|t| &t.0).collect::<Vec<_>>())
            .unwrap()
            .len();
        let values_bytes = serde_json::to_vec(&tags.iter().map(|t| &t.1).collect::<Vec<_>>())
            .unwrap()
            .len();
        assert!(rows_bytes > MAX_VALUES_FRAME_BYTES && values_bytes > MAX_VALUES_FRAME_BYTES);

        let frames = snapshot_frames(head(None), tags.clone());
        assert!(frames.len() > 2);
        for (i, frame) in frames.iter().enumerate() {
            assert!(frame_bytes(frame) <= MAX_VALUES_FRAME_BYTES);
            assert_eq!(frame.part as usize, i);
            assert_eq!(frame.parts as usize, frames.len());
            assert_eq!(frame.last_error, None);
        }
        // Put back together, the frames are the rows and values sent.
        let rows: Vec<CatalogTag> = frames
            .iter()
            .flat_map(|f| f.catalog.as_ref().unwrap().tags.clone())
            .collect();
        let values: Vec<ValueEntry> = frames
            .iter()
            .flat_map(|f| f.values.as_ref().unwrap().values.clone())
            .collect();
        assert_eq!(
            rows,
            tags.iter()
                .map(|t| t.0.clone().unwrap())
                .collect::<Vec<_>>()
        );
        assert_eq!(
            values,
            tags.iter()
                .map(|t| t.1.clone().unwrap())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_tag_too_large_for_a_frame_alone_is_left_out_and_said_in_last_error() {
        let huge = "x".repeat(MAX_VALUES_FRAME_BYTES / 2);
        let tags = vec![
            (Some(row("T1")), Some(entry("T1"))),
            (Some(row(&huge)), Some(entry(&huge))),
            (Some(row("T3")), Some(entry("T3"))),
        ];
        let frames = snapshot_frames(head(Some("transport")), tags);
        assert_eq!(frames.len(), 1);
        let frame = &frames[0];
        assert!(frame_bytes(frame) <= MAX_VALUES_FRAME_BYTES);
        assert_eq!(
            frame.last_error.as_deref(),
            Some("transport, frame_too_large")
        );
        let names: Vec<&str> = frame
            .catalog
            .as_ref()
            .unwrap()
            .tags
            .iter()
            .map(|t| t.external_name.as_str())
            .collect();
        assert_eq!(names, ["T1", "T3"]);
        let names: Vec<&str> = frame
            .values
            .as_ref()
            .unwrap()
            .values
            .iter()
            .map(|e| e.tag.as_str())
            .collect();
        assert_eq!(names, ["T1", "T3"]);
    }

    #[test]
    fn a_failed_start_wakes_the_manager_after_the_retry_wait_not_before() {
        let now = Instant::now();
        let m = Manager {
            dirty_since: Some(now),
            retry_at: Some(now + RETRY_DELAY),
            ..Manager::default()
        };
        assert_eq!(wake_at(&m, None), Some(now + RETRY_DELAY));
        // Without a retry wait, the delay alone.
        let m = Manager {
            dirty_since: Some(now),
            ..Manager::default()
        };
        assert_eq!(wake_at(&m, None), Some(now + RESUBSCRIBE_DELAY));
        // The grace's end still comes first.
        let m = Manager {
            dirty_since: Some(now),
            retry_at: Some(now + RETRY_DELAY),
            ..Manager::default()
        };
        let grace = now + Duration::from_secs(1);
        assert_eq!(wake_at(&m, Some(grace)), Some(grace));
    }

    #[test]
    fn the_grace_never_grows_the_union_beyond_the_server_bound() {
        let now = Instant::now();
        let mut wants = Wants::default();
        for i in 0..MAX_SERVER_WANTED_TAGS {
            wants.counts.insert(format!("w{i}"), 1);
        }
        wants.unwanted.insert("gone".into(), now);
        let (desired, next) = wants.desired(UNWANTED_TAG_GRACE, now);
        assert_eq!(desired.len(), MAX_SERVER_WANTED_TAGS);
        assert!(next.is_none());
    }
}
