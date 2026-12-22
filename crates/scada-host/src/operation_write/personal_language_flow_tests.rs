//! Who reads and writes a personal display language on the desktop (#607
//! L4b-2): a local account, the shared identity on the server's PC and on a
//! shared terminal over TLS.
use scada_server::{
    DisplayLocale::{self, En, Ja},
    ErrorCode, ServerClient, ServerError, TerminalClient,
};

use super::*;
use crate::personal_language::personal_language;
use crate::tagout_access::{operator_key, NO_OPERATOR_KEY};

type Change = Option<Option<DisplayLocale>>;

impl Fixture {
    /// What the window shows: the person and that login.
    async fn shown(&self) -> (String, u64) {
        let current = self.auth.auth().current().await.unwrap();
        (
            operator_key(current.as_ref().map(|current| &current.session)),
            current.map_or(0, |current| current.seq),
        )
    }

    async fn language_as(
        &self,
        client: &TerminalClient,
        (operator, generation): &(String, u64),
        change: Change,
    ) -> Result<Option<DisplayLocale>, ServerError> {
        let server = Ok(client.clone());
        personal_language(Some(&self.auth), server, operator, *generation, change).await
    }

    /// The person of the window logs in again and chooses Japanese before the
    /// earlier login's save of English reaches the host.
    async fn a_save_delayed_past_a_new_login(
        &self,
        client: &TerminalClient,
        username: &str,
        password: &str,
    ) {
        let earlier = self.shown().await;
        self.sign_in(username, password).await;
        assert_eq!(self.shown().await.0, earlier.0);
        assert_eq!(
            self.language(client, Some(Some(Ja))).await.unwrap(),
            Some(Ja)
        );
        for change in [Some(Some(En)), Some(None), None] {
            let late = self.language_as(client, &earlier, change).await;
            assert_eq!(late.unwrap_err().code, ErrorCode::AlarmSessionExpired);
        }
        assert_eq!(self.language(client, None).await.unwrap(), Some(Ja));
        self.language(client, Some(Some(En))).await.unwrap();
    }

    async fn language(
        &self,
        client: &TerminalClient,
        change: Change,
    ) -> Result<Option<DisplayLocale>, ServerError> {
        let shown = self.shown().await;
        self.language_as(client, &shown, change).await
    }

    async fn sign_in(&self, username: &str, password: &str) {
        self.auth.auth().logout().await;
        assert!(matches!(
            self.auth.auth().login(username, password).await.unwrap(),
            crate::auth::LoginOutcome::LoggedIn(_)
        ));
    }

    /// Two people of the issuer who log in with the same name.
    async fn two_people_of_one_name(&self, client: &TerminalClient) {
        self.sign_in("viewer", "test").await;
        assert_eq!(self.language(client, None).await.unwrap(), None);
        let first = self.shown().await;
        assert_eq!(
            self.language(client, Some(Some(En))).await.unwrap(),
            Some(En)
        );
        self.sign_in("viewer", "second").await;
        assert_eq!(self.language(client, None).await.unwrap(), None);
        // The first person's window sends late.
        let late = self
            .language_as(client, &first, Some(Some(Ja)))
            .await
            .unwrap_err();
        assert_eq!(late.code, ErrorCode::AlarmSessionExpired);
        assert_eq!(self.language(client, None).await.unwrap(), None);
        self.sign_in("viewer", "test").await;
        assert_eq!(self.language(client, None).await.unwrap(), Some(En));
        self.a_save_delayed_past_a_new_login(client, "viewer", "test")
            .await;
    }
}

