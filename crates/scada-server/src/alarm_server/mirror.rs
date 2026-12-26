//! The server's mirror of the alarm server (#480 P6b-1b, design
//! `docs/design/runtime/alarm-server-connection.md` §3.3, §5.1).
//!
//! One task keeps one read-key stream for the configured connection and
//! hands the mirror to subscribers ([`AlarmMirror::subscribe`]).
//!
//! Invariants:
//! - Everything published carries the server's `instanceId`, the mirror
//!   generation and the connection id it came from. A new setting (a new
//!   [`AlarmConnectionId`]) drops the old stream and mirror first; nothing
//!   read under one id is published under another.
//! - The mirror generation advances whenever the mirror is rebuilt or
//!   dropped: every published snapshot (a reconnect, `resync`, another
//!   session, an older upstream generation, a definitions re-read), a
//!   setting change and a Hub mismatch. Upstream `generation`, `session_id`,
//!   `seq`, `version` and `events` pass unchanged; the server neither judges
//!   nor reorders alarms (the order rules are [`StreamOrder`]'s).
//! - Nothing is published unless the snapshot's `hub_id` names the Hub the
//!   server relays (no Hub id yet counts as a mismatch), and only once each
//!   condition's `ackMode` was read from the very version the mirror names
//!   (`applied` equals the definitions `GET`, or both are "not applied").
//! - Any frame (a Ping included) shows the stream alive; none for the stale
//!   limit ([`STALE_LIMIT`]) is a lost connection. A lost stream keeps the
//!   last mirror, marked not current, with the last-received time.
//! - A subscriber that falls behind gets a `resync` (`lagged`, to it
//!   alone), then the state and a fresh snapshot; never a skipped `change`
//!   or `status` without that `resync` first.
//! - 401/403 and close 1008 stop until the setting changes; so does a
//!   401/403 of a relay's read-key `GET` (history, definitions,
//!   `status/detail`) reported with [`AlarmMirror::key_refused`] under the
//!   id it was read with (design §5.1). A report of another id is ignored. Everything else
//!   reconnects after [`ReconnectDelay`] (reset by a published snapshot); a
//!   certificate mismatch too, since nothing reaches a wrong certificate.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{broadcast, mpsc, watch};
use tokio::task::JoinHandle;

use super::client::{
    AlarmClientError, AlarmServerClient, AlarmServerTarget, DefinitionsRead, ReconnectDelay,
    StreamFrame, RECONNECT_FIRST, RECONNECT_MAX,
};
use super::order::{StreamOrder, StreamStep};
use super::wire::{
    AppliedDefinitions, Change, Condition, EngineStatus, EventRow, Snapshot, StatusUpdate,
    StreamMessage,
};
use crate::alarm_setting::AlarmSource;
use crate::http_client::REQUEST_TIMEOUT;
use crate::ids::{AlarmConnectionId, AlarmTextsId, InstanceId};
use crate::relay::same_hub_id;

/// No frame at all (the upstream pings every 30 s) for this long is a lost
/// connection.
pub(crate) const STALE_LIMIT: Duration = Duration::from_secs(75);
/// Events kept for a subscriber before it counts as fallen behind.
pub(crate) const MIRROR_BUFFER: usize = 1024;
/// `ackMode` of a definition without one.
const DEFAULT_ACK_MODE: &str = "manual";

/// The saved connection setting with its id.
#[derive(Debug, Clone)]
pub(crate) struct AlarmConnection {
    pub(crate) id: AlarmConnectionId,
    pub(crate) target: AlarmServerTarget,
}

/// The times and sizes of the mirror (tests shorten them).
#[derive(Debug, Clone)]
pub(crate) struct MirrorTiming {
    pub(crate) stale_limit: Duration,
    pub(crate) reconnect_first: Duration,
    pub(crate) reconnect_max: Duration,
    pub(crate) request_timeout: Duration,
    pub(crate) buffer: usize,
}

impl Default for MirrorTiming {
    fn default() -> Self {
        Self {
            stale_limit: STALE_LIMIT,
            reconnect_first: RECONNECT_FIRST,
            reconnect_max: RECONNECT_MAX,
            request_timeout: REQUEST_TIMEOUT,
            buffer: MIRROR_BUFFER,
        }
    }
}

/// Where the mirror's connection is. The names are what a terminal is
/// told (`alarm_key_invalid`, `alarm_hub_mismatch` and the rest).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MirrorState {
    /// No alarm server is configured.
    NotConfigured,
    /// The setting cannot form a client; waits for another setting.
    InvalidSetting,
    /// Opening the WebSocket.
    Connecting,
    /// The WebSocket is open; no snapshot published yet (it has not come,
    /// or its `hub_id` / `ackMode` are still being checked).
    AwaitingSnapshot,
    /// The mirror is current.
    Live,
    /// No frame for the stale limit; reconnecting.
    Stale,
    /// The stream ended or broke; reconnecting.
    Disconnected,
    /// `resync`, a skipped `seq`, another session or generation; reconnecting.
    Resyncing,
    /// The alarm server did not answer; reconnecting.
    Unreachable,
    /// `applied` and the definitions `GET` named other versions; taking the
    /// snapshot again.
    DefinitionsMismatch,
    /// The certificate is not the configured fingerprint; nothing was sent.
    CertificateMismatch,
    /// The read key was refused (401/403, close 1008); waits for another
    /// setting.
    AlarmKeyInvalid,
    /// The setting is saved but its read key is not in the credential
    /// store (#480 P6b-2a); waits for the setting to be saved again.
    AlarmKeyMissing,
    /// The setting is saved but its read key could not be read from the
    /// credential store (#480 P6b-2a review); nothing is sent. Waits for
    /// the key to be read again (`reapply_alarm_server`, a restart or a
    /// new save).
    AlarmKeyUnreadable,
    /// The alarm server is for another Hub than the one the server relays
    /// (or the server has no Hub id yet).
    AlarmHubMismatch,
}

