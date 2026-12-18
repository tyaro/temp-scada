//! The operation write `operation_write` on the host (operation stage-3
//! design §4–§6): the checks in the order of §4, the outcome of §5 written to
//! the operation record (`operation_db`), and the permission and phase rules
//! of §6. The Tauri command (O2b-2b) is a thin caller of [`operation_write`].
//!
//! Steps 1–6 run in the caller's future; a caller dropped inside step 6's
//! `begin` frees the send slot there (`OperationLog::begin`). Steps 7–8 (the
//! operator check, the re-check under the transition lock, the send) and
//! the outcome run in a spawned task started right after `begin` returns,
//! so a caller that goes away never leaves the send slot held or the row it
//! started unfinished.
//!
//! Repeated refusals are folded into one row by `OperationLog::refuse`
//! (`repeat_count`, §7, O2c-1). The terminal's write state (`write_stopped`,
//! `key_invalid`) and the minimum interval (`too_soon`) are the log's gate
//! (§7, O2c-2), checked at step 5 and again when step 6 takes the slot.
//!
//! The send goes through the terminal's server (S9b-5b, `relay`): the
//! terminal holds no write key of its own and never writes to the Hub. The
//! server's write key is the one `operation_key` keeps on the terminal that
//! runs the server (§7, O2c-3a), handed to the server by the host.
use std::sync::Arc;
use std::time::Duration;

use banto_tagclient::RequestedValue;
use scada_server::{CheckWrite, EquipmentTag, HubCatalog, HubRead, WriteCheck, WriteRequest};
use serde::Serialize;
use serde_json::{json, Value};

use crate::auth::CurrentSession;
#[cfg(test)]
use crate::auth::EQUIPMENT_OPERATE;
use crate::auth_phase::{AuthHost, AuthPhase};
use crate::operation_db::{
    BeginError, Finish, Gate, OperationDbError, OperationLog, Outcome, RequestRecord, INTERRUPTED,
};

mod batch;
mod browser;
mod catalog;
mod condition;
mod history;
mod hub_query;
mod relay;
mod resolve;
mod view;

#[cfg(test)]
mod flow_tests;
#[cfg(test)]
mod tests;

pub use batch::{
    check_batch_shape, operation_write_batch, operation_write_batch_kept, resolve_batch,
    BatchControl, BatchKeeper, BatchProgress, BatchResult, BatchRowRequest, BatchRowResult,
    OperationWriteBatchRequest, MAX_BATCH_ROWS,
};
pub use browser::install_browser_operations;
pub use catalog::{check_catalog, hub_value, MAX_SAFE_INTEGER};
pub use condition::{
    condition_holds, condition_met, condition_of, condition_tag_readable, condition_tags,
    conditions_met, snapshot_matches, Condition, ConditionValues,
};
pub use history::{
    operation_history, HistoryOutcome, HistoryRow, OperationHistory, OperationHistoryRequest,
    HISTORY_PAGE,
};
pub use hub_query::{query_reason, HubCatalogFuture, HubQuery, HubReadFuture};
pub use relay::{
    classify_rejected, classify_relay_error, finish_of_relay, started_in_task, CheckFuture,
    NoServer, RelayFuture, StartGuard, StartSend, StartedFuture, WriteRelay,
};
use resolve::resolve_target_for;
pub use resolve::{
    check_shape, parse_input, resolve, resolve_target, resolve_value, slot_decimals, tag_targets,
    AppliedProject, Bound, CellRef, HubBinding, Known, OperationWriteRequest, Resolved, SlotType,
    TagTargets, Target, WriteValue, MAX_ID_CHARS, MAX_INPUT_CHARS,
};
pub use view::{
    operation_view, LatestRow, LatestState, OperationView, OperationViewRequest, SlotView,
    ViewContext,
};

