//! Equipment tag-out (#315 T1, design `docs/design/runtime/equipment-tagout.md`
//! §5, §6 and its T1 notes).
//!
//! The server keeps the tags placed now (`equipment_tags`) and their history
//! (`tag_events`) in `tagout.db` in the profile directory. A terminal places
//! a tag with what its host resolved from its applied Project: the
//! equipment's id and code, and the external names its writable slots
//! resolve to (the targets). The server records that statement of a
//! registered terminal; it does not hold the Project (2026-12-07 owner).
//!
//! Whether a write may be sent ([`Tagout::check_write`]) matches a tag by
//! the equipment id in the same Project *or* by any of its targets, in any
//! Project (#478 owner: a rebuilt equipment or another equipment naming the
//! same target is stopped too).
//!
//! When the tag state cannot be trusted the server answers `tag_unknown`
//! to the write check (fail closed, design §6, #478 owner):
//!
//! - `tagout.db` cannot be read: [`TagoutState::Unavailable`]; the file is
//!   never overwritten.
//! - `tagout.db` is missing although the server had one (the revision file
//!   `tagout.revision` exists), its revision is older than the revision file
//!   (an older backup was restored), or the two do not agree otherwise (the
//!   revision file is missing or behind): [`TagoutState::NeedsReconcile`]
//!   until an operator records that the tags were reconciled with the site.
//!
//! Every change of the tags stores its new revision in the revision file
//! *before* it commits to the database (#488 owner): a change whose revision
//! cannot be stored is not made, so the file is never behind the database.
//! A commit that fails after the file was stored leaves the file ahead,
//! which the next start takes for a restore (the safe side). The next
//! revision always follows the larger of the two, so a reconciliation never
//! moves the revision back.
//!
//! A first install (neither file) starts ready. Restoring `tagout.db` and
//! `tagout.revision` together from one older backup makes them agree, which
//! cannot be detected (#490 owner). The restore entry closes that: the
//! restore marker `tagout.restore` in the profile directory
//! ([`TAGOUT_RESTORE_MARKER`]) makes the store
//! [`TagoutState::NeedsReconcile`] (`restored`) whenever it opens, whatever
//! the two files say, until a reconciliation is recorded, which removes the
//! marker. The server's terminal writes the marker before the restore
//! (`ServerCore::mark_tagout_restore`, which also stores the pending state
//! in the database it has now); a restore that replaced the whole profile
//! directory, or one without the server, creates the empty file by hand
//! before the server starts (design §6).

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::api::ServerPhase;
use crate::error::{ErrorCode, ServerError};
use crate::ids::{TagId, TerminalId};
use crate::profile::write_atomically;

/// The tag-out database in the profile directory.
pub const TAGOUT_DB: &str = "tagout.db";
/// The last revision the server stored, beside the database. A database
/// older than this was restored from a backup.
pub const TAGOUT_REVISION_FILE: &str = "tagout.revision";
const TAGOUT_REVISION_TMP: &str = "tagout.revision.tmp";
/// The restore marker: while it is in the profile directory the tags need
/// a reconciliation, whatever `tagout.db` and `tagout.revision` say (#490
/// owner). Its content is not read; an empty file is enough.
pub const TAGOUT_RESTORE_MARKER: &str = "tagout.restore";
const TAGOUT_RESTORE_TMP: &str = "tagout.restore.tmp";
/// The schema of `tagout.db`. 2 added who the users are (design
/// `tagout-operator-identity.md` §5); a database of 1 is moved to 2 when it
/// opens ([`migrate_from_1`]).
const SCHEMA_VERSION: i64 = 2;

/// The longest reason of a tag or of its removal (design §6).
pub const MAX_TAG_REASON_CHARS: usize = 200;
/// The longest Project id, equipment id or code, or target accepted.
pub const MAX_TAG_FIELD_CHARS: usize = 256;
/// The most targets one tag holds.
pub const MAX_TAG_TARGETS: usize = 256;
/// The most history rows one request returns (T1b): a terminal pages no
/// further than this.
pub const MAX_TAG_HISTORY_ROWS: u32 = 1000;
/// The user recorded while the server cannot verify users (design §3-7 of
/// the core: only the commissioning phase places and removes tags).
pub const UNAUTHENTICATED_USER: &str = "未ログイン";
/// The terminal name recorded for the terminal that embeds the server.
pub const EMBEDDED_TERMINAL_NAME: &str = "server の端末";
/// The terminal name recorded for an automation's write (S10b A2-2): the
/// server itself, with no terminal key and no user a terminal claims.
pub const AUTOMATION_TERMINAL_NAME: &str = "自動";

/// How the user of a tag operation was established (design
/// `tagout-operator-identity.md` §5). A peer that sends no source is read
/// as [`TagUserSource::None`] (an older version, §6).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TagUserSource {
    /// Nobody logged in.
    #[default]
    None,
    /// A shared-identity user: proved to the server, or the shared identity
    /// of the PC running the server.
    Verified,
    /// A local account of the PC running the server.
    Local,
    /// What a shared terminal without the shared identity stated: the server
    /// did not check the user.
    Claimed,
}

impl TagUserSource {
    fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Verified => "verified",
            Self::Local => "local",
            Self::Claimed => "claimed",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "none" => Self::None,
            "verified" => Self::Verified,
            "local" => Self::Local,
            "claimed" => Self::Claimed,
            _ => return None,
        })
    }
}

/// The user of a tag operation: the name recorded and shown, and who it is.
/// Whether two are the same person goes by the source and the id, never by
/// the name ([`TagUser::is_same_person`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagUser {
    name: String,
    source: TagUserSource,
    /// `None` exactly when the source is [`TagUserSource::None`].
    id: Option<String>,
}

impl TagUser {
    /// Nobody logged in ([`UNAUTHENTICATED_USER`]).
    pub fn unauthenticated() -> Self {
        Self {
            name: UNAUTHENTICATED_USER.to_owned(),
            source: TagUserSource::None,
            id: None,
        }
    }

    /// A shared-identity user. `binding` is the SHA-256 of the issuer id, a
    /// zero byte and the subject, as the owners of records are named
    /// (access policy, shared identity).
    pub fn verified(name: impl Into<String>, binding: &[u8; 32]) -> Self {
        Self {
            name: name.into(),
            source: TagUserSource::Verified,
            id: Some(binding.iter().map(|b| format!("{b:02x}")).collect()),
        }
    }

    /// A local account of the PC running the server, by its row id.
    pub fn local(name: impl Into<String>, row_id: impl std::fmt::Display) -> Self {
        Self {
            name: name.into(),
            source: TagUserSource::Local,
            id: Some(row_id.to_string()),
        }
    }

    /// The user a shared terminal stated: its registration and the row id of
    /// the user on that terminal.
    pub fn claimed(
        name: impl Into<String>,
        terminal: TerminalId,
        row_id: impl std::fmt::Display,
    ) -> Self {
        Self {
            name: name.into(),
            source: TagUserSource::Claimed,
            id: Some(format!("{terminal}/{row_id}")),
        }
    }

    /// Reads a stored or received user. A source without an id (or the
    /// other way round) is not a user the server records.
    fn from_parts(name: String, source: TagUserSource, id: Option<String>) -> Option<Self> {
        ((source == TagUserSource::None) == id.is_none()).then_some(Self { name, source, id })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn source(&self) -> TagUserSource {
        self.source
    }

    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// Whether `self` and `other` are the same person (design §5): the same
    /// source and id. Two operations without a login count as the same (the
    /// reason stays optional, as before); a login never matches no login,
    /// and the names are not compared (two people may share a name, and a
    /// name may change).
    pub fn is_same_person(&self, other: &TagUser) -> bool {
        self.source == other.source && self.id == other.id
    }
}

/// Who asks: the terminal embedding the server, or a registered terminal
/// (its id from its key).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Caller {
    Embedded,
    Terminal(TerminalId),
}

/// The terminal a tag was placed from, as named when it was placed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagTerminal {
    /// Absent for the terminal embedding the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<TerminalId>,
    pub name: String,
}

/// A tag placed now (`equipment_tags`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EquipmentTag {
    pub id: TagId,
    pub project_id: String,
    pub equipment_id: String,
    /// The equipment code when placed, for display.
    pub equipment_code: String,
    /// The name of the user who placed it ([`TagUser::name`]).
    pub placed_by: String,
    #[serde(default)]
    pub placed_by_source: TagUserSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placed_by_id: Option<String>,
    pub placed_at_ms: u64,
    pub placed_from: TagTerminal,
    pub reason: String,
    /// The external names the equipment's writable slots resolved to when
    /// placed, as stated by the placing terminal.
    pub targets: Vec<String>,
}

impl EquipmentTag {
    /// The user who placed it. A source and id that do not go together (from
    /// a peer) read as nobody logged in, which never matches a login.
    pub fn placed_by_user(&self) -> TagUser {
        TagUser::from_parts(
            self.placed_by.clone(),
            self.placed_by_source,
            self.placed_by_id.clone(),
        )
        .unwrap_or_else(|| TagUser {
            name: self.placed_by.clone(),
            source: TagUserSource::None,
            id: None,
        })
    }
}

/// Whether the tag state can be trusted for the write check.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum TagoutState {
    #[default]
    Ready,
    /// The tags may have been lost; writes stay refused (`tag_unknown`)
    /// until a reconciliation is recorded.
    NeedsReconcile { cause: ReconcileCause },
    /// `tagout.db` cannot be used; nothing is changed or answered.
    Unavailable { message: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReconcileCause {
    /// The database was missing although the server had one.
    Missing,
    /// The database is older than the last revision stored.
    Restored,
    /// The revision file is missing or behind the database: the protection
    /// against a restore cannot be trusted.
    Mismatch,
    /// A reconciliation was asked for and not yet recorded (kept across
    /// restarts).
    Pending,
}

/// `place`: what the placing terminal's host resolved from its Project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlaceTag {
    pub project_id: String,
    pub project_digest: String,
    pub equipment_id: String,
    pub equipment_code: String,
    pub targets: Vec<String>,
    pub reason: String,
}

