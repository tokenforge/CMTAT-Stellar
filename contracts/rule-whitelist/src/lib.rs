//! Whitelist compliance rule (spec item 23) — "The issuer identifies
//! addresses to be included in a whitelist," to "limit the scope of persons
//! or entities who may hold the relevant instruments."
//!
//! One composable [`cmtat_types::Rule`], consulted by a `rule-engine`
//! (`contracts/rule-engine/`) alongside whatever other rules an issuer has
//! registered. Not the token, not the engine: compliance policy lives in a
//! rule so that an issuer changes it by configuration, rebuilding neither.
//!
//! Adapted from the reference's `RuleWhitelistBase`, MPL-2.0,
//! `src/rules/validation/abstract/base/RuleWhitelistBase.sol`.
//! https://github.com/CMTA/Rules
//!
//! # Rewritten, not translated (D-24)
//!
//! The reference rejects by *reverting inside its detect functions*, which
//! Solidity's `transferred` hook consults before allowing state to commit.
//! Here rejection is a `false` return from a `can_*` **gate**; the `Rule`
//! trait's `transferred`/`created`/`destroyed` **notify** hooks below never
//! reject, not even when the operation they are told about would have failed
//! the gate — a forced transfer bypasses the gate entirely and this rule only
//! ever *learns* of it. See `cmtat_types::RuleEngine`'s doc comment and
//! `hooks.rs` in `rule-engine` for the two-family split this rests on.
//!
//! # Screen only the real participants
//!
//! Soroban has no zero address, so `can_transfer`/`can_create`/`can_destroy`
//! are three distinct functions rather than one dispatching on a sentinel —
//! matching `cmtat_types::ComplianceHook`'s own reasoning. This rule
//! follows the reference's actual restriction exactly even though the
//! mechanism differs:
//!
//! - `can_transfer` — **both** `from` and `to` must be whitelisted.
//! - `can_create` (mint) — only `to` is screened, and only when
//!   [`storage::allow_mint`] is set.
//! - `can_destroy` (burn) — only `from` is screened, and only when
//!   [`storage::allow_burn`] is set.
//!
//! `allow_mint`/`allow_burn` default to `true` — matching the reference's
//! `allowMintBurn` constructor argument, "mint and burn are normally
//! permitted for a whitelist rule" — and are independently settable
//! afterwards, so an issuer can permanently close issuance while still
//! permitting redemptions.
//!
//! **Deliberately omitted relative to the reference:** the reference's
//! optional `checkSpender` flag, which additionally screens the delegated
//! spender on a `transferFrom`. Recorded as `reference-divergence.md` **D-30**.
//!
//! # Stateless notify
//!
//! The whitelist itself is the only state this rule carries, and membership
//! does not change as a side effect of a transfer — so `transferred`,
//! `created` and `destroyed` are no-ops. That also means this rule needs no
//! `amount == 0` guard: the permissionless-zero-value call
//! (`cmtat_types::RuleEngine`'s notify hooks are reachable by anyone through
//! `transfer_from(victim, anyone, 0)`) touches no accounting here, unlike a
//! stateful rule that would desynchronise.
//!
//! # Notify hooks require the bound executor
//!
//! Soroban has no `msg.sender`, so a rule cannot inspect who is calling it.
//! Without a guard, `transferred`/`created`/`destroyed` are public,
//! unauthenticated entry points that anyone can call directly, bypassing
//! whatever engine and rule set an issuer actually configured — harmless
//! here only because this rule's notify hooks are stateless no-ops,
//! but a template every future stateful rule would copy verbatim otherwise.
//! [`RuleWhitelistContract::bind_executor`] records the single rule engine
//! authorised to call them; each notify hook then calls
//! `executor.require_auth()`, which succeeds only for a call the bound
//! engine itself makes. Single-target, not a set — matching the reference's
//! `RuleMintAllowanceBase::bindToken`, whose own doc comment gives the
//! reason (sharing one rule's state across several engines/tokens).
//!
//! # Deployment ordering: bind the executor before any traffic
//!
//! **Three bindings are required, and each fails differently if missed:**
//!
//! ```text
//! engine.bind_token(token)        // the engine accepts the token
//! token.set_rule_engine(engine)   // the token consults the engine
//! rule.bind_executor(engine)      // THIS rule accepts the engine
//! ```
//!
//! The third is the one that is easy to forget, because the first two are
//! enough to make a deployment *look* wired. Register this rule with an engine
//! and omit `bind_executor`, and the notify hooks raise `ExecutorNotSet` — the
//! engine calls every registered rule's notify unconditionally, so **every
//! transfer, mint and burn on every bound token aborts** until someone binds
//! it.
//!
//! It fails closed, which is the right direction, and the wired path is proven
//! end to end in `cmtat-token`'s `tests/conformance/validation.rs`. But an
//! operator meets it as a total outage rather than a warning, so the ordering
//! is in the runbook (`docs/runbook.md` §3), not only in a test fixture. Same argument
//! `cmtat-token`'s `tests/rule_engine_stack.rs` makes for `bind_token`: a
//! binding nobody forgot in a unit test is exactly the one forgotten in
//! production.

