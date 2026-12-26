//! The reducer of the server's alarm mirror (#480 P6b-2b): the order, the
//! replacements and the buzzer steps, fed to the real `Buzzer`.
use scada_host::alarm_buzzer::{Buzzer, BuzzerCommand, BuzzerStatus};
use scada_server::{AlarmSource, MirrorEvent};
use serde_json::{json, Value};

use super::{Awaiting, BuzzerStep, MissedGap, Outcome, ServerAlarmFeed};

const INSTANCE: &str = "0193a000-0000-7000-8000-000000000001";
const RESTARTED: &str = "0193a000-0000-7000-8000-000000000002";
const CONNECTION: &str = "0193a000-0000-7000-8000-0000000000c1";

fn event(value: Value) -> MirrorEvent {
    serde_json::from_value(value).expect("a mirror event")
}

fn state(instance: &str, mirror_generation: u64, source: &str, has_mirror: bool) -> MirrorEvent {
    event(json!({
        "type": "state", "instanceId": instance, "mirrorGeneration": mirror_generation,
        "connectionId": CONNECTION, "state": "live", "hasMirror": has_mirror,
        "current": has_mirror, "lastReceivedMs": null, "reason": null,
        "alarmSource": source,
    }))
}

fn condition(id: &str, display: &str, occurrence: &str, recurrence: u32, ack: &str) -> Value {
    json!({
        "id": id, "display": display, "active": display.starts_with("active"),
        "acked": display != "active_unacked" && display != "returned_unacked",
        "occurrence": occurrence, "recurrence": recurrence, "name": "Temp",
        "message": "高温", "severity": "high", "ackMode": ack,
    })
}

fn snapshot(
    instance: &str,
    mirror_generation: u64,
    seq: u64,
    conditions: Vec<Value>,
) -> MirrorEvent {
    event(json!({
        "type": "snapshot", "instanceId": instance, "mirrorGeneration": mirror_generation,
        "connectionId": CONNECTION, "generation": 7, "sessionId": "s1", "seq": seq,
        "version": seq, "hubId": "hub", "engine": { "state": "running" }, "applied": null,
        "conditions": conditions,
    }))
}

fn change(seq: u64, conditions: Vec<Value>, removed: Vec<&str>, events: Vec<Value>) -> MirrorEvent {
    event(json!({
        "type": "change", "instanceId": INSTANCE, "mirrorGeneration": 1,
        "connectionId": CONNECTION, "generation": 7, "sessionId": "s1", "seq": seq,
        "version": seq, "engine": { "state": "running" }, "conditions": conditions,
        "removed": removed, "events": events,
    }))
}

fn resync() -> MirrorEvent {
    event(json!({
        "type": "resync", "instanceId": INSTANCE, "mirrorGeneration": 1,
        "connectionId": CONNECTION, "reason": "lagged",
    }))
}

fn occurred(alarm: &str) -> Value {
    json!({ "seq": 1, "event_id": "e1", "wall_time_ms": 1, "kind": "occurred",
            "alarm_id": alarm, "detail": {} })
}

/// The feed with its buzzer: each step runs on the real `Buzzer`.
#[derive(Default)]
pub(crate) struct Terminal {
    pub(crate) feed: ServerAlarmFeed,
    pub(crate) buzzer: Buzzer,
    sounds: Vec<BuzzerCommand>,
}

impl Terminal {
    pub(crate) fn on(&mut self, event: MirrorEvent) -> Outcome {
        let outcome = self.feed.on_event(event);
        if let Some(step) = outcome.buzzer.clone() {
            self.run(step);
        }
        outcome
    }

    fn run(&mut self, step: BuzzerStep) {
        let commands = match step {
            BuzzerStep::Sync { session, seq, rows } => self.buzzer.sync_rows(&session, seq, rows),
            BuzzerStep::Apply {
                session,
                seq,
                rows,
                once,
            } => self
                .buzzer
                .apply_rows(&session, seq, rows, once)
                .expect("in order"),
            BuzzerStep::Stop => self.buzzer.engine_stopped(),
        };
        self.sounds.extend(commands);
    }

