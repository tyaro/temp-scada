//! What makes `doneId` mean what it says (S10b E2a, batch-done-id design §2):
//! the PLC compares its own number with it, so the server alone writes it, and
//! nothing the server writes is where the PLC keeps its number.
//!
//! Checked when applied, when a batch is kept and before its number is told:
//! the Hub's tags may be changed in between, which its generation does not
//! say. A change between the last look and the write is not seen.

use std::collections::{BTreeMap, BTreeSet};

use banto_tagclient::CatalogTag;
use serde::{Deserialize, Serialize};

use super::batch_db::BatchTargets;
use super::definition::{Action, Automation, Definition, Source};

/// The reason of a batch whose number cannot be told, or is not: the Hub has
/// its tags elsewhere than when applied.
pub const BATCH_TAG_MOVED: &str = "batch_tag_moved";

/// Where the Hub has a tag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagPlace {
    pub connection: String,
    pub address: String,
    pub data_type: String,
}

/// Where the tags of the handshake and of the PLC's number were when applied,
/// by name.
pub type TagPlaces = BTreeMap<String, TagPlace>;

fn find<'a>(catalog: &'a [CatalogTag], name: &str) -> Option<&'a CatalogTag> {
    catalog.iter().find(|tag| tag.external_name == name)
}

fn place(catalog: &[CatalogTag], name: &str) -> Option<TagPlace> {
    let tag = find(catalog, name)?;
    Some(TagPlace {
        connection: tag.connection.clone(),
        address: tag.address.clone(),
        data_type: tag.data_type.clone(),
    })
}

/// The tags an automation names. Nothing else of it is one, such as its name.
fn tags(automation: &Automation) -> Vec<String> {
    let trigger = automation.trigger.tag().map(str::to_owned);
    let mut out: Vec<String> = trigger.into_iter().collect();
    if let Some(handshake) = automation.handshake_tags() {
        out.extend(handshake.all().map(str::to_owned));
    }
    match &automation.action {
        Action::Write { target, value } => {
            out.push(target.clone());
            if let Source::Tag(tag) = value {
                out.push(tag.clone());
            }
        }
        Action::ShowScreen {} => {}
        Action::BatchRecord {
            batch_id, values, ..
        } => {
            out.push(batch_id.clone());
            out.extend(values.iter().map(|column| column.tag.clone()));
        }
    }
    out
}

/// Refuses a `doneId` the Hub does not write, or at the address of another tag
/// of the definition. Addresses that only overlap are not seen.
fn apart(name: &str, automations: &[Automation], catalog: &[CatalogTag]) -> Result<(), String> {
    let done_id = find(catalog, name);
    let done_id = done_id.ok_or_else(|| format!("カタログにタグがありません: {name}"))?;
    if !done_id.writable {
        return Err(format!(
            "済んだ番号（doneId）のタグ {name} は、Hub で書込みを許可していません"
        ));
    }
    let used: BTreeSet<String> = automations.iter().flat_map(tags).collect();
    let same = used.iter().find(|other| {
        *other != name
            && find(catalog, other).is_some_and(|other| {
                !other.address.is_empty()
                    && other.connection == done_id.connection
                    && other.address == done_id.address
            })
    });
    match same {
        Some(other) => Err(format!(
            "済んだ番号（doneId）のタグ {name} は、{other} と同じ番地です"
        )),
        None => Ok(()),
    }
}

/// `None` if the Hub does not have one of them.
fn places(automation: &Automation, catalog: &[CatalogTag]) -> Option<TagPlaces> {
    let handshake = automation.handshake_tags()?;
    let Action::BatchRecord { batch_id, .. } = &automation.action else {
        return None;
    };
    let names = handshake.all().chain([batch_id.as_str()]);
    names
        .map(|name| Some((name.to_owned(), place(catalog, name)?)))
        .collect()
}

/// Checks each `doneId` of a definition to apply, and fixes where it is.
pub(super) fn fix(
    targets: &mut BatchTargets,
    automations: &[Automation],
    catalog: &[CatalogTag],
) -> Result<(), String> {
    for automation in automations {
        let Some(done_id) = automation.handshake_tags().and_then(|tags| tags.done_id) else {
            continue;
        };
        apart(&done_id, automations, catalog)?;
        if let Some(target) = targets.get_mut(&automation.id) {
            target.places = places(automation, catalog);
        }
    }
    Ok(())
}

impl Definition {
    /// Whether the Hub has the tags of this automation now where its number was
    /// to be told when applied; true without a `doneId`.
    pub(super) fn done_id_stays(&self, automation: &str, catalog: &[CatalogTag]) -> bool {
        let Some(automation) = self.find(automation) else {
            return false;
        };
        let Some(done_id) = automation.handshake_tags().and_then(|tags| tags.done_id) else {
            return true;
        };
        let target = self.batch_targets.get(&automation.id);
        let applied = target.and_then(|target| target.places.as_ref());
        applied.is_some()
            && applied == places(automation, catalog).as_ref()
            && apart(&done_id, &self.automations, catalog).is_ok()
    }

    /// Whether the Hub has these signals of an automation with `doneId` where
    /// they were when applied; true without one.
    pub(super) fn signals_stay(
        &self,
        automation: &str,
        signals: &[&str],
        catalog: &[CatalogTag],
    ) -> bool {
        let Some(automation) = self.find(automation) else {
            return false;
        };
        if !(automation.handshake_tags()).is_some_and(|tags| tags.done_id.is_some()) {
            return true;
        }
        let target = self.batch_targets.get(&automation.id);
        let applied = target.and_then(|target| target.places.as_ref());
        signals.iter().all(|signal| {
            let applied = applied.and_then(|places| places.get(*signal));
            applied.is_some() && applied == place(catalog, signal).as_ref()
        })
    }
}
