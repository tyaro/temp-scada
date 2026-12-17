//! The host's recording control commands (product-owner design §5), outside
//! the recording registry: the management context, the inspection and the
//! slot (Viewer or above), and the first setup and start, the resume, the
//! stopped reconfiguration, the stop and the owner rebind (Admin, including
//! the synthetic Admin of auth-disabled mode). Each runs under the
//! transition lock ([`AuthHost::gate`](crate::auth_phase::AuthHost::gate))
//! after the role is checked again, like user management. Tauri-independent: the commands of
//! `apps/banto-scada/src-tauri` call these and return the result unchanged.
//!
//! Errors are `{"kind": ...}`: Banto's auth errors (`unauthorized`,
//! `forbidden`, `auth_unavailable`) as the auth commands give them,
//! `{"kind": "recordingUnavailable", "reason"}` when the recording DB is not
//! open, `{"kind": "not_allowed"}` for control while the auth phase admits
//! no recording operation, and the [`SetupFailure`] / [`InspectFailure`]
//! codes otherwise.
use banto_tagclient::RestClient;
use scada_model::Project;
use serde::{Serialize, Serializer};
use serde_json::{json, Value};

use crate::auth::Role;
use crate::auth_phase::PhaseGuard;
use crate::desktop_auth::{CommandError, DesktopAuth};
use crate::recording_gate::{CloseCheck, NO_RECORDING_RUN, OWNER_UNAVAILABLE};
use crate::recording_runtime::{
    new_retention_run_id, InspectFailure, RebindFailure, RecordingRuntime, RetentionEnd,
    RetentionRequest, SetupFailure, StopFailure,
};

/// The audit resource of the recording control commands.
const RESOURCE: &str = "recording";

/// An error of a recording control command.
#[derive(Debug)]
pub enum ControlError {
    Auth(CommandError),
    /// `{"kind": "recordingUnavailable", "reason": ...}`.
    Unavailable(&'static str),
    /// `{"kind": ...}`.
    Refused(&'static str),
}

impl From<CommandError> for ControlError {
    fn from(error: CommandError) -> Self {
        Self::Auth(error)
    }
}

impl From<crate::auth::BantoError> for ControlError {
    fn from(error: crate::auth::BantoError) -> Self {
        Self::Auth(CommandError::Banto(error))
    }
}

impl Serialize for ControlError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Auth(error) => error.serialize(serializer),
            Self::Unavailable(reason) => {
                json!({"kind": "recordingUnavailable", "reason": reason}).serialize(serializer)
            }
            Self::Refused(kind) => json!({ "kind": kind }).serialize(serializer),
        }
    }
}

/// `recording_context(projectJson)` (Viewer): the RecordingManagementContext
/// of this process for the Project.
pub async fn context(
    auth: &DesktopAuth,
    runtime: &RecordingRuntime,
    project: &Project,
) -> Result<Value, ControlError> {
    let host = auth.auth();
    let _lock = host.gate().await;
    host.auth().require_role(Role::Viewer, RESOURCE).await?;
    runtime
        .management_context(project)
        .map_err(ControlError::Unavailable)
}

/// `recording_status(request)` (Viewer): one inspection response.
pub async fn status(
    auth: &DesktopAuth,
    runtime: &RecordingRuntime,
    request: Value,
) -> Result<Value, ControlError> {
    let host = auth.auth();
    let _lock = host.gate().await;
    host.auth().require_role(Role::Viewer, RESOURCE).await?;
    runtime
        .inspect(request)
        .await
        .map_err(|failure| inspect_error(runtime, failure))
}

fn inspect_error(runtime: &RecordingRuntime, failure: InspectFailure) -> ControlError {
    match failure {
        InspectFailure::Unavailable => ControlError::Unavailable(
            runtime
                .unavailable_reason()
                .unwrap_or(crate::recording_runtime::STORE_UNAVAILABLE),
        ),
        failure => ControlError::Refused(failure.as_str()),
    }
}

