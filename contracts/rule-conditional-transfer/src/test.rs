//! Unit tests, plus an adapted `CMTA/Rules` `RuleConditionalTransferLight[MultiToken]` suite.
//!
//! Harness mirrors `rule-engine/src/test.rs` and `rule-whitelist/src/test.rs`.

#![cfg(test)]

use soroban_sdk::{
    contract, contractimpl,
    testutils::{Address as _, MockAuth, MockAuthInvoke},
    Address, Env, IntoVal,
};

use cmtat_types::{roles, AccountSnapshot, TransferKind};

use crate::errors::Error;
use crate::storage::RequestStatus;
use crate::{RuleConditionalTransferContract, RuleConditionalTransferContractClient};

// ---------------------------------------------------------------------------
// Role provider mock, matching the sibling rule crates
// ---------------------------------------------------------------------------

#[contract]
struct MockRoleProvider;

#[contractimpl]
impl MockRoleProvider {
    pub fn set_role(e: Env, account: Address, role_id: u64, granted: bool) {
        e.storage().persistent().set(&(account, role_id), &granted);
    }
    pub fn has_role(e: Env, account: Address, role_id: u64) -> bool {
        e.storage().persistent().get(&(account, role_id)).unwrap_or(false)
    }
}

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

struct World {
    env: Env,
    rule: Address,
    owner: Address,
    provider: Option<Address>,
}

fn deploy(with_provider: bool) -> World {
    let env = Env::default();
    env.mock_all_auths();
    let owner = Address::generate(&env);
    let provider = if with_provider { Some(env.register(MockRoleProvider, ())) } else { None };
    let rule = env.register(RuleConditionalTransferContract, (owner.clone(), provider.clone()));
    World { env, rule, owner, provider }
}

fn grant(w: &World, account: &Address, role_id: u64) {
    let provider = w.provider.as_ref().expect("built without a role provider");
    w.env.as_contract(provider, || {
        MockRoleProvider::set_role(w.env.clone(), account.clone(), role_id, true);
    });
}

fn snapshot(address: &Address, balance: i128, frozen: i128) -> AccountSnapshot {
    AccountSnapshot { address: address.clone(), balance, frozen }
}

/// Assert that a `try_*` call on a `()`-returning entry point (the notify
/// hooks: `transferred`/`created`/`destroyed`) failed for want of the
/// executor's authorisation, not for a contract-level reason such as
/// [`Error::ExecutorNotSet`].
///
/// Mirrors `rule-engine/src/test.rs`'s `assert_void_auth_required!` (and
/// `rule-whitelist`'s own copy) exactly, and exists for the same reason
/// stated there: since these hooks return no `Result`, *every* failure — an
/// auth failure and a `panic_with_error!` — surfaces as
/// `Err(Ok(soroban_sdk::Error))`, so the distinguishing signal is the wrapped
/// error's type, not the outer shape.
macro_rules! assert_void_auth_required {
    ($result:expr) => {
        match $result {
            Err(Ok(e)) => assert!(
                !e.is_type(soroban_sdk::xdr::ScErrorType::Contract),
                "expected an authorisation failure, but got contract error {:?} — that proves \
                 the executor lookup ran, not that `require_auth` was called at all",
                e
            ),
            other => panic!("expected an authorisation failure; got {:?}", other),
        }
    };
}

// ===========================================================================
// Construction
// ===========================================================================

#[test]
fn constructor_sets_owner() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    // Nothing approved yet — the count for any tuple is zero.
    assert_eq!(client.approval_count(&token, &alice, &bob, &10), 0);
    assert!(!client.can_transfer(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    ));
}

// ===========================================================================
// Reference parity — `approve_transfer` / `cancel_transfer_approval` /
// `approval_count`, no request involved
// ===========================================================================

#[test]
fn approve_transfer_works_with_owner_only_authority() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    client.approve_transfer(&w.owner, &token, &alice, &bob, &10);
    assert_eq!(client.approval_count(&token, &alice, &bob, &10), 1);
}

#[test]
fn approve_transfer_works_with_a_role_provider() {
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let admin = Address::generate(&w.env);
    grant(&w, &admin, roles::CONDITIONAL_TRANSFER_OPERATOR);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    client.approve_transfer(&admin, &token, &alice, &bob, &10);
    assert_eq!(client.approval_count(&token, &alice, &bob, &10), 1);
}

#[test]
fn approve_transfer_rejects_an_outsider() {
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let outsider = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    assert_eq!(
        client.try_approve_transfer(&outsider, &token, &alice, &bob, &10),
        Err(Ok(Error::Unauthorised))
    );
}

/// A holder of a *different* real role proves "wrong role -> denied", which
/// an outsider holding nothing cannot.
#[test]
fn approve_transfer_rejects_a_caller_holding_an_unrelated_role() {
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::RULES_MANAGER);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    assert_eq!(
        client.try_approve_transfer(&caller, &token, &alice, &bob, &10),
        Err(Ok(Error::Unauthorised))
    );
}

#[test]
fn approve_transfer_succeeds_for_the_admin_role() {
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let admin = Address::generate(&w.env);
    grant(&w, &admin, roles::ADMIN);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    client.approve_transfer(&admin, &token, &alice, &bob, &10);
    assert_eq!(client.approval_count(&token, &alice, &bob, &10), 1);
}

#[test]
fn approve_transfer_requires_the_callers_authorisation() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    w.env.set_auths(&[]);

    let result = client.try_approve_transfer(&w.owner, &token, &alice, &bob, &10);
    assert!(matches!(result, Err(Err(_))), "expected an authorisation failure; got {:?}", result);
}

/// Two calls each add one approval — the count is fungible, not a flag.
#[test]
fn approve_transfer_is_additive() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    client.approve_transfer(&w.owner, &token, &alice, &bob, &10);
    client.approve_transfer(&w.owner, &token, &alice, &bob, &10);
    assert_eq!(client.approval_count(&token, &alice, &bob, &10), 2);
}

