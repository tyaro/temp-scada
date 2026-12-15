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
use std::time::{Duration, Instant};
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
/// How long a registration may stay without the daemon telling that it sent
/// the announcement before the status says so and the next check registers
/// again. `mdns-sd`'s `register` only queues the command; the daemon sends
/// the unsolicited response as soon as it handles it (milliseconds) and
/// tells `DaemonEvent::Announce` only when some chosen interface could send
/// it (none when, say, it could not join the multicast group there). Ten
/// seconds leaves a slow start of the daemon thread plenty of room, and
/// matches [`ADVERTISE_CHECK_INTERVAL`], so the first check after the
/// registration is the one that registers again.
pub const ADVERTISE_CONFIRM_WITHIN: Duration = Duration::from_secs(10);
/// How often the daemon's notices are read while a registration waits for
/// its confirmation, so "advertising" shows soon after the send.
const CONFIRM_POLL: Duration = Duration::from_millis(200);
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
    /// The on-link prefix length of each of `addrs`, in the same order
    /// (the subnet, for choosing a found server's address, D2). Empty or
    /// shorter when unknown: those addresses match no subnet.
    pub prefix_lens: Vec<u8>,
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

pub(crate) fn is_link_local(ip: &IpAddr) -> bool {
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
    select_by(interfaces, |a| {
        a.is_ipv4() == listen.is_ipv4() && (listen.is_unspecified() || *a == listen)
    })
}

/// Chooses the interfaces a terminal browses on (D2): the same rule as
/// [`select_interfaces`] with an address of either family. A terminal on
/// Public networks only does not browse, as a server there does not
/// advertise.
pub fn select_browse_interfaces(interfaces: &[NetInterface]) -> Selection {
    select_by(interfaces, |_| true)
}

