//! The relay of writes through the server (S9b-5a, design §6).
//!
//! A terminal asks the server to write ([`WriteRequest`]); the server sends
//! it to the Hub with its own write key through a [`HubWriter`]. Every write
//! and every tag placement or removal passes one server-wide gate
//! ([`WriteGate`], §6-8). Under it a write runs, in this order:
//!
//! 1. the tag-out check (`tagged_out` / `tag_unknown`, refused unsent),
//! 2. the writer check (`hub_unavailable` while the server has none,
//!    refused unsent),
//! 3. the `pending` row of the relay record (log-before-send; a row that
//!    cannot be stored is `record_failed`, unsent),
//! 4. the Hub check, right before the Hub request (#503 P2, §7.1 の 7 of
//!    the terminal connection design): the request names what the
//!    terminal's confirmation saw ([`WriteRequest::instance_id`],
//!    [`WriteRequest::hub_id`], [`WriteRequest::hub_generation`]). The
//!    server's `instanceId`, its [`HubLink`] (connected, the same `hub_id`
//!    and generation) and the `hub_id` the writer's Hub answers now
//!    ([`HubWriter::hub_id`], asked on every write within the section
//!    bound) must all match it ([`same_hub_id`]); the link is read again
//!    after the writer's answer, the last step before the request. A
//!    writer that cannot be asked is `hub_unavailable`; any difference
//!    (another start of the server, another Hub, another generation, a
//!    link not connected, a writer's Hub other than the reader's) is
//!    `hub_mismatch`. Both close the `pending` row `refused`, unsent
//!    (S9b-5b). A Hub swapped behind the same address between this answer
//!    and the request is a known limit until the Hub checks an expected
//!    `hub_id` on the write (upstream; deferred to the Hub redundancy work),
//! 5. the Hub request, and the gate is held **until the Hub answers or the
//!    section bound runs out** (§6-2): never released when the request is
//!    merely queued, created or sent.
//!
//! The section is bounded by [`WRITE_SECTION_BOUND`] on the server's
//! monotonic clock from the gate's entry. No Hub request starts after the
//! bound: a write whose record ran past it is closed `refused`
//! (`section_timeout`) unsent. A request in progress at the bound is closed
//! `uncertain` (`section_timeout`), as the Hub may still apply it. The gate
//! is released when the Hub answers or the bound runs out, and the closing
//! record is written outside it. The bound is the deadline for starting the
//! Hub request and the limit of waiting for its answer; it is **not** a
//! hard bound on holding the gate: a slow `pending` row (disk I/O, or the
//! record's mutex held by an earlier write's closing record) holds the gate
//! that much longer, and tag operations wait that much longer. Ordering is
//! kept either way. [`RELAY_DB_BUSY_TIMEOUT`] only bounds SQLite lock waits. Once a write holds the gate it runs in its
//! own task, so a terminal that goes away cannot cut the section short. A
//! write still waiting for the gate when its terminal goes away is never
//! sent, and the terminal is checked again under the gate: one revoked
//! (or a core stopped) while waiting sends nothing.
//!
//! Tag placements and removals wait only for the write holding the gate,
//! then go before every waiting write; no write starts while one waits.
//! Tag operations keep their arrival order among themselves.
//!
//! An automation's write ([`AutomationWrite`], S10b A2-2, server-automation
//! design §4.12) comes from inside the server and runs the same section
//! under the same gate, with these differences: no terminal key and no
//! user a terminal claims (the record's terminal is
//! [`AUTOMATION_TERMINAL_NAME`], `on_behalf_of` is `自動:<name>`), no
//! equipment (the tag-out check is by the external name alone,
//! [`crate::tagout::Tagout::check_target`]), and the `hub_id` and Hub
//! generation are the ones the run fixed when it started: a Hub met again
//! since is `hub_mismatch`, refused unsent, and the engine (A2-3) writes
//! none of the run's remaining writes.

use std::collections::VecDeque;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;
use tokio::time::Instant;

use crate::api::{HubLink, HubLinkState};
use crate::core::Shared;
use crate::error::{ErrorCode, ServerError};
use crate::ids::{InstanceId, RelayId};
use crate::relay_log::NewRow;
use crate::relay_log::RelayAutomation;
use crate::tagout::{
    valid_field, Caller, CheckWrite, TagTerminal, WriteCheck, AUTOMATION_TERMINAL_NAME,
};

/// The Hub write timeout the server's writer is made with, the same as a
/// terminal's write today (`scada_host::operation_write::WRITE_TIMEOUT`).
pub const HUB_WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// The upper bound of a write's section under the gate (§6-8): the relay
/// row, the Hub request and its answer. The Hub write timeout plus 2 s for
/// the record. It bounds when the Hub request may start and how long its
/// answer is awaited; a slow relay record can hold the gate past it.
pub const WRITE_SECTION_BOUND: Duration = Duration::from_secs(12);

