//! Ported from `CMTA/SnapshotEngine`
//! `test/ERC20SnapshotModuleCommon/ERC20SnapshotModuleCommonScheduling.js`
//! at `v0.5.0` (`aa08935`). MPL-2.0.
//! https://github.com/CMTA/SnapshotEngine
//!
//! Reference structure: two `context` blocks, `Snapshot scheduling` and
//! `Snapshot scheduling NotOptimized`, reproduced here as the `scheduling` and
//! `scheduling_not_optimized` `mod`s rather than section headers — three test
//! names collide across the two contexts, as in
//! `erc20_base_module_common.rs`'s `transfer`/`transfer_from` split.
//!
//! # Address mapping
//!
//! `this.admin` -> `owner` (with no role provider the owner holds every
//! role, including `SNAPSHOOTER_ROLE`). `this.address1` -> `alice`, used only
//! as an arbitrary non-admin caller.
//!
//! # `SnapshotSchedule(0, time)` -> `SnapshotScheduled { old_time: None, .. }`
//!
//! The reference's event carries `oldTime = 0` as the "this is a fresh
//! schedule, not a reschedule" sentinel. The snapshot engine uses `Option<u64>`
//! instead of a magic zero, matching this project's convention of an explicit
//! "unset" (`terms()`'s `Option<Document>`) rather than a per-type sentinel.
//!
//! # Where this port deliberately differs
//!
//! - **No per-role revert code and no `ownable-2step` variant.** The
//!   reference's `expectUnauthorizedSnapshotAdmin` helper branches on
//!   `AccessControlUnauthorizedAccount(caller, SNAPSHOOTER_ROLE)`; this
//!   contract has one [`Error::Unauthorised`] regardless of which role was
//!   missing, matching every other port's precedent.
//! - **A non-zero ledger baseline.** `TestEnv::default()`'s clock starts at
//!   timestamp 0, where the reference's `time.latest()` is a real, already
//!   non-zero chain time. [`setup`] advances the clock first so the "in the
//!   past" tests can subtract from `now` without underflowing `u64`.
//! - **`SnapshotEngine_SnapshotTimestampBeforeLastSnapshot` collapses to
//!   [`EngineError::SnapshotTimeNotOrdered`]** (16202), the same code item 16's
//!   two rescheduling bounds use. `reverts_when_trying_to_schedule_a_snapshot_before_the_last_snapshot`
//!   loses no detection from this on its own (there is only one bound to
//!   violate on the schedule path); `snapshot_rescheduling.rs`'s module doc
//!   comment covers the two-bound case where the collapse costs something and
//!   how the ports compensate.

#![allow(unused_imports)]

use soroban_sdk::{
    testutils::{Address as _, Ledger as _},
    Address, Env, Map, Symbol, TryFromVal, Val,
};

use cmtat_token::Error;
use snapshot_engine::Error as EngineError;

use crate::assert_err;
use crate::common::{last_event, topic_symbol, TestEnv};

/// `this.currentTime = await time.latest()`, adapted: `TestEnv::default()`'s
/// ledger starts at timestamp 0, so this advances first to a safe non-zero
/// baseline before returning it.
fn setup() -> (TestEnv, u64) {
    let env = TestEnv::default();
    env.advance_time(1_000_000);
    let now = env.env.ledger().timestamp();
    (env, now)
}

/// `["snapshot_scheduled", caller]`, data `{ old_time, new_time }` — see
/// `contracts/snapshot-engine/src/lib.rs`.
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
// context('Snapshot scheduling')
// ===========================================================================

mod scheduling {
    use super::*;

    #[test]
    fn can_schedule_a_snapshot_with_the_snapshoter_role() {
        let (env, now) = setup();
        let snapshot_time = now + 60;

        env.engine.schedule_snapshot(&env.owner, &snapshot_time);

        // Assert the event before any further call — `Events::all()` reports
        // only the last invocation's events, and `get_next_snapshots` below
        // is itself an invocation.
        assert_scheduled_event(&env.env, &env.owner, None, snapshot_time);
        let snapshots = env.engine.get_next_snapshots();
        assert_eq!(snapshots.len(), 1);
        assert_eq!(snapshots.get(0).unwrap(), snapshot_time);
    }

    #[test]
    fn reverts_when_calling_from_non_admin() {
        let (env, now) = setup();
        let snapshot_time = now + 60;

        assert_err!(
            env.engine.try_schedule_snapshot(&env.alice, &snapshot_time),
            EngineError::Unauthorised
        );
    }