/// `remove`: the tag shown in the confirmation (`tag_changed` if another).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoveTag {
    pub project_id: String,
    pub equipment_id: String,
    pub tag_id: TagId,
    /// Required unless the remover placed the tag.
    #[serde(default)]
    pub reason: Option<String>,
}

/// "May this write be sent?": the equipment and the external name the
/// write resolves to, as the asking terminal's host resolved them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CheckWrite {
    pub project_id: String,
    pub equipment_id: String,
    pub target: String,
}

/// The answer to "may this write be sent?".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum WriteCheck {
    Clear,
    TaggedOut { tag: Box<EquipmentTag> },
}

/// The list of tags and whether they can be trusted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagList {
    pub tagout: TagoutState,
    pub tags: Vec<EquipmentTag>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TagEventKind {
    Placed,
    Removed,
    Refused,
    Reconciled,
}

/// One row of the history (`tag_events`), newest first when listed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagEvent {
    pub seq: i64,
    pub kind: TagEventKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag_id: Option<TagId>,
    /// The name of the user ([`TagUser::name`]).
    pub user: String,
    #[serde(default)]
    pub user_source: TagUserSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    pub phase: ServerPhase,
    pub terminal: TagTerminal,
    pub at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equipment_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equipment_code: Option<String>,
    /// The tag's reason, the removal's or the reconciliation's note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Why a placement or removal was refused (an error code).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal: Option<ErrorCode>,
}

/// The tag-out store. Every change is one transaction of the database
/// (log-before-change: a change that cannot be recorded is not made,
/// `record_failed`).
#[derive(Debug)]
pub(crate) struct Tagout {
    dir: PathBuf,
    conn: Option<Connection>,
    state: TagoutState,
    tags: Vec<EquipmentTag>,
    revision: i64,
    closed: bool,
}

/// What a refused request is recorded with.
struct Refusal<'a> {
    project_id: &'a str,
    equipment_id: &'a str,
    equipment_code: Option<&'a str>,
    tag_id: Option<TagId>,
    reason: Option<&'a str>,
}

impl Tagout {
    /// Opens the store in the profile directory. It never fails: a store
    /// that cannot be used is [`TagoutState::Unavailable`].
    pub(crate) fn open(dir: &Path) -> Self {
        let mut tagout = Self {
            dir: dir.to_path_buf(),
            conn: None,
            state: TagoutState::Ready,
            tags: Vec::new(),
            revision: 0,
            closed: false,
        };
        if let Err(error) = tagout.load() {
            tagout.conn = None;
            tagout.tags.clear();
            tagout.state = TagoutState::Unavailable {
                message: error.message,
            };
        }
        tagout
    }

