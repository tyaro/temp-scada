//! The terminal's write state (operation stage-3 design §7, §11-6; O2c-2):
//! `ready`, `stopped` after the Hub tripped the write key (403
//! `key_tripped`) and `key_invalid` after it refused the key (401). Kept in
//! `operations.db` (table `terminal_write`, one row) so a restart does not
//! resume writes; the in-memory copy lives in `OperationLog`. The same row
//! keeps the registered write key (§7, O2c-3a): the Hub endpoint it was
//! registered for and the id of its keyring entry, which hold the secret.
//! Both change in one statement, so a secret never pairs with another
//! registration's endpoint.
use banto_tagclient::ErrorKind;
use serde::Serialize;
use sqlx::{Row, Sqlite, SqlitePool};

use super::{Finish, OperationDbError, Outcome};

/// The table of the state, created with the record (format 3) or added to
/// a format-1 file.
pub(super) const CREATE_TABLE: &str = "CREATE TABLE terminal_write (
       id INTEGER PRIMARY KEY CHECK (id = 1),
       state TEXT NOT NULL CHECK (state IN ('ready','stopped','key_invalid')),
       changed_at_ms INTEGER NOT NULL,
       key_endpoint TEXT,
       key_id TEXT
     );";

/// Format 7 (S9b-5b): the keyring entries of keys no longer registered
/// whose removal has not succeeded yet. Each is put here in the statement
/// that drops (or replaces) its key, and leaves only once the keyring
/// removed it, so a failed removal is tried again (at the next start). An
/// entry here is never read for its secret: it is never a writer.
pub(super) const CREATE_DELETING: &str = "CREATE TABLE IF NOT EXISTS write_key_deleting (
       key_id TEXT PRIMARY KEY NOT NULL
     );";

/// Format 2 to 3: the registered write key.
pub(super) const ADD_KEY: &str = "ALTER TABLE terminal_write ADD COLUMN key_endpoint TEXT;
     ALTER TABLE terminal_write ADD COLUMN key_id TEXT;";

/// The registered write key: the Hub endpoint it was registered for and the
/// id of the keyring entry holding its secret (a new id per registration).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyRef {
    pub endpoint: String,
    pub id: String,
}

/// Whether this terminal may send writes (§7).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WriteState {
    #[default]
    Ready,
    /// The Hub tripped the write key (403 `key_tripped`). Writes are refused
    /// with `write_stopped` until the screen resumes them or the key is
    /// registered again.
    Stopped,
    /// The Hub refused the write key (401: revoked or deleted). Writes are
    /// refused with `key_invalid` until the key is registered again.
    KeyInvalid,
}

impl WriteState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Stopped => "stopped",
            Self::KeyInvalid => "key_invalid",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "ready" => Self::Ready,
            "stopped" => Self::Stopped,
            "key_invalid" => Self::KeyInvalid,
            _ => return None,
        })
    }

    /// The state a sent write's outcome moves the terminal to, if any: a
    /// tripped key stops it, a refused key makes it `key_invalid`.
    pub fn after(finish: &Finish) -> Option<Self> {
        let reason = finish.reason.as_deref()?;
        if finish.outcome == Outcome::Stopped && reason == ErrorKind::KeyTripped.as_str() {
            Some(Self::Stopped)
        } else if reason == ErrorKind::Unauthorized.as_str() {
            Some(Self::KeyInvalid)
        } else {
            None
        }
    }
}

/// The state and when it last changed (`None`: never, the file's default).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteStatus {
    pub state: WriteState,
    pub changed_at_ms: Option<i64>,
}

/// The state and the registered write key (`None` unless both halves are
/// there).
pub(super) async fn load(
    pool: &SqlitePool,
) -> Result<(WriteStatus, Option<KeyRef>), OperationDbError> {
    let row = sqlx::query(
        "SELECT state, changed_at_ms, key_endpoint, key_id FROM terminal_write WHERE id = 1",
    )
    .fetch_optional(pool)
    .await?;
    let Some(row) = row else {
        return Ok((WriteStatus::default(), None));
    };
    let state: String = row.try_get("state")?;
    Ok((
        WriteStatus {
            state: WriteState::parse(&state).ok_or(OperationDbError::InvalidRow)?,
            changed_at_ms: Some(row.try_get("changed_at_ms")?),
        },
        match (row.try_get("key_endpoint")?, row.try_get("key_id")?) {
            (Some(endpoint), Some(id)) => Some(KeyRef { endpoint, id }),
            _ => None,
        },
    ))
}

/// Save the state with the write key (`None`: no key), as one statement: a
/// registration (`ready` and the new key) or a deletion.
pub(super) async fn save_key<'e, E>(
    executor: E,
    state: WriteState,
    changed_at_ms: i64,
    key: Option<&KeyRef>,
) -> Result<(), OperationDbError>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    sqlx::query(
        "INSERT INTO terminal_write (id, state, changed_at_ms, key_endpoint, key_id) VALUES (1, ?, ?, ?, ?)
         ON CONFLICT (id) DO UPDATE SET state = excluded.state, changed_at_ms = excluded.changed_at_ms,
           key_endpoint = excluded.key_endpoint, key_id = excluded.key_id",
    )
    .bind(state.as_str())
    .bind(changed_at_ms)
    .bind(key.map(|key| key.endpoint.as_str()))
    .bind(key.map(|key| key.id.as_str()))
    .execute(executor)
    .await?;
    Ok(())
}

/// Mark the keyring entry `id` for removal (with the statement that drops
/// its key from the record).
pub(super) async fn mark_deleting<'e, E>(executor: E, id: &str) -> Result<(), OperationDbError>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    sqlx::query("INSERT OR IGNORE INTO write_key_deleting (key_id) VALUES (?)")
        .bind(id)
        .execute(executor)
        .await?;
    Ok(())
}

/// The keyring entries still to remove.
pub(super) async fn load_deleting(pool: &SqlitePool) -> Result<Vec<String>, OperationDbError> {
    Ok(
        sqlx::query_scalar("SELECT key_id FROM write_key_deleting ORDER BY key_id")
            .fetch_all(pool)
            .await?,
    )
}

/// The keyring removed `id`: it is no longer to remove.
pub(super) async fn deleted(pool: &SqlitePool, id: &str) -> Result<(), OperationDbError> {
    sqlx::query("DELETE FROM write_key_deleting WHERE key_id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Save the state with `executor`: the pool, or the transaction that also
/// finishes the row whose outcome moved it. The key's endpoint is kept.
pub(super) async fn save<'e, E>(
    executor: E,
    state: WriteState,
    changed_at_ms: i64,
) -> Result<(), OperationDbError>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    sqlx::query(
        "INSERT INTO terminal_write (id, state, changed_at_ms) VALUES (1, ?, ?)
         ON CONFLICT (id) DO UPDATE SET state = excluded.state, changed_at_ms = excluded.changed_at_ms",
    )
    .bind(state.as_str())
    .bind(changed_at_ms)
    .execute(executor)
    .await?;
    Ok(())
}
