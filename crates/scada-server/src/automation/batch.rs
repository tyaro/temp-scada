//! What a batch record is read as and hands on (S10b B2, server-automation
//! design §4.5).
//!
//! The Hub reads at most [`MAX_READ_TOGETHER`] tags with one request to the
//! PLC, so the tags are read in groups. Every group has the request bit and
//! the batch's identity too: the record is made only when the request was on
//! and the identity the same in all of them. That the values of one batch
//! stand still while the request is on is the PLC's promise.
//!
//! [`BatchRecorder`] is where the record goes. The product sets none until
//! stage B3, and without one the apply refuses the definition.

use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::pin::Pin;

use banto_tagclient::{ErrorKind, ReadValue};
use serde::{Deserialize, Serialize};

use super::definition::BatchColumn;
use super::engine::SOURCE_NOT_GOOD;
use crate::error::ErrorCode;
use crate::hub_read::GroupsFailed;
use crate::relay::WriteValue;

/// The most tags the Hub reads with one request (`read_tags_now`).
pub(crate) const MAX_READ_TOGETHER: usize = 64;

/// The largest integer the Hub's double-precision numbers hold exactly.
const MAX_EXACT: f64 = 9_007_199_254_740_991.0;

/// The reason of a batch whose identity was not the same in every group.
pub const BATCH_ID_CHANGED: &str = "batch_id_changed";
/// The reason of a batch whose identity is not an exact integer nor a text.
pub const BATCH_ID_NOT_EXACT: &str = "batch_id_not_exact";
/// The reason of a batch during whose reads the Hub's settings changed.
pub const HUB_SETTINGS_CHANGED: &str = "hub_settings_changed";

/// Which batch a record is of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum BatchId {
    Int(i64),
    Text(String),
}

/// One value of a record: the measurement's name in the DB Command.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchValue {
    pub column: String,
    pub value: WriteValue,
}

/// One record, stored in the ledger before it is handed to the
/// [`BatchRecorder`].
#[derive(Debug, Clone, PartialEq)]
pub struct BatchEntry {
    /// The run, also the correlation id.
    pub run_id: String,
    /// The Hub it was read from, and its generation: it is recorded through
    /// no other.
    pub hub_id: String,
    pub hub_generation: u64,
    /// The name of the DB Command.
    pub command: String,
    pub batch_id: BatchId,
    pub triggered_at_ms: u64,
    /// In the definition's order.
    pub values: Vec<BatchValue>,
}

/// The answer to one record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchAnswer {
    Recorded,
    /// Certainly not recorded.
    NotRecorded {
        reason: String,
    },
    /// Not known, also when no answer came.
    Unknown {
        reason: String,
    },
}

pub type BatchFuture = Pin<Box<dyn Future<Output = BatchAnswer> + Send + 'static>>;

/// Records a batch, once per call and without trying again. It answers
/// within a bounded time. The request and the Hub were checked just before
/// the call: one that waits before it sends must send to that same Hub.
pub trait BatchRecorder: Send + Sync + 'static {
    fn record(&self, entry: BatchEntry) -> BatchFuture;
}

/// What a record is read from.
pub(super) struct BatchPlan<'a> {
    request: &'a str,
    batch_id: &'a str,
    columns: &'a [BatchColumn],
    groups: Vec<Vec<String>>,
}

impl<'a> BatchPlan<'a> {
    pub(super) fn new(request: &'a str, batch_id: &'a str, columns: &'a [BatchColumn]) -> Self {
        // The Hub refuses a tag named twice; two columns may have the same.
        let mut seen = BTreeSet::from([request, batch_id]);
        let rest: Vec<&str> = columns
            .iter()
            .map(|column| column.tag.as_str())
            .filter(|tag| seen.insert(tag))
            .collect();
        let group = |tags: &[&str]| {
            let every = [request, batch_id];
            every
                .iter()
                .chain(tags)
                .map(|tag| tag.to_string())
                .collect()
        };
        let groups = if rest.is_empty() {
            vec![group(&[])]
        } else {
            rest.chunks(MAX_READ_TOGETHER - 2).map(group).collect()
        };
        Self {
            request,
            batch_id,
            columns,
            groups,
        }
    }

