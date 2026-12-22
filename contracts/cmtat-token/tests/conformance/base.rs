//! Base module — mandatory. Spec §3.1.1, items 1-11.
//!
//! **All eleven items are live** — no test in this file is `#[ignore]`d.

#![allow(unused_imports)]

use soroban_sdk::{
    testutils::{Address as _, MuxedAddress as _},
    Address, Map, MuxedAddress, String, Symbol, TryFromVal, Val,
};

use cmtat_token::Error;

use crate::common::{last_event, sep41_amount, topic_symbol, TestEnv};
use crate::{assert_err, assert_void_auth_required, assert_void_err};

// ===========================================================================
// Item 1 — Know total supply
// ===========================================================================
// "For a particular CMTAT token, any person may know the total number of
//  tokens in circulation at any point it time."
//
// Note: `total_supply` is **not** a SEP-41 function — its trait is ten
// functions and this is not one of them — so it is a platform addition
// carrying a mandatory spec item. OpenZeppelin's `FungibleToken` trait
// includes it too.

#[test]
fn item_01_total_supply_is_readable() {
    // Nothing minted, so this pins that the read itself works and returns a
    // number — not a specific post-mint value.
    let env = TestEnv::default();
    assert_eq!(env.token.total_supply(), 0);
}

/// "any person" — no role, no allowance, no relationship to the token. Built
/// without mocked auths: if `total_supply` ever required `require_auth`, this
/// would panic on the missing auth entry rather than merely returning a
/// value, so the passing test is itself the evidence of permissionlessness.
#[test]
fn item_01_total_supply_readable_by_an_unrelated_address() {
    let env = TestEnv::builder().without_mocked_auths().build();
    assert_eq!(env.token.total_supply(), 0);
}

/// "tokens in circulation" — creation adds to it.
#[test]
fn item_01_total_supply_increases_on_mint() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    assert_eq!(env.token.total_supply(), 100);
}

/// "tokens in circulation" — cancellation removes from it. Uses `issuer_burn`
/// (item 5), the issuer's own cancellation path, rather than the holder-consent
/// `burn` (item 41) — item 1's supply accounting does not depend on which
/// cancellation path was taken.
#[test]
fn item_01_total_supply_decreases_on_burn() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.issuer_burn(&env.owner, &env.alice, &40);
    assert_eq!(env.token.total_supply(), 60);
}

/// "at any point it time" — a transfer moves tokens between holders and
/// changes nothing about how many are in circulation. Mints a real balance
/// first and moves part of it, so the assertion is a genuine "supply held
/// steady across a non-trivial transfer" rather than 0 == 0 on an empty
/// contract.
#[test]
fn item_01_total_supply_unchanged_by_transfer() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    let to_bob: MuxedAddress = env.bob.clone().into();
    env.token.transfer(&env.alice, &to_bob, &40);
    assert_eq!(env.token.total_supply(), 100);
}

// ===========================================================================
// Item 2 — Know balance
// ===========================================================================
// "Each token holder may know the number of tokens currently recorded on their
//  address. The issuer or any third-party appointed by the issuer may also
//  know the number of tokens recorded on an address."

#[test]
fn item_02_holder_can_read_their_own_balance() {
    // No `mint` yet, so this pins the read path rather than a specific
    // post-mint value — same caveat as item 1.
    let env = TestEnv::default();
    assert_eq!(env.token.balance(&env.alice), 0);
}

/// "The issuer or any third-party appointed by the issuer may also know…"
/// On a public ledger every read is public, so this is satisfied for any
/// caller; built without mocked auths so a missing-auth panic would surface
/// if `balance` ever required one.
#[test]
fn item_02_third_party_can_read_a_holders_balance() {
    let env = TestEnv::builder().without_mocked_auths().build();
    assert_eq!(env.token.balance(&env.alice), 0);
}

/// An address that has never held tokens reads as zero rather than failing.
#[test]
fn item_02_unknown_address_reads_zero() {
    let env = TestEnv::default();
    let stranger = Address::generate(&env.env);
    assert_eq!(env.token.balance(&stranger), 0);
}

// ===========================================================================
// Item 3 — Transfer tokens
// ===========================================================================
// "Users may transfer some or all of their tokens to another ledger address
//  (that the transferor does not necessarily control)."

