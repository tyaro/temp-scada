//! The desktop webview's auth commands (host-gate design §5, §6;
//! implementation order §9 step 4-3-1). Tauri-independent: each command of
//! `apps/banto-scada/src-tauri` calls one method here and returns its result
//! unchanged, so the behavior is tested with plain `cargo test`.
//!
//! The results are Banto admin-template's wire shapes (`LoginResult`,
//! `LogoutResult`, `AuthResolveResult`, `ChangePasswordResult`,
//! `AuthStatusResult`), so `@banto/admin-core`'s `createTauriAuthProvider`
//! reads them unchanged. Errors are Banto's `ErrorBody` (`{"kind": ...}`);
//! only the commands Banto does not have add kinds of their own
//! ([`CommandError`]).
//!
//! With a [`RecordingGate`], every change of the desktop session goes
//! through it, so the registry sessions and subscriptions it ends are
//! revoked within the same command (§5). Without one (no recording owner on
//! this host yet), there is nothing to revoke and nothing to keep quiescent.
//! Either way the session changes (login and setup installs, logout,
//! resolve, the own password change) run under the transition lock
//! ([`AuthHost::gate`]), so they never interleave: a password change
//! finishes on the session it validated.
use std::sync::Arc;

use serde::{Serialize, Serializer};
use serde_json::json;

use banto_admin_services::settings::AuthSettings;
use banto_admin_services::users::UserIdentity;

use crate::auth::{BantoError, DesktopSession, LoginOutcome, Role, Verified};
use crate::auth_phase::{AuthHost, AuthPhase, StartupError, TransitionError, Transitioned};
use crate::recording_gate::{AuthChangeError, RecordingGate};
use crate::user_admin::{self, UserEntry};

const INVALID_CREDENTIALS_MESSAGE: &str = "ユーザー名またはパスワードが違います";
const SUPERSEDED_LOGIN_MESSAGE: &str =
    "別のセッションが先に確定したため、このログインは適用されませんでした";
/// Auth-disabled mode is on only before the move to operation (design §6),
/// so the way out is that move, not a setting.
const AUTH_DISABLED_LOGIN_MESSAGE: &str =
    "初期設定中（ログイン不要モード）はアカウントでログインできません。運用への移行を行ってください";
/// Display name of the synthetic auth-disabled session (Banto's).
const LOCAL_DISPLAY_NAME: &str = "ローカルユーザー";

/// An error of a desktop auth command, serialized as Banto's `ErrorBody`.
#[derive(Debug)]
pub enum CommandError {
    /// Banto's own error, serialized as Banto serializes it.
    Banto(BantoError),
    /// The auth host did not start (design §6); no auth command is served.
    /// `{"kind": "auth_unavailable", "reason": ...}`.
    Unavailable(&'static str),
    /// A refusal of this host's own: `{"kind": ...}`.
    /// `auth_transition_to_operational`: `not_allowed`, `no_admin_account`,
    /// `busy`, `invalid_credentials`, `not_admin` or `save`. User management and
    /// `auth_config_apply`: `not_allowed` (the auth mode is switched only by
    /// the move to operation) or `busy` (the registry holds unsettled work
    /// of the principal the change would end; nothing was changed).
    Refused(&'static str),
}

impl From<BantoError> for CommandError {
    fn from(error: BantoError) -> Self {
        Self::Banto(error)
    }
}

impl Serialize for CommandError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Banto(error) => error.serialize(serializer),
            Self::Unavailable(reason) => {
                json!({"kind": "auth_unavailable", "reason": reason}).serialize(serializer)
            }
            Self::Refused(kind) => json!({ "kind": kind }).serialize(serializer),
        }
    }
}

impl From<AuthChangeError> for CommandError {
    fn from(error: AuthChangeError) -> Self {
        match error {
            AuthChangeError::Unauthorized => Self::Banto(BantoError::Unauthorized),
            AuthChangeError::Forbidden => Self::Banto(BantoError::Forbidden),
            AuthChangeError::NotAllowed => Self::Refused("not_allowed"),
            AuthChangeError::Busy => Self::Refused("busy"),
            AuthChangeError::Auth(error) => Self::Banto(error),
        }
    }
}

