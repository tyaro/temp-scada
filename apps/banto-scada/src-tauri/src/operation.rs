//! The operation write command (operation stage-3 design §4, §9; O2b-2b).
//! A thin caller of `scada_host::operation_write`, which owns the checks,
//! the record and the send.
//!
//! - The record `operations.db` sits directly under the terminal's data dir
//!   (next to `alarm-terminal.json`, §9). It is opened at startup in Runtime
//!   mode only: the command is Runtime-only and refused by the mode before
//!   any request is taken, so Editor mode has nothing to record.
//! - The Hub's write contract (§11-8), `hubId` and catalog are asked of the
//!   terminal's server on every write and view (PR-R4,
//!   `GET /api/v1/hub/catalog`・`POST /api/v1/hub/read`), never read from the
//!   Hub by the terminal, so a shared terminal needs no Hub record to write.
//! - S9b-5b: the write is sent through the terminal's server
//!   (`ServerHost::terminal`), never to the Hub by the terminal. The write key
//!   (§7) is the server's: on the terminal that runs the server it is read
//!   from the record and the keyring and given to the embedded core as its
//!   Hub writer (`sync_server_key`) at the start of Runtime and after each
//!   registration and deletion; a key registered for another endpoint than
//!   the read connection's gives no writer (the server answers
//!   `hub_unavailable`). A shared terminal keeps no write key: one left in
//!   the keyring is deleted at the start of Runtime, and registering one is
//!   refused (`not_embedded`).
//! - The write key is registered and deleted, and writes resumed, by the
//!   Runtime window's terminal settings (O2c-3b-2): Admin only, login-free
//!   for the local auth-disabled Admin, in `initializing` and
//!   `operational`. One key change at a time (`key_lock`, waited for
//!   first); the phase and the Admin are then checked under the transition
//!   lock, held until the change is done (`with_operation_settings`), so a
//!   logout while waiting is never overtaken. The secret is never answered
//!   back.
//! - A record that could not be opened answers `refused` / `record_failed`
//!   with `unrecorded: true`: nothing can be recorded, so nothing is sent.
//! - The record's retention (O4a, §9, §11-7) runs while the record is open
//!   (`operation_db::run_retention`): a round at once, then hourly (every
//!   5 s while a round reaches its batch) and at once after
//!   `operation_retention_set`. It is stopped before the record is closed.
//! - `operation_view` (O3a) reads the faceplate's operation rows of one
//!   equipment (§8): the write slots, their last request and why a write
//!   would be refused now. It records nothing and takes neither the
//!   transition lock nor the send slot.
//! - `operation_history` (O4b) reads the operation history window's rows
//!   (§9 照会) of the applied Project: read-only, allowed as the view is.
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use scada_host::desktop_auth::SettingsRefusal;
use scada_host::operation_db::{
    run_retention, OperationDb, OperationLog, OperationRetention, Outcome, RetentionStatus,
    WriteState, WriteStatus,
};
use scada_host::operation_key::{self, WriteKeyStore};
use scada_host::operation_write::{
    self, check_shape, reason, BatchKeeper, HubAccess, HubQuery, OperationEnv, OperationHistory,
    OperationHistoryRequest, OperationView, OperationViewRequest, OperationWrite,
    OperationWriteRequest, ViewContext, WriteRelay, WriteResult, WRITE_TIMEOUT,
};
use scada_host::recording_runtime::NO_DATA_DIR;
use serde::Serialize;
use tauri::State;

use crate::alarm::refusal;
use crate::app_mode::AppMode;
use crate::auth::AuthState;
use crate::db_key::{drop_shared, give_held_recorder, DbKeyStore};
use crate::runtime::StartupProject;
use crate::server::{HeldHost, ServerHost};
use crate::settings_admin::SettingsAdmin;
use crate::NativeHost;

/// The bound of the view's status fetch: shorter than a write's, so a Hub
/// that does not answer delays the faceplate's 2-second poll little.
const VIEW_TIMEOUT: Duration = Duration::from_secs(3);

/// The record's file name in the terminal's data dir (§9).
pub const OPERATIONS_DB: &str = "operations.db";

/// Why the record is not open (logged; the screen sees `record_failed`).
const DB_UNAVAILABLE: &str = "operationDbUnavailable";
const CLOSED: &str = "closed";

/// Why the keyring of the write key is not there (logged; the commands
/// answer `key_store`).
const NO_KEY_STORE: &str = "noKeyStore";

