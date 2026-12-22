use std::path::PathBuf;

use serde_json::{json, Value};

use super::*;
use crate::auth::EQUIPMENT_OPERATE;

/// A fresh app data dir under the OS temp dir, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("scada-host-desktop-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const PASSWORD: &str = "correct-horse-1";

async fn first_start() -> (TempDir, DesktopAuth) {
    let dir = TempDir::new();
    let auth = Arc::new(AuthHost::start(&dir.0).await.unwrap());
    (dir, DesktopAuth::new(auth))
}

/// The administrator made in user management by the synthetic Admin
/// session (Banto v8.0.0: no first-run setup).
async fn create_admin(desktop: &DesktopAuth) {
    desktop
        .users_create("chief", PASSWORD, "管理者", Role::Admin)
        .await
        .unwrap();
}

async fn operational() -> (TempDir, DesktopAuth) {
    let (dir, desktop) = first_start().await;
    create_admin(&desktop).await;
    desktop
        .transition_to_operational("chief", PASSWORD)
        .await
        .unwrap();
    (dir, desktop)
}

fn wire<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap()
}

#[tokio::test]
async fn the_first_start_serves_the_synthetic_admin_and_refuses_logins() {
    let (_dir, desktop) = first_start().await;
    assert_eq!(
        wire(&desktop.phase().await.unwrap()),
        json!({"phase": "initializing", "authDisabled": true, "hasAdmin": false})
    );
    assert_eq!(
        wire(&desktop.status().await.unwrap()),
        json!({"viewerPublic": false})
    );
    let resolved = desktop.resolve().await.unwrap();
    assert_eq!(
        wire(&resolved),
        json!({
            "identity": {"id": "local", "name": "ローカルユーザー", "role": "admin",
                "mayOperate": false, "operatorKey": "none"},
            "kind": "local", "checked": resolved.checked, "current": resolved.current,
            "stale": false
        })
    );

    let refused = desktop.login("chief", PASSWORD).await.unwrap();
    assert!(!refused.success && !refused.superseded);
    assert_eq!(refused.seq, resolved.current);
    // Logout is a no-op while the mode keeps the synthetic session.
    assert_eq!(desktop.logout().await.unwrap().seq, resolved.current);
    // The synthetic session owns no password.
    assert_eq!(
        wire(
            &desktop
                .change_password(PASSWORD, "another-horse-2")
                .await
                .unwrap_err()
        ),
        json!({"kind": "forbidden"})
    );
}

#[tokio::test]
async fn the_move_to_operation_needs_an_admin_made_in_user_management() {
    let (_dir, desktop) = first_start().await;
    // No administrator account: refused, the phase unchanged.
    assert_eq!(
        wire(
            &desktop
                .transition_to_operational("chief", PASSWORD)
                .await
                .unwrap_err()
        ),
        json!({"kind": "no_admin_account"})
    );
    assert_eq!(
        wire(&desktop.phase().await.unwrap()),
        json!({"phase": "initializing", "authDisabled": true, "hasAdmin": false})
    );
    // `admin` is Banto's reserved name, ignoring case.
    for name in ["admin", "Admin"] {
        assert_eq!(
            wire(
                &desktop
                    .users_create(name, PASSWORD, "", Role::Admin)
                    .await
                    .unwrap_err()
            )["kind"],
            "validation"
        );
    }
    create_admin(&desktop).await;
    assert!(desktop.phase().await.unwrap().has_admin);
    let before = desktop.resolve().await.unwrap().current;
    let moved = desktop
        .transition_to_operational("chief", PASSWORD)
        .await
        .unwrap();
    assert!(moved.signed_in);
    assert!(moved.seq > before);
    assert_eq!(
        wire(&desktop.phase().await.unwrap()),
        json!({"phase": "operational", "authDisabled": false, "hasAdmin": true})
    );
    let resolved = desktop.resolve().await.unwrap();
    assert_eq!(resolved.kind, Some("account"));
    assert_eq!(
        resolved.identity,
        Some(Identity {
            id: "chief".into(),
            name: "管理者".into(),
            role: "admin".into(),
            alarm_ack: None,
            ack_generation: None,
            may_operate: Some(false),
            operator_key: "local:2".into(),
            login_generation: Some(resolved.current),
        })
    );
    assert_eq!((resolved.checked, resolved.current), (moved.seq, moved.seq));
    // Done once: a second move is not offered.
    assert_eq!(
        wire(
            &desktop
                .transition_to_operational("chief", PASSWORD)
                .await
                .unwrap_err()
        ),
        json!({"kind": "not_allowed"})
    );
}

