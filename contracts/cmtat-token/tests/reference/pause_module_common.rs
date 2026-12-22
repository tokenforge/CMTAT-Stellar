//! Ported from CMTA/CMTAT `test/common/PauseModuleCommon.js`
//! at v3.3.0-rc3 (`658672f1`). MPL-2.0.
//! https://github.com/CMTA/CMTAT
//!
//! Reference structure: two `context` blocks, `Pause` and
//! `DeactivateContract`, reproduced here as section headers, in the
//! reference's own order. There is no `beforeEach` mint in this file, and
//! none is needed on this side either: [`crate::validate::validate_transfer`]
//! checks pause and deactivation *before* the balance debit
//! (`balance::update`), so a holder with a zero balance still surfaces
//! `Paused`/`Deactivated` rather than `InsufficientBalance` — exactly the
//! reference's own load order (`_checkTransferred` runs the pause/deactivation
//! gate ahead of the ERC-20 core's balance check).
//!
//! # Address mapping
//!
//! `address1` -> `alice`, `address2` -> `bob`, `address3` -> `outsider`, `admin`
//! -> `owner` (with no role provider, the owner holds every role,
//! including `PAUSER_ROLE`, matching "the admin is assigned the PAUSER role
//! when the contract is deployed").
//!
//! # What this suite settles
//!
//! - **`testCannotDeactivatedIfNotInPause` is the load-bearing test for the
//!   paused-first precondition on deactivation.** It is a real, passing
//!   assertion here — `deactivate_contract` without a prior `pause` returns
//!   [`Error::NotPaused`] — which is precisely the reference behaviour we adopt
//!   and the reason `testCannotDeactivatedIfNotInPause` can be ported at all
//!   rather than skipped.
//! - **The role check runs before the pause-state check.**
//!   `testCannotBeDeactivatedByNonAdmin` calls `deactivateContract()` from a
//!   non-admin with the contract still unpaused and still expects the
//!   authorisation error, not `NotPaused` — `deactivate.rs`'s
//!   `deactivate_contract` checks `auth::require_role` first, matching this,
//!   the same order `freeze.rs` uses for `batch_set_address_frozen`.
//! - **`unpause` refuses once deactivated** — the reference's actual
//!   irreversibility mechanism for item 9 — confirmed by the tail of
//!   `testCanDeactivatedByAdminIfContractIsPaused`.
//!
//! # Where this port deliberately differs
//!
//! - **Views are not asserted here.** `detectTransferRestriction(From)` and
//!   `messageForTransferRestriction` have no counterpart (D-25); `canTransfer`
//!   and `canTransferFrom` do (`src/preflight.rs`) and are tested in
//!   `tests/preflight.rs`, as `enforcement_module_common.rs` also records. Every
//!   assertion built on one of those views is dropped; the reference itself
//!   guards each behind `if (!this.generic)` / `if (!this.erc1404 &&
//!   !this.generic)`, so dropping them here stays inside the reference
//!   suite's own notion of an optional assertion. The transfer/transferFrom
//!   **outcome** each view predicts is asserted directly instead.
//! - **A deactivated-but-paused transfer surfaces `Deactivated`, not
//!   `Paused`.** The reference's `ValidationModule` deliberately does *not*
//!   check deactivation on the transfer path — "the contract will be in the
//!   pause state if deactivated" — so its transfer reverts with
//!   `EnforcedPause` even after `deactivateContract()`. We keep the explicit
//!   deactivation check on transfer as defence in depth (divergence D-6),
//!   and it runs before the pause check, so the observable error
//!   differs even though the outcome — the transfer is blocked — is
//!   identical. `test_can_deactivated_by_admin_if_contract_is_paused` asserts
//!   [`Error::Deactivated`] where the JS asserts `EnforcedPause`, recorded as
//!   D-6.

#![allow(unused_imports)]

use soroban_sdk::{
    testutils::{Address as _, Events as _, Ledger as _},
    Address, Env, Map, MuxedAddress, Symbol, TryFromVal, Val,
};

use cmtat_token::Error;
use cmtat_types::roles;

use crate::common::{last_event, topic_symbol, TestEnv};
use crate::{assert_err, assert_void_err};

