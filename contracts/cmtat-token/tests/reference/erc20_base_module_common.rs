//! Ported from CMTA/CMTAT `test/common/ERC20BaseModuleCommon.js`
//! at v3.3.0-rc3 (`658672f1`). MPL-2.0.
//! https://github.com/CMTA/CMTAT
//!
//! Reference structure: eight `context` blocks — Token structure, Token Name,
//! ERC20 approval / approve, Token Symbol, Balance, Allowance, Transfer,
//! transferFrom — reproduced here as section headers, in the reference's own
//! order, except the last two (see below).
//!
//! # Where this port deliberately differs
//!
//! - **The fixture is the reference's own.** The `Transfer` and
//!   `transferFrom` contexts' four fixture-dependent tests use
//!   `mint_token_amounts_fixture` (below) rather than a substitute. `Balance`
//!   context's `testHasTheCorrectBalanceBatch` is blocked — not on `mint`,
//!   but on `batchBalanceOf`, which has no counterpart on this contract (see
//!   below).
//! - **Two tests deliberately approve *more* than they transfer** —
//!   `testCannotTransferByAnotherAccountWithInsufficientBalance` (under
//!   `Transfer`, approves 1000 against a transfer of 50) and
//!   `testCannotTransferMoreTokensThanOwn` (under `transferFrom`, approves
//!   exactly the 50 transferred). Both are written that way in the reference
//!   specifically so the **balance** check fails, not the allowance one. Both
//!   are ported without the fixture and keep that intent: `alice` holds zero,
//!   the allowance covers the amount either way, and the rejection comes from
//!   `balance::update`'s `InsufficientBalance`.
//! - **A genuine name collision.** Two reference tests share the exact name
//!   `testTransferFromOneAccountToAnother` — one under `Transfer` (calling
//!   plain `.transfer()`), one under `transferFrom` (calling
//!   `.transferFrom()`). The two contexts are Rust `mod`s below, `transfer`
//!   and `transfer_from`, specifically so both can keep
//!   `test_transfer_from_one_account_to_another` as their name rather than
//!   one of them being invented to avoid the clash.
//! - **No per-role revert code.** The reference asserts
//!   `AccessControlUnauthorizedAccount(address1, DEFAULT_ADMIN_ROLE)`; we have
//!   no per-role error (`errors.rs`), so an unauthorised `set_name` /
//!   `set_symbol` surfaces `Error::Unauthorised` regardless of which role was
//!   missing.
//! - **No `batchBalanceOf`.** Not part of SEP-41 and not built on this
//!   contract at all; `testHasTheCorrectBalanceBatch` is ignored for that
//!   reason alone — the missing entry point is the only blocker.
//! - **The three `ERC20 approval / approve` tests** (exercising `pause` /
//!   `setAddressFrozen`) are real. The reference checks `_canSend(spender)`,
//!   so a frozen *spender* is refused as a frozen owner is, with
//!   `AddressFrozen`; see `validate_approve`'s own comment on that reading.

#![allow(unused_imports)]

use soroban_sdk::{
    testutils::{Address as _, Ledger as _},
    Address, Map, MuxedAddress, String, Symbol, TryFromVal, Val, Vec,
};

use cmtat_token::Error;

use crate::common::{last_event, sep41_approve, topic_symbol, TestEnv};
use crate::{assert_err, assert_void_err};

// ===========================================================================
// context('Token structure')
// ===========================================================================

#[test]
fn test_has_the_defined_name() {
    let env = TestEnv::builder().name("CMTA Token").build();
    assert_eq!(env.token.name(), String::from_str(&env.env, "CMTA Token"));
}

#[test]
fn test_has_the_defined_symbol() {
    let env = TestEnv::builder().symbol("CMTAT").build();
    assert_eq!(env.token.symbol(), String::from_str(&env.env, "CMTAT"));
}

#[test]
fn test_decimals_equal_0() {
    let env = TestEnv::default();
    assert_eq!(env.token.decimals(), 0);
}

// ===========================================================================
// context('Token Name')
// ===========================================================================