#[tokio::test]
async fn login_logout_and_the_own_password_change_report_the_generation() {
    let (_dir, desktop) = operational().await;
    let out = desktop.logout().await.unwrap();
    let none = desktop.resolve().await.unwrap();
    assert_eq!((none.identity, none.kind), (None, None));
    assert_eq!((none.checked, none.current), (out.seq, out.seq));

    let wrong = desktop.login("chief", "wrong-password-0").await.unwrap();
    assert_eq!(
        wire(&wrong),
        json!({
            "success": false, "error": INVALID_CREDENTIALS_MESSAGE,
            "superseded": false, "seq": out.seq
        })
    );
    let login = desktop.login("chief", PASSWORD).await.unwrap();
    assert!(login.success);
    assert_eq!(login.seq, out.seq + 1);

    let changed = desktop
        .change_password(PASSWORD, "another-horse-2")
        .await
        .unwrap();
    assert_eq!(changed.seq, login.seq + 1);
    let resolved = desktop.resolve().await.unwrap();
    assert_eq!(resolved.kind, Some("account"));
    assert_eq!(resolved.current, changed.seq);
    // A wrong current password is Banto's validation error.
    assert_eq!(
        wire(
            &desktop
                .change_password(PASSWORD, "third-horse-3")
                .await
                .unwrap_err()
        )["kind"],
        "validation"
    );
}

#[tokio::test]
async fn a_failed_move_reports_its_kind() {
    let (_dir, desktop) = first_start().await;
    create_admin(&desktop).await;
    // Unknown credentials are refused before step 1.
    assert_eq!(
        wire(
            &desktop
                .transition_to_operational("", PASSWORD)
                .await
                .unwrap_err()
        ),
        json!({"kind": "invalid_credentials"})
    );
    assert_eq!(desktop.phase().await.unwrap().phase, "initializing");
    desktop
        .transition_to_operational("chief", PASSWORD)
        .await
        .unwrap();
    assert_eq!(desktop.phase().await.unwrap().phase, "operational");
}

#[test]
fn errors_serialize_as_banto_error_bodies() {
    assert_eq!(
        wire(&CommandError::Unavailable(startup_reason(
            &StartupError::PhaseLost
        ))),
        json!({"kind": "auth_unavailable", "reason": "phase_lost"})
    );
    assert_eq!(
        wire(&CommandError::Unavailable(startup_reason(
            &StartupError::AuthDbOutdated
        ))),
        json!({"kind": "auth_unavailable", "reason": "auth_db_outdated"})
    );
    assert_eq!(
        wire(&CommandError::Unavailable(startup_reason(
            &StartupError::AuthDbRefused(BantoError::Other("edited".to_string()))
        ))),
        json!({"kind": "auth_unavailable", "reason": "auth_db_refused"})
    );
    assert_eq!(
        wire(&CommandError::from(TransitionError::Busy)),
        json!({"kind": "busy"})
    );
    assert_eq!(
        wire(&CommandError::from(TransitionError::NoAdminAccount)),
        json!({"kind": "no_admin_account"})
    );
    assert_eq!(
        wire(&CommandError::from(BantoError::Unauthorized)),
        json!({"kind": "unauthorized"})
    );
    assert_eq!(
        wire(&CommandError::from(AuthChangeError::Busy)),
        json!({"kind": "busy"})
    );
    assert_eq!(
        wire(&CommandError::from(AuthChangeError::NotAllowed)),
        json!({"kind": "not_allowed"})
    );
    assert_eq!(
        wire(&CommandError::from(AuthChangeError::Forbidden)),
        json!({"kind": "forbidden"})
    );
}

/// Tauri runs each async command as a spawned task: every command future
/// must be `Send`, with and without a gate.
#[allow(dead_code)]
fn every_command_future_is_send(desktop: &DesktopAuth) {
    fn send<T: Send>(_: T) {}
    send(desktop.status());
    send(desktop.phase());
    send(desktop.login("", ""));
    send(desktop.logout());
    send(desktop.resolve());
    send(desktop.change_password("", ""));
    send(desktop.transition_to_operational("", ""));
    send(desktop.users_list());
    send(desktop.users_create("", "", "", Role::Viewer));
    send(desktop.users_update(0, "", Role::Viewer, None));
    send(desktop.users_reset_password(0, ""));
    send(desktop.users_delete(0));
    send(desktop.auth_config_get());
    send(desktop.auth_config_apply(false, Role::Admin));
}

