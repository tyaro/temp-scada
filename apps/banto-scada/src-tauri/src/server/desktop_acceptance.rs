//! Explicit WebView2 acceptance only. No production flags or persistent credentials.
use super::*;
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
    let url = format!("https://127.0.0.1:{port}");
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
            registration = pairing.poll(&clock).await;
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
        project_path: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../examples/process.project.json"),
    };
    crate::run_desktop(tauri::Builder::default().any_thread(), mode, move |auth| {
        ServerHost::launch_advertising(
            Ok(dir),
            keys,
            Arc::new(MemoryAlarmKeys::default()),
            0,
            None,
            auth.auth_host(),
        )
    });
}
