//! Reclamation only follows a receipt for a completed pointer switch. An
//! unreferenced UUID directory alone is never evidence of retirement.
use super::{seal::Position, LocalDate, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

pub(super) const DAY_MS: u64 = 86_400_000;

/// Keep this handle alive through the final read, including asynchronous reads.
#[derive(Debug)]
#[must_use = "hold the lease until all reads have finished"]
pub struct GenerationLease {
    directory: PathBuf,
    _lock: File,
}

impl GenerationLease {
    pub fn path(&self) -> &Path {
        &self.directory
    }

    pub(super) fn acquire(parent: &Path, id: Uuid) -> Result<Self> {
        let directory = parent.join(id.to_string());
        let lock = lease_file(&directory)?;
        lock.try_lock_shared()?;
        Ok(Self {
            directory,
            _lock: lock,
        })
    }
}

// Never create the generation directory to obtain a lock: a reader may have
// observed a publication that has since been retired and removed.
fn lease_file(dir: &Path) -> Result<File> {
    require_kind(dir, true)?;
    let path = dir.join("lease.lock");
    if crate::durable::exists(&path)? {
        require_kind(&path, false)?;
    }
    Ok(OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?)
}

fn require_kind(path: &Path, directory: bool) -> Result<()> {
    let m = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err("reparse point in committed-day storage".into());
        }
    }
    if (directory && !m.is_dir()) || (!directory && !m.is_file()) {
        return Err("unexpected file type in committed-day storage".into());
    }
    Ok(())
}

fn now_ms() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_millis()
        .try_into()?)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Retirement {
    generation: String,
    retired_ms: u64,
    publication_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    part_count: Option<usize>,
}

// A fresh origin per process makes ticks comparable only within that process.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct ClockSample {
    pub(super) origin: String,
    pub(super) tick: Duration,
    pub(super) wall_ms: u64,
}

impl ClockSample {
    pub(super) fn now() -> Result<Self> {
        static ORIGIN: OnceLock<(Uuid, Instant)> = OnceLock::new();
        let (id, start) = ORIGIN.get_or_init(|| (Uuid::new_v4(), Instant::now()));
        Ok(Self {
            origin: id.to_string(),
            tick: start.elapsed(),
            wall_ms: now_ms()?,
        })
    }
}