#[test]
fn cancel_transfer_approval_decrements_the_count() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    client.approve_transfer(&w.owner, &token, &alice, &bob, &10);
    client.approve_transfer(&w.owner, &token, &alice, &bob, &10);

    client.cancel_transfer_approval(&w.owner, &token, &alice, &bob, &10);
    assert_eq!(client.approval_count(&token, &alice, &bob, &10), 1);
}

#[test]
fn cancel_transfer_approval_rejects_a_zero_count() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    assert_eq!(
        client.try_cancel_transfer_approval(&w.owner, &token, &alice, &bob, &10),
        Err(Ok(Error::ApprovalNotFound))
    );
}

#[test]
fn cancel_transfer_approval_rejects_an_outsider() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let outsider = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    client.approve_transfer(&w.owner, &token, &alice, &bob, &10);

    assert_eq!(
        client.try_cancel_transfer_approval(&outsider, &token, &alice, &bob, &10),
        Err(Ok(Error::Unauthorised))
    );
}

// ===========================================================================
// Item 21 — the holder's request. No reference counterpart (module doc
// comment).
// ===========================================================================

#[test]
fn request_transfer_requires_the_holders_authorisation() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    w.env.set_auths(&[]);

    let result = client.try_request_transfer(&token, &alice, &bob, &10);
    assert!(matches!(result, Err(Err(_))), "expected an authorisation failure; got {:?}", result);
}

/// **Which** address must authorise — the holder, not the recipient.
///
/// Item 21 is "send a request for validation of a particular transfer **to the
/// issuer**": the holder asks, the issuer decides. Inverting that inverts the
/// whole flow, and nothing else in the suite can catch it: every conformance
/// test runs under `mock_all_auths`, where each
/// `require_auth` succeeds whoever it names, and
/// `request_transfer_requires_the_holders_authorisation` above uses an empty
/// auth set, which fails identically no matter which address was asked.
///
/// This pins the direction: authorise only the *recipient* and the call must
/// still fail; authorise only the *holder* and it must succeed.
#[test]
fn request_transfer_requires_the_holder_specifically_not_the_recipient() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env); // holder
    let bob = Address::generate(&w.env); // recipient

    // Only the recipient authorises: must fail, because `to` is not who item
    // 21 asks.
    let refused = client
        .mock_auths(&[MockAuth {
            address: &bob,
            invoke: &MockAuthInvoke {
                contract: &w.rule,
                fn_name: "request_transfer",
                args: (token.clone(), alice.clone(), bob.clone(), 10i128).into_val(&w.env),
                sub_invokes: &[],
            },
        }])
        .try_request_transfer(&token, &alice, &bob, &10);
    assert!(
        matches!(refused, Err(Err(_))),
        "authorising only the recipient must not permit the request; got {:?}",
        refused
    );

    // Only the holder authorises: must succeed.
    client
        .mock_auths(&[MockAuth {
            address: &alice,
            invoke: &MockAuthInvoke {
                contract: &w.rule,
                fn_name: "request_transfer",
                args: (token.clone(), alice.clone(), bob.clone(), 10i128).into_val(&w.env),
                sub_invokes: &[],
            },
        }])
        .request_transfer(&token, &alice, &bob, &10);
}

#[test]
fn request_transfer_needs_no_role() {
    // Item 21's requester is the holder, not the issuer — an ordinary holder
    // with no role at all must be able to call this.
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    let id = client.request_transfer(&token, &alice, &bob, &10);
    let request = client.request(&id).expect("request must exist");
    assert_eq!(request.status, RequestStatus::Pending);
    assert_eq!(request.token, token);
    assert_eq!(request.from, alice);
    assert_eq!(request.to, bob);
    assert_eq!(request.amount, 10);
}

#[test]
fn request_transfer_rejects_a_non_positive_amount() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    assert_eq!(
        client.try_request_transfer(&token, &alice, &bob, &0),
        Err(Ok(Error::InvalidAmount))
    );
    assert_eq!(
        client.try_request_transfer(&token, &alice, &bob, &-1),
        Err(Ok(Error::InvalidAmount))
    );
}

/// Two identical requests get two distinct ids and may both be outstanding.
#[test]
fn identical_requests_get_distinct_ids() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    let id1 = client.request_transfer(&token, &alice, &bob, &10);
    let id2 = client.request_transfer(&token, &alice, &bob, &10);
    assert_ne!(id1, id2);
    assert!(client.request(&id1).is_some());
    assert!(client.request(&id2).is_some());
}

/// A pending request alone must not permit the transfer.
#[test]
fn a_pending_request_does_not_permit_the_transfer() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    client.request_transfer(&token, &alice, &bob, &10);

    assert_eq!(client.approval_count(&token, &alice, &bob, &10), 0);
    assert!(!client.can_transfer(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    ));
}

// ===========================================================================
// Item 22 — the issuer's decision on a request — both authorisation paths
// ===========================================================================

#[test]
fn approve_request_works_with_owner_only_authority() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let id = client.request_transfer(&token, &alice, &bob, &10);

    client.approve_request(&w.owner, &id);
    assert_eq!(client.request(&id).unwrap().status, RequestStatus::Approved);
    assert_eq!(client.approval_count(&token, &alice, &bob, &10), 1);
}

#[test]
fn approve_request_works_with_a_role_provider() {
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let admin = Address::generate(&w.env);
    grant(&w, &admin, roles::CONDITIONAL_TRANSFER_OPERATOR);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let id = client.request_transfer(&token, &alice, &bob, &10);

    client.approve_request(&admin, &id);
    assert_eq!(client.request(&id).unwrap().status, RequestStatus::Approved);
}

/// An outsider who holds no role at all proves only "no role -> denied".
#[test]
fn approve_request_rejects_an_outsider() {
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let outsider = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let id = client.request_transfer(&token, &alice, &bob, &10);

    assert_eq!(client.try_approve_request(&outsider, &id), Err(Ok(Error::Unauthorised)));
}

