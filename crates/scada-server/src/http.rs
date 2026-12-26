//! The HTTP API of the server (design §3-2, §3-8, §5; S9b-3).
//!
//! [`router`] returns an axum `Router` and binds nothing: the host decides
//! where it listens: plain HTTP on loopback (S9b-3), and the same router
//! behind TLS on the LAN when enabled ([`crate::LanListener`], S9b-4a).
//!
//! | route                              | authentication                 |
//! | ---------------------------------- | ------------------------------ |
//! | `GET /api/v1/identity`             | none                           |
//! | `GET /api/v1/status`               | none on loopback; on the LAN   |
//! |                                    | `Authorization: Bearer <key>`  |
//! | `POST /api/v1/pairings`            | none (limited per address)     |
//! | `GET /api/v1/pairings/{id}`        | `Authorization: Pairing <tok>` |
//! | `POST /api/v1/pairings/{id}/reveal`| `Authorization: Pairing <tok>` |
//! | `POST /api/v1/pairings/{id}/confirm`| `Authorization: Pairing <tok>`|
//! | `POST /api/v1/pairings/{id}/cancel`| `Authorization: Pairing <tok>` |
//! | `GET /api/v1/events` (WebSocket)   | `Authorization: Bearer <key>`  |
//! | `GET /api/v1/tagout`               | `Authorization: Bearer <key>`  |
//! | `POST /api/v1/tagout/place`        | `Authorization: Bearer <key>`  |
//! | `POST /api/v1/tagout/remove`       | `Authorization: Bearer <key>`  |
//! | `POST /api/v1/tagout/check`        | `Authorization: Bearer <key>`  |
//! | `GET /api/v1/tagout/history?limit` | `Authorization: Bearer <key>`  |
//! | `POST /api/v1/writes`              | `Authorization: Bearer <key>`  |
//! | `GET /api/v1/hub/catalog`          | `Authorization: Bearer <key>`  |
//! | `POST /api/v1/hub/read`            | `Authorization: Bearer <key>`  |
//! | `GET /api/v1/values` (WebSocket)   | `Authorization: Bearer <key>`  |
//! | `GET /api/v1/alarms/stream` (WS)   | `Authorization: Bearer <key>`  |
//! | `GET /api/v1/alarms/history`       | `Authorization: Bearer <key>`  |
//! | `GET /api/v1/alarms/status`        | `Authorization: Bearer <key>`  |
//! | `GET /api/v1/alarms/texts`         | `Authorization: Bearer <key>`  |
//! | `POST /api/v1/alarms/login`        | `Authorization: Bearer <key>`  |
//! | `POST /api/v1/alarms/logout`       | key + `X-Alarm-Session: <tok>` |
//! | `POST /api/v1/alarms/ack`          | key + `X-Alarm-Session: <tok>` |
//!
//! The alarm definitions are not a route: only the Editor reads and
//! applies them, in process ([`crate::InProcessClient::alarm_definitions`],
//! `alarm_definitions_put`, `alarm_definitions_takeover`; alarm design
//! §3.1). Unlike the ACK, the `PUT` and the takeover (#480 P6b-4a) have no
//! LAN or loopback route: their `connectionId` comes from that in-process
//! `GET`, and a shared terminal gets `not_embedded`.
//!
//! The tag-out routes (#315 T1b) record the terminal by the name the server
//! registered it with. The key is checked from the request's head before the
//! body is read, so a terminal the server does not know gets
//! `unknown_terminal` at once, whatever body it sends or withholds, and
//! nothing is recorded for it. Recording a reconciliation stays an
//! operation of the server's terminal
//! ([`crate::ServerCore::confirm_tagout_reconciled`]).
//!
//! The identity (`{ serviceId }` only) needs no key anywhere: a terminal
//! reads it before it sends its key (design §5.1). On
//! the LAN the status (version, uptime, listening URLs) is for registered
//! terminals only ([`lan_router`], #496 owner), so an unregistered peer
//! learns nothing but the `serviceId`. On loopback it stays open as in
//! S9b-3: the loopback port serves this computer only, and the host's own
//! status display reads it without a key.
//!
//! The pairing routes (段階 3 A1, [`crate::pairing`]) need no key: they are
//! how a terminal gets one. On loopback the peer is this computer and the
//! fingerprint in the number is 0; on the LAN the peer is the TCP peer
//! (`ConnectInfo`) and the fingerprint is the LAN certificate's. Approving,
//! refusing and listing the pairings are operations of the server's
//! terminal ([`crate::ServerCore::approve_pairing`]), not routes.
//!
//! Listing and revoking terminals are operations of the server's terminal
//! ([`crate::ServerCore::terminals`], [`crate::ServerCore::revoke_terminal`])
//! and are not offered over HTTP: until authentication resumes there is no
//! way to tell the server's operator from another local process.

