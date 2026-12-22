//! The operation write end to end (operation stage-3 design §4–§6, O2b):
//! a real `AuthHost` and `operations.db` in a temporary data dir, and a
//! loopback Hub answering the catalog and the write as each case needs.
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use banto_admin_services::settings::AuthSettings;
use banto_admin_services::Role;
use banto_tagclient::{Endpoint, ErrorKind, RestClient, SecretApiKey};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;

use super::tests::{
    button, cell_input, gated_project, input, project, table_project, COMMAND_TAG, DIGEST,
    GATED_TAG, MODE_TAG, PROJECT_ID, PUMP, SPEED_TAG,
};
use super::*;
use crate::auth_phase::{AuthHost, Checkpoint};

// The batch of screen-write-entry §6 (#312 W4a), on this file's mock Hub.
#[path = "batch_flow_tests.rs"]
mod batch_flow_tests;
use crate::operation_db::{OperationDb, RecordState, WriteState};

const READ_KEY: &str = "operation-read-test-only-key";
const WRITE_KEY: &str = "operation-write-test-only-key";
const REVISION: u64 = 5;
/// Bounds far beyond any loopback answer, so no case depends on timing.
const LONG: Duration = Duration::from_secs(20);
/// `GET /api/v1/status` of a Hub with the #1201 write contract (#1223) and
/// of one before it, which omits `capabilities` (§11-8). Both carry the
/// same `version` (upstream did not change it across #1201 and #1224), so
/// only `capabilities` can tell them apart.
const WITH_CONTRACT: &str =
    r#"{"version": "0.3.0-alpha.2", "capabilities": ["write_contract_v1"]}"#;
const BEFORE_CONTRACT: &str = r#"{"version": "0.3.0-alpha.2"}"#;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let dir =
            std::env::temp_dir().join(format!("scada-host-operation-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// How the loopback Hub answers a write.
#[derive(Clone)]
enum Reply {
    Status(u16, &'static str),
    /// Read the request and never answer.
    Hang,
    /// Read the request and close the connection.
    Close,
}

/// A step the test holds: the handler says it arrived, then waits.
#[derive(Default)]
struct Hold {
    on: AtomicBool,
    /// Requests let through before the hold takes one (the condition's
    /// own catalog read of #311 F4a comes before step 4's).
    skip: AtomicU64,
    arrived: Notify,
    release: Notify,
}

impl Hold {
    async fn pass(&self) {
        if self.on.load(Ordering::SeqCst)
            && self
                .skip
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                .is_err()
        {
            self.arrived.notify_one();
            self.release.notified().await;
        }
    }
}

struct HubState {
    revision: AtomicU64,
    catalog_status: AtomicU16,
    /// The answer to `GET /api/v1/status` (§11-8).
    status: Mutex<(u16, &'static str)>,
    /// The `hub_id` added to a JSON object `GET /api/v1/status` answers
    /// (upstream #1295): a fresh UUID per Hub; `None` is a Hub before it.
    hub_id: Mutex<Option<String>>,
    /// `(external name, data type, enabled, writable)`.
    rows: Mutex<Vec<(&'static str, &'static str, bool, bool)>>,
    reply: Mutex<Reply>,
    /// The bodies of the writes that reached the Hub, with their path.
    writes: Mutex<Vec<(String, Value)>>,
    /// The API key each accepted write request carried, in order.
    write_keys: Mutex<Vec<String>>,
    /// Keys the Hub has revoked: a write with one is answered 401 and
    /// never applied (S9b-5b: the terminal's old key).
    revoked: Mutex<Vec<String>>,
    catalog_hold: Hold,
    write_hold: Hold,
    /// `GET /api/v1/values` (#311 F4a): `(external name, v, q)` and the
    /// status it answers with.
    values: Mutex<Vec<(&'static str, Option<f64>, &'static str)>>,
    values_status: AtomicU16,
    /// Added to the revision `GET /api/v1/values` answers with, to answer
    /// against another catalog than `GET /api/v1/tags`.
    values_revision_skew: AtomicU64,
    /// The `value_source` `GET /api/v1/values` answers with.
    values_source: Mutex<&'static str>,
    /// The tags the catalog marks `effective_simulation`.
    simulated_tags: Mutex<Vec<&'static str>>,
}

struct Hub {
    url: String,
    state: Arc<HubState>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Hub {
    async fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let state = Arc::new(HubState {
            revision: AtomicU64::new(REVISION),
            catalog_status: AtomicU16::new(200),
            status: Mutex::new((200, WITH_CONTRACT)),
            hub_id: Mutex::new(Some(uuid::Uuid::new_v4().to_string())),
            rows: Mutex::new(vec![
                (COMMAND_TAG, "bit", true, true),
                (SPEED_TAG, "f32", true, true),
                (MODE_TAG, "u16", true, true),
            ]),
            reply: Mutex::new(Reply::Status(200, r#"{"audit_id": 42}"#)),
            writes: Mutex::new(Vec::new()),
            write_keys: Mutex::new(Vec::new()),
            revoked: Mutex::new(Vec::new()),
            catalog_hold: Hold::default(),
            write_hold: Hold::default(),
            values: Mutex::new(vec![(MODE_TAG, Some(2.0), "good")]),
            values_status: AtomicU16::new(200),
            values_revision_skew: AtomicU64::new(0),
            values_source: Mutex::new("real"),
            simulated_tags: Mutex::new(Vec::new()),
        });
        let shared = state.clone();
        let task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    return;
                };
                tokio::spawn(serve(stream, shared.clone()));
            }
        });
        Self { url, state, task }
    }

    /// The server writer's way to this Hub's status: a read-key client.
    fn status_source(&self) -> scada_server::StatusClient {
        let client = Arc::new(self.client(READ_KEY, LONG));
        Arc::new(move || Some(client.clone()))
    }

    fn client(&self, key: &str, timeout: Duration) -> RestClient {
        RestClient::with_request_timeout(
            Endpoint::new(&self.url).unwrap(),
            SecretApiKey::new(key.into()).unwrap(),
            timeout,
        )
        .unwrap()
    }

    fn reply(&self, reply: Reply) {
        *self.state.reply.lock().unwrap() = reply;
    }

    fn writes(&self) -> Vec<(String, Value)> {
        self.state.writes.lock().unwrap().clone()
    }
}

async fn read_request(stream: &mut TcpStream) -> Option<(String, Vec<u8>)> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        if let Some(end) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buffer[..end]).to_string();
            let length = head
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())?
                })
                .unwrap_or(0);
            while buffer.len() < end + 4 + length {
                let n = stream.read(&mut chunk).await.ok()?;
                if n == 0 {
                    return None;
                }
                buffer.extend_from_slice(&chunk[..n]);
            }
            return Some((head, buffer[end + 4..end + 4 + length].to_vec()));
        }
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..n]);
    }
}

async fn respond(stream: &mut TcpStream, status: u16, body: &str) {
    let text = format!(
        "HTTP/1.1 {status} test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(text.as_bytes()).await;
    let _ = stream.shutdown().await;
}

async fn serve(mut stream: TcpStream, state: Arc<HubState>) {
    let Some((head, body)) = read_request(&mut stream).await else {
        return;
    };
    if head.starts_with("GET /api/v1/tags ") {
        state.catalog_hold.pass().await;
        let simulated = state.simulated_tags.lock().unwrap().clone();
        let rows: Vec<Value> = state
            .rows
            .lock()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(i, (name, data_type, enabled, writable))| {
                let simulation = simulated.contains(name);
                json!({
                "external_name": name, "tag_key": name, "ids": [1, 2, i + 1],
                "connection": "WWT", "group": "G", "name": name, "address": "D100",
                "data_type": data_type, "unit": null, "decimals": 1, "period_ms": 100,
                "enabled": enabled, "writable": writable, "tag_kind": "plc",
                "expression": null, "retain": false, "simulation": false,
                "configured_simulation": simulation, "effective_simulation": simulation,
                "value_source": "real"})
            })
            .collect();
        let catalog = json!({"revision": state.revision.load(Ordering::SeqCst), "run_id": 1,
            "collection_mode": "configured", "tags": rows});
        let status = state.catalog_status.load(Ordering::SeqCst);
        respond(&mut stream, status, &catalog.to_string()).await;
    } else if head.starts_with("GET /api/v1/values?") {
        let source = *state.values_source.lock().unwrap();
        let rows: Vec<Value> = state
            .values
            .lock()
            .unwrap()
            .iter()
            .map(|(tag, v, q)| json!({"tag": tag, "v": v, "q": q, "t": 1, "value_source": source}))
            .collect();
        let revision = state.revision.load(Ordering::SeqCst)
            + state.values_revision_skew.load(Ordering::SeqCst);
        let body = json!({"revision": revision, "t": 1,
            "run_id": 1, "collection_mode": "configured", "values": rows});
        let status = state.values_status.load(Ordering::SeqCst);
        respond(&mut stream, status, &body.to_string()).await;
    } else if head.starts_with("GET /api/v1/status ") {
        let (status, body) = *state.status.lock().unwrap();
        let hub_id = state.hub_id.lock().unwrap().clone();
        let body = match (serde_json::from_str::<Value>(body), hub_id) {
            (Ok(Value::Object(mut object)), Some(id)) => {
                object.insert("hub_id".into(), Value::String(id));
                Value::Object(object).to_string()
            }
            _ => body.to_owned(),
        };
        respond(&mut stream, status, &body).await;
    } else if head.starts_with("POST /api/v1/values/") {
        let key = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.trim()
                    .eq_ignore_ascii_case("authorization")
                    .then(|| value.trim().trim_start_matches("Bearer ").to_owned())
            })
            .unwrap_or_default();
        if state.revoked.lock().unwrap().contains(&key) {
            respond(&mut stream, 401, r#"{"error":"unauthorized"}"#).await;
            return;
        }
        state.write_keys.lock().unwrap().push(key);
        let path = head.split(' ').nth(1).unwrap_or_default().to_owned();
        let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        state.writes.lock().unwrap().push((path, body));
        state.write_hold.pass().await;
        let reply = state.reply.lock().unwrap().clone();
        match reply {
            Reply::Status(status, body) => respond(&mut stream, status, body).await,
            Reply::Hang => tokio::time::sleep(Duration::from_secs(120)).await,
            Reply::Close => drop(stream),
        }
    } else {
        respond(&mut stream, 404, "{}").await;
    }
}

