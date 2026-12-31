//! Reading what was recorded through the Datasets of the Hub (S10b B5,
//! batch-record-list design): the names the key may read, one page of a list,
//! and all of its pages as a CSV file.
//!
//! The Hub answers every page on its own, so rows changed meanwhile may be
//! missing or come twice. A file is given its name only after the page that
//! has no next one.

use std::fs::File;
use std::future::Future;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use banto_tagclient::{
    DbDatasetField, DbDatasetSchema, DbFilter, DbFilterOp, DbPageDefinition, DbPageRequest,
    DbRequestError, DbRowsError, DbValue, ErrorKind,
};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use uuid::Uuid;

use super::batch_db::BatchFuture;
use super::Registered;
use crate::relay::same_hub_id;

/// The rows of a page on the screen.
const SHOWN_PAGE: u32 = 100;
/// The waits before the same page is asked for again: reading changes nothing.
const AGAIN: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];
/// How often a file is begun, when the Hub forgets where the reading was.
const FILE_TRIES: u32 = 3;

/// The rows of one page, each with the columns in the schema's order.
#[derive(Clone, PartialEq)]
pub struct DatasetRows {
    pub rows: Vec<Vec<DbValue>>,
    pub next_cursor: Option<String>,
}

/// Reads the Datasets of one Hub.
pub trait DatasetReader: Send + Sync {
    /// The names the key may read, lists or not.
    fn names(&self) -> BatchFuture<'_, Result<Vec<String>, ErrorKind>>;

    fn dataset<'a>(&'a self, name: &'a str) -> BatchFuture<'a, Result<DbDatasetSchema, ErrorKind>>;

    fn page<'a>(
        &'a self,
        schema: &'a DbDatasetSchema,
        request: &'a DbPageRequest,
    ) -> BatchFuture<'a, Result<DatasetRows, DbRowsError>>;
}

/// Why nothing was read or written. Never holds a value of the database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum DatasetError {
    /// No key of the Hub's database is registered for the server's Hub.
    NoKey,
    /// The key is of another Hub than the one shown.
    OtherHub,
    /// The key was deleted or replaced since: nothing more is read with it.
    KeyChanged,
    /// The Hub does not take the key, or does not let it read this one.
    Refused,
    /// The Hub knows no Datasets.
    Unsupported,
    /// The Dataset is not a list.
    NotAList,
    /// Its definition is another one than the one shown.
    Changed,
    /// A condition is not of its column's type or not allowed.
    Condition {
        name: String,
    },
    /// The Hub does not remember where the reading was: from the first page.
    Expired,
    Unreachable,
    /// The rows are too large for one answer: from the first page with
    /// `page_size` rows, `None` when even one row is.
    TooLarge {
        page_size: Option<u32>,
    },
    /// The Hub answered with another code of its own.
    Hub {
        code: String,
    },
    /// The answer or the definition cannot be relied on.
    Protocol,
    Cancelled,
    /// The file could not be written.
    File {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Datasets {
    pub hub_id: String,
    /// The registration of the key it was read with: what is asked next is
    /// refused under another one.
    pub key: String,
    pub names: Vec<String>,
}

/// A list and how it can be asked for, in the Hub's own words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DatasetList {
    pub hub_id: String,
    /// As of [`Datasets::key`].
    pub key: String,
    pub name: String,
    pub contract_version: String,
    pub args: Vec<DbDatasetField>,
    pub columns: Vec<DbDatasetField>,
    pub page: DbPageDefinition,
}

/// What a user asks of the list shown to them.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DatasetQuery {
    pub hub_id: String,
    pub key: String,
    pub name: String,
    pub contract_version: String,
    /// Every argument once.
    pub args: Vec<DatasetArgument>,
    pub filters: Vec<DatasetFilter>,
    /// The place in the definition's sort orders.
    pub sort: usize,
}

#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DatasetArgument {
    pub name: String,
    /// As [`cell`] writes it; `None` for a null.
    pub value: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DatasetFilter {
    pub column: String,
    /// One of the definition's operators.
    pub op: String,
    /// `None` for `isNull` and `isNotNull`.
    pub value: Option<String>,
}

/// Not the value.
impl std::fmt::Debug for DatasetArgument {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "DatasetArgument({})", self.name)
    }
}

/// Not the value.
impl std::fmt::Debug for DatasetFilter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "DatasetFilter({} {})", self.column, self.op)
    }
}

