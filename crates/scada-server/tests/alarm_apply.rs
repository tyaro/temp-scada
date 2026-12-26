//! Contract tests of applying the alarm definitions through the server
//! (#480 P6b-4a, alarm server connection design §3.3, §4): the `PUT` and
//! the takeover with a person's session, in process, against the fake
//! alarm server.
//!
//! What must hold: the body and the preconditions go as given to the Hub
//! the server relays; every answer of §4's table comes back with the alarm
//! server's status and `kind`; nothing is sent again; a stale connection
//! id, a provisional source or another Hub on the alarm server sends
//! nothing; the token is never told.

mod support;

use std::time::Duration;

use scada_server::{
    AlarmApplyPrecondition, AlarmApplyRejection, AlarmConnectionId, AlarmDefinitionProblem,
    AlarmDefinitionsPut, AlarmDefinitionsTakeover, AlarmSessionToken, AlarmSource, ErrorCode,
    HubLinkState, ServerCore, ServerError, TerminalClient,
};
use serde_json::{json, Value};
use support::alarm::{FakeAlarmServer, READ_KEY, SESSION_TOKEN};
use support::reader::MockReader;
use support::{TempProfile, HUB_A};

const WAIT: Duration = Duration::from_secs(20);

fn definitions_path() -> String {
    format!("/api/v1/definitions/{HUB_A}")
}

fn takeover_path() -> String {
    format!("/api/v1/definitions/{HUB_A}/takeover")
}

fn token() -> AlarmSessionToken {
    AlarmSessionToken::new(SESSION_TOKEN).expect("token")
}

fn bit(id: &str) -> Value {
    json!({ "id": id, "name": "炉", "enabled": true, "severity": "high",
            "source": { "kind": "bit", "tag": "T1", "activeWhen": true } })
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

/// A started core relaying Hub A, whose alarm server is `fake` (for Hub A)
/// and whose alarm source is the alarm server.
async fn configured(
    fake: &FakeAlarmServer,
) -> (TempProfile, ServerCore, MockReader, AlarmConnectionId) {
    fake.set_detail_hub(Some(HUB_A));
    let alarm_url = fake.serve().await;
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let hub = connected(&core).await;
    let connection = core
        .set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set");
    core.set_alarm_source(AlarmSource::AlarmServer)
        .expect("source");
    (profile, core, hub, connection)
}

fn put_of(
    connection_id: AlarmConnectionId,
    precondition: AlarmApplyPrecondition,
) -> AlarmDefinitionsPut {
    AlarmDefinitionsPut {
        connection_id,
        hub_id: HUB_A.into(),
        project_id: "p1".into(),
        revision: 2,
        hash: "hash-from-the-host".into(),
        definitions: vec![bit("a1"), bit("a2")],
        precondition,
    }
}

fn if_match(etag: &str) -> AlarmApplyPrecondition {
    AlarmApplyPrecondition::IfMatch { etag: etag.into() }
}

fn takeover_of(connection_id: AlarmConnectionId) -> AlarmDefinitionsTakeover {
    AlarmDefinitionsTakeover {
        connection_id,
        hub_id: HUB_A.into(),
        from_project_id: "p0".into(),
        project_id: "p1".into(),
        revision: 1,
        hash: "hash-from-the-host".into(),
        definitions: vec![bit("a1")],
        if_match: "\"h-3-ab\"".into(),
    }
}

fn applied_body(unchanged: bool) -> Value {
    json!({
        "unchanged": unchanged,
        "applied": { "project_id": "p1", "revision": 2, "hash": "hash-from-the-host",
                     "applied_at_ms": 5, "applied_by": "op", "apply_generation": 4 },
        "added": ["a2"], "changed": ["a1"], "removed": ["a9"],
        "display_changed": [], "ended": ["a1"]
    })
}

fn tells_no_token(error: &ServerError) {
    let told = format!("{error} {error:?} {}", json!(error.clone().into_body()));
    assert!(!told.contains(SESSION_TOKEN), "{told}");
}

/// The token in no file under `dir` (the server's profile: its settings,
/// records and logs).
fn no_token_in_files(dir: &std::path::Path) {
    for entry in std::fs::read_dir(dir).expect("read dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            no_token_in_files(&path);
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        assert!(
            !bytes
                .windows(SESSION_TOKEN.len())
                .any(|w| w == SESSION_TOKEN.as_bytes()),
            "{} holds the token",
            path.display()
        );
    }
}

#[tokio::test]
async fn the_put_goes_once_to_the_relayed_hub_with_the_body_and_precondition_as_given() {
    let fake = FakeAlarmServer::default();
    let (profile, core, _hub, connection) = configured(&fake).await;
    let client = TerminalClient::Embedded(core.client());
    fake.answer(&definitions_path(), 200, applied_body(false));

    let answer = client
        .alarm_definitions_put(&put_of(connection, if_match("\"h-3-ab\"")), &token())
        .await
        .expect("applied");
    assert_eq!(answer.connection_id, connection);
    assert_eq!(answer.hub_id, HUB_A);
    assert!(!answer.unchanged);
    assert_eq!(answer.etag.as_deref(), Some("\"relayed\""));
    assert_eq!(
        (answer.applied.revision, answer.applied.apply_generation),
        (2, 4)
    );
    assert_eq!(answer.added, ["a2"]);
    assert_eq!(answer.changed, ["a1"]);
    assert_eq!(answer.removed, ["a9"]);
    assert_eq!(answer.ended, ["a1"]);

    let sent = fake.relayed_to(&definitions_path());
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].method, "PUT");
    assert_eq!(
        sent[0].authorization.as_deref(),
        Some(&*format!("Bearer {SESSION_TOKEN}"))
    );
    assert_eq!(sent[0].banto_client.as_deref(), Some("banto"));
    assert_eq!(sent[0].if_match.as_deref(), Some("\"h-3-ab\""));
    assert_eq!(sent[0].if_none_match, None);
    let body: Value = serde_json::from_slice(&sent[0].body).unwrap();
    assert_eq!(
        body,
        json!({ "project_id": "p1", "revision": 2, "hash": "hash-from-the-host",
                "definitions": [bit("a1"), bit("a2")] }),
        "the hash is passed through, the definitions unchanged"
    );

    // The first apply: `If-None-Match: *`, and the same version is 200
    // `unchanged: true`.
    fake.answer(&definitions_path(), 200, applied_body(true));
    let answer = client
        .alarm_definitions_put(
            &put_of(connection, AlarmApplyPrecondition::NoneApplied),
            &token(),
        )
        .await
        .expect("unchanged");
    assert!(answer.unchanged);
    let sent = fake.relayed_to(&definitions_path());
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].if_none_match.as_deref(), Some("*"));
    assert_eq!(sent[1].if_match, None);
    no_token_in_files(profile.path());
}

