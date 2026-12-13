//! Banto v13 joiner for SCADA. Local editing remains independent of the Hub.
use banto_admin_services::{
    audit::AuditLogService,
    permissions::{PermissionCatalog, PermissionKey},
};
use banto_identity::{Audience, KeyList, VerifyingKey};
use banto_server::{
    identity::{
        IssuerMethod, IssuerReply, IssuerResponse, IssuerTransport, JoinerConfig, JoinerRole,
    },
    AuthState, LoginOutcome,
};
use scada_server::{
    ack_access::{Account, Check, Issuer, Principal},
    ErrorCode, ServerCore, ServerError, TerminalId,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
mod preview;
pub use preview::{preview, Preview};
use std::{collections::HashSet, sync::Arc, time::Duration};
use zeroize::Zeroizing;

const ACK: &str = "scada.alarm.ack";
fn may_ack(role: &str, explicit: bool) -> bool {
    matches!(role, "admin" | "editor") || (role == "viewer" && explicit)
}
pub fn catalog() -> PermissionCatalog {
    crate::auth::permission_catalog()
        .register(
            ACK,
            "permissions.alarmAck.label",
            "permissions.alarmAck.description",
        )
        .expect("fixed permissions")
}

/// Only the host supplies the verified key list and pinned transport.
pub struct Participant(AuthState, String);
impl Participant {
    fn new(
        keys: KeyList,
        aud: Audience,
        audit: AuditLogService,
        send: IssuerTransport,
    ) -> Result<Self, ServerError> {
        if aud.kind() != "scada" {
            return Err(invalid());
        }
        let issuer = keys.iss.clone();
        let config = JoinerConfig::new(
            keys,
            aud,
            ["admin", "viewer", "editor", "guest"],
            catalog(),
            audit,
        );
        Ok(Self(
            JoinerRole::open(config, move |req| send(req)).auth_state(),
            issuer,
        ))
    }
}
struct Session {
    issuer: String,
    state: AuthState,
    token: Zeroizing<String>,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.state.logout(&self.token)
    }
}
impl Participant {
    async fn sign_in(&self, username: &str, password: &str) -> Result<Arc<Session>, ServerError> {
        let token = match self
            .0
            .login_rate_limited(None, username, password, false)
            .await
        {
            LoginOutcome::Success(token) => token,
            LoginOutcome::RateLimited { .. } => {
                return Err(ServerError::new(
                    ErrorCode::AlarmLoginLocked,
                    "login temporarily locked",
                ))
            }
            LoginOutcome::IdentityUnreachable => {
                return Err(ServerError::new(
                    ErrorCode::AlarmUnreachable,
                    "Hub identity unavailable",
                ))
            }
            LoginOutcome::IdentityUnverified => {
                return Err(ServerError::new(
                    ErrorCode::InvalidSetting,
                    "Hub identity not verified",
                ))
            }
            _ => {
                return Err(ServerError::new(
                    ErrorCode::AlarmLoginFailed,
                    "SCADA login refused",
                ))
            }
        };
        Ok(Arc::new(Session {
            issuer: self.1.clone(),
            state: self.0.clone(),
            token: Zeroizing::new(token),
        }))
    }
}
mod desktop;
pub(crate) use desktop::Provider;
pub use desktop::SharedSession;
impl Issuer for Participant {
    fn runtime_ack_enabled(&self) -> bool {
        true
    }
    fn login<'a>(&'a self, username: &'a str, password: &'a str) -> Check<'a, Arc<dyn Account>> {
        Box::pin(async move { Ok(self.sign_in(username, password).await? as Arc<dyn Account>) })
    }
}
impl Account for Session {
    fn desktop(&self) -> Check<'_, scada_server::ack_access::desktop::Identity> {
        Box::pin(async move {
            self.desktop_identity().await.ok_or_else(|| {
                ServerError::new(
                    ErrorCode::AlarmSessionExpired,
                    "desktop identity unavailable",
                )
            })
        })
    }
    fn check(&self) -> Check<'_, Principal> {
        Box::pin(async move {
            let Some(Ok(Some((session, permissions, Some(_link))))) = self
                .state
                .authenticate_external_with_link(&self.token)
                .await
            else {
                return Err(ServerError::new(
                    ErrorCode::AlarmSessionExpired,
                    "SCADA login could not be verified",
                ));
            };
            let Some(sub) = session.identity.account_id else {
                return Ok(Principal::Guest);
            };
            let username = session.identity.id;
            let role = session.identity.role.as_str();
            if !may_ack(
                role,
                permissions.has(&PermissionKey::parse(ACK).expect("fixed permission")),
            ) {
                return Ok(Principal::Guest);
            }
            Ok(match role {
                "admin" => Principal::Admin { username, sub },
                "editor" => Principal::Editor { username, sub },
                "viewer" => Principal::AuthorizedViewer { username, sub },
                _ => Principal::Guest,
            })
        })
    }
}

