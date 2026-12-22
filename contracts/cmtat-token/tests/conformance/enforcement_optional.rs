//! Enforcement module — optional. Spec §3.2.6, items 37-42.
//!
//! Note where the spec files item 42 (Approve): here, in the optional
//! enforcement section, not with the base module. The spec says so itself —
//! "This function may be included elsewhere than the enforcement module within
//! an implementation" — and SEP-41 requires `approve`, `allowance` and
//! `transfer_from` regardless, so the function is mandatory *for us* while the
//! spec item stays optional.

#![allow(unused_imports)]

use soroban_sdk::{
    testutils::{Address as _, Events as _, Ledger as _, MockAuth, MockAuthInvoke},
    Address, Env, IntoVal, MuxedAddress, Symbol, TryFromVal, Val, Vec,
};

use cmtat_types::roles;

use cmtat_token::Error;

use crate::common::{last_event, sep41_approve, topic_symbol, TestEnv};
use crate::{assert_err, assert_void_auth_required, assert_void_err};

/// All events published by the last contract invocation, decoded to
/// `(topics, data)` pairs — mirrors `common::last_event`'s XDR decode but
/// returns every entry, not only the last. Needed because `forced_transfer`
/// publishes two events per call (the SEP-41 `transfer`, then the CMTAT
/// `ForcedTransfer`) and `last_event` only exposes the final one.
// Used only by the Standard-only item_37 event assertions.
#[cfg(feature = "standard")]
fn all_events(env: &Env) -> Vec<(Vec<Val>, Val)> {
    use soroban_sdk::xdr;
    let raw = env.events().all();
    let mut result = Vec::new(env);
    for event in raw.events().iter() {
        let xdr::ContractEventBody::V0(body) = &event.body;
        let mut topics = Vec::<Val>::new(env);
        for topic in body.topics.iter() {
            topics.push_back(Val::try_from_val(env, topic).unwrap());
        }
        let data = Val::try_from_val(env, &body.data).unwrap();
        result.push_back((topics, data));
    }
    result
}

// ===========================================================================
// Item 37 — Enforce a transfer
// ===========================================================================
// "Transfer an amount of tokens without requiring the consent of the holder."
// "This function can be implemented to comply with a transfer order, for
//  example from a judicial authority."

#[cfg(feature = "standard")]
/// "without requiring the consent of the holder" — the defining requirement.
/// `forced_transfer`'s only authorising party is the caller, who must hold
/// `FORCED_TRANSFER`; `from`, the holder, never authorises anything, grants
/// no allowance, and is not even the caller.
#[test]
fn item_37_forced_transfer_moves_tokens_without_the_holders_consent() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);

    env.token.forced_transfer(&env.alice, &env.bob, &40, &env.owner);

    assert_eq!(env.token.balance(&env.alice), 60);
    assert_eq!(env.token.balance(&env.bob), 40);
}

#[cfg(feature = "standard")]
/// **The test that can actually detect a violation of item 37.**
///
/// `item_37_forced_transfer_moves_tokens_without_the_holders_consent` above
/// runs under `mock_all_auths()`, where a `require_auth` succeeds whichever
/// address it names — so inserting `from.require_auth()` into
/// `forced_transfer`, a direct contradiction of "without requiring the consent
/// of the holder", leaves it and every other test in the workspace green.
///
/// A targeted `MockAuth` naming **only the enforcer** is what distinguishes
/// them: the holder's signature is not in the auth set, so if the code ever
/// asks for it, this fails and nothing else does.
#[test]
fn item_37_forced_transfer_needs_only_the_enforcers_authorisation() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);

    // The auth set contains the enforcer and no one else. In particular it
    // does not contain `alice`, whose tokens are being seized.
    env.token
        .mock_auths(&[MockAuth {
            address: &env.owner,
            invoke: &MockAuthInvoke {
                contract: &env.token_address,
                fn_name: "forced_transfer",
                args: (env.alice.clone(), env.bob.clone(), 40i128, env.owner.clone())
                    .into_val(&env.env),
                sub_invokes: &[],
            },
        }])
        .forced_transfer(&env.alice, &env.bob, &40, &env.owner);

    assert_eq!(env.token.balance(&env.alice), 60);
    assert_eq!(env.token.balance(&env.bob), 40);
}

