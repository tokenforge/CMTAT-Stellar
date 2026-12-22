//! Enforcement module — mandatory. Spec §3.1.2, items 12-14.
//!
//! > "Rationale: The issuer (or a third party appointed by it) must be in a
//! > position to freeze a specific ledger address (as opposed to pausing the
//! > whole smart contract) in case of suspicious activity."

#![allow(unused_imports)]

use soroban_sdk::{
    testutils::{Address as _, Ledger as _},
    Address, MuxedAddress,
};

use cmtat_token::Error;

use crate::common::TestEnv;
use crate::{assert_err, assert_void_err};

// ===========================================================================
// Item 12 — Freeze
// ===========================================================================
// "Prevent any token from being transferred to or from a given address until
//  Unfreeze is called."

/// "**from** a given address".
#[test]
fn item_12_freeze_blocks_transfers_out_of_the_address() {
    let env = TestEnv::default();
    let to_alice: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to_alice, &100, &env.owner);
    env.token.set_address_frozen(&env.alice, &true, &env.owner);

    let to_bob: MuxedAddress = env.bob.clone().into();
    assert_void_err!(env.token.try_transfer(&env.alice, &to_bob, &10), Error::AddressFrozen);
    assert_eq!(env.token.balance(&env.alice), 100);
}

/// "**to** a given address" — the direction implementers most often miss, since
/// freezing intuitively reads as blocking the holder rather than protecting
/// against receipt.
#[test]
fn item_12_freeze_blocks_transfers_into_the_address() {
    let env = TestEnv::default();
    let to_alice: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to_alice, &100, &env.owner);
    env.token.set_address_frozen(&env.bob, &true, &env.owner);

    let to_bob: MuxedAddress = env.bob.clone().into();
    assert_void_err!(env.token.try_transfer(&env.alice, &to_bob, &10), Error::AddressFrozen);
    assert_eq!(env.token.balance(&env.bob), 0);
}

/// "Prevent **any** token from being transferred" — the delegated path is not
/// an exception. Freezes the **spender**, not either party to the transfer —
/// the check the delegated path alone makes (`validate::validate_transfer`'s
/// `TransferKind::Delegated` branch).
#[test]
fn item_12_freeze_blocks_the_delegated_transfer_path() {
    let env = TestEnv::default();
    let to_alice: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to_alice, &100, &env.owner);
    let spender = Address::generate(&env.env);
    let expiry = env.env.ledger().sequence();
    env.token.approve(&env.alice, &spender, &50, &(expiry + 100));
    env.token.set_address_frozen(&spender, &true, &env.owner);

    assert_void_err!(
        env.token.try_transfer_from(&spender, &env.alice, &env.bob, &10),
        Error::AddressFrozen
    );
    assert_eq!(env.token.balance(&env.alice), 100);
    assert_eq!(env.token.balance(&env.bob), 0);
}

/// The rationale sentence: freezing an address is "as opposed to pausing the
/// whole smart contract", so unrelated holders keep transacting.
#[test]
fn item_12_freeze_does_not_affect_other_addresses() {
    let env = TestEnv::default();
    let to_alice: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to_alice, &100, &env.owner);
    let to_bob: MuxedAddress = env.bob.clone().into();
    env.token.mint(&to_bob, &100, &env.owner);
    env.token.set_address_frozen(&env.alice, &true, &env.owner);

    // Bob, uninvolved in the freeze, still transacts freely.
    let to_owner: MuxedAddress = env.owner.clone().into();
    env.token.transfer(&env.bob, &to_owner, &10);
    assert_eq!(env.token.balance(&env.bob), 90);
    assert_eq!(env.token.balance(&env.owner), 10);
}

// ===========================================================================
// Item 13 — Unfreeze
// ===========================================================================
// "Allow transfer of tokens again."

#[test]
fn item_13_unfreeze_restores_outgoing_transfers() {
    let env = TestEnv::default();
    let to_alice: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to_alice, &100, &env.owner);
    env.token.set_address_frozen(&env.alice, &true, &env.owner);
    let to_bob: MuxedAddress = env.bob.clone().into();
    assert_void_err!(env.token.try_transfer(&env.alice, &to_bob, &10), Error::AddressFrozen);

    env.token.set_address_frozen(&env.alice, &false, &env.owner);
    env.token.transfer(&env.alice, &to_bob, &10);

    assert_eq!(env.token.balance(&env.alice), 90);
    assert_eq!(env.token.balance(&env.bob), 10);
}

