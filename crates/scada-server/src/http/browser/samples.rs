use super::{alarm_display, overview};
use crate::{core::Shared, ServerError};
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub(crate) struct Frame {
    pub number: u64,
    pub data: Value,
    // A missing delta requests a full frame on a change of origin.
    pub changes: Option<Value>,
}

pub(crate) struct Samples {
    pub period: Duration,
    last: Mutex<Option<(Instant, Arc<Frame>)>>,
}

impl std::fmt::Debug for Samples {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Samples")
            .field("period", &self.period)
            .finish_non_exhaustive()
    }
}

impl Default for Samples {
    fn default() -> Self {
        let ms = std::env::var("SCADA_BROWSER_SAMPLE_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(200)
            .clamp(50, 5000);
        Self {
            period: Duration::from_millis(ms),
            last: Mutex::default(),
        }
    }
}

impl Samples {
    pub fn read(&self, shared: &Shared) -> Result<Arc<Frame>, ServerError> {
        let mut last = self.last.lock().unwrap();
        if let Some((at, frame)) = &*last {
            if at.elapsed() < self.period {
                return Ok(frame.clone());
            }
        }
        let status = shared.status()?;
        let mut data = json!({"instanceId":status.instance_id,"hubGeneration":status.hub.generation,"overview":overview(shared)?});
        if let Some(view) = shared.browser_view.get() {
            data["hasProject"] = json!(true);
            if let Some((state, snapshot)) = shared.browser_alarm_display()? {
                data["alarmDisplay"] =
                    alarm_display(&state, snapshot.as_ref(), &shared.alarm_texts_in_use());
            }
            if status.hub.state == crate::HubLinkState::Connected && status.hub.hub_id.is_some() {
                let origin = json!({"instanceId":status.instance_id,"generation":status.hub.generation,"hubId":status.hub.hub_id});
                data["display"] = (view.read)()
                    .filter(|d| d["hub"] == origin)
                    .unwrap_or_default();
            }
        }
        let now = Instant::now();
        if let Some((at, frame)) = last.as_mut() {
            if frame.data == data {
                *at = now;
                return Ok(frame.clone());
            }
        }
        let previous = last.as_ref().map(|(_, f)| f);
        let changes = previous.filter(|f| same_origin(&f.data, &data)).map(|f| {
            let mut edits = Vec::new();
            diff(&f.data, &data, &mut Vec::new(), &mut edits);
            Value::Array(edits)
        });
        let frame = Arc::new(Frame {
            number: previous.map_or(1, |f| f.number + 1),
            data,
            changes,
        });
        *last = Some((now, frame.clone()));
        Ok(frame)
    }
}

fn same_origin(a: &Value, b: &Value) -> bool {
    [
        "/instanceId",
        "/hubGeneration",
        "/display/hub",
        "/display/text/projectId",
        "/display/text/projectRevision",
    ]
    .iter()
    .all(|p| a.pointer(p) == b.pointer(p))
}

// Each edit is [path,value] for replacement (including null), or [path] for deletion.
fn diff(a: &Value, b: &Value, path: &mut Vec<Value>, edits: &mut Vec<Value>) {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in b {
                path.push(json!(k));
                if let Some(old) = a.get(k) {
                    diff(old, v, path, edits);
                } else {
                    edits.push(json!([path, v]));
                }
                path.pop();
            }
            for k in a.keys().filter(|k| !b.contains_key(*k)) {
                path.push(json!(k));
                edits.push(json!([path]));
                path.pop();
            }
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
            for (i, (old, new)) in a.iter().zip(b).enumerate() {
                path.push(json!(i));
                diff(old, new, path, edits);
                path.pop();
            }
        }
        _ if a != b => edits.push(json!([path, b])),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incremental_updates_distinguish_removal_null_and_slot_changes() {
        let a = json!({"values":{"a":1,"b":2},"slots":[true,false]});
        let b = json!({"values":{"a":null},"slots":[true,true]});
        let mut edits = vec![];
        diff(&a, &b, &mut vec![], &mut edits);
        assert_eq!(edits.len(), 3);
        for edit in [
            json!([["values", "a"], null]),
            json!([["values", "b"]]),
            json!([["slots", 1], true]),
        ] {
            assert!(edits.contains(&edit));
        }
    }
}
