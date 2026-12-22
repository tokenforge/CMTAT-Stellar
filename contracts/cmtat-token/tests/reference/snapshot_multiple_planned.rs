//! Ported from `CMTA/SnapshotEngine`
//! `test/ERC20SnapshotModuleCommon/global/ERC20SnapshotModuleMultiplePlannedTest.js`
//! at `v0.5.0` (`aa08935`). MPL-2.0.
//! https://github.com/CMTA/SnapshotEngine
//!
//! Reference structure: one `context` block, `SnapshotMultiplePlannedTest`.
//!
//! # Address mapping
//!
//! `this.address1/2/3` -> `alice`, `bob`, `outsider` (`snapshot_zero_planned.rs`'s
//! header explains the `outsider` reuse). `this.admin` -> `owner`.
//!
//! # A non-zero ledger baseline
//!
//! `beforeSnapshotTime = currentTime - 60` needs `currentTime >= 60`, and
//! `TestEnv::default()`'s clock starts at 0 (`snapshot_scheduling.rs`'s
//! header covers this same adaptation). [`setup`] advances the clock first.

#![allow(unused_imports)]

use soroban_sdk::{testutils::Ledger as _, MuxedAddress};

use crate::common::TestEnv;

const ADDRESS1_INITIAL_MINT: i128 = 31;
const ADDRESS2_INITIAL_MINT: i128 = 32;
const ADDRESS3_INITIAL_MINT: i128 = 33;
const TOTAL_SUPPLY_INITIAL_MINT: i128 = 96;
const FIRST_SNAPSHOT_INTERVAL: u64 = 4;
const SECOND_SNAPSHOT_INTERVAL: u64 = 10;
const THIRD_SNAPSHOT_INTERVAL: u64 = 20;
const TRANSFER_AMOUNT_1: i128 = 20;
const TRANSFER_AMOUNT_2: i128 = 10;
const TRANSFER_AMOUNT_3: i128 = 5;

struct Setup {
    env: TestEnv,
    before_snapshot_time: u64,
    snapshot_time1: u64,
    snapshot_time2: u64,
    snapshot_time3: u64,
}

fn setup() -> Setup {
    let env = TestEnv::default();
    env.advance_time(1_000_000);

    let to1: MuxedAddress = env.alice.clone().into();
    let to2: MuxedAddress = env.bob.clone().into();
    let to3: MuxedAddress = env.outsider.clone().into();
    env.token.mint(&to1, &ADDRESS1_INITIAL_MINT, &env.owner);
    env.token.mint(&to2, &ADDRESS2_INITIAL_MINT, &env.owner);
    env.token.mint(&to3, &ADDRESS3_INITIAL_MINT, &env.owner);

    let current_time = env.env.ledger().timestamp();
    let before_snapshot_time = current_time - 60;
    let snapshot_time1 = current_time + FIRST_SNAPSHOT_INTERVAL;
    let snapshot_time2 = current_time + SECOND_SNAPSHOT_INTERVAL;
    let snapshot_time3 = current_time + THIRD_SNAPSHOT_INTERVAL;
    env.engine.schedule_snapshot(&env.owner, &snapshot_time1);
    env.engine.schedule_snapshot(&env.owner, &snapshot_time2);
    env.engine.schedule_snapshot(&env.owner, &snapshot_time3);
    env.advance_time(FIRST_SNAPSHOT_INTERVAL + 1); // past the first snapshot only

    Setup { env, before_snapshot_time, snapshot_time1, snapshot_time2, snapshot_time3 }
}

