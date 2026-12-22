//! The rule engine seam. Items 21-23.
//!
//! The engine is a **registry** of independent rule contracts, not a monolith
//! — `contracts/rule-engine`. An issuer composes a rule set; neither
//! token nor engine is rebuilt to change a rule. The boundary types
//! ([`ComplianceHook`], [`TransferKind`], [`AccountSnapshot`]) and the client
//! trait (`cmtat_types::RuleEngine`) live in `cmtat_types` because they cross
//! this contract boundary.
//!
//! # Two calls, not one
//!
//! The guard chains reach the engine through two calls rather than a single
//! `validate`, because the engine itself exposes two different kinds of hook
//! with different rules:
//!
//! - [`gate`] — the engine's `can_*` views. May reject
//!   ([`Error::TransferRejectedByRuleEngine`]), and is **never called on a
//!   forced operation** — `validate.rs`'s forced-kind branch skips the call to
//!   [`gate`] entirely, the same way it skips every other token-side check.
//!   A forced move is not something the engine gets a vote on; it is a
//!   regulatory action being *reported* to it.
//! - [`notify`] — the engine's `transferred`/`created`/`destroyed`. Cannot
//!   reject and runs unconditionally, **forced operations included**, so a
//!   stateful rule stays in step with what actually happened. A literal bypass
//!   would silently desynchronise it (`reference-divergence.md` D-8). On
//!   the forced path a failed notification is discarded rather than aborting
//!   the seizure, and the rule may then miss it (SN-3).
//!
//! Both are no-ops — `gate` always `Ok(())`, `notify` does nothing — when no
//! engine is configured, which is the correct behaviour for a token whose
//! issuer has attached no rules: Validation is an optional module and the
//! mandatory modules must work without it.
//!
//! # A rule cannot read the token back
//!
//! Soroban forbids reentrancy and the token is still on the call stack while
//! the engine (and, inside it, each rule) runs, so everything a rule needs is
//! handed to it via [`AccountSnapshot`] rather than an address it could call
//! back on.
//!
//! # Zero-value calls are permissionless
//!
//! Anyone can call `transfer_from(victim, anyone, 0)` without ever being
//! approved. This seam passes `amount` through unchanged; the engine's three
//! notify hooks (`transferred`, `created`, `destroyed`) return early at zero,
//! so no registered rule is notified of a zero-value movement (D-61). The
//! validation hooks (`can_transfer` and its siblings) still pass a zero amount
//! to every rule.
//!
//! The reentrancy hazard the reference guards with `ReentrancyGuardTransient`
//! does not exist here — Soroban forbids reentrancy outright — so
//! `RuleEngineReentrancyCommon.js` is recorded as a *skipped,
//! platform-meaningless* entry in `docs/reference-tests.md`.

use soroban_sdk::Env;

use cmtat_types::{AccountSnapshot, ComplianceHook, TransferKind};

use crate::errors::Error;

// Everything below is Standard's alone. Light keeps only the `gate`/`notify`
// no-ops at the foot of this file, and those need nothing but `Env` and the
// hook types above.
#[cfg(feature = "standard")]
use crate::storage::{get_instance, set_instance, InstanceKey};
#[cfg(feature = "standard")]
use crate::{auth, events, ttl, CmtatToken, CmtatTokenArgs, CmtatTokenClient};
#[cfg(feature = "standard")]
use cmtat_types::{roles, RuleEngineClient};
#[cfg(feature = "standard")]
use soroban_sdk::{contractimpl, Address};

/// The configured rule engine, if any.
///
/// Absent is the normal state for a mandatory-only deployment: Validation is
/// an optional module and the token must work without it.
#[cfg(feature = "standard")]
pub fn configured(e: &Env) -> Option<Address> {
    get_instance::<Option<Address>>(e, &InstanceKey::RuleEngine).flatten()
}

