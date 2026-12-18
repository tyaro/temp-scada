//! The terminal's check of who places and removes tags (design
//! `tagout-operator-identity.md` §3, §4, PR 3b), before its server is asked.
//!
//! - Development / initial setup: no login; the server records nobody
//!   logged in (a server with the shared identity still refuses a shared
//!   terminal then, §3).
//! - Operation: a logged-in user of a named role holding
//!   `scada.equipment.operate` ([`crate::auth::HostAuth::may_operate`], the
//!   rule the writes share). A guest or an unknown role is refused even with
//!   the permission. Refused here, nothing is sent and nothing recorded.
//! - Moving between phases, or an auth that cannot answer within
//!   [`TAG_CHECK_BOUND`]: refused (`auth_unavailable`).
//!
//! The order (§4):
//!
//! - The server's terminal: the check at the entry; the server's write gate
//!   waited for outside the auth's transition lock ([`scada_server::TagTurn`]);
//!   then, under the transition lock, the same phase, session, role and
//!   permission checked again and the change recorded before the lock is
//!   released. Taking the lock and the check again share one
//!   [`TAG_CHECK_BOUND`]: an auth change holding the lock longer refuses
//!   the tag (`auth_unavailable`) and releases the write gate. The lock order is the server's host, the write gate, the
//!   auth; the writes release the auth's lock before they wait for the gate,
//!   so the order is never reversed.
//! - A shared terminal: the check at the entry, the same checked again
//!   under the transition lock just before the request is handed to the
//!   connection, and the lock held until it has been (the proof in
//!   `X-Scada-Desktop`, or the statement of the user when its server has no
//!   shared identity), never while the answer is awaited. A logout is
//!   either before the check again (nothing sent) or after the send
//!   started. The
//!   server checks the proof again under its gate; a statement it cannot
//!   check (a logout here after the send is not seen there).
use scada_server::{
    ClaimedUser, EquipmentTag, ErrorCode, PlaceTag, RemoveTag, ServerError, TagOperator, TagUser,
    TagUserSource, TerminalClient, TAG_CHECK_BOUND,
};

use crate::auth::{CurrentSession, DesktopSession};
use crate::auth_phase::{AuthHost, AuthPhase, PhaseGuard};

/// A tag operation of the terminal.
#[derive(Debug, Clone)]
pub enum TagChange {
    Place(PlaceTag),
    Remove(RemoveTag),
}

/// Who the entry admitted, compared again under the transition lock.
#[derive(Debug, Clone, PartialEq)]
struct Admitted {
    phase: AuthPhase,
    /// `None` in development / initial setup (no login asked).
    session: Option<CurrentSession>,
}

/// The key of who places and removes tags (design §7): [`operator_key`] of
/// nobody logged in (development / initial setup, or no session).
pub const NO_OPERATOR_KEY: &str = "none";

/// The opaque key of the user a tag operation would be made as, for the tag
/// dialog to hand back as the user it showed (`auth_resolve`'s
/// `operatorKey`, design §7). Built from the recorded user's source and id
/// ([`DesktopSession::tag_user`]), never the name: a renamed user keeps it.
/// Auth-disabled mode and no session are [`NO_OPERATOR_KEY`]. Not a proof:
/// it only tells whether the user the entry admits is the one the dialog
/// showed; every other check stays.
pub fn operator_key(session: Option<&DesktopSession>) -> String {
    let Some(user) = session.map(DesktopSession::tag_user) else {
        return NO_OPERATOR_KEY.to_owned();
    };
    let source = match user.source() {
        TagUserSource::None => return NO_OPERATOR_KEY.to_owned(),
        TagUserSource::Verified => "verified",
        TagUserSource::Local => "local",
        TagUserSource::Claimed => "claimed",
    };
    format!("{source}:{}", user.id().unwrap_or_default())
}

/// Places or removes a tag through `client`, as the user `auth` has now
/// (see the module). `auth` is `None` when the host has no auth.
/// `expected` is the [`operator_key`] the tag dialog showed when it opened:
/// another user admitted now (a login changed before the screen caught up)
/// is refused `alarm_session_expired`, nothing sent and nothing recorded.
pub async fn change_tag(
    auth: Option<&AuthHost>,
    client: &TerminalClient,
    change: TagChange,
    expected: &str,
) -> Result<EquipmentTag, ServerError> {
    let auth = auth.ok_or_else(auth_unavailable)?;
    let embedded = matches!(client, TerminalClient::Embedded(_));
    let admitted = bounded(admit(auth, expected)).await?;
    let operator = operator(&admitted, embedded)?;
    match client {
        TerminalClient::Embedded(in_process) => {
            // Waited for outside the transition lock: the write holding the
            // gate may wait for its Hub.
            let turn = in_process.tag_turn().await?;
            // The transition lock and the check again within one bound: an
            // auth change holding the lock while it waits for its database
            // or credentials must not hold the write gate past it. Out of
            // time, nothing is changed and the gate is released with
            // `turn` (`auth_unavailable`).
            let gate = locked(auth, &admitted).await?;
            let user = match &operator {
                TagOperator::Host(user) => user.clone(),
                _ => TagUser::unauthenticated(),
            };
            let done = match &change {
                TagChange::Place(request) => turn.place(request, &user),
                TagChange::Remove(request) => turn.remove(request, &user),
            };
            drop(gate);
            done
        }
        TerminalClient::Shared(http) => {
            // The lock taken and the check made again just before the
            // request is handed to the connection, held until it has been
            // (a logout either refuses the send or comes after it started),
            // and released before the answer is awaited.
            let start = locked(auth, &admitted);
            match &change {
                TagChange::Place(request) => {
                    http.place_tag_started(request, &operator, start).await
                }
                TagChange::Remove(request) => {
                    http.remove_tag_started(request, &operator, start).await
                }
            }
        }
    }
}