/// "Users may transfer **some or all** of their tokens" — needs an actual
/// balance to move.
#[test]
fn item_03_transfer_moves_tokens_between_addresses() {
    let env = TestEnv::default();
    let to_alice: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to_alice, &100, &env.owner);
    let to_bob: MuxedAddress = env.bob.clone().into();
    env.token.transfer(&env.alice, &to_bob, &40);
    assert_eq!(env.token.balance(&env.alice), 60);
    assert_eq!(env.token.balance(&env.bob), 40);
}

/// "some or all" — a transfer of the entire balance must succeed.
#[test]
fn item_03_transfer_of_entire_balance_succeeds() {
    let env = TestEnv::default();
    let to_alice: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to_alice, &100, &env.owner);
    let to_bob: MuxedAddress = env.bob.clone().into();
    env.token.transfer(&env.alice, &to_bob, &100);
    assert_eq!(env.token.balance(&env.alice), 0);
    assert_eq!(env.token.balance(&env.bob), 100);
}

/// "that the transferor does not necessarily control" — the destination is an
/// arbitrary address, with no relationship to the sender required. Mints a
/// real balance first and moves part of it, so the destination's resulting
/// balance is a genuine assertion rather than 0 == 0 on an empty contract.
#[test]
fn item_03_transfer_to_an_unrelated_address_succeeds() {
    let env = TestEnv::default();
    let to_alice: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to_alice, &100, &env.owner);
    let stranger = Address::generate(&env.env);
    let to: MuxedAddress = stranger.clone().into();
    env.token.transfer(&env.alice, &to, &30);
    assert_eq!(env.token.balance(&stranger), 30);
    assert_eq!(env.token.balance(&env.alice), 70);
}

/// "their tokens" — a holder cannot send more than they hold. No `mint`
/// needed: alice holds nothing, and a transfer above that (zero) balance is
/// rejected.
#[test]
fn item_03_transfer_above_balance_is_rejected() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.bob.clone().into();
    assert_void_err!(env.token.try_transfer(&env.alice, &to, &10), Error::InsufficientBalance);
}

/// "Users may transfer some or all of **their** tokens" — the transferor's own
/// standing is what permits the move, so a transfer that carries no
/// authorisation from them must fail.
///
/// Every other test in this file runs with authorisations mocked, which is
/// right for behavioural coverage but cannot distinguish a `transfer` that
/// calls `require_auth` from one that forgot to: both pass. This test is the
/// only thing standing between that omission and a token anyone could drain.
#[test]
fn item_03_transfer_requires_the_senders_authorisation() {
    let env = TestEnv::default();
    let to_alice: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to_alice, &100, &env.owner);

    env.stop_mocking_auths();

    let to_bob: MuxedAddress = env.bob.clone().into();
    assert_void_auth_required!(env.token.try_transfer(&env.alice, &to_bob, &40));
    assert_eq!(env.token.balance(&env.alice), 100);
    assert_eq!(env.token.balance(&env.bob), 0);
}

/// SEP-41 event shape, which `CONTRIBUTING.md` makes a hard constraint:
/// topics `["transfer", from, to]`, data `amount: i128`. Mints a real balance
/// first so the event's *amount* is a genuine assertion, not 0.
#[test]
fn item_03_transfer_emits_the_sep41_transfer_event() {
    let env = TestEnv::default();
    let to_alice: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to_alice, &100, &env.owner);
    let to: MuxedAddress = env.bob.clone().into();
    env.token.transfer(&env.alice, &to, &40);

    let (topics, data) = last_event(&env.env);
    assert_eq!(topics.len(), 3);
    assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "transfer"));
    assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.alice);
    assert_eq!(Address::try_from_val(&env.env, &topics.get(2).unwrap()).unwrap(), env.bob);
    assert_eq!(i128::try_from_val(&env.env, &data).unwrap(), 40);
}

