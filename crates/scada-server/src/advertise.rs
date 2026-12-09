//! The LAN advertisement of the server over mDNS／DNS-SD (段階 2 D1, design
//! `docs/design/runtime/scada-server-terminal-connection.md` §4).
//!
//! While the LAN listener listens, the server's terminal advertises
//! [`SERVICE_TYPE`] with the listener's port and a TXT of the `serviceId`,
//! the server's name, its version and the protocol ([`ServiceRecord`]). The
//! TXT never holds the certificate's fingerprint or a key: what terminals
//! find is a candidate only, trusted after the approval of §5.
//!
//! It advertises only on the interfaces of Private and Domain networks
//! ([`select_interfaces`]): not on Public or unknown networks, loopback,
//! virtual adapters (Hyper-V's vEthernet, VPN) or interfaces with link-local
//! addresses only. With none left it does not advertise, and the status
//! says why ([`AdvertiseState`]). The kind of each network comes from a
//! [`NetworkKinds`]: on Windows the Network List Manager
//! ([`platform_network_kinds`]); elsewhere it is unknown, so nothing is
//! advertised. The choice is checked again every
//! [`ADVERTISE_CHECK_INTERVAL`], and the advertisement follows it.

use std::fmt;
use std::net::IpAddr;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use tokio::sync::watch;

use serde::{Deserialize, Serialize};

use crate::ids::ServiceId;

/// The DNS-SD service type the server advertises.
pub const SERVICE_TYPE: &str = "_scada-server._tcp.local.";
/// The TXT `proto` of this version of the terminals' API.
pub const ADVERTISE_PROTOCOL: &str = "1";
/// How often the interfaces and their networks are checked again. Asking
/// the Network List Manager takes milliseconds; ten seconds keeps a change
/// of the network (another Wi-Fi, the kind switched to Public) visible on
/// the status window soon after the operator made it, without polling the
/// OS continuously. A change of addresses on a chosen interface is followed
/// by the mDNS daemon itself.
pub const ADVERTISE_CHECK_INTERVAL: Duration = Duration::from_secs(10);
/// How long a withdrawal waits for the daemon to send its goodbye.
const WITHDRAW_WAIT: Duration = Duration::from_millis(500);

/// The kind of the network an interface is on (Windows' network category).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkCategory {
    Private,
    Domain,
    Public,
    /// Not identified, or the OS did not say.
    Unknown,
}

/// One network interface as [`NetworkKinds`] sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetInterface {
    /// The OS's interface index (the same for IPv4 and IPv6 on Windows).
    pub index: u32,
    /// The interface's name, for logs.
    pub name: String,
    pub category: NetworkCategory,
    pub loopback: bool,
    /// A virtual adapter: a virtual switch, a VPN or a tunnel.
    pub virtual_adapter: bool,
    pub addrs: Vec<IpAddr>,
}

/// Lists the interfaces that are up, with the kind of their network. An
/// error means the kinds are unknown: nothing is advertised.
pub trait NetworkKinds: Send + Sync + fmt::Debug {
    fn interfaces(&self) -> Result<Vec<NetInterface>, String>;
}

/// The kinds on an OS this crate cannot ask: always unknown.
#[derive(Debug, Default, Clone, Copy)]
pub struct UnknownNetworkKinds;

impl NetworkKinds for UnknownNetworkKinds {
    fn interfaces(&self) -> Result<Vec<NetInterface>, String> {
        Err("the kind of the networks cannot be read on this OS".into())
    }
}

/// The OS's [`NetworkKinds`]: the Network List Manager on Windows, unknown
/// elsewhere.
pub fn platform_network_kinds() -> Arc<dyn NetworkKinds> {
    #[cfg(windows)]
    {
        Arc::new(crate::net_kinds_windows::WindowsNetworkKinds)
    }
    #[cfg(not(windows))]
    {
        Arc::new(UnknownNetworkKinds)
    }
}

/// The server's name in the TXT: the computer's name, or `scada-server`.
pub fn default_server_name() -> String {
    ["COMPUTERNAME", "HOSTNAME"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .map(|n| n.trim().to_owned())
        .find(|n| !n.is_empty())
        .unwrap_or_else(|| "scada-server".into())
}

/// Where to advertise ([`select_interfaces`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selection {
    /// These interfaces (at least one).
    Advertise(Vec<NetInterface>),
    /// Every usable interface is on a Public network.
    PublicOnly,
    /// No usable interface on a known Private or Domain network: the kinds
    /// cannot be read, an interface's kind is unknown, or there is none.
    Unknown,
}

