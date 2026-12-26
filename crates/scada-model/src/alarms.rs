//! Project 直下の `alarms`（警報の定義）の検査。仕様: docs/design/runtime/alarm-stage3-design.md §3
//!
//! 形（必須の欄・値の範囲・タグの外部名の形式・delay の上限）は schema が受け持ち、ここでは
//! 限界の順序、deadband と限界の差、id と名前の重複、種別・表・区分の参照を確かめる。タグの型はタグ一覧が要るので
//! Designer（TS）の編集のときだけ確かめる。
//!
//! delay の上限 600000 ms は `scada-alarm` の `MAX_DELAY_MS` と同じ値を schema に置く。
//! `scada-alarm` は後で Project の定義を読む側になるので、model から alarm へは依存しない。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

/// JavaScript の Number.MAX_SAFE_INTEGER（2^53 − 1）。これを超える整数は f64 で正確に持てない。
const MAX_EXACT_LIMIT: f64 = 9_007_199_254_740_991.0;

/// 1 つの警報の、1 つの言語の訳。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlarmText {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// 写しの condition の id → 言語 → 訳。並びは id と言語の順に決まる。
pub type AlarmTexts = BTreeMap<String, BTreeMap<String, AlarmText>>;

/// 警報の定義から訳を取り出す（docs/design/runtime/alarm-translation.md §3.1・§6）。
/// bit は定義の id、上下限は `<id>:<限界>` ごと。原文のメッセージが無いところは、原文と
/// 同じく名前（上下限は「名前 + 限界の記号」）がメッセージを兼ねるので、その訳を入れる。
/// 訳の無い定義は入れない。検査済みの Project の定義を渡すこと。
pub fn alarm_texts<'a>(definitions: impl IntoIterator<Item = &'a Value>) -> AlarmTexts {
    let mut texts = AlarmTexts::new();
    for definition in definitions {
        let Some(id) = definition["id"].as_str() else {
            continue;
        };
        let names = translations(definition, "nameTranslations");
        let mut add = |id: String, row: &Value, label: Option<&str>| {
            let mut locales = BTreeMap::<String, AlarmText>::new();
            for (locale, name) in &names {
                let text = locales.entry(locale.clone()).or_default();
                if row.get("message").is_none() {
                    text.message = Some(match label {
                        Some(label) => format!("{name} {label}"),
                        None => name.clone(),
                    });
                }
                text.name = Some(name.clone());
            }
            for (locale, message) in translations(row, "messageTranslations") {
                locales.entry(locale).or_default().message = Some(message);
            }
            if !locales.is_empty() {
                texts.insert(id, locales);
            }
        };
        if definition["source"]["kind"] == "threshold" {
            for (key, label) in [("hh", "HH"), ("h", "H"), ("l", "L"), ("ll", "LL")] {
                let row = &definition["source"]["limits"][key];
                if !row.is_null() {
                    add(format!("{id}:{key}"), row, Some(label));
                }
            }
        } else {
            add(id.to_owned(), definition, None);
        }
    }
    texts
}

fn translations(definition: &Value, field: &str) -> Vec<(String, String)> {
    let map = definition.get(field).and_then(Value::as_object);
    map.into_iter()
        .flatten()
        .filter_map(|(locale, text)| Some((locale.clone(), text.as_str()?.to_owned())))
        .collect()
}

pub(crate) fn validate(project: &Value) -> Result<(), String> {
    validate_badges(project)?;
    validate_labels(&project["alarms"])?;
    let Some(definitions) = project["alarms"]["definitions"].as_array() else {
        return Ok(());
    };
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    for definition in definitions {
        if !ids.insert(definition["id"].as_str().unwrap()) {
            return Err("警報の定義の id が重複しています".into());
        }
        if !names.insert(definition["name"].as_str().unwrap()) {
            return Err("警報の名前が重複しています".into());
        }
        let source = &definition["source"];
        if source["kind"] == "threshold" {
            validate_limits(source)?;
        }
    }
    Ok(())
}

/// 使っている区分の項目の上限。種別（`class`）と合わせて、警報サーバーが受ける 16 個。
const MAX_ACTIVE_LABEL_KEYS: usize = 15;

