//! Converts a saved Project of a supported older version into a new file of
//! the current version. Contract: docs/design/editor/project-compatibility.md
use crate::{
    manifest::{read_json, Format, ProjectVersions, PACKAGE_LIMIT, PACKAGE_PROFILE},
    package::{self, Package},
    Project, CURRENT_VERSION,
};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::Path,
};

#[derive(Debug, Serialize)]
pub struct Conversion {
    pub input: ProjectVersions,
    pub output: ProjectVersions,
    /// Every difference between the two documents, by JSON Pointer. An
    /// empty list means that the input already was a current Project.
    pub changes: Vec<Change>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Change {
    Added {
        path: String,
        after: Value,
    },
    /// The value is gone from this place; an `Added` says where it went.
    Removed {
        path: String,
        before: Value,
    },
    Changed {
        path: String,
        before: Value,
        after: Value,
    },
}

/// Reads and checks `input`, and writes the converted Project to the new file
/// `output`. The input is never written and an existing output never replaced;
/// on an error no output file is left.
pub fn convert_file(input: &Path, output: &Path) -> Result<Conversion, String> {
    let format = Format::of(input)?;
    if Format::of(output)? != format {
        return Err("The output must have the same extension as the input".into());
    }
    let source = load(input, format)?;
    let converted = Package {
        document: convert_document(&source.document)?,
        assets: source.assets.clone(),
    };
    let bytes = match format {
        Format::Json => package::json_bytes(&converted.document)?,
        Format::Package => package::write(&converted)?,
    };
    if bytes.len() as u64 > PACKAGE_LIMIT {
        return Err("The converted Project exceeds 80 MiB".into());
    }
    let mut changes = Vec::new();
    diff("", &source.document, &converted.document, &mut changes);
    let report = Conversion {
        input: versions(format, &source.document)?,
        output: versions(format, &converted.document)?,
        changes,
    };

    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)
        .map_err(|e| format!("Cannot create the output: {e}"))?;
    let written = file
        .write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(|e| e.to_string());
    drop(file);
    let checked = written.and_then(|()| {
        let saved = load(output, format)?;
        if saved.document != converted.document || saved.assets != converted.assets {
            return Err("The output differs from the converted Project".into());
        }
        Ok(())
    });
    if let Err(error) = checked {
        // Created by this call, so it is ours to remove.
        return Err(match fs::remove_file(output) {
            Ok(()) => error,
            Err(left) => format!("{error}; the incomplete output could not be removed: {left}"),
        });
    }
    Ok(report)
}

/// `Project::from_json` checks the input as its own version and carries it to
/// the oldest version that is still saved; from there only the version differs.
fn convert_document(source: &Value) -> Result<Value, String> {
    let mut document = Project::from_json(&source.to_string())?
        .saved_value()
        .clone();
    document["manifest"]["schemaVersion"] = CURRENT_VERSION.into();
    document["manifest"]["minRuntimeVersion"] = CURRENT_VERSION.into();
    let project = Project::from_json(&document.to_string())
        .map_err(|e| format!("The converted Project is invalid: {e}"))?;
    if project.saved_value() != &document {
        return Err("The converted Project does not read back unchanged".into());
    }
    Ok(document)
}

pub(crate) fn load(path: &Path, format: Format) -> Result<Package, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.len() > PACKAGE_LIMIT {
        return Err("Project must be a file no larger than 80 MiB".into());
    }
    let loaded = match format {
        Format::Json => Package {
            document: serde_json::from_slice(&read_json(file)?).map_err(|e| e.to_string())?,
            assets: BTreeMap::new(),
        },
        Format::Package => {
            let mut bytes = Vec::new();
            file.take(PACKAGE_LIMIT + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
            package::read(&bytes)?
        }
    };
    check_assets(&loaded)?;
    Ok(loaded)
}

/// The files are exactly the declared originals. Like the Editor, a JSON file
/// that declares images is refused: it does not carry them.
fn check_assets(package: &Package) -> Result<(), String> {
    let mut declared = BTreeSet::new();
    for asset in package.document["assets"].as_array().into_iter().flatten() {
        let hash = asset["sha256"].as_str().unwrap_or_default();
        let extension = match asset["mime"].as_str() {
            Some("image/png") => "png",
            _ => "jpg",
        };
        let name = format!("assets/{hash}.{extension}");
        let Some(data) = package.assets.get(&name) else {
            return Err(format!("The image {name} is not in the file"));
        };
        if package::sha256(data) != hash || asset["byteLength"] != data.len() {
            return Err(format!("The image {name} differs from its declaration"));
        }
        declared.insert(name);
    }
    match package.assets.keys().find(|name| !declared.contains(*name)) {
        Some(name) => Err(format!("The image {name} is not declared")),
        None => Ok(()),
    }
}

fn versions(format: Format, document: &Value) -> Result<ProjectVersions, String> {
    let package = format == Format::Package;
    Ok(ProjectVersions {
        format: format.name(),
        project: serde_json::from_value(document["manifest"].clone()).map_err(|e| e.to_string())?,
        package_profile: package.then(|| PACKAGE_PROFILE.into()),
        package_version: package.then_some(1),
    })
}

fn diff(path: &str, before: &Value, after: &Value, changes: &mut Vec<Change>) {
    let child = |key: &str| format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"));
    match (before, after) {
        (Value::Object(old), Value::Object(new)) => {
            for (key, value) in old {
                match new.get(key) {
                    Some(next) => diff(&child(key), value, next, changes),
                    None => changes.push(Change::Removed {
                        path: child(key),
                        before: value.clone(),
                    }),
                }
            }
            for (key, value) in new.iter().filter(|(key, _)| !old.contains_key(*key)) {
                changes.push(Change::Added {
                    path: child(key),
                    after: value.clone(),
                });
            }
        }
        (Value::Array(old), Value::Array(new)) if old.len() == new.len() => {
            for (index, (value, next)) in old.iter().zip(new).enumerate() {
                diff(&child(&index.to_string()), value, next, changes);
            }
        }
        _ if before != after => changes.push(Change::Changed {
            path: path.into(),
            before: before.clone(),
            after: after.clone(),
        }),
        _ => {}
    }
}
