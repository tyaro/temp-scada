//! Finding servers on the LAN over mDNS／DNS-SD (段階 2 D2, design
//! `docs/design/runtime/scada-server-terminal-connection.md` §4.4).
//!
//! A shared terminal browses [`SERVICE_TYPE`] only while its registration
//! form asks ([`Discovery`]), never all the time, and stops when the form
//! closes or stops asking ([`DISCOVERY_IDLE_STOP`]). It browses on the same
//! interfaces a server advertises on ([`select_browse_interfaces`]): with
//! Public networks only, it does not browse, as no server advertises there.
//!
//! What it finds is a candidate only ([`Candidate`]): the address helps
//! fill the URL, and the registration is still decided by the URL, the
//! certificate's fingerprint and the enrollment code the operator enters
//! (S9b §5.1). Nothing found here is trusted: the TXT is shown as it came,
//! an unknown `proto` is marked unsupported, and one `serviceId` seen as
//! several instances or hosts is marked as a duplicate (a copied VM, §5.3).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::advertise::{
    is_link_local, select_browse_interfaces, NetInterface, NetworkKinds, Selection,
    ADVERTISE_PROTOCOL, SERVICE_TYPE,
};

/// A browse no one asked about for this long stops by itself (the form was
/// closed without saying so). The form asks every second or so.
pub const DISCOVERY_IDLE_STOP: Duration = Duration::from_secs(30);
/// How often the browsing thread looks at the stop flag and the idle time.
const EVENT_POLL: Duration = Duration::from_millis(200);

/// One resolved instance, as the mDNS answer said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundService {
    /// The instance's full name (`<instance>._scada-server._tcp.local.`).
    pub fullname: String,
    /// The mDNS host name in the SRV.
    pub host: String,
    pub port: u16,
    pub addrs: Vec<IpAddr>,
    pub txt: Vec<(String, String)>,
}

/// What a browse hears.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowseEvent {
    /// An instance was resolved, or resolved again (it replaces the last).
    Resolved(FoundService),
    /// The instance of this full name withdrew (a goodbye) or expired.
    Removed(String),
}

/// A running browse: its events, and how to stop it.
pub struct BrowseHandle {
    pub events: mpsc::Receiver<BrowseEvent>,
    pub stop: Box<dyn FnOnce() + Send>,
}

impl fmt::Debug for BrowseHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BrowseHandle").finish_non_exhaustive()
    }
}

/// Starts a browse on exactly the given interfaces. [`mdns_browse_starter`]
/// is the real one; tests use a fake.
pub type BrowseStarter = Arc<dyn Fn(&[NetInterface]) -> Result<BrowseHandle, String> + Send + Sync>;

/// The browse through `mdns-sd`, on the given interfaces only.
pub fn mdns_browse_starter() -> BrowseStarter {
    Arc::new(mdns_browse)
}