/// Where a page begins: after the one before, or without a `token` at the
/// first row. The Hub takes a token with the same page size only.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DatasetCursor {
    pub token: Option<String>,
    pub page_size: u32,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DatasetPage {
    /// `None` is a null.
    pub rows: Vec<Vec<Option<String>>>,
    /// `None` after the last page.
    pub next: Option<DatasetCursor>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct DatasetExported {
    pub rows: u64,
}

/// A file being written: how far it is, and the way to stop it.
#[derive(Debug, Default)]
pub struct DatasetExport {
    rows: AtomicU64,
    cancelled: AtomicBool,
    cancel: Notify,
}

impl DatasetExport {
    /// The rows written, from 0 again when the file is begun anew.
    pub fn rows(&self) -> u64 {
        self.rows.load(Ordering::Relaxed)
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.cancel.notify_one();
    }

    fn check(&self) -> Result<(), DatasetError> {
        match self.cancelled.load(Ordering::Acquire) {
            true => Err(DatasetError::Cancelled),
            false => Ok(()),
        }
    }

    /// `work`, given up when the user stops the file.
    async fn unless_cancelled<T>(&self, work: impl Future<Output = T>) -> Result<T, DatasetError> {
        self.check()?;
        tokio::select! {
            biased;
            () = self.cancel.notified() => Err(DatasetError::Cancelled),
            done = work => Ok(done),
        }
    }
}

fn not_read(kind: ErrorKind) -> DatasetError {
    match kind {
        ErrorKind::Unauthorized | ErrorKind::DatasetForbidden => DatasetError::Refused,
        ErrorKind::DatasetsUnsupported => DatasetError::Unsupported,
        ErrorKind::Transport => DatasetError::Unreachable,
        ErrorKind::ProtocolError => DatasetError::Protocol,
        kind => DatasetError::Hub {
            code: kind.as_str().into(),
        },
    }
}

fn no_page(error: DbRowsError) -> DatasetError {
    match error {
        DbRowsError::InvalidRequest(
            DbRequestError::TypeMismatch { name }
            | DbRequestError::FilterNotAllowed { name }
            | DbRequestError::InvalidDecimal { name }
            | DbRequestError::InvalidTimestamp { name }
            | DbRequestError::MissingArgument { name }
            | DbRequestError::DuplicateValueName { name },
        ) => DatasetError::Condition { name },
        DbRowsError::InvalidRequest(DbRequestError::InvalidSchema { .. }) => DatasetError::Protocol,
        DbRowsError::InvalidRequest(error) => DatasetError::Hub {
            code: error.to_string(),
        },
        DbRowsError::Rejected { code } => match code.as_str() {
            "cursor_expired" => DatasetError::Expired,
            "contract_changed" => DatasetError::Changed,
            "unauthorized" | "forbidden" => DatasetError::Refused,
            _ => DatasetError::Hub { code },
        },
        DbRowsError::Transport => DatasetError::Unreachable,
        _ => DatasetError::Protocol,
    }
}

/// The page did not come for now, or the Hub had no room for the request.
fn passing(error: &DbRowsError) -> bool {
    match error {
        DbRowsError::Transport => true,
        DbRowsError::Rejected { code } => {
            matches!(code.as_str(), "busy" | "timeout" | "reflection_pending")
        }
        _ => false,
    }
}

/// The Hub answers at most 4 MiB: fewer rows may fit.
fn too_large(error: &DbRowsError) -> bool {
    matches!(error, DbRowsError::Rejected { code } if code == "result_too_large")
}

/// The Datasets as one registered key reads them. Nothing is asked with it,
/// taken from its answer or given to the user once it is not the registered
/// one any more: it was deleted here, or replaced, also by one of the same Hub.
pub(crate) struct Source<'a> {
    reader: &'a dyn DatasetReader,
    hub_id: &'a str,
    key: &'a str,
    registered: &'a (dyn Fn() -> bool + Sync),
}

impl<'a> Source<'a> {
    pub(crate) fn of(
        registration: Option<&'a Registered>,
        registered: &'a (dyn Fn() -> bool + Sync),
    ) -> Result<Self, DatasetError> {
        let Registered { recorder, key } = registration.ok_or(DatasetError::NoKey)?;
        Ok(Self {
            reader: recorder.datasets().ok_or(DatasetError::NoKey)?,
            hub_id: recorder.hub_id(),
            key,
            registered,
        })
    }