impl From<TransitionError> for CommandError {
    fn from(error: TransitionError) -> Self {
        match error {
            TransitionError::NotAllowed => Self::Refused("not_allowed"),
            TransitionError::NoAdminAccount => Self::Refused("no_admin_account"),
            TransitionError::Busy => Self::Refused("busy"),
            TransitionError::InvalidCredentials => Self::Refused("invalid_credentials"),
            TransitionError::NotAdmin => Self::Refused("not_admin"),
            TransitionError::Save => Self::Refused("save"),
            TransitionError::Auth(error) => Self::Banto(error),
            #[cfg(test)]
            TransitionError::Crashed(_) => Self::Refused("crashed"),
        }
    }
}

/// The reason string of [`CommandError::Unavailable`] for a failed start.
pub fn startup_reason(error: &StartupError) -> &'static str {
    match error {
        StartupError::InUse => "in_use",
        StartupError::PhaseUnreadable => "phase_unreadable",
        StartupError::PhaseCorrupt => "phase_corrupt",
        StartupError::PhaseLost => "phase_lost",
        StartupError::AuthDbMissing(_) => "auth_db_missing",
        StartupError::Save => "save",
        StartupError::AuthDbOutdated => "auth_db_outdated",
        StartupError::AuthDbRefused(_) => "auth_db_refused",
        StartupError::Auth(_) => "auth_db",
        #[cfg(test)]
        StartupError::Crashed(_) => "crashed",
    }
}

/// `auth_status`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatusResult {
    /// Always `false` in the desktop window (Banto's).
    pub viewer_public: bool,
}

/// `auth_phase` (this host's): which screen the UI shows (design §6).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthPhaseResult {
    /// `initializing`, `transitioning` or `operational`.
    pub phase: &'static str,
    pub auth_disabled: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub shared_identity: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub remote_identity: bool,
    /// Checked by the backend, never a browser-stored value (design §6).
    pub has_admin: bool,
}

/// `auth_login`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LoginResult {
    pub success: bool,
    pub error: Option<String>,
    pub superseded: bool,
    pub seq: u64,
}

/// `auth_logout`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LogoutResult {
    pub seq: u64,
}

/// `auth_change_password`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChangePasswordResult {
    pub seq: u64,
}

/// `auth_transition_to_operational`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransitionResult {
    /// Whether the administrator's session was installed. If not, the phase
    /// is `operational` all the same and the UI proceeds to a normal login.
    pub signed_in: bool,
    pub seq: u64,
}

/// Banto's `Identity`: `id` is the username (Banto's convention).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Identity {
    pub id: String,
    pub name: String,
    pub role: String,
    #[serde(rename = "alarmAck", skip_serializing_if = "Option::is_none")]
    pub alarm_ack: Option<bool>,
    #[serde(rename = "ackGeneration", skip_serializing_if = "Option::is_none")]
    pub ack_generation: Option<u64>,
    /// Whether the session may operate equipment in operation (the one rule
    /// of the writes and the tags, [`crate::auth::HostAuth::may_operate`]),
    /// for the tag dialog to tell why it cannot send (design
    /// `tagout-operator-identity.md` §7). Display only: every write and tag
    /// operation checks again. Left out when it could not be read.
    #[serde(rename = "mayOperate", skip_serializing_if = "Option::is_none")]
    pub may_operate: Option<bool>,
    /// The opaque key of the user a tag operation is made as
    /// ([`crate::tagout_access::operator_key`]): the tag dialog keeps it
    /// when it opens and sends it with the operation, so a login changed
    /// before the screen caught up is refused (design §7). Not the name.
    #[serde(rename = "operatorKey")]
    pub operator_key: String,
    /// The login itself, left out in the login-free mode: the same person
    /// logging in again gets another one, so what the ended login still
    /// sends is refused ([`crate::personal_language`]).
    #[serde(rename = "loginGeneration", skip_serializing_if = "Option::is_none")]
    pub login_generation: Option<u64>,
}

