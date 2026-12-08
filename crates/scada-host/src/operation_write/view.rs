//! The operation rows of one equipment as the faceplate shows them
//! (operation stage-3 design §8, §9; O3a): the slots that can be written,
//! the last request of each from the record, and why a write would be
//! refused now. Read-only: nothing is recorded, and neither the transition
//! lock nor the send slot is taken.
//!
//! `blocked` is a dry run of the parts of steps 2 and 5 (§4) that do not
//! depend on a request, by the same functions the write uses
//! ([`admission`], [`write_client`]), plus the record and the send slot. A
//! request can still be refused for its own reasons (steps 1, 3, 4), and
//! for `too_soon`, which depends on when it comes (§7).
//!
//! Each row also says whether its `write.when` is met now (#311 F4a), read
//! from the Hub as the write reads it, so the faceplate can show which rows
//! the condition stops.
//!
//! Before the confirmation, it also asks the server whether the equipment
//! or a slot's bound target is tagged out (#315 T2b, equipment-tagout §5
//! 「3 の後」, the same check as the write's): a tagged slot is
//! `tagged_out` with the tag, and a server that cannot answer makes the
//! whole view `tag_unknown` with its cause. The write checks again; this
//! only shows the reason before the dialog opens.
use std::sync::Arc;

use scada_server::{CheckWrite, EquipmentTag};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::condition::{condition_of, condition_tags, conditions_met, Condition};
use super::{
    admission, check_tagout, hub_reading, reason, write_client, AppliedProject, HubAccess,
    Interval, OperationEnv,
};
use super::{MAX_ID_CHARS, PHASE_UNKNOWN};
use crate::auth_phase::AuthHost;
use crate::operation_db::{OperationLog, Outcome, RecordState, StoredRow};

/// The `operation_view` request: the equipment the faceplate shows. The
/// Project is the host's applied one, never the webview's.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OperationViewRequest {
    pub equipment_id: String,
}

/// What one view reads. `log` is `None` when the record could not be opened
/// (`record_failed`); `hub` is built as for the write.
pub struct ViewContext<'a> {
    pub env: Arc<dyn OperationEnv>,
    pub auth: Option<Arc<AuthHost>>,
    pub log: Option<Arc<OperationLog>>,
    pub project: Option<AppliedProject<'a>>,
    pub hub: HubAccess,
}

/// The answer of `operation_view`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationView {
    /// The applied Project; `None` when there is none.
    pub project_id: Option<String>,
    pub project_digest: Option<String>,
    /// The §4 code a write would be refused with now, before its own checks.
    pub blocked: Option<&'static str>,
    /// The phase word a record would carry (`unknown` without the auth DB).
    pub phase: String,
    pub slots: Vec<SlotView>,
    /// Why the tags could not be checked when `blocked` is `tag_unknown`
    /// (#315 T2b 3a, display only; see `WriteResult::tag_unknown_cause`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag_unknown_cause: Option<String>,
}

/// One slot with `write`, in the equipment type's slot order.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SlotView {
    pub slot: String,
    /// The slot's last request (§8); `None` when there is none or the record
    /// could not be read.
    pub latest: Option<LatestRow>,
    /// `condition_not_met` when the slot's `write.when` is not met now;
    /// `None` when it is, when the slot has none, and while the whole view
    /// is `blocked` (the Hub is then not asked). `tagged_out` when the
    /// equipment or the slot's target is tagged out (#315 T2b), before the
    /// condition.
    pub blocked: Option<&'static str>,
    /// The tag of a `tagged_out` slot: who placed it, when and why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tagged_out: Option<Box<EquipmentTag>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LatestState {
    Finished,
    /// Sent by this process now (§9).
    Sending,
    /// The send ended but its outcome is not in the record (§8).
    Unrecorded,
}

/// The last request of a slot. `outcome`, `reason`, `finished_at_ms` and
/// `audit_id` come from the finish: absent while `sending`, and for an
/// `unrecorded` row whose outcome this process no longer has. `value` is
/// the resolved value (the record's `value.value`), as in the write's answer.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LatestRow {
    pub id: String,
    pub state: LatestState,
    pub outcome: Option<Outcome>,
    pub reason: Option<String>,
    pub requested_at_ms: i64,
    pub finished_at_ms: Option<i64>,
    pub tag: Option<String>,
    pub value: Option<Value>,
    pub audit_id: Option<i64>,
}