/// The operation record of this process (or why it is not open) and the
/// keyring of the write key.
pub struct OperationState {
    log: Mutex<Result<Arc<OperationLog>, &'static str>>,
    keys: Result<Arc<dyn WriteKeyStore>, &'static str>,
    /// The keyring of the key of the Hub's DB Commands (`crate::db_key`),
    /// which needs no record. [`Self::key_lock`] is held for it too.
    db_keys: DbKeyStore,
    /// Counts the changes of that key, under [`Self::key_lock`]: a
    /// registration that waited for the Hub does not undo a later one.
    db_key_changes: AtomicU64,
    /// Held by a registration and a deletion of the write key, so two never
    /// interleave (the previous entry is read, then replaced). Waited for
    /// before the transition lock.
    key_lock: tokio::sync::Mutex<()>,
    /// The retention loop of the open record (O4a), stopped at `close`.
    retention_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// The batch this terminal runs (#312 W4c), for
    /// `operation_write_batch_cancel`. Only the kept batch enters the host,
    /// so the cancel reaches the one that holds `OperationLog::begin_batch`
    /// (#475 review).
    batch: BatchKeeper,
}

impl OperationState {
    /// Open `operations.db` under `dir`, in both modes: an Editor's server
    /// relays writes with the write key the record names (PR-E1), though
    /// every command here stays Runtime's. A failure does not stop the
    /// app; the command answers `record_failed`. Rows an earlier process
    /// left `pending` are finished as `uncertain` here (§9): one process
    /// per terminal (the single-instance plugin), so none is in flight.
    pub async fn open(
        dir: Result<impl AsRef<Path>, impl std::fmt::Debug>,
        keys: Result<Arc<dyn WriteKeyStore>, &'static str>,
    ) -> Self {
        let Ok(dir) = dir else {
            return Self::unavailable(NO_DATA_DIR);
        };
        if let Err(why) = &keys {
            eprintln!("[banto-scada] the write key store is unavailable ({why})");
        }
        let file = dir.as_ref().join(OPERATIONS_DB);
        match OperationDb::open(&file, now_ms()).await {
            Ok((db, recovered)) => {
                if recovered > 0 {
                    eprintln!(
                        "[banto-scada] operation record: {recovered} interrupted row(s) finished as uncertain"
                    );
                }
                let log = Arc::new(OperationLog::new(db));
                let task = tokio::spawn(run_retention(Arc::downgrade(&log)));
                Self {
                    log: Mutex::new(Ok(log)),
                    keys,
                    db_keys: Err(NO_KEY_STORE),
                    db_key_changes: AtomicU64::new(0),
                    key_lock: tokio::sync::Mutex::new(()),
                    retention_task: Mutex::new(Some(task)),
                    batch: BatchKeeper::new(),
                }
            }
            Err(error) => {
                eprintln!("[banto-scada] the operation record could not be opened: {error:?}");
                Self::unavailable(DB_UNAVAILABLE)
            }
        }
    }

    pub fn unavailable(reason: &'static str) -> Self {
        Self {
            log: Mutex::new(Err(reason)),
            keys: Err(NO_KEY_STORE),
            db_keys: Err(NO_KEY_STORE),
            db_key_changes: AtomicU64::new(0),
            key_lock: tokio::sync::Mutex::new(()),
            retention_task: Mutex::new(None),
            batch: BatchKeeper::new(),
        }
    }

    pub fn with_db_keys(self, db_keys: DbKeyStore) -> Self {
        if let Err(why) = &db_keys {
            eprintln!("[banto-scada] the DB Command key store is unavailable ({why})");
        }
        Self { db_keys, ..self }
    }

    pub(crate) fn db_keys(&self) -> &DbKeyStore {
        &self.db_keys
    }

    pub(crate) fn db_key_changes(&self) -> u64 {
        self.db_key_changes.load(Ordering::SeqCst)
    }

    /// Called with the key lock held, before the key is changed.
    pub(crate) fn db_key_changing(&self) {
        self.db_key_changes.fetch_add(1, Ordering::SeqCst);
    }

    pub(crate) async fn key_lock(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.key_lock.lock().await
    }

    pub(crate) fn batch_keeper(&self) -> &BatchKeeper {
        &self.batch
    }

    /// Cancel the running batch `owner` (the webview's label) started: no
    /// further row is sent. `false` when none runs or another's runs.
    pub(crate) fn cancel_batch(&self, owner: &str) -> bool {
        self.batch.cancel_owned(owner)
    }

    /// Hold the key lock (tests keep a key change waiting with it).
    #[cfg(test)]
    pub(crate) async fn hold_key_lock_for_test(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.key_lock.lock().await
    }

    /// The keyring of the write key (tests register a key in it).
    #[cfg(test)]
    pub(crate) fn keys_for_test(&self) -> Arc<dyn WriteKeyStore> {
        Arc::clone(self.keys.as_ref().expect("a keyring"))
    }