/// The refusal codes of §4 (the `reason` of a `refused` row).
pub mod reason {
    pub const INVALID_REQUEST: &str = "invalid_request";
    pub const NOT_RUNTIME: &str = "not_runtime";
    pub const AUTH_UNAVAILABLE: &str = "auth_unavailable";
    pub const PHASE_UNAVAILABLE: &str = "phase_unavailable";
    pub const NOT_AUTHORIZED: &str = "not_authorized";
    pub const PROJECT_CHANGED: &str = "project_changed";
    pub const UNKNOWN_EQUIPMENT: &str = "unknown_equipment";
    /// The equipment, or the target its slot resolved to, is tagged out on
    /// the server (#315 T2, equipment-tagout §5 「3 の後」): not sent. The
    /// server's relay answers the same code when the tag came after this
    /// check (`not_sent`).
    pub const TAGGED_OUT: &str = "tagged_out";
    /// The tags cannot be checked (the server cannot be reached, did not
    /// answer in time, or cannot trust its tags, #315 T2): not sent, and a
    /// batch stops its rest.
    pub const TAG_UNKNOWN: &str = "tag_unknown";
    pub const UNKNOWN_SLOT: &str = "unknown_slot";
    pub const NO_WRITE_DEF: &str = "no_write_def";
    pub const INVALID_BUTTON: &str = "invalid_button";
    pub const INVALID_VALUE: &str = "invalid_value";
    pub const OUT_OF_RANGE: &str = "out_of_range";
    pub const UNBOUND: &str = "unbound";
    pub const CATALOG_UNAVAILABLE: &str = "catalog_unavailable";
    pub const CATALOG_PENDING: &str = "catalog_pending";
    pub const UNRESOLVED: &str = "unresolved";
    pub const TAG_DISABLED: &str = "tag_disabled";
    pub const NOT_WRITABLE: &str = "not_writable";
    pub const TYPE_MISMATCH: &str = "type_mismatch";
    /// The server asked the Hub, and the Hub answered without the #1201
    /// write contract (§7.1 9 of the terminal connection design). Only the
    /// server's own `hub_unsupported`: a Hub the server cannot reach is
    /// `hub_unreachable` (PR-R4).
    pub const HUB_UNSUPPORTED: &str = "hub_unsupported";
    /// The server cannot reach the Hub (its `hub_unreachable`, PR-R4): not
    /// sent. The terminal never reads the Hub itself.
    pub const HUB_UNREACHABLE: &str = "hub_unreachable";
    /// The Hub refuses the server's read key (its `hub_key_invalid`).
    pub const HUB_KEY_INVALID: &str = "hub_key_invalid";
    /// The server has no Hub reader: no Hub record applied on the PC that
    /// runs it (its `hub_no_reader`).
    pub const HUB_NO_READER: &str = "hub_no_reader";
    /// Not produced by a write since S9b-5b (the write key is the
    /// server's): kept for the rows recorded before it.
    pub const NO_WRITE_KEY: &str = "no_write_key";
    /// The Hub answered another `hub_id` just before the send than it did
    /// before the catalog (#503 P2: a Hub swapped behind the same address
    /// during the write), so nothing is sent. The server's refusal of a
    /// write checked against another Hub than it writes to has the same
    /// code (`ErrorCode::HubMismatch`).
    pub const HUB_MISMATCH: &str = "hub_mismatch";
    /// The Hub's status names no `hub_id` (a Hub before upstream #1295):
    /// the server could not confirm it writes to the Hub this terminal
    /// checked, so nothing is sent (S9b-5b).
    pub const HUB_UNIDENTIFIED: &str = "hub_unidentified";
    /// The terminal has no way to its server's write (S9b-5b): nothing is
    /// sent, the terminal never writes to the Hub itself.
    pub const SERVER_UNAVAILABLE: &str = "server_unavailable";
    pub const WRITE_STOPPED: &str = "write_stopped";
    pub const KEY_INVALID: &str = "key_invalid";
    pub const TOO_SOON: &str = "too_soon";
    pub const BUSY: &str = "busy";
    /// The write key was registered again or deleted between step 5 and
    /// the send slot (§7). Not produced since S9b-5b (the terminal sends
    /// through its server, which holds the key): kept for the rows
    /// recorded before it.
    pub const KEY_CHANGED: &str = "key_changed";
    pub const RECORD_FAILED: &str = "record_failed";
    pub const INVALID_OPERATOR: &str = "invalid_operator";
    pub const AUTH_CHANGED: &str = "auth_changed";
    pub const PHASE_CHANGED: &str = "phase_changed";
    /// The slot's `write.when` is not met: its condition slot is not
    /// adopted, not Good, unreadable or outside the values (#311 F4a).
    pub const CONDITION_NOT_MET: &str = "condition_not_met";
    /// A batch stopped at an earlier row (`uncertain`・`stopped`, or the
    /// user, permission, phase, Project or write state changed): this row
    /// was not sent (screen-write-entry §6, #312 W4a).
    pub const BATCH_ABORTED: &str = "batch_aborted";
    /// The batch was cancelled before this row: it was not sent.
    pub const BATCH_CANCELLED: &str = "batch_cancelled";
}

/// The default bound of a write and of its catalog fetch (§4 "排他と時間",
/// §11-1). The write client is made with
/// `RestClient::with_request_timeout(.., WRITE_TIMEOUT)`.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// The default minimum interval between two sends of the terminal (§7,
/// §11-10): none. Writes inside a set one are refused with `too_soon`, so an
/// older Hub's rate limit does not trip the write key.
pub const MIN_WRITE_INTERVAL: Duration =
    Duration::from_millis(crate::operation_db::DEFAULT_MIN_INTERVAL_MS as u64);

/// The user name of a write in the development / initial-setup phase (§6).
pub const NOT_LOGGED_IN: &str = "未ログイン";

/// The phase word of a record (and of the view) when the auth DB could not
/// be opened.
pub const PHASE_UNKNOWN: &str = "unknown";

/// Upper bound of `on_behalf_of` (§4-7, the Hub's limit).
pub const MAX_OPERATOR_CHARS: usize = 128;

/// What the host supplies besides auth and the record: the clock and the
/// terminal's mode, read at §4-2 and again at §4-8.
pub trait OperationEnv: Send + Sync + 'static {
    /// A server-issued browser request is independent of the desktop login.
    fn browser(&self) -> Option<&scada_server::BrowserOperator> {
        None
    }
    fn now_ms(&self) -> i64;
    /// Whether the terminal runs in Runtime mode now (§4-2 `not_runtime`).
    fn is_runtime(&self) -> bool;
    /// Whether the applied Project is no longer the one whose
    /// `projectDigest` is `digest` (§4-3 and again at §4-8, so a batch
    /// notices a Project applied between its rows, screen-write-entry §6).
    /// Runtime applies only the Project it read at the start, so by default
    /// it never changes within the process.
    fn project_changed(&self, _digest: &str) -> bool {
        false
    }
}

