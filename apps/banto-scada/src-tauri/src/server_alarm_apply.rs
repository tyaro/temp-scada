//! Applying the alarm definitions to the alarm server through the server
//! (#480 P6b-4a, design `docs/design/runtime/alarm-server-connection.md`
//! §4, §9 Q6/Q7). The Editor's screen (P6b-4b) is not here: these are the
//! host's commands and their rules.
//!
//! - The list sent ("送る列") is picked here, in Rust, from the **saved**
//!   Project the webview names by `fileId`: the `source.kind = "bit"`
//!   definitions of `alarms.definitions`, in order, each the saved JSON
//!   without the terminal-only ackOnSilence flag and the translations (`scada_server::alarm_sending_list`, which also gives the
//!   RFC 8785 hash). The kept rows' Project indexes go back to the screen so
//!   the alarm server's `problems[].index` can be shown on the Project's
//!   rows; the threshold definitions left out are listed. No kept
//!   definition: the apply is refused.
//! - The revision is not in the Project (Q6): the screen's `GET` decides it
//!   ([`plan_put`]): same Project and hash → already applied (not sent);
//!   same Project, other hash → `revision + 1`; nothing applied → 1;
//!   another Project → the takeover, with 1.
//! - The `If-Match` is the `ETag` of the `GET` the screen showed, passed back
//!   by the webview; a 412 is returned, never answered by reading and
//!   sending again. The hash the screen confirmed must still be the saved
//!   Project's (`projectChanged` otherwise).
//! - The person's session must be the one the screen showed and have
//!   `alarm.define` ([`SessionHolder::for_define`]). Sent once. Without an
//!   answer the definitions are read again: "applied" only if the Project,
//!   revision and hash are the ones sent.
//! - The translations (#607 L5b, `docs/design/runtime/alarm-translation.md`
//!   §4) come from the same saved Project and are stored by the server,
//!   never sent to the alarm server: after the definitions are known to be
//!   applied, or alone ([`server_alarm_translations_apply`]). They are
//!   stored holding the session, asked again right before the write, so a
//!   logout or another login before it stores nothing.

use std::path::Path;
use std::time::Instant;

use scada_host::alarm_project::{file_hash, project_document};
use scada_host::project_file::FILE_LIMIT;
use scada_model::alarms::AlarmTexts;
use scada_model::Project;
use scada_server::{
    alarm_sending_list, AlarmApplyPrecondition, AlarmConnectionId, AlarmDefinitions,
    AlarmDefinitionsApplied, AlarmDefinitionsPut, AlarmDefinitionsState, AlarmDefinitionsTakeover,
    AlarmDefinitionsVersion, AlarmExcludedDefinition, AlarmSendingError, AlarmSessionToken,
    AlarmTranslations, AlarmTranslationsApply, AlarmTranslationsSource, ErrorCode, ServerError,
    TerminalClient, ALARM_TRANSLATIONS_UNREADABLE,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Runtime, State};

use crate::app_mode::{AppMode, Guarded};
use crate::project::ProjectFileState;
use crate::server::ServerHost;
use crate::server_alarm_session::{changed, end_lapsed, no_session, ServerAlarmSessionState};

/// The list sent, as the screen sees it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sending {
    pub project_id: String,
    /// The kept definitions without the terminal-only buzzer policy.
    pub definitions: Vec<Value>,
    /// The Project row (`alarms.definitions` index) of each kept one.
    pub indexes: Vec<usize>,
    /// RFC 8785 SHA-256 of `definitions`.
    pub hash: String,
    /// The translations of `definitions`; the screen gets their hash and
    /// number ([`TranslationsStatus`]).
    #[serde(skip)]
    pub texts: AlarmTexts,
    #[serde(skip)]
    pub texts_hash: String,
    #[serde(skip)]
    pub source: AlarmTranslationsSource,
}

/// Why the saved Project gives no list to apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ApplyRefusal {
    /// The `fileId` names no file of this process.
    UnknownFile,
    /// The saved file is not a readable Project.
    InvalidProject,
    /// No definition the alarm server accepts (bit only, Q7).
    NoDefinitions,
    /// A number of a kept definition has no canonical form.
    NotCanonical,
    /// The saved Project's list is not the one the screen confirmed.
    ProjectChanged,
    /// Another Project is applied: the takeover is the way.
    OtherProject,
    /// The takeover is only for another Project applied.
    NotOtherProject,
}