/// The transition lock taken and the admitted user checked again under it,
/// both within [`TAG_CHECK_BOUND`]; the lock is returned held.
async fn locked<'a>(
    auth: &'a AuthHost,
    admitted: &Admitted,
) -> Result<PhaseGuard<'a>, ServerError> {
    bounded(async {
        let gate = auth.gate().await;
        recheck(gate.phase(), auth, admitted).await?;
        Ok(gate)
    })
    .await
}

/// The checks of the entry: the phase, the user the dialog showed
/// (`expected`), then in operation whether the session may operate. The
/// check again under the lock ([`recheck`]) compares the same session, so
/// it is still the user expected.
async fn admit(auth: &AuthHost, expected: &str) -> Result<Admitted, ServerError> {
    let phase = auth.phase().await;
    match phase {
        AuthPhase::Initializing => {
            // No login asked: nobody, as the dialog shows it.
            if expected != NO_OPERATOR_KEY {
                return Err(operator_changed());
            }
            Ok(Admitted {
                phase,
                session: None,
            })
        }
        AuthPhase::Operational => {
            let session = auth
                .auth()
                .current()
                .await
                .map_err(|_| auth_unavailable())?;
            if operator_key(session.as_ref().map(|current| &current.session)) != expected {
                return Err(operator_changed());
            }
            operates(auth, session.as_ref()).await?;
            Ok(Admitted { phase, session })
        }
        AuthPhase::Bootstrapping | AuthPhase::Transitioning => Err(auth_unavailable()),
    }
}

/// Under the transition lock: the same phase and session as admitted, and
/// still allowed to operate.
async fn recheck(
    phase: AuthPhase,
    auth: &AuthHost,
    admitted: &Admitted,
) -> Result<(), ServerError> {
    if phase != admitted.phase {
        return Err(session_expired());
    }
    if phase != AuthPhase::Operational {
        return Ok(());
    }
    match auth.auth().current().await {
        Ok(session) if session == admitted.session => {}
        Ok(_) => return Err(session_expired()),
        Err(_) => return Err(auth_unavailable()),
    }
    operates(auth, admitted.session.as_ref()).await
}

/// Whether `session` may place and remove tags in operation.
async fn operates(auth: &AuthHost, session: Option<&CurrentSession>) -> Result<(), ServerError> {
    let current = session.ok_or_else(permission_denied)?;
    match auth.auth().may_operate(&current.session).await {
        Ok(true) => Ok(()),
        Ok(false) => Err(permission_denied()),
        Err(_) => Err(auth_unavailable()),
    }
}

/// Who the request names: on the server's PC the user checked here; on a
/// shared terminal the shared identity's proof, or the local user stated.
fn operator(admitted: &Admitted, embedded: bool) -> Result<TagOperator, ServerError> {
    let Some(current) = &admitted.session else {
        return Ok(TagOperator::Unauthenticated);
    };
    if embedded {
        return Ok(TagOperator::Host(current.session.tag_user()));
    }
    match &current.session {
        DesktopSession::Shared(session) => session
            .handle()
            .map(TagOperator::Desktop)
            .ok_or_else(auth_unavailable),
        DesktopSession::Account(identity) => Ok(TagOperator::Claimed(ClaimedUser {
            name: identity.username.clone(),
            user_id: identity.id,
        })),
        DesktopSession::AuthDisabledLocal(_) => Err(permission_denied()),
    }
}

async fn bounded<T>(
    check: impl std::future::Future<Output = Result<T, ServerError>>,
) -> Result<T, ServerError> {
    tokio::time::timeout(TAG_CHECK_BOUND, check)
        .await
        .unwrap_or_else(|_| Err(auth_unavailable()))
}

fn permission_denied() -> ServerError {
    ServerError::new(
        ErrorCode::AlarmPermissionDenied,
        "placing or removing a tag needs a logged-in user holding the equipment operation permission",
    )
}

fn session_expired() -> ServerError {
    ServerError::new(
        ErrorCode::AlarmSessionExpired,
        "the login changed while the tag operation waited; nothing was changed",
    )
}

fn operator_changed() -> ServerError {
    ServerError::new(
        ErrorCode::AlarmSessionExpired,
        "the login is not the user the tag dialog showed; nothing was changed",
    )
}

fn auth_unavailable() -> ServerError {
    ServerError::new(
        ErrorCode::AuthUnavailable,
        "the user could not be checked; no tag was changed",
    )
}
