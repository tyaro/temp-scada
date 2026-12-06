//! scada-server core (S9b-1, design `docs/design/runtime/scada-server-core.md`).
//!
//! The core owns the server's identity (`serviceId` / `instanceId`), its
//! profile directory and the per-profile exclusion, the status, and the
//! change subscription (`seq` / `snapshot`). It does not depend on Tauri, the
//! webview or an HTTP framework: terminals talk to it through
//! [`ServerClient`], whose in-process implementation is [`InProcessClient`]
//! (the HTTP implementation comes with S9b-3 and passes the same contract
//! tests in `tests/contract.rs`).

mod api;
mod client;
mod core;
mod cursor;
mod error;
mod exclusive;
mod ids;
mod launch;
mod profile;

pub use api::{ServerEvent, ServerPhase, ServerState, StateChange, StatusResponse};
pub use client::{EventStream, InProcessClient, InProcessEvents, ServerClient};
pub use core::{ServerConfig, ServerCore, Subscription, DEFAULT_EVENT_CAPACITY};
pub use cursor::{CursorStep, ResnapshotReason, SubscriptionCursor};
pub use error::{ErrorBody, ErrorCode, ServerError};
pub use ids::{InstanceId, ServiceId};
pub use launch::{
    load_connection_setting, plan_launch, save_connection_setting, ConnectionMode,
    ConnectionSetting, EmbeddedHost, HoldReason, HostPaths, LaunchPlan, NoServiceHost,
    ServiceProbe, ServiceState, SharedTarget, TerminalServerState, TerminalServerStatus,
    CONFIGURED_MARKER, CONNECTION_FILE, NOT_CONNECTED,
};
pub use profile::{default_profile_dir, ServerProfile, SERVICE_FILE};
