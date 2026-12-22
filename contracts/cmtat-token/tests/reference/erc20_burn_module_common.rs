//! Ported from CMTA/CMTAT `test/common/ERC20BurnModuleCommon.js`
//! at v3.3.0-rc3 (`658672f1`). MPL-2.0.
//! https://github.com/CMTA/CMTAT
//!
//! Reference structure: three `context` blocks — `burn`, `burnAndMint`,
//! `batchBurn` — reproduced here as section headers, in the reference's own
//! order.
//!
//! # What this suite settles
//!
//! - **`burn` is issuer-authorised, not holder-authorised.** Every call in
//!   this file is `this.cmtat.connect(<burner>).burn(<other holder>, ...)` —
//!   the reference's `burn` cancels *someone else's* tokens by role. That is
//!   [`CmtatToken::issuer_burn`] here, not `sep41::burn` — see `issuance.rs`'s
//!   module doc comment on the naming.
//! - **`burnAndMint` requires both `BURNER_ROLE` and `MINTER_ROLE`**
//!   (`testCannotBurnAndMintWithoutMinterRole`,
//!   `testCannotBurnAndMintWithoutBurnerRole`), confirming
//!   [`CmtatToken::burn_and_mint`]'s dual-role requirement — see that
//!   function's doc comment.
//! - **A frozen holder cannot be burned from, ever** — CMTA's MUST NOT,
//!   confirmed by `testCannotBeBurnIfAddressIsFrozen`.
//!
//! # Where this port deliberately differs
//!
//! - **No reason parameter.** The reference's `burn`/`batchBurn` carry a
//!   `bytes data` overload with no SEP-41 counterpart; this port has none.
//!   Where a reference test's *only* distinguishing feature from its sibling
//!   is which overload it calls (`testCanBeBurntByAdmin` with a reason vs.
//!   `testCanBeBurntByAdminWithoutReason` without one), both collapse to the
//!   same call here and are ported as near-identical bodies — one Rust test
//!   per reference name, per the port convention, even when the reference's
//!   own distinction has nothing left to port.
//! - **Batch burn emits one `burn` event per holder, not one `BatchBurn`
//!   event** (`docs/reference-divergence.md`; see `issuance.rs`'s module doc
//!   comment for the SEP-41 reasoning). Batch tests here assert balances and
//!   supply, not event shape — the per-item event shape is already covered by
//!   the singular `issuer_burn` tests above them.
//! - **The 4 spender-propagation tests are real and passing.**
//!   `issuance.rs` threads `TransferKind::Operator(caller)` through
//!   `issuer_burn`/`batch_burn`, which is the mechanism that carries the
//!   calling burner's address to the rule engine.
//!
//! # `Events::all()` is per-invocation, not cumulative — read this before
//! # touching this file
//!
//! `soroban_sdk::testutils::Events::all()` "returns all contract events that
//! have been published by **the last contract invocation**." An interleaved
//! read (`balance()`, `total_supply()`) between a mutating call and an event
//! assertion is itself an invocation, and silently empties the log before the
//! assertion runs. Every event check below runs immediately after its
//! mutating call, with balance/supply assertions *after* it. See
//! `erc20_mint_module_common.rs`'s `assert_mint_sequence` for the same helper
//! shape.

#![allow(unused_imports)]

use soroban_sdk::{
    testutils::{Address as _, Events as _},
    vec, xdr, Address, Env, MuxedAddress, Symbol, TryFromVal, Val, Vec,
};

use cmtat_token::Error;
use cmtat_types::{roles, TransferKind};

use crate::assert_err;
#[cfg(feature = "standard")]
use crate::common::{attach_recording_engine, RecordingEngine};
use crate::common::{last_event, sep41_amount, topic_symbol, TestEnv};

/// Decode one XDR `ContractEvent` to `(topics, data)`, the same shape
/// `crate::common::last_event` produces from the *last* event. Needed here
/// because `burn_and_mint` publishes **two** events (`burn` then `mint`) in
/// one invocation, and both need checking — `last_event` only ever returns
/// the final one.
fn decode_event(env: &Env, event: &xdr::ContractEvent) -> (Vec<Val>, Val) {
    let xdr::ContractEventBody::V0(body) = &event.body;
    let mut topics = Vec::<Val>::new(env);
    for topic in body.topics.iter() {
        topics.push_back(Val::try_from_val(env, topic).unwrap());
    }
    let data = Val::try_from_val(env, &body.data).unwrap();
    (topics, data)
}

