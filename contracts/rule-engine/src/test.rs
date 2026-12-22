//! Unit tests for the registry and the `RuleEngine` boundary.
//!
//! Mock rules, all implementing `cmtat_types::Rule` directly:
//!
//! - [`AllowRule`] — every gate answers `true`; notify is a no-op.
//! - [`RejectRule`] — every gate answers `false`; notify **records** each
//!   call, so the two load-bearing forced-path tests can prove a rejecting
//!   rule was still told what happened.
//! - [`RecordingRule`] — every gate answers `true` *and* records the call, so
//!   ordering and short-circuiting are independently observable from whether
//!   a rule was reached at all.
//! - [`TrapRule`] — every function panics.
//! - [`NotARule`] — a deployed contract implementing none of `Rule`.

#![cfg(test)]

use soroban_sdk::{
    contract, contractimpl,
    testutils::{Address as _, Ledger as _, MockAuth, MockAuthInvoke},
    Address, Env, IntoVal, Symbol, Vec,
};

use cmtat_types::{roles, AccountSnapshot, Rule, TransferKind};

use crate::errors::Error;
use crate::{RuleEngineContract, RuleEngineContractClient};

// ---------------------------------------------------------------------------
// Mock rules
// ---------------------------------------------------------------------------

fn count_key(e: &Env) -> Symbol {
    Symbol::new(e, "count")
}

#[contract]
struct AllowRule;

#[contractimpl]
impl Rule for AllowRule {
    fn can_transfer(
        _e: Env,
        _t: Address,
        _f: AccountSnapshot,
        _to: AccountSnapshot,
        _a: i128,
        _k: TransferKind,
    ) -> bool {
        true
    }
    fn can_create(_e: Env, _t: Address, _to: AccountSnapshot, _a: i128, _k: TransferKind) -> bool {
        true
    }
    fn can_destroy(_e: Env, _t: Address, _f: AccountSnapshot, _a: i128, _k: TransferKind) -> bool {
        true
    }
    fn transferred(
        _e: Env,
        _t: Address,
        _f: AccountSnapshot,
        _to: AccountSnapshot,
        _a: i128,
        _k: TransferKind,
    ) {
    }
    fn created(_e: Env, _t: Address, _to: AccountSnapshot, _a: i128, _k: TransferKind) {}
    fn destroyed(_e: Env, _t: Address, _f: AccountSnapshot, _a: i128, _k: TransferKind) {}
}

/// Rejects every gate; **records** every notify call, so the "forced ops
/// bypass the gate but still notify" tests can be written against a rule
/// that would otherwise block everything.
#[contract]
struct RejectRule;

fn record_call(e: &Env) {
    let key = count_key(e);
    let count: u32 = e.storage().instance().get(&key).unwrap_or(0);
    e.storage().instance().set(&key, &(count + 1));
}

#[contractimpl]
impl RejectRule {
    pub fn notifications(e: Env) -> u32 {
        let key = count_key(&e);
        e.storage().instance().get(&key).unwrap_or(0)
    }
}

#[contractimpl]
impl Rule for RejectRule {
    fn can_transfer(
        _e: Env,
        _t: Address,
        _f: AccountSnapshot,
        _to: AccountSnapshot,
        _a: i128,
        _k: TransferKind,
    ) -> bool {
        false
    }
    fn can_create(_e: Env, _t: Address, _to: AccountSnapshot, _a: i128, _k: TransferKind) -> bool {
        false
    }
    fn can_destroy(_e: Env, _t: Address, _f: AccountSnapshot, _a: i128, _k: TransferKind) -> bool {
        false
    }
    fn transferred(
        e: Env,
        _t: Address,
        _f: AccountSnapshot,
        _to: AccountSnapshot,
        _a: i128,
        _k: TransferKind,
    ) {
        record_call(&e);
    }
    fn created(e: Env, _t: Address, _to: AccountSnapshot, _a: i128, _k: TransferKind) {
        record_call(&e);
    }
    fn destroyed(e: Env, _t: Address, _f: AccountSnapshot, _a: i128, _k: TransferKind) {
        record_call(&e);
    }
}

/// Always allows; records every gate *and* notify call, so order and
/// short-circuit tests can tell whether this rule was ever reached.
#[contract]
struct RecordingRule;

#[contractimpl]
impl RecordingRule {
    pub fn calls(e: Env) -> u32 {
        let key = count_key(&e);
        e.storage().instance().get(&key).unwrap_or(0)
    }
}

#[contractimpl]
impl Rule for RecordingRule {
    fn can_transfer(
        e: Env,
        _t: Address,
        _f: AccountSnapshot,
        _to: AccountSnapshot,
        _a: i128,
        _k: TransferKind,
    ) -> bool {
        record_call(&e);
        true
    }
    fn can_create(e: Env, _t: Address, _to: AccountSnapshot, _a: i128, _k: TransferKind) -> bool {
        record_call(&e);
        true
    }
    fn can_destroy(e: Env, _t: Address, _f: AccountSnapshot, _a: i128, _k: TransferKind) -> bool {
        record_call(&e);
        true
    }
    fn transferred(
        e: Env,
        _t: Address,
        _f: AccountSnapshot,
        _to: AccountSnapshot,
        _a: i128,
        _k: TransferKind,
    ) {
        record_call(&e);
    }
    fn created(e: Env, _t: Address, _to: AccountSnapshot, _a: i128, _k: TransferKind) {
        record_call(&e);
    }
    fn destroyed(e: Env, _t: Address, _f: AccountSnapshot, _a: i128, _k: TransferKind) {
        record_call(&e);
    }
}

