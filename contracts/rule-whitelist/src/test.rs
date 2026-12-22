//! Unit tests, plus the ported `CMTA/Rules` `RuleWhitelist` suite.
//!
//! Harness mirrors `rule-engine/src/test.rs`'s `World`/`deploy`/`grant` shape.

#![cfg(test)]

use soroban_sdk::{
    contract, contractimpl,
    testutils::{Address as _, MockAuth, MockAuthInvoke},
    Address, Env, IntoVal, Vec,
};

use cmtat_types::{roles, AccountSnapshot, TransferKind};

use crate::errors::Error;
use crate::{RuleWhitelistContract, RuleWhitelistContractClient};

// ---------------------------------------------------------------------------
// Role provider mock, matching `rule-engine`'s own copy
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
    let rule = env.register(RuleWhitelistContract, (owner.clone(), provider.clone()));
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

fn accounts(env: &Env, addrs: &[&Address]) -> Vec<Address> {
    let mut v = Vec::new(env);
    for a in addrs {
        v.push_back((*a).clone());
    }
    v
}

/// Assert that a `try_*` call on a `()`-returning entry point (the notify
/// hooks: `transferred`/`created`/`destroyed`) failed for want of the
/// executor's authorisation, not for a contract-level reason such as
/// [`Error::ExecutorNotSet`].
///
/// Mirrors `rule-engine/src/test.rs`'s `assert_void_auth_required!` exactly,
/// and exists for the same reason stated there: since these hooks return no
/// `Result`, *every* failure — an auth failure and a `panic_with_error!` —
/// surfaces as `Err(Ok(soroban_sdk::Error))`, so the distinguishing signal is
/// the wrapped error's type, not the outer shape.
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
fn constructor_sets_owner_and_defaults() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    assert!(client.allow_mint());
    assert!(client.allow_burn());
    let alice = Address::generate(&w.env);
    assert!(!client.is_whitelisted(&alice));
}

// ===========================================================================
// Whitelist management — both authorisation paths
// ===========================================================================

#[test]
fn add_to_whitelist_works_with_owner_only_authority() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);

    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice]));
    assert!(client.is_whitelisted(&alice));
}

#[test]
fn add_to_whitelist_works_with_a_role_provider() {
    let w = deploy(true);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let admin = Address::generate(&w.env);
    grant(&w, &admin, roles::WHITELIST_ADD);
    let alice = Address::generate(&w.env);

    client.add_to_whitelist(&admin, &accounts(&w.env, &[&alice]));
    assert!(client.is_whitelisted(&alice));
}

/// An outsider who holds no role at all proves only "no role -> denied".
#[test]
fn add_to_whitelist_rejects_an_outsider() {
    let w = deploy(true);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let outsider = Address::generate(&w.env);
    let alice = Address::generate(&w.env);

    assert_eq!(
        client.try_add_to_whitelist(&outsider, &accounts(&w.env, &[&alice])),
        Err(Ok(Error::Unauthorised))
    );
}

/// A holder of a *different* real role proves "wrong role -> denied", which
/// the outsider test above cannot.
#[test]
fn add_to_whitelist_rejects_a_caller_holding_an_unrelated_role() {
    let w = deploy(true);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::RULES_MANAGER); // a real role, just the wrong one
    let alice = Address::generate(&w.env);

    assert_eq!(
        client.try_add_to_whitelist(&caller, &accounts(&w.env, &[&alice])),
        Err(Ok(Error::Unauthorised))
    );
}

// The admin role satisfies every check, including this one — an admin-held
// test alone would prove nothing about `WHITELIST_ADD` specifically, which
// is why it is not the only positive test above.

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
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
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
fn unbind_executor_rejects_a_whitelist_role_holder() {
    let w = deploy(true);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let binder = Address::generate(&w.env);
    let lister = Address::generate(&w.env);
    grant(&w, &binder, roles::COMPLIANCE_MANAGER);
    grant(&w, &lister, roles::WHITELIST_ADD);
    let executor = Address::generate(&w.env);
    client.bind_executor(&binder, &executor);

    assert_eq!(client.try_unbind_executor(&lister), Err(Ok(Error::Unauthorised)));
}