    fn load(&mut self) -> Result<(), ServerError> {
        self.load_files()?;
        // The restore marker wins over what the two files say (#490 owner).
        let marked = self
            .dir
            .join(TAGOUT_RESTORE_MARKER)
            .try_exists()
            .map_err(|e| ServerError::storage("cannot look for the tag-out restore marker", e))?;
        if marked {
            match self.state {
                TagoutState::Ready => self.mark_needs_reconcile(ReconcileCause::Restored)?,
                TagoutState::NeedsReconcile {
                    cause: ReconcileCause::Pending,
                } => {
                    self.state = TagoutState::NeedsReconcile {
                        cause: ReconcileCause::Restored,
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn load_files(&mut self) -> Result<(), ServerError> {
        let stored = read_revision(&self.dir)?;
        let path = self.dir.join(TAGOUT_DB);
        let exists = path
            .try_exists()
            .map_err(|e| ServerError::storage("cannot look for the tag-out database", e))?;
        if !exists {
            let conn = Connection::open(&path)
                .map_err(|e| ServerError::storage("cannot create the tag-out database", e))?;
            create_schema(&conn)?;
            self.conn = Some(conn);
            match stored {
                // First install: the revision file is stored before the
                // store is trusted.
                None => match store_revision(&self.dir, 0) {
                    Ok(()) => self.state = TagoutState::Ready,
                    Err(_) => self.mark_needs_reconcile(ReconcileCause::Mismatch)?,
                },
                // The server had a database: its tags may be lost. Later
                // revisions follow the stored one.
                Some(stored) => {
                    self.revision = stored;
                    self.mark_needs_reconcile(ReconcileCause::Missing)?;
                }
            }
            return Ok(());
        }
        let mut conn = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| corrupt("cannot open", e))?;
        let mut version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(|e| corrupt("cannot read", e))?;
        if version == 1 {
            migrate_from_1(&mut conn)?;
            version = SCHEMA_VERSION;
        }
        if version != SCHEMA_VERSION {
            return Err(ServerError::new(
                ErrorCode::ProfileCorrupt,
                format!("{TAGOUT_DB} has an unsupported schema version {version}"),
            ));
        }
        let revision: i64 = meta(&conn, "revision")?
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| ServerError::new(ErrorCode::ProfileCorrupt, "no tag-out revision"))?;
        let pending = meta(&conn, "state")?.as_deref() == Some("needs_reconcile");
        self.tags = load_tags(&conn)?;
        self.conn = Some(conn);
        // Never back: the next revision follows the larger one (#488 owner).
        self.revision = revision.max(stored.unwrap_or(0));
        match stored {
            Some(stored) if revision < stored => {
                self.mark_needs_reconcile(ReconcileCause::Restored)?
            }
            Some(stored) if revision == stored && !pending => self.state = TagoutState::Ready,
            Some(stored) if revision == stored => {
                self.state = TagoutState::NeedsReconcile {
                    cause: ReconcileCause::Pending,
                }
            }
            // Missing or behind: the file is always stored first, so this is
            // not a state the server leaves behind.
            _ => self.mark_needs_reconcile(ReconcileCause::Mismatch)?,
        }
        Ok(())
    }

    fn mark_needs_reconcile(&mut self, cause: ReconcileCause) -> Result<(), ServerError> {
        let conn = self.conn.as_ref().ok_or_else(unavailable)?;
        conn.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('state', 'needs_reconcile')",
            [],
        )
        .map_err(|e| record_failed(&e))?;
        self.state = TagoutState::NeedsReconcile { cause };
        Ok(())
    }

    /// Refuses every later operation (the core's stop), after the change in
    /// progress has been stored.
    pub(crate) fn close(&mut self) {
        self.closed = true;
        self.conn = None;
    }

    pub(crate) fn state(&self) -> &TagoutState {
        &self.state
    }

    pub(crate) fn tags(&self) -> &[EquipmentTag] {
        &self.tags
    }

    pub(crate) fn list(&self) -> Result<TagList, ServerError> {
        self.usable()?;
        Ok(TagList {
            tagout: self.state.clone(),
            tags: self.tags.clone(),
        })
    }

    /// Whether a write to `target` of `equipment_id` in `project_id` may be
    /// sent. `tag_unknown` unless the tag state can be trusted.
    ///
    /// An identifier the terminal did not resolve (empty, blank, too long or
    /// with control characters) is `invalid_request`, never `clear`: a
    /// resolution that failed on the terminal is not the same answer as a
    /// valid target without a tag (#489 owner).
    pub(crate) fn check_write(
        &self,
        project_id: &str,
        equipment_id: &str,
        target: &str,
    ) -> Result<WriteCheck, ServerError> {
        for (name, value) in [
            ("projectId", project_id),
            ("equipmentId", equipment_id),
            ("target", target),
        ] {
            if valid_field(name, value)?.trim().is_empty() {
                return Err(invalid(format!("{name} must not be blank")));
            }
        }
        self.usable()?;
        if self.state != TagoutState::Ready {
            return Err(tag_unknown(&self.state));
        }
        let tagged = self.tags.iter().find(|tag| {
            (tag.project_id == project_id && tag.equipment_id == equipment_id)
                || tag.targets.iter().any(|t| t == target)
        });
        Ok(Self::answer(tagged))
    }

    /// Whether a write to `target` with no equipment may be sent: an
    /// automation's write (S10b A2-2, server-automation design §4.12) is
    /// checked by the external name alone, against the names every tag's
    /// equipment resolved to when it was placed. `tag_unknown` unless the
    /// tag state can be trusted; a target the definition did not resolve
    /// is `invalid_request`, never `clear`.
    pub(crate) fn check_target(&self, target: &str) -> Result<WriteCheck, ServerError> {
        if valid_field("target", target)?.trim().is_empty() {
            return Err(invalid("target must not be blank"));
        }
        self.usable()?;
        if self.state != TagoutState::Ready {
            return Err(tag_unknown(&self.state));
        }
        let tagged = self
            .tags
            .iter()
            .find(|tag| tag.targets.iter().any(|t| t == target));
        Ok(Self::answer(tagged))
    }

    fn answer(tagged: Option<&EquipmentTag>) -> WriteCheck {
        match tagged {
            Some(tag) => WriteCheck::TaggedOut {
                tag: Box::new(tag.clone()),
            },
            None => WriteCheck::Clear,
        }
    }

    /// Places a tag as `user`, recording `phase` (design
    /// `tagout-operator-identity.md` §5: the phase of the operation, the
    /// server's own phase stays as it is). Who may place it was checked by
    /// the caller.
    pub(crate) fn place(
        &mut self,
        request: &PlaceTag,
        user: &TagUser,
        phase: ServerPhase,
        terminal: &TagTerminal,
    ) -> Result<EquipmentTag, ServerError> {
        self.place_or_refuse(request, user, phase, terminal, None)
    }

    /// Records a placement the server refused for its user (`refused`) and
    /// returns `error`. A request of the wrong form is answered
    /// `invalid_request` and not recorded.
    pub(crate) fn refuse_place(
        &mut self,
        request: &PlaceTag,
        user: &TagUser,
        phase: ServerPhase,
        terminal: &TagTerminal,
        error: ServerError,
    ) -> ServerError {
        match self.place_or_refuse(request, user, phase, terminal, Some(error)) {
            Ok(_) => unreachable!("a refusal places no tag"),
            Err(error) => error,
        }
    }

    fn place_or_refuse(
        &mut self,
        request: &PlaceTag,
        user: &TagUser,
        phase: ServerPhase,
        terminal: &TagTerminal,
        denied: Option<ServerError>,
    ) -> Result<EquipmentTag, ServerError> {
        self.usable()?;
        let project_id = valid_field("projectId", &request.project_id)?;
        let equipment_id = valid_field("equipmentId", &request.equipment_id)?;
        valid_field("projectDigest", &request.project_digest)?;
        let equipment_code = valid_field("equipmentCode", &request.equipment_code)?;
        let reason = valid_reason(&request.reason)?
            .ok_or_else(|| invalid("the reason of a tag is required"))?;
        let targets = valid_targets(&request.targets)?;
        let refusal = Refusal {
            project_id,
            equipment_id,
            equipment_code: Some(equipment_code),
            tag_id: None,
            reason: Some(&reason),
        };
        if let Some(error) = denied {
            return Err(self.refuse(&refusal, user, phase, terminal, error));
        }
        if let Some(tag) = self.find(project_id, equipment_id) {
            let error = ServerError::new(
                ErrorCode::AlreadyTagged,
                format!("{} is already tagged out ({})", tag.equipment_code, tag.id),
            );
            return Err(self.refuse(&refusal, user, phase, terminal, error));
        }
        let tag = EquipmentTag {
            id: TagId::generate(),
            project_id: project_id.to_owned(),
            equipment_id: equipment_id.to_owned(),
            equipment_code: equipment_code.to_owned(),
            placed_by: user.name.clone(),
            placed_by_source: user.source,
            placed_by_id: user.id.clone(),
            placed_at_ms: now_ms(),
            placed_from: terminal.clone(),
            reason,
            targets,
        };
        self.transaction(true, |tx| {
            tx.execute(
                "INSERT INTO equipment_tags (id, project_id, equipment_id, equipment_code, \
                 placed_by, placed_by_source, placed_by_id, placed_at_ms, placed_from, \
                 reason, targets) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    tag.id.to_string(),
                    tag.project_id,
                    tag.equipment_id,
                    tag.equipment_code,
                    tag.placed_by,
                    tag.placed_by_source.as_str(),
                    tag.placed_by_id,
                    ms(tag.placed_at_ms),
                    json(&tag.placed_from),
                    tag.reason,
                    json(&tag.targets),
                ],
            )?;
            insert_event(
                tx,
                &EventRow {
                    kind: TagEventKind::Placed,
                    tag_id: Some(tag.id),
                    user,
                    phase,
                    terminal,
                    at_ms: tag.placed_at_ms,
                    project_id: Some(project_id),
                    equipment_id: Some(equipment_id),
                    equipment_code: Some(equipment_code),
                    reason: Some(&tag.reason),
                    refusal: None,
                },
            )?;
            Ok(())
        })?;
        self.tags.push(tag.clone());
        Ok(tag)
    }

    /// Removes a tag as `user` (see [`Self::place`]).
    pub(crate) fn remove(
        &mut self,
        request: &RemoveTag,
        user: &TagUser,
        phase: ServerPhase,
        terminal: &TagTerminal,
    ) -> Result<EquipmentTag, ServerError> {
        self.remove_or_refuse(request, user, phase, terminal, None)
    }

    /// [`Self::refuse_place`] for a removal.
    pub(crate) fn refuse_remove(
        &mut self,
        request: &RemoveTag,
        user: &TagUser,
        phase: ServerPhase,
        terminal: &TagTerminal,
        error: ServerError,
    ) -> ServerError {
        match self.remove_or_refuse(request, user, phase, terminal, Some(error)) {
            Ok(_) => unreachable!("a refusal removes no tag"),
            Err(error) => error,
        }
    }

    fn remove_or_refuse(
        &mut self,
        request: &RemoveTag,
        user: &TagUser,
        phase: ServerPhase,
        terminal: &TagTerminal,
        denied: Option<ServerError>,
    ) -> Result<EquipmentTag, ServerError> {
        self.usable()?;
        let project_id = valid_field("projectId", &request.project_id)?;
        let equipment_id = valid_field("equipmentId", &request.equipment_id)?;
        let reason = match &request.reason {
            Some(reason) => valid_reason(reason)?,
            None => None,
        };
        let current = self.find(project_id, equipment_id).cloned();
        let refusal = Refusal {
            project_id,
            equipment_id,
            equipment_code: current.as_ref().map(|t| t.equipment_code.as_str()),
            tag_id: Some(request.tag_id),
            reason: reason.as_deref(),
        };
        if let Some(error) = denied {
            return Err(self.refuse(&refusal, user, phase, terminal, error));
        }
        let Some(tag) = current.clone().filter(|t| t.id == request.tag_id) else {
            let error = ServerError::new(
                ErrorCode::TagChanged,
                "the tag shown is no longer the tag of this equipment; read the tags again",
            );
            return Err(self.refuse(&refusal, user, phase, terminal, error));
        };
        if !tag.placed_by_user().is_same_person(user) && reason.is_none() {
            return Err(invalid(
                "a reason is required to remove a tag placed by another user",
            ));
        }
        let at_ms = now_ms();
        self.transaction(true, |tx| {
            tx.execute(
                "DELETE FROM equipment_tags WHERE id = ?1",
                params![tag.id.to_string()],
            )?;
            insert_event(
                tx,
                &EventRow {
                    kind: TagEventKind::Removed,
                    tag_id: Some(tag.id),
                    user,
                    phase,
                    terminal,
                    at_ms,
                    project_id: Some(project_id),
                    equipment_id: Some(equipment_id),
                    equipment_code: Some(&tag.equipment_code),
                    reason: reason.as_deref(),
                    refusal: None,
                },
            )?;
            Ok(())
        })?;
        self.tags.retain(|t| t.id != tag.id);
        Ok(tag)
    }

    /// The restore entry (#490 owner): the profile is about to be restored
    /// from a backup (or was, while the server was stopped). Writes the
    /// restore marker first, then stores the pending reconciliation in the
    /// database it has now, so writes answer `tag_unknown` from now on and
    /// after every restart, whichever `tagout.db` and `tagout.revision` the
    /// restore brings, until a reconciliation is recorded. Allowed in any
    /// phase: it only stops writes (the safe side). A marker that cannot be
    /// written changes nothing (`record_failed`); once it is written, writes
    /// stop even if the database cannot store its pending state (the
    /// marker holds), and a database that cannot be used keeps its state.
    pub(crate) fn mark_restore(&mut self) -> Result<(), ServerError> {
        if self.closed {
            return Err(ServerError::stopped());
        }
        write_atomically(
            &self.dir,
            TAGOUT_RESTORE_TMP,
            &self.dir.join(TAGOUT_RESTORE_MARKER),
            b"",
        )
        .map_err(|e| {
            ServerError::new(
                ErrorCode::RecordFailed,
                format!(
                    "the tag-out restore marker could not be written, so nothing was changed: {e}"
                ),
            )
        })?;
        if let TagoutState::Unavailable { .. } = self.state {
            return Ok(());
        }
        // The marker holds across restarts; the database's pending state is
        // a second record. Writes stop now even if it cannot be stored.
        if let Err(error) = self.mark_needs_reconcile(ReconcileCause::Restored) {
            eprintln!("scada-server: the pending reconciliation could not be stored: {error}");
            self.state = TagoutState::NeedsReconcile {
                cause: ReconcileCause::Restored,
            };
        }
        Ok(())
    }

    /// Records that the tags were reconciled with the site; writes are
    /// checked again from now on. The database's pending state is stored
    /// first (the restore entry may have fallen back to the marker alone),
    /// then the restore marker is removed: either failing records nothing
    /// (`record_failed`), and a record that fails after the removal leaves
    /// the database pending (the safe side, #505 Codex).
    pub(crate) fn confirm_reconciled(
        &mut self,
        note: &str,
        user: &TagUser,
        phase: ServerPhase,
        terminal: &TagTerminal,
    ) -> Result<(), ServerError> {
        self.usable()?;
        if !matches!(self.state, TagoutState::NeedsReconcile { .. }) {
            return Err(invalid("the tags do not need a reconciliation"));
        }
        if phase != ServerPhase::Commissioning {
            return Err(auth_unavailable());
        }
        let note = valid_reason(note)?
            .ok_or_else(|| invalid("a note of the reconciliation is required"))?;
        // The marker is the only durable evidence when the restore entry
        // could not store the pending state: store it before removing it.
        if let TagoutState::NeedsReconcile { cause } = self.state.clone() {
            self.mark_needs_reconcile(cause).map_err(|e| {
                ServerError::new(
                    ErrorCode::RecordFailed,
                    format!(
                        "the pending reconciliation could not be stored, so nothing was recorded: {}",
                        e.message
                    ),
                )
            })?;
        }
        match fs::remove_file(self.dir.join(TAGOUT_RESTORE_MARKER)) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => {
                return Err(ServerError::new(
                    ErrorCode::RecordFailed,
                    format!(
                    "the tag-out restore marker could not be removed, so nothing was recorded: {e}"
                ),
                ))
            }
        }
        let at_ms = now_ms();
        self.transaction(true, |tx| {
            insert_event(
                tx,
                &EventRow {
                    kind: TagEventKind::Reconciled,
                    tag_id: None,
                    user,
                    phase,
                    terminal,
                    at_ms,
                    project_id: None,
                    equipment_id: None,
                    equipment_code: None,
                    reason: Some(&note),
                    refusal: None,
                },
            )?;
            tx.execute(
                "INSERT OR REPLACE INTO meta (key, value) VALUES ('state', 'ready')",
                [],
            )?;
            Ok(())
        })?;
        self.state = TagoutState::Ready;
        Ok(())
    }