/// Usable: not loopback, not virtual, with a non-link-local address that
/// `address_ok` accepts. Of the usable ones, those on Private and Domain
/// networks are chosen.
fn select_by(interfaces: &[NetInterface], address_ok: impl Fn(&IpAddr) -> bool) -> Selection {
    let usable: Vec<&NetInterface> = interfaces
        .iter()
        .filter(|i| !i.loopback && !i.virtual_adapter)
        .filter(|i| i.addrs.iter().any(|a| !is_link_local(a) && address_ok(a)))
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

/// The last 8 hex digits: the random part of the UUID v7 (its first digits are
/// the time it was made, shared by servers made together).
fn short_service_id(service_id: ServiceId) -> String {
    let id = service_id.to_string();
    let hex: Vec<char> = id.chars().filter(|c| *c != '-').collect();
    hex[hex.len().saturating_sub(8)..].iter().collect()
}

/// The name the server is advertised under and its browser certificate is
/// made for: `scada-<last 8 of serviceId>.local`.
pub(crate) fn lan_host_name(service_id: ServiceId) -> String {
    format!("scada-{}.local", short_service_id(service_id))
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
        let short = short_service_id(service_id);
        Self {
            instance: format!("scada-server-{short}"),
            host: format!("{}.", lan_host_name(service_id)),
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
    /// What became of the last [`Self::announce`] since the last call:
    /// whether the daemon told that it sent the announcement, failed or
    /// stopped. Never blocks.
    fn progress(&mut self) -> AnnounceProgress;
    /// Withdraws the advertisement (the goodbye); nothing when none.
    fn withdraw(&mut self);
}

/// What the announcer heard since it was last asked ([`Announcer::progress`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnnounceProgress {
    /// Nothing new: the send is not confirmed (yet).
    Pending,
    /// The daemon sent the announcement from at least one interface of this
    /// computer. This is not that another computer found it.
    Sent,
    /// The daemon reported an error or stopped; the advertisement is made
    /// again at the next check.
    Failed(String),
}

/// The advertisement through `mdns-sd`: one daemon per advertisement,
/// limited to the chosen interfaces and the listener's address family.
#[derive(Default)]
pub struct MdnsAnnouncer {
    running: Option<Running>,
}

struct Running {
    daemon: mdns_sd::ServiceDaemon,
    fullname: String,
    /// The daemon's notices (`monitor`, asked before `register` so the
    /// announcement's notice is not missed).
    events: mdns_sd::Receiver<mdns_sd::DaemonEvent>,
}

impl fmt::Debug for MdnsAnnouncer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MdnsAnnouncer")
            .field(
                "advertised",
                &self.running.as_ref().map(|running| &running.fullname),
            )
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
            let events = daemon.monitor().map_err(|e| e.to_string())?;
            // Only queues the registration: whether it was sent is told by
            // `DaemonEvent::Announce` ([`Announcer::progress`]).
            daemon.register(info).map_err(|e| e.to_string())?;
            Ok::<_, String>((fullname, events))
        })();
        match started {
            Ok((fullname, events)) => {
                self.running = Some(Running {
                    daemon,
                    fullname,
                    events,
                });
                Ok(())
            }
            Err(error) => {
                let _ = daemon.shutdown();
                Err(format!("cannot advertise over mDNS: {error}"))
            }
        }
    }

    fn progress(&mut self) -> AnnounceProgress {
        use mdns_sd::{DaemonEvent, TryRecvError};
        let Some(running) = &self.running else {
            return AnnounceProgress::Pending;
        };
        let mut progress = AnnounceProgress::Pending;
        loop {
            match running.events.try_recv() {
                // The daemon holds this one service only, so any
                // announcement is of it (a renamed one after a conflict too).
                Ok(DaemonEvent::Announce(..)) => progress = AnnounceProgress::Sent,
                Ok(DaemonEvent::Error(error)) => {
                    return AnnounceProgress::Failed(format!("mDNS error: {error}"))
                }
                Ok(_) => {}
                Err(TryRecvError::Empty) => return progress,
                Err(TryRecvError::Disconnected) => {
                    return AnnounceProgress::Failed("the mDNS daemon stopped".into())
                }
            }
        }
    }

    fn withdraw(&mut self) {
        if let Some(Running {
            daemon, fullname, ..
        }) = self.running.take()
        {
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
    /// How long a registration may wait for the daemon's confirmation of the
    /// send ([`ADVERTISE_CONFIRM_WITHIN`]).
    pub confirm_within: Duration,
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
            confirm_within: ADVERTISE_CONFIRM_WITHIN,
        }
    }
}

impl fmt::Debug for AdvertiseSetup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AdvertiseSetup")
            .field("kinds", &self.kinds)
            .field("name", &self.name)
            .field("interval", &self.interval)
            .field("confirm_within", &self.confirm_within)
            .finish_non_exhaustive()
    }
}

/// Whether the server is advertised on the LAN now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdvertiseState {
    /// The LAN listener is off or not listening.
    NotListening,
    /// Registered on the chosen interfaces (`interfaces` of them); the
    /// daemon has not told yet that it sent the announcement.
    Announcing,
    /// The daemon sent the announcement from this computer on at least one
    /// interface (it does not tell which, so not on all `interfaces` chosen
    /// ones). Whether another computer finds it is not checked.
    Advertising,
    /// Registered, but no send was confirmed within the confirmation time
    /// (`message`); registered again at each check until one is.
    Unconfirmed,
    /// Not advertised: the usable interfaces are all on Public networks.
    PublicOnly,
    /// Not advertised: the kind of the networks is unknown (or no usable
    /// interface).
    UnknownNetwork,
    /// Not advertised: mDNS could not be started, reported an error or
    /// stopped (`message`); made again at the next check.
    Failed,
}

/// The advertisement in the server's terminal's status (`lan.advertise`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdvertiseStatus {
    pub state: AdvertiseState,
    /// The number of CHOSEN interfaces while announcing, advertising or
    /// unconfirmed. It is not the number of interfaces a send was confirmed
    /// on: the daemon's notice means at least one.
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