mod browser;
pub(crate) use browser::Samples;

use std::sync::Arc;
use std::time::Duration;

use crate::ack_access::desktop;
use axum::extract::rejection::JsonRejection;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, FromRequestParts, Path, RawQuery, State};
use axum::http::request::Parts;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Extension;
use axum::{Json, Router};
use tokio::sync::watch;

use crate::alarm_server::client::AlarmSessionToken;
use crate::alarm_server::client::HistoryQuery;
use crate::alarm_server::mirror::{MirrorEvent, MirrorSubscription};
use crate::alarm_server::relay::{self as alarm_relay, AlarmHistory, AlarmServerStatus};
use crate::alarm_server::session::{
    self as alarm_session, AlarmAckAnswer, AlarmAckRequest, AlarmLoggedOut, AlarmLogin,
    AlarmLoginRequest, AlarmLogoutRequest,
};
use crate::alarm_server::texts::AlarmTextsSet;
use crate::core::{Shared, Subscription};
use crate::error::{ErrorCode, ServerError};
use crate::hub_read::{HubCatalog, HubRead, HubReadRequest};
use crate::ids::{PairingId, TerminalId};
use crate::listen::LanPeer;
use crate::pairing::{PairingReveal, PairingRoute, PairingStart, PairingStarted, PairingStatus};
use crate::relay::{relay_write, WriteRequest, WriteResult};
use crate::tagout::{
    Caller, CheckWrite, EquipmentTag, PlaceTag, RemoveTag, TagEvent, TagList, WriteCheck,
};
use crate::tagout_access::{ClaimedUser, TagChange, TagOperator, CLAIMED_BY};
use crate::terminals::unknown_terminal;
use crate::values::{self as relay_values, ValuesRequest, ValuesSession};
use crate::ServerCore;

/// The WebSocket close code sent when the terminal's key is revoked while
/// it is subscribed. The client reports it as `unknown_terminal`.
pub const CLOSE_UNKNOWN_TERMINAL: u16 = 4401;

pub const IDENTITY_PATH: &str = "/api/v1/identity";
pub const STATUS_PATH: &str = "/api/v1/status";
pub const EVENTS_PATH: &str = "/api/v1/events";
pub const TAGOUT_PATH: &str = "/api/v1/tagout";
pub const TAGOUT_PLACE_PATH: &str = "/api/v1/tagout/place";
pub const TAGOUT_REMOVE_PATH: &str = "/api/v1/tagout/remove";
pub const TAGOUT_CHECK_PATH: &str = "/api/v1/tagout/check";
pub const TAGOUT_HISTORY_PATH: &str = "/api/v1/tagout/history";
pub const WRITES_PATH: &str = "/api/v1/writes";
pub const HUB_CATALOG_PATH: &str = "/api/v1/hub/catalog";
pub const HUB_READ_PATH: &str = "/api/v1/hub/read";
pub const VALUES_PATH: &str = "/api/v1/values";
/// The server's alarm mirror (#480 P6b-1b, alarm design §5.1): a
/// WebSocket of its own, so its lag rule (a fresh snapshot) does not
/// depend on the values' or the events'.
pub const ALARMS_STREAM_PATH: &str = "/api/v1/alarms/stream";
/// The alarm server's history through the server (#480 P6b-1b-2b, alarm
/// design §5.3), with the alarm server's own query fields.
pub const ALARMS_HISTORY_PATH: &str = "/api/v1/alarms/history";
/// The mirror's state and the alarm server's detail (#480 P6b-1b-2b).
pub const ALARMS_STATUS_PATH: &str = "/api/v1/alarms/status";
/// The applied translations of the alarm texts (#607 L5b-2), or `null`.
/// Read only: they are applied in process by the Editor.
pub const ALARMS_TEXTS_PATH: &str = "/api/v1/alarms/texts";
/// A person's login to the alarm server through the server (#480 P6b-3,
/// alarm design §6.1).
pub const ALARMS_LOGIN_PATH: &str = "/api/v1/alarms/login";
/// The logout of that login.
pub const ALARMS_LOGOUT_PATH: &str = "/api/v1/alarms/logout";
/// An ACK with the person's login (alarm design §6.2).
pub const ALARMS_ACK_PATH: &str = "/api/v1/alarms/ack";
/// The header a terminal carries a person's alarm session token in (the
/// terminal key keeps `Authorization`). Never in a URL or a body.
pub const ALARM_SESSION_HEADER: &str = "x-alarm-session";
/// 段階 3 (design §5.4.3): `POST` asks for a pairing.
pub const PAIRINGS_PATH: &str = "/api/v1/pairings";
const PAIRING_PATH: &str = "/api/v1/pairings/{pairing_id}";
const PAIRING_REVEAL_PATH: &str = "/api/v1/pairings/{pairing_id}/reveal";
const PAIRING_CONFIRM_PATH: &str = "/api/v1/pairings/{pairing_id}/confirm";
const PAIRING_CANCEL_PATH: &str = "/api/v1/pairings/{pairing_id}/cancel";
/// The rows of the history when the request names no `limit`.
pub const DEFAULT_TAG_HISTORY_ROWS: u32 = 100;

