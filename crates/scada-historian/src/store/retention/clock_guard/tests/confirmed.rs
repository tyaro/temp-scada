use super::*;

/// Keeps 1000 ms; at most 500 ms per job; no first cutoff by itself.
fn elapsed() -> RetentionClockPolicy {
    RetentionClockPolicy {
        cutoff_rule: CutoffRule::Elapsed {
            retain_for_ms: 1000,
        },
        initial_cutoff_ceiling_ms: None,
        ..policy()
    }
}
fn confirmed(cutoff_ms: i64, oldest_sample_ms: Option<i64>) -> ConfirmedCutoff {
    ConfirmedCutoff {
        cutoff_ms,
        oldest_sample_ms,
    }
}
fn prime(c: ConfirmedCutoff, recovery: &StoreRecoveryState) -> GuardState {
    let (p, unarmed) = (elapsed(), GuardState::Unarmed);
    let first = assess_confirmed_retention(&p, &unarmed, &sample(5000, 0), c, recovery).unwrap();
    assert_eq!(first.action, RetentionAction::WaitForClock);
    first.next_state
}
/// The action of the second sample, at wall time 5100 (the policy's own
/// cutoff is 4100).
fn act(c: ConfirmedCutoff, recovery: &StoreRecoveryState) -> RetentionAction {
    let state = prime(c, recovery);
    assess_confirmed_retention(&elapsed(), &state, &sample(5100, 100), c, recovery)
        .unwrap()
        .action
}

#[test]
fn the_earliest_of_the_three_limits_is_proposed() {
    for (cutoff, oldest, recovery, expected) in [
        // The first cutoff: from the oldest record.
        (4000, Some(1000), initial(), 1500),
        (1200, Some(1000), initial(), 1200),
        // Never past what the policy keeps.
        (4500, Some(3900), initial(), 4100),
        // No record to start from, and none to lose.
        (4000, None, initial(), 4000),
        // With a fence, from the fence; the oldest record does not matter.
        (4000, Some(3000), fenced(2000), 2500),
        (2200, Some(3000), fenced(2000), 2200),
    ] {
        let action = act(confirmed(cutoff, oldest), &recovery);
        let RetentionAction::ProposeJob {
            cutoff_ms,
            expected_cutoff_ms,
            ..
        } = action
        else {
            panic!("{action:?}");
        };
        assert_eq!(cutoff_ms, expected);
        assert_eq!(expected_cutoff_ms, recovery.retention_fence.cutoff_ms);
    }
    assert_eq!(
        act(confirmed(2000, Some(3000)), &fenced(2000)),
        RetentionAction::NoAdvance
    );
}

#[test]
fn a_confirmation_does_not_loosen_the_clock_or_the_recording() {
    let p = elapsed();
    let c = confirmed(4000, Some(1000));
    let state = prime(c, &initial());
    for jumped in [sample(5200, 100), sample(4999, 100)] {
        let next = assess_confirmed_retention(&p, &state, &jumped, c, &initial()).unwrap();
        assert!(matches!(next.next_state, GuardState::Suspended { .. }));
        assert_eq!(next.action, RetentionAction::WaitForClock);
    }
    let mut recording = fenced(2000);
    recording.active_session_id = Some("a".into());
    assert!(matches!(
        act(c, &recording),
        RetentionAction::WaitForRecordingStop { .. }
    ));
    // Without the confirmation the same state stays deferred.
    let alone = assess_retention(&p, &state, &sample(5100, 100), None, &initial()).unwrap();
    assert_eq!(
        alone.action,
        RetentionAction::Deferred {
            reason: DeferredReason::InitialCutoffNotAuthorized
        }
    );
    // Only an elapsed policy derives a limit of its own.
    let explicit = assess_confirmed_retention(
        &policy(),
        &GuardState::Unarmed,
        &sample(5000, 0),
        c,
        &initial(),
    );
    assert_eq!(explicit, Err(InvalidInput::Cutoff));
}