/// The saved Project's list, or why there is none, with the definitions
/// left out either way.
#[derive(Debug, Clone, PartialEq)]
pub struct Picked {
    pub sending: Result<Sending, ApplyRefusal>,
    pub excluded: Vec<AlarmExcludedDefinition>,
}

/// Picks the list from a saved Project document, read from a file of
/// `file_hash`.
pub fn pick(document: &Value, file_hash: String) -> Picked {
    let (project_id, source) = match Project::from_json(&document.to_string()) {
        Ok(project) => (
            project.id().to_owned(),
            AlarmTranslationsSource {
                project_revision: project.revision(),
                file_hash,
            },
        ),
        Err(_) => {
            return Picked {
                sending: Err(ApplyRefusal::InvalidProject),
                excluded: Vec::new(),
            }
        }
    };
    let definitions = document
        .get("alarms")
        .and_then(|alarms| alarms.get("definitions"))
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));
    match alarm_sending_list(&definitions) {
        Ok(list) => Picked {
            sending: Ok(Sending {
                project_id,
                definitions: list.definitions,
                indexes: list.indexes,
                hash: list.hash,
                texts: list.texts,
                texts_hash: list.texts_hash,
                source,
            }),
            excluded: list.excluded,
        },
        Err(AlarmSendingError::Empty { excluded }) => Picked {
            sending: Err(ApplyRefusal::NoDefinitions),
            excluded,
        },
        Err(AlarmSendingError::NotArray) => Picked {
            sending: Err(ApplyRefusal::InvalidProject),
            excluded: Vec::new(),
        },
        Err(AlarmSendingError::Canonical(_)) => Picked {
            sending: Err(ApplyRefusal::NotCanonical),
            excluded: Vec::new(),
        },
    }
}

/// Reads the saved file again and picks its list.
pub fn pick_file(path: &Path) -> Picked {
    let refused = |reason| Picked {
        sending: Err(reason),
        excluded: Vec::new(),
    };
    match std::fs::metadata(path) {
        Ok(meta) if meta.len() <= FILE_LIMIT => {}
        _ => return refused(ApplyRefusal::InvalidProject),
    }
    let Ok(bytes) = std::fs::read(path) else {
        return refused(ApplyRefusal::InvalidProject);
    };
    match project_document(path, &bytes) {
        Ok(document) => pick(&document, file_hash(&bytes)),
        Err(_) => refused(ApplyRefusal::InvalidProject),
    }
}

/// How the saved list stands against what the alarm server applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Comparison {
    /// The same Project and hash: nothing to apply.
    Same,
    /// The same Project, another hash: changes not applied yet.
    Differs,
    /// Another Project is applied.
    OtherProject,
    /// Nothing applied.
    NotApplied,
    /// The alarm server is for another Hub: not applied there.
    UnknownHub,
}

/// Compares the list with the applied state.
pub fn compare(sending: &Sending, state: &AlarmDefinitionsState) -> Comparison {
    match state {
        AlarmDefinitionsState::NotApplied => Comparison::NotApplied,
        AlarmDefinitionsState::UnknownHub => Comparison::UnknownHub,
        AlarmDefinitionsState::Applied(version) if version.project_id != sending.project_id => {
            Comparison::OtherProject
        }
        AlarmDefinitionsState::Applied(version) if version.hash == sending.hash => Comparison::Same,
        AlarmDefinitionsState::Applied(_) => Comparison::Differs,
    }
}

/// The applied version the screen showed (from its `GET`), given back with
/// an apply: the precondition and the revision come from it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AppliedBasis {
    pub etag: String,
    pub project_id: String,
    pub revision: u64,
    pub hash: String,
}

/// What an apply of `sending` over `applied` sends (Q6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PutPlan {
    Send {
        revision: u64,
        precondition: AlarmApplyPrecondition,
    },
    /// The same Project and hash are applied: not sent.
    AlreadyApplied,
    Refused(ApplyRefusal),
}