/// The Hub as this write sees it (§4-4, §4-5, §4.1).
pub struct HubAccess {
    /// The terminal's server, asked for the catalog (§4.1) and the
    /// `write.when` values with the Hub's `hubId` and generation (PR-R4).
    /// The terminal never reads the Hub itself; a terminal without its
    /// server answers with [`NoServer`] (`server_unavailable`).
    pub reader: Arc<dyn HubQuery>,
    /// The catalog revision the terminal's subscription resolved against.
    pub subscribed_revision: Option<u64>,
    /// The terminal's server, which sends the write to the Hub with the
    /// write key it holds (S9b-5b). `None` is `server_unavailable`: the
    /// terminal never writes to the Hub itself.
    pub relay: Option<Arc<dyn WriteRelay>>,
    /// The minimum interval between sends (§7). `None` (the product) is the
    /// terminal setting, read from the log at each check (5 and 6), so a
    /// write not yet checked uses an interval saved while it waited for
    /// the catalog (O2c-4b). `Some` fixes it (tests).
    pub min_interval: Option<Duration>,
    /// The bound of the catalog and status fetches, the write's own for
    /// the write.
    pub timeout: Duration,
}

/// Everything one `operation_write` uses. `auth` is `None` when the host's
/// auth could not be opened (`auth_unavailable`); `project` is the applied
/// Project, `None` when there is none (`project_changed`).
pub struct OperationWrite<'a> {
    pub env: Arc<dyn OperationEnv>,
    pub auth: Option<Arc<AuthHost>>,
    pub log: Arc<OperationLog>,
    pub project: Option<AppliedProject<'a>>,
    pub hub: HubAccess,
}

/// The answer to the screen (§5): the outcome, its reason, what the Project
/// resolved to, the Hub's `audit_id` and the record row. `record_id` is
/// `None` for an `invalid_request` (never recorded, §4) and when the row
/// could not be written; `unrecorded` says the outcome is not (yet) in the
/// record, which the screen shows as 「記録に失敗」.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteResult {
    pub outcome: Outcome,
    pub reason: Option<String>,
    /// The resolved external name, when resolution got that far.
    pub tag: Option<String>,
    /// The resolved value to write (JSON), when resolution got that far.
    pub value: Option<Value>,
    pub audit_id: Option<i64>,
    pub record_id: Option<String>,
    pub unrecorded: bool,
    /// The tag that refused this write (`tagged_out` of the host's check
    /// after step 3, #315 T2): who placed it, when and why, for the dialog
    /// and the batch row. Absent otherwise, also when the server's relay
    /// refused (its answer names the code only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tagged_out: Option<Box<EquipmentTag>>,
    /// Why the tags could not be checked, for a `tag_unknown` of the host's
    /// check (#315 T2b, decision 3a): the server's error code
    /// (`not_registered`, `unknown_terminal`, `tag_unknown`, ...), or
    /// `timeout` when it did not answer in time. Shown after the reason
    /// only; the code stays `tag_unknown` (fail-closed).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag_unknown_cause: Option<String>,
}

/// Who §4-2 admitted, compared again under the transition lock at §4-8.
#[derive(Clone, Debug, PartialEq)]
struct Admitted {
    phase: AuthPhase,
    session: Option<CurrentSession>,
}

/// Run one operation write (§4): check in order, record, send at most once.
pub async fn operation_write(
    context: &OperationWrite<'_>,
    request: &OperationWriteRequest,
) -> WriteResult {
    write_row(context, request, None).await
}

/// A row of a batch as the single write sees it (screen-write-entry §6):
/// the batch's hold of the terminal, who the batch admitted (each row's
/// step 2 must find the same), and the table row the write is for.
struct BatchRow<'b> {
    token: u64,
    admitted: &'b Admitted,
    row: u64,
}

