//! The pure steps of the operation write: the request's shape (§4-1), the
//! resolution against the applied Project (§4-3, §3) and the catalog's type
//! and range table (§4.1, §4.2).
use banto_tagclient::{CatalogSnapshot, RequestedValue};
use serde_json::{json, Value};

use super::*;

pub(super) const PROJECT_ID: &str = "0199d300-0000-7000-8000-000000000000";
pub(super) const DIGEST: &str = "digest-1";
pub(super) const SCREEN: &str = "0199d301-0000-7000-8000-000000000001";
pub(super) const PLACEMENT: &str = "0199d301-0000-7000-8000-000000000047";
pub(super) const PUMP: &str = "0199d301-0000-7000-8000-000000000022";
pub(super) const OTHER_PUMP: &str = "0199d301-0000-7000-8000-000000000023";
pub(super) const COMMAND_TAG: &str = "WWT.P101.Command";
pub(super) const SPEED_TAG: &str = "WWT.P101.SpeedSp";
pub(super) const MODE_TAG: &str = "WWT.P101.Mode";

/// The demo Project with write slots on the pump type: `command` (bool
/// buttons), `speedSp` (number input 0–60 and a stop button at −1), `mode`
/// (state buttons) and `spare` (bound nowhere). The first pump binds all but
/// `spare`.
pub(super) fn project() -> scada_model::Project {
    let mut doc: Value =
        serde_json::from_str(include_str!("../../../../examples/demo-water.project.json")).unwrap();
    doc["manifest"]["projectId"] = json!(PROJECT_ID);
    let pump_type = doc["equipment"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == PUMP)
        .unwrap()["typeId"]
        .clone();
    let kind = doc["equipmentTypes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|kind| kind["id"] == pump_type)
        .unwrap();
    let slots = kind["slots"].as_array_mut().unwrap();
    slots.push(
        json!({"name": "command", "type": "bool", "direction": "read",
        "write": {"label": "運転指令", "buttons": [
            {"label": "運転", "value": true}, {"label": "停止", "value": false}]}}),
    );
    slots.push(
        json!({"name": "speedSp", "type": "number", "direction": "read",
        "write": {"label": "回転数 設定", "input": {"min": 0, "max": 60},
            "buttons": [{"label": "停止", "value": -1}]}}),
    );
    slots.push(json!({"name": "mode", "type": "state", "direction": "read",
        "stateDisplay": {"source": "value", "rows": [],
            "otherwise": {"text": "不明", "color": "#808080"}},
        "write": {"label": "運転モード", "buttons": [
            {"label": "手動", "value": 1}, {"label": "自動", "value": 2}]}}));
    slots.push(json!({"name": "spare", "type": "bool", "direction": "read",
        "write": {"label": "予備", "buttons": [{"label": "入", "value": true}]}}));
    let pump = doc["equipment"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|item| item["id"] == PUMP)
        .unwrap();
    let bindings = pump["bindings"].as_array_mut().unwrap();
    bindings.push(json!({"slotName": "command", "externalName": COMMAND_TAG}));
    bindings.push(json!({"slotName": "speedSp", "externalName": SPEED_TAG}));
    bindings.push(json!({"slotName": "mode", "externalName": MODE_TAG}));
    bindings.push(json!({"slotName": "spare", "externalName": null}));
    scada_model::Project::from_json(&doc.to_string()).unwrap()
}

pub(super) const GATED_TAG: &str = "WWT.P101.Gated";

/// [`project`] with two gated slots on the pump type (#311 F4a): `gated`
/// (number input 0–100, bound to [`GATED_TAG`]) written only while `mode`
/// reads 2 or 3, and `gatedSpare` (bound to [`GATED_TAG`] too) only while
/// the unadopted `spare` reads true.
pub(super) fn gated_project() -> scada_model::Project {
    let mut doc = project().as_value().clone();
    let pump_type = doc["equipment"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == PUMP)
        .unwrap()["typeId"]
        .clone();
    let kind = doc["equipmentTypes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|kind| kind["id"] == pump_type)
        .unwrap();
    let slots = kind["slots"].as_array_mut().unwrap();
    slots.push(
        json!({"name": "gated", "type": "number", "direction": "read",
        "write": {"label": "条件つき", "input": {"min": 0, "max": 100},
            "when": {"slot": "mode", "values": [2, 3]}}}),
    );
    slots.push(
        json!({"name": "gatedSpare", "type": "bool", "direction": "read",
        "write": {"label": "予備の条件つき", "buttons": [{"label": "入", "value": true}],
            "when": {"slot": "spare", "values": [true]}}}),
    );
    let pump = doc["equipment"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|item| item["id"] == PUMP)
        .unwrap();
    let bindings = pump["bindings"].as_array_mut().unwrap();
    bindings.push(json!({"slotName": "gated", "externalName": GATED_TAG}));
    bindings.push(json!({"slotName": "gatedSpare", "externalName": GATED_TAG}));
    scada_model::Project::from_json(&doc.to_string()).unwrap()
}

pub(super) const TABLE: &str = "0199d301-0000-7000-8000-000000000f31";

/// [`project`] with a screen table on [`SCREEN`] (#312 W3b): row 0 is a
/// plain cell and a cell showing the pump's `speedSp` (one decimal, `press:
/// "write"`); row 1 shows the other pump's `speedSp`; row 2 shows the
/// pump's `speedSp` for display only (no `press`).
pub(super) fn table_project() -> scada_model::Project {
    let mut doc = project().as_value().clone();
    let screen = doc["screens"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|screen| screen["id"] == SCREEN)
        .unwrap();
    screen["objects"].as_array_mut().unwrap().push(json!({
        "id": TABLE, "order": 900, "x": 10, "y": 10, "width": 240, "height": 60,
        "rotation": 0, "fill": "#0f172a",
        "shape": {"type": "table", "columns": [1, 1], "rows": [1, 1, 1],
            "cells": [
                [{"text": "P-101"},
                 {"text": "", "equipmentSlot": {"equipmentId": PUMP, "slotName": "speedSp"},
                  "format": {"decimals": 1}, "press": "write"}],
                [{"text": "P-102"},
                 {"text": "", "equipmentSlot": {"equipmentId": OTHER_PUMP, "slotName": "speedSp"},
                  "press": "write"}],
                [{"text": "P-101 (display)"},
                 {"text": "", "equipmentSlot": {"equipmentId": PUMP, "slotName": "speedSp"}}]
            ],
            "style": {"fontSize": 14, "fontWeight": "normal", "align": "center"}}
    }));
    scada_model::Project::from_json(&doc.to_string()).unwrap()
}

/// A typed `speedSp` from the table's cell (`row`, `column`).
pub(super) fn cell_input(
    text: &str,
    expected: Value,
    row: u64,
    column: u64,
) -> OperationWriteRequest {
    OperationWriteRequest {
        object_id: TABLE.into(),
        cell: Some(CellRef { row, column }),
        ..input(text, expected)
    }
}

pub(super) fn button(slot: &str, index: u64, expected: Value) -> OperationWriteRequest {
    OperationWriteRequest {
        project_id: PROJECT_ID.into(),
        project_digest: DIGEST.into(),
        screen_id: SCREEN.into(),
        object_id: PLACEMENT.into(),
        equipment_id: PUMP.into(),
        slot_name: slot.into(),
        button_index: Some(index),
        input: None,
        expected_value: expected,
        cell: None,
        // The fixture binds it to what the server answers (`Fixture::bound`).
        hub: None,
    }
}

/// A well-formed binding of a confirmation (§7.1 の 7) for the shape
/// checks; the flow tests bind to their server (`Fixture::bound`).
pub(super) fn seen_binding() -> HubBinding {
    HubBinding {
        instance_id: "0190a0b0-0000-7000-8000-0000000000aa".into(),
        hub_id: "0b1f9c1e-5d5a-4d57-8f0e-3b1a2c4d5e6f".into(),
        generation: Some(1),
    }
}

pub(super) fn input(text: &str, expected: Value) -> OperationWriteRequest {
    OperationWriteRequest {
        button_index: None,
        input: Some(text.into()),
        ..button("speedSp", 0, expected)
    }
}

fn resolve_with(
    project: &scada_model::Project,
    request: &OperationWriteRequest,
) -> (Result<Resolved, &'static str>, Known) {
    let applied = AppliedProject {
        id: PROJECT_ID,
        digest: DIGEST,
        project,
    };
    let mut known = Known::default();
    let result = resolve(&applied, request, &mut known);
    (result, known)
}

#[test]
fn the_request_deserializes_from_the_webview_shape() {
    let request: OperationWriteRequest = serde_json::from_value(json!({
        "projectId": "p", "projectDigest": "d", "screenId": "s", "objectId": "o",
        "equipmentId": "e", "slotName": "speedSp", "input": "12.5", "expectedValue": 12.5,
        "hub": {
            "instanceId": "0190a0b0-0000-7000-8000-0000000000aa",
            "hubId": "0b1f9c1e-5d5a-4d57-8f0e-3b1a2c4d5e6f",
            "generation": 3
        }
    }))
    .unwrap();
    assert_eq!(request.input.as_deref(), Some("12.5"));
    assert_eq!(request.button_index, None);
    assert!(check_shape(&request).is_ok());
    let bound = request.hub.as_ref().and_then(HubBinding::bound).unwrap();
    assert_eq!(
        (bound.hub_id.as_str(), bound.generation),
        ("0b1f9c1e-5d5a-4d57-8f0e-3b1a2c4d5e6f", 3)
    );
    // An external name is never part of the request.
    assert!(serde_json::from_value::<OperationWriteRequest>(json!({
        "projectId": "p", "projectDigest": "d", "screenId": "s", "objectId": "o",
        "equipmentId": "e", "slotName": "x", "buttonIndex": 0, "expectedValue": true,
        "tag": "PLC.Tag"
    }))
    .is_err());
}

#[test]
fn ids_are_1_to_128_characters_and_one_choice_is_given() {
    let ok = OperationWriteRequest {
        hub: Some(seen_binding()),
        ..button("command", 0, json!(true))
    };
    assert!(check_shape(&ok).is_ok());
    let long = "あ".repeat(MAX_ID_CHARS);
    assert!(check_shape(&OperationWriteRequest {
        screen_id: long.clone(),
        ..ok.clone()
    })
    .is_ok());
    for broken in [
        OperationWriteRequest {
            project_id: String::new(),
            ..ok.clone()
        },
        OperationWriteRequest {
            object_id: format!("{long}x"),
            ..ok.clone()
        },
        OperationWriteRequest {
            input: Some("1".into()),
            ..ok.clone()
        },
        OperationWriteRequest {
            button_index: None,
            ..ok.clone()
        },
        OperationWriteRequest {
            button_index: None,
            input: Some("1".repeat(MAX_INPUT_CHARS + 1)),
            ..ok.clone()
        },
    ] {
        assert!(check_shape(&broken).is_err(), "{broken:?}");
    }
}

/// §7.1 の 7: the confirmation's server start, `hubId` and generation are
/// required, all of them; there is no compatible default.
#[test]
fn a_request_without_the_hub_binding_is_invalid() {
    let ok = OperationWriteRequest {
        hub: Some(seen_binding()),
        ..button("command", 0, json!(true))
    };
    assert!(check_shape(&ok).is_ok());
    for hub in [
        None,
        Some(HubBinding::default()),
        Some(HubBinding {
            instance_id: String::new(),
            ..seen_binding()
        }),
        Some(HubBinding {
            instance_id: "not-a-uuid".into(),
            ..seen_binding()
        }),
        Some(HubBinding {
            hub_id: "  ".into(),
            ..seen_binding()
        }),
        Some(HubBinding {
            generation: None,
            ..seen_binding()
        }),
    ] {
        let broken = OperationWriteRequest { hub, ..ok.clone() };
        assert!(check_shape(&broken).is_err(), "{broken:?}");
    }
}

#[test]
fn buttons_resolve_to_their_fixed_values() {
    let project = project();
    let (resolved, _) = resolve_with(&project, &button("command", 1, json!(false)));
    let resolved = resolved.unwrap();
    assert_eq!(resolved.tag, COMMAND_TAG);
    assert_eq!(resolved.value, WriteValue::Bool(false));
    assert_eq!(resolved.slot_type, SlotType::Bool);
    assert_eq!(resolved.equipment_code, "P-101");
    let (resolved, _) = resolve_with(&project, &button("mode", 1, json!(2)));
    assert_eq!(resolved.unwrap().value, WriteValue::Number(2.0));
    // A button value is not bound by the input's range.
    let (resolved, _) = resolve_with(&project, &button("speedSp", 0, json!(-1)));
    assert_eq!(resolved.unwrap().value, WriteValue::Number(-1.0));
}

#[test]
fn inputs_resolve_within_the_range() {
    let project = project();
    let (resolved, _) = resolve_with(&project, &input("12.5", json!(12.5)));
    assert_eq!(resolved.unwrap().value, WriteValue::Number(12.5));
    let (resolved, _) = resolve_with(&project, &input("60", json!(60)));
    assert!(resolved.is_ok());
    let (resolved, known) = resolve_with(&project, &input("60.1", json!(60.1)));
    assert_eq!(resolved, Err(reason::OUT_OF_RANGE));
    assert_eq!(known.value, Some(WriteValue::Number(60.1)));
    let (resolved, _) = resolve_with(&project, &input("-0.5", json!(-0.5)));
    assert_eq!(resolved, Err(reason::OUT_OF_RANGE));
}

#[test]
fn an_input_keeps_its_fraction_from_before_the_rounding() {
    let project = project();
    let fractional = |text: &str, expected: Value| {
        resolve_with(&project, &input(text, expected))
            .0
            .unwrap()
            .fractional
    };
    // Rounds to 1.0 as an f64, but is not an integer as entered.
    assert!(fractional("1.00000000000000001", json!(1.0)));
    assert!(fractional("12.5", json!(12.5)));
    assert!(!fractional("12", json!(12)));
    assert!(!fractional("12.000", json!(12)));
    assert!(!fractional("-0.0", json!(0)));
}

#[test]
fn each_resolution_check_has_its_reason() {
    let project = project();
    let cases: Vec<(OperationWriteRequest, &str)> = vec![
        (
            OperationWriteRequest {
                project_id: "another".into(),
                ..button("command", 0, json!(true))
            },
            reason::PROJECT_CHANGED,
        ),
        (
            OperationWriteRequest {
                project_digest: "digest-2".into(),
                ..button("command", 0, json!(true))
            },
            reason::PROJECT_CHANGED,
        ),
        (
            OperationWriteRequest {
                equipment_id: "missing".into(),
                ..button("command", 0, json!(true))
            },
            reason::UNKNOWN_EQUIPMENT,
        ),
        // The placement shows another pump.
        (
            OperationWriteRequest {
                equipment_id: OTHER_PUMP.into(),
                ..button("command", 0, json!(true))
            },
            reason::INVALID_REQUEST,
        ),
        (
            OperationWriteRequest {
                screen_id: "missing".into(),
                ..button("command", 0, json!(true))
            },
            reason::INVALID_REQUEST,
        ),
        (
            OperationWriteRequest {
                object_id: "missing".into(),
                ..button("command", 0, json!(true))
            },
            reason::INVALID_REQUEST,
        ),
        (button("nothing", 0, json!(true)), reason::UNKNOWN_SLOT),
        (button("state", 0, json!(1)), reason::NO_WRITE_DEF),
        (button("command", 2, json!(true)), reason::INVALID_BUTTON),
        (
            button("command", u64::MAX, json!(true)),
            reason::INVALID_BUTTON,
        ),
        // An input on a slot whose write has buttons only.
        (
            OperationWriteRequest {
                slot_name: "mode".into(),
                ..input("1", json!(1))
            },
            reason::INVALID_VALUE,
        ),
        (input("1e1", json!(10)), reason::INVALID_VALUE),
        (button("spare", 0, json!(true)), reason::UNBOUND),
        // The confirmation showed another value.
        (button("command", 0, json!(false)), reason::PROJECT_CHANGED),
        (button("command", 0, json!(1)), reason::PROJECT_CHANGED),
        (input("12.5", json!(12.6)), reason::PROJECT_CHANGED),
        (input("1", json!("1")), reason::PROJECT_CHANGED),
    ];
    for (request, expected) in cases {
        let (result, _) = resolve_with(&project, &request);
        assert_eq!(result, Err(expected), "{request:?}");
    }
}

#[test]
fn a_refusal_keeps_what_was_resolved_before_it() {
    let project = project();
    let (_, known) = resolve_with(&project, &button("command", 0, json!(false)));
    assert_eq!(known.equipment_code.as_deref(), Some("P-101"));
    assert_eq!(known.tag.as_deref(), Some(COMMAND_TAG));
    assert_eq!(known.value, Some(WriteValue::Bool(true)));
    let (_, known) = resolve_with(&project, &button("spare", 0, json!(true)));
    assert_eq!(known.tag, None);
    assert_eq!(known.value, Some(WriteValue::Bool(true)));
}

#[test]
fn inputs_are_half_width_decimals_only() {
    assert_eq!(parse_input("-1.5", None), Ok(-1.5));
    assert_eq!(parse_input("60", None), Ok(60.0));
    assert_eq!(parse_input("007.10", None), Ok(7.1));
    for text in [
        "",
        "-",
        "1.",
        ".5",
        "１",
        "1,000",
        "1e3",
        "1E3",
        "NaN",
        "Infinity",
        "-Infinity",
        " 1",
        "1 ",
        "+1",
        "--1",
        "0x10",
        "1.2.3",
    ] {
        assert_eq!(
            parse_input(text, None),
            Err(reason::INVALID_VALUE),
            "{text:?}"
        );
    }
    // Too large for f64: a syntactically valid number out of every range.
    assert_eq!(
        parse_input(&"9".repeat(400), None),
        Err(reason::OUT_OF_RANGE)
    );
}

#[test]
fn inputs_never_round_past_the_format_decimals() {
    assert_eq!(parse_input("1.25", Some(2)), Ok(1.25));
    assert_eq!(parse_input("1.250", Some(2)), Err(reason::INVALID_VALUE));
    assert_eq!(parse_input("1", Some(0)), Ok(1.0));
    assert_eq!(parse_input("1.0", Some(0)), Err(reason::INVALID_VALUE));
}

#[test]
fn the_decimals_are_the_largest_format_of_the_symbol_texts_showing_the_slot() {
    let doc = json!({"symbols": [{"id": "sym", "objects": [
        {"id": "a", "shape": {"type": "text", "slotBinding": {"slotName": "speedSp"},
            "format": {"decimals": 1}}},
        {"id": "b", "shape": {"type": "table", "cells": [[
            {"slotBinding": {"slotName": "speedSp"}, "format": {"decimals": 2, "unit": "Hz"}},
            {"slotBinding": {"slotName": "other"}, "format": {"decimals": 5}},
            {"slotBinding": {"slotName": "float"}, "format": {"decimals": 2.0}}]]}},
        {"id": "c", "shape": {"type": "text", "slotBinding": {"slotName": "speedSp"},
            "format": {"unit": "Hz"}}}
    ]}, {"id": "plain", "objects": []}]});
    let placement = |symbol: &str| json!({"shape": {"type": "symbol", "symbolId": symbol}});
    assert_eq!(slot_decimals(&doc, &placement("sym"), "speedSp"), Some(2));
    assert_eq!(slot_decimals(&doc, &placement("sym"), "other"), Some(5));
    // The schema takes an integral JSON float as an integer.
    assert_eq!(slot_decimals(&doc, &placement("sym"), "float"), Some(2));
    assert_eq!(slot_decimals(&doc, &placement("sym"), "none"), None);
    assert_eq!(slot_decimals(&doc, &placement("plain"), "speedSp"), None);
    assert_eq!(slot_decimals(&doc, &placement("missing"), "speedSp"), None);
}

fn catalog(rows: Value) -> CatalogSnapshot {
    let tags: Vec<Value> = rows
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let mut tag = json!({
                "external_name": row["name"], "tag_key": row["name"], "ids": [1, 2, i + 1],
                "connection": "PLC01", "group": "G", "name": row["name"], "address": "D100",
                "data_type": row["type"], "unit": null, "decimals": 0, "period_ms": 100,
                "enabled": true, "writable": true, "tag_kind": "plc", "expression": null,
                "retain": false, "simulation": false, "configured_simulation": false,
                "effective_simulation": false, "value_source": "real"});
            for key in ["enabled", "writable"] {
                if let Some(flag) = row.get(key) {
                    tag[key] = flag.clone();
                }
            }
            tag
        })
        .collect();
    serde_json::from_value(
        json!({"revision": 5, "run_id": 1, "collection_mode": "configured", "tags": tags}),
    )
    .unwrap()
}

