//! 段階 2 D2: a shared terminal finds servers on the LAN (design
//! `docs/design/runtime/scada-server-terminal-connection.md` §4.4).
//!
//! - `server_discover_start` (Editor only): starts browsing (again), for the
//!   registration form while it is open; answers the first snapshot and the
//!   new session (the browse's number).
//! - `server_discover_list(session)` (Editor only): the state and the
//!   candidates now. The form asks every second; a browse no one asks about
//!   stops by itself (`DISCOVERY_IDLE_STOP`).
//! - `server_discover_stop(session)` (Editor only): stops browsing (the form
//!   closed).
//!
//! Every call is bound to a session: `start` takes a new number before it
//! blocks (asking the OS for the networks, starting mDNS), and only the
//! newest session that was not stopped is published. A `start` that is
//! overtaken, or stopped while it runs, stops its own browse; a `stop` or
//! `list` of an old session never touches a newer one.
//!
//! The candidates only help fill the URL: the registration is still
//! decided by the URL, the fingerprint and the code the operator enters.
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use scada_server::{
    mdns_browse_starter, platform_network_kinds, BrowseStarter, Discovery, DiscoverySnapshot,
    DiscoveryState, NetworkKinds, DISCOVERY_IDLE_STOP, DISCOVERY_RECHECK,
};
use serde::Serialize;
use tauri::State;

use crate::app_mode::AppMode;

/// A snapshot and the session it belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionSnapshot {
    pub session: u64,
    #[serde(flatten)]
    pub snapshot: DiscoverySnapshot,
}

#[derive(Default)]
struct Current {
    /// The published browse and its session.
    browse: Option<(u64, Discovery)>,
    /// The newest session `stop` was asked for (a running `start` of it
    /// must not publish).
    stopped_upto: u64,
}