/// The mirror's state as subscribers see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorStatus {
    #[serde(default)]
    pub scada_ack: bool,
    pub instance_id: InstanceId,
    pub mirror_generation: u64,
    pub connection_id: Option<AlarmConnectionId>,
    pub state: MirrorState,
    /// A mirror of this generation exists (it was published).
    pub has_mirror: bool,
    /// The mirror is the alarm server's state now (`state` is `live`).
    pub current: bool,
    /// The last frame of any kind, in Unix ms.
    pub last_received_ms: Option<u64>,
    /// Why, when not live (never carries the key).
    pub reason: Option<String>,
    /// The server's stored alarm source (#480 P6b-2b, design §7): a
    /// terminal shows the server's mirror only under `alarmServer`. A
    /// change is published as a new state (same mirror generation).
    pub alarm_source: AlarmSource,
    /// The embedded host's provisional-Engine gate (#480 P6b-5c, design
    /// §5.1): shared terminals show the server PC's pending switch from it.
    /// `None` until the host reports one (no embedding host, not checked
    /// yet). Status only. A change is published as a new state.
    #[serde(default)]
    pub provisional_gate: Option<ProvisionalGateStatus>,
    /// The applied translations of the alarm texts (#607 L5b-2, design
    /// `alarm-translation.md` §5.1): their version only; a terminal reads
    /// them once with `GET /api/v1/alarms/texts`. `None`: the originals. A
    /// change is published as a new state (same mirror generation).
    #[serde(default)]
    pub alarm_texts: Option<AlarmTextsVersion>,
}

/// Which applied translations a terminal shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlarmTextsVersion {
    pub id: AlarmTextsId,
}

/// Whether the server PC's provisional Engine may run beside the alarm
/// server (#480 P6b-5a, decided by the embedding host's gate; carried in
/// [`MirrorStatus::provisional_gate`] from P6b-5c).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProvisionalGate {
    /// No alarm server can judge beside it (none configured, or the
    /// terminal runs no server): it runs as before.
    NotConfigured,
    /// The alarm server has nothing applied for the Hub: it runs.
    Running,
    /// The alarm server has a version applied for the Hub: held.
    AlarmServerJudging,
    /// Not confirmed (`reason`): held, so two judges never run (Q9).
    PendingUnverified,
    /// The source is the alarm server: held.
    AlarmServer,
}

impl ProvisionalGate {
    /// The provisional Engine may run.
    pub fn runs(self) -> bool {
        matches!(self, Self::NotConfigured | Self::Running)
    }
}

/// The gate and the pending switch, as the host's windows and the shared
/// terminals read them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProvisionalGateStatus {
    pub gate: ProvisionalGate,
    /// The switch to the alarm server is pending (§7 ① to ③): no `GET` has
    /// read the monitored Project applied yet. The screens show
    /// 「切替保留・判定状態未確認」, never 「判定停止」.
    pub switch_pending: bool,
    /// Why it is not confirmed: the server's error code or `unknown_hub`,
    /// `unchecked` before the first check.
    pub reason: Option<String>,
}

impl Default for ProvisionalGateStatus {
    fn default() -> Self {
        Self {
            gate: ProvisionalGate::NotConfigured,
            switch_pending: false,
            reason: None,
        }
    }
}

/// A condition with the `ackMode` of its definition, as the definition has
/// it (`manual` when absent).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorCondition {
    #[serde(flatten)]
    pub condition: Condition,
    pub ack_mode: Value,
    /// Remember a transition seen on this stream for subscribers reading the
    /// current mirror after the event. A new upstream snapshot has no such evidence.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub changed_while_unavailable: bool,
}

/// The whole mirror. A subscriber drops what it held and starts from it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorSnapshot {
    pub instance_id: InstanceId,
    pub mirror_generation: u64,
    pub connection_id: AlarmConnectionId,
    pub generation: u64,
    pub session_id: String,
    pub seq: u64,
    pub version: u64,
    pub hub_id: Option<String>,
    /// The history's id and the last serial number this mirror includes
    /// (#480 L1, design `alarm-labels.md` §6.4): it moves with the `events`
    /// of every change, so a subscriber that starts later continues from
    /// here. Both or neither; neither from an older alarm server or
    /// scada-server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_seq: Option<i64>,
    pub engine: EngineStatus,
    pub applied: Option<AppliedDefinitions>,
    pub conditions: Vec<MirrorCondition>,
}

