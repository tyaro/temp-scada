//! Pair over the VM switch. Only the comparison number, ids and pin cross
//! PowerShell Direct. The registered terminal key stays in Windows on MSI.
use super::*;
use scada_server::{
    ConnectionSetting, KeyName, LanListen, LanListener, NewRegistration, PairingClock,
    PairingStorage, TerminalKeyStore, TerminalPairing, WindowsTerminalKeys,
};
use std::net::Ipv4Addr;

fn input() -> String {
    let mut line = String::new();
    assert!(std::io::stdin().read_line(&mut line).unwrap() > 0);
    line.trim().to_string()
}
fn emit(s: String) {
    println!("{s}");
    std::io::stdout().flush().unwrap()
}
fn name(run: &str) -> String {
    assert!(run.len() == 32 && run.bytes().all(|b| b.is_ascii_hexdigit()));
    format!("I8-MSI-{}", &run[..12])
}
pub(super) async fn run(mode: &str) {
    let _ = tokio_rustls::rustls::crypto::aws_lc_rs::default_provider().install_default();
    let args: Vec<_> = std::env::args().collect();
    let run = &args[2];
    let label = name(run);
    let ip: Ipv4Addr = args[3].parse().unwrap();
    let host: Ipv4Addr = args[4].parse().unwrap();
    assert!(ip.is_private() && host.is_private() && ip != host);
    let url = format!("https://{ip}:18735");
    let msi = std::env::var("COMPUTERNAME").unwrap().to_uppercase() == "MSI-A13";
    if matches!(mode, "peer" | "forget") {
        assert!(msi);
        let base = std::env::current_dir()
            .unwrap()
            .join("target")
            .join(format!("i8-peer-{run}"));
        let profile = base.join("temp-scada");
        if mode == "forget" {
            let ConnectionSetting::Shared {
                service_id,
                terminal_id: Some(tid),
                url: stored,
                ..
            } = scada_server::load_connection_setting(&profile).unwrap()
            else {
                panic!()
            };
            assert_eq!(stored, url);
            assert_eq!(tid.to_string(), args[5]);
            let key = KeyName::new(service_id, tid);
            WindowsTerminalKeys.delete(&key).unwrap();
            assert!(WindowsTerminalKeys.get(&key).unwrap().is_none());
            println!("PASS terminal key absent");
            return;
        }
        fs::create_dir(&base).unwrap();
        fs::write(
            base.join("I8-runtime.project.json"),
            if args.get(7).is_some_and(|v| v == "mixed") {
                runtime_guest::mixed_project()
            } else if args.get(7).is_some_and(|v| v == "active") {
                runtime_guest::active_peer_project()
            } else {
                runtime_guest::project()
            },
        )
        .unwrap();
        let clock: PairingClock = Arc::new(std::time::Instant::now);
        let mut pair = TerminalPairing::start(&url, &label, clock()).await.unwrap();
        assert_eq!(pair.service_id().to_string(), args[5]);
        let pin = args[6].parse().unwrap();
        emit(format!("PAIR {}", pair.view(clock()).number));
        assert_eq!(input(), "confirm");
        let mut answer = pair.confirm(&clock).await;
        while answer.is_none() && pair.is_open() {
            tokio::time::sleep(Duration::from_millis(200)).await;
            answer = pair.poll(&clock).await;
        }
        let registration = answer.unwrap();
        let tid = registration.terminal_id;
        let service_id = pair.service_id();
        let key = KeyName::new(service_id, tid);
        assert!(WindowsTerminalKeys.get(&key).unwrap().is_none());
        PairingStorage::new(profile, Arc::new(WindowsTerminalKeys))
            .store(&NewRegistration {
                url,
                service_id,
                certificate_fingerprint: Some(pin),
                registration,
            })
            .await
            .unwrap();
        assert_eq!(
            WindowsTerminalKeys.get(&key).unwrap().unwrap().terminal_id,
            tid
        );
        emit(format!("STORED {tid}"));
        return;
    }
    assert!(!msi);
    assert_eq!(std::env::current_dir().unwrap(), Path::new(BUNDLE));
    let root = scada_host::local_data_dir().unwrap();
    assert_eq!(
        fs::read(root.join("I8-runtime.project.json")).unwrap(),
        runtime_guest::project().as_bytes()
    );
    let state = Path::new(BUNDLE).join(format!("i8-{run}.json"));
    let viewer = args.get(5).is_some_and(|a| a == "viewer");
    let backup = state.with_extension("identity");
    if mode == "audit" {
        assert_eq!(viewer, backup.exists());
        if args.get(5).is_some_and(|a| a == "reconnect") {
            let seq = runtime_guest::audit(&label, true).await;
            println!("PASS reconnect ack {seq}");
        } else if args.get(5).is_some_and(|a| a == "mixed") {
            runtime_guest::audit_mixed(&label).await;
        } else if args.get(5).is_some_and(|a| a == "dual" || a == "active") {
            runtime_guest::audit_dual(&label, args[5] == "active").await;
        } else {
            runtime_guest::audit(&label, viewer).await;
        }
        return;
    }
    let core = ServerCore::start(scada_server::ServerConfig::new(root.join("server"))).unwrap();
    let bind = LanListen {
        enabled: true,
        address: ip.into(),
        port: 18735,
    };
    if mode == "undo" {
        let marker: Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
        assert_eq!(marker["service"], core.service_id().to_string());
        let before: LanListen = serde_json::from_value(marker["before"].clone()).unwrap();
        assert!(!before.enabled);
        let entries = core.terminals().unwrap();
        let mut items = entries.iter().filter(|t| t.name == label);
        if let Some(t) = items.next() {
            assert!(items.next().is_none());
            if backup.exists() {
                viewer_setting(&core, &backup, t.id, true);
                println!("PASS viewer policy restored and temporary credential absent");
            }
            if t.revoked_at_ms.is_none() {
                core.revoke_terminal(t.id).unwrap();
            }
            assert!(core
                .terminals()
                .unwrap()
                .iter()
                .any(|r| r.id == t.id && r.revoked_at_ms.is_some()));
            println!("REVOKED {}", t.id);
        }
        if core.lan_listen().unwrap() == bind {
            core.set_lan_listen(before).unwrap();
        }
        assert_eq!(core.lan_listen().unwrap(), before);
        core.stop();
        fs::remove_file(state).unwrap();
        println!("PASS listener restored");
        return;
    }
    assert_eq!(mode, "serve");
    let before = core.lan_listen().unwrap();
    assert!(!before.enabled);
    assert!(core
        .terminals()
        .unwrap()
        .iter()
        .all(|t| t.revoked_at_ms.is_some()));
    fs::File::create_new(state)
        .unwrap()
        .write_all(
            json!({"service":core.service_id(),"before":before})
                .to_string()
                .as_bytes(),
        )
        .unwrap();
    let pin = core.set_lan_listen(bind).unwrap().unwrap();
    let listener = LanListener::bind(&core).await.unwrap();
    emit(format!("READY {} {pin}", core.service_id()));
    let number = input();
    let waiting = core.pairings().unwrap();
    assert_eq!(waiting.len(), 1);
    let p = &waiting[0];
    assert_eq!(p.peer, host);
    assert_eq!(p.terminal_name, label);
    assert_eq!(p.number, number);
    core.approve_pairing(p.pairing_id).unwrap();
    emit("APPROVED".into());
    let tid = input();
    assert!(core
        .terminals()
        .unwrap()
        .iter()
        .any(|t| t.name == label && t.id.to_string() == tid && t.revoked_at_ms.is_none()));
    drop(listener);
    if viewer {
        let entry = core
            .terminals()
            .unwrap()
            .into_iter()
            .find(|t| t.id.to_string() == tid)
            .unwrap();
        viewer_setting(&core, &backup, entry.id, false);
    }
    core.stop();
    emit("PASS pairing".into());
}