/// Assert the last event is a `Paused`/`Unpaused`/`Deactivated`-shaped event
/// naming `actor` — see `events.rs`. `name` is the event's own topic
/// (`"paused"`, `"unpaused"`, `"deactivated"`). `paused` and `unpaused` are
/// `[<name>]` with data `{ pauser }`, the RWA token's topic layout;
/// `deactivated` is `[<name>, actor]` with no data.
fn assert_actor_event(env: &Env, name: &str, actor: &Address) {
    let (topics, data) = last_event(env);
    assert_eq!(topic_symbol(env, &topics, 0), Symbol::new(env, name));
    let map = Map::<Symbol, Val>::try_from_val(env, &data).unwrap();
    if name == "deactivated" {
        assert_eq!(topics.len(), 2);
        assert_eq!(Address::try_from_val(env, &topics.get(1).unwrap()).unwrap(), *actor);
        assert!(map.is_empty());
    } else {
        assert_eq!(topics.len(), 1);
        assert_eq!(map.len(), 1);
        let pauser = map.get(Symbol::new(env, "pauser")).expect("no `pauser` key");
        assert_eq!(Address::try_from_val(env, &pauser).unwrap(), *actor);
    }
}

/// A transfer's error must not be [`Error::Paused`] — used where the JS
/// asserts `.to.not.be.revertedWithCustomError(this.cmtat, 'EnforcedPause')`
/// after an unpause. The transfer may still fail for another reason (here,
/// `InsufficientBalance`, since neither side of this suite mints a balance) —
/// only `Paused` specifically must be gone.
fn assert_transfer_not_blocked_by_pause(env: &TestEnv, from: &Address, to: &Address) {
    let dest: MuxedAddress = to.clone().into();
    let paused_error = soroban_sdk::Error::from_contract_error(Error::Paused as u32);
    match env.token.try_transfer(from, &dest, &10) {
        Ok(_) => {}
        Err(Ok(e)) => {
            assert_ne!(e, paused_error, "transfer still blocked by pause after unpause")
        }
        Err(Err(_)) => panic!("unexpected host error"),
    }
}

// ===========================================================================
// context('Pause') / ACCESS CONTROL
// ===========================================================================

#[test]
fn test_can_be_paused_by_admin() {
    let env = TestEnv::default();

    env.token.pause(&env.owner);

    assert_actor_event(&env.env, "paused", &env.owner);
    assert!(env.token.paused());
    let to: MuxedAddress = env.bob.clone().into();
    assert_void_err!(env.token.try_transfer(&env.alice, &to, &10), Error::Paused);
}

#[test]
fn test_can_be_paused_by_pauser_role() {
    let env = TestEnv::builder().with_role_provider().build();
    env.grant_role(&env.alice, roles::PAUSER);

    env.token.pause(&env.alice);

    assert_actor_event(&env.env, "paused", &env.alice);
    assert!(env.token.paused());
    let to: MuxedAddress = env.bob.clone().into();
    assert_void_err!(env.token.try_transfer(&env.alice, &to, &10), Error::Paused);
}

#[test]
fn test_cannot_be_paused_by_non_pauser() {
    let env = TestEnv::default();
    assert_err!(env.token.try_pause(&env.alice), Error::Unauthorised);
}

#[test]
fn test_can_be_unpaused_by_admin() {
    let env = TestEnv::default();
    env.token.pause(&env.owner);

    env.token.unpause(&env.owner);

    assert_actor_event(&env.env, "unpaused", &env.owner);
    assert!(!env.token.paused());
    assert_transfer_not_blocked_by_pause(&env, &env.alice, &env.bob);
}

#[test]
fn test_can_be_unpaused_by_a_new_pauser() {
    let env = TestEnv::builder().with_role_provider().build();
    env.grant_role(&env.owner, roles::PAUSER);
    env.token.pause(&env.owner);
    env.grant_role(&env.alice, roles::PAUSER);

    env.token.unpause(&env.alice);

    assert_actor_event(&env.env, "unpaused", &env.alice);
    assert!(!env.token.paused());
    assert_transfer_not_blocked_by_pause(&env, &env.alice, &env.bob);
}

#[test]
fn test_cannot_be_unpaused_by_non_pauser() {
    let env = TestEnv::default();
    env.token.pause(&env.owner);

    assert_err!(env.token.try_unpause(&env.alice), Error::Unauthorised);
}

// ===========================================================================
// context('Pause') / COMPLIANCE
// ===========================================================================