    pub(crate) fn sounds(&mut self) -> Vec<BuzzerCommand> {
        std::mem::take(&mut self.sounds)
    }

    fn started(conditions: Vec<Value>) -> Self {
        let mut terminal = Self::default();
        terminal.on(state(INSTANCE, 1, "alarmServer", true));
        terminal.on(snapshot(INSTANCE, 1, 40, conditions));
        terminal
    }
}

/// The screen starts from where the kept mirror is in the history, not from
/// where the server's snapshot was (#480 L1).
#[test]
fn the_history_position_moves_with_the_events() {
    let mut terminal = Terminal::started(vec![]);
    let shown = |t: &Terminal| serde_json::to_value(t.feed.view().unwrap()).unwrap();
    // An older server gives none, and a change does not make one up.
    terminal.on(change(41, vec![], vec![], vec![occurred("a1")]));
    assert!(shown(&terminal).get("history").is_none());

    let MirrorEvent::Snapshot(mut placed) = snapshot(INSTANCE, 1, 41, vec![]) else {
        unreachable!()
    };
    placed.history_id = Some("h".into());
    placed.history_seq = Some(7);
    terminal.on(MirrorEvent::Snapshot(placed));
    assert_eq!(shown(&terminal)["history"], json!({ "id": "h", "seq": 7 }));
    let mut events = vec![occurred("a1"), occurred("a1")];
    events[0]["seq"] = json!(8);
    events[1]["seq"] = json!(9);
    terminal.on(change(42, vec![], vec![], events));
    assert_eq!(shown(&terminal)["history"]["seq"], 9);
    terminal.on(change(43, vec![], vec![], vec![]));
    assert_eq!(shown(&terminal)["history"]["seq"], 9);
}

#[test]
fn the_source_comes_from_the_state() {
    let mut terminal = Terminal::default();
    assert_eq!(terminal.feed.source(), None);
    let first = terminal.on(state(INSTANCE, 1, "provisional", false));
    assert_eq!(first.source, Some(AlarmSource::Provisional));
    assert!(first.refetch);
    let same = terminal.on(state(INSTANCE, 1, "provisional", false));
    assert_eq!(same.source, None, "only a change is reported");
    let switched = terminal.on(state(INSTANCE, 1, "alarmServer", false));
    assert_eq!(switched.source, Some(AlarmSource::AlarmServer));
    assert_eq!(terminal.feed.source(), Some(AlarmSource::AlarmServer));
}

fn gated(source: &str, gate: Value) -> MirrorEvent {
    let MirrorEvent::State(status) = state(INSTANCE, 1, source, false) else {
        unreachable!()
    };
    let mut value = serde_json::to_value(status).unwrap();
    value["type"] = json!("state");
    value["provisionalGate"] = gate;
    event(value)
}

/// The server PC's gate in the delivered state (#480 P6b-5c): a missing or
/// `null` field is no gate, and only a change is reported; a state that
/// differs in the gate only is told apart (no recheck of this host's own
/// gate on the server PC).
#[test]
fn the_delivered_gate_comes_from_the_state() {
    let pending =
        json!({"gate": "pendingUnverified", "switchPending": true, "reason": "alarm_unreachable"});
    let mut terminal = Terminal::default();
    let first = terminal.on(state(INSTANCE, 1, "provisional", false));
    assert_eq!(first.gate, Some(None));
    let same = terminal.on(gated("provisional", Value::Null));
    assert_eq!(same.gate, None, "only a change is reported");
    let old = terminal.feed.status().cloned();
    let MirrorEvent::State(next) = gated("provisional", pending.clone()) else {
        unreachable!()
    };
    assert!(super::only_additions_changed(old.as_ref(), &next));
    let held = terminal.on(MirrorEvent::State(next));
    let gate = held.gate.expect("changed").expect("a gate");
    assert_eq!(serde_json::to_value(&gate).unwrap(), pending);
    let MirrorEvent::State(switched) = gated("alarmServer", Value::Null) else {
        unreachable!()
    };
    assert!(!super::only_additions_changed(
        terminal.feed.status(),
        &switched
    ));
    assert!(!super::only_additions_changed(None, &switched));
    assert_eq!(terminal.on(MirrorEvent::State(switched)).gate, Some(None));
}

