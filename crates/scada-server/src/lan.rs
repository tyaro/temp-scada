//! The LAN listener's setting (design §3-5, §5.1; S9b-4a).
//!
//! Off by default: other terminals reach the server only after the LAN
//! listener is enabled explicitly, and then only over TLS. The setting lives
//! in the profile ([`LAN_LISTEN_FILE`]); without the file the listener is
//! off. Changing it is an operation of the server's terminal in the
//! commissioning phase ([`crate::ServerCore::set_lan_listen`]).

use std::fs;
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{ErrorCode, ServerError};
use crate::profile::write_atomically;

/// File of the LAN listener's setting inside the profile directory.
pub const LAN_LISTEN_FILE: &str = "lan-listen.json";
const LAN_LISTEN_TMP_FILE: &str = "lan-listen.json.tmp";
const FORMAT_VERSION: u64 = 1;
/// The LAN port unless the setting names another.
pub const DEFAULT_LAN_PORT: u16 = 8740;

/// Whether and where the server listens for other terminals (HTTPS and WSS
/// only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LanListen {
    pub enabled: bool,
    /// The address to bind: one of this computer's addresses, or `0.0.0.0`
    /// for all of them.
    pub address: IpAddr,
    /// The port; `0` picks a free one (tests).
    pub port: u16,
}

impl Default for LanListen {
    fn default() -> Self {
        Self {
            enabled: false,
            address: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            port: DEFAULT_LAN_PORT,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LanListenFile {
    format_version: u64,
    enabled: bool,
    address: IpAddr,
    port: u16,
}

/// The stored setting; the default (off) without the file. A file that
/// cannot be read is [`ErrorCode::ProfileCorrupt`] and left untouched.
pub(crate) fn load(dir: &Path) -> Result<LanListen, ServerError> {
    let path = dir.join(LAN_LISTEN_FILE);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(LanListen::default()),
        Err(e) => return Err(ServerError::storage("cannot read the LAN setting", e)),
    };
    let corrupt = |detail: String| {
        ServerError::new(
            ErrorCode::ProfileCorrupt,
            format!("{} cannot be read: {detail}", path.display()),
        )
    };
    let file: LanListenFile = serde_json::from_slice(&bytes).map_err(|e| corrupt(e.to_string()))?;
    if file.format_version != FORMAT_VERSION {
        return Err(corrupt(format!(
            "unsupported format version {}",
            file.format_version
        )));
    }
    Ok(LanListen {
        enabled: file.enabled,
        address: file.address,
        port: file.port,
    })
}

/// Replaces the stored setting atomically.
pub(crate) fn save(dir: &Path, setting: &LanListen) -> Result<(), ServerError> {
    let body = serde_json::to_vec_pretty(&LanListenFile {
        format_version: FORMAT_VERSION,
        enabled: setting.enabled,
        address: setting.address,
        port: setting.port,
    })
    .map_err(|e| ServerError::storage("cannot encode the LAN setting", e))?;
    write_atomically(dir, LAN_LISTEN_TMP_FILE, &dir.join(LAN_LISTEN_FILE), &body)
        .map_err(|e| ServerError::storage("cannot write the LAN setting", e))
}
