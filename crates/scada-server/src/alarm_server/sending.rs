//! The list sent to the alarm server ("送る列", design §4): from the saved
//! Project's `alarms.definitions`, the definitions the alarm server accepts
//! (for now `source.kind = "bit"` only, Q7), in their order, excluding the terminal-only buzzer policy and the translations.
//! The hash, the comparison with the applied version, the diff and the
//! `PUT` body are all made from this one list, so a Project that still has
//! threshold definitions compares equal after an apply.
//!
//! Public (#480 P6b-4a): the terminal's host picks the list from the saved
//! Project and hashes it here, so the list and its hash have one maker; the
//! server passes the hash through and the alarm server checks it.

use scada_model::alarms::{alarm_texts, AlarmTexts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::jcs::{definitions_hash, CanonicalError};
use super::texts::texts_hash;

/// The `source.kind` the alarm server accepts.
const SENT_SOURCE_KIND: &str = "bit";
/// What stays in the Project: the terminal-only buzzer policy and the
/// translated texts. The hash is of what is sent, so editing only a
/// translation is no change of the definitions (`alarm-translation.md` §2).
const NOT_SENT: [&str; 3] = ["ackOnSilence", "nameTranslations", "messageTranslations"];

/// A definition left out of the list (shown as "警報サーバー未対応のため適用
/// しません").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExcludedDefinition {
    /// Its position in `alarms.definitions` (from 0).
    pub index: usize,
    /// Its `id`, if it has a string one.
    pub id: Option<String>,
    /// Its `name`, if it has a string one.
    pub name: Option<String>,
}

/// The list to send and its hash.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendingList {
    /// The kept definitions without what stays in the Project ([`NOT_SENT`]).
    pub definitions: Vec<Value>,
    /// The position in `alarms.definitions` of each kept definition: the
    /// alarm server's `problems[].index` is a position in `definitions`,
    /// `indexes[index]` is the Project's row (#540 owner).
    pub indexes: Vec<usize>,
    /// The definitions left out, in order.
    pub excluded: Vec<ExcludedDefinition>,
    /// [`definitions_hash`] of `definitions`.
    pub hash: String,
    /// The translations of the kept definitions, by alarm id: applied to the
    /// server, never sent to the alarm server.
    pub texts: AlarmTexts,
    /// The hash of `texts`.
    pub texts_hash: String,
}

/// Why there is no list to send.
#[derive(Debug, Clone, PartialEq)]
pub enum SendingError {
    /// `alarms.definitions` is not an array.
    NotArray,
    /// No definition is accepted: the apply is refused.
    Empty { excluded: Vec<ExcludedDefinition> },
    /// A number of a kept definition has no canonical form.
    Canonical(CanonicalError),
}