/// `recording_retention_preview` (Viewer): what a deletion of old records
/// would cover now (`{"kind": "new", ...}`), or the unfinished one to end
/// first (`{"kind": "resume", ...}`). Changes nothing.
pub async fn retention_preview(
    auth: &DesktopAuth,
    runtime: &RecordingRuntime,
) -> Result<Value, ControlError> {
    let host = auth.auth();
    let _lock = host.gate().await;
    host.auth().require_role(Role::Viewer, RESOURCE).await?;
    runtime
        .retention_preview()
        .await
        .map_err(|failure| inspect_error(runtime, failure))
}

/// The recording that a deletion of old records stops first and resumes
/// after it: the one the administrator confirmed, and what a resume needs.
pub struct RetentionRecording<'a> {
    pub session_id: &'a str,
    pub project: &'a Project,
    /// Makes the Hub clients of the resolution and the recording from the
    /// saved Hub, `None` when there is none. Asked before the stop, and again
    /// right before the resume: the Hub's key may be replaced meanwhile.
    pub clients: &'a (dyn Fn() -> Option<(RestClient, RestClient)> + Send + Sync),
}

/// `recording_retention_run(request, recording?)` (Admin): delete what was
/// confirmed on the preview, while nothing records. With `recording`, that
/// recording is stopped first and resumed after, all in this one call.
///
/// Holds the transition lock until it ends (minutes), so no logout, login
/// change or recording operation comes between its parts: a logout asked
/// meanwhile ends the session after the recording has resumed.
///
/// Answers `{"stop", "run", "resume"}`, each `null` when not reached, else
/// `{"ok": true, ...}` with the answer or `{"ok": false, "error"}`; `run` is
/// `{"outcome": "completed" | "remaining" | "failed", "reason",
/// "deletedTicks", "fenceMs", "jobPending", "elapsedMs"}`. A failed stop
/// deletes nothing; `retention_changed` deleted nothing. After a failed
/// deletion the recording resumes too, unless an unfinished job is left,
/// with which it could not. A refusal of the whole call changed nothing.
///
/// Two audit rows with the same entity, the id of this run: the start
/// (`retention_run_start`) before anything changes, and the outcome
/// (`retention_run`). A start alone only says that the outcome was not
/// recorded: the process ended, or that best-effort row failed; the DB's job
/// and fence tell how far it went. The run's jobs are named after it, so the
/// request of a later resume names the run it ends. Without the start row
/// nothing is done (`audit_unavailable`). The stop and the resume have their
/// own rows as always.
pub async fn retention_run(
    auth: &DesktopAuth,
    runtime: &RecordingRuntime,
    request: Value,
    recording: Option<RetentionRecording<'_>>,
) -> Result<Value, ControlError> {
    let host = auth.auth();
    let lock = host.gate().await;
    let actor = host.auth().require_role(Role::Admin, RESOURCE).await?;
    if !lock.phase().admits_registry() {
        return Err(ControlError::Refused("not_allowed"));
    }
    let confirmed = serde_json::from_value::<RetentionRequest>(request.clone())
        .map_err(|_| ControlError::Refused("invalid_request"))?;
    // A recording that could not resume is not stopped.
    if recording.as_ref().is_some_and(|r| (r.clients)().is_none()) {
        return Err(ControlError::Refused("hub_not_configured"));
    }
    let identity = actor.session.identity();
    let run_id = new_retention_run_id();
    if !retention_started(auth, identity, &run_id, &request).await {
        return Err(ControlError::Refused("audit_unavailable"));
    }
    let stop = match &recording {
        Some(r) => Some(stop_locked(auth, runtime, &lock, identity, Some(r.session_id)).await),
        None => None,
    };
    let stopped = !matches!(&stop, Some(Err(_)));
    let run = if stopped {
        let gate = auth.recording_gate().map(|g| &**g);
        Some(runtime.retention_run(gate, &lock, &run_id, confirmed).await)
    } else {
        None
    };
    let (detail, ok) = match &run {
        Some(Ok(run)) => (
            json!({ "request": request, "result": run.to_json() }),
            !matches!(run.end, RetentionEnd::Failed(_)),
        ),
        Some(Err(failure)) => (
            json!({ "request": request, "error": failure.as_str() }),
            false,
        ),
        None => (json!({ "request": request, "error": "not_stopped" }), false),
    };
    host.auth()
        .record(
            identity,
            "retention_run",
            RESOURCE,
            Some(&run_id),
            Some(detail),
            if ok { "ok" } else { "failed" },
        )
        .await;
    let pending = matches!(&run, Some(Ok(run)) if run.job_pending);
    let resume = match recording {
        // The process is about to exit: it would stop the recording again.
        Some(r) if stopped && !pending && !runtime.retention_stopping() => {
            let clients = (r.clients)();
            Some(resume_locked(auth, runtime, &lock, identity, r.project, clients).await)
        }
        _ => None,
    };
    let run = run.map(|run| {
        run.map(|run| run.to_json())
            .map_err(|failure| setup_error(runtime, failure))
    });
    Ok(json!({ "stop": part(stop), "run": part(run), "resume": part(resume) }))
}