    fn check(&self) -> Result<(), DatasetError> {
        match (self.registered)() {
            true => Ok(()),
            false => Err(DatasetError::KeyChanged),
        }
    }

    /// The answer to `asked`, which is sent only when it is waited for.
    async fn ask<T>(&self, asked: impl Future<Output = T>) -> Result<T, DatasetError> {
        self.check()?;
        let answer = asked.await;
        self.check()?;
        Ok(answer)
    }
}

pub(crate) async fn names(source: &Source<'_>) -> Result<Datasets, DatasetError> {
    let mut names = source.ask(source.reader.names()).await?.map_err(not_read)?;
    names.sort();
    Ok(Datasets {
        hub_id: source.hub_id.into(),
        key: source.key.into(),
        names,
    })
}

pub(crate) async fn list(source: &Source<'_>, name: &str) -> Result<DatasetList, DatasetError> {
    let schema = source
        .ask(source.reader.dataset(name))
        .await?
        .map_err(not_read)?;
    Ok(DatasetList {
        hub_id: source.hub_id.into(),
        key: source.key.into(),
        page: definition(&schema)?.clone(),
        name: schema.name,
        contract_version: schema.contract_version,
        args: schema.args,
        columns: schema.columns,
    })
}

fn definition(schema: &DbDatasetSchema) -> Result<&DbPageDefinition, DatasetError> {
    match &schema.page {
        Some(page) if schema.mode == "page" => Ok(page),
        _ => Err(DatasetError::NotAList),
    }
}

/// The definition as it is now, and the request for the first page. What the
/// user chose was chosen from the definition they saw.
async fn prepare(
    source: &Source<'_>,
    query: &DatasetQuery,
) -> Result<(DbDatasetSchema, DbPageRequest), DatasetError> {
    if !same_hub_id(source.hub_id, &query.hub_id) {
        return Err(DatasetError::OtherHub);
    }
    // The conditions were chosen from what the key before could read.
    if source.key != query.key {
        return Err(DatasetError::KeyChanged);
    }
    let schema = source
        .ask(source.reader.dataset(&query.name))
        .await?
        .map_err(not_read)?;
    if schema.contract_version != query.contract_version {
        return Err(DatasetError::Changed);
    }
    let page = definition(&schema)?;
    let typed = |fields: &[DbDatasetField], name: &str, text: Option<&str>| {
        let field = fields.iter().find(|field| field.name == name);
        field
            .and_then(|field| value_of(field, text))
            .ok_or_else(|| DatasetError::Condition { name: name.into() })
    };
    let args = query.args.iter().map(|arg| {
        let value = typed(&schema.args, &arg.name, arg.value.as_deref())?;
        Ok((arg.name.clone(), value))
    });
    let filters = query.filters.iter().map(|filter| {
        let refused = || DatasetError::Condition {
            name: filter.column.clone(),
        };
        let text = filter.value.as_deref();
        let op = match (filter.op.as_str(), text) {
            ("isNull", None) => DbFilterOp::IsNull,
            ("isNotNull", None) => DbFilterOp::IsNotNull,
            (op, Some(_)) => {
                let value = typed(&schema.columns, &filter.column, text)?;
                match op {
                    "eq" => DbFilterOp::Eq(value),
                    "lt" => DbFilterOp::Lt(value),
                    "lte" => DbFilterOp::Lte(value),
                    "gt" => DbFilterOp::Gt(value),
                    "gte" => DbFilterOp::Gte(value),
                    _ => return Err(refused()),
                }
            }
            _ => return Err(refused()),
        };
        Ok(DbFilter {
            column: filter.column.clone(),
            op,
        })
    });
    let request = DbPageRequest {
        args: args.collect::<Result<_, DatasetError>>()?,
        filters: filters.collect::<Result<_, DatasetError>>()?,
        sort: Some(
            page.sorts
                .get(query.sort)
                .ok_or(DatasetError::Changed)?
                .clone(),
        ),
        ..DbPageRequest::default()
    };
    Ok((schema, request))
}