/// Ask the configured engine's gate whether an operation is permitted.
/// `Ok(())` when no engine is configured, or when the engine answers `true`.
/// [`Error::TransferRejectedByRuleEngine`] when it answers `false`.
///
/// Called from the validators as one of the last checks, after the token's own
/// guards: the token's checks are cheap storage reads, the engine's is a
/// cross-contract call per registered rule, and cheap goes before expensive.
/// **Never called for a forced operation** — see the module doc comment.
#[cfg(feature = "standard")]
pub fn gate(
    e: &Env,
    hook: &ComplianceHook,
    from: Option<&AccountSnapshot>,
    to: Option<&AccountSnapshot>,
    amount: i128,
    kind: &TransferKind,
) -> Result<(), Error> {
    let Some(engine) = configured(e) else {
        return Ok(());
    };
    let client = RuleEngineClient::new(e, &engine);
    let token = e.current_contract_address();
    let allowed = match hook {
        ComplianceHook::Transferred => client.can_transfer(
            &token,
            from.expect("a transfer always carries a from snapshot"),
            to.expect("a transfer always carries a to snapshot"),
            &amount,
            kind,
        ),
        ComplianceHook::Created => client.can_create(
            &token,
            to.expect("a mint always carries a to snapshot"),
            &amount,
            kind,
        ),
        ComplianceHook::Destroyed => client.can_destroy(
            &token,
            from.expect("a burn always carries a from snapshot"),
            &amount,
            kind,
        ),
    };
    if allowed {
        Ok(())
    } else {
        Err(Error::TransferRejectedByRuleEngine)
    }
}

/// Tell the configured engine an operation happened. A no-op when no engine
/// is configured. Called for **every** operation, forced operations included
/// — see the module doc comment.
#[cfg(feature = "standard")]
pub fn notify(
    e: &Env,
    hook: &ComplianceHook,
    from: Option<&AccountSnapshot>,
    to: Option<&AccountSnapshot>,
    amount: i128,
    kind: &TransferKind,
) {
    let Some(engine) = configured(e) else {
        return;
    };
    let client = RuleEngineClient::new(e, &engine);
    let token = e.current_contract_address();

    // **The engine may not block an enforcement action either.** The engine
    // already calls each rule through `try_*` on the forced path, so a trapping
    // rule cannot stop a seizure. That leaves the engine's own failures: its
    // `COMPLIANCE_MANAGER` can `unbind_token`, after which every notify hook
    // panics `TokenNotBound`, and an engine written by a third party can trap
    // for any reason. Without this, either would block `forced_transfer` and
    // `forced_burn` until `RULE_ENGINE_MANAGER` detaches the engine.
    //
    // So on `TransferKind::Forced` the call goes through `try_*` and its
    // failure is discarded, as the engine does per rule. The cost is SN-3's: a
    // stateful rule may miss a seizure, and when the engine itself fails, every
    // rule does. What `try_*` cannot catch is a failure past the transaction's
    // resource limits, which still stops the seizure until the engine is
    // detached (SN-24). On every other kind the engine's failure still aborts
    // the operation — there it is the policy, and failing closed is correct.
    if matches!(kind, TransferKind::Forced) {
        let _ = match hook {
            ComplianceHook::Transferred => client.try_transferred(
                &token,
                from.expect("a transfer always carries a from snapshot"),
                to.expect("a transfer always carries a to snapshot"),
                &amount,
                kind,
            ),
            ComplianceHook::Created => client.try_created(
                &token,
                to.expect("a mint always carries a to snapshot"),
                &amount,
                kind,
            ),
            ComplianceHook::Destroyed => client.try_destroyed(
                &token,
                from.expect("a burn always carries a from snapshot"),
                &amount,
                kind,
            ),
        };
        return;
    }

    match hook {
        ComplianceHook::Transferred => client.transferred(
            &token,
            from.expect("a transfer always carries a from snapshot"),
            to.expect("a transfer always carries a to snapshot"),
            &amount,
            kind,
        ),
        ComplianceHook::Created => {
            client.created(&token, to.expect("a mint always carries a to snapshot"), &amount, kind)
        }
        ComplianceHook::Destroyed => client.destroyed(
            &token,
            from.expect("a burn always carries a from snapshot"),
            &amount,
            kind,
        ),
    }
}

