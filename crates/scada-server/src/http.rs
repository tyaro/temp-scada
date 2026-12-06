//! The HTTP API of the server (design §3-2, §3-8, §5; S9b-3).
//!
//! [`router`] returns an axum `Router` and binds nothing: the host decides
//! where it listens (S9b-3 binds loopback only; the LAN listener with TLS
//! comes with S9b-4).
//!
//! | route                              | authentication                 |
//! | ---------------------------------- | ------------------------------ |
//! | `GET /api/v1/status`               | none (loopback)                |
//! | `POST /api/v1/terminals/register`  | the enrollment code            |
//! | `GET /api/v1/events` (WebSocket)   | `Authorization: Bearer <key>`  |
//!
//! Listing and revoking terminals are operations of the server's terminal
//! ([`crate::ServerCore::terminals`], [`crate::ServerCore::revoke_terminal`])
//! and are not offered over HTTP: until authentication resumes there is no
//! way to tell the server's operator from another local process.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::rejection::JsonRejection;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use tokio::sync::watch;

use crate::core::{Shared, Subscription};
use crate::error::{ErrorCode, ServerError};
use crate::ids::TerminalId;
use crate::terminals::{unknown_terminal, RegisterRequest};
use crate::ServerCore;

/// The WebSocket close code sent when the terminal's key is revoked while
/// it is subscribed. The client reports it as `unknown_terminal`.
pub const CLOSE_UNKNOWN_TERMINAL: u16 = 4401;

pub const STATUS_PATH: &str = "/api/v1/status";
pub const REGISTER_PATH: &str = "/api/v1/terminals/register";
pub const EVENTS_PATH: &str = "/api/v1/events";

/// The API of `core` as a router to be bound by the host.
pub fn router(core: &ServerCore) -> Router {
    Router::new()
        .route(STATUS_PATH, get(status))
        .route(REGISTER_PATH, post(register))
        .route(EVENTS_PATH, get(events))
        .with_state(core.shared())
}

