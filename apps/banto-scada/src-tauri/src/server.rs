//! host 1 of the scada-server (S9b-2, scada-server core design §3-3, §3-4,
//! §3-12): the embedded core is launched once at start in both modes, from
//! the terminal's connection setting, and stopped at exit.
//!
//! - `server_status` (both windows): the terminal's view of its server, for
//!   the Runtime bar and the status window.
//! - `server_connection_get` / `server_connection_set` (Editor only): the
//!   stored setting. A saved setting takes effect at the next start; the
//!   running terminal never switches (design §3-4).
//!
//! S9b-3b: the embedded core listens on `127.0.0.1:8731`; a shared terminal
//! keeps its registration in the Windows credential store and stays
//! subscribed to its server.
//!
//! - `server_terminal_revoke` (Editor only) and `server_terminals` (both
//!   windows): the operations of the server's terminal (`not_embedded` on a
//!   shared terminal). A shared terminal registers by a pairing (段階 3,
//!   below); the enrollment code and its commands were removed in A5.
//! - `server_relay_records` (both windows, S9b-5c): the newest rows of the
//!   server's relay record (`relay.db`), read-only; `not_embedded` on a
//!   shared terminal.
//!
//! 段階 3 A2: this terminal pairs with a server by comparing numbers
//! (`server_pairing_start` / `_state` / `_confirm` / `_cancel`, Editor
//! only, [`scada_server::TerminalPairings`]). The webview sees the number,
//! the server's name, the short `serviceId`, the states and the seconds
//! left; never the nonces, the token, the key or the fingerprint. The key
//! and the setting are stored only after the user's confirmation, and the
//! connection uses them from the next start.
//!
//! 段階 3 A3: the server's terminal approves pairings after its operator
//! compared the numbers: `server_pairings` (both windows: the header's
//! "承認待ち n 件") and `server_pairing_approve` / `server_pairing_refuse`
//! (Editor only, the core refuses them outside commissioning with
//! `auth_unavailable`). Both name the pairing the screen shows
//! (`pairingId`); the core acts on that pairing only, so an old screen's
//! decision never lands on another pairing. The pairings' changes are
//! [`STATUS_CHANGED_EVENT`] too.
//!
//! S9b-3b2: [`start_events`] tells both windows when the view may have
//! changed ([`STATUS_CHANGED_EVENT`], no payload): the shared link's state
//! (connected, disconnected, revoked) and the embedded core's terminal list.
//! The windows read `server_status` / `server_terminals` again, so the
//! header follows the link without the status window open (#486 owner).
//!
//! S9b-4b1: the embedded core also listens on the LAN (HTTPS) when its
//! profile enables it; `server_status` shows it as `lan` on the server's
//! terminal.
//!
//! - `server_lan_set` / `server_lan_certificate_regenerate` (Editor only):
//!   change the LAN listener and make a new certificate. Both take effect
//!   at once (no restart) and tell both windows by
//!   [`STATUS_CHANGED_EVENT`]; `not_embedded` on a shared terminal,
//!   `auth_unavailable` outside the commissioning phase.
//!
//! - `server_browser_ca_export` / `server_browser_ca_regenerate` (Editor
//!   only): save the browser CA's certificate (never its key) where the user
//!   says, and make a new CA. The same errors as the two above.
//!
//! S9b-5b: the terminal's writes go through this server ([`ServerHost::relay`]),
//! and the server's Hub writer is the write key the server's terminal keeps
//! ([`ServerHost::set_hub_writer`], given by `operation`).
//!
//! PR-E1: the server relays writes in an Editor as in Runtime, with the
//! writer of the record applied to it ([`ServerHost::applied`]): the same
//! copy as its reader's, replaced only at the start and after Runtime's Hub
//! connection (`operation::apply_hub_record`).
//!
//! #480 P6b-2a: the alarm server's connection and the alarm source are the
//! embedded core's setting (alarm server connection design §3.4, §7):
//! `server_alarm_setting_get` / `server_alarm_server_save` /
//! `server_alarm_server_remove` / `server_alarm_source_set` /
//! `server_alarm_server_reapply` / `server_alarm_status` (Editor only, `not_embedded` on a shared
//! terminal). The read key is passed once as the save's argument and kept
//! in the Windows credential store (`temp-scada-alarm-read`, account = the
//! connection id); no command returns or logs it.
//!
//! PR-R3: the server's Hub reader is the saved Hub record of the server's
//! terminal ([`ServerHost::set_hub_reader`], given by
//! `operation::give_server_reader`), and Runtime reads its values through
//! the server's values relay (`runtime_read_start`).
//!
//! The commands that change the server's settings are an Admin's in
//! operation and login-free before it ([`SettingsAdmin::server`],
//! docs/design/runtime/server-settings-permission.md §3): the LAN listener,
//! its certificate and the browser CA, the browsers' login setting, the
//! approval and the revocation of a terminal, and the alarm server's
//! connection and source. Refusing a pairing allows nothing and stays open
//! to anyone. A shared terminal's own connection (`server_connection_set`,
//! `server_pairing_start` / `_confirm` and the storing of the registration)
//! is an Admin's too, with the exception of `connection_admin` (§4).
#[cfg(all(test, windows))]
mod desktop_acceptance;

use scada_host::operation_write::{HubQuery, NoServer, WriteRelay};
use scada_server::{
    load_connection_setting, AdvertiseSetup, AlarmKeyStore, AlarmServerStatus, AlarmSettingView,
    AlarmSource, BrowserAccess, CertificateFingerprint, ConnectionMode, ConnectionSetting,
    EmbeddedHost, ErrorCode, HostPaths, HubReader, HubWriter, LanApplied, LanListen,
    LedgerNumberStore, NoServiceHost, PairingCancel, PairingId, PairingView, PendingPairing,
    ServerError, ServiceId, SharedKeys, TagoutState, TerminalClient, TerminalId, TerminalInfo,
    TerminalPairings, TerminalServerState, TerminalServerStatus, WindowsAlarmKeys,
    WindowsLedgerNumbers, WindowsTerminalKeys, DEFAULT_LOOPBACK_PORT,
};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, Runtime, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;
use tokio::sync::RwLock;

