use super::projection::project_segments;
use super::*;
use serde::{Deserialize, Serialize};

// V1 stores one ordered group and one tag per mapped series. Keep this
// representation stable so a later Host layout change cannot reinterpret it.
#[derive(Serialize, Deserialize)]
enum PublishedLayout {
    V1(Vec<c::Mapping>),
    PartsV1(Vec<Vec<c::Mapping>>),
}

impl PublishedLayout {
    fn configs(&self) -> Vec<StoreConfig> {
        match self {
            Self::V1(mappings) => vec![super::series_layout_v1(mappings)],
            Self::PartsV1(groups) => groups.iter().map(|m| super::series_layout_v1(m)).collect(),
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

impl Position {
    pub(super) fn part_count(&self) -> Option<usize> {
        match &self.layout {
            PublishedLayout::V1(_) => None,
            PublishedLayout::PartsV1(layout) => Some(layout.len()),
        }
    }
}

pub(crate) struct Candidate {
    db: Connection,
    data_version: i64,
    parent: PathBuf,
    request: Request,
    plan: String,
    evidence: Vec<DayEvidence>,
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
        let pointer = self.parent.join("published.json");
        let mut replacement = crate::durable::PreparedReplace::write(&pointer, &bytes)?;
        let window = verification_window(
            &mut self.db,
            self.data_version,
            &self.request,
            &self.plan,
            &self.evidence,
        )?;
        guard(&mut || {
            window.finish(|| {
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
                #[cfg(test)]
                SWITCH_DELAY.with(|delay| std::thread::sleep(delay.take()));
                replacement.install()?;
                Ok(())
            })?;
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

#[cfg(test)]
pub(super) async fn verify_position(
    parent: &Path,
    date: LocalDate,
    bytes: &[u8],
    owner: &serde_json::Value,
    evidence: DayEvidence,
) -> Result<(PathBuf, u64)> {
    verify_generation(parent, date, bytes, owner, vec![evidence]).await
}

fn parts<'a>(
    configs: &'a [StoreConfig],
    evidence: &'a [DayEvidence],
) -> Result<Vec<c::DayPart<'a>>> {
    if configs.len() != evidence.len() {
        return Err("published layout has a different part count".into());
    }
    Ok(configs
        .iter()
        .zip(evidence)
        .map(|(config, e)| c::DayPart {
            config,
            expected: &e.day,
            windows: &e.windows,
        })
        .collect())
}

async fn verify_generation(
    parent: &Path,
    date: LocalDate,
    bytes: &[u8],
    owner: &serde_json::Value,
    mut evidence: Vec<DayEvidence>,
) -> Result<(PathBuf, u64)> {
    let expected = &evidence.first().ok_or("no completed sections")?.day;
    let position: Position = serde_json::from_slice(bytes)?;
    let dir = parent.join(uuid::Uuid::parse_str(&position.generation)?.to_string());
    if std::fs::read(dir.join("publication.json"))? != bytes
        || position.owner != *owner
        || position.owner_generation != expected.owner_generation
        || position.mapping_version != expected.mapping_version
        || position.plan_version != expected.plan_version
        || position.from_ms != expected.from_ms
        || position.to_ms != evidence.last().unwrap().day.to_ms
        || position.commit_limit != position.seal.commit_limit()
        || position.commit_limit > expected.commit_limit
    {
        return Err("published position does not match current source and owner".into());
    }
    // Later commits outside this day are harmless. Compare the reopened day to the
    // independent source projection including store, deployment, plan and members.
    for e in &mut evidence {
        e.day.commit_limit = position.commit_limit;
    }
    let configs = position.layout.configs();
    let parts = parts(&configs, &evidence)?;
    match position.layout {
        PublishedLayout::V1(_) => {
            let part = &parts[0];
            if c::reopen_sealed_day_with_windows(
                &dir,
                date,
                part.config,
                &position.seal,
                part.windows,
            )
            .await?
                != *part.expected
            {
                return Err("sealed generation differs from current source".into());
            }
        }
        PublishedLayout::PartsV1(_) => {
            c::reopen_sealed_parts(&dir.join("parts"), date, &parts, &position.seal).await?;
        }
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
    let (mut db, source_version, sections) = {
        let mut source_request = request.clone();
        tokio::task::spawn_blocking(move || read_snapshot(&store, &mut source_request, &plan))
            .await??
    };
    if sections.iter().any(|(actual, e)| actual != &e.day) {
        return Err("historian rows differ from commit receipts".into());
    }
    let expected: Vec<_> = sections.into_iter().map(|(_, e)| e).collect();
    let result = verify_generation(parent, date, &bytes, owner, expected.clone()).await?;
    let window = verification_window(&mut db, source_version, &request, project_plan, &expected)?;
    guard(&mut || {
        window.finish(|| {
            if std::fs::read(&pointer)? != bytes {
                return Err("publication changed during resume".into());
            }
            Ok(())
        })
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
        let (db, data_version, sections) = snapshot;
        let candidate =
            stage_sections(db, data_version, &parent, &request, &project_plan, sections).await?;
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

type Sections = Vec<(Day, DayEvidence)>;

fn read_snapshot(
    store: &Path,
    request: &mut Request,
    project_plan: &str,
) -> Result<(Connection, i64, Sections)> {
    let mut db = Connection::open_with_flags(
        store.join("store.sqlite3"),
        OpenFlags::SQLITE_OPEN_READ_WRITE,
    )?;
    db.busy_timeout(std::time::Duration::ZERO)?;
    let tx = db.transaction()?;
    let data_version = version(&tx)?;
    let sections = project_segments(&tx, request, project_plan)?;
    tx.commit()?;
    Ok((db, data_version, sections))
}

/// Reproject changed source rows in a WAL read transaction. Only ordinary
/// appends to an active session are exempt from invalidating this window:
/// the projection requires closed sessions covering the whole requested day.
fn verification_window(
    db: &mut Connection,
    previous_version: i64,
    request: &Request,
    plan: &str,
    prior: &[DayEvidence],
) -> Result<scada_historian::store::closed_day::ClosedDayWindow> {
    use scada_historian::store::closed_day::ClosedDayWindow;
    let window = ClosedDayWindow::open(Path::new(db.path().ok_or("missing database path")?))?;
    let snapshot = db.transaction()?;
    if version(&snapshot)? != previous_version {
        recheck_day(&snapshot, request, plan, prior)?;
    }
    snapshot.commit()?;
    Ok(window)
}
fn recheck_day(
    tx: &Transaction<'_>,
    request: &Request,
    plan: &str,
    prior: &[DayEvidence],
) -> Result<()> {
    let sections = project_segments(tx, &mut request.clone(), plan)?;
    if sections.len() != prior.len() {
        return Err("historian section count changed".into());
    }
    for ((actual, mut fresh), old) in sections.into_iter().zip(prior) {
        if actual != fresh.day || fresh.day.commit_limit < old.day.commit_limit {
            return Err("historian evidence changed after snapshot".into());
        }
        fresh.day.commit_limit = old.day.commit_limit;
        if fresh.day != old.day || fresh.windows != old.windows {
            return Err("historian evidence changed after snapshot".into());
        }
    }
    Ok(())
}

#[cfg(test)]
pub(super) async fn stage(
    db: Connection,
    data_version: i64,
    parent: &Path,
    request: &Request,
    plan: &str,
    day: Day,
    expected: DayEvidence,
) -> Result<Candidate> {
    stage_sections(
        db,
        data_version,
        parent,
        request,
        plan,
        vec![(day, expected)],
    )
    .await
}

async fn stage_sections(
    db: Connection,
    data_version: i64,
    parent: &Path,
    request: &Request,
    plan: &str,
    sections: Sections,
) -> Result<Candidate> {
    crate::durable::create_dir_durably(parent)?;
    let predecessor = crate::durable::read_optional(&parent.join("published.json"))?;
    let generation = uuid::Uuid::new_v4().to_string();
    let dir = parent.join(&generation);
    let date = request.date;
    let (actual, expected): (Vec<_>, Vec<_>) = sections.into_iter().unzip();
    let day = actual.first().ok_or("no completed sections")?;
    let to_ms = actual.last().unwrap().to_ms;
    let data_name = format!("{}-001.sqlite3", date.to_yyyymmdd());
    let (layout, seal, hash) = if expected.len() == 1 {
        c::stage_day(&dir, date, &config(day), day).await?;
        let e = &expected[0];
        let seal =
            c::verify_sealed_day_with_windows(&dir, date, &config(&e.day), &e.day, &e.windows)
                .await?;
        (
            PublishedLayout::V1(e.day.mappings.clone()),
            seal,
            retention::file_digest(&dir.join(&data_name))?,
        )
    } else {
        let root = dir.join("parts");
        crate::durable::create_dir_durably(&root)?;
        for (i, d) in actual.iter().enumerate() {
            let subdir = c::day_part_dir(&root, i);
            c::stage_day(&subdir, date, &config(d), d).await?;
            #[cfg(unix)]
            std::fs::File::open(subdir)?.sync_all()?;
        }
        #[cfg(unix)]
        std::fs::File::open(&root)?.sync_all()?;
        let layout =
            PublishedLayout::PartsV1(expected.iter().map(|e| e.day.mappings.clone()).collect());
        let configs = layout.configs();
        let seal = c::verify_sealed_parts(&root, date, &parts(&configs, &expected)?).await?;
        let hash = retention::parts_digest(&root, expected.len(), &data_name)?;
        (layout, seal, hash)
    };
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
            file_sha256: Some(hash),
            commit_limit: seal.commit_limit(),
            seal,
            layout,
            owner: serde_json::Value::Null,
            owner_generation: day.owner_generation,
            mapping_version: day.mapping_version,
            plan_version: day.plan_version,
            from_ms: day.from_ms,
            to_ms,
        },
    };
    #[cfg(unix)]
    {
        std::fs::File::open(&dir)?.sync_all()?;
        std::fs::File::open(parent)?.sync_all()?;
    }
    Ok(candidate)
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

#[cfg(test)]
thread_local! {
    pub(super) static SWITCH_DELAY: std::cell::Cell<std::time::Duration> = const {
        std::cell::Cell::new(std::time::Duration::ZERO)
    };
}
