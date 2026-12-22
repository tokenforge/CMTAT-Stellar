//! Ported from `CMTA/SnapshotEngine`
//! `test/ERC20SnapshotModuleCommon/global/ERC20SnapshotModuleOnePlannedSnapshotTest.js`
//! at `v0.5.0` (`aa08935`). MPL-2.0.
//! https://github.com/CMTA/SnapshotEngine
//!
//! Reference structure: one `context` block, `OnePlannedSnapshotTest`.
//!
//! # Address mapping
//!
//! `this.address1/2/3` -> `alice`, `bob`, `outsider`: three ordinary holders
//! (`snapshot_zero_planned.rs`'s header explains the `outsider` reuse).
//! `this.admin` -> `owner`.
//!
//! # `burn` -> `issuer_burn`
//!
//! The reference's `cmtat.burn(account, value, reason)` is the issuer's
//! role-gated cancellation, not holder self-burn — `issuance.rs`'s
//! `issuer_burn` is its port (see that module's own header for why the name
//! differs; `sep41.rs`'s `burn` is holder-authorised and refuses an ordinary
//! holder in the reference setting).
//!
//! # Dropped: the commented-out `beforeSnapshotTime` assertions
//!
//! The reference itself comments these out in every test (`// await
//! checkSnapshot.call(this, this.beforeSnapshotTime, ...)`); nothing to port.

#![allow(unused_imports)]

use soroban_sdk::{testutils::Ledger as _, MuxedAddress};

use crate::common::TestEnv;

const ADDRESS1_INITIAL_MINT: i128 = 31;
const ADDRESS2_INITIAL_MINT: i128 = 32;
const ADDRESS3_INITIAL_MINT: i128 = 33;
const TOTAL_SUPPLY_INITIAL_MINT: i128 = 96;

struct Setup {
    env: TestEnv,
    snapshot_time: u64,
}

fn setup() -> Setup {
    let env = TestEnv::default();
    let to1: MuxedAddress = env.alice.clone().into();
    let to2: MuxedAddress = env.bob.clone().into();
    let to3: MuxedAddress = env.outsider.clone().into();
    env.token.mint(&to1, &ADDRESS1_INITIAL_MINT, &env.owner);
    env.token.mint(&to2, &ADDRESS2_INITIAL_MINT, &env.owner);
    env.token.mint(&to3, &ADDRESS3_INITIAL_MINT, &env.owner);

    let current_time = env.env.ledger().timestamp();
    let snapshot_time = current_time + 3;
    env.engine.schedule_snapshot(&env.owner, &snapshot_time);
    env.advance_time(10); // jump into the future, past the snapshot

    Setup { env, snapshot_time }
}

fn assert_snapshot(env: &TestEnv, time: u64, total_supply: i128, a1: i128, a2: i128, a3: i128) {
    assert_eq!(env.engine.snapshot_total_supply(&time), total_supply);
    for (who, expected) in [(&env.alice, a1), (&env.bob, a2), (&env.outsider, a3)] {
        assert_eq!(env.engine.snapshot_balance_of(&time, who), expected);
        // The JS `checkSnapshot` asserts `snapshotInfo` alongside the two
        // single reads at *every* check, not once per file
        // (`ERC20SnapshotModuleUtils.js`). Omitting it here would check the
        // combined read against its two halves at one boundary instead of all
        // of them. `snapshotInfoBatch` stays out — not carried (D-41).
        assert_eq!(env.engine.snapshot_info(&time, who), (expected, total_supply));
    }
}

#[test]
fn test_can_mint_tokens() {
    let Setup { env, snapshot_time } = setup();
    assert_snapshot(
        &env,
        env.env.ledger().timestamp(),
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );

    const MINT_AMOUNT: i128 = 20;
    let to1: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to1, &MINT_AMOUNT, &env.owner);

    // Value at the time of the snapshot: unaffected by the mint after it.
    assert_snapshot(
        &env,
        snapshot_time,
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );
    // Values now.
    assert_snapshot(
        &env,
        env.env.ledger().timestamp(),
        TOTAL_SUPPLY_INITIAL_MINT + MINT_AMOUNT,
        ADDRESS1_INITIAL_MINT + MINT_AMOUNT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );
    assert_eq!(env.engine.get_next_snapshots().len(), 0);
}

#[test]
fn test_can_burn_tokens() {
    let Setup { env, snapshot_time } = setup();
    assert_snapshot(
        &env,
        env.env.ledger().timestamp(),
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );

    const BURN_AMOUNT: i128 = 20;
    env.token.issuer_burn(&env.owner, &env.alice, &BURN_AMOUNT);

    assert_snapshot(
        &env,
        snapshot_time,
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );
    assert_snapshot(
        &env,
        env.env.ledger().timestamp(),
        TOTAL_SUPPLY_INITIAL_MINT - BURN_AMOUNT,
        ADDRESS1_INITIAL_MINT - BURN_AMOUNT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );
    assert_eq!(env.engine.get_next_snapshots().len(), 0);
}

#[test]
fn test_can_transfer_tokens() {
    let Setup { env, snapshot_time } = setup();
    assert_snapshot(
        &env,
        env.env.ledger().timestamp(),
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );

    const TRANSFER_AMOUNT: i128 = 20;
    let to_bob: MuxedAddress = env.bob.clone().into();
    env.token.transfer(&env.alice, &to_bob, &TRANSFER_AMOUNT);

    assert_snapshot(
        &env,
        snapshot_time,
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT,
        ADDRESS2_INITIAL_MINT,
        ADDRESS3_INITIAL_MINT,
    );
    assert_snapshot(
        &env,
        env.env.ledger().timestamp(),
        TOTAL_SUPPLY_INITIAL_MINT,
        ADDRESS1_INITIAL_MINT - TRANSFER_AMOUNT,
        ADDRESS2_INITIAL_MINT + TRANSFER_AMOUNT,
        ADDRESS3_INITIAL_MINT,
    );
    assert_eq!(env.engine.get_next_snapshots().len(), 0);
}
