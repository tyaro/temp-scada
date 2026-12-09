//! 段階 2 D0: mDNS の広告と探索をこの PC で試す example（D1 で `server` を足した）。
//!
//! 使い方:
//!   mdns_probe server [--seconds N] [--port P]         D1 の本体の広告（網の種類で口を選ぶ）を、
//!                                                      TCP を待ち受けずに動かす。口の一覧と選んだ結果を出す
//!   mdns_probe advertise [--seconds N] [--host NAME]   `_scada-server._tcp.local.` を全部の口に広告する（D0）
//!   mdns_probe browse [--seconds N]                    候補を 1 行ずつ出す
//!   mdns_probe discover [--seconds N]                  D2 の端末の探索（網の種類で口を選び、候補の
//!                                                      アドレスを選んで URL を作る）。変わるたびに候補を出す
//!   mdns_probe resolve <ホスト名.local.> [--seconds N]  名前から A/AAAA を問う（OS 側の広告の確認用）
//! 結果は docs/project/mdns-probe-d0.md。

use mdns_sd::{HostnameResolutionEvent, ServiceDaemon, ServiceEvent, ServiceInfo};
use std::time::{Duration, Instant};

const SERVICE_TYPE: &str = "_scada-server._tcp.local.";
const PORT: u16 = 8740;

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let seconds: Option<u64> = flag(&args, "--seconds").and_then(|s| s.parse().ok());
    let deadline = seconds.map(|s| Instant::now() + Duration::from_secs(s));
    if args.first().map(String::as_str) == Some("server") {
        // 本体の広告は自分の daemon を作る（口を選んで）。全部の口の daemon は作らない。
        server(&args, deadline);
        return;
    }
    if args.first().map(String::as_str) == Some("discover") {
        // 本体の探索も自分の daemon を作る（口を選んで）。
        discover(deadline.unwrap_or_else(|| Instant::now() + Duration::from_secs(10)));
        return;
    }
    let daemon = ServiceDaemon::new().expect("mDNS の daemon を起動できない（5353 を開けない？）");
    match args.first().map(String::as_str) {
        Some("advertise") => advertise(&daemon, &args, deadline),
        Some("browse") => browse(
            &daemon,
            deadline.unwrap_or_else(|| Instant::now() + Duration::from_secs(10)),
        ),
        Some("resolve") => {
            let host = args.get(1).expect("resolve <ホスト名.local.>").clone();
            resolve(
                &daemon,
                &host,
                deadline.unwrap_or_else(|| Instant::now() + Duration::from_secs(5)),
            );
        }
        _ => {
            eprintln!("使い方: mdns_probe server|discover|advertise|browse|resolve [--seconds N]");
            std::process::exit(2);
        }
    }
    let _ = daemon.shutdown();
}

