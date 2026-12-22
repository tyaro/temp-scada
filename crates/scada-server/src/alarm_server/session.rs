//! The relays of a person's alarm server session for terminals (#480
//! P6b-3, design `docs/design/runtime/alarm-server-connection.md` §3.3,
//! §6): the login (`/api/auth/login`, then `/api/auth/identity` for the
//! permissions), the logout and the ACK.
//!
//! - The server keeps neither the password nor the token: the login's
//!   token goes back to the terminal's host, which sends it with every
//!   later request (`X-Alarm-Session` over HTTP). No type here shows either
//!   in `Debug`, and no error names them.
//! - The ACK and the logout carry the connection id the terminal relied
//!   on; another one is `alarm_connection_changed` before anything is sent
//!   ([`relay_with_session`]).
//! - Nothing is sent again: a login, logout or ACK whose answer does not
//!   come is reported once (the login as `alarm_unreachable`, the others as
//!   `alarm_uncertain`, result unknown).
//! - A 401 of a request with the person's token is `alarm_session_expired`,
//!   a 403 `alarm_permission_denied`; the read key's mirror is not touched.

use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::client::{error_from_status, AlarmClientError, AlarmServerClient, AlarmSessionToken};
use super::relay::{alarm_error, relay_with_session};
use super::wire::{AckItem, AckItemResult, AckRequest, AckResponse, ACK_PATH};
use crate::core::Shared;
use crate::error::{ErrorCode, ServerError};
use crate::ids::AlarmConnectionId;

/// banto's login (`{success, token}`; a wrong name or password is a 200
/// `{success: false, error}`, a lockout 429; design §3.3).
pub(crate) const LOGIN_PATH: &str = "/api/auth/login";
/// The session's identity with its `permissions` (Banto #697).
pub(crate) const IDENTITY_PATH: &str = "/api/auth/identity";
pub(crate) const LOGOUT_PATH: &str = "/api/auth/logout";

/// The permission an ACK needs.
pub const PERMISSION_ACK: &str = "alarm.ack";
/// The permission applying the definitions needs.
pub const PERMISSION_DEFINE: &str = "alarm.define";

/// The most items one ACK carries (upstream's limit).
pub const MAX_ACK_ITEMS: usize = 1000;

/// How long one session request waits for the alarm server. The login
/// takes two (login, identity), so both stay under the terminal's own
/// [`crate::http_client::REQUEST_TIMEOUT`].
pub(crate) const SESSION_UPSTREAM_TIMEOUT: Duration = Duration::from_secs(4);

/// A password typed for the alarm server, relayed once and never kept.
/// `Debug` does not show it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AlarmPassword(pub(crate) String);

impl AlarmPassword {
    pub fn new(password: impl Into<String>) -> Self {
        Self(password.into())
    }
}

impl fmt::Debug for AlarmPassword {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AlarmPassword(<redacted>)")
    }
}

/// `POST /api/v1/alarms/login`: the user name and password typed in the
/// login dialog, under the connection of the snapshot shown when the dialog
/// opened. The credentials only ever go to that connection's target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AlarmLoginRequest {
    pub connection_id: AlarmConnectionId,
    pub username: String,
    pub password: AlarmPassword,
}

/// A login: the token for the terminal's host only, the connection it
/// belongs to, and what the user may do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlarmLogin {
    pub connection_id: AlarmConnectionId,
    pub token: AlarmSessionToken,
    /// The name the user logged in with.
    pub username: String,
    /// `alarm.ack` among the session's permissions.
    pub can_ack: bool,
    /// `alarm.define` among the session's permissions.
    pub can_define: bool,
}

/// `POST /api/v1/alarms/logout`: the connection the session was opened
/// under (the token travels in the header).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AlarmLogoutRequest {
    pub connection_id: AlarmConnectionId,
}

/// The logout reached the alarm server (or the session was already gone).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlarmLoggedOut {
    pub connection_id: AlarmConnectionId,
}

/// `POST /api/v1/alarms/ack`: the occurrences shown, under the connection
/// of the snapshot they were read from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AlarmAckRequest {
    pub connection_id: AlarmConnectionId,
    pub items: Vec<AckItem>,
}

/// The alarm server's result of each item, in the order sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlarmAckAnswer {
    pub connection_id: AlarmConnectionId,
    pub results: Vec<AckItemResult>,
}

#[derive(Serialize)]
struct LoginBody<'a> {
    username: &'a str,
    password: &'a str,
}