/// One upstream `change`, with `ackMode` added to its conditions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorChange {
    pub instance_id: InstanceId,
    pub mirror_generation: u64,
    pub connection_id: AlarmConnectionId,
    pub generation: u64,
    pub session_id: String,
    pub seq: u64,
    pub version: u64,
    pub engine: EngineStatus,
    pub conditions: Vec<MirrorCondition>,
    pub removed: Vec<String>,
    pub events: Vec<EventRow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied: Option<AppliedDefinitions>,
}

/// One upstream `status` (the Engine state; `seq` does not move).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorEngineStatus {
    pub instance_id: InstanceId,
    pub mirror_generation: u64,
    pub connection_id: AlarmConnectionId,
    pub generation: u64,
    pub session_id: String,
    pub seq: u64,
    pub version: u64,
    pub engine: EngineStatus,
}

/// Why a subscriber takes the mirror again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResyncReason {
    /// The subscriber fell behind the server's buffer: events it did not
    /// read (`change` and `status` alike) were dropped.
    Lagged,
}

/// Sent to one subscriber only, before the state and the fresh snapshot
/// it takes the mirror again from: the events in between were never
/// delivered (#543 owner). A terminal drops what it held, does not sound
/// for what the fresh snapshot shows, and may check the history for what
/// it missed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorResync {
    pub instance_id: InstanceId,
    pub mirror_generation: u64,
    pub connection_id: Option<AlarmConnectionId>,
    pub reason: ResyncReason,
}

/// What a subscriber receives, in order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MirrorEvent {
    State(MirrorStatus),
    Snapshot(Box<MirrorSnapshot>),
    Change(Box<MirrorChange>),
    Status(MirrorEngineStatus),
    /// This subscriber missed events; the state and the mirror follow.
    Resync(MirrorResync),
}

/// The running mirror; dropping it stops the task and ends subscriptions.
#[derive(Debug)]
pub(crate) struct AlarmMirror {
    shared: Shared,
    task: JoinHandle<()>,
    refusals: mpsc::UnboundedSender<KeyRefused>,
}

/// A relay's read-key `GET` was refused (401/403) under `connection_id`.
#[derive(Debug)]
struct KeyRefused {
    connection_id: AlarmConnectionId,
    reason: String,
}

impl AlarmMirror {
    /// Starts the mirror. `config` is the saved setting (`None`: not
    /// configured); `hub_id` is the `hub_id` of the Hub the server relays.
    pub(crate) fn start(
        instance_id: InstanceId,
        config: watch::Receiver<Option<AlarmConnection>>,
        hub_id: watch::Receiver<Option<String>>,
    ) -> Self {
        Self::start_with(instance_id, config, hub_id, MirrorTiming::default())
    }

    pub(crate) fn start_with(
        instance_id: InstanceId,
        config: watch::Receiver<Option<AlarmConnection>>,
        hub_id: watch::Receiver<Option<String>>,
        timing: MirrorTiming,
    ) -> Self {
        let (tx, _) = broadcast::channel(timing.buffer.max(1));
        let shared = Shared(Arc::new(Mutex::new(Inner {
            status: MirrorStatus {
                scada_ack: false,
                instance_id,
                mirror_generation: 0,
                connection_id: None,
                state: MirrorState::NotConfigured,
                has_mirror: false,
                current: false,
                last_received_ms: None,
                reason: None,
                alarm_source: AlarmSource::default(),
                provisional_gate: None,
                alarm_texts: None,
            },
            mirror: None,
            tx: Some(tx),
        })));
        let (refusals, refused) = mpsc::unbounded_channel();
        let task = tokio::spawn(run(shared.clone(), timing, config, hub_id, refused));
        Self {
            shared,
            task,
            refusals,
        }
    }

    /// A relay's read-key `GET` under `connection_id` got 401/403: when
    /// that is still the setting the mirror runs, its stream closes, the
    /// state becomes `alarm_key_invalid` (the last mirror kept, not
    /// current, as after close 1008) and nothing reconnects until the
    /// setting changes. Another id (a late answer of an old setting) is
    /// ignored.
    pub(crate) fn key_refused(&self, connection_id: AlarmConnectionId, reason: String) {
        let _ = self.refusals.send(KeyRefused {
            connection_id,
            reason,
        });
    }

    pub(crate) fn set_scada_ack(&self, enabled: bool) {
        let mut inner = self.shared.lock();
        if inner.status.scada_ack != enabled {
            inner.status.scada_ack = enabled;
            inner.send_status();
        }
    }

    pub(crate) fn status(&self) -> MirrorStatus {
        self.shared.lock().status.clone()
    }

    /// The server's stored alarm source; a change goes to every subscriber
    /// as a new state (the mirror and its generation stay).
    pub(crate) fn set_source(&self, source: AlarmSource) {
        let mut inner = self.shared.lock();
        if inner.status.alarm_source != source {
            inner.status.alarm_source = source;
            inner.send_status();
        }
    }