    pub(crate) fn log(&self) -> Result<Arc<OperationLog>, &'static str> {
        self.log.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The server's Hub writer from the registered write key, read now
    /// from the record and the keyring (S9b-5b). A keyring that refuses (or
    /// a key that no longer makes a client, or one registered for another
    /// endpoint than `endpoint`) is no writer: the server answers
    /// `hub_unavailable`, never a write with a key not confirmed. The
    /// writer reads the Hub's `hub_id` with `status` at each write.
    fn hub_writer(
        &self,
        log: &OperationLog,
        endpoint: Option<&str>,
        status: scada_server::StatusClient,
    ) -> Option<Arc<dyn scada_server::HubWriter>> {
        let store = self.keys.as_ref().ok()?;
        match operation_key::hub_writer(store.as_ref(), log, endpoint, status) {
            Ok(writer) => writer.map(|writer| Arc::new(writer) as Arc<dyn scada_server::HubWriter>),
            Err(error) => {
                eprintln!(
                    "[banto-scada] the write key could not be read ({})",
                    error.as_str()
                );
                None
            }
        }
    }

    /// Release the SQLite handles at exit. Later commands answer
    /// `record_failed`. A send still in flight holds the log; it is then
    /// left to the process exit (a `pending` row is finished at the next
    /// start, §9).
    pub async fn close(&self) {
        // The retention loop holds the log during a round: stopped first
        // (a round cut short rolls back).
        let task = self
            .retention_task
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(task) = task {
            task.abort();
            let _ = task.await;
        }
        let taken = std::mem::replace(
            &mut *self.log.lock().unwrap_or_else(|e| e.into_inner()),
            Err(CLOSED),
        );
        if let Ok(log) = taken {
            match Arc::try_unwrap(log) {
                Ok(log) => log.close().await,
                Err(_) => eprintln!("[banto-scada] the operation record is in use at exit"),
            }
        }
    }
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

mod browser;
pub(crate) use browser::install_browser_operations;

/// The real clock and the process's mode (fixed for the run).
struct HostEnv {
    runtime: bool,
}

impl OperationEnv for HostEnv {
    fn now_ms(&self) -> i64 {
        now_ms()
    }

    fn is_runtime(&self) -> bool {
        self.runtime
    }
}

/// The answer when the record is not open: a malformed request is still
/// `invalid_request` (never recorded), anything else `record_failed`.
fn unrecordable(request: &OperationWriteRequest, why: &'static str) -> WriteResult {
    eprintln!("[banto-scada] operation write: the record is unavailable ({why})");
    let (code, unrecorded) = match check_shape(request) {
        Err(_) => (reason::INVALID_REQUEST, false),
        Ok(()) => (reason::RECORD_FAILED, true),
    };
    WriteResult {
        outcome: Outcome::Refused,
        reason: Some(code.into()),
        tag: None,
        value: None,
        audit_id: None,
        record_id: None,
        unrecorded,
        tagged_out: None,
        tag_unknown_cause: None,
    }
}

/// `operation_write`: one write request of the Runtime window (§4). The
/// answer is the `WriteResult` of §5 (`outcome`, `reason`, `tag`, `value`,
/// `auditId`, `recordId`, `unrecorded`); the only error is `"runtimeOnly"`
/// (or the IPC's own for arguments that do not deserialize). No lock of the
/// read subscription is held while the catalog is fetched.
#[tauri::command]
pub async fn operation_write(
    mode: State<'_, AppMode>,
    startup: State<'_, StartupProject>,
    auth: State<'_, AuthState>,
    operations: State<'_, OperationState>,
    host: State<'_, NativeHost>,
    server: State<'_, ServerHost>,
    request: OperationWriteRequest,
) -> Result<WriteResult, String> {
    mode.require_runtime()?;
    let log = match operations.log() {
        Ok(log) => log,
        Err(why) => return Ok(unrecordable(&request, why)),
    };
    let (relay, reader) = server.terminal().await;
    let context = write_context(&mode, &startup, &auth, &host, log, relay, reader);
    Ok(operation_write::operation_write(&context, &request).await)
}

/// The context of a write of the Runtime window: a single write and every
/// row of a batch (#312 W4c). `relay` is the terminal's server, which sends
/// it (S9b-5b); `reader` is the same server, asked for the Hub's catalog
/// and the conditions (PR-R4). The terminal never reads the Hub itself
/// here, so a shared terminal writes without a Hub record of its own.
pub(crate) fn write_context<'a>(
    mode: &AppMode,
    startup: &'a StartupProject,
    auth: &AuthState,
    host: &NativeHost,
    log: Arc<OperationLog>,
    relay: Arc<dyn WriteRelay>,
    reader: Arc<dyn HubQuery>,
) -> OperationWrite<'a> {
    OperationWrite {
        env: Arc::new(HostEnv {
            runtime: matches!(*mode, AppMode::Runtime { .. }),
        }),
        auth: auth.auth_host(),
        log,
        project: startup.applied(),
        hub: HubAccess {
            reader,
            subscribed_revision: host.read_revision.get(),
            // The terminal setting, read at the check (O2c-4b).
            min_interval: None,
            relay: Some(relay),
            timeout: WRITE_TIMEOUT,
        },
    }
}