use crate::app_mode::{AppMode, Guarded};
use crate::auth::AuthState;
use crate::connection_admin::{Connection, ConnectionAdmin, Recovery};
use crate::settings_admin::SettingsAdmin;

/// The launched host, or why it could not be placed (no data directory).
pub struct ServerHost {
    terminal_dir: Option<PathBuf>,
    host: Arc<RwLock<Option<EmbeddedHost>>>,
    unavailable: Option<&'static str>,
    /// Whether the embedded core's LAN listener is bound (S9b-4b3): read
    /// without the lock by the window's close request.
    lan_serving: AtomicBool,
    /// The saved Hub record applied to the server (PR-R3, PR-E1): the copy
    /// its reader and its writer are made from, so both point at the same
    /// Hub. Replaced only where the record is applied (the start,
    /// Runtime's Hub connection and Editor's explicit application, PR-E2);
    /// Editor's Hub tries never touch it.
    applied: std::sync::Mutex<Option<Arc<scada_host::AppliedHubRead>>>,
    /// This terminal's pairing and the storing of its key and setting
    /// (段階 3 A2); `None` without a data directory.
    pairings: Option<TerminalPairings>,
    /// Between an export writing the browser CA's certificate and a new CA.
    /// Apart from `host`: the chosen place may not answer (a network drive),
    /// and nothing else of the server waits for it. Taken before `host`.
    browser_ca: tokio::sync::Mutex<()>,
}

/// [`ServerHost::held`]. Without an embedded core (a shared terminal, none
/// launched) nothing is set.
pub(crate) struct HeldHost<'a>(tokio::sync::RwLockReadGuard<'a, Option<EmbeddedHost>>);

impl HeldHost<'_> {
    pub(crate) fn core(&self) -> Option<&scada_server::ServerCore> {
        self.0.as_ref().and_then(EmbeddedHost::core)
    }

    /// Gives the embedded core its Hub writer (`None` clears it).
    pub(crate) fn set_hub_writer(&self, writer: Option<Arc<dyn HubWriter>>) {
        if let Some(core) = self.core() {
            core.set_hub_writer(writer);
        }
    }

    /// Gives the embedded core what records batches (S10b B3-2; `None` clears
    /// it).
    pub(crate) fn set_batch_recorder(
        &self,
        recorder: Option<Arc<dyn scada_server::BatchRecorder>>,
    ) {
        if let Some(core) = self.core() {
            core.set_batch_recorder(recorder);
        }
    }

    /// Gives the embedded core its Hub reader (PR-R3; `None` clears it).
    /// Call inside the Tokio runtime: the core's Hub watch starts on it.
    pub(crate) fn set_hub_reader(&self, reader: Option<Arc<dyn HubReader>>) {
        if let Some(core) = self.core() {
            core.set_hub_reader(reader);
        }
    }
}

impl ServerHost {
    /// Launches host 1 from the terminal's data directory. Never fails: an
    /// outcome that is not a running server is reported by `server_status`.
    /// The LAN listener is advertised over mDNS on the Private and Domain
    /// networks while it listens (段階 2 D1).
    pub fn launch(
        terminal_dir: Result<PathBuf, &'static str>,
        auth: Option<Arc<scada_host::auth_phase::AuthHost>>,
    ) -> Self {
        Self::launch_advertising(
            terminal_dir,
            Arc::new(WindowsTerminalKeys),
            Arc::new(WindowsAlarmKeys),
            DEFAULT_LOOPBACK_PORT,
            Some(Arc::new(WindowsLedgerNumbers)),
            Some(AdvertiseSetup::platform()),
            auth,
        )
    }

    /// [`Self::launch`] with the key store and the loopback port (`0` picks
    /// a free one): tests use memory and a free port, and advertise nothing.
    #[cfg(test)]
    pub fn launch_with(
        terminal_dir: Result<PathBuf, &'static str>,
        keys: SharedKeys,
        port: u16,
    ) -> Self {
        Self::launch_with_alarm_keys(
            terminal_dir,
            keys,
            Arc::new(scada_server::MemoryAlarmKeys::default()),
            port,
        )
    }

    /// [`Self::launch_with`] with the alarm server's key store (tests).
    #[cfg(test)]
    pub fn launch_with_alarm_keys(
        terminal_dir: Result<PathBuf, &'static str>,
        keys: SharedKeys,
        alarm_keys: Arc<dyn AlarmKeyStore>,
        port: u16,
    ) -> Self {
        Self::launch_advertising(terminal_dir, keys, alarm_keys, port, None, None, None)
    }

