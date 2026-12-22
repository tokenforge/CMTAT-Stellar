//! Ported from `CMTA/SnapshotEngine`
//! `test/ERC20SnapshotModuleCommon/ERC20SnapshotModuleCommonRescheduling.js`
//! at `v0.5.0` (`aa08935`). MPL-2.0.
//! https://github.com/CMTA/SnapshotEngine
//!
//! Reference structure: one `context` block, `Snapshot rescheduling`. No
//! test-name collisions, so this file has no nested `mod`s.
//!
//! # Address mapping
//!
//! `this.admin` -> `owner`. `this.address1` (`reverts when calling from
//! non-owner`) -> `alice`. See `snapshot_scheduling.rs`'s module doc comment
//! for the reasoning behind both this mapping and [`setup`]'s non-zero
//! ledger baseline.
//!
//! # Error mapping
//!
//! The reference distinguishes `SnapshotEngine_NoSnapshotScheduled` (empty
//! registry, checked explicitly before the search) from
//! `SnapshotEngine_SnapshotNotFound` (registry non-empty, but the search comes
//! up empty). This contract keeps that distinction —
//! [`EngineError::NoSnapshotScheduled`] versus [`EngineError::SnapshotNotFound`] — so
//! `reverts if no snapshot exits` (title kept
//! verbatim) is ported against [`EngineError::NoSnapshotScheduled`].
//!
//! **A different, deliberate collapse: three reference ordering errors onto
//! one code.** `SnapshotEngine_SnapshotTimestampAfterNextSnapshot` and
//! `SnapshotEngine_SnapshotTimestampBeforePreviousSnapshot` (this file) and
//! `SnapshotEngine_SnapshotTimestampBeforeLastSnapshot`
//! (`snapshot_scheduling.rs`) all map to the single
//! [`EngineError::SnapshotTimeNotOrdered`] (16202), which covers both item
//! 15's and item 16's ordering. The two bound tests below therefore cannot
//! catch a mutation that swaps the two bounds by error code alone (both would
//! return the same code), which is why each additionally asserts the
//! **unchanged queue** via `get_all_snapshots`, and why
//! `contracts/snapshot-engine/src/test.rs` pins both bounds with a passing
//! case in between.

#![allow(unused_imports)]

use soroban_sdk::{
    testutils::{Address as _, Ledger as _},
    Address, Env, Map, Symbol, TryFromVal, Val,
};

use cmtat_token::Error;
use snapshot_engine::Error as EngineError;

use crate::assert_err;
use crate::common::{last_event, topic_symbol, TestEnv};

fn setup() -> (TestEnv, u64) {
    let env = TestEnv::default();
    env.advance_time(1_000_000);
    let now = env.env.ledger().timestamp();
    (env, now)
}

/// `["snapshot_scheduled", caller]`, data `{ old_time, new_time }` — see
/// `events.rs`.
fn assert_scheduled_event(env: &Env, caller: &Address, old_time: Option<u64>, new_time: u64) {
    let (topics, data) = last_event(env);
    assert_eq!(topics.len(), 2);
    assert_eq!(topic_symbol(env, &topics, 0), Symbol::new(env, "snapshot_scheduled"));
    assert_eq!(Address::try_from_val(env, &topics.get(1).unwrap()).unwrap(), *caller);
    let map = Map::<Symbol, Val>::try_from_val(env, &data).unwrap();
    assert_eq!(
        Option::<u64>::try_from_val(env, &map.get(Symbol::new(env, "old_time")).unwrap()).unwrap(),
        old_time
    );
    assert_eq!(
        u64::try_from_val(env, &map.get(Symbol::new(env, "new_time")).unwrap()).unwrap(),
        new_time
    );
}

// ===========================================================================
// context('Snapshot rescheduling')
// ===========================================================================
// beforeEach: `this.snapshotTime = currentTime + 60`, scheduled;
// `this.newSnapshotTime = currentTime + 200`, unscheduled.

