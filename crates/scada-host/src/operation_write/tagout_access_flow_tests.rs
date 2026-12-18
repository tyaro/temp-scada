//! The host's check of who places and removes tags (design
//! `tagout-operator-identity.md` §3, §4, §9, PR 3b) with the real server
//! core: the server's terminal (in process) and a shared terminal over the
//! LAN listener of a server without the shared identity.
//!
//! The shared terminal's statement is checked only here, before the send:
//! a logout or a lost permission on the terminal after the send is not seen
//! by the server (§4), so it is not tested as refused there.
use scada_server::{
    Caller, ErrorCode, RemoveTag, ServerPhase, TagUser, TagUserSource, TerminalClient,
};

use super::super::tests::{COMMAND_TAG, PROJECT_ID, PUMP};
use super::tagout_acceptance_tests::Lan;
use super::tagout_flow_tests::tag_of;
use super::*;
use crate::tagout_access::{change_tag, operator_key, TagChange, NO_OPERATOR_KEY};

fn place() -> TagChange {
    TagChange::Place(tag_of(PROJECT_ID, PUMP, &[COMMAND_TAG]))
}

impl Fixture {
    async fn change(
        &self,
        client: &TerminalClient,
        change: TagChange,
    ) -> Result<EquipmentTag, ServerError> {
        let expected = self.operator_now().await;
        change_tag(Some(&self.auth), client, change, &expected).await
    }

    /// The key the tag dialog keeps when it opens on an up-to-date screen
    /// (`auth_resolve`'s `operatorKey`; nobody before operation).
    async fn operator_now(&self) -> String {
        if self.auth.phase().await != crate::auth_phase::AuthPhase::Operational {
            return NO_OPERATOR_KEY.to_owned();
        }
        let current = self.auth.auth().current().await.unwrap();
        operator_key(current.as_ref().map(|current| &current.session))
    }

    fn embedded(&self) -> TerminalClient {
        TerminalClient::Embedded(self.server.client())
    }

    fn tag_rows(&self) -> usize {
        self.server.tag_history(1000).unwrap().len()
    }

    async fn add_operator(&self, username: &str, role: Role, operate: bool) {
        self.auth
            .auth()
            .users()
            .create_user(username, "correct-horse-2", "運転員", role)
            .await
            .unwrap();
        let keys: &[&str] = if operate { &[EQUIPMENT_OPERATE] } else { &[] };
        self.grant(username, keys).await;
    }

    async fn login_as(&self, username: &str) {
        self.auth.auth().logout().await;
        assert!(matches!(
            self.auth
                .auth()
                .login(username, "correct-horse-2")
                .await
                .unwrap(),
            crate::auth::LoginOutcome::LoggedIn(_)
        ));
    }
}

use crate::auth::EQUIPMENT_OPERATE;
use scada_server::{EquipmentTag, ServerError};

#[tokio::test]
async fn the_server_terminal_places_without_a_login_before_operation() {
    let fx = Fixture::new().await;
    let tag = fx.change(&fx.embedded(), place()).await.unwrap();
    assert_eq!(tag.placed_by_source, TagUserSource::None);
    let row = &fx.server.tag_history(1).unwrap()[0];
    assert_eq!(row.phase, ServerPhase::Commissioning);
}

#[tokio::test]
async fn in_operation_the_server_terminal_asks_a_user_holding_the_permission() {
    let fx = Fixture::new().await;
    fx.transition().await;
    let client = fx.embedded();
    // The Admin without the permission, then nobody logged in.
    let refused = fx.change(&client, place()).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::AlarmPermissionDenied);
    fx.auth.auth().logout().await;
    let refused = fx.change(&client, place()).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::AlarmPermissionDenied);
    // Refused here: nothing changed and nothing recorded.
    assert!(fx.server.tags().unwrap().tags.is_empty());
    assert_eq!(fx.tag_rows(), 0);
    // A Viewer holding it places, recorded as the local account.
    fx.add_operator("op", Role::Viewer, true).await;
    fx.login_as("op").await;
    let tag = fx.change(&client, place()).await.unwrap();
    assert_eq!(tag.placed_by, "op");
    assert_eq!(tag.placed_by_source, TagUserSource::Local);
    assert_eq!(
        fx.server.tag_history(1).unwrap()[0].phase,
        ServerPhase::Operational
    );
    // Another account removes it only with a reason.
    fx.add_operator("op2", Role::Editor, true).await;
    fx.login_as("op2").await;
    let remove = |reason: Option<&str>| {
        TagChange::Remove(RemoveTag {
            project_id: PROJECT_ID.into(),
            equipment_id: PUMP.into(),
            tag_id: tag.id,
            reason: reason.map(Into::into),
        })
    };
    let refused = fx.change(&client, remove(None)).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::InvalidRequest);
    fx.change(&client, remove(Some("交代"))).await.unwrap();
}

