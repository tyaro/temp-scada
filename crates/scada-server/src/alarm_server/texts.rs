//! The applied translations of the alarm texts (#607 L5b, design
//! `docs/design/runtime/alarm-translation.md` §3, §4).
//!
//! - One set at most, in `alarm-translations.json` of the profile, bound to
//!   the Hub and the applied definitions (Project, revision, hash) it was
//!   made for. It is used only while both are still the ones shown;
//!   otherwise the alarms show their original texts.
//! - The alarm server is never told the translations. Applying them needs
//!   `alarm.define` all the same, so the alarm server is asked for the
//!   person's permission and the applied definitions first ([`check`]).
//! - [`commit`] does not wait for the network, so the terminal's host can
//!   call it holding its session: a logout before it stores nothing.
//! - The server reads the file at its start; after that the set in memory
//!   ([`Loaded`]) is the one in use: the terminals show it (the mirror's
//!   state names its id, [`AlarmTextsSet`] gives its texts) and the Editor
//!   compares with it. A file that is not that set any more changes nothing
//!   shown; the Editor is told ([`AlarmTranslations::stored`]) and the next
//!   apply writes it again, also of the same texts.
//! - A file that cannot be read is no reason to stop: the originals are
//!   shown, and the next apply replaces it (the Project can make it again).

use std::fs;
use std::io::{ErrorKind, Read};
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use scada_model::alarms::AlarmTexts;
use serde::{Deserialize, Serialize};

use super::apply::{relayed_hub, source_is_alarm_server};
use super::client::{AlarmServerClient, AlarmSessionToken};
use super::jcs::value_hash;
use super::mirror::AlarmTextsVersion;
use super::relay::{alarm_error, definitions, AlarmDefinitionsState};
use super::session::{identity, permission_denied, PERMISSION_DEFINE, SESSION_UPSTREAM_TIMEOUT};
use super::wire::AppliedDefinitions;
use crate::core::Shared;
use crate::error::{ErrorCode, ServerError};
use crate::ids::{AlarmConnectionId, AlarmTextsId, ServiceId};
use crate::person_locale::DisplayLocale;
use crate::profile::write_atomically;
use crate::relay::same_hub_id;

const FILE: &str = "alarm-translations.json";
const TMP_FILE: &str = "alarm-translations.json.tmp";
const VERSION: u32 = 1;
const MAX_FILE: u64 = 4 * 1024 * 1024;
/// The limits of the Project schema (`alarms.definitions`, `name`, `message`).
const MAX_ALARMS: usize = 1000;
const MAX_NAME: usize = 100;
const MAX_MESSAGE: usize = 200;

/// The basis of a set that cannot be read (an id is never this).
pub const UNREADABLE: &str = "unreadable";

/// An applied version of the alarm server's definitions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DefinitionsVersion {
    pub project_id: String,
    pub revision: u64,
    pub hash: String,
}

/// The saved Project the translations were taken from. A record only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TextsSource {
    pub project_revision: u64,
    pub file_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Applied {
    id: AlarmTextsId,
    hub_id: String,
    definitions: DefinitionsVersion,
    source: TextsSource,
    connection_id: AlarmConnectionId,
    texts_hash: String,
    texts: AlarmTexts,
    applied_at_ms: i64,
}

impl Applied {
    fn is_for(&self, hub_id: &str, definitions: &DefinitionsVersion) -> bool {
        same_hub_id(&self.hub_id, hub_id) && &self.definitions == definitions
    }
}

/// Whether a set for these definitions belongs to the alarms of a mirror:
/// the same Hub and applied definitions. The connection may be another one
/// (design §3.3).
fn fits(
    set: (&str, &DefinitionsVersion),
    hub_id: Option<&str>,
    applied: Option<&AppliedDefinitions>,
) -> bool {
    let (set_hub, definitions) = set;
    hub_id.is_some_and(|hub| same_hub_id(set_hub, hub))
        && applied.is_some_and(|applied| {
            definitions.project_id == applied.project_id
                && definitions.revision == applied.revision
                && definitions.hash == applied.hash
        })
}

/// The applied set as the terminals read it (`GET /api/v1/alarms/texts`):
/// nothing of the person, the source or the connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlarmTextsSet {
    pub id: AlarmTextsId,
    pub hub_id: String,
    pub definitions: DefinitionsVersion,
    pub texts: AlarmTexts,
}

