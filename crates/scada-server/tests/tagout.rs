//! Tag-out through the core (#315 T1): the caller is recorded by the
//! server's own name for it, the subscription mirrors the tags in order,
//! and a stopped core refuses.
mod support;

use scada_server::{
    Caller, ErrorCode, HttpClient, InProcessEvents, PlaceTag, RemoveTag, ServerClient, ServerCore,
    ServerEvent, StateChange, TagoutState, WriteCheck, EMBEDDED_TERMINAL_NAME,
    UNAUTHENTICATED_USER,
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
        .place_tag(&Caller::Embedded, &place("e1", &["T1"]))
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
        .place_tag(&Caller::Embedded, &place("e2", &[]))
        .unwrap();
    core.remove_tag(
        &Caller::Embedded,
        &RemoveTag {
            project_id: "project-1".into(),
            equipment_id: "e1".into(),
            tag_id: tag.id,
            reason: None,
        },
    )
    .unwrap();
    match next(&mut events).await {
        ServerEvent::Change {
            change: StateChange::TagPlaced { tag: placed },
            ..
        } => assert_eq!(placed, second),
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
    let code = core.issue_enrollment_code().unwrap();
    let registered = HttpClient::new(&target(&core, &url))
        .unwrap()
        .register(&code, "B 端末")
        .await
        .unwrap();
    let caller = Caller::Terminal(registered.terminal_id);

    let tag = core.place_tag(&caller, &place("e1", &[])).unwrap();
    assert_eq!(tag.placed_from.id, Some(registered.terminal_id));
    assert_eq!(tag.placed_from.name, "B 端末");

    core.revoke_terminal(registered.terminal_id).unwrap();
    let error = core.place_tag(&caller, &place("e2", &[])).unwrap_err();
    assert_eq!(error.code, ErrorCode::UnknownTerminal);
    // Not recorded: the server does not know who asked.
    assert_eq!(core.tag_history(10).unwrap().len(), 1);
}

#[tokio::test]
async fn tags_survive_a_restart_of_the_core_and_a_stopped_core_refuses() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let tag = core
        .place_tag(&Caller::Embedded, &place("e1", &["T1"]))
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
