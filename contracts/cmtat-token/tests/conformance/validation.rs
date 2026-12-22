//! Validation module — optional. Spec §3.2.2, items 21-23.
//!
//! > "The Validation module ensures that all transactions meet the conditions
//! > set in the rules before a transfer can take place."
//!
//! These items live in **rules**, not in the token: item 21-22 in a
//! conditional-transfer rule, item 23 in a whitelist rule, both reached through
//! the rule-engine registry. CMTA sanctions an in-token allowlist as the
//! alternative (equivalency ID 28 lists the two as alternatives) and we take
//! the rules path for composability.
//!
//! The tests still belong here: the spec asks what the *token* must do, and a
//! conformance test asserts the behaviour end to end — a transfer that should
//! be blocked is blocked — regardless of which contract holds the rule. Every
//! test below is end to end: a real token, a real `RuleEngineContract`, and a
//! real `rule-whitelist`/`rule-conditional-transfer` rule — never a mock on
//! either side of the compliance boundary. Harness shape follows
//! `tests/rule_engine_stack.rs`.

use soroban_sdk::{testutils::Address as _, Address, MuxedAddress, Vec};

use rule_conditional_transfer::{
    RuleConditionalTransferContract, RuleConditionalTransferContractClient,
};
use rule_engine::{RuleEngineContract, RuleEngineContractClient};
use rule_whitelist::{RuleWhitelistContract, RuleWhitelistContractClient};

use crate::common::TestEnv;

// ===========================================================================
// Harness
// ===========================================================================

/// A token bound to a real engine carrying one registered `rule-whitelist`.
struct WhitelistStack {
    t: TestEnv,
    rule: RuleWhitelistContractClient<'static>,
}

fn whitelist_stack() -> WhitelistStack {
    let t = TestEnv::default();
    let e = t.env.clone();

    let engine_address = e.register(RuleEngineContract, (t.owner.clone(), None::<Address>));
    let engine = RuleEngineContractClient::new(&e, &engine_address);

    let rule_address = e.register(RuleWhitelistContract, (t.owner.clone(), None::<Address>));
    let rule = RuleWhitelistContractClient::new(&e, &rule_address);

    engine.add_rule(&t.owner, &rule_address);
    engine.bind_token(&t.owner, &t.token_address);
    // Three bindings, all required, and each fails differently if missed:
    // the engine must accept the token, the token must point at the engine,
    // and the rule must accept the engine as its executor. The third is
    // rule-layer authentication.
    rule.bind_executor(&t.owner, &engine_address);
    t.token.set_rule_engine(&t.owner, &Some(engine_address));

    WhitelistStack { t, rule }
}

fn whitelisted(s: &WhitelistStack, addrs: &[&Address]) {
    let mut v = Vec::new(&s.t.env);
    for a in addrs {
        v.push_back((*a).clone());
    }
    s.rule.add_to_whitelist(&s.t.owner, &v);
}

fn unwhitelisted(s: &WhitelistStack, addrs: &[&Address]) {
    let mut v = Vec::new(&s.t.env);
    for a in addrs {
        v.push_back((*a).clone());
    }
    s.rule.remove_from_whitelist(&s.t.owner, &v);
}

/// A token bound to a real engine carrying one registered
/// `rule-conditional-transfer`.
struct ConditionalStack {
    t: TestEnv,
    rule: RuleConditionalTransferContractClient<'static>,
}

fn conditional_stack() -> ConditionalStack {
    let t = TestEnv::default();
    let e = t.env.clone();

    let engine_address = e.register(RuleEngineContract, (t.owner.clone(), None::<Address>));
    let engine = RuleEngineContractClient::new(&e, &engine_address);

    let rule_address =
        e.register(RuleConditionalTransferContract, (t.owner.clone(), None::<Address>));
    let rule = RuleConditionalTransferContractClient::new(&e, &rule_address);

    engine.add_rule(&t.owner, &rule_address);
    engine.bind_token(&t.owner, &t.token_address);
    rule.bind_executor(&t.owner, &engine_address);
    t.token.set_rule_engine(&t.owner, &Some(engine_address));

    ConditionalStack { t, rule }
}