/// Panics unconditionally — proves a trap propagates rather than being
/// swallowed, and that `remove_rule` still works while this is registered.
#[contract]
struct TrapRule;

#[contractimpl]
impl Rule for TrapRule {
    fn can_transfer(
        _e: Env,
        _t: Address,
        _f: AccountSnapshot,
        _to: AccountSnapshot,
        _a: i128,
        _k: TransferKind,
    ) -> bool {
        panic!("TrapRule always traps")
    }
    fn can_create(_e: Env, _t: Address, _to: AccountSnapshot, _a: i128, _k: TransferKind) -> bool {
        panic!("TrapRule always traps")
    }
    fn can_destroy(_e: Env, _t: Address, _f: AccountSnapshot, _a: i128, _k: TransferKind) -> bool {
        panic!("TrapRule always traps")
    }
    fn transferred(
        _e: Env,
        _t: Address,
        _f: AccountSnapshot,
        _to: AccountSnapshot,
        _a: i128,
        _k: TransferKind,
    ) {
        panic!("TrapRule always traps")
    }
    fn created(_e: Env, _t: Address, _to: AccountSnapshot, _a: i128, _k: TransferKind) {
        panic!("TrapRule always traps")
    }
    fn destroyed(_e: Env, _t: Address, _f: AccountSnapshot, _a: i128, _k: TransferKind) {
        panic!("TrapRule always traps")
    }
}

/// A deployed contract that implements none of `Rule`. Stands in for the
/// operator error the registration check *cannot* catch — see
/// `a_deployed_contract_that_is_not_a_rule_is_still_accepted`.
#[contract]
struct NotARule;

#[contractimpl]
impl NotARule {
    pub fn unrelated(_e: Env) -> u32 {
        1
    }
}

// ---------------------------------------------------------------------------
// Role provider mock, matching `cmtat-token`'s own copy
// ---------------------------------------------------------------------------

#[contract]
struct MockRoleProvider;

#[contractimpl]
impl MockRoleProvider {
    pub fn set_role(e: Env, account: Address, role_id: u64, granted: bool) {
        e.storage().persistent().set(&(account, role_id), &granted);
    }
    // Counts every query. `has_role`'s ADMIN short-circuit *order* must not
    // change, and both orders return the same boolean — the only observable
    // difference is how many cross-contract calls are made, so a test that does
    // not count cannot pin the order.
    pub fn has_role(e: Env, account: Address, role_id: u64) -> bool {
        let key = Symbol::new(&e, "provider_calls");
        let n: u32 = e.storage().instance().get(&key).unwrap_or(0);
        e.storage().instance().set(&key, &(n + 1));
        e.storage().persistent().get(&(account, role_id)).unwrap_or(false)
    }
    pub fn calls(e: Env) -> u32 {
        e.storage().instance().get(&Symbol::new(&e, "provider_calls")).unwrap_or(0)
    }
    pub fn reset_calls(e: Env) {
        e.storage().instance().set(&Symbol::new(&e, "provider_calls"), &0u32);
    }
}

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

struct World {
    env: Env,
    engine: Address,
    owner: Address,
    provider: Option<Address>,
}

fn deploy(with_provider: bool) -> World {
    let env = Env::default();
    env.mock_all_auths();
    let owner = Address::generate(&env);
    let provider = if with_provider { Some(env.register(MockRoleProvider, ())) } else { None };
    let engine = env.register(RuleEngineContract, (owner.clone(), provider.clone()));
    World { env, engine, owner, provider }
}

fn grant(w: &World, account: &Address, role_id: u64) {
    let provider = w.provider.as_ref().expect("built without a role provider");
    w.env.as_contract(provider, || {
        MockRoleProvider::set_role(w.env.clone(), account.clone(), role_id, true);
    });
}

/// Reset the provider's query counter, run `f`, and return how many
/// `has_role` queries it made.
fn provider_calls_during(w: &World, f: impl FnOnce()) -> u32 {
    let provider = w.provider.as_ref().expect("built without a role provider");
    w.env.as_contract(provider, || MockRoleProvider::reset_calls(w.env.clone()));
    f();
    w.env.as_contract(provider, || MockRoleProvider::calls(w.env.clone()))
}

fn snapshot(_env: &Env, address: &Address, balance: i128, frozen: i128) -> AccountSnapshot {
    AccountSnapshot { address: address.clone(), balance, frozen }
}

/// Assert that a `try_*` call on a `()`-returning entry point (the notify
/// hooks: `transferred`/`created`/`destroyed`) failed for want of the
/// caller's authorisation, not for a contract-level reason such as
/// [`Error::TokenNotBound`].
///
/// Mirrors `cmtat-token/tests/common/mod.rs`'s `assert_void_auth_required!`
/// exactly, and exists for the same reason stated there: since these hooks
/// return no `Result`, *every* failure — an auth failure and a
/// `panic_with_error!` — surfaces as `Err(Ok(soroban_sdk::Error))`, so the
/// distinguishing signal is the wrapped error's type, not the outer shape.
/// That macro lives in the integration-test binary and is not reachable from
/// this library crate's own unit tests.
macro_rules! assert_void_auth_required {
    ($result:expr) => {
        match $result {
            Err(Ok(e)) => assert!(
                !e.is_type(soroban_sdk::xdr::ScErrorType::Contract),
                "expected an authorisation failure, but got contract error {:?} — that proves \
                 `is_bound` fired, not that `require_auth` was called at all",
                e
            ),
            other => panic!("expected an authorisation failure; got {:?}", other),
        }
    };
}

