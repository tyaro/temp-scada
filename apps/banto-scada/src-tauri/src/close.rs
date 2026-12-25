//! The confirmation before the window closes (product-owner design §6.1,
//! the confirmation dialog). On `CloseRequested` the host first asks, on a
//! terminal that serves other terminals over the LAN, whether to keep
//! serving from the tray (S9b-4b3, scada-server core design §3-12), then
//! reads [`close_check`](recording_control::close_check):
//!
//! - serving on the LAN (the embedded core's LAN listener is bound): the
//!   close is held and the webview is asked (`{"id", "kind":
//!   "lan_serving"}`). It answers `shown`, then `tray` (the window hides,
//!   the process and the server keep running, a tray icon brings it back),
//!   `exit` (the steps below follow, as for a terminal that does not serve)
//!   or `cancel`. A webview that does not answer `shown` within
//!   [`SHOWN_LIMIT`] is taken as unresponsive and the window goes to the
//!   tray: the other terminals are never cut off without a question. A LAN
//!   setting that is enabled but not bound serves nobody and asks nothing;
//! - the Editor, whose changes only the webview knows: every close is held
//!   and the webview is asked (`{"id", "kind": "unsaved"}`). It looks at its
//!   state then, and answers `saved` when nothing would be lost (the steps
//!   below follow), otherwise `shown`, then `discard` (the steps below
//!   follow) or `cancel`. Unanswered within [`SHOWN_LIMIT`], the window
//!   stays; the next close goes on, unless the webview has spoken again;
//! - nothing unsettled: the window closes, and the exit (§6) follows;
//! - a Candidate: the close is held and the webview is asked
//!   ([`CLOSE_EVENT`], `{"id", "kind": "candidate"}`). It answers with
//!   `app_close_reply`: `shown` at once, then `discard` (the exit discards
//!   the Candidate) or `cancel` (nothing happens). A webview that does not
//!   answer `shown` within [`SHOWN_LIMIT`] is taken as unresponsive and the
//!   exit proceeds without the confirmation;
//! - accepted work still running: the close is held, the webview is told
//!   (`{"id", "kind": "waiting"}`) and the exit starts at once. It waits for
//!   the work within its own limit.
//!
//! Once the exit has started, further close requests are held: the exit
//! ends the process itself.
//!
//! The tray icon is made the first time the window goes to the tray and
//! is never removed after: it is shown while the window is hidden and
//! hidden once the window is seen shown again (the tray's 開く or a click
//! on the icon, a second launch), so its menu handler is registered once
//! and a terminal that serves only on loopback never has one. Showing,
//! hiding and the icon change together on the main thread; a window that
//! fails to show keeps the icon, and one that cannot go to the tray stays
//! shown (`tray` then fails with the reason). The tray's 終了 shows the
//! window and, once shown, runs the steps after the LAN question (it was
//! answered by choosing the tray).
use crate::app_mode::AppMode;
use crate::auth::AuthState;
use crate::server::ServerHost;
use scada_host::recording_control;
use scada_host::recording_gate::CloseCheck;
use serde::Serialize;
use std::sync::Mutex;
use std::time::Duration;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, EventTarget, Manager, Runtime, State, Window};

/// The event that asks the webview, or tells it the exit waits.
pub const CLOSE_EVENT: &str = "scada:close";

/// How long the webview has to show a confirmation before the host
/// proceeds without it.
pub const SHOWN_LIMIT: Duration = Duration::from_secs(3);

/// The tray icon of a window kept serving on the LAN.
pub const TRAY_ID: &str = "scada-lan-serving";

/// The tray menu's items. The menu handler hears every menu of the app.
const MENU_OPEN: &str = "scada-tray-open";
const MENU_EXIT: &str = "scada-tray-exit";

/// The confirmation state of the app.
#[derive(Default)]
pub struct CloseGuard(Mutex<Guard>);

