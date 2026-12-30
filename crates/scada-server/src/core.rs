use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use time::OffsetDateTime;
use tokio::sync::{broadcast, watch};

use crate::advertise::lan_host_name;
use crate::alarm_server::client::{AlarmRelayed, AlarmServerTarget, AlarmSessionToken, ReadKey};
use crate::alarm_server::mirror::{
    AlarmConnection, AlarmMirror, MirrorStatus, MirrorSubscription, MirrorTiming,
    ProvisionalGateStatus,
};
use crate::alarm_server::texts::{self as alarm_texts, AlarmTextsSet};
use crate::alarm_setting::{
    self, AlarmKeyStore, AlarmServerSetting, AlarmSetting, AlarmSettingView, AlarmSource,
    StoredReadKey,
};
use crate::api::{
    ServerEvent, ServerPhase, ServerState, StateChange, StatusResponse, WriterStatus,
};
use crate::automation::apply::{AutomationApplyError, AutomationsApplied, PreparedAutomations};
use crate::automation::batch_db::BatchRecorder;
use crate::automation::dataset::{
    self, DatasetCursor, DatasetError, DatasetExport, DatasetExported, DatasetList, DatasetPage,
    DatasetQuery, Datasets,
};
use crate::automation::ledger::{
    batches::BatchRow, AppliedDefinition, OpenExecution, RunRecord, StoppedAutomation,
};
use crate::browser_tls::{BrowserAccess, BrowserCa, BrowserLeaf};
use crate::client::InProcessClient;
use crate::error::{ErrorCode, ServerError};
use crate::exclusive::ProfileLock;
use crate::hub_read::{self, HubCatalog, HubRead, HubReadRequest, HubReader, HubSide};
use crate::ids::{AlarmConnectionId, InstanceId, PairingId, ServiceId, TerminalId};
use crate::lan::{self, LanListen};
use crate::pairing::{
    Desk, PairingBytes, PairingReveal, PairingRoute, PairingStart, PairingStarted, PairingStatus,
    Peer, PendingPairing, LOOPBACK_FINGERPRINT, PAIRING_LIFETIME,
};
use crate::person_locale::{self, DisplayLocale};
use crate::profile::ServerProfile;
use crate::relay::{
    self, AutomationWrite, GatePass, HubWriter, RecordDelays, Turn, WriteGate, WriteRequest,
    WriteResult, WriterSlot,
};
use crate::relay_log::{RelayLog, RelayRecord};
use crate::tagout::{
    Caller, CheckWrite, EquipmentTag, PlaceTag, RemoveTag, TagEvent, TagList, TagTerminal, TagUser,
    Tagout, TagoutState, WriteCheck, EMBEDDED_TERMINAL_NAME, MAX_TAG_HISTORY_ROWS,
};
use crate::tagout_access::TagTurn;
use crate::terminal_log::TerminalBook;
use crate::terminals::{Registry, TerminalInfo};
use crate::tls::{CertificateFingerprint, ServerIdentity};
use crate::values::{self, ValuesHub};

/// Changes kept for slow subscribers before they lag (and resnapshot).
pub const DEFAULT_EVENT_CAPACITY: usize = 256;

/// How to start a core.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// The profile directory, chosen by the caller (the product uses
    /// [`crate::default_profile_dir`]).
    pub profile_dir: PathBuf,
    /// Changes buffered per subscriber; at least 1.
    pub event_capacity: usize,
    /// The upper bound of a relayed write's section under the write gate
    /// (S9b-5a, design §6-8). The product keeps
    /// [`crate::WRITE_SECTION_BOUND`]; tests shorten it.
    pub write_section_bound: Duration,
    /// How long a tag no terminal wants stays in the server's Hub
    /// subscription (PR-R2). The product keeps
    /// [`crate::UNWANTED_TAG_GRACE`]; tests shorten it.
    pub values_grace: Duration,
}

impl ServerConfig {
    pub fn new(profile_dir: impl Into<PathBuf>) -> Self {
        Self {
            profile_dir: profile_dir.into(),
            event_capacity: DEFAULT_EVENT_CAPACITY,
            write_section_bound: relay::WRITE_SECTION_BOUND,
            values_grace: values::UNWANTED_TAG_GRACE,
        }
    }
}

/// The running core. Dropping it stops it, like [`ServerCore::stop`].
#[derive(Debug)]
pub struct ServerCore {
    pub(crate) shared: Arc<Shared>,
    // Released after `shared` is marked stopped (see `stop`).
    lock: Option<ProfileLock>,
}

/// The write gate held for the tag-out's restore entry
/// ([`ServerCore::tagout_restore_turn`]).
pub struct TagoutRestoreTurn {
    shared: Arc<Shared>,
    _pass: GatePass,
}

impl TagoutRestoreTurn {
    /// The restore entry: see [`ServerCore::mark_tagout_restore`].
    pub fn mark(self) -> Result<TagoutState, ServerError> {
        self.shared.mark_tagout_restore()
    }
}

#[derive(Debug)]
pub(crate) struct Shared {
    pub(crate) profile: ServerProfile,
    instance_id: InstanceId,
    started: Instant,
    live: Mutex<Option<Live>>,
    terminals: Mutex<Registry>,
    // The pairings in memory and the terminal log (段階 3 A1). Taken before
    // `terminals`.
    desk: Mutex<Desk>,
    // Bumped after every change of the pairings, expiries included, so the
    // server terminal's windows can read them again.
    pairing_changes: watch::Sender<u64>,
    // Whether the task that expires the pairings on time is running.
    sweeping: AtomicBool,
    // Taken before `live` when both are held: a tag change is published
    // under the store's lock, so the subscription sees changes in the
    // order they were stored.
    tagout: Mutex<Tagout>,
    listen: Mutex<Vec<String>>,
    // The LAN listener's setting and certificate (S9b-4a). Files are
    // written under this lock, and not after the stop.
    lan: Mutex<LanState>,
    // Bumped when the LAN certificate is replaced: the LAN connections made
    // with the old one are cut (design §5.1).
    certificate_changes: watch::Sender<u64>,
    // Bumped after every published tag change (#315 T3a).
    tag_changes: watch::Sender<u64>,
    // The one server-wide exclusion of relayed writes and tag operations
    // (S9b-5a, design §6-8). Taken before `tagout` and `relay`.
    write_gate: Arc<WriteGate>,
    // The relay record (`relay.db`).
    relay: Mutex<RelayLog>,
    // The automations' ledger (`automation.db`) and applied revision
    // (S10b A2-1).
    pub(crate) automation: crate::automation::AutomationSide,
    // The server's Hub writer; none refuses writes with `hub_unavailable`.
    hub_writer: WriterSlot,
    // The server's Hub reader, its watch and the link (PR-R1). Taken
    // before `live`: a link change is published under its lock.
    hub: HubSide,
    // The values relay (PR-R2): the wanted tags and the Hub subscription.
    values: ValuesHub,
    // The alarm server's connection setting (none: `not_configured`) and
    // the mirror that follows it and the link's `hub_id` (#480 P6b-1b).
    pub(crate) browser_samples: crate::http::Samples,
    pub(crate) browser_view: std::sync::OnceLock<crate::browser_view::BrowserView>,
    browser_revision: std::sync::atomic::AtomicU64,
    pub(crate) ack_access: crate::ack_access::Access,
    alarm_setting: watch::Sender<Option<AlarmConnection>>,
    alarms: Mutex<AlarmSlot>,
    // The stored alarm setting's key store; its file and keys are changed
    // under this lock, and not after the stop (#480 P6b-2a).
    alarm_store: Mutex<AlarmStore>,
    write_section_bound: Duration,
    // Test-only delays standing in for a slow relay record (S9b-5a).
    record_delays: Mutex<RecordDelays>,
    // Set before `live` is cleared; subscriptions check it so that a stop
    // also discards the events they have not read yet.
    stopped: Arc<AtomicBool>,
}

/// The alarm mirror, started on a Tokio runtime (at the core's start, or
/// at the first use when the core was started without one) and dropped,
/// its task aborted and its subscriptions ended, when the core stops.
#[derive(Debug, Default)]
struct AlarmSlot {
    mirror: Option<AlarmMirror>,
    closed: bool,
    // Events kept for a subscriber; `None` is `MIRROR_BUFFER` (tests
    // shorten it to make a terminal fall behind).
    buffer: Option<usize>,
    // How long a new `GET /api/v1/alarms/stream` waits before it forwards
    // anything (tests: a terminal that does not read).
    forward_hold: Duration,
    // The stored alarm source the mirror's state carries (P6b-2b).
    source: AlarmSource,
    // The embedding host's provisional-Engine gate the state carries
    // (P6b-5c).
    provisional_gate: Option<ProvisionalGateStatus>,
    // The applied translations the state names and the terminals read
    // (#607 L5b-2).
    texts: alarm_texts::Loaded,
}

/// The key store of the alarm setting (none until the host gives one).
#[derive(Debug, Default)]
struct AlarmStore {
    keys: Option<Arc<dyn AlarmKeyStore>>,
    closed: bool,
}

#[derive(Debug, Default)]
struct LanState {
    identity: Option<ServerIdentity>,
    // Built from `identity` on the first LAN connection.
    tls: Option<Arc<rustls::ServerConfig>>,
    browser_ca: Option<BrowserCa>,
    // The browsers' certificate inside `tls`.
    browser_leaf: Option<BrowserLeaf>,
    // Why `tls` has none. The native terminals are served all the same.
    browser_error: Option<ServerError>,
    closed: bool,
}

#[derive(Debug)]
struct Live {
    seq: u64,
    state: ServerState,
    sender: broadcast::Sender<ServerEvent>,
}

