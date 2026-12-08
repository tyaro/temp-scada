//! The batch write `operation_write_batch` (screen-write-entry §6, #312
//! W4a): the rows selected on a screen table, written one after another
//! with one of the table's `actions`. Every row runs the single write's
//! steps (`write_row`, §4 of the operation stage-3 design) with the
//! batch's admission fixed; no step of its own sends.
//!
//! Order: the request's shape (refused unrecorded), step 2 once for the
//! batch, the terminal's hold (`busy` for every other write until the
//! batch ends), the confirmed rows against the applied table (one mismatch
//! sends nothing), then the rows in order, waiting out the minimum interval
//! between them. A row that ends `uncertain` or `stopped`, or that finds the
//! user, permission, phase, Project or write state changed, stops the batch:
//! the rest are recorded `refused` (`batch_aborted`). A cancel stops before
//! the next row (`batch_cancelled`); a row already started is not taken
//! back.
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::resolve::{
    button_value, items, matches_expected, resolve_target_for, resolve_value, table_row_equipment,
    AppliedProject, CellRef, HubBinding, OperationWriteRequest, SlotType,
};
use super::{
    admission, check_shape, min_interval, reason, refuse, request_record, write_row, BatchRow,
    Known, OperationWrite, WriteResult,
};
use crate::operation_db::Outcome;

/// The most rows one batch writes (§6).
pub const MAX_BATCH_ROWS: usize = 50;

/// The `operation_write_batch` request (§6): the table, the action and the
/// rows the confirmation listed, each with what it showed.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OperationWriteBatchRequest {
    pub project_id: String,
    pub project_digest: String,
    pub screen_id: String,
    /// The screen table.
    pub object_id: String,
    /// The index of the table's `actions`.
    pub action_index: u64,
    /// The confirmed rows, in the order they are written (1–50).
    pub rows: Vec<BatchRowRequest>,
    /// What the confirmation's values were read from (§7.1 の 7): one for
    /// the batch, every row is written with it.
    #[serde(default)]
    pub hub: Option<HubBinding>,
}

/// One confirmed row: the table row (from 0) and the equipment, slot and
/// value the confirmation showed for it.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BatchRowRequest {
    pub row: u64,
    pub equipment_id: String,
    pub slot_name: String,
    pub expected_value: Value,
}

/// The answer: `reason` when the whole batch was refused before any row
/// (every row then carries the same refusal, recorded except for
/// `invalid_request` of the shape, which has no rows); `stopped_at` the
/// row whose outcome or change stopped the batch; the rows' results in the
/// request's order.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchResult {
    pub reason: Option<String>,
    pub stopped_at: Option<u64>,
    pub rows: Vec<BatchRowResult>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchRowResult {
    pub row: u64,
    #[serde(flatten)]
    pub result: WriteResult,
}

/// What the screen hears while a batch runs: the row about to be written
/// (`result: None`), then each row's result (also the rows not sent after
/// a stop or a cancel). `index` counts from 0 in the request's order.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchProgress {
    pub index: usize,
    pub total: usize,
    pub row: u64,
    pub result: Option<WriteResult>,
}

type ProgressFn = dyn Fn(&BatchProgress) + Send + Sync;

/// The caller's handle on a running batch: [`Self::cancel`] stops it before
/// the next row (the row being written finishes), and the progress callback
/// hears [`BatchProgress`]. The Tauri command keeps it to cancel from
/// another command and to emit the progress as events (W4b).
#[derive(Default)]
pub struct BatchControl {
    cancelled: AtomicBool,
    progress: Option<Box<ProgressFn>>,
    /// Who started the batch (the Tauri webview's label), so a cancel from
    /// another one does not reach it (#476 review).
    owner: Option<String>,
}

impl BatchControl {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_progress(progress: impl Fn(&BatchProgress) + Send + Sync + 'static) -> Self {
        Self {
            cancelled: AtomicBool::new(false),
            progress: Some(Box::new(progress)),
            owner: None,
        }
    }

