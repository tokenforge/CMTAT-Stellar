//! Ported from CMTA/CMTAT `test/common/ERC20MintModuleCommon.js`
//! at v3.3.0-rc3 (`658672f1`). MPL-2.0.
//! https://github.com/CMTA/CMTAT
//!
//! **The worked example for the port convention.** Every test name in the
//! reference file appears below in the same order and with the same name,
//! snake-cased, so the two suites can be diffed mechanically.
//!
//! Reference structure: three `context` blocks — `Minting`, `Batch Minting`,
//! `batchTransfer` — reproduced here as section headers.
//!
//! # Four things this suite settles that the spec text does not
//!
//! - **Mint succeeds while the contract is paused** (`testCanBeMintedEvenIfContractIsPaused`),
//!   confirming the reference setting for item 6's delegation.
//! - **Mint fails when the contract is deactivated**, and **fails when the
//!   recipient is frozen** — so mint's guard path checks deactivation and
//!   freeze, never pause.
//! - **A frozen *minter* can still mint** (`testFrozenMinterCanStillMint`).
//!   Freezing an address blocks its tokens, not its role. Easy to get wrong.
//! - **The spender is propagated to the rule engine** on mint and batch mint,
//!   which is why the compliance hook carries the operator rather than
//!   inferring it.
//!
//! # Where this port deliberately differs
//!
//! - The reference emits **both** `Transfer(0x0, to, value)` and
//!   `Mint(sender, to, value, data)`. Soroban's `Address` has no zero value and
//!   SEP-41 defines a `mint` event, so we emit `mint` alone. Ported event
//!   assertions check the SEP-41 shape (`docs/reference-divergence.md`).
//! - The reference's `data` / reason-string overloads have no SEP-41
//!   counterpart and are not carried; the `*_with_reason` tests are skipped with
//!   that reason rather than dropped.
//! - **The 4 spender-propagation tests are real and passing.** `mint` and
//!   `batch_mint` call `validate_mint` with `TransferKind::Operator(caller)`
//!   (`issuance.rs`), so a rule learns who minted.
//! - **`batchTransfer` is built and its whole `context` is ported** — the
//!   reference's sixth entry point, `_minterTransferOverride`: a minter moving
//!   *its own* tokens under `onlyMinter`, validated as a transfer with the
//!   operator threaded as spender. The two tests that carry the design are
//!   `test_cannot_batch_transfer_more_tokens_than_own`, which fails unless the
//!   sender's balance is re-read per item, and the frozen pair — a frozen
//!   minter **can** still mint but **cannot** batch-transfer, because this path
//!   moves tokens it owns rather than creating new ones.

#![allow(unused_imports)]

use soroban_sdk::{testutils::Address as _, vec, Address, MuxedAddress, Symbol, TryFromVal};

use cmtat_token::Error;
use cmtat_types::{roles, TransferKind};

use crate::assert_err;
#[cfg(feature = "standard")]
use crate::common::{attach_recording_engine, RecordingEngine};
use crate::common::{last_event, sep41_amount, topic_symbol, transfer_events, TestEnv};

// ===========================================================================
// context('Minting')
// ===========================================================================

