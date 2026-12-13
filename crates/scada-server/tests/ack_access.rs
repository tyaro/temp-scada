//! I8 ACK boundary over the actual terminal HTTP and WS transports.
mod support;
use scada_server::{
    ack_access::{Account, Check, Issuer, Principal},
    AlarmAckRequest, AlarmLoginRequest, AlarmPassword, ErrorCode, HttpClient, ServerClient,
    ServerCore,
};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use support::{
    alarm::{FakeAlarmServer, READ_KEY},
    TempProfile,
};

const ACK: &str = "/api/v1/alarms/ack";
struct TestIssuer(Arc<AtomicBool>);
struct Login(Principal, Arc<AtomicBool>);
impl Issuer for TestIssuer {
    fn runtime_ack_enabled(&self) -> bool {
        true
    }
    fn login<'a>(&'a self, name: &'a str, _: &'a str) -> Check<'a, Arc<dyn Account>> {
        Box::pin(async move {
            let principal = match name {
                "a" => Principal::Admin {
                    username: "同名".into(),
                    sub: "uid1".into(),
                },
                "b" => Principal::AuthorizedViewer {
                    username: "同名".into(),
                    sub: "uid2".into(),
                },
                _ => Principal::Guest,
            };
            Ok(Arc::new(Login(principal, self.0.clone())) as Arc<dyn Account>)
        })
    }
}
impl Account for Login {
    fn desktop(&self) -> Check<'_, scada_server::ack_access::desktop::Identity> {
        Box::pin(async move {
            let (username, sub, role, operate) = match self.check().await? {
                Principal::Admin { username, sub } => (username, sub, "admin", false),
                Principal::Editor { username, sub } => (username, sub, "editor", false),
                Principal::AuthorizedViewer { username, sub } => (username, sub, "viewer", true),
                Principal::Guest => {
                    return Err(scada_server::ServerError::new(
                        ErrorCode::AlarmPermissionDenied,
                        "denied",
                    ))
                }
            };
            Ok(scada_server::ack_access::desktop::Identity {
                issuer: "site".into(),
                username,
                sub,
                role: role.into(),
                display_name: String::new(),
                operate,
                alarm_ack: true,
            })
        })
    }
    fn check(&self) -> Check<'_, Principal> {
        Box::pin(async move {
            Ok(if self.1.load(Ordering::SeqCst) {
                self.0.clone()
            } else {
                Principal::Guest
            })
        })
    }
}
#[tokio::test]
async fn desktop_grants_are_bound_to_the_connected_terminal_and_checked_at_send() {
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let url = support::serve(&core).await;
    let target = support::target(&core, &url);
    let a = support::register(&core, &url, "甲").await;
    let b = support::register(&core, &url, "乙").await;
    let client = HttpClient::new(&target).unwrap();
    let ca = client.clone().with_key(a.terminal_key);
    let cb = client.clone().with_key(b.terminal_key);
    assert!(!ca.desktop_enabled().await.unwrap());
    let allowed = Arc::new(AtomicBool::new(true));
    core.enable_scada_ack(
        Arc::new(TestIssuer(allowed.clone())),
        [a.terminal_id].into(),
    )
    .unwrap();
    assert!(ca.desktop_enabled().await.unwrap());
    assert!(ca.desktop_login("b", "test").await.is_err());
    let _wa = ca.subscribe().await.unwrap();
    let _wb = cb.subscribe().await.unwrap();
    assert!(ca.desktop_login("", "").await.is_err());
    assert!(ca.desktop_login("guest", "test").await.is_err());
    let admin = ca.desktop_login("a", "test").await.unwrap();
    let (_reader, seen) = support::seen(&core, support::HUB_A).await;
    let hub = support::MockHub::accepting();
    core.set_hub_writer(Some(hub.writer()));
    let mut req = seen.request("e1", "T1", "w-1");
    req.user = "同名".into();
    assert!(ca.write(&req).await.is_err());
    assert!(ca.write_as(&req, Some(&admin)).await.is_err());
    let op = ca.desktop_login("b", "test").await.unwrap();
    assert!(ca.desktop_check(&admin).await.is_err());
    assert_eq!(ca.desktop_check(&op).await.unwrap().sub, "uid2");
    assert!(cb.desktop_check(&op).await.is_err());
    assert!(cb.write_as(&req, Some(&op)).await.is_err());
    req.user = "偽名".into();
    assert!(ca.write_as(&req, Some(&op)).await.is_err());
    req.user = "同名".into();
    allowed.store(false, Ordering::SeqCst);
    assert!(ca.write_as(&req, Some(&op)).await.is_err());
    assert!(hub.calls().is_empty());
    allowed.store(true, Ordering::SeqCst);
    ca.desktop_logout(&admin).await.unwrap();
    ca.write_as(&req, Some(&op)).await.unwrap();
    assert_eq!(hub.calls()[0].on_behalf_of, "同名（甲）");
    let held = support::MockHub::holding_before_the_request();
    core.set_hub_writer(Some(held.writer()));
    req.correlation_id = "w-2".into();
    let send = ca.write_as(&req, Some(&op));
    let revoke = async {
        held.id_entered.notified().await;
        ca.desktop_logout(&op).await.unwrap();
        held.release_id();
    };
    let (result, _) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        tokio::join!(send, revoke)
    })
    .await
    .unwrap();
    assert!(result.is_err());
    assert!(held.calls().is_empty());
    assert!(ca.desktop_check(&op).await.is_err());
    let op = ca.desktop_login("b", "test").await.unwrap();
    core.revoke_terminal(a.terminal_id).unwrap();
    assert!(ca.desktop_check(&op).await.is_err());
    assert_eq!(hub.calls().len(), 1);
}

