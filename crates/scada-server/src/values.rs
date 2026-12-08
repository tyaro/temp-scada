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
    CatalogSnapshot, CatalogTag, CollectionMode, TagClientConnectionState, ValueEntry,
    ValuesSnapshot,
};
use serde::{Deserialize, Serialize};
use tokio::sync::{watch, Notify};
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

/// The largest frame the server sends; a larger snapshot or change is
/// split.
pub const MAX_VALUES_FRAME_BYTES: usize = 1 << 20;

/// How long a new subscription may take to go live before it replaces the
/// old one anyway, so that no more than two live at once for long.
pub const SWITCH_LIMIT: Duration = HUB_QUERY_TIMEOUT;

/// Room left in a frame for everything but the rows.
const FRAME_HEADER_BYTES: usize = 4096;

/// After a subscription could not start, or the check of an SDK
/// generation failed, the next try waits this long.
const RETRY_DELAY: Duration = HUB_WATCH_INTERVAL;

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
    /// The Hub subscription's last error (banto's `ErrorKind` name).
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
            *feed = Arc::new(next);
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

fn too_many(message: String) -> ServerError {
    ServerError::new(ErrorCode::TooManyTags, message)
}

/// Opens one terminal's values subscription, starting the relay's
/// manager on the current Tokio runtime the first time.
pub(crate) fn open(shared: &Arc<Shared>) -> Result<ValuesSession, ServerError> {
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
    let id = {
        let mut wants = hub.lock();
        if wants.closed {
            return Err(ServerError::stopped());
        }
        wants.next_session += 1;
        let id = wants.next_session;
        wants.sessions.insert(id, Arc::default());
        id
    };
    Ok(ValuesSession {
        shared: Arc::clone(shared),
        id,
        feed: hub.feed.subscribe(),
        wanted: Arc::default(),
        fresh: true,
        sent_key: None,
        snapshot_seq: 0,
        hub_generation: 0,
        sent: HashMap::new(),
        last_send: None,
        outbox: VecDeque::new(),
    })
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
    // What the terminal holds of each wanted tag.
    sent: HashMap<String, ValueEntry>,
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
    pub(crate) fn refuse(&mut self, error: ServerError) {
        self.outbox.push_back(ValuesMessage::Refused(ValuesRefused {
            code: error.code,
            message: error.message,
        }));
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
        let current = feed.current.as_deref();
        let rows: Vec<CatalogTag> = current
            .map(|c| {
                self.wanted
                    .iter()
                    .filter_map(|tag| c.row(tag))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let entries: Vec<ValueEntry> = current
            .map(|c| {
                self.wanted
                    .iter()
                    .filter_map(|tag| c.entry(tag))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        for entry in &entries {
            self.sent.insert(entry.tag.clone(), entry.clone());
        }
        let row_parts = split(rows);
        let entry_parts = split(entries);
        let parts = row_parts.len().max(entry_parts.len()).max(1);
        let mut row_parts = row_parts.into_iter();
        let mut entry_parts = entry_parts.into_iter();
        for part in 0..parts {
            let catalog = current.map(|c| ValuesCatalog {
                revision: c.catalog.revision,
                run_id: c.catalog.run_id,
                collection_mode: c.catalog.collection_mode.clone(),
                tags: row_parts.next().unwrap_or_default(),
            });
            let values = current
                .and_then(|c| c.values.as_deref())
                .map(|v| ValuesSnapshot {
                    revision: v.revision,
                    t: v.t,
                    run_id: v.run_id,
                    collection_mode: v.collection_mode.clone(),
                    values: entry_parts.next().unwrap_or_default(),
                });
            self.outbox
                .push_back(ValuesMessage::Snapshot(Box::new(ValuesSnapshotMessage {
                    instance_id: self.shared.instance_id(),
                    hub_id: feed.link.hub_id.clone(),
                    hub_generation: feed.link.generation,
                    snapshot_seq: self.snapshot_seq,
                    part: u32::try_from(part).unwrap_or(u32::MAX),
                    parts: u32::try_from(parts).unwrap_or(u32::MAX),
                    link: feed.link.clone(),
                    connection: feed.connection.map(|c| c.to_string()),
                    last_error: feed.last_error.clone(),
                    catalog,
                    values,
                })));
        }
    }

    fn put_changes(&mut self, changes: Vec<ValueEntry>) {
        for entry in &changes {
            self.sent.insert(entry.tag.clone(), entry.clone());
        }
        for values in split(changes) {
            self.outbox.push_back(ValuesMessage::Values(ValuesChange {
                instance_id: self.shared.instance_id(),
                hub_generation: self.hub_generation,
                snapshot_seq: self.snapshot_seq,
                values,
            }));
        }
    }
}

/// Splits rows into frames of at most [`MAX_VALUES_FRAME_BYTES`].
fn split<T: Serialize>(rows: Vec<T>) -> Vec<Vec<T>> {
    let budget = MAX_VALUES_FRAME_BYTES - FRAME_HEADER_BYTES;
    let mut parts = Vec::new();
    let mut part = Vec::new();
    let mut size = 0;
    for row in rows {
        let bytes = serde_json::to_vec(&row).map_or(0, |b| b.len()) + 1;
        if !part.is_empty() && size + bytes > budget {
            parts.push(std::mem::take(&mut part));
            size = 0;
        }
        size += bytes;
        part.push(row);
    }
    if !part.is_empty() {
        parts.push(part);
    }
    parts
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
}

impl Sub {
    fn live(&self) -> bool {
        let state = self.state.borrow();
        state.connection == TagClientConnectionState::Live
            && state
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.values.is_some())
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
        if m.pending.is_some() && m.active.as_ref().is_some_and(|a| a.tags == desired) {
            if let Some(pending) = m.pending.take() {
                pending.stop();
            }
        }

        // The wanted union moved away from the subscription.
        let target = m.pending.as_ref().or(m.active.as_ref()).map(|s| &s.tags);
        let empty = BTreeSet::new();
        if target.unwrap_or(&empty) != &desired {
            let since = *m.dirty_since.get_or_insert(now);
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
                                    };
                                    if m.active.is_none() {
                                        m.active = Some(sub);
                                    } else {
                                        m.pending = Some(sub);
                                    }
                                }
                                Err(error) => {
                                    if let Some(old) = m.active.take() {
                                        old.stop();
                                    }
                                    m.retry_at = Some(now + RETRY_DELAY);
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
        let mut wake_at: Option<Instant> = None;
        let mut at = |instant: Option<Instant>| {
            if let Some(instant) = instant {
                wake_at = Some(wake_at.map_or(instant, |w: Instant| w.min(instant)));
            }
        };
        at(grace_ends);
        at(m.dirty_since.map(|since| since + RESUBSCRIBE_DELAY));
        at(m.retry_at);
        at(m.pending.as_ref().map(|p| p.started + SWITCH_LIMIT));
        at(m.check_failed.map(|failed| failed.2));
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

fn publish(hub: &ValuesHub, feed: Feed) {
    hub.feed.send_if_modified(|now| {
        if now.stopped || same_feed(now, &feed) {
            return false;
        }
        *now = Arc::new(feed);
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

    #[test]
    fn a_large_set_is_split_under_the_frame_bound() {
        let rows: Vec<String> = (0..300).map(|i| format!("{i:08}").repeat(500)).collect();
        let parts = split(rows);
        assert!(parts.len() > 1);
        for part in &parts {
            assert!(serde_json::to_vec(part).unwrap().len() < MAX_VALUES_FRAME_BYTES);
        }
        assert_eq!(parts.iter().map(Vec::len).sum::<usize>(), 300);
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