#[tokio::test]
async fn the_phase_is_read_as_one_state_with_a_running_move() {
    let (_dir, desktop) = first_start().await;
    let desktop = Arc::new(desktop);
    // A move holds the transition lock; the phase waits for it to finish.
    let guard = desktop.auth().gate().await;
    let reader = desktop.clone();
    let phase = tokio::spawn(async move { reader.phase().await.unwrap() });
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(!phase.is_finished());
    drop(guard);
    assert_eq!(
        wire(&phase.await.unwrap()),
        json!({"phase": "initializing", "authDisabled": true, "hasAdmin": false})
    );
}

#[tokio::test]
async fn session_changes_wait_for_the_transition_lock_without_a_gate() {
    let (_dir, desktop) = operational().await;
    let desktop = Arc::new(desktop);
    let before = desktop.resolve().await.unwrap().current;
    let guard = desktop.auth().gate().await;
    let (a, b) = (desktop.clone(), desktop.clone());
    let change = tokio::spawn(async move { a.change_password(PASSWORD, "another-horse-2").await });
    let resolve = tokio::spawn(async move { b.resolve().await });
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(!change.is_finished() && !resolve.is_finished());
    drop(guard);
    assert_eq!(change.await.unwrap().unwrap().seq, before + 1);
    resolve.await.unwrap().unwrap();
}

async fn login_as(desktop: &DesktopAuth, username: &str, password: &str) {
    assert!(desktop.login(username, password).await.unwrap().success);
}

#[tokio::test]
async fn an_admin_manages_users_in_banto_wire_shapes() {
    let (_dir, desktop) = operational().await;
    let created = desktop
        .users_create("viewer", PASSWORD, "閲覧者", Role::Viewer)
        .await
        .unwrap();
    assert_eq!(
        wire(&created),
        json!({"id": created.id, "username": "viewer", "displayName": "閲覧者",
            "role": "viewer"})
    );
    let listed = wire(&desktop.users_list().await.unwrap());
    let names: Vec<_> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|user| user["username"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names, ["chief", "viewer"]);
    let row = &listed[1];
    assert_eq!(row["displayName"], "閲覧者");
    assert!(row["createdAt"].is_string());
    assert!(row.get("passwordHash").is_none() && row.get("authEpoch").is_none());

    let updated = desktop
        .users_update(created.id, "編集者", Role::Editor, None)
        .await
        .unwrap();
    assert_eq!(
        (updated.user.display_name.as_str(), updated.user.role),
        ("編集者", Role::Editor)
    );
    assert!(updated.permissions.is_empty());
    // O5: `scada.equipment.operate` is granted and listed; `None` leaves it.
    let granted = desktop
        .users_update(
            created.id,
            "編集者",
            Role::Editor,
            Some(&[EQUIPMENT_OPERATE.to_owned()]),
        )
        .await
        .unwrap();
    assert_eq!(granted.permissions, [EQUIPMENT_OPERATE]);
    let kept = desktop
        .users_update(created.id, "編集者", Role::Editor, None)
        .await
        .unwrap();
    assert_eq!(kept.permissions, [EQUIPMENT_OPERATE]);
    let listed = wire(&desktop.users_list().await.unwrap());
    let row = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == created.id)
        .unwrap();
    assert_eq!(row["permissions"], json!([EQUIPMENT_OPERATE]));
    assert_eq!(row["displayName"], "編集者");
    // An unregistered or malformed key is Banto's validation error, and
    // nothing is written.
    for key in ["alarm.ack", "Not A Key"] {
        let error = desktop
            .users_update(created.id, "編集者", Role::Editor, Some(&[key.to_owned()]))
            .await
            .unwrap_err();
        assert_eq!(wire(&error)["kind"], "validation", "{key}");
    }
    let revoked = desktop
        .users_update(created.id, "編集者", Role::Editor, Some(&[]))
        .await
        .unwrap();
    assert!(revoked.permissions.is_empty());
    // Banto's guards come back as Banto's errors.
    let admin_id = wire(&desktop.users_list().await.unwrap())[0]["id"]
        .as_i64()
        .unwrap();
    assert_eq!(
        wire(&desktop.users_delete(admin_id).await.unwrap_err())["kind"],
        "other"
    );

    // A reset takes effect at once: the old password no longer logs in.
    desktop
        .users_reset_password(created.id, "reset-horse-3")
        .await
        .unwrap();
    desktop.logout().await.unwrap();
    assert!(!desktop.login("viewer", PASSWORD).await.unwrap().success);
    login_as(&desktop, "viewer", "reset-horse-3").await;
    // Below Admin, user management is forbidden, the settings readable.
    assert_eq!(
        wire(&desktop.users_list().await.unwrap_err()),
        json!({"kind": "forbidden"})
    );
    assert_eq!(
        wire(
            &desktop
                .users_create("x", PASSWORD, "x", Role::Viewer)
                .await
                .unwrap_err()
        ),
        json!({"kind": "forbidden"})
    );
    assert_eq!(
        wire(&desktop.auth_config_get().await.unwrap()),
        json!({"disabled": false, "disabledRole": "admin", "autologinEnabled": false,
            "autologinUsername": null})
    );
    assert_eq!(
        wire(
            &desktop
                .auth_config_apply(false, Role::Admin)
                .await
                .unwrap_err()
        ),
        json!({"kind": "forbidden"})
    );

    desktop.logout().await.unwrap();
    login_as(&desktop, "chief", PASSWORD).await;
    desktop.users_delete(created.id).await.unwrap();
    assert_eq!(desktop.users_list().await.unwrap().len(), 1);
    desktop.logout().await.unwrap();
    assert_eq!(
        wire(&desktop.users_list().await.unwrap_err()),
        json!({"kind": "unauthorized"})
    );
}

