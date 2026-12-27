//! What the ledger keeps to tell that it was restored from an earlier copy
//! ([`crate::automation::restore`]): its number, and the stops of the sending
//! of batches until a user has looked.

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{bad_row, ms, now_ms, record_failed, unsigned, Ledger};
use crate::error::{ErrorCode, ServerError};

pub(super) const TABLES: &str = "
    CREATE TABLE ledger_number (
        one INTEGER PRIMARY KEY CHECK (one = 1),
        number INTEGER NOT NULL
    );
    INSERT INTO ledger_number (one, number) VALUES (1, 0);
    CREATE TABLE sending_stops (
        id TEXT PRIMARY KEY,
        reason TEXT NOT NULL,
        stopped_at_ms INTEGER NOT NULL,
        resumed_by TEXT,
        resumed_at_ms INTEGER
    );";

/// Why no batch is sent until a user resumes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SendingStopReason {
    /// Started with the marker of a restore.
    Restored,
    /// The ledger is not the one this server sent from last.
    NumberDiffers,
}

impl SendingStopReason {
    fn as_str(self) -> &'static str {
        match self {
            Self::Restored => "restored",
            Self::NumberDiffers => "number_differs",
        }
    }
}

/// A stop of the sending of all batches; they are kept meanwhile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendingStop {
    pub id: String,
    pub reason: SendingStopReason,
    pub stopped_at_ms: u64,
}

/// Whether the kept batches are sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum BatchSending {
    /// Not yet known: the ledger was not compared since the server started.
    /// `error`: it could not be, and is tried again.
    NotCompared {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// Not until a user resumes it.
    Stopped { stop: SendingStop },
    /// Nothing of a restore holds them back.
    Allowed,
}

impl Ledger {
    pub(crate) fn number(&self) -> Result<u64, ServerError> {
        self.conn()?
            .query_row("SELECT number FROM ledger_number", [], |row| row.get(0))
            .map(unsigned)
            .map_err(|e| record_failed(&e))
    }

    /// Takes the next number and, with a reason, stops the sending, in one
    /// change. It takes the place of one in effect, which may have come with
    /// the copy: that one's id resumes nothing any more.
    pub(crate) fn renumber(
        &mut self,
        number: u64,
        stop: Option<SendingStopReason>,
    ) -> Result<(), ServerError> {
        self.keeps_changes()?;
        let tx = self
            .conn_mut()?
            .transaction()
            .map_err(|e| record_failed(&e))?;
        tx.execute("UPDATE ledger_number SET number = ?1", [ms(number)])
            .map_err(|e| record_failed(&e))?;
        if let Some(reason) = stop {
            tx.execute("DELETE FROM sending_stops WHERE resumed_at_ms IS NULL", [])
                .map_err(|e| record_failed(&e))?;
            tx.execute(
                "INSERT INTO sending_stops (id, reason, stopped_at_ms) VALUES (?1, ?2, ?3)",
                params![
                    uuid::Uuid::now_v7().to_string(),
                    reason.as_str(),
                    ms(now_ms())
                ],
            )
            .map_err(|e| record_failed(&e))?;
        }
        tx.commit().map_err(|e| record_failed(&e))
    }

    /// The stop in effect, if any.
    pub(crate) fn sending_stop(&self) -> Result<Option<SendingStop>, ServerError> {
        let row: Option<(String, String, i64)> = self
            .conn()?
            .query_row(
                "SELECT id, reason, stopped_at_ms FROM sending_stops WHERE resumed_at_ms IS NULL",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(|e| record_failed(&e))?;
        row.map(|(id, reason, at)| {
            let reasons = [
                SendingStopReason::Restored,
                SendingStopReason::NumberDiffers,
            ];
            let known = reasons.into_iter().find(|known| known.as_str() == reason);
            Ok(SendingStop {
                id,
                reason: known.ok_or_else(bad_row)?,
                stopped_at_ms: unsigned(at),
            })
        })
        .transpose()
    }

    /// Resumes the sending the stop `id` holds back, for `user`.
    pub(crate) fn resume_sending(&self, id: &str, user: &str) -> Result<(), ServerError> {
        self.keeps_changes()?;
        let changed = self
            .conn()?
            .execute(
                "UPDATE sending_stops SET resumed_by = ?2, resumed_at_ms = ?3 \
                 WHERE id = ?1 AND resumed_at_ms IS NULL",
                params![id, user, ms(now_ms())],
            )
            .map_err(|e| record_failed(&e))?;
        if changed == 1 {
            Ok(())
        } else {
            Err(ServerError::new(
                ErrorCode::InvalidRequest,
                "the sending of batches is not stopped as it was shown any more",
            ))
        }
    }
}
