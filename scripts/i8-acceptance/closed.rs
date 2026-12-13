//! Interrupt only the disposable SCADA connection. Both services stay up.
use super::*;
use futures_util::FutureExt;
use scada_server::{
    AlarmEvents, AlarmHistoryQuery, AlarmSource, MirrorEvent, MirrorState, ServerClient,
};
use tokio::{
    net::{TcpListener, TcpStream},
    time::timeout,
};

const WAIT: Duration = Duration::from_secs(45);

// Keep the ephemeral loopback port reserved throughout the outage.
pub(super) async fn relay(
    listener: TcpListener,
    port: u16,
    mut online: tokio::sync::watch::Receiver<bool>,
) {
    let mut sockets = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            biased;
            change=online.changed()=>{
                if change.is_err(){return}
                if !*online.borrow(){sockets.abort_all();}
            }
            incoming=listener.accept()=>{
                let (mut downstream,_)=incoming.unwrap();
                if !*online.borrow(){continue}
                sockets.spawn(async move{
                    if let Ok(mut upstream)=TcpStream::connect(("127.0.0.1",port)).await{
                        let _=tokio::io::copy_bidirectional(&mut downstream,&mut upstream).await;
                    }
                });
                while sockets.try_join_next().is_some(){}
            }
        }
    }
}

pub(super) fn returned(rows: &Value, baseline: u64) -> Option<&str> {
    let [off, on, ..] = rows.as_array()?.as_slice() else {
        return None;
    };
    let occurrence = on["occurrence"].as_str()?;
    (on["kind"] == "occurred"
        && off["kind"] == "returned"
        && !occurrence.is_empty()
        && off["occurrence"] == occurrence
        && on["alarm_id"] == TRIP
        && off["alarm_id"] == TRIP
        && off["seq"].as_u64()? > on["seq"].as_u64()?
        && on["seq"].as_u64()? > baseline)
        .then_some(occurrence)
}

#[test]
fn only_fresh_return_of_same_trip() {
    let rows = json!([{"seq":7,"kind":"returned","alarm_id":TRIP,"occurrence":"x"},{"seq":6,"kind":"occurred","alarm_id":TRIP,"occurrence":"x"}]);
    assert_eq!(returned(&rows, 5), Some("x"));
    assert_eq!(returned(&rows, 6), None);
    for (field, value) in [
        ("seq", json!(5)),
        ("alarm_id", json!("other")),
        ("occurrence", json!("y")),
        ("kind", json!("acked")),
    ] {
        let mut bad = rows.clone();
        bad[0][field] = value;
        assert_eq!(returned(&bad, 5), None);
    }
}

async fn snapshot(stream: &mut impl AlarmEvents, id: &str) -> Box<scada_server::MirrorSnapshot> {
    timeout(WAIT, async {
        loop {
            if let MirrorEvent::Snapshot(s) = stream.next_event().await.unwrap().unwrap() {
                if s.hub_id.as_deref() == Some(id)
                    && s.conditions.iter().any(|c| c.condition.id == TRIP)
                {
                    return s;
                }
            }
        }
    })
    .await
    .unwrap()
}

pub(super) async fn run(hub: &Api<'_>, id: &str, key: &str, mode: &str) {
    let c = hub.c;
    let before = history(c, key, TRIP).await;
    if mode == "closedaudit" {
        let server = format!("SCADA server {}", std::env::var("COMPUTERNAME").unwrap());
        assert!(matches_ack(&before, None, &server));
        println!(
            "PASS vm ack after return {}",
            before[2]["seq"].as_u64().unwrap()
        );
        return;
    }
    if mode == "closedcheck" {
        assert!(returned(&before, 0).is_some());
        println!("PASS pending return {}", before[1]["seq"].as_u64().unwrap());
        return;
    }
    let baseline = before[0]["seq"].as_u64().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (online, rx) = tokio::sync::watch::channel(true);
    let task = tokio::spawn(relay(listener, 8725, rx));
    let tmp = tempfile::tempdir().unwrap();
    let core =
        ServerCore::start(scada_server::ServerConfig::new(tmp.path().join("server"))).unwrap();
    let reader = Arc::new(
        scada_host::local_bootstrap()
            .unwrap()
            .rest_client()
            .unwrap()
            .unwrap(),
    );
    core.set_hub_reader(Some(Arc::new(scada_server::RestHubReader::new(Arc::new(
        move || Some(reader.clone()),
    )))));
    let cid = core.set_alarm_server(&url, None, key).unwrap();
    core.set_alarm_source(AlarmSource::AlarmServer).unwrap();
    let client = core.client();
    let mut stream = client.alarms().await.unwrap();
    let initial = snapshot(&mut stream, id).await;
    let trip = &initial
        .conditions
        .iter()
        .find(|c| c.condition.id == TRIP)
        .unwrap()
        .condition;
    assert!(!trip.active && (trip.acked || trip.occurrence.is_none()));
    println!("PASS initial idle snapshot");
    online.send(false).unwrap();
    timeout(WAIT, async {
        loop {
            if let MirrorEvent::State(s) = stream.next_event().await.unwrap().unwrap() {
                if !s.current
                    && matches!(
                        s.state,
                        MirrorState::Disconnected | MirrorState::Unreachable
                    )
                {
                    break;
                }
            }
        }
    })
    .await
    .unwrap();
    println!("PASS disconnected stale mirror");
    let attempt = std::panic::AssertUnwindSafe(async {
        signal(hub, true).await;
        wait_for(c, key, TRIP, "occurred").await;
    })
    .catch_unwind()
    .await;
    signal(hub, false).await;
    if let Err(e) = attempt {
        std::panic::resume_unwind(e)
    }
    wait_for(c, key, TRIP, "returned").await;
    let rows = history(c, key, TRIP).await;
    let occurrence = returned(&rows, baseline).unwrap();
    println!("PASS closed return {}", rows[1]["seq"].as_u64().unwrap());
    online.send(true).unwrap();
    let fresh = snapshot(&mut stream, id).await;
    assert!(fresh.connection_id == cid && fresh.seq > initial.seq);
    let row = &fresh
        .conditions
        .iter()
        .find(|c| c.condition.id == TRIP)
        .unwrap()
        .condition;
    assert!(!row.active && !row.acked && row.occurrence.as_deref() == Some(occurrence));
    let page = client
        .alarm_history(&AlarmHistoryQuery::default())
        .await
        .unwrap();
    assert_eq!(
        page.events
            .iter()
            .filter(|e| e.alarm_id.as_deref() == Some(TRIP)
                && e.occurrence.as_deref() == Some(occurrence))
            .map(|e| e.kind.as_str())
            .collect::<Vec<_>>(),
        ["returned", "occurred"]
    );
    println!("PASS fresh snapshot and matching history");
    core.stop();
    task.abort();
}