/// A fresh, bound token address, ready to drive gate/notify calls.
fn bound_token(w: &World) -> Address {
    let token = Address::generate(&w.env);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    client.bind_token(&w.owner, &token);
    token
}

// ---------------------------------------------------------------------------
// Construction and ownership (mirrors `cmtat-token/tests/scaffold.rs`)
// ---------------------------------------------------------------------------

#[test]
fn constructor_sets_owner_and_defaults() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    assert_eq!(client.owner(), w.owner);
    assert_eq!(client.max_rules(), crate::DEFAULT_MAX_RULES);
    assert_eq!(client.rules(), Vec::new(&w.env));
    assert_eq!(client.role_provider(), None);
}

#[test]
fn ownership_transfer_needs_acceptance() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let alice = Address::generate(&w.env);

    client.transfer_ownership(&w.owner, &alice, &(client.env.ledger().sequence() + 1_000));
    assert_eq!(client.owner(), w.owner);
    assert_eq!(client.pending_owner(), Some(alice.clone()));

    client.accept_ownership(&alice);
    assert_eq!(client.owner(), alice);
    assert_eq!(client.pending_owner(), None);
}

#[test]
fn ownership_transfer_rejects_a_non_owner() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let outsider = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    assert_eq!(
        client.try_transfer_ownership(&outsider, &alice, &(client.env.ledger().sequence() + 1_000)),
        Err(Ok(Error::Unauthorised))
    );
}

// The deadline and the withdrawal are `cmtat_types::ownership`'s, tested in
// full in `document-registry`; this checks that they reach this contract's own
// error codes.
#[test]
fn ownership_offer_deadline_errors_carry_this_contracts_codes() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let alice = Address::generate(&w.env);
    w.env.ledger().set_sequence_number(w.env.ledger().sequence() + 100);
    let seq = w.env.ledger().sequence();

    assert_eq!(
        client.try_transfer_ownership(&w.owner, &alice, &(seq - 1)),
        Err(Ok(Error::InvalidLiveUntilLedger))
    );
    client.transfer_ownership(&w.owner, &alice, &(seq + 10));
    client.transfer_ownership(&w.owner, &alice, &0);
    assert_eq!(client.pending_owner(), None);

    client.transfer_ownership(&w.owner, &alice, &(seq + 10));
    w.env.ledger().set_sequence_number(seq + 11);
    assert_eq!(client.try_accept_ownership(&alice), Err(Ok(Error::TransferExpired)));
    assert_eq!(client.owner(), w.owner);
}

#[test]
fn role_provider_can_be_replaced_and_removed_by_the_owner() {
    let w = deploy(true);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let original = client.role_provider().expect("provider configured");
    let replacement = w.env.register(MockRoleProvider, ());

    client.set_role_provider(&w.owner, &Some(replacement.clone()));
    assert_eq!(client.role_provider(), Some(replacement));
    assert_ne!(client.role_provider(), Some(original));

    client.set_role_provider(&w.owner, &None);
    assert_eq!(client.role_provider(), None);
}

// ---------------------------------------------------------------------------
// Token binding
// ---------------------------------------------------------------------------

#[test]
fn bind_and_unbind_a_token() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let token = Address::generate(&w.env);
    assert!(!client.is_token_bound(&token));

    client.bind_token(&w.owner, &token);
    assert!(client.is_token_bound(&token));

    client.unbind_token(&w.owner, &token);
    assert!(!client.is_token_bound(&token));
}

#[test]
fn binding_an_already_bound_token_is_rejected() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let token = bound_token(&w);
    assert_eq!(client.try_bind_token(&w.owner, &token), Err(Ok(Error::TokenAlreadyBound)));
}

#[test]
fn unbinding_an_unbound_token_is_rejected() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let token = Address::generate(&w.env);
    assert_eq!(client.try_unbind_token(&w.owner, &token), Err(Ok(Error::TokenNotBound)));
}

// ---------------------------------------------------------------------------
// The `RuleEngine` boundary — gate and notify
// ---------------------------------------------------------------------------

/// An unbound token's gate raises `TokenNotBound` rather than answering
/// `false`.
///
/// Both answers are equally fail-closed; only one is true. The token maps a
/// `false` to `TransferRejectedByRuleEngine`, so an operator who attached this
/// engine but forgot `bind_token` would be told a compliance rule had refused
/// their transfer, with nothing pointing at the binding — and the notify
/// path's precise `TokenNotBound` would be unreachable on an ordinary
/// operation, because the gate runs first and aborts.
#[test]
fn engine_gate_raises_token_not_bound_for_an_unbound_token() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let token = Address::generate(&w.env); // never bound
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    assert_eq!(
        client.try_can_transfer(
            &token,
            &snapshot(&w.env, &alice, 100, 0),
            &snapshot(&w.env, &bob, 0, 0),
            &10,
            &TransferKind::Standard,
        ),
        Err(Ok(soroban_sdk::Error::from_contract_error(Error::TokenNotBound as u32))),
        "an unbound token's gate must say why, not merely say no"
    );
}