#[derive(Default)]
struct Guard {
    next: u64,
    /// The confirmation asked and not answered yet, and whether the webview
    /// has shown it.
    prompt: Option<Open>,
    exiting: bool,
    /// The process is the Editor: its webview is asked about unsaved
    /// changes.
    editor: bool,
    /// The last question about them was not answered: the next close does
    /// not wait for a webview that may never answer. Any reply, however
    /// late, takes it back.
    unresponsive: bool,
    /// How many times the tray icon was made (and its handlers registered).
    trays_built: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Open {
    id: u64,
    kind: PromptKind,
    shown: bool,
}

/// What the webview is asked or told.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptKind {
    /// The terminal serves others on the LAN: tray, exit or stay.
    LanServing,
    /// The Editor's unsaved changes, if any: exit without them, or stay.
    Unsaved,
    /// An unsettled Candidate: discard and exit, or stay.
    Candidate,
    /// Accepted work still running: the exit waits for it.
    Waiting,
}

/// What the webview is sent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ClosePrompt {
    pub id: u64,
    pub kind: PromptKind,
}

/// What one close request does.
#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    /// Let the window close.
    Close,
    /// Hold the close: the exit has started.
    Hold,
    /// Hold the close and ask the webview this confirmation.
    Ask(ClosePrompt),
    /// Hold the close, tell the webview and start the exit.
    Wait(ClosePrompt),
}

/// The webview's answer to a confirmation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    Shown,
    /// The Editor holds no unsaved changes: nothing is shown.
    Saved,
    /// The Candidate: discard it and exit. The unsaved changes: go on
    /// without them.
    Discard,
    /// The LAN question: keep serving from the tray.
    Tray,
    /// The LAN question: go on to the exit's own confirmation.
    Exit,
    Cancel,
}

impl Reply {
    fn parse(reply: &str) -> Option<Self> {
        match reply {
            "shown" => Some(Self::Shown),
            "saved" => Some(Self::Saved),
            "discard" => Some(Self::Discard),
            "tray" => Some(Self::Tray),
            "exit" => Some(Self::Exit),
            "cancel" => Some(Self::Cancel),
            _ => None,
        }
    }

    /// Whether this answer belongs to a question of `kind`.
    fn answers(self, kind: PromptKind) -> bool {
        match self {
            Self::Shown | Self::Cancel => true,
            Self::Saved => kind == PromptKind::Unsaved,
            Self::Discard => matches!(kind, PromptKind::Candidate | PromptKind::Unsaved),
            Self::Tray | Self::Exit => kind == PromptKind::LanServing,
        }
    }
}

/// What the host does after an answer, or after a confirmation was not
/// shown in time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing: the window stays.
    Stay,
    /// The exit starts now.
    Exit,
    /// The window hides to the tray; the process keeps serving.
    Tray,
    /// The LAN question was answered `exit`: the steps after it follow.
    Continue,
    /// No unsaved changes, or go on without them.
    PastUnsaved,
}