struct TestEnv {
    runtime: AtomicBool,
    /// Calls of `now_ms` so far, and the call (1-based) that panics; 0 never.
    clock_calls: AtomicU64,
    panic_at_call: AtomicU64,
    /// Whether another Project was applied (`project_changed`).
    project_changed: AtomicBool,
}

impl OperationEnv for TestEnv {
    fn now_ms(&self) -> i64 {
        let call = self.clock_calls.fetch_add(1, Ordering::SeqCst) + 1;
        if call == self.panic_at_call.load(Ordering::SeqCst) {
            panic!("test: the clock panics at call {call}");
        }
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64
    }

    fn is_runtime(&self) -> bool {
        self.runtime.load(Ordering::SeqCst)
    }

    fn project_changed(&self, _digest: &str) -> bool {
        self.project_changed.load(Ordering::SeqCst)
    }
}

/// The keyring entry id of the fixture's write key.
const TEST_KEY_ID: &str = "test";

/// The record's side of the fixture's write key (`WriteKey::id` is
/// [`TEST_KEY_ID`]).
fn test_key(endpoint: &str) -> crate::operation_db::KeyRef {
    crate::operation_db::KeyRef {
        endpoint: endpoint.into(),
        id: TEST_KEY_ID.into(),
    }
}

/// A terminal whose server cannot be asked about the Hub.
fn no_server() -> Arc<dyn HubQuery> {
    Arc::new(NoServer(scada_server::ServerError::new(
        scada_server::ErrorCode::Unreachable,
        "no server",
    )))
}

struct Fixture {
    hub: Hub,
    auth: Arc<AuthHost>,
    log: Arc<OperationLog>,
    env: Arc<TestEnv>,
    project: scada_model::Project,
    read: Arc<RestClient>,
    write: Arc<RestClient>,
    /// The terminal's server (S9b-5b): the write goes through its
    /// in-process client, and it writes to the loopback Hub with `write`.
    server: scada_server::ServerCore,
    /// The terminal's way to `server` (a test may replace it).
    relay: Arc<dyn WriteRelay>,
    /// `Some(Duration::ZERO)` unless a test checks the interval; `None` is
    /// the product's (the log's terminal setting).
    min_interval: Option<Duration>,
    _dir: TempDir,
}

impl Fixture {
    async fn new() -> Self {
        Self::with_write_timeout(LONG).await
    }

    async fn with_write_timeout(timeout: Duration) -> Self {
        let dir = TempDir::new();
        let auth = Arc::new(AuthHost::start(&dir.0).await.unwrap());
        let (db, _) = OperationDb::open(&dir.0.join("operations.db"), 0)
            .await
            .unwrap();
        let hub = Hub::new().await;
        let read = Arc::new(hub.client(READ_KEY, LONG));
        let write = Arc::new(hub.client(WRITE_KEY, timeout));
        let log = Arc::new(OperationLog::new(db));
        log.key_registered(0, &test_key(&hub.url)).await.unwrap();
        let server =
            scada_server::ServerCore::start(scada_server::ServerConfig::new(dir.0.join("server")))
                .unwrap();
        server.set_hub_writer(Some(Arc::new(scada_server::RestHubWriter::new(
            write.clone(),
            hub.status_source(),
        ))));
        // The server reads the same Hub (its link is the one a write is
        // checked against before the send, §7.1 の 7): generation 1.
        server.set_hub_reader(Some(Arc::new(scada_server::RestHubReader::new(
            hub.status_source(),
        ))));
        // Read once, so the server's link is connected (generation 1)
        // before the first write.
        let _ = server.hub_catalog().await;
        let relay: Arc<dyn WriteRelay> = Arc::new(server.client());
        Self {
            hub,
            auth,
            log,
            env: Arc::new(TestEnv {
                runtime: AtomicBool::new(true),
                clock_calls: AtomicU64::new(0),
                panic_at_call: AtomicU64::new(0),
                project_changed: AtomicBool::new(false),
            }),
            project: project(),
            read,
            write,
            server,
            relay,
            min_interval: Some(Duration::ZERO),
            _dir: dir,
        }
    }

    fn context(&self) -> OperationWrite<'_> {
        OperationWrite {
            env: self.env.clone(),
            auth: Some(self.auth.clone()),
            log: self.log.clone(),
            project: Some(AppliedProject {
                id: PROJECT_ID,
                digest: DIGEST,
                project: &self.project,
            }),
            hub: HubAccess {
                reader: Arc::new(hub_query::DirectHubQuery(
                    self.read.clone(),
                    self.server.instance_id(),
                )),
                subscribed_revision: Some(REVISION),
                relay: Some(self.relay.clone()),
                timeout: LONG,
                min_interval: self.min_interval,
            },
        }
    }

    /// Set the Hub's answer to `GET /api/v1/status`.
    fn hub_status(&self, status: u16, body: &'static str) {
        *self.hub.state.status.lock().unwrap() = (status, body);
    }

    async fn run(&self, request: &OperationWriteRequest) -> WriteResult {
        operation_write(&self.context(), &self.bound(request).await).await
    }

    /// What the screen's confirmation saw (§7.1 の 7): the server's start
    /// and its Hub generation now, and the mock Hub's `hub_id` now (the
    /// values the screen showed were read from it). Read without a Hub
    /// request, so a test holding the Hub's catalog holds the write's own.
    async fn seen(&self) -> HubBinding {
        let generation = self.server.status().map(|s| s.hub.generation).unwrap_or(1);
        HubBinding {
            instance_id: self.server.instance_id().to_string(),
            hub_id: self
                .hub
                .state
                .hub_id
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| "no-hub-id".into()),
            generation: Some(generation),
        }
    }

    /// `request` with what the confirmation saw, unless it names its own.
    async fn bound(&self, request: &OperationWriteRequest) -> OperationWriteRequest {
        let mut request = request.clone();
        if request.hub.is_none() {
            request.hub = Some(self.seen().await);
        }
        request
    }

    async fn latest(&self, slot: &str) -> Option<(crate::operation_db::StoredRow, RecordState)> {
        self.log.latest(PROJECT_ID, PUMP, slot).await.unwrap()
    }

    async fn finished(&self, slot: &str) -> Finish {
        match self.latest(slot).await.unwrap().1 {
            RecordState::Finished(finish) => finish,
            other => panic!("not finished: {other:?}"),
        }
    }

    async fn create_admin(&self) {
        self.auth
            .auth()
            .users()
            .create_user("chief", "correct-horse-1", "管理者", Role::Admin)
            .await
            .unwrap();
    }

    /// Replace `username`'s permissions (O5).
    async fn grant(&self, username: &str, keys: &[&str]) {
        let users = self.auth.auth().users();
        let id = users.get_by_username(username).await.unwrap().unwrap().id;
        let keys: Vec<_> = keys
            .iter()
            .map(|key| banto_admin_services::permissions::PermissionKey::parse(key).unwrap())
            .collect();
        users
            .set_permissions(id, &keys, None, "test")
            .await
            .unwrap();
    }

    async fn transition(&self) {
        if !self.auth.auth().users().has_admin().await.unwrap() {
            self.create_admin().await;
        }
        self.auth
            .transition_to_operational("chief", "correct-horse-1", || true)
            .await
            .unwrap();
    }
}

fn kind(kind: ErrorKind) -> Option<String> {
    Some(kind.as_str().into())
}

#[tokio::test]
async fn a_write_is_recorded_sent_once_and_finished_with_the_audit_id() {
    let fx = Fixture::new().await;
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::Ok, "{result:?}");
    assert_eq!(result.reason, None);
    assert_eq!(result.audit_id, Some(42));
    assert_eq!(result.tag.as_deref(), Some(COMMAND_TAG));
    assert_eq!(result.value, Some(json!(true)));
    assert!(!result.unrecorded);
    let id = result.record_id.clone().unwrap();
    let writes = fx.hub.writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].0, format!("/api/v1/values/{COMMAND_TAG}"));
    assert_eq!(
        writes[0].1,
        json!({"v": true, "correlation_id": id,
            "on_behalf_of": scada_server::on_behalf_of(NOT_LOGGED_IN, scada_server::EMBEDDED_TERMINAL_NAME)})
    );
    let (row, state) = fx.latest("command").await.unwrap();
    assert_eq!(row.id, id);
    assert_eq!(row.request.user, NOT_LOGGED_IN);
    assert_eq!(row.request.phase, "initializing");
    assert_eq!(row.request.tag.as_deref(), Some(COMMAND_TAG));
    assert_eq!(row.request.equipment_code.as_deref(), Some("P-101"));
    assert_eq!(
        row.request.hub_id,
        fx.hub.state.hub_id.lock().unwrap().clone()
    );
    assert!(row.request.hub_generation.is_some());
    assert_eq!(row.request.value, json!({"button": 0, "value": true}));
    let RecordState::Finished(finish) = state else {
        panic!("{state:?}");
    };
    assert_eq!(finish.outcome, Outcome::Ok);
    assert_eq!(finish.audit_id, Some(42));
}