#[derive(Serialize, Deserialize)]
struct Age {
    last: ClockSample,
    confirmed: Duration,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TrackedRetirement {
    #[serde(flatten)]
    record: Retirement,
    #[serde(default)]
    age: Option<Age>,
}

impl TrackedRetirement {
    // Called under the root writer lock. Checkpoint confirmed time on each
    // sweep. Downtime and intervals between different observers earn no credit.
    fn confirm_age(&mut self, path: &Path, now: &ClockSample) -> Result<bool> {
        let required = Duration::from_millis(DAY_MS);
        if self.age.as_ref().is_none_or(|age| age.confirmed < required) {
            let mut confirmed = Duration::ZERO;
            if let Some(age) = &self.age {
                confirmed = age.confirmed;
                if age.last.origin == now.origin {
                    let delta = now
                        .tick
                        .checked_sub(age.last.tick)
                        .ok_or("monotonic clock regressed")?;
                    confirmed = confirmed.saturating_add(delta).min(required);
                }
            }
            self.age = Some(Age {
                last: now.clone(),
                confirmed,
            });
            crate::durable::replace_unique(path, &serde_json::to_vec(self)?)?;
        }
        Ok(self
            .age
            .as_ref()
            .is_some_and(|age| age.confirmed == required)
            && now
                .wall_ms
                .checked_sub(self.record.retired_ms)
                .is_some_and(|ms| ms >= DAY_MS))
    }
}

fn marker(parent: &Path, id: Uuid) -> PathBuf {
    parent.join(format!("retired-{id}.json"))
}

pub(super) fn record_retirement(parent: &Path, generation: &str, prior: &[u8]) -> Result<()> {
    let id = Uuid::parse_str(generation)?;
    let dir = parent.join(id.to_string());
    require_kind(&dir, true)?;
    let receipt = dir.join("publication.json");
    require_kind(&receipt, false)?;
    if fs::read(receipt)? != prior {
        return Err("previous publication receipt mismatch".into());
    }
    let now = ClockSample::now()?;
    let record = Retirement {
        generation: id.to_string(),
        retired_ms: now.wall_ms,
        part_count: serde_json::from_slice::<Position>(prior)?.part_count(),
        publication_sha256: format!("{:x}", Sha256::digest(prior)),
    };
    Ok(crate::durable::replace_unique(
        &marker(parent, id),
        &serde_json::to_vec(&TrackedRetirement {
            record,
            age: Some(Age {
                last: now,
                confirmed: Duration::ZERO,
            }),
        })?,
    )?)
}

pub(super) fn file_digest(path: &Path) -> Result<String> {
    let mut digest = Sha256::new();
    std::io::copy(&mut File::open(path)?, &mut digest)?;
    Ok(format!("{:x}", digest.finalize()))
}

pub(super) fn parts_digest(root: &Path, count: usize, name: &str) -> Result<String> {
    require_kind(root, true)?;
    let mut digest = Sha256::new();
    for i in 0..count {
        let dir = super::c::day_part_dir(root, i);
        require_kind(&dir, true)?;
        let file = dir.join(name);
        require_kind(&file, false)?;
        digest.update(file_digest(&file)?.as_bytes());
    }
    Ok(format!("{:x}", digest.finalize()))
}

fn receipt(parent: &Path, id: Uuid, data_name: &str) -> Result<Vec<u8>> {
    let dir = parent.join(id.to_string());
    require_kind(&dir, true)?;
    let receipt = dir.join("publication.json");
    require_kind(&receipt, false)?;
    let bytes = fs::read(receipt)?;
    let position: Position = serde_json::from_slice(&bytes)?;
    let count = position.part_count();
    owned_entries(&dir, data_name, count)?;
    let hash = if let Some(count) = count {
        parts_digest(&dir.join("parts"), count, data_name)?
    } else {
        require_kind(&dir.join(data_name), false)?;
        file_digest(&dir.join(data_name))?
    };
    if position.generation != id.to_string() || position.file_sha256.as_deref() != Some(&hash) {
        return Err("generation does not match its publication".into());
    }
    Ok(bytes)
}

fn marked_id(name: &str) -> Option<Uuid> {
    let id = name.strip_prefix("retired-")?.strip_suffix(".json")?;
    let uuid = Uuid::parse_str(id).ok()?;
    (uuid.to_string() == id).then_some(uuid)
}

// Enumerate the whole remaining owned tree before unlinking anything. Missing
// entries are valid after the verified quarantine has been partially removed.
fn owned_entries(
    dir: &Path,
    data_name: &str,
    count: Option<usize>,
) -> Result<Vec<(PathBuf, bool)>> {
    require_kind(dir, true)?;
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let path = entry.path();
        if let Some(count) = count.filter(|_| name == "parts") {
            require_kind(&path, true)?;
            for sub in fs::read_dir(&path)? {
                let sub = sub?.path();
                let index = sub
                    .file_name()
                    .and_then(|n| n.to_str())
                    .and_then(|n| n.strip_prefix("part-"))
                    .and_then(|s| s.parse::<usize>().ok())
                    .ok_or("unknown section name")?;
                if index >= count || sub != super::c::day_part_dir(&path, index) {
                    return Err("unexpected section".into());
                }
                require_kind(&sub, true)?;
                for file in fs::read_dir(&sub)? {
                    let file = file?;
                    if file.file_name() != data_name {
                        return Err("unknown section file".into());
                    }
                    require_kind(&file.path(), false)?;
                    entries.push((file.path(), false));
                }
                entries.push((sub, true));
            }
            entries.push((path, true));
        } else if name == "publication.json"
            || name == "lease.lock"
            || (count.is_none() && name == data_name)
        {
            require_kind(&path, false)?;
            entries.push((path, false));
        } else {
            return Err("unknown file in retired generation".into());
        }
    }
    Ok(entries)
}

/// The writer lock covers eligibility, quarantine rename, and deletion. Only
/// known individual files are removed; a partial quarantine is resumable.
pub(super) fn cleanup_day(
    root: &Path,
    parent: &Path,
    date: LocalDate,
    sample: impl FnOnce() -> Result<ClockSample>,
) -> Result<()> {
    let writer = crate::durable::open_lock_file(root, "writer.lock")?;
    writer.try_lock()?;
    let now = sample()?;
    require_kind(parent, true)?;
    let pointer = parent.join("published.json");
    require_kind(&pointer, false)?;
    let bytes = fs::read(pointer)?;
    let current: Position = serde_json::from_slice(&bytes)?;
    let current_id = Uuid::parse_str(&current.generation)?;
    let Some(previous) = current.previous else {
        return Ok(());
    };
    let previous = Uuid::parse_str(&previous)?;
    let data_name = format!("{}-001.sqlite3", date.to_yyyymmdd());
    let mut verified_recovery = false;
    for entry in fs::read_dir(parent)? {
        let entry = entry?;
        let Some(id) = entry.file_name().to_str().and_then(marked_id) else {
            continue;
        };
        if id == current_id {
            continue;
        }
        let record_path = marker(parent, id);
        require_kind(&record_path, false)?;
        let mut tracked: TrackedRetirement = serde_json::from_slice(&fs::read(&record_path)?)?;
        if tracked.record.generation != id.to_string()
            || !tracked.confirm_age(&record_path, &now)?
            || id == previous
        {
            continue;
        }
        if !verified_recovery {
            if current_id == previous || receipt(parent, current_id, &data_name)? != bytes {
                return Err("cannot establish the current recovery generations".into());
            }
            receipt(parent, previous, &data_name)?;
            verified_recovery = true;
        }
        if let Err(error) = reclaim(parent, id, &data_name, &tracked.record) {
            eprintln!("[banto-scada] retained generation {id}: {error}");
        }
    }
    Ok(())
}

