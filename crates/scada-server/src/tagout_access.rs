//! Who places and removes tags (design `tagout-operator-identity.md` §3, §4,
//! PR 3b), and the check shared with the equipment writes.
//!
//! - [`may_operate`]: the one rule of an equipment operation in operation,
//!   for writes and tags alike: a named role (Admin, Editor, Viewer; a guest
//!   or an unknown role never) holding `scada.equipment.operate`.
//! - The server's terminal checks its user in its own host and records it
//!   through [`TagTurn`]: the write gate first, then the host's auth lock,
//!   then the change, so the lock order is the server's host, the write gate,
//!   the auth (§4).
//! - A shared terminal asks over HTTP with a [`TagOperator`]: its shared
//!   identity's proof (`X-Scada-Desktop`), checked here before and again
//!   under the write gate, each within [`TAG_CHECK_BOUND`]; or, when the
//!   server has no shared identity, what the terminal states
//!   ([`ClaimedUser`]). A server with the shared identity (or a broken
//!   enrollment) refuses a statement and a request without a proof.
//!
//! Refusals of the server are recorded as `refused` with the user only when
//! verified (`未ログイン` otherwise); a request of the wrong form or an
//! unknown terminal key is not recorded (§5). A proof matched but refused
//! for its role or permission keeps its verified user; a statement is never
//! verified, so its refusal is `未ログイン`.
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::ack_access::desktop::Handle;
use crate::alarm_server::session::{permission_denied, session_expired};
use crate::api::{ServerPhase, StateChange};
use crate::core::Shared;
use crate::error::{ErrorCode, ServerError};
use crate::ids::TerminalId;
use crate::relay::GatePass;
use crate::tagout::{Caller, EquipmentTag, PlaceTag, RemoveTag, TagUser};

/// The bound of one check of the user of a tag operation (§4): past it the
/// operation is refused `auth_unavailable` and the write gate released.
pub const TAG_CHECK_BOUND: Duration = Duration::from_secs(5);

/// The field of a tag request's body carrying a [`ClaimedUser`]. An older
/// server refuses the unknown field, so a statement is never recorded as
/// nobody logged in (§6).
pub(crate) const CLAIMED_BY: &str = "claimedBy";

/// Whether a user may operate equipment in operation (§2, access policy O5):
/// a named role holding `scada.equipment.operate`. A guest, or a role this
/// version does not know, is refused even with the permission. The writes
/// and the tags of both the server and the hosts ask this.
pub fn may_operate(role: &str, operate: bool) -> bool {
    operate && matches!(role, "admin" | "editor" | "viewer")
}

/// The user a shared terminal without the shared identity states (§4): its
/// name and the row id of the user on that terminal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaimedUser {
    pub name: String,
    pub user_id: i64,
}

/// Who asks for a tag operation. Every entry takes one, so no operation
/// passes as nobody logged in by omission (§4).
#[derive(Debug, Clone, PartialEq)]
pub enum TagOperator {
    /// Nobody logged in: development / initial setup.
    Unauthenticated,
    /// The user the host of the server's PC checked (in process only).
    Host(TagUser),
    /// A shared terminal's shared-identity login, checked by the server.
    Desktop(Handle),
    /// What a shared terminal without the shared identity states.
    Claimed(ClaimedUser),
}

/// A tag operation of a request.
#[derive(Debug, Clone, Copy)]
pub(crate) enum TagChange<'a> {
    Place(&'a PlaceTag),
    Remove(&'a RemoveTag),
}

/// The write gate held for one tag operation of an in-process caller (the
/// server's terminal): after the write holding the gate, before every
/// waiting write. The caller checks its user again after taking it, then
/// records with [`Self::place`] or [`Self::remove`] without waiting.
pub struct TagTurn {
    shared: Arc<Shared>,
    caller: Caller,
    _pass: GatePass,
}

impl std::fmt::Debug for TagTurn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TagTurn").finish_non_exhaustive()
    }
}

impl TagTurn {
    /// Places the tag as `user`, whom the caller's host checked.
    pub fn place(self, request: &PlaceTag, user: &TagUser) -> Result<EquipmentTag, ServerError> {
        self.shared
            .record_tag_change(&self.caller, TagChange::Place(request), user)
    }

