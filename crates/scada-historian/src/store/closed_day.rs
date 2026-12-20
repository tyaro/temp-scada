//! A short publication fence for a verified day of closed sessions.
//! Only ordinary append_tick transactions may use the witness connection.
//! Session activation, retention, recovery and external SQL use other connections.
use super::*;
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, MutexGuard, Weak},
};

struct Lane {
    connection: Mutex<Option<Connection>>,
    ownership: Option<Arc<WriterOwnership>>,
}
static WRITERS: LazyLock<Mutex<HashMap<PathBuf, Weak<Lane>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) struct DayWriter(Arc<Lane>);

impl DayWriter {
    pub(super) fn register(path: &Path, owner: &Arc<WriterOwnership>) -> Self {
        let lane = Arc::new(Lane {
            connection: Mutex::new(None),
            ownership: Some(owner.clone()),
        });
        let mut writers = WRITERS.lock().unwrap();
        writers.retain(|_, lane| lane.strong_count() > 0);
        writers.insert(path.to_owned(), Arc::downgrade(&lane));
        Self(lane)
    }

    pub(super) fn connection(&self) -> MutexGuard<'_, Option<Connection>> {
        self.0.connection.lock().unwrap()
    }
}

/// While a WAL reader verifies closed sessions, sample ticks continue to commit.
/// SQLite's data_version on this connection changes for *other* connections.
/// Its own writes can only append to active sessions; a replay cannot modify a
/// closed session. A database with custom triggers cannot use that exemption.
pub struct ClosedDayWindow {
    lane: Arc<Lane>,
    directory: PathBuf,
    version: i64,
    has_triggers: bool,
}

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

impl ClosedDayWindow {
    pub fn open(database: &Path) -> Result<Self> {
        let database = fs::canonicalize(database)?;
        let writer = WRITERS
            .lock()
            .unwrap()
            .get(&database)
            .and_then(Weak::upgrade);
        // With no local writer every commit is external to this connection,
        // so the final comparison conservatively defers on any intervening write.
        let lane = writer.unwrap_or_else(|| {
            Arc::new(Lane {
                connection: Mutex::new(None),
                ownership: None,
            })
        });
        let mut active = lane.connection.lock().unwrap();
        if active.is_some() {
            return Err(StoreError::Busy.into());
        }
        let db = connect(&database)?;
        if !db
            .query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))?
            .eq_ignore_ascii_case("wal")
        {
            return Err("day verification requires a WAL database".into());
        }
        configure(&db)?;
        let version = data_version(&db)?;
        let has_triggers = db
            .prepare("SELECT 1 FROM sqlite_schema WHERE type='trigger'")?
            .exists([])?;
        *active = Some(db);
        drop(active);
        Ok(Self {
            lane,
            version,
            directory: database
                .parent()
                .ok_or("missing store directory")?
                .to_owned(),
            has_triggers,
        })
    }

    /// Call only after comparing the authoritative rows in a read snapshot
    /// opened after this window. The callback must contain only the final switch.
    pub fn finish<T>(&self, switch: impl FnOnce() -> Result<T>) -> Result<T> {
        let mut active = self.lane.connection.lock().unwrap();
        let db = active.as_mut().ok_or("closed day window ended")?;
        // A writer in another process cannot share the append mutex. Defer
        // the switch while it owns the store, even if SQLite is idle just now.
        let _idle_owner = if self.lane.ownership.is_none() {
            Some(lock(&self.directory, false)?)
        } else {
            None
        };
        let fence = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if data_version(&fence)? != self.version
            || (self.has_triggers && fence.total_changes() != 0)
        {
            return Err("historian changed during final day verification".into());
        }
        switch()
    }
}

impl Drop for ClosedDayWindow {
    fn drop(&mut self) {
        self.lane.connection.lock().unwrap().take();
    }
}

fn data_version(db: &Connection) -> rusqlite::Result<i64> {
    db.query_row("PRAGMA data_version", [], |r| r.get(0))
}

/// A publisher in another process has no in-process mutex. Wait briefly only
/// for the initial reservation; never replay a write or an uncertain commit.
pub(super) fn begin_append(db: &Connection) -> rusqlite::Result<rusqlite::Transaction<'_>> {
    use rusqlite::{Error, ErrorCode, Transaction, TransactionBehavior};
    let started = std::time::Instant::now();
    loop {
        match Transaction::new_unchecked(db, TransactionBehavior::Immediate) {
            Err(Error::SqliteFailure(e, _))
                if e.code == ErrorCode::DatabaseBusy
                    && started.elapsed() < Duration::from_millis(250) =>
            {
                std::thread::sleep(Duration::from_millis(2));
            }
            result => return result,
        }
    }
}

impl SqliteStore {
    /// Persist a joined worker's last clock witness only. The recording connection
    /// remains unusable after its error; this separate transaction cannot resume it.
    pub fn record_stopped_clock(
        &self,
        session: &str,
        begin_commit: u64,
        sequence: u64,
        stamp: &evidence::ClockStamp,
    ) -> StoreResult<()> {
        let begin_commit =
            i64::try_from(begin_commit).map_err(|_| StoreError::Invalid("invalid begin commit"))?;
        let sequence =
            i64::try_from(sequence).map_err(|_| StoreError::Invalid("invalid sequence"))?;
        let mut db = connect(&self.database_path)?;
        configure(&db)?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS recording_stopped_clocks (
            session_id TEXT PRIMARY KEY REFERENCES sessions, begin_commit INTEGER NOT NULL,
            last_sequence INTEGER NOT NULL, clock_epoch TEXT NOT NULL, observed_ms INTEGER NOT NULL,
            witness_commit INTEGER NOT NULL UNIQUE) STRICT",
        )?;
        let commit = next_commit(&tx)?;
        let inserted = tx.execute(
            "INSERT INTO recording_stopped_clocks
            SELECT s.session_id,s.begin_commit,s.last_sequence,e.clock_epoch,?5,?6
            FROM sessions s JOIN session_evidence e USING(session_id)
            WHERE s.session_id=?1 AND s.begin_commit=?2 AND s.last_sequence=?3
              AND s.state='active' AND e.end_ms IS NULL AND e.clock_epoch=?4
              AND e.observed_frontier_ms<=?5",
            params![
                session,
                begin_commit,
                sequence,
                stamp.clock_epoch,
                stamp.at_ms,
                commit
            ],
        )?;
        if inserted != 1 {
            return invalid("terminal clock differs from committed recorder state");
        }
        tx.commit()?;
        Ok(())
    }
}