    fn launch_advertising(
        terminal_dir: Result<PathBuf, &'static str>,
        keys: SharedKeys,
        alarm_keys: Arc<dyn AlarmKeyStore>,
        port: u16,
        ledger_numbers: Option<Arc<dyn LedgerNumberStore>>,
        advertise: Option<AdvertiseSetup>,
        auth: Option<Arc<scada_host::auth_phase::AuthHost>>,
    ) -> Self {
        match terminal_dir {
            Ok(dir) => {
                let paths = HostPaths {
                    profile_dir: dir.join("server"),
                    terminal_dir: dir.clone(),
                };
                let mut host = EmbeddedHost::launch(&paths, &NoServiceHost);
                // Before anything records batches (`set_batch_recorder`).
                if let (Some(core), Some(numbers)) = (host.core(), ledger_numbers) {
                    core.use_ledger_numbers(numbers);
                }
                if let Some(setup) = advertise {
                    host.set_advertise(setup);
                }
                let pairings = TerminalPairings::new(dir.clone(), keys.clone());
                tauri::async_runtime::block_on(async {
                    if let Some(core) = host.core() {
                        if scada_host::shared_identity::install(core, auth.as_deref())
                            .await
                            .is_err()
                        {
                            eprintln!("[banto-scada] SCADA identity unavailable; ACK and operational login disabled");
                        }
                    } else if let Some(auth) = auth
                        .as_deref()
                        .filter(|_| host.mode() != Some(ConnectionMode::Shared))
                    {
                        // A server startup failure must not silently restore local passwords.
                        if !matches!(
                            paths.profile_dir.join("scada-identity.json").try_exists(),
                            Ok(false)
                        ) {
                            auth.configure_shared(None).await;
                        }
                    }
                    host.start_services(keys, port).await;
                    if host.mode() == Some(ConnectionMode::Shared) {
                        if let Some(auth) = auth.as_deref() {
                            let client = match host.server_client() {
                                Ok(TerminalClient::Shared(c)) => Some(c),
                                _ => None,
                            };
                            auth.configure_remote(client).await;
                        }
                    }
                    // The saved alarm setting (#480 P6b-2a); a shared terminal
                    // runs no server and has none.
                    if host.core().is_some() {
                        if let Err(error) = host.use_alarm_keys(alarm_keys) {
                            // Never the key: the error names the store's
                            // refusal only. An unreadable key leaves the
                            // mirror `alarm_key_unreadable` under the saved
                            // id; the Editor re-applies it.
                            eprintln!("the alarm server setting was not applied: {error}");
                        }
                    }
                });
                Self {
                    lan_serving: AtomicBool::new(host.lan_url().is_some()),
                    host: Arc::new(RwLock::new(Some(host))),
                    terminal_dir: Some(dir),
                    unavailable: None,
                    applied: Default::default(),
                    browser_ca: Default::default(),
                    pairings: Some(pairings),
                }
            }
            Err(reason) => Self {
                terminal_dir: None,
                host: Arc::new(RwLock::new(None)),
                unavailable: Some(reason),
                lan_serving: AtomicBool::new(false),
                applied: Default::default(),
                browser_ca: Default::default(),
                pairings: None,
            },
        }
    }

    /// Stops the embedded core (at exit), after the commands in flight.
    pub async fn stop(&self) {
        if let Some(host) = self.host.write().await.as_mut() {
            host.stop();
        }
        self.lan_serving.store(false, Ordering::SeqCst);
    }

    /// Whether this terminal serves other terminals on the LAN now: the
    /// embedded core's LAN listener is bound. Enabled but not bound serves
    /// nobody.
    pub fn lan_serving(&self) -> bool {
        self.lan_serving.load(Ordering::SeqCst)
    }

    /// Notes the LAN listener of `host` after a change, under the lock.
    fn note_lan(&self, host: &EmbeddedHost) {
        self.lan_serving
            .store(host.lan_url().is_some(), Ordering::SeqCst);
    }

    /// The client of this terminal's server, taken out of the lock so a
    /// request over HTTP does not hold it (#315 T1b2).
    pub(crate) async fn client(&self) -> Result<TerminalClient, ServerError> {
        match self.host.read().await.as_ref() {
            Some(host) => host.server_client(),
            None => Err(self.missing()),
        }
    }

    /// The terminal's way to its server's write (S9b-5b) and to the
    /// server's Hub reads (PR-R4: the write's checks read the Hub through
    /// the server, never directly), from one client: the embedded core in
    /// process, or the shared server with this terminal's key. A terminal
    /// without a usable server answers both with why (`not_registered`,
    /// `unreachable`, ...), so nothing is sent.
    pub(crate) async fn terminal(&self) -> (Arc<dyn WriteRelay>, Arc<dyn HubQuery>) {
        match self.client().await {
            Ok(client) => (Arc::new(client.clone()), Arc::new(client)),
            Err(error) => (Arc::new(NoServer(error.clone())), Arc::new(NoServer(error))),
        }
    }

    pub(crate) async fn install_browser_operations(
        &self,
        startup: &crate::runtime::StartupProject,
        operations: &crate::operation::OperationState,
        auth: &crate::auth::AuthState,
        native: &crate::NativeHost,
    ) {
        if let Some(core) = self.host.read().await.as_ref().and_then(EmbeddedHost::core) {
            crate::operation::install_browser_operations(core, startup, operations, auth, native);
        }
    }

    pub(crate) async fn install_browser_view(
        &self,
        project: Vec<u8>,
        js: Vec<u8>,
        css: Vec<u8>,
        revision: Arc<crate::ReadRevision>,
    ) {
        if let Some(core) = self.host.read().await.as_ref().and_then(EmbeddedHost::core) {
            core.install_browser_view(project, js, css, move || {
                let frame = {
                    let guard = revision.0.lock().ok()?;
                    let frames = guard.as_ref()?;
                    frames.has_changed().ok()?;
                    let current = frames.borrow().clone();
                    current
                };
                let update = crate::ReadDisplayStream::new(&frame).next(&frame).ok()?;
                serde_json::to_value(update).ok()
            });
        }
    }