/// The same for the two issuance gates — otherwise mint and burn would report
/// the misleading code the transfer path does not.
#[test]
fn engine_create_and_destroy_gates_also_raise_token_not_bound() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let token = Address::generate(&w.env); // never bound
    let alice = Address::generate(&w.env);

    assert_eq!(
        client.try_can_create(
            &token,
            &snapshot(&w.env, &alice, 0, 0),
            &10,
            &TransferKind::Standard,
        ),
        Err(Ok(soroban_sdk::Error::from_contract_error(Error::TokenNotBound as u32)))
    );
    assert_eq!(
        client.try_can_destroy(
            &token,
            &snapshot(&w.env, &alice, 100, 0),
            &10,
            &TransferKind::Standard,
        ),
        Err(Ok(soroban_sdk::Error::from_contract_error(Error::TokenNotBound as u32)))
    );
}

#[test]
fn engine_rejects_an_unbound_token() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let token = Address::generate(&w.env); // never bound
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    assert_eq!(
        client.try_transferred(
            &token,
            &snapshot(&w.env, &alice, 100, 0),
            &snapshot(&w.env, &bob, 0, 0),
            &10,
            &TransferKind::Standard,
        ),
        Err(Ok(soroban_sdk::Error::from_contract_error(Error::TokenNotBound as u32)))
    );
}

#[test]
fn engine_rejects_a_token_that_did_not_authorise() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let token = bound_token(&w);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    w.env.set_auths(&[]); // stop mocking authorisation for this call
    let result = client.try_transferred(
        &token,
        &snapshot(&w.env, &alice, 100, 0),
        &snapshot(&w.env, &bob, 0, 0),
        &10,
        &TransferKind::Standard,
    );
    assert_void_auth_required!(result);
}

#[test]
fn a_normal_call_succeeds_with_a_bound_token_registered_rules_and_authorisation() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let token = bound_token(&w);
    let rule = w.env.register(AllowRule, ());
    client.add_rule(&w.owner, &rule);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    assert!(client.can_transfer(
        &token,
        &snapshot(&w.env, &alice, 100, 0),
        &snapshot(&w.env, &bob, 0, 0),
        &10,
        &TransferKind::Standard,
    ));
    client.transferred(
        &token,
        &snapshot(&w.env, &alice, 100, 0),
        &snapshot(&w.env, &bob, 0, 0),
        &10,
        &TransferKind::Standard,
    );
}

// ---------------------------------------------------------------------------
// Forced operations: not gated, still notified — the load-bearing property
// ---------------------------------------------------------------------------
//
// The engine has no concept of "forced" — that is a `cmtat-token` entry
// point. What *is* the engine's concern, and what these tests pin, is that a
// rejecting rule's gate answer is irrelevant to whether `notify` fires: the
// caller (the token) decides for itself whether to consult the gate at all,
// and a `TransferKind::Forced` notify must still reach every registered rule
// regardless of what its gate would have said.

#[test]
fn forced_transfer_is_not_gated_by_a_rejecting_rule() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let token = bound_token(&w);
    let rule = w.env.register(RejectRule, ());
    client.add_rule(&w.owner, &rule);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    // The gate says no...
    assert!(!client.can_transfer(
        &token,
        &snapshot(&w.env, &alice, 100, 0),
        &snapshot(&w.env, &bob, 0, 0),
        &40,
        &TransferKind::Forced,
    ));

    // ...but a caller that (correctly, per `validate.rs`) never consults the
    // gate for a forced operation can still notify successfully, and the
    // rejecting rule is told about it.
    client.transferred(
        &token,
        &snapshot(&w.env, &alice, 100, 0),
        &snapshot(&w.env, &bob, 0, 0),
        &40,
        &TransferKind::Forced,
    );

    let notifications = w.env.as_contract(&rule, || RejectRule::notifications(w.env.clone()));
    assert_eq!(notifications, 1, "the rejecting rule must still be notified");
}

#[test]
fn forced_burn_is_not_gated_by_a_rejecting_rule() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let token = bound_token(&w);
    let rule = w.env.register(RejectRule, ());
    client.add_rule(&w.owner, &rule);
    let alice = Address::generate(&w.env);

    assert!(!client.can_destroy(
        &token,
        &snapshot(&w.env, &alice, 100, 100),
        &40,
        &TransferKind::Forced,
    ));

    client.destroyed(&token, &snapshot(&w.env, &alice, 100, 100), &40, &TransferKind::Forced);

    let notifications = w.env.as_contract(&rule, || RejectRule::notifications(w.env.clone()));
    assert_eq!(notifications, 1, "the rejecting rule must still be notified");
}

#[test]
fn forced_operations_still_notify_rules() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let token = bound_token(&w);
    let rule = w.env.register(RecordingRule, ());
    client.add_rule(&w.owner, &rule);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    client.transferred(
        &token,
        &snapshot(&w.env, &alice, 100, 0),
        &snapshot(&w.env, &bob, 0, 0),
        &10,
        &TransferKind::Forced,
    );
    client.created(&token, &snapshot(&w.env, &bob, 0, 0), &10, &TransferKind::Forced);
    client.destroyed(&token, &snapshot(&w.env, &alice, 100, 0), &10, &TransferKind::Forced);

    let calls = w.env.as_contract(&rule, || RecordingRule::calls(w.env.clone()));
    assert_eq!(calls, 3);
}