/// The same for `forced_burn`. Item 41 distinguishes the two paths and
/// `forced_burn` is the cancellation counterpart, so its consent property
/// needs its own proof rather than inheriting the transfer's.
#[test]
fn item_37_forced_burn_needs_only_the_enforcers_authorisation() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    // On Light `forced_burn` requires a frozen target (D-68); frozen here
    // so the test is the same in every variant.
    env.token.set_address_frozen(&env.alice, &true, &env.owner);

    env.token
        .mock_auths(&[MockAuth {
            address: &env.owner,
            invoke: &MockAuthInvoke {
                contract: &env.token_address,
                fn_name: "forced_burn",
                args: (env.owner.clone(), env.alice.clone(), 40i128).into_val(&env.env),
                sub_invokes: &[],
            },
        }])
        .forced_burn(&env.owner, &env.alice, &40);

    assert_eq!(env.token.balance(&env.alice), 60);
    assert_eq!(env.token.total_supply(), 60, "a forced burn reduces supply");
}

#[cfg(feature = "standard")]
/// A frozen holder is the central case: freezing must not put a balance beyond
/// the reach of a court order. The reference applies **no** frozen check on
/// this path and unfreezes on the way through.
#[test]
fn item_37_forced_transfer_succeeds_against_a_frozen_holder() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.set_address_frozen(&env.alice, &true, &env.owner);

    env.token.forced_transfer(&env.alice, &env.bob, &40, &env.owner);

    assert_eq!(env.token.balance(&env.alice), 60);
    assert_eq!(env.token.balance(&env.bob), 40);
}

#[cfg(feature = "standard")]
/// "**Transfer** an amount of tokens" — it moves them; it does not cancel them.
/// Total supply is unchanged. Where an implementation has both functions, CMTA
/// is explicit: "only `forcedBurn` SHOULD burn tokens, and `forcedTransfer`
/// SHOULD NOT burn tokens" (divergence D-2).
#[test]
fn item_37_forced_transfer_does_not_reduce_total_supply() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    let supply_before = env.token.total_supply();

    env.token.forced_transfer(&env.alice, &env.bob, &40, &env.owner);

    assert_eq!(env.token.total_supply(), supply_before);
}

#[cfg(feature = "standard")]
/// A court order must not be defeatable by pausing the contract. Item 6's
/// delegation is scoped to "token creation and deletion operations", and a
/// forced transfer is neither, so this is **not** configurable.
#[test]
fn item_37_forced_transfer_succeeds_while_paused() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.pause(&env.owner);

    env.token.forced_transfer(&env.alice, &env.bob, &40, &env.owner);

    assert_eq!(env.token.balance(&env.bob), 40);
}

#[cfg(feature = "standard")]
/// Reference-derived and deliberately carried over: `_forcedTransfer` rejects
/// `from == to`, because the move is a no-op but the unfreeze that precedes it
/// would still release the frozen tokens.
#[test]
fn item_37_forced_transfer_rejects_a_self_transfer() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.freeze_partial_tokens(&env.alice, &50, &env.owner);

    assert_err!(
        env.token.try_forced_transfer(&env.alice, &env.alice, &50, &env.owner),
        Error::SelfTransferNotAllowed
    );
    // The frozen tokens were not released by the rejected attempt.
    assert_eq!(env.token.get_frozen_tokens(&env.alice), 50);
    assert_eq!(env.token.balance(&env.alice), 100);
}

#[cfg(feature = "standard")]
/// A forced transfer must leave the frozen accounting consistent, or item 39
/// reports a stale active balance afterwards. Freezes 60 of a 100 balance
/// (active 40), then force-moves 70 — more than the active balance covers —
/// so 30 of the frozen amount must be released to make up the shortfall.
#[test]
fn item_37_forced_transfer_adjusts_the_frozen_accounting() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.freeze_partial_tokens(&env.alice, &60, &env.owner);

    env.token.forced_transfer(&env.alice, &env.bob, &70, &env.owner);

    assert_eq!(env.token.get_frozen_tokens(&env.alice), 30);
    assert_eq!(env.token.balance(&env.alice), 30);
    assert_eq!(env.token.get_active_balance(&env.alice), 0);
}