/// The API of `core` as a router to be bound by the host on loopback: the
/// status needs no key.
pub fn router(core: &ServerCore) -> Router {
    routes(Router::new().route(STATUS_PATH, get(status)), core).layer(Extension(Listener::Loopback))
}

/// The API of `core` for the LAN listener: as [`router`], but the status
/// needs a registered terminal's key (#496 owner). Served with the TCP
/// peer's address (`ConnectInfo`), which the pairing limits count by.
pub(crate) fn lan_router(core: &ServerCore) -> Router {
    routes(
        browser::routes().route(STATUS_PATH, get(keyed_status)),
        core,
    )
    .layer(Extension(Listener::Lan))
}

/// Which listener serves the router: the pairing takes its peer and
/// fingerprint from it.
#[derive(Debug, Clone, Copy)]
enum Listener {
    Loopback,
    Lan,
}

fn routes(with_status: Router<Arc<Shared>>, core: &ServerCore) -> Router {
    with_status
        .route(IDENTITY_PATH, get(identity))
        .route(PAIRINGS_PATH, post(start_pairing))
        .route(PAIRING_PATH, get(pairing_status))
        .route(PAIRING_REVEAL_PATH, post(reveal_pairing))
        .route(PAIRING_CONFIRM_PATH, post(confirm_pairing))
        .route(PAIRING_CANCEL_PATH, post(cancel_pairing))
        .route(EVENTS_PATH, get(events))
        .route(TAGOUT_PATH, get(tag_list))
        .route(TAGOUT_PLACE_PATH, post(place_tag))
        .route(TAGOUT_REMOVE_PATH, post(remove_tag))
        .route(TAGOUT_CHECK_PATH, post(check_write))
        .route(TAGOUT_HISTORY_PATH, get(tag_history))
        .route(WRITES_PATH, post(write))
        .route(HUB_CATALOG_PATH, get(hub_catalog))
        .route(HUB_READ_PATH, post(hub_read))
        .route(VALUES_PATH, get(values))
        .route(ALARMS_STREAM_PATH, get(alarms))
        .route(ALARMS_HISTORY_PATH, get(alarm_history))
        .route(ALARMS_STATUS_PATH, get(alarm_status))
        .route(ALARMS_TEXTS_PATH, get(alarm_texts))
        .route(ALARMS_LOGIN_PATH, post(alarm_login))
        .route(ALARMS_LOGOUT_PATH, post(alarm_logout))
        .route(desktop::POLICY, get(desktop_policy))
        .route(desktop::LOGIN, post(desktop_login))
        .route(desktop::CHECK, post(desktop_check))
        .route(desktop::LANGUAGE, post(desktop_language))
        .route(desktop::ACK, post(desktop_ack))
        .route(desktop::LOGOUT, post(desktop_logout))
        .route(crate::ack_access::LOGIN, post(ack_login))
        .route(ALARMS_ACK_PATH, post(alarm_ack))
        .with_state(core.shared())
}

