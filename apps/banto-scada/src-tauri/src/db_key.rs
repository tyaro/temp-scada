//! The commands of the key of the Hub's DB Commands (S10b B3-2,
//! server-automation design §4.5; `scada_host::db_key`): Editor's, on the
//! terminal that runs the server, an Admin's in operation
//! (`settings_admin`). Every error is a string: a refusal of the mode or the
//! login, `not_embedded`, or `DbKeyError::as_str`.
//!
//! A key is asked of the Hub before it is kept, with no lock held, so one the
//! Hub does not take never replaces another. It is tied to the Hub the
//! server is connected to, by the `hub_id`. A key registered or deleted while
//! the Hub was asked is the later one: the registration is refused
//! ([`KEY_CHANGED`]).

use std::sync::Arc;

use scada_host::db_key::{self, DbKey, DbKeyError};
use scada_host::operation_key::WriteKeyStore;
use scada_server::{BatchRecorder, ErrorCode, ServerCore};
use serde::Serialize;
use tauri::State;

use crate::app_mode::{AppMode, Guarded};
use crate::auth::AuthState;
use crate::operation::OperationState;
use crate::server::{HeldHost, ServerHost};
use crate::settings_admin::SettingsAdmin;

/// The keyring of the key, or why there is none.
pub(crate) type DbKeyStore = Result<Arc<dyn WriteKeyStore>, &'static str>;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DbKeyStatus {
    /// What the key registered now is for; never the key.
    pub registered: Option<DbKeyOf>,
    /// The Hub the server is connected to.
    pub hub_id: Option<String>,
    /// Whether the server records with it at that Hub.
    pub usable: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DbKeyOf {
    pub endpoint: String,
    pub hub_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DbKeyRegistered {
    pub status: DbKeyStatus,
    /// The DB Commands the key may read; the Hub's administrator gives them.
    pub commands: Vec<String>,
}

/// The key was changed by another registration or a deletion meanwhile.
const KEY_CHANGED: &str = "db_key_changed";

type Refusal = Guarded<String>;

fn refused(error: DbKeyError) -> Refusal {
    Guarded::Inner(error.as_str().to_owned())
}

fn not_embedded() -> Refusal {
    Guarded::Inner(ErrorCode::NotEmbedded.as_str().to_owned())
}

async fn admin(auth: &AuthState) -> Result<SettingsAdmin<'_>, Refusal> {
    SettingsAdmin::server(auth)
        .await
        .map_err(|error| match error {
            Guarded::Mode(refusal) => Guarded::Mode(refusal),
            Guarded::Auth(reason) => Guarded::Auth(reason),
            Guarded::Inner(error) => Guarded::Inner(error.code.as_str().to_owned()),
        })
}

fn store(operations: &OperationState) -> Result<&dyn WriteKeyStore, DbKeyError> {
    let store = operations.db_keys().as_ref();
    store.map(AsRef::as_ref).map_err(|_| DbKeyError::KeyStore)
}

fn connected_hub(core: &ServerCore) -> Option<String> {
    core.automation_status().ok()?.hub_id
}

fn endpoint_of(server: &ServerHost) -> Option<String> {
    Some(server.applied()?.endpoint().to_owned())
}

/// Gives the embedded core what the key registered now records with at the
/// Hub `endpoint` the server reads, or clears it. Called with the key lock
/// held, or at the start before any command.
pub(crate) fn give_held_recorder(
    operations: &OperationState,
    held: &HeldHost<'_>,
    endpoint: Option<&str>,
) {
    // A shared terminal does not read its keyring for this.
    if held.core().is_none() {
        return;
    }
    let recorder = || {
        let (Some(endpoint), Some(key)) = (endpoint, DbKey::load(store(operations)?)?) else {
            return Ok(None);
        };
        key.recorder(endpoint)
    };
    let recorder = recorder().unwrap_or_else(|error: DbKeyError| {
        eprintln!(
            "[banto-scada] the key of the DB Commands could not be used ({})",
            error.as_str()
        );
        None
    });
    held.set_batch_recorder(recorder.map(|made| Arc::new(made) as Arc<dyn BatchRecorder>));
}