#[test]
fn new_translations_leave_the_mirror_and_a_silenced_buzzer_as_they_are() {
    let mut terminal =
        Terminal::started(vec![condition("a1", "active_unacked", "o1", 0, "manual")]);
    terminal.buzzer.silence();
    terminal.sounds();
    let before = terminal.feed.view();
    let old = terminal.feed.status().cloned();
    let MirrorEvent::State(mut next) = state(INSTANCE, 1, "alarmServer", true) else {
        unreachable!()
    };
    assert_eq!(next.alarm_texts, None, "a server that does not name them");
    next.alarm_texts = Some(scada_server::AlarmTextsVersion {
        id: scada_server::AlarmTextsId::generate(),
    });
    assert!(super::only_additions_changed(old.as_ref(), &next));
    let outcome = terminal.on(MirrorEvent::State(next));
    assert!(outcome.refetch);
    assert_eq!(terminal.feed.view(), before);
    assert_eq!(terminal.sounds(), []);
    assert_eq!(terminal.buzzer.status(), BuzzerStatus::Silenced);
}

#[test]
fn a_cut_off_terminal_drops_the_delivered_gate_until_the_next_state() {
    // Judging received → cut off → reconnected with another gate (#553 owner).
    let judging = json!({"gate": "alarmServerJudging", "switchPending": false, "reason": null});
    let pending =
        json!({"gate": "pendingUnverified", "switchPending": false, "reason": "alarm_unreachable"});
    let mut terminal = Terminal::default();
    let got = terminal.on(gated("provisional", judging));
    assert!(got.gate.expect("changed").is_some());
    let cut = terminal.feed.disconnected();
    assert_eq!(cut.gate, Some(None), "not shown as the current one");
    assert!(terminal
        .feed
        .status()
        .is_some_and(|status| status.provisional_gate.is_none()));
    // Cut off again: nothing more to drop.
    assert_eq!(terminal.feed.disconnected().gate, None);
    let back = terminal.on(gated("provisional", pending.clone()));
    let gate = back.gate.expect("changed").expect("a gate");
    assert_eq!(serde_json::to_value(&gate).unwrap(), pending);
}

#[test]
fn a_snapshot_replaces_and_a_change_follows_in_order() {
    let mut terminal = Terminal::started(vec![condition("a1", "normal", "o0", 0, "manual")]);
    let view = terminal.feed.view().expect("a mirror");
    assert_eq!(view.session.generation, 1);
    assert_eq!(view.seq, 0);
    assert_eq!(view.conditions.len(), 1);

    let applied = terminal.on(change(
        41,
        vec![condition("a2", "active_acked", "o2", 0, "manual")],
        vec!["a1"],
        vec![],
    ));
    let applied_change = applied.change.clone().expect("applied");
    assert_eq!(
        (applied_change.session.generation, applied_change.seq),
        (1, 1)
    );
    assert!(applied_change.conditions["a1"].is_none(), "removed");
    assert!(applied_change.conditions["a2"].is_some());
    assert!(!applied.refetch && !applied.resubscribe);
    let view = terminal.feed.view().unwrap();
    assert_eq!(view.seq, 1);
    assert_eq!(view.conditions[0].condition.id, "a2");

    // Old or repeated: dropped. A gap: subscribe again.
    assert_eq!(
        terminal.on(change(41, vec![], vec![], vec![])),
        Outcome::default()
    );
    let gap = terminal.on(change(43, vec![], vec![], vec![]));
    assert!(gap.resubscribe && gap.refetch && gap.change.is_none());
}

