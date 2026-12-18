//! `operation_write_batch` on the mock Hub of `flow_tests` (screen-write-entry
//! §6, #312 W4a): every row sent, the rows' own refusals, the stops, the
//! fixed table, the shape, `busy`, the cancel and the minimum interval.
use std::time::Instant;

use super::super::tests::{OTHER_PUMP, PLACEMENT, SCREEN};
use super::tagout_flow_tests::{tag_of, TagBeforeSend, UnknownAtSend};
use super::*;

pub(super) const OTHER_COMMAND_TAG: &str = "WWT.P102.Command";
const BATCH_TABLE: &str = "0199d301-0000-7000-8000-000000000f41";

/// [`project`] with the other pump's `command` bound, a `gatedRun` slot
/// (written only while `mode` reads 2; the other pump's `mode` is not
/// adopted) and a screen table with `select` and three `actions`: row 0 is
/// a header; rows 1 and 3 show the pump, row 2 the other pump.
fn batch_project() -> scada_model::Project {
    let mut doc = project().as_value().clone();
    let pump_type = doc["equipment"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == PUMP)
        .unwrap()["typeId"]
        .clone();
    let kind = doc["equipmentTypes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|kind| kind["id"] == pump_type)
        .unwrap();
    kind["slots"].as_array_mut().unwrap().push(json!({
        "name": "gatedRun", "type": "bool", "direction": "read",
        "write": {"label": "条件つき運転", "buttons": [{"label": "入", "value": true}],
            "when": {"slot": "mode", "values": [2]}}}));
    for item in doc["equipment"].as_array_mut().unwrap() {
        let id = item["id"].clone();
        let bindings = item["bindings"].as_array_mut().unwrap();
        if id == PUMP {
            bindings.push(json!({"slotName": "gatedRun", "externalName": COMMAND_TAG}));
        } else if id == OTHER_PUMP {
            bindings.push(json!({"slotName": "command", "externalName": OTHER_COMMAND_TAG}));
            bindings.push(json!({"slotName": "gatedRun", "externalName": OTHER_COMMAND_TAG}));
        }
    }
    let cell = |equipment: &str| json!({"text": "", "equipmentSlot": {"equipmentId": equipment, "slotName": "command"}});
    let screen = doc["screens"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|screen| screen["id"] == SCREEN)
        .unwrap();
    screen["objects"].as_array_mut().unwrap().push(json!({
        "id": BATCH_TABLE, "order": 901, "x": 10, "y": 100, "width": 240, "height": 80,
        "rotation": 0, "fill": "#0f172a",
        "shape": {"type": "table", "columns": [1, 1, 1], "rows": [1, 1, 1, 1],
            "cells": [
                [{"text": "選択"}, {"text": "機器"}, {"text": "運転"}],
                [{"text": ""}, {"text": "P-101"}, cell(PUMP)],
                [{"text": ""}, {"text": "P-102"}, cell(OTHER_PUMP)],
                [{"text": ""}, {"text": "P-101"}, cell(PUMP)]
            ],
            "style": {"fontSize": 14, "fontWeight": "normal", "align": "center"},
            "select": {"column": 0},
            "actions": [
                {"label": "一括運転", "slotName": "command", "buttonIndex": 0},
                {"label": "一括停止", "slotName": "command", "buttonIndex": 1},
                {"label": "条件つき", "slotName": "gatedRun", "buttonIndex": 0}
            ]}
    }));
    scada_model::Project::from_json(&doc.to_string()).unwrap()
}

pub(super) async fn batch_fixture() -> Fixture {
    batch_fixture_with(LONG).await
}

async fn batch_fixture_with(timeout: Duration) -> Fixture {
    let mut fx = Fixture::with_write_timeout(timeout).await;
    fx.project = batch_project();
    fx.hub
        .state
        .rows
        .lock()
        .unwrap()
        .push((OTHER_COMMAND_TAG, "bit", true, true));
    fx
}

fn equipment_of(row: u64) -> &'static str {
    if row == 2 {
        OTHER_PUMP
    } else {
        PUMP
    }
}

