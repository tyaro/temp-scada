//! Who places and removes tags from a shared terminal (design
//! `tagout-operator-identity.md` §3, §4, §9, PR 3b), over the real HTTP
//! route: the shared identity's proof (`X-Scada-Desktop`) checked by the
//! server before and again under the write gate, the statement of a
//! terminal when the server has no shared identity, and the refusals that
//! change no tag. The equipment writes share the role rule.
mod support;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use scada_server::ack_access::desktop::{Handle, Identity};
use scada_server::ack_access::{Account, Check, Issuer, Principal};
use scada_server::{
    ClaimedUser, ErrorCode, HttpClient, PlaceTag, RemoveTag, ServerClient, ServerCore, ServerError,
    ServerPhase, StoredRegistration, TagEventKind, TagOperator, TagUserSource,
};
use support::{MockHub, TempProfile};

/// A person of the test issuer, changed while logged in.
#[derive(Clone)]
struct Person {
    username: String,
    sub: String,
    role: String,
    operate: bool,
}

#[derive(Default)]
struct Directory {
    people: Mutex<HashMap<String, Person>>,
    /// Every check after this is set never answers.
    hang: AtomicBool,
}

impl Directory {
    fn set(&self, login: &str, username: &str, sub: &str, role: &str, operate: bool) {
        self.people.lock().unwrap().insert(
            login.into(),
            Person {
                username: username.into(),
                sub: sub.into(),
                role: role.into(),
                operate,
            },
        );
    }

    fn change(&self, login: &str, change: impl FnOnce(&mut Person)) {
        change(self.people.lock().unwrap().get_mut(login).unwrap());
    }
}

struct TestIssuer(Arc<Directory>);
struct TestAccount(String, Arc<Directory>);

impl Issuer for TestIssuer {
    fn runtime_ack_enabled(&self) -> bool {
        true
    }
    fn login<'a>(&'a self, name: &'a str, _: &'a str) -> Check<'a, Arc<dyn Account>> {
        Box::pin(async move {
            Ok(Arc::new(TestAccount(name.into(), self.0.clone())) as Arc<dyn Account>)
        })
    }
}

impl Account for TestAccount {
    fn desktop(&self) -> Check<'_, Identity> {
        Box::pin(async move {
            if self.1.hang.load(Ordering::SeqCst) {
                std::future::pending::<()>().await;
            }
            let person = self.1.people.lock().unwrap().get(&self.0).cloned();
            let person = person.ok_or_else(|| {
                ServerError::new(ErrorCode::AlarmSessionExpired, "no such session")
            })?;
            Ok(Identity {
                issuer: "site".into(),
                sub: person.sub,
                username: person.username,
                display_name: String::new(),
                role: person.role,
                operate: person.operate,
                alarm_ack: false,
            })
        })
    }
    fn check(&self) -> Check<'_, Principal> {
        Box::pin(async { Ok(Principal::Guest) })
    }
}

fn place(equipment: &str) -> PlaceTag {
    PlaceTag {
        project_id: "project-1".into(),
        project_digest: "sha256:0".into(),
        equipment_id: equipment.into(),
        equipment_code: format!("{equipment}-code"),
        targets: vec!["T1".into()],
        reason: "点検中".into(),
    }
}

fn remove(equipment: &str, tag: scada_server::TagId, reason: Option<&str>) -> RemoveTag {
    RemoveTag {
        project_id: "project-1".into(),
        equipment_id: equipment.into(),
        tag_id: tag,
        reason: reason.map(Into::into),
    }
}

struct Site {
    core: ServerCore,
    url: String,
    people: Arc<Directory>,
    a: StoredRegistration,
    ca: HttpClient,
    cb: HttpClient,
    /// A proof is checked only for a connected terminal.
    _events: Vec<scada_server::HttpEvents>,
}