    /// The host kept from changing while the Hub record is applied to it.
    /// Taken before the auth's transition lock, never under it
    /// (`settings_admin`).
    pub(crate) async fn held(&self) -> HeldHost<'_> {
        HeldHost(self.host.read().await)
    }

    /// Keeps `applied` as the record applied to the server (PR-E1).
    pub(crate) fn set_applied(&self, applied: Option<Arc<scada_host::AppliedHubRead>>) {
        *self.applied.lock().unwrap_or_else(|e| e.into_inner()) = applied;
    }

    /// The record applied to the server (PR-E1), `None` when none was.
    pub(crate) fn applied(&self) -> Option<Arc<scada_host::AppliedHubRead>> {
        self.applied
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Holds the host as a change of the LAN does (tests keep others
    /// waiting with it).
    #[cfg(test)]
    pub(crate) async fn hold_for_test(&self) -> impl Drop + '_ {
        self.host.write().await
    }

    /// Whether this terminal runs the server (the embedded core): `false` on
    /// a shared terminal and when the server did not launch (PR-E2).
    pub(crate) async fn runs_server(&self) -> bool {
        self.host
            .read()
            .await
            .as_ref()
            .and_then(EmbeddedHost::core)
            .is_some()
    }

    /// Whether this terminal launched as a shared terminal (S9b-5b: it keeps
    /// no Hub write key).
    pub(crate) async fn is_shared(&self) -> bool {
        self.host.read().await.as_ref().and_then(EmbeddedHost::mode) == Some(ConnectionMode::Shared)
    }

    /// Records a reconciliation of the tags (the server's terminal) with
    /// the Admin's name.
    pub(crate) async fn reconcile(
        &self,
        admin: &SettingsAdmin<'_>,
        note: &str,
    ) -> Result<(), Guarded<ServerError>> {
        let host = self.host.read().await;
        let host = host.as_ref().ok_or_else(|| guarded_host_error(self))?;
        let user = admin.tag_user();
        admin
            .hold(async { host.confirm_tagout_reconciled(note, user) })
            .await
    }

    /// Asks the embedded core (the server's terminal only).
    pub(crate) async fn with_core<T>(
        &self,
        ask: impl FnOnce(&scada_server::ServerCore) -> Result<T, ServerError>,
    ) -> Result<T, ServerError> {
        let host = self.host.read().await;
        ask(host.as_ref().ok_or_else(|| self.missing())?.embedded()?)
    }

    /// Keeps everyone else from the host while `run` does.
    #[cfg(test)]
    pub(crate) async fn hold_host(&self, run: impl FnOnce()) {
        let _held = self.host.write().await;
        tokio::task::block_in_place(run);
    }

    /// Changes the embedded core for `admin`, asked again here. `change`
    /// does not wait.
    pub(crate) async fn change_core<T>(
        &self,
        admin: &SettingsAdmin<'_>,
        change: impl FnOnce(&scada_server::ServerCore) -> Result<T, ServerError>,
    ) -> Result<T, Guarded<ServerError>> {
        let host = self.host.read().await;
        let host = host.as_ref().ok_or_else(|| guarded_host_error(self))?;
        let core = host.embedded().map_err(Guarded::Inner)?;
        admin.hold(async { change(core) }).await
    }

    /// The tag-out's restore entry (the server's terminal, #490 owner).
    pub(crate) async fn mark_restore(
        &self,
        admin: &SettingsAdmin<'_>,
    ) -> Result<TagoutState, Guarded<ServerError>> {
        let host = self.host.read().await;
        let host = host.as_ref().ok_or_else(|| guarded_host_error(self))?;
        // The write in flight may wait for its Hub: waited for before the
        // transition lock, not under it.
        let turn = host.tagout_restore_turn().await.map_err(Guarded::Inner)?;
        admin.hold(async { turn.mark() }).await
    }

    /// Registers a terminal named `name` with this (the server's) terminal by
    /// a pairing over its loopback listener, approved here as its operator
    /// would: the `serviceId` and the registration, for tests whose shared
    /// terminal starts afterwards with the key.
    #[cfg(test)]
    pub(crate) fn pair_for_tests(
        &self,
        name: &str,
    ) -> (ServiceId, scada_server::StoredRegistration) {
        let host = tauri::async_runtime::block_on(self.host.read());
        let host = host.as_ref().expect("a host");
        let url = host.listen_url().expect("listening").to_owned();
        let core = host.core().expect("the server's terminal");
        let registration = tauri::async_runtime::block_on(async {
            let clock: scada_server::PairingClock = Arc::new(std::time::Instant::now);
            let mut pairing = scada_server::TerminalPairing::start(&url, name, clock())
                .await
                .expect("pairing request");
            let shown = core.pairings().unwrap();
            let request = shown.iter().find(|p| p.terminal_name == name).unwrap();
            core.approve_pairing(request.pairing_id).unwrap();
            pairing.confirm(&clock).await.expect("registered")
        });
        (core.service_id(), registration)
    }

    /// Approves the server's first pairing, as its operator would, for the
    /// tests of the terminal's side.
    #[cfg(test)]
    pub(crate) fn approve_first_pairing_for_tests(&self) {
        let host = tauri::async_runtime::block_on(self.host.read());
        let core = host.as_ref().and_then(EmbeddedHost::core).unwrap();
        let first = core.pairings().unwrap()[0].pairing_id;
        core.approve_pairing(first).unwrap();
    }

    /// This terminal's connection, to ask whether it is broken (`None`
    /// without a data directory).
    pub(crate) fn connection(&self) -> Option<Connection> {
        let storage = self.pairings.as_ref()?.storage().clone();
        Some(Connection::new(self.host.clone(), storage))
    }

    fn pairings(&self) -> Result<&TerminalPairings, Guarded<ServerError>> {
        self.pairings
            .as_ref()
            .ok_or_else(|| guarded_host_error(self))
    }

    /// The `serviceId` of the server this terminal is connected to with an
    /// accepted key (design §5.4.8: no pairing with it again).
    async fn connected_service(&self) -> Option<ServiceId> {
        let host = self.host.read().await;
        let status = host.as_ref()?.status().await;
        if status.state == TerminalServerState::Connected {
            status.target.map(|t| t.service_id)
        } else {
            None
        }
    }

    /// The embedded core's stored alarm setting (#480 P6b-5a): `None` when
    /// this terminal runs no server (a shared terminal, no data directory,
    /// stopped), so no alarm server can judge beside its Engine.
    pub(crate) async fn embedded_alarm_setting(
        &self,
    ) -> Option<Result<AlarmSettingView, ServerError>> {
        let host = self.host.read().await;
        match host.as_ref()?.alarm_setting() {
            Err(error)
                if matches!(
                    error.code,
                    scada_server::ErrorCode::NotEmbedded | scada_server::ErrorCode::ServerStopped
                ) =>
            {
                None
            }
            read => Some(read),
        }
    }

    /// Stores the embedded core's alarm source (see
    /// [`server_alarm_source_set`]).
    pub(crate) async fn set_alarm_source(
        &self,
        source: AlarmSource,
    ) -> Result<AlarmSettingView, ServerError> {
        let host = self.host.read().await;
        host.as_ref()
            .ok_or_else(|| self.missing())?
            .set_alarm_source(source)
    }

    /// [`Self::set_alarm_source`] as the Admin who asked.
    pub(crate) async fn change_alarm_source(
        &self,
        admin: &SettingsAdmin<'_>,
        source: AlarmSource,
    ) -> Result<AlarmSettingView, Guarded<ServerError>> {
        let host = self.host.read().await;
        let host = host.as_ref().ok_or_else(|| guarded_host_error(self))?;
        admin.hold(async { host.set_alarm_source(source) }).await
    }

    /// Hands the provisional-Engine gate to the embedded core, which
    /// delivers it to the terminals in the mirror's state (#480 P6b-5c).
    pub(crate) async fn set_provisional_gate(
        &self,
        gate: Option<scada_server::ProvisionalGateStatus>,
    ) -> Result<(), ServerError> {
        let host = self.host.read().await;
        host.as_ref()
            .ok_or_else(|| self.missing())?
            .set_provisional_gate(gate)
    }

    /// The embedded core's mirror state as a terminal reads it (tests).
    #[cfg(test)]
    pub(crate) async fn alarm_mirror_status_for_tests(&self) -> scada_server::MirrorStatus {
        let host = self.host.read().await;
        host.as_ref()
            .expect("a host")
            .alarm_status()
            .await
            .expect("alarm status")
            .mirror
    }

    fn missing(&self) -> ServerError {
        ServerError::new(
            scada_server::ErrorCode::StorageFailed,
            self.dir().err().unwrap_or_default(),
        )
    }

    fn dir(&self) -> Result<&PathBuf, String> {
        self.terminal_dir.as_ref().ok_or_else(|| {
            self.unavailable
                .unwrap_or("no app data directory")
                .to_owned()
        })
    }
}

