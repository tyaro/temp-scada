use std::time::{Duration, Instant};

use scada_server::{
    AlarmAppliedVersion, AlarmApplyPrecondition, AlarmConnectionId, AlarmDefinitions,
    AlarmDefinitionsState, AlarmLogin, AlarmSessionToken, ErrorCode,
};
use serde_json::{json, Value};

use super::*;
use crate::server_alarm_session::SessionHolder;

const MINIMAL: &str = include_str!("../../../../examples/minimal.project.json");
const CASES: &str = include_str!("../../../../examples/alarm-definition-cases.json");

/// The upstream sample (`definitions.rs` of the alarm server) and its hash.
const UPSTREAM_SAMPLE_HASH: &str =
    "a49738f4fe953633a60d2ecf783e51a32b582c9897398070a71e9e2ae9affef7";

fn id(n: u128) -> AlarmConnectionId {
    serde_json::from_value(json!(uuid_of(n))).unwrap()
}

fn uuid_of(n: u128) -> String {
    format!("00000000-0000-0000-0000-{n:012x}")
}

/// The minimal Project with a threshold, a bit and another bit definition
/// (rows 0, 1, 2).
fn project() -> Value {
    let mut project: Value = serde_json::from_str(MINIMAL).unwrap();
    let cases: Value = serde_json::from_str(CASES).unwrap();
    let mut alarms = cases[0]["alarms"].clone();
    let mut second = alarms["definitions"][1].clone();
    second["id"] = json!("0199f6a1-0000-7000-8000-000000000003");
    second["name"] = json!("P-202");
    alarms["definitions"].as_array_mut().unwrap().push(second);
    project["alarms"] = alarms;
    project
}

