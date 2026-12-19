//! host 1 (S9b-2, design §3-3, §3-4, §3-12): the terminal's server
//! connection setting, the launch decision, and the embedded core.
//!
//! The setting belongs to the terminal (not the Project, not the server
//! profile) and is read once at start; it is never switched while running.
//! The decision follows upstream T16-2: in local mode a healthy local service
//! is used, a stopped or missing one leaves the core to be embedded, and an
//! undetermined one embeds nothing. Shared mode never embeds: a failed
//! connection is shown as "not connected" (design §2).

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::advertise::{AdvertiseSetup, AdvertiseStatus, Advertiser, ServiceRecord};
use crate::alarm_server::mirror::ProvisionalGateStatus;
use crate::alarm_server::relay::AlarmServerStatus;
use crate::alarm_setting::{AlarmKeyStore, AlarmSettingView, AlarmSource};
use crate::api::StatusResponse;
use crate::browser_tls::BrowserAccess;
use crate::client::ServerClient;
use crate::core::{ServerConfig, ServerCore};
use crate::error::{ErrorCode, ServerError};
use crate::ids::{PairingId, ServiceId, TerminalId};
use crate::lan::LanListen;
use crate::link::{KeyName, LinkState, SharedKeys, SharedLink};
use crate::listen::{LanListener, Listener};
use crate::terminal_client::TerminalClient;
use crate::terminals::TerminalInfo;
use crate::tls::CertificateFingerprint;
use std::sync::Arc;

/// File name of the connection setting inside the terminal's data directory.
pub const CONNECTION_FILE: &str = "server-connection.json";
/// Marks a terminal whose connection setting has been stored once. With the
/// marker and without [`CONNECTION_FILE`], the setting was lost: the terminal
/// is held until the setting is stored again, never defaulted to local
/// (#483 owner). Without both, it is a first start.
pub const CONFIGURED_MARKER: &str = "server-connection.configured";
const CONNECTION_TMP_FILE: &str = "server-connection.json.tmp";
const CONNECTION_FORMAT_VERSION: u64 = 1;

/// Where this terminal's server is (design §3-4).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum ConnectionSetting {
    /// Run the server on this terminal (embedded while no service host
    /// exists). The default.
    #[default]
    Local,
    /// Connect to another terminal's server. The `serviceId` must match the
    /// server's, or the terminal does not connect (design §3-10).
    ///
    /// An `https://` URL needs the fingerprint of the server's LAN
    /// certificate (design §5.1, S9b-4b1); an `http://` one (loopback only)
    /// takes none.
    ///
    /// `terminalId` names the registration's key (design §5.4.5, the account
    /// `<serviceId>/<terminalId>`): a pairing stores it with the rest, and
    /// storing the setting is the one point where the terminal switches to
    /// the new key. Without it (a registration made by the enrollment code
    /// before A5 removed it) the key is the account `<serviceId>`.
    #[serde(rename_all = "camelCase")]
    Shared {
        url: String,
        service_id: ServiceId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        certificate_fingerprint: Option<CertificateFingerprint>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        terminal_id: Option<TerminalId>,
    },
}

impl ConnectionSetting {
    /// The key-store name of a shared setting's registration.
    pub fn key_name(&self) -> Option<KeyName> {
        match self {
            Self::Local => None,
            Self::Shared {
                service_id,
                terminal_id,
                ..
            } => Some(KeyName {
                service_id: *service_id,
                terminal_id: *terminal_id,
            }),
        }
    }
}

impl ConnectionSetting {
    /// Checks the values a terminal may store: a shared URL is `http://` or
    /// `https://` with a host; `https://` comes with the certificate's
    /// fingerprint and `http://` without one. (Whether plain HTTP is allowed
    /// off loopback is decided by the connection, S9b-4a.)
    pub fn validate(&self) -> Result<(), ServerError> {
        match self {
            Self::Local => Ok(()),
            Self::Shared {
                url,
                certificate_fingerprint,
                ..
            } => {
                validate_url(url)?;
                match (url.starts_with("https://"), certificate_fingerprint) {
                    (true, None) => Err(invalid_setting(
                        "an https:// server URL needs the fingerprint of the server's certificate",
                    )),
                    (false, Some(_)) => Err(invalid_setting(
                        "a certificate fingerprint is only for an https:// server URL",
                    )),
                    _ => Ok(()),
                }
            }
        }
    }
}

/// The URL form the connection (S9b-3, S9b-4) accepts: `http` or `https`, a
/// host, an optional port, and nothing else (no user, path, query or
/// fragment). Parsed, not pattern-matched, so `https://:8740` is refused
/// (#483 owner).
pub(crate) fn validate_url(text: &str) -> Result<(), ServerError> {
    // The parser forgives extra slashes (`https:///x`) and trims blanks; the
    // stored text must already be the plain form.
    let authority = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"));
    if authority.is_none_or(|rest| rest.starts_with('/')) || text.chars().any(char::is_whitespace) {
        return Err(invalid_setting(
            "the server URL must start with http:// or https:// followed by a host",
        ));
    }
    let url = url::Url::parse(text)
        .map_err(|e| invalid_setting(&format!("the server URL cannot be read: {e}")))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(invalid_setting(
            "the server URL must be http:// or https://",
        ));
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err(invalid_setting("the server URL must name a host"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid_setting("the server URL must not carry a user"));
    }
    if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
        return Err(invalid_setting(
            "the server URL must not carry a path, query or fragment",
        ));
    }
    Ok(())
}

fn invalid_setting(message: &str) -> ServerError {
    ServerError::new(ErrorCode::InvalidSetting, message)
}

/// The stored form. Spelled out rather than flattened, because serde does not
/// combine `flatten` with `deny_unknown_fields`.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ConnectionFile {
    format_version: u64,
    mode: ConnectionMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    service_id: Option<ServiceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    certificate_fingerprint: Option<CertificateFingerprint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    terminal_id: Option<TerminalId>,
}

impl ConnectionFile {
    fn new(setting: &ConnectionSetting) -> Self {
        let (mode, url, service_id, certificate_fingerprint, terminal_id) = match setting {
            ConnectionSetting::Local => (ConnectionMode::Local, None, None, None, None),
            ConnectionSetting::Shared {
                url,
                service_id,
                certificate_fingerprint,
                terminal_id,
            } => (
                ConnectionMode::Shared,
                Some(url.clone()),
                Some(*service_id),
                *certificate_fingerprint,
                *terminal_id,
            ),
        };
        Self {
            format_version: CONNECTION_FORMAT_VERSION,
            mode,
            url,
            service_id,
            certificate_fingerprint,
            terminal_id,
        }
    }

    fn setting(self) -> Result<ConnectionSetting, String> {
        match (
            self.mode,
            self.url,
            self.service_id,
            self.certificate_fingerprint,
            self.terminal_id,
        ) {
            (ConnectionMode::Local, None, None, None, None) => Ok(ConnectionSetting::Local),
            (
                ConnectionMode::Shared,
                Some(url),
                Some(service_id),
                certificate_fingerprint,
                terminal_id,
            ) => Ok(ConnectionSetting::Shared {
                url,
                service_id,
                certificate_fingerprint,
                terminal_id,
            }),
            (ConnectionMode::Local, ..) => Err(
                "local mode takes no url, serviceId, certificateFingerprint or terminalId".into(),
            ),
            (ConnectionMode::Shared, ..) => Err("shared mode needs url and serviceId".into()),
        }
    }
}