/// `operation_view`: the operation rows of one equipment for the Runtime
/// faceplate (§8, O3a). The Project is the host's applied one. The answer
/// is `OperationView` (`projectId`, `projectDigest`, `blocked`, `phase`,
/// `slots`); the errors are `"runtimeOnly"`, `"invalid_request"` (an id not
/// of 1–128 characters) and `"unknown_equipment"`. A record that is not open
/// is `blocked: "record_failed"` with the slots listed without rows.
#[tauri::command]
pub async fn operation_view(
    mode: State<'_, AppMode>,
    startup: State<'_, StartupProject>,
    auth: State<'_, AuthState>,
    operations: State<'_, OperationState>,
    server: State<'_, ServerHost>,
    request: OperationViewRequest,
) -> Result<OperationView, String> {
    mode.require_runtime()?;
    let log = operations.log().ok();
    let (relay, reader) = server.terminal().await;
    let context = ViewContext {
        env: Arc::new(HostEnv {
            runtime: matches!(*mode, AppMode::Runtime { .. }),
        }),
        auth: auth.auth_host(),
        log,
        project: startup.applied(),
        hub: HubAccess {
            reader,
            subscribed_revision: None,
            // The terminal setting, read at the check (O2c-4b).
            min_interval: None,
            relay: Some(relay),
            timeout: VIEW_TIMEOUT,
        },
    };
    operation_write::operation_view(&context, &request)
        .await
        .map_err(str::to_owned)
}

/// `operation_history`: a page of the operation history (§9 照会; O4b) of
/// the applied Project, newest first. The answer is `OperationHistory`
/// (`projectId`, `rows`, `nextBeforeSeq`); no applied Project is no rows.
/// The errors are `"runtimeOnly"`, `"invalid_request"` and
/// `"record_failed"` (a record that is not open or cannot be read).
#[tauri::command]
pub async fn operation_history(
    mode: State<'_, AppMode>,
    startup: State<'_, StartupProject>,
    operations: State<'_, OperationState>,
    request: OperationHistoryRequest,
) -> Result<OperationHistory, String> {
    mode.require_runtime()?;
    let log = operations.log().ok();
    let project_id = startup.applied().map(|applied| applied.id);
    operation_write::operation_history(log.as_deref(), project_id, &request)
        .await
        .map_err(str::to_owned)
}

/// The write key and the write state for the terminal settings (§7): the
/// endpoint the key was registered for (`null` when none), the saved read
/// connection's endpoint (`null` when none; another one than the key's is
/// `hub_mismatch`) and the write state. The secret is never answered.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationKeyStatus {
    pub key_endpoint: Option<String>,
    pub hub_endpoint: Option<String>,
    pub write: WriteStatus,
    /// The minimum interval between writes in milliseconds (§7, §11-10;
    /// O2c-4b). Saved with `operation_min_interval_set`.
    pub min_interval_ms: u64,
    /// The record's retention (§9, §11-7; O4a): `days` and `count`, both
    /// applied. Saved with `operation_retention_set`.
    pub retention: OperationRetention,
}

/// Give the embedded core the Hub writer of the key registered now, or
/// clear it when there is none (S9b-5b), in both modes (PR-E1). The writer
/// goes to the Hub record applied to the server ([`ServerHost::applied`]),
/// never to the record saved now: a key registered for another endpoint
/// than the applied one, or no record applied, is no writer
/// (`hub_unavailable`). Called with the key lock held, or at the start
/// before any command.
async fn give_server_key(operations: &OperationState, server: &ServerHost, log: &OperationLog) {
    let held = server.held().await;
    give_held_server_key(operations, server, &held, log);
}

/// [`give_server_key`] to a host already held.
fn give_held_server_key(
    operations: &OperationState,
    server: &ServerHost,
    held: &HeldHost<'_>,
    log: &OperationLog,
) {
    let applied = server.applied();
    let writer = applied.and_then(|applied| {
        let endpoint = applied.endpoint().to_owned();
        operations.hub_writer(log, Some(&endpoint), hub_status_client(applied))
    });
    held.set_hub_writer(writer);
}