/// A holder of a *different* real role proves "wrong role -> denied".
#[test]
fn approve_request_rejects_a_caller_holding_an_unrelated_role() {
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::RULES_MANAGER); // a real role, just the wrong one
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let id = client.request_transfer(&token, &alice, &bob, &10);

    assert_eq!(client.try_approve_request(&caller, &id), Err(Ok(Error::Unauthorised)));
}

/// The admin role satisfies every check, including this one.
#[test]
fn approve_request_succeeds_for_the_admin_role() {
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let admin = Address::generate(&w.env);
    grant(&w, &admin, roles::ADMIN);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let id = client.request_transfer(&token, &alice, &bob, &10);

    client.approve_request(&admin, &id);
    assert_eq!(client.request(&id).unwrap().status, RequestStatus::Approved);
}

#[test]
fn approve_request_requires_the_callers_authorisation() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let id = client.request_transfer(&token, &alice, &bob, &10);
    w.env.set_auths(&[]);

    let result = client.try_approve_request(&w.owner, &id);
    assert!(matches!(result, Err(Err(_))), "expected an authorisation failure; got {:?}", result);
}

#[test]
fn approve_request_rejects_an_unknown_id() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let bogus = soroban_sdk::BytesN::from_array(&w.env, &[0u8; 32]);

    assert_eq!(client.try_approve_request(&w.owner, &bogus), Err(Ok(Error::RequestNotFound)));
}

#[test]
fn approve_request_rejects_an_already_decided_request() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let id = client.request_transfer(&token, &alice, &bob, &10);
    client.approve_request(&w.owner, &id);

    assert_eq!(client.try_approve_request(&w.owner, &id), Err(Ok(Error::RequestNotPending)));
}

#[test]
fn reject_request_rejects_a_caller_holding_an_unrelated_role() {
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::RULES_MANAGER);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let id = client.request_transfer(&token, &alice, &bob, &10);

    assert_eq!(client.try_reject_request(&caller, &id), Err(Ok(Error::Unauthorised)));
}

/// The design's key safety property:
/// rejecting a request must never revoke an approval granted by a separate
/// route (a direct `approve_transfer`, or another request for the same
/// tuple) — `reject_request` only marks the record, it never decrements.
#[test]
fn reject_request_does_not_touch_an_approval_from_a_different_route() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    client.approve_transfer(&w.owner, &token, &alice, &bob, &10);
    let id = client.request_transfer(&token, &alice, &bob, &10);

    client.reject_request(&w.owner, &id);

    assert_eq!(
        client.approval_count(&token, &alice, &bob, &10),
        1,
        "the direct approve_transfer must survive an unrelated request's rejection"
    );
}

/// The other direction of the same property: rejecting one of two identical
/// requests must not touch the approval an earlier, separately approved
/// identical request already granted.
#[test]
fn reject_request_does_not_touch_a_different_requests_approval() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let approved_id = client.request_transfer(&token, &alice, &bob, &10);
    let rejected_id = client.request_transfer(&token, &alice, &bob, &10);
    client.approve_request(&w.owner, &approved_id);

    client.reject_request(&w.owner, &rejected_id);

    assert_eq!(client.approval_count(&token, &alice, &bob, &10), 1);
    assert!(client.can_transfer(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    ));
}

// ===========================================================================
// Fungibility: `approve_request` and `approve_transfer` feed the same count
// ===========================================================================

#[test]
fn approve_request_and_approve_transfer_are_fungible() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    client.approve_transfer(&w.owner, &token, &alice, &bob, &10);
    let id = client.request_transfer(&token, &alice, &bob, &10);
    client.approve_request(&w.owner, &id);

    assert_eq!(client.approval_count(&token, &alice, &bob, &10), 2);
}

// ===========================================================================
// The `Rule` gate — approve/reject/mismatch behaviour
// ===========================================================================

#[test]
fn an_approved_request_permits_the_transfer() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let id = client.request_transfer(&token, &alice, &bob, &10);
    client.approve_request(&w.owner, &id);

    assert!(client.can_transfer(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    ));
}

#[test]
fn a_rejected_request_blocks_the_transfer() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let id = client.request_transfer(&token, &alice, &bob, &10);
    client.reject_request(&w.owner, &id);

    assert_eq!(client.request(&id).unwrap().status, RequestStatus::Rejected);
    assert!(!client.can_transfer(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    ));
}

/// An approval for one transfer must not authorise a different one — a
/// different recipient, a different amount, or a different token all count.
#[test]
fn an_approval_does_not_permit_a_different_transfer() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let other_token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let carol = Address::generate(&w.env);
    let id = client.request_transfer(&token, &alice, &bob, &10);
    client.approve_request(&w.owner, &id);

    // Different recipient.
    assert!(!client.can_transfer(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&carol, 0, 0),
        &10,
        &TransferKind::Standard,
    ));
    // Different amount.
    assert!(!client.can_transfer(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &11,
        &TransferKind::Standard,
    ));
    // Different token — the multi-token property this crate exists to guarantee.
    assert!(!client.can_transfer(
        &other_token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    ));
    // The transfer it WAS approved for is still fine.
    assert!(client.can_transfer(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    ));
}

// ===========================================================================
// Mint and burn are exempt
// ===========================================================================

#[test]
fn can_create_and_can_destroy_are_always_true() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);

    assert!(client.can_create(&token, &snapshot(&alice, 0, 0), &10, &TransferKind::Standard));
    assert!(client.can_destroy(&token, &snapshot(&alice, 100, 0), &10, &TransferKind::Standard));
}

// ===========================================================================
// `transferred` consumes an approval, never rejects, and is a no-op for
// amount == 0
// ===========================================================================

#[test]
fn transferred_consumes_the_matching_approval() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let executor = Address::generate(&w.env);
    client.bind_executor(&w.owner, &executor);
    let id = client.request_transfer(&token, &alice, &bob, &10);
    client.approve_request(&w.owner, &id);

    client.transferred(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    );

    // The count is consumed; the request record itself still says `Approved`
    // — it is a historical fact, not a live "still outstanding" flag (module
    // doc comment / `storage.rs`).
    assert_eq!(client.request(&id).unwrap().status, RequestStatus::Approved);
    assert_eq!(client.approval_count(&token, &alice, &bob, &10), 0);
    assert!(!client.can_transfer(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    ));
}

