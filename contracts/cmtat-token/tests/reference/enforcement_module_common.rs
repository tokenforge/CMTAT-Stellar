//! Ported from CMTA/CMTAT `test/common/EnforcementModuleCommon.js`
//! at v3.3.0-rc3 (`658672f1`). MPL-2.0.
//! https://github.com/CMTA/CMTAT
//!
//! Reference structure: one `context` block, `Freeze`, split into three
//! comment banners inside it — `ACCESS CONTROL`, `COMPLIANCE CHECK`,
//! `INPUT PARAMETERS` — reproduced here as section headers, in the reference's
//! own order. `beforeEach` mints 50 to `address1`; [`setup`] does the same to
//! `alice`.
//!
//! # Address mapping
//!
//! `address1` -> `alice`, `address2` -> `bob`, `address3` -> `outsider`. The
//! third address is only ever used as an arbitrary third party in this file —
//! not in its harness sense of "holds no role" — since several tests need
//! three distinct addresses at once and [`crate::common::TestEnv`] has no
//! fourth ordinary holder.
//!
//! # What this suite settles
//!
//! - **One function serves both freeze and unfreeze** — `setAddressFrozen`,
//!   [`CmtatToken::set_address_frozen`] here — confirmed by `testFreeze` and
//!   `testUnfreeze` sharing the same call with opposite `status`.
//! - **`batchSetAddressFrozen` takes parallel vectors**, not one shared bool —
//!   `testAdminCanBatchPartialFreezeAddress` freezes and unfreezes different
//!   addresses in the *same* call, which only parallel vectors can express.
//! - **A zero-amount `approve` succeeds while either party is frozen (Nethermind AuditAgent finding NM-3 on CMTAT)**:
//!   `testCanRevokeAllowanceWhenSpenderIsFrozen` and
//!   `testCanRevokeAllowanceWhenOwnerIsFrozen` assert it, and
//!   [`crate::validate::validate_approve`]'s early return on `amount == 0`
//!   provides it.
//! - **The role check runs before the batch-shape check.**
//!   `testCannotNonEnforcerBatchFreezeAddress` calls
//!   `batchSetAddressFrozen([], [])` as a non-enforcer and expects the
//!   authorisation error. An empty batch is valid here (divergence D-22), so
//!   this test shows only that the role is required; the order is pinned by
//!   `freeze.rs`'s `batch_set_address_frozen_checks_the_role_before_the_batch_shape`,
//!   which uses a mismatched batch.
//!
//! # Where this port deliberately differs
//!
//! - **No `data` / reason parameter**, and no empty-string variant of it.
//!   `EnforcementModule.sol` overloads `setAddressFrozen` with a `bytes data`
//!   parameter with no SEP-41 counterpart, as `burn`'s reason parameter has
//!   none (`issuance.rs`). `testCannotFreezeZeroAddressWithoutReason`
//!   and `testReasonParameterCanBeEmptyString` are platform-skipped for this,
//!   not "not implemented": no overload will ever exist here to carry it.
//!   Recorded as divergence D-21 (`docs/reference-divergence.md`).
//! - **No zero-address checks.** `testCannotFreezeZeroAddress`,
//!   `testCannotFreezeZeroAddressWithoutReason` and
//!   `testCannotBatchFreezeZeroAddress` guard against `address(0)`. Soroban's
//!   `Address` has no zero value — there is no argument of that shape to
//!   construct — so these are platform facts, not missing behaviour.
//! - **Views are not asserted here.** `detectTransferRestriction` and
//!   `messageForTransferRestriction` have no counterpart (D-25); `canSend`,
//!   `canTransfer` and `canTransferFrom` do (`src/preflight.rs`) and are tested
//!   in `tests/preflight.rs`. Every
//!   assertion built on one of those views is dropped from the ported bodies
//!   below; the reference itself already guards each behind `if (!this.generic)`
//!   / `if (!this.erc1404 && !this.generic)`, so dropping them here is inside
//!   the reference suite's own notion of an optional assertion, not a
//!   divergence from it. The **outcome** each view predicts — whether the
//!   transfer itself succeeds or reverts, and with which error — is asserted
//!   directly instead, which is the part CMTAT's own suite treats as
//!   load-bearing regardless of variant.
//! - **`AddressFrozen` carries no `data` field** to assert against — see the
//!   first bullet above. Every event assertion below checks `account`,
//!   `frozen` and `enforcer` only.

#![allow(unused_imports)]

use soroban_sdk::{
    testutils::{Address as _, Events as _, Ledger as _},
    vec, Address, Env, Map, MuxedAddress, Symbol, TryFromVal, Val, Vec as SorobanVec,
};

