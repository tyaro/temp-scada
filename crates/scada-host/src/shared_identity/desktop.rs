//! A native-only login lease. Never expose the bearer to the desktop IPC.
use super::*;
use crate::auth::{UserIdentity, EQUIPMENT_OPERATE};
use scada_runtime::recording_registry::RecordingPrincipal;
use scada_server::{
    ack_access::desktop::{Handle, Identity},
    DisplayLocale, HttpClient, TerminalClient,
};

#[derive(Clone)]
pub struct SharedSession {
    login: Arc<Lease>,
    binding: [u8; 32],
    issuer: String,
    pub(crate) identity: UserIdentity,
    pub(crate) operate: bool,
    pub(crate) alarm_ack: bool,
}
impl std::fmt::Debug for SharedSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedSession").finish_non_exhaustive()
    }
}
impl PartialEq for SharedSession {
    fn eq(&self, other: &Self) -> bool {
        self.same_login(other)
            && self.identity == other.identity
            && self.operate == other.operate
            && self.alarm_ack == other.alarm_ack
    }
}
impl SharedSession {
    pub(crate) fn same_login(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.login, &other.login) && self.binding == other.binding
    }
    pub(crate) fn principal(&self) -> RecordingPrincipal {
        RecordingPrincipal::shared_account(self.binding)
    }
    /// The user of a tag operation: the same binding as the owner of records.
    pub(crate) fn tag_user(&self) -> scada_server::TagUser {
        scada_server::TagUser::verified(self.identity.username.clone(), &self.binding)
    }
}
pub(crate) enum Provider {
    Embedded(Arc<Participant>),
    Remote(Box<HttpClient>),
}
enum Lease {
    Embedded(Arc<Session>),
    Remote {
        client: Box<HttpClient>,
        handle: Handle,
        ended: std::sync::atomic::AtomicBool,
    },
}
impl Lease {
    async fn identity(&self) -> Option<Identity> {
        match self {
            Self::Embedded(session) => session.desktop_identity().await,
            Self::Remote { client, handle, .. } => client.desktop_check(handle).await.ok(),
        }
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        if let Self::Remote {
            client,
            handle,
            ended,
        } = self
        {
            if *ended.get_mut() {
                return;
            }
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                let (client, handle) = (client.clone(), handle.clone());
                runtime.spawn(async move {
                    let _ = client.desktop_logout(&handle).await;
                });
            }
        }
    }
}
impl Provider {
    pub(crate) async fn desktop_login(
        &self,
        username: &str,
        password: &str,
    ) -> Option<SharedSession> {
        let lease = match self {
            Self::Embedded(provider) => {
                Lease::Embedded(provider.sign_in(username, password).await.ok()?)
            }
            Self::Remote(client) => Lease::Remote {
                client: client.clone(),
                ended: std::sync::atomic::AtomicBool::new(false),
                handle: client.desktop_login(username, password).await.ok()?,
            },
        };
        SharedSession::verified(Arc::new(lease)).await
    }
}
impl SharedSession {
    /// End the remote grant even when an in-flight operation still owns a clone.
    pub(crate) async fn logout(&self) {
        if let Lease::Remote {
            client,
            handle,
            ended,
        } = &*self.login
        {
            if client.desktop_logout(handle).await.is_ok() {
                ended.store(true, std::sync::atomic::Ordering::Release)
            }
        }
    }
    /// The person's own language, from the server that verified this login.
    pub(crate) async fn language(
        &self,
        server: Result<TerminalClient, ServerError>,
        change: Option<Option<DisplayLocale>>,
    ) -> Result<Option<DisplayLocale>, ServerError> {
        match &*self.login {
            Lease::Remote { client, handle, .. } => client.desktop_language(handle, change).await,
            Lease::Embedded(_) => {
                let (TerminalClient::Embedded(core), Some(sub)) =
                    (server?, &self.identity.account_uid)
                else {
                    return Err(invalid());
                };
                core.person_locale(&self.issuer, sub, change)
            }
        }
    }
    pub(crate) fn embedded_account(&self) -> Option<Arc<dyn Account>> {
        match &*self.login {
            Lease::Embedded(session) => Some(session.clone()),
            _ => None,
        }
    }
    pub(crate) fn handle(&self) -> Option<Handle> {
        match &*self.login {
            Lease::Remote { handle, .. } => Some(handle.clone()),
            Lease::Embedded(_) => None,
        }
    }
    pub(crate) async fn refresh(&self) -> Option<Self> {
        Self::verified(self.login.clone())
            .await
            .filter(|s| s.same_login(self))
    }
    async fn verified(login: Arc<Lease>) -> Option<Self> {
        let identity = login.identity().await?;
        if identity.issuer.is_empty() || identity.issuer.contains('\0') || identity.sub.is_empty() {
            return None;
        }
        let binding = Sha256::new()
            .chain_update(identity.issuer.as_bytes())
            .chain_update([0])
            .chain_update(identity.sub.as_bytes())
            .finalize()
            .into();
        Some(Self {
            binding,
            issuer: identity.issuer,
            login,
            identity: UserIdentity {
                id: crate::auth::SHARED_SESSION_ID,
                account_uid: Some(identity.sub),
                username: identity.username,
                display_name: identity.display_name,
                role: identity.role.parse().ok()?,
                auth_epoch: 0,
            },
            operate: identity.operate,
            alarm_ack: identity.alarm_ack,
        })
    }
}
impl Session {
    pub(super) async fn desktop_identity(&self) -> Option<Identity> {
        let (session, permissions, link) = self
            .state
            .authenticate_external_with_link(&self.token)
            .await?
            .ok()??;
        link?;
        let identity = session.identity;
        Some(Identity {
            issuer: self.issuer.clone(),
            sub: identity.account_id?,
            username: identity.id,
            display_name: identity.name,
            alarm_ack: may_ack(
                &identity.role,
                permissions.has(&PermissionKey::parse(ACK).expect("fixed permission")),
            ),
            role: identity.role,
            operate: permissions
                .has(&PermissionKey::parse(EQUIPMENT_OPERATE).expect("fixed permission")),
        })
    }
}
