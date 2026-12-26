use std::fmt;

use serde::{Deserialize, Serialize};

/// Error codes of the server API (design §5). Each maps to
/// `{ "error": { "code": "<snake_case>", "message": "..." } }`.
///
/// Only the codes the current stage produces are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// Another core already holds this profile directory.
    AlreadyRunning,
    /// A profile file exists but cannot be read as the current format. It is
    /// left untouched.
    ProfileCorrupt,
    /// The profile directory or one of its files could not be read or written.
    StorageFailed,
    /// The core has been stopped.
    ServerStopped,
    /// The terminal's server connection setting exists but cannot be read as
    /// the current format. It is left untouched (S9b-2).
    SettingCorrupt,
    /// The connection setting of a configured terminal is gone (S9b-2,
    /// #483 owner). Stored again explicitly, never defaulted.
    SettingMissing,
    /// A connection setting to store is not valid (S9b-2).
    InvalidSetting,
    /// The terminal key is missing, unknown or revoked (S9b-3, design §3-6).
    UnknownTerminal,
    /// The server answering is not the configured `serviceId` (S9b-3,
    /// design §3-10). Produced by the client before it sends its key.
    WrongService,
    /// The server's TLS certificate is not the one whose fingerprint the
    /// terminal was configured with (S9b-4a, design §5.1). Produced by the
    /// client during the TLS handshake, before it sends any request.
    CertificateMismatch,
    /// A request body or parameter is not valid (S9b-3).
    InvalidRequest,
    /// The client cannot reach the server (S9b-3). Produced by the client.
    Unreachable,
    /// The host could not listen on its loopback port (S9b-3b). The
    /// embedded core still serves this terminal.
    ListenFailed,
    /// This shared terminal has no terminal key for its server yet (S9b-3b).
    NotRegistered,
    /// An operation of the server's terminal asked of a terminal that does
    /// not embed the server (S9b-3b).
    NotEmbedded,
    /// This shared terminal already holds a registration that is not revoked;
    /// registering again would leave the old one on the server (S9b-3b2,
    /// #487 owner).
    AlreadyRegistered,
    /// The equipment or one of its targets is tagged out (#315).
    TaggedOut,
    /// The tags cannot be checked: the server is unreachable, or its tag
    /// state cannot be trusted (missing, restored, unreadable) (#315).
    TagUnknown,
    /// The equipment already has a tag (#315).
    AlreadyTagged,
    /// The tag to remove is not the equipment's tag any more (#315).
    TagChanged,
    /// The change could not be recorded, so it was not made (#315).
    RecordFailed,
    /// The server cannot verify the user in this phase (#315, core §3-7).
    AuthUnavailable,
    /// The equipment is not in the terminal's applied Project. Produced by
    /// the terminal's host before it asks the server (#315 T1b2).
    UnknownEquipment,
    /// The request names another Project than the terminal's applied one
    /// (or none is applied). Produced by the terminal's host (#315 T1b2).
    ProjectChanged,
    /// The server has no Hub write key (or no way to reach the Hub), so
    /// the write was not sent (S9b-5a, design §6-4).
    HubUnavailable,
    /// The write may have reached the Hub but its answer was not received:
    /// the connection to the server was lost or timed out after the request
    /// was sent. Produced by the client (design §6-4); never sent again.
    WriteUncertain,
    /// The terminal already asked a write with this correlation id; the
    /// server never sends a write twice (S9b-5a).
    AlreadyRelayed,
    /// The write's section under the gate ran out before the Hub request
    /// could start (a slow relay record), so the write was not sent
    /// (S9b-5a, design §6-8).
    SectionTimeout,
    /// The Hub the terminal checked the write against (its read connection)
    /// is not the Hub the server's writer writes to, or the terminal named
    /// none, so the write was not sent (S9b-5b, design §6-4).
    HubMismatch,
    /// The answer of an automation to the PLC was given up before it was
    /// sent: the request it answers fell while the write waited (S10b A2-4,
    /// server-automation design §4.9).
    RequestWithdrawn,
    /// The same, put off: whether the request is still on was not known when
    /// the write was to be sent.
    RequestUnknown,
    /// The server cannot reach the Hub it reads: refused, out of reach or
    /// not within 5 s (PR-R1, §7.1 の 9).
    HubUnreachable,
    /// The Hub refused the server's read key (401 / 403).
    HubKeyInvalid,
    /// The Hub answered its status but has no write contract. Only for a
    /// Hub that answered (§3.3).
    HubUnsupported,
    /// The Hub answered without a `hub_id`, so what it answers cannot be
    /// tied to one Hub.
    HubUnidentified,
    /// The Hub changed (its `hub_id` or the server's Hub generation)
    /// between the reads of one query, so nothing of it is returned.
    HubChanged,
    /// The server has no Hub reader. Not `hub_unavailable`, which is about
    /// the writer.
    HubNoReader,
    /// A values subscription asked more tags than one terminal (4096) or
    /// the whole server (8192) may want (PR-R2, §7.1 の 8).
    TooManyTags,
    /// The pairing does not exist, its token is missing or wrong, or it
    /// was dropped (段階 3, design §5.4.6).
    PairingUnknown,
    /// The pairing's 2 minutes are over; nothing was changed.
    PairingExpired,
    /// The server's operator refused the pairing.
    PairingRefused,
    /// This address may not ask for a pairing for a while
    /// (`retryAfterSecs`, design §5.4.4).
    PairingLocked,
    /// The server holds as many open pairings as it takes.
    PairingBusy,
    /// The terminal's commitment did not match the server's certificate.
    PairingMismatch,
    /// The terminal side (段階 3 A2, design §5.4.5): the server's answers
    /// did not follow the pairing (e.g. a key before the terminal's user
    /// confirmed the number). The pairing was dropped and nothing was kept.
    PairingProtocol,
    /// The terminal side (design §5.4.5): the clean-up of an earlier
    /// registration's keys is not done, so a new one is not started.
    PairingCleanupPending,
    /// The terminal side (design §5.4.5, #532 Codex): the stored connection
    /// setting is not the one a setting typed by hand was read from (a
    /// pairing stored a new one meanwhile). Nothing was written.
    SavedSettingChanged,
    /// The terminal side (server-settings-permission design §4): the one who
    /// asked for the pairing may not store its registration any more (a
    /// logout, a demotion, another login). Nothing was stored; the terminal
    /// the server registered is named, to revoke.
    PairingNotPermitted,
    /// The alarm server's connection setting changed since the terminal
    /// read what it acts on (the `connectionId` it sent is not the current
    /// one); nothing was sent to the alarm server (#480, alarm design
    /// §3.3).
    AlarmConnectionChanged,
    /// The alarm server refused the server's read key (401 / 403, close
    /// 1008) (alarm design §5.1).
    AlarmKeyInvalid,
    /// No alarm server is configured.
    AlarmNotConfigured,
    /// The alarm server did not answer, not in time, or not in its shape.
    AlarmUnreachable,
    /// The alarm server's certificate is not the configured fingerprint;
    /// nothing was sent.
    AlarmCertificateMismatch,
    /// The alarm server refused the request (its 4xx / 5xx other than
    /// 401 / 403). Its status and error body come back unchanged in
    /// [`ServerError::upstream`] (alarm design §3.3, §5.3).
    AlarmRejected,
    /// The alarm server refused the person's session (401 on a request
    /// carrying the person's token: expired, logged out, or the alarm
    /// server restarted). The terminal drops the session (#480 P6b-3,
    /// alarm design §6.2).
    AlarmSessionExpired,
    /// The alarm server refused the person's request with 403: the user
    /// lacks the permission (`alarm.ack`, `alarm.define`). The session
    /// stays (alarm design §6.2).
    AlarmPermissionDenied,
    /// The alarm server refused the user name or password (alarm design
    /// §6.1). Never retried.
    AlarmLoginFailed,
    /// The alarm server locked the login out after failures (429): wait,
    /// then try again (alarm design §3.3).
    AlarmLoginLocked,
    /// A person's request (ACK, logout) may have reached the alarm server,
    /// but no answer came: the result is unknown. It is never sent again;
    /// the terminal reads the alarms again (alarm design §6.2).
    AlarmUncertain,
    /// The terminal's person session is no longer the one the screen
    /// showed (another login or a logout came in between): the ACK is not
    /// sent; the screen reads the session again (#548 owner, alarm design
    /// §6.2). Only the terminal host gives it.
    AlarmSessionChanged,
    /// The server's alarm source is the provisional Engine, not the alarm
    /// server: the definitions are not applied there (two judges would run
    /// at once). Nothing was sent; switch the source first (#480 P6b-4a,
    /// alarm design §4, §7).
    AlarmSourceProvisional,
    /// The list has `labels`, and the alarm server's version does not
    /// support them (its snapshot has no history position); nothing was
    /// sent (alarm labels design §5).
    AlarmLabelsUnsupported,
    /// The same, but whether it supports them could not be read; nothing
    /// was sent.
    AlarmLabelsUnconfirmed,
    /// The definitions applied on the alarm server are not the ones the
    /// translations are for; nothing was stored (#607 L5b).
    AlarmDefinitionsChanged,
    /// Other alarm translations were applied since the screen read them;
    /// nothing was stored (#607 L5b).
    AlarmTranslationsChanged,
    /// The switch to the alarm server was refused: the provisional Engine,
    /// once stopped, still keeps unacked occurrences (`unackedCount`); the
    /// source went back to `provisional` (#480 P6b-5a, alarm design §7 ②).
    /// Only the terminal host gives it.
    ProvisionalUnackedRemain,
    /// The source was not put back to `provisional`: the alarm server's
    /// definitions `GET` did not confirm `not_applied` (applied, or not
    /// confirmed), so two judges could run (#480 P6b-5a, design §7 ③).
    /// Only the terminal host gives it.
    ProvisionalRevertUnconfirmed,
    /// A defect in the server (e.g. a response that cannot be encoded).
    Internal,
}

