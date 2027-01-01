//! The DB Command a batch record goes to (S10b B3, server-automation design
//! §4.5): what the apply fixes of it, the values as its types, and what its
//! answer means for the run.
//!
//! [`BatchRecorder`] is the way to the Hub's DB Commands. The product sets
//! none until its key can be registered, and without one the apply refuses
//! the definition.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::future::Future;
use std::pin::Pin;

use banto_tagclient::{
    DbBatchId, DbClient, DbCommandField, DbCommandRequest, DbCommandSchema, DbDatasetSchema,
    DbDuplicateContent, DbExecuteOutcome, DbNotSentReason, DbPageRequest, DbResendPolicy, DbRow,
    DbRowsError, DbUnknownReason, DbValue, ErrorKind,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::batch::{id_of, BatchEntry, BatchId, BatchValue, SentValue, MAX_EXACT};
use super::dataset::{DatasetReader, DatasetRows};
use super::definition::{Action, Automation, BatchColumn};
use super::done_id::DoneIdPlaces;
use super::ledger::batches::{Answered, BatchRow};
use crate::error::ErrorCode;
use crate::relay::{same_hub_id, WriteValue};

/// The reason of a batch without a key to record it with: none is registered
/// for the server's Hub, or it was taken off before the batch was sent.
pub const BATCH_NO_KEY: &str = "batch_no_key";
/// The reason of a batch with a value its column cannot hold.
pub const BATCH_VALUE_NOT_FIT: &str = "batch_value_not_fit";
/// The reason of a batch with a tag whose type in the Hub is not the one it
/// was applied with: the definition is to be applied again.
pub const BATCH_TAG_TYPE_CHANGED: &str = "batch_tag_type_changed";
/// The reason of a batch of an identity kept before with other values.
pub const BATCH_OTHER_VALUES: &str = "batch_other_values";
/// Noted of a run whose batch was kept before with the same values.
pub const BATCH_KEPT_BEFORE: &str = "batch_kept_before";
/// The reason of a batch there was no room to keep.
pub const BATCH_QUEUE_FULL: &str = "batch_queue_full";
/// The reason of a held batch whose identity the database has: with which
/// values is not known.
pub const BATCH_DUPLICATE: &str = "batch_duplicate";
/// The reason of a held batch whose identity the database has with another
/// trigger time or other values.
pub const BATCH_DUPLICATE_DIFFERS: &str = "batch_duplicate_differs";
/// The reason of a batch whose identity the database has, when the Hub could
/// not compare the two.
pub const BATCH_DUPLICATE_UNVERIFIED: &str = "batch_duplicate_unverified";
/// The reason of a batch whose DB Command is not the one applied any more:
/// nothing is sent until the definition is applied again.
pub const BATCH_CONTRACT_CHANGED: &str = "db_contract_changed";
/// The reason of a batch a user holds.
pub const BATCH_HELD_BY_USER: &str = "batch_held_by_user";
/// The reason of a batch kept for an earlier version of its DB Command, whose
/// columns are not those of the applied one.
pub const BATCH_COLUMNS_CHANGED: &str = "batch_columns_changed";
/// The Hub refused the key: nothing is sent until one is registered anew.
pub(super) const BATCH_KEY_REFUSED: [&str; 2] = ["db_unauthorized", "db_forbidden"];
/// The reason of a batch refused before it was sent, for its form.
pub const BATCH_REQUEST_INVALID: &str = "batch_request_invalid";
/// The Hub answered that it does not know whether the batch was recorded; it
/// records nothing more until its administrator lets it.
pub const BATCH_RESULT_UNKNOWN: &str = "batch_result_unknown";
/// No answer to be relied on came: the Hub may not know that anything is
/// open.
pub const BATCH_ANSWER_LOST: &str = "batch_answer_lost";

pub type BatchFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Asked once, right before the first byte is sent: `false` sends nothing.
pub type MaySend<'a> = Box<dyn FnOnce() -> BatchFuture<'a, bool> + Send + 'a>;

/// Records batches through the DB Commands of one Hub.
pub trait BatchRecorder: Send + Sync + 'static {
    /// The Hub its key is of: nothing read from another is recorded there.
    fn hub_id(&self) -> &str;

    /// The DB Command's schema now.
    fn schema<'a>(
        &'a self,
        command: &'a str,
    ) -> BatchFuture<'a, Result<DbCommandSchema, ErrorKind>>;

    /// Sends the record at most once and answers within a bounded time.
    /// `may_send` is asked after every wait of its own.
    fn record<'a>(
        &'a self,
        command: &'a str,
        request: &'a DbCommandRequest,
        may_send: MaySend<'a>,
    ) -> BatchFuture<'a, DbExecuteOutcome>;

    /// Reads what was recorded with the same key; `None` without a way to.
    fn datasets(&self) -> Option<&dyn DatasetReader> {
        None
    }
}