#[tokio::test]
async fn the_takeover_goes_with_from_project_id_and_if_match() {
    let fake = FakeAlarmServer::default();
    let (_profile, core, _hub, connection) = configured(&fake).await;
    let client = TerminalClient::Embedded(core.client());
    fake.answer(&takeover_path(), 200, applied_body(false));

    let answer = client
        .alarm_definitions_takeover(&takeover_of(connection), &token())
        .await
        .expect("taken over");
    assert_eq!(answer.removed, ["a9"]);
    let sent = fake.relayed_to(&takeover_path());
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].method, "POST");
    assert_eq!(sent[0].if_match.as_deref(), Some("\"h-3-ab\""));
    let body: Value = serde_json::from_slice(&sent[0].body).unwrap();
    assert_eq!(
        body,
        json!({ "from_project_id": "p0", "project_id": "p1", "revision": 1,
                "hash": "hash-from-the-host", "definitions": [bit("a1")] })
    );
}

#[tokio::test]
async fn each_refusal_of_the_table_comes_back_with_its_status_and_kind() {
    let fake = FakeAlarmServer::default();
    let (_profile, core, _hub, connection) = configured(&fake).await;
    let client = TerminalClient::Embedded(core.client());
    let problems = json!([{ "index": 1, "id": "a2", "field": "source.tag",
                            "code": "empty", "message": "source.tag が空です" }]);
    let cases = [
        (
            404,
            json!({ "kind": "unknown_hub" }),
            AlarmApplyRejection::UnknownHub,
        ),
        (
            400,
            json!({ "kind": "invalid_definitions", "problems": problems }),
            AlarmApplyRejection::InvalidDefinitions {
                problems: vec![AlarmDefinitionProblem {
                    index: 1,
                    id: Some("a2".into()),
                    field: "source.tag".into(),
                    code: "empty".into(),
                    message: "source.tag が空です".into(),
                }],
            },
        ),
        (
            400,
            json!({ "kind": "hash_mismatch", "computed": "abc" }),
            AlarmApplyRejection::HashMismatch,
        ),
        (
            400,
            json!({ "kind": "bad_request" }),
            AlarmApplyRejection::BadRequest,
        ),
        (
            409,
            json!({ "kind": "revision_reused" }),
            AlarmApplyRejection::RevisionReused,
        ),
        (
            409,
            json!({ "kind": "other_project", "current_project_id": "p0" }),
            AlarmApplyRejection::OtherProject {
                current_project_id: Some("p0".into()),
            },
        ),
        (
            412,
            json!({ "kind": "precondition_failed", "current_etag": "\"h-5-cd\"" }),
            AlarmApplyRejection::PreconditionFailed {
                current_etag: Some("\"h-5-cd\"".into()),
            },
        ),
        (
            503,
            json!({ "kind": "store_error" }),
            AlarmApplyRejection::StoreError,
        ),
        (
            503,
            json!({ "kind": "engine_stopped" }),
            AlarmApplyRejection::EngineStopped,
        ),
    ];
    for (n, (status, body, expected)) in cases.into_iter().enumerate() {
        fake.answer(&definitions_path(), status, body.clone());
        let error = client
            .alarm_definitions_put(&put_of(connection, if_match("\"e\"")), &token())
            .await
            .expect_err("refused");
        assert_eq!(error.code, ErrorCode::AlarmRejected, "{body}");
        let upstream = error.upstream.as_deref().expect("upstream");
        assert_eq!(upstream.status, status);
        assert_eq!(upstream.body["kind"], body["kind"], "the kind as it came");
        assert_eq!(AlarmApplyRejection::of(&error), Some(expected));
        tells_no_token(&error);
        assert_eq!(
            fake.relayed_to(&definitions_path()).len(),
            n + 1,
            "once each"
        );
    }

    // The takeover's own refusals.
    let cases = [
        (
            409,
            json!({ "kind": "from_project_mismatch", "current_project_id": "p2" }),
            AlarmApplyRejection::FromProjectMismatch {
                current_project_id: Some("p2".into()),
            },
        ),
        (
            409,
            json!({ "kind": "not_applied" }),
            AlarmApplyRejection::NotApplied,
        ),
        (
            400,
            json!({ "kind": "same_project" }),
            AlarmApplyRejection::SameProject,
        ),
    ];
    for (status, body, expected) in cases {
        fake.answer(&takeover_path(), status, body);
        let error = client
            .alarm_definitions_takeover(&takeover_of(connection), &token())
            .await
            .expect_err("refused");
        assert_eq!(AlarmApplyRejection::of(&error), Some(expected));
    }
}

