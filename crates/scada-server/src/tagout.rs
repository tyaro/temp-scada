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
const SCHEMA_VERSION: i64 = 1;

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
    pub placed_by: String,
    pub placed_at_ms: u64,
    pub placed_from: TagTerminal,
    pub reason: String,
    /// The external names the equipment's writable slots resolved to when
    /// placed, as stated by the placing terminal.
    pub targets: Vec<String>,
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
    pub user: String,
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
        let conn = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| corrupt("cannot open", e))?;
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(|e| corrupt("cannot read", e))?;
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
        Ok(match tagged {
            Some(tag) => WriteCheck::TaggedOut {
                tag: Box::new(tag.clone()),
            },
            None => WriteCheck::Clear,
        })
    }

    pub(crate) fn place(
        &mut self,
        request: &PlaceTag,
        user: &str,
        phase: ServerPhase,
        terminal: &TagTerminal,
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
        if phase != ServerPhase::Commissioning {
            return Err(self.refuse(&refusal, user, phase, terminal, auth_unavailable()));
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
            placed_by: user.to_owned(),
            placed_at_ms: now_ms(),
            placed_from: terminal.clone(),
            reason,
            targets,
        };
        self.transaction(true, |tx| {
            tx.execute(
                "INSERT INTO equipment_tags (id, project_id, equipment_id, equipment_code, \
                 placed_by, placed_at_ms, placed_from, reason, targets) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    tag.id.to_string(),
                    tag.project_id,
                    tag.equipment_id,
                    tag.equipment_code,
                    tag.placed_by,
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

    pub(crate) fn remove(
        &mut self,
        request: &RemoveTag,
        user: &str,
        phase: ServerPhase,
        terminal: &TagTerminal,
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
        if phase != ServerPhase::Commissioning {
            return Err(self.refuse(&refusal, user, phase, terminal, auth_unavailable()));
        }
        let Some(tag) = current.clone().filter(|t| t.id == request.tag_id) else {
            let error = ServerError::new(
                ErrorCode::TagChanged,
                "the tag shown is no longer the tag of this equipment; read the tags again",
            );
            return Err(self.refuse(&refusal, user, phase, terminal, error));
        };
        if tag.placed_by != user && reason.is_none() {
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
        user: &str,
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
                "SELECT seq, kind, tag_id, user, phase, terminal, at_ms, project_id, \
                 equipment_id, equipment_code, reason, refusal \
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
                    row.get::<_, String>(5)?,
                    row.get::<_, i64>(6)?,
                    row.get::<_, Option<String>>(7)?,
                    row.get::<_, Option<String>>(8)?,
                    row.get::<_, Option<String>>(9)?,
                    row.get::<_, Option<String>>(10)?,
                    row.get::<_, Option<String>>(11)?,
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
                phase,
                terminal,
                at_ms,
                project_id,
                equipment_id,
                code,
                reason,
                refusal,
            ) = row.map_err(|e| corrupt("cannot read", e))?;
            events.push(TagEvent {
                seq,
                kind: from_text(&kind)?,
                tag_id: tag_id
                    .map(|t| t.parse())
                    .transpose()
                    .map_err(|_| bad_row())?,
                user,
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
        user: &str,
        phase: ServerPhase,
        terminal: &TagTerminal,
        error: ServerError,
    ) -> ServerError {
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
    user: &'a str,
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
        "INSERT INTO tag_events (kind, tag_id, user, phase, terminal, at_ms, project_id, \
         equipment_id, equipment_code, reason, refusal) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            text(&row.kind),
            row.tag_id.map(|t| t.to_string()),
            row.user,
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
            "SELECT id, project_id, equipment_id, equipment_code, placed_by, placed_at_ms, \
             placed_from, reason, targets FROM equipment_tags ORDER BY placed_at_ms, id",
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
                row.get::<_, i64>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, String>(8)?,
            ))
        })
        .map_err(|e| corrupt("cannot read", e))?;
    let mut tags = Vec::new();
    for row in rows {
        let (id, project_id, equipment_id, equipment_code, placed_by, at, from, reason, targets) =
            row.map_err(|e| corrupt("cannot read", e))?;
        tags.push(EquipmentTag {
            id: id.parse().map_err(|_| bad_row())?,
            project_id,
            equipment_id,
            equipment_code,
            placed_by,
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
        "tags are placed and removed only in the commissioning phase until the server can verify users",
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
                "u",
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
            .place(&place("p", "e1", &[]), "u", P, &here())
            .unwrap_err();
        assert_eq!(again.code, ErrorCode::AlreadyTagged);
        let stale = tagout
            .remove(&remove("p", "e1", TagId::generate()), "u", P, &here())
            .unwrap_err();
        assert_eq!(stale.code, ErrorCode::TagChanged);

        tagout
            .remove(&remove("p", "e1", tag.id), "u", P, &here())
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
            let error = tagout.place(&request, "u", P, &here()).unwrap_err();
            assert_eq!(error.code, ErrorCode::InvalidRequest, "{request:?}");
        }
        assert!(kinds(&tagout).is_empty());

        // Removing another user's tag needs a reason.
        let tag = tagout
            .place(&place("p", "e1", &[]), "a", P, &here())
            .unwrap();
        let error = tagout
            .remove(&remove("p", "e1", tag.id), "b", P, &here())
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidRequest);
        let mut with_reason = remove("p", "e1", tag.id);
        with_reason.reason = Some("交代".into());
        tagout.remove(&with_reason, "b", P, &here()).unwrap();
    }

    #[test]
    fn outside_commissioning_placing_and_removing_are_refused_and_recorded() {
        let dir = Dir::new();
        let mut tagout = Tagout::open(&dir.0);
        let tag = tagout
            .place(&place("p", "e1", &[]), "u", P, &here())
            .unwrap();
        let operational = ServerPhase::Operational;
        let error = tagout
            .place(&place("p", "e2", &[]), "u", operational, &here())
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::AuthUnavailable);
        let error = tagout
            .remove(&remove("p", "e1", tag.id), "u", operational, &here())
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::AuthUnavailable);
        assert_eq!(tagout.list().unwrap().tags.len(), 1);
        let history = tagout.history(1).unwrap();
        assert_eq!(history[0].phase, operational);
        assert_eq!(history[0].refusal, Some(ErrorCode::AuthUnavailable));
        assert_eq!(history[0].tag_id, Some(tag.id));
    }

    #[test]
    fn tags_survive_a_restart() {
        let dir = Dir::new();
        let tag = {
            let mut tagout = Tagout::open(&dir.0);
            tagout
                .place(&place("p", "e1", &["T"]), "u", P, &here())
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
                .place(&place("p", "e1", &["T"]), "u", P, &here())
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
            .place(&place("p", "e1", &["T"]), "u", P, &here())
            .unwrap();
        assert!(tagout.confirm_reconciled("  ", "u", P, &here()).is_err());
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
            .confirm_reconciled("現場の札と照合した", "u", P, &here())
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
                .place(&place("p", "e1", &[]), "u", P, &here())
                .unwrap();
        }
        fs::copy(dir.0.join(TAGOUT_DB), &backup).unwrap();
        {
            let mut tagout = Tagout::open(&dir.0);
            tagout
                .place(&place("p", "e2", &[]), "u", P, &here())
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
                .place(&place("p", "e1", &["T1"]), "u", P, &here())
                .unwrap();
        }
        for file in [TAGOUT_DB, TAGOUT_REVISION_FILE] {
            fs::copy(dir.0.join(file), backup.0.join(file)).unwrap();
        }
        {
            let mut tagout = Tagout::open(&dir.0);
            tagout
                .place(&place("p", "e2", &["T2"]), "u", P, &here())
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
            .confirm_reconciled("現場の札と照合した", "u", P, &here())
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
                .place(&place("p", "e1", &["T1"]), "u", P, &here())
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
            .confirm_reconciled("照合した", "u", P, &here())
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::RecordFailed);
        assert!(matches!(tagout.state(), TagoutState::NeedsReconcile { .. }));
        assert_ne!(
            kinds(&tagout).last(),
            Some(&(TagEventKind::Reconciled, None))
        );
        fs::remove_dir_all(dir.0.join(TAGOUT_RESTORE_MARKER)).unwrap();
        tagout
            .confirm_reconciled("照合した", "u", P, &here())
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
                .place(&place("p", "e1", &["T1"]), "u", P, &here())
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
            .confirm_reconciled("照合した", "u", P, &here())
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
            .place(&place("p", "e1", &["T"]), "u", P, &here())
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
            .place(&place("p", "e1", &["T"]), "u", P, &here())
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
                .place(&place("p", "e1", &[]), "u", P, &here())
                .unwrap();
            drop(tagout);
            fs::copy(&db, &older).unwrap();
            let mut tagout = Tagout::open(&dir.0);
            tagout
                .place(&place("p", "e2", &[]), "u", P, &here())
                .unwrap();
            drop(tagout);
            fs::copy(&db, &newer).unwrap();
            let mut tagout = Tagout::open(&dir.0);
            tagout
                .place(&place("p", "e3", &[]), "u", P, &here())
                .unwrap();
        }
        // Restored to the older backup and reconciled.
        fs::copy(&older, &db).unwrap();
        let mut tagout = Tagout::open(&dir.0);
        assert!(matches!(tagout.state(), TagoutState::NeedsReconcile { .. }));
        tagout
            .confirm_reconciled("照合した", "u", P, &here())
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
                .place(&place("p", "e1", &[]), "u", P, &here())
                .unwrap();
            tagout
                .place(&place("p", "e2", &[]), "u", P, &here())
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
                .place(&place("p", "e1", &[]), "u", P, &here())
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
}