impl ErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AlreadyRunning => "already_running",
            Self::ProfileCorrupt => "profile_corrupt",
            Self::StorageFailed => "storage_failed",
            Self::ServerStopped => "server_stopped",
            Self::SettingCorrupt => "setting_corrupt",
            Self::SettingMissing => "setting_missing",
            Self::InvalidSetting => "invalid_setting",
            Self::UnknownTerminal => "unknown_terminal",
            Self::WrongService => "wrong_service",
            Self::CertificateMismatch => "certificate_mismatch",
            Self::InvalidRequest => "invalid_request",
            Self::Unreachable => "unreachable",
            Self::ListenFailed => "listen_failed",
            Self::NotRegistered => "not_registered",
            Self::NotEmbedded => "not_embedded",
            Self::AlreadyRegistered => "already_registered",
            Self::TaggedOut => "tagged_out",
            Self::TagUnknown => "tag_unknown",
            Self::AlreadyTagged => "already_tagged",
            Self::TagChanged => "tag_changed",
            Self::RecordFailed => "record_failed",
            Self::AuthUnavailable => "auth_unavailable",
            Self::UnknownEquipment => "unknown_equipment",
            Self::ProjectChanged => "project_changed",
            Self::HubUnavailable => "hub_unavailable",
            Self::WriteUncertain => "write_uncertain",
            Self::AlreadyRelayed => "already_relayed",
            Self::SectionTimeout => "section_timeout",
            Self::HubMismatch => "hub_mismatch",
            Self::RequestWithdrawn => "request_withdrawn",
            Self::RequestUnknown => "request_unknown",
            Self::HubUnreachable => "hub_unreachable",
            Self::HubKeyInvalid => "hub_key_invalid",
            Self::HubUnsupported => "hub_unsupported",
            Self::HubUnidentified => "hub_unidentified",
            Self::HubChanged => "hub_changed",
            Self::HubNoReader => "hub_no_reader",
            Self::TooManyTags => "too_many_tags",
            Self::PairingUnknown => "pairing_unknown",
            Self::PairingExpired => "pairing_expired",
            Self::PairingRefused => "pairing_refused",
            Self::PairingLocked => "pairing_locked",
            Self::PairingBusy => "pairing_busy",
            Self::PairingMismatch => "pairing_mismatch",
            Self::PairingProtocol => "pairing_protocol",
            Self::PairingCleanupPending => "pairing_cleanup_pending",
            Self::SavedSettingChanged => "saved_setting_changed",
            Self::PairingNotPermitted => "pairing_not_permitted",
            Self::AlarmConnectionChanged => "alarm_connection_changed",
            Self::AlarmKeyInvalid => "alarm_key_invalid",
            Self::AlarmNotConfigured => "alarm_not_configured",
            Self::AlarmUnreachable => "alarm_unreachable",
            Self::AlarmCertificateMismatch => "alarm_certificate_mismatch",
            Self::AlarmRejected => "alarm_rejected",
            Self::AlarmSessionExpired => "alarm_session_expired",
            Self::AlarmPermissionDenied => "alarm_permission_denied",
            Self::AlarmLoginFailed => "alarm_login_failed",
            Self::AlarmLoginLocked => "alarm_login_locked",
            Self::AlarmUncertain => "alarm_uncertain",
            Self::AlarmSessionChanged => "alarm_session_changed",
            Self::AlarmSourceProvisional => "alarm_source_provisional",
            Self::AlarmLabelsUnsupported => "alarm_labels_unsupported",
            Self::AlarmLabelsUnconfirmed => "alarm_labels_unconfirmed",
            Self::AlarmDefinitionsChanged => "alarm_definitions_changed",
            Self::AlarmTranslationsChanged => "alarm_translations_changed",
            Self::ProvisionalUnackedRemain => "provisional_unacked_remain",
            Self::ProvisionalRevertUnconfirmed => "provisional_revert_unconfirmed",
            Self::Internal => "internal",
        }
    }
}

