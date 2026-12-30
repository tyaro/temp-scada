//! What a user decides about the kept batches (S10b B4-4b, batch-record-queue
//! design §3.2, §3.3): to send a held one again, to give it up, to hold one
//! that keeps the others back, and to send what was kept for a DB Command's
//! earlier version to the applied one.
//!
//! A batch is never sent to another version than it was kept for unless a user
//! confirmed that it records to the same place: the Hub's schema does not tell.

use std::collections::BTreeMap;

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::batches::{hub_key, BatchState};
use super::{ms, now_ms, record_failed, unsigned, AppliedDefinition, Ledger};
use crate::automation::batch_db::{BatchType, BATCH_COLUMNS_CHANGED, BATCH_HELD_BY_USER};
use crate::error::{ErrorCode, ServerError};

/// What a user decided last of a batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchDecisionKind {
    /// To send it again, as it was.
    Resent,
    /// To send it to the applied version of its DB Command, which the user
    /// confirmed to record to the same place.
    Moved,
    /// To hold it.
    Held,
    /// Not to send it any more.
    Dropped,
}

impl BatchDecisionKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Resent => "resent",
            Self::Moved => "moved",
            Self::Held => "held",
            Self::Dropped => "dropped",
        }
    }

    pub(super) fn parse(text: &str) -> Option<Self> {
        [Self::Resent, Self::Moved, Self::Held, Self::Dropped]
            .into_iter()
            .find(|kind| kind.as_str() == text)
    }
}

/// The last decision about a batch, and whose it was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchDecision {
    pub kind: BatchDecisionKind,
    pub user: String,
    pub at_ms: u64,
}

/// What the user confirmed to send a held batch again. Refused when it is no
/// longer so.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResendConfirmed {
    /// The batch's, as the screen showed it.
    pub changes: u32,
    /// The version it is to be sent to. Another one than the batch's: the user
    /// confirmed that it records to the same place.
    pub contract_version: String,
}

/// What the user confirmed to record to the same place: two versions of a DB
/// Command, the later one as it is applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SameDestination {
    /// The Hub and the revision of the definition in effect, as shown.
    pub hub_id: String,
    pub revision: u64,
    pub command: String,
    pub from: String,
    pub to: String,
}

/// How many batches [`Ledger::move_batches`] changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchesMoved {
    /// To be sent to the applied version now.
    pub moved: u64,
    /// Held, as the applied version has other columns.
    pub held: u64,
}

/// What two versions must have in common for a batch of one to be sent to the
/// other.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Shape {
    record_name: String,
    batch_id: BatchType,
    values: BTreeMap<String, BatchType>,
}

/// An automation's DB Command as it was applied.
pub(super) struct AppliedCommand {
    pub version: String,
    /// [`crate::automation::batch_db::BatchTarget::resend`].
    pub resend: bool,
    pub shape: Shape,
}
fn shape_of(
    definition: &AppliedDefinition,
    is_it: impl Fn(&str, &str) -> bool,
) -> Option<AppliedCommand> {
    let automations = definition.automations.as_array()?;
    automations.iter().find_map(|automation| {
        let id = automation["id"].as_str()?;
        let action = &automation["action"];
        if !is_it(id, action["command"].as_str()?) {
            return None;
        }
        let target = definition.batch_targets.get(id)?;
        let columns = action["values"].as_array()?;
        let values = columns.iter().zip(&target.values);
        let values =
            values.map(|(value, fit)| Some((value["column"].as_str()?.into(), fit.column)));
        let shape = Shape {
            record_name: target.record_name.clone(),
            batch_id: target.batch_id.column,
            values: values.collect::<Option<_>>()?,
        };
        Some(AppliedCommand {
            version: target.contract_version.clone(),
            resend: target.resend,
            shape,
        })
    })
}

/// A Hub's DB Command as `definition` was applied with it; `None` when it has
/// none of that name, or is another Hub's.
pub(super) fn shape_in(
    definition: Option<&AppliedDefinition>,
    hub_id: &str,
    command: &str,
) -> Option<AppliedCommand> {
    definition
        .filter(|definition| hub_key(&definition.hub_id) == hub_id)
        .and_then(|definition| shape_of(definition, |_, name| name == command))
}

fn refused(message: String) -> ServerError {
    ServerError::new(ErrorCode::InvalidRequest, message)
}

/// A batch a decision is about.
struct Subject {
    hub_id: String,
    command: String,
    contract_version: String,
    revision: u64,
    automation_id: String,
}