/// `auth_resolve`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AuthResolveResult {
    pub identity: Option<Identity>,
    /// `"account"` or `"local"` (the synthetic auth-disabled session).
    pub kind: Option<&'static str>,
    pub checked: u64,
    pub current: u64,
    pub stale: bool,
}

/// `users_create` (Banto's `UserIdentityResult`): the new account, without
/// its `auth_epoch`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedUser {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    pub role: Role,
}

impl From<UserIdentity> for CreatedUser {
    fn from(identity: UserIdentity) -> Self {
        Self {
            id: identity.id,
            username: identity.username,
            display_name: identity.display_name,
            role: identity.role,
        }
    }
}

/// Why a change of the operation settings, of the Hub or of the server's
/// settings was refused (`DesktopAuth::with_operation_settings`,
/// `authorize_hub_change`, `authorize_server_settings`).
#[derive(Debug)]
pub enum SettingsRefusal {
    /// The auth phase is neither `initializing` nor `operational`.
    Phase,
    /// The current session is not an Admin (or the auth could not answer).
    Auth(CommandError),
    /// An Admin is there, but not the session or the phase the change was
    /// permitted for ([`SettingsPermit`]).
    Changed,
}

/// The Admin session and the phase a change of the Hub or of the server's
/// settings was permitted for ([`DesktopAuth::authorize_hub_change`],
/// [`DesktopAuth::authorize_server_settings`]): the change is made only
/// while both are the same ([`DesktopAuth::with_permitted_change`]).
#[derive(Debug)]
pub struct SettingsPermit {
    resource: &'static str,
    /// The Admin's username, `None` for the login-free local Admin.
    username: Option<String>,
    /// The Admin as a tag operation records them (a reconciliation).
    tag_user: scada_server::TagUser,
    phase: AuthPhase,
    /// The session slot's generation: any login, logout, role or password
    /// change advances it.
    seq: u64,
}

impl SettingsPermit {
    /// The username of the Admin who logged in, for the records of the
    /// change; `None` when no login was needed.
    pub fn username(&self) -> Option<&str> {
        self.username.as_deref()
    }

    /// The Admin as the tag-out records them: nobody logged in for the
    /// login-free local Admin.
    pub fn tag_user(&self) -> &scada_server::TagUser {
        &self.tag_user
    }

    /// The permit as text, the same for the same session and phase of one
    /// run of the host: ties the commands of one operation of the window
    /// together. It grants nothing (the session is checked each time).
    pub fn stamp(&self) -> String {
        format!("{}:{}", self.phase.as_str(), self.seq)
    }
}

/// A local administrator whose name and password were checked for one change
/// of a shared terminal's connection ([`DesktopAuth::confirm_local_admin`]).
/// It is no session: nothing else accepts it.
#[derive(Debug)]
pub struct LocalAdminPermit {
    admin: UserIdentity,
}

/// Why a local administrator was not confirmed.
#[derive(Debug)]
pub enum LocalAdminRefusal {
    /// The auth phase is not `operational`.
    Phase,
    /// The credentials are wrong, the account is disabled or not an Admin
    /// (one answer, so it does not tell which).
    Credentials,
    /// The auth DB could not answer.
    Auth(CommandError),
}

/// The desktop auth commands of one host.
pub struct DesktopAuth {
    host: Host,
}

enum Host {
    Auth(Arc<AuthHost>),
    Gate(Arc<RecordingGate>),
}

impl DesktopAuth {
    /// A host with no recording registry.
    pub fn new(auth: Arc<AuthHost>) -> Self {
        Self {
            host: Host::Auth(auth),
        }
    }

    /// A host whose desktop session changes go through `gate`.
    pub fn with_gate(gate: Arc<RecordingGate>) -> Self {
        Self {
            host: Host::Gate(gate),
        }
    }

    pub(crate) fn auth(&self) -> &AuthHost {
        match &self.host {
            Host::Auth(auth) => auth,
            Host::Gate(gate) => gate.auth(),
        }
    }