/// Positive path for the remove role, and it is load-bearing.
///
/// Without it, moving `remove_from_whitelist` onto a different role is
/// invisible: every negative test grants some *other* role and asserts denial,
/// which still holds when the gate changes. Only a holder of exactly this role
/// succeeding pins which role the gate reads.
#[test]
fn remove_from_whitelist_succeeds_for_the_remove_role() {
    let w = deploy(true);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let remover = Address::generate(&w.env);
    grant(&w, &remover, roles::WHITELIST_REMOVE);
    let alice = Address::generate(&w.env);
    // With a provider configured the owner holds no roles, so the
    // set-up add needs its own grant rather than riding on ownership.
    let onboarder = Address::generate(&w.env);
    grant(&w, &onboarder, roles::WHITELIST_ADD);
    client.add_to_whitelist(&onboarder, &accounts(&w.env, &[&alice]));

    client.remove_from_whitelist(&remover, &accounts(&w.env, &[&alice]));
    assert!(!client.is_whitelisted(&alice));
}

/// Pins the flags to `ADMIN` **specifically**.
///
/// The positive admin test below cannot do this on its own: `ADMIN` satisfies
/// every role check, so it passes whichever role the gate names. Only a
/// holder of some *other* role being refused shows which gate is actually
/// read.
#[test]
fn a_whitelist_admin_grant_cannot_change_the_mint_and_burn_flags() {
    let w = deploy(true);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::WHITELIST_ADMIN);

    assert_eq!(client.try_set_allow_mint(&caller, &false), Err(Ok(Error::Unauthorised)));
    assert_eq!(client.try_set_allow_burn(&caller, &false), Err(Ok(Error::Unauthorised)));
}

/// Positive path for the mint/burn flags, same reasoning: this is what pins
/// them to `ADMIN` rather than to whichever role happens to be checked.
#[test]
fn the_mint_and_burn_flags_succeed_for_the_admin_role() {
    let w = deploy(true);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let admin = Address::generate(&w.env);
    grant(&w, &admin, roles::ADMIN);

    client.set_allow_mint(&admin, &false);
    client.set_allow_burn(&admin, &false);
    assert!(!client.allow_mint());
    assert!(!client.allow_burn());
}

/// The whole point of splitting the roles: a grant that authorises onboarding
/// must not authorise offboarding.
///
/// The reference separates `ADDRESS_LIST_ADD_ROLE` from
/// `ADDRESS_LIST_REMOVE_ROLE` so an issuer can delegate the first — to a KYC
/// provider, say — without the second. This is the test that catches the two
/// collapsing onto one role.
#[test]
fn an_add_only_grant_cannot_remove_from_the_whitelist() {
    let w = deploy(true);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let onboarder = Address::generate(&w.env);
    grant(&w, &onboarder, roles::WHITELIST_ADD);
    let alice = Address::generate(&w.env);

    client.add_to_whitelist(&onboarder, &accounts(&w.env, &[&alice]));
    assert!(client.is_whitelisted(&alice));

    assert_eq!(
        client.try_remove_from_whitelist(&onboarder, &accounts(&w.env, &[&alice])),
        Err(Ok(Error::Unauthorised)),
        "an onboarding grant must not confer removal"
    );
    assert!(client.is_whitelisted(&alice));
}

/// ...and the converse, so neither role is silently a superset of the other.
#[test]
fn a_remove_only_grant_cannot_add_to_the_whitelist() {
    let w = deploy(true);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let remover = Address::generate(&w.env);
    grant(&w, &remover, roles::WHITELIST_REMOVE);
    let alice = Address::generate(&w.env);

    assert_eq!(
        client.try_add_to_whitelist(&remover, &accounts(&w.env, &[&alice])),
        Err(Ok(Error::Unauthorised))
    );
}