#[tokio::test]
async fn a_change_while_the_server_terminal_waits_for_the_gate_changes_no_tag() {
    for case in ["logout", "revoked", "another user"] {
        let fx = Fixture::new().await;
        fx.transition().await;
        fx.add_operator("op", Role::Viewer, true).await;
        fx.add_operator("op2", Role::Viewer, true).await;
        fx.login_as("op").await;
        // A tag operation of another caller holds the write gate.
        let held = fx.server.tag_turn(&Caller::Embedded).await.unwrap();
        let client = fx.embedded();
        let auth = fx.auth.clone();
        let expected = fx.operator_now().await;
        let waiting =
            tokio::spawn(async move { change_tag(Some(&auth), &client, place(), &expected).await });
        tokio::time::timeout(Duration::from_secs(5), async {
            while fx.server.write_gate_waiting() != (1, 0) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        // The lock order: the auth's lock is free while the gate is waited for.
        let gate = tokio::time::timeout(Duration::from_secs(1), fx.auth.gate())
            .await
            .expect("the auth's lock is not held while the write gate is waited for");
        drop(gate);
        match case {
            "logout" => {
                fx.auth.auth().logout().await;
            }
            "revoked" => fx.grant("op", &[]).await,
            _ => fx.login_as("op2").await,
        }
        drop(held);
        let refused = tokio::time::timeout(Duration::from_secs(5), waiting)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err();
        let expected = if case == "revoked" {
            ErrorCode::AlarmPermissionDenied
        } else {
            ErrorCode::AlarmSessionExpired
        };
        assert_eq!(refused.code, expected, "{case}");
        assert!(fx.server.tags().unwrap().tags.is_empty(), "{case}");
        assert_eq!(fx.tag_rows(), 0, "{case}");
    }
}

/// #594 owner: the login changed on the host while the screen still showed
/// the user who opened the dialog. The dialog sends the key it kept; the
/// host admits another user and refuses it, changing nothing.
#[tokio::test]
async fn a_dialog_opened_by_another_user_changes_no_tag() {
    let fx = Fixture::new().await;
    let lan = Lan::bind(&fx.server).await;
    let shared = lan.terminal(&fx.server, "B 端末").await;
    // Before operation: only nobody, as the dialog shows it.
    for client in [fx.embedded(), shared.clone()] {
        let refused = change_tag(Some(&fx.auth), &client, place(), "local:1")
            .await
            .unwrap_err();
        assert_eq!(refused.code, ErrorCode::AlarmSessionExpired);
    }
    fx.transition().await;
    fx.add_operator("op", Role::Viewer, true).await;
    fx.add_operator("op2", Role::Viewer, true).await;
    fx.login_as("op").await;
    let opened = fx.operator_now().await;
    assert!(opened.starts_with("local:"), "{opened}");
    // The host logs in another user; the screen has not caught up.
    fx.login_as("op2").await;
    let rows = fx.tag_rows();
    let revision =
        || std::fs::read_to_string(fx.server_dir().join(scada_server::TAGOUT_REVISION_FILE)).ok();
    let before = revision();
    for client in [fx.embedded(), shared.clone()] {
        let refused = change_tag(Some(&fx.auth), &client, place(), &opened)
            .await
            .unwrap_err();
        assert_eq!(refused.code, ErrorCode::AlarmSessionExpired);
        // Neither the tags, the revision nor the history changed.
        assert!(fx.server.tags().unwrap().tags.is_empty());
        assert_eq!(revision(), before);
        assert_eq!(fx.tag_rows(), rows);
    }
    // The dialog opened again by the user now: placed as before.
    let tag = fx.change(&fx.embedded(), place()).await.unwrap();
    assert_eq!(tag.placed_by, "op2");
}

#[tokio::test]
async fn a_shared_terminal_states_its_user_to_a_server_without_the_shared_identity() {
    let fx = Fixture::new().await;
    let lan = Lan::bind(&fx.server).await;
    let shared = lan.terminal(&fx.server, "B 端末").await;
    // Before operation: no login, recorded as nobody logged in.
    let tag = fx.change(&shared, place()).await.unwrap();
    assert_eq!(tag.placed_by_source, TagUserSource::None);
    let remove = TagChange::Remove(RemoveTag {
        project_id: PROJECT_ID.into(),
        equipment_id: PUMP.into(),
        tag_id: tag.id,
        reason: None,
    });
    fx.change(&shared, remove).await.unwrap();
    fx.transition().await;
    let rows = fx.tag_rows();
    // Refused before the send: no login, no permission. Not recorded.
    let refused = fx.change(&shared, place()).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::AlarmPermissionDenied);
    fx.auth.auth().logout().await;
    let refused = fx.change(&shared, place()).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::AlarmPermissionDenied);
    assert_eq!(fx.tag_rows(), rows);
    // A Viewer holding the permission: the server records the statement.
    fx.add_operator("op", Role::Viewer, true).await;
    fx.login_as("op").await;
    let id = fx
        .auth
        .auth()
        .current()
        .await
        .unwrap()
        .unwrap()
        .session
        .identity()
        .id;
    let tag = fx.change(&shared, place()).await.unwrap();
    assert_eq!(tag.placed_by, "op");
    assert_eq!(tag.placed_by_source, TagUserSource::Claimed);
    let terminal = tag.placed_from.id.expect("the shared terminal");
    assert_eq!(tag.placed_by_id, Some(format!("{terminal}/{id}")));
    // Not the server's terminal's own user of the same row id.
    assert!(!tag
        .placed_by_user()
        .is_same_person(&TagUser::local("op", id)));
}

