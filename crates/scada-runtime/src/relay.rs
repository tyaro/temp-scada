//! The Runtime's read through the server's values relay (PR-R3, terminal
//! connection design §3, §7.1 の 1・2): the server's snapshots and changes
//! are rebuilt into the SDK's shape ([`GenerationSnapshot`]) and projected
//! by the same code as the direct read. The bindings are resolved here,
//! against the terminal's own Project.
//!
//! The wire belongs to `scada-server`; this crate takes its messages in a
//! neutral form ([`RelayMessage`]) so it does not depend on the server.
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use banto_tagclient::{
    resolve_bindings, BindingResolution, CatalogSnapshot, GenerationSnapshot, ValueEntry,
    ValuesSnapshot,
};
use scada_model::Project;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::host::{publish_if_current, ReadPlan};
use crate::{ReadHostFrame, ReadHub, ReadInput, ReadSession, ReadSlotPlanError};

/// The wait before the values subscription is opened again after it ended
/// or could not be opened.
pub const RELAY_RETRY_DELAY: Duration = Duration::from_secs(2);

/// `lastError` while the server cannot be reached; `scada-server`'s code.
pub const RELAY_UNREACHABLE: &str = "unreachable";
/// `lastError` once the server ended the subscription (it stopped).
pub const RELAY_SERVER_STOPPED: &str = "server_stopped";

/// One frame of the server's values subscription (`GET /api/v1/values`).
#[derive(Clone, Debug, PartialEq)]
pub enum RelayMessage {
    Snapshot(Box<RelaySnapshot>),
    Values(RelayValues),
    /// The server did not take the wanted tags (`too_many_tags`, ...).
    Refused {
        code: String,
    },
}

/// One part of a server snapshot (`type: snapshot`).
#[derive(Clone, Debug, PartialEq)]
pub struct RelaySnapshot {
    pub instance_id: String,
    pub hub_id: Option<String>,
    pub hub_generation: u64,
    pub snapshot_seq: u64,
    pub part: u32,
    pub parts: u32,
    /// The server's link to its Hub (`link.state`: `connected`,
    /// `unreachable`, `key_invalid`, ...).
    pub link: String,
    /// The server's Hub subscription (banto's connection name).
    pub connection: Option<String>,
    pub last_error: Option<String>,
    pub catalog: Option<CatalogSnapshot>,
    pub values: Option<ValuesSnapshot>,
}

/// Changes since the last frame (`type: values`).
#[derive(Clone, Debug, PartialEq)]
pub struct RelayValues {
    pub instance_id: String,
    pub hub_generation: u64,
    pub snapshot_seq: u64,
    pub values: Vec<ValueEntry>,
}

pub type RelayFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// One opened values subscription. Errors are the server's error codes.
pub trait RelayStream: Send {
    /// Sends the whole set of wanted tags.
    fn want(&mut self, tags: Vec<String>) -> RelayFuture<'_, Result<(), String>>;
    /// The next frame; `Ok(None)` once the subscription ended.
    fn next(&mut self) -> RelayFuture<'_, Result<Option<RelayMessage>, String>>;
}

/// Opens a values subscription to this terminal's server.
pub trait RelayOpen: Send + Sync + 'static {
    fn open(&self) -> RelayFuture<'_, Result<Box<dyn RelayStream>, String>>;
}

/// What was applied last, of one server start, Hub generation and snapshot.
struct Held {
    instance_id: String,
    hub_generation: u64,
    snapshot_seq: u64,
    hub: ReadHub,
    connection: String,
    last_error: Option<String>,
    snapshot: Option<GenerationSnapshot>,
}

/// The relay's state machine, without the transport: each message gives
/// the frames to show, in order. Values are shown only from a whole
/// snapshot (every `part`) and from changes of that same snapshot; a new
/// server start (`instanceId`) or Hub generation shows a frame without
/// values first.
pub struct RelayRead {
    plan: Arc<ReadPlan>,
    session: ReadSession,
    held: Option<Held>,
    gathering: Vec<RelaySnapshot>,
    refused: bool,
    // The local generation of each applied snapshot with values: the
    // display requires a new one for each new catalog.
    generation: u64,
}