#[tokio::test]
async fn a_401_is_session_expired_and_a_403_permission_denied() {
    let fake = FakeAlarmServer::default();
    let (_profile, core, _hub, connection) = configured(&fake).await;
    let client = TerminalClient::Embedded(core.client());

    fake.answer(&definitions_path(), 401, json!({ "kind": "unauthorized" }));
    let error = client
        .alarm_definitions_put(&put_of(connection, if_match("\"e\"")), &token())
        .await
        .expect_err("401");
    assert_eq!(error.code, ErrorCode::AlarmSessionExpired);
    tells_no_token(&error);

    fake.answer(&takeover_path(), 403, json!({ "kind": "forbidden" }));
    let error = client
        .alarm_definitions_takeover(&takeover_of(connection), &token())
        .await
        .expect_err("403");
    assert_eq!(error.code, ErrorCode::AlarmPermissionDenied);
}

#[tokio::test]
async fn an_unanswered_put_is_uncertain_and_never_sent_again() {
    let fake = FakeAlarmServer::default();
    let (_profile, core, _hub, connection) = configured(&fake).await;
    let client = TerminalClient::Embedded(core.client());
    fake.delay(&definitions_path(), Duration::from_secs(7));

    let error = client
        .alarm_definitions_put(&put_of(connection, if_match("\"e\"")), &token())
        .await
        .expect_err("no answer");
    assert_eq!(error.code, ErrorCode::AlarmUncertain);
    tells_no_token(&error);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(fake.relayed_to(&definitions_path()).len(), 1, "sent once");
}

#[tokio::test]
async fn a_stale_connection_id_sends_nothing() {
    let fake = FakeAlarmServer::default();
    let (_profile, core, _hub, old) = configured(&fake).await;
    let client = TerminalClient::Embedded(core.client());
    let alarm_url = fake.serve().await;
    let current = core
        .set_alarm_server(&alarm_url, None, READ_KEY)
        .expect("set again");
    assert_ne!(current, old);

    let error = client
        .alarm_definitions_put(&put_of(old, if_match("\"e\"")), &token())
        .await
        .expect_err("stale");
    assert_eq!(error.code, ErrorCode::AlarmConnectionChanged);
    let error = client
        .alarm_definitions_takeover(&takeover_of(old), &token())
        .await
        .expect_err("stale");
    assert_eq!(error.code, ErrorCode::AlarmConnectionChanged);
    assert!(fake.relayed().is_empty(), "nothing sent");
}

#[tokio::test]
async fn another_hub_on_the_alarm_server_sends_nothing() {
    let fake = FakeAlarmServer::default();
    let (_profile, core, _hub, connection) = configured(&fake).await;
    let client = TerminalClient::Embedded(core.client());

    for hub in [Some("hub-other"), None] {
        fake.set_detail_hub(hub);
        let error = client
            .alarm_definitions_put(&put_of(connection, if_match("\"e\"")), &token())
            .await
            .expect_err("another Hub");
        assert_eq!(error.code, ErrorCode::HubMismatch);
        let error = client
            .alarm_definitions_takeover(&takeover_of(connection), &token())
            .await
            .expect_err("another Hub");
        assert_eq!(error.code, ErrorCode::HubMismatch);
    }
    assert!(fake.relayed().is_empty(), "nothing sent");

    // The same Hub spelled in another case is the same Hub.
    fake.set_detail_hub(Some(&HUB_A.to_uppercase()));
    fake.answer(&definitions_path(), 200, applied_body(false));
    client
        .alarm_definitions_put(&put_of(connection, if_match("\"e\"")), &token())
        .await
        .expect("applied");
}

#[tokio::test]
async fn a_hub_other_than_the_one_the_screen_confirmed_sends_nothing() {
    // #549 owner: the same connection, the relayed Hub (and the alarm
    // server's) changed since the screen's `GET`.
    let fake = FakeAlarmServer::default();
    let (_profile, core, _hub, connection) = configured(&fake).await;
    let client = TerminalClient::Embedded(core.client());
    let mut put = put_of(connection, AlarmApplyPrecondition::NoneApplied);
    put.hub_id = "hub-confirmed-before".into();
    let error = client
        .alarm_definitions_put(&put, &token())
        .await
        .expect_err("another Hub");
    assert_eq!(error.code, ErrorCode::HubMismatch);
    let mut over = takeover_of(connection);
    over.hub_id = "hub-confirmed-before".into();
    let error = client
        .alarm_definitions_takeover(&over, &token())
        .await
        .expect_err("another Hub");
    assert_eq!(error.code, ErrorCode::HubMismatch);
    assert!(fake.relayed().is_empty(), "nothing sent");
}

