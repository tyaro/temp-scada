use super::*;
use scada_historian::store::{
    evidence::PlanRef,
    recording_plan::{RecordingMapping, RecordingPlanReceipt},
};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

// V1 stores one ordered group and one tag per mapped series. Keep this
// representation stable so a later Host layout change cannot reinterpret it.
#[derive(Serialize, Deserialize)]
enum PublishedLayout {
    V1(Vec<c::Mapping>),
}

impl PublishedLayout {
    fn config(&self) -> StoreConfig {
        match self {
            Self::V1(mappings) => super::series_layout_v1(mappings),
        }
    }
}

#[derive(Deserialize)]
struct PreviousPosition {
    commit_limit: u64,
    // The predecessor may be a legacy publication that requires resealing.
    seal: Option<c::DaySeal>,
}

/// The only public pointer for this namespace and day. Its commit limit is also
/// the resume position. Generation directories without a pointer are private.
#[derive(Serialize, Deserialize)]
pub(super) struct Position {
    seal: c::DaySeal,
    layout: PublishedLayout,
    pub(super) generation: String,
    #[serde(default)]
    pub(super) previous: Option<String>,
    #[serde(default)]
    pub(super) file_sha256: Option<String>,
    commit_limit: u64,
    owner: serde_json::Value,
    owner_generation: u64,
    mapping_version: u64,
    plan_version: u64,
    from_ms: i64,
    to_ms: i64,
}

pub(crate) struct Candidate {
    db: Connection,
    data_version: i64,
    parent: PathBuf,
    request: Request,
    plan: String,
    evidence: DayEvidence,
    predecessor: Option<Vec<u8>>,
    position: Position,
}

fn version(db: &Connection) -> Result<i64> {
    Ok(db.query_row("PRAGMA data_version", [], |r| r.get(0))?)
}

impl Candidate {
    pub(super) fn directory(&self) -> PathBuf {
        self.parent.join(&self.position.generation)
    }

    pub(crate) fn publish(
        mut self,
        owner: &serde_json::Value,
        guard: impl FnOnce(&mut dyn FnMut() -> Result<PathBuf>) -> Result<PathBuf>,
    ) -> Result<PathBuf> {
        let directory = self.directory();
        self.position.owner = owner.clone();
        self.position.previous = self
            .predecessor
            .as_ref()
            .and_then(|bytes| serde_json::from_slice::<Position>(bytes).ok())
            .map(|p| p.generation);
        let bytes = serde_json::to_vec(&self.position)?;
        // Bind the pointer to this immutable directory, even when two retries
        // produced identical observations and a process-local generation number.
        crate::durable::replace_unique(&directory.join("publication.json"), &bytes)?;
        // The same connection's data_version also detects retention steps which
        // need not allocate a new logical commit. No source row is modified.
        let fence = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if version(&fence)? != self.data_version {
            recheck_day(&fence, &self.request, &self.plan, &self.evidence)?;
        }
        let pointer = self.parent.join("published.json");
        guard(&mut || {
            let current = crate::durable::read_optional(&pointer)?;
            if current != self.predecessor {
                return Err("publication predecessor changed".into());
            }
            if let Some(previous) = current {
                let old: PreviousPosition = serde_json::from_slice(&previous)?;
                if old
                    .seal
                    .is_some_and(|seal| seal.commit_limit() != old.commit_limit)
                {
                    return Err("inconsistent previous resume position".into());
                }
                if old.commit_limit > self.position.commit_limit {
                    return Err("source precedes published resume position".into());
                }
            }
            crate::durable::replace_unique(&pointer, &bytes)?;
            // Only a successful switch can start a retirement clock. A crash
            // before the record is durable leaves the generation protected.
            if let (Some(id), Some(prior)) = (self.position.previous.as_deref(), &self.predecessor)
            {
                if let Err(error) = retention::record_retirement(&self.parent, id, prior) {
                    eprintln!("[banto-scada] retirement deferred for {id}: {error}");
                }
            }
            Ok(directory.clone())
        })
    }
}