    /// Bind the batch to who started it, for [`BatchKeeper::cancel_owned`].
    pub fn owned_by(mut self, owner: impl Into<String>) -> Self {
        self.owner = Some(owner.into());
        self
    }

    /// Send no further row.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    fn report(&self, progress: BatchProgress) {
        if let Some(report) = &self.progress {
            report(&progress);
        }
    }
}

/// The terminal's running batch, for the cancel from another command
/// (#475 review). Only the batch kept here enters
/// [`operation_write_batch`]: one that finds another kept is refused
/// `busy` before it runs, so the hold the host takes
/// (`OperationLog::begin_batch`) and the control the cancel reaches are
/// always the same batch's.
#[derive(Default)]
pub struct BatchKeeper {
    running: Mutex<Option<Arc<BatchControl>>>,
}

impl BatchKeeper {
    pub fn new() -> Self {
        Self::default()
    }

    /// Cancel the kept batch: no further row is sent. `false` when none
    /// runs.
    pub fn cancel(&self) -> bool {
        let running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        let Some(control) = running.as_ref() else {
            return false;
        };
        control.cancel();
        true
    }

    /// Cancel the kept batch only when `owner` started it (#476 review: a
    /// cancel is the answer of the batch it was pressed for). `false` when
    /// none runs or another's runs, which goes on.
    pub fn cancel_owned(&self, owner: &str) -> bool {
        let running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        let Some(control) = running.as_ref() else {
            return false;
        };
        if control.owner.as_deref() != Some(owner) {
            return false;
        }
        control.cancel();
        true
    }

    fn keep(&self, control: &Arc<BatchControl>) -> Option<Kept<'_>> {
        let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        if running.is_some() {
            return None;
        }
        *running = Some(control.clone());
        Some(Kept {
            keeper: self,
            control: control.clone(),
        })
    }
}

/// The kept control, forgotten when the batch ends (also when its future
/// is dropped).
struct Kept<'a> {
    keeper: &'a BatchKeeper,
    control: Arc<BatchControl>,
}

impl Drop for Kept<'_> {
    fn drop(&mut self) {
        let mut running = self
            .keeper
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if running
            .as_ref()
            .is_some_and(|kept| Arc::ptr_eq(kept, &self.control))
        {
            *running = None;
        }
    }
}

/// Run one batch kept in `keeper` for the cancel (§6). When another batch
/// is kept, every row is refused `busy` and none is sent: recorded as the
/// single write's `busy`, after the shape and the admission.
pub async fn operation_write_batch_kept(
    context: &OperationWrite<'_>,
    request: &OperationWriteBatchRequest,
    control: &Arc<BatchControl>,
    keeper: &BatchKeeper,
) -> BatchResult {
    let Some(_kept) = keeper.keep(control) else {
        return refuse_busy(context, request).await;
    };
    operation_write_batch(context, request, control).await
}

/// The batch's shape (step 1): the ids, 1–50 rows, no row twice. Refused
/// with `invalid_request` and never recorded; the detail is for the log.
pub fn check_batch_shape(request: &OperationWriteBatchRequest) -> Result<(), &'static str> {
    if request.rows.is_empty() || request.rows.len() > MAX_BATCH_ROWS {
        return Err("rows");
    }
    let mut seen = HashSet::new();
    for row in &request.rows {
        if !seen.insert(row.row) {
            return Err("rows.row");
        }
        check_shape(&row_request(request, row, 0))?;
    }
    Ok(())
}

/// The single write of one row: the action's button on the row's
/// equipment, from the table placement.
fn row_request(
    request: &OperationWriteBatchRequest,
    row: &BatchRowRequest,
    button_index: u64,
) -> OperationWriteRequest {
    OperationWriteRequest {
        project_id: request.project_id.clone(),
        project_digest: request.project_digest.clone(),
        screen_id: request.screen_id.clone(),
        object_id: request.object_id.clone(),
        equipment_id: row.equipment_id.clone(),
        slot_name: row.slot_name.clone(),
        button_index: Some(button_index),
        input: None,
        expected_value: row.expected_value.clone(),
        cell: None::<CellRef>,
        hub: request.hub.clone(),
    }
}

