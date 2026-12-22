//! Ported from CMTA/CMTAT `test/common/ERC20CrossChainModuleCommon.js`
//! at v3.3.0-rc3 (`658672f1`). MPL-2.0.
//! https://github.com/CMTA/CMTAT
//!
//! Reference structure: five `context` blocks, one Rust module each, named
//! after them, because several test names repeat across contexts.
//!
//! **Ported tally**: 32 `it(...)` blocks at the pinned commit. 14 real and
//! passing, the `burn sender tokens` and `burnFrom` contexts; 18 skipped, the
//! three cross-chain contexts, which are out of scope (divergence D-63).
//!
//! # What this suite settles
//!
//! - **`burn` needs `BURNER_SELF_ROLE`, `burnFrom` needs `BURNER_FROM_ROLE` on
//!   the spender**, and both stop while paused. Ours: `burner_self` (or
//!   `allow_self_burn`) and `burner_from` (divergence D-4).
//!
//! # Where this port differs
//!
//! - **The refusals carry our errors.** A holder without the role meets
//!   `SelfBurnNotPermitted`, a spender without it `Unauthorised`; the
//!   reference reverts both with `AccessControlUnauthorizedAccount`. A frozen
//!   holder meets `AddressFrozen` (divergence D-65).
//! - **A deactivated token reports `Deactivated`**, where the reference's
//!   modifier reports `EnforcedPause` first. Deactivation requires a pause in
//!   both, so both refuse; ours names the permanent state.
//! - **No `BurnFrom` or `Spend` event.** Ours emits SEP-41's `burn`, which
//!   carries no operator (divergence D-23), and spends an allowance silently,
//!   as `transfer_from` does.
//!
//! `address1` -> `alice`, `address2` -> `bob`, `admin` -> `owner`, which holds
//! every role, as `DEFAULT_ADMIN_ROLE` does.

use soroban_sdk::{Address, MuxedAddress, Symbol};

use cmtat_token::Error;
use cmtat_types::roles;

use crate::assert_void_err;
use crate::common::{last_event, sep41_amount, topic_symbol, TestEnv};

const INITIAL_SUPPLY: i128 = 50;

fn setup() -> TestEnv {
    let env = TestEnv::default();
    env.token.mint(MuxedAddress::from(env.alice.clone()), &INITIAL_SUPPLY, &env.owner);
    assert_eq!(env.token.total_supply(), INITIAL_SUPPLY);
    env
}

fn approve(env: &TestEnv, owner: &Address, spender: &Address, amount: i128) {
    let expiry = env.env.ledger().sequence() + 100;
    env.token.approve(owner, spender, &amount, &expiry);
}

/// The SEP-41 `burn` event, the counterpart of `Transfer(from, 0, value)`.
fn assert_last_burn(env: &TestEnv, from: &Address, amount: i128) {
    let (topics, data) = last_event(&env.env);
    assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "burn"));
    assert_eq!(
        <Address as soroban_sdk::TryFromVal<_, _>>::try_from_val(&env.env, &topics.get(1).unwrap())
            .unwrap(),
        *from
    );
    assert_eq!(sep41_amount(&env.env, &data), amount);
}

// ===========================================================================
// context('CrosschainBurn')
// ===========================================================================

mod crosschain_burn {
    #[test]
    #[ignore = "scope: cross-chain mint and burn are not one of the 42 (divergence D-63)"]
    fn test_can_be_burnt_by_admin() {
        todo!()
    }

    #[test]
    #[ignore = "scope: cross-chain mint and burn are not one of the 42 (divergence D-63)"]
    fn test_can_be_burnt_by_burner_role() {
        todo!()
    }

    #[test]
    #[ignore = "scope: cross-chain mint and burn are not one of the 42 (divergence D-63)"]
    fn test_can_return_supported_interface() {
        todo!()
    }

    #[test]
    #[ignore = "scope: cross-chain mint and burn are not one of the 42 (divergence D-63)"]
    fn test_cannot_be_burnt_if_balance_exceeds() {
        todo!()
    }

    #[test]
    #[ignore = "scope: cross-chain mint and burn are not one of the 42 (divergence D-63)"]
    fn test_cannot_be_burnt_without_cross_chain_role() {
        todo!()
    }

    #[test]
    #[ignore = "scope: cross-chain mint and burn are not one of the 42 (divergence D-63)"]
    fn test_cannot_be_burn_if_contract_is_deactivated() {
        todo!()
    }

    #[test]
    #[ignore = "scope: cross-chain mint and burn are not one of the 42 (divergence D-63)"]
    fn test_cannot_be_burn_if_contract_is_paused() {
        todo!()
    }

