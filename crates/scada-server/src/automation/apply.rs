//! The apply of the automations' definition (S10b A2-1, server-automation
//! design §4.2, §4.9 の予約, §4 の 13).
//!
//! In order: the Project's check (schema and `scada_model::automations`,
//! A1) → the Hub's catalog and the tags' types → the DB Commands of the batch
//! records (§4.5) → the reservations of the
//! open executions → the ledger, with the next revision. Nothing is stored
//! unless every step passes. The ledger's lock is held from the
//! reservations' check to the store, so no execution opens in between.
//!
//! The entry is the server host's Tauri command only (A3), checked there
//! with `as_admin` (server-settings-permission design §3); there is no
//! HTTP route. The host names the user who applied, kept in the ledger.

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::sync::Arc;

use banto_tagclient::CatalogTag;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::batch_db::{self, BatchRecorder, BatchTargets};
use super::definition::Definition;
use super::engine::on_hub;
use super::ledger::{NewDefinition, OpenExecution};
use crate::api::{HubLink, HubLinkState};
use crate::core::Shared;
use crate::error::{ErrorCode, ServerError};
use crate::relay::same_hub_id;

/// The longest user name and Project digest the ledger keeps.
pub const MAX_APPLY_FIELD_CHARS: usize = 256;

/// An apply that was stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationsApplied {
    pub revision: u64,
    pub hub_id: String,
    /// A1's warnings: a write target that is a trigger.
    pub warnings: Vec<AutomationApplyWarning>,
    /// The open executions left (§4.9), for the apply screen (A3).
    pub open_executions: Vec<OpenExecution>,
}

/// `scada_model::automations::AutomationWarning` on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationApplyWarning {
    pub automation_id: String,
    pub tag: String,
    pub triggered_automation_id: String,
}

/// The role a tag has in the new definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TagRole {
    Request,
    Done,
    Ng,
    ErrorCode,
    DoneId,
    WriteTarget,
}

/// One use of a reserved tag by the new definition (§4.9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReservedTag {
    pub tag: String,
    /// The automation of the new definition that uses it, and how.
    pub automation_id: String,
    pub role: TagRole,
    /// The open execution that reserves it.
    pub execution: OpenExecution,
}

/// Why an apply was refused; nothing was stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AutomationApplyError {
    /// The request or the Project is not valid (schema, A1's check, the
    /// user name or the digest), or a batch record does not go with its DB
    /// Command. The message is told to the user.
    Invalid { message: String },
    /// A tag is not in the Hub's catalog or not of its type (A1's
    /// `validate_types`).
    Types { message: String, hub_id: String },
    /// The Hub's catalog could not be read (`hub_unreachable`,
    /// `hub_no_reader`, …): the types are not checked without it.
    Hub { error: ServerError },
    /// Tags the open executions reserve.
    Reserved { tags: Vec<ReservedTag> },
    /// Another definition was applied while this one was prepared;
    /// `revision` is the one in effect.
    Superseded { revision: u64 },
    /// The Hub is not the one the definition was checked (or confirmed)
    /// for; `hub_id` is the one connected now, absent without one.
    #[serde(rename_all = "camelCase")]
    HubChanged {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hub_id: Option<String>,
    },
    /// The ledger could not store it (`record_failed`, `server_stopped`).
    Ledger { error: ServerError },
}

impl fmt::Display for AutomationApplyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid { message } => write!(f, "invalid: {message}"),
            Self::Types { message, hub_id } => write!(f, "types ({hub_id}): {message}"),
            Self::Hub { error } => write!(f, "hub: {error}"),
            Self::Reserved { tags } => {
                let names: Vec<&str> = tags.iter().map(|t| t.tag.as_str()).collect();
                write!(f, "reserved: {}", names.join(", "))
            }
            Self::Superseded { revision } => {
                write!(f, "superseded: revision {revision} was applied meanwhile")
            }
            Self::HubChanged { hub_id } => {
                let now = hub_id.as_deref().unwrap_or("none");
                write!(f, "hub changed: {now} is connected now")
            }
            Self::Ledger { error } => write!(f, "ledger: {error}"),
        }
    }
}

impl std::error::Error for AutomationApplyError {}