#[tokio::test]
async fn an_input_is_sent_as_its_number_and_recorded_with_the_text() {
    let fx = Fixture::new().await;
    let result = fx.run(&input("12.50", json!(12.5))).await;
    assert_eq!(result.outcome, Outcome::Ok, "{result:?}");
    assert_eq!(fx.hub.writes()[0].1["v"], json!(12.5));
    let (row, _) = fx.latest("speedSp").await.unwrap();
    assert_eq!(row.request.value, json!({"input": "12.50", "value": 12.5}));
}

#[tokio::test]
async fn a_success_whose_body_cannot_be_read_has_no_audit_id() {
    let fx = Fixture::new().await;
    fx.hub.reply(Reply::Status(200, "not json"));
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::Ok);
    assert_eq!(result.audit_id, None);
    assert_eq!(fx.finished("command").await.audit_id, None);
}

#[tokio::test]
async fn each_hub_answer_finishes_with_the_outcome_of_section_5() {
    use ErrorKind::*;
    let fx = Fixture::new().await;
    let cases: &[(u16, &str, Outcome, ErrorKind)] = &[
        (
            401,
            r#"{"error":"unauthorized"}"#,
            Outcome::NotSent,
            Unauthorized,
        ),
        (
            403,
            r#"{"error":"not_writable"}"#,
            Outcome::NotSent,
            WriteForbidden,
        ),
        (
            403,
            r#"{"error":"key_tripped"}"#,
            Outcome::Stopped,
            KeyTripped,
        ),
        (
            404,
            r#"{"error":"unknown_tag"}"#,
            Outcome::NotSent,
            WriteRejected,
        ),
        (
            409,
            r#"{"error":"tag_disabled"}"#,
            Outcome::NotSent,
            WriteRejected,
        ),
        (
            422,
            r#"{"error":"out_of_range"}"#,
            Outcome::NotSent,
            WriteRejected,
        ),
        (
            429,
            r#"{"error":"rate_limited"}"#,
            Outcome::NotSent,
            WriteRejected,
        ),
        (
            501,
            r#"{"error":"not_implemented"}"#,
            Outcome::NotSent,
            WriteRejected,
        ),
        (
            502,
            r#"{"error":"write_failed"}"#,
            Outcome::Failed,
            WriteFailed,
        ),
        (
            502,
            r#"{"error":"write_uncertain"}"#,
            Outcome::Uncertain,
            WriteUncertain,
        ),
        (
            500,
            r#"{"error":"audit_write_failed"}"#,
            Outcome::NotSent,
            Transport,
        ),
        (
            500,
            r#"{"error":"internal"}"#,
            Outcome::Uncertain,
            WriteUncertain,
        ),
        (
            503,
            r#"{"error":"writes_disabled"}"#,
            Outcome::NotSent,
            WriteUnavailable,
        ),
        (503, "", Outcome::Uncertain, WriteUncertain),
        (504, "", Outcome::Uncertain, WriteUncertain),
    ];
    for (count, (status, body, outcome, error)) in cases.iter().enumerate() {
        fx.hub.reply(Reply::Status(*status, body));
        let result = fx.run(&button("command", 0, json!(true))).await;
        let case = format!("{status} {body}");
        assert_eq!(result.outcome, *outcome, "{case}");
        assert_eq!(result.reason, kind(*error), "{case}");
        assert_eq!(result.audit_id, None, "{case}");
        assert!(!result.unrecorded, "{case}");
        let finish = fx.finished("command").await;
        assert_eq!(finish.outcome, *outcome, "{case}");
        assert_eq!(finish.reason, kind(*error), "{case}");
        assert_eq!(fx.hub.writes().len(), count + 1, "{case}");
        // A tripped or refused key stops the terminal (§7); the next case
        // starts from a registered key.
        fx.log
            .key_registered(0, &test_key(&fx.hub.url))
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn a_hub_error_after_its_audit_row_keeps_the_audit_id() {
    // banto-industrial#1293: the Hub reports the audit row it wrote before
    // failing; the record and the answer keep it, the outcome stays `failed`.
    let fx = Fixture::new().await;
    fx.hub.reply(Reply::Status(
        502,
        r#"{"error":"write_failed","audit_id":77}"#,
    ));
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::Failed);
    assert_eq!(result.reason, kind(ErrorKind::WriteFailed));
    assert_eq!(result.audit_id, Some(77));
    let finish = fx.finished("command").await;
    assert_eq!(finish.outcome, Outcome::Failed);
    assert_eq!(finish.audit_id, Some(77));
}

#[tokio::test]
async fn an_uncertain_answer_with_an_audit_row_keeps_the_audit_id() {
    // A 502 `write_uncertain` is a real Hub answer and may carry the audit row;
    // it stays `uncertain` (unlike a time-out, which has no id).
    let fx = Fixture::new().await;
    fx.hub.reply(Reply::Status(
        502,
        r#"{"error":"write_uncertain","audit_id":78}"#,
    ));
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::Uncertain);
    assert_eq!(result.reason, kind(ErrorKind::WriteUncertain));
    assert_eq!(result.audit_id, Some(78));
    let finish = fx.finished("command").await;
    assert_eq!(finish.outcome, Outcome::Uncertain);
    assert_eq!(finish.audit_id, Some(78));
}

#[tokio::test]
async fn a_write_that_runs_out_of_time_is_uncertain() {
    // Short against a Hub that never answers: no timing boundary is crossed.
    let fx = Fixture::with_write_timeout(Duration::from_millis(300)).await;
    fx.hub.reply(Reply::Hang);
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::Uncertain);
    assert_eq!(result.reason, kind(ErrorKind::WriteUncertain));
    // No answer, so no audit row to point at.
    assert_eq!(result.audit_id, None);
    let finish = fx.finished("command").await;
    assert_eq!(finish.outcome, Outcome::Uncertain);
    assert_eq!(finish.audit_id, None);
}

#[tokio::test]
async fn a_connection_cut_after_the_request_is_uncertain() {
    let fx = Fixture::new().await;
    fx.hub.reply(Reply::Close);
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::Uncertain);
    assert_eq!(result.reason, kind(ErrorKind::WriteUncertain));
    assert_eq!(fx.hub.writes().len(), 1);
}

#[tokio::test]
async fn a_hub_that_cannot_be_reached_for_the_write_is_not_sent() {
    let fx = Fixture::new().await;
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", closed.local_addr().unwrap());
    drop(closed);
    let unreachable = RestClient::with_request_timeout(
        Endpoint::new(&url).unwrap(),
        SecretApiKey::new(WRITE_KEY.into()).unwrap(),
        LONG,
    )
    .unwrap();
    fx.server
        // The server's route to the terminal's Hub is down: the same Hub by
        // its endpoint, not reached.
        .set_hub_writer(Some(Arc::new(scada_server::RestHubWriter::new(
            Arc::new(unreachable),
            fx.hub.status_source(),
        ))));
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::NotSent);
    assert_eq!(result.reason, kind(ErrorKind::Transport));
}

#[tokio::test]
async fn a_malformed_request_is_refused_without_a_record() {
    let fx = Fixture::new().await;
    let request = OperationWriteRequest {
        slot_name: "x".repeat(MAX_ID_CHARS + 1),
        ..button("command", 0, json!(true))
    };
    let result = fx.run(&request).await;
    assert_eq!(result.outcome, Outcome::Refused);
    assert_eq!(result.reason.as_deref(), Some(reason::INVALID_REQUEST));
    assert_eq!(result.record_id, None);
    assert!(!result.unrecorded);
    let request = OperationWriteRequest {
        input: Some("1".into()),
        ..button("command", 0, json!(true))
    };
    assert_eq!(
        fx.run(&request).await.reason.as_deref(),
        Some(reason::INVALID_REQUEST)
    );
    assert!(fx.latest("command").await.is_none());
    assert!(fx.hub.writes().is_empty());
}

/// Run a request that is refused before anything is sent and check its row.
async fn assert_refused(fx: &Fixture, request: &OperationWriteRequest, code: &str) -> WriteResult {
    let result = fx.run(request).await;
    assert_eq!(result.outcome, Outcome::Refused, "{code}: {result:?}");
    assert_eq!(result.reason.as_deref(), Some(code));
    assert!(!result.unrecorded, "{code}");
    let (row, state) = fx.latest(&request.slot_name).await.unwrap();
    assert_eq!(Some(row.id.clone()), result.record_id, "{code}");
    let RecordState::Finished(finish) = state else {
        panic!("{code}: {state:?}");
    };
    assert_eq!(finish.outcome, Outcome::Refused, "{code}");
    assert_eq!(finish.reason.as_deref(), Some(code));
    assert!(fx.hub.writes().is_empty(), "{code}: sent");
    result
}

