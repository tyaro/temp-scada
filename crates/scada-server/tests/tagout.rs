//! Tag-out through the core (#315 T1): the caller is recorded by the
//! server's own name for it, the subscription mirrors the tags in order,
//! and a stopped core refuses.
mod support;

use scada_server::{
    http, Caller, ErrorCode, HttpClient, InProcessEvents, PlaceTag, RemoveTag, ServerClient,
    ServerCore, ServerEvent, SharedTarget, StateChange, TagoutState, TerminalKey, WriteCheck,
    EMBEDDED_TERMINAL_NAME, UNAUTHENTICATED_USER,
};
use support::{serve, target, TempProfile};

fn place(equipment: &str, targets: &[&str]) -> PlaceTag {
    PlaceTag {
        project_id: "project-1".into(),
        project_digest: "sha256:0".into(),
        equipment_id: equipment.into(),
        equipment_code: format!("{equipment}-code"),
        targets: targets.iter().map(|t| (*t).to_owned()).collect(),
        reason: "点検中".into(),
    }
}

async fn next(events: &mut InProcessEvents) -> ServerEvent {
    use scada_server::EventStream;
    tokio::time::timeout(std::time::Duration::from_secs(5), events.next_event())
        .await
        .expect("an event in time")
        .expect("no error")
        .expect("not ended")
}

#[tokio::test]
async fn tags_are_mirrored_by_the_subscription_in_order() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let client = core.client();
    let tag = core
        .place_tag(
            &Caller::Embedded,
            &place("e1", &["T1"]),
            &scada_server::TagUser::unauthenticated(),
        )
        .await
        .unwrap();
    assert_eq!(tag.placed_by, UNAUTHENTICATED_USER);
    assert_eq!(tag.placed_from.name, EMBEDDED_TERMINAL_NAME);
    assert_eq!(tag.placed_from.id, None);

    // The snapshot carries the tags placed before subscribing.
    let mut events = client.subscribe().await.unwrap();
    match next(&mut events).await {
        ServerEvent::Snapshot { state, .. } => {
            assert_eq!(state.tagout, TagoutState::Ready);
            assert_eq!(state.tags, std::slice::from_ref(&tag));
        }
        other => panic!("expected a snapshot, got {other:?}"),
    }

    let second = core
        .place_tag(
            &Caller::Embedded,
            &place("e2", &[]),
            &scada_server::TagUser::unauthenticated(),
        )
        .await
        .unwrap();
    core.remove_tag(
        &Caller::Embedded,
        &RemoveTag {
            project_id: "project-1".into(),
            equipment_id: "e1".into(),
            tag_id: tag.id,
            reason: None,
        },
        &scada_server::TagUser::unauthenticated(),
    )
    .await
    .unwrap();
    match next(&mut events).await {
        ServerEvent::Change {
            change: StateChange::TagPlaced { tag: placed },
            ..
        } => assert_eq!(*placed, second),
        other => panic!("expected the placement, got {other:?}"),
    }
    match next(&mut events).await {
        ServerEvent::Change {
            change: StateChange::TagRemoved { tag_id },
            ..
        } => assert_eq!(tag_id, tag.id),
        other => panic!("expected the removal, got {other:?}"),
    }
    assert_eq!(core.tags().unwrap().tags, [second]);
    assert_eq!(
        core.check_write("project-1", "e1", "T1").unwrap(),
        WriteCheck::Clear
    );
    // The history is kept in order (newest first).
    let history = core.tag_history(10).unwrap();
    assert_eq!(history.len(), 3);
    assert!(history[0].seq > history[1].seq);
}

#[tokio::test]
async fn a_registered_terminal_is_recorded_by_its_name_and_a_revoked_one_is_refused() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let url = serve(&core).await;
    let registered = support::register(&core, &url, "B 端末").await;
    let caller = Caller::Terminal(registered.terminal_id);

    let tag = core
        .place_tag(
            &caller,
            &place("e1", &[]),
            &scada_server::TagUser::unauthenticated(),
        )
        .await
        .unwrap();
    assert_eq!(tag.placed_from.id, Some(registered.terminal_id));
    assert_eq!(tag.placed_from.name, "B 端末");

    core.revoke_terminal(registered.terminal_id).unwrap();
    let error = core
        .place_tag(
            &caller,
            &place("e2", &[]),
            &scada_server::TagUser::unauthenticated(),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::UnknownTerminal);
    // Not recorded: the server does not know who asked.
    assert_eq!(core.tag_history(10).unwrap().len(), 1);
}

