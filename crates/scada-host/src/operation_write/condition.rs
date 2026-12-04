//! `write.when` of the operation write (instrument-faceplate §2, #311 F4a):
//! a slot may be written only while another slot of the same equipment type
//! reads Good with one of the listed values. The host reads that slot's tag
//! again from the Hub (`GET /api/v1/values` with the read key) right after
//! step 2 and again just before step 8's lock, so a condition that changed
//! after the faceplate showed it is never written past. Anything that is not
//! a Good value in the list — the slot unadopted, the Hub not answering, a
//! value it cannot read — is `condition_not_met` (fail closed). A value of
//! a simulated source (`simulation`, `derived_simulation`) does not meet
//! the condition of a write to a real tag: the condition stands for the
//! plant's state, which a simulated value is not (owner review of #453).
//! The Editor's simulated writes (TS `operation-simulation.ts`) never reach
//! here and keep using their simulated values.
use std::time::Duration;

use banto_tagclient::{
    CatalogSnapshot, CollectionMode, RestClient, ValueEntry, ValueQuality, ValueSource,
    ValuesSnapshot,
};
use serde_json::Value;

/// A slot's `write.when`, resolved against the applied Project.
#[derive(Clone, Debug, PartialEq)]
pub struct Condition {
    /// The condition slot's external name; `None` when the equipment does not
    /// adopt (bind) it.
    pub tag: Option<String>,
    pub values: ConditionValues,
    /// The written slot's own external name, to tell a write to a real tag
    /// from one to a simulated tag; `None` when it is not adopted.
    pub target: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ConditionValues {
    /// A state slot: its integer word must be one of these.
    State(Vec<f64>),
    /// A bool slot: its value must be this.
    Bool(bool),
    /// A `when` this host cannot read (never in a checked Project).
    Unreadable,
}

/// The `write.when` of `slot` on `equipment`, or `None` when it has none.
pub fn condition_of(kind: &Value, equipment: &Value, slot: &Value) -> Option<Condition> {
    let when = slot["write"].get("when").filter(|when| when.is_object())?;
    let name = when["slot"].as_str().unwrap_or_default();
    let target = kind["slots"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|other| other["name"] == name && name != slot["name"]);
    let values = when["values"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let values = match target.and_then(|target| target["type"].as_str()) {
        Some("state") if !values.is_empty() => values
            .iter()
            .map(|value| value.as_f64().filter(|n| n.fract() == 0.0))
            .collect::<Option<Vec<_>>>()
            .map_or(ConditionValues::Unreadable, ConditionValues::State),
        Some("bool") => match values {
            [Value::Bool(value)] => ConditionValues::Bool(*value),
            _ => ConditionValues::Unreadable,
        },
        _ => ConditionValues::Unreadable,
    };
    let bound = |slot_name: &Value| {
        equipment["bindings"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|binding| &binding["slotName"] == slot_name)
            .and_then(|binding| binding["externalName"].as_str())
            .map(str::to_owned)
    };
    let tag = target.and_then(|_| bound(&Value::from(name)));
    Some(Condition {
        tag,
        values,
        target: bound(&slot["name"]),
    })
}

/// Whether the condition's value may stand for the plant's state of this
/// write: a value of a simulated source meets only the condition of a write
/// to a tag the catalog marks as simulated (`effective_simulation`). A
/// target the catalog does not list is taken as real (fail closed).
pub fn source_allowed(
    condition: &Condition,
    catalog: &CatalogSnapshot,
    entry: Option<&ValueEntry>,
) -> bool {
    let simulated_value = entry.is_some_and(|entry| {
        matches!(
            entry.value_source,
            ValueSource::Simulation | ValueSource::DerivedSimulation
        )
    });
    if !simulated_value {
        return true;
    }
    condition.target.as_deref().is_some_and(|target| {
        catalog
            .tags
            .iter()
            .any(|row| row.external_name == target && row.effective_simulation)
    })
}

/// Whether the value read for the condition's tag meets it. Read as the
/// Runtime's subscription reads a slot (scada-runtime `projection`): Good,
/// finite, a bool slot's word 0 or 1, and a source it knows.
pub fn condition_holds(condition: &Condition, entry: Option<&ValueEntry>) -> bool {
    let Some(entry) = entry else {
        return false;
    };
    if entry.q != ValueQuality::Good
        || matches!(&entry.value_source, ValueSource::Unknown(raw) if raw != "push")
    {
        return false;
    }
    let Some(value) = entry.v.filter(|value| value.is_finite()) else {
        return false;
    };
    match &condition.values {
        ConditionValues::State(values) => values.contains(&value),
        ConditionValues::Bool(expected) => match value {
            0.0 => !*expected,
            1.0 => *expected,
            _ => false,
        },
        ConditionValues::Unreadable => false,
    }
}

/// Whether the Hub's catalog lets the condition's tag be read as its slot,
/// as the Runtime's subscription does (scada-runtime `projection`): the tag
/// is in the catalog, enabled, and of a type the slot reads (`bit` for a
/// bool slot, a numeric type for a state slot). Otherwise the slot is
/// unreadable and the condition is not met, whatever value the Hub gives.
pub fn condition_tag_readable(condition: &Condition, catalog: &CatalogSnapshot) -> bool {
    let Some(tag) = condition.tag.as_deref() else {
        return false;
    };
    let Some(row) = catalog.tags.iter().find(|row| row.external_name == tag) else {
        return false;
    };
    if !row.enabled {
        return false;
    }
    match condition.values {
        ConditionValues::Bool(_) => row.data_type == "bit",
        ConditionValues::State(_) => matches!(
            row.data_type.as_str(),
            "i16" | "u16" | "i32" | "u32" | "f32" | "i64" | "u64" | "f64"
        ),
        ConditionValues::Unreadable => false,
    }
}

/// Whether the values were read against this catalog, as the Runtime's
/// subscription requires (scada-runtime `SnapshotIndex::new`): the same
/// revision, run and a known, equal collection mode. A Hub that reloaded or
/// restarted collection between the two reads is not trusted.
pub fn snapshot_matches(catalog: &CatalogSnapshot, snapshot: &ValuesSnapshot) -> bool {
    !matches!(catalog.collection_mode, CollectionMode::Unknown(_))
        && snapshot.revision == catalog.revision
        && snapshot.run_id == catalog.run_id
        && snapshot.collection_mode == catalog.collection_mode
}

/// Read the condition's tag from the Hub within `timeout` and check it.
/// No client, no tag, no answer, a catalog row it cannot be read through or
/// no row for the tag is not met.
pub async fn condition_met(
    client: Option<&RestClient>,
    timeout: Duration,
    condition: &Condition,
) -> bool {
    let (Some(client), Some(tag)) = (client, condition.tag.as_deref()) else {
        return false;
    };
    if condition.values == ConditionValues::Unreadable {
        return false;
    }
    let tags = [tag];
    let read = async { tokio::join!(client.fetch_catalog(), client.fetch_values(&tags)) };
    match tokio::time::timeout(timeout, read).await {
        Ok((Ok(catalog), Ok(snapshot))) => {
            let entry = snapshot.values.iter().find(|entry| entry.tag == tag);
            snapshot_matches(&catalog, &snapshot)
                && condition_tag_readable(condition, &catalog)
                && source_allowed(condition, &catalog, entry)
                && condition_holds(condition, entry)
        }
        _ => false,
    }
}

/// [`condition_met`] for several conditions with one read of the Hub (the
/// faceplate's view). The answer is in the order of `conditions`.
pub async fn conditions_met(
    client: Option<&RestClient>,
    timeout: Duration,
    conditions: &[&Condition],
) -> Vec<bool> {
    let mut tags: Vec<&str> = conditions
        .iter()
        .filter(|condition| condition.values != ConditionValues::Unreadable)
        .filter_map(|condition| condition.tag.as_deref())
        .collect();
    tags.sort_unstable();
    tags.dedup();
    let read = match client {
        Some(client) if !tags.is_empty() => {
            let read = async { tokio::join!(client.fetch_catalog(), client.fetch_values(&tags)) };
            match tokio::time::timeout(timeout, read).await {
                Ok((Ok(catalog), Ok(snapshot))) if snapshot_matches(&catalog, &snapshot) => {
                    Some((catalog, snapshot))
                }
                _ => None,
            }
        }
        _ => None,
    };
    conditions
        .iter()
        .map(|condition| {
            let Some((catalog, snapshot)) = read.as_ref() else {
                return false;
            };
            let entry = condition
                .tag
                .as_deref()
                .and_then(|tag| snapshot.values.iter().find(|entry| entry.tag == tag));
            condition_tag_readable(condition, catalog)
                && source_allowed(condition, catalog, entry)
                && condition_holds(condition, entry)
        })
        .collect()
}