/// One part of the answer of [`retention_run`].
fn part(result: Option<Result<Value, ControlError>>) -> Value {
    match result {
        None => Value::Null,
        Some(Ok(mut value)) => {
            value["ok"] = json!(true);
            value
        }
        Some(Err(error)) => {
            let error = serde_json::to_value(&error).unwrap_or_default();
            json!({ "ok": false, "error": error["kind"] })
        }
    }
}

/// The audit row before a deletion; `false` when it was not written.
pub(crate) async fn retention_started(
    auth: &DesktopAuth,
    identity: &crate::auth::UserIdentity,
    run_id: &str,
    request: &Value,
) -> bool {
    let detail = json!({ "request": request });
    auth.auth()
        .auth()
        .record_start(identity, "retention_run_start", RESOURCE, run_id, detail)
        .await
}

/// `recording_initial_setup(projectJson)` (Admin): the first setup and
/// start of the Project's recording plan. `clients` are the Hub clients for
/// the resolution and the recording, `None` when no Hub is configured.
/// Answers the recording phase reached and whether the registry root was
/// installed over it (`{"phase": "running" | "starting", "owner":
/// "installed" | "owner_unavailable"}`): a recording that runs gets its root
/// in the same call, and one whose root cannot be installed keeps running
/// with the slot `owner_unavailable` (design §5). Every accepted call is
/// audited (`initial_setup`, ok or failed).
pub async fn initial_setup(
    auth: &DesktopAuth,
    runtime: &RecordingRuntime,
    project: &Project,
    clients: Option<(RestClient, RestClient)>,
) -> Result<Value, ControlError> {
    let host = auth.auth();
    let lock = host.gate().await;
    let actor = host.auth().require_role(Role::Admin, RESOURCE).await?;
    if !lock.phase().admits_registry() {
        return Err(ControlError::Refused("not_allowed"));
    }
    let result = match clients {
        None => Err(SetupFailure::HubNotConfigured),
        Some((resolve, record)) => runtime.initial_setup(project, resolve, record).await,
    };
    let identity = actor.session.identity();
    let plan_id = project.recording_plan_id();
    match result {
        Ok(phase) => {
            let owner = install(auth, runtime, &lock, project, phase).await;
            let detail = json!({ "phase": phase, "owner": owner });
            host.auth()
                .record_ok(
                    identity,
                    "initial_setup",
                    RESOURCE,
                    plan_id,
                    Some(detail.clone()),
                )
                .await;
            Ok(detail)
        }
        Err(failure) => {
            host.auth()
                .record(
                    identity,
                    "initial_setup",
                    RESOURCE,
                    plan_id,
                    Some(json!({ "error": failure.as_str() })),
                    "failed",
                )
                .await;
            Err(setup_error(runtime, failure))
        }
    }
}