use cmtat_token::Error;
use cmtat_types::roles;

use crate::common::{last_event, topic_symbol, TestEnv};
use crate::{assert_err, assert_void_err};

/// Mints 50 to `alice`, matching the reference's `beforeEach`.
fn setup() -> TestEnv {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &50, &env.owner);
    env
}

/// All events published by the **last contract invocation**, not just the
/// final one — needed for `batch_set_address_frozen`, which emits one event
/// per account (divergence D-19), where `common::last_event` only exposes the
/// last entry. Adapted from `last_event`'s own XDR decode
/// (`tests/common/mod.rs`); duplicated here rather than added there since this
/// file is the only caller that needs more than the last event.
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

/// Assert one decoded `(topics, data)` pair is an `AddressFrozen` event with
/// the given fields. `["address_frozen", account, frozen]`, data
/// `{ enforcer }` — see `events.rs`.
fn assert_address_frozen(
    env: &Env,
    topics: &SorobanVec<Val>,
    data: &Val,
    account: &Address,
    frozen: bool,
    enforcer: &Address,
) {
    assert_eq!(topic_symbol(env, topics, 0), Symbol::new(env, "address_frozen"));
    assert_eq!(Address::try_from_val(env, &topics.get(1).unwrap()).unwrap(), *account);
    assert_eq!(bool::try_from_val(env, &topics.get(2).unwrap()).unwrap(), frozen);
    let map = Map::<Symbol, Val>::try_from_val(env, data).unwrap();
    assert_eq!(
        Address::try_from_val(env, &map.get(Symbol::new(env, "enforcer")).unwrap()).unwrap(),
        *enforcer
    );
}

// ===========================================================================
// context('Freeze') / ACCESS CONTROL
// ===========================================================================

/// Reference `testFreeze`, shared by every `it` that freezes as `sender`:
/// unfrozen before, `set_address_frozen(account, true, sender)`, the event,
/// frozen after. `canTransfer`/`canSend` assertions dropped — see the module
/// doc comment.
fn assert_freeze(env: &TestEnv, sender: &Address, account: &Address) {
    assert!(!env.token.is_frozen(account));
    env.token.set_address_frozen(account, &true, sender);
    let (topics, data) = last_event(&env.env);
    assert_address_frozen(&env.env, &topics, &data, account, true, sender);
    assert!(env.token.is_frozen(account));
}

/// Reference `testUnfreeze`: freeze, confirm, unfreeze via the same function,
/// the event, confirm again.
fn assert_unfreeze(env: &TestEnv, sender: &Address, account: &Address) {
    env.token.set_address_frozen(account, &true, sender);
    assert!(env.token.is_frozen(account));

    env.token.set_address_frozen(account, &false, sender);
    let (topics, data) = last_event(&env.env);
    assert_address_frozen(&env.env, &topics, &data, account, false, sender);
    assert!(!env.token.is_frozen(account));
}

#[test]
fn test_admin_can_freeze_address() {
    let env = setup();
    assert_freeze(&env, &env.owner, &env.alice);
}

/// Reference `testFreezeBatch` bound as `testAdminCanBatchFreezeAddress`:
/// `[address1, address2]`, both frozen in one call.
#[test]
fn test_admin_can_batch_freeze_address() {
    let env = setup();
    assert!(!env.token.is_frozen(&env.alice));
    assert!(!env.token.is_frozen(&env.bob));

    env.token.batch_set_address_frozen(
        &vec![&env.env, env.alice.clone(), env.bob.clone()],
        &vec![&env.env, true, true],
        &env.owner,
    );

    let events = all_events(&env.env);
    assert_eq!(events.len(), 2);
    let (t0, d0) = events.get(0).unwrap();
    assert_address_frozen(&env.env, &t0, &d0, &env.alice, true, &env.owner);
    let (t1, d1) = events.get(1).unwrap();
    assert_address_frozen(&env.env, &t1, &d1, &env.bob, true, &env.owner);

    assert!(env.token.is_frozen(&env.alice));
    assert!(env.token.is_frozen(&env.bob));
}