#[test]
fn token_with_no_engine_configured_transfers_freely() {
    // Not applicable to the engine directly — `cmtat-token`'s own
    // `token_with_no_engine_configured_transfers_freely` in `rule_engine.rs`
    // pins the token-side behaviour. Here the equivalent property is that an
    // engine with **no rules registered** answers every gate `true` for a
    // bound token, matching "an issuer who has attached no rules restricts
    // nothing".
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let token = bound_token(&w);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    assert!(client.can_transfer(
        &token,
        &snapshot(&w.env, &alice, 100, 0),
        &snapshot(&w.env, &bob, 0, 0),
        &10,
        &TransferKind::Standard,
    ));
}

// ---------------------------------------------------------------------------
// Ordering and short-circuiting
// ---------------------------------------------------------------------------

#[test]
fn rules_are_consulted_in_registration_order() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let token = bound_token(&w);
    let recorder = w.env.register(RecordingRule, ());
    let reject = w.env.register(RejectRule, ());
    // Recorder first: it must be consulted before the rejection is reached.
    client.set_rules(&w.owner, &Vec::from_array(&w.env, [recorder.clone(), reject.clone()]));
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    let allowed = client.can_transfer(
        &token,
        &snapshot(&w.env, &alice, 100, 0),
        &snapshot(&w.env, &bob, 0, 0),
        &10,
        &TransferKind::Standard,
    );

    assert!(!allowed);
    let calls = w.env.as_contract(&recorder, || RecordingRule::calls(w.env.clone()));
    assert_eq!(calls, 1, "the first-registered rule must have been consulted");
}

#[test]
fn rules_short_circuit_on_the_first_rejection() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let token = bound_token(&w);
    let reject = w.env.register(RejectRule, ());
    let recorder = w.env.register(RecordingRule, ());
    // Reject first: the recorder must never be reached.
    client.set_rules(&w.owner, &Vec::from_array(&w.env, [reject.clone(), recorder.clone()]));
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    let allowed = client.can_transfer(
        &token,
        &snapshot(&w.env, &alice, 100, 0),
        &snapshot(&w.env, &bob, 0, 0),
        &10,
        &TransferKind::Standard,
    );

    assert!(!allowed);
    let calls = w.env.as_contract(&recorder, || RecordingRule::calls(w.env.clone()));
    assert_eq!(calls, 0, "a rule after a rejection must never be consulted");
}

// ---------------------------------------------------------------------------
// Rule management
// ---------------------------------------------------------------------------

#[test]
fn add_rule_beyond_max_rules_is_rejected() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    client.set_max_rules(&w.owner, &1);
    let first = w.env.register(AllowRule, ());
    client.add_rule(&w.owner, &first);
    let second = w.env.register(AllowRule, ());

    assert_eq!(client.try_add_rule(&w.owner, &second), Err(Ok(Error::MaxRulesExceeded)));
}

/// Which error a full engine reports when the rule is *also* a duplicate.
///
/// The reference checks the cap in `addRule` and only then delegates to
/// `_addRule` -> `_checkRule` for the duplicate test, so the cap wins. Error
/// identity is behaviour here — the ported reference suite asserts on it.
#[test]
fn add_rule_at_the_cap_reports_the_cap_not_the_duplicate() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    client.set_max_rules(&w.owner, &1);
    let only = w.env.register(AllowRule, ());
    client.add_rule(&w.owner, &only);

    // Full AND already registered: the reference answers MaxRulesExceeded.
    assert_eq!(client.try_add_rule(&w.owner, &only), Err(Ok(Error::MaxRulesExceeded)));

    // Below the cap, the duplicate check still fires — so the cap-first order
    // does not simply mask it.
    client.set_max_rules(&w.owner, &5);
    assert_eq!(client.try_add_rule(&w.owner, &only), Err(Ok(Error::RuleAlreadyExists)));
}

#[test]
fn set_max_rules_below_current_count_is_rejected() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let a = w.env.register(AllowRule, ());
    let b = w.env.register(AllowRule, ());
    client.set_rules(&w.owner, &Vec::from_array(&w.env, [a, b]));

    assert_eq!(client.try_set_max_rules(&w.owner, &1), Err(Ok(Error::MaxRulesBelowCurrentCount)));
}

#[test]
fn set_max_rules_zero_is_rejected() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    assert_eq!(client.try_set_max_rules(&w.owner, &0), Err(Ok(Error::MaxRulesZeroNotAllowed)));
}

#[test]
fn set_rules_with_an_empty_list_is_rejected() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    assert_eq!(client.try_set_rules(&w.owner, &Vec::new(&w.env)), Err(Ok(Error::EmptyRuleList)));
}

#[test]
fn clear_rules_is_the_explicit_way_to_empty_the_list() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let rule = w.env.register(AllowRule, ());
    client.add_rule(&w.owner, &rule);

    client.clear_rules(&w.owner);

    assert_eq!(client.rules_count(), 0);
}

#[test]
fn duplicate_rule_is_rejected() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let rule = w.env.register(AllowRule, ());
    client.add_rule(&w.owner, &rule);

    assert_eq!(client.try_add_rule(&w.owner, &rule), Err(Ok(Error::RuleAlreadyExists)));
}