fn is_link_local(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_link_local(),
        IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) == 0xfe80,
    }
}

/// Chooses the interfaces to advertise on for a listener bound to `listen`.
/// An interface is usable when it is not loopback, not virtual, and has an
/// address of the listener's family that is not link-local; with a
/// specific `listen` address, only the interface holding it. Of the usable
/// ones, those on Private and Domain networks are chosen.
pub fn select_interfaces(interfaces: &[NetInterface], listen: IpAddr) -> Selection {
    let usable: Vec<&NetInterface> = interfaces
        .iter()
        .filter(|i| !i.loopback && !i.virtual_adapter)
        .filter(|i| {
            i.addrs.iter().any(|a| {
                a.is_ipv4() == listen.is_ipv4()
                    && !is_link_local(a)
                    && (listen.is_unspecified() || *a == listen)
            })
        })
        .collect();
    let chosen: Vec<NetInterface> = usable
        .iter()
        .filter(|i| {
            matches!(
                i.category,
                NetworkCategory::Private | NetworkCategory::Domain
            )
        })
        .map(|i| (*i).clone())
        .collect();
    if !chosen.is_empty() {
        Selection::Advertise(chosen)
    } else if !usable.is_empty() && usable.iter().all(|i| i.category == NetworkCategory::Public) {
        Selection::PublicOnly
    } else {
        Selection::Unknown
    }
}

/// What is advertised: the instance, the mDNS host name, the listener's
/// address and port, and the TXT.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceRecord {
    pub instance: String,
    /// `scada-<last 8 of serviceId>.local.`: apart from the computer's own name,
    /// which the OS answers.
    pub host: String,
    /// The address the listener is bound to (`0.0.0.0` for all).
    pub listen: IpAddr,
    pub port: u16,
    pub txt: Vec<(String, String)>,
}

impl ServiceRecord {
    /// The record of the server `service_id` named `name`, listening on
    /// `listen:port`. The TXT is `serviceId`, `name`, `version` and `proto`
    /// only: never the certificate's fingerprint or a key.
    pub fn new(service_id: ServiceId, name: &str, listen: IpAddr, port: u16) -> Self {
        let id = service_id.to_string();
        // The last 8 hex digits: the random part of the UUID v7 (its first
        // digits are the time it was made, shared by servers made together).
        let hex: Vec<char> = id.chars().filter(|c| *c != '-').collect();
        let short: String = hex[hex.len().saturating_sub(8)..].iter().collect();
        Self {
            instance: format!("scada-server-{short}"),
            host: format!("scada-{short}.local."),
            listen,
            port,
            txt: vec![
                ("serviceId".into(), id),
                ("name".into(), name.into()),
                ("version".into(), env!("CARGO_PKG_VERSION").into()),
                ("proto".into(), ADVERTISE_PROTOCOL.into()),
            ],
        }
    }
}

/// Sends the advertisement. [`MdnsAnnouncer`] is the real one; tests use a
/// fake.
pub trait Announcer: Send + fmt::Debug {
    /// Advertises `record` on exactly `interfaces`, replacing what was
    /// advertised before.
    fn announce(
        &mut self,
        record: &ServiceRecord,
        interfaces: &[NetInterface],
    ) -> Result<(), String>;
    /// Withdraws the advertisement (the goodbye); nothing when none.
    fn withdraw(&mut self);
}

/// The advertisement through `mdns-sd`: one daemon per advertisement,
/// limited to the chosen interfaces and the listener's address family.
#[derive(Default)]
pub struct MdnsAnnouncer {
    running: Option<(mdns_sd::ServiceDaemon, String)>,
}

impl fmt::Debug for MdnsAnnouncer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MdnsAnnouncer")
            .field("advertised", &self.running.as_ref().map(|(_, name)| name))
            .finish()
    }
}

