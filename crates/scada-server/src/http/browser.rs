//! Only mounted on the TLS listener. No desktop key or pairing token in JSON.
use super::{ApiError, LanPeer, Shared};
use crate::{
    pairing::*,
    terminals::{hex, random, sha256, unknown_terminal, valid_name},
    ServerError, TerminalId,
};
use axum::{
    extract::{ConnectInfo, DefaultBodyLimit, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const PENDING: &str = "__Host-scada-pair";
const DEVICE: &str = "__Host-scada-device";
const SESSION: &str = "__Host-scada-session";
const LIFE: Duration = Duration::from_secs(8 * 3600);
mod operator;
pub(crate) use operator::samples::Samples;
use operator::Connection;
type Digest = [u8; 32];

struct Request {
    id: crate::PairingId,
    token: PairingToken,
    number: String,
    until: Instant,
}
#[derive(Default)]
struct Sessions {
    pending: HashMap<Digest, Request>,
    active: HashMap<Digest, Connection>,
}
impl Sessions {
    fn expire(&mut self, now: Instant) {
        self.pending.retain(|_, r| r.until > now);
        self.active.retain(|_, c| c.end > now);
    }
}

pub(super) fn routes() -> Router<Arc<Shared>> {
    Router::new()
        .route(
            "/browser",
            get(|| async { Html(include_str!("browser.html")) }),
        )
        .route(
            "/browser/embed/v1",
            get(|| async {
                let mut response = Html(include_str!("browser.html")).into_response();
                response.extensions_mut().insert(EmbeddedDiagram);
                response
            }),
        )
        .route(
            "/browser/app.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("browser.js"),
                )
            }),
        )
        .route(
            "/browser/operator.js",
            get(|State(shared): State<Arc<Shared>>| async move {
                shared
                    .browser_view
                    .get()
                    .map(|view| {
                        (
                            [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                            view.js.clone(),
                        )
                    })
                    .ok_or(StatusCode::NOT_FOUND)
            }),
        )
        .route(
            "/browser/operator.css",
            get(|State(shared): State<Arc<Shared>>| async move {
                shared
                    .browser_view
                    .get()
                    .map(|view| {
                        (
                            [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
                            view.css.clone(),
                        )
                    })
                    .ok_or(StatusCode::NOT_FOUND)
            }),
        )
        .route(
            "/browser/delivery.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("browser-delivery.js"),
                )
            }),
        )
        .route("/api/v1/browser", post(command))
        .layer(DefaultBodyLimit::max(2048))
        .layer(Extension(Arc::new(Mutex::new(Sessions::default()))))
        .layer(axum::middleware::map_response(protect))
}

#[derive(Clone)]
struct EmbeddedDiagram;