#[test]
fn another_mirror_or_a_restart_starts_over_from_the_snapshot() {
    let mut terminal = Terminal::started(vec![]);
    // A resync: the screen reads again, the next snapshot replaces.
    let resync = terminal.on(resync());
    assert!(resync.refetch && resync.buzzer.is_none());
    terminal.on(snapshot(INSTANCE, 1, 40, vec![]));
    assert_eq!(terminal.feed.view().unwrap().session.generation, 2);

    // A new mirror generation: the kept one is dropped at its state.
    terminal.on(state(INSTANCE, 2, "alarmServer", true));
    assert!(terminal.feed.view().is_none());
    // A change of the old generation now is out of order.
    assert!(terminal.on(change(41, vec![], vec![], vec![])).resubscribe);
    terminal.on(snapshot(INSTANCE, 2, 3, vec![]));
    assert_eq!(terminal.feed.view().unwrap().session.generation, 4);

    // The server restarted: a new instance id.
    terminal.on(state(RESTARTED, 1, "alarmServer", true));
    assert!(terminal.feed.view().is_none());
    terminal.on(snapshot(RESTARTED, 1, 1, vec![]));
    let view = terminal.feed.view().unwrap();
    assert_eq!((view.session.generation, view.seq), (6, 0));
}

#[test]
fn the_buzzer_rings_for_active_unacked_occurrences() {
    let mut terminal = Terminal::started(vec![
        condition("a1", "active_unacked", "o1", 0, "manual"),
        condition("a2", "returned_unacked", "o2", 0, "manual"),
    ]);
    assert_eq!(terminal.sounds(), vec![BuzzerCommand::Loop]);
    assert_eq!(terminal.buzzer.status(), BuzzerStatus::Ringing);
    // Acked: quiet (a returned unacked one does not ring).
    terminal.on(change(
        41,
        vec![condition("a1", "active_acked", "o1", 0, "manual")],
        vec![],
        vec![],
    ));
    assert_eq!(terminal.sounds(), vec![BuzzerCommand::Stop]);
    assert_eq!(terminal.buzzer.status(), BuzzerStatus::Quiet);
}

#[test]
fn a_silence_is_local_and_a_new_occurrence_rings_again() {
    let mut terminal =
        Terminal::started(vec![condition("a1", "active_unacked", "o1", 0, "manual")]);
    terminal.sounds();
    assert_eq!(terminal.buzzer.silence(), vec![BuzzerCommand::Stop]);
    // The same occurrence after a reconnect (same upstream session): silent.
    terminal.on(state(INSTANCE, 2, "alarmServer", true));
    terminal.on(snapshot(
        INSTANCE,
        2,
        40,
        vec![condition("a1", "active_unacked", "o1", 0, "manual")],
    ));
    assert!(terminal.sounds().is_empty());
    assert_eq!(terminal.buzzer.status(), BuzzerStatus::Silenced);
    // A reoccurrence is a new (occurrence, recurrence): rings.
    let mut next = change(
        41,
        vec![condition("a1", "active_unacked", "o1", 1, "manual")],
        vec![],
        vec![],
    );
    if let MirrorEvent::Change(change) = &mut next {
        change.mirror_generation = 2;
    }
    terminal.on(next);
    assert_eq!(terminal.sounds(), vec![BuzzerCommand::Loop]);
}

