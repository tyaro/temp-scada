use super::*;
use std::{
    io::ErrorKind,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const CHILD_ROOT: &str = "SCADA_TEST_DAY_WRITER_ROOT";

fn request(date: LocalDate) -> Request {
    Request {
        date,
        ..Fixture::request()
    }
}

#[tokio::test]
#[ignore = "subprocess for the writer recovery test"]
async fn paused_writer() {
    let root = PathBuf::from(std::env::var_os(CHILD_ROOT).unwrap());
    let output = root.join("writer-recovery");
    let candidate = seal::prepare(
        &root.join("historian"),
        &output,
        &output.join("day"),
        request(LocalDate::from_epoch_ms(86_400_000, 0)),
        "desired:1",
    )
    .await
    .unwrap();
    let _lease = candidate
        .publish(&serde_json::json!({"ownerEpoch":1}), |switch| {
            let error = switch().unwrap_err();
            assert!(matches!(
                error.downcast_ref::<h::StoreError>(),
                Some(h::StoreError::Busy)
            ));
            // The immutable generation is durable. Pause before switching the pointer.
            fs::write(root.join("child-ready"), [])?;
            // EOF releases the child if the test runner exits unexpectedly.
            std::io::stdin().read_line(&mut String::new())?;
            Err("parent did not terminate child".into())
        })
        .unwrap();
}

pub(super) async fn check_writer_recovery(
    f: &Fixture,
    date: LocalDate,
    owner: &serde_json::Value,
    limit: u64,
) {
    let output = f.root.join("writer-recovery");
    let day = output.join("day");
    let prepare = || seal::prepare(&f.source, &output, &day, request(date), "desired:1");
    let dir = prepare()
        .await
        .unwrap()
        .publish(owner, |write| write())
        .unwrap();
    let pointer = day.join("published.json");
    let original = fs::read(&pointer).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "committed_day::tests::crash::paused_writer",
            "--ignored",
        ])
        .env(CHILD_ROOT, &f.root)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while !f.root.join("child-ready").exists() {
        assert!(
            child.try_wait().unwrap().is_none(),
            "writer exited before publication"
        );
        assert!(
            Instant::now() < deadline,
            "writer never reached publication"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let other_day = output.join("another-day");
    let result = seal::prepare(&f.source, &output, &other_day, request(date), "desired:1").await;
    let error = result.err().expect("second writer acquired the root");
    assert_eq!(
        error.downcast_ref::<std::io::Error>().unwrap().kind(),
        ErrorKind::WouldBlock
    );
    assert!(!other_day.exists());
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
    assert_eq!(fs::read(&pointer).unwrap(), original);
    assert_eq!(
        seal::resume(
            &f.source,
            &day,
            request(date),
            "desired:1",
            owner,
            |verify| verify()
        )
        .await
        .unwrap()
        .map(|(lease, n)| (lease.path().to_owned(), n)),
        Some((dir.path().to_owned(), limit))
    );
    // A new writer can acquire the same lock after OS process teardown.
    let published = prepare()
        .await
        .unwrap()
        .publish(owner, |write| write())
        .unwrap();
    assert_ne!(published.path(), dir.path());
    assert_eq!(
        seal::resume(
            &f.source,
            &day,
            request(date),
            "desired:1",
            owner,
            |verify| verify()
        )
        .await
        .unwrap()
        .map(|(lease, n)| (lease.path().to_owned(), n)),
        Some((published.path().to_owned(), limit))
    );
}
