//! Contract tests of a person's alarm server session through the server
//! (#480 P6b-3, alarm server connection design §3.3, §6): the login with
//! its permissions, the logout and the ACK, in process and over HTTP,
//! against the fake alarm server.
//!
//! What must hold: the token and the password are relayed, never kept or
//! told; nothing is sent again; a 401 of the person's token is
//! `alarm_session_expired` while the read key's mirror keeps flowing; a
//! 403 is `alarm_permission_denied`; a stale connection id sends nothing.

mod support;

use std::path::Path;
use std::time::Duration;

use scada_server::{
    AlarmAckItem, AlarmAckOutcome, AlarmAckRequest, AlarmConnectionId, AlarmEvents, AlarmLogin,
    AlarmLoginRequest, AlarmLogoutRequest, AlarmPassword, ErrorCode, HubLinkState, MirrorEvent,
    ServerCore, ServerError, TerminalAlarms, TerminalClient,
};
use serde_json::{json, Value};
use support::alarm::{change, snapshot, FakeAlarmServer, Step, READ_KEY, SESSION_TOKEN};
use support::reader::MockReader;
use support::{TempProfile, HUB_A};

const WAIT: Duration = Duration::from_secs(20);
const PASSWORD: &str = "pass-word-that-must-not-leak";
const LOGIN: &str = "/api/auth/login";
const IDENTITY: &str = "/api/auth/identity";
const LOGOUT: &str = "/api/auth/logout";
const ACK: &str = "/api/v1/alarms/ack";

#[derive(Clone, Copy)]
enum Way {
    InProcess,
    Http,
}

/// Runs a check in process and over HTTP.
macro_rules! two_ways {
    ($check:ident) => {
        mod $check {
            #[tokio::test]
            async fn in_process() {
                super::$check(super::Way::InProcess).await;
            }

            #[tokio::test]
            async fn http() {
                super::$check(super::Way::Http).await;
            }
        }
    };
}

async fn terminal(way: Way, core: &ServerCore) -> TerminalClient {
    match way {
        Way::InProcess => TerminalClient::Embedded(core.client()),
        Way::Http => {
            let url = support::serve(core).await;
            let target = support::target(core, &url);
            let registered = support::register(core, &target.url, "alarm-session").await;
            let client = scada_server::HttpClient::new(&target).expect("client");
            TerminalClient::Shared(client.with_key(registered.terminal_key))
        }
    }
}

/// A started core whose alarm server is `fake` (no stream needed).
async fn configured(fake: &FakeAlarmServer) -> (TempProfile, ServerCore, AlarmConnectionId) {
    let alarm_url = fake.serve().await;
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let connection = core
        .set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set");
    (profile, core, connection)
}

fn login_request(connection_id: AlarmConnectionId) -> AlarmLoginRequest {
    AlarmLoginRequest {
        connection_id,
        username: "op".into(),
        password: AlarmPassword::new(PASSWORD),
    }
}

async fn login(client: &TerminalClient, connection: AlarmConnectionId) -> AlarmLogin {
    client
        .alarm_login(&login_request(connection))
        .await
        .expect("login")
}

fn items() -> Vec<AlarmAckItem> {
    vec![
        AlarmAckItem {
            id: "a1".into(),
            occurrence: "o1".into(),
            recurrence: 2,
        },
        AlarmAckItem {
            id: "a2".into(),
            occurrence: "o9".into(),
            recurrence: 1,
        },
    ]
}

fn ack_of(connection_id: AlarmConnectionId) -> AlarmAckRequest {
    AlarmAckRequest {
        connection_id,
        items: items(),
    }
}

/// Neither secret in an error's text or `Debug`.
fn tells_no_secret(error: &ServerError) {
    let told = format!("{error} {error:?} {}", json!(error.clone().into_body()));
    assert!(
        !told.contains(SESSION_TOKEN),
        "error exposed a session token"
    );
    assert!(!told.contains(PASSWORD), "error exposed a password");
}