#[tokio::test]
async fn resetting_the_own_password_ends_the_session_before_returning() {
    let (_dir, desktop) = operational().await;
    let before = desktop.resolve().await.unwrap();
    let id = wire(&desktop.users_list().await.unwrap())[0]["id"]
        .as_i64()
        .unwrap();
    desktop
        .users_reset_password(id, "reset-horse-3")
        .await
        .unwrap();
    // Settled by the command itself, not by this check.
    assert!(desktop.auth().auth().seq() > before.current);
    let after = desktop.resolve().await.unwrap();
    assert_eq!(after.identity, None);
    login_as(&desktop, "chief", "reset-horse-3").await;
}

#[tokio::test]
async fn the_auth_mode_is_not_switched_and_a_lowered_local_role_can_raise_itself() {
    let (_dir, desktop) = first_start().await;
    // On only before the move to operation, and switched off only by it.
    assert_eq!(
        wire(
            &desktop
                .auth_config_apply(false, Role::Admin)
                .await
                .unwrap_err()
        ),
        json!({"kind": "not_allowed"})
    );
    let saved = desktop.auth_config_apply(true, Role::Viewer).await.unwrap();
    assert_eq!(saved.disabled_role, Role::Viewer);
    // The synthetic session follows within the command.
    let resolved = desktop.resolve().await.unwrap();
    assert_eq!(resolved.identity.unwrap().role, "viewer");
    assert_eq!(
        wire(&desktop.users_list().await.unwrap_err()),
        json!({"kind": "forbidden"})
    );
    // The move needs the synthetic Admin...
    assert_eq!(
        wire(
            &desktop
                .transition_to_operational("chief", PASSWORD)
                .await
                .unwrap_err()
        ),
        json!({"kind": "not_allowed"})
    );
    // ...so while the mode is on, the lowered role may raise it again.
    desktop.auth_config_apply(true, Role::Admin).await.unwrap();
    assert_eq!(
        desktop.resolve().await.unwrap().identity.unwrap().role,
        "admin"
    );
    create_admin(&desktop).await;
    desktop
        .transition_to_operational("chief", PASSWORD)
        .await
        .unwrap();
    // In operation the escape hatch is gone: Admin only.
    desktop
        .users_create("viewer", PASSWORD, "閲覧者", Role::Viewer)
        .await
        .unwrap();
    desktop.logout().await.unwrap();
    login_as(&desktop, "viewer", PASSWORD).await;
    assert_eq!(
        wire(
            &desktop
                .auth_config_apply(false, Role::Viewer)
                .await
                .unwrap_err()
        ),
        json!({"kind": "forbidden"})
    );
}

#[tokio::test]
async fn only_an_admin_changes_the_hub_in_operation() {
    use crate::desktop_auth::SettingsRefusal;
    let refused = |result: Result<_, SettingsRefusal>| match result.map(|_| ()).unwrap_err() {
        SettingsRefusal::Auth(error) => wire(&error),
        other => panic!("refused for {other:?}"),
    };
    // Development / initial setup: login-free.
    let (_dir, desktop) = first_start().await;
    desktop.authorize_hub_change().await.unwrap();

    let (_dir, desktop) = operational().await;
    desktop.authorize_hub_change().await.unwrap();
    for (name, role) in [("viewer", Role::Viewer), ("editor", Role::Editor)] {
        desktop
            .users_create(name, PASSWORD, name, role)
            .await
            .unwrap();
    }
    desktop.logout().await.unwrap();
    assert_eq!(
        refused(desktop.authorize_hub_change().await),
        wire(&CommandError::from(BantoError::Unauthorized))
    );
    for name in ["viewer", "editor"] {
        login_as(&desktop, name, PASSWORD).await;
        assert_eq!(
            refused(desktop.authorize_hub_change().await),
            wire(&CommandError::from(BantoError::Forbidden)),
            "{name}"
        );
        desktop.logout().await.unwrap();
    }
}