/// SEP-41 permits a muxed destination and requires that "the address and muxed
/// details are separated in the event". Resolving the muxed address before the
/// guards is necessary but not sufficient — the id must survive to the event.
/// Mints a real balance first so the event's *amount* is genuinely tested
/// alongside the muxed id, which the topic/data-shape assertions already were.
#[test]
fn item_03_transfer_to_muxed_address_preserves_the_muxed_id_in_the_event() {
    let env = TestEnv::default();
    let to_alice: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to_alice, &100, &env.owner);
    // `MuxedAddress::new` requires an actual Stellar *account* key underneath
    // — "only the regular Stellar accounts can be multiplexed" — and
    // `Address::generate` in this harness produces contract-style addresses
    // (`env.alice`/`env.bob` included), so wrapping one panics ("contract
    // addresses can not be multiplexed"). `MuxedAddress::generate` mints a
    // fresh, genuinely muxable identity directly instead.
    let to = MuxedAddress::generate(&env.env);
    let to_addr = to.address();
    let to_muxed_id = to.id();
    env.token.transfer(&env.alice, &to, &40);

    let (topics, data) = last_event(&env.env);
    assert_eq!(topics.len(), 3);
    assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "transfer"));
    // The resolved `Address`, not the muxed wrapper, is what the topic
    // carries — the guards and every downstream reader see a plain address.
    assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.alice);
    assert_eq!(Address::try_from_val(&env.env, &topics.get(2).unwrap()).unwrap(), to_addr);

    let map = Map::<Symbol, Val>::try_from_val(&env.env, &data).unwrap();
    assert_eq!(
        i128::try_from_val(&env.env, &map.get(Symbol::new(&env.env, "amount")).unwrap()).unwrap(),
        40
    );
    assert_eq!(
        Option::<u64>::try_from_val(
            &env.env,
            &map.get(Symbol::new(&env.env, "to_muxed_id")).unwrap()
        )
        .unwrap(),
        to_muxed_id
    );
}

// ===========================================================================
// Item 4 — Create tokens
// ===========================================================================
// "Issue a given number of tokens to a given ledger address."
// "The issuer must be in a position to create new tokens by allocating them to
//  a distributed ledger address."

#[test]
fn item_04_mint_credits_the_given_address() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    assert_eq!(env.token.balance(&env.alice), 100);
}

#[test]
fn item_04_mint_increases_total_supply() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    assert_eq!(env.token.total_supply(), 100);
}

/// "The issuer must be in a position to create new tokens" — and, by
/// implication, someone who is not the issuer must not be. The spec names no
/// role; with no role provider configured the issuer is the owner.
#[test]
fn item_04_mint_by_an_unauthorised_address_is_rejected() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    assert_err!(env.token.try_mint(&to, &100, &env.outsider), Error::Unauthorised);
    assert_eq!(env.token.balance(&env.alice), 0);
}

/// SEP-41: topics `["mint", to]`, data `amount: i128` or `{ amount: i128 }` —
/// SEP-41 defines both forms and obliges consumers to accept either, so this
/// asserts the amount in whichever form is emitted. Required even though
/// SEP-41 declares no `mint` function — "The only requirement is for `mint` and
/// `clawback` events to be emitted during minting and clawback actions."
#[test]
fn item_04_mint_emits_the_sep41_mint_event() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);

    let (topics, data) = last_event(&env.env);
    assert_eq!(topics.len(), 2);
    assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "mint"));
    assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.alice);
    assert_eq!(sep41_amount(&env.env, &data), 100);
}

/// Item 6 leaves this to the issuer; the reference setting permits minting
/// while paused, matching every CMTAT Solidity variant. Easy to assume backwards, hence its
/// own test here as well as the configured pair under item 6.
#[test]
fn item_04_mint_while_paused_succeeds_in_the_reference_setting() {
    // The reference setting is **false**: pause does *not* block mint unless
    // the issuer set `pause_affects_mint`.
    let env = TestEnv::default();
    env.token.pause(&env.owner);
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    assert_eq!(env.token.balance(&env.alice), 100);
}

// ===========================================================================
// Item 5 — Cancel tokens
// ===========================================================================
// "Cancel a given number of tokens from a given ledger address."
// "The functionality can be used to cancel tokens in case of capital decrease
//  or cancellation of debt instruments, if the issuer decides to retire tokens
//  … or to comply with court orders requiring the cancellation of specific
//  tokens."

/// Uses `issuer_burn`, not `sep41::burn` — item 5 is the *issuer's*
/// cancellation, without the holder's consent; the holder-consent path is
/// item 41 and lives in `tests/conformance/enforcement_optional.rs`.
#[test]
fn item_05_burn_debits_the_given_address() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.issuer_burn(&env.owner, &env.alice, &40);
    assert_eq!(env.token.balance(&env.alice), 60);
}

#[test]
fn item_05_burn_decreases_total_supply() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.issuer_burn(&env.owner, &env.alice, &40);
    assert_eq!(env.token.total_supply(), 60);
}