/// A served core with two registered terminals; with the shared identity
/// when `shared`.
async fn site(profile: &TempProfile, shared: bool) -> Site {
    let core = ServerCore::start(profile.config()).unwrap();
    let url = support::serve(&core).await;
    let a = support::register(&core, &url, "甲").await;
    let b = support::register(&core, &url, "乙").await;
    let client = HttpClient::new(&support::target(&core, &url)).unwrap();
    let people = Arc::new(Directory::default());
    people.set("op", "運転員", "uid-op", "viewer", true);
    people.set("chief", "管理者", "uid-chief", "admin", false);
    people.set("twin", "運転員", "uid-twin", "editor", true);
    if shared {
        core.enable_scada_ack(Arc::new(TestIssuer(people.clone())), Default::default())
            .unwrap();
    }
    let ca = client.clone().with_key(a.terminal_key.clone());
    let cb = client.with_key(b.terminal_key);
    let events = vec![ca.subscribe().await.unwrap(), cb.subscribe().await.unwrap()];
    Site {
        core,
        url,
        people,
        ca,
        cb,
        a,
        _events: events,
    }
}

impl Site {
    async fn login(&self, name: &str) -> Handle {
        self.ca.desktop_login(name, "test").await.unwrap()
    }

    fn revision(&self) -> u64 {
        *self.core.tag_changes().borrow()
    }

    /// The newest history row.
    fn last(&self) -> scada_server::TagEvent {
        self.core.tag_history(1).unwrap().remove(0)
    }

    /// A raw request to the route, as a terminal that skips the screen.
    async fn raw(
        &self,
        path: &str,
        body: serde_json::Value,
        handle: Option<&str>,
    ) -> (reqwest::StatusCode, serde_json::Value) {
        let mut request = reqwest::Client::new()
            .post(format!("{}{path}", self.url))
            .bearer_auth(self.a.terminal_key.as_str())
            .json(&body);
        if let Some(handle) = handle {
            request = request.header("X-Scada-Desktop", handle);
        }
        let response = request.send().await.unwrap();
        let status = response.status();
        let body: serde_json::Value = response.json().await.unwrap();
        (status, body["error"].clone())
    }
}

fn code(result: Result<scada_server::EquipmentTag, ServerError>) -> ErrorCode {
    result.expect_err("refused").code
}

#[tokio::test]
async fn a_server_with_the_shared_identity_refuses_every_request_without_a_valid_proof() {
    let profile = TempProfile::new();
    let site = site(&profile, true).await;
    let none = TagOperator::Unauthenticated;
    let claimed = TagOperator::Claimed(ClaimedUser {
        name: "運転員".into(),
        user_id: 3,
    });
    // No proof, or only a statement (development phase of the terminal,
    // or an older one): refused and recorded with nobody logged in.
    for operator in [&none, &claimed] {
        let refused = site.ca.place_tag(&place("e1"), operator).await;
        assert_eq!(code(refused), ErrorCode::AlarmPermissionDenied);
        let row = site.last();
        assert_eq!(row.kind, TagEventKind::Refused);
        assert_eq!(row.user_source, TagUserSource::None);
        assert_eq!(row.phase, ServerPhase::Operational);
    }
    // The same over the route directly, without the client.
    let body = serde_json::to_value(place("e1")).unwrap();
    let (status, answer) = site.raw("/api/v1/tagout/place", body.clone(), None).await;
    assert!(!status.is_success());
    assert_eq!(answer["code"], "alarm_permission_denied");
    let mut stated = body.clone();
    stated["claimedBy"] = serde_json::json!({"name": "運転員", "userId": 3});
    let (_, answer) = site.raw("/api/v1/tagout/place", stated, None).await;
    assert_eq!(answer["code"], "alarm_permission_denied");
    // Another terminal's proof, an unknown proof, a logged-out proof.
    let op = site.login("op").await;
    assert_eq!(
        code(
            site.cb
                .place_tag(&place("e1"), &TagOperator::Desktop(op.clone()))
                .await
        ),
        ErrorCode::AlarmSessionExpired
    );
    let (_, answer) = site
        .raw(
            "/api/v1/tagout/place",
            body.clone(),
            Some("desktop_unknown"),
        )
        .await;
    assert_eq!(answer["code"], "alarm_session_expired");
    site.ca.desktop_logout(&op).await.unwrap();
    let refused = site
        .ca
        .place_tag(&place("e1"), &TagOperator::Desktop(op))
        .await;
    assert_eq!(code(refused), ErrorCode::AlarmSessionExpired);
    // A proof and a statement together are a malformed request.
    let op = site.login("op").await;
    let handle = serde_json::to_value(&op).unwrap();
    let mut both = body.clone();
    both["claimedBy"] = serde_json::json!({"name": "運転員", "userId": 3});
    let (_, answer) = site
        .raw("/api/v1/tagout/place", both, handle.as_str())
        .await;
    assert_eq!(answer["code"], "invalid_request");
    assert!(site.core.tags().unwrap().tags.is_empty());
    assert_eq!(site.revision(), 0);
}

