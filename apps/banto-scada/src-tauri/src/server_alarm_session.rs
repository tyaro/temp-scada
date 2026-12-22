//! The person's alarm server session of this terminal host (#480 P6b-3,
//! design `docs/design/runtime/alarm-server-connection.md` §3.3, §6).
//!
//! One session per host, shared by the Editor and the embedded Runtime.
//! The token lives only here, in memory: the webview gets the user name and
//! what the session may do ([`SessionView`]), never the token, and nothing
//! writes it to disk or a log (`AlarmSessionToken`'s `Debug` is redacted).
//! temp-scada's own login stays deferred: this is the alarm server's only.
//!
//! - Login, logout and ACK are sent once, never again; an ACK is never sent
//!   on the back of a login (the operator presses again).
//! - The session is dropped on `alarm_session_expired`, on
//!   `alarm_connection_changed`, when the alarm connection the mirror runs
//!   changes, and after 1 hour unused or 8 hours since the login (the alarm
//!   server's rules, so the screen does not show a lapsed login).
//! - The logout drops the token first, then sends once with a short wait.
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use scada_server::{
    AlarmAckAnswer, AlarmAckRequest, AlarmConnectionId, AlarmLogin, AlarmLoginRequest,
    AlarmLogoutRequest, AlarmPassword, AlarmSessionToken, ErrorCode, ServerError,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, Runtime, State, Webview};

use crate::server::ServerHost;

/// Told to the webview when the session appears, changes or goes.
pub const SESSION_EVENT: &str = "server_alarm_session";

/// The display lapses after this long unused (the alarm server's idle
/// limit).
pub const IDLE_LIMIT: Duration = Duration::from_secs(60 * 60);
/// … and this long after the login (the alarm server's session limit).
pub const SESSION_LIMIT: Duration = Duration::from_secs(8 * 60 * 60);
/// The logout's one wait.
const LOGOUT_WAIT: Duration = Duration::from_secs(3);

/// The session as the webview sees it: never the token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionView {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub viewer: bool,
    pub username: String,
    pub can_ack: bool,
    pub can_define: bool,
    pub connection_id: AlarmConnectionId,
    /// The login's number on this host (rises with every login, #548
    /// owner). An ACK carries the number of the session its screen showed;
    /// another number is `alarm_session_changed`, not sent.
    pub generation: u64,
}

/// The session held in memory. Not `Serialize`: the token never leaves.
#[derive(Debug)]
struct Session {
    /// Only SCADA ACK grants are tied to the terminal's live subscription.
    terminal_bound: bool,
    token: AlarmSessionToken,
    view: SessionView,
    logged_in: Instant,
    used: Instant,
}

impl Session {
    fn lapsed(&self, now: Instant) -> bool {
        now >= self.lapses_at()
    }

    fn lapses_at(&self) -> Instant {
        (self.used + IDLE_LIMIT).min(self.logged_in + SESSION_LIMIT)
    }
}

/// The one session of this host.
#[derive(Debug, Default)]
pub struct SessionHolder {
    session: Option<Session>,
    /// Rises at each login's start and at each logout: a login's answer is
    /// kept only while it is still the latest (a slow answer never
    /// overwrites a later logout or login, #548 owner).
    epoch: u64,
    login_terminal_bound: bool,
    /// The windows showing the session (handle → webview label). When the
    /// last one closes the session ends like a logout (§6.1 Q3, #548
    /// owner): the next person to open the list does not inherit it.
    viewers: BTreeMap<u64, String>,
    next_viewer: u64,
    /// The mirror's connection as last seen ([`Self::follow_connection`]):
    /// a login answered for another one is not kept (#548 owner).
    connection: Option<AlarmConnectionId>,
}

impl SessionHolder {
    /// Starts a login: its ticket, to give back to [`Self::set`].
    #[cfg(test)]
    pub fn begin_login(&mut self) -> u64 {
        self.begin_login_for(None)
    }

    fn begin_login_for(&mut self, need: Option<Need>) -> u64 {
        self.epoch += 1;
        self.login_terminal_bound = matches!(need, Some(Need::Scada | Need::Viewer));
        self.epoch
    }

    // A reconnect can retain the same alarm connection id. The server has
    // already forgotten both the personal and the registered viewer grants.
    fn terminal_link_changed(&mut self) -> bool {
        if self.login_terminal_bound {
            self.epoch += 1;
            self.login_terminal_bound = false;
        }
        if self.session.as_ref().is_some_and(|s| s.terminal_bound) {
            self.session = None;
            return true;
        }
        false
    }

    /// Refuses a login typed for `connection_id` once the mirror follows
    /// another connection: the password then goes nowhere (#548 Codex). An
    /// unseen connection is left to the server, which checks the id too.
    pub fn login_connection(&self, connection_id: AlarmConnectionId) -> Result<(), ServerError> {
        match self.connection {
            Some(current) if current != connection_id => Err(ServerError::new(
                ErrorCode::AlarmConnectionChanged,
                "the alarm server connection changed since the login dialog opened; nothing was sent",
            )),
            _ => Ok(()),
        }
    }