impl LatestRow {
    pub fn new(row: StoredRow, state: RecordState) -> Self {
        let (state, finish) = match state {
            RecordState::Finished(finish) => (LatestState::Finished, Some(finish)),
            RecordState::Sending => (LatestState::Sending, None),
            RecordState::Unrecorded { finish } => (LatestState::Unrecorded, finish),
        };
        Self {
            id: row.id,
            state,
            outcome: finish.as_ref().map(|finish| finish.outcome),
            reason: finish.as_ref().and_then(|finish| finish.reason.clone()),
            requested_at_ms: row.request.requested_at_ms,
            finished_at_ms: finish.as_ref().map(|finish| finish.finished_at_ms),
            tag: row.request.tag,
            value: row.request.value.get("value").cloned(),
            audit_id: finish.and_then(|finish| finish.audit_id),
        }
    }
}

/// Read the operation rows of `request.equipment_id`. `Err` (a §4 code) is
/// a malformed id (`invalid_request`) or an equipment the applied Project
/// does not have (`unknown_equipment`); neither is recorded.
pub async fn operation_view(
    context: &ViewContext<'_>,
    request: &OperationViewRequest,
) -> Result<OperationView, &'static str> {
    let chars = request.equipment_id.chars().count();
    if chars == 0 || chars > MAX_ID_CHARS {
        return Err(reason::INVALID_REQUEST);
    }
    let slots = match &context.project {
        Some(applied) => write_slots(applied, &request.equipment_id)?,
        None => Vec::new(),
    };
    let admission = admission(&*context.env, context.auth.as_deref()).await;
    let phase = admission
        .phase
        .map_or(PHASE_UNKNOWN, |phase| phase.as_str())
        .to_owned();
    // The order of the write: the record (checked by the caller before
    // step 2), step 2, step 3's applied Project, the tag check after step
    // 3, then step 4's Hub and step 5, step 6's slot. The writes go
    // through the server, so the server's reasons (no way to it, its tag
    // check: unreachable, waiting for the reconciliation) come before the
    // Hub's (S9b-5 受入 気づき 1). The Hub is asked through the server
    // (PR-R4), only when nothing before refuses.
    let mut blocked = match &context.log {
        None => Some(reason::RECORD_FAILED),
        Some(_) => admission
            .result
            .err()
            .or(context.project.is_none().then_some(reason::PROJECT_CHANGED))
            .or(context
                .hub
                .relay
                .is_none()
                .then_some(reason::SERVER_UNAVAILABLE)),
    };
    // 3 の後 (#315 T2b): the tag check of the write, per bound target,
    // before the Hub is read for its contract and the conditions.
    let mut tags: Vec<Option<Box<EquipmentTag>>> = vec![None; slots.len()];
    let mut tag_unknown_cause = None;
    if let (None, Some(relay), Some(applied)) = (
        blocked,
        context.hub.relay.as_ref(),
        context.project.as_ref(),
    ) {
        let mut asked: Vec<(&str, Option<Box<EquipmentTag>>)> = Vec::new();
        for (index, slot) in slots.iter().enumerate() {
            let Some(target) = slot.target.as_deref() else {
                continue;
            };
            if let Some((_, tag)) = asked.iter().find(|(name, _)| *name == target) {
                tags[index] = tag.clone();
                continue;
            }
            let check = CheckWrite {
                project_id: applied.id.to_owned(),
                equipment_id: request.equipment_id.clone(),
                target: target.to_owned(),
            };
            match check_tagout(relay.as_ref(), check, context.hub.timeout).await {
                Ok(()) => asked.push((target, None)),
                Err(refusal) if refusal.code == reason::TAGGED_OUT => {
                    tags[index] = refusal.tag.clone();
                    asked.push((target, refusal.tag));
                }
                Err(refusal) => {
                    blocked = Some(refusal.code);
                    tag_unknown_cause = refusal.cause;
                    tags.iter_mut().for_each(|tag| *tag = None);
                    break;
                }
            }
        }
    }
    // Step 4's contract and `hub_id`, step 5's gate and the send slot.
    if let (None, Some(log)) = (blocked, &context.log) {
        blocked = write_client(&context.hub, log, Interval::Skip)
            .await
            .err()
            .or(log.is_sending().then_some(reason::BUSY));
    }
    let conditions: Vec<&Condition> = slots
        .iter()
        .zip(&tags)
        .filter(|(_, tag)| tag.is_none())
        .filter_map(|(slot, _)| slot.when.as_ref())
        .collect();
    let names = condition_tags(&conditions);
    let mut met = if blocked.is_none() && !conditions.is_empty() {
        let reading = if names.is_empty() {
            None
        } else {
            hub_reading(&*context.hub.reader, context.hub.timeout, names)
                .await
                .ok()
        };
        conditions_met(reading.as_ref(), &conditions)
    } else {
        Vec::new()
    }
    .into_iter();
    let mut views = Vec::with_capacity(slots.len());
    let mut unreadable = false;
    for (
        WriteSlot {
            name: slot, when, ..
        },
        tagged_out,
    ) in slots.into_iter().zip(tags)
    {
        let slot_blocked = match when {
            _ if tagged_out.is_some() => Some(reason::TAGGED_OUT),
            Some(_) if blocked.is_none() => {
                (!met.next().unwrap_or(false)).then_some(reason::CONDITION_NOT_MET)
            }
            _ => None,
        };
        let latest = match (&context.log, &context.project) {
            (Some(log), Some(applied)) if !unreadable => {
                match log.latest(applied.id, &request.equipment_id, &slot).await {
                    Ok(found) => found.map(|(row, state)| LatestRow::new(row, state)),
                    Err(error) => {
                        eprintln!("operation view: the record could not be read: {error:?}");
                        unreadable = true;
                        None
                    }
                }
            }
            _ => None,
        };
        views.push(SlotView {
            slot,
            latest,
            blocked: slot_blocked,
            tagged_out,
        });
    }
    // A record read only in part is not shown: `latest: null` must mean
    // "no request" or "the record cannot be read" (with `record_failed`),
    // never a mix of the two.
    if unreadable {
        blocked = Some(reason::RECORD_FAILED);
        for view in &mut views {
            view.latest = None;
        }
    }
    Ok(OperationView {
        project_id: context.project.map(|applied| applied.id.to_owned()),
        project_digest: context.project.map(|applied| applied.digest.to_owned()),
        blocked,
        phase,
        slots: views,
        tag_unknown_cause,
    })
}