/// Reference `testMint`: two sequential mints, each checked for balance, total
/// supply, and its event. The reference also asserts a `Transfer(0x0, to,
/// value)` alongside `Mint`; we emit `mint` alone (see the module doc
/// comment), so only the `mint` event is checked here.
///
/// The event check runs **immediately** after each `mint` call, before any
/// other client call — `Events::all()` returns only "events published by the
/// last contract invocation", so an interleaved `balance()`/`total_supply()`
/// read (itself an invocation) would silently empty it before the assertion
/// ran.
fn assert_mint_sequence(env: &TestEnv, sender: &Address) {
    const VALUE1: i128 = 20;
    const VALUE2: i128 = 50;

    assert_eq!(env.token.balance(&env.alice), 0);

    let to1: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to1, &VALUE1, sender);
    let (topics, data) = last_event(&env.env);
    assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "mint"));
    assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.alice);
    assert_eq!(sep41_amount(&env.env, &data), VALUE1);
    assert_eq!(env.token.balance(&env.alice), VALUE1);
    assert_eq!(env.token.total_supply(), VALUE1);

    let to2: MuxedAddress = env.bob.clone().into();
    env.token.mint(&to2, &VALUE2, sender);
    let (topics, data) = last_event(&env.env);
    assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "mint"));
    assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.bob);
    assert_eq!(sep41_amount(&env.env, &data), VALUE2);
    assert_eq!(env.token.balance(&env.bob), VALUE2);
    assert_eq!(env.token.total_supply(), VALUE1 + VALUE2);
}

/// "The admin is assigned the MINTER role when the contract is deployed" —
/// the owner-only path: with no role provider, the owner is the sole
/// authority and therefore the minter.
#[test]
fn test_can_be_minted_by_admin() {
    let env = TestEnv::default();
    assert_mint_sequence(&env, &env.owner);
}

#[test]
fn test_can_mint_by_a_new_minter() {
    // The reference grants MINTER to `address1` and then runs the same
    // `testMint` fixture, whose first mint target is also `address1` — the
    // new minter mints to itself along the way. `alice` plays both roles here
    // for the same reason.
    let env = TestEnv::builder().with_role_provider().build();
    env.grant_role(&env.alice, roles::MINTER);
    assert_mint_sequence(&env, &env.alice);
}

/// The reference's `mint` has a `data` overload carrying a reason string. We
/// carry no such parameter — there is no SEP-41 counterpart.
#[test]
#[ignore = "platform: no reason parameter on mint (no SEP-41 counterpart)"]
fn test_can_be_minted_with_reason_by_admin() {
    todo!()
}

#[test]
#[ignore = "platform: no reason parameter on mint (no SEP-41 counterpart)"]
fn test_can_mint_with_reason_by_a_new_minter() {
    todo!()
}

#[test]
fn test_cannot_mint_by_non_minter() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    assert_err!(env.token.try_mint(&to, &20, &env.outsider), Error::Unauthorised);
}

/// Confirms the reference setting for item 6's delegation: minting is **not** blocked by
/// the pause unless the issuer configures it to be.
#[test]
fn test_can_be_minted_even_if_contract_is_paused() {
    let env = TestEnv::default();
    env.token.pause(&env.owner);
    assert_mint_sequence(&env, &env.owner);
}

#[test]
fn test_cannot_be_minted_if_contract_is_deactivated() {
    let env = TestEnv::default();
    env.token.pause(&env.owner);
    env.token.deactivate_contract(&env.owner);
    let to: MuxedAddress = env.alice.clone().into();
    assert_err!(env.token.try_mint(&to, &20, &env.owner), Error::Deactivated);
}

#[test]
fn test_cannot_be_minted_if_to_is_frozen() {
    let env = TestEnv::default();
    env.token.set_address_frozen(&env.alice, &true, &env.owner);
    let to: MuxedAddress = env.alice.clone().into();
    assert_err!(env.token.try_mint(&to, &20, &env.owner), Error::AddressFrozen);
}

/// Freezing an address blocks its *tokens*, not its *role*.
#[test]
fn test_frozen_minter_can_still_mint() {
    let env = TestEnv::default();
    env.token.set_address_frozen(&env.owner, &true, &env.owner);
    assert!(env.token.is_frozen(&env.owner));
    let to: MuxedAddress = env.bob.clone().into();
    env.token.mint(&to, &20, &env.owner);
    assert_eq!(env.token.balance(&env.bob), 20);
}

