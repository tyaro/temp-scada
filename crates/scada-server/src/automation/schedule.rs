//! When a timer fires (S10b A2-3, server-automation design §4.1, §4.10).
//!
//! A period fires at the multiples of it since the UNIX epoch, so a restart
//! or an apply keeps the same times; a daily timer fires once a day at the
//! server's local time. Times that passed while the server (or the
//! computer) did not run are dropped, never caught up.

use chrono::{DateTime, Days, NaiveTime, TimeZone, Utc};

/// How late a scheduled time may still fire. Later than this the server was
/// not running at it (suspended, or the clock was moved): it is dropped.
pub(super) const LATEST_MS: u64 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Schedule {
    Every(u64),
    Daily(NaiveTime),
}

impl Schedule {
    pub(crate) fn of(period_ms: Option<f64>, at: Option<&str>) -> Option<Self> {
        match (period_ms, at) {
            (Some(period), None) if period >= 1.0 => Some(Self::Every(period as u64)),
            (None, Some(at)) => NaiveTime::parse_from_str(at, "%H:%M").ok().map(Self::Daily),
            _ => None,
        }
    }

    /// The first scheduled time after `now`. A local time the day does not
    /// have (a clock change) is skipped that day; one it has twice is the
    /// first.
    fn after<Z: TimeZone>(self, now: u64, zone: &Z) -> Option<u64> {
        match self {
            Self::Every(period) => Some((now / period + 1) * period),
            Self::Daily(at) => {
                let utc = DateTime::<Utc>::from_timestamp_millis(i64::try_from(now).ok()?)?;
                let today = utc.with_timezone(zone).date_naive();
                (0..4).find_map(|days| {
                    let local = today.checked_add_days(Days::new(days))?.and_time(at);
                    let due = zone.from_local_datetime(&local).earliest()?;
                    u64::try_from(due.timestamp_millis())
                        .ok()
                        .filter(|due| *due > now)
                })
            }
        }
    }
}

/// One timer's next scheduled time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Timer {
    schedule: Schedule,
    due: Option<u64>,
}

impl Timer {
    pub(crate) fn start<Z: TimeZone>(schedule: Schedule, now: u64, zone: &Z) -> Self {
        Self {
            schedule,
            due: schedule.after(now, zone),
        }
    }

    pub(crate) fn due(&self) -> Option<u64> {
        self.due
    }

    /// The scheduled time to fire at `now`, if one is due, and moves on to
    /// the next. Of several periods passed, only the last is answered.
    pub(crate) fn poll<Z: TimeZone>(&mut self, now: u64, zone: &Z) -> Option<u64> {
        let next = self.schedule.after(now, zone);
        let due = self.due;
        // Also when the clock went back: the next time is an earlier one
        // again (the ledger keeps one scheduled time from firing twice).
        self.due = next;
        let due = due.filter(|due| *due <= now)?;
        let last = match self.schedule {
            Schedule::Every(period) => now / period * period,
            Schedule::Daily(_) => due,
        };
        (now - last <= LATEST_MS).then_some(last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    const DAY: u64 = 86_400_000;

    fn tokyo() -> FixedOffset {
        FixedOffset::east_opt(9 * 3600).unwrap()
    }

    #[test]
    fn a_period_fires_once_at_each_multiple_and_drops_what_passed() {
        let schedule = Schedule::of(Some(1e3), None).unwrap();
        let mut timer = Timer::start(schedule, 10_500, &tokyo());
        assert_eq!(timer.due(), Some(11_000));
        assert_eq!(timer.poll(10_900, &tokyo()), None);
        assert_eq!(timer.poll(11_004, &tokyo()), Some(11_000));
        assert_eq!(timer.poll(11_005, &tokyo()), None);
        // Woken late: the last one only.
        assert_eq!(timer.poll(15_020, &tokyo()), Some(15_000));
        assert_eq!(timer.due(), Some(16_000));
    }

    #[test]
    fn a_time_missed_by_more_than_the_limit_is_dropped() {
        let mut timer = Timer::start(Schedule::Every(60_000), 0, &tokyo());
        assert_eq!(timer.poll(60_000 + LATEST_MS + 1, &tokyo()), None);
        assert_eq!(timer.poll(120_000, &tokyo()), Some(120_000));
    }

    #[test]
    fn a_daily_timer_is_the_servers_local_time() {
        let schedule = Schedule::of(None, Some("08:30")).unwrap();
        // 08:30 in Tokyo is 23:30 UTC the day before.
        let at = 23 * 3_600_000 + 30 * 60_000;
        let mut timer = Timer::start(schedule, at - 1, &tokyo());
        assert_eq!(timer.due(), Some(at));
        assert_eq!(timer.poll(at + 5, &tokyo()), Some(at));
        assert_eq!(timer.due(), Some(at + DAY));
        // Suspended over the next one.
        assert_eq!(timer.poll(at + DAY + 3_600_000, &tokyo()), None);
        assert_eq!(timer.due(), Some(at + 2 * DAY));
    }

    #[test]
    fn a_clock_set_back_is_followed() {
        let mut timer = Timer::start(Schedule::Every(1000), 100_000, &tokyo());
        assert_eq!(timer.poll(50_500, &tokyo()), None);
        assert_eq!(timer.due(), Some(51_000));
    }
}