#[derive(Deserialize)]
struct LoginAnswer {
    #[serde(default)]
    success: bool,
    #[serde(default)]
    token: Option<String>,
}

#[derive(Deserialize)]
struct IdentityAnswer {
    #[serde(default)]
    permissions: Vec<String>,
}

fn invalid(message: &str) -> ServerError {
    ServerError::new(ErrorCode::InvalidRequest, message)
}

pub(crate) fn session_expired() -> ServerError {
    ServerError::new(
        ErrorCode::AlarmSessionExpired,
        "the alarm server no longer knows this login; log in again",
    )
}

pub(crate) fn permission_denied() -> ServerError {
    ServerError::new(
        ErrorCode::AlarmPermissionDenied,
        "the alarm server refused this user the permission",
    )
}

pub(crate) fn uncertain(what: &str) -> ServerError {
    ServerError::new(
        ErrorCode::AlarmUncertain,
        format!("no answer came from the alarm server to the {what}; its result is unknown and it is not sent again"),
    )
}

fn contains_secret(value: &serde_json::Value, secret: &str) -> bool {
    match value {
        serde_json::Value::String(text) => text.contains(secret),
        serde_json::Value::Array(items) => items.iter().any(|item| contains_secret(item, secret)),
        serde_json::Value::Object(fields) => fields
            .iter()
            .any(|(key, value)| key.contains(secret) || contains_secret(value, secret)),
        _ => false,
    }
}

fn safe_upstream_error(status: u16, body: &[u8], secret: &str) -> ServerError {
    let mut error = alarm_error(error_from_status(status, body));
    // Inspect decoded strings, including fields outside the main message.
    // Keep the HTTP status for callers that need to handle the refusal.
    if !secret.is_empty()
        && error
            .upstream
            .as_ref()
            .is_some_and(|upstream| contains_secret(&upstream.body, secret))
    {
        error.message = format!("the alarm server refused the request (HTTP {status})");
        if let Some(upstream) = &mut error.upstream {
            upstream.body = serde_json::Value::Null;
        }
    }
    error
}

/// A 401/403 of the person's token, or the alarm server's own error.
pub(crate) fn session_refusal(status: u16, body: &[u8], token: &AlarmSessionToken) -> ServerError {
    match status {
        401 => session_expired(),
        403 => permission_denied(),
        _ => safe_upstream_error(status, body, token.as_str()),
    }
}

/// A session request that got no answer: the result is unknown. One the
/// server refused before sending (a stale connection, a certificate) stays
/// as it is.
pub(crate) fn unknown_result(error: ServerError, what: &str) -> ServerError {
    if error.code == ErrorCode::AlarmUnreachable {
        uncertain(what)
    } else {
        error
    }
}

/// Logs in to the alarm server of `request.connection_id` (refused with
/// `alarm_connection_changed` before anything is sent when the setting
/// moved on) and reads the session's
/// permissions. A failed identity read logs the fresh session out (once,
/// not waited for) and fails the login.
pub(crate) async fn login(
    shared: &Shared,
    request: &AlarmLoginRequest,
) -> Result<AlarmLogin, ServerError> {
    if request.username.trim().is_empty() || request.password.0.is_empty() {
        return Err(invalid("the user name and the password are required"));
    }
    shared.running()?;
    if shared.alarm_connection().is_none() {
        return Err(ServerError::new(
            ErrorCode::AlarmNotConfigured,
            "no alarm server is configured",
        ));
    }
    // The password goes only to the server the dialog was opened for.
    let connection = shared.alarm_connection_of(request.connection_id)?;
    let client = AlarmServerClient::new(connection.target.clone())
        .map_err(alarm_error)?
        .with_timeout(SESSION_UPSTREAM_TIMEOUT);
    let body = serde_json::to_vec(&LoginBody {
        username: &request.username,
        password: &request.password.0,
    })
    .map_err(|e| ServerError::new(ErrorCode::Internal, e.to_string()))?;
    let answer = client
        .send_banto(reqwest::Method::POST, LOGIN_PATH, None, &[], Some(body))
        .await
        .map_err(alarm_error)?;
    let token = match answer.status {
        200 => {
            let read: LoginAnswer = serde_json::from_slice(&answer.body).map_err(|_| {
                alarm_error(AlarmClientError::Malformed(
                    "the login answer is not {success, token}".into(),
                ))
            })?;
            match (read.success, read.token) {
                (true, Some(token)) => AlarmSessionToken::new(token).map_err(|_| {
                    alarm_error(AlarmClientError::Malformed(
                        "the login answer's token cannot be sent back".into(),
                    ))
                })?,
                _ => {
                    return Err(ServerError::new(
                        ErrorCode::AlarmLoginFailed,
                        "the alarm server refused the login",
                    ))
                }
            }
        }
        401 | 403 => {
            return Err(ServerError::new(
                ErrorCode::AlarmLoginFailed,
                "the alarm server refused the login",
            ))
        }
        429 => {
            return Err(ServerError::new(
                ErrorCode::AlarmLoginLocked,
                "the alarm server locked the login out after failures; wait, then try again",
            ))
        }
        status => {
            return Err(safe_upstream_error(
                status,
                &answer.body,
                &request.password.0,
            ))
        }
    };
    let permissions = match identity(&client, &token).await {
        Ok(permissions) => permissions,
        Err(error) => {
            // Leave no session behind on the alarm server: one logout, not
            // waited for and never sent again.
            tokio::spawn(async move {
                let _ = client
                    .send_session(reqwest::Method::POST, LOGOUT_PATH, &token, None)
                    .await;
            });
            return Err(error);
        }
    };
    Ok(AlarmLogin {
        connection_id: connection.id,
        token,
        username: request.username.clone(),
        can_ack: !shared.ack_access.enabled() && permissions.iter().any(|p| p == PERMISSION_ACK),
        can_define: permissions.iter().any(|p| p == PERMISSION_DEFINE),
    })
}