#[tokio::test]
async fn an_auth_lock_held_past_the_bound_refuses_the_tag_and_frees_the_write_gate() {
    let fx = Fixture::new().await;
    fx.transition().await;
    fx.add_operator("op", Role::Viewer, true).await;
    fx.login_as("op").await;
    // Another caller holds the write gate; the tag waits for it.
    let held = fx.server.tag_turn(&Caller::Embedded).await.unwrap();
    let client = fx.embedded();
    let auth = fx.auth.clone();
    let expected = fx.operator_now().await;
    let waiting =
        tokio::spawn(async move { change_tag(Some(&auth), &client, place(), &expected).await });
    let server = &fx.server;
    let queued = |tags: usize| async move {
        tokio::time::timeout(Duration::from_secs(5), async {
            while server.write_gate_waiting() != (tags, 0) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap()
    };
    queued(1).await;
    // An auth change holds the transition lock (waiting for its database,
    // say), and a later caller waits for the write gate behind the tag.
    let lock = fx.auth.gate().await;
    let later = fx.server.client();
    let next = tokio::spawn(async move { later.tag_turn().await.map(drop) });
    queued(2).await;
    drop(held);
    // The tag has the gate and waits for the lock: past the bound, it is
    // refused without changing anything, and the gate passes on.
    tokio::time::pause();
    tokio::time::advance(scada_server::TAG_CHECK_BOUND + Duration::from_millis(1)).await;
    let refused = tokio::time::timeout(Duration::from_secs(30), waiting)
        .await
        .expect("refused within the bound")
        .unwrap()
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::AuthUnavailable);
    next.await
        .unwrap()
        .expect("the later caller has the write gate");
    tokio::time::resume();
    drop(lock);
    assert!(fx.server.tags().unwrap().tags.is_empty());
    assert_eq!(fx.tag_rows(), 0);
}

/// A TCP proxy in front of `upstream` whose answers to the terminal are
/// held until `release` is set (the server's answer to the identity check,
/// say, before the tag request or the write is sent).
pub(super) async fn holding_proxy(upstream: &str) -> (String, tokio::sync::watch::Sender<bool>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let upstream = url::Url::parse(upstream).unwrap();
    let to = format!(
        "{}:{}",
        upstream.host_str().unwrap(),
        upstream.port().unwrap()
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut url = upstream.clone();
    url.set_port(Some(listener.local_addr().unwrap().port()))
        .unwrap();
    let (release, released) = tokio::sync::watch::channel(false);
    tokio::spawn(async move {
        while let Ok((inbound, _)) = listener.accept().await {
            let outbound = tokio::net::TcpStream::connect(&to).await.unwrap();
            let (mut in_read, mut in_write) = inbound.into_split();
            let (mut out_read, mut out_write) = outbound.into_split();
            tokio::spawn(async move { tokio::io::copy(&mut in_read, &mut out_write).await });
            let mut released = released.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 16 * 1024];
                loop {
                    let n = match out_read.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    if released.wait_for(|r| *r).await.is_err() {
                        break;
                    }
                    if in_write.write_all(&buf[..n]).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    (url.to_string(), release)
}

#[tokio::test]
async fn a_logout_before_a_shared_terminal_starts_the_send_sends_nothing() {
    let fx = Fixture::new().await;
    let lan = Lan::bind(&fx.server).await;
    let (url, release) = holding_proxy(&lan.target.url).await;
    let shared = lan.terminal_through(&fx.server, "B 端末", &url).await;
    fx.transition().await;
    fx.add_operator("op", Role::Viewer, true).await;
    fx.login_as("op").await;
    let rows = fx.tag_rows();
    // Admitted and checked again; the terminal then waits for its server's
    // answer before the tag request is sent.
    let client = shared.clone();
    let auth = fx.auth.clone();
    let expected = fx.operator_now().await;
    let sending =
        tokio::spawn(async move { change_tag(Some(&auth), &client, place(), &expected).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    // A logout under the transition lock before the send starts.
    {
        let _lock = fx.auth.gate().await;
        fx.auth.auth().logout().await;
    }
    release.send_replace(true);
    let refused = tokio::time::timeout(Duration::from_secs(10), sending)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::AlarmSessionExpired);
    // The server never saw it: no tag, no refusal row.
    assert!(fx.server.tags().unwrap().tags.is_empty());
    assert_eq!(fx.tag_rows(), rows);
}
