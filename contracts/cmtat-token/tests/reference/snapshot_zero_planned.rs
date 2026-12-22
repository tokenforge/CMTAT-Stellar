//! Ported from `CMTA/SnapshotEngine`
//! `test/ERC20SnapshotModuleCommon/global/ERC20SnapshotModuleZeroPlannedSnapshot.js`
//! at `v0.5.0` (`aa08935`). MPL-2.0.
//! https://github.com/CMTA/SnapshotEngine
//!
//! Reference structure: one `context` block, `zeroPlannedSnapshotTest`,
//! nesting `context('Before any snapshot')`. One test, so no nested `mod` is
//! needed to avoid a name collision.
//!
//! # Address mapping
//!
//! `this.address1/2/3` -> `alice`, `bob`, `outsider`: three ordinary holders.
//! `outsider`'s role-provider meaning (`common/mod.rs`) does not apply here —
//! it is used only as a third address to hold a balance, matching the
//! reference's own use of a plain third signer. `this.admin` -> `owner`.

#![allow(unused_imports)]

use soroban_sdk::{testutils::Ledger as _, MuxedAddress};

use crate::common::TestEnv;

const ADDRESS1_INITIAL_MINT: i128 = 31;
const ADDRESS2_INITIAL_MINT: i128 = 32;
const ADDRESS3_INITIAL_MINT: i128 = 33;
const TOTAL_SUPPLY_INITIAL_MINT: i128 = 96;

#[test]
fn test_can_get_balance_address_and_total_supply() {
    let env = TestEnv::default();
    let to1: MuxedAddress = env.alice.clone().into();
    let to2: MuxedAddress = env.bob.clone().into();
    let to3: MuxedAddress = env.outsider.clone().into();
    env.token.mint(&to1, &ADDRESS1_INITIAL_MINT, &env.owner);
    env.token.mint(&to2, &ADDRESS2_INITIAL_MINT, &env.owner);
    env.token.mint(&to3, &ADDRESS3_INITIAL_MINT, &env.owner);

    // No snapshot is scheduled: every read falls through to the current
    // value.
    let now = env.env.ledger().timestamp();
    assert_eq!(env.engine.snapshot_total_supply(&now), TOTAL_SUPPLY_INITIAL_MINT);
    assert_eq!(env.engine.snapshot_balance_of(&now, &env.alice), ADDRESS1_INITIAL_MINT);
    assert_eq!(env.engine.snapshot_balance_of(&now, &env.bob), ADDRESS2_INITIAL_MINT);
    assert_eq!(env.engine.snapshot_balance_of(&now, &env.outsider), ADDRESS3_INITIAL_MINT);
    let (bal, supply) = env.engine.snapshot_info(&now, &env.alice);
    assert_eq!(bal, ADDRESS1_INITIAL_MINT);
    assert_eq!(supply, TOTAL_SUPPLY_INITIAL_MINT);
}