    /// The shared auth of this host, for the operation write (operation
    /// stage-3 design §4: its send task outlives the command's borrow).
    pub fn auth_host(&self) -> Arc<AuthHost> {
        match &self.host {
            Host::Auth(auth) => auth.clone(),
            Host::Gate(gate) => gate.auth_host(),
        }
    }

    /// Match the operator shown when ACK was pressed. A failed account
    /// lookup never falls back to the terminal's anonymous permission.
    pub async fn desktop_ack(
        &self,
        client: scada_server::TerminalClient,
        request: scada_server::AlarmAckRequest,
        expected: Option<u64>,
    ) -> Result<scada_server::AlarmAckAnswer, scada_server::ServerError> {
        use scada_server::{ErrorCode, ServerError, TerminalClient};
        let changed =
            || ServerError::new(ErrorCode::AlarmSessionChanged, "desktop identity changed");
        let auth = self.auth();
        let _guard = auth.gate().await;
        let current = auth.auth().current().await.map_err(|_| changed())?;
        let login = match (current, expected) {
            (Some(c), Some(seq)) if c.seq == seq => match c.session {
                DesktopSession::Shared(s) if s.alarm_ack => Some(s),
                _ => return Err(changed()),
            },
            (None, None) => None,
            (Some(c), None) if matches!(c.session, DesktopSession::AuthDisabledLocal(_)) => None,
            _ => return Err(changed()),
        };
        match client {
            TerminalClient::Shared(remote) => {
                let handle = match login {
                    Some(s) => Some(s.handle().ok_or_else(changed)?),
                    None => None,
                };
                remote.desktop_ack(&request, handle.as_ref()).await
            }
            TerminalClient::Embedded(local) => {
                let account = match login {
                    Some(s) => Some(s.embedded_account().ok_or_else(changed)?),
                    None => None,
                };
                local.desktop_ack(request, account).await
            }
        }
    }
    /// The recording gate the auth commands go through, if this host has
    /// one: its slot holds the recording registry (product-owner design §4).
    pub fn recording_gate(&self) -> Option<&Arc<RecordingGate>> {
        match &self.host {
            Host::Auth(_) => None,
            Host::Gate(gate) => Some(gate),
        }
    }

    fn gate(&self) -> Option<&RecordingGate> {
        match &self.host {
            Host::Auth(_) => None,
            Host::Gate(gate) => Some(gate),
        }
    }

    /// `auth_status`: Banto v8.0.0's desktop answer (no `initialized`; the
    /// first-run setup is gone).
    pub async fn status(&self) -> Result<AuthStatusResult, CommandError> {
        Ok(AuthStatusResult {
            viewer_public: false,
        })
    }

    /// `auth_phase`: the phase, the mode and whether an administrator
    /// exists, so the UI chooses between the move to operation, its re-run
    /// and the login screen (design §6).
    pub async fn phase(&self) -> Result<AuthPhaseResult, CommandError> {
        let auth = self.auth().auth();
        // Under the transition lock: a move to operation holds it from its
        // first save to its last, so the three values are of one state.
        let guard = self.auth().gate().await;
        Ok(AuthPhaseResult {
            phase: guard.phase().as_str(),
            auth_disabled: !auth.shared_active() && auth.settings().auth_config().await?.disabled,
            shared_identity: auth.shared_active(),
            remote_identity: auth.remote_active(),
            has_admin: auth.users().has_admin().await?,
        })
    }

    /// `project_save`'s permission (alarm design §5.2): writing the Project
    /// file is a setting change, so only an Admin may, checked before the
    /// file is written. In development / initial setup the auth-disabled
    /// session is the Admin, so editing needs no login; in operation the
    /// Admin must be logged in.
    pub async fn authorize_project_save(&self) -> Result<(), CommandError> {
        self.auth()
            .auth()
            .require_role(Role::Admin, "project")
            .await?;
        Ok(())
    }