#[tokio::test]
async fn refusals_before_sending_are_recorded_and_never_sent() {
    let fx = Fixture::new().await;
    let command = button("command", 0, json!(true));
    // §4-3, recorded with what was resolved.
    let result = assert_refused(
        &fx,
        &button("command", 0, json!(false)),
        reason::PROJECT_CHANGED,
    )
    .await;
    assert_eq!(result.tag.as_deref(), Some(COMMAND_TAG));
    let mismatch = OperationWriteRequest {
        object_id: "another".into(),
        ..command.clone()
    };
    assert_refused(&fx, &mismatch, reason::INVALID_REQUEST).await;
    assert_refused(&fx, &input("61", json!(61)), reason::OUT_OF_RANGE).await;
    assert_refused(&fx, &input("１", json!(1)), reason::INVALID_VALUE).await;
    assert_refused(&fx, &button("spare", 0, json!(true)), reason::UNBOUND).await;
    // §4-4.
    fx.hub.state.revision.store(REVISION + 1, Ordering::SeqCst);
    assert_refused(&fx, &command, reason::CATALOG_PENDING).await;
    fx.hub.state.revision.store(REVISION, Ordering::SeqCst);
    fx.hub.state.catalog_status.store(503, Ordering::SeqCst);
    assert_refused(&fx, &command, reason::HUB_UNREACHABLE).await;
    fx.hub.state.catalog_status.store(200, Ordering::SeqCst);
    for (row, code) in [
        ((COMMAND_TAG, "bit", false, true), reason::TAG_DISABLED),
        ((COMMAND_TAG, "bit", true, false), reason::NOT_WRITABLE),
        ((COMMAND_TAG, "i16", true, true), reason::TYPE_MISMATCH),
        (("Other", "bit", true, true), reason::UNRESOLVED),
    ] {
        fx.hub.state.rows.lock().unwrap()[0] = row;
        assert_refused(&fx, &command, code).await;
    }
    fx.hub.state.rows.lock().unwrap()[0] = (COMMAND_TAG, "bit", true, true);
    fx.hub.state.rows.lock().unwrap()[2] = (MODE_TAG, "f32", true, true);
    assert_refused(&fx, &button("mode", 0, json!(1)), reason::TYPE_MISMATCH).await;
}

#[tokio::test]
async fn the_hub_contract_and_the_server_are_required() {
    let fx = Fixture::new().await;
    let command = button("command", 0, json!(true));
    // §11-8: a Hub before #1223 omits `capabilities`; one that lists
    // others is not confirmed either (`hub_unsupported`). One that fails
    // or answers garbage is not confirmed, and says why (PR-R4): no
    // answer is `hub_unreachable`, a refused read key `hub_key_invalid`.
    for (status, body, code) in [
        (200, BEFORE_CONTRACT, reason::HUB_UNSUPPORTED),
        (
            200,
            r#"{"version": "9.0.0", "capabilities": ["write_contract_v2"]}"#,
            reason::HUB_UNSUPPORTED,
        ),
        (500, WITH_CONTRACT, reason::HUB_UNREACHABLE),
        (401, WITH_CONTRACT, reason::HUB_KEY_INVALID),
        (200, "not json", reason::HUB_UNREACHABLE),
    ] {
        fx.hub_status(status, body);
        assert_refused(&fx, &command, code).await;
    }
    fx.hub_status(200, WITH_CONTRACT);
    let mut context = fx.context();
    context.hub.relay = None;
    let result = operation_write(&context, &fx.bound(&command).await).await;
    assert_eq!(result.reason.as_deref(), Some(reason::SERVER_UNAVAILABLE));
    // The server's reason comes before the Hub's (S9b-5 受入 気づき 1):
    // without a way to the server, a Hub that cannot be read is not named.
    context.hub.reader = no_server();
    let result = operation_write(&context, &fx.bound(&command).await).await;
    assert_eq!(result.reason.as_deref(), Some(reason::SERVER_UNAVAILABLE));
    // The Hub is read through the server only (PR-R4): a server that
    // cannot be asked for it is the server's reason, never the Hub's.
    context.hub.relay = Some(fx.relay.clone());
    let result = operation_write(&context, &fx.bound(&command).await).await;
    assert_eq!(result.reason.as_deref(), Some(reason::SERVER_UNAVAILABLE));
    assert!(fx.hub.writes().is_empty());
}

#[tokio::test]
async fn mode_auth_and_phase_are_checked_first() {
    let fx = Fixture::new().await;
    let command = button("command", 0, json!(true));
    fx.env.runtime.store(false, Ordering::SeqCst);
    assert_refused(&fx, &command, reason::NOT_RUNTIME).await;
    fx.env.runtime.store(true, Ordering::SeqCst);
    let mut context = fx.context();
    context.auth = None;
    let result = operation_write(&context, &fx.bound(&command).await).await;
    assert_eq!(result.reason.as_deref(), Some(reason::AUTH_UNAVAILABLE));
    // Operation: only `scada.equipment.operate` admits (O5), not the Admin role.
    fx.transition().await;
    assert_refused(&fx, &command, reason::NOT_AUTHORIZED).await;
    let (row, _) = fx.latest("command").await.unwrap();
    assert_eq!(row.request.user, "chief");
    assert_eq!(row.request.phase, "operational");
    fx.auth.auth().logout().await;
    assert_refused(&fx, &command, reason::NOT_AUTHORIZED).await;
    assert_eq!(
        fx.latest("command").await.unwrap().0.request.user,
        NOT_LOGGED_IN
    );
}

#[tokio::test]
async fn shared_identity_operate_requires_issuer_permission_even_for_admin() {
    let fx = Fixture::new().await;
    let provider = crate::shared_identity::tests::participant(fx.auth.auth().audit().clone());
    fx.auth
        .configure_shared(Some(std::sync::Arc::new(provider)))
        .await;
    assert!(!fx.auth.auth().shared_active());
    fx.transition().await;
    let auth = fx.auth.auth();
    assert!(auth.shared_active());
    assert!(auth.current().await.unwrap().is_none());
    let cmd = button("command", 0, json!(true));
    for name in ["admin", "viewer"] {
        assert!(matches!(
            auth.login(name, "test").await.unwrap(),
            crate::auth::LoginOutcome::LoggedIn(_)
        ));
        assert_refused(&fx, &cmd, reason::NOT_AUTHORIZED).await;
    }
    assert!(matches!(
        auth.login("operator", "test").await.unwrap(),
        crate::auth::LoginOutcome::LoggedIn(_)
    ));
    assert_eq!(fx.run(&cmd).await.outcome, Outcome::Ok);
    assert_eq!(fx.hub.writes().len(), 1);
    auth.logout().await;
    assert!(auth.current().await.unwrap().is_none());
}

#[tokio::test]
async fn in_operation_only_an_account_holding_equipment_operate_writes() {
    let fx = Fixture::new().await;
    let command = button("command", 0, json!(true));
    fx.transition().await;
    // The Admin without the permission is refused (above); granted, it writes.
    fx.grant("chief", &[EQUIPMENT_OPERATE]).await;
    let result = fx.run(&command).await;
    assert_eq!(result.outcome, Outcome::Ok, "{result:?}");
    let (row, _) = fx.latest("command").await.unwrap();
    assert_eq!(row.request.user, "chief");
    assert_eq!(row.request.phase, "operational");
    assert_eq!(fx.hub.writes().len(), 1);
    // Revoked: refused on the next request, the session itself unchanged.
    fx.grant("chief", &[]).await;
    let result = fx.run(&command).await;
    assert_eq!(result.reason.as_deref(), Some(reason::NOT_AUTHORIZED));
    assert_eq!(fx.hub.writes().len(), 1, "sent after the revocation");
    // A Viewer holding it writes too: the permission, not the role, decides.
    fx.auth
        .auth()
        .users()
        .create_user("op", "correct-horse-2", "運転員", Role::Viewer)
        .await
        .unwrap();
    fx.grant("op", &[EQUIPMENT_OPERATE]).await;
    fx.auth.auth().logout().await;
    assert!(matches!(
        fx.auth.auth().login("op", "correct-horse-2").await.unwrap(),
        crate::auth::LoginOutcome::LoggedIn(_)
    ));
    let result = fx.run(&command).await;
    assert_eq!(result.outcome, Outcome::Ok, "{result:?}");
    assert_eq!(fx.latest("command").await.unwrap().0.request.user, "op");
    assert_eq!(fx.hub.writes().len(), 2);
}

#[tokio::test]
async fn a_permission_revoked_before_the_send_starts_stops_it() {
    let fx = Fixture::new().await;
    fx.transition().await;
    fx.grant("chief", &[EQUIPMENT_OPERATE]).await;
    let result = run_with_change_before_sending(
        &fx,
        &button("command", 0, json!(true)),
        fx.grant("chief", &[]),
    )
    .await;
    assert_stopped_before_sending(&fx, &result, reason::AUTH_CHANGED).await;
}

/// Run `request` while the catalog fetch is held; `change` runs between
/// step 2 and step 8.
async fn run_with_change_before_sending<F: std::future::Future<Output = ()>>(
    fx: &Fixture,
    request: &OperationWriteRequest,
    change: F,
) -> WriteResult {
    run_with_change_at_catalog_fetch(fx, request, 0, change).await
}