    /// The embedded host's provisional-Engine gate; a change goes to every
    /// subscriber as a new state (P6b-5c).
    pub(crate) fn set_provisional_gate(&self, gate: Option<ProvisionalGateStatus>) {
        let mut inner = self.shared.lock();
        if inner.status.provisional_gate != gate {
            inner.status.provisional_gate = gate;
            inner.send_status();
        }
    }

    /// The applied translations' version; a change goes to every subscriber
    /// as a new state (the mirror and its generation stay).
    pub(crate) fn set_texts(&self, texts: Option<AlarmTextsVersion>) {
        let mut inner = self.shared.lock();
        if inner.status.alarm_texts != texts {
            inner.status.alarm_texts = texts;
            inner.send_status();
        }
    }

    /// Read source, freshness and contents under the same lock.
    pub(crate) fn current_snapshot(&self) -> Option<MirrorSnapshot> {
        self.status_and_current_snapshot().1
    }

    /// The same snapshot with the state that explains its absence.
    pub(crate) fn status_and_current_snapshot(&self) -> (MirrorStatus, Option<MirrorSnapshot>) {
        let inner = self.shared.lock();
        let current = inner.status.current && inner.status.alarm_source == AlarmSource::AlarmServer;
        (
            inner.status.clone(),
            current.then(|| inner.mirror.clone()).flatten(),
        )
    }

    /// Last published snapshot, even when stale.
    pub(crate) fn snapshot(&self) -> Option<MirrorSnapshot> {
        self.shared.lock().mirror.clone()
    }

    /// The state and the mirror now, then every later event.
    pub(crate) fn subscribe(&self) -> MirrorSubscription {
        let (rx, pending) = self.shared.catch_up(None);
        MirrorSubscription {
            shared: self.shared.clone(),
            rx,
            pending,
        }
    }
}

impl Drop for AlarmMirror {
    fn drop(&mut self) {
        self.task.abort();
        self.shared.lock().tx = None;
    }
}

/// One subscriber's events.
#[derive(Debug)]
pub(crate) struct MirrorSubscription {
    shared: Shared,
    rx: Option<broadcast::Receiver<MirrorEvent>>,
    pending: VecDeque<MirrorEvent>,
}

impl MirrorSubscription {
    /// The next event; `None` once the mirror stopped. A subscriber that
    /// fell behind gets a `resync` (`lagged`), then the state and the
    /// mirror again, instead of the events it missed.
    pub(crate) async fn next(&mut self) -> Option<MirrorEvent> {
        loop {
            if let Some(event) = self.pending.pop_front() {
                return Some(event);
            }
            match self.rx.as_mut()?.recv().await {
                Ok(event) => return Some(event),
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    (self.rx, self.pending) = self.shared.catch_up(Some(ResyncReason::Lagged));
                }
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    }
}

#[derive(Debug)]
struct Inner {
    status: MirrorStatus,
    mirror: Option<MirrorSnapshot>,
    /// `None` once the mirror stopped.
    tx: Option<broadcast::Sender<MirrorEvent>>,
}

impl Inner {
    fn send(&self, event: MirrorEvent) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(event);
        }
    }

    fn send_status(&mut self) {
        self.status.has_mirror = self.mirror.is_some();
        self.status.current = self.status.has_mirror && self.status.state == MirrorState::Live;
        self.send(MirrorEvent::State(self.status.clone()));
    }
}

