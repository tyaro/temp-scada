//! Desktop authentication of the embedded SCADA host (host-gate design §2-§4).
//!
//! Users, settings and the audit log are Banto v8.0.0's
//! `banto-admin-services`; this module only owns the webview's single
//! [`DesktopSession`] slot and re-validates it on every check, ported from
//! Banto admin-template's `current_session` / `require_role`.
//!
//! One rule differs from Banto: the slot's `seq` also advances when the
//! synthetic auth-disabled session's role changes. `seq` therefore changes
//! exactly when what the session is authorized as changes, so a registry
//! session bound to `(seq, role)` can be revoked by comparing `seq` alone.
use crate::shared_identity::{Provider, SharedSession};
use std::path::Path;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex, OnceLock,
};

use banto_admin_services::audit::{AuditActor, AuditEntry, AuditLogService};
use banto_admin_services::permissions::{PermissionCatalog, PermissionKey};
use banto_admin_services::settings::{AuthSettings, SettingsService};
pub use banto_admin_services::users::UserIdentity;
use banto_admin_services::users::{bound_username_for_audit, ReservedUsernames, UsersService};
pub use banto_admin_services::Role;
pub use banto_core::BantoError;
use banto_storage::Db;
use scada_runtime::recording_registry::RecordingPrincipal;

/// File name of the auth DB inside the app data dir (design §2, §8-3).
pub const AUTH_DB_FILE: &str = "scada-auth.sqlite3";

/// `UserIdentity.id` of the synthetic auth-disabled session. Display only:
/// whether a session is synthetic is the [`DesktopSession`] variant.
const LOCAL_SESSION_ID: i64 = 0;
/// Sentinel for an issuer identity with no corresponding local user row.
pub(crate) const SHARED_SESSION_ID: i64 = -1;
const LOCAL_USERNAME: &str = "local";

/// The per-user permission of equipment operation (operation design §6,
/// O5; tyaro/banto#697): writing tags from the Runtime in the operational
/// phase. Granted to accounts one by one; no role, Admin included, holds
/// it implicitly. `alarm.ack` is not registered: the ACK permission moves
/// to the alarm server (access policy, banto-industrial#725), and the
/// interim Engine keeps its Admin rule.
pub const EQUIPMENT_OPERATE: &str = "scada.equipment.operate";

/// The permissions SCADA registers (Banto's catalog, user-permissions-plan
/// §3-3). The label keys are the Runtime UI's own messages.
pub fn permission_catalog() -> PermissionCatalog {
    PermissionCatalog::empty()
        .register(
            EQUIPMENT_OPERATE,
            "permissions.equipmentOperate.label",
            "permissions.equipmentOperate.description",
        )
        .expect("SCADA's permission catalog is well formed")
}

/// The webview session (design §3).
#[derive(Debug, Clone, PartialEq)]
pub enum DesktopSession {
    Shared(SharedSession),
    /// A Banto `users` account, bound to the row's `id` and `auth_epoch`.
    Account(UserIdentity),
    /// The synthetic identity of auth-disabled mode, valid while the mode is
    /// on, with the mode's current `disabled_role`.
    AuthDisabledLocal(UserIdentity),
}

impl DesktopSession {
    pub fn identity(&self) -> &UserIdentity {
        match self {
            Self::Shared(s) => &s.identity,
            Self::Account(identity) | Self::AuthDisabledLocal(identity) => identity,
        }
    }

    pub fn role(&self) -> Role {
        self.identity().role
    }

    /// The registry principal this session stands for (design §3). Bound to
    /// `users.id`, never the username, which may change.
    pub fn principal(&self) -> RecordingPrincipal {
        match self {
            Self::Shared(s) => s.principal(),
            Self::Account(identity) => RecordingPrincipal::banto_user(identity.id),
            Self::AuthDisabledLocal(_) => RecordingPrincipal::auth_disabled_local(),
        }
    }

