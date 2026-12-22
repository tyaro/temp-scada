//! The terminal-side port of the server (design §3-2, §4).

use std::future::Future;
use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::alarm_server::apply::{
    self as alarm_apply, AlarmDefinitionsApplied, AlarmDefinitionsPut, AlarmDefinitionsTakeover,
};
use crate::alarm_server::client::AlarmSessionToken;
use crate::alarm_server::client::HistoryQuery as AlarmHistoryQuery;
use crate::alarm_server::mirror::{MirrorEvent, MirrorSubscription};
use crate::alarm_server::relay::{
    self as alarm_relay, AlarmDefinitions, AlarmHistory, AlarmServerStatus,
};
use crate::alarm_server::session::{
    self as alarm_session, AlarmAckAnswer, AlarmAckRequest, AlarmLoggedOut, AlarmLogin,
    AlarmLoginRequest, AlarmLogoutRequest,
};
use crate::alarm_server::texts::{
    self as alarm_texts, AlarmTextsSet, AlarmTranslations, AlarmTranslationsApplied,
    AlarmTranslationsApply, AlarmTranslationsChecked,
};
use crate::api::{ServerEvent, StatusResponse};
use crate::core::{Shared, Subscription};
use crate::error::{ErrorBody, ErrorCode, ServerError};
use crate::hub_read::{HubCatalog, HubRead, HubReadRequest};
use crate::relay::{relay_write, WriteRequest, WriteResult};
use crate::tagout::{
    Caller, CheckWrite, EquipmentTag, PlaceTag, RemoveTag, TagEvent, TagList, TagUser, WriteCheck,
};
use crate::tagout_access::{TagOperator, TagTurn};
use crate::values::{self, ValuesMessage, ValuesRequest, ValuesSession};

/// What a terminal can ask of the server. Implemented in process
/// ([`InProcessClient`]) and over HTTP (S9b-3); both pass the same contract
/// tests.
pub trait ServerClient: Send + Sync {
    type Events: EventStream;
    type Values: ValueStream;
    type Alarms: AlarmEvents;

    /// `GET /api/v1/status`.
    fn status(&self) -> impl Future<Output = Result<StatusResponse, ServerError>> + Send;

    /// `GET /api/v1/events`: a snapshot, then the changes.
    fn subscribe(&self) -> impl Future<Output = Result<Self::Events, ServerError>> + Send;

    /// `GET /api/v1/tagout`: the tags placed now and whether they can be
    /// trusted (#315 T1b).
    fn tags(&self) -> impl Future<Output = Result<TagList, ServerError>> + Send;

    /// `POST /api/v1/tagout/place`. The server records this terminal by its
    /// own name for it (the embedded terminal, or the registered name), and
    /// the user `operator` names (design `tagout-operator-identity.md` §4):
    /// in process, the host's user; over HTTP, the proof or the statement
    /// the server checks.
    fn place_tag(
        &self,
        request: &PlaceTag,
        operator: &TagOperator,
    ) -> impl Future<Output = Result<EquipmentTag, ServerError>> + Send;

    /// `POST /api/v1/tagout/remove`, as [`Self::place_tag`].
    fn remove_tag(
        &self,
        request: &RemoveTag,
        operator: &TagOperator,
    ) -> impl Future<Output = Result<EquipmentTag, ServerError>> + Send;

    /// `POST /api/v1/tagout/check`: may this write be sent?
    fn check_write(
        &self,
        request: &CheckWrite,
    ) -> impl Future<Output = Result<WriteCheck, ServerError>> + Send;

    /// `GET /api/v1/tagout/history?limit=`: the newest rows, at most
    /// [`crate::MAX_TAG_HISTORY_ROWS`].
    fn tag_history(
        &self,
        limit: u32,
    ) -> impl Future<Output = Result<Vec<TagEvent>, ServerError>> + Send;

