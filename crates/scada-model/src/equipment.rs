use serde_json::Value;
use std::collections::{HashMap, HashSet};
pub(crate) fn validate<'a>(project: &'a Value, ids: &mut HashSet<&'a str>) -> Result<(), String> {
    let mut types = HashMap::new();
    for kind in project["equipmentTypes"].as_array().into_iter().flatten() {
        let id = kind["id"].as_str().unwrap();
        if !ids.insert(id) {
            return Err("ID が重複しています".into());
        }
        types.insert(id, kind);
        let mut names = HashSet::new();
        for slot in kind["slots"].as_array().unwrap() {
            if !names.insert(slot["name"].as_str().unwrap()) {
                return Err("slot名が重複しています".into());
            }
            let mut matches = HashSet::new();
            for row in slot["stateDisplay"]["rows"]
                .as_array()
                .into_iter()
                .flatten()
            {
                // JSON 1.0 is a schema integer too, so compare by numeric value.
                if !matches.insert(row["match"].as_f64().unwrap() as i64) {
                    return Err("状態の行の値（ビット）が重複しています".into());
                }
            }
            validate_slot_write(&slot["write"])?;
            validate_slot_scale(slot)?;
        }
        validate_slot_faceplates(kind["slots"].as_array().unwrap())?;
        validate_slot_write_conditions(kind["slots"].as_array().unwrap())?;
    }
    let equipment_ids: HashSet<_> = project["equipment"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|item| item["id"].as_str().unwrap())
        .collect();
    for owner in project["screens"]
        .as_array()
        .unwrap()
        .iter()
        .chain(project["symbols"].as_array().unwrap())
    {
        for object in owner["objects"].as_array().unwrap() {
            if let Some(id) = object["shape"]["equipmentId"].as_str() {
                if !project["screens"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|screen| std::ptr::eq(screen, owner))
                {
                    return Err("共有定義に機器を関連付けできません".into());
                }
                if !equipment_ids.contains(id) {
                    return Err("関連付けた機器が見つかりません".into());
                }
            }
        }
    }
    let mut codes = HashSet::new();
    for equipment in project["equipment"].as_array().into_iter().flatten() {
        if !ids.insert(equipment["id"].as_str().unwrap()) {
            return Err("ID が重複しています".into());
        }
        if !codes.insert(equipment["code"].as_str().unwrap()) {
            return Err("機器番号が重複しています".into());
        }
        let Some(kind) = types.get(equipment["typeId"].as_str().unwrap()) else {
            return Err("機器種別が見つかりません".into());
        };
        let slots: HashSet<_> = kind["slots"]
            .as_array()
            .unwrap()
            .iter()
            .map(|slot| slot["name"].as_str().unwrap())
            .collect();
        let mut bound = HashSet::new();
        for binding in equipment["bindings"].as_array().unwrap() {
            let name = binding["slotName"].as_str().unwrap();
            if !slots.contains(name) {
                return Err("未宣言のslotです".into());
            }
            if !bound.insert(name) {
                return Err("slot割付が重複しています".into());
            }
        }
    }
    validate_table_equipment_slots(project, &types)
}

