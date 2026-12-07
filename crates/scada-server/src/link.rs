//! The shared terminal's link to its server (S9b-3b, design §3-6, §3-9).
//!
//! The terminal's registration (terminal id and key) is kept per
//! `serviceId` in a [`TerminalKeyStore`] (the product's is the Windows
//! credential store, like the Hub's keys). With a registration, the link
//! keeps a subscription open and reconnects after a lost connection. When
//! subscribing is refused with `unknown_terminal` (HTTP 401), the revocation
//! is confirmed: the link stops reconnecting with that key and the terminal
//! asks for a new registration (#485 owner).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::api::ServerEvent;
use crate::client::{EventStream, ServerClient};
use crate::cursor::{CursorStep, SubscriptionCursor};
use crate::error::{ErrorCode, ServerError};
use crate::http_client::HttpClient;
use crate::ids::{ServiceId, TerminalId};
use crate::launch::SharedTarget;
use crate::terminals::{EnrollmentCode, TerminalKey};

/// The first wait before reconnecting; it doubles up to [`MAX_RETRY_DELAY`].
pub const FIRST_RETRY_DELAY: Duration = Duration::from_secs(1);
pub const MAX_RETRY_DELAY: Duration = Duration::from_secs(30);
/// The wait before subscribing again after a subscription ended, so a server
/// that ends every subscription at once is not hammered.
const RESUBSCRIBE_DELAY: Duration = Duration::from_millis(500);

/// The keyring service of the terminal registrations.
pub const TERMINAL_KEY_SERVICE: &str = "temp-scada-server-terminal";

/// A shared terminal's registration with one server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoredRegistration {
    pub terminal_id: TerminalId,
    pub terminal_key: TerminalKey,
}

/// Where the registrations are kept, one per `serviceId`.
pub trait TerminalKeyStore: Send + Sync + std::fmt::Debug {
    fn get(&self, service: ServiceId) -> Result<Option<StoredRegistration>, ServerError>;
    fn set(&self, service: ServiceId, registration: &StoredRegistration)
        -> Result<(), ServerError>;
}

/// A store in memory, for tests and terminals without a credential store.
#[derive(Debug, Default)]
pub struct MemoryKeyStore(Mutex<Vec<(ServiceId, StoredRegistration)>>);

impl TerminalKeyStore for MemoryKeyStore {
    fn get(&self, service: ServiceId) -> Result<Option<StoredRegistration>, ServerError> {
        let entries = self.0.lock().unwrap_or_else(|e| e.into_inner());
        Ok(entries
            .iter()
            .find(|(s, _)| *s == service)
            .map(|(_, r)| r.clone()))
    }

    fn set(
        &self,
        service: ServiceId,
        registration: &StoredRegistration,
    ) -> Result<(), ServerError> {
        let mut entries = self.0.lock().unwrap_or_else(|e| e.into_inner());
        entries.retain(|(s, _)| *s != service);
        entries.push((service, registration.clone()));
        Ok(())
    }
}

/// The Windows credential store (service [`TERMINAL_KEY_SERVICE`], account
/// = the `serviceId`). Refuses every call on other platforms.
#[derive(Debug, Default)]
pub struct WindowsTerminalKeys;

#[cfg(windows)]
impl WindowsTerminalKeys {
    fn entry(service: ServiceId) -> Result<keyring::Entry, ServerError> {
        keyring::Entry::new(TERMINAL_KEY_SERVICE, &service.to_string()).map_err(key_store)
    }
}

#[cfg(windows)]
impl TerminalKeyStore for WindowsTerminalKeys {
    fn get(&self, service: ServiceId) -> Result<Option<StoredRegistration>, ServerError> {
        match Self::entry(service)?.get_password() {
            Ok(text) => serde_json::from_str(&text).map(Some).map_err(|e| {
                ServerError::new(
                    ErrorCode::SettingCorrupt,
                    format!("the stored terminal registration cannot be read: {e}"),
                )
            }),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(key_store(e)),
        }
    }

    fn set(
        &self,
        service: ServiceId,
        registration: &StoredRegistration,
    ) -> Result<(), ServerError> {
        let text = serde_json::to_string(registration).map_err(key_store)?;
        Self::entry(service)?.set_password(&text).map_err(key_store)
    }
}

