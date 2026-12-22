//! Ported from `CMTA/SnapshotEngine`
//! `test/ERC20SnapshotModuleCommon/ERC20SnapshotModuleCommonExact.js`
//! at `v0.5.0` (`aa08935`). MPL-2.0.
//! https://github.com/CMTA/SnapshotEngine
//!
//! Reference structure: one `context` block, `Exact snapshot queries`.
//!
//! # Address mapping
//!
//! `this.address1` -> `alice`. `this.admin` -> `owner`.
//!
//! # `SnapshotEngine_SnapshotNotFound` -> `EngineError::SnapshotNotFound`
//!
//! Both `…Exact` reads share the registry's own not-found code (`errors.rs`'s
//! 7xx range) rather than a dedicated one — the same rejection
//! `snapshot_balance_of_exact`/`snapshot_total_supply_exact` raise when `time`
//! was never a scheduled snapshot.

#![allow(unused_imports)]

use snapshot_engine::Error as EngineError;
use soroban_sdk::{testutils::Ledger as _, MuxedAddress};

use cmtat_token::Error;

use crate::assert_err;
use crate::common::TestEnv;

struct Setup {
    env: TestEnv,
    snapshot_time: u64,
    non_scheduled_time: u64,
}

fn setup() -> Setup {
    let env = TestEnv::default();
    env.advance_time(1_000_000);
    let current_time = env.env.ledger().timestamp();
    // Keep enough margin to avoid same-block "scheduled in the past" edge cases.
    let snapshot_time = current_time + 30;
    let non_scheduled_time = current_time + 31;
    Setup { env, snapshot_time, non_scheduled_time }
}

#[test]
fn snapshot_exists_returns_true_only_for_exact_scheduled_times() {
    let Setup { env, snapshot_time, non_scheduled_time } = setup();
    env.engine.schedule_snapshot(&env.owner, &snapshot_time);

    assert!(env.engine.snapshot_exists(&snapshot_time));
    assert!(!env.engine.snapshot_exists(&non_scheduled_time));
}

#[test]
fn exact_queries_revert_for_non_scheduled_timestamps() {
    let Setup { env, snapshot_time, non_scheduled_time } = setup();
    env.engine.schedule_snapshot(&env.owner, &snapshot_time);

    assert_err!(
        env.engine.try_snapshot_balance_of_exact(&non_scheduled_time, &env.alice),
        EngineError::SnapshotNotFound
    );
    assert_err!(
        env.engine.try_snapshot_total_supply_exact(&non_scheduled_time),
        EngineError::SnapshotNotFound
    );
}

#[test]
fn exact_queries_match_legacy_queries_for_scheduled_timestamps() {
    let Setup { env, snapshot_time, .. } = setup();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.engine.schedule_snapshot(&env.owner, &snapshot_time);
    env.advance_time(10);
    env.token.mint(&to, &50, &env.owner);

    let legacy_balance = env.engine.snapshot_balance_of(&snapshot_time, &env.alice);
    let exact_balance = env.engine.snapshot_balance_of_exact(&snapshot_time, &env.alice);
    assert_eq!(exact_balance, legacy_balance);

    let legacy_total_supply = env.engine.snapshot_total_supply(&snapshot_time);
    let exact_total_supply = env.engine.snapshot_total_supply_exact(&snapshot_time);
    assert_eq!(exact_total_supply, legacy_total_supply);
}
