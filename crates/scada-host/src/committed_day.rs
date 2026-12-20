//! Explicit, offline projection of one recording session's fixed members.
//! A successful comparison is scoped to this session and date, not a day seal.
use banto_collect::committed::{self as c, Day, Mapping};
use banto_tstore::{GroupConfig, LocalDate, StoreConfig, TagColumn};
use rusqlite::{Connection, OpenFlags, Transaction};
use scada_historian::store::{IdentityDescriptor, SessionSpec, StoreIdentity, ValueType};
use std::{
    error::Error,
    path::{Path, PathBuf},
};

mod projection;
#[cfg(test)]
pub(crate) fn interrupted_before_for_test(
    db: &mut Connection,
    id: &str,
    boundary: i64,
) -> Result<bool> {
    projection::interrupted_before(&db.transaction()?, id, boundary)
}
mod records;
pub(crate) mod retention;
pub use retention::GenerationLease;
pub mod schedule;
pub(crate) mod seal;
#[cfg(test)]
mod tests;
pub type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

#[derive(Clone)]
pub struct Request {
    pub identity: StoreIdentity,
    pub session_id: String,
    pub date: LocalDate,
    pub utc_offset_ms: i64,
    pub mapping_version: u64,
    pub owner_generation: u64,
}

impl Request {
    fn bounds(&self) -> Result<(i64, i64)> {
        let date = self.date;
        if !(1..=9999).contains(&date.year)
            || !(1..=12).contains(&date.month)
            || !(1..=31).contains(&date.day)
            || self.utc_offset_ms.unsigned_abs() > 50_400_000
        {
            return Err("invalid day or UTC offset".into());
        }
        let midnight = date.to_days_since_epoch() * 86_400_000;
        if LocalDate::from_epoch_ms(midnight, 0) != date {
            return Err("invalid day".into());
        }
        let start = midnight - self.utc_offset_ms;
        Ok((start, start + 86_400_000))
    }
}