/// The confirmed rows against the applied table (§6 「対象の固定」): the
/// button index of the action when every row's equipment, slot and value
/// are what the table resolves to now. Another Project is `project_changed`;
/// no such table, action or selectable row is `invalid_request`; a row
/// whose equipment, slot or value differs is `project_changed`. A slot or
/// button the row's equipment type lacks is left to the row's own step 3
/// (`unknown_slot`, `no_write_def`, `invalid_button`): the types may differ
/// by row, so the Project check does not look at them.
pub fn resolve_batch(
    applied: &AppliedProject<'_>,
    request: &OperationWriteBatchRequest,
) -> Result<u64, &'static str> {
    if request.project_id != applied.id || request.project_digest != applied.digest {
        return Err(reason::PROJECT_CHANGED);
    }
    let doc = applied.project.as_value();
    let table = items(&doc["screens"])
        .find(|screen| screen["id"] == request.screen_id.as_str())
        .and_then(|screen| {
            items(&screen["objects"]).find(|object| object["id"] == request.object_id.as_str())
        })
        .filter(|object| {
            object["shape"]["type"] == "table" && object["shape"].get("select").is_some()
        })
        .ok_or(reason::INVALID_REQUEST)?;
    let action = usize::try_from(request.action_index)
        .ok()
        .and_then(|index| table["shape"]["actions"].as_array()?.get(index))
        .ok_or(reason::INVALID_REQUEST)?;
    let (Some(slot_name), Some(button_index)) =
        (action["slotName"].as_str(), action["buttonIndex"].as_u64())
    else {
        return Err(reason::INVALID_REQUEST);
    };
    let mut changed = false;
    for row in &request.rows {
        let equipment_id = table_row_equipment(table, row.row).ok_or(reason::INVALID_REQUEST)?;
        if row.equipment_id != equipment_id || row.slot_name != slot_name {
            changed = true;
            continue;
        }
        if let Some(value) = action_value(doc, equipment_id, slot_name, button_index) {
            changed |= !matches_expected(value, &row.expected_value);
        }
    }
    if changed {
        return Err(reason::PROJECT_CHANGED);
    }
    Ok(button_index)
}

/// The value the action writes to `equipment_id`, when its type has the
/// slot and the button.
fn action_value(
    doc: &Value,
    equipment_id: &str,
    slot_name: &str,
    button_index: u64,
) -> Option<super::WriteValue> {
    let equipment = items(&doc["equipment"]).find(|item| item["id"] == equipment_id)?;
    let kind = items(&doc["equipmentTypes"]).find(|kind| kind["id"] == equipment["typeId"])?;
    let slot = items(&kind["slots"]).find(|slot| slot["name"] == slot_name)?;
    let slot_type = match slot["type"].as_str()? {
        "bool" => SlotType::Bool,
        "number" => SlotType::Number,
        "state" => SlotType::State,
        _ => return None,
    };
    let button = slot["write"]["buttons"]
        .as_array()?
        .get(usize::try_from(button_index).ok()?)?;
    button_value(slot_type, &button["value"])
}

/// Whether a row's result stops the batch (§6 「止める条件」). A row
/// `tagged_out` does not (the tag is its equipment's, the batch goes on);
/// `tag_unknown` does, whether the host's check or the server's relay
/// answered it (the server cannot be trusted for any row, #315 T2).
fn stops(result: &WriteResult) -> bool {
    if result.reason.as_deref() == Some(reason::TAG_UNKNOWN) {
        return true;
    }
    match result.outcome {
        Outcome::Uncertain | Outcome::Stopped => true,
        Outcome::Refused => matches!(
            result.reason.as_deref(),
            Some(
                reason::AUTH_CHANGED
                    | reason::PHASE_CHANGED
                    | reason::PROJECT_CHANGED
                    | reason::WRITE_STOPPED
                    | reason::KEY_INVALID
                    | reason::KEY_CHANGED
                    | reason::NOT_RUNTIME
            )
        ),
        _ => false,
    }
}