    /// Keeps the login of `ticket` (replacing any older one, which is
    /// returned to be logged out). A login or logout started after it wins:
    /// the login is handed back, unkept, to be logged out.
    pub fn set(
        &mut self,
        ticket: u64,
        login: AlarmLogin,
        now: Instant,
    ) -> Result<Option<(AlarmSessionToken, AlarmConnectionId)>, AlarmLogin> {
        if ticket != self.epoch
            || self
                .connection
                .is_some_and(|current| current != login.connection_id)
        {
            return Err(login);
        }
        let old = self.remove();
        self.session = Some(Session {
            terminal_bound: self.login_terminal_bound,
            token: login.token,
            view: SessionView {
                viewer: false,
                username: login.username,
                can_ack: login.can_ack,
                can_define: login.can_define,
                connection_id: login.connection_id,
                generation: ticket,
            },
            logged_in: now,
            used: now,
        });
        Ok(old)
    }

    /// The session's view; none for a lapsed one, which stays to be taken
    /// out by [`Self::take_lapsed`] (the one path that tells every window
    /// and logs it out, #548 owner).
    pub fn view(&self, now: Instant) -> Option<SessionView> {
        self.session
            .as_ref()
            .filter(|s| !s.lapsed(now))
            .map(|s| s.view.clone())
    }

    /// The token to send under `connection_id` for the session the screen
    /// showed (`generation`), marking the session used. None without a
    /// (live) session (a lapsed one is left for [`Self::take_lapsed`]);
    /// another session than the screen's is refused as
    /// `alarm_session_changed` and kept; a session of another connection is
    /// dropped and refused as `alarm_connection_changed`.
    pub fn for_use(
        &mut self,
        connection_id: AlarmConnectionId,
        generation: u64,
        now: Instant,
    ) -> Result<AlarmSessionToken, ServerError> {
        let session = self
            .session
            .as_mut()
            .filter(|s| !s.lapsed(now))
            .ok_or_else(no_session)?;
        if session.view.generation != generation {
            return Err(ServerError::new(
                ErrorCode::AlarmSessionChanged,
                "another login or a logout came since the screen read the session",
            ));
        }
        if session.view.connection_id != connection_id {
            self.session = None;
            return Err(ServerError::new(
                ErrorCode::AlarmConnectionChanged,
                "the alarm server connection changed since the login; log in again",
            ));
        }
        session.used = now;
        Ok(session.token.clone())
    }

    /// [`Self::for_use`] for applying the alarm definitions (#480
    /// P6b-4a): the session the screen showed must also have
    /// `alarm.define`; without it nothing is sent
    /// (`alarm_permission_denied`) and the session stays.
    pub fn for_define(
        &mut self,
        connection_id: AlarmConnectionId,
        generation: u64,
        now: Instant,
    ) -> Result<AlarmSessionToken, ServerError> {
        let shown = self
            .view(now)
            .filter(|v| v.generation == generation && v.connection_id == connection_id);
        if shown.is_some_and(|v| !v.can_define) {
            return Err(ServerError::new(
                ErrorCode::AlarmPermissionDenied,
                "this user may not apply the alarm definitions (alarm.define); nothing was sent",
            ));
        }
        self.for_use(connection_id, generation, now)
    }

    /// Asked right before a write [`Self::for_define`] allowed earlier
    /// (#607 L5b): the session is still that one, alive and allowed. Does
    /// not count as another use.
    pub fn still_defines(
        &self,
        connection_id: AlarmConnectionId,
        generation: u64,
        token: &AlarmSessionToken,
        now: Instant,
    ) -> Result<(), ServerError> {
        let session = self
            .session
            .as_ref()
            .filter(|s| !s.lapsed(now))
            .ok_or_else(no_session)?;
        if session.view.generation != generation
            || session.view.connection_id != connection_id
            || !session.view.can_define
            || &session.token != token
        {
            return Err(ServerError::new(
                ErrorCode::AlarmSessionChanged,
                "another login or a logout came before the write; nothing was stored",
            ));
        }
        Ok(())
    }

    /// Drops the session if it is still the one of `token` (a late answer
    /// of an older session leaves a newer login alone). `true` when
    /// dropped.
    pub fn drop_if(&mut self, token: &AlarmSessionToken) -> bool {
        if self.session.as_ref().is_some_and(|s| &s.token == token) {
            self.session = None;
            return true;
        }
        false
    }

    /// Drops a session of another connection than `current`. `true` when
    /// dropped.
    pub fn follow_connection(&mut self, current: Option<AlarmConnectionId>) -> bool {
        if current != self.connection {
            // A login waiting for its answer is of the old connection.
            self.epoch += 1;
            self.connection = current;
        }
        if self
            .session
            .as_ref()
            .is_some_and(|s| Some(s.view.connection_id) != current)
        {
            self.session = None;
            return true;
        }
        false
    }

