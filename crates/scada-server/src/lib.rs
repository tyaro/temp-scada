//! scada-server core (S9b-1, design `docs/design/runtime/scada-server-core.md`).
//!
//! The core owns the server's identity (`serviceId` / `instanceId`), its
//! profile directory and the per-profile exclusion, the status, and the
//! change subscription (`seq` / `snapshot`). It does not depend on Tauri, the
//! webview or an HTTP framework: terminals talk to it through
//! [`ServerClient`], implemented in process ([`InProcessClient`]) and over
//! HTTP ([`HttpClient`], S9b-3); both pass the contract tests in
//! `tests/contract.rs`. The HTTP API is [`http::router`], bound by the host.
//! Shared terminals register by a pairing both screens confirm (段階 3,
//! design §5.4) and send a terminal key (design §3-6). Other computers reach the server only through the LAN
//! listener ([`LanListener`], off unless enabled), over TLS with the
//! server's self-signed certificate, which terminals pin by its SHA-256
//! fingerprint (design §5.1, S9b-4a). Writes go to the Hub through the
//! server ([`ServerClient::write`], S9b-5a, design §6): under one
//! server-wide gate with the tag operations, recorded in `relay.db` before
//! they are sent. The server reads the Hub with one reader
//! ([`ServerCore::set_hub_reader`], PR-R1): a watch keeps its [`HubLink`]
//! in the status and the subscription, and terminals ask the Hub's catalog
//! and values through the server ([`ServerClient::hub_catalog`],
//! [`ServerClient::hub_read`]), each answer tied to the Hub's `hub_id`.
//! The tags terminals want are gathered into one Hub subscription of the
//! server and handed out as a snapshot then changes
//! ([`ServerClient::values`], `GET /api/v1/values`, PR-R2). While the LAN
//! listener listens, the server's terminal advertises it over mDNS on the
//! interfaces of Private and Domain networks only ([`AdvertiseSetup`],
//! 段階 2 D1).

mod advertise;
// P6b-1b: the mirror is served to terminals; ACK, history and the
// definitions relay come later.
pub mod ack_access;
#[allow(dead_code)]
mod alarm_server;
mod alarm_setting;
mod browser_mode;
mod browser_tls;
mod browser_view;
pub use automation::apply::{
    AutomationApplyError, AutomationApplyWarning, AutomationsApplied, PreparedAutomations,
    ReservedTag, TagRole, MAX_APPLY_FIELD_CHARS,
};
pub use automation::batch::{
    SentValue, BATCH_ID_CHANGED, BATCH_ID_NOT_EXACT, BATCH_ID_ZERO, HUB_SETTINGS_CHANGED,
};
pub use automation::batch_db::{
    BatchFit, BatchFuture, BatchRecorder, BatchTarget, BatchTargets, BatchType, HubBatchRecorder,
    MaySend, BATCH_ANSWER_LOST, BATCH_COLUMNS_CHANGED, BATCH_CONTRACT_CHANGED, BATCH_DUPLICATE,
    BATCH_DUPLICATE_DIFFERS, BATCH_DUPLICATE_UNVERIFIED, BATCH_HELD_BY_USER, BATCH_KEPT_BEFORE,
    BATCH_NO_KEY, BATCH_OTHER_VALUES, BATCH_QUEUE_FULL, BATCH_REQUEST_INVALID,
    BATCH_RESULT_UNKNOWN, BATCH_TAG_TYPE_CHANGED, BATCH_VALUE_NOT_FIT,
};
pub use automation::dataset::{
    DatasetArgument, DatasetCursor, DatasetError, DatasetExport, DatasetExported, DatasetFilter,
    DatasetList, DatasetPage, DatasetQuery, DatasetReader, DatasetRows, Datasets,
};
pub use automation::done_id::{DoneIdPlaces, TagPlace, BATCH_TAG_MOVED};
pub use automation::engine::handshake::{CLEAR_NOT_READ, CLEAR_STILL_ON};
pub use automation::engine::{
    ExecutionLease, NOT_EXECUTING, RUN_OVERLAPPED, SOURCE_NOT_GOOD, UNSUPPORTED_ACTION,
};
pub use automation::ledger::batch_decisions::{
    BatchDecision, BatchDecisionKind, BatchesMoved, ResendConfirmed, SameDestination,
};
pub use automation::ledger::batch_restore::{BatchSending, SendingStop, SendingStopReason};
pub use automation::ledger::batch_view::{
    BatchLine, BatchQueue, LineStop, QueuedBatch, QueuedBatches, MAX_HELD_SHOWN,
};
pub use automation::ledger::batches::{BatchRow, BatchState};
pub use automation::ledger::{
    AppliedDefinition, CloseNote, ExecutionState, HandshakeTags, OpenExecution, ResultWrite,
    RunOutcome, RunRecord, StoppedAutomation, AUTOMATION_DB, MAX_AUTOMATION_RUN_ROWS,
    RUN_INTERRUPTED, START_WINDOW_MS,
};
pub use automation::restore::{
    LedgerNumber, LedgerNumberStore, MemoryLedgerNumbers, WindowsLedgerNumbers,
    BATCH_RESTORE_MARKER, LEDGER_NUMBER_SERVICE,
};
pub use automation::status::{AutomationBatch, AutomationStatus, StandingReason, StandingRequest};
pub use automation::trial::{
    BatchComparison, BatchTrial, BatchTrialGroup, BatchTrialRead, BatchTrialValue,
};
pub use automation::ResumeConfirmed;
pub use browser_mode::BrowserMode;
pub use browser_tls::{BrowserAccess, BROWSER_CA_FILE};
pub use browser_view::{BrowserCommand, BrowserOperator};
mod api;
mod automation;
mod client;
mod core;
mod cursor;
mod discover;
mod error;
mod exclusive;
mod firewall;
pub mod http;
mod http_client;
mod hub_read;
mod ids;
mod lan;
mod launch;
mod link;
mod listen;
#[cfg(windows)]
mod net_kinds_windows;
mod pairing;
mod pairing_client;
mod pairing_keys;
mod person_locale;
mod profile;
mod relay;
mod relay_log;
mod tagout;
mod tagout_access;
mod terminal_client;
mod terminal_log;
mod terminals;
mod tls;
mod values;

