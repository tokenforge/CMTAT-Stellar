//! Token binding and rule management — the engine's administrative surface.
//!
//! Adapted from the reference's `TokenBindingModule` (binding) and
//! `RulesManagementModule` (the rule list), RuleEngine v3.0.0-rc6, MPL-2.0,
//! `src/modules/`. https://github.com/CMTA/RuleEngine
//!
//! # Binding
//!
//! A token must be bound before the engine will notify or gate on its
//! behalf. Multi-tenant by design — several tokens may bind the same engine,
//! matching the reference's own `EnumerableSet`-backed `_boundTokens` rather
//! than the single-token assumption some CMTAT variants make. **Operator
//! warning, carried from the reference:** stateful rules keep per-address
//! accounting shared across every bound token; only bind tokens that are
//! equally trusted and governed together.
//!
//! # Rule management
//!
//! - **Ordered, not a set.** `Vec<Address>`, consulted front to back,
//!   short-circuiting on the first `false` (`hooks.rs`). Order is
//!   observable; `set_rules` replacing the whole list is the way to reorder.
//! - **Duplicates are rejected on insert**, mirroring the reference's
//!   `EnumerableSet.add` semantics even though the storage here is a plain
//!   `Vec` — `add_rule` and `set_rules` both check the candidate(s) against
//!   the existing/batch membership before writing.
//! - **`add_rule` checks the cap per insertion; `set_rules` checks the whole
//!   batch up front.** Two different bounds because the two callers add rules
//!   differently — same reasoning as the reference's `_addRule` deliberately
//!   *not* checking the cap itself.
//! - **`set_rules` never leaves the list empty as a side effect of skipping
//!   the call** — it rejects an empty argument outright ([`Error::EmptyRuleList`]).
//!   `clear_rules` is the explicit way to empty the list.
//! - **`set_max_rules(0)` is rejected**, and so is a cap below the current
//!   rule count — no silent truncation.
//! - **A candidate must be a deployed Wasm contract.** The weakest useful part
//!   of the reference's ERC-165 check, and the only part Soroban can express —
//!   see `require_deployed_contract` below for what it does not catch and why
//!   a behavioural probe was rejected.

use soroban_sdk::{contractevent, contractimpl, Address, Env, Executable, Vec};

use cmtat_types::roles;

use crate::errors::Error;
use crate::{auth, storage, RuleEngineContract, RuleEngineContractArgs, RuleEngineContractClient};

// **This is not an interface check, and must not be read as one** (D-34).
//
// The reference rejects a wrong address at registration:
// `RuleEngineBase._checkRule` calls
// `ERC165Checker.supportsInterface(rule_, IRULE_INTERFACE_ID)`, which answers
// `false` — safely, without reverting — for an EOA and for a contract that does
// not advertise `IRule`. Soroban has no ERC-165 and no way to ask a contract
// what its ABI is, so the second half of that is unreachable here: a deployed
// contract that happens not to be a rule is indistinguishable from one that is
// until it is called.
//
// The first half is reachable, and this is it. `Address::executable()` is a
// single host call against the address's ledger entry — no invocation, no
// arguments, no side effects, nothing a hostile contract can answer differently
// — and it separates a deployed Wasm contract from the three things a rule can
// never be: an account (`G...`), a Stellar Asset Contract, and an address with
// nothing deployed at it (`None`).
//
// **A behavioural probe was considered and rejected.** Calling `can_transfer`
// once with fabricated arguments would also catch a contract with no such
// function — but its failure signal is ambiguous in a way ERC-165's is not.
// Measured in the SDK's test host, a missing contract, a contract without the
// function, and a rule that simply panicked all return the *same*
// `Error(Context, InvalidAction)`; only a `panic_with_error!` is
// distinguishable, as `Error(Contract, N)`. So a probe cannot tell "not a rule"
// from "a rule that dislikes the arguments we made up", and rejecting on any
// failure would (a) make a rule whose gate traps unregisterable, contradicting
// `hooks.rs`'s deliberate "a trapping rule aborts the call, and `remove_rule`
// is the escape hatch", and (b) permanently block a legitimate rule that
// validates the `token` argument, with no override — turning a recoverable
// operator error into an unrecoverable configuration one. It would not close
// the hole either: a rule that answers a probe and traps on real input still
// bricks the engine. The residual is recorded rather than papered over.
fn require_deployed_contract(rule: &Address) -> Result<(), Error> {
    match rule.executable() {
        Some(Executable::Wasm(_)) => Ok(()),
        _ => Err(Error::RuleNotAContract),
    }
}

#[contractimpl]
impl RuleEngineContract {
    // -----------------------------------------------------------------------
    // Token binding — `COMPLIANCE_MANAGER`
    // -----------------------------------------------------------------------

