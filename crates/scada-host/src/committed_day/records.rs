use super::{c, Day, Result};
use rusqlite::{Row, Transaction};
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;

pub(super) fn variant<T: DeserializeOwned>(text: &str) -> Result<T> {
    let mut name = text.to_owned();
    name.get_mut(..1)
        .ok_or("invalid enum")?
        .make_ascii_uppercase();
    Ok(serde_json::from_value(serde_json::Value::String(name))?)
}
fn optional<T: DeserializeOwned>(row: &Row<'_>, key: &str) -> Result<Option<T>> {
    row.get::<_, Option<String>>(key)?
        .as_deref()
        .map(variant)
        .transpose()
}

fn observation(r: &Row<'_>) -> Result<c::Observation> {
    let epoch = match r.get::<_, Option<String>>("hub_id")? {
        None => None,
        Some(hub_instance_id) => Some(c::SourceEpoch {
            hub_instance_id,
            run_id: r
                .get::<_, Option<String>>("run_id")?
                .map(|s| s.parse())
                .transpose()?,
            catalog_revision: r.get::<_, String>("catalog_revision")?.parse()?,
            sdk_generation: r.get::<_, String>("sdk_generation")?.parse()?,
        }),
    };
    let value = match (
        r.get::<_, Option<f64>>("number_value")?,
        r.get::<_, Option<bool>>("bool_value")?,
    ) {
        (Some(n), None) => Some(c::Value::Number(n)),
        (None, Some(b)) => Some(c::Value::Bool(b)),
        (None, None) => None,
        _ => return Err("conflicting observation types".into()),
    };
    Ok(c::Observation {
        series_id: r.get("series_id")?,
        segment_id: r.get("segment_id")?,
        session_id: r.get("session_id")?,
        sequence: r.get::<_, i64>("sequence")?.try_into()?,
        commit_version: r.get::<_, i64>("commit_version")?.try_into()?,
        clock_epoch: r.get("clock_epoch")?,
        sample_time_ms: r.get("sample_time_ms")?,
        ingested_at_ms: r.get("ingested_at_ms")?,
        source_time_ms: r.get("source_time_ms")?,
        source_epoch: epoch,
        quality: optional(r, "quality")?,
        source: optional(r, "source")?,
        value,
        reason: optional(r, "reason")?,
    })
}

