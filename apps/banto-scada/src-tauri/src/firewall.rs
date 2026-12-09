//! 段階 2 D3: the firewall rules the LAN needs, for the screen (design
//! `docs/design/runtime/scada-server-terminal-connection.md` §4.5).
//!
//! - `server_firewall_info` (Editor only): the two rules this executable
//!   needs (the LAN HTTPS listener's TCP and mDNS's UDP 5353), their values
//!   and the administrator's PowerShell to add and to remove each.
//! - `server_firewall_status` (Editor only): whether each rule is there,
//!   read without elevation (PowerShell, a few seconds; `unknown` when it
//!   cannot be read).
//!
//! Neither changes the firewall. The rules, the commands and the read are
//! `scada_server::firewall` (patterned on Banto v11.1.0's stage 1); the
//! identifier is the Tauri bundle identifier, the program this executable.
use scada_server::{
    add_command, firewall_rules, firewall_status, read_firewall, remove_command, FirewallReader,
    FirewallRule, FirewallRuleKind, FirewallRuleStatus, FirewallUnknownReason,
};
use serde::Serialize;
use std::sync::Arc;
use tauri::{AppHandle, Runtime, State};

use crate::app_mode::AppMode;

/// A rule and the commands for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FirewallRuleInfo {
    #[serde(flatten)]
    pub rule: FirewallRule,
    /// `None` without this executable's path (or one that cannot be quoted).
    pub add_command: Option<String>,
    pub remove_command: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FirewallInfo {
    /// The commands and profiles are Windows Defender Firewall's.
    pub windows: bool,
    pub identifier: String,
    pub executable_path: Option<String>,
    /// Empty when the identifier is not valid.
    pub rules: Vec<FirewallRuleInfo>,
}

/// How this host reads the firewall (the tests pass a fake).
#[derive(Clone)]
pub struct FirewallHost {
    read: Arc<FirewallReader>,
    executable: Option<String>,
}

impl FirewallHost {
    pub fn platform() -> Self {
        let executable = std::env::current_exe()
            .ok()
            .and_then(|path| path.to_str().map(str::to_owned));
        Self::with(Arc::new(read_firewall), executable)
    }

    pub fn with(read: Arc<FirewallReader>, executable: Option<String>) -> Self {
        Self { read, executable }
    }

    pub fn info(&self, identifier: &str) -> FirewallInfo {
        let rules = firewall_rules(identifier, self.executable.as_deref()).unwrap_or_default();
        FirewallInfo {
            windows: cfg!(windows),
            identifier: identifier.to_owned(),
            executable_path: self.executable.clone(),
            rules: rules
                .into_iter()
                .map(|rule| FirewallRuleInfo {
                    add_command: add_command(&rule),
                    remove_command: remove_command(&rule),
                    rule,
                })
                .collect(),
        }
    }

    pub fn status(&self, identifier: &str) -> Vec<FirewallRuleStatus> {
        match firewall_rules(identifier, self.executable.as_deref()) {
            Some(rules) => firewall_status(&rules, self.read.as_ref()),
            None => FirewallRuleKind::ALL
                .iter()
                .map(|kind| FirewallRuleStatus {
                    kind: *kind,
                    name: String::new(),
                    state: scada_server::FirewallRuleState::Unknown {
                        reason: FirewallUnknownReason::InvalidIdentifier,
                    },
                })
                .collect(),
        }
    }
}

#[tauri::command]
pub fn server_firewall_info<R: Runtime>(
    app: AppHandle<R>,
    mode: State<'_, AppMode>,
    firewall: State<'_, FirewallHost>,
) -> Result<FirewallInfo, String> {
    mode.require_editor()?;
    Ok(firewall.info(&app.config().identifier))
}

#[tauri::command]
pub async fn server_firewall_status<R: Runtime>(
    app: AppHandle<R>,
    mode: State<'_, AppMode>,
    firewall: State<'_, FirewallHost>,
) -> Result<Vec<FirewallRuleStatus>, String> {
    mode.require_editor()?;
    let identifier = app.config().identifier.clone();
    let host = firewall.inner().clone();
    tauri::async_runtime::spawn_blocking(move || host.status(&identifier))
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use scada_server::FirewallRuleState;
    use serde_json::json;

    const EXE: &str = r"C:\Program Files\Banto SCADA\banto-scada.exe";

    #[test]
    fn the_info_lists_both_rules_with_their_commands() {
        let host = FirewallHost::with(Arc::new(|_: &str| unreachable!()), Some(EXE.into()));
        let info = serde_json::to_value(host.info("dev.tyaro.banto-scada")).unwrap();
        assert_eq!(info["identifier"], "dev.tyaro.banto-scada");
        assert_eq!(info["executablePath"], EXE);
        let rules = info["rules"].as_array().unwrap();
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0]["kind"], "lanTcp");
        assert_eq!(rules[0]["name"], "dev.tyaro.banto-scada.lan.tcp.program");
        assert_eq!(rules[0]["protocol"], "TCP");
        assert_eq!(rules[0]["localPort"], json!(null));
        assert_eq!(rules[0]["profiles"], json!(["Private", "Domain"]));
        assert_eq!(rules[0]["remoteAddress"], "LocalSubnet");
        assert!(rules[0]["addCommand"]
            .as_str()
            .unwrap()
            .contains(r"-Program 'C:\Program Files\Banto SCADA\banto-scada.exe'"));
        assert_eq!(rules[1]["kind"], "mdns");
        assert_eq!(rules[1]["localPort"], 5353);
        assert!(rules[1]["removeCommand"]
            .as_str()
            .unwrap()
            .contains("Remove-NetFirewallRule -Name $n"));
    }

    #[test]
    fn without_the_path_there_is_no_add_or_remove_command() {
        let host = FirewallHost::with(Arc::new(|_: &str| unreachable!()), None);
        let info = host.info("dev.tyaro.banto-scada");
        assert!(info.rules.iter().all(|r| r.add_command.is_none()));
        assert!(info.rules.iter().all(|r| r.remove_command.is_none()));
    }

    #[test]
    fn an_invalid_identifier_lists_no_rule_and_reads_nothing() {
        let host = FirewallHost::with(Arc::new(|_: &str| unreachable!()), Some(EXE.into()));
        assert!(host.info("bad id").rules.is_empty());
        assert!(host.status("bad id").iter().all(|s| s.state
            == FirewallRuleState::Unknown {
                reason: FirewallUnknownReason::InvalidIdentifier
            }));
    }

    #[test]
    fn the_status_reads_through_the_host() {
        let host = FirewallHost::with(
            Arc::new(|script: &str| {
                assert!(script.contains("'x.y.lan.udp.mdns'"));
                Ok(json!({
                    "x.y.lan.tcp.program": {"s": "missing"},
                    "x.y.lan.udp.mdns": {"s": "error"},
                })
                .to_string())
            }),
            Some(EXE.into()),
        );
        let states: Vec<_> = host.status("x.y").into_iter().map(|s| s.state).collect();
        assert_eq!(
            states,
            [
                FirewallRuleState::Missing,
                FirewallRuleState::Unknown {
                    reason: FirewallUnknownReason::QueryFailed
                }
            ]
        );
    }
}
