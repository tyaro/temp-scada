use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use tokio::sync::{broadcast, watch};

use crate::api::{ServerEvent, ServerPhase, ServerState, StateChange, StatusResponse};
use crate::client::InProcessClient;
use crate::error::ServerError;
use crate::exclusive::ProfileLock;
use crate::ids::{InstanceId, ServiceId, TerminalId};
use crate::profile::ServerProfile;
use crate::terminals::{EnrollmentCode, RegisterRequest, RegisterResponse, Registry, TerminalInfo};

/// Changes kept for slow subscribers before they lag (and resnapshot).
pub const DEFAULT_EVENT_CAPACITY: usize = 256;

/// How to start a core.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// The profile directory, chosen by the caller (the product uses
    /// [`crate::default_profile_dir`]).
    pub profile_dir: PathBuf,
    /// Changes buffered per subscriber; at least 1.
    pub event_capacity: usize,
}

impl ServerConfig {
    pub fn new(profile_dir: impl Into<PathBuf>) -> Self {
        Self {
            profile_dir: profile_dir.into(),
            event_capacity: DEFAULT_EVENT_CAPACITY,
        }
    }
}

/// The running core. Dropping it stops it, like [`ServerCore::stop`].
#[derive(Debug)]
pub struct ServerCore {
    shared: Arc<Shared>,
    // Released after `shared` is marked stopped (see `stop`).
    lock: Option<ProfileLock>,
}

#[derive(Debug)]
pub(crate) struct Shared {
    profile: ServerProfile,
    instance_id: InstanceId,
    started: Instant,
    live: Mutex<Option<Live>>,
    terminals: Mutex<Registry>,
    listen: Mutex<Vec<String>>,
    // Set before `live` is cleared; subscriptions check it so that a stop
    // also discards the events they have not read yet.
    stopped: Arc<AtomicBool>,
}

#[derive(Debug)]
struct Live {
    seq: u64,
    state: ServerState,
    sender: broadcast::Sender<ServerEvent>,
}

impl ServerCore {
    /// Starts a core: takes the profile's exclusion first, then opens the
    /// profile, then creates this run's `instanceId` (design §3-10, §3-11).
    pub fn start(config: ServerConfig) -> Result<Self, ServerError> {
        let lock = ProfileLock::acquire(&config.profile_dir)?;
        let profile = ServerProfile::open(&config.profile_dir)?;
        let terminals = Registry::open(profile.dir())?;
        let (sender, _) = broadcast::channel(config.event_capacity.max(1));
        let shared = Arc::new(Shared {
            profile,
            instance_id: InstanceId::generate(),
            started: Instant::now(),
            live: Mutex::new(Some(Live {
                seq: 0,
                state: ServerState::default(),
                sender,
            })),
            terminals: Mutex::new(terminals),
            listen: Mutex::new(Vec::new()),
            stopped: Arc::new(AtomicBool::new(false)),
        });
        Ok(Self {
            shared,
            lock: Some(lock),
        })
    }

    pub fn profile(&self) -> &ServerProfile {
        &self.shared.profile
    }

    pub fn service_id(&self) -> ServiceId {
        self.shared.profile.service_id()
    }

    pub fn instance_id(&self) -> InstanceId {
        self.shared.instance_id
    }

    pub fn status(&self) -> Result<StatusResponse, ServerError> {
        self.shared.status()
    }

    pub fn subscribe(&self) -> Result<Subscription, ServerError> {
        self.shared.subscribe()
    }

    /// Replaces the generic notice and publishes the change. Returns its
    /// `seq`.
    pub fn post_notice(&self, text: Option<String>) -> Result<u64, ServerError> {
        self.shared.change(StateChange::Notice { text })
    }

    /// Issues a one-time enrollment code for a shared terminal (design
    /// §3-6). The previous code stops working. An operation of the server's
    /// terminal: it is not offered over HTTP.
    pub fn issue_enrollment_code(&self) -> Result<EnrollmentCode, ServerError> {
        self.shared.open_terminals()?.issue_code(Instant::now())
    }

    /// The registered terminals, revoked ones included, with the number of
    /// subscriptions each has open. An operation of the server's terminal.
    pub fn terminals(&self) -> Result<Vec<TerminalInfo>, ServerError> {
        Ok(self.shared.open_terminals()?.list())
    }

    /// Revokes a terminal: its key is refused from now on and its open
    /// subscriptions end with `unknown_terminal`. An operation of the
    /// server's terminal.
    pub fn revoke_terminal(&self, id: TerminalId) -> Result<(), ServerError> {
        self.shared.open_terminals()?.revoke(id)
    }

    /// Changes with every registration, revocation and subscription opened
    /// or closed, so the server terminal's view can read the list again
    /// (S9b-3b2). It carries no data: read [`Self::terminals`].
    pub fn terminal_changes(&self) -> watch::Receiver<u64> {
        self.shared.lock_terminals().changes()
    }