#[test]
fn duplicate_rule_within_a_set_rules_batch_is_rejected() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let rule = w.env.register(AllowRule, ());

    assert_eq!(
        client.try_set_rules(&w.owner, &Vec::from_array(&w.env, [rule.clone(), rule])),
        Err(Ok(Error::RuleAlreadyExists))
    );
}

#[test]
fn remove_rule_rejects_a_rule_that_is_not_registered() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let rule = w.env.register(AllowRule, ());
    assert_eq!(client.try_remove_rule(&w.owner, &rule), Err(Ok(Error::RuleNotFound)));
}

// ---------------------------------------------------------------------------
// A candidate rule must at least be a deployed contract
// ---------------------------------------------------------------------------
//
// What these pin, and what the failure looks like without them. If an address
// with no contract at it could be registered, the *next* gated operation on
// *every* bound token would fail with `Error(Context, InvalidAction)` — a bare
// host abort, identical to the one a contract without a `can_transfer`
// produces, carrying no contract error code and naming neither the engine nor
// the rule. See `registry::require_deployed_contract` for why the check stops
// where it does.

#[test]
fn add_rule_rejects_an_address_with_nothing_deployed_at_it() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let not_a_contract = Address::generate(&w.env);

    assert_eq!(client.try_add_rule(&w.owner, &not_a_contract), Err(Ok(Error::RuleNotAContract)));
    assert_eq!(client.rules_count(), 0);
}

// A Stellar Asset Contract *is* deployed and *is* callable, so nothing short
// of asking its executable type distinguishes it from a rule. It is a
// plausible paste — an issuer's own asset address sits next to the rule
// addresses in the same runbook.
#[test]
fn add_rule_rejects_a_stellar_asset_contract() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let admin = Address::generate(&w.env);
    let sac = w.env.register_stellar_asset_contract_v2(admin).address();

    assert_eq!(client.try_add_rule(&w.owner, &sac), Err(Ok(Error::RuleNotAContract)));
    assert_eq!(client.rules_count(), 0);
}

#[test]
fn set_rules_rejects_a_batch_naming_an_address_with_nothing_deployed_at_it() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let existing = w.env.register(AllowRule, ());
    client.add_rule(&w.owner, &existing);
    let good = w.env.register(AllowRule, ());
    let bad = Address::generate(&w.env);

    assert_eq!(
        client.try_set_rules(&w.owner, &Vec::from_array(&w.env, [good, bad])),
        Err(Ok(Error::RuleNotAContract))
    );
    // Rejected up front: the existing list is untouched, so a bad batch cannot
    // clear a working configuration on its way to failing.
    assert_eq!(client.rules(), Vec::from_array(&w.env, [existing]));
}

// The honest limit of the check, pinned so that nobody later reads
// `RuleNotAContract` as "the engine validates rules". `NotARule` is a deployed
// contract with no `can_transfer` at all, and it registers cleanly — Soroban
// has no way to ask (D-34). Registration is where the *address* is checked;
// whether it answers the interface is still the operator's to verify.
#[test]
fn a_deployed_contract_that_is_not_a_rule_is_still_accepted() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let not_a_rule = w.env.register(NotARule, ());

    client.add_rule(&w.owner, &not_a_rule);

    assert_eq!(client.rules_count(), 1);
}

// And the check must not have become a behavioural probe by the back door.
// `TrapRule` panics in every function including the gates, and it still
// registers — `hooks.rs` documents that a trapping rule is registerable and
// that `remove_rule` is the escape hatch, and the two tests below this one
// depend on it.
#[test]
fn a_rule_whose_gate_traps_is_still_accepted() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let trap = w.env.register(TrapRule, ());

    client.add_rule(&w.owner, &trap);

    assert_eq!(client.rules_count(), 1);
}

// ---------------------------------------------------------------------------
// Trap resilience — a trapping rule aborts the call it's consulted in, but
// does not wedge management
// ---------------------------------------------------------------------------

#[test]
#[should_panic]
fn a_trapping_rule_aborts_the_operation() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let token = bound_token(&w);
    let trap = w.env.register(TrapRule, ());
    client.add_rule(&w.owner, &trap);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    // Aborts rather than returning `false` — a trap propagates.
    client.can_transfer(
        &token,
        &snapshot(&w.env, &alice, 100, 0),
        &snapshot(&w.env, &bob, 0, 0),
        &10,
        &TransferKind::Standard,
    );
}

#[test]
fn remove_rule_works_while_a_trapping_rule_is_registered() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let trap = w.env.register(TrapRule, ());
    let allow = w.env.register(AllowRule, ());
    client.set_rules(&w.owner, &Vec::from_array(&w.env, [trap.clone(), allow.clone()]));

    // `remove_rule` never consults the registered rules — only the stored
    // address list — so it must succeed even while `TrapRule` is registered
    // and would abort any gate/notify call.
    client.remove_rule(&w.owner, &trap);

    assert_eq!(client.rules(), Vec::from_array(&w.env, [allow]));
    assert!(!client.contains_rule(&trap));
}

// ---------------------------------------------------------------------------
// Authorisation — every privileged entry point, both "wrong role" and
// "no `require_auth`" failure modes. Mirrors
// `cmtat-token/tests/scaffold.rs`'s own block and its two named traps:
// an "outsider holds nothing" test alone proves "no role -> denied", never
// "wrong role -> denied"; pair each with a holder of a *different* role.
// ADMIN satisfies every check here too, so an admin-held test proves nothing
// about the specific role either.
// ---------------------------------------------------------------------------