/// Sent to every window when the server view may have changed.
pub const STATUS_CHANGED_EVENT: &str = "server_status_changed";

/// Sent to every window when the tags this terminal's server holds may have
/// changed (#315 T3a): the window reads `tagout_list` again. The tags'
/// availability also follows [`STATUS_CHANGED_EVENT`].
pub const TAGOUT_CHANGED_EVENT: &str = "tagout_changed";

/// Watches the shared link and the embedded core's terminal list and emits
/// [`STATUS_CHANGED_EVENT`] on each change, and the server's tags for
/// [`TAGOUT_CHANGED_EVENT`]. The watches end with the host (its senders are
/// dropped at stop), and so do these tasks.
pub fn start_events<R: Runtime>(app: AppHandle<R>) {
    let (link, terminals, pairings, tags, advertise) = {
        let server = app.state::<ServerHost>();
        let host = tauri::async_runtime::block_on(server.host.read());
        match host.as_ref() {
            Some(host) => (
                host.link_state(),
                host.terminal_changes(),
                host.pairing_changes(),
                host.tag_changes(),
                Some(host.advertise_changes()),
            ),
            None => (None, None, None, None, None),
        }
    };
    if let Some(mut pairings) = pairings {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            while pairings.changed().await.is_ok() {
                let _ = app.emit(STATUS_CHANGED_EVENT, ());
            }
        });
    }
    if let Some(mut tags) = tags {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            while tags.changed().await.is_ok() {
                let _ = app.emit(TAGOUT_CHANGED_EVENT, ());
            }
        });
    }
    if let Some(mut link) = link {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            while link.changed().await.is_ok() {
                // A watch may coalesce a loss and the next connection.
                crate::server_alarm_session::terminal_link_changed(&app);
                let _ = app.emit(STATUS_CHANGED_EVENT, ());
            }
        });
    }
    if let Some(mut advertise) = advertise {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            while advertise.changed().await.is_ok() {
                let _ = app.emit(STATUS_CHANGED_EVENT, ());
            }
        });
    }
    if let Some(mut terminals) = terminals {
        tauri::async_runtime::spawn(async move {
            while terminals.changed().await.is_ok() {
                let _ = app.emit(STATUS_CHANGED_EVENT, ());
            }
        });
    }
}

#[tauri::command]
pub async fn server_status(server: State<'_, ServerHost>) -> Result<TerminalServerStatus, String> {
    match server.host.read().await.as_ref() {
        Some(host) => Ok(host.status().await),
        None => Err(server.dir().err().unwrap_or_default()),
    }
}

/// The stored setting, or why it cannot be read.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionSettingView {
    #[serde(skip_serializing_if = "Option::is_none")]
    setting: Option<ConnectionSetting>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<ServerError>,
}

#[tauri::command]
pub fn server_connection_get(
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
) -> Result<ConnectionSettingView, String> {
    mode.require_editor()?;
    let dir = server.dir()?;
    Ok(match load_connection_setting(dir) {
        Ok(setting) => ConnectionSettingView {
            setting: Some(setting),
            error: None,
        },
        Err(error) => ConnectionSettingView {
            setting: None,
            error: Some(error),
        },
    })
}

/// Stores the setting under the pairing's storing lock, so a setting typed
/// by hand never falls between a pairing's steps (design §5.4.5).
/// `expected_terminal_id` is the `terminalId` of the stored setting the
/// draft was read from (absent when it had none); when the stored setting
/// names another terminal now (a pairing stored one meanwhile), the save is
/// refused with `saved_setting_changed` and nothing is written (#532 Codex).
/// `recovery`: a local Admin's name and password, for this save only
/// (`connection_admin`).
#[tauri::command]
pub async fn server_connection_set(
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    setting: ConnectionSetting,
    expected_terminal_id: Option<TerminalId>,
    recovery: Option<Recovery>,
) -> Result<(), Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let admin = ConnectionAdmin::ask(&auth, &server, recovery).await?;
    let storage = server.pairings()?.storage();
    admin
        .hold(storage.save_setting(&setting, expected_terminal_id))
        .await
}

/// Asks the server at `url` for a pairing as `name` (段階 3 A2). Not while
/// the last registration's clean-up is pending (`pairing_cleanup_pending`)
/// or while connected to that server with an accepted key
/// (`already_registered`). The permission it is asked with (`recovery` as
/// in [`server_connection_set`]) is kept with this pairing until its
/// registration is stored.
#[tauri::command]
pub async fn server_pairing_start(
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    url: String,
    name: String,
    recovery: Option<Recovery>,
) -> Result<PairingView, Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let admin = ConnectionAdmin::ask(&auth, &server, recovery).await?;
    let connected = server.connected_service().await;
    server
        .pairings()?
        .start(&url, &name, connected, Arc::new(admin))
        .await
        .map_err(Guarded::Inner)
}