/// A confirmed batch of the action `action` over `rows`.
pub(super) fn batch(action: u64, rows: &[u64]) -> OperationWriteBatchRequest {
    let (slot, value) = match action {
        0 => ("command", json!(true)),
        1 => ("command", json!(false)),
        _ => ("gatedRun", json!(true)),
    };
    OperationWriteBatchRequest {
        project_id: PROJECT_ID.into(),
        project_digest: DIGEST.into(),
        screen_id: SCREEN.into(),
        object_id: BATCH_TABLE.into(),
        action_index: action,
        rows: rows
            .iter()
            .map(|&row| BatchRowRequest {
                row,
                equipment_id: equipment_of(row).into(),
                slot_name: slot.into(),
                expected_value: value.clone(),
            })
            .collect(),
        hub: None,
    }
}

impl Fixture {
    /// `request` with what the confirmation saw, unless it names its own
    /// (one for the batch, as the screen sends it).
    pub(super) async fn bound_batch(
        &self,
        request: &OperationWriteBatchRequest,
    ) -> OperationWriteBatchRequest {
        let mut request = request.clone();
        if request.hub.is_none() {
            request.hub = Some(self.seen().await);
        }
        request
    }

    pub(super) async fn run_batch(&self, request: &OperationWriteBatchRequest) -> BatchResult {
        operation_write_batch(
            &self.context(),
            &self.bound_batch(request).await,
            &BatchControl::new(),
        )
        .await
    }

    /// Run `request` with the first row's write held at the Hub; `change`
    /// runs while it is held (after the send started, so it never stops
    /// that row), then the write is answered.
    async fn run_batch_with_change<F: std::future::Future<Output = ()>>(
        &self,
        request: &OperationWriteBatchRequest,
        control: &BatchControl,
        change: F,
    ) -> BatchResult {
        let hold = &self.hub.state.write_hold;
        hold.on.store(true, Ordering::SeqCst);
        let context = self.context();
        let request = self.bound_batch(request).await;
        let (result, ()) =
            tokio::join!(operation_write_batch(&context, &request, control), async {
                hold.arrived.notified().await;
                hold.on.store(false, Ordering::SeqCst);
                change.await;
                hold.release.notify_one();
            });
        result
    }
}

pub(super) fn outcomes(result: &BatchResult) -> Vec<(u64, Outcome, Option<&str>)> {
    result
        .rows
        .iter()
        .map(|row| (row.row, row.result.outcome, row.result.reason.as_deref()))
        .collect()
}

fn paths(fx: &Fixture) -> Vec<String> {
    fx.hub.writes().into_iter().map(|(path, _)| path).collect()
}

/// The first row was sent and the rest were not, with `code`; every row
/// is recorded.
fn assert_stopped_after_first(result: &BatchResult, code: &str) {
    assert_eq!(result.reason, None);
    assert_eq!(result.stopped_at, Some(1), "{result:?}");
    assert_eq!(
        outcomes(result)[1..],
        [
            (2, Outcome::Refused, Some(code)),
            (3, Outcome::Refused, Some(code)),
        ]
    );
    assert!(result.rows.iter().all(|row| row.result.record_id.is_some()));
}