/// Reference `testPartialFreezeBatch` bound as `testAdminCanBatchPartialFreezeAddress`:
/// `[address1, address2]` are already frozen (via `assert_freeze_batch`'s
/// setup), then a second call unfreezes both and freezes `address3` — the
/// clearest demonstration in this suite of why the batch takes parallel
/// vectors rather than one shared bool.
#[test]
fn test_admin_can_batch_partial_freeze_address() {
    let env = setup();
    env.token.batch_set_address_frozen(
        &vec![&env.env, env.alice.clone(), env.bob.clone()],
        &vec![&env.env, true, true],
        &env.owner,
    );
    assert!(env.token.is_frozen(&env.alice));
    assert!(env.token.is_frozen(&env.bob));

    env.token.batch_set_address_frozen(
        &vec![&env.env, env.alice.clone(), env.bob.clone(), env.outsider.clone()],
        &vec![&env.env, false, false, true],
        &env.owner,
    );

    let events = all_events(&env.env);
    assert_eq!(events.len(), 3);
    let (t0, d0) = events.get(0).unwrap();
    assert_address_frozen(&env.env, &t0, &d0, &env.alice, false, &env.owner);
    let (t1, d1) = events.get(1).unwrap();
    assert_address_frozen(&env.env, &t1, &d1, &env.bob, false, &env.owner);
    let (t2, d2) = events.get(2).unwrap();
    assert_address_frozen(&env.env, &t2, &d2, &env.outsider, true, &env.owner);

    assert!(!env.token.is_frozen(&env.alice));
    assert!(!env.token.is_frozen(&env.bob));
    assert!(env.token.is_frozen(&env.outsider));
}

#[test]
fn test_enforcer_role_can_freeze_address() {
    let env = TestEnv::builder().with_role_provider().build();
    // With a provider configured, the owner holds no roles — mint the
    // fixture balance as a granted minter, not the owner.
    env.grant_role(&env.owner, roles::MINTER);
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &50, &env.owner);
    env.grant_role(&env.bob, roles::ENFORCER);

    assert_freeze(&env, &env.bob, &env.alice);
}

#[test]
fn test_admin_can_unfreeze_address() {
    let env = setup();
    assert_unfreeze(&env, &env.owner, &env.alice);
}

#[test]
fn test_enforcer_role_can_unfreeze_address() {
    let env = TestEnv::builder().with_role_provider().build();
    // With a provider configured, the owner holds no roles — mint the
    // fixture balance as a granted minter, not the owner.
    env.grant_role(&env.owner, roles::MINTER);
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &50, &env.owner);
    env.grant_role(&env.bob, roles::ENFORCER);

    assert_unfreeze(&env, &env.bob, &env.alice);
}

#[test]
fn test_cannot_non_enforcer_freeze_address() {
    let env = setup();
    assert_err!(env.token.try_set_address_frozen(&env.alice, &true, &env.bob), Error::Unauthorised);
    assert!(!env.token.is_frozen(&env.alice));
}

/// A non-enforcer's empty batch reports [`Error::Unauthorised`] — see the
/// module doc comment for where the role-before-shape order is pinned.
#[test]
fn test_cannot_non_enforcer_batch_freeze_address() {
    let env = setup();
    assert_err!(
        env.token.try_batch_set_address_frozen(&vec![&env.env], &vec![&env.env], &env.bob),
        Error::Unauthorised
    );
}

#[test]
fn test_cannot_non_enforcer_unfreeze_address() {
    let env = setup();
    env.token.set_address_frozen(&env.alice, &true, &env.owner);

    assert_err!(
        env.token.try_set_address_frozen(&env.alice, &false, &env.bob),
        Error::Unauthorised
    );
    assert!(env.token.is_frozen(&env.alice));
}

// ===========================================================================
// context('Freeze') / ACCESS CONTROL — zero address, platform-skipped
// ===========================================================================
//
// `EnforcementModuleInternal._addAddressToTheList` rejects `address(0)`.
// Soroban's `Address` has no zero value — there is nothing of that shape to
// construct — so none of the three below can be expressed here at all.

#[test]
#[ignore = "platform: Soroban's Address has no zero value to construct"]
fn test_cannot_freeze_zero_address() {
    todo!()
}

/// Also needs the `data` overload, which does not exist here either (see the
/// module doc comment) — two independent reasons this test cannot exist, not
/// one.
#[test]
#[ignore = "platform: Soroban's Address has no zero value; also no data/reason overload"]
fn test_cannot_freeze_zero_address_without_reason() {
    todo!()
}

#[test]
#[ignore = "platform: Soroban's Address has no zero value to construct"]
fn test_cannot_batch_freeze_zero_address() {
    todo!()
}

// ===========================================================================
// context('Freeze') / COMPLIANCE CHECK
// ===========================================================================

/// `canTransfer`/`detectTransferRestriction` assertions dropped (module doc
/// comment); the transfer's own outcome is asserted directly.
#[test]
fn test_cannot_transfer_when_from_is_frozen_with_transfer() {
    let env = setup();
    env.token.set_address_frozen(&env.alice, &true, &env.owner);

    let to: MuxedAddress = env.bob.clone().into();
    assert_void_err!(env.token.try_transfer(&env.alice, &to, &10), Error::AddressFrozen);
}

