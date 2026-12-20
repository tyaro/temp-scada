use super::*;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const CHILD_ROOT: &str = "SCADA_TEST_RECLAIM_ROOT";
const CHILD_ID: &str = "SCADA_TEST_RECLAIM_ID";

#[test]
#[ignore = "subprocess holding a generation read lease"]
fn paused_reader() {
    let root = PathBuf::from(std::env::var_os(CHILD_ROOT).unwrap());
    let id = uuid::Uuid::parse_str(&std::env::var(CHILD_ID).unwrap()).unwrap();
    let _lease = GenerationLease::acquire(&root, id).unwrap();
    fs::write(root.join("reader-ready"), []).unwrap();
    std::io::stdin().read_line(&mut String::new()).unwrap();
}

#[test]
#[ignore = "subprocess interrupted during actual deletion"]
fn paused_cleaner() {
    let day = PathBuf::from(std::env::var_os("SCADA_TEST_PAUSE_CLEANUP_IN").unwrap());
    let root = day.parent().unwrap().parent().unwrap();
    retention::cleanup_day(
        root,
        &day,
        LocalDate::from_epoch_ms(86_400_000, 0),
        u64::MAX,
    )
    .unwrap();
}

#[tokio::test]
async fn retirement_age_leases_and_interrupted_cleanup_preserve_recovery() {
    let (f, req, _, _) = completed_day(200);
    let scope = f.stage.join("namespace");
    let parent = scope.join("19700102-0");
    let prepare = || seal::prepare(&f.source, &f.stage, &parent, req.clone(), "desired:1");
    let owner = serde_json::json!({"ownerEpoch":1});
    let publish = || async {
        prepare()
            .await
            .unwrap()
            .publish(&owner, |write| write())
            .unwrap()
    };
    let resume = || {
        seal::resume(
            &f.source,
            &parent,
            req.clone(),
            "desired:1",
            &owner,
            |check| check(),
        )
    };
    let first = publish().await;
    let first_dir = first.path().to_owned();
    let id = first_dir.file_name().unwrap().to_str().unwrap();
    let (reading, watermark) = resume().await.unwrap().unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "committed_day::tests::reclamation::paused_reader",
            "--ignored",
        ])
        .env(CHILD_ROOT, &parent)
        .env(CHILD_ID, id)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while !parent.join("reader-ready").exists() {
        assert!(child.try_wait().unwrap().is_none() && Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let previous = publish().await;
    let current = publish().await;
    let pointer = parent.join("published.json");
    let original = fs::read(&pointer).unwrap();
    let marker = parent.join(format!("retired-{id}.json"));
    let record: serde_json::Value = serde_json::from_slice(&fs::read(&marker).unwrap()).unwrap();
    let due = record["retired_ms"].as_u64().unwrap() + retention::DAY_MS;
    let check = |now| retention::cleanup_day(&f.stage, &parent, req.date, now);
    drop(first);
    check(due).unwrap();
    assert_eq!(
        c::read_day(reading.path(), req.date)
            .await
            .unwrap()
            .commit_limit,
        watermark
    );
    drop(reading);
    check(due).unwrap();
    assert!(first_dir.exists()); // still leased by the second process
    child.kill().unwrap();
    child.wait().unwrap();
    check(due - 1).unwrap();
    assert!(first_dir.exists());
    // The staging guard excludes cleanup even for a different generation.
    let pending = prepare().await.unwrap();
    assert!(check(due).is_err());
    drop(pending);
    let unknown = parent.join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&unknown).unwrap();
    let filename = "19700102-001.sqlite3";
    // If the fallback no longer matches its sealed bytes, keep every older copy.
    let backup = fs::read(previous.path().join(filename)).unwrap();
    fs::write(previous.path().join(filename), b"incomplete recovery file").unwrap();
    assert!(check(due).is_err());
    assert!(first_dir.is_dir());
    fs::write(previous.path().join(filename), backup).unwrap();
    fs::write(first_dir.join("unrecognized"), []).unwrap();
    check(due).unwrap();
    assert!(first_dir.is_dir());
    fs::remove_file(first_dir.join("unrecognized")).unwrap();
    check(due).unwrap();
    assert!(!first_dir.exists() && !marker.exists());
    assert!(unknown.exists() && previous.path().exists() && current.path().exists());
    check(due).unwrap();
    assert_eq!(fs::read(&pointer).unwrap(), original);
    let (reopened, n) = resume().await.unwrap().unwrap();
    assert_eq!((reopened.path(), n), (current.path(), watermark));
    drop(reopened);
    // Leave the on-disk state of an interrupted cleanup after quarantine and
    // a single unlink. The normal scheduled sweep must finish it on restart.
    let previous_path = previous.path().to_owned();
    drop(previous);
    let newest = publish().await;
    let id = previous_path.file_name().unwrap().to_str().unwrap();
    let marker = parent.join(format!("retired-{id}.json"));
    let mut record: serde_json::Value =
        serde_json::from_slice(&fs::read(&marker).unwrap()).unwrap();
    record["retired_ms"] = 1.into();
    fs::write(&marker, serde_json::to_vec(&record).unwrap()).unwrap();
    let quarantine = parent.join(format!("removing-{id}"));
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "committed_day::tests::reclamation::paused_cleaner",
            "--ignored",
        ])
        .env("SCADA_TEST_PAUSE_CLEANUP_IN", &parent)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while !parent.join("cleanup-paused").exists() {
        assert!(child.try_wait().unwrap().is_none() && Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!previous_path.exists());
    assert_eq!(fs::read_dir(&quarantine).unwrap().count(), 2);
    assert!(prepare().await.is_err());
    child.kill().unwrap();
    child.wait().unwrap();
    let scope_settings = schedule::Schedule::parse(
        r#"{"projectId":"p","planId":"desired:1","firstDay":"19700102","utcOffsetMinutes":0}"#,
    )
    .unwrap();
    let (stop, rx) = tokio::sync::watch::channel(true);
    retention::sweep(&f.stage, &scope, &scope_settings, &rx).unwrap();
    assert!(quarantine.exists());
    stop.send_replace(false);
    let intent = parent.join(format!("removal-{id}.json"));
    let ticket = fs::read(&intent).unwrap();
    fs::write(&intent, b"unrelated deletion").unwrap();
    retention::sweep(&f.stage, &scope, &scope_settings, &rx).unwrap();
    assert!(quarantine.is_dir() && marker.is_file());
    fs::write(&intent, ticket).unwrap();
    for _ in 0..2 {
        retention::sweep(&f.stage, &scope, &scope_settings, &rx).unwrap();
    }
    assert!(!quarantine.exists() && !marker.exists());
    assert!(current.path().is_dir() && unknown.is_dir());
    let (lease, n) = resume().await.unwrap().unwrap();
    assert_eq!((lease.path(), n), (newest.path(), watermark));
    assert_eq!(
        f.db()
            .query_row("PRAGMA integrity_check", [], |row| row.get::<_, String>(0))
            .unwrap(),
        "ok"
    );
    drop((lease, current, newest));
    f.finish();
}
