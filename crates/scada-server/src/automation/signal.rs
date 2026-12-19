//! The triggers read from the Hub's values (S10b A2-3, server-automation
//! design §4.3).
//!
//! Each automation keeps the value it saw last, apart from the others': one
//! newly added, or enabled again, starts with none. Without a value before
//! (the start, a disconnection, a bad quality) the next good value is only
//! the value to compare with, never a trigger: a tag already on when it is
//! first seen is not a rising edge.

use banto_tagclient::{ValueEntry, ValueQuality};

use super::definition::Trigger;

/// The value an automation saw last, while it is known.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Signal {
    seen: Option<Seen>,
    // After another subscription took over: the time of the value seen
    // before it. The new one's older values are not changes back, however
    // often they are looked at, until the tag has caught up.
    behind: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Seen {
    v: f64,
    t: i64,
}

impl Signal {
    /// Takes the tag's entry now and answers the value that triggers, if it
    /// does. `switched` says another subscription took over since the last
    /// one.
    pub(crate) fn see(
        &mut self,
        trigger: &Trigger,
        entry: Option<&ValueEntry>,
        switched: bool,
    ) -> Option<f64> {
        let before = self.observe(entry, switched);
        let (before, now) = (before?.v, self.seen?.v);
        let fires = match trigger {
            Trigger::RisingEdge { .. } => before == 0.0 && now != 0.0,
            Trigger::FallingEdge { .. } => before != 0.0 && now == 0.0,
            Trigger::ValueChanged { .. } => before != now,
            Trigger::Timer { .. } => false,
        };
        fires.then_some(now)
    }

    /// Takes the tag's entry now and answers the value before it, if the
    /// two can be compared.
    fn observe(&mut self, entry: Option<&ValueEntry>, switched: bool) -> Option<Seen> {
        let now = entry
            .filter(|entry| entry.q == ValueQuality::Good)
            .and_then(|entry| entry.v.map(|v| Seen { v, t: entry.t }));
        if switched {
            self.behind = self.seen.map(|seen| seen.t).or(self.behind);
        }
        if let (Some(behind), Some(now)) = (self.behind, now) {
            if now.t < behind {
                return None;
            }
            self.behind = None;
        }
        std::mem::replace(&mut self.seen, now)
    }

    /// Takes the tag's entry now, only to know whether it is on.
    pub(crate) fn follow(&mut self, entry: Option<&ValueEntry>, switched: bool) {
        self.observe(entry, switched);
    }

    /// Whether the bit is on; `None` while that is not known.
    pub(crate) fn is_on(&self) -> Option<bool> {
        match self.behind {
            Some(_) => None,
            None => self.seen.map(|seen| seen.v != 0.0),
        }
    }

    pub(crate) fn forget(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(v: Option<f64>, q: &str, t: i64) -> ValueEntry {
        serde_json::from_value(
            json!({ "tag": "A", "v": v, "q": q, "t": t, "value_source": "real" }),
        )
        .unwrap()
    }

    fn fires(trigger: &Trigger, values: &[Option<f64>]) -> Vec<bool> {
        let mut signal = Signal::default();
        values
            .iter()
            .map(|v| {
                let entry = v.map(|v| entry(Some(v), "good", 1));
                signal.see(trigger, entry.as_ref(), false).is_some()
            })
            .collect()
    }

    #[test]
    fn an_edge_needs_the_value_before_it() {
        let tag = || "A".to_owned();
        let (on, off, none) = (Some(1.0), Some(0.0), None);
        let rising = Trigger::RisingEdge { tag: tag() };
        // Already on when first seen, and on again after the value was lost.
        assert_eq!(
            fires(&rising, &[on, on, off, on, on, none, on, off, on]),
            [false, false, false, true, false, false, false, false, true]
        );
        let falling = Trigger::FallingEdge { tag: tag() };
        assert_eq!(
            fires(&falling, &[off, on, off, none, off]),
            [false, false, true, false, false]
        );
        let changed = Trigger::ValueChanged { tag: tag() };
        assert_eq!(
            fires(
                &changed,
                &[Some(3.0), Some(3.0), Some(4.0), none, Some(5.0)]
            ),
            [false, false, true, false, false]
        );
    }

    #[test]
    fn a_value_not_good_is_not_known() {
        let rising = Trigger::RisingEdge { tag: "A".into() };
        for lost in [
            entry(Some(0.0), "bad", 2),
            entry(Some(0.0), "stale", 2),
            entry(None, "good", 2),
        ] {
            let mut signal = Signal::default();
            signal.see(&rising, Some(&entry(Some(0.0), "good", 1)), false);
            assert_eq!(signal.see(&rising, Some(&lost), false), None);
            let on = entry(Some(1.0), "good", 3);
            assert_eq!(signal.see(&rising, Some(&on), false), None);
        }
    }

    #[test]
    fn an_older_value_of_the_next_subscription_is_not_a_second_edge() {
        let rising = Trigger::RisingEdge { tag: "A".into() };
        let mut signal = Signal::default();
        let on = entry(Some(1.0), "good", 5);
        signal.see(&rising, Some(&entry(Some(0.0), "good", 1)), false);
        assert!(signal.see(&rising, Some(&on), false).is_some());
        let older = entry(Some(0.0), "good", 4);
        assert_eq!(signal.see(&rising, Some(&older), true), None);
        assert_eq!(signal.is_on(), None);
        // Looked at again for another tag's change, then caught up.
        assert_eq!(signal.see(&rising, Some(&older), false), None);
        assert_eq!(signal.see(&rising, Some(&on), false), None);
        assert_eq!(signal.is_on(), Some(true));
        // Caught up: the next change counts.
        let off = entry(Some(0.0), "good", 6);
        assert_eq!(signal.see(&rising, Some(&off), false), None);
        let again = entry(Some(1.0), "good", 7);
        assert!(signal.see(&rising, Some(&again), false).is_some());
    }

    #[test]
    fn an_older_value_after_a_lost_one_is_not_compared_with() {
        let rising = Trigger::RisingEdge { tag: "A".into() };
        let mut signal = Signal::default();
        let on = entry(Some(1.0), "good", 5);
        signal.see(&rising, Some(&entry(Some(0.0), "good", 1)), false);
        assert!(signal.see(&rising, Some(&on), false).is_some());
        // The next subscription has no value of it yet.
        assert_eq!(signal.see(&rising, None, true), None);
        let older = entry(Some(0.0), "good", 4);
        assert_eq!(signal.see(&rising, Some(&older), false), None);
        assert_eq!(signal.see(&rising, Some(&on), false), None);
    }
}