#[tokio::test]
async fn the_provisional_source_sends_nothing() {
    let fake = FakeAlarmServer::default();
    let (_profile, core, _hub, connection) = configured(&fake).await;
    core.set_alarm_source(AlarmSource::Provisional)
        .expect("source");
    let client = TerminalClient::Embedded(core.client());

    let error = client
        .alarm_definitions_put(&put_of(connection, if_match("\"e\"")), &token())
        .await
        .expect_err("provisional");
    assert_eq!(error.code, ErrorCode::AlarmSourceProvisional);
    assert!(fake.relayed().is_empty(), "nothing sent");
}

#[tokio::test]
async fn a_switch_to_provisional_while_the_detail_is_read_sends_nothing() {
    // #549 Codex: switching the source keeps the connection's id, so the
    // source is checked again after the `status/detail` read.
    let fake = FakeAlarmServer::default();
    let (_profile, core, _hub, connection) = configured(&fake).await;
    let client = TerminalClient::Embedded(core.client());
    let mut held = fake.hold_next_read();
    let put = put_of(connection, if_match("\"e\""));
    let token = token();
    let sending = client.alarm_definitions_put(&put, &token);
    tokio::pin!(sending);
    tokio::select! {
        _ = &mut sending => panic!("answered before the detail was read"),
        () = held.arrived() => {}
    }
    core.set_alarm_source(AlarmSource::Provisional)
        .expect("source");
    held.release();
    let error = sending.await.expect_err("provisional");
    assert_eq!(error.code, ErrorCode::AlarmSourceProvisional);
    assert!(
        fake.relayed_to(&definitions_path()).is_empty(),
        "no PUT was sent"
    );
}

const SNAPSHOT_PATH: &str = "/api/v1/alarms/snapshot";

/// The REST snapshot of `hub`, of a version with the history's position or
/// of an older one.
fn rest_snapshot(hub: &str, position: bool) -> Value {
    let mut body = json!({ "generation": 1, "session_id": "s1", "seq": 5, "version": 1,
                           "hub_id": hub, "engine": { "state": "running" }, "conditions": [] });
    if position {
        body["history_id"] = json!("hist-1");
        body["history_seq"] = json!(40);
    }
    body
}

fn labeled(id: &str) -> Value {
    let mut definition = bit(id);
    definition["labels"] = json!({ "class": "major" });
    definition
}

#[tokio::test]
async fn labels_go_only_to_an_alarm_server_that_supports_them_now() {
    let fake = FakeAlarmServer::default();
    let (_profile, core, _hub, connection) = configured(&fake).await;
    let client = TerminalClient::Embedded(core.client());
    fake.answer(&definitions_path(), 200, applied_body(false));
    fake.answer(&takeover_path(), 200, applied_body(false));
    let mut put = put_of(connection, if_match("\"e\""));
    // One of the list is enough.
    put.definitions = vec![bit("a1"), labeled("a2")];
    let mut over = takeover_of(connection);
    over.definitions = vec![labeled("a1")];

    let sent = || {
        (
            fake.relayed_to(&definitions_path()).len(),
            fake.relayed_to(&takeover_path()).len(),
        )
    };
    let refused = |snapshot: (u16, Value), code: ErrorCode| {
        fake.answer(SNAPSHOT_PATH, snapshot.0, snapshot.1);
        let (client, put, over) = (&client, &put, &over);
        async move {
            let error = client
                .alarm_definitions_put(put, &token())
                .await
                .expect_err("the PUT");
            assert_eq!(error.code, code);
            tells_no_token(&error);
            let error = client
                .alarm_definitions_takeover(over, &token())
                .await
                .expect_err("the takeover");
            assert_eq!(error.code, code);
        }
    };

    refused(
        (200, rest_snapshot(HUB_A, false)),
        ErrorCode::AlarmLabelsUnsupported,
    )
    .await;
    assert_eq!(sent(), (0, 0));

    // Supported: both go, with the labels as given.
    fake.answer(SNAPSHOT_PATH, 200, rest_snapshot(HUB_A, true));
    client
        .alarm_definitions_put(&put, &token())
        .await
        .expect("applied");
    client
        .alarm_definitions_takeover(&over, &token())
        .await
        .expect("taken over");
    assert_eq!(sent(), (1, 1));
    let body: Value =
        serde_json::from_slice(&fake.relayed_to(&definitions_path())[0].body).unwrap();
    assert_eq!(body["definitions"], json!([bit("a1"), labeled("a2")]));

    // Put back to the older version under the same setting: the answer of
    // the apply before is not used again. Nor is one that cannot be read.
    for (snapshot, code) in [
        (
            (200, rest_snapshot(HUB_A, false)),
            ErrorCode::AlarmLabelsUnsupported,
        ),
        (
            (503, json!({ "kind": "engine_stopped" })),
            ErrorCode::AlarmLabelsUnconfirmed,
        ),
        ((200, json!({})), ErrorCode::AlarmLabelsUnconfirmed),
        (
            (200, rest_snapshot("hub-other", true)),
            ErrorCode::AlarmLabelsUnconfirmed,
        ),
        (
            (401, json!({ "kind": "unauthorized" })),
            ErrorCode::AlarmKeyInvalid,
        ),
    ] {
        refused(snapshot, code).await;
        assert_eq!(sent(), (1, 1), "nothing sent");
    }
}