/// The mint/burn flags are issuance policy, not list membership — `ADMIN`
/// only, matching `RuleWhitelist._authorizeMintBurnManager`.
#[test]
fn a_whitelist_grant_cannot_change_the_mint_and_burn_flags() {
    let w = deploy(true);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let lister = Address::generate(&w.env);
    grant(&w, &lister, roles::WHITELIST_ADD);
    grant(&w, &lister, roles::WHITELIST_REMOVE);

    assert_eq!(client.try_set_allow_mint(&lister, &false), Err(Ok(Error::Unauthorised)));
    assert_eq!(client.try_set_allow_burn(&lister, &false), Err(Ok(Error::Unauthorised)));
    assert!(client.allow_mint());
    assert!(client.allow_burn());
}

#[test]
fn add_to_whitelist_succeeds_for_the_admin_role() {
    let w = deploy(true);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let admin = Address::generate(&w.env);
    grant(&w, &admin, roles::ADMIN);
    let alice = Address::generate(&w.env);

    client.add_to_whitelist(&admin, &accounts(&w.env, &[&alice]));
    assert!(client.is_whitelisted(&alice));
}

#[test]
fn remove_from_whitelist_works_with_owner_only_authority() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice]));

    client.remove_from_whitelist(&w.owner, &accounts(&w.env, &[&alice]));
    assert!(!client.is_whitelisted(&alice));
}

#[test]
fn remove_from_whitelist_rejects_a_caller_holding_an_unrelated_role() {
    let w = deploy(true);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::RULES_MANAGER);
    let alice = Address::generate(&w.env);

    assert_eq!(
        client.try_remove_from_whitelist(&caller, &accounts(&w.env, &[&alice])),
        Err(Ok(Error::Unauthorised))
    );
}

#[test]
fn add_to_whitelist_requires_the_callers_authorisation() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    w.env.set_auths(&[]);

    let result = client.try_add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice]));
    assert!(matches!(result, Err(Err(_))), "expected an authorisation failure; got {:?}", result);
}

// ===========================================================================
// Mint/burn permission flags — both settings
// ===========================================================================

/// Mint screens the **recipient**, and this is the only test that proves it.
///
/// Every other `can_create` assertion uses an already-whitelisted recipient,
/// and its only `false` results come from `allow_mint = false`, so without
/// this test deleting `storage::is_whitelisted(&e, &to.address)` from
/// `can_create` would leave the workspace green — and an issuer relying on
/// this rule for "only whitelisted investors may hold" would have that
/// unenforced on issuance.
#[test]
fn can_create_rejects_a_recipient_who_is_not_whitelisted() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let stranger = Address::generate(&w.env);
    let token = Address::generate(&w.env);

    // Minting is permitted by default, so a rejection here can only come from
    // the recipient screen.
    assert!(client.allow_mint());
    assert!(!client.can_create(&token, &snapshot(&stranger, 0, 0), &10, &TransferKind::Standard));

    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&stranger]));
    assert!(client.can_create(&token, &snapshot(&stranger, 0, 0), &10, &TransferKind::Standard));
}

/// The burn mirror: burn screens the **sender**, on the same reasoning.
#[test]
fn can_destroy_rejects_a_sender_who_is_not_whitelisted() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let stranger = Address::generate(&w.env);
    let token = Address::generate(&w.env);

    assert!(client.allow_burn());
    assert!(!client.can_destroy(
        &token,
        &snapshot(&stranger, 100, 0),
        &10,
        &TransferKind::Standard
    ));

    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&stranger]));
    assert!(client.can_destroy(&token, &snapshot(&stranger, 100, 0), &10, &TransferKind::Standard));
}

#[test]
fn set_allow_mint_toggles_the_mint_gate() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice]));
    assert!(client.can_create(&token, &snapshot(&alice, 0, 0), &10, &TransferKind::Standard));

    client.set_allow_mint(&w.owner, &false);
    assert!(!client.allow_mint());
    assert!(!client.can_create(&token, &snapshot(&alice, 0, 0), &10, &TransferKind::Standard));
}

#[test]
fn set_allow_burn_toggles_the_burn_gate() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice]));

    client.set_allow_burn(&w.owner, &false);
    assert!(!client.allow_burn());
    assert!(!client.can_destroy(&token, &snapshot(&alice, 100, 0), &10, &TransferKind::Standard));
}