impl AlarmTextsSet {
    /// Whether the alarms of a mirror show this set.
    pub fn is_for(&self, hub_id: Option<&str>, applied: Option<&AppliedDefinitions>) -> bool {
        fits((&self.hub_id, &self.definitions), hub_id, applied)
    }
}

impl From<&Applied> for AlarmTextsSet {
    fn from(applied: &Applied) -> Self {
        Self {
            id: applied.id,
            hub_id: applied.hub_id.clone(),
            definitions: applied.definitions.clone(),
            texts: applied.texts.clone(),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Stored {
    version: u32,
    service_id: ServiceId,
    applied: Applied,
}

/// The set in use, or as the file has it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum Loaded {
    #[default]
    None,
    Unreadable,
    Applied(Arc<Applied>),
}

impl Loaded {
    fn basis(&self) -> Option<String> {
        match self {
            Self::None => None,
            Self::Unreadable => Some(UNREADABLE.to_owned()),
            Self::Applied(applied) => Some(applied.id.to_string()),
        }
    }

    /// A set that names `alarm` "Hot" in English.
    #[cfg(test)]
    pub(crate) fn for_test(
        hub: &str,
        project: &str,
        revision: u64,
        hash: &str,
        alarm: &str,
    ) -> Self {
        let texts: AlarmTexts =
            serde_json::from_value(serde_json::json!({ alarm: { "en": { "name": "Hot" } } }))
                .unwrap();
        Self::Applied(Arc::new(Applied {
            id: AlarmTextsId::generate(),
            hub_id: hub.into(),
            definitions: DefinitionsVersion {
                project_id: project.into(),
                revision,
                hash: hash.into(),
            },
            source: TextsSource {
                project_revision: 1,
                file_hash: "f".into(),
            },
            connection_id: AlarmConnectionId::generate(),
            texts_hash: texts_hash(&texts),
            texts,
            applied_at_ms: 1,
        }))
    }

    fn applied(&self) -> Option<&Applied> {
        match self {
            Self::Applied(applied) => Some(applied),
            Self::None | Self::Unreadable => None,
        }
    }

    /// What the mirror's state names.
    pub(crate) fn version(&self) -> Option<AlarmTextsVersion> {
        self.applied().map(|a| AlarmTextsVersion { id: a.id })
    }

    /// What the terminals read.
    pub(crate) fn set(&self) -> Option<AlarmTextsSet> {
        self.applied().map(AlarmTextsSet::from)
    }

    /// The texts the alarms of a mirror show, as a browser's sample adds them.
    pub(crate) fn texts_for(
        &self,
        hub_id: Option<&str>,
        applied: Option<&AppliedDefinitions>,
    ) -> Option<&AlarmTexts> {
        self.applied()
            .filter(|a| fits((&a.hub_id, &a.definitions), hub_id, applied))
            .map(|a| &a.texts)
    }

    /// The hash of what is shown for these definitions: of no text when the
    /// set is another version's. `None` when that is not known.
    fn shown_hash(&self, hub_id: &str, definitions: &DefinitionsVersion) -> Option<String> {
        match self {
            Self::Unreadable => None,
            Self::Applied(applied) if applied.is_for(hub_id, definitions) => {
                Some(applied.texts_hash.clone())
            }
            Self::None | Self::Applied(_) => Some(texts_hash(&AlarmTexts::new())),
        }
    }
}

/// The hash the translations are compared by, made like the definitions'.
pub(crate) fn texts_hash(texts: &AlarmTexts) -> String {
    let value = serde_json::to_value(texts).expect("texts are strings");
    value_hash(&value).expect("texts have no number")
}

pub(crate) fn load(dir: &Path, service_id: ServiceId) -> Loaded {
    let file = match fs::File::open(dir.join(FILE)) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Loaded::None,
        Err(_) => return Loaded::Unreadable,
    };
    let mut data = Vec::new();
    if file.take(MAX_FILE + 1).read_to_end(&mut data).is_err() || data.len() as u64 > MAX_FILE {
        return Loaded::Unreadable;
    }
    serde_json::from_slice::<Stored>(&data)
        .ok()
        .filter(|s| s.version == VERSION && s.service_id == service_id)
        .filter(|s| validate(&s.applied.texts, &s.applied.texts_hash).is_ok())
        .map_or(Loaded::Unreadable, |s| Loaded::Applied(Arc::new(s.applied)))
}

fn save(dir: &Path, service_id: ServiceId, applied: &Applied) -> Result<(), ServerError> {
    let stored = Stored {
        version: VERSION,
        service_id,
        applied: applied.clone(),
    };
    let data = serde_json::to_vec(&stored)
        .map_err(|e| ServerError::storage("cannot encode the alarm translations", e))?;
    if data.len() as u64 > MAX_FILE {
        return Err(invalid("the alarm translations are too large"));
    }
    write_atomically(dir, TMP_FILE, &dir.join(FILE), &data)
        .map_err(|e| ServerError::storage("cannot save the alarm translations", e))
}

fn invalid(message: &str) -> ServerError {
    ServerError::new(ErrorCode::InvalidRequest, message)
}

fn validate(texts: &AlarmTexts, hash: &str) -> Result<(), ServerError> {
    let fits = |text: &Option<String>, max| {
        text.as_ref()
            .is_none_or(|t| !t.trim().is_empty() && t.chars().count() <= max)
    };
    let well_formed = texts.len() <= MAX_ALARMS
        && texts.values().all(|locales| {
            !locales.is_empty()
                && locales.iter().all(|(locale, text)| {
                    DisplayLocale::parse(locale).is_some()
                        && (text.name.is_some() || text.message.is_some())
                        && fits(&text.name, MAX_NAME)
                        && fits(&text.message, MAX_MESSAGE)
                })
        });
    if !well_formed {
        return Err(invalid("the alarm translations are not well formed"));
    }
    if texts_hash(texts) != hash {
        return Err(invalid("the alarm translations are not the ones hashed"));
    }
    Ok(())
}

/// The applied set as the Editor compares it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlarmTranslations {
    /// What an apply gives back: the id, [`UNREADABLE`], or none applied.
    pub basis: Option<String>,
    pub current: Option<AlarmTranslationsCurrent>,
    /// The file still has the set in use. `false`: it was lost or replaced
    /// while the server runs, and a restart would show something else; an
    /// apply writes it again.
    pub stored: bool,
}