#[test]
fn the_catalog_row_must_be_current_enabled_and_writable() {
    let snapshot = catalog(json!([
        {"name": "A", "type": "bit"},
        {"name": "Off", "type": "bit", "enabled": false},
        {"name": "Ro", "type": "bit", "writable": false},
    ]));
    let check = |revision, tag| {
        check_catalog(
            &snapshot,
            revision,
            tag,
            SlotType::Bool,
            WriteValue::Bool(true),
            false,
        )
    };
    assert_eq!(check(Some(5), "A"), Ok(RequestedValue::Bool(true)));
    assert_eq!(check(Some(4), "A"), Err(reason::CATALOG_PENDING));
    assert_eq!(check(None, "A"), Err(reason::CATALOG_PENDING));
    assert_eq!(check(Some(5), "Missing"), Err(reason::UNRESOLVED));
    assert_eq!(check(Some(5), "Off"), Err(reason::TAG_DISABLED));
    assert_eq!(check(Some(5), "Ro"), Err(reason::NOT_WRITABLE));
}

#[test]
fn an_integer_tag_refuses_a_fraction_as_entered() {
    let snapshot = catalog(json!([
        {"name": "I", "type": "i16"},
        {"name": "U", "type": "u64"},
        {"name": "F", "type": "f64"},
    ]));
    let check = |tag, fractional| {
        check_catalog(
            &snapshot,
            Some(5),
            tag,
            SlotType::Number,
            WriteValue::Number(1.0),
            fractional,
        )
    };
    assert_eq!(check("I", true), Err(reason::TYPE_MISMATCH));
    assert_eq!(check("U", true), Err(reason::TYPE_MISMATCH));
    assert_eq!(check("I", false), Ok(RequestedValue::Num(1.0)));
    assert_eq!(check("F", true), Ok(RequestedValue::Num(1.0)));
}