    /// The user a tag operation records (design `tagout-operator-identity.md`
    /// §5): bound to the shared identity or to `users.id`, never the
    /// username alone. Auth-disabled mode is nobody logged in.
    pub fn tag_user(&self) -> scada_server::TagUser {
        match self {
            Self::Shared(s) => s.tag_user(),
            Self::Account(identity) => {
                scada_server::TagUser::local(identity.username.clone(), identity.id)
            }
            Self::AuthDisabledLocal(_) => scada_server::TagUser::unauthenticated(),
        }
    }
}

/// A re-validated session and the slot generation it was validated under.
#[derive(Debug, Clone, PartialEq)]
pub struct CurrentSession {
    pub session: DesktopSession,
    pub seq: u64,
}

/// Outcome of [`HostAuth::login`].
#[derive(Debug, Clone, PartialEq)]
pub enum LoginOutcome {
    LoggedIn(CurrentSession),
    /// Unknown username or wrong password (not distinguished).
    InvalidCredentials,
    /// Auth-disabled mode is on; Banto refuses logins then.
    AuthDisabled,
    /// Another command re-bound the slot while the credentials were checked.
    Superseded,
}

/// What [`HostAuth::verify_login`] decided.
#[derive(Debug)]
pub(crate) enum Verified {
    /// The credentials verified; install with [`HostAuth::install_login`].
    Account {
        identity: DesktopSession,
        seq_at_entry: u64,
    },
    /// Nothing to install.
    Refused(LoginOutcome),
}

/// Outcome of [`HostAuth::resolve`].
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub session: Option<DesktopSession>,
    pub checked: u64,
    pub current: u64,
    pub stale: bool,
}

/// How many times [`HostAuth::current`] re-reads the store when concurrent
/// re-binds keep the slot from matching what it read.
const SETTLE_ATTEMPTS: usize = 3;

/// Outcome of one settle attempt.
#[derive(Debug, PartialEq)]
enum Settled {
    /// `moved`: another command re-bound the slot after it was read, and
    /// `current` is that newer session because the read reports exactly its
    /// binding; nothing was written.
    Decided {
        current: Option<CurrentSession>,
        moved: bool,
        /// The slot generation when this was decided.
        seq: u64,
    },
    /// The slot was re-bound meanwhile and no longer matches this read.
    Retry,
}

#[derive(Debug, Default)]
struct AuthSlot {
    session: Option<DesktopSession>,
    seq: u64,
}

/// Why the auth DB did not open.
#[derive(Debug)]
pub enum AuthOpenError {
    /// The DB was made before Banto v8.0.0: its migration history does not
    /// match this build's (v8.0.0 rewrote 0003 / 0005 in place and has no
    /// data migration). It is never re-created or changed here; the user
    /// sets it aside together with `auth-phase.json`.
    Outdated,
    /// The DB opened but fails Banto's startup check (`startup::check` of
    /// the admin template, `Wiring::Desktop`): not exactly one built-in
    /// `admin` row, an account with a reserved name, or login required
    /// without an administrator account that can log in. Only a direct edit
    /// of the DB gets here; nothing is repaired. The message is Banto's.
    Refused(BantoError),
    /// Any other failure to open, migrate or read the DB.
    Auth(BantoError),
}

impl From<BantoError> for AuthOpenError {
    fn from(error: BantoError) -> Self {
        Self::Auth(error)
    }
}

pub struct HostAuth {
    users: UsersService,
    settings: SettingsService,
    audit: AuditLogService,
    shared: OnceLock<Option<Provider>>,
    operational: AtomicBool,
    slot: Mutex<AuthSlot>,
    /// One personal language call at a time, its login check included
    /// ([`crate::personal_language`]).
    pub(crate) language: tokio::sync::Mutex<()>,
}

