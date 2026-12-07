//! scada-server core (S9b-1, design `docs/design/runtime/scada-server-core.md`).
//!
//! The core owns the server's identity (`serviceId` / `instanceId`), its
//! profile directory and the per-profile exclusion, the status, and the
//! change subscription (`seq` / `snapshot`). It does not depend on Tauri, the
//! webview or an HTTP framework: terminals talk to it through
//! [`ServerClient`], implemented in process ([`InProcessClient`]) and over
//! HTTP ([`HttpClient`], S9b-3); both pass the contract tests in
//! `tests/contract.rs`. The HTTP API is [`http::router`], bound by the host.
//! Shared terminals register with a one-time code and send a terminal key
//! (design §3-6). Other computers reach the server only through the LAN
//! listener ([`LanListener`], off unless enabled), over TLS with the
//! server's self-signed certificate, which terminals pin by its SHA-256
//! fingerprint (design §5.1, S9b-4a).

mod api;
mod client;
mod core;
mod cursor;
mod error;
mod exclusive;
pub mod http;
mod http_client;
mod ids;
mod lan;
mod launch;
mod link;
mod listen;
mod profile;
mod tagout;
mod terminal_client;
mod terminals;
mod tls;

pub use api::{
    IdentityResponse, ServerEvent, ServerPhase, ServerState, StateChange, StatusResponse,
};
pub use client::{EventStream, InProcessClient, InProcessEvents, ServerClient};
pub use core::{ServerConfig, ServerCore, Subscription, DEFAULT_EVENT_CAPACITY};
pub use cursor::{CursorStep, ResnapshotReason, SubscriptionCursor};
pub use error::{ErrorBody, ErrorCode, ServerError};
pub use http_client::{HttpClient, HttpEvents, REQUEST_TIMEOUT};
pub use ids::{InstanceId, ServiceId, TagId, TerminalId};
pub use lan::{LanListen, DEFAULT_LAN_PORT, LAN_LISTEN_FILE};
pub use launch::{
    load_connection_setting, plan_launch, save_connection_setting, ConnectionMode,
    ConnectionSetting, EmbeddedHost, HoldReason, HostPaths, LanApplied, LanStatus, LaunchPlan,
    NoServiceHost, ServiceProbe, ServiceState, SharedTarget, TerminalServerState,
    TerminalServerStatus, CONFIGURED_MARKER, CONNECTION_FILE, NOT_CONNECTED,
};
pub use link::{
    LinkState, MemoryKeyStore, SharedKeys, StoredRegistration, TerminalKeyStore,
    WindowsTerminalKeys, FIRST_RETRY_DELAY, MAX_RETRY_DELAY, TERMINAL_KEY_SERVICE,
};
pub use listen::{LanListener, DEFAULT_LOOPBACK_PORT};
pub use profile::{default_profile_dir, ServerProfile, SERVICE_FILE};
pub use tagout::{
    Caller, CheckWrite, EquipmentTag, PlaceTag, ReconcileCause, RemoveTag, TagEvent, TagEventKind,
    TagList, TagTerminal, TagoutState, WriteCheck, EMBEDDED_TERMINAL_NAME, MAX_TAG_FIELD_CHARS,
    MAX_TAG_HISTORY_ROWS, MAX_TAG_REASON_CHARS, MAX_TAG_TARGETS, TAGOUT_DB, TAGOUT_REVISION_FILE,
    UNAUTHENTICATED_USER,
};
pub use terminal_client::TerminalClient;
pub use terminals::{
    EnrollmentCode, RegisterRequest, RegisterResponse, TerminalInfo, TerminalKey,
    ENROLLMENT_ATTEMPTS, ENROLLMENT_CODE_LIFETIME, MAX_TERMINAL_NAME_CHARS, TERMINALS_FILE,
};
pub use tls::{CertificateFingerprint, LAN_CERTIFICATE_FILE};