#[test]
fn the_hub_types_take_the_slot_types_of_the_table() {
    use SlotType::*;
    let num = WriteValue::Number;
    let ok = |n: f64| Ok(RequestedValue::Num(n));
    assert_eq!(
        hub_value("bit", Bool, WriteValue::Bool(false)),
        Ok(RequestedValue::Bool(false))
    );
    for (data_type, slot, value, expected) in [
        ("bit", Number, num(1.0), Err(reason::TYPE_MISMATCH)),
        (
            "i16",
            Bool,
            WriteValue::Bool(true),
            Err(reason::TYPE_MISMATCH),
        ),
        ("i16", Number, num(-32768.0), ok(-32768.0)),
        ("i16", Number, num(32768.0), Err(reason::OUT_OF_RANGE)),
        ("i16", Number, num(1.5), Err(reason::TYPE_MISMATCH)),
        ("u16", State, num(65535.0), ok(65535.0)),
        ("u16", Number, num(-1.0), Err(reason::OUT_OF_RANGE)),
        ("u16", Number, num(-0.0), ok(0.0)),
        ("i32", State, num(2147483647.0), ok(2147483647.0)),
        ("i32", Number, num(-2147483649.0), Err(reason::OUT_OF_RANGE)),
        ("u32", Number, num(4294967295.0), ok(4294967295.0)),
        ("u32", Number, num(4294967296.0), Err(reason::OUT_OF_RANGE)),
        ("i64", Number, num(-MAX_SAFE_INTEGER), ok(-MAX_SAFE_INTEGER)),
        (
            "i64",
            Number,
            num(MAX_SAFE_INTEGER + 1.0),
            Err(reason::OUT_OF_RANGE),
        ),
        ("u64", Number, num(MAX_SAFE_INTEGER), ok(MAX_SAFE_INTEGER)),
        ("u64", Number, num(-1.0), Err(reason::OUT_OF_RANGE)),
        ("f32", Number, num(1.25), ok(1.25)),
        ("f32", Number, num(3.4e38), ok(3.4e38)),
        ("f32", Number, num(-3.5e38), Err(reason::OUT_OF_RANGE)),
        ("f64", Number, num(1e300), ok(1e300)),
        // A state slot is an integer word: never a float tag.
        ("f32", State, num(1.0), Err(reason::TYPE_MISMATCH)),
        ("f64", State, num(1.0), Err(reason::TYPE_MISMATCH)),
        ("string", Number, num(1.0), Err(reason::TYPE_MISMATCH)),
        (
            "bool",
            Bool,
            WriteValue::Bool(true),
            Err(reason::TYPE_MISMATCH),
        ),
        ("i8", Number, num(1.0), Err(reason::TYPE_MISMATCH)),
        ("", Number, num(1.0), Err(reason::TYPE_MISMATCH)),
    ] {
        assert_eq!(
            hub_value(data_type, slot, value),
            expected,
            "{data_type} {slot:?} {value:?}"
        );
    }
}