/// Reads the connection setting from the terminal's data directory.
///
/// - No file on a terminal never configured (no [`CONFIGURED_MARKER`]): the
///   default (local), a first start.
/// - No file on a configured terminal: [`ErrorCode::SettingMissing`]; a lost
///   shared setting must not turn the terminal into a local server.
/// - A file that cannot be read as the current format:
///   [`ErrorCode::SettingCorrupt`], left untouched.
pub fn load_connection_setting(dir: &Path) -> Result<ConnectionSetting, ServerError> {
    read_connection_setting(dir).map(Option::unwrap_or_default)
}

/// Like [`load_connection_setting`], with `None` for a first start.
pub(crate) fn read_connection_setting(
    dir: &Path,
) -> Result<Option<ConnectionSetting>, ServerError> {
    let path = dir.join(CONNECTION_FILE);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return match fs::metadata(dir.join(CONFIGURED_MARKER)) {
                Ok(_) => Err(ServerError::new(
                    ErrorCode::SettingMissing,
                    format!(
                        "{} is missing on a configured terminal; store the setting again",
                        path.display()
                    ),
                )),
                Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
                Err(e) => Err(ServerError::storage("cannot read the configured marker", e)),
            };
        }
        Err(e) => {
            return Err(ServerError::storage(
                "cannot read the connection setting",
                e,
            ))
        }
    };
    let corrupt = |detail: String| {
        ServerError::new(
            ErrorCode::SettingCorrupt,
            format!("{} cannot be read: {detail}", path.display()),
        )
    };
    let file: ConnectionFile =
        serde_json::from_slice(&bytes).map_err(|e| corrupt(e.to_string()))?;
    if file.format_version != CONNECTION_FORMAT_VERSION {
        return Err(corrupt(format!(
            "unsupported format version {}",
            file.format_version
        )));
    }
    let setting = file.setting().map_err(corrupt)?;
    setting.validate().map_err(|e| corrupt(e.message))?;
    Ok(Some(setting))
}

/// Stores the connection setting for the next start (it does not change the
/// running terminal). The file is replaced atomically.
pub fn save_connection_setting(dir: &Path, setting: &ConnectionSetting) -> Result<(), ServerError> {
    setting.validate()?;
    // The connection's own route rules too (an IP address; plain http only
    // to loopback): a setting the next start would refuse is not stored over
    // the current one (#497 owner). A file read at start that breaks them is
    // reported by the connection as `invalid_setting`.
    if let ConnectionSetting::Shared {
        url,
        certificate_fingerprint,
        ..
    } = setting
    {
        crate::http_client::connection_route(url, *certificate_fingerprint)?;
    }
    let body = serde_json::to_vec_pretty(&ConnectionFile::new(setting))
        .map_err(|e| ServerError::storage("cannot encode the connection setting", e))?;
    let tmp = dir.join(CONNECTION_TMP_FILE);
    let write = || -> std::io::Result<()> {
        fs::create_dir_all(dir)?;
        // The marker first: whenever the setting file exists, so does it.
        let marker = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join(CONFIGURED_MARKER))?;
        marker.sync_all()?;
        drop(marker);
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)?;
        file.write_all(&body)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, dir.join(CONNECTION_FILE))?;
        if let Ok(d) = File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(())
    };
    write().map_err(|e| ServerError::storage("cannot write the connection setting", e))
}

/// The local SCADA server service as seen at start (upstream T16-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceState {
    NotInstalled,
    Stopped,
    /// Running and answering its health check.
    Healthy,
    /// Starting, stopping, running but unhealthy, or not determinable.
    Undetermined,
}

/// Detects the local server service. The service host is S12b, so the
/// product uses [`NoServiceHost`] until then.
pub trait ServiceProbe {
    fn probe(&self) -> ServiceState;
}

/// The probe while no service host exists: always `NotInstalled`.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoServiceHost;

impl ServiceProbe for NoServiceHost {
    fn probe(&self) -> ServiceState {
        ServiceState::NotInstalled
    }
}

/// What the terminal does at start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchPlan {
    /// Start the core in this process.
    Embed,
    /// Use the local service (S12b; not connectable yet).
    LocalService,
    /// Connect to another terminal's server.
    Connect {
        url: String,
        service_id: ServiceId,
        certificate_fingerprint: Option<CertificateFingerprint>,
        /// The registration's key name (design §5.4.5).
        terminal_id: Option<TerminalId>,
    },
    /// Start nothing and show the terminal as not connected.
    Hold(HoldReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoldReason {
    /// The connection setting of a configured terminal is gone: it may have
    /// been shared, so nothing is embedded until it is stored again.
    SettingMissing,
    /// The connection setting cannot be read: embedding could split the
    /// server state if the terminal was meant to be shared.
    SettingUnreadable,
    /// The local service is starting, stopping or unhealthy (T16-2: the
    /// safe side embeds nothing).
    ServiceUndetermined,
}

/// The launch decision (design §3-4). The probe is asked only in local mode.
pub fn plan_launch(
    setting: Result<&ConnectionSetting, &ServerError>,
    probe: &dyn ServiceProbe,
) -> LaunchPlan {
    match setting {
        Err(error) if error.code == ErrorCode::SettingMissing => {
            LaunchPlan::Hold(HoldReason::SettingMissing)
        }
        Err(_) => LaunchPlan::Hold(HoldReason::SettingUnreadable),
        Ok(ConnectionSetting::Shared {
            url,
            service_id,
            certificate_fingerprint,
            terminal_id,
        }) => LaunchPlan::Connect {
            url: url.clone(),
            service_id: *service_id,
            certificate_fingerprint: *certificate_fingerprint,
            terminal_id: *terminal_id,
        },
        Ok(ConnectionSetting::Local) => match probe.probe() {
            ServiceState::NotInstalled | ServiceState::Stopped => LaunchPlan::Embed,
            ServiceState::Healthy => LaunchPlan::LocalService,
            ServiceState::Undetermined => LaunchPlan::Hold(HoldReason::ServiceUndetermined),
        },
    }
}

/// Where the terminal's data and the server profile are.
#[derive(Debug, Clone)]
pub struct HostPaths {
    /// The terminal's data directory, holding [`CONNECTION_FILE`].
    pub terminal_dir: PathBuf,
    /// The server profile directory used when embedding.
    pub profile_dir: PathBuf,
}

/// The terminal's view of its server (design §3-12): what the Runtime bar
/// and the status window show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalServerStatus {
    /// The mode read at start; `None` when the setting could not be read.
    pub mode: Option<ConnectionMode>,
    pub state: TerminalServerState,
    /// Why the server is not available (`state` is not `embedded` /
    /// `connected`): a [`HoldReason`], an [`ErrorCode`], or `not_connected`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The server's own status, when it answers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<StatusResponse>,
    /// The shared server this terminal is set to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<SharedTarget>,
    /// This shared terminal's id at its server, once registered (S9b-3b).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal_id: Option<TerminalId>,
    /// Why the embedded server does not listen on loopback (S9b-3b). The
    /// server still serves this terminal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub listen_error: Option<ServerError>,
    /// The embedded server's LAN listener (S9b-4b1); only on the server's
    /// terminal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lan: Option<LanStatus>,
}