/// The caller supplies an existing private staging parent outside the historian.
/// Only a freshly created child is used, even when retrying a failed generation.
pub async fn stage_session_day(
    store: &Path,
    staging_parent: &Path,
    request: Request,
) -> Result<PathBuf> {
    let store = store.canonicalize()?;
    let parent = staging_parent.canonicalize()?;
    for ancestor in parent.ancestors() {
        if same_file::is_same_file(ancestor, &store)? {
            return Err("staging directory inside historian".into());
        }
    }
    let date = request.date;
    let (day, expected) = tokio::task::spawn_blocking(move || {
        let mut db = Connection::open_with_flags(
            store.join("store.sqlite3"),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let tx = db.transaction()?;
        let pair = snapshot(&tx, &request)?;
        tx.commit()?;
        Ok::<_, Box<dyn Error + Send + Sync>>(pair)
    })
    .await??;
    let dir = parent.join(format!("unpublished-{}", uuid::Uuid::new_v4()));
    c::stage_day(&dir, date, &config(&day), &day).await?;
    c::verify_day(&dir, date, &config(&expected), &expected).await?;
    if c::read_day(&dir, date).await? != expected {
        return Err("evidence mismatch".into());
    }
    Ok(dir)
}

fn config(day: &Day) -> StoreConfig {
    series_layout_v1(&day.mappings)
}

// Persisted V1 column layout. Introduce a new version when changing this mapping.
fn series_layout_v1(mappings: &[Mapping]) -> StoreConfig {
    StoreConfig {
        groups: mappings
            .iter()
            .map(|m| GroupConfig {
                key: m.group_key.clone(),
                name: m.series_id.clone(),
                period_ms: m.period_ms,
                tags: vec![TagColumn {
                    key: m.tag_key.clone(),
                    name: m.external_name.clone(),
                    unit: m.unit.clone(),
                    decimals: 0,
                    data_type: match m.value_type {
                        c::ValueType::Bool => "bit",
                        c::ValueType::Number => "f64",
                    }
                    .into(),
                }],
            })
            .collect(),
    }
}

fn mapping(d: IdentityDescriptor) -> Result<Mapping> {
    Ok(Mapping {
        group_key: d.series_id.clone(),
        tag_key: d.segment_id.clone(),
        series_id: d.series_id,
        segment_id: d.segment_id,
        hub_instance_id: d.hub_instance_id,
        incarnation_id: d.incarnation_id,
        external_name: d.external_name,
        period_ms: d.period_ms.try_into()?,
        unit: d.unit,
        source: records::variant(
            serde_json::to_value(d.source)?
                .as_str()
                .ok_or("invalid source")?,
        )?,
        value_type: match d.value_type {
            ValueType::Bool => c::ValueType::Bool,
            ValueType::Number => c::ValueType::Number,
        },
    })
}

fn snapshot(tx: &Transaction<'_>, req: &Request) -> Result<(Day, Day)> {
    let (from_ms, to_ms) = req.bounds()?;
    let (store, deployment, limit): (String, String, i64) = tx.query_row(
        "SELECT store_id,deployment_id,last_commit FROM store_meta,pragma_application_id,pragma_user_version
         WHERE singleton=1 AND application_id=1396918337 AND user_version=8 AND format_version=8",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    if store != req.identity.store_id || deployment != req.identity.deployment_id {
        return Err("store identity mismatch".into());
    }
    let (plan, revision, start, end, spec): (String, i64, i64, Option<i64>, String) = tx
        .query_row(
            "SELECT e.plan_id, e.plan_revision, e.start_ms, e.end_ms, s.spec_json
         FROM session_evidence e JOIN sessions s USING(session_id) WHERE session_id=?",
            [&req.session_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?;
    if start >= to_ms || end.is_some_and(|v| v <= from_ms) {
        return Err("session outside requested day".into());
    }
    let cutoff: Option<i64> = tx.query_row(
        "SELECT max(cutoff_ms) FROM (
             SELECT cutoff_ms FROM retention_state WHERE singleton=1
             UNION ALL
             SELECT cutoff_ms FROM retention_jobs WHERE state='active'
         )",
        [],
        |r| r.get(0),
    )?;
    if cutoff.is_some_and(|v| v > from_ms.max(start)) {
        return Err("requested interval intersects retention cutoff".into());
    }
    let header = Day {
        deployment_id: deployment,
        store_id: store,
        plan_id: plan,
        plan_version: revision.try_into()?,
        mapping_version: req.mapping_version,
        owner_generation: req.owner_generation,
        commit_limit: limit.try_into()?,
        utc_offset_ms: req.utc_offset_ms,
        from_ms,
        to_ms,
        mappings: vec![],
        session_members: vec![],
        observations: vec![],
        gaps: vec![],
        unknown_coverage: vec![],
    };
    let mut actual = header.clone();
    let mut expected = header;
    let mut q=tx.prepare("SELECT m.series_id,m.segment_id,d.descriptor_json,s.hub_id,s.incarnation_id
        FROM session_members m JOIN segments d USING(series_id,segment_id) JOIN series s USING(series_id)
        WHERE session_id=? ORDER BY m.series_id")?;
    let mut rows = q.query([&req.session_id])?;
    while let Some(r) = rows.next()? {
        let d: IdentityDescriptor = serde_json::from_str(&r.get::<_, String>(2)?)?;
        if (
            d.series_id.as_str(),
            d.segment_id.as_str(),
            d.hub_instance_id.as_str(),
            d.incarnation_id.as_str(),
        ) != (
            r.get_ref(0)?.as_str()?,
            r.get_ref(1)?.as_str()?,
            r.get_ref(3)?.as_str()?,
            r.get_ref(4)?.as_str()?,
        ) {
            return Err("descriptor mismatch".into());
        }
        actual.mappings.push(mapping(d)?);
    }
    let mut spec: SessionSpec = serde_json::from_str(&spec)?;
    if spec.session_id != req.session_id {
        return Err("session mismatch".into());
    }
    spec.members.sort_by(|a, b| a.series_id.cmp(&b.series_id));
    for d in spec.members {
        expected.mappings.push(mapping(d)?);
    }
    for day in [&mut actual, &mut expected] {
        for m in &day.mappings {
            day.session_members.push(c::SessionMember {
                session_id: req.session_id.clone(),
                series_id: m.series_id.clone(),
                segment_id: m.segment_id.clone(),
            });
            // This projection covers one session only. Without the cross-session
            // coverage proof it cannot certify completeness for any series.
            day.unknown_coverage.push(m.series_id.clone());
        }
    }
    records::normalized(tx, &req.session_id, &mut actual)?;
    records::receipts(tx, &req.session_id, &mut expected)?;
    Ok((actual, expected))
}