#[test]
fn the_operator_claim_follows_the_hub_rules() {
    assert!(valid_operator(NOT_LOGGED_IN));
    assert!(valid_operator(&"あ".repeat(MAX_OPERATOR_CHARS)));
    assert!(!valid_operator(&"あ".repeat(MAX_OPERATOR_CHARS + 1)));
    assert!(!valid_operator(""));
    assert!(!valid_operator("op\nerator"));
    assert!(!valid_operator("op\u{7f}"));
}

/// The webview checks a typed input with the same rules before it sends
/// (O3b, `apps/banto-scada/src/lib/operation.ts`); both read these cases.
/// Each case runs through `check_shape` and `resolve` on the fixture Project,
/// with the case's slot type, input range and Symbol text decimals.
#[test]
fn inputs_match_the_shared_cases() {
    let cases: Value = serde_json::from_str(include_str!(
        "../../../../examples/operation-input-cases.json"
    ))
    .unwrap();
    for case in cases["inputs"].as_array().unwrap() {
        let name = &case["name"];
        let mut doc = project().as_value().clone();
        let slot_name = match case["slotType"].as_str().unwrap() {
            "number" => "speedSp",
            "bool" => "command",
            "state" => "mode",
            other => panic!("{name}: slot type {other}"),
        };
        let pump_type = doc["equipment"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == PUMP)
            .unwrap()["typeId"]
            .clone();
        let write = doc["equipmentTypes"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|kind| kind["id"] == pump_type)
            .unwrap()["slots"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|slot| slot["name"] == slot_name)
            .unwrap()["write"]
            .as_object_mut()
            .unwrap();
        if case["input"].is_null() {
            write.remove("input");
        } else if slot_name == "speedSp" {
            write.insert("input".into(), case["input"].clone());
        }
        if let Some(decimals) = case["decimals"].as_u64() {
            let symbol_id = doc["screens"]
                .as_array()
                .unwrap()
                .iter()
                .find(|screen| screen["id"] == SCREEN)
                .unwrap()["objects"]
                .as_array()
                .unwrap()
                .iter()
                .find(|object| object["id"] == PLACEMENT)
                .unwrap()["shape"]["symbolId"]
                .clone();
            let symbol = doc["symbols"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|symbol| symbol["id"] == symbol_id)
                .unwrap();
            symbol["readSlots"]
                .as_array_mut()
                .unwrap()
                .push(json!({"name": "speedSp", "type": "number", "direction": "read"}));
            symbol["objects"].as_array_mut().unwrap().push(json!({
                "id": "0199d3ff-0000-7000-8000-0000000000f0", "order": 99, "rotation": 0,
                "x": 0, "y": 0, "width": 10, "height": 10, "fill": "#e2e8f0",
                "shape": {"type": "text", "text": "0", "style": {"fontSize": 13, "fontWeight": "normal", "align": "left"},
                    "slotBinding": {"slotName": "speedSp"},
                    "format": {"decimals": decimals}}}));
        }
        let project = scada_model::Project::from_json(&doc.to_string())
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        let expected = &case["expect"];
        let mut request = input(
            case["text"].as_str().unwrap(),
            expected.get("value").cloned().unwrap_or(json!(0)),
        );
        request.slot_name = slot_name.into();
        request.hub = Some(seen_binding());
        let result = check_shape(&request)
            .map_err(|_| reason::INVALID_REQUEST)
            .and_then(|()| resolve_with(&project, &request).0);
        match expected.get("reason") {
            Some(code) => assert_eq!(result.err(), code.as_str(), "{name}"),
            None => {
                let resolved = result.unwrap_or_else(|code| panic!("{name}: {code}"));
                assert_eq!(
                    resolved.value,
                    WriteValue::Number(expected["value"].as_f64().unwrap()),
                    "{name}"
                );
                assert_eq!(
                    resolved.fractional,
                    expected["fractional"].as_bool().unwrap(),
                    "{name}"
                );
            }
        }
    }
}

