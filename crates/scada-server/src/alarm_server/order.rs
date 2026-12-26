//! The order rules of the alarm stream on the receiving side (design §2
//! "配信の順序", upstream `alarms.rs` "連番と受け手の規則").
//!
//! The position is (`generation`, `session_id`, `seq`, `version`), set by
//! a snapshot. A smaller generation is dropped and a larger one means a new
//! snapshot. In the same generation, another `session_id` also means a new
//! snapshot. A `change` is applied when its `seq` is the next one, dropped
//! when not after the position, and a skipped `seq` means a new snapshot.
//! A `status` does not advance `seq`; it is dropped unless its `version` is
//! newer than the position's (the largest of the snapshot and what was
//! applied), so a queued old status does not roll back a newer snapshot's
//! `engine`. `resync` always means a new snapshot. When the snapshot named
//! its place in the history (`history_seq`), the `events` of the changes
//! continue from it one by one; a hole means a new snapshot too.
//!
//! When the answer is [`StreamStep::Refetch`] the position is cleared: until
//! the next snapshot, everything asks for one again.

use super::wire::{Change, ResyncReason, Snapshot, StatusUpdate};

/// Why a new snapshot is needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RefetchReason {
    /// Nothing has been applied since the last snapshot was dropped.
    NoSnapshot,
    /// The message came from a newer generation (the alarm server restarted).
    NewerGeneration,
    /// Same generation, another session id.
    OtherSession,
    /// One or more `seq` were skipped.
    SeqGap { expected: u64, received: u64 },
    /// The `events` skipped (or repeated) a serial number of the history.
    HistoryGap { expected: i64, received: i64 },
    /// The alarm server asked for it (`resync`).
    Resync(ResyncReason),
}

/// What to do with one message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StreamStep {
    /// Apply it to the mirrored state.
    Apply,
    /// Drop it (older, or already in the state).
    Discard,
    /// Drop the mirrored state and take a new snapshot.
    Refetch(RefetchReason),
}

/// The position the next message is judged against.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Position {
    generation: u64,
    session_id: String,
    seq: u64,
    version: u64,
    /// The last serial number of the history (none: an older alarm server).
    history_seq: Option<i64>,
}

/// The receiver's position in the stream.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct StreamOrder {
    position: Option<Position>,
}

/// How a message's generation and session relate to the position.
enum Session {
    Same,
    Older,
    Refetch(RefetchReason),
}

impl StreamOrder {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Takes a snapshot as the new position (the state is replaced).
    pub(crate) fn snapshot(&mut self, snapshot: &Snapshot) {
        self.position = Some(Position {
            generation: snapshot.generation,
            session_id: snapshot.session_id.clone(),
            seq: snapshot.seq,
            version: snapshot.version,
            history_seq: snapshot.history().map(|(_, seq)| seq),
        });
    }

    /// Judges a `change`; on [`StreamStep::Apply`] the position moves to it.
    pub(crate) fn change(&mut self, change: &Change) -> StreamStep {
        match self.session(change.generation, &change.session_id) {
            Session::Older => StreamStep::Discard,
            Session::Refetch(reason) => self.refetch(reason),
            Session::Same => {
                let Some(position) = self.position.as_mut() else {
                    return self.refetch(RefetchReason::NoSnapshot);
                };
                if change.seq <= position.seq {
                    StreamStep::Discard
                } else if change.seq == position.seq + 1 {
                    if let Some(last) = position.history_seq.as_mut() {
                        for event in &change.events {
                            if event.seq != *last + 1 {
                                let expected = *last + 1;
                                return self.refetch(RefetchReason::HistoryGap {
                                    expected,
                                    received: event.seq,
                                });
                            }
                            *last = event.seq;
                        }
                    }
                    position.seq = change.seq;
                    position.version = position.version.max(change.version);
                    StreamStep::Apply
                } else {
                    let expected = position.seq + 1;
                    self.refetch(RefetchReason::SeqGap {
                        expected,
                        received: change.seq,
                    })
                }
            }
        }
    }

    /// Judges a `status`; on [`StreamStep::Apply`] the version moves to it
    /// (`seq` stays).
    pub(crate) fn status(&mut self, status: &StatusUpdate) -> StreamStep {
        match self.session(status.generation, &status.session_id) {
            Session::Older => StreamStep::Discard,
            Session::Refetch(reason) => self.refetch(reason),
            Session::Same => {
                let Some(position) = self.position.as_mut() else {
                    return self.refetch(RefetchReason::NoSnapshot);
                };
                if status.version <= position.version {
                    StreamStep::Discard
                } else {
                    position.version = status.version;
                    StreamStep::Apply
                }
            }
        }
    }

    /// `resync`: always a new snapshot.
    pub(crate) fn resync(&mut self, reason: ResyncReason) -> StreamStep {
        self.refetch(RefetchReason::Resync(reason))
    }