impl std::fmt::Display for SendingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotArray => f.write_str("alarms.definitions is not an array"),
            Self::Empty { excluded } => write!(
                f,
                "no definition the alarm server accepts ({} left out)",
                excluded.len()
            ),
            Self::Canonical(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for SendingError {}

/// Picks the list to send from `alarms.definitions`.
pub fn sending_list(definitions: &Value) -> Result<SendingList, SendingError> {
    let Value::Array(all) = definitions else {
        return Err(SendingError::NotArray);
    };
    let mut kept = Vec::new();
    let mut indexes = Vec::new();
    let mut excluded = Vec::new();
    for (index, definition) in all.iter().enumerate() {
        let kind = definition
            .get("source")
            .and_then(|source| source.get("kind"))
            .and_then(Value::as_str);
        if kind == Some(SENT_SOURCE_KIND) {
            let mut sent = definition.clone();
            if let Some(fields) = sent.as_object_mut() {
                for key in NOT_SENT {
                    fields.remove(key);
                }
            }
            kept.push(sent);
            indexes.push(index);
        } else {
            excluded.push(ExcludedDefinition {
                index,
                id: definition
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                name: definition
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            });
        }
    }
    if kept.is_empty() {
        return Err(SendingError::Empty { excluded });
    }
    let hash = definitions_hash(&kept).map_err(SendingError::Canonical)?;
    let texts = alarm_texts(indexes.iter().map(|&index: &usize| &all[index]));
    let texts_hash = texts_hash(&texts);
    Ok(SendingList {
        definitions: kept,
        indexes,
        excluded,
        hash,
        texts,
        texts_hash,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn bit(id: &str) -> Value {
        json!({ "id": id, "name": "炉", "enabled": true, "severity": "high",
                "source": { "kind": "bit", "tag": "T1", "activeWhen": true } })
    }

    fn threshold(id: &str) -> Value {
        json!({ "id": id, "name": "温度", "enabled": true, "severity": "low",
                "source": { "kind": "threshold", "tag": "T2", "limits": [] } })
    }

    #[test]
    fn only_bit_definitions_are_sent_in_order_and_unchanged() {
        let definitions = json!([bit("a1"), threshold("t1"), bit("a2"), threshold("t2")]);
        let list = sending_list(&definitions).unwrap();
        assert_eq!(list.definitions, [bit("a1"), bit("a2")]);
        assert_eq!(list.indexes, [0, 2], "the Project rows of the sent list");
        assert_eq!(
            list.excluded,
            [
                ExcludedDefinition {
                    index: 1,
                    id: Some("t1".into()),
                    name: Some("温度".into())
                },
                ExcludedDefinition {
                    index: 3,
                    id: Some("t2".into()),
                    name: Some("温度".into())
                },
            ]
        );
        assert_eq!(
            list.hash,
            definitions_hash(&[bit("a1"), bit("a2")]).unwrap(),
            "the hash is of the sent list, not of every definition"
        );
    }

    #[test]
    fn terminal_buzzer_policy_does_not_change_the_upstream_payload_or_hash() {
        let original = bit("a");
        let mut local = original.clone();
        local["ackOnSilence"] = Value::Bool(true);
        let expected = sending_list(&Value::Array(vec![original])).unwrap();
        let actual = sending_list(&Value::Array(vec![local])).unwrap();
        assert_eq!(actual.definitions, expected.definitions);
        assert_eq!(actual.hash, expected.hash);
    }

    #[test]
    fn translations_do_not_change_the_upstream_payload_or_hash() {
        let mut original = bit("a");
        original["message"] = json!("故障");
        let mut translated = original.clone();
        translated["nameTranslations"] = json!({ "en": "Furnace" });
        translated["messageTranslations"] = json!({ "en": "Failed" });
        let mut edited = translated.clone();
        edited["messageTranslations"] = json!({ "en": "Has failed" });
        let list = |definition| sending_list(&json!([definition])).unwrap();
        let (expected, translated, edited) = (list(original), list(translated), list(edited));
        for other in [&translated, &edited] {
            assert_eq!(other.definitions, expected.definitions);
            assert_eq!(other.hash, expected.hash);
            assert_ne!(other.texts_hash, expected.texts_hash);
        }
        assert_ne!(translated.texts_hash, edited.texts_hash);
        assert!(expected.texts.is_empty());
    }

    #[test]
    fn the_upstream_sample_keeps_its_hash_through_the_list() {
        let definitions = json!([{ "id": "a1", "name": "炉", "enabled": true, "onDelayMs": 1000,
            "severity": "high", "source": { "kind": "bit", "tag": "T1", "activeWhen": true } },
            threshold("t1")]);
        assert_eq!(
            sending_list(&definitions).unwrap().hash,
            "a49738f4fe953633a60d2ecf783e51a32b582c9897398070a71e9e2ae9affef7"
        );
    }

    /// The labels are sent. The terminal's fingerprint of the same
    /// definition (`alarm-list.test.ts`) must give this hash too, or the
    /// automatic ACK on silence stops (#702).
    #[test]
    fn labels_are_sent_and_change_the_hash() {
        let labelled = json!({ "id": "a1", "name": "炉", "enabled": true, "onDelayMs": 1000,
            "severity": "high", "source": { "kind": "bit", "tag": "T1", "activeWhen": true },
            "labels": { "class": "major", "area": "A棟" } });
        let list = sending_list(&json!([labelled])).unwrap();
        assert_eq!(list.definitions, vec![labelled]);
        assert_eq!(
            list.hash,
            "76712b6ab9ef93558806bd746348de1fa101b75931ae36e521b5aca561fd083b"
        );
    }

    #[test]
    fn definitions_without_a_bit_source_are_left_out() {
        let definitions = json!([bit("a1"), { "id": "x", "source": {} }, 3, { "source": null }]);
        let list = sending_list(&definitions).unwrap();
        assert_eq!(list.definitions.len(), 1);
        let ids: Vec<_> = list.excluded.iter().map(|e| e.id.clone()).collect();
        assert_eq!(ids, [Some("x".into()), None, None]);
    }

    #[test]
    fn an_empty_list_is_refused() {
        assert_eq!(
            sending_list(&json!([threshold("t1")])),
            Err(SendingError::Empty {
                excluded: vec![ExcludedDefinition {
                    index: 0,
                    id: Some("t1".into()),
                    name: Some("温度".into())
                }]
            })
        );
        assert_eq!(
            sending_list(&json!([])),
            Err(SendingError::Empty {
                excluded: Vec::new()
            })
        );
        assert_eq!(
            sending_list(&json!({ "a1": bit("a1") })),
            Err(SendingError::NotArray)
        );
    }

    #[test]
    fn a_number_without_a_canonical_form_refuses_the_list() {
        let mut definition = bit("a1");
        definition["onDelayMs"] = json!(9_007_199_254_740_992_u64);
        assert!(matches!(
            sending_list(&json!([definition])),
            Err(SendingError::Canonical(_))
        ));
    }
}