/// How long a relay record statement waits for a locked `relay.db` before
/// it fails (`record_failed`). It bounds SQLite lock waits only, not disk
/// I/O or the record's mutex, so it is no bound on holding the gate.
pub const RELAY_DB_BUSY_TIMEOUT: Duration = Duration::from_secs(2);

/// Test-only delays of the record steps of the relay (see
/// [`crate::ServerCore::set_record_delays`]).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct RecordDelays {
    pub(crate) before_send: Duration,
    pub(crate) before_finish: Duration,
}

/// The longest `on_behalf_of` the Hub accepts.
pub const MAX_ON_BEHALF_OF_CHARS: usize = 128;

/// The longest correlation id the Hub accepts (`[A-Za-z0-9._:-]`).
pub const MAX_CORRELATION_ID_CHARS: usize = 64;

/// The reason of a write whose section ran past [`WRITE_SECTION_BOUND`].
pub const SECTION_TIMEOUT: &str = "section_timeout";

/// `POST /api/v1/writes`: one write the terminal's host has checked and
/// recorded (§6-1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WriteRequest {
    pub project_id: String,
    pub project_digest: String,
    pub equipment_id: String,
    /// The external name (Hub tag) the write resolves to.
    pub target: String,
    pub value: WriteValue,
    /// The terminal's record id; sent to the Hub as the correlation id.
    pub correlation_id: String,
    /// The user name as the terminal claims it (§6-6).
    pub user: String,
    /// The server's start (`instanceId`, as the values the confirmation
    /// showed carried it, §3.2) the terminal's confirmation saw (§7.1 の
    /// 7). Another one (the server restarted since the confirmation) is
    /// refused unsent (`hub_mismatch`).
    pub instance_id: InstanceId,
    /// The `hub_id` of the values and catalog the confirmation saw (§3.1,
    /// #510 owner), never one asked again for the send. The server sends
    /// nothing unless its link and its writer's Hub name the same id
    /// ([`same_hub_id`]); a blank one is `invalid_request`.
    pub hub_id: String,
    /// The server's Hub generation ([`HubLink::generation`]) of the values
    /// the confirmation saw: a Hub met again under the same `hub_id` has
    /// another one, so an older confirmation is refused (`hub_mismatch`).
    pub hub_generation: u64,
}

/// One write of an automation's run (S10b A2-2, server-automation design
/// §4.12), asked from inside the server by the engine (A2-3).
#[derive(Debug, Clone, PartialEq)]
pub struct AutomationWrite {
    /// The automation's id and name in the applied definition.
    pub automation_id: String,
    pub automation_name: String,
    /// The applied definition's Project (its id and the digest the apply
    /// was given), for the record.
    pub project_id: String,
    pub project_digest: String,
    /// The external name (Hub tag) to write.
    pub target: String,
    pub value: WriteValue,
    /// `<run id>:<n>`, the run's id and the write's number in it; sent to
    /// the Hub as the correlation id. One id is never sent twice.
    pub correlation_id: String,
    /// The `hub_id` and Hub generation ([`HubLink::generation`]) the run
    /// fixed when it started: the server sends nothing unless its link and
    /// its writer's Hub still name them.
    pub hub_id: String,
    pub hub_generation: u64,
}

/// `on_behalf_of` of an automation's write: `自動:<name>`, cut to the
/// Hub's limit ([`MAX_ON_BEHALF_OF_CHARS`]); control characters dropped.
pub fn automation_on_behalf_of(name: &str) -> String {
    format!("{AUTOMATION_TERMINAL_NAME}:{name}")
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_ON_BEHALF_OF_CHARS)
        .collect()
}

/// Whether two `hub_id`s name one Hub (S9b-5b): equal after trimming,
/// ignoring ASCII case (the Hub answers a lowercase UUID). A blank one
/// names no Hub. The endpoint is not the identity: two Hubs can answer at
/// the same URL (each machine's own `localhost`), and one Hub at two URLs.
/// The catalog's `run_id` and `revision` are counters that repeat across
/// Hubs, so they cannot tell either.
pub fn same_hub_id(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim(), b.trim());
    !a.is_empty() && a.eq_ignore_ascii_case(b)
}

/// The value to write, as JSON: a boolean, a number or a string.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum WriteValue {
    Bool(bool),
    Num(f64),
    Text(String),
}

/// The state of a relay row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelayOutcome {
    /// Stored before the send; finished with the answer.
    Pending,
    /// The Hub accepted the write.
    Accepted,
    /// The server refused it before any send (the reason is the error code).
    Refused,
    /// The Hub answered that it did not write (the reason is the Hub
    /// client's error kind, e.g. `write_rejected`, `key_tripped`).
    Rejected,
    /// Whether the Hub applied it is unknown; never sent again.
    Uncertain,
}