impl Ledger {
    /// Sends a held batch again, before the ones kept after it.
    pub(crate) fn resend_batch(
        &self,
        run_id: &str,
        confirmed: &ResendConfirmed,
        user: &str,
    ) -> Result<(), ServerError> {
        let batch = self.subject(run_id)?;
        let applied = self.applied_shape(&batch.hub_id, &batch.command)?;
        let to = applied
            .as_ref()
            .map_or(&batch.contract_version, |applied| &applied.version);
        if *to != confirmed.contract_version {
            return Err(refused(format!(
                "the batch of the run {run_id} would be sent to the version {to}"
            )));
        }
        let kind = if *to == batch.contract_version {
            BatchDecisionKind::Resent
        } else {
            let kept = self.shape_kept(batch.revision, &batch.automation_id)?;
            if kept.is_none() || kept.as_ref() != applied.as_ref().map(|applied| &applied.shape) {
                return Err(refused(format!(
                    "the applied version has other columns than the batch of the run {run_id}"
                )));
            }
            BatchDecisionKind::Moved
        };
        self.decide(
            (run_id, confirmed.changes, user),
            (BatchState::Held, BatchState::Waiting, kind),
            None,
            applied.as_ref(),
        )
    }

    /// Gives up a held batch: it is not sent any more. Its identity stays
    /// known, so the PLC asking for the same one again is answered `done`.
    pub(crate) fn drop_batch(
        &self,
        run_id: &str,
        changes: u32,
        user: &str,
    ) -> Result<(), ServerError> {
        self.subject(run_id)?;
        self.decide(
            (run_id, changes, user),
            (
                BatchState::Held,
                BatchState::Dropped,
                BatchDecisionKind::Dropped,
            ),
            None,
            None,
        )
    }

    /// Holds a batch that waits, so that the next ones go on. Not while its
    /// answer is awaited.
    pub(crate) fn hold_batch(
        &self,
        run_id: &str,
        changes: u32,
        user: &str,
    ) -> Result<(), ServerError> {
        self.subject(run_id)?;
        self.decide(
            (run_id, changes, user),
            (
                BatchState::Waiting,
                BatchState::Held,
                BatchDecisionKind::Held,
            ),
            Some(BATCH_HELD_BY_USER),
            None,
        )
    }

    /// `to_version`: what it is sent to from now on, when that may be another.
    fn decide(
        &self,
        (run_id, changes, user): (&str, u32, &str),
        (from, to, kind): (BatchState, BatchState, BatchDecisionKind),
        reason: Option<&str>,
        to_version: Option<&AppliedCommand>,
    ) -> Result<(), ServerError> {
        self.keeps_changes()?;
        let changed = self
            .conn()?
            .execute(
                "UPDATE batches SET state = ?3, decision = ?4, decided_by = ?5, \
                 decided_at_ms = ?6, reason = COALESCE(?7, reason), \
                 contract_version = COALESCE(?8, contract_version), \
                 resend = COALESCE(?10, resend) \
                 WHERE run_id = ?1 AND changes = ?2 AND state = ?9 AND sending = 0",
                params![
                    run_id,
                    changes,
                    to.as_str(),
                    kind.as_str(),
                    user,
                    ms(now_ms()),
                    reason,
                    to_version.map(|to| &to.version),
                    from.as_str(),
                    to_version.map(|to| to.resend)
                ],
            )
            .map_err(|e| record_failed(&e))?;
        if changed == 1 {
            Ok(())
        } else {
            Err(refused(format!(
                "the batch of the run {run_id} is not as it was shown any more"
            )))
        }
    }

