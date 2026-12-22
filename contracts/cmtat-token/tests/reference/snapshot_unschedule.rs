//! Ported from `CMTA/SnapshotEngine`
//! `test/ERC20SnapshotModuleCommon/ERC20SnapshotModuleCommonUnschedule.js`
//! at `v0.5.0` (`aa08935`). MPL-2.0.
//! https://github.com/CMTA/SnapshotEngine
//!
//! Reference structure: two `context` blocks, `unscheduleSnapshotNotOptimized`
//! and `Snapshot unscheduling`, reproduced here as the `not_optimized` and
//! `unscheduling` `mod`s — `reverts when calling from non-admin` appears in
//! both, the same situation `snapshot_scheduling.rs`'s split already handles.
//!
//! # Address mapping and error mapping
//!
//! `this.admin` -> `owner`, `this.address1` -> `alice`, as in
//! `snapshot_scheduling.rs`. `SnapshotEngine_NoSnapshotScheduled` (empty
//! registry) maps to [`EngineError::NoSnapshotScheduled`], distinct from
//! [`EngineError::SnapshotNotFound`] (registry non-empty, search comes up empty) —
//! see `snapshot_rescheduling.rs`'s module doc comment for the reasoning, and
//! for the corresponding **asymmetry**: `unscheduleSnapshotNotOptimized` has
//! no empty-registry check in the reference, so `not_optimized::revert_if_no_snapshot`
//! below asserts [`EngineError::SnapshotNotFound`], not `NoSnapshotScheduled` — that
//! is not a mistake, see `snapshot.rs`'s `unschedule_snapshot_unoptimized` doc
//! comment.
//!
//! # One test taken from CMTAT's copy
//!
//! *"can remove a random snapshot with the snapshoter role"* is ported from
//! `CMTA/CMTAT`
//! `test/common/SnapshotModuleCommon/SnapshotModuleCommonUnschedule.js` at
//! `v3.3.0-rc3`: five snapshots are scheduled, the third is unscheduled, and
//! `[t1, t2, t4, t5]` remain.
//!
//! # The past-time test
//!
//! `testCannotUnscheduleASnapshotInThePast` sits under
//! `unscheduleSnapshotNotOptimized` and calls `unscheduleLastSnapshot`. Ported
//! with the same call
//! (`unschedule_last_snapshot`), so the two suites stay mechanically diffable;
//! the property under test — a past time is unschedulable — holds identically
//! for both mutators.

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

/// `["snapshot_unscheduled", caller]`, data `{ time }` — see `events.rs`.
fn assert_unscheduled_event(env: &Env, caller: &Address, time: u64) {
    let (topics, data) = last_event(env);
    assert_eq!(topics.len(), 2);
    assert_eq!(topic_symbol(env, &topics, 0), Symbol::new(env, "snapshot_unscheduled"));
    assert_eq!(Address::try_from_val(env, &topics.get(1).unwrap()).unwrap(), *caller);
    let map = Map::<Symbol, Val>::try_from_val(env, &data).unwrap();
    assert_eq!(u64::try_from_val(env, &map.get(Symbol::new(env, "time")).unwrap()).unwrap(), time);
}

// ===========================================================================
// context('unscheduleSnapshotNotOptimized')
// ===========================================================================

mod not_optimized {
    use super::*;

    #[test]
    fn can_remove_a_snapshot_as_admin() {
        let (env, now) = setup();
        let snapshot_time = now + 60;
        env.engine.schedule_snapshot(&env.owner, &snapshot_time);
        assert_eq!(env.engine.get_next_snapshots().len(), 1);

        env.engine.unschedule_snapshot_unoptimized(&env.owner, &snapshot_time);

        assert_unscheduled_event(&env.env, &env.owner, snapshot_time);
        assert_eq!(env.engine.get_next_snapshots().len(), 0);
    }

    /// From CMTAT's copy of the suite — see the module doc comment.
    #[test]
    fn can_remove_a_random_snapshot_with_the_snapshoter_role() {
        let (env, now) = setup();
        let t1 = now + 10;
        let t2 = now + 15;
        let t3 = now + 20;
        let t4 = now + 25;
        let t5 = now + 30;
        env.engine.schedule_snapshot(&env.owner, &t1);
        env.engine.schedule_snapshot(&env.owner, &t2);
        env.engine.schedule_snapshot(&env.owner, &t3);
        env.engine.schedule_snapshot(&env.owner, &t4);
        env.engine.schedule_snapshot(&env.owner, &t5);
        assert_eq!(env.engine.get_next_snapshots().len(), 5);

        env.engine.unschedule_snapshot_unoptimized(&env.owner, &t3);

        let snapshots = env.engine.get_next_snapshots();
        assert_eq!(snapshots.len(), 4);
        let want = [t1, t2, t4, t5];
        for (i, t) in want.iter().enumerate() {
            assert_eq!(snapshots.get(i as u32).unwrap(), *t);
        }
    }

    #[test]
    fn revert_if_no_snapshot() {
        let (env, now) = setup();
        assert_eq!(env.engine.get_next_snapshots().len(), 0);
        let snapshot_time = now + 60;

        assert_err!(
            env.engine.try_unschedule_snapshot_unoptimized(&env.owner, &snapshot_time),
            EngineError::SnapshotNotFound
        );
        assert_eq!(env.engine.get_next_snapshots().len(), 0);
    }

    /// Calls `unschedule_last_snapshot`, as the reference does — see the module
    /// doc comment.
    #[test]
    fn test_cannot_unschedule_a_snapshot_in_the_past() {
        let (env, now) = setup();
        let snapshot_time = now - 60;

        assert_err!(
            env.engine.try_unschedule_last_snapshot(&env.owner, &snapshot_time),
            EngineError::SnapshotNotUnschedulable
        );
    }