#[cfg(feature = "standard")]
/// SEP-41: supply is unchanged, so this is a `transfer`, not a `clawback`.
/// `forced_transfer` publishes `transfer` first, then the CMTAT
/// `ForcedTransfer` event — `last_event` only exposes the final one, so
/// `all_events` is needed to reach the first.
#[test]
fn item_37_forced_transfer_emits_the_sep41_transfer_event() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);

    env.token.forced_transfer(&env.alice, &env.bob, &40, &env.owner);

    let events = all_events(&env.env);
    assert_eq!(events.len(), 2);
    let (topics, data) = events.get(0).unwrap();
    assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "transfer"));
    assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.alice);
    assert_eq!(Address::try_from_val(&env.env, &topics.get(2).unwrap()).unwrap(), env.bob);
    assert_eq!(i128::try_from_val(&env.env, &data).unwrap(), 40);
}

// ===========================================================================
// Item 38 — Partial freeze
// ===========================================================================
// "Partially freeze the balance of a token holder."
// "A possible use case of this opional function is intended to avoid a 'double
//  spend' between the execution of a transaction on a trading platform and the
//  settlement of the trade in a distributed ledger. Only the number of tokens
//  actually sold is blocked."

#[cfg(feature = "standard")]
#[test]
fn item_38_partial_freeze_blocks_transfer_of_the_frozen_amount() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.freeze_partial_tokens(&env.alice, &60, &env.owner);

    let dest: MuxedAddress = env.bob.clone().into();
    assert_void_err!(
        env.token.try_transfer(&env.alice, &dest, &70),
        Error::InsufficientActiveBalance
    );
}

#[cfg(feature = "standard")]
/// "Only the number of tokens actually sold is blocked" — the remainder stays
/// transferable. This is what distinguishes a partial freeze from item 12.
#[test]
fn item_38_partial_freeze_leaves_the_remaining_balance_transferable() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.freeze_partial_tokens(&env.alice, &60, &env.owner);

    let dest: MuxedAddress = env.bob.clone().into();
    env.token.transfer(&env.alice, &dest, &40);

    assert_eq!(env.token.balance(&env.bob), 40);
}

#[cfg(feature = "standard")]
#[test]
fn item_38_partial_freeze_can_be_released() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.freeze_partial_tokens(&env.alice, &60, &env.owner);

    env.token.unfreeze_partial_tokens(&env.alice, &60, &env.owner);

    assert_eq!(env.token.get_frozen_tokens(&env.alice), 0);
    let dest: MuxedAddress = env.bob.clone().into();
    env.token.transfer(&env.alice, &dest, &100);
    assert_eq!(env.token.balance(&env.bob), 100);
}

#[cfg(feature = "standard")]
#[test]
fn item_38_partial_freeze_cannot_exceed_the_balance() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);

    assert_err!(
        env.token.try_freeze_partial_tokens(&env.alice, &101, &env.owner),
        Error::ExceedsAvailableBalance
    );
}

#[cfg(feature = "standard")]
/// `validate_burn` runs `require_sufficient_active_balance` too (the
/// reference's shared `_checkTransferred` hook applies it to burn, not only to
/// transfer). Proven here through the public entry point, not only by a unit
/// test calling the validator directly.
#[test]
fn item_38_partial_freeze_blocks_burn_of_the_frozen_amount() {
    let env = TestEnv::builder().allow_self_burn(true).build();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.freeze_partial_tokens(&env.alice, &60, &env.owner);

    assert_void_err!(env.token.try_burn(&env.alice, &70), Error::InsufficientActiveBalance);
}

// ===========================================================================
// Item 39 — Know active balance
// ===========================================================================
// "Return the unfrozen balance of an account. This is an optional function
//  linked to the partial freeze function."

#[cfg(feature = "standard")]
#[test]
fn item_39_active_balance_is_the_balance_minus_the_frozen_amount() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.freeze_partial_tokens(&env.alice, &35, &env.owner);

    assert_eq!(env.token.get_active_balance(&env.alice), 65);
}

#[cfg(feature = "standard")]
#[test]
fn item_39_active_balance_equals_the_balance_when_nothing_is_frozen() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);

    assert_eq!(env.token.get_active_balance(&env.alice), 100);
}

#[cfg(feature = "standard")]
/// `frozen > balance` is reachable — the reference tolerates it and saturates
/// rather than treating it as an invariant violation. In Rust with
/// `overflow-checks = true` a naive subtraction **panics**, so the difference
/// between saturating and not is a trap versus a correct zero (divergence D-2,
/// and the register in `docs/conformance.md`).
#[test]
fn item_39_active_balance_saturates_at_zero_when_frozen_exceeds_balance() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.set_frozen_tokens(&env.owner, &env.alice, &150);

    assert_eq!(env.token.get_active_balance(&env.alice), 0);
}