#[test]
fn test_frozen_minter_can_still_batch_mint() {
    let env = TestEnv::default();
    env.token.set_address_frozen(&env.owner, &true, &env.owner);
    env.token.batch_mint(
        &vec![&env.env, env.bob.clone(), env.outsider.clone()],
        &vec![&env.env, 20, 50],
        &env.owner,
    );
    assert_eq!(env.token.balance(&env.bob), 20);
    assert_eq!(env.token.balance(&env.outsider), 50);
}

#[cfg(feature = "standard")]
/// The operator reaches the engine as the spender rather
/// than being inferred.
#[test]
fn test_mint_propagates_spender_to_rule_engine() {
    let env = TestEnv::builder().with_role_provider().build();
    let minter = Address::generate(&env.env);
    env.grant_role(&minter, roles::MINTER);
    let engine = attach_recording_engine(&env);

    env.token.mint(MuxedAddress::from(env.alice.clone()), &100, &minter);

    // The reference passes the minter as `spender` on the 4-arg hook, with
    // `from` the zero address. Ours names it instead, because there is no
    // zero address to signify a mint.
    let kind = env.env.as_contract(&engine, || RecordingEngine::last_kind(env.env.clone()));
    assert_eq!(kind, Some(TransferKind::Operator(minter)));
}

#[cfg(feature = "standard")]
#[test]
fn test_mint_with_rule_engine_authorized_spender_can_mint() {
    let env = TestEnv::builder().with_role_provider().build();
    let minter = Address::generate(&env.env);
    let other = Address::generate(&env.env);
    env.grant_role(&minter, roles::MINTER);
    env.grant_role(&other, roles::MINTER);
    let engine = attach_recording_engine(&env);
    env.env.as_contract(&engine, || RecordingEngine::only_allow(env.env.clone(), minter.clone()));

    // Authorised operator: permitted.
    env.token.mint(MuxedAddress::from(env.alice.clone()), &100, &minter);
    assert_eq!(env.token.balance(&env.alice), 100);

    // A different minter, equally role-holding, is refused by the engine —
    // which is only expressible because the operator's identity reaches it.
    assert!(env.token.try_mint(MuxedAddress::from(env.alice.clone()), &50, &other).is_err());
    assert_eq!(env.token.balance(&env.alice), 100);
}

// ===========================================================================
// context('Batch Minting')
// ===========================================================================
//
// Batching is in scope: spec §2.1 contemplates atomic burn-and-mint, and
// Soroban batches naturally. Note the event-size ceiling —
// `tx_max_contract_events_size_bytes` is 16,384 — which a per-item event will
// hit before the transaction's other limits. The reference sidesteps it with a
// single batch-level event; we deliberately do not (`docs/reference-divergence.md`).

/// Reference `testMintBatch`: `[admin, address1, address2]` mapped to
/// `[owner, alice, bob]` — the owner is a legitimate batch recipient alongside
/// being (in the no-provider path) the sender.
///
/// No per-item event assertions here — the per-item `mint` event shape is
/// already pinned by `assert_mint_sequence` above, and this contract emits
/// one `mint` event per holder rather than one batch-level event
/// (`docs/reference-divergence.md`; see `assert_batch_burn_sequence` in
/// `erc20_burn_module_common.rs`, which documents the same choice for
/// `batch_burn`).
fn assert_batch_mint_sequence(env: &TestEnv, sender: &Address) {
    let holders = vec![&env.env, env.owner.clone(), env.alice.clone(), env.bob.clone()];
    let amounts = vec![&env.env, 10i128, 100, 1000];

    env.token.batch_mint(&holders, &amounts, sender);

    assert_eq!(env.token.balance(&env.owner), 10);
    assert_eq!(env.token.balance(&env.alice), 100);
    assert_eq!(env.token.balance(&env.bob), 1000);
    assert_eq!(env.token.total_supply(), 1110);
}

/// "The admin is assigned the MINTER role when the contract is deployed."
#[test]
fn test_can_be_minted_batch_by_admin() {
    let env = TestEnv::default();
    assert_batch_mint_sequence(&env, &env.owner);
}