impl HostAuth {
    pub(crate) fn configure_shared(&self, participant: Option<Provider>, operational: bool) {
        self.shared
            .set(participant)
            .unwrap_or_else(|_| panic!("identity configured twice"));
        if operational {
            self.activate_shared()
        }
    }
    pub(crate) fn activate_shared(&self) {
        if self.shared.get().is_some() {
            self.operational.store(true, Ordering::Release);
            let mut slot = self.lock();
            slot.session = None;
            slot.seq += 1;
        }
    }
    pub(crate) fn shared_active(&self) -> bool {
        self.operational.load(Ordering::Acquire)
    }
    pub(crate) fn remote_active(&self) -> bool {
        self.shared_active() && matches!(self.participant(), Some(Provider::Remote(_)))
    }
    fn participant(&self) -> Option<&Provider> {
        self.shared.get()?.as_ref()
    }

    /// Open (creating if missing) the auth DB at `path`, apply the copied
    /// Banto migrations and install the initial session: the synthetic
    /// session while auth-disabled mode is on, otherwise none.
    pub async fn open(path: impl AsRef<Path>) -> Result<Self, AuthOpenError> {
        let db = Db::connect_sqlite(path).await?;
        migrate(&db).await?;
        let auth = Self {
            // Banto's wiring: `admin` (ignoring case) is reserved by the
            // service itself; SCADA registers no grant, so no other name.
            users: UsersService::new(db.clone())
                .with_reserved_usernames(ReservedUsernames::default())
                .with_permission_catalog(permission_catalog()),
            settings: SettingsService::new(db.clone()),
            audit: AuditLogService::new(db),
            shared: OnceLock::new(),
            operational: AtomicBool::new(false),
            slot: Mutex::new(AuthSlot::default()),
            language: Default::default(),
        };
        let config = auth.settings.auth_config().await?;
        auth.check_startup(&config).await?;
        if config.disabled {
            auth.lock().session = Some(local_session(config.disabled_role));
        }
        Ok(auth)
    }

    /// Banto v8.0.0's startup check for the desktop wiring (the admin
    /// template's `startup::check(&db, Wiring::Desktop)`, ADR-0034 §2/§4/§6),
    /// over this host's services: `UsersService::check_startup` and, when
    /// login is required, an administrator account that can log in. The
    /// template is not a dependency, so the two conditions are repeated
    /// here; the auth mode was already read strictly by the caller.
    async fn check_startup(&self, config: &AuthSettings) -> Result<(), AuthOpenError> {
        // A failed read (`Storage`: a lock, an I/O error) checked nothing and
        // stays `Auth`; only rows found inconsistent are `Refused`.
        self.users
            .check_startup()
            .await
            .map_err(|error| match error {
                BantoError::Storage(_) => AuthOpenError::Auth(error),
                other => AuthOpenError::Refused(other),
            })?;
        if !config.disabled && !self.users.has_admin().await? {
            return Err(AuthOpenError::Refused(BantoError::Other(
                "ログイン必須の設定なのに、ログインできる管理者のアカウントがありません。この DB は直接書き換えられた可能性があります"
                    .to_string(),
            )));
        }
        Ok(())
    }

    pub fn users(&self) -> &UsersService {
        &self.users
    }

    pub fn settings(&self) -> &SettingsService {
        &self.settings
    }

    pub fn audit(&self) -> &AuditLogService {
        &self.audit
    }

    /// The slot generation now, without re-validating.
    pub fn seq(&self) -> u64 {
        self.lock().seq
    }

    /// Re-validate the session against the auth DB (design §4).
    ///
    /// The auth mode is read first, whatever the slot holds, so the slot
    /// follows Banto's invariant `auth.disabled <=> AuthDisabledLocal` even
    /// when the settings were changed outside this host:
    ///
    /// - mode on: the synthetic session with the current `disabled_role`.
    ///   An account session (or an empty slot) is replaced by it.
    /// - mode off, `Account`: the row is re-read; gone, another `id`, or
    ///   another `auth_epoch` clears the session.
    /// - mode off, `AuthDisabledLocal`: the session is cleared.
    ///
    /// A read failure is `Err` and keeps the session (a DB hiccup must not
    /// log the user out). The lock is never held across an `.await`.
    ///
    /// If another check or command re-bound the slot while the store was
    /// read and the slot no longer matches what this call read, the check is
    /// repeated (at most [`SETTLE_ATTEMPTS`] times, then `Err` like a read
    /// failure). It never answers with a role this call did not read.
    pub async fn current(&self) -> Result<Option<CurrentSession>, BantoError> {
        for _ in 0..SETTLE_ATTEMPTS {
            let (cached, seq_at_entry) = {
                let slot = self.lock();
                (slot.session.clone(), slot.seq)
            };
            let fresh = self.read_source(cached.as_ref()).await?;
            if let Settled::Decided { current, .. } = self.settle(fresh, seq_at_entry) {
                return Ok(current);
            }
        }
        Err(BantoError::Other(
            "認証状態の確認が他の操作と競合しました".to_string(),
        ))
    }