#[test]
fn item_05_burn_above_balance_is_rejected() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &50, &env.owner);
    assert_err!(
        env.token.try_issuer_burn(&env.owner, &env.alice, &100),
        Error::InsufficientBalance
    );
    assert_eq!(env.token.balance(&env.alice), 50);
}

/// SEP-41: topics `["burn", from]`, data `amount: i128` or `{ amount: i128 }`,
/// read here in whichever form is emitted. The **voluntary**
/// cancellation path only — an enforcement burn emits `clawback` instead, and
/// SEP-41 forbids emitting `burn` alongside it. `issuer_burn` is voluntary in
/// the SEP-41 sense (it is not a `clawback`) even though the *holder* did not
/// consent — CMTA's issuer-authorised cancellation, not enforcement seizure.
#[test]
fn item_05_burn_emits_the_sep41_burn_event() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.issuer_burn(&env.owner, &env.alice, &40);

    let (topics, data) = last_event(&env.env);
    assert_eq!(topics.len(), 2);
    assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "burn"));
    assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.alice);
    assert_eq!(sep41_amount(&env.env, &data), 40);
}

/// Item 6 delegation again; the reference setting permits burning while paused.
#[test]
fn item_05_burn_while_paused_succeeds_in_the_reference_setting() {
    // The reference setting is **false**: pause does *not* block burn unless
    // the issuer set `pause_affects_burn`.
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.pause(&env.owner);
    env.token.issuer_burn(&env.owner, &env.alice, &40);
    assert_eq!(env.token.balance(&env.alice), 60);
}

/// **Not from the spec text** — from CMTA's equivalency criteria, which are a
/// MUST NOT: "In the standard burn function, tokens from a frozen wallet MUST
/// NOT be burnable." Recorded in `docs/conformance.md`. `forced_burn` is the
/// only route for a frozen balance (D-68).
#[test]
fn item_05_burn_from_a_frozen_address_is_rejected() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.set_address_frozen(&env.alice, &true, &env.owner);
    assert_err!(env.token.try_issuer_burn(&env.owner, &env.alice, &40), Error::AddressFrozen);
}

// ===========================================================================
// Item 6 — Pause tokens
// ===========================================================================
// "Prevent all transfers of tokens on the ledger until 'Unpause' is called."
// "It is up to the issuer to decide whether token creation and deletion
//  operations are also affected by the pause."
//
// The second sentence is an explicit delegation, so **both settings are
// requirements** and hardcoding either would fail the spec.

/// "Prevent **all** transfers" — the holder-initiated path.
#[test]
fn item_06_pause_blocks_transfer() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.pause(&env.owner);

    let to_bob: MuxedAddress = env.bob.clone().into();
    assert_void_err!(env.token.try_transfer(&env.alice, &to_bob, &10), Error::Paused);
    assert_eq!(env.token.balance(&env.alice), 100);
}

/// "Prevent **all** transfers" — the delegated path is a transfer too.
#[test]
fn item_06_pause_blocks_transfer_from() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    let expiry = env.env.ledger().sequence() + 100;
    env.token.approve(&env.alice, &env.bob, &50, &expiry);
    env.token.pause(&env.owner);

    assert_void_err!(
        env.token.try_transfer_from(&env.bob, &env.alice, &env.outsider, &10),
        Error::Paused
    );
    assert_eq!(env.token.balance(&env.alice), 100);
}

#[test]
fn item_06_pause_blocks_mint_when_the_issuer_configured_it_to() {
    let env = TestEnv::builder().pause_affects_mint(true).build();
    env.token.pause(&env.owner);

    let to: MuxedAddress = env.alice.clone().into();
    assert_err!(env.token.try_mint(&to, &100, &env.owner), Error::Paused);
    assert_eq!(env.token.balance(&env.alice), 0);
}

/// The reference setting — easy to assume backwards. Mint succeeds while
/// paused unless the issuer opted in to `pause_affects_mint`.
#[test]
fn item_06_pause_permits_mint_when_the_issuer_configured_it_to() {
    let env = TestEnv::builder().pause_affects_mint(false).build();
    env.token.pause(&env.owner);

    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    assert_eq!(env.token.balance(&env.alice), 100);
}

#[test]
fn item_06_pause_blocks_burn_when_the_issuer_configured_it_to() {
    let env = TestEnv::builder().pause_affects_burn(true).build();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.pause(&env.owner);

    assert_err!(env.token.try_issuer_burn(&env.owner, &env.alice, &40), Error::Paused);
    assert_eq!(env.token.balance(&env.alice), 100);
}