/// Neither secret in any file under `dir` (the server's profile: its
/// settings, records and logs).
fn no_secret_in_files(dir: &Path) {
    for entry in std::fs::read_dir(dir).expect("read dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            no_secret_in_files(&path);
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        for secret in [SESSION_TOKEN, PASSWORD] {
            assert!(
                !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
                "{} holds a secret",
                path.display()
            );
        }
    }
}

// ---- the login ----

two_ways!(the_login_relays_once_and_reads_the_permissions);
async fn the_login_relays_once_and_reads_the_permissions(way: Way) {
    let fake = FakeAlarmServer::default();
    let (profile, core, connection) = configured(&fake).await;
    let client = terminal(way, &core).await;

    let login = login(&client, connection).await;
    assert_eq!(login.connection_id, connection);
    assert_eq!(login.username, "op");
    assert!(login.can_ack && !login.can_define, "{login:?}");
    assert!(!format!("{login:?}").contains(SESSION_TOKEN));
    assert!(!format!("{:?}", login_request(connection)).contains(PASSWORD));

    let logins = fake.relayed_to(LOGIN);
    assert_eq!(logins.len(), 1);
    assert_eq!(logins[0].authorization, None, "no token on the login");
    assert_eq!(logins[0].banto_client.as_deref(), Some("banto"));
    let body: Value = serde_json::from_slice(&logins[0].body).unwrap();
    assert_eq!(body, json!({ "username": "op", "password": PASSWORD }));
    let identity = fake.relayed_to(IDENTITY);
    assert_eq!(identity.len(), 1);
    assert_eq!(
        identity[0].authorization.as_deref(),
        Some(&*format!("Bearer {SESSION_TOKEN}"))
    );

    // `alarm.define` alone: no ACK.
    fake.answer(
        IDENTITY,
        200,
        json!({ "id": "u2", "permissions": ["alarm.define"] }),
    );
    let login = client
        .alarm_login(&login_request(connection))
        .await
        .expect("login");
    assert!(!login.can_ack && login.can_define, "{login:?}");
    no_secret_in_files(profile.path());
}

two_ways!(a_wrong_password_and_a_lockout_are_told_apart_and_not_retried);
async fn a_wrong_password_and_a_lockout_are_told_apart_and_not_retried(way: Way) {
    let fake = FakeAlarmServer::default();
    let (_profile, core, connection) = configured(&fake).await;
    let client = terminal(way, &core).await;

    fake.answer(
        LOGIN,
        200,
        json!({ "success": false, "error": format!("invalid credentials: {PASSWORD}") }),
    );
    let error = client
        .alarm_login(&login_request(connection))
        .await
        .expect_err("wrong");
    assert_eq!(error.code, ErrorCode::AlarmLoginFailed);
    tells_no_secret(&error);

    fake.answer(
        LOGIN,
        429,
        json!({ "kind": "too_many_requests", "message": format!("locked: {PASSWORD} {SESSION_TOKEN}") }),
    );
    let error = client
        .alarm_login(&login_request(connection))
        .await
        .expect_err("locked");
    assert_eq!(error.code, ErrorCode::AlarmLoginLocked);
    tells_no_secret(&error);

    fake.answer(
        LOGIN,
        500,
        json!({ "kind": "internal", "message": format!("login: {PASSWORD}") }),
    );
    let error = client
        .alarm_login(&login_request(connection))
        .await
        .expect_err("500");
    assert_eq!(error.code, ErrorCode::AlarmRejected);
    assert_eq!(error.upstream.as_ref().map(|u| u.status), Some(500));
    tells_no_secret(&error);
    assert_eq!(fake.relayed_to(LOGIN).len(), 3, "each sent once");
    assert!(fake.relayed_to(IDENTITY).is_empty());

    let error = client
        .alarm_login(&AlarmLoginRequest {
            connection_id: connection,
            username: "op".into(),
            password: AlarmPassword::new(""),
        })
        .await
        .expect_err("empty");
    assert_eq!(error.code, ErrorCode::InvalidRequest);
    assert_eq!(
        fake.relayed_to(LOGIN).len(),
        3,
        "an empty password is not sent"
    );
}