#[test]
fn none_with_sound_sounds_once_only_from_a_change_event() {
    let with_sound = condition("a1", "normal", "o1", 0, "noneWithSound");
    // A snapshot holding it never sounds once.
    let mut terminal = Terminal::started(vec![with_sound.clone()]);
    assert!(terminal.sounds().is_empty());
    // Its occurrence in a change does.
    terminal.on(change(
        41,
        vec![with_sound.clone()],
        vec![],
        vec![occurred("a1")],
    ));
    assert_eq!(terminal.sounds(), vec![BuzzerCommand::Once]);
    // A `manual` one's occurrence does not sound once (it rings instead).
    terminal.on(change(
        42,
        vec![condition("a2", "active_unacked", "o2", 0, "manual")],
        vec![],
        vec![occurred("a2")],
    ));
    assert_eq!(terminal.sounds(), vec![BuzzerCommand::Loop]);
    // Another event kind of the noneWithSound one: nothing.
    let mut returned = occurred("a1");
    returned["kind"] = json!("returned");
    terminal.on(change(43, vec![], vec![], vec![returned]));
    assert!(terminal.sounds().is_empty());
    // After a resync, the replacing snapshot does not sound the missed one.
    terminal.on(resync());
    terminal.on(snapshot(INSTANCE, 1, 50, vec![with_sound]));
    assert_eq!(
        terminal.sounds(),
        vec![BuzzerCommand::Stop],
        "the ringing a2 is gone; no one-shot ring"
    );
}

#[test]
fn a_mirror_dropped_without_a_new_one_stops_the_buzzer() {
    let mut terminal =
        Terminal::started(vec![condition("a1", "active_unacked", "o1", 0, "manual")]);
    terminal.sounds();
    // Disconnected: the mirror and the ringing stay.
    let lost = terminal.feed.disconnected();
    assert!(lost.refetch && lost.buzzer.is_none());
    assert!(terminal.feed.view().is_some());
    // Another setting: no mirror; quiet.
    let dropped = terminal.on(state(INSTANCE, 2, "alarmServer", false));
    assert_eq!(dropped.buzzer, Some(BuzzerStep::Stop));
    assert_eq!(terminal.sounds(), vec![BuzzerCommand::Stop]);
    assert_eq!(terminal.feed.buzzer_sync(), BuzzerStep::Stop);
}

#[test]
fn the_first_connection_has_no_mirror_and_is_not_current() {
    let mut terminal = Terminal::default();
    assert_eq!(terminal.feed.awaiting(), Some(Awaiting::Connecting));
    assert!(terminal.feed.view().is_none());
    // The stream opened and the state came: still no snapshot.
    terminal.on(state(INSTANCE, 1, "alarmServer", true));
    assert_eq!(terminal.feed.awaiting(), Some(Awaiting::Connecting));
    assert!(terminal.feed.view().is_none());
    // Lost before its snapshot: still the first connection, no reference.
    terminal.feed.disconnected();
    assert_eq!(terminal.feed.awaiting(), Some(Awaiting::Connecting));
    terminal.on(state(INSTANCE, 1, "alarmServer", true));
    terminal.on(snapshot(INSTANCE, 1, 40, vec![]));
    assert_eq!(terminal.feed.awaiting(), None);
    // Another mirror: the old one is dropped, not kept as a reference.
    terminal.on(state(INSTANCE, 2, "alarmServer", true));
    assert_eq!(terminal.feed.awaiting(), Some(Awaiting::Connecting));
    assert!(terminal.feed.view().is_none());
}

#[test]
fn a_reconnect_keeps_the_old_mirror_not_current_until_its_snapshot() {
    let mut terminal =
        Terminal::started(vec![condition("a1", "active_unacked", "o1", 0, "manual")]);
    terminal.sounds();
    assert_eq!(terminal.feed.awaiting(), None);
    terminal.feed.disconnected();
    assert_eq!(terminal.feed.awaiting(), Some(Awaiting::Reconnecting));
    // The new stream is open and its state came (the server is live), but
    // the kept rows are only a reference until the snapshot.
    terminal.on(state(INSTANCE, 1, "alarmServer", true));
    assert_eq!(terminal.feed.awaiting(), Some(Awaiting::Reconnecting));
    assert_eq!(terminal.feed.view().unwrap().conditions.len(), 1);
    assert_eq!(terminal.buzzer.status(), BuzzerStatus::Ringing, "kept");
    terminal.on(snapshot(
        INSTANCE,
        1,
        45,
        vec![condition("a1", "active_unacked", "o1", 0, "manual")],
    ));
    assert_eq!(terminal.feed.awaiting(), None);
    assert!(terminal.sounds().is_empty(), "the same ring set: nothing");
    assert_eq!(terminal.feed.missed(), 0, "a reconnect is not a miss");
    // A lost order is this terminal's gap: resyncing, also after the end.
    terminal.on(change(47, vec![], vec![], vec![]));
    assert_eq!(terminal.feed.awaiting(), Some(Awaiting::Resyncing));
    assert_eq!(terminal.feed.missed(), 1);
    terminal.feed.disconnected();
    assert_eq!(terminal.feed.awaiting(), Some(Awaiting::Resyncing));
    assert_eq!(terminal.feed.missed(), 1, "one miss until the snapshot");
}

