//! Ported from CMTA/CMTAT `test/common/ValidationModule/ValidationModuleCommonCore.js`
//! at v3.3.0-rc3 (`658672f1`). MPL-2.0.
//! https://github.com/CMTA/CMTAT
//!
//! Reference structure: one `context` block, `ValidationCore test`.
//!
//! Address mapping, matching `validation_module_common.rs` and
//! `erc20_base_module_common.rs`'s own fixture: `address1` -> `alice` (31),
//! `address2` -> `bob` (32), `address3` -> `outsider` (33). No rule engine is
//! attached in any of these four tests — the reference's own fixture
//! (`test/standard/modules/ValidationModule/ValidationModule.test.js`) deploys
//! with none, and this `context`'s own `beforeEach` only re-mints the same
//! three balances when `this.erc1404` is set, which the Standard deployment
//! this suite ports is not.
//!
//! # No divergences
//!
//! All four tests exercise `can_transfer` with no rule engine configured,
//! which is a pure guard-chain question — no ERC-1404 code space, no zero
//! address, no allowance interaction. See `validation_module_common.rs`'s
//! module doc comment for the divergences this sibling file's tests hit; none
//! of them apply here.

#![allow(unused_imports)]

use soroban_sdk::MuxedAddress;

use crate::common::TestEnv;

/// Matches `validation_module_common.rs`'s own `mint_fixture` and
/// `erc20_base_module_common.rs`'s `mint_token_amounts_fixture` exactly.
fn mint_fixture(env: &TestEnv) {
    let to_alice: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to_alice, &31, &env.owner);
    let to_bob: MuxedAddress = env.bob.clone().into();
    env.token.mint(&to_bob, &32, &env.owner);
    let to_outsider: MuxedAddress = env.outsider.clone().into();
    env.token.mint(&to_outsider, &33, &env.owner);
}

#[test]
fn test_can_transfer_without_rule_engine() {
    let env = TestEnv::default();
    mint_fixture(&env);

    assert!(env.token.can_transfer(&env.alice, &env.bob, &10));
}

#[test]
fn test_can_detect_transfer_restriction_valid_transfer() {
    let env = TestEnv::default();
    mint_fixture(&env);

    assert!(env.token.can_transfer(&env.alice, &env.bob, &11));
}

/// Reference `testCanTransferAllowed`.
#[test]
fn test_can_transfer_allowed() {
    let env = TestEnv::default();
    mint_fixture(&env);
    const AMOUNT: i128 = 11;

    assert!(env.token.can_transfer(&env.alice, &env.bob, &AMOUNT));

    let to: MuxedAddress = env.bob.clone().into();
    env.token.transfer(&env.alice, &to, &AMOUNT);

    assert_eq!(env.token.balance(&env.alice), 31 - AMOUNT);
    assert_eq!(env.token.balance(&env.bob), 32 + AMOUNT);
    assert_eq!(env.token.balance(&env.outsider), 33);
}

/// Reference `testCanTransfer`. Same shape as `test_can_transfer_allowed`
/// above with a different amount — the reference itself repeats the pattern
/// verbatim, so this is ported as written rather than merged.
#[test]
fn test_can_transfer() {
    let env = TestEnv::default();
    mint_fixture(&env);
    const AMOUNT: i128 = 5;

    assert!(env.token.can_transfer(&env.alice, &env.bob, &AMOUNT));

    let to: MuxedAddress = env.bob.clone().into();
    env.token.transfer(&env.alice, &to, &AMOUNT);

    assert_eq!(env.token.balance(&env.alice), 31 - AMOUNT);
    assert_eq!(env.token.balance(&env.bob), 32 + AMOUNT);
    assert_eq!(env.token.balance(&env.outsider), 33);
}
