//! I8: only the server resolves the terminal and the person. The terminal
//! receives a random handle, never a Banto bearer or the alarm key.
use crate::{
    alarm_server::{
        client::{AlarmClientError, AlarmServerClient},
        relay::{alarm_error, read_error},
        session::{
            permission_denied, session_expired, uncertain, unknown_result, MAX_ACK_ITEMS,
            SESSION_UPSTREAM_TIMEOUT,
        },
        wire::AckResponse,
    },
    core::Shared,
    AlarmAckAnswer, AlarmAckRequest, AlarmConnectionId, AlarmLogin, AlarmLoginRequest,
    AlarmSessionToken, ErrorCode, ServerCore, ServerError, TerminalId,
};
use std::{
    collections::{HashMap, HashSet},
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex, OnceLock},
};

pub mod desktop;
pub(crate) const LOGIN: &str = "/api/v1/alarms/scada-login";
pub type Check<'a, T> = Pin<Box<dyn Future<Output = Result<T, ServerError>> + Send + 'a>>;

/// Supplied by the embedding host only. Never deserialized from IPC.
pub trait Issuer: Send + Sync {
    /// A broken enrollment also installs a policy to block legacy routes.
    /// Only a verified participant can enable the Runtime terminal route.
    fn runtime_ack_enabled(&self) -> bool {
        false
    }
    fn login<'a>(&'a self, username: &'a str, password: &'a str) -> Check<'a, Arc<dyn Account>>;
}
pub trait Account: Send + Sync {
    /// Only a verified named account can supply desktop roles.
    fn desktop(&self) -> Check<'_, desktop::Identity> {
        Box::pin(async { Err(permission_denied()) })
    }

    /// Revalidate this exact session, including its current permissions.
    fn check(&self) -> Check<'_, Principal>;
}
#[derive(Clone, PartialEq, Eq)]
pub enum Principal {
    Admin { username: String, sub: String },
    Editor { username: String, sub: String },
    AuthorizedViewer { username: String, sub: String },
    Guest,
}
impl Principal {
    fn verified(&self) -> Result<(&str, &str), ServerError> {
        match self {
            Self::Admin { username, sub }
            | Self::Editor { username, sub }
            | Self::AuthorizedViewer { username, sub }
                if label(username)
                    && (1..=64).contains(&sub.len())
                    && sub.bytes().all(|b| b.is_ascii_graphic()) =>
            {
                Ok((username, sub))
            }
            _ => Err(permission_denied()),
        }
    }
}
pub(crate) fn label(s: &str) -> bool {
    !s.is_empty()
        && s.trim() == s
        && s.chars().count() <= 64
        && !s.chars().any(|c| {
            c.is_control()
                || matches!(c,
                '\u{2028}' | '\u{2029}' | '\u{061c}' | '\u{200e}' | '\u{200f}'
                | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

struct Policy {
    issuer: Arc<dyn Issuer>,
    viewers: HashSet<TerminalId>,
}
struct Grant {
    handle: AlarmSessionToken,
    connection: AlarmConnectionId,
    person: Option<(Arc<dyn Account>, String, String)>,
}
#[derive(Default)]
pub(crate) struct Access {
    policy: OnceLock<Policy>,
    desktop_attempts: Mutex<HashMap<TerminalId, Arc<()>>>,
    desktops: Mutex<HashMap<TerminalId, Arc<desktop::Grant>>>,
    grants: Mutex<HashMap<TerminalId, Arc<Grant>>>,
}
impl std::fmt::Debug for Access {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AckAccess(<redacted>)")
    }
}

impl ServerCore {
    /// Install before accepting clients. A change of policy requires a restart.
    /// The viewer list applies to the legacy explicit viewer login only.
    pub fn enable_scada_ack(
        &self,
        issuer: Arc<dyn Issuer>,
        viewers: HashSet<TerminalId>,
    ) -> Result<(), ServerError> {
        self.shared
            .ack_access
            .policy
            .set(Policy { issuer, viewers })
            .map_err(|_| {
                ServerError::new(ErrorCode::InvalidSetting, "ACK policy already installed")
            })?;
        self.shared.refresh_scada_ack();
        Ok(())
    }
}

impl Access {
    pub(crate) async fn browser_login(
        &self,
        input: desktop::Login,
    ) -> Result<Arc<dyn Account>, ServerError> {
        let policy = self.policy.get().ok_or_else(permission_denied)?;
        if input.username.trim().is_empty() || input.password.0.is_empty() {
            return Err(permission_denied());
        }
        policy
            .issuer
            .login(&input.username, &input.password.0)
            .await
    }
    pub(crate) fn runtime_enabled(&self) -> bool {
        self.policy
            .get()
            .is_some_and(|p| p.issuer.runtime_ack_enabled())
    }
    pub(crate) fn enabled(&self) -> bool {
        self.policy.get().is_some()
    }
    pub(crate) async fn login(
        &self,
        shared: &Shared,
        id: TerminalId,
        req: AlarmLoginRequest,
    ) -> Result<AlarmLogin, ServerError> {
        let policy = self.policy.get().ok_or_else(permission_denied)?;
        shared.alarm_connection_of(req.connection_id)?;
        shared.ack_terminal(id)?;
        let person = if req.username.is_empty() && req.password.0.is_empty() {
            if !policy.viewers.contains(&id) {
                return Err(permission_denied());
            }
            None
        } else {
            if req.username.trim().is_empty() || req.password.0.is_empty() {
                return Err(ServerError::new(
                    ErrorCode::InvalidRequest,
                    "incomplete login",
                ));
            }
            let session = policy.issuer.login(&req.username, &req.password.0).await?;
            let principal = session.check().await?;
            let (name, sub) = principal.verified()?;
            Some((session, name.to_owned(), sub.to_owned()))
        };
        let username = person
            .as_ref()
            .map_or_else(|| "閲覧者".to_string(), |(_, name, _)| name.clone());
        let mut bytes = [0; 32];
        crate::terminals::random(&mut bytes)?;
        let token = AlarmSessionToken::new(format!("scada_{}", crate::terminals::hex(&bytes)))?;
        shared.alarm_connection_of(req.connection_id)?;
        shared.ack_terminal(id)?;
        let mut grants = self.grants.lock().unwrap();
        if person.is_none()
            && grants
                .get(&id)
                .is_some_and(|g| g.person.is_some() && g.connection == req.connection_id)
        {
            return Err(permission_denied());
        }
        grants.insert(
            id,
            Arc::new(Grant {
                handle: token.clone(),
                connection: req.connection_id,
                person,
            }),
        );
        Ok(AlarmLogin {
            username,
            connection_id: req.connection_id,
            token,
            can_ack: true,
            can_define: false,
        })
    }

    pub(crate) fn forget(&self, id: TerminalId) {
        self.grants.lock().unwrap().remove(&id);
        self.desktop_attempts.lock().unwrap().remove(&id);
        self.desktops.lock().unwrap().remove(&id);
    }

    pub(crate) fn logout(&self, id: TerminalId, handle: &AlarmSessionToken) {
        let mut grants = self.grants.lock().unwrap();
        if grants.get(&id).is_some_and(|g| g.handle == *handle) {
            grants.remove(&id);
        }
    }
    fn grant(
        &self,
        id: TerminalId,
        handle: &AlarmSessionToken,
        connection: AlarmConnectionId,
    ) -> Result<Arc<Grant>, ServerError> {
        self.grants
            .lock()
            .unwrap()
            .get(&id)
            .filter(|g| g.handle == *handle && g.connection == connection)
            .cloned()
            .ok_or_else(session_expired)
    }
    pub(crate) async fn ack(
        &self,
        shared: &Shared,
        id: TerminalId,
        handle: &AlarmSessionToken,
        req: AlarmAckRequest,
    ) -> Result<AlarmAckAnswer, ServerError> {
        let cid = req.connection_id;
        if !(1..=MAX_ACK_ITEMS).contains(&req.items.len()) {
            return Err(ServerError::new(
                ErrorCode::InvalidRequest,
                "ACK needs 1 to 1000 items",
            ));
        }
        shared.alarm_connection_of(cid)?;
        shared.ack_terminal(id)?;
        let grant = self.grant(id, handle, cid)?;
        let (actor, actor_id) = match &grant.person {
            Some((session, name, sub)) => {
                let current = session.check().await.inspect_err(|error| {
                    if error.code == ErrorCode::AlarmSessionExpired {
                        self.logout(id, handle);
                    }
                })?;
                if current.verified()? != (name, sub) {
                    return Err(session_expired());
                }
                (name.as_str(), Some(sub.as_str()))
            }
            None if self.policy.get().is_some_and(|p| p.viewers.contains(&id)) => ("閲覧者", None),
            None => return Err(permission_denied()),
        };
        self.relay_ack(shared, Some(id), req, actor, actor_id, || {
            if grant.person.is_none() && self.desktops.lock().unwrap().contains_key(&id) {
                return Err(permission_denied());
            }
            self.grant(id, handle, cid).map(|_| ())
        })
        .await
    }
    pub(crate) async fn embedded_ack(
        &self,
        shared: &Shared,
        req: AlarmAckRequest,
        account: Option<Arc<dyn Account>>,
    ) -> Result<AlarmAckAnswer, ServerError> {
        if !self.runtime_enabled() {
            return Err(permission_denied());
        }
        shared.alarm_connection_of(req.connection_id)?;
        let principal = match account {
            Some(a) => Some(a.check().await?),
            None => None,
        };
        let (name, sub) = match &principal {
            Some(p) => {
                let (name, sub) = p.verified()?;
                (name, Some(sub))
            }
            None => ("閲覧者", None),
        };
        self.relay_ack(shared, None, req, name, sub, || Ok(()))
            .await
    }
    async fn relay_ack(
        &self,
        shared: &Shared,
        id: Option<TerminalId>,
        req: AlarmAckRequest,
        actor: &str,
        actor_id: Option<&str>,
        check: impl FnOnce() -> Result<(), ServerError> + Send,
    ) -> Result<AlarmAckAnswer, ServerError> {
        // The issuer check may have waited. Re-read all three bindings.
        let terminal = match id {
            Some(id) => shared.ack_terminal(id)?,
            None => shared.embedded_ack_name(),
        };
        self.send_attributed_ack(shared, req, &terminal, actor, actor_id, check)
            .await
    }

    pub(crate) async fn send_attributed_ack(
        &self,
        shared: &Shared,
        req: AlarmAckRequest,
        terminal: &str,
        actor: &str,
        actor_id: Option<&str>,
        check: impl FnOnce() -> Result<(), ServerError> + Send,
    ) -> Result<AlarmAckAnswer, ServerError> {
        let cid = req.connection_id;
        if !(1..=MAX_ACK_ITEMS).contains(&req.items.len())
            || !label(actor)
            || actor_id.is_some_and(|sub| {
                !(1..=64).contains(&sub.len()) || !sub.bytes().all(|b| b.is_ascii_graphic())
            })
        {
            return Err(permission_denied());
        }
        if !label(terminal) {
            return Err(permission_denied());
        }
        let mut body = serde_json::json!({
            "items": req.items, "actor": actor, "terminal": terminal,
        });
        if let Some(sub) = actor_id {
            body["actorId"] = sub.into()
        }
        let bytes = serde_json::to_vec(&body).map_err(|_| permission_denied())?;
        let connection = shared.alarm_connection_of(cid)?;
        let client = AlarmServerClient::new(connection.target)
            .map_err(alarm_error)?
            .with_timeout(SESSION_UPSTREAM_TIMEOUT);
        check()?;
        let reply = client
            .send_ack(bytes)
            .await
            .map_err(|e| unknown_result(alarm_error(e), "ACK"))?;
        match reply.status {
            401 => return Err(read_error(shared, cid, AlarmClientError::KeyInvalid)),
            403 => return Err(permission_denied()),
            200 => (),
            _ => {
                return Err(ServerError::new(
                    ErrorCode::AlarmUnreachable,
                    "alarm server refused ACK",
                ))
            }
        }
        let response: AckResponse =
            serde_json::from_slice(&reply.body).map_err(|_| uncertain("ACK"))?;
        if !response
            .results
            .iter()
            .map(|r| &r.item)
            .eq(req.items.iter())
        {
            return Err(uncertain("ACK"));
        }
        Ok(AlarmAckAnswer {
            connection_id: cid,
            results: response.results,
        })
    }
}