/// [`operation_write`], or one row of [`operation_write_batch`].
async fn write_row(
    context: &OperationWrite<'_>,
    request: &OperationWriteRequest,
    batch: Option<BatchRow<'_>>,
) -> WriteResult {
    // 1. The request's shape: refused without a record.
    if let Err(field) = check_shape(request) {
        eprintln!("operation write: invalid request ({field})");
        return WriteResult {
            outcome: Outcome::Refused,
            reason: Some(reason::INVALID_REQUEST.into()),
            tag: None,
            value: None,
            audit_id: None,
            record_id: None,
            unrecorded: false,
            tagged_out: None,
            tag_unknown_cause: None,
        };
    }
    let mut record = request_record(context, request);
    // 2. Mode, phase and permission; a batch's row must find what the
    // batch admitted.
    let admitted = admit(context, &mut record).await;
    if let Some(batch) = &batch {
        if let Some(code) = batch_change(&admitted, &record, batch.admitted) {
            return refuse(context, &record, code).await;
        }
    }
    let admitted = match admitted {
        Ok(admitted) => admitted,
        Err(code) => return refuse(context, &record, code).await,
    };
    // 3. The applied Project, with the slot's `write.when` read from the
    // Hub after the permission and before the value (#311 F4a).
    let mut known = Known::default();
    let mut condition = None;
    let entry = batch.as_ref().map(|batch| batch.row);
    let resolved = match context.project.as_ref() {
        None => Err(reason::PROJECT_CHANGED),
        Some(_) if context.env.project_changed(&request.project_digest) => {
            Err(reason::PROJECT_CHANGED)
        }
        Some(applied) => match resolve_target_for(applied, request, entry, &mut known) {
            Err(code) => Err(code),
            Ok(target) => {
                condition = target.condition.clone();
                match &condition {
                    Some(when)
                        if met_reading(&*context.hub.reader, context.hub.timeout, when)
                            .await
                            .is_none() =>
                    {
                        Err(reason::CONDITION_NOT_MET)
                    }
                    _ => resolve_value(&target, request, &mut known),
                }
            }
        },
    };
    record.equipment_code = known.equipment_code.clone();
    record.tag = known.tag.clone();
    record.value = record_value(request, known.value);
    let resolved = match resolved {
        Ok(resolved) => resolved,
        Err(code) => return refuse(context, &record, code).await,
    };
    // 3 の後 (#315 T2, equipment-tagout §5): ask the server whether the
    // equipment or its resolved target is tagged out, before the Hub is
    // read. The relay checks again under the write gate (the authoritative
    // check); this one refuses early with the tag for the dialog. Without
    // a way to the server, nothing can be sent: `server_unavailable` here,
    // before the Hub's reasons (the view's order, S9b-5 受入 気づき 1).
    let Some(relay) = context.hub.relay.as_ref() else {
        return refuse(context, &record, reason::SERVER_UNAVAILABLE).await;
    };
    let check = CheckWrite {
        project_id: request.project_id.clone(),
        equipment_id: request.equipment_id.clone(),
        target: resolved.tag.clone(),
    };
    if let Err(refusal) = check_tagout(relay.as_ref(), check, context.hub.timeout).await {
        let mut result = refuse(context, &record, refusal.code).await;
        result.tagged_out = refusal.tag;
        result.tag_unknown_cause = refusal.cause;
        return result;
    }
    // 4. The catalog, asked of the server now (§4.1, PR-R4), with the
    // `hubId` and the generation it was read at. Step 8 asks again after
    // the last read of this write, so the catalog and the conditions are
    // bound to one Hub (#503 P2).
    let checked = match hub_catalog(&*context.hub.reader, context.hub.timeout).await {
        Ok(checked) => checked,
        Err(code) => return refuse(context, &record, code).await,
    };
    // The record names the Hub the server checked here, never the
    // terminal's own connection setting (#517 P2): a shared terminal may
    // have none, or an old one for another Hub. Step 8 sends only to this
    // `hubId` and generation, or not at all.
    record.hub_id = Some(checked.hub_id.clone());
    record.hub_generation = Some(checked.hub_generation);
    // The confirmation's Hub (§7.1 の 7 of the terminal connection
    // design): the server's start, the `hubId` and the generation of the
    // values the confirmation was opened on must be the ones the server
    // answers now, or nothing is sent. Never the ones asked here instead:
    // a confirmation made on an older Hub, generation or start of the
    // server is refused, even with a tag of the same name.
    let Some(bound) = request.hub.as_ref().and_then(HubBinding::bound) else {
        return refuse(context, &record, reason::INVALID_REQUEST).await;
    };
    if !checked_is_bound(
        &checked.instance_id,
        &checked.hub_id,
        checked.hub_generation,
        &bound,
    ) {
        return refuse(context, &record, reason::HUB_MISMATCH).await;
    }
    let value = match check_catalog(
        &checked.catalog,
        context.hub.subscribed_revision,
        &resolved.tag,
        resolved.slot_type,
        resolved.value,
        resolved.fractional,
    ) {
        Ok(value) => value,
        Err(code) => return refuse(context, &record, code).await,
    };
    // 5. The terminal's server and gate.
    let relay = match server_and_gate(&context.hub, &context.log, Interval::Check) {
        Ok(relay) => relay,
        Err(code) => return refuse(context, &record, code).await,
    };
    // 6. The `pending` row; `busy` when another write holds the send slot.
    let id = match context
        .log
        .begin_in(
            &record,
            min_interval(&context.hub, &context.log),
            batch.as_ref().map(|batch| batch.token),
        )
        .await
    {
        Ok(id) => id,
        Err(BeginError::Busy) => return refuse(context, &record, reason::BUSY).await,
        Err(BeginError::Gate(gate)) => return refuse(context, &record, gate_reason(gate)).await,
        Err(BeginError::Record(error)) => {
            eprintln!("operation write: the pending row could not be written: {error:?}");
            return WriteResult {
                outcome: Outcome::Refused,
                reason: Some(reason::RECORD_FAILED.into()),
                value: record.value.get("value").cloned(),
                tag: record.tag,
                audit_id: None,
                record_id: None,
                unrecorded: true,
                tagged_out: None,
                tag_unknown_cause: None,
            };
        }
    };
    // 7–8 in a task of their own (see the module doc).
    let send = Sending {
        id: id.clone(),
        user: record.user.clone(),
        admitted,
        project_id: request.project_id.clone(),
        project_digest: request.project_digest.clone(),
        equipment_id: request.equipment_id.clone(),
        tag: resolved.tag.clone(),
        value,
        relay,
        condition,
        reader: context.hub.reader.clone(),
        hub: bound,
        timeout: context.hub.timeout,
        env: context.env.clone(),
        auth: context.auth.clone(),
        log: context.log.clone(),
    };
    // Supervised in a task of its own too, so a panic of the send task is
    // finished (and the send slot freed) even when the caller stopped
    // waiting.
    let log = context.log.clone();
    let env = context.env.clone();
    let supervised_id = id.clone();
    let supervised = tokio::spawn(async move {
        match tokio::spawn(send.run()).await {
            Ok(done) => done,
            Err(_) => finish_interrupted(&log, &supervised_id, &*env).await,
        }
    });
    let (finish, unrecorded) = match supervised.await {
        Ok(done) => done,
        // Only when the runtime is shutting down: the row reads as
        // unrecorded and the next start makes it `interrupted`.
        Err(_) => (interrupted(&*context.env), true),
    };
    WriteResult {
        outcome: finish.outcome,
        reason: finish.reason,
        value: record.value.get("value").cloned(),
        tag: record.tag,
        audit_id: finish.audit_id,
        record_id: Some(id),
        unrecorded,
        tagged_out: None,
        tag_unknown_cause: None,
    }
}