/// Automations checked against the Hub's catalog and not stored yet
/// ([`prepare`]).
#[derive(Debug)]
pub struct PreparedAutomations {
    /// The revision in effect before the Hub was asked.
    before: u64,
    project_id: String,
    project_digest: String,
    hub_id: String,
    automations: Value,
    batch_targets: BatchTargets,
    recorder: Option<CheckedWith>,
    warnings: Vec<AutomationApplyWarning>,
}

/// What the DB Commands of `batch_targets` were read with.
struct CheckedWith(Arc<dyn BatchRecorder>);

impl fmt::Debug for CheckedWith {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CheckedWith({})", self.0.hub_id())
    }
}

impl PreparedAutomations {
    /// The revision these replace (0: none): [`store`] refuses them when it
    /// is not the one in effect any more.
    pub fn replaces(&self) -> u64 {
        self.before
    }

    /// Refuses them unless they were checked against the Hub the user
    /// confirmed: another Hub may have tags of the same names and types.
    pub fn confirm_hub(&self, confirmed: &str) -> Result<(), AutomationApplyError> {
        if same_hub_id(&self.hub_id, confirmed) {
            return Ok(());
        }
        Err(AutomationApplyError::HubChanged {
            hub_id: Some(self.hub_id.clone()),
        })
    }
}

/// See the module: [`prepare`], then [`store`].
pub(crate) async fn apply(
    shared: &Shared,
    project_json: &str,
    project_digest: &str,
    applied_by: &str,
) -> Result<AutomationsApplied, AutomationApplyError> {
    field("applied_by", applied_by).map_err(|message| AutomationApplyError::Invalid { message })?;
    let prepared = prepare(shared, project_json, project_digest).await?;
    store(shared, prepared, applied_by)
}

/// The part that waits for the Hub. `project_json` is the whole Project (its
/// screens are needed by A1's check); its `automations` are stored.
pub(crate) async fn prepare(
    shared: &Shared,
    project_json: &str,
    project_digest: &str,
) -> Result<PreparedAutomations, AutomationApplyError> {
    let invalid = |message: String| AutomationApplyError::Invalid { message };
    field("project_digest", project_digest).map_err(invalid)?;
    // A ledger that cannot be used (or a stopped core) does not ask the Hub.
    let before = shared
        .automation
        .lock()
        .revision()
        .map_err(|error| AutomationApplyError::Ledger { error })?;
    let project = scada_model::Project::from_json(project_json).map_err(invalid)?;
    let value = project.as_value();
    // Without a recorder (no key of the Hub's DB Commands) nothing here
    // can store a batch: such a definition is refused whole, even when that
    // automation is off, so that no server answers a request without
    // recording it.
    let batch = scada_model::automations::first_batch_record(value);
    let recorder = shared.automation.recorder();
    if let Some(name) = batch.filter(|_| recorder.is_none()) {
        return Err(invalid(format!(
            "バッチ記録の処理「{name}」を適用するには、先に DB 操作専用キーを登録してください"
        )));
    }
    let automations = value
        .get("automations")
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));

    let catalog = shared
        .hub_catalog()
        .await
        .map_err(|error| AutomationApplyError::Hub { error })?;
    let types: HashMap<String, String> = catalog
        .catalog
        .tags
        .iter()
        .map(|tag| (tag.external_name.clone(), tag.data_type.clone()))
        .collect();
    scada_model::automations::validate_types(value, &types).map_err(|message| {
        AutomationApplyError::Types {
            message,
            hub_id: catalog.hub_id.clone(),
        }
    })?;
    done_ids_are_apart(&automations, &catalog.catalog.tags).map_err(invalid)?;
    let batch_targets = match &recorder {
        Some(recorder) => {
            let read = Definition::read(&automations).map_err(|error| invalid(error.message))?;
            batch_db::targets(&**recorder, &catalog.hub_id, &read, &types)
                .await
                .map_err(invalid)?
        }
        None => BatchTargets::new(),
    };
    let warnings = scada_model::automations::warnings(value)
        .into_iter()
        .map(|w| AutomationApplyWarning {
            automation_id: w.automation_id,
            tag: w.tag,
            triggered_automation_id: w.triggered_automation_id,
        })
        .collect();
    Ok(PreparedAutomations {
        before,
        project_id: project.id().to_owned(),
        project_digest: project_digest.to_owned(),
        hub_id: catalog.hub_id,
        automations,
        recorder: recorder
            .filter(|_| !batch_targets.is_empty())
            .map(CheckedWith),
        batch_targets,
        warnings,
    })
}