/// Steps 1 and 2: the shape (refused without a record), then who the batch
/// is for, fixed for every row.
async fn admit(
    context: &OperationWrite<'_>,
    request: &OperationWriteBatchRequest,
) -> Result<(Who, super::Admitted), BatchResult> {
    if let Err(field) = check_batch_shape(request) {
        eprintln!("operation write batch: invalid request ({field})");
        return Err(BatchResult {
            reason: Some(reason::INVALID_REQUEST.into()),
            stopped_at: None,
            rows: Vec::new(),
        });
    }
    let admission = admission(&*context.env, context.auth.as_deref()).await;
    let who = Who {
        user: admission.user.clone(),
        phase: admission.phase.map(|phase| phase.as_str().to_owned()),
    };
    match admission.result {
        Ok(admitted) => Ok((who, admitted)),
        Err(code) => Err(refuse_all(context, request, &who, code).await),
    }
}

/// A batch refused `busy` before it runs, as the single write is: after
/// the shape and the admission.
async fn refuse_busy(
    context: &OperationWrite<'_>,
    request: &OperationWriteBatchRequest,
) -> BatchResult {
    match admit(context, request).await {
        Ok((who, _)) => refuse_all(context, request, &who, reason::BUSY).await,
        Err(refused) => refused,
    }
}

/// Run one batch (§6). `control` cancels it and hears its progress.
pub async fn operation_write_batch(
    context: &OperationWrite<'_>,
    request: &OperationWriteBatchRequest,
    control: &BatchControl,
) -> BatchResult {
    let (who, admitted) = match admit(context, request).await {
        Ok(admitted) => admitted,
        Err(refused) => return refused,
    };
    // The terminal's hold: no other write starts until the batch ends.
    let Some(slot) = context.log.begin_batch() else {
        return refuse_all(context, request, &who, reason::BUSY).await;
    };
    // 3. The confirmed rows against the applied table.
    let button_index = match context.project.as_ref() {
        None => Err(reason::PROJECT_CHANGED),
        Some(_) if context.env.project_changed(&request.project_digest) => {
            Err(reason::PROJECT_CHANGED)
        }
        Some(applied) => resolve_batch(applied, request),
    };
    let button_index = match button_index {
        Ok(index) => index,
        Err(code) => return refuse_all(context, request, &who, code).await,
    };
    let total = request.rows.len();
    let mut results = Vec::with_capacity(total);
    let mut stopped_at = None;
    let mut rows = request.rows.iter().enumerate();
    let mut rest_reason = None;
    for (index, row) in rows.by_ref() {
        // The minimum interval (§7) is waited out, not refused, between
        // the batch's own rows. Cancelling is checked after the wait, so a
        // cancel during the wait sends no further row (#473 review).
        let wait = context
            .log
            .until_interval(min_interval(&context.hub, &context.log));
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
        if control.is_cancelled() {
            rest_reason = Some(reason::BATCH_CANCELLED);
            let result = refuse_row(
                context,
                request,
                row,
                button_index,
                &who,
                reason::BATCH_CANCELLED,
            )
            .await;
            report(control, &mut results, index, total, row.row, result);
            break;
        }
        control.report(BatchProgress {
            index,
            total,
            row: row.row,
            result: None,
        });
        let single = row_request(request, row, button_index);
        let result = write_row(
            context,
            &single,
            Some(BatchRow {
                token: slot.token(),
                admitted: &admitted,
                row: row.row,
            }),
        )
        .await;
        let stop = stops(&result);
        report(control, &mut results, index, total, row.row, result);
        if stop {
            stopped_at = Some(row.row);
            rest_reason = Some(reason::BATCH_ABORTED);
            break;
        }
    }
    if let Some(code) = rest_reason {
        for (index, row) in rows {
            let result = refuse_row(context, request, row, button_index, &who, code).await;
            report(control, &mut results, index, total, row.row, result);
        }
    }
    drop(slot);
    BatchResult {
        reason: None,
        stopped_at,
        rows: results,
    }
}