#[tokio::test]
async fn a_local_account_keeps_an_own_language_and_nobody_else_reads_it() {
    let fx = Fixture::new().await;
    let client = TerminalClient::Embedded(fx.server.client());
    // Login-free: nobody to keep a language for.
    let refused = fx.language(&client, Some(Some(En))).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::AlarmPermissionDenied);

    fx.transition().await;
    let users = fx.auth.auth().users();
    let second = users
        .create_user("second", "correct-horse-2", "二人目", Role::Viewer)
        .await
        .unwrap();
    assert_eq!(fx.language(&client, None).await.unwrap(), None);
    assert_eq!(
        fx.language(&client, Some(Some(En))).await.unwrap(),
        Some(En)
    );
    fx.sign_in("second", "correct-horse-2").await;
    assert_eq!(fx.language(&client, None).await.unwrap(), None);
    assert_eq!(
        fx.language(&client, Some(Some(Ja))).await.unwrap(),
        Some(Ja)
    );
    fx.sign_in("chief", "correct-horse-1").await;
    assert_eq!(fx.language(&client, None).await.unwrap(), Some(En));
    fx.a_save_delayed_past_a_new_login(&client, "chief", "correct-horse-1")
        .await;
    // One at a time: the later call waits for the earlier one's save.
    let turn = fx.auth.auth().language.lock().await;
    let mut later = std::pin::pin!(fx.language(&client, None));
    let wait = std::time::Duration::from_millis(200);
    assert!(tokio::time::timeout(wait, &mut later).await.is_err());
    drop(turn);
    assert_eq!(later.await.unwrap(), Some(En));
    // Back to the terminal's default.
    assert_eq!(fx.language(&client, Some(None)).await.unwrap(), None);
    // Another account that takes the name over starts without a choice.
    users.delete_user(second.id, None).await.unwrap();
    users
        .create_user("second", "correct-horse-2", "三人目", Role::Viewer)
        .await
        .unwrap();
    fx.sign_in("second", "correct-horse-2").await;
    assert_eq!(fx.language(&client, None).await.unwrap(), None);

    // Logged out, the previous person's window reads nothing.
    let shown = fx.shown().await;
    fx.auth.auth().logout().await;
    let gone = fx.language_as(&client, &shown, None).await;
    assert_eq!(gone.unwrap_err().code, ErrorCode::AlarmSessionExpired);
    let nobody = (NO_OPERATOR_KEY.to_owned(), 0);
    let nobody = fx.language_as(&client, &nobody, None).await;
    assert_eq!(nobody.unwrap_err().code, ErrorCode::AlarmPermissionDenied);
}

#[tokio::test]
async fn the_shared_identity_on_the_server_pc_goes_by_the_subject() {
    let fx = Fixture::new().await;
    let audit = fx.auth.auth().audit().clone();
    let provider = crate::shared_identity::tests::participant(audit);
    fx.auth.configure_shared(Some(Arc::new(provider))).await;
    fx.transition().await;
    let client = TerminalClient::Embedded(fx.server.client());
    fx.two_people_of_one_name(&client).await;
}

#[tokio::test]
async fn a_shared_terminal_asks_its_server_with_the_proof_of_its_login() {
    let fx = Fixture::new().await;
    fx.transition().await;
    let auth = fx.auth.auth();
    let provider = crate::shared_identity::tests::participant(auth.audit().clone());
    fx.server
        .enable_scada_ack(Arc::new(provider), Default::default())
        .unwrap();
    let (_listener, shared) = fx.shared_terminal().await;
    let TerminalClient::Shared(http) = &shared else {
        panic!()
    };
    fx.auth.configure_remote(Some(http.clone())).await;
    let _subscription = http.subscribe().await.unwrap();
    fx.two_people_of_one_name(&shared).await;

    // The proof of an ended login is refused by the server itself.
    let current = auth.current().await.unwrap().unwrap();
    let crate::auth::DesktopSession::Shared(session) = current.session else {
        panic!()
    };
    let handle = session.handle().unwrap();
    assert_eq!(
        http.desktop_language(&handle, None).await.unwrap(),
        Some(En)
    );
    auth.logout().await;
    assert!(http
        .desktop_language(&handle, Some(Some(Ja)))
        .await
        .is_err());
}