/// The pairing read from the server, and a registration an earlier start
/// left unfinished (to revoke on the server, design §5.4.5).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingSnapshot {
    #[serde(skip_serializing_if = "Option::is_none")]
    pairing: Option<PairingView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unfinished: Option<TerminalId>,
}

#[tauri::command]
pub async fn server_pairing_state(
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
) -> Result<PairingSnapshot, Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let pairing = server.pairings()?.state().await;
    let unfinished = server
        .host
        .read()
        .await
        .as_ref()
        .and_then(EmbeddedHost::unfinished_registration);
    Ok(PairingSnapshot {
        pairing,
        unfinished,
    })
}

/// The user saw the same number on both screens of the pairing `attempt`
/// (the `attempt` of the view the screen shows). Another pairing (the one
/// shown was replaced) is left as it is: `pairing_unknown`.
#[tauri::command]
pub async fn server_pairing_confirm(
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    attempt: u64,
) -> Result<PairingView, Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let pairings = server.pairings()?;
    // Asked before the server is told, so a refusal registers nothing.
    let permit = pairings.permit(attempt).await.map_err(Guarded::Inner)?;
    permit.check().await.map_err(Guarded::Auth)?;
    pairings.confirm(attempt).await.map_err(Guarded::Inner)
}

/// The user cancelled the pairing `attempt`, or the window closed. Another
/// pairing is left as it is (`pairing_unknown`). `registered` when a read
/// that came first had already stored the registration (nothing is taken
/// back; the screen shows it as registered, design §5.4.5).
#[tauri::command]
pub async fn server_pairing_cancel(
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    attempt: u64,
) -> Result<PairingCancel, Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    server
        .pairings()?
        .cancel(attempt)
        .await
        .map_err(Guarded::Inner)
}

fn guarded_host_error(server: &ServerHost) -> Guarded<ServerError> {
    Guarded::Inner(ServerError::new(
        scada_server::ErrorCode::StorageFailed,
        server.dir().err().unwrap_or_default(),
    ))
}

#[tauri::command]
pub async fn server_browser_mode(
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    service_id: scada_server::ServiceId,
    setting: Option<scada_server::BrowserMode>,
) -> Result<scada_server::BrowserMode, Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    // Reading the setting asks nothing.
    let admin = match setting {
        Some(_) => Some(SettingsAdmin::server(&auth).await?),
        None => None,
    };
    let host = server.host.read().await;
    let host = host.as_ref().ok_or_else(|| guarded_host_error(&server))?;
    let core = host.core().ok_or_else(|| {
        Guarded::Inner(ServerError::new(
            scada_server::ErrorCode::NotEmbedded,
            "this terminal does not run the server",
        ))
    })?;
    if let (Some(value), Some(admin)) = (setting, &admin) {
        admin
            .hold(async { core.set_browser_mode(service_id, value) })
            .await?;
        return Ok(value);
    }
    if core.service_id() != service_id {
        return Err(Guarded::Inner(ServerError::new(
            scada_server::ErrorCode::WrongService,
            "server changed",
        )));
    }
    core.browser_mode().map_err(Guarded::Inner)
}

#[tauri::command]
pub async fn server_identity_preview(
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    draft: String,
    tls_pin: String,
    key_pin: String,
) -> Result<scada_host::shared_identity::Preview, Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let host = server.host.read().await;
    let host = host.as_ref().ok_or_else(|| guarded_host_error(&server))?;
    let core = host.core().ok_or_else(|| guarded_host_error(&server))?;
    let terminals = host.terminals().map_err(Guarded::Inner)?;
    scada_host::shared_identity::preview(core.service_id(), &terminals, &draft, &tls_pin, &key_pin)
        .map_err(Guarded::Inner)
}

#[tauri::command]
pub async fn server_terminal_revoke(
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    id: TerminalId,
) -> Result<scada_server::Revocation, Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let admin = SettingsAdmin::server(&auth).await?;
    let host = server.host.read().await;
    let host = host.as_ref().ok_or_else(|| guarded_host_error(&server))?;
    admin.hold(async { host.revoke_terminal(id) }).await
}

#[tauri::command]
pub async fn server_terminals(
    server: State<'_, ServerHost>,
) -> Result<Vec<TerminalInfo>, ServerError> {
    let host = server.host.read().await;
    let host = host.as_ref().ok_or_else(|| {
        ServerError::new(
            scada_server::ErrorCode::StorageFailed,
            server.dir().err().unwrap_or_default(),
        )
    })?;
    host.terminals()
}

/// The pairings waiting for this (the server's) terminal's operator
/// (段階 3 A3). Both windows: the header counts them in Runtime too.
#[tauri::command]
pub async fn server_pairings(
    server: State<'_, ServerHost>,
) -> Result<Vec<PendingPairing>, ServerError> {
    let host = server.host.read().await;
    let host = host.as_ref().ok_or_else(|| {
        ServerError::new(
            scada_server::ErrorCode::StorageFailed,
            server.dir().err().unwrap_or_default(),
        )
    })?;
    host.pairings()
}

/// The operator saw the same number on both screens: approves the pairing
/// the screen shows (`pairingId`), and no other.
#[tauri::command]
pub async fn server_pairing_approve(
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    pairing_id: PairingId,
) -> Result<(), Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let admin = SettingsAdmin::server(&auth).await?;
    let host = server.host.read().await;
    let host = host.as_ref().ok_or_else(|| guarded_host_error(&server))?;
    admin.hold(async { host.approve_pairing(pairing_id) }).await
}

/// Refuses the pairing the screen shows (`pairingId`), and no other.
#[tauri::command]
pub async fn server_pairing_refuse(
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    pairing_id: PairingId,
) -> Result<(), Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let host = server.host.read().await;
    let host = host.as_ref().ok_or_else(|| guarded_host_error(&server))?;
    host.refuse_pairing(pairing_id).map_err(Guarded::Inner)
}