/// The HTTP status of an error response.
pub fn status_code(code: ErrorCode) -> StatusCode {
    match code {
        ErrorCode::UnknownTerminal => StatusCode::UNAUTHORIZED,
        ErrorCode::InvalidRequest | ErrorCode::InvalidSetting | ErrorCode::TooManyTags => {
            StatusCode::BAD_REQUEST
        }
        ErrorCode::AlreadyRegistered
        | ErrorCode::TaggedOut
        | ErrorCode::AlreadyTagged
        | ErrorCode::TagChanged
        | ErrorCode::AlreadyRelayed
        | ErrorCode::HubMismatch
        | ErrorCode::RequestWithdrawn
        | ErrorCode::RequestUnknown
        | ErrorCode::HubChanged
        | ErrorCode::ProjectChanged => StatusCode::CONFLICT,
        ErrorCode::UnknownEquipment | ErrorCode::PairingUnknown => StatusCode::NOT_FOUND,
        ErrorCode::PairingExpired => StatusCode::GONE,
        ErrorCode::PairingRefused | ErrorCode::PairingMismatch => StatusCode::CONFLICT,
        // The terminal's own codes; the server never answers them.
        ErrorCode::PairingProtocol
        | ErrorCode::PairingCleanupPending
        | ErrorCode::SavedSettingChanged
        | ErrorCode::PairingNotPermitted => StatusCode::CONFLICT,
        ErrorCode::PairingLocked => StatusCode::TOO_MANY_REQUESTS,
        ErrorCode::PairingBusy => StatusCode::SERVICE_UNAVAILABLE,
        ErrorCode::AuthUnavailable => StatusCode::FORBIDDEN,
        ErrorCode::TagUnknown
        | ErrorCode::HubUnavailable
        | ErrorCode::SectionTimeout
        | ErrorCode::HubUnreachable
        | ErrorCode::HubKeyInvalid
        | ErrorCode::HubUnsupported
        | ErrorCode::HubUnidentified
        | ErrorCode::HubNoReader => StatusCode::SERVICE_UNAVAILABLE,
        ErrorCode::AlarmConnectionChanged
        | ErrorCode::AlarmSessionChanged
        | ErrorCode::AlarmSourceProvisional
        | ErrorCode::AlarmLabelsUnsupported
        | ErrorCode::AlarmDefinitionsChanged
        | ErrorCode::AlarmTranslationsChanged
        | ErrorCode::ProvisionalUnackedRemain
        | ErrorCode::ProvisionalRevertUnconfirmed => StatusCode::CONFLICT,
        ErrorCode::AlarmKeyInvalid
        | ErrorCode::AlarmNotConfigured
        | ErrorCode::AlarmUnreachable
        | ErrorCode::AlarmLabelsUnconfirmed
        | ErrorCode::AlarmCertificateMismatch => StatusCode::SERVICE_UNAVAILABLE,
        // The upstream status when it is carried ([`ApiError`]).
        ErrorCode::AlarmRejected => StatusCode::BAD_GATEWAY,
        ErrorCode::AlarmSessionExpired | ErrorCode::AlarmLoginFailed => StatusCode::UNAUTHORIZED,
        ErrorCode::AlarmPermissionDenied => StatusCode::FORBIDDEN,
        ErrorCode::AlarmLoginLocked => StatusCode::TOO_MANY_REQUESTS,
        ErrorCode::AlarmUncertain => StatusCode::GATEWAY_TIMEOUT,
        ErrorCode::WriteUncertain => StatusCode::BAD_GATEWAY,
        ErrorCode::RecordFailed => StatusCode::INTERNAL_SERVER_ERROR,
        ErrorCode::ServerStopped | ErrorCode::Unreachable => StatusCode::SERVICE_UNAVAILABLE,
        ErrorCode::AlreadyRunning
        | ErrorCode::ProfileCorrupt
        | ErrorCode::StorageFailed
        | ErrorCode::SettingCorrupt
        | ErrorCode::SettingMissing
        | ErrorCode::WrongService
        | ErrorCode::CertificateMismatch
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
    /// The status of the code; an alarm server's refusal keeps the alarm
    /// server's own status (its 400 stays a 400, alarm design §5.3).
    fn into_response(self) -> Response {
        let status = match &self.0.upstream {
            Some(upstream) if self.0.code == ErrorCode::AlarmRejected => {
                StatusCode::from_u16(upstream.status).unwrap_or(StatusCode::BAD_GATEWAY)
            }
            _ => status_code(self.0.code),
        };
        (status, Json(self.0.into_body())).into_response()
    }
}

async fn identity(
    State(shared): State<Arc<Shared>>,
) -> Result<Json<crate::IdentityResponse>, ApiError> {
    Ok(Json(crate::IdentityResponse {
        service_id: shared.status()?.service_id,
    }))
}

async fn status(
    State(shared): State<Arc<Shared>>,
) -> Result<Json<crate::StatusResponse>, ApiError> {
    Ok(Json(shared.status()?))
}

/// The key is checked from the request's head, before the status is read.
async fn keyed_status(
    _terminal: Authenticated,
    State(shared): State<Arc<Shared>>,
) -> Result<Json<crate::StatusResponse>, ApiError> {
    Ok(Json(shared.status()?))
}

/// The route a pairing request came in on: loopback, or the LAN with the
/// TCP peer's address.
struct PairingFrom(PairingRoute);

impl FromRequestParts<Arc<Shared>> for PairingFrom {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &Arc<Shared>) -> Result<Self, ApiError> {
        let internal = |what: &str| ServerError::new(ErrorCode::Internal, what.to_owned());
        match parts.extensions.get::<Listener>() {
            Some(Listener::Loopback) => Ok(Self(PairingRoute::Loopback)),
            Some(Listener::Lan) => {
                let ConnectInfo(peer) = parts
                    .extensions
                    .get::<ConnectInfo<LanPeer>>()
                    .ok_or_else(|| internal("the LAN listener gave no peer address"))?;
                Ok(Self(PairingRoute::Lan(peer.0.ip())))
            }
            None => Err(internal("the router was served without its listener").into()),
        }
    }
}

