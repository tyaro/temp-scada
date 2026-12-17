//! Who may change this terminal's own connection: its server's address and
//! its registration (docs/design/runtime/server-settings-permission.md §4).
//!
//! The same Admin as the other settings ([`SettingsAdmin::server`]), with one
//! exception. In operation a shared terminal logs in through its server, so
//! a broken connection would lock everyone out of mending it. Then, and only
//! then, an Admin of this terminal's own auth DB may, whose name and
//! password come with the command. It opens no session and is good for one
//! save, or for one pairing from its request to its registration.
//!
//! Whether the connection is broken is asked of the server at that moment
//! ([`Connection::broken`]), never taken from the window or an earlier
//! answer. A pairing takes a while, so it is asked again before the
//! confirmation is sent and before the registration is stored: once the
//! connection is back, an Admin logs in as usual.
use crate::app_mode::Guarded;
use crate::auth::AuthState;
use crate::operation::settings_refusal;
use crate::server::ServerHost;
use crate::settings_admin::SettingsAdmin;
use scada_host::desktop_auth::{DesktopAuth, LocalAdminPermit, LocalAdminRefusal, SettingsPermit};
use scada_server::{
    ConnectionMode, EmbeddedHost, ErrorCode, HttpClient, PairingPermit, PairingStorage,
    PermitFuture, ServerError,
};
use serde::Deserialize;
use std::future::Future;
use std::sync::Arc;
use tokio::sync::RwLock;

/// The server answers with this terminal's registration: log in as usual.
const ANSWERS: &str = "recovery_server_answers";
/// It is not certain that the connection is what is broken.
const UNCLEAR: &str = "recovery_unclear";
/// This terminal runs the server itself: no exception.
const NOT_SHARED: &str = "recovery_not_shared";
/// The name or the password is wrong, or the account is not an Admin.
const CREDENTIALS: &str = "recovery_credentials";

/// The name and password of a local Admin. No `Debug`: it is never printed.
#[derive(Deserialize)]
pub struct Recovery {
    username: String,
    password: String,
}

enum Permit {
    Session(SettingsPermit),
    /// Good only while the connection it was confirmed for stays broken.
    Local(LocalAdminPermit, Connection),
}

/// The one who asked for a change of the connection.
pub(crate) struct ConnectionAdmin {
    auth: Arc<DesktopAuth>,
    permit: Permit,
}

impl ConnectionAdmin {
    /// The logged-in Admin (anyone before operation); otherwise, when
    /// `recovery` came with the command and the connection is broken, the
    /// local Admin it names.
    pub(crate) async fn ask(
        auth: &AuthState,
        server: &ServerHost,
        recovery: Option<Recovery>,
    ) -> Result<Self, Guarded<ServerError>> {
        let refused = match SettingsAdmin::server(auth).await {
            Ok(admin) => {
                return Self::with(auth, Permit::Session(admin.into_permit()));
            }
            Err(refused) => refused,
        };
        let Some(recovery) = recovery else {
            return Err(refused);
        };
        let refused = |reason: &str| Guarded::Auth(reason.to_owned());
        let connection = server.connection().ok_or_else(|| refused(UNCLEAR))?;
        connection.broken().await.map_err(refused)?;
        let desktop = auth
            .get()
            .map_err(|error| Guarded::Auth(crate::alarm::refusal(error)))?;
        let permit = desktop
            .confirm_local_admin(&recovery.username, &recovery.password)
            .await
            .map_err(|refused| {
                Guarded::Auth(match refused {
                    // Before operation the login-free Admin was asked above.
                    LocalAdminRefusal::Phase => "auth_phase_unavailable".to_owned(),
                    LocalAdminRefusal::Credentials => CREDENTIALS.to_owned(),
                    LocalAdminRefusal::Auth(error) => crate::alarm::refusal(error),
                })
            })?;
        Self::with(auth, Permit::Local(permit, connection))
    }

    fn with(auth: &AuthState, permit: Permit) -> Result<Self, Guarded<ServerError>> {
        let auth = auth
            .shared()
            .map_err(|error| Guarded::Auth(crate::alarm::refusal(error)))?;
        Ok(Self { auth, permit })
    }

    /// Run `change` under the auth's transition lock while the one who asked
    /// still may; not started when refused. `change` asks no server.
    pub(crate) async fn hold<T>(
        &self,
        change: impl Future<Output = Result<T, ServerError>>,
    ) -> Result<T, Guarded<ServerError>> {
        self.permitted(change)
            .await
            .map_err(Guarded::Auth)?
            .map_err(Guarded::Inner)
    }