// ===========================================================================
// context('burn')
// ===========================================================================

/// Reference `testBurn`: two sequential burns from a 50-token starting
/// balance (20, then the remaining 30), each checked for its event, balance
/// and total supply. The reference also asserts a `Transfer(from, 0x0,
/// value)` alongside `Burn`; we emit `burn` alone, and the reference's `Burn`
/// additionally carries the **burner's** identity, which SEP-41's shape has no
/// field for — so neither the companion `Transfer` nor the operator can be
/// asserted here (divergence **D-23**).
fn assert_burn_sequence(env: &TestEnv, sender: &Address) {
    const VALUE1: i128 = 20;
    const DIFFERENCE: i128 = 30; // 50 (INITIAL_SUPPLY) - VALUE1

    env.token.issuer_burn(sender, &env.alice, &VALUE1);
    let (topics, data) = last_event(&env.env);
    assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "burn"));
    assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.alice);
    assert_eq!(sep41_amount(&env.env, &data), VALUE1);
    assert_eq!(env.token.balance(&env.alice), DIFFERENCE);
    assert_eq!(env.token.total_supply(), DIFFERENCE);

    env.token.issuer_burn(sender, &env.alice, &DIFFERENCE);
    let (topics, data) = last_event(&env.env);
    assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "burn"));
    assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.alice);
    assert_eq!(sep41_amount(&env.env, &data), DIFFERENCE);
    assert_eq!(env.token.balance(&env.alice), 0);
    assert_eq!(env.token.total_supply(), 0);
}

/// "The admin is assigned the MINTER **and** BURNER role when the contract is
/// deployed" — the owner-only path: with no role provider, the owner is
/// the sole authority.
#[test]
fn test_can_be_burnt_by_admin() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &50, &env.owner);
    assert_eq!(env.token.total_supply(), 50);
    assert_burn_sequence(&env, &env.owner);
}

/// The reference's `burn(address,uint256)` overload (no reason) vs
/// `burn(address,uint256,bytes)` (with reason, used by
/// `test_can_be_burnt_by_admin` above) — `issuer_burn` carries no reason
/// parameter at all, so both overloads collapse to the same call here.
#[test]
fn test_can_be_burnt_by_admin_without_reason() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &50, &env.owner);
    assert_eq!(env.token.total_supply(), 50);
    assert_burn_sequence(&env, &env.owner);
}

#[test]
fn test_can_be_burnt_by_burner_role() {
    let env = TestEnv::builder().with_role_provider().build();
    env.grant_role(&env.owner, roles::MINTER);
    env.grant_role(&env.bob, roles::BURNER);
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &50, &env.owner);
    assert_burn_sequence(&env, &env.bob);
}

#[test]
fn test_cannot_be_burnt_without_burner_role() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &50, &env.owner);
    assert_err!(env.token.try_issuer_burn(&env.bob, &env.alice, &20), Error::Unauthorised);
    assert_eq!(env.token.balance(&env.alice), 50);
}

// -----------------------------------------------------------------------
// ERC-20 check
// -----------------------------------------------------------------------

#[test]
fn test_cannot_be_burnt_if_balance_exceeds() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &50, &env.owner);
    assert_err!(
        env.token.try_issuer_burn(&env.owner, &env.alice, &200),
        Error::InsufficientBalance
    );
}

// -----------------------------------------------------------------------
// Compliance
// -----------------------------------------------------------------------

#[test]
fn test_cannot_be_burn_if_contract_is_deactivated() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &50, &env.owner);
    env.token.pause(&env.owner);
    env.token.deactivate_contract(&env.owner);
    assert_err!(env.token.try_issuer_burn(&env.owner, &env.alice, &20), Error::Deactivated);
}

#[test]
fn test_can_be_burn_even_if_contract_is_paused() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &50, &env.owner);
    env.token.pause(&env.owner);
    assert_burn_sequence(&env, &env.owner);
}

/// CMTA's MUST NOT: "In the standard burn function, tokens from a frozen
/// wallet MUST NOT be burnable."
#[test]
fn test_cannot_be_burn_if_address_is_frozen() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &50, &env.owner);
    env.token.set_address_frozen(&env.alice, &true, &env.owner);
    assert_err!(env.token.try_issuer_burn(&env.owner, &env.alice, &20), Error::AddressFrozen);
}