impl RelayOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Accepted => "accepted",
            Self::Refused => "refused",
            Self::Rejected => "rejected",
            Self::Uncertain => "uncertain",
        }
    }
}

/// The answer to a write that was sent: `accepted`, `rejected` or
/// `uncertain`. A write refused before any send is an error instead
/// (`tagged_out`, `tag_unknown`, `hub_unavailable`, `record_failed`, ...).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteResult {
    pub relay_id: RelayId,
    pub outcome: RelayOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The Hub's audit row, when it answered with one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit_id: Option<i64>,
}

/// One send to the Hub.
#[derive(Debug, Clone, PartialEq)]
pub struct HubWrite {
    pub target: String,
    pub value: WriteValue,
    pub correlation_id: String,
    pub on_behalf_of: String,
}

/// What the Hub answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubAnswer {
    Accepted {
        audit_id: Option<i64>,
    },
    /// The Hub did not write (or refused before writing).
    Rejected {
        reason: String,
        audit_id: Option<i64>,
    },
    /// The outcome is unknown (time out, connection lost after the send).
    /// A Hub's own `write_uncertain` may carry its audit row (S9b-5b keeps
    /// it, as the terminal's record did).
    Uncertain {
        reason: String,
        audit_id: Option<i64>,
    },
}

pub type HubWriteFuture = Pin<Box<dyn Future<Output = HubAnswer> + Send + 'static>>;

/// The `hub_id` the writer's Hub answers now: `Ok(None)` for a Hub that
/// has none (before upstream #1295), `Err` when it could not be asked.
pub type HubIdFuture =
    Pin<Box<dyn Future<Output = Result<Option<String>, String>> + Send + 'static>>;

/// Where [`RestHubWriter`] gets a read-key client for the Hub's status on
/// each write: the write key has only `write:` scopes and cannot read
/// `GET /api/v1/status`. `None` (no read connection to the writer's Hub
/// now) refuses the write (`hub_unavailable`).
pub type StatusClient = Arc<dyn Fn() -> Option<Arc<banto_tagclient::RestClient>> + Send + Sync>;

/// The port the server sends writes to the Hub through. The product uses
/// [`RestHubWriter`]; tests use a mock.
pub trait HubWriter: Send + Sync + 'static {
    /// Sends one write. The future runs while the gate is held; the server
    /// bounds it by what is left of [`WRITE_SECTION_BOUND`].
    fn write(&self, write: HubWrite) -> HubWriteFuture;

    /// The `hub_id` of the Hub this writer writes to, asked now (never
    /// cached: a writer replaced, or a Hub replaced at its address, is
    /// seen at the next write). Compared with the request's
    /// [`WriteRequest::hub_id`] before any send; the server bounds it by
    /// what is left of [`WRITE_SECTION_BOUND`].
    fn hub_id(&self) -> HubIdFuture;
}

/// The writer over banto's `RestClient`, made with the server's write key
/// and [`HUB_WRITE_TIMEOUT`] (S9b-5b registers the key). The Hub's
/// `hub_id` is read with a read-key client of the same endpoint
/// ([`StatusClient`]), asked on each write.
pub struct RestHubWriter {
    client: Arc<banto_tagclient::RestClient>,
    status: StatusClient,
}

impl RestHubWriter {
    /// The writer over `client`, whose Hub's status is read with the client
    /// `status` gives at each write (a read key for the endpoint `client`
    /// writes to).
    pub fn new(client: Arc<banto_tagclient::RestClient>, status: StatusClient) -> Self {
        Self { client, status }
    }
}

impl HubWriter for RestHubWriter {
    fn hub_id(&self) -> HubIdFuture {
        let client = (self.status)();
        Box::pin(async move {
            let client = client.ok_or_else(|| "no read connection".to_owned())?;
            let status = client
                .fetch_status()
                .await
                .map_err(|error| error.kind().as_str().to_owned())?;
            Ok(status.hub_id)
        })
    }

    fn write(&self, write: HubWrite) -> HubWriteFuture {
        use banto_tagclient::{ErrorKind, RequestedValue, WriteOptions};
        let client = Arc::clone(&self.client);
        Box::pin(async move {
            let value = match write.value {
                WriteValue::Bool(v) => RequestedValue::Bool(v),
                WriteValue::Num(v) => RequestedValue::Num(v),
                WriteValue::Text(v) => RequestedValue::Text(v),
            };
            let options = WriteOptions::default()
                .with_correlation_id(write.correlation_id)
                .with_on_behalf_of(write.on_behalf_of);
            match client.write_tag(&write.target, value, options).await {
                Ok(receipt) => HubAnswer::Accepted {
                    audit_id: receipt.audit_id(),
                },
                Err(error) => {
                    let reason = error.kind().as_str().to_owned();
                    let audit_id = error.write_detail().and_then(|d| d.audit_id());
                    // The same split as the terminal's record today
                    // (`classify_write_error`): only an answer that the
                    // Hub did not write is `rejected`.
                    match error.kind() {
                        ErrorKind::Unauthorized
                        | ErrorKind::WriteForbidden
                        | ErrorKind::WriteUnavailable
                        | ErrorKind::Transport
                        | ErrorKind::InvalidEndpoint
                        | ErrorKind::InvalidWriteOptions
                        | ErrorKind::InvalidTagSelection
                        | ErrorKind::WriteRejected
                        | ErrorKind::KeyTripped
                        | ErrorKind::WriteFailed => HubAnswer::Rejected { reason, audit_id },
                        _ => HubAnswer::Uncertain { reason, audit_id },
                    }
                }
            }
        })
    }
}