/// #584 review: a Hub change is made only for the session and the phase it
/// was permitted for, not for whichever Admin is there when the waits end.
#[tokio::test]
async fn a_hub_permit_is_for_one_session_and_phase() {
    use crate::desktop_auth::{SettingsPermit, SettingsRefusal};
    async fn run(
        desktop: &crate::desktop_auth::DesktopAuth,
        permit: &SettingsPermit,
    ) -> (bool, Result<(), SettingsRefusal>) {
        let mut ran = false;
        let result = desktop
            .with_permitted_change(permit, || async { ran = true })
            .await;
        (ran, result)
    }

    let (_dir, desktop) = operational().await;
    let permit = desktop.authorize_hub_change().await.unwrap();
    assert!(matches!(run(&desktop, &permit).await, (true, Ok(()))));
    // Another Admin takes over; then the first logs in again.
    desktop
        .users_create("second", PASSWORD, "second", Role::Admin)
        .await
        .unwrap();
    desktop.logout().await.unwrap();
    login_as(&desktop, "second", PASSWORD).await;
    assert!(matches!(
        run(&desktop, &permit).await,
        (false, Err(SettingsRefusal::Changed))
    ));
    let permit = desktop.authorize_hub_change().await.unwrap();
    desktop.logout().await.unwrap();
    assert!(matches!(
        run(&desktop, &permit).await,
        (false, Err(SettingsRefusal::Auth(_)))
    ));
    login_as(&desktop, "second", PASSWORD).await;
    assert!(matches!(
        run(&desktop, &permit).await,
        (false, Err(SettingsRefusal::Changed))
    ));

    // Permitted in initial setup, then moved to operation.
    let (_dir, desktop) = first_start().await;
    desktop
        .users_create("chief", PASSWORD, "chief", Role::Admin)
        .await
        .unwrap();
    let permit = desktop.authorize_hub_change().await.unwrap();
    desktop
        .transition_to_operational("chief", PASSWORD)
        .await
        .unwrap();
    assert!(matches!(
        run(&desktop, &permit).await,
        (false, Err(SettingsRefusal::Changed))
    ));
}

#[tokio::test]
async fn editor_can_ack_but_only_admin_saves_or_changes_alarm_settings() {
    // Development / initial setup: the auth-disabled session is the Admin.
    let (_dir, desktop) = first_start().await;
    desktop.authorize_project_save().await.unwrap();
    desktop.authorize_alarm_ack().await.unwrap();
    desktop.authorize_alarm_settings().await.unwrap();

    let (_dir, desktop) = operational().await;
    desktop.authorize_project_save().await.unwrap();
    desktop.authorize_alarm_ack().await.unwrap();
    desktop.authorize_alarm_settings().await.unwrap();
    desktop
        .users_create("viewer", PASSWORD, "閲覧者", Role::Viewer)
        .await
        .unwrap();
    desktop.logout().await.unwrap();
    assert_eq!(
        wire(&desktop.authorize_project_save().await.unwrap_err()),
        wire(&CommandError::from(BantoError::Unauthorized))
    );
    assert_eq!(
        wire(&desktop.authorize_alarm_ack().await.unwrap_err()),
        wire(&CommandError::from(BantoError::Unauthorized))
    );
    assert_eq!(
        wire(&desktop.authorize_alarm_settings().await.unwrap_err()),
        wire(&CommandError::from(BantoError::Unauthorized))
    );
    login_as(&desktop, "viewer", PASSWORD).await;
    assert_eq!(
        wire(&desktop.authorize_project_save().await.unwrap_err()),
        wire(&CommandError::from(BantoError::Forbidden))
    );
    assert_eq!(
        wire(&desktop.authorize_alarm_ack().await.unwrap_err()),
        wire(&CommandError::from(BantoError::Forbidden))
    );
    assert_eq!(
        wire(&desktop.authorize_alarm_settings().await.unwrap_err()),
        wire(&CommandError::from(BantoError::Forbidden))
    );
    let (_dir, desktop) = operational().await;
    desktop
        .users_create("editor", PASSWORD, "編集者", Role::Editor)
        .await
        .unwrap();
    desktop.logout().await.unwrap();
    login_as(&desktop, "editor", PASSWORD).await;
    desktop.authorize_alarm_ack().await.unwrap();
    assert!(desktop.authorize_project_save().await.is_err());
    assert!(desktop.authorize_alarm_settings().await.is_err());
}