#[cfg(feature = "standard")]
#[test]
fn test_burn_propagates_spender_to_rule_engine() {
    let env = TestEnv::builder().with_role_provider().build();
    let burner = Address::generate(&env.env);
    env.grant_role(&burner, roles::BURNER);
    env.grant_role(&env.owner, roles::MINTER);
    env.token.mint(MuxedAddress::from(env.alice.clone()), &100, &env.owner);
    let engine = attach_recording_engine(&env);

    env.token.issuer_burn(&burner, &env.alice, &40);

    let kind = env.env.as_contract(&engine, || RecordingEngine::last_kind(env.env.clone()));
    assert_eq!(kind, Some(TransferKind::Operator(burner)));
}

#[cfg(feature = "standard")]
#[test]
fn test_burn_with_rule_engine_authorized_spender_can_burn() {
    let env = TestEnv::builder().with_role_provider().build();
    let burner = Address::generate(&env.env);
    let other = Address::generate(&env.env);
    env.grant_role(&burner, roles::BURNER);
    env.grant_role(&other, roles::BURNER);
    env.grant_role(&env.owner, roles::MINTER);
    env.token.mint(MuxedAddress::from(env.alice.clone()), &100, &env.owner);
    let engine = attach_recording_engine(&env);
    env.env.as_contract(&engine, || RecordingEngine::only_allow(env.env.clone(), burner.clone()));

    env.token.issuer_burn(&burner, &env.alice, &40);
    assert_eq!(env.token.balance(&env.alice), 60);

    assert!(env.token.try_issuer_burn(&other, &env.alice, &10).is_err());
    assert_eq!(env.token.balance(&env.alice), 60);
}

// ===========================================================================
// context('burnAndMint')
// ===========================================================================

/// "You can mint more tokens than [were] burnt" — the reference's own
/// comment on `burnAndMint`. `testCanBurnAndMint` grants **both** roles to a
/// third party and checks both halves land atomically: `Burn` from `alice`
/// and `Mint` to `outsider` (`address3`), in one invocation.
#[test]
fn test_can_burn_and_mint() {
    let env = TestEnv::builder().with_role_provider().build();
    env.grant_role(&env.owner, roles::MINTER);
    env.grant_role(&env.bob, roles::BURNER);
    env.grant_role(&env.bob, roles::MINTER);
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &50, &env.owner);
    assert_eq!(env.token.total_supply(), 50);

    env.token.burn_and_mint(&env.bob, &env.alice, &env.outsider, &20, &15);

    let raw = env.env.events().all();
    let events = raw.events();
    assert_eq!(events.len(), 2);

    let (burn_topics, burn_data) = decode_event(&env.env, &events[0]);
    assert_eq!(topic_symbol(&env.env, &burn_topics, 0), Symbol::new(&env.env, "burn"));
    assert_eq!(Address::try_from_val(&env.env, &burn_topics.get(1).unwrap()).unwrap(), env.alice);
    assert_eq!(sep41_amount(&env.env, &burn_data), 20);

    let (mint_topics, mint_data) = decode_event(&env.env, &events[1]);
    assert_eq!(topic_symbol(&env.env, &mint_topics, 0), Symbol::new(&env.env, "mint"));
    assert_eq!(
        Address::try_from_val(&env.env, &mint_topics.get(1).unwrap()).unwrap(),
        env.outsider
    );
    assert_eq!(sep41_amount(&env.env, &mint_data), 15);

    assert_eq!(env.token.balance(&env.alice), 30);
    assert_eq!(env.token.balance(&env.outsider), 15);
    assert_eq!(env.token.total_supply(), 45);
}

#[test]
fn test_cannot_burn_and_mint_without_minter_role() {
    let env = TestEnv::builder().with_role_provider().build();
    env.grant_role(&env.owner, roles::MINTER);
    env.grant_role(&env.bob, roles::BURNER);
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &50, &env.owner);

    assert_err!(
        env.token.try_burn_and_mint(&env.bob, &env.alice, &env.outsider, &20, &15),
        Error::Unauthorised
    );
    assert_eq!(env.token.balance(&env.alice), 50);
    assert_eq!(env.token.balance(&env.outsider), 0);
}