/// An error of the server API: a code and a human-readable message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerError {
    pub code: ErrorCode,
    pub message: String,
    /// The terminal the server registered when this terminal could not keep
    /// its key (`storage_failed` of a registration, #487 owner): the one to
    /// revoke on the server. Absent otherwise.
    #[serde(
        default,
        rename = "terminalId",
        skip_serializing_if = "Option::is_none"
    )]
    pub terminal_id: Option<crate::TerminalId>,
    /// The seconds until a `pairing_locked` address may ask again (design
    /// §5.4.4). Absent otherwise.
    #[serde(
        default,
        rename = "retryAfterSecs",
        skip_serializing_if = "Option::is_none"
    )]
    pub retry_after_secs: Option<u64>,
    /// The alarm server's own error answer of an `alarm_rejected` (its
    /// status and body, unchanged). Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<Box<AlarmUpstreamError>>,
    /// The unacked occurrences left of a `provisional_unacked_remain`.
    /// Absent otherwise.
    #[serde(
        default,
        rename = "unackedCount",
        skip_serializing_if = "Option::is_none"
    )]
    pub unacked_count: Option<u64>,
}

/// The alarm server's error answer, passed through as it came: the HTTP
/// status and the body `{ "kind", "message", … }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlarmUpstreamError {
    pub status: u16,
    pub body: serde_json::Value,
}

impl ServerError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            terminal_id: None,
            retry_after_secs: None,
            upstream: None,
            unacked_count: None,
        }
    }

    /// The same error naming the terminal it concerns.
    pub fn with_terminal(mut self, id: crate::TerminalId) -> Self {
        self.terminal_id = Some(id);
        self
    }

    pub(crate) fn storage(context: &str, err: impl fmt::Display) -> Self {
        Self::new(ErrorCode::StorageFailed, format!("{context}: {err}"))
    }

    pub fn stopped() -> Self {
        Self::new(ErrorCode::ServerStopped, "the server core has been stopped")
    }

    /// The response body of this error: `{ "error": { "code", "message" } }`.
    pub fn into_body(self) -> ErrorBody {
        ErrorBody { error: self }
    }
}

impl fmt::Display for ServerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for ServerError {}

/// The wire envelope of an error response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub error: ServerError,
}