fn mdns_browse(interfaces: &[NetInterface]) -> Result<BrowseHandle, String> {
    use mdns_sd::{IfKind, ServiceDaemon, ServiceEvent};
    let daemon = ServiceDaemon::new().map_err(|e| format!("cannot start mDNS: {e}"))?;
    let started = (|| {
        daemon
            .disable_interface(IfKind::All)
            .map_err(|e| e.to_string())?;
        let kinds: Vec<IfKind> = interfaces
            .iter()
            .flat_map(|i| [IfKind::IndexV4(i.index), IfKind::IndexV6(i.index)])
            .collect();
        daemon.enable_interface(kinds).map_err(|e| e.to_string())?;
        daemon.browse(SERVICE_TYPE).map_err(|e| e.to_string())
    })();
    let receiver = match started {
        Ok(receiver) => receiver,
        Err(e) => {
            let _ = daemon.shutdown();
            return Err(format!("cannot browse over mDNS: {e}"));
        }
    };
    let (tx, events) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("scada-mdns-browse".into())
        .spawn(move || {
            // Ends when the daemon shuts down (the receiver disconnects) or
            // the browse is dropped.
            while let Ok(event) = receiver.recv() {
                let event = match event {
                    ServiceEvent::ServiceResolved(r) => BrowseEvent::Resolved(FoundService {
                        fullname: r.get_fullname().to_owned(),
                        host: r.get_hostname().to_owned(),
                        port: r.get_port(),
                        addrs: r.get_addresses().iter().map(|a| a.to_ip_addr()).collect(),
                        txt: r
                            .get_properties()
                            .iter()
                            .map(|p| (p.key().to_owned(), p.val_str().to_owned()))
                            .collect(),
                    }),
                    ServiceEvent::ServiceRemoved(_, fullname) => BrowseEvent::Removed(fullname),
                    _ => continue,
                };
                if tx.send(event).is_err() {
                    break;
                }
            }
        });
    if let Err(e) = spawned {
        let _ = daemon.shutdown();
        return Err(format!("cannot start the browse thread: {e}"));
    }
    Ok(BrowseHandle {
        events,
        stop: Box::new(move || {
            let _ = daemon.stop_browse(SERVICE_TYPE);
            let _ = daemon.shutdown();
        }),
    })
}

/// A server found on the LAN, for the registration form. A candidate only:
/// choosing it fills the URL, never the fingerprint or the code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    /// The instance's full name.
    pub instance: String,
    /// The TXT's `name`, `serviceId`, `version` and `proto`, as they came.
    pub name: Option<String>,
    pub service_id: Option<String>,
    pub version: Option<String>,
    pub proto: Option<String>,
    /// `proto` is the one this version speaks ([`ADVERTISE_PROTOCOL`]) and
    /// there is a `serviceId`. Unsupported candidates are still listed.
    pub supported: bool,
    pub port: u16,
    /// The addresses, best first ([`rank_addresses`]).
    pub addresses: Vec<IpAddr>,
    /// `https://<the best address>:<port>`; none when no address can be put
    /// in a URL (an IPv6 link-local address needs the zone).
    pub url: Option<String>,
    /// The same `serviceId` is seen as another instance or host at the same
    /// time (a copied VM, §5.3): the form tells the operator to beware.
    pub duplicate: bool,
}

fn in_subnet(addr: IpAddr, net: IpAddr, len: u8) -> bool {
    match (addr, net) {
        (IpAddr::V4(a), IpAddr::V4(n)) if len <= 32 => {
            let mask = if len == 0 { 0 } else { u32::MAX << (32 - len) };
            u32::from(a) & mask == u32::from(n) & mask
        }
        (IpAddr::V6(a), IpAddr::V6(n)) if len <= 128 => {
            let mask = if len == 0 {
                0
            } else {
                u128::MAX << (128 - len)
            };
            u128::from(a) & mask == u128::from(n) & mask
        }
        _ => false,
    }
}

/// `addr` is on the subnet of one of the terminal's interfaces (not by a
/// link-local address: every interface shares those).
fn on_local_subnet(addr: IpAddr, local: &[NetInterface]) -> bool {
    !is_link_local(&addr)
        && local.iter().any(|i| {
            i.addrs
                .iter()
                .zip(&i.prefix_lens)
                .any(|(net, len)| !is_link_local(net) && in_subnet(addr, *net, *len))
        })
}

/// Orders a candidate's addresses for this terminal (D0's note: the OS's
/// answer differs by interface, so choose one the terminal reaches): an
/// address on the subnet of one of `local` (the interfaces browsed on, of
/// Private and Domain networks) first, then IPv4 before IPv6, link-local
/// last. Loopback, unspecified and multicast addresses are dropped (another
/// computer's are of no use), and so are repeats.
pub fn rank_addresses(addrs: &[IpAddr], local: &[NetInterface]) -> Vec<IpAddr> {
    let mut out: Vec<IpAddr> = addrs
        .iter()
        .copied()
        .filter(|a| !a.is_loopback() && !a.is_unspecified() && !a.is_multicast())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    out.sort_by_key(|a| {
        (
            is_link_local(a),
            !on_local_subnet(*a, local),
            !a.is_ipv4(),
            *a,
        )
    });
    out
}