fn try_transfer(t: &TestEnv, from: &Address, to: &Address, amount: i128) -> bool {
    let to_muxed: MuxedAddress = to.clone().into();
    t.token.try_transfer(from, &to_muxed, &amount).is_ok()
}

fn transfer(t: &TestEnv, from: &Address, to: &Address, amount: i128) {
    let to_muxed: MuxedAddress = to.clone().into();
    t.token.transfer(from, &to_muxed, &amount);
}

// ===========================================================================
// Item 21 — Conditional transfer request
// ===========================================================================
// "Send a request for validation of a particular transfer to the issuer."

#[test]
fn item_21_a_holder_can_request_validation_of_a_transfer() {
    let s = conditional_stack();
    let alice = Address::generate(&s.t.env);
    let bob = Address::generate(&s.t.env);
    s.t.token.mint(&alice, &100, &s.t.owner);

    // The holder — not the issuer — sends the request.
    let id = s.rule.request_transfer(&s.t.token_address, &alice, &bob, &40);

    let request = s.rule.request(&id).expect("request must exist");
    assert_eq!(request.status, rule_conditional_transfer::RequestStatus::Pending);
}

/// "of a **particular** transfer" — the request identifies sender, recipient
/// and amount, so an approval cannot be redirected to a different transfer.
#[test]
fn item_21_the_request_identifies_the_specific_transfer() {
    let s = conditional_stack();
    let alice = Address::generate(&s.t.env);
    let bob = Address::generate(&s.t.env);
    s.t.token.mint(&alice, &100, &s.t.owner);

    let id = s.rule.request_transfer(&s.t.token_address, &alice, &bob, &40);
    let request = s.rule.request(&id).expect("request must exist");

    assert_eq!(request.token, s.t.token_address);
    assert_eq!(request.from, alice);
    assert_eq!(request.to, bob);
    assert_eq!(request.amount, 40);
}

/// The transfer must not go through on the strength of the request alone.
#[test]
fn item_21_a_pending_request_does_not_permit_the_transfer() {
    let s = conditional_stack();
    let alice = Address::generate(&s.t.env);
    let bob = Address::generate(&s.t.env);
    s.t.token.mint(&alice, &100, &s.t.owner);

    s.rule.request_transfer(&s.t.token_address, &alice, &bob, &40);

    assert!(!try_transfer(&s.t, &alice, &bob, 40));
    assert_eq!(s.t.token.balance(&alice), 100);
    assert_eq!(s.t.token.balance(&bob), 0);
}

// ===========================================================================
// Item 22 — Conditional transfer approve
// ===========================================================================
// "Approve / reject a request for validation of a particular transfer."

#[test]
fn item_22_an_approved_request_permits_the_transfer() {
    let s = conditional_stack();
    let alice = Address::generate(&s.t.env);
    let bob = Address::generate(&s.t.env);
    s.t.token.mint(&alice, &100, &s.t.owner);
    let id = s.rule.request_transfer(&s.t.token_address, &alice, &bob, &40);

    s.rule.approve_request(&s.t.owner, &id);
    transfer(&s.t, &alice, &bob, 40);

    assert_eq!(s.t.token.balance(&alice), 60);
    assert_eq!(s.t.token.balance(&bob), 40);
}

#[test]
fn item_22_a_rejected_request_blocks_the_transfer() {
    let s = conditional_stack();
    let alice = Address::generate(&s.t.env);
    let bob = Address::generate(&s.t.env);
    s.t.token.mint(&alice, &100, &s.t.owner);
    let id = s.rule.request_transfer(&s.t.token_address, &alice, &bob, &40);

    s.rule.reject_request(&s.t.owner, &id);

    assert!(!try_transfer(&s.t, &alice, &bob, 40));
    assert_eq!(s.t.token.balance(&alice), 100);
    assert_eq!(s.t.token.balance(&bob), 0);
}