/// 画面直下の表のセルの `equipmentSlot`（#312 W3a）: 機器が台帳にあり、その種別に
/// slot があること。状態の色は bool・state の slot だけ（`slotBinding` のセルと同じ）。
/// Symbol 定義の中の表に置けないことは `Project::from_json` が確かめる。
fn validate_table_equipment_slots(
    project: &Value,
    types: &HashMap<&str, &Value>,
) -> Result<(), String> {
    for screen in project["screens"].as_array().unwrap() {
        for object in screen["objects"].as_array().unwrap() {
            let shape = &object["shape"];
            if shape["type"] != "table" {
                continue;
            }
            for cell in shape["cells"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|row| row.as_array().into_iter().flatten())
            {
                let Some(target) = cell.get("equipmentSlot") else {
                    continue;
                };
                let Some(equipment) = project["equipment"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|item| item["id"] == target["equipmentId"])
                else {
                    return Err("表のセルの機器が見つかりません".into());
                };
                let Some(slot) =
                    types
                        .get(equipment["typeId"].as_str().unwrap())
                        .and_then(|kind| {
                            kind["slots"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .find(|slot| slot["name"] == target["slotName"])
                        })
                else {
                    return Err("表のセルの機器の種別にslotがありません".into());
                };
                if cell.get("stateColors").is_some()
                    && slot["type"] != "bool"
                    && slot["type"] != "state"
                {
                    return Err("状態の色に従う指定にはboolかstateのslotが必要です".into());
                }
            }
        }
    }
    Ok(())
}

/// The schema fixes each button value's type by the slot type; this checks
/// what it cannot: the input range order and button values that repeat.
fn validate_slot_write(write: &Value) -> Result<(), String> {
    if let (Some(min), Some(max)) = (
        write["input"]["min"].as_f64(),
        write["input"]["max"].as_f64(),
    ) {
        if min > max {
            return Err("操作の入力の下限が上限より大きいです".into());
        }
    }
    let values: Vec<&Value> = write["buttons"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|button| &button["value"])
        .collect();
    for (index, value) in values.iter().enumerate() {
        // JSON 1 and 1.0 are the same number, so compare numbers by value.
        if values[..index].iter().any(|other| match (other, value) {
            (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
            (a, b) => a == b,
        }) {
            return Err("操作のボタンの値が重複しています".into());
        }
    }
    Ok(())
}

/// 2^53: the largest integer an f64 holds exactly. Scaled values stay under it
/// so the faceplate's integer arithmetic (docs/design/runtime/instrument-faceplate.md) is exact.
const MAX_SAFE: f64 = 9_007_199_254_740_992.0;

/// Fraction digits of the shortest round-trip decimal form. Rust's `{}` for
/// f64 is that form without an exponent, which matches the TS expansion of
/// `String(n)` (`1e-7` has 7, `1.5e3` has 0).
fn fraction_digits(x: f64) -> usize {
    format!("{x}").split_once('.').map_or(0, |(_, f)| f.len())
}

fn exceeds_safe(x: f64, decimals: i32) -> bool {
    (x * 10f64.powi(decimals)).abs() > MAX_SAFE
}

/// Checks `scale` and `write.input.step` (and their digits against
/// `scale.decimals`); the TS `validateSlotScale` matches it.
fn validate_slot_scale(slot: &Value) -> Result<(), String> {
    // `1.0` is an integer to the schema, so read it as a number, not `as_i64`.
    let decimals = slot["scale"]["decimals"]
        .as_f64()
        .filter(|d| d.fract() == 0.0 && (0.0..=6.0).contains(d))
        .map(|d| d as i32);
    if let Some(scale) = slot.get("scale").filter(|scale| scale.is_object()) {
        let (Some(min), Some(max)) = (scale["min"].as_f64(), scale["max"].as_f64()) else {
            return Err("表示の範囲が数ではありません".into());
        };
        if min >= max {
            return Err("表示の範囲の下限が上限以上です".into());
        }
        if decimals.is_some_and(|d| exceeds_safe(min, d) || exceeds_safe(max, d)) {
            return Err("表示の範囲が小数桁に対して大きすぎます".into());
        }
    }
    let input = &slot["write"]["input"];
    let step = input["step"].as_f64();
    if step.is_some() && decimals.is_none() {
        return Err("増減の刻みは表示の範囲の小数桁がある slot だけに付けられます".into());
    }
    let Some(decimals) = decimals else {
        return Ok(());
    };
    if !input.is_object() {
        return Ok(());
    }
    if step.is_some_and(|step| step <= 0.0) {
        return Err("増減の刻みは正の数にしてください".into());
    }
    for (name, value) in [
        ("下限", input["min"].as_f64()),
        ("上限", input["max"].as_f64()),
        ("刻み", step),
    ] {
        let Some(value) = value else { continue };
        if fraction_digits(value) > decimals as usize {
            return Err(format!("操作の入力の{name}が小数桁を超えています"));
        }
        if exceeds_safe(value, decimals) {
            return Err(format!("操作の入力の{name}が小数桁に対して大きすぎます"));
        }
    }
    // Compare in units of 10^-decimals: 0.3 - 0.1 in floats is below 0.2.
    if let (Some(step), Some(min), Some(max)) = (step, input["min"].as_f64(), input["max"].as_f64())
    {
        let units = |x: f64| (x * 10f64.powi(decimals)).round() as i64;
        if units(step) > units(max) - units(min) {
            return Err("増減の刻みが操作の入力の範囲より大きいです".into());
        }
    }
    Ok(())
}

/// Alarm and mode lamps together, per equipment type (instrument-faceplate §2).
const MAX_FACEPLATE_LAMPS: usize = 16;

/// Checks what the schema cannot see across slots: a marker names another
/// number slot with `scale` of the same type that is not a marker or hbar, at most one `badge` and one
/// `text`, and at most 16 lamps. The TS `validateSlotFaceplates` matches it.
fn validate_slot_faceplates(slots: &[Value]) -> Result<(), String> {
    let (mut badges, mut texts, mut lamps) = (0, 0, 0);
    for slot in slots {
        let faceplate = &slot["faceplate"];
        match faceplate["show"].as_str() {
            Some("badge") => badges += 1,
            Some("text") => texts += 1,
            Some("alarm" | "lamp") => lamps += 1,
            Some("marker") => {
                let on = faceplate["on"].as_str().unwrap_or_default();
                let target = slots.iter().find(|other| other["name"] == on);
                if on == slot["name"]
                    || !target.is_some_and(|t| {
                        // A marker or hbar slot draws no vertical bar, so a
                        // marker on it would never be drawn.
                        t["type"] == "number"
                            && t["scale"].is_object()
                            && !matches!(t["faceplate"]["show"].as_str(), Some("marker" | "hbar"))
                    })
                {
                    return Err(
                        "印を描く棒は、同じ種別の表示の範囲を持つ別の数値の slot（印・横の棒でないもの）にしてください"
                            .into(),
                    );
                }
            }
            _ => {}
        }
    }
    if badges > 1 {
        return Err("状態の札は機器種別に 1 つまでです".into());
    }
    if texts > 1 {
        return Err("制御の形式の文字は機器種別に 1 つまでです".into());
    }
    if lamps > MAX_FACEPLATE_LAMPS {
        return Err("警報とモードの灯は合わせて 16 個までです".into());
    }
    Ok(())
}

/// `write.when` (instrument-faceplate §2): the condition names another slot
/// of the same type, a state slot with distinct integers or a bool slot with
/// exactly one boolean. The schema bounds each value; this checks the pair
/// by the condition slot's type. The TS `validateSlotWriteConditions`
/// matches it.
fn validate_slot_write_conditions(slots: &[Value]) -> Result<(), String> {
    for slot in slots {
        let when = &slot["write"]["when"];
        if !when.is_object() {
            continue;
        }
        let name = when["slot"].as_str().unwrap_or_default();
        let target = slots.iter().find(|other| other["name"] == name);
        let Some(target) = target.filter(|_| name != slot["name"]) else {
            return Err(
                "書ける条件の slot は、同じ種別の別の状態か bool の slot にしてください".into(),
            );
        };
        let values = when["values"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let fits = match target["type"].as_str() {
            Some("state") => {
                let numbers: Vec<f64> = values.iter().filter_map(Value::as_f64).collect();
                numbers.len() == values.len()
                    && numbers.iter().all(|n| n.fract() == 0.0)
                    && numbers
                        .iter()
                        .enumerate()
                        .all(|(i, n)| !numbers[..i].contains(n))
            }
            Some("bool") => values.len() == 1 && values[0].is_boolean(),
            _ => {
                return Err(
                    "書ける条件の slot は、同じ種別の別の状態か bool の slot にしてください".into(),
                )
            }
        };
        if !fits {
            return Err("書ける条件の値が条件の slot の型と合いません（状態は重ならない整数、bool は true か false の 1 つ）".into());
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Wire read type. A `state` slot reads its integer word as `Number`.
pub enum EquipmentReadType {
    Bool,
    Number,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EquipmentReadBinding {
    pub equipment_id: String,
    pub slot_name: String,
    pub slot_type: EquipmentReadType,
    pub external_name: Option<String>,
}
impl crate::Project {
    /// Declared but unadopted slots are absent; adopted/unassigned slots keep None.
    pub fn equipment_read_bindings(&self) -> Vec<EquipmentReadBinding> {
        let types: HashMap<_, _> = self.0["equipmentTypes"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|kind| (kind["id"].as_str().unwrap(), kind))
            .collect();
        self.0["equipment"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|item| {
                let kind = types[item["typeId"].as_str().unwrap()];
                item["bindings"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(move |binding| {
                        let slot = kind["slots"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .find(|slot| slot["name"] == binding["slotName"])
                            .unwrap();
                        EquipmentReadBinding {
                            equipment_id: item["id"].as_str().unwrap().into(),
                            slot_name: binding["slotName"].as_str().unwrap().into(),
                            slot_type: if slot["type"] == "bool" {
                                EquipmentReadType::Bool
                            } else {
                                EquipmentReadType::Number
                            },
                            external_name: binding["externalName"].as_str().map(String::from),
                        }
                    })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decimals_written_as_1_0_count_as_an_integer() {
        // The schema's `integer` accepts `1.0`; serde_json keeps it a float.
        let slot = |input: &str| -> Value {
            serde_json::from_str(&format!(
                r#"{{"name":"sv","type":"number","direction":"read",
                    "scale":{{"min":0,"max":10,"decimals":1.0}},
                    "write":{{"label":"SV","input":{input}}}}}"#
            ))
            .unwrap()
        };
        assert_eq!(
            validate_slot_scale(&slot(r#"{"min":0,"max":10,"step":0.5}"#)),
            Ok(())
        );
        assert!(validate_slot_scale(&slot(r#"{"min":0.25,"max":10}"#)).is_err());
    }
    #[test]
    fn fraction_digits_expand_the_exponent() {
        for (value, digits) in [
            (1.0, 0),
            (1.5, 1),
            (0.25, 2),
            (1e-7, 7),
            (1.5e3, 0),
            (1.25e-3, 5),
            (1e21, 0),
            (-0.5, 1),
        ] {
            assert_eq!(fraction_digits(value), digits, "{value}");
        }
    }
    #[test]
    fn shared_contract_and_roundtrip() {
        for cases in [
            include_str!("../../../examples/equipment-cases.json"),
            include_str!("../../../examples/operation-cases.json"),
        ] {
            assert_shared_cases(cases);
        }
    }
    fn assert_shared_cases(cases: &str) {
        let cases: Value = serde_json::from_str(cases).unwrap();
        for case in cases.as_array().unwrap() {
            let mut project: Value =
                serde_json::from_str(include_str!("../../../examples/minimal.project.json"))
                    .unwrap();
            project["equipmentTypes"] = case["equipmentTypes"].clone();
            project["equipment"] = case["equipment"].clone();
            let result = crate::Project::from_json(&project.to_string());
            assert_eq!(
                result.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{}: {:?}",
                case["name"],
                result.err()
            );
        }
    }
    #[test]
    fn state_slot_reads_its_word_as_number() {
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/equipment-cases.json")).unwrap();
        let case = cases
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["name"] == "word state by value")
            .unwrap();
        let mut project: Value =
            serde_json::from_str(include_str!("../../../examples/minimal.project.json")).unwrap();
        project["equipmentTypes"] = case["equipmentTypes"].clone();
        project["equipment"] = case["equipment"].clone();
        let bindings = crate::Project::from_json(&project.to_string())
            .unwrap()
            .equipment_read_bindings();
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].slot_type, EquipmentReadType::Number);
    }
    #[test]
    fn adopted_unassigned_and_unadopted_are_distinct() {
        let project =
            crate::Project::from_json(include_str!("../../../examples/equipment.project.json"))
                .unwrap();
        let bindings = project.equipment_read_bindings();
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].slot_name, "running");
        assert_eq!(bindings[0].slot_type, EquipmentReadType::Bool);
        assert!(bindings[0].external_name.is_none());
        assert!(
            crate::Project::from_json(include_str!("../../../examples/minimal.project.json"))
                .unwrap()
                .equipment_read_bindings()
                .is_empty()
        );
    }
}

#[cfg(test)]
mod reference_tests {
    use serde_json::Value;
    #[test]
    fn shared_reference_contract() {
        let cases: Value = serde_json::from_str(include_str!(
            "../../../examples/equipment-reference-cases.json"
        ))
        .unwrap();
        for case in cases.as_array().unwrap() {
            let mut input: Value = serde_json::from_str(include_str!(
                "../../../examples/equipment-symbol.project.json"
            ))
            .unwrap();
            let node = input
                .pointer_mut(case["target"].as_str().unwrap())
                .unwrap()
                .as_object_mut()
                .unwrap();
            let key = case["key"].as_str().unwrap();
            if case["remove"] == true {
                node.remove(key);
            } else {
                node.insert(key.into(), case["value"].clone());
            }
            let result = crate::Project::from_json(&input.to_string());
            assert_eq!(
                result.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{}: {:?}",
                case["name"],
                result.err()
            );
        }
    }
}