fn invalid() -> ServerError {
    ServerError::new(
        ErrorCode::InvalidSetting,
        "SCADA identity configuration could not be verified",
    )
}

/// The credential store binds the app secret to these exact bytes and to
/// this server. Editing the file cannot redirect passwords or add viewers.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Enrollment {
    origin: String,
    certificate_pem: String,
    issuer: String,
    public_key: String,
    signed_keys: String,
    audience: String,
    viewer_terminals: std::collections::BTreeSet<TerminalId>,
}
#[cfg(windows)]
fn credential(account: &str) -> Result<Zeroizing<String>, ServerError> {
    keyring::Entry::new("temp-scada-identity", account)
        .and_then(|entry| entry.get_password())
        .map(Zeroizing::new)
        .map_err(|_| invalid())
}
#[cfg(not(windows))]
fn credential(_: &str) -> Result<Zeroizing<String>, ServerError> {
    Err(invalid())
}

struct Disabled;
impl Issuer for Disabled {
    fn login<'a>(&'a self, _: &'a str, _: &'a str) -> Check<'a, Arc<dyn Account>> {
        Box::pin(async { Err(invalid()) })
    }
}

/// Called before opening listeners. Missing enrollment keeps the existing
/// installation on P6b. Unreadable or mismatched enrollment blocks ACK.
pub async fn install(
    core: &ServerCore,
    auth: Option<&crate::auth_phase::AuthHost>,
) -> Result<(), ServerError> {
    let path = core.profile().dir().join("scada-identity.json");
    let bytes = match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        other => other,
    };
    let prepare = || {
        let bytes = bytes.map_err(|_| invalid())?;
        let entry: Enrollment = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        let account = account_name(core.service_id(), &bytes);
        let secret = credential(&account)?;
        let audit = auth.ok_or_else(invalid)?.auth().audit().clone();
        let participant = entry.join(secret, audit)?;
        Ok((participant, entry.viewer_terminals.into_iter().collect()))
    };
    let prepared = prepare().map(|(p, v)| (Arc::new(p), v));
    if let Some(auth) = auth {
        auth.configure_shared(prepared.as_ref().ok().map(|(p, _)| p.clone()))
            .await;
    }
    match prepared {
        Ok((participant, viewers)) => core.enable_scada_ack(participant, viewers),
        Err(error) => {
            core.enable_scada_ack(Arc::new(Disabled), HashSet::new())?;
            Err(error)
        }
    }
}

/// Integration fixture only. Exercise the product verifier and HTTPS client
/// without reading or writing the machine credential store.
#[cfg(feature = "test-support")]
pub async fn install_loopback_fixture(
    core: &ServerCore,
    auth: &crate::auth_phase::AuthHost,
    draft: &str,
    secret: String,
) -> Result<(), ServerError> {
    let secret = Zeroizing::new(secret);
    let entry: Enrollment = serde_json::from_str(draft).map_err(|_| invalid())?;
    let url = reqwest::Url::parse(&entry.origin).map_err(|_| invalid())?;
    if url.host_str() != Some("127.0.0.1") {
        return Err(invalid());
    }
    let participant = Arc::new(entry.join(secret, auth.auth().audit().clone())?);
    auth.configure_shared(Some(participant.clone())).await;
    core.enable_scada_ack(participant, entry.viewer_terminals.into_iter().collect())
}

fn account_name(id: impl std::fmt::Display, bytes: &[u8]) -> String {
    format!("{id}/{:x}", Sha256::digest(bytes))
}