#[test]
fn can_reschedule_a_snapshot_with_the_snapshoter_role_and_emits_a_snapshot_schedule_event() {
    let (env, now) = setup();
    let snapshot_time = now + 60;
    let new_snapshot_time = now + 200;
    env.engine.schedule_snapshot(&env.owner, &snapshot_time);

    env.engine.reschedule_snapshot(&env.owner, &snapshot_time, &new_snapshot_time);

    assert_scheduled_event(&env.env, &env.owner, Some(snapshot_time), new_snapshot_time);
    let snapshots = env.engine.get_next_snapshots();
    assert_eq!(snapshots.len(), 1);
    assert_eq!(snapshots.get(0).unwrap(), new_snapshot_time);
}

#[test]
fn can_reschedule_a_snapshot_between_a_range_of_snapshot() {
    let (env, now) = setup();
    let snapshot_time = now + 60;
    env.engine.schedule_snapshot(&env.owner, &snapshot_time);
    let middle_old = snapshot_time + 30;
    let middle_new = snapshot_time + 40;
    let first = snapshot_time + 60;
    let second = snapshot_time + 90;
    env.engine.schedule_snapshot(&env.owner, &middle_old);
    env.engine.schedule_snapshot(&env.owner, &first);
    env.engine.schedule_snapshot(&env.owner, &second);

    env.engine.reschedule_snapshot(&env.owner, &middle_old, &middle_new);

    assert_scheduled_event(&env.env, &env.owner, Some(middle_old), middle_new);
    let snapshots = env.engine.get_next_snapshots();
    assert_eq!(snapshots.len(), 4);
    let want = [snapshot_time, middle_new, first, second];
    for (i, t) in want.iter().enumerate() {
        assert_eq!(snapshots.get(i as u32).unwrap(), *t);
    }
}

#[test]
fn test_cannot_reschedule_a_snapshot_after_the_next_snapshot() {
    let (env, now) = setup();
    let snapshot_time = now + 60;
    env.engine.schedule_snapshot(&env.owner, &snapshot_time);
    let middle_old = snapshot_time + 30;
    let middle_new = snapshot_time + 61;
    let first = snapshot_time + 60;
    let second = snapshot_time + 90;
    env.engine.schedule_snapshot(&env.owner, &middle_old);
    env.engine.schedule_snapshot(&env.owner, &first);
    env.engine.schedule_snapshot(&env.owner, &second);

    assert_err!(
        env.engine.try_reschedule_snapshot(&env.owner, &middle_old, &middle_new),
        EngineError::SnapshotTimeNotOrdered
    );
    // `get_all_snapshots` rather than `get_next_snapshots`: the module doc
    // comment's "Error mapping" section explains why this file's two bound
    // tests must pin the unchanged queue, not just the error code.
    let snapshots = env.engine.get_all_snapshots();
    assert_eq!(snapshots.len(), 4);
    let want = [snapshot_time, middle_old, first, second];
    for (i, t) in want.iter().enumerate() {
        assert_eq!(snapshots.get(i as u32).unwrap(), *t);
    }
}

#[test]
fn test_cannot_reschedule_a_snapshot_before_the_previous_snapshot() {
    let (env, now) = setup();
    let snapshot_time = now + 60;
    env.engine.schedule_snapshot(&env.owner, &snapshot_time);
    let middle_old = snapshot_time + 30;
    let middle_new = snapshot_time - 1;
    let first = snapshot_time + 60;
    let second = snapshot_time + 90;
    env.engine.schedule_snapshot(&env.owner, &middle_old);
    env.engine.schedule_snapshot(&env.owner, &first);
    env.engine.schedule_snapshot(&env.owner, &second);

    assert_err!(
        env.engine.try_reschedule_snapshot(&env.owner, &middle_old, &middle_new),
        EngineError::SnapshotTimeNotOrdered
    );
    // `get_all_snapshots` rather than `get_next_snapshots`: the module doc
    // comment's "Error mapping" section explains why this file's two bound
    // tests must pin the unchanged queue, not just the error code.
    let snapshots = env.engine.get_all_snapshots();
    assert_eq!(snapshots.len(), 4);
    let want = [snapshot_time, middle_old, first, second];
    for (i, t) in want.iter().enumerate() {
        assert_eq!(snapshots.get(i as u32).unwrap(), *t);
    }
}

