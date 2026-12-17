//! The one supported format change: a format 7 store that never ran retention.
use super::{Connection, StoreError, StoreResult};

/// Whether `open_existing` can bring this format to the current one.
pub(super) const FROM_VERSION: i64 = 7;

/// Recorded rows are not touched. Single trims and per-timestamp expiry of
/// format 7 have no equivalent here, so a store that has any is refused, as it
/// was before, and left unchanged.
pub(super) fn migrate(connection: &mut Connection) -> StoreResult<()> {
    let tx = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let used: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM retention_operations) OR EXISTS(SELECT 1 FROM retention_jobs)
             OR EXISTS(SELECT 1 FROM retention_state WHERE cutoff_ms IS NOT NULL)",
        [],
        |r| r.get(0),
    )?;
    if used {
        return Err(StoreError::UnsupportedStore);
    }
    tx.execute_batch(include_str!("migrate_7.sql"))?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests;
