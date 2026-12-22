//! Ported from CMTA/CMTAT `test/common/ERC20EnforcementERC7551ModuleCommon.js`
//! at v3.3.0-rc3 (`658672f1`). MPL-2.0.
//! https://github.com/CMTA/CMTAT
//!
//! Reference structure: one `context('ERC20 Enforcement ERC7551 Specific')`
//! block, 4 tests, reproduced here without the wrapper. `beforeEach` mints 50
//! to `address1` and grants `ERC20ENFORCER_ROLE` to `admin` — the second
//! grant has no counterpart here: with no role provider configured, the
//! owner already satisfies every role check, so [`setup`] only mints.
//!
//! **Ported tally**: 4, all real at the pinned commit — 1 real and passing,
//! 3 skipped with a reason.
//!
//! # Why three of the four are unportable, not merely adapted
//!
//! This whole file exists to exercise the ERC-7551 `bytes data` overloads of
//! `forcedTransfer` / `freezePartialTokens` / `unfreezePartialTokens` — every
//! test but one asserts that the reasoned overload's event carries the
//! `data` payload verbatim. This token carries **no `data` parameter
//! anywhere** and no such overload exists on this contract at all, so
//! there is nothing partial to port: `testForcedTransferWithReasonEmitsReasonedEvent`,
//! `testFreezeWithReasonEmitsReasonedEvent` and
//! `testUnfreezeWithReasonEmitsReasonedEvent` are skipped outright, not
//! adapted to the data-less call — the plain call's event shape is already
//! fully exercised by `erc20_enforcement_module_common.rs`, and a "reasoned
//! event, minus the reason" test here would just be that file's coverage
//! duplicated under a misleading name.
//!
//! `testGetActiveBalanceOf` is the one test in this file that is not about
//! `data` at all — it just calls `freezePartialTokens` (compat-shimmed to
//! the plain call) and reads `getActiveBalanceOf`. Ported for real.

#![allow(unused_imports)]

use soroban_sdk::{testutils::Address as _, Address, MuxedAddress};

use crate::common::TestEnv;

/// Mints 50 to `alice`, matching the reference's `beforeEach`. The
/// reference's second `beforeEach` step —
/// `grantRole(ERC20ENFORCER_ROLE, admin)` — has no counterpart: with no role
/// provider configured, the built-in owner already satisfies every role
/// check, so `admin`/`owner` needs no separate grant to call
/// `freeze_partial_tokens` below.
fn setup() -> TestEnv {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &50, &env.owner);
    env
}

#[test]
#[ignore = "platform: no data/reason overload exists on this contract — the plain \
            call's ForcedTransfer event shape is already covered by \
            erc20_enforcement_module_common.rs::test_can_force_transfer_from_address1_to_address2_as_admin"]
fn test_forced_transfer_with_reason_emits_reasoned_event() {
    todo!()
}

#[test]
#[ignore = "platform: no data/reason overload exists on this contract — the plain \
            call's TokensFrozen event shape is already covered by \
            erc20_enforcement_module_common.rs::freeze::assert_freeze"]
fn test_freeze_with_reason_emits_reasoned_event() {
    todo!()
}

#[test]
#[ignore = "platform: no data/reason overload exists on this contract — the plain \
            call's TokensUnfrozen event shape is already covered by \
            erc20_enforcement_module_common.rs::freeze::assert_unfreeze"]
fn test_unfreeze_with_reason_emits_reasoned_event() {
    todo!()
}

#[test]
fn test_get_active_balance_of() {
    let env = setup();
    env.token.freeze_partial_tokens(&env.alice, &20, &env.owner);

    assert_eq!(env.token.get_active_balance(&env.alice), 30);
}
