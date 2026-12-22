//! Who may do what — this engine's binding of the shared check.
//!
//! **The check itself lives in `cmtat_types::auth`**, one implementation for
//! the token, the rule engine, both rules, the distribution vault, the
//! document registry and this engine. Read that module: its header for the two
//! paths and the built-in owner, `has_role` for the admin fallback,
//! `require_role` for the `require_auth`-before-role-check ordering.
//! Only what is genuinely this engine's own is stated here.
//!
//! # Why this contract carries the full ownership surface
//!
//! `rule-whitelist` and `rule-conditional-transfer` trim `propose_owner` /
//! `accept_ownership` / `set_role_provider` away. This engine keeps them, as
//! the vault, the rule engine and the document registry do, through the shared
//! state machine in `cmtat_types::ownership`.
//!
//! A rule is reconstructible — its state is a membership list the issuer holds
//! off-chain — so a rule with stranded authority is replaced by deploying
//! another. This engine is the opposite extreme: its state is **entitlement
//! evidence that cannot be recreated at all**. Snapshots are forward-only,
//! so a record date that has passed can never be scheduled again. Losing
//! administrative control of this contract does not cost an issuer a
//! redeployment; it costs them the ability to schedule the next record date on
//! a token whose past ones are locked inside a contract they can no longer
//! govern.
//!
//! So the two-step transfer and the provider swap both stay, and
//! `set_role_provider` is owner-gated for the reason it always is: it is the
//! power that has to survive a broken provider, and a provider able to replace
//! itself could lock the owner out.
//!
//! There is no `upgrade` authority here — this engine exposes no `upgrade`
//! entry point (only the token has one), so the owner's
//! authority is exactly those three.
//!
//! **The bound token is not part of any of this.** It is authenticated in
//! `lib.rs` against the address stored at construction, never through a role:
//! the write hook's caller is a contract, not a party an issuer grants
//! anything to.

use soroban_sdk::{Address, Env};

use cmtat_types::auth::{AuthError, AuthStore};
use cmtat_types::ownership::{self, OwnershipError, OwnershipStore};

use crate::errors::Error;
use crate::storage::{get_instance, set_instance, InstanceKey};

impl From<AuthError> for Error {
    fn from(err: AuthError) -> Self {
        match err {
            AuthError::Unauthorised => Error::Unauthorised,
            AuthError::NotInitialised => Error::NotInitialised,
        }
    }
}

/// This engine's binding of [`cmtat_types::auth`]: two instance reads, and
/// nothing else. The keys stay here — they are this contract's own data
/// format (`storage.rs`).
pub struct Store;

impl AuthStore for Store {
    fn owner(e: &Env) -> Option<Address> {
        get_instance(e, &InstanceKey::Owner)
    }

    fn role_provider(e: &Env) -> Option<Address> {
        get_instance::<Option<Address>>(e, &InstanceKey::RoleProvider).flatten()
    }
}

/// The built-in owner. [`Error::NotInitialised`] before construction.
pub fn owner(e: &Env) -> Result<Address, Error> {
    <Store as AuthStore>::owner(e).ok_or(Error::NotInitialised)
}

/// The configured role provider, if any.
pub fn role_provider(e: &Env) -> Option<Address> {
    <Store as AuthStore>::role_provider(e)
}

/// True if `account` holds `role_id`. A view, with no `require_auth`; it can
/// still trap when a configured role provider is unreachable
/// (`cmtat_types::auth::has_role`).
pub fn has_role(e: &Env, account: &Address, role_id: u64) -> bool {
    cmtat_types::auth::has_role::<Store>(e, account, role_id)
}

/// Authorise `caller` for `role_id`. `require_auth` first, then the role.
pub fn require_role(e: &Env, caller: &Address, role_id: u64) -> Result<(), Error> {
    cmtat_types::auth::require_role::<Store>(e, caller, role_id).map_err(Error::from)
}

impl OwnershipStore for Store {
    fn set_owner(e: &Env, owner: &Address) {
        set_instance(e, &InstanceKey::Owner, owner);
    }

    fn pending_owner(e: &Env) -> Option<(Address, u32)> {
        get_instance(e, &InstanceKey::PendingOwner)
    }

    fn set_pending_owner(e: &Env, proposed: &Address, live_until_ledger: u32) {
        set_instance(e, &InstanceKey::PendingOwner, &(proposed.clone(), live_until_ledger));
    }

    fn clear_pending_owner(e: &Env) {
        e.storage().instance().remove(&InstanceKey::PendingOwner);
    }

    fn set_role_provider(e: &Env, provider: &Option<Address>) {
        set_instance(e, &InstanceKey::RoleProvider, provider);
    }
}

impl From<OwnershipError> for Error {
    fn from(err: OwnershipError) -> Self {
        match err {
            OwnershipError::Auth(err) => Error::from(err),
            OwnershipError::NotPendingOwner => Error::NotPendingOwner,
            OwnershipError::TransferExpired => Error::TransferExpired,
            OwnershipError::InvalidLiveUntilLedger => Error::InvalidLiveUntilLedger,
        }
    }
}

// ---------------------------------------------------------------------------
// Ownership transfer and the provider swap — `cmtat_types::ownership`
// ---------------------------------------------------------------------------

/// The pending owner, while the offer is open.
pub fn pending_owner(e: &Env) -> Option<Address> {
    ownership::open_offer::<Store>(e)
}

/// Offer ownership until `live_until_ledger`; 0 withdraws the offer. Nothing
/// changes until the proposed owner accepts.
pub fn propose_owner(
    e: &Env,
    caller: &Address,
    proposed: &Address,
    live_until_ledger: u32,
) -> Result<(), Error> {
    ownership::propose_owner::<Store>(e, caller, proposed, live_until_ledger).map_err(Error::from)
}

/// Accept a proposed ownership transfer. Two steps, so a typo cannot strand
/// the engine.
pub fn accept_ownership(e: &Env, caller: &Address) -> Result<(), Error> {
    ownership::accept_ownership::<Store>(e, caller).map_err(Error::from)
}

/// Attach, replace or remove the role provider. Owner-gated: a provider able
/// to replace itself could lock the owner out of the engine's own authority
/// structure.
pub fn set_role_provider(
    e: &Env,
    caller: &Address,
    provider: Option<Address>,
) -> Result<(), Error> {
    ownership::set_role_provider::<Store>(e, caller, provider).map_err(Error::from)
}