#[test]
fn allow_mint_and_allow_burn_are_independently_settable() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);

    client.set_allow_mint(&w.owner, &false);
    assert!(!client.allow_mint());
    assert!(client.allow_burn(), "burn must be unaffected by closing mint");
}

/// Fails if `set_allow_mint` stops calling `auth::require_role`.
#[test]
fn set_allow_mint_rejects_a_caller_holding_an_unrelated_role() {
    let w = deploy(true);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::RULES_MANAGER); // a real role, just the wrong one

    assert_eq!(client.try_set_allow_mint(&caller, &false), Err(Ok(Error::Unauthorised)));
}

/// Fails if `set_allow_burn` stops calling `auth::require_role`.
#[test]
fn set_allow_burn_rejects_a_caller_holding_an_unrelated_role() {
    let w = deploy(true);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::RULES_MANAGER);

    assert_eq!(client.try_set_allow_burn(&caller, &false), Err(Ok(Error::Unauthorised)));
}

// ===========================================================================
// The `Rule` gate — both parties, mint-only, burn-only
// ===========================================================================

#[test]
fn can_transfer_requires_both_parties_whitelisted() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice]));

    // Only `alice` is whitelisted; `bob` is not.
    assert!(!client.can_transfer(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    ));

    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&bob]));
    assert!(client.can_transfer(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    ));
}

/// Fails if `can_transfer` stops checking `is_whitelisted(to)`: `from` alone
/// is not enough.
#[test]
fn can_transfer_rejects_a_non_whitelisted_recipient_even_when_sender_is_listed() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice]));

    assert!(!client.can_transfer(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    ));
}

// ===========================================================================
// Notify hooks never reject
// ===========================================================================

/// `transferred`/`created`/`destroyed` return `()` — there is nothing to
/// assert but that the call returns at all rather than trapping, including
/// under conditions where the corresponding gate would answer `false`.
#[test]
fn notify_hooks_never_reject_even_when_the_gate_would() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env); // never whitelisted
    let bob = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    let executor = Address::generate(&w.env);
    client.set_allow_mint(&w.owner, &false);
    client.set_allow_burn(&w.owner, &false);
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
// Without this binding, `transferred`/`created`/`destroyed` would be public,
// unauthenticated entry points: any address could call them directly,
// bypassing the rule engine entirely. Harmless for this particular rule only
// because its notify hooks are stateless no-ops (module doc comment) — see
// `rule-conditional-transfer/src/test.rs` for the sibling crate where the
// same gap is a griefing vector.

#[test]
fn bind_executor_rejects_a_second_binding() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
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
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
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
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);

    assert_eq!(client.try_unbind_executor(&w.owner), Err(Ok(Error::ExecutorNotSet)));
}

#[test]
fn bind_executor_works_with_a_role_provider() {
    let w = deploy(true);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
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
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let outsider = Address::generate(&w.env);
    let executor = Address::generate(&w.env);

    assert_eq!(client.try_bind_executor(&outsider, &executor), Err(Ok(Error::Unauthorised)));
}

/// A holder of a *different* real role proves "wrong role -> denied", which
/// the outsider test above cannot.
#[test]
fn bind_executor_rejects_a_caller_holding_an_unrelated_role() {
    let w = deploy(true);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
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
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let admin = Address::generate(&w.env);
    grant(&w, &admin, roles::ADMIN);
    let executor = Address::generate(&w.env);

    client.bind_executor(&admin, &executor);
    assert_eq!(client.executor(), Some(executor));
}

#[test]
fn unbind_executor_rejects_a_caller_holding_an_unrelated_role() {
    let w = deploy(true);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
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
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let executor = Address::generate(&w.env);
    w.env.set_auths(&[]);

    let result = client.try_bind_executor(&w.owner, &executor);
    assert!(matches!(result, Err(Err(_))), "expected an authorisation failure; got {:?}", result);
}

// ---------------------------------------------------------------------------
// Each notify hook: rejects a non-executor caller, succeeds for the bound
// executor, fails with `ExecutorNotSet` when none is bound.
// ---------------------------------------------------------------------------