#[test]
fn item_13_unfreeze_restores_incoming_transfers() {
    let env = TestEnv::default();
    let to_alice: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to_alice, &100, &env.owner);
    env.token.set_address_frozen(&env.bob, &true, &env.owner);
    let to_bob: MuxedAddress = env.bob.clone().into();
    assert_void_err!(env.token.try_transfer(&env.alice, &to_bob, &10), Error::AddressFrozen);

    env.token.set_address_frozen(&env.bob, &false, &env.owner);
    env.token.transfer(&env.alice, &to_bob, &10);

    assert_eq!(env.token.balance(&env.alice), 90);
    assert_eq!(env.token.balance(&env.bob), 10);
}

// ===========================================================================
// Item 14 — Know frozen status
// ===========================================================================
// "Allows the issuer and token holder to know whether a particular address is
//  frozen. This function must be accessible, at a minimum, to the issuer and
//  the target token holder. On public blockchains, the function should
//  generally be available to everyone, since all data is publicly visible."
//
// `is_frozen` takes no `caller` argument and calls no `require_auth` — so
// there is nothing "the issuer" or "the target holder" grants that a stranger
// lacks; the tests below each build (or drop into) an environment with **no
// mocked authorisations** before the read: with auths
// mocked, a round-tripping getter would pass even if it secretly required
// authorisation, proving nothing about *who may call it*. Without mocking, any
// `require_auth` on the read path would abort the call — passing here is the
// evidence there is none.
//
// **The two named-audience tests differ by *subject*, not by caller, and that
// is a platform fact rather than a weak test.** The spec names two parties who
// must have access; Soroban gives a view function no caller to distinguish
// them by, so there is no dimension along which an "issuer" read and a "holder"
// read could diverge. What each test can still establish is the access its
// clause actually needs: that the issuer can observe **any** address, and that
// a holder can observe **their own**. Do not collapse them into one on the
// grounds that they exercise the same code path — they cover two clauses of one
// requirement sentence, and two byte-identical bodies would promise
// differentiated coverage they cannot deliver.

/// "must be accessible, at a minimum, to **the issuer**" — who needs to observe
/// the enforcement action they took, on any address rather than one of their
/// own. Reads both a frozen and an unfrozen account: a getter that returned a
/// constant would satisfy only one of the two.
#[test]
fn item_14_frozen_status_is_readable_by_the_issuer() {
    let env = TestEnv::default();
    env.token.set_address_frozen(&env.alice, &true, &env.owner);

    env.stop_mocking_auths();
    assert!(env.token.is_frozen(&env.alice));
    assert!(!env.token.is_frozen(&env.bob));
}

/// "and **the target token holder**" — each holder can observe their own
/// status, and sees their own rather than another's.
#[test]
fn item_14_frozen_status_is_readable_by_the_target_holder() {
    let env = TestEnv::default();
    env.token.set_address_frozen(&env.alice, &true, &env.owner);

    // No authorisation of any kind is active for either read.
    env.stop_mocking_auths();
    // Alice — the frozen address itself — reading her own status.
    assert!(env.token.is_frozen(&env.alice));
    // Bob, an unfrozen holder, reading his: the freeze is per-address, so the
    // target holder's own status is what they get back, not the token's.
    assert!(!env.token.is_frozen(&env.bob));
}

/// "On public blockchains, the function should generally be available to
/// everyone, since all data is publicly visible." Soroban contract data is
/// publicly readable, so the public-blockchain guidance applies directly and
/// the minimum-access requirement is satisfied trivially. Recorded reading —
/// `docs/conformance.md`.
#[test]
fn item_14_frozen_status_is_publicly_readable() {
    let env = TestEnv::builder().without_mocked_auths().build();
    // A stranger with no relationship to the token, the issuer, or the target
    // address at all — built without mocked auths from the start, so nothing
    // in the deployment or the read carries an authorisation.
    assert!(!env.token.is_frozen(&env.alice));
}

#[test]
fn item_14_frozen_status_is_false_for_an_address_never_frozen() {
    let env = TestEnv::default();
    assert!(!env.token.is_frozen(&env.alice));
}