/// The [`BatchRecorder`] of the product.
pub struct HubBatchRecorder {
    hub_id: String,
    client: DbClient,
}

impl HubBatchRecorder {
    /// `client` is of the Hub `hub_id`.
    pub fn new(hub_id: String, client: DbClient) -> Self {
        Self { hub_id, client }
    }
}

impl BatchRecorder for HubBatchRecorder {
    fn hub_id(&self) -> &str {
        &self.hub_id
    }

    fn schema<'a>(
        &'a self,
        command: &'a str,
    ) -> BatchFuture<'a, Result<DbCommandSchema, ErrorKind>> {
        Box::pin(async move {
            let schema = self.client.command_schema(command).await;
            schema.map_err(|error| error.kind())
        })
    }

    fn record<'a>(
        &'a self,
        command: &'a str,
        request: &'a DbCommandRequest,
        may_send: MaySend<'a>,
    ) -> BatchFuture<'a, DbExecuteOutcome> {
        Box::pin(self.client.execute(command, request, may_send))
    }

    fn datasets(&self) -> Option<&dyn DatasetReader> {
        Some(self)
    }
}

impl DatasetReader for HubBatchRecorder {
    fn names(&self) -> BatchFuture<'_, Result<Vec<String>, ErrorKind>> {
        Box::pin(async move {
            let datasets = self.client.list_datasets().await;
            let datasets = datasets.map_err(|error| error.kind())?;
            Ok(datasets.into_iter().map(|dataset| dataset.name).collect())
        })
    }

    fn dataset<'a>(&'a self, name: &'a str) -> BatchFuture<'a, Result<DbDatasetSchema, ErrorKind>> {
        Box::pin(async move {
            let schema = self.client.dataset_schema(name).await;
            schema.map_err(|error| error.kind())
        })
    }

    fn page<'a>(
        &'a self,
        schema: &'a DbDatasetSchema,
        request: &'a DbPageRequest,
    ) -> BatchFuture<'a, Result<DatasetRows, DbRowsError>> {
        Box::pin(async move {
            let page = self.client.dataset_page(schema, request).await?;
            // The client has checked the columns and their order.
            let values = |row: DbRow| row.into_values().into_iter().map(|(_, value)| value);
            Ok(DatasetRows {
                rows: page.rows.into_iter().map(|r| values(r).collect()).collect(),
                next_cursor: page.next_cursor,
            })
        })
    }
}

/// The type of a DB Command's value, as far as a tag can fill it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum BatchType {
    Bool,
    Int16,
    Int32,
    Int64,
    Decimal {
        precision: u32,
        scale: u32,
    },
    Float32,
    Float64,
    String {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_bytes: Option<u32>,
    },
}

/// What an apply fixes of the DB Command of one automation: only this
/// version is ever sent to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchTarget {
    pub contract_version: String,
    /// Whether the DB Command allows a batch to be sent again by itself after
    /// a result that is not known (`resend: "automatic"`). Absent: applied by
    /// a server that did not ask.
    #[serde(default)]
    pub resend: bool,
    pub record_name: String,
    pub batch_id: BatchFit,
    /// In the definition's order.
    pub values: Vec<BatchFit>,
    /// Where the PLC's number and `doneId` are, if it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_id: Option<DoneIdPlaces>,
}

