//! Operational logins are independent of alarm connections and anonymous ACK grants.
use super::*;
use crate::{AlarmPassword, Caller};
use serde::{Deserialize, Serialize};

pub(crate) const LOGIN: &str = "/api/v1/desktop/login";
pub(crate) const ACK: &str = "/api/v1/desktop/ack";
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Ack {
    pub request: AlarmAckRequest,
    pub actor: AckActor,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum AckActor {
    Account(Handle),
    Viewer,
}
pub(crate) const CHECK: &str = "/api/v1/desktop/check";
pub(crate) const LANGUAGE: &str = "/api/v1/desktop/language";
/// Names no person: the server takes the one of the terminal's login.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Language {
    pub handle: Handle,
    /// Absent: only read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<LanguageChange>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct LanguageChange {
    /// `None`: the person follows the terminal again.
    pub locale: Option<crate::DisplayLocale>,
}
pub(crate) const LOGOUT: &str = "/api/v1/desktop/logout";
pub(crate) const POLICY: &str = "/api/v1/desktop/policy";
pub(crate) const HEADER: &str = "x-scada-desktop";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Login {
    pub username: String,
    pub password: AlarmPassword,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(transparent)]
pub struct Handle(pub(crate) AlarmSessionToken);

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Identity {
    pub issuer: String,
    pub sub: String,
    pub username: String,
    pub display_name: String,
    pub role: String,
    pub operate: bool,
    /// Display hint only. The ACK session is independently revalidated.
    #[serde(default)]
    pub alarm_ack: bool,
}

impl Identity {
    pub(crate) fn validate(&self) -> Result<(), ServerError> {
        if !matches!(self.role.as_str(), "admin" | "editor" | "viewer") {
            return Err(permission_denied());
        }
        self.validate_person()
    }

    /// [`Self::validate`] without the role: the identity names a person,
    /// whatever role the person has now. A tag operation keeps that person
    /// on its refusal of a guest or an unknown role (design
    /// `tagout-operator-identity.md` §5).
    pub(crate) fn validate_person(&self) -> Result<(), ServerError> {
        if !label(&self.username)
            || self.issuer.is_empty()
            || self.issuer.contains('\0')
            || self.sub.is_empty()
        {
            return Err(permission_denied());
        }
        Ok(())
    }
}
pub(super) struct Grant {
    handle: Handle,
    account: Arc<dyn Account>,
    issuer: String,
    sub: String,
}
impl Access {
    pub(crate) async fn desktop_login(
        &self,
        shared: &Shared,
        id: TerminalId,
        input: Login,
    ) -> Result<Handle, ServerError> {
        let policy = self.policy.get().ok_or_else(permission_denied)?;
        shared.ack_terminal(id)?;
        if input.username.trim().is_empty() || input.password.0.is_empty() {
            return Err(permission_denied());
        }
        // Disconnect/revocation and later attempts cancel slow logins. Keep
        // the terminal registry -> attempts -> grants lock order.
        let attempt = Arc::new(());
        self.desktop_attempts
            .lock()
            .unwrap()
            .insert(id, attempt.clone());
        shared.ack_terminal(id)?;
        let account = policy
            .issuer
            .login(&input.username, &input.password.0)
            .await?;
        let current = account.desktop().await?;
        current.validate()?;
        let mut bytes = [0; 32];
        crate::terminals::random(&mut bytes)?;
        let handle = Handle(AlarmSessionToken::new(format!(
            "desktop_{}",
            crate::terminals::hex(&bytes)
        ))?);
        shared.ack_terminal(id)?;
        let attempts = self.desktop_attempts.lock().unwrap();
        if !attempts.get(&id).is_some_and(|a| Arc::ptr_eq(a, &attempt)) {
            return Err(session_expired());
        }
        self.desktops.lock().unwrap().insert(
            id,
            Arc::new(Grant {
                handle: handle.clone(),
                account,
                issuer: current.issuer,
                sub: current.sub,
            }),
        );
        Ok(handle)
    }
    pub(crate) fn desktop_logout(&self, id: TerminalId, handle: &Handle) {
        let mut grants = self.desktops.lock().unwrap();
        if grants.get(&id).is_some_and(|g| g.handle == *handle) {
            grants.remove(&id);
        }
    }
    pub(crate) async fn desktop_check(
        &self,
        shared: &Shared,
        id: TerminalId,
        handle: &Handle,
    ) -> Result<Identity, ServerError> {
        let identity = self.desktop_person(shared, id, handle).await?;
        identity.validate()?;
        Ok(identity)
    }

