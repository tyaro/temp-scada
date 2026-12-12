//! Browser operator policy. This file does not start a listener or issue credentials.
use crate::{profile::write_atomically, ErrorCode, ServerError, ServiceId};
use serde::{Deserialize, Serialize};
use std::{fs, io::ErrorKind, path::Path};

const FILE: &str = "browser-mode.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BrowserMode {
    LoginRequired,
    FullOperationWithoutLogin,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Setting {
    version: u32,
    service_id: ServiceId,
    mode: BrowserMode,
}

pub(crate) fn load(dir: &Path, service: ServiceId) -> Result<BrowserMode, ServerError> {
    let data = match fs::read(dir.join(FILE)) {
        Ok(data) => data,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(BrowserMode::LoginRequired),
        Err(e) => return Err(ServerError::storage("cannot read browser mode", e)),
    };
    serde_json::from_slice::<Setting>(&data)
        .ok()
        .filter(|s| s.version == 1 && s.service_id == service)
        .map(|s| s.mode)
        .ok_or_else(|| ServerError::new(ErrorCode::SettingCorrupt, "invalid browser mode"))
}

pub(crate) fn save(
    dir: &Path,
    service_id: ServiceId,
    mode: BrowserMode,
) -> Result<(), ServerError> {
    let data = serde_json::to_vec(&Setting {
        version: 1,
        service_id,
        mode,
    })
    .map_err(|e| ServerError::storage("cannot encode browser mode", e))?;
    write_atomically(dir, "browser-mode.json.tmp", &dir.join(FILE), &data)
        .map_err(|e| ServerError::storage("cannot save browser mode", e))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn browser_mode_is_opt_in_and_bound_to_the_service() {
        let id = ServiceId::generate();
        let dir = std::env::temp_dir().join(format!("scada-mode-{id}"));
        fs::create_dir(&dir).unwrap();
        assert_eq!(load(&dir, id).unwrap(), BrowserMode::LoginRequired);
        save(&dir, id, BrowserMode::FullOperationWithoutLogin).unwrap();
        assert_eq!(
            load(&dir, id).unwrap(),
            BrowserMode::FullOperationWithoutLogin
        );
        assert!(load(&dir, ServiceId::generate()).is_err());
        fs::write(dir.join(FILE), b"{}").unwrap();
        assert!(load(&dir, id).is_err());
        save(&dir, id, BrowserMode::LoginRequired).unwrap();
        assert_eq!(load(&dir, id).unwrap(), BrowserMode::LoginRequired);
        fs::remove_file(dir.join(FILE)).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
