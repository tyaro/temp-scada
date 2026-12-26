//! The terminal's copy of the scada-server's alarm mirror (#480 P6b-2b,
//! design `docs/design/runtime/alarm-server-connection.md` §5.1, §5.2).
//!
//! A pure reducer: [`ServerAlarmFeed::on_event`] takes the server's frames
//! in order and says what the screen and the buzzer must do. The task that
//! reads the stream and the Tauri commands are in `server_alarm_feed.rs`.
//!
//! Invariants:
//! - A mirror is (`instanceId`, mirror generation, connection id). A frame of
//!   another mirror never touches the kept one: a state naming another one
//!   drops it, and the next snapshot replaces everything (a server restart
//!   is a new `instanceId`). A `resync` waits for that snapshot too.
//! - Within one mirror the upstream order rules apply (`generation`,
//!   `session_id`, `seq`, `version`): older frames are dropped; a skipped
//!   `seq`, another session or a newer generation without a snapshot ask
//!   the caller to subscribe again ([`Outcome::resubscribe`]).
//! - The screen sees its own position: `generation` advances on every
//!   replaced mirror and `seq` on every applied `change`, so the webview's
//!   `AlarmMirror` rules hold unchanged; anything else (state, engine
//!   status, a replacement) asks it to read the snapshot again.
//! - The buzzer rings for the occurrences shown `active_unacked`, keyed
//!   (id, occurrence, recurrence), under the upstream session (a reconnect
//!   to the same session keeps a silence). It sounds once only for an
//!   `occurred` event of a `change` whose condition's `ackMode` is
//!   `noneWithSound`; never on a snapshot or after a `resync`.
//! - The kept mirror is current only once this subscription's snapshot was
//!   applied ([`ServerAlarmFeed::awaiting`]): from the start, a disconnect,
//!   a lost order, a `resync` or another mirror until the next snapshot,
//!   the old rows stay for reference but are not shown monitored, changes
//!   are not applied and the buzzer keeps its state (no silence, no ring).
use std::collections::BTreeMap;

use scada_host::alarm_buzzer::Unacked;
use scada_server::{
    AlarmAppliedDefinitions, AlarmConditionDisplay, AlarmConnectionId, AlarmEngineStatus,
    AlarmEventRow, AlarmSource, InstanceId, MirrorChange, MirrorCondition, MirrorEvent,
    MirrorSnapshot, MirrorStatus, ProvisionalGateStatus,
};
use serde::Serialize;

/// The event kind of an occurrence (upstream `kind`).
const OCCURRED: &str = "occurred";
/// The `ackMode` that sounds once on an occurrence.
const NONE_WITH_SOUND: &str = "noneWithSound";

/// Which mirror a frame belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
struct MirrorKey {
    instance_id: InstanceId,
    mirror_generation: u64,
    connection_id: Option<AlarmConnectionId>,
}

impl MirrorKey {
    fn of_status(status: &MirrorStatus) -> Self {
        Self {
            instance_id: status.instance_id,
            mirror_generation: status.mirror_generation,
            connection_id: status.connection_id,
        }
    }
}

/// The upstream position (design §2).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Position {
    generation: u64,
    session_id: String,
    seq: u64,
    version: u64,
}

/// The kept mirror.
#[derive(Debug, Clone)]
struct Mirror {
    key: MirrorKey,
    position: Position,
    hub_id: Option<String>,
    history: Option<HistoryPosition>,
    engine: AlarmEngineStatus,
    applied: Option<AlarmAppliedDefinitions>,
    conditions: BTreeMap<String, MirrorCondition>,
}

/// The last event of the alarm server's history that the mirror includes
/// (#480 L1, design `alarm-labels.md` §6.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HistoryPosition {
    pub id: String,
    pub seq: i64,
}

/// The screen's position (`AlarmSnapshot.engine.session` / `seq`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewSession {
    pub id: String,
    pub generation: u64,
}

/// The screen's id of every session: only the generation tells mirrors apart.
const VIEW_SESSION: &str = "server";