/// What the PLC compares its number with must be written by the server alone:
/// a `doneId` the Hub does not write, or at the address of another tag of the
/// definition, is refused. Addresses that only overlap are not seen here.
fn done_ids_are_apart(automations: &Value, catalog: &[CatalogTag]) -> Result<(), String> {
    let of = |name: &str| catalog.iter().find(|tag| tag.external_name == name);
    let automations = automations.as_array().map(Vec::as_slice).unwrap_or(&[]);
    for automation in automations {
        let Some(name) = automation["handshake"]["doneId"].as_str() else {
            continue;
        };
        let Some(done_id) = of(name) else { continue };
        if !done_id.writable {
            return Err(format!(
                "済んだ番号（doneId）のタグ {name} は、Hub で書込みを許可していません"
            ));
        }
        let mut used = BTreeSet::new();
        automations.iter().for_each(|a| texts(a, &mut used));
        let same = used
            .into_iter()
            .filter(|other| *other != name)
            .find(|other| {
                of(other).is_some_and(|other| {
                    !other.address.is_empty()
                        && other.connection == done_id.connection
                        && other.address == done_id.address
                })
            });
        if let Some(other) = same {
            return Err(format!(
                "済んだ番号（doneId）のタグ {name} は、{other} と同じ番地です"
            ));
        }
    }
    Ok(())
}

/// Every text of a definition: its tags are among them.
fn texts<'a>(value: &'a Value, out: &mut BTreeSet<&'a str>) {
    match value {
        Value::String(text) => drop(out.insert(text)),
        Value::Array(items) => items.iter().for_each(|item| texts(item, out)),
        Value::Object(items) => items.values().for_each(|item| texts(item, out)),
        _ => {}
    }
}

/// The reservations and the ledger, without a wait. Refused when another
/// definition was applied since [`prepare`] began: an answer of the Hub that
/// comes late does not put an older definition back. Refused too when the
/// Hub connected now is not the one it was checked against.
pub(crate) fn store(
    shared: &Shared,
    prepared: PreparedAutomations,
    applied_by: &str,
) -> Result<AutomationsApplied, AutomationApplyError> {
    field("applied_by", applied_by).map_err(|message| AutomationApplyError::Invalid { message })?;
    let PreparedAutomations {
        before: prepared_at,
        project_id,
        project_digest,
        hub_id,
        automations,
        batch_targets,
        recorder,
        warnings,
    } = prepared;
    let ledger_error = |error| AutomationApplyError::Ledger { error };
    let link = shared.hub_side().link();
    if !on_hub(&link, &hub_id) {
        return Err(AutomationApplyError::HubChanged {
            hub_id: connected_hub(link),
        });
    }
    let mut ledger = shared.automation.lock();
    let revision = ledger.revision().map_err(ledger_error)?;
    if revision != prepared_at {
        return Err(AutomationApplyError::Superseded { revision });
    }
    let open = ledger.open_executions().map_err(ledger_error)?;
    let reserved = reservations(&automations, &open);
    if !reserved.is_empty() {
        return Err(AutomationApplyError::Reserved { tags: reserved });
    }
    // 新しく足した・有効にした処理は、要求の 0 を一度見てから受ける（§4.2）。
    // 前の定義が読めないときは、すべて新しいものとして扱う。
    let before = ledger.current().map_err(ledger_error)?;
    let before = before.and_then(|applied| Definition::of(applied).ok());
    let zero_first =
        Definition::zero_first(before.as_ref(), &automations, &hub_id).map_err(|error| {
            AutomationApplyError::Invalid {
                message: error.message,
            }
        })?;
    let definition = NewDefinition {
        applied_by,
        hub_id: &hub_id,
        project_id: &project_id,
        project_digest: &project_digest,
        automations: &automations,
        batch_targets: &batch_targets,
        zero_first: &zero_first,
    };
    // The key may be deleted or another one since the DB Commands were read,
    // and is not while the definition is stored.
    let stored = match &recorder {
        Some(CheckedWith(recorder)) => shared
            .automation
            .while_recording_with(recorder, || ledger.append_definition(&definition))
            .ok_or_else(|| AutomationApplyError::Invalid {
                message: "確かめている間に DB 操作専用キーが変わりました".into(),
            })?,
        None => ledger.append_definition(&definition),
    };
    let revision = stored.map_err(ledger_error)?;
    shared
        .automation
        .see_off_first(&zero_first, crate::values::published(shared));
    // 錠を持ったまま知らせる。並んだ適用で、古い revision が後から知らされて
    // 台帳の版より前に戻らないため（知らせる順を書いた順にそろえる）。
    shared.automation.applied(revision);
    drop(ledger);
    Ok(AutomationsApplied {
        revision,
        hub_id,
        warnings,
        open_executions: open,
    })
}

