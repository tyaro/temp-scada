// #480 L6 (docs/design/runtime/alarm-labels.md): the classes against the real
// alarm server. Three alarms of one simulated bit rise and return together.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn i8_labels_acceptance() {
    exercise(Scenario::Labels).await;
}

const NO_CLASS: &str = "alarm-none";
const PROCESS: &str = "alarm-process";
const ROW_KINDS: &str =
    "occurred,reoccurred,returned,acked,autoAcked,unavailableStarted,unavailableEnded,ended";

/// One address that leads to whichever alarm server runs now, as a service
/// restarted at the same address does. Moving it closes the open connections.
async fn same_address(first: SocketAddr) -> (SocketAddr, Arc<std::sync::Mutex<SocketAddr>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let target = Arc::new(std::sync::Mutex::new(first));
    let to = target.clone();
    tokio::spawn(async move {
        while let Ok((mut from, _)) = listener.accept().await {
            let to = to.clone();
            tokio::spawn(async move {
                let addr = *to.lock().unwrap();
                let moved = async {
                    while *to.lock().unwrap() == addr {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                };
                let pipe = async {
                    if let Ok(mut to) = tokio::net::TcpStream::connect(addr).await {
                        let _ = tokio::io::copy_bidirectional(&mut from, &mut to).await;
                    }
                };
                tokio::select! { _ = moved => (), _ = pipe => () }
            });
        }
    });
    (address, target)
}

fn label_query(labels: &[&str], missing: bool) -> AlarmHistoryQuery {
    let mut query = AlarmHistoryQuery {
        kind: Some(ROW_KINDS.into()),
        ..Default::default()
    };
    if !labels.is_empty() {
        let values = labels.iter().map(|v| v.to_string()).collect();
        query.labels.insert("class".into(), values);
    }
    if missing {
        query.label_missing.push("class".into());
    }
    query
}

/// Every row of the query, newest first, over the pages.
async fn every_row(
    client: &impl ServerClient,
    mut query: AlarmHistoryQuery,
    limit: u32,
) -> Vec<scada_server::AlarmEventRow> {
    query.limit = Some(limit);
    let mut rows = Vec::new();
    loop {
        let page = client.alarm_history(&query).await.unwrap();
        assert!(page.events.len() <= limit as usize);
        rows.extend(page.events);
        let Some(before) = page.next_before else {
            return rows;
        };
        assert!(
            query.before.is_none_or(|last| before < last),
            "the page did not move"
        );
        query.before = Some(before);
    }
}

fn alarms_of(rows: &[scada_server::AlarmEventRow]) -> std::collections::BTreeSet<&str> {
    rows.iter().filter_map(|e| e.alarm_id.as_deref()).collect()
}

/// `count` events of the stream, in the order they came.
async fn next_events(
    stream: &mut impl AlarmEvents,
    count: usize,
) -> Vec<scada_server::AlarmEventRow> {
    let mut rows = Vec::new();
    tokio::time::timeout(WAIT, async {
        while rows.len() < count {
            if let MirrorEvent::Change(change) = stream.next_event().await.unwrap().unwrap() {
                rows.extend(change.events);
            }
        }
    })
    .await
    .expect("missing events");
    rows
}

async fn classes(
    plant: &mut Plant,
    core: &ServerCore,
    terminal: &HttpClient,
    cid: scada_server::AlarmConnectionId,
    address: &std::sync::Mutex<SocketAddr>,
) {
    use scada_server::{
        AlarmApplyPrecondition as Pre, AlarmDefinitionsPut, AlarmDefinitionsState, AlarmSource,
        ErrorCode,
    };
    // Set by run.ps1 from the checked-out release.
    let keeps_classes = std::env::var("I8_ALARM_CLASSES").unwrap() == "1";
    let client = core.client();
    // Only a connected terminal may acknowledge.
    let _subscription = terminal.subscribe().await.unwrap();
    core.set_alarm_source(AlarmSource::AlarmServer).unwrap();
    let mut stream = client.alarms().await.unwrap();
    let first = current_snapshot(&mut stream).await;
    assert_eq!(first.history_id.is_some(), keeps_classes);
    assert_eq!(first.history_seq.is_some(), keeps_classes);
    let login = async || {
        client
            .alarm_login(&AlarmLoginRequest {
                connection_id: cid,
                username: "eng".into(),
                password: AlarmPassword::new("eng-password-1"),
            })
            .await
            .unwrap()
    };
    let eng = login().await;
    let applied = async || {
        let read = client.alarm_definitions().await.unwrap();
        let AlarmDefinitionsState::Applied(applied) = read.state else {
            panic!("no applied definitions")
        };
        (read.hub_id, applied)
    };
    let put = async |definitions: Vec<Value>, token| {
        let (hub_id, now) = applied().await;
        let request = AlarmDefinitionsPut {
            connection_id: cid,
            hub_id,
            project_id: now.project_id,
            revision: now.revision + 1,
            hash: definitions::definitions_hash(&definitions).unwrap(),
            definitions,
            precondition: Pre::IfMatch { etag: now.etag },
        };
        client.alarm_definitions_put(&request, token).await
    };
    let (_, initial) = applied().await;
    let mut plain = initial.definitions.clone();
    for (id, ack) in [(PROCESS, "none"), (NO_CLASS, "manual")] {
        let mut definition = plain[0].clone();
        definition["id"] = json!(id);
        definition["name"] = json!(id);
        definition["ackMode"] = json!(ack);
        plain.push(definition);
    }
    let mut classed = plain.clone();
    classed[0]["labels"] = json!({"class": "major", "area": "A棟"});
    classed[1]["labels"] = json!({"class": "process"});

    // A Project without classes is applied to either release as before.
    put(plain.clone(), &eng.token).await.unwrap();
    if !keeps_classes {
        // The release before: refused before anything is sent.
        let (_, before) = applied().await;
        let refused = put(classed, &eng.token).await.unwrap_err();
        assert_eq!(refused.code, ErrorCode::AlarmLabelsUnsupported);
        let (_, after) = applied().await;
        assert_eq!(after.etag, before.etag);
        assert_eq!(after.definitions, plain);
        plant.plc_at(T_ON);
        next_alarm(&mut stream, "occurred").await;
        plant
            .wait_snapshot("three alarms", |s| {
                [ALARM, PROCESS, NO_CLASS]
                    .iter()
                    .all(|id| condition(s, id)["active"] == true)
            })
            .await;
        let rows = every_row(terminal, label_query(&[], false), 100).await;
        assert_eq!(alarms_of(&rows), [ALARM, NO_CLASS, PROCESS].into());
        return;
    }
    let answer = put(classed.clone(), &eng.token).await.unwrap();
    assert!(!answer.unchanged);
    // The alarm server's own hash is of the same list, labels included.
    let (_, kept) = applied().await;
    assert_eq!(kept.definitions, classed);
    assert_eq!(kept.hash, definitions::definitions_hash(&classed).unwrap());
    plant
        .wait_snapshot("classes in the snapshot", |s| {
            s["engine"]["state"] == "running"
                && condition(s, ALARM)["labels"]["class"] == "major"
                && condition(s, PROCESS)["display"] == "normal"
                && condition(s, NO_CLASS)["display"] == "normal"
        })
        .await;

    // A subscriber that starts now continues from the position without a gap.
    drop(stream);
    let mut stream = client.alarms().await.unwrap();
    let start = current_snapshot(&mut stream).await;
    let history_id = start.history_id.clone().unwrap();
    plant.plc_at(T_ON);
    let raised = next_events(&mut stream, 3).await;
    plant.plc_at(T_OFF);
    let returned = next_events(&mut stream, 3).await;
    let seqs: Vec<_> = raised.iter().chain(&returned).map(|e| e.seq).collect();
    let next = start.history_seq.unwrap() + 1;
    assert_eq!(seqs, (next..next + 6).collect::<Vec<_>>());
    let label = |rows: &[scada_server::AlarmEventRow], id: &str| {
        let row = rows.iter().find(|e| e.alarm_id.as_deref() == Some(id));
        serde_json::to_value(row.unwrap()).unwrap()["labels"].clone()
    };
    assert_eq!(
        label(&raised, ALARM),
        json!({"class": "major", "area": "A棟"})
    );
    assert_eq!(label(&raised, PROCESS), json!({"class": "process"}));
    // One that starts later takes the position with the events so far.
    let mut late = terminal.alarms().await.unwrap();
    let later = current_snapshot(&mut late).await;
    assert_eq!(later.history_id.as_deref(), Some(history_id.as_str()));
    assert_eq!(later.history_seq, seqs.last().copied());

    // The tables: a class, the rows without one, and both.
    for (labels, missing, expected) in [
        (&["major"][..], false, vec![ALARM]),
        (&["process"][..], false, vec![PROCESS]),
        (&["major", "process"][..], false, vec![ALARM, PROCESS]),
        (&["major"][..], true, vec![ALARM, NO_CLASS]),
        (&[][..], true, vec![NO_CLASS]),
        (&["nothing"][..], false, vec![]),
    ] {
        let rows = every_row(terminal, label_query(labels, missing), 100).await;
        assert_eq!(
            alarms_of(&rows),
            expected.into_iter().collect(),
            "{labels:?}"
        );
        assert!(rows
            .iter()
            .all(|e| ROW_KINDS.split(',').any(|k| k == e.kind)));
    }
    // Another key narrows the class; a value matches as a whole.
    let mut area = label_query(&["major", "process"], false);
    area.labels.insert("area".into(), vec!["A棟".into()]);
    assert_eq!(
        alarms_of(&every_row(terminal, area.clone(), 100).await),
        [ALARM].into()
    );
    area.labels.insert("area".into(), vec!["A".into()]);
    assert!(every_row(terminal, area, 100).await.is_empty());

    // More than one page happens while the SCADA server is cut off.
    drop((stream, late));
    let away = "127.0.0.1:9".parse().unwrap();
    let real = std::mem::replace(&mut *address.lock().unwrap(), away);
    let before = plant.snapshot().await["history_seq"].as_i64().unwrap();
    for round in 0..18 {
        for (at, active) in [(T_ON, true), (T_OFF, false)] {
            plant.plc_at(at);
            plant
                .wait_snapshot(&format!("round {round}"), |s| {
                    [ALARM, PROCESS, NO_CLASS]
                        .iter()
                        .all(|id| condition(s, id)["active"] == active)
                })
                .await;
        }
    }
    let now = plant.snapshot().await["history_seq"].as_i64().unwrap();
    assert!(now - before > 100, "{before} {now}");

    // The alarm server is restarted at the same address. The connection and
    // its position come back without a change of the setting.
    plant.restart_alarm_server().await;
    assert_ne!(plant.addr(), real);
    *address.lock().unwrap() = plant.addr();
    let mut stream = client.alarms().await.unwrap();
    let back = tokio::time::timeout(WAIT * 2, async {
        loop {
            let snapshot = current_snapshot(&mut stream).await;
            if snapshot.history_seq.is_some_and(|seq| seq >= now) {
                return snapshot;
            }
        }
    })
    .await
    .expect("the mirror did not come back");
    assert_eq!(back.connection_id, cid);
    assert_eq!(back.history_id.as_deref(), Some(history_id.as_str()));
    // Nothing of the time away is lost: every number the alarm server gave.
    let missed: Vec<_> = every_row(terminal, AlarmHistoryQuery::default(), 1000)
        .await
        .iter()
        .map(|e| e.seq)
        .filter(|seq| (before + 1..=now).contains(seq))
        .collect();
    assert_eq!(missed, (before + 1..=now).rev().collect::<Vec<_>>());
    let mut tables: Vec<_> = Vec::new();
    // Small pages of each table join without a gap or a repeat.
    let all = every_row(terminal, label_query(&[], false), 1000).await;
    for (labels, missing, id) in [
        (&["major"][..], false, ALARM),
        (&["process"][..], false, PROCESS),
        (&[][..], true, NO_CLASS),
    ] {
        let paged = every_row(terminal, label_query(labels, missing), 7).await;
        // Before the classes were applied, every row was without one.
        let expected: Vec<_> = all
            .iter()
            .filter(|e| {
                let class = &serde_json::to_value(e).unwrap()["labels"]["class"];
                class.as_str().map_or(missing, |c| labels.contains(&c))
            })
            .map(|e| e.seq)
            .collect();
        assert!(expected.len() >= 36, "{id}");
        assert_eq!(paged.iter().map(|e| e.seq).collect::<Vec<_>>(), expected);
        assert!(paged.iter().any(|e| e.alarm_id.as_deref() == Some(id)));
        tables.extend(
            paged
                .iter()
                .map(|e| e.seq)
                .filter(|seq| missed.contains(seq)),
        );
    }
    // The three tables divide them.
    tables.sort_by(|a, b| b.cmp(a));
    assert_eq!(tables, missed);

    // The classes are applied again after the restart; one is changed while
    // its alarm is not acknowledged. The occurrence stays and is acknowledged.
    let eng = login().await;
    plant.plc_at(T_ON);
    let held = plant
        .wait_snapshot("active", |s| condition(s, ALARM)["active"] == true)
        .await;
    let occurrence = condition(&held, ALARM)["occurrence"].clone();
    assert_eq!(condition(&held, ALARM)["acked"], false);
    let mut moved = classed;
    moved[0]["labels"] = json!({"class": "process"});
    put(moved, &eng.token).await.unwrap();
    let changed = plant
        .wait_snapshot("moved class", |s| {
            s["engine"]["state"] == "running" && condition(s, ALARM)["labels"]["class"] == "process"
        })
        .await;
    assert_eq!(condition(&changed, ALARM)["occurrence"], occurrence);
    assert_eq!(condition(&changed, ALARM)["acked"], false);
    let ack = AlarmAckRequest {
        connection_id: cid,
        items: vec![AlarmAckItem {
            id: ALARM.into(),
            occurrence: occurrence.as_str().unwrap().into(),
            recurrence: condition(&changed, ALARM)["recurrence"]
                .as_u64()
                .unwrap()
                .try_into()
                .unwrap(),
        }],
    };
    let answer = terminal.desktop_ack(&ack, None).await.unwrap();
    assert_eq!(answer.results[0].result, AlarmAckOutcome::Accepted);
    // The past rows keep the class of their time.
    let acked = every_row(terminal, label_query(&["process"], false), 100).await;
    assert_eq!(acked[0].kind, "acked");
    assert_eq!(acked[0].alarm_id.as_deref(), Some(ALARM));
    let major = every_row(terminal, label_query(&["major"], false), 100).await;
    assert!(major.len() >= 36 && alarms_of(&major) == [ALARM].into());

    // While the alarm server cannot be read, its release is not known.
    *address.lock().unwrap() = away;
    let (hub_id, now) = (plant.hub().hub_id.clone(), kept);
    let cut = AlarmDefinitionsPut {
        connection_id: cid,
        hub_id,
        project_id: now.project_id,
        revision: now.revision + 9,
        hash: now.hash,
        definitions: now.definitions,
        precondition: Pre::IfMatch { etag: now.etag },
    };
    let refused = client
        .alarm_definitions_put(&cut, &eng.token)
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::AlarmUnreachable);
    assert_eq!(
        condition(&plant.snapshot().await, ALARM)["labels"]["class"],
        "process"
    );
}