pub fn plan_put(sending: &Sending, applied: Option<&AppliedBasis>) -> PutPlan {
    match applied {
        None => PutPlan::Send {
            revision: 1,
            precondition: AlarmApplyPrecondition::NoneApplied,
        },
        Some(basis) if basis.project_id != sending.project_id => {
            PutPlan::Refused(ApplyRefusal::OtherProject)
        }
        Some(basis) if basis.hash == sending.hash => PutPlan::AlreadyApplied,
        Some(basis) => PutPlan::Send {
            revision: basis.revision + 1,
            precondition: AlarmApplyPrecondition::IfMatch {
                etag: basis.etag.clone(),
            },
        },
    }
}

/// The takeover of another Project's applied version: revision 1, from
/// that Project, `If-Match` its `ETag`.
pub fn plan_takeover(
    sending: &Sending,
    applied: Option<&AppliedBasis>,
    connection_id: AlarmConnectionId,
    hub_id: &str,
) -> Result<AlarmDefinitionsTakeover, ApplyRefusal> {
    match applied {
        Some(basis) if basis.project_id != sending.project_id => Ok(AlarmDefinitionsTakeover {
            connection_id,
            hub_id: hub_id.to_owned(),
            from_project_id: basis.project_id.clone(),
            project_id: sending.project_id.clone(),
            revision: 1,
            hash: sending.hash.clone(),
            definitions: sending.definitions.clone(),
            if_match: basis.etag.clone(),
        }),
        _ => Err(ApplyRefusal::NotOtherProject),
    }
}

/// Whether the definitions read after an unanswered apply are the version
/// sent (same Project, revision and hash).
pub fn is_sent(
    read: &AlarmDefinitions,
    connection_id: AlarmConnectionId,
    hub_id: &str,
    project_id: &str,
    revision: u64,
    hash: &str,
) -> bool {
    // Read under the connection the request went to: a server configured
    // since then says nothing of it (#549 Codex).
    read.connection_id == connection_id
        && scada_server::same_hub_id(&read.hub_id, hub_id)
        && matches!(&read.state, AlarmDefinitionsState::Applied(v)
        if v.project_id == project_id && v.revision == revision && v.hash == hash)
}

/// How the saved Project's translations stand against the applied ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TranslationsComparison {
    /// The alarms already show these (or none and there are none).
    Same,
    /// The definitions are applied, other translations are shown.
    Differs,
    /// The definitions are not applied: their apply takes these along.
    WithDefinitions,
    /// The applied translations cannot be read (the originals are shown).
    Unreadable,
    /// The alarms show these, but the server's file is not that set any
    /// more: applying them writes it again.
    NotStored,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationsStatus {
    pub comparison: TranslationsComparison,
    /// Given back with an apply: the applied set's id, `unreadable`, or
    /// null.
    pub basis: Option<String>,
    /// The hash of the saved Project's translations and their number.
    pub texts_hash: String,
    pub count: usize,
    /// Whether the alarms of the applied definitions show a translation.
    pub showing: bool,
}

pub fn translations_status(
    sending: &Sending,
    definitions: &AlarmDefinitions,
    applied: AlarmTranslations,
) -> TranslationsStatus {
    let shown = match &definitions.state {
        AlarmDefinitionsState::Applied(v) => applied.current.filter(|current| {
            current.is_for(
                &definitions.hub_id,
                &AlarmDefinitionsVersion {
                    project_id: v.project_id.clone(),
                    revision: v.revision,
                    hash: v.hash.clone(),
                },
            )
        }),
        _ => None,
    };
    let same = match &shown {
        Some(shown) => shown.texts_hash == sending.texts_hash,
        None => sending.texts.is_empty(),
    };
    let comparison = if compare(sending, &definitions.state) != Comparison::Same {
        TranslationsComparison::WithDefinitions
    } else if applied.basis.as_deref() == Some(ALARM_TRANSLATIONS_UNREADABLE) {
        TranslationsComparison::Unreadable
    } else if same && !applied.stored {
        TranslationsComparison::NotStored
    } else if same {
        TranslationsComparison::Same
    } else {
        TranslationsComparison::Differs
    };
    TranslationsStatus {
        comparison,
        basis: applied.basis,
        texts_hash: sending.texts_hash.clone(),
        count: sending.texts.len(),
        showing: shown.is_some_and(|shown| shown.count > 0),
    }
}