    /// Sends what was kept for an earlier version of a DB Command to the
    /// applied one. What may have been sent before stays: a user decides about
    /// each of those. What has other columns is held.
    pub(crate) fn move_batches(
        &mut self,
        same: &SameDestination,
        user: &str,
    ) -> Result<BatchesMoved, ServerError> {
        self.keeps_changes()?;
        if self.revision()? != same.revision {
            return Err(refused("another definition was applied since".into()));
        }
        let hub_id = hub_key(&same.hub_id);
        let Some(AppliedCommand {
            version,
            resend,
            shape,
        }) = self.applied_shape(&hub_id, &same.command)?
        else {
            return Err(refused(format!(
                "{} is not applied for this Hub",
                same.command
            )));
        };
        if version != same.to || same.from == same.to {
            return Err(refused(format!(
                "the applied version of {} is {version}",
                same.command
            )));
        }
        // By what each was kept under, not one by one: there may be 10,000.
        let kept_under = self.kept_under(&hub_id, same)?;
        let mut changes = Vec::new();
        for (revision, automation_id) in kept_under {
            let fits = self.shape_kept(revision, &automation_id)?.as_ref() == Some(&shape);
            changes.push((revision, automation_id, fits));
        }
        let now = ms(now_ms());
        let of = "hub_id = ?1 AND command = ?2 AND contract_version = ?3 \
            AND state = 'waiting' AND sent_at_ms IS NULL \
            AND EXISTS (SELECT 1 FROM runs r WHERE r.id = run_id \
              AND r.revision = ?4 AND r.automation_id = ?5)";
        let mut done = BatchesMoved { moved: 0, held: 0 };
        let tx = self
            .conn_mut()?
            .transaction()
            .map_err(|e| record_failed(&e))?;
        for (revision, automation_id, fits) in changes {
            if fits {
                done.moved += tx
                    .execute(
                        &format!(
                            "UPDATE batches SET contract_version = ?6, reason = NULL, \
                             decision = ?7, decided_by = ?8, decided_at_ms = ?9, resend = ?10 \
                             WHERE {of}"
                        ),
                        params![
                            hub_id,
                            same.command,
                            same.from,
                            ms(revision),
                            automation_id,
                            same.to,
                            BatchDecisionKind::Moved.as_str(),
                            user,
                            now,
                            resend
                        ],
                    )
                    .map_err(|e| record_failed(&e))? as u64;
            } else {
                done.held += tx
                    .execute(
                        &format!("UPDATE batches SET state = 'held', reason = ?6 WHERE {of}"),
                        params![
                            hub_id,
                            same.command,
                            same.from,
                            ms(revision),
                            automation_id,
                            BATCH_COLUMNS_CHANGED
                        ],
                    )
                    .map_err(|e| record_failed(&e))? as u64;
            }
        }
        tx.commit().map_err(|e| record_failed(&e))?;
        Ok(done)
    }

    /// The definitions and automations the batches never sent were kept under.
    fn kept_under(
        &self,
        hub_id: &str,
        same: &SameDestination,
    ) -> Result<Vec<(u64, String)>, ServerError> {
        let conn = self.conn()?;
        let mut statement = conn
            .prepare(
                "SELECT DISTINCT r.revision, r.automation_id \
                 FROM batches b JOIN runs r ON r.id = b.run_id \
                 WHERE b.hub_id = ?1 AND b.command = ?2 AND b.contract_version = ?3 \
                 AND b.state = 'waiting' AND b.sent_at_ms IS NULL",
            )
            .map_err(|e| record_failed(&e))?;
        let rows = statement
            .query_map([hub_id, &same.command, &same.from], |row| {
                Ok((unsigned(row.get(0)?), row.get(1)?))
            })
            .map_err(|e| record_failed(&e))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| record_failed(&e))?;
        Ok(rows)
    }

    fn subject(&self, run_id: &str) -> Result<Subject, ServerError> {
        self.conn()?
            .query_row(
                "SELECT b.hub_id, b.command, b.contract_version, r.revision, r.automation_id \
                 FROM batches b JOIN runs r ON r.id = b.run_id WHERE b.run_id = ?1",
                [run_id],
                |row| {
                    Ok(Subject {
                        hub_id: row.get(0)?,
                        command: row.get(1)?,
                        contract_version: row.get(2)?,
                        revision: unsigned(row.get(3)?),
                        automation_id: row.get(4)?,
                    })
                },
            )
            .optional()
            .map_err(|e| record_failed(&e))?
            .ok_or_else(|| refused(format!("the run {run_id} kept no batch")))
    }

    /// [`shape_in`] the definition in effect.
    fn applied_shape(
        &self,
        hub_id: &str,
        command: &str,
    ) -> Result<Option<AppliedCommand>, ServerError> {
        Ok(shape_in(self.current()?.as_ref(), hub_id, command))
    }

    pub(super) fn shape_kept(
        &self,
        revision: u64,
        automation_id: &str,
    ) -> Result<Option<Shape>, ServerError> {
        Ok(self
            .definition(revision)?
            .and_then(|definition| shape_of(&definition, |id, _| id == automation_id))
            .map(|applied| applied.shape))
    }
}

#[cfg(test)]
#[path = "batch_decisions_tests.rs"]
mod tests;