fn assert_snapshot(env: &TestEnv, time: u64, total_supply: i128, a1: i128, a2: i128, a3: i128) {
    assert_eq!(env.engine.snapshot_total_supply(&time), total_supply);
    for (who, expected) in [(&env.alice, a1), (&env.bob, a2), (&env.outsider, a3)] {
        assert_eq!(env.engine.snapshot_balance_of(&time, who), expected);
        // The JS `checkSnapshot` asserts `snapshotInfo` alongside the two
        // single reads at *every* check, not once per file
        // (`ERC20SnapshotModuleUtils.js`), and so does this port, so the
        // combined read agrees with its two halves at every boundary.
        // `snapshotInfoBatch` stays out: it is not carried.
        assert_eq!(env.engine.snapshot_info(&time, who), (expected, total_supply));
    }
}

#[test]
fn test_can_transfer_tokens_after_first_snapshot() {
    let Setup { env, before_snapshot_time, snapshot_time1, .. } = setup();
    assert_snapshot(
        &env,
        env.env.ledger().timestamp(),
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );

    let to_bob: MuxedAddress = env.bob.clone().into();
    env.token.transfer(&env.alice, &to_bob, &TRANSFER_AMOUNT_1);

    // Before any activity, and at the first snapshot: unaffected.
    assert_snapshot(
        &env,
        before_snapshot_time,
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );
    assert_snapshot(
        &env,
        snapshot_time1,
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );
    // Now.
    assert_snapshot(
        &env,
        env.env.ledger().timestamp(),
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT - TRANSFER_AMOUNT_1,
        ADDRESS2_INITIAL_MINT + TRANSFER_AMOUNT_1,
        ADDRESS3_INITIAL_MINT,
    );
}

#[test]
fn test_can_transfer_after_second_snapshot() {
    let Setup { env, before_snapshot_time, snapshot_time1, snapshot_time2, .. } = setup();
    env.advance_time(SECOND_SNAPSHOT_INTERVAL - FIRST_SNAPSHOT_INTERVAL); // past the second

    // No transfer performed since the minting.
    assert_snapshot(
        &env,
        env.env.ledger().timestamp(),
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );

    let to_bob: MuxedAddress = env.bob.clone().into();
    env.token.transfer(&env.alice, &to_bob, &TRANSFER_AMOUNT_1);

    assert_snapshot(
        &env,
        before_snapshot_time,
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );
    assert_snapshot(
        &env,
        snapshot_time1,
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );
    assert_snapshot(
        &env,
        snapshot_time2,
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );
    assert_snapshot(
        &env,
        env.env.ledger().timestamp(),
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT - TRANSFER_AMOUNT_1,
        ADDRESS2_INITIAL_MINT + TRANSFER_AMOUNT_1,
        ADDRESS3_INITIAL_MINT,
    );
    assert_eq!(env.engine.get_next_snapshots().len(), 1); // only the third remains pending
}

#[test]
fn test_can_transfer_after_third_snapshot() {
    let Setup { env, before_snapshot_time, snapshot_time1, snapshot_time2, snapshot_time3 } =
        setup();
    env.advance_time(THIRD_SNAPSHOT_INTERVAL - FIRST_SNAPSHOT_INTERVAL); // past all three

    assert_snapshot(
        &env,
        env.env.ledger().timestamp(),
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );

    let to_bob: MuxedAddress = env.bob.clone().into();
    env.token.transfer(&env.alice, &to_bob, &TRANSFER_AMOUNT_1);

    assert_snapshot(
        &env,
        before_snapshot_time,
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );
    assert_snapshot(
        &env,
        snapshot_time1,
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );
    assert_snapshot(
        &env,
        snapshot_time2,
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );
    assert_snapshot(
        &env,
        snapshot_time3,
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );
    assert_snapshot(
        &env,
        env.env.ledger().timestamp(),
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT - TRANSFER_AMOUNT_1,
        ADDRESS2_INITIAL_MINT + TRANSFER_AMOUNT_1,
        ADDRESS3_INITIAL_MINT,
    );
    assert_eq!(env.engine.get_next_snapshots().len(), 0);
}