#[cfg(feature = "standard")]
/// Item 39 carries **no role icon at all**, and `conformance.md` records the
/// reading that this makes it public and unauthenticated — the same reading as
/// item 40, which `item_40_frozen_balance_is_readable` proves.
///
/// Every other item-39 test runs under mocked auths, where inserting
/// `account.require_auth()` into `get_active_balance` leaves the whole
/// workspace green. Built `.without_mocked_auths()`, so a missing-auth panic is
/// the failure mode and this test passing *is* the evidence.
#[test]
fn item_39_active_balance_is_publicly_readable() {
    let env = TestEnv::builder().without_mocked_auths().build();
    assert_eq!(env.token.get_active_balance(&env.alice), 0);
}

// ===========================================================================
// Item 40 — Know frozen balance
// ===========================================================================
// "Return the frozen balance of an account. This is an optional function linked
//  to the partial freeze function."

#[cfg(feature = "standard")]
/// "any person may know" — built `.without_mocked_auths()` from the start, so
/// nothing in the deployment or the read carries an authorisation, matching
/// item 14's `item_14_frozen_status_is_publicly_readable` precedent. Reading
/// with auths mocked would prove nothing about who may call the getter, only
/// that it round-trips.
#[test]
fn item_40_frozen_balance_is_readable() {
    let env = TestEnv::builder().without_mocked_auths().build();
    assert_eq!(env.token.get_frozen_tokens(&env.alice), 0);
}

#[cfg(feature = "standard")]
#[test]
fn item_40_frozen_balance_is_zero_by_default() {
    let env = TestEnv::default();
    assert_eq!(env.token.get_frozen_tokens(&env.alice), 0);
}

// ===========================================================================
// Item 41 — User-approved cancel
// ===========================================================================
// "This cancellation function requires authorization from the token holder. It
//  can be implemented if the issuer wishes to distinguish between cancellations
//  to manage supply and those made to carry out a court order. This
//  functionality also allows token holders to cancel their own tokens."
//
// **Config-dependent**: the item is optional and CMTA delegates it — "An
// implementation MAY therefore offer self-burn where its legal or business
// context allows" — so both settings must pass before the item counts as
// covered.
// `allow_self_burn` governs `burn` only. The delegated path, `burn_from`, takes
// the holder's authorisation as an allowance and the issuer's as the spender's
// `BURNER_FROM` role, as the reference's `burnFrom` does.

/// "This functionality also allows token holders to cancel their own tokens."
/// The enabled setting: item 41 fully implemented.
#[test]
fn item_41_a_holder_may_cancel_their_own_tokens_when_enabled() {
    let env = TestEnv::builder().allow_self_burn(true).build();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.burn(&env.alice, &40);
    assert_eq!(env.token.balance(&env.alice), 60);
}

/// "This cancellation function **requires authorization from the token
/// holder**." The only requirement sentence in item 41 that names
/// authorisation outright, so it needs a test that authorisation is genuinely
/// demanded — not merely that a guard exists.
///
/// Built with `allow_self_burn` **enabled**, deliberately: with the reference
/// setting the call would be refused by the self-burn guard and the test would
/// pass without ever reaching `require_auth`, proving nothing. Enabling it
/// removes every other reason to fail, so the rejection can only be the
/// missing authorisation.
#[test]
fn item_41_cancellation_requires_the_holders_authorisation() {
    let env = TestEnv::builder().allow_self_burn(true).build();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);

    env.stop_mocking_auths();

    assert_void_auth_required!(env.token.try_burn(&env.alice, &40));
    assert_eq!(env.token.balance(&env.alice), 100);
    assert_eq!(env.token.total_supply(), 100);
}

/// The reference setting. **Not from the spec text** — from CMTA's criteria:
/// "Token holders cannot burn their own tokens; only authorized addresses can
/// burn." This diverges from SEP-41, which declares `burn` holder-authorised;
/// the reading is recorded in `docs/conformance.md` and the divergence in D-14.
#[test]
fn item_41_a_holder_cancel_is_refused_in_the_reference_setting() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    assert_void_err!(env.token.try_burn(&env.alice, &40), Error::SelfBurnNotPermitted);
    assert_eq!(env.token.balance(&env.alice), 100);
}