    /// Records where the host listens, for `status.listen`.
    pub fn set_listen(&self, urls: Vec<String>) {
        *self.shared.listen.lock().unwrap_or_else(|e| e.into_inner()) = urls;
    }

    pub(crate) fn shared(&self) -> Arc<Shared> {
        Arc::clone(&self.shared)
    }

    /// A client for terminals embedded in this process.
    pub fn client(&self) -> InProcessClient {
        InProcessClient::new(Arc::clone(&self.shared))
    }

    /// Stops the core: clients get `server_stopped`, subscriptions end, and
    /// the profile is released for the next start.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.shared.stopped.store(true, Ordering::SeqCst);
        self.shared.lock_live().take();
        // Waits for a registry update in progress to be stored, and refuses
        // later ones, before the profile is released for the next start
        // (#485 owner).
        self.shared.lock_terminals().close();
        self.lock.take();
    }
}

impl Drop for ServerCore {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl Shared {
    fn lock_live(&self) -> MutexGuard<'_, Option<Live>> {
        // The state stays consistent under a poisoned lock: every update is a
        // single assignment after the fallible work.
        self.live.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn lock_terminals(&self) -> MutexGuard<'_, Registry> {
        // Every registry update restores its previous value when storing fails.
        self.terminals.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The registry, unless the core has stopped. The check and the update
    /// are under the same lock as the stop's close, so no update is stored
    /// after the profile's exclusion is released.
    fn open_terminals(&self) -> Result<MutexGuard<'_, Registry>, ServerError> {
        let registry = self.lock_terminals();
        if registry.is_closed() {
            return Err(ServerError::stopped());
        }
        Ok(registry)
    }

    pub(crate) fn register(
        &self,
        request: &RegisterRequest,
    ) -> Result<RegisterResponse, ServerError> {
        self.open_terminals()?.register(request, Instant::now())
    }

    pub(crate) fn authenticate(&self, key: &str) -> Result<TerminalId, ServerError> {
        self.open_terminals()?.authenticate(key)
    }

    pub(crate) fn is_active_terminal(&self, id: TerminalId) -> bool {
        self.lock_terminals().is_active(id)
    }

    pub(crate) fn connect_terminal(&self, id: TerminalId) {
        self.lock_terminals().connect(id);
    }

    pub(crate) fn disconnect_terminal(&self, id: TerminalId) {
        self.lock_terminals().disconnect(id);
    }

    pub(crate) fn revocations(&self) -> watch::Receiver<u64> {
        self.lock_terminals().revocations()
    }

    pub(crate) fn status(&self) -> Result<StatusResponse, ServerError> {
        if self.lock_live().is_none() {
            return Err(ServerError::stopped());
        }
        Ok(StatusResponse {
            service_id: self.profile.service_id(),
            instance_id: self.instance_id,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            uptime_ms: u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX),
            phase: ServerPhase::Commissioning,
            listen: self
                .listen
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
        })
    }

    /// The snapshot and the receiver are taken under the same lock as
    /// `change`, so no change falls between them.
    pub(crate) fn subscribe(&self) -> Result<Subscription, ServerError> {
        let live = self.lock_live();
        let live = live.as_ref().ok_or_else(ServerError::stopped)?;
        Ok(Subscription {
            snapshot: Some(ServerEvent::Snapshot {
                instance_id: self.instance_id,
                seq: live.seq,
                state: live.state.clone(),
            }),
            receiver: live.sender.subscribe(),
            stopped: Arc::clone(&self.stopped),
        })
    }

    fn change(&self, change: StateChange) -> Result<u64, ServerError> {
        let mut live = self.lock_live();
        let live = live.as_mut().ok_or_else(ServerError::stopped)?;
        live.seq += 1;
        live.state.apply(&change);
        // No subscriber is not an error.
        let _ = live.sender.send(ServerEvent::Change {
            instance_id: self.instance_id,
            seq: live.seq,
            change,
        });
        Ok(live.seq)
    }
}

/// A subscription: the snapshot first, then the changes in `seq` order.
///
/// Once the core stops, the subscription ends at once: the snapshot or
/// changes it has not read yet are discarded, not delivered (an HTTP
/// subscription loses them the same way when the connection closes).
///
/// A subscriber that falls more than the configured capacity behind skips
/// the changes it lost; the gap shows as a jump in `seq`, and
/// [`crate::SubscriptionCursor`] asks for a new snapshot.
#[derive(Debug)]
pub struct Subscription {
    snapshot: Option<ServerEvent>,
    receiver: broadcast::Receiver<ServerEvent>,
    stopped: Arc<AtomicBool>,
}

impl Subscription {
    /// The next event, or `None` once the core has stopped, even if events
    /// were left unread.
    pub async fn next(&mut self) -> Option<ServerEvent> {
        if self.stopped.load(Ordering::SeqCst) {
            return None;
        }
        if let Some(snapshot) = self.snapshot.take() {
            return Some(snapshot);
        }
        loop {
            match self.receiver.recv().await {
                Ok(_) if self.stopped.load(Ordering::SeqCst) => return None,
                Ok(event) => return Some(event),
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    }
}