/// A caller that is not the bound executor — including a direct,
/// unauthorised call attempting to impersonate `transferred`'s notify path —
/// must be rejected. `set_auths(&[])` withdraws the mocked authorisation
/// entirely, so `executor.require_auth()` has nothing to succeed against;
/// this is what "not the bound executor" looks like in a `mock_all_auths`
/// harness, since no real signature exists to forge one way or the other.
#[test]
fn transferred_rejects_a_caller_that_is_not_the_bound_executor() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let executor = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let token = Address::generate(&w.env);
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
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let executor = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    client.bind_executor(&w.owner, &executor);
    w.env.set_auths(&[]);

    let result = client.try_created(&token, &snapshot(&alice, 0, 0), &10, &TransferKind::Standard);
    assert_void_auth_required!(result);
}

#[test]
fn destroyed_rejects_a_caller_that_is_not_the_bound_executor() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let executor = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    client.bind_executor(&w.owner, &executor);
    w.env.set_auths(&[]);

    let result =
        client.try_destroyed(&token, &snapshot(&alice, 100, 0), &10, &TransferKind::Standard);
    assert_void_auth_required!(result);
}

#[test]
fn transferred_succeeds_for_the_bound_executor() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let executor = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let token = Address::generate(&w.env);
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
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let executor = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    client.bind_executor(&w.owner, &executor);

    client.created(&token, &snapshot(&alice, 0, 0), &10, &TransferKind::Standard);
}

#[test]
fn destroyed_succeeds_for_the_bound_executor() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let executor = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    client.bind_executor(&w.owner, &executor);

    client.destroyed(&token, &snapshot(&alice, 100, 0), &10, &TransferKind::Standard);
}

#[test]
fn transferred_fails_with_executor_not_set_when_none_is_bound() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let token = Address::generate(&w.env);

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
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    let token = Address::generate(&w.env);

    assert_eq!(
        client.try_created(&token, &snapshot(&alice, 0, 0), &10, &TransferKind::Standard),
        Err(Ok(soroban_sdk::Error::from_contract_error(Error::ExecutorNotSet as u32)))
    );
}

#[test]
fn destroyed_fails_with_executor_not_set_when_none_is_bound() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    let token = Address::generate(&w.env);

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
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice, &bob]));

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
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let executor = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    client.bind_executor(&w.owner, &executor);
    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice, &bob]));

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

// ===========================================================================
// Ported from `CMTA/Rules` `test/RuleWhitelist/` at commit `283efe7` (v0.6.0).
// MPL-2.0. https://github.com/CMTA/Rules
//
// One Rust test per reference `test*` name — even
// where the reference's own distinction has nothing left to port, so a
// `#[ignore]`d stub still registers the name.
//
// `testDetectTransferRestrictionFrom/To/Ok` also reveal a structural
// property worth recording here: the reference's `transferred` REVERTS when
// the restriction check fails (`RuleWhitelist_InvalidTransfer` /
// `_InvalidTransferFrom`) — i.e. it rejects from inside the notify hook. That
// is exactly the shape D-24 says to rewrite, not translate: here rejection is
// `can_transfer` returning `false`, and `transferred` never reverts.
// ===========================================================================

/// Ported: `testReturnFalseIfAddressNotWhitelisted`.
#[test]
fn ref_return_false_if_address_not_whitelisted() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let carol = Address::generate(&w.env);
    assert!(!client.is_whitelisted(&alice));
    assert!(!client.is_whitelisted(&bob));
    assert!(!client.is_whitelisted(&carol));
}

/// Ported: `testAddressIsIndicatedAsWhitelisted`.
#[test]
fn ref_address_is_indicated_as_whitelisted() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    assert!(!client.is_whitelisted(&alice));

    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice]));
    assert!(client.is_whitelisted(&alice));
}

/// Ported: `testAllowMintBurnConstructorSetsFlagsAndDoesNotListZeroAddress`.
/// The zero-address half has no counterpart — Soroban has no zero address to
/// list or to assert absent.
#[test]
fn ref_allow_mint_burn_constructor_sets_flags_and_does_not_list_zero_address() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    assert!(client.allow_mint());
    assert!(client.allow_burn());
}