    /// `POST /api/v1/writes`: relays one write to the Hub (S9b-5a, design
    /// §6). A write that was sent answers `accepted`, `rejected` or
    /// `uncertain`; one refused before any send is an error. An answer lost
    /// after the request may have reached the server is `write_uncertain`:
    /// the caller records it so and never sends it again.
    fn write(
        &self,
        request: &WriteRequest,
    ) -> impl Future<Output = Result<WriteResult, ServerError>> + Send;

    /// `GET /api/v1/hub/catalog`: the Hub's catalog read by the server,
    /// with its `hubId` and the server's Hub generation (PR-R1).
    fn hub_catalog(&self) -> impl Future<Output = Result<HubCatalog, ServerError>> + Send;

    /// `POST /api/v1/hub/read`: the catalog rows and values of the named
    /// tags read by the server, with its `hubId` and generation (PR-R1).
    fn hub_read(
        &self,
        request: &HubReadRequest,
    ) -> impl Future<Output = Result<HubRead, ServerError>> + Send;

    /// `GET /api/v1/values` (WebSocket): the values of the tags this
    /// terminal wants, a snapshot then changes, relayed from the server's
    /// one Hub subscription (PR-R2). It starts with a snapshot of no tags.
    fn values(&self) -> impl Future<Output = Result<Self::Values, ServerError>> + Send;

    /// The server's alarm mirror (#480 P6b-1b, design §5.1): the state
    /// first, then the snapshot if there is one, then changes, statuses
    /// and states. A terminal that falls behind gets a fresh state and
    /// snapshot, never a gap. Server to terminal only.
    fn alarms(&self) -> impl Future<Output = Result<Self::Alarms, ServerError>> + Send;

    /// `GET /api/v1/alarms/history` (#480 P6b-1b-2b, alarm design §5.3):
    /// one page of the alarm server's history read with the server's read
    /// key, under the connection it names. The alarm server's 400 comes
    /// back as `alarm_rejected` with its status and body unchanged.
    fn alarm_history(
        &self,
        query: &AlarmHistoryQuery,
    ) -> impl Future<Output = Result<AlarmHistory, ServerError>> + Send;

    /// `GET /api/v1/alarms/status`: the mirror's state, and the alarm
    /// server's `status/detail` when it can be read (its absence is
    /// explained, not an error).
    fn alarm_status(&self) -> impl Future<Output = Result<AlarmServerStatus, ServerError>> + Send;

    /// `GET /api/v1/alarms/texts` (#607 L5b-2): the applied translations
    /// that [`crate::MirrorStatus::alarm_texts`] names, or none.
    fn alarm_texts(
        &self,
    ) -> impl Future<Output = Result<Option<AlarmTextsSet>, ServerError>> + Send;

    /// `POST /api/v1/alarms/login` (#480 P6b-3, alarm design §6.1): logs a
    /// person in to the current alarm server and reads the session's
    /// permissions. The token is for the terminal's host only; nothing is
    /// sent again.
    fn alarm_login(
        &self,
        request: &AlarmLoginRequest,
    ) -> impl Future<Output = Result<AlarmLogin, ServerError>> + Send;

    /// `POST /api/v1/alarms/logout`: once, under the session's connection.
    fn alarm_logout(
        &self,
        request: &AlarmLogoutRequest,
        token: &AlarmSessionToken,
    ) -> impl Future<Output = Result<AlarmLoggedOut, ServerError>> + Send;

    /// `POST /api/v1/alarms/ack` (alarm design §6.2): the occurrences shown,
    /// with the person's token, under the snapshot's connection. Never sent
    /// again.
    fn alarm_ack(
        &self,
        request: &AlarmAckRequest,
        token: &AlarmSessionToken,
    ) -> impl Future<Output = Result<AlarmAckAnswer, ServerError>> + Send;
}

/// One terminal's alarm subscription ([`ServerClient::alarms`]).
pub trait AlarmEvents: Send {
    /// The next frame; `None` when the server ended the subscription (it
    /// stopped).
    fn next_event(
        &mut self,
    ) -> impl Future<Output = Result<Option<MirrorEvent>, ServerError>> + Send;
}