/// The one browse of this terminal, and how to start one.
#[derive(Clone)]
pub struct DiscoveryHost {
    current: Arc<Mutex<Current>>,
    /// The last session handed out.
    latest: Arc<AtomicU64>,
    kinds: Arc<dyn NetworkKinds>,
    starter: BrowseStarter,
    idle_stop: Duration,
    recheck: Duration,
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
            latest: Arc::default(),
            kinds,
            starter,
            idle_stop,
            recheck: DISCOVERY_RECHECK,
        }
    }

    /// Stops the last browse and starts a new session's (blocking: it asks
    /// the OS for the networks and starts mDNS).
    pub fn start(&self) -> SessionSnapshot {
        // The session is handed out and the last browse taken under one
        // lock: a start that got an older session can no longer take a
        // newer session's browse (#524 Codex). The taken browse ends
        // outside the lock (it joins a thread).
        let (session, old) = {
            let mut current = self.lock();
            let session = self.latest.fetch_add(1, Ordering::SeqCst) + 1;
            (session, current.browse.take())
        };
        drop(old);
        let discovery = Discovery::start(
            self.kinds.clone(),
            &self.starter,
            self.idle_stop,
            self.recheck,
        );
        let snapshot = discovery.snapshot();
        let stale = {
            let mut current = self.lock();
            let newest = self.latest.load(Ordering::SeqCst) == session;
            if newest && current.stopped_upto < session {
                let replaced = current.browse.replace((session, discovery));
                drop(current);
                drop(replaced);
                None
            } else {
                Some(discovery)
            }
        };
        // Overtaken or stopped while it started: nothing of it is left.
        if let Some(stale) = stale {
            stale.stop();
        }
        SessionSnapshot { session, snapshot }
    }

    /// The state and the candidates of `session` now; `stopped` when it is
    /// not the running one.
    pub fn list(&self, session: u64) -> SessionSnapshot {
        let snapshot = match &self.lock().browse {
            Some((id, discovery)) if *id == session => discovery.snapshot(),
            _ => stopped(),
        };
        SessionSnapshot { session, snapshot }
    }

    /// Stops `session`'s browse (blocking until its thread ends). A newer
    /// session is left alone.
    pub fn stop(&self, session: u64) {
        let last = {
            let mut current = self.lock();
            current.stopped_upto = current.stopped_upto.max(session);
            match current.browse {
                Some((id, _)) if id == session => current.browse.take(),
                _ => None,
            }
        };
        if let Some((_, discovery)) = last {
            discovery.stop();
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Current> {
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
    let host = host.clone();
    tauri::async_runtime::spawn_blocking(move || f(&host))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn server_discover_start(
    mode: State<'_, AppMode>,
    discovery: State<'_, DiscoveryHost>,
) -> Result<SessionSnapshot, String> {
    mode.require_editor()?;
    blocking(&discovery, DiscoveryHost::start).await
}

#[tauri::command]
pub fn server_discover_list(
    mode: State<'_, AppMode>,
    discovery: State<'_, DiscoveryHost>,
    session: u64,
) -> Result<SessionSnapshot, String> {
    mode.require_editor()?;
    Ok(discovery.list(session))
}

#[tauri::command]
pub async fn server_discover_stop(
    mode: State<'_, AppMode>,
    discovery: State<'_, DiscoveryHost>,
    session: u64,
) -> Result<(), String> {
    mode.require_editor()?;
    blocking(&discovery, move |host| host.stop(session)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use scada_server::{BrowseEvent, BrowseHandle, FoundService, NetInterface, NetworkCategory};
    use std::sync::atomic::AtomicBool;
    use std::sync::mpsc;

    #[derive(Debug)]
    struct Kinds(NetworkCategory);

    fn lan(category: NetworkCategory) -> Vec<NetInterface> {
        vec![NetInterface {
            index: 3,
            name: "LAN".into(),
            category,
            loopback: false,
            virtual_adapter: false,
            addrs: vec!["198.51.100.20".parse().unwrap()],
            prefix_lens: vec![24],
        }]
    }

    impl NetworkKinds for Kinds {
        fn interfaces(&self) -> Result<Vec<NetInterface>, String> {
            Ok(lan(self.0))
        }
    }

    /// Kinds whose answer waits for the test while a `start` runs: the OS
    /// call that blocks.
    struct Gated {
        entered: Mutex<mpsc::Sender<()>>,
        release: Mutex<mpsc::Receiver<()>>,
        gate_next: AtomicBool,
    }

    impl std::fmt::Debug for Gated {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("Gated")
        }
    }

    impl NetworkKinds for Gated {
        fn interfaces(&self) -> Result<Vec<NetInterface>, String> {
            // Only the first call waits (the checks of a browse do not).
            if self.gate_next.swap(false, Ordering::SeqCst) {
                self.entered.lock().unwrap().send(()).unwrap();
                self.release.lock().unwrap().recv().unwrap();
            }
            Ok(lan(NetworkCategory::Private))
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

    /// A browse that counts how many run now.
    fn counting(running: Arc<std::sync::atomic::AtomicI64>) -> BrowseStarter {
        Arc::new(move |_: &[NetInterface]| {
            let (tx, events) = mpsc::channel::<BrowseEvent>();
            running.fetch_add(1, Ordering::SeqCst);
            let running = running.clone();
            Ok(BrowseHandle {
                events,
                stop: Box::new(move || {
                    running.fetch_sub(1, Ordering::SeqCst);
                    drop(tx);
                }),
            })
        })
    }

    fn gated_host(starter: BrowseStarter) -> (DiscoveryHost, mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (entered_tx, entered) = mpsc::channel();
        let (release_tx, release) = mpsc::channel();
        let kinds = Gated {
            entered: Mutex::new(entered_tx),
            release: Mutex::new(release),
            gate_next: AtomicBool::new(false),
        };
        let kinds = Arc::new(kinds);
        let host = DiscoveryHost::with(kinds.clone(), starter, DISCOVERY_IDLE_STOP);
        kinds.gate_next.store(true, Ordering::SeqCst);
        (host, entered, release_tx)
    }

    #[test]
    fn the_form_sees_a_found_server_until_it_stops_browsing() {
        let host = DiscoveryHost::with(
            Arc::new(Kinds(NetworkCategory::Private)),
            one_server(),
            DISCOVERY_IDLE_STOP,
        );
        assert_eq!(host.list(1).snapshot.state, DiscoveryState::Stopped);
        let first = host.start();
        assert_eq!(first.snapshot.state, DiscoveryState::Browsing);
        let session = first.session;
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while host.list(session).snapshot.candidates.is_empty() {
            assert!(std::time::Instant::now() < until, "no candidate");
            std::thread::sleep(Duration::from_millis(20));
        }
        let json = serde_json::to_value(host.list(session)).unwrap();
        assert_eq!(json["session"], session);
        assert_eq!(json["state"], "browsing");
        assert_eq!(json["candidates"][0]["serviceId"], "id-1");
        assert_eq!(json["candidates"][0]["url"], "https://198.51.100.9:8740");
        assert_eq!(json["candidates"][0]["addresses"][1], "192.0.2.7");
        host.stop(session);
        assert_eq!(host.list(session).snapshot.state, DiscoveryState::Stopped);
        assert!(host.list(session).snapshot.candidates.is_empty());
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

    #[test]
    fn a_stop_that_comes_while_start_runs_leaves_no_browse() {
        let running = Arc::new(std::sync::atomic::AtomicI64::new(0));
        let (host, entered, release) = gated_host(counting(running.clone()));
        let starting = {
            let host = host.clone();
            std::thread::spawn(move || host.start())
        };
        entered.recv_timeout(Duration::from_secs(5)).unwrap();
        // The window closed: its stop of the session being started.
        host.stop(1);
        release.send(()).unwrap();
        let answered = starting.join().unwrap();
        assert_eq!(answered.session, 1);
        assert_eq!(running.load(Ordering::SeqCst), 0, "a browse was left");
        assert_eq!(host.list(1).snapshot.state, DiscoveryState::Stopped);
    }

    #[test]
    fn an_old_sessions_stop_and_list_leave_the_new_session_alone() {
        let running = Arc::new(std::sync::atomic::AtomicI64::new(0));
        let (host, entered, release) = gated_host(counting(running.clone()));
        let old = {
            let host = host.clone();
            std::thread::spawn(move || host.start())
        };
        entered.recv_timeout(Duration::from_secs(5)).unwrap();
        // The window opened again while the first start still runs.
        let new = host.start();
        assert_eq!(new.session, 2);
        assert_eq!(new.snapshot.state, DiscoveryState::Browsing);
        release.send(()).unwrap();
        assert_eq!(old.join().unwrap().session, 1);
        // The overtaken start stopped its own browse; the new one runs.
        assert_eq!(running.load(Ordering::SeqCst), 1);
        // The old session's stop does not stop the new one, and its list
        // does not return the new one's candidates.
        host.stop(1);
        assert_eq!(running.load(Ordering::SeqCst), 1);
        assert_eq!(host.list(1).snapshot.state, DiscoveryState::Stopped);
        assert_eq!(host.list(2).snapshot.state, DiscoveryState::Browsing);
        host.stop(2);
        assert_eq!(running.load(Ordering::SeqCst), 0);
    }
}