#[test]
fn test_can_transfer_tokens_multiple_times() {
    let Setup { env, before_snapshot_time, snapshot_time1, snapshot_time2, snapshot_time3 } =
        setup();
    assert_snapshot(
        &env,
        env.env.ledger().timestamp(),
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );

    // ---- First transfer: alice -> bob, past only the first snapshot ----
    let to_bob: MuxedAddress = env.bob.clone().into();
    env.token.transfer(&env.alice, &to_bob, &TRANSFER_AMOUNT_1);

    let a1_after_one = ADDRESS1_INITIAL_MINT - TRANSFER_AMOUNT_1;
    let a2_after_one = ADDRESS2_INITIAL_MINT + TRANSFER_AMOUNT_1;

    assert_snapshot(
        &env,
        before_snapshot_time,
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );
    assert_snapshot(
        &env,
        snapshot_time1,
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );
    // No entry yet covers `snapshot_time2` — it falls through to current.
    assert_snapshot(
        &env,
        snapshot_time2,
        TOTAL_SUPPLY_INITIAL_MINT,
        a1_after_one,
        a2_after_one,
        ADDRESS3_INITIAL_MINT,
    );
    assert_snapshot(
        &env,
        env.env.ledger().timestamp(),
        TOTAL_SUPPLY_INITIAL_MINT,
        a1_after_one,
        a2_after_one,
        ADDRESS3_INITIAL_MINT,
    );
    assert_eq!(env.engine.get_next_snapshots().len(), 2); // the second and third remain pending

    // ---- Second transfer: bob -> alice, past the second snapshot too ----
    env.advance_time(SECOND_SNAPSHOT_INTERVAL - FIRST_SNAPSHOT_INTERVAL);
    let to_alice: MuxedAddress = env.alice.clone().into();
    env.token.transfer(&env.bob, &to_alice, &TRANSFER_AMOUNT_2);

    let a1_after_two = a1_after_one + TRANSFER_AMOUNT_2;
    let a2_after_two = a2_after_one - TRANSFER_AMOUNT_2;

    assert_snapshot(
        &env,
        before_snapshot_time,
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );
    assert_snapshot(
        &env,
        snapshot_time1,
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );
    assert_snapshot(
        &env,
        snapshot_time2,
        TOTAL_SUPPLY_INITIAL_MINT,
        a1_after_one,
        a2_after_one,
        ADDRESS3_INITIAL_MINT,
    );
    assert_snapshot(
        &env,
        env.env.ledger().timestamp(),
        TOTAL_SUPPLY_INITIAL_MINT,
        a1_after_two,
        a2_after_two,
        ADDRESS3_INITIAL_MINT,
    );
    assert_eq!(env.engine.get_next_snapshots().len(), 1); // only the third remains pending

    // ---- Third transfer: alice -> bob, past the third snapshot too ----
    env.advance_time(THIRD_SNAPSHOT_INTERVAL - FIRST_SNAPSHOT_INTERVAL);
    env.token.transfer(&env.alice, &to_bob, &TRANSFER_AMOUNT_3);

    let a1_after_three = a1_after_two - TRANSFER_AMOUNT_3;
    let a2_after_three = a2_after_two + TRANSFER_AMOUNT_3;

    assert_snapshot(
        &env,
        before_snapshot_time,
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );
    assert_snapshot(
        &env,
        snapshot_time1,
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );
    assert_snapshot(
        &env,
        snapshot_time2,
        TOTAL_SUPPLY_INITIAL_MINT,
        a1_after_one,
        a2_after_one,
        ADDRESS3_INITIAL_MINT,
    );
    assert_snapshot(
        &env,
        snapshot_time3,
        TOTAL_SUPPLY_INITIAL_MINT,
        a1_after_two,
        a2_after_two,
        ADDRESS3_INITIAL_MINT,
    );
    assert_snapshot(
        &env,
        env.env.ledger().timestamp(),
        TOTAL_SUPPLY_INITIAL_MINT,
        a1_after_three,
        a2_after_three,
        ADDRESS3_INITIAL_MINT,
    );
    assert_eq!(env.engine.get_next_snapshots().len(), 0);
}