// The ADMIN fallback in `cmtat_types::auth::has_role`, which every contract in
// the suite pins.
//
// It is the reference's own semantic (`AccessControlModule.sol` treats
// `DEFAULT_ADMIN_ROLE` as holding every role) and CMTA's equivalency ID 31
// states it explicitly, so an engine that lost it would be a silent divergence
// — and an issuer who granted only `ADMIN` would find `add_rule` refused.
#[test]
fn an_admin_holds_every_role_without_a_separate_grant() {
    let w = deploy(true);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let admin = Address::generate(&w.env);
    grant(&w, &admin, roles::ADMIN);
    let rule = w.env.register(AllowRule, ());

    // Gated on RULES_MANAGER, which this account was never granted.
    client.add_rule(&admin, &rule);
    assert!(client.contains_rule(&rule));

    // And an account holding neither is still refused, so the rule widens
    // admin rather than opening the gate to everyone.
    let outsider = Address::generate(&w.env);
    let other = w.env.register(AllowRule, ());
    assert_eq!(client.try_add_rule(&outsider, &other), Err(Ok(Error::Unauthorised)));
}

#[test]
fn bind_token_rejects_a_caller_holding_an_unrelated_role() {
    let w = deploy(true);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::RULES_MANAGER); // a real role, just the wrong one
    let token = Address::generate(&w.env);

    assert_eq!(client.try_bind_token(&caller, &token), Err(Ok(Error::Unauthorised)));
}

#[test]
fn bind_token_succeeds_for_the_correct_role() {
    let w = deploy(true);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::COMPLIANCE_MANAGER);
    let token = Address::generate(&w.env);

    client.bind_token(&caller, &token);
    assert!(client.is_token_bound(&token));
}

#[test]
fn add_rule_rejects_a_caller_holding_an_unrelated_role() {
    let w = deploy(true);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::COMPLIANCE_MANAGER);
    let rule = w.env.register(AllowRule, ());

    assert_eq!(client.try_add_rule(&caller, &rule), Err(Ok(Error::Unauthorised)));
}

#[test]
fn set_max_rules_rejects_a_caller_holding_only_the_rules_manager_role() {
    let w = deploy(true);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let caller = Address::generate(&w.env);
    // Deliberately the sibling role, not the one this entry point needs: the
    // cap is `ADMIN`-gated, so holding `RULES_MANAGER` is not enough, which is
    // what keeps the cap a control on the rules manager.
    grant(&w, &caller, roles::RULES_MANAGER);

    assert_eq!(client.try_set_max_rules(&caller, &5), Err(Ok(Error::Unauthorised)));
}

macro_rules! auth_required_test {
    ($name:ident, $call:expr) => {
        #[test]
        fn $name() {
            let w = deploy(false);
            let client = RuleEngineContractClient::new(&w.env, &w.engine);
            w.env.set_auths(&[]);
            let result = $call(&w, &client);
            assert!(
                matches!(result, Err(Err(_))),
                "expected an authorisation failure; got {:?}",
                result
            );
        }
    };
}

auth_required_test!(
    bind_token_requires_the_callers_authorisation,
    |w: &World, c: &RuleEngineContractClient| {
        let token = Address::generate(&w.env);
        c.try_bind_token(&w.owner, &token)
    }
);

// Not written via `auth_required_test!`: unbinding needs a token bound
// *first*, which itself needs authorisation mocked — the macro disables
// mocking before invoking its closure, so binding has to happen outside it.
#[test]
fn unbind_token_requires_the_callers_authorisation() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let token = bound_token(&w);
    w.env.set_auths(&[]);
    let result = client.try_unbind_token(&w.owner, &token);
    assert!(matches!(result, Err(Err(_))), "expected an authorisation failure; got {:?}", result);
}

auth_required_test!(
    add_rule_requires_the_callers_authorisation,
    |w: &World, c: &RuleEngineContractClient| {
        let rule = w.env.register(AllowRule, ());
        c.try_add_rule(&w.owner, &rule)
    }
);

auth_required_test!(
    remove_rule_requires_the_callers_authorisation,
    |w: &World, c: &RuleEngineContractClient| {
        let rule = w.env.register(AllowRule, ());
        w.env.set_auths(&[]);
        // Not registered — the auth check runs before the lookup, so this still
        // proves the property regardless.
        c.try_remove_rule(&w.owner, &rule)
    }
);

auth_required_test!(
    set_rules_requires_the_callers_authorisation,
    |w: &World, c: &RuleEngineContractClient| {
        let rule = w.env.register(AllowRule, ());
        c.try_set_rules(&w.owner, &Vec::from_array(&w.env, [rule]))
    }
);

auth_required_test!(
    clear_rules_requires_the_callers_authorisation,
    |w: &World, c: &RuleEngineContractClient| { c.try_clear_rules(&w.owner) }
);

auth_required_test!(
    set_max_rules_requires_the_callers_authorisation,
    |w: &World, c: &RuleEngineContractClient| { c.try_set_max_rules(&w.owner, &5) }
);

auth_required_test!(
    transfer_ownership_requires_the_callers_authorisation,
    |w: &World, c: &RuleEngineContractClient| {
        let alice = Address::generate(&w.env);
        c.try_transfer_ownership(&w.owner, &alice, &(c.env.ledger().sequence() + 1_000))
    }
);