/// The refusal must be legible: a named error carrying CMTA's reasoning, not an
/// opaque failure. On the delegated path the refusal is the spender's
/// missing authorisation, which is what stops it there.
#[test]
fn item_41_the_refusal_names_the_reason() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    assert_void_err!(env.token.try_burn(&env.alice, &40), Error::SelfBurnNotPermitted);

    let expiry = env.env.ledger().sequence() + 100;
    env.token.approve(&env.alice, &env.bob, &40, &expiry);
    assert_void_err!(env.token.try_burn_from(&env.bob, &env.alice, &40), Error::Unauthorised);
}

/// A holder the issuer authorised to cancel their own tokens does so whatever
/// the flag says. `allow_self_burn` is left at the reference setting (`false`) precisely
/// so this cannot be mistaken for the enabled-setting case above: alice
/// succeeds here purely because she holds `BURNER_SELF`.
#[test]
fn item_41_an_authorised_burner_is_unaffected_by_the_setting() {
    let env = TestEnv::builder().with_role_provider().build();
    // With a provider configured the owner holds no roles, so minting
    // needs an explicit grant too.
    env.grant_role(&env.owner, roles::MINTER);
    env.grant_role(&env.alice, roles::BURNER_SELF);
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.burn(&env.alice, &40);
    assert_eq!(env.token.balance(&env.alice), 60);
}

/// The delegated path needs the issuer's authorisation, the spender's
/// `BURNER_FROM`, whatever the self-burn setting: with `allow_self_burn` on, a
/// spender without the role is still refused, and one with it succeeds. The
/// flag lets a holder cancel alone; it does not make every spender an issuer
/// (divergence D-4).
#[test]
fn item_41_the_delegated_burn_path_needs_the_issuers_authorisation() {
    let env = TestEnv::builder().allow_self_burn(true).build();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    let expiry = env.env.ledger().sequence() + 100;
    env.token.approve(&env.alice, &env.bob, &40, &expiry);
    assert_void_err!(env.token.try_burn_from(&env.bob, &env.alice, &40), Error::Unauthorised);

    env.grant_role(&env.bob, roles::BURNER_FROM);
    env.token.burn_from(&env.bob, &env.alice, &40);
    assert_eq!(env.token.balance(&env.alice), 60);
}

/// "This cancellation function **requires authorization from the token
/// holder**." On the delegated path that authorisation is the allowance: a
/// spender the issuer authorised still cancels nothing the holder did not
/// approve.
#[test]
fn item_41_a_delegated_cancel_requires_the_holders_allowance() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.grant_role(&env.bob, roles::BURNER_FROM);

    assert_void_err!(
        env.token.try_burn_from(&env.bob, &env.alice, &40),
        Error::InsufficientAllowance
    );
    assert_eq!(env.token.balance(&env.alice), 100);
}

/// "if the issuer wishes to distinguish between cancellations to manage supply
/// and those made to carry out a court order" — the two paths are distinct
/// functions: this item (`burn`/`burn_from`, holder-consented) for supply
/// management, item 37's `forced_transfer`/`forced_burn` (no consent) for the
/// court order.
///
/// The paths are distinct only if they differ in what they accept, and the
/// spec's difference is consent: item 41 "requires authorization from the
/// token holder", the court-order path does not. So the test asserts that
/// `burn` needs the holder's authorisation and `forced_burn` the enforcer's
/// alone. `conformance.md` records the reading.
///
/// The mirror on freezing is CMTA's MUST NOT — "in the standard burn
/// function, tokens from a frozen wallet MUST NOT be burnable" — with the
/// court-order path the one that remains. Mint first, then freeze:
/// `validate_mint` rejects a frozen recipient (`require_can_receive`).
#[test]
fn item_41_supply_management_and_court_ordered_cancellation_are_distinct_paths() {
    let env = TestEnv::builder().allow_self_burn(true).build();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);

    // Supply management: the holder's own cancellation needs her authorisation.
    env.stop_mocking_auths();
    assert_void_auth_required!(env.token.try_burn(&env.alice, &40));
    env.env.mock_all_auths();
    env.token.burn(&env.alice, &40);
    assert_eq!(env.token.balance(&env.alice), 60);

    let bob_dest: MuxedAddress = env.bob.clone().into();
    env.token.mint(&bob_dest, &50, &env.owner);
    env.token.set_address_frozen(&env.bob, &true, &env.owner);

    // Frozen, so the supply-management path refuses him. `allow_self_burn` is
    // on for this token, so the refusal can only come from the freeze.
    assert_void_err!(env.token.try_burn(&env.bob, &10), Error::AddressFrozen);
    assert_eq!(env.token.balance(&env.bob), 50);

    // The court-order path cancels with the enforcer's authorisation alone:
    // nothing from `bob` is mocked.
    env.token
        .mock_auths(&[MockAuth {
            address: &env.owner,
            invoke: &MockAuthInvoke {
                contract: &env.token_address,
                fn_name: "forced_burn",
                args: (env.owner.clone(), env.bob.clone(), 50i128).into_val(&env.env),
                sub_invokes: &[],
            },
        }])
        .forced_burn(&env.owner, &env.bob, &50);
    assert_eq!(env.token.balance(&env.bob), 0);
}