/// [`run_with_change_before_sending`] holding the catalog fetch after
/// `skip` others; later fetches (step 8's condition read) are not held.
async fn run_with_change_at_catalog_fetch<F: std::future::Future<Output = ()>>(
    fx: &Fixture,
    request: &OperationWriteRequest,
    skip: u64,
    change: F,
) -> WriteResult {
    let hold = &fx.hub.state.catalog_hold;
    hold.skip.store(skip, Ordering::SeqCst);
    hold.on.store(true, Ordering::SeqCst);
    let (result, ()) = tokio::join!(fx.run(request), async {
        hold.arrived.notified().await;
        change.await;
        hold.on.store(false, Ordering::SeqCst);
        hold.release.notify_one();
    });
    hold.on.store(false, Ordering::SeqCst);
    result
}

async fn assert_stopped_before_sending(fx: &Fixture, result: &WriteResult, code: &str) {
    assert_eq!(result.outcome, Outcome::Refused, "{result:?}");
    assert_eq!(result.reason.as_deref(), Some(code));
    assert!(fx.hub.writes().is_empty(), "sent");
    // The `pending` row of step 6 is finished as the refusal.
    let finish = fx.finished("command").await;
    assert_eq!(finish.outcome, Outcome::Refused);
    assert_eq!(finish.reason.as_deref(), Some(code));
    assert_eq!(
        fx.latest("command").await.unwrap().0.id,
        result.record_id.clone().unwrap()
    );
}

#[tokio::test]
async fn a_phase_change_before_the_send_starts_stops_it() {
    let fx = Fixture::new().await;
    let result =
        run_with_change_before_sending(&fx, &button("command", 0, json!(true)), fx.transition())
            .await;
    assert_stopped_before_sending(&fx, &result, reason::PHASE_CHANGED).await;
}

#[tokio::test]
async fn an_auth_change_before_the_send_starts_stops_it() {
    let fx = Fixture::new().await;
    let request = button("command", 0, json!(true));
    // The local session's role changes.
    let result = run_with_change_before_sending(&fx, &request, async {
        let config = fx.auth.auth().settings().auth_config().await.unwrap();
        fx.auth
            .auth()
            .set_auth_config(&AuthSettings {
                disabled_role: Role::Viewer,
                ..config
            })
            .await
            .unwrap();
    })
    .await;
    assert_stopped_before_sending(&fx, &result, reason::AUTH_CHANGED).await;
    // The local session ends (auth-disabled mode off, which Banto v8.0.0
    // allows only once an administrator exists).
    fx.auth
        .auth()
        .users()
        .create_user("chief", "correct-horse-1", "管理者", Role::Admin)
        .await
        .unwrap();
    let result = run_with_change_before_sending(&fx, &request, async {
        let config = fx.auth.auth().settings().auth_config().await.unwrap();
        fx.auth
            .auth()
            .set_auth_config(&AuthSettings {
                disabled: false,
                ..config
            })
            .await
            .unwrap();
    })
    .await;
    assert_stopped_before_sending(&fx, &result, reason::AUTH_CHANGED).await;
}

#[tokio::test]
async fn leaving_runtime_mode_before_the_send_starts_stops_it() {
    let fx = Fixture::new().await;
    let result = run_with_change_before_sending(&fx, &button("command", 0, json!(true)), async {
        fx.env.runtime.store(false, Ordering::SeqCst);
    })
    .await;
    assert_stopped_before_sending(&fx, &result, reason::NOT_RUNTIME).await;
}

#[tokio::test]
async fn a_change_after_the_send_started_does_not_stop_it() {
    let fx = Fixture::new().await;
    let hold = &fx.hub.state.write_hold;
    hold.on.store(true, Ordering::SeqCst);
    let request = button("command", 0, json!(true));
    let (result, ()) = tokio::join!(fx.run(&request), async {
        hold.arrived.notified().await;
        // The transition lock is free while the Hub has not answered.
        tokio::time::timeout(LONG, fx.transition())
            .await
            .expect("the send held the transition lock");
        assert_eq!(fx.auth.phase().await, AuthPhase::Operational);
        hold.release.notify_one();
    });
    assert_eq!(result.outcome, Outcome::Ok, "{result:?}");
    assert_eq!(fx.finished("command").await.outcome, Outcome::Ok);
    assert_eq!(fx.hub.writes().len(), 1);
}

#[tokio::test]
async fn a_second_write_while_one_is_sending_is_busy() {
    let fx = Fixture::new().await;
    let hold = &fx.hub.state.write_hold;
    hold.on.store(true, Ordering::SeqCst);
    let request = button("command", 0, json!(true));
    let (first, second) = tokio::join!(fx.run(&request), async {
        hold.arrived.notified().await;
        hold.on.store(false, Ordering::SeqCst);
        let second = fx.run(&button("mode", 0, json!(1))).await;
        hold.release.notify_one();
        second
    });
    assert_eq!(first.outcome, Outcome::Ok);
    assert_eq!(second.outcome, Outcome::Refused);
    assert_eq!(second.reason.as_deref(), Some(reason::BUSY));
    assert_eq!(
        fx.finished("mode").await.reason.as_deref(),
        Some(reason::BUSY)
    );
    assert_eq!(fx.hub.writes().len(), 1);
    // The slot is free again.
    assert_eq!(
        fx.run(&button("mode", 0, json!(1))).await.outcome,
        Outcome::Ok
    );
}

#[tokio::test]
async fn nothing_is_sent_when_the_pending_row_cannot_be_written() {
    let fx = Fixture::new().await;
    fx.log
        .db()
        .execute_for_test("CREATE TRIGGER fail_insert BEFORE INSERT ON operation BEGIN SELECT RAISE(ABORT, 'disk full'); END")
        .await;
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::Refused);
    assert_eq!(result.reason.as_deref(), Some(reason::RECORD_FAILED));
    assert_eq!(result.record_id, None);
    assert!(result.unrecorded);
    assert!(fx.hub.writes().is_empty());
    fx.log
        .db()
        .execute_for_test("DROP TRIGGER fail_insert")
        .await;
    assert!(fx.latest("command").await.is_none());
    // The send slot was not kept.
    assert_eq!(
        fx.run(&button("command", 0, json!(true))).await.outcome,
        Outcome::Ok
    );
}

#[tokio::test]
async fn an_outcome_that_cannot_be_written_is_returned_and_shown_as_unrecorded() {
    let fx = Fixture::new().await;
    fx.log
        .db()
        .execute_for_test("CREATE TRIGGER fail_update BEFORE UPDATE ON operation BEGIN SELECT RAISE(ABORT, 'disk full'); END")
        .await;
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::Ok);
    assert_eq!(result.audit_id, Some(42));
    assert!(result.unrecorded);
    let (row, state) = fx.latest("command").await.unwrap();
    assert_eq!(Some(row.id), result.record_id);
    let RecordState::Unrecorded {
        finish: Some(finish),
    } = state
    else {
        panic!("{state:?}");
    };
    assert_eq!(finish.outcome, Outcome::Ok);
    assert_eq!(finish.audit_id, Some(42));
    // The next write that reaches the record rewrites it; it is not re-sent.
    fx.log
        .db()
        .execute_for_test("DROP TRIGGER fail_update")
        .await;
    fx.run(&button("mode", 0, json!(1))).await;
    let finish = match fx.latest("command").await.unwrap().1 {
        RecordState::Finished(finish) => finish,
        other => panic!("{other:?}"),
    };
    assert_eq!(finish.outcome, Outcome::Ok);
    assert_eq!(fx.hub.writes().len(), 2);
}