fn project_id(project: &Value) -> String {
    project["manifest"]["projectId"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn only_bit_definitions_are_sent_in_order_as_saved_with_their_rows() {
    let project = project();
    let picked = pick(&project, "f".into());
    let sending = picked.sending.expect("a list");
    let all = project["alarms"]["definitions"].as_array().unwrap();
    assert_eq!(sending.project_id, project_id(&project));
    assert_eq!(sending.definitions, [all[1].clone(), all[2].clone()]);
    assert_eq!(sending.indexes, [1, 2]);
    assert_eq!(picked.excluded.len(), 1);
    assert_eq!(picked.excluded[0].index, 0);
    assert_eq!(
        picked.excluded[0].id,
        all[0]["id"].as_str().map(str::to_owned)
    );
    assert_eq!(
        picked.excluded[0].name,
        all[0]["name"].as_str().map(str::to_owned)
    );
    assert_eq!(
        sending.hash,
        scada_server::alarm_definitions_hash(&sending.definitions).unwrap(),
        "the hash of the sent list, not of every definition"
    );
}

#[test]
fn the_hash_is_the_upstream_sample_value() {
    // The upstream sample is not a valid Project of its own (its id `a1`),
    // so the contract is checked on the list maker the host uses.
    let definitions = json!([
        { "id": "a1", "name": "炉", "enabled": true, "onDelayMs": 1000, "severity": "high",
          "source": { "kind": "bit", "tag": "T1", "activeWhen": true } },
        { "id": "t1", "source": { "kind": "threshold", "tag": "T2" } }
    ]);
    let list = scada_server::alarm_sending_list(&definitions).unwrap();
    assert_eq!(list.hash, UPSTREAM_SAMPLE_HASH);
    assert_eq!(list.indexes, [0]);
}

#[test]
fn no_bit_definition_refuses_the_apply() {
    let mut project = project();
    let threshold = project["alarms"]["definitions"][0].clone();
    project["alarms"]["definitions"] = json!([threshold]);
    let picked = pick(&project, "f".into());
    assert_eq!(picked.sending, Err(ApplyRefusal::NoDefinitions));
    assert_eq!(picked.excluded.len(), 1, "the left-out list is still told");

    let mut project = project.clone();
    project.as_object_mut().unwrap().remove("alarms");
    assert_eq!(
        pick(&project, "f".into()).sending,
        Err(ApplyRefusal::NoDefinitions)
    );
    assert_eq!(
        pick(&json!({ "not": "a project" }), "f".into()).sending,
        Err(ApplyRefusal::InvalidProject)
    );
}

fn sending() -> Sending {
    pick(&project(), "f".into()).sending.unwrap()
}

fn basis(sending: &Sending, revision: u64, hash: &str) -> AppliedBasis {
    AppliedBasis {
        etag: "\"h-3-ab\"".into(),
        project_id: sending.project_id.clone(),
        revision,
        hash: hash.into(),
    }
}

#[test]
fn the_revision_follows_the_applied_version() {
    let sending = sending();
    assert_eq!(
        plan_put(&sending, None),
        PutPlan::Send {
            revision: 1,
            precondition: AlarmApplyPrecondition::NoneApplied
        },
        "nothing applied: 1 with If-None-Match: *"
    );
    assert_eq!(
        plan_put(&sending, Some(&basis(&sending, 4, "other"))),
        PutPlan::Send {
            revision: 5,
            precondition: AlarmApplyPrecondition::IfMatch {
                etag: "\"h-3-ab\"".into()
            }
        },
        "the same Project changed: revision + 1, If-Match the ETag shown"
    );
    assert_eq!(
        plan_put(&sending, Some(&basis(&sending, 4, &sending.hash))),
        PutPlan::AlreadyApplied,
        "the same Project and hash: not sent"
    );
    let mut other = basis(&sending, 7, &sending.hash);
    other.project_id = "another".into();
    assert_eq!(
        plan_put(&sending, Some(&other)),
        PutPlan::Refused(ApplyRefusal::OtherProject)
    );
    let takeover = plan_takeover(&sending, Some(&other), id(1), "hub-1").unwrap();
    assert_eq!(
        (
            takeover.revision,
            takeover.from_project_id.as_str(),
            takeover.if_match.as_str()
        ),
        (1, "another", "\"h-3-ab\""),
        "another Project: the takeover from it, with 1"
    );
    assert_eq!(
        plan_takeover(&sending, Some(&basis(&sending, 4, "x")), id(1), "hub-1"),
        Err(ApplyRefusal::NotOtherProject)
    );
    assert_eq!(
        plan_takeover(&sending, None, id(1), "hub-1"),
        Err(ApplyRefusal::NotOtherProject)
    );
}

fn applied(project_id: &str, revision: u64, hash: &str) -> AlarmDefinitions {
    AlarmDefinitions {
        connection_id: id(1),
        hub_id: "hub-1".into(),
        state: AlarmDefinitionsState::Applied(AlarmAppliedVersion {
            project_id: project_id.into(),
            revision,
            hash: hash.into(),
            etag: "\"h-3-ab\"".into(),
            applied_at_ms: 1,
            applied_by: Some("op".into()),
            apply_generation: 3,
            definitions: Vec::new(),
        }),
    }
}

#[test]
fn the_status_compares_the_saved_list_with_the_applied_one() {
    let sending = sending();
    let pid = sending.project_id.clone();
    let status = |definitions| {
        status_of(
            definitions,
            Picked {
                sending: Ok(sending.clone()),
                excluded: Vec::new(),
            },
            no_translations(),
        )
    };
    let same = status(applied(&pid, 2, &sending.hash));
    assert_eq!(same.comparison, Some(Comparison::Same));
    assert_eq!(same.revision, None);
    let differs = status(applied(&pid, 2, "old"));
    assert_eq!(differs.comparison, Some(Comparison::Differs));
    assert_eq!(differs.revision, Some(3));
    let other = status(applied("another", 2, &sending.hash));
    assert_eq!(other.comparison, Some(Comparison::OtherProject));
    let mut none = applied(&pid, 1, "x");
    none.state = AlarmDefinitionsState::NotApplied;
    let none = status(none);
    assert_eq!(none.comparison, Some(Comparison::NotApplied));
    assert_eq!(none.revision, Some(1));
    let mut hub = applied(&pid, 1, "x");
    hub.state = AlarmDefinitionsState::UnknownHub;
    let hub = status(hub);
    assert_eq!(hub.comparison, Some(Comparison::UnknownHub));
    assert_eq!(hub.revision, None);

    let refused = status_of(
        applied(&pid, 1, "x"),
        Picked {
            sending: Err(ApplyRefusal::NoDefinitions),
            excluded: Vec::new(),
        },
        no_translations(),
    );
    assert_eq!(refused.refusal, Some(ApplyRefusal::NoDefinitions));
    assert_eq!(refused.comparison, None);
}

fn no_translations() -> AlarmTranslations {
    AlarmTranslations {
        basis: None,
        current: None,
        stored: true,
    }
}

/// [`sending`] with an English name of its first definition.
fn translated(name: &str) -> Sending {
    let mut project = project();
    project["manifest"]["schemaVersion"] = json!("0.38.0");
    project["manifest"]["minRuntimeVersion"] = json!("0.38.0");
    project["localization"] = json!({ "defaultLocale": "ja", "locales": ["ja", "en"] });
    project["alarms"]["definitions"][1]["nameTranslations"] = json!({ "en": name });
    pick(&project, "f".into()).sending.expect("a list")
}

#[test]
fn the_translations_are_compared_only_for_the_applied_definitions() {
    let plain = sending();
    let one = translated("One");
    assert_eq!(one.hash, plain.hash, "no change of the definitions");
    assert_ne!(one.texts_hash, plain.texts_hash);
    assert_eq!((one.texts.len(), one.source.file_hash.as_str()), (1, "f"));

    let pid = plain.project_id.clone();
    let get = applied(&pid, 2, &plain.hash);
    let shown = |of: &Sending, revision| AlarmTranslations {
        basis: Some("id".into()),
        current: Some(scada_server::AlarmTranslationsCurrent {
            hub_id: "HUB-1".into(),
            definitions: AlarmDefinitionsVersion {
                project_id: of.project_id.clone(),
                revision,
                hash: of.hash.clone(),
            },
            texts_hash: of.texts_hash.clone(),
            count: of.texts.len(),
        }),
        stored: true,
    };
    let of = |sending: &Sending, get: &AlarmDefinitions, applied| {
        let status = translations_status(sending, get, applied);
        (status.comparison, status.showing)
    };
    use TranslationsComparison::{Differs, NotStored, Same, Unreadable, WithDefinitions};
    assert_eq!(of(&plain, &get, no_translations()), (Same, false));
    assert_eq!(of(&one, &get, no_translations()), (Differs, false));
    assert_eq!(of(&one, &get, shown(&one, 2)), (Same, true));
    assert_eq!(
        of(&translated("Two"), &get, shown(&one, 2)),
        (Differs, true)
    );
    // Every translation taken out.
    assert_eq!(of(&plain, &get, shown(&one, 2)), (Differs, true));
    // Those of an earlier version are not shown.
    assert_eq!(of(&one, &get, shown(&one, 1)), (Differs, false));
    assert_eq!(of(&plain, &get, shown(&one, 1)), (Same, false));
    let unreadable = || AlarmTranslations {
        basis: Some(ALARM_TRANSLATIONS_UNREADABLE.into()),
        current: None,
        stored: true,
    };
    assert_eq!(of(&plain, &get, unreadable()), (Unreadable, false));
    // The file was lost while the server runs.
    let lost = |applied| AlarmTranslations {
        stored: false,
        ..applied
    };
    assert_eq!(of(&one, &get, lost(shown(&one, 2))), (NotStored, true));
    assert_eq!(of(&plain, &get, lost(shown(&one, 2))), (Differs, true));
    assert_eq!(
        of(&plain, &get, lost(no_translations())),
        (NotStored, false)
    );
    // The definitions first.
    for other in [applied(&pid, 2, "old"), applied("another", 2, &plain.hash)] {
        assert_eq!(of(&one, &other, unreadable()), (WithDefinitions, false));
    }
}

#[test]
fn a_saved_project_changed_since_the_confirmation_is_not_sent() {
    let now = translated("One");
    let picked = || Picked {
        sending: Ok(now.clone()),
        excluded: Vec::new(),
    };
    let (pid, hash, texts) = (&*now.project_id, &*now.hash, &*now.texts_hash);
    // Another Project with the same definitions (#549 Codex), other
    // definitions, other translations: no one of the three tells the rest.
    for (pid, hash, texts) in [
        ("another", hash, texts),
        (pid, "the-hash-shown", texts),
        (pid, hash, "the-texts-shown"),
    ] {
        assert_eq!(
            confirmed(picked(), pid, hash, texts),
            Err(ApplyRefusal::ProjectChanged)
        );
    }
    let sending = confirmed(picked(), pid, hash, texts).expect("confirmed");
    match request_of(&sending, id(1), "hub-1", None, false) {
        Ok(Request::Put(put)) => {
            assert_eq!((put.revision, put.connection_id), (1, id(1)));
            assert_eq!(put.definitions.len(), 2);
            assert!(put
                .definitions
                .iter()
                .all(|d| d.get("nameTranslations").is_none()));
        }
        _ => panic!("a PUT"),
    }
}

#[test]
fn an_unanswered_apply_counts_only_when_the_sent_version_is_read_back() {
    let read = applied("p1", 3, "h");
    assert!(is_sent(&read, id(1), "hub-1", "p1", 3, "h"));
    assert!(!is_sent(&read, id(1), "hub-1", "p1", 2, "h"));
    assert!(!is_sent(&read, id(1), "hub-1", "p1", 3, "other"));
    assert!(!is_sent(&read, id(1), "hub-1", "p2", 3, "h"));
    let mut none = read.clone();
    none.state = AlarmDefinitionsState::NotApplied;
    assert!(!is_sent(&none, id(1), "hub-1", "p1", 3, "h"));
    // Read from another connection than the request's (#549 Codex).
    assert!(!is_sent(&read, id(2), "hub-1", "p1", 3, "h"));
    // Read from another Hub under the same connection (#549 owner).
    assert!(!is_sent(&read, id(1), "hub-2", "p1", 3, "h"));
}

fn login(connection: AlarmConnectionId, can_define: bool) -> AlarmLogin {
    AlarmLogin {
        connection_id: connection,
        token: AlarmSessionToken::new("tok-apply").unwrap(),
        username: "op".into(),
        can_ack: true,
        can_define,
    }
}

#[test]
fn an_apply_needs_the_shown_session_with_alarm_define() {
    let now = Instant::now();
    let mut holder = SessionHolder::default();
    let ticket = holder.begin_login();
    holder.set(ticket, login(id(1), false), now).unwrap();
    let error = holder.for_define(id(1), ticket, now).unwrap_err();
    assert_eq!(error.code, ErrorCode::AlarmPermissionDenied);
    assert!(holder.view(now).is_some(), "the session stays");

    let ticket = holder.begin_login();
    holder.set(ticket, login(id(1), true), now).unwrap();
    assert!(holder.for_define(id(1), ticket, now).is_ok());
    // Another session than the screen showed: not sent, kept.
    let error = holder.for_define(id(1), ticket - 1, now).unwrap_err();
    assert_eq!(error.code, ErrorCode::AlarmSessionChanged);
    assert!(holder.view(now).is_some());
    // Another connection than the GET's: dropped.
    let error = holder.for_define(id(2), ticket, now).unwrap_err();
    assert_eq!(error.code, ErrorCode::AlarmConnectionChanged);
    assert!(holder.view(now).is_none());
    // No (or a lapsed) session.
    let error = holder
        .for_define(id(1), ticket, now + Duration::from_secs(1))
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::AlarmSessionExpired);
}

#[test]
fn the_session_is_asked_again_right_before_the_translations_are_stored() {
    let now = Instant::now();
    let token = AlarmSessionToken::new("tok-apply").unwrap();
    let mut holder = SessionHolder::default();
    let ticket = holder.begin_login();
    holder.set(ticket, login(id(1), true), now).unwrap();
    assert!(holder.still_defines(id(1), ticket, &token, now).is_ok());
    let code = |holder: &SessionHolder, now| {
        holder
            .still_defines(id(1), ticket, &token, now)
            .unwrap_err()
            .code
    };
    // Lapsed while the server was waited for; asking did not prolong it.
    let at = holder.lapses_at().unwrap();
    assert_eq!(code(&holder, at), ErrorCode::AlarmSessionExpired);
    assert_eq!(holder.lapses_at(), Some(at));
    // The same person logged in again, even with the same token.
    let again = holder.begin_login();
    holder.set(again, login(id(1), true), now).unwrap();
    assert_eq!(code(&holder, now), ErrorCode::AlarmSessionChanged);
    // Logged out.
    holder.take();
    assert_eq!(code(&holder, now), ErrorCode::AlarmSessionExpired);
}

#[test]
fn the_answers_keep_the_wire_shape_the_webview_reads() {
    // Mirrored by alarm-definitions-apply.test.ts.
    assert_eq!(
        serde_json::to_value(ApplyOutcome::Refused {
            reason: ApplyRefusal::NoDefinitions
        })
        .unwrap(),
        json!({ "status": "refused", "reason": "noDefinitions" })
    );
    assert_eq!(
        serde_json::to_value(ApplyOutcome::AlreadyApplied {
            translations: TranslationsOutcome::Failed {
                error: ServerError::new(ErrorCode::AlarmTranslationsChanged, "x")
            }
        })
        .unwrap(),
        json!({ "status": "alreadyApplied", "translations": {
            "status": "failed",
            "error": { "code": "alarm_translations_changed", "message": "x" }
        } })
    );
    assert_eq!(
        serde_json::to_value(TranslationsApplyOutcome::Refused {
            reason: ApplyRefusal::ProjectChanged
        })
        .unwrap(),
        json!({ "status": "refused", "reason": "projectChanged" })
    );
    let sending = sending();
    let status = status_of(
        applied("another", 2, "h"),
        Picked {
            sending: Ok(sending.clone()),
            excluded: Vec::new(),
        },
        no_translations(),
    );
    let wire = serde_json::to_value(&status).unwrap();
    assert_eq!(wire["comparison"], json!("otherProject"));
    assert_eq!(wire["definitions"]["state"]["kind"], json!("applied"));
    assert_eq!(wire["definitions"]["state"]["etag"], json!("\"h-3-ab\""));
    assert_eq!(wire["definitions"]["state"]["projectId"], json!("another"));
    assert_eq!(wire["sending"]["indexes"], json!([1, 2]));
    assert_eq!(wire["revision"], Value::Null);
    assert_eq!(
        wire["translations"],
        json!({ "comparison": "withDefinitions", "basis": null,
                "textsHash": sending.texts_hash, "count": 0, "showing": false })
    );
    assert!(wire["sending"].get("texts").is_none());
}