/// D1 の本体の広告（`Advertiser`）を、この PC の網の種類の見分けと mDNS で動かす。
/// TCP は待ち受けない（防火壁の受信の許可を問われないように）。`0.0.0.0` で待ち受ける
/// server として広告し、口の一覧・選んだ結果・広告の状態を出す。
fn server(args: &[String], deadline: Option<Instant>) {
    use scada_server::{select_interfaces, AdvertiseSetup, Advertiser, ServiceId, ServiceRecord};
    use std::net::{IpAddr, Ipv4Addr};
    let port: u16 = flag(args, "--port")
        .and_then(|p| p.parse().ok())
        .unwrap_or(PORT);
    let mut setup = AdvertiseSetup::platform();
    setup.interval = Duration::from_secs(2);
    let listen = IpAddr::V4(Ipv4Addr::UNSPECIFIED);
    match setup.kinds.interfaces() {
        Ok(list) => {
            for i in &list {
                println!(
                    "interface: index={} category={:?} loopback={} virtual={} addrs={}",
                    i.index,
                    i.category,
                    i.loopback,
                    i.virtual_adapter,
                    i.addrs.len()
                );
            }
            let chosen = match select_interfaces(&list, listen) {
                scada_server::Selection::Advertise(c) => {
                    format!("{:?}", c.iter().map(|i| i.index).collect::<Vec<_>>())
                }
                other => format!("{other:?}"),
            };
            println!("selection: {chosen}");
        }
        Err(e) => println!("interfaces: unknown ({e})"),
    }
    let service_id = ServiceId::generate();
    let record = ServiceRecord::new(service_id, &setup.name, listen, port);
    println!("server: serviceId={service_id} port={port}");
    let advertiser = Advertiser::start(&setup, record);
    let mut last = None;
    let end = deadline.unwrap_or_else(|| Instant::now() + Duration::from_secs(30));
    while Instant::now() < end {
        let status = advertiser.status();
        if last.as_ref() != Some(&status) {
            println!("status: {status:?}");
            last = Some(status);
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    advertiser.stop();
    println!("stopped (withdrawn)");
}

fn advertise(daemon: &ServiceDaemon, args: &[String], deadline: Option<Instant>) {
    let host = flag(args, "--host").unwrap_or_else(|| "scada-probe.local.".to_string());
    let props = [
        ("serviceId", "d0-probe-0000"),
        ("name", "scada-server-probe"),
        ("version", "0"),
    ];
    // アドレスは空にして、daemon に全部の口から自動で拾わせる（口の選び方を観察するため）。
    let info = ServiceInfo::new(
        SERVICE_TYPE,
        "scada-server-probe",
        &host,
        "",
        PORT,
        &props[..],
    )
    .expect("ServiceInfo")
    .enable_addr_auto();
    daemon.register(info).expect("register");
    println!("advertise: {SERVICE_TYPE} host={host} port={PORT}");
    if let Ok(mon) = daemon.monitor() {
        loop {
            if deadline.is_some_and(|d| Instant::now() >= d) {
                break;
            }
            if let Ok(ev) = mon.recv_timeout(Duration::from_millis(500)) {
                println!("daemon: {ev:?}");
            }
        }
    }
}

fn browse(daemon: &ServiceDaemon, deadline: Instant) {
    let rx = daemon.browse(SERVICE_TYPE).expect("browse");
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(ServiceEvent::ServiceResolved(r)) => {
                let mut addrs: Vec<String> =
                    r.get_addresses().iter().map(|a| format!("{a:?}")).collect();
                addrs.sort();
                let txt: Vec<String> = r
                    .get_properties()
                    .iter()
                    .map(|p| format!("{}={}", p.key(), p.val_str()))
                    .collect();
                println!(
                    "found: name={} host={} port={} addrs=[{}] txt=[{}]",
                    r.get_fullname(),
                    r.get_hostname(),
                    r.get_port(),
                    addrs.join(", "),
                    txt.join(", ")
                );
            }
            Ok(ServiceEvent::ServiceRemoved(_, n)) => println!("removed: {n}"),
            Ok(_) => {}
            Err(_) => break,
        }
    }
}

fn resolve(daemon: &ServiceDaemon, host: &str, deadline: Instant) {
    let ms = deadline
        .saturating_duration_since(Instant::now())
        .as_millis() as u64;
    let rx = daemon
        .resolve_hostname(host, Some(ms))
        .expect("resolve_hostname");
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(HostnameResolutionEvent::AddressesFound(h, a)) => {
                let mut v: Vec<String> = a.iter().map(|x| format!("{x:?}")).collect();
                v.sort();
                println!("resolved: {h} -> [{}]", v.join(", "));
            }
            Ok(HostnameResolutionEvent::SearchTimeout(h)) => {
                println!("timeout: {h}");
                break;
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
}

/// D2 の端末の探索（`Discovery`）を、この PC の網の種類の見分けと mDNS で動かす。
/// 選んだ口の数・状態と、候補（TXT・選んだ順のアドレス・URL・印）が変わるたびに出す。
fn discover(deadline: Instant) {
    use scada_server::{
        mdns_browse_starter, platform_network_kinds, Discovery, DISCOVERY_IDLE_STOP,
        DISCOVERY_RECHECK,
    };
    let kinds = platform_network_kinds();
    let discovery = Discovery::start(
        kinds,
        &mdns_browse_starter(),
        DISCOVERY_IDLE_STOP,
        DISCOVERY_RECHECK,
    );
    let mut last = None;
    while Instant::now() < deadline {
        let snapshot = discovery.snapshot();
        if last.as_ref() != Some(&snapshot) {
            println!(
                "state={:?} interfaces={:?} message={:?} candidates={}",
                snapshot.state,
                snapshot.interfaces,
                snapshot.message,
                snapshot.candidates.len()
            );
            for c in &snapshot.candidates {
                let addrs: Vec<String> = c.addresses.iter().map(|a| a.to_string()).collect();
                println!(
                    "  candidate: name={:?} serviceId={:?} version={:?} proto={:?} supported={} duplicate={} port={} url={:?} addrs=[{}]",
                    c.name,
                    c.service_id,
                    c.version,
                    c.proto,
                    c.supported,
                    c.duplicate,
                    c.port,
                    c.url,
                    addrs.join(", ")
                );
            }
            last = Some(snapshot);
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    discovery.stop();
}