/// The registration advertised now.
struct Current {
    /// The indexes of the chosen interfaces.
    indexes: Vec<u32>,
    /// When it was registered (last).
    since: Instant,
    /// The daemon told it sent the announcement.
    sent: bool,
    /// A registration before it went unconfirmed.
    unconfirmed: bool,
}

/// One check: chooses the interfaces and makes the advertisement follow.
struct Follower {
    kinds: Arc<dyn NetworkKinds>,
    announcer: Box<dyn Announcer>,
    record: ServiceRecord,
    confirm_within: Duration,
    current: Option<Current>,
    status: Arc<Mutex<AdvertiseStatus>>,
    /// Counted up when the status changes (never for the same status).
    changes: Arc<watch::Sender<u64>>,
}

impl Follower {
    /// Whether a registration waits for the confirmation of its send.
    fn awaiting(&self) -> bool {
        self.current.as_ref().is_some_and(|current| !current.sent)
    }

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
                let same = self
                    .current
                    .as_ref()
                    .is_some_and(|current| current.indexes == indexes);
                if same {
                    self.observe(Some(&chosen))
                } else {
                    self.register(&chosen, indexes, false)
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
        self.publish(status);
    }

    /// Between checks: reads the daemon's notices while a registration
    /// waits for its confirmation.
    fn poll(&mut self) {
        if self.awaiting() {
            let status = self.observe(None);
            self.publish(status);
        }
    }

    /// Registers `chosen` (again), replacing what was advertised.
    fn register(
        &mut self,
        chosen: &[NetInterface],
        indexes: Vec<u32>,
        unconfirmed: bool,
    ) -> AdvertiseStatus {
        self.current = None;
        match self.announcer.announce(&self.record, chosen) {
            Ok(()) => {
                self.current = Some(Current {
                    indexes,
                    since: Instant::now(),
                    sent: false,
                    unconfirmed,
                });
                self.observe(None)
            }
            Err(message) => AdvertiseStatus {
                message: Some(message),
                ..AdvertiseStatus::of(AdvertiseState::Failed)
            },
        }
    }

    /// The status of the current registration from the daemon's notices.
    /// At a check (`chosen`), a registration unconfirmed for
    /// `confirm_within` is registered again.
    fn observe(&mut self, chosen: Option<&[NetInterface]>) -> AdvertiseStatus {
        let progress = self.announcer.progress();
        let Some(current) = self.current.as_mut() else {
            return AdvertiseStatus::of(AdvertiseState::UnknownNetwork);
        };
        let count = current.indexes.len();
        let on = |state| AdvertiseStatus {
            interfaces: Some(count),
            ..AdvertiseStatus::of(state)
        };
        match progress {
            AnnounceProgress::Failed(message) => {
                // The daemon is gone or broken: made anew at the next check.
                self.current = None;
                self.announcer.withdraw();
                AdvertiseStatus {
                    message: Some(message),
                    ..AdvertiseStatus::of(AdvertiseState::Failed)
                }
            }
            AnnounceProgress::Sent => {
                current.sent = true;
                on(AdvertiseState::Advertising)
            }
            AnnounceProgress::Pending if current.sent => on(AdvertiseState::Advertising),
            AnnounceProgress::Pending => {
                let late = current.since.elapsed() >= self.confirm_within;
                match chosen {
                    Some(chosen) if late => {
                        // Registered again with a new daemon: unconfirmed
                        // until that one tells it sent.
                        let indexes = current.indexes.clone();
                        self.register(chosen, indexes, true)
                    }
                    _ if current.unconfirmed => on(AdvertiseState::Unconfirmed),
                    _ => on(AdvertiseState::Announcing),
                }
            }
        }
        .with_unconfirmed_message(self.confirm_within)
    }