/// The registry root over a recording a control command started (design
/// §5): installed in the same call when it runs, else the slot is
/// `owner_unavailable` and the recording keeps going.
async fn install(
    auth: &DesktopAuth,
    runtime: &RecordingRuntime,
    lock: &PhaseGuard<'_>,
    project: &Project,
    phase: &str,
) -> &'static str {
    match auth.recording_gate() {
        Some(gate) if phase == "running" => {
            match runtime.install_owner(gate, lock, project).await {
                Ok(_) => "installed",
                Err(reason) => reason,
            }
        }
        Some(gate) => {
            gate.set_empty_reason(lock, OWNER_UNAVAILABLE);
            OWNER_UNAVAILABLE
        }
        None => OWNER_UNAVAILABLE,
    }
}

fn setup_error(runtime: &RecordingRuntime, failure: SetupFailure) -> ControlError {
    match failure {
        SetupFailure::Unavailable => ControlError::Unavailable(
            runtime
                .unavailable_reason()
                .unwrap_or(crate::recording_runtime::STORE_UNAVAILABLE),
        ),
        failure => ControlError::Refused(failure.as_str()),
    }
}

/// `recording_resume(projectJson)` (Admin): start the plan the store has
/// applied, after the registry's apply or a restart (design §5, §8-2, §8-7).
/// An installed root is taken back first; a recording that runs is
/// `not_allowed`, an unsettled root `busy`. `clients` are the Hub clients
/// for the fresh resolution and the recording. Answers like the first
/// setup (`{"phase", "owner"}`): the new recording gets a new root in the
/// same call. Every accepted call is audited (`resume`).
pub async fn resume(
    auth: &DesktopAuth,
    runtime: &RecordingRuntime,
    project: &Project,
    clients: Option<(RestClient, RestClient)>,
) -> Result<Value, ControlError> {
    let host = auth.auth();
    let lock = host.gate().await;
    let actor = host.auth().require_role(Role::Admin, RESOURCE).await?;
    if !lock.phase().admits_registry() {
        return Err(ControlError::Refused("not_allowed"));
    }
    let identity = actor.session.identity();
    resume_locked(auth, runtime, &lock, identity, project, clients).await
}

/// [`resume`] for an administrator checked under the held `lock`.
async fn resume_locked(
    auth: &DesktopAuth,
    runtime: &RecordingRuntime,
    lock: &PhaseGuard<'_>,
    identity: &crate::auth::UserIdentity,
    project: &Project,
    clients: Option<(RestClient, RestClient)>,
) -> Result<Value, ControlError> {
    let result = match clients {
        None => Err(SetupFailure::HubNotConfigured),
        Some((resolve, record)) => {
            runtime
                .resume(auth.recording_gate().map(|g| &**g), lock, resolve, record)
                .await
        }
    };
    let result = match result {
        Ok(phase) => {
            let owner = install(auth, runtime, lock, project, phase).await;
            Ok(json!({ "phase": phase, "owner": owner }))
        }
        Err(failure) => Err(failure),
    };
    audited(auth, identity, "resume", None, runtime, result).await
}

/// `recording_reconfigure(projectJson)` (Admin): apply the Project's plan
/// while recording is stopped (design §5). A root left installed over a
/// stopped recording (after the registry's apply) is taken back first, as
/// for the resume; a running recording is `not_allowed`. Never
/// starts recording. `resolve` reads the Hub only when the plan's members
/// need a new mapping. Answers `{"applied": "applied" | "unchanged",
/// "enabled"}`. Every accepted call is audited (`reconfigure`).
pub async fn reconfigure(
    auth: &DesktopAuth,
    runtime: &RecordingRuntime,
    project: &Project,
    resolve: Option<RestClient>,
) -> Result<Value, ControlError> {
    let host = auth.auth();
    let lock = host.gate().await;
    let actor = host.auth().require_role(Role::Admin, RESOURCE).await?;
    if !lock.phase().admits_registry() {
        return Err(ControlError::Refused("not_allowed"));
    }
    // A root over a running recording stays (changes then go through the
    // registry); one left over a stopped recording is taken back first.
    let result = runtime
        .reconfigure(auth.recording_gate().map(|g| &**g), &lock, project, resolve)
        .await
        .map(|done| {
            json!({
                "applied": if done.changed { "applied" } else { "unchanged" },
                "enabled": done.enabled,
            })
        });
    audited(
        auth,
        actor.session.identity(),
        "reconfigure",
        project.recording_plan_id(),
        runtime,
        result,
    )
    .await
}