    /// Removes the tag as `user`, whom the caller's host checked.
    pub fn remove(self, request: &RemoveTag, user: &TagUser) -> Result<EquipmentTag, ServerError> {
        self.shared
            .record_tag_change(&self.caller, TagChange::Remove(request), user)
    }
}

/// The phase a tag operation records (§5): operation when a login was asked
/// for (or given), development / initial setup otherwise.
fn recorded_phase(login: bool) -> ServerPhase {
    if login {
        ServerPhase::Operational
    } else {
        ServerPhase::Commissioning
    }
}

/// A refusal of the user of a tag operation, with the user recorded on its
/// `refused` row (§5): the verified user when the proof matched, nobody
/// logged in otherwise.
struct Refused {
    error: ServerError,
    user: Box<TagUser>,
}

impl Refused {
    /// Refused before (or without) a matched proof.
    fn unverified(error: ServerError) -> Self {
        Self {
            error,
            user: Box::new(TagUser::unauthenticated()),
        }
    }
}

fn auth_unavailable() -> ServerError {
    ServerError::new(
        ErrorCode::AuthUnavailable,
        "the user of the tag operation could not be checked in time; no tag was changed",
    )
}

/// The SHA-256 of the issuer, a zero byte and the subject: how the owners
/// of records and the verified users of tags are named.
fn binding(issuer: &str, sub: &str) -> [u8; 32] {
    Sha256::new()
        .chain_update(issuer.as_bytes())
        .chain_update([0])
        .chain_update(sub.as_bytes())
        .finalize()
        .into()
}

impl Shared {
    /// The write gate for a tag operation of `caller`, refused early for a
    /// terminal that is not active.
    pub(crate) async fn tag_turn_of(
        self: &Arc<Self>,
        caller: Caller,
    ) -> Result<TagTurn, ServerError> {
        self.tag_terminal(&caller)?;
        let pass = self.tag_turn().await;
        Ok(TagTurn {
            shared: Arc::clone(self),
            caller,
            _pass: pass,
        })
    }

    /// Records a tag operation as `user`. The caller holds the write gate.
    fn record_tag_change(
        &self,
        caller: &Caller,
        change: TagChange<'_>,
        user: &TagUser,
    ) -> Result<EquipmentTag, ServerError> {
        // Checked again under the gate: a terminal revoked (or a core
        // stopped) while waiting changes no tag.
        self.running()?;
        let terminal = self.tag_terminal(caller)?;
        let phase = recorded_phase(user.id().is_some());
        let mut tagout = self.open_tagout()?;
        match change {
            TagChange::Place(request) => {
                let tag = tagout.place(request, user, phase, &terminal)?;
                let _ = self.change(StateChange::TagPlaced {
                    tag: Box::new(tag.clone()),
                });
                Ok(tag)
            }
            TagChange::Remove(request) => {
                let tag = tagout.remove(request, user, phase, &terminal)?;
                let _ = self.change(StateChange::TagRemoved { tag_id: tag.id });
                Ok(tag)
            }
        }
    }

    /// Records a refusal of the server as `refused.user` (§5) and returns
    /// its error.
    fn refuse_tag_change(
        &self,
        caller: &Caller,
        change: TagChange<'_>,
        phase: ServerPhase,
        refused: Refused,
    ) -> ServerError {
        let Refused { error, user } = refused;
        let user = *user;
        let terminal = match self.tag_terminal(caller) {
            Ok(terminal) => terminal,
            Err(unknown) => return unknown,
        };
        let mut tagout = match self.open_tagout() {
            Ok(tagout) => tagout,
            Err(stopped) => return stopped,
        };
        match change {
            TagChange::Place(request) => {
                tagout.refuse_place(request, &user, phase, &terminal, error)
            }
            TagChange::Remove(request) => {
                tagout.refuse_remove(request, &user, phase, &terminal, error)
            }
        }
    }