/// The mirror as the screen reads it (`server_alarm_snapshot`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewMirror {
    pub session: ViewSession,
    pub seq: u64,
    pub hub_id: Option<String>,
    /// Where the `events` of the changes that follow continue from (none:
    /// the server or the alarm server is older).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub history: Option<HistoryPosition>,
    pub engine: AlarmEngineStatus,
    pub applied: Option<AlarmAppliedDefinitions>,
    pub conditions: Vec<MirrorCondition>,
}

/// One applied `change` for the screen (`server-alarm-change`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewChange {
    pub session: ViewSession,
    pub seq: u64,
    /// Changed conditions; `null` for removed ones.
    pub conditions: BTreeMap<String, Option<MirrorCondition>>,
    pub engine: AlarmEngineStatus,
    pub events: Vec<AlarmEventRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied: Option<AlarmAppliedDefinitions>,
    /// [`ServerAlarmFeed::missed`] when this change was made: the screen sees
    /// a miss with the change, even before it reads the snapshot (#547 Codex).
    pub missed: u64,
    /// [`ServerAlarmFeed::missed_gaps`] when this change was made.
    pub missed_gaps: Vec<MissedGap>,
}

/// One miss of this terminal, in the host's clock (#547 owner): from the last
/// frame applied in order before it to the snapshot that recovered. Fixed on
/// the host so the screen's late handling of events cannot move it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MissedGap {
    /// [`ServerAlarmFeed::missed`] after this miss.
    pub count: u64,
    pub from_ms: u64,
    /// None until the recovering snapshot.
    pub to_ms: Option<u64>,
}

/// How many recent misses are kept for the screen.
const MISSED_GAPS_KEPT: usize = 16;

fn wall_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// What the buzzer must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuzzerStep {
    /// Take the whole set again (a snapshot): never sounds once.
    Sync {
        session: String,
        seq: u64,
        rows: Vec<(String, Unacked)>,
    },
    /// Apply one change; `once` sounds the one-shot ring.
    Apply {
        session: String,
        seq: u64,
        rows: Vec<(String, Option<Unacked>)>,
        once: bool,
    },
    /// The mirror is gone (another setting, another Hub): quiet.
    Stop,
}

/// What one frame asks for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outcome {
    /// The screen reads the snapshot again (state, replacement, resync).
    pub refetch: bool,
    /// The screen applies this change.
    pub change: Option<ViewChange>,
    pub buzzer: Option<BuzzerStep>,
    /// The order cannot be followed: subscribe again (the server then sends
    /// its state and snapshot).
    pub resubscribe: bool,
    /// The alarm source changed (to this).
    pub source: Option<AlarmSource>,
    /// The server PC's provisional-Engine gate changed (to this; #480
    /// P6b-5c).
    pub gate: Option<Option<ProvisionalGateStatus>>,
}

/// Why the kept mirror is not current: this subscription's snapshot is
/// awaited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Awaiting {
    /// No mirror was kept yet (the first one, or after another mirror).
    Connecting,
    /// The stream ended or failed: the old mirror is only a reference.
    Reconnecting,
    /// This terminal missed events (a `resync`, a lost order): the old
    /// mirror is only a reference.
    Resyncing,
}

/// The terminal's copy of the server's mirror.
#[derive(Debug)]
pub struct ServerAlarmFeed {
    status: Option<MirrorStatus>,
    mirror: Option<Mirror>,
    /// Set until this subscription's snapshot is applied.
    awaiting: Option<Awaiting>,
    /// Advanced on every replaced or dropped mirror (never goes back).
    view_generation: u64,
    view_seq: u64,
    /// The buzzer's own sequence (each step is the next one).
    buzzer_seq: u64,
    /// How often this terminal missed events with a kept mirror (#480
    /// P6b-2c): the screen tells the user to check the history.
    missed: u64,
    /// The latest misses (at most [`MISSED_GAPS_KEPT`]), oldest first.
    missed_gaps: std::collections::VecDeque<MissedGap>,
    /// When a frame was last applied in order (host clock), the start of a
    /// following miss.
    last_current_ms: Option<u64>,
    /// The clock of the frame being handled.
    now_ms: u64,
}