/// The LAN listener of the embedded server as the server's terminal shows
/// and edits it (design §5.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LanStatus {
    /// The stored setting (the default, off, when it cannot be read; then
    /// `listenError` says why).
    pub enabled: bool,
    pub address: std::net::IpAddr,
    pub port: u16,
    /// The `https://` URL while listening (the port as bound).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The certificate the terminals pin, while enabled.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub certificate_fingerprint: Option<CertificateFingerprint>,
    /// Why the server does not listen on the LAN although enabled (or why
    /// the setting or the certificate cannot be read). Apart from the
    /// loopback's `listenError`: the server keeps serving this terminal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub listen_error: Option<ServerError>,
    /// The mDNS advertisement (段階 2 D1), when the host advertises
    /// ([`EmbeddedHost::set_advertise`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advertise: Option<AdvertiseStatus>,
    /// How a browser reaches and checks this server (design §6), once the
    /// browser CA was made. Also while the LAN is off: the computers that
    /// installed the CA's certificate go on trusting it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser: Option<LanBrowser>,
}

/// The browser's entry of the LAN listener. Either the CA's fingerprint and
/// expiry, or `error` when browsers get no certificate they can trust (the
/// native terminals are served all the same).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LanBrowser {
    /// The page to open, while listening. By name only: the certificate is
    /// not valid for the address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ca_fingerprint: Option<CertificateFingerprint>,
    /// Seconds since the Unix epoch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ca_not_after: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ServerError>,
}

/// What a change of the LAN setting did ([`EmbeddedHost::set_lan_listen`]).
/// The setting is stored either way; `listenError` tells that it is not
/// listening.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LanApplied {
    /// The `https://` URL when the server now listens on the LAN.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The certificate's fingerprint when enabled.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub certificate_fingerprint: Option<CertificateFingerprint>,
    /// Stored and enabled, but the address or port could not be bound.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub listen_error: Option<ServerError>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionMode {
    Local,
    Shared,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalServerState {
    /// The core runs in this process ("server: この端末").
    Embedded,
    /// Connected to another server ("server: 接続中（名前）").
    Connected,
    /// Not connected, nothing embedded ("server: 未接続").
    Disconnected,
    /// The embedded core could not start or has stopped.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedTarget {
    pub url: String,
    pub service_id: ServiceId,
    /// The SHA-256 of the server's certificate, required for an `https://`
    /// URL (design §5.1, S9b-4a), taken from the terminal's setting
    /// (S9b-4b1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub certificate_fingerprint: Option<CertificateFingerprint>,
}

/// host 1: the outcome of the launch, holding the embedded core if any.
#[derive(Debug)]
pub struct EmbeddedHost {
    mode: Option<ConnectionMode>,
    outcome: Outcome,
    listener: Option<Listener>,
    listen_error: Option<ServerError>,
    lan_listener: Option<LanListener>,
    lan_error: Option<ServerError>,
    advertise: Option<AdvertiseSetup>,
    /// Advertises the LAN listener while it listens.
    advertiser: Option<Advertiser>,
    /// Counted up when the advertisement's status changes; outlives each
    /// advertiser, so a watcher survives the LAN listener's rebinds.
    advertise_changes: Arc<tokio::sync::watch::Sender<u64>>,
    keys: Option<SharedKeys>,
    /// The terminal's data directory (the setting and the key note).
    terminal_dir: Option<PathBuf>,
    /// See [`Self::unfinished_registration`].
    unfinished: Option<TerminalId>,
}

#[derive(Debug)]
enum Outcome {
    Embedded(ServerCore),
    Failed(ServerError),
    Held(HoldReason, String),
    LocalService,
    /// Set to a shared server; linked by [`EmbeddedHost::start_services`].
    Shared(SharedTarget, KeyName),
    Linked(Box<SharedLink>),
    /// The shared URL cannot be used (`HttpClient::new` refused it, e.g. an
    /// `https://` URL naming a host instead of an IP address).
    SharedUnusable(SharedTarget, ServerError),
    Stopped,
}

impl EmbeddedHost {
    /// Reads the setting, decides, and starts the core when the plan embeds.
    /// It never fails: every outcome is reported by [`Self::status`].
    pub fn launch(paths: &HostPaths, probe: &dyn ServiceProbe) -> Self {
        let setting = match read_connection_setting(&paths.terminal_dir) {
            // A first start stores the default, so a later loss is told
            // apart. If it cannot be stored, nothing starts: embedding now
            // would leave the marker without a setting and hold the next
            // start as `setting_missing` (#483 owner).
            Ok(None) => {
                let local = ConnectionSetting::Local;
                if let Err(error) = save_connection_setting(&paths.terminal_dir, &local) {
                    return Self::new(Some(ConnectionMode::Local), Outcome::Failed(error));
                }
                Ok(local)
            }
            other => other.map(Option::unwrap_or_default),
        };
        let mode = setting.as_ref().ok().map(|s| match s {
            ConnectionSetting::Local => ConnectionMode::Local,
            ConnectionSetting::Shared { .. } => ConnectionMode::Shared,
        });
        let outcome = match plan_launch(setting.as_ref(), probe) {
            LaunchPlan::Embed => match ServerCore::start(ServerConfig::new(&paths.profile_dir)) {
                Ok(core) => Outcome::Embedded(core),
                Err(error) => Outcome::Failed(error),
            },
            LaunchPlan::LocalService => Outcome::LocalService,
            LaunchPlan::Connect {
                url,
                service_id,
                certificate_fingerprint,
                terminal_id,
            } => Outcome::Shared(
                SharedTarget {
                    url,
                    service_id,
                    certificate_fingerprint,
                },
                KeyName {
                    service_id,
                    terminal_id,
                },
            ),
            LaunchPlan::Hold(reason) => {
                let message = match (&setting, reason) {
                    (Err(error), _) => error.message.clone(),
                    (Ok(_), _) => "the local server service is neither running nor stopped".into(),
                };
                Outcome::Held(reason, message)
            }
        };
        let mut host = Self::new(mode, outcome);
        host.terminal_dir = Some(paths.terminal_dir.clone());
        host
    }

    fn new(mode: Option<ConnectionMode>, outcome: Outcome) -> Self {
        Self {
            mode,
            outcome,
            listener: None,
            listen_error: None,
            lan_listener: None,
            lan_error: None,
            advertise: None,
            advertiser: None,
            advertise_changes: Arc::new(tokio::sync::watch::channel(0).0),
            keys: None,
            terminal_dir: None,
            unfinished: None,
        }
    }

    /// A registration a pairing made but did not finish storing before the
    /// terminal stopped (design §5.4.5, 「途中で止まったとき」): the
    /// terminal to revoke on the server. Found by [`Self::start_services`].
    pub fn unfinished_registration(&self) -> Option<TerminalId> {
        self.unfinished
    }