/// The server writer's way to its Hub's status (S9b-5b): a client of the
/// applied record's copy (PR-E1), the same endpoint and read key as the
/// server's reader, made anew at each write like the write's own (the
/// write key cannot read the status). A copy without its key gives none, so
/// the server refuses (`hub_unavailable`) rather than write unconfirmed.
/// Saving another record in Editor does not change it.
fn hub_status_client(applied: Arc<scada_host::AppliedHubRead>) -> scada_server::StatusClient {
    Arc::new(move || applied.rest_client().map(Arc::new))
}

/// Applies the saved Hub record to the server (PR-R3, PR-E1, terminal
/// connection design §7.1 の 5): its reader and its writer are made from
/// one copy of the record, at once, under the key lock (a key change does
/// not fall between them, and neither points at a Hub the other does not).
/// The writer is taken off first and given last, so nothing is written
/// while the two do not match. Called at the start and after Runtime's Hub
/// connection, in both modes, and by Editor's explicit application
/// (`server_hub_apply`, PR-E2) only; Editor's Hub tries, the Project's edits
/// and the preview's reads never call it.
pub(crate) async fn apply_hub_record(
    operations: &OperationState,
    server: &ServerHost,
    host: &NativeHost,
) {
    apply_hub_record_between(operations, server, host, async {}).await;
}

/// [`apply_hub_record`], with `between` awaited after the reader is
/// swapped and before the writer is given (a seam for the tests, #520
/// owner). The writer is taken off first: while the reader shows the new
/// Hub, the old Hub's writer is never `ready` beside it, so a write is
/// refused as `no_writer` for the switch and not as `hub_mismatch`.
pub(crate) async fn apply_hub_record_between(
    operations: &OperationState,
    server: &ServerHost,
    host: &NativeHost,
    between: impl std::future::Future<Output = ()>,
) {
    let _keys = operations.key_lock.lock().await;
    let held = server.held().await;
    let _ = apply_hub_record_locked(operations, server, &held, host, None, between).await;
}

/// [`apply_hub_record`] as the Admin who asked ([`SettingsAdmin::run`],
/// checked after the waits for the key lock and the server's host), applying only when the record taken under
/// the key lock has the stamp `expect` (the record the window showed,
/// #521 Codex). A record saved since (Editor's Hub try) applies nothing:
/// the writer and the reader stay as they were, and `false` is answered.
/// Nothing under the locks waits for a Hub.
pub(crate) async fn apply_hub_record_checked(
    admin: &SettingsAdmin<'_>,
    operations: &OperationState,
    server: &ServerHost,
    host: &NativeHost,
    expect: &str,
) -> Result<bool, String> {
    let _keys = operations.key_lock.lock().await;
    // Before the transition lock, as every change of the server's settings
    // takes the two (`settings_admin`).
    let held = server.held().await;
    admin
        .run(|| async {
            Ok(
                apply_hub_record_locked(operations, server, &held, host, Some(expect), async {})
                    .await,
            )
        })
        .await
}

/// The application itself; the caller holds the key lock and the server's
/// host (not taken again here: a writer waiting for it would come between).
async fn apply_hub_record_locked(
    operations: &OperationState,
    server: &ServerHost,
    held: &HeldHost<'_>,
    host: &NativeHost,
    expect: Option<&str>,
    between: impl std::future::Future<Output = ()>,
) -> bool {
    let captured =
        scada_host::AppliedHubRead::capture(&host.bootstrap, host.read_keys.as_ref()).map(Arc::new);
    if let Some(expect) = expect {
        let stamp = captured
            .as_ref()
            .map(|c| c.stamp(crate::hub_apply::stamp_secret()));
        if stamp.as_deref() != Some(expect) {
            return false;
        }
    }
    held.set_hub_writer(None);
    // Before the reader: it records only what was read of its own Hub, and a
    // request seen at the start finds it there.
    let endpoint = captured.as_ref().map(|c| c.endpoint());
    give_held_recorder(operations, held, endpoint);
    give_server_reader_from(server, held, captured);
    between.await;
    match operations.log() {
        Ok(log) => give_held_server_key(operations, server, held, &log),
        Err(_) => held.set_hub_writer(None),
    }
    true
}