#[tokio::test]
async fn the_role_and_the_permission_decide_for_every_role() {
    let profile = TempProfile::new();
    let site = site(&profile, true).await;
    // Without the permission: an Admin, an Editor, a Viewer.
    for (login, role) in [("chief", "admin"), ("twin", "editor"), ("op", "viewer")] {
        site.people.change(login, |p| {
            p.role = role.into();
            p.operate = false;
        });
        let handle = site.login(login).await;
        let refused = site
            .ca
            .place_tag(&place("e1"), &TagOperator::Desktop(handle))
            .await;
        assert_eq!(code(refused), ErrorCode::AlarmPermissionDenied, "{role}");
    }
    // A guest, or a role this version does not know, holding the
    // permission (changed while logged in: a guest cannot log in).
    for role in ["guest", "operator"] {
        site.people.change("op", |p| {
            p.role = "viewer".into();
            p.operate = true;
        });
        let handle = site.login("op").await;
        site.people.change("op", |p| p.role = role.into());
        let refused = site
            .ca
            .place_tag(&place("e1"), &TagOperator::Desktop(handle))
            .await;
        assert_eq!(code(refused), ErrorCode::AlarmPermissionDenied, "{role}");
        // The proof still names the person: the refusal keeps them (§5).
        let row = site.last();
        assert_eq!(row.kind, TagEventKind::Refused, "{role}");
        assert_eq!(row.user_source, TagUserSource::Verified, "{role}");
        assert_eq!(row.user, "運転員", "{role}");
    }
    assert!(site.core.tags().unwrap().tags.is_empty());
    assert_eq!(site.revision(), 0);
    // A Viewer holding the permission places it, recorded as verified.
    site.people.change("op", |p| p.role = "viewer".into());
    let op = TagOperator::Desktop(site.login("op").await);
    let tag = site.ca.place_tag(&place("e1"), &op).await.unwrap();
    assert_eq!(tag.placed_by, "運転員");
    assert_eq!(tag.placed_by_source, TagUserSource::Verified);
    assert_eq!(site.last().phase, ServerPhase::Operational);
    // Another person of the same name is not the one who placed it.
    site.people.change("twin", |p| p.operate = true);
    let twin = TagOperator::Desktop(site.login("twin").await);
    let refused = site.ca.remove_tag(&remove("e1", tag.id, None), &twin).await;
    assert_eq!(code(refused), ErrorCode::InvalidRequest);
    // The same person under a new name is.
    site.people.change("op", |p| p.username = "運転員B".into());
    let op = TagOperator::Desktop(site.login("op").await);
    let removed = site
        .ca
        .remove_tag(&remove("e1", tag.id, None), &op)
        .await
        .unwrap();
    assert_eq!(removed.id, tag.id);
    assert_eq!(site.last().user, "運転員B");
}

/// Places a tag from terminal 甲 while a write holds the gate, applies
/// `meanwhile` once the tag waits, and returns its answer.
async fn waiting_tag(
    site: &Site,
    operator: TagOperator,
    meanwhile: impl FnOnce(),
) -> Result<scada_server::EquipmentTag, ServerError> {
    let (_reader, seen) = support::seen(&site.core, support::HUB_A).await;
    let hub = MockHub::holding();
    site.core.set_hub_writer(Some(hub.writer()));
    let writer = site.core.client();
    let write =
        tokio::spawn(async move { writer.write(&seen.request("e9", "T2", "hold-1")).await });
    tokio::time::timeout(Duration::from_secs(5), hub.entered.notified())
        .await
        .unwrap();
    let ca = site.ca.clone();
    let tag = tokio::spawn(async move { ca.place_tag(&place("e1"), &operator).await });
    until_waiting(&site.core, 1, 0).await;
    meanwhile();
    hub.release();
    write.await.unwrap().unwrap();
    tokio::time::timeout(Duration::from_secs(10), tag)
        .await
        .unwrap()
        .unwrap()
}

