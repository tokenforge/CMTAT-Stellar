//! Who may do what — this contract's binding of the shared check.
//!
//! **The check itself lives in `cmtat_types::auth`**, in one implementation
//! shared by the seven contracts here that check roles. Read that module: its
//! header for the two paths, `has_role` for the admin fallback, `require_role`
//! for the `require_auth`-before-role-check ordering. Restating it here would
//! make a copy that a semantic change has to correct separately, with nothing
//! to catch a partial fix.
//!
//! The token has two ways to answer a role check:
//!
//! ```text
//! role provider attached  ->  provider.has_role(caller, role_id)
//! none                    ->  caller == admin  ||  built-in grant
//! ```
//!
//! The admin is the constructor's `owner`; the built-in grants are
//! [`crate::access`]'s. What is here is only what is genuinely this contract's
//! own:
//!
//! - [`Store`], binding the shared check to this contract's storage: two
//!   instance reads and the grant lookup.
//! - Thin wrappers mapping [`AuthError`] onto [`Error`] — error codes are
//!   permanent per contract and are deliberately not unified.
//! - The role-provider swap, which emits *this* contract's event.
//!
//! This is the only contract in the suite with an `upgrade` entry point, which
//! is why [`require_owner`] matters more here than elsewhere; the authority
//! rule itself is stated once, in `cmtat_types::auth`.

use soroban_sdk::{Address, Env};

use cmtat_types::auth::{AuthError, AuthStore};

use crate::errors::Error;
use crate::storage::{get_instance, set_instance, InstanceKey};

impl From<AuthError> for Error {
    fn from(err: AuthError) -> Self {
        match err {
            AuthError::Unauthorised => Error::Unauthorised,
            // The constructor always writes the owner, so on the token a missing
            // one means the admin renounced.
            AuthError::NotInitialised => Error::AdminNotSet,
        }
    }
}

/// This contract's binding of [`cmtat_types::auth`]: two instance reads and
/// the built-in grant lookup. The keys stay here rather than moving into the shared crate —
/// they are this contract's own data format, and a renamed variant orphans
/// every entry already written (`storage.rs`).
pub struct Store;

impl AuthStore for Store {
    fn owner(e: &Env) -> Option<Address> {
        get_instance(e, &InstanceKey::Owner)
    }

    fn role_provider(e: &Env) -> Option<Address> {
        get_instance::<Option<Address>>(e, &InstanceKey::RoleProvider).flatten()
    }

    fn built_in_grant(e: &Env, account: &Address, role_id: u64) -> bool {
        crate::access::holds(e, account, role_id)
    }
}

/// The configured role provider, if any.
pub fn role_provider(e: &Env) -> Option<Address> {
    <Store as AuthStore>::role_provider(e)
}

/// True if `account` holds `role_id`. A view, with no `require_auth`; it can
/// still trap when a configured role provider is unreachable
/// (`cmtat_types::auth::has_role`). See there too for why an `ADMIN` holder
/// passes every check.
pub fn has_role(e: &Env, account: &Address, role_id: u64) -> bool {
    cmtat_types::auth::has_role::<Store>(e, account, role_id)
}

/// Authorise `caller` for `role_id`. `require_auth` first, then the role.
pub fn require_role(e: &Env, caller: &Address, role_id: u64) -> Result<(), Error> {
    cmtat_types::auth::require_role::<Store>(e, caller, role_id).map_err(Error::from)
}

/// Authorise `caller` as the admin, regardless of any configured provider.
/// Used for upgrade and for the role-provider swap — the powers that must
/// survive a broken provider.
pub fn require_owner(e: &Env, caller: &Address) -> Result<(), Error> {
    cmtat_types::auth::require_owner::<Store>(e, caller).map_err(Error::from)
}

// Admin-gated rather than role-gated: a provider that can replace itself could
// lock the admin out of the contract's authority structure.
//
// Attaching is refused while any built-in grant exists. Built-in grants would
// otherwise sit inert behind the provider and return to force, unreviewed, the
// moment it is detached. Detaching is never refused.
/// Attach, replace or remove the role provider.
pub fn set_role_provider(
    e: &Env,
    caller: &Address,
    provider: Option<Address>,
) -> Result<(), Error> {
    require_owner(e, caller)?;
    if provider.is_some() && crate::access::any_grants(e) {
        return Err(Error::BuiltInRolesNotEmpty);
    }
    set_instance(e, &InstanceKey::RoleProvider, &provider);
    crate::events::RoleProviderSet { provider }.publish(e);
    Ok(())
}