/// `{pairingId}` of the path and `Authorization: Pairing <token>`. A
/// missing or malformed one is `pairing_unknown`, as a wrong one is.
struct PairingAuth {
    id: PairingId,
    token: String,
}

impl FromRequestParts<Arc<Shared>> for PairingAuth {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, shared: &Arc<Shared>) -> Result<Self, ApiError> {
        let unknown = || {
            ServerError::new(
                ErrorCode::PairingUnknown,
                "no such pairing, or its token is missing; ask for a pairing again",
            )
        };
        let Path(id) = Path::<String>::from_request_parts(parts, shared)
            .await
            .map_err(|_| unknown())?;
        let id = id.parse::<PairingId>().map_err(|_| unknown())?;
        let token = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| {
                let (scheme, token) = value.split_once(' ')?;
                scheme.eq_ignore_ascii_case("Pairing").then(|| token.trim())
            })
            .filter(|token| !token.is_empty())
            .ok_or_else(unknown)?;
        Ok(Self {
            id,
            token: token.to_owned(),
        })
    }
}

async fn start_pairing(
    State(shared): State<Arc<Shared>>,
    PairingFrom(route): PairingFrom,
    body: Result<Json<PairingStart>, JsonRejection>,
) -> Result<Json<PairingStarted>, ApiError> {
    Ok(Json(shared.start_pairing(route, &json_body(body)?)?))
}

async fn reveal_pairing(
    State(shared): State<Arc<Shared>>,
    auth: PairingAuth,
    body: Result<Json<PairingReveal>, JsonRejection>,
) -> Result<Json<PairingStatus>, ApiError> {
    Ok(Json(shared.reveal_pairing(
        auth.id,
        &auth.token,
        &json_body(body)?,
    )?))
}

async fn pairing_status(
    State(shared): State<Arc<Shared>>,
    auth: PairingAuth,
) -> Result<Json<PairingStatus>, ApiError> {
    Ok(Json(shared.pairing_status(auth.id, &auth.token)?))
}

async fn confirm_pairing(
    State(shared): State<Arc<Shared>>,
    auth: PairingAuth,
) -> Result<Json<PairingStatus>, ApiError> {
    Ok(Json(shared.confirm_pairing(auth.id, &auth.token)?))
}

