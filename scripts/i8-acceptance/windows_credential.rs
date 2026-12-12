use super::*;

struct Temporary(keyring::Entry, String);

impl Drop for Temporary {
    fn drop(&mut self) {
        if self.0.delete_credential().is_err() {
            eprintln!("Windows test credential deletion failed");
        }
    }
}

fn stage(core: &ServerCore, draft: &str, secret: &str) -> Temporary {
    use keyring::{Entry, Error::NoEntry};
    let path = core.profile().dir().join("scada-identity.json");
    std::io::Write::write_all(
        &mut std::fs::File::create_new(&path).unwrap(),
        draft.as_bytes(),
    )
    .unwrap();
    let account = format!("{}/{}", core.service_id(), sha256_hex(draft.as_bytes()));
    let open = || Entry::new("temp-scada-identity", &account).unwrap();
    let entry = open();
    assert!(
        matches!(entry.get_password(), Err(NoEntry)),
        "expected an unused test account"
    );
    eprintln!("Disposable Windows test account: {account}");
    assert!(
        entry.set_password(secret).is_ok(),
        "could not store test credential"
    );
    Temporary(entry, account)
}

fn cleanup(guard: Temporary) {
    let check = keyring::Entry::new("temp-scada-identity", &guard.1).unwrap();
    drop(guard);
    assert!(
        matches!(check.get_password(), Err(keyring::Error::NoEntry)),
        "check Windows test credential cleanup"
    );
}

pub(super) async fn install_windows_fixture(
    core: &ServerCore,
    auth: &scada_host::auth_phase::AuthHost,
    draft: &str,
    secret: &str,
) {
    let guard = stage(core, draft, secret);
    let result = scada_host::shared_identity::install(core, Some(auth)).await;
    cleanup(guard);
    result.unwrap();
}

// The parent owns the only credential. Each child must load it through
// the normal startup path, with no app secret or session passed to it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "temporarily writes one disposable Windows credential across two SCADA starts"]
async fn restart() {
    let _ = tokio_rustls::rustls::crypto::aws_lc_rs::default_provider().install_default();
    let plant = Plant::new().await;
    let (draft, secret, issuer_task) = registration(&plant, None).await;
    let uid = plant
        .server
        .as_ref()
        .unwrap()
        .issuer
        .account("op1")
        .await
        .account_uid
        .unwrap()
        .to_string();
    let root = tempfile::Builder::new()
        .prefix("i8-restart-")
        .tempdir()
        .unwrap();
    let core =
        ServerCore::start(scada_server::ServerConfig::new(root.path().join("server"))).unwrap();
    let id = core.service_id().to_string();
    let guard = stage(&core, &draft, &secret);
    drop(secret);
    core.stop();
    for phase in ["start", "restart"] {
        child(root.path(), &id, &uid, phase).await;
    }
    cleanup(guard);
    child(root.path(), &id, &uid, "removed").await;
    issuer_task.abort();
    plant.shutdown().await;
    root.close().unwrap();
}

async fn child(root: &std::path::Path, id: &str, uid: &str, phase: &str) {
    let mut command = tokio::process::Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "--ignored",
            "--nocapture",
            "windows_credential::startup",
        ])
        .env("I8_RESTART_ROOT", root)
        .env("I8_RESTART_ID", id)
        .env("I8_RESTART_UID", uid)
        .env("I8_RESTART_PHASE", phase)
        .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(45), command.output())
        .await
        .expect("startup timed out")
        .unwrap();
    // Report only the failing source location, never the child diagnostic text.
    let stderr = String::from_utf8_lossy(&output.stderr);
    let location = stderr
        .lines()
        .find_map(|line| line.split_once("panicked at "))
        .and_then(|(_, tail)| tail.split_whitespace().next())
        .filter(|loc| loc.starts_with("src") && loc.ends_with(':'))
        .unwrap_or("unknown");
    assert!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "SCADA child failed: {phase} at {location}"
    );
    eprintln!("PASS SCADA child {phase}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "only launched by the Windows restart test"]
async fn startup() {
    let _ = tokio_rustls::rustls::crypto::aws_lc_rs::default_provider().install_default();
    let root = std::path::PathBuf::from(std::env::var_os("I8_RESTART_ROOT").unwrap());
    assert_eq!(root.parent().unwrap(), std::env::temp_dir());
    assert!(root
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("i8-restart-"));
    let auth = scada_host::auth_phase::AuthHost::start(&root)
        .await
        .unwrap();
    let core = ServerCore::start(scada_server::ServerConfig::new(root.join("server"))).unwrap();
    assert_eq!(
        core.service_id().to_string(),
        std::env::var("I8_RESTART_ID").unwrap()
    );
    let result = scada_host::shared_identity::install(&core, Some(&auth)).await;
    let removed = std::env::var("I8_RESTART_PHASE").unwrap() == "removed";
    assert_eq!(result.is_err(), removed);
    let (listener, client, id) = terminal(&core, None).await;
    let subscription = client.subscribe().await.unwrap();
    let login = client.desktop_login("op1", "op1-password-1").await;
    if removed {
        assert!(login.is_err());
    } else {
        let person = client.desktop_check(&login.unwrap()).await.unwrap();
        assert_eq!(
            person.sub.to_string(),
            std::env::var("I8_RESTART_UID").unwrap()
        );
    }
    core.revoke_terminal(id).unwrap();
    drop((subscription, listener));
    core.stop();
}