/// The page after `cursor`, or the first one.
pub(crate) async fn page(
    source: &Source<'_>,
    query: &DatasetQuery,
    cursor: Option<DatasetCursor>,
) -> Result<DatasetPage, DatasetError> {
    let (schema, mut request) = prepare(source, query).await?;
    let max = definition(&schema)?.max_page_size;
    let mut size = max.min(SHOWN_PAGE);
    if let Some(cursor) = cursor {
        size = cursor.page_size.clamp(1, max);
        request.cursor = cursor.token;
    }
    let rows = loop {
        request.page_size = Some(size);
        request.correlation_id = correlation_id();
        match source.ask(source.reader.page(&schema, &request)).await? {
            Err(error) if too_large(&error) => {
                let smaller = (size > 1).then_some(size / 2);
                match smaller.filter(|_| request.cursor.is_none()) {
                    Some(smaller) => size = smaller,
                    None => return Err(DatasetError::TooLarge { page_size: smaller }),
                }
            }
            answer => break answer.map_err(no_page)?,
        }
    };
    Ok(DatasetPage {
        rows: rows
            .rows
            .iter()
            .map(|row| row.iter().map(cell).collect())
            .collect(),
        next: rows.next_cursor.map(|token| DatasetCursor {
            token: Some(token),
            page_size: size,
        }),
    })
}

fn correlation_id() -> String {
    format!("list-{}", Uuid::now_v7().simple())
}

/// `None` when the text is not of the field's type. Its limits are the
/// client's and the Hub's to check.
fn value_of(field: &DbDatasetField, text: Option<&str>) -> Option<DbValue> {
    let Some(text) = text else {
        return field.nullable.then_some(DbValue::Null);
    };
    Some(match field.data_type.as_str() {
        "bool" => DbValue::Bool(text.parse().ok()?),
        "int16" => DbValue::Int16(text.parse().ok()?),
        "int32" => DbValue::Int32(text.parse().ok()?),
        "int64" => DbValue::Int64(text.parse().ok()?),
        "decimal" => DbValue::Decimal(text.into()),
        "float32" => DbValue::Float32(text.parse().ok().filter(|n: &f32| n.is_finite())?),
        "float64" => DbValue::Float64(text.parse().ok().filter(|n: &f64| n.is_finite())?),
        "string" => DbValue::String(text.into()),
        "timestamp" => DbValue::Timestamp(text.into()),
        _ => return None,
    })
}

/// A value as a text that reads back as the same; `None` for a null.
fn cell(value: &DbValue) -> Option<String> {
    // The shortest digits, with an exponent where the plain form is long.
    let float = |text: String| text.strip_suffix(".0").map_or(text.clone(), str::to_owned);
    Some(match value {
        DbValue::Null => return None,
        DbValue::Bool(value) => value.to_string(),
        DbValue::Int16(value) => value.to_string(),
        DbValue::Int32(value) => value.to_string(),
        DbValue::Int64(value) => value.to_string(),
        DbValue::Float32(value) => float(format!("{value:?}")),
        DbValue::Float64(value) => float(format!("{value:?}")),
        DbValue::Decimal(text) | DbValue::String(text) | DbValue::Timestamp(text) => text.clone(),
    })
}

/// A null is an empty field and an empty text a quoted one. A text a
/// spreadsheet would take for a formula begins with `'`, as in the other CSV
/// files of the app. A time is the local one of this computer.
fn csv_field(value: &DbValue) -> String {
    match value {
        DbValue::String(text) if text.is_empty() => "\"\"".into(),
        DbValue::String(text) if text.starts_with(['=', '+', '-', '@', '\t', '\r', '\n']) => {
            quoted(&format!("'{text}"))
        }
        DbValue::Timestamp(text) => local_time(text).unwrap_or_else(|| text.clone()),
        value => cell(value).as_deref().map(quoted).unwrap_or_default(),
    }
}

fn quoted(text: &str) -> String {
    match text.contains(['"', ',', '\r', '\n']) {
        true => format!("\"{}\"", text.replace('"', "\"\"")),
        false => text.into(),
    }
}

/// `YYYY-MM-DD HH:MM:SS`, with the fraction the database has.
fn local_time(utc: &str) -> Option<String> {
    let time = DateTime::parse_from_rfc3339(utc).ok()?;
    let local = time.with_timezone(&Local).format("%Y-%m-%d %H:%M:%S%.f");
    Some(local.to_string())
}

fn csv_line(fields: impl Iterator<Item = String>) -> String {
    let mut line = fields.collect::<Vec<_>>().join(",");
    line.push_str("\r\n");
    line
}