/// Gives the embedded core its Hub reader from the saved Hub record of this
/// computer (PR-R3, terminal connection design §7.1 の 1・5・6): the read
/// key Editor issued, never a new one. A computer with no record clears
/// the reader (`hub_no_reader`); nothing on a shared terminal (it runs no
/// server). Inside the Tokio runtime.
///
/// This is where the record is applied to operation (§7.1 の 5, #516
/// owner): at the start, after Runtime's Hub connection and by Editor's
/// explicit application (`server_hub_apply`, PR-E2) only. Editor's
/// `hub_connect` tries a Hub and saves its record, but does not call this:
/// the shared terminals keep reading the Hub applied before until the
/// record is applied. Disconnecting the Hub in a window
/// does not call it either: the server keeps reading for every terminal.
///
/// The endpoint and the key are copied here ([`scada_host::AppliedHubRead`]) and every
/// client is made from the copy, never from the saved record read again.
/// The copy is kept as the server's applied record
/// ([`ServerHost::set_applied`]): the writer is made from it too
/// ([`apply_hub_record`], PR-E1).
/// The query client is made once and only cloned at each read: the core
/// takes it under its lock ([`scada_server::HubReader::pinned`], #514
/// owner). Each Hub subscription makes its own client (banto's `start`
/// takes it).
#[cfg(test)]
pub(crate) async fn give_server_reader(server: &ServerHost, host: &NativeHost) {
    let applied =
        scada_host::AppliedHubRead::capture(&host.bootstrap, host.read_keys.as_ref()).map(Arc::new);
    give_server_reader_from(server, &server.held().await, applied);
}

/// [`give_server_reader`] from a copy already taken.
fn give_server_reader_from(
    server: &ServerHost,
    held: &HeldHost<'_>,
    applied: Option<Arc<scada_host::AppliedHubRead>>,
) {
    server.set_applied(applied.clone());
    let reader = applied.map(|applied| {
        let saved = applied.rest_client().map(Arc::new);
        let client: scada_server::HubReadClient = Arc::new(move || saved.clone());
        let feed: scada_server::HubFeedClient = Arc::new(move || applied.rest_client());
        Arc::new(scada_server::RestHubReader::new(client).with_feed(feed))
            as Arc<dyn scada_server::HubReader>
    });
    held.set_hub_reader(reader);
}

/// At the start of Runtime (S9b-5b): the terminal that runs the server
/// gives it the registered write key as its Hub writer; a shared terminal
/// deletes a write key left in its record and keyring from before (it is
/// never used: the terminal writes through its server), once, before any
/// command, and its `stopped` / `key_invalid` state that came from that key
/// becomes `ready` (only a registration could clear it, and a shared
/// terminal cannot register). Either way, keyring entries still marked for
/// removal (one whose removal failed before) are removed again first; one
/// that fails stays marked for the next start and is never a key.
/// The writer itself is given with the reader afterwards
/// ([`apply_hub_record`]), in both modes (PR-E1).
pub(crate) async fn start_server_key(operations: &OperationState, server: &ServerHost) {
    if server.is_shared().await {
        drop_shared(operations);
    }
    let Ok(log) = operations.log() else {
        return;
    };
    let _keys = operations.key_lock.lock().await;
    if server.is_shared().await {
        if log.key().is_some() || log.write_status().state != WriteState::Ready {
            // The record first (the key dropped, its entry marked, the
            // state `ready`), even when the keyring cannot be opened.
            let deleted = match operations.keys.as_ref() {
                Ok(store) => operation_key::delete(store.as_ref(), &log, now_ms(), true)
                    .await
                    .map_err(|error| error.as_str()),
                Err(why) => {
                    if log.key_deleted(now_ms(), true).await.is_err() {
                        eprintln!(
                            "[banto-scada] the write key could not be dropped from the record"
                        );
                    }
                    Err(*why)
                }
            };
            match deleted {
                Ok(()) => {
                    eprintln!("[banto-scada] the write key of this shared terminal was deleted")
                }
                Err(why) => eprintln!(
                    "[banto-scada] the write key of this shared terminal could not be deleted ({why}); tried again at the next start"
                ),
            }
            return;
        }
        remove_marked_entries(operations, &log).await;
        return;
    }
    remove_marked_entries(operations, &log).await;
}

/// Remove the keyring entries still marked for removal (S9b-5b); one that
/// fails stays marked for the next start.
async fn remove_marked_entries(operations: &OperationState, log: &OperationLog) {
    let Ok(store) = operations.keys.as_ref() else {
        return;
    };
    if let Err(error) = operation_key::remove_entries(store.as_ref(), log).await {
        eprintln!(
            "[banto-scada] a removed write key's entry could not be removed ({}); tried again at the next start",
            error.as_str()
        );
    }
}

async fn key_status(log: &OperationLog, host: &NativeHost) -> OperationKeyStatus {
    OperationKeyStatus {
        key_endpoint: log.key_endpoint(),
        hub_endpoint: read_endpoint(host),
        write: log.write_status(),
        min_interval_ms: u64::try_from(log.min_interval().as_millis()).unwrap_or(u64::MAX),
        retention: log.retention(),
    }
}