impl Announcer for MdnsAnnouncer {
    fn announce(
        &mut self,
        record: &ServiceRecord,
        interfaces: &[NetInterface],
    ) -> Result<(), String> {
        use mdns_sd::{IfKind, ServiceDaemon, ServiceInfo};
        self.withdraw();
        let daemon = ServiceDaemon::new().map_err(|e| format!("cannot start mDNS: {e}"))?;
        let started = (|| {
            daemon
                .disable_interface(IfKind::All)
                .map_err(|e| e.to_string())?;
            let kinds: Vec<IfKind> = interfaces
                .iter()
                .map(|i| {
                    if record.listen.is_ipv4() {
                        IfKind::IndexV4(i.index)
                    } else {
                        IfKind::IndexV6(i.index)
                    }
                })
                .collect();
            daemon.enable_interface(kinds).map_err(|e| e.to_string())?;
            let props: Vec<(&str, &str)> = record
                .txt
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            let info = if record.listen.is_unspecified() {
                ServiceInfo::new(
                    SERVICE_TYPE,
                    &record.instance,
                    &record.host,
                    "",
                    record.port,
                    &props[..],
                )
                .map(ServiceInfo::enable_addr_auto)
            } else {
                ServiceInfo::new(
                    SERVICE_TYPE,
                    &record.instance,
                    &record.host,
                    record.listen,
                    record.port,
                    &props[..],
                )
            }
            .map_err(|e| e.to_string())?;
            let fullname = info.get_fullname().to_owned();
            daemon.register(info).map_err(|e| e.to_string())?;
            Ok::<_, String>(fullname)
        })();
        match started {
            Ok(fullname) => {
                self.running = Some((daemon, fullname));
                Ok(())
            }
            Err(error) => {
                let _ = daemon.shutdown();
                Err(format!("cannot advertise over mDNS: {error}"))
            }
        }
    }

    fn withdraw(&mut self) {
        if let Some((daemon, fullname)) = self.running.take() {
            if let Ok(done) = daemon.unregister(&fullname) {
                let _ = done.recv_timeout(WITHDRAW_WAIT);
            }
            if let Ok(done) = daemon.shutdown() {
                let _ = done.recv_timeout(WITHDRAW_WAIT);
            }
        }
    }
}

impl Drop for MdnsAnnouncer {
    fn drop(&mut self) {
        self.withdraw();
    }
}

/// Makes the announcer of one advertisement.
pub type AnnouncerFactory = Arc<dyn Fn() -> Box<dyn Announcer> + Send + Sync>;

/// How the server's terminal advertises: given to the host
/// ([`crate::EmbeddedHost::set_advertise`]) before its services start.
#[derive(Clone)]
pub struct AdvertiseSetup {
    pub kinds: Arc<dyn NetworkKinds>,
    pub announcer: AnnouncerFactory,
    /// The server's name in the TXT.
    pub name: String,
    pub interval: Duration,
}

impl AdvertiseSetup {
    /// The OS's network kinds, mDNS, the computer's name and
    /// [`ADVERTISE_CHECK_INTERVAL`].
    pub fn platform() -> Self {
        Self {
            kinds: platform_network_kinds(),
            announcer: Arc::new(|| Box::new(MdnsAnnouncer::default())),
            name: default_server_name(),
            interval: ADVERTISE_CHECK_INTERVAL,
        }
    }
}

impl fmt::Debug for AdvertiseSetup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AdvertiseSetup")
            .field("kinds", &self.kinds)
            .field("name", &self.name)
            .field("interval", &self.interval)
            .finish_non_exhaustive()
    }
}

/// Whether the server is advertised on the LAN now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdvertiseState {
    /// The LAN listener is off or not listening.
    NotListening,
    /// Advertised on `interfaces` interfaces.
    Advertising,
    /// Not advertised: the usable interfaces are all on Public networks.
    PublicOnly,
    /// Not advertised: the kind of the networks is unknown (or no usable
    /// interface).
    UnknownNetwork,
    /// Not advertised: mDNS could not be started (`message`).
    Failed,
}

/// The advertisement in the server's terminal's status (`lan.advertise`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdvertiseStatus {
    pub state: AdvertiseState,
    /// The number of interfaces while advertising.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interfaces: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl AdvertiseStatus {
    pub fn not_listening() -> Self {
        Self::of(AdvertiseState::NotListening)
    }

    fn of(state: AdvertiseState) -> Self {
        Self {
            state,
            interfaces: None,
            message: None,
        }
    }
}

/// One check: chooses the interfaces and makes the advertisement follow.
struct Follower {
    kinds: Arc<dyn NetworkKinds>,
    announcer: Box<dyn Announcer>,
    record: ServiceRecord,
    /// The indexes advertised on now.
    current: Option<Vec<u32>>,
    status: Arc<Mutex<AdvertiseStatus>>,
    /// Counted up when the status changes (never for the same status).
    changes: Arc<watch::Sender<u64>>,
}

