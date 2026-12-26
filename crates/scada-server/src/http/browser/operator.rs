//! Browser-only sessions. Never expose upstream tokens or desktop handles.
use super::*;
#[path = "samples.rs"]
pub(crate) mod samples;
use crate::{
    ack_access::{
        desktop::{Identity, Login},
        Account,
    },
    alarm_server::texts::Loaded,
    BrowserMode,
};
use std::collections::BTreeSet;

/// The actor sent upstream for an ACK without a personal login (access-policy).
const NOT_LOGGED_IN_ACTOR: &str = "閲覧者";

struct Person {
    account: Arc<dyn Account>,
    issuer: String,
    sub: String,
}

pub(super) struct Connection {
    terminal: TerminalId,
    policy: (BrowserMode, u64),
    pub(super) end: Instant,
    subscription: std::sync::Weak<()>,
    person: Option<Arc<Person>>,
}
impl Connection {
    pub(super) fn new(terminal: TerminalId, policy: (BrowserMode, u64), now: Instant) -> Self {
        Self {
            terminal,
            policy,
            end: now + LIFE,
            subscription: Default::default(),
            person: None,
        }
    }
}

async fn verify(
    shared: &Shared,
    action: &Action,
    previous: Option<Arc<Person>>,
) -> Result<Option<(Arc<Person>, Identity)>, ServerError> {
    let account = match action {
        Action::Login { username, password } => {
            shared
                .ack_access
                .browser_login(Login {
                    username: username.clone(),
                    password: password.clone(),
                })
                .await?
        }
        _ => match &previous {
            Some(person) => person.account.clone(),
            None => return Ok(None),
        },
    };
    let identity = account.desktop().await?;
    identity.validate()?;
    let person = match previous {
        Some(p) if p.issuer == identity.issuer && p.sub == identity.sub => p,
        Some(_) => return Err(unknown_terminal()),
        None => Arc::new(Person {
            account,
            issuer: identity.issuer.clone(),
            sub: identity.sub.clone(),
        }),
    };
    Ok(Some((person, identity)))
}

fn display_controls(shared: &Shared, operate: bool) -> (Option<&str>, bool) {
    let digest = shared
        .browser_view
        .get()
        .and_then(|view| view.operations.get())
        .filter(|_| operate)
        .map(|ops| ops.digest.as_str());
    (digest, shared.ack_access.runtime_enabled())
}
fn permissions(user: &Identity) -> (bool, bool) {
    let privileged = matches!(user.role.as_str(), "admin" | "editor");
    (privileged || user.operate, privileged || user.alarm_ack)
}

#[derive(Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Target {
    connection: crate::AlarmConnectionId,
    generation: u64,
    item: crate::AlarmAckItem,
}

fn target(
    row: &crate::MirrorCondition,
    connection: crate::AlarmConnectionId,
    generation: u64,
) -> Option<Target> {
    use crate::AlarmConditionDisplay::{ActiveUnacked, ReturnedUnacked};
    let c = &row.condition;
    if !matches!(row.ack_mode.as_str(), Some("manual" | "autoOnReturn"))
        || c.acked
        || !matches!(c.display, ActiveUnacked | ReturnedUnacked)
    {
        return None;
    }
    Some(Target {
        connection,
        generation,
        item: crate::AlarmAckItem {
            id: c.id.clone(),
            occurrence: c.occurrence.clone()?,
            recurrence: c.recurrence,
        },
    })
}

fn overview(shared: &Shared) -> Result<serde_json::Value, ServerError> {
    let hub = shared.status()?.hub.state;
    let used = shared.alarm_texts_in_use();
    let alarms = shared
        .browser_alarms()?
        .map(|snapshot| alarm_rows(&snapshot, &used));
    Ok(json!({"hub":hub,"alarms":alarms}))
}

/// The applied translations of these alarms; none of another Hub's or
/// version's. The originals stay beside them, and the page picks the language.
fn texts_of<'a>(
    snapshot: &crate::MirrorSnapshot,
    used: &'a Loaded,
) -> Option<&'a scada_model::alarms::AlarmTexts> {
    used.texts_for(snapshot.hub_id.as_deref(), snapshot.applied.as_ref())
}

