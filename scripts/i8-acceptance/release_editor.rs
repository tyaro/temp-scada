// A stock Editor and an independent definition session on the same disposable server.
#[cfg(windows)]
async fn release_editor(
    plant: &mut Plant,
    core: &ServerCore,
    cid: scada_server::AlarmConnectionId,
    key: &str,
) {
    use scada_server::{
        AlarmApplyPrecondition, AlarmDefinitionsPut, AlarmDefinitionsState, AlarmKeyStore,
        AlarmSource, WindowsAlarmKeys,
    };
    use std::fs;
    struct Cleanup {
        hub: String,
        alarm: Option<scada_server::AlarmConnectionId>,
    }
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let keys = scada_host::local_read_keys();
            let hub = keys.delete(&self.hub).is_ok() && matches!(keys.get(&self.hub), Ok(None));
            let alarm = self.alarm.is_none_or(|id| {
                WindowsAlarmKeys.delete(id).is_ok() && matches!(WindowsAlarmKeys.get(id), Ok(None))
            });
            if hub && alarm {
                println!("PASS release editor keys removed")
            } else {
                eprintln!("FAIL check temporary editor keys");
                if !std::thread::panicking() {
                    panic!("key cleanup")
                }
            }
        }
    }
    let root = std::path::PathBuf::from(std::env::var_os("I8_DESKTOP").unwrap());
    let data = scada_host::local_data_dir().unwrap();
    assert_eq!(data, root.join("temp-scada"));
    assert!(!data.exists() && plant.addr().ip().is_loopback());
    let (port, read) = hub_record(plant);
    let bootstrap = scada_host::local_bootstrap().unwrap();
    let status = bootstrap
        .adopt_manual_key(&format!("http://127.0.0.1:{port}"), read.to_owned())
        .await
        .unwrap();
    let mut cleanup = Cleanup {
        hub: bootstrap.record().unwrap().unwrap().keyring_account,
        alarm: None,
    };
    assert!(status.status.is_connected());
    let profile =
        || ServerCore::start(scada_server::ServerConfig::new(data.join("server"))).unwrap();
    {
        let host = profile();
        host.use_alarm_keys(Arc::new(WindowsAlarmKeys)).unwrap();
        let saved = host
            .save_alarm_server(&format!("http://{}", plant.addr()), None, key)
            .unwrap();
        cleanup.alarm = Some(saved.server.unwrap().connection_id);
        host.set_alarm_source(AlarmSource::AlarmServer).unwrap();
        host.stop();
    }
    plant
        .server
        .as_ref()
        .unwrap()
        .issuer
        .create("eng2", &["alarm.read", "alarm.define"])
        .await;
    let client = core.client();
    let eng = client
        .alarm_login(&AlarmLoginRequest {
            connection_id: cid,
            username: "eng".into(),
            password: AlarmPassword::new("eng-password-1"),
        })
        .await
        .unwrap();
    let read = client.alarm_definitions().await.unwrap();
    let AlarmDefinitionsState::Applied(version) = read.state else {
        panic!("missing definitions")
    };
    assert_eq!(version.revision, 1);
    let wait = |file: &str| {
        let path = root.join(file);
        async move {
            while !path.exists() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    };
    let signal = |name: &str| fs::write(root.join(name), "").unwrap();
    signal("prepared");
    wait("pending").await;
    let mut list = version.definitions;
    list[0]["name"] = json!("炉 1 変更 A");
    let answer = client
        .alarm_definitions_put(
            &AlarmDefinitionsPut {
                connection_id: cid,
                hub_id: read.hub_id,
                project_id: version.project_id,
                revision: 2,
                hash: definitions::definitions_hash(&list).unwrap(),
                definitions: list,
                precondition: AlarmApplyPrecondition::IfMatch { etag: version.etag },
            },
            &eng.token,
        )
        .await
        .unwrap();
    assert!(!answer.unchanged);
    signal("winner");
    wait("closed").await;
    let url = format!("/api/v1/definitions/{}", plant.hub().hub_id);
    let winner = get(plant.addr(), &plant.key, &url).await;
    assert_eq!(winner["revision"], 2);
    assert_eq!(winner["apply_generation"], 2);
    assert_eq!(winner["applied_by"], "eng");
    assert_eq!(winner["definitions"][0]["name"], "炉 1 変更 A");
    {
        let host = profile();
        host.use_alarm_keys(Arc::new(WindowsAlarmKeys)).unwrap();
        host.set_alarm_source(AlarmSource::Provisional).unwrap();
        host.stop();
    }
    signal("provisional");
    wait("verified").await;
    assert_eq!(get(plant.addr(), &plant.key, &url).await, winner);
    drop(cleanup);
    signal("confirmed");
}