/// The writer slot of the core.
#[derive(Default)]
pub(crate) struct WriterSlot(Mutex<Option<Arc<dyn HubWriter>>>);

impl WriterSlot {
    pub(crate) fn set(&self, writer: Option<Arc<dyn HubWriter>>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = writer;
    }

    pub(crate) fn get(&self) -> Option<Arc<dyn HubWriter>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl fmt::Debug for WriterSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let set = self.get().is_some();
        f.debug_tuple("WriterSlot").field(&set).finish()
    }
}

// ---- the gate ----

/// Who asks for the gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Turn {
    Tag,
    Write,
}

/// The server-wide exclusion of writes and tag operations (§6-8).
#[derive(Debug, Default)]
pub(crate) struct WriteGate {
    state: Mutex<GateState>,
}

#[derive(Debug, Default)]
struct GateState {
    held: bool,
    tags: VecDeque<oneshot::Sender<GatePass>>,
    writes: VecDeque<oneshot::Sender<GatePass>>,
}

/// Holding the gate; dropping it hands the gate to the next waiter (a tag
/// operation first).
#[derive(Debug)]
pub(crate) struct GatePass {
    gate: Option<Arc<WriteGate>>,
}

impl Drop for GatePass {
    fn drop(&mut self) {
        if let Some(gate) = self.gate.take() {
            gate.release();
        }
    }
}

impl WriteGate {
    fn lock(&self) -> MutexGuard<'_, GateState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Waits for the gate. Dropping the future before it returns gives up
    /// the place in the queue.
    pub(crate) async fn enter(self: &Arc<Self>, turn: Turn) -> GatePass {
        let receiver = {
            let mut state = self.lock();
            if !state.held && (turn == Turn::Tag || state.tags.is_empty()) {
                state.held = true;
                return GatePass {
                    gate: Some(Arc::clone(self)),
                };
            }
            let (sender, receiver) = oneshot::channel();
            match turn {
                Turn::Tag => state.tags.push_back(sender),
                Turn::Write => state.writes.push_back(sender),
            }
            receiver
        };
        // A sender is dropped only after a pass went through it, or with
        // the gate, which `self` keeps alive.
        match receiver.await {
            Ok(pass) => pass,
            Err(_) => unreachable!("the write gate dropped a waiter"),
        }
    }

    fn release(self: Arc<Self>) {
        let mut state = self.lock();
        loop {
            let next = match state.tags.pop_front() {
                Some(sender) => Some(sender),
                None => state.writes.pop_front(),
            };
            let Some(sender) = next else {
                state.held = false;
                return;
            };
            match sender.send(GatePass {
                gate: Some(Arc::clone(&self)),
            }) {
                Ok(()) => return,
                // The waiter went away: the pass is not used, try the next.
                Err(mut pass) => {
                    pass.gate = None;
                }
            }
        }
    }

    /// Tag operations and writes waiting now (tests).
    pub(crate) fn waiting(&self) -> (usize, usize) {
        let state = self.lock();
        let open =
            |q: &VecDeque<oneshot::Sender<GatePass>>| q.iter().filter(|s| !s.is_closed()).count();
        (open(&state.tags), open(&state.writes))
    }
}

// ---- the relay ----

/// Relays one write (§6-2). Refusals before any send are errors; a write
/// that was sent answers with its [`WriteResult`].
pub(crate) async fn relay_write(
    shared: Arc<Shared>,
    caller: &Caller,
    request: WriteRequest,
    handle: Option<crate::ack_access::desktop::Handle>,
) -> Result<WriteResult, ServerError> {
    authorized_write(shared, caller, request, Authority::Desktop(handle)).await
}

pub(crate) enum Authority {
    Desktop(Option<crate::ack_access::desktop::Handle>),
    Browser(crate::BrowserOperator),
}
impl Authority {
    async fn check(&self, shared: &Shared, caller: &Caller, user: &str) -> Result<(), ServerError> {
        match self {
            Self::Desktop(handle) => {
                shared
                    .ack_access
                    .authorize_write(shared, caller, handle.as_ref(), user)
                    .await
            }
            Self::Browser(browser) => browser.authorize().await,
        }
    }
}