/// The list of current alarms. `languages` are those of the applied
/// translations, whether or not an alarm that has one is in the list.
fn alarm_rows(snapshot: &crate::MirrorSnapshot, used: &Loaded) -> serde_json::Value {
    let texts = texts_of(snapshot, used);
    let languages: BTreeSet<_> = texts
        .into_iter()
        .flat_map(|t| t.values().flat_map(|locales| locales.keys()))
        .collect();
    let rows: Vec<_> = snapshot
        .conditions
        .iter()
        .filter(|x| {
            x.condition.display != crate::AlarmConditionDisplay::Normal
                || x.condition.unavailable.is_some()
        })
        .map(|x| {
            let c = &x.condition;
            let mut row = json!({
                "target": target(x, snapshot.connection_id, snapshot.mirror_generation),
                "name": c.name.as_ref().unwrap_or(&c.id),
                "state": c.display,
                "unavailable": c.unavailable.is_some(),
                "message": c.message,
                "time": c.occurred_at_ms,
                "severity": c.severity
            });
            if let Some(t) = texts.and_then(|t| t.get(&c.id)) {
                row["texts"] = json!(t);
            }
            row
        })
        .collect();
    json!({
        "engine": snapshot.engine.state,
        "rows": rows,
        "storageError": snapshot.engine.store_error.is_some(),
        "languages": languages
    })
}

/// The alarm state the diagram's badge and banner draw, in the shape the
/// desktop host gives the same screen code (`server-alarm-feed.ts`). Account
/// names and the upstream's free text (reasons, storage errors) stay here.
fn alarm_display(
    status: &crate::MirrorStatus,
    snapshot: Option<&crate::MirrorSnapshot>,
    used: &Loaded,
) -> serde_json::Value {
    let conditions = |s: &crate::MirrorSnapshot| -> Vec<serde_json::Value> {
        let texts = texts_of(s, used);
        s.conditions
            .iter()
            .map(|c| {
                let mut condition = json!(c);
                if let Some(t) = texts.and_then(|t| t.get(&c.condition.id)) {
                    condition["texts"] = json!(t);
                }
                condition
            })
            .collect()
    };
    json!({
        "source": status.alarm_source,
        "connectionId": snapshot.map(|s| s.connection_id).or(status.connection_id),
        "state": status.state,
        "lastReceivedMs": status.last_received_ms,
        "provisionalGate": status.provisional_gate,
        "mirror": snapshot.map(|s| json!({
            "session": {"id": s.session_id, "generation": s.generation},
            "seq": s.seq,
            "hubId": s.hub_id,
            // Tells that the alarm server keeps the labels (`alarm-labels.md` §5).
            "history": s.history_id.as_ref().zip(s.history_seq)
                .map(|(id, seq)| json!({"id": id, "seq": seq})),
            "engine": {
                "state": s.engine.state,
                "reason": s.engine.reason,
                "pending_reconcile": s.engine.pending_reconcile
            },
            "applied": s.applied.as_ref().map(|a| json!({
                "project_id": a.project_id,
                "revision": a.revision,
                "hash": a.hash,
                "applied_at_ms": a.applied_at_ms,
                "alarms": a.alarms
            })),
            "conditions": conditions(s)
        }))
    })
}

/// One row of the ACK history. The alarm's name comes from the applied
/// definitions only when the row is of that very Project and revision: another
/// Project may reuse the id, and another revision may have renamed the alarm.
fn acked_event(
    e: crate::AlarmEventRow,
    current: Option<&crate::MirrorSnapshot>,
) -> serde_json::Value {
    let same_definitions = |s: &&crate::MirrorSnapshot| {
        s.applied.as_ref().is_some_and(|a| {
            e.project_id.as_ref() == Some(&a.project_id)
                && e.project_revision.and_then(|r| u64::try_from(r).ok()) == Some(a.revision)
        })
    };
    let name = current
        .filter(same_definitions)
        .and_then(|s| {
            s.conditions
                .iter()
                .find(|c| Some(&c.condition.id) == e.alarm_id.as_ref())
        })
        .and_then(|c| c.condition.name.clone());
    // `閲覧者` without a personal id is what this server sends for nobody logged in.
    let nobody = e.actor_source.as_deref() == Some("scada")
        && e.actor_scada_id.is_none()
        && e.actor.as_deref() == Some(NOT_LOGGED_IN_ACTOR);
    json!({
        "time": e.wall_time_ms,
        "alarm": name.or(e.alarm_id),
        "actor": if nobody { Some("未ログイン".to_owned()) } else { e.actor },
        "terminal": e.actor_terminal,
        "personalId": e.actor_scada_id
    })
}

/// The rows a history part reads at once (`ALARM_HISTORY_PAGE` of the screen).
const ALARM_HISTORY_ROWS: u32 = 100;

/// The events of an alarm (`ALARM_ROW_KINDS` of the screen): a table of
/// classes has no other rows, which carry no labels either.
const ALARM_ROW_KINDS: &[&str] = &[
    "occurred",
    "reoccurred",
    "returned",
    "acked",
    "autoAcked",
    "unavailableStarted",
    "unavailableEnded",
    "ended",
];