/// Two identical approvals: `transferred` consumes exactly one, leaving one
/// outstanding.
#[test]
fn transferred_consumes_only_one_of_two_identical_approvals() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let executor = Address::generate(&w.env);
    client.bind_executor(&w.owner, &executor);
    client.approve_transfer(&w.owner, &token, &alice, &bob, &10);
    client.approve_transfer(&w.owner, &token, &alice, &bob, &10);

    client.transferred(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    );

    assert_eq!(client.approval_count(&token, &alice, &bob, &10), 1);
    assert!(client.can_transfer(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    ));
}

/// The load-bearing property of forced operations: a forced transfer bypasses
/// the gate, but `transferred` must still be reachable and non-reverting even
/// with nothing approved.
#[test]
fn transferred_never_rejects_even_with_no_approval() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let executor = Address::generate(&w.env);
    client.bind_executor(&w.owner, &executor);

    client.transferred(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Forced,
    );
}

/// `amount == 0` must not touch the approval-count accounting — the
/// permissionless-zero-value case (module doc comment).
#[test]
fn transferred_is_a_no_op_for_amount_zero() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let executor = Address::generate(&w.env);
    client.bind_executor(&w.owner, &executor);
    // ⚠ This test proves **key isolation**, not the `amount == 0` guard:
    // approvals are keyed by exact amount, so a zero-amount lookup finds
    // nothing whether or not the guard exists. Kept, because key isolation is
    // worth asserting — but `transferred_does_not_consume_a_zero_amount_approval`
    // below is the one that actually binds the guard.
    client.approve_transfer(&w.owner, &token, &alice, &bob, &10);

    client.transferred(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &0,
        &TransferKind::Standard,
    );

    assert_eq!(
        client.approval_count(&token, &alice, &bob, &10),
        1,
        "unrelated approval must survive"
    );
}

/// Pins `cancel_transfer_approval` to `CONDITIONAL_TRANSFER_OPERATOR`.
///
/// The other negative tests grant *no* role, or an unrelated one, so they
/// cannot tell this gate from `COMPLIANCE_MANAGER` — the role the
/// executor-binding functions use. Pinning a gate
/// needs the right role to succeed, a different role to fail, and the failing
/// role not to be `ADMIN`.
#[test]
fn cancel_transfer_approval_succeeds_for_the_operator_role() {
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let operator = Address::generate(&w.env);
    grant(&w, &operator, roles::CONDITIONAL_TRANSFER_OPERATOR);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    client.approve_transfer(&operator, &token, &alice, &bob, &10);

    client.cancel_transfer_approval(&operator, &token, &alice, &bob, &10);
    assert_eq!(client.approval_count(&token, &alice, &bob, &10), 0);
}

/// A `COMPLIANCE_MANAGER` — whose intended power is binding the executor, not
/// touching approvals — must not be able to cancel one.
#[test]
fn cancel_transfer_approval_rejects_the_compliance_manager_role() {
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let binder = Address::generate(&w.env);
    grant(&w, &binder, roles::COMPLIANCE_MANAGER);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    assert_eq!(
        client.try_cancel_transfer_approval(&binder, &token, &alice, &bob, &10),
        Err(Ok(Error::Unauthorised))
    );
}

/// Same pinning for `reject_request`.
#[test]
fn reject_request_succeeds_for_the_operator_role() {
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let operator = Address::generate(&w.env);
    grant(&w, &operator, roles::CONDITIONAL_TRANSFER_OPERATOR);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let id = client.request_transfer(&token, &alice, &bob, &10);

    client.reject_request(&operator, &id);
    assert_eq!(client.request(&id).unwrap().status, RequestStatus::Rejected);
}

#[test]
fn reject_request_rejects_the_compliance_manager_role() {
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let binder = Address::generate(&w.env);
    grant(&w, &binder, roles::COMPLIANCE_MANAGER);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let id = client.request_transfer(&token, &alice, &bob, &10);

    assert_eq!(client.try_reject_request(&binder, &id), Err(Ok(Error::Unauthorised)));
}

/// **`unbind_executor` is `ADMIN`'s, not `COMPLIANCE_MANAGER`'s.**
///
/// `bind_executor` refuses while an executor is held, so unbind is the only
/// route to a rebind, and a rebind is total control of this rule's notify
/// hooks: bind an address you control, call the hooks directly, sign for
/// yourself — on `rule-conditional-transfer`, that drives a holder's approval
/// count from 1 to 0.
///
/// The guard for that boundary: the lower role must be refused, and `ADMIN`
/// must succeed.
#[test]
fn unbind_executor_requires_admin_not_the_compliance_manager_role() {
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let binder = Address::generate(&w.env);
    grant(&w, &binder, roles::COMPLIANCE_MANAGER);
    let executor = Address::generate(&w.env);
    client.bind_executor(&binder, &executor);

    // The role that may wire a rule up may not take the wiring away.
    assert_eq!(client.try_unbind_executor(&binder), Err(Ok(Error::Unauthorised)));
    assert_eq!(client.executor(), Some(executor));

    let admin = Address::generate(&w.env);
    grant(&w, &admin, roles::ADMIN);
    client.unbind_executor(&admin);
    assert_eq!(client.executor(), None);
}

#[test]
fn unbind_executor_rejects_the_operator_role() {
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let binder = Address::generate(&w.env);
    let operator = Address::generate(&w.env);
    grant(&w, &binder, roles::COMPLIANCE_MANAGER);
    grant(&w, &operator, roles::CONDITIONAL_TRANSFER_OPERATOR);
    let executor = Address::generate(&w.env);
    client.bind_executor(&binder, &executor);

    assert_eq!(client.try_unbind_executor(&operator), Err(Ok(Error::Unauthorised)));
}

