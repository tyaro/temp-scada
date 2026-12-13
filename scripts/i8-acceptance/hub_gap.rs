//! I8be. The relay only forwards TLS bytes to the fixed test Hub, never terminating TLS.
use super::*;

pub(crate) async fn serve() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = tokio::sync::watch::channel(true);
    let task = tokio::spawn(closed::relay(listener, 8723, rx));
    println!("PORT {port}");
    std::io::stdout().flush().unwrap();
    for (word, state) in [("cut", false), ("resume", true), ("finish", true)] {
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).unwrap() == 0 {
            break;
        }
        assert_eq!(line.trim(), word);
        tx.send(state).unwrap();
        println!("PASS {word}");
        std::io::stdout().flush().unwrap();
    }
    task.abort();
}

async fn wait_state(c: &Client, key: &str, id: &str, state: &str, display: &str) -> Value {
    for _ in 0..80 {
        let s: Value = c
            .get(format!("{ALARM}/api/v1/alarms/snapshot"))
            .bearer_auth(key)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        if s["engine"]["state"] == state && s["hub_id"] == id {
            let [trip] = s["conditions"].as_array().unwrap().as_slice() else {
                panic!("unexpected conditions")
            };
            assert_eq!(trip["id"], TRIP);
            if trip["display"] == display
                && (state == "unavailable" || trip["unavailable"].is_null())
            {
                return trip.clone();
            }
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    panic!("missing expected state")
}

fn marked_return(rows: &Value, trip: &Value) -> bool {
    closed::returned(rows, 0).is_some_and(|occ| trip["occurrence"] == occ)
        && rows[0]["detail"]["changedWhileUnavailable"] == true
}

#[test]
fn mark_must_belong_to_return_of_current_occurrence() {
    let mut rows = json!([{"seq":12,"kind":"returned","alarm_id":TRIP,"occurrence":"a"},{"seq":9,"kind":"occurred","alarm_id":TRIP,"occurrence":"a","detail":{"changedWhileUnavailable":true}}]);
    let trip = json!({"occurrence":"a"});
    assert!(!marked_return(&rows, &trip));
    rows[0]["detail"] = json!({"changedWhileUnavailable":true});
    assert!(marked_return(&rows, &trip));
    assert!(!marked_return(&rows, &json!({"occurrence":"b"})));
}

pub(super) async fn check(hub: &Api<'_>, key: &str, id: &str, mode: &str) {
    let c = hub.c;
    match mode {
        "hubidle" => {
            assert_idle(hub).await;
            wait_state(c, key, id, "running", "normal").await;
            println!("PASS monitoring idle");
        }
        "hubactive" => {
            let trip = wait_state(c, key, id, "running", "active_unacked").await;
            let rows = history(c, key, TRIP).await;
            assert!(rows[0]["kind"] == "occurred" && rows[0]["occurrence"] == trip["occurrence"]);
            println!("PASS active trip {}", rows[0]["seq"].as_u64().unwrap());
        }
        "hubdown" => {
            let trip = wait_state(c, key, id, "unavailable", "active_unacked").await;
            signal(hub, false).await;
            assert_idle(hub).await;
            tokio::time::sleep(Duration::from_secs(3)).await;
            let held = wait_state(c, key, id, "unavailable", "active_unacked").await;
            assert_eq!(held["occurrence"], trip["occurrence"]);
            let rows = history(c, key, TRIP).await;
            assert!(rows[0]["kind"] == "occurred" && rows[0]["occurrence"] == held["occurrence"]);
            println!("PASS unavailable held {}", rows[0]["seq"].as_u64().unwrap());
        }
        "hubback" => {
            assert_idle(hub).await;
            let trip = wait_state(c, key, id, "running", "returned_unacked").await;
            let rows = history(c, key, TRIP).await;
            assert!(marked_return(&rows, &trip));
            println!("PASS marked return {}", rows[1]["seq"].as_u64().unwrap());
        }
        _ => unreachable!(),
    }
}