#[test]
fn test_admin_can_update_name() {
    let env = TestEnv::default();
    let new_name = String::from_str(&env.env, "New Name");
    env.token.set_name(&env.owner, &new_name);
    // JS asserts a `Name` event, `withArgs(NEW_NAME, NEW_NAME)` — the
    // reference duplicates the value (indexed hash + plain string) to make a
    // dynamic-length type filterable; this contract carries it once
    // (`events.rs`'s module doc comment).
    let (topics, data) = last_event(&env.env);
    assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "name"));
    let map = Map::<Symbol, Val>::try_from_val(&env.env, &data).unwrap();
    let emitted =
        String::try_from_val(&env.env, &map.get(Symbol::new(&env.env, "name")).unwrap()).unwrap();
    assert_eq!(emitted, new_name);
    assert_eq!(env.token.name(), new_name);
}

#[test]
fn test_cannot_non_admin_update_name() {
    let env = TestEnv::default();
    let attempted = String::from_str(&env.env, "New Name");
    assert_err!(env.token.try_set_name(&env.outsider, &attempted), Error::Unauthorised);
    // Unchanged after the failed update.
    assert_eq!(env.token.name(), String::from_str(&env.env, "Test Security Token"));
}

// ===========================================================================
// context('ERC20 approval / approve')
// ===========================================================================

#[test]
fn test_cannot_approve_if_paused() {
    let env = TestEnv::default();
    env.token.pause(&env.owner);

    assert_void_err!(env.token.try_approve(&env.owner, &env.alice, &20, &0), Error::Paused);
}

/// A frozen *owner* of the allowance is refused with `AddressFrozen`, as a
/// frozen spender is in `test_cannot_approve_if_spender_is_frozen` below.
#[test]
fn test_cannot_approve_if_owner_is_frozen() {
    let env = TestEnv::default();
    env.token.set_address_frozen(&env.alice, &true, &env.owner);

    let expiry = env.env.ledger().sequence() + 100;
    assert_void_err!(
        env.token.try_approve(&env.alice, &env.outsider, &20, &expiry),
        Error::AddressFrozen
    );
}

#[test]
fn test_cannot_approve_if_spender_is_frozen() {
    let env = TestEnv::default();
    env.token.set_address_frozen(&env.outsider, &true, &env.owner);

    let expiry = env.env.ledger().sequence() + 100;
    assert_void_err!(
        env.token.try_approve(&env.alice, &env.outsider, &20, &expiry),
        Error::AddressFrozen
    );
}

// ===========================================================================
// context('Token Symbol')
// ===========================================================================

#[test]
fn test_admin_can_update_symbol() {
    let env = TestEnv::default();
    let new_symbol = String::from_str(&env.env, "New Symbol");
    env.token.set_symbol(&env.owner, &new_symbol);
    // JS asserts a `Symbol` event, `withArgs(NEW_SYMBOL, NEW_SYMBOL)` — same
    // duplication note as `test_admin_can_update_name` above.
    let (topics, data) = last_event(&env.env);
    assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "symbol"));
    let map = Map::<Symbol, Val>::try_from_val(&env.env, &data).unwrap();
    let emitted =
        String::try_from_val(&env.env, &map.get(Symbol::new(&env.env, "symbol")).unwrap()).unwrap();
    assert_eq!(emitted, new_symbol);
    assert_eq!(env.token.symbol(), new_symbol);
}

#[test]
fn test_cannot_non_admin_update_symbol() {
    let env = TestEnv::default();
    let attempted = String::from_str(&env.env, "New Symbol");
    assert_err!(env.token.try_set_symbol(&env.outsider, &attempted), Error::Unauthorised);
    assert_eq!(env.token.symbol(), String::from_str(&env.env, "TST"));
}

// ===========================================================================
// context('Balance')
// ===========================================================================

/// No `batchBalanceOf` exists on this contract at all — not part of SEP-41,
/// not built. The missing entry point is the only blocker.
#[test]
#[ignore = "not implemented: no batch_balance_of entry point"]
fn test_has_the_correct_balance_batch() {
    todo!()
}

// ===========================================================================
// context('Allowance')
// ===========================================================================
// address1 -> address3, mapped to alice -> outsider. None of these three need
// a balance.

#[test]
fn test_approve_allowance() {
    let env = TestEnv::default();
    assert_eq!(env.token.allowance(&env.alice, &env.outsider), 0);

    let expiry = env.env.ledger().sequence() + 100;
    env.token.approve(&env.alice, &env.outsider, &20, &expiry);
    // JS asserts an `Approval` event, `withArgs(address1, address3, AMOUNT)`.
    // This contract's `approve` event also carries `live_until_ledger` (the
    // allowance expiry); the reference has no such field, so only `amount` is checked
    // here, matching the reference's own assertion scope.
    let (topics, data) = last_event(&env.env);
    assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "approve"));
    assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.alice);
    assert_eq!(Address::try_from_val(&env.env, &topics.get(2).unwrap()).unwrap(), env.outsider);
    assert_eq!(sep41_approve(&env.env, &data).0, 20);
    assert_eq!(env.token.allowance(&env.alice, &env.outsider), 20);
}