/// The record of a request before step 2: the request's ids and value.
fn request_record(context: &OperationWrite<'_>, request: &OperationWriteRequest) -> RequestRecord {
    RequestRecord {
        requested_at_ms: context.env.now_ms(),
        user: NOT_LOGGED_IN.into(),
        phase: PHASE_UNKNOWN.into(),
        hub_id: None,
        hub_generation: None,
        project_id: request.project_id.clone(),
        project_digest: request.project_digest.clone(),
        screen_id: request.screen_id.clone(),
        object_id: request.object_id.clone(),
        equipment_id: request.equipment_id.clone(),
        equipment_code: None,
        slot: request.slot_name.clone(),
        tag: None,
        value: record_value(request, None),
    }
}

/// A batch row's step 2 against what the batch admitted (screen-write-entry
/// §6): `None` when the row finds the same user, session, permission and
/// phase; otherwise the change (`phase_changed`, `not_runtime`, else
/// `auth_changed`), which stops the batch.
fn batch_change(
    found: &Result<Admitted, &'static str>,
    record: &RequestRecord,
    fixed: &Admitted,
) -> Option<&'static str> {
    match found {
        Ok(admitted) if admitted == fixed => None,
        Err(code) if *code == reason::NOT_RUNTIME => Some(reason::NOT_RUNTIME),
        Err(code) if *code == reason::AUTH_UNAVAILABLE => Some(reason::AUTH_CHANGED),
        _ if record.phase != fixed.phase.as_str() => Some(reason::PHASE_CHANGED),
        Err(code) if *code == reason::PHASE_UNAVAILABLE => Some(reason::PHASE_CHANGED),
        _ => Some(reason::AUTH_CHANGED),
    }
}

/// Step 2 (§4-2, §6). Fills the record's user and phase as far as known.
async fn admit(
    context: &OperationWrite<'_>,
    record: &mut RequestRecord,
) -> Result<Admitted, &'static str> {
    let admission = admission(&*context.env, context.auth.as_deref()).await;
    if let Some(phase) = admission.phase {
        record.phase = phase.as_str().into();
    }
    if let Some(user) = admission.user {
        record.user = user;
    }
    admission.result
}

/// What step 2 found: the phase (`None` when the auth DB could not be
/// opened), the logged-in user when known, and whether the request may go
/// on. Shared by the write and the view (`operation_view`) so their rules
/// cannot drift.
struct Admission {
    phase: Option<AuthPhase>,
    user: Option<String>,
    result: Result<Admitted, &'static str>,
}

/// The rules of step 2 (§4-2, §6), without a request.
async fn admission(env: &dyn OperationEnv, auth: Option<&AuthHost>) -> Admission {
    let refused = |phase, user, code| Admission {
        phase,
        user,
        result: Err(code),
    };
    let Some(auth) = auth else {
        let code = if env.is_runtime() {
            reason::AUTH_UNAVAILABLE
        } else {
            reason::NOT_RUNTIME
        };
        return refused(None, None, code);
    };
    let phase = auth.phase().await;
    if !env.is_runtime() {
        return refused(Some(phase), None, reason::NOT_RUNTIME);
    }
    if let Some(browser) = env.browser() {
        let user = Some(browser.record_name());
        if !matches!(phase, AuthPhase::Initializing | AuthPhase::Operational) {
            return refused(Some(phase), user, reason::PHASE_UNAVAILABLE);
        }
        if !browser.current() {
            return refused(Some(phase), user, reason::AUTH_CHANGED);
        }
        return Admission {
            phase: Some(phase),
            user,
            result: Ok(Admitted {
                phase,
                session: None,
            }),
        };
    }
    let Ok(session) = auth.auth().current().await else {
        return refused(Some(phase), None, reason::AUTH_UNAVAILABLE);
    };
    match phase {
        AuthPhase::Bootstrapping | AuthPhase::Transitioning => {
            refused(Some(phase), None, reason::PHASE_UNAVAILABLE)
        }
        // §6 (O5): only an account holding `scada.equipment.operate`; no role,
        // Admin included, stands in for it. Not logged in is refused too.
        AuthPhase::Operational => {
            let user = session
                .as_ref()
                .map(|current| current.session.identity().username.clone());
            match operates(auth, session.as_ref()).await {
                Ok(true) => Admission {
                    phase: Some(phase),
                    user,
                    result: Ok(Admitted { phase, session }),
                },
                Ok(false) => refused(Some(phase), user, reason::NOT_AUTHORIZED),
                Err(()) => refused(Some(phase), user, reason::AUTH_UNAVAILABLE),
            }
        }
        // Development / initial setup: no login (§6).
        AuthPhase::Initializing => Admission {
            phase: Some(phase),
            user: None,
            result: Ok(Admitted { phase, session }),
        },
    }
}