pub(super) fn normalized(tx: &Transaction<'_>, session: &str, day: &mut Day) -> Result<()> {
    let mut q=tx.prepare("SELECT o.*, e.hub_id,e.run_id,e.catalog_revision,e.sdk_generation FROM observations o
        LEFT JOIN source_epochs e ON e.epoch_id=o.source_epoch_id WHERE o.session_id=?1 AND o.sample_time_ms>=?2 AND o.sample_time_ms<?3
        ORDER BY sequence,series_id")?;
    let mut rows = q.query(rusqlite::params![session, day.from_ms, day.to_ms])?;
    while let Some(r) = rows.next()? {
        day.observations.push(observation(r)?);
    }
    let mut q=tx.prepare("SELECT m.series_id,m.segment_id,g.* FROM recording_gaps g JOIN session_members m USING(session_id)
        WHERE session_id=?1 AND g.from_ms<?3 AND g.to_ms>?2 ORDER BY g.gap_id,m.series_id")?;
    let mut rows = q.query(rusqlite::params![session, day.from_ms, day.to_ms])?;
    while let Some(r) = rows.next()? {
        day.gaps.push(c::Gap {
            series_id: r.get("series_id")?,
            segment_id: r.get("segment_id")?,
            session_id: r.get("session_id")?,
            gap_id: r.get("gap_id")?,
            commit_version: r.get::<_, i64>("commit_version")?.try_into()?,
            clock_epoch: r.get("clock_epoch")?,
            from_ms: day.from_ms.max(r.get("from_ms")?),
            to_ms: day.to_ms.min(r.get("to_ms")?),
            observed_at_ms: r.get("observed_at_ms")?,
            reason: r.get("reason")?,
        });
    }
    Ok(())
}

// Walk the original append receipts, independent of normalized observation and member rows.
// Deserialize the original floating point value in Rust (no SQLite decimal re-encoding).
pub(super) fn receipts(tx: &Transaction<'_>, session: &str, day: &mut Day) -> Result<()> {
    use scada_historian::store::{evidence::GapEvidence, ObservationValue, Tick};
    let segments: BTreeMap<_, _> = day
        .mappings
        .iter()
        .map(|m| (m.series_id.as_str(), m.segment_id.as_str()))
        .collect();
    let mut q=tx.prepare("SELECT sequence,commit_version,payload_json FROM commits WHERE session_id=?1
        AND json_extract(payload_json,'$.sampleTimeMs')>=?2 AND json_extract(payload_json,'$.sampleTimeMs')<?3 ORDER BY sequence")?;
    let mut rows = q.query(rusqlite::params![session, day.from_ms, day.to_ms])?;
    while let Some(r) = rows.next()? {
        let mut payload: serde_json::Value = serde_json::from_str(&r.get::<_, String>(2)?)?;
        for o in payload["observations"]
            .as_array_mut()
            .ok_or("missing receipt observations")?
        {
            if let Some(epoch) = o["sourceEpoch"].as_object_mut() {
                for key in ["runId", "catalogRevision", "sdkGeneration"] {
                    if let Some(s) = epoch.get(key).and_then(serde_json::Value::as_str) {
                        let n = s.parse::<u64>()?;
                        epoch.insert(key.into(), n.into());
                    }
                }
            }
        }
        let mut tick: Tick = serde_json::from_value(payload)?;
        if tick.session_id != session || tick.sequence != u64::try_from(r.get::<_, i64>(0)?)? {
            return Err("receipt ID mismatch".into());
        }
        tick.observations
            .sort_by(|a, b| a.series_id.cmp(&b.series_id));
        if !tick
            .observations
            .iter()
            .map(|o| o.series_id.as_str())
            .eq(segments.keys().copied())
        {
            return Err("receipt membership mismatch".into());
        }
        for o in tick.observations {
            day.observations.push(c::Observation {
                segment_id: segments[o.series_id.as_str()].into(),
                series_id: o.series_id,
                session_id: session.into(),
                sequence: tick.sequence,
                commit_version: r.get::<_, i64>(1)?.try_into()?,
                clock_epoch: tick.clock_epoch.clone(),
                sample_time_ms: tick.sample_time_ms,
                ingested_at_ms: tick.ingested_at_ms,
                source_time_ms: o.source_time_ms,
                source_epoch: o.source_epoch.map(|e| c::SourceEpoch {
                    hub_instance_id: e.hub_instance_id,
                    run_id: e.run_id,
                    catalog_revision: e.catalog_revision,
                    sdk_generation: e.sdk_generation,
                }),
                quality: o.quality.map(enum_value).transpose()?,
                source: o.source.map(enum_value).transpose()?,
                value: o.value.map(|v| match v {
                    ObservationValue::Number(n) => c::Value::Number(n),
                    ObservationValue::Bool(b) => c::Value::Bool(b),
                }),
                reason: o.reason.map(enum_value).transpose()?,
            });
        }
    }
    let mut q=tx.prepare("SELECT gap_id,commit_version,payload_json FROM recording_gaps WHERE session_id=?1
        AND json_extract(payload_json,'$.fromMs')<?3 AND json_extract(payload_json,'$.toMs')>?2 ORDER BY gap_id")?;
    let mut rows = q.query(rusqlite::params![session, day.from_ms, day.to_ms])?;
    while let Some(r) = rows.next()? {
        let g: GapEvidence = serde_json::from_str(&r.get::<_, String>(2)?)?;
        if g.session_id != session || g.gap_id != r.get::<_, String>(0)? {
            return Err("gap receipt ID mismatch".into());
        }
        let reason = serde_json::to_value(g.reason)?;
        for (series, segment) in &segments {
            day.gaps.push(c::Gap {
                series_id: (*series).into(),
                segment_id: (*segment).into(),
                session_id: session.into(),
                gap_id: g.gap_id.clone(),
                commit_version: r.get::<_, i64>(1)?.try_into()?,
                clock_epoch: g.clock_epoch.clone(),
                from_ms: g.from_ms.max(day.from_ms),
                to_ms: g.to_ms.min(day.to_ms),
                observed_at_ms: g.observed_at_ms,
                reason: reason.as_str().ok_or("invalid gap reason")?.into(),
            });
        }
    }
    Ok(())
}

fn enum_value<T: DeserializeOwned>(v: impl serde::Serialize) -> Result<T> {
    variant(serde_json::to_value(v)?.as_str().ok_or("invalid enum")?)
}