    /// Save the auth-mode settings, then settle the slot to the new mode
    /// within the same call (design §5: an auth change ends the sessions it
    /// affects without waiting for the next check). A raw
    /// `settings().set_auth_config` is still caught by the next [`Self::current`].
    pub async fn set_auth_config(
        &self,
        config: &AuthSettings,
    ) -> Result<Option<CurrentSession>, BantoError> {
        self.settings.set_auth_config(config).await?;
        self.current().await
    }

    /// Whether `session` holds `permission` (O5). Recheck the issuer session or local DB on
    /// every call, so a revoked permission stops working on the next check
    /// without ending the session. Only an account holds one: the synthetic
    /// auth-disabled session holds none (SCADA does not use Banto's
    /// `auth.disabled_permissions`), whatever its role.
    pub async fn holds(
        &self,
        session: &DesktopSession,
        permission: &str,
    ) -> Result<bool, BantoError> {
        if self.shared_active() {
            let DesktopSession::Shared(s) = session else {
                return Ok(false);
            };
            if permission != EQUIPMENT_OPERATE {
                return Ok(false);
            }
            let current = self.current().await?;
            return Ok(
                matches!(current.map(|c|c.session),Some(DesktopSession::Shared(live)) if live.same_login(s) && live.operate),
            );
        }
        let DesktopSession::Account(identity) = session else {
            return Ok(false);
        };
        let Some(key) = PermissionKey::parse(permission) else {
            return Ok(false);
        };
        Ok(self.users.session_permissions(identity.id).await?.has(&key))
    }

    /// Whether `session` may operate equipment in operation: the writes and
    /// the tags ask this one rule (design `tagout-operator-identity.md` §2,
    /// [`scada_server::may_operate`]): a named role holding
    /// [`EQUIPMENT_OPERATE`], a guest or an unknown role never. Banto's
    /// local roles are all named; a shared-identity guest cannot log in,
    /// but the rule is asked of every session all the same.
    pub async fn may_operate(&self, session: &DesktopSession) -> Result<bool, BantoError> {
        let holds = self.holds(session, EQUIPMENT_OPERATE).await?;
        Ok(scada_server::may_operate(session.role().as_str(), holds))
    }

    /// Require a session with at least `min`. No session is `Unauthorized`;
    /// a lower role is `Forbidden` and recorded as `denied` (best effort).
    pub async fn require_role(
        &self,
        min: Role,
        resource: &str,
    ) -> Result<CurrentSession, BantoError> {
        match self.current().await? {
            Some(current) if current.session.role().at_least(min) => Ok(current),
            Some(current) => {
                self.record(
                    current.session.identity(),
                    "denied",
                    resource,
                    None,
                    None,
                    "denied",
                )
                .await;
                Err(BantoError::Forbidden)
            }
            None => Err(BantoError::Unauthorized),
        }
    }

    /// Verify the credentials and install an account session.
    pub async fn login(&self, username: &str, password: &str) -> Result<LoginOutcome, BantoError> {
        match self.verify_login(username, password).await? {
            Verified::Account {
                identity,
                seq_at_entry,
            } => self.install_verified(seq_at_entry, identity).await,
            Verified::Refused(outcome) => Ok(outcome),
        }
    }