/// Removed unless it was given its name.
struct Unfinished {
    path: PathBuf,
}

impl Drop for Unfinished {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// The disk may be slow or a share that does not answer.
async fn on_disk<T: Send + 'static>(
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Result<T, DatasetError> {
    let failed = |reason: String| DatasetError::File { reason };
    let done = tokio::task::spawn_blocking(work).await;
    done.map_err(|e| failed(e.to_string()))?
        .map_err(|e| failed(e.to_string()))
}

/// Why a file was not finished, as far as another try helps.
enum Stopped {
    /// With fewer rows a page.
    TooLarge,
    Failed(DatasetError),
}

impl From<DatasetError> for Stopped {
    fn from(error: DatasetError) -> Self {
        Self::Failed(error)
    }
}

/// Every page of the list as the CSV file `path`, which is replaced only by a
/// whole one. The rows are written beside it until then.
pub(crate) async fn export(
    source: &Source<'_>,
    query: &DatasetQuery,
    path: &Path,
    progress: &DatasetExport,
) -> Result<DatasetExported, DatasetError> {
    let prepared = progress.unless_cancelled(prepare(source, query));
    let (schema, mut request) = prepared.await??;
    let mut size = definition(&schema)?.max_page_size;
    let mut tries = 1;
    loop {
        request.page_size = Some(size);
        request.cursor = None;
        progress.rows.store(0, Ordering::Relaxed);
        match write_all(source, &schema, &mut request, path, progress).await {
            Ok(()) => {
                return Ok(DatasetExported {
                    rows: progress.rows(),
                })
            }
            Err(Stopped::TooLarge) if size > 1 => size /= 2,
            Err(Stopped::TooLarge) => return Err(DatasetError::TooLarge { page_size: None }),
            Err(Stopped::Failed(DatasetError::Expired)) if tries < FILE_TRIES => tries += 1,
            Err(Stopped::Failed(error)) => return Err(error),
        }
    }
}

async fn write_all(
    source: &Source<'_>,
    schema: &DbDatasetSchema,
    request: &mut DbPageRequest,
    path: &Path,
    progress: &DatasetExport,
) -> Result<(), Stopped> {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(format!(".{}.partial", Uuid::now_v7().simple()));
    let unfinished = Unfinished {
        path: path.with_file_name(name),
    };
    let header = csv_line(schema.columns.iter().map(|column| quoted(&column.name)));
    let at = unfinished.path.clone();
    let mut file = on_disk(move || {
        let mut file = File::create_new(at)?;
        file.write_all("\u{feff}".as_bytes())?;
        file.write_all(header.as_bytes())?;
        Ok(file)
    })
    .await?;
    loop {
        let page = next_page(source, schema, request, progress).await?;
        let count = page.rows.len() as u64;
        file = on_disk(move || {
            let lines = page.rows.iter();
            let lines: String = lines
                .map(|row| csv_line(row.iter().map(csv_field)))
                .collect();
            file.write_all(lines.as_bytes())?;
            Ok(file)
        })
        .await?;
        progress.rows.fetch_add(count, Ordering::Relaxed);
        match page.next_cursor {
            Some(next) => request.cursor = Some(next),
            None => break,
        }
    }
    on_disk(move || file.sync_all()).await?;
    progress.check()?;
    source.check()?;
    let (from, to) = (unfinished.path.clone(), path.to_owned());
    on_disk(move || std::fs::rename(from, to)).await?;
    Ok(())
}

async fn next_page(
    source: &Source<'_>,
    schema: &DbDatasetSchema,
    request: &mut DbPageRequest,
    progress: &DatasetExport,
) -> Result<DatasetRows, Stopped> {
    let mut waits = AGAIN.iter();
    loop {
        request.correlation_id = correlation_id();
        let answer = progress.unless_cancelled(source.ask(source.reader.page(schema, request)));
        let error = match answer.await?? {
            Ok(page) => return Ok(page),
            Err(error) => error,
        };
        if too_large(&error) {
            return Err(Stopped::TooLarge);
        }
        match waits.next().filter(|_| passing(&error)) {
            Some(wait) => progress.unless_cancelled(tokio::time::sleep(*wait)).await?,
            None => return Err(no_page(error).into()),
        }
    }
}

#[cfg(test)]
#[path = "dataset_tests.rs"]
mod tests;
