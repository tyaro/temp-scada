use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn example(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(name)
}

struct Dir(PathBuf);
impl Dir {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("scada-convert-{name}-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn convert(input: &Path, output: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_scada-model"))
        .arg("convert")
        .args([input, output])
        .output()
        .unwrap()
}

fn report(input: &Path, output: &Path) -> Value {
    let result = convert(input, output);
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(result.status.success(), "{error}");
    serde_json::from_slice(&result.stdout).unwrap()
}

/// The conversion fails with `reason`, prints no report and leaves no output.
fn refused(input: &Path, output: &Path, reason: &str) {
    let result = convert(input, output);
    let error = String::from_utf8_lossy(&result.stderr).into_owned();
    assert!(!result.status.success());
    assert!(result.stdout.is_empty());
    assert!(error.contains(reason), "{error}");
    assert!(!output.exists());
}

fn read(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

/// Undoing the reported changes must give the input back: nothing is unreported.
fn undo(mut document: Value, changes: &[Value]) -> Value {
    for change in changes {
        let path = change["path"].as_str().unwrap();
        let (parent, key) = path.rsplit_once('/').unwrap();
        let parent = document.pointer_mut(parent).unwrap();
        match change["kind"].as_str().unwrap() {
            "added" => {
                assert_eq!(
                    parent.as_object_mut().unwrap().remove(key),
                    change.get("after").cloned()
                );
            }
            "removed" => {
                parent[key] = change["before"].clone();
            }
            "changed" => {
                assert_eq!(parent[key], change["after"]);
                parent[key] = change["before"].clone();
            }
            other => panic!("{other}"),
        }
    }
    document
}

#[test]
fn the_previous_version_changes_only_its_version() {
    let dir = Dir::new("previous");
    let input = dir.join("old.project.json");
    let output = dir.join("new.project.json");
    let bytes = fs::read(example("process.project.json")).unwrap();
    fs::write(&input, &bytes).unwrap();
    let report = report(&input, &output);
    assert_eq!(report["input"]["schemaVersion"], "0.37.0");
    assert_eq!(report["output"]["schemaVersion"], "0.38.0");
    assert_eq!(
        report["changes"],
        json!([
            {"kind": "changed", "path": "/manifest/minRuntimeVersion", "before": "0.37.0", "after": "0.38.0"},
            {"kind": "changed", "path": "/manifest/schemaVersion", "before": "0.37.0", "after": "0.38.0"},
        ])
    );
    assert_eq!(fs::read(&input).unwrap(), bytes);
    let changes = report["changes"].as_array().unwrap();
    assert_eq!(undo(read(&output), changes), read(&input));

    // Converting a current Project is a checked copy.
    let again = dir.join("again.json");
    let repeated = self::report(&output, &again);
    assert_eq!(repeated["changes"], json!([]));
    assert_eq!(read(&again), read(&output));
}

#[test]
fn the_legacy_version_reports_every_change_and_matches_the_shared_sample() {
    let dir = Dir::new("legacy");
    let output = dir.join("new.json");
    let report = report(&example("legacy.project.json"), &output);
    assert_eq!(report["input"]["schemaVersion"], "0.1.0");
    let changes = report["changes"].as_array().unwrap();
    assert!(changes.iter().any(|change| change["kind"] == "removed"));
    let converted = read(&output);
    // The Editor's conversion is compared with the same file (project-convert.test.ts).
    assert_eq!(converted, read(&example("legacy-converted.project.json")));
    assert_eq!(
        undo(converted, changes),
        read(&example("legacy.project.json"))
    );
}

#[test]
fn normalized_line_ends_are_reported() {
    let dir = Dir::new("text");
    let input = dir.join("old.json");
    let mut project = read(&example("minimal.project.json"));
    let object = project["screens"][0]["objects"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|object| object["shape"]["type"] == "text")
        .unwrap();
    object["shape"]["text"] = json!("a\r\nb");
    fs::write(&input, project.to_string()).unwrap();
    let report = report(&input, &dir.join("new.json"));
    assert!(report["changes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|change| { change["before"] == "a\r\nb" && change["after"] == "a\nb" }));
}

#[test]
fn a_package_keeps_its_original_images() {
    let dir = Dir::new("package");
    let input = example("symbol-image.bantoscada");
    let output = dir.join("new.bantoscada");
    let report = report(&input, &output);
    assert_eq!(report["output"]["format"], "package");
    assert_eq!(report["output"]["schemaVersion"], "0.38.0");
    assert_eq!(report["changes"].as_array().unwrap().len(), 2);
    let open = |path: &Path| scada_model::package::read(&fs::read(path).unwrap()).unwrap();
    let (old, new) = (open(&input), open(&output));
    assert!(!old.assets.is_empty());
    assert_eq!(old.assets, new.assets);
    // The Editor opens this committed output (project-convert.test.ts).
    let sample = open(&example("symbol-image-converted.bantoscada"));
    assert_eq!(sample.document, new.document);
    assert_eq!(sample.assets, new.assets);
}

#[test]
fn an_unsupported_or_broken_project_is_refused_without_an_output() {
    let dir = Dir::new("refused");
    let input = dir.join("old.json");
    let output = dir.join("new.json");
    let mut project = read(&example("minimal.project.json"));
    for version in ["0.36.0", "0.39.0"] {
        project["manifest"]["schemaVersion"] = json!(version);
        fs::write(&input, project.to_string()).unwrap();
        refused(&input, &output, version);
    }
    project["manifest"]["schemaVersion"] = json!("0.37.0");
    project["futureFeature"] = json!(true);
    fs::write(&input, project.to_string()).unwrap();
    refused(&input, &output, "futureFeature");
    fs::write(&input, "{").unwrap();
    refused(&input, &output, "Cannot convert Project");
    refused(&example("missing.json"), &output, "Cannot convert Project");
    refused(
        &example("minimal.project.json"),
        &dir.join("new.bantoscada"),
        "same extension",
    );
    // A JSON file does not carry the images that it declares.
    refused(&example("symbol-image.project.json"), &output, "image");
}

#[test]
fn a_package_with_changed_or_undeclared_images_is_refused() {
    let dir = Dir::new("images");
    let input = dir.join("old.bantoscada");
    let output = dir.join("new.bantoscada");
    let source =
        scada_model::package::read(&fs::read(example("symbol-image.bantoscada")).unwrap()).unwrap();
    let write = |package: &scada_model::package::Package| {
        fs::write(&input, scada_model::package::write(package).unwrap()).unwrap();
    };
    let copy = || scada_model::package::Package {
        document: source.document.clone(),
        assets: source.assets.clone(),
    };
    // The checksums match, but not the hash in the name and the declaration.
    let mut changed = copy();
    changed.assets.values_mut().next().unwrap()[0] ^= 1;
    write(&changed);
    refused(&input, &output, "differs from its declaration");
    let mut extra = copy();
    extra
        .assets
        .insert(format!("assets/{}.png", "0".repeat(64)), vec![1]);
    write(&extra);
    refused(&input, &output, "not declared");
    let mut missing = copy();
    missing.assets.clear();
    write(&missing);
    refused(&input, &output, "is not in the file");

    let mut bytes = fs::read(example("symbol-image.bantoscada")).unwrap();
    let middle = bytes.len() / 2;
    bytes.truncate(middle);
    fs::write(&input, bytes).unwrap();
    refused(&input, &output, "Cannot convert Project");
}

/// A package whose checksums match whatever `edit` made of its two JSON files.
fn repack(edit: impl FnOnce(&mut Value, &mut Value)) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    use std::io::{Cursor, Write};
    let source =
        scada_model::package::read(&fs::read(example("symbol-image.bantoscada")).unwrap()).unwrap();
    let mut content = source.document;
    let project = content.as_object_mut().unwrap().remove("manifest").unwrap();
    let mut envelope =
        json!({"profile": "banto-scada.image-project", "version": 1, "project": project});
    edit(&mut envelope, &mut content);
    let mut files = source.assets;
    files.insert("manifest.json".into(), envelope.to_string().into_bytes());
    files.insert("project.json".into(), content.to_string().into_bytes());
    let checksums: std::collections::BTreeMap<_, _> = files
        .iter()
        .map(|(name, data)| (name.clone(), format!("{:x}", Sha256::digest(data))))
        .collect();
    files.insert(
        "checksums.json".into(),
        json!(checksums).to_string().into_bytes(),
    );
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in &files {
        zip.start_file(name.as_str(), zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn a_package_with_a_second_manifest_or_an_unknown_field_is_refused() {
    let dir = Dir::new("envelope");
    let input = dir.join("old.bantoscada");
    let output = dir.join("new.bantoscada");
    // The helper itself makes a package that converts.
    fs::write(&input, repack(|_, _| {})).unwrap();
    report(&input, &dir.join("plain.bantoscada"));

    let other = json!({"projectId": "0199f200-0000-7000-8000-00000000ffff"});
    for manifest in [other, Value::Null] {
        let bytes = repack(|_, content| content["manifest"] = manifest);
        fs::write(&input, bytes).unwrap();
        refused(&input, &output, "second manifest");
    }
    let bytes = repack(|envelope, _| envelope["note"] = json!("dropped"));
    fs::write(&input, bytes).unwrap();
    refused(&input, &output, "unknown field");
}

#[test]
fn an_existing_output_is_kept() {
    let dir = Dir::new("existing");
    let input = dir.join("old.json");
    let output = dir.join("new.json");
    fs::copy(example("minimal.project.json"), &input).unwrap();
    fs::write(&output, "mine").unwrap();
    for target in [&output, &input] {
        let before = fs::read(target).unwrap();
        let result = convert(&input, target);
        assert!(!result.status.success());
        assert!(result.stdout.is_empty());
        assert_eq!(fs::read(target).unwrap(), before);
    }
}