/// The URL of the form the operator types (`https://<address>:<port>`),
/// from the first address that can go in one.
fn url_for(ranked: &[IpAddr], port: u16) -> Option<String> {
    ranked.iter().find_map(|a| match a {
        IpAddr::V4(v4) => Some(format!("https://{v4}:{port}")),
        IpAddr::V6(v6) if !is_link_local(a) => Some(format!("https://[{v6}]:{port}")),
        IpAddr::V6(_) => None,
    })
}

fn txt_value(txt: &[(String, String)], key: &str) -> Option<String> {
    // DNS-SD keys are case-insensitive.
    txt.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.clone())
}

/// The candidates of what was found, by name then instance.
pub fn build_candidates<'a>(
    found: impl IntoIterator<Item = &'a FoundService>,
    local: &[NetInterface],
) -> Vec<Candidate> {
    let found: Vec<&FoundService> = found.into_iter().collect();
    // serviceId -> (instances, hosts) seen.
    let mut seen: HashMap<String, (HashSet<&str>, HashSet<String>)> = HashMap::new();
    for f in &found {
        if let Some(id) = txt_value(&f.txt, "serviceId") {
            let entry = seen.entry(id.to_ascii_lowercase()).or_default();
            entry.0.insert(&f.fullname);
            entry.1.insert(f.host.to_ascii_lowercase());
        }
    }
    let mut out: Vec<Candidate> = found
        .iter()
        .map(|f| {
            let service_id = txt_value(&f.txt, "serviceId");
            let proto = txt_value(&f.txt, "proto");
            let addresses = rank_addresses(&f.addrs, local);
            let duplicate = service_id
                .as_ref()
                .and_then(|id| seen.get(&id.to_ascii_lowercase()))
                .is_some_and(|(instances, hosts)| instances.len() > 1 || hosts.len() > 1);
            Candidate {
                instance: f.fullname.clone(),
                name: txt_value(&f.txt, "name"),
                supported: service_id.is_some() && proto.as_deref() == Some(ADVERTISE_PROTOCOL),
                service_id,
                version: txt_value(&f.txt, "version"),
                proto,
                port: f.port,
                url: url_for(&addresses, f.port),
                addresses,
                duplicate,
            }
        })
        .collect();
    out.sort_by(|a, b| (&a.name, &a.instance).cmp(&(&b.name, &b.instance)));
    out
}

/// Where a browse stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryState {
    /// Browsing on Private and Domain interfaces.
    Browsing,
    /// This terminal is on Public networks only: no browse (enter the URL).
    PublicOnly,
    /// The kinds of the networks are unknown: no browse.
    UnknownNetwork,
    /// mDNS could not start, or stopped.
    Failed,
    /// Stopped (asked, or no one asked for [`DISCOVERY_IDLE_STOP`]).
    Stopped,
}

/// What the form shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoverySnapshot {
    pub state: DiscoveryState,
    /// The interfaces browsed on, while browsing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interfaces: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub candidates: Vec<Candidate>,
}

#[derive(Debug)]
struct Shared {
    state: DiscoveryState,
    interfaces: Option<usize>,
    message: Option<String>,
    found: BTreeMap<String, FoundService>,
    local: Vec<NetInterface>,
    touched: Instant,
}