/// `reset_approval` discards the whole count in one call, where
/// `cancel_transfer_approval` removes exactly one.
#[test]
fn reset_approval_discards_every_outstanding_approval() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    for _ in 0..3 {
        client.approve_transfer(&w.owner, &token, &alice, &bob, &10);
    }
    assert_eq!(client.approval_count(&token, &alice, &bob, &10), 3);

    assert_eq!(client.reset_approval(&w.owner, &token, &alice, &bob, &10), 3);
    assert_eq!(client.approval_count(&token, &alice, &bob, &10), 0);
}

/// The case the reference built it for that also applies to us: an approval
/// under a tuple no transfer can ever match. `amount == 0` is unconsumable
/// because `transferred` no-ops there, so without this it would be permanent.
#[test]
fn reset_approval_clears_an_unconsumable_zero_amount_approval() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    client.approve_transfer(&w.owner, &token, &alice, &bob, &0);

    assert_eq!(client.reset_approval(&w.owner, &token, &alice, &bob, &0), 1);
    assert_eq!(client.approval_count(&token, &alice, &bob, &0), 0);
}

/// Nothing to clear is an error, matching the reference's single-item
/// convention rather than silently succeeding.
#[test]
fn reset_approval_rejects_a_tuple_with_no_approvals() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    assert_eq!(
        client.try_reset_approval(&w.owner, &token, &alice, &bob, &10),
        Err(Ok(Error::ApprovalNotFound))
    );
}

#[test]
fn reset_approval_rejects_a_caller_holding_an_unrelated_role() {
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::COMPLIANCE_MANAGER);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    assert_eq!(
        client.try_reset_approval(&caller, &token, &alice, &bob, &10),
        Err(Ok(Error::Unauthorised))
    );
}

#[test]
fn reset_approval_succeeds_for_the_operator_role() {
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let operator = Address::generate(&w.env);
    grant(&w, &operator, roles::CONDITIONAL_TRANSFER_OPERATOR);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    client.approve_transfer(&operator, &token, &alice, &bob, &10);

    assert_eq!(client.reset_approval(&operator, &token, &alice, &bob, &10), 1);
}

/// A negative approval would be unconsumable forever — the token rejects a
/// negative transfer before the rule is reached. The reference cannot express
/// one at all (`uint256`), so rejecting it is parity of behaviour.
#[test]
fn a_negative_amount_approval_is_rejected() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    assert_eq!(
        client.try_approve_transfer(&w.owner, &token, &alice, &bob, &-5),
        Err(Ok(Error::InvalidAmount))
    );
    assert_eq!(
        client.try_reset_approval(&w.owner, &token, &alice, &bob, &-5),
        Err(Ok(Error::InvalidAmount))
    );
}

/// Binds the `amount == 0` guard in `transferred`.
///
/// A zero-amount approval is reachable: `approve_transfer` — unlike
/// `request_transfer`, which rejects `amount <= 0` — performs no amount
/// validation, so an operator can create one. Without the guard, a zero-value
/// transfer would then consume it. Zero-value operations are permissionless at
/// the token (`transfer(victim, anyone, 0)` needs no approval), which is
/// precisely why a stateful rule must not let one move its state.
#[test]
fn transferred_does_not_consume_a_zero_amount_approval() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let executor = Address::generate(&w.env);
    client.bind_executor(&w.owner, &executor);

    // Reachable: no amount validation on this path.
    client.approve_transfer(&w.owner, &token, &alice, &bob, &0);
    assert_eq!(client.approval_count(&token, &alice, &bob, &0), 1);

    client.transferred(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &0,
        &TransferKind::Standard,
    );

    assert_eq!(
        client.approval_count(&token, &alice, &bob, &0),
        1,
        "a zero-value operation must not consume rule state"
    );
}

// ===========================================================================
// Notify hooks never reject
// ===========================================================================

#[test]
fn notify_hooks_never_reject_even_with_nothing_approved() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let executor = Address::generate(&w.env);
    client.bind_executor(&w.owner, &executor);

    client.transferred(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    );
    client.created(&token, &snapshot(&alice, 0, 0), &10, &TransferKind::Standard);
    client.destroyed(&token, &snapshot(&alice, 100, 0), &10, &TransferKind::Standard);
}

// ===========================================================================
// Executor binding — authenticates the notify hooks
// ===========================================================================
//
// Without this binding, `transferred` would be a public, unauthenticated
// entry point, and an approval is a count `transferred` decrements. The
// exploit: an issuer approves `alice -> bob, 100` (approval count
// 1, publicly readable via `approval_count`); any address then calls
// `transferred(token, alice_snapshot, bob_snapshot, 100, Standard)` directly,
// bypassing the rule engine and the token entirely. The count decrements to
// 0 and Alice's approved transfer is refused — anonymous, free, and
// repeatable. `an_unauthorised_direct_call_to_transferred_does_not_consume_an_approval`
// below reproduces exactly this and proves it is closed.

#[test]
fn bind_executor_rejects_a_second_binding() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let executor_a = Address::generate(&w.env);
    let executor_b = Address::generate(&w.env);
    client.bind_executor(&w.owner, &executor_a);

    assert_eq!(
        client.try_bind_executor(&w.owner, &executor_b),
        Err(Ok(Error::ExecutorAlreadyBound))
    );
    assert_eq!(client.executor(), Some(executor_a));
}

#[test]
fn unbind_executor_then_allows_rebinding() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let executor_a = Address::generate(&w.env);
    let executor_b = Address::generate(&w.env);
    client.bind_executor(&w.owner, &executor_a);

    client.unbind_executor(&w.owner);
    assert_eq!(client.executor(), None);

    client.bind_executor(&w.owner, &executor_b);
    assert_eq!(client.executor(), Some(executor_b));
}

#[test]
fn unbind_executor_rejects_when_none_is_bound() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);

    assert_eq!(client.try_unbind_executor(&w.owner), Err(Ok(Error::ExecutorNotSet)));
}

#[test]
fn bind_executor_works_with_a_role_provider() {
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let admin = Address::generate(&w.env);
    grant(&w, &admin, roles::COMPLIANCE_MANAGER);
    let executor = Address::generate(&w.env);

    client.bind_executor(&admin, &executor);
    assert_eq!(client.executor(), Some(executor));
}

