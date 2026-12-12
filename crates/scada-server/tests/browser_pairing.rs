//! Opt-in real browser test. No production profile or machine trust changes.
mod support;
use scada_server::{ServerCore, LAN_CERTIFICATE_FILE};
use std::{
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    time::Duration,
};
use support::{serve_lan, TempProfile};

use scada_server::{
    ack_access::{desktop::Identity, Account, Check, Issuer, Principal},
    ErrorCode, ServerError,
};
use std::sync::Arc;
struct Login;
struct Reader {
    expire: std::sync::atomic::AtomicBool,
    temporary: bool,
}
impl Issuer for Login {
    fn login<'a>(&'a self, name: &'a str, password: &'a str) -> Check<'a, Arc<dyn Account>> {
        Box::pin(async move {
            if matches!(name, "reader" | "temporary") && password == "fixture" {
                Ok(Arc::new(Reader {
                    expire: Default::default(),
                    temporary: name == "temporary",
                }) as Arc<dyn Account>)
            } else {
                Err(ServerError::new(ErrorCode::AlarmLoginFailed, "denied"))
            }
        })
    }
}
impl Account for Reader {
    fn desktop(&self) -> Check<'_, Identity> {
        Box::pin(async {
            if self.temporary && self.expire.swap(true, std::sync::atomic::Ordering::Relaxed) {
                return Err(ServerError::new(ErrorCode::AlarmSessionExpired, "expired"));
            }
            Ok(Identity {
                issuer: "test".into(),
                sub: "test-id".into(),
                username: "reader".into(),
                role: "viewer".into(),
                display_name: String::new(),
                operate: false,
                alarm_ack: false,
            })
        })
    }
    fn check(&self) -> Check<'_, Principal> {
        Box::pin(async { Ok(Principal::Guest) })
    }
}

#[tokio::test]
#[ignore = "needs Node and Playwright Chromium"]
async fn chromium_terminal_registration() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    core.enable_scada_ack(Arc::new(Login), Default::default())
        .unwrap();
    use support::{
        alarm::{snapshot, FakeAlarmServer, READ_KEY},
        reader::MockReader,
        HUB_A,
    };
    let fake = FakeAlarmServer::default();
    fake.connection(vec![snapshot(HUB_A, 7, "s1", 40, 12)]);
    let hub = MockReader::connected();
    core.set_hub_reader(Some(hub.reader()));
    tokio::time::timeout(Duration::from_secs(10), async {
        while core.status().unwrap().hub.state != scada_server::HubLinkState::Connected {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    core.set_alarm_server(&fake.serve().await, None, READ_KEY)
        .unwrap();
    core.set_alarm_source(scada_server::AlarmSource::AlarmServer)
        .unwrap();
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
    assert!(fake.relayed().is_empty());
    drop(listener);
    core.stop();
}