impl Fixture {
    /// Make the send task panic once the write has returned: in a sent
    /// write, `now_ms` is called for the request (1), then for the outcome in
    /// the send task (2).
    fn panic_after_the_send(&self) {
        self.env.clock_calls.store(0, Ordering::SeqCst);
        self.env.panic_at_call.store(2, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn a_send_task_that_panics_is_finished_uncertain_and_frees_the_slot() {
    let fx = Fixture::new().await;
    fx.panic_after_the_send();
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::Uncertain, "{result:?}");
    assert_eq!(result.reason.as_deref(), Some(INTERRUPTED));
    assert!(!result.unrecorded);
    // Recorded, not left `Sending`.
    let finish = fx.finished("command").await;
    assert_eq!(finish.outcome, Outcome::Uncertain);
    assert_eq!(finish.reason.as_deref(), Some(INTERRUPTED));
    assert_eq!(fx.hub.writes().len(), 1);
    // The send slot is free: the next write is sent, the first is not re-sent.
    assert_eq!(
        fx.run(&button("mode", 0, json!(1))).await.outcome,
        Outcome::Ok
    );
    assert_eq!(fx.hub.writes().len(), 2);
}

#[tokio::test]
async fn a_send_task_that_panics_is_finished_even_when_the_caller_stops_waiting() {
    let fx = Fixture::new().await;
    let hold = &fx.hub.state.write_hold;
    hold.on.store(true, Ordering::SeqCst);
    fx.panic_after_the_send();
    let request = button("command", 0, json!(true));
    // The caller goes away while the Hub holds the write.
    tokio::select! {
        _ = fx.run(&request) => panic!("the write returned while the Hub held it"),
        () = hold.arrived.notified() => {}
    }
    hold.on.store(false, Ordering::SeqCst);
    hold.release.notify_one();
    let mut finish = None;
    for _ in 0..200 {
        if let Some((_, RecordState::Finished(done))) = fx.latest("command").await {
            finish = Some(done);
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let finish = finish.expect("the row was finished");
    assert_eq!(finish.outcome, Outcome::Uncertain);
    assert_eq!(finish.reason.as_deref(), Some(INTERRUPTED));
    assert_eq!(
        fx.run(&button("mode", 0, json!(1))).await.outcome,
        Outcome::Ok
    );
    assert_eq!(fx.hub.writes().len(), 2);
}

#[tokio::test]
async fn a_panicked_send_whose_outcome_cannot_be_written_reads_as_unrecorded() {
    let fx = Fixture::new().await;
    fx.log
        .db()
        .execute_for_test("CREATE TRIGGER fail_update BEFORE UPDATE ON operation BEGIN SELECT RAISE(ABORT, 'disk full'); END")
        .await;
    fx.panic_after_the_send();
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::Uncertain);
    assert!(result.unrecorded);
    let RecordState::Unrecorded {
        finish: Some(finish),
    } = fx.latest("command").await.unwrap().1
    else {
        panic!("not unrecorded");
    };
    assert_eq!(finish.reason.as_deref(), Some(INTERRUPTED));
    // The slot is free; the next write is refused by the record, not `busy`.
    let next = fx.run(&button("mode", 0, json!(1))).await;
    assert_ne!(next.reason.as_deref(), Some(reason::BUSY), "{next:?}");
}

// The operation rows of the faceplate (`operation_view`, §8, O3a).

impl Fixture {
    fn view_context(&self) -> ViewContext<'_> {
        let write = self.context();
        ViewContext {
            env: write.env,
            auth: write.auth,
            log: Some(write.log),
            project: write.project,
            hub: write.hub,
        }
    }

    async fn view(&self) -> OperationView {
        view_with(&self.view_context()).await
    }
}

async fn view_with(context: &ViewContext<'_>) -> OperationView {
    let request = OperationViewRequest {
        equipment_id: PUMP.into(),
    };
    operation_view(context, &request).await.unwrap()
}

fn slot<'a>(view: &'a OperationView, name: &str) -> Option<&'a LatestRow> {
    view.slots
        .iter()
        .find(|slot| slot.slot == name)
        .expect("a write slot")
        .latest
        .as_ref()
}

#[tokio::test]
async fn the_view_lists_the_write_slots_with_their_last_requests() {
    let fx = Fixture::new().await;
    let view = fx.view().await;
    assert_eq!(view.project_id.as_deref(), Some(PROJECT_ID));
    assert_eq!(view.project_digest.as_deref(), Some(DIGEST));
    assert_eq!(view.blocked, None);
    assert_eq!(view.phase, "initializing");
    let names: Vec<&str> = view.slots.iter().map(|slot| slot.slot.as_str()).collect();
    assert_eq!(names, ["command", "speedSp", "mode", "spare"]);
    assert!(view.slots.iter().all(|slot| slot.latest.is_none()));
    // Reading records nothing.
    assert!(fx.latest("command").await.is_none());

    let sent = fx.run(&button("command", 0, json!(true))).await;
    fx.run(&button("command", 1, json!(false))).await;
    fx.run(&button("spare", 0, json!(true))).await;
    let view = fx.view().await;
    let command = slot(&view, "command").unwrap();
    assert_ne!(Some(command.id.clone()), sent.record_id, "the last one");
    assert_eq!(command.state, LatestState::Finished);
    assert_eq!(command.outcome, Some(Outcome::Ok));
    assert_eq!(command.reason, None);
    assert_eq!(command.audit_id, Some(42));
    assert_eq!(command.tag.as_deref(), Some(COMMAND_TAG));
    assert_eq!(command.value, Some(json!(false)));
    assert!(command.finished_at_ms.unwrap() >= command.requested_at_ms);
    let spare = slot(&view, "spare").unwrap();
    assert_eq!(spare.outcome, Some(Outcome::Refused));
    assert_eq!(spare.reason.as_deref(), Some(reason::UNBOUND));
    assert_eq!(spare.tag, None);
    assert!(slot(&view, "mode").is_none());
    // The webview's shape.
    let json = serde_json::to_value(&view).unwrap();
    assert_eq!(json["blocked"], Value::Null);
    assert_eq!(json["slots"][0]["latest"]["state"], "finished");
    assert_eq!(json["slots"][0]["latest"]["outcome"], "ok");
    assert_eq!(json["slots"][0]["latest"]["auditId"], 42);
    assert!(json["slots"][0]["latest"]["finishedAtMs"].is_i64());
    assert_eq!(json["slots"][1]["latest"], Value::Null);
}

#[tokio::test]
async fn the_view_hides_every_row_when_one_cannot_be_read() {
    let fx = Fixture::new().await;
    fx.run(&button("command", 0, json!(true))).await;
    fx.run(&button("spare", 0, json!(true))).await;
    // `spare` (the last slot) holds a user that is not text: unreadable.
    fx.log
        .db()
        .execute_for_test("UPDATE operation SET user = X'FF' WHERE slot = 'spare'")
        .await;
    let view = fx.view().await;
    assert_eq!(view.blocked, Some(reason::RECORD_FAILED));
    assert_eq!(view.slots.len(), 4);
    // `command` was read before `spare` failed, and is not shown either.
    assert!(view.slots.iter().all(|slot| slot.latest.is_none()));
}

#[tokio::test]
async fn the_view_shows_the_row_being_sent_and_busy() {
    let fx = Fixture::new().await;
    let hold = &fx.hub.state.write_hold;
    hold.on.store(true, Ordering::SeqCst);
    let request = button("command", 0, json!(true));
    let (result, view) = tokio::join!(fx.run(&request), async {
        hold.arrived.notified().await;
        hold.on.store(false, Ordering::SeqCst);
        let view = fx.view().await;
        hold.release.notify_one();
        view
    });
    assert_eq!(view.blocked, Some(reason::BUSY));
    let command = slot(&view, "command").unwrap();
    assert_eq!(Some(command.id.clone()), result.record_id);
    assert_eq!(command.state, LatestState::Sending);
    assert_eq!(command.outcome, None);
    assert_eq!(command.finished_at_ms, None);
    assert_eq!(command.value, Some(json!(true)));
    let view = fx.view().await;
    assert_eq!(view.blocked, None);
    assert_eq!(slot(&view, "command").unwrap().state, LatestState::Finished);
}

#[tokio::test]
async fn the_view_shows_unrecorded_rows_with_and_without_their_outcome() {
    let fx = Fixture::new().await;
    fx.log
        .db()
        .execute_for_test("CREATE TRIGGER fail_update BEFORE UPDATE ON operation BEGIN SELECT RAISE(ABORT, 'disk full'); END")
        .await;
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert!(result.unrecorded);
    // A row an earlier process left `pending`.
    let mut earlier = fx.latest("command").await.unwrap().0.request;
    earlier.slot = "mode".into();
    fx.log
        .db()
        .insert_pending("earlier", &earlier)
        .await
        .unwrap();

    let view = fx.view().await;
    let command = slot(&view, "command").unwrap();
    assert_eq!(command.state, LatestState::Unrecorded);
    assert_eq!(command.outcome, Some(Outcome::Ok));
    assert_eq!(command.audit_id, Some(42));
    assert!(command.finished_at_ms.is_some());
    let mode = slot(&view, "mode").unwrap();
    assert_eq!(mode.id, "earlier");
    assert_eq!(mode.state, LatestState::Unrecorded);
    assert_eq!(mode.outcome, None);
    assert_eq!(mode.reason, None);
    assert_eq!(mode.finished_at_ms, None);
    let json = serde_json::to_value(&view).unwrap();
    assert_eq!(json["slots"][2]["latest"]["state"], "unrecorded");
    assert_eq!(json["slots"][2]["latest"]["outcome"], Value::Null);
}

/// `blocked` is the write's own steps 2 and 5: the write with the same
/// context is refused with the same code.
async fn assert_blocked(fx: &Fixture, context: ViewContext<'_>, code: &str, phase: &str) {
    let view = view_with(&context).await;
    assert_eq!(view.blocked, Some(code));
    assert_eq!(view.phase, phase);
    let write = OperationWrite {
        env: context.env,
        auth: context.auth,
        log: fx.log.clone(),
        project: context.project,
        hub: context.hub,
    };
    let result = operation_write(&write, &fx.bound(&button("command", 0, json!(true))).await).await;
    assert_eq!(result.reason.as_deref(), Some(code), "{result:?}");
}