/// An approval covers the transfer it was granted for and no other.
#[test]
fn item_22_an_approval_does_not_permit_a_different_transfer() {
    let s = conditional_stack();
    let alice = Address::generate(&s.t.env);
    let bob = Address::generate(&s.t.env);
    s.t.token.mint(&alice, &100, &s.t.owner);
    let id = s.rule.request_transfer(&s.t.token_address, &alice, &bob, &40);
    s.rule.approve_request(&s.t.owner, &id);

    // A different amount, to the same recipient, is not covered.
    assert!(!try_transfer(&s.t, &alice, &bob, 25));
    assert_eq!(s.t.token.balance(&alice), 100);

    // The transfer it WAS approved for still works.
    transfer(&s.t, &alice, &bob, 40);
    assert_eq!(s.t.token.balance(&bob), 40);
}

// ===========================================================================
// Item 23 — Assign to whitelist
// ===========================================================================
// "The issuer identifies addresses to be included in a whitelist."
//
// The rationale sentence explains what the list is for: "to limit the scope of
// persons or entities who may hold the relevant instruments".

#[test]
fn item_23_a_whitelisted_address_may_transfer() {
    let s = whitelist_stack();
    let alice = Address::generate(&s.t.env);
    let bob = Address::generate(&s.t.env);
    whitelisted(&s, &[&alice, &bob]);
    s.t.token.mint(&alice, &100, &s.t.owner);

    transfer(&s.t, &alice, &bob, 40);

    assert_eq!(s.t.token.balance(&alice), 60);
    assert_eq!(s.t.token.balance(&bob), 40);
}

/// "limit the scope of persons or entities who may **hold**" — receipt is
/// restricted, not only sending.
#[test]
fn item_23_a_non_whitelisted_address_may_not_receive() {
    let s = whitelist_stack();
    let alice = Address::generate(&s.t.env);
    let bob = Address::generate(&s.t.env); // never whitelisted
    whitelisted(&s, &[&alice]);
    s.t.token.mint(&alice, &100, &s.t.owner);

    assert!(!try_transfer(&s.t, &alice, &bob, 40));
    assert_eq!(s.t.token.balance(&alice), 100);
    assert_eq!(s.t.token.balance(&bob), 0);
}

#[test]
fn item_23_a_non_whitelisted_address_may_not_send() {
    let s = whitelist_stack();
    let alice = Address::generate(&s.t.env);
    let bob = Address::generate(&s.t.env);
    // Whitelist alice only long enough to receive the mint, matching the
    // rule's "screen only the real participants" reading (mint has no
    // sender), then remove her — she must not be able to send afterwards.
    whitelisted(&s, &[&alice, &bob]);
    s.t.token.mint(&alice, &100, &s.t.owner);
    unwhitelisted(&s, &[&alice]);

    assert!(!try_transfer(&s.t, &alice, &bob, 40));
    assert_eq!(s.t.token.balance(&alice), 100);
    assert_eq!(s.t.token.balance(&bob), 0);
}

#[test]
fn item_23_removal_from_the_whitelist_takes_effect() {
    let s = whitelist_stack();
    let alice = Address::generate(&s.t.env);
    let bob = Address::generate(&s.t.env);
    whitelisted(&s, &[&alice, &bob]);
    s.t.token.mint(&alice, &100, &s.t.owner);

    // Works while whitelisted.
    transfer(&s.t, &alice, &bob, 10);
    assert_eq!(s.t.token.balance(&bob), 10);

    // Removal takes effect immediately, not just for future whitelist
    // decisions made after the removal.
    unwhitelisted(&s, &[&alice]);
    assert!(!try_transfer(&s.t, &alice, &bob, 10));
    assert_eq!(s.t.token.balance(&alice), 90);
    assert_eq!(s.t.token.balance(&bob), 10);
}