async fn cancel_pairing(
    State(shared): State<Arc<Shared>>,
    auth: PairingAuth,
) -> Result<Json<PairingStatus>, ApiError> {
    Ok(Json(shared.cancel_pairing(auth.id, &auth.token)?))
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

/// The values subscription (PR-R2): as `events`, the key is checked and
/// the subscription opened before the upgrade, and a revocation watcher is
/// installed before the key is checked.
async fn values(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
    upgrade: Result<WebSocketUpgrade, axum::extract::ws::rejection::WebSocketUpgradeRejection>,
) -> Result<Response, ApiError> {
    let revocations = shared.revocations();
    let key = bearer(&headers).ok_or_else(unknown_terminal)?;
    let terminal = shared.authenticate(key)?;
    let upgrade =
        upgrade.map_err(|e| ServerError::new(ErrorCode::InvalidRequest, e.body_text()))?;
    let session = relay_values::open(&shared)?;
    let connection = Connection::open(Arc::clone(&shared), terminal);
    Ok(upgrade.on_upgrade(move |socket| relay(socket, session, connection, revocations)))
}

/// The alarm mirror (#480 P6b-1b): as `events`, the key is checked and the
/// subscription taken before the upgrade, and a revocation watcher is
/// installed before the key is checked. Server to terminal only: what the
/// terminal sends is ignored, as on `events`, except a close.
async fn alarms(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
    upgrade: Result<WebSocketUpgrade, axum::extract::ws::rejection::WebSocketUpgradeRejection>,
) -> Result<Response, ApiError> {
    let revocations = shared.revocations();
    let key = bearer(&headers).ok_or_else(unknown_terminal)?;
    let terminal = shared.authenticate(key)?;
    let upgrade =
        upgrade.map_err(|e| ServerError::new(ErrorCode::InvalidRequest, e.body_text()))?;
    let subscription = shared.subscribe_alarms()?;
    let hold = shared.alarm_forward_hold();
    let connection = Connection::open(Arc::clone(&shared), terminal);
    Ok(upgrade.on_upgrade(move |socket| async move {
        if !hold.is_zero() {
            tokio::time::sleep(hold).await;
        }
        forward(socket, subscription, connection, revocations).await;
    }))
}

/// One page of the alarm server's history (#480 P6b-1b-2b). The query
/// takes the alarm server's own fields only.
async fn alarm_history(
    State(shared): State<Arc<Shared>>,
    _: Authenticated,
    RawQuery(query): RawQuery,
) -> Result<Json<AlarmHistory>, ApiError> {
    let query = HistoryQuery::parse(query.as_deref().unwrap_or_default())
        .map_err(|message| ServerError::new(ErrorCode::InvalidRequest, message))?;
    Ok(Json(alarm_relay::history(&shared, &query).await?))
}

/// The mirror's state and the alarm server's detail (#480 P6b-1b-2b).
async fn alarm_status(
    State(shared): State<Arc<Shared>>,
    _: Authenticated,
) -> Result<Json<AlarmServerStatus>, ApiError> {
    Ok(Json(alarm_relay::status(&shared).await?))
}

/// The applied translations the mirror's state names (#607 L5b-2).
async fn alarm_texts(
    State(shared): State<Arc<Shared>>,
    _: Authenticated,
) -> Result<Json<Option<AlarmTextsSet>>, ApiError> {
    Ok(Json(shared.alarm_texts()?))
}

/// A person's login to the alarm server (#480 P6b-3). The key is checked
/// from the head before the body (the password) is read.
async fn alarm_login(
    State(shared): State<Arc<Shared>>,
    _: Authenticated,
    body: Result<Json<AlarmLoginRequest>, JsonRejection>,
) -> Result<Json<AlarmLogin>, ApiError> {
    Ok(Json(
        alarm_session::login(&shared, &json_body(body)?).await?,
    ))
}

async fn desktop_policy(State(shared): State<Arc<Shared>>, _: Authenticated) -> Json<bool> {
    Json(shared.ack_access.enabled())
}
async fn desktop_login(
    State(shared): State<Arc<Shared>>,
    Authenticated(id): Authenticated,
    body: Result<Json<desktop::Login>, JsonRejection>,
) -> Result<Json<desktop::Handle>, ApiError> {
    let input = body
        .map_err(|_| ServerError::new(ErrorCode::InvalidRequest, "invalid desktop login"))?
        .0;
    Ok(Json(
        shared.ack_access.desktop_login(&shared, id, input).await?,
    ))
}
async fn desktop_ack(
    State(shared): State<Arc<Shared>>,
    Authenticated(id): Authenticated,
    body: Result<Json<desktop::Ack>, JsonRejection>,
) -> Result<Json<AlarmAckAnswer>, ApiError> {
    let input = body
        .map_err(|_| ServerError::new(ErrorCode::InvalidRequest, "invalid desktop ACK"))?
        .0;
    Ok(Json(
        shared.ack_access.desktop_ack(&shared, id, input).await?,
    ))
}
async fn desktop_check(
    State(shared): State<Arc<Shared>>,
    Authenticated(id): Authenticated,
    Json(handle): Json<desktop::Handle>,
) -> Result<Json<desktop::Identity>, ApiError> {
    Ok(Json(
        shared
            .ack_access
            .desktop_check(&shared, id, &handle)
            .await?,
    ))
}
async fn desktop_language(
    State(shared): State<Arc<Shared>>,
    Authenticated(id): Authenticated,
    body: Result<Json<desktop::Language>, JsonRejection>,
) -> Result<Json<Option<crate::DisplayLocale>>, ApiError> {
    let input = body
        .map_err(|_| ServerError::new(ErrorCode::InvalidRequest, "invalid desktop language"))?
        .0;
    Ok(Json(
        shared
            .ack_access
            .desktop_language(&shared, id, input)
            .await?,
    ))
}
async fn desktop_logout(
    State(shared): State<Arc<Shared>>,
    Authenticated(id): Authenticated,
    Json(handle): Json<desktop::Handle>,
) -> Json<()> {
    shared.ack_access.desktop_logout(id, &handle);
    Json(())
}

async fn ack_login(
    State(shared): State<Arc<Shared>>,
    Authenticated(id): Authenticated,
    body: Result<Json<AlarmLoginRequest>, JsonRejection>,
) -> Result<Json<AlarmLogin>, ApiError> {
    Ok(Json(
        shared
            .ack_access
            .login(&shared, id, json_body(body)?)
            .await?,
    ))
}

async fn alarm_logout(
    State(shared): State<Arc<Shared>>,
    Authenticated(id): Authenticated,
    session: AlarmSession,
    body: Result<Json<AlarmLogoutRequest>, JsonRejection>,
) -> Result<Json<AlarmLoggedOut>, ApiError> {
    let request = json_body(body)?;
    if session.0.is_scada() {
        shared.ack_access.logout(id, &session.0);
        return Ok(Json(AlarmLoggedOut {
            connection_id: request.connection_id,
        }));
    }
    Ok(Json(
        alarm_session::logout(&shared, &session.0, &request).await?,
    ))
}

async fn alarm_ack(
    State(shared): State<Arc<Shared>>,
    Authenticated(id): Authenticated,
    session: AlarmSession,
    body: Result<Json<AlarmAckRequest>, JsonRejection>,
) -> Result<Json<AlarmAckAnswer>, ApiError> {
    let request = json_body(body)?;
    if shared.ack_access.enabled() {
        return Ok(Json(
            shared
                .ack_access
                .ack(&shared, id, &session.0, request)
                .await?,
        ));
    }
    Ok(Json(
        alarm_session::ack(&shared, &session.0, &request).await?,
    ))
}

/// The person's alarm session token of `X-Alarm-Session`. Its refusal
/// does not repeat it.
struct AlarmSession(AlarmSessionToken);

impl FromRequestParts<Arc<Shared>> for AlarmSession {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &Arc<Shared>) -> Result<Self, ApiError> {
        let token = parts
            .headers
            .get(ALARM_SESSION_HEADER)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| {
                ServerError::new(
                    ErrorCode::InvalidRequest,
                    "the request carries no alarm session (X-Alarm-Session)",
                )
            })?;
        Ok(Self(AlarmSessionToken::new(token)?))
    }
}

