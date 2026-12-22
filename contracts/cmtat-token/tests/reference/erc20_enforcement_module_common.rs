//! Ported from CMTA/CMTAT `test/common/ERC20EnforcementModuleCommon.js`
//! at v3.3.0-rc3 (`658672f1`). MPL-2.0.
//! https://github.com/CMTA/CMTAT
//!
//! Reference structure: three `context` blocks — `'Enforcement'` (forced
//! transfer, ported at this file's top level, no name collisions),
//! `'Freeze'` (`freezePartialTokens`/`unfreezePartialTokens`, ported as the
//! nested [`freeze`] module) and `'Set Address Frozen'` (`setFrozenTokens`,
//! ported as the nested [`set_frozen_tokens`] module). The latter two share
//! several test names verbatim (`testAdminCanFreezeAddress`,
//! `testCannotNonEnforcerFreezeAddress`-shaped names, etc.) — nested modules
//! named after the reference's own context titles resolve the collision,
//! following the precedent `erc20_base_module_common.rs` set for the two
//! `testTransferFromOneAccountToAnother`s.
//!
//! **Ported tally**: 56 `it(...)` blocks at the pinned commit. 48 real and
//! passing, 8 skipped with a reason, all in `'Freeze'` —
//! see the per-section notes below and `docs/reference-tests.md`.
//!
//! # Address mapping
//!
//! `address1` -> `alice`, `address2` -> `bob`, `address3` -> `outsider`
//! (an arbitrary third party here, not its harness sense of "holds no role" —
//! matching `enforcement_module_common.rs`'s identical convention), `admin`
//! -> `owner`.
//!
//! # Compat shims collapse to the plain, data-less call
//!
//! The reference suite is shared between the ERC-7551 (`data`-carrying) and
//! non-ERC-7551 deployments via `forcedTransferCompat` /
//! `freezePartialTokensCompat` / `unfreezePartialTokensCompat`, each falling
//! back to the plain call when `!ctx.erc7551`. We are always that fallback
//! case (no `data` parameter anywhere) — so **every**
//! test that goes through one of those shims, including the four `*Reason`
//! tests in `'Freeze'`, ports as a real, passing test exercising the plain
//! call. Only a test that asserts the *reasoned* event shape
//! unconditionally would need the overload we do not have, and none of those
//! live in this file — see `erc20_enforcement_erc7551_module_common.rs`.
//!
//! # Divergences already recorded — restated only where a port needs the shape
//!
//! - **`forced_transfer` never burns** (D-2): Soroban's `Address` has no
//!   zero value, so the reference's `to == address(0)` burn path is
//!   `forced_burn` here. On Standard it is the same cancellation (D-68), so
//!   the two tests that force-transfer to the zero address run against it.
//! - **`ForcedTransfer` carries the enforcer** (D-16); the reference's
//!   3-argument `ForcedTransfer(from,to,amount)` (`IERC7943`) does not. Ported
//!   assertions check our 4-topic shape (`enforcer, from, to`) instead.
//! - **One freeze event, not two.** The reference emits both
//!   `TokensFrozen(account, delta)` (ERC-3643) and `Frozen(account, newTotal)`
//!   (ERC-7943) per freeze action; we emit one event carrying both pieces —
//!   `{amount: delta, total: newTotal}` (D-20's reasoning, restated for this
//!   pair in `events.rs`'s module doc comment). Every ported assertion checks
//!   our event's `total` against the reference's `Frozen` second argument and
//!   `amount` against the paired `TokensFrozen`/`TokensUnfrozen` delta.
//! - **`FORCED_TRANSFER` is a dedicated role** (D-18), not
//!   `DEFAULT_ADMIN_ROLE` shared with every other privileged action;
//!   `AccessControlUnauthorizedAccount(addr, ROLE)` becomes
//!   `Error::Unauthorised`, which carries no role identity to assert against.
//! - **No `Spend` event.** The reference suppresses `Approval` and emits
//!   `IERC20Allowance.Spend` instead when a forced transfer consumes an
//!   allowance; we emit neither — `transfer_from` already spends
//!   silently on this contract. Ported allowance tests assert the resulting
//!   `allowance()` value instead of an event.
//! - **No ERC-1404 restriction-code surface**: `detectTransferRestriction(From)`
//!   and `messageForTransferRestriction` have no counterpart here — a rule
//!   rejection is a `bool`, not a code (`reference-divergence.md` D-25).
//!   Assertions built on those two are dropped from otherwise-ported test
//!   bodies; the reference itself guards each behind `if (!this.erc1404)`, so
//!   dropping them stays inside the reference suite's own notion of an
//!   optional assertion.
//!
//!   ⚠ **`canTransfer` and `canTransferFrom` DO have counterparts** —
//!   `CmtatToken::can_transfer` / `can_transfer_from`, in `src/preflight.rs`.
//!   Assertions on those two views are ported directly rather than
//!   substituted for.
//!
//! # Skipped, with reasons
//!
//! - **Zero-address tests (8)**: `testCannotFreezeZeroAddress`,
//!   `testCannotUnfreezeZeroAddress`,
//!   `testCannotFreezeZeroAddressWithReason`,
//!   `testCannotUnfreezeZeroAddressWithReason`,
//!   `testCannotSetFrozenTokensOnZeroAddress`,
//!   `testSetFrozenTokensOnZeroAddressCannotBrickMint`,
//!   `testSetFrozenTokensOnZeroAddressCannotBrickBatchMint`,
//!   `testCannotSetFrozenTokensOnZeroAddressEvenToZero` — Soroban's `Address`
//!   has no zero value to construct.

#![allow(unused_imports)]

use soroban_sdk::{
    testutils::{Address as _, Events as _, Ledger as _},
    Address, Env, Map, MuxedAddress, Symbol, TryFromVal, Val, Vec as SorobanVec,
};

use cmtat_token::Error;
use cmtat_types::roles;

