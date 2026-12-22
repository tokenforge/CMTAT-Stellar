//! Rule engine: a registry of independent rule contracts a CMTAT token
//! consults on every transfer, mint and burn. Not one of the spec's 42
//! numbered items — the mechanism items 21-23 are built on.
//!
//! # Shape
//!
//! An issuer composes a rule *set*; neither this contract nor the token is
//! rebuilt to change a rule. Rules are consulted in registration order,
//! short-circuiting on the first rejection — order is observable, and
//! `set_rules` replacing the whole list is the way to reorder (`registry.rs`).
//! The boundary types and both client traits ([`cmtat_types::RuleEngine`],
//! [`cmtat_types::Rule`]) live in `cmtat_types` because they cross the
//! token/engine and engine/rule contract boundaries.
//!
//! # What this contract is not
//!
//! It holds no compliance policy of its own — every decision is delegated to
//! the registered rules, in order, ANDed together (`hooks.rs`). It is a
//! registry and a dispatcher, nothing more, matching the reference's own
//! `RuleEngineBase` + `RulesManagementModule` + `TokenBindingModule` split
//! (adapted here into `registry.rs` + `hooks.rs` + `auth.rs`).
//!
//! # Authorisation
//!
//! Mirrors `cmtat-token/src/auth.rs` exactly: a built-in owner set at
//! construction, an optional role provider, and an account holding
//! [`cmtat_types::roles::ADMIN`] passing every role check. See `auth.rs`.

#![no_std]

mod auth;
mod errors;
mod hooks;
mod registry;
mod storage;

#[cfg(test)]
mod test;

pub use errors::Error;
pub use storage::DEFAULT_MAX_RULES;

use soroban_sdk::{contract, contractevent, contractimpl, Address, Env, Vec};

use storage::{is_initialised, set_instance, InstanceKey};

// The ownership events are `cmtat_types::ownership`'s, shared by the four
// contracts that hand over ownership.
pub use cmtat_types::ownership::{
    OwnershipTransferProposed, OwnershipTransferred, RoleProviderSet,
};

#[contract]
pub struct RuleEngineContract;

#[contractimpl]
impl RuleEngineContract {
    // A constructor rather than a separate `initialize()`, same reasoning as
    // `cmtat-token`'s: no window in which the contract exists, is reachable,
    // and has no owner. `owner` is the built-in authority for this engine, as
    // in `cmtat-token`. `DEFAULT_MAX_RULES` is CMTA's own default, not
    // OpenZeppelin's fixed `MAX_MODULES = 20`.
    /// Deploy-time construction.
    ///
    /// * `owner` — the built-in authority.
    /// * `role_provider` — optional. `None` means the owner is the sole
    ///   authority; this engine must work with none configured.
    ///
    /// The rule cap starts at [`DEFAULT_MAX_RULES`] and the rule list starts
    /// empty.
    pub fn __constructor(
        e: Env,
        owner: Address,
        role_provider: Option<Address>,
    ) -> Result<(), Error> {
        if is_initialised(&e) {
            return Err(Error::AlreadyInitialised);
        }

        set_instance(&e, &InstanceKey::Owner, &owner);
        set_instance(&e, &InstanceKey::RoleProvider, &role_provider);
        set_instance(&e, &InstanceKey::Rules, &Vec::<Address>::new(&e));
        set_instance(&e, &InstanceKey::MaxRules, &DEFAULT_MAX_RULES);
        storage::extend_instance(&e);

        Constructed { owner, role_provider, max_rules: DEFAULT_MAX_RULES }.publish(&e);
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Ownership and the role provider — mirrors `cmtat-token`'s
    // owner-or-provider model
    // -----------------------------------------------------------------------

    /// The built-in owner.
    pub fn owner(e: Env) -> Result<Address, Error> {
        storage::extend_instance(&e);
        auth::owner(&e)
    }

    /// The address offered ownership, while the offer is open. An expired
    /// offer reads as none.
    pub fn pending_owner(e: Env) -> Option<Address> {
        storage::extend_instance(&e);
        auth::pending_owner(&e)
    }

    /// The configured role provider, if any.
    pub fn role_provider(e: Env) -> Option<Address> {
        storage::extend_instance(&e);
        auth::role_provider(&e)
    }

    /// Does `account` hold `role_id`? Answers in both configurations, same as
    /// `cmtat-token::has_role`.
    pub fn has_role(e: Env, account: Address, role_id: u64) -> bool {
        storage::extend_instance(&e);
        auth::has_role(&e, &account, role_id)
    }

    /// Offer ownership to `new_owner` until the ledger `live_until_ledger`.
    /// Owner only. Nothing changes until they accept; a `live_until_ledger` of
    /// 0 withdraws the offer to `new_owner`.
    pub fn transfer_ownership(
        e: Env,
        caller: Address,
        new_owner: Address,
        live_until_ledger: u32,
    ) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::propose_owner(&e, &caller, &new_owner, live_until_ledger)
    }

    /// Accept a proposed ownership transfer. Step two of two.
    pub fn accept_ownership(e: Env, caller: Address) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::accept_ownership(&e, &caller)
    }

    /// Attach, replace or remove the role provider. Owner-gated.
    pub fn set_role_provider(
        e: Env,
        caller: Address,
        provider: Option<Address>,
    ) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::set_role_provider(&e, &caller, provider)
    }
}

// ---------------------------------------------------------------------------
// Events — ownership and the role provider
// ---------------------------------------------------------------------------
//
// Rule- and binding-related events live in `registry.rs`, next to the entry
// points that emit them.

/// The engine was constructed. Records the configuration chosen at deploy
/// time, so it is discoverable from the event stream rather than only by
/// reading state.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Constructed {
    #[topic]
    pub owner: Address,
    pub role_provider: Option<Address>,
    pub max_rules: u32,
}
