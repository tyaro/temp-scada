use super::*;
use crate::store::{
    retention::jobs::{JobRequest, JobStepRequest},
    test_support::*,
};
use std::time::Duration;

fn control() -> QueryControl {
    QueryControl::with_timeout(Duration::from_secs(10)).unwrap()
}

#[test]
fn the_overview_gives_the_records_left_and_a_job_in_progress() {
    let directory = TempStore::new();
    let mut store = directory.create();
    let reach = |seen: &RetentionOverview| (seen.oldest_sample_ms, seen.latest_sample_ms);
    let empty = store.retention_overview(&control()).unwrap();
    assert_eq!(reach(&empty), (None, None));
    store.begin_session(spec("a")).unwrap();
    for (sequence, at) in [(1, -5), (2, 1000), (3, 2000)] {
        store.append_tick(tick("a", sequence, at)).unwrap();
    }
    let mut reader = store.reader().unwrap();
    // The reader answers while the session records.
    let seen = reader.retention_overview(&control()).unwrap();
    assert_eq!(seen.recovery.active_session_id.as_deref(), Some("a"));
    assert_eq!(reach(&seen), (Some(-5), Some(2000)));
    store.close_session("a").unwrap();

    let job = JobRequest {
        job_id: "job".into(),
        cutoff_ms: 1500,
        expected_cutoff_ms: None,
    };
    store.begin_retention_job(job, &control()).unwrap();
    let step = JobStepRequest {
        job_id: "job".into(),
        step: 1,
        max_ticks: 1,
    };
    store.step_retention_job(step, &control()).unwrap();
    let seen = store.retention_overview(&control()).unwrap();
    assert_eq!(seen, reader.retention_overview(&control()).unwrap());
    assert_eq!(seen.oldest_sample_ms, Some(1000));
    let active = seen.recovery.active_job.unwrap().status;
    assert_eq!((active.cutoff_ms, active.deleted_ticks), (1500, 1));
}