    async fn permitted<F: Future>(&self, change: F) -> Result<F::Output, String> {
        match &self.permit {
            Permit::Session(permit) => self.auth.with_permitted_change(permit, || change).await,
            Permit::Local(permit, _) => self.auth.with_local_admin_change(permit, || change).await,
        }
        .map_err(settings_refusal)
    }
}

impl ConnectionAdmin {
    /// The reason of the exception, asked again; an Admin's session needs
    /// none. Before the transition lock, as it waits for servers.
    async fn still_broken(&self) -> Result<(), String> {
        match &self.permit {
            Permit::Session(_) => Ok(()),
            Permit::Local(_, connection) => connection.broken().await.map_err(str::to_owned),
        }
    }
}

impl PairingPermit for ConnectionAdmin {
    fn check(&self) -> PermitFuture<'_, Result<(), String>> {
        Box::pin(async {
            self.still_broken().await?;
            self.permitted(async {}).await
        })
    }

    fn store<'a>(
        &'a self,
        store: PermitFuture<'a, Result<(), ServerError>>,
    ) -> PermitFuture<'a, Result<(), ServerError>> {
        Box::pin(async move {
            let refused = |reason| ServerError::new(ErrorCode::PairingNotPermitted, reason);
            self.still_broken().await.map_err(refused)?;
            self.permitted(store).await.map_err(refused)?
        })
    }
}

/// This terminal's connection, to ask at any time whether it is broken. Kept
/// with a local Admin's pairing, so it borrows nothing of the host.
pub(crate) struct Connection {
    host: Arc<RwLock<Option<EmbeddedHost>>>,
    storage: PairingStorage,
}

impl Connection {
    pub(crate) fn new(host: Arc<RwLock<Option<EmbeddedHost>>>, storage: PairingStorage) -> Self {
        Self { host, storage }
    }

    /// Whether this shared terminal's registration cannot reach a login now
    /// (the table of §4). Both the stored registration and the one this run
    /// uses are asked: they differ after a change that waits for the next
    /// start, and either one that answers leaves a way to log in.
    ///
    /// It waits for servers: never under the auth's transition lock.
    async fn broken(&self) -> Result<(), &'static str> {
        let (running, shared) = {
            let host = self.host.read().await;
            let host = host.as_ref();
            if host.and_then(EmbeddedHost::core).is_some() {
                return Err(NOT_SHARED);
            }
            (
                host.and_then(EmbeddedHost::registered_client),
                host.and_then(EmbeddedHost::mode) == Some(ConnectionMode::Shared),
            )
        };
        let stored = self.storage.registered_client().await;
        let (stored, running) = tokio::join!(
            async {
                match stored {
                    Ok(Some(client)) => Some(asked(&client).await),
                    // A local setting names no server to ask.
                    Ok(None) => None,
                    Err(error) => Some(judged(Err(error))),
                }
            },
            async {
                match running {
                    Some(client) => Some(asked(&client).await),
                    None => None,
                }
            }
        );
        match (stored, running) {
            (Some(Err(ANSWERS)), _) | (_, Some(Err(ANSWERS))) => Err(ANSWERS),
            (Some(Err(reason)), _) | (_, Some(Err(reason))) => Err(reason),
            (Some(Ok(())), _) | (_, Some(Ok(()))) => Ok(()),
            // Launched as a shared terminal without a key, then set to local.
            (None, None) if shared => Ok(()),
            (None, None) => Err(NOT_SHARED),
        }
    }
}

async fn asked(client: &HttpClient) -> Result<(), &'static str> {
    judged(client.desktop_enabled().await)
}

/// One row of the table: `Ok` when the exception applies.
fn judged(answer: Result<bool, ServerError>) -> Result<(), &'static str> {
    match answer {
        // Enabled or not, this terminal's registration is accepted.
        Ok(_) => Err(ANSWERS),
        Err(error) => match error.code {
            ErrorCode::Unreachable
            | ErrorCode::CertificateMismatch
            | ErrorCode::WrongService
            | ErrorCode::UnknownTerminal
            | ErrorCode::NotRegistered
            | ErrorCode::SettingCorrupt
            | ErrorCode::SettingMissing => Ok(()),
            _ => Err(UNCLEAR),
        },
    }
}

#[cfg(test)]
#[path = "connection_admin_tests.rs"]
mod tests;