    /// Alarm ACK is an operation (§6), with its own permission boundary.
    /// Admin and Editor may acknowledge. Settings remain Admin-only.
    pub async fn authorize_alarm_ack(&self) -> Result<(), CommandError> {
        self.auth()
            .auth()
            .require_role(Role::Editor, "alarm")
            .await?;
        Ok(())
    }

    /// Changing the alarm terminal settings is a setting change, like a
    /// Project save (terminal settings design §6): Admin only, login-free
    /// for the local auth-disabled Admin.
    pub async fn authorize_alarm_settings(&self) -> Result<(), CommandError> {
        self.auth()
            .auth()
            .require_role(Role::Admin, "alarm")
            .await?;
        Ok(())
    }

    /// Changing the saved Hub (its endpoint, its read key) or giving the
    /// saved one to the server is a setting change: Admin only, in
    /// `initializing` and `operational` only, login-free for the local
    /// auth-disabled Admin. Connecting with the saved Hub changes nothing
    /// and is not asked here (monitoring needs no login).
    ///
    /// The early check only, before any wait: the lock is released here, so
    /// the change itself runs in [`Self::with_permitted_change`] with the permit
    /// answered here.
    pub async fn authorize_hub_change(&self) -> Result<SettingsPermit, SettingsRefusal> {
        let guard = self.auth().gate().await;
        self.settings_admin(guard.phase(), "hub").await
    }

    /// Changing the scada-server's settings (its LAN listener, terminals,
    /// alarm server, ...) asks the same as [`Self::authorize_hub_change`].
    pub async fn authorize_server_settings(&self) -> Result<SettingsPermit, SettingsRefusal> {
        let guard = self.auth().gate().await;
        self.settings_admin(guard.phase(), "server").await
    }

    /// Run `change` as the change `permit` was given for: checked again
    /// and run under the transition lock like
    /// [`Self::with_operation_settings`], and only for the same session and
    /// phase. Another Admin who logged in meanwhile did not ask for it.
    pub async fn with_permitted_change<F, Fut>(
        &self,
        permit: &SettingsPermit,
        change: F,
    ) -> Result<Fut::Output, SettingsRefusal>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future,
    {
        let guard = self.auth().gate().await;
        let now = self.settings_admin(guard.phase(), permit.resource).await?;
        if now.phase != permit.phase || now.seq != permit.seq {
            return Err(SettingsRefusal::Changed);
        }
        let done = change().await;
        drop(guard);
        Ok(done)
    }

    /// Checks the name and password of an Admin of this terminal's own auth
    /// DB, for one change of a shared terminal's connection while its server
    /// cannot log anyone in (server-settings-permission design §4). Opens no
    /// session, also when the login is the shared identity's. The caller has
    /// asked the server first. Recorded in the audit log either way.
    pub async fn confirm_local_admin(
        &self,
        username: &str,
        password: &str,
    ) -> Result<LocalAdminPermit, LocalAdminRefusal> {
        let failed = |error: BantoError| LocalAdminRefusal::Auth(error.into());
        if self.auth().gate().await.phase() != AuthPhase::Operational {
            return Err(LocalAdminRefusal::Phase);
        }
        let auth = self.auth().auth();
        // Not under the transition lock: hashing the password takes a while.
        let found = auth
            .users()
            .verify(username, password)
            .await
            .map_err(failed)?;
        match found {
            Some(admin) if admin.role == Role::Admin => {
                auth.record_ok(&admin, "connection_recovery", "server", None, None)
                    .await;
                Ok(LocalAdminPermit { admin })
            }
            Some(other) => {
                auth.record(
                    &other,
                    "connection_recovery",
                    "server",
                    None,
                    None,
                    "denied",
                )
                .await;
                Err(LocalAdminRefusal::Credentials)
            }
            None => {
                auth.record_failed_login(username).await;
                Err(LocalAdminRefusal::Credentials)
            }
        }
    }