#[test]
fn test_cannot_burn_and_mint_without_burner_role() {
    let env = TestEnv::builder().with_role_provider().build();
    env.grant_role(&env.owner, roles::MINTER);
    env.grant_role(&env.bob, roles::MINTER);
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &50, &env.owner);

    assert_err!(
        env.token.try_burn_and_mint(&env.bob, &env.alice, &env.outsider, &20, &15),
        Error::Unauthorised
    );
    assert_eq!(env.token.balance(&env.alice), 50);
    assert_eq!(env.token.balance(&env.outsider), 0);
}

/// The reference does not grant any role explicitly here — the admin already
/// holds `BURNER_ROLE` and `MINTER_ROLE` at deployment, matching the
/// owner-only path used throughout this file.
#[test]
fn test_cannot_be_burn_and_mint_if_contract_is_deactivated() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &50, &env.owner);
    env.token.pause(&env.owner);
    env.token.deactivate_contract(&env.owner);
    assert_err!(
        env.token.try_burn_and_mint(&env.owner, &env.alice, &env.outsider, &20, &15),
        Error::Deactivated
    );
}

/// Reference name kept verbatim (`EvenIFContractIsPaused`, mixed case), so
/// the two suites diff cleanly. The JS only asserts the call does not revert;
/// the balance checks below are the observable equivalent.
#[test]
fn test_can_be_burn_and_mint_even_if_contract_is_paused() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &50, &env.owner);
    env.token.pause(&env.owner);

    env.token.burn_and_mint(&env.owner, &env.alice, &env.outsider, &20, &15);

    assert_eq!(env.token.balance(&env.alice), 30);
    assert_eq!(env.token.balance(&env.outsider), 15);
}

// ===========================================================================
// context('batchBurn')
// ===========================================================================
//
// No per-item event assertions here — the per-item `burn` event shape is
// already pinned by the singular tests above, and this contract emits one
// `burn` event per holder rather than one `BatchBurn` event
// (`docs/reference-divergence.md`).

/// Reference fixture: `[admin, address1, address2]` -> `[owner, alice, bob]`,
/// `TOKEN_SUPPLY_BY_HOLDERS = [10, 100, 1000]`.
fn seed_batch(env: &TestEnv) {
    let holders =
        soroban_sdk::vec![&env.env, env.owner.clone(), env.alice.clone(), env.bob.clone()];
    let amounts = soroban_sdk::vec![&env.env, 10i128, 100, 1000];
    env.token.batch_mint(&holders, &amounts, &env.owner);
    assert_eq!(env.token.total_supply(), 1110);
}

/// Reference `testBatchBurn`: burns `[5, 50, 500]` from `[owner, alice, bob]`.
fn assert_batch_burn_sequence(env: &TestEnv, sender: &Address) {
    let holders =
        soroban_sdk::vec![&env.env, env.owner.clone(), env.alice.clone(), env.bob.clone()];
    let to_burn = soroban_sdk::vec![&env.env, 5i128, 50, 500];

    env.token.batch_burn(&holders, &to_burn, sender);

    assert_eq!(env.token.balance(&env.owner), 5);
    assert_eq!(env.token.balance(&env.alice), 50);
    assert_eq!(env.token.balance(&env.bob), 500);
    assert_eq!(env.token.total_supply(), 555);
}

#[test]
fn test_can_be_burnt_batch_by_admin() {
    let env = TestEnv::default();
    seed_batch(&env);
    assert_batch_burn_sequence(&env, &env.owner);
}

/// Same call as `test_can_be_burnt_batch_by_admin` — no reason parameter to
/// distinguish the reference's two overloads here, same reasoning as the
/// singular burn's `*_without_reason` pair.
#[test]
fn test_can_be_burnt_batch_by_admin_without_reason() {
    let env = TestEnv::default();
    seed_batch(&env);
    assert_batch_burn_sequence(&env, &env.owner);
}

#[test]
fn test_can_be_burnt_batch_by_burner_role_without_reason() {
    let env = TestEnv::builder().with_role_provider().build();
    env.grant_role(&env.owner, roles::MINTER);
    env.grant_role(&env.bob, roles::BURNER);
    seed_batch(&env);
    assert_batch_burn_sequence(&env, &env.bob);
}