/// The screen's view of the alarm server's definitions against the saved
/// Project.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyStatus {
    /// The `GET`: connection id, Hub id, applied version with its `ETag`.
    pub definitions: AlarmDefinitions,
    pub sending: Option<Sending>,
    /// Why there is no list to send.
    pub refusal: Option<ApplyRefusal>,
    /// The threshold (and other non-bit) definitions not applied.
    pub excluded: Vec<AlarmExcludedDefinition>,
    pub comparison: Option<Comparison>,
    /// The revision an apply would send (none when nothing would be sent
    /// or the takeover is the way, which sends 1).
    pub revision: Option<u64>,
    /// The translations (none without a list).
    pub translations: Option<TranslationsStatus>,
}

/// What became of the translations. The definitions' result stands either
/// way.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum TranslationsOutcome {
    Applied,
    /// The same ones were already shown: nothing was stored.
    Unchanged,
    Failed {
        error: ServerError,
    },
}

/// What an apply or takeover came to.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum ApplyOutcome {
    /// The alarm server's 200 (`unchanged` inside).
    Applied {
        answer: AlarmDefinitionsApplied,
        translations: TranslationsOutcome,
    },
    /// The same version is applied: nothing was sent.
    AlreadyApplied { translations: TranslationsOutcome },
    /// No answer came, but the definitions read again are the version
    /// sent.
    AppliedWithoutAnswer {
        definitions: AlarmDefinitions,
        translations: TranslationsOutcome,
    },
    /// No answer came and the definitions read again are not the version
    /// sent (or could not be read): not applied as far as known; the
    /// operator presses again.
    NotAppliedWithoutAnswer {
        definitions: Option<AlarmDefinitions>,
    },
    /// Refused here; nothing was sent.
    Refused { reason: ApplyRefusal },
}

fn file_path(files: &ProjectFileState, file_id: u64) -> Option<std::path::PathBuf> {
    files.0.path(file_id)
}

/// The alarm server's applied definitions against the saved Project of
/// `file_id` (§4 "適用先の確かめ").
#[tauri::command]
pub async fn server_alarm_definitions_status(
    mode: State<'_, AppMode>,
    files: State<'_, ProjectFileState>,
    server: State<'_, ServerHost>,
    file_id: u64,
) -> Result<ApplyStatus, Guarded<ServerError>> {
    mode.require_editor()?;
    let client = server.client().await.map_err(Guarded::Inner)?;
    let definitions = client.alarm_definitions().await.map_err(Guarded::Inner)?;
    let translations = client
        .embedded()
        .and_then(|client| client.alarm_translations())
        .map_err(Guarded::Inner)?;
    let picked = match file_path(&files, file_id) {
        Some(path) => pick_file(&path),
        None => Picked {
            sending: Err(ApplyRefusal::UnknownFile),
            excluded: Vec::new(),
        },
    };
    Ok(status_of(definitions, picked, translations))
}

pub fn status_of(
    definitions: AlarmDefinitions,
    picked: Picked,
    applied: AlarmTranslations,
) -> ApplyStatus {
    let (sending, refusal) = match picked.sending {
        Ok(sending) => (Some(sending), None),
        Err(reason) => (None, Some(reason)),
    };
    let comparison = sending.as_ref().map(|s| compare(s, &definitions.state));
    let revision = sending.as_ref().and_then(|s| {
        let basis = match &definitions.state {
            AlarmDefinitionsState::Applied(v) => Some(AppliedBasis {
                etag: v.etag.clone(),
                project_id: v.project_id.clone(),
                revision: v.revision,
                hash: v.hash.clone(),
            }),
            AlarmDefinitionsState::NotApplied => None,
            AlarmDefinitionsState::UnknownHub => return None,
        };
        match plan_put(s, basis.as_ref()) {
            PutPlan::Send { revision, .. } => Some(revision),
            _ => None,
        }
    });
    let translations = sending
        .as_ref()
        .map(|s| translations_status(s, &definitions, applied));
    ApplyStatus {
        translations,
        definitions,
        sending,
        refusal,
        excluded: picked.excluded,
        comparison,
        revision,
    }
}

enum Request {
    Put(AlarmDefinitionsPut),
    Takeover(AlarmDefinitionsTakeover),
}

/// Why nothing is sent (the outcome said as it is).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Skip {
    AlreadyApplied,
    Refused(ApplyRefusal),
}