    /// Advertises the LAN listener over mDNS while it listens (段階 2 D1).
    /// Set before [`Self::start_services`]; without it nothing is
    /// advertised and the status has no `advertise`.
    pub fn set_advertise(&mut self, setup: AdvertiseSetup) {
        self.advertise = Some(setup);
    }

    /// Starts advertising the bound LAN listener, when the host advertises.
    fn start_advertiser(&mut self) {
        let (Outcome::Embedded(core), Some(listener), Some(setup)) =
            (&self.outcome, &self.lan_listener, &self.advertise)
        else {
            return;
        };
        let bound = listener.local_addr();
        let record = ServiceRecord::new(core.service_id(), &setup.name, bound.ip(), bound.port());
        self.advertiser = Some(Advertiser::start_notifying(
            setup,
            record,
            Arc::clone(&self.advertise_changes),
        ));
    }

    /// Withdraws the advertisement and stops the LAN listener.
    async fn close_lan(&mut self) -> bool {
        if let Some(advertiser) = self.advertiser.take() {
            let _ = tokio::task::spawn_blocking(move || advertiser.stop()).await;
        }
        match self.lan_listener.take() {
            Some(old) => {
                old.close().await;
                true
            }
            None => false,
        }
    }

    /// Starts what runs beside the launch decision (S9b-3b): the embedded
    /// core listens on `127.0.0.1:port` (`0` picks a free port); a shared
    /// terminal reads its registration from `keys` and keeps a subscription
    /// to its server. Must run inside a Tokio runtime. A port that cannot be
    /// bound is reported as `listenError`; the embedded core keeps serving
    /// this terminal. When the LAN listener is enabled in the profile, the
    /// core listens there too (S9b-4b1); its failure is the LAN's own
    /// `listenError`.
    pub async fn start_services(&mut self, keys: SharedKeys, port: u16) {
        self.keys = Some(keys.clone());
        // Before the connection is decided: the keys a pairing left behind
        // (design §5.4.5). What cannot be cleaned now stays noted for the
        // next start; the connection follows the stored setting either way.
        if let Some(dir) = &self.terminal_dir {
            match crate::pairing_keys::settle_pending_keys(dir, keys.as_ref()) {
                Ok(unfinished) => self.unfinished = unfinished,
                Err(error) => eprintln!("the pairing's key note could not be settled: {error}"),
            }
        }
        match &self.outcome {
            Outcome::Embedded(core) => {
                match Listener::bind(core, port).await {
                    Ok(listener) => self.listener = Some(listener),
                    Err(error) => self.listen_error = Some(error),
                }
                match core.lan_listen() {
                    Ok(setting) if setting.enabled => self.bind_lan(false).await,
                    Ok(_) => {}
                    Err(error) => self.lan_error = Some(error),
                }
            }
            Outcome::Shared(target, key_name) => {
                let (target, key_name) = (target.clone(), *key_name);
                self.outcome = match SharedLink::start(target.clone(), key_name, keys.as_ref()) {
                    Ok(link) => Outcome::Linked(Box::new(link)),
                    Err(error) => Outcome::SharedUnusable(target, error),
                };
            }
            _ => {}
        }
    }

    /// Binds the LAN listener of the stored setting, recording the outcome.
    /// `rebinding`: a listener was just dropped, and its socket may close a
    /// moment later, so a taken port is tried again briefly.
    async fn bind_lan(&mut self, rebinding: bool) {
        let Outcome::Embedded(core) = &self.outcome else {
            return;
        };
        let mut tries = if rebinding { 20 } else { 1 };
        loop {
            tries -= 1;
            match LanListener::bind(core).await {
                Ok(listener) => {
                    self.lan_listener = Some(listener);
                    self.lan_error = None;
                    self.start_advertiser();
                    return;
                }
                Err(error) if error.code == ErrorCode::ListenFailed && tries > 0 => {
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
                Err(error) => {
                    self.lan_error = Some(error);
                    return;
                }
            }
        }
    }

    /// Changes the LAN listener now (an operation of the server's terminal,
    /// S9b-4b1): stores the setting, then listens on it when enabled or
    /// stops listening when not. A setting that cannot be stored (the
    /// phase, `auth_unavailable`; storage) is the error and changes nothing.
    /// A stored setting whose address or port cannot be bound is not an
    /// error: it stays stored, and [`LanApplied::listen_error`] (also in the
    /// status) says why the server is not listening. The same setting as
    /// the running listener's keeps it (its connections stay open).
    pub async fn set_lan_listen(&mut self, setting: LanListen) -> Result<LanApplied, ServerError> {
        let core = self.embedded()?;
        let before = core.lan_listen().ok();
        let fingerprint = core.set_lan_listen(setting)?;
        let unchanged = before == Some(setting) && self.lan_listener.is_some();
        if !(setting.enabled && unchanged) {
            // Wait for the old socket to be released before binding again,
            // also when it is disabled now and enabled by a later call
            // (#497 Codex). The retries stay for what the OS may still hold.
            let rebinding = self.close_lan().await;
            self.lan_error = None;
            if setting.enabled {
                self.bind_lan(rebinding).await;
            }
        }
        Ok(LanApplied {
            url: self.lan_listener.as_ref().map(|l| l.url().to_owned()),
            certificate_fingerprint: fingerprint,
            listen_error: self.lan_error.clone(),
        })
    }

    /// Makes a new LAN certificate (an operation of the server's terminal)
    /// and returns its fingerprint. The core cuts the LAN connections made
    /// with the old one; terminals refuse the server until their setting
    /// holds the new fingerprint. An enabled listener that could not start
    /// (e.g. an unreadable certificate) is tried again.
    pub async fn regenerate_lan_certificate(
        &mut self,
    ) -> Result<CertificateFingerprint, ServerError> {
        let core = self.embedded()?;
        let fingerprint = core.regenerate_lan_certificate()?;
        let enabled = core.lan_listen().is_ok_and(|s| s.enabled);
        if enabled && self.lan_listener.is_none() {
            self.bind_lan(false).await;
        }
        Ok(fingerprint)
    }

    /// What a browser's computer needs to trust the server: the CA
    /// certificate to export, never its key.
    pub fn browser_access(&self) -> Result<Option<BrowserAccess>, ServerError> {
        self.embedded()?.browser_access()
    }

    /// Makes a new browser CA (an operation of the server's terminal):
    /// [`ServerCore::regenerate_browser_ca`].
    pub fn regenerate_browser_ca(&self) -> Result<BrowserAccess, ServerError> {
        self.embedded()?.regenerate_browser_ca()
    }

    fn lan_browser(&self, core: &ServerCore) -> Option<LanBrowser> {
        match core.browser_access() {
            Ok(None) => None,
            Ok(Some(access)) => Some(LanBrowser {
                url: self
                    .lan_listener
                    .as_ref()
                    .and_then(|l| l.url().rsplit_once(':'))
                    .map(|(_, port)| format!("https://{}:{port}/browser", access.host)),
                ca_fingerprint: Some(access.ca_fingerprint),
                ca_not_after: Some(access.ca_not_after),
                error: None,
            }),
            Err(error) => Some(LanBrowser {
                url: None,
                ca_fingerprint: None,
                ca_not_after: None,
                error: Some(error),
            }),
        }
    }

    /// The LAN listener's view, on the server's terminal.
    fn lan_status(&self, core: &ServerCore) -> LanStatus {
        let (setting, mut listen_error) = match core.lan_listen() {
            Ok(setting) => (setting, self.lan_error.clone()),
            Err(error) => (LanListen::default(), Some(error)),
        };
        let certificate_fingerprint = if setting.enabled {
            match core.lan_certificate_fingerprint() {
                Ok(fingerprint) => fingerprint,
                Err(error) => {
                    listen_error.get_or_insert(error);
                    None
                }
            }
        } else {
            None
        };
        LanStatus {
            enabled: setting.enabled,
            address: setting.address,
            port: setting.port,
            url: self.lan_listener.as_ref().map(|l| l.url().to_owned()),
            certificate_fingerprint,
            listen_error,
            advertise: self.advertise.as_ref().map(|_| {
                self.advertiser
                    .as_ref()
                    .map(Advertiser::status)
                    .unwrap_or_else(AdvertiseStatus::not_listening)
            }),
            browser: self.lan_browser(core),
        }
    }

    /// The connection mode this terminal launched with (`None` when its
    /// setting could not be read). A shared terminal keeps no Hub write key
    /// (S9b-5b): its host deletes one left from before.
    pub fn mode(&self) -> Option<ConnectionMode> {
        self.mode
    }

    /// The LAN URL the embedded core listens on.
    pub fn lan_url(&self) -> Option<&str> {
        self.lan_listener.as_ref().map(LanListener::url)
    }

    /// The loopback URL the embedded core listens on.
    pub fn listen_url(&self) -> Option<&str> {
        self.listener.as_ref().map(Listener::url)
    }

    /// The shared link's state, for tests and the host's connection view.
    pub fn link_state(&self) -> Option<tokio::sync::watch::Receiver<LinkState>> {
        match &self.outcome {
            Outcome::Linked(link) => Some(link.watch()),
            _ => None,
        }
    }

    /// Changes of the embedded core's terminal list (registrations,
    /// revocations, subscriptions), for the host's status events.
    pub fn terminal_changes(&self) -> Option<tokio::sync::watch::Receiver<u64>> {
        self.core().map(ServerCore::terminal_changes)
    }

    /// Changes of the embedded core's pairings (requests, decisions,
    /// expiries, 段階 3 A3), for the host's status events.
    pub fn pairing_changes(&self) -> Option<tokio::sync::watch::Receiver<u64>> {
        self.core().map(ServerCore::pairing_changes)
    }

    /// Changes of the mDNS advertisement's status (network kind changes,
    /// withdrawals, resumptions), for the host's status events.
    pub fn advertise_changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.advertise_changes.subscribe()
    }