    /// The first half of [`Self::login`]: check the mode and the credentials
    /// without writing the slot. The registry gate installs the result under
    /// its transition lock ([`Self::install_login`]), so a user switch does
    /// not overtake a registry command that validated the previous user.
    pub(crate) async fn verify_login(
        &self,
        username: &str,
        password: &str,
    ) -> Result<Verified, BantoError> {
        let seq_at_entry = self.seq();
        if self.shared_active() {
            let Some(provider) = self.participant() else {
                return Err(BantoError::Other(
                    "共通認証の参加設定を確認してください".into(),
                ));
            };
            return Ok(match provider.desktop_login(username, password).await {
                Some(session) => Verified::Account {
                    identity: DesktopSession::Shared(session),
                    seq_at_entry,
                },
                None => Verified::Refused(LoginOutcome::InvalidCredentials),
            });
        }
        if self.settings.auth_config().await?.disabled {
            return Ok(Verified::Refused(LoginOutcome::AuthDisabled));
        }
        let verified = self.users.verify(username, password).await?;
        // The mode may have been turned on while the password was checked.
        if self.settings.auth_config().await?.disabled {
            return Ok(Verified::Refused(LoginOutcome::AuthDisabled));
        }
        let Some(identity) = verified else {
            self.record_failed_login(username).await;
            return Ok(Verified::Refused(LoginOutcome::InvalidCredentials));
        };
        Ok(Verified::Account {
            identity: DesktopSession::Account(identity),
            seq_at_entry,
        })
    }

    /// Record credentials that were refused, best effort.
    pub(crate) async fn record_failed_login(&self, username: &str) {
        let bounded = bound_username_for_audit(username);
        self.audit
            .record(AuditEntry {
                actor_username: Some(&bounded),
                ..AuditEntry::by(None, "tauri", "login_failed", "auth", None, None, "failed")
            })
            .await;
    }

    /// The second half of [`Self::login`]: install what
    /// [`Self::verify_login`] verified, unless the slot moved since.
    pub(crate) async fn install_login(
        &self,
        seq_at_entry: u64,
        identity: DesktopSession,
    ) -> Result<LoginOutcome, BantoError> {
        self.install_verified(seq_at_entry, identity).await
    }

    /// `auth_resolve` (Banto's `resolve_body`): re-validate once and report
    /// which slot write the answer is about. `checked` is the generation
    /// read before the store; `current` the one after this call's settle
    /// (`checked + 1` when this call ended or re-bound the session). If
    /// another command re-bound the slot while the store was read, nothing
    /// is written and the answer is `stale` with no session.
    pub async fn resolve(&self) -> Result<Resolved, BantoError> {
        let (cached, checked) = {
            let slot = self.lock();
            (slot.session.clone(), slot.seq)
        };
        let fresh = self.read_source(cached.as_ref()).await?;
        Ok(match self.settle(fresh, checked) {
            // The generation this call decided at, not a later one another
            // command may have reached since.
            Settled::Decided {
                current,
                moved: false,
                seq,
            } => Resolved {
                session: current.map(|c| c.session),
                checked,
                current: seq,
                stale: false,
            },
            Settled::Decided { moved: true, .. } | Settled::Retry => Resolved {
                session: None,
                checked,
                current: self.seq(),
                stale: true,
            },
        })
    }

    /// `auth_change_password`: change the logged-in account's own password
    /// and return the slot generation after it. The change advances the
    /// account's `auth_epoch`, which ends its sessions; this session just
    /// proved the current password, so it is re-bound to the new epoch
    /// (advancing `seq`), unless the account changed in between (then it
    /// ends at the next check). The synthetic session owns no credentials
    /// (`Forbidden`). Only `Unauthorized` can follow a slot write (the
    /// initial check clearing a revoked session), as in Banto.
    pub async fn change_own_password(
        &self,
        current_password: &str,
        new_password: &str,
    ) -> Result<u64, BantoError> {
        let (identity, validated) = match self.current().await? {
            Some(CurrentSession {
                session: DesktopSession::Account(identity),
                seq,
            }) => (identity, seq),
            Some(_) => return Err(BantoError::Forbidden),
            None => return Err(BantoError::Unauthorized),
        };
        let new_epoch = self
            .users
            .change_password(&identity.username, current_password, new_password)
            .await?;
        let seq = self.rebind_after_password_change(&identity, validated, new_epoch);
        // Never the old or new password, nor a hash (Banto spec M14).
        self.record_ok(
            &identity,
            "password_change",
            "users",
            Some(&identity.id.to_string()),
            None,
        )
        .await;
        Ok(seq)
    }