// The two entry points, and only these, are Standard's. Everything above stays
// compiled in both variants — see the `not(feature = "standard")` block at the
// bottom of this file for why the *pipeline* is identical either way.
#[cfg(feature = "standard")]
#[contractimpl]
impl CmtatToken {
    // Separated from `ADMIN` because swapping the engine swaps the
    // whole compliance policy, not just one privileged operation.
    /// Attach, replace or remove the rule engine. `RULE_ENGINE_MANAGER` role.
    pub fn set_rule_engine(e: Env, caller: Address, engine: Option<Address>) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &caller, roles::RULE_ENGINE_MANAGER)?;

        // Rejecting a no-op set matches the reference's
        // `CMTAT_ValidationModule_SameValue`. Kept because the harm is not the
        // redundant write but the event: `RuleEngineSet` is how an indexer
        // learns the compliance policy changed, and re-emitting it for a set
        // that changed nothing reports a policy change that did not happen.
        // Covers `None` -> `None` as well as an unchanged address.
        if configured(&e) == engine {
            return Err(Error::RuleEngineUnchanged);
        }

        set_instance(&e, &InstanceKey::RuleEngine, &engine);
        events::RuleEngineSet { caller, engine }.publish(&e);
        Ok(())
    }

    /// The configured rule engine, if any.
    pub fn rule_engine(e: Env) -> Option<Address> {
        ttl::extend_instance(&e);
        configured(&e)
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------
//
// What belongs here: `set_rule_engine`/`rule_engine` themselves, and the
// token-side wiring of `gate`/`notify` against a minimal mock implementing
// `cmtat_types::RuleEngine` directly — proving this file calls the engine
// correctly is a token-side concern and does not need the real registry
// contract. The registry's own mechanics (ordering, short-circuiting, the
// cap, trap resilience) are covered in `contracts/rule-engine/src/test.rs`.

// Standard only. Every test here either sets an engine or asserts what a set
// engine does; in Light there is no engine to set (see the no-op `gate`/
// `notify` at the foot of this file).
#[cfg(all(test, feature = "standard"))]
mod test {
    use soroban_sdk::{testutils::Address as _, Address, Env, String, Symbol};

    use cmtat_types::{roles, AccountSnapshot, RuleEngine, TransferKind};

    use crate::config::{TokenAttributes, TokenConfig};
    use crate::errors::Error;
    use crate::{balance, CmtatToken, CmtatTokenClient};

    /// A minimal stand-in for a deployed rule engine, implementing
    /// `cmtat_types::RuleEngine` directly rather than fanning out to
    /// registered rules — this file only needs to prove the *token's* wiring
    /// (does it call gate before notify, does it skip gate when forced, does
    /// it always notify), not the engine's own dispatch logic.
    #[soroban_sdk::contract]
    struct MockEngine;

    fn rejecting_key(e: &Env) -> Symbol {
        Symbol::new(e, "reject")
    }
    fn count_key(e: &Env) -> Symbol {
        Symbol::new(e, "count")
    }
    fn last_kind_key(e: &Env) -> Symbol {
        Symbol::new(e, "kind")
    }

    #[soroban_sdk::contractimpl]
    impl MockEngine {
        pub fn set_rejecting(e: Env, value: bool) {
            let key = rejecting_key(&e);
            e.storage().instance().set(&key, &value);
        }
        pub fn notifications(e: Env) -> u32 {
            let key = count_key(&e);
            e.storage().instance().get(&key).unwrap_or(0)
        }
        pub fn last_kind(e: Env) -> Option<TransferKind> {
            let key = last_kind_key(&e);
            e.storage().instance().get(&key)
        }
    }

    fn is_rejecting(e: &Env) -> bool {
        let key = rejecting_key(e);
        e.storage().instance().get(&key).unwrap_or(false)
    }

    fn record(e: &Env, kind: &TransferKind) {
        let count_k = count_key(e);
        let count: u32 = e.storage().instance().get(&count_k).unwrap_or(0);
        e.storage().instance().set(&count_k, &(count + 1));
        let kind_k = last_kind_key(e);
        e.storage().instance().set(&kind_k, kind);
    }

    #[soroban_sdk::contractimpl]
    impl RuleEngine for MockEngine {
        fn can_transfer(
            e: Env,
            _token: Address,
            _from: AccountSnapshot,
            _to: AccountSnapshot,
            _amount: i128,
            _kind: TransferKind,
        ) -> bool {
            !is_rejecting(&e)
        }
        fn can_create(
            e: Env,
            _token: Address,
            _to: AccountSnapshot,
            _amount: i128,
            _kind: TransferKind,
        ) -> bool {
            !is_rejecting(&e)
        }
        fn can_destroy(
            e: Env,
            _token: Address,
            _from: AccountSnapshot,
            _amount: i128,
            _kind: TransferKind,
        ) -> bool {
            !is_rejecting(&e)
        }
        fn transferred(
            e: Env,
            token: Address,
            _from: AccountSnapshot,
            _to: AccountSnapshot,
            _amount: i128,
            kind: TransferKind,
        ) {
            token.require_auth();
            record(&e, &kind);
        }
        fn created(
            e: Env,
            token: Address,
            _to: AccountSnapshot,
            _amount: i128,
            kind: TransferKind,
        ) {
            token.require_auth();
            record(&e, &kind);
        }
        fn destroyed(
            e: Env,
            token: Address,
            _from: AccountSnapshot,
            _amount: i128,
            kind: TransferKind,
        ) {
            token.require_auth();
            record(&e, &kind);
        }
    }

    struct World {
        env: Env,
        token: Address,
        owner: Address,
        provider: Option<Address>,
    }

    /// Local `MockRoleProvider`, matching `forced.rs`'s own copy — unit tests
    /// in the library crate cannot reach `tests/common/mod.rs`'s harness.
    #[soroban_sdk::contract]
    struct MockRoleProvider;

    #[soroban_sdk::contractimpl]
    impl MockRoleProvider {
        pub fn set_role(e: Env, account: Address, role_id: u64, granted: bool) {
            e.storage().persistent().set(&(account, role_id), &granted);
        }
        pub fn has_role(e: Env, account: Address, role_id: u64) -> bool {
            e.storage().persistent().get(&(account, role_id)).unwrap_or(false)
        }
    }

    fn deploy(with_provider: bool) -> World {
        let env = Env::default();
        env.mock_all_auths();
        let owner = Address::generate(&env);
        let provider = if with_provider { Some(env.register(MockRoleProvider, ())) } else { None };
        let attributes = TokenAttributes {
            name: String::from_str(&env, "Test"),
            symbol: String::from_str(&env, "TST"),
            decimals: 0,
            token_id: String::from_str(&env, ""),
        };
        let token = env.register(
            CmtatToken,
            (owner.clone(), provider.clone(), attributes, TokenConfig::reference_default()),
        );
        World { env, token, owner, provider }
    }

    fn grant(w: &World, account: &Address, role_id: u64) {
        let provider = w.provider.as_ref().expect("built without a role provider");
        w.env.as_contract(provider, || {
            MockRoleProvider::set_role(w.env.clone(), account.clone(), role_id, true);
        });
    }

    fn seed(w: &World, account: &Address, amount: i128) {
        w.env.as_contract(&w.token, || {
            balance::update(&w.env, None, Some(account), amount).unwrap();
        });
    }

    // -----------------------------------------------------------------------
    // set_rule_engine / rule_engine
    // -----------------------------------------------------------------------

    #[test]
    fn set_rule_engine_succeeds_and_getter_reflects_it() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let engine = w.env.register(MockEngine, ());
        assert_eq!(client.rule_engine(), None);

        client.set_rule_engine(&w.owner, &Some(engine.clone()));

        assert_eq!(client.rule_engine(), Some(engine));
    }

    #[test]
    fn set_rule_engine_can_remove_a_configured_engine() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let engine = w.env.register(MockEngine, ());
        client.set_rule_engine(&w.owner, &Some(engine));

        client.set_rule_engine(&w.owner, &None);

        assert_eq!(client.rule_engine(), None);
    }

    #[test]
    fn set_rule_engine_by_a_non_manager_is_rejected() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let outsider = Address::generate(&w.env);
        let engine = w.env.register(MockEngine, ());

        assert_eq!(
            client.try_set_rule_engine(&outsider, &Some(engine)),
            Err(Ok(Error::Unauthorised))
        );
    }

    #[test]
    fn set_rule_engine_succeeds_with_a_role_provider_configured() {
        let w = deploy(true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let manager = Address::generate(&w.env);
        grant(&w, &manager, roles::RULE_ENGINE_MANAGER);
        let engine = w.env.register(MockEngine, ());

        client.set_rule_engine(&manager, &Some(engine.clone()));

        assert_eq!(client.rule_engine(), Some(engine));
    }

    // -----------------------------------------------------------------------
    // gate — mutation-guard: a rejecting engine must actually block a
    // normal transfer. Delete the `gate(...)?` call in `validate.rs`'s
    // `validate_transfer` and this test must start failing.
    // -----------------------------------------------------------------------

    #[test]
    fn a_rejecting_engine_blocks_a_normal_transfer() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let engine = w.env.register(MockEngine, ());
        client.set_rule_engine(&w.owner, &Some(engine.clone()));
        w.env.as_contract(&engine, || MockEngine::set_rejecting(w.env.clone(), true));
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        let bob_muxed: soroban_sdk::MuxedAddress = bob.clone().into();
        seed(&w, &alice, 100);

        // `transfer` is a SEP-41 trait member and returns `()`, so a rejected
        // `try_transfer` surfaces as `Err(Ok(soroban_sdk::Error))` carrying a
        // *contract* error rather than `Err(Ok(cmtat_token::Error))` directly
        // — `tests/common/mod.rs`'s `assert_void_err!` documents why, but that
        // macro lives in the integration-test binary and is not reachable
        // from a unit test inside the library crate.
        assert_eq!(
            client.try_transfer(&alice, &bob_muxed, &10),
            Err(Ok(soroban_sdk::Error::from_contract_error(
                Error::TransferRejectedByRuleEngine as u32
            )))
        );
    }

    #[test]
    fn an_allowing_engine_lets_a_normal_transfer_through_and_is_notified() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let engine = w.env.register(MockEngine, ());
        client.set_rule_engine(&w.owner, &Some(engine.clone()));
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        let bob_muxed: soroban_sdk::MuxedAddress = bob.clone().into();
        seed(&w, &alice, 100);

        client.transfer(&alice, &bob_muxed, &10);

        assert_eq!(client.balance(&bob), 10);
        let notifications = w.env.as_contract(&engine, || MockEngine::notifications(w.env.clone()));
        assert_eq!(notifications, 1);
    }

    // -----------------------------------------------------------------------
    // Forced operations are not gated, but still notify — the load-bearing
    // property of the guard design.
    // -----------------------------------------------------------------------

    #[test]
    fn forced_transfer_is_not_gated_by_a_rejecting_engine() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let engine = w.env.register(MockEngine, ());
        client.set_rule_engine(&w.owner, &Some(engine.clone()));
        w.env.as_contract(&engine, || MockEngine::set_rejecting(w.env.clone(), true));
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        seed(&w, &alice, 100);

        // Succeeds despite the engine rejecting everything.
        client.forced_transfer(&alice, &bob, &40, &w.owner);

        assert_eq!(client.balance(&bob), 40);
        // ...and the engine was still told about it.
        let notifications = w.env.as_contract(&engine, || MockEngine::notifications(w.env.clone()));
        assert_eq!(notifications, 1);
        let kind = w.env.as_contract(&engine, || MockEngine::last_kind(w.env.clone()));
        assert_eq!(kind, Some(TransferKind::Forced));
    }

    #[test]
    fn forced_burn_is_not_gated_by_a_rejecting_engine() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let engine = w.env.register(MockEngine, ());
        client.set_rule_engine(&w.owner, &Some(engine.clone()));
        w.env.as_contract(&engine, || MockEngine::set_rejecting(w.env.clone(), true));
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.set_address_frozen(&alice, &true, &w.owner);

        // Succeeds despite the engine rejecting everything.
        client.forced_burn(&w.owner, &alice, &40);

        assert_eq!(client.balance(&alice), 60);
        let notifications = w.env.as_contract(&engine, || MockEngine::notifications(w.env.clone()));
        assert_eq!(notifications, 1);
        let kind = w.env.as_contract(&engine, || MockEngine::last_kind(w.env.clone()));
        assert_eq!(kind, Some(TransferKind::Forced));
    }

    #[test]
    fn token_with_no_engine_configured_transfers_freely() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        let bob_muxed: soroban_sdk::MuxedAddress = bob.clone().into();
        seed(&w, &alice, 100);
        assert_eq!(client.rule_engine(), None);

        client.transfer(&alice, &bob_muxed, &40);

        assert_eq!(client.balance(&bob), 40);
    }
}