/// The endpoint of the saved read connection: the endpoint the write key
/// is paired with (§7). Never the record's Hub (#517: the record names the
/// `hubId` the server checked).
fn read_endpoint(host: &NativeHost) -> Option<String> {
    host.bootstrap
        .record()
        .ok()
        .flatten()
        .map(|record| record.endpoint)
}

/// Run `change` as the current Admin (login-free for the local
/// auth-disabled Admin), in `initializing` or `operational` (§7): checked
/// and run under the transition lock, after the caller's own waits, so a
/// logout, a user change or the move to operation is never between the
/// check and the change. The lock order is the write's (transition lock,
/// then the write state's).
async fn as_admin<T, F, Fut>(auth: &AuthState, change: F) -> Result<T, String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<T, String>>,
{
    match auth
        .get()
        .map_err(refusal)?
        .with_operation_settings(change)
        .await
    {
        Ok(done) => done,
        Err(refused) => Err(settings_refusal(refused)),
    }
}

/// The reason string of a refused setting change.
pub(crate) fn settings_refusal(refused: SettingsRefusal) -> String {
    match refused {
        SettingsRefusal::Phase => "auth_phase_unavailable".into(),
        SettingsRefusal::Auth(error) => refusal(error),
        SettingsRefusal::Changed => reason::AUTH_CHANGED.into(),
    }
}

fn open_log(operations: &OperationState) -> Result<Arc<OperationLog>, String> {
    operations.log().map_err(|why| {
        eprintln!("[banto-scada] operation settings: the record is unavailable ({why})");
        reason::RECORD_FAILED.to_owned()
    })
}

fn key_store(operations: &OperationState) -> Result<Arc<dyn WriteKeyStore>, String> {
    operations
        .keys
        .clone()
        .map_err(|_| operation_key::KeyError::KeyStore.as_str().to_owned())
}

/// `operation_key_status`: the write key and the write state (§7). Runtime
/// only; no permission (nothing secret is answered). `record_failed` when
/// the record is not open.
#[tauri::command]
pub async fn operation_key_status(
    mode: State<'_, AppMode>,
    operations: State<'_, OperationState>,
    host: State<'_, NativeHost>,
) -> Result<OperationKeyStatus, String> {
    mode.require_runtime()?;
    let log = open_log(&operations)?;
    Ok(key_status(&log, &host).await)
}

/// `operation_record_size`: the record's row count and oldest request time
/// (O4a). Runtime only; no permission. Counting reads the whole request
/// index, so it is asked for when the settings window opens or saves the
/// retention, never with the status the Runtime header polls.
/// `record_failed` when the record is not open or could not be read.
#[tauri::command]
pub async fn operation_record_size(
    mode: State<'_, AppMode>,
    operations: State<'_, OperationState>,
) -> Result<RetentionStatus, String> {
    mode.require_runtime()?;
    let log = open_log(&operations)?;
    log.retention_status().await.map_err(|error| {
        eprintln!("[banto-scada] operation settings: the record size could not be read: {error:?}");
        reason::RECORD_FAILED.to_owned()
    })
}

/// `operation_key_register`: register `secret` as the write key for the
/// saved read connection's endpoint (§7, `operation_key::register`); the
/// write state becomes `ready`. Admin only. The errors are the auth
/// refusals (`unauthorized`, `forbidden`, `auth_unavailable`,
/// `auth_failed`, `auth_phase_unavailable`), `record_failed` and
/// `KeyError::as_str` (`no_hub`, `invalid_secret`, `invalid_endpoint`,
/// `key_store`).
#[tauri::command]
pub async fn operation_key_register(
    mode: State<'_, AppMode>,
    auth: State<'_, AuthState>,
    operations: State<'_, OperationState>,
    host: State<'_, NativeHost>,
    server: State<'_, ServerHost>,
    secret: String,
) -> Result<OperationKeyStatus, String> {
    mode.require_runtime()?;
    // S9b-5b: the write key is the server's; a shared terminal keeps none.
    if server.is_shared().await {
        return Err(scada_server::ErrorCode::NotEmbedded.as_str().to_owned());
    }
    let log = open_log(&operations)?;
    let store = key_store(&operations)?;
    let _keys = operations.key_lock.lock().await;
    as_admin(&auth, || async {
        let endpoint = read_endpoint(&host);
        operation_key::register(store.as_ref(), &log, &secret, endpoint.as_deref(), now_ms())
            .await
            .map_err(|error| error.as_str().to_owned())
    })
    .await?;
    give_server_key(&operations, &server, &log).await;
    Ok(key_status(&log, &host).await)
}