    /// Changes of the tags this terminal's server holds (#315 T3a): the
    /// embedded core's, or what the shared link's subscription reads. For
    /// the host's `tagout_changed` event; read the tags with
    /// [`Self::server_client`].
    pub fn tag_changes(&self) -> Option<tokio::sync::watch::Receiver<u64>> {
        match &self.outcome {
            Outcome::Embedded(core) => Some(core.tag_changes()),
            Outcome::Linked(link) => Some(link.tag_changes()),
            _ => None,
        }
    }

    /// The registered terminals (an operation of the server's terminal).
    pub fn terminals(&self) -> Result<Vec<TerminalInfo>, ServerError> {
        self.embedded()?.terminals()
    }

    /// The newest rows of the server's relay record, at most
    /// [`crate::MAX_RELAY_RECORD_ROWS`] (an operation of the server's
    /// terminal, read-only, S9b-5c). `not_embedded` on a shared terminal.
    pub fn write_records(&self, limit: u32) -> Result<Vec<crate::RelayRecord>, ServerError> {
        self.embedded()?.write_records(limit)
    }

    /// The pairings waiting for the server's operator (an operation of the
    /// server's terminal, 段階 3 A3). `not_embedded` on a shared terminal.
    pub fn pairings(&self) -> Result<Vec<crate::PendingPairing>, ServerError> {
        self.embedded()?.pairings()
    }

    /// Approves the pairing `id` the server's screen shows. The core acts
    /// on that pairing only: one that ended or was replaced is refused
    /// (`pairing_unknown`, `pairing_expired`, ...) and changes no other.
    pub fn approve_pairing(&self, id: PairingId) -> Result<(), ServerError> {
        self.embedded()?.approve_pairing(id)
    }

    /// Refuses the pairing `id` the server's screen shows (as
    /// [`Self::approve_pairing`]).
    pub fn refuse_pairing(&self, id: PairingId) -> Result<(), ServerError> {
        self.embedded()?.refuse_pairing(id)
    }

    /// Revokes a terminal (an operation of the server's terminal). The
    /// answer's `logged` is `false` when the terminal log could not keep it.
    pub fn revoke_terminal(&self, id: TerminalId) -> Result<crate::Revocation, ServerError> {
        self.embedded()?.revoke_terminal(id)
    }

    /// The client of this terminal's server for the tag-out calls
    /// (#315 T1b2): the embedded core, or the shared server with this
    /// terminal's key. A terminal without a usable server gets the reason
    /// (`not_registered`, `unknown_terminal`, `server_stopped`, the launch's
    /// error, or `unreachable`); the caller shows the tags as not checkable.
    pub fn server_client(&self) -> Result<TerminalClient, ServerError> {
        match &self.outcome {
            Outcome::Embedded(core) => Ok(TerminalClient::Embedded(core.client())),
            Outcome::Linked(link) => link.keyed_client().map(TerminalClient::Shared),
            Outcome::Stopped => Err(ServerError::stopped()),
            Outcome::Failed(error) | Outcome::SharedUnusable(_, error) => Err(error.clone()),
            Outcome::Held(_, message) => {
                Err(ServerError::new(ErrorCode::Unreachable, message.clone()))
            }
            Outcome::LocalService | Outcome::Shared(..) => Err(ServerError::new(
                ErrorCode::Unreachable,
                "this terminal is not connected to a server",
            )),
        }
    }

    /// The client of the registration this shared terminal runs with, to ask
    /// its server something now (its last known state is not looked at).
    pub fn registered_client(&self) -> Option<crate::HttpClient> {
        match &self.outcome {
            Outcome::Linked(link) => link.registered_client(),
            _ => None,
        }
    }

    /// Records that the tags were reconciled with the site (an operation of
    /// the server's terminal, #315 T1).
    pub fn confirm_tagout_reconciled(
        &self,
        note: &str,
        user: &crate::TagUser,
    ) -> Result<(), ServerError> {
        self.embedded()?.confirm_tagout_reconciled(note, user)
    }

    /// The tag-out's restore entry (an operation of the server's terminal,
    /// #315 T2, #490 owner): writes answer `tag_unknown` until a
    /// reconciliation, across restarts.
    /// Waits for the write in flight; the caller marks it on the turn.
    pub async fn tagout_restore_turn(&self) -> Result<crate::TagoutRestoreTurn, ServerError> {
        Ok(self.embedded()?.tagout_restore_turn().await)
    }

