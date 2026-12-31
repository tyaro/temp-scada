//! What the screens show of the automations (S10b A3, server-automation
//! design §4.2, §4.8〜§4.10): one view of the ledger, with the requests that
//! stand but are not taken. Read-only.

use banto_tagclient::ValueQuality;
use serde::{Deserialize, Serialize};

use super::apply::connected_hub;
use super::definition::Definition;
use super::engine::on_hub;
use super::ledger::batch_view::BatchQueue;
use super::ledger::batches::BatchRow;
use super::ledger::{AppliedDefinition, OpenExecution, RunRecord, StoppedAutomation};
use super::queue;
use crate::core::Shared;
use crate::error::ServerError;
use crate::values;

/// The automations of the server as they are now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationStatus {
    /// The Hub connected now, for which an apply would be stored; absent
    /// while none is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hub_id: Option<String>,
    /// The registration of the key of the Hub's database, another one each
    /// time ([`crate::Datasets::key`]); absent without a key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database_key: Option<String>,
    /// The definition in effect; absent before the first apply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied: Option<AppliedDefinition>,
    /// Whether the Hub connected now is the one the definition was applied
    /// for; absent while none is connected or nothing is applied. On another
    /// Hub nothing is taken until it is applied again (§4.3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_applied_hub: Option<bool>,
    pub open_executions: Vec<OpenExecution>,
    pub stopped: Vec<StoppedAutomation>,
    pub standing_requests: Vec<StandingRequest>,
    /// Of each applied automation, the last run whose writes are not known,
    /// until a later run of it succeeds (§4.1).
    pub uncertain_runs: Vec<RunRecord>,
    /// The kept batch records, of every definition there was.
    pub batches: BatchQueue,
}

/// A run's batch record, to look into in the Hub and its database (§4.5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationBatch {
    /// This server as the Hub's investigations name it (`sourceId`); the
    /// run's id is the `correlationId`.
    pub source_id: String,
    /// The Hub it was for, of the definition the run was made under: not the
    /// one connected now. Absent when that definition cannot be told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hub_id: Option<String>,
    pub run: RunRecord,
    pub batch: BatchRow,
}

/// A handshake's request that is on and not taken.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StandingRequest {
    pub automation_id: String,
    pub automation_name: String,
    pub request_tag: String,
    pub reason: StandingReason,
}

/// Why a standing request is not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StandingReason {
    /// The automation is stopped (§4.10).
    Stopped,
    /// It must be seen off once first (§4.2).
    NotSeenOff,
}

pub(crate) fn status(shared: &Shared) -> Result<AutomationStatus, ServerError> {
    let side = &shared.automation;
    // One lock for the whole view, so that its parts are of one moment.
    let not_sent = queue::not_sent(shared);
    let (ledger, sending) = side.lock_with_sending()?;
    let batches = ledger.batch_queue(sending, not_sent)?;
    let applied = ledger.current()?;
    let mut open_executions = ledger.open_executions()?;
    for open in &mut open_executions {
        if open.state == crate::ExecutionState::Uncertain && open.batch_sent.is_none() {
            open.batch_sent = ledger.unsent_batch(open.revision, &open.automation_id)?;
        }
    }
    let stopped = ledger.stopped()?;
    let mut standing_requests = Vec::new();
    let mut uncertain_runs = Vec::new();
    let mut on_applied_hub = None;
    if let Some(applied) = &applied {
        let definition = Definition::of(applied.clone())?;
        let view = values::latest(shared);
        if view.link().hub_id.is_some() && view.link().state == crate::HubLinkState::Connected {
            on_applied_hub = Some(on_hub(view.link(), &definition.hub_id));
        }
        let trusted = view.source().is_some() && on_applied_hub == Some(true);
        for automation in &definition.automations {
            if let Some(mut run) = ledger.unresolved_run(&automation.id)? {
                if run.batch_sent.is_none() {
                    run.batch_sent = ledger.unsent_batch(run.revision, &run.automation_id)?;
                }
                uncertain_runs.push(run);
            }
            let Some(request) = automation.request_tag().filter(|_| automation.runs()) else {
                continue;
            };
            let on = trusted
                && view.entry(request).is_some_and(|entry| {
                    entry.q == ValueQuality::Good && entry.v.is_some_and(|v| v != 0.0)
                });
            if !on || open_executions.iter().any(|e| e.tags.request == request) {
                continue;
            }
            let reason = if ledger.stopped_of(&automation.id, Some(request))?.is_some() {
                StandingReason::Stopped
            } else if side.is_zero_first(request) {
                StandingReason::NotSeenOff
            } else {
                // About to be taken.
                continue;
            };
            standing_requests.push(StandingRequest {
                automation_id: automation.id.clone(),
                automation_name: automation.name.clone(),
                request_tag: request.to_owned(),
                reason,
            });
        }
    }
    Ok(AutomationStatus {
        hub_id: connected_hub(shared.hub_side().link()),
        database_key: shared.automation.registered().map(|now| now.key),
        applied,
        on_applied_hub,
        open_executions,
        stopped,
        standing_requests,
        uncertain_runs,
        batches,
    })
}