/// The state and mirror; every publish happens under the lock, so a new
/// receiver and the state it starts from agree.
#[derive(Debug, Clone)]
struct Shared(Arc<Mutex<Inner>>);

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A new receiver with what it starts from: a `resync` when the
    /// subscriber takes the mirror again (`resync`), the state, the mirror.
    fn catch_up(
        &self,
        resync: Option<ResyncReason>,
    ) -> (
        Option<broadcast::Receiver<MirrorEvent>>,
        VecDeque<MirrorEvent>,
    ) {
        let inner = self.lock();
        let rx = inner.tx.as_ref().map(broadcast::Sender::subscribe);
        let mut pending = VecDeque::new();
        if let Some(reason) = resync {
            pending.push_back(MirrorEvent::Resync(MirrorResync {
                instance_id: inner.status.instance_id,
                mirror_generation: inner.status.mirror_generation,
                connection_id: inner.status.connection_id,
                reason,
            }));
        }
        pending.push_back(MirrorEvent::State(inner.status.clone()));
        if let Some(mirror) = &inner.mirror {
            pending.push_back(MirrorEvent::Snapshot(Box::new(mirror.clone())));
        }
        (rx, pending)
    }

    /// A new setting (or none): the old mirror is gone.
    fn reset(&self, connection_id: Option<AlarmConnectionId>, state: MirrorState) {
        let mut inner = self.lock();
        inner.mirror = None;
        inner.status.mirror_generation += 1;
        inner.status.connection_id = connection_id;
        inner.status.state = state;
        inner.status.reason = None;
        inner.status.last_received_ms = None;
        inner.send_status();
    }

    /// The connection's state; the mirror stays (not current unless live).
    fn set(&self, state: MirrorState, reason: Option<String>) {
        let mut inner = self.lock();
        if inner.status.state == state && inner.status.reason == reason {
            return;
        }
        inner.status.state = state;
        inner.status.reason = reason;
        inner.send_status();
    }

    /// The mirror belongs to another Hub: drop it.
    fn drop_mirror(&self, state: MirrorState, reason: String) {
        let mut inner = self.lock();
        let dropped = inner.mirror.take().is_some();
        let reason = Some(reason);
        if !dropped && inner.status.state == state && inner.status.reason == reason {
            return;
        }
        if dropped {
            inner.status.mirror_generation += 1;
        }
        inner.status.state = state;
        inner.status.reason = reason;
        inner.send_status();
    }

    /// The relayed Hub changed while no session watches it (reconnecting,
    /// halted): a kept mirror of another Hub is dropped. The state and its
    /// reason stay; the session sets its own when it sees the change.
    fn discard_foreign(&self, hub: &watch::Receiver<Option<String>>) {
        let mut inner = self.lock();
        let Some(mirror) = inner.mirror.as_ref() else {
            return;
        };
        if mirror_hub_mismatch(mirror.hub_id.as_deref(), hub).is_none() {
            return;
        }
        inner.mirror = None;
        inner.status.mirror_generation += 1;
        inner.send_status();
    }

    /// A frame came (not published: the time goes out with the next state).
    fn touch(&self) {
        self.lock().status.last_received_ms = Some(now_ms());
    }

    fn publish_snapshot(&self, id: AlarmConnectionId, snapshot: Snapshot, acks: &AckModes) {
        let mut inner = self.lock();
        inner.status.mirror_generation += 1;
        let (history_id, history_seq) = snapshot
            .history()
            .map(|(id, seq)| (id.to_owned(), seq))
            .unzip();
        let mirror = MirrorSnapshot {
            instance_id: inner.status.instance_id,
            mirror_generation: inner.status.mirror_generation,
            connection_id: id,
            generation: snapshot.generation,
            session_id: snapshot.session_id,
            seq: snapshot.seq,
            version: snapshot.version,
            hub_id: snapshot.hub_id,
            history_id,
            history_seq,
            engine: snapshot.engine,
            applied: snapshot.applied,
            conditions: acks.attach(snapshot.conditions),
        };
        inner.mirror = Some(mirror.clone());
        inner.send(MirrorEvent::Snapshot(Box::new(mirror)));
        inner.status.state = MirrorState::Live;
        inner.status.reason = None;
        inner.send_status();
    }

    fn publish_change(&self, id: AlarmConnectionId, change: Change, acks: &AckModes) {
        let mut inner = self.lock();
        let Some(mirror) = inner.mirror.as_mut() else {
            return;
        };
        let mut conditions = acks.attach(change.conditions);
        let marked: HashMap<_, _> = change
            .events
            .iter()
            .filter(|e| e.changed_while_unavailable())
            .filter_map(|e| Some((e.alarm_id.as_deref()?, e.occurrence.as_deref()?)))
            .collect();
        mirror.seq = change.seq;
        mirror.version = mirror.version.max(change.version);
        mirror.engine = change.engine.clone();
        // `StreamOrder` has checked that they continue from the position.
        if let (Some(at), Some(last)) = (mirror.history_seq.as_mut(), change.events.last()) {
            *at = last.seq;
        }
        if change.applied.is_some() {
            mirror.applied = change.applied.clone();
        }
        mirror
            .conditions
            .retain(|c| !change.removed.contains(&c.condition.id));
        for condition in &mut conditions {
            let row = &condition.condition;
            condition.changed_while_unavailable = row.occurrence.is_some()
                && marked.get(row.id.as_str()).copied() == row.occurrence.as_deref();
            match mirror
                .conditions
                .iter_mut()
                .find(|c| c.condition.id == condition.condition.id)
            {
                Some(slot) => {
                    let prior = &slot.condition;
                    condition.changed_while_unavailable |= slot.changed_while_unavailable
                        && prior.occurrence == row.occurrence
                        && prior.recurrence == row.recurrence
                        && prior.active == row.active
                        && prior.acked == row.acked;
                    *slot = condition.clone();
                }
                None => mirror.conditions.push(condition.clone()),
            }
        }
        if change.applied.is_some() {
            // Another version: every condition's ackMode is read again.
            for condition in &mut mirror.conditions {
                condition.ack_mode = acks.of(&condition.condition.id);
            }
        }
        let event = MirrorChange {
            instance_id: inner.status.instance_id,
            mirror_generation: inner.status.mirror_generation,
            connection_id: id,
            generation: change.generation,
            session_id: change.session_id,
            seq: change.seq,
            version: change.version,
            engine: change.engine,
            conditions,
            removed: change.removed,
            events: change.events,
            applied: change.applied,
        };
        inner.send(MirrorEvent::Change(Box::new(event)));
    }

    fn publish_status(&self, id: AlarmConnectionId, status: StatusUpdate) {
        let mut inner = self.lock();
        let Some(mirror) = inner.mirror.as_mut() else {
            return;
        };
        mirror.version = mirror.version.max(status.version);
        mirror.engine = status.engine.clone();
        let event = MirrorEngineStatus {
            instance_id: inner.status.instance_id,
            mirror_generation: inner.status.mirror_generation,
            connection_id: id,
            generation: status.generation,
            session_id: status.session_id,
            seq: status.seq,
            version: status.version,
            engine: status.engine,
        };
        inner.send(MirrorEvent::Status(event));
    }
}

