//! How a terminal applies the subscription (design §3-9): accept a
//! snapshot, apply changes in `seq` order, and take a new snapshot when a
//! `seq` is skipped, the `instanceId` changes, or the connection is renewed.

use crate::api::ServerEvent;
use crate::ids::InstanceId;

/// Why the subscriber must take a new snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResnapshotReason {
    /// A change arrived before any snapshot (or after a reset).
    NoSnapshot,
    /// One or more `seq` were skipped.
    SeqGap { expected: u64, received: u64 },
    /// The change came from another run of the server.
    InstanceChanged,
}

/// What to do with one event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorStep {
    /// A snapshot: replace the mirrored state.
    Replace,
    /// The next change: apply it.
    Apply,
    /// A change already included in the state (`seq` not after the
    /// position): drop it.
    Ignore,
    /// Drop the mirrored state and subscribe again for a snapshot.
    Resnapshot(ResnapshotReason),
}

/// The subscriber's position: the instance and the last applied `seq`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubscriptionCursor {
    position: Option<(InstanceId, u64)>,
}

impl SubscriptionCursor {
    pub fn new() -> Self {
        Self::default()
    }

    /// The instance whose state is mirrored, if a snapshot is current.
    pub fn instance_id(&self) -> Option<InstanceId> {
        self.position.map(|(id, _)| id)
    }

    /// The last applied `seq`, if a snapshot is current.
    pub fn seq(&self) -> Option<u64> {
        self.position.map(|(_, seq)| seq)
    }

    /// Forgets the position, e.g. after reconnecting: the next event must be
    /// a snapshot.
    pub fn reset(&mut self) {
        self.position = None;
    }

    /// Decides what to do with `event` and moves the position.
    pub fn accept(&mut self, event: &ServerEvent) -> CursorStep {
        match *event {
            ServerEvent::Snapshot {
                instance_id, seq, ..
            } => {
                self.position = Some((instance_id, seq));
                CursorStep::Replace
            }
            ServerEvent::Change {
                instance_id, seq, ..
            } => {
                let Some((current, last)) = self.position else {
                    return CursorStep::Resnapshot(ResnapshotReason::NoSnapshot);
                };
                let step = if instance_id != current {
                    CursorStep::Resnapshot(ResnapshotReason::InstanceChanged)
                } else if seq <= last {
                    return CursorStep::Ignore;
                } else if seq == last + 1 {
                    self.position = Some((current, seq));
                    return CursorStep::Apply;
                } else {
                    CursorStep::Resnapshot(ResnapshotReason::SeqGap {
                        expected: last + 1,
                        received: seq,
                    })
                };
                self.position = None;
                step
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{ServerState, StateChange};

    fn snapshot(id: InstanceId, seq: u64) -> ServerEvent {
        ServerEvent::Snapshot {
            instance_id: id,
            seq,
            state: ServerState::default(),
        }
    }

    fn change(id: InstanceId, seq: u64) -> ServerEvent {
        ServerEvent::Change {
            instance_id: id,
            seq,
            change: StateChange::Notice { text: None },
        }
    }

    #[test]
    fn changes_after_the_snapshot_apply_in_order() {
        let id = InstanceId::generate();
        let mut cursor = SubscriptionCursor::new();
        assert_eq!(cursor.accept(&snapshot(id, 4)), CursorStep::Replace);
        assert_eq!(cursor.accept(&change(id, 4)), CursorStep::Ignore);
        assert_eq!(cursor.accept(&change(id, 5)), CursorStep::Apply);
        assert_eq!(cursor.accept(&change(id, 6)), CursorStep::Apply);
        assert_eq!(cursor.seq(), Some(6));
    }

    #[test]
    fn a_change_without_a_snapshot_asks_for_one() {
        let mut cursor = SubscriptionCursor::new();
        assert_eq!(
            cursor.accept(&change(InstanceId::generate(), 1)),
            CursorStep::Resnapshot(ResnapshotReason::NoSnapshot)
        );
    }

    #[test]
    fn a_skipped_seq_asks_for_a_snapshot_and_forgets_the_position() {
        let id = InstanceId::generate();
        let mut cursor = SubscriptionCursor::new();
        cursor.accept(&snapshot(id, 1));
        assert_eq!(
            cursor.accept(&change(id, 3)),
            CursorStep::Resnapshot(ResnapshotReason::SeqGap {
                expected: 2,
                received: 3
            })
        );
        assert_eq!(cursor.instance_id(), None);
        assert_eq!(
            cursor.accept(&change(id, 4)),
            CursorStep::Resnapshot(ResnapshotReason::NoSnapshot)
        );
    }

    #[test]
    fn another_instance_asks_for_a_snapshot() {
        let mut cursor = SubscriptionCursor::new();
        cursor.accept(&snapshot(InstanceId::generate(), 7));
        assert_eq!(
            cursor.accept(&change(InstanceId::generate(), 8)),
            CursorStep::Resnapshot(ResnapshotReason::InstanceChanged)
        );
    }

    #[test]
    fn reset_requires_a_new_snapshot() {
        let id = InstanceId::generate();
        let mut cursor = SubscriptionCursor::new();
        cursor.accept(&snapshot(id, 1));
        cursor.reset();
        assert_eq!(
            cursor.accept(&change(id, 2)),
            CursorStep::Resnapshot(ResnapshotReason::NoSnapshot)
        );
    }
}