#[test]
fn test_redefined_allowance_with_approve() {
    let env = TestEnv::default();
    let expiry = env.env.ledger().sequence() + 100;
    assert_eq!(env.token.allowance(&env.alice, &env.outsider), 0);

    env.token.approve(&env.alice, &env.outsider, &20, &expiry);
    assert_eq!(env.token.allowance(&env.alice, &env.outsider), 20);

    env.token.approve(&env.alice, &env.outsider, &50, &expiry);
    // JS asserts an `Approval` event on this second, redefining approve —
    // the same scope note as `test_approve_allowance` applies.
    let (topics, data) = last_event(&env.env);
    assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "approve"));
    assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.alice);
    assert_eq!(Address::try_from_val(&env.env, &topics.get(2).unwrap()).unwrap(), env.outsider);
    assert_eq!(sep41_approve(&env.env, &data).0, 50);
    assert_eq!(env.token.allowance(&env.alice, &env.outsider), 50);
}

#[test]
fn test_approve_zero_value() {
    let env = TestEnv::default();
    env.token.approve(&env.alice, &env.outsider, &0, &0);
    // JS asserts an `Approval` event, `withArgs(address1, address3, 0)`.
    let (topics, data) = last_event(&env.env);
    assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "approve"));
    assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.alice);
    assert_eq!(Address::try_from_val(&env.env, &topics.get(2).unwrap()).unwrap(), env.outsider);
    assert_eq!(sep41_approve(&env.env, &data).0, 0);
    assert_eq!(env.token.allowance(&env.alice, &env.outsider), 0);
}

// ===========================================================================
// context('Transfer')
// ===========================================================================
// Nested as a `mod`, along with `transfer_from` below, purely so the
// reference's genuinely duplicated test name can be ported without inventing
// one — see the module doc comment.

/// Reference `beforeEach`, shared by `Transfer` and `transferFrom`:
/// `TOKEN_AMOUNTS = [31n, 32n, 33n]` minted to `address1`/`address2`/`address3`
/// — `alice`/`bob`/`outsider` here.
fn mint_token_amounts_fixture(env: &TestEnv) {
    let to_alice: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to_alice, &31, &env.owner);
    let to_bob: MuxedAddress = env.bob.clone().into();
    env.token.mint(&to_bob, &32, &env.owner);
    let to_outsider: MuxedAddress = env.outsider.clone().into();
    env.token.mint(&to_outsider, &33, &env.owner);
}

mod transfer {
    use super::*;