// ===========================================================================
// A rule cannot block an enforcement action
// ===========================================================================
//
// Not spec items — D-24 promises this, for a **trapping** rule as
// well as a *rejecting* one. A trapping one would abort the whole invocation,
// seizure included, because the notify hook is called on the forced path and a
// panic there is not a rejection.
//
// Both rules this project ships panic `ExecutorNotSet` when unbound, so the
// trigger needs no attacker: a deployment that forgets `bind_executor` would
// disarm every court order against the token.

/// `forced_transfer` completes with a rule that traps on notify.
#[test]
fn a_trapping_rule_cannot_block_a_forced_transfer() {
    let s = whitelist_stack();
    let t = &s.t;
    whitelisted(&s, &[&t.alice, &t.bob, &t.owner]);
    t.token.mint(MuxedAddress::from(t.alice.clone()), &100, &t.owner);

    // Unbinding makes every notify hook on this rule panic.
    s.rule.unbind_executor(&t.owner);

    t.token.forced_transfer(&t.alice, &t.bob, &50, &t.owner);

    assert_eq!(t.token.balance(&t.alice), 50, "the seizure must complete");
    assert_eq!(t.token.balance(&t.bob), 50);
}

/// The same for `forced_burn`, which takes a different notify hook
/// (`Destroyed`) and a different call site.
#[test]
fn a_trapping_rule_cannot_block_a_forced_burn() {
    let s = whitelist_stack();
    let t = &s.t;
    whitelisted(&s, &[&t.alice, &t.owner]);
    t.token.mint(MuxedAddress::from(t.alice.clone()), &100, &t.owner);
    t.token.set_address_frozen(&t.alice, &true, &t.owner);

    s.rule.unbind_executor(&t.owner);

    t.token.forced_burn(&t.owner, &t.alice, &50);

    assert_eq!(t.token.balance(&t.alice), 50);
    assert_eq!(t.token.total_supply(), 50, "supply must fall");
}

/// An **ordinary** transfer is still blocked by the same trapping rule. The
/// exemption is scoped to `TransferKind::Forced` and must not leak: on a
/// voluntary transfer the rule *is* the policy, and failing closed is correct.
#[test]
fn a_trapping_rule_still_blocks_an_ordinary_transfer() {
    let s = whitelist_stack();
    let t = &s.t;
    whitelisted(&s, &[&t.alice, &t.bob, &t.owner]);
    t.token.mint(MuxedAddress::from(t.alice.clone()), &100, &t.owner);

    s.rule.unbind_executor(&t.owner);

    assert!(!try_transfer(t, &t.alice, &t.bob, 50), "an ordinary transfer must still fail closed");
    assert_eq!(t.token.balance(&t.alice), 100);
}

/// A seizure must not spend an approval the **holder** obtained for a
/// voluntary transfer of their own. The `kind` discriminant exists
/// precisely so a policy rule such as `rule-conditional-transfer::transferred`
/// can exempt `Forced` rather than decrement regardless.
#[test]
fn a_forced_transfer_does_not_consume_a_holders_pending_approval() {
    let s = conditional_stack();
    let t = &s.t;
    t.token.mint(MuxedAddress::from(t.alice.clone()), &100, &t.owner);

    s.rule.approve_transfer(&t.owner, &t.token_address, &t.alice, &t.bob, &50);
    assert_eq!(s.rule.approval_count(&t.token_address, &t.alice, &t.bob, &50), 1);

    // A court order moving the same amount to the same address.
    t.token.forced_transfer(&t.alice, &t.bob, &50, &t.owner);

    assert_eq!(
        s.rule.approval_count(&t.token_address, &t.alice, &t.bob, &50),
        1,
        "the seizure must leave the holder's own approval intact"
    );
    // And it is still usable: alice makes the transfer she was approved for.
    t.token.mint(MuxedAddress::from(t.alice.clone()), &50, &t.owner);
    assert!(try_transfer(t, &t.alice, &t.bob, 50));
    assert_eq!(s.rule.approval_count(&t.token_address, &t.alice, &t.bob, &50), 0);
}
