use serde_json::Value;

#[test]
fn screen_name_translation_contract() {
    let schema =
        serde_json::from_str(include_str!("../schema/project-localization.schema.json")).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../examples/project-localization-cases.json"
    ))
    .unwrap();
    for case in cases {
        assert_eq!(
            validator.is_valid(&case["project"]),
            case["valid"].as_bool().unwrap(),
            "{}",
            case["label"]
        );
    }
}

#[test]
fn full_project_readers_gate_translations_by_saved_version() {
    let mut doc: Value =
        serde_json::from_str(include_str!("../../../examples/minimal.project.json")).unwrap();
    let source_name = doc["screens"][0]["name"].clone();
    doc["localization"] = serde_json::json!({"defaultLocale":"ja","locales":["ja","en"]});
    doc["screens"][0]["nameTranslations"] = serde_json::json!({"en":"Control room"});
    assert!(scada_model::Project::from_json(&doc.to_string()).is_err());
    doc["manifest"]["schemaVersion"] = "0.38.0".into();
    assert!(scada_model::Project::from_json(&doc.to_string()).is_err());
    doc["manifest"]["minRuntimeVersion"] = "0.38.0".into();
    let read = scada_model::Project::from_json(&doc.to_string()).unwrap();
    let saved: Value = serde_json::from_str(&read.to_json()).unwrap();
    assert_eq!(saved["screens"][0]["name"], source_name);
    assert_eq!(
        saved["screens"][0]["nameTranslations"]["en"],
        "Control room"
    );
}

#[test]
fn equipment_and_shape_translations_round_trip_in_the_full_project() {
    let mut doc: Value = serde_json::from_str(include_str!(
        "../../../examples/equipment-property.project.json"
    ))
    .unwrap();
    doc["manifest"]["schemaVersion"] = "0.38.0".into();
    doc["manifest"]["minRuntimeVersion"] = "0.38.0".into();
    doc["localization"] = serde_json::json!({"defaultLocale":"ja","locales":["ja","en"]});
    doc["screens"][0]["objects"][1]["shape"]["textTranslations"] =
        serde_json::json!({"en":"Pump\r\nroom"});
    doc["equipment"][0]["nameTranslations"] = serde_json::json!({"en":"Feed pump"});
    doc["equipmentTypes"][0]["nameTranslations"] = serde_json::json!({"en":"Pump"});
    let saved: Value = serde_json::from_str(
        &scada_model::Project::from_json(&doc.to_string())
            .unwrap()
            .to_json(),
    )
    .unwrap();
    assert_eq!(
        saved["screens"][0]["objects"][1]["shape"]["textTranslations"]["en"],
        "Pump\nroom"
    );
    assert_eq!(saved["equipment"], doc["equipment"]);
    assert_eq!(saved["equipmentTypes"], doc["equipmentTypes"]);
    doc["localization"]["locales"] = serde_json::json!(["ja"]);
    assert!(scada_model::Project::from_json(&doc.to_string()).is_err());
    doc.as_object_mut().unwrap().remove("localization");
    doc["manifest"]["schemaVersion"] = "0.37.0".into();
    doc["manifest"]["minRuntimeVersion"] = "0.37.0".into();
    assert!(scada_model::Project::from_json(&doc.to_string()).is_err());
}

#[test]
fn state_row_translations_round_trip_and_require_a_non_default_language() {
    let mut doc: Value = serde_json::from_str(include_str!(
        "../../../examples/instrument-faceplate.project.json"
    ))
    .unwrap();
    doc["manifest"]["schemaVersion"] = "0.38.0".into();
    doc["manifest"]["minRuntimeVersion"] = "0.38.0".into();
    doc["localization"] = serde_json::json!({"defaultLocale":"en","locales":["en","ja"]});
    let path = "/equipmentTypes/0/slots/3/stateDisplay/rows/0";
    doc.pointer_mut(path).unwrap()["textTranslations"] = serde_json::json!({"ja":"手動"});
    let saved: Value = serde_json::from_str(
        &scada_model::Project::from_json(&doc.to_string())
            .unwrap()
            .to_json(),
    )
    .unwrap();
    assert_eq!(saved.pointer(path), doc.pointer(path));
    for invalid in [
        serde_json::json!({"en":"Manual"}),
        serde_json::json!({"ja":" "}),
        serde_json::json!({"ja":"あ".repeat(65)}),
        serde_json::json!({"ja":"手\n動"}),
    ] {
        doc.pointer_mut(path).unwrap()["textTranslations"] = invalid;
        assert!(scada_model::Project::from_json(&doc.to_string()).is_err());
    }
}

#[test]
fn bool_translations_round_trip_and_obey_the_project_language() {
    let mut doc: Value = serde_json::from_str(include_str!(
        "../../../examples/shape-label-flow.project.json"
    ))
    .unwrap();
    doc["manifest"]["schemaVersion"] = "0.38.0".into();
    doc["manifest"]["minRuntimeVersion"] = "0.38.0".into();
    doc["localization"] = serde_json::json!({"defaultLocale":"en","locales":["en","ja"]});
    let label = &mut doc["screens"][0]["objects"][5]["shape"]["label"];
    label.as_object_mut().unwrap().remove("stateDisplay");
    label["boolDisplay"] = serde_json::json!({
        "true":{"text":"Running","color":"#16a34a","textTranslations":{"ja":"運転"}},
        "false":{"text":"Stopped","color":"#64748b","textTranslations":{"ja":"停止"}},
        "unknownColor":"#d97706"
    });
    let path = "/screens/0/objects/5/shape/label/boolDisplay";
    let saved: Value = serde_json::from_str(
        &scada_model::Project::from_json(&doc.to_string())
            .unwrap()
            .to_json(),
    )
    .unwrap();
    assert_eq!(saved.pointer(path), doc.pointer(path));
    for key in ["true", "false"] {
        let mut invalid = doc.clone();
        invalid.pointer_mut(path).unwrap()[key]["textTranslations"] =
            serde_json::json!({"en":"Wrong locale"});
        assert!(scada_model::Project::from_json(&invalid.to_string()).is_err());
    }
}
