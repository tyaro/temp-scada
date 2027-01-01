//! The applied definition as the engine runs it (S10b A2-3,
//! server-automation design §4.1). The apply (A2-1) checked its form; a
//! definition that cannot be read runs nothing.

use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use super::batch_db::BatchTargets;
use super::ledger::{AppliedDefinition, HandshakeTags};
use crate::error::{ErrorCode, ServerError};
use crate::relay::same_hub_id;

/// One revision. A run keeps the one it started with to its end, so what it
/// writes is always of the definition it runs.
#[derive(Debug)]
pub(crate) struct Definition {
    pub revision: u64,
    /// The Hub the definition was checked against: it runs on no other.
    pub hub_id: String,
    pub project_id: String,
    pub project_digest: String,
    pub automations: Vec<Automation>,
    pub batch_targets: BatchTargets,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub(crate) struct Automation {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub trigger: Trigger,
    pub handshake: Option<Handshake>,
    pub action: Action,
    limit: Option<Limit>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Handshake {
    done: String,
    ng: Option<String>,
    error_code: Option<String>,
    done_id: Option<String>,
    request_off_timeout_ms: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum Trigger {
    RisingEdge {
        tag: String,
    },
    FallingEdge {
        tag: String,
    },
    ValueChanged {
        tag: String,
    },
    #[serde(rename_all = "camelCase")]
    Timer {
        period_ms: Option<f64>,
        at: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum Action {
    Write {
        target: String,
        value: Source,
    },
    ShowScreen {},
    #[serde(rename_all = "camelCase")]
    BatchRecord {
        command: String,
        batch_id: String,
        values: Vec<BatchColumn>,
    },
}

/// One measurement of a batch record.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub(crate) struct BatchColumn {
    pub column: String,
    pub tag: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Source {
    Constant(Constant),
    Tag(String),
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub(crate) enum Constant {
    Bool(bool),
    Num(f64),
}

// The schema's integers may be written `60.0` or `1e3`, so they are read
// as `f64`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Limit {
    per_minute: f64,
}

impl Trigger {
    pub(crate) fn tag(&self) -> Option<&str> {
        match self {
            Self::RisingEdge { tag } | Self::FallingEdge { tag } | Self::ValueChanged { tag } => {
                Some(tag)
            }
            Self::Timer { .. } => None,
        }
    }
}

impl Automation {
    /// The starts allowed within a minute (§4.10).
    pub(crate) fn per_minute(&self) -> u32 {
        let limit = self
            .limit
            .as_ref()
            .map_or(scada_model::automations::DEFAULT_PER_MINUTE as f64, |l| {
                l.per_minute
            });
        limit as u32
    }

    /// The request tag a stop is also kept by (§4.10): a handshake's only.
    pub(crate) fn request_tag(&self) -> Option<&str> {
        self.handshake.as_ref().and_then(|_| self.trigger.tag())
    }

    /// The tags of its handshake, for the open execution to keep (§4.9).
    pub(crate) fn handshake_tags(&self) -> Option<HandshakeTags> {
        let handshake = self.handshake.as_ref()?;
        Some(HandshakeTags {
            request: self.trigger.tag()?.to_owned(),
            done: handshake.done.clone(),
            ng: handshake.ng.clone(),
            error_code: handshake.error_code.clone(),
            done_id: handshake.done_id.clone(),
        })
    }

    /// How long the request may stay on after the result.
    pub(crate) fn request_off_timeout(&self) -> Option<Duration> {
        let timeout = self.handshake.as_ref()?.request_off_timeout_ms;
        Some(Duration::from_millis(timeout as u64))
    }

    /// Whether the engine runs it.
    pub(crate) fn runs(&self) -> bool {
        self.enabled
    }
}

impl Definition {
    pub(crate) fn of(applied: AppliedDefinition) -> Result<Self, ServerError> {
        let automations = Self::read(&applied.automations)?;
        Ok(Self {
            revision: applied.revision,
            hub_id: applied.hub_id,
            project_id: applied.project_id,
            project_digest: applied.project_digest,
            automations,
            batch_targets: applied.batch_targets,
        })
    }

    pub(super) fn read(automations: &Value) -> Result<Vec<Automation>, ServerError> {
        Vec::deserialize(automations).map_err(|e| {
            ServerError::new(
                ErrorCode::ProfileCorrupt,
                format!("the applied automations cannot be read: {e}"),
            )
        })
    }

    /// The request tags of `automations` that must be seen off before a
    /// request is taken (§4.2): those of an automation that did not run with
    /// this request in the definition before, or ran on another Hub.
    pub(crate) fn zero_first(
        before: Option<&Self>,
        automations: &Value,
        hub_id: &str,
    ) -> Result<Vec<String>, ServerError> {
        let before = before.filter(|before| same_hub_id(&before.hub_id, hub_id));
        let ran = |id: &str, request: &str| {
            before
                .and_then(|before| before.find(id))
                .is_some_and(|a| a.runs() && a.request_tag() == Some(request))
        };
        Ok(Self::read(automations)?
            .iter()
            .filter(|a| a.runs())
            .filter_map(|a| a.request_tag().map(|request| (&a.id, request)))
            .filter(|(id, request)| !ran(id, request))
            .map(|(_, request)| request.to_owned())
            .collect())
    }

    pub(crate) fn find(&self, id: &str) -> Option<&Automation> {
        self.automations.iter().find(|a| a.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_valid_definition_of_the_shared_contract_is_read() {
        let cases: Value =
            serde_json::from_str(include_str!("../../../../examples/automation-cases.json"))
                .unwrap();
        let mut read = 0;
        for case in cases["project"].as_array().unwrap() {
            if case["expect"] != "valid" {
                continue;
            }
            let automations: Vec<Automation> = serde_json::from_value(case["automations"].clone())
                .unwrap_or_else(|e| panic!("{}: {e}", case["name"]));
            for (automation, json) in automations
                .iter()
                .zip(case["automations"].as_array().unwrap())
            {
                assert_eq!(automation.trigger.tag(), json["trigger"]["tag"].as_str());
                let tags = automation.handshake_tags();
                let tag = |key: &str| json["handshake"][key].as_str();
                assert_eq!(tags.is_some(), json.get("handshake").is_some());
                if let Some(tags) = tags {
                    assert_eq!(Some(tags.done.as_str()), tag("done"));
                    assert_eq!(tags.ng.as_deref(), tag("ng"));
                    assert_eq!(tags.error_code.as_deref(), tag("errorCode"));
                    assert_eq!(tags.done_id.as_deref(), tag("doneId"));
                }
                let limit = json["limit"]["perMinute"].as_f64().unwrap_or(60.0);
                assert_eq!(f64::from(automation.per_minute()), limit);
                read += 1;
            }
        }
        assert!(read > 0);
    }
}