two_ways!(a_failed_identity_read_logs_the_new_session_out);
async fn a_failed_identity_read_logs_the_new_session_out(way: Way) {
    let fake = FakeAlarmServer::default();
    let (_profile, core, connection) = configured(&fake).await;
    let client = terminal(way, &core).await;
    fake.answer(IDENTITY, 403, json!({ "kind": "forbidden" }));

    let error = client
        .alarm_login(&login_request(connection))
        .await
        .expect_err("403");
    assert_eq!(error.code, ErrorCode::AlarmPermissionDenied);
    tells_no_secret(&error);
    tokio::time::timeout(WAIT, async {
        while fake.relayed_to(LOGOUT).is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the fresh session is logged out");
    assert_eq!(
        fake.relayed_to(LOGOUT)[0].authorization.as_deref(),
        Some(&*format!("Bearer {SESSION_TOKEN}"))
    );
}

// ---- the ACK ----

two_ways!(the_ack_is_relayed_with_the_token_and_the_banto_marker);
async fn the_ack_is_relayed_with_the_token_and_the_banto_marker(way: Way) {
    let fake = FakeAlarmServer::default();
    let (profile, core, connection) = configured(&fake).await;
    let client = terminal(way, &core).await;
    let login = login(&client, connection).await;
    fake.answer(
        ACK,
        200,
        json!({ "results": [
            { "id": "a1", "occurrence": "o1", "recurrence": 2, "result": "accepted" },
            { "id": "a2", "occurrence": "o9", "recurrence": 1, "result": "other_occurrence" }
        ] }),
    );

    let answer = client
        .alarm_ack(&ack_of(login.connection_id), &login.token)
        .await
        .expect("ack");
    assert_eq!(answer.connection_id, connection);
    let outcomes: Vec<_> = answer.results.iter().map(|r| r.result).collect();
    assert_eq!(
        outcomes,
        [AlarmAckOutcome::Accepted, AlarmAckOutcome::OtherOccurrence]
    );
    assert_eq!(answer.results[1].item.occurrence, "o9");

    let acks = fake.relayed_to(ACK);
    assert_eq!(acks.len(), 1);
    assert_eq!(acks[0].method, "POST");
    assert_eq!(
        acks[0].authorization.as_deref(),
        Some(&*format!("Bearer {SESSION_TOKEN}"))
    );
    assert_eq!(acks[0].banto_client.as_deref(), Some("banto"));
    let body: Value = serde_json::from_slice(&acks[0].body).unwrap();
    assert_eq!(
        body,
        json!({ "items": [
            { "id": "a1", "occurrence": "o1", "recurrence": 2 },
            { "id": "a2", "occurrence": "o9", "recurrence": 1 }
        ] }),
        "the items only, never a user name"
    );

    // An unknown result of a newer alarm server is kept as `unknown`.
    fake.answer(
        ACK,
        200,
        json!({ "results": [
            { "id": "a1", "occurrence": "o1", "recurrence": 2, "result": "from_the_future" }
        ] }),
    );
    let answer = client
        .alarm_ack(&ack_of(login.connection_id), &login.token)
        .await
        .expect("ack");
    assert_eq!(answer.results[0].result, AlarmAckOutcome::Unknown);

    // No item, too many items: refused before sending.
    let mut empty = ack_of(login.connection_id);
    empty.items.clear();
    let error = client
        .alarm_ack(&empty, &login.token)
        .await
        .expect_err("empty");
    assert_eq!(error.code, ErrorCode::InvalidRequest);
    assert_eq!(fake.relayed_to(ACK).len(), 2);
    no_secret_in_files(profile.path());
}

two_ways!(a_403_of_the_ack_is_permission_denied);
async fn a_403_of_the_ack_is_permission_denied(way: Way) {
    let fake = FakeAlarmServer::default();
    let (_profile, core, connection) = configured(&fake).await;
    let client = terminal(way, &core).await;
    let login = login(&client, connection).await;
    fake.answer(ACK, 403, json!({ "kind": "forbidden" }));

    let error = client
        .alarm_ack(&ack_of(login.connection_id), &login.token)
        .await
        .expect_err("403");
    assert_eq!(error.code, ErrorCode::AlarmPermissionDenied);
    tells_no_secret(&error);
    assert_eq!(fake.relayed_to(ACK).len(), 1);

    // Another refusal of the alarm server comes back as it came.
    fake.answer(
        ACK,
        400,
        json!({ "kind": "bad_request", "message": "unknown field" }),
    );
    let error = client
        .alarm_ack(&ack_of(login.connection_id), &login.token)
        .await
        .expect_err("400");
    assert_eq!(error.code, ErrorCode::AlarmRejected);
    assert_eq!(error.upstream.as_ref().map(|u| u.status), Some(400));
    assert_eq!(
        error.upstream.as_ref().unwrap().body["message"],
        "unknown field"
    );

    fake.answer(
        ACK,
        400,
        json!({ "kind": "bad_request", "message": "invalid request", "nested": [{"reflected": SESSION_TOKEN}] }),
    );
    let error = client
        .alarm_ack(&ack_of(login.connection_id), &login.token)
        .await
        .expect_err("400");
    assert_eq!(error.code, ErrorCode::AlarmRejected);
    assert_eq!(error.upstream.as_ref().map(|u| u.status), Some(400));
    tells_no_secret(&error);
}

two_ways!(a_stale_connection_id_sends_no_ack_and_no_logout);
async fn a_stale_connection_id_sends_no_ack_and_no_logout(way: Way) {
    let fake = FakeAlarmServer::default();
    let (_profile, core, connection) = configured(&fake).await;
    let client = terminal(way, &core).await;
    let login = login(&client, connection).await;
    let alarm_url = fake.serve().await;
    let current = core
        .set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set again");
    assert_ne!(current, login.connection_id);

    let error = client
        .alarm_ack(&ack_of(login.connection_id), &login.token)
        .await
        .expect_err("stale");
    assert_eq!(error.code, ErrorCode::AlarmConnectionChanged);
    let error = client
        .alarm_logout(
            &AlarmLogoutRequest {
                connection_id: login.connection_id,
            },
            &login.token,
        )
        .await
        .expect_err("stale");
    assert_eq!(error.code, ErrorCode::AlarmConnectionChanged);
    assert!(fake.relayed_to(ACK).is_empty());
    assert!(fake.relayed_to(LOGOUT).is_empty());
}

two_ways!(a_login_for_another_connection_sends_no_password);
async fn a_login_for_another_connection_sends_no_password(way: Way) {
    let fake = FakeAlarmServer::default();
    let (_profile, core, old) = configured(&fake).await;
    let client = terminal(way, &core).await;
    let alarm_url = fake.serve().await;
    let current = core
        .set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set again");
    assert_ne!(current, old);

    // The dialog opened under `old`: the password does not go to the
    // server configured since.
    let error = client
        .alarm_login(&login_request(old))
        .await
        .expect_err("stale");
    assert_eq!(error.code, ErrorCode::AlarmConnectionChanged);
    tells_no_secret(&error);
    assert!(fake.relayed_to(LOGIN).is_empty(), "nothing sent");
    assert!(fake.relayed_to(IDENTITY).is_empty());

    let login = login(&client, current).await;
    assert_eq!(login.connection_id, current);
    assert_eq!(fake.relayed_to(LOGIN).len(), 1);
}

two_ways!(an_unanswered_ack_is_uncertain_and_never_sent_again);
async fn an_unanswered_ack_is_uncertain_and_never_sent_again(way: Way) {
    let fake = FakeAlarmServer::default();
    let (_profile, core, connection) = configured(&fake).await;
    let client = terminal(way, &core).await;
    let login = login(&client, connection).await;
    fake.delay(ACK, Duration::from_secs(7));

    let error = client
        .alarm_ack(&ack_of(login.connection_id), &login.token)
        .await
        .expect_err("no answer");
    assert_eq!(error.code, ErrorCode::AlarmUncertain);
    tells_no_secret(&error);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(fake.relayed_to(ACK).len(), 1, "sent once");
}

// ---- the logout ----

two_ways!(the_logout_is_sent_once_and_a_gone_session_counts_as_logged_out);
async fn the_logout_is_sent_once_and_a_gone_session_counts_as_logged_out(way: Way) {
    let fake = FakeAlarmServer::default();
    let (_profile, core, connection) = configured(&fake).await;
    let client = terminal(way, &core).await;
    let login = login(&client, connection).await;
    let request = AlarmLogoutRequest {
        connection_id: connection,
    };

    let done = client
        .alarm_logout(&request, &login.token)
        .await
        .expect("logout");
    assert_eq!(done.connection_id, connection);
    let logouts = fake.relayed_to(LOGOUT);
    assert_eq!(logouts.len(), 1);
    assert_eq!(
        logouts[0].authorization.as_deref(),
        Some(&*format!("Bearer {SESSION_TOKEN}"))
    );
    assert_eq!(logouts[0].banto_client.as_deref(), Some("banto"));

    fake.answer(LOGOUT, 401, json!({ "kind": "unauthorized" }));
    client
        .alarm_logout(&request, &login.token)
        .await
        .expect("an expired session is logged out");
    assert_eq!(fake.relayed_to(LOGOUT).len(), 2);
}

// ---- a 401 of the person's token leaves the read key's mirror alone ----

async fn next(alarms: &mut TerminalAlarms) -> MirrorEvent {
    tokio::time::timeout(WAIT, alarms.next_event())
        .await
        .expect("a frame in time")
        .expect("the subscription failed")
        .expect("the subscription ended")
}

/// An upstream stream of Hub A: a snapshot, then a change every 100 ms.
fn steady_stream_of_hub_a() -> Vec<Step> {
    let mut steps = vec![snapshot(HUB_A, 1, "s1", 1, 1)];
    for seq in 2..300 {
        steps.push(Step::Wait(100));
        steps.push(change(1, "s1", seq, seq));
    }
    steps
}

async fn connected(core: &ServerCore) -> MockReader {
    let hub = MockReader::connected();
    core.set_hub_reader(Some(hub.reader()));
    tokio::time::timeout(WAIT, async {
        while core.status().expect("status").hub.state != HubLinkState::Connected {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the link is connected in time");
    hub
}

two_ways!(a_401_of_the_ack_is_session_expired_and_the_stream_keeps_flowing);
async fn a_401_of_the_ack_is_session_expired_and_the_stream_keeps_flowing(way: Way) {
    let fake = FakeAlarmServer::default();
    fake.connection(steady_stream_of_hub_a());
    let (profile, core, connection) = configured(&fake).await;
    let _hub = connected(&core).await;
    let client = terminal(way, &core).await;
    let mut alarms = client.alarms().await.expect("alarms");
    loop {
        if matches!(next(&mut alarms).await, MirrorEvent::Snapshot(s) if s.connection_id == connection)
        {
            break;
        }
    }
    let login = login(&client, connection).await;
    fake.answer(ACK, 401, json!({ "kind": "unauthorized" }));

    let error = client
        .alarm_ack(&ack_of(login.connection_id), &login.token)
        .await
        .expect_err("401");
    assert_eq!(error.code, ErrorCode::AlarmSessionExpired);
    tells_no_secret(&error);
    assert_eq!(fake.relayed_to(ACK).len(), 1, "not sent again");

    // The mirror goes on: changes keep coming, never `alarm_key_invalid`.
    let mut changes = 0;
    while changes < 3 {
        match next(&mut alarms).await {
            MirrorEvent::Change(_) => changes += 1,
            MirrorEvent::State(state) => assert_ne!(
                state.state,
                scada_server::MirrorState::AlarmKeyInvalid,
                "{state:?}"
            ),
            _ => {}
        }
    }
    no_secret_in_files(profile.path());
}