// ===========================================================================
// Item 42 — Approve
// ===========================================================================
// "This function grants another account (the delegate) permission to transfer a
//  specific amount of tokens from the token account."
// "Note: While the 'approve' function is not mandatory, it is strongly
//  recommended, as CMTA has been advised that secondary market capability might
//  strongly depend on a delegated approval function in order to automate
//  trading and settlement for any regulated entity."

/// Needs a real, successful `transfer_from` — which needs `alice` to hold a
/// balance in the first place.
#[test]
fn item_42_approve_lets_the_delegate_transfer_the_approved_amount() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    let expiry = env.env.ledger().sequence() + 100;
    env.token.approve(&env.alice, &env.bob, &50, &expiry);
    env.token.transfer_from(&env.bob, &env.alice, &env.outsider, &50);
    assert_eq!(env.token.balance(&env.outsider), 50);
    assert_eq!(env.token.allowance(&env.alice, &env.bob), 0);
}

/// "grants another account (the delegate) **permission to transfer**" — the
/// permission is the delegate's to exercise, so the delegate must authorise
/// the call themselves. A standing approval is not a licence for anyone to
/// spend it.
///
/// Without this, an implementation that checked the allowance but never called
/// `spender.require_auth()` would let *any* address drain every account that
/// had ever granted an approval, and the whole suite would still pass.
#[test]
fn item_42_a_delegated_transfer_requires_the_spenders_authorisation() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    let expiry = env.env.ledger().sequence() + 100;
    env.token.approve(&env.alice, &env.bob, &50, &expiry);

    env.stop_mocking_auths();

    assert_void_auth_required!(env.token.try_transfer_from(
        &env.bob,
        &env.alice,
        &env.outsider,
        &50
    ));
    assert_eq!(env.token.balance(&env.alice), 100);
    assert_eq!(env.token.balance(&env.outsider), 0);
    assert_eq!(env.token.allowance(&env.alice, &env.bob), 50);
}

/// "a **specific** amount" — the delegate cannot exceed it. Genuinely real
/// without `mint`: `spend_allowance` runs before `balance::update`, so an
/// over-limit spend is rejected on the allowance alone, regardless of
/// `alice`'s (zero) balance.
#[test]
fn item_42_the_delegate_cannot_transfer_more_than_the_approved_amount() {
    let env = TestEnv::default();
    let expiry = env.env.ledger().sequence() + 100;
    env.token.approve(&env.alice, &env.bob, &20, &expiry);
    assert_void_err!(
        env.token.try_transfer_from(&env.bob, &env.alice, &env.outsider, &30),
        Error::InsufficientAllowance
    );
}

/// A zero-amount spend is a no-op for `spend_allowance` (it never reduces the
/// entry), so proving a *reduction* needs a genuine non-zero, successful
/// `transfer_from` — which needs `alice` to hold a balance.
#[test]
fn item_42_spending_reduces_the_remaining_allowance() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    let expiry = env.env.ledger().sequence() + 100;
    env.token.approve(&env.alice, &env.bob, &50, &expiry);
    env.token.transfer_from(&env.bob, &env.alice, &env.outsider, &20);
    assert_eq!(env.token.allowance(&env.alice, &env.bob), 30);
}