    #[test]
    #[ignore = "scope: cross-chain mint and burn are not one of the 42 (divergence D-63)"]
    fn test_cannot_be_burn_if_address_is_frozen() {
        todo!()
    }
}

// ===========================================================================
// context('burn sender tokens')
// ===========================================================================

mod burn_sender_tokens {
    use super::*;

    const VALUE1: i128 = 20;
    const DIFFERENCE: i128 = INITIAL_SUPPLY - VALUE1;

    #[test]
    fn test_can_be_burnt_by_burner_role() {
        let env = setup();
        env.grant_role(&env.alice, roles::BURNER_SELF);

        env.token.burn(&env.alice, &VALUE1);
        assert_last_burn(&env, &env.alice, VALUE1);
        assert_eq!(env.token.balance(&env.alice), DIFFERENCE);
        assert_eq!(env.token.total_supply(), DIFFERENCE);

        env.token.burn(&env.alice, &DIFFERENCE);
        assert_last_burn(&env, &env.alice, DIFFERENCE);
        assert_eq!(env.token.balance(&env.alice), 0);
        assert_eq!(env.token.total_supply(), 0);
    }

    #[test]
    fn test_cannot_be_burnt_without_burner_role() {
        let env = setup();
        assert_void_err!(env.token.try_burn(&env.bob, &20), Error::SelfBurnNotPermitted);
    }

    #[test]
    fn test_cannot_be_burnt_if_balance_exceeds() {
        let env = setup();
        env.grant_role(&env.alice, roles::BURNER_SELF);
        // The reference's `ERC20InsufficientBalance(address1, 50, 200)`.
        assert_void_err!(env.token.try_burn(&env.alice, &200), Error::InsufficientBalance);
        assert_eq!(env.token.balance(&env.alice), INITIAL_SUPPLY);
    }

    #[test]
    fn test_cannot_be_burn_if_contract_is_deactivated() {
        let env = setup();
        env.token.pause(&env.owner);
        env.token.deactivate_contract(&env.owner);
        assert_void_err!(env.token.try_burn(&env.owner, &VALUE1), Error::Deactivated);
    }

    #[test]
    fn test_cannot_be_burn_if_contract_is_paused() {
        let env = setup();
        env.grant_role(&env.alice, roles::BURNER_SELF);
        env.token.pause(&env.owner);
        assert_void_err!(env.token.try_burn(&env.owner, &VALUE1), Error::Paused);
    }

    #[test]
    fn test_cannot_be_burn_if_address_is_frozen() {
        let env = setup();
        env.token.set_address_frozen(&env.alice, &true, &env.owner);
        env.grant_role(&env.alice, roles::BURNER_SELF);
        assert_void_err!(env.token.try_burn(&env.alice, &VALUE1), Error::AddressFrozen);
    }
}

// ===========================================================================
// context('burnFrom')
// ===========================================================================

mod burn_from {
    use super::*;

    #[test]
    fn can_be_burn_from() {
        let env = setup();
        let amount_to_burn = 20;
        env.grant_role(&env.bob, roles::BURNER_FROM);
        approve(&env, &env.alice, &env.bob, 50);

        env.token.burn_from(&env.bob, &env.alice, &amount_to_burn);

        assert_last_burn(&env, &env.alice, amount_to_burn);
        assert_eq!(env.token.balance(&env.alice), 30);
        assert_eq!(env.token.total_supply(), 30);
        // The reference's `Spend(address1, address2, 20)`, as state.
        assert_eq!(env.token.allowance(&env.alice, &env.bob), 30);
    }

    #[test]
    fn test_cannot_be_burnt_without_burner_from_role() {
        let env = setup();
        assert_void_err!(env.token.try_burn_from(&env.bob, &env.alice, &20), Error::Unauthorised);
    }

    #[test]
    fn test_cannot_be_burn_without_allowance() {
        let env = setup();
        assert_void_err!(
            env.token.try_burn_from(&env.owner, &env.alice, &20),
            Error::InsufficientAllowance
        );
    }

    #[test]
    fn test_cannot_be_burn_from_if_contract_is_paused() {
        let env = setup();
        approve(&env, &env.alice, &env.owner, 50);
        env.token.pause(&env.owner);
        assert_void_err!(env.token.try_burn_from(&env.owner, &env.alice, &20), Error::Paused);
    }