/// Asked last before the send: why the write is given up after all. The
/// answer to a request that fell while it waited must not reach the PLC,
/// which may raise the next one, nor one to a request no longer known to be
/// on (S10b A2-4, server-automation design §4.9).
pub(crate) type GivenUp =
    Arc<dyn Fn() -> Pin<Box<dyn Future<Output = Option<ErrorCode>> + Send>> + Send + Sync>;

/// How long the answer to [`GivenUp`] may take: the gate is held meanwhile.
pub(crate) const GIVEN_UP_LIMIT: Duration = Duration::from_secs(1);

/// Who asked the write the section runs.
enum Source {
    /// A terminal, with what authorizes its user.
    Terminal {
        caller: Caller,
        authority: Authority,
    },
    /// An automation's run (S10b A2-2), and whether its write is given up.
    Automation(RelayAutomation, Option<GivenUp>),
}

impl Source {
    /// The terminal the record names: a registered one checked now (one
    /// revoked sends nothing), or the automation's.
    fn terminal(&self, shared: &Shared) -> Result<TagTerminal, ServerError> {
        match self {
            Self::Terminal { caller, .. } => shared.tag_terminal(caller),
            Self::Automation(..) => Ok(TagTerminal {
                id: None,
                name: AUTOMATION_TERMINAL_NAME.to_owned(),
            }),
        }
    }

    /// The user's authorization; an automation has none to check.
    async fn authorize(&self, shared: &Shared, user: &str) -> Result<(), ServerError> {
        match self {
            Self::Terminal { caller, authority } => authority.check(shared, caller, user).await,
            Self::Automation(..) => Ok(()),
        }
    }

    fn automation(&self) -> Option<&RelayAutomation> {
        match self {
            Self::Automation(automation, _) => Some(automation),
            Self::Terminal { .. } => None,
        }
    }

    /// Without an answer in time, whether the request is on is not known.
    async fn given_up(&self, remaining: Duration) -> Option<ErrorCode> {
        match self {
            Self::Automation(_, Some(given_up)) => {
                tokio::time::timeout(remaining.min(GIVEN_UP_LIMIT), given_up())
                    .await
                    .unwrap_or(Some(ErrorCode::RequestUnknown))
            }
            _ => None,
        }
    }
}

pub(crate) async fn authorized_write(
    shared: Arc<Shared>,
    caller: &Caller,
    request: WriteRequest,
    handle: Authority,
) -> Result<WriteResult, ServerError> {
    valid_request(&request)?;
    handle.check(&shared, caller, &request.user).await?;
    // Refused early, before waiting; checked again under the gate.
    shared.tag_terminal(caller)?;
    let source = Source::Terminal {
        caller: caller.clone(),
        authority: handle,
    };
    gated(shared, request, source).await
}

/// Relays one write of an automation's run (S10b A2-2, §4.12): the same
/// section under the same gate as a terminal's write. Refusals before any
/// send are errors (`hub_mismatch` when the Hub is no longer the one the
/// run fixed); a write that was sent answers with its [`WriteResult`].
/// `given_up` is asked last before the send.
pub(crate) async fn relay_automation_write(
    shared: Arc<Shared>,
    write: AutomationWrite,
    given_up: Option<GivenUp>,
) -> Result<WriteResult, ServerError> {
    let request = automation_request(&write, shared.instance_id())?;
    let automation = RelayAutomation {
        id: write.automation_id,
        name: write.automation_name,
    };
    let source = Source::Automation(automation, given_up);
    gated(shared, request, source).await
}

/// The write an automation asks, in the form of a terminal's: no equipment,
/// `on_behalf_of` as the user, and this start of the server.
fn automation_request(
    write: &AutomationWrite,
    instance: InstanceId,
) -> Result<WriteRequest, ServerError> {
    for (name, value) in [
        ("automationId", &write.automation_id),
        ("automationName", &write.automation_name),
        ("projectId", &write.project_id),
        ("projectDigest", &write.project_digest),
        ("target", &write.target),
        ("hubId", &write.hub_id),
    ] {
        if valid_field(name, value)?.trim().is_empty() {
            return Err(invalid(format!("{name} must not be blank")));
        }
    }
    let request = WriteRequest {
        project_id: write.project_id.clone(),
        project_digest: write.project_digest.clone(),
        equipment_id: String::new(),
        target: write.target.clone(),
        value: write.value.clone(),
        correlation_id: write.correlation_id.clone(),
        user: automation_on_behalf_of(&write.automation_name),
        instance_id: instance,
        hub_id: write.hub_id.clone(),
        hub_generation: write.hub_generation,
    };
    valid_correlation_id(&request.correlation_id)?;
    valid_value(&request.value)?;
    Ok(request)
}