#![no_std]

mod errors;
mod storage;

#[cfg(test)]
mod test;

pub use errors::Error;

use soroban_sdk::{contract, contractevent, contractimpl, panic_with_error, Address, Env, Vec};

use cmtat_types::{roles, AccountSnapshot, Rule, TransferKind};

// ---------------------------------------------------------------------------
// Authorisation — this rule's binding of `cmtat_types::auth`.
//
// The check itself — the two paths, the built-in owner, the `ADMIN`
// fallback and `require_auth` before the role check — lives in one place
// and is shared with the token, the engine and the sibling rule. Read
// `cmtat_types::auth` rather than restating it here: its header covers the two
// paths, `has_role` the admin fallback, `require_role` the ordering.
//
// Trimmed to what this rule needs: no ownership transfer and no role-provider
// replacement, since nothing in this rule's entry points requires either.
// ---------------------------------------------------------------------------

mod auth {
    use super::*;

    use cmtat_types::auth::{AuthError, AuthStore};

    impl From<AuthError> for Error {
        fn from(err: AuthError) -> Self {
            match err {
                AuthError::Unauthorised => Error::Unauthorised,
                AuthError::NotInitialised => Error::NotInitialised,
            }
        }
    }

    // The keys stay in this crate's `storage.rs` — they are its own data
    // format, and a renamed variant orphans every entry already written.
    /// This rule's binding of [`cmtat_types::auth`]: two instance reads.
    pub struct Store;

    impl AuthStore for Store {
        fn owner(e: &Env) -> Option<Address> {
            storage::get_instance(e, &storage::InstanceKey::Owner)
        }

        fn role_provider(e: &Env) -> Option<Address> {
            storage::get_instance::<Option<Address>>(e, &storage::InstanceKey::RoleProvider)
                .flatten()
        }
    }

    /// Authorise `caller` for `role_id`. `require_auth` first, then the role;
    /// an `ADMIN` holder passes every check. See `cmtat_types::auth`.
    pub fn require_role(e: &Env, caller: &Address, role_id: u64) -> Result<(), Error> {
        cmtat_types::auth::require_role::<Store>(e, caller, role_id).map_err(Error::from)
    }
}

#[contract]
pub struct RuleWhitelistContract;