/// The webview's up/down buttons (F1b-2, `stepOperationInput`) make the input
/// text; the host never steps, but every text a step makes must pass its
/// input check on a slot with that `scale.decimals` and `write.input.step`,
/// and a typed origin the step refuses is refused by the host for the same
/// reason (docs/design/runtime/instrument-faceplate.md, step digits contract).
#[test]
fn stepped_inputs_pass_the_host_input_check() {
    let cases: Value = serde_json::from_str(include_str!(
        "../../../../examples/operation-input-cases.json"
    ))
    .unwrap();
    for case in cases["steps"].as_array().unwrap() {
        let name = &case["name"];
        let expected = &case["expect"];
        let text = match (expected["text"].as_str(), expected["reason"].as_str()) {
            (Some(made), _) => made,
            // No origin: the webview sends nothing.
            (None, Some("no_value")) => continue,
            (None, Some(_)) => case["text"].as_str().unwrap(),
            _ => panic!("{name}: expect"),
        };
        let mut doc = project().as_value().clone();
        let pump_type = doc["equipment"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == PUMP)
            .unwrap()["typeId"]
            .clone();
        let slot = doc["equipmentTypes"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|kind| kind["id"] == pump_type)
            .unwrap()["slots"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|slot| slot["name"] == "speedSp")
            .unwrap();
        let range = &case["input"];
        slot["scale"] =
            json!({"min": range["min"], "max": range["max"], "decimals": case["decimals"]});
        slot["write"]["input"] = range.clone();
        let project = scada_model::Project::from_json(&doc.to_string())
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        let value = text.parse::<f64>().map_or(json!(0), |value| json!(value));
        let result = resolve_with(&project, &input(text, value.clone())).0;
        match expected["reason"].as_str() {
            Some(code) => assert_eq!(result.err(), Some(code), "{name}"),
            None => {
                let resolved = result.unwrap_or_else(|code| panic!("{name}: {code}"));
                assert_eq!(
                    resolved.value,
                    WriteValue::Number(value.as_f64().unwrap()),
                    "{name}"
                );
            }
        }
    }
}