/// A column and the type of the tag that fills it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchFit {
    #[serde(flatten)]
    pub column: BatchType,
    pub tag: String,
}

/// By the automation's id.
pub type BatchTargets = BTreeMap<String, BatchTarget>;

impl BatchType {
    fn of(field: &DbCommandField) -> Option<Self> {
        Some(match field.data_type.as_str() {
            "bool" => Self::Bool,
            "int16" => Self::Int16,
            "int32" => Self::Int32,
            "int64" => Self::Int64,
            "decimal" => {
                let (precision, scale) = (field.precision?, field.scale?);
                if scale > precision {
                    return None;
                }
                Self::Decimal { precision, scale }
            }
            "float32" => Self::Float32,
            "float64" => Self::Float64,
            "string" => Self::String {
                max_bytes: field.max_bytes,
            },
            _ => return None,
        })
    }

    /// Whether a tag of the Hub's type `tag` fills it. A number with a
    /// fraction is not cut to an integer, and one that needs more digits than
    /// a `float32` has does not go there.
    fn takes(self, tag: &str) -> bool {
        let integer = is_integer(tag);
        match self {
            Self::Bool => tag == "bit",
            Self::Int16 | Self::Int32 | Self::Int64 => integer,
            Self::Float32 => matches!(tag, "i16" | "u16" | "f32"),
            Self::Decimal { .. } | Self::Float64 => integer || matches!(tag, "f32" | "f64"),
            Self::String { .. } => tag == "string",
        }
    }

    /// `None` when the value does not fit. A decimal is rounded to its scale,
    /// and a `float32` is the nearest one (the tag's own resolution).
    fn value(self, value: &WriteValue) -> Option<DbValue> {
        match (self, value) {
            (Self::Bool, WriteValue::Bool(v)) => Some(DbValue::Bool(*v)),
            (Self::Int16 | Self::Int32 | Self::Int64, WriteValue::Num(v)) => {
                (v.fract() == 0.0 && v.abs() <= MAX_EXACT).then_some(())?;
                self.integer(*v as i64)
            }
            (Self::Decimal { precision, scale }, WriteValue::Num(v)) => {
                decimal(*v, precision, scale).map(DbValue::Decimal)
            }
            (Self::Float32, WriteValue::Num(v)) => {
                let near = *v as f32;
                let kept = near.is_finite() && (near != 0.0 || *v == 0.0);
                kept.then_some(DbValue::Float32(near))
            }
            (Self::Float64, WriteValue::Num(v)) => v.is_finite().then_some(DbValue::Float64(*v)),
            (Self::String { max_bytes }, WriteValue::Text(v)) => {
                let fits = max_bytes.is_none_or(|max| v.len() <= max as usize);
                fits.then(|| DbValue::String(v.clone()))
            }
            _ => None,
        }
    }

    fn integer(self, v: i64) -> Option<DbValue> {
        match self {
            Self::Int16 => v.try_into().ok().map(DbValue::Int16),
            Self::Int32 => v.try_into().ok().map(DbValue::Int32),
            Self::Int64 => Some(DbValue::Int64(v)),
            _ => None,
        }
    }

    fn batch_id(self, id: &BatchId) -> Option<DbBatchId> {
        match (self, id) {
            (Self::Int16, BatchId::Int(v)) => (*v).try_into().ok().map(DbBatchId::int16),
            (Self::Int32, BatchId::Int(v)) => (*v).try_into().ok().map(DbBatchId::int32),
            (Self::Int64, BatchId::Int(v)) => Some(DbBatchId::int64(*v)),
            (Self::String { max_bytes }, BatchId::Text(v)) => {
                let fits = max_bytes.is_none_or(|max| v.len() <= max as usize);
                fits.then(|| DbBatchId::string(v.as_str()).ok())?
            }
            _ => None,
        }
    }
}