async fn protect(mut response: Response) -> Response {
    const CSP:&str = "default-src 'none'; script-src 'self'; connect-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' blob: data:; font-src 'self' data:; base-uri 'none'; frame-ancestors 'none'; form-action 'none'";
    let policy = if response.extensions().get::<EmbeddedDiagram>().is_some() {
        CSP.replace("frame-ancestors 'none'", "frame-ancestors 'self'")
    } else {
        CSP.to_owned()
    };
    for (key, val) in [
        (header::CACHE_CONTROL, "no-store"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CONTENT_SECURITY_POLICY, policy.as_str()),
    ] {
        response.headers_mut().insert(key, val.parse().unwrap());
    }
    response
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
enum Action {
    Start {
        name: String,
    },
    Confirm {
        number: String,
    },
    Poll,
    Cancel,
    Inspect,
    Open,
    Status,
    Project,
    Monitor,
    Subscribe,
    Ack {
        target: operator::Target,
        binding: String,
    },
    History,
    /// The newest page of the alarm history a screen part draws (event-list S6).
    AlarmHistory {
        binding: String,
        /// The connection of the mirror the screen shows: rows of another one
        /// would be drawn under its names.
        connection: crate::AlarmConnectionId,
        /// The classes of the part's table (`alarm-labels.md` L5b): any of the
        /// values of a key, all of the keys.
        #[serde(default)]
        labels: std::collections::BTreeMap<String, Vec<String>>,
        /// The keys whose rows without a value are read too.
        #[serde(default)]
        missing: Vec<String>,
    },
    Operation {
        binding: String,
        command: crate::BrowserCommand,
        request: serde_json::Value,
    },
    /// The logged-in person's own display language.
    Language {
        binding: String,
    },
    /// Without `locale` the person follows the terminal's default again.
    SetLanguage {
        binding: String,
        #[serde(default)]
        locale: Option<crate::person_locale::DisplayLocale>,
    },
    Login {
        username: String,
        password: crate::AlarmPassword,
    },
    Logout,
}

fn cookie<'a>(h: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut all = h
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(';'))
        .filter_map(|s| s.trim().split_once('='))
        .filter(|(n, _)| *n == name);
    let (_, v) = all.next()?;
    (all.next().is_none() && v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit())).then_some(v)
}
fn set(out: &mut HeaderMap, name: &str, value: &str, ttl: u64) {
    out.append(
        header::SET_COOKIE,
        format!("{name}={value}; Max-Age={ttl}; Path=/; HttpOnly; Secure; SameSite=Strict")
            .parse()
            .unwrap(),
    );
}
fn secret() -> Result<String, ServerError> {
    let mut bytes = [0; 32];
    random(&mut bytes)?;
    Ok(hex(&bytes))
}
fn same_origin(h: &HeaderMap) -> bool {
    let one = |key: header::HeaderName| {
        let mut values = h.get_all(key).iter();
        let first = values.next()?.to_str().ok()?;
        values.next().is_none().then_some(first)
    };
    let Some(host) = one(header::HOST) else {
        return false;
    };
    one(header::ORIGIN).is_some_and(|origin| origin == format!("https://{host}"))
        && one(header::HeaderName::from_static("sec-fetch-site")) == Some("same-origin")
        && !h.contains_key(header::AUTHORIZATION)
}