/// Audits a control command's outcome (resource `recording`) and returns it.
async fn audited(
    auth: &DesktopAuth,
    identity: &crate::auth::UserIdentity,
    action: &str,
    entity: Option<&str>,
    runtime: &RecordingRuntime,
    result: Result<Value, SetupFailure>,
) -> Result<Value, ControlError> {
    let audit = auth.auth().auth();
    match result {
        Ok(detail) => {
            audit
                .record_ok(identity, action, RESOURCE, entity, Some(detail.clone()))
                .await;
            Ok(detail)
        }
        Err(failure) => {
            audit
                .record(
                    identity,
                    action,
                    RESOURCE,
                    entity,
                    Some(json!({ "error": failure.as_str() })),
                    "failed",
                )
                .await;
            Err(setup_error(runtime, failure))
        }
    }
}

/// `recording_slot` (Viewer): the registry slot (design §4), as
/// `{"state": "installed", "generation": n, "scope": <wire scope>}` or `{"state": "empty",
/// "reason": "no_recording_run" | "store_unavailable" | "owner_unavailable"}`.
pub async fn slot(auth: &DesktopAuth, runtime: &RecordingRuntime) -> Result<Value, ControlError> {
    let host = auth.auth();
    let _lock = host.gate().await;
    host.auth().require_role(Role::Viewer, RESOURCE).await?;
    Ok(match auth.recording_gate().map(|gate| gate.slot()) {
        Some(Ok(installed)) => json!({"state": "installed",
            "generation": installed.generation, "scope": installed.scope}),
        Some(Err(reason)) => json!({"state": "empty", "reason": reason}),
        None => json!({"state": "empty", "reason": runtime
            .unavailable_reason()
            .unwrap_or(NO_RECORDING_RUN)}),
    })
}

/// `recording_stop` (Admin): stop the recording without changing the plan
/// (design §5). An installed root is taken back by its handoff first; while
/// it holds unsettled work the stop is `busy` and nothing changes. Answers
/// `{"phase": "joined"}`. Every accepted call is audited (`stop`).
pub async fn stop(auth: &DesktopAuth, runtime: &RecordingRuntime) -> Result<Value, ControlError> {
    let host = auth.auth();
    let lock = host.gate().await;
    let actor = host.auth().require_role(Role::Admin, RESOURCE).await?;
    if !lock.phase().admits_registry() {
        return Err(ControlError::Refused("not_allowed"));
    }
    stop_locked(auth, runtime, &lock, actor.session.identity(), None).await
}