/// Whether step 5 checks the minimum interval: the write does; the view
/// does not, since `too_soon` depends on when the next request comes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Interval {
    Check,
    Skip,
}

/// Whether the server's answer (its start, `hubId` and generation) names
/// what the confirmation saw.
fn checked_is_bound(
    instance_id: &scada_server::InstanceId,
    hub_id: &str,
    generation: u64,
    bound: &Bound,
) -> bool {
    *instance_id == bound.instance_id
        && scada_server::same_hub_id(hub_id, &bound.hub_id)
        && generation == bound.generation
}

/// Step 5: the Hub's `hub_id` as the server reads it, the terminal's
/// server and the terminal's gate (§7: the write state, then the minimum
/// interval). The view's. The write key is the server's since S9b-5b:
/// whether it is there (`hub_unavailable`) is the server's answer.
async fn write_client(
    hub: &HubAccess,
    log: &OperationLog,
    interval: Interval,
) -> Result<(Arc<dyn WriteRelay>, String), &'static str> {
    let hub_id = hub_catalog(&*hub.reader, hub.timeout).await?.hub_id;
    Ok((server_and_gate(hub, log, interval)?, hub_id))
}

/// Step 5 without the Hub: the terminal's server and the terminal's gate.
/// The write reads the `hub_id` at step 4 (before the catalog) instead.
fn server_and_gate(
    hub: &HubAccess,
    log: &OperationLog,
    interval: Interval,
) -> Result<Arc<dyn WriteRelay>, &'static str> {
    let found = hub.relay.clone().ok_or(reason::SERVER_UNAVAILABLE)?;
    let min_interval = match interval {
        Interval::Check => min_interval(hub, log),
        Interval::Skip => Duration::ZERO,
    };
    log.gate(min_interval).map_err(gate_reason)?;
    Ok(found)
}

/// The minimum interval at this check: the fixed one, or the terminal
/// setting as the log has it now.
fn min_interval(hub: &HubAccess, log: &OperationLog) -> Duration {
    hub.min_interval.unwrap_or_else(|| log.min_interval())
}

/// The refusal code of a gate (§4-5).
fn gate_reason(gate: Gate) -> &'static str {
    match gate {
        Gate::Stopped => reason::WRITE_STOPPED,
        Gate::KeyInvalid => reason::KEY_INVALID,
        Gate::TooSoon => reason::TOO_SOON,
    }
}

/// The catalog the server reads now (`GET /api/v1/hub/catalog`, PR-R4),
/// within `timeout`. The server answers only for a Hub that lists the #1201
/// write contract and names its `hub_id` (§11-8, S9b-5b); otherwise its
/// code is the refusal ([`query_reason`]). No answer in time is the
/// server's (`server_unavailable`): it bounds its own Hub reads.
async fn hub_catalog(reader: &dyn HubQuery, timeout: Duration) -> Result<HubCatalog, &'static str> {
    match tokio::time::timeout(timeout, reader.catalog()).await {
        Ok(Ok(catalog)) => Ok(catalog),
        Ok(Err(error)) => Err(query_reason(&error)),
        Err(_) => Err(reason::SERVER_UNAVAILABLE),
    }
}

/// The server's reading of `tags` (`POST /api/v1/hub/read`), within
/// `timeout`, as [`hub_catalog`].
async fn hub_reading(
    reader: &dyn HubQuery,
    timeout: Duration,
    tags: Vec<String>,
) -> Result<HubRead, &'static str> {
    match tokio::time::timeout(timeout, reader.read(tags)).await {
        Ok(Ok(reading)) => Ok(reading),
        Ok(Err(error)) => Err(query_reason(&error)),
        Err(_) => Err(reason::SERVER_UNAVAILABLE),
    }
}

/// The reading of `when` through the server, when the condition is met
/// in it. A reading that fails is not met (fail closed, #311 F4a).
async fn met_reading(
    reader: &dyn HubQuery,
    timeout: Duration,
    when: &Condition,
) -> Option<HubRead> {
    let tags = condition_tags(&[when]);
    if tags.is_empty() {
        return None;
    }
    let reading = hub_reading(reader, timeout, tags).await.ok()?;
    condition_met(&reading, when).then_some(reading)
}

/// Why the host's tag-out check refused: `tagged_out` with the tag, or
/// `tag_unknown` with the cause (#315 T2b 3a, display only).
#[derive(Debug)]
pub(crate) struct TagRefusal {
    pub code: &'static str,
    pub tag: Option<Box<EquipmentTag>>,
    pub cause: Option<String>,
}

/// The cause of a `tag_unknown` that did not answer in time.
pub const TAG_CHECK_TIMEOUT: &str = "timeout";