use crate::common::{last_event, sep41_amount, topic_symbol, TestEnv};
use crate::{assert_err, assert_void_err};

const FREEZE_AMOUNT: i128 = 20;
const UNFREEZE_AMOUNT: i128 = 10;
const INITIAL_BALANCE: i128 = 50;

/// Mints `INITIAL_BALANCE` to `alice`, matching every `beforeEach` in the
/// reference (all three contexts mint 50 to `address1`).
fn setup() -> TestEnv {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &INITIAL_BALANCE, &env.owner);
    env
}

/// All events published by the last contract invocation, decoded, in order —
/// needed wherever a call publishes more than one event (a forced transfer
/// that also unfreezes, or the ForcedTransfer/Transfer pair every forced
/// transfer emits). Mirrors `common::last_event`'s XDR decode, generalised;
/// duplicated here per `enforcement_module_common.rs`'s own precedent rather
/// than shared, since this file is the only caller that needs more than the
/// last entry.
fn all_events(env: &Env) -> SorobanVec<(SorobanVec<Val>, Val)> {
    use soroban_sdk::xdr;
    let raw = env.events().all();
    let mut result = SorobanVec::new(env);
    for event in raw.events().iter() {
        let xdr::ContractEventBody::V0(body) = &event.body;
        let mut topics = SorobanVec::<Val>::new(env);
        for topic in body.topics.iter() {
            topics.push_back(Val::try_from_val(env, topic).unwrap());
        }
        let data = Val::try_from_val(env, &body.data).unwrap();
        result.push_back((topics, data));
    }
    result
}

/// `["tokens_frozen", account]`, data `{ amount, total }` — see `events.rs`.
fn assert_tokens_frozen(
    env: &Env,
    topics: &SorobanVec<Val>,
    data: &Val,
    account: &Address,
    amount: i128,
    total: i128,
) {
    assert_eq!(topic_symbol(env, topics, 0), Symbol::new(env, "tokens_frozen"));
    assert_eq!(Address::try_from_val(env, &topics.get(1).unwrap()).unwrap(), *account);
    let map = Map::<Symbol, Val>::try_from_val(env, data).unwrap();
    assert_eq!(
        i128::try_from_val(env, &map.get(Symbol::new(env, "amount")).unwrap()).unwrap(),
        amount
    );
    assert_eq!(
        i128::try_from_val(env, &map.get(Symbol::new(env, "total")).unwrap()).unwrap(),
        total
    );
}

/// `["tokens_unfrozen", account]`, data `{ amount, total }`.
fn assert_tokens_unfrozen(
    env: &Env,
    topics: &SorobanVec<Val>,
    data: &Val,
    account: &Address,
    amount: i128,
    total: i128,
) {
    assert_eq!(topic_symbol(env, topics, 0), Symbol::new(env, "tokens_unfrozen"));
    assert_eq!(Address::try_from_val(env, &topics.get(1).unwrap()).unwrap(), *account);
    let map = Map::<Symbol, Val>::try_from_val(env, data).unwrap();
    assert_eq!(
        i128::try_from_val(env, &map.get(Symbol::new(env, "amount")).unwrap()).unwrap(),
        amount
    );
    assert_eq!(
        i128::try_from_val(env, &map.get(Symbol::new(env, "total")).unwrap()).unwrap(),
        total
    );
}

/// `["forced_transfer", enforcer, from, to]`, data `{ amount }` — our
/// 4-topic shape, carrying the enforcer the reference's 3-argument
/// `ForcedTransfer(from,to,amount)` does not (D-16).
fn assert_forced_transfer(
    env: &Env,
    topics: &SorobanVec<Val>,
    data: &Val,
    enforcer: &Address,
    from: &Address,
    to: &Address,
    amount: i128,
) {
    assert_eq!(topic_symbol(env, topics, 0), Symbol::new(env, "forced_transfer"));
    assert_eq!(Address::try_from_val(env, &topics.get(1).unwrap()).unwrap(), *enforcer);
    assert_eq!(Address::try_from_val(env, &topics.get(2).unwrap()).unwrap(), *from);
    assert_eq!(Address::try_from_val(env, &topics.get(3).unwrap()).unwrap(), *to);
    let map = Map::<Symbol, Val>::try_from_val(env, data).unwrap();
    assert_eq!(
        i128::try_from_val(env, &map.get(Symbol::new(env, "amount")).unwrap()).unwrap(),
        amount
    );
}

fn assert_clawback(env: &Env, topics: &SorobanVec<Val>, data: &Val, from: &Address, amount: i128) {
    assert_eq!(topic_symbol(env, topics, 0), Symbol::new(env, "clawback"));
    assert_eq!(Address::try_from_val(env, &topics.get(1).unwrap()).unwrap(), *from);
    assert_eq!(sep41_amount(env, data), amount);
}

fn assert_forced_burn(
    env: &Env,
    topics: &SorobanVec<Val>,
    data: &Val,
    enforcer: &Address,
    from: &Address,
    amount: i128,
) {
    assert_eq!(topic_symbol(env, topics, 0), Symbol::new(env, "forced_burn"));
    assert_eq!(Address::try_from_val(env, &topics.get(1).unwrap()).unwrap(), *enforcer);
    assert_eq!(Address::try_from_val(env, &topics.get(2).unwrap()).unwrap(), *from);
    let map = Map::<Symbol, Val>::try_from_val(env, data).unwrap();
    assert_eq!(
        i128::try_from_val(env, &map.get(Symbol::new(env, "amount")).unwrap()).unwrap(),
        amount
    );
}

// ===========================================================================
// context('Enforcement') — forced_transfer
// ===========================================================================