/// The reference setting — easy to assume backwards. Burn succeeds while
/// paused unless the issuer opted in to `pause_affects_burn`.
#[test]
fn item_06_pause_permits_burn_when_the_issuer_configured_it_to() {
    let env = TestEnv::builder().pause_affects_burn(false).build();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.pause(&env.owner);

    env.token.issuer_burn(&env.owner, &env.alice, &40);
    assert_eq!(env.token.balance(&env.alice), 60);
}

/// SEP-41's `burn` and `burn_from` stop while paused whatever the issuer chose
/// for its own burns, as the reference's `burn(uint256)` and `burnFrom` do. A
/// reading of the delegation, recorded in `docs/conformance.md` and put to CMTA
/// (`docs/open-questions.md`).
#[test]
fn item_06_pause_stops_sep41_burn_and_burn_from_whatever_the_issuer_configured() {
    for pause_affects_burn in [false, true] {
        let env =
            TestEnv::builder().pause_affects_burn(pause_affects_burn).allow_self_burn(true).build();
        let to: MuxedAddress = env.alice.clone().into();
        env.token.mint(&to, &100, &env.owner);
        let expiry = env.env.ledger().sequence() + 100;
        env.token.approve(&env.alice, &env.owner, &40, &expiry);
        env.token.pause(&env.owner);

        assert_void_err!(env.token.try_burn(&env.alice, &10), Error::Paused);
        assert_void_err!(env.token.try_burn_from(&env.owner, &env.alice, &10), Error::Paused);
        assert_eq!(env.token.balance(&env.alice), 100);
    }
}

// ===========================================================================
// Item 7 — Unpause tokens
// ===========================================================================
// "Restore the ability to transfer tokens on the ledger, in principle when all
//  transfers are paused."

#[test]
fn item_07_unpause_restores_transfers() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.pause(&env.owner);
    env.token.unpause(&env.owner);

    let to_bob: MuxedAddress = env.bob.clone().into();
    env.token.transfer(&env.alice, &to_bob, &40);
    assert_eq!(env.token.balance(&env.alice), 60);
    assert_eq!(env.token.balance(&env.bob), 40);
}

/// The mirror of item 6's delegation. Where the issuer configured the pause to
/// block creation and cancellation, unpausing has to restore those too —
/// otherwise the pause is not reversible for the operations it was configured
/// to cover, and item 6's delegated setting becomes a one-way door.
#[test]
fn item_07_unpause_restores_mint_and_burn_where_the_pause_blocked_them() {
    let env = TestEnv::builder().pause_affects_mint(true).pause_affects_burn(true).build();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);

    env.token.pause(&env.owner);
    assert_err!(env.token.try_mint(&to, &10, &env.owner), Error::Paused);
    assert_err!(env.token.try_issuer_burn(&env.owner, &env.alice, &10), Error::Paused);

    env.token.unpause(&env.owner);
    env.token.mint(&to, &10, &env.owner);
    env.token.issuer_burn(&env.owner, &env.alice, &10);
    assert_eq!(env.token.balance(&env.alice), 100);
}

// ===========================================================================
// Item 8 — Know pause status
// ===========================================================================
// "For a particular CMTAT token, any person may know whether the contract is
//  paused."

/// "any person" — built without mocked auths, matching
/// `item_14_frozen_status_is_publicly_readable`: if `paused` ever required
/// `require_auth`, this would panic on the missing auth entry rather than
/// merely returning a value, so the passing test is itself the evidence of
/// permissionlessness.
#[test]
fn item_08_pause_status_is_readable_by_anyone() {
    let env = TestEnv::builder().without_mocked_auths().build();
    assert!(!env.token.paused());
}

#[test]
fn item_08_pause_status_follows_pause_and_unpause() {
    let env = TestEnv::default();
    assert!(!env.token.paused());

    env.token.pause(&env.owner);
    assert!(env.token.paused());

    env.token.unpause(&env.owner);
    assert!(!env.token.paused());
}

// ===========================================================================
// Item 9 — Deactivate contract
// ===========================================================================
// "This function can be called if it is necessary to permanently and
//  irreversibly deactivate the smart contract. Tokens must be
//  destroyed/cancelled before deactivation of the contract or during the
//  operation. Once the contract is deactivated, the issuer can no longer
//  create or cancel tokens."
//
// Note what is deliberately **not** tested: that deactivation is rejected while
// supply is non-zero. The spec permits two designs — "before deactivation … or
// during the operation" — and the reference enforces neither, requiring only
// that the contract be paused. Committing to the stricter reading in a test
// name would smuggle a design decision into the conformance suite.