    /// The newest `limit` rows of the history.
    pub(crate) fn history(&self, limit: u32) -> Result<Vec<TagEvent>, ServerError> {
        self.usable()?;
        let conn = self.conn.as_ref().ok_or_else(unavailable)?;
        let mut statement = conn
            .prepare(
                "SELECT seq, kind, tag_id, user, user_source, user_id, phase, terminal, at_ms, \
                 project_id, equipment_id, equipment_code, reason, refusal \
                 FROM tag_events ORDER BY seq DESC LIMIT ?1",
            )
            .map_err(|e| corrupt("cannot read", e))?;
        let rows = statement
            .query_map(params![i64::from(limit)], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, i64>(8)?,
                    row.get::<_, Option<String>>(9)?,
                    row.get::<_, Option<String>>(10)?,
                    row.get::<_, Option<String>>(11)?,
                    row.get::<_, Option<String>>(12)?,
                    row.get::<_, Option<String>>(13)?,
                ))
            })
            .map_err(|e| corrupt("cannot read", e))?;
        let mut events = Vec::new();
        for row in rows {
            let (
                seq,
                kind,
                tag_id,
                user,
                user_source,
                user_id,
                phase,
                terminal,
                at_ms,
                project_id,
                equipment_id,
                code,
                reason,
                refusal,
            ) = row.map_err(|e| corrupt("cannot read", e))?;
            let user = stored_user(user, &user_source, user_id)?;
            events.push(TagEvent {
                seq,
                kind: from_text(&kind)?,
                tag_id: tag_id
                    .map(|t| t.parse())
                    .transpose()
                    .map_err(|_| bad_row())?,
                user: user.name,
                user_source: user.source,
                user_id: user.id,
                phase: from_text(&phase)?,
                terminal: serde_json::from_str(&terminal).map_err(|_| bad_row())?,
                at_ms: u64::try_from(at_ms).unwrap_or(0),
                project_id,
                equipment_id,
                equipment_code: code,
                reason,
                refusal: refusal.map(|r| from_text(&r)).transpose()?,
            });
        }
        Ok(events)
    }

    fn find(&self, project_id: &str, equipment_id: &str) -> Option<&EquipmentTag> {
        self.tags
            .iter()
            .find(|t| t.project_id == project_id && t.equipment_id == equipment_id)
    }

    fn usable(&self) -> Result<(), ServerError> {
        if self.closed {
            return Err(ServerError::stopped());
        }
        if let TagoutState::Unavailable { .. } = self.state {
            return Err(tag_unknown(&self.state));
        }
        Ok(())
    }

    /// Records a refused placement or removal and returns `error` (or
    /// `record_failed` if the refusal cannot be recorded).
    fn refuse(
        &mut self,
        refusal: &Refusal<'_>,
        user: &TagUser,
        phase: ServerPhase,
        terminal: &TagTerminal,
        error: ServerError,
    ) -> ServerError {
        // A refusal names only a user the server verified (design
        // `tagout-operator-identity.md` §5): a shared terminal's statement
        // is recorded as nobody logged in, whatever refused it (the
        // permission, an equipment already tagged, a stale tag). A placed or
        // removed tag keeps the statement.
        let unauthenticated;
        let user = if user.source == TagUserSource::Claimed {
            unauthenticated = TagUser::unauthenticated();
            &unauthenticated
        } else {
            user
        };
        let at_ms = now_ms();
        let recorded = self.transaction(false, |tx| {
            insert_event(
                tx,
                &EventRow {
                    kind: TagEventKind::Refused,
                    tag_id: refusal.tag_id,
                    user,
                    phase,
                    terminal,
                    at_ms,
                    project_id: Some(refusal.project_id),
                    equipment_id: Some(refusal.equipment_id),
                    equipment_code: refusal.equipment_code,
                    reason: refusal.reason,
                    refusal: Some(error.code),
                },
            )
            .map(|_| ())
        });
        match recorded {
            Ok(()) => error,
            Err(failed) => failed,
        }
    }

    /// Runs `body` in a transaction. When the tags change, the next
    /// revision is stored in the revision file first and then with the
    /// commit (#488 owner): a revision that cannot be stored makes nothing
    /// change (`record_failed`). The next revision follows the reserved one
    /// even if the commit then fails, so the revision never moves back.
    fn transaction(
        &mut self,
        changes_tags: bool,
        body: impl FnOnce(&rusqlite::Transaction<'_>) -> rusqlite::Result<()>,
    ) -> Result<(), ServerError> {
        if self.conn.is_none() {
            return Err(unavailable());
        }
        let next = self.revision + 1;
        if changes_tags {
            store_revision(&self.dir, next).map_err(|e| {
                ServerError::new(
                    ErrorCode::RecordFailed,
                    format!(
                        "the tag-out revision could not be stored, so nothing was changed: {e}"
                    ),
                )
            })?;
            self.revision = next;
        }
        let conn = self.conn.as_mut().ok_or_else(unavailable)?;
        let tx = conn.transaction().map_err(|e| record_failed(&e))?;
        body(&tx).map_err(|e| record_failed(&e))?;
        if changes_tags {
            tx.execute(
                "INSERT OR REPLACE INTO meta (key, value) VALUES ('revision', ?1)",
                params![next.to_string()],
            )
            .map_err(|e| record_failed(&e))?;
        }
        tx.commit().map_err(|e| record_failed(&e))
    }
}

/// Stores the revision file (atomically).
fn store_revision(dir: &Path, revision: i64) -> std::io::Result<()> {
    write_atomically(
        dir,
        TAGOUT_REVISION_TMP,
        &dir.join(TAGOUT_REVISION_FILE),
        revision.to_string().as_bytes(),
    )
}

struct EventRow<'a> {
    kind: TagEventKind,
    tag_id: Option<TagId>,
    user: &'a TagUser,
    phase: ServerPhase,
    terminal: &'a TagTerminal,
    at_ms: u64,
    project_id: Option<&'a str>,
    equipment_id: Option<&'a str>,
    equipment_code: Option<&'a str>,
    reason: Option<&'a str>,
    refusal: Option<ErrorCode>,
}

fn insert_event(tx: &rusqlite::Transaction<'_>, row: &EventRow<'_>) -> rusqlite::Result<usize> {
    tx.execute(
        "INSERT INTO tag_events (kind, tag_id, user, user_source, user_id, phase, terminal, \
         at_ms, project_id, equipment_id, equipment_code, reason, refusal) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            text(&row.kind),
            row.tag_id.map(|t| t.to_string()),
            row.user.name,
            row.user.source.as_str(),
            row.user.id,
            text(&row.phase),
            json(row.terminal),
            ms(row.at_ms),
            row.project_id,
            row.equipment_id,
            row.equipment_code,
            row.reason,
            row.refusal.map(|c| c.as_str()),
        ],
    )
}

fn create_schema(conn: &Connection) -> Result<(), ServerError> {
    conn.execute_batch(&format!(
        "BEGIN;
         CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE equipment_tags (
             id TEXT PRIMARY KEY,
             project_id TEXT NOT NULL,
             equipment_id TEXT NOT NULL,
             equipment_code TEXT NOT NULL,
             placed_by TEXT NOT NULL,
             placed_by_source TEXT NOT NULL,
             placed_by_id TEXT,
             placed_at_ms INTEGER NOT NULL,
             placed_from TEXT NOT NULL,
             reason TEXT NOT NULL,
             targets TEXT NOT NULL,
             UNIQUE (project_id, equipment_id)
         );
         CREATE TABLE tag_events (
             seq INTEGER PRIMARY KEY AUTOINCREMENT,
             kind TEXT NOT NULL,
             tag_id TEXT,
             user TEXT NOT NULL,
             user_source TEXT NOT NULL,
             user_id TEXT,
             phase TEXT NOT NULL,
             terminal TEXT NOT NULL,
             at_ms INTEGER NOT NULL,
             project_id TEXT,
             equipment_id TEXT,
             equipment_code TEXT,
             reason TEXT,
             refusal TEXT
         );
         INSERT INTO meta (key, value) VALUES ('revision', '0'), ('state', 'ready');
         PRAGMA user_version = {SCHEMA_VERSION};
         COMMIT;"
    ))
    .map_err(|e| ServerError::storage("cannot create the tag-out database", e))
}

/// Moves a database of schema 1 to 2 in one transaction (design
/// `tagout-operator-identity.md` §5): the tags placed now and the history
/// stay, all by nobody logged in. The revision, the pending reconciliation
/// and the restore marker are not touched. What the store reads when it
/// opens (the revision, the pending state and the tags) is read in the same
/// transaction before it commits (#590 owner): a move that fails, or a
/// database whose rows cannot then be read, is left as it was (schema 1,
/// still opened by the version before), and the store is unavailable
/// (writes stop).
fn migrate_from_1(conn: &mut Connection) -> Result<(), ServerError> {
    let left = |e: &dyn std::fmt::Display| {
        ServerError::new(
            ErrorCode::ProfileCorrupt,
            format!(
                "{TAGOUT_DB} could not be moved to schema {SCHEMA_VERSION}, so it was left as it was: {e}"
            ),
        )
    };
    let tx = conn.transaction().map_err(|e| left(&e))?;
    tx.execute_batch(&format!(
        "ALTER TABLE equipment_tags ADD COLUMN placed_by_source TEXT NOT NULL DEFAULT 'none';
         ALTER TABLE equipment_tags ADD COLUMN placed_by_id TEXT;
         ALTER TABLE tag_events ADD COLUMN user_source TEXT NOT NULL DEFAULT 'none';
         ALTER TABLE tag_events ADD COLUMN user_id TEXT;
         PRAGMA user_version = {SCHEMA_VERSION};"
    ))
    .map_err(|e| left(&e))?;
    meta(&tx, "revision")
        .map_err(|e| left(&e.message))?
        .and_then(|v| v.parse::<i64>().ok())
        .ok_or_else(|| left(&"no tag-out revision"))?;
    meta(&tx, "state").map_err(|e| left(&e.message))?;
    load_tags(&tx).map_err(|e| left(&e.message))?;
    tx.commit().map_err(|e| left(&e))
}