#[tokio::test]
async fn the_view_is_blocked_by_the_rules_of_the_write() {
    let fx = Fixture::new().await;
    fx.env.runtime.store(false, Ordering::SeqCst);
    assert_blocked(&fx, fx.view_context(), reason::NOT_RUNTIME, "initializing").await;
    fx.env.runtime.store(true, Ordering::SeqCst);
    let mut context = fx.view_context();
    context.auth = None;
    assert_blocked(&fx, context, reason::AUTH_UNAVAILABLE, PHASE_UNKNOWN).await;
    let mut context = fx.view_context();
    context.project = None;
    let view = view_with(&context).await;
    assert_eq!(view.project_id, None);
    assert!(view.slots.is_empty());
    assert_blocked(&fx, context, reason::PROJECT_CHANGED, "initializing").await;
    let mut context = fx.view_context();
    context.hub.relay = None;
    assert_blocked(&fx, context, reason::SERVER_UNAVAILABLE, "initializing").await;
    fx.hub_status(200, BEFORE_CONTRACT);
    assert_blocked(
        &fx,
        fx.view_context(),
        reason::HUB_UNSUPPORTED,
        "initializing",
    )
    .await;
    fx.hub_status(200, WITH_CONTRACT);
    // The server cannot be asked about the Hub: the server's reason, not
    // `hub_unsupported` (PR-R4).
    let mut context = fx.view_context();
    context.hub.reader = no_server();
    let view = view_with(&context).await;
    assert_eq!(view.blocked, Some(reason::SERVER_UNAVAILABLE));
    // The record could not be opened: the slots are listed without rows.
    let mut context = fx.view_context();
    context.log = None;
    let view = view_with(&context).await;
    assert_eq!(view.blocked, Some(reason::RECORD_FAILED));
    assert_eq!(view.slots.len(), 4);
    assert!(view.slots.iter().all(|slot| slot.latest.is_none()));
    // A transition stopped after its first step, then the operation phase.
    fx.create_admin().await;
    // (A wrong password is refused before step 1, so stop it there instead.)
    assert!(fx
        .auth
        .transition_with("chief", "correct-horse-1", || true, &mut |point| {
            point != Checkpoint::Transitioning
        })
        .await
        .is_err());
    assert_blocked(
        &fx,
        fx.view_context(),
        reason::PHASE_UNAVAILABLE,
        "transitioning",
    )
    .await;
    fx.transition().await;
    assert_blocked(
        &fx,
        fx.view_context(),
        reason::NOT_AUTHORIZED,
        "operational",
    )
    .await;
    // O5: holding `scada.equipment.operate` unblocks it.
    fx.grant("chief", &[EQUIPMENT_OPERATE]).await;
    let view = view_with(&fx.view_context()).await;
    assert_eq!(view.blocked, None);
    assert_eq!(view.phase, "operational");
}

#[tokio::test]
async fn the_view_refuses_an_unknown_or_malformed_equipment() {
    let fx = Fixture::new().await;
    let context = fx.view_context();
    for (id, code) in [
        ("nope".to_owned(), reason::UNKNOWN_EQUIPMENT),
        (String::new(), reason::INVALID_REQUEST),
        ("x".repeat(129), reason::INVALID_REQUEST),
    ] {
        let request = OperationViewRequest { equipment_id: id };
        assert_eq!(operation_view(&context, &request).await, Err(code));
    }
    // Another pump of the type: the same slots, bound or not.
    let request = OperationViewRequest {
        equipment_id: super::tests::OTHER_PUMP.into(),
    };
    let other = operation_view(&context, &request).await.unwrap();
    assert_eq!(other.slots.len(), 4);
    let request: OperationViewRequest =
        serde_json::from_value(json!({"equipmentId": PUMP})).unwrap();
    assert_eq!(request.equipment_id, PUMP);
    assert!(serde_json::from_value::<OperationViewRequest>(
        json!({"equipmentId": PUMP, "projectId": "x"})
    )
    .is_err());
}