#[test]
fn test_can_be_burnt_batch_by_burner_role() {
    let env = TestEnv::builder().with_role_provider().build();
    env.grant_role(&env.owner, roles::MINTER);
    env.grant_role(&env.bob, roles::BURNER);
    seed_batch(&env);
    assert_batch_burn_sequence(&env, &env.bob);
}

#[test]
fn test_cannot_be_burnt_batch_without_burner_role() {
    let env = TestEnv::default();
    seed_batch(&env);
    let holders =
        soroban_sdk::vec![&env.env, env.owner.clone(), env.alice.clone(), env.bob.clone()];
    let to_burn = soroban_sdk::vec![&env.env, 5i128, 50, 500];
    assert_err!(env.token.try_batch_burn(&holders, &to_burn, &env.bob), Error::Unauthorised);
}

// -----------------------------------------------------------------------
// ERC-20 check
// -----------------------------------------------------------------------

#[test]
fn test_cannot_be_burnt_batch_if_one_balance_exceeds() {
    let env = TestEnv::default();
    seed_batch(&env);
    let holders =
        soroban_sdk::vec![&env.env, env.owner.clone(), env.alice.clone(), env.bob.clone()];
    // bob's balance is 1000; asking to burn far more than that.
    let to_burn = soroban_sdk::vec![&env.env, 5i128, 50, 5_000_000];
    assert_err!(
        env.token.try_batch_burn(&holders, &to_burn, &env.owner),
        Error::InsufficientBalance
    );
}

// -----------------------------------------------------------------------
// Input parameters
// -----------------------------------------------------------------------

#[test]
fn test_cannot_batch_burn_if_length_mismatch_missing_addresses() {
    let env = TestEnv::default();
    seed_batch(&env);
    let holders = soroban_sdk::vec![&env.env, env.owner.clone(), env.alice.clone()];
    let to_burn = soroban_sdk::vec![&env.env, 5i128, 50, 500];
    assert_err!(env.token.try_batch_burn(&holders, &to_burn, &env.owner), Error::InvalidBatch);
}

#[test]
fn test_cannot_batch_burn_if_length_mismatch_too_many_addresses() {
    let env = TestEnv::default();
    seed_batch(&env);
    let holders = soroban_sdk::vec![
        &env.env,
        env.owner.clone(),
        env.alice.clone(),
        env.alice.clone(),
        env.alice.clone()
    ];
    let to_burn = soroban_sdk::vec![&env.env, 5i128, 50, 500];
    assert_err!(env.token.try_batch_burn(&holders, &to_burn, &env.owner), Error::InvalidBatch);
}

#[test]
#[ignore = "divergence D-22: an empty batch is a no-op here, as in OpenZeppelin's RWA token"]
fn test_cannot_batch_burn_if_accounts_is_empty() {
    let env = TestEnv::default();
    assert_err!(
        env.token.try_batch_burn(
            &soroban_sdk::vec![&env.env],
            &soroban_sdk::vec![&env.env],
            &env.owner
        ),
        Error::InvalidBatch
    );
}

// -----------------------------------------------------------------------
// Compliance
// -----------------------------------------------------------------------

#[test]
fn test_can_be_batch_burn_even_if_contract_is_paused() {
    let env = TestEnv::default();
    seed_batch(&env);
    env.token.pause(&env.owner);
    assert_batch_burn_sequence(&env, &env.owner);
}

#[test]
fn test_cannot_be_batch_burn_if_contract_is_deactivated() {
    let env = TestEnv::default();
    seed_batch(&env);
    env.token.pause(&env.owner);
    env.token.deactivate_contract(&env.owner);
    let holders =
        soroban_sdk::vec![&env.env, env.owner.clone(), env.alice.clone(), env.bob.clone()];
    let to_burn = soroban_sdk::vec![&env.env, 5i128, 50, 500];
    assert_err!(env.token.try_batch_burn(&holders, &to_burn, &env.owner), Error::Deactivated);
}