#[test]
fn test_can_be_mint_batched_by_a_new_minter() {
    // Same shape as `test_can_mint_by_a_new_minter`: the reference grants
    // MINTER to `address1`, who is also one of `testMintBatch`'s recipients.
    let env = TestEnv::builder().with_role_provider().build();
    env.grant_role(&env.alice, roles::MINTER);
    assert_batch_mint_sequence(&env, &env.alice);
}

#[cfg(feature = "standard")]
#[test]
fn test_batch_mint_propagates_spender_to_rule_engine() {
    let env = TestEnv::builder().with_role_provider().build();
    let minter = Address::generate(&env.env);
    env.grant_role(&minter, roles::MINTER);
    let engine = attach_recording_engine(&env);

    env.token.batch_mint(
        &vec![&env.env, env.alice.clone(), env.bob.clone()],
        &vec![&env.env, 10, 20],
        &minter,
    );

    let kind = env.env.as_contract(&engine, || RecordingEngine::last_kind(env.env.clone()));
    assert_eq!(kind, Some(TransferKind::Operator(minter)));
}

#[cfg(feature = "standard")]
#[test]
fn test_batch_mint_with_rule_engine_authorized_spender_can_mint() {
    let env = TestEnv::builder().with_role_provider().build();
    let minter = Address::generate(&env.env);
    let other = Address::generate(&env.env);
    env.grant_role(&minter, roles::MINTER);
    env.grant_role(&other, roles::MINTER);
    let engine = attach_recording_engine(&env);
    env.env.as_contract(&engine, || RecordingEngine::only_allow(env.env.clone(), minter.clone()));

    env.token.batch_mint(&vec![&env.env, env.alice.clone()], &vec![&env.env, 10], &minter);
    assert_eq!(env.token.balance(&env.alice), 10);

    assert!(env
        .token
        .try_batch_mint(&vec![&env.env, env.alice.clone()], &vec![&env.env, 10], &other)
        .is_err());
    assert_eq!(env.token.balance(&env.alice), 10);
}

#[test]
fn test_cannot_batch_mint_by_non_minter() {
    let env = TestEnv::default();
    let holders = vec![&env.env, env.owner.clone(), env.alice.clone(), env.bob.clone()];
    let amounts = vec![&env.env, 10i128, 100, 1000];
    assert_err!(env.token.try_batch_mint(&holders, &amounts, &env.outsider), Error::Unauthorised);
}

#[test]
fn test_cannot_batch_mint_if_length_mismatch_missing_addresses() {
    let env = TestEnv::default();
    // Number of addresses is insufficient.
    let holders = vec![&env.env, env.owner.clone(), env.alice.clone()];
    let amounts = vec![&env.env, 10i128, 100, 1000];
    assert_err!(env.token.try_batch_mint(&holders, &amounts, &env.owner), Error::InvalidBatch);
}

#[test]
fn test_cannot_batch_mint_if_length_mismatch_too_many_addresses() {
    let env = TestEnv::default();
    // There are too many addresses.
    let holders =
        vec![&env.env, env.owner.clone(), env.alice.clone(), env.alice.clone(), env.alice.clone()];
    let amounts = vec![&env.env, 10i128, 100, 1000];
    assert_err!(env.token.try_batch_mint(&holders, &amounts, &env.owner), Error::InvalidBatch);
}

/// `TOS` is the reference's name for the recipient list ("to"s). The reference
/// rejects an empty batch; this token treats it as a no-op, as OpenZeppelin's
/// RWA token does (divergence D-22).
#[test]
#[ignore = "divergence D-22: an empty batch is a no-op here, as in OpenZeppelin's RWA token"]
fn test_cannot_batch_mint_if_tos_is_empty() {
    let env = TestEnv::default();
    assert_err!(
        env.token.try_batch_mint(&vec![&env.env], &vec![&env.env], &env.owner),
        Error::InvalidBatch
    );
}