    /// A tag operation of a registered terminal over HTTP (§4): the proof or
    /// the statement checked before and again under the write gate.
    pub(crate) async fn terminal_tag_change(
        self: &Arc<Self>,
        id: TerminalId,
        change: TagChange<'_>,
        operator: &TagOperator,
    ) -> Result<EquipmentTag, ServerError> {
        let caller = Caller::Terminal(id);
        self.tag_terminal(&caller)?;
        if let TagOperator::Claimed(claimed) = operator {
            if !crate::ack_access::label(&claimed.name) {
                return Err(ServerError::new(
                    ErrorCode::InvalidRequest,
                    "the stated user's name is not a name",
                ));
            }
        }
        let login = self.ack_access.enabled() || *operator != TagOperator::Unauthenticated;
        let phase = recorded_phase(login);
        let first = match self.tag_operator(id, operator).await {
            Ok(user) => user,
            Err(refused) => return Err(self.refuse_tag_change(&caller, change, phase, refused)),
        };
        let turn = self.tag_turn_of(caller.clone()).await?;
        // Checked again under the gate (§4-5): a logout, a demotion, a
        // revoked permission or another user while waiting changes nothing.
        // Refused for the role or the permission, the row names the user
        // the proof matched this time. Another person now (the proof's
        // owner changed) is recorded as not verified: neither the first
        // user, whose login it no longer is, nor the second, who did not
        // ask, is known to be the one asking.
        let again = match self.tag_operator(id, operator).await {
            Ok(user) if user.is_same_person(&first) => Ok(user),
            Ok(_) => Err(Refused::unverified(session_expired())),
            Err(refused) if refused.user.is_same_person(&first) => Err(refused),
            Err(refused) => Err(Refused::unverified(refused.error)),
        };
        let again = match again {
            Ok(user) => user,
            Err(refused) => return Err(self.refuse_tag_change(&caller, change, phase, refused)),
        };
        // Just before the record, without waiting: the proof is still the
        // terminal's current login (§4-6). One that ended is no proof of
        // who asks now: recorded as not verified.
        if let TagOperator::Desktop(handle) = operator {
            if !self.ack_access.desktop_current(id, handle) {
                return Err(self.refuse_tag_change(
                    &caller,
                    change,
                    phase,
                    Refused::unverified(session_expired()),
                ));
            }
        }
        turn.shared.record_tag_change(&caller, change, &again)
    }

    /// The user of `operator` now. The proof is checked with the issuer
    /// within [`TAG_CHECK_BOUND`]. A refusal after the proof matched (the
    /// role, the permission) carries the verified user; any other carries
    /// nobody logged in.
    async fn tag_operator(
        &self,
        id: TerminalId,
        operator: &TagOperator,
    ) -> Result<TagUser, Refused> {
        let login = self.ack_access.enabled();
        match operator {
            TagOperator::Desktop(handle) => {
                let checked = tokio::time::timeout(
                    TAG_CHECK_BOUND,
                    self.ack_access.desktop_person(self, id, handle),
                )
                .await
                .map_err(|_| Refused::unverified(auth_unavailable()))?
                .map_err(Refused::unverified)?;
                let user =
                    TagUser::verified(checked.username, &binding(&checked.issuer, &checked.sub));
                if !may_operate(&checked.role, checked.operate) {
                    return Err(Refused {
                        error: permission_denied(),
                        user: Box::new(user),
                    });
                }
                Ok(user)
            }
            // A server with the shared identity believes no statement and
            // asks every shared terminal for a proof (§3, §6). The stated
            // user is not verified, so the refusal names nobody (§5).
            TagOperator::Claimed(_) | TagOperator::Unauthenticated if login => {
                Err(Refused::unverified(permission_denied()))
            }
            TagOperator::Claimed(claimed) => {
                Ok(TagUser::claimed(claimed.name.clone(), id, claimed.user_id))
            }
            TagOperator::Unauthenticated => Ok(TagUser::unauthenticated()),
            TagOperator::Host(_) => Err(Refused::unverified(ServerError::new(
                ErrorCode::InvalidRequest,
                "a host-checked user is not accepted from a terminal",
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::may_operate;

    #[test]
    fn only_a_named_role_holding_the_permission_operates() {
        for role in ["admin", "editor", "viewer"] {
            assert!(may_operate(role, true), "{role}");
            assert!(!may_operate(role, false), "{role}");
        }
        for role in ["guest", "operator", "", "Admin"] {
            assert!(!may_operate(role, true), "{role}");
        }
    }
}