#[derive(Clone, Debug)]
pub(super) struct DayEvidence {
    pub(super) day: Day,
    pub(super) windows: Vec<c::SessionWindow>,
}

pub(super) async fn verify_position(
    parent: &Path,
    date: LocalDate,
    bytes: &[u8],
    owner: &serde_json::Value,
    evidence: DayEvidence,
) -> Result<(PathBuf, u64)> {
    let DayEvidence {
        day: mut expected,
        windows,
    } = evidence;
    let position: Position = serde_json::from_slice(bytes)?;
    let dir = parent.join(uuid::Uuid::parse_str(&position.generation)?.to_string());
    if std::fs::read(dir.join("publication.json"))? != bytes
        || position.owner != *owner
        || position.owner_generation != expected.owner_generation
        || position.mapping_version != expected.mapping_version
        || position.plan_version != expected.plan_version
        || position.from_ms != expected.from_ms
        || position.to_ms != expected.to_ms
        || position.commit_limit != position.seal.commit_limit()
        || position.commit_limit > expected.commit_limit
    {
        return Err("published position does not match current source and owner".into());
    }
    // Later commits outside this day are harmless. Compare the reopened day to the
    // independent source projection including store, deployment, plan and members.
    expected.commit_limit = position.commit_limit;
    let reopened = c::reopen_sealed_day_with_windows(
        &dir,
        date,
        &position.layout.config(),
        &position.seal,
        &windows,
    )
    .await?;
    if reopened != expected {
        return Err("sealed generation differs from current source".into());
    }
    Ok((dir, position.commit_limit))
}

pub(crate) async fn resume(
    store: &Path,
    parent: &Path,
    request: Request,
    project_plan: &str,
    owner: &serde_json::Value,
    guard: impl FnOnce(&mut dyn FnMut() -> Result<()>) -> Result<()>,
) -> Result<Option<(GenerationLease, u64)>> {
    let pointer = parent.join("published.json");
    let Some(bytes) = crate::durable::read_optional(&pointer)? else {
        return Ok(None);
    };
    let position: Position = serde_json::from_slice(&bytes)?;
    let lease = GenerationLease::acquire(parent, uuid::Uuid::parse_str(&position.generation)?)?;
    if std::fs::read(&pointer)? != bytes {
        return Err("publication changed before lease acquisition".into());
    }
    let store = store.to_owned();
    let plan = project_plan.to_owned();
    let date = request.date;
    let (mut db, source_version, actual, expected) = {
        let mut source_request = request.clone();
        tokio::task::spawn_blocking(move || read_snapshot(&store, &mut source_request, &plan))
            .await??
    };
    if actual != expected.day {
        return Err("historian rows differ from commit receipts".into());
    }
    let result = verify_position(parent, date, &bytes, owner, expected.clone()).await?;
    let fence = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if version(&fence)? != source_version {
        recheck_day(&fence, &request, project_plan, &expected)?;
    }
    guard(&mut || {
        if std::fs::read(&pointer)? != bytes {
            return Err("publication changed during resume".into());
        }
        Ok(())
    })?;
    Ok(Some((lease, result.1)))
}
/// Owns the OS lock until publication (including the source and owner checks) finishes.
pub(crate) struct LockedCandidate {
    candidate: Candidate,
    _writer: std::fs::File,
}

impl LockedCandidate {
    pub(crate) fn publish(
        self,
        owner: &serde_json::Value,
        guard: impl FnOnce(&mut dyn FnMut() -> Result<PathBuf>) -> Result<PathBuf>,
    ) -> Result<GenerationLease> {
        let lease = GenerationLease::acquire(
            &self.candidate.parent,
            uuid::Uuid::parse_str(&self.candidate.position.generation)?,
        )?;
        self.candidate.publish(owner, guard)?;
        Ok(lease)
    }
}