    #[test]
    fn reverts_when_trying_to_schedule_a_snapshot_before_the_last_snapshot() {
        let (env, now) = setup();
        let snapshot_time = now + 120;
        env.engine.schedule_snapshot(&env.owner, &snapshot_time);

        let invalid = snapshot_time - 60;
        assert_err!(
            env.engine.try_schedule_snapshot(&env.owner, &invalid),
            EngineError::SnapshotTimeNotOrdered
        );
    }

    #[test]
    fn reverts_when_trying_to_schedule_a_snapshot_in_the_past() {
        let (env, now) = setup();
        let snapshot_time = now - 60;

        assert_err!(
            env.engine.try_schedule_snapshot(&env.owner, &snapshot_time),
            EngineError::SnapshotTimeInPast
        );
    }

    #[test]
    fn reverts_when_trying_to_schedule_a_snapshot_with_the_same_time_twice() {
        let (env, now) = setup();
        let snapshot_time = now + 60;
        env.engine.schedule_snapshot(&env.owner, &snapshot_time);

        assert_err!(
            env.engine.try_schedule_snapshot(&env.owner, &snapshot_time),
            EngineError::SnapshotAlreadyExists
        );
        let snapshots = env.engine.get_next_snapshots();
        assert_eq!(snapshots.len(), 1);
        assert_eq!(snapshots.get(0).unwrap(), snapshot_time);
    }
}

// ===========================================================================
// context('Snapshot scheduling NotOptimized')
// ===========================================================================

mod scheduling_not_optimized {
    use super::*;

    #[test]
    fn can_schedule_a_snapshot_in_the_first_place_with_the_snapshoter_role() {
        let (env, now) = setup();
        let first = now + 100;
        let second = now + 200;
        let third = now + 15;
        env.engine.schedule_snapshot(&env.owner, &first);
        env.engine.schedule_snapshot(&env.owner, &second);

        env.engine.schedule_snapshot_not_optimized(&env.owner, &third);

        let snapshots = env.engine.get_next_snapshots();
        assert_eq!(snapshots.len(), 3);
        assert_eq!(snapshots.get(0).unwrap(), third);
    }

    #[test]
    fn can_schedule_a_snaphot_in_a_random_place() {
        let (env, now) = setup();
        let first = now + 10;
        let second = now + 15;
        let third = now + 20;
        let fourth = now + 25;
        let fifth = now + 30;
        let random = now + 17; // third position
        env.engine.schedule_snapshot(&env.owner, &first);
        env.engine.schedule_snapshot(&env.owner, &second);
        env.engine.schedule_snapshot(&env.owner, &third);
        env.engine.schedule_snapshot(&env.owner, &fourth);
        env.engine.schedule_snapshot(&env.owner, &fifth);

        env.engine.schedule_snapshot_not_optimized(&env.owner, &random);

        let snapshots = env.engine.get_next_snapshots();
        assert_eq!(snapshots.len(), 6);
        let want = [first, second, random, third, fourth, fifth];
        for (i, t) in want.iter().enumerate() {
            assert_eq!(snapshots.get(i as u32).unwrap(), *t);
        }
    }

    #[test]
    fn schedule_a_snapshot_which_will_be_in_the_last_position() {
        let (env, now) = setup();
        let snapshot_time = now + 60;

        env.engine.schedule_snapshot_not_optimized(&env.owner, &snapshot_time);

        assert_scheduled_event(&env.env, &env.owner, None, snapshot_time);
        let snapshots = env.engine.get_next_snapshots();
        assert_eq!(snapshots.len(), 1);
    }

    #[test]
    fn reverts_when_calling_from_non_admin() {
        let (env, now) = setup();
        let snapshot_time = now + 60;

        assert_err!(
            env.engine.try_schedule_snapshot_not_optimized(&env.alice, &snapshot_time),
            EngineError::Unauthorised
        );
    }

    #[test]
    fn reverts_when_trying_to_schedule_a_snapshot_in_the_past() {
        let (env, now) = setup();
        let snapshot_time = now - 60;

        assert_err!(
            env.engine.try_schedule_snapshot_not_optimized(&env.owner, &snapshot_time),
            EngineError::SnapshotTimeInPast
        );
    }

    #[test]
    fn reverts_when_trying_to_schedule_a_snapshot_with_the_same_time_twice() {
        let (env, now) = setup();
        let first = now + 10;
        let second = now + 100;
        env.engine.schedule_snapshot(&env.owner, &first);
        env.engine.schedule_snapshot(&env.owner, &second);

        assert_err!(
            env.engine.try_schedule_snapshot_not_optimized(&env.owner, &first),
            EngineError::SnapshotAlreadyExists
        );
        let snapshots = env.engine.get_next_snapshots();
        assert_eq!(snapshots.len(), 2);
        assert_eq!(snapshots.get(0).unwrap(), first);
        assert_eq!(snapshots.get(1).unwrap(), second);
    }
}