/// An outsider who holds no role at all proves only "no role -> denied".
#[test]
fn bind_executor_rejects_an_outsider() {
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let outsider = Address::generate(&w.env);
    let executor = Address::generate(&w.env);

    assert_eq!(client.try_bind_executor(&outsider, &executor), Err(Ok(Error::Unauthorised)));
}

/// A holder of a *different* real role proves "wrong role -> denied", which
/// the outsider test above cannot.
#[test]
fn bind_executor_rejects_a_caller_holding_an_unrelated_role() {
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::RULES_MANAGER); // a real role, just the wrong one
    let executor = Address::generate(&w.env);

    assert_eq!(client.try_bind_executor(&caller, &executor), Err(Ok(Error::Unauthorised)));
}

/// The admin role satisfies every check, including this one — an admin-held
/// test alone would prove nothing about `COMPLIANCE_MANAGER` specifically.
#[test]
fn bind_executor_succeeds_for_the_admin_role() {
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let admin = Address::generate(&w.env);
    grant(&w, &admin, roles::ADMIN);
    let executor = Address::generate(&w.env);

    client.bind_executor(&admin, &executor);
    assert_eq!(client.executor(), Some(executor));
}

#[test]
fn unbind_executor_rejects_a_caller_holding_an_unrelated_role() {
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let admin = Address::generate(&w.env);
    grant(&w, &admin, roles::COMPLIANCE_MANAGER);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::RULES_MANAGER); // a real role, just the wrong one
    let executor = Address::generate(&w.env);
    client.bind_executor(&admin, &executor);

    assert_eq!(client.try_unbind_executor(&caller), Err(Ok(Error::Unauthorised)));
}

#[test]
fn bind_executor_requires_the_callers_authorisation() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let executor = Address::generate(&w.env);
    w.env.set_auths(&[]);

    let result = client.try_bind_executor(&w.owner, &executor);
    assert!(matches!(result, Err(Err(_))), "expected an authorisation failure; got {:?}", result);
}

// ---------------------------------------------------------------------------
// Each notify hook: rejects a non-executor caller, succeeds for the bound
// executor, fails with `ExecutorNotSet` when none is bound.
// ---------------------------------------------------------------------------

#[test]
fn transferred_rejects_a_caller_that_is_not_the_bound_executor() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let executor = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    client.bind_executor(&w.owner, &executor);
    w.env.set_auths(&[]);

    let result = client.try_transferred(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    );
    assert_void_auth_required!(result);
}

#[test]
fn created_rejects_a_caller_that_is_not_the_bound_executor() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let executor = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    client.bind_executor(&w.owner, &executor);
    w.env.set_auths(&[]);

    let result = client.try_created(&token, &snapshot(&alice, 0, 0), &10, &TransferKind::Standard);
    assert_void_auth_required!(result);
}

#[test]
fn destroyed_rejects_a_caller_that_is_not_the_bound_executor() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let executor = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    client.bind_executor(&w.owner, &executor);
    w.env.set_auths(&[]);

    let result =
        client.try_destroyed(&token, &snapshot(&alice, 100, 0), &10, &TransferKind::Standard);
    assert_void_auth_required!(result);
}

#[test]
fn transferred_succeeds_for_the_bound_executor() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let executor = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    client.bind_executor(&w.owner, &executor);

    client.transferred(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    );
}

#[test]
fn created_succeeds_for_the_bound_executor() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let executor = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    client.bind_executor(&w.owner, &executor);

    client.created(&token, &snapshot(&alice, 0, 0), &10, &TransferKind::Standard);
}

#[test]
fn destroyed_succeeds_for_the_bound_executor() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let executor = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    client.bind_executor(&w.owner, &executor);

    client.destroyed(&token, &snapshot(&alice, 100, 0), &10, &TransferKind::Standard);
}

#[test]
fn transferred_fails_with_executor_not_set_when_none_is_bound() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    assert_eq!(
        client.try_transferred(
            &token,
            &snapshot(&alice, 100, 0),
            &snapshot(&bob, 0, 0),
            &10,
            &TransferKind::Standard,
        ),
        Err(Ok(soroban_sdk::Error::from_contract_error(Error::ExecutorNotSet as u32)))
    );
}

#[test]
fn created_fails_with_executor_not_set_when_none_is_bound() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);

    assert_eq!(
        client.try_created(&token, &snapshot(&alice, 0, 0), &10, &TransferKind::Standard),
        Err(Ok(soroban_sdk::Error::from_contract_error(Error::ExecutorNotSet as u32)))
    );
}

#[test]
fn destroyed_fails_with_executor_not_set_when_none_is_bound() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);

    assert_eq!(
        client.try_destroyed(&token, &snapshot(&alice, 100, 0), &10, &TransferKind::Standard),
        Err(Ok(soroban_sdk::Error::from_contract_error(Error::ExecutorNotSet as u32)))
    );
}

// ---------------------------------------------------------------------------
// The three gate hooks stay callable by anyone, with and without an
// executor bound — they are views with no side effects and must remain
// reachable off-chain for a wallet to pre-flight a transfer.
// ---------------------------------------------------------------------------

#[test]
fn gate_hooks_remain_callable_by_anyone_with_no_executor_bound() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    client.approve_transfer(&w.owner, &token, &alice, &bob, &10);

    assert!(client.can_transfer(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    ));
    assert!(client.can_create(&token, &snapshot(&alice, 0, 0), &10, &TransferKind::Standard));
    assert!(client.can_destroy(&token, &snapshot(&alice, 100, 0), &10, &TransferKind::Standard));
}

#[test]
fn gate_hooks_remain_callable_by_anyone_with_an_executor_bound() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let executor = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    client.bind_executor(&w.owner, &executor);
    client.approve_transfer(&w.owner, &token, &alice, &bob, &10);

    assert!(client.can_transfer(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    ));
    assert!(client.can_create(&token, &snapshot(&alice, 0, 0), &10, &TransferKind::Standard));
    assert!(client.can_destroy(&token, &snapshot(&alice, 100, 0), &10, &TransferKind::Standard));
}