/// The saved Project's list, still the one the screen confirmed: its
/// Project, definitions and translations (each hash covers only its own,
/// #549 Codex).
fn confirmed(
    picked: Picked,
    project_id: &str,
    hash: &str,
    texts_hash: &str,
) -> Result<Sending, ApplyRefusal> {
    let sending = picked.sending?;
    if sending.project_id != project_id || sending.hash != hash || sending.texts_hash != texts_hash
    {
        return Err(ApplyRefusal::ProjectChanged);
    }
    Ok(sending)
}

/// What the plan sends of a confirmed list.
fn request_of(
    sending: &Sending,
    connection_id: AlarmConnectionId,
    hub_id: &str,
    applied: Option<&AppliedBasis>,
    takeover: bool,
) -> Result<Request, Skip> {
    if takeover {
        return plan_takeover(sending, applied, connection_id, hub_id)
            .map(Request::Takeover)
            .map_err(Skip::Refused);
    }
    match plan_put(sending, applied) {
        PutPlan::Send {
            revision,
            precondition,
        } => Ok(Request::Put(AlarmDefinitionsPut {
            connection_id,
            hub_id: hub_id.to_owned(),
            project_id: sending.project_id.clone(),
            revision,
            hash: sending.hash.clone(),
            definitions: sending.definitions.clone(),
            precondition,
        })),
        PutPlan::AlreadyApplied => Err(Skip::AlreadyApplied),
        PutPlan::Refused(reason) => Err(Skip::Refused(reason)),
    }
}

/// The session the screen showed, for one apply.
fn define_token<R: Runtime>(
    app: &AppHandle<R>,
    session: &ServerAlarmSessionState,
    connection_id: AlarmConnectionId,
    generation: u64,
) -> Result<AlarmSessionToken, ServerError> {
    if end_lapsed(app, session) {
        return Err(no_session());
    }
    let token = session
        .lock()
        .for_define(connection_id, generation, Instant::now());
    if token.is_err() {
        changed(app, session);
    }
    token
}

/// Drops the session the alarm server no longer knows.
fn drop_refused<R: Runtime>(
    app: &AppHandle<R>,
    session: &ServerAlarmSessionState,
    token: &AlarmSessionToken,
    error: &ServerError,
) {
    if matches!(
        error.code,
        ErrorCode::AlarmSessionExpired | ErrorCode::AlarmConnectionChanged
    ) && session.lock().drop_if(token)
    {
        changed(app, session);
    }
}

/// Stores the translations of `sending` for the applied `revision` (design
/// §4.2): the server asks the alarm server first, then writes while the
/// session is held here.
#[allow(clippy::too_many_arguments)]
async fn store_translations<R: Runtime>(
    app: &AppHandle<R>,
    session: &ServerAlarmSessionState,
    client: &TerminalClient,
    token: &AlarmSessionToken,
    generation: u64,
    connection_id: AlarmConnectionId,
    hub_id: &str,
    sending: Sending,
    revision: u64,
    basis: Option<String>,
) -> Result<TranslationsOutcome, ServerError> {
    let client = client.embedded()?;
    // A plant without translations asks for nothing more.
    if sending.texts.is_empty() && basis.is_none() {
        let applied = client.alarm_translations()?;
        if applied.basis.is_none() && applied.stored {
            return Ok(TranslationsOutcome::Unchanged);
        }
    }
    let request = AlarmTranslationsApply {
        connection_id,
        hub_id: hub_id.to_owned(),
        definitions: AlarmDefinitionsVersion {
            project_id: sending.project_id,
            revision,
            hash: sending.hash,
        },
        source: sending.source,
        texts: sending.texts,
        texts_hash: sending.texts_hash,
        basis,
    };
    let stored = match client.alarm_translations_check(request, token).await {
        Ok(checked) => {
            let holder = session.lock();
            client.alarm_translations_commit(checked, || {
                holder.still_defines(connection_id, generation, token, Instant::now())
            })
        }
        Err(error) => Err(error),
    };
    match stored {
        Ok(applied) if applied.unchanged => Ok(TranslationsOutcome::Unchanged),
        Ok(_) => Ok(TranslationsOutcome::Applied),
        Err(error) => {
            drop_refused(app, session, token, &error);
            Err(error)
        }
    }
}

impl From<Result<TranslationsOutcome, ServerError>> for TranslationsOutcome {
    fn from(result: Result<TranslationsOutcome, ServerError>) -> Self {
        result.unwrap_or_else(|error| Self::Failed { error })
    }
}