pub(crate) async fn prepare(
    store: &Path,
    output_root: &Path,
    parent: &Path,
    mut request: Request,
    project_plan: &str,
) -> Result<LockedCandidate> {
    let store = store.to_owned();
    let project_plan = project_plan.to_owned();
    let output_root = output_root.to_owned();
    let parent = parent.to_owned();
    // The worker keeps the lock even if the caller stops awaiting preparation.
    // Only the caller can publish the returned candidate.
    tokio::spawn(async move {
        let (writer, snapshot, request, project_plan) =
            tokio::task::spawn_blocking(move || -> Result<_> {
                let writer = crate::durable::open_lock_file(&output_root, "writer.lock")?;
                writer.try_lock().map_err(|error| match error {
                    std::fs::TryLockError::WouldBlock => std::io::Error::new(
                        std::io::ErrorKind::WouldBlock,
                        "committed-day writer already active",
                    ),
                    std::fs::TryLockError::Error(error) => error,
                })?;
                let snapshot = read_snapshot(&store, &mut request, &project_plan)?;
                Ok((writer, snapshot, request, project_plan))
            })
            .await??;
        let (db, data_version, day, expected) = snapshot;
        let candidate = stage(
            db,
            data_version,
            &parent,
            &request,
            &project_plan,
            day,
            expected,
        )
        .await?;
        Ok(LockedCandidate {
            candidate,
            _writer: writer,
        })
    })
    .await?
}

pub(crate) struct AutomaticDay<'a> {
    pub store: &'a Path,
    pub root: &'a Path,
    pub parent: &'a Path,
    pub plan: &'a str,
    pub owner: &'a serde_json::Value,
    pub request: Request,
}

impl AutomaticDay<'_> {
    pub(crate) async fn check(
        &self,
        verify: impl FnOnce(&mut dyn FnMut() -> Result<()>) -> Result<()>,
        write: impl FnOnce(&mut dyn FnMut() -> Result<PathBuf>) -> Result<PathBuf>,
    ) -> Result<()> {
        if resume(
            self.store,
            self.parent,
            self.request.clone(),
            self.plan,
            self.owner,
            verify,
        )
        .await?
        .is_some()
        {
            return Ok(());
        }
        let candidate = prepare(
            self.store,
            self.root,
            self.parent,
            self.request.clone(),
            self.plan,
        )
        .await?;
        // A competing owner could have published between resume and the writer lock.
        if candidate.candidate.predecessor.is_some() {
            return Err("day already published; retry verification".into());
        }
        drop(candidate.publish(self.owner, write)?);
        Ok(())
    }
}

fn read_snapshot(
    store: &Path,
    request: &mut Request,
    project_plan: &str,
) -> Result<(Connection, i64, Day, DayEvidence)> {
    let mut db = Connection::open_with_flags(
        store.join("store.sqlite3"),
        OpenFlags::SQLITE_OPEN_READ_WRITE,
    )?;
    db.busy_timeout(std::time::Duration::ZERO)?;
    let tx = db.transaction()?;
    let data_version = version(&tx)?;
    let (day, expected) = read_projection(&tx, request, project_plan)?;
    tx.commit()?;
    Ok((db, data_version, day, expected))
}

// Called under the final writer fence only when another connection committed.
// A later watermark alone does not change the evidence of a completed day.
fn recheck_day(
    tx: &Transaction<'_>,
    request: &Request,
    plan: &str,
    prior: &DayEvidence,
) -> Result<()> {
    let (actual, mut fresh) = read_projection(tx, &mut request.clone(), plan)?;
    if actual != fresh.day || fresh.day.commit_limit < prior.day.commit_limit {
        return Err("historian evidence changed after snapshot".into());
    }
    fresh.day.commit_limit = prior.day.commit_limit;
    if fresh.day != prior.day || fresh.windows != prior.windows {
        return Err("historian evidence changed after snapshot".into());
    }
    Ok(())
}