#[tokio::test]
async fn definitions_without_labels_are_applied_without_reading_the_snapshot() {
    let fake = FakeAlarmServer::default();
    let (_profile, core, _hub, connection) = configured(&fake).await;
    let client = TerminalClient::Embedded(core.client());
    fake.answer(&definitions_path(), 200, applied_body(false));
    fake.answer(SNAPSHOT_PATH, 200, rest_snapshot(HUB_A, false));
    client
        .alarm_definitions_put(&put_of(connection, if_match("\"e\"")), &token())
        .await
        .expect("applied to an older alarm server");
    assert!(fake.relayed_to(SNAPSHOT_PATH).is_empty());
}

#[tokio::test]
async fn a_shared_terminal_cannot_apply() {
    let fake = FakeAlarmServer::default();
    let (_profile, core, _hub, connection) = configured(&fake).await;
    let url = support::serve(&core).await;
    let target = support::target(&core, &url);
    let registered = support::register(&core, &target.url, "alarm-apply").await;
    let client = TerminalClient::Shared(
        scada_server::HttpClient::new(&target)
            .expect("client")
            .with_key(registered.terminal_key),
    );

    let error = client
        .alarm_definitions_put(&put_of(connection, if_match("\"e\"")), &token())
        .await
        .expect_err("shared");
    assert_eq!(error.code, ErrorCode::NotEmbedded);
    let error = client
        .alarm_definitions_takeover(&takeover_of(connection), &token())
        .await
        .expect_err("shared");
    assert_eq!(error.code, ErrorCode::NotEmbedded);
    assert!(fake.relayed().is_empty(), "nothing sent");
}

#[test]
fn the_requests_never_show_the_token() {
    let told = format!("{:?}", token());
    assert!(!told.contains(SESSION_TOKEN), "{told}");
}

// The translations (#607 L5b, docs/design/runtime/alarm-translation.md §4.2).

use scada_server::{
    alarm_sending_list, AlarmDefinitionsVersion, AlarmEvents, AlarmTextsId, AlarmTranslationsApply,
    AlarmTranslationsSource, InProcessClient, MirrorEvent, MirrorStatus, ServerClient,
    TerminalAlarms,
};

const IDENTITY: &str = "/api/auth/identity";

fn may_define(fake: &FakeAlarmServer) {
    fake.answer(
        IDENTITY,
        200,
        json!({ "permissions": ["alarm.read", "alarm.define"] }),
    );
}

/// The fake's applied definitions with `name` as a translation of `a1`.
fn translations(
    connection_id: AlarmConnectionId,
    name: Option<&str>,
    basis: Option<String>,
) -> AlarmTranslationsApply {
    let mut definition = bit("a1");
    if let Some(name) = name {
        definition["nameTranslations"] = json!({ "en": name });
    }
    let list = alarm_sending_list(&json!([definition])).expect("a list");
    AlarmTranslationsApply {
        connection_id,
        hub_id: HUB_A.into(),
        definitions: AlarmDefinitionsVersion {
            project_id: support::alarm::PROJECT.into(),
            revision: support::alarm::REVISION,
            hash: support::alarm::HASH.into(),
        },
        source: AlarmTranslationsSource {
            project_revision: 1,
            file_hash: "f".into(),
        },
        texts: list.texts,
        texts_hash: list.texts_hash,
        basis,
    }
}

fn basis(client: &InProcessClient) -> Option<String> {
    client.alarm_translations().expect("read").basis
}

async fn apply_texts(
    client: &InProcessClient,
    request: AlarmTranslationsApply,
) -> Result<bool, ServerError> {
    let checked = client.alarm_translations_check(request, &token()).await?;
    client
        .alarm_translations_commit(checked, || Ok(()))
        .map(|applied| applied.unchanged)
}

#[tokio::test]
async fn translations_are_stored_without_telling_the_alarm_server() {
    let fake = FakeAlarmServer::default();
    let (profile, core, _hub, connection) = configured(&fake).await;
    may_define(&fake);
    let client = core.client();
    assert_eq!(basis(&client), None);
    // Nothing shown and nothing to show: nothing is stored.
    assert_eq!(
        apply_texts(&client, translations(connection, None, None)).await,
        Ok(true)
    );
    assert_eq!(basis(&client), None);

    assert_eq!(
        apply_texts(&client, translations(connection, Some("Furnace"), None)).await,
        Ok(false)
    );
    let first = basis(&client);
    assert!(first.is_some());
    let current = client.alarm_translations().unwrap().current.unwrap();
    assert_eq!(current.count, 1);
    // The same again: kept as it is.
    let again = translations(connection, Some("Furnace"), first.clone());
    assert_eq!(apply_texts(&client, again).await, Ok(true));
    assert_eq!(basis(&client), first);
    // Taking every translation out is an apply too.
    let none = translations(connection, None, first.clone());
    assert_eq!(apply_texts(&client, none).await, Ok(false));
    assert_ne!(basis(&client), first);

    assert!(
        fake.relayed().iter().all(|r| r.method == "GET"),
        "only reads reached the alarm server"
    );
    assert!(!fake.relayed_to(IDENTITY).is_empty());
    no_token_in_files(profile.path());

    // A new key for the same alarm server is a new connection: kept.
    let before = basis(&client);
    let url = fake.serve().await;
    core.set_alarm_server(&url, None, READ_KEY).expect("set");
    assert_eq!(basis(&client), before);
}