/// The registered terminal sending the request's key, as an extractor of
/// the request's head. Axum runs it before the body extractor, so a
/// request without an active key is answered `unknown_terminal` without
/// waiting for its body (#489 Codex).
struct Authenticated(TerminalId);

impl FromRequestParts<Arc<Shared>> for Authenticated {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, shared: &Arc<Shared>) -> Result<Self, ApiError> {
        let key = bearer(&parts.headers).ok_or_else(unknown_terminal)?;
        Ok(Self(shared.authenticate(key)?))
    }
}

fn json_body<T>(body: Result<Json<T>, JsonRejection>) -> Result<T, ServerError> {
    body.map(|Json(value)| value)
        .map_err(|e| ServerError::new(ErrorCode::InvalidRequest, e.body_text()))
}

async fn tag_list(
    State(shared): State<Arc<Shared>>,
    _: Authenticated,
) -> Result<Json<TagList>, ApiError> {
    Ok(Json(shared.tag_list()?))
}

/// Places a tag for a registered terminal (design
/// `tagout-operator-identity.md` §4): the user is the proof in
/// `X-Scada-Desktop`, the statement in `claimedBy`, or nobody logged in.
async fn place_tag(
    State(shared): State<Arc<Shared>>,
    Authenticated(terminal): Authenticated,
    headers: HeaderMap,
    body: Result<Json<serde_json::Value>, JsonRejection>,
) -> Result<Json<EquipmentTag>, ApiError> {
    let (request, operator) = tag_request::<PlaceTag>(&headers, json_body(body)?)?;
    Ok(Json(
        shared
            .terminal_tag_change(terminal, TagChange::Place(&request), &operator)
            .await?,
    ))
}

async fn remove_tag(
    State(shared): State<Arc<Shared>>,
    Authenticated(terminal): Authenticated,
    headers: HeaderMap,
    body: Result<Json<serde_json::Value>, JsonRejection>,
) -> Result<Json<EquipmentTag>, ApiError> {
    let (request, operator) = tag_request::<RemoveTag>(&headers, json_body(body)?)?;
    Ok(Json(
        shared
            .terminal_tag_change(terminal, TagChange::Remove(&request), &operator)
            .await?,
    ))
}

/// The tag request of a body and who asks: a proof and a statement
/// together are refused.
fn tag_request<T: serde::de::DeserializeOwned>(
    headers: &HeaderMap,
    mut body: serde_json::Value,
) -> Result<(T, TagOperator), ServerError> {
    let invalid = |e: serde_json::Error| ServerError::new(ErrorCode::InvalidRequest, e.to_string());
    let claimed = body
        .as_object_mut()
        .and_then(|fields| fields.remove(CLAIMED_BY))
        .map(serde_json::from_value::<ClaimedUser>)
        .transpose()
        .map_err(invalid)?;
    let request = serde_json::from_value(body).map_err(invalid)?;
    let operator = match (desktop_handle(headers)?, claimed) {
        (Some(_), Some(_)) => {
            return Err(ServerError::new(
                ErrorCode::InvalidRequest,
                "a tag request carries a proof or a statement of its user, not both",
            ))
        }
        (Some(handle), None) => TagOperator::Desktop(handle),
        (None, Some(claimed)) => TagOperator::Claimed(claimed),
        (None, None) => TagOperator::Unauthenticated,
    };
    Ok((request, operator))
}

/// The shared-identity login of `X-Scada-Desktop`, if any.
fn desktop_handle(headers: &HeaderMap) -> Result<Option<desktop::Handle>, ServerError> {
    headers
        .get(desktop::HEADER)
        .map(|value| {
            let raw = value.to_str().map_err(|_| {
                ServerError::new(ErrorCode::InvalidRequest, "invalid desktop handle")
            })?;
            AlarmSessionToken::new(raw).map(desktop::Handle)
        })
        .transpose()
}