/// A user read from the database: a source the server does not know, or a
/// source and an id that do not go together, is a corrupt row.
fn stored_user(name: String, source: &str, id: Option<String>) -> Result<TagUser, ServerError> {
    let source = TagUserSource::parse(source).ok_or_else(bad_row)?;
    TagUser::from_parts(name, source, id).ok_or_else(bad_row)
}

fn meta(conn: &Connection, key: &str) -> Result<Option<String>, ServerError> {
    conn.query_row(
        "SELECT value FROM meta WHERE key = ?1",
        params![key],
        |row| row.get(0),
    )
    .optional()
    .map_err(|e| corrupt("cannot read", e))
}

fn load_tags(conn: &Connection) -> Result<Vec<EquipmentTag>, ServerError> {
    let mut statement = conn
        .prepare(
            "SELECT id, project_id, equipment_id, equipment_code, placed_by, placed_by_source, \
             placed_by_id, placed_at_ms, placed_from, reason, targets \
             FROM equipment_tags ORDER BY placed_at_ms, id",
        )
        .map_err(|e| corrupt("cannot read", e))?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, i64>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, String>(9)?,
                row.get::<_, String>(10)?,
            ))
        })
        .map_err(|e| corrupt("cannot read", e))?;
    let mut tags = Vec::new();
    for row in rows {
        let (
            id,
            project_id,
            equipment_id,
            equipment_code,
            placed_by,
            source,
            user_id,
            at,
            from,
            reason,
            targets,
        ) = row.map_err(|e| corrupt("cannot read", e))?;
        let placed_by = stored_user(placed_by, &source, user_id)?;
        tags.push(EquipmentTag {
            id: id.parse().map_err(|_| bad_row())?,
            project_id,
            equipment_id,
            equipment_code,
            placed_by: placed_by.name,
            placed_by_source: placed_by.source,
            placed_by_id: placed_by.id,
            placed_at_ms: u64::try_from(at).unwrap_or(0),
            placed_from: serde_json::from_str(&from).map_err(|_| bad_row())?,
            reason,
            targets: serde_json::from_str(&targets).map_err(|_| bad_row())?,
        });
    }
    Ok(tags)
}

/// The revision file: `None` when the server never stored one.
fn read_revision(dir: &Path) -> Result<Option<i64>, ServerError> {
    match fs::read_to_string(dir.join(TAGOUT_REVISION_FILE)) {
        Ok(text) => text.trim().parse().map(Some).map_err(|_| {
            ServerError::new(
                ErrorCode::ProfileCorrupt,
                format!("{TAGOUT_REVISION_FILE} cannot be read"),
            )
        }),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(ServerError::storage("cannot read the tag-out revision", e)),
    }
}

pub(crate) fn valid_field<'a>(name: &str, value: &'a str) -> Result<&'a str, ServerError> {
    let chars = value.chars().count();
    if chars == 0 || chars > MAX_TAG_FIELD_CHARS || value.chars().any(char::is_control) {
        return Err(invalid(format!(
            "{name} must be 1 to {MAX_TAG_FIELD_CHARS} characters without control characters"
        )));
    }
    Ok(value)
}

/// A reason without the surrounding blanks; `None` when blank.
fn valid_reason(reason: &str) -> Result<Option<String>, ServerError> {
    let reason = reason.trim();
    if reason.is_empty() {
        return Ok(None);
    }
    if reason.chars().count() > MAX_TAG_REASON_CHARS || reason.chars().any(char::is_control) {
        return Err(invalid(format!(
            "a reason must be 1 to {MAX_TAG_REASON_CHARS} characters without control characters"
        )));
    }
    Ok(Some(reason.to_owned()))
}

fn valid_targets(targets: &[String]) -> Result<Vec<String>, ServerError> {
    if targets.len() > MAX_TAG_TARGETS {
        return Err(invalid(format!("at most {MAX_TAG_TARGETS} targets")));
    }
    let mut valid: Vec<String> = Vec::with_capacity(targets.len());
    for target in targets {
        let target = valid_field("a target", target)?;
        if !valid.iter().any(|t| t == target) {
            valid.push(target.to_owned());
        }
    }
    Ok(valid)
}

fn invalid(message: impl Into<String>) -> ServerError {
    ServerError::new(ErrorCode::InvalidRequest, message)
}

fn auth_unavailable() -> ServerError {
    ServerError::new(
        ErrorCode::AuthUnavailable,
        "a reconciliation is recorded only in the commissioning phase of the server",
    )
}

fn tag_unknown(state: &TagoutState) -> ServerError {
    let detail = match state {
        TagoutState::Ready => "the tags cannot be checked".to_owned(),
        TagoutState::NeedsReconcile { cause } => format!(
            "the tags may have been lost ({}); record a reconciliation with the site first",
            text(cause)
        ),
        TagoutState::Unavailable { message } => message.clone(),
    };
    ServerError::new(ErrorCode::TagUnknown, detail)
}

fn unavailable() -> ServerError {
    ServerError::new(ErrorCode::TagUnknown, "the tag-out database is not open")
}

fn record_failed(e: &rusqlite::Error) -> ServerError {
    ServerError::new(
        ErrorCode::RecordFailed,
        format!("the tag-out record could not be stored: {e}"),
    )
}

fn corrupt(what: &str, e: rusqlite::Error) -> ServerError {
    ServerError::new(
        ErrorCode::ProfileCorrupt,
        format!("{what} {TAGOUT_DB}: {e}"),
    )
}

fn bad_row() -> ServerError {
    ServerError::new(
        ErrorCode::ProfileCorrupt,
        format!("{TAGOUT_DB} has a row that cannot be read"),
    )
}

fn json<T: Serialize + ?Sized>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

/// The snake_case wire name of a unit enum.
fn text<T: Serialize>(value: &T) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(name)) => name,
        _ => String::new(),
    }
}

fn from_text<T: for<'de> Deserialize<'de>>(name: &str) -> Result<T, ServerError> {
    serde_json::from_value(serde_json::Value::String(name.to_owned())).map_err(|_| bad_row())
}