impl Enrollment {
    fn join(
        &self,
        secret: Zeroizing<String>,
        audit: AuditLogService,
    ) -> Result<Participant, ServerError> {
        if !secret.strip_prefix("bis1_").is_some_and(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
        }) {
            return Err(invalid());
        }
        let (keys, aud, tls) = self.verify()?;
        self.connect(keys, aud, tls, secret, audit)
    }
    fn verify(&self) -> Result<(KeyList, Audience, banto_tagclient::PinnedHubTls), ServerError> {
        let key = VerifyingKey::from_hex(&self.public_key).map_err(|_| invalid())?;
        let keys = KeyList::verify(&self.signed_keys, &self.issuer, &key).map_err(|_| invalid())?;
        let aud = Audience::parse(&self.audience).map_err(|_| invalid())?;
        let url = reqwest::Url::parse(&self.origin).map_err(|_| invalid())?;
        if url.scheme() != "https" || url.origin().ascii_serialization() != self.origin {
            return Err(invalid());
        }
        if aud.kind() != "scada" {
            return Err(invalid());
        }
        let tls =
            banto_tagclient::PinnedHubTls::from_pem(std::slice::from_ref(&self.certificate_pem))
                .map_err(|_| invalid())?;
        Ok((keys, aud, tls))
    }
    fn connect(
        &self,
        keys: KeyList,
        aud: Audience,
        tls: banto_tagclient::PinnedHubTls,
        secret: Zeroizing<String>,
        audit: AuditLogService,
    ) -> Result<Participant, ServerError> {
        let http = tls
            .configure_reqwest(reqwest::Client::builder())
            .https_only(true)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|_| invalid())?;
        let secret = Arc::new(secret);
        let origin = self.origin.clone();
        let publish = http
            .put(format!("{origin}/api/identity/permissions"))
            .bearer_auth(secret.as_str())
            .header("Content-Type", "application/json")
            .body(serde_json::json!({"permissions":catalog().entries()}).to_string());
        let send: IssuerTransport = Arc::new(move |req| {
            let method = match req.method {
                IssuerMethod::Get => reqwest::Method::GET,
                IssuerMethod::Post => reqwest::Method::POST,
            };
            let mut builder = http.request(method, format!("{origin}{}", req.path));
            if req.credential {
                builder = builder.bearer_auth(secret.as_str())
            }
            if !req.body.is_empty() {
                builder = builder
                    .header("Content-Type", "application/json")
                    .body(req.body)
            }
            Box::pin(exchange(builder))
        });
        let participant = Participant::new(keys, aud, audit, send)?;
        // Publish only after validating the pinned enrollment. A stopped issuer
        // must not keep a registered viewer from opening the alarm list.
        tokio::spawn(async move {
            if !matches!(exchange(publish).await,IssuerReply::Response(response) if response.status==200 && serde_json::from_slice::<serde_json::Value>(&response.body).is_ok_and(|v|v["changed"].is_boolean()))
            {
                eprintln!("[banto-scada] Hub did not confirm the SCADA permission catalog");
            }
        });
        Ok(participant)
    }
}

