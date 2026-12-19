use std::{path::PathBuf, process::Command};

fn example(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(name)
}

fn manifest(name: &str) -> serde_json::Value {
    let result = Command::new(env!("CARGO_BIN_EXE_scada-model"))
        .arg("manifest")
        .arg(example(name))
        .output()
        .unwrap();
    assert!(result.status.success(), "{:?}", result.stderr);
    serde_json::from_slice(&result.stdout).unwrap()
}

#[test]
fn reads_current_json_and_package_versions() {
    let json = manifest("minimal.project.json");
    assert_eq!(json["format"], "json");
    assert_eq!(json["schemaVersion"], "0.37.0");
    assert_eq!(json["minRuntimeVersion"], "0.37.0");
    assert_eq!(json["product"], "banto-scada");
    assert!(json["packageProfile"].is_null());
    assert!(json["packageVersion"].is_null());

    let package = manifest("symbol-image.bantoscada");
    assert_eq!(package["format"], "package");
    assert_eq!(package["schemaVersion"], "0.37.0");
    assert_eq!(package["minRuntimeVersion"], "0.37.0");
    assert_eq!(package["packageProfile"], "banto-scada.image-project");
    assert_eq!(package["packageVersion"], 1);
}

#[test]
fn reports_legacy_version_without_migrating_it() {
    let original = manifest("legacy.project.json");
    assert_eq!(original["schemaVersion"], "0.1.0");
    assert_eq!(original["minRuntimeVersion"], "0.1.0");
}

#[test]
fn malformed_or_missing_input_has_no_success_json() {
    for name in ["automation-cases.json", "missing.project.json"] {
        let result = Command::new(env!("CARGO_BIN_EXE_scada-model"))
            .arg("manifest")
            .arg(example(name))
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert!(result.stdout.is_empty());
        assert!(!result.stderr.is_empty());
    }
}

#[test]
fn reads_unknown_project_versions_and_rejects_an_unknown_package_envelope() {
    use std::io::Write;

    let root = std::env::temp_dir().join(format!("scada-manifest-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let json = root.join("future.json");
    let package = root.join("future.bantoscada");
    let project = serde_json::json!({
        "product": "banto-scada",
        "schemaVersion": "2.0.0",
        "minRuntimeVersion": "1.5.0"
    });
    std::fs::write(&json, serde_json::json!({"manifest": project}).to_string()).unwrap();
    let versions = scada_model::manifest::read_versions(&json).unwrap();
    assert_eq!(versions.project.schema_version, "2.0.0");
    assert_eq!(versions.project.min_runtime_version, "1.5.0");

    let mut writer = zip::ZipWriter::new(std::fs::File::create(&package).unwrap());
    writer
        .start_file("manifest.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    writer
        .write_all(
            serde_json::json!({"profile": "banto-scada.image-project", "version": 99, "project": project})
                .to_string()
                .as_bytes(),
        )
        .unwrap();
    writer.finish().unwrap();
    let error = scada_model::manifest::read_versions(&package).unwrap_err();
    assert!(error.contains("version 99"), "{error}");
    std::fs::remove_file(json).unwrap();
    std::fs::remove_file(package).unwrap();
    std::fs::remove_dir(root).unwrap();
}

#[test]
fn reads_utf8_bom_without_changing_the_saved_json_or_package() {
    use std::io::Write;

    let root = std::env::temp_dir().join(format!("scada-manifest-bom-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let json = root.join("with-bom.json");
    let package = root.join("with-bom.bantoscada");
    let mut source = vec![0xef, 0xbb, 0xbf];
    source.extend(std::fs::read(example("minimal.project.json")).unwrap());
    std::fs::write(&json, &source).unwrap();

    let project: serde_json::Value = serde_json::from_slice(&source[3..]).unwrap();
    let mut writer = zip::ZipWriter::new(std::fs::File::create(&package).unwrap());
    writer
        .start_file("manifest.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    writer.write_all(&source[..3]).unwrap();
    writer
        .write_all(
            serde_json::json!({"profile": "banto-scada.image-project", "version": 1, "project": project["manifest"]})
                .to_string()
                .as_bytes(),
        )
        .unwrap();
    writer.finish().unwrap();
    let package_before = std::fs::read(&package).unwrap();

    for path in [&json, &package] {
        let result = Command::new(env!("CARGO_BIN_EXE_scada-model"))
            .arg("manifest")
            .arg(path)
            .output()
            .unwrap();
        assert!(result.status.success(), "{:?}", result.stderr);
        let versions: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(versions["schemaVersion"], "0.37.0");
        assert_eq!(versions["minRuntimeVersion"], "0.37.0");
    }
    assert_eq!(std::fs::read(&json).unwrap(), source);
    assert_eq!(std::fs::read(&package).unwrap(), package_before);
    std::fs::remove_file(json).unwrap();
    std::fs::remove_file(package).unwrap();
    std::fs::remove_dir(root).unwrap();
}