auth_required_test!(
    set_role_provider_requires_the_callers_authorisation,
    |w: &World, c: &RuleEngineContractClient| { c.try_set_role_provider(&w.owner, &None) }
);

#[test]
fn accept_ownership_requires_the_callers_authorisation() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let alice = Address::generate(&w.env);
    client.transfer_ownership(&w.owner, &alice, &(client.env.ledger().sequence() + 1_000));
    w.env.set_auths(&[]);
    let result = client.try_accept_ownership(&alice);
    assert!(matches!(result, Err(Err(_))), "expected an authorisation failure; got {:?}", result);
}

// ---------------------------------------------------------------------------
// Notify hooks: each requires the token's authorisation. The tests below fail
// if a hook's `token.require_auth()` is removed.
// ---------------------------------------------------------------------------

#[test]
fn transferred_requires_the_tokens_authorisation() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let token = bound_token(&w);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    w.env.set_auths(&[]);
    let result = client.try_transferred(
        &token,
        &snapshot(&w.env, &alice, 100, 0),
        &snapshot(&w.env, &bob, 0, 0),
        &10,
        &TransferKind::Standard,
    );
    assert_void_auth_required!(result);
}

#[test]
fn created_and_destroyed_also_require_the_tokens_authorisation() {
    let w = deploy(false);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let token = bound_token(&w);
    let alice = Address::generate(&w.env);

    w.env.set_auths(&[]);
    let created_result =
        client.try_created(&token, &snapshot(&w.env, &alice, 0, 0), &10, &TransferKind::Standard);
    assert_void_auth_required!(created_result);

    let destroyed_result = client.try_destroyed(
        &token,
        &snapshot(&w.env, &alice, 100, 0),
        &10,
        &TransferKind::Standard,
    );
    assert_void_auth_required!(destroyed_result);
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
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let manager = Address::generate(&w.env);
    grant(&w, &manager, roles::RULES_MANAGER);
    let rule = w.env.register(AllowRule, ());

    // Only the owner authorises. `manager` holds the role, so the role check
    // passes — the call must still fail, because `manager`'s own
    // authorisation was never obtained.
    let refused = client
        .mock_auths(&[MockAuth {
            address: &w.owner,
            invoke: &MockAuthInvoke {
                contract: &w.engine,
                fn_name: "add_rule",
                args: (manager.clone(), rule.clone()).into_val(&w.env),
                sub_invokes: &[],
            },
        }])
        .try_add_rule(&manager, &rule);
    assert!(
        matches!(refused, Err(Err(_))),
        "authorising only the owner must not permit a call made by the manager; got {:?}",
        refused
    );

    // Only the caller authorises: must succeed.
    client
        .mock_auths(&[MockAuth {
            address: &manager,
            invoke: &MockAuthInvoke {
                contract: &w.engine,
                fn_name: "add_rule",
                args: (manager.clone(), rule.clone()).into_val(&w.env),
                sub_invokes: &[],
            },
        }])
        .add_rule(&manager, &rule);
    assert!(client.contains_rule(&rule));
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
    let client = RuleEngineContractClient::new(&w.env, &w.engine);
    let outsider = Address::generate(&w.env);
    let rule = w.env.register(AllowRule, ());

    let refused = client.mock_auths(&[]).try_add_rule(&outsider, &rule);
    assert!(
        matches!(refused, Err(Err(_))),
        "expected an authorisation failure; Err(Ok(Unauthorised)) would mean the role check ran \
         first and leaked role membership to an unauthenticated caller. Got {:?}",
        refused
    );
}

// The ADMIN short-circuit **order** — specific role first, then `ADMIN`.
//
// The order must not change. Both orders return the same
// boolean for every input, so every other assertion in this file passes
// either way. The only observable is the number of cross-contract
// calls to the role provider, which is exactly what the order is chosen for
// (equivalency ID 31's semantic is satisfied by both; the cost is not).
//
// Reversing it would charge two calls to the common case — an operator
// exercising the role they actually hold — and one to a bare admin, which is
// the trade backwards.
#[test]
fn has_role_queries_the_specific_role_before_admin() {
    let w = deploy(true);
    let client = RuleEngineContractClient::new(&w.env, &w.engine);

    // A holder of the role being checked: one query, the specific role, hit.
    // Reversed, this would cost two.
    let manager = Address::generate(&w.env);
    grant(&w, &manager, roles::RULES_MANAGER);
    let rule = w.env.register(AllowRule, ());
    let calls = provider_calls_during(&w, || client.add_rule(&manager, &rule));
    assert_eq!(calls, 1, "a holder of the specific role must cost one provider query");

    // A bare admin: two queries — specific role missed, then ADMIN.
    // Reversed, this would cost one.
    let admin = Address::generate(&w.env);
    grant(&w, &admin, roles::ADMIN);
    let rule2 = w.env.register(AllowRule, ());
    let calls = provider_calls_during(&w, || client.add_rule(&admin, &rule2));
    assert_eq!(calls, 2, "an admin without an explicit grant must cost two provider queries");

    // Deliberately not covered: the `role_id != ADMIN` guard, which stops an
    // ADMIN-gated check asking the same question twice. It is observable only
    // when the check *fails* — on success the `||` short-circuits on the first
    // query either way — and a failed invocation rolls back the counter's own
    // storage write along with everything else. It is a cost optimisation on a
    // rejected call, with no effect on the answer; left unpinned knowingly
    // rather than pinned by a test that cannot see it.
}
