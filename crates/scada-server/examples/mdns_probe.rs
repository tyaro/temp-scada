//! 段階 2 D0: mDNS の広告と探索をこの PC で試す使い捨ての example。
//!
//! 本体には入れない（D1 で入れる）。使い方:
//!   mdns_probe advertise [--seconds N] [--host NAME]   `_scada-server._tcp.local.` を広告する
//!   mdns_probe browse [--seconds N]                    候補を 1 行ずつ出す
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
            eprintln!("使い方: mdns_probe advertise|browse|resolve [--seconds N]");
            std::process::exit(2);
        }
    }
    let _ = daemon.shutdown();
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
