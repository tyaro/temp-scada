//! The batch write commands (screen-write-entry §6, #312 W4c). A thin
//! caller of `scada_host::operation_write::operation_write_batch`, which
//! owns the checks, the hold (`busy` for every other write), the record and
//! the sends.
//!
//! - `operation_write_batch` runs one batch and answers its `BatchResult`.
//!   While it runs, the host's `BatchProgress` (`index`, `total`, `row`,
//!   `result`: none when the row starts, the row's result when it ends,
//!   also for the rows not sent) is emitted as
//!   [`BATCH_PROGRESS_EVENT`] to the calling webview only, in order.
//! - `operation_write_batch_cancel` cancels the batch this terminal runs:
//!   no further row is sent (the row being written finishes; the rest are
//!   `batch_cancelled`). The control is kept in `OperationState`.
//! - Both are Runtime-only, as the single write is; Editor mode simulates
//!   in the webview (`operation-simulation.ts`).
use std::sync::Arc;

use scada_host::operation_db::Outcome;
use scada_host::operation_write::{
    self, check_batch_shape, reason, BatchControl, BatchResult, BatchRowResult,
    OperationWriteBatchRequest, WriteResult,
};
use tauri::{AppHandle, Emitter, EventTarget, Runtime, State, Webview};

use crate::app_mode::AppMode;
use crate::auth::AuthState;
use crate::operation::{write_context, OperationState};
use crate::runtime::StartupProject;
use crate::NativeHost;

/// The progress event of a running batch (payload: `BatchProgress`).
pub const BATCH_PROGRESS_EVENT: &str = "scada:operation-batch-progress";

/// `operation_write_batch`: the rows selected on a screen table, written in
/// order with one of its actions (§6). The answer is `BatchResult`
/// (`reason`, `stoppedAt`, `rows`); the only error is `"runtimeOnly"` (or
/// the IPC's own for arguments that do not deserialize).
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn operation_write_batch<R: Runtime>(
    app: AppHandle<R>,
    webview: Webview<R>,
    mode: State<'_, AppMode>,
    startup: State<'_, StartupProject>,
    auth: State<'_, AuthState>,
    operations: State<'_, OperationState>,
    host: State<'_, NativeHost>,
    request: OperationWriteBatchRequest,
) -> Result<BatchResult, String> {
    mode.require_runtime()?;
    let log = match operations.log() {
        Ok(log) => log,
        Err(why) => return Ok(unrecordable(&request, why)),
    };
    // The webview only: `labeled` would also reach the listeners of the
    // window and webview window of the same label (as the live trend).
    let target = EventTarget::webview(webview.label());
    let control = Arc::new(BatchControl::with_progress(move |progress| {
        let _ = app.emit_to(target.clone(), BATCH_PROGRESS_EVENT, progress);
    }));
    let _kept = Kept::new(&operations, &control);
    let context = write_context(&mode, &startup, &auth, &operations, &host, log);
    Ok(operation_write::operation_write_batch(&context, &request, &control).await)
}

/// `operation_write_batch_cancel`: send no further row of the batch this
/// terminal runs. `true` when one ran. Runtime-only.
#[tauri::command]
pub fn operation_write_batch_cancel(
    mode: State<'_, AppMode>,
    operations: State<'_, OperationState>,
) -> Result<bool, String> {
    mode.require_runtime()?;
    Ok(operations.cancel_batch())
}

/// The control kept for the cancel while the batch runs, forgotten when
/// the command ends (also when its future is dropped).
struct Kept<'a> {
    operations: &'a OperationState,
    control: Option<Arc<BatchControl>>,
}

impl<'a> Kept<'a> {
    fn new(operations: &'a OperationState, control: &Arc<BatchControl>) -> Self {
        let kept = operations.keep_batch(control);
        Self {
            operations,
            control: kept.then(|| control.clone()),
        }
    }
}

impl Drop for Kept<'_> {
    fn drop(&mut self) {
        if let Some(control) = &self.control {
            self.operations.release_batch(control);
        }
    }
}

/// The answer when the record is not open: a malformed batch is still
/// `invalid_request` without rows (never recorded), anything else
/// `record_failed` for every row, unrecorded.
fn unrecordable(request: &OperationWriteBatchRequest, why: &'static str) -> BatchResult {
    eprintln!("[banto-scada] operation write batch: the record is unavailable ({why})");
    if check_batch_shape(request).is_err() {
        return BatchResult {
            reason: Some(reason::INVALID_REQUEST.into()),
            stopped_at: None,
            rows: Vec::new(),
        };
    }
    let rows = request
        .rows
        .iter()
        .map(|row| BatchRowResult {
            row: row.row,
            result: WriteResult {
                outcome: Outcome::Refused,
                reason: Some(reason::RECORD_FAILED.into()),
                tag: None,
                value: None,
                audit_id: None,
                record_id: None,
                unrecorded: true,
            },
        })
        .collect();
    BatchResult {
        reason: Some(reason::RECORD_FAILED.into()),
        stopped_at: None,
        rows,
    }
}
