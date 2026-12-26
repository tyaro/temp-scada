// #480 L6: the update of the alarm server and the way back. Run by
// rollback.ps1 from the build of the release before the classes; the release
// with the classes is a child process on the same temporary data folder.
struct NextRelease {
    child: tokio::process::Child,
    stop: std::path::PathBuf,
}

impl NextRelease {
    /// Starts it on the data folder and waits until it listens.
    async fn start(plant: &Plant) -> (Self, SocketAddr) {
        let talk = plant.dir.path().join("next-release");
        let _ = std::fs::remove_dir_all(&talk);
        std::fs::create_dir(&talk).unwrap();
        let hub = plant.hub();
        let child = tokio::process::Command::new(std::env::var_os("I8_NEXT_EXE").unwrap())
            .args(["--exact", "--ignored", "i8_next_release", "--nocapture"])
            .env("I8_NEXT_DIR", plant.dir.path())
            .env("I8_NEXT_HUB", hub.url())
            .env("I8_NEXT_HUB_ID", &hub.hub_id)
            .env("I8_NEXT_KEY", &hub.api_key)
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut next = Self {
            child,
            stop: talk.join("stop"),
        };
        for _ in 0..600 {
            if let Ok(address) = std::fs::read_to_string(talk.join("address")) {
                return (next, address.parse().unwrap());
            }
            assert!(next.child.try_wait().unwrap().is_none(), "it did not start");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("it does not listen");
    }

    async fn stop(mut self) {
        std::fs::write(&self.stop, "").unwrap();
        let status = tokio::time::timeout(WAIT, self.child.wait()).await;
        assert!(status.expect("it does not stop").unwrap().success());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "started by i8_rollback_acceptance"]
async fn i8_next_release() {
    let var = |name: &str| std::env::var(name).unwrap();
    let dir = std::path::PathBuf::from(var("I8_NEXT_DIR"));
    let mut config = Config::with_data_dir(&dir);
    config.listen = "127.0.0.1:0".parse().unwrap();
    config.hub_id = Some(var("I8_NEXT_HUB_ID"));
    let factory = tagclient_factory(HubConfig {
        url: var("I8_NEXT_HUB"),
        api_key: var("I8_NEXT_KEY"),
        tls_pinned_certs: Vec::new(),
    });
    let server = start_with_hub_links(config, factory).await.unwrap();
    let talk = dir.join("next-release");
    std::fs::write(talk.join("part"), server.local_addr().to_string()).unwrap();
    std::fs::rename(talk.join("part"), talk.join("address")).unwrap();
    // Never outlives a test that was stopped by force.
    let end = tokio::time::Instant::now() + Duration::from_secs(180);
    while !talk.join("stop").exists() && tokio::time::Instant::now() < end {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    server.shutdown().await.unwrap();
}

async fn wait_at(addr: SocketAddr, key: &str, what: &str, check: impl Fn(&Value) -> bool) -> Value {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let snapshot = get(addr, key, alarms::SNAPSHOT_PATH).await;
        if check(&snapshot) {
            return snapshot;
        }
        assert!(tokio::time::Instant::now() < deadline, "{what}: {snapshot}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The whole history of the alarm server itself, newest first.
async fn history_at(addr: SocketAddr, key: &str) -> Value {
    let page = get(addr, key, &format!("{HISTORY_PATH}?limit=1000")).await;
    assert!(page["next_before"].is_null());
    page
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires rollback.ps1"]
async fn i8_rollback_acceptance() {
    exercise(Scenario::Rollback).await;
}

async fn there_and_back(
    plant: &mut Plant,
    core: &ServerCore,
    terminal: &HttpClient,
    cid: scada_server::AlarmConnectionId,
    address: &std::sync::Mutex<SocketAddr>,
) {
    use banto_alarm_server_core::{restore, store};
    use scada_server::{
        AlarmApplyPrecondition as Pre, AlarmDefinitionsPut, AlarmDefinitionsState,
        AlarmDefinitionsTakeover, AlarmSource, ErrorCode,
    };
    let away: SocketAddr = "127.0.0.1:9".parse().unwrap();
    let key = plant.key.clone();
    let client = core.client();
    core.set_alarm_source(AlarmSource::AlarmServer).unwrap();
    let mut stream = client.alarms().await.unwrap();
    assert!(current_snapshot(&mut stream).await.history_id.is_none());
    let login = async || {
        let request = AlarmLoginRequest {
            connection_id: cid,
            username: "eng".into(),
            password: AlarmPassword::new("eng-password-1"),
        };
        client.alarm_login(&request).await.unwrap().token
    };
    let applied = async || {
        let read = client.alarm_definitions().await.unwrap();
        let AlarmDefinitionsState::Applied(applied) = read.state else {
            panic!("no applied definitions")
        };
        (read.hub_id, applied)
    };
    // The list with a class, over the version `now`, by PUT and by takeover.
    let requests = |hub_id: &str, now: &scada_server::AlarmAppliedVersion| {
        let mut definitions = now.definitions.clone();
        definitions[0]["labels"] = json!({"class": "major"});
        let hash = definitions::definitions_hash(&definitions).unwrap();
        (
            AlarmDefinitionsPut {
                connection_id: cid,
                hub_id: hub_id.into(),
                project_id: now.project_id.clone(),
                revision: now.revision + 1,
                hash: hash.clone(),
                definitions: definitions.clone(),
                precondition: Pre::IfMatch {
                    etag: now.etag.clone(),
                },
            },
            AlarmDefinitionsTakeover {
                connection_id: cid,
                hub_id: hub_id.into(),
                from_project_id: now.project_id.clone(),
                project_id: "project-b".into(),
                revision: 1,
                hash,
                definitions,
                if_match: now.etag.clone(),
            },
        )
    };

    // 1. The release before: one occurrence ended, one still not acknowledged.
    plant.plc_at(T_ON);
    let raised = plant
        .wait_snapshot("raised", |s| condition(s, ALARM)["active"] == true)
        .await;
    plant.ack_viewed(condition(&raised, ALARM)).await;
    plant.plc_at(T_OFF);
    plant
        .wait_snapshot("normal", |s| condition(s, ALARM)["display"] == "normal")
        .await;
    plant.plc_at(T_ON);
    let held = plant
        .wait_snapshot("held", |s| condition(s, ALARM)["active"] == true)
        .await;
    let occurrence = condition(&held, ALARM)["occurrence"].clone();
    let old = history_at(plant.addr(), &key).await;
    let old_rows = old["events"].as_array().unwrap().clone();
    assert!(old_rows.len() >= 4);
    let old_last = old_rows[0]["seq"].as_i64().unwrap();
    let (hub_id, original) = applied().await;

    // Stopped, and its database is kept aside.
    *address.lock().unwrap() = away;
    plant.server.take().unwrap().shutdown().await.unwrap();
    let database = plant.dir.path().join(store::DB_FILE_NAME);
    assert!(!database.with_extension("db-wal").exists(), "not closed");
    let kept = plant.dir.path().join("kept-before-update.db");
    std::fs::copy(&database, &kept).unwrap();
    // For release.py: the same database for the released executables.
    if let Some(keep) = std::env::var_os("I8_KEEP") {
        let keep = std::path::PathBuf::from(keep);
        std::fs::copy(&kept, keep.join("before.db")).unwrap();
        let facts = json!({"hubId": plant.hub().hub_id, "key": key, "history": old});
        std::fs::write(keep.join("before.json"), facts.to_string()).unwrap();
    }

    // 2. The update: the first start of the next release moves the database.
    let (next, addr) = NextRelease::start(plant).await;
    let moved = history_at(addr, &key).await;
    assert_eq!(moved["history_id"], old["history_id"]);
    let same: Vec<_> = moved["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["seq"].as_i64().unwrap() <= old_last)
        .cloned()
        .collect();
    assert_eq!(same, old_rows);
    let still = wait_at(addr, &key, "running", |s| s["engine"]["state"] == "running").await;
    assert_eq!(condition(&still, ALARM)["occurrence"], occurrence);
    assert_eq!(condition(&still, ALARM)["acked"], false);
    // The same connection: the position appears, and the classes are taken.
    *address.lock().unwrap() = addr;
    let mirrored = async |history: &Value| {
        let history = history["history_id"].as_str().unwrap();
        let mut stream = client.alarms().await.unwrap();
        tokio::time::timeout(WAIT * 2, async {
            while current_snapshot(&mut stream).await.history_id.as_deref() != Some(history) {}
        })
        .await
        .expect("the mirror did not come back");
        assert_eq!(
            client.alarm_status().await.unwrap().mirror.connection_id,
            Some(cid)
        );
    };
    mirrored(&old).await;
    let (_, now) = applied().await;
    assert_eq!(now.definitions, original.definitions);
    let (put, _) = requests(&hub_id, &now);
    client
        .alarm_definitions_put(&put, &login().await)
        .await
        .unwrap();
    plant.plc_at(T_OFF);
    wait_at(addr, &key, "returned", |s| {
        condition(s, ALARM)["active"] == false
    })
    .await;
    plant.plc_at(T_ON);
    wait_at(addr, &key, "classed", |s| {
        condition(s, ALARM)["active"] == true && condition(s, ALARM)["labels"]["class"] == "major"
    })
    .await;
    let classed = every_row(terminal, label_query(&["major"], false), 100).await;
    assert!(classed.len() >= 2 && classed.iter().all(|e| e.seq > old_last));
    let lost_from = old_last + 1;

    // 3. The way back. While it is away, the classes are not sent.
    let token = login().await;
    let (_, now) = applied().await;
    let (put, takeover) = requests(&hub_id, &now);
    *address.lock().unwrap() = away;
    next.stop().await;
    let refused = client
        .alarm_definitions_put(&put, &token)
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::AlarmUnreachable);
    let refused = client
        .alarm_definitions_takeover(&takeover, &token)
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::AlarmUnreachable);
    // The release before does not open the moved database, nor change it.
    let moved = std::fs::read(&database).unwrap();
    let error = store::open(plant.dir.path()).await.err().unwrap();
    assert!(error.to_string().contains("migration 111"), "{error}");
    assert!(std::fs::read(&database).unwrap() == moved);
    // It restores the kept one: a new history with the old rows.
    let restored = restore::run_restore(plant.dir.path(), &kept).await.unwrap();
    assert_ne!(old["history_id"], json!(restored.history_id));
    assert!(restored.pre_restore_backup_file_name.is_some());
    plant.server = Some(start_alarm(plant.dir.path(), plant.hub()).await);
    let back = history_at(plant.addr(), &key).await;
    assert_eq!(back["history_id"], json!(restored.history_id));
    let same: Vec<_> = back["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["seq"].as_i64().unwrap() <= old_last)
        .cloned()
        .collect();
    assert_eq!(same, old_rows);

    // 4. The same connection again, without a change of the setting: no
    // position, the definitions of then, and the classes are refused.
    *address.lock().unwrap() = plant.addr();
    let mut stream = client.alarms().await.unwrap();
    tokio::time::timeout(WAIT * 2, async {
        while current_snapshot(&mut stream).await.history_id.is_some() {}
    })
    .await
    .expect("the mirror did not come back");
    let token = login().await;
    let (hub_id, now) = applied().await;
    assert_eq!(now.definitions, original.definitions);
    assert_eq!(now.revision, original.revision);
    let (put, takeover) = requests(&hub_id, &now);
    let refused = client
        .alarm_definitions_put(&put, &token)
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::AlarmLabelsUnsupported);
    let refused = client
        .alarm_definitions_takeover(&takeover, &token)
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::AlarmLabelsUnsupported);
    let (_, after) = applied().await;
    assert_eq!((after.etag, after.definitions), (now.etag, now.definitions));
    // It goes on as before, over the numbers of the rows that were lost.
    plant
        .wait_snapshot("running", |s| s["engine"]["state"] == "running")
        .await;
    for (at, active) in [(T_OFF, false), (T_ON, true)] {
        plant.plc_at(at);
        plant
            .wait_snapshot("goes on", |s| condition(s, ALARM)["active"] == active)
            .await;
    }
    let rows = every_row(terminal, AlarmHistoryQuery::default(), 100).await;
    let reused = rows.iter().find(|e| e.seq == lost_from).unwrap();
    assert!(serde_json::to_value(reused).unwrap()["labels"]["class"].is_null());

    // 5. The update once more: the new history, without the rows that were
    // lost, and the classes are taken again.
    *address.lock().unwrap() = away;
    plant.server.take().unwrap().shutdown().await.unwrap();
    let (next, addr) = NextRelease::start(plant).await;
    *address.lock().unwrap() = addr;
    mirrored(&back).await;
    assert!(every_row(terminal, label_query(&["major"], false), 100)
        .await
        .is_empty());
    let (hub_id, now) = applied().await;
    let (put, _) = requests(&hub_id, &now);
    client
        .alarm_definitions_put(&put, &login().await)
        .await
        .unwrap();
    assert_eq!(applied().await.1.definitions, put.definitions);
    *address.lock().unwrap() = away;
    next.stop().await;
}