/// `operation_key_delete`: drop the write key from the record, then its
/// keyring entry (§7). The write state is kept. Admin only; the errors are
/// the auth refusals, `record_failed` and `key_store`.
#[tauri::command]
pub async fn operation_key_delete(
    mode: State<'_, AppMode>,
    auth: State<'_, AuthState>,
    operations: State<'_, OperationState>,
    host: State<'_, NativeHost>,
    server: State<'_, ServerHost>,
) -> Result<OperationKeyStatus, String> {
    mode.require_runtime()?;
    let log = open_log(&operations)?;
    let store = key_store(&operations)?;
    let _keys = operations.key_lock.lock().await;
    let deleted = as_admin(&auth, || async {
        operation_key::delete(store.as_ref(), &log, now_ms(), false)
            .await
            .map_err(|error| error.as_str().to_owned())
    })
    .await;
    // Read again even when the keyring refused after the record dropped
    // the key: the server keeps no writer the record no longer points at.
    give_server_key(&operations, &server, &log).await;
    deleted?;
    Ok(key_status(&log, &host).await)
}

/// `operation_write_resume`: 「書込みを再開」 (§7). A `stopped` terminal
/// becomes `ready` once the record has it; any other state is answered as
/// it is (`key_invalid` needs the key registered again). Admin only; the
/// errors are the auth refusals and `record_failed`.
#[tauri::command]
pub async fn operation_write_resume(
    mode: State<'_, AppMode>,
    auth: State<'_, AuthState>,
    operations: State<'_, OperationState>,
    host: State<'_, NativeHost>,
) -> Result<OperationKeyStatus, String> {
    mode.require_runtime()?;
    let log = open_log(&operations)?;
    as_admin(&auth, || async {
        log.resume(now_ms()).await.map_err(|error| {
            eprintln!("[banto-scada] operation settings: the resume could not be saved: {error:?}");
            reason::RECORD_FAILED.to_owned()
        })
    })
    .await?;
    Ok(key_status(&log, &host).await)
}

/// `operation_min_interval_set`: save the minimum interval between writes
/// (§7, §11-10; O2c-4b) as `minIntervalMs`: 0 (none) or
/// 100–60,000 ms in steps of 100
/// (`operation_db::valid_min_interval`). The next write's check uses it; a
/// write already checked keeps the interval it was checked with. Admin only;
/// the errors are the auth refusals, `invalid_interval` and `record_failed`.
#[tauri::command]
pub async fn operation_min_interval_set(
    mode: State<'_, AppMode>,
    auth: State<'_, AuthState>,
    operations: State<'_, OperationState>,
    host: State<'_, NativeHost>,
    min_interval_ms: i64,
) -> Result<OperationKeyStatus, String> {
    mode.require_runtime()?;
    let log = open_log(&operations)?;
    if !scada_host::operation_db::valid_min_interval(min_interval_ms) {
        return Err(INVALID_INTERVAL.into());
    }
    as_admin(&auth, || async {
        log.set_min_interval(min_interval_ms)
            .await
            .map_err(|error| {
                eprintln!(
                    "[banto-scada] operation settings: the minimum interval could not be saved: {error:?}"
                );
                reason::RECORD_FAILED.to_owned()
            })
    })
    .await?;
    Ok(key_status(&log, &host).await)
}

/// A minimum interval out of its range (`operation_min_interval_set`).
const INVALID_INTERVAL: &str = "invalid_interval";

/// `operation_retention_set`: save the record's retention (§9, §11-7; O4a)
/// as `retentionDays` (1–3,650) and `retentionCount` (10,000–10,000,000),
/// both applied, the earlier deleting first. A deletion round runs at once.
/// Admin only; the errors are the auth refusals, `invalid_retention` and
/// `record_failed`.
#[tauri::command]
pub async fn operation_retention_set(
    mode: State<'_, AppMode>,
    auth: State<'_, AuthState>,
    operations: State<'_, OperationState>,
    host: State<'_, NativeHost>,
    retention_days: i64,
    retention_count: i64,
) -> Result<OperationKeyStatus, String> {
    mode.require_runtime()?;
    let log = open_log(&operations)?;
    let retention = match (
        u32::try_from(retention_days),
        u32::try_from(retention_count),
    ) {
        (Ok(days), Ok(count)) => OperationRetention { days, count },
        _ => return Err(INVALID_RETENTION.into()),
    };
    if !retention.is_valid() {
        return Err(INVALID_RETENTION.into());
    }
    as_admin(&auth, || async {
        log.set_retention(retention).await.map_err(|error| {
            eprintln!(
                "[banto-scada] operation settings: the retention could not be saved: {error:?}"
            );
            reason::RECORD_FAILED.to_owned()
        })
    })
    .await?;
    Ok(key_status(&log, &host).await)
}

/// A retention out of its ranges (`operation_retention_set`).
const INVALID_RETENTION: &str = "invalid_retention";