    /// Gives the embedded core the store of the alarm server's read key and
    /// applies the stored alarm setting (#480 P6b-2a). Nothing on a shared
    /// terminal (`not_embedded`).
    pub fn use_alarm_keys(&self, keys: Arc<dyn AlarmKeyStore>) -> Result<(), ServerError> {
        self.embedded()?.use_alarm_keys(keys)
    }

    /// Reads the saved alarm setting's key again and applies it under the
    /// saved connection id (#480 P6b-2a review). Nothing on a shared
    /// terminal (`not_embedded`).
    pub fn reapply_alarm_server(&self) -> Result<(), ServerError> {
        self.embedded()?.reapply_alarm_server()
    }

    /// The stored alarm setting (an operation of the server's terminal).
    pub fn alarm_setting(&self) -> Result<AlarmSettingView, ServerError> {
        self.embedded()?.alarm_setting()
    }

    /// Saves the alarm server's connection with its read key (see
    /// [`ServerCore::save_alarm_server`]).
    pub fn save_alarm_server(
        &self,
        url: &str,
        fingerprint: Option<CertificateFingerprint>,
        read_key: &str,
    ) -> Result<AlarmSettingView, ServerError> {
        self.embedded()?
            .save_alarm_server(url, fingerprint, read_key)
    }

    /// Removes the alarm server's connection and its read key.
    pub fn remove_alarm_server(&self) -> Result<AlarmSettingView, ServerError> {
        self.embedded()?.remove_alarm_server()
    }

    /// Stores the alarm source (design §7).
    pub fn set_alarm_source(&self, source: AlarmSource) -> Result<AlarmSettingView, ServerError> {
        self.embedded()?.set_alarm_source(source)
    }

    /// Hands the embedding host's provisional-Engine gate to the embedded
    /// core (#480 P6b-5c): terminals see it in the mirror's state.
    pub fn set_provisional_gate(
        &self,
        gate: Option<ProvisionalGateStatus>,
    ) -> Result<(), ServerError> {
        self.embedded()?.set_provisional_gate(gate);
        Ok(())
    }

    /// The alarm server as the embedded core sees it (mirror state and
    /// `status/detail`).
    pub async fn alarm_status(&self) -> Result<AlarmServerStatus, ServerError> {
        self.embedded()?.client().alarm_status().await
    }

    /// The embedded core, or why this terminal has none (`not_embedded`,
    /// `server_stopped`).
    pub fn embedded(&self) -> Result<&ServerCore, ServerError> {
        match &self.outcome {
            Outcome::Embedded(core) => Ok(core),
            Outcome::Stopped => Err(ServerError::stopped()),
            _ => Err(ServerError::new(
                ErrorCode::NotEmbedded,
                "this terminal does not run the server",
            )),
        }
    }

    /// The embedded core, if this terminal runs one.
    pub fn core(&self) -> Option<&ServerCore> {
        match &self.outcome {
            Outcome::Embedded(core) => Some(core),
            _ => None,
        }
    }

    /// The terminal's view of its server now.
    pub async fn status(&self) -> TerminalServerStatus {
        let base = TerminalServerStatus {
            mode: self.mode,
            state: TerminalServerState::Disconnected,
            reason: None,
            message: None,
            server: None,
            target: None,
            terminal_id: None,
            listen_error: None,
            lan: None,
        };
        match &self.outcome {
            Outcome::Embedded(core) => match core.client().status().await {
                Ok(server) => TerminalServerStatus {
                    state: TerminalServerState::Embedded,
                    server: Some(server),
                    listen_error: self.listen_error.clone(),
                    lan: Some(self.lan_status(core)),
                    ..base
                },
                Err(error) => failed(base, error),
            },
            Outcome::Failed(error) => failed(base, error.clone()),
            Outcome::Stopped => failed(base, ServerError::stopped()),
            Outcome::Held(reason, message) => TerminalServerStatus {
                reason: Some(wire_name(reason)),
                message: Some(message.clone()),
                ..base
            },
            // Connecting to a service (S12b) is not built yet: shown as not
            // connected, never embedded.
            Outcome::LocalService => TerminalServerStatus {
                reason: Some(NOT_CONNECTED.into()),
                message: Some("connecting to the local server service is not supported yet".into()),
                ..base
            },
            Outcome::Shared(target, _) => TerminalServerStatus {
                reason: Some(NOT_CONNECTED.into()),
                message: Some("the connection has not been started".into()),
                target: Some(target.clone()),
                ..base
            },
            Outcome::SharedUnusable(target, error) => TerminalServerStatus {
                reason: Some(error.code.as_str().into()),
                message: Some(error.message.clone()),
                target: Some(target.clone()),
                ..base
            },
            Outcome::Linked(link) => linked_status(link, base).await,
        }
    }

    /// Stops the embedded core (at exit). Later status reports
    /// `server_stopped`.
    pub fn stop(&mut self) {
        if let Outcome::Linked(link) = &self.outcome {
            link.stop();
        }
        if let Outcome::Embedded(_) = self.outcome {
            if let Outcome::Embedded(core) = std::mem::replace(&mut self.outcome, Outcome::Stopped)
            {
                core.stop();
            }
        }
        // After the core: its subscriptions have ended. The advertisement is
        // withdrawn first, so terminals stop finding a server that has gone.
        if let Some(advertiser) = self.advertiser.take() {
            advertiser.stop();
        }
        self.listener = None;
        self.lan_listener = None;
    }
}

/// The reason of a terminal that is set up correctly but has no connection.
pub const NOT_CONNECTED: &str = "not_connected";

/// A shared terminal's view: connected while its subscription is open.
async fn linked_status(link: &SharedLink, base: TerminalServerStatus) -> TerminalServerStatus {
    let base = TerminalServerStatus {
        target: Some(link.target().clone()),
        terminal_id: link.registration(),
        ..base
    };
    let disconnected = |reason: &str, message: String| TerminalServerStatus {
        reason: Some(reason.into()),
        message: Some(message),
        ..base.clone()
    };
    match link.state() {
        LinkState::Connected => match link.server_status().await {
            Ok(server) => TerminalServerStatus {
                state: TerminalServerState::Connected,
                server: Some(server),
                ..base
            },
            Err(error) => disconnected(error.code.as_str(), error.message),
        },
        LinkState::NotRegistered => disconnected(
            ErrorCode::NotRegistered.as_str(),
            "register this terminal by a pairing approved on the server".into(),
        ),
        LinkState::Connecting => disconnected(NOT_CONNECTED, "connecting".into()),
        LinkState::Retrying(error) | LinkState::Failed(error) => {
            disconnected(error.code.as_str(), error.message)
        }
        LinkState::Revoked => disconnected(
            ErrorCode::UnknownTerminal.as_str(),
            "the server does not accept this terminal's key (revoked); register again".into(),
        ),
    }
}

fn failed(base: TerminalServerStatus, error: ServerError) -> TerminalServerStatus {
    TerminalServerStatus {
        state: TerminalServerState::Failed,
        reason: Some(error.code.as_str().into()),
        message: Some(error.message),
        ..base
    }
}