impl ServerCore {
    /// Starts a core: takes the profile's exclusion first, then opens the
    /// profile, then creates this run's `instanceId` (design §3-10, §3-11).
    pub fn start(config: ServerConfig) -> Result<Self, ServerError> {
        let lock = ProfileLock::acquire(&config.profile_dir)?;
        let profile = ServerProfile::open(&config.profile_dir)?;
        let mut terminals = Registry::open(profile.dir())?;
        // Settled against the registry before any route is offered
        // (design §5.4.6). Never fails: a log that cannot be used refuses
        // approvals with `record_failed`; revocations still take effect,
        // marked as unlogged (#527 owner).
        let mut book = TerminalBook::open(profile.dir());
        book.reconcile(&mut terminals);
        // Never fails: a tag store that cannot be used answers `tag_unknown`.
        let tagout = Tagout::open(profile.dir());
        // Never fails: a record that cannot be used refuses writes.
        let relay = RelayLog::open(profile.dir());
        // Never fails: a ledger that cannot be used refuses applies.
        let automation = crate::automation::AutomationSide::open(profile.dir());
        let state = ServerState {
            tagout: tagout.state().clone(),
            tags: tagout.tags().to_vec(),
            hub: hub_read::initial_link(),
            ..ServerState::default()
        };
        // Never fails: translations that cannot be read are none.
        let texts = alarm_texts::load(profile.dir(), profile.service_id());
        let (sender, _) = broadcast::channel(config.event_capacity.max(1));
        let shared = Arc::new(Shared {
            profile,
            instance_id: InstanceId::generate(),
            started: Instant::now(),
            live: Mutex::new(Some(Live {
                seq: 0,
                state,
                sender,
            })),
            terminals: Mutex::new(terminals),
            desk: Mutex::new(Desk::new(book)),
            pairing_changes: watch::channel(0).0,
            sweeping: AtomicBool::new(false),
            tagout: Mutex::new(tagout),
            listen: Mutex::new(Vec::new()),
            lan: Mutex::new(LanState::default()),
            certificate_changes: watch::channel(0).0,
            tag_changes: watch::channel(0).0,
            write_gate: Arc::new(WriteGate::default()),
            relay: Mutex::new(relay),
            automation,
            hub_writer: WriterSlot::default(),
            hub: HubSide::default(),
            values: ValuesHub::new(config.values_grace, hub_read::initial_link()),
            browser_samples: Default::default(),
            browser_view: Default::default(),
            browser_revision: Default::default(),
            ack_access: Default::default(),
            alarm_setting: watch::channel(None).0,
            alarms: Mutex::new(AlarmSlot {
                texts,
                ..AlarmSlot::default()
            }),
            alarm_store: Mutex::default(),
            write_section_bound: config.write_section_bound,
            record_delays: Mutex::new(RecordDelays::default()),
            stopped: Arc::new(AtomicBool::new(false)),
        });
        // Without a runtime here, the mirror starts at its first use.
        drop(shared.alarm_mirror());
        crate::automation::start(&shared);
        Ok(Self {
            shared,
            lock: Some(lock),
        })
    }

    pub fn profile(&self) -> &ServerProfile {
        &self.shared.profile
    }

    pub fn service_id(&self) -> ServiceId {
        self.shared.profile.service_id()
    }

    pub fn instance_id(&self) -> InstanceId {
        self.shared.instance_id
    }

    pub fn status(&self) -> Result<StatusResponse, ServerError> {
        self.shared.status()
    }

    pub fn subscribe(&self) -> Result<Subscription, ServerError> {
        self.shared.subscribe()
    }

    /// Replaces the generic notice and publishes the change. Returns its
    /// `seq`.
    pub fn post_notice(&self, text: Option<String>) -> Result<u64, ServerError> {
        self.shared.change(StateChange::Notice { text })
    }

    /// The registered terminals, revoked ones included, with the number of
    /// subscriptions each has open. An operation of the server's terminal.
    pub fn terminals(&self) -> Result<Vec<TerminalInfo>, ServerError> {
        Ok(self.shared.open_terminals()?.list())
    }

    /// Revokes a terminal: its key is refused from now on and its open
    /// subscriptions end with `unknown_terminal`. An operation of the
    /// server's terminal.
    ///
    /// The terminal log keeps an attempt row before `terminals.json` is
    /// stored and a commit (or abort) row after (段階 3 A1, design §5.4.6).
    /// A revocation the log cannot keep still takes effect (#527 owner):
    /// `terminals.json` keeps it with a mark, the answer's `logged` is
    /// `false`, and the row is added at the next start (or before the next
    /// logged change). Only a failure to store `terminals.json` revokes
    /// nothing (`storage_failed`).
    pub fn revoke_terminal(&self, id: TerminalId) -> Result<crate::Revocation, ServerError> {
        self.shared.revoke_terminal(id)
    }

    /// The pairings whose number is shown (revealed, not finished), for the
    /// server's terminal (段階 3, design §5.4.7). An operation of the
    /// server's terminal: it is not offered over HTTP.
    pub fn pairings(&self) -> Result<Vec<PendingPairing>, ServerError> {
        self.shared.pairings()
    }

    /// The server's operator saw the same number on both screens. The
    /// terminal is registered (and its key issued) once its user confirmed
    /// too; until then the pairing is `approved`. Refused with
    /// `record_failed`, changing nothing, while the terminal log cannot be
    /// used; outside commissioning with `auth_unavailable`.
    pub fn approve_pairing(&self, id: PairingId) -> Result<(), ServerError> {
        self.shared.approve_pairing(id)
    }

    /// The server's operator refused the pairing: no key is issued.
    pub fn refuse_pairing(&self, id: PairingId) -> Result<(), ServerError> {
        self.shared.refuse_pairing(id)
    }

    /// Changes with every change of the pairings (requests, decisions,
    /// expiries). It carries no data: read [`Self::pairings`].
    pub fn pairing_changes(&self) -> watch::Receiver<u64> {
        self.shared.pairing_changes.subscribe()
    }

    /// Changes with every registration, revocation and subscription opened
    /// or closed, so the server terminal's view can read the list again
    /// (S9b-3b2). It carries no data: read [`Self::terminals`].
    pub fn terminal_changes(&self) -> watch::Receiver<u64> {
        self.shared.lock_terminals().changes()
    }

    /// Changes after every tag placed or removed and every change of the
    /// tag state (#315 T3a), so the terminal's windows can read the tags
    /// again. It carries no data: read [`Self::tags`].
    pub fn tag_changes(&self) -> watch::Receiver<u64> {
        self.shared.tag_changes.subscribe()
    }

    /// Places a tag on an equipment (#315 T1) as `user`, whom the embedding
    /// host checked (design `tagout-operator-identity.md` §4: the in-process
    /// entries take the user, never a default). The request carries what the
    /// caller's host resolved from its applied Project (2026-12-07 owner).
    /// The tag is established under the write gate: after the write holding
    /// it is answered, before every waiting write (S9b-5a, design §6-8).
    /// A host that checks its user again after the wait uses
    /// [`Self::tag_turn`].
    pub async fn place_tag(
        &self,
        caller: &Caller,
        request: &PlaceTag,
        user: &TagUser,
    ) -> Result<EquipmentTag, ServerError> {
        self.tag_turn(caller).await?.place(request, user)
    }

    /// Removes the tag shown to the caller (`tag_changed` if it is not the
    /// equipment's tag any more) as `user`.
    pub async fn remove_tag(
        &self,
        caller: &Caller,
        request: &RemoveTag,
        user: &TagUser,
    ) -> Result<EquipmentTag, ServerError> {
        self.tag_turn(caller).await?.remove(request, user)
    }

    /// The write gate for one tag operation of `caller`: the host checks its
    /// user again once it holds it, then records (§4, the server's PC).
    pub async fn tag_turn(&self, caller: &Caller) -> Result<TagTurn, ServerError> {
        self.shared.tag_turn_of(caller.clone()).await
    }

    /// Relays a write to the Hub (S9b-5a, design §6): the tag-out check,
    /// the relay row and the Hub request under the write gate.
    pub async fn write(
        &self,
        caller: &Caller,
        request: WriteRequest,
    ) -> Result<WriteResult, ServerError> {
        relay::relay_write(Arc::clone(&self.shared), caller, request, None).await
    }

    /// Relays one write of an automation's run (S10b A2-2,
    /// server-automation design §4.12) under the same gate, tag-out check
    /// (by the external name alone) and record as a terminal's write. The
    /// engine calls the same inside the server; this entry is the tests'.
    #[doc(hidden)]
    pub async fn relay_automation_write(
        &self,
        write: AutomationWrite,
    ) -> Result<WriteResult, ServerError> {
        relay::relay_automation_write(Arc::clone(&self.shared), write, None).await
    }

    /// Sets the server's Hub writer (S9b-5b makes it from the server's
    /// write key); `None` refuses writes with `hub_unavailable`. The host
    /// gives it in an Editor as in Runtime (PR-E1, terminal connection
    /// design §7.1 の 5): the server relays with the writer of the record
    /// applied to it, whichever window runs.
    pub fn set_hub_writer(&self, writer: Option<Arc<dyn HubWriter>>) {
        self.shared.hub_writer.set(writer);
        // A handshake waits for it (S10b A2-4).
        self.shared.automation.wake();
    }

    /// Sets where the batch records of the automations go (S10b, stage B).
    /// Without one a definition with a batch record is not applied.
    pub fn set_batch_recorder(&self, recorder: Option<Arc<dyn BatchRecorder>>) {
        self.shared.automation.set_recorder(recorder);
    }

    /// Sets the server's Hub reader (PR-R1; the host makes it from the
    /// stored Hub record of this computer). The Hub generation advances,
    /// and a watch reads the Hub's status every
    /// [`crate::HUB_WATCH_INTERVAL`] on the current Tokio runtime. `None`
    /// answers the Hub queries `hub_no_reader`.
    pub fn set_hub_reader(&self, reader: Option<Arc<dyn HubReader>>) {
        hub_read::set_reader(&self.shared, reader);
        crate::automation::start(&self.shared);
    }

    /// `GET /api/v1/hub/catalog` of the server's terminal.
    pub async fn hub_catalog(&self) -> Result<HubCatalog, ServerError> {
        self.shared.hub_catalog().await
    }

    /// `POST /api/v1/hub/read` of the server's terminal.
    pub async fn hub_read(&self, request: &HubReadRequest) -> Result<HubRead, ServerError> {
        self.shared.hub_read(request).await
    }

    /// Applies the automations of `project_json` (S10b A2-1,
    /// server-automation design §4.2): A1's check, the types against the
    /// Hub's catalog, the reservations of the open executions, then the
    /// ledger with the next revision. `applied_by` is the user the host
    /// checked with `as_admin` (§4 の 13); `project_digest` is kept as
    /// given. Nothing is stored when refused.
    pub async fn apply_automations(
        &self,
        project_json: &str,
        project_digest: &str,
        applied_by: &str,
    ) -> Result<AutomationsApplied, AutomationApplyError> {
        crate::automation::apply::apply(&self.shared, project_json, project_digest, applied_by)
            .await
    }

