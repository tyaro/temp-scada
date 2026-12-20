//! Opt-in disk benchmark. Use a separate test process for each layout.
use super::*;
use h::{evidence::ClockStamp, recording_plan::ActivateRecordingPlanRequest};
use std::{
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

const MIDNIGHT: i64 = 86_400_000;

fn activate(writer: &mut SqliteStore, id: &str, revision: u64, at_ms: i64) {
    let control = h::query::QueryControl::with_timeout(Duration::from_secs(10)).unwrap();
    writer
        .activate_recording_plan(
            &ActivateRecordingPlanRequest {
                activation_id: format!("begin-{id}"),
                session_id: id.into(),
                expected_applied_revision: revision,
                expected_mapping_revision: revision,
                expected_retention_applied_revision: 1,
                start: stamp(id, at_ms),
            },
            &control,
        )
        .unwrap();
}

fn stamp(id: &str, at_ms: i64) -> ClockStamp {
    ClockStamp {
        clock_epoch: id.into(),
        at_ms,
    }
}

fn sample(id: &str, sequence: u64, time: i64) -> h::Tick {
    let mut t = tick(sequence, time);
    t.session_id = id.into();
    t.clock_epoch = id.into();
    t.observations[0].value = Some(h::ObservationValue::Number((time % 321_000) as f64));
    let bit = &mut t.observations[1];
    bit.value = Some(h::ObservationValue::Bool(sequence % 2 == 1));
    bit.reason = None;
    bit.quality = Some(h::Quality::Good);
    t
}

fn bytes(path: &Path) -> u64 {
    fs::read_dir(path)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            if e.file_type().unwrap().is_dir() {
                bytes(&e.path())
            } else {
                e.metadata().unwrap().len()
            }
        })
        .sum()
}

#[derive(Default)]
struct Appends {
    latency_us: Vec<u128>,
    errors: usize,
    needs_reopen: usize,
    first_error: Option<String>,
}

impl Appends {
    fn append(&mut self, writer: &mut SqliteStore, seq: u64, slot: u64) -> bool {
        let value = sample("live", seq, 2 * MIDNIGHT + (slot as i64 - 1) * 1000);
        let begin = Instant::now();
        match writer.append_tick(value) {
            Ok(_) => {
                self.latency_us.push(begin.elapsed().as_micros());
                true
            }
            Err(e) => {
                self.errors += 1;
                self.needs_reopen += usize::from(matches!(e, h::StoreError::NeedsReopen));
                self.first_error.get_or_insert_with(|| format!("{e:?}"));
                false
            }
        }
    }
    fn report(&mut self, phase: &str) {
        self.latency_us.sort_unstable();
        let n = self.latency_us.len();
        let percentile = |p| {
            self.latency_us
                .get((n * p as usize).div_ceil(100).saturating_sub(1))
                .copied()
        };
        println!(
            "append {phase}: ok={n} errors={} needs_reopen={} first={:?} p50/p95/max_us={:?}/{:?}/{:?}",
            self.errors,
            self.needs_reopen,
            self.first_error,
            percentile(50),
            percentile(95),
            self.latency_us.last()
        );
    }
}