/// `GET /api/auth/identity`: the session's permissions.
pub(super) async fn identity(
    client: &AlarmServerClient,
    token: &AlarmSessionToken,
) -> Result<Vec<String>, ServerError> {
    let answer = client
        .send_session(reqwest::Method::GET, IDENTITY_PATH, token, None)
        .await
        .map_err(alarm_error)?;
    if answer.status != 200 {
        return Err(session_refusal(answer.status, &answer.body, token));
    }
    let read: IdentityAnswer = serde_json::from_slice(&answer.body).map_err(|_| {
        alarm_error(AlarmClientError::Malformed(
            "the identity answer has no permissions list".into(),
        ))
    })?;
    Ok(read.permissions)
}

/// Logs the session out, once. A session the alarm server no longer knows
/// (401) is logged out as well.
pub(crate) async fn logout(
    shared: &Shared,
    token: &AlarmSessionToken,
    request: &AlarmLogoutRequest,
) -> Result<AlarmLoggedOut, ServerError> {
    if token.is_scada() {
        return Err(session_expired());
    }
    let answer = relay_with_session(
        shared,
        request.connection_id,
        reqwest::Method::POST,
        LOGOUT_PATH,
        token,
        None,
    )
    .await
    .map_err(|e| unknown_result(e, "logout"))?;
    match answer.status {
        200..=299 | 401 => Ok(AlarmLoggedOut {
            connection_id: request.connection_id,
        }),
        status => Err(session_refusal(status, &answer.body, token)),
    }
}

/// Relays one ACK of the occurrences shown and returns each item's result.
pub(crate) async fn ack(
    shared: &Shared,
    token: &AlarmSessionToken,
    request: &AlarmAckRequest,
) -> Result<AlarmAckAnswer, ServerError> {
    if shared.ack_access.enabled() || token.is_scada() {
        return Err(permission_denied());
    }
    if request.items.is_empty() || request.items.len() > MAX_ACK_ITEMS {
        return Err(invalid("an ACK carries 1 to 1000 items"));
    }
    let body = serde_json::to_vec(&AckRequest {
        items: request.items.clone(),
    })
    .map_err(|e| ServerError::new(ErrorCode::Internal, e.to_string()))?;
    let answer = relay_with_session(
        shared,
        request.connection_id,
        reqwest::Method::POST,
        ACK_PATH,
        token,
        Some(body),
    )
    .await
    .map_err(|e| unknown_result(e, "ACK"))?;
    if answer.status != 200 {
        return Err(session_refusal(answer.status, &answer.body, token));
    }
    // A 200 that cannot be read may still have acknowledged: unknown.
    let read: AckResponse = serde_json::from_slice(&answer.body).map_err(|_| uncertain("ACK"))?;
    Ok(AlarmAckAnswer {
        connection_id: request.connection_id,
        results: read.results,
    })
}