#[test]
fn a_resync_keeps_the_old_mirror_not_current_and_does_not_ring_again() {
    let with_sound = condition("a2", "normal", "o2", 0, "noneWithSound");
    let mut terminal = Terminal::started(vec![
        condition("a1", "active_unacked", "o1", 0, "manual"),
        with_sound.clone(),
    ]);
    terminal.sounds();
    let resynced = terminal.on(resync());
    assert!(resynced.refetch && resynced.buzzer.is_none());
    assert_eq!(terminal.feed.awaiting(), Some(Awaiting::Resyncing));
    assert_eq!(terminal.feed.view().unwrap().conditions.len(), 2, "kept");
    assert_eq!(terminal.buzzer.status(), BuzzerStatus::Ringing, "kept");
    // Nothing is applied before the snapshot.
    assert_eq!(
        terminal.on(change(
            41,
            vec![with_sound.clone()],
            vec![],
            vec![occurred("a2")]
        )),
        Outcome::default()
    );
    terminal.on(state(INSTANCE, 1, "alarmServer", true));
    assert_eq!(terminal.feed.awaiting(), Some(Awaiting::Resyncing));
    // The replacement holds the missed occurrence: no one-shot ring.
    terminal.on(snapshot(
        INSTANCE,
        1,
        50,
        vec![
            condition("a1", "active_unacked", "o1", 0, "manual"),
            condition("a2", "active_acked", "o3", 0, "noneWithSound"),
        ],
    ));
    assert_eq!(terminal.feed.awaiting(), None);
    assert!(terminal.sounds().is_empty());
    assert_eq!(terminal.buzzer.status(), BuzzerStatus::Ringing);
}

#[test]
fn a_miss_is_timed_on_the_host_from_the_last_frame_in_order_to_the_recovery() {
    // #547 owner: the screen may handle old changes late; the gap's start is
    // the host's last frame applied in order, not when the screen saw it.
    let mut feed = ServerAlarmFeed::default();
    feed.on_event_at(state(INSTANCE, 1, "alarmServer", true), 1_000);
    feed.on_event_at(snapshot(INSTANCE, 1, 40, vec![]), 2_000);
    feed.on_event_at(change(41, vec![], vec![], vec![]), 50_000);
    assert!(feed.missed_gaps().is_empty());
    feed.on_event_at(resync(), 60_000);
    assert_eq!(
        feed.missed_gaps(),
        vec![MissedGap {
            count: 1,
            from_ms: 50_000,
            to_ms: None
        }],
        "starts at the last frame in order, not at the resync"
    );
    // Frames before the snapshot do not move it.
    feed.on_event_at(change(42, vec![], vec![], vec![]), 61_000);
    feed.on_event_at(snapshot(INSTANCE, 1, 50, vec![]), 65_000);
    assert_eq!(
        feed.missed_gaps(),
        vec![MissedGap {
            count: 1,
            from_ms: 50_000,
            to_ms: Some(65_000)
        }]
    );
    // A change carries the gaps too.
    let outcome = feed.on_event_at(change(51, vec![], vec![], vec![]), 70_000);
    let change = outcome.change.expect("applied");
    assert_eq!(change.missed, 1);
    assert_eq!(change.missed_gaps, feed.missed_gaps());
}