/// `ackMode` by alarm id, from one applied version's definitions.
#[derive(Debug, Clone, Default)]
struct AckModes(HashMap<String, Value>);

impl AckModes {
    fn of_definitions(definitions: &[Value]) -> Self {
        Self(
            definitions
                .iter()
                .filter_map(|d| {
                    let id = d.get("id")?.as_str()?.to_owned();
                    let mode = d
                        .get("ackMode")
                        .filter(|m| !m.is_null())
                        .cloned()
                        .unwrap_or_else(|| Value::from(DEFAULT_ACK_MODE));
                    Some((id, mode))
                })
                .collect(),
        )
    }

    fn of(&self, id: &str) -> Value {
        self.0
            .get(id)
            .cloned()
            .unwrap_or_else(|| Value::from(DEFAULT_ACK_MODE))
    }

    fn attach(&self, conditions: Vec<Condition>) -> Vec<MirrorCondition> {
        conditions
            .into_iter()
            .map(|condition| MirrorCondition {
                ack_mode: self.of(&condition.id),
                changed_while_unavailable: false,
                condition,
            })
            .collect()
    }
}

/// What the connection does after a session ends.
enum Next {
    /// Wait for [`ReconnectDelay`], then open the stream again.
    Retry,
    /// Wait for the Hub's id to change (or the delay), then open again.
    AfterHubChange,
    /// Do nothing until the setting changes.
    Halt,
}

/// The applied version the published mirror names, and its `ackMode`s.
struct Live {
    /// The snapshot's Hub, checked again whenever the relayed Hub changes.
    hub_id: Option<String>,
    applied: Option<AppliedDefinitions>,
    acks: AckModes,
}

