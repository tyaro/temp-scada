// Disposable second PC. Only test accounts, no registration persisted.
use scada_server::*;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::time::{sleep, timeout};

#[tokio::main]
async fn main() {
    let _ = tokio_rustls::rustls::crypto::aws_lc_rs::default_provider().install_default();
    timeout(Duration::from_secs(140), run())
        .await
        .expect("peer timeout");
}
async fn run() {
    let mut args = std::env::args().skip(1);
    let ip: std::net::Ipv4Addr = args.next().unwrap().parse().unwrap();
    assert!(ip.is_private() || ip.is_loopback());
    let url = format!("https://{ip}:18735");
    let pin: CertificateFingerprint = args.next().unwrap().parse().unwrap();
    let clock: PairingClock = Arc::new(Instant::now);
    let mut pair = TerminalPairing::start(&url, "I8-peer", clock())
        .await
        .unwrap();
    let target = SharedTarget {
        url,
        service_id: pair.service_id(),
        certificate_fingerprint: Some(pin),
    };
    let client = HttpClient::new(&target).unwrap();
    assert!(client.alarm_status().await.is_err());
    println!("PAIR {}", pair.view(clock()).number);
    let mut registration = pair.confirm(&clock).await;
    while registration.is_none() && pair.is_open() {
        sleep(Duration::from_millis(300)).await;
        registration = pair.poll(&clock).await;
    }
    let client = client.with_key(registration.expect("pairing failed").terminal_key);
    let cid = client.alarm_status().await.unwrap().connection_id.unwrap();
    let mut stream = client.alarms().await.unwrap();
    while !matches!(
        stream.next_event().await.unwrap().unwrap(),
        MirrorEvent::Snapshot(_)
    ) {}
    let _subscription = client.subscribe().await.unwrap();
    let session = client.desktop_login("op1", "op1-password-1").await.unwrap();
    let person = client.desktop_check(&session).await.unwrap();
    assert!(person.operate);

    let mut occurred = None;
    loop {
        if let MirrorEvent::Change(change) = stream.next_event().await.unwrap().unwrap() {
            for e in change.events {
                match e.kind.as_str() {
                    "occurred" => occurred = e.occurrence,
                    "returned" => {
                        assert_eq!(occurred, e.occurrence);
                        let req = AlarmAckRequest {
                            connection_id: cid,
                            items: vec![AlarmAckItem {
                                id: "alarm-1".into(),
                                occurrence: e.occurrence.unwrap(),
                                recurrence: e.recurrence.unwrap().try_into().unwrap(),
                            }],
                        };
                        let grant = client
                            .scada_ack_login(&AlarmLoginRequest {
                                connection_id: cid,
                                username: "op1".into(),
                                password: AlarmPassword::new("op1-password-1"),
                            })
                            .await
                            .unwrap();
                        let ack = client.alarm_ack(&req, &grant.token).await.unwrap();
                        assert_eq!(ack.results[0].result, AlarmAckOutcome::Accepted);
                    }
                    "acked" => {
                        assert_eq!(e.occurrence, occurred);
                        assert_eq!(e.actor_scada_id.as_deref(), Some(person.sub.as_str()));
                        assert_eq!(e.actor_terminal.as_deref(), Some("I8-peer"));
                        assert_eq!(e.actor_source.as_deref(), Some("scada"));
                        let history = client
                            .alarm_history(&AlarmHistoryQuery::default())
                            .await
                            .unwrap();
                        assert!(history.events.iter().any(|row| row.event_id == e.event_id
                            && row.actor_scada_id == e.actor_scada_id
                            && row.actor_terminal == e.actor_terminal));
                        println!("PASS pinned TLS, login, WSS, ACK, sub, terminal, history");
                        return;
                    }
                    _ => (),
                }
            }
        }
    }
}