// ---------------------------------------------------------------------------
// Light: the module is absent, and the pipeline is unchanged
// ---------------------------------------------------------------------------
//
// The constraint on variants is that they select which **modules** compile,
// never which **guards** run inside one — "configure behaviours, never the
// pipeline". A feature flag wrapped around a call site inside `validate.rs`
// would breach that: an auditor reading the guard sequence could no longer tell
// from the source what runs, which is the precise objection to a data-driven
// guard registry.
//
// So the call sites in `validate.rs` are **textually identical in both
// variants**. What changes is what they call. With Validation compiled out
// there is no engine to consult and no address to hold one, so these are the
// same no-op that `gate`/`notify` above already are whenever `configured`
// returns `None` — which, per that function's own doc comment, "is the normal
// state for a mandatory-only deployment". Light is not a new behaviour; it is
// the behaviour the token already had with no engine attached, minus the two
// entry points that could attach one.
#[cfg(not(feature = "standard"))]
pub fn gate(
    _e: &Env,
    _hook: &ComplianceHook,
    _from: Option<&AccountSnapshot>,
    _to: Option<&AccountSnapshot>,
    _amount: i128,
    _kind: &TransferKind,
) -> Result<(), Error> {
    Ok(())
}

#[cfg(not(feature = "standard"))]
pub fn notify(
    _e: &Env,
    _hook: &ComplianceHook,
    _from: Option<&AccountSnapshot>,
    _to: Option<&AccountSnapshot>,
    _amount: i128,
    _kind: &TransferKind,
) {
}
