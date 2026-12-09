//! 段階 2 D2: a shared terminal finds servers on the LAN (design
//! `docs/design/runtime/scada-server-terminal-connection.md` §4.4).
//!
//! - `server_discover_start` (Editor only): starts browsing (again), for the
//!   registration form while it is open; answers the first snapshot.
//! - `server_discover_list` (Editor only): the state and the candidates now.
//!   The form asks every second; a browse no one asks about stops by itself
//!   (`DISCOVERY_IDLE_STOP`).
//! - `server_discover_stop` (Editor only): stops browsing (the form closed).
//!
//! The candidates only help fill the URL: the registration is still
//! decided by the URL, the fingerprint and the code the operator enters.
use std::sync::{Arc, Mutex};
use std::time::Duration;

use scada_server::{
    mdns_browse_starter, platform_network_kinds, BrowseStarter, Discovery, DiscoverySnapshot,
    DiscoveryState, NetworkKinds, DISCOVERY_IDLE_STOP,
};
use tauri::State;

use crate::app_mode::AppMode;

/// The one browse of this terminal, and how to start one.
pub struct DiscoveryHost {
    current: Arc<Mutex<Option<Discovery>>>,
    kinds: Arc<dyn NetworkKinds>,
    starter: BrowseStarter,
    idle_stop: Duration,
}

impl DiscoveryHost {
    /// The OS's network kinds and mDNS.
    pub fn platform() -> Self {
        Self::with(
            platform_network_kinds(),
            mdns_browse_starter(),
            DISCOVERY_IDLE_STOP,
        )
    }

    pub fn with(kinds: Arc<dyn NetworkKinds>, starter: BrowseStarter, idle_stop: Duration) -> Self {
        Self {
            current: Arc::default(),
            kinds,
            starter,
            idle_stop,
        }
    }

    /// Stops the last browse and starts a new one (blocking: it asks the OS
    /// for the networks and starts mDNS).
    pub fn start(&self) -> DiscoverySnapshot {
        self.stop();
        let discovery = Discovery::start(self.kinds.as_ref(), &self.starter, self.idle_stop);
        let snapshot = discovery.snapshot();
        *self.lock() = Some(discovery);
        snapshot
    }

    /// The state and the candidates now; `stopped` when none runs.
    pub fn list(&self) -> DiscoverySnapshot {
        self.lock()
            .as_ref()
            .map(Discovery::snapshot)
            .unwrap_or_else(stopped)
    }

    /// Stops the browse (blocking until its thread ends).
    pub fn stop(&self) {
        let last = self.lock().take();
        if let Some(discovery) = last {
            discovery.stop();
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Discovery>> {
        self.current.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn stopped() -> DiscoverySnapshot {
    DiscoverySnapshot {
        state: DiscoveryState::Stopped,
        interfaces: None,
        message: None,
        candidates: Vec::new(),
    }
}

/// Runs `f` on the host off the async runtime's threads (it blocks).
async fn blocking<T: Send + 'static>(
    host: &DiscoveryHost,
    f: impl FnOnce(&DiscoveryHost) -> T + Send + 'static,
) -> Result<T, String> {
    let host = DiscoveryHost {
        current: host.current.clone(),
        kinds: host.kinds.clone(),
        starter: host.starter.clone(),
        idle_stop: host.idle_stop,
    };
    tauri::async_runtime::spawn_blocking(move || f(&host))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn server_discover_start(
    mode: State<'_, AppMode>,
    discovery: State<'_, DiscoveryHost>,
) -> Result<DiscoverySnapshot, String> {
    mode.require_editor()?;
    blocking(&discovery, DiscoveryHost::start).await
}

#[tauri::command]
pub fn server_discover_list(
    mode: State<'_, AppMode>,
    discovery: State<'_, DiscoveryHost>,
) -> Result<DiscoverySnapshot, String> {
    mode.require_editor()?;
    Ok(discovery.list())
}

#[tauri::command]
pub async fn server_discover_stop(
    mode: State<'_, AppMode>,
    discovery: State<'_, DiscoveryHost>,
) -> Result<(), String> {
    mode.require_editor()?;
    blocking(&discovery, DiscoveryHost::stop).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use scada_server::{BrowseEvent, BrowseHandle, FoundService, NetInterface, NetworkCategory};
    use std::sync::mpsc;

    #[derive(Debug)]
    struct Kinds(NetworkCategory);

    impl NetworkKinds for Kinds {
        fn interfaces(&self) -> Result<Vec<NetInterface>, String> {
            Ok(vec![NetInterface {
                index: 3,
                name: "LAN".into(),
                category: self.0,
                loopback: false,
                virtual_adapter: false,
                addrs: vec!["198.51.100.20".parse().unwrap()],
                prefix_lens: vec![24],
            }])
        }
    }

    /// A browse that answers one server at once.
    fn one_server() -> BrowseStarter {
        Arc::new(|_: &[NetInterface]| {
            let (tx, events) = mpsc::channel();
            tx.send(BrowseEvent::Resolved(FoundService {
                fullname: "scada-server-1._scada-server._tcp.local.".into(),
                host: "scada-1.local.".into(),
                port: 8740,
                addrs: vec![
                    "192.0.2.7".parse().unwrap(),
                    "198.51.100.9".parse().unwrap(),
                ],
                txt: vec![
                    ("serviceId".into(), "id-1".into()),
                    ("name".into(), "SRV".into()),
                    ("proto".into(), "1".into()),
                ],
            }))
            .unwrap();
            Ok(BrowseHandle {
                events,
                stop: Box::new(move || drop(tx)),
            })
        })
    }

    #[test]
    fn the_form_sees_a_found_server_until_it_stops_browsing() {
        let host = DiscoveryHost::with(
            Arc::new(Kinds(NetworkCategory::Private)),
            one_server(),
            DISCOVERY_IDLE_STOP,
        );
        assert_eq!(host.list().state, DiscoveryState::Stopped);
        assert_eq!(host.start().state, DiscoveryState::Browsing);
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while host.list().candidates.is_empty() {
            assert!(std::time::Instant::now() < until, "no candidate");
            std::thread::sleep(Duration::from_millis(20));
        }
        let json = serde_json::to_value(host.list()).unwrap();
        assert_eq!(json["state"], "browsing");
        assert_eq!(json["candidates"][0]["serviceId"], "id-1");
        assert_eq!(json["candidates"][0]["url"], "https://198.51.100.9:8740");
        assert_eq!(json["candidates"][0]["addresses"][1], "192.0.2.7");
        host.stop();
        assert_eq!(host.list().state, DiscoveryState::Stopped);
        assert!(host.list().candidates.is_empty());
    }

    #[test]
    fn a_terminal_on_a_public_network_does_not_browse() {
        let host = DiscoveryHost::with(
            Arc::new(Kinds(NetworkCategory::Public)),
            Arc::new(|_: &[NetInterface]| panic!("browsed on a Public network")),
            DISCOVERY_IDLE_STOP,
        );
        let json = serde_json::to_value(host.start()).unwrap();
        assert_eq!(json["state"], "public_only");
        assert_eq!(json["candidates"], serde_json::json!([]));
    }
}