#[test]
fn scale_decimals_is_the_input_limit_of_the_slot() {
    let slot = |decimals: Value| json!({"name": "sv", "scale": {"min": 0, "max": 1, "decimals": decimals}});
    assert_eq!(resolve::scale_decimals(&slot(json!(1))), Some(1));
    assert_eq!(resolve::scale_decimals(&slot(json!(0))), Some(0));
    assert_eq!(resolve::scale_decimals(&slot(json!(2.0))), Some(2));
    assert_eq!(
        resolve::scale_decimals(&json!({"scale": {"min": 0, "max": 1}})),
        None
    );
    assert_eq!(resolve::scale_decimals(&json!({"name": "sv"})), None);
}

fn value_entry(tag: &str, v: Option<f64>, q: &str, source: &str) -> banto_tagclient::ValueEntry {
    serde_json::from_value(json!({"tag": tag, "v": v, "q": q, "t": 0, "value_source": source}))
        .unwrap()
}

#[test]
fn write_when_resolves_to_the_condition_slot_tag_and_values() {
    let project = gated_project();
    let applied = AppliedProject {
        id: PROJECT_ID,
        digest: DIGEST,
        project: &project,
    };
    let mut known = Known::default();
    let gated = input("10", json!(10));
    let target = resolve_target(
        &applied,
        &OperationWriteRequest {
            slot_name: "gated".into(),
            ..gated.clone()
        },
        &mut known,
    )
    .unwrap();
    assert_eq!(
        target.condition,
        Some(Condition {
            tag: Some(MODE_TAG.into()),
            values: ConditionValues::State(vec![2.0, 3.0]),
        })
    );
    // The unadopted `spare`: no tag, so never met.
    let spare = resolve_target(&applied, &button("gatedSpare", 0, json!(true)), &mut known)
        .unwrap()
        .condition
        .unwrap();
    assert_eq!(spare.tag, None);
    assert_eq!(spare.values, ConditionValues::Bool(true));
    // A slot without `when` has none.
    let command = resolve_target(&applied, &button("command", 0, json!(true)), &mut known);
    assert_eq!(command.unwrap().condition, None);
}

#[test]
fn a_condition_holds_only_for_a_good_value_in_the_list() {
    let state = Condition {
        tag: Some(MODE_TAG.into()),
        values: ConditionValues::State(vec![2.0, 3.0]),
    };
    let on = Condition {
        tag: Some(COMMAND_TAG.into()),
        values: ConditionValues::Bool(true),
    };
    let off = Condition {
        values: ConditionValues::Bool(false),
        ..on.clone()
    };
    for (condition, entry, holds) in [
        (
            &state,
            Some(value_entry(MODE_TAG, Some(2.0), "good", "real")),
            true,
        ),
        (
            &state,
            Some(value_entry(MODE_TAG, Some(3.0), "good", "push")),
            true,
        ),
        (
            &state,
            Some(value_entry(MODE_TAG, Some(1.0), "good", "real")),
            false,
        ),
        (
            &state,
            Some(value_entry(MODE_TAG, Some(2.5), "good", "real")),
            false,
        ),
        (
            &state,
            Some(value_entry(MODE_TAG, Some(2.0), "bad", "real")),
            false,
        ),
        (
            &state,
            Some(value_entry(MODE_TAG, Some(2.0), "stale", "real")),
            false,
        ),
        (
            &state,
            Some(value_entry(MODE_TAG, Some(2.0), "odd", "real")),
            false,
        ),
        (
            &state,
            Some(value_entry(MODE_TAG, None, "good", "real")),
            false,
        ),
        (
            &state,
            Some(value_entry(MODE_TAG, Some(2.0), "good", "mystery")),
            false,
        ),
        (&state, None, false),
        (
            &on,
            Some(value_entry(COMMAND_TAG, Some(1.0), "good", "real")),
            true,
        ),
        (
            &on,
            Some(value_entry(COMMAND_TAG, Some(0.0), "good", "real")),
            false,
        ),
        (
            &off,
            Some(value_entry(COMMAND_TAG, Some(0.0), "good", "real")),
            true,
        ),
        (
            &off,
            Some(value_entry(COMMAND_TAG, Some(2.0), "good", "real")),
            false,
        ),
        (
            &on,
            Some(value_entry(COMMAND_TAG, Some(2.0), "good", "real")),
            false,
        ),
    ] {
        assert_eq!(
            condition_holds(condition, entry.as_ref()),
            holds,
            "{condition:?} {entry:?}"
        );
    }
    let unreadable = Condition {
        tag: Some(MODE_TAG.into()),
        values: ConditionValues::Unreadable,
    };
    let entry = value_entry(MODE_TAG, Some(2.0), "good", "real");
    assert!(!condition_holds(&unreadable, Some(&entry)));
}