#[test]
fn test_can_force_transfer_from_address1_to_address2_as_admin() {
    let env = setup();
    let amount = 20;

    env.token.forced_transfer(&env.alice, &env.bob, &amount, &env.owner);

    // Events first — every read below is itself an invocation and clears the
    // buffer (`common::last_event`'s doc comment).
    let events = all_events(&env.env);
    assert_eq!(events.len(), 2);
    let (t0, d0) = events.get(0).unwrap();
    assert_eq!(topic_symbol(&env.env, &t0, 0), Symbol::new(&env.env, "transfer"));
    assert_eq!(i128::try_from_val(&env.env, &d0).unwrap(), amount);
    let (t1, d1) = events.get(1).unwrap();
    assert_forced_transfer(&env.env, &t1, &d1, &env.owner, &env.alice, &env.bob, amount);

    assert_eq!(env.token.balance(&env.alice), 30);
    assert_eq!(env.token.balance(&env.bob), 20);
}

#[test]
fn test_can_force_transfer_from_address1_to_address2_as_admin_and_unfreeze_tokens() {
    let env = setup();
    let amount_to_transfer = 20;
    let amount_to_freeze = 40;
    env.token.freeze_partial_tokens(&env.alice, &amount_to_freeze, &env.owner);
    assert_eq!(env.token.get_active_balance(&env.alice), 10);
    assert_eq!(env.token.get_frozen_tokens(&env.alice), 40);

    env.token.forced_transfer(&env.alice, &env.bob, &amount_to_transfer, &env.owner);

    let events = all_events(&env.env);
    assert_eq!(events.len(), 3);
    let (t0, d0) = events.get(0).unwrap();
    assert_tokens_unfrozen(&env.env, &t0, &d0, &env.alice, 10, 30);
    let (t1, d1) = events.get(1).unwrap();
    assert_eq!(topic_symbol(&env.env, &t1, 0), Symbol::new(&env.env, "transfer"));
    assert_eq!(i128::try_from_val(&env.env, &d1).unwrap(), amount_to_transfer);
    let (t2, d2) = events.get(2).unwrap();
    assert_forced_transfer(
        &env.env,
        &t2,
        &d2,
        &env.owner,
        &env.alice,
        &env.bob,
        amount_to_transfer,
    );

    assert_eq!(env.token.get_active_balance(&env.alice), 0);
    assert_eq!(env.token.get_frozen_tokens(&env.alice), 30);
    assert_eq!(env.token.balance(&env.alice), 30);
    assert_eq!(env.token.balance(&env.bob), 20);
}

#[test]
fn test_can_force_transfer_from_address1_to_address2_as_admin_without_unfreeze_tokens() {
    let env = setup();
    let amount_to_transfer = 20;
    let amount_to_freeze = 5;
    env.token.freeze_partial_tokens(&env.alice, &amount_to_freeze, &env.owner);
    assert_eq!(env.token.get_active_balance(&env.alice), 45);
    assert_eq!(env.token.get_frozen_tokens(&env.alice), 5);

    env.token.forced_transfer(&env.alice, &env.bob, &amount_to_transfer, &env.owner);

    // Only `transfer` + `forced_transfer` — the active balance already
    // covered the move, so no unfreeze event.
    assert_eq!(all_events(&env.env).len(), 2);

    assert_eq!(env.token.get_active_balance(&env.alice), 25);
    assert_eq!(env.token.get_frozen_tokens(&env.alice), 5);
    assert_eq!(env.token.balance(&env.alice), 30);
    assert_eq!(env.token.balance(&env.bob), 20);
}

/// The reference's `forcedTransfer(address1, ZERO_ADDRESS, …)` is our
/// `forced_burn` (D-2): `forced_transfer` never burns, and on Standard
/// `forced_burn` is the same cancellation, with no freeze requirement and the
/// same release (D-68). `address1` is not frozen, as in the reference.
/// `clawback` and `forced_burn` stand in for `Transfer` to the zero address
/// and `ForcedTransfer` (D-16).
#[test]
fn test_can_force_transfer_burn_from_address1_to_address2_as_admin_and_unfreeze_tokens() {
    let env = setup();
    let init_total_supply = env.token.total_supply();
    let amount_to_transfer = 20;
    let amount_to_freeze = 40;
    env.token.freeze_partial_tokens(&env.alice, &amount_to_freeze, &env.owner);
    assert_eq!(env.token.get_active_balance(&env.alice), 10);
    assert_eq!(env.token.get_frozen_tokens(&env.alice), 40);

    env.token.forced_burn(&env.owner, &env.alice, &amount_to_transfer);

    let events = all_events(&env.env);
    assert_eq!(events.len(), 3);
    let (t0, d0) = events.get(0).unwrap();
    assert_tokens_unfrozen(&env.env, &t0, &d0, &env.alice, 10, 30);
    let (t1, d1) = events.get(1).unwrap();
    assert_clawback(&env.env, &t1, &d1, &env.alice, amount_to_transfer);
    let (t2, d2) = events.get(2).unwrap();
    assert_forced_burn(&env.env, &t2, &d2, &env.owner, &env.alice, amount_to_transfer);

    assert_eq!(env.token.total_supply(), init_total_supply - amount_to_transfer);
    assert_eq!(env.token.get_active_balance(&env.alice), 0);
    assert_eq!(env.token.get_frozen_tokens(&env.alice), 30);
    assert_eq!(env.token.balance(&env.alice), 30);
}

#[test]
fn test_can_force_transfer_from_address1_to_address2_as_admin_and_reduce_allowance_to_zero() {
    let env = setup();
    let amount_to_transfer = 20;
    let amount_to_approve = 10;
    let expiry = env.env.ledger().sequence() + 100;
    env.token.approve(&env.alice, &env.bob, &amount_to_approve, &expiry);

    env.token.forced_transfer(&env.alice, &env.bob, &amount_to_transfer, &env.owner);

    // The allowance is fully consumed (10 < 20): capped spend takes the 10
    // that existed. No `Spend` event exists here — the allowance
    // itself is the observable.
    assert_eq!(env.token.allowance(&env.alice, &env.bob), 0);
    assert_eq!(env.token.balance(&env.alice), 30);
    assert_eq!(env.token.balance(&env.bob), 20);
}