/// "the issuer can no longer create … tokens". Requires a pause first
/// (`deactivate_contract` must be preceded by a pause) — expected, not a
/// workaround.
#[test]
fn item_09_deactivate_blocks_mint() {
    let env = TestEnv::default();
    env.token.pause(&env.owner);
    env.token.deactivate_contract(&env.owner);

    let to: MuxedAddress = env.alice.clone().into();
    assert_err!(env.token.try_mint(&to, &100, &env.owner), Error::Deactivated);
    assert_eq!(env.token.balance(&env.alice), 0);
}

/// "the issuer can no longer … cancel tokens".
///
/// **Written against a sufficient balance, with no partial freeze on the
/// account.** The burn path checks active balance *before* deactivation —
/// faithfully, that is the reference's own chain order — so a carelessly
/// written test could pass on `InsufficientActiveBalance` and never exercise
/// deactivation at all. Minting happens *before* the pause, since mint is
/// blocked once deactivated.
#[test]
fn item_09_deactivate_blocks_burn() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.pause(&env.owner);
    env.token.deactivate_contract(&env.owner);

    assert_err!(env.token.try_issuer_burn(&env.owner, &env.alice, &40), Error::Deactivated);
    assert_eq!(env.token.balance(&env.alice), 100);
}

/// **A reading, not a quotation.** Item 9's text names only creation and
/// cancellation — "the issuer can no longer create or cancel tokens" — and says
/// nothing about transfer. The step from "the smart contract is permanently and
/// irreversibly deactivated" to "tokens can no longer move" is inference, and
/// it is recorded as such rather than presented as spec text.
///
/// The reading is safe in the sense that matters: the reference reaches the
/// same **end state** by a different route, so this test passes against CMTAT
/// Solidity too. There, `deactivateContract()` requires the contract to be
/// paused first and `unpause()` then refuses while deactivated, so a
/// deactivated contract is a permanently paused one and transfers are blocked —
/// via the pause, not via a deactivation check on the transfer path
/// (`ValidationModule.sol`: "We don't check the deactivate status because the
/// contract will be in the pause state if deactivated").
///
/// What this test asserts is therefore the outcome, which both designs share,
/// not the mechanism, which they do not. This token adopts the paused-first
/// precondition too and keeps its own deactivation check on the transfer
/// path — divergence D-6.
#[test]
fn item_09_deactivate_blocks_transfer() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.pause(&env.owner);
    env.token.deactivate_contract(&env.owner);

    let to_bob: MuxedAddress = env.bob.clone().into();
    // Reported as `Deactivated`, not `Paused`: `validate_transfer` checks
    // active balance, then deactivation, then pause, in that order — see
    // `validate.rs`'s module doc comment.
    assert_void_err!(env.token.try_transfer(&env.alice, &to_bob, &10), Error::Deactivated);
    assert_eq!(env.token.balance(&env.alice), 100);
}

/// "**permanently and irreversibly**". Our reading: if upgrade survived
/// deactivation, an upgrade could clear the flag and the guarantee would be
/// nominal (divergence D-6). The equivalency criteria permit the looser
/// reading — "except in upgradeability patterns where deactivation behavior is
/// explicitly defined" — and we decline it.
#[test]
fn item_09_deactivate_blocks_upgrade() {
    use soroban_sdk::testutils::BytesN as _;

    let env = TestEnv::default();
    env.token.pause(&env.owner);
    env.token.deactivate_contract(&env.owner);

    let hash = soroban_sdk::BytesN::<32>::random(&env.env);
    assert_err!(env.token.try_upgrade(&hash, &env.owner), Error::Deactivated);
}

/// "permanently and irreversibly" — there is no path back. Asserts that
/// **`unpause` reverts**, not merely that `deactivated()` still reads true:
/// `unpause` refusing while deactivated is the reference's actual
/// irreversibility mechanism, and a flag-only version of this test
/// would pass against a contract with no irreversibility at all.
#[test]
fn item_09_deactivate_cannot_be_undone() {
    let env = TestEnv::default();
    env.token.pause(&env.owner);
    env.token.deactivate_contract(&env.owner);

    assert_err!(env.token.try_unpause(&env.owner), Error::Deactivated);
    assert!(env.token.deactivated());
    assert!(env.token.paused());

    // Deactivating a second time is refused too, not silently accepted.
    assert_err!(env.token.try_deactivate_contract(&env.owner), Error::AlreadyDeactivated);
}