/// The most relay rows the status window asks for (S9b-5c).
const RELAY_RECORDS_SHOWN: u32 = 100;

/// The newest rows of the server's relay record, at most `limit` (capped at
/// [`RELAY_RECORDS_SHOWN`]), read-only (S9b-5c). `not_embedded` on a shared
/// terminal: the record is the server's.
#[tauri::command]
pub async fn server_relay_records(
    server: State<'_, ServerHost>,
    limit: u32,
) -> Result<Vec<scada_server::RelayRecord>, ServerError> {
    let host = server.host.read().await;
    let host = host.as_ref().ok_or_else(|| server.missing())?;
    host.write_records(limit.min(RELAY_RECORDS_SHOWN))
}

/// Changes the LAN listener now (S9b-4b1). An error means nothing changed;
/// a stored setting that cannot be bound is `Ok` with `listenError`.
#[tauri::command]
pub async fn server_lan_set<R: Runtime>(
    app: AppHandle<R>,
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    setting: LanListen,
) -> Result<LanApplied, Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let admin = SettingsAdmin::server(&auth).await?;
    let applied = {
        let mut host = server.host.write().await;
        let host = host.as_mut().ok_or_else(|| guarded_host_error(&server))?;
        let applied = admin.hold(host.set_lan_listen(setting)).await;
        server.note_lan(host);
        applied?
    };
    let _ = app.emit(STATUS_CHANGED_EVENT, ());
    Ok(applied)
}

/// Makes a new LAN certificate and returns its fingerprint; the terminals
/// pinning the old one are refused (`certificate_mismatch`) until their
/// setting holds the new one.
#[tauri::command]
pub async fn server_lan_certificate_regenerate<R: Runtime>(
    app: AppHandle<R>,
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
) -> Result<CertificateFingerprint, Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let admin = SettingsAdmin::server(&auth).await?;
    let fingerprint = {
        let mut host = server.host.write().await;
        let host = host.as_mut().ok_or_else(|| guarded_host_error(&server))?;
        let fingerprint = admin.hold(host.regenerate_lan_certificate()).await;
        server.note_lan(host);
        fingerprint?
    };
    let _ = app.emit(STATUS_CHANGED_EVENT, ());
    Ok(fingerprint)
}

/// Where a test saves the CA certificate instead of the dialog's answer,
/// and whether a new CA is made while the dialog is open.
#[cfg(test)]
pub(crate) struct FixtureCertificate {
    pub file: std::path::PathBuf,
    pub regenerate_meanwhile: Arc<AtomicBool>,
    /// Held by the test: the chosen place does not answer.
    pub stuck: Arc<std::sync::Mutex<()>>,
    pub writing: Arc<AtomicBool>,
}

async fn pick_certificate_file<R: Runtime>(
    window: &WebviewWindow<R>,
    name: &str,
) -> Option<std::path::PathBuf> {
    #[cfg(test)]
    if let Some(fixture) = window.try_state::<FixtureCertificate>() {
        if fixture.regenerate_meanwhile.load(Ordering::Relaxed) {
            let server = window.state::<ServerHost>();
            let host = server.host.read().await;
            host.as_ref().unwrap().regenerate_browser_ca().unwrap();
        }
        return Some(fixture.file.clone());
    }
    let (sender, receiver) = tokio::sync::oneshot::channel();
    window
        .dialog()
        .file()
        .set_parent(window)
        .set_title("認証局の証明書を保存")
        .set_file_name(name)
        .add_filter("証明書", &["cer"])
        .save_file(move |path| {
            let _ = sender.send(path);
        });
    receiver.await.ok().flatten()?.into_path().ok()
}

fn current_browser_access(
    server: &ServerHost,
    host: Option<&EmbeddedHost>,
) -> Result<BrowserAccess, Guarded<ServerError>> {
    let host = host.ok_or_else(|| guarded_host_error(server))?;
    host.browser_access()
        .map_err(Guarded::Inner)?
        .ok_or_else(|| {
            Guarded::Inner(ServerError::new(
                ErrorCode::InvalidSetting,
                "there is no browser CA until the LAN listener runs",
            ))
        })
}

/// Saves the browser CA's certificate (DER) where the user says, to install
/// on the browsers' computers. Answers `{"status": "saved", "fileName",
/// "caFingerprint"}` with the fingerprint of what was written,
/// `{"status": "cancelled"}`, `{"status": "changed"}` when a new CA was made
/// while the dialog was open (nothing is written), or `{"status":
/// "write_failed", "message"}` for the chosen file; an error is the server's.
#[tauri::command]
pub async fn server_browser_ca_export<R: Runtime>(
    window: WebviewWindow<R>,
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
) -> Result<serde_json::Value, Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let asked = {
        let host = server.host.read().await;
        current_browser_access(&server, host.as_ref())?
    };
    // The host is not held while the dialog is open.
    let name = format!("{}-ca.cer", asked.host.trim_end_matches(".local"));
    let Some(path) = pick_certificate_file(&window, &name).await else {
        return Ok(serde_json::json!({"status": "cancelled"}));
    };
    // Until the file is written, so what is said to be saved is the current
    // one. The host is held only to read the certificate.
    let _writing = server.browser_ca.lock().await;
    let access = {
        let host = server.host.read().await;
        current_browser_access(&server, host.as_ref())?
    };
    if access.ca_fingerprint != asked.ca_fingerprint {
        return Ok(serde_json::json!({"status": "changed"}));
    }
    #[cfg(test)]
    let fixture = window
        .try_state::<FixtureCertificate>()
        .map(|f| (Arc::clone(&f.stuck), Arc::clone(&f.writing)));
    let (file, certificate) = (path.clone(), access.ca_certificate);
    let written = tauri::async_runtime::spawn_blocking(move || {
        #[cfg(test)]
        let _stuck = fixture.as_ref().map(|(stuck, writing)| {
            writing.store(true, Ordering::Relaxed);
            stuck.lock().unwrap()
        });
        std::fs::write(file, certificate)
    })
    .await
    .map_err(|e| Guarded::Inner(ServerError::new(ErrorCode::Internal, e.to_string())))?;
    if let Err(error) = written {
        return Ok(serde_json::json!({
            "status": "write_failed",
            "message": error.to_string(),
        }));
    }
    Ok(serde_json::json!({
        "status": "saved",
        "fileName": path.file_name().map(|n| n.to_string_lossy()),
        "caFingerprint": access.ca_fingerprint,
    }))
}