/// The host's tag-out check after step 3 (#315 T2): `tagged_out` with the
/// tag, or `tag_unknown` when the server cannot answer (unreachable, any
/// error, or no answer within `timeout`). Fail-closed: only `clear` lets
/// the write go on. The view asks the same before the confirmation
/// (#315 T2b).
pub(crate) async fn check_tagout(
    relay: &dyn WriteRelay,
    check: CheckWrite,
    timeout: Duration,
) -> Result<(), TagRefusal> {
    match tokio::time::timeout(timeout, relay.check(check)).await {
        Ok(Ok(WriteCheck::Clear)) => Ok(()),
        Ok(Ok(WriteCheck::TaggedOut { tag })) => Err(TagRefusal {
            code: reason::TAGGED_OUT,
            tag: Some(tag),
            cause: None,
        }),
        Ok(Err(error)) => {
            eprintln!(
                "operation write: the tags could not be checked ({}): {}",
                error.code.as_str(),
                error.message
            );
            Err(TagRefusal {
                code: reason::TAG_UNKNOWN,
                tag: None,
                cause: Some(error.code.as_str().to_owned()),
            })
        }
        Err(_) => {
            eprintln!("operation write: the tag check did not answer in time");
            Err(TagRefusal {
                code: reason::TAG_UNKNOWN,
                tag: None,
                cause: Some(TAG_CHECK_TIMEOUT.to_owned()),
            })
        }
    }
}

/// Record a refusal of steps 2–5 (§4).
async fn refuse(context: &OperationWrite<'_>, record: &RequestRecord, code: &str) -> WriteResult {
    let finished_at_ms = context.env.now_ms();
    let (record_id, unrecorded) = match context.log.refuse(record, code, finished_at_ms).await {
        Ok(id) => (Some(id), false),
        Err(error) => {
            eprintln!("operation write: the refusal could not be written: {error:?}");
            (None, true)
        }
    };
    WriteResult {
        outcome: Outcome::Refused,
        reason: Some(code.into()),
        tag: record.tag.clone(),
        value: record.value.get("value").cloned(),
        audit_id: None,
        record_id,
        unrecorded,
        tagged_out: None,
        tag_unknown_cause: None,
    }
}

/// The record's `value` (§9): the value to write once resolved, with the
/// button's index or the typed text.
fn record_value(request: &OperationWriteRequest, value: Option<WriteValue>) -> Value {
    let mut record = match (request.button_index, &request.input) {
        (Some(index), _) => json!({ "button": index }),
        (None, Some(text)) => json!({ "input": text }),
        (None, None) => json!({}),
    };
    if let Some(value) = value {
        record["value"] = value.to_json();
    }
    record
}

/// Whether `on_behalf_of` can carry the user name (§4-7).
fn valid_operator(user: &str) -> bool {
    let chars = user.chars().count();
    chars > 0 && chars <= MAX_OPERATOR_CHARS && !user.chars().any(char::is_control)
}

/// Steps 7–8 and the outcome of one write whose `pending` row is written.
struct Sending {
    id: String,
    user: String,
    admitted: Admitted,
    project_id: String,
    /// The `projectDigest` the request was confirmed against, checked again
    /// under the lock (§4-8).
    project_digest: String,
    equipment_id: String,
    tag: String,
    value: RequestedValue,
    /// The terminal's server, which sends it to the Hub (S9b-5b).
    relay: Arc<dyn WriteRelay>,
    /// The slot's `write.when`, read again before step 8's lock.
    condition: Option<Condition>,
    reader: Arc<dyn HubQuery>,
    /// The confirmation's server start, `hubId` and generation, which the
    /// server's catalog named at step 4; step 8's last read must name the
    /// same, and the server sends nothing to another (S9b-5b, §7.1 の 7,
    /// `hub_mismatch`).
    hub: Bound,
    timeout: Duration,
    env: Arc<dyn OperationEnv>,
    auth: Option<Arc<AuthHost>>,
    log: Arc<OperationLog>,
}