#[tokio::test]
async fn tags_survive_a_restart_of_the_core_and_a_stopped_core_refuses() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let tag = core
        .place_tag(
            &Caller::Embedded,
            &place("e1", &["T1"]),
            &scada_server::TagUser::unauthenticated(),
        )
        .await
        .unwrap();
    core.stop();

    let core = ServerCore::start(profile.config()).unwrap();
    assert_eq!(core.tags().unwrap().tags, [tag]);
    assert!(matches!(
        core.check_write("other", "eX", "T1").unwrap(),
        WriteCheck::TaggedOut { .. }
    ));
    let client = core.client();
    let mut events = client.subscribe().await.unwrap();
    assert!(matches!(
        next(&mut events).await,
        ServerEvent::Snapshot { state, .. } if state.tags.len() == 1
    ));

    let shared = core.client();
    core.stop();
    assert_eq!(
        shared.status().await.unwrap_err().code,
        ErrorCode::ServerStopped
    );
}

/// A raw request with `key`, for what the client never sends.
async fn raw(
    url: &str,
    method: reqwest::Method,
    path: &str,
    key: Option<&str>,
    body: Option<&str>,
) -> (u16, serde_json::Value) {
    let mut request = reqwest::Client::new().request(method, format!("{url}{path}"));
    if let Some(key) = key {
        request = request.bearer_auth(key);
    }
    if let Some(body) = body {
        request = request
            .header("content-type", "application/json")
            .body(body.to_owned());
    }
    let response = request.send().await.expect("send");
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or_default())
}

#[tokio::test]
async fn the_tagout_routes_need_an_active_key_and_record_nothing_without_one() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let url = serve(&core).await;
    let client = HttpClient::new(&target(&core, &url)).unwrap();

    // No key: refused by the client before anything is sent.
    let error = client
        .place_tag(
            &place("e1", &[]),
            &scada_server::TagOperator::Unauthenticated,
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::UnknownTerminal);
    assert_eq!(
        client.tags().await.unwrap_err().code,
        ErrorCode::UnknownTerminal
    );

    // The key is checked before the body: a bad body without a key is 401.
    let (status, body) = raw(
        &url,
        reqwest::Method::POST,
        http::TAGOUT_PLACE_PATH,
        None,
        Some("{"),
    )
    .await;
    assert_eq!(status, 401);
    assert_eq!(body["error"]["code"], "unknown_terminal");
    let unknown = client.clone().with_key(TerminalKey::new("0".repeat(64)));
    assert_eq!(
        unknown
            .place_tag(
                &place("e1", &[]),
                &scada_server::TagOperator::Unauthenticated
            )
            .await
            .unwrap_err()
            .code,
        ErrorCode::UnknownTerminal
    );

    // A revoked key places, removes and reads nothing.
    let registered = support::register(&core, &url, "B 端末").await;
    let b = client.clone().with_key(registered.terminal_key.clone());
    let tag = b
        .place_tag(
            &place("e1", &["T1"]),
            &scada_server::TagOperator::Unauthenticated,
        )
        .await
        .unwrap();
    assert_eq!(tag.placed_from.id, Some(registered.terminal_id));
    core.revoke_terminal(registered.terminal_id).unwrap();
    for error in [
        b.place_tag(
            &place("e2", &[]),
            &scada_server::TagOperator::Unauthenticated,
        )
        .await
        .unwrap_err(),
        b.remove_tag(
            &RemoveTag {
                project_id: "project-1".into(),
                equipment_id: "e1".into(),
                tag_id: tag.id,
                reason: None,
            },
            &scada_server::TagOperator::Unauthenticated,
        )
        .await
        .unwrap_err(),
        b.tags().await.unwrap_err(),
        b.tag_history(10).await.unwrap_err(),
    ] {
        assert_eq!(error.code, ErrorCode::UnknownTerminal);
    }
    assert_eq!(core.tags().unwrap().tags, [tag]);
    assert_eq!(core.tag_history(10).unwrap().len(), 1);
}