/// 種別・表・区分の項目と、定義の `labels`。キーは大文字と小文字だけの違いも重複とする。
/// 「使わない」（`retired`）ものは、定義と表から指せない。
/// 仕様: docs/design/runtime/alarm-labels.md §4
fn validate_labels(alarms: &Value) -> Result<(), String> {
    let rows = |field: &str| alarms[field].as_array().map_or(&[][..], Vec::as_slice);
    let text = |row: &Value, field: &str| row[field].as_str().unwrap_or_default().to_owned();
    let unique = |rows: &[Value], field: &str, what: &str| {
        let mut seen = HashSet::new();
        let fresh = rows.iter().all(|row| {
            let value = text(row, field);
            seen.insert(match field {
                "key" => value.to_ascii_lowercase(),
                _ => value,
            })
        });
        match fresh {
            true => Ok(()),
            false => Err(format!("{what}が重複しています")),
        }
    };
    let active = |rows: &[Value]| -> HashSet<String> {
        rows.iter()
            .filter(|row| row["retired"] != true)
            .map(|row| text(row, "key"))
            .collect()
    };
    let (classes, tables, keys) = (rows("classes"), rows("tables"), rows("labelKeys"));
    unique(classes, "key", "警報の種別のキー")?;
    unique(classes, "name", "警報の種別の名前")?;
    unique(keys, "key", "警報の区分のキー")?;
    unique(keys, "name", "警報の区分の名前")?;
    unique(tables, "id", "警報の表の id")?;
    unique(tables, "name", "警報の表の名前")?;
    if keys
        .iter()
        .any(|row| text(row, "key").eq_ignore_ascii_case("class"))
    {
        return Err("「class」は警報の種別のキーなので、区分のキーには使えません".into());
    }
    let (classes, keys) = (active(classes), active(keys));
    if keys.len() > MAX_ACTIVE_LABEL_KEYS {
        return Err(format!(
            "警報の区分の項目は {MAX_ACTIVE_LABEL_KEYS} 個までです（「使わない」ものを除く）"
        ));
    }
    let known_class = |key: &str| match classes.contains(key) {
        true => Ok(()),
        false => Err(format!("警報の種別「{key}」がないか、使わない種別です")),
    };
    for class in tables
        .iter()
        .filter_map(|table| table["classes"].as_array())
        .flatten()
    {
        known_class(class.as_str().unwrap_or_default())?;
    }
    for (key, value) in rows("definitions")
        .iter()
        .filter_map(|definition| definition["labels"].as_object())
        .flatten()
    {
        if key == "class" {
            known_class(value.as_str().unwrap_or_default())?;
        } else if !keys.contains(key) {
            return Err(format!("警報の区分「{key}」がないか、使わない区分です"));
        }
    }
    Ok(())
}

/// 警報の小札が指す定義と限界が Project にあること。しきい値の定義なら限界が必須で、
/// その限界が定義にあること。bit の定義なら限界を持たない。小札は画面の直下にだけ置ける
/// （Symbol 定義の中は schema が拒む）。仕様: docs/design/graphics/alarm-badge.md
///
/// 同じループで、数値の Text の `alarmColor` が指す定義が Project にあることも確かめる。
/// 定義の種類・限界・`enabled`・タグの一致は問わない。仕様: docs/design/graphics/alarm-value-color.md
fn validate_badges(project: &Value) -> Result<(), String> {
    let empty = Vec::new();
    let definitions = project["alarms"]["definitions"]
        .as_array()
        .unwrap_or(&empty);
    for screen in project["screens"].as_array().unwrap() {
        for object in screen["objects"].as_array().unwrap() {
            let shape = &object["shape"];
            if shape["type"] == "text" {
                if let Some(alarm_id) = shape.get("alarmColor").map(|color| &color["alarmId"]) {
                    if !definitions
                        .iter()
                        .any(|definition| &definition["id"] == alarm_id)
                    {
                        return Err("数値の警報の色が指す警報の定義が見つかりません".into());
                    }
                }
                continue;
            }
            if shape["type"] != "alarmBadge" {
                continue;
            }
            let definition = definitions
                .iter()
                .find(|definition| definition["id"] == shape["alarmId"])
                .ok_or("警報の小札が指す警報の定義が見つかりません")?;
            let source = &definition["source"];
            match (source["kind"].as_str(), shape["limit"].as_str()) {
                (Some("threshold"), None) => {
                    return Err(
                        "しきい値の警報を指す小札には限界（HH・H・L・LL）を選んでください".into(),
                    );
                }
                (Some("threshold"), Some(limit)) if source["limits"][limit].is_null() => {
                    return Err("警報の小札が指す限界が警報の定義にありません".into());
                }
                (Some("bit"), Some(_)) => {
                    return Err("bit の警報を指す小札には限界を付けられません".into());
                }
                _ => {}
            }
        }
    }
    Ok(())
}