// The pressed cell of a screen table (screen-write-entry §5.3, #312 W3b).

#[test]
fn the_request_takes_an_optional_cell() {
    let request: OperationWriteRequest = serde_json::from_value(json!({
        "projectId": "p", "projectDigest": "d", "screenId": "s", "objectId": "o",
        "equipmentId": "e", "slotName": "speedSp", "input": "1", "expectedValue": 1,
        "cell": {"row": 2, "column": 1}
    }))
    .unwrap();
    assert_eq!(request.cell, Some(CellRef { row: 2, column: 1 }));
    assert!(serde_json::from_value::<OperationWriteRequest>(json!({
        "projectId": "p", "projectDigest": "d", "screenId": "s", "objectId": "o",
        "equipmentId": "e", "slotName": "speedSp", "input": "1", "expectedValue": 1,
        "cell": {"row": 0, "column": 1, "childId": "x"}
    }))
    .is_err());
}

#[test]
fn a_table_cell_resolves_when_its_equipment_slot_is_the_requested_one() {
    let project = table_project();
    let (result, _) = resolve_with(&project, &cell_input("12.5", json!(12.5), 0, 1));
    let resolved = result.unwrap();
    assert_eq!(resolved.tag, SPEED_TAG);
    assert_eq!(resolved.value, WriteValue::Number(12.5));
    // The cell's format.decimals limits the input (no scale on the slot).
    let (result, _) = resolve_with(&project, &cell_input("12.55", json!(12.55), 0, 1));
    assert_eq!(result.unwrap_err(), reason::INVALID_VALUE);
}

#[test]
fn a_cell_that_does_not_show_the_requested_slot_is_an_invalid_request() {
    let project = table_project();
    let cases = [
        // The cell shows the pump's speedSp, the request another slot.
        OperationWriteRequest {
            slot_name: "command".into(),
            button_index: Some(0),
            input: None,
            expected_value: json!(true),
            ..cell_input("1", json!(1), 0, 1)
        },
        // The cell shows the other pump.
        cell_input("1", json!(1), 1, 1),
        // A cell without equipmentSlot, and cells outside the table.
        cell_input("1", json!(1), 0, 0),
        cell_input("1", json!(1), 3, 1),
        cell_input("1", json!(1), 0, 2),
        cell_input("1", json!(1), u64::MAX, 1),
        // A cell on a placement that is not a table.
        OperationWriteRequest {
            object_id: PLACEMENT.into(),
            ..cell_input("1", json!(1), 0, 1)
        },
        // A display-only cell (no `press: "write"`) showing the same slot
        // (#472 review: the cell must be a write entry, as on the screen).
        cell_input("1", json!(1), 2, 1),
        // The table without a cell.
        OperationWriteRequest {
            cell: None,
            ..cell_input("1", json!(1), 0, 1)
        },
    ];
    for request in cases {
        let (result, _) = resolve_with(&project, &request);
        assert_eq!(result.unwrap_err(), reason::INVALID_REQUEST, "{request:?}");
    }
}

#[test]
fn tag_targets_are_the_bound_writable_slots_of_the_equipment() {
    let project = project();
    let applied = AppliedProject {
        id: PROJECT_ID,
        digest: DIGEST,
        project: &project,
    };
    let resolved = tag_targets(&applied, PROJECT_ID, DIGEST, PUMP).unwrap();
    assert!(!resolved.equipment_code.is_empty());
    // `spare` has a `write` but no binding: it cannot be written.
    assert_eq!(resolved.targets, [COMMAND_TAG, SPEED_TAG, MODE_TAG]);

    assert_eq!(
        tag_targets(&applied, PROJECT_ID, DIGEST, "nope"),
        Err(reason::UNKNOWN_EQUIPMENT)
    );
    assert_eq!(
        tag_targets(&applied, PROJECT_ID, "other", PUMP),
        Err(reason::PROJECT_CHANGED)
    );
    assert_eq!(
        tag_targets(&applied, "other", DIGEST, PUMP),
        Err(reason::PROJECT_CHANGED)
    );
}