#[tokio::test]
async fn malformed_tagout_requests_are_refused_and_not_recorded() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let url = serve(&core).await;
    let registered = support::register(&core, &url, "B 端末").await;
    let key = registered.terminal_key.as_str();

    for (method, path, body) in [
        (reqwest::Method::POST, http::TAGOUT_PLACE_PATH, Some("{")),
        // An unknown field is refused, not ignored.
        (
            reqwest::Method::POST,
            http::TAGOUT_PLACE_PATH,
            Some(
                r#"{"projectId":"p","projectDigest":"d","equipmentId":"e","equipmentCode":"c","targets":[],"reason":"r","user":"x"}"#,
            ),
        ),
        (reqwest::Method::POST, http::TAGOUT_REMOVE_PATH, Some("{}")),
        (reqwest::Method::POST, http::TAGOUT_CHECK_PATH, Some("[]")),
        (reqwest::Method::GET, "/api/v1/tagout/history?limit=x", None),
        (
            reqwest::Method::GET,
            "/api/v1/tagout/history?offset=1",
            None,
        ),
        (
            reqwest::Method::GET,
            "/api/v1/tagout/history?limit=1001",
            None,
        ),
    ] {
        let (status, body) = raw(&url, method, path, Some(key), body).await;
        assert_eq!(status, 400, "{path}: {body}");
        assert_eq!(body["error"]["code"], "invalid_request", "{path}");
    }
    assert!(core.tag_history(10).unwrap().is_empty());

    // Without a limit the history has its default length.
    let (status, body) = raw(
        &url,
        reqwest::Method::GET,
        http::TAGOUT_HISTORY_PATH,
        Some(key),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body, serde_json::json!([]));
}

#[tokio::test]
async fn a_wrong_service_gets_no_key_for_the_tagout_routes() {
    let profile_a = TempProfile::new();
    let profile_b = TempProfile::new();
    let a = ServerCore::start(profile_a.config()).unwrap();
    let b = ServerCore::start(profile_b.config()).unwrap();
    let b_url = serve(&b).await;
    let registered = support::register(&b, &b_url, "B").await;

    // Configured for A, but B answers at the URL: nothing reaches B.
    let wrong = HttpClient::new(&SharedTarget {
        url: b_url.clone(),
        service_id: a.service_id(),
        certificate_fingerprint: None,
    })
    .unwrap()
    .with_key(registered.terminal_key);
    let error = wrong
        .place_tag(
            &place("e1", &[]),
            &scada_server::TagOperator::Unauthenticated,
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::WrongService);
    assert!(b.tags().unwrap().tags.is_empty());
    assert!(b.tag_history(10).unwrap().is_empty());
}

#[tokio::test]
async fn a_request_without_a_key_is_answered_before_its_body_arrives() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let url = serve(&core).await;
    let address = url.trim_start_matches("http://");
    for path in [
        http::TAGOUT_PLACE_PATH,
        http::TAGOUT_REMOVE_PATH,
        http::TAGOUT_CHECK_PATH,
        http::WRITES_PATH,
    ] {
        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        // The body announces 1000 bytes and sends one; the connection stays
        // open, so a handler waiting for the body would never answer.
        let head = format!(
            "POST {path} HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/json\r\nContent-Length: 1000\r\n\r\n{{"
        );
        stream.write_all(head.as_bytes()).await.unwrap();
        let mut answer = vec![0; 512];
        let read =
            tokio::time::timeout(std::time::Duration::from_secs(5), stream.read(&mut answer))
                .await
                .unwrap_or_else(|_| panic!("{path}: no answer before the body"))
                .unwrap();
        let answer = String::from_utf8_lossy(&answer[..read]);
        assert!(answer.starts_with("HTTP/1.1 401"), "{path}: {answer}");
    }
    assert!(core.tag_history(10).unwrap().is_empty());
}