    /// Run `change` as the change `permit` was confirmed for, under the
    /// transition lock: only in operation and while that account is still
    /// the same enabled Admin with the same password.
    pub async fn with_local_admin_change<F, Fut>(
        &self,
        permit: &LocalAdminPermit,
        change: F,
    ) -> Result<Fut::Output, SettingsRefusal>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future,
    {
        let guard = self.auth().gate().await;
        if guard.phase() != AuthPhase::Operational {
            return Err(SettingsRefusal::Phase);
        }
        let now = self
            .auth()
            .auth()
            .users()
            .get_by_username(&permit.admin.username)
            .await
            .map_err(|error| SettingsRefusal::Auth(error.into()))?;
        let same = now.is_some_and(|now| {
            now.id == permit.admin.id
                && now.auth_epoch == permit.admin.auth_epoch
                && now.role == Role::Admin
        });
        if !same {
            return Err(SettingsRefusal::Changed);
        }
        let done = change().await;
        drop(guard);
        Ok(done)
    }

    /// The current Admin in `phase`; the caller holds the transition lock.
    async fn settings_admin(
        &self,
        phase: AuthPhase,
        resource: &'static str,
    ) -> Result<SettingsPermit, SettingsRefusal> {
        if !matches!(phase, AuthPhase::Initializing | AuthPhase::Operational) {
            return Err(SettingsRefusal::Phase);
        }
        let current = self
            .auth()
            .auth()
            .require_role(Role::Admin, resource)
            .await
            .map_err(|error| SettingsRefusal::Auth(error.into()))?;
        let username = match &current.session {
            DesktopSession::AuthDisabledLocal(_) => None,
            session => Some(session.identity().username.clone()),
        };
        Ok(SettingsPermit {
            resource,
            username,
            tag_user: current.session.tag_user(),
            phase,
            seq: current.seq,
        })
    }

    /// Run `change` as a change of the operation settings: registering or
    /// deleting the write key, resuming writes (operation design §7). They
    /// are terminal settings, not equipment operations: Admin only,
    /// login-free for the local auth-disabled Admin (development / initial
    /// setup), in `initializing` and `operational` only.
    ///
    /// The phase and the Admin are checked under the transition lock and
    /// `change` runs while it is still held, so a logout, a user change or
    /// the move to operation (which all take it) is ordered before the
    /// check or after the change, never in between. The caller waits for
    /// its own locks before this (`change` takes only locks taken after the
    /// transition lock elsewhere too, like the write's send start).
    pub async fn with_operation_settings<F, Fut>(
        &self,
        change: F,
    ) -> Result<Fut::Output, SettingsRefusal>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future,
    {
        let guard = self.auth().gate().await;
        self.settings_admin(guard.phase(), "operation").await?;
        let done = change().await;
        drop(guard);
        Ok(done)
    }

    /// `auth_login`. A refusal (wrong credentials, auth-disabled mode, a
    /// superseded install) is `Ok` with `success: false`, as in Banto.
    pub async fn login(&self, username: &str, password: &str) -> Result<LoginResult, CommandError> {
        let outcome = match self.gate() {
            Some(gate) => gate.login(username, password).await?,
            None => {
                let auth = self.auth().auth();
                match auth.verify_login(username, password).await? {
                    Verified::Account {
                        identity,
                        seq_at_entry,
                    } => {
                        let _lock = self.auth().gate().await;
                        auth.install_login(seq_at_entry, identity).await?
                    }
                    Verified::Refused(outcome) => outcome,
                }
            }
        };
        Ok(self.login_result(outcome))
    }

    /// `auth_logout`: the generation after it. A no-op in auth-disabled mode.
    pub async fn logout(&self) -> Result<LogoutResult, CommandError> {
        let seq = match self.gate() {
            Some(gate) => gate.logout().await,
            None => {
                let _lock = self.auth().gate().await;
                self.auth().auth().logout().await
            }
        };
        Ok(LogoutResult { seq })
    }