impl Default for ServerAlarmFeed {
    fn default() -> Self {
        Self {
            status: None,
            mirror: None,
            awaiting: Some(Awaiting::Connecting),
            view_generation: 0,
            view_seq: 0,
            buzzer_seq: 0,
            missed: 0,
            missed_gaps: std::collections::VecDeque::new(),
            last_current_ms: None,
            now_ms: 0,
        }
    }
}

fn unacked(condition: &MirrorCondition) -> Option<Unacked> {
    let condition = &condition.condition;
    (condition.display == AlarmConditionDisplay::ActiveUnacked)
        .then(|| (condition.occurrence.clone(), condition.recurrence))
}

fn sounds_once(condition: Option<&MirrorCondition>) -> bool {
    condition.is_some_and(|c| c.ack_mode.as_str() == Some(NONE_WITH_SOUND))
}

impl ServerAlarmFeed {
    /// The server's last state (none before the first frame).
    pub fn status(&self) -> Option<&MirrorStatus> {
        self.status.as_ref()
    }

    /// The server's alarm source, once a state was received.
    pub fn source(&self) -> Option<AlarmSource> {
        self.status.as_ref().map(|status| status.alarm_source)
    }

    /// Why the kept mirror is not current (none once this subscription's
    /// snapshot was applied).
    pub fn awaiting(&self) -> Option<Awaiting> {
        self.awaiting
    }

    /// How often this terminal missed events while it kept a mirror (a
    /// `resync` or a lost order; once until the next snapshot).
    pub fn missed(&self) -> u64 {
        self.missed
    }

    /// The latest misses with their times in the host's clock.
    pub fn missed_gaps(&self) -> Vec<MissedGap> {
        self.missed_gaps.iter().copied().collect()
    }

    /// The kept mirror at the screen's position (none before a snapshot);
    /// kept for reference while [`Self::awaiting`].
    pub fn view(&self) -> Option<ViewMirror> {
        self.mirror.as_ref().map(|mirror| ViewMirror {
            session: self.view_session(),
            seq: self.view_seq,
            hub_id: mirror.hub_id.clone(),
            history: mirror.history.clone(),
            engine: mirror.engine.clone(),
            applied: mirror.applied.clone(),
            conditions: mirror.conditions.values().cloned().collect(),
        })
    }

    /// The buzzer step that takes the kept mirror again (after the driver
    /// refused a change, or was reset).
    pub fn buzzer_sync(&mut self) -> BuzzerStep {
        match &self.mirror {
            Some(mirror) => {
                self.buzzer_seq += 1;
                BuzzerStep::Sync {
                    session: mirror.position.session_id.clone(),
                    seq: self.buzzer_seq,
                    rows: mirror
                        .conditions
                        .iter()
                        .filter_map(|(id, c)| unacked(c).map(|row| (id.clone(), row)))
                        .collect(),
                }
            }
            None => BuzzerStep::Stop,
        }
    }

    /// The stream ended or failed: the mirror is kept (not current) and the
    /// next subscription starts with a snapshot. A lost order keeps its
    /// `resyncing`.
    pub fn disconnected(&mut self) -> Outcome {
        if self.awaiting.is_none() {
            self.awaiting = Some(Awaiting::Reconnecting);
        }
        // The delivered gate is not shown as the current one while cut off:
        // dropped here, and the next connection's `State` brings it back
        // (#553 owner).
        let gate = self
            .status
            .as_mut()
            .and_then(|status| status.provisional_gate.take())
            .map(|_| None);
        Outcome {
            refetch: true,
            gate,
            ..Outcome::default()
        }
    }

    pub fn on_event(&mut self, event: MirrorEvent) -> Outcome {
        self.on_event_at(event, wall_ms())
    }

    /// [`Self::on_event`] at `now_ms` (the host's clock when the frame came).
    pub fn on_event_at(&mut self, event: MirrorEvent, now_ms: u64) -> Outcome {
        self.now_ms = now_ms;
        let resync = matches!(event, MirrorEvent::Resync(_));
        let outcome = self.handle(event);
        // A frame applied in order: a later miss starts after it.
        if !resync && self.awaiting.is_none() {
            self.last_current_ms = Some(now_ms);
        }
        outcome
    }