    fn publish(&mut self, status: AdvertiseStatus) {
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

impl AdvertiseStatus {
    /// Says why an unconfirmed status is so.
    fn with_unconfirmed_message(mut self, within: Duration) -> Self {
        if self.state == AdvertiseState::Unconfirmed && self.message.is_none() {
            self.message = Some(format!(
                "the mDNS daemon did not tell it sent the announcement within {} s; registering again",
                within.as_secs_f32()
            ));
        }
        self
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
            confirm_within: setup.confirm_within,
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
                let mut next = Instant::now() + interval;
                loop {
                    let left = next.saturating_duration_since(Instant::now());
                    // While a send waits for its confirmation, the daemon's
                    // notices are read often; otherwise only at the checks.
                    let wait = if follower.awaiting() {
                        left.min(CONFIRM_POLL)
                    } else {
                        left
                    };
                    match stopped.recv_timeout(wait) {
                        Err(RecvTimeoutError::Timeout) => {}
                        _ => break,
                    }
                    if Instant::now() >= next {
                        follower.check();
                        next = Instant::now() + interval;
                    } else {
                        follower.poll();
                    }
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
            prefix_lens: vec![],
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
        fn progress(&mut self) -> AnnounceProgress {
            AnnounceProgress::Sent
        }
        fn withdraw(&mut self) {
            self.0.lock().unwrap().push("withdraw".into());
        }
    }

    /// Registers like [`FakeAnnouncer`]; what the daemon tells is set by the
    /// test (a failure is told once, then nothing).
    #[derive(Debug)]
    struct ScriptedAnnouncer {
        log: Arc<Mutex<Vec<String>>>,
        told: Arc<Mutex<AnnounceProgress>>,
    }

    impl Announcer for ScriptedAnnouncer {
        fn announce(&mut self, _: &ServiceRecord, _: &[NetInterface]) -> Result<(), String> {
            self.log.lock().unwrap().push("announce".into());
            Ok(())
        }
        fn progress(&mut self) -> AnnounceProgress {
            let mut told = self.told.lock().unwrap();
            let now = told.clone();
            if matches!(now, AnnounceProgress::Failed(_)) {
                *told = AnnounceProgress::Pending;
            }
            now
        }
        fn withdraw(&mut self) {
            self.log.lock().unwrap().push("withdraw".into());
        }
    }

    type Scripted = (
        AdvertiseSetup,
        Arc<Mutex<Vec<String>>>,
        Arc<Mutex<AnnounceProgress>>,
    );

    fn scripted_setup(interval: Duration, confirm_within: Duration) -> Scripted {
        scripted_setup_on(
            vec![iface(1, NetworkCategory::Private, "192.0.2.5")],
            interval,
            confirm_within,
        )
    }

    fn scripted_setup_on(
        interfaces: Vec<NetInterface>,
        interval: Duration,
        confirm_within: Duration,
    ) -> Scripted {
        let log = Arc::new(Mutex::new(Vec::new()));
        let told = Arc::new(Mutex::new(AnnounceProgress::Pending));
        let (shared_log, shared_told) = (Arc::clone(&log), Arc::clone(&told));
        let setup = AdvertiseSetup {
            kinds: FakeKinds::new(interfaces),
            announcer: Arc::new(move || {
                Box::new(ScriptedAnnouncer {
                    log: Arc::clone(&shared_log),
                    told: Arc::clone(&shared_told),
                })
            }),
            name: "PC-1".into(),
            interval,
            confirm_within,
        };
        (setup, log, told)
    }

    fn announces(log: &Mutex<Vec<String>>) -> usize {
        log.lock()
            .unwrap()
            .iter()
            .filter(|l| *l == "announce")
            .count()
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
            confirm_within: Duration::from_secs(60),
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

    /// #523 オーナー: `register` succeeding only queues the registration.
    /// Without the daemon's notice of the send the status says "announcing",
    /// then "unconfirmed" after `confirm_within`, and every check registers
    /// again (the same interfaces too); the notice makes it "advertising",
    /// and the registrations stop.
    #[test]
    fn a_registration_whose_send_is_never_told_is_unconfirmed_and_made_again() {
        let (setup, log, told) =
            scripted_setup(Duration::from_millis(20), Duration::from_millis(60));
        let record = ServiceRecord::new(ServiceId::generate(), "PC-1", ALL_V4, 8740);
        let advertiser = Advertiser::start(&setup, record);
        assert_eq!(
            advertiser.status(),
            AdvertiseStatus {
                state: AdvertiseState::Announcing,
                interfaces: Some(1),
                message: None
            }
        );
        wait_until("unconfirmed", || {
            advertiser.status().state == AdvertiseState::Unconfirmed
        });
        let unconfirmed = advertiser.status();
        assert_eq!(unconfirmed.interfaces, Some(1));
        assert!(unconfirmed.message.unwrap().contains("registering again"));
        wait_until("registered again more than once", || announces(&log) >= 3);

        *told.lock().unwrap() = AnnounceProgress::Sent;
        wait_until("advertising", || {
            advertiser.status().state == AdvertiseState::Advertising
        });
        assert_eq!(advertiser.status().interfaces, Some(1));
        *told.lock().unwrap() = AnnounceProgress::Pending;
        let settled = announces(&log);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(announces(&log), settled, "confirmed: not registered again");
        assert_eq!(advertiser.status().state, AdvertiseState::Advertising);
        advertiser.stop();
    }

    /// One notice means a send on at least one interface, not on every chosen
    /// one: with two chosen interfaces and one notice, the state is
    /// advertising and the number stays the chosen 2.
    #[test]
    fn one_send_notice_on_two_chosen_interfaces_keeps_the_chosen_count() {
        let (setup, _log, told) = scripted_setup_on(
            vec![
                iface(1, NetworkCategory::Private, "192.0.2.5"),
                iface(2, NetworkCategory::Domain, "198.51.100.5"),
            ],
            Duration::from_millis(20),
            Duration::from_secs(60),
        );
        let record = ServiceRecord::new(ServiceId::generate(), "PC-1", ALL_V4, 8740);
        let advertiser = Advertiser::start(&setup, record);
        assert_eq!(advertiser.status().interfaces, Some(2));
        *told.lock().unwrap() = AnnounceProgress::Sent;
        wait_until("advertising", || {
            advertiser.status().state == AdvertiseState::Advertising
        });
        assert_eq!(advertiser.status().interfaces, Some(2));
        advertiser.stop();
    }

    /// An error or the end of the daemon fails the advertisement (with the
    /// reason), withdraws it, and the next check makes it anew.
    #[test]
    fn an_error_or_the_end_of_the_daemon_fails_and_the_advertisement_is_made_anew() {
        let (setup, log, told) =
            scripted_setup(Duration::from_millis(300), Duration::from_secs(60));
        *told.lock().unwrap() = AnnounceProgress::Sent;
        let record = ServiceRecord::new(ServiceId::generate(), "PC-1", ALL_V4, 8740);
        let changes = Arc::new(watch::channel(0u64).0);
        let advertiser = Advertiser::start_notifying(&setup, record, Arc::clone(&changes));
        assert_eq!(advertiser.status().state, AdvertiseState::Advertising);
        let base = *changes.borrow();

        *told.lock().unwrap() = AnnounceProgress::Failed("the mDNS daemon stopped".into());
        wait_until("failed is told", || *changes.borrow() > base);
        let failed = advertiser.status();
        assert_eq!(failed.state, AdvertiseState::Failed);
        assert_eq!(failed.message.as_deref(), Some("the mDNS daemon stopped"));
        assert_eq!(log.lock().unwrap()[..2], ["announce", "withdraw"]);

        *told.lock().unwrap() = AnnounceProgress::Sent;
        wait_until("made anew", || {
            advertiser.status().state == AdvertiseState::Advertising
        });
        assert_eq!(announces(&log), 2);
        advertiser.stop();
    }
}
