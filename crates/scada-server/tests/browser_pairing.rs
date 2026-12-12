//! Opt-in real browser test. No production profile or machine trust changes.
mod support;
use scada_server::{ServerCore, LAN_CERTIFICATE_FILE};
use std::{
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    time::Duration,
};
use support::{serve_lan, TempProfile};

#[tokio::test]
#[ignore = "needs Node and Playwright Chromium"]
async fn chromium_terminal_registration() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let (listener, _) = serve_lan(&core).await;
    let file: serde_json::Value =
        serde_json::from_slice(&std::fs::read(profile.path().join(LAN_CERTIFICATE_FILE)).unwrap())
            .unwrap();
    let mut node = Command::new("node")
        .arg("../../scripts/browser-pairing.mjs")
        .arg(listener.url())
        .arg(file["certificate"].as_str().unwrap())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let out = node.stdout.take().unwrap();
    let read = tokio::task::spawn_blocking(move || BufReader::new(out).lines().next());
    let result = tokio::time::timeout(Duration::from_secs(45), async {
        let number = read.await.unwrap().expect("registration number").unwrap();
        let pending = core.pairings().unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].terminal_name, "[Web] Panel 1");
        assert_eq!(pending[0].number, number);
        assert!(pending[0].terminal_confirmed);
        core.approve_pairing(pending[0].pairing_id).unwrap();
        loop {
            if let Some(exit) = node.try_wait().unwrap() {
                return exit;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    if result.is_err() {
        let _ = node.kill();
        let _ = node.wait();
    }
    assert!(result.unwrap().success());
    assert_eq!(core.terminals().unwrap().len(), 1);
    drop(listener);
    core.stop();
}
