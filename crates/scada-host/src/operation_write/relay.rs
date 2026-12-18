//! The send of a checked write through the terminal's server (S9b-5b,
//! scada-server-core §6–§7). The terminal no longer writes to the Hub: its
//! host checks and records the write (§4 1–7 of the operation stage-3
//! design), then asks its server (`POST /api/v1/writes`, or the embedded
//! core in process), which holds the write key and sends it. The answer is
//! mapped to the terminal's record here.
//!
//! - `accepted` is `ok`; `rejected` is the Hub's "did not write", mapped by
//!   its `reason` exactly as the terminal mapped its own Hub errors
//!   ([`classify_write_error`]: `not_sent`・`stopped`・`failed`, an unknown
//!   reason `uncertain`); `uncertain` stays `uncertain`.
//! - A refusal of the server before any send (`tagged_out`, `tag_unknown`,
//!   `hub_unavailable`, `section_timeout`, `record_failed`,
//!   `unknown_terminal`, `unreachable`, ...) is `not_sent` with the code as
//!   the reason.
//! - `write_uncertain` (the answer was lost after the request may have
//!   reached the server), `internal` and `already_relayed` (the server has
//!   a relay of this record id already, so whether it was sent is not this
//!   answer's to say) are `uncertain`. A code this table does not know is
//!   `uncertain` too (fail-closed).
use std::future::Future;
use std::pin::Pin;

use banto_tagclient::{ErrorKind, RequestedValue};
use scada_server::{
    CheckWrite, ErrorCode, InProcessClient, RelayOutcome, ServerClient, ServerError,
    TerminalClient, WriteCheck, WriteRequest, WriteResult, WriteValue,
};

use crate::operation_db::{classify_write_error, Finish, Outcome};
use scada_server::ack_access::desktop::Handle;

/// What the relay answered.
pub type RelayFuture = Pin<Box<dyn Future<Output = Result<WriteResult, ServerError>> + Send>>;

/// What the server answered to the tag-out check (`POST /api/v1/tagout/check`).
pub type CheckFuture = Pin<Box<dyn Future<Output = Result<WriteCheck, ServerError>> + Send>>;

/// What `start` holds while the send is started (the auth lock).
pub type StartGuard<'a> = Box<dyn Send + 'a>;

/// The decision to send (step 8): the auth lock taken and the write checked
/// again under it; `Err` is the refusal's reason, and nothing is sent.
pub type StartSend<'a> =
    Pin<Box<dyn Future<Output = Result<StartGuard<'a>, &'static str>> + Send + 'a>>;

/// The relay's answer to a write started by `start`, or `start`'s refusal.
pub type StartedFuture<'a> = Pin<
    Box<dyn Future<Output = Result<Result<WriteResult, ServerError>, &'static str>> + Send + 'a>,
>;

/// The terminal's way to its server's write (`ServerClient::write`). The
/// product uses the terminal's [`TerminalClient`] (the embedded core in
/// process, or the shared server over HTTP/TLS with the terminal key);
/// tests use the in-process client of a core, or a fake.
///
/// `check` is the host's tag-out check after step 3 (#315 T2,
/// equipment-tagout §5): the same server, asked whether the equipment or
/// its target is tagged out. The relay's own check under the write gate
/// stays the authoritative one.
pub trait WriteRelay: Send + Sync + 'static {
    fn write(&self, request: WriteRequest) -> RelayFuture;
    fn write_as(&self, request: WriteRequest, handle: Option<Handle>) -> RelayFuture {
        if handle.is_some() {
            return Box::pin(async {
                Err(ServerError::new(
                    ErrorCode::AuthUnavailable,
                    "desktop session requires a shared server",
                ))
            });
        }
        self.write(request)
    }
    /// The write started only once `start` answers, for a write in
    /// operation (step 8). By default the send is handed to a task of its
    /// own under `start`'s guard and the guard released without waiting
    /// ([`started_in_task`]); the shared server's client instead holds the
    /// guard until the request was handed to its connection, after the
    /// server's identity was checked (design `tagout-operator-identity.md`
    /// §4 2, [`scada_server::HttpClient::write_started`]).
    fn write_started<'a>(
        &'a self,
        request: WriteRequest,
        handle: Option<Handle>,
        start: StartSend<'a>,
    ) -> StartedFuture<'a> {
        started_in_task(self, request, handle, start)
    }
    fn check(&self, request: CheckWrite) -> CheckFuture;
}

