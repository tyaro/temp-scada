use serde_json::{json, Value};
use std::{
    path::PathBuf,
    process::{Command, Output},
};

fn example(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(name)
}

fn run(file: &PathBuf) -> Output {
    Command::new(env!("CARGO_BIN_EXE_scada-model"))
        .arg("screens")
        .arg(file)
        .output()
        .unwrap()
}

fn screens(name: &str) -> Value {
    let result = run(&example(name));
    assert!(result.status.success(), "{:?}", result.stderr);
    serde_json::from_slice(&result.stdout).unwrap()
}

#[test]
fn lists_a_template_as_its_pages() {
    let expected: Value = serde_json::from_str(
        &std::fs::read_to_string(example("screen-template.screens.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(screens("screen-template.project.json"), expected);
}

#[test]
fn lists_ordinary_screens_of_json_and_package_projects() {
    for name in ["minimal.project.json", "symbol-image.bantoscada"] {
        let list = screens(name);
        let rows = list["screens"].as_array().unwrap();
        assert!(!rows.is_empty());
        assert!(rows.iter().all(|row| row["templateId"].is_null()));
    }
}

#[test]
fn leaves_out_the_operator_frame() {
    let mut project: Value = serde_json::from_str(
        &std::fs::read_to_string(example("screen-template.project.json")).unwrap(),
    )
    .unwrap();
    let mut header = project["screens"][0].clone();
    header["id"] = json!("019c0536-0000-7000-8000-0000000000f1");
    header["name"] = json!("ヘッダー");
    header["objects"] = json!([]);
    project["screens"].as_array_mut().unwrap().push(header);
    let list = |project: &Value| {
        scada_model::Project::from_json(&project.to_string())
            .unwrap()
            .screen_list()
            .screens
            .len()
    };
    assert_eq!(list(&project), 5);
    project["operatorFrame"] = json!({"headerScreenId": "019c0536-0000-7000-8000-0000000000f1"});
    assert_eq!(list(&project), 4);
}

#[test]
fn an_invalid_project_has_no_list() {
    for name in ["automation-cases.json", "missing.project.json"] {
        let result = run(&example(name));
        assert!(!result.status.success());
        assert!(result.stdout.is_empty());
        assert!(!result.stderr.is_empty());
    }
}