/// SEP-41: `transfer_from` and `burn_from` reduce an allowance "without
/// changing when it expires". Same reasoning as the reduction test above: a
/// zero-amount spend does not touch the entry at all, so this needs a
/// genuine non-zero spend.
#[test]
fn item_42_spending_does_not_change_the_expiry() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    let expiry = env.env.ledger().sequence() + 100;
    env.token.approve(&env.alice, &env.bob, &50, &expiry);
    env.token.transfer_from(&env.bob, &env.alice, &env.outsider, &20);
    env.env.ledger().set_sequence_number(expiry);
    assert_eq!(env.token.allowance(&env.alice, &env.bob), 30);
    env.env.ledger().set_sequence_number(expiry + 1);
    assert_eq!(env.token.allowance(&env.alice, &env.bob), 0);
}

/// SEP-41: "An expired entry (where live_until_ledger < the current ledger
/// number) should be treated as a 0 amount allowance."
#[test]
fn item_42_an_expired_allowance_reads_as_zero() {
    let env = TestEnv::default();
    let expiry = env.env.ledger().sequence() + 10;
    env.token.approve(&env.alice, &env.bob, &50, &expiry);
    env.env.ledger().set_sequence_number(expiry + 1);
    assert_eq!(env.token.allowance(&env.alice, &env.bob), 0);
}

#[test]
fn item_42_an_expired_allowance_cannot_be_spent() {
    let env = TestEnv::default();
    let expiry = env.env.ledger().sequence() + 10;
    env.token.approve(&env.alice, &env.bob, &50, &expiry);
    env.env.ledger().set_sequence_number(expiry + 1);
    assert_void_err!(
        env.token.try_transfer_from(&env.bob, &env.alice, &env.outsider, &1),
        Error::InsufficientAllowance
    );
}

/// A zero-amount approve is a **revocation** and is always permitted — SEP-41
/// exempts it from the expiry rule ("unless the amount is being set to 0"), and
/// the reference exempts it from every validation check, because blocking it
/// "would leave a holder unable to sever ties with a compromised or sanctioned
/// spender for the whole duration of the restriction".
#[test]
fn item_42_a_zero_amount_approve_revokes_the_allowance() {
    let env = TestEnv::default();
    let expiry = env.env.ledger().sequence() + 100;
    env.token.approve(&env.alice, &env.bob, &10, &expiry);
    assert_eq!(env.token.allowance(&env.alice, &env.bob), 10);

    env.token.approve(&env.alice, &env.bob, &0, &0);
    assert_eq!(env.token.allowance(&env.alice, &env.bob), 0);
}

#[test]
fn item_42_a_revocation_succeeds_while_paused() {
    let env = TestEnv::default();
    env.token.pause(&env.owner);
    env.token.approve(&env.alice, &env.bob, &0, &0);
    assert_eq!(env.token.allowance(&env.alice, &env.bob), 0);
}

#[test]
fn item_42_a_revocation_succeeds_when_the_spender_is_frozen() {
    let env = TestEnv::default();
    env.token.set_address_frozen(&env.bob, &true, &env.owner);
    env.token.approve(&env.alice, &env.bob, &0, &0);
    assert_eq!(env.token.allowance(&env.alice, &env.bob), 0);
}

#[test]
fn item_42_a_revocation_accepts_an_expiry_already_in_the_past() {
    let env = TestEnv::default();
    env.env.ledger().set_sequence_number(100);
    // A non-zero approve at ledger 1 (already past) would be rejected; the
    // revocation is exempt from the check entirely.
    env.token.approve(&env.alice, &env.bob, &0, &1);
    assert_eq!(env.token.allowance(&env.alice, &env.bob), 0);
}

/// SEP-41 event shape: topics `["approve", from, spender]`, data
/// `[amount: i128, live_until_ledger: u32]` or `{ amount, live_until_ledger }` —
/// SEP-41 defines both and obliges consumers to accept either, so the fields
/// are read from whichever form is emitted. The only place the expiry becomes
/// externally observable.
#[test]
fn item_42_approve_emits_the_sep41_approve_event() {
    let env = TestEnv::default();
    let expiry = env.env.ledger().sequence() + 100;
    env.token.approve(&env.alice, &env.bob, &10, &expiry);

    let (topics, data) = last_event(&env.env);
    assert_eq!(topics.len(), 3);
    assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "approve"));
    assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.alice);
    assert_eq!(Address::try_from_val(&env.env, &topics.get(2).unwrap()).unwrap(), env.bob);

    assert_eq!(sep41_approve(&env.env, &data), (10, expiry));
}