    /// The first half of [`Self::apply_automations`], which waits for the
    /// Hub and stores nothing: a host asks for its administrator again
    /// between the two, with no lock held over the wait. It does not borrow
    /// the core.
    pub fn prepare_automations(
        &self,
        project_json: String,
        project_digest: String,
    ) -> impl std::future::Future<Output = Result<PreparedAutomations, AutomationApplyError>>
           + Send
           + 'static {
        let shared = Arc::clone(&self.shared);
        async move { crate::automation::apply::prepare(&shared, &project_json, &project_digest).await }
    }

    /// The second half, without a wait: the reservations, then the ledger.
    pub fn store_automations(
        &self,
        prepared: PreparedAutomations,
        applied_by: &str,
    ) -> Result<AutomationsApplied, AutomationApplyError> {
        crate::automation::apply::store(&self.shared, prepared, applied_by)
    }

    /// Tries the batch record `automation_id` of the Project before it is
    /// applied (S10b B4-2): its DB Command and its reads. Nothing is written.
    pub fn try_automation_batch(
        &self,
        project_json: String,
        automation_id: String,
    ) -> impl std::future::Future<Output = Result<crate::BatchTrial, AutomationApplyError>>
           + Send
           + 'static {
        let shared = Arc::clone(&self.shared);
        async move { crate::automation::trial::try_batch(&shared, &project_json, &automation_id).await }
    }

    /// The Datasets the key of the Hub's database may read (S10b B5).
    pub fn datasets(
        &self,
    ) -> impl std::future::Future<Output = Result<Datasets, DatasetError>> + Send + 'static {
        let shared = Arc::clone(&self.shared);
        async move {
            let side = &shared.automation;
            let recorder = side.recorder();
            let registered = || recorder.as_ref().is_some_and(|r| side.records_with(r));
            let source = dataset::Source::of(recorder.as_deref(), &registered)?;
            dataset::names(&source).await
        }
    }

    /// How the list `name` can be asked for.
    pub fn dataset_list(
        &self,
        name: String,
    ) -> impl std::future::Future<Output = Result<DatasetList, DatasetError>> + Send + 'static {
        let shared = Arc::clone(&self.shared);
        async move {
            let side = &shared.automation;
            let recorder = side.recorder();
            let registered = || recorder.as_ref().is_some_and(|r| side.records_with(r));
            let source = dataset::Source::of(recorder.as_deref(), &registered)?;
            dataset::list(&source, &name).await
        }
    }

    /// The page after `cursor`, or the first one.
    pub fn dataset_page(
        &self,
        query: DatasetQuery,
        cursor: Option<DatasetCursor>,
    ) -> impl std::future::Future<Output = Result<DatasetPage, DatasetError>> + Send + 'static {
        let shared = Arc::clone(&self.shared);
        async move {
            let side = &shared.automation;
            let recorder = side.recorder();
            let registered = || recorder.as_ref().is_some_and(|r| side.records_with(r));
            let source = dataset::Source::of(recorder.as_deref(), &registered)?;
            dataset::page(&source, &query, cursor).await
        }
    }

    /// Writes every page as the CSV file `path`, which appears, or replaces
    /// the one there, only when all of it was read.
    pub fn export_dataset(
        &self,
        query: DatasetQuery,
        path: std::path::PathBuf,
        progress: Arc<DatasetExport>,
    ) -> impl std::future::Future<Output = Result<DatasetExported, DatasetError>> + Send + 'static
    {
        let shared = Arc::clone(&self.shared);
        async move {
            let side = &shared.automation;
            let recorder = side.recorder();
            let registered = || recorder.as_ref().is_some_and(|r| side.records_with(r));
            let source = dataset::Source::of(recorder.as_deref(), &registered)?;
            dataset::export(&source, &query, &path, &progress).await
        }
    }

    /// What the screens show of the automations (S10b A3), at one moment.
    pub fn automation_status(&self) -> Result<crate::AutomationStatus, ServerError> {
        crate::automation::status::status(&self.shared)
    }

    /// The applied automations' definition in effect, if any.
    pub fn applied_automations(&self) -> Result<Option<AppliedDefinition>, ServerError> {
        self.shared.automation.lock().current()
    }

    /// The open executions (§4.9), by request tag.
    pub fn open_automation_executions(&self) -> Result<Vec<OpenExecution>, ServerError> {
        self.shared.automation.lock().open_executions()
    }

    /// The newest runs of the automations (§4.8), at most
    /// [`crate::MAX_AUTOMATION_RUN_ROWS`].
    pub fn automation_runs(&self, limit: u32) -> Result<Vec<RunRecord>, ServerError> {
        self.shared.automation.lock().runs(limit)
    }

    /// What a run's batch record sent, or was about to (§4.5); `None` when
    /// the run made no record.
    pub fn automation_batch(&self, run_id: &str) -> Result<Option<BatchRow>, ServerError> {
        self.shared.automation.lock().batch(run_id)
    }

    /// [`Self::automation_batch`] with its run and the name of this server
    /// for the Hub, as the screens show it (S10b B4-3).
    pub fn automation_batch_shown(
        &self,
        run_id: &str,
    ) -> Result<Option<crate::AutomationBatch>, ServerError> {
        let ledger = self.shared.automation.lock();
        let Some((run, batch)) = ledger.batch_of_run(run_id)? else {
            return Ok(None);
        };
        Ok(Some(crate::AutomationBatch {
            source_id: self.service_id().to_string(),
            hub_id: ledger.definition(run.revision)?.map(|made| made.hub_id),
            run,
            batch,
        }))
    }

    /// The kept batches a user can decide about one by one (S10b B4-5).
    pub fn queued_automation_batches(&self) -> Result<crate::QueuedBatches, ServerError> {
        self.shared.automation.lock().queued_batches()
    }

    /// The stopped automations (§4.10).
    pub fn stopped_automations(&self) -> Result<Vec<StoppedAutomation>, ServerError> {
        self.shared.automation.lock().stopped()
    }

    /// Stops an automation of the definition in effect for `user`, whom
    /// the host checked with `as_admin` (S10b A2-3, §4 の 13): no trigger
    /// of it is taken until it is resumed; its run in progress ends by
    /// itself. The stop is kept across restarts and applies.
    pub fn stop_automation(
        &self,
        automation_id: &str,
        user: &str,
    ) -> Result<StoppedAutomation, ServerError> {
        crate::automation::stop(&self.shared, automation_id, user)
    }

    /// Resumes a stopped automation (the host checked the user with
    /// `as_admin`); `false` when it was not stopped. A trigger tag already
    /// on does not start it, and the starts of the last minute still count
    /// against its limit. `confirmed` is what the screen showed; refused
    /// (`invalid_request`) when it is no longer so.
    pub fn resume_automation(
        &self,
        automation_id: &str,
        confirmed: &crate::ResumeConfirmed,
    ) -> Result<bool, ServerError> {
        crate::automation::resume(&self.shared, automation_id, confirmed)
    }

    /// Tries the clean-up of a `clear_failed` execution once more (the host
    /// checked the user with `as_admin`; server-automation design §4.9): 0
    /// is written again to the bit that may be on, and both are read back.
    /// `run_id` is the execution's, as the screen showed it.
    pub fn retry_automation_cleanup(
        &self,
        request_tag: &str,
        run_id: &str,
    ) -> Result<(), ServerError> {
        crate::automation::retry_cleanup(&self.shared, request_tag, run_id)
    }

    /// Sends a held batch again for `user`, whom the host checked with
    /// `as_admin` (S10b B4-4b, batch-record-queue design §3.3), as the three
    /// below. Refused (`invalid_request`) when it is not as `confirmed` any
    /// more, or its columns are not those of the version it would be sent to.
    pub fn resend_automation_batch(
        &self,
        run_id: &str,
        confirmed: &crate::ResendConfirmed,
        user: &str,
    ) -> Result<(), ServerError> {
        crate::automation::decide_batches(&self.shared, user, |ledger| {
            ledger.resend_batch(run_id, confirmed, user)
        })
    }

    /// Gives up a held batch: it is not sent any more. `changes` is as the
    /// screen showed it.
    pub fn drop_automation_batch(
        &self,
        run_id: &str,
        changes: u32,
        user: &str,
    ) -> Result<(), ServerError> {
        crate::automation::decide_batches(&self.shared, user, |ledger| {
            ledger.drop_batch(run_id, changes, user)
        })
    }

    /// Holds a batch that waits, so that the ones after it go on. Refused
    /// while its answer is awaited.
    pub fn hold_automation_batch(
        &self,
        run_id: &str,
        changes: u32,
        user: &str,
    ) -> Result<(), ServerError> {
        crate::automation::decide_batches(&self.shared, user, |ledger| {
            ledger.hold_batch(run_id, changes, user)
        })
    }

    /// Sends the batches kept for an earlier version of a DB Command, and
    /// never sent, to the applied one, which the user confirmed to record to
    /// the same place (§3.2).
    pub fn move_automation_batches(
        &self,
        same: &crate::SameDestination,
        user: &str,
    ) -> Result<crate::BatchesMoved, ServerError> {
        crate::automation::decide_batches(&self.shared, user, |ledger| {
            ledger.move_batches(same, user)
        })
    }

    /// Where the number of the automations' ledger is kept outside the profile
    /// directory (S10b B4-4c, batch-record-queue design §3.6). Given before
    /// [`Self::set_batch_recorder`]: batches are sent once it was compared.
    pub fn use_ledger_numbers(&self, numbers: Arc<dyn crate::LedgerNumberStore>) {
        self.shared.automation.set_ledger_numbers(numbers);
    }

    /// Whether the kept batches are sent, or held back for a restore.
    pub fn batch_sending(&self) -> Result<crate::BatchSending, ServerError> {
        self.shared.automation.batch_sending()
    }

    /// Sends the kept batches again for `user`, whom the host checked with
    /// `as_admin` and who has looked at what the restored ledger holds. `stop`
    /// is the id of the stop the screen showed.
    pub fn resume_batch_sending(&self, stop: &str, user: &str) -> Result<(), ServerError> {
        crate::automation::resume_sending(&self.shared, stop, user)
    }

    /// Replaces the check whether this server executes the automations
    /// (§4.11; tests, and the Hub's redundancy later).
    #[doc(hidden)]
    pub fn set_execution_lease(&self, lease: Arc<dyn crate::ExecutionLease>) {
        self.shared.automation.set_lease(lease);
    }

    /// Follows the applied revision (0 before the first apply).
    pub fn automation_revision(&self) -> watch::Receiver<u64> {
        self.shared.automation.revision()
    }

    /// The newest rows of the relay record, at most
    /// [`crate::MAX_RELAY_RECORD_ROWS`]. An operation of the server's
    /// terminal.
    pub fn write_records(&self, limit: u32) -> Result<Vec<RelayRecord>, ServerError> {
        self.shared.lock_relay().records(limit)
    }

    /// Makes the relay's record steps slow (tests): `before_send` after the
    /// `pending` row, `before_finish` before the row is finished.
    #[doc(hidden)]
    pub fn set_record_delays(&self, before_send: Duration, before_finish: Duration) {
        *self
            .shared
            .record_delays
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = RecordDelays {
            before_send,
            before_finish,
        };
    }

    /// Points the alarm mirror at an alarm server under a new connection id
    /// (tests; the host stores the setting with [`Self::save_alarm_server`]).
    /// Nothing is stored: a restart applies the stored setting again.
    #[doc(hidden)]
    pub fn set_alarm_server(
        &self,
        url: &str,
        fingerprint: Option<CertificateFingerprint>,
        read_key: &str,
    ) -> Result<AlarmConnectionId, ServerError> {
        let invalid = |e: crate::alarm_server::client::AlarmClientError| {
            ServerError::new(ErrorCode::InvalidRequest, e.to_string())
        };
        let target =
            AlarmServerTarget::new(url, fingerprint, ReadKey::new(read_key).map_err(invalid)?)
                .map_err(invalid)?;
        let id = AlarmConnectionId::generate();
        self.set_alarm_connection(Some(AlarmConnection { id, target }));
        Ok(id)
    }

    /// Leaves the alarm server unset (`not_configured`).
    #[doc(hidden)]
    pub fn clear_alarm_server(&self) {
        self.set_alarm_connection(None);
    }

    pub(crate) fn set_alarm_connection(&self, connection: Option<AlarmConnection>) {
        self.shared.set_alarm_connection(connection);
    }

    /// Gives the core the store of the alarm server's read key and applies
    /// the stored alarm setting (#480 P6b-2a): the mirror follows the saved
    /// connection under its connection id. A saved connection whose key is
    /// not in the store runs as `alarm_key_missing` (nothing is sent). A
    /// store that cannot be read runs it as `alarm_key_unreadable` under the
    /// saved id (nothing is sent) and is the error; [`Self::reapply_alarm_server`]
    /// reads the key again. An unreadable file leaves the mirror
    /// `not_configured`. The key store is kept either way.
    pub fn use_alarm_keys(&self, keys: Arc<dyn AlarmKeyStore>) -> Result<(), ServerError> {
        let mut store = self.shared.open_alarm_store()?;
        store.keys = Some(keys.clone());
        self.apply_saved_alarm_server(keys.as_ref(), false)
    }

    /// Reads the saved alarm setting and its read key again and applies
    /// them under the saved connection id (#480 P6b-2a review): for a key
    /// that could not be read at startup, once the credential store is
    /// back. Takes no new id and writes nothing. A mirror already running
    /// the saved id with its key is left as it is. A key still unreadable
    /// keeps `alarm_key_unreadable` and is the error; one not stored is
    /// `alarm_key_missing`.
    pub fn reapply_alarm_server(&self) -> Result<(), ServerError> {
        let store = self.shared.open_alarm_store()?;
        let keys = store_keys(&store)?.clone();
        self.apply_saved_alarm_server(keys.as_ref(), true)
    }

    /// Applies the saved connection with its key (the caller holds the
    /// alarm store). `keep_running`: leave a mirror that already runs the
    /// saved id with a key.
    fn apply_saved_alarm_server(
        &self,
        keys: &dyn AlarmKeyStore,
        keep_running: bool,
    ) -> Result<(), ServerError> {
        let setting = alarm_setting::load(self.shared.profile.dir())?;
        self.shared.set_alarm_source(setting.source);
        let Some(server) = setting.server else {
            return Ok(());
        };
        if keep_running {
            if let Some(now) = self.shared.alarm_connection() {
                if now.id == server.connection_id && now.target.read_key_absent().is_none() {
                    return Ok(());
                }
            }
        }
        let (key, unreadable) = match keys.get(server.connection_id) {
            Ok(Some(key)) => (
                ReadKey::new(key.expose()).map_err(alarm_setting_invalid)?,
                None,
            ),
            Ok(None) => (ReadKey::missing(), None),
            Err(error) => (ReadKey::unreadable(), Some(error)),
        };
        let target = AlarmServerTarget::new(&server.url, server.certificate_fingerprint, key)
            .map_err(alarm_setting_invalid)?;
        self.set_alarm_connection(Some(AlarmConnection {
            id: server.connection_id,
            target,
        }));
        match unreadable {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    /// The stored alarm setting and whether its read key is stored; never
    /// the key (#480 P6b-2a).
    pub fn alarm_setting(&self) -> Result<AlarmSettingView, ServerError> {
        let store = self.shared.open_alarm_store()?;
        let setting = alarm_setting::load(self.shared.profile.dir())?;
        Ok(view_of(&store, setting))
    }

    /// Saves the alarm server's connection (#480 P6b-2a, alarm design
    /// §3.3, §3.4) and switches the mirror to it at once. The URL follows
    /// the route rules (`http` to a loopback address only; `https` with
    /// the certificate's fingerprint; an IP address, not a name). The read
    /// key is required on every save: the save takes a new connection id,
    /// and the key is stored under it before the file names it; the old
    /// id's key is deleted after. Nothing changes on an error.
    pub fn save_alarm_server(
        &self,
        url: &str,
        fingerprint: Option<CertificateFingerprint>,
        read_key: &str,
    ) -> Result<AlarmSettingView, ServerError> {
        let store = self.shared.open_alarm_store()?;
        let keys = store_keys(&store)?;
        let url = url.trim();
        let key = ReadKey::new(read_key).map_err(alarm_setting_invalid)?;
        let target =
            AlarmServerTarget::new(url, fingerprint, key).map_err(alarm_setting_invalid)?;
        let dir = self.shared.profile.dir();
        let old = alarm_setting::load(dir)?;
        let id = AlarmConnectionId::generate();
        keys.set(id, &StoredReadKey::new(read_key))?;
        let setting = AlarmSetting {
            source: old.source,
            server: Some(AlarmServerSetting {
                url: url.to_owned(),
                certificate_fingerprint: target.fingerprint(),
                connection_id: id,
            }),
        };
        if let Err(error) = alarm_setting::save(dir, &setting) {
            let _ = keys.delete(id);
            return Err(error);
        }
        self.set_alarm_connection(Some(AlarmConnection { id, target }));
        if let Some(old) = old.server {
            // A key left behind (the store refused) names an id no setting
            // uses any more; it is never read again.
            let _ = keys.delete(old.connection_id);
        }
        // From here the setting is committed: the answer is what was written
        // (the key was stored just above), never a re-read that could fail.
        Ok(AlarmSettingView {
            alarm_source: setting.source,
            server: setting.server,
            key_stored: Some(true),
        })
    }

    /// Removes the alarm server's connection and its read key; the mirror
    /// becomes `not_configured`. The alarm source is kept.
    pub fn remove_alarm_server(&self) -> Result<AlarmSettingView, ServerError> {
        let store = self.shared.open_alarm_store()?;
        let dir = self.shared.profile.dir();
        let old = alarm_setting::load(dir)?;
        let setting = AlarmSetting {
            source: old.source,
            server: None,
        };
        alarm_setting::save(dir, &setting)?;
        self.set_alarm_connection(None);
        if let (Some(old), Some(keys)) = (old.server, store.keys.as_ref()) {
            let _ = keys.delete(old.connection_id);
        }
        Ok(AlarmSettingView {
            alarm_source: setting.source,
            server: None,
            key_stored: Some(false),
        })
    }

    /// Stores the alarm source (design §7). The connection, its id and its
    /// key are kept. P6b-2a only stores and reports it; the provisional
    /// Engine follows it from P6b-5.
    pub fn set_alarm_source(&self, source: AlarmSource) -> Result<AlarmSettingView, ServerError> {
        let store = self.shared.open_alarm_store()?;
        let dir = self.shared.profile.dir();
        let mut setting = alarm_setting::load(dir)?;
        setting.source = source;
        alarm_setting::save(dir, &setting)?;
        self.shared.set_alarm_source(source);
        // Committed: a key store that cannot be read now makes the key's
        // state unknown (`keyStored: null`), not the call a failure.
        Ok(view_of(&store, setting))
    }

    /// The embedding host's provisional-Engine gate (#480 P6b-5c, design
    /// §5.1): every terminal's alarm subscription gets it in the mirror's
    /// state, a change as a new state. `None`: no gate (not checked yet).
    /// Status only; nothing is stored.
    pub fn set_provisional_gate(&self, gate: Option<ProvisionalGateStatus>) {
        self.shared.set_provisional_gate(gate);
    }

    /// Relays one request of a person's alarm server session under the
    /// alarm connection `connection_id` (#480 P6b-1b-2b, alarm design
    /// §3.3): `alarm_connection_changed` before anything is sent when it is
    /// not the current one. The ACK, definitions `PUT`, takeover and logout
    /// relays (P6b-3/4) go through it; until then, tests call it.
    #[doc(hidden)]
    pub async fn relay_alarm_session(
        &self,
        connection_id: AlarmConnectionId,
        method: &str,
        path: &str,
        token: &AlarmSessionToken,
        body: Option<Vec<u8>>,
    ) -> Result<AlarmRelayed, ServerError> {
        let method = reqwest::Method::from_bytes(method.as_bytes())
            .map_err(|_| ServerError::new(ErrorCode::InvalidRequest, "not an HTTP method"))?;
        crate::alarm_server::relay::relay_with_session(
            &self.shared,
            connection_id,
            method,
            path,
            token,
            body,
        )
        .await
    }

    /// Restarts the alarm mirror keeping `events` events per subscriber
    /// (tests: a short buffer makes a terminal fall behind). Ends the
    /// alarm subscriptions of now; call it before subscribing.
    #[doc(hidden)]
    pub fn set_alarm_buffer(&self, events: usize) {
        self.shared.set_alarm_buffer(events);
    }

    /// Makes each alarm stream opened over HTTP from now wait `hold` before
    /// it forwards its first frame (tests: a terminal that does not read;
    /// `Duration::ZERO` for none).
    #[doc(hidden)]
    pub fn set_alarm_forward_hold(&self, hold: Duration) {
        self.shared.lock_alarms().forward_hold = hold;
    }

    /// Tag operations and writes waiting for the write gate now (tests).
    #[doc(hidden)]
    pub fn write_gate_waiting(&self) -> (usize, usize) {
        self.shared.write_gate.waiting()
    }

    /// The tags placed now and whether they can be trusted. Reading needs
    /// no permission.
    pub fn tags(&self) -> Result<TagList, ServerError> {
        self.shared.tag_list()
    }

    /// Whether a write to `target` of `equipment_id` in `project_id` may be
    /// sent: `tagged_out` with the tag, or `tag_unknown` while the tags
    /// cannot be trusted. The relay of writes (S9b-5) asks it under the
    /// write exclusion.
    pub fn check_write(
        &self,
        project_id: &str,
        equipment_id: &str,
        target: &str,
    ) -> Result<WriteCheck, ServerError> {
        self.shared.check_write(&CheckWrite {
            project_id: project_id.to_owned(),
            equipment_id: equipment_id.to_owned(),
            target: target.to_owned(),
        })
    }

    /// Records that the tags were reconciled with the site after they were
    /// lost or restored; writes are checked again from now on. An operation
    /// of the server's terminal.
    /// `user` is the operator the host checked, or
    /// [`TagUser::unauthenticated`] when nobody had to log in.
    pub fn confirm_tagout_reconciled(&self, note: &str, user: &TagUser) -> Result<(), ServerError> {
        self.shared.confirm_tagout_reconciled(note, user)
    }

    /// The restore entry (#490 owner): the profile is restored (or about
    /// to be) from a backup. Writes are answered `tag_unknown` from now on
    /// and after every restart until [`Self::confirm_tagout_reconciled`].
    /// An operation of the server's terminal, allowed in any phase. Like a
    /// tag operation it runs under the write gate (after the write holding
    /// it is answered, before every waiting write), so once it returns no
    /// write starts a Hub request (#505 Codex).
    pub async fn mark_tagout_restore(&self) -> Result<TagoutState, ServerError> {
        self.tagout_restore_turn().await.mark()
    }

    /// The wait of [`Self::mark_tagout_restore`] apart from its change: the
    /// write holding the gate may wait for its Hub. No write starts until
    /// the turn is dropped.
    pub async fn tagout_restore_turn(&self) -> TagoutRestoreTurn {
        TagoutRestoreTurn {
            _pass: self.shared.tag_turn().await,
            shared: Arc::clone(&self.shared),
        }
    }

    /// The newest `limit` rows of the tag history, at most
    /// [`MAX_TAG_HISTORY_ROWS`] (`invalid_request` above it).
    pub fn tag_history(&self, limit: u32) -> Result<Vec<TagEvent>, ServerError> {
        self.shared.tag_history(limit)
    }

    /// Records where the host listens, for `status.listen`.
    pub fn set_listen(&self, urls: Vec<String>) {
        *self.shared.listen.lock().unwrap_or_else(|e| e.into_inner()) = urls;
    }

    /// Local configuration only. A read error must never grant anonymous access.
    pub fn browser_mode(&self) -> Result<crate::BrowserMode, ServerError> {
        self.shared.browser_mode()
    }

    pub fn set_browser_mode(
        &self,
        service: ServiceId,
        mode: crate::BrowserMode,
    ) -> Result<(), ServerError> {
        self.shared.commissioning_only()?;
        let _lan = self.shared.open_lan()?;
        if service != self.service_id() {
            return Err(ServerError::new(ErrorCode::WrongService, "server changed"));
        }
        crate::browser_mode::save(self.shared.profile.dir(), service, mode)?;
        self.shared.browser_revision.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    /// The LAN listener's setting (off unless enabled, design §3-5).
    pub fn lan_listen(&self) -> Result<LanListen, ServerError> {
        self.shared.lan_listen()
    }

    /// Stores the LAN listener's setting for the next bind of
    /// [`crate::LanListener`]; a listener already bound keeps listening
    /// until the host drops it. Enabling makes the self-signed certificate
    /// first when the profile has none, so an enabled setting always has
    /// one. Returns the certificate's fingerprint when enabled.
    ///
    /// Only the commissioning phase changes it: in operation it is
    /// `auth_unavailable` until authentication resumes (design §3-5).
    pub fn set_lan_listen(
        &self,
        setting: LanListen,
    ) -> Result<Option<CertificateFingerprint>, ServerError> {
        self.shared.set_lan_listen(setting)
    }

    /// The fingerprint of the LAN certificate, `None` while the profile has
    /// none (the LAN listener was never enabled). Shown on the server's
    /// terminal for the terminals' settings (design §5.1).
    pub fn lan_certificate_fingerprint(
        &self,
    ) -> Result<Option<CertificateFingerprint>, ServerError> {
        self.shared.lan_certificate_fingerprint()
    }

    /// Makes a new LAN certificate in place of the old one and returns its
    /// fingerprint. LAN connections made with the old certificate are cut,
    /// and terminals refuse the server (`certificate_mismatch`) until their
    /// setting holds the new fingerprint (design §5.1). Commissioning only,
    /// like [`Self::set_lan_listen`].
    pub fn regenerate_lan_certificate(&self) -> Result<CertificateFingerprint, ServerError> {
        self.shared.regenerate_lan_certificate()
    }

    /// What a browser's computer needs to trust this server (design §6),
    /// `None` before the LAN listener first ran. An unusable CA is an error
    /// here only: the native terminals do not depend on it.
    pub fn browser_access(&self) -> Result<Option<BrowserAccess>, ServerError> {
        self.shared.browser_access()
    }

    /// Makes a new browser CA in place of the old one. Every LAN connection is
    /// cut; browsers refuse the server until the new CA is installed on their
    /// computers, while the native terminals reconnect by themselves.
    /// Commissioning only, like [`Self::set_lan_listen`].
    pub fn regenerate_browser_ca(&self) -> Result<BrowserAccess, ServerError> {
        self.shared.regenerate_browser_ca()
    }

    pub(crate) fn shared(&self) -> Arc<Shared> {
        Arc::clone(&self.shared)
    }

    /// A client for terminals embedded in this process.
    pub fn client(&self) -> InProcessClient {
        InProcessClient::new(Arc::clone(&self.shared))
    }

    /// Stops the core: clients get `server_stopped`, subscriptions end, and
    /// the profile is released for the next start.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.shared.stopped.store(true, Ordering::SeqCst);
        self.shared.lock_live().take();
        // Waits for a registry update in progress to be stored, and refuses
        // later ones, before the profile is released for the next start
        // (#485 owner).
        self.shared.lock_desk().close();
        self.shared.lock_terminals().close();
        self.shared.lock_tagout().close();
        self.shared.lock_relay().close();
        self.shared.automation.close();
        self.shared.hub.close();
        self.shared.values.close();
        self.shared.close_alarms();
        self.shared.lock_alarm_store().closed = true;
        self.shared.lock_lan().closed = true;
        self.lock.take();
    }
}

fn alarm_setting_invalid(e: crate::alarm_server::client::AlarmClientError) -> ServerError {
    ServerError::new(ErrorCode::InvalidSetting, e.to_string())
}

fn store_keys(store: &AlarmStore) -> Result<&Arc<dyn AlarmKeyStore>, ServerError> {
    store.keys.as_ref().ok_or_else(|| {
        ServerError::new(
            ErrorCode::StorageFailed,
            "no credential store for the alarm server's read key",
        )
    })
}

/// The view of a stored setting. A key store that cannot be read makes the
/// key's state unknown (`None`) rather than the view an error: the setting
/// itself was read (or written) already.
fn view_of(store: &AlarmStore, setting: AlarmSetting) -> AlarmSettingView {
    let key_stored = match (&setting.server, store.keys.as_ref()) {
        (Some(server), Some(keys)) => keys.get(server.connection_id).ok().map(|k| k.is_some()),
        _ => Some(false),
    };
    AlarmSettingView {
        alarm_source: setting.source,
        server: setting.server,
        key_stored,
    }
}

impl Drop for ServerCore {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl Shared {
    fn lock_live(&self) -> MutexGuard<'_, Option<Live>> {
        // The state stays consistent under a poisoned lock: every update is a
        // single assignment after the fallible work.
        self.live.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn lock_terminals(&self) -> MutexGuard<'_, Registry> {
        // Every registry update restores its previous value when storing fails.
        self.terminals.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The registry, unless the core has stopped. The check and the update
    /// are under the same lock as the stop's close, so no update is stored
    /// after the profile's exclusion is released.
    fn open_terminals(&self) -> Result<MutexGuard<'_, Registry>, ServerError> {
        let registry = self.lock_terminals();
        if registry.is_closed() {
            return Err(ServerError::stopped());
        }
        Ok(registry)
    }

    fn lock_desk(&self) -> MutexGuard<'_, Desk> {
        // A registration or revocation restores the registry when storing
        // fails; the pairings change by single assignments.
        self.desk.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn open_desk(&self) -> Result<MutexGuard<'_, Desk>, ServerError> {
        self.running()?;
        Ok(self.lock_desk())
    }

    fn pairing_changed(&self) {
        self.pairing_changes.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// Approving and refusing follow the phase like registering and
    /// revoking (design §5.4.6): commissioning only until authentication
    /// resumes.
    fn pairing_phase(&self) -> Result<(), ServerError> {
        match self.phase() {
            ServerPhase::Commissioning => Ok(()),
            ServerPhase::Operational => Err(ServerError::new(
                ErrorCode::AuthUnavailable,
                "pairings are approved only during commissioning until authentication resumes",
            )),
        }
    }

    fn revoke_terminal(&self, id: TerminalId) -> Result<crate::Revocation, ServerError> {
        let mut desk = self.open_desk()?;
        let mut registry = self.open_terminals()?;
        let result = desk.book.revoke(&mut registry, id);
        if !registry.is_active(id) {
            self.ack_access.forget(id);
        }
        result
    }

    fn pairings(&self) -> Result<Vec<PendingPairing>, ServerError> {
        let mut desk = self.open_desk()?;
        let registry = self.open_terminals()?;
        let list = desk.pairings.list(Instant::now(), &registry);
        desk.flush();
        Ok(list)
    }

    fn approve_pairing(&self, id: PairingId) -> Result<(), ServerError> {
        self.pairing_phase()?;
        let result = {
            let mut desk = self.open_desk()?;
            let mut registry = self.open_terminals()?;
            desk.approve(&mut registry, id, Instant::now())
        };
        self.pairing_changed();
        result
    }

    fn refuse_pairing(&self, id: PairingId) -> Result<(), ServerError> {
        self.pairing_phase()?;
        let result = self.open_desk()?.refuse(id, Instant::now());
        self.pairing_changed();
        result
    }

    /// `POST /api/v1/pairings`. On loopback the peer is this computer and
    /// the fingerprint is zero (未決 5.4.11 の 7); on the LAN the peer is
    /// the TCP peer and the fingerprint is the LAN certificate's.
    pub(crate) fn start_pairing(
        self: &Arc<Self>,
        route: PairingRoute,
        request: &PairingStart,
    ) -> Result<PairingStarted, ServerError> {
        if !matches!(route, PairingRoute::Browser(_))
            && request.terminal_name.trim_start().starts_with("[Web]")
        {
            return Err(ServerError::new(
                ErrorCode::InvalidRequest,
                "reserved browser terminal prefix",
            ));
        }
        let peer = match route {
            PairingRoute::Loopback => Peer {
                browser: false,
                addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
                fingerprint: LOOPBACK_FINGERPRINT,
            },
            PairingRoute::Lan(addr) | PairingRoute::Browser(addr) => Peer {
                browser: matches!(route, PairingRoute::Browser(_)),
                addr,
                fingerprint: *self
                    .lan_certificate_fingerprint()?
                    .ok_or_else(|| {
                        ServerError::new(ErrorCode::Internal, "the LAN listener has no certificate")
                    })?
                    .as_bytes(),
            },
        };
        let service_id = self.profile.service_id();
        let started = self
            .open_desk()?
            .start(peer, service_id, request, Instant::now());
        self.pairing_changed();
        let started = started?;
        self.ensure_sweeper();
        Ok(PairingStarted {
            pairing_id: started.id,
            pairing_token: started.token,
            server_nonce: PairingBytes(started.server_nonce),
            service_id,
            server_name: crate::advertise::default_server_name(),
            expires_in_secs: PAIRING_LIFETIME.as_secs(),
        })
    }

    pub(crate) fn reveal_pairing(
        &self,
        id: PairingId,
        token: &str,
        reveal: &PairingReveal,
    ) -> Result<PairingStatus, ServerError> {
        let status = self
            .open_desk()?
            .reveal(id, token, &reveal.terminal_nonce.0, Instant::now());
        self.pairing_changed();
        status
    }

    pub(crate) fn pairing_status(
        &self,
        id: PairingId,
        token: &str,
    ) -> Result<PairingStatus, ServerError> {
        self.open_desk()?.status(id, token, Instant::now())
    }

    pub(crate) fn confirm_pairing(
        &self,
        id: PairingId,
        token: &str,
    ) -> Result<PairingStatus, ServerError> {
        let status = {
            let mut desk = self.open_desk()?;
            let mut registry = self.open_terminals()?;
            desk.confirm(&mut registry, id, token, Instant::now())
        };
        self.pairing_changed();
        status
    }

    pub(crate) fn cancel_pairing(
        &self,
        id: PairingId,
        token: &str,
    ) -> Result<PairingStatus, ServerError> {
        let status = self.open_desk()?.cancel(id, token, Instant::now());
        self.pairing_changed();
        status
    }

    /// Runs the task that expires the pairings on time and bumps
    /// `pairing_changes`, until no pairing is left. Outside a Tokio runtime
    /// the pairings still expire when next read.
    fn ensure_sweeper(self: &Arc<Self>) {
        if self.sweeping.swap(true, Ordering::SeqCst) {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            self.sweeping.store(false, Ordering::SeqCst);
            return;
        };
        let weak = Arc::downgrade(self);
        runtime.spawn(async move {
            loop {
                let next = {
                    let Some(shared) = weak.upgrade() else { return };
                    let desk = shared.lock_desk();
                    match desk.pairings.next_deadline() {
                        Some(next) => next,
                        None => {
                            // Under the desk's lock: a pairing added later
                            // starts the task again.
                            shared.sweeping.store(false, Ordering::SeqCst);
                            return;
                        }
                    }
                };
                tokio::time::sleep_until(tokio::time::Instant::from_std(next)).await;
                let Some(shared) = weak.upgrade() else { return };
                if shared.running().is_err() {
                    return;
                }
                shared.lock_desk().sweep(Instant::now());
                shared.pairing_changed();
            }
        });
    }

    pub(crate) fn browser_terminal(&self, key: &str) -> Result<(TerminalId, String), ServerError> {
        self.open_terminals()?.authenticate_browser(key)
    }

    pub(crate) fn browser_mode(&self) -> Result<crate::BrowserMode, ServerError> {
        Ok(self.browser_policy()?.0)
    }

    pub(crate) fn browser_policy(&self) -> Result<(crate::BrowserMode, u64), ServerError> {
        let _lan = self.open_lan()?;
        Ok((
            crate::browser_mode::load(self.profile.dir(), self.profile.service_id())?,
            self.browser_revision.load(Ordering::Relaxed),
        ))
    }

    /// The display language of one verified person, after storing `change`
    /// when given (`None` inside removes it). The profile's setting lock keeps
    /// two people's saves from losing one.
    pub(crate) fn change_person_locale(
        &self,
        issuer: &str,
        sub: &str,
        change: Option<Option<DisplayLocale>>,
    ) -> Result<Option<DisplayLocale>, ServerError> {
        #[cfg(test)]
        if change.is_some() {
            person_locale::held::pass(self.profile.dir());
        }
        let _lan = self.open_lan()?;
        let (dir, service) = (self.profile.dir(), self.profile.service_id());
        if let Some(locale) = change {
            person_locale::set(dir, service, issuer, sub, locale)?;
        }
        person_locale::get(dir, service, issuer, sub)
    }

    /// For the browser's diagram: why there is no snapshot, not only that there is none.
    pub(crate) fn browser_alarm_display(
        &self,
    ) -> Result<Option<(crate::MirrorStatus, Option<crate::MirrorSnapshot>)>, ServerError> {
        self.running()?;
        Ok(self
            .alarm_mirror()?
            .mirror
            .as_ref()
            .map(|m| m.status_and_current_snapshot()))
    }

    pub(crate) fn browser_alarms(&self) -> Result<Option<crate::MirrorSnapshot>, ServerError> {
        self.running()?;
        Ok(self
            .alarm_mirror()?
            .mirror
            .as_ref()
            .and_then(|m| m.current_snapshot()))
    }

    pub(crate) fn authenticate(&self, key: &str) -> Result<TerminalId, ServerError> {
        self.open_terminals()?.authenticate(key)
    }

    pub(crate) fn is_active_terminal(&self, id: TerminalId) -> bool {
        self.lock_terminals().is_active(id)
    }

    pub(crate) fn embedded_ack_name(&self) -> String {
        let name = std::env::var("COMPUTERNAME")
            .ok()
            .filter(|s| {
                !s.is_empty()
                    && s.len() <= 40
                    && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
            .unwrap_or_else(|| self.profile.service_id().to_string());
        format!("SCADA server {name}")
    }

    pub(crate) fn ack_terminal(&self, id: TerminalId) -> Result<String, ServerError> {
        self.open_terminals()?
            .list()
            .into_iter()
            .find(|t| t.id == id && t.revoked_at_ms.is_none() && t.connections > 0)
            .map(|t| t.name)
            .ok_or_else(crate::terminals::unknown_terminal)
    }

    pub(crate) fn connect_terminal(&self, id: TerminalId) {
        self.lock_terminals().connect(id);
    }

    pub(crate) fn disconnect_terminal(&self, id: TerminalId) {
        let mut registry = self.lock_terminals();
        registry.disconnect(id);
        if self.ack_access.enabled()
            && !registry
                .list()
                .iter()
                .any(|t| t.id == id && t.connections > 0)
        {
            self.ack_access.forget(id);
        }
    }

    pub(crate) fn revocations(&self) -> watch::Receiver<u64> {
        self.lock_terminals().revocations()
    }

    /// The server's phase. Until the server's settings hold one, it is
    /// always commissioning (design §3-7).
    fn phase(&self) -> ServerPhase {
        #[cfg(test)]
        if OPERATIONAL_FOR_TESTS.with(std::cell::Cell::get) {
            return ServerPhase::Operational;
        }
        ServerPhase::Commissioning
    }

    /// Refuses a change of the server's settings outside commissioning:
    /// until authentication resumes, operation has no administrator to
    /// allow it (design §3-5).
    fn commissioning_only(&self) -> Result<(), ServerError> {
        match self.phase() {
            ServerPhase::Commissioning => Ok(()),
            ServerPhase::Operational => Err(ServerError::new(
                ErrorCode::AuthUnavailable,
                "the LAN listener and its certificate change only during commissioning",
            )),
        }
    }

    fn lock_lan(&self) -> MutexGuard<'_, LanState> {
        self.lan.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn open_lan(&self) -> Result<MutexGuard<'_, LanState>, ServerError> {
        let lan = self.lock_lan();
        if lan.closed {
            return Err(ServerError::stopped());
        }
        Ok(lan)
    }

    /// The cached identity, loaded from the profile on first use.
    fn lan_identity<'a>(
        &self,
        lan: &'a mut LanState,
        create: bool,
    ) -> Result<Option<&'a ServerIdentity>, ServerError> {
        if lan.identity.is_none() {
            lan.identity = if create {
                Some(ServerIdentity::load_or_create(self.profile.dir())?)
            } else {
                ServerIdentity::load(self.profile.dir())?
            };
        }
        Ok(lan.identity.as_ref())
    }

    pub(crate) fn lan_listen(&self) -> Result<LanListen, ServerError> {
        let _lan = self.open_lan()?;
        lan::load(self.profile.dir())
    }

    fn set_lan_listen(
        &self,
        setting: LanListen,
    ) -> Result<Option<CertificateFingerprint>, ServerError> {
        self.commissioning_only()?;
        let mut lan = self.open_lan()?;
        let fingerprint = if setting.enabled {
            self.lan_identity(&mut lan, true)?
                .map(ServerIdentity::fingerprint)
        } else {
            None
        };
        lan::save(self.profile.dir(), &setting)?;
        Ok(fingerprint)
    }

    pub(crate) fn lan_certificate_fingerprint(
        &self,
    ) -> Result<Option<CertificateFingerprint>, ServerError> {
        let mut lan = self.open_lan()?;
        Ok(self
            .lan_identity(&mut lan, false)?
            .map(ServerIdentity::fingerprint))
    }

    fn regenerate_lan_certificate(&self) -> Result<CertificateFingerprint, ServerError> {
        self.commissioning_only()?;
        let mut lan = self.open_lan()?;
        // Forget the old one first: if the new one cannot be stored, the
        // file is reloaded rather than trusted from memory.
        lan.identity = None;
        lan.tls = None;
        let identity = ServerIdentity::replace(self.profile.dir())?;
        let fingerprint = identity.fingerprint();
        lan.identity = Some(identity);
        // Announced before the lock is released, so a connection whose TLS
        // config was taken under the lock always sees this replacement
        // (#496 owner, Codex).
        self.certificate_changes.send_modify(|n| *n += 1);
        drop(lan);
        Ok(fingerprint)
    }

    fn browser_leaf(
        &self,
        lan: &mut LanState,
        now: OffsetDateTime,
    ) -> Result<BrowserLeaf, ServerError> {
        if lan.browser_ca.is_none() {
            let host = lan_host_name(self.profile.service_id());
            lan.browser_ca = Some(BrowserCa::load_or_create(self.profile.dir(), &host, now)?);
        }
        match &lan.browser_ca {
            Some(ca) => ca.issue(now),
            None => Err(ServerError::new(ErrorCode::Internal, "no browser CA")),
        }
    }

    fn browser_access(&self) -> Result<Option<BrowserAccess>, ServerError> {
        let mut lan = self.open_lan()?;
        if let Some(error) = &lan.browser_error {
            return Err(error.clone());
        }
        if lan.browser_ca.is_none() {
            let host = lan_host_name(self.profile.service_id());
            lan.browser_ca = BrowserCa::load(self.profile.dir(), &host)?;
        }
        Ok(lan.browser_ca.as_ref().map(BrowserCa::access))
    }

    fn regenerate_browser_ca(&self) -> Result<BrowserAccess, ServerError> {
        self.commissioning_only()?;
        let mut lan = self.open_lan()?;
        lan.tls = None;
        lan.browser_ca = None;
        lan.browser_leaf = None;
        lan.browser_error = None;
        let host = lan_host_name(self.profile.service_id());
        let ca = BrowserCa::replace(self.profile.dir(), &host, OffsetDateTime::now_utc())?;
        let access = ca.access();
        lan.browser_ca = Some(ca);
        // Before the lock is released, as in `regenerate_lan_certificate`.
        self.certificate_changes.send_modify(|n| *n += 1);
        drop(lan);
        Ok(access)
    }

    /// The TLS config of a new LAN connection (the current certificate, made
    /// now if the profile has none) and a watcher of the certificate that
    /// has already seen this one: it changes when this certificate is
    /// replaced.
    ///
    /// Both are taken under the lock that the replacement holds while it
    /// swaps the certificate and announces it, so the watcher is of the
    /// config's generation: a replacement cannot fall between them and
    /// leave an old-certificate connection uncut (#496 owner, Codex).
    pub(crate) fn lan_tls_config(
        &self,
    ) -> Result<(Arc<rustls::ServerConfig>, watch::Receiver<u64>), ServerError> {
        let mut lan = self.open_lan()?;
        let mut certificates = self.certificate_changes.subscribe();
        certificates.borrow_and_update();
        let now = OffsetDateTime::now_utc();
        if let Some(tls) = &lan.tls {
            if lan.browser_leaf.as_ref().is_none_or(|l| l.is_fresh(now)) {
                return Ok((Arc::clone(tls), certificates));
            }
        }
        // A renewed browser certificate cuts nothing: the old one is still
        // valid for the connections made with it.
        let browser = match self.browser_leaf(&mut lan, now) {
            Ok(leaf) => {
                let key = Arc::clone(&leaf.key);
                lan.browser_leaf = Some(leaf);
                lan.browser_error = None;
                Some((lan_host_name(self.profile.service_id()), key))
            }
            Err(error) => {
                lan.browser_leaf = None;
                lan.browser_error = Some(error);
                None
            }
        };
        let tls = self
            .lan_identity(&mut lan, true)?
            .ok_or_else(|| ServerError::new(ErrorCode::Internal, "no LAN certificate"))?
            .server_config(browser)?;
        lan.tls = Some(Arc::clone(&tls));
        Ok((tls, certificates))
    }

    pub(crate) fn add_listen(&self, url: &str) {
        self.listen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(url.to_owned());
    }

    pub(crate) fn remove_listen(&self, url: &str) {
        self.listen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|u| u != url);
    }

    fn lock_tagout(&self) -> MutexGuard<'_, Tagout> {
        // Every change is one database transaction; the memory follows only
        // a commit.
        self.tagout.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn open_tagout(&self) -> Result<MutexGuard<'_, Tagout>, ServerError> {
        let tagout = self.lock_tagout();
        if self.stopped.load(Ordering::SeqCst) {
            return Err(ServerError::stopped());
        }
        Ok(tagout)
    }

    /// The terminal a caller is recorded as. A registered terminal must be
    /// active.
    pub(crate) fn tag_terminal(&self, caller: &Caller) -> Result<TagTerminal, ServerError> {
        match caller {
            Caller::Embedded => Ok(TagTerminal {
                id: None,
                name: EMBEDDED_TERMINAL_NAME.to_owned(),
            }),
            Caller::Terminal(id) => {
                let registry = self.open_terminals()?;
                registry
                    .list()
                    .into_iter()
                    .find(|t| t.id == *id && t.revoked_at_ms.is_none())
                    .map(|t| TagTerminal {
                        id: Some(t.id),
                        name: t.name,
                    })
                    .ok_or_else(crate::terminals::unknown_terminal)
            }
        }
    }

    pub(crate) fn write_gate(&self) -> &Arc<WriteGate> {
        &self.write_gate
    }

    pub(crate) fn hub_writer(&self) -> Option<Arc<dyn HubWriter>> {
        self.hub_writer.get()
    }

    pub(crate) fn section_bound(&self) -> Duration {
        self.write_section_bound
    }

    pub(crate) fn record_delays(&self) -> RecordDelays {
        *self.record_delays.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn lock_relay(&self) -> MutexGuard<'_, RelayLog> {
        self.relay.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `server_stopped` once the core is stopped.
    pub(crate) fn running(&self) -> Result<(), ServerError> {
        if self.stopped.load(Ordering::SeqCst) {
            return Err(ServerError::stopped());
        }
        Ok(())
    }

    /// The write gate for a tag operation: after the write holding it,
    /// before every waiting write (design §6-8).
    pub(crate) async fn tag_turn(&self) -> GatePass {
        self.write_gate.enter(Turn::Tag).await
    }

    pub(crate) fn tag_list(&self) -> Result<TagList, ServerError> {
        self.open_tagout()?.list()
    }

    pub(crate) fn check_write(&self, request: &CheckWrite) -> Result<WriteCheck, ServerError> {
        self.open_tagout()?
            .check_write(&request.project_id, &request.equipment_id, &request.target)
    }

    pub(crate) fn check_target(&self, target: &str) -> Result<WriteCheck, ServerError> {
        self.open_tagout()?.check_target(target)
    }

    pub(crate) fn tag_history(&self, limit: u32) -> Result<Vec<TagEvent>, ServerError> {
        if limit > MAX_TAG_HISTORY_ROWS {
            return Err(ServerError::new(
                ErrorCode::InvalidRequest,
                format!("limit {limit} is above {MAX_TAG_HISTORY_ROWS}"),
            ));
        }
        self.open_tagout()?.history(limit)
    }

    /// The caller holds the write gate ([`TagoutRestoreTurn`]).
    fn mark_tagout_restore(&self) -> Result<TagoutState, ServerError> {
        let mut tagout = self.open_tagout()?;
        tagout.mark_restore()?;
        let state = tagout.state().clone();
        let _ = self.change(StateChange::Tagout {
            tagout: state.clone(),
        });
        Ok(state)
    }

    fn confirm_tagout_reconciled(&self, note: &str, user: &TagUser) -> Result<(), ServerError> {
        let terminal = self.tag_terminal(&Caller::Embedded)?;
        let mut tagout = self.open_tagout()?;
        tagout.confirm_reconciled(note, user, self.phase(), &terminal)?;
        let _ = self.change(StateChange::Tagout {
            tagout: tagout.state().clone(),
        });
        Ok(())
    }

    pub(crate) fn status(&self) -> Result<StatusResponse, ServerError> {
        if self.lock_live().is_none() {
            return Err(ServerError::stopped());
        }
        Ok(StatusResponse {
            service_id: self.profile.service_id(),
            instance_id: self.instance_id,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            uptime_ms: u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX),
            phase: self.phase(),
            listen: self
                .listen
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
            writer: self.writer_status(),
            hub: self.hub.link(),
        })
    }

    pub(crate) fn hub_side(&self) -> &HubSide {
        &self.hub
    }

    pub(crate) fn values(&self) -> &ValuesHub {
        &self.values
    }

    pub(crate) fn instance_id(&self) -> InstanceId {
        self.instance_id
    }

    fn lock_alarm_store(&self) -> MutexGuard<'_, AlarmStore> {
        self.alarm_store.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The alarm setting's lock, or `server_stopped` after the stop.
    fn open_alarm_store(&self) -> Result<MutexGuard<'_, AlarmStore>, ServerError> {
        let store = self.lock_alarm_store();
        if store.closed {
            return Err(ServerError::stopped());
        }
        self.running()?;
        Ok(store)
    }

    /// Runs `work` while no alarm setting can be saved (the lock of the
    /// alarm store): the applied translations are read, compared and
    /// written in it (#607 L5b). The caller may hold a lock of its own;
    /// `work` must not take one that waits for this.
    pub(crate) fn with_alarm_setting_held<T>(
        &self,
        work: impl FnOnce(&std::path::Path, ServiceId) -> Result<T, ServerError>,
    ) -> Result<T, ServerError> {
        let _store = self.open_alarm_store()?;
        work(self.profile.dir(), self.profile.service_id())
    }

    fn lock_alarms(&self) -> MutexGuard<'_, AlarmSlot> {
        // Every update is a single assignment.
        self.alarms.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The alarm mirror, started on the current Tokio runtime the first
    /// time; `server_stopped` once the core stopped.
    fn alarm_mirror(&self) -> Result<MutexGuard<'_, AlarmSlot>, ServerError> {
        let mut slot = self.lock_alarms();
        if slot.closed || self.stopped.load(Ordering::SeqCst) {
            return Err(ServerError::stopped());
        }
        if slot.mirror.is_none() {
            tokio::runtime::Handle::try_current().map_err(|_| {
                ServerError::new(ErrorCode::Internal, "no Tokio runtime for the alarm mirror")
            })?;
            let mut timing = MirrorTiming::default();
            if let Some(buffer) = slot.buffer {
                timing.buffer = buffer;
            }
            let mirror = AlarmMirror::start_with(
                self.instance_id,
                self.alarm_setting.subscribe(),
                self.hub.hub_id_watch(),
                timing,
            );
            mirror.set_scada_ack(self.ack_access.enabled());
            mirror.set_source(slot.source);
            mirror.set_provisional_gate(slot.provisional_gate.clone());
            mirror.set_texts(slot.texts.version());
            slot.mirror = Some(mirror);
        }
        Ok(slot)
    }

    // With a Tokio runtime ServerCore::start creates the mirror before the
    // host installs its policy. A lazy mirror reads the policy at creation.
    pub(crate) fn refresh_scada_ack(&self) {
        if let Some(mirror) = &self.lock_alarms().mirror {
            mirror.set_scada_ack(self.ack_access.enabled());
        }
    }

    /// The stored alarm source, carried by the mirror's state from now
    /// (also by a mirror started later).
    fn set_alarm_source(&self, source: AlarmSource) {
        let mut slot = self.lock_alarms();
        slot.source = source;
        if let Some(mirror) = &slot.mirror {
            mirror.set_source(source);
        }
    }

    /// The translations just stored: the mirror's state names them from now,
    /// and [`Self::alarm_texts`] gives them. The caller holds the alarm
    /// store.
    pub(crate) fn set_alarm_texts(&self, texts: alarm_texts::Loaded) {
        let mut slot = self.lock_alarms();
        slot.texts = texts;
        if let Some(mirror) = &slot.mirror {
            mirror.set_texts(slot.texts.version());
        }
    }

    /// The applied translations the mirror's state names now.
    pub(crate) fn alarm_texts(&self) -> Result<Option<AlarmTextsSet>, ServerError> {
        self.running()?;
        Ok(self.alarm_texts_in_use().set())
    }

    /// The set in use, whatever its file has now.
    pub(crate) fn alarm_texts_in_use(&self) -> alarm_texts::Loaded {
        self.lock_alarms().texts.clone()
    }

    /// The embedding host's provisional-Engine gate, carried by the mirror's
    /// state from now (also by a mirror started later).
    fn set_provisional_gate(&self, gate: Option<ProvisionalGateStatus>) {
        let mut slot = self.lock_alarms();
        if let Some(mirror) = &slot.mirror {
            mirror.set_provisional_gate(gate.clone());
        }
        slot.provisional_gate = gate;
    }

    /// One terminal's alarm subscription: the mirror's state first, then
    /// its snapshot if it has one (#480 P6b-1b, design §5.1).
    pub(crate) fn subscribe_alarms(&self) -> Result<MirrorSubscription, ServerError> {
        self.running()?;
        let slot = self.alarm_mirror()?;
        Ok(slot
            .mirror
            .as_ref()
            .expect("started by alarm_mirror")
            .subscribe())
    }

    pub(crate) fn set_alarm_connection(&self, connection: Option<AlarmConnection>) {
        if self.running().is_err() {
            return;
        }
        self.alarm_setting.send_replace(connection);
        // Without a runtime, the mirror reads the setting when it starts.
        drop(self.alarm_mirror());
    }

    /// The alarm server's connection setting now (id and target).
    pub(crate) fn alarm_connection(&self) -> Option<AlarmConnection> {
        self.alarm_setting.borrow().clone()
    }

    /// The guard every relay that acts for a terminal (ACK, definitions
    /// `PUT`, takeover, logout) goes through first (alarm design §3.3):
    /// the setting of `id`, compared and taken under the setting's lock,
    /// or `alarm_connection_changed`. The request then goes to the target
    /// read here, never to a later setting's.
    pub(crate) fn alarm_connection_of(
        &self,
        id: AlarmConnectionId,
    ) -> Result<AlarmConnection, ServerError> {
        self.running()?;
        let setting = self.alarm_setting.borrow();
        match setting.as_ref() {
            Some(connection) if connection.id == id => Ok(connection.clone()),
            Some(_) => Err(ServerError::new(
                ErrorCode::AlarmConnectionChanged,
                "the alarm server connection changed since this was read; nothing was sent",
            )),
            None => Err(ServerError::new(
                ErrorCode::AlarmConnectionChanged,
                "the alarm server connection was removed since this was read; nothing was sent",
            )),
        }
    }

    /// A relay's read-key `GET` read under `id` got 401/403 (alarm design
    /// §5.1): when `id` is still the current setting, the mirror drops to
    /// `alarm_key_invalid` and halts until the setting changes. A late
    /// answer of an older setting changes nothing; the mirror checks the id
    /// against the setting it runs as well, so a switch in between is safe.
    pub(crate) fn report_alarm_key_refused(&self, id: AlarmConnectionId, reason: String) {
        if self.alarm_connection_of(id).is_err() {
            return;
        }
        if let Ok(slot) = self.alarm_mirror() {
            if let Some(mirror) = slot.mirror.as_ref() {
                mirror.key_refused(id, reason);
            }
        }
    }

    /// The mirror's state now (#480 P6b-1b-2b).
    pub(crate) fn alarm_mirror_status(&self) -> Result<MirrorStatus, ServerError> {
        self.running()?;
        let slot = self.alarm_mirror()?;
        Ok(slot
            .mirror
            .as_ref()
            .expect("started by alarm_mirror")
            .status())
    }

    /// The Hub id the server relays now (none yet: unknown).
    pub(crate) fn relayed_hub_id(&self) -> Option<String> {
        self.hub.hub_id_watch().borrow().clone()
    }

    pub(crate) fn alarm_forward_hold(&self) -> Duration {
        self.lock_alarms().forward_hold
    }

    fn set_alarm_buffer(&self, events: usize) {
        let old = {
            let mut slot = self.lock_alarms();
            slot.buffer = Some(events);
            slot.mirror.take()
        };
        drop(old);
        drop(self.alarm_mirror());
    }

    /// Stops the mirror's task and ends the alarm subscriptions.
    fn close_alarms(&self) {
        let mirror = {
            let mut slot = self.lock_alarms();
            slot.closed = true;
            slot.mirror.take()
        };
        drop(mirror);
    }

    pub(crate) async fn hub_catalog(&self) -> Result<HubCatalog, ServerError> {
        hub_read::hub_catalog(self).await
    }

    pub(crate) async fn hub_read(&self, request: &HubReadRequest) -> Result<HubRead, ServerError> {
        hub_read::hub_read(self, request).await
    }

    fn writer_status(&self) -> WriterStatus {
        if self.hub_writer.get().is_some() {
            WriterStatus::Ready
        } else {
            WriterStatus::NoWriter
        }
    }

    /// The snapshot and the receiver are taken under the same lock as
    /// `change`, so no change falls between them.
    pub(crate) fn subscribe(&self) -> Result<Subscription, ServerError> {
        let live = self.lock_live();
        let live = live.as_ref().ok_or_else(ServerError::stopped)?;
        Ok(Subscription {
            snapshot: Some(ServerEvent::Snapshot {
                instance_id: self.instance_id,
                seq: live.seq,
                state: live.state.clone(),
            }),
            receiver: live.sender.subscribe(),
            stopped: Arc::clone(&self.stopped),
        })
    }

    pub(crate) fn change(&self, change: StateChange) -> Result<u64, ServerError> {
        let mut live = self.lock_live();
        let live = live.as_mut().ok_or_else(ServerError::stopped)?;
        live.seq += 1;
        live.state.apply(&change);
        let tags = change.is_tagout();
        // No subscriber is not an error.
        let _ = live.sender.send(ServerEvent::Change {
            instance_id: self.instance_id,
            seq: live.seq,
            change,
        });
        if tags {
            self.tag_changes.send_modify(|n| *n = n.wrapping_add(1));
        }
        Ok(live.seq)
    }
}

