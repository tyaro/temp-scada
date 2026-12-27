//! Explicit WebView2 acceptance only. No production flags or persistent credentials.
use super::*;

fn test_hub(
    record: Option<(u16, String)>,
) -> (scada_host::Bootstrapper, Arc<dyn scada_host::KeyStore>) {
    use banto_hub_bootstrap::state::memory::{MemoryKeyStore, MemoryState};
    let keys = Arc::new(MemoryKeyStore::new());
    let bootstrap = scada_host::Bootstrapper::new(
        "temp-scada-test",
        "11111111-2222-4333-8444-555555555555",
        keys.clone(),
        Arc::new(MemoryState::new()),
    );
    if let Some((port, key)) = record {
        let result = tauri::async_runtime::block_on(
            bootstrap.adopt_manual_key(&format!("http://127.0.0.1:{port}"), key),
        )
        .unwrap();
        assert!(
            result.status.is_connected(),
            "fixture Hub was not connected"
        );
    }
    (bootstrap, keys)
}

use scada_server::{
    MemoryAlarmKeys, MemoryKeyStore, NewRegistration, PairingClock, PairingStorage, TerminalPairing,
};
use std::{
    fs,
    time::{Duration, Instant},
};

#[test]
#[ignore = "requires scripts/i8-acceptance and an isolated WebView2 profile"]
fn shared_runtime() {
    let root = PathBuf::from(std::env::var_os("I8_DESKTOP").unwrap());
    let dir = scada_host::local_data_dir().unwrap();
    assert_eq!(dir, root.join("temp-scada"));
    assert_eq!(
        PathBuf::from(std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").unwrap()),
        root.join("wv")
    );
    assert!(!dir.exists());
    let keys: SharedKeys = Arc::new(MemoryKeyStore::default());
    let port: u16 = fs::read_to_string(root.join("port"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let ip = match fs::read_to_string(root.join("address")) {
        Ok(s) => s.trim().parse::<std::net::Ipv4Addr>().unwrap(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => std::net::Ipv4Addr::LOCALHOST,
        Err(e) => panic!("{e}"),
    };
    assert!(ip.is_loopback() || ip.is_private());
    let url = format!("https://{ip}:{port}");
    let pin = fs::read_to_string(root.join("pin"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    tauri::async_runtime::block_on(async {
        let clock: PairingClock = Arc::new(Instant::now);
        let mut pairing = TerminalPairing::start(&url, "I8-WebView", clock())
            .await
            .unwrap();
        fs::write(root.join("number"), pairing.view(clock()).number).unwrap();
        let mut registration = pairing.confirm(&clock).await;
        while registration.is_none() && pairing.is_open() {
            tokio::time::sleep(Duration::from_millis(150)).await;
            registration = pairing.poll(&clock, None).await;
        }
        PairingStorage::new(dir.clone(), keys.clone())
            .store(&NewRegistration {
                url,
                service_id: pairing.service_id(),
                certificate_fingerprint: Some(pin),
                registration: registration.unwrap(),
            })
            .await
            .unwrap();
    });
    let mode = AppMode::Runtime {
        project_path: root.join("process.project.json"),
    };
    crate::run_desktop(
        tauri::Builder::default().any_thread(),
        mode,
        || Ok(test_hub(None)),
        move |auth| {
            ServerHost::launch_advertising(
                Ok(dir),
                keys,
                Arc::new(MemoryAlarmKeys::default()),
                0,
                None,
                None,
                auth.auth_host(),
            )
        },
    );
}

// The Plant process passes temporary credentials directly to the embedded
// server via an anonymous stdin pipe. They never enter the shared UI.
#[test]
#[ignore = "requires the dual WebView2 coordinator"]
fn embedded_runtime() {
    let root = PathBuf::from(std::env::var_os("I8_DESKTOP").unwrap());
    let dir = scada_host::local_data_dir().unwrap();
    assert_eq!(dir, root.join("embedded/temp-scada"));
    assert_eq!(
        PathBuf::from(std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").unwrap()),
        root.join("embedded/wv")
    );
    assert!(!dir.exists());
    let (port, key, draft, secret, hub): (u16, String, String, String, (u16, String)) =
        serde_json::from_reader(std::io::stdin().lock()).expect("fixture input");
    let mode = AppMode::Runtime {
        project_path: root.join("process.project.json"),
    };
    let tray_root = root.clone();
    let once = std::sync::Once::new();
    let builder = tauri::Builder::<tauri::Wry>::default()
        .any_thread()
        .on_window_event(move |window, event| {
            if matches!(event, tauri::WindowEvent::CloseRequested { .. })
                && std::env::var_os("I8_TRAY").is_some()
            {
                once.call_once(|| watch_tray(window.app_handle().clone(), tray_root.clone()));
            }
        });
    crate::run_desktop(
        builder,
        mode,
        move || Ok(test_hub(Some(hub))),
        move |auth| {
            let auth = auth.auth_host().unwrap();
            let server = ServerHost::launch_advertising(
                Ok(dir),
                Arc::new(MemoryKeyStore::default()),
                Arc::new(MemoryAlarmKeys::default()),
                0,
                None,
                None,
                Some(auth.clone()),
            );
            tauri::async_runtime::block_on(async {
                let mut guard = server.host.write().await;
                let host = guard.as_mut().unwrap();
                let core = host.core().unwrap();
                scada_host::shared_identity::install_loopback_fixture(core, &auth, &draft, secret)
                    .await
                    .unwrap();
                core.save_alarm_server(&format!("http://127.0.0.1:{port}"), None, &key)
                    .unwrap();
                core.set_alarm_source(scada_server::AlarmSource::AlarmServer)
                    .unwrap();
                let (bind, remote, listen_port) = match std::env::var("I8_WIFI_PAIR") {
                    Ok(pair) => {
                        let (local, remote) = pair.split_once(',').unwrap();
                        let local = local.parse::<std::net::Ipv4Addr>().unwrap();
                        let remote = remote.parse::<std::net::Ipv4Addr>().unwrap();
                        assert!(local.is_private() && remote.is_private() && local != remote);
                        (local, remote, 18735)
                    }
                    Err(_) => (
                        std::net::Ipv4Addr::LOCALHOST,
                        std::net::Ipv4Addr::LOCALHOST,
                        0,
                    ),
                };
                let lan = host
                    .set_lan_listen(scada_server::LanListen {
                        enabled: true,
                        address: bind.into(),
                        port: listen_port,
                    })
                    .await
                    .unwrap();
                // Match the normal server_lan_listen_set path, including the close guard.
                server.note_lan(host);
                let addr: std::net::SocketAddr = lan
                    .url
                    .unwrap()
                    .strip_prefix("https://")
                    .unwrap()
                    .parse()
                    .unwrap();
                assert_eq!(addr.ip(), bind);
                fs::write(
                    root.join("pin"),
                    lan.certificate_fingerprint.unwrap().to_string(),
                )
                .unwrap();
                fs::write(root.join("port"), addr.port().to_string()).unwrap();
                // The classes are looked at in a browser terminal (#480 L6).
                let terminal = match std::env::var_os("I8_LABELS") {
                    Some(_) => "[Web] I8-Browser",
                    None => "I8-WebView",
                };
                tokio::time::timeout(Duration::from_secs(420), async {
                    loop {
                        for peer in host.pairings().unwrap() {
                            if peer.peer == remote
                                && peer.terminal_name == terminal
                                && peer.terminal_confirmed
                            {
                                if let Ok(number) = fs::read_to_string(root.join("number")) {
                                    assert_eq!(peer.number, number.trim());
                                    host.approve_pairing(peer.pairing_id).unwrap();
                                    return;
                                }
                            }
                        }
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                })
                .await
                .expect("shared window pairing");
            });
            server
        },
    );
}

// Automatic tests request a reveal. In the attended test only observe it.
fn watch_tray(app: tauri::AppHandle, root: PathBuf) {
    tauri::async_runtime::spawn(async move {
        let mut hidden = false;
        let mut opening = false;
        loop {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let Some(window) = app.get_webview_window("runtime") else {
                return;
            };
            if !hidden
                && window.is_visible().ok() == Some(false)
                && app.tray_by_id(crate::close::TRAY_ID).is_some()
            {
                hidden = true;
                fs::write(root.join("hidden"), "").unwrap();
            }
            if hidden && !opening && root.join("restore").exists() {
                opening = true;
                crate::close::show_window(&app, "runtime");
            }
            if (opening || (hidden && std::env::var_os("I8_ATTENDED").is_some()))
                && window.is_visible().ok() == Some(true)
            {
                fs::write(root.join("restored"), "").unwrap();
                return;
            }
        }
    });
}

#[test]
#[ignore = "requires two isolated Editor profiles and a disposable alarm server"]
fn editor() {
    let root = PathBuf::from(std::env::var_os("I8_DESKTOP").unwrap());
    let slot = std::env::var("I8_EDITOR_SLOT").unwrap();
    assert!(matches!(slot.as_str(), "editor-a" | "editor-b"));
    let dir = root.join(&slot);
    let data = scada_host::local_data_dir().unwrap();
    assert_eq!(data, dir.join("temp-scada"));
    assert!(!data.exists());
    assert_eq!(
        PathBuf::from(std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").unwrap()),
        dir.join("wv")
    );
    let (port, key, hub): (u16, String, (u16, String)) =
        serde_json::from_reader(std::io::stdin().lock()).expect("editor fixture");
    crate::run_desktop(
        tauri::Builder::default()
            .any_thread()
            .manage(crate::project::FixtureProject(
                dir.join("process.project.json"),
            )),
        AppMode::Editor,
        move || Ok(test_hub(Some(hub))),
        move |auth| {
            let server = ServerHost::launch_advertising(
                Ok(data),
                Arc::new(MemoryKeyStore::default()),
                Arc::new(MemoryAlarmKeys::default()),
                0,
                None,
                None,
                auth.auth_host(),
            );
            tauri::async_runtime::block_on(async {
                let guard = server.host.read().await;
                let core = guard.as_ref().unwrap().core().unwrap();
                core.save_alarm_server(&format!("http://127.0.0.1:{port}"), None, &key)
                    .unwrap();
                core.set_alarm_source(scada_server::AlarmSource::AlarmServer)
                    .unwrap();
            });
            server
        },
    );
}

/// The read key and the Hub record of the publication acceptance, kept in
/// its own folder so that Editor and Runtime, two processes, share them. The
/// Windows credential store is never used.
struct FolderStore(PathBuf);

impl FolderStore {
    fn keys(&self) -> std::collections::BTreeMap<String, String> {
        match fs::read(self.0.join("keys.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Default::default(),
            Err(error) => panic!("{error}"),
        }
    }

    fn write_keys(&self, keys: &std::collections::BTreeMap<String, String>) {
        fs::write(self.0.join("keys.json"), serde_json::to_vec(keys).unwrap()).unwrap();
    }
}

impl scada_host::KeyStore for FolderStore {
    fn get(&self, account: &str) -> banto_hub_bootstrap::Result<Option<String>> {
        Ok(self.keys().remove(account))
    }

    fn set(&self, account: &str, secret: &str) -> banto_hub_bootstrap::Result<()> {
        let mut keys = self.keys();
        keys.insert(account.to_owned(), secret.to_owned());
        self.write_keys(&keys);
        Ok(())
    }

    fn delete(&self, account: &str) -> banto_hub_bootstrap::Result<()> {
        let mut keys = self.keys();
        keys.remove(account);
        self.write_keys(&keys);
        Ok(())
    }
}

impl banto_hub_bootstrap::BootstrapState for FolderStore {
    fn load(&self) -> banto_hub_bootstrap::Result<Option<banto_hub_bootstrap::HubRecord>> {
        match fs::read(self.0.join("record.json")) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes).unwrap())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => panic!("{error}"),
        }
    }

    fn save(&self, record: &banto_hub_bootstrap::HubRecord) -> banto_hub_bootstrap::Result<()> {
        fs::write(
            self.0.join("record.json"),
            serde_json::to_vec(record).unwrap(),
        )
        .unwrap();
        Ok(())
    }

    fn clear(&self) -> banto_hub_bootstrap::Result<()> {
        let _ = fs::remove_file(self.0.join("record.json"));
        Ok(())
    }
}

/// Editor or Runtime (`HUB_ACCEPT_MODE`) against a separate local-admin Hub.
#[test]
#[ignore = "requires scripts/hub-publication-acceptance.mjs and an isolated Hub"]
fn hub_publication() {
    let root = PathBuf::from(std::env::var_os("HUB_ACCEPT").unwrap());
    let dir = scada_host::local_data_dir().unwrap();
    assert_eq!(dir, root.join("temp-scada"));
    assert_eq!(
        PathBuf::from(std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").unwrap()),
        root.join("wv")
    );
    let project = root.join("hub.project.json");
    let mode = match std::env::var("HUB_ACCEPT_MODE").unwrap().as_str() {
        "editor" => AppMode::Editor,
        "runtime" => AppMode::Runtime {
            project_path: project.clone(),
        },
        other => panic!("unknown mode {other}"),
    };
    let hub = move || {
        let keys: Arc<dyn scada_host::KeyStore> = Arc::new(FolderStore(root.clone()));
        let bootstrap = scada_host::Bootstrapper::new(
            "temp-scada",
            scada_host::local_installation_id()?,
            keys.clone(),
            Arc::new(FolderStore(root)),
        );
        Ok((bootstrap, keys))
    };
    crate::run_desktop(
        tauri::Builder::default()
            .any_thread()
            .manage(crate::project::FixtureProject(project)),
        mode,
        hub,
        move |auth| {
            ServerHost::launch_advertising(
                Ok(dir),
                Arc::new(MemoryKeyStore::default()),
                Arc::new(MemoryAlarmKeys::default()),
                0,
                None,
                None,
                auth.auth_host(),
            )
        },
    );
}