impl CloseGuard {
    fn guard(&self) -> std::sync::MutexGuard<'_, Guard> {
        self.0.lock().expect("close guard mutex poisoned")
    }

    /// One close request of the window: asks first whether to keep
    /// serving from the tray when `lan_serving`, otherwise as
    /// [`Self::request`].
    pub fn request_window(&self, check: CloseCheck, lan_serving: bool) -> Decision {
        let mut guard = self.guard();
        if guard.exiting {
            return Decision::Hold;
        }
        if !lan_serving {
            return guard.request(check);
        }
        Decision::Ask(guard.ask(PromptKind::LanServing))
    }

    /// One close request past the LAN question (none asked, or answered),
    /// by what the host found unsettled. A request while a confirmation is
    /// open asks it again under a new ID: the webview must show it again,
    /// or it is taken as unresponsive.
    pub fn request(&self, check: CloseCheck) -> Decision {
        self.guard().request(check)
    }

    /// The steps after the question about unsaved changes.
    fn request_past_unsaved(&self, check: CloseCheck) -> Decision {
        self.guard().request_past_unsaved(check)
    }

    /// Whether the process is the Editor.
    fn set_editor(&self, editor: bool) {
        self.guard().editor = editor;
    }

    /// The webview's `reply` to confirmation `id`. A reply to any other
    /// confirmation is refused, and so is one that does not answer it; even
    /// a refused one shows that the webview answers again.
    pub fn reply(&self, id: u64, reply: Reply) -> Result<Outcome, &'static str> {
        let mut guard = self.guard();
        guard.unresponsive = false;
        let open = match guard.prompt {
            Some(open) if open.id == id && !guard.exiting => open,
            _ => return Err("stale_prompt"),
        };
        if !reply.answers(open.kind) {
            return Err("invalid_reply");
        }
        if reply == Reply::Shown {
            guard.prompt = Some(Open {
                shown: true,
                ..open
            });
            return Ok(Outcome::Stay);
        }
        guard.prompt = None;
        Ok(match reply {
            Reply::Saved => Outcome::PastUnsaved,
            Reply::Discard if open.kind == PromptKind::Unsaved => Outcome::PastUnsaved,
            Reply::Discard => {
                guard.exiting = true;
                Outcome::Exit
            }
            Reply::Tray => Outcome::Tray,
            Reply::Exit => Outcome::Continue,
            Reply::Shown | Reply::Cancel => Outcome::Stay,
        })
    }

    /// Past [`SHOWN_LIMIT`]: what follows when confirmation `id` is still
    /// open and was never shown. An unshown Candidate lets the exit
    /// proceed; an unshown LAN question keeps serving from the tray. The
    /// Editor's window stays this once: a busy webview loses nothing, and a
    /// dead one closes at the next request.
    pub fn unanswered(&self, id: u64) -> Outcome {
        let mut guard = self.guard();
        let open = match guard.prompt {
            Some(open) if open.id == id && !open.shown && !guard.exiting => open,
            _ => return Outcome::Stay,
        };
        guard.prompt = None;
        if open.kind == PromptKind::LanServing {
            return Outcome::Tray;
        }
        if open.kind == PromptKind::Unsaved {
            guard.unresponsive = true;
            return Outcome::Stay;
        }
        guard.exiting = true;
        Outcome::Exit
    }

    /// The tray icon was made.
    fn tray_built(&self) {
        self.guard().trays_built += 1;
    }

    /// How many times the tray icon was made: once at most.
    #[cfg(test)]
    pub fn trays_built(&self) -> u32 {
        self.guard().trays_built
    }

    /// The exit has started by any route (the last window closed, the OS,
    /// a reply): close requests are held from now on.
    pub fn begin_exit(&self) {
        let mut guard = self.guard();
        guard.prompt = None;
        guard.exiting = true;
    }
}

impl Guard {
    fn ask(&mut self, kind: PromptKind) -> ClosePrompt {
        self.next += 1;
        self.prompt = Some(Open {
            id: self.next,
            kind,
            shown: false,
        });
        ClosePrompt {
            id: self.next,
            kind,
        }
    }

    fn request(&mut self, check: CloseCheck) -> Decision {
        if !self.exiting && self.editor && !self.unresponsive {
            return Decision::Ask(self.ask(PromptKind::Unsaved));
        }
        self.request_past_unsaved(check)
    }

    fn request_past_unsaved(&mut self, check: CloseCheck) -> Decision {
        if self.exiting {
            return Decision::Hold;
        }
        match check {
            CloseCheck::Close => {
                self.next += 1;
                self.prompt = None;
                Decision::Close
            }
            CloseCheck::Candidate => Decision::Ask(self.ask(PromptKind::Candidate)),
            CloseCheck::Waiting => {
                self.next += 1;
                self.prompt = None;
                self.exiting = true;
                Decision::Wait(ClosePrompt {
                    id: self.next,
                    kind: PromptKind::Waiting,
                })
            }
        }
    }
}

/// Whether this terminal serves other terminals on the LAN now.
fn lan_serving<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.try_state::<ServerHost>()
        .is_some_and(|server| server.lan_serving())
}

/// The confirmation state, by the mode of this process.
fn close_guard<R: Runtime>(app: &AppHandle<R>) -> State<'_, CloseGuard> {
    let guard = app.state::<CloseGuard>();
    guard.set_editor(matches!(
        app.try_state::<AppMode>().as_deref(),
        Some(AppMode::Editor)
    ));
    guard
}

/// What the recording leaves unsettled.
fn close_check<R: Runtime>(app: &AppHandle<R>) -> CloseCheck {
    let auth = app.state::<AuthState>();
    recording_control::close_check(auth.get().ok())
}