/// What the screen confirmed for one apply.
struct Confirmed {
    file_id: u64,
    connection_id: AlarmConnectionId,
    hub_id: String,
    project_id: String,
    hash: String,
    texts_hash: String,
    basis: Option<String>,
    generation: u64,
}

impl Confirmed {
    fn sending(&self, files: &ProjectFileState) -> Result<Sending, ApplyRefusal> {
        let path = file_path(files, self.file_id).ok_or(ApplyRefusal::UnknownFile)?;
        confirmed(
            pick_file(&path),
            &self.project_id,
            &self.hash,
            &self.texts_hash,
        )
    }
}

async fn apply<R: Runtime>(
    app: AppHandle<R>,
    files: &ProjectFileState,
    server: &ServerHost,
    session: &ServerAlarmSessionState,
    shown: Confirmed,
    applied: Option<AppliedBasis>,
    takeover: bool,
) -> Result<ApplyOutcome, ServerError> {
    let sending = match shown.sending(files) {
        Ok(sending) => sending,
        Err(reason) => return Ok(ApplyOutcome::Refused { reason }),
    };
    let (connection_id, hub_id) = (shown.connection_id, shown.hub_id.as_str());
    let request = match request_of(&sending, connection_id, hub_id, applied.as_ref(), takeover) {
        Ok(request) => Some(request),
        Err(Skip::AlreadyApplied) => None,
        Err(Skip::Refused(reason)) => return Ok(ApplyOutcome::Refused { reason }),
    };
    let token = define_token(&app, session, connection_id, shown.generation)?;
    let client = server.client().await?;
    let translate = |revision| {
        let (sending, basis) = (sending.clone(), shown.basis.clone());
        let (app, client, token) = (&app, &client, &token);
        async move {
            store_translations(
                app,
                session,
                client,
                token,
                shown.generation,
                connection_id,
                hub_id,
                sending,
                revision,
                basis,
            )
            .await
            .into()
        }
    };
    let Some(request) = request else {
        // `plan_put` compared with the version the screen showed.
        let revision = applied.map_or(0, |basis| basis.revision);
        return Ok(ApplyOutcome::AlreadyApplied {
            translations: translate(revision).await,
        });
    };
    let (answer, revision) = match &request {
        Request::Put(put) => (
            client.alarm_definitions_put(put, &token).await,
            put.revision,
        ),
        Request::Takeover(over) => (
            client.alarm_definitions_takeover(over, &token).await,
            over.revision,
        ),
    };
    // Sent: the provisional Engine's gate reads what is applied now
    // (#480 P6b-5a, a pending switch ends at ③).
    crate::alarm_gate::request_check(&app);
    match answer {
        Ok(answer) => {
            let version = &answer.applied;
            let translations =
                if version.project_id == sending.project_id && version.hash == sending.hash {
                    translate(version.revision).await
                } else {
                    TranslationsOutcome::Failed {
                        error: ServerError::new(
                            ErrorCode::AlarmDefinitionsChanged,
                            "the alarm server answered with other definitions than were sent",
                        ),
                    }
                };
            Ok(ApplyOutcome::Applied {
                answer,
                translations,
            })
        }
        Err(error) if error.code == ErrorCode::AlarmUncertain => {
            // Never sent again: read what is applied now.
            let read = client.alarm_definitions().await.ok();
            Ok(match read {
                Some(read)
                    if is_sent(
                        &read,
                        connection_id,
                        hub_id,
                        &sending.project_id,
                        revision,
                        &sending.hash,
                    ) =>
                {
                    ApplyOutcome::AppliedWithoutAnswer {
                        definitions: read,
                        translations: translate(revision).await,
                    }
                }
                read => ApplyOutcome::NotAppliedWithoutAnswer { definitions: read },
            })
        }
        Err(error) => {
            drop_refused(&app, session, &token, &error);
            Err(error)
        }
    }
}