/// `start` awaited, then the send handed to a task of its own under its
/// guard, the guard released at once and the answer awaited (the order of
/// the server's terminal and of writes before operation). A panic of the
/// send task is resumed here, so the write is finished `interrupted`.
pub fn started_in_task<'a, R: WriteRelay + ?Sized>(
    relay: &'a R,
    request: WriteRequest,
    handle: Option<Handle>,
    start: StartSend<'a>,
) -> StartedFuture<'a> {
    Box::pin(async move {
        let guard = start.await?;
        let sending = tokio::spawn(relay.write_as(request, handle));
        drop(guard);
        match sending.await {
            Ok(result) => Ok(result),
            Err(error) => std::panic::resume_unwind(
                error
                    .try_into_panic()
                    .unwrap_or_else(|_| Box::new("the send task was cancelled")),
            ),
        }
    })
}

impl WriteRelay for scada_server::BrowserOperator {
    fn write(&self, request: WriteRequest) -> RelayFuture {
        let operator = self.clone();
        Box::pin(async move { operator.relay(request).await })
    }
    fn check(&self, request: CheckWrite) -> CheckFuture {
        WriteRelay::check(&self.reader(), request)
    }
}
impl WriteRelay for TerminalClient {
    fn write_as(&self, request: WriteRequest, handle: Option<Handle>) -> RelayFuture {
        match (self, handle) {
            (_, None) => WriteRelay::write(self, request),
            (TerminalClient::Shared(client), Some(handle)) => {
                let client = client.clone();
                Box::pin(async move { client.write_as(&request, Some(&handle)).await })
            }
            _ => Box::pin(async {
                Err(ServerError::new(
                    ErrorCode::AuthUnavailable,
                    "desktop session belongs to another server",
                ))
            }),
        }
    }
    fn write_started<'a>(
        &'a self,
        request: WriteRequest,
        handle: Option<Handle>,
        start: StartSend<'a>,
    ) -> StartedFuture<'a> {
        match self {
            TerminalClient::Shared(client) => {
                Box::pin(
                    async move { client.write_started(&request, handle.as_ref(), start).await },
                )
            }
            _ => started_in_task(self, request, handle, start),
        }
    }
    fn write(&self, request: WriteRequest) -> RelayFuture {
        let client = self.clone();
        Box::pin(async move { client.write(&request).await })
    }

    fn check(&self, request: CheckWrite) -> CheckFuture {
        let client = self.clone();
        Box::pin(async move { client.check_write(&request).await })
    }
}

impl WriteRelay for InProcessClient {
    fn write(&self, request: WriteRequest) -> RelayFuture {
        let client = self.clone();
        Box::pin(async move { ServerClient::write(&client, &request).await })
    }

    fn check(&self, request: CheckWrite) -> CheckFuture {
        let client = self.clone();
        Box::pin(async move { ServerClient::check_write(&client, &request).await })
    }
}

/// A terminal whose server cannot be asked now (no registration, the
/// launch's error, ...): every write answers the error, so it is recorded
/// `not_sent` with that code and nothing reaches the Hub.
pub struct NoServer(pub ServerError);

impl WriteRelay for NoServer {
    fn write(&self, _request: WriteRequest) -> RelayFuture {
        let error = self.0.clone();
        Box::pin(async move { Err(error) })
    }

    fn check(&self, _request: CheckWrite) -> CheckFuture {
        let error = self.0.clone();
        Box::pin(async move { Err(error) })
    }
}

/// The value as the server takes it; `None` for a kind it does not know
/// (never sent).
pub(super) fn relay_value(value: &RequestedValue) -> Option<WriteValue> {
    Some(match value {
        RequestedValue::Num(v) => WriteValue::Num(*v),
        RequestedValue::Bool(v) => WriteValue::Bool(*v),
        RequestedValue::Text(v) => WriteValue::Text(v.clone()),
        _ => return None,
    })
}

/// The Hub error kinds a `rejected` relay can name (the server's
/// `RestHubWriter` uses `ErrorKind::as_str`).
const REJECTED_KINDS: [ErrorKind; 10] = [
    ErrorKind::Unauthorized,
    ErrorKind::WriteForbidden,
    ErrorKind::WriteUnavailable,
    ErrorKind::Transport,
    ErrorKind::InvalidEndpoint,
    ErrorKind::InvalidWriteOptions,
    ErrorKind::InvalidTagSelection,
    ErrorKind::WriteRejected,
    ErrorKind::KeyTripped,
    ErrorKind::WriteFailed,
];

/// The terminal's outcome of a `rejected` relay by its reason, as
/// [`classify_write_error`] maps the same kind; any other reason is
/// `uncertain`.
pub fn classify_rejected(reason: Option<&str>) -> Outcome {
    reason
        .and_then(|reason| {
            REJECTED_KINDS
                .into_iter()
                .find(|kind| kind.as_str() == reason)
        })
        .map(classify_write_error)
        .unwrap_or(Outcome::Uncertain)
}