pub use advertise::{
    default_server_name, platform_network_kinds, select_browse_interfaces, select_interfaces,
    AdvertiseSetup, AdvertiseState, AdvertiseStatus, Advertiser, AnnounceProgress, Announcer,
    AnnouncerFactory, MdnsAnnouncer, NetInterface, NetworkCategory, NetworkKinds, Selection,
    ServiceRecord, UnknownNetworkKinds, ADVERTISE_CHECK_INTERVAL, ADVERTISE_CONFIRM_WITHIN,
    ADVERTISE_PROTOCOL, SERVICE_TYPE,
};
pub use alarm_server::apply::{
    AlarmApplyPrecondition, AlarmApplyRejection, AlarmApplyVersion, AlarmDefinitionProblem,
    AlarmDefinitionsApplied, AlarmDefinitionsPut, AlarmDefinitionsTakeover,
};
pub use alarm_server::client::{
    AlarmRelayed, AlarmSessionToken, HistoryQuery as AlarmHistoryQuery,
};
/// The list sent to the alarm server and its hash (#480 P6b-4a, design §4):
/// picked by the terminal's host from the saved Project, hashed here once.
pub use alarm_server::jcs::{definitions_hash as alarm_definitions_hash, CanonicalError};
pub use alarm_server::mirror::{
    AlarmTextsVersion, MirrorChange, MirrorCondition, MirrorEngineStatus, MirrorEvent,
    MirrorResync, MirrorSnapshot, MirrorState, MirrorStatus, ProvisionalGate,
    ProvisionalGateStatus, ResyncReason,
};
pub use alarm_server::relay::{
    AlarmAppliedVersion, AlarmDefinitions, AlarmDefinitionsState, AlarmHistory, AlarmServerDetail,
    AlarmServerHubLink, AlarmServerStatus, AlarmServerTls,
};
pub use alarm_server::sending::{
    sending_list as alarm_sending_list, ExcludedDefinition as AlarmExcludedDefinition,
    SendingError as AlarmSendingError, SendingList as AlarmSendingList,
};
pub use alarm_server::session::{
    AlarmAckAnswer, AlarmAckRequest, AlarmLoggedOut, AlarmLogin, AlarmLoginRequest,
    AlarmLogoutRequest, AlarmPassword, MAX_ACK_ITEMS as MAX_ALARM_ACK_ITEMS,
    PERMISSION_ACK as ALARM_PERMISSION_ACK, PERMISSION_DEFINE as ALARM_PERMISSION_DEFINE,
};
/// The applied alarm translations (#607 L5b), for the Editor in process.
pub use alarm_server::texts::{
    AlarmTextsSet, AlarmTranslations, AlarmTranslationsApplied, AlarmTranslationsApply,
    AlarmTranslationsChecked, AlarmTranslationsCurrent,
    DefinitionsVersion as AlarmDefinitionsVersion, TextsSource as AlarmTranslationsSource,
    UNREADABLE as ALARM_TRANSLATIONS_UNREADABLE,
};
/// The alarm server's own shapes, carried in [`MirrorEvent`] as they came
/// (snake_case, #480 P6b-1b).
pub use alarm_server::wire::{
    AckItem as AlarmAckItem, AckItemResult as AlarmAckItemResult, AckOutcome as AlarmAckOutcome,
    AppliedDefinitions as AlarmAppliedDefinitions, Condition as AlarmCondition,
    ConditionDisplay as AlarmConditionDisplay, ConditionUnavailable as AlarmConditionUnavailable,
    DelayKind as AlarmDelayKind, EngineState as AlarmEngineState,
    EngineStatus as AlarmEngineStatus, EngineUnavailableReason as AlarmEngineUnavailableReason,
    EventRow as AlarmEventRow, OrderKey as AlarmOrderKey, Severity as AlarmSeverity,
    UnavailableConditions as AlarmUnavailableConditions,
};
pub use alarm_setting::{
    AlarmKeyStore, AlarmServerSetting, AlarmSettingView, AlarmSource, MemoryAlarmKeys,
    StoredReadKey, WindowsAlarmKeys, ALARM_READ_KEY_SERVICE, ALARM_SETTING_FILE,
};
pub use api::{
    HubLink, HubLinkState, IdentityResponse, ServerEvent, ServerPhase, ServerState, StateChange,
    StatusResponse, WriterStatus,
};
pub use client::{
    AlarmEvents, EventStream, InProcessAlarms, InProcessClient, InProcessEvents, InProcessValues,
    ServerClient, ValueStream,
};
pub use core::{ServerConfig, ServerCore, Subscription, TagoutRestoreTurn, DEFAULT_EVENT_CAPACITY};
pub use cursor::{CursorStep, ResnapshotReason, SubscriptionCursor};
pub use discover::{
    build_candidates, mdns_browse_starter, rank_addresses, BrowseEvent, BrowseHandle,
    BrowseStarter, Candidate, Discovery, DiscoverySnapshot, DiscoveryState, FoundService,
    DISCOVERY_IDLE_STOP, DISCOVERY_RECHECK,
};
pub use error::{AlarmUpstreamError, ErrorBody, ErrorCode, ServerError};
pub use firewall::{
    add_command, encode_command, evaluate, firewall_rule, firewall_rules, firewall_status,
    is_valid_identifier, probe_script, quote_powershell_literal, read_firewall, remove_command,
    FirewallField, FirewallReader, FirewallRule, FirewallRuleKind, FirewallRuleState,
    FirewallRuleStatus, FirewallUnknownReason, FIREWALL_PROBE_TIMEOUT, FIREWALL_PROFILES,
    FIREWALL_REMOTE_ADDRESS, MDNS_PORT,
};
pub use http_client::{
    HttpAlarms, HttpClient, HttpEvents, HttpValues, REQUEST_TIMEOUT, WRITE_REQUEST_TIMEOUT,
};
pub use hub_read::{
    HubCatalog, HubFeed, HubFeedClient, HubFeedState, HubRead, HubReadClient, HubReadError,
    HubReadFuture, HubReadRequest, HubReader, ReadTogetherError, ReadTogetherFuture, RestHubReader,
    HUB_QUERY_TIMEOUT, HUB_WATCH_INTERVAL, MAX_HUB_READ_TAGS,
};
pub use ids::{
    AlarmConnectionId, AlarmTextsId, InstanceId, PairingId, RelayId, ServiceId, TagId, TerminalId,
};
pub use lan::{LanListen, DEFAULT_LAN_PORT, LAN_LISTEN_FILE};
pub use launch::{
    load_connection_setting, plan_launch, save_connection_setting, ConnectionMode,
    ConnectionSetting, EmbeddedHost, HoldReason, HostPaths, LanApplied, LanBrowser, LanStatus,
    LaunchPlan, NoServiceHost, ServiceProbe, ServiceState, SharedTarget, TerminalServerState,
    TerminalServerStatus, CONFIGURED_MARKER, CONNECTION_FILE, NOT_CONNECTED,
};
pub use link::{
    KeyName, LinkState, MemoryKeyStore, SharedKeys, StoredRegistration, TerminalKeyStore,
    WindowsTerminalKeys, FIRST_RETRY_DELAY, MAX_RETRY_DELAY, TERMINAL_KEY_SERVICE,
};
pub use listen::{LanListener, DEFAULT_LOOPBACK_PORT};
pub use pairing::{
    format_pairing_number, pairing_commitment, pairing_number, PairingBytes, PairingReveal,
    PairingStart, PairingStarted, PairingState, PairingStatus, PairingToken, PendingPairing,
    LOOPBACK_FINGERPRINT, MAX_OPEN_PAIRINGS, PAIRING_LIFETIME, PAIRING_LOCKOUT,
    PAIRING_LOCKOUT_FAILURES, PAIRING_LOCKOUT_WINDOW, PAIRING_PROTO, PAIRING_RETENTION,
};
pub use pairing_client::{
    PairingCancel, PairingClock, PairingPermit, PairingPhase, PairingView, PermitFuture,
    TerminalPairing, TerminalPairings,
};
pub use pairing_keys::{short_id, NewRegistration, PairingStorage, KEY_NOTE_FILE};
pub use person_locale::DisplayLocale;
pub use profile::{default_profile_dir, ServerProfile, SERVICE_FILE};
pub use relay::{
    automation_on_behalf_of, on_behalf_of, same_hub_id, AutomationWrite, HubAnswer, HubIdFuture,
    HubWrite, HubWriteFuture, HubWriter, RelayOutcome, RestHubWriter, StatusClient, WriteRequest,
    WriteResult, WriteValue, HUB_WRITE_TIMEOUT, MAX_CORRELATION_ID_CHARS, MAX_ON_BEHALF_OF_CHARS,
    RELAY_DB_BUSY_TIMEOUT, SECTION_TIMEOUT, WRITE_SECTION_BOUND,
};
pub use relay_log::{RelayAutomation, RelayRecord, INTERRUPTED, MAX_RELAY_RECORD_ROWS, RELAY_DB};
pub use tagout::{
    Caller, CheckWrite, EquipmentTag, PlaceTag, ReconcileCause, RemoveTag, TagEvent, TagEventKind,
    TagList, TagTerminal, TagUser, TagUserSource, TagoutState, WriteCheck,
    AUTOMATION_TERMINAL_NAME, EMBEDDED_TERMINAL_NAME, MAX_TAG_FIELD_CHARS, MAX_TAG_HISTORY_ROWS,
    MAX_TAG_REASON_CHARS, MAX_TAG_TARGETS, TAGOUT_DB, TAGOUT_RESTORE_MARKER, TAGOUT_REVISION_FILE,
    UNAUTHENTICATED_USER,
};
pub use tagout_access::{may_operate, ClaimedUser, TagOperator, TagTurn, TAG_CHECK_BOUND};
pub use terminal_client::{TerminalAlarms, TerminalClient, TerminalValues};
pub use terminal_log::TERMINAL_LOG_DB;
pub use terminals::{
    Revocation, TerminalInfo, TerminalKey, MAX_TERMINAL_NAME_CHARS, TERMINALS_FILE,
};
pub use tls::{CertificateFingerprint, LAN_CERTIFICATE_FILE};
pub use values::{
    ValuesCatalog, ValuesChange, ValuesMessage, ValuesRefused, ValuesRequest,
    ValuesSnapshotMessage, MAX_SERVER_WANTED_TAGS, MAX_TERMINAL_WANTED_TAGS,
    MAX_VALUES_FRAME_BYTES, RESUBSCRIBE_DELAY, SWITCH_LIMIT, UNWANTED_TAG_GRACE,
    VALUES_SEND_INTERVAL,
};
