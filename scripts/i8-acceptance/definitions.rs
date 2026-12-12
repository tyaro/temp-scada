// P6b-6: two independent definition editors on the same disposable alarm server.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn i8_definition_acceptance() {
    exercise(Scenario::Definitions).await;
}

async fn apply_definitions(plant: &Plant, core: &ServerCore, cid: scada_server::AlarmConnectionId) {
    use scada_server::{
        AlarmApplyPrecondition as Pre, AlarmApplyRejection as Reject, AlarmDefinitionsPut,
        AlarmDefinitionsState, AlarmDefinitionsTakeover, AlarmSource, ErrorCode,
    };
    let client = core.client();
    let mut stream = client.alarms().await.unwrap();
    current_snapshot(&mut stream).await;
    let credentials = |username: &str, password: &str| AlarmLoginRequest {
        connection_id: cid,
        username: username.into(),
        password: AlarmPassword::new(password),
    };
    let eng = client
        .alarm_login(&credentials("eng", "eng-password-1"))
        .await
        .unwrap();
    let admin = client
        .alarm_login(&credentials(issuer::OWNER, issuer::PASSWORD))
        .await
        .unwrap();
    // Alarm permissions are independent of the administrator role.
    assert!(eng.can_define && !admin.can_define);
    plant
        .server
        .as_ref()
        .unwrap()
        .issuer
        .create("eng2", &["alarm.read", "alarm.define"])
        .await;
    let other_editor = client
        .alarm_login(&credentials("eng2", "eng2-password-1"))
        .await
        .unwrap();
    assert!(other_editor.can_define);
    let read = client.alarm_definitions().await.unwrap();
    let AlarmDefinitionsState::Applied(initial) = read.state else {
        panic!("no initial definitions")
    };
    let mut list = initial.definitions.clone();
    list[0]["name"] = json!("試験設備・温度高");
    let mut request = AlarmDefinitionsPut {
        connection_id: cid,
        hub_id: read.hub_id,
        project_id: initial.project_id.clone(),
        revision: initial.revision + 1,
        hash: definitions::definitions_hash(&list).unwrap(),
        definitions: list,
        precondition: Pre::IfMatch {
            etag: initial.etag.clone(),
        },
    };
    core.set_alarm_source(AlarmSource::Provisional).unwrap();
    assert_eq!(
        client
            .alarm_definitions_put(&request, &eng.token)
            .await
            .unwrap_err()
            .code,
        ErrorCode::AlarmSourceProvisional
    );
    core.set_alarm_source(AlarmSource::AlarmServer).unwrap();
    let forbidden = client
        .alarm_definitions_put(&request, &admin.token)
        .await
        .unwrap_err();
    assert_eq!(forbidden.code, ErrorCode::AlarmPermissionDenied);
    // Neither the provisional engine nor a user without alarm.define may mutate the store.
    let AlarmDefinitionsState::Applied(unchanged) = client.alarm_definitions().await.unwrap().state
    else {
        panic!("lost definitions after refused apply")
    };
    assert_eq!(unchanged.etag, initial.etag);
    assert_eq!(unchanged.definitions, initial.definitions);
    let answer = client
        .alarm_definitions_put(&request, &eng.token)
        .await
        .unwrap();
    assert!(!answer.unchanged);
    assert_eq!(answer.display_changed, [ALARM]);
    let etag = answer.etag.unwrap();
    // A second editor still holds the previous ETag. Its changes must not overwrite the first.
    let mut stale = request.clone();
    stale.revision += 1;
    stale.definitions[0]["name"] = json!("競合側");
    stale.hash = definitions::definitions_hash(&stale.definitions).unwrap();
    let conflict = client
        .alarm_definitions_put(&stale, &other_editor.token)
        .await
        .unwrap_err();
    assert_eq!(conflict.upstream.as_ref().unwrap().status, 412);
    assert!(matches!(
        Reject::of(&conflict),
        Some(Reject::PreconditionFailed { .. })
    ));
    // Reload before any retry, so a later successful PUT cannot mask a lost update.
    let AlarmDefinitionsState::Applied(winner) = client.alarm_definitions().await.unwrap().state
    else {
        panic!("lost definitions after 412")
    };
    assert_ne!(winner.etag, initial.etag);
    assert_eq!(winner.etag, etag);
    assert_eq!(winner.project_id, request.project_id);
    assert_eq!(winner.revision, request.revision);
    assert_eq!(winner.hash, request.hash);
    assert_eq!(winner.definitions, request.definitions);
    request.precondition = Pre::IfMatch { etag: winner.etag };
    assert!(
        client
            .alarm_definitions_put(&request, &eng.token)
            .await
            .unwrap()
            .unchanged
    );
    request.project_id = "i8-project-b".into();
    let other = client
        .alarm_definitions_put(&request, &other_editor.token)
        .await
        .unwrap_err();
    assert!(matches!(
        Reject::of(&other),
        Some(Reject::OtherProject { .. })
    ));
    let takeover = AlarmDefinitionsTakeover {
        connection_id: cid,
        hub_id: request.hub_id,
        from_project_id: initial.project_id,
        project_id: request.project_id,
        revision: request.revision,
        hash: request.hash,
        definitions: request.definitions,
        if_match: etag,
    };
    let answer = client
        .alarm_definitions_takeover(&takeover, &other_editor.token)
        .await
        .unwrap();
    assert_eq!(answer.applied.project_id, takeover.project_id);
    let AlarmDefinitionsState::Applied(after) = client.alarm_definitions().await.unwrap().state
    else {
        panic!("lost applied definitions")
    };
    assert_eq!(after.project_id, takeover.project_id);
    assert_eq!(after.hash, takeover.hash);
    assert_eq!(after.definitions, takeover.definitions);
}