#[test]
fn test_can_force_transfer_from_address1_to_address2_as_admin_and_reduce_allowance() {
    let env = setup();
    let amount_to_transfer = 20;
    let amount_to_approve = 30;
    let expiry = env.env.ledger().sequence() + 100;
    env.token.approve(&env.alice, &env.bob, &amount_to_approve, &expiry);

    env.token.forced_transfer(&env.alice, &env.bob, &amount_to_transfer, &env.owner);

    // Allowance sufficient (30 >= 20): 20 taken, 10 left.
    assert_eq!(env.token.allowance(&env.alice, &env.bob), 10);
    assert_eq!(env.token.balance(&env.alice), 30);
    assert_eq!(env.token.balance(&env.bob), 20);
}

#[test]
fn test_forced_transfer_without_allowance_does_not_emit_spend() {
    let env = setup();
    assert_eq!(env.token.allowance(&env.alice, &env.bob), 0);

    env.token.forced_transfer(&env.alice, &env.bob, &20, &env.owner);

    // No allowance existed, so the spend branch is skipped entirely. We have
    // no `Spend` event to assert the absence of; the allowance staying
    // at zero is the whole observable.
    assert_eq!(env.token.allowance(&env.alice, &env.bob), 0);
}

#[test]
fn test_forced_transfer_with_infinite_allowance_does_not_emit_spend() {
    let env = setup();
    env.token.approve(&env.alice, &env.bob, &i128::MAX, &u32::MAX);

    env.token.forced_transfer(&env.alice, &env.bob, &20, &env.owner);

    // An unlimited approval (matches transferFrom/burnFrom) is left untouched.
    assert_eq!(env.token.allowance(&env.alice, &env.bob), i128::MAX);
}

/// As above: the reference's burn through `forcedTransfer` is our
/// `forced_burn`, on a holder who is not frozen.
#[test]
fn test_can_force_burn_with_force_transfer_as_admin() {
    let env = setup();
    let amount_to_transfer = 20;

    env.token.forced_burn(&env.owner, &env.alice, &amount_to_transfer);

    let events = all_events(&env.env);
    assert_eq!(events.len(), 2);
    let (t0, d0) = events.get(0).unwrap();
    assert_clawback(&env.env, &t0, &d0, &env.alice, amount_to_transfer);
    let (t1, d1) = events.get(1).unwrap();
    assert_forced_burn(&env.env, &t1, &d1, &env.owner, &env.alice, amount_to_transfer);

    assert_eq!(env.token.balance(&env.alice), 30);
}

/// The reference's own "without reason" variant of the first test in this
/// context — for us the only form, since there is no reasoned overload to
/// contrast it with.
#[test]
fn test_can_force_transfer_from_address1_to_address2_as_admin_without_reason() {
    let env = setup();

    env.token.forced_transfer(&env.alice, &env.bob, &20, &env.owner);

    assert_eq!(env.token.balance(&env.alice), 30);
    assert_eq!(env.token.balance(&env.bob), 20);
}

#[test]
fn test_cannot_force_transfer_from_address1_to_address2_if_balance_not_enough() {
    let env = setup();
    assert_err!(
        env.token.try_forced_transfer(&env.alice, &env.bob, &100_000, &env.owner),
        Error::ExceedsAvailableBalance
    );
}

#[test]
fn test_cannot_force_transfer_to_the_same_address() {
    let env = setup();
    env.token.freeze_partial_tokens(&env.alice, &50, &env.owner);

    assert_err!(
        env.token.try_forced_transfer(&env.alice, &env.alice, &50, &env.owner),
        Error::SelfTransferNotAllowed
    );

    // The frozen tokens were not released by the rejected attempt.
    assert_eq!(env.token.get_frozen_tokens(&env.alice), 50);
    assert_eq!(env.token.balance(&env.alice), 50);
}

/// `FORCED_TRANSFER` is a dedicated role here (D-18), not the reference's
/// shared `DEFAULT_ADMIN_ROLE` — the assertion is `Error::Unauthorised`, not
/// an `AccessControlUnauthorizedAccount` naming a specific role.
#[test]
fn test_cannot_non_admin_transfer_funds() {
    let env = setup();
    assert_err!(
        env.token.try_forced_transfer(&env.alice, &env.bob, &20, &env.bob),
        Error::Unauthorised
    );
}

// ===========================================================================
// context('Freeze') — freeze_partial_tokens / unfreeze_partial_tokens
// ===========================================================================

mod freeze {
    use super::*;

    /// Reference `testFreeze`, shared by every `it` that freezes as `sender`.
    /// The helper's `canTransfer` predictions are not repeated here; the
    /// `can_transfer` view is asserted directly in
    /// `test_can_transfer_token_if_active_balance_is_enough`. Reads
    /// the event **immediately** after the mutating call, before any getter
    /// — `Events::all()` only exposes the last invocation's events, and a
    /// getter call is itself an invocation (`common::last_event`'s doc
    /// comment).
    fn assert_freeze(env: &TestEnv, sender: &Address) {
        assert_eq!(env.token.get_frozen_tokens(&env.alice), 0);
        assert_eq!(env.token.get_active_balance(&env.alice), INITIAL_BALANCE);

        env.token.freeze_partial_tokens(&env.alice, &FREEZE_AMOUNT, sender);

        let (topics, data) = last_event(&env.env);
        assert_tokens_frozen(&env.env, &topics, &data, &env.alice, FREEZE_AMOUNT, FREEZE_AMOUNT);
        assert_eq!(env.token.get_frozen_tokens(&env.alice), FREEZE_AMOUNT);
        assert_eq!(env.token.get_active_balance(&env.alice), INITIAL_BALANCE - FREEZE_AMOUNT);
    }