    /// A window of `label` starts showing the session: its handle.
    pub fn watch(&mut self, label: &str) -> u64 {
        self.next_viewer += 1;
        self.viewers.insert(self.next_viewer, label.to_owned());
        self.next_viewer
    }

    /// The window of `handle` stops showing it. When it was the last one,
    /// the session is taken out like a logout (a login on its way is not
    /// kept either) and returned to be logged out.
    pub fn unwatch(&mut self, handle: u64) -> Option<(AlarmSessionToken, AlarmConnectionId)> {
        if self.viewers.remove(&handle).is_some() && self.viewers.is_empty() {
            return self.take();
        }
        None
    }

    /// The page of `label` went (closed or loaded again) without saying
    /// so: its windows stop showing the session, as [`Self::unwatch`].
    pub fn forget_page(&mut self, label: &str) -> Option<(AlarmSessionToken, AlarmConnectionId)> {
        let before = self.viewers.len();
        self.viewers.retain(|_, l| l != label);
        if self.viewers.len() < before && self.viewers.is_empty() {
            return self.take();
        }
        None
    }

    /// Takes the session out (the logout): a login still on its way is
    /// not kept either.
    pub fn take(&mut self) -> Option<(AlarmSessionToken, AlarmConnectionId)> {
        self.epoch += 1;
        self.remove()
    }

    fn remove(&mut self) -> Option<(AlarmSessionToken, AlarmConnectionId)> {
        self.session.take().map(|s| (s.token, s.view.connection_id))
    }

    /// When the session lapses (none without one).
    pub fn lapses_at(&self) -> Option<Instant> {
        self.session.as_ref().map(Session::lapses_at)
    }

    /// Takes a lapsed session out (to tell the screen and log it out once).
    pub fn take_lapsed(&mut self, now: Instant) -> Option<(AlarmSessionToken, AlarmConnectionId)> {
        if self.session.as_ref().is_some_and(|s| s.lapsed(now)) {
            self.remove()
        } else {
            None
        }
    }
}

pub(crate) fn no_session() -> ServerError {
    ServerError::new(
        ErrorCode::AlarmSessionExpired,
        "no one is logged in to the alarm server on this terminal",
    )
}

/// The host's session, managed by Tauri.
#[derive(Debug, Default)]
pub struct ServerAlarmSessionState(Mutex<SessionHolder>);

impl ServerAlarmSessionState {
    pub(crate) fn lock(&self) -> MutexGuard<'_, SessionHolder> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Drops a session of another connection than the mirror's (called by
    /// the feed on each state). `true` when dropped.
    pub fn follow_connection(&self, current: Option<AlarmConnectionId>) -> bool {
        self.lock().follow_connection(current)
    }

    /// Takes the session out, for the logout at exit.
    pub fn take(&self) -> Option<(AlarmSessionToken, AlarmConnectionId)> {
        self.lock().take()
    }
}

/// How often the expiry watch looks at least (a new login moves the
/// deadline; the watch does not need to be woken for it).
const EXPIRY_LOOK: Duration = Duration::from_secs(30);

/// Watches the session's lifetime: when it lapses (an hour unused, eight
/// hours after the login) the screen is told at once, even with no other
/// session operation (#548 Codex), and the token is logged out once.
pub fn start_expiry_watch<R: Runtime>(app: AppHandle<R>) {
    tauri::async_runtime::spawn(async move {
        loop {
            let wait = {
                let session = app.state::<ServerAlarmSessionState>();
                let at = session.lock().lapses_at();
                at.map_or(EXPIRY_LOOK, |at| {
                    at.saturating_duration_since(Instant::now())
                        .min(EXPIRY_LOOK)
                })
            };
            tokio::time::sleep(wait).await;
            end_lapsed(&app, &app.state::<ServerAlarmSessionState>());
        }
    });
}

/// The one path that ends a lapsed session, whoever finds it first (the
/// watch, a read, an ACK): takes it out, tells every window and logs it
/// out once (#548 owner). `true` when it ended one.
pub(crate) fn end_lapsed<R: Runtime>(
    app: &AppHandle<R>,
    session: &ServerAlarmSessionState,
) -> bool {
    let lapsed = session.lock().take_lapsed(Instant::now());
    let Some(taken) = lapsed else {
        return false;
    };
    end_taken(app, taken);
    true
}

/// Tells every window the session went and logs it out once, in the
/// background (the lapse, the last window closed).
fn end_taken<R: Runtime>(app: &AppHandle<R>, (token, id): (AlarmSessionToken, AlarmConnectionId)) {
    let _ = app.emit(SESSION_EVENT, None::<SessionView>);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        send_logout(&app.state::<ServerHost>(), token, id).await;
    });
}

