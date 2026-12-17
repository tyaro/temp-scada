//! The Admin who asked for a change of the Hub (#584) or of the server's
//! settings (docs/design/runtime/server-settings-permission.md): login-free
//! in development / initial setup, a logged-in Admin in operation.
//!
//! A command asks twice. [`SettingsAdmin::hub`] / [`SettingsAdmin::server`]
//! come first, before any wait; [`SettingsAdmin::run`] / [`SettingsAdmin::hold`]
//! ask again after the waits for the command's own locks and keep the auth's
//! transition lock until the change is done, so a logout, a demotion or the
//! move to operation is never between the check and the change. The second
//! check is for the session of the first: another Admin there by then changes
//! nothing (`auth_changed`).
//!
//! The lock order: the alarm operation, the server's host
//! (`ServerHost::host`), then the auth's transition lock. Nothing run under it
//! takes the other two, nor waits for the alarm server or another server.

use crate::app_mode::Guarded;
use crate::auth::AuthState;
use crate::operation::settings_refusal;
use scada_host::desktop_auth::SettingsPermit;
use scada_server::ServerError;
use std::future::Future;

pub(crate) struct SettingsAdmin<'a> {
    auth: &'a AuthState,
    permit: SettingsPermit,
}

impl<'a> SettingsAdmin<'a> {
    /// The Admin who asks for a Hub change.
    pub(crate) async fn hub(auth: &'a AuthState) -> Result<Self, String> {
        let permit = auth
            .get()
            .map_err(crate::alarm::refusal)?
            .authorize_hub_change()
            .await
            .map_err(settings_refusal)?;
        Ok(Self { auth, permit })
    }

    /// The Admin who asks for a change of the server's settings.
    pub(crate) async fn server(auth: &'a AuthState) -> Result<Self, Guarded<ServerError>> {
        let permit = auth
            .get()
            .map_err(|error| Guarded::Auth(crate::alarm::refusal(error)))?
            .authorize_server_settings()
            .await
            .map_err(|refused| Guarded::Auth(settings_refusal(refused)))?;
        Ok(Self { auth, permit })
    }

    /// The permit alone, for a change that outlives this borrow of the auth.
    pub(crate) fn into_permit(self) -> SettingsPermit {
        self.permit
    }

    /// The same text for the same session and phase of one run of the host.
    pub(crate) fn stamp(&self) -> String {
        self.permit.stamp()
    }

    /// The Admin's username; `None` when no login was needed.
    pub(crate) fn username(&self) -> Option<&str> {
        self.permit.username()
    }

    /// Run the Hub change `change` while that Admin's session is still the
    /// current one.
    pub(crate) async fn run<T, F, Fut>(&self, change: F) -> Result<T, String>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<T, String>>,
    {
        self.permitted(change).await?
    }

    /// [`Self::run`] for a change of the server's settings. `change` is not
    /// started when it is refused.
    pub(crate) async fn hold<T>(
        &self,
        change: impl Future<Output = Result<T, ServerError>>,
    ) -> Result<T, Guarded<ServerError>> {
        self.permitted(|| change)
            .await
            .map_err(Guarded::Auth)?
            .map_err(Guarded::Inner)
    }

    async fn permitted<F, Fut>(&self, change: F) -> Result<Fut::Output, String>
    where
        F: FnOnce() -> Fut,
        Fut: Future,
    {
        self.auth
            .get()
            .map_err(crate::alarm::refusal)?
            .with_permitted_change(&self.permit, change)
            .await
            .map_err(settings_refusal)
    }
}