impl BatchType {
    /// The reverse of [`sent`].
    fn kept(self, value: &Value) -> Option<DbValue> {
        let text = || value.as_str().map(str::to_owned);
        Some(match self {
            Self::Bool => DbValue::Bool(value.as_bool()?),
            Self::Int16 | Self::Int32 => self.integer(value.as_i64()?)?,
            Self::Int64 => DbValue::Int64(value.as_str()?.parse().ok()?),
            Self::Decimal { .. } => DbValue::Decimal(text()?),
            // From the same digits, not by way of the `f64`.
            Self::Float32 => DbValue::Float32(value.as_f64()?.to_string().parse().ok()?),
            Self::Float64 => DbValue::Float64(value.as_f64()?),
            Self::String { .. } => DbValue::String(text()?),
        })
    }

    /// The reverse of [`sent_id`].
    fn kept_id(self, id: &Value) -> Option<DbBatchId> {
        match self.kept(id)? {
            DbValue::Int16(v) => Some(DbBatchId::int16(v)),
            DbValue::Int32(v) => Some(DbBatchId::int32(v)),
            DbValue::Int64(v) => Some(DbBatchId::int64(v)),
            DbValue::String(v) => DbBatchId::string(v).ok(),
            _ => None,
        }
    }
}

fn timestamp(at_ms: u64) -> Option<String> {
    let at = chrono::DateTime::from_timestamp_millis(at_ms.try_into().ok()?)?;
    Some(at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

impl BatchFit {
    /// `None` too for an integer the Hub's numbers do not hold exactly,
    /// whatever the column.
    fn value(&self, value: &WriteValue) -> Option<DbValue> {
        let inexact = matches!(value, WriteValue::Num(v) if v.abs() > MAX_EXACT);
        if inexact && is_integer(&self.tag) {
            return None;
        }
        self.column.value(value)
    }
}

fn is_integer(tag: &str) -> bool {
    matches!(tag, "i16" | "u16" | "i32" | "u32" | "i64" | "u64")
}

/// The identity as the DB Command is sent it.
fn sent_id(id: &BatchId, t: BatchType) -> Value {
    match id {
        BatchId::Int(v) if t == BatchType::Int64 => v.to_string().into(),
        BatchId::Int(v) => (*v).into(),
        BatchId::Text(v) => v.as_str().into(),
    }
}

/// A value as the DB Command is sent it: the contract's JSON, with an
/// `int64` and a decimal as a text.
fn sent(value: &DbValue) -> Value {
    match value {
        DbValue::Null => Value::Null,
        DbValue::Bool(v) => (*v).into(),
        DbValue::Int16(v) => (*v).into(),
        DbValue::Int32(v) => (*v).into(),
        DbValue::Int64(v) => v.to_string().into(),
        // The shortest digits that give the same `f32`, as they are sent.
        DbValue::Float32(v) => v
            .to_string()
            .parse::<f64>()
            .map_or(Value::Null, Value::from),
        DbValue::Float64(v) => (*v).into(),
        DbValue::Decimal(v) | DbValue::String(v) | DbValue::Timestamp(v) => v.as_str().into(),
    }
}

fn decimal(v: f64, precision: u32, scale: u32) -> Option<String> {
    if !v.is_finite() {
        return None;
    }
    let text = format!("{:.*}", scale as usize, v.abs());
    let whole = text.split('.').next().unwrap_or_default();
    if whole.trim_start_matches('0').len() > (precision - scale) as usize {
        return None;
    }
    let zero = text.bytes().all(|b| matches!(b, b'0' | b'.'));
    Some(if v < 0.0 && !zero {
        format!("-{text}")
    } else {
        text
    })
}

impl BatchTarget {
    /// Checks one automation's columns against the schema and the tags'
    /// types. All that does not fit is told to the user as it is.
    fn of(
        schema: &DbCommandSchema,
        batch_id: &str,
        columns: &[BatchColumn],
        tags: &HashMap<String, String>,
    ) -> Result<Self, Vec<String>> {
        let command = &schema.name;
        if !schema.operations.iter().any(|o| o == "execute") {
            return Err(vec![format!(
                "DB 操作専用キーに、DB Command「{command}」へ登録する許可がありません"
            )]);
        }
        let typed = |field: &DbCommandField, tag: &str, what: &str| {
            let tag_type = tags.get(tag).map(String::as_str).unwrap_or_default();
            BatchType::of(field)
                .filter(|t| t.takes(tag_type))
                .ok_or_else(|| {
                    format!(
                        "DB Command「{command}」の{what}の型 {} に、{tag_type} 型のタグ {tag} は入れられません",
                        field.data_type
                    )
                })
        };
        let fit = |column: BatchType, tag: &str| BatchFit {
            column,
            tag: tags.get(tag).cloned().unwrap_or_default(),
        };
        let mut problems = Vec::new();
        let id = typed(&schema.batch_id, batch_id, "バッチの識別");
        let id = id.map(|column| fit(column, batch_id));
        let id = id.map_err(|problem| problems.push(problem)).ok();
        let fields: HashMap<&str, &DbCommandField> = schema
            .values
            .iter()
            .filter_map(|field| Some((field.name.as_deref()?, field)))
            .collect();
        let mut values = Vec::with_capacity(columns.len());
        for column in columns {
            let checked = (|| {
                let name = column.column.as_str();
                let field = fields.get(name).ok_or_else(|| {
                    format!("DB Command「{command}」に、計測値「{name}」はありません")
                })?;
                let column_type = typed(field, &column.tag, &format!("計測値「{name}」"))?;
                Ok::<_, String>(fit(column_type, &column.tag))
            })();
            match checked {
                Ok(fit) => values.push(fit),
                Err(problem) => problems.push(problem),
            }
        }
        // The Hub takes no record with a value missing, not even a null one.
        let given: BTreeSet<&str> = columns.iter().map(|c| c.column.as_str()).collect();
        let missing: Vec<&str> = schema
            .values
            .iter()
            .map(|field| field.name.as_deref().unwrap_or_default())
            .filter(|name| !given.contains(name))
            .collect();
        if !missing.is_empty() {
            problems.push(format!(
                "DB Command「{command}」の計測値に、タグの割り当てがありません: {}",
                missing.join(", ")
            ));
        }
        let Some(id) = id.filter(|_| problems.is_empty()) else {
            return Err(problems);
        };
        Ok(Self {
            contract_version: schema.contract_version.clone(),
            resend: schema.resend == DbResendPolicy::Automatic,
            record_name: schema.record_name.clone(),
            batch_id: id,
            values,
            done_id: None,
        })
    }

    /// Whether the identity's column holds what its tag was read as.
    pub(super) fn takes_id(&self, value: &WriteValue) -> bool {
        id_of(value).is_some_and(|id| self.batch_id.column.batch_id(&id).is_some())
    }

    /// Whether the column at `at` of the definition holds this value.
    pub(super) fn takes(&self, at: usize, value: &WriteValue) -> bool {
        let fit = self.values.get(at);
        fit.is_some_and(|fit| fit.value(value).is_some())
    }

    /// Whether the tags are still of the types the columns were checked
    /// against. Other changes of the Hub's tags do not matter.
    pub(super) fn has_types(
        &self,
        batch_id: &str,
        columns: &[BatchColumn],
        now: &HashMap<String, String>,
    ) -> bool {
        let same = |tag: &str, fit: &BatchFit| now.get(tag) == Some(&fit.tag);
        same(batch_id, &self.batch_id)
            && columns.len() == self.values.len()
            && columns
                .iter()
                .zip(&self.values)
                .all(|(column, fit)| same(&column.tag, fit))
    }

    /// What the ledger keeps of `request`, made from `batch_id`.
    pub(super) fn entry(
        &self,
        command: &str,
        batch_id: &BatchId,
        request: &DbCommandRequest,
    ) -> BatchEntry {
        let values = request.values.iter().map(|(column, value)| SentValue {
            column: column.clone(),
            value: sent(value),
        });
        BatchEntry {
            run_id: request.correlation_id.clone(),
            command: command.to_owned(),
            contract_version: request.contract_version.clone(),
            resend: self.resend,
            record_name: request.record_name.clone(),
            batch_id: sent_id(batch_id, self.batch_id.column),
            values: values.collect(),
        }
    }

    /// The record to send of a kept batch, with the values it was kept with;
    /// `None` when they cannot be read as this target's.
    pub(super) fn kept_request(
        &self,
        correlation_id: &str,
        triggered_at_ms: u64,
        batch: &BatchRow,
    ) -> Option<DbCommandRequest> {
        let kept = batch.values.as_ref()?;
        if kept.len() != self.values.len() {
            return None;
        }
        let values = kept.iter().zip(&self.values).map(|(kept, fit)| {
            let value = fit.column.kept(&kept.value)?;
            Some((kept.column.clone(), value))
        });
        Some(DbCommandRequest {
            contract_version: batch.contract_version.clone(),
            correlation_id: correlation_id.to_owned(),
            record_name: batch.record_name.clone(),
            batch_id: self.batch_id.column.kept_id(&batch.batch_id)?,
            triggered_at: timestamp(triggered_at_ms)?,
            values: values.collect::<Option<_>>()?,
        })
    }

    /// The record to send; `Err` with what does not fit: a column's name, or
    /// `None` for the identity.
    pub(super) fn request<'a>(
        &self,
        run_id: &str,
        batch_id: &BatchId,
        triggered_at_ms: u64,
        values: &'a [BatchValue],
    ) -> Result<DbCommandRequest, Option<&'a str>> {
        Ok(DbCommandRequest {
            contract_version: self.contract_version.clone(),
            correlation_id: run_id.to_owned(),
            record_name: self.record_name.clone(),
            batch_id: self.batch_id.column.batch_id(batch_id).ok_or(None)?,
            triggered_at: timestamp(triggered_at_ms).ok_or(None)?,
            values: values
                .iter()
                .zip(&self.values)
                .map(|(value, t)| {
                    let name = value.column.as_str();
                    let value = t.value(&value.value).ok_or(Some(name))?;
                    Ok::<_, Option<&str>>((name.to_owned(), value))
                })
                .collect::<Result<_, _>>()?,
        })
    }
}