/// The terminal's outcome of a server error to a write.
pub fn classify_relay_error(code: ErrorCode) -> Outcome {
    match code {
        ErrorCode::WriteUncertain | ErrorCode::AlreadyRelayed | ErrorCode::Internal => {
            Outcome::Uncertain
        }
        // Refused (or not reached) before any send.
        ErrorCode::TaggedOut
        | ErrorCode::TagUnknown
        | ErrorCode::HubUnavailable
        | ErrorCode::SectionTimeout
        | ErrorCode::HubMismatch
        | ErrorCode::RecordFailed
        | ErrorCode::UnknownTerminal
        | ErrorCode::Unreachable
        | ErrorCode::ServerStopped
        | ErrorCode::NotRegistered
        | ErrorCode::NotEmbedded
        | ErrorCode::WrongService
        | ErrorCode::CertificateMismatch
        | ErrorCode::InvalidRequest
        | ErrorCode::StorageFailed
        | ErrorCode::SettingCorrupt
        | ErrorCode::SettingMissing
        | ErrorCode::InvalidSetting
        | ErrorCode::AlarmPermissionDenied
        | ErrorCode::AlarmSessionExpired
        | ErrorCode::AuthUnavailable
        | ErrorCode::ProjectChanged
        | ErrorCode::UnknownEquipment => Outcome::NotSent,
        _ => Outcome::Uncertain,
    }
}

/// The finish of the terminal's row for the relay's answer.
pub fn finish_of_relay(result: &Result<WriteResult, ServerError>, finished_at_ms: i64) -> Finish {
    match result {
        Ok(answer) => {
            let outcome = match answer.outcome {
                RelayOutcome::Accepted => Outcome::Ok,
                RelayOutcome::Rejected => classify_rejected(answer.reason.as_deref()),
                // `pending` and `refused` are never an answer to a sent
                // write; whether it was written is not known.
                RelayOutcome::Uncertain | RelayOutcome::Pending | RelayOutcome::Refused => {
                    Outcome::Uncertain
                }
            };
            Finish {
                outcome,
                reason: answer.reason.clone(),
                audit_id: answer.audit_id,
                finished_at_ms,
            }
        }
        Err(error) => Finish {
            outcome: classify_relay_error(error.code),
            reason: Some(error.code.as_str().into()),
            audit_id: None,
            finished_at_ms,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(outcome: RelayOutcome, reason: Option<&str>) -> Result<WriteResult, ServerError> {
        Ok(WriteResult {
            relay_id: scada_server::RelayId::generate(),
            outcome,
            reason: reason.map(str::to_owned),
            audit_id: Some(3),
        })
    }

    #[test]
    fn relay_answers_map_to_the_terminal_outcomes() {
        let ok = finish_of_relay(&answer(RelayOutcome::Accepted, None), 1);
        assert_eq!((ok.outcome, ok.audit_id), (Outcome::Ok, Some(3)));
        for (reason, outcome) in [
            ("write_rejected", Outcome::NotSent),
            ("unauthorized", Outcome::NotSent),
            ("transport", Outcome::NotSent),
            ("key_tripped", Outcome::Stopped),
            ("write_failed", Outcome::Failed),
            ("something_new", Outcome::Uncertain),
        ] {
            let finish = finish_of_relay(&answer(RelayOutcome::Rejected, Some(reason)), 1);
            assert_eq!(finish.outcome, outcome, "{reason}");
            assert_eq!(finish.reason.as_deref(), Some(reason));
        }
        let uncertain = finish_of_relay(&answer(RelayOutcome::Uncertain, Some("timeout")), 1);
        assert_eq!(uncertain.outcome, Outcome::Uncertain);
    }

    #[test]
    fn server_errors_are_not_sent_unless_the_write_may_have_gone() {
        for (code, outcome) in [
            (ErrorCode::TaggedOut, Outcome::NotSent),
            (ErrorCode::TagUnknown, Outcome::NotSent),
            (ErrorCode::HubUnavailable, Outcome::NotSent),
            (ErrorCode::SectionTimeout, Outcome::NotSent),
            (ErrorCode::HubMismatch, Outcome::NotSent),
            (ErrorCode::RecordFailed, Outcome::NotSent),
            (ErrorCode::UnknownTerminal, Outcome::NotSent),
            (ErrorCode::Unreachable, Outcome::NotSent),
            (ErrorCode::WriteUncertain, Outcome::Uncertain),
            (ErrorCode::AlreadyRelayed, Outcome::Uncertain),
            (ErrorCode::Internal, Outcome::Uncertain),
        ] {
            let finish = finish_of_relay(&Err(ServerError::new(code, "x")), 1);
            assert_eq!(finish.outcome, outcome, "{code:?}");
            assert_eq!(finish.reason.as_deref(), Some(code.as_str()));
            assert_eq!(finish.audit_id, None);
        }
    }
}