/// What the login needs the user to be allowed to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Need {
    Ack,
    Scada,
    Viewer,
    Define,
}

/// Sends one logout of `token`, waiting at most [`LOGOUT_WAIT`]; the
/// answer does not matter (the alarm server ends an idle session itself).
pub async fn send_logout(server: &ServerHost, token: AlarmSessionToken, id: AlarmConnectionId) {
    let Ok(client) = server.client().await else {
        return;
    };
    let request = AlarmLogoutRequest { connection_id: id };
    let _ = tokio::time::timeout(LOGOUT_WAIT, client.alarm_logout(&request, &token)).await;
}

pub(crate) fn terminal_link_changed<R: Runtime>(app: &AppHandle<R>) {
    if let Some(session) = app.try_state::<ServerAlarmSessionState>() {
        let cleared = session.lock().terminal_link_changed();
        if cleared {
            changed(app, &session);
        }
    }
}

pub(crate) fn changed<R: Runtime>(app: &AppHandle<R>, session: &ServerAlarmSessionState) {
    if end_lapsed(app, session) {
        return;
    }
    let view = session.lock().view(Instant::now());
    let _ = app.emit(SESSION_EVENT, view);
}

/// Logs in to the alarm server through the server. Without the
/// permission `need` names, the new session is logged out at once and the
/// login is `alarm_permission_denied`. Never sends an ACK.
#[tauri::command]
pub async fn server_alarm_login<R: Runtime>(
    app: AppHandle<R>,
    server: State<'_, ServerHost>,
    session: State<'_, ServerAlarmSessionState>,
    connection_id: AlarmConnectionId,
    username: String,
    password: String,
    need: Option<Need>,
) -> Result<SessionView, ServerError> {
    let request = AlarmLoginRequest {
        connection_id,
        username,
        password: AlarmPassword::new(password),
    };
    // The ticket: a logout or another login started while this one waits
    // wins over it (#548 owner).
    let ticket = {
        let mut holder = session.lock();
        holder.login_connection(connection_id)?;
        holder.begin_login_for(need)
    };
    let client = server.client().await?;
    let login = match need {
        Some(Need::Scada | Need::Viewer) => {
            let scada_server::TerminalClient::Shared(registered) = client else {
                return Err(ServerError::new(
                    ErrorCode::UnknownTerminal,
                    "ACK requires a registered terminal",
                ));
            };
            let viewer = need == Some(Need::Viewer);
            if viewer != (request.username.is_empty() && request.password == AlarmPassword::new(""))
            {
                return Err(ServerError::new(
                    ErrorCode::InvalidRequest,
                    "invalid SCADA login",
                ));
            }
            registered.scada_ack_login(&request).await?
        }
        _ => client.alarm_login(&request).await?,
    };
    drop(request);
    let allowed = match need {
        Some(Need::Ack | Need::Scada | Need::Viewer) => login.can_ack,
        Some(Need::Define) => login.can_define,
        None => true,
    };
    if !allowed {
        send_logout(&server, login.token, login.connection_id).await;
        return Err(ServerError::new(
            ErrorCode::AlarmPermissionDenied,
            "this user lacks the permission; logged out again",
        ));
    }
    let kept = {
        let mut holder = session.lock();
        let now = Instant::now();
        holder.set(ticket, login, now).map(|old| {
            if let Some(kept) = holder.session.as_mut() {
                kept.view.viewer = need == Some(Need::Viewer);
            }
            (old, holder.view(now))
        })
    };
    let (old, view) = match kept {
        Ok(kept) => kept,
        Err(late) => {
            send_logout(&server, late.token, late.connection_id).await;
            return Err(ServerError::new(
                ErrorCode::AlarmSessionChanged,
                "a later login or logout came first; this login was logged out again",
            ));
        }
    };
    if let Some((token, id)) = old {
        send_logout(&server, token, id).await;
    }
    changed(&app, &session);
    // While the old one was logged out, another window may have logged out
    // or in, or the connection changed: answer only while this login is
    // still the current one (#548 owner).
    let current = session.lock().view(Instant::now());
    match (view, current) {
        (Some(view), Some(current)) if current.generation == view.generation => Ok(view),
        _ => Err(ServerError::new(
            ErrorCode::AlarmSessionChanged,
            "a later login or logout came while this login was answered",
        )),
    }
}

/// Drops the session, then sends one logout with a short wait. Succeeds
/// whatever the alarm server answers.
#[tauri::command]
pub async fn server_alarm_logout<R: Runtime>(
    app: AppHandle<R>,
    server: State<'_, ServerHost>,
    session: State<'_, ServerAlarmSessionState>,
) -> Result<(), ServerError> {
    let taken = session.lock().take();
    changed(&app, &session);
    if let Some((token, id)) = taken {
        send_logout(&server, token, id).await;
    }
    Ok(())
}