/// The next state of the mirror, live, that names other texts than `old`.
async fn renamed(
    alarms: &mut TerminalAlarms,
    old: Option<AlarmTextsId>,
) -> (MirrorStatus, Option<AlarmTextsId>) {
    tokio::time::timeout(WAIT, async {
        loop {
            let event = alarms.next_event().await.expect("event").expect("open");
            if let MirrorEvent::State(status) = event {
                let id = status.alarm_texts.map(|v| v.id);
                if id != old {
                    return (status, id);
                }
            }
        }
    })
    .await
    .expect("named in time")
}

#[tokio::test]
async fn the_terminals_are_told_the_version_and_read_the_texts_of_it() {
    let fake = FakeAlarmServer::default();
    let (profile, core, _hub, connection) = configured(&fake).await;
    may_define(&fake);
    let client = core.client();
    let url = support::serve(&core).await;
    let target = support::target(&core, &url);
    let key = support::register(&core, &url, "texts").await.terminal_key;
    let shared = scada_server::HttpClient::new(&target)
        .expect("client")
        .with_key(key);
    let terminals = [
        TerminalClient::Embedded(core.client()),
        TerminalClient::Shared(shared),
    ];
    let mut streams = Vec::new();
    for terminal in &terminals {
        assert_eq!(terminal.alarm_texts().await, Ok(None));
        streams.push(terminal.alarms().await.expect("alarms"));
    }

    let request = translations(connection, Some("Furnace"), None);
    let texts = request.texts.clone();
    assert_eq!(apply_texts(&client, request).await, Ok(false));
    let mut ids = Vec::new();
    for (terminal, alarms) in terminals.iter().zip(&mut streams) {
        let (_, id) = renamed(alarms, None).await;
        let set = terminal.alarm_texts().await.expect("read").expect("a set");
        assert_eq!(Some(set.id), id);
        assert_eq!(set.hub_id, HUB_A);
        assert_eq!(set.texts, texts);
        ids.push(id);
    }
    assert_eq!(ids[0], ids[1]);

    // Applied again: the same mirror, another version. Taking every
    // translation out names a version too, of no text.
    let generation = client
        .alarm_status()
        .await
        .unwrap()
        .mirror
        .mirror_generation;
    let none = translations(connection, None, basis(&client));
    assert_eq!(apply_texts(&client, none).await, Ok(false));
    for (terminal, alarms) in terminals.iter().zip(&mut streams) {
        let (status, id) = renamed(alarms, ids[0]).await;
        assert_eq!(status.mirror_generation, generation);
        let set = terminal.alarm_texts().await.expect("read").expect("a set");
        assert_eq!(Some(set.id), id);
        assert!(set.texts.is_empty());
    }

    // The route takes a registered terminal's key and only reads.
    let http = reqwest::Client::new();
    let path = format!("{url}/api/v1/alarms/texts");
    let status = |answer: reqwest::Response| answer.status().as_u16();
    assert_eq!(status(http.get(&path).send().await.unwrap()), 401);
    assert_eq!(status(http.post(&path).send().await.unwrap()), 405);
    assert_eq!(status(http.put(&path).send().await.unwrap()), 405);

    // A restarted server names what it stored.
    let stored = basis(&client);
    drop((client, terminals, streams));
    core.stop();
    let core = ServerCore::start(profile.config()).expect("start again");
    let status = core.client().alarm_status().await.unwrap().mirror;
    assert_eq!(status.alarm_texts.map(|v| v.id.to_string()), stored);
}

#[tokio::test]
async fn translations_without_the_permission_now_are_not_stored() {
    let fake = FakeAlarmServer::default();
    let (_profile, core, _hub, connection) = configured(&fake).await;
    let client = core.client();
    let cases = [
        // Allowed at the login, taken away since.
        (
            200,
            json!({ "permissions": ["alarm.ack"] }),
            ErrorCode::AlarmPermissionDenied,
        ),
        (403, json!({}), ErrorCode::AlarmPermissionDenied),
        (401, json!({}), ErrorCode::AlarmSessionExpired),
        (200, json!("x"), ErrorCode::AlarmUnreachable),
    ];
    for (status, body, code) in cases {
        fake.answer(IDENTITY, status, body);
        let error = apply_texts(&client, translations(connection, Some("Furnace"), None))
            .await
            .expect_err("refused");
        assert_eq!(error.code, code);
        tells_no_token(&error);
        assert_eq!(basis(&client), None);
    }
}

#[tokio::test]
async fn translations_for_other_definitions_or_another_setting_are_not_stored() {
    let fake = FakeAlarmServer::default();
    let (_profile, core, _hub, connection) = configured(&fake).await;
    may_define(&fake);
    let client = core.client();
    let request = || translations(connection, Some("Furnace"), None);
    let changes: [fn(&mut AlarmDefinitionsVersion); 3] = [
        |v| v.project_id = "p-other".into(),
        |v| v.revision += 1,
        |v| v.hash = "other".into(),
    ];
    for change in changes {
        let mut other = request();
        change(&mut other.definitions);
        let error = apply_texts(&client, other).await.expect_err("changed");
        assert_eq!(error.code, ErrorCode::AlarmDefinitionsChanged);
    }
    let mut hub = request();
    hub.hub_id = "hub-other".into();
    let error = apply_texts(&client, hub).await.expect_err("hub");
    assert_eq!(error.code, ErrorCode::HubMismatch);
    let mut tampered = request();
    tampered.texts.clear();
    let error = apply_texts(&client, tampered).await.expect_err("hash");
    assert_eq!(error.code, ErrorCode::InvalidRequest);

    // The setting changes after the alarm server allowed it.
    let checked = client.alarm_translations_check(request(), &token()).await;
    core.set_alarm_source(AlarmSource::Provisional).unwrap();
    let error = client
        .alarm_translations_commit(checked.unwrap(), || Ok(()))
        .expect_err("source");
    assert_eq!(error.code, ErrorCode::AlarmSourceProvisional);
    core.set_alarm_source(AlarmSource::AlarmServer).unwrap();
    let checked = client.alarm_translations_check(request(), &token()).await;
    let url = fake.serve().await;
    core.set_alarm_server(&url, None, READ_KEY).expect("set");
    let error = client
        .alarm_translations_commit(checked.unwrap(), || Ok(()))
        .expect_err("connection");
    assert_eq!(error.code, ErrorCode::AlarmConnectionChanged);
    assert_eq!(basis(&client), None);
}

