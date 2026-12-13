//! Two SCADA sessions against the deployed loopback service, with a disposable profile.
use super::*;
use futures_util::FutureExt;
use scada_server::ServerClient;
use scada_server::{
    AlarmApplyPrecondition, AlarmApplyRejection, AlarmDefinitionsPut, AlarmDefinitionsState,
    AlarmLoginRequest, AlarmPassword, AlarmSource,
};

fn renamed(generation: u64, editor: &str) -> Value {
    let mut list = definitions(TRIP);
    list[0]["name"] = json!(format!("I8 Trip {generation} {editor}"));
    list
}

fn ours(v: &Value, generation: u64) -> bool {
    let list = &v["definitions"];
    v["project_id"] == PROJECT
        && v["revision"] == 2
        && ((v["apply_generation"] == generation + 1 && list == &renamed(generation, "A"))
            || ((v["apply_generation"] == generation + 1
                || v["apply_generation"] == generation + 2)
                && list == &renamed(generation, "B")))
        && v["hash"] == scada_server::alarm_definitions_hash(list.as_array().unwrap()).unwrap()
}

#[test]
fn restore_only_our_trial_version() {
    let list = renamed(5, "A");
    let mut v = json!({"project_id":PROJECT,"revision":2,"definitions":list,"apply_generation":6,
    "hash":scada_server::alarm_definitions_hash(list.as_array().unwrap()).unwrap()});
    assert!(ours(&v, 5));
    assert!(!ours(&v, 4));
    v["apply_generation"] = json!(7);
    assert!(!ours(&v, 5));
    v["apply_generation"] = json!(6);
    v["definitions"][0]["severity"] = json!("low");
    v["hash"] =
        json!(scada_server::alarm_definitions_hash(v["definitions"].as_array().unwrap()).unwrap());
    assert!(!ours(&v, 5));
}

pub(super) async fn run(
    c: &Client,
    pw: &str,
    id: &str,
    key: &str,
    original: &Value,
    etag: reqwest::header::HeaderValue,
) {
    let generation = original["apply_generation"].as_u64().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core =
        ServerCore::start(scada_server::ServerConfig::new(tmp.path().join("server"))).unwrap();
    let reader = Arc::new(
        scada_host::local_bootstrap()
            .unwrap()
            .rest_client()
            .unwrap()
            .unwrap(),
    );
    core.set_hub_reader(Some(Arc::new(scada_server::RestHubReader::new(Arc::new(
        move || Some(reader.clone()),
    )))));
    let cid = core.set_alarm_server(ALARM, None, key).unwrap();
    core.set_alarm_source(AlarmSource::AlarmServer).unwrap();
    let client = core.client();
    let credentials = AlarmLoginRequest {
        connection_id: cid,
        username: ADMIN.into(),
        password: AlarmPassword::new(pw),
    };
    let core_ref = &core;
    let read = |initial: bool| async move {
        let client = core_ref.client();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        let snapshot = loop {
            match client.alarm_definitions().await {
                Ok(snapshot) => break snapshot,
                Err(e)
                    if initial
                        && e.code == scada_server::ErrorCode::HubUnidentified
                        && tokio::time::Instant::now() < deadline =>
                {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                Err(e) => {
                    println!(
                        "FAIL definition read {}",
                        format!("{:?}", e.code).to_ascii_lowercase()
                    );
                    panic!("definition read failed")
                }
            }
        };
        assert_eq!(snapshot.hub_id, id);
        let AlarmDefinitionsState::Applied(saved) = snapshot.state else {
            panic!("missing definition")
        };
        saved
    };
    let first = read(true).await;
    assert_eq!(first.etag, etag.to_str().unwrap());
    assert_eq!(
        first.definitions,
        original["definitions"].as_array().unwrap().clone()
    );
    let request = |editor| {
        let list = renamed(generation, editor);
        let definitions = list.as_array().unwrap().clone();
        AlarmDefinitionsPut {
            connection_id: cid,
            hub_id: id.into(),
            project_id: PROJECT.into(),
            revision: 2,
            hash: scada_server::alarm_definitions_hash(&definitions).unwrap(),
            definitions,
            precondition: AlarmApplyPrecondition::IfMatch {
                etag: first.etag.clone(),
            },
        }
    };
    let a = request("A");
    let b = request("B");
    with_define(c, pw, async {
        let result = std::panic::AssertUnwindSafe(async {
            let left = client.alarm_login(&credentials).await.unwrap();
            let right = client.alarm_login(&credentials).await.unwrap();
            assert!(left.can_define && right.can_define && left.token != right.token);
            assert_eq!(read(false).await.etag, first.etag);
            println!("PASS two sessions same version");
            core.set_alarm_source(AlarmSource::Provisional).unwrap();
            let blocked = client
                .alarm_definitions_put(&a, &left.token)
                .await
                .unwrap_err();
            assert_eq!(
                blocked.code,
                scada_server::ErrorCode::AlarmSourceProvisional
            );
            core.set_alarm_source(AlarmSource::AlarmServer).unwrap();
            assert_eq!(read(false).await.etag, first.etag);
            println!("PASS provisional rejected unchanged");
            let answer = client.alarm_definitions_put(&a, &left.token).await.unwrap();
            assert!(!answer.unchanged);
            assert_eq!(answer.display_changed, [TRIP]);
            println!("PASS first display change");
            let err = client
                .alarm_definitions_put(&b, &right.token)
                .await
                .unwrap_err();
            assert_eq!(err.upstream.as_ref().unwrap().status, 412);
            assert!(matches!(
                AlarmApplyRejection::of(&err),
                Some(AlarmApplyRejection::PreconditionFailed { .. })
            ));
            println!("PASS stale definition rejected 412");
            let saved = read(false).await;
            assert_ne!(saved.etag, first.etag);
            assert_eq!(saved.etag, answer.etag.unwrap());
            assert_eq!(saved.project_id, PROJECT);
            assert_eq!(saved.revision, a.revision);
            assert_eq!(saved.hash, a.hash);
            assert_eq!(saved.definitions, a.definitions);
            println!("PASS reload first definition");
        })
        .catch_unwind()
        .await;
        let (now, tag) = current(c, key, id).await;
        if tag != etag {
            assert!(ours(&now, generation));
            let alarm = Api::login(c, ALARM, pw).await;
            put_modes(&alarm, id, tag, false).await;
            let restored = current(c, key, id).await.0;
            assert!(valid_version(&restored, PROJECT, TRIP));
            assert_eq!(
                restored["apply_generation"],
                now["apply_generation"].as_u64().unwrap() + 1
            );
            println!("PASS restored original definition");
        } else {
            assert!(valid_version(&now, PROJECT, TRIP));
            assert!(result.is_err());
        }
        if let Err(e) = result {
            std::panic::resume_unwind(e)
        }
    })
    .await;
    core.stop();
}
