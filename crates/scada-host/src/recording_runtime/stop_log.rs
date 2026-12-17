//! One line on stderr for each recording that ends (C6-1): when, and why.
//! The inspection tells a stop by the clock only as `clock`; a long run has
//! to tell whether the clock went back or drifted away (C6 plan §4.1).
use super::StatusWatch;
use scada_runtime::recording_host::{
    RecordingCleanup, RecordingHostStatus, RecordingPhase, RecordingRun, RecordingStopReason,
};

/// Watches `run` until it ends and hands its line to `log`. Another run or a
/// dropped Supervisor ends the watch; the last status is still read.
pub(super) async fn watch(mut status: StatusWatch, run: RecordingRun, log: impl FnOnce(String)) {
    loop {
        let seen = status.borrow_and_update().clone();
        if seen.run.as_ref() != Some(&run) {
            return;
        }
        if ended(&seen) {
            return log(line(&seen, super::setup::now_ms()));
        }
        if status.changed().await.is_err() {
            return;
        }
    }
}

fn ended(status: &RecordingHostStatus) -> bool {
    status.start_error.is_some()
        || status
            .progress
            .as_ref()
            .is_some_and(|p| p.stop_reason.is_some())
        || matches!(
            status.phase,
            RecordingPhase::FinishedUnjoined
                | RecordingPhase::Joined
                | RecordingPhase::Faulted
                | RecordingPhase::NoStore
        )
}

fn line(status: &RecordingHostStatus, now_ms: i64) -> String {
    let progress = status.progress.as_ref();
    let reason = match progress.and_then(|p| p.stop_reason.as_ref()) {
        Some(RecordingStopReason::Completed) => "completed".into(),
        Some(RecordingStopReason::Requested) => "requested".into(),
        Some(RecordingStopReason::Cancelled) => "cancelled".into(),
        Some(RecordingStopReason::Clock(error)) => format!("clock:{error:?}"),
        Some(RecordingStopReason::Source(text)) => format!("source:{text}"),
        Some(RecordingStopReason::Store(text)) => format!("store:{text}"),
        Some(RecordingStopReason::InvalidObservation) => "invalidObservation".into(),
        Some(RecordingStopReason::ArithmeticOverflow) => "arithmeticOverflow".into(),
        None => match &status.start_error {
            Some(text) => format!("start:{text}"),
            None => "unknown".into(),
        },
    };
    let cleanup = match progress.and_then(|p| p.cleanup.as_ref()) {
        Some(RecordingCleanup::Closed) => "closed".into(),
        Some(RecordingCleanup::Interrupted) => "interrupted".into(),
        Some(RecordingCleanup::Failed(text)) => format!("failed:{text}"),
        None => "unknown".to_owned(),
    };
    format!(
        "[banto-scada] recording ended at={} session={} requested={} reason={reason:?} cleanup={cleanup:?}",
        utc(now_ms),
        status.session_id.as_deref().unwrap_or("-"),
        status.stop_requested,
    )
}

/// `2026-12-17T01:02:03.004Z` of a time since the epoch (proleptic
/// Gregorian, days counted from 0000-03-01).
fn utc(ms: i64) -> String {
    let (days, ms) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (
        doy - (153 * mp + 2) / 5 + 1,
        if mp < 10 { mp + 3 } else { mp - 9 },
    );
    let year = yoe + era * 400 + i64::from(month <= 2);
    let (h, m, s) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60);
    format!(
        "{year:04}-{month:02}-{day:02}T{h:02}:{m:02}:{s:02}.{:03}Z",
        ms % 1000
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use scada_historian::recorder::{ClockError, RecorderCounters};
    use scada_runtime::recording_host::RecordingProgress;

    fn stopped(reason: RecordingStopReason) -> RecordingHostStatus {
        RecordingHostStatus {
            run: None,
            session_id: Some("session:a".into()),
            plan: None,
            phase: RecordingPhase::Stopping,
            progress: Some(RecordingProgress {
                counters: RecorderCounters::default(),
                observation: None,
                tick_receipt: None,
                gap_receipt: None,
                stop_reason: Some(reason),
                cleanup: Some(RecordingCleanup::Closed),
            }),
            start_error: None,
            stop_requested: false,
            source_shutdown: None,
        }
    }

    #[test]
    fn a_stop_by_the_clock_tells_which_and_when() {
        for (error, name) in [
            (ClockError::WallRegressed, "WallRegressed"),
            (ClockError::SkewExceeded, "SkewExceeded"),
        ] {
            let status = stopped(RecordingStopReason::Clock(error));
            assert!(ended(&status));
            assert_eq!(
                line(&status, 1_797_469_323_004),
                format!(
                    "[banto-scada] recording ended at=2026-12-17T01:02:03.004Z \
                     session=session:a requested=false reason=\"clock:{name}\" cleanup=\"closed\""
                )
            );
        }
    }

    #[test]
    fn a_running_recording_has_no_line_and_a_failed_text_stays_on_one() {
        let mut status = stopped(RecordingStopReason::Store("disk\nfull".into()));
        assert_eq!(line(&status, 0).lines().count(), 1);
        status.progress = None;
        status.phase = RecordingPhase::Running;
        assert!(!ended(&status));
    }

    #[test]
    fn times_are_utc() {
        assert_eq!(utc(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(utc(1_709_210_096_789), "2024-02-29T12:34:56.789Z");
        assert_eq!(utc(-1), "1969-12-31T23:59:59.999Z");
    }
}