/// Carries out `decision` for window `label`. Answers whether the window
/// may close now ([`Decision::Close`]). Runs on the main thread.
fn act<R: Runtime>(app: &AppHandle<R>, label: &str, decision: Decision) -> bool {
    let target = EventTarget::webview(label);
    match decision {
        Decision::Close => true,
        Decision::Hold => false,
        Decision::Ask(prompt) => {
            let id = prompt.id;
            if app.emit_to(target, CLOSE_EVENT, prompt).is_err() {
                let outcome = app.state::<CloseGuard>().unanswered(id);
                follow_logged(app, label, outcome);
                return false;
            }
            let app = app.clone();
            let label = label.to_owned();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(SHOWN_LIMIT).await;
                // The window and the tray change only on the main thread.
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || {
                    let outcome = handle.state::<CloseGuard>().unanswered(id);
                    follow_logged(&handle, &label, outcome);
                });
            });
            false
        }
        Decision::Wait(prompt) => {
            let _ = app.emit_to(target, CLOSE_EVENT, prompt);
            app.exit(0);
            false
        }
    }
}

/// Carries out an answer's `outcome` for window `label`. Runs on the main
/// thread. Fails only when the window could not go to the tray: it stays
/// shown, and the reason is the error.
fn follow<R: Runtime>(
    app: &AppHandle<R>,
    label: &str,
    outcome: Outcome,
) -> Result<(), &'static str> {
    match outcome {
        Outcome::Stay => {}
        Outcome::Exit => app.exit(0),
        Outcome::Tray => to_tray(app, label)?,
        Outcome::Continue => exit_past_lan(app, label),
        Outcome::PastUnsaved => {
            let guard = app.state::<CloseGuard>();
            let decision = guard.request_past_unsaved(close_check(app));
            exit_by(app, label, decision);
        }
    }
    Ok(())
}

/// [`follow`] with no one to answer: a window that could not go to the
/// tray stays shown and serving.
fn follow_logged<R: Runtime>(app: &AppHandle<R>, label: &str, outcome: Outcome) {
    if let Err(reason) = follow(app, label, outcome) {
        eprintln!("window kept shown: {reason}");
    }
}

/// The steps after the LAN question.
fn exit_past_lan<R: Runtime>(app: &AppHandle<R>, label: &str) {
    let decision = close_guard(app).request(close_check(app));
    exit_by(app, label, decision);
}

/// Carries out `decision` for a window whose close was held already: a
/// settled host exits at once.
fn exit_by<R: Runtime>(app: &AppHandle<R>, label: &str, decision: Decision) {
    if act(app, label, decision) {
        app.exit(0);
    }
}

/// `CloseRequested` of `window`. Called by the window hook of `commands`.
pub fn requested<R: Runtime>(window: &Window<R>, api: &tauri::CloseRequestApi) {
    let app = window.app_handle();
    let decision = close_guard(app).request_window(close_check(app), lan_serving(app));
    if !act(app, window.label(), decision) {
        api.prevent_close();
    }
}

/// The tray icon could not be made or shown: the window stays.
pub const TRAY_UNAVAILABLE: &str = "tray_unavailable";
/// The window could not be hidden: it stays, and the tray icon is not
/// left behind.
pub const TRAY_HIDE_FAILED: &str = "tray_hide_failed";

/// Hiding to the tray, apart from tauri: `prepare` makes (once) and shows
/// the tray icon, then `hide` hides the window. Without a tray icon the
/// window is not hidden: a hidden window with no way back would serve on
/// with no one able to end it. A failed `hide` takes the icon back
/// (`take_back`).
fn hide_behind_tray<T, E: std::fmt::Display>(
    prepare: impl FnOnce() -> Result<T, E>,
    hide: impl FnOnce() -> Result<(), E>,
    take_back: impl FnOnce(&T),
) -> Result<(), &'static str> {
    let tray = prepare().map_err(|error| {
        eprintln!("tray icon unavailable: {error}");
        TRAY_UNAVAILABLE
    })?;
    hide().map_err(|error| {
        eprintln!("window not hidden: {error}");
        take_back(&tray);
        TRAY_HIDE_FAILED
    })
}

/// Whether a window counts as shown, so the tray icon may go: `show()`
/// succeeded and the window is seen visible right after it.
fn shown_after(show_ok: bool, visible: Option<bool>) -> bool {
    show_ok && visible == Some(true)
}