/// The session's view, or none. A lapsed session found here is ended on the
/// shared path (every window told, logged out once).
#[tauri::command]
pub fn server_alarm_session<R: Runtime>(
    app: AppHandle<R>,
    session: State<'_, ServerAlarmSessionState>,
) -> Option<SessionView> {
    end_lapsed(&app, &session);
    session.lock().view(Instant::now())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DesktopActor {
    Viewer,
    Account(u64),
}
/// One ACK of the occurrences shown, under the snapshot's connection, with
/// the session the screen showed (`generation`; another one is
/// `alarm_session_changed`, not sent). Sent once. `alarm_session_expired` and
/// `alarm_connection_changed` drop the session.
#[tauri::command]
pub async fn server_alarm_ack<R: Runtime>(
    app: AppHandle<R>,
    server: State<'_, ServerHost>,
    session: State<'_, ServerAlarmSessionState>,
    request: AlarmAckRequest,
    generation: Option<u64>,
    desktop_actor: Option<DesktopActor>,
    auth: State<'_, crate::auth::AuthState>,
) -> Result<AlarmAckAnswer, ServerError> {
    if end_lapsed(&app, &session) {
        return Err(no_session());
    }
    if let Some(actor) = desktop_actor {
        let client = server.client().await?;
        {
            let holder = session.lock();
            holder.login_connection(request.connection_id)?;
            if generation.is_some() || holder.session.is_some() {
                return Err(no_session());
            }
        }
        let expected = match actor {
            DesktopActor::Viewer => None,
            DesktopActor::Account(seq) => Some(seq),
        };
        return auth
            .get()
            .map_err(|_| no_session())?
            .desktop_ack(client, request, expected)
            .await;
    }
    let generation = generation.ok_or_else(no_session)?;
    let token = session
        .lock()
        .for_use(request.connection_id, generation, Instant::now());
    let token = match token {
        Ok(token) => token,
        Err(error) => {
            changed(&app, &session);
            return Err(error);
        }
    };
    let answer = server.client().await?.alarm_ack(&request, &token).await;
    if let Err(error) = &answer {
        if matches!(
            error.code,
            ErrorCode::AlarmSessionExpired | ErrorCode::AlarmConnectionChanged
        ) && session.lock().drop_if(&token)
        {
            changed(&app, &session);
        }
    }
    answer
}

/// A window starts showing the session (the alarm list opened in the
/// Editor or the Runtime): its handle, to give back on closing.
#[tauri::command]
pub fn server_alarm_session_watch<R: Runtime>(
    webview: Webview<R>,
    session: State<'_, ServerAlarmSessionState>,
) -> u64 {
    session.lock().watch(webview.label())
}

/// The window of `handle` stops showing the session. The last one to close
/// logs it out once (§6.1 Q3, #548 owner).
#[tauri::command]
pub fn server_alarm_session_unwatch<R: Runtime>(
    app: AppHandle<R>,
    session: State<'_, ServerAlarmSessionState>,
    handle: u64,
) {
    let taken = session.lock().unwatch(handle);
    if let Some(taken) = taken {
        end_taken(&app, taken);
    }
}

/// The page of `label` closed or loaded again: as if its windows closed.
pub fn forget_page<R: Runtime>(app: &AppHandle<R>, label: &str) {
    let session = app.state::<ServerAlarmSessionState>();
    let taken = session.lock().forget_page(label);
    if let Some(taken) = taken {
        end_taken(app, taken);
    }
}

/// The logout at the app's exit (§6.1, Q3): once, short.
pub async fn logout_on_exit<R: Runtime>(app: &AppHandle<R>) {
    let taken = app.state::<ServerAlarmSessionState>().take();
    if let Some((token, id)) = taken {
        send_logout(&app.state::<ServerHost>(), token, id).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "session_token_secret_77";

    fn id(n: u128) -> AlarmConnectionId {
        serde_json::from_value(serde_json::json!(uuid_of(n))).expect("id")
    }

    fn uuid_of(n: u128) -> String {
        format!("0190a0b0-0000-7000-8000-{n:012x}")
    }

    fn login(connection: AlarmConnectionId, token: &str) -> AlarmLogin {
        AlarmLogin {
            connection_id: connection,
            token: AlarmSessionToken::new(token).unwrap(),
            username: "op".into(),
            can_ack: true,
            can_define: false,
        }
    }

    /// A login kept as the latest one.
    fn keep(
        holder: &mut SessionHolder,
        login: AlarmLogin,
        now: Instant,
    ) -> Option<(AlarmSessionToken, AlarmConnectionId)> {
        let ticket = holder.begin_login();
        holder.set(ticket, login, now).expect("the latest login")
    }

    #[test]
    fn link_loss_forgets_only_terminal_grants_and_refuses_late_answers() {
        let now = Instant::now();
        for need in [Need::Scada, Need::Viewer] {
            let mut holder = SessionHolder::default();
            let ticket = holder.begin_login_for(Some(need));
            holder.set(ticket, login(id(1), TOKEN), now).unwrap();
            let late = holder.begin_login_for(Some(need));
            assert!(holder.terminal_link_changed());
            assert!(holder.view(now).is_none());
            assert!(holder.set(late, login(id(1), TOKEN), now).is_err());
            let define = holder.begin_login_for(Some(Need::Define));
            assert!(!holder.terminal_link_changed());
            holder.set(define, login(id(1), TOKEN), now).unwrap();
            assert!(!holder.terminal_link_changed());
            assert!(holder.view(now).is_some());
        }
    }

    #[test]
    fn an_ack_of_another_session_than_the_screen_showed_is_not_sent() {
        let mut holder = SessionHolder::default();
        let now = Instant::now();
        keep(&mut holder, login(id(1), TOKEN), now);
        let shown = holder.view(now).expect("A").generation;
        // B logs in on another window; the screen still shows A.
        keep(&mut holder, login(id(1), "token_of_b"), now);
        let now_b = holder.view(now).expect("B").generation;
        assert!(now_b > shown, "the number rises with each login");
        let error = holder.for_use(id(1), shown, now).expect_err("A's press");
        assert_eq!(error.code, ErrorCode::AlarmSessionChanged);
        assert!(holder.view(now).is_some(), "B's session stays");
        let token = holder.for_use(id(1), now_b, now).expect("B's press");
        assert_eq!(token, AlarmSessionToken::new("token_of_b").unwrap());
    }

    #[test]
    fn a_slow_login_never_overwrites_a_later_logout_or_login() {
        let mut holder = SessionHolder::default();
        let now = Instant::now();
        // A starts, the person logs out meanwhile: A's answer is not kept.
        let a = holder.begin_login();
        holder.take();
        let late = holder.set(a, login(id(1), TOKEN), now).expect_err("late");
        assert_eq!(late.token, AlarmSessionToken::new(TOKEN).unwrap());
        assert!(holder.view(now).is_none());

        // A starts, B starts and is kept: A's late answer leaves B alone.
        let a = holder.begin_login();
        let b = holder.begin_login();
        holder.set(b, login(id(1), "token_of_b"), now).expect("B");
        holder
            .set(a, login(id(1), TOKEN), now)
            .expect_err("A is late");
        assert_eq!(holder.view(now).expect("B").generation, b);
    }

    #[test]
    fn a_login_answered_for_an_old_connection_is_not_kept() {
        // #548 owner: the connection changed while the login waited upstream.
        let mut holder = SessionHolder::default();
        let now = Instant::now();
        holder.follow_connection(Some(id(1)));
        let a = holder.begin_login();
        holder.follow_connection(Some(id(2)));
        holder
            .set(a, login(id(1), TOKEN), now)
            .expect_err("of the old connection");
        assert!(holder.view(now).is_none());
        // A login of the current connection is kept.
        let b = holder.begin_login();
        holder.set(b, login(id(2), TOKEN), now).expect("current");
        assert_eq!(holder.view(now).expect("kept").generation, b);
    }

    #[test]
    fn a_login_for_another_connection_than_the_mirrors_is_refused() {
        // #548 Codex: the dialog opened under connection 1, then the
        // Editor switched the alarm server.
        let mut holder = SessionHolder::default();
        holder
            .login_connection(id(1))
            .expect("no connection seen yet");
        holder.follow_connection(Some(id(1)));
        holder.login_connection(id(1)).expect("the current one");
        holder.follow_connection(Some(id(2)));
        let error = holder.login_connection(id(1)).expect_err("old");
        assert_eq!(error.code, ErrorCode::AlarmConnectionChanged);
        holder.login_connection(id(2)).expect("the new one");
    }

    #[test]
    fn the_view_and_the_debug_never_carry_the_token() {
        let mut holder = SessionHolder::default();
        let now = Instant::now();
        keep(&mut holder, login(id(1), TOKEN), now);
        let view = holder.view(now).expect("session");
        assert_eq!(view.username, "op");
        assert!(view.can_ack && !view.can_define);
        let json = serde_json::to_string(&view).unwrap();
        assert!(!json.contains(TOKEN), "{json}");
        assert!(!format!("{holder:?}").contains(TOKEN));
        let state = ServerAlarmSessionState::default();
        *state.lock() = holder;
        assert!(!format!("{state:?}").contains(TOKEN));
    }

    #[test]
    fn use_marks_it_used_and_another_connection_drops_it() {
        let mut holder = SessionHolder::default();
        let now = Instant::now();
        keep(&mut holder, login(id(1), TOKEN), now);
        let token = holder.for_use(id(1), holder.epoch, now).expect("token");
        assert_eq!(token, AlarmSessionToken::new(TOKEN).unwrap());

        let error = holder
            .for_use(id(2), holder.epoch, now)
            .expect_err("other connection");
        assert_eq!(error.code, ErrorCode::AlarmConnectionChanged);
        assert!(holder.view(now).is_none(), "dropped");
        let error = holder.for_use(id(1), holder.epoch, now).expect_err("none");
        assert_eq!(error.code, ErrorCode::AlarmSessionExpired);
    }

    #[test]
    fn a_change_of_the_mirror_connection_drops_it() {
        let mut holder = SessionHolder::default();
        let now = Instant::now();
        keep(&mut holder, login(id(1), TOKEN), now);
        assert!(!holder.follow_connection(Some(id(1))));
        assert!(holder.view(now).is_some());
        assert!(holder.follow_connection(Some(id(2))));
        assert!(holder.view(now).is_none());

        keep(&mut holder, login(id(2), TOKEN), now);
        assert!(holder.follow_connection(None), "the setting was removed");
    }

    #[test]
    fn an_expiry_drops_only_the_session_it_was_sent_with() {
        let mut holder = SessionHolder::default();
        let now = Instant::now();
        keep(&mut holder, login(id(1), TOKEN), now);
        let old = holder.for_use(id(1), holder.epoch, now).unwrap();
        // A new login meanwhile: the old one is handed back for its logout.
        let replaced = keep(&mut holder, login(id(1), "newer_token"), now);
        assert_eq!(replaced.map(|(t, _)| t), Some(old.clone()));
        assert!(!holder.drop_if(&old), "a late 401 of the old token");
        assert!(holder.view(now).is_some());
        let newer = holder.for_use(id(1), holder.epoch, now).unwrap();
        assert!(holder.drop_if(&newer));
        assert!(holder.view(now).is_none());
    }

    #[test]
    fn it_lapses_an_hour_unused_or_eight_hours_after_the_login() {
        let mut holder = SessionHolder::default();
        let start = Instant::now();
        keep(&mut holder, login(id(1), TOKEN), start);
        let almost = start + IDLE_LIMIT - Duration::from_secs(1);
        holder.for_use(id(1), holder.epoch, almost).expect("still");
        assert!(holder.view(almost + IDLE_LIMIT / 2).is_some(), "used again");
        assert!(holder.view(almost + IDLE_LIMIT).is_none(), "idle");

        keep(&mut holder, login(id(1), TOKEN), start);
        let mut now = start;
        while now < start + SESSION_LIMIT - IDLE_LIMIT {
            now += IDLE_LIMIT / 2;
            holder.for_use(id(1), holder.epoch, now).expect("in use");
        }
        assert!(holder.view(start + SESSION_LIMIT).is_none(), "8 hours");
    }

    #[test]
    fn a_lapsed_session_is_taken_out_for_the_watch() {
        let mut holder = SessionHolder::default();
        let start = Instant::now();
        keep(&mut holder, login(id(1), TOKEN), start);
        assert_eq!(holder.lapses_at(), Some(start + IDLE_LIMIT));
        assert!(holder
            .take_lapsed(start + IDLE_LIMIT - Duration::from_secs(1))
            .is_none());
        let (token, connection) = holder.take_lapsed(start + IDLE_LIMIT).expect("lapsed");
        assert_eq!(connection, id(1));
        assert!(!format!("{token:?}").contains(TOKEN));
        assert!(holder.view(start + IDLE_LIMIT).is_none());
        assert_eq!(holder.lapses_at(), None);
    }

    #[test]
    fn a_lapsed_session_read_first_is_still_ended_once() {
        // A read (or an ACK) before the watch must not drop it silently: the
        // one `take_lapsed` (tell every window, log out) still finds it once.
        let mut holder = SessionHolder::default();
        let start = Instant::now();
        keep(&mut holder, login(id(1), TOKEN), start);
        let lapsed = start + IDLE_LIMIT;
        assert!(holder.view(lapsed).is_none(), "the read shows none");
        let error = holder
            .for_use(id(1), holder.epoch, lapsed)
            .expect_err("lapsed");
        assert_eq!(error.code, ErrorCode::AlarmSessionExpired);
        assert!(holder.take_lapsed(lapsed).is_some(), "one notify + logout");
        assert!(holder.take_lapsed(lapsed).is_none(), "never twice");
        assert!(holder.view(lapsed).is_none());
    }

    #[test]
    fn the_last_window_to_close_logs_it_out_once() {
        let mut holder = SessionHolder::default();
        let now = Instant::now();
        let editor = holder.watch("editor");
        let runtime = holder.watch("runtime");
        keep(&mut holder, login(id(1), TOKEN), now);
        assert!(
            holder.unwatch(editor).is_none(),
            "the Runtime still shows it"
        );
        assert!(holder.view(now).is_some());
        let (token, connection) = holder.unwatch(runtime).expect("the last");
        assert_eq!(token, AlarmSessionToken::new(TOKEN).unwrap());
        assert_eq!(connection, id(1));
        assert!(holder.view(now).is_none(), "the next person sees no login");
        assert!(holder.unwatch(runtime).is_none(), "never twice");

        // A page that went without saying so counts as closed.
        let list = holder.watch("runtime");
        holder.watch("runtime");
        keep(&mut holder, login(id(1), TOKEN), now);
        assert!(holder.forget_page("editor").is_none(), "not its page");
        assert!(holder.forget_page("runtime").is_some());
        assert!(holder.unwatch(list).is_none());

        // A login still on its way when the last window closed is not kept.
        let only = holder.watch("runtime");
        let ticket = holder.begin_login();
        assert!(holder.unwatch(only).is_none(), "nothing to log out yet");
        holder
            .set(ticket, login(id(1), TOKEN), now)
            .expect_err("logged out again by the caller");
        assert!(holder.view(now).is_none());
    }

    fn offline_app() -> tauri::App<tauri::test::MockRuntime> {
        let app = tauri::test::mock_builder()
            .manage(ServerAlarmSessionState::default())
            .manage(ServerHost::launch_with(
                Err("offline test"),
                std::sync::Arc::new(scada_server::MemoryKeyStore::default()),
                0,
            ))
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        assert!(tauri::async_runtime::block_on(app.state::<ServerHost>().client()).is_err());
        app
    }

    #[test]
    fn last_page_lost_offline_clears_the_session_before_reporting_logout() {
        use tauri::Listener;
        let app = offline_app();
        let handle = app.handle();
        let session = app.state::<ServerAlarmSessionState>();
        let now = Instant::now();
        let list = session.lock().watch("runtime");
        session.lock().watch("runtime");
        session.lock().watch("editor");
        let generation = session.lock().begin_login_for(Some(Need::Scada));
        session
            .lock()
            .set(generation, login(id(1), TOKEN), now)
            .unwrap();
        let late = session.lock().begin_login_for(Some(Need::Scada));

        let (tx, rx) = std::sync::mpsc::channel();
        let state = handle.clone();
        let event = handle.listen(SESSION_EVENT, move |e| {
            let empty = state
                .state::<ServerAlarmSessionState>()
                .lock()
                .view(Instant::now())
                .is_none();
            tx.send((empty, e.payload().to_owned())).unwrap();
        });
        forget_page(handle, "editor");
        assert!(session.lock().view(now).is_some());
        assert!(rx.try_recv().is_err());
        forget_page(handle, "runtime");
        assert_eq!(rx.try_recv().unwrap(), (true, "null".to_owned()));
        assert_eq!(
            session
                .lock()
                .for_use(id(1), generation, now)
                .unwrap_err()
                .code,
            ErrorCode::AlarmSessionExpired
        );

        // A reloaded page has the same label. Neither an old cleanup nor
        // a delayed login response may affect the replacement session.
        let fresh = session.lock().watch("runtime");
        assert!(session.lock().set(late, login(id(1), TOKEN), now).is_err());
        assert!(session.lock().view(now).is_none());
        keep(
            &mut session.lock(),
            login(id(1), "replacement_token_88"),
            now,
        );
        server_alarm_session_unwatch(handle.clone(), app.state(), list);
        assert!(session.lock().view(now).is_some());
        assert!(rx.try_recv().is_err());
        server_alarm_session_unwatch(handle.clone(), app.state(), fresh);
        forget_page(handle, "runtime");
        tauri::async_runtime::block_on(logout_on_exit(handle));
        assert_eq!(rx.try_recv().unwrap(), (true, "null".to_owned()));
        assert!(rx.try_recv().is_err());
        handle.unlisten(event);
        assert!(session.take().is_none());
    }

    #[test]
    fn exit_without_page_cleanup_discards_the_token_and_pending_login_offline() {
        let app = offline_app();
        let session = app.state::<ServerAlarmSessionState>();
        let now = Instant::now();
        session.lock().watch("runtime");
        keep(&mut session.lock(), login(id(1), TOKEN), now);
        let late = session.lock().begin_login_for(Some(Need::Scada));
        tauri::async_runtime::block_on(logout_on_exit(app.handle()));
        assert!(session.lock().view(now).is_none());
        assert!(session.lock().set(late, login(id(1), TOKEN), now).is_err());
        assert!(session.take().is_none());
    }

    #[test]
    fn the_logout_takes_the_token_out_whatever_follows() {
        let mut holder = SessionHolder::default();
        let now = Instant::now();
        keep(&mut holder, login(id(1), TOKEN), now);
        let (token, connection) = holder.take().expect("taken");
        assert_eq!(connection, id(1));
        assert_eq!(token, AlarmSessionToken::new(TOKEN).unwrap());
        assert!(holder.view(now).is_none());
        assert!(holder.take().is_none());
    }
}
