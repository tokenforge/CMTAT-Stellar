//! Who may do what — this registry's binding of the shared check.
//!
//! **The check itself lives in `cmtat_types::auth`**, one implementation for
//! the token, the rule engine, both rules, the distribution vault and this
//! registry. Read that module: its header for the two paths and the built-in
//! owner, `has_role` for the admin fallback, `require_role` for the
//! `require_auth`-before-role-check ordering. Only what is genuinely
//! this registry's own is stated here.
//!
//! # Why this contract carries the ownership surface and the two rules do not
//!
//! `rule-whitelist` and `rule-conditional-transfer` deliberately trim
//! `propose_owner` / `accept_ownership` / `set_role_provider` away; this
//! registry keeps them, through the shared state machine in
//! `cmtat_types::ownership`.
//!
//! The rules can be trimmed because a rule is *reconstructible*: its state is
//! a membership list an issuer holds off-chain anyway, so a rule whose
//! authority is stranded is replaced by deploying another and re-registering
//! it with the engine. A registry is not, and the reason is one field —
//! `last_modified` is **stamped by the contract**, so it is evidence of
//! *when* a document changed. Re-adding a prospectus to a fresh registry
//! restamps every document with today's date and destroys exactly the record a
//! security token keeps documents for. That is the same argument the vault
//! makes about the money it holds, applied to evidence rather than value.
//!
//! `set_role_provider` follows for the reason it always does: it is the power
//! that has to survive a broken provider, and it is owner-gated so a provider
//! cannot replace itself.
//!
//! There is no `upgrade` authority here — this registry exposes no `upgrade`
//! entry point (only the token is upgradeable), so the owner's
//! authority is exactly those three.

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

/// This registry's binding of [`cmtat_types::auth`]: two instance reads, and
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
/// the registry.
pub fn accept_ownership(e: &Env, caller: &Address) -> Result<(), Error> {
    ownership::accept_ownership::<Store>(e, caller).map_err(Error::from)
}

/// Attach, replace or remove the role provider. Owner-gated: a provider able
/// to replace itself could lock the owner out of the registry's own authority
/// structure.
pub fn set_role_provider(
    e: &Env,
    caller: &Address,
    provider: Option<Address>,
) -> Result<(), Error> {
    ownership::set_role_provider::<Store>(e, caller, provider).map_err(Error::from)
}
