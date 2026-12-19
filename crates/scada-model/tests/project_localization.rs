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
