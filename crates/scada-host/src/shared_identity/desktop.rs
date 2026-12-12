//! A native-only login lease. Never expose the bearer to the desktop IPC.
use super::*;
use crate::auth::{UserIdentity, EQUIPMENT_OPERATE};
use scada_runtime::recording_registry::RecordingPrincipal;

#[derive(Clone)]
pub struct SharedSession {
    login: Arc<Session>,
    binding: [u8; 32],
    pub(crate) identity: UserIdentity,
    pub(crate) operate: bool,
}
impl std::fmt::Debug for SharedSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedSession").finish_non_exhaustive()
    }
}
impl PartialEq for SharedSession {
    fn eq(&self, other: &Self) -> bool {
        self.same_login(other) && self.identity == other.identity && self.operate == other.operate
    }
}
impl SharedSession {
    pub(crate) fn same_login(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.login, &other.login) && self.binding == other.binding
    }
    pub(crate) fn principal(&self) -> RecordingPrincipal {
        RecordingPrincipal::shared_account(self.binding)
    }
}
impl Participant {
    pub(crate) async fn desktop_login(
        &self,
        username: &str,
        password: &str,
    ) -> Option<SharedSession> {
        let login = self.sign_in(username, password).await.ok()?;
        self.desktop_check(login).await
    }
    pub(crate) async fn refresh(&self, session: &SharedSession) -> Option<SharedSession> {
        self.desktop_check(session.login.clone())
            .await
            .filter(|s| s.same_login(session))
    }
    async fn desktop_check(&self, login: Arc<Session>) -> Option<SharedSession> {
        let (session, permissions, link) = login
            .state
            .authenticate_external_with_link(&login.token)
            .await?
            .ok()??;
        link?;
        let identity = session.identity;
        let sub = identity.account_id.filter(|s| !s.is_empty())?;
        let binding = Sha256::new()
            .chain_update(self.1.as_bytes())
            .chain_update([0])
            .chain_update(sub.as_bytes())
            .finalize()
            .into();
        Some(SharedSession {
            binding,
            login,
            identity: UserIdentity {
                // Never use this sentinel for a local DB lookup or audit row.
                id: crate::auth::SHARED_SESSION_ID,
                account_uid: Some(sub),
                username: identity.id,
                display_name: identity.name,
                role: identity.role.parse().ok()?,
                auth_epoch: 0,
            },
            operate: permissions
                .has(&PermissionKey::parse(EQUIPMENT_OPERATE).expect("fixed permission")),
        })
    }
}