    /// The own display language of the person logged in on the terminal.
    pub(crate) async fn desktop_language(
        &self,
        shared: &Shared,
        id: TerminalId,
        input: Language,
    ) -> Result<Option<crate::DisplayLocale>, ServerError> {
        let person = self.desktop_check(shared, id, &input.handle).await?;
        let change = input.change.map(|c| c.locale);
        // Held through the save: a new login waits for it, so a save of the
        // ended login never lands on what the new one chose.
        let desktops = self.desktops.lock().unwrap();
        if !desktops.get(&id).is_some_and(|g| g.handle == input.handle) {
            return Err(session_expired());
        }
        shared.change_person_locale(&person.issuer, &person.sub, change)
    }

    /// [`Self::desktop_check`] without the role check: the proof matched
    /// the terminal's current login, whatever its role. The caller decides
    /// the role ([`crate::tagout_access::may_operate`]).
    pub(crate) async fn desktop_person(
        &self,
        shared: &Shared,
        id: TerminalId,
        handle: &Handle,
    ) -> Result<Identity, ServerError> {
        shared.ack_terminal(id)?;
        let grant = self
            .desktops
            .lock()
            .unwrap()
            .get(&id)
            .filter(|g| g.handle == *handle)
            .cloned()
            .ok_or_else(session_expired)?;
        let identity = grant.account.desktop().await?;
        identity.validate_person()?;
        shared.ack_terminal(id)?;
        if grant.sub != identity.sub
            || grant.issuer != identity.issuer
            || !self
                .desktops
                .lock()
                .unwrap()
                .get(&id)
                .is_some_and(|g| Arc::ptr_eq(g, &grant))
        {
            return Err(session_expired());
        }
        Ok(identity)
    }
    pub(crate) async fn desktop_ack(
        &self,
        shared: &Shared,
        id: TerminalId,
        input: Ack,
    ) -> Result<AlarmAckAnswer, ServerError> {
        if !self.runtime_enabled() {
            return Err(permission_denied());
        }
        shared.alarm_connection_of(input.request.connection_id)?;
        shared.ack_terminal(id)?;
        match input.actor {
            AckActor::Account(handle) => {
                let identity = self.desktop_check(shared, id, &handle).await?;
                if !identity.alarm_ack
                    || !matches!(identity.role.as_str(), "admin" | "editor" | "viewer")
                {
                    return Err(permission_denied());
                }
                self.relay_ack(
                    shared,
                    Some(id),
                    input.request,
                    &identity.username,
                    Some(&identity.sub),
                    || {
                        if !self
                            .desktops
                            .lock()
                            .unwrap()
                            .get(&id)
                            .is_some_and(|g| g.handle == handle)
                        {
                            return Err(session_expired());
                        }
                        Ok(())
                    },
                )
                .await
            }
            AckActor::Viewer => {
                self.relay_ack(shared, Some(id), input.request, "閲覧者", None, || {
                    if self.desktops.lock().unwrap().contains_key(&id)
                        || self
                            .grants
                            .lock()
                            .unwrap()
                            .get(&id)
                            .is_some_and(|g| g.person.is_some())
                    {
                        return Err(permission_denied());
                    }
                    Ok(())
                })
                .await
            }
        }
    }
    pub(crate) async fn authorize_write(
        &self,
        shared: &Shared,
        caller: &Caller,
        handle: Option<&Handle>,
        username: &str,
    ) -> Result<(), ServerError> {
        let Caller::Terminal(id) = caller else {
            return Ok(());
        };
        if !self.enabled() && handle.is_none() {
            return Ok(());
        }
        let current = self
            .desktop_check(shared, *id, handle.ok_or_else(permission_denied)?)
            .await?;
        // The rule shared with the tags (tagout-operator-identity §2): a
        // guest or an unknown role never writes, whatever its permissions.
        if !crate::tagout_access::may_operate(&current.role, current.operate)
            || current.username != username
        {
            return Err(permission_denied());
        }
        Ok(())
    }
    /// Whether `handle` is still the terminal's login, without asking the
    /// issuer: the last look before a tag change is recorded.
    pub(crate) fn desktop_current(&self, id: TerminalId, handle: &Handle) -> bool {
        self.desktops
            .lock()
            .unwrap()
            .get(&id)
            .is_some_and(|g| g.handle == *handle)
    }
}