#[cfg(not(windows))]
impl TerminalKeyStore for WindowsTerminalKeys {
    fn get(&self, _: ServiceId) -> Result<Option<StoredRegistration>, ServerError> {
        Err(key_store("no credential store on this platform"))
    }

    fn set(&self, _: ServiceId, _: &StoredRegistration) -> Result<(), ServerError> {
        Err(key_store("no credential store on this platform"))
    }
}

fn key_store(e: impl std::fmt::Display) -> ServerError {
    ServerError::new(
        ErrorCode::StorageFailed,
        format!("the credential store refused: {e}"),
    )
}

/// Where the link stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkState {
    /// No registration for this server yet.
    NotRegistered,
    /// Subscribing (first time or again after the connection ended).
    Connecting,
    /// The subscription is open.
    Connected,
    /// The last attempt failed; another follows after a wait.
    Retrying(ServerError),
    /// Subscribing was refused with `unknown_terminal`: the key was revoked
    /// (or the server lost it). Not retried; register again.
    Revoked,
    /// The registration could not be read; not retried.
    Failed(ServerError),
}

/// The link of a shared terminal.
#[derive(Debug)]
pub(crate) struct SharedLink {
    target: SharedTarget,
    client: HttpClient,
    registration: Option<TerminalId>,
    /// The client with the registration's key, for requests beside the
    /// subscription (#315 T1b2).
    keyed: Option<HttpClient>,
    state: watch::Sender<LinkState>,
    /// Bumped on every snapshot and tag change the subscription reads
    /// (#315 T3a).
    tags: watch::Sender<u64>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl SharedLink {
    /// Reads the registration and, if there is one, starts the subscription.
    /// Must run inside a Tokio runtime.
    pub(crate) fn start(
        target: SharedTarget,
        keys: &dyn TerminalKeyStore,
    ) -> Result<Self, ServerError> {
        let client = HttpClient::new(&target)?;
        let (state, _) = watch::channel(LinkState::NotRegistered);
        let mut link = Self {
            target,
            client,
            registration: None,
            keyed: None,
            state,
            tags: watch::channel(0).0,
            task: Mutex::new(None),
        };
        match keys.get(link.target.service_id) {
            Ok(Some(registration)) => link.run(registration),
            Ok(None) => {}
            Err(error) => {
                link.state.send_replace(LinkState::Failed(error));
            }
        }
        Ok(link)
    }

    pub(crate) fn target(&self) -> &SharedTarget {
        &self.target
    }

    pub(crate) fn registration(&self) -> Option<TerminalId> {
        self.registration
    }

    pub(crate) fn state(&self) -> LinkState {
        self.state.borrow().clone()
    }

    pub(crate) fn watch(&self) -> watch::Receiver<LinkState> {
        self.state.subscribe()
    }

    /// The client with this terminal's key: `not_registered` without a
    /// registration, `unknown_terminal` once the key was confirmed revoked
    /// (nothing is sent with it any more), `invalid_setting` when the link
    /// could not start.
    /// Changes with every snapshot and tag change the subscription reads
    /// (#315 T3a). It carries no data: read the tags with the keyed client.
    pub(crate) fn tag_changes(&self) -> watch::Receiver<u64> {
        self.tags.subscribe()
    }

    pub(crate) fn keyed_client(&self) -> Result<HttpClient, ServerError> {
        match self.state() {
            LinkState::Revoked => return Err(crate::terminals::unknown_terminal()),
            LinkState::Failed(error) => return Err(error),
            _ => {}
        }
        self.keyed.clone().ok_or_else(|| {
            ServerError::new(
                ErrorCode::NotRegistered,
                "this terminal is not registered with its server",
            )
        })
    }

    /// The server's status, with this terminal's key once registered: the
    /// LAN's status asks for it, loopback's needs none (S9b-4b1).
    pub(crate) async fn server_status(&self) -> Result<crate::StatusResponse, ServerError> {
        self.keyed.as_ref().unwrap_or(&self.client).status().await
    }

    /// Registers with a one-time code, keeps the registration, and
    /// subscribes with the new key. Only a terminal without a registration
    /// or with a revoked one registers: replacing a key the server still
    /// accepts would leave a second record of the same terminal on the server
    /// (`already_registered`, #487 owner).
    pub(crate) async fn register(
        &mut self,
        keys: &dyn TerminalKeyStore,
        code: &EnrollmentCode,
        name: &str,
    ) -> Result<TerminalId, ServerError> {
        if let Some(id) = self.registration {
            if self.state() != LinkState::Revoked {
                return Err(ServerError::new(
                    ErrorCode::AlreadyRegistered,
                    format!("this terminal is registered as {id}; revoke it on the server first"),
                )
                .with_terminal(id));
            }
        }
        let response = self.client.register(code, name).await?;
        let registration = StoredRegistration {
            terminal_id: response.terminal_id,
            terminal_key: response.terminal_key,
        };
        keys.set(self.target.service_id, &registration)
            .map_err(|e| {
                ServerError::new(
                    e.code,
                    format!(
                        "registered as {} but the key could not be kept ({}); revoke it on the server and register again",
                        registration.terminal_id, e.message
                    ),
                )
                .with_terminal(registration.terminal_id)
            })?;
        self.run(registration);
        Ok(response.terminal_id)
    }

    /// Ends the subscription (at exit).
    pub(crate) fn stop(&self) {
        if let Some(task) = self.lock_task().take() {
            task.abort();
        }
    }

    fn run(&mut self, registration: StoredRegistration) {
        self.stop();
        self.registration = Some(registration.terminal_id);
        let client = self.client.clone().with_key(registration.terminal_key);
        self.keyed = Some(client.clone());
        let state = self.state.clone();
        state.send_replace(LinkState::Connecting);
        let tags = self.tags.clone();
        *self.lock_task() = Some(tokio::spawn(keep_subscribed(client, state, tags)));
    }

    fn lock_task(&self) -> std::sync::MutexGuard<'_, Option<JoinHandle<()>>> {
        self.task.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for SharedLink {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Subscribes, reads until the subscription ends, and subscribes again.
/// Stops only when subscribing is refused with `unknown_terminal` (or the
/// URL is not usable).
async fn keep_subscribed(
    client: HttpClient,
    state: watch::Sender<LinkState>,
    tags: watch::Sender<u64>,
) {
    let mut delay = FIRST_RETRY_DELAY;
    loop {
        match client.subscribe().await {
            Ok(mut events) => {
                state.send_replace(LinkState::Connected);
                delay = FIRST_RETRY_DELAY;
                let end = read_until_end(&mut events, &tags).await;
                // A close 4401 is the revocation itself: stop at once. An
                // end without it is confirmed by the next subscribe (401)
                // (#485 contract, #486 owner).
                if matches!(&end, Err(e) if e.code == ErrorCode::UnknownTerminal) {
                    state.send_replace(LinkState::Revoked);
                    return;
                }
                state.send_replace(LinkState::Connecting);
                tokio::time::sleep(RESUBSCRIBE_DELAY).await;
            }
            Err(error) if error.code == ErrorCode::UnknownTerminal => {
                state.send_replace(LinkState::Revoked);
                return;
            }
            Err(error) if error.code == ErrorCode::InvalidSetting => {
                state.send_replace(LinkState::Failed(error));
                return;
            }
            Err(error) => {
                state.send_replace(LinkState::Retrying(error));
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(MAX_RETRY_DELAY);
            }
        }
    }
}

/// Reads events until the subscription ends (`Ok(())` for a clean end or a
/// new snapshot asked by the cursor, the error otherwise). The mirrored
/// state is for display only and comes with the tag-out table (#315 T1).
/// Every snapshot and tag change bumps `tags` so the terminal's windows read
/// the tags again (#315 T3a).
async fn read_until_end<E: EventStream>(
    events: &mut E,
    tags: &watch::Sender<u64>,
) -> Result<(), ServerError> {
    let mut cursor = SubscriptionCursor::new();
    loop {
        match events.next_event().await? {
            None => return Ok(()),
            Some(event) => {
                if let CursorStep::Resnapshot(_) = cursor.accept(&event) {
                    return Ok(());
                }
                let about_tags = match &event {
                    ServerEvent::Snapshot { .. } => true,
                    ServerEvent::Change { change, .. } => change.is_tagout(),
                };
                if about_tags {
                    tags.send_modify(|n| *n = n.wrapping_add(1));
                }
            }
        }
    }
}

/// Shared ownership for a host that hands the store to the link.
pub type SharedKeys = Arc<dyn TerminalKeyStore>;