    /// Reference `testFreezeTwice`: two freezes accumulate.
    fn assert_freeze_twice(env: &TestEnv, sender: &Address) {
        assert_eq!(env.token.get_frozen_tokens(&env.alice), 0);
        env.token.freeze_partial_tokens(&env.alice, &FREEZE_AMOUNT, sender);
        env.token.freeze_partial_tokens(&env.alice, &FREEZE_AMOUNT, sender);

        let frozen = FREEZE_AMOUNT + FREEZE_AMOUNT;
        let (topics, data) = last_event(&env.env);
        assert_tokens_frozen(&env.env, &topics, &data, &env.alice, FREEZE_AMOUNT, frozen);
        assert_eq!(env.token.get_frozen_tokens(&env.alice), frozen);
        assert_eq!(env.token.get_active_balance(&env.alice), INITIAL_BALANCE - frozen);
    }

    /// Reference `testUnfreeze`: freeze, then unfreeze part of it.
    fn assert_unfreeze(env: &TestEnv, sender: &Address) {
        assert_freeze(env, sender);
        env.token.unfreeze_partial_tokens(&env.alice, &UNFREEZE_AMOUNT, sender);

        let frozen = FREEZE_AMOUNT - UNFREEZE_AMOUNT;
        let (topics, data) = last_event(&env.env);
        assert_tokens_unfrozen(&env.env, &topics, &data, &env.alice, UNFREEZE_AMOUNT, frozen);
        assert_eq!(env.token.get_frozen_tokens(&env.alice), frozen);
        assert_eq!(env.token.get_active_balance(&env.alice), INITIAL_BALANCE - frozen);
    }

    /// Reference `testUnfreezeTotalAndTransferMoreActiveBalance`: two
    /// unfreezes of `UNFREEZE_AMOUNT` each release the entire freeze.
    fn assert_unfreeze_completely_in_two_calls(env: &TestEnv, sender: &Address) {
        assert_freeze(env, sender);
        env.token.unfreeze_partial_tokens(&env.alice, &UNFREEZE_AMOUNT, sender);
        env.token.unfreeze_partial_tokens(&env.alice, &UNFREEZE_AMOUNT, sender);

        let (topics, data) = last_event(&env.env);
        assert_tokens_unfrozen(&env.env, &topics, &data, &env.alice, UNFREEZE_AMOUNT, 0);
        assert_eq!(env.token.get_frozen_tokens(&env.alice), 0);
        assert_eq!(env.token.get_active_balance(&env.alice), INITIAL_BALANCE);
    }

    /// Reference `testUnfreezeTwice`: two unfreezes of *different* amounts.
    fn assert_unfreeze_twice_different_amounts(env: &TestEnv, sender: &Address) {
        assert_freeze(env, sender);
        let second = UNFREEZE_AMOUNT - 1;
        env.token.unfreeze_partial_tokens(&env.alice, &UNFREEZE_AMOUNT, sender);
        env.token.unfreeze_partial_tokens(&env.alice, &second, sender);

        let frozen = FREEZE_AMOUNT - UNFREEZE_AMOUNT - second;
        let (topics, data) = last_event(&env.env);
        assert_tokens_unfrozen(&env.env, &topics, &data, &env.alice, second, frozen);
        assert_eq!(env.token.get_frozen_tokens(&env.alice), frozen);
        assert_eq!(env.token.get_active_balance(&env.alice), INITIAL_BALANCE - frozen);
    }

    /// A role-provider `enforcer` fixture — mint through a granted `MINTER`,
    /// then grant `ERC20_ENFORCER` to `bob`, matching every
    /// `testEnforcerRoleCan*` test's `beforeEach` + `grantRole`.
    fn enforcer_env() -> (TestEnv, Address) {
        let env = TestEnv::builder().with_role_provider().build();
        env.grant_role(&env.owner, roles::MINTER);
        let to: MuxedAddress = env.alice.clone().into();
        env.token.mint(&to, &INITIAL_BALANCE, &env.owner);
        env.grant_role(&env.bob, roles::ERC20_ENFORCER);
        let bob = env.bob.clone();
        (env, bob)
    }

    // -----------------------------------------------------------------------
    // ACCESS CONTROL
    // -----------------------------------------------------------------------

    #[test]
    fn test_admin_can_freeze_address() {
        let env = setup();
        assert_freeze(&env, &env.owner);
    }

    #[test]
    fn test_admin_can_freeze_address_twice() {
        let env = setup();
        assert_freeze_twice(&env, &env.owner);
    }

    #[test]
    fn test_enforcer_role_can_freeze_address() {
        let (env, bob) = enforcer_env();
        assert_freeze(&env, &bob);
    }

    #[test]
    fn test_admin_can_unfreeze_address() {
        let env = setup();
        assert_unfreeze(&env, &env.owner);
    }

    #[test]
    fn test_admin_can_unfreeze_address_and_transfer_more_active_balance() {
        let env = setup();
        assert_unfreeze_completely_in_two_calls(&env, &env.owner);
    }

    #[test]
    fn test_admin_can_unfreeze_address_twice() {
        let env = setup();
        assert_unfreeze_twice_different_amounts(&env, &env.owner);
    }

    #[test]
    fn test_enforcer_role_can_unfreeze_address() {
        let (env, bob) = enforcer_env();
        assert_unfreeze(&env, &bob);
    }

    /// The reference's `freezePartialTokensCompat` falls back to the plain
    /// call for a non-ERC7551 deployment — this "Reason" test is, for us,
    /// identical to `test_admin_can_freeze_address`. Kept as its own test to
    /// mirror the reference's own naming rather than declaring it a
    /// duplicate (see the module doc comment).
    #[test]
    fn test_admin_can_freeze_address_reason() {
        let env = setup();
        assert_freeze(&env, &env.owner);
    }

    #[test]
    fn test_enforcer_role_can_freeze_address_reason() {
        let (env, bob) = enforcer_env();
        assert_freeze(&env, &bob);
    }

    #[test]
    fn test_admin_can_unfreeze_address_reason() {
        let env = setup();
        assert_unfreeze(&env, &env.owner);
    }