impl Follower {
    fn check(&mut self) {
        let selection = match self.kinds.interfaces() {
            Ok(list) => select_interfaces(&list, self.record.listen),
            Err(_) => Selection::Unknown,
        };
        let status = match selection {
            Selection::Advertise(chosen) => {
                let mut indexes: Vec<u32> = chosen.iter().map(|i| i.index).collect();
                indexes.sort_unstable();
                indexes.dedup();
                if self.current.as_ref() == Some(&indexes) {
                    return;
                }
                self.current = None;
                match self.announcer.announce(&self.record, &chosen) {
                    Ok(()) => {
                        let count = indexes.len();
                        self.current = Some(indexes);
                        AdvertiseStatus {
                            interfaces: Some(count),
                            ..AdvertiseStatus::of(AdvertiseState::Advertising)
                        }
                    }
                    Err(message) => AdvertiseStatus {
                        message: Some(message),
                        ..AdvertiseStatus::of(AdvertiseState::Failed)
                    },
                }
            }
            other => {
                if self.current.take().is_some() {
                    self.announcer.withdraw();
                }
                AdvertiseStatus::of(if other == Selection::PublicOnly {
                    AdvertiseState::PublicOnly
                } else {
                    AdvertiseState::UnknownNetwork
                })
            }
        };
        let changed = {
            let mut held = self.status.lock().unwrap_or_else(|e| e.into_inner());
            let changed = *held != status;
            *held = status;
            changed
        };
        if changed {
            self.changes.send_modify(|n| *n += 1);
        }
    }
}