/// Ported: `testMintBurnDisabledReturnsDedicatedCodes`, adapted to this
/// port's boolean gate rather than a restriction code.
#[test]
fn ref_mint_burn_disabled_returns_dedicated_codes() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice]));
    client.set_allow_mint(&w.owner, &false);
    client.set_allow_burn(&w.owner, &false);

    assert!(!client.allow_mint());
    assert!(!client.allow_burn());
    assert!(!client.can_create(&token, &snapshot(&alice, 0, 0), &10, &TransferKind::Standard));
    assert!(!client.can_destroy(&token, &snapshot(&alice, 100, 0), &10, &TransferKind::Standard));
}

/// Ported: `testAllowMintAndAllowBurnAreIndependentlySettable`.
#[test]
fn ref_allow_mint_and_allow_burn_are_independently_settable() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice]));

    client.set_allow_mint(&w.owner, &false);
    assert!(!client.allow_mint());
    assert!(client.allow_burn());
    assert!(!client.can_create(&token, &snapshot(&alice, 0, 0), &10, &TransferKind::Standard));
    assert!(client.can_destroy(&token, &snapshot(&alice, 100, 0), &10, &TransferKind::Standard));
}

/// Ported: `testContainsReflectsListingStatus`.
#[test]
#[ignore = "platform: `contains` is a reference alias of isAddressListed with no separate view \
            in this port's API surface"]
fn ref_contains_reflects_listing_status() {
    todo!()
}

/// Ported: `testIsVerifiedReflectsListingStatus`.
#[test]
#[ignore = "platform: `isVerified` is a reference alias of isAddressListed with no separate view \
            in this port's API surface"]
fn ref_is_verified_reflects_listing_status() {
    todo!()
}

/// Ported: `testAddressesIsIndicatedAsWhitelisted` (the batch form).
#[test]
fn ref_addresses_is_indicated_as_whitelisted() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let carol = Address::generate(&w.env);

    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice, &bob]));
    assert!(client.is_whitelisted(&alice));
    assert!(client.is_whitelisted(&bob));
    assert!(!client.is_whitelisted(&carol));
}

/// Ported: `testCanReturnTransferRestrictionCode`.
#[test]
#[ignore = "platform: no ERC-1404 restriction-code interface — this rule answers via \
            cmtat_types::Rule's boolean gates"]
fn ref_can_return_transfer_restriction_code() {
    todo!()
}

/// Ported: `testReturnTheRightMessageForAGivenCode`.
#[test]
#[ignore = "platform: no ERC-1404 message interface — this rule answers via cmtat_types::Rule's \
            boolean gates"]
fn ref_return_the_right_message_for_a_given_code() {
    todo!()
}

/// Ported: `testcanTransfer`.
#[test]
fn ref_can_transfer() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice, &bob]));

    assert!(client.can_transfer(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    ));
}

/// Ported: `testTransferDetectedAsInvalid`.
#[test]
fn ref_transfer_detected_as_invalid() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let token = Address::generate(&w.env);

    // Neither party is listed.
    assert!(!client.can_transfer(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &10,
        &TransferKind::Standard,
    ));
}

/// Ported: `testlistedAddressCount`.
#[test]
#[ignore = "platform: no listedAddressCount view in this port's API surface"]
fn ref_listed_address_count() {
    todo!()
}

/// Ported: `testDetectTransferRestrictionFrom` — the sender is not
/// whitelisted. See the section header on the reference's revert-in-notify
/// shape this rewrite deliberately does not reproduce.
#[test]
fn ref_detect_transfer_restriction_from() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env); // from — not whitelisted
    let bob = Address::generate(&w.env); // to — whitelisted, to isolate the sender check
    let token = Address::generate(&w.env);
    let executor = Address::generate(&w.env);
    client.bind_executor(&w.owner, &executor);

    // The recipient is listed deliberately. Leaving both parties unlisted
    // would mean a rejection proves only that *some* check fired, so deleting
    // the sender check would leave this test green. The reference's own name
    // for this case is "…RestrictionFrom".
    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&bob]));

    assert!(!client.can_transfer(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &20,
        &TransferKind::Standard,
    ));
    // `transferred` never rejects, unlike the reference's `RuleWhitelist_InvalidTransfer` revert.
    client.transferred(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &20,
        &TransferKind::Standard,
    );
}