#[tokio::test]
async fn installing_the_policy_updates_the_running_mirror_and_new_terminals() {
    use scada_server::{AlarmEvents, MirrorEvent};
    let profile = TempProfile::new();
    let core = ServerCore::start(profile.config()).unwrap();
    let url = support::serve(&core).await;
    let terminal = support::register(&core, &url, "端末甲").await;
    let client = HttpClient::new(&support::target(&core, &url))
        .unwrap()
        .with_key(terminal.terminal_key);
    let mut stream = client.alarms().await.unwrap();
    assert!(
        matches!(stream.next_event().await.unwrap(),Some(MirrorEvent::State(s)) if !s.scada_ack)
    );
    core.enable_scada_ack(
        Arc::new(TestIssuer(Arc::new(AtomicBool::new(true)))),
        Default::default(),
    )
    .unwrap();
    let event = tokio::time::timeout(std::time::Duration::from_secs(5), stream.next_event())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(event,Some(MirrorEvent::State(s)) if s.scada_ack));
    assert!(client.alarm_status().await.unwrap().mirror.scada_ack);
    let mut fresh = client.alarms().await.unwrap();
    assert!(matches!(fresh.next_event().await.unwrap(),Some(MirrorEvent::State(s)) if s.scada_ack));
}

#[tokio::test]
async fn only_connected_registered_and_authorized_actors_reach_the_alarm_server() {
    let profile = TempProfile::new();
    let fake = FakeAlarmServer::default();
    let core = ServerCore::start(profile.config()).unwrap();
    let cid = core
        .set_alarm_server(&fake.serve().await, None, READ_KEY)
        .unwrap();
    let url = support::serve(&core).await;
    let target = support::target(&core, &url);
    let a = support::register(&core, &url, "端末甲").await;
    let b = support::register(&core, &url, "端末乙").await;
    let allowed = Arc::new(AtomicBool::new(true));
    core.enable_scada_ack(
        Arc::new(TestIssuer(allowed.clone())),
        [a.terminal_id].into(),
    )
    .unwrap();
    let client = HttpClient::new(&target).unwrap();
    let ca = client.clone().with_key(a.terminal_key);
    let cb = client.clone().with_key(b.terminal_key);
    let login = |name: &str| AlarmLoginRequest {
        connection_id: cid,
        username: name.into(),
        password: AlarmPassword::new(if name.is_empty() { "" } else { "test" }),
    };
    let item = json!({"id":"a","occurrence":"o","recurrence":1});
    let mut input = json!({"connectionId":cid,"items":[item]});
    let request: AlarmAckRequest = serde_json::from_value(input.clone()).unwrap();
    for field in ["actor", "actorId", "terminal"] {
        input[field] = "forged".into();
        assert!(serde_json::from_value::<AlarmAckRequest>(input.clone()).is_err());
        input.as_object_mut().unwrap().remove(field);
    }
    assert!(client.scada_ack_login(&login("a")).await.is_err());
    assert!(ca.scada_ack_login(&login("a")).await.is_err());
    let _wa = ca.subscribe().await.unwrap();
    let _wb = cb.subscribe().await.unwrap();
    assert!(cb.scada_ack_login(&login("")).await.is_err());
    assert!(ca.scada_ack_login(&login("guest")).await.is_err());
    let personal = scada_server::AlarmSessionToken::new("old-session").unwrap();
    assert!(ca.alarm_ack(&request, &personal).await.is_err());
    assert!(core.client().alarm_ack(&request, &personal).await.is_err());
    let viewer = ca.scada_ack_login(&login("")).await.unwrap();
    assert!(cb.alarm_ack(&request, &viewer.token).await.is_err());
    assert!(fake.relayed().is_empty());
    let success = || {
        fake.answer(
            ACK,
            200,
            json!({"results":[{"id":"a","occurrence":"o","recurrence":1,"result":"accepted"}]}),
        )
    };
    success();
    ca.alarm_ack(&request, &viewer.token).await.unwrap();
    let first = ca.scada_ack_login(&login("a")).await.unwrap();
    let second = cb.scada_ack_login(&login("b")).await.unwrap();
    assert!(ca.alarm_ack(&request, &viewer.token).await.is_err());
    assert!(ca.alarm_ack(&request, &second.token).await.is_err());
    assert!(ca.scada_ack_login(&login("")).await.is_err());
    for (peer, token) in [(&ca, &first.token), (&cb, &second.token)] {
        success();
        peer.alarm_ack(&request, token).await.unwrap();
    }
    let bodies: Vec<Value> = fake
        .relayed_to(ACK)
        .into_iter()
        .map(|call| {
            assert_eq!(call.authorization, Some(format!("Bearer {READ_KEY}")));
            serde_json::from_slice(&call.body).unwrap()
        })
        .collect();
    assert_eq!(
        bodies,
        [
            json!({"items":[item],"actor":"閲覧者","terminal":"端末甲"}),
            json!({"items":[item],"actor":"同名","actorId":"uid1","terminal":"端末甲"}),
            json!({"items":[item],"actor":"同名","actorId":"uid2","terminal":"端末乙"}),
        ]
    );
    allowed.store(false, Ordering::SeqCst);
    assert!(ca.alarm_ack(&request, &first.token).await.is_err());
    allowed.store(true, Ordering::SeqCst);
    core.revoke_terminal(b.terminal_id).unwrap();
    assert!(cb.alarm_ack(&request, &second.token).await.is_err());
    assert_eq!(fake.relayed().len(), 3);
    fake.answer(ACK, 401, json!({}));
    assert_eq!(
        ca.alarm_ack(&request, &first.token).await.unwrap_err().code,
        ErrorCode::AlarmKeyInvalid
    );
    drop(_wa);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while core
            .terminals()
            .unwrap()
            .iter()
            .any(|t| t.id == a.terminal_id && t.connections > 0)
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let _again = ca.subscribe().await.unwrap();
    assert!(ca.alarm_ack(&request, &first.token).await.is_err());
    assert!(cb.desktop_ack(&request, None).await.is_err());
    success();
    ca.desktop_ack(&request, None).await.unwrap();
    let legacy = ca.scada_ack_login(&login("")).await.unwrap();
    let account = ca.desktop_login("a", "test").await.unwrap();
    assert!(ca.alarm_ack(&request, &legacy.token).await.is_err());
    assert!(ca.desktop_ack(&request, None).await.is_err());
    success();
    ca.desktop_ack(&request, Some(&account)).await.unwrap();
    allowed.store(false, Ordering::SeqCst);
    assert!(ca.desktop_ack(&request, Some(&account)).await.is_err());
    assert!(ca.desktop_ack(&request, None).await.is_err());
    allowed.store(true, Ordering::SeqCst);
    ca.desktop_logout(&account).await.unwrap();
    assert!(ca.desktop_ack(&request, Some(&account)).await.is_err());
    let calls = fake.relayed_to(ACK);
    assert_eq!(calls.len(), 6);
    assert_eq!(
        serde_json::from_slice::<Value>(&calls[4].body).unwrap(),
        json!({"items":[item],"actor":"閲覧者","terminal":"端末甲"})
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&calls[5].body).unwrap(),
        json!({"items":[item],"actor":"同名","actorId":"uid1","terminal":"端末甲"})
    );
    success();
    core.client()
        .desktop_ack(request.clone(), None)
        .await
        .unwrap();
    let calls = fake.relayed_to(ACK);
    let local: Value = serde_json::from_slice(&calls[6].body).unwrap();
    assert_eq!(local["actor"], "閲覧者");
    assert!(local.get("actorId").is_none());
    assert!(local["terminal"]
        .as_str()
        .unwrap()
        .starts_with("SCADA server "));
    // Runtime uses the active registration, not the legacy viewer list.
    let third = support::register(&core, &url, "端末丙").await;
    let cc = client.clone().with_key(third.terminal_key);
    assert!(cc.desktop_ack(&request, None).await.is_err());
    let _wc = cc.subscribe().await.unwrap();
    success();
    cc.desktop_ack(&request, None).await.unwrap();
    let body: Value = serde_json::from_slice(&fake.relayed_to(ACK)[7].body).unwrap();
    assert_eq!(body["terminal"], "端末丙");
    core.revoke_terminal(third.terminal_id).unwrap();
    assert!(cc.desktop_ack(&request, None).await.is_err());
    let fresh = ca.scada_ack_login(&login("a")).await.unwrap();
    core.clear_alarm_server();
    assert!(ca.alarm_ack(&request, &fresh.token).await.is_err());
    assert_eq!(fake.relayed().len(), 8);
}