    fn session(&self, generation: u64, session_id: &str) -> Session {
        let Some(position) = &self.position else {
            return Session::Refetch(RefetchReason::NoSnapshot);
        };
        if generation < position.generation {
            Session::Older
        } else if generation > position.generation {
            Session::Refetch(RefetchReason::NewerGeneration)
        } else if session_id != position.session_id {
            Session::Refetch(RefetchReason::OtherSession)
        } else {
            Session::Same
        }
    }

    fn refetch(&mut self, reason: RefetchReason) -> StreamStep {
        self.position = None;
        StreamStep::Refetch(reason)
    }
}

#[cfg(test)]
mod tests {
    use super::super::wire::{EngineState, EngineStatus};
    use super::*;

    fn engine() -> EngineStatus {
        EngineStatus {
            state: EngineState::Running,
            reason: None,
            pending_reconcile: None,
            unavailable_conditions: None,
            store_error: None,
        }
    }

    fn snapshot(generation: u64, session: &str, seq: u64, version: u64) -> Snapshot {
        Snapshot {
            generation,
            session_id: session.into(),
            seq,
            version,
            hub_id: Some("hub-1".into()),
            history_id: None,
            history_seq: None,
            engine: engine(),
            applied: None,
            conditions: Vec::new(),
        }
    }

    fn change(generation: u64, session: &str, seq: u64, version: u64) -> Change {
        Change {
            generation,
            session_id: session.into(),
            seq,
            version,
            engine: engine(),
            conditions: Vec::new(),
            removed: Vec::new(),
            events: Vec::new(),
            applied: None,
        }
    }

    fn status(generation: u64, session: &str, seq: u64, version: u64) -> StatusUpdate {
        StatusUpdate {
            generation,
            session_id: session.into(),
            seq,
            version,
            engine: engine(),
        }
    }

    /// At generation 3, session `s`, seq 10, version 20.
    fn at_ten() -> StreamOrder {
        let mut order = StreamOrder::new();
        order.snapshot(&snapshot(3, "s", 10, 20));
        order
    }

    #[test]
    fn nothing_is_applied_before_a_snapshot() {
        let mut order = StreamOrder::new();
        assert_eq!(
            order.change(&change(3, "s", 1, 1)),
            StreamStep::Refetch(RefetchReason::NoSnapshot)
        );
        assert_eq!(
            order.status(&status(3, "s", 0, 1)),
            StreamStep::Refetch(RefetchReason::NoSnapshot)
        );
    }

    #[test]
    fn the_next_change_is_applied_and_older_ones_are_dropped() {
        let mut order = at_ten();
        assert_eq!(order.change(&change(3, "s", 10, 20)), StreamStep::Discard);
        assert_eq!(order.change(&change(3, "s", 9, 19)), StreamStep::Discard);
        assert_eq!(order.change(&change(3, "s", 11, 21)), StreamStep::Apply);
        assert_eq!(order.change(&change(3, "s", 11, 21)), StreamStep::Discard);
        assert_eq!(order.change(&change(3, "s", 12, 22)), StreamStep::Apply);
    }

    fn with_events(seq: u64, events: &[i64]) -> Change {
        let mut change = change(3, "s", seq, seq + 10);
        change.events = events
            .iter()
            .map(|n| {
                serde_json::from_value(serde_json::json!({
                    "seq": n, "event_id": format!("e{n}"), "wall_time_ms": 1, "kind": "occurred",
                }))
                .unwrap()
            })
            .collect();
        change
    }

    #[test]
    fn events_continue_from_the_history_position_or_a_new_snapshot_is_taken() {
        let start = |id: Option<&str>, seq: Option<i64>| {
            let mut snapshot = snapshot(3, "s", 10, 20);
            snapshot.history_id = id.map(str::to_owned);
            snapshot.history_seq = seq;
            let mut order = StreamOrder::new();
            order.snapshot(&snapshot);
            order
        };
        let mut order = start(Some("h"), Some(40));
        assert_eq!(order.change(&with_events(11, &[41, 42])), StreamStep::Apply);
        // A change without events keeps the place.
        assert_eq!(order.change(&with_events(12, &[])), StreamStep::Apply);
        assert_eq!(order.change(&with_events(13, &[43])), StreamStep::Apply);
        assert_eq!(
            order.change(&with_events(14, &[44, 46])),
            StreamStep::Refetch(RefetchReason::HistoryGap {
                expected: 45,
                received: 46
            })
        );
        assert_eq!(
            order.change(&with_events(15, &[47])),
            StreamStep::Refetch(RefetchReason::NoSnapshot)
        );
        // An older alarm server gives no position: nothing is checked.
        for (id, seq) in [(None, None), (Some("h"), None), (None, Some(40))] {
            let mut order = start(id, seq);
            assert_eq!(order.change(&with_events(11, &[7, 9])), StreamStep::Apply);
        }
    }