    #[test]
    fn test_enforcer_role_can_unfreeze_address_reason() {
        let (env, bob) = enforcer_env();
        assert_unfreeze(&env, &bob);
    }

    #[test]
    fn test_cannot_non_enforcer_freeze_address() {
        let env = setup();
        assert_err!(
            env.token.try_freeze_partial_tokens(&env.alice, &FREEZE_AMOUNT, &env.bob),
            Error::Unauthorised
        );
        assert_eq!(env.token.get_frozen_tokens(&env.alice), 0);
    }

    #[test]
    fn test_cannot_non_enforcer_unfreeze_address() {
        let env = setup();
        env.token.freeze_partial_tokens(&env.alice, &FREEZE_AMOUNT, &env.owner);

        assert_err!(
            env.token.try_unfreeze_partial_tokens(&env.alice, &FREEZE_AMOUNT, &env.bob),
            Error::Unauthorised
        );
        assert_eq!(env.token.get_frozen_tokens(&env.alice), FREEZE_AMOUNT);
    }

    #[test]
    #[ignore = "platform: Soroban's Address has no zero value to construct"]
    fn test_cannot_freeze_zero_address() {
        todo!()
    }

    #[test]
    #[ignore = "platform: Soroban's Address has no zero value to construct"]
    fn test_cannot_unfreeze_zero_address() {
        todo!()
    }

    #[test]
    #[ignore = "platform: Soroban's Address has no zero value; also no data/reason overload"]
    fn test_cannot_freeze_zero_address_with_reason() {
        todo!()
    }

    #[test]
    fn test_cannot_freeze_more_than_available_balance() {
        let env = setup();
        assert_err!(
            env.token.try_freeze_partial_tokens(&env.alice, &(INITIAL_BALANCE + 1), &env.owner),
            Error::ExceedsAvailableBalance
        );
        assert_eq!(env.token.get_frozen_tokens(&env.alice), 0);
    }

    #[test]
    #[ignore = "platform: Soroban's Address has no zero value; also no data/reason overload"]
    fn test_cannot_unfreeze_zero_address_with_reason() {
        todo!()
    }

    #[test]
    fn test_cannot_unfreeze_more_than_frozen_balance() {
        let env = setup();
        env.token.freeze_partial_tokens(&env.alice, &FREEZE_AMOUNT, &env.owner);

        assert_err!(
            env.token.try_unfreeze_partial_tokens(&env.alice, &(FREEZE_AMOUNT + 1), &env.owner),
            Error::ExceedsFrozenBalance
        );
        assert_eq!(env.token.get_frozen_tokens(&env.alice), FREEZE_AMOUNT);
    }

    // -----------------------------------------------------------------------
    // COMPLIANCE CHECK
    // -----------------------------------------------------------------------

    #[test]
    fn test_cannot_transfer_more_than_active_balance() {
        let env = setup();
        let amount_to_transfer = INITIAL_BALANCE - FREEZE_AMOUNT + 1;
        env.token.freeze_partial_tokens(&env.alice, &FREEZE_AMOUNT, &env.owner);

        let to: MuxedAddress = env.bob.clone().into();
        assert_void_err!(
            env.token.try_transfer(&env.alice, &to, &amount_to_transfer),
            Error::InsufficientActiveBalance
        );
    }

    #[test]
    fn test_can_set_frozen_tokens_greater_than_balance() {
        let env = setup();
        let frozen = INITIAL_BALANCE + 1;
        env.token.set_frozen_tokens(&env.owner, &env.alice, &frozen);

        assert_eq!(env.token.get_frozen_tokens(&env.alice), frozen);
        assert_eq!(env.token.get_active_balance(&env.alice), 0);

        let to: MuxedAddress = env.bob.clone().into();
        assert_void_err!(
            env.token.try_transfer(&env.alice, &to, &1),
            Error::InsufficientActiveBalance
        );
    }

    #[test]
    fn test_can_transfer_zero_when_frozen_tokens_cover_balance() {
        let env = setup();
        let frozen = INITIAL_BALANCE + 1;
        env.token.set_frozen_tokens(&env.owner, &env.alice, &frozen);

        assert_eq!(env.token.get_active_balance(&env.alice), 0);

        // Zero-value transfer succeeds even when the active balance is zero —
        // `require_sufficient_active_balance`'s `amount == 0` early return.
        let to: MuxedAddress = env.bob.clone().into();
        env.token.transfer(&env.alice, &to, &0);
    }

    #[test]
    fn test_can_set_frozen_tokens_to_zero_from_non_zero() {
        let env = setup();
        env.token.set_frozen_tokens(&env.owner, &env.alice, &FREEZE_AMOUNT);

        env.token.set_frozen_tokens(&env.owner, &env.alice, &0);

        let (topics, data) = last_event(&env.env);
        assert_tokens_unfrozen(&env.env, &topics, &data, &env.alice, FREEZE_AMOUNT, 0);
        assert_eq!(env.token.get_frozen_tokens(&env.alice), 0);
        assert_eq!(env.token.get_active_balance(&env.alice), INITIAL_BALANCE);
    }

    #[test]
    fn test_can_forced_transfer_when_frozen_tokens_greater_than_balance() {
        let env = setup();
        let frozen = INITIAL_BALANCE + 1;
        env.token.set_frozen_tokens(&env.owner, &env.alice, &frozen);

        env.token.forced_transfer(&env.alice, &env.bob, &1, &env.owner);

        assert_eq!(env.token.balance(&env.bob), 1);
    }

    #[test]
    fn test_can_mint_to_account_after_frozen_tokens_greater_than_balance() {
        let env = setup();
        let frozen = INITIAL_BALANCE + 1;
        env.token.set_frozen_tokens(&env.owner, &env.alice, &frozen);

        let to: MuxedAddress = env.alice.clone().into();
        env.token.mint(&to, &2, &env.owner);

        assert_eq!(env.token.balance(&env.alice), INITIAL_BALANCE + 2);
        assert_eq!(env.token.get_active_balance(&env.alice), 1);
    }