/// Ported: `testDetectTransferRestrictionTo` — the recipient is not
/// whitelisted.
#[test]
fn ref_detect_transfer_restriction_to() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env); // to — not whitelisted
    let token = Address::generate(&w.env);
    let executor = Address::generate(&w.env);
    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice]));
    client.bind_executor(&w.owner, &executor);

    assert!(!client.can_transfer(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &20,
        &TransferKind::Standard,
    ));
    client.transferred(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &20,
        &TransferKind::Standard,
    );
}

/// Ported: `testDetectTransferRestrictionWithSpender` — this port omits the
/// reference's optional `checkSpender` flag entirely (module doc comment;
/// `reference-divergence.md` D-30).
#[test]
#[ignore = "platform: checkSpender is not implemented in this port — module doc comment"]
fn ref_detect_transfer_restriction_with_spender() {
    todo!()
}

/// Ported: `testDetectTransferRestrictionOk` — the positive case, both
/// parties whitelisted. Same property as `ref_can_transfer`, ported under its
/// own reference name.
#[test]
fn ref_detect_transfer_restriction_ok() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let token = Address::generate(&w.env);
    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice, &bob]));

    assert!(client.can_transfer(
        &token,
        &snapshot(&alice, 100, 0),
        &snapshot(&bob, 0, 0),
        &20,
        &TransferKind::Standard,
    ));
}

/// Ported: `testDetectTransferRestrictionWithSpenderOk` — `checkSpender` not
/// implemented; see `ref_detect_transfer_restriction_with_spender`.
#[test]
#[ignore = "platform: checkSpender is not implemented in this port — module doc comment"]
fn ref_detect_transfer_restriction_with_spender_ok() {
    todo!()
}

/// Ported: `testaddAddress`.
#[test]
fn ref_add_address() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    assert!(!client.is_whitelisted(&alice));

    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice]));
    assert!(client.is_whitelisted(&alice));
}

/// Ported: `testaddAddresses`.
#[test]
fn ref_add_addresses() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice, &bob]));
    assert!(client.is_whitelisted(&alice));
    assert!(client.is_whitelisted(&bob));
}

/// Ported: `testCannotAddAddressZeroToTheWhitelist`.
#[test]
#[ignore = "platform: Soroban has no zero address / mint-burn sentinel to reject"]
fn ref_cannot_add_address_zero_to_the_whitelist() {
    todo!()
}

/// Ported: `testAddAddressesRevertsOnZeroAddress`.
#[test]
#[ignore = "platform: Soroban has no zero address / mint-burn sentinel to reject"]
fn ref_add_addresses_reverts_on_zero_address() {
    todo!()
}

/// Ported: `testAddAddressesStillSkipsDuplicates` — adding an already-listed
/// address within a batch is a silent no-op, not a revert.
#[test]
fn ref_add_addresses_still_skips_duplicates() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice, &alice, &bob]));
    assert!(client.is_whitelisted(&alice));
    assert!(client.is_whitelisted(&bob));
}

/// Ported: `testAddAddressTwiceToTheWhitelist` — a second, separate call
/// re-adding an already-listed address is also a silent no-op.
#[test]
fn ref_add_address_twice_to_the_whitelist() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);

    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice]));
    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice]));
    assert!(client.is_whitelisted(&alice));
}

/// Ported: `testAddAddressesTwiceToTheWhitelist` — the batch form of the
/// above.
#[test]
fn ref_add_addresses_twice_to_the_whitelist() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice, &bob]));
    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice, &bob]));
    assert!(client.is_whitelisted(&alice));
    assert!(client.is_whitelisted(&bob));
}

/// Ported (deterministic replacement for the Solidity fuzz test):
/// `testFuzz_AddRemoveIdempotent` — add, remove, add again lands in the same
/// state as a single add, for two distinct addresses.
#[test]
fn ref_fuzz_add_remove_idempotent() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice, &bob]));
    client.remove_from_whitelist(&w.owner, &accounts(&w.env, &[&alice, &bob]));
    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice, &bob]));
    assert!(client.is_whitelisted(&alice));
    assert!(client.is_whitelisted(&bob));
}