impl RelayRead {
    pub fn new(project: &Project) -> Result<Self, ReadSlotPlanError> {
        Ok(Self::with_plan(Arc::new(ReadPlan::new(project)?)))
    }

    fn with_plan(plan: Arc<ReadPlan>) -> Self {
        Self {
            plan,
            session: ReadSession::new(),
            held: None,
            gathering: Vec::new(),
            refused: false,
            generation: 0,
        }
    }

    pub fn session(&self) -> &ReadSession {
        &self.session
    }

    /// The tags (external names) to ask the server for: the whole set.
    pub fn wanted(&self) -> Vec<String> {
        self.plan
            .requests
            .iter()
            .map(|request| request.external_name.clone())
            .collect()
    }

    /// The frame before anything of the server came.
    pub fn connecting(&self) -> Arc<ReadHostFrame> {
        self.plan
            .pending_as(self.session.clone(), "connecting", None)
    }

    /// The subscription ended or could not be opened (`code`, the server's
    /// error code): the values held are dropped.
    pub fn lost(&mut self, code: &str) -> Arc<ReadHostFrame> {
        self.held = None;
        self.gathering.clear();
        self.refused = false;
        self.plan
            .pending_as(self.session.clone(), "reconnecting", Some(code.to_owned()))
    }

    /// The frames `message` makes, in the order to show them.
    pub fn apply(&mut self, message: RelayMessage) -> Vec<Arc<ReadHostFrame>> {
        match message {
            RelayMessage::Snapshot(part) => self.snapshot_part(*part),
            RelayMessage::Values(change) => self.change(change).into_iter().collect(),
            RelayMessage::Refused { code } => {
                // The server keeps the tags wanted before (none): nothing
                // it sends on this subscription is this Project's.
                self.refused = true;
                self.held = None;
                self.gathering.clear();
                vec![self
                    .plan
                    .pending_as(self.session.clone(), "stopped", Some(code))]
            }
        }
    }

    fn snapshot_part(&mut self, part: RelaySnapshot) -> Vec<Arc<ReadHostFrame>> {
        if self.refused {
            return Vec::new();
        }
        let mut frames = Vec::new();
        // Another server start or Hub generation: what is held is of the
        // old one. Show that first, before any part of the new one.
        if self.held.as_ref().is_some_and(|held| {
            held.instance_id != part.instance_id || held.hub_generation != part.hub_generation
        }) {
            self.held = None;
            frames.push(self.connecting());
        }
        if part.parts == 0 || part.part >= part.parts {
            self.gathering.clear();
            return frames;
        }
        if part.part == 0 {
            self.gathering.clear();
        } else if self.gathering.first().is_none_or(|first| {
            first.instance_id != part.instance_id
                || first.hub_generation != part.hub_generation
                || first.snapshot_seq != part.snapshot_seq
                || first.parts != part.parts
                || self.gathering.len() != part.part as usize
        }) {
            // A part out of its order: wait for the next whole snapshot.
            self.gathering.clear();
            return frames;
        }
        self.gathering.push(part);
        if self.gathering.len() == self.gathering[0].parts as usize {
            let whole = merge(std::mem::take(&mut self.gathering));
            frames.push(self.take(whole));
        }
        frames
    }