/// The HTTP status of an error response.
pub fn status_code(code: ErrorCode) -> StatusCode {
    match code {
        ErrorCode::UnknownTerminal => StatusCode::UNAUTHORIZED,
        ErrorCode::EnrollmentRefused => StatusCode::FORBIDDEN,
        ErrorCode::InvalidRequest | ErrorCode::InvalidSetting => StatusCode::BAD_REQUEST,
        ErrorCode::AlreadyRegistered
        | ErrorCode::TaggedOut
        | ErrorCode::AlreadyTagged
        | ErrorCode::TagChanged => StatusCode::CONFLICT,
        ErrorCode::AuthUnavailable => StatusCode::FORBIDDEN,
        ErrorCode::TagUnknown => StatusCode::SERVICE_UNAVAILABLE,
        ErrorCode::RecordFailed => StatusCode::INTERNAL_SERVER_ERROR,
        ErrorCode::ServerStopped | ErrorCode::Unreachable => StatusCode::SERVICE_UNAVAILABLE,
        ErrorCode::AlreadyRunning
        | ErrorCode::ProfileCorrupt
        | ErrorCode::StorageFailed
        | ErrorCode::SettingCorrupt
        | ErrorCode::SettingMissing
        | ErrorCode::WrongService
        | ErrorCode::ListenFailed
        | ErrorCode::NotRegistered
        | ErrorCode::NotEmbedded
        | ErrorCode::Internal => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

struct ApiError(ServerError);

impl From<ServerError> for ApiError {
    fn from(error: ServerError) -> Self {
        Self(error)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (status_code(self.0.code), Json(self.0.into_body())).into_response()
    }
}

async fn status(
    State(shared): State<Arc<Shared>>,
) -> Result<Json<crate::StatusResponse>, ApiError> {
    Ok(Json(shared.status()?))
}

async fn register(
    State(shared): State<Arc<Shared>>,
    body: Result<Json<RegisterRequest>, JsonRejection>,
) -> Result<Json<crate::RegisterResponse>, ApiError> {
    let Json(request) =
        body.map_err(|e| ServerError::new(ErrorCode::InvalidRequest, e.body_text()))?;
    Ok(Json(shared.register(&request)?))
}

/// The key is checked and the subscription taken before the upgrade, so a
/// refused terminal or a stopped core answers with the error envelope.
///
/// The revocation watcher is installed before the key is checked: a
/// revocation after the check marks the watcher changed, so `forward` checks
/// the terminal again before it sends anything (#485 Codex).
async fn events(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
    upgrade: Result<WebSocketUpgrade, axum::extract::ws::rejection::WebSocketUpgradeRejection>,
) -> Result<Response, ApiError> {
    let revocations = shared.revocations();
    let key = bearer(&headers).ok_or_else(unknown_terminal)?;
    let terminal = shared.authenticate(key)?;
    let upgrade =
        upgrade.map_err(|e| ServerError::new(ErrorCode::InvalidRequest, e.body_text()))?;
    let subscription = shared.subscribe()?;
    let connection = Connection::open(Arc::clone(&shared), terminal);
    Ok(upgrade.on_upgrade(move |socket| forward(socket, subscription, connection, revocations)))
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, key) = value.split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then(|| key.trim())
        .filter(|key| !key.is_empty())
}

/// One open subscription of a terminal, counted while it lives.
struct Connection {
    shared: Arc<Shared>,
    terminal: TerminalId,
}

impl Connection {
    fn open(shared: Arc<Shared>, terminal: TerminalId) -> Self {
        shared.connect_terminal(terminal);
        Self { shared, terminal }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.shared.disconnect_terminal(self.terminal);
    }
}

/// The longest one frame may wait on a terminal that does not read. After
/// it the connection is dropped, so a stuck terminal holds neither a
/// revocation nor a stop longer than this (#485 owner).
pub const SEND_TIMEOUT: Duration = Duration::from_secs(5);

/// Sends the subscription as JSON text frames. Ends with a normal close when
/// the core stops, and with [`CLOSE_UNKNOWN_TERMINAL`] when the terminal is
/// revoked. The watcher was installed before the key was checked, so a
/// revocation since then is seen before the first frame.
async fn forward(
    mut socket: WebSocket,
    mut subscription: Subscription,
    connection: Connection,
    mut revocations: watch::Receiver<u64>,
) {
    loop {
        tokio::select! {
            // A pending revocation is looked at before the next event.
            biased;
            () = revoked(&mut revocations, &connection) => {
                close_revoked(&mut socket).await;
                return;
            }
            event = subscription.next() => {
                let Some(event) = event else {
                    send(&mut socket, Message::Close(None)).await;
                    return;
                };
                let Ok(text) = serde_json::to_string(&event) else {
                    return;
                };
                // A revocation while the frame waits on the terminal stops
                // waiting for it at once, then tells the terminal like any
                // other revocation (#485 owner).
                let sent = tokio::select! {
                    biased;
                    () = revoked(&mut revocations, &connection) => {
                        close_revoked(&mut socket).await;
                        return;
                    }
                    sent = send(&mut socket, Message::Text(text.into())) => sent,
                };
                if !sent {
                    return;
                }
            }
            incoming = socket.recv() => match incoming {
                None | Some(Err(_)) | Some(Ok(Message::Close(_))) => return,
                Some(Ok(_)) => {}
            },
        }
    }
}

/// Tells the terminal it was revoked (close 4401) when the close frame can
/// be sent within [`SEND_TIMEOUT`]; otherwise the connection is just dropped
/// and the terminal learns it from `unknown_terminal` when it subscribes
/// again (see [`crate::HttpClient`]). No event is sent after the
/// revocation was seen; a frame whose sending was interrupted may still be
/// flushed ahead of the close frame, and it is an event from before the
/// revocation.
async fn close_revoked(socket: &mut WebSocket) {
    let frame = CloseFrame {
        code: CLOSE_UNKNOWN_TERMINAL,
        reason: ErrorCode::UnknownTerminal.as_str().into(),
    };
    send(socket, Message::Close(Some(frame))).await;
}

/// Resolves once the terminal is no longer active. Pends for ever if the
/// revocations cannot change any more.
async fn revoked(revocations: &mut watch::Receiver<u64>, connection: &Connection) {
    loop {
        if revocations.changed().await.is_err() {
            return std::future::pending().await;
        }
        if !connection.shared.is_active_terminal(connection.terminal) {
            return;
        }
    }
}

/// Sends one frame within [`SEND_TIMEOUT`]; `false` when it failed or timed
/// out.
async fn send(socket: &mut WebSocket, message: Message) -> bool {
    matches!(
        tokio::time::timeout(SEND_TIMEOUT, socket.send(message)).await,
        Ok(Ok(()))
    )
}