async fn until_waiting(core: &ServerCore, tags: usize, writes: usize) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while core.write_gate_waiting() != (tags, writes) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("expected {tags} tags and {writes} writes waiting"));
}

#[tokio::test]
async fn a_change_while_the_tag_waits_for_the_gate_changes_no_tag() {
    type Change = fn(&Site, &Handle);
    let cases: [(&str, Change, ErrorCode); 4] = [
        (
            "logout",
            |site, _| site.people.people.lock().unwrap().clear(),
            ErrorCode::AlarmSessionExpired,
        ),
        (
            "guest",
            |site, _| site.people.change("op", |p| p.role = "guest".into()),
            ErrorCode::AlarmPermissionDenied,
        ),
        (
            "revoked permission",
            |site, _| site.people.change("op", |p| p.operate = false),
            ErrorCode::AlarmPermissionDenied,
        ),
        (
            "another user",
            |site, _| site.people.change("op", |p| p.sub = "uid-other".into()),
            ErrorCode::AlarmSessionExpired,
        ),
    ];
    for (name, change, expected) in cases {
        let profile = TempProfile::new();
        let site = site(&profile, true).await;
        let handle = site.login("op").await;
        let answer = waiting_tag(&site, TagOperator::Desktop(handle.clone()), || {
            change(&site, &handle)
        })
        .await;
        assert_eq!(code(answer), expected, "{name}");
        assert!(site.core.tags().unwrap().tags.is_empty(), "{name}");
        assert_eq!(site.revision(), 0, "{name}");
    }
    // The terminal revoked while waiting.
    let profile = TempProfile::new();
    let site = site(&profile, true).await;
    let handle = site.login("op").await;
    let id = site.a.terminal_id;
    let answer = waiting_tag(&site, TagOperator::Desktop(handle), || {
        site.core.revoke_terminal(id).unwrap();
    })
    .await;
    assert_eq!(code(answer), ErrorCode::UnknownTerminal);
    assert!(site.core.tags().unwrap().tags.is_empty());
}

#[tokio::test]
async fn a_second_check_that_does_not_answer_is_refused_in_time_and_frees_the_gate() {
    let profile = TempProfile::new();
    let site = site(&profile, true).await;
    let op = TagOperator::Desktop(site.login("op").await);
    let (_reader, seen) = support::seen(&site.core, support::HUB_A).await;
    let hub = MockHub::holding();
    site.core.set_hub_writer(Some(hub.writer()));
    let writer = site.core.client();
    let first = tokio::spawn(async move { writer.write(&seen.request("e9", "T2", "w-1")).await });
    tokio::time::timeout(Duration::from_secs(5), hub.entered.notified())
        .await
        .unwrap();
    let ca = site.ca.clone();
    let tag = tokio::spawn(async move { ca.place_tag(&place("e1"), &op).await });
    until_waiting(&site.core, 1, 0).await;
    let writer = site.core.client();
    let second = tokio::spawn(async move { writer.write(&seen.request("e8", "T3", "w-2")).await });
    until_waiting(&site.core, 1, 1).await;
    site.people.hang.store(true, Ordering::SeqCst);
    let started = std::time::Instant::now();
    hub.release();
    first.await.unwrap().unwrap();
    let answer = tokio::time::timeout(Duration::from_secs(10), tag)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(code(answer), ErrorCode::AuthUnavailable);
    assert!(started.elapsed() < Duration::from_secs(9));
    assert!(site.core.tags().unwrap().tags.is_empty());
    // The write waiting behind the tag goes on.
    hub.release();
    tokio::time::timeout(Duration::from_secs(5), second)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(hub.calls().len(), 2);
}