/// [`stop`] for an administrator checked under the held `lock`. With
/// `expected_session` only that recording is stopped; any other state is
/// `recording_changed` and nothing changes.
async fn stop_locked(
    auth: &DesktopAuth,
    runtime: &RecordingRuntime,
    lock: &PhaseGuard<'_>,
    identity: &crate::auth::UserIdentity,
    expected_session: Option<&str>,
) -> Result<Value, ControlError> {
    let Some(gate) = auth.recording_gate() else {
        return Err(ControlError::Unavailable(
            runtime.unavailable_reason().unwrap_or(NO_RECORDING_RUN),
        ));
    };
    let result = match expected_session {
        Some(session) => runtime.stop_session(gate, lock, session).await,
        None => runtime.stop(gate, lock).await,
    };
    let (detail, outcome) = match &result {
        Ok(phase) => (json!({ "phase": phase }), "ok"),
        Err(failure) => (json!({ "error": failure.as_str() }), "failed"),
    };
    auth.auth()
        .auth()
        .record(identity, "stop", RESOURCE, None, Some(detail), outcome)
        .await;
    match result {
        Ok(phase) => Ok(json!({ "phase": phase })),
        Err(StopFailure::Unavailable) => Err(ControlError::Unavailable(
            runtime
                .unavailable_reason()
                .unwrap_or(crate::recording_runtime::STORE_UNAVAILABLE),
        )),
        Err(failure) => Err(ControlError::Refused(failure.as_str())),
    }
}

/// `recording_owner_rebind(projectJson)` (Admin): give the running
/// recording a new root whose operations context is the Project's current
/// ID and revision (design §7.2, §8.1-1), after the Project was edited. The
/// recording is not stopped. An unsettled root is `busy` and nothing
/// changes; without a root or a running recording it is `not_allowed`.
/// Answers `{"owner": "installed" | "owner_unavailable"}`. Every accepted
/// call is audited (`owner_rebind`).
pub async fn owner_rebind(
    auth: &DesktopAuth,
    runtime: &RecordingRuntime,
    project: &Project,
) -> Result<Value, ControlError> {
    let host = auth.auth();
    let lock = host.gate().await;
    let actor = host.auth().require_role(Role::Admin, RESOURCE).await?;
    if !lock.phase().admits_registry() {
        return Err(ControlError::Refused("not_allowed"));
    }
    let result = match auth.recording_gate() {
        Some(gate) => runtime.rebind_owner(gate, &lock, project).await,
        None => Err(RebindFailure::NotAllowed),
    };
    let (detail, outcome) = match &result {
        Ok(owner) => (json!({ "owner": owner }), "ok"),
        Err(failure) => (json!({ "error": failure.as_str() }), "failed"),
    };
    host.auth()
        .record(
            actor.session.identity(),
            "owner_rebind",
            RESOURCE,
            project.recording_plan_id(),
            Some(detail.clone()),
            outcome,
        )
        .await;
    match result {
        Ok(_) => Ok(detail),
        Err(RebindFailure::Unavailable) => Err(ControlError::Unavailable(
            runtime
                .unavailable_reason()
                .unwrap_or(crate::recording_runtime::STORE_UNAVAILABLE),
        )),
        Err(failure) => Err(ControlError::Refused(failure.as_str())),
    }
}

/// What closing the window asks of the user first (design §6.1, the
/// confirmation dialog). No role is checked and no lock taken: the window
/// closes whoever is signed in, and the exit sequence decides again by
/// itself. A host whose auth did not start has no recording gate.
pub fn close_check(auth: Option<&DesktopAuth>) -> CloseCheck {
    auth.and_then(DesktopAuth::recording_gate)
        .map_or(CloseCheck::Close, |gate| gate.close_check())
}

/// The exit sequence (design §6) within `limit`, under the transition lock
/// so no registry or control command runs meanwhile. Without a recording
/// gate or store there is nothing to stop. A running deletion of old records
/// is asked to stop after its current job; past `limit` the process exits
/// during the job, which is finished after the next start.
pub async fn exit(
    auth: &DesktopAuth,
    runtime: &RecordingRuntime,
    limit: std::time::Duration,
) -> crate::recording_runtime::ExitOutcome {
    runtime.stop_retention();
    let started = std::time::Instant::now();
    let Ok(lock) = tokio::time::timeout(limit, auth.auth().gate()).await else {
        return crate::recording_runtime::ExitOutcome::Interrupted;
    };
    let left = limit.saturating_sub(started.elapsed());
    runtime
        .exit(auth.recording_gate().map(|gate| &**gate), &lock, left)
        .await
}

#[cfg(test)]
mod tests;