/// The DB Commands of the batch records in `automations`, also of those that
/// are off, asked of the Hub now and checked. The refusal is told to the
/// user as it is.
pub(super) async fn targets(
    recorder: &dyn BatchRecorder,
    hub_id: &str,
    automations: &[Automation],
    tags: &HashMap<String, String>,
) -> Result<BatchTargets, String> {
    let mut schemas: HashMap<&str, DbCommandSchema> = HashMap::new();
    let mut targets = BatchTargets::new();
    for automation in automations {
        let Action::BatchRecord {
            command,
            batch_id,
            values,
        } = &automation.action
        else {
            continue;
        };
        if !same_hub_id(recorder.hub_id(), hub_id) {
            return Err(OTHER_HUBS_KEY.into());
        }
        if !schemas.contains_key(command.as_str()) {
            let schema = recorder.schema(command).await;
            let schema = schema.map_err(|kind| not_read(command, kind))?;
            schemas.insert(command, schema);
        }
        let target = BatchTarget::of(&schemas[command.as_str()], batch_id, values, tags)
            .map_err(|problems| format!("{}（処理「{}」）", problems[0], automation.name))?;
        targets.insert(automation.id.clone(), target);
    }
    Ok(targets)
}

/// The DB Command of one batch record beside its columns and tags, asked of
/// the Hub now: all that differs is told to the user as it is.
pub(super) async fn compare(
    recorder: &dyn BatchRecorder,
    hub_id: &str,
    automation: &Automation,
    tags: &HashMap<String, String>,
) -> Result<BatchTarget, Vec<String>> {
    let Action::BatchRecord {
        command,
        batch_id,
        values,
    } = &automation.action
    else {
        return Err(Vec::new());
    };
    if !same_hub_id(recorder.hub_id(), hub_id) {
        return Err(vec![OTHER_HUBS_KEY.into()]);
    }
    let schema = recorder.schema(command).await;
    let schema = schema.map_err(|kind| vec![not_read(command, kind)])?;
    BatchTarget::of(&schema, batch_id, values, tags)
}

