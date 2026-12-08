//! Helpers shared by the integration tests.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

use scada_server::{
    http, InstanceId, LanListen, LanListener, ServerConfig, ServerCore, SharedTarget,
};

/// A profile directory removed after the test.
pub struct TempProfile(PathBuf);

impl TempProfile {
    pub fn new() -> Self {
        let dir =
            std::env::temp_dir().join(format!("scada-server-test-{}", InstanceId::generate()));
        Self(dir)
    }

    pub fn config(&self) -> ServerConfig {
        ServerConfig::new(&self.0)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempProfile {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Binds the router of `core` on a free loopback port for the rest of the
/// test and returns its base URL.
pub async fn serve(core: &ServerCore) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let url = format!("http://{}", listener.local_addr().unwrap());
    let router = http::router(core);
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    url
}

/// The shared target of `core` served at `url`.
pub fn target(core: &ServerCore, url: &str) -> SharedTarget {
    SharedTarget {
        url: url.to_owned(),
        service_id: core.service_id(),
        certificate_fingerprint: None,
    }
}

/// Enables the LAN listener of `core` on a free loopback port, binds it, and
/// returns it with the pinned target (S9b-4a). Keep the listener for as long
/// as the test needs the route.
pub async fn serve_lan(core: &ServerCore) -> (LanListener, SharedTarget) {
    let fingerprint = core
        .set_lan_listen(LanListen {
            enabled: true,
            address: std::net::Ipv4Addr::LOCALHOST.into(),
            port: 0,
        })
        .expect("enable the LAN listener")
        .expect("a fingerprint");
    let listener = LanListener::bind(core)
        .await
        .expect("bind the LAN listener");
    let target = SharedTarget {
        url: listener.url().to_owned(),
        service_id: core.service_id(),
        certificate_fingerprint: Some(fingerprint),
    };
    (listener, target)
}

/// A Hub for the relay tests (S9b-5a): it records every write it is sent
/// and answers `answer`, after a permit of `hold` when holding.
pub struct MockHub {
    pub calls: std::sync::Arc<std::sync::Mutex<Vec<scada_server::HubWrite>>>,
    pub entered: std::sync::Arc<tokio::sync::Notify>,
    pub hold: Option<std::sync::Arc<tokio::sync::Semaphore>>,
    pub answer: scada_server::HubAnswer,
    /// The endpoint of the Hub this mock stands for ([`HUB_A`] by default).
    pub hub: String,
}

/// The Hub the test requests are checked against by default.
pub const HUB_A: &str = "http://hub-a.test:8000";

impl MockHub {
    /// Answers at once: accepted with audit id 7.
    pub fn accepting() -> Self {
        Self {
            calls: Default::default(),
            entered: Default::default(),
            hold: None,
            answer: scada_server::HubAnswer::Accepted { audit_id: Some(7) },
            hub: HUB_A.into(),
        }
    }

    /// Answers accepted after each permit added to `hold`.
    pub fn holding() -> Self {
        Self {
            hold: Some(std::sync::Arc::new(tokio::sync::Semaphore::new(0))),
            ..Self::accepting()
        }
    }

    pub fn answering(answer: scada_server::HubAnswer) -> Self {
        Self {
            answer,
            ..Self::accepting()
        }
    }

    /// Lets one held write answer.
    pub fn release(&self) {
        self.hold.as_ref().expect("a holding hub").add_permits(1);
    }

    pub fn calls(&self) -> Vec<scada_server::HubWrite> {
        self.calls.lock().unwrap().clone()
    }

    /// A writer sharing this hub's record, hold and answer.
    pub fn writer(&self) -> std::sync::Arc<dyn scada_server::HubWriter> {
        std::sync::Arc::new(Self {
            calls: self.calls.clone(),
            entered: self.entered.clone(),
            hold: self.hold.clone(),
            answer: self.answer.clone(),
            hub: self.hub.clone(),
        })
    }
}

impl scada_server::HubWriter for MockHub {
    fn hub(&self) -> &str {
        &self.hub
    }

    fn write(&self, write: scada_server::HubWrite) -> scada_server::HubWriteFuture {
        self.calls.lock().unwrap().push(write);
        self.entered.notify_one();
        let hold = self.hold.clone();
        let answer = self.answer.clone();
        Box::pin(async move {
            if let Some(hold) = hold {
                hold.acquire().await.expect("open").forget();
            }
            answer
        })
    }
}

/// A write request to `equipment` / `target` with this record id.
pub fn write_request(equipment: &str, target: &str, id: &str) -> scada_server::WriteRequest {
    scada_server::WriteRequest {
        project_id: "project-1".into(),
        project_digest: "sha256:0".into(),
        equipment_id: equipment.into(),
        target: target.into(),
        value: scada_server::WriteValue::Num(1.5),
        correlation_id: id.into(),
        user: "山田".into(),
        hub: HUB_A.into(),
    }
}