fn wire_name(reason: &HoldReason) -> String {
    match serde_json::to_value(reason) {
        Ok(serde_json::Value::String(name)) => name,
        _ => "internal".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Probe(ServiceState);

    impl ServiceProbe for Probe {
        fn probe(&self) -> ServiceState {
            self.0
        }
    }

    struct PanicProbe;

    impl ServiceProbe for PanicProbe {
        fn probe(&self) -> ServiceState {
            panic!("shared mode must not probe the local service")
        }
    }

    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!(
                "scada-server-launch-{}",
                crate::ids::InstanceId::generate()
            )))
        }

        fn paths(&self) -> HostPaths {
            HostPaths {
                terminal_dir: self.0.clone(),
                profile_dir: self.0.join("server"),
            }
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const FINGERPRINT: &str = "AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB:AB";

    fn fingerprint() -> CertificateFingerprint {
        FINGERPRINT.parse().unwrap()
    }

    fn shared() -> ConnectionSetting {
        ConnectionSetting::Shared {
            url: "https://192.168.1.10:8740".into(),
            service_id: "0190a0b0-0000-7000-8000-000000000001".parse().unwrap(),
            certificate_fingerprint: Some(fingerprint()),
            terminal_id: None,
        }
    }

    #[test]
    fn local_mode_follows_the_service_state() {
        let local = ConnectionSetting::Local;
        for (state, plan) in [
            (ServiceState::NotInstalled, LaunchPlan::Embed),
            (ServiceState::Stopped, LaunchPlan::Embed),
            (ServiceState::Healthy, LaunchPlan::LocalService),
            (
                ServiceState::Undetermined,
                LaunchPlan::Hold(HoldReason::ServiceUndetermined),
            ),
        ] {
            assert_eq!(plan_launch(Ok(&local), &Probe(state)), plan, "{state:?}");
        }
    }

    #[test]
    fn shared_mode_never_embeds_or_probes() {
        let setting = shared();
        assert!(matches!(
            plan_launch(Ok(&setting), &PanicProbe),
            LaunchPlan::Connect { .. }
        ));
    }

    #[test]
    fn an_unreadable_setting_embeds_nothing() {
        let error = ServerError::new(ErrorCode::SettingCorrupt, "x");
        assert_eq!(
            plan_launch(Err(&error), &PanicProbe),
            LaunchPlan::Hold(HoldReason::SettingUnreadable)
        );
    }

    #[test]
    fn a_missing_setting_is_local_and_a_saved_one_round_trips() {
        let temp = Temp::new();
        assert_eq!(
            load_connection_setting(&temp.0).unwrap(),
            ConnectionSetting::Local
        );
        save_connection_setting(&temp.0, &shared()).unwrap();
        assert_eq!(load_connection_setting(&temp.0).unwrap(), shared());
        let stored: serde_json::Value =
            serde_json::from_slice(&fs::read(temp.0.join(CONNECTION_FILE)).unwrap()).unwrap();
        assert_eq!(
            stored,
            json!({
                "formatVersion": 1,
                "mode": "shared",
                "url": "https://192.168.1.10:8740",
                "serviceId": "0190a0b0-0000-7000-8000-000000000001",
                "certificateFingerprint": FINGERPRINT,
            })
        );
        // The launch takes the fingerprint to the shared target.
        assert_eq!(
            plan_launch(Ok(&shared()), &Probe(ServiceState::NotInstalled)),
            LaunchPlan::Connect {
                url: "https://192.168.1.10:8740".into(),
                service_id: "0190a0b0-0000-7000-8000-000000000001".parse().unwrap(),
                certificate_fingerprint: Some(fingerprint()),
                terminal_id: None,
            }
        );
    }

    #[test]
    fn the_fingerprint_goes_with_https_only() {
        let temp = Temp::new();
        let service_id = crate::ids::ServiceId::generate();
        for (url, certificate_fingerprint) in [
            ("https://192.168.1.10:8740", None),
            ("http://127.0.0.1:8731", Some(fingerprint())),
        ] {
            let setting = ConnectionSetting::Shared {
                url: url.into(),
                service_id,
                certificate_fingerprint,
                terminal_id: None,
            };
            let error = save_connection_setting(&temp.0, &setting).unwrap_err();
            assert_eq!(error.code, ErrorCode::InvalidSetting, "{url}");
        }
        assert!(!temp.0.join(CONNECTION_FILE).exists());

        // A plain loopback setting has no fingerprint in the file; a stored
        // https:// one without it is not used.
        let plain = ConnectionSetting::Shared {
            url: "http://127.0.0.1:8731".into(),
            service_id,
            certificate_fingerprint: None,
            terminal_id: None,
        };
        save_connection_setting(&temp.0, &plain).unwrap();
        let stored = fs::read_to_string(temp.0.join(CONNECTION_FILE)).unwrap();
        assert!(!stored.contains("certificateFingerprint"), "{stored}");
        assert_eq!(load_connection_setting(&temp.0).unwrap(), plain);
        fs::write(
            temp.0.join(CONNECTION_FILE),
            format!(
                r#"{{"formatVersion":1,"mode":"shared","url":"https://192.168.1.10:8740","serviceId":"{service_id}"}}"#
            ),
        )
        .unwrap();
        assert_eq!(
            load_connection_setting(&temp.0).unwrap_err().code,
            ErrorCode::SettingCorrupt
        );

        // The fingerprint is read in any of its accepted spellings.
        fs::write(
            temp.0.join(CONNECTION_FILE),
            format!(
                r#"{{"formatVersion":1,"mode":"shared","url":"https://192.168.1.10:8740","serviceId":"{service_id}","certificateFingerprint":"{}"}}"#,
                "ab".repeat(32)
            ),
        )
        .unwrap();
        assert_eq!(
            load_connection_setting(&temp.0).unwrap(),
            ConnectionSetting::Shared {
                url: "https://192.168.1.10:8740".into(),
                service_id,
                certificate_fingerprint: Some(fingerprint()),
                terminal_id: None,
            }
        );
    }

    #[test]
    fn a_corrupt_setting_is_reported_and_kept() {
        let temp = Temp::new();
        fs::create_dir_all(&temp.0).unwrap();
        for body in [
            "{",
            r#"{"formatVersion":2,"mode":"local"}"#,
            r#"{"formatVersion":1,"mode":"local","extra":1}"#,
            r#"{"formatVersion":1,"mode":"shared","url":"https://a"}"#,
            r#"{"formatVersion":1,"mode":"local","url":"https://a"}"#,
            r#"{"formatVersion":1,"mode":"local","certificateFingerprint":"AB"}"#,
            r#"{"formatVersion":1,"mode":"shared","url":"ftp://x","serviceId":"0190a0b0-0000-7000-8000-000000000001"}"#,
        ] {
            fs::write(temp.0.join(CONNECTION_FILE), body).unwrap();
            let error = load_connection_setting(&temp.0).unwrap_err();
            assert_eq!(error.code, ErrorCode::SettingCorrupt, "{body}");
            assert_eq!(
                fs::read_to_string(temp.0.join(CONNECTION_FILE)).unwrap(),
                body
            );
        }
    }

    #[test]
    fn host_urls_are_accepted() {
        for url in [
            "https://192.168.1.10:8740",
            "http://127.0.0.1:8740/",
            "https://[::1]:8740",
        ] {
            let setting = ConnectionSetting::Shared {
                url: url.into(),
                service_id: crate::ids::ServiceId::generate(),
                certificate_fingerprint: url.starts_with("https").then(fingerprint),
                terminal_id: None,
            };
            assert!(setting.validate().is_ok(), "{url}");
        }
    }

    #[test]
    fn invalid_urls_are_not_saved() {
        let temp = Temp::new();
        for url in [
            "",
            "scada-a:8740",
            "https://",
            "https:///x",
            "https://a b",
            "https://:8740",
            "ftp://scada-a",
            "https://user@scada-a",
            "https://scada-a/api",
            "https://scada-a?x=1",
            "https://scada-a#x",
        ] {
            let setting = ConnectionSetting::Shared {
                url: url.into(),
                service_id: crate::ids::ServiceId::generate(),
                certificate_fingerprint: Some(fingerprint()),
                terminal_id: None,
            };
            let error = save_connection_setting(&temp.0, &setting).unwrap_err();
            assert_eq!(error.code, ErrorCode::InvalidSetting, "{url}");
        }
        assert!(!temp.0.join(CONNECTION_FILE).exists());
    }

    #[tokio::test]
    async fn a_local_terminal_embeds_the_core_and_stops_it() {
        let temp = Temp::new();
        let mut host = EmbeddedHost::launch(&temp.paths(), &NoServiceHost);
        let status = host.status().await;
        assert_eq!(status.mode, Some(ConnectionMode::Local));
        assert_eq!(status.state, TerminalServerState::Embedded);
        let server = status.server.unwrap();
        assert_eq!(server.service_id, host.core().unwrap().service_id());

        // A second terminal process on the same profile cannot embed.
        let second = EmbeddedHost::launch(&temp.paths(), &NoServiceHost);
        let refused = second.status().await;
        assert_eq!(refused.state, TerminalServerState::Failed);
        assert_eq!(refused.reason.as_deref(), Some("already_running"));

        host.stop();
        let stopped = host.status().await;
        assert_eq!(stopped.state, TerminalServerState::Failed);
        assert_eq!(stopped.reason.as_deref(), Some("server_stopped"));
        // The profile is free again.
        let again = EmbeddedHost::launch(&temp.paths(), &NoServiceHost);
        assert_eq!(again.status().await.state, TerminalServerState::Embedded);
    }

    #[tokio::test]
    async fn a_shared_terminal_embeds_nothing_and_is_not_connected() {
        let temp = Temp::new();
        save_connection_setting(&temp.0, &shared()).unwrap();
        let host = EmbeddedHost::launch(&temp.paths(), &PanicProbe);
        assert!(host.core().is_none());
        assert!(!temp.paths().profile_dir.exists());
        let status = host.status().await;
        assert_eq!(status.mode, Some(ConnectionMode::Shared));
        assert_eq!(status.state, TerminalServerState::Disconnected);
        assert_eq!(status.reason.as_deref(), Some(NOT_CONNECTED));
        assert_eq!(
            status.target.unwrap().url,
            "https://192.168.1.10:8740".to_owned()
        );
    }

    #[tokio::test]
    async fn a_first_start_stores_local_and_a_lost_setting_holds_the_terminal() {
        let temp = Temp::new();
        // First start: the default is stored with the marker.
        let mut first = EmbeddedHost::launch(&temp.paths(), &NoServiceHost);
        assert_eq!(first.status().await.state, TerminalServerState::Embedded);
        first.stop();
        assert!(temp.0.join(CONFIGURED_MARKER).is_file());
        assert_eq!(
            load_connection_setting(&temp.0).unwrap(),
            ConnectionSetting::Local
        );

        // A shared terminal whose setting is lost does not become local.
        save_connection_setting(&temp.0, &shared()).unwrap();
        fs::remove_file(temp.0.join(CONNECTION_FILE)).unwrap();
        assert_eq!(
            load_connection_setting(&temp.0).unwrap_err().code,
            ErrorCode::SettingMissing
        );
        let held = EmbeddedHost::launch(&temp.paths(), &PanicProbe);
        assert!(held.core().is_none());
        let status = held.status().await;
        assert_eq!(status.mode, None);
        assert_eq!(status.state, TerminalServerState::Disconnected);
        assert_eq!(status.reason.as_deref(), Some("setting_missing"));
        assert!(!temp.0.join(CONNECTION_FILE).exists());

        // Recovered only by storing the setting again.
        save_connection_setting(&temp.0, &ConnectionSetting::Local).unwrap();
        let recovered = EmbeddedHost::launch(&temp.paths(), &NoServiceHost);
        assert_eq!(
            recovered.status().await.state,
            TerminalServerState::Embedded
        );
    }

    #[tokio::test]
    async fn a_first_start_that_cannot_store_the_default_starts_nothing() {
        let temp = Temp::new();
        // The temporary file's name is taken by a folder: the marker is
        // created, the setting is not.
        fs::create_dir_all(temp.0.join("server-connection.json.tmp")).unwrap();
        let host = EmbeddedHost::launch(&temp.paths(), &NoServiceHost);
        assert!(host.core().is_none());
        assert!(!temp.paths().profile_dir.exists());
        let status = host.status().await;
        assert_eq!(status.state, TerminalServerState::Failed);
        assert_eq!(status.reason.as_deref(), Some("storage_failed"));
        assert!(!temp.0.join(CONNECTION_FILE).exists());
    }

    #[tokio::test]
    async fn an_unreadable_setting_is_not_connected() {
        let temp = Temp::new();
        fs::create_dir_all(&temp.0).unwrap();
        fs::write(temp.0.join(CONNECTION_FILE), "{").unwrap();
        let host = EmbeddedHost::launch(&temp.paths(), &PanicProbe);
        assert!(host.core().is_none());
        let status = host.status().await;
        assert_eq!(status.mode, None);
        assert_eq!(status.state, TerminalServerState::Disconnected);
        assert_eq!(status.reason.as_deref(), Some("setting_unreadable"));
    }

    #[test]
    fn status_uses_the_documented_shape() {
        let status = TerminalServerStatus {
            mode: Some(ConnectionMode::Shared),
            state: TerminalServerState::Disconnected,
            reason: Some(NOT_CONNECTED.into()),
            message: Some("m".into()),
            server: None,
            target: Some(SharedTarget {
                url: "https://a".into(),
                service_id: "0190a0b0-0000-7000-8000-000000000001".parse().unwrap(),
                certificate_fingerprint: None,
            }),
            terminal_id: None,
            listen_error: None,
            lan: None,
        };
        assert_eq!(
            serde_json::to_value(&status).unwrap(),
            json!({
                "mode": "shared",
                "state": "disconnected",
                "reason": "not_connected",
                "message": "m",
                "target": {
                    "url": "https://a",
                    "serviceId": "0190a0b0-0000-7000-8000-000000000001",
                },
            })
        );
    }
}
