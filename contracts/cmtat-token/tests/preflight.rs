//! The pre-flight surface's own properties — the ones no ported reference test
//! can cover, because the reference has no equivalent to state them about.
//!
//! `validation_module_common.rs` ports CMTA's behavioural tests for
//! `canTransfer` / `canTransferFrom` / `canSend` / `canReceive`, and those cover
//! *what answer* each returns. This file covers two things that are ours:
//!
//! 1. **A view must not write.** `check_transfer` exists precisely so a
//!    pre-flight can reuse the guard chain without running
//!    `rule_engine::notify`, which is a state-mutating cross-contract call into
//!    every registered rule. Nothing in the ported suite would notice if that
//!    split were undone — the answers would all still be right, and a
//!    conditional-transfer rule would silently advance its approval count every
//!    time somebody asked it a question. The test here fails if the
//!    pre-flight in `src/preflight.rs` calls `validate_transfer` instead of
//!    `check_transfer`, which the reference suite cannot catch.
//!
//! 2. **`can_transfer_from` must judge the spender, not just the parties.**
//!    The spender travels inside `TransferKind::Delegated`, and dropping it
//!    would leave `can_transfer_from` answering the plain-transfer question —
//!    which is right often enough to pass every test that does not freeze a
//!    spender specifically.

#![cfg(test)]

use soroban_sdk::{testutils::Address as _, Address, MuxedAddress};

#[path = "common/mod.rs"]
mod common;

#[cfg(feature = "standard")]
use common::attach_recording_engine;
use common::TestEnv;

#[cfg(feature = "standard")]
/// A `can_transfer` must leave the engine's notify state untouched.
///
/// `RecordingEngine::last_kind` is `None` until something notifies it, so a
/// fresh environment plus one pre-flight question is exactly the shape that
/// distinguishes "asked" from "told".
#[test]
fn can_transfer_does_not_notify_the_rule_engine() {
    let env = TestEnv::default();
    let engine = attach_recording_engine(&env);
    let recorder = common::RecordingEngineClient::new(&env.env, &engine);

    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    // The mint itself notifies, so clear the slate by asserting what it left
    // and then measuring the *change* a pre-flight makes.
    let after_mint = recorder.last_kind();
    assert!(after_mint.is_some(), "the mint should have notified");

    let answer = env.token.can_transfer(&env.alice, &env.bob, &10);
    assert!(answer, "an ordinary transfer should be permitted here");

    assert_eq!(
        recorder.last_kind(),
        after_mint,
        "can_transfer notified the rule engine — a view must not write. \
         This is what `validate::check_transfer` exists to prevent."
    );
}

#[cfg(feature = "standard")]
/// The same property for the delegated variant, which takes a different path
/// through `check_transfer` (it builds a `Delegated` kind).
#[test]
fn can_transfer_from_does_not_notify_the_rule_engine() {
    let env = TestEnv::default();
    let engine = attach_recording_engine(&env);
    let recorder = common::RecordingEngineClient::new(&env.env, &engine);

    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    let after_mint = recorder.last_kind();

    env.token.can_transfer_from(&env.outsider, &env.alice, &env.bob, &10);

    assert_eq!(
        recorder.last_kind(),
        after_mint,
        "can_transfer_from notified the rule engine — a view must not write"
    );
}

/// Freezing the **spender** must make `can_transfer_from` answer `false`, even
/// though both the sender and the recipient are perfectly able to trade.
///
/// This is the assertion that pins the spender being carried through
/// `TransferKind::Delegated`. Drop it and the function still answers correctly
/// for every case where the spender is not the problem.
#[test]
fn can_transfer_from_is_false_when_only_the_spender_is_frozen() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);

    let spender = Address::generate(&env.env);

    // Nothing is frozen: the delegated transfer is permitted.
    assert!(env.token.can_transfer_from(&spender, &env.alice, &env.bob, &10));

    env.token.set_address_frozen(&spender, &true, &env.owner);

    assert!(
        !env.token.can_transfer_from(&spender, &env.alice, &env.bob, &10),
        "a frozen spender must not be able to move someone else's tokens"
    );

    // And the plain-transfer question is unaffected — which is what makes the
    // assertion above about the spender specifically rather than about freeze
    // in general.
    assert!(
        env.token.can_transfer(&env.alice, &env.bob, &10),
        "freezing the spender must not block a direct transfer between the same parties"
    );
}

/// `can_transfer` must consult the token's own guard chain, not only the engine.
/// Pause is the cheapest of those to observe and the easiest to drop by
/// accident.
#[test]
fn can_transfer_is_false_when_paused() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    assert!(env.token.can_transfer(&env.alice, &env.bob, &10));

    env.token.pause(&env.owner);

    assert!(!env.token.can_transfer(&env.alice, &env.bob, &10));
    assert!(!env.token.can_transfer_from(&env.outsider, &env.alice, &env.bob, &10));
}

#[cfg(feature = "standard")]
/// With `frozen == 0` there is no active-balance check at all, so this answers
/// `true` for an amount the sender cannot afford — a port of the reference's
/// `_checkActiveBalance`, which short-circuits the same way (D-2). The
/// reference's `canTransfer` does not weigh the amount; ours does (D-52).
#[test]
fn can_transfer_ignores_the_total_balance_until_something_is_frozen() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);

    assert!(env.token.can_transfer(&env.alice, &env.bob, &100));
    assert!(
        env.token.can_transfer(&env.alice, &env.bob, &101),
        "with nothing frozen the reference runs no active-balance check, and neither do we"
    );

    // Freeze part of the balance and the check switches on.
    env.token.freeze_partial_tokens(&env.alice, &50, &env.owner);

    assert!(
        !env.token.can_transfer(&env.alice, &env.bob, &100),
        "partially frozen tokens are not spendable, so the pre-flight must say so"
    );
    assert!(env.token.can_transfer(&env.alice, &env.bob, &50));
}

/// A negative amount is rejected rather than answered.
#[test]
fn can_transfer_is_false_for_a_negative_amount() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);

    assert!(!env.token.can_transfer(&env.alice, &env.bob, &-1));
}