    /// Install an account the caller has just verified or created (the
    /// operational transition, design §6 step 5), like a login.
    pub(crate) async fn adopt(&self, identity: UserIdentity) -> Result<LoginOutcome, BantoError> {
        let seq_at_entry = self.seq();
        self.install_verified(seq_at_entry, DesktopSession::Account(identity))
            .await
    }

    /// Install a verified account, then re-validate it before reporting
    /// success: the row read by `verify` may have been demoted, deleted or
    /// reset (or the mode turned on) while the password was checked. Such a
    /// session is cleared by that re-validation and reported `Superseded`.
    async fn install_verified(
        &self,
        seq_at_entry: u64,
        session: DesktopSession,
    ) -> Result<LoginOutcome, BantoError> {
        if self
            .compare_and_set(seq_at_entry, Some(session.clone()))
            .is_none()
        {
            return Ok(LoginOutcome::Superseded);
        }
        match self.current().await? {
            Some(current) if same_binding(&current.session, &session) => {
                self.record_ok(current.session.identity(), "login", "auth", None, None)
                    .await;
                Ok(LoginOutcome::LoggedIn(current))
            }
            _ => Ok(LoginOutcome::Superseded),
        }
    }

    /// End the account session and return the slot generation after it.
    /// A logout of an empty slot still advances `seq`, so a login that
    /// started before it can no longer install (Banto's rule). While
    /// auth-disabled mode keeps the synthetic session, logout is a no-op:
    /// the next check would install it again anyway.
    pub async fn logout(&self) -> u64 {
        let mut shared = None;
        let (ended, seq) = {
            let mut slot = self.lock();
            let ended = match slot.session.take() {
                Some(DesktopSession::Shared(s)) => {
                    slot.seq += 1;
                    shared = Some(s.clone());
                    Some(s.identity)
                }
                Some(DesktopSession::Account(identity)) => {
                    slot.seq += 1;
                    Some(identity)
                }
                Some(local @ DesktopSession::AuthDisabledLocal(_)) => {
                    slot.session = Some(local);
                    None
                }
                None => {
                    slot.seq += 1;
                    None
                }
            };
            (ended, slot.seq)
        };
        if let Some(s) = shared {
            s.logout().await;
        }
        if let Some(identity) = ended {
            self.record_ok(&identity, "logout", "auth", None, None)
                .await;
        }
        // The generation this logout set, not one a later login installed
        // while the audit entry was written.
        seq
    }

    /// Record a successful, actor-attributed event (best effort, Banto's
    /// `record`): a failed audit write never fails the operation.
    pub async fn record_ok(
        &self,
        actor: &UserIdentity,
        action: &str,
        resource: &str,
        entity_id: Option<&str>,
        detail: Option<serde_json::Value>,
    ) {
        self.record(actor, action, resource, entity_id, detail, "ok")
            .await;
    }

    /// Record an actor-attributed event with its `result` (`ok`, `denied`
    /// or `failed`), best effort like [`Self::record_ok`].
    pub async fn record(
        &self,
        actor: &UserIdentity,
        action: &str,
        resource: &str,
        entity_id: Option<&str>,
        detail: Option<serde_json::Value>,
        result: &str,
    ) {
        let actor = audit_actor(actor);
        self.audit
            .record(AuditEntry::by(
                Some(&actor),
                "tauri",
                action,
                resource,
                entity_id,
                detail,
                result,
            ))
            .await;
    }

