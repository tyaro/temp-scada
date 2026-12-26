// The coordinator and the test-only desktop share public pairing metadata
// and stage markers only. Registration and alarm secrets stay in memory.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires the WebView2 desktop coordinator"]
async fn i8_desktop_acceptance() {
    let root = std::path::PathBuf::from(std::env::var_os("I8_DESKTOP").unwrap());
    let cancel = async {
        while !root.join("cancel").exists() {
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    };
    tokio::select! {
        result = tokio::time::timeout(Duration::from_secs(if std::env::var_os("I8_WIFI_PAIR").is_some(){660}else{210}), exercise(Scenario::Desktop)) => result.expect("WebView2 acceptance timeout"),
        _ = cancel => panic!("WebView2 coordinator cancelled"),
    }
}

async fn desktop_alarm(
    plant: &mut Plant,
    core: &ServerCore,
    client: &HttpClient,
    listener: scada_server::LanListener,
) {
    let root = std::path::PathBuf::from(std::env::var_os("I8_DESKTOP").unwrap());
    let wait = |name: &str| {
        let file = root.join(name);
        async move {
            while !file.exists() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    };
    let addr = listener.local_addr();
    assert!(addr.ip().is_loopback());
    let pin = core.lan_certificate_fingerprint().unwrap().unwrap();
    std::fs::write(root.join("pin"), pin.to_string()).unwrap();
    std::fs::write(root.join("port"), addr.port().to_string()).unwrap();
    let id = wait_for_peer(
        core,
        std::net::Ipv4Addr::LOCALHOST,
        "I8-WebView",
        &root.join("number"),
    )
    .await;
    let _subscription = client.subscribe().await.unwrap();
    let mut stream = client.alarms().await.unwrap();
    let first = current_snapshot(&mut stream).await;
    let embedded = core.client();
    let mut local = embedded.alarms().await.unwrap();
    assert_eq!(
        current_snapshot(&mut local).await.connection_id,
        first.connection_id
    );
    let admin = client
        .scada_ack_login(&AlarmLoginRequest {
            connection_id: first.connection_id,
            username: issuer::OWNER.into(),
            password: AlarmPassword::new(issuer::PASSWORD),
        })
        .await
        .unwrap();
    wait("tag-unavailable").await;
    plant.plc_at(T_HANG_OFF);
    let lost = plant
        .wait_snapshot("個別警報の評価不能", |s| {
            s["engine"]["state"] == "running"
                && condition(s, ALARM)["display"] == "normal"
                && !condition(s, ALARM)["unavailable"].is_null()
        })
        .await;
    assert!(matches!(
        condition(&lost, ALARM)["unavailable"].as_str(),
        Some("bad" | "stale")
    ));
    wait("raise").await;
    let last_attempt = plant.hub_last_attempt_ms().unwrap();
    plant.plc_at(T_HANG_ON);
    tokio::time::timeout(WAIT, async {
        while plant.hub_last_attempt_ms().unwrap() <= last_attempt {
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("Hub did not poll the unavailable tag");
    plant
        .wait_snapshot("評価不能中は未発報", |s| {
            s["engine"]["state"] == "running"
                && condition(s, ALARM)["display"] == "normal"
                && !condition(s, ALARM)["unavailable"].is_null()
        })
        .await;
    plant.plc_at(T_ON);
    let event = next_alarm(&mut stream, "occurred").await;
    assert!(event.changed_while_unavailable());
    assert_eq!(next_alarm(&mut local, "occurred").await, event);
    wait("return").await;
    plant.plc_at(T_OFF);
    let returned = next_alarm(&mut stream, "returned").await;
    assert_eq!(returned.occurrence, event.occurrence);
    assert_eq!(next_alarm(&mut local, "returned").await, returned);
    wait("signed-in").await;
    // A live administrator grant on the registered client must not allow
    // the unregistered in-process client to confirm the same occurrence.
    let request = AlarmAckRequest {
        connection_id: first.connection_id,
        items: vec![AlarmAckItem {
            id: ALARM.into(),
            occurrence: returned.occurrence.clone().unwrap(),
            recurrence: returned.recurrence.unwrap().try_into().unwrap(),
        }],
    };
    assert_eq!(
        embedded
            .alarm_ack(&request, &admin.token)
            .await
            .unwrap_err()
            .code,
        scada_server::ErrorCode::AlarmPermissionDenied
    );
    assert_eq!(
        condition(&plant.snapshot().await, ALARM)["display"],
        "returned_unacked"
    );
    // Logging out another terminal must not invalidate the desktop user's grant.
    client
        .alarm_logout(
            &scada_server::AlarmLogoutRequest {
                connection_id: first.connection_id,
            },
            &admin.token,
        )
        .await
        .unwrap();
    std::fs::write(root.join("logged-out"), "").unwrap();
    wait("confirm").await;
    let ack = next_alarm(&mut stream, "acked").await;
    assert_eq!(next_alarm(&mut local, "acked").await, ack);
    let history = embedded
        .alarm_history(&AlarmHistoryQuery::default())
        .await
        .unwrap();
    // History adds the upstream source and Hub to the live event.
    let mut stored = ack.clone();
    stored.source = Some("alarmServer".into());
    stored.hub_id = Some(plant.hub().hub_id.clone());
    assert!(history.events.contains(&stored));
    let uid = plant
        .server
        .as_ref()
        .unwrap()
        .issuer
        .account("op1")
        .await
        .account_uid
        .unwrap();
    assert_eq!(ack.occurrence, event.occurrence);
    assert_eq!(ack.actor_scada_id.as_deref(), Some(uid.as_str()));
    assert_eq!(ack.actor_terminal.as_deref(), Some("I8-WebView"));
    assert_eq!(ack.actor_source.as_deref(), Some("scada"));
    std::fs::write(root.join("acked"), "").unwrap();
    wait("cut").await;
    drop((stream, _subscription, listener));
    wait("resume").await;
    plant.plc_at(T_ON);
    plant
        .wait_snapshot("offline alarm", |s| {
            condition(s, ALARM)["display"] == "active_unacked"
        })
        .await;
    let offline = next_alarm(&mut local, "occurred").await;
    assert_ne!(offline.occurrence, event.occurrence);
    println!("PASS embedded subscription, ACK history and new occurrence during shared disconnect");
    core.set_lan_listen(scada_server::LanListen {
        enabled: true,
        address: addr.ip(),
        port: addr.port(),
    })
    .unwrap();
    let _restored = scada_server::LanListener::bind(core).await.unwrap();
    wait("verified").await;
    assert!(core
        .terminals()
        .unwrap()
        .iter()
        .any(|t| t.id == id && t.connections > 0));
    assert_eq!(
        condition(&plant.snapshot().await, ALARM)["display"],
        "active_unacked"
    );
    wait("closed").await;
    plant.plc_at(T_OFF);
    let back = next_alarm(&mut local, "returned").await;
    assert_eq!(back.occurrence, offline.occurrence);
    plant.plc_at(T_ON);
    let again = next_alarm(&mut local, "reoccurred").await;
    assert_eq!(again.occurrence, offline.occurrence);
    assert!(again.recurrence > offline.recurrence);
    plant.plc_at(T_OFF);
    let end = next_alarm(&mut local, "returned").await;
    assert_eq!(end.recurrence, again.recurrence);
    std::fs::write(root.join("cycle"), "").unwrap();
    wait("history").await;
    plant.plc_at(T_ON);
    let active = next_alarm(&mut local, "reoccurred").await;
    assert_eq!(active.occurrence, offline.occurrence);
    let confirmed = next_alarm(&mut local, "acked").await;
    assert_eq!(confirmed.occurrence, active.occurrence);
    assert_eq!(confirmed.recurrence, active.recurrence);
    assert_eq!(confirmed.actor_terminal.as_deref(), Some("I8-WebView"));
    wait("active-ack-shown").await;
    plant.plc_at(T_OFF);
    let cleared = next_alarm(&mut local, "returned").await;
    assert_eq!(cleared.occurrence, active.occurrence);
    wait("active-ack-verified").await;
    core.revoke_terminal(id).unwrap();
}

use std::process::{Child, Command, Stdio};
struct Window(Child);
impl Drop for Window {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

impl Window {
    fn start(dir: &std::path::Path, slot: &str, test: &str) -> Self {
        let app = Window(
            Command::new(std::env::var_os("I8_EMBEDDED_EXE").unwrap())
                .args(["--exact", "--ignored", "--nocapture", test])
                .env("I8_EDITOR_SLOT", slot)
                .env("LOCALAPPDATA", dir)
                .env("APPDATA", dir.join("roaming"))
                .env("WEBVIEW2_USER_DATA_FOLDER", dir.join("wv"))
                .env(
                    "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
                    match std::env::var_os("I8_LABELS") {
                        Some(_) => "--remote-debugging-port=0 --remote-debugging-address=127.0.0.1 --mute-audio",
                        None => "--remote-debugging-port=0 --remote-debugging-address=127.0.0.1",
                    },
                )
                .stdin(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        std::fs::write(dir.join("pid"), app.0.id().to_string()).unwrap();

        app
    }
    async fn finished(&mut self) {
        loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

fn hub_record(plant: &Plant) -> (u16, &str) {
    let hub_addr = plant
        .hub()
        .url()
        .strip_prefix("http://")
        .unwrap()
        .parse::<std::net::SocketAddr>()
        .unwrap();
    assert!(hub_addr.ip().is_loopback());

    (hub_addr.port(), plant.hub().api_key.as_str())
}

async fn editor_conflict(plant: &mut Plant, key: &str, root: &std::path::Path) {
    plant
        .server
        .as_ref()
        .unwrap()
        .issuer
        .create("eng2", &["alarm.read", "alarm.define"])
        .await;
    let mut windows = Vec::new();
    for slot in ["editor-a", "editor-b"] {
        let dir = root.join(slot);
        let mut app = Window::start(&dir, slot, "server::desktop_acceptance::editor");
        serde_json::to_writer(
            app.0.stdin.take().unwrap(),
            &(plant.addr().port(), key, hub_record(plant)),
        )
        .unwrap();
        windows.push(app);
    }
    while !root.join("verified").exists() {
        for w in &mut windows {
            assert!(w.0.try_wait().unwrap().is_none(), "Editor exited early");
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let read = get(
        plant.addr(),
        &plant.key,
        &format!("/api/v1/definitions/{}", plant.hub().hub_id),
    )
    .await;
    assert_eq!(read["revision"], 2);
    assert_eq!(read["apply_generation"], 2);
    assert_eq!(read["applied_by"], "eng");
    assert_eq!(read["definitions"][0]["name"], "炉 1 変更 A");
    // Make the final viewer's logout undeliverable on both Editor hosts.
    plant.server.take().unwrap().shutdown().await.unwrap();
    std::fs::write(root.join("confirmed"), "").unwrap();
    for w in &mut windows {
        w.finished().await;
    }
}

// Dual mode runs the real embedded core inside the first Runtime window.
// Only the child reading this anonymous pipe ever receives fixture secrets.
async fn dual_desktop(plant: &mut Plant, key: &str) {
    let root = std::path::PathBuf::from(std::env::var_os("I8_DESKTOP").unwrap());
    if std::env::var_os("I8_EDITORS").is_some() {
        assert!(plant.addr().ip().is_loopback());
        return editor_conflict(plant, key, &root).await;
    }
    let dir = root.join("embedded");
    std::fs::create_dir(&dir).unwrap();
    let (draft, secret, issuer_task) = registration(plant, None).await;
    assert!(plant.addr().ip().is_loopback());
    let labels = std::env::var_os("I8_LABELS").is_some();
    let steady = match labels {
        true => {
            classed_definitions(plant, &root).await;
            Some(same_address(plant.addr()).await)
        }
        false => None,
    };

    let link = if std::env::var_os("I8_PENDING").is_some() {
        Some(
            loopback_link(
                plant.addr(),
                "127.0.0.1:0".parse().unwrap(),
                Some(root.join("resume-alarm")),
            )
            .await,
        )
    } else {
        None
    };
    let address = link
        .as_ref()
        .map(|(addr, _)| *addr)
        .or(steady.as_ref().map(|(addr, _)| *addr))
        .unwrap_or(plant.addr());
    let mut app = Window::start(
        &dir,
        "embedded",
        "server::desktop_acceptance::embedded_runtime",
    );
    serde_json::to_writer(
        app.0.stdin.take().unwrap(),
        &(address.port(), key, draft, secret, hub_record(plant)),
    )
    .unwrap();
    grant_operator(plant).await;
    if let Some((_, target)) = steady {
        classed_steps(plant, &root, &target).await;
        app.finished().await;
        issuer_task.abort();
        return;
    }
    let wait = |name: &str| {
        let path = root.join(name);
        async move {
            while !path.exists() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    };
    wait("raise").await;
    plant.plc_at(T_ON);
    wait("return").await;
    plant.plc_at(T_OFF);
    wait("verified").await;
    assert_eq!(
        history_kinds(plant.addr(), &plant.key).await,
        ["occurred", "returned", "acked"]
    );
    let history = get(
        plant.addr(),
        &plant.key,
        &format!("{HISTORY_PATH}?alarm={ALARM}&kind=acked"),
    )
    .await;
    let ack = &history["events"][0];
    let uid = plant
        .server
        .as_ref()
        .unwrap()
        .issuer
        .account("op1")
        .await
        .account_uid
        .unwrap();
    assert_eq!(ack["actor_scada_id"], uid);
    assert_eq!(ack["actor_terminal"], "I8-WebView");
    assert_eq!(ack["actor_source"], "scada");
    assert_eq!(
        condition(&plant.snapshot().await, ALARM)["display"],
        "normal"
    );
    if std::env::var_os("I8_TRAY").is_some() && std::env::var_os("I8_WIFI_PAIR").is_none() {
        // Leave a fresh alarm visible when the embedded Runtime shuts down.
        plant.plc_at(T_ON);
    }
    std::fs::write(root.join("confirmed"), "").unwrap();
    app.finished().await;
    if let Some((_, task)) = link {
        task.abort();
    }
    issuer_task.abort();
}

/// Applies the coordinator's list, with its classes, over the first one.
async fn classed_definitions(plant: &Plant, root: &std::path::Path) {
    let list: Vec<Value> =
        serde_json::from_slice(&std::fs::read(root.join("definitions.json")).unwrap()).unwrap();
    let hash = definitions::definitions_hash(&list).unwrap();
    let path = format!("/api/v1/definitions/{}", plant.hub().hub_id);
    let eng = login(plant.addr(), "eng", "eng-password-1").await;
    let read = get(plant.addr(), &plant.key, &path).await;
    let body = json!({
        "project_id": read["project_id"], "revision": 2, "hash": hash, "definitions": list,
    });
    // The refusal of another version names the one of now.
    let put = async |etag: &str| {
        let condition = [("If-Match", etag)];
        call(plant.addr(), "PUT", &path, &eng, &condition, Some(&body)).await
    };
    let (code, refused) = put("\"none\"").await;
    assert_eq!(code, 412, "{refused}");
    let (code, answer) = put(refused["current_etag"].as_str().unwrap()).await;
    assert_eq!(code, 200, "{answer}");
}

/// Follows the numbered steps of labels.mjs: the signal of the simulated
/// PLC, or a restart of the alarm server at the same address.
async fn classed_steps(
    plant: &mut Plant,
    root: &std::path::Path,
    target: &std::sync::Mutex<SocketAddr>,
) {
    for step in 1.. {
        let file = root.join(format!("step-{step}"));
        while !file.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        match std::fs::read_to_string(&file).unwrap().as_str() {
            "on" => plant.plc_at(T_ON),
            "off" => plant.plc_at(T_OFF),
            "restart" => {
                plant.restart_alarm_server().await;
                *target.lock().unwrap() = plant.addr();
            }
            "end" => return,
            other => panic!("unknown step {other}"),
        }
        std::fs::write(root.join(format!("did-{step}")), "").unwrap();
    }
}
