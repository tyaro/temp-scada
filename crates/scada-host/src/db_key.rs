//! The key of the Hub's DB Commands (S10b B3-2, server-automation design
//! §4.5): what the server records batches with.
//!
//! - Apart from the read key and the write key: the Hub gives it to the DB
//!   Commands only, and neither of the others reaches them.
//! - Kept in the OS keyring under its own service ([`DB_KEY_SERVICE`]) as one
//!   entry, with the endpoint and the `hub_id` it was registered for: the
//!   three change together or not at all. It never goes back to the webview.
//! - Only the terminal that runs the server uses one, and only for that Hub.
//! - The requests go to the endpoint the server reads the Hub at. The Hub and
//!   the client take a plain `http` one on this computer only, so a Hub on
//!   another computer has no key here yet ([`DbKeyError::NotLocal`]).
use banto_tagclient::{DbApiKey, DbClient, Endpoint, ErrorKind};
use scada_server::HubBatchRecorder;
use serde::{Deserialize, Serialize};

use crate::operation_key::WriteKeyStore;

/// The keyring service of the key.
pub const DB_KEY_SERVICE: &str = "temp-scada-hub-db";
/// Its one entry.
const ENTRY: &str = "db";

/// Why the key could not be registered, read or deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbKeyError {
    /// The server is not connected to a Hub, or to another one by now.
    NoHub,
    /// Not of the form the Hub issues.
    InvalidSecret,
    /// The Hub is read over plain `http` on another computer.
    NotLocal,
    /// The Hub does not take the key.
    Refused,
    /// The Hub has no DB Commands.
    Unsupported,
    /// The Hub did not answer.
    Unreachable,
    /// The Hub cannot tell now.
    Unavailable,
    /// The keyring refused, or what it holds cannot be read.
    KeyStore,
}

impl DbKeyError {
    /// The code the screen maps to its sentence.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoHub => "no_hub",
            Self::InvalidSecret => "invalid_secret",
            Self::NotLocal => "db_hub_not_local",
            Self::Refused => "db_key_refused",
            Self::Unsupported => "db_unsupported",
            Self::Unreachable => "hub_unreachable",
            Self::Unavailable => "db_unavailable",
            Self::KeyStore => "key_store",
        }
    }
}

/// The entry of the keyring.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DbKey {
    pub endpoint: String,
    pub hub_id: String,
    secret: String,
}

impl std::fmt::Debug for DbKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DbKey")
            .field("endpoint", &self.endpoint)
            .field("hub_id", &self.hub_id)
            .finish_non_exhaustive()
    }
}

impl DbKey {
    pub fn new(endpoint: &str, hub_id: &str, secret: &str) -> Self {
        Self {
            endpoint: endpoint.to_owned(),
            hub_id: hub_id.to_owned(),
            secret: secret.trim().to_owned(),
        }
    }

    fn client(&self) -> Result<DbClient, DbKeyError> {
        let secret = DbApiKey::new(self.secret.clone()).map_err(|_| DbKeyError::InvalidSecret)?;
        let endpoint = Endpoint::new(&self.endpoint).map_err(|_| DbKeyError::NotLocal)?;
        DbClient::new(endpoint, secret).map_err(|_| DbKeyError::NotLocal)
    }

    /// Asks the Hub whether it takes the key: the names of the DB Commands
    /// the key may read, which may be none. Nothing is recorded.
    pub async fn check(&self) -> Result<Vec<String>, DbKeyError> {
        let commands = self.client()?.list_commands().await;
        let commands = commands.map_err(|error| match error.kind() {
            ErrorKind::Unauthorized | ErrorKind::DbCommandForbidden => DbKeyError::Refused,
            ErrorKind::DbCommandsUnsupported => DbKeyError::Unsupported,
            ErrorKind::Transport => DbKeyError::Unreachable,
            _ => DbKeyError::Unavailable,
        })?;
        Ok(commands.into_iter().map(|command| command.name).collect())
    }