#[tokio::test]
async fn a_switch_during_issuer_revalidation_relays_no_ack_to_either_server() {
    use tokio::sync::Notify;

    #[derive(Default)]
    struct PausedAccount {
        pause: AtomicBool,
        checking: Notify,
        resume: Notify,
    }
    struct LocalIssuer(Arc<PausedAccount>);
    impl Issuer for LocalIssuer {
        fn login<'a>(&'a self, _: &'a str, _: &'a str) -> Check<'a, Arc<dyn Account>> {
            Box::pin(async move { Ok(self.0.clone() as Arc<dyn Account>) })
        }
    }
    impl Account for PausedAccount {
        fn check(&self) -> Check<'_, Principal> {
            Box::pin(async move {
                if self.pause.swap(false, Ordering::SeqCst) {
                    self.checking.notify_one();
                    self.resume.notified().await;
                }
                Ok(Principal::Admin {
                    username: "op".into(),
                    sub: "uid".into(),
                })
            })
        }
    }

    let profile = TempProfile::new();
    let a = FakeAlarmServer::default();
    let b = FakeAlarmServer::default();
    let core = ServerCore::start(profile.config()).unwrap();
    let old = core
        .set_alarm_server(&a.serve().await, None, READ_KEY)
        .unwrap();
    let new_url = b.serve().await;
    let url = support::serve(&core).await;
    let terminal = support::register(&core, &url, "運転室").await;
    let account = Arc::new(PausedAccount::default());
    core.enable_scada_ack(Arc::new(LocalIssuer(account.clone())), Default::default())
        .unwrap();
    let client = HttpClient::new(&support::target(&core, &url))
        .unwrap()
        .with_key(terminal.terminal_key);
    let _connected = client.subscribe().await.unwrap();
    let session = client
        .scada_ack_login(&AlarmLoginRequest {
            connection_id: old,
            username: "op".into(),
            password: AlarmPassword::new("test"),
        })
        .await
        .unwrap();
    let request = AlarmAckRequest {
        connection_id: old,
        items: vec![scada_server::AlarmAckItem {
            id: "a".into(),
            occurrence: "o".into(),
            recurrence: 1,
        }],
    };
    account.pause.store(true, Ordering::SeqCst);
    let switch = async {
        account.checking.notified().await;
        core.set_alarm_server(&new_url, None, READ_KEY).unwrap();
        account.resume.notify_one();
    };
    let (answer, ()) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        tokio::join!(client.alarm_ack(&request, &session.token), switch)
    })
    .await
    .expect("ACK did not revalidate");
    assert_eq!(answer.unwrap_err().code, ErrorCode::AlarmConnectionChanged);
    assert_eq!(
        client
            .alarm_ack(&request, &session.token)
            .await
            .unwrap_err()
            .code,
        ErrorCode::AlarmConnectionChanged
    );
    assert!(a.relayed_to(ACK).is_empty());
    assert!(b.relayed_to(ACK).is_empty());
}