/// A subscription: the snapshot first, then the changes in `seq` order.
///
/// Once the core stops, the subscription ends at once: the snapshot or
/// changes it has not read yet are discarded, not delivered (an HTTP
/// subscription loses them the same way when the connection closes).
///
/// A subscriber that falls more than the configured capacity behind skips
/// the changes it lost; the gap shows as a jump in `seq`, and
/// [`crate::SubscriptionCursor`] asks for a new snapshot.
#[derive(Debug)]
pub struct Subscription {
    snapshot: Option<ServerEvent>,
    receiver: broadcast::Receiver<ServerEvent>,
    stopped: Arc<AtomicBool>,
}

impl Subscription {
    /// The next event, or `None` once the core has stopped, even if events
    /// were left unread.
    pub async fn next(&mut self) -> Option<ServerEvent> {
        if self.stopped.load(Ordering::SeqCst) {
            return None;
        }
        if let Some(snapshot) = self.snapshot.take() {
            return Some(snapshot);
        }
        loop {
            match self.receiver.recv().await {
                Ok(_) if self.stopped.load(Ordering::SeqCst) => return None,
                Ok(event) => return Some(event),
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    }
}

#[cfg(test)]
thread_local! {
    /// The tests' operational phase, on this thread only: the server's
    /// settings hold no phase yet (design §3-7), so nothing else reaches
    /// the refusals of the operational phase.
    pub(crate) static OPERATIONAL_FOR_TESTS: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_core() -> (ServerCore, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("scada-server-core-{}", InstanceId::generate()));
        (ServerCore::start(ServerConfig::new(&dir)).unwrap(), dir)
    }

    /// A replacement that falls between taking the TLS config and starting
    /// the handshake changes the watcher taken with that config, so the
    /// connection is cut (#496 owner, Codex).
    #[test]
    fn a_replacement_after_the_config_was_taken_changes_its_watcher() {
        let (core, dir) = temp_core();
        let shared = core.shared();
        let (old, old_watcher) = shared.lan_tls_config().unwrap();
        assert!(!old_watcher.has_changed().unwrap());

        shared.regenerate_lan_certificate().unwrap();
        assert!(old_watcher.has_changed().unwrap());

        let (new, new_watcher) = shared.lan_tls_config().unwrap();
        assert!(!Arc::ptr_eq(&old, &new));
        assert!(!new_watcher.has_changed().unwrap());
        core.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Taken while replacements run on another thread, every config that is
    /// not the last certificate's comes with a watcher that has seen the
    /// change: no pair is of two generations.
    #[test]
    fn configs_taken_during_replacements_are_never_left_uncut() {
        let (core, dir) = temp_core();
        let shared = core.shared();
        shared.lan_tls_config().unwrap();
        let replacer = {
            let shared = Arc::clone(&shared);
            std::thread::spawn(move || {
                for _ in 0..20 {
                    shared.regenerate_lan_certificate().unwrap();
                }
            })
        };
        let mut taken = Vec::new();
        while !replacer.is_finished() {
            taken.push(shared.lan_tls_config().unwrap());
        }
        replacer.join().unwrap();
        let (last, _) = shared.lan_tls_config().unwrap();
        for (config, watcher) in &taken {
            if !Arc::ptr_eq(config, &last) {
                assert!(watcher.has_changed().unwrap());
            }
        }
        core.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
