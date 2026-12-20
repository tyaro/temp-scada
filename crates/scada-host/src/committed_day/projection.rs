//! Recover the application actually activated at each session boundary in one SQLite snapshot.
use super::{
    seal::{check_slots, DayEvidence},
    *,
};
use scada_historian::store::{
    evidence::PlanRef,
    recording_plan::{RecordingMapping, RecordingPlanReceipt, RegisterMappingRequest},
};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) fn project_segments(
    tx: &Transaction<'_>,
    req: &mut Request,
    project_plan: &str,
) -> Result<Vec<(Day, DayEvidence)>> {
    let (from, to) = req.bounds()?;
    if i128::from(to) > SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as i128 {
        return Err("day has not ended".into());
    }
    let untimed:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM sessions LEFT JOIN session_evidence USING(session_id) WHERE start_ms IS NULL)",[],|r|r.get(0))?;
    if untimed {
        return Err("session time coverage is unknown".into());
    }
    // A wall-clock reversal can place the interrupted writer entirely after the
    // target in wall time, even though it owned the store before that day's run.
    if tx.prepare("SELECT 1 FROM sessions i JOIN session_evidence ie ON ie.session_id=i.session_id
        WHERE i.state='interrupted' AND (ie.end_ms IS NOT NULL OR (ie.start_ms>=?2 AND EXISTS (
            SELECT 1 FROM sessions s JOIN session_evidence e USING(session_id)
            WHERE s.begin_commit>i.begin_commit AND e.start_ms<?2 AND (e.end_ms IS NULL OR e.end_ms>?1))))")?
        .exists([from,to])? {
        return Err("interrupted session clock order contradicts the day".into());
    }
    let mut query=tx.prepare("SELECT session_id,state,start_ms,end_ms,clock_epoch FROM sessions JOIN session_evidence USING(session_id)
        WHERE start_ms<?2 AND (end_ms IS NULL OR end_ms>?1) ORDER BY start_ms,session_id")?;
    let mut rows = query.query([from, to])?;
    let mut segments: Vec<(Day, DayEvidence)> = Vec::new();

    let mut next = from;
    while let Some(row) = rows.next()? {
        req.session_id = row.get(0)?;
        let start: i64 = row.get(2)?;
        if row.get_ref(1)?.as_str()? == "interrupted" && row.get::<_, Option<i64>>(3)?.is_none() {
            if interrupted_before(tx, &req.session_id, from)? {
                continue;
            }
            return Err(format!("day seal deferred: interrupted session {} has insufficient stop or successor evidence before day start", req.session_id).into());
        }
        let begin = start.max(from);
        let end = row
            .get::<_, Option<i64>>(3)?
            .ok_or("unclosed session")?
            .min(to);
        if row.get_ref(1)?.as_str()? != "closed" || begin != next || end <= begin {
            return Err("session partition incomplete or overlapping".into());
        }
        let epoch = row.get_ref(4)?.as_str()?;
        let (plan, mapping_revision, mappings) =
            session_layout(tx, &req.session_id, project_plan, start, epoch)?;
        req.mapping_version = mapping_revision;
        let (mut a, mut e) = snapshot(tx, req)?;
        for d in [&mut a, &mut e] {
            if d.plan_id != plan.plan_id
                || d.plan_version != plan.revision
                || d.mappings != mappings
                || mappings.is_empty()
            {
                return Err("session plan or members changed".into());
            }
            check_slots(d, start, begin, end, epoch)?;
            d.unknown_coverage.clear();
            d.from_ms = begin;
            d.to_ms = end;
        }
        let window = c::SessionWindow {
            session_id: req.session_id.clone(),
            start_ms: start,
            end_ms: end,
        };
        if let Some((actual, expected)) = segments.last_mut().filter(|(prev, _)| {
            prev.plan_version == a.plan_version && prev.mapping_version == a.mapping_version
        }) {
            if actual.plan_id != a.plan_id || actual.mappings != a.mappings {
                return Err("conflicting session layout at the same revision".into());
            }
            append(actual, a);
            append(&mut expected.day, e);
            expected.windows.push(window);
        } else {
            segments.push((
                a,
                DayEvidence {
                    day: e,
                    windows: vec![window],
                },
            ));
        }
        next = end;
    }
    if next != to {
        return Err("day is incomplete".into());
    }
    for d in segments
        .iter_mut()
        .flat_map(|(day, expected)| [day, &mut expected.day])
    {
        d.observations.sort_by(|a, b| {
            a.commit_version
                .cmp(&b.commit_version)
                .then_with(|| a.series_id.cmp(&b.series_id))
        });
        d.gaps.sort_by(|a, b| {
            a.commit_version
                .cmp(&b.commit_version)
                .then_with(|| a.series_id.cmp(&b.series_id))
        });
        d.session_members.sort_by(|a, b| {
            a.session_id
                .cmp(&b.session_id)
                .then_with(|| a.series_id.cmp(&b.series_id))
        });
    }
    Ok(segments)
}

// A clock observation made after the failed step, followed by a distinct
// committed activation, bounds the old writer. Neither is an inferred end.
pub(super) fn interrupted_before(
    tx: &Transaction<'_>,
    session: &str,
    midnight: i64,
) -> Result<bool> {
    if !tx
        .prepare(
            "SELECT 1 FROM sqlite_schema WHERE type='table' AND name='recording_stopped_clocks'",
        )?
        .exists([])?
    {
        return Ok(false);
    }
    let valid = tx
        .prepare(include_str!("interrupted_before.sql"))?
        .exists(rusqlite::params![session, midnight])?;
    Ok(valid)
}

// Use the immutable application selected by the session-begin commit. The current
// plan/mapping heads may already belong to tomorrow, even for a single-version day.
fn session_layout(
    tx: &Transaction<'_>,
    session: &str,
    project_plan: &str,
    start: i64,
    epoch: &str,
) -> Result<(PlanRef, u64, Vec<Mapping>)> {
    use scada_historian::store::recording_plan::RecordingActivationReceipt;
    let (activation, application, resolution, registration): (String, String, String, String) = tx.query_row(
        "SELECT x.receipt_json,a.receipt_json,a.resolved_json,m.request_json FROM recording_activations x
         JOIN sessions s ON s.session_id=x.session_id AND s.begin_commit=x.commit_version
         JOIN recording_plan_applications a ON a.applied_revision=x.applied_revision
           AND a.mapping_revision=x.mapping_revision AND a.plan_id=?2
         JOIN recording_mapping_revisions m ON m.mapping_revision=x.mapping_revision
           AND m.commit_version<a.commit_version AND a.commit_version<x.commit_version
         JOIN recording_desired_definitions d ON d.plan_id=a.plan_id AND d.revision=a.desired_revision
           AND d.desired_hash=json_extract(a.receipt_json,'$.desiredHash')
         WHERE x.session_id=?1 AND x.clock_epoch=?3
           AND x.applied_revision=json_extract(x.receipt_json,'$.appliedRevision')
           AND x.mapping_revision=json_extract(x.receipt_json,'$.mappingRevision')
           AND x.commit_version=json_extract(x.receipt_json,'$.commitVersion')",
        rusqlite::params![session, project_plan, epoch],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let active: RecordingActivationReceipt = serde_json::from_str(&activation)?;
    let applied: RecordingPlanReceipt = serde_json::from_str(&application)?;
    if !applied.enabled
        || applied.desired_plan_id != project_plan
        || active.plan != applied.plan
        || active.applied_revision != applied.applied_revision
        || Some(active.mapping_revision) != applied.mapping_revision
        || active.resolved_config_hash != applied.resolved_config_hash
        || active.start.at_ms != start
        || active.start.clock_epoch != epoch
        || active.spec.session_id != session
        || applied.commit_version >= active.commit_version
    {
        return Err("session activation differs from applied plan".into());
    }
    let mapped: RecordingMapping = serde_json::from_str(&resolution)?;
    let registered: RegisterMappingRequest = serde_json::from_str(&registration)?;
    if mapped != registered.mapping {
        return Err("resolved plan differs from historical mapping".into());
    }
    let mut mappings = mapped
        .members
        .into_iter()
        .map(|m| mapping(m.identity))
        .collect::<Result<Vec<_>>>()?;
    mappings.sort_by(|a, b| a.series_id.cmp(&b.series_id));
    let mut activated = active
        .spec
        .members
        .into_iter()
        .map(mapping)
        .collect::<Result<Vec<_>>>()?;
    activated.sort_by(|a, b| a.series_id.cmp(&b.series_id));
    if mappings != activated {
        return Err("activation membership differs from mapping".into());
    }
    Ok((active.plan, active.mapping_revision, mappings))
}

fn append(day: &mut Day, other: Day) {
    day.to_ms = other.to_ms;
    day.observations.extend(other.observations);
    day.session_members.extend(other.session_members);
    day.gaps.extend(other.gaps);
}