    fn handle(&mut self, event: MirrorEvent) -> Outcome {
        match event {
            MirrorEvent::State(status) => self.on_state(status),
            MirrorEvent::Snapshot(snapshot) => self.on_snapshot(*snapshot),
            MirrorEvent::Change(change) => self.on_change(*change),
            MirrorEvent::Status(status) => {
                let key = MirrorKey {
                    instance_id: status.instance_id,
                    mirror_generation: status.mirror_generation,
                    connection_id: Some(status.connection_id),
                };
                if self.awaiting.is_some() {
                    return Outcome::default();
                }
                let Some(mirror) = self.mirror.as_mut().filter(|m| m.key == key) else {
                    return Outcome::default();
                };
                let position = &mirror.position;
                if status.generation != position.generation
                    || status.session_id != position.session_id
                {
                    return self.lost_order();
                }
                if status.version <= position.version {
                    return Outcome::default();
                }
                mirror.position.version = status.version;
                mirror.engine = status.engine;
                Outcome {
                    refetch: true,
                    ..Outcome::default()
                }
            }
            MirrorEvent::Resync(_) => {
                self.await_again(Awaiting::Resyncing);
                Outcome {
                    refetch: true,
                    ..Outcome::default()
                }
            }
        }
    }

    /// The kept mirror is no longer current until the next snapshot.
    fn await_again(&mut self, reason: Awaiting) {
        if reason == Awaiting::Resyncing
            && self.mirror.is_some()
            && self.awaiting != Some(Awaiting::Resyncing)
        {
            self.missed += 1;
            if self.missed_gaps.len() == MISSED_GAPS_KEPT {
                self.missed_gaps.pop_front();
            }
            self.missed_gaps.push_back(MissedGap {
                count: self.missed,
                from_ms: self.last_current_ms.unwrap_or(self.now_ms),
                to_ms: None,
            });
        }
        self.awaiting = Some(if self.mirror.is_some() {
            reason
        } else {
            Awaiting::Connecting
        });
    }

    fn view_session(&self) -> ViewSession {
        ViewSession {
            id: VIEW_SESSION.into(),
            generation: self.view_generation,
        }
    }

    fn on_state(&mut self, status: MirrorStatus) -> Outcome {
        let source = match &self.status {
            Some(old) if old.alarm_source == status.alarm_source => None,
            _ => Some(status.alarm_source),
        };
        let gate = match &self.status {
            Some(old) if old.provisional_gate == status.provisional_gate => None,
            _ => Some(status.provisional_gate.clone()),
        };
        let key = MirrorKey::of_status(&status);
        let mut outcome = Outcome {
            refetch: true,
            source,
            gate,
            ..Outcome::default()
        };
        if self.mirror.as_ref().is_some_and(|m| m.key != key) {
            // Another mirror: the kept one is not shown as this one's.
            self.mirror = None;
            self.view_generation += 1;
            self.view_seq = 0;
            self.awaiting = Some(Awaiting::Connecting);
        }
        if !status.has_mirror && self.mirror.is_none() {
            outcome.buzzer = Some(BuzzerStep::Stop);
        }
        self.status = Some(status);
        outcome
    }

    fn on_snapshot(&mut self, snapshot: MirrorSnapshot) -> Outcome {
        self.mirror = Some(Mirror {
            key: MirrorKey {
                instance_id: snapshot.instance_id,
                mirror_generation: snapshot.mirror_generation,
                connection_id: Some(snapshot.connection_id),
            },
            position: Position {
                generation: snapshot.generation,
                session_id: snapshot.session_id,
                seq: snapshot.seq,
                version: snapshot.version,
            },
            hub_id: snapshot.hub_id,
            history: snapshot
                .history_id
                .zip(snapshot.history_seq)
                .map(|(id, seq)| HistoryPosition { id, seq }),
            engine: snapshot.engine,
            applied: snapshot.applied,
            conditions: snapshot
                .conditions
                .into_iter()
                .map(|c| (c.condition.id.clone(), c))
                .collect(),
        });
        self.view_generation += 1;
        self.view_seq = 0;
        self.awaiting = None;
        if let Some(gap) = self.missed_gaps.back_mut().filter(|g| g.to_ms.is_none()) {
            gap.to_ms = Some(self.now_ms);
        }
        Outcome {
            refetch: true,
            buzzer: Some(self.buzzer_sync()),
            ..Outcome::default()
        }
    }