async fn exchange(builder: reqwest::RequestBuilder) -> IssuerReply {
    // Never turn a TLS/verification error into an offline grace period.
    let refused = || {
        IssuerReply::Response(IssuerResponse {
            status: 495,
            retry_after: None,
            body: vec![],
        })
    };
    let mut response = match builder.send().await {
        Ok(response) => response,
        Err(error) if error.is_timeout() => return IssuerReply::Unreachable,
        Err(error) => {
            use std::error::Error;
            let mut source = error.source();
            while let Some(e) = source {
                if let Some(io) = e.downcast_ref::<std::io::Error>() {
                    use std::io::ErrorKind::*;
                    if matches!(
                        io.kind(),
                        ConnectionRefused | HostUnreachable | NetworkUnreachable | TimedOut
                    ) {
                        return IssuerReply::Unreachable;
                    }
                }
                source = e.source()
            }
            return refused();
        }
    };
    let status = response.status().as_u16();
    let retry_after = response
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok()?.parse().ok())
        .map(Duration::from_secs);
    let mut body = Vec::new();
    if status == 200 {
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) if body.len() + chunk.len() <= 1_048_576 => {
                    body.extend_from_slice(&chunk)
                }
                Ok(None) => break,
                _ => return refused(),
            }
        }
    }
    IssuerReply::Response(IssuerResponse {
        status,
        retry_after,
        body,
    })
}
#[cfg(test)]
pub(crate) mod tests {
    pub(crate) async fn registered_client(
        server: &ServerCore,
    ) -> (
        scada_server::LanListener,
        scada_server::HttpClient,
        TerminalId,
    ) {
        let fingerprint = server
            .set_lan_listen(scada_server::LanListen {
                enabled: true,
                address: std::net::Ipv4Addr::LOCALHOST.into(),
                port: 0,
            })
            .unwrap()
            .unwrap();
        let listener = scada_server::LanListener::bind(server).await.unwrap();
        let target = scada_server::SharedTarget {
            url: listener.url().to_owned(),
            service_id: server.service_id(),
            certificate_fingerprint: Some(fingerprint),
        };
        let client = scada_server::HttpClient::new(&target).unwrap();
        // Registered by a pairing (段階 3): approved on the server, confirmed
        // on the terminal.
        let clock: scada_server::PairingClock = Arc::new(std::time::Instant::now);
        let mut pairing = scada_server::TerminalPairing::start(&target.url, "shared", clock())
            .await
            .unwrap();
        let shown = server.pairings().unwrap();
        server.approve_pairing(shown[0].pairing_id).unwrap();
        let registered = pairing.confirm(&clock).await.expect("registered");
        let client = client.with_key(registered.terminal_key);
        (listener, client, registered.terminal_id)
    }
    pub(crate) fn participant(audit: AuditLogService) -> Participant {
        let key = SigningKey::from_seed(&[13; 32]);
        let keys = KeyList {
            iss: "a".repeat(32),
            current: key.verifying_key(),
            next: None,
        };
        let aud = Audience::new("scada", &"b".repeat(32)).unwrap();
        let transport: IssuerTransport = Arc::new(move |req| {
            let input: Value = serde_json::from_slice(&req.body).unwrap();
            let name = input["username"].as_str().unwrap();
            let mut claims = Claims {
                iss: "a".repeat(32),
                kid: key.kid(),
                aud: Audience::new("scada", &"b".repeat(32)).unwrap(),
                nonce: Nonce::parse(input["nonce"].as_str().unwrap()).unwrap(),
                name: name.into(),
                sub: if input["password"] == "second" {
                    "other-id"
                } else {
                    "immutable-id"
                }
                .into(),
                dn: "display".into(),
                role: "viewer".into(),
                perms: vec![ACK.into()],
                generation: 1,
                igen: 1,
                auth_time: 1000,
                sx: 2000,
                iat: 1000,
                ttl: 120,
                remember: false,
            };
            match name {
                "admin" | "editor" => {
                    claims.role = name.into();
                    claims.perms.clear()
                }
                "guest" => claims.role = "guest".into(),
                "operator" => claims.perms = vec![crate::auth::EQUIPMENT_OPERATE.into()],
                "plain" => claims.perms.clear(),
                "wrong" => claims.aud = Audience::new("scada", &"c".repeat(32)).unwrap(),
                "replay" => claims.nonce = Nonce::from_bytes([0; 16]),
                _ => (),
            }
            let mut assertion = issue(&key, &claims).unwrap().into_string();
            if name == "forged" {
                assertion.push('a')
            }
            Box::pin(async move {
                IssuerReply::Response(IssuerResponse {
                    status: 200,
                    body: json!({"result":"issued","assertion":assertion})
                        .to_string()
                        .into_bytes(),
                    retry_after: None,
                })
            })
        });
        Participant::new(keys, aud, audit, transport).unwrap()
    }
    use super::*;
    use banto_identity::{issue, Claims, Nonce, SigningKey};
    use serde_json::{json, Value};

    #[tokio::test]
    async fn banto_checks_the_signature_nonce_audience_role_and_scoped_permission() {
        let db = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations-sqlite")
            .run(&db)
            .await
            .unwrap();
        let audit = AuditLogService::new(banto_storage::Db::Sqlite(db.clone()));
        let app = participant(audit);
        for name in ["admin", "editor", "viewer", "plain", "guest"] {
            let login = app.login(name, "test").await.unwrap();
            let actor = login.check().await.unwrap();
            assert_eq!(
                login.desktop().await.unwrap().alarm_ack,
                matches!(name, "admin" | "editor" | "viewer")
            );
            match name {
                "editor" => {
                    assert!(matches!(actor,Principal::Editor{ref sub,..} if sub=="immutable-id"))
                }
                "admin" => {
                    assert!(matches!(actor,Principal::Admin{ref sub,..} if sub=="immutable-id"))
                }
                "viewer" => assert!(
                    matches!(actor,Principal::AuthorizedViewer{ref sub,ref username} if sub=="immutable-id" && username=="viewer")
                ),
                _ => assert!(matches!(actor, Principal::Guest)),
            }
            drop(login);
            assert_eq!(app.0.session_count(), 0);
        }
        for name in ["wrong", "replay", "forged"] {
            assert!(app.login(name, "test").await.is_err());
        }
        let recorded: i64 =
            sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE actor_uid='immutable-id'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(recorded, 5);
    }
}