/// The reasons the history table has a text for (`alarm-banner.ts` and
/// `alarm-list.ts` of the screen; `browser-alarm-history.svelte.test.ts` there
/// keeps the two alike).
const REASON_CODES: &[&str] = &[
    // The end of an alarm.
    "definitionChanged",
    "definitionDeleted",
    "connectionChanged",
    // One alarm cannot be judged.
    "initialValue",
    "stale",
    "bad",
    "unresolved",
    "noValue",
    "typeMismatch",
    "nonFinite",
    // The Engine cannot judge.
    "disconnected",
    "receiveLost",
    "hubMismatch",
    // The Engine does not run.
    "notApplied",
    "noHub",
    "endpointChanged",
    "noConditions",
    "stopped",
    "terminalUnavailable",
    "alarmDbUnavailable",
    "invalidAppliedDefinition",
    "engineStartFailed",
    "engineStopped",
    "authExpired",
    "connectionFailed",
    "alarmDbFailed",
    "engineFailed",
    "confirmationRequired",
    "switchRecoveryFailed",
];

/// A known reason as it is; anything else is `unknown`, whatever it says.
fn reason_code(reason: &str) -> &'static str {
    REASON_CODES
        .iter()
        .find(|code| **code == reason)
        .unwrap_or(&"unknown")
}

/// One row of the alarm history in the alarm server's field names, which the
/// screen code already reads. Only what the history table draws: the person is
/// on the ACK rows alone (never who applied the definitions), the judgement
/// keeps scalars, and a reason is a known code (see [`reason_code`]).
fn history_row(e: crate::AlarmEventRow) -> serde_json::Value {
    let mut detail = serde_json::Map::new();
    for key in ["changedWhileUnavailable", "unacked"] {
        if let Some(value) = e.detail.get(key).filter(|v| v.is_boolean()) {
            detail.insert(key.into(), value.clone());
        }
    }
    if let Some(judgement) = e.detail.get("judgement").and_then(|j| j.as_object()) {
        // A measured value may be text; an object or an array is never drawn.
        let scalar = |v: &serde_json::Value| v.is_number() || v.is_boolean() || v.is_string();
        let shown: serde_json::Map<_, _> = ["value", "limit", "sourceTimestampMs"]
            .into_iter()
            .filter_map(|key| {
                let value = judgement.get(key)?;
                let drawn = if key == "sourceTimestampMs" {
                    value.is_number()
                } else {
                    scalar(value)
                };
                drawn.then(|| (key.to_owned(), value.clone()))
            })
            .collect();
        detail.insert("judgement".into(), shown.into());
    }
    if let Some(reason) = e.detail.get("reason").and_then(|r| r.as_str()) {
        detail.insert("reason".into(), json!(reason_code(reason)));
    }
    let mut row = json!({
        "seq": e.seq,
        "event_id": e.event_id,
        "wall_time_ms": e.wall_time_ms,
        "kind": e.kind,
        "alarm_id": e.alarm_id,
        "occurrence": e.occurrence,
        "recurrence": e.recurrence,
        "project_id": e.project_id,
        "project_revision": e.project_revision,
        "detail": detail
    });
    if e.kind == "acked" {
        row["actor"] = json!(e.actor);
        row["actor_source"] = json!(e.actor_source);
        row["actor_account_uid"] = json!(e.actor_account_uid);
        row["actor_scada_id"] = json!(e.actor_scada_id);
        row["actor_terminal"] = json!(e.actor_terminal);
    }
    row
}