#[test]
fn test_can_be_minted_batch_even_if_contract_is_paused() {
    let env = TestEnv::default();
    env.token.pause(&env.owner);
    assert_batch_mint_sequence(&env, &env.owner);
}

#[test]
fn test_cannot_be_batch_minted_if_contract_is_deactivated() {
    let env = TestEnv::default();
    env.token.pause(&env.owner);
    env.token.deactivate_contract(&env.owner);
    let holders = vec![&env.env, env.owner.clone(), env.alice.clone(), env.bob.clone()];
    let amounts = vec![&env.env, 10i128, 100, 1000];
    assert_err!(env.token.try_batch_mint(&holders, &amounts, &env.owner), Error::Deactivated);
}

#[test]
fn test_cannot_be_batch_minted_if_to_is_frozen() {
    let env = TestEnv::default();
    env.token.set_address_frozen(&env.alice, &true, &env.owner);
    let holders = vec![&env.env, env.alice.clone(), env.owner.clone(), env.bob.clone()];
    let amounts = vec![&env.env, 10i128, 100, 1000];
    assert_err!(env.token.try_batch_mint(&holders, &amounts, &env.owner), Error::AddressFrozen);
}

// ===========================================================================
// context('batchTransfer')
// ===========================================================================
//
// The minter-initiated transfer path — the reference's sixth entry point,
// `_minterTransferOverride`.

/// The reference's `beforeEach` for this context: **only the admin holds
/// tokens**, and it holds exactly the sum the batch is about to move. That
/// matters for `testCannotBatchTransferMoreTokensThanOwn`, which depends on the
/// balance being consumed as the batch runs.
/// The minter mints to **itself**, rather than the owner minting to it: with a
/// role provider configured the owner holds no roles at all, so an
/// owner-issued seed fails `NotMinter` in exactly the two tests that need a
/// distinct minter.
fn seed_minter(env: &TestEnv, minter: &Address, total: i128) {
    env.token.mint(MuxedAddress::from(minter.clone()), &total, minter);
}

/// Reference `testbatchTransfer`: three recipients credited, and a `Transfer`
/// event per recipient naming the minter as sender.
#[test]
fn test_batch_transfer() {
    let env = TestEnv::default();
    seed_minter(&env, &env.owner, 1110);
    let tos = vec![&env.env, env.alice.clone(), env.bob.clone(), env.outsider.clone()];
    let amounts = vec![&env.env, 10i128, 100, 1000];

    env.token.batch_transfer(&env.owner, &tos, &amounts);

    // Events first — any read below is an invocation and would clear them.
    let events = transfer_events(&env.env);
    assert_eq!(events.len(), 3, "one transfer event per recipient (divergence D-19)");
    for (i, to) in [&env.alice, &env.bob, &env.outsider].iter().enumerate() {
        assert_eq!(events[i].0, env.owner, "the sender is the minter");
        assert_eq!(&events[i].1, *to);
        assert_eq!(events[i].2, amounts.get(i as u32).unwrap());
    }

    assert_eq!(env.token.balance(&env.alice), 10);
    assert_eq!(env.token.balance(&env.bob), 100);
    assert_eq!(env.token.balance(&env.outsider), 1000);
    assert_eq!(env.token.balance(&env.owner), 0, "the minter moved its whole holding");
    assert_eq!(env.token.total_supply(), 1110, "a transfer creates nothing");
}