    fn take(&mut self, whole: RelaySnapshot) -> Arc<ReadHostFrame> {
        let hub = ReadHub {
            instance_id: whole.instance_id.clone(),
            hub_id: whole.hub_id.clone(),
            generation: whole.hub_generation,
        };
        let settled = matches!(whole.connection.as_deref(), Some("live" | "unbound"));
        let (connection, last_error, snapshot) = match (settled, whole.catalog) {
            (true, Some(catalog)) => {
                let resolution = resolve_bindings(&self.plan.requests, &catalog.tags)
                    .unwrap_or_else(|_| {
                        // The projection reports an invalid catalog.
                        BindingResolution {
                            resolved: Vec::new(),
                            unresolved: Vec::new(),
                        }
                    });
                // banto says `unbound` when none of the requested names is
                // in the catalog; the server's subscription is of every
                // terminal's tags, so say it for this Project's own.
                let unbound = !self.plan.requests.is_empty()
                    && resolution.resolved.is_empty()
                    && resolution.unresolved.len() == self.plan.requests.len();
                let connection = if unbound { "unbound" } else { "live" };
                self.generation += 1;
                let snapshot = GenerationSnapshot {
                    generation: self.generation,
                    catalog: Arc::new(catalog),
                    resolution: Arc::new(resolution),
                    values: whole.values.filter(|_| !unbound).map(Arc::new),
                };
                (connection.to_owned(), whole.last_error, Some(snapshot))
            }
            _ => {
                let (connection, last_error) =
                    not_live(&whole.link, whole.connection, whole.last_error);
                (connection, last_error, None)
            }
        };
        let held = Held {
            instance_id: whole.instance_id,
            hub_generation: whole.hub_generation,
            snapshot_seq: whole.snapshot_seq,
            hub,
            connection,
            last_error,
            snapshot,
        };
        let frame = self.project(&held);
        self.held = Some(held);
        frame
    }

    fn change(&mut self, change: RelayValues) -> Option<Arc<ReadHostFrame>> {
        if self.refused {
            return None;
        }
        let held = self.held.as_mut()?;
        if held.instance_id != change.instance_id
            || held.hub_generation != change.hub_generation
            || held.snapshot_seq != change.snapshot_seq
        {
            return None;
        }
        let values = held.snapshot.as_mut()?.values.as_mut()?;
        let values = Arc::make_mut(values);
        for entry in change.values {
            match values.values.iter_mut().find(|now| now.tag == entry.tag) {
                Some(now) => *now = entry,
                None => values.values.push(entry),
            }
        }
        let held = self.held.as_ref()?;
        Some(self.project(held))
    }

    fn project(&self, held: &Held) -> Arc<ReadHostFrame> {
        self.plan.project_input(
            self.session.clone(),
            ReadInput {
                connection: held.connection.clone(),
                last_error: held.last_error.clone(),
                snapshot: held.snapshot.as_ref(),
            },
            Some(held.hub.clone()),
        )
    }
}

/// Why a snapshot carries no values (design §3.3, §7.1 の 9): the server's
/// link to its Hub first (`hub_unreachable`, `hub_key_invalid`, ...), then
/// its Hub subscription. Never `live` / `unbound` without a catalog, and
/// never `unauthorized` (the server, not this terminal, holds the key).
fn not_live(
    link: &str,
    connection: Option<String>,
    last_error: Option<String>,
) -> (String, Option<String>) {
    match link {
        "unreachable" | "key_invalid" | "unsupported" | "unidentified" | "no_reader" => {
            ("reconnecting".into(), Some(format!("hub_{link}")))
        }
        _ => match connection.as_deref() {
            Some("unauthorized") => ("reconnecting".into(), Some("hub_key_invalid".into())),
            Some(
                name @ ("connecting" | "handshaking" | "rebinding" | "reconnecting" | "stopped"),
            ) => (name.to_owned(), last_error),
            _ => ("connecting".into(), last_error),
        },
    }
}

/// The parts of one snapshot as one: the header of part 0, the rows of all.
fn merge(mut parts: Vec<RelaySnapshot>) -> RelaySnapshot {
    let mut whole = parts.remove(0);
    for part in parts {
        if let (Some(catalog), Some(more)) = (whole.catalog.as_mut(), part.catalog) {
            catalog.tags.extend(more.tags);
        }
        if let (Some(values), Some(more)) = (whole.values.as_mut(), part.values) {
            values.values.extend(more.values);
        }
    }
    whole.part = 0;
    whole.parts = 1;
    whole
}