impl Sending {
    /// The finish of the row and whether it could not be written.
    async fn run(self) -> (Finish, bool) {
        // 7. The operator claim; the record keeps the name as it is.
        if !valid_operator(&self.user) {
            return self
                .finish(refused(reason::INVALID_OPERATOR, &*self.env))
                .await;
        }
        // 8. The condition read again just before the lock (a Hub read is
        // never made under it), so one that changed while the catalog and
        // the record were awaited is not written past (#311 F4a).
        // The server's answer names its Hub and generation; without a
        // condition, the catalog is asked again for them.
        let last = match &self.condition {
            Some(when) => match met_reading(&*self.reader, self.timeout, when).await {
                Some(reading) => (reading.instance_id, reading.hub_id, reading.hub_generation),
                None => {
                    return self
                        .finish(refused(reason::CONDITION_NOT_MET, &*self.env))
                        .await
                }
            },
            None => match hub_catalog(&*self.reader, self.timeout).await {
                Ok(catalog) => (catalog.instance_id, catalog.hub_id, catalog.hub_generation),
                Err(code) => return self.finish(refused(code, &*self.env)).await,
            },
        };
        // The same Hub and generation as at step 4, or nothing is sent
        // (#503 P2): a Hub swapped behind the same address, or one the
        // server lost and met again, answered part of the checks;
        // `hub_mismatch`, fail closed.
        if !checked_is_bound(&last.0, &last.1, last.2, &self.hub) {
            return self.finish(refused(reason::HUB_MISMATCH, &*self.env)).await;
        }
        // Re-check under the transition lock and start the send (§4-8).
        let finish = match self.auth.as_deref() {
            None => refused(reason::AUTH_CHANGED, &*self.env),
            Some(auth) => match relay::relay_value(&self.value) {
                None => refused(reason::INVALID_REQUEST, &*self.env),
                Some(value) => {
                    let request = WriteRequest {
                        project_id: self.project_id.clone(),
                        project_digest: self.project_digest.clone(),
                        equipment_id: self.equipment_id.clone(),
                        target: self.tag.clone(),
                        value,
                        correlation_id: self.id.clone(),
                        user: self.user.clone(),
                        instance_id: self.hub.instance_id,
                        hub_id: self.hub.hub_id.clone(),
                        hub_generation: self.hub.generation,
                    };
                    let handle =
                        self.admitted
                            .session
                            .as_ref()
                            .and_then(|user| match &user.session {
                                crate::auth::DesktopSession::Shared(session) => session.handle(),
                                _ => None,
                            });
                    let (env, admitted, digest) =
                        (&*self.env, &self.admitted, self.project_digest.as_str());
                    let start: relay::StartSend<'_> = Box::pin(async move {
                        let gate = auth.gate().await;
                        recheck(gate.phase(), auth, env, admitted, digest).await?;
                        Ok(Box::new(gate) as relay::StartGuard<'_>)
                    });
                    // In operation, the relay decides when the lock is
                    // released: a shared terminal's client holds it until
                    // the request was handed to the connection, after its
                    // server's identity was checked (design
                    // `tagout-operator-identity.md` §4 2), so a logout or a
                    // revoked permission never lets an older login's write
                    // start. Before operation (no login), the send starts
                    // in a task of its own under the lock as before (the
                    // row is `pending` already, log-before-write).
                    let answer = if self.admitted.phase == AuthPhase::Operational {
                        self.relay.write_started(request, handle, start).await
                    } else {
                        relay::started_in_task(&*self.relay, request, handle, start).await
                    };
                    match answer {
                        Err(code) => refused(code, &*self.env),
                        Ok(result) => relay::finish_of_relay(&result, self.env.now_ms()),
                    }
                }
            },
        };
        self.finish(finish).await
    }

    async fn finish(&self, finish: Finish) -> (Finish, bool) {
        match self.log.complete(&self.id, finish.clone()).await {
            Ok(()) => (finish, false),
            Err(error) => {
                eprintln!("operation write: the outcome could not be written: {error:?}");
                (finish, true)
            }
        }
    }
}

fn interrupted(env: &dyn OperationEnv) -> Finish {
    Finish {
        outcome: Outcome::Uncertain,
        reason: Some(INTERRUPTED.into()),
        audit_id: None,
        finished_at_ms: env.now_ms(),
    }
}

/// The send task panicked, before or after the send started: whether the
/// write reached the Hub is unknown, so the row is finished `uncertain`
/// (`interrupted`) and the send slot freed. Never re-sent. When the outcome
/// cannot be written, the log keeps it as unrecorded (`complete`). A row the
/// task had already finished (`InvalidRow`) keeps its recorded outcome.
async fn finish_interrupted(
    log: &OperationLog,
    id: &str,
    env: &dyn OperationEnv,
) -> (Finish, bool) {
    let finish = interrupted(env);
    match log.complete(id, finish.clone()).await {
        Ok(()) | Err(OperationDbError::InvalidRow) => (finish, false),
        Err(error) => {
            eprintln!("operation write: the outcome could not be written: {error:?}");
            (finish, true)
        }
    }
}

fn refused(code: &str, env: &dyn OperationEnv) -> Finish {
    Finish {
        outcome: Outcome::Refused,
        reason: Some(code.into()),
        audit_id: None,
        finished_at_ms: env.now_ms(),
    }
}

/// §4-8: the state under the lock against what step 2 admitted. A phase
/// change is `phase_changed`; another user, session generation or role (or
/// an auth DB that no longer answers) is `auth_changed`. A terminal that
/// left Runtime mode is refused with step 2's `not_runtime`, and a Project
/// applied since the confirmation with `project_changed`.
async fn recheck(
    phase: AuthPhase,
    auth: &AuthHost,
    env: &dyn OperationEnv,
    admitted: &Admitted,
    project_digest: &str,
) -> Result<(), &'static str> {
    if phase != admitted.phase {
        return Err(reason::PHASE_CHANGED);
    }
    if !env.is_runtime() {
        return Err(reason::NOT_RUNTIME);
    }
    if env.project_changed(project_digest) {
        return Err(reason::PROJECT_CHANGED);
    }
    if let Some(browser) = env.browser() {
        // The server also checks the live account under the write gate.
        return browser.current().then_some(()).ok_or(reason::AUTH_CHANGED);
    }
    match auth.auth().current().await {
        Ok(session) if session == admitted.session => {}
        _ => return Err(reason::AUTH_CHANGED),
    }
    // O5: a permission revoked since step 2 ends the session's right to
    // write without changing the session, so it is read again here.
    if phase == AuthPhase::Operational {
        match operates(auth, admitted.session.as_ref()).await {
            Ok(true) => {}
            _ => return Err(reason::AUTH_CHANGED),
        }
    }
    Ok(())
}

/// Whether `session` may write in the operational phase (§6, O5): an
/// account of a named role holding `scada.equipment.operate`, the rule the
/// tags share ([`crate::auth::HostAuth::may_operate`]). `Err` when the auth
/// DB did not answer.
async fn operates(auth: &AuthHost, session: Option<&CurrentSession>) -> Result<bool, ()> {
    let Some(current) = session else {
        return Ok(false);
    };
    auth.auth()
        .may_operate(&current.session)
        .await
        .map_err(|_| ())
}