/// A slot with `write`: its name, its `write.when` and the external name
/// it is bound to (`None` without a binding: it cannot be written, and the
/// write refuses it `unbound` before the tag check).
struct WriteSlot {
    name: String,
    when: Option<Condition>,
    target: Option<String>,
}

/// The equipment type's slots with `write` (§3), in order, with their
/// `write.when` and bound target.
fn write_slots(
    applied: &AppliedProject<'_>,
    equipment_id: &str,
) -> Result<Vec<WriteSlot>, &'static str> {
    let doc = applied.project.as_value();
    let equipment = items(&doc["equipment"])
        .find(|item| item["id"] == equipment_id)
        .ok_or(reason::UNKNOWN_EQUIPMENT)?;
    Ok(items(&doc["equipmentTypes"])
        .find(|kind| kind["id"] == equipment["typeId"])
        .into_iter()
        .flat_map(|kind| items(&kind["slots"]).map(move |slot| (kind, slot)))
        .filter(|(_, slot)| slot.get("write").is_some_and(Value::is_object))
        .filter_map(|(kind, slot)| {
            let name = slot["name"].as_str()?.to_owned();
            let target = items(&equipment["bindings"])
                .find(|binding| binding["slotName"] == slot["name"])
                .and_then(|binding| binding["externalName"].as_str())
                .filter(|target| !target.trim().is_empty())
                .map(str::to_owned);
            Some(WriteSlot {
                when: condition_of(kind, equipment, slot),
                name,
                target,
            })
        })
        .collect())
}

fn items(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}