fn ms(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "scada-server-tagout-{}",
                crate::ids::InstanceId::generate()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const P: ServerPhase = ServerPhase::Commissioning;

    fn user(name: &str) -> TagUser {
        TagUser::local(name, name)
    }

    fn here() -> TagTerminal {
        TagTerminal {
            id: None,
            name: EMBEDDED_TERMINAL_NAME.into(),
        }
    }

    fn place(project: &str, equipment: &str, targets: &[&str]) -> PlaceTag {
        PlaceTag {
            project_id: project.into(),
            project_digest: "sha256:0".into(),
            equipment_id: equipment.into(),
            equipment_code: format!("{equipment}-code"),
            targets: targets.iter().map(|t| (*t).to_owned()).collect(),
            reason: "  点検中  ".into(),
        }
    }

    fn remove(project: &str, equipment: &str, tag_id: TagId) -> RemoveTag {
        RemoveTag {
            project_id: project.into(),
            equipment_id: equipment.into(),
            tag_id,
            reason: None,
        }
    }

    fn kinds(tagout: &Tagout) -> Vec<(TagEventKind, Option<ErrorCode>)> {
        let mut events = tagout.history(100).unwrap();
        events.reverse();
        events.into_iter().map(|e| (e.kind, e.refusal)).collect()
    }

    #[test]
    fn a_tag_stops_its_equipment_and_its_targets_until_removed() {
        let dir = Dir::new();
        let mut tagout = Tagout::open(&dir.0);
        assert_eq!(tagout.state(), &TagoutState::Ready);
        assert_eq!(
            tagout.check_write("p", "e1", "PLANT.A").unwrap(),
            WriteCheck::Clear
        );

        let tag = tagout
            .place(
                &place("p", "e1", &["PLANT.A", "PLANT.A", "PLANT.B"]),
                &user("u"),
                P,
                &here(),
            )
            .unwrap();
        assert_eq!(tag.reason, "点検中");
        assert_eq!(tag.targets, ["PLANT.A", "PLANT.B"]);
        let tagged =
            |check: WriteCheck| matches!(check, WriteCheck::TaggedOut { tag: t } if t.id == tag.id);
        // By the equipment in the same Project, whatever the target.
        assert!(tagged(tagout.check_write("p", "e1", "OTHER").unwrap()));
        // By a target, from another equipment or another Project (#478 owner).
        assert!(tagged(tagout.check_write("p", "e9", "PLANT.B").unwrap()));
        assert!(tagged(tagout.check_write("q", "e1", "PLANT.A").unwrap()));
        // The same equipment id in another Project is another equipment.
        assert_eq!(
            tagout.check_write("q", "e1", "OTHER").unwrap(),
            WriteCheck::Clear
        );

        let again = tagout
            .place(&place("p", "e1", &[]), &user("u"), P, &here())
            .unwrap_err();
        assert_eq!(again.code, ErrorCode::AlreadyTagged);
        let stale = tagout
            .remove(
                &remove("p", "e1", TagId::generate()),
                &user("u"),
                P,
                &here(),
            )
            .unwrap_err();
        assert_eq!(stale.code, ErrorCode::TagChanged);

        tagout
            .remove(&remove("p", "e1", tag.id), &user("u"), P, &here())
            .unwrap();
        assert_eq!(
            tagout.check_write("p", "e1", "PLANT.A").unwrap(),
            WriteCheck::Clear
        );
        assert!(tagout.list().unwrap().tags.is_empty());
        assert_eq!(
            kinds(&tagout),
            [
                (TagEventKind::Placed, None),
                (TagEventKind::Refused, Some(ErrorCode::AlreadyTagged)),
                (TagEventKind::Refused, Some(ErrorCode::TagChanged)),
                (TagEventKind::Removed, None),
            ]
        );
    }

    #[test]
    fn invalid_requests_change_and_record_nothing() {
        let dir = Dir::new();
        let mut tagout = Tagout::open(&dir.0);
        let mut blank = place("p", "e1", &[]);
        blank.reason = "   ".into();
        let mut long = place("p", "e1", &[]);
        long.reason = "x".repeat(MAX_TAG_REASON_CHARS + 1);
        let mut control = place("p", "e1", &[]);
        control.reason = "a\nb".into();
        let empty_target = place("p", "e1", &[""]);
        let empty_id = place("p", "", &[]);
        for request in [blank, long, control, empty_target, empty_id] {
            let error = tagout.place(&request, &user("u"), P, &here()).unwrap_err();
            assert_eq!(error.code, ErrorCode::InvalidRequest, "{request:?}");
        }
        assert!(kinds(&tagout).is_empty());

        // Removing another user's tag needs a reason.
        let tag = tagout
            .place(&place("p", "e1", &[]), &user("a"), P, &here())
            .unwrap();
        let error = tagout
            .remove(&remove("p", "e1", tag.id), &user("b"), P, &here())
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidRequest);
        let mut with_reason = remove("p", "e1", tag.id);
        with_reason.reason = Some("交代".into());
        tagout.remove(&with_reason, &user("b"), P, &here()).unwrap();
    }

    #[test]
    fn a_refused_user_changes_no_tag_and_is_recorded_with_the_phase_given() {
        let dir = Dir::new();
        let mut tagout = Tagout::open(&dir.0);
        let tag = tagout
            .place(&place("p", "e1", &[]), &user("u"), P, &here())
            .unwrap();
        let operational = ServerPhase::Operational;
        let denied = || ServerError::new(ErrorCode::AlarmPermissionDenied, "denied");
        let none = TagUser::unauthenticated();
        let error = tagout.refuse_place(
            &place("p", "e2", &[]),
            &none,
            operational,
            &here(),
            denied(),
        );
        assert_eq!(error.code, ErrorCode::AlarmPermissionDenied);
        let error = tagout.refuse_remove(
            &remove("p", "e1", tag.id),
            &none,
            operational,
            &here(),
            denied(),
        );
        assert_eq!(error.code, ErrorCode::AlarmPermissionDenied);
        assert_eq!(tagout.list().unwrap().tags.len(), 1);
        assert_eq!(tagout.revision, 1);
        let history = tagout.history(1).unwrap();
        assert_eq!(history[0].phase, operational);
        assert_eq!(history[0].refusal, Some(ErrorCode::AlarmPermissionDenied));
        assert_eq!(history[0].tag_id, Some(tag.id));
        // A request of the wrong form is not recorded.
        let mut empty = place("p", "e3", &[]);
        empty.reason = " ".into();
        let error = tagout.refuse_place(&empty, &none, operational, &here(), denied());
        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert_eq!(tagout.history(10).unwrap().len(), 3);
        // The phase recorded is the operation's.
        let placed = tagout
            .place(&place("p", "e4", &[]), &user("v"), operational, &here())
            .unwrap();
        assert_eq!(tagout.history(1).unwrap()[0].phase, operational);
        assert_eq!(placed.placed_by, "v");
    }

    #[test]
    fn tags_survive_a_restart() {
        let dir = Dir::new();
        let tag = {
            let mut tagout = Tagout::open(&dir.0);
            tagout
                .place(&place("p", "e1", &["T"]), &user("u"), P, &here())
                .unwrap()
        };
        let tagout = Tagout::open(&dir.0);
        assert_eq!(tagout.state(), &TagoutState::Ready);
        assert_eq!(tagout.tags(), [tag]);
        assert_eq!(tagout.history(10).unwrap().len(), 1);
    }

    #[test]
    fn a_lost_database_stops_writes_until_reconciled() {
        let dir = Dir::new();
        {
            let mut tagout = Tagout::open(&dir.0);
            tagout
                .place(&place("p", "e1", &["T"]), &user("u"), P, &here())
                .unwrap();
        }
        fs::remove_file(dir.0.join(TAGOUT_DB)).unwrap();
        let mut tagout = Tagout::open(&dir.0);
        assert_eq!(
            tagout.state(),
            &TagoutState::NeedsReconcile {
                cause: ReconcileCause::Missing
            }
        );
        let error = tagout.check_write("p", "e2", "U").unwrap_err();
        assert_eq!(error.code, ErrorCode::TagUnknown);
        // Placing a tag is allowed meanwhile (it is the safer side).
        tagout
            .place(&place("p", "e1", &["T"]), &user("u"), P, &here())
            .unwrap();
        assert!(tagout
            .confirm_reconciled("  ", &user("u"), P, &here())
            .is_err());
        drop(tagout);

        // Still pending after a restart.
        let mut tagout = Tagout::open(&dir.0);
        assert_eq!(
            tagout.state(),
            &TagoutState::NeedsReconcile {
                cause: ReconcileCause::Pending
            }
        );
        tagout
            .confirm_reconciled("現場の札と照合した", &user("u"), P, &here())
            .unwrap();
        assert_eq!(tagout.state(), &TagoutState::Ready);
        assert!(matches!(
            tagout.check_write("p", "e1", "X").unwrap(),
            WriteCheck::TaggedOut { .. }
        ));
        assert_eq!(
            kinds(&tagout).last(),
            Some(&(TagEventKind::Reconciled, None))
        );
        drop(tagout);
        assert_eq!(Tagout::open(&dir.0).state(), &TagoutState::Ready);
    }

    #[test]
    fn an_older_backup_of_the_database_is_detected() {
        let dir = Dir::new();
        let backup = dir.0.join("backup.db");
        {
            let mut tagout = Tagout::open(&dir.0);
            tagout
                .place(&place("p", "e1", &[]), &user("u"), P, &here())
                .unwrap();
        }
        fs::copy(dir.0.join(TAGOUT_DB), &backup).unwrap();
        {
            let mut tagout = Tagout::open(&dir.0);
            tagout
                .place(&place("p", "e2", &[]), &user("u"), P, &here())
                .unwrap();
        }
        fs::copy(&backup, dir.0.join(TAGOUT_DB)).unwrap();
        let tagout = Tagout::open(&dir.0);
        assert_eq!(
            tagout.state(),
            &TagoutState::NeedsReconcile {
                cause: ReconcileCause::Restored
            }
        );
        assert_eq!(
            tagout.check_write("p", "e3", "X").unwrap_err().code,
            ErrorCode::TagUnknown
        );
    }

    /// #490 owner: `tagout.db` and `tagout.revision` restored together from
    /// one older backup agree, so only the restore entry stops writes.
    #[test]
    fn a_restored_pair_with_the_restore_entry_stops_writes_across_restarts() {
        let dir = Dir::new();
        let backup = Dir::new();
        {
            let mut tagout = Tagout::open(&dir.0);
            tagout
                .place(&place("p", "e1", &["T1"]), &user("u"), P, &here())
                .unwrap();
        }
        for file in [TAGOUT_DB, TAGOUT_REVISION_FILE] {
            fs::copy(dir.0.join(file), backup.0.join(file)).unwrap();
        }
        {
            let mut tagout = Tagout::open(&dir.0);
            tagout
                .place(&place("p", "e2", &["T2"]), &user("u"), P, &here())
                .unwrap();
            // The restore entry on the running server: writes stop now.
            tagout.mark_restore().unwrap();
            assert_eq!(
                tagout.state(),
                &TagoutState::NeedsReconcile {
                    cause: ReconcileCause::Restored
                }
            );
            assert_eq!(
                tagout.check_write("p", "e3", "X").unwrap_err().code,
                ErrorCode::TagUnknown
            );
        }
        // The older pair is restored: the two files agree.
        for file in [TAGOUT_DB, TAGOUT_REVISION_FILE] {
            fs::copy(backup.0.join(file), dir.0.join(file)).unwrap();
        }
        // Without the marker the pair would read ready (the case #490 is
        // about); with it, every restart answers `tag_unknown`.
        for _ in 0..2 {
            let tagout = Tagout::open(&dir.0);
            assert_eq!(
                tagout.state(),
                &TagoutState::NeedsReconcile {
                    cause: ReconcileCause::Restored
                }
            );
            // The tag of e2 placed after the backup is lost: only the
            // reconciliation can bring it back, so nothing is clear.
            assert_eq!(
                tagout.check_write("p", "e2", "T2").unwrap_err().code,
                ErrorCode::TagUnknown
            );
        }
        let mut tagout = Tagout::open(&dir.0);
        tagout
            .confirm_reconciled("現場の札と照合した", &user("u"), P, &here())
            .unwrap();
        assert!(!dir.0.join(TAGOUT_RESTORE_MARKER).exists());
        assert_eq!(tagout.state(), &TagoutState::Ready);
        drop(tagout);
        assert_eq!(Tagout::open(&dir.0).state(), &TagoutState::Ready);
    }

    /// A restore without the server (or one that replaced the folder): the
    /// procedure creates the empty marker by hand before the server starts.
    #[test]
    fn a_marker_made_by_hand_stops_writes_until_reconciled() {
        let dir = Dir::new();
        {
            let mut tagout = Tagout::open(&dir.0);
            tagout
                .place(&place("p", "e1", &["T1"]), &user("u"), P, &here())
                .unwrap();
        }
        fs::write(dir.0.join(TAGOUT_RESTORE_MARKER), b"").unwrap();
        let mut tagout = Tagout::open(&dir.0);
        assert_eq!(
            tagout.state(),
            &TagoutState::NeedsReconcile {
                cause: ReconcileCause::Restored
            }
        );
        assert_eq!(
            tagout.check_write("p", "e9", "X").unwrap_err().code,
            ErrorCode::TagUnknown
        );
        // A marker that cannot be removed records nothing.
        fs::remove_file(dir.0.join(TAGOUT_RESTORE_MARKER)).unwrap();
        fs::create_dir(dir.0.join(TAGOUT_RESTORE_MARKER)).unwrap();
        fs::write(dir.0.join(TAGOUT_RESTORE_MARKER).join("x"), b"").unwrap();
        let error = tagout
            .confirm_reconciled("照合した", &user("u"), P, &here())
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::RecordFailed);
        assert!(matches!(tagout.state(), TagoutState::NeedsReconcile { .. }));
        assert_ne!(
            kinds(&tagout).last(),
            Some(&(TagEventKind::Reconciled, None))
        );
        fs::remove_dir_all(dir.0.join(TAGOUT_RESTORE_MARKER)).unwrap();
        tagout
            .confirm_reconciled("照合した", &user("u"), P, &here())
            .unwrap();
        assert_eq!(tagout.state(), &TagoutState::Ready);
    }

    /// #505 Codex: the restore entry fell back to the marker alone (the
    /// database still says ready) and the reconciliation's record fails
    /// after the marker is removed: the pending state stored first keeps
    /// writes stopped after a restart.
    #[test]
    fn a_failed_reconciliation_after_a_marker_only_restore_stays_pending() {
        let dir = Dir::new();
        {
            let mut tagout = Tagout::open(&dir.0);
            tagout
                .place(&place("p", "e1", &["T1"]), &user("u"), P, &here())
                .unwrap();
        }
        fs::write(dir.0.join(TAGOUT_RESTORE_MARKER), b"").unwrap();
        let mut tagout = Tagout::open(&dir.0);
        assert!(matches!(tagout.state(), TagoutState::NeedsReconcile { .. }));
        // As if the pending state could not be stored: the database says
        // ready and only the marker holds.
        Connection::open(dir.0.join(TAGOUT_DB))
            .unwrap()
            .execute(
                "INSERT OR REPLACE INTO meta (key, value) VALUES ('state', 'ready')",
                [],
            )
            .unwrap();
        // The reconciliation's revision cannot be reserved.
        let blocker = dir.0.join(TAGOUT_REVISION_TMP);
        fs::create_dir(&blocker).unwrap();
        fs::write(blocker.join("x"), b"").unwrap();
        assert!(tagout
            .confirm_reconciled("照合した", &user("u"), P, &here())
            .is_err());
        // The marker is gone: what stops writes after the restart is the
        // database's pending state stored first.
        assert!(!dir.0.join(TAGOUT_RESTORE_MARKER).exists());
        drop(tagout);
        fs::remove_dir_all(&blocker).unwrap();
        let tagout = Tagout::open(&dir.0);
        assert!(matches!(tagout.state(), TagoutState::NeedsReconcile { .. }));
        assert_eq!(
            tagout.check_write("p", "e9", "X").unwrap_err().code,
            ErrorCode::TagUnknown
        );
    }

    #[test]
    fn a_restore_marker_that_cannot_be_written_changes_nothing() {
        let dir = Dir::new();
        let mut tagout = Tagout::open(&dir.0);
        fs::create_dir(dir.0.join(TAGOUT_RESTORE_TMP)).unwrap();
        fs::write(dir.0.join(TAGOUT_RESTORE_TMP).join("x"), b"").unwrap();
        assert_eq!(
            tagout.mark_restore().unwrap_err().code,
            ErrorCode::RecordFailed
        );
        assert_eq!(tagout.state(), &TagoutState::Ready);
        drop(tagout);
        assert_eq!(Tagout::open(&dir.0).state(), &TagoutState::Ready);
    }

    #[test]
    fn a_change_whose_revision_cannot_be_stored_is_not_made() {
        let dir = Dir::new();
        let mut tagout = Tagout::open(&dir.0);
        // The revision file cannot be written (its temporary is a folder).
        let blocker = dir.0.join(TAGOUT_REVISION_TMP);
        fs::create_dir(&blocker).unwrap();
        let error = tagout
            .place(&place("p", "e1", &["T"]), &user("u"), P, &here())
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::RecordFailed);
        assert!(tagout.list().unwrap().tags.is_empty());
        assert!(kinds(&tagout).is_empty());
        drop(tagout);
        // Nothing was committed, so a restart agrees with the file.
        fs::remove_dir(&blocker).unwrap();
        let mut tagout = Tagout::open(&dir.0);
        assert_eq!(tagout.state(), &TagoutState::Ready);
        tagout
            .place(&place("p", "e1", &["T"]), &user("u"), P, &here())
            .unwrap();
    }

    #[test]
    fn a_reconciliation_never_moves_the_revision_back() {
        let dir = Dir::new();
        let db = dir.0.join(TAGOUT_DB);
        let older = dir.0.join("older.db");
        let newer = dir.0.join("newer.db");
        {
            let mut tagout = Tagout::open(&dir.0);
            tagout
                .place(&place("p", "e1", &[]), &user("u"), P, &here())
                .unwrap();
            drop(tagout);
            fs::copy(&db, &older).unwrap();
            let mut tagout = Tagout::open(&dir.0);
            tagout
                .place(&place("p", "e2", &[]), &user("u"), P, &here())
                .unwrap();
            drop(tagout);
            fs::copy(&db, &newer).unwrap();
            let mut tagout = Tagout::open(&dir.0);
            tagout
                .place(&place("p", "e3", &[]), &user("u"), P, &here())
                .unwrap();
        }
        // Restored to the older backup and reconciled.
        fs::copy(&older, &db).unwrap();
        let mut tagout = Tagout::open(&dir.0);
        assert!(matches!(tagout.state(), TagoutState::NeedsReconcile { .. }));
        tagout
            .confirm_reconciled("照合した", &user("u"), P, &here())
            .unwrap();
        assert_eq!(tagout.state(), &TagoutState::Ready);
        drop(tagout);
        // Restoring another old backup afterwards is still detected
        // (#488 owner): the reconciliation followed the larger revision.
        fs::copy(&newer, &db).unwrap();
        let tagout = Tagout::open(&dir.0);
        assert_eq!(
            tagout.state(),
            &TagoutState::NeedsReconcile {
                cause: ReconcileCause::Restored
            }
        );
        assert_eq!(
            tagout.check_write("p", "e9", "X").unwrap_err().code,
            ErrorCode::TagUnknown
        );
    }

    #[test]
    fn a_missing_or_lagging_revision_file_is_not_trusted() {
        let dir = Dir::new();
        {
            let mut tagout = Tagout::open(&dir.0);
            tagout
                .place(&place("p", "e1", &[]), &user("u"), P, &here())
                .unwrap();
            tagout
                .place(&place("p", "e2", &[]), &user("u"), P, &here())
                .unwrap();
        }
        let file = dir.0.join(TAGOUT_REVISION_FILE);
        fs::write(&file, "1").unwrap();
        let mismatch = TagoutState::NeedsReconcile {
            cause: ReconcileCause::Mismatch,
        };
        let tagout = Tagout::open(&dir.0);
        assert_eq!(tagout.state(), &mismatch);
        assert_eq!(
            tagout.check_write("p", "e9", "X").unwrap_err().code,
            ErrorCode::TagUnknown
        );
        drop(tagout);
        fs::remove_file(&file).unwrap();
        let tagout = Tagout::open(&dir.0);
        assert_eq!(tagout.state(), &mismatch);
    }

    #[test]
    fn an_unreadable_database_is_left_untouched_and_answers_tag_unknown() {
        let dir = Dir::new();
        let path = dir.0.join(TAGOUT_DB);
        fs::write(&path, b"not a database at all, just some bytes......").unwrap();
        let mut tagout = Tagout::open(&dir.0);
        assert!(matches!(tagout.state(), TagoutState::Unavailable { .. }));
        assert_eq!(
            tagout.check_write("p", "e1", "T").unwrap_err().code,
            ErrorCode::TagUnknown
        );
        assert_eq!(
            tagout
                .place(&place("p", "e1", &[]), &user("u"), P, &here())
                .unwrap_err()
                .code,
            ErrorCode::TagUnknown
        );
        drop(tagout);
        assert_eq!(
            fs::read(&path).unwrap(),
            b"not a database at all, just some bytes......"
        );
    }

    #[test]
    fn a_closed_store_refuses_with_server_stopped() {
        let dir = Dir::new();
        let mut tagout = Tagout::open(&dir.0);
        tagout.close();
        assert_eq!(
            tagout.check_write("p", "e1", "T").unwrap_err().code,
            ErrorCode::ServerStopped
        );
    }

    #[test]
    fn the_same_person_goes_by_the_source_and_the_id_not_the_name() {
        let none = TagUser::unauthenticated();
        assert!(none.is_same_person(&TagUser::unauthenticated()));
        // The same name, another person.
        assert!(!TagUser::local("佐藤", 1).is_same_person(&TagUser::local("佐藤", 2)));
        // A renamed person.
        assert!(TagUser::local("佐藤", 1).is_same_person(&TagUser::local("鈴木", 1)));
        // The same id under another source.
        let terminal = TerminalId::generate();
        assert!(!TagUser::local("佐藤", 1).is_same_person(&TagUser::claimed("佐藤", terminal, 1)));
        assert!(TagUser::claimed("佐藤", terminal, 1)
            .is_same_person(&TagUser::claimed("佐藤", terminal, 1)));
        assert!(
            !TagUser::claimed("佐藤", terminal, 1).is_same_person(&TagUser::claimed(
                "佐藤",
                TerminalId::generate(),
                1
            ))
        );
        // A login never matches nobody logged in.
        assert!(!none.is_same_person(&TagUser::local(UNAUTHENTICATED_USER, 1)));
        let binding = [7u8; 32];
        let verified = TagUser::verified("佐藤", &binding);
        assert_eq!(verified.id(), Some("07".repeat(32).as_str()));
        assert!(verified.is_same_person(&TagUser::verified("鈴木", &binding)));
    }

    #[test]
    fn removing_a_tag_of_another_person_of_the_same_name_needs_a_reason() {
        let dir = Dir::new();
        let mut tagout = Tagout::open(&dir.0);
        let tag = tagout
            .place(
                &place("p", "e1", &[]),
                &TagUser::local("佐藤", 1),
                P,
                &here(),
            )
            .unwrap();
        let error = tagout
            .remove(
                &remove("p", "e1", tag.id),
                &TagUser::local("佐藤", 2),
                P,
                &here(),
            )
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidRequest);
        // The person who placed it, renamed since, needs none.
        tagout
            .remove(
                &remove("p", "e1", tag.id),
                &TagUser::local("鈴木", 1),
                P,
                &here(),
            )
            .unwrap();
        // A tag placed without a login, removed after a login, needs one.
        let tag = tagout
            .place(
                &place("p", "e1", &[]),
                &TagUser::unauthenticated(),
                P,
                &here(),
            )
            .unwrap();
        assert!(tagout
            .remove(
                &remove("p", "e1", tag.id),
                &TagUser::local("佐藤", 1),
                P,
                &here()
            )
            .is_err());
        tagout
            .remove(
                &remove("p", "e1", tag.id),
                &TagUser::unauthenticated(),
                P,
                &here(),
            )
            .unwrap();
    }

    #[test]
    fn the_users_are_recorded_with_their_source_and_id_across_restarts() {
        let dir = Dir::new();
        let terminal = TerminalId::generate();
        let placer = TagUser::claimed("佐藤", terminal, 3);
        let tag = {
            let mut tagout = Tagout::open(&dir.0);
            let tag = tagout
                .place(&place("p", "e1", &["T"]), &placer, P, &here())
                .unwrap();
            assert_eq!(tag.placed_by_user(), placer);
            tagout
                .place(
                    &place("p", "e1", &[]),
                    &TagUser::verified("鈴木", &[1; 32]),
                    P,
                    &here(),
                )
                .unwrap_err();
            tag
        };
        let tagout = Tagout::open(&dir.0);
        assert_eq!(tagout.tags(), std::slice::from_ref(&tag));
        assert_eq!(tagout.tags()[0].placed_by_user(), placer);
        let history = tagout.history(10).unwrap();
        let users: Vec<_> = history
            .iter()
            .map(|e| (e.kind, e.user.as_str(), e.user_source, e.user_id.clone()))
            .collect();
        assert_eq!(
            users,
            [
                (
                    TagEventKind::Refused,
                    "鈴木",
                    TagUserSource::Verified,
                    Some("01".repeat(32))
                ),
                (
                    TagEventKind::Placed,
                    "佐藤",
                    TagUserSource::Claimed,
                    Some(format!("{terminal}/3"))
                ),
            ]
        );
        // On the wire the source is a field of its own; a peer without it
        // reads as nobody logged in (design §6).
        let wire = serde_json::to_value(&tag).unwrap();
        assert_eq!(wire["placedBySource"], "claimed");
        assert_eq!(wire["placedById"], format!("{terminal}/3"));
        let mut old = wire;
        let old = old.as_object_mut().unwrap();
        old.remove("placedBySource");
        old.remove("placedById");
        let read: EquipmentTag = serde_json::from_value(old.clone().into()).unwrap();
        assert_eq!(read.placed_by_source, TagUserSource::None);
        assert_eq!(read.placed_by_user().source(), TagUserSource::None);
    }

    /// A `tagout.db` of schema 1 as the version before 2 created it.
    fn schema_1(dir: &Path, pending: bool) -> Connection {
        let conn = Connection::open(dir.join(TAGOUT_DB)).unwrap();
        conn.execute_batch(&format!(
            "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE equipment_tags (
                 id TEXT PRIMARY KEY, project_id TEXT NOT NULL, equipment_id TEXT NOT NULL,
                 equipment_code TEXT NOT NULL, placed_by TEXT NOT NULL,
                 placed_at_ms INTEGER NOT NULL, placed_from TEXT NOT NULL,
                 reason TEXT NOT NULL, targets TEXT NOT NULL,
                 UNIQUE (project_id, equipment_id));
             CREATE TABLE tag_events (
                 seq INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT NOT NULL, tag_id TEXT,
                 user TEXT NOT NULL, phase TEXT NOT NULL, terminal TEXT NOT NULL,
                 at_ms INTEGER NOT NULL, project_id TEXT, equipment_id TEXT,
                 equipment_code TEXT, reason TEXT, refusal TEXT);
             INSERT INTO meta (key, value) VALUES ('revision', '4'), ('state', '{}');
             INSERT INTO equipment_tags VALUES ('{}', 'p', 'e1', 'P-1', '未ログイン', 10,
                 '{{\"name\":\"server の端末\"}}', '点検中', '[\"T\"]');
             INSERT INTO tag_events (kind, tag_id, user, phase, terminal, at_ms, project_id,
                 equipment_id, equipment_code, reason)
                 VALUES ('placed', NULL, '未ログイン', 'commissioning',
                 '{{\"name\":\"server の端末\"}}', 10, 'p', 'e1', 'P-1', '点検中');
             PRAGMA user_version = 1;",
            if pending { "needs_reconcile" } else { "ready" },
            TagId::generate(),
        ))
        .unwrap();
        store_revision(dir, 4).unwrap();
        conn
    }

    fn version(dir: &Path) -> i64 {
        Connection::open(dir.join(TAGOUT_DB))
            .unwrap()
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap()
    }

    #[test]
    fn a_database_of_schema_1_is_moved_to_2_keeping_its_tags_and_history() {
        let dir = Dir::new();
        drop(schema_1(&dir.0, false));
        let mut tagout = Tagout::open(&dir.0);
        assert_eq!(tagout.state(), &TagoutState::Ready);
        assert_eq!(version(&dir.0), SCHEMA_VERSION);
        let tag = tagout.tags()[0].clone();
        assert_eq!(
            (tag.equipment_code.as_str(), tag.placed_by.as_str()),
            ("P-1", UNAUTHENTICATED_USER)
        );
        assert_eq!(tag.placed_by_user(), TagUser::unauthenticated());
        assert!(matches!(
            tagout.check_write("p", "e1", "T").unwrap(),
            WriteCheck::TaggedOut { .. }
        ));
        let history = tagout.history(10).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].user_source, TagUserSource::None);
        assert_eq!(history[0].user_id, None);
        // Nobody logged in placed it: removing it without a login needs no
        // reason, as before. The revision follows the moved one.
        tagout
            .remove(
                &remove("p", "e1", tag.id),
                &TagUser::unauthenticated(),
                P,
                &here(),
            )
            .unwrap();
        assert_eq!(read_revision(&dir.0).unwrap(), Some(5));
        // A database of 2 opens as it is.
        let tagout = Tagout::open(&dir.0);
        assert_eq!(tagout.state(), &TagoutState::Ready);
        assert_eq!(tagout.history(10).unwrap().len(), 2);
    }

    #[test]
    fn moving_to_schema_2_keeps_a_pending_reconciliation_and_the_restore_marker() {
        let dir = Dir::new();
        drop(schema_1(&dir.0, true));
        let tagout = Tagout::open(&dir.0);
        assert_eq!(
            tagout.state(),
            &TagoutState::NeedsReconcile {
                cause: ReconcileCause::Pending
            }
        );
        assert_eq!(version(&dir.0), SCHEMA_VERSION);

        let dir = Dir::new();
        drop(schema_1(&dir.0, false));
        fs::write(dir.0.join(TAGOUT_RESTORE_MARKER), b"").unwrap();
        let tagout = Tagout::open(&dir.0);
        assert_eq!(
            tagout.state(),
            &TagoutState::NeedsReconcile {
                cause: ReconcileCause::Restored
            }
        );
        assert!(dir.0.join(TAGOUT_RESTORE_MARKER).exists());
        assert_eq!(tagout.tags().len(), 1);
    }

    #[test]
    fn a_move_that_fails_leaves_the_database_as_it_was_and_stops_writes() {
        let dir = Dir::new();
        let conn = schema_1(&dir.0, false);
        // The last step of the move fails: the earlier ones are undone.
        conn.execute_batch("ALTER TABLE tag_events ADD COLUMN user_id TEXT;")
            .unwrap();
        drop(conn);
        let tagout = Tagout::open(&dir.0);
        assert!(matches!(tagout.state(), TagoutState::Unavailable { .. }));
        assert_eq!(
            tagout.check_write("p", "e9", "OTHER").unwrap_err().code,
            ErrorCode::TagUnknown
        );
        assert_eq!(version(&dir.0), 1);
        let columns: Vec<String> = Connection::open(dir.0.join(TAGOUT_DB))
            .unwrap()
            .prepare("SELECT name FROM pragma_table_info('equipment_tags')")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(!columns.iter().any(|c| c == "placed_by_source"));
        assert_eq!(read_revision(&dir.0).unwrap(), Some(4));
    }

    #[test]
    fn a_database_whose_rows_cannot_be_read_is_left_at_schema_1() {
        let broken: [&str; 3] = [
            "UPDATE meta SET value = 'x' WHERE key = 'revision';",
            "DELETE FROM meta WHERE key = 'revision';",
            "UPDATE equipment_tags SET placed_from = 'not json';",
        ];
        for statement in broken {
            let dir = Dir::new();
            let conn = schema_1(&dir.0, false);
            conn.execute_batch(statement).unwrap();
            drop(conn);
            let tagout = Tagout::open(&dir.0);
            assert!(
                matches!(tagout.state(), TagoutState::Unavailable { .. }),
                "{statement}"
            );
            drop(tagout);
            assert_eq!(version(&dir.0), 1, "{statement}");
            let columns: Vec<String> = Connection::open(dir.0.join(TAGOUT_DB))
                .unwrap()
                .prepare("SELECT name FROM pragma_table_info('tag_events')")
                .unwrap()
                .query_map([], |row| row.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            assert!(!columns.iter().any(|c| c == "user_source"), "{statement}");
        }
    }

    #[test]
    fn a_database_of_a_later_schema_is_not_opened() {
        let dir = Dir::new();
        drop(Tagout::open(&dir.0));
        Connection::open(dir.0.join(TAGOUT_DB))
            .unwrap()
            .execute_batch("PRAGMA user_version = 3;")
            .unwrap();
        let tagout = Tagout::open(&dir.0);
        assert!(matches!(tagout.state(), TagoutState::Unavailable { .. }));
        assert_eq!(version(&dir.0), 3);
    }
}