#[contractimpl]
impl RuleWhitelistContract {
    // A constructor rather than a separate `initialize()` — same reasoning
    // as `cmtat-token` and `rule-engine`: no window in which the contract
    // exists, is reachable, and has no owner.
    /// Deploy-time construction.
    ///
    /// * `owner` — the built-in authority, used when `role_provider` is
    ///   `None` or does not recognise the caller.
    /// * `role_provider` — optional. `None` means the owner is the sole
    ///   authority.
    ///
    /// `allow_mint`/`allow_burn` both start `true`; the whitelist itself
    /// starts empty.
    pub fn __constructor(
        e: Env,
        owner: Address,
        role_provider: Option<Address>,
    ) -> Result<(), Error> {
        if storage::is_initialised(&e) {
            return Err(Error::AlreadyInitialised);
        }

        storage::set_instance(&e, &storage::InstanceKey::Owner, &owner);
        storage::set_instance(&e, &storage::InstanceKey::RoleProvider, &role_provider);
        storage::set_allow_mint(&e, true);
        storage::set_allow_burn(&e, true);
        storage::extend_instance(&e);

        Constructed { owner, role_provider }.publish(&e);
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Whitelist management — three authorities, matching the reference.
    // `RuleWhitelist.sol` gates `addAddresses` on `ADDRESS_LIST_ADD_ROLE`,
    // `removeAddresses` on `ADDRESS_LIST_REMOVE_ROLE`, and the mint/burn flags
    // on `DEFAULT_ADMIN_ROLE`. Collapsing them onto one role would widen what
    // a whitelist grant confers; the split keeps least privilege and needs no
    // divergence row.
    // -----------------------------------------------------------------------

    // Matches the reference's `addAddresses`.
    /// Add `accounts` to the whitelist. Idempotent per entry — an
    /// already-listed address is skipped silently rather than rejecting the
    /// whole batch.
    pub fn add_to_whitelist(e: Env, caller: Address, accounts: Vec<Address>) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::WHITELIST_ADD)?;