/// One values subscription.
pub trait ValueStream: Send {
    /// Sends the whole set of tags (external names) the terminal wants
    /// now. A set the server does not take comes back as `refused`.
    fn want(&mut self, tags: Vec<String>) -> impl Future<Output = Result<(), ServerError>> + Send;

    /// The next frame; `Ok(None)` when the subscription has ended (the
    /// server stopped or the connection closed). A revoked terminal is
    /// `unknown_terminal`.
    fn next_message(
        &mut self,
    ) -> impl Future<Output = Result<Option<ValuesMessage>, ServerError>> + Send;
}

/// The events of one subscription.
pub trait EventStream: Send {
    /// The next event; `Ok(None)` when the subscription has ended (the
    /// server stopped or the connection closed). After a stop, events not
    /// read yet are discarded, not delivered first: every implementation
    /// ends the same way an HTTP subscription does when its connection
    /// closes.
    fn next_event(
        &mut self,
    ) -> impl Future<Output = Result<Option<ServerEvent>, ServerError>> + Send;
}

/// The client for a terminal embedded in the same process as the core.
/// It asks as the server's own terminal ([`Caller::Embedded`]).
///
/// Every response is passed through its JSON form, so the embedded terminal
/// sees exactly what an HTTP terminal would (design §4).
#[derive(Debug, Clone)]
pub struct InProcessClient {
    shared: Arc<Shared>,
}

impl InProcessClient {
    /// The display language of a person the in-process host verified, after
    /// storing `change` when given.
    pub fn person_locale(
        &self,
        issuer: &str,
        sub: &str,
        change: Option<Option<crate::DisplayLocale>>,
    ) -> Result<Option<crate::DisplayLocale>, ServerError> {
        self.shared.change_person_locale(issuer, sub, change)
    }

    /// Only the in-process host owns this route. No terminal id or name is
    /// accepted from a webview or from HTTP.
    pub async fn desktop_ack(
        &self,
        req: AlarmAckRequest,
        account: Option<Arc<dyn crate::ack_access::Account>>,
    ) -> Result<AlarmAckAnswer, ServerError> {
        self.shared
            .ack_access
            .embedded_ack(&self.shared, req, account)
            .await
    }
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        Self { shared }
    }

    /// The write gate for one tag operation of the server's terminal (design
    /// `tagout-operator-identity.md` §4): the host checks its user again
    /// once it holds it, then records with the turn.
    pub async fn tag_turn(&self) -> Result<TagTurn, ServerError> {
        self.shared.tag_turn_of(Caller::Embedded).await
    }
}

/// The user of an in-process tag operation: the host's, or nobody logged
/// in. A shared terminal's proof or statement is for HTTP only.
fn in_process_user(operator: &TagOperator) -> Result<TagUser, ServerError> {
    match operator {
        TagOperator::Unauthenticated => Ok(TagUser::unauthenticated()),
        TagOperator::Host(user) => Ok(user.clone()),
        TagOperator::Desktop(_) | TagOperator::Claimed(_) => Err(ServerError::new(
            ErrorCode::InvalidRequest,
            "a shared terminal's user is not accepted in process",
        )),
    }
}

impl ServerClient for InProcessClient {
    type Events = InProcessEvents;
    type Values = InProcessValues;
    type Alarms = InProcessAlarms;

    async fn status(&self) -> Result<StatusResponse, ServerError> {
        wire_result(self.shared.status())
    }

    async fn subscribe(&self) -> Result<InProcessEvents, ServerError> {
        wire_error(self.shared.subscribe()).map(|inner| InProcessEvents { inner })
    }

    async fn tags(&self) -> Result<TagList, ServerError> {
        wire_result(self.shared.tag_list())
    }

    async fn place_tag(
        &self,
        request: &PlaceTag,
        operator: &TagOperator,
    ) -> Result<EquipmentTag, ServerError> {
        let request = through_wire(request)?;
        let user = in_process_user(operator)?;
        let turn = self.shared.tag_turn_of(Caller::Embedded).await;
        wire_result(turn.and_then(|turn| turn.place(&request, &user)))
    }

