//! Project 直下の `automations`（server の自動の処理の定義）の検査。
//! 仕様: docs/design/runtime/server-automation.md §4.1・§4.2（S10b A1）
//!
//! 形（必須の欄・外部名の形式・周期と時間の範囲・処理の種類）は schema が受け持つ。まだ作らない
//! 処理の種類（`recipeWrite`）は schema が断る。ここでは id・名前の重複、
//! ハンドシェイクの付け先、タイマの周期と上限、表示の要求の画面、バッチ記録の列の重複、
//! ハンドシェイクのタグの共有と書込先を確かめる。タグの型は Hub のカタログが要るので [`validate_types`] に分ける（A2 の適用で呼ぶ）。
//! TS の `apps/banto-scada/src/lib/automations.ts` と同じ規則・同じ順・同じ文言。
//! 共通の契約: examples/automation-cases.json

use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// `limit` を省いたときの 1 分あたりの起動の上限（§4 の 9）。
pub const DEFAULT_PER_MINUTE: u64 = 60;

/// ある処理の書込先が、処理の合図のタグになっている（処理が処理を呼ぶ）ことの警告。断らない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationWarning {
    /// 書込む側の処理の id。
    pub automation_id: String,
    /// 書込先＝合図のタグの外部名。
    pub tag: String,
    /// そのタグを合図にする処理の id（書込む処理と同じこともある）。
    pub triggered_automation_id: String,
}

/// PLC が途中の値を読まずに比べられる見込みのある型。
const DONE_ID_TYPES: [&str; 4] = ["i16", "u16", "i32", "u32"];