#[test]
fn reverts_when_calling_from_non_owner() {
    let (env, now) = setup();
    let snapshot_time = now + 60;
    let new_snapshot_time = now + 200;
    env.engine.schedule_snapshot(&env.owner, &snapshot_time);

    assert_err!(
        env.engine.try_reschedule_snapshot(&env.alice, &snapshot_time, &new_snapshot_time),
        EngineError::Unauthorised
    );
}

#[test]
fn reverts_when_trying_to_reschedule_a_snapshot_in_the_past() {
    let (env, now) = setup();
    let snapshot_time = now + 60;
    env.engine.schedule_snapshot(&env.owner, &snapshot_time);

    let new_time = snapshot_time - 60;
    assert_err!(
        env.engine.try_reschedule_snapshot(&env.owner, &snapshot_time, &new_time),
        EngineError::SnapshotTimeInPast
    );
}

#[test]
fn reverts_when_trying_to_reschedule_a_snapshot_to_a_snapshot_time_already_existing() {
    let (env, now) = setup();
    let snapshot_time = now + 60;
    env.engine.schedule_snapshot(&env.owner, &snapshot_time);
    let new_time = snapshot_time + 60;
    env.engine.schedule_snapshot(&env.owner, &new_time);

    assert_err!(
        env.engine.try_reschedule_snapshot(&env.owner, &snapshot_time, &new_time),
        EngineError::SnapshotAlreadyExists
    );
}

/// The JS title is generic ("...schedule a snapshot...") but this test is
/// still under the `Snapshot rescheduling` context, ported verbatim.
#[test]
fn reverts_when_trying_to_schedule_a_snapshot_with_the_same_time_twice() {
    let (env, now) = setup();
    let snapshot_time = now + 60;
    let new_snapshot_time = now + 200;
    env.engine.schedule_snapshot(&env.owner, &snapshot_time);
    env.engine.reschedule_snapshot(&env.owner, &snapshot_time, &new_snapshot_time);

    assert_err!(
        env.engine.try_reschedule_snapshot(&env.owner, &snapshot_time, &new_snapshot_time),
        EngineError::SnapshotNotFound
    );
    let snapshots = env.engine.get_next_snapshots();
    assert_eq!(snapshots.len(), 1);
    assert_eq!(snapshots.get(0).unwrap(), new_snapshot_time);
}

#[test]
fn reverts_when_snapshot_is_not_found() {
    let (env, now) = setup();
    let snapshot_time = now + 60;
    let new_snapshot_time = now + 200;
    env.engine.schedule_snapshot(&env.owner, &snapshot_time);
    let not_scheduled = now + 90;

    assert_err!(
        env.engine.try_reschedule_snapshot(&env.owner, &not_scheduled, &new_snapshot_time),
        EngineError::SnapshotNotFound
    );
}

/// `SnapshotEngine_NoSnapshotScheduled` in the reference — see the module doc
/// comment's error-mapping note. Title kept verbatim.
#[test]
fn reverts_if_no_snapshot_exits() {
    let (env, now) = setup();
    let snapshot_time = now + 60;
    let new_snapshot_time = now + 200;
    env.engine.schedule_snapshot(&env.owner, &snapshot_time);
    env.engine.unschedule_last_snapshot(&env.owner, &snapshot_time);

    assert_err!(
        env.engine.try_reschedule_snapshot(&env.owner, &snapshot_time, &new_snapshot_time),
        EngineError::NoSnapshotScheduled
    );
}

#[test]
fn reverts_when_snapshot_has_been_processed() {
    let (env, now) = setup();
    let snapshot_time = now + 60;
    let new_snapshot_time = now + 200;
    env.engine.schedule_snapshot(&env.owner, &snapshot_time);

    let processed = now - 60;
    assert_err!(
        env.engine.try_reschedule_snapshot(&env.owner, &processed, &new_snapshot_time),
        EngineError::SnapshotNotUnschedulable
    );
}