#[tokio::test]
async fn a_tripped_key_stops_later_writes_without_sending() {
    let fx = Fixture::new().await;
    fx.hub
        .reply(Reply::Status(403, r#"{"error":"key_tripped"}"#));
    let command = button("command", 0, json!(true));
    let result = fx.run(&command).await;
    assert_eq!(result.outcome, Outcome::Stopped);
    assert_eq!(fx.hub.writes().len(), 1);
    fx.hub.reply(Reply::Status(200, r#"{"audit_id": 43}"#));
    assert_refused_after_send(&fx, &command, reason::WRITE_STOPPED).await;
    let view = fx.view().await;
    assert_eq!(view.blocked, Some(reason::WRITE_STOPPED));
    // Resumed on the screen: the next write is sent and the Hub checks it.
    assert!(fx.log.resume(0).await.unwrap());
    assert_eq!(fx.run(&command).await.outcome, Outcome::Ok);
    assert_eq!(fx.hub.writes().len(), 2);
}

#[tokio::test]
async fn a_refused_key_makes_later_writes_key_invalid() {
    let fx = Fixture::new().await;
    fx.hub
        .reply(Reply::Status(401, r#"{"error":"unauthorized"}"#));
    let command = button("command", 0, json!(true));
    assert_eq!(fx.run(&command).await.outcome, Outcome::NotSent);
    assert_refused_after_send(&fx, &command, reason::KEY_INVALID).await;
    assert_eq!(fx.view().await.blocked, Some(reason::KEY_INVALID));
    // The contract and the key come first (§4-5).
    fx.hub_status(200, BEFORE_CONTRACT);
    assert_refused_after_send(&fx, &command, reason::HUB_UNSUPPORTED).await;
}

#[tokio::test]
async fn a_write_inside_the_minimum_interval_is_too_soon() {
    let mut fx = Fixture::new().await;
    fx.min_interval = Some(Duration::from_secs(60));
    let command = button("command", 0, json!(true));
    assert_eq!(fx.run(&command).await.outcome, Outcome::Ok);
    assert_refused_after_send(&fx, &command, reason::TOO_SOON).await;
    // The view does not show `too_soon`: it depends on when the next
    // request comes.
    assert_eq!(fx.view().await.blocked, None);
    // With no interval the next write goes.
    fx.min_interval = Some(Duration::ZERO);
    assert_eq!(fx.run(&command).await.outcome, Outcome::Ok);
}

/// With nothing set, a stop right after another operation goes (#561): the
/// terminal, shared by every operator of this host, has no interval.
#[tokio::test]
async fn a_stop_right_after_another_write_goes_by_default() {
    let mut fx = Fixture::new().await;
    fx.min_interval = None;
    let sent = fx.hub.writes().len();
    for (index, value) in [(0, true), (1, false)] {
        let command = button("command", index, json!(value));
        assert_eq!(fx.run(&command).await.outcome, Outcome::Ok, "{value}");
    }
    assert_eq!(fx.hub.writes().len(), sent + 2);
}

/// The product reads the terminal setting at the check (O2c-4b, #324
/// owner's review): an interval saved while a write waits for the catalog
/// applies to that write, which has not been checked yet.
#[tokio::test]
async fn an_interval_saved_while_a_write_waits_for_the_catalog_applies_to_it() {
    let mut fx = Fixture::new().await;
    fx.min_interval = None;
    fx.log.set_min_interval(100).await.unwrap();
    let command = button("command", 0, json!(true));
    assert_eq!(fx.run(&command).await.outcome, Outcome::Ok);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let sent = fx.hub.writes().len();
    let result = run_with_change_before_sending(&fx, &command, async {
        fx.log.set_min_interval(60_000).await.unwrap();
    })
    .await;
    assert_eq!(result.outcome, Outcome::Refused, "{result:?}");
    assert_eq!(result.reason.as_deref(), Some(reason::TOO_SOON));
    assert_eq!(fx.hub.writes().len(), sent);
    // Back to the short interval, the next write goes.
    fx.log.set_min_interval(100).await.unwrap();
    assert_eq!(fx.run(&command).await.outcome, Outcome::Ok);
}

/// A refusal after earlier sends: recorded, nothing more sent.
async fn assert_refused_after_send(fx: &Fixture, request: &OperationWriteRequest, code: &str) {
    let sent = fx.hub.writes().len();
    let result = fx.run(request).await;
    assert_eq!(result.outcome, Outcome::Refused, "{code}: {result:?}");
    assert_eq!(result.reason.as_deref(), Some(code));
    let (row, _) = fx.latest(&request.slot_name).await.unwrap();
    assert_eq!(Some(row.id), result.record_id, "{code}");
    assert_eq!(fx.hub.writes().len(), sent, "{code}: sent");
}

// The send through the terminal's server (S9b-5b).
#[path = "relay_flow_tests.rs"]
mod relay_flow_tests;

// The host's tag-out check after step 3 (#315 T2).
#[path = "tagout_flow_tests.rs"]
mod tagout_flow_tests;

// The owner's acceptance of the tag-out check with two terminals (#315 T2b).
#[path = "tagout_acceptance_tests.rs"]
mod tagout_acceptance_tests;

// Who places and removes tags (tagout-operator-identity §3, §4, PR 3b).
#[path = "tagout_access_flow_tests.rs"]
mod tagout_access_flow_tests;

// The person's own display language (#607 L4b-2), on this file's server.
#[path = "personal_language_flow_tests.rs"]
mod personal_language_flow_tests;

// The Hub read through the terminal's server (PR-R4).
#[path = "hub_query_flow_tests.rs"]
mod hub_query_flow_tests;

// `write.when` (instrument-faceplate §2, #311 F4a).

impl Fixture {
    async fn gated() -> Self {
        let mut fx = Self::new().await;
        fx.project = gated_project();
        fx.hub
            .state
            .rows
            .lock()
            .unwrap()
            .push((GATED_TAG, "f32", true, true));
        fx
    }

    fn mode(&self, v: Option<f64>, q: &'static str) {
        *self.hub.state.values.lock().unwrap() = vec![(MODE_TAG, v, q)];
    }
}

fn set_mode_row(fx: &Fixture, data_type: &'static str, enabled: bool) {
    let mut rows = fx.hub.state.rows.lock().unwrap();
    let row = rows.iter_mut().find(|row| row.0 == MODE_TAG).unwrap();
    row.1 = data_type;
    row.2 = enabled;
}

fn gated(text: &str, expected: Value) -> OperationWriteRequest {
    OperationWriteRequest {
        slot_name: "gated".into(),
        ..input(text, expected)
    }
}

#[tokio::test]
async fn a_write_whose_condition_is_not_met_is_refused_and_never_sent() {
    let fx = Fixture::gated().await;
    let request = gated("10", json!(10));
    // Outside the values, not Good, without a value, unreadable.
    for (v, q) in [
        (Some(1.0), "good"),
        (Some(2.0), "bad"),
        (Some(2.0), "stale"),
        (None, "good"),
        (Some(2.5), "good"),
    ] {
        fx.mode(v, q);
        assert_refused(&fx, &request, reason::CONDITION_NOT_MET).await;
    }
    // The Hub has no row for the tag, or does not answer.
    *fx.hub.state.values.lock().unwrap() = Vec::new();
    assert_refused(&fx, &request, reason::CONDITION_NOT_MET).await;
    fx.mode(Some(2.0), "good");
    fx.hub.state.values_status.store(503, Ordering::SeqCst);
    assert_refused(&fx, &request, reason::CONDITION_NOT_MET).await;
    fx.hub.state.values_status.store(200, Ordering::SeqCst);
    // A Good value of a tag the condition slot cannot be read through (as
    // the Runtime's subscription rejects it): disabled, or not a numeric
    // type for a state slot.
    for (data_type, enabled) in [("u16", false), ("bit", true), ("string", true)] {
        set_mode_row(&fx, data_type, enabled);
        assert_refused(&fx, &request, reason::CONDITION_NOT_MET).await;
    }
    set_mode_row(&fx, "u16", true);
    // The catalog cannot be read.
    fx.hub.state.catalog_status.store(503, Ordering::SeqCst);
    assert_refused(&fx, &request, reason::CONDITION_NOT_MET).await;
    fx.hub.state.catalog_status.store(200, Ordering::SeqCst);
    // The values were read against another catalog revision than the one
    // the tag was checked in (the Hub reloaded between the two reads).
    fx.hub.state.values_revision_skew.store(1, Ordering::SeqCst);
    assert_refused(&fx, &request, reason::CONDITION_NOT_MET).await;
    fx.hub.state.values_revision_skew.store(0, Ordering::SeqCst);
    // The condition slot is not adopted.
    assert_refused(
        &fx,
        &button("gatedSpare", 0, json!(true)),
        reason::CONDITION_NOT_MET,
    )
    .await;
    // Met: sent once.
    for mode in [2.0, 3.0] {
        fx.mode(Some(mode), "good");
        let result = fx.run(&request).await;
        assert_eq!(result.outcome, Outcome::Ok, "{result:?}");
    }
    let writes = fx.hub.writes();
    assert_eq!(writes.len(), 2);
    assert_eq!(writes[0].0, format!("/api/v1/values/{GATED_TAG}"));
}

#[tokio::test]
async fn the_condition_is_checked_after_the_permission_and_before_the_value() {
    let fx = Fixture::gated().await;
    fx.mode(Some(1.0), "good");
    // A value out of range is refused by the condition first.
    assert_refused(&fx, &gated("999", json!(999)), reason::CONDITION_NOT_MET).await;
    // The permission comes first.
    fx.env.runtime.store(false, Ordering::SeqCst);
    assert_refused(&fx, &gated("10", json!(10)), reason::NOT_RUNTIME).await;
    fx.env.runtime.store(true, Ordering::SeqCst);
    // Without the server the condition cannot be read.
    let mut context = fx.context();
    context.hub.reader = no_server();
    let result = operation_write(&context, &fx.bound(&gated("10", json!(10))).await).await;
    assert_eq!(result.reason.as_deref(), Some(reason::CONDITION_NOT_MET));
    assert!(fx.hub.writes().is_empty());
    // A slot without `when` is not read against it.
    let result = fx.run(&button("command", 0, json!(true))).await;
    assert_eq!(result.outcome, Outcome::Ok, "{result:?}");
    assert_eq!(fx.hub.writes().len(), 1);
}

#[tokio::test]
async fn a_condition_changed_before_the_send_starts_stops_it() {
    let fx = Fixture::gated().await;
    fx.mode(Some(2.0), "good");
    let request = gated("10", json!(10));
    // Met at step 3, changed while step 4 fetches the catalog (after the
    // view and the confirmation showed it met). Step 3's own catalog read
    // for the condition is let through first.
    let result = run_with_change_at_catalog_fetch(&fx, &request, 1, async {
        fx.mode(Some(1.0), "good");
    })
    .await;
    assert_eq!(result.outcome, Outcome::Refused, "{result:?}");
    assert_eq!(result.reason.as_deref(), Some(reason::CONDITION_NOT_MET));
    assert!(fx.hub.writes().is_empty(), "sent");
    // The `pending` row of step 6 is finished as the refusal.
    let finish = fx.finished("gated").await;
    assert_eq!(finish.outcome, Outcome::Refused);
    assert_eq!(finish.reason.as_deref(), Some(reason::CONDITION_NOT_MET));
    assert_eq!(
        fx.latest("gated").await.unwrap().0.id,
        result.record_id.unwrap()
    );
}

#[tokio::test]
async fn the_view_marks_the_rows_whose_condition_is_not_met() {
    let fx = Fixture::gated().await;
    let blocked = |view: &OperationView, name: &str| {
        view.slots
            .iter()
            .find(|slot| slot.slot == name)
            .unwrap()
            .blocked
    };
    fx.mode(Some(2.0), "good");
    let view = fx.view().await;
    assert_eq!(view.blocked, None);
    assert_eq!(blocked(&view, "gated"), None);
    assert_eq!(blocked(&view, "command"), None);
    assert_eq!(
        blocked(&view, "gatedSpare"),
        Some(reason::CONDITION_NOT_MET),
        "unadopted"
    );
    let json = serde_json::to_value(&view).unwrap();
    assert_eq!(json["slots"][0]["blocked"], Value::Null);
    fx.mode(Some(1.0), "good");
    let view = fx.view().await;
    assert_eq!(blocked(&view, "gated"), Some(reason::CONDITION_NOT_MET));
    assert_eq!(blocked(&view, "command"), None);
    fx.hub.state.values_status.store(503, Ordering::SeqCst);
    fx.mode(Some(2.0), "good");
    let view = fx.view().await;
    assert_eq!(blocked(&view, "gated"), Some(reason::CONDITION_NOT_MET));
    // A view blocked as a whole does not ask the Hub, and marks no row.
    fx.env.runtime.store(false, Ordering::SeqCst);
    let view = fx.view().await;
    assert_eq!(view.blocked, Some(reason::NOT_RUNTIME));
    assert_eq!(blocked(&view, "gated"), None);
}

#[tokio::test]
async fn a_simulated_condition_opens_a_write_like_a_real_one() {
    // 2026-12-05 owner decision: the value's source is not looked at, so a
    // condition the Hub simulates meets `write.when` like a real one.
    let fx = Fixture::gated().await;
    let request = gated("10", json!(10));
    // A value outside the listed ones is still refused, simulated or not.
    *fx.hub.state.values_source.lock().unwrap() = "simulation";
    fx.mode(Some(1.0), "good");
    assert_refused(&fx, &request, reason::CONDITION_NOT_MET).await;
    fx.mode(Some(2.0), "good");
    let mut sent = 0;
    for source in ["simulation", "derived_simulation", "real"] {
        *fx.hub.state.values_source.lock().unwrap() = source;
        let view = fx.view().await;
        let gated_row = view.slots.iter().find(|slot| slot.slot == "gated").unwrap();
        assert_eq!(gated_row.blocked, None, "{source}");
        let result = fx.run(&request).await;
        assert_eq!(result.outcome, Outcome::Ok, "{source} {result:?}");
        sent += 1;
        assert_eq!(fx.hub.writes().len(), sent, "{source}");
    }
}

// The pressed cell of a screen table (screen-write-entry §5.3, #312 W3b).

#[tokio::test]
async fn a_table_cell_write_is_sent_and_a_mismatched_cell_is_recorded_as_invalid() {
    let mut fx = Fixture::new().await;
    fx.project = table_project();
    let wrong = cell_input("10", json!(10), 1, 1);
    let result = assert_refused(&fx, &wrong, reason::INVALID_REQUEST).await;
    assert!(result.record_id.is_some());
    // A display-only cell of the same slot is not a write entry (#472 review).
    let display_only = cell_input("10", json!(10), 2, 1);
    let result = assert_refused(&fx, &display_only, reason::INVALID_REQUEST).await;
    assert!(result.record_id.is_some());
    assert!(fx.hub.writes().is_empty());
    let result = fx.run(&cell_input("10", json!(10), 0, 1)).await;
    assert_eq!(result.outcome, Outcome::Ok, "{result:?}");
    assert_eq!(result.tag.as_deref(), Some(SPEED_TAG));
    assert_eq!(fx.hub.writes().len(), 1);
}