/// Named "ToIsFrozen" in the reference but really checks the burn-*source*
/// freeze, since burn has no destination.
#[test]
fn test_cannot_be_batch_burn_if_to_is_frozen() {
    let env = TestEnv::default();
    seed_batch(&env);
    env.token.set_address_frozen(&env.alice, &true, &env.owner);
    let holders =
        soroban_sdk::vec![&env.env, env.alice.clone(), env.owner.clone(), env.bob.clone()];
    let to_burn = soroban_sdk::vec![&env.env, 5i128, 50, 500];
    assert_err!(env.token.try_batch_burn(&holders, &to_burn, &env.owner), Error::AddressFrozen);
}

#[test]
fn test_can_batch_burn_with_exact_balances() {
    let env = TestEnv::default();
    seed_batch(&env);
    let holders =
        soroban_sdk::vec![&env.env, env.owner.clone(), env.alice.clone(), env.bob.clone()];
    let full_balances = soroban_sdk::vec![&env.env, 10i128, 100, 1000];

    env.token.batch_burn(&holders, &full_balances, &env.owner);

    assert_eq!(env.token.balance(&env.owner), 0);
    assert_eq!(env.token.balance(&env.alice), 0);
    assert_eq!(env.token.balance(&env.bob), 0);
    assert_eq!(env.token.total_supply(), 0);
}

#[cfg(feature = "standard")]
#[test]
fn test_batch_burn_propagates_spender_to_rule_engine() {
    let env = TestEnv::builder().with_role_provider().build();
    let burner = Address::generate(&env.env);
    env.grant_role(&burner, roles::BURNER);
    env.grant_role(&env.owner, roles::MINTER);
    env.token.mint(MuxedAddress::from(env.alice.clone()), &100, &env.owner);
    let engine = attach_recording_engine(&env);

    env.token.batch_burn(&vec![&env.env, env.alice.clone()], &vec![&env.env, 10], &burner);

    let kind = env.env.as_contract(&engine, || RecordingEngine::last_kind(env.env.clone()));
    assert_eq!(kind, Some(TransferKind::Operator(burner)));
}

#[cfg(feature = "standard")]
/// `burn_and_mint` notifies the engine **twice** — once destroying, once
/// creating — and both halves must carry the operator.
///
/// Not a ported reference test: the reference has no `burnAndMint` engine
/// propagation case. Without it, this is the one issuance path where
/// `TransferKind::Operator` could be reverted to `Standard` on *either* half
/// with the entire suite staying green.
/// Counting the operator-carrying notifications, rather than inspecting the
/// last one, is what makes both halves observable.
#[test]
fn burn_and_mint_propagates_the_operator_on_both_halves() {
    let env = TestEnv::builder().with_role_provider().build();
    let operator = Address::generate(&env.env);
    env.grant_role(&operator, roles::BURNER);
    env.grant_role(&operator, roles::MINTER);
    env.grant_role(&env.owner, roles::MINTER);
    env.token.mint(MuxedAddress::from(env.alice.clone()), &100, &env.owner);
    let engine = attach_recording_engine(&env);

    env.token.burn_and_mint(&operator, &env.alice, &env.bob, &40, &40);

    let count =
        env.env.as_contract(&engine, || RecordingEngine::operator_notifications(env.env.clone()));
    assert_eq!(count, 2, "both the burn and the mint half must report the operator");
    let kind = env.env.as_contract(&engine, || RecordingEngine::last_kind(env.env.clone()));
    assert_eq!(kind, Some(TransferKind::Operator(operator)));
}

#[cfg(feature = "standard")]
#[test]
fn test_batch_burn_with_rule_engine_authorized_spender_can_burn() {
    let env = TestEnv::builder().with_role_provider().build();
    let burner = Address::generate(&env.env);
    let other = Address::generate(&env.env);
    env.grant_role(&burner, roles::BURNER);
    env.grant_role(&other, roles::BURNER);
    env.grant_role(&env.owner, roles::MINTER);
    env.token.mint(MuxedAddress::from(env.alice.clone()), &100, &env.owner);
    let engine = attach_recording_engine(&env);
    env.env.as_contract(&engine, || RecordingEngine::only_allow(env.env.clone(), burner.clone()));

    env.token.batch_burn(&vec![&env.env, env.alice.clone()], &vec![&env.env, 10], &burner);
    assert_eq!(env.token.balance(&env.alice), 90);

    assert!(env
        .token
        .try_batch_burn(&vec![&env.env, env.alice.clone()], &vec![&env.env, 10], &other)
        .is_err());
    assert_eq!(env.token.balance(&env.alice), 90);
}
