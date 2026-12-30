//! Trying a batch record of a saved Project before it is applied (S10b B4-2,
//! server-automation design §4.5): its DB Command is compared with its
//! columns and tags, and its tags are read in the groups a request would
//! read them in. Nothing is written to the PLC, recorded in the database or
//! stored in the ledger.
//!
//! Unlike a request's reads (`engine.rs`) the request bit may be off, and a
//! group the Hub refuses does not keep the others from being tried: which
//! tags one request to the PLC can read is only known by asking the Hub.

use std::collections::HashMap;

use banto_tagclient::{ErrorKind, ReadValue};
use serde::Serialize;
use serde_json::{json, Value};

use super::apply::AutomationApplyError;
use super::batch::{self, BatchPlan, HUB_SETTINGS_CHANGED};
use super::batch_db::{self, BatchTarget};
use super::definition::{Action, Definition, Trigger};
use super::engine::SOURCE_NOT_GOOD;
use crate::core::Shared;
use crate::hub_read::{self, GroupsFailed};
use crate::relay::{same_hub_id, WriteValue};

/// What came of trying one batch record.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchTrial {
    pub hub_id: String,
    pub database: BatchComparison,
    pub read: BatchTrialRead,
}

/// The DB Command as it is now, beside the definition.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum BatchComparison {
    Fits {
        contract_version: String,
        /// Whether a batch whose result is not known is sent again by itself.
        resend: bool,
        record_name: String,
    },
    /// Told to the user as they are.
    Differs { problems: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum BatchTrialRead {
    /// The Hub answered for every group.
    Read {
        groups: Vec<BatchTrialGroup>,
        batch_id: BatchTrialValue,
        /// In the definition's order.
        values: Vec<BatchTrialValue>,
    },
    /// Nothing can be said of the groups; the reason is one of a run's.
    Failed { reason: String },
}

/// The tags read with one request, the request bit and the identity first.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BatchTrialGroup {
    pub tags: Vec<String>,
    /// Why the Hub did not read them so (one of a run's reasons).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// What a tag was read as.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BatchTrialValue {
    pub tag: String,
    /// `None` when no group with it was read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    /// Whether the column holds this value; `None` without a DB Command that
    /// fits or a value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fits: Option<bool>,
}

/// `automation_id` is of a batch record in `project_json`.
pub(crate) async fn try_batch(
    shared: &Shared,
    project_json: &str,
    automation_id: &str,
) -> Result<BatchTrial, AutomationApplyError> {
    let invalid = |message: String| AutomationApplyError::Invalid { message };
    shared
        .running()
        .map_err(|error| AutomationApplyError::Hub { error })?;
    let project = scada_model::Project::from_json(project_json).map_err(invalid)?;
    let rows = project.as_value()["automations"].as_array();
    let row = rows.and_then(|rows| rows.iter().find(|row| row["id"] == automation_id));
    // The other automations do not matter here.
    let only =
        json!([row.ok_or_else(|| invalid("この処理は保存した Project にありません".into()))?]);
    let automation = Definition::read(&only)
        .map_err(|error| invalid(error.message))?
        .remove(0);
    let (
        Action::BatchRecord {
            batch_id, values, ..
        },
        Trigger::RisingEdge { tag: request },
    ) = (&automation.action, &automation.trigger)
    else {
        return Err(invalid("この処理はバッチ記録ではありません".into()));
    };

    let catalog = shared
        .hub_catalog()
        .await
        .map_err(|error| AutomationApplyError::Hub { error })?;
    let hub_id = catalog.hub_id;
    let types: HashMap<String, String> = catalog
        .catalog
        .tags
        .into_iter()
        .map(|tag| (tag.external_name, tag.data_type))
        .collect();
    let checked = scada_model::automations::validate_types(&json!({ "automations": only }), &types);
    checked.map_err(|message| AutomationApplyError::Types {
        message,
        hub_id: hub_id.clone(),
    })?;
    let recorder = shared.automation.recorder();
    let target = match &recorder {
        Some(recorder) => batch_db::compare(&**recorder, &hub_id, &automation, &types).await,
        None => Err(vec!["DB 操作専用キーが登録されていません".into()]),
    };

    let plan = BatchPlan::new(request, batch_id, values);
    let mut problems = Vec::with_capacity(plan.groups().len());
    let read = hub_read::read_each_group(shared, plan.groups(), |read| match read {
        Ok(_) => {
            problems.push(None);
            Ok(())
        }
        Err(kind) if batch::is_of_the_tags(kind) => {
            problems.push(Some(kind.as_str().to_owned()));
            Ok(())
        }
        Err(kind) => Err(GroupsFailed::Group(kind)),
    })
    .await;
    let read = match read {
        Ok(read) if !same_hub_id(&read.hub_id, &hub_id) => {
            return Err(AutomationApplyError::HubChanged {
                hub_id: Some(read.hub_id),
            })
        }
        // The types above are of a moment before.
        Ok(read) if plan.tags().any(|tag| read.types.get(tag) != types.get(tag)) => {
            Err(HUB_SETTINGS_CHANGED.to_owned())
        }
        Ok(read) => Ok(read.values),
        Err(failed) => Err(batch::read_reason(failed)),
    };
    let read = match read.and_then(|read| tried(&plan, read).ok_or(SOURCE_NOT_GOOD.to_owned())) {
        Ok(read) => {
            let value = |tag: &str, fits: Option<bool>| BatchTrialValue {
                tag: tag.to_owned(),
                value: read.get(tag).map(|value| match value {
                    WriteValue::Bool(v) => json!(v),
                    WriteValue::Num(v) => json!(v),
                    WriteValue::Text(v) => json!(v),
                }),
                fits,
            };
            let target = target.as_ref().ok();
            let id_fits = |target: &BatchTarget| Some(target.takes_id(read.get(batch_id)?));
            let fits = |at: usize, tag: &str| {
                let target: &BatchTarget = target?;
                Some(target.takes(at, read.get(tag)?))
            };
            BatchTrialRead::Read {
                groups: plan
                    .groups()
                    .iter()
                    .zip(problems)
                    .map(|(tags, problem)| BatchTrialGroup {
                        tags: tags.clone(),
                        problem,
                    })
                    .collect(),
                batch_id: value(batch_id, target.and_then(id_fits)),
                values: values
                    .iter()
                    .enumerate()
                    .map(|(at, column)| value(&column.tag, fits(at, &column.tag)))
                    .collect(),
            }
        }
        Err(reason) => BatchTrialRead::Failed { reason },
    };
    Ok(BatchTrial {
        hub_id,
        database: match target {
            Ok(target) => BatchComparison::Fits {
                contract_version: target.contract_version,
                resend: target.resend,
                record_name: target.record_name,
            },
            Err(problems) => BatchComparison::Differs { problems },
        },
        read,
    })
}

/// The values by tag, of the groups that were read; `None` when an answer is
/// not of its group.
fn tried(
    plan: &BatchPlan,
    read: Vec<Result<Vec<ReadValue>, ErrorKind>>,
) -> Option<HashMap<String, WriteValue>> {
    let mut values = HashMap::new();
    for (tags, read) in plan.groups().iter().zip(read) {
        let Ok(read) = read else { continue };
        if read.len() != tags.len() {
            return None;
        }
        for (tag, value) in tags.iter().zip(read) {
            let value = batch::written(&value)?;
            values.entry(tag.clone()).or_insert(value);
        }
    }
    Some(values)
}