#[tokio::test]
async fn every_confirmed_row_is_sent_in_order_and_reported() {
    let fx = batch_fixture().await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let heard = seen.clone();
    let control = BatchControl::with_progress(move |progress| {
        heard.lock().unwrap().push((
            progress.index,
            progress.total,
            progress.row,
            progress.result.as_ref().map(|result| result.outcome),
        ));
    });
    let result = operation_write_batch(
        &fx.context(),
        &fx.bound_batch(&batch(0, &[1, 2, 3])).await,
        &control,
    )
    .await;
    assert_eq!(result.reason, None);
    assert_eq!(result.stopped_at, None);
    assert_eq!(
        outcomes(&result),
        [
            (1, Outcome::Ok, None),
            (2, Outcome::Ok, None),
            (3, Outcome::Ok, None)
        ]
    );
    assert_eq!(
        paths(&fx),
        [
            format!("/api/v1/values/{COMMAND_TAG}"),
            format!("/api/v1/values/{OTHER_COMMAND_TAG}"),
            format!("/api/v1/values/{COMMAND_TAG}"),
        ]
    );
    assert_eq!(
        *seen.lock().unwrap(),
        [
            (0, 3, 1, None),
            (0, 3, 1, Some(Outcome::Ok)),
            (1, 3, 2, None),
            (1, 3, 2, Some(Outcome::Ok)),
            (2, 3, 3, None),
            (2, 3, 3, Some(Outcome::Ok)),
        ]
    );
    // Each row is its own record, against the table placement.
    let (row, _) = fx.latest("command").await.unwrap();
    assert_eq!(row.request.object_id, BATCH_TABLE);
    assert!(!fx.log.is_sending(), "the terminal is free again");
    // S9b-5b: each row went through the server, one relay per row, with
    // the row's record id as the correlation id.
    let mut relays = fx.server.write_records(10).unwrap();
    relays.sort_by_key(|relay| relay.seq);
    let ids: Vec<_> = result
        .rows
        .iter()
        .map(|row| row.result.record_id.clone().unwrap())
        .collect();
    assert_eq!(
        relays
            .iter()
            .map(|relay| (relay.correlation_id.clone(), relay.outcome))
            .collect::<Vec<_>>(),
        ids.into_iter()
            .map(|id| (id, scada_server::RelayOutcome::Accepted))
            .collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn a_row_refused_by_its_own_checks_does_not_stop_the_batch() {
    let fx = batch_fixture().await;
    // `write.when`: the other pump's `mode` is not adopted.
    let result = fx.run_batch(&batch(2, &[2, 1])).await;
    assert_eq!(
        outcomes(&result),
        [
            (2, Outcome::Refused, Some(reason::CONDITION_NOT_MET)),
            (1, Outcome::Ok, None)
        ]
    );
    assert_eq!(result.stopped_at, None);
    assert_eq!(fx.hub.writes().len(), 1);
    // The catalog: the other pump's tag is not writable.
    fx.hub.state.rows.lock().unwrap().last_mut().unwrap().3 = false;
    let result = fx.run_batch(&batch(0, &[2, 3])).await;
    assert_eq!(
        outcomes(&result),
        [
            (2, Outcome::Refused, Some(reason::NOT_WRITABLE)),
            (3, Outcome::Ok, None)
        ]
    );
    // A Hub refusal before sending (`not_sent`) and `failed` go on too.
    fx.hub
        .reply(Reply::Status(404, r#"{"error":"unresolved"}"#));
    let result = fx.run_batch(&batch(0, &[1, 3])).await;
    assert!(result
        .rows
        .iter()
        .all(|row| row.result.outcome == Outcome::NotSent));
    fx.hub
        .reply(Reply::Status(502, r#"{"error":"write_failed"}"#));
    let result = fx.run_batch(&batch(0, &[1, 3])).await;
    assert!(result
        .rows
        .iter()
        .all(|row| row.result.outcome == Outcome::Failed));
    assert_eq!(result.stopped_at, None);
}

#[tokio::test]
async fn an_uncertain_row_stops_the_rest_unsent() {
    let fx = batch_fixture_with(Duration::from_millis(300)).await;
    fx.hub.reply(Reply::Hang);
    let result = fx.run_batch(&batch(0, &[1, 2, 3])).await;
    assert_eq!(result.rows[0].result.outcome, Outcome::Uncertain);
    assert_stopped_after_first(&result, reason::BATCH_ABORTED);
    assert_eq!(fx.hub.writes().len(), 1);
}

#[tokio::test]
async fn a_tripped_key_stops_the_rest_unsent() {
    let fx = batch_fixture().await;
    fx.hub
        .reply(Reply::Status(403, r#"{"error":"key_tripped"}"#));
    let result = fx.run_batch(&batch(0, &[1, 2, 3])).await;
    assert_eq!(result.rows[0].result.outcome, Outcome::Stopped);
    assert_stopped_after_first(&result, reason::BATCH_ABORTED);
    assert_eq!(fx.hub.writes().len(), 1);
}

#[tokio::test]
async fn a_change_during_the_batch_stops_it_at_the_next_row() {
    // The permission revoked: the next row's step 2 refuses it.
    let fx = batch_fixture().await;
    fx.transition().await;
    fx.grant("chief", &[EQUIPMENT_OPERATE]).await;
    let control = BatchControl::new();
    let result = fx
        .run_batch_with_change(&batch(0, &[1, 2, 3]), &control, fx.grant("chief", &[]))
        .await;
    assert_eq!(result.rows[0].result.outcome, Outcome::Ok);
    assert_eq!(
        result.rows[1].result.reason.as_deref(),
        Some(reason::AUTH_CHANGED)
    );
    assert_eq!(
        result.rows[2].result.reason.as_deref(),
        Some(reason::BATCH_ABORTED)
    );
    assert_eq!(result.stopped_at, Some(2));
    assert_eq!(fx.hub.writes().len(), 1);

    // Another user logged in.
    let fx = batch_fixture().await;
    fx.transition().await;
    fx.grant("chief", &[EQUIPMENT_OPERATE]).await;
    fx.auth
        .auth()
        .users()
        .create_user("op", "correct-horse-2", "運転員", Role::Viewer)
        .await
        .unwrap();
    fx.grant("op", &[EQUIPMENT_OPERATE]).await;
    let result = fx
        .run_batch_with_change(&batch(0, &[1, 2, 3]), &control, async {
            fx.auth.auth().logout().await;
            fx.auth.auth().login("op", "correct-horse-2").await.unwrap();
        })
        .await;
    assert_eq!(
        result.rows[1].result.reason.as_deref(),
        Some(reason::AUTH_CHANGED)
    );
    assert_eq!(result.stopped_at, Some(2));

    // The phase.
    let fx = batch_fixture().await;
    let result = fx
        .run_batch_with_change(&batch(0, &[1, 2, 3]), &control, fx.transition())
        .await;
    assert_eq!(
        result.rows[1].result.reason.as_deref(),
        Some(reason::PHASE_CHANGED)
    );
    assert_eq!(
        result.rows[2].result.reason.as_deref(),
        Some(reason::BATCH_ABORTED)
    );

    // Another Project applied.
    let fx = batch_fixture().await;
    let result = fx
        .run_batch_with_change(&batch(0, &[1, 2, 3]), &control, async {
            fx.env.project_changed.store(true, Ordering::SeqCst);
        })
        .await;
    assert_eq!(
        result.rows[1].result.reason.as_deref(),
        Some(reason::PROJECT_CHANGED)
    );
    assert_eq!(
        result.rows[2].result.reason.as_deref(),
        Some(reason::BATCH_ABORTED)
    );
    assert_eq!(fx.hub.writes().len(), 1);

    // The server lost its write key (S9b-5b): the terminal's key is not
    // the send's, so the batch goes on and the server sends nothing more.
    let fx = batch_fixture().await;
    let result = fx
        .run_batch_with_change(&batch(0, &[1, 2, 3]), &control, async {
            fx.server.set_hub_writer(None);
        })
        .await;
    assert_eq!(
        outcomes(&result),
        [
            (1, Outcome::Ok, None),
            (2, Outcome::NotSent, Some("hub_unavailable")),
            (3, Outcome::NotSent, Some("hub_unavailable")),
        ]
    );
    assert_eq!(fx.hub.writes().len(), 1);
}

#[tokio::test]
async fn a_stopped_terminal_refuses_the_first_row_and_stops() {
    let fx = batch_fixture().await;
    fx.hub
        .reply(Reply::Status(403, r#"{"error":"key_tripped"}"#));
    fx.run(&button("command", 0, json!(true))).await;
    let writes = fx.hub.writes().len();
    let result = fx.run_batch(&batch(0, &[1, 2])).await;
    assert_eq!(
        outcomes(&result),
        [
            (1, Outcome::Refused, Some(reason::WRITE_STOPPED)),
            (2, Outcome::Refused, Some(reason::BATCH_ABORTED))
        ]
    );
    assert_eq!(fx.hub.writes().len(), writes);
}

#[tokio::test]
async fn a_row_that_differs_from_the_table_sends_nothing() {
    let fx = batch_fixture().await;
    // The value the confirmation showed is not the action's.
    let mut wrong_value = batch(0, &[1, 2]);
    wrong_value.rows[1].expected_value = json!(false);
    // The row's equipment is not the table's.
    let mut wrong_equipment = batch(0, &[1, 2]);
    wrong_equipment.rows[1].equipment_id = PUMP.into();
    // The slot is not the action's.
    let mut wrong_slot = batch(0, &[1, 2]);
    wrong_slot.rows[0].slot_name = "mode".into();
    // Another Project.
    let mut wrong_digest = batch(0, &[1, 2]);
    wrong_digest.project_digest = "digest-2".into();
    for request in [wrong_value, wrong_equipment, wrong_slot, wrong_digest] {
        let result = fx.run_batch(&request).await;
        assert_eq!(result.reason.as_deref(), Some(reason::PROJECT_CHANGED));
        assert_eq!(
            outcomes(&result),
            [
                (1, Outcome::Refused, Some(reason::PROJECT_CHANGED)),
                (2, Outcome::Refused, Some(reason::PROJECT_CHANGED))
            ]
        );
        assert!(result.rows.iter().all(|row| row.result.record_id.is_some()));
    }
    // A header row, a row out of the table, another action or placement.
    let mut no_action = batch(0, &[1]);
    no_action.action_index = 3;
    let mut not_a_table = batch(0, &[1]);
    not_a_table.object_id = PLACEMENT.into();
    for request in [batch(0, &[1, 0]), batch(0, &[1, 4]), no_action, not_a_table] {
        let result = fx.run_batch(&request).await;
        assert_eq!(result.reason.as_deref(), Some(reason::INVALID_REQUEST));
        assert!(result.rows.iter().all(|row| {
            row.result.reason.as_deref() == Some(reason::INVALID_REQUEST)
                && row.result.record_id.is_some()
        }));
    }
    assert!(fx.hub.writes().is_empty());
}

#[tokio::test]
async fn a_batch_is_1_to_50_distinct_rows() {
    let fx = batch_fixture().await;
    let mut many = batch(0, &[1]);
    many.rows = (0..=MAX_BATCH_ROWS as u64)
        .map(|row| BatchRowRequest {
            row,
            ..many.rows[0].clone()
        })
        .collect();
    assert_eq!(many.rows.len(), 51);
    let twice = batch(0, &[1, 1]);
    let mut blank = batch(0, &[1]);
    blank.rows[0].equipment_id = String::new();
    for request in [many, batch(0, &[]), twice, blank] {
        let result = fx.run_batch(&request).await;
        assert_eq!(result.reason.as_deref(), Some(reason::INVALID_REQUEST));
        assert!(result.rows.is_empty(), "never recorded");
    }
    assert!(fx.latest("command").await.is_none());
}

#[tokio::test]
async fn other_writes_are_busy_while_a_batch_runs() {
    let fx = batch_fixture().await;
    let control = BatchControl::new();
    let mut single = None;
    let mut other = None;
    let result = fx
        .run_batch_with_change(&batch(0, &[1, 3]), &control, async {
            single = Some(fx.run(&button("mode", 0, json!(1))).await);
            other = Some(fx.run_batch(&batch(1, &[2])).await);
            assert!(fx.log.is_sending());
        })
        .await;
    let single = single.unwrap();
    assert_eq!(single.reason.as_deref(), Some(reason::BUSY));
    assert_eq!(
        fx.finished("mode").await.reason.as_deref(),
        Some(reason::BUSY)
    );
    let other = other.unwrap();
    assert_eq!(other.reason.as_deref(), Some(reason::BUSY));
    assert_eq!(
        outcomes(&other),
        [(2, Outcome::Refused, Some(reason::BUSY))]
    );
    assert!(result
        .rows
        .iter()
        .all(|row| row.result.outcome == Outcome::Ok));
    assert_eq!(fx.hub.writes().len(), 2);
    // Free again once the batch ended.
    assert_eq!(
        fx.run(&button("mode", 0, json!(1))).await.outcome,
        Outcome::Ok
    );
}

#[tokio::test]
async fn a_cancel_sends_no_further_row() {
    let fx = batch_fixture().await;
    let control = BatchControl::new();
    let result = fx
        .run_batch_with_change(&batch(0, &[1, 2, 3]), &control, async {
            control.cancel();
        })
        .await;
    assert_eq!(
        outcomes(&result),
        [
            (1, Outcome::Ok, None),
            (2, Outcome::Refused, Some(reason::BATCH_CANCELLED)),
            (3, Outcome::Refused, Some(reason::BATCH_CANCELLED))
        ]
    );
    assert_eq!(result.stopped_at, None);
    assert_eq!(fx.hub.writes().len(), 1);
    assert!(result.rows.iter().all(|row| row.result.record_id.is_some()));
    // An unsent table row keeps the tag and value it resolves to (#473
    // review).
    for row in &result.rows[1..] {
        assert!(row.result.tag.is_some(), "{row:?}");
        assert!(row.result.value.is_some(), "{row:?}");
    }
}

#[tokio::test]
async fn a_cancel_during_the_minimum_interval_sends_no_further_row() {
    let mut fx = batch_fixture().await;
    fx.min_interval = Some(Duration::from_millis(500));
    let control = BatchControl::new();
    let context = fx.context();
    let request = fx.bound_batch(&batch(0, &[1, 2, 3])).await;
    let (result, ()) = tokio::join!(operation_write_batch(&context, &request, &control), async {
        // Cancel once the first row is sent, while the batch waits out
        // the interval before the second (#473 review).
        while fx.hub.writes().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        control.cancel();
    });
    assert_eq!(
        outcomes(&result),
        [
            (1, Outcome::Ok, None),
            (2, Outcome::Refused, Some(reason::BATCH_CANCELLED)),
            (3, Outcome::Refused, Some(reason::BATCH_CANCELLED))
        ]
    );
    assert_eq!(fx.hub.writes().len(), 1);
}

#[tokio::test]
async fn the_rows_wait_out_the_minimum_interval() {
    let mut fx = batch_fixture().await;
    fx.min_interval = Some(Duration::from_millis(300));
    let started = Instant::now();
    let result = fx.run_batch(&batch(0, &[1, 2, 3])).await;
    assert!(
        result
            .rows
            .iter()
            .all(|row| row.result.outcome == Outcome::Ok),
        "{result:?}"
    );
    assert!(started.elapsed() >= Duration::from_millis(600));
    assert_eq!(fx.hub.writes().len(), 3);
}

/// Two batches at once (#475 review): only the kept one runs, so the cancel
/// reaches the batch that writes; the other is `busy` for every row and
/// sends nothing, whichever would have taken the hold first.
#[tokio::test]
async fn a_cancel_reaches_the_running_batch_and_a_second_is_busy_unsent() {
    let fx = batch_fixture().await;
    let keeper = BatchKeeper::new();
    let first = std::sync::Arc::new(BatchControl::new());
    let second = std::sync::Arc::new(BatchControl::new());
    let first_request = fx.bound_batch(&batch(0, &[1, 2, 3])).await;
    let second_request = fx.bound_batch(&batch(1, &[2])).await;
    let hold = &fx.hub.state.write_hold;
    hold.on.store(true, Ordering::SeqCst);
    let context = fx.context();
    let (first_result, second_result, ()) = tokio::join!(
        operation_write_batch_kept(&context, &first_request, &first, &keeper),
        operation_write_batch_kept(&context, &second_request, &second, &keeper),
        async {
            hold.arrived.notified().await;
            hold.on.store(false, Ordering::SeqCst);
            assert!(keeper.cancel());
            hold.release.notify_one();
        }
    );
    assert!(first.is_cancelled());
    assert!(!second.is_cancelled());
    assert_eq!(
        outcomes(&first_result),
        [
            (1, Outcome::Ok, None),
            (2, Outcome::Refused, Some(reason::BATCH_CANCELLED)),
            (3, Outcome::Refused, Some(reason::BATCH_CANCELLED))
        ]
    );
    assert_eq!(second_result.reason.as_deref(), Some(reason::BUSY));
    assert_eq!(
        outcomes(&second_result),
        [(2, Outcome::Refused, Some(reason::BUSY))]
    );
    assert!(second_result.rows[0].result.record_id.is_some());
    assert_eq!(fx.hub.writes().len(), 1, "the first batch's first row only");
    // Forgotten once the batch ended: nothing left to cancel, and the next
    // batch is kept and runs.
    assert!(!keeper.cancel());
    let next = std::sync::Arc::new(BatchControl::new());
    let result = operation_write_batch_kept(
        &context,
        &fx.bound_batch(&batch(1, &[2])).await,
        &next,
        &keeper,
    )
    .await;
    assert_eq!(outcomes(&result), [(2, Outcome::Ok, None)]);
}

/// A cancel reaches only the batch its webview started (#476 review): the
/// cancel from another window answers `false` and the batch goes on.
#[tokio::test]
async fn a_cancel_from_another_owner_does_not_reach_the_batch() {
    let fx = batch_fixture().await;
    let keeper = BatchKeeper::new();
    let control = std::sync::Arc::new(BatchControl::with_progress(|_| {}).owned_by("main"));
    let request = fx.bound_batch(&batch(0, &[1, 2])).await;
    let hold = &fx.hub.state.write_hold;
    hold.on.store(true, Ordering::SeqCst);
    let context = fx.context();
    let (result, ()) = tokio::join!(
        operation_write_batch_kept(&context, &request, &control, &keeper),
        async {
            hold.arrived.notified().await;
            hold.on.store(false, Ordering::SeqCst);
            assert!(!keeper.cancel_owned("operator"));
            assert!(!control.is_cancelled());
            assert!(keeper.cancel_owned("main"));
            hold.release.notify_one();
        }
    );
    assert_eq!(
        outcomes(&result),
        [
            (1, Outcome::Ok, None),
            (2, Outcome::Refused, Some(reason::BATCH_CANCELLED))
        ]
    );
    assert!(!keeper.cancel_owned("main"), "forgotten once ended");
}

// #315 T2 (equipment-tagout §5 「一括」): a `tagged_out` row is refused and
// the batch goes on; `tag_unknown` stops the rest, whether the host's check
// or the server's relay answered it.

impl Fixture {
    pub(super) async fn run_batch_via(
        &self,
        relay: Arc<dyn WriteRelay>,
        request: &OperationWriteBatchRequest,
    ) -> BatchResult {
        let mut context = self.context();
        context.hub.relay = Some(relay);
        operation_write_batch(
            &context,
            &self.bound_batch(request).await,
            &BatchControl::new(),
        )
        .await
    }
}

#[tokio::test]
async fn a_tagged_row_is_refused_and_the_batch_goes_on() {
    let fx = batch_fixture().await;
    scada_server::ServerClient::place_tag(
        &fx.server.client(),
        &tag_of(PROJECT_ID, OTHER_PUMP, &[OTHER_COMMAND_TAG]),
        &scada_server::TagOperator::Unauthenticated,
    )
    .await
    .unwrap();
    let result = fx.run_batch(&batch(0, &[1, 2, 3])).await;
    assert_eq!(result.stopped_at, None);
    assert_eq!(
        outcomes(&result),
        [
            (1, Outcome::Ok, None),
            (2, Outcome::Refused, Some(reason::TAGGED_OUT)),
            (3, Outcome::Ok, None)
        ]
    );
    // The row's text names the tag.
    let tag = result.rows[1].result.tagged_out.as_deref().unwrap();
    assert_eq!(
        (tag.equipment_id.as_str(), tag.reason.as_str()),
        (OTHER_PUMP, "点検中")
    );
    assert_eq!(
        paths(&fx),
        [
            format!("/api/v1/values/{COMMAND_TAG}"),
            format!("/api/v1/values/{COMMAND_TAG}"),
        ]
    );
}

#[tokio::test]
async fn a_row_tagged_after_its_check_is_refused_by_the_relay_and_the_batch_goes_on() {
    let fx = batch_fixture().await;
    let relay = Arc::new(TagBeforeSend {
        inner: fx.relay.clone(),
        server: fx.server.client(),
        equipment: OTHER_PUMP,
        tag: tag_of(PROJECT_ID, OTHER_PUMP, &[OTHER_COMMAND_TAG]),
    });
    let result = fx.run_batch_via(relay, &batch(0, &[1, 2, 3])).await;
    assert_eq!(result.stopped_at, None);
    assert_eq!(
        outcomes(&result),
        [
            (1, Outcome::Ok, None),
            (2, Outcome::NotSent, Some(reason::TAGGED_OUT)),
            (3, Outcome::Ok, None)
        ]
    );
    assert_eq!(fx.hub.writes().len(), 2);
}

#[tokio::test]
async fn a_server_that_cannot_check_the_tags_stops_the_rest() {
    // The host's check: the server cannot be reached.
    let fx = batch_fixture().await;
    let unreachable = Arc::new(NoServer(scada_server::ServerError::new(
        scada_server::ErrorCode::Unreachable,
        "cannot connect",
    )));
    let result = fx.run_batch_via(unreachable, &batch(0, &[1, 2, 3])).await;
    assert_eq!(
        outcomes(&result)[0],
        (1, Outcome::Refused, Some(reason::TAG_UNKNOWN))
    );
    assert_stopped_after_first(&result, reason::BATCH_ABORTED);
    assert!(fx.hub.writes().is_empty());

    // The relay's answer under the gate (the tags became untrusted after
    // the row's check).
    let fx = batch_fixture().await;
    let result = fx
        .run_batch_via(Arc::new(UnknownAtSend), &batch(0, &[1, 2, 3]))
        .await;
    assert_eq!(
        outcomes(&result)[0],
        (1, Outcome::NotSent, Some(reason::TAG_UNKNOWN))
    );
    assert_stopped_after_first(&result, reason::BATCH_ABORTED);
    assert!(fx.hub.writes().is_empty());

    // The restore entry on the server: the first row's check stops it.
    let fx = batch_fixture().await;
    fx.server.mark_tagout_restore().await.unwrap();
    let result = fx.run_batch(&batch(0, &[1, 2, 3])).await;
    assert_eq!(
        outcomes(&result)[0],
        (1, Outcome::Refused, Some(reason::TAG_UNKNOWN))
    );
    assert_stopped_after_first(&result, reason::BATCH_ABORTED);
    assert!(fx.hub.writes().is_empty());
}

/// The server's relay of the fixture, recording what each row asked it.
struct Recording {
    inner: Arc<dyn WriteRelay>,
    seen: Arc<std::sync::Mutex<Vec<scada_server::WriteRequest>>>,
}

impl WriteRelay for Recording {
    fn write(&self, request: scada_server::WriteRequest) -> RelayFuture {
        self.seen.lock().unwrap().push(request.clone());
        self.inner.write(request)
    }

    fn check(&self, request: scada_server::CheckWrite) -> CheckFuture {
        self.inner.check(request)
    }
}

/// §7.1 の 7: a batch carries one binding, and every row is sent with it
/// (the server checks each against its start, Hub and generation). A
/// batch confirmed on another generation sends no row.
#[tokio::test]
async fn every_row_of_a_batch_is_sent_with_the_one_binding() {
    let fx = batch_fixture().await;
    let seen = fx.seen().await;
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let relay: Arc<dyn WriteRelay> = Arc::new(Recording {
        inner: fx.relay.clone(),
        seen: asked.clone(),
    });
    let stale = OperationWriteBatchRequest {
        hub: Some(HubBinding {
            generation: seen.generation.map(|g| g + 1),
            ..seen.clone()
        }),
        ..batch(0, &[1, 2, 3])
    };
    let result = fx.run_batch_via(relay.clone(), &stale).await;
    assert!(
        result
            .rows
            .iter()
            .all(|row| row.result.reason.as_deref() == Some(reason::HUB_MISMATCH)),
        "{:?}",
        outcomes(&result)
    );
    assert!(asked.lock().unwrap().is_empty() && fx.hub.writes().is_empty());

    let request = OperationWriteBatchRequest {
        hub: Some(seen.clone()),
        ..batch(0, &[1, 2, 3])
    };
    let result = fx.run_batch_via(relay, &request).await;
    assert_eq!(
        outcomes(&result),
        [
            (1, Outcome::Ok, None),
            (2, Outcome::Ok, None),
            (3, Outcome::Ok, None)
        ]
    );
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 3);
    for sent in asked.iter() {
        assert_eq!(sent.instance_id.to_string(), seen.instance_id);
        assert_eq!(sent.hub_id, seen.hub_id);
        assert_eq!(Some(sent.hub_generation), seen.generation);
    }
}