/// One browse, from the form's start to its stop. Dropping it stops it.
#[derive(Debug)]
pub struct Discovery {
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Discovery {
    /// Chooses the interfaces from `kinds` and browses on them through
    /// `starter`; with none to browse on, says why and starts nothing.
    /// Stops by itself when [`Self::snapshot`] is not asked for `idle_stop`.
    pub fn start(kinds: &dyn NetworkKinds, starter: &BrowseStarter, idle_stop: Duration) -> Self {
        let mut shared = Shared {
            state: DiscoveryState::UnknownNetwork,
            interfaces: None,
            message: None,
            found: BTreeMap::new(),
            local: Vec::new(),
            touched: Instant::now(),
        };
        let stop = Arc::new(AtomicBool::new(false));
        let selection = kinds
            .interfaces()
            .map(|list| select_browse_interfaces(&list));
        let handle = match selection {
            Err(e) => {
                shared.message = Some(e);
                None
            }
            Ok(Selection::Unknown) => None,
            Ok(Selection::PublicOnly) => {
                shared.state = DiscoveryState::PublicOnly;
                None
            }
            Ok(Selection::Advertise(chosen)) => match starter(&chosen) {
                Ok(handle) => {
                    shared.state = DiscoveryState::Browsing;
                    shared.interfaces = Some(chosen.len());
                    shared.local = chosen;
                    Some(handle)
                }
                Err(e) => {
                    shared.state = DiscoveryState::Failed;
                    shared.message = Some(e);
                    None
                }
            },
        };
        let shared = Arc::new(Mutex::new(shared));
        let thread = handle.map(|handle| {
            let shared = shared.clone();
            let stop = stop.clone();
            std::thread::spawn(move || browse_loop(handle, &shared, &stop, idle_stop))
        });
        Self {
            shared,
            stop,
            thread,
        }
    }

    /// The state and the candidates now; also tells the browse someone is
    /// still asking.
    pub fn snapshot(&self) -> DiscoverySnapshot {
        let mut shared = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        shared.touched = Instant::now();
        DiscoverySnapshot {
            state: shared.state,
            interfaces: shared.interfaces,
            message: shared.message.clone(),
            candidates: build_candidates(shared.found.values(), &shared.local),
        }
    }

    /// Stops the browse and waits for it.
    pub fn stop(mut self) {
        self.halt();
    }

    fn halt(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        self.halt();
    }
}

fn browse_loop(
    handle: BrowseHandle,
    shared: &Mutex<Shared>,
    stop: &AtomicBool,
    idle_stop: Duration,
) {
    let lock = || shared.lock().unwrap_or_else(|e| e.into_inner());
    let (end, message) = loop {
        if stop.load(Ordering::SeqCst) {
            break (DiscoveryState::Stopped, None);
        }
        match handle.events.recv_timeout(EVENT_POLL) {
            Ok(BrowseEvent::Resolved(found)) => {
                lock().found.insert(found.fullname.clone(), found);
            }
            Ok(BrowseEvent::Removed(fullname)) => {
                lock().found.remove(&fullname);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                break (DiscoveryState::Failed, Some("mDNS stopped".to_owned()));
            }
        }
        if lock().touched.elapsed() >= idle_stop {
            break (DiscoveryState::Stopped, None);
        }
    };
    (handle.stop)();
    let mut shared = lock();
    shared.state = end;
    shared.interfaces = None;
    shared.message = message;
    shared.found.clear();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::advertise::NetworkCategory;
    use std::sync::atomic::AtomicUsize;

    fn iface(index: u32, category: NetworkCategory, addr: &str, len: u8) -> NetInterface {
        NetInterface {
            index,
            name: format!("if{index}"),
            category,
            loopback: false,
            virtual_adapter: false,
            addrs: vec![addr.parse().unwrap()],
            prefix_lens: vec![len],
        }
    }

    fn ips(list: &[&str]) -> Vec<IpAddr> {
        list.iter().map(|a| a.parse().unwrap()).collect()
    }

    fn found(
        fullname: &str,
        host: &str,
        id: &str,
        proto: Option<&str>,
        addrs: &[&str],
    ) -> FoundService {
        let mut txt = vec![
            ("serviceId".to_owned(), id.to_owned()),
            ("name".to_owned(), "SRV".to_owned()),
            ("version".to_owned(), "0.1.0".to_owned()),
        ];
        if let Some(p) = proto {
            txt.push(("proto".to_owned(), p.to_owned()));
        }
        FoundService {
            fullname: fullname.into(),
            host: host.into(),
            port: 8740,
            addrs: ips(addrs),
            txt,
        }
    }

    #[test]
    fn an_address_on_the_terminals_subnet_comes_first_then_ipv4_and_link_local_last() {
        let local = [iface(3, NetworkCategory::Private, "198.51.100.20", 24)];
        let ranked = rank_addresses(
            &ips(&[
                "fe80::1",
                "169.254.10.1",
                "2001:db8::5",
                "192.0.2.7",
                "198.51.100.9",
                "127.0.0.1",
                "::1",
                "198.51.100.9",
            ]),
            &local,
        );
        assert_eq!(
            ranked,
            ips(&[
                "198.51.100.9",
                "192.0.2.7",
                "2001:db8::5",
                "169.254.10.1",
                "fe80::1"
            ])
        );
    }

    #[test]
    fn an_ipv6_address_on_the_subnet_comes_before_an_ipv4_address_off_it() {
        let local = [iface(3, NetworkCategory::Private, "2001:db8:1::20", 64)];
        let ranked = rank_addresses(&ips(&["192.0.2.7", "2001:db8:1::9"]), &local);
        assert_eq!(ranked, ips(&["2001:db8:1::9", "192.0.2.7"]));
    }

    #[test]
    fn without_a_known_prefix_no_address_matches_a_subnet() {
        let mut lan = iface(3, NetworkCategory::Private, "198.51.100.20", 24);
        lan.prefix_lens.clear();
        let ranked = rank_addresses(&ips(&["2001:db8::5", "198.51.100.9", "192.0.2.7"]), &[lan]);
        assert_eq!(ranked, ips(&["192.0.2.7", "198.51.100.9", "2001:db8::5"]));
    }

    #[test]
    fn the_url_takes_the_best_address_and_skips_an_ipv6_link_local_one() {
        let local = [iface(3, NetworkCategory::Private, "203.0.113.4", 24)];
        let one = found(
            "a._scada-server._tcp.local.",
            "scada-a.local.",
            "id-a",
            Some("1"),
            &["192.0.2.7", "203.0.113.9"],
        );
        let six = found(
            "b._scada-server._tcp.local.",
            "scada-b.local.",
            "id-b",
            Some("1"),
            &["fe80::1", "2001:db8::5"],
        );
        let only_link_local = found(
            "c._scada-server._tcp.local.",
            "scada-c.local.",
            "id-c",
            Some("1"),
            &["fe80::1"],
        );
        let candidates = build_candidates([&one, &six, &only_link_local], &local);
        let urls: Vec<Option<&str>> = candidates.iter().map(|c| c.url.as_deref()).collect();
        assert_eq!(
            urls,
            [
                Some("https://203.0.113.9:8740"),
                Some("https://[2001:db8::5]:8740"),
                None
            ]
        );
    }

    #[test]
    fn an_unknown_or_missing_proto_is_listed_but_unsupported() {
        let ok = found(
            "a._scada-server._tcp.local.",
            "scada-a.local.",
            "id-a",
            Some("1"),
            &["192.0.2.7"],
        );
        let newer = found(
            "b._scada-server._tcp.local.",
            "scada-b.local.",
            "id-b",
            Some("2"),
            &["192.0.2.8"],
        );
        let none = found(
            "c._scada-server._tcp.local.",
            "scada-c.local.",
            "id-c",
            None,
            &["192.0.2.9"],
        );
        let candidates = build_candidates([&ok, &newer, &none], &[]);
        let marks: Vec<(Option<&str>, bool)> = candidates
            .iter()
            .map(|c| (c.proto.as_deref(), c.supported))
            .collect();
        assert_eq!(
            marks,
            [(Some("1"), true), (Some("2"), false), (None, false)]
        );
        assert_eq!(candidates[0].service_id.as_deref(), Some("id-a"));
        assert_eq!(candidates[0].name.as_deref(), Some("SRV"));
        assert_eq!(candidates[0].version.as_deref(), Some("0.1.0"));
    }

    #[test]
    fn the_txt_keys_are_read_without_regard_to_case() {
        let mut f = found(
            "a._scada-server._tcp.local.",
            "scada-a.local.",
            "id-a",
            None,
            &["192.0.2.7"],
        );
        f.txt = vec![
            ("SERVICEID".into(), "id-a".into()),
            ("Proto".into(), "1".into()),
        ];
        let c = &build_candidates([&f], &[])[0];
        assert_eq!(c.service_id.as_deref(), Some("id-a"));
        assert!(c.supported);
    }

    #[test]
    fn one_service_id_seen_as_two_instances_or_hosts_is_a_duplicate() {
        let a = found(
            "a._scada-server._tcp.local.",
            "scada-a.local.",
            "id-1",
            Some("1"),
            &["192.0.2.7"],
        );
        let copy = found(
            "b._scada-server._tcp.local.",
            "scada-b.local.",
            "ID-1",
            Some("1"),
            &["192.0.2.8"],
        );
        let other = found(
            "c._scada-server._tcp.local.",
            "scada-c.local.",
            "id-2",
            Some("1"),
            &["192.0.2.9"],
        );
        let marks: Vec<bool> = build_candidates([&a, &copy, &other], &[])
            .iter()
            .map(|c| c.duplicate)
            .collect();
        assert_eq!(marks, [true, true, false]);
        // One instance seen alone is no duplicate.
        assert!(!build_candidates([&a], &[])[0].duplicate);
    }

    #[derive(Debug)]
    struct Kinds(Result<Vec<NetInterface>, String>);

    impl NetworkKinds for Kinds {
        fn interfaces(&self) -> Result<Vec<NetInterface>, String> {
            self.0.clone()
        }
    }

    /// A starter that records its calls and the stop, and hands the test the
    /// sending end.
    fn fake_starter(
        calls: Arc<AtomicUsize>,
        stopped: Arc<AtomicBool>,
        sender: Arc<Mutex<Option<mpsc::Sender<BrowseEvent>>>>,
    ) -> BrowseStarter {
        Arc::new(move |_interfaces: &[NetInterface]| {
            calls.fetch_add(1, Ordering::SeqCst);
            let (tx, events) = mpsc::channel();
            *sender.lock().unwrap() = Some(tx);
            let stopped = stopped.clone();
            Ok(BrowseHandle {
                events,
                stop: Box::new(move || stopped.store(true, Ordering::SeqCst)),
            })
        })
    }

    fn wait_for(mut done: impl FnMut() -> bool) {
        let until = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < until, "timed out");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_terminal_on_public_networks_only_does_not_browse() {
        let calls = Arc::new(AtomicUsize::new(0));
        let starter = fake_starter(calls.clone(), Arc::default(), Arc::default());
        let kinds = Kinds(Ok(vec![
            iface(3, NetworkCategory::Public, "192.0.2.4", 24),
            iface(4, NetworkCategory::Public, "2001:db8::4", 64),
        ]));
        let discovery = Discovery::start(&kinds, &starter, DISCOVERY_IDLE_STOP);
        let snapshot = discovery.snapshot();
        assert_eq!(snapshot.state, DiscoveryState::PublicOnly);
        assert!(snapshot.candidates.is_empty());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn unknown_kinds_do_not_browse() {
        let calls = Arc::new(AtomicUsize::new(0));
        let starter = fake_starter(calls.clone(), Arc::default(), Arc::default());
        let unreadable = Discovery::start(&Kinds(Err("no".into())), &starter, DISCOVERY_IDLE_STOP);
        assert_eq!(unreadable.snapshot().state, DiscoveryState::UnknownNetwork);
        assert_eq!(unreadable.snapshot().message.as_deref(), Some("no"));
        let unknown = Kinds(Ok(vec![iface(
            3,
            NetworkCategory::Unknown,
            "192.0.2.4",
            24,
        )]));
        let discovery = Discovery::start(&unknown, &starter, DISCOVERY_IDLE_STOP);
        assert_eq!(discovery.snapshot().state, DiscoveryState::UnknownNetwork);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_found_server_is_listed_until_its_goodbye_and_stopping_stops_the_browse() {
        let calls = Arc::new(AtomicUsize::new(0));
        let stopped = Arc::new(AtomicBool::new(false));
        let sender = Arc::new(Mutex::new(None));
        let starter = fake_starter(calls.clone(), stopped.clone(), sender.clone());
        let kinds = Kinds(Ok(vec![
            iface(3, NetworkCategory::Private, "198.51.100.20", 24),
            iface(4, NetworkCategory::Public, "192.0.2.4", 24),
        ]));
        let discovery = Discovery::start(&kinds, &starter, DISCOVERY_IDLE_STOP);
        let first = discovery.snapshot();
        assert_eq!(first.state, DiscoveryState::Browsing);
        assert_eq!(first.interfaces, Some(1));
        let tx = sender.lock().unwrap().clone().unwrap();
        let name = "scada-server-1._scada-server._tcp.local.";
        tx.send(BrowseEvent::Resolved(found(
            name,
            "scada-1.local.",
            "id-1",
            Some("1"),
            &["192.0.2.7", "198.51.100.9"],
        )))
        .unwrap();
        wait_for(|| discovery.snapshot().candidates.len() == 1);
        // The subnet of the Private interface browsed on decides the URL.
        assert_eq!(
            discovery.snapshot().candidates[0].url.as_deref(),
            Some("https://198.51.100.9:8740")
        );
        tx.send(BrowseEvent::Removed(name.into())).unwrap();
        wait_for(|| discovery.snapshot().candidates.is_empty());
        assert!(!stopped.load(Ordering::SeqCst));
        discovery.stop();
        assert!(stopped.load(Ordering::SeqCst));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_browse_no_one_asks_about_stops_by_itself() {
        let stopped = Arc::new(AtomicBool::new(false));
        let sender = Arc::new(Mutex::new(None));
        let starter = fake_starter(Arc::default(), stopped.clone(), sender.clone());
        let kinds = Kinds(Ok(vec![iface(
            3,
            NetworkCategory::Domain,
            "198.51.100.20",
            24,
        )]));
        let discovery = Discovery::start(&kinds, &starter, Duration::from_millis(100));
        let tx = sender.lock().unwrap().clone().unwrap();
        tx.send(BrowseEvent::Resolved(found(
            "a._scada-server._tcp.local.",
            "scada-a.local.",
            "id-a",
            Some("1"),
            &["198.51.100.9"],
        )))
        .unwrap();
        wait_for(|| stopped.load(Ordering::SeqCst));
        let snapshot = discovery.snapshot();
        assert_eq!(snapshot.state, DiscoveryState::Stopped);
        assert!(snapshot.candidates.is_empty());
    }

    #[test]
    fn a_failing_start_says_why() {
        let starter: BrowseStarter = Arc::new(|_: &[NetInterface]| Err("5353 busy".to_owned()));
        let kinds = Kinds(Ok(vec![iface(
            3,
            NetworkCategory::Private,
            "198.51.100.20",
            24,
        )]));
        let snapshot = Discovery::start(&kinds, &starter, DISCOVERY_IDLE_STOP).snapshot();
        assert_eq!(snapshot.state, DiscoveryState::Failed);
        assert_eq!(snapshot.message.as_deref(), Some("5353 busy"));
    }
}