fn report(
    control: &BatchControl,
    results: &mut Vec<BatchRowResult>,
    index: usize,
    total: usize,
    row: u64,
    result: WriteResult,
) {
    control.report(BatchProgress {
        index,
        total,
        row,
        result: Some(result.clone()),
    });
    results.push(BatchRowResult { row, result });
}

/// The user and phase the batch's refusals are recorded with.
struct Who {
    user: Option<String>,
    phase: Option<String>,
}

/// Record `code` for one row that is not written, with what the Project
/// resolves it to as far as it goes.
async fn refuse_row(
    context: &OperationWrite<'_>,
    request: &OperationWriteBatchRequest,
    row: &BatchRowRequest,
    button_index: u64,
    who: &Who,
    code: &str,
) -> WriteResult {
    let single = row_request(request, row, button_index);
    let mut record = request_record(context, &single);
    if let Some(user) = &who.user {
        record.user = user.clone();
    }
    if let Some(phase) = &who.phase {
        record.phase = phase.clone();
    }
    if let Some(applied) = context.project.as_ref() {
        let mut known = Known::default();
        // The table row's own target (not the Symbol placement check), so
        // the record keeps the tag and value of an unsent row (#473 review).
        let _ = resolve_target_for(applied, &single, Some(row.row), &mut known)
            .and_then(|target| resolve_value(&target, &single, &mut known));
        record.equipment_code = known.equipment_code;
        record.tag = known.tag;
        record.value = super::record_value(&single, known.value);
    }
    refuse(context, &record, code).await
}

/// The whole batch refused before any row: every row recorded with `code`.
async fn refuse_all(
    context: &OperationWrite<'_>,
    request: &OperationWriteBatchRequest,
    who: &Who,
    code: &'static str,
) -> BatchResult {
    let button_index = context
        .project
        .as_ref()
        .and_then(|applied| resolve_batch_action(applied, request))
        .unwrap_or(0);
    let mut rows = Vec::with_capacity(request.rows.len());
    for row in &request.rows {
        let result = refuse_row(context, request, row, button_index, who, code).await;
        rows.push(BatchRowResult {
            row: row.row,
            result,
        });
    }
    BatchResult {
        reason: Some(code.into()),
        stopped_at: None,
        rows,
    }
}

/// The action's button index as far as the table has it, for the record of
/// a refusal.
fn resolve_batch_action(
    applied: &AppliedProject<'_>,
    request: &OperationWriteBatchRequest,
) -> Option<u64> {
    let doc = applied.project.as_value();
    let table = items(&doc["screens"])
        .find(|screen| screen["id"] == request.screen_id.as_str())
        .and_then(|screen| {
            items(&screen["objects"]).find(|object| object["id"] == request.object_id.as_str())
        })?;
    let index = usize::try_from(request.action_index).ok()?;
    table["shape"]["actions"].as_array()?.get(index)?["buttonIndex"].as_u64()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_request_deserializes_from_the_webview_shape() {
        let request: OperationWriteBatchRequest = serde_json::from_value(json!({
            "projectId": "p", "projectDigest": "d", "screenId": "s", "objectId": "o",
            "actionIndex": 1,
            "rows": [{"row": 2, "equipmentId": "e", "slotName": "run", "expectedValue": true}]
        }))
        .unwrap();
        assert_eq!(request.rows[0].row, 2);
        assert!(serde_json::from_value::<OperationWriteBatchRequest>(json!({
            "projectId": "p", "projectDigest": "d", "screenId": "s", "objectId": "o",
            "actionIndex": 0, "rows": [], "extra": 1
        }))
        .is_err());
    }
}