/// What the applied set is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlarmTranslationsCurrent {
    pub hub_id: String,
    pub definitions: DefinitionsVersion,
    pub texts_hash: String,
    /// The alarms with a translation.
    pub count: usize,
}

impl AlarmTranslationsCurrent {
    /// Whether the alarms of these definitions show this set.
    pub fn is_for(&self, hub_id: &str, definitions: &DefinitionsVersion) -> bool {
        same_hub_id(&self.hub_id, hub_id) && &self.definitions == definitions
    }
}

pub(crate) fn current(shared: &Shared) -> Result<AlarmTranslations, ServerError> {
    shared.with_alarm_setting_held(|dir, service| {
        let used = shared.alarm_texts_in_use();
        Ok(AlarmTranslations {
            basis: used.basis(),
            current: used.applied().map(|applied| AlarmTranslationsCurrent {
                count: applied.texts.len(),
                hub_id: applied.hub_id.clone(),
                definitions: applied.definitions.clone(),
                texts_hash: applied.texts_hash.clone(),
            }),
            stored: load(dir, service) == used,
        })
    })
}

/// The translations to apply and everything the screen confirmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlarmTranslationsApply {
    pub connection_id: AlarmConnectionId,
    pub hub_id: String,
    /// The applied definitions the translations are for.
    pub definitions: DefinitionsVersion,
    pub source: TextsSource,
    pub texts: AlarmTexts,
    pub texts_hash: String,
    /// [`AlarmTranslations::basis`] as the screen read it.
    pub basis: Option<String>,
}

/// An apply the alarm server's answers allowed. Only [`check`] makes one.
#[derive(Debug)]
pub struct AlarmTranslationsChecked(AlarmTranslationsApply);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlarmTranslationsApplied {
    /// The same texts were already shown and stored: nothing was written.
    pub unchanged: bool,
}

/// The setting is still the one the screen confirmed.
fn check_setting(
    shared: &Shared,
    request: &AlarmTranslationsApply,
) -> Result<super::mirror::AlarmConnection, ServerError> {
    let connection = shared.alarm_connection_of(request.connection_id)?;
    source_is_alarm_server(shared)?;
    if !same_hub_id(&relayed_hub(shared)?, &request.hub_id) {
        return Err(ServerError::new(
            ErrorCode::HubMismatch,
            "the server relays another Hub than the screen confirmed; nothing was stored",
        ));
    }
    Ok(connection)
}