async fn check_write(
    State(shared): State<Arc<Shared>>,
    _: Authenticated,
    body: Result<Json<CheckWrite>, JsonRejection>,
) -> Result<Json<WriteCheck>, ApiError> {
    Ok(Json(shared.check_write(&json_body(body)?)?))
}

/// Relays a write (S9b-5a). The key is checked from the head before the
/// body is read, as for the tag-out routes.
async fn write(
    State(shared): State<Arc<Shared>>,
    Authenticated(terminal): Authenticated,
    headers: HeaderMap,
    body: Result<Json<WriteRequest>, JsonRejection>,
) -> Result<Json<WriteResult>, ApiError> {
    let caller = Caller::Terminal(terminal);
    let request = json_body(body)?;
    let handle = desktop_handle(&headers)?;
    Ok(Json(relay_write(shared, &caller, request, handle).await?))
}

/// Reads the Hub's catalog through the server (PR-R1).
async fn hub_catalog(
    State(shared): State<Arc<Shared>>,
    _: Authenticated,
) -> Result<Json<HubCatalog>, ApiError> {
    Ok(Json(shared.hub_catalog().await?))
}

/// Reads tags of the Hub through the server (PR-R1). The key is checked
/// from the head before the body is read.
async fn hub_read(
    State(shared): State<Arc<Shared>>,
    _: Authenticated,
    body: Result<Json<HubReadRequest>, JsonRejection>,
) -> Result<Json<HubRead>, ApiError> {
    Ok(Json(shared.hub_read(&json_body(body)?).await?))
}

async fn tag_history(
    State(shared): State<Arc<Shared>>,
    _: Authenticated,
    RawQuery(query): RawQuery,
) -> Result<Json<Vec<TagEvent>>, ApiError> {
    let limit = history_limit(query.as_deref())?;
    Ok(Json(shared.tag_history(limit)?))
}

/// `limit=<n>` of the query, [`DEFAULT_TAG_HISTORY_ROWS`] when absent.
fn history_limit(query: Option<&str>) -> Result<u32, ServerError> {
    let mut limit = DEFAULT_TAG_HISTORY_ROWS;
    for pair in query
        .unwrap_or_default()
        .split('&')
        .filter(|p| !p.is_empty())
    {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        if name != "limit" {
            return Err(ServerError::new(
                ErrorCode::InvalidRequest,
                format!("unknown query parameter {name:?}"),
            ));
        }
        limit = value.parse().map_err(|_| {
            ServerError::new(
                ErrorCode::InvalidRequest,
                format!("limit {value:?} is not a count"),
            )
        })?;
    }
    Ok(limit)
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
async fn forward<F: Feed>(
    mut socket: WebSocket,
    mut subscription: F,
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

/// A server-to-terminal subscription [`forward`] sends: the events, or the
/// alarm mirror (whose own lag rule sends a fresh state and snapshot).
trait Feed: Send {
    type Item: serde::Serialize;

    fn next(&mut self) -> impl std::future::Future<Output = Option<Self::Item>> + Send;
}

impl Feed for Subscription {
    type Item = crate::api::ServerEvent;

    async fn next(&mut self) -> Option<Self::Item> {
        Subscription::next(self).await
    }
}

impl Feed for MirrorSubscription {
    type Item = MirrorEvent;

    async fn next(&mut self) -> Option<MirrorEvent> {
        MirrorSubscription::next(self).await
    }
}

/// Relays one terminal's values: the session's frames out, its `want`s in.
/// Ends like [`forward`]: a normal close when the core stops, 4401 when
/// the terminal is revoked, and a frame not sent within [`SEND_TIMEOUT`]
/// drops the connection.
async fn relay(
    mut socket: WebSocket,
    mut session: ValuesSession,
    connection: Connection,
    mut revocations: watch::Receiver<u64>,
) {
    loop {
        tokio::select! {
            biased;
            () = revoked(&mut revocations, &connection) => {
                close_revoked(&mut socket).await;
                return;
            }
            message = session.next() => {
                let Some(message) = message else {
                    send(&mut socket, Message::Close(None)).await;
                    return;
                };
                let Ok(text) = serde_json::to_string(&message) else {
                    return;
                };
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
                Some(Ok(Message::Text(text))) => {
                    match serde_json::from_str::<ValuesRequest>(text.as_str()) {
                        Ok(ValuesRequest::Want { tags }) => session.want(tags),
                        Err(e) => session.refuse(ServerError::new(
                            ErrorCode::InvalidRequest,
                            format!("not a values request: {e}"),
                        )),
                    }
                }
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