        for account in accounts.iter() {
            storage::set_whitelisted(&e, &account, true);
        }
        AddressesWhitelisted { caller, accounts }.publish(&e);
        Ok(())
    }

    // Matches the reference's `removeAddresses`.
    /// Remove `accounts` from the whitelist. Idempotent per entry — an
    /// address that was never listed is skipped silently.
    pub fn remove_from_whitelist(
        e: Env,
        caller: Address,
        accounts: Vec<Address>,
    ) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::WHITELIST_REMOVE)?;

        for account in accounts.iter() {
            storage::set_whitelisted(&e, &account, false);
        }
        AddressesRemovedFromWhitelist { caller, accounts }.publish(&e);
        Ok(())
    }

    // Matches the reference's `isAddressListed`/`isVerified`, and lets a
    // wallet pre-flight off-chain.
    /// Is `account` whitelisted? A public, unauthenticated view.
    pub fn is_whitelisted(e: Env, account: Address) -> bool {
        storage::extend_instance(&e);
        storage::is_whitelisted(&e, &account)
    }

    // An issuer can permanently close issuance while still permitting
    // redemptions via [`Self::set_allow_burn`] — see the module doc comment.
    /// Permit or forbid the mint gate (`can_create`) from succeeding at all,
    /// independent of whitelist membership.
    pub fn set_allow_mint(e: Env, caller: Address, allow: bool) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::ADMIN)?;

        storage::set_allow_mint(&e, allow);
        AllowMintSet { caller, allow }.publish(&e);
        Ok(())
    }

    /// The burn-side counterpart of [`Self::set_allow_mint`].
    pub fn set_allow_burn(e: Env, caller: Address, allow: bool) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::ADMIN)?;

        storage::set_allow_burn(&e, allow);
        AllowBurnSet { caller, allow }.publish(&e);
        Ok(())
    }

    /// Whether the mint gate may currently succeed at all.
    pub fn allow_mint(e: Env) -> bool {
        storage::extend_instance(&e);
        storage::allow_mint(&e)
    }

    /// Whether the burn gate may currently succeed at all.
    pub fn allow_burn(e: Env) -> bool {
        storage::extend_instance(&e);
        storage::allow_burn(&e)
    }

    // -----------------------------------------------------------------------
    // Executor binding — `COMPLIANCE_MANAGER`
    // -----------------------------------------------------------------------
    //
    // Soroban has no `msg.sender`, so this rule cannot inspect who is calling
    // its notify hooks directly. Instead it stores the address of the one
    // rule engine authorised to invoke them, and each notify hook calls
    // `executor.require_auth()` — which succeeds only when the bound engine
    // is genuinely the caller (Soroban grants invoker auth to a contract for
    // the calls it directly makes), and fails for anyone calling the hook
    // directly. Without this, every hook would be a public, unauthenticated
    // entry point: any address could report a fabricated transfer and desynchronise
    // this rule's state without ever going through the engine that is
    // supposed to gate it.

    // Single-target, matching the reference's
    // `RuleMintAllowanceBase::bindToken` — see the module doc comment.
    /// Bind `executor` as the sole rule engine authorised to call this rule's
    /// notify hooks. Rejects a second binding while one is already held
    /// ([`Error::ExecutorAlreadyBound`]) — call [`Self::unbind_executor`]
    /// first to rebind.
    pub fn bind_executor(e: Env, caller: Address, executor: Address) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::COMPLIANCE_MANAGER)?;

        if storage::executor(&e).is_some() {
            return Err(Error::ExecutorAlreadyBound);
        }
        storage::set_executor(&e, &executor);
        ExecutorBound { caller, executor }.publish(&e);
        Ok(())
    }

    /// Unbind the current executor. [`Error::ExecutorNotSet`] if none is
    /// bound.
    // **`ADMIN`, not `COMPLIANCE_MANAGER`, and the asymmetry with
    // `bind_executor` is the point.**
    //
    // `bind_executor` already refuses while an executor is held, so the only
    // route to a *rebind* is through here. That makes unbind the whole attack:
    // a `COMPLIANCE_MANAGER` could unbind the engine, bind an address it
    // controls, then call the notify hooks directly — signing for itself, which
    // is exactly what `executor.require_auth()` asks for — and mutate this
    // rule's state at will. On `rule-conditional-transfer` that drives a
    // holder's approval count from 1 to 0.
    //
    // That is precisely the power this crate's own tests assert the role must
    // not have. Binding stays at `COMPLIANCE_MANAGER` because the first
    // binding is ordinary deployment wiring against a rule holding no state;
    // taking it away is the destructive half and needs the higher role.
    //
    // Residual, stated rather than hidden: `ADMIN` can still do this, and
    // nothing here checks the bound address is really an engine — a malicious
    // contract can impersonate one. The role boundary is the mitigation, not
    // the address check.
    pub fn unbind_executor(e: Env, caller: Address) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::ADMIN)?;

        let executor = storage::executor(&e).ok_or(Error::ExecutorNotSet)?;
        storage::clear_executor(&e);
        ExecutorUnbound { caller, executor }.publish(&e);
        Ok(())
    }

    /// The bound executor, or `None` if none is bound. A public,
    /// unauthenticated view.
    pub fn executor(e: Env) -> Option<Address> {
        storage::extend_instance(&e);
        storage::executor(&e)
    }
}

// ---------------------------------------------------------------------------
// The `cmtat_types::Rule` boundary
// ---------------------------------------------------------------------------

#[contractimpl]
impl Rule for RuleWhitelistContract {
    // `can_transfer` is never called for a mint or a burn — those reach
    // `can_create`/`can_destroy` through `cmtat_types::ComplianceHook`'s
    // explicit routing — so `from` and `to` here are always genuine
    // participants, matching the reference's "screen only the REAL
    // participants".
    /// Both `from` and `to` must be whitelisted.
    fn can_transfer(
        e: Env,
        _token: Address,
        from: AccountSnapshot,
        to: AccountSnapshot,
        _amount: i128,
        _kind: TransferKind,
    ) -> bool {
        storage::extend_instance(&e);
        if !storage::is_whitelisted(&e, &from.address) {
            return false;
        }
        storage::is_whitelisted(&e, &to.address)
    }