#[tokio::test]
async fn writes_refuse_a_guest_and_an_unknown_role_at_entry_and_before_the_send() {
    let profile = TempProfile::new();
    let site = site(&profile, true).await;
    let (_reader, seen) = support::seen(&site.core, support::HUB_A).await;
    let hub = MockHub::accepting();
    site.core.set_hub_writer(Some(hub.writer()));
    let mut request = seen.request("e1", "T1", "w-1");
    request.user = "運転員".into();
    for role in ["guest", "operator"] {
        site.people.change("op", |p| p.role = "viewer".into());
        let handle = site.login("op").await;
        site.people.change("op", |p| p.role = role.into());
        let refused = site.ca.write_as(&request, Some(&handle)).await;
        assert_eq!(refused.unwrap_err().code, ErrorCode::AlarmPermissionDenied);
    }
    assert!(hub.calls().is_empty());
    // A Viewer holding the permission writes, as before.
    site.people.change("op", |p| p.role = "viewer".into());
    let handle = site.login("op").await;
    site.ca.write_as(&request, Some(&handle)).await.unwrap();
    assert_eq!(hub.calls().len(), 1);
    // Demoted to a guest while the write waits for the gate.
    let held = MockHub::holding();
    site.core.set_hub_writer(Some(held.writer()));
    let writer = site.core.client();
    let first = tokio::spawn(async move { writer.write(&seen.request("e9", "T2", "w-9")).await });
    tokio::time::timeout(Duration::from_secs(5), held.entered.notified())
        .await
        .unwrap();
    request.correlation_id = "w-2".into();
    let ca = site.ca.clone();
    let waiting = tokio::spawn(async move { ca.write_as(&request, Some(&handle)).await });
    until_waiting(&site.core, 0, 1).await;
    site.people.change("op", |p| p.role = "guest".into());
    held.release();
    first.await.unwrap().unwrap();
    let refused = waiting.await.unwrap();
    assert_eq!(refused.unwrap_err().code, ErrorCode::AlarmPermissionDenied);
    assert_eq!(held.calls().len(), 1, "only the holding write was sent");
}

#[tokio::test]
async fn without_the_shared_identity_the_statement_is_recorded_as_claimed() {
    let profile = TempProfile::new();
    let site = site(&profile, false).await;
    let claimed = TagOperator::Claimed(ClaimedUser {
        name: "佐藤".into(),
        user_id: 4,
    });
    let tag = site.ca.place_tag(&place("e1"), &claimed).await.unwrap();
    assert_eq!(tag.placed_by, "佐藤");
    assert_eq!(tag.placed_by_source, TagUserSource::Claimed);
    assert_eq!(
        tag.placed_by_id.as_deref(),
        Some(format!("{}/4", site.a.terminal_id).as_str())
    );
    assert_eq!(site.last().phase, ServerPhase::Operational);
    // Refused by the tags themselves (already tagged, a stale tag), the
    // row names nobody: a statement is not a verified user (§5).
    for refused in [
        code(site.ca.place_tag(&place("e1"), &claimed).await),
        code(
            site.ca
                .remove_tag(
                    &remove("e1", scada_server::TagId::generate(), None),
                    &claimed,
                )
                .await,
        ),
    ] {
        assert!(
            matches!(refused, ErrorCode::AlreadyTagged | ErrorCode::TagChanged),
            "{refused:?}"
        );
        let row = site.last();
        assert_eq!(row.kind, TagEventKind::Refused);
        assert_eq!(row.user_source, TagUserSource::None);
        assert_eq!(row.user_id, None);
    }
    // Another row of the same name on the terminal is another person.
    let other = TagOperator::Claimed(ClaimedUser {
        name: "佐藤".into(),
        user_id: 5,
    });
    let refused = site
        .ca
        .remove_tag(&remove("e1", tag.id, None), &other)
        .await;
    assert_eq!(code(refused), ErrorCode::InvalidRequest);
    site.ca
        .remove_tag(&remove("e1", tag.id, None), &claimed)
        .await
        .unwrap();
    // A statement that is no name is malformed and not recorded.
    let rows = site.core.tag_history(100).unwrap().len();
    let nameless = TagOperator::Claimed(ClaimedUser {
        name: " ".into(),
        user_id: 4,
    });
    let refused = site.ca.place_tag(&place("e2"), &nameless).await;
    assert_eq!(code(refused), ErrorCode::InvalidRequest);
    assert_eq!(site.core.tag_history(100).unwrap().len(), rows);
    // An older terminal (no user): nobody logged in, development phase.
    // The operating note of the procedure still applies (§8).
    let tag = site
        .cb
        .place_tag(&place("e3"), &TagOperator::Unauthenticated)
        .await
        .unwrap();
    assert_eq!(tag.placed_by_source, TagUserSource::None);
    assert_eq!(site.last().phase, ServerPhase::Commissioning);
    // A host-checked user is never sent.
    let host = TagOperator::Host(scada_server::TagUser::local("x", 1));
    let refused = site.ca.place_tag(&place("e4"), &host).await;
    assert_eq!(code(refused), ErrorCode::InvalidRequest);
}