async fn command(
    State(shared): State<Arc<Shared>>,
    ConnectInfo(peer): ConnectInfo<LanPeer>,
    Extension(state): Extension<Arc<Mutex<Sessions>>>,
    headers: HeaderMap,
    body: Result<Json<Action>, axum::extract::rejection::JsonRejection>,
) -> Result<Response, ApiError> {
    if !same_origin(&headers) {
        return Ok(StatusCode::FORBIDDEN.into_response());
    }
    let Ok(Json(action)) = body else {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    };
    if matches!(
        action,
        Action::Ack { .. }
            | Action::Operation { .. }
            | Action::History
            | Action::AlarmHistory { .. }
            | Action::Open
            | Action::Status
            | Action::Monitor
            | Action::Subscribe
            | Action::Project
            | Action::Language { .. }
            | Action::SetLanguage { .. }
            | Action::Login { .. }
    ) {
        return operator::respond(shared, state, headers, action).await;
    }
    let mut out = HeaderMap::new();
    let now = Instant::now();
    let mut sessions = state.lock().unwrap();
    sessions.expire(now);
    let pending = cookie(&headers, PENDING).map(|s| sha256(s.as_bytes()));
    let device = || shared.browser_terminal(cookie(&headers, DEVICE).ok_or_else(unknown_terminal)?);
    let session = cookie(&headers, SESSION).map(|s| sha256(s.as_bytes()));
    let answer = match action {
        Action::Start { name } => {
            if device().is_ok() || pending.is_some_and(|p| sessions.pending.contains_key(&p)) {
                return Ok(StatusCode::CONFLICT.into_response());
            }
            if sessions.pending.len() >= 128 {
                return Ok(StatusCode::TOO_MANY_REQUESTS.into_response());
            }
            let name = valid_name(&format!("[Web] {}", valid_name(&name)?))?;
            let key = secret()?;
            let mut nonce = [0; 32];
            random(&mut nonce)?;
            let fp = shared
                .lan_certificate_fingerprint()?
                .ok_or_else(unknown_terminal)?;
            let started = shared.start_pairing(
                PairingRoute::Browser(peer.0.ip()),
                &PairingStart {
                    proto: PAIRING_PROTO,
                    terminal_name: name.clone(),
                    commitment: PairingBytes(pairing_commitment(fp.as_bytes(), &nonce)),
                },
            )?;
            let number = format_pairing_number(pairing_number(
                fp.as_bytes(),
                started.service_id,
                started.pairing_id,
                &name,
                &nonce,
                &started.server_nonce.0,
            ));
            let status = shared.reveal_pairing(
                started.pairing_id,
                started.pairing_token.as_str(),
                &PairingReveal {
                    terminal_nonce: PairingBytes(nonce),
                },
            )?;
            if status.state != PairingState::AwaitingApproval {
                return Ok(StatusCode::CONFLICT.into_response());
            }
            let ttl = PAIRING_LIFETIME + PAIRING_RETENTION;
            sessions.pending.insert(
                sha256(key.as_bytes()),
                Request {
                    id: started.pairing_id,
                    token: started.pairing_token,
                    number: number.clone(),
                    until: now + ttl,
                },
            );
            set(&mut out, PENDING, &key, ttl.as_secs());
            json!({"state":status.state,"number":number,"name":name})
        }
        Action::Poll | Action::Confirm { .. } | Action::Cancel => {
            let key = pending.ok_or_else(unknown_terminal)?;
            let req = sessions.pending.get(&key).ok_or_else(unknown_terminal)?;
            let token = req.token.as_str();
            let status = match action {
                Action::Confirm { ref number } if number == &req.number => {
                    shared.confirm_pairing(req.id, token)?
                }
                Action::Confirm { .. } => return Ok(StatusCode::CONFLICT.into_response()),
                Action::Cancel => shared.cancel_pairing(req.id, token)?,
                _ => shared.pairing_status(req.id, token)?,
            };
            let value = json!({"state":status.state,"number":req.number,"confirmed":status.terminal_confirmed});
            if !status.state.is_open() {
                sessions.pending.remove(&key);
                set(&mut out, PENDING, "", 0);
                if let Some(key) = status.terminal_key {
                    shared.browser_terminal(key.as_str())?;
                    set(
                        &mut out,
                        DEVICE,
                        key.as_str(),
                        crate::terminals::BROWSER_TTL_SECS,
                    );
                }
            }
            value
        }
        Action::Inspect => {
            device()?;
            json!({"state":"closed"})
        }
        Action::Open
        | Action::Status
        | Action::Ack { .. }
        | Action::Operation { .. }
        | Action::History
        | Action::AlarmHistory { .. }
        | Action::Monitor
        | Action::Subscribe
        | Action::Project
        | Action::Language { .. }
        | Action::SetLanguage { .. }
        | Action::Login { .. } => unreachable!(),
        Action::Logout => {
            if let Some(key) = session {
                sessions.active.remove(&key);
            }
            set(&mut out, SESSION, "", 0);
            json!({"state":"closed"})
        }
    };
    Ok((out, Json(answer)).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn session_expires_at_deadline_and_duplicate_cookies_are_rejected() {
        let now = Instant::now();
        let mut sessions = Sessions::default();
        sessions.active.insert(
            [1; 32],
            Connection::new(
                TerminalId::generate(),
                (crate::BrowserMode::LoginRequired, 0),
                now,
            ),
        );
        sessions.expire(now);
        assert_eq!(sessions.active.len(), 1);
        sessions.expire(now + LIFE);
        assert!(sessions.active.is_empty());
        let mut headers = HeaderMap::new();
        for _ in 0..2 {
            headers.append(
                header::COOKIE,
                format!("{DEVICE}={}", secret().unwrap()).parse().unwrap(),
            );
        }
        assert!(cookie(&headers, DEVICE).is_none());
    }
}
