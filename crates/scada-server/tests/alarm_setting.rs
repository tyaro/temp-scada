//! Contract tests of the stored alarm setting (#480 P6b-2a, alarm server
//! connection design §3.3, §3.4, §7, §9 Q4): the alarm server's
//! connection and the alarm source in the server's profile, the read key
//! in a key store under the connection id, and the mirror following them.

mod support;

use std::sync::Arc;
use std::time::Duration;

use scada_server::{
    AlarmConnectionId, AlarmEvents, AlarmKeyStore, AlarmSource, CertificateFingerprint, ErrorCode,
    MemoryAlarmKeys, MirrorEvent, MirrorState, ServerClient, ServerCore, StoredReadKey,
    TerminalClient, ALARM_SETTING_FILE,
};
use support::alarm::{snapshot, FakeAlarmServer, Step, READ_KEY};
use support::reader::MockReader;
use support::{TempProfile, HUB_A};

const WAIT: Duration = Duration::from_secs(20);
const SECRET: &str = "al_secret_never_shown_4242";

async fn dead_url() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    url
}

fn started(profile: &TempProfile, keys: &Arc<MemoryAlarmKeys>) -> ServerCore {
    let core = ServerCore::start(profile.config()).expect("start");
    core.use_alarm_keys(keys.clone()).expect("alarm keys");
    core
}

