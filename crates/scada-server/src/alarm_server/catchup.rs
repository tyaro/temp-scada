//! The oldest-first catch-up of `GET /api/v1/alarms/events` (design §5.3,
//! Q8: in P6b only this part and its tests): the cursor `"<history id>:<seq>"`
//! and what one response means for the reader.
//!
//! Upstream (`history.rs`, `store::read_events_after`) numbers the events
//! from 1 without holes, so a hole is a deletion: `gap` is the numbers gone
//! between the cursor and the first returned event. A response stops at a
//! hole in the middle and returns it as the next response's `gap`; when the
//! rows run out before the largest number assigned, `more` stays true and
//! the next response returns the tail as a `gap`. `reset` is another
//! history (`history_changed`) or a cursor not yet assigned
//! (`cursor_ahead`): the events then start again from the current history's
//! beginning. The reader records, in this order, the reset (closing the
//! previous history), the gap, the events, then the next cursor, and reads
//! again while `more`.
//!
//! [`fold_events`] also checks that the response is consistent with the
//! cursor, so a mistaken page is not recorded as a gap or as events.

use super::wire::{EventRow, EventsResponse, Gap, ResetReason};

/// A catch-up cursor: the history id and the last serial number read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EventCursor {
    pub(crate) history_id: String,
    pub(crate) seq: i64,
}

/// Why a cursor could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CursorError {
    /// No `:`.
    NoSeparator,
    /// Nothing before the last `:`.
    EmptyHistoryId,
    /// The part after the last `:` is not a non-negative integer.
    BadSeq,
}

impl EventCursor {
    /// Reads `"<history id>:<seq>"` like upstream `parse_after`: the history
    /// id ends at the last `:`, the seq is ASCII digits only.
    pub(crate) fn parse(text: &str) -> Result<Self, CursorError> {
        let (history_id, seq) = text.rsplit_once(':').ok_or(CursorError::NoSeparator)?;
        if history_id.is_empty() {
            return Err(CursorError::EmptyHistoryId);
        }
        if seq.is_empty() || !seq.bytes().all(|b| b.is_ascii_digit()) {
            return Err(CursorError::BadSeq);
        }
        let seq = seq.parse().map_err(|_| CursorError::BadSeq)?;
        Ok(Self {
            history_id: history_id.to_owned(),
            seq,
        })
    }
}

impl std::fmt::Display for EventCursor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.history_id, self.seq)
    }
}

/// The reader cannot continue in the same history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResetNote {
    pub(crate) reason: ResetReason,
    /// The cursor of the history to close (`None` on a first read).
    pub(crate) previous: Option<EventCursor>,
}

/// What one response asks the reader to record, in this order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CatchUpPage {
    /// Close the previous history first (its rest is a gap of that history).
    pub(crate) reset: Option<ResetNote>,
    /// Serial numbers gone before `events`, in the current history.
    pub(crate) gap: Option<Gap>,
    /// Oldest first, without holes.
    pub(crate) events: Vec<EventRow>,
    /// Store with the events, in the same transaction.
    pub(crate) next: EventCursor,
    /// Read again right away.
    pub(crate) more: bool,
}

/// A response that does not fit the cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CatchUpError {
    /// `next` is not a cursor.
    BadNext(CursorError),
    /// `next` names another history than `history_id`.
    NextInOtherHistory,
    /// The history changed without `reset`.
    HistoryChangedWithoutReset,
    /// The gap does not start right after the read position, or ends
    /// before it starts.
    GapOutOfPlace { expected_from: i64, gap: Gap },
    /// An event is not the next serial number.
    EventOutOfOrder { expected: i64, received: i64 },
    /// `next` is not the last event, the gap's end or the read position.
    NextMismatch { expected: i64, received: i64 },
    /// `more` is true but the page did not move past where it read from
    /// (after a reset: 0). Following `more` would read the same position
    /// forever (#540 owner).
    NoProgress { at: i64 },
}

