//! Ported from `CMTA/SnapshotEngine`
//! `test/ERC20SnapshotModuleCommon/ERC20SnapshotModuleCommonGetNextSnapshot.js`
//! at `v0.5.0` (`aa08935`). MPL-2.0.
//! https://github.com/CMTA/SnapshotEngine
//!
//! Reference structure: one `context` block, `Snapshot scheduling` (the JS
//! file's own name for it, not this project's `snapshot_scheduling.rs`).
//!
//! # A fourth test, from a different file
//!
//! `SnapshotEngine`'s own copy of this file has exactly the three tests
//! below. The fourth, `test_can_return_the_right_address_if_set`, is
//! **not from this file** — it is `CMTA/CMTAT`'s copy of the same suite,
//! `test/common/SnapshotModuleCommon/SnapshotModuleCommonGetNextSnapshot.js`
//! at `v3.3.0-rc3`, which adds one test asserting the token's own
//! `snapshotEngine()` address accessor. Included, and skipped as the reference
//! skips it: see the test's own doc comment.
//!
//! # Address mapping and a deterministic replacement for time drift
//!
//! `this.admin` -> `owner`. The reference's "some snapshots in the past"
//! tests use `time.increase(N)` against Hardhat's real, slightly-drifting
//! auto-mine clock, which is why CMTA's own copy of this file replaced it with
//! `time.increaseTo` for determinism. `TestEnv::advance_time` is already
//! exact, so both tests here use round offsets rather than either version's
//! literal seconds — the property under test (only `time > now` slots come
//! back) is what matters, not the specific numbers.

#![allow(unused_imports)]

use soroban_sdk::testutils::{Address as _, Ledger as _};

use crate::common::TestEnv;

fn setup() -> (TestEnv, u64) {
    let env = TestEnv::default();
    env.advance_time(1_000_000);
    let now = env.env.ledger().timestamp();
    (env, now)
}

// ===========================================================================
// context('Snapshot scheduling')
// ===========================================================================

#[test]
fn test_can_get_all_next_snapshots() {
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

    let want = [t1, t2, t3, t4, t5];

    let next = env.engine.get_next_snapshots();
    assert_eq!(next.len(), 5);
    for (i, t) in want.iter().enumerate() {
        assert_eq!(next.get(i as u32).unwrap(), *t);
    }

    let all = env.engine.get_all_snapshots();
    assert_eq!(all.len(), 5);
    for (i, t) in want.iter().enumerate() {
        assert_eq!(all.get(i as u32).unwrap(), *t);
    }
}

#[test]
fn test_can_return_empty_array_if_all_snapshots_are_in_the_past() {
    let (env, now) = setup();
    let t1 = now + 4;
    let t2 = now + 5;
    let t3 = now + 6;
    env.engine.schedule_snapshot(&env.owner, &t1);
    env.engine.schedule_snapshot(&env.owner, &t2);
    env.engine.schedule_snapshot(&env.owner, &t3);

    env.advance_time(7); // past t3

    assert_eq!(env.engine.get_next_snapshots().len(), 0);
}

#[test]
fn test_can_return_only_future_snapshots_if_some_snapshots_are_in_the_past() {
    let (env, now) = setup();
    let t1 = now + 4;
    let t2 = now + 20;
    let t3 = now + 300;
    env.engine.schedule_snapshot(&env.owner, &t1);
    env.advance_time(5); // past t1, before t2

    env.engine.schedule_snapshot(&env.owner, &t2);
    env.engine.schedule_snapshot(&env.owner, &t3);

    let next = env.engine.get_next_snapshots();
    assert_eq!(next.len(), 2);
    assert_eq!(next.get(0).unwrap(), t2);
    assert_eq!(next.get(1).unwrap(), t3);
}

/// `testCanReturnTheRightAddressIfSet` (`CMTA/CMTAT`'s copy of this file, not
/// `SnapshotEngine`'s — see the module doc comment). Asserts the token's own
/// `snapshotEngine()` address accessor. The reference runs it only when the
/// engine was set at deployment (`if (!this.definedAtDeployment) this.skip()`),
/// which none of its snapshot deployments does; ours is attached by a later
/// `set_snapshot_engine`, so it is skipped here for the same reason, as
/// `validation_module_common.rs` skips its sibling. The body is the real
/// assertion against `snapshot_engine`.
#[test]
#[ignore = "platform: the reference runs this only when the engine is set at deployment \
            (definedAtDeployment); ours is attached by a later set_snapshot_engine"]
fn test_can_return_the_right_address_if_set() {
    let (env, _) = setup();
    assert_eq!(env.token.snapshot_engine(), Some(env.engine_address.clone()));
}