/// Hides window `label` and keeps the process serving behind the tray
/// icon. Runs on the main thread, as does [`reveal`].
fn to_tray<R: Runtime>(app: &AppHandle<R>, label: &str) -> Result<(), &'static str> {
    let window = app.get_webview_window(label).ok_or(TRAY_HIDE_FAILED)?;
    hide_behind_tray(
        || {
            let tray = tray_icon(app, label)?;
            tray.set_visible(true)?;
            Ok::<_, tauri::Error>(tray)
        },
        || window.hide(),
        |tray| {
            let _ = tray.set_visible(false);
        },
    )
}

/// The tray icon, made the first time a window goes to the tray and never
/// removed after: it is only shown and hidden, so its menu handler (an
/// app-wide listener that removing the icon would not take away) is
/// registered once.
fn tray_icon<R: Runtime>(app: &AppHandle<R>, label: &str) -> tauri::Result<TrayIcon<R>> {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        return Ok(tray);
    }
    let open = MenuItem::with_id(app, MENU_OPEN, "開く", true, None::<&str>)?;
    let exit = MenuItem::with_id(app, MENU_EXIT, "終了", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &exit])?;
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("temp-scada: 他の端末へ server を提供中")
        .menu(&menu)
        .show_menu_on_left_click(false);
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    // The handlers only after the icon exists: a failed build registers
    // nothing, and the next try registers them once.
    let tray = builder.build(app)?;
    app.state::<CloseGuard>().tray_built();
    let on_menu = label.to_owned();
    tray.on_menu_event(move |app, event| match event.id().as_ref() {
        MENU_OPEN => show_window(app, &on_menu),
        MENU_EXIT => {
            let handle = app.clone();
            let label = on_menu.clone();
            let _ = app.run_on_main_thread(move || {
                // Only a window shown again asks; otherwise the icon stays.
                if reveal(&handle, &label) {
                    exit_past_lan(&handle, &label);
                }
            });
        }
        _ => {}
    });
    let on_click = label.to_owned();
    tray.on_tray_icon_event(move |tray, event| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            show_window(tray.app_handle(), &on_click);
        }
    });
    Ok(tray)
}

/// Shows window `label` in front and, once it is seen shown, hides the
/// tray icon. Also used by a second launch. Done later on the main thread
/// as one step, so it cannot interleave with a hide to the tray.
pub fn show_window<R: Runtime>(app: &AppHandle<R>, label: &str) {
    let handle = app.clone();
    let label = label.to_owned();
    let _ = app.run_on_main_thread(move || {
        reveal(&handle, &label);
    });
}

/// Shows window `label` in front. Answers whether it is shown; only then
/// is the tray icon hidden, and a window that failed to show keeps it.
/// Main thread only.
fn reveal<R: Runtime>(app: &AppHandle<R>, label: &str) -> bool {
    let Some(window) = app.get_webview_window(label) else {
        return false;
    };
    let show = window.show();
    if let Err(error) = &show {
        eprintln!("window not shown: {error}");
    }
    let _ = window.unminimize();
    let _ = window.set_focus();
    // Seen right before the icon goes, on the same thread as any hide.
    let shown = shown_after(show.is_ok(), window.is_visible().ok());
    if shown {
        if let Some(tray) = app.tray_by_id(TRAY_ID) {
            let _ = tray.set_visible(false);
        }
    }
    shown
}