    #[test]
    fn test_cannot_be_burn_from_if_contract_is_deactivated() {
        let env = setup();
        approve(&env, &env.alice, &env.owner, 50);
        env.token.pause(&env.owner);
        env.token.deactivate_contract(&env.owner);
        assert_void_err!(env.token.try_burn_from(&env.owner, &env.alice, &20), Error::Deactivated);
    }

    #[test]
    fn test_cannot_be_burn_from_if_account_is_frozen() {
        let env = setup();
        approve(&env, &env.alice, &env.owner, 50);
        env.token.set_address_frozen(&env.alice, &true, &env.owner);
        assert_void_err!(
            env.token.try_burn_from(&env.owner, &env.alice, &20),
            Error::AddressFrozen
        );
    }

    // The reference's mock engine admits only the admin as spender; ours admits
    // the one address `only_allow` names, so `bob`, holding the role, is
    // refused by the engine alone.
    #[cfg(feature = "standard")]
    #[test]
    fn test_burn_from_propagates_spender_to_rule_engine() {
        use crate::common::{attach_recording_engine, RecordingEngine};
        let env = setup();
        let engine = attach_recording_engine(&env);
        env.env.as_contract(&engine, || {
            RecordingEngine::only_allow(env.env.clone(), env.owner.clone())
        });
        env.grant_role(&env.bob, roles::BURNER_FROM);
        approve(&env, &env.alice, &env.bob, 20);

        // The reference's `RuleEngine_InvalidTransfer(address1, 0, 10)`.
        assert_void_err!(
            env.token.try_burn_from(&env.bob, &env.alice, &10),
            Error::TransferRejectedByRuleEngine
        );
        assert_eq!(env.token.balance(&env.alice), INITIAL_SUPPLY);
    }

    #[cfg(feature = "standard")]
    #[test]
    fn test_burn_from_with_rule_engine_authorized_spender_can_burn() {
        use crate::common::{attach_recording_engine, RecordingEngine};
        let env = setup();
        let engine = attach_recording_engine(&env);
        env.env.as_contract(&engine, || {
            RecordingEngine::only_allow(env.env.clone(), env.owner.clone())
        });
        approve(&env, &env.alice, &env.owner, 20);

        env.token.burn_from(&env.owner, &env.alice, &10);
        assert_eq!(env.token.balance(&env.alice), 40);
    }
}

// ===========================================================================
// context('CrossChainMinting')
// ===========================================================================

mod cross_chain_minting {
    #[test]
    #[ignore = "scope: cross-chain mint and burn are not one of the 42 (divergence D-63)"]
    fn test_can_be_minted_by_admin() {
        todo!()
    }

    #[test]
    #[ignore = "scope: cross-chain mint and burn are not one of the 42 (divergence D-63)"]
    fn test_can_mint_by_a_new_minter() {
        todo!()
    }

    #[test]
    #[ignore = "scope: cross-chain mint and burn are not one of the 42 (divergence D-63)"]
    fn test_cannot_mint_by_non_minter() {
        todo!()
    }

    #[test]
    #[ignore = "scope: cross-chain mint and burn are not one of the 42 (divergence D-63)"]
    fn test_cannot_be_minted_if_contract_is_paused() {
        todo!()
    }

    #[test]
    #[ignore = "scope: cross-chain mint and burn are not one of the 42 (divergence D-63)"]
    fn test_cannot_be_minted_if_contract_is_deactivated() {
        todo!()
    }

    #[test]
    #[ignore = "scope: cross-chain mint and burn are not one of the 42 (divergence D-63)"]
    fn test_cannot_be_minted_if_to_is_frozen() {
        todo!()
    }

    #[test]
    #[ignore = "scope: cross-chain mint and burn are not one of the 42 (divergence D-63)"]
    fn test_crosschain_mint_propagates_spender_to_rule_engine() {
        todo!()
    }

    #[test]
    #[ignore = "scope: cross-chain mint and burn are not one of the 42 (divergence D-63)"]
    fn test_crosschain_mint_with_rule_engine_authorized_spender_can_mint() {
        todo!()
    }
}

// ===========================================================================
// context('CrosschainBurn - RuleEngine spender propagation')
// ===========================================================================

mod crosschain_burn_rule_engine_spender_propagation {
    #[test]
    #[ignore = "scope: cross-chain mint and burn are not one of the 42 (divergence D-63)"]
    fn test_crosschain_burn_with_rule_engine_unauthorized_spender_reverts() {
        todo!()
    }

    #[test]
    #[ignore = "scope: cross-chain mint and burn are not one of the 42 (divergence D-63)"]
    fn test_crosschain_burn_with_rule_engine_authorized_spender_can_burn() {
        todo!()
    }
}
