//! Helpers shared by the integration tests.
#![allow(dead_code)]

pub mod alarm;
pub mod reader;

use std::fs;
use std::path::{Path, PathBuf};

use std::sync::Arc;
use std::time::Instant;

use scada_server::{
    http, InstanceId, LanListen, LanListener, PairingClock, ServerConfig, ServerCore, SharedTarget,
    StoredRegistration, TerminalPairing,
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

/// Registers a terminal named `name` with `core` served at `url` by a
/// pairing (段階 3, design §5.4): the server's operator approves the
/// request and the terminal's user confirms the number. The registration
/// is returned, not stored.
pub async fn register(core: &ServerCore, url: &str, name: &str) -> StoredRegistration {
    let clock: PairingClock = Arc::new(Instant::now);
    let mut pairing = TerminalPairing::start(url, name, clock())
        .await
        .expect("pairing request");
    let shown = core.pairings().expect("pairings");
    let request = shown
        .iter()
        .find(|p| p.terminal_name == name.trim())
        .expect("the request is shown on the server");
    core.approve_pairing(request.pairing_id).expect("approve");
    pairing.confirm(&clock).await.expect("registered")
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
    /// The `hub_id` this mock's status answers ([`HUB_A`] by default;
    /// `None` is a Hub before upstream #1295).
    pub hub_id: Option<String>,
    /// The status cannot be read (the writer answers `hub_unavailable`).
    pub status_fails: bool,
    /// Holds the `hub_id` read, the last step under the gate before the
    /// Hub request (#315 T2b, scada-server-core §6 (2)), after each permit.
    pub id_hold: Option<std::sync::Arc<tokio::sync::Semaphore>>,
    /// Notified when the `hub_id` is read.
    pub id_entered: std::sync::Arc<tokio::sync::Notify>,
}

/// The `hub_id` of the Hub the test requests are checked against by default.
pub const HUB_A: &str = "0b1f9c1e-5d5a-4d57-8f0e-3b1a2c4d5e6f";

/// Another Hub's `hub_id`.
pub const HUB_B: &str = "7c2d4e6f-1a3b-4c5d-9e8f-0a1b2c3d4e5f";

impl MockHub {
    /// Answers at once: accepted with audit id 7.
    pub fn accepting() -> Self {
        Self {
            calls: Default::default(),
            entered: Default::default(),
            hold: None,
            answer: scada_server::HubAnswer::Accepted { audit_id: Some(7) },
            hub_id: Some(HUB_A.into()),
            status_fails: false,
            id_hold: None,
            id_entered: Default::default(),
        }
    }

    /// Answers accepted at once, but holds each `hub_id` read (just before
    /// the Hub request) until a permit of [`Self::release_id`].
    pub fn holding_before_the_request() -> Self {
        Self {
            id_hold: Some(std::sync::Arc::new(tokio::sync::Semaphore::new(0))),
            ..Self::accepting()
        }
    }

    /// Lets one held `hub_id` read answer.
    pub fn release_id(&self) {
        self.id_hold
            .as_ref()
            .expect("a hub holding before the request")
            .add_permits(1);
    }

    /// Answers accepted after each permit added to `hold`.
    pub fn holding() -> Self {
        Self {
            hold: Some(std::sync::Arc::new(tokio::sync::Semaphore::new(0))),
            ..Self::accepting()
        }
    }

    /// Answers `answer` after each permit added to `hold`.
    pub fn holding_answering(answer: scada_server::HubAnswer) -> Self {
        Self {
            answer,
            ..Self::holding()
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
            hub_id: self.hub_id.clone(),
            status_fails: self.status_fails,
            id_hold: self.id_hold.clone(),
            id_entered: self.id_entered.clone(),
        })
    }
}

impl scada_server::HubWriter for MockHub {
    fn hub_id(&self) -> scada_server::HubIdFuture {
        let answer = if self.status_fails {
            Err("transport".to_owned())
        } else {
            Ok(self.hub_id.clone())
        };
        self.id_entered.notify_one();
        let hold = self.id_hold.clone();
        Box::pin(async move {
            if let Some(hold) = hold {
                hold.acquire().await.expect("open").forget();
            }
            answer
        })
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

/// What a terminal's confirmation saw (§7.1 の 7 of the terminal
/// connection design): the server's start, the Hub and its generation.
/// `Copy`, so a spawned write takes its own.
#[derive(Debug, Clone, Copy)]
pub struct Seen {
    pub instance_id: scada_server::InstanceId,
    pub hub_id: &'static str,
    pub generation: u64,
}

impl Seen {
    /// A write request to `equipment` / `target` with this record id,
    /// confirmed on what this saw.
    pub fn request(&self, equipment: &str, target: &str, id: &str) -> scada_server::WriteRequest {
        scada_server::WriteRequest {
            project_id: "project-1".into(),
            project_digest: "sha256:0".into(),
            equipment_id: equipment.into(),
            target: target.into(),
            value: scada_server::WriteValue::Num(1.5),
            correlation_id: id.into(),
            user: "山田".into(),
            instance_id: self.instance_id,
            hub_id: self.hub_id.into(),
            hub_generation: self.generation,
        }
    }
}

/// Gives `core` a reader of the connected Hub `hub_id` (tags `T1`–`T3`)
/// and returns it with what a confirmation sees once the server read it.
pub async fn seen(
    core: &scada_server::ServerCore,
    hub_id: &'static str,
) -> (reader::MockReader, Seen) {
    let hub = reader::MockReader::answering(Ok(reader::hub_status(Some(hub_id), true)));
    core.set_hub_reader(Some(hub.reader()));
    let catalog = core.hub_catalog().await.expect("the Hub is read");
    let seen = Seen {
        instance_id: catalog.instance_id,
        hub_id,
        generation: catalog.hub_generation,
    };
    (hub, seen)
}

/// What a screen shows now of the stops of `automation_id`.
pub fn confirm_resume(
    core: &scada_server::ServerCore,
    automation_id: &str,
) -> scada_server::ResumeConfirmed {
    let applied = core.applied_automations().unwrap();
    let request = applied.as_ref().and_then(|applied| {
        let all = applied.automations.as_array().unwrap();
        let own = all.iter().find(|a| a["id"] == automation_id)?;
        own.get("handshake")?;
        Some(own["trigger"]["tag"].as_str().unwrap().to_owned())
    });
    let stopped = core.stopped_automations().unwrap().into_iter();
    scada_server::ResumeConfirmed {
        revision: applied.map_or(0, |applied| applied.revision),
        stops: stopped
            .filter(|stop| {
                stop.automation_id == automation_id
                    || (request.is_some() && stop.request_tag == request)
            })
            .map(|stop| scada_server::ConfirmedStop {
                automation_id: stop.automation_id,
                stopped_at_ms: stop.stopped_at_ms,
            })
            .collect(),
    }
}

/// Resumes `automation_id` as a screen that shows the present state does.
pub fn resume(
    core: &scada_server::ServerCore,
    automation_id: &str,
) -> Result<bool, scada_server::ServerError> {
    core.resume_automation(automation_id, &confirm_resume(core, automation_id))
}