fn reclaim(parent: &Path, id: Uuid, data_name: &str, record: &Retirement) -> Result<()> {
    let record_path = marker(parent, id);
    let dir = parent.join(id.to_string());
    let quarantine = parent.join(format!("removing-{id}"));
    let intent = parent.join(format!("removal-{id}.json"));
    let ticket = serde_json::to_vec(record)?;
    if crate::durable::exists(&dir)? {
        if crate::durable::exists(&quarantine)? {
            return Err("ambiguous retired generation".into());
        }
        let bytes = receipt(parent, id, data_name)?;
        if serde_json::from_slice::<Position>(&bytes)?.part_count() != record.part_count
            || format!("{:x}", Sha256::digest(bytes)) != record.publication_sha256
        {
            return Err("retired generation receipt changed".into());
        }
        let lock = lease_file(&dir)?;
        match lock.try_lock() {
            Ok(()) => (),
            Err(std::fs::TryLockError::WouldBlock) => return Ok(()),
            Err(std::fs::TryLockError::Error(e)) => return Err(e.into()),
        }
        // Windows needs the directory's child handles closed for renaming.
        // A late reader must recheck the pointer after acquiring its lock.
        drop(lock);
        crate::durable::replace_unique(&intent, &ticket)?;
        fs::rename(&dir, &quarantine)?;
        #[cfg(unix)]
        File::open(parent)?.sync_all()?;
    }
    if crate::durable::exists(&quarantine)? {
        require_kind(&intent, false)?;
        if fs::read(&intent)? != ticket {
            return Err("quarantine has no matching deletion intent".into());
        }
        for (path, directory) in owned_entries(&quarantine, data_name, record.part_count)? {
            if directory {
                fs::remove_dir(path)?;
            } else {
                fs::remove_file(path)?;
            }
            #[cfg(test)]
            if std::env::var_os("SCADA_TEST_PAUSE_CLEANUP_IN").as_deref()
                == Some(parent.as_os_str())
            {
                fs::write(parent.join("cleanup-paused"), [])?;
                std::io::stdin().read_line(&mut String::new())?;
                return Err("cleanup subprocess released".into());
            }
        }
        fs::remove_dir(quarantine)?;
        #[cfg(unix)]
        File::open(parent)?.sync_all()?;
    }
    if crate::durable::exists(&intent)? {
        require_kind(&intent, false)?;
        if fs::read(&intent)? != ticket {
            return Err("ambiguous cleanup intent".into());
        }
        fs::remove_file(intent)?;
    }
    fs::remove_file(record_path)?;
    Ok(())
}

pub(crate) fn sweep(
    root: &Path,
    namespace: &Path,
    schedule: &super::schedule::Schedule,
    stop: &tokio::sync::watch::Receiver<bool>,
) -> Result<()> {
    if !crate::durable::exists(namespace)? {
        return Ok(());
    }
    require_kind(root, true)?;
    require_kind(namespace, true)?;
    for day in fs::read_dir(namespace)? {
        if *stop.borrow() || stop.has_changed().is_err() {
            break;
        }
        let day = day?;
        let name = day.file_name();
        let Some(date) = name.to_str().and_then(|s| schedule.directory_date(s)) else {
            continue;
        };
        require_kind(&day.path(), true)?;
        if !fs::read_dir(day.path())?.any(|entry| {
            entry
                .ok()
                .is_some_and(|e| e.file_name().to_str().and_then(marked_id).is_some())
        }) {
            continue;
        }
        if let Err(error) = cleanup_day(root, &day.path(), date, ClockSample::now) {
            eprintln!(
                "[banto-scada] generation cleanup deferred for {}: {error}",
                date.to_yyyymmdd()
            );
        }
    }
    Ok(())
}
