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