    /// Replaces the one registered before.
    pub fn save(&self, store: &dyn WriteKeyStore) -> Result<(), DbKeyError> {
        let entry = serde_json::to_string(self).map_err(|_| DbKeyError::KeyStore)?;
        store.set(ENTRY, &entry).map_err(|_| DbKeyError::KeyStore)
    }

    pub fn load(store: &dyn WriteKeyStore) -> Result<Option<Self>, DbKeyError> {
        let entry = store.get(ENTRY).map_err(|_| DbKeyError::KeyStore)?;
        entry
            .map(|entry| serde_json::from_str(&entry).map_err(|_| DbKeyError::KeyStore))
            .transpose()
    }

    /// What the server records with, while it reads the Hub at `endpoint`:
    /// `None` when the key was registered for another one.
    pub fn recorder(&self, endpoint: &str) -> Result<Option<HubBatchRecorder>, DbKeyError> {
        if self.endpoint != endpoint {
            return Ok(None);
        }
        let client = self.client()?;
        Ok(Some(HubBatchRecorder::new(self.hub_id.clone(), client)))
    }
}

/// Deleting a missing one is not an error.
pub fn delete(store: &dyn WriteKeyStore) -> Result<(), DbKeyError> {
    store.delete(ENTRY).map_err(|_| DbKeyError::KeyStore)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operation_key::KeyError;
    use scada_server::BatchRecorder;
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Memory(Mutex<BTreeMap<String, String>>);

    impl WriteKeyStore for Memory {
        fn get(&self, id: &str) -> Result<Option<String>, KeyError> {
            Ok(self.0.lock().unwrap().get(id).cloned())
        }
        fn set(&self, id: &str, secret: &str) -> Result<(), KeyError> {
            self.0.lock().unwrap().insert(id.into(), secret.into());
            Ok(())
        }
        fn delete(&self, id: &str) -> Result<(), KeyError> {
            self.0.lock().unwrap().remove(id);
            Ok(())
        }
    }

    const HUB: &str = "http://127.0.0.1:8722";

    fn secret(of: &str) -> String {
        format!("bdb_{}", of.repeat(32))
    }

    #[test]
    fn the_key_is_kept_with_its_hub_and_never_shown() {
        let store = Memory::default();
        assert_eq!(DbKey::load(&store), Ok(None));
        let first = DbKey::new(HUB, "hub-1", &secret("5e"));
        first.save(&store).unwrap();
        assert!(!format!("{first:?}").contains("5e5e"));
        let loaded = DbKey::load(&store).unwrap().unwrap();
        assert!(loaded == first);
        let recorder = loaded.recorder(HUB).unwrap().unwrap();
        assert_eq!(recorder.hub_id(), "hub-1");
        assert!(loaded.recorder("http://127.0.0.1:9").unwrap().is_none());

        DbKey::new(HUB, "hub-2", &secret("6f"))
            .save(&store)
            .unwrap();
        assert_eq!(DbKey::load(&store).unwrap().unwrap().hub_id, "hub-2");
        assert_eq!(store.0.lock().unwrap().len(), 1);
        delete(&store).unwrap();
        delete(&store).unwrap();
        assert_eq!(DbKey::load(&store), Ok(None));

        store.set(ENTRY, "{").unwrap();
        assert_eq!(DbKey::load(&store), Err(DbKeyError::KeyStore));
    }

    #[tokio::test]
    async fn what_cannot_be_used_is_refused_without_asking_the_hub() {
        let check = |endpoint: &'static str, secret: String| async move {
            DbKey::new(endpoint, "hub-1", &secret).check().await
        };
        for wrong in ["", "bh_abc"] {
            let refused = check(HUB, wrong.into()).await;
            assert_eq!(refused, Err(DbKeyError::InvalidSecret));
        }
        let far = check("http://192.0.2.1:8722", secret("5e")).await;
        assert_eq!(far, Err(DbKeyError::NotLocal));
    }
}