pub(crate) async fn check(
    shared: &Shared,
    request: AlarmTranslationsApply,
    token: &AlarmSessionToken,
) -> Result<AlarmTranslationsChecked, ServerError> {
    validate(&request.texts, &request.texts_hash)?;
    let connection = check_setting(shared, &request)?;
    let client = AlarmServerClient::new(connection.target)
        .map_err(alarm_error)?
        .with_timeout(SESSION_UPSTREAM_TIMEOUT);
    // No request of this apply reaches the alarm server's own check of the
    // permission, so it is asked for here: the login's answer may be old.
    let permissions = identity(&client, token).await?;
    if !permissions.iter().any(|p| p == PERMISSION_DEFINE) {
        return Err(permission_denied());
    }
    let read = definitions(shared).await?;
    // Read under another setting or Hub: that is what changed.
    check_setting(shared, &request)?;
    let applied = matches!(&read.state, AlarmDefinitionsState::Applied(v)
        if v.project_id == request.definitions.project_id
            && v.revision == request.definitions.revision
            && v.hash == request.definitions.hash);
    if read.connection_id != request.connection_id
        || !same_hub_id(&read.hub_id, &request.hub_id)
        || !applied
    {
        return Err(ServerError::new(
            ErrorCode::AlarmDefinitionsChanged,
            "other alarm definitions are applied than the translations are for; nothing was stored",
        ));
    }
    Ok(AlarmTranslationsChecked(request))
}