/// Applies the saved Project's list (`PUT`) under the `GET` the screen
/// showed (`connectionId`, `applied`), the hash it confirmed and the
/// session it showed (`generation`). Sent once.
#[tauri::command]
// Each host state is a separate Tauri state argument.
#[allow(clippy::too_many_arguments)]
pub async fn server_alarm_definitions_apply<R: Runtime>(
    app: AppHandle<R>,
    mode: State<'_, AppMode>,
    files: State<'_, ProjectFileState>,
    server: State<'_, ServerHost>,
    session: State<'_, ServerAlarmSessionState>,
    file_id: u64,
    connection_id: AlarmConnectionId,
    hub_id: String,
    applied: Option<AppliedBasis>,
    project_id: String,
    hash: String,
    texts_hash: String,
    basis: Option<String>,
    generation: u64,
) -> Result<ApplyOutcome, Guarded<ServerError>> {
    mode.require_editor()?;
    apply(
        app,
        &files,
        &server,
        &session,
        Confirmed {
            file_id,
            connection_id,
            hub_id,
            project_id,
            hash,
            texts_hash,
            basis,
            generation,
        },
        applied,
        false,
    )
    .await
    .map_err(Guarded::Inner)
}

/// The takeover of another Project's applied version by the saved
/// Project's list, like [`server_alarm_definitions_apply`].
#[tauri::command]
// Each host state is a separate Tauri state argument.
#[allow(clippy::too_many_arguments)]
pub async fn server_alarm_definitions_takeover<R: Runtime>(
    app: AppHandle<R>,
    mode: State<'_, AppMode>,
    files: State<'_, ProjectFileState>,
    server: State<'_, ServerHost>,
    session: State<'_, ServerAlarmSessionState>,
    file_id: u64,
    connection_id: AlarmConnectionId,
    hub_id: String,
    applied: Option<AppliedBasis>,
    project_id: String,
    hash: String,
    texts_hash: String,
    basis: Option<String>,
    generation: u64,
) -> Result<ApplyOutcome, Guarded<ServerError>> {
    mode.require_editor()?;
    apply(
        app,
        &files,
        &server,
        &session,
        Confirmed {
            file_id,
            connection_id,
            hub_id,
            project_id,
            hash,
            texts_hash,
            basis,
            generation,
        },
        applied,
        true,
    )
    .await
    .map_err(Guarded::Inner)
}

/// What an apply of the translations alone came to.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum TranslationsApplyOutcome {
    Applied,
    Unchanged,
    /// Refused here; nothing was stored.
    Refused {
        reason: ApplyRefusal,
    },
}

/// Applies the saved Project's translations alone, for the applied
/// definitions the screen showed (`revision`, `hash`). Nothing is sent to
/// the alarm server but the reads of the permission and the definitions.
#[tauri::command]
// Each host state is a separate Tauri state argument.
#[allow(clippy::too_many_arguments)]
pub async fn server_alarm_translations_apply<R: Runtime>(
    app: AppHandle<R>,
    mode: State<'_, AppMode>,
    files: State<'_, ProjectFileState>,
    server: State<'_, ServerHost>,
    session: State<'_, ServerAlarmSessionState>,
    file_id: u64,
    connection_id: AlarmConnectionId,
    hub_id: String,
    revision: u64,
    project_id: String,
    hash: String,
    texts_hash: String,
    basis: Option<String>,
    generation: u64,
) -> Result<TranslationsApplyOutcome, Guarded<ServerError>> {
    mode.require_editor()?;
    let shown = Confirmed {
        file_id,
        connection_id,
        hub_id,
        project_id,
        hash,
        texts_hash,
        basis,
        generation,
    };
    let sending = match shown.sending(&files) {
        Ok(sending) => sending,
        Err(reason) => return Ok(TranslationsApplyOutcome::Refused { reason }),
    };
    let token = define_token(&app, &session, connection_id, generation).map_err(Guarded::Inner)?;
    let client = server.client().await.map_err(Guarded::Inner)?;
    let outcome = store_translations(
        &app,
        &session,
        &client,
        &token,
        generation,
        connection_id,
        &shown.hub_id,
        sending,
        revision,
        shown.basis.clone(),
    )
    .await
    .map_err(Guarded::Inner)?;
    match outcome {
        TranslationsOutcome::Applied => Ok(TranslationsApplyOutcome::Applied),
        TranslationsOutcome::Unchanged => Ok(TranslationsApplyOutcome::Unchanged),
        TranslationsOutcome::Failed { error } => Err(Guarded::Inner(error)),
    }
}

#[cfg(test)]
#[path = "server_alarm_apply_tests.rs"]
mod tests;