// ===========================================================================
// Item 10 — Know deactivate status
// ===========================================================================
// "For a particular CMTAT token, any person may know whether the contract is
//  deactivated."

/// "any person" — built without mocked auths, matching
/// `item_08_pause_status_is_readable_by_anyone`.
#[test]
fn item_10_deactivate_status_is_readable_by_anyone() {
    let env = TestEnv::builder().without_mocked_auths().build();
    assert!(!env.token.deactivated());
}

#[test]
fn item_10_deactivate_status_is_false_before_deactivation() {
    let env = TestEnv::default();
    assert!(!env.token.deactivated());
}

/// The positive case, which the surrounding tests only imply. Item 10 asks
/// whether the contract *is* deactivated, so both states have to be observable
/// — asserting the flag reads true afterwards is the half that actually proves
/// the function reports state rather than a constant.
#[test]
fn item_10_deactivate_status_is_true_after_deactivation() {
    let env = TestEnv::default();
    env.token.pause(&env.owner);
    env.token.deactivate_contract(&env.owner);
    assert!(env.token.deactivated());
}

// ===========================================================================
// Item 11 — Know decimals
// ===========================================================================
// "For a particular CMTAT token, any person may know the decimals used to get
//  its user representation."
// "This functionality is not mandatory if the default decimals state for the
//  token is zero on the target ledger."
//
// **Treated as mandatory.** That qualifier is a property of the *ledger* — a
// chain whose token primitive has no decimals concept — not of our
// configuration. Stellar is not such a ledger: SEP-41 requires `decimals()` and
// classic assets carry 7. Recorded in `docs/conformance.md`.

/// "any person" — no role, no relationship to the token. Built without mocked
/// auths, matching `item_01_total_supply_readable_by_an_unrelated_address` and
/// `item_02_third_party_can_read_a_holders_balance`: if `decimals` ever
/// required `require_auth`, this would panic on the missing auth entry rather
/// than merely returning a value, so the passing test is itself the evidence
/// of permissionlessness. Asserting only that the getter round-trips its
/// constructed value would prove nothing about who may call it.
#[test]
fn item_11_decimals_is_readable_by_anyone() {
    let env = TestEnv::builder().decimals(4).without_mocked_auths().build();
    assert_eq!(env.token.decimals(), 4);
}

/// "decimal numbers must be set to zero (which means that the tokens admit no
///  fractional parts), unless the law governing the tokenized security allows
///  the transfer of fractions" (§3.1.1). The constructor takes `decimals`
/// and has no default for it, as the reference's `decimalsIrrevocable` has
/// none; setting zero is the issuer's obligation, and a token accepts it.
#[test]
fn item_11_decimals_can_be_set_to_zero() {
    let env = TestEnv::builder().decimals(0).build();
    assert_eq!(env.token.decimals(), 0);
}

/// The "unless" half: an issuer whose governing law permits fractions sets a
/// non-zero value at construction.
#[test]
fn item_11_decimals_is_configurable_at_construction() {
    let env = TestEnv::builder().decimals(7).build();
    assert_eq!(env.token.decimals(), 7);
}

/// Reference-derived, recorded in `docs/conformance.md`: the constructor field
/// is `decimalsIrrevocable`. Changing decimals on a live security token
/// reinterprets every balance already recorded.
///
/// There is no setter to call, so this cannot assert a rejection — it asserts
/// the property that actually holds: `decimals` survives an unrelated write to
/// the same `Attributes` instance-storage entry it lives in (`config.rs`).
/// `set_token_id` is the read-modify-write this test exercises: it reads the
/// whole `TokenAttributes` struct, changes one field, and writes the struct
/// back — exactly the shape of bug that would silently reset `decimals` if the
/// read-modify-write ever dropped a field.
#[test]
fn item_11_decimals_cannot_be_changed_after_construction() {
    let env = TestEnv::builder().decimals(5).build();
    assert_eq!(env.token.decimals(), 5);
    env.token.set_token_id(&env.owner, &String::from_str(&env.env, "CMTAT_ISIN"));
    assert_eq!(env.token.decimals(), 5);
}