#[test]
fn test_cannot_transfer_token_when_paused_with_transfer() {
    let env = TestEnv::default();
    env.token.pause(&env.owner);

    let to: MuxedAddress = env.bob.clone().into();
    assert_void_err!(env.token.try_transfer(&env.alice, &to, &10), Error::Paused);
}

/// NM-3 (Nethermind AuditAgent v3.3.0-rc2): a holder must always be able to
/// sever ties with a spender, so revoking an allowance must remain possible
/// while paused.
#[test]
fn test_can_revoke_allowance_when_paused() {
    let env = TestEnv::default();
    let expiry = env.env.ledger().sequence() + 100;
    env.token.approve(&env.alice, &env.outsider, &20, &expiry);
    env.token.pause(&env.owner);

    env.token.approve(&env.alice, &env.outsider, &0, &0);
    assert_eq!(env.token.allowance(&env.alice, &env.outsider), 0);
}

/// The carve-out is limited to revocation: a non-zero grant stays blocked.
#[test]
fn test_cannot_grant_allowance_when_paused() {
    let env = TestEnv::default();
    env.token.pause(&env.owner);

    assert_void_err!(env.token.try_approve(&env.alice, &env.outsider, &20, &100), Error::Paused);
    assert_eq!(env.token.allowance(&env.alice, &env.outsider), 0);
}

#[test]
fn test_can_revoke_allowance_when_deactivated() {
    let env = TestEnv::default();
    let expiry = env.env.ledger().sequence() + 100;
    env.token.approve(&env.alice, &env.outsider, &20, &expiry);
    env.token.pause(&env.owner);
    env.token.deactivate_contract(&env.owner);

    env.token.approve(&env.alice, &env.outsider, &0, &0);
    assert_eq!(env.token.allowance(&env.alice, &env.outsider), 0);
}

#[test]
fn test_cannot_transfer_token_when_paused_with_transfer_from() {
    let env = TestEnv::default();
    let expiry = env.env.ledger().sequence() + 100;
    env.token.approve(&env.alice, &env.outsider, &20, &expiry);
    env.token.pause(&env.owner);

    assert_void_err!(
        env.token.try_transfer_from(&env.outsider, &env.alice, &env.bob, &10),
        Error::Paused
    );
}

// ===========================================================================
// context('DeactivateContract')
// ===========================================================================

/// The tail of this test — `unpause` reverting — is the reference's actual
/// irreversibility mechanism for item 9, ported verbatim from the JS's own
/// closing assertion.
#[test]
fn test_can_deactivated_by_admin_if_contract_is_paused() {
    let env = TestEnv::default();
    env.token.pause(&env.owner);

    env.token.deactivate_contract(&env.owner);

    assert_actor_event(&env.env, "deactivated", &env.owner);
    assert!(env.token.deactivated());
    assert!(env.token.paused());

    // Transfer is reverted. Under our precondition-plus-explicit-check design
    // this surfaces as `Deactivated`, not the reference's `EnforcedPause`
    // — see the module doc comment's "where this port deliberately differs".
    let to: MuxedAddress = env.bob.clone().into();
    assert_void_err!(env.token.try_transfer(&env.alice, &to, &10), Error::Deactivated);

    // Unpause is reverted.
    assert_err!(env.token.try_unpause(&env.owner), Error::Deactivated);
}

/// **The load-bearing test for the paused-first precondition.** A real,
/// passing assertion — not a skip — because the token adopts the reference's
/// precondition, so this ports cleanly: `deactivate_contract` without a prior
/// `pause` returns [`Error::NotPaused`], mirroring the reference's
/// `ExpectedPause`.
#[test]
fn test_cannot_deactivated_if_not_in_pause() {
    let env = TestEnv::default();
    assert_err!(env.token.try_deactivate_contract(&env.owner), Error::NotPaused);
}

/// The role check runs **before** the pause-state check: a non-admin is
/// refused even though the contract is not paused, so the error is
/// `Unauthorised`, not `NotPaused` — see the module doc comment.
#[test]
fn test_cannot_be_deactivated_by_non_admin() {
    let env = TestEnv::default();
    assert_err!(env.token.try_deactivate_contract(&env.alice), Error::Unauthorised);
    assert!(!env.token.deactivated());
}

#[test]
fn test_cannot_be_deactivated_twice() {
    let env = TestEnv::default();
    env.token.pause(&env.owner);
    env.token.deactivate_contract(&env.owner);

    assert_err!(env.token.try_deactivate_contract(&env.owner), Error::AlreadyDeactivated);
}