    /// Record an actor-attributed start of something that may be cut off by
    /// the process ending. Not best effort: `false` when the row was not
    /// written, and then the caller must not start.
    pub async fn record_start(
        &self,
        actor: &UserIdentity,
        action: &str,
        resource: &str,
        entity_id: &str,
        detail: serde_json::Value,
    ) -> bool {
        let actor = audit_actor(actor);
        self.audit
            .try_record(AuditEntry::by(
                Some(&actor),
                "tauri",
                action,
                resource,
                Some(entity_id),
                Some(detail),
                "ok",
            ))
            .await
            .is_ok()
    }

    /// Move the session validated at `validated` to the account's new epoch
    /// after its own password change, and return the slot generation. Only
    /// that session: a logout and a new login of the same account meanwhile
    /// (same id and epoch, a later `seq`) is a session the change ends, so
    /// it is left for the next check to clear.
    fn rebind_after_password_change(
        &self,
        identity: &UserIdentity,
        validated: u64,
        new_epoch: i64,
    ) -> u64 {
        let mut slot = self.lock();
        if new_epoch == identity.auth_epoch + 1 && slot.seq == validated {
            if let Some(DesktopSession::Account(session)) = slot.session.as_mut() {
                if session.id == identity.id && session.auth_epoch == identity.auth_epoch {
                    session.auth_epoch = new_epoch;
                    slot.seq += 1;
                }
            }
        }
        slot.seq
    }

    async fn read_source(
        &self,
        cached: Option<&DesktopSession>,
    ) -> Result<Option<DesktopSession>, BantoError> {
        if self.shared_active() {
            return Ok(match (self.participant(), cached) {
                (Some(_), Some(DesktopSession::Shared(s))) => {
                    s.refresh().await.map(DesktopSession::Shared)
                }
                _ => None,
            });
        }
        let config = self.settings.auth_config().await?;
        if config.disabled {
            return Ok(Some(local_session(config.disabled_role)));
        }
        Ok(match cached {
            Some(DesktopSession::Account(identity)) => self
                .users
                .get_by_username(&identity.username)
                .await?
                .map(DesktopSession::Account),
            Some(DesktopSession::Shared(_) | DesktopSession::AuthDisabledLocal(_)) | None => None,
        })
    }

    /// Decide on `fresh` (read without the lock) against the slot as it is
    /// now. If another command re-bound the slot meanwhile, write nothing and
    /// keep the newer session only if `fresh` reports exactly its binding.
    ///
    /// Otherwise: the same binding is refreshed (`seq` advances only if the
    /// role changed); a synthetic `fresh` is installed over anything else; an
    /// account `fresh` of another binding clears the slot, so a session is
    /// never moved to the account's newest epoch on its behalf.
    fn settle(&self, fresh: Option<DesktopSession>, seq_at_entry: u64) -> Settled {
        let mut slot = self.lock();
        let same = match (slot.session.as_ref(), fresh.as_ref()) {
            (Some(now), Some(fresh)) => same_binding(now, fresh),
            _ => false,
        };
        if slot.seq != seq_at_entry {
            return match (slot.session.clone(), fresh) {
                (Some(session), Some(_)) if same => Settled::Decided {
                    current: Some(CurrentSession {
                        session,
                        seq: slot.seq,
                    }),
                    moved: true,
                    seq: slot.seq,
                },
                (None, None) => Settled::Decided {
                    current: None,
                    moved: true,
                    seq: slot.seq,
                },
                _ => Settled::Retry,
            };
        }
        let next = match fresh {
            Some(session) if same => {
                let role_changed =
                    slot.session.as_ref().map(DesktopSession::role) != Some(session.role());
                Some((session, role_changed))
            }
            Some(local @ DesktopSession::AuthDisabledLocal(_)) => Some((local, true)),
            Some(DesktopSession::Shared(_) | DesktopSession::Account(_)) | None => None,
        };
        let current = match next {
            Some((session, rebound)) => {
                if rebound {
                    slot.seq += 1;
                }
                slot.session = Some(session.clone());
                Some(CurrentSession {
                    session,
                    seq: slot.seq,
                })
            }
            None => {
                if slot.session.take().is_some() {
                    slot.seq += 1;
                }
                None
            }
        };
        Settled::Decided {
            current,
            moved: false,
            seq: slot.seq,
        }
    }

