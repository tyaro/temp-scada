//! The image package (`*.bantoscada`): the same envelope the Editor writes
//! (`apps/banto-scada/src/lib/project-package.ts`).
use crate::manifest::{strip_bom, JSON_LIMIT, PACKAGE_PROFILE};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::{Cursor, Read, Write},
};

const TOTAL_LIMIT: u64 = 67 * 1024 * 1024;

/// A package whose names, sizes and checksums were checked. The Project
/// itself and the declared assets are not checked here.
pub struct Package {
    /// The Project document, with its manifest put back.
    pub document: Value,
    /// `assets/<sha256>.<png|jpg>` and the original bytes.
    pub assets: BTreeMap<String, Vec<u8>>,
}

pub fn read(bytes: &[u8]) -> Result<Package, String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    if !(3..=131).contains(&zip.len()) {
        return Err("Unexpected number of files in the package".into());
    }
    let mut files = BTreeMap::new();
    let mut total = 0_u64;
    for index in 0..zip.len() {
        let mut file = zip.by_index(index).map_err(|e| e.to_string())?;
        let name = file.name().to_owned();
        let known = matches!(
            name.as_str(),
            "manifest.json" | "project.json" | "checksums.json"
        );
        if !known && !valid_asset_path(&name) {
            return Err(format!("Unexpected file in the package: {name}"));
        }
        let limit = if known { JSON_LIMIT } else { TOTAL_LIMIT };
        let mut data = Vec::new();
        file.by_ref()
            .take(limit + 1)
            .read_to_end(&mut data)
            .map_err(|e| e.to_string())?;
        total += data.len() as u64;
        if data.len() as u64 > limit || total > TOTAL_LIMIT {
            return Err("The package contents are too large".into());
        }
        if files.insert(name, data).is_some() {
            return Err("The package has a duplicate file".into());
        }
    }
    let checksums: BTreeMap<String, String> =
        serde_json::from_value(take_json(&mut files, "checksums.json")?)
            .map_err(|e| e.to_string())?;
    if checksums.len() != files.len()
        || files
            .iter()
            .any(|(name, data)| checksums.get(name) != Some(&sha256(data)))
    {
        return Err("The package checksums do not match".into());
    }
    let mut envelope = take_json(&mut files, "manifest.json")?;
    if envelope["profile"] != PACKAGE_PROFILE || envelope["version"] != 1 {
        return Err("Unsupported package profile or version".into());
    }
    // Like the Editor: nothing that is declared may be dropped unseen.
    if envelope.as_object().is_none_or(|fields| {
        fields
            .keys()
            .any(|key| !matches!(key.as_str(), "profile" | "project" | "version"))
    }) {
        return Err("manifest.json has an unknown field".into());
    }
    let mut document = take_json(&mut files, "project.json")?;
    let fields = document
        .as_object_mut()
        .ok_or("The package Project is not an object")?;
    if fields.contains_key("manifest") {
        return Err("project.json has a second manifest".into());
    }
    fields.insert("manifest".into(), envelope["project"].take());
    Ok(Package {
        document,
        assets: files,
    })
}

/// Writes the package uncompressed, like the Editor.
pub fn write(package: &Package) -> Result<Vec<u8>, String> {
    let mut content = package.document.clone();
    let manifest = content
        .as_object_mut()
        .and_then(|fields| fields.remove("manifest"))
        .ok_or("The Project has no manifest")?;
    let mut files = package.assets.clone();
    files.insert(
        "manifest.json".into(),
        json_bytes(&json!({"profile": PACKAGE_PROFILE, "version": 1, "project": manifest}))?,
    );
    files.insert("project.json".into(), json_bytes(&content)?);
    let checksums: BTreeMap<&String, String> = files
        .iter()
        .map(|(name, data)| (name, sha256(data)))
        .collect();
    let checksums = json_bytes(&json!(checksums))?;
    files.insert("checksums.json".into(), checksums);

    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, data) in &files {
        zip.start_file(name.as_str(), options)
            .map_err(|e| e.to_string())?;
        zip.write_all(data).map_err(|e| e.to_string())?;
    }
    Ok(zip.finish().map_err(|e| e.to_string())?.into_inner())
}

/// Readable JSON, or compact JSON when only that fits the reader's limit.
pub(crate) fn json_bytes(value: &Value) -> Result<Vec<u8>, String> {
    let pretty = serde_json::to_string_pretty(value).map_err(|e| e.to_string())? + "\n";
    let text = if pretty.len() as u64 > JSON_LIMIT {
        value.to_string()
    } else {
        pretty
    };
    if text.len() as u64 > JSON_LIMIT {
        return Err("Project JSON exceeds 1 MiB".into());
    }
    Ok(text.into_bytes())
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn take_json(files: &mut BTreeMap<String, Vec<u8>>, name: &str) -> Result<Value, String> {
    let bytes = files
        .remove(name)
        .ok_or_else(|| format!("The package has no {name}"))?;
    serde_json::from_slice(strip_bom(&bytes)).map_err(|e| format!("{name}: {e}"))
}

fn valid_asset_path(name: &str) -> bool {
    let Some((hash, extension)) = name
        .strip_prefix("assets/")
        .and_then(|tail| tail.rsplit_once('.'))
    else {
        return false;
    };
    hash.len() == 64
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        && matches!(extension, "png" | "jpg")
}