/// The webview's answer to confirmation `id`: `shown`, then `discard` or
/// `cancel` to a Candidate or the unsaved changes, `tray`, `exit` or
/// `cancel` to the LAN question; `saved` when the Editor has no unsaved
/// changes to ask about. `discard` starts the exit, which discards the Candidate. A
/// `tray` that could not hide the window fails with [`TRAY_UNAVAILABLE`]
/// or [`TRAY_HIDE_FAILED`]: the window stays shown and serving. A sync
/// command: it runs on the main thread.
#[tauri::command]
pub fn app_close_reply<R: Runtime>(
    app: AppHandle<R>,
    window: Window<R>,
    guard: State<'_, CloseGuard>,
    id: u64,
    reply: String,
) -> Result<(), String> {
    let reply = Reply::parse(&reply).ok_or("invalid_reply")?;
    let outcome = guard.reply(id, reply)?;
    follow(&app, window.label(), outcome)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(decision: Decision, kind: PromptKind) -> u64 {
        match decision {
            Decision::Ask(prompt) => {
                assert_eq!(prompt.kind, kind);
                prompt.id
            }
            other => panic!("not asked: {other:?}"),
        }
    }

    fn candidate(decision: Decision) -> u64 {
        asked(decision, PromptKind::Candidate)
    }

    #[test]
    fn a_settled_host_closes_at_once() {
        let guard = CloseGuard::default();
        assert_eq!(guard.request(CloseCheck::Close), Decision::Close);
        assert_eq!(
            guard.request_window(CloseCheck::Close, false),
            Decision::Close
        );
    }

    #[test]
    fn a_candidate_is_asked_and_a_cancel_leaves_the_window_open() {
        let guard = CloseGuard::default();
        let id = candidate(guard.request_window(CloseCheck::Candidate, false));
        assert_eq!(guard.reply(id, Reply::Shown), Ok(Outcome::Stay));
        assert_eq!(guard.unanswered(id), Outcome::Stay);
        assert_eq!(guard.reply(id, Reply::Cancel), Ok(Outcome::Stay));
        // Answered once only.
        assert_eq!(guard.reply(id, Reply::Discard), Err("stale_prompt"));
        // The next close asks again.
        let next = candidate(guard.request(CloseCheck::Candidate));
        assert_ne!(next, id);
    }

    #[test]
    fn a_discard_starts_the_exit_and_holds_later_closes() {
        let guard = CloseGuard::default();
        let id = candidate(guard.request(CloseCheck::Candidate));
        guard.reply(id, Reply::Shown).unwrap();
        assert_eq!(guard.reply(id, Reply::Discard), Ok(Outcome::Exit));
        assert_eq!(guard.request(CloseCheck::Candidate), Decision::Hold);
        assert_eq!(
            guard.request_window(CloseCheck::Close, true),
            Decision::Hold
        );
    }

    #[test]
    fn an_unshown_confirmation_lets_the_exit_proceed() {
        let guard = CloseGuard::default();
        let id = candidate(guard.request(CloseCheck::Candidate));
        assert_eq!(guard.unanswered(id), Outcome::Exit);
        // Too late to answer.
        assert_eq!(guard.reply(id, Reply::Cancel), Err("stale_prompt"));
        assert_eq!(guard.request(CloseCheck::Candidate), Decision::Hold);
    }

    #[test]
    fn a_second_close_asks_again_and_must_be_shown_again() {
        let guard = CloseGuard::default();
        let first = candidate(guard.request(CloseCheck::Candidate));
        guard.reply(first, Reply::Shown).unwrap();
        let second = candidate(guard.request(CloseCheck::Candidate));
        // The first one is replaced and its timer does nothing.
        assert_eq!(guard.reply(first, Reply::Discard), Err("stale_prompt"));
        assert_eq!(guard.unanswered(first), Outcome::Stay);
        assert_eq!(guard.unanswered(second), Outcome::Exit);
    }

    #[test]
    fn waiting_work_starts_the_exit_without_a_question() {
        let guard = CloseGuard::default();
        let id = candidate(guard.request(CloseCheck::Candidate));
        match guard.request(CloseCheck::Waiting) {
            Decision::Wait(prompt) => assert_eq!(prompt.kind, PromptKind::Waiting),
            other => panic!("not waiting: {other:?}"),
        }
        assert_eq!(guard.reply(id, Reply::Discard), Err("stale_prompt"));
        assert_eq!(guard.request(CloseCheck::Close), Decision::Hold);
    }

    #[test]
    fn an_exit_from_elsewhere_holds_closes_and_ends_the_confirmation() {
        let guard = CloseGuard::default();
        let id = candidate(guard.request(CloseCheck::Candidate));
        guard.begin_exit();
        assert_eq!(guard.reply(id, Reply::Discard), Err("stale_prompt"));
        assert_eq!(guard.request(CloseCheck::Close), Decision::Hold);
    }

    #[test]
    fn unsaved_changes_are_asked_before_the_window_closes() {
        let unsaved = |decision| asked(decision, PromptKind::Unsaved);
        let guard = CloseGuard::default();
        guard.set_editor(true);
        let id = unsaved(guard.request_window(CloseCheck::Close, false));
        guard.reply(id, Reply::Shown).unwrap();
        assert_eq!(guard.reply(id, Reply::Exit), Err("invalid_reply"));
        assert_eq!(guard.reply(id, Reply::Cancel), Ok(Outcome::Stay));
        // Given up: the Candidate is asked next, and staying there asks
        // about the changes again.
        let id = unsaved(guard.request(CloseCheck::Candidate));
        assert_eq!(guard.reply(id, Reply::Discard), Ok(Outcome::PastUnsaved));
        let id = candidate(guard.request_past_unsaved(CloseCheck::Candidate));
        assert_eq!(guard.reply(id, Reply::Cancel), Ok(Outcome::Stay));
        let id = unsaved(guard.request(CloseCheck::Close));
        assert_eq!(guard.reply(id, Reply::Discard), Ok(Outcome::PastUnsaved));
        assert_eq!(
            guard.request_past_unsaved(CloseCheck::Close),
            Decision::Close
        );
        // The LAN question comes first, and its exit asks about them.
        let id = asked(
            guard.request_window(CloseCheck::Close, true),
            PromptKind::LanServing,
        );
        assert_eq!(guard.reply(id, Reply::Exit), Ok(Outcome::Continue));
        unsaved(guard.request(CloseCheck::Close));
    }

    /// The host never closes the Editor on what it was told earlier: each
    /// close asks for the state at that moment.
    #[test]
    fn an_editor_with_nothing_unsaved_goes_on_by_its_own_answer() {
        let guard = CloseGuard::default();
        guard.set_editor(true);
        let ask = |check| asked(guard.request_window(check, false), PromptKind::Unsaved);
        let first = ask(CloseCheck::Close);
        let id = ask(CloseCheck::Close);
        // The answer to an earlier close does not let this one go.
        assert_eq!(guard.reply(first, Reply::Saved), Err("stale_prompt"));
        assert_eq!(guard.reply(id, Reply::Saved), Ok(Outcome::PastUnsaved));
        let id = candidate(guard.request_past_unsaved(CloseCheck::Candidate));
        assert_eq!(guard.reply(id, Reply::Saved), Err("invalid_reply"));
        assert_eq!(guard.reply(id, Reply::Cancel), Ok(Outcome::Stay));
        ask(CloseCheck::Close);
        assert_eq!(Reply::parse("saved"), Some(Reply::Saved));
    }

    #[test]
    fn unshown_unsaved_changes_keep_the_window_once() {
        let guard = CloseGuard::default();
        guard.set_editor(true);
        let ask = || asked(guard.request(CloseCheck::Close), PromptKind::Unsaved);
        assert_eq!(guard.unanswered(ask()), Outcome::Stay);
        assert_eq!(guard.request(CloseCheck::Close), Decision::Close);
    }

    /// A webview that answers after the limit is not dead: the next close
    /// asks it again, and the late answer itself lets nothing go.
    #[test]
    fn a_late_answer_about_unsaved_changes_is_asked_again() {
        for late in [Reply::Shown, Reply::Cancel, Reply::Discard, Reply::Saved] {
            let guard = CloseGuard::default();
            guard.set_editor(true);
            let ask = || asked(guard.request(CloseCheck::Close), PromptKind::Unsaved);
            let id = ask();
            assert_eq!(guard.unanswered(id), Outcome::Stay);
            assert_eq!(guard.reply(id, late), Err("stale_prompt"));
            let id = ask();
            guard.reply(id, Reply::Shown).unwrap();
            assert_eq!(guard.unanswered(id), Outcome::Stay);
            assert_eq!(guard.reply(id, Reply::Cancel), Ok(Outcome::Stay));
            ask();
        }
    }

    /// S9b-4b3: a terminal serving on the LAN is asked first, whatever the
    /// recording leaves; a settled one too.
    #[test]
    fn serving_on_the_lan_is_asked_before_anything_else() {
        for check in [
            CloseCheck::Close,
            CloseCheck::Candidate,
            CloseCheck::Waiting,
        ] {
            let guard = CloseGuard::default();
            let id = asked(guard.request_window(check, true), PromptKind::LanServing);
            assert_eq!(guard.reply(id, Reply::Shown), Ok(Outcome::Stay));
            // Only the LAN answers fit.
            assert_eq!(guard.reply(id, Reply::Discard), Err("invalid_reply"));
            assert_eq!(guard.reply(id, Reply::Tray), Ok(Outcome::Tray));
            assert_eq!(guard.reply(id, Reply::Exit), Err("stale_prompt"));
            // Hidden in the tray, nothing exits: the next close asks again.
            asked(guard.request_window(check, true), PromptKind::LanServing);
        }
    }

    #[test]
    fn exit_on_the_lan_question_goes_on_to_the_exit_s_own_confirmation() {
        let guard = CloseGuard::default();
        let id = asked(
            guard.request_window(CloseCheck::Candidate, true),
            PromptKind::LanServing,
        );
        guard.reply(id, Reply::Shown).unwrap();
        assert_eq!(guard.reply(id, Reply::Exit), Ok(Outcome::Continue));
        // The host then asks past the LAN question.
        let candidate_id = candidate(guard.request(CloseCheck::Candidate));
        assert_eq!(guard.reply(candidate_id, Reply::Tray), Err("invalid_reply"));
        assert_eq!(guard.reply(candidate_id, Reply::Discard), Ok(Outcome::Exit));

        // A settled host closes at once past it.
        let guard = CloseGuard::default();
        let id = asked(
            guard.request_window(CloseCheck::Close, true),
            PromptKind::LanServing,
        );
        assert_eq!(guard.reply(id, Reply::Exit), Ok(Outcome::Continue));
        assert_eq!(guard.request(CloseCheck::Close), Decision::Close);
    }

    #[test]
    fn a_cancel_on_the_lan_question_keeps_the_window() {
        let guard = CloseGuard::default();
        let id = asked(
            guard.request_window(CloseCheck::Close, true),
            PromptKind::LanServing,
        );
        assert_eq!(guard.reply(id, Reply::Cancel), Ok(Outcome::Stay));
        assert_eq!(guard.unanswered(id), Outcome::Stay);
        assert_eq!(
            guard.request_window(CloseCheck::Close, false),
            Decision::Close
        );
    }

    /// An unresponsive webview does not cut the other terminals off: the
    /// window goes to the tray, and nothing exits.
    #[test]
    fn an_unshown_lan_question_keeps_serving_from_the_tray() {
        let guard = CloseGuard::default();
        let id = asked(
            guard.request_window(CloseCheck::Candidate, true),
            PromptKind::LanServing,
        );
        assert_eq!(guard.unanswered(id), Outcome::Tray);
        assert_eq!(guard.reply(id, Reply::Exit), Err("stale_prompt"));
        asked(
            guard.request_window(CloseCheck::Candidate, true),
            PromptKind::LanServing,
        );
    }

    /// #499: without a tray icon the window is not hidden, and a window
    /// that cannot be hidden takes the icon back.
    #[test]
    fn hiding_to_the_tray_needs_the_icon_and_takes_it_back_on_failure() {
        use std::cell::Cell;
        let hidden = Cell::new(false);
        let taken_back = Cell::new(false);
        let run = |prepare: Result<(), &str>, hide: Result<(), &'static str>| {
            hidden.set(false);
            taken_back.set(false);
            hide_behind_tray(
                || prepare,
                || {
                    hidden.set(true);
                    hide
                },
                |_| taken_back.set(true),
            )
        };
        assert_eq!(run(Err("no tray"), Ok(())), Err(TRAY_UNAVAILABLE));
        assert!(!hidden.get() && !taken_back.get());
        assert_eq!(run(Ok(()), Err("no hide")), Err(TRAY_HIDE_FAILED));
        assert!(hidden.get() && taken_back.get());
        assert_eq!(run(Ok(()), Ok(())), Ok(()));
        assert!(hidden.get() && !taken_back.get());
    }

    /// #499: the tray icon goes only once the window is seen shown.
    #[test]
    fn the_tray_icon_goes_only_when_the_window_is_seen_shown() {
        assert!(shown_after(true, Some(true)));
        assert!(!shown_after(false, Some(true)));
        assert!(!shown_after(true, Some(false)));
        assert!(!shown_after(true, None));
    }

    #[test]
    fn the_prompt_is_camel_case_json() {
        for (kind, name) in [
            (PromptKind::Candidate, "candidate"),
            (PromptKind::Waiting, "waiting"),
            (PromptKind::LanServing, "lan_serving"),
            (PromptKind::Unsaved, "unsaved"),
        ] {
            let prompt = ClosePrompt { id: 7, kind };
            assert_eq!(
                serde_json::to_value(prompt).unwrap(),
                serde_json::json!({"id": 7, "kind": name})
            );
        }
    }
}