fn read_projection(
    tx: &Transaction<'_>,
    request: &mut Request,
    project_plan: &str,
) -> Result<(Day, DayEvidence)> {
    let (receipt, resolved): (String, String) = tx.query_row(
        "SELECT a.receipt_json, a.resolved_json FROM recording_plan_state s
         JOIN recording_plan_applications a USING(applied_revision)
         JOIN recording_mapping_state m ON m.singleton=1 AND m.mapping_revision=a.mapping_revision
         WHERE s.singleton=1 AND a.plan_id=?",
        [project_plan],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let receipt: RecordingPlanReceipt = serde_json::from_str(&receipt)?;
    if !receipt.enabled || receipt.desired_plan_id != project_plan {
        return Err("plan is not active".into());
    }
    request.mapping_version = receipt.mapping_revision.ok_or("no applied mapping")?;
    let mapped: RecordingMapping = serde_json::from_str(&resolved)?;
    let mut mappings = mapped
        .members
        .into_iter()
        .map(|m| mapping(m.identity))
        .collect::<Result<Vec<_>>>()?;
    mappings.sort_by(|a, b| a.series_id.cmp(&b.series_id));
    collect(tx, request, &receipt.plan, &mappings)
}

pub(super) async fn stage(
    db: Connection,
    data_version: i64,
    parent: &Path,
    request: &Request,
    plan: &str,
    day: Day,
    expected: DayEvidence,
) -> Result<Candidate> {
    crate::durable::create_dir_durably(parent)?;
    let predecessor = crate::durable::read_optional(&parent.join("published.json"))?;
    let generation = uuid::Uuid::new_v4().to_string();
    let dir = parent.join(&generation);
    let date = request.date;
    c::stage_day(&dir, date, &config(&day), &day).await?;
    let layout = PublishedLayout::V1(expected.day.mappings.clone());
    let seal = c::verify_sealed_day_with_windows(
        &dir,
        date,
        &layout.config(),
        &expected.day,
        &expected.windows,
    )
    .await?;
    let candidate = Candidate {
        db,
        data_version,
        parent: parent.into(),
        predecessor,
        request: request.clone(),
        plan: plan.to_owned(),
        evidence: expected,
        position: Position {
            generation,
            previous: None,
            file_sha256: Some(retention::file_digest(
                &dir.join(format!("{}-001.sqlite3", date.to_yyyymmdd())),
            )?),
            commit_limit: seal.commit_limit(),
            seal,
            layout,
            owner: serde_json::Value::Null,
            owner_generation: day.owner_generation,
            mapping_version: day.mapping_version,
            plan_version: day.plan_version,
            from_ms: day.from_ms,
            to_ms: day.to_ms,
        },
    };
    #[cfg(unix)]
    {
        std::fs::File::open(&dir)?.sync_all()?;
        std::fs::File::open(parent)?.sync_all()?;
    }
    Ok(candidate)
}

pub(super) fn collect(
    tx: &Transaction<'_>,
    req: &mut Request,
    plan: &PlanRef,
    mappings: &[Mapping],
) -> Result<(Day, DayEvidence)> {
    let (from, to) = req.bounds()?;
    if i128::from(to) > SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as i128 {
        return Err("day has not ended".into());
    }
    let untimed:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM sessions LEFT JOIN session_evidence USING(session_id) WHERE start_ms IS NULL)",[],|r|r.get(0))?;
    if untimed {
        return Err("session time coverage is unknown".into());
    }
    let mut query=tx.prepare("SELECT session_id,state,start_ms,end_ms,clock_epoch FROM sessions JOIN session_evidence USING(session_id)
        WHERE start_ms<?2 AND (end_ms IS NULL OR end_ms>?1) ORDER BY start_ms,session_id")?;
    let mut rows = query.query([from, to])?;
    let mut result: Option<(Day, Day)> = None;
    let mut windows = Vec::new();
    let mut next = from;
    while let Some(row) = rows.next()? {
        req.session_id = row.get(0)?;
        let start: i64 = row.get(2)?;
        let begin = start.max(from);
        let end = row
            .get::<_, Option<i64>>(3)?
            .ok_or("unclosed session")?
            .min(to);
        if row.get_ref(1)?.as_str()? != "closed" || begin != next || end <= begin {
            return Err("session partition incomplete or overlapping".into());
        }
        let epoch = row.get_ref(4)?.as_str()?;
        let (mut a, mut e) = snapshot(tx, req)?;
        for d in [&mut a, &mut e] {
            if d.plan_id != plan.plan_id
                || d.plan_version != plan.revision
                || d.mappings != mappings
                || mappings.is_empty()
            {
                return Err("session plan or members changed".into());
            }
            check_slots(d, start, begin, end, epoch)?;
            d.unknown_coverage.clear();
        }
        if let Some((actual, expected)) = &mut result {
            append(actual, a);
            append(expected, e);
        } else {
            result = Some((a, e));
        }
        windows.push(c::SessionWindow {
            session_id: req.session_id.clone(),
            start_ms: start,
            end_ms: end,
        });
        next = end;
    }
    if next != to {
        return Err("day is incomplete".into());
    }
    let (mut day, mut expected) = result.ok_or("no sessions")?;
    for d in [&mut day, &mut expected] {
        d.observations.sort_by(|a, b| {
            a.commit_version
                .cmp(&b.commit_version)
                .then_with(|| a.series_id.cmp(&b.series_id))
        });
        d.gaps.sort_by(|a, b| {
            a.commit_version
                .cmp(&b.commit_version)
                .then_with(|| a.series_id.cmp(&b.series_id))
        });
        d.session_members.sort_by(|a, b| {
            a.session_id
                .cmp(&b.session_id)
                .then_with(|| a.series_id.cmp(&b.series_id))
        });
    }
    Ok((
        day,
        DayEvidence {
            day: expected,
            windows,
        },
    ))
}

fn append(day: &mut Day, other: Day) {
    day.observations.extend(other.observations);
    day.session_members.extend(other.session_members);
    day.gaps.extend(other.gaps);
}

pub(super) fn check_slots(day: &Day, start: i64, begin: i64, end: i64, epoch: &str) -> Result<()> {
    for m in &day.mappings {
        let period = i64::from(m.period_ms);
        if period <= 0 {
            return Err("invalid period".into());
        }
        let mut samples = day
            .observations
            .iter()
            .filter(|o| o.series_id == m.series_id)
            .map(|o| {
                if o.clock_epoch == epoch && (begin..end).contains(&o.sample_time_ms) {
                    Ok(o.sample_time_ms)
                } else {
                    Err("observation outside session")
                }
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        samples.sort_unstable();
        let mut gaps = day
            .gaps
            .iter()
            .filter(|g| g.series_id == m.series_id)
            .map(|g| {
                if g.clock_epoch == epoch && g.from_ms >= begin && g.to_ms <= end {
                    Ok((g.from_ms, g.to_ms))
                } else {
                    Err("gap outside session")
                }
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        gaps.sort_unstable();
        let mut continuous: Vec<(i64, i64)> = Vec::new();
        for (left, right) in gaps {
            if let Some(previous) = continuous.last_mut().filter(|p| p.1 == left) {
                previous.1 = right;
            } else {
                continuous.push((left, right));
            }
        }
        // A period anchored before midnight belongs to the preceding day.
        let phase = (i128::from(begin) - i128::from(start)).rem_euclid(i128::from(period)) as i64;
        let mut slot = begin + (period - phase) % period;
        while slot < end {
            let limit = (slot + period).min(end);
            let hit = samples.partition_point(|&t| t < slot);
            let gap = continuous.partition_point(|&(left, _)| left <= slot);
            let recorded = samples.get(hit).is_some_and(|&t| t < limit);
            let absent = gap > 0 && continuous[gap - 1].1 >= limit;
            if !(recorded || absent) {
                return Err("scheduled sample without observation or explicit gap".into());
            }
            slot = limit;
        }
    }
    Ok(())
}