/// A shared terminal keeps no key: one left from when it ran the server goes.
pub(crate) fn drop_shared(operations: &OperationState) {
    let deleted = store(operations).and_then(db_key::delete);
    if let Err(error) = deleted {
        eprintln!(
            "[banto-scada] the key of the DB Commands of this shared terminal could not be deleted ({}); tried again at the next start",
            error.as_str()
        );
    }
}

async fn status(operations: &OperationState, server: &ServerHost) -> Result<DbKeyStatus, Refusal> {
    let held = server.held().await;
    let core = held.core().ok_or_else(not_embedded)?;
    let registered = DbKey::load(store(operations).map_err(refused)?).map_err(refused)?;
    let hub_id = connected_hub(core);
    let usable = registered.as_ref().is_some_and(|key| {
        hub_id
            .as_deref()
            .is_some_and(|now| now.eq_ignore_ascii_case(&key.hub_id))
            && endpoint_of(server).as_deref() == Some(&key.endpoint)
    });
    Ok(DbKeyStatus {
        registered: registered.map(|key| DbKeyOf {
            endpoint: key.endpoint,
            hub_id: key.hub_id,
        }),
        hub_id,
        usable,
    })
}

#[tauri::command]
pub async fn server_db_key(
    mode: State<'_, AppMode>,
    operations: State<'_, OperationState>,
    server: State<'_, ServerHost>,
) -> Result<DbKeyStatus, Refusal> {
    mode.require_editor().map_err(Guarded::Mode)?;
    status(&operations, &server).await
}

/// The server's Hub now: where it is read and its `hub_id`.
async fn hub_now(server: &ServerHost) -> Result<(String, String), Refusal> {
    let held = server.held().await;
    let core = held.core().ok_or_else(not_embedded)?;
    endpoint_of(server)
        .zip(connected_hub(core))
        .ok_or_else(|| refused(DbKeyError::NoHub))
}

#[tauri::command]
pub async fn server_db_key_register(
    mode: State<'_, AppMode>,
    auth: State<'_, AuthState>,
    operations: State<'_, OperationState>,
    server: State<'_, ServerHost>,
    secret: String,
) -> Result<DbKeyRegistered, Refusal> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let admin = admin(&auth).await?;
    let changes = operations.db_key_changes();
    let (endpoint, hub_id) = hub_now(&server).await?;
    let key = DbKey::new(&endpoint, &hub_id, &secret);
    let commands = key.check().await.map_err(refused)?;
    {
        let _keys = operations.key_lock().await;
        let held = server.held().await;
        let core = held.core().ok_or_else(not_embedded)?;
        // Another Hub was applied while this one was asked.
        let same = || {
            endpoint_of(&server).as_deref() == Some(&endpoint)
                && connected_hub(core).as_deref() == Some(&hub_id)
        };
        admin
            .run(|| async {
                if !same() {
                    return Err(DbKeyError::NoHub.as_str().to_owned());
                }
                if operations.db_key_changes() != changes {
                    return Err(KEY_CHANGED.to_owned());
                }
                operations.db_key_changing();
                store(&operations)
                    .and_then(|store| key.save(store))
                    .map_err(|error| error.as_str().to_owned())
            })
            .await
            .map_err(Guarded::Inner)?;
        give_held_recorder(&operations, &held, Some(&endpoint));
    }
    Ok(DbKeyRegistered {
        status: status(&operations, &server).await?,
        commands,
    })
}

#[tauri::command]
pub async fn server_db_key_delete(
    mode: State<'_, AppMode>,
    auth: State<'_, AuthState>,
    operations: State<'_, OperationState>,
    server: State<'_, ServerHost>,
) -> Result<DbKeyStatus, Refusal> {
    mode.require_editor().map_err(Guarded::Mode)?;
    let admin = admin(&auth).await?;
    {
        let _keys = operations.key_lock().await;
        let held = server.held().await;
        held.core().ok_or_else(not_embedded)?;
        admin
            .run(|| async {
                operations.db_key_changing();
                store(&operations)
                    .and_then(db_key::delete)
                    .map_err(|error| error.as_str().to_owned())
            })
            .await
            .map_err(Guarded::Inner)?;
        held.set_batch_recorder(None);
    }
    status(&operations, &server).await
}
