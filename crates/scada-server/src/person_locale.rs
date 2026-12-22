//! The display language each person chose (project-localization §4, #607 L4b).
//!
//! Bound to the verified issuer and subject, never to a user name: another
//! account that reuses a name must not read the earlier one's choice. It
//! changes the display only and grants nothing.
use crate::{profile::write_atomically, ErrorCode, ServerError, ServiceId};
use serde::{Deserialize, Serialize};
use std::{fs, io::ErrorKind, path::Path};

const FILE: &str = "person-locales.json";
/// Far above the people of one plant; keeps the file bounded.
const MAX_PEOPLE: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DisplayLocale {
    Ja,
    En,
}

impl DisplayLocale {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ja => "ja",
            Self::En => "en",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::Ja, Self::En]
            .into_iter()
            .find(|l| l.as_str() == value)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Entry {
    issuer: String,
    sub: String,
    locale: DisplayLocale,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Stored {
    version: u32,
    service_id: ServiceId,
    people: Vec<Entry>,
}

fn load(dir: &Path, service_id: ServiceId) -> Result<Stored, ServerError> {
    let data = match fs::read(dir.join(FILE)) {
        Ok(data) => data,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Ok(Stored {
                version: 1,
                service_id,
                people: Vec::new(),
            })
        }
        Err(e) => return Err(ServerError::storage("cannot read personal languages", e)),
    };
    serde_json::from_slice::<Stored>(&data)
        .ok()
        .filter(|s| s.version == 1 && s.service_id == service_id)
        .ok_or_else(|| ServerError::new(ErrorCode::SettingCorrupt, "invalid personal languages"))
}

pub(crate) fn get(
    dir: &Path,
    service: ServiceId,
    issuer: &str,
    sub: &str,
) -> Result<Option<DisplayLocale>, ServerError> {
    Ok(load(dir, service)?
        .people
        .iter()
        .find(|p| p.issuer == issuer && p.sub == sub)
        .map(|p| p.locale))
}

/// `None` removes the person's choice: the terminal's default applies again.
pub(crate) fn set(
    dir: &Path,
    service: ServiceId,
    issuer: &str,
    sub: &str,
    locale: Option<DisplayLocale>,
) -> Result<(), ServerError> {
    let mut stored = load(dir, service)?;
    stored.people.retain(|p| p.issuer != issuer || p.sub != sub);
    if let Some(locale) = locale {
        if stored.people.len() >= MAX_PEOPLE {
            return Err(ServerError::new(
                ErrorCode::InvalidRequest,
                "too many personal languages",
            ));
        }
        stored.people.push(Entry {
            issuer: issuer.to_owned(),
            sub: sub.to_owned(),
            locale,
        });
    }
    let data = serde_json::to_vec(&stored)
        .map_err(|e| ServerError::storage("cannot encode personal languages", e))?;
    write_atomically(dir, "person-locales.json.tmp", &dir.join(FILE), &data)
        .map_err(|e| ServerError::storage("cannot save personal languages", e))
}

/// Holds the next save of one profile between the caller's session check and
/// the write, for the tests of a login that changes there.
#[cfg(test)]
pub(crate) mod held {
    use std::{
        path::{Path, PathBuf},
        sync::{mpsc, Mutex},
    };
    use tokio::sync::oneshot;

    type Held = (PathBuf, oneshot::Sender<()>, mpsc::Receiver<()>);
    static HELD: Mutex<Option<Held>> = Mutex::new(None);

    /// Told once the save is held; let go by the sender.
    pub(crate) fn next(dir: &Path) -> (oneshot::Receiver<()>, mpsc::Sender<()>) {
        let (reached, told) = oneshot::channel();
        let (go, wait) = mpsc::channel();
        *HELD.lock().unwrap() = Some((dir.to_owned(), reached, wait));
        (told, go)
    }

    pub(crate) fn pass(dir: &Path) {
        let held = HELD.lock().unwrap().take_if(|(of, ..)| of == dir);
        if let Some((_, reached, wait)) = held {
            let _ = reached.send(());
            // Hands this worker's other tasks (the timers and sockets among
            // them) to another thread.
            let _ = tokio::task::block_in_place(|| wait.recv());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use DisplayLocale::{En, Ja};

    #[test]
    fn each_person_of_each_issuer_has_an_own_choice() {
        let id = ServiceId::generate();
        let dir = std::env::temp_dir().join(format!("scada-person-locale-{id}"));
        fs::create_dir(&dir).unwrap();
        assert_eq!(get(&dir, id, "a", "1").unwrap(), None);
        set(&dir, id, "a", "1", Some(En)).unwrap();
        set(&dir, id, "b", "1", Some(Ja)).unwrap();
        assert_eq!(get(&dir, id, "a", "1").unwrap(), Some(En));
        assert_eq!(get(&dir, id, "b", "1").unwrap(), Some(Ja));
        assert_eq!(get(&dir, id, "a", "2").unwrap(), None);
        set(&dir, id, "a", "1", Some(Ja)).unwrap();
        assert_eq!(load(&dir, id).unwrap().people.len(), 2);
        set(&dir, id, "a", "1", None).unwrap();
        assert_eq!(get(&dir, id, "a", "1").unwrap(), None);
        assert_eq!(get(&dir, id, "b", "1").unwrap(), Some(Ja));

        // Another server's file and a broken one are neither used nor replaced.
        let other = ServiceId::generate();
        assert!(get(&dir, other, "b", "1").is_err());
        assert!(set(&dir, other, "b", "1", Some(En)).is_err());
        fs::write(dir.join(FILE), b"{}").unwrap();
        assert!(set(&dir, id, "b", "1", Some(En)).is_err());
        assert_eq!(fs::read(dir.join(FILE)).unwrap(), b"{}");
        fs::remove_file(dir.join(FILE)).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn a_full_file_still_changes_and_removes_known_people() {
        let id = ServiceId::generate();
        let dir = std::env::temp_dir().join(format!("scada-person-locale-{id}"));
        fs::create_dir(&dir).unwrap();
        let people = (0..MAX_PEOPLE)
            .map(|n| Entry {
                issuer: "a".into(),
                sub: n.to_string(),
                locale: Ja,
            })
            .collect();
        let stored = Stored {
            version: 1,
            service_id: id,
            people,
        };
        fs::write(dir.join(FILE), serde_json::to_vec(&stored).unwrap()).unwrap();
        assert!(set(&dir, id, "a", "new", Some(En)).is_err());
        set(&dir, id, "a", "7", Some(En)).unwrap();
        assert_eq!(get(&dir, id, "a", "7").unwrap(), Some(En));
        set(&dir, id, "a", "7", None).unwrap();
        set(&dir, id, "a", "new", Some(En)).unwrap();
        fs::remove_file(dir.join(FILE)).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