fn list(project: &Value) -> &[Value] {
    project["automations"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn handshake_tags(automation: &Value) -> Vec<&str> {
    let Some(handshake) = automation.get("handshake") else {
        return Vec::new();
    };
    let mut tags = vec![automation["trigger"]["tag"].as_str().unwrap()];
    for key in ["done", "ng", "errorCode", "doneId"] {
        if let Some(tag) = handshake[key].as_str() {
            tags.push(tag);
        }
    }
    tags
}

fn write_target(automation: &Value) -> Option<&str> {
    let action = &automation["action"];
    (action["kind"] == "write").then(|| action["target"].as_str().unwrap())
}

fn batch_tags(automation: &Value) -> Vec<&str> {
    let action = &automation["action"];
    if action["kind"] != "batchRecord" {
        return Vec::new();
    }
    let values = action["values"].as_array().unwrap();
    let values = values.iter().map(|value| value["tag"].as_str().unwrap());
    values.chain(action["batchId"].as_str()).collect()
}

fn trigger_tag(automation: &Value) -> Option<&str> {
    automation["trigger"]["tag"].as_str()
}

/// schema の検査の後に呼ぶ。違反は最初の 1 件の文言。
pub(crate) fn validate(project: &Value) -> Result<(), String> {
    let automations = list(project);
    let screens: HashSet<&str> = project["screens"]
        .as_array()
        .unwrap()
        .iter()
        .map(|screen| screen["id"].as_str().unwrap())
        .collect();
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    for automation in automations {
        if !ids.insert(automation["id"].as_str().unwrap()) {
            return Err("処理の id が重複しています".into());
        }
        if !names.insert(automation["name"].as_str().unwrap()) {
            return Err("処理の名前が重複しています".into());
        }
        let trigger = &automation["trigger"];
        if automation.get("handshake").is_some() {
            if trigger["kind"] != "risingEdge" {
                return Err("ハンドシェイクは bit の立ち上がりの合図にだけ付けられます".into());
            }
            let tags = handshake_tags(automation);
            let distinct: HashSet<&str> = tags.iter().copied().collect();
            if distinct.len() != tags.len() {
                return Err(
                    "ハンドシェイクの要求・done・ng・errorCode・doneId は別々のタグにしてください"
                        .into(),
                );
            }
        }
        // schema の integer は 500.0・1e3 も受けるので、as_f64 で読んでから整数にする
        if let Some(period) = trigger["periodMs"].as_f64().map(|n| n as u64) {
            let per_minute = automation["limit"]["perMinute"]
                .as_f64()
                .map_or(DEFAULT_PER_MINUTE, |n| n as u64);
            let starts = 60_000u64.div_ceil(period);
            if starts > per_minute {
                return Err(format!(
                    "タイマの周期では 1 分に {starts} 回起動し、上限の {per_minute} 回を超えます"
                ));
            }
        }
        let action = &automation["action"];
        if action["kind"] == "showScreen" && automation.get("handshake").is_some() {
            return Err("画面の切替の処理にはハンドシェイクを付けられません".into());
        }
        if let Some(done_id) = automation["handshake"]["doneId"].as_str() {
            if action["kind"] != "batchRecord" {
                return Err("済んだ番号（doneId）はバッチ記録の処理にだけ付けられます".into());
            }
            // PLC が自分の書いた番号と比べると、いつも一致してしまう
            if automations.iter().any(|a| batch_tags(a).contains(&done_id)) {
                return Err(
                    "済んだ番号（doneId）に、バッチの識別や記録する値のタグは使えません".into(),
                );
            }
        }
        if action["kind"] == "showScreen" && !screens.contains(action["screenId"].as_str().unwrap())
        {
            return Err("表示の要求の画面が見つかりません".into());
        }
        if action["kind"] == "batchRecord" {
            if automation.get("handshake").is_none() {
                return Err("バッチ記録の処理にはハンドシェイクが必要です".into());
            }
            let mut columns = HashSet::new();
            for value in action["values"].as_array().unwrap() {
                let column = value["column"].as_str().unwrap();
                if !columns.insert(column) {
                    return Err(format!("バッチ記録の列が重複しています: {column}"));
                }
            }
        }
    }
    for (index, automation) in automations.iter().enumerate() {
        let others = automations
            .iter()
            .enumerate()
            .filter(move |(other, _)| *other != index)
            .map(|(_, other)| other);
        if automation.get("handshake").is_some() {
            let request = trigger_tag(automation).unwrap();
            if others
                .clone()
                .any(|other| trigger_tag(other) == Some(request))
            {
                return Err("要求のタグを 2 つの処理が使っています".into());
            }
            let other_tags: HashSet<&str> = others.clone().flat_map(handshake_tags).collect();
            if handshake_tags(automation)[1..]
                .iter()
                .any(|tag| other_tags.contains(tag))
            {
                return Err(
                    "ハンドシェイクの done・ng・errorCode・doneId を処理の間で共有しています"
                        .into(),
                );
            }
        }
        if let Some(target) = write_target(automation) {
            if automations
                .iter()
                .any(|other| handshake_tags(other).contains(&target))
            {
                return Err(
                    "書込先にハンドシェイクの要求・done・ng・errorCode・doneId のタグは使えません"
                        .into(),
                );
            }
        }
    }
    Ok(())
}

/// バッチ記録の処理の名前（最初の 1 件）。無効の処理も数える。まだ実行できない server が
/// 適用を断るのに使う。
pub fn first_batch_record(project: &Value) -> Option<&str> {
    list(project)
        .iter()
        .find(|automation| automation["action"]["kind"] == "batchRecord")
        .and_then(|automation| automation["name"].as_str())
}

/// 書込先が処理の合図のタグになっている組。書込む処理の順、その中は合図にする処理の順。
/// [`crate::Project::from_json`] の後に呼ぶ。
pub fn warnings(project: &Value) -> Vec<AutomationWarning> {
    let automations = list(project);
    let mut out = Vec::new();
    for writer in automations {
        let Some(target) = write_target(writer) else {
            continue;
        };
        for triggered in automations {
            if trigger_tag(triggered) == Some(target) {
                out.push(AutomationWarning {
                    automation_id: writer["id"].as_str().unwrap().into(),
                    tag: target.into(),
                    triggered_automation_id: triggered["id"].as_str().unwrap().into(),
                });
            }
        }
    }
    out
}

const NUMERIC_TYPES: [&str; 8] = ["i16", "u16", "i32", "u32", "i64", "u64", "f32", "f64"];
/// 2^53 − 1。64 bit の整数のタグへの定数はこの範囲に収める。
const MAX_EXACT: f64 = 9_007_199_254_740_991.0;

fn integer_range(data_type: &str) -> Option<(f64, f64)> {
    Some(match data_type {
        "i16" => (f64::from(i16::MIN), f64::from(i16::MAX)),
        "u16" => (0.0, f64::from(u16::MAX)),
        "i32" => (f64::from(i32::MIN), f64::from(i32::MAX)),
        "u32" => (0.0, f64::from(u32::MAX)),
        "i64" => (-MAX_EXACT, MAX_EXACT),
        "u64" => (0.0, MAX_EXACT),
        _ => return None,
    })
}

fn constant_fits(data_type: &str, constant: &Value) -> bool {
    if constant.is_boolean() {
        return data_type == "bit";
    }
    let value = constant.as_f64().unwrap();
    if let Some((min, max)) = integer_range(data_type) {
        return value.fract() == 0.0 && value >= min && value <= max;
    }
    match data_type {
        "f32" => value.abs() <= f64::from(f32::MAX),
        "f64" => value.is_finite(),
        _ => false,
    }
}

/// Hub のカタログ（外部名 → `data_type`。語彙は `bit`・`i16`〜`f64`・`string`）で
/// タグの型を確かめる。カタログに無いタグは断る。[`crate::Project::from_json`] の後
/// （A2 の適用のとき）に呼ぶ。違反は最初の 1 件の文言。
pub fn validate_types(project: &Value, catalog: &HashMap<String, String>) -> Result<(), String> {
    let lookup = |tag: &str| -> Result<&str, String> {
        catalog
            .get(tag)
            .map(String::as_str)
            .ok_or_else(|| format!("カタログにタグがありません: {tag}"))
    };
    for automation in list(project) {
        let trigger = &automation["trigger"];
        if let Some(tag) = trigger_tag(automation) {
            let data_type = lookup(tag)?;
            if trigger["kind"] == "valueChanged" {
                if !NUMERIC_TYPES.contains(&data_type) {
                    return Err(
                        "値の変化の合図には数値型（i16〜f64）のタグを指定してください".into(),
                    );
                }
            } else if data_type != "bit" {
                return Err(
                    "立ち上がり・立ち下がりの合図には bit 型のタグを指定してください".into(),
                );
            }
        }
        if let Some(handshake) = automation.get("handshake") {
            for key in ["done", "ng"] {
                if let Some(tag) = handshake[key].as_str() {
                    if lookup(tag)? != "bit" {
                        return Err(
                            "ハンドシェイクの done・ng には bit 型のタグを指定してください".into(),
                        );
                    }
                }
            }
            if let Some(tag) = handshake["errorCode"].as_str() {
                if integer_range(lookup(tag)?).is_none() {
                    return Err(
                        "ハンドシェイクの errorCode には整数型（i16〜u64）のタグを指定してください"
                            .into(),
                    );
                }
            }
        }
        let action = &automation["action"];
        if let Some(target) = write_target(automation) {
            let target_type = lookup(target)?;
            if let Some(constant) = action["value"].get("constant") {
                if !constant_fits(target_type, constant) {
                    return Err("書込みの定数が書込先のタグの型に合いません".into());
                }
            } else {
                let source_type = lookup(action["value"]["tag"].as_str().unwrap())?;
                let same = (source_type == "bit" && target_type == "bit")
                    || (NUMERIC_TYPES.contains(&source_type)
                        && NUMERIC_TYPES.contains(&target_type));
                if !same {
                    return Err("書込みの元のタグと書込先のタグの型が合いません".into());
                }
            }
        }
        if action["kind"] == "batchRecord" {
            let data_type = lookup(action["batchId"].as_str().unwrap())?;
            if data_type != "string" && integer_range(data_type).is_none() {
                return Err(
                    "バッチの識別には整数型（i16〜u64）か文字列のタグを指定してください".into(),
                );
            }
            if let Some(tag) = automation["handshake"]["doneId"].as_str() {
                let done_id = lookup(tag)?;
                if done_id != data_type || !DONE_ID_TYPES.contains(&done_id) {
                    return Err(
                        "済んだ番号（doneId）には、バッチの識別と同じ型で i16〜u32 のタグを指定してください"
                            .into(),
                    );
                }
            }
            for value in action["values"].as_array().unwrap() {
                lookup(value["tag"].as_str().unwrap())?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Project;

    fn base() -> Value {
        serde_json::from_str(include_str!(
            "../../../examples/read-presentation.project.json"
        ))
        .unwrap()
    }
    fn cases() -> Value {
        serde_json::from_str(include_str!("../../../examples/automation-cases.json")).unwrap()
    }

    #[test]
    fn shared_automation_project_contract() {
        for case in cases()["project"].as_array().unwrap() {
            let name = &case["name"];
            let mut input = base();
            input["automations"] = case["automations"].clone();
            let parsed = Project::from_json(&input.to_string());
            match case["expect"].as_str().unwrap() {
                "valid" => {
                    let project = parsed.unwrap_or_else(|e| panic!("{name}: {e}"));
                    let expected: Vec<AutomationWarning> = case["warnings"]
                        .as_array()
                        .map(Vec::as_slice)
                        .unwrap_or(&[])
                        .iter()
                        .map(|row| AutomationWarning {
                            automation_id: row["automationId"].as_str().unwrap().into(),
                            tag: row["tag"].as_str().unwrap().into(),
                            triggered_automation_id: row["triggeredAutomationId"]
                                .as_str()
                                .unwrap()
                                .into(),
                        })
                        .collect();
                    assert_eq!(warnings(project.as_value()), expected, "{name}");
                    assert_eq!(
                        Project::from_json(&project.to_json()).unwrap().as_value(),
                        project.as_value(),
                        "{name}"
                    );
                }
                "schema" => assert!(parsed.is_err(), "{name}"),
                "error" => assert_eq!(parsed.err().as_deref(), case["error"].as_str(), "{name}"),
                other => panic!("{name}: {other}"),
            }
        }
    }

    #[test]
    fn a_batch_record_holds_256_values() {
        let cases = cases();
        let case = cases["project"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["name"] == "batch record")
            .unwrap();
        let parse = |count: usize| {
            let mut input = base();
            input["automations"] = case["automations"].clone();
            input["automations"][0]["action"]["values"] = (0..count)
                .map(|n| serde_json::json!({ "column": format!("v{n}"), "tag": format!("PLC.V{n}") }))
                .collect();
            Project::from_json(&input.to_string())
        };
        let project = parse(256).unwrap();
        assert_eq!(first_batch_record(project.as_value()), Some("処理1"));
        assert!(parse(257).is_err());
    }

    #[test]
    fn shared_automation_type_contract() {
        for case in cases()["types"].as_array().unwrap() {
            let name = &case["name"];
            let mut input = base();
            input["automations"] = case["automations"].clone();
            let project =
                Project::from_json(&input.to_string()).unwrap_or_else(|e| panic!("{name}: {e}"));
            let catalog: HashMap<String, String> =
                serde_json::from_value(case["catalog"].clone()).unwrap();
            assert_eq!(
                validate_types(project.as_value(), &catalog)
                    .err()
                    .as_deref(),
                case["error"].as_str(),
                "{name}"
            );
        }
    }
}