/// **The test that pins the per-item balance re-read.** The second amount is
/// one more than the minter holds *after the first item has been paid*, so it
/// only fails if the sender's balance is consulted again on each iteration. A
/// hoisted snapshot taken once before the loop passes every other test in this
/// context and fails this one.
#[test]
fn test_cannot_batch_transfer_more_tokens_than_own() {
    let env = TestEnv::default();
    seed_minter(&env, &env.owner, 1110);
    let tos = vec![&env.env, env.alice.clone(), env.bob.clone(), env.outsider.clone()];
    // 1110 - 10 = 1100 left after the first item; ask for 1101.
    let amounts = vec![&env.env, 10i128, 1101, 1000];

    assert_err!(
        env.token.try_batch_transfer(&env.owner, &tos, &amounts),
        Error::InsufficientBalance
    );
    // The whole call reverted, so the first item did not stick either.
    assert_eq!(env.token.balance(&env.alice), 0);
    assert_eq!(env.token.balance(&env.owner), 1110);
}

// The reference has `CMTAT_MintModule_TosValueslengthMismatch` and
// `CMTAT_MintModule_EmptyTos`. Here a length mismatch is `InvalidBatch` and an
// empty batch is a no-op (divergence D-22), as for `batch_mint`.
#[test]
fn test_cannot_batch_transfer_if_length_mismatch_missing_addresses() {
    let env = TestEnv::default();
    seed_minter(&env, &env.owner, 1110);
    let tos = vec![&env.env, env.alice.clone(), env.bob.clone()];
    let amounts = vec![&env.env, 10i128, 100, 1000];
    assert_err!(env.token.try_batch_transfer(&env.owner, &tos, &amounts), Error::InvalidBatch);
}

#[test]
fn test_cannot_batch_transfer_if_length_mismatch_too_many_addresses() {
    let env = TestEnv::default();
    seed_minter(&env, &env.owner, 1110);
    let tos =
        vec![&env.env, env.alice.clone(), env.bob.clone(), env.alice.clone(), env.alice.clone()];
    let amounts = vec![&env.env, 10i128, 100, 1000];
    assert_err!(env.token.try_batch_transfer(&env.owner, &tos, &amounts), Error::InvalidBatch);
}

#[test]
#[ignore = "divergence D-22: an empty batch is a no-op here, as in OpenZeppelin's RWA token"]
fn test_cannot_batch_transfer_if_tos_is_empty() {
    let env = TestEnv::default();
    seed_minter(&env, &env.owner, 1110);
    assert_err!(
        env.token.try_batch_transfer(&env.owner, &vec![&env.env], &vec![&env.env]),
        Error::InvalidBatch
    );
}

/// Unlike mint, the transfer path **is** blocked by the pause — the contrast
/// with `test_can_be_minted_batch_even_if_contract_is_paused` is the point.
#[test]
fn test_cannot_be_batch_transfer_if_contract_is_paused() {
    let env = TestEnv::default();
    seed_minter(&env, &env.owner, 1110);
    env.token.pause(&env.owner);
    let tos = vec![&env.env, env.owner.clone(), env.alice.clone(), env.bob.clone()];
    let amounts = vec![&env.env, 10i128, 100, 1000];
    assert_err!(env.token.try_batch_transfer(&env.owner, &tos, &amounts), Error::Paused);
}

/// Reference name kept verbatim (`BatchMTransfer`), so the two
/// suites diff cleanly.
///
/// The reference expects `EnforcedPause` here rather than a deactivation error,
/// because deactivating requires a prior pause and its guard order surfaces the
/// pause first. Ours checks deactivation before pause (`validate::check_transfer`),
/// so the *code* differs while the outcome — rejected, permanently — does not.
/// `batch_mint`'s ported deactivation test makes the same substitution.
#[test]
fn test_cannot_be_batch_m_transfer_if_contract_is_deactivated() {
    let env = TestEnv::default();
    seed_minter(&env, &env.owner, 1110);
    env.token.pause(&env.owner);
    env.token.deactivate_contract(&env.owner);
    let tos = vec![&env.env, env.owner.clone(), env.alice.clone(), env.bob.clone()];
    let amounts = vec![&env.env, 10i128, 100, 1000];
    assert_err!(env.token.try_batch_transfer(&env.owner, &tos, &amounts), Error::Deactivated);
}