    /// `auth_resolve`: the re-validated session, and which slot write the
    /// answer is about. A generation it ended has its registry sessions and
    /// subscriptions ended before returning.
    pub async fn resolve(&self) -> Result<AuthResolveResult, CommandError> {
        let resolved = match self.gate() {
            Some(gate) => gate.resolve().await?,
            None => {
                let _lock = self.auth().gate().await;
                self.auth().auth().resolve().await?
            }
        };
        let identity = match resolved.session.as_ref() {
            Some(session) => Some(identity_of(
                session,
                resolved.checked,
                self.may_operate_of(session).await,
            )),
            None => None,
        };
        Ok(AuthResolveResult {
            identity,
            kind: resolved.session.as_ref().map(|session| match session {
                DesktopSession::Shared(_) | DesktopSession::Account(_) => "account",
                DesktopSession::AuthDisabledLocal(_) => "local",
            }),
            checked: resolved.checked,
            current: resolved.current,
            stale: resolved.stale,
        })
    }

    /// [`Identity::may_operate`]. A shared-identity session carries the
    /// permission its proof gave, so no second ask of the Hub here.
    async fn may_operate_of(&self, session: &DesktopSession) -> Option<bool> {
        match session {
            DesktopSession::Shared(s) => Some(scada_server::may_operate(
                session.role().as_str(),
                s.operate,
            )),
            _ => self.auth().auth().may_operate(session).await.ok(),
        }
    }

    /// `auth_change_password`: the logged-in account's own password.
    pub async fn change_password(
        &self,
        current_password: &str,
        new_password: &str,
    ) -> Result<ChangePasswordResult, CommandError> {
        let seq = match self.gate() {
            Some(gate) => {
                gate.change_own_password(current_password, new_password)
                    .await?
            }
            None => {
                let _lock = self.auth().gate().await;
                self.auth()
                    .auth()
                    .change_own_password(current_password, new_password)
                    .await?
            }
        };
        Ok(ChangePasswordResult { seq })
    }

    /// `auth_transition_to_operational` (design §6).
    pub async fn transition_to_operational(
        &self,
        username: &str,
        password: &str,
    ) -> Result<TransitionResult, CommandError> {
        let Transitioned { session } = match self.gate() {
            Some(gate) => gate.transition_to_operational(username, password).await?,
            // No registry: nothing can be left unsettled.
            None => {
                self.auth()
                    .transition_to_operational(username, password, || true)
                    .await?
            }
        };
        Ok(TransitionResult {
            signed_in: session.is_some(),
            // The administrator's own generation, not one a logout or login
            // reached after the move returned. Without a session there is
            // none to name, so the slot's.
            seq: session.map_or_else(|| self.auth().auth().seq(), |admin| admin.seq),
        })
    }

    /// `users_list` (Admin).
    pub async fn users_list(&self) -> Result<Vec<UserEntry>, CommandError> {
        let _lock = self.auth().gate().await;
        Ok(user_admin::list_users(self.auth().auth()).await?)
    }

    /// `users_create` (Admin). Ends no session.
    pub async fn users_create(
        &self,
        username: &str,
        password: &str,
        display_name: &str,
        role: Role,
    ) -> Result<CreatedUser, CommandError> {
        let _lock = self.auth().gate().await;
        let created =
            user_admin::create_user(self.auth().auth(), username, password, display_name, role)
                .await?;
        Ok(created.into())
    }

    /// `users_update` (Admin): display name and role, and the permissions
    /// when `permissions` is `Some` (O5). Demoting an Admin whose workflow
    /// is unsettled is `busy` (design §4).
    pub async fn users_update(
        &self,
        id: i64,
        display_name: &str,
        role: Role,
        permissions: Option<&[String]>,
    ) -> Result<UserEntry, CommandError> {
        match self.gate() {
            Some(gate) => Ok(gate
                .update_user(id, display_name, role, permissions)
                .await?),
            None => {
                let _lock = self.auth().gate().await;
                let updated = user_admin::update_user(
                    self.auth().auth(),
                    id,
                    display_name,
                    role,
                    permissions,
                    |_| false,
                )
                .await?;
                self.settle().await;
                Ok(updated)
            }
        }
    }