// ---------------------------------------------------------------------------
// The griefing scenario itself — the exploit the binding closes.
// ---------------------------------------------------------------------------

/// The griefing attack, reproduced directly: an issuer approves a transfer,
/// then an unauthorised address — never the bound rule engine — calls
/// `transferred` for that exact tuple to consume the approval and grief the
/// holder's legitimate transfer. It must fail without touching the approval
/// count.
#[test]
fn an_unauthorised_direct_call_to_transferred_does_not_consume_an_approval() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let executor = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    client.bind_executor(&w.owner, &executor);
    client.approve_transfer(&w.owner, &token, &alice, &bob, &100);
    assert_eq!(client.approval_count(&token, &alice, &bob, &100), 1);

    // The griefing attempt: anyone, calling `transferred` directly rather
    // than through the bound rule engine.
    w.env.set_auths(&[]);
    let result = client.try_transferred(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &100,
        &TransferKind::Standard,
    );
    assert_void_auth_required!(result);

    // The approval Alice was granted must survive the attempt untouched.
    assert_eq!(
        client.approval_count(&token, &alice, &bob, &100),
        1,
        "an unauthorised caller must not be able to consume another holder's approval"
    );
    assert!(client.can_transfer(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &100,
        &TransferKind::Standard,
    ));
}

// ===========================================================================
// Adapted from `CMTA/Rules`
// `test/RuleConditionalTransferLightMultiToken/RuleConditionalTransferLightMultiToken.t.sol`
// and `test/RuleConditionalTransferLight/RuleConditionalTransferLightUnit.t.sol`
// at commit `283efe7` (v0.6.0). MPL-2.0. https://github.com/CMTA/Rules
//
// `approve_transfer`/`cancel_transfer_approval`/`approval_count` are
// reference-parity entry points, so several of these are real, literal ports
// rather than adaptations through the request layer. What has no counterpart
// is the reference's `bindToken` concept and its `approveAndTransferIfAllowed`
// helper; those are `#[ignore]`d. The helper records an approval, then
// transfers through the token, and relies on the token's compliance callback
// re-entering this rule to consume it in the same call. Soroban refuses
// re-entry into a contract already on the stack, so it cannot be built here. One Rust test per
// reference `test*` name.
// ===========================================================================

/// Adapted: `testApprovalForTokenADoesNotAuthorizeTokenB` — the single most
/// important property this rule exists to prove.
#[test]
fn ref_approval_for_token_a_does_not_authorize_token_b() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token_a = Address::generate(&w.env);
    let token_b = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    client.approve_transfer(&w.owner, &token_a, &alice, &bob, &10);

    assert!(client.can_transfer(
        &token_a,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    ));
    assert!(!client.can_transfer(
        &token_b,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    ));
}

/// Adapted: `testApproveAndTransferIfAllowedUsesTokenScopedApproval`.
#[test]
#[ignore = "platform: approveAndTransferIfAllowed's transfer must re-enter this rule through the \
            token's compliance callback, which Soroban refuses"]
fn ref_approve_and_transfer_if_allowed_uses_token_scoped_approval() {
    todo!()
}

/// Adapted: `testApproveAndTransferRevertsWhenTheTokenDoesNotCallBack`.
#[test]
#[ignore = "platform: approveAndTransferIfAllowed's transfer must re-enter this rule through the \
            token's compliance callback, which Soroban refuses"]
fn ref_approve_and_transfer_reverts_when_the_token_does_not_call_back() {
    todo!()
}

/// Adapted: `testApproveAndTransferStillWorksAndIsPerToken`.
#[test]
#[ignore = "platform: approveAndTransferIfAllowed's transfer must re-enter this rule through the \
            token's compliance callback, which Soroban refuses"]
fn ref_approve_and_transfer_still_works_and_is_per_token() {
    todo!()
}

/// Adapted: `testApproveTransferRevertsForUnboundToken`.
#[test]
#[ignore = "platform: this rule has no bindToken concept of its own — every (token, from, to, \
            amount) tuple is valid to approve against; binding lives on the engine \
            (rule-engine::bind_token), not on an individual rule"]
fn ref_approve_transfer_reverts_for_unbound_token() {
    todo!()
}

/// Adapted: `testConstructorRevertsOnZeroAdmin`.
#[test]
#[ignore = "platform: Soroban has no zero address to reject as the owner"]
fn ref_constructor_reverts_on_zero_admin() {
    todo!()
}

/// Adapted: `testBindToken_RevertsIfAlreadyBound`.
#[test]
#[ignore = "platform: this rule has no bindToken concept of its own — see \
            ref_approve_transfer_reverts_for_unbound_token"]
fn ref_bind_token_reverts_if_already_bound() {
    todo!()
}

/// Adapted: `testBindToken_RevertsForUnauthorizedCaller`.
#[test]
#[ignore = "platform: this rule has no bindToken concept of its own — see \
            ref_approve_transfer_reverts_for_unbound_token"]
fn ref_bind_token_reverts_for_unauthorized_caller() {
    todo!()
}

/// Adapted: `testApproveTransfer_OnlyOperator` — a literal port:
/// `approve_transfer` is the reference's `approveTransfer` almost exactly.
#[test]
fn ref_approve_transfer_only_operator() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let outsider = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    assert_eq!(
        client.try_approve_transfer(&outsider, &token, &alice, &bob, &10),
        Err(Ok(Error::Unauthorised))
    );

    client.approve_transfer(&w.owner, &token, &alice, &bob, &10);
    assert_eq!(client.approval_count(&token, &alice, &bob, &10), 1);
}