/// The Hub connected now.
pub(super) fn connected_hub(link: HubLink) -> Option<String> {
    link.hub_id
        .filter(|_| link.state == HubLinkState::Connected)
}

pub(super) fn field(name: &str, value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("{name} is empty"));
    }
    if value.chars().count() > MAX_APPLY_FIELD_CHARS {
        return Err(format!(
            "{name} is longer than {MAX_APPLY_FIELD_CHARS} characters"
        ));
    }
    Ok(())
}

/// The tags of the new definition that open executions reserve (§4.9):
/// used as a request, `done`, `ng`, `errorCode`, `doneId` or write target. An
/// automation whose handshake is the execution's own (the same request,
/// `done`, `ng`, `errorCode` and `doneId`) does not break the reservation: the
/// execution is closed with the same tags the new definition then uses.
/// In the order of the definition, then of the executions.
pub(crate) fn reservations(automations: &Value, open: &[OpenExecution]) -> Vec<ReservedTag> {
    let mut out = Vec::new();
    for automation in automations.as_array().map(Vec::as_slice).unwrap_or(&[]) {
        let id = automation["id"].as_str().unwrap_or_default();
        let uses = uses(automation);
        for execution in open {
            if same_handshake(automation, execution) {
                continue;
            }
            for (role, tag, only_request) in &uses {
                let hit = if *only_request {
                    execution.tags.request == *tag
                } else {
                    execution.tags.all().any(|reserved| reserved == *tag)
                };
                if hit {
                    out.push(ReservedTag {
                        tag: (*tag).to_owned(),
                        automation_id: id.to_owned(),
                        role: *role,
                        execution: execution.clone(),
                    });
                }
            }
        }
    }
    out
}

/// The request, `done`, `ng`, `errorCode`, `doneId` and write target of an
/// automation, those present. The third field is true for the trigger tag
/// of an automation without a handshake: it only reads the tag, so it
/// conflicts with an execution's request (A1 keeps a handshake's request
/// to one automation) but not with its other tags.
fn uses(automation: &Value) -> Vec<(TagRole, &str, bool)> {
    let mut out = Vec::new();
    let handshake = automation.get("handshake");
    if let Some(trigger) = automation["trigger"]["tag"].as_str() {
        out.push((TagRole::Request, trigger, handshake.is_none()));
    }
    if let Some(handshake) = handshake {
        for (role, key) in [
            (TagRole::Done, "done"),
            (TagRole::Ng, "ng"),
            (TagRole::ErrorCode, "errorCode"),
            (TagRole::DoneId, "doneId"),
        ] {
            if let Some(tag) = handshake[key].as_str() {
                out.push((role, tag, false));
            }
        }
    }
    let action = &automation["action"];
    if action["kind"] == "write" {
        if let Some(target) = action["target"].as_str() {
            out.push((TagRole::WriteTarget, target, false));
        }
    }
    out
}

fn same_handshake(automation: &Value, execution: &OpenExecution) -> bool {
    let Some(handshake) = automation.get("handshake") else {
        return false;
    };
    let tags = &execution.tags;
    automation["trigger"]["tag"].as_str() == Some(tags.request.as_str())
        && handshake["done"].as_str() == Some(tags.done.as_str())
        && handshake["ng"].as_str() == tags.ng.as_deref()
        && handshake["errorCode"].as_str() == tags.error_code.as_deref()
        && handshake["doneId"].as_str() == tags.done_id.as_deref()
}

/// The code a refusal maps to, for a host that answers one code.
impl AutomationApplyError {
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::Invalid { .. }
            | Self::Types { .. }
            | Self::Reserved { .. }
            | Self::Superseded { .. }
            | Self::HubChanged { .. } => ErrorCode::InvalidRequest,
            Self::Hub { error } | Self::Ledger { error } => error.code,
        }
    }
}

#[cfg(test)]
#[path = "apply_tests.rs"]
mod tests;
