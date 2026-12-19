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