    #[test]
    fn can_unschedule_a_snaphot_in_a_random_place() {
        let (env, now) = setup();
        let t1 = now + 10;
        let t2 = now + 15;
        let t3 = now + 20;
        let t4 = now + 25;
        let t5 = now + 30;
        let random = now + 17;
        env.engine.schedule_snapshot(&env.owner, &t1);
        env.engine.schedule_snapshot(&env.owner, &t2);
        env.engine.schedule_snapshot(&env.owner, &t3);
        env.engine.schedule_snapshot(&env.owner, &t4);
        env.engine.schedule_snapshot(&env.owner, &t5);
        env.engine.schedule_snapshot_not_optimized(&env.owner, &random);

        let before = env.engine.get_next_snapshots();
        assert_eq!(before.len(), 6);
        let want_before = [t1, t2, random, t3, t4, t5];
        for (i, t) in want_before.iter().enumerate() {
            assert_eq!(before.get(i as u32).unwrap(), *t);
        }

        env.engine.unschedule_snapshot_unoptimized(&env.owner, &random);

        let after = env.engine.get_next_snapshots();
        assert_eq!(after.len(), 5);
        let want_after = [t1, t2, t3, t4, t5];
        for (i, t) in want_after.iter().enumerate() {
            assert_eq!(after.get(i as u32).unwrap(), *t);
        }
    }

    #[test]
    fn can_schedule_a_snaphot_after_an_unschedule() {
        let (env, now) = setup();
        let t1 = now + 10;
        let t2 = now + 15;
        let t3 = now + 20;
        let t4 = now + 25;
        let t5 = now + 30;
        let t6 = now + 40;
        env.engine.schedule_snapshot(&env.owner, &t1);
        env.engine.schedule_snapshot(&env.owner, &t2);
        env.engine.schedule_snapshot(&env.owner, &t3);
        env.engine.schedule_snapshot(&env.owner, &t4);
        env.engine.schedule_snapshot(&env.owner, &t5);
        assert_eq!(env.engine.get_next_snapshots().len(), 5);

        env.engine.unschedule_snapshot_unoptimized(&env.owner, &t2);
        assert_eq!(env.engine.get_next_snapshots().len(), 4);

        env.engine.schedule_snapshot(&env.owner, &t6);

        let snapshots = env.engine.get_next_snapshots();
        assert_eq!(snapshots.len(), 5);
        let want = [t1, t3, t4, t5, t6];
        for (i, t) in want.iter().enumerate() {
            assert_eq!(snapshots.get(i as u32).unwrap(), *t);
        }
    }

    #[test]
    fn reverts_when_calling_from_non_admin() {
        let (env, now) = setup();
        let snapshot_time = now + 60;
        env.engine.schedule_snapshot(&env.owner, &snapshot_time);
        assert_eq!(env.engine.get_next_snapshots().len(), 1);

        assert_err!(
            env.engine.try_unschedule_snapshot_unoptimized(&env.alice, &snapshot_time),
            EngineError::Unauthorised
        );
        assert_eq!(env.engine.get_next_snapshots().len(), 1);
    }
}

// ===========================================================================
// context('Snapshot unscheduling')
// ===========================================================================
// beforeEach: `this.snapshotTime = currentTime + 60`, scheduled.

mod unscheduling {
    use super::*;

    #[test]
    fn can_unschedule_a_snapshot_with_the_snapshoter_role_and_emits_a_snapshot_unschedule_event() {
        let (env, now) = setup();
        let snapshot_time = now + 60;
        env.engine.schedule_snapshot(&env.owner, &snapshot_time);

        env.engine.unschedule_last_snapshot(&env.owner, &snapshot_time);

        assert_unscheduled_event(&env.env, &env.owner, snapshot_time);
        assert_eq!(env.engine.get_next_snapshots().len(), 0);
    }

    #[test]
    fn reverts_when_calling_from_non_admin() {
        let (env, now) = setup();
        let snapshot_time = now + 60;
        env.engine.schedule_snapshot(&env.owner, &snapshot_time);

        assert_err!(
            env.engine.try_unschedule_last_snapshot(&env.alice, &snapshot_time),
            EngineError::Unauthorised
        );
    }

    #[test]
    fn reverts_if_no_snapshot_is_scheduled() {
        let (env, now) = setup();
        let snapshot_time = now + 60;
        env.engine.schedule_snapshot(&env.owner, &snapshot_time);
        env.engine.unschedule_last_snapshot(&env.owner, &snapshot_time);
        let other = now + 90;

        assert_err!(
            env.engine.try_unschedule_last_snapshot(&env.owner, &other),
            EngineError::NoSnapshotScheduled
        );
    }

    #[test]
    fn reverts_when_snapshot_is_not_found() {
        let (env, now) = setup();
        let snapshot_time = now + 60;
        env.engine.schedule_snapshot(&env.owner, &snapshot_time);
        let other = now + 90;

        assert_err!(
            env.engine.try_unschedule_last_snapshot(&env.owner, &other),
            EngineError::SnapshotNotFound
        );
    }

    #[test]
    fn reverts_when_snapshot_has_been_processed() {
        let (env, now) = setup();
        let snapshot_time = now + 60;
        env.engine.schedule_snapshot(&env.owner, &snapshot_time);

        let processed = now - 60;
        assert_err!(
            env.engine.try_unschedule_last_snapshot(&env.owner, &processed),
            EngineError::SnapshotNotUnschedulable
        );
    }
}