/// 画面のひな形（#536 T2）: 行のページの書込みは、その行の機器にだけ届く。対応の漏れ・
/// 重なりは Project として読めないので、行のページから代表の機器へ書く経路が無い。
#[test]
fn a_template_page_writes_only_to_its_own_equipment() {
    const TEMPLATE: &str = "0199d3ff-0000-7000-8000-000000000001";
    const PAGE_1: &str = "0199d3ff-0000-7000-8000-000000000002";
    const PAGE_2: &str = "0199d3ff-0000-7000-8000-000000000003";
    const OTHER_COMMAND: &str = "WWT.P102.Command";
    const OTHER_SPEED: &str = "WWT.P102.SpeedSp";
    let mut base = table_project().saved_value().clone();
    let other = base["equipment"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|item| item["id"] == OTHER_PUMP)
        .unwrap();
    let bindings = other["bindings"].as_array_mut().unwrap();
    bindings.push(json!({"slotName": "command", "externalName": OTHER_COMMAND}));
    bindings.push(json!({"slotName": "speedSp", "externalName": OTHER_SPEED}));
    // 代表のポンプの Symbol と、同じポンプの書込みのセルを置いたひな形。
    let source = base["screens"]
        .as_array()
        .unwrap()
        .iter()
        .find(|screen| screen["id"] == SCREEN)
        .unwrap();
    let find = |id: &str| {
        let objects = source["objects"].as_array().unwrap();
        objects
            .iter()
            .find(|item| item["id"] == id)
            .unwrap()
            .clone()
    };
    let mut placement = find(PLACEMENT);
    placement["id"] = json!("0199d3ff-0000-7000-8000-000000000004");
    placement.as_object_mut().unwrap().remove("folderId");
    let mut table = find(TABLE);
    table["id"] = json!("0199d3ff-0000-7000-8000-000000000005");
    table["shape"]["cells"][1][1]["equipmentSlot"]["equipmentId"] = json!(PUMP);
    let load = |template: Value| {
        let mut doc = base.clone();
        doc["screens"].as_array_mut().unwrap().push(json!({
            "id": TEMPLATE, "name": "ポンプ", "width": 960, "height": 540,
            "background": "#0b1220", "folders": [], "groups": [],
            "template": template, "objects": [placement, table]
        }));
        scada_model::Project::from_json(&doc.to_string())
    };
    let rows = |first: Value, second: Value| {
        json!({"parameters": [], "instances": [
            {"id": PAGE_1, "values": {}, "equipment": first},
            {"id": PAGE_2, "values": {}, "equipment": second}]})
    };
    // 展開後の配置の id（index 0 は Symbol、1 は表）。
    let object = |project: &scada_model::Project, page: &str, index: usize| {
        let screens = project.as_value()["screens"].as_array().unwrap();
        let screen = screens.iter().find(|screen| screen["id"] == page).unwrap();
        screen["objects"][index]["id"].as_str().unwrap().to_string()
    };
    let press = |page: &str, object_id: &str, equipment: &str| OperationWriteRequest {
        screen_id: page.into(),
        object_id: object_id.into(),
        equipment_id: equipment.into(),
        ..button("command", 1, json!(false))
    };
    let cell = |page: &str, object_id: &str, equipment: &str| OperationWriteRequest {
        screen_id: page.into(),
        object_id: object_id.into(),
        equipment_id: equipment.into(),
        ..cell_input("30", json!(30), 0, 1)
    };

    let project = load(rows(json!({PUMP: PUMP}), json!({PUMP: OTHER_PUMP}))).unwrap();
    let symbols = [object(&project, PAGE_1, 0), object(&project, PAGE_2, 0)];
    let tables = [object(&project, PAGE_1, 1), object(&project, PAGE_2, 1)];
    let tag = |project: &scada_model::Project, request: OperationWriteRequest| {
        resolve_with(project, &request)
            .0
            .map(|resolved| resolved.tag)
    };
    assert_eq!(
        tag(&project, press(PAGE_1, &symbols[0], PUMP)).unwrap(),
        COMMAND_TAG
    );
    assert_eq!(
        tag(&project, press(PAGE_2, &symbols[1], OTHER_PUMP)).unwrap(),
        OTHER_COMMAND
    );
    assert_eq!(
        tag(&project, cell(PAGE_1, &tables[0], PUMP)).unwrap(),
        SPEED_TAG
    );
    assert_eq!(
        tag(&project, cell(PAGE_2, &tables[1], OTHER_PUMP)).unwrap(),
        OTHER_SPEED
    );
    // ほかの行の機器・ほかのページの配置・ひな形そのものを名乗る要求は解決しない。
    for request in [
        press(PAGE_2, &symbols[1], PUMP),
        press(PAGE_1, &symbols[0], OTHER_PUMP),
        press(PAGE_2, &symbols[0], PUMP),
        press(TEMPLATE, "0199d3ff-0000-7000-8000-000000000004", PUMP),
        cell(PAGE_2, &tables[1], PUMP),
    ] {
        assert!(tag(&project, request).is_err());
    }
    // 普通の画面の書込みは変わらない。
    assert_eq!(
        tag(&project, button("command", 1, json!(false))).unwrap(),
        COMMAND_TAG
    );

    // 行の id を保って機器を差し替えると、差し替える前に開いた窓の書込みは解決しない。
    let swapped = load(rows(json!({PUMP: OTHER_PUMP}), json!({PUMP: PUMP}))).unwrap();
    assert_eq!(object(&swapped, PAGE_2, 0), symbols[1]);
    assert!(tag(&swapped, press(PAGE_2, &symbols[1], OTHER_PUMP)).is_err());
    assert!(tag(&swapped, cell(PAGE_2, &tables[1], OTHER_PUMP)).is_err());
    assert_eq!(
        tag(&swapped, press(PAGE_2, &symbols[1], PUMP)).unwrap(),
        COMMAND_TAG
    );

    // 共通と明示した機器は、どのページからも同じ機器へ書く。
    let shared = load(
        json!({"parameters": [], "sharedEquipment": [PUMP], "instances": [
        {"id": PAGE_1, "values": {}}, {"id": PAGE_2, "values": {}}]}),
    )
    .unwrap();
    for (page, id) in [(PAGE_1, &symbols[0]), (PAGE_2, &symbols[1])] {
        assert_eq!(tag(&shared, press(page, id, PUMP)).unwrap(), COMMAND_TAG);
    }

    // 対応の漏れと重なりは読み込まない。
    for template in [
        json!({"parameters": [], "instances": [{"id": PAGE_1, "values": {}}]}),
        rows(json!({PUMP: PUMP}), json!({PUMP: PUMP})),
    ] {
        let error = load(template).unwrap_err();
        assert!(error.contains("機器「P-101」"), "{error}");
    }
}