    /// Mint requires [`storage::allow_mint`] AND a whitelisted recipient.
    /// There is no sender to screen — mint has none.
    fn can_create(
        e: Env,
        _token: Address,
        to: AccountSnapshot,
        _amount: i128,
        _kind: TransferKind,
    ) -> bool {
        storage::extend_instance(&e);
        if !storage::allow_mint(&e) {
            return false;
        }
        storage::is_whitelisted(&e, &to.address)
    }

    /// Burn requires [`storage::allow_burn`] AND a whitelisted sender. There
    /// is no recipient to screen — burn has none.
    fn can_destroy(
        e: Env,
        _token: Address,
        from: AccountSnapshot,
        _amount: i128,
        _kind: TransferKind,
    ) -> bool {
        storage::extend_instance(&e);
        if !storage::allow_burn(&e) {
            return false;
        }
        storage::is_whitelisted(&e, &from.address)
    }

    // See the module doc comment for why this rule never needs to reject
    // here. A no-op body is not a reason to skip the auth guard — the next
    // stateful rule written against this template would copy whichever
    // shape it finds here.
    /// No-op with respect to the whitelist's own state. Still requires the
    /// bound executor's authorisation ([`Error::ExecutorNotSet`] if none is
    /// bound).
    fn transferred(
        e: Env,
        _token: Address,
        _from: AccountSnapshot,
        _to: AccountSnapshot,
        _amount: i128,
        _kind: TransferKind,
    ) {
        storage::extend_instance(&e);
        let executor = match storage::executor(&e) {
            Some(executor) => executor,
            None => panic_with_error!(&e, Error::ExecutorNotSet),
        };
        executor.require_auth();
    }

    /// No-op; see [`Self::transferred`].
    fn created(e: Env, _token: Address, _to: AccountSnapshot, _amount: i128, _kind: TransferKind) {
        storage::extend_instance(&e);
        let executor = match storage::executor(&e) {
            Some(executor) => executor,
            None => panic_with_error!(&e, Error::ExecutorNotSet),
        };
        executor.require_auth();
    }

    /// No-op; see [`Self::transferred`].
    fn destroyed(
        e: Env,
        _token: Address,
        _from: AccountSnapshot,
        _amount: i128,
        _kind: TransferKind,
    ) {
        storage::extend_instance(&e);
        let executor = match storage::executor(&e) {
            Some(executor) => executor,
            None => panic_with_error!(&e, Error::ExecutorNotSet),
        };
        executor.require_auth();
    }
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------
//
// Every privileged mutator carries the acting `caller` — an actor not
// recoverable from the event stream is not auditable, as on `cmtat-token`'s
// `AddressFrozen`/`ForcedTransfer`.

/// The rule was constructed. Records the configuration chosen at deploy time.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Constructed {
    #[topic]
    pub owner: Address,
    pub role_provider: Option<Address>,
}

/// `accounts` were added to the whitelist.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AddressesWhitelisted {
    pub caller: Address,
    pub accounts: Vec<Address>,
}

/// `accounts` were removed from the whitelist.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AddressesRemovedFromWhitelist {
    pub caller: Address,
    pub accounts: Vec<Address>,
}

/// The mint gate's permission flag was set.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AllowMintSet {
    pub caller: Address,
    pub allow: bool,
}

/// The burn gate's permission flag was set.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AllowBurnSet {
    pub caller: Address,
    pub allow: bool,
}

/// `executor` was bound as the sole rule engine authorised to call this
/// rule's notify hooks.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExecutorBound {
    #[topic]
    pub executor: Address,
    pub caller: Address,
}

/// `executor` was unbound.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExecutorUnbound {
    #[topic]
    pub executor: Address,
    pub caller: Address,
}