/// Folds one `/events` response read after `cursor` (`None`: from the
/// beginning of the current history).
pub(crate) fn fold_events(
    cursor: Option<&EventCursor>,
    response: EventsResponse,
) -> Result<CatchUpPage, CatchUpError> {
    let next = EventCursor::parse(&response.next).map_err(CatchUpError::BadNext)?;
    if next.history_id != response.history_id {
        return Err(CatchUpError::NextInOtherHistory);
    }
    let reset = response.reset.then(|| ResetNote {
        reason: response.reset_reason.unwrap_or_default(),
        previous: cursor.cloned(),
    });
    // Where the response reads from: after the cursor, or from the
    // beginning of the current history after a reset.
    let start = match cursor {
        Some(cursor) if reset.is_none() => {
            if cursor.history_id != response.history_id {
                return Err(CatchUpError::HistoryChangedWithoutReset);
            }
            cursor.seq
        }
        _ => 0,
    };
    let mut expected = start + 1;
    if let Some(gap) = response.gap {
        if gap.from != expected || gap.to < gap.from {
            return Err(CatchUpError::GapOutOfPlace {
                expected_from: expected,
                gap,
            });
        }
        expected = gap.to + 1;
    }
    for event in &response.events {
        if event.seq != expected {
            return Err(CatchUpError::EventOutOfOrder {
                expected,
                received: event.seq,
            });
        }
        expected += 1;
    }
    if next.seq != expected - 1 {
        return Err(CatchUpError::NextMismatch {
            expected: expected - 1,
            received: next.seq,
        });
    }
    // Upstream's `read_events_after` moves past the read position whenever
    // it answers `more: true`; a last empty page (`more: false`) is normal.
    if response.more && next.seq <= start {
        return Err(CatchUpError::NoProgress { at: start });
    }
    Ok(CatchUpPage {
        reset,
        gap: response.gap,
        events: response.events,
        next,
        more: response.more,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn event(seq: i64) -> EventRow {
        serde_json::from_value(json!({
            "seq": seq, "event_id": format!("e{seq}"), "wall_time_ms": seq * 1000,
            "source": "alarmServer", "kind": "occurred", "detail": { "kind": "occurred" }
        }))
        .unwrap()
    }

    fn response(
        history_id: &str,
        gap: Option<(i64, i64)>,
        seqs: &[i64],
        next: i64,
        more: bool,
    ) -> EventsResponse {
        EventsResponse {
            history_id: history_id.into(),
            reset: false,
            reset_reason: None,
            gap: gap.map(|(from, to)| Gap { from, to }),
            events: seqs.iter().copied().map(event).collect(),
            next: format!("{history_id}:{next}"),
            more,
        }
    }

    fn cursor(text: &str) -> EventCursor {
        EventCursor::parse(text).unwrap()
    }

    fn seqs(page: &CatchUpPage) -> Vec<i64> {
        page.events.iter().map(|event| event.seq).collect()
    }

    // Ported from upstream `history.rs` `mod tests`.
    #[test]
    fn the_cursor_is_the_history_id_and_a_sequence_number() {
        assert_eq!(
            cursor("abc:12"),
            EventCursor {
                history_id: "abc".into(),
                seq: 12
            }
        );
        assert_eq!(cursor("a:b:0").history_id, "a:b");
        assert_eq!(cursor("a:b:0").to_string(), "a:b:0");
        for (bad, error) in [
            ("", CursorError::NoSeparator),
            ("abc", CursorError::NoSeparator),
            ("abc:", CursorError::BadSeq),
            (":12", CursorError::EmptyHistoryId),
            ("abc:-1", CursorError::BadSeq),
            ("abc:+1", CursorError::BadSeq),
            ("abc:1x", CursorError::BadSeq),
            ("abc:99999999999999999999", CursorError::BadSeq),
        ] {
            assert_eq!(EventCursor::parse(bad), Err(error), "{bad:?}");
        }
    }

    #[test]
    fn the_first_page_reads_from_the_beginning_and_follows_more() {
        let page = fold_events(None, response("h1", None, &[1, 2, 3], 3, true)).unwrap();
        assert_eq!((page.reset.as_ref(), page.gap), (None, None));
        assert_eq!(seqs(&page), [1, 2, 3]);
        assert_eq!(page.next, cursor("h1:3"));
        assert!(page.more);
        let page = fold_events(Some(&page.next), response("h1", None, &[4], 4, false)).unwrap();
        assert_eq!(seqs(&page), [4]);
        assert!(!page.more);
        // Nothing new: the cursor stays.
        let page = fold_events(Some(&cursor("h1:4")), response("h1", None, &[], 4, false)).unwrap();
        assert_eq!((seqs(&page), page.next), (vec![], cursor("h1:4")));
    }

    #[test]
    fn a_gap_at_the_head_comes_before_the_events() {
        // 1 and 2 were deleted by retention.
        let page = fold_events(
            Some(&cursor("h1:0")),
            response("h1", Some((1, 2)), &[3, 4, 5], 5, false),
        )
        .unwrap();
        assert_eq!(page.gap, Some(Gap { from: 1, to: 2 }));
        assert_eq!(seqs(&page), [3, 4, 5]);
    }

    #[test]
    fn a_gap_in_the_middle_is_returned_by_the_next_response() {
        // 3 and 4 were deleted: the first response stops before them.
        let first = fold_events(None, response("h1", None, &[1, 2], 2, true)).unwrap();
        assert_eq!((seqs(&first), first.gap), (vec![1, 2], None));
        assert!(first.more);
        let second = fold_events(
            Some(&first.next),
            response("h1", Some((3, 4)), &[5], 5, false),
        )
        .unwrap();
        assert_eq!(second.gap, Some(Gap { from: 3, to: 4 }));
        assert_eq!(seqs(&second), [5]);
    }

    #[test]
    fn a_gap_at_the_tail_follows_more_after_the_rows_run_out() {
        // The largest assigned is 5 and only 1 to 3 remain.
        let first = fold_events(None, response("h1", None, &[1, 2, 3], 3, true)).unwrap();
        assert!(first.more, "the tail 4..5 is still to come");
        let second = fold_events(
            Some(&first.next),
            response("h1", Some((4, 5)), &[], 5, false),
        )
        .unwrap();
        assert_eq!(second.gap, Some(Gap { from: 4, to: 5 }));
        assert!(second.events.is_empty());
        assert_eq!(second.next, cursor("h1:5"));
        assert!(!second.more);
    }

    #[test]
    fn a_changed_history_resets_and_reads_the_new_one_from_its_beginning() {
        let mut changed = response("h2", Some((1, 1)), &[2, 3], 3, false);
        changed.reset = true;
        changed.reset_reason = Some(ResetReason::HistoryChanged);
        let page = fold_events(Some(&cursor("h1:40")), changed).unwrap();
        assert_eq!(
            page.reset,
            Some(ResetNote {
                reason: ResetReason::HistoryChanged,
                previous: Some(cursor("h1:40")),
            })
        );
        assert_eq!(page.gap, Some(Gap { from: 1, to: 1 }));
        assert_eq!(seqs(&page), [2, 3]);
        assert_eq!(page.next, cursor("h2:3"));
    }

    #[test]
    fn a_cursor_ahead_resets_in_the_same_history() {
        let mut ahead = response("h1", None, &[1, 2], 2, false);
        ahead.reset = true;
        ahead.reset_reason = Some(ResetReason::CursorAhead);
        let page = fold_events(Some(&cursor("h1:99")), ahead).unwrap();
        assert_eq!(seqs(&page), [1, 2]);
        assert_eq!(page.reset.unwrap().reason, ResetReason::CursorAhead);
        // A reset without a reason is still a reset.
        let mut bare = response("h1", None, &[1], 1, false);
        bare.reset = true;
        let page = fold_events(Some(&cursor("h1:99")), bare).unwrap();
        assert_eq!(page.reset.unwrap().reason, ResetReason::Unknown);
    }

    #[test]
    fn a_response_that_does_not_fit_the_cursor_is_refused() {
        let at = cursor("h1:10");
        assert_eq!(
            fold_events(Some(&at), response("h2", None, &[1], 1, false)),
            Err(CatchUpError::HistoryChangedWithoutReset)
        );
        let mut other = response("h1", None, &[11], 11, false);
        other.next = "h2:11".into();
        assert_eq!(
            fold_events(Some(&at), other),
            Err(CatchUpError::NextInOtherHistory)
        );
        let mut broken = response("h1", None, &[11], 11, false);
        broken.next = "h1".into();
        assert_eq!(
            fold_events(Some(&at), broken),
            Err(CatchUpError::BadNext(CursorError::NoSeparator))
        );
        assert_eq!(
            fold_events(Some(&at), response("h1", Some((12, 13)), &[14], 14, false)),
            Err(CatchUpError::GapOutOfPlace {
                expected_from: 11,
                gap: Gap { from: 12, to: 13 }
            })
        );
        assert_eq!(
            fold_events(Some(&at), response("h1", None, &[11, 13], 13, false)),
            Err(CatchUpError::EventOutOfOrder {
                expected: 12,
                received: 13
            })
        );
        assert_eq!(
            fold_events(Some(&at), response("h1", None, &[11], 12, false)),
            Err(CatchUpError::NextMismatch {
                expected: 11,
                received: 12
            })
        );
    }

    /// A page that says "more" without moving past its read position is
    /// refused; the same empty page with `more: false` is the normal end
    /// (#540 owner).
    #[test]
    fn more_without_progress_is_refused() {
        let at = EventCursor::parse("H:3").unwrap();
        assert_eq!(
            fold_events(Some(&at), response("H", None, &[], 3, true)).err(),
            Some(CatchUpError::NoProgress { at: 3 })
        );
        let end = fold_events(Some(&at), response("H", None, &[], 3, false)).unwrap();
        assert!(end.events.is_empty() && !end.more);
        assert_eq!(
            fold_events(None, response("H", None, &[], 0, true)).err(),
            Some(CatchUpError::NoProgress { at: 0 })
        );
        let mut reset = response("H2", None, &[], 0, true);
        reset.reset = true;
        assert_eq!(
            fold_events(Some(&at), reset).err(),
            Some(CatchUpError::NoProgress { at: 0 })
        );
    }
}