/// Makes a new browser CA and returns its fingerprint. The browsers refuse
/// the server until the new certificate is installed on their computers.
#[tauri::command]
pub async fn server_browser_ca_regenerate<R: Runtime>(
    app: AppHandle<R>,
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
) -> Result<CertificateFingerprint, Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let admin = SettingsAdmin::server(&auth).await?;
    let access = {
        // Not while an export writes the certificate.
        let _writing = server.browser_ca.lock().await;
        let host = server.host.read().await;
        let host = host.as_ref().ok_or_else(|| guarded_host_error(&server))?;
        admin.hold(async { host.regenerate_browser_ca() }).await?
    };
    let _ = app.emit(STATUS_CHANGED_EVENT, ());
    Ok(access.ca_fingerprint)
}

/// The alarm server's connection setting and the alarm source of the
/// embedded core (#480 P6b-2a). Never the read key: `keyStored` only.
#[tauri::command]
pub async fn server_alarm_setting_get(
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
) -> Result<AlarmSettingView, Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let host = server.host.read().await;
    let host = host.as_ref().ok_or_else(|| guarded_host_error(&server))?;
    host.alarm_setting().map_err(Guarded::Inner)
}

/// Saves the alarm server's URL, fingerprint (https only) and read key
/// under a new connection id; the mirror switches at once. The key is
/// required on every save (a new id needs its key); changing only the
/// alarm source is [`server_alarm_source_set`], which keeps the key. The
/// key is never returned, logged or put in an error.
#[tauri::command]
pub async fn server_alarm_server_save<R: Runtime>(
    app: AppHandle<R>,
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    url: String,
    certificate_fingerprint: Option<CertificateFingerprint>,
    read_key: String,
) -> Result<AlarmSettingView, Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let admin = SettingsAdmin::server(&auth).await?;
    // Under the alarm apply lock from before the setting is written until the
    // Engine is held: a provisional apply cannot run in between on the old
    // setting (#551 owner).
    let native = app.state::<crate::NativeHost>();
    let _alarm_operation = native.alarm_operation.lock().await;
    let host = server.host.read().await;
    let host = host.as_ref().ok_or_else(|| guarded_host_error(&server))?;
    let saved = admin
        .hold(async { host.save_alarm_server(&url, certificate_fingerprint, &read_key) })
        .await?;
    // The provisional Engine follows the new connection (or its removal) at
    // once, not only once the mirror reaches it (#551).
    crate::alarm_gate::connection_changed_locked(&app).await;
    Ok(saved)
}

/// Removes the alarm server's connection and its read key.
#[tauri::command]
pub async fn server_alarm_server_remove<R: Runtime>(
    app: AppHandle<R>,
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
) -> Result<AlarmSettingView, Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let admin = SettingsAdmin::server(&auth).await?;
    // Under the alarm apply lock from before the setting is written until the
    // Engine is held: a provisional apply cannot run in between on the old
    // setting (#551 owner).
    let native = app.state::<crate::NativeHost>();
    let _alarm_operation = native.alarm_operation.lock().await;
    let host = server.host.read().await;
    let host = host.as_ref().ok_or_else(|| guarded_host_error(&server))?;
    let saved = admin.hold(async { host.remove_alarm_server() }).await?;
    // The provisional Engine follows the new connection (or its removal) at
    // once, not only once the mirror reaches it (#551).
    crate::alarm_gate::connection_changed_locked(&app).await;
    Ok(saved)
}

/// Reads the saved connection's read key again and applies it under the
/// saved connection id (a key the credential store could not give at
/// startup, `alarm_key_unreadable`). Takes no new id and writes nothing.
#[tauri::command]
pub async fn server_alarm_server_reapply<R: Runtime>(
    app: AppHandle<R>,
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
) -> Result<(), Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let admin = SettingsAdmin::server(&auth).await?;
    // Under the alarm apply lock from before the setting is written until the
    // Engine is held: a provisional apply cannot run in between on the old
    // setting (#551 owner).
    let native = app.state::<crate::NativeHost>();
    let _alarm_operation = native.alarm_operation.lock().await;
    let host = server.host.read().await;
    let host = host.as_ref().ok_or_else(|| guarded_host_error(&server))?;
    admin.hold(async { host.reapply_alarm_server() }).await?;
    // The provisional Engine follows the new connection (or its removal) at
    // once, not only once the mirror reaches it (#551).
    crate::alarm_gate::connection_changed_locked(&app).await;
    Ok(())
}

/// Stores the alarm source (`provisional` / `alarmServer`); the connection
/// and its key are kept. The provisional Engine follows it (#480 P6b-5a,
/// `alarm_gate`): to `alarmServer` it is stopped, and the switch is
/// refused (`provisional_unacked_remain`, back to `provisional`) while it
/// keeps unacked occurrences.
#[tauri::command]
pub async fn server_alarm_source_set<R: Runtime>(
    app: AppHandle<R>,
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
    auth: State<'_, AuthState>,
    source: AlarmSource,
) -> Result<AlarmSettingView, Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let admin = SettingsAdmin::server(&auth).await?;
    if server.host.read().await.is_none() {
        return Err(guarded_host_error(&server));
    }
    crate::alarm_gate::set_source(&app, &admin, source).await
}

/// The mirror's state and the alarm server's `status/detail`, as the
/// embedded core sees them.
#[tauri::command]
pub async fn server_alarm_status(
    mode: State<'_, AppMode>,
    server: State<'_, ServerHost>,
) -> Result<AlarmServerStatus, Guarded<ServerError>> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let host = server.host.read().await;
    let host = host.as_ref().ok_or_else(|| guarded_host_error(&server))?;
    host.alarm_status().await.map_err(Guarded::Inner)
}