/// Reference name kept verbatim (`ToIsis`), so the two
/// suites diff cleanly (the base module port's `BatchMTransfer` precedent).
#[test]
fn test_cannot_transfer_token_when_to_isis_frozen_with_transfer_from() {
    let env = setup();
    let expiry = env.env.ledger().sequence() + 100;
    env.token.approve(&env.outsider, &env.alice, &10, &expiry);
    env.token.set_address_frozen(&env.bob, &true, &env.owner);

    assert_void_err!(
        env.token.try_transfer_from(&env.alice, &env.outsider, &env.bob, &10),
        Error::AddressFrozen
    );
}

/// NM-3 (Nethermind AuditAgent v3.3.0-rc2): revoking an allowance must remain
/// possible when the **spender** is frozen. `validate_approve`'s zero-amount
/// early return provides this.
#[test]
fn test_can_revoke_allowance_when_spender_is_frozen() {
    let env = setup();
    let expiry = env.env.ledger().sequence() + 100;
    env.token.approve(&env.alice, &env.outsider, &20, &expiry);
    env.token.set_address_frozen(&env.outsider, &true, &env.owner);

    env.token.approve(&env.alice, &env.outsider, &0, &0);
    assert_eq!(env.token.allowance(&env.alice, &env.outsider), 0);
}

/// NM-3's other half: revoking must also remain possible when the **owner**
/// of the allowance (not the spender) is frozen.
#[test]
fn test_can_revoke_allowance_when_owner_is_frozen() {
    let env = setup();
    let expiry = env.env.ledger().sequence() + 100;
    env.token.approve(&env.alice, &env.outsider, &20, &expiry);
    env.token.set_address_frozen(&env.alice, &true, &env.owner);

    env.token.approve(&env.alice, &env.outsider, &0, &0);
    assert_eq!(env.token.allowance(&env.alice, &env.outsider), 0);
}

/// NM-3's carve-out must not open **non-zero** grants to a frozen spender.
#[test]
fn test_cannot_grant_allowance_when_spender_is_frozen() {
    let env = setup();
    env.token.set_address_frozen(&env.outsider, &true, &env.owner);

    assert_void_err!(
        env.token.try_approve(&env.alice, &env.outsider, &20, &100),
        Error::AddressFrozen
    );
}

/// `canTransferFrom`/`detectTransferRestrictionFrom` assertions dropped
/// (module doc comment); the delegated transfer's own outcome is asserted
/// directly. `alice` plays the spender here, `outsider` the owner of the
/// allowance — the mirror of
/// `test_cannot_transfer_token_when_to_isis_frozen_with_transfer_from`, which
/// freezes the recipient instead of the spender.
#[test]
fn test_cannot_transfer_token_when_spender_is_frozen_with_transfer_from() {
    let env = setup();
    let expiry = env.env.ledger().sequence() + 100;
    env.token.approve(&env.outsider, &env.alice, &10, &expiry);
    env.token.set_address_frozen(&env.alice, &true, &env.owner);

    assert_void_err!(
        env.token.try_transfer_from(&env.alice, &env.outsider, &env.bob, &10),
        Error::AddressFrozen
    );
}

// ===========================================================================
// context('Freeze') / INPUT PARAMETERS
// ===========================================================================

/// No `data` parameter exists at all here (module doc comment), so there is
/// no empty-string variant of it to test — platform-skipped, not
/// "not implemented": no overload will ever exist to carry one.
#[test]
#[ignore = "platform: no data/reason parameter exists on this contract"]
fn test_reason_parameter_can_be_empty_string() {
    todo!()
}

#[test]
fn test_cannot_batch_frozen_if_length_mismatch_too_many_addresses() {
    let env = setup();
    let accounts = vec![&env.env, env.alice.clone(), env.bob.clone(), env.outsider.clone()];
    let freeze = vec![&env.env, false, false];
    assert_err!(
        env.token.try_batch_set_address_frozen(&accounts, &freeze, &env.owner),
        Error::InvalidBatch
    );
}

#[test]
fn test_cannot_batch_frozen_if_accounts_is_empty() {
    let env = setup();
    let accounts: SorobanVec<Address> = vec![&env.env];
    let freeze = vec![&env.env, false, false];
    assert_err!(
        env.token.try_batch_set_address_frozen(&accounts, &freeze, &env.owner),
        Error::InvalidBatch
    );
}