    #[test]
    fn test_transfer_from_one_account_to_another() {
        let env = TestEnv::default();
        mint_token_amounts_fixture(&env);

        let to: MuxedAddress = env.bob.clone().into();
        env.token.transfer(&env.alice, &to, &11);
        // JS asserts a `Transfer` event, `withArgs(address1, address2, AMOUNT)`.
        let (topics, data) = last_event(&env.env);
        assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "transfer"));
        assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.alice);
        assert_eq!(Address::try_from_val(&env.env, &topics.get(2).unwrap()).unwrap(), env.bob);
        assert_eq!(i128::try_from_val(&env.env, &data).unwrap(), 11);

        assert_eq!(env.token.balance(&env.alice), 20);
        assert_eq!(env.token.balance(&env.bob), 43);
        assert_eq!(env.token.balance(&env.outsider), 33);
        assert_eq!(env.token.total_supply(), 96);
    }

    /// Runs without the fixture: `alice` holds nothing, so any non-zero
    /// transfer exceeds "their tokens".
    #[test]
    fn test_cannot_transfer_more_tokens_than_own() {
        let env = TestEnv::default();
        let to: MuxedAddress = env.bob.clone().into();
        assert_void_err!(env.token.try_transfer(&env.alice, &to, &50), Error::InsufficientBalance);
    }

    #[test]
    fn test_can_transfer_zero_value() {
        let env = TestEnv::default();
        let to: MuxedAddress = env.bob.clone().into();
        env.token.transfer(&env.alice, &to, &0);
        // JS asserts a `Transfer` event, `withArgs(address1, address2, 0)`.
        let (topics, data) = last_event(&env.env);
        assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "transfer"));
        assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.alice);
        assert_eq!(Address::try_from_val(&env.env, &topics.get(2).unwrap()).unwrap(), env.bob);
        assert_eq!(i128::try_from_val(&env.env, &data).unwrap(), 0);
        assert_eq!(env.token.balance(&env.alice), 0);
        assert_eq!(env.token.balance(&env.bob), 0);
    }

    /// Not rejected merely for being a self-transfer — unlike
    /// `forced_transfer`, which rejects `from == to` for an unrelated reason
    /// (the frozen-accounting adjustment that precedes it, D-2).
    #[test]
    fn test_can_transfer_to_self() {
        // The reference transfers a **non-zero** amount to self and asserts the
        // balance is unchanged — the point being that the debit and the credit
        // land on the same account and cancel, not that nothing happened. A
        // zero-amount stand-in would make "balance unchanged" trivially true
        // and would pass against a contract whose self-transfer destroyed the
        // tokens. Contrast `test_can_transfer_zero_value`, where the reference
        // really does send 0 and the zero is the subject of the test.
        let env = TestEnv::default();
        mint_token_amounts_fixture(&env);
        let to: MuxedAddress = env.alice.clone().into();
        env.token.transfer(&env.alice, &to, &1);

        // Read the event *before* any other call: `Events::all()` returns only
        // what the **last contract invocation** published, and `balance()` is
        // itself an invocation, so asserting the balance first would leave
        // nothing to inspect.
        let (topics, data) = last_event(&env.env);
        assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "transfer"));
        assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.alice);
        assert_eq!(Address::try_from_val(&env.env, &topics.get(2).unwrap()).unwrap(), env.alice);
        assert_eq!(i128::try_from_val(&env.env, &data).unwrap(), 1);

        // Unchanged: the debit and the credit land on the same account.
        assert_eq!(env.token.balance(&env.alice), 31);
    }

    #[test]
    fn test_transfer_by_another_account_with_the_right_allowance() {
        let env = TestEnv::default();
        mint_token_amounts_fixture(&env);

        let expiry = env.env.ledger().sequence() + 100;
        env.token.approve(&env.alice, &env.outsider, &20, &expiry);
        env.token.transfer_from(&env.outsider, &env.alice, &env.bob, &11);
        // JS asserts a `Transfer` event, `withArgs(address1, address2, AMOUNT)`,
        // and a `Spend(address1, address3, AMOUNT)` event. SEP-41 has no
        // `Spend` event and this contract does not emit one; the observable
        // equivalent asserted here is that the allowance decreased by the
        // spent amount.
        let (topics, data) = last_event(&env.env);
        assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "transfer"));
        assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.alice);
        assert_eq!(Address::try_from_val(&env.env, &topics.get(2).unwrap()).unwrap(), env.bob);
        assert_eq!(i128::try_from_val(&env.env, &data).unwrap(), 11);
        assert_eq!(env.token.allowance(&env.alice, &env.outsider), 9);

        assert_eq!(env.token.balance(&env.alice), 20);
        assert_eq!(env.token.balance(&env.bob), 43);
        assert_eq!(env.token.balance(&env.outsider), 33);
        assert_eq!(env.token.total_supply(), 96);
    }

    #[test]
    fn test_cannot_transfer_by_another_account_with_insufficient_allowance() {
        let env = TestEnv::default();
        let expiry = env.env.ledger().sequence() + 100;
        env.token.approve(&env.alice, &env.outsider, &20, &expiry);
        assert_void_err!(
            env.token.try_transfer_from(&env.outsider, &env.alice, &env.bob, &31),
            Error::InsufficientAllowance
        );
    }

    /// The reference deliberately approves *more* than the transfer amount
    /// (1000 against a transfer of 50) — its own intent is to exercise the
    /// balance check, not the allowance one. The test runs without the
    /// fixture: `alice` holds zero, the allowance covers the amount, and the
    /// rejection comes from `balance::update`.
    #[test]
    fn test_cannot_transfer_by_another_account_with_insufficient_balance() {
        let env = TestEnv::default();
        let expiry = env.env.ledger().sequence() + 100;
        env.token.approve(&env.alice, &env.outsider, &1000, &expiry);
        assert_void_err!(
            env.token.try_transfer_from(&env.outsider, &env.alice, &env.bob, &50),
            Error::InsufficientBalance
        );
    }
}

