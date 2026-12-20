//! Serial catch-up of completed local days. Durable progress is the verified
//! publication for each day; the scanning cursor is only an in-process hint.
use super::{LocalDate, Result};
use serde::Deserialize;
use std::future::Future;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::watch;

const DAY_MS: i64 = 86_400_000;

pub struct Schedule {
    project: String,
    plan: String,
    first: LocalDate,
    offset: i64,
}

impl Schedule {
    pub fn parse(json: &str) -> Result<Self> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct Settings {
            project_id: String,
            plan_id: String,
            first_day: String,
            utc_offset_minutes: i32,
        }
        let s: Settings = serde_json::from_str(json)?;
        let first = LocalDate::parse_yyyymmdd(&s.first_day).ok_or("invalid firstDay")?;
        if first.year < 1
            || LocalDate::from_epoch_ms(first.to_days_since_epoch() * DAY_MS, 0) != first
            || !(-840..=840).contains(&s.utc_offset_minutes)
            || s.project_id.trim().is_empty()
            || s.plan_id.trim().is_empty()
        {
            return Err("invalid committed-day schedule".into());
        }
        Ok(Self {
            project: s.project_id,
            plan: s.plan_id,
            first,
            offset: i64::from(s.utc_offset_minutes) * 60_000,
        })
    }
    pub fn project_id(&self) -> &str {
        &self.project
    }
    pub fn plan_id(&self) -> &str {
        &self.plan
    }
    pub fn utc_offset_ms(&self) -> i64 {
        self.offset
    }

    pub async fn run<F, Fut>(&self, stop: watch::Receiver<bool>, check: F)
    where
        F: FnMut(LocalDate) -> Fut,
        Fut: Future<Output = Result<()>>,
    {
        self.run_with_clock(
            stop,
            || {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0)
            },
            check,
        )
        .await
    }

    pub(super) async fn run_with_clock<F, Fut>(
        &self,
        mut stop: watch::Receiver<bool>,
        now: impl Fn() -> i64,
        mut check: F,
    ) where
        F: FnMut(LocalDate) -> Fut,
        Fut: Future<Output = Result<()>>,
    {
        let mut cursor = self.first.to_days_since_epoch();
        // Retry failed days separately so an incomplete first day does not force
        // a full source re-read of every subsequent successful publication.
        let mut held = std::collections::VecDeque::<(i64, tokio::time::Instant)>::new();
        loop {
            if *stop.borrow() || stop.has_changed().is_err() {
                return;
            }
            let local_ms = now() + self.offset;
            let today = local_ms.div_euclid(DAY_MS);
            let retry_now = tokio::time::Instant::now();
            let day = if cursor < today {
                cursor += 1;
                Some(cursor - 1)
            } else if held
                .front()
                .is_some_and(|&(day, at)| day < today && at <= retry_now)
            {
                held.pop_front().map(|(day, _)| day)
            } else {
                None
            };
            let delay = if let Some(day) = day {
                let date = LocalDate::from_epoch_ms(day * DAY_MS, 0);
                if let Err(error) = check(date).await {
                    eprintln!(
                        "[banto-scada] committed day {} held: {error}",
                        date.to_yyyymmdd()
                    );
                    held.push_back((day, tokio::time::Instant::now() + Duration::from_secs(60)));
                }
                Duration::from_secs(1)
            } else {
                let midnight = Duration::from_millis((DAY_MS - local_ms.rem_euclid(DAY_MS)) as u64);
                let poll = Duration::from_secs(60).min(midnight);
                held.front()
                    .filter(|(day, _)| *day < today)
                    .map_or(poll, |(_, at)| {
                        poll.min(at.saturating_duration_since(retry_now))
                    })
            };
            tokio::select! {
                _ = tokio::time::sleep(delay) => {}
                _ = stop.changed() => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicI64, Ordering},
        Arc,
    };
    use tokio::sync::mpsc;

    #[tokio::test(start_paused = true)]
    async fn catches_up_retries_and_observes_the_fixed_offset_midnight() {
        let schedule = Schedule::parse(
            r#"{"projectId":"p","planId":"r","firstDay":"19700101","utcOffsetMinutes":540}"#,
        )
        .unwrap();
        let clock = Arc::new(AtomicI64::new(3 * DAY_MS - schedule.offset - 1));
        let time = clock.clone();
        let (stop, rx) = watch::channel(false);
        let (seen, mut days) = mpsc::unbounded_channel();
        let worker = tokio::spawn(async move {
            let mut held = true;
            schedule
                .run_with_clock(
                    rx,
                    || time.load(Ordering::SeqCst),
                    |date| {
                        seen.send(date.day).unwrap();
                        let refuse = date.day == 1 && std::mem::take(&mut held);
                        std::future::ready(if refuse {
                            Err("incomplete day".into())
                        } else {
                            Ok(())
                        })
                    },
                )
                .await;
        });
        assert_eq!(days.recv().await, Some(1));
        assert_eq!(days.recv().await, Some(2));
        clock.fetch_add(1, Ordering::SeqCst);
        assert_eq!(days.recv().await, Some(3));
        assert_eq!(days.recv().await, Some(1));
        stop.send_replace(true);
        worker.await.unwrap();
        assert_eq!(days.recv().await, None);
    }

    #[test]
    fn rejects_invalid_dates_targets_and_offsets() {
        for (day, offset, project) in [
            ("20260229", 0, "p"),
            ("20261301", 0, "p"),
            ("20260201", 841, "p"),
            ("20260201", 0, ""),
        ] {
            assert!(Schedule::parse(&serde_json::json!({"projectId":project,"planId":"r","firstDay":day,"utcOffsetMinutes":offset}).to_string()).is_err());
        }
    }

    #[tokio::test]
    async fn stopping_finishes_the_current_day_without_starting_another() {
        let schedule = Schedule::parse(
            r#"{"projectId":"p","planId":"r","firstDay":"19700101","utcOffsetMinutes":0}"#,
        )
        .unwrap();
        let (stop, rx) = watch::channel(false);
        let (entered, started) = tokio::sync::oneshot::channel();
        let (finish, done) = tokio::sync::oneshot::channel();
        let mut pass = Some((entered, done));
        let worker = tokio::spawn(async move {
            schedule
                .run_with_clock(
                    rx,
                    || 3 * DAY_MS,
                    |date| {
                        let (entered, done) =
                            pass.take().expect("started another day while stopping");
                        async move {
                            entered.send(date.day).unwrap();
                            done.await.unwrap();
                            Ok(())
                        }
                    },
                )
                .await;
        });
        assert_eq!(started.await.unwrap(), 1);
        stop.send_replace(true);
        assert!(!worker.is_finished());
        finish.send(()).unwrap();
        worker.await.unwrap();
    }
}
