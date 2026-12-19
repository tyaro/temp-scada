//! The applied definition as the engine runs it (S10b A2-3,
//! server-automation design §4.1). The apply (A2-1) checked its form; a
//! definition that cannot be read runs nothing.

use serde::Deserialize;

use super::ledger::AppliedDefinition;
use crate::error::{ErrorCode, ServerError};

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

/// Only that there is one, until the handshake's steps (A2-4).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub(crate) struct Handshake {}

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
    Write { target: String, value: Source },
    ShowScreen {},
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

    /// Whether the engine runs it. One with a handshake is not run before
    /// its steps are made (A2-4): the write alone, without the answer to
    /// the PLC, is not what was defined.
    pub(crate) fn runs(&self) -> bool {
        self.enabled && self.handshake.is_none()
    }
}

impl Definition {
    pub(crate) fn of(applied: AppliedDefinition) -> Result<Self, ServerError> {
        let automations = serde_json::from_value(applied.automations).map_err(|e| {
            ServerError::new(
                ErrorCode::ProfileCorrupt,
                format!("the applied automations cannot be read: {e}"),
            )
        })?;
        Ok(Self {
            revision: applied.revision,
            hub_id: applied.hub_id,
            project_id: applied.project_id,
            project_digest: applied.project_digest,
            automations,
        })
    }

    pub(crate) fn find(&self, id: &str) -> Option<&Automation> {
        self.automations.iter().find(|a| a.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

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
                assert_eq!(
                    automation.handshake.is_some(),
                    json.get("handshake").is_some()
                );
                let limit = json["limit"]["perMinute"].as_f64().unwrap_or(60.0);
                assert_eq!(f64::from(automation.per_minute()), limit);
                read += 1;
            }
        }
        assert!(read > 0);
    }
}