    #[test]
    fn a_skipped_seq_takes_a_new_snapshot_and_clears_the_position() {
        let mut order = at_ten();
        assert_eq!(
            order.change(&change(3, "s", 12, 22)),
            StreamStep::Refetch(RefetchReason::SeqGap {
                expected: 11,
                received: 12
            })
        );
        assert_eq!(
            order.change(&change(3, "s", 11, 21)),
            StreamStep::Refetch(RefetchReason::NoSnapshot)
        );
    }

    #[test]
    fn an_older_generation_is_dropped_and_a_newer_one_takes_a_new_snapshot() {
        let mut order = at_ten();
        assert_eq!(order.change(&change(2, "old", 11, 21)), StreamStep::Discard);
        assert_eq!(order.status(&status(2, "old", 10, 99)), StreamStep::Discard);
        // The position is kept after an older message.
        assert_eq!(order.change(&change(3, "s", 11, 21)), StreamStep::Apply);
        assert_eq!(
            order.change(&change(4, "new", 1, 1)),
            StreamStep::Refetch(RefetchReason::NewerGeneration)
        );
        let mut order = at_ten();
        assert_eq!(
            order.status(&status(4, "new", 0, 1)),
            StreamStep::Refetch(RefetchReason::NewerGeneration)
        );
    }

    #[test]
    fn another_session_of_the_same_generation_takes_a_new_snapshot() {
        let mut order = at_ten();
        assert_eq!(
            order.change(&change(3, "t", 11, 21)),
            StreamStep::Refetch(RefetchReason::OtherSession)
        );
        let mut order = at_ten();
        assert_eq!(
            order.status(&status(3, "t", 10, 21)),
            StreamStep::Refetch(RefetchReason::OtherSession)
        );
    }

    #[test]
    fn a_status_is_applied_only_when_its_version_is_newer() {
        let mut order = at_ten();
        assert_eq!(order.status(&status(3, "s", 10, 20)), StreamStep::Discard);
        assert_eq!(order.status(&status(3, "s", 10, 19)), StreamStep::Discard);
        assert_eq!(order.status(&status(3, "s", 10, 21)), StreamStep::Apply);
        assert_eq!(order.status(&status(3, "s", 10, 21)), StreamStep::Discard);
        // A status does not advance `seq`: the next change is still 11.
        assert_eq!(order.change(&change(3, "s", 11, 22)), StreamStep::Apply);
    }

    #[test]
    fn a_status_queued_before_a_newer_snapshot_is_dropped() {
        let mut order = at_ten();
        // A new snapshot (taken again) already has version 30.
        order.snapshot(&snapshot(3, "s", 12, 30));
        assert_eq!(order.status(&status(3, "s", 10, 25)), StreamStep::Discard);
        assert_eq!(order.status(&status(3, "s", 12, 30)), StreamStep::Discard);
        assert_eq!(order.status(&status(3, "s", 12, 31)), StreamStep::Apply);
    }

    #[test]
    fn a_change_after_a_newer_status_keeps_the_larger_version() {
        let mut order = at_ten();
        assert_eq!(order.status(&status(3, "s", 10, 25)), StreamStep::Apply);
        // The change is applied by `seq` even with a lower version, and the
        // version does not go back: a status at 24 is still old.
        assert_eq!(order.change(&change(3, "s", 11, 23)), StreamStep::Apply);
        assert_eq!(order.status(&status(3, "s", 11, 24)), StreamStep::Discard);
        // A change with a higher version moves the version up to it.
        assert_eq!(order.change(&change(3, "s", 12, 28)), StreamStep::Apply);
        assert_eq!(order.status(&status(3, "s", 12, 27)), StreamStep::Discard);
        assert_eq!(order.status(&status(3, "s", 12, 29)), StreamStep::Apply);
    }

    #[test]
    fn a_resync_always_takes_a_new_snapshot() {
        let mut order = at_ten();
        assert_eq!(
            order.resync(ResyncReason::Lagged),
            StreamStep::Refetch(RefetchReason::Resync(ResyncReason::Lagged))
        );
        assert_eq!(
            order.change(&change(3, "s", 11, 21)),
            StreamStep::Refetch(RefetchReason::NoSnapshot)
        );
        assert_eq!(
            StreamOrder::new().resync(ResyncReason::Gap),
            StreamStep::Refetch(RefetchReason::Resync(ResyncReason::Gap))
        );
    }

    #[test]
    fn a_snapshot_resets_the_position_even_to_an_older_generation() {
        let mut order = at_ten();
        order.snapshot(&snapshot(2, "r", 0, 0));
        assert_eq!(order.change(&change(2, "r", 1, 1)), StreamStep::Apply);
    }
}
