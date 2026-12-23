use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use scada_server::ErrorCode;
use serde_json::json;

use super::*;

fn set(id: AlarmTextsId, name: &str) -> AlarmTextsSet {
    serde_json::from_value(json!({
        "id": id, "hubId": "hub",
        "definitions": { "projectId": "p", "revision": 1, "hash": "h" },
        "texts": { "a1": { "en": { "name": name } } },
    }))
    .expect("a set")
}

fn version(id: AlarmTextsId) -> Option<AlarmTextsVersion> {
    Some(AlarmTextsVersion { id })
}

/// The name shown for a mirror of the definitions `hash`.
fn shown(copy: &AlarmTextsCopy, hash: &str) -> Option<String> {
    let applied = serde_json::from_value(json!({
        "project_id": "p", "revision": 1, "hash": hash, "applied_at_ms": 1
    }))
    .expect("applied");
    copy.shown(Some("hub"), Some(&applied))
        .and_then(|texts| texts["a1"]["en"].name.clone())
}

#[test]
fn only_the_version_named_last_is_shown() {
    let (a, b) = (AlarmTextsId::generate(), AlarmTextsId::generate());
    let copy = AlarmTextsCopy::default();
    copy.name(version(a));
    assert!(copy.keep(Some(set(a, "A"))));
    assert_eq!(shown(&copy, "h").as_deref(), Some("A"));
    assert_eq!(shown(&copy, "other"), None, "other definitions");

    // Named again (a reconnect): kept.
    copy.name(version(a));
    assert_eq!(shown(&copy, "h").as_deref(), Some("A"));

    // B named: A is not shown any more, and a late A is dropped.
    copy.name(version(b));
    assert_eq!(shown(&copy, "h"), None);
    assert!(!copy.keep(Some(set(a, "A"))));
    assert!(copy.keep(Some(set(b, "B"))));
    assert!(!copy.keep(Some(set(a, "A"))));
    assert_eq!(shown(&copy, "h").as_deref(), Some("B"));

    // None named: gone, and a late B does not come back.
    copy.name(None);
    assert_eq!(shown(&copy, "h"), None);
    assert!(!copy.keep(Some(set(b, "B"))));
    assert!(!copy.wanted());
}

#[tokio::test]
async fn a_failed_or_other_answer_is_read_again_and_a_new_name_does_not_wait() {
    let (a, b) = (AlarmTextsId::generate(), AlarmTextsId::generate());
    let copy = Arc::new(AlarmTextsCopy::default());
    let (told, mut kept) = tokio::sync::mpsc::unbounded_channel();
    let reads = Arc::new(AtomicUsize::new(0));
    let task = tokio::spawn({
        let (copy, reads) = (copy.clone(), reads.clone());
        async move {
            let short = Duration::from_millis(1);
            let read = || {
                let n = reads.fetch_add(1, Ordering::SeqCst);
                async move {
                    match n {
                        0 => Err(ServerError::new(ErrorCode::Unreachable, "x")),
                        // Newer than the name.
                        1 => Ok(Some(set(b, "B"))),
                        2 => Ok(Some(set(a, "A"))),
                        // B is named while a read hangs: read again at once.
                        3 => std::future::pending().await,
                        _ => Ok(Some(set(b, "B"))),
                    }
                }
            };
            copy.follow((short, short), read, || told.send(()).expect("told"))
                .await;
        }
    });
    let wait = Duration::from_secs(20);
    copy.name(version(a));
    tokio::time::timeout(wait, kept.recv()).await.expect("A");
    assert_eq!(shown(&copy, "h").as_deref(), Some("A"));
    assert_eq!(reads.load(Ordering::SeqCst), 3);

    copy.name(version(AlarmTextsId::generate()));
    tokio::time::timeout(wait, async {
        while reads.load(Ordering::SeqCst) < 4 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the hanging read");
    copy.name(version(b));
    tokio::time::timeout(wait, kept.recv()).await.expect("B");
    assert_eq!(shown(&copy, "h").as_deref(), Some("B"));
    task.abort();
}