const OTHER_HUBS_KEY: &str = "DB 操作専用キーが、つながっている Hub のものではありません";

fn not_read(command: &str, kind: ErrorKind) -> String {
    match kind {
        ErrorKind::DbCommandsUnsupported => "この Hub は DB Command に対応していません".into(),
        ErrorKind::Unauthorized => "Hub が DB 操作専用キーを受け付けません".into(),
        // The Hub does not tell which.
        ErrorKind::DbCommandForbidden => {
            format!("DB Command「{command}」が Hub に無いか、DB 操作専用キーに許可がありません")
        }
        kind => format!(
            "Hub から DB Command「{command}」の定義を読めません（{}）",
            kind.as_str()
        ),
    }
}

/// What the Hub's answer makes of a kept batch (batch-record-queue §3.2).
/// `resend`: its DB Command allows it to be sent again after a result that is
/// not known; otherwise that one is for a user. A reason not known is tried
/// again: a wrong setting must not hold every batch.
pub(super) fn answered(outcome: DbExecuteOutcome, resend: bool) -> Answered {
    let held = |reason: &str, unknown| Answered::Held {
        reason: reason.to_owned(),
        unknown,
    };
    match outcome {
        DbExecuteOutcome::Success => Answered::Recorded,
        DbExecuteOutcome::Duplicate { content } => match content {
            DbDuplicateContent::Match => Answered::Recorded,
            DbDuplicateContent::Mismatch => held(BATCH_DUPLICATE_DIFFERS, false),
            // The sender gives up after some of these in a row.
            DbDuplicateContent::Unverified if resend => {
                Answered::Again(BATCH_DUPLICATE_UNVERIFIED.into())
            }
            DbDuplicateContent::Unverified => held(BATCH_DUPLICATE_UNVERIFIED, false),
            DbDuplicateContent::NotReported => held(BATCH_DUPLICATE, false),
        },
        DbExecuteOutcome::Failed { code } | DbExecuteOutcome::Rejected { code } => {
            let reason = hub_code(&code);
            match code.as_str() {
                "invalid_request" => held(&reason, false),
                "contract_changed" | "schema_changed" | "unauthorized" | "forbidden" => {
                    Answered::Stopped(reason)
                }
                _ => Answered::Again(reason),
            }
        }
        DbExecuteOutcome::NotSent { reason } => match reason {
            DbNotSentReason::InvalidRequest(_) => held(BATCH_REQUEST_INVALID, false),
            // The caller knows why.
            DbNotSentReason::Cancelled => {
                Answered::Again(ErrorCode::RequestUnknown.as_str().into())
            }
            _ => Answered::Again(ErrorCode::HubUnreachable.as_str().into()),
        },
        DbExecuteOutcome::Unknown { reason, .. } => {
            let reason = match reason {
                DbUnknownReason::ReportedByHub => BATCH_RESULT_UNKNOWN,
                _ => BATCH_ANSWER_LOST,
            };
            if resend {
                Answered::Unsettled(reason.into())
            } else {
                held(reason, true)
            }
        }
    }
}

/// The Hub's code, marked as the database's: some are also codes of this
/// server.
fn hub_code(code: &str) -> String {
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_';
    if (1..=64).contains(&code.len()) && code.bytes().all(plain) {
        format!("db_{code}")
    } else {
        "db_refused".into()
    }
}

#[cfg(test)]
#[path = "batch_db_tests.rs"]
mod tests;
