//! Reads the declared versions without loading or migrating a Project.
use serde::{Deserialize, Serialize};
use std::{fs::File, io::Read, path::Path};

const JSON_LIMIT: u64 = 1024 * 1024;
const PACKAGE_LIMIT: u64 = 80 * 1024 * 1024;
const PACKAGE_PROFILE: &str = "banto-scada.image-project";

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ManifestVersions {
    pub product: String,
    pub schema_version: String,
    pub min_runtime_version: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectVersions {
    pub format: &'static str,
    #[serde(flatten)]
    pub project: ManifestVersions,
    pub package_profile: Option<String>,
    pub package_version: Option<u64>,
}

#[derive(Deserialize)]
struct JsonProject {
    manifest: ManifestVersions,
}

#[derive(Deserialize)]
struct PackageManifest {
    profile: String,
    version: u64,
    project: ManifestVersions,
}

/// Reports the on-disk declarations, including old or unknown Project versions.
/// It does not validate the whole Project, package checksums or asset contents.
pub fn read_versions(path: &Path) -> Result<ProjectVersions, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.len() > PACKAGE_LIMIT {
        return Err("Project must be a file no larger than 80 MiB".into());
    }

    let versions = match path.extension().and_then(|ext| ext.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case("json") => {
            let bytes = read_json(file)?;
            let doc: JsonProject = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
            ProjectVersions {
                format: "json",
                project: doc.manifest,
                package_profile: None,
                package_version: None,
            }
        }
        Some(ext) if ext.eq_ignore_ascii_case("bantoscada") => {
            let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
            let entry = archive
                .by_name("manifest.json")
                .map_err(|e| e.to_string())?;
            let bytes = read_json(entry)?;
            let manifest: PackageManifest =
                serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
            if manifest.profile != PACKAGE_PROFILE || manifest.version != 1 {
                return Err(format!(
                    "Unsupported package profile {} version {}",
                    manifest.profile, manifest.version
                ));
            }
            ProjectVersions {
                format: "package",
                project: manifest.project,
                package_profile: Some(manifest.profile),
                package_version: Some(manifest.version),
            }
        }
        _ => return Err("Expected a .json or .bantoscada Project".into()),
    };
    if versions.project.product != "banto-scada"
        || versions.project.schema_version.trim().is_empty()
        || versions.project.min_runtime_version.trim().is_empty()
    {
        return Err("Invalid Project product or version declaration".into());
    }
    Ok(versions)
}

fn read_json(input: impl Read) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    input
        .take(JSON_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > JSON_LIMIT {
        return Err("Project JSON or package manifest exceeds 1 MiB".into());
    }
    // Match the Editor's UTF-8 TextDecoder for JSON and package manifests.
    if bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
        bytes.drain(..3);
    }
    Ok(bytes)
}