/// The running advertisement of a listening LAN listener. It checks the
/// interfaces at once and then every `interval` on its own thread (the
/// Network List Manager and the daemon's goodbye block). Closing or
/// dropping it withdraws the advertisement.
#[derive(Debug)]
pub struct Advertiser {
    status: Arc<Mutex<AdvertiseStatus>>,
    stop: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Advertiser {
    /// Starts advertising `record` as `setup` says.
    pub fn start(setup: &AdvertiseSetup, record: ServiceRecord) -> Self {
        Self::start_notifying(setup, record, Arc::new(watch::channel(0).0))
    }

    /// Like [`Self::start`]; `changes` is counted up each time the status
    /// changes (a check with the same status does not), so the host's
    /// status events can follow the advertisement.
    pub fn start_notifying(
        setup: &AdvertiseSetup,
        record: ServiceRecord,
        changes: Arc<watch::Sender<u64>>,
    ) -> Self {
        let status = Arc::new(Mutex::new(AdvertiseStatus::of(
            AdvertiseState::UnknownNetwork,
        )));
        let mut follower = Follower {
            kinds: Arc::clone(&setup.kinds),
            announcer: (setup.announcer)(),
            record,
            current: None,
            status: Arc::clone(&status),
            changes,
        };
        // The first check before returning, so the status tells at once.
        follower.check();
        let (stop, stopped) = mpsc::channel::<()>();
        let interval = setup.interval;
        let thread = std::thread::Builder::new()
            .name("scada-mdns-advertise".into())
            .spawn(move || {
                while let Err(RecvTimeoutError::Timeout) = stopped.recv_timeout(interval) {
                    follower.check();
                }
                if follower.current.take().is_some() {
                    follower.announcer.withdraw();
                }
            })
            .ok();
        Self {
            status,
            stop: Some(stop),
            thread,
        }
    }

    pub fn status(&self) -> AdvertiseStatus {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Withdraws the advertisement and waits until it is gone.
    pub fn stop(mut self) {
        self.stop.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Advertiser {
    fn drop(&mut self) {
        // The thread withdraws on its own once the channel closes.
        self.stop.take();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    fn iface(index: u32, category: NetworkCategory, addr: &str) -> NetInterface {
        NetInterface {
            index,
            name: format!("if{index}"),
            category,
            loopback: false,
            virtual_adapter: false,
            addrs: vec![addr.parse().unwrap()],
        }
    }

    const ALL_V4: IpAddr = IpAddr::V4(Ipv4Addr::UNSPECIFIED);

    fn indexes(selection: &Selection) -> Vec<u32> {
        match selection {
            Selection::Advertise(list) => list.iter().map(|i| i.index).collect(),
            _ => vec![],
        }
    }

    #[test]
    fn only_private_and_domain_interfaces_are_chosen() {
        let mut loopback = iface(5, NetworkCategory::Private, "127.0.0.1");
        loopback.loopback = true;
        let mut virtual_switch = iface(6, NetworkCategory::Private, "172.20.0.1");
        virtual_switch.virtual_adapter = true;
        let mut link_local_only = iface(7, NetworkCategory::Private, "169.254.3.4");
        link_local_only.addrs.push("fe80::1".parse().unwrap());
        let list = vec![
            iface(1, NetworkCategory::Private, "192.0.2.5"),
            iface(2, NetworkCategory::Domain, "10.0.0.5"),
            iface(3, NetworkCategory::Public, "198.51.100.5"),
            iface(4, NetworkCategory::Unknown, "192.168.12.5"),
            loopback,
            virtual_switch,
            link_local_only,
        ];
        assert_eq!(indexes(&select_interfaces(&list, ALL_V4)), vec![1, 2]);
    }

    #[test]
    fn nothing_is_advertised_when_every_interface_is_left_out() {
        let public = vec![
            iface(1, NetworkCategory::Public, "198.51.100.5"),
            iface(2, NetworkCategory::Public, "10.1.0.5"),
        ];
        assert_eq!(select_interfaces(&public, ALL_V4), Selection::PublicOnly);
        let unknown = vec![
            iface(1, NetworkCategory::Public, "198.51.100.5"),
            iface(2, NetworkCategory::Unknown, "10.1.0.5"),
        ];
        assert_eq!(select_interfaces(&unknown, ALL_V4), Selection::Unknown);
        let mut vswitch = iface(3, NetworkCategory::Private, "172.20.0.1");
        vswitch.virtual_adapter = true;
        assert_eq!(select_interfaces(&[vswitch], ALL_V4), Selection::Unknown);
        assert_eq!(select_interfaces(&[], ALL_V4), Selection::Unknown);
    }

    #[test]
    fn the_listener_address_and_family_narrow_the_choice() {
        let list = vec![
            iface(1, NetworkCategory::Private, "192.0.2.5"),
            iface(2, NetworkCategory::Private, "10.0.0.5"),
            iface(3, NetworkCategory::Private, "fd00::5"),
        ];
        let one: IpAddr = "10.0.0.5".parse().unwrap();
        assert_eq!(indexes(&select_interfaces(&list, one)), vec![2]);
        let all_v6 = IpAddr::V6(Ipv6Addr::UNSPECIFIED);
        assert_eq!(indexes(&select_interfaces(&list, all_v6)), vec![3]);
    }

    #[test]
    fn the_txt_holds_no_fingerprint_or_key() {
        let id = ServiceId::generate();
        let record = ServiceRecord::new(id, "PC-1", ALL_V4, 8740);
        let keys: Vec<&str> = record.txt.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["serviceId", "name", "version", "proto"]);
        assert_eq!(record.txt[0].1, id.to_string());
        assert_eq!(record.txt[1].1, "PC-1");
        assert_eq!(record.port, 8740);
        assert!(record.host.ends_with(".local."));
        let other = ServiceRecord::new(ServiceId::generate(), "PC-1", ALL_V4, 8740);
        assert_ne!(
            record.instance, other.instance,
            "made together, still apart"
        );
        for (key, value) in &record.txt {
            let key = key.to_ascii_lowercase();
            assert!(
                !["fingerprint", "key", "cert", "sha"]
                    .iter()
                    .any(|w| key.contains(w)),
                "{key}"
            );
            assert!(!value.contains(':'), "{key}={value}");
        }
    }

    /// Interfaces the test changes.
    #[derive(Debug)]
    pub(crate) struct FakeKinds(pub(crate) Mutex<Result<Vec<NetInterface>, String>>);

    impl FakeKinds {
        pub(crate) fn new(list: Vec<NetInterface>) -> Arc<Self> {
            Arc::new(Self(Mutex::new(Ok(list))))
        }
        pub(crate) fn set(&self, list: Vec<NetInterface>) {
            *self.0.lock().unwrap() = Ok(list);
        }
    }

    impl NetworkKinds for FakeKinds {
        fn interfaces(&self) -> Result<Vec<NetInterface>, String> {
            self.0.lock().unwrap().clone()
        }
    }

    /// Records what was announced and withdrawn.
    #[derive(Debug)]
    pub(crate) struct FakeAnnouncer(pub(crate) Arc<Mutex<Vec<String>>>);

    impl Announcer for FakeAnnouncer {
        fn announce(
            &mut self,
            record: &ServiceRecord,
            list: &[NetInterface],
        ) -> Result<(), String> {
            let ids: Vec<String> = list.iter().map(|i| i.index.to_string()).collect();
            self.0
                .lock()
                .unwrap()
                .push(format!("announce {} {}", record.port, ids.join(",")));
            Ok(())
        }
        fn withdraw(&mut self) {
            self.0.lock().unwrap().push("withdraw".into());
        }
    }

    pub(crate) fn fake_setup(
        kinds: Arc<FakeKinds>,
        interval: Duration,
    ) -> (AdvertiseSetup, Arc<Mutex<Vec<String>>>) {
        let log = Arc::new(Mutex::new(Vec::new()));
        let shared = Arc::clone(&log);
        let setup = AdvertiseSetup {
            kinds,
            announcer: Arc::new(move || Box::new(FakeAnnouncer(Arc::clone(&shared)))),
            name: "PC-1".into(),
            interval,
        };
        (setup, log)
    }

    fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !ok() {
            assert!(std::time::Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A change of the status is told once; a check with the same status
    /// tells nothing (the screen reads the status again on each).
    #[test]
    fn a_status_change_is_told_once_and_the_same_status_is_not() {
        let kinds = FakeKinds::new(vec![iface(1, NetworkCategory::Private, "192.0.2.5")]);
        let (setup, _log) = fake_setup(Arc::clone(&kinds), Duration::from_millis(10));
        let record = ServiceRecord::new(ServiceId::generate(), "PC-1", ALL_V4, 8740);
        let changes = Arc::new(watch::channel(0u64).0);
        let advertiser = Advertiser::start_notifying(&setup, record, Arc::clone(&changes));
        let base = *changes.borrow();
        // Many checks, the same status.
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(*changes.borrow(), base, "same status, no change");

        kinds.set(vec![iface(1, NetworkCategory::Public, "192.0.2.5")]);
        wait_until("public tells", || *changes.borrow() == base + 1);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(*changes.borrow(), base + 1, "told once");
        assert_eq!(advertiser.status().state, AdvertiseState::PublicOnly);

        kinds.set(vec![iface(1, NetworkCategory::Private, "192.0.2.5")]);
        wait_until("private tells", || *changes.borrow() == base + 2);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(*changes.borrow(), base + 2, "told once");
        assert_eq!(advertiser.status().state, AdvertiseState::Advertising);
        advertiser.stop();
    }

    #[test]
    fn the_advertisement_follows_the_networks_and_is_withdrawn_at_stop() {
        let kinds = FakeKinds::new(vec![iface(1, NetworkCategory::Private, "192.0.2.5")]);
        let (setup, log) = fake_setup(Arc::clone(&kinds), Duration::from_millis(20));
        let record = ServiceRecord::new(ServiceId::generate(), "PC-1", ALL_V4, 8740);
        let advertiser = Advertiser::start(&setup, record);
        assert_eq!(
            advertiser.status(),
            AdvertiseStatus {
                state: AdvertiseState::Advertising,
                interfaces: Some(1),
                message: None
            }
        );
        assert_eq!(*log.lock().unwrap(), ["announce 8740 1"]);

        // The network is switched to Public: withdrawn, and the status says so.
        kinds.set(vec![iface(1, NetworkCategory::Public, "192.0.2.5")]);
        wait_until("public only", || {
            advertiser.status().state == AdvertiseState::PublicOnly
        });
        // A second Private network comes up: advertised again on both.
        kinds.set(vec![
            iface(1, NetworkCategory::Private, "192.0.2.5"),
            iface(2, NetworkCategory::Domain, "10.0.0.5"),
        ]);
        wait_until("two interfaces", || {
            advertiser.status().interfaces == Some(2)
        });
        // The kinds cannot be read: withdrawn.
        *kinds.0.lock().unwrap() = Err("no".into());
        wait_until("unknown", || {
            advertiser.status().state == AdvertiseState::UnknownNetwork
        });
        kinds.set(vec![iface(2, NetworkCategory::Domain, "10.0.0.5")]);
        wait_until("one interface", || {
            advertiser.status().interfaces == Some(1)
        });
        advertiser.stop();
        assert_eq!(
            *log.lock().unwrap(),
            [
                "announce 8740 1",
                "withdraw",
                "announce 8740 1,2",
                "withdraw",
                "announce 8740 2",
                "withdraw"
            ]
        );
    }
}