pub(super) async fn respond(
    shared: Arc<Shared>,
    state: Arc<Mutex<Sessions>>,
    headers: HeaderMap,
    action: Action,
) -> Result<Response, ApiError> {
    let device = cookie(&headers, DEVICE).ok_or_else(unknown_terminal)?;
    let (id, name) = shared.browser_terminal(device)?;
    let policy = shared.browser_policy()?;
    let mode = policy.0;
    let mut out = HeaderMap::new();
    let project = matches!(action, Action::Project);
    let monitor = matches!(action, Action::Monitor);
    let login = matches!(action, Action::Login { .. });
    let unauthorized = || StatusCode::UNAUTHORIZED.into_response();
    let (key, previous) = {
        let mut sessions = state.lock().unwrap();
        let now = Instant::now();
        sessions.expire(now);
        if matches!(action, Action::Open) {
            let token = secret()?;
            let key = sha256(token.as_bytes());
            sessions.active.retain(|_, c| c.terminal != id);
            sessions
                .active
                .insert(key, Connection::new(id, policy, now));
            set(&mut out, SESSION, &token, LIFE.as_secs());
            (key, None)
        } else {
            let Some(key) = cookie(&headers, SESSION).map(|s| sha256(s.as_bytes())) else {
                return Ok(unauthorized());
            };
            let Some(c) = sessions.active.get(&key) else {
                return Ok(unauthorized());
            };
            if c.terminal != id || c.policy != policy {
                return Ok(unauthorized());
            }
            if login && (c.person.is_some() || mode != BrowserMode::LoginRequired) {
                return Ok(StatusCode::CONFLICT.into_response());
            }
            (key, c.person.clone())
        }
    };
    // Never hold the session lock while the Hub verifies a password or a live account.
    // `call` of browser.js gives up after 10 s (a write: 60 s), so what must
    // answer within one deadline ends before that.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    let verified =
        tokio::time::timeout_at(deadline, verify(&shared, &action, previous.clone())).await;
    let still = {
        let previous = previous.clone();
        let shared = shared.clone();
        let device = device.to_owned();
        move |sessions: &Sessions| {
            let c = sessions.active.get(&key).ok_or_else(unknown_terminal)?;
            if c.end <= Instant::now()
                || c.person.as_ref().map(Arc::as_ptr) != previous.as_ref().map(Arc::as_ptr)
                || shared.browser_terminal(&device)?.0 != id
                || shared.browser_policy()? != policy
            {
                return Err(unknown_terminal());
            }
            Ok(())
        }
    };
    let current = {
        let (state, still) = (state.clone(), still.clone());
        move || still(&state.lock().unwrap())
    };
    // This public binding only ties a displayed action to its browser session.
    // It cannot replace either of the two required HttpOnly cookies.
    let binding = hex(&sha256(&key));
    if let Action::Operation {
        binding: shown,
        command,
        request,
    } = action
    {
        if binding != shown {
            return Ok(StatusCode::FORBIDDEN.into_response());
        }
        let Some(operations) = shared
            .browser_view
            .get()
            .and_then(|view| view.operations.get())
        else {
            return Ok(StatusCode::NOT_FOUND.into_response());
        };
        let (user, account) = match &verified {
            Ok(Ok(Some((person, user)))) if permissions(user).0 => (
                user.username.clone(),
                Some((
                    person.account.clone(),
                    person.issuer.clone(),
                    person.sub.clone(),
                )),
            ),
            Ok(Ok(None)) if mode == BrowserMode::FullOperationWithoutLogin => {
                ("未ログイン".to_owned(), None)
            }
            _ => return Ok(StatusCode::FORBIDDEN.into_response()),
        };
        current()?;
        let operator = crate::BrowserOperator {
            shared: shared.clone(),
            user,
            terminal: name,
            id,
            current: Arc::new(current),
            account,
        };
        let reads_history = matches!(command, crate::BrowserCommand::History);
        let run = (operations.invoke)(operator.clone(), command, request);
        let response = if reads_history {
            match tokio::time::timeout_at(deadline, run).await {
                Ok(response) => response,
                Err(_) => return Ok(StatusCode::SERVICE_UNAVAILABLE.into_response()),
            }
        } else {
            run.await
        };
        if !operator.current() {
            return Ok(unauthorized());
        }
        // The same login may have lost the permission while the record was
        // read. Only the history: a write that was done keeps its result.
        if reads_history {
            let allowed = tokio::time::timeout_at(deadline, operator.authorize()).await;
            if !matches!(allowed, Ok(Ok(()))) {
                return Ok(StatusCode::FORBIDDEN.into_response());
            }
        }
        return Ok(match response {
            Some(v) => Json(v).into_response(),
            None => StatusCode::BAD_REQUEST.into_response(),
        });
    }
    if let Action::Language { binding: shown } | Action::SetLanguage { binding: shown, .. } =
        &action
    {
        let Ok(Ok(Some((person, _)))) = &verified else {
            return Ok(StatusCode::FORBIDDEN.into_response());
        };
        if *shown != binding {
            return Ok(StatusCode::FORBIDDEN.into_response());
        }
        // Held through the save: a new login waits for it, so a save of the
        // ended session never lands on what the new one chose.
        let sessions = state.lock().unwrap();
        still(&sessions)?;
        let change = match action {
            Action::SetLanguage { locale, .. } => Some(locale),
            _ => None,
        };
        let locale = shared.change_person_locale(&person.issuer, &person.sub, change)?;
        return Ok(Json(json!({ "locale": locale })).into_response());
    }
    if let Action::Ack {
        target: requested,
        binding: shown,
    } = action
    {
        if !shared.ack_access.runtime_enabled() || shown != binding {
            return Ok(StatusCode::FORBIDDEN.into_response());
        }
        let (actor, sub) = match &verified {
            Ok(Ok(Some((_, user)))) if permissions(user).1 => {
                (user.username.as_str(), Some(user.sub.as_str()))
            }
            Ok(Ok(None)) if mode == BrowserMode::FullOperationWithoutLogin => {
                (NOT_LOGGED_IN_ACTOR, None)
            }
            _ => return Ok(StatusCode::FORBIDDEN.into_response()),
        };
        let request = crate::AlarmAckRequest {
            connection_id: requested.connection,
            items: vec![requested.item.clone()],
        };
        let result = shared
            .ack_access
            .send_attributed_ack(&shared, request, &name, actor, sub, || {
                current()?;
                let live = shared.browser_alarms()?.ok_or_else(unknown_terminal)?;
                if !live.conditions.iter().any(|row| {
                    target(row, live.connection_id, live.mirror_generation).as_ref()
                        == Some(&requested)
                }) {
                    return Err(unknown_terminal());
                }
                Ok(())
            })
            .await?;
        return Ok(Json(json!({"result":result.results[0].result})).into_response());
    }
    if matches!(action, Action::History | Action::AlarmHistory { .. }) {
        if !matches!(&verified, Ok(Ok(Some(_))))
            && !(mode == BrowserMode::FullOperationWithoutLogin
                && matches!(&verified, Ok(Ok(None))))
        {
            return Ok(StatusCode::FORBIDDEN.into_response());
        }
        let part = match &action {
            Action::AlarmHistory { binding: shown, .. } if *shown != binding => {
                return Ok(StatusCode::FORBIDDEN.into_response());
            }
            Action::AlarmHistory { connection, .. } => Some(*connection),
            _ => None,
        };
        current()?;
        if let Some(shown) = part {
            shared.alarm_connection_of(shown)?;
        }
        let query = if let Action::AlarmHistory {
            labels, missing, ..
        } = &action
        {
            let query = crate::AlarmHistoryQuery {
                kind: (!labels.is_empty() || !missing.is_empty())
                    .then(|| ALARM_ROW_KINDS.join(",")),
                limit: Some(ALARM_HISTORY_ROWS),
                labels: labels.clone(),
                label_missing: missing.clone(),
                ..Default::default()
            };
            query
                .check_labels()
                .map_err(|message| ServerError::new(crate::ErrorCode::InvalidRequest, message))?;
            query
        } else {
            crate::AlarmHistoryQuery {
                kind: Some("acked".into()),
                limit: Some(30),
                ..Default::default()
            }
        };
        let page = crate::alarm_server::relay::history(&shared, &query).await?;
        current()?;
        // The page was read under the setting of that moment, which may not be
        // the shown one any more.
        shared.alarm_connection_of(part.unwrap_or(page.connection_id))?;
        if let Some(shown) = part {
            if page.connection_id != shown {
                return Err(ServerError::new(
                    crate::ErrorCode::AlarmConnectionChanged,
                    "the history is of another alarm server connection",
                )
                .into());
            }
            let events: Vec<_> = page.events.into_iter().map(history_row).collect();
            return Ok(Json(json!({
                "connectionId": page.connection_id,
                "historyId": page.history_id,
                "events": events,
                "nextBefore": page.next_before
            }))
            .into_response());
        }
        let live = shared
            .browser_alarms()?
            .filter(|s| s.connection_id == page.connection_id);
        let events: Vec<_> = page
            .events
            .into_iter()
            .filter(|e| e.kind == "acked")
            .map(|e| acked_event(e, live.as_ref()))
            .collect();
        return Ok(Json(json!({"events":events})).into_response());
    }
    let mut answer = json!({"state":"registered","mode":mode,"terminalId":id,"name":name});
    let person = match verified {
        Ok(Ok(Some((person, user)))) => {
            let (operate, ack) = permissions(&user);
            answer["access"] = json!({"username":user.username,"operate":operate,"ack":ack});
            Some(person)
        }
        Ok(Ok(None)) if mode == BrowserMode::FullOperationWithoutLogin => {
            answer["access"] = json!({"username":null,"operate":true,"ack":true});
            None
        }
        Ok(Ok(None)) => None,
        _ => {
            answer["loginFailed"] = json!(true);
            None
        }
    };
    if answer.get("access").is_some() {
        let (digest, ack) = display_controls(&shared, answer["access"]["operate"] == true);
        answer["ackAvailable"] = json!(ack);
        if let Some(digest) = digest {
            answer["operationDigest"] = json!(digest);
        }
        answer["binding"] = json!(binding);
    }
    let allowed = answer.get("access").is_some();
    if allowed && !project {
        if monitor {
            let frame = shared.browser_samples.read(&shared)?;
            answer
                .as_object_mut()
                .unwrap()
                .extend(frame.data.as_object().unwrap().clone());
            answer["sample"] = json!(frame.number);
        } else {
            answer["overview"] = overview(&shared)?;
            if shared.browser_view.get().is_some() {
                answer["hasProject"] = json!(true);
            }
        }
    }
    if matches!(action, Action::Subscribe) {
        if !allowed {
            return Ok(StatusCode::FORBIDDEN.into_response());
        }
        current()?;
        let shared = shared.clone();
        // Additional tabs keep polling until this session's stream is released.
        let lease = Arc::new(());
        {
            let mut sessions = state.lock().unwrap();
            let Some(connection) = sessions.active.get_mut(&key) else {
                return Ok(unauthorized());
            };
            if connection.subscription.upgrade().is_some() {
                return Ok(StatusCode::CONFLICT.into_response());
            }
            connection.subscription = Arc::downgrade(&lease);
        }
        let stream = async_stream::stream! {
            let _lease = lease;
            let mut interval = tokio::time::interval(shared.browser_samples.period);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut sent = 0;
            let mut sent_controls = None;
            let mut heartbeat = Instant::now();
            let mut verified_at = Instant::now();
            loop {
                interval.tick().await;
                if current().is_err() {
                    break;
                }
                if verified_at.elapsed() >= Duration::from_secs(5) {
                    if let Some(person) = previous.clone() {
                        let verification = verify(&shared, &Action::Status, Some(person));
                        let Ok(Ok(Some((_, user)))) =
                            tokio::time::timeout(Duration::from_secs(5), verification).await
                        else {
                            break;
                        };
                        let (operate, ack) = permissions(&user);
                        if answer["access"] != json!({"username":user.username,"operate":operate,"ack":ack}) {
                            break;
                        }
                    }
                    verified_at = Instant::now();
                }
                let Ok(frame) = shared.browser_samples.read(&shared) else { break };
                if current().is_err() {
                    break;
                }
                let controls = display_controls(&shared, answer["access"]["operate"] == true);
                let controls_changed = sent_controls != Some(controls);
                let event = if controls_changed || sent != frame.number {
                    if !controls_changed && sent + 1 == frame.number && frame.changes.is_some() {
                        json!({"sample":frame.number,"base":sent,"changes":frame.changes})
                    } else {
                        json!({
                            "sample":frame.number, "full":frame.data, "binding":binding,
                            "access":answer["access"], "operationDigest":controls.0,
                            "ackAvailable":controls.1
                        })
                    }
                } else if heartbeat.elapsed() >= Duration::from_secs(2) {
                    json!({"alive":sent})
                } else {
                    continue;
                };
                sent_controls = Some(controls);
                sent = frame.number;
                heartbeat = Instant::now();
                yield Ok::<_, std::convert::Infallible>(axum::response::sse::Event::default().data(event.to_string()));
            }
        };
        return Ok(axum::response::Sse::new(stream).into_response());
    }
    let mut sessions = state.lock().unwrap();
    sessions.expire(Instant::now());
    let Some(c) = sessions.active.get_mut(&key) else {
        return Ok(unauthorized());
    };
    if shared.browser_terminal(device)?.0 != id
        || shared.browser_policy()? != policy
        || c.person.as_ref().map(Arc::as_ptr) != previous.as_ref().map(Arc::as_ptr)
    {
        return Ok(unauthorized());
    }
    if login && person.is_some() {
        // Rotate on login, keeping the original connection deadline.
        let token = secret()?;
        let end = c.end;
        if answer.get("binding").is_some() {
            answer["binding"] = json!(hex(&sha256(&sha256(token.as_bytes()))));
        }
        sessions.active.remove(&key);
        sessions.active.insert(
            sha256(token.as_bytes()),
            Connection {
                terminal: id,
                policy,
                end,
                subscription: Default::default(),
                person,
            },
        );
        set(
            &mut out,
            SESSION,
            &token,
            end.saturating_duration_since(Instant::now())
                .as_secs()
                .max(1),
        );
    } else {
        c.person = person;
    }
    if project {
        if !allowed {
            return Ok(StatusCode::FORBIDDEN.into_response());
        }
        return Ok(match shared.browser_view.get() {
            Some(view) => view.project.clone().into_response(),
            None => StatusCode::NOT_FOUND.into_response(),
        });
    }
    Ok((out, Json(answer)).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn browser_can_ack_an_active_alarm_with_automatic_ack_on_return() {
        let condition = serde_json::from_value(serde_json::json!({
            "id": "a1", "display": "active_unacked", "active": true, "acked": false,
            "occurrence": "occurrence", "recurrence": 2,
        }))
        .unwrap();
        let mut row = crate::MirrorCondition {
            condition,
            ack_mode: serde_json::json!("autoOnReturn"),
            changed_while_unavailable: false,
        };
        let connection = crate::AlarmConnectionId::generate();
        let selected = target(&row, connection, 1).expect("an active alarm can be acknowledged");
        assert_eq!(selected.item.recurrence, 2);
        for mode in ["none", "noneWithSound", "unknown"] {
            row.ack_mode = serde_json::json!(mode);
            assert!(target(&row, connection, 1).is_none());
        }
    }

    fn mirror() -> crate::MirrorSnapshot {
        serde_json::from_value(json!({
            "instanceId": crate::InstanceId::generate(),
            "mirrorGeneration": 1,
            "connectionId": crate::AlarmConnectionId::generate(),
            "generation": 7, "sessionId": "s1", "seq": 40, "version": 12, "hubId": "hub",
            "engine": {"state": "running", "store_error": "disk text"},
            "applied": {"project_id": "p1", "revision": 3, "hash": "h",
                "applied_at_ms": 5, "applied_by": "someone", "alarms": 1},
            "conditions": [{"id": "a1", "display": "active_unacked", "active": true,
                "acked": false, "occurrence": "o", "name": "高温", "ackMode": "manual"}]
        }))
        .unwrap()
    }

    #[test]
    fn the_diagram_gets_the_mirror_without_the_account_that_applied_it() {
        let status: crate::MirrorStatus = serde_json::from_value(json!({
            "instanceId": crate::InstanceId::generate(), "mirrorGeneration": 1,
            "connectionId": null, "state": "stale", "hasMirror": true, "current": false,
            "lastReceivedMs": 9, "reason": "upstream text", "alarmSource": "alarmServer"
        }))
        .unwrap();
        let shown = alarm_display(&status, Some(&mirror()), &Loaded::None);
        assert_eq!(
            shown["mirror"]["session"],
            json!({"id":"s1","generation":7})
        );
        assert_eq!(shown["mirror"]["applied"]["project_id"], "p1");
        assert_eq!(shown["mirror"]["conditions"][0]["ackMode"], "manual");
        assert_eq!(shown["mirror"]["history"], serde_json::Value::Null);
        let mut labelled = mirror();
        (labelled.history_id, labelled.history_seq) = (Some("h".into()), Some(9));
        let shown = alarm_display(&status, Some(&labelled), &Loaded::None);
        assert_eq!(shown["mirror"]["history"], json!({"id":"h","seq":9}));
        let gone = alarm_display(&status, None, &Loaded::None);
        assert_eq!(gone["mirror"], serde_json::Value::Null);
        assert_eq!(
            (&gone["state"], &gone["source"]),
            (&json!("stale"), &json!("alarmServer"))
        );
        for text in [shown.to_string(), gone.to_string()] {
            assert!(["someone", "upstream text", "disk text"]
                .iter()
                .all(|s| !text.contains(s)));
        }
    }

    #[test]
    fn only_the_texts_of_this_hub_and_version_are_added() {
        let mut snapshot = mirror();
        let used = Loaded::for_test("hub", "p1", 3, "h", "a1");
        let texts = json!({ "en": { "name": "Hot" } });
        let status: crate::MirrorStatus = serde_json::from_value(json!({
            "instanceId": crate::InstanceId::generate(), "mirrorGeneration": 1,
            "connectionId": null, "state": "live", "hasMirror": true, "current": true,
            "lastReceivedMs": 9, "reason": null, "alarmSource": "alarmServer"
        }))
        .unwrap();
        let both = |s: &crate::MirrorSnapshot| {
            let list = alarm_rows(s, &used);
            let diagram = alarm_display(&status, Some(s), &used);
            let condition = &diagram["mirror"]["conditions"][0];
            assert_eq!(
                (&list["rows"][0]["name"], &condition["name"]),
                (&json!("高温"), &json!("高温"))
            );
            assert_eq!(list["rows"][0]["texts"], condition["texts"]);
            (condition["texts"].clone(), list["languages"].clone())
        };
        assert_eq!(both(&snapshot), (texts, json!(["en"])));
        let none = (serde_json::Value::Null, json!([]));
        snapshot.applied.as_mut().unwrap().hash = "other".into();
        assert_eq!(both(&snapshot), none);
        snapshot = mirror();
        snapshot.applied.as_mut().unwrap().revision = 4;
        assert_eq!(both(&snapshot), none);
        snapshot = mirror();
        snapshot.applied.as_mut().unwrap().project_id = "p2".into();
        assert_eq!(both(&snapshot), none);
        snapshot = mirror();
        snapshot.hub_id = Some("another".into());
        assert_eq!(both(&snapshot), none);
        // A list of normal alarms only still tells which languages there are.
        snapshot = mirror();
        snapshot.conditions[0].condition.display = crate::AlarmConditionDisplay::Normal;
        let list = alarm_rows(&snapshot, &used);
        assert_eq!(
            (&list["rows"], &list["languages"]),
            (&json!([]), &json!(["en"]))
        );
    }

    #[test]
    fn ack_history_names_the_alarm_and_the_missing_login() {
        let row = |patch: serde_json::Value| {
            let mut e = json!({"seq": 1, "event_id": "e", "wall_time_ms": 1, "kind": "acked",
                "alarm_id": "a1", "project_id": "p1", "project_revision": 3, "actor": "閲覧者",
                "actor_source": "scada", "actor_terminal": "[Web] t"});
            e.as_object_mut()
                .unwrap()
                .extend(patch.as_object().unwrap().clone());
            serde_json::from_value::<crate::AlarmEventRow>(e).unwrap()
        };
        let live = mirror();
        let shown = acked_event(row(json!({})), Some(&live));
        assert_eq!(
            (&shown["alarm"], &shown["actor"]),
            (&json!("高温"), &json!("未ログイン"))
        );
        // Another Project's alarm may carry the same id, and another revision may
        // have renamed it; without a mirror there is no name.
        for (patch, live) in [
            (json!({"project_id": "p2"}), Some(&live)),
            (json!({"project_id": null}), Some(&live)),
            (json!({"project_revision": 2}), Some(&live)),
            (json!({"project_revision": null}), Some(&live)),
            (json!({"alarm_id": "gone"}), Some(&live)),
            (json!({}), None),
        ] {
            let e = row(patch);
            let id = json!(e.alarm_id);
            assert_eq!(acked_event(e, live)["alarm"], id);
        }
        for patch in [
            json!({"actor_scada_id": "id"}),
            json!({"actor_source": "session"}),
            json!({"actor_source": null}),
        ] {
            assert_eq!(acked_event(row(patch), None)["actor"], "閲覧者");
        }
    }

    #[test]
    fn the_history_part_gets_no_account_or_free_text_but_the_ack_attribution() {
        let row = |kind: &str, detail: serde_json::Value| {
            history_row(
                serde_json::from_value(json!({"seq": 4, "event_id": "e", "wall_time_ms": 9,
                    "kind": kind, "alarm_id": "a1", "project_id": "p1", "actor": "someone",
                    "actor_source": "session", "actor_account_uid": "uid",
                    "actor_terminal": "panel", "actor_api_key_id": 7,
                    "actor_api_key_label": "key label", "detail": detail}))
                .unwrap(),
            )
        };
        let applied = row(
            "definitionsApplied",
            json!({"user": "someone", "note": "free", "reason": "disk text: C:/data"}),
        );
        assert_eq!(applied["detail"], json!({"reason": "unknown"}));
        assert!(["someone", "uid", "panel", "key label"]
            .iter()
            .all(|s| !applied.to_string().contains(s)));

        let ended = row(
            "ended",
            json!({"reason": "definitionChanged", "unacked": true,
                "judgement": {"value": 3.5, "limit": 3}}),
        );
        assert_eq!(ended["detail"]["reason"], "definitionChanged");
        assert_eq!(ended["detail"]["unacked"], true);
        assert_eq!(ended["detail"]["judgement"]["value"], 3.5);
        assert_eq!(
            (&ended["seq"], &ended["alarm_id"]),
            (&json!(4), &json!("a1"))
        );

        // What the table does not draw stays here, however it is shaped.
        let odd = row(
            "occurred",
            json!({"reason": "SecretOfUpstream", "unacked": "secret",
                "judgement": {"value": {"note": "secret"}, "limit": ["secret"],
                    "sourceTimestampMs": "secret", "note": "secret"}}),
        );
        assert_eq!(odd["detail"], json!({"reason": "unknown", "judgement": {}}));
        let measured = row(
            "occurred",
            json!({"judgement": {"value": "RUN", "limit": true, "sourceTimestampMs": 5}}),
        );
        assert_eq!(
            measured["detail"]["judgement"],
            json!({"value": "RUN", "limit": true, "sourceTimestampMs": 5})
        );

        let acked = row("acked", json!({}));
        assert_eq!(
            [
                &acked["actor"],
                &acked["actor_source"],
                &acked["actor_terminal"]
            ],
            [&json!("someone"), &json!("session"), &json!("panel")]
        );
        assert!(!acked.to_string().contains("key label"));
    }

    #[test]
    fn operation_and_ack_are_independent_for_viewers() {
        let mut user = Identity {
            issuer: "site".into(),
            sub: "1".into(),
            username: "test".into(),
            display_name: String::new(),
            role: "viewer".into(),
            operate: false,
            alarm_ack: false,
        };
        for operate in [false, true] {
            for ack in [false, true] {
                user.operate = operate;
                user.alarm_ack = ack;
                assert_eq!(permissions(&user), (operate, ack));
            }
        }
        user.operate = false;
        user.alarm_ack = false;
        for role in ["editor", "admin"] {
            user.role = role.into();
            assert_eq!(permissions(&user), (true, true));
        }
        user.role = "guest".into();
        assert!(user.validate().is_err());
    }
}