/// HH ≥ H > L ≥ LL、値が有限、上下の限界を両方持つなら deadband < 最も低い上の限界 − 最も高い下の限界。
fn validate_limits(source: &Value) -> Result<(), String> {
    let limit = |key: &str| source["limits"][key]["value"].as_f64();
    let values = [limit("hh"), limit("h"), limit("l"), limit("ll")];
    if values.iter().flatten().any(|value| !value.is_finite()) {
        return Err("警報の限界の値は有限の数にしてください".into());
    }
    // i64・u64 のタグでも限界が丸められずに保存・比較されるよう、±(2^53 − 1) に収める。
    if values
        .iter()
        .flatten()
        .any(|value| value.abs() > MAX_EXACT_LIMIT)
    {
        return Err(format!(
            "警報の限界の値は ±{MAX_EXACT_LIMIT} の範囲にしてください"
        ));
    }
    let [hh, h, l, ll] = values;
    let upper = h.or(hh);
    let lower = l.or(ll);
    let disordered = matches!((hh, h), (Some(a), Some(b)) if a < b)
        || matches!((l, ll), (Some(a), Some(b)) if a < b)
        || matches!((upper, lower), (Some(a), Some(b)) if a <= b);
    if disordered {
        return Err("警報の限界は HH ≥ H > L ≥ LL の順にしてください".into());
    }
    if let (Some(deadband), Some(upper), Some(lower)) = (source["deadband"].as_f64(), upper, lower)
    {
        if deadband >= upper - lower {
            return Err("警報の deadband は上の限界と下の限界の差より小さくしてください".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::Project;
    use serde_json::Value;

    #[test]
    fn shared_alarm_badge_contract() {
        let base: Value =
            serde_json::from_str(include_str!("../../../examples/process.project.json")).unwrap();
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../examples/alarm-badge-cases.json")).unwrap();
        for case in cases {
            let mut input = base.clone();
            if let Some(alarms) = case.get("alarms") {
                input["alarms"] = alarms.clone();
            }
            input
                .pointer_mut(case["target"].as_str().unwrap())
                .unwrap()
                .as_array_mut()
                .unwrap()
                .push(case["object"].clone());
            let parsed = Project::from_json(&input.to_string());
            assert_eq!(
                parsed.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{} {:?}",
                case["name"],
                parsed.as_ref().err()
            );
            if let (Err(message), Some(error)) = (&parsed, case["error"].as_str()) {
                assert!(message.contains(error), "{} {message}", case["name"]);
            }
            if let Ok(project) = parsed {
                assert_eq!(
                    Project::from_json(&project.to_json()).unwrap().0,
                    project.0,
                    "{}",
                    case["name"]
                );
            }
        }
    }

    /// 数値の Text の警報の色。仕様: docs/design/graphics/alarm-value-color.md
    #[test]
    fn shared_alarm_value_color_contract() {
        let base: Value =
            serde_json::from_str(include_str!("../../../examples/process.project.json")).unwrap();
        let cases: Vec<Value> = serde_json::from_str(include_str!(
            "../../../examples/alarm-value-color-cases.json"
        ))
        .unwrap();
        for case in cases {
            let mut input = base.clone();
            if let Some(alarms) = case.get("alarms") {
                input["alarms"] = alarms.clone();
            }
            input
                .pointer_mut(case["target"].as_str().unwrap())
                .unwrap()
                .as_array_mut()
                .unwrap()
                .push(case["object"].clone());
            let parsed = Project::from_json(&input.to_string());
            assert_eq!(
                parsed.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{} {:?}",
                case["name"],
                parsed.as_ref().err()
            );
            if let (Err(message), Some(error)) = (&parsed, case["error"].as_str()) {
                assert!(message.contains(error), "{} {message}", case["name"]);
            }
            if let Ok(project) = parsed {
                assert_eq!(
                    Project::from_json(&project.to_json()).unwrap().0,
                    project.0,
                    "{}",
                    case["name"]
                );
            }
        }
    }

    /// 帯は指す定義を持たず、画面の直下にだけ置ける（Symbol 定義の中は schema が拒む）。
    /// 仕様: docs/design/graphics/alarm-banner.md
    #[test]
    fn shared_alarm_banner_contract() {
        let base: Value =
            serde_json::from_str(include_str!("../../../examples/process.project.json")).unwrap();
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../examples/alarm-banner-cases.json"))
                .unwrap();
        for case in cases {
            let mut input = base.clone();
            match case.get("alarms") {
                Some(Value::Null) => {
                    input.as_object_mut().unwrap().remove("alarms");
                }
                Some(alarms) => input["alarms"] = alarms.clone(),
                None => {}
            }
            input
                .pointer_mut(case["target"].as_str().unwrap())
                .unwrap()
                .as_array_mut()
                .unwrap()
                .push(case["object"].clone());
            let parsed = Project::from_json(&input.to_string());
            assert_eq!(
                parsed.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{} {:?}",
                case["name"],
                parsed.as_ref().err()
            );
            if let Ok(project) = parsed {
                assert_eq!(
                    Project::from_json(&project.to_json()).unwrap().0,
                    project.0,
                    "{}",
                    case["name"]
                );
            }
        }
    }

    #[test]
    fn shared_alarm_definition_contract() {
        let base: Value = serde_json::from_str(include_str!(
            "../../../examples/read-presentation.project.json"
        ))
        .unwrap();
        let cases: Vec<Value> = serde_json::from_str(include_str!(
            "../../../examples/alarm-definition-cases.json"
        ))
        .unwrap();
        for case in cases {
            let mut input = base.clone();
            if !case["alarms"].is_null() {
                input["alarms"] = case["alarms"].clone();
            }
            if let Some(localization) = case.get("localization") {
                input["localization"] = localization.clone();
            }
            let version = case.get("schemaVersion").cloned();
            if let Some(version) =
                version.or_else(|| case.get("localization").map(|_| "0.38.0".into()))
            {
                input["manifest"]["schemaVersion"] = version.clone();
                input["manifest"]["minRuntimeVersion"] = version;
            }
            let parsed = Project::from_json(&input.to_string());
            assert_eq!(
                parsed.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{} {:?}",
                case["name"],
                parsed.as_ref().err()
            );
            if let (Err(message), Some(error)) = (&parsed, case["error"].as_str()) {
                assert!(message.contains(error), "{} {message}", case["name"]);
            }
            if let Ok(project) = parsed {
                assert_eq!(
                    Project::from_json(&project.to_json()).unwrap().0,
                    project.0,
                    "{}",
                    case["name"]
                );
            }
        }
    }

    #[test]
    fn the_name_translation_is_the_message_too_only_without_an_own_message() {
        use super::alarm_texts;
        use serde_json::json;
        let definitions = [
            json!({ "id": "a", "name": "炉", "nameTranslations": { "en": "Furnace" } }),
            json!({ "id": "b", "name": "弁", "nameTranslations": { "en": "Valve" },
                    "message": "弁が閉じません" }),
            json!({ "id": "c", "name": "槽", "message": "満水",
                    "messageTranslations": { "en": "Full" } }),
            json!({ "id": "d", "name": "訳なし", "message": "原文だけ" }),
        ];
        assert_eq!(
            serde_json::to_value(alarm_texts(&definitions)).unwrap(),
            json!({
                "a": { "en": { "name": "Furnace", "message": "Furnace" } },
                "b": { "en": { "name": "Valve" } },
                "c": { "en": { "message": "Full" } },
            })
        );
    }

    #[test]
    fn a_limit_has_its_own_texts_and_its_label_completes_the_name() {
        use super::alarm_texts;
        use serde_json::json;
        let definitions = [
            json!({ "id": "t", "name": "温度", "nameTranslations": { "en": "Temperature" },
                "source": { "kind": "threshold", "tag": "T", "limits": {
                    "hh": { "value": 95, "severity": "high", "message": "異常高",
                            "messageTranslations": { "en": "Too hot" } },
                    "h": { "value": 90, "severity": "medium" },
                    "l": { "value": 10, "severity": "low", "message": "低め" } } } }),
            json!({ "id": "u", "name": "圧力",
                "source": { "kind": "threshold", "tag": "P", "limits": {
                    "h": { "value": 9, "severity": "low" },
                    "ll": { "value": 1, "severity": "high", "message": "異常低",
                            "messageTranslations": { "en": "Too low" } } } } }),
        ];
        assert_eq!(
            serde_json::to_value(alarm_texts(&definitions)).unwrap(),
            json!({
                "t:hh": { "en": { "name": "Temperature", "message": "Too hot" } },
                "t:h": { "en": { "name": "Temperature", "message": "Temperature H" } },
                "t:l": { "en": { "name": "Temperature" } },
                "u:ll": { "en": { "message": "Too low" } },
            })
        );
    }
}