    // -----------------------------------------------------------------------
    // Regression tests for NM-15/NM-17 (Nethermind AuditAgent findings on
    // CMTAT), and the zero-address group generally
    // -----------------------------------------------------------------------

    #[test]
    #[ignore = "platform: Soroban's Address has no zero value to construct"]
    fn test_cannot_set_frozen_tokens_on_zero_address() {
        todo!()
    }

    #[test]
    #[ignore = "platform: Soroban's Address has no zero value to construct"]
    fn test_set_frozen_tokens_on_zero_address_cannot_brick_mint() {
        todo!()
    }

    #[test]
    #[ignore = "platform: Soroban's Address has no zero value to construct"]
    fn test_set_frozen_tokens_on_zero_address_cannot_brick_batch_mint() {
        todo!()
    }

    #[test]
    #[ignore = "platform: Soroban's Address has no zero value to construct"]
    fn test_cannot_set_frozen_tokens_on_zero_address_even_to_zero() {
        todo!()
    }

    #[test]
    fn test_set_frozen_tokens_still_works_on_regular_address() {
        let env = setup();
        env.token.set_frozen_tokens(&env.owner, &env.alice, &FREEZE_AMOUNT);

        assert_eq!(env.token.get_frozen_tokens(&env.alice), FREEZE_AMOUNT);
        assert_eq!(env.token.get_active_balance(&env.alice), INITIAL_BALANCE - FREEZE_AMOUNT);
    }

    /// Reference `testCanTransferTokenIfActiveBalanceIsEnough`: with
    /// `FREEZE_AMOUNT` frozen, the exact active balance is transferable and one
    /// more is not.
    ///
    /// The reference grants `address3` an allowance of 20 and then asserts
    /// `canTransferFrom` for `INITIAL_BALANCE - FREEZE_AMOUNT` = 30. That only
    /// makes sense because its `canTransferFrom` never reads the allowance —
    /// and ours does not either, deliberately (`preflight.rs`), so the
    /// assertion ports unchanged rather than needing the fixture adjusted.
    #[test]
    fn test_can_transfer_token_if_active_balance_is_enough() {
        let env = setup();
        let amount = INITIAL_BALANCE - FREEZE_AMOUNT;

        // The reference's allowance step, kept so the port is faithful even
        // though neither implementation consults it here.
        let expiry = env.env.ledger().sequence() + 100;
        env.token.approve(&env.outsider, &env.alice, &20, &expiry);

        env.token.freeze_partial_tokens(&env.alice, &FREEZE_AMOUNT, &env.owner);

        assert!(env.token.can_transfer(&env.alice, &env.bob, &amount));
        assert!(env.token.can_transfer_from(&env.outsider, &env.alice, &env.bob, &amount));

        // The boundary the freeze creates: one above the active balance fails.
        assert!(!env.token.can_transfer(&env.alice, &env.bob, &(amount + 1)));

        assert_eq!(env.token.get_frozen_tokens(&env.alice), FREEZE_AMOUNT);
        assert_eq!(env.token.get_active_balance(&env.alice), amount);
    }

    #[test]
    fn test_cannot_transfer_from_token_if_active_balance_is_not_enough() {
        let env = setup();
        let amount_to_transfer = INITIAL_BALANCE - FREEZE_AMOUNT + 1;
        let expiry = env.env.ledger().sequence() + 100;
        env.token.approve(&env.alice, &env.outsider, &amount_to_transfer, &expiry);
        env.token.freeze_partial_tokens(&env.alice, &FREEZE_AMOUNT, &env.owner);

        assert_void_err!(
            env.token.try_transfer_from(&env.outsider, &env.alice, &env.bob, &amount_to_transfer),
            Error::InsufficientActiveBalance
        );
    }
}

// ===========================================================================
// context('Set Address Frozen') — set_frozen_tokens
// ===========================================================================

mod set_frozen_tokens {
    use super::*;

    /// Reference `testSetFrozenTokens_Freeze`. Reads the event immediately
    /// after the mutating call — see `freeze::assert_freeze`'s doc comment.
    fn assert_freeze(env: &TestEnv, sender: &Address) {
        assert_eq!(env.token.get_frozen_tokens(&env.alice), 0);
        env.token.set_frozen_tokens(sender, &env.alice, &FREEZE_AMOUNT);

        let (topics, data) = last_event(&env.env);
        assert_tokens_frozen(&env.env, &topics, &data, &env.alice, FREEZE_AMOUNT, FREEZE_AMOUNT);
        assert_eq!(env.token.get_frozen_tokens(&env.alice), FREEZE_AMOUNT);
        assert_eq!(env.token.get_active_balance(&env.alice), INITIAL_BALANCE - FREEZE_AMOUNT);
    }

    /// Reference `testSetFrozenTokens_Unfreeze`: `setFrozenTokens` to a lower
    /// value than currently frozen.
    fn assert_unfreeze(env: &TestEnv, sender: &Address) {
        assert_freeze(env, sender);
        let frozen = FREEZE_AMOUNT - UNFREEZE_AMOUNT;
        env.token.set_frozen_tokens(sender, &env.alice, &frozen);

        let (topics, data) = last_event(&env.env);
        assert_tokens_unfrozen(&env.env, &topics, &data, &env.alice, UNFREEZE_AMOUNT, frozen);
        assert_eq!(env.token.get_frozen_tokens(&env.alice), frozen);
    }

    fn enforcer_env() -> (TestEnv, Address) {
        let env = TestEnv::builder().with_role_provider().build();
        env.grant_role(&env.owner, roles::MINTER);
        let to: MuxedAddress = env.alice.clone().into();
        env.token.mint(&to, &INITIAL_BALANCE, &env.owner);
        env.grant_role(&env.bob, roles::ERC20_ENFORCER);
        let bob = env.bob.clone();
        (env, bob)
    }