    /// Whether a group just read says that the PLC took its request back.
    pub(super) fn is_off(read: &[ReadValue]) -> bool {
        read.first() == Some(&ReadValue::Bool(false))
    }

    /// The request is the first of each.
    pub(super) fn groups(&self) -> &[Vec<String>] {
        &self.groups
    }

    /// The identity and the values, from what each group was read as, in the
    /// order of [`BatchPlan::groups`].
    pub(super) fn take(
        &self,
        read: &[Vec<ReadValue>],
    ) -> Result<(BatchId, Vec<BatchValue>), &'static str> {
        let mut values: HashMap<&str, &ReadValue> = HashMap::new();
        let mut id = None;
        if read.len() != self.groups.len() {
            return Err(SOURCE_NOT_GOOD);
        }
        for (tags, read) in self.groups.iter().zip(read) {
            if read.len() != tags.len() {
                return Err(SOURCE_NOT_GOOD);
            }
            let group: HashMap<&str, &ReadValue> =
                tags.iter().map(String::as_str).zip(read).collect();
            if group[self.request] != &ReadValue::Bool(true) {
                return Err(SOURCE_NOT_GOOD);
            }
            let now = exact_id(group[self.batch_id]).ok_or(BATCH_ID_NOT_EXACT)?;
            if id.get_or_insert_with(|| now.clone()) != &now {
                return Err(BATCH_ID_CHANGED);
            }
            values.extend(group);
        }
        let columns = self.columns.iter().map(|column| {
            let value = match values.get(column.tag.as_str())? {
                ReadValue::Bool(v) => WriteValue::Bool(*v),
                ReadValue::Num(v) => WriteValue::Num(*v),
                ReadValue::Text(v) => WriteValue::Text(v.clone()),
                _ => return None,
            };
            Some(BatchValue {
                column: column.column.clone(),
                value,
            })
        });
        let columns: Option<Vec<BatchValue>> = columns.collect();
        id.zip(columns).ok_or(SOURCE_NOT_GOOD)
    }
}

fn exact_id(value: &ReadValue) -> Option<BatchId> {
    match value {
        ReadValue::Num(v) if v.fract() == 0.0 && v.abs() <= MAX_EXACT => {
            Some(BatchId::Int(*v as i64))
        }
        ReadValue::Text(v) => Some(BatchId::Text(v.clone())),
        _ => None,
    }
}

/// The reason in the run's record of groups that were not read.
pub(super) fn read_reason(failed: GroupsFailed) -> String {
    match failed {
        GroupsFailed::Hub(error) => error.code.as_str().to_owned(),
        GroupsFailed::SettingsChanged | GroupsFailed::Group(ErrorKind::ReadTargetChanged) => {
            HUB_SETTINGS_CHANGED.to_owned()
        }
        GroupsFailed::Stopped => ErrorCode::RequestWithdrawn.as_str().to_owned(),
        GroupsFailed::Group(kind) if is_of_the_tags(kind) => kind.as_str().to_owned(),
        GroupsFailed::Group(_) => ErrorCode::HubUnreachable.as_str().to_owned(),
    }
}

/// Whether the Hub answered that these tags cannot be read (so).
fn is_of_the_tags(kind: ErrorKind) -> bool {
    TAG_KINDS.contains(&kind)
}

const TAG_KINDS: [ErrorKind; 7] = [
    ErrorKind::InvalidTagSelection,
    ErrorKind::ReadNotFound,
    ErrorKind::ReadForbidden,
    ErrorKind::ReadNotSupported,
    ErrorKind::ReadUnavailable,
    ErrorKind::ReadFailed,
    ErrorKind::ReadNotOneRequest,
];