#[tokio::test]
async fn the_later_of_two_applies_on_one_basis_is_refused() {
    let fake = FakeAlarmServer::default();
    let (_profile, core, _hub, connection) = configured(&fake).await;
    may_define(&fake);
    let client = core.client();
    // Both allowed while nothing is applied.
    let one = translations(connection, Some("One"), None);
    let one = client.alarm_translations_check(one, &token()).await;
    let two = translations(connection, Some("Two"), None);
    let two = client.alarm_translations_check(two, &token()).await;
    client
        .alarm_translations_commit(two.unwrap(), || Ok(()))
        .expect("the first to store");
    let stored = client.alarm_translations().unwrap();
    let error = client
        .alarm_translations_commit(one.unwrap(), || {
            panic!("refused before the session is asked")
        })
        .expect_err("changed");
    assert_eq!(error.code, ErrorCode::AlarmTranslationsChanged);
    assert_eq!(client.alarm_translations().unwrap(), stored);
}

#[tokio::test]
async fn a_session_refused_right_before_the_write_stores_nothing() {
    let fake = FakeAlarmServer::default();
    let (profile, core, _hub, connection) = configured(&fake).await;
    may_define(&fake);
    let client = core.client();
    let request = translations(connection, Some("Furnace"), None);
    let checked = client.alarm_translations_check(request, &token()).await;
    let error = client
        .alarm_translations_commit(checked.unwrap(), || {
            Err(ServerError::new(ErrorCode::AlarmSessionExpired, "lapsed"))
        })
        .expect_err("lapsed");
    assert_eq!(error.code, ErrorCode::AlarmSessionExpired);
    assert_eq!(basis(&client), None);
    assert!(!profile.path().join("alarm-translations.json").exists());
}

#[tokio::test]
async fn a_file_lost_or_replaced_while_running_changes_nothing_until_an_apply() {
    let fake = FakeAlarmServer::default();
    let (profile, core, _hub, connection) = configured(&fake).await;
    may_define(&fake);
    let client = core.client();
    let file = profile.path().join("alarm-translations.json");
    // What a restarted server would show, and what the terminals show now.
    let agree = || async {
        let applied = client.alarm_translations().expect("read");
        assert!(applied.stored);
        let named = client.alarm_status().await.expect("status").mirror;
        let set = client.alarm_texts().await.expect("texts").expect("a set");
        assert_eq!(named.alarm_texts.map(|v| v.id), Some(set.id));
        assert_eq!(applied.basis, Some(set.id.to_string()));
        let kept: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(kept["applied"]["id"], json!(set.id));
        set.texts
    };
    let first = translations(connection, Some("Boiler"), None);
    assert_eq!(apply_texts(&client, first).await, Ok(false));
    let other_copy = std::fs::read(&file).unwrap();

    let breaks: [&dyn Fn(); 3] = [
        &|| std::fs::remove_file(&file).unwrap(),
        &|| std::fs::write(&file, "{").unwrap(),
        &|| std::fs::write(&file, &other_copy).unwrap(),
    ];
    for damage in breaks {
        let request = translations(connection, Some("Furnace"), basis(&client));
        let texts = request.texts.clone();
        assert_eq!(apply_texts(&client, request).await, Ok(false));
        let used = client.alarm_translations().unwrap();
        damage();
        // The Editor compares with what the terminals still show.
        let now = client.alarm_translations().unwrap();
        assert!(!now.stored);
        assert_eq!((&now.basis, &now.current), (&used.basis, &used.current));
        assert_eq!(client.alarm_texts().await.unwrap().unwrap().texts, texts);
        // The same texts are written again.
        let again = translations(connection, Some("Furnace"), now.basis);
        assert_eq!(apply_texts(&client, again).await, Ok(false));
        assert_eq!(agree().await, texts);
        // Taking every translation out reaches the terminals and the file.
        damage();
        let none = translations(connection, None, basis(&client));
        assert_eq!(apply_texts(&client, none).await, Ok(false));
        assert!(agree().await.is_empty());
    }
}