    async fn remove_tag(
        &self,
        request: &RemoveTag,
        operator: &TagOperator,
    ) -> Result<EquipmentTag, ServerError> {
        let request = through_wire(request)?;
        let user = in_process_user(operator)?;
        let turn = self.shared.tag_turn_of(Caller::Embedded).await;
        wire_result(turn.and_then(|turn| turn.remove(&request, &user)))
    }

    async fn check_write(&self, request: &CheckWrite) -> Result<WriteCheck, ServerError> {
        let request = through_wire(request)?;
        wire_result(self.shared.check_write(&request))
    }

    async fn tag_history(&self, limit: u32) -> Result<Vec<TagEvent>, ServerError> {
        wire_result(self.shared.tag_history(limit))
    }

    async fn write(&self, request: &WriteRequest) -> Result<WriteResult, ServerError> {
        let request = through_wire(request)?;
        let shared = Arc::clone(&self.shared);
        wire_result(relay_write(shared, &Caller::Embedded, request, None).await)
    }

    async fn hub_catalog(&self) -> Result<HubCatalog, ServerError> {
        wire_result(self.shared.hub_catalog().await)
    }

    async fn hub_read(&self, request: &HubReadRequest) -> Result<HubRead, ServerError> {
        let request = through_wire(request)?;
        wire_result(self.shared.hub_read(&request).await)
    }

    async fn values(&self) -> Result<InProcessValues, ServerError> {
        wire_error(values::open(&self.shared)).map(|session| InProcessValues { session })
    }

    async fn alarms(&self) -> Result<InProcessAlarms, ServerError> {
        wire_error(self.shared.subscribe_alarms()).map(|inner| InProcessAlarms { inner })
    }

    async fn alarm_history(&self, query: &AlarmHistoryQuery) -> Result<AlarmHistory, ServerError> {
        let query = through_wire(query)?;
        wire_result(alarm_relay::history(&self.shared, &query).await)
    }

    async fn alarm_status(&self) -> Result<AlarmServerStatus, ServerError> {
        wire_result(alarm_relay::status(&self.shared).await)
    }

    async fn alarm_texts(&self) -> Result<Option<AlarmTextsSet>, ServerError> {
        wire_result(self.shared.alarm_texts())
    }

    async fn alarm_login(&self, request: &AlarmLoginRequest) -> Result<AlarmLogin, ServerError> {
        let request = through_wire(request)?;
        wire_result(alarm_session::login(&self.shared, &request).await)
    }

    async fn alarm_logout(
        &self,
        request: &AlarmLogoutRequest,
        token: &AlarmSessionToken,
    ) -> Result<AlarmLoggedOut, ServerError> {
        let request = through_wire(request)?;
        wire_result(alarm_session::logout(&self.shared, token, &request).await)
    }

    async fn alarm_ack(
        &self,
        request: &AlarmAckRequest,
        token: &AlarmSessionToken,
    ) -> Result<AlarmAckAnswer, ServerError> {
        let request = through_wire(request)?;
        wire_result(alarm_session::ack(&self.shared, token, &request).await)
    }
}

impl InProcessClient {
    /// The alarm definitions applied for the server's Hub, with their
    /// `ETag` and the connection id (#480 P6b-1b-2b). For the Editor only,
    /// so in process only: not a [`ServerClient`] call and not a route, a
    /// shared terminal has no way to it (alarm design §3.1).
    pub async fn alarm_definitions(&self) -> Result<AlarmDefinitions, ServerError> {
        wire_result(alarm_relay::definitions(&self.shared).await)
    }

    /// Applies the definitions (`PUT`) with a person's session (#480
    /// P6b-4a): in process only, like the `GET` (alarm design §3.1). Sent
    /// once; the alarm server's refusal comes back as `alarm_rejected`
    /// with its status and body unchanged.
    pub async fn alarm_definitions_put(
        &self,
        request: &AlarmDefinitionsPut,
        token: &AlarmSessionToken,
    ) -> Result<AlarmDefinitionsApplied, ServerError> {
        let request = through_wire(request)?;
        wire_result(alarm_apply::put(&self.shared, token, &request).await)
    }