/// Adapted: `testApproveTransfer_EmitsPostIncrementCount` — a literal port
/// via the `approval_count` view, since `TransferApproved.count` is the
/// same post-increment value the reference's event carries.
#[test]
fn ref_approve_transfer_emits_post_increment_count() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    client.approve_transfer(&w.owner, &token, &alice, &bob, &10);
    assert_eq!(client.approval_count(&token, &alice, &bob, &10), 1);

    client.approve_transfer(&w.owner, &token, &alice, &bob, &10);
    assert_eq!(client.approval_count(&token, &alice, &bob, &10), 2);
}

/// Adapted: `testCancelTransferApproval_OnlyOperator` — a literal port.
#[test]
fn ref_cancel_transfer_approval_only_operator() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let outsider = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    client.approve_transfer(&w.owner, &token, &alice, &bob, &10);

    assert_eq!(
        client.try_cancel_transfer_approval(&outsider, &token, &alice, &bob, &10),
        Err(Ok(Error::Unauthorised))
    );
}

/// Adapted: `testTransferred_OnlyBoundToken`.
///
/// Not a platform gap: a rule that authenticates no caller of its own trusts
/// *any* caller, not merely whichever engine it is registered into.
/// `bind_executor`/`unbind_executor` (module doc comment, "Notify hooks
/// require the bound executor") make this a literal port, with the bound
/// executor standing in for the reference's bound token.
#[test]
fn ref_transferred_only_bound_token() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let executor = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    client.bind_executor(&w.owner, &executor);
    w.env.set_auths(&[]);

    let result = client.try_transferred(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    );
    assert_void_auth_required!(result);
}

/// Adapted: `testTransferred_RevertsWhenNotApproved` — the reference's
/// `transferred` REVERTS here (`RuleConditionalTransferLightMultiToken_TransferNotApproved`).
/// D-24 says rewrite, not translate: this port's `transferred` returns
/// normally instead, which is the property this test proves.
#[test]
fn ref_transferred_reverts_when_not_approved() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let executor = Address::generate(&w.env);
    client.bind_executor(&w.owner, &executor);

    // Does NOT revert, unlike the reference.
    client.transferred(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    );
}

/// Adapted: `testDetectRestrictionAndCanTransferWhenApproved`.
#[test]
fn ref_detect_restriction_and_can_transfer_when_approved() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    client.approve_transfer(&w.owner, &token, &alice, &bob, &10);

    assert!(client.can_transfer(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    ));
}

/// Adapted: `testDetectRestrictionMintOrBurnPathReturnsTransferOk`.
#[test]
fn ref_detect_restriction_mint_or_burn_path_returns_transfer_ok() {
    let w = deploy(false);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);

    assert!(client.can_create(&token, &snapshot(&alice, 0, 0), &10, &TransferKind::Standard));
    assert!(client.can_destroy(&token, &snapshot(&alice, 100, 0), &10, &TransferKind::Standard));
}

// **Which** address `require_role` authenticates — the caller, not the owner.
//
// Rewriting the shared `cmtat_types::auth::require_role` to call
// `owner.require_auth()` instead of `caller.require_auth()` is invisible to
// the rest of this crate's suite. Every other test in this crate runs under
// `mock_all_auths`, where a `require_auth` succeeds whoever it names — so the
// "rejects an outsider" tests, which assert `Err(Ok(Error::Unauthorised))`,
// prove the *role gate* fired and say nothing about which address was asked to
// authorise. Only a targeted `MockAuth` naming one address distinguishes
// that.
//
// The question that finds this class is *which address*, not *is there a
// check*: a check can fire and still name the wrong address.
#[test]
fn require_role_authenticates_the_caller_not_the_owner() {
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let operator = Address::generate(&w.env);
    grant(&w, &operator, roles::CONDITIONAL_TRANSFER_OPERATOR);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    // Only the owner authorises. `operator` holds the role, so the role check
    // passes — the call must still fail, because `operator`'s own
    // authorisation was never obtained.
    let refused = client
        .mock_auths(&[MockAuth {
            address: &w.owner,
            invoke: &MockAuthInvoke {
                contract: &w.rule,
                fn_name: "approve_transfer",
                args: (operator.clone(), token.clone(), alice.clone(), bob.clone(), 10i128)
                    .into_val(&w.env),
                sub_invokes: &[],
            },
        }])
        .try_approve_transfer(&operator, &token, &alice, &bob, &10);
    assert!(
        matches!(refused, Err(Err(_))),
        "authorising only the owner must not permit a call made by the operator; got {:?}",
        refused
    );
    assert_eq!(client.approval_count(&token, &alice, &bob, &10), 0);

    // Only the caller authorises: must succeed.
    client
        .mock_auths(&[MockAuth {
            address: &operator,
            invoke: &MockAuthInvoke {
                contract: &w.rule,
                fn_name: "approve_transfer",
                args: (operator.clone(), token.clone(), alice.clone(), bob.clone(), 10i128)
                    .into_val(&w.env),
                sub_invokes: &[],
            },
        }])
        .approve_transfer(&operator, &token, &alice, &bob, &10);
    assert_eq!(client.approval_count(&token, &alice, &bob, &10), 1);
}

// The **ordering** inside the shared `require_role`: `require_auth()` runs
// before the role check, so an unauthenticated caller cannot use the error to
// learn who holds which role.
//
// Only a caller holding **neither** the role nor the authorisation separates
// the two orderings — a caller who holds the role fails identically either
// way:
//
//   require_auth first  ->  host auth failure     (Err(Err(_)))
//   role check first    ->  Error::Unauthorised   (Err(Ok(_)))
//
// The second shape is the leak, and only a caller of this kind catches a
// reordering of the shared version in `cmtat_types::auth`.
#[test]
fn require_role_authenticates_before_it_checks_the_role() {
    let w = deploy(true);
    let client = RuleConditionalTransferContractClient::new(&w.env, &w.rule);
    let outsider = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    let refused = client.mock_auths(&[]).try_approve_transfer(&outsider, &token, &alice, &bob, &10);
    assert!(
        matches!(refused, Err(Err(_))),
        "expected an authorisation failure; Err(Ok(Unauthorised)) would mean the role check ran \
         first and leaked role membership to an unauthenticated caller. Got {:?}",
        refused
    );
}