pub(crate) fn commit(
    shared: &Shared,
    AlarmTranslationsChecked(request): AlarmTranslationsChecked,
    still_allowed: impl FnOnce() -> Result<(), ServerError>,
) -> Result<AlarmTranslationsApplied, ServerError> {
    shared.with_alarm_setting_held(|dir, service| {
        check_setting(shared, &request)?;
        let used = shared.alarm_texts_in_use();
        if used.basis() != request.basis {
            return Err(ServerError::new(
                ErrorCode::AlarmTranslationsChanged,
                "other alarm translations were applied since the screen read them; nothing was stored",
            ));
        }
        let unchanged = used.shown_hash(&request.hub_id, &request.definitions).as_deref()
            == Some(&request.texts_hash)
            && load(dir, service) == used;
        // Last: the wait for the lock and the read above took time.
        still_allowed()?;
        if !unchanged {
            let applied = Applied {
                id: AlarmTextsId::generate(),
                hub_id: request.hub_id,
                definitions: request.definitions,
                source: request.source,
                connection_id: request.connection_id,
                texts_hash: request.texts_hash,
                texts: request.texts,
                applied_at_ms: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis() as i64),
            };
            save(dir, service, &applied)?;
            // Told while the setting is held, so two applies are told in
            // the order they were stored.
            shared.set_alarm_texts(Loaded::Applied(Arc::new(applied)));
        }
        Ok(AlarmTranslationsApplied { unchanged })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn texts(name: &str) -> AlarmTexts {
        serde_json::from_value(json!({ "a1": { "en": { "name": name } } })).unwrap()
    }

    fn applied(name: &str) -> Applied {
        Applied {
            id: AlarmTextsId::generate(),
            hub_id: "hub-1".into(),
            definitions: DefinitionsVersion {
                project_id: "p1".into(),
                revision: 2,
                hash: "h".into(),
            },
            source: TextsSource {
                project_revision: 5,
                file_hash: "f".into(),
            },
            connection_id: AlarmConnectionId::generate(),
            texts_hash: texts_hash(&texts(name)),
            texts: texts(name),
            applied_at_ms: 1,
        }
    }

    struct Dir(std::path::PathBuf);
    impl Dir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("scada-texts-{}", ServiceId::generate()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_file_that_cannot_be_used_is_unreadable_and_replaced_by_the_next_save() {
        let dir = Dir::new();
        let id = ServiceId::generate();
        assert_eq!(load(&dir.0, id).basis(), None);
        let first = applied("Furnace");
        save(&dir.0, id, &first).unwrap();
        assert_eq!(load(&dir.0, id).basis(), Some(first.id.to_string()));
        let good = fs::read_to_string(dir.0.join(FILE)).unwrap();
        let unreadable = Some(UNREADABLE.to_owned());
        // Another server's file.
        assert_eq!(load(&dir.0, ServiceId::generate()).basis(), unreadable);
        for bad in [
            "{".to_owned(),
            good.replace("\"version\":1", "\"version\":2"),
            // The texts are not the ones hashed.
            good.replace("Furnace", "Boiler"),
            " ".repeat(MAX_FILE as usize + 1),
        ] {
            fs::write(dir.0.join(FILE), bad).unwrap();
            assert_eq!(load(&dir.0, id).basis(), unreadable);
        }
        let next = applied("Boiler");
        save(&dir.0, id, &next).unwrap();
        assert_eq!(load(&dir.0, id).basis(), Some(next.id.to_string()));
    }

    #[test]
    fn a_failed_write_keeps_the_set_before() {
        let dir = Dir::new();
        let id = ServiceId::generate();
        let first = applied("Furnace");
        save(&dir.0, id, &first).unwrap();
        // The temporary file cannot be opened: a directory has its name.
        fs::create_dir(dir.0.join(TMP_FILE)).unwrap();
        let error = save(&dir.0, id, &applied("Boiler")).unwrap_err();
        assert_eq!(error.code, ErrorCode::StorageFailed);
        assert_eq!(load(&dir.0, id).basis(), Some(first.id.to_string()));
    }

    #[test]
    fn a_set_is_shown_only_for_its_hub_and_definitions() {
        let set = applied("Furnace");
        let (hub, version, hash) = (
            set.hub_id.clone(),
            set.definitions.clone(),
            set.texts_hash.clone(),
        );
        // The connection it was applied under is not part of it.
        let loaded = Loaded::Applied(Arc::new(set));
        let none = texts_hash(&AlarmTexts::new());
        assert_eq!(loaded.shown_hash("HUB-1", &version), Some(hash));
        assert_eq!(loaded.shown_hash("hub-2", &version), Some(none.clone()));
        let changed: [fn(&mut DefinitionsVersion); 3] = [
            |v| v.project_id = "p2".into(),
            |v| v.revision = 3,
            |v| v.hash = "x".into(),
        ];
        for change in changed {
            let mut other = version.clone();
            change(&mut other);
            assert_eq!(loaded.shown_hash(&hub, &other), Some(none.clone()));
        }
        assert_eq!(Loaded::Unreadable.shown_hash(&hub, &version), None);
    }

    #[test]
    fn a_mirror_shows_the_set_only_with_its_hub_and_definitions() {
        let set = AlarmTextsSet::from(&applied("Furnace"));
        let applied: AppliedDefinitions = serde_json::from_value(json!({
            "project_id": "p1", "revision": 2, "hash": "h", "applied_at_ms": 9
        }))
        .unwrap();
        assert!(set.is_for(Some("HUB-1"), Some(&applied)));
        assert!(!set.is_for(Some("hub-2"), Some(&applied)));
        assert!(!set.is_for(None, Some(&applied)));
        assert!(!set.is_for(Some("hub-1"), None));
        let changed: [fn(&mut AppliedDefinitions); 3] = [
            |a| a.project_id = "p2".into(),
            |a| a.revision = 3,
            |a| a.hash = "x".into(),
        ];
        for change in changed {
            let mut other = applied.clone();
            change(&mut other);
            assert!(!set.is_for(Some("hub-1"), Some(&other)));
        }
    }

    #[test]
    fn texts_out_of_the_projects_limits_are_refused() {
        let check = |value| {
            let texts: AlarmTexts = serde_json::from_value(value).unwrap();
            validate(&texts, &texts_hash(&texts)).is_ok()
        };
        assert!(check(json!({})));
        assert!(check(
            json!({ "a": { "en": { "name": "あ".repeat(100) } } })
        ));
        assert!(!check(
            json!({ "a": { "en": { "name": "あ".repeat(101) } } })
        ));
        assert!(!check(
            json!({ "a": { "en": { "message": "a".repeat(201) } } })
        ));
        assert!(!check(json!({ "a": { "fr": { "name": "Four" } } })));
        assert!(!check(json!({ "a": { "en": { "name": " " } } })));
        assert!(!check(json!({ "a": { "en": {} } })));
        assert!(!check(json!({ "a": {} })));
        let many: AlarmTexts = (0..=MAX_ALARMS)
            .map(|i| (i.to_string(), texts("x")["a1"].clone()))
            .collect();
        assert!(validate(&many, &texts_hash(&many)).is_err());
    }
}