/// Waits for the gate and runs the section in its own task.
async fn gated(
    shared: Arc<Shared>,
    request: WriteRequest,
    source: Source,
) -> Result<WriteResult, ServerError> {
    shared.running()?;
    let pass = shared.write_gate().enter(Turn::Write).await;
    let started = Instant::now();
    // From here the section runs to its end whatever happens to the caller.
    let section = tokio::spawn(section(Arc::clone(&shared), request, source, pass, started));
    match section.await {
        Ok(result) => result,
        Err(_) => Err(ServerError::new(
            ErrorCode::WriteUncertain,
            "the relay of the write stopped unexpectedly; whether the Hub applied it is unknown",
        )),
    }
}

async fn section(
    shared: Arc<Shared>,
    request: WriteRequest,
    source: Source,
    pass: GatePass,
    started: Instant,
) -> Result<WriteResult, ServerError> {
    // The terminal is checked again under the gate: one revoked (or a core
    // stopped) while the write waited sends nothing.
    shared.running()?;
    let terminal = source.terminal(&shared)?;
    let automation = source.automation();
    if shared
        .lock_relay()
        .seen(&terminal, &request.correlation_id, automation.is_some())?
    {
        return Err(ServerError::new(
            ErrorCode::AlreadyRelayed,
            format!(
                "the write {} was already relayed; a write is never sent twice",
                request.correlation_id
            ),
        ));
    }
    let id = RelayId::generate();
    let refused = |code: ErrorCode| {
        let row = NewRow {
            id,
            terminal: &terminal,
            request: &request,
            on_behalf_of: None,
            automation,
        };
        if let Err(error) = shared.lock_relay().insert_refused(&row, code) {
            eprintln!("scada-server: a refused write could not be recorded: {error}");
        }
    };
    // (a) The tag-out check; an automation's write has no equipment and is
    // checked by the external name alone.
    let check = match automation {
        Some(_) => shared.check_target(&request.target),
        None => shared.check_write(&CheckWrite {
            project_id: request.project_id.clone(),
            equipment_id: request.equipment_id.clone(),
            target: request.target.clone(),
        }),
    };
    match check {
        Ok(WriteCheck::Clear) => {}
        Ok(WriteCheck::TaggedOut { tag }) => {
            refused(ErrorCode::TaggedOut);
            return Err(ServerError::new(
                ErrorCode::TaggedOut,
                format!(
                    "{} is tagged out ({}); the write was not sent",
                    tag.equipment_code, tag.reason
                ),
            ));
        }
        Err(error) => {
            if error.code == ErrorCode::TagUnknown {
                refused(ErrorCode::TagUnknown);
            }
            return Err(error);
        }
    }
    // The server's writer (S9b-5b registers its key).
    let Some(writer) = shared.hub_writer() else {
        refused(ErrorCode::HubUnavailable);
        return Err(ServerError::new(
            ErrorCode::HubUnavailable,
            "the server has no Hub write key; the write was not sent",
        ));
    };
    // (b) The row before the send, inside the bounded section.
    let on_behalf_of = match automation {
        // Already `自動:<name>` within the Hub's limit.
        Some(_) => request.user.clone(),
        None => on_behalf_of(&request.user, &terminal.name),
    };
    shared.lock_relay().insert_pending(&NewRow {
        id,
        terminal: &terminal,
        request: &request,
        on_behalf_of: Some(&on_behalf_of),
        automation,
    })?;
    let delays = shared.record_delays();
    if !delays.before_send.is_zero() {
        tokio::time::sleep(delays.before_send).await;
    }
    // A refusal after the `pending` row closes it `refused`, unsent.
    let close_unsent = |pass: GatePass, code: ErrorCode, message: String| {
        drop(pass);
        let closed =
            shared
                .lock_relay()
                .finish(id, RelayOutcome::Refused, Some(code.as_str()), None);
        if let Err(error) = closed {
            eprintln!("scada-server: the refusal of relay {id} could not be recorded: {error}");
        }
        Err(ServerError::new(code, message))
    };
    // (c) The Hub check, the last step before the Hub request so the gap
    // between them is as small as the server can make it (#503 P2, §7.1
    // の 7): the Hub the terminal's confirmation saw (its values, the
    // catalog its host checked) must be the one the server reads now, of
    // the same server start and generation, and the one the writer writes
    // to, so a tag of the same name on another plant's Hub, or a
    // confirmation older than a reconnection or a restart, is never
    // written. The writer's Hub is asked its `hub_id` now, within the
    // section bound, and the link is read again after its answer. Known
    // limit: a Hub swapped behind the same address between this answer
    // and the request below receives the write if the key is valid there;
    // only the Hub checking an expected `hub_id` on the write closes it
    // (upstream; deferred to the Hub redundancy work, design §7 (7)(d)).
    let mismatch = |pass: GatePass| {
        close_unsent(
            pass,
            ErrorCode::HubMismatch,
            "the confirmation saw another Hub, Hub generation or server start than the server writes to now; the write was not sent".into(),
        )
    };
    if !bound_to(&request, shared.instance_id(), &shared.hub_side().link()) {
        return mismatch(pass);
    }
    let remaining = shared.section_bound().saturating_sub(started.elapsed());
    let writes_to = match tokio::time::timeout(remaining, writer.hub_id()).await {
        Ok(Ok(id)) => id,
        Ok(Err(why)) => {
            return close_unsent(
                pass,
                ErrorCode::HubUnavailable,
                format!("the Hub the server writes to could not be identified ({why}); the write was not sent"),
            );
        }
        Err(_) => {
            return close_unsent(
                pass,
                ErrorCode::HubUnavailable,
                "the Hub the server writes to did not answer its status in time; the write was not sent".into(),
            );
        }
    };
    let remaining = shared.section_bound().saturating_sub(started.elapsed());
    match tokio::time::timeout(remaining, source.authorize(&shared, &request.user)).await {
        Ok(Ok(())) => (),
        Ok(Err(error)) => return close_unsent(pass, error.code, error.message),
        Err(_) => {
            return close_unsent(
                pass,
                ErrorCode::SectionTimeout,
                "desktop authorization timed out".into(),
            )
        }
    }
    let remaining = shared.section_bound().saturating_sub(started.elapsed());
    let given_up = source.given_up(remaining).await;
    if !writes_to.is_some_and(|writes| same_hub_id(&request.hub_id, &writes))
        || !bound_to(&request, shared.instance_id(), &shared.hub_side().link())
    {
        return mismatch(pass);
    }
    if let Some(code) = given_up {
        return close_unsent(
            pass,
            code,
            "the request this write answers fell, or is not known to be on; the write was not sent"
                .into(),
        );
    }
    // (d) The Hub request, until its answer or the bound. No request starts
    // once the bound has run out (a slow record): the row is closed unsent.
    let remaining = shared.section_bound().saturating_sub(started.elapsed());
    if remaining.is_zero() {
        return close_unsent(
            pass,
            ErrorCode::SectionTimeout,
            "the write's section ran out before the Hub request; the write was not sent".into(),
        );
    }
    let send = writer.write(HubWrite {
        target: request.target.clone(),
        value: request.value.clone(),
        correlation_id: request.correlation_id.clone(),
        on_behalf_of,
    });
    let answer = match tokio::time::timeout(remaining, send).await {
        Ok(answer) => answer,
        Err(_) => HubAnswer::Uncertain {
            reason: SECTION_TIMEOUT.into(),
            audit_id: None,
        },
    };
    let (outcome, reason, audit_id) = match answer {
        HubAnswer::Accepted { audit_id } => (RelayOutcome::Accepted, None, audit_id),
        HubAnswer::Rejected { reason, audit_id } => {
            (RelayOutcome::Rejected, Some(reason), audit_id)
        }
        HubAnswer::Uncertain { reason, audit_id } => {
            (RelayOutcome::Uncertain, Some(reason), audit_id)
        }
    };
    // The gate is freed as soon as the Hub answers or the bound runs out;
    // the closing record is written outside it. The answer stands even if
    // it cannot be stored: the row then stays `pending` and is finished
    // `uncertain` at the next start.
    drop(pass);
    if !delays.before_finish.is_zero() {
        tokio::time::sleep(delays.before_finish).await;
    }
    if let Err(error) = shared
        .lock_relay()
        .finish(id, outcome, reason.as_deref(), audit_id)
    {
        eprintln!("scada-server: the outcome of relay {id} could not be recorded: {error}");
    }
    Ok(WriteResult {
        relay_id: id,
        outcome,
        reason,
        audit_id,
    })
}