#[tokio::test]
async fn without_the_shared_identity_a_terminal_revoked_while_waiting_changes_no_tag() {
    let profile = TempProfile::new();
    let site = site(&profile, false).await;
    let id = site.a.terminal_id;
    let claimed = TagOperator::Claimed(ClaimedUser {
        name: "佐藤".into(),
        user_id: 4,
    });
    let answer = waiting_tag(&site, claimed, || {
        site.core.revoke_terminal(id).unwrap();
    })
    .await;
    assert_eq!(code(answer), ErrorCode::UnknownTerminal);
    assert!(site.core.tags().unwrap().tags.is_empty());
}

#[tokio::test]
async fn a_refusal_after_the_proof_matched_records_the_verified_user() {
    let profile = TempProfile::new();
    let site = site(&profile, true).await;
    // The proof matches, the permission is missing: the row names the user.
    site.people.change("op", |p| p.operate = false);
    let op = TagOperator::Desktop(site.login("op").await);
    let refused = site.ca.place_tag(&place("e1"), &op).await;
    assert_eq!(code(refused), ErrorCode::AlarmPermissionDenied);
    let row = site.last();
    assert_eq!(row.kind, TagEventKind::Refused);
    assert_eq!(row.user, "運転員");
    assert_eq!(row.user_source, TagUserSource::Verified);
    let refused_id = row.user_id.clone().expect("the verified user's id");
    // The same id as the user's own placement.
    site.people.change("op", |p| p.operate = true);
    let tag = site.ca.place_tag(&place("e1"), &op).await.unwrap();
    assert_eq!(tag.placed_by_id, Some(refused_id));
    // A proof that does not match: nobody logged in.
    let (_, _) = site
        .raw(
            "/api/v1/tagout/place",
            serde_json::to_value(place("e2")).unwrap(),
            Some("desktop_unknown"),
        )
        .await;
    let row = site.last();
    assert_eq!(row.kind, TagEventKind::Refused);
    assert_eq!(row.user_source, TagUserSource::None);
    assert_eq!(row.user_id, None);
}

#[tokio::test]
async fn a_second_check_records_the_user_only_when_the_same_proof_still_matches() {
    type Change = fn(&Site);
    let cases: [(&str, Change, TagUserSource); 4] = [
        // The same person, the permission revoked while waiting.
        (
            "revoked permission",
            |site| site.people.change("op", |p| p.operate = false),
            TagUserSource::Verified,
        ),
        // The same person, demoted to a guest while waiting.
        (
            "demoted to a guest",
            |site| site.people.change("op", |p| p.role = "guest".into()),
            TagUserSource::Verified,
        ),
        // Logged out: no proof now.
        (
            "logout",
            |site| site.people.people.lock().unwrap().clear(),
            TagUserSource::None,
        ),
        // Another person behind the proof: neither is known to be asking.
        (
            "another user",
            |site| site.people.change("op", |p| p.sub = "uid-other".into()),
            TagUserSource::None,
        ),
    ];
    for (name, change, source) in cases {
        let profile = TempProfile::new();
        let site = site(&profile, true).await;
        let handle = site.login("op").await;
        let answer = waiting_tag(&site, TagOperator::Desktop(handle), || change(&site)).await;
        assert!(answer.is_err(), "{name}");
        let row = site.last();
        assert_eq!(row.kind, TagEventKind::Refused, "{name}");
        assert_eq!(row.user_source, source, "{name}");
        assert_eq!(
            row.user_id.is_some(),
            source == TagUserSource::Verified,
            "{name}"
        );
    }
}