/// The first item is the minter paying **itself**, exactly as the reference's
/// `TOKEN_HOLDER` list has it, so the rejection has to come from the second.
#[test]
fn test_cannot_be_batch_transfer_if_to_is_frozen() {
    let env = TestEnv::default();
    seed_minter(&env, &env.owner, 1110);
    env.token.set_address_frozen(&env.alice, &true, &env.owner);
    let tos = vec![&env.env, env.owner.clone(), env.alice.clone(), env.bob.clone()];
    let amounts = vec![&env.env, 10i128, 100, 1000];
    assert_err!(env.token.try_batch_transfer(&env.owner, &tos, &amounts), Error::AddressFrozen);
}

/// Here a frozen minter **is** blocked — because this path moves the minter's
/// own tokens, where minting creates new ones. The pair with
/// `test_frozen_minter_can_still_mint` is the clearest statement in the whole
/// reference suite of what freezing an address does.
#[test]
fn test_cannot_batch_transfer_if_minter_is_frozen() {
    let env = TestEnv::default();
    seed_minter(&env, &env.owner, 1110);
    env.token.set_address_frozen(&env.owner, &true, &env.owner);
    let tos = vec![&env.env, env.alice.clone(), env.bob.clone(), env.outsider.clone()];
    let amounts = vec![&env.env, 10i128, 100, 1000];
    assert_err!(env.token.try_batch_transfer(&env.owner, &tos, &amounts), Error::AddressFrozen);
}

#[cfg(feature = "standard")]
/// The reference's `RuleEngineMock` is constructed with the one address it will
/// accept as spender, and the revert names the spender it actually saw. Ours
/// records the `TransferKind` instead, which carries the same fact directly:
/// the operator must be the **minter**, not the holder-side `Standard` variant
/// and not `Delegated`.
#[test]
fn test_batch_transfer_propagates_spender_to_rule_engine() {
    let env = TestEnv::builder().with_role_provider().build();
    let minter = Address::generate(&env.env);
    env.grant_role(&minter, roles::MINTER);
    seed_minter(&env, &minter, 1110);
    let engine = attach_recording_engine(&env);

    let tos = vec![&env.env, env.alice.clone(), env.bob.clone(), env.outsider.clone()];
    let amounts = vec![&env.env, 10i128, 100, 1000];
    env.token.batch_transfer(&minter, &tos, &amounts);

    let kind = env.env.as_contract(&engine, || RecordingEngine::last_kind(env.env.clone()));
    assert_eq!(kind, Some(TransferKind::Operator(minter)));
}

#[cfg(feature = "standard")]
#[test]
fn test_batch_transfer_with_rule_engine_authorized_spender_can_transfer() {
    let env = TestEnv::builder().with_role_provider().build();
    let minter = Address::generate(&env.env);
    let other = Address::generate(&env.env);
    env.grant_role(&minter, roles::MINTER);
    env.grant_role(&other, roles::MINTER);
    seed_minter(&env, &minter, 33);
    seed_minter(&env, &other, 33);
    let engine = attach_recording_engine(&env);
    env.env.as_contract(&engine, || RecordingEngine::only_allow(env.env.clone(), minter.clone()));

    let tos = vec![&env.env, env.alice.clone(), env.bob.clone(), env.outsider.clone()];
    let amounts = vec![&env.env, 10i128, 11, 12];

    // The authorised operator passes...
    env.token.batch_transfer(&minter, &tos, &amounts);
    assert_eq!(env.token.balance(&env.alice), 10);

    // ...and an equally-roled one that the engine does not name does not. The
    // negative half is what makes this a test of the *spender* rather than of
    // the engine being attached at all.
    assert_err!(
        env.token.try_batch_transfer(&other, &tos, &amounts),
        Error::TransferRejectedByRuleEngine
    );
}