async fn run(
    shared: Shared,
    timing: MirrorTiming,
    mut config: watch::Receiver<Option<AlarmConnection>>,
    mut hub: watch::Receiver<Option<String>>,
    mut refused: mpsc::UnboundedReceiver<KeyRefused>,
) {
    // A refusal for the newest setting that came while the task still ran
    // the one before: applied as soon as that setting starts.
    let mut early: Option<KeyRefused> = None;
    loop {
        let setting = config.borrow_and_update().clone();
        let id = setting.as_ref().map(|connection| connection.id);
        let hub_watch = hub.clone();
        // The mirror takes the new setting's id before anything can cancel
        // the work: a refusal queued for this id (handled by the `select!`
        // below, possibly before the work is first polled) then halts a
        // mirror that already names this connection (#544 Codex).
        match &setting {
            None => shared.reset(None, MirrorState::NotConfigured),
            Some(connection) => shared.reset(Some(connection.id), MirrorState::Connecting),
        }
        let mut work = Some(Box::pin(async {
            if let Some(connection) = setting {
                connect(&shared, &timing, &connection, &mut hub).await;
            }
            std::future::pending::<()>().await;
        }));
        if let Some(refusal) = early.take().filter(|r| Some(r.connection_id) == id) {
            work = None;
            shared.set(MirrorState::AlarmKeyInvalid, Some(refusal.reason));
        }
        let hub_work = watch_hub(&shared, hub_watch);
        tokio::pin!(hub_work);
        loop {
            let running = async {
                match work.as_mut() {
                    Some(work) => work.await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                changed = config.changed() => if changed.is_err() { return } else { break },
                () = running => {}
                () = &mut hub_work => {}
                refusal = refused.recv() => match refusal {
                    Some(refusal) if Some(refusal.connection_id) == id => {
                        // Dropping the work closes the stream; nothing
                        // reconnects until the setting changes.
                        work = None;
                        shared.set(MirrorState::AlarmKeyInvalid, Some(refusal.reason));
                    }
                    // The setting already changed to the refused one but
                    // this loop has not switched yet: keep it for that one.
                    Some(refusal)
                        if config.borrow().as_ref().map(|c| c.id)
                            == Some(refusal.connection_id) =>
                    {
                        early = Some(refusal);
                    }
                    Some(_) => {}
                    None => return,
                },
            }
        }
    }
}

/// Drops a kept mirror of another Hub whenever the relayed Hub changes,
/// also while no WebSocket is open (between tries, or halted).
async fn watch_hub(shared: &Shared, mut hub: watch::Receiver<Option<String>>) {
    while hub.changed().await.is_ok() {
        shared.discard_foreign(&hub);
    }
    std::future::pending::<()>().await;
}

/// Keeps one setting's stream until it halts (the caller drops it on a new
/// setting).
async fn connect(
    shared: &Shared,
    timing: &MirrorTiming,
    connection: &AlarmConnection,
    hub: &mut watch::Receiver<Option<String>>,
) {
    if let Some(absent) = connection.target.read_key_absent() {
        let state = match absent {
            AlarmClientError::KeyUnreadable => MirrorState::AlarmKeyUnreadable,
            _ => MirrorState::AlarmKeyMissing,
        };
        return shared.set(state, Some(absent.to_string()));
    }
    let client = match AlarmServerClient::new(connection.target.clone()) {
        Ok(client) => client.with_timeout(timing.request_timeout),
        Err(e) => return shared.set(MirrorState::InvalidSetting, Some(e.to_string())),
    };
    let mut delay = ReconnectDelay::with_bounds(timing.reconnect_first, timing.reconnect_max);
    loop {
        match session(shared, timing, &client, connection.id, hub, &mut delay).await {
            Next::Halt => return,
            Next::Retry => tokio::time::sleep(delay.next_delay()).await,
            Next::AfterHubChange => {
                let wait = delay.next_delay();
                tokio::select! {
                    changed = hub.changed() => if changed.is_err() {
                        tokio::time::sleep(wait).await;
                    },
                    () = tokio::time::sleep(wait) => {}
                }
            }
        }
    }
}

/// One WebSocket: from opening it to the reason it ended.
async fn session(
    shared: &Shared,
    timing: &MirrorTiming,
    client: &AlarmServerClient,
    id: AlarmConnectionId,
    hub: &mut watch::Receiver<Option<String>>,
    delay: &mut ReconnectDelay,
) -> Next {
    shared.set(MirrorState::Connecting, None);
    let mut stream = match client.open_stream().await {
        Ok(stream) => stream,
        Err(e) => return failed(shared, &e, MirrorState::Unreachable),
    };
    shared.set(MirrorState::AwaitingSnapshot, None);
    let mut order = StreamOrder::new();
    let mut live: Option<Live> = None;
    let mut hub_open = true;
    // The first snapshot has a deadline of its own that Pings do not move:
    // an open socket that only pings is not a live mirror.
    let snapshot_deadline = tokio::time::Instant::now() + timing.stale_limit;
    loop {
        let quiet_until = tokio::time::Instant::now() + timing.stale_limit;
        let until = if live.is_some() {
            quiet_until
        } else {
            quiet_until.min(snapshot_deadline)
        };
        let frame = tokio::select! {
            frame = tokio::time::timeout_at(until, stream.next_frame()) => frame,
            changed = hub.changed(), if hub_open => {
                if changed.is_err() {
                    hub_open = false;
                    continue;
                }
                if let Some(reason) = live
                    .as_ref()
                    .and_then(|live| mirror_hub_mismatch(live.hub_id.as_deref(), hub))
                {
                    shared.drop_mirror(MirrorState::AlarmHubMismatch, reason);
                    return Next::AfterHubChange;
                }
                continue;
            }
        };
        let frame = match frame {
            Err(_) => {
                let limit = timing.stale_limit.as_secs_f32();
                let reason = if live.is_some() {
                    format!("no frame for {limit} s")
                } else {
                    format!("no snapshot within {limit} s of opening")
                };
                shared.set(MirrorState::Stale, Some(reason));
                return Next::Retry;
            }
            Ok(Err(e)) => return failed(shared, &e, MirrorState::Disconnected),
            Ok(Ok(frame)) => frame,
        };
        shared.touch();
        let message = match frame {
            StreamFrame::Heartbeat => continue,
            StreamFrame::Message(message) => message,
        };
        // Every frame of a live mirror is checked against the relayed Hub
        // before it goes out: a Hub change not yet seen by the `select!`
        // above must not let one more frame of the old Hub through.
        if let Some(reason) = live
            .as_ref()
            .and_then(|live| mirror_hub_mismatch(live.hub_id.as_deref(), hub))
        {
            shared.drop_mirror(MirrorState::AlarmHubMismatch, reason);
            return Next::AfterHubChange;
        }
        let step = match message {
            StreamMessage::Snapshot(snapshot) => {
                if let Some(reason) = snapshot_hub_mismatch(&snapshot, hub) {
                    shared.drop_mirror(MirrorState::AlarmHubMismatch, reason);
                    return Next::AfterHubChange;
                }
                let hub_id = snapshot.hub_id.clone().unwrap_or_default();
                let acks = match read_acks(shared, client, &hub_id, snapshot.applied.as_ref()).await
                {
                    Ok(acks) => acks,
                    Err(next) => return next,
                };
                // The Hub may have changed while the definitions were read.
                if let Some(reason) = snapshot_hub_mismatch(&snapshot, hub) {
                    shared.drop_mirror(MirrorState::AlarmHubMismatch, reason);
                    return Next::AfterHubChange;
                }
                order.snapshot(&snapshot);
                let applied = snapshot.applied.clone();
                let hub_id = snapshot.hub_id.clone();
                shared.publish_snapshot(id, *snapshot, &acks);
                live = Some(Live {
                    hub_id,
                    applied,
                    acks,
                });
                delay.reset();
                continue;
            }
            StreamMessage::Change(change) => match order.change(&change) {
                StreamStep::Apply => {
                    let Some(now) = live.as_mut() else {
                        shared.set(MirrorState::Resyncing, Some("no snapshot".into()));
                        return Next::Retry;
                    };
                    if let Some(applied) = change.applied.as_ref() {
                        if !now
                            .applied
                            .as_ref()
                            .is_some_and(|a| same_version(a, applied))
                        {
                            let hub_id = now.hub_id.clone().unwrap_or_default();
                            match read_acks(shared, client, &hub_id, Some(applied)).await {
                                Ok(acks) => {
                                    now.acks = acks;
                                    now.applied = Some(applied.clone());
                                }
                                Err(next) => return next,
                            }
                            // The Hub may have changed while the definitions
                            // were read.
                            if let Some(reason) = mirror_hub_mismatch(now.hub_id.as_deref(), hub) {
                                shared.drop_mirror(MirrorState::AlarmHubMismatch, reason);
                                return Next::AfterHubChange;
                            }
                        }
                    }
                    shared.publish_change(id, *change, &now.acks);
                    continue;
                }
                step => step,
            },
            StreamMessage::Status(status) => match order.status(&status) {
                StreamStep::Apply => {
                    shared.publish_status(id, status);
                    continue;
                }
                step => step,
            },
            StreamMessage::Resync { reason } => order.resync(reason),
            StreamMessage::Unknown => continue,
        };
        if let StreamStep::Refetch(reason) = step {
            shared.set(MirrorState::Resyncing, Some(format!("{reason:?}")));
            return Next::Retry;
        }
    }
}

/// The state and what follows for a failed open, read or `GET`.
fn failed(shared: &Shared, error: &AlarmClientError, otherwise: MirrorState) -> Next {
    let (state, next) = match error {
        AlarmClientError::KeyInvalid => (MirrorState::AlarmKeyInvalid, Next::Halt),
        AlarmClientError::KeyMissing => (MirrorState::AlarmKeyMissing, Next::Halt),
        AlarmClientError::KeyUnreadable => (MirrorState::AlarmKeyUnreadable, Next::Halt),
        AlarmClientError::InvalidSetting(_) => (MirrorState::InvalidSetting, Next::Halt),
        AlarmClientError::CertificateMismatch => (MirrorState::CertificateMismatch, Next::Retry),
        AlarmClientError::Unreachable(_) => (MirrorState::Unreachable, Next::Retry),
        _ => (otherwise, Next::Retry),
    };
    shared.set(state, Some(error.to_string()));
    next
}

/// Reads the applied definitions; `Ok` only when they are the version
/// `applied` names (or both are "not applied").
async fn read_acks(
    shared: &Shared,
    client: &AlarmServerClient,
    hub_id: &str,
    applied: Option<&AppliedDefinitions>,
) -> Result<AckModes, Next> {
    let read = client
        .definitions(hub_id)
        .await
        .map_err(|e| failed(shared, &e, MirrorState::Unreachable))?;
    let mismatch = match (read, applied) {
        (DefinitionsRead::Applied { version, .. }, Some(applied)) if version.is(applied) => {
            return Ok(AckModes::of_definitions(&version.definitions));
        }
        (DefinitionsRead::NotApplied, None) => return Ok(AckModes::default()),
        (DefinitionsRead::UnknownHub, _) => {
            shared.drop_mirror(
                MirrorState::AlarmHubMismatch,
                format!("the alarm server does not know the Hub {hub_id}"),
            );
            return Err(Next::AfterHubChange);
        }
        (DefinitionsRead::Applied { version, .. }, applied) => format!(
            "the definitions are {}@{}, the stream names {}",
            version.project_id,
            version.revision,
            describe(applied)
        ),
        (DefinitionsRead::NotApplied, applied) => format!(
            "the definitions are not applied, the stream names {}",
            describe(applied)
        ),
    };
    shared.set(MirrorState::DefinitionsMismatch, Some(mismatch));
    Err(Next::Retry)
}

fn describe(applied: Option<&AppliedDefinitions>) -> String {
    match applied {
        Some(a) => format!("{}@{}", a.project_id, a.revision),
        None => "none".into(),
    }
}

fn same_version(a: &AppliedDefinitions, b: &AppliedDefinitions) -> bool {
    a.project_id == b.project_id && a.revision == b.revision && a.hash == b.hash
}

fn snapshot_hub_mismatch(
    snapshot: &Snapshot,
    hub: &watch::Receiver<Option<String>>,
) -> Option<String> {
    let relayed = hub.borrow().clone();
    match (snapshot.hub_id.as_deref(), relayed.as_deref()) {
        (Some(alarm), Some(relayed)) if same_hub_id(alarm, relayed) => None,
        (alarm, None) => Some(format!(
            "the server has no Hub id yet (the alarm server is for {})",
            alarm.unwrap_or("no Hub")
        )),
        (alarm, Some(relayed)) => Some(format!(
            "the alarm server is for {}, the server relays {relayed}",
            alarm.unwrap_or("no Hub")
        )),
    }
}

/// After the Hub's id changed: whether a mirror of `mirror_hub` still
/// matches.
fn mirror_hub_mismatch(
    mirror_hub: Option<&str>,
    hub: &watch::Receiver<Option<String>>,
) -> Option<String> {
    let relayed = hub.borrow().clone();
    match (mirror_hub, relayed.as_deref()) {
        (Some(a), Some(b)) if same_hub_id(a, b) => None,
        (alarm, relayed) => Some(format!(
            "the Hub changed: the alarm server is for {}, the server relays {}",
            alarm.unwrap_or("no Hub"),
            relayed.unwrap_or("no Hub")
        )),
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests;