    /// `users_reset_password` (Admin). The account's sessions end before
    /// returning.
    pub async fn users_reset_password(
        &self,
        id: i64,
        new_password: &str,
    ) -> Result<(), CommandError> {
        match self.gate() {
            Some(gate) => Ok(gate.reset_password(id, new_password).await?),
            None => {
                let _lock = self.auth().gate().await;
                user_admin::reset_password(self.auth().auth(), id, new_password).await?;
                self.settle().await;
                Ok(())
            }
        }
    }

    /// `users_delete` (Admin). Deleting an account whose workflow is
    /// unsettled is `busy` (design §4).
    pub async fn users_delete(&self, id: i64) -> Result<(), CommandError> {
        match self.gate() {
            Some(gate) => Ok(gate.delete_user(id).await?),
            None => {
                let _lock = self.auth().gate().await;
                user_admin::delete_user(self.auth().auth(), id, |_| false).await?;
                self.settle().await;
                Ok(())
            }
        }
    }

    /// `auth_config_get` (Viewer or above).
    pub async fn auth_config_get(&self) -> Result<AuthSettings, CommandError> {
        let _lock = self.auth().gate().await;
        Ok(user_admin::auth_config(self.auth().auth()).await?)
    }

    /// `auth_config_apply(disabled, disabledRole)`: Banto's arguments.
    /// Switching the mode is `not_allowed` (design §6); see
    /// [`user_admin::set_auth_config`] for who may call it and when it is
    /// `busy`.
    pub async fn auth_config_apply(
        &self,
        disabled: bool,
        disabled_role: Role,
    ) -> Result<AuthSettings, CommandError> {
        match self.gate() {
            Some(gate) => Ok(gate.set_auth_config(disabled, disabled_role).await?),
            None => {
                let _lock = self.auth().gate().await;
                let saved = user_admin::set_auth_config(
                    self.auth().auth(),
                    disabled,
                    disabled_role,
                    |_| false,
                )
                .await?;
                self.settle().await;
                Ok(saved)
            }
        }
    }

    /// After a change without a gate: settle the slot now, so the session
    /// the change ended is ended before the command returns. A read failure
    /// is left to the next check.
    async fn settle(&self) {
        let _ = self.auth().auth().current().await;
    }

    fn login_result(&self, outcome: LoginOutcome) -> LoginResult {
        let refused = |error: &str, superseded: bool| LoginResult {
            success: false,
            error: Some(error.to_owned()),
            superseded,
            seq: self.auth().auth().seq(),
        };
        match outcome {
            LoginOutcome::LoggedIn(current) => LoginResult {
                success: true,
                error: None,
                superseded: false,
                seq: current.seq,
            },
            LoginOutcome::InvalidCredentials if self.auth().auth().remote_active() => refused(
                "共通認証に失敗しました。接続先、端末登録、Hub のログイン情報を確認してください。",
                false,
            ),
            LoginOutcome::InvalidCredentials => refused(INVALID_CREDENTIALS_MESSAGE, false),
            LoginOutcome::AuthDisabled => refused(AUTH_DISABLED_LOGIN_MESSAGE, false),
            LoginOutcome::Superseded => refused(SUPERSEDED_LOGIN_MESSAGE, true),
        }
    }
}

fn identity_of(session: &DesktopSession, seq: u64, may_operate: Option<bool>) -> Identity {
    let identity = session.identity();
    let name = match session {
        DesktopSession::AuthDisabledLocal(_) => LOCAL_DISPLAY_NAME.to_owned(),
        DesktopSession::Shared(_) | DesktopSession::Account(_) => identity.display_name.clone(),
    };
    Identity {
        id: identity.username.clone(),
        name,
        role: identity.role.as_str().to_owned(),
        ack_generation: matches!(session, DesktopSession::Shared(_)).then_some(seq),
        alarm_ack: match session {
            DesktopSession::Shared(s) => Some(s.alarm_ack),
            _ => None,
        },
        may_operate,
        operator_key: crate::tagout_access::operator_key(Some(session)),
        login_generation: match session {
            DesktopSession::AuthDisabledLocal(_) => None,
            DesktopSession::Shared(_) | DesktopSession::Account(_) => Some(seq),
        },
    }
}

#[cfg(test)]
mod tests;