    /// The takeover to another Project, like [`Self::alarm_definitions_put`].
    pub async fn alarm_definitions_takeover(
        &self,
        request: &AlarmDefinitionsTakeover,
        token: &AlarmSessionToken,
    ) -> Result<AlarmDefinitionsApplied, ServerError> {
        let request = through_wire(request)?;
        wire_result(alarm_apply::takeover(&self.shared, token, &request).await)
    }

    /// The applied alarm translations (#607 L5b), for the Editor's
    /// comparison. In process only.
    pub fn alarm_translations(&self) -> Result<AlarmTranslations, ServerError> {
        alarm_texts::current(&self.shared)
    }

    /// The part of a translations apply that waits: asks the alarm server
    /// for the person's permission and the applied definitions. Nothing is
    /// stored; [`Self::alarm_translations_commit`] does that.
    pub async fn alarm_translations_check(
        &self,
        request: AlarmTranslationsApply,
        token: &AlarmSessionToken,
    ) -> Result<AlarmTranslationsChecked, ServerError> {
        alarm_texts::check(&self.shared, request, token).await
    }

    /// Stores checked translations without waiting for the network.
    /// `still_allowed` is asked last, right before the write and with the
    /// server's setting held: the host answers for its session there, under
    /// its own lock taken before this call.
    pub fn alarm_translations_commit(
        &self,
        checked: AlarmTranslationsChecked,
        still_allowed: impl FnOnce() -> Result<(), ServerError>,
    ) -> Result<AlarmTranslationsApplied, ServerError> {
        alarm_texts::commit(&self.shared, checked, still_allowed)
    }
}

/// The alarm subscription in process: every frame passes through its JSON
/// form, like over HTTP.
#[derive(Debug)]
pub struct InProcessAlarms {
    inner: MirrorSubscription,
}

impl AlarmEvents for InProcessAlarms {
    async fn next_event(&mut self) -> Result<Option<MirrorEvent>, ServerError> {
        match self.inner.next().await {
            Some(event) => through_wire(&event).map(Some),
            None => Ok(None),
        }
    }
}

/// The in-process [`ValueStream`].
pub struct InProcessValues {
    session: ValuesSession,
}

impl std::fmt::Debug for InProcessValues {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InProcessValues").finish_non_exhaustive()
    }
}

impl ValueStream for InProcessValues {
    async fn want(&mut self, tags: Vec<String>) -> Result<(), ServerError> {
        let ValuesRequest::Want { tags } = through_wire(&ValuesRequest::Want { tags })?;
        self.session.want(tags);
        Ok(())
    }

    async fn next_message(&mut self) -> Result<Option<ValuesMessage>, ServerError> {
        match self.session.next().await {
            Some(message) => through_wire(&message).map(Some),
            None => Ok(None),
        }
    }
}

/// The in-process [`EventStream`].
#[derive(Debug)]
pub struct InProcessEvents {
    inner: Subscription,
}

impl EventStream for InProcessEvents {
    async fn next_event(&mut self) -> Result<Option<ServerEvent>, ServerError> {
        match self.inner.next().await {
            Some(event) => through_wire(&event).map(Some),
            None => Ok(None),
        }
    }
}

fn wire_result<T: Serialize + DeserializeOwned>(
    result: Result<T, ServerError>,
) -> Result<T, ServerError> {
    wire_error(result).and_then(|value| through_wire(&value))
}

fn wire_error<T>(result: Result<T, ServerError>) -> Result<T, ServerError> {
    result.map_err(|error| match through_wire(&error.into_body()) {
        Ok(ErrorBody { error }) => error,
        Err(encoding) => encoding,
    })
}

fn through_wire<T: Serialize + DeserializeOwned>(value: &T) -> Result<T, ServerError> {
    serde_json::to_vec(value)
        .and_then(|bytes| serde_json::from_slice(&bytes))
        .map_err(|e| ServerError::new(ErrorCode::Internal, format!("wire encoding failed: {e}")))
}