    #[test]
    fn test_admin_can_freeze_address() {
        let env = setup();
        assert_freeze(&env, &env.owner);
    }

    /// Reference `testSetFrozenTokens_FreezeWithTokenFrozen`: setting the
    /// same value that is already frozen is a no-op the reference rejects
    /// rather than silently accepting ([`Error::FrozenTokensUnchanged`]).
    #[test]
    fn test_admin_can_freeze_address_with_token_frozen() {
        let env = setup();
        assert_freeze(&env, &env.owner);

        assert_err!(
            env.token.try_set_frozen_tokens(&env.owner, &env.alice, &FREEZE_AMOUNT),
            Error::FrozenTokensUnchanged
        );
    }

    /// Reference `testSetFrozenTokens_FreezeWithTokenFrozenDifferentLess`:
    /// re-setting to one less than the current value takes the unfreeze
    /// branch of `set_frozen_tokens`.
    #[test]
    fn test_admin_can_freeze_address_with_token_frozen_different_less() {
        let env = setup();
        assert_freeze(&env, &env.owner);
        let new_amount = FREEZE_AMOUNT - 1;

        env.token.set_frozen_tokens(&env.owner, &env.alice, &new_amount);

        let (topics, data) = last_event(&env.env);
        assert_tokens_unfrozen(&env.env, &topics, &data, &env.alice, 1, new_amount);
        assert_eq!(env.token.get_frozen_tokens(&env.alice), new_amount);
        assert_eq!(env.token.get_active_balance(&env.alice), INITIAL_BALANCE - new_amount);
    }

    /// Reference `testSetFrozenTokens_FreezeWithTokenFrozenDifferentMore`:
    /// the freeze branch, symmetric to the above.
    #[test]
    fn test_admin_can_freeze_address_with_token_frozen_different_more() {
        let env = setup();
        assert_freeze(&env, &env.owner);
        let new_amount = FREEZE_AMOUNT + 1;

        env.token.set_frozen_tokens(&env.owner, &env.alice, &new_amount);

        let (topics, data) = last_event(&env.env);
        assert_tokens_frozen(&env.env, &topics, &data, &env.alice, 1, new_amount);
        assert_eq!(env.token.get_frozen_tokens(&env.alice), new_amount);
        assert_eq!(env.token.get_active_balance(&env.alice), INITIAL_BALANCE - new_amount);
    }

    #[test]
    fn test_enforcer_role_can_freeze_address() {
        let (env, bob) = enforcer_env();
        assert_freeze(&env, &bob);
    }

    #[test]
    fn test_admin_can_unfreeze_address() {
        let env = setup();
        assert_unfreeze(&env, &env.owner);
    }

    #[test]
    fn test_enforcer_role_can_unfreeze_address() {
        let (env, bob) = enforcer_env();
        assert_unfreeze(&env, &bob);
    }

    #[test]
    fn test_cannot_non_enforcer_set_frozen_tokens() {
        let env = setup();
        assert_err!(
            env.token.try_set_frozen_tokens(&env.bob, &env.alice, &FREEZE_AMOUNT),
            Error::Unauthorised
        );
        assert_eq!(env.token.get_frozen_tokens(&env.alice), 0);
    }

    #[test]
    fn test_cannot_transfer_more_than_active_balance() {
        let env = setup();
        let amount_to_transfer = INITIAL_BALANCE - FREEZE_AMOUNT + 1;
        env.token.set_frozen_tokens(&env.owner, &env.alice, &FREEZE_AMOUNT);

        let to: MuxedAddress = env.bob.clone().into();
        assert_void_err!(
            env.token.try_transfer(&env.alice, &to, &amount_to_transfer),
            Error::InsufficientActiveBalance
        );
    }

    /// Reference `testCanTransferTokenIfActiveBalanceIsEnough`: with
    /// `FREEZE_AMOUNT` frozen, the exact active balance is transferable and one
    /// more is not.
    ///
    /// The reference grants `address3` an allowance of 20 and then asserts
    /// `canTransferFrom` for `INITIAL_BALANCE - FREEZE_AMOUNT` = 30. That only
    /// makes sense because its `canTransferFrom` never reads the allowance —
    /// and ours does not either, deliberately (`preflight.rs`), so the
    /// assertion ports unchanged rather than needing the fixture adjusted.
    #[test]
    fn test_can_transfer_token_if_active_balance_is_enough() {
        let env = setup();
        let amount = INITIAL_BALANCE - FREEZE_AMOUNT;

        // The reference's allowance step, kept so the port is faithful even
        // though neither implementation consults it here.
        let expiry = env.env.ledger().sequence() + 100;
        env.token.approve(&env.outsider, &env.alice, &20, &expiry);

        env.token.set_frozen_tokens(&env.owner, &env.alice, &FREEZE_AMOUNT);

        assert!(env.token.can_transfer(&env.alice, &env.bob, &amount));
        assert!(env.token.can_transfer_from(&env.outsider, &env.alice, &env.bob, &amount));

        // The boundary the freeze creates: one above the active balance fails.
        assert!(!env.token.can_transfer(&env.alice, &env.bob, &(amount + 1)));

        assert_eq!(env.token.get_frozen_tokens(&env.alice), FREEZE_AMOUNT);
        assert_eq!(env.token.get_active_balance(&env.alice), amount);
    }

    #[test]
    fn test_cannot_transfer_from_token_if_active_balance_is_not_enough() {
        let env = setup();
        let amount_to_transfer = INITIAL_BALANCE - FREEZE_AMOUNT + 1;
        let expiry = env.env.ledger().sequence() + 100;
        env.token.approve(&env.alice, &env.outsider, &amount_to_transfer, &expiry);
        env.token.set_frozen_tokens(&env.owner, &env.alice, &FREEZE_AMOUNT);

        assert_void_err!(
            env.token.try_transfer_from(&env.outsider, &env.alice, &env.bob, &amount_to_transfer),
            Error::InsufficientActiveBalance
        );
    }
}