/// Ported: `testRemoveAddress`.
#[test]
fn ref_remove_address() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice]));

    client.remove_from_whitelist(&w.owner, &accounts(&w.env, &[&alice]));
    assert!(!client.is_whitelisted(&alice));
}

/// Ported: `testRemoveAddressWhenArrayContainSeveralAddresses`.
#[test]
fn ref_remove_address_when_array_contain_several_addresses() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    client.add_to_whitelist(&w.owner, &accounts(&w.env, &[&alice, &bob]));

    client.remove_from_whitelist(&w.owner, &accounts(&w.env, &[&alice, &bob]));
    assert!(!client.is_whitelisted(&alice));
    assert!(!client.is_whitelisted(&bob));
}

/// Ported: `testRemoveAddressNotPresentFromTheWhitelist` — removing an
/// address that was never listed is a silent no-op, not a revert.
#[test]
fn ref_remove_address_not_present_from_the_whitelist() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);

    client.remove_from_whitelist(&w.owner, &accounts(&w.env, &[&alice]));
    assert!(!client.is_whitelisted(&alice));
}

/// Ported: `testRemoveAddressesNotPresentFromTheWhitelist` — the batch form
/// of the above.
#[test]
fn ref_remove_addresses_not_present_from_the_whitelist() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    client.remove_from_whitelist(&w.owner, &accounts(&w.env, &[&alice, &bob]));
    assert!(!client.is_whitelisted(&alice));
    assert!(!client.is_whitelisted(&bob));
}

/// Ported: `testRightDeployment`.
#[test]
fn ref_right_deployment() {
    let w = deploy(false);
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    assert!(client.allow_mint());
    assert!(client.allow_burn());
}

/// Ported: `testCannotDeployContractIfAdminAddressIsZero`.
#[test]
#[ignore = "platform: Soroban has no zero address to reject as the owner"]
fn ref_cannot_deploy_contract_if_admin_address_is_zero() {
    todo!()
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
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let kyc = Address::generate(&w.env);
    grant(&w, &kyc, roles::WHITELIST_ADD);
    let alice = Address::generate(&w.env);
    let accounts = Vec::from_array(&w.env, [alice.clone()]);

    // Only the owner authorises. `kyc` holds the role, so the role check
    // passes — the call must still fail, because `kyc`'s own authorisation
    // was never obtained.
    let refused = client
        .mock_auths(&[MockAuth {
            address: &w.owner,
            invoke: &MockAuthInvoke {
                contract: &w.rule,
                fn_name: "add_to_whitelist",
                args: (kyc.clone(), accounts.clone()).into_val(&w.env),
                sub_invokes: &[],
            },
        }])
        .try_add_to_whitelist(&kyc, &accounts);
    assert!(
        matches!(refused, Err(Err(_))),
        "authorising only the owner must not permit a call made by the KYC provider; got {:?}",
        refused
    );
    assert!(!client.is_whitelisted(&alice));

    // Only the caller authorises: must succeed.
    client
        .mock_auths(&[MockAuth {
            address: &kyc,
            invoke: &MockAuthInvoke {
                contract: &w.rule,
                fn_name: "add_to_whitelist",
                args: (kyc.clone(), accounts.clone()).into_val(&w.env),
                sub_invokes: &[],
            },
        }])
        .add_to_whitelist(&kyc, &accounts);
    assert!(client.is_whitelisted(&alice));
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
    let client = RuleWhitelistContractClient::new(&w.env, &w.rule);
    let outsider = Address::generate(&w.env);
    let accounts = Vec::from_array(&w.env, [Address::generate(&w.env)]);

    let refused = client.mock_auths(&[]).try_add_to_whitelist(&outsider, &accounts);
    assert!(
        matches!(refused, Err(Err(_))),
        "expected an authorisation failure; Err(Ok(Unauthorised)) would mean the role check ran \
         first and leaked role membership to an unauthenticated caller. Got {:?}",
        refused
    );
}