/// The mirror's state once it names `id`.
async fn mirror_of(core: &ServerCore, id: Option<AlarmConnectionId>) -> MirrorState {
    tokio::time::timeout(WAIT, async {
        loop {
            let status = core.client().alarm_status().await.expect("status");
            if status.mirror.connection_id == id {
                return status.mirror.state;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the mirror follows the setting")
}

#[tokio::test]
async fn each_save_takes_a_new_id_moves_the_key_and_switches_the_mirror() {
    let fake = FakeAlarmServer::default();
    for _ in 0..2 {
        fake.connection(vec![snapshot(HUB_A, 7, "s1", 40, 12), Step::Wait(60_000)]);
    }
    let alarm_url = fake.serve().await;
    let profile = TempProfile::new();
    let keys = Arc::new(MemoryAlarmKeys::default());
    let core = started(&profile, &keys);
    let hub = MockReader::connected();
    core.set_hub_reader(Some(hub.reader()));

    let first = core
        .save_alarm_server(&alarm_url, None, READ_KEY)
        .expect("save");
    let first_id = first.server.as_ref().expect("server").connection_id;
    assert!(first.key_stored);
    assert_eq!(first.alarm_source, AlarmSource::Provisional);
    assert_eq!(keys.ids(), vec![first_id]);
    assert_eq!(
        keys.get(first_id).unwrap().unwrap(),
        StoredReadKey::new(READ_KEY)
    );

    let client = TerminalClient::Embedded(core.client());
    let mut alarms = client.alarms().await.expect("alarms");
    tokio::time::timeout(WAIT, async {
        loop {
            let event = alarms.next_event().await.expect("event").expect("open");
            if let MirrorEvent::Snapshot(snap) = event {
                assert_eq!(snap.connection_id, first_id);
                return;
            }
        }
    })
    .await
    .expect("a snapshot under the saved id");

    let second = core
        .save_alarm_server(&alarm_url, None, READ_KEY)
        .expect("save again");
    let second_id = second.server.as_ref().expect("server").connection_id;
    assert_ne!(second_id, first_id, "every save takes a new id");
    assert_eq!(keys.ids(), vec![second_id], "the old id's key is deleted");
    mirror_of(&core, Some(second_id)).await;
}

#[tokio::test]
async fn a_restart_applies_the_saved_setting_and_key() {
    let url = dead_url().await;
    let profile = TempProfile::new();
    let keys = Arc::new(MemoryAlarmKeys::default());
    let id = {
        let core = started(&profile, &keys);
        let view = core.save_alarm_server(&url, None, SECRET).expect("save");
        core.set_alarm_source(AlarmSource::AlarmServer)
            .expect("source");
        view.server.unwrap().connection_id
    };
    let core = started(&profile, &keys);
    let view = core.alarm_setting().expect("view");
    assert_eq!(view.server.as_ref().unwrap().connection_id, id);
    assert_eq!(view.server.as_ref().unwrap().url, url);
    assert_eq!(view.alarm_source, AlarmSource::AlarmServer);
    assert!(view.key_stored);
    let state = mirror_of(&core, Some(id)).await;
    assert_ne!(state, MirrorState::AlarmKeyMissing);
}

#[tokio::test]
async fn a_saved_setting_without_its_key_is_alarm_key_missing() {
    let url = dead_url().await;
    let profile = TempProfile::new();
    let id = {
        let core = started(&profile, &Arc::new(MemoryAlarmKeys::default()));
        let view = core.save_alarm_server(&url, None, SECRET).expect("save");
        view.server.unwrap().connection_id
    };
    let core = started(&profile, &Arc::new(MemoryAlarmKeys::default()));
    assert!(!core.alarm_setting().unwrap().key_stored);
    assert_eq!(
        mirror_of(&core, Some(id)).await,
        MirrorState::AlarmKeyMissing
    );
    let status = core.client().alarm_status().await.expect("status");
    assert_eq!(
        status.detail_error.expect("no detail").code,
        ErrorCode::AlarmKeyInvalid,
        "nothing is sent without the key"
    );
}

#[tokio::test]
async fn the_url_rules_refuse_and_store_nothing() {
    let profile = TempProfile::new();
    let keys = Arc::new(MemoryAlarmKeys::default());
    let core = started(&profile, &keys);
    let pin = Some(CertificateFingerprint::of(b"alarm server"));
    for (url, fingerprint) in [
        ("http://192.0.2.10:8725", None),
        ("https://192.0.2.10:8725", None),
        ("http://127.0.0.1:8725", pin),
        ("https://alarm.example:8725", pin),
        ("http://localhost:8725", None),
        ("ftp://127.0.0.1:8725", None),
    ] {
        let error = core
            .save_alarm_server(url, fingerprint, SECRET)
            .expect_err(url);
        assert_eq!(error.code, ErrorCode::InvalidSetting, "{url}");
        assert!(!error.message.contains(SECRET));
    }
    let error = core
        .save_alarm_server("http://127.0.0.1:8725", None, "")
        .expect_err("an empty key");
    assert_eq!(error.code, ErrorCode::InvalidSetting);
    assert!(keys.ids().is_empty());
    assert!(!profile.path().join(ALARM_SETTING_FILE).exists());
    // https to another computer with the fingerprint is accepted.
    let view = core
        .save_alarm_server("https://192.0.2.10:8725", pin, SECRET)
        .expect("https with the fingerprint");
    assert_eq!(view.server.unwrap().certificate_fingerprint, pin);
}

#[tokio::test]
async fn removing_deletes_the_key_and_the_connection_but_keeps_the_source() {
    let url = dead_url().await;
    let profile = TempProfile::new();
    let keys = Arc::new(MemoryAlarmKeys::default());
    let core = started(&profile, &keys);
    core.set_alarm_source(AlarmSource::AlarmServer).unwrap();
    core.save_alarm_server(&url, None, SECRET).expect("save");
    let view = core.remove_alarm_server().expect("remove");
    assert_eq!(view.server, None);
    assert!(!view.key_stored);
    assert_eq!(view.alarm_source, AlarmSource::AlarmServer);
    assert!(keys.ids().is_empty());
    assert_eq!(mirror_of(&core, None).await, MirrorState::NotConfigured);
    drop(core);
    let core = started(&profile, &keys);
    assert_eq!(core.alarm_setting().unwrap().server, None);
}

#[tokio::test]
async fn the_source_defaults_to_provisional_and_keeps_the_connection() {
    let url = dead_url().await;
    let profile = TempProfile::new();
    let keys = Arc::new(MemoryAlarmKeys::default());
    let core = started(&profile, &keys);
    let view = core.alarm_setting().unwrap();
    assert_eq!(view.alarm_source, AlarmSource::Provisional);
    assert_eq!(view.server, None);
    let saved = core.save_alarm_server(&url, None, SECRET).unwrap();
    let switched = core.set_alarm_source(AlarmSource::AlarmServer).unwrap();
    assert_eq!(switched.alarm_source, AlarmSource::AlarmServer);
    assert_eq!(switched.server, saved.server, "the id and URL stay");
    assert!(switched.key_stored);
    let back = core.set_alarm_source(AlarmSource::Provisional).unwrap();
    assert_eq!(back.alarm_source, AlarmSource::Provisional);
    let text = serde_json::to_string(&switched).unwrap();
    assert!(text.contains("\"alarmSource\":\"alarmServer\""), "{text}");
}

#[tokio::test]
async fn the_key_never_shows() {
    let url = dead_url().await;
    let profile = TempProfile::new();
    let keys = Arc::new(MemoryAlarmKeys::default());
    let core = started(&profile, &keys);
    let view = core.save_alarm_server(&url, None, SECRET).unwrap();
    for text in [
        format!("{core:?}"),
        format!("{keys:?}"),
        format!("{view:?}"),
        serde_json::to_string(&view).unwrap(),
        std::fs::read_to_string(profile.path().join(ALARM_SETTING_FILE)).unwrap(),
    ] {
        assert!(!text.contains(SECRET), "{text}");
    }
}

#[tokio::test]
async fn without_a_key_store_a_save_is_refused() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).expect("start");
    let error = core
        .save_alarm_server("http://127.0.0.1:8725", None, SECRET)
        .expect_err("no store");
    assert_eq!(error.code, ErrorCode::StorageFailed);
    assert!(!profile.path().join(ALARM_SETTING_FILE).exists());
}