    /// Write `next` and advance `seq` only if `seq` is still `expected`.
    fn compare_and_set(&self, expected: u64, next: Option<DesktopSession>) -> Option<u64> {
        let mut slot = self.lock();
        if slot.seq != expected {
            return None;
        }
        slot.session = next;
        slot.seq += 1;
        Some(slot.seq)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, AuthSlot> {
        self.slot.lock().expect("auth slot mutex poisoned")
    }
}

/// Banto admin-template's SQLite migrations 0002-0017 without config drafts (0016), the demo
/// `items` (0001, 0009, 0011) and attachments (0006), copied verbatim so their
/// checksums match Banto's. 0017 adds the account UID to new audit rows.
/// 0010 adds the audit record-scope columns that
/// `AuditLogService`'s `recordResource` / `recordId` filters read; 0012 adds
/// the `users.version` column `UsersService` selects since Banto v7.4.0;
/// 0013 adds the `user_permissions` table the user update reads since Banto
/// v7.7.0 (SCADA registers `scada.equipment.operate`, O5). 0014 adds Banto
/// v8.0.0's `ui_settings` table and the built-in `admin` row; 0015 writes the
/// auth mode of a new DB (no login, role Admin). v8.0.0 rewrote 0003 / 0005 in
/// place, so an auth DB created before it fails the checksum here
/// ([`AuthOpenError::Outdated`]; there is no data migration).
async fn migrate(db: &Db) -> Result<(), AuthOpenError> {
    let pool = db
        .as_sqlite()
        .ok_or_else(|| BantoError::Storage("auth DB must be SQLite".to_string()))?;
    sqlx::migrate!("./migrations-sqlite")
        .run(pool)
        .await
        .map_err(|error| match error {
            sqlx::migrate::MigrateError::VersionMismatch(_)
            | sqlx::migrate::MigrateError::VersionMissing(_) => AuthOpenError::Outdated,
            other => AuthOpenError::Auth(BantoError::Storage(other.to_string())),
        })
}

fn local_session(role: Role) -> DesktopSession {
    DesktopSession::AuthDisabledLocal(UserIdentity {
        id: LOCAL_SESSION_ID,
        username: LOCAL_USERNAME.to_string(),
        display_name: String::new(),
        role,
        auth_epoch: 0,
        account_uid: None,
    })
}

/// The audit actor of `identity` (Banto v8.0.0's `actor_id` / `actor_kind`).
/// An account (it has an `account_uid`) is Banto's account actor. A
/// synthetic identity the host made itself (the auth-disabled `local`
/// session, the shutdown's `host:shutdown`) has no `users` row: no
/// `actor_id`, and its username, the channel's own word, is the kind. The
/// auth-disabled session therefore stays `local` in `actor_username` (Banto's
/// template attributes it to the built-in `admin` row instead; not adopted
/// while the auth design is deferred).
fn audit_actor(identity: &UserIdentity) -> AuditActor {
    if let Some(uid) = identity.account_uid.as_deref() {
        if identity.id == SHARED_SESSION_ID {
            return AuditActor::shared_account(&identity.username, uid, identity.role.as_str());
        }
        return AuditActor::account(
            &identity.username,
            identity.id,
            Some(uid),
            identity.role.as_str(),
        );
    }
    AuditActor {
        username: identity.username.clone(),
        id: None,
        role: identity.role.as_str().to_string(),
        kind: identity.username.clone(),
        uid: None,
    }
}

fn same_binding(a: &DesktopSession, b: &DesktopSession) -> bool {
    match (a, b) {
        (DesktopSession::Shared(a), DesktopSession::Shared(b)) => a.same_login(b),
        (DesktopSession::Account(a), DesktopSession::Account(b)) => {
            a.id == b.id && a.auth_epoch == b.auth_epoch
        }
        // The synthetic session has no epoch: its role is its binding.
        (DesktopSession::AuthDisabledLocal(a), DesktopSession::AuthDisabledLocal(b)) => {
            a.role == b.role
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests;
