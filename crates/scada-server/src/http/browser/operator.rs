//! Browser-only sessions. No upstream token, desktop handle or project data on the wire.
use super::*;
use crate::{
    ack_access::{
        desktop::{Identity, Login},
        Account,
    },
    BrowserMode,
};

struct Person {
    account: Arc<dyn Account>,
    issuer: String,
    sub: String,
}

pub(super) struct Connection {
    terminal: TerminalId,
    policy: (BrowserMode, u64),
    pub(super) end: Instant,
    person: Option<Arc<Person>>,
}
impl Connection {
    pub(super) fn new(terminal: TerminalId, policy: (BrowserMode, u64), now: Instant) -> Self {
        Self {
            terminal,
            policy,
            end: now + LIFE,
            person: None,
        }
    }
}

async fn verify(
    shared: &Shared,
    action: Action,
    previous: Option<Arc<Person>>,
) -> Result<Option<(Arc<Person>, Identity)>, ServerError> {
    let account = match action {
        Action::Login { username, password } => {
            shared
                .ack_access
                .browser_login(Login { username, password })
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

fn permissions(user: &Identity) -> (bool, bool) {
    let privileged = matches!(user.role.as_str(), "admin" | "editor");
    (privileged || user.operate, privileged || user.alarm_ack)
}

fn overview(shared: &Shared) -> Result<serde_json::Value, ServerError> {
    let hub = shared.status()?.hub.state;
    let alarms = shared.browser_alarms()?.map(|snapshot| {
        let rows: Vec<_> = snapshot.conditions.into_iter()
            .map(|x| x.condition)
            .filter(|c| c.display != crate::AlarmConditionDisplay::Normal || c.unavailable.is_some())
            .map(|c| json!({
                "name": c.name.unwrap_or(c.id),
                "state": c.display,
                "unavailable": c.unavailable.is_some(),
                "message": c.message,
                "time": c.occurred_at_ms,
                "severity": c.severity
            }))
            .collect();
        json!({"engine":snapshot.engine.state,"rows":rows,"storageError":snapshot.engine.store_error.is_some()})
    });
    Ok(json!({"hub":hub,"alarms":alarms}))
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
    let verified = tokio::time::timeout(
        Duration::from_secs(8),
        verify(&shared, action, previous.clone()),
    )
    .await;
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
    let allowed = answer.get("access").is_some();
    if allowed && !project {
        answer["overview"] = overview(&shared)?;
        if let Some(view) = shared.browser_view.get() {
            answer["hasProject"] = json!(true);
            if monitor {
                let display = (view.read)();
                let status = shared.status()?;
                // A watch receiver may still hold the last snapshot while the Hub changes.
                if status.hub.state == crate::HubLinkState::Connected && status.hub.hub_id.is_some()
                {
                    let origin = json!({"instanceId":status.instance_id,"generation":status.hub.generation,"hubId":status.hub.hub_id});
                    answer["display"] = display.filter(|d| d["hub"] == origin).unwrap_or_default();
                }
            }
        }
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
        sessions.active.remove(&key);
        sessions.active.insert(
            sha256(token.as_bytes()),
            Connection {
                terminal: id,
                policy,
                end,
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