#[tokio::test]
#[ignore = "manual synthetic SQLite disk and concurrency measurement"]
async fn historian_day_load() {
    let split = match std::env::var("SCADA_LOAD_LAYOUT").as_deref() {
        Ok("single") => false,
        Ok("split") => true,
        _ => panic!("set SCADA_LOAD_LAYOUT to single or split"),
    };
    let ticks: i64 = std::env::var("SCADA_LOAD_TICKS")
        .unwrap_or_else(|_| "86400".into())
        .parse()
        .unwrap();
    assert!((2..=86400).contains(&ticks) && ticks % 2 == 0);
    let (mut f, req, _) = recorded_day(split, ticks, MIDNIGHT);
    let db = f.db();
    activate(
        &mut f.writer,
        "live",
        if split { 2 } else { 1 },
        2 * MIDNIGHT,
    );
    let parent = f.stage.join("day");
    let owner = serde_json::json!({"ownerEpoch":1});
    let realtime = std::env::var("SCADA_LOAD_REALTIME").as_deref() == Ok("1");
    let pace = Duration::from_millis(if realtime { 1000 } else { 50 });
    let baseline_ticks = if realtime { 10 } else { 100 };
    let mut deadline = Instant::now();
    let mut wait = move || {
        if realtime {
            deadline += pace;
            std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
        } else {
            std::thread::sleep(pace);
        }
    };
    let mut base = Appends::default();
    for seq in 1..=baseline_ticks {
        assert!(base.append(&mut f.writer, seq, seq));
        wait();
    }
    base.report("baseline");
    let phase = std::sync::Arc::new(AtomicUsize::new(0));
    let shared = phase.clone();
    let mut writer = f.writer;
    let worker = std::thread::spawn(move || {
        let mut stats: [Appends; 3] = Default::default();
        let mut seq = baseline_ticks + 1;
        let mut slot = seq;
        loop {
            let phase = shared.load(Ordering::Acquire);
            if phase >= stats.len() {
                break;
            }
            if stats[phase].append(&mut writer, seq, if realtime { slot } else { seq }) {
                seq += 1;
            }
            slot += 1;
            wait();
        }
        (writer, stats, seq - 1)
    });
    let result: Result<()> = async {
        let t = Instant::now();
        let candidate =
            seal::prepare(&f.source, &f.stage, &parent, req.clone(), "desired:1").await?;
        println!("prepare_s={:.3}", t.elapsed().as_secs_f64());
        phase.store(1, Ordering::Release);
        let t = Instant::now();
        let lease = candidate.publish(&owner, |write| write())?;
        println!(
            "publish_s={:.3} generation_bytes={}",
            t.elapsed().as_secs_f64(),
            bytes(lease.path())
        );
        phase.store(2, Ordering::Release);
        let t = Instant::now();
        let (reader, limit) = seal::resume(
            &f.source,
            &parent,
            req.clone(),
            "desired:1",
            &owner,
            |verify| verify(),
        )
        .await?
        .ok_or("no publication")?;
        println!("resume_s={:.3} limit={limit}", t.elapsed().as_secs_f64());
        assert_eq!(reader.path(), lease.path());
        Ok(())
    }
    .await;
    phase.store(3, Ordering::Release);
    let (writer, mut stats, last) = worker.join().unwrap();
    f.writer = writer;
    for (s, name) in stats.iter_mut().zip(["prepare", "publish", "resume"]) {
        s.report(name);
    }
    for (id, n) in [("am", ticks / 2), ("pm", ticks / 2), ("live", last as i64)] {
        let counts: (i64, i64, i64, i64) = db
            .query_row(
                "SELECT count(*), count(DISTINCT sequence), min(sequence), max(sequence)
             FROM observations WHERE session_id = ?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(counts, (2 * n, n, 1, n));
    }
    let integrity: String = db
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");
    println!(
        "consistent=true live_ticks={last} source_after_bytes={} close_result={result:?}",
        bytes(&f.source)
    );
    drop(db);
    f.finish();
    result.unwrap();
}

fn recorded_day(split: bool, ticks: i64, start_of_day: i64) -> (Fixture, Request, SessionSpec) {
    let mut f = Fixture::new();
    println!(
        "load pid={} split={split} ticks={ticks} temp={}",
        std::process::id(),
        f.root.display()
    );
    let db = f.db();
    let mut req = Fixture::request();
    req.date = LocalDate::from_epoch_ms(start_of_day, 0);
    let mut spec: SessionSpec = serde_json::from_str(
        &db.query_row(
            "SELECT spec_json FROM sessions WHERE session_id='test'",
            [],
            |r| r.get::<_, String>(0),
        )
        .unwrap(),
    )
    .unwrap();
    f.writer
        .close_timed_session("test", stamp("clock", 2000))
        .unwrap();
    // A new segment for the boolean replaces the numeric fixture segment.
    let bit = &mut spec.members[1];

    bit.segment_id = "bool".into();
    bit.value_type = ValueType::Bool;
    register_day_plan(&mut f.writer, spec.clone(), 1);
    let fill = Instant::now();
    for (half, id) in ["am", "pm"].into_iter().enumerate() {
        let start = start_of_day + half as i64 * MIDNIGHT / 2;
        let end = start + MIDNIGHT / 2;
        if split && half == 1 {
            spec.members[0].segment_id = "new-unit".into();
            spec.members[0].unit = Some("kPa".into());
            register_day_plan(&mut f.writer, spec.clone(), 2);
        }
        activate(
            &mut f.writer,
            id,
            if split && half == 1 { 2 } else { 1 },
            start,
        );
        for i in 0..ticks / 2 {
            f.writer
                .append_tick(sample(id, (i + 1) as u64, start + i * 1000))
                .unwrap();
        }
        let gap = start + ticks / 2 * 1000;
        if gap < end {
            f.writer
                .record_gap(GapEvidence {
                    session_id: id.into(),
                    gap_id: "short-run".into(),
                    clock_epoch: id.into(),
                    from_ms: gap,
                    to_ms: end,
                    observed_at_ms: end,
                    reason: GapReason::StorageLoss,
                })
                .unwrap();
        }
        f.writer.close_timed_session(id, stamp(id, end)).unwrap();
        println!("filled {id} elapsed_s={:.3}", fill.elapsed().as_secs_f64());
    }
    println!("source_before_bytes={}", bytes(&f.source));
    (f, req, spec)
}

struct AlternatingSource(u64);
impl scada_historian::recorder::SnapshotSource for AlternatingSource {
    fn capture(
        &mut self,
    ) -> std::result::Result<Vec<h::TickObservation>, scada_historian::recorder::SourceError> {
        self.0 += 1;
        Ok(sample("live", self.0, self.0 as i64 * 1000).observations)
    }
}

async fn record_across_switch(split: bool, ticks: i64, switch_delay: Duration) {
    use scada_historian::recorder::{
        ManagedRecorderStart, Recorder, RecorderConfig, RecorderState, SystemRecorderClock,
    };
    use std::sync::{atomic::AtomicBool, mpsc, Arc};
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let yesterday = (now_ms / MIDNIGHT - 1) * MIDNIGHT;
    let (mut f, req, mut spec) = recorded_day(split, ticks, yesterday);
    let db = f.db();
    let parent = f.stage.join("day");
    let owner = serde_json::json!({"ownerEpoch":1});
    spec.session_id = "live".into();
    let control = h::query::QueryControl::with_timeout(Duration::from_secs(10)).unwrap();
    let applied = f
        .writer
        .recording_plan_state(&control)
        .unwrap()
        .applied
        .unwrap()
        .receipt;
    let config = RecorderConfig {
        session: spec,
        plan: applied.plan,
        period_ms: 1000,
        slot_count: None,
        max_clock_skew_ms: 1000,
    };
    let binding = ManagedRecorderStart {
        activation_id: "live".into(),
        expected_applied_revision: applied.applied_revision,
        expected_mapping_revision: applied.mapping_revision.unwrap(),
        expected_retention_applied_revision: 1,
    };
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = stop.clone();
    let (sent, receipts) = mpsc::channel();
    let mut writer = f.writer;
    let worker = std::thread::spawn(move || {
        let mut clock = SystemRecorderClock::new("live".into()).unwrap();
        let (mut recorder, _) =
            Recorder::start_managed(&mut writer, config, binding, &mut clock, &control).unwrap();
        let cancel = h::query::CancellationToken::default();
        let mut source = AlternatingSource(0);
        while !stopping.load(Ordering::Acquire) {
            let step = recorder.step(&mut writer, &mut source, &mut clock, &cancel);
            assert_eq!(step.state, RecorderState::Running, "{:?}", step.terminal);
            let n = step.tick_receipt.unwrap().committed_through;
            assert_eq!(
                step.observation.unwrap().slot + 1,
                n + step.counters.missed_slots
            );
            sent.send(n).unwrap();
        }
        let counts = recorder.stop(&mut writer, &mut clock).counters;
        (writer, counts)
    });
    let next = || -> Result<u64> {
        receipts.try_iter().for_each(drop);
        Ok(receipts.recv_timeout(Duration::from_secs(4))?)
    };
    let trial: Result<()> = async {
        let first = next()?;
        let candidate =
            seal::prepare(&f.source, &f.stage, &parent, req.clone(), "desired:1").await?;
        let before_publish = next()?;
        let generation = candidate.publish(&owner, |switch| {
            let during = next()?;
            println!("recorded during publication slot={during} before={before_publish}");
            seal::SWITCH_DELAY.with(|delay| delay.set(switch_delay));
            switch()
        })?;
        if !switch_delay.is_zero() {
            // First commit can be the tick that was waiting at the switch.
            next()?;
            next()?;
        }
        let (resumed, _) = seal::resume(&f.source, &parent, req, "desired:1", &owner, |check| {
            println!("recorded during resume slot={}", next()?);
            check()
        })
        .await?
        .ok_or("missing publication")?;
        assert_eq!(generation.path(), resumed.path());
        println!("first={first} after_resume={}", next()?);
        Ok(())
    }
    .await;
    stop.store(true, Ordering::Release);
    let (writer, counts) = worker.join().unwrap();
    f.writer = writer;
    trial.unwrap();
    let n = counts.committed_ticks;
    assert_eq!(counts.captured_snapshots, n);
    assert_eq!(counts.resolved_slots, n + counts.missed_slots);
    let gaps: u64 = u64::try_from(db.query_row(
        "SELECT count(*) FROM recording_gaps WHERE session_id='live' AND reason='samplingMissed'",
        [], |r| r.get::<_, i64>(0)
    ).unwrap()).unwrap();
    assert_eq!(counts.committed_gaps, gaps);
    if switch_delay.is_zero() {
        assert_eq!((counts.missed_slots, gaps), (0, 0));
    } else {
        assert!(counts.missed_slots > 0 && gaps > 0);
    }
    let rows: Vec<(i64, i64, i64)> = db
        .prepare(
            "SELECT sequence,count(number_value),count(bool_value) FROM observations
         WHERE session_id='live' GROUP BY sequence ORDER BY sequence",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(rows, (1..=n as i64).map(|i| (i, 1, 1)).collect::<Vec<_>>());
    assert_eq!(
        db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "ok"
    );
    println!(
        "recorder committed={n} observations={} missed={} gaps={gaps}",
        2 * n,
        counts.missed_slots
    );
    drop(db);
    f.finish();
}

#[tokio::test]
async fn recorder_keeps_every_slot_across_day_switch() {
    record_across_switch(true, 20, Duration::ZERO).await;
}

#[tokio::test]
#[ignore = "manual 24-hour synthetic history and real 1 Hz managed recorder"]
async fn full_day_recorder() {
    let split = match std::env::var("SCADA_LOAD_LAYOUT").as_deref() {
        Ok("single") => false,
        Ok("split") => true,
        _ => panic!("set SCADA_LOAD_LAYOUT to single or split"),
    };
    record_across_switch(split, 86400, Duration::ZERO).await;
}

#[tokio::test]
async fn source_change_after_recheck_keeps_the_previous_publication() {
    let (mut f, req, _) = recorded_day(true, 20, MIDNIGHT);
    activate(&mut f.writer, "live", 2, 2 * MIDNIGHT);
    let parent = f.stage.join("day");
    let owner = serde_json::json!({"ownerEpoch":1});
    let prepare = || seal::prepare(&f.source, &f.stage, &parent, req.clone(), "desired:1");
    drop(
        prepare()
            .await
            .unwrap()
            .publish(&owner, |switch| switch())
            .unwrap(),
    );
    let pointer = parent.join("published.json");
    let previous = fs::read(&pointer).unwrap();
    let db = f.db();
    let mutate = "UPDATE observations SET number_value = number_value + ?1
                  WHERE session_id='am' AND series_id='a' AND sequence=1";
    let stale = seal::resume(
        &f.source,
        &parent,
        req.clone(),
        "desired:1",
        &owner,
        |check| {
            assert_eq!(db.execute(mutate, [1])?, 1);
            check()
        },
    )
    .await;
    assert!(stale.is_err());
    assert_eq!(db.execute(mutate, [-1]).unwrap(), 1);
    let pending = prepare().await.unwrap();
    let error = pending
        .publish(&owner, |switch| {
            let changed = db.execute(
                "UPDATE observations SET number_value=123.5
                 WHERE session_id='am' AND series_id='a' AND sequence=1",
                [],
            )?;
            assert_eq!(changed, 1);
            // A later legitimate writer commit must not hide the external change.
            f.writer.append_tick(sample("live", 1, 2 * MIDNIGHT))?;
            switch()
        })
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("changed during final day verification"),
        "{error}"
    );
    assert_eq!(fs::read(&pointer).unwrap(), previous);
    let resumed = seal::resume(&f.source, &parent, req, "desired:1", &owner, |check| {
        check()
    })
    .await;
    assert!(resumed.is_err());
    drop(db);
    f.finish();
}

#[tokio::test]
async fn stalled_pointer_switch_records_sampling_gap_and_continues() {
    record_across_switch(true, 20, Duration::from_millis(3200)).await;
}