/// Whether the confirmation of `request` saw this start of the server
/// (`instance`) and the Hub of `link` as it is now: connected, the same
/// `hub_id` and the same generation (§7.1 の 7).
fn bound_to(request: &WriteRequest, instance: InstanceId, link: &HubLink) -> bool {
    request.instance_id == instance
        && link.state == HubLinkState::Connected
        && link.generation == request.hub_generation
        && link
            .hub_id
            .as_deref()
            .is_some_and(|now| same_hub_id(&request.hub_id, now))
}

fn valid_request(request: &WriteRequest) -> Result<(), ServerError> {
    for (name, value) in [
        ("projectId", &request.project_id),
        ("projectDigest", &request.project_digest),
        ("equipmentId", &request.equipment_id),
        ("target", &request.target),
        ("hubId", &request.hub_id),
    ] {
        if valid_field(name, value)?.trim().is_empty() {
            return Err(invalid(format!("{name} must not be blank")));
        }
    }
    valid_correlation_id(&request.correlation_id)?;
    let user_chars = request.user.chars().count();
    if user_chars == 0
        || user_chars > MAX_ON_BEHALF_OF_CHARS
        || request.user.chars().any(char::is_control)
    {
        return Err(invalid(format!(
            "user must be 1 to {MAX_ON_BEHALF_OF_CHARS} characters without control characters"
        )));
    }
    valid_value(&request.value)
}