/// The receiver's half of a Hub switch (#516 owner). [`RelayRead::apply`]
/// gives a frame without values before the first frame of another server
/// start or Hub generation, but both go to one `watch`, and a receiver that
/// takes only the latest may never see the first. The receiver passes each
/// frame it takes through this gate, which puts `switch` (a frame without
/// values) before a frame whose [`ReadHub`] differs from the last one shown
/// with a Hub: the old values are never followed directly by the new.
pub struct HubSwitchGate {
    switch: Option<Arc<ReadHostFrame>>,
    shown: Option<ReadHub>,
}

impl HubSwitchGate {
    /// `switch` is the frame without values to show; `None` for a read
    /// whose frames carry no Hub (the direct read): then every frame passes.
    pub fn new(switch: Option<Arc<ReadHostFrame>>, first: &ReadHostFrame) -> Self {
        Self {
            switch,
            shown: first.hub.clone(),
        }
    }

    /// The frames to show for `frame`, in order.
    pub fn pass(&mut self, frame: Arc<ReadHostFrame>) -> Vec<Arc<ReadHostFrame>> {
        let mut frames = Vec::with_capacity(2);
        if let (Some(switch), Some(shown)) = (&self.switch, &self.shown) {
            if frame.hub.as_ref().is_some_and(|hub| hub != shown) {
                frames.push(switch.clone());
            }
        }
        self.shown = frame.hub.clone();
        frames.push(frame);
        frames
    }
}

/// The Runtime's read owner over the server relay: one task opens the
/// values subscription, asks for the Project's tags and publishes the
/// frames; it opens the subscription again after it ends. Build and stop
/// inside a Tokio runtime.
pub struct RelayReadHost {
    frames: watch::Sender<Arc<ReadHostFrame>>,
    plan: Arc<ReadPlan>,
    connecting: Arc<ReadHostFrame>,
    task: Option<JoinHandle<()>>,
}

impl RelayReadHost {
    pub fn start(project: &Project, opener: Arc<dyn RelayOpen>) -> Result<Self, ReadSlotPlanError> {
        let relay = RelayRead::new(project)?;
        let plan = relay.plan.clone();
        let connecting = relay.connecting();
        let (frames, _) = watch::channel(connecting.clone());
        let task = tokio::spawn(drive(relay, opener, frames.clone()));
        Ok(Self {
            frames,
            plan,
            connecting,
            task: Some(task),
        })
    }

    /// The frame without values that the receiver shows between two Hubs
    /// ([`HubSwitchGate`]): the one [`RelayRead`] shows at a switch.
    pub fn switch_frame(&self) -> Arc<ReadHostFrame> {
        self.connecting.clone()
    }

    pub fn state(&self) -> Arc<ReadHostFrame> {
        self.frames.borrow().clone()
    }

    pub fn state_watch(&self) -> watch::Receiver<Arc<ReadHostFrame>> {
        self.frames.subscribe()
    }

    /// Publishes a stopped frame of a new session, then ends the task.
    pub async fn stop(&mut self) {
        self.frames
            .send_replace(self.plan.pending_as(ReadSession::new(), "stopped", None));
        if let Some(task) = self.task.take() {
            task.abort();
            let _ = task.await;
        }
    }
}

impl Drop for RelayReadHost {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

async fn drive(
    mut relay: RelayRead,
    opener: Arc<dyn RelayOpen>,
    frames: watch::Sender<Arc<ReadHostFrame>>,
) {
    let publish = |frame: Arc<ReadHostFrame>| publish_if_current(&frames, frame);
    loop {
        match opener.open().await {
            Ok(mut stream) => {
                let ended = match stream.want(relay.wanted()).await {
                    Err(code) => code,
                    Ok(()) => loop {
                        match stream.next().await {
                            Ok(Some(message)) => {
                                for frame in relay.apply(message) {
                                    if !publish(frame) {
                                        return;
                                    }
                                }
                            }
                            Ok(None) => break RELAY_SERVER_STOPPED.to_owned(),
                            Err(code) => break code,
                        }
                    },
                };
                if !publish(relay.lost(&ended)) {
                    return;
                }
            }
            Err(code) => {
                if !publish(relay.lost(&code)) {
                    return;
                }
            }
        }
        tokio::time::sleep(RELAY_RETRY_DELAY).await;
    }
}