/// Whether the reason says that the tags' values could not be used.
pub(super) fn is_of_the_values(reason: &str) -> bool {
    [BATCH_ID_CHANGED, BATCH_ID_NOT_EXACT].contains(&reason)
        || TAG_KINDS.iter().any(|kind| kind.as_str() == reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn columns(tags: &[&str]) -> Vec<BatchColumn> {
        let column = |(i, tag): (usize, &&str)| BatchColumn {
            column: format!("c{i}"),
            tag: tag.to_string(),
        };
        tags.iter().enumerate().map(column).collect()
    }

    fn read(plan: &BatchPlan, value: impl Fn(usize, &str) -> ReadValue) -> Vec<Vec<ReadValue>> {
        let group = |(i, tags): (usize, &Vec<String>)| tags.iter().map(|t| value(i, t)).collect();
        plan.groups().iter().enumerate().map(group).collect()
    }

    fn good(tag: &str) -> ReadValue {
        match tag {
            "REQ" => ReadValue::Bool(true),
            "ID" => ReadValue::Num(7.0),
            _ => ReadValue::Num(1.5),
        }
    }

    #[test]
    fn every_group_has_the_request_and_the_identity_and_at_most_64_tags() {
        for (count, groups) in [(1, 1), (62, 1), (63, 2), (256, 5)] {
            let names: Vec<String> = (0..count).map(|i| format!("T{i}")).collect();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            let columns = columns(&names);
            let plan = BatchPlan::new("REQ", "ID", &columns);
            assert_eq!(plan.groups().len(), groups, "{count}");
            for group in plan.groups() {
                assert!(group.len() <= MAX_READ_TOGETHER);
                assert_eq!(group[..2], ["REQ", "ID"]);
            }
            let (id, values) = plan.take(&read(&plan, |_, tag| good(tag))).unwrap();
            assert_eq!(id, BatchId::Int(7));
            assert_eq!(values.len(), count);
        }
    }

    #[test]
    fn a_tag_is_read_once_and_fills_all_its_columns() {
        let columns = columns(&["B", "ID", "A", "B", "REQ"]);
        let plan = BatchPlan::new("REQ", "ID", &columns);
        assert_eq!(plan.groups(), [["REQ", "ID", "B", "A"]]);
        let values = plan.take(&read(&plan, |_, tag| match tag {
            "A" => ReadValue::Text("赤".into()),
            tag => good(tag),
        }));
        let values: Vec<WriteValue> = values.unwrap().1.into_iter().map(|v| v.value).collect();
        assert_eq!(
            values,
            [
                WriteValue::Num(1.5),
                WriteValue::Num(7.0),
                WriteValue::Text("赤".into()),
                WriteValue::Num(1.5),
                WriteValue::Bool(true),
            ]
        );
        // Only what every group has.
        let columns = self::columns(&["ID"]);
        assert_eq!(BatchPlan::new("REQ", "ID", &columns).groups().len(), 1);
    }

    #[test]
    fn a_request_off_or_another_identity_in_any_group_makes_no_record() {
        let names: Vec<String> = (0..130).map(|i| format!("T{i}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let columns = columns(&names);
        let plan = BatchPlan::new("REQ", "ID", &columns);
        assert_eq!(plan.groups().len(), 3);
        for at in 0..3 {
            let one = |tag: &'static str, value: ReadValue| {
                plan.take(&read(&plan, |group, name| {
                    if group == at && name == tag {
                        value.clone()
                    } else {
                        good(name)
                    }
                }))
                .unwrap_err()
            };
            assert_eq!(one("REQ", ReadValue::Bool(false)), SOURCE_NOT_GOOD);
            assert_eq!(one("REQ", ReadValue::Num(1.0)), SOURCE_NOT_GOOD);
            assert_eq!(one("ID", ReadValue::Num(8.0)), BATCH_ID_CHANGED);
            assert_eq!(one("ID", ReadValue::Num(7.5)), BATCH_ID_NOT_EXACT);
        }
    }

    #[test]
    fn an_identity_is_an_exact_integer_or_a_text() {
        assert_eq!(
            exact_id(&ReadValue::Num(MAX_EXACT)),
            Some(BatchId::Int(9_007_199_254_740_991))
        );
        assert_eq!(exact_id(&ReadValue::Num(-0.0)), Some(BatchId::Int(0)));
        assert_eq!(
            exact_id(&ReadValue::Text("L-01".into())),
            Some(BatchId::Text("L-01".into()))
        );
        for bad in [MAX_EXACT + 1.0, -MAX_EXACT - 1.0, 0.5, f64::NAN] {
            assert_eq!(exact_id(&ReadValue::Num(bad)), None, "{bad}");
        }
        assert_eq!(exact_id(&ReadValue::Bool(true)), None);
    }
}