    fn on_change(&mut self, change: MirrorChange) -> Outcome {
        let key = MirrorKey {
            instance_id: change.instance_id,
            mirror_generation: change.mirror_generation,
            connection_id: Some(change.connection_id),
        };
        let Some(mirror) = self.mirror.as_mut() else {
            return self.lost_order();
        };
        if self.awaiting.is_some() {
            // The snapshot that follows replaces the kept rows.
            return Outcome::default();
        }
        if mirror.key != key {
            return self.lost_order();
        }
        let position = &mirror.position;
        if change.generation < position.generation {
            return Outcome::default();
        }
        if change.generation > position.generation || change.session_id != position.session_id {
            return self.lost_order();
        }
        if change.seq <= position.seq {
            return Outcome::default();
        }
        if change.seq != position.seq + 1 {
            return self.lost_order();
        }
        mirror.position.seq = change.seq;
        mirror.position.version = mirror.position.version.max(change.version);
        mirror.engine = change.engine.clone();
        if let (Some(history), Some(last)) = (mirror.history.as_mut(), change.events.last()) {
            history.seq = last.seq;
        }
        if change.applied.is_some() {
            mirror.applied = change.applied.clone();
        }
        let mut conditions = BTreeMap::new();
        let mut rows = Vec::new();
        for condition in change.conditions {
            let id = condition.condition.id.clone();
            rows.push((id.clone(), unacked(&condition)));
            mirror.conditions.insert(id.clone(), condition.clone());
            conditions.insert(id, Some(condition));
        }
        for id in change.removed {
            rows.push((id.clone(), None));
            mirror.conditions.remove(&id);
            conditions.insert(id, None);
        }
        // The `ackMode` of the condition after the change (a removed one:
        // as the change named it, if it did).
        let once = change.events.iter().any(|event| {
            event.kind == OCCURRED
                && event.alarm_id.as_ref().is_some_and(|id| {
                    sounds_once(mirror.conditions.get(id))
                        || sounds_once(conditions.get(id).and_then(Option::as_ref))
                })
        });
        let session = mirror.position.session_id.clone();
        self.view_seq += 1;
        self.buzzer_seq += 1;
        Outcome {
            change: Some(ViewChange {
                session: self.view_session(),
                seq: self.view_seq,
                conditions,
                engine: change.engine,
                events: change.events,
                applied: change.applied,
                missed: self.missed,
                missed_gaps: self.missed_gaps(),
            }),
            buzzer: Some(BuzzerStep::Apply {
                session,
                seq: self.buzzer_seq,
                rows,
                once,
            }),
            ..Outcome::default()
        }
    }

    /// The order cannot be followed: forget the position (the mirror stays
    /// for the screen until the new snapshot) and subscribe again.
    fn lost_order(&mut self) -> Outcome {
        self.await_again(Awaiting::Resyncing);
        Outcome {
            refetch: true,
            resubscribe: true,
            ..Outcome::default()
        }
    }
}

/// `new` differs from `old` only in what the server's computer adds: the
/// delivered gate (P6b-5c) or the version of the alarm translations (#607).
pub(crate) fn only_additions_changed(old: Option<&MirrorStatus>, new: &MirrorStatus) -> bool {
    old.is_some_and(|old| {
        old != new
            && MirrorStatus {
                provisional_gate: new.provisional_gate.clone(),
                alarm_texts: new.alarm_texts,
                ..old.clone()
            } == *new
    })
}

#[cfg(test)]
#[path = "server_alarm_tests.rs"]
pub(crate) mod tests;