// Enrollment is bound to its exact JSON bytes. Keep the original credential
// intact and use the product verifier for both versions before switching.
fn viewer_setting(core: &ServerCore, backup: &Path, id: scada_server::TerminalId, restore: bool) {
    let path = core.profile().dir().join("scada-identity.json");
    let before = fs::read_to_string(if restore { backup } else { &path }).unwrap();
    let mut value: Value = serde_json::from_str(&before).unwrap();
    assert_eq!(value["origin"], HUB);
    assert_eq!(value["issuer"], ISS);
    assert_eq!(value["audience"], format!("scada:{ISS}"));
    assert_eq!(value["viewerTerminals"], json!([]));
    let preview = |draft: &str| {
        serde_json::to_value(
            scada_host::shared_identity::preview(
                core.service_id(),
                &core.terminals().unwrap(),
                draft,
                TLS,
                KEY,
            )
            .unwrap(),
        )
        .unwrap()
    };
    let original = preview(&before);
    assert_eq!(field(&original, "json"), before);
    value["viewerTerminals"] = json!([id]);
    let allowed = preview(&value.to_string());
    let after = field(&allowed, "json");
    let credential =
        |v: &Value| keyring::Entry::new("temp-scada-identity", &field(v, "account")).unwrap();
    let secret = credential(&original).get_password().unwrap();
    let temp = credential(&allowed);
    let write = |expected: &str, next: &str| {
        let staging = path.with_extension(format!("{id}.tmp"));
        fs::File::create_new(&staging)
            .unwrap()
            .write_all(next.as_bytes())
            .unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), expected);
        fs::rename(staging, &path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), next);
    };
    if restore {
        if fs::read_to_string(&path).unwrap() == after {
            write(&after, &before);
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
        if let Ok(current) = temp.get_password() {
            assert!(current == secret);
            temp.delete_credential().unwrap();
        }
        assert!(matches!(temp.get_password(), Err(keyring::Error::NoEntry)));
        fs::remove_file(backup).unwrap();
    } else {
        assert!(matches!(temp.get_password(), Err(keyring::Error::NoEntry)));
        fs::File::create_new(backup)
            .unwrap()
            .write_all(before.as_bytes())
            .unwrap();
        temp.set_password(&secret).unwrap();
        assert!(temp.get_password().unwrap() == secret);
        write(&before, &after);
    }
}