// ===========================================================================
// context('transferFrom')
// ===========================================================================

mod transfer_from {
    use super::*;

    /// Same reference name as `transfer::test_transfer_from_one_account_to_another`
    /// — see the module doc comment. This one calls `.transferFrom()` rather
    /// than plain `.transfer()`, and — unlike its `transfer` namesake — the
    /// reference approves exactly the transfer amount (11) rather than a
    /// larger figure, and asserts the allowance is fully consumed.
    #[test]
    fn test_transfer_from_one_account_to_another() {
        let env = TestEnv::default();
        mint_token_amounts_fixture(&env);

        let expiry = env.env.ledger().sequence() + 100;
        env.token.approve(&env.alice, &env.outsider, &11, &expiry);
        env.token.transfer_from(&env.outsider, &env.alice, &env.bob, &11);
        // JS asserts a `Transfer` event, `withArgs(address1, address2, AMOUNT)`.
        let (topics, data) = last_event(&env.env);
        assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "transfer"));
        assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.alice);
        assert_eq!(Address::try_from_val(&env.env, &topics.get(2).unwrap()).unwrap(), env.bob);
        assert_eq!(i128::try_from_val(&env.env, &data).unwrap(), 11);

        assert_eq!(env.token.balance(&env.alice), 20);
        assert_eq!(env.token.balance(&env.bob), 43);
        assert_eq!(env.token.balance(&env.outsider), 33);
        assert_eq!(env.token.total_supply(), 96);
        assert_eq!(env.token.allowance(&env.alice, &env.outsider), 0);
    }

    /// The reference approves exactly the transfer amount (50), so — unlike
    /// `transfer::test_cannot_transfer_by_another_account_with_insufficient_allowance`
    /// — the rejection is meant to come from the balance check, and that is
    /// exactly what happens against `alice`'s real (zero) balance.
    #[test]
    fn test_cannot_transfer_more_tokens_than_own() {
        let env = TestEnv::default();
        let expiry = env.env.ledger().sequence() + 100;
        env.token.approve(&env.alice, &env.outsider, &50, &expiry);
        assert_void_err!(
            env.token.try_transfer_from(&env.outsider, &env.alice, &env.bob, &50),
            Error::InsufficientBalance
        );
    }

    /// `spend_allowance` treats a zero amount as a no-op *before* even
    /// reading the entry, so this succeeds with no prior `approve` at all.
    #[test]
    fn test_can_transfer_from_zero_value() {
        let env = TestEnv::default();
        env.token.transfer_from(&env.outsider, &env.alice, &env.bob, &0);
        // JS asserts a `Transfer` event, `withArgs(address1, address2, 0)`.
        let (topics, data) = last_event(&env.env);
        assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "transfer"));
        assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.alice);
        assert_eq!(Address::try_from_val(&env.env, &topics.get(2).unwrap()).unwrap(), env.bob);
        assert_eq!(i128::try_from_val(&env.env, &data).unwrap(), 0);
        assert_eq!(env.token.balance(&env.alice), 0);
        assert_eq!(env.token.balance(&env.bob), 0);
    }

    /// A genuine non-zero spend, to prove the allowance actually decremented
    /// by 1 — a zero-value spend (as in `test_can_transfer_from_zero_value`
    /// above) never touches the allowance entry at all.
    #[test]
    fn test_can_transfer_from_to_self() {
        let env = TestEnv::default();
        mint_token_amounts_fixture(&env);

        let expiry = env.env.ledger().sequence() + 100;
        env.token.approve(&env.alice, &env.outsider, &1, &expiry);
        env.token.transfer_from(&env.outsider, &env.alice, &env.alice, &1);
        // JS asserts a `Transfer` event, `withArgs(address1, address1, 1)`.
        let (topics, data) = last_event(&env.env);
        assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "transfer"));
        assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.alice);
        assert_eq!(Address::try_from_val(&env.env, &topics.get(2).unwrap()).unwrap(), env.alice);
        assert_eq!(i128::try_from_val(&env.env, &data).unwrap(), 1);

        assert_eq!(env.token.balance(&env.alice), 31);
        assert_eq!(env.token.allowance(&env.alice, &env.outsider), 0);
    }
}