fn valid_correlation_id(id: &str) -> Result<(), ServerError> {
    let id_chars = id.chars().count();
    if id_chars == 0
        || id_chars > MAX_CORRELATION_ID_CHARS
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'))
    {
        return Err(invalid(format!(
            "correlationId must be 1 to {MAX_CORRELATION_ID_CHARS} characters of A-Z a-z 0-9 . _ : -"
        )));
    }
    Ok(())
}

fn valid_value(value: &WriteValue) -> Result<(), ServerError> {
    if let WriteValue::Num(v) = value {
        if !v.is_finite() {
            return Err(invalid("value must be a finite number"));
        }
    }
    Ok(())
}

/// `on_behalf_of` with the terminal's name (§6-3): `利用者名（端末名）`.
/// The Hub takes at most [`MAX_ON_BEHALF_OF_CHARS`]: a longer terminal name
/// is cut and ends with `…`; with no room for it, the user name alone. The
/// relay row keeps both names in full.
pub fn on_behalf_of(user: &str, terminal: &str) -> String {
    let terminal: String = terminal.chars().filter(|c| !c.is_control()).collect();
    let room = MAX_ON_BEHALF_OF_CHARS.saturating_sub(user.chars().count() + 2);
    let terminal_chars = terminal.chars().count();
    if terminal_chars == 0 || room == 0 {
        return user.to_owned();
    }
    if terminal_chars <= room {
        return format!("{user}（{terminal}）");
    }
    if room < 2 {
        return user.to_owned();
    }
    let cut: String = terminal.chars().take(room - 1).collect();
    format!("{user}（{cut}…）")
}

fn invalid(message: impl Into<String>) -> ServerError {
    ServerError::new(ErrorCode::InvalidRequest, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_behalf_of_carries_the_terminal_within_the_hubs_limit() {
        assert_eq!(on_behalf_of("山田", "制御室A"), "山田（制御室A）");
        let long = "x".repeat(200);
        let user = "u".repeat(120);
        let sent = on_behalf_of(&user, &long);
        assert_eq!(sent.chars().count(), MAX_ON_BEHALF_OF_CHARS);
        assert!(sent.ends_with("…）"));
        let full = "u".repeat(127);
        assert_eq!(on_behalf_of(&full, "A"), full);
        let exact = "u".repeat(125);
        assert_eq!(on_behalf_of(&exact, "A"), format!("{exact}（A）"));
    }

    #[test]
    fn an_automations_on_behalf_of_is_cut_to_the_hubs_limit() {
        assert_eq!(automation_on_behalf_of("充填"), "自動:充填");
        let sent = automation_on_behalf_of(&"x".repeat(200));
        assert_eq!(sent.chars().count(), MAX_ON_BEHALF_OF_CHARS);
        assert!(sent.starts_with("自動:"));
        assert_eq!(automation_on_behalf_of("a\nb"), "自動:ab");
    }

    #[tokio::test]
    async fn tag_operations_go_before_waiting_writes_and_keep_their_order() {
        let gate = Arc::new(WriteGate::default());
        let order = Arc::new(Mutex::new(Vec::new()));
        let first = gate.enter(Turn::Write).await;
        let mut tasks = Vec::new();
        for (name, turn) in [
            ("w1", Turn::Write),
            ("t1", Turn::Tag),
            ("w2", Turn::Write),
            ("t2", Turn::Tag),
        ] {
            let (task_gate, order) = (Arc::clone(&gate), Arc::clone(&order));
            tasks.push(tokio::spawn(async move {
                let _pass = task_gate.enter(turn).await;
                order.lock().unwrap().push(name);
            }));
            // Queued in this order.
            while gate.waiting().0 + gate.waiting().1 < tasks.len() {
                tokio::task::yield_now().await;
            }
        }
        assert_eq!(gate.waiting(), (2, 2));
        drop(first);
        for task in tasks {
            task.await.unwrap();
        }
        assert_eq!(*order.lock().unwrap(), ["t1", "t2", "w1", "w2"]);
    }

    #[tokio::test]
    async fn a_waiter_that_went_away_does_not_hold_the_gate() {
        let gate = Arc::new(WriteGate::default());
        let first = gate.enter(Turn::Write).await;
        let gone = {
            let gate = Arc::clone(&gate);
            tokio::spawn(async move {
                let _pass = gate.enter(Turn::Tag).await;
            })
        };
        while gate.waiting().0 == 0 {
            tokio::task::yield_now().await;
        }
        gone.abort();
        let _ = gone.await;
        drop(first);
        let again = tokio::time::timeout(Duration::from_secs(1), gate.enter(Turn::Write)).await;
        assert!(again.is_ok());
    }
}