    /// Bind `token` so it may call the notify hooks and so the gate views
    /// answer for it rather than failing closed.
    pub fn bind_token(e: Env, caller: Address, token: Address) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::COMPLIANCE_MANAGER)?;

        if storage::is_bound(&e, &token) {
            return Err(Error::TokenAlreadyBound);
        }
        storage::set_bound(&e, &token, true);
        TokenBound { caller, token }.publish(&e);
        Ok(())
    }

    /// Unbind `token`. Does **not** erase any state already stored by
    /// stateful rules in a shared setup — see the module doc comment's
    /// operator warning.
    pub fn unbind_token(e: Env, caller: Address, token: Address) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::COMPLIANCE_MANAGER)?;

        if !storage::is_bound(&e, &token) {
            return Err(Error::TokenNotBound);
        }
        storage::set_bound(&e, &token, false);
        TokenUnbound { caller, token }.publish(&e);
        Ok(())
    }

    /// Is `token` bound to this engine? A public view.
    pub fn is_token_bound(e: Env, token: Address) -> bool {
        storage::extend_instance(&e);
        storage::is_bound(&e, &token)
    }

    // -----------------------------------------------------------------------
    // Rule management — `RULES_MANAGER`; the cap is `ADMIN`
    // -----------------------------------------------------------------------

    /// Register `rule`, appended to the end of the consultation order.
    /// Rejects a duplicate ([`Error::RuleAlreadyExists`]), a list already at
    /// the cap ([`Error::MaxRulesExceeded`]), or an address that is not a
    /// deployed contract ([`Error::RuleNotAContract`]). The last is not an
    /// interface check: any contract passes, so verify the rule answers before
    /// relying on it.
    pub fn add_rule(e: Env, caller: Address, rule: Address) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::RULES_MANAGER)?;

        let mut rules = storage::rules(&e);
        // Cap before duplicate, matching `RulesManagementModule.addRule`, which
        // checks `_rules.length() >= _maxRules` in the entry point and only
        // then calls `_addRule` -> `_checkRule` for the duplicate test. The
        // order is observable: re-adding an existing rule to a full engine
        // returns `MaxRulesExceeded`, not `RuleAlreadyExists` —
        // `add_rule_at_the_cap_reports_the_cap_not_the_duplicate` pins it.
        if rules.len() >= storage::max_rules(&e) {
            return Err(Error::MaxRulesExceeded);
        }
        if rules.iter().any(|r| r == rule) {
            return Err(Error::RuleAlreadyExists);
        }
        // Last, matching `_checkRule`, which runs its duplicate test before
        // deferring to `RuleEngineBase`'s interface check.
        require_deployed_contract(&rule)?;
        rules.push_back(rule.clone());
        storage::set_rules(&e, &rules);
        RuleAdded { caller, rule }.publish(&e);
        Ok(())
    }

    /// Remove `rule`. [`Error::RuleNotFound`] if it is not registered — this
    /// succeeds even while another registered rule traps on every call; see
    /// `hooks.rs`'s module doc comment on why that has to hold.
    pub fn remove_rule(e: Env, caller: Address, rule: Address) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::RULES_MANAGER)?;

        let mut rules = storage::rules(&e);
        let index = rules.iter().position(|r| r == rule);
        match index {
            Some(i) => {
                rules.remove(i as u32);
                storage::set_rules(&e, &rules);
                RuleRemoved { caller, rule }.publish(&e);
                Ok(())
            }
            None => Err(Error::RuleNotFound),
        }
    }

    // The emission order (RulesCleared, then RuleAdded per rule) matches the
    // reference.
    /// Replace the entire rule set atomically. Rejects an empty list
    /// ([`Error::EmptyRuleList`] — use [`Self::clear_rules`] to empty it
    /// explicitly), a batch exceeding the cap, a batch containing a duplicate,
    /// or a batch naming an address that is not a deployed contract
    /// ([`Error::RuleNotAContract`]). Emits [`RulesCleared`] first when the existing set is
    /// non-empty, then [`RuleAdded`] for each new rule — an off-chain indexer
    /// must handle both to reconstruct state.
    pub fn set_rules(e: Env, caller: Address, rules: Vec<Address>) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::RULES_MANAGER)?;

        if rules.is_empty() {
            return Err(Error::EmptyRuleList);
        }
        if rules.len() > storage::max_rules(&e) {
            return Err(Error::MaxRulesExceeded);
        }
        for i in 0..rules.len() {
            let candidate = rules.get(i).unwrap();
            for j in (i + 1)..rules.len() {
                if rules.get(j).unwrap() == candidate {
                    return Err(Error::RuleAlreadyExists);
                }
            }
        }
        // A second pass rather than a branch inside the one above, so that a
        // batch containing both faults reports `RuleAlreadyExists` — the order
        // `add_rule` uses. Still entirely up front: nothing is written, and no
        // `RulesCleared` is emitted, until the whole batch has passed.
        for rule in rules.iter() {
            require_deployed_contract(&rule)?;
        }

        if !storage::rules(&e).is_empty() {
            RulesCleared { caller: caller.clone() }.publish(&e);
        }
        storage::set_rules(&e, &rules);
        for i in 0..rules.len() {
            RuleAdded { caller: caller.clone(), rule: rules.get(i).unwrap() }.publish(&e);
        }
        Ok(())
    }

    /// Empty the rule list. The explicit way to remove every rule — `set_rules`
    /// rejects an empty argument rather than treating it as this operation.
    pub fn clear_rules(e: Env, caller: Address) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::RULES_MANAGER)?;

        storage::set_rules(&e, &Vec::new(&e));
        RulesCleared { caller }.publish(&e);
        Ok(())
    }

    // Matches the reference: `RuleEngine/src/deployment/RuleEngine.sol:122`
    // resolves `_onlyRulesLimitManager()` to `onlyRole(DEFAULT_ADMIN_ROLE)`,
    // and the only role constants in that repo are `RULES_MANAGEMENT_ROLE` and
    // `COMPLIANCE_MANAGER_ROLE`.
    //
    // The separation of duties still holds: `RULES_MANAGER` may add rules up to
    // the cap but cannot move the cap, so the cap remains a control on that
    // role rather than something it can raise for itself.
    /// Set the rule cap. `ADMIN` only. Rejects zero
    /// ([`Error::MaxRulesZeroNotAllowed`]) and a value below the current rule
    /// count ([`Error::MaxRulesBelowCurrentCount`]) — no silent truncation.
    pub fn set_max_rules(e: Env, caller: Address, max: u32) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::ADMIN)?;

        if max == 0 {
            return Err(Error::MaxRulesZeroNotAllowed);
        }
        if max < storage::rules(&e).len() {
            return Err(Error::MaxRulesBelowCurrentCount);
        }
        storage::set_max_rules(&e, max);
        MaxRulesSet { caller, max }.publish(&e);
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Rule management — views
    // -----------------------------------------------------------------------

    /// The registered rules, in consultation order.
    pub fn rules(e: Env) -> Vec<Address> {
        storage::extend_instance(&e);
        storage::rules(&e)
    }

    /// The rule at `index`, or `None` if out of range. **No ordering
    /// guarantee across mutations** — `remove_rule` shifts everything after
    /// the removed entry, so an index cached before a management call may
    /// name a different rule afterwards.
    pub fn rule(e: Env, index: u32) -> Option<Address> {
        storage::extend_instance(&e);
        storage::rules(&e).get(index)
    }

    /// Is `rule` registered?
    pub fn contains_rule(e: Env, rule: Address) -> bool {
        storage::extend_instance(&e);
        storage::rules(&e).iter().any(|r| r == rule)
    }

    /// How many rules are registered.
    pub fn rules_count(e: Env) -> u32 {
        storage::extend_instance(&e);
        storage::rules(&e).len()
    }

    /// The current rule cap.
    pub fn max_rules(e: Env) -> u32 {
        storage::extend_instance(&e);
        storage::max_rules(&e)
    }
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------
//
// Every privileged mutator above carries the acting `caller` — an actor not
// recoverable from the event stream is not auditable, as on `cmtat-token`'s
// `AddressFrozen`/`ForcedTransfer`.

/// `["token_bound", token]`, data `{ caller }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TokenBound {
    #[topic]
    pub token: Address,
    pub caller: Address,
}

/// `["token_unbound", token]`, data `{ caller }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TokenUnbound {
    #[topic]
    pub token: Address,
    pub caller: Address,
}

/// `["rule_added", rule]`, data `{ caller }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RuleAdded {
    #[topic]
    pub rule: Address,
    pub caller: Address,
}

/// `["rule_removed", rule]`, data `{ caller }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RuleRemoved {
    #[topic]
    pub rule: Address,
    pub caller: Address,
}

/// `["rules_cleared"]`, data `{ caller }`. Emitted by [`RuleEngineContract::clear_rules`]
/// directly, and by [`RuleEngineContract::set_rules`] when it replaces a
/// non-empty list.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RulesCleared {
    pub caller: Address,
}

/// `["max_rules_set"]`, data `{ caller, max }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MaxRulesSet {
    pub caller: Address,
    pub max: u32,
}