#[tokio::test]
async fn an_unreadable_set_is_told_and_replaced_by_the_next_apply() {
    let fake = FakeAlarmServer::default();
    let (profile, core, _hub, _) = configured(&fake).await;
    may_define(&fake);
    // Broken while the server was stopped: found at the start.
    core.stop();
    std::fs::write(profile.path().join("alarm-translations.json"), "{").unwrap();
    let core = ServerCore::start(profile.config()).expect("start again");
    let _hub = connected(&core).await;
    let connection = core
        .set_alarm_server(&fake.serve().await, None, READ_KEY)
        .expect("set");
    core.set_alarm_source(AlarmSource::AlarmServer)
        .expect("source");
    let client = core.client();
    let unreadable = Some(scada_server::ALARM_TRANSLATIONS_UNREADABLE.to_owned());
    assert_eq!(basis(&client), unreadable);
    // A screen that saw no set does not replace it unseen.
    let error = apply_texts(&client, translations(connection, None, None))
        .await
        .expect_err("changed");
    assert_eq!(error.code, ErrorCode::AlarmTranslationsChanged);
    // Stored even without a translation: the broken file goes.
    let none = translations(connection, None, unreadable);
    assert_eq!(apply_texts(&client, none).await, Ok(false));
    assert_eq!(
        client.alarm_translations().unwrap().current.unwrap().count,
        0
    );
}

/// A registered browser terminal without a login, and one call of it.
struct Browser {
    http: reqwest::Client,
    base: String,
    cookies: String,
}

impl Browser {
    async fn post(&self, body: Value) -> reqwest::Response {
        self.http
            .post(format!("{}/api/v1/browser", self.base))
            .header("origin", &self.base)
            .header("sec-fetch-site", "same-origin")
            .header("cookie", &self.cookies)
            .json(&body)
            .send()
            .await
            .expect("answered")
    }

    /// Keeps the cookie the answer sets.
    async fn call(&mut self, body: Value) -> Value {
        let answer = self.post(body).await;
        assert_eq!(answer.status().as_u16(), 200);
        for cookie in answer.headers().get_all("set-cookie") {
            let pair = cookie.to_str().unwrap().split(';').next().unwrap();
            self.cookies = format!("{}; {pair}", self.cookies);
        }
        answer.json().await.expect("json")
    }

    async fn register(core: &ServerCore, listener: &scada_server::LanListener) -> Self {
        core.set_browser_mode(
            core.service_id(),
            scada_server::BrowserMode::FullOperationWithoutLogin,
        )
        .expect("mode");
        let access = core.browser_access().unwrap().expect("a browser CA");
        let address = listener.url().strip_prefix("https://").unwrap();
        let address: std::net::SocketAddr = address.parse().unwrap();
        let ca = reqwest::Certificate::from_der(&access.ca_certificate).unwrap();
        let http = reqwest::Client::builder()
            .add_root_certificate(ca)
            .resolve(&access.host, address)
            .build()
            .unwrap();
        let mut browser = Self {
            http,
            base: format!("https://{}:{}", access.host, address.port()),
            cookies: "a=b".into(),
        };
        browser
            .call(json!({ "action": "start", "name": "Panel" }))
            .await;
        let pending = core.pairings().unwrap().pop().expect("a request");
        browser
            .call(json!({ "action": "confirm", "number": pending.number }))
            .await;
        core.approve_pairing(pending.pairing_id).expect("approved");
        browser.call(json!({ "action": "poll" })).await;
        browser.call(json!({ "action": "open" })).await;
        browser
    }

    /// The list and the diagram's alarms once the samples show `texts` for
    /// `a1` in both.
    async fn shows(&mut self, texts: Value) -> (Value, Value) {
        tokio::time::timeout(WAIT, async {
            loop {
                let data = self.call(json!({ "action": "monitor" })).await;
                let list = data["overview"]["alarms"].clone();
                let diagram = data["alarmDisplay"]["mirror"].clone();
                let shown = |rows: &Value| {
                    let rows = rows.as_array().cloned().unwrap_or_default();
                    !rows.is_empty() && rows.iter().any(|row| row["texts"] == texts)
                };
                if shown(&list["rows"]) && shown(&diagram["conditions"]) {
                    return (list, diagram);
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("shown in time")
    }
}

#[tokio::test]
async fn a_browser_gets_the_applied_texts_beside_the_originals() {
    let fake = FakeAlarmServer::default();
    fake.connection(vec![
        support::alarm::snapshot(HUB_A, 1, "s1", 1, 1),
        support::alarm::Step::Wait(60_000),
    ]);
    let (_profile, core, _hub, connection) = configured(&fake).await;
    may_define(&fake);
    let client = core.client();
    let (listener, _) = support::serve_lan(&core).await;
    let mut browser = Browser::register(&core, &listener).await;
    assert!(core.install_browser_view(b"p".to_vec(), vec![], vec![], || None));

    let (list, diagram) = browser.shows(Value::Null).await;
    assert_eq!(list["languages"], json!([]));
    let name = &list["rows"][0]["name"];

    // The same mirror, with the texts added and the originals kept.
    let request = translations(connection, Some("Furnace"), None);
    assert_eq!(apply_texts(&client, request).await, Ok(false));
    let texts = json!({ "en": { "name": "Furnace", "message": "Furnace" } });
    let (translated, now) = browser.shows(texts).await;
    assert_eq!(translated["languages"], json!(["en"]));
    assert_eq!(&translated["rows"][0]["name"], name);
    assert_eq!(translated["rows"][0]["target"], list["rows"][0]["target"]);
    assert_eq!(
        (&now["session"], &now["seq"]),
        (&diagram["session"], &diagram["seq"])
    );

    // Taking every translation out leaves the originals.
    let none = translations(connection, None, basis(&client));
    assert_eq!(apply_texts(&client, none).await, Ok(false));
    let (list, _) = browser.shows(Value::Null).await;
    assert_eq!(list["languages"], json!([]));
}
