//! The token's built-in access control: named roles, role admins and the
//! admin handover, with OpenZeppelin's function and event shapes.
//!
//! Adapted from OpenZeppelin stellar-contracts, `packages/access/src/
//! access_control/{mod,storage}.rs` and `role_transfer/storage.rs` (MIT), at
//! the v0.8.0 release (`ddc327e`, on soroban-sdk 28); the signatures match the
//! earlier `main` commits 3710163 and `ce5c568`.
//! https://github.com/OpenZeppelin/stellar-contracts
//!
//! # What differs from the original, and why
//!
//! - **Roles are stored by id and addressed by name.** The OpenZeppelin
//!   functions take a `Symbol`; the provider interface, the checks
//!   throughout this crate and the storage keep `u64` ids. The table that joins
//!   them is [`cmtat_types::roles::NAMED`], and a name outside it — or outside
//!   the subset this build checks, [`is_checked`] — is refused with
//!   [`Error::UnknownRole`], because a grant under a name nothing checks would
//!   succeed and confer nothing. `admin` is the one extra name, taken by
//!   `has_role` alone; every call that changes an assignment refuses it with
//!   [`Error::AdminNotGrantable`].
//! - **The admin is the constructor's `owner`**, kept under
//!   [`InstanceKey::Owner`]. It holds every role in every check
//!   (`cmtat_types::auth::has_role`) without being a member of any.
//! - **A role provider replaces all of this.** With one attached every
//!   function that reads or changes assignments refuses with
//!   [`Error::RolesManagedByProvider`]; the admin functions keep working. A
//!   refusal and not a forward, because forwarding would split one model
//!   across two contracts: a grant made on the provider emits nothing here.
//! - **The pending admin is an instance entry with an explicit expiry**, where
//!   the original uses a temporary entry whose TTL is the expiry. Nothing in
//!   this contract is temporary (`storage.rs`, rule 2), and the code checks the
//!   expiry itself, as it does for allowances.
//! - **No `ExistingRoles` list and no `MAX_ROLES`.** The table is fixed and
//!   short, so [`existing_roles`] derives the list from the member counts and
//!   the cap cannot be reached.
//! - **Results, not panics.** Each refusal is an [`Error`] under the token's
//!   own band (divergence D-50).
//!
//! # `has_role` and the sentinel
//!
//! `has_role` returns the member index where the account is an explicit member,
//! and `u32::MAX` for an account that holds the role without a member entry:
//! the admin, or any holder while a provider is attached. `u32::MAX` is never
//! a valid index, since a role cannot have that many members.

use soroban_sdk::{contractimpl, Address, Env, Symbol, Vec};

use cmtat_types::roles;

use crate::errors::Error;
use crate::storage::{get_instance, set_instance, DataKey, InstanceKey};
use crate::{auth, events, ttl, CmtatToken, CmtatTokenArgs, CmtatTokenClient};

/// `has_role`'s answer for a holder with no member entry.
pub const NO_MEMBER_ENTRY: u32 = u32::MAX;

// ---------------------------------------------------------------------------
// The role table
// ---------------------------------------------------------------------------

// The subset of [`roles::NAMED`] this build checks. Light has no document
// registry, rule engine or partial freeze, and only the debt build has debt
// authority: a grant of a role the build never checks would confer nothing,
// which is what `UnknownRole` exists to refuse.
fn is_checked(role_id: u64) -> bool {
    match role_id {
        roles::MINTER
        | roles::BURNER
        | roles::BURNER_FROM
        | roles::BURNER_SELF
        | roles::PAUSER
        | roles::ENFORCER
        | roles::FORCED_TRANSFER
        | roles::SNAPSHOOTER
        | roles::EXTRA_INFORMATION => true,
        #[cfg(feature = "standard")]
        roles::ERC20_ENFORCER | roles::DOCUMENT | roles::RULE_ENGINE_MANAGER => true,
        #[cfg(feature = "debt")]
        roles::DEBT => true,
        _ => false,
    }
}

// Each probe builds a `Symbol` from the table's text: a long name is a host
// object, so there is no constant to compare against.
fn lookup(e: &Env, role: &Symbol) -> Option<u64> {
    roles::NAMED
        .iter()
        .find(|(id, name)| is_checked(*id) && Symbol::new(e, name) == *role)
        .map(|(id, _)| *id)
}

fn is_admin_name(e: &Env, role: &Symbol) -> bool {
    Symbol::new(e, roles::ADMIN_NAME) == *role
}

// The role a mutator acts on: `admin` is refused with its own error, an
// unknown name with `UnknownRole`.
fn role_id(e: &Env, role: &Symbol) -> Result<u64, Error> {
    if is_admin_name(e, role) {
        return Err(Error::AdminNotGrantable);
    }
    lookup(e, role).ok_or(Error::UnknownRole)
}

fn role_symbol(e: &Env, role_id: u64) -> Symbol {
    // Only ids that passed `is_checked` are stored, and those are all named.
    Symbol::new(e, roles::name_of(role_id).unwrap_or(""))
}

fn require_built_in(e: &Env) -> Result<(), Error> {
    if auth::role_provider(e).is_some() {
        return Err(Error::RolesManagedByProvider);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Assignments
// ---------------------------------------------------------------------------

fn admin(e: &Env) -> Option<Address> {
    get_instance(e, &InstanceKey::Owner)
}

fn member_index(e: &Env, account: &Address, role_id: u64) -> Option<u32> {
    ttl::get(e, &DataKey::RoleMember(account.clone(), role_id))
}

fn member_count(e: &Env, role_id: u64) -> u32 {
    ttl::get(e, &DataKey::RoleCount(role_id)).unwrap_or(0)
}

/// True if `account` is an explicit member of `role_id`. The admin's implicit
/// authority is `cmtat_types::auth::has_role`'s, not this function's.
pub fn holds(e: &Env, account: &Address, role_id: u64) -> bool {
    member_index(e, account, role_id).is_some()
}

/// True if any built-in role has a member.
pub fn any_grants(e: &Env) -> bool {
    roles::NAMED.iter().any(|(id, _)| is_checked(*id) && member_count(e, *id) > 0)
}

fn add_member(e: &Env, account: &Address, role_id: u64) {
    let count = member_count(e, role_id);
    ttl::set(e, &DataKey::RoleAccount(role_id, count), account);
    ttl::set(e, &DataKey::RoleMember(account.clone(), role_id), &count);
    ttl::set(e, &DataKey::RoleCount(role_id), &(count + 1));
}

// Swap-remove: the last member takes the removed member's index, so the list
// stays dense and `get_role_member` needs no tombstones.
fn remove_member(e: &Env, account: &Address, role_id: u64) -> Result<(), Error> {
    let index = member_index(e, account, role_id).ok_or(Error::RoleNotHeld)?;
    let last_index = member_count(e, role_id) - 1;
    let last_key = DataKey::RoleAccount(role_id, last_index);

    if index != last_index {
        let last: Address = ttl::get(e, &last_key).ok_or(Error::IndexOutOfBounds)?;
        ttl::set(e, &DataKey::RoleAccount(role_id, index), &last);
        ttl::set(e, &DataKey::RoleMember(last, role_id), &index);
    }
    ttl::remove(e, &last_key);
    ttl::remove(e, &DataKey::RoleMember(account.clone(), role_id));
    // Written as zero, not removed: an absent count then means only "never
    // granted, or archived", which `tools/cli` can act on.
    ttl::set(e, &DataKey::RoleCount(role_id), &last_index);
    Ok(())
}

// The admin, or a holder of the role's admin role.
fn require_admin_or_role_admin(e: &Env, role_id: u64, caller: &Address) -> Result<(), Error> {
    if admin(e).as_ref() == Some(caller) {
        return Ok(());
    }
    match ttl::get::<u64>(e, &DataKey::RoleAdmin(role_id)) {
        Some(admin_role) if holds(e, caller, admin_role) => Ok(()),
        _ => Err(Error::Unauthorised),
    }
}

// Authenticates the stored admin. `AdminNotSet` once it has renounced.
fn enforce_admin_auth(e: &Env) -> Result<Address, Error> {
    let admin = admin(e).ok_or(Error::AdminNotSet)?;
    admin.require_auth();
    Ok(admin)
}

// ---------------------------------------------------------------------------
// The admin handover
// ---------------------------------------------------------------------------

// The offer, if it is still open. An expired offer reads as absent.
fn open_offer(e: &Env) -> Option<(Address, u32)> {
    get_instance::<(Address, u32)>(e, &InstanceKey::PendingOwner)
        .filter(|(_, live_until)| e.ledger().sequence() <= *live_until)
}

fn transfer_admin(e: &Env, new_admin: &Address, live_until_ledger: u32) -> Result<(), Error> {
    let current = enforce_admin_auth(e)?;

    if live_until_ledger == 0 {
        match open_offer(e) {
            None => return Err(Error::NoPendingTransfer),
            Some((pending, _)) if pending != *new_admin => {
                return Err(Error::InvalidPendingAccount)
            }
            Some(_) => {}
        }
        e.storage().instance().remove(&InstanceKey::PendingOwner);
    } else {
        if live_until_ledger < e.ledger().sequence()
            || live_until_ledger > e.ledger().max_live_until_ledger()
        {
            return Err(Error::InvalidTransferLiveUntilLedger);
        }
        set_instance(e, &InstanceKey::PendingOwner, &(new_admin.clone(), live_until_ledger));
    }

    events::AdminTransferInitiated {
        current_admin: current,
        new_admin: new_admin.clone(),
        live_until_ledger,
    }
    .publish(e);
    Ok(())
}

fn accept_transfer(e: &Env) -> Result<(), Error> {
    let previous = admin(e).ok_or(Error::AdminNotSet)?;
    let (pending, live_until) = get_instance::<(Address, u32)>(e, &InstanceKey::PendingOwner)
        .ok_or(Error::NoPendingTransfer)?;
    if e.ledger().sequence() > live_until {
        return Err(Error::TransferExpired);
    }
    pending.require_auth();

    e.storage().instance().remove(&InstanceKey::PendingOwner);
    set_instance(e, &InstanceKey::Owner, &pending);

    events::AdminTransferCompleted { new_admin: pending, previous_admin: previous }.publish(e);
    Ok(())
}

fn renounce(e: &Env) -> Result<(), Error> {
    let current = enforce_admin_auth(e)?;
    if open_offer(e).is_some() {
        return Err(Error::TransferInProgress);
    }
    e.storage().instance().remove(&InstanceKey::Owner);
    events::AdminRenounced { admin: current }.publish(e);
    Ok(())
}

// ---------------------------------------------------------------------------
// The exported surface
// ---------------------------------------------------------------------------

#[contractimpl]
impl CmtatToken {
    // Public and unauthenticated: Soroban contract data is readable regardless,
    // so restricting this would buy nothing, and the spec's guidance for the
    // "know" functions is that on a public ledger they be open to everyone.
    // Item 26. A name this build does not grant reads as not held, as an
    // unrecognised role does in any view.
    /// The member index if `account` holds `role`, `u32::MAX` if it holds it
    /// without a member entry (the admin, or any holder while a role provider
    /// is attached), `None` if it does not hold it. `admin` asks whether
    /// `account` is the admin (with a provider, holds its `ADMIN`). Spec item 26.
    pub fn has_role(e: Env, account: Address, role: Symbol) -> Option<u32> {
        ttl::extend_instance(&e);
        // `admin` is the one name only this function takes: the admin, and with
        // a provider the provider's `ADMIN` holders.
        let id = if is_admin_name(&e, &role) { roles::ADMIN } else { lookup(&e, &role)? };
        if auth::role_provider(&e).is_some() {
            return auth::has_role(&e, &account, id).then_some(NO_MEMBER_ENTRY);
        }
        member_index(&e, &account, id)
            .or_else(|| (admin(&e).as_ref() == Some(&account)).then_some(NO_MEMBER_ENTRY))
    }

    /// The roles that currently have a member. Refused while a role provider
    /// is attached.
    pub fn get_existing_roles(e: Env) -> Result<Vec<Symbol>, Error> {
        ttl::extend_instance(&e);
        require_built_in(&e)?;
        let mut out = Vec::new(&e);
        for (id, _) in roles::NAMED.iter() {
            if is_checked(*id) && member_count(&e, *id) > 0 {
                out.push_back(role_symbol(&e, *id));
            }
        }
        Ok(out)
    }

    /// How many accounts are members of `role`. Refused while a role provider
    /// is attached.
    pub fn get_role_member_count(e: Env, role: Symbol) -> Result<u32, Error> {
        ttl::extend_instance(&e);
        require_built_in(&e)?;
        Ok(lookup(&e, &role).map(|id| member_count(&e, id)).unwrap_or(0))
    }

    /// The member of `role` at `index`. Rejects an index past the last member.
    /// Refused while a role provider is attached.
    pub fn get_role_member(e: Env, role: Symbol, index: u32) -> Result<Address, Error> {
        ttl::extend_instance(&e);
        require_built_in(&e)?;
        let id = lookup(&e, &role).ok_or(Error::IndexOutOfBounds)?;
        ttl::get(&e, &DataKey::RoleAccount(id, index)).ok_or(Error::IndexOutOfBounds)
    }

    /// The role whose holders may grant and revoke `role`, if one is set.
    /// Refused while a role provider is attached.
    pub fn get_role_admin(e: Env, role: Symbol) -> Result<Option<Symbol>, Error> {
        ttl::extend_instance(&e);
        require_built_in(&e)?;
        Ok(lookup(&e, &role)
            .and_then(|id| ttl::get::<u64>(&e, &DataKey::RoleAdmin(id)))
            .map(|admin_role| role_symbol(&e, admin_role)))
    }

    /// The admin, or `None` once it has renounced.
    pub fn get_admin(e: Env) -> Option<Address> {
        ttl::extend_instance(&e);
        admin(&e)
    }

    // Granting a role the account already holds succeeds without an event, as
    // in OpenZeppelin's module.
    /// Grant `role` to `account`. `caller` must be the admin or hold the
    /// role's admin role. Rejects an unknown role name. Refused while a role
    /// provider is attached.
    pub fn grant_role(
        e: Env,
        account: Address,
        role: Symbol,
        caller: Address,
    ) -> Result<(), Error> {
        ttl::extend_instance(&e);
        require_built_in(&e)?;
        caller.require_auth();
        let id = role_id(&e, &role)?;
        require_admin_or_role_admin(&e, id, &caller)?;
        if holds(&e, &account, id) {
            return Ok(());
        }
        add_member(&e, &account, id);
        events::RoleGranted { role, account, caller }.publish(&e);
        Ok(())
    }

    /// Revoke `role` from `account`. `caller` must be the admin or hold the
    /// role's admin role. Rejects an account that is not a member, the admin
    /// included: its authority is not a grant. Refused while a role provider
    /// is attached.
    pub fn revoke_role(
        e: Env,
        account: Address,
        role: Symbol,
        caller: Address,
    ) -> Result<(), Error> {
        ttl::extend_instance(&e);
        require_built_in(&e)?;
        caller.require_auth();
        let id = role_id(&e, &role)?;
        require_admin_or_role_admin(&e, id, &caller)?;
        remove_member(&e, &account, id)?;
        events::RoleRevoked { role, account, caller }.publish(&e);
        Ok(())
    }

    /// Give up `role`, which `caller` holds. Refused while a role provider is
    /// attached.
    pub fn renounce_role(e: Env, role: Symbol, caller: Address) -> Result<(), Error> {
        ttl::extend_instance(&e);
        require_built_in(&e)?;
        caller.require_auth();
        let id = role_id(&e, &role)?;
        remove_member(&e, &caller, id)?;
        events::RoleRevoked { role, account: caller.clone(), caller }.publish(&e);
        Ok(())
    }

    /// Let holders of `admin_role` grant and revoke `role`. Admin only.
    /// Refused while a role provider is attached.
    pub fn set_role_admin(e: Env, role: Symbol, admin_role: Symbol) -> Result<(), Error> {
        ttl::extend_instance(&e);
        require_built_in(&e)?;
        enforce_admin_auth(&e)?;
        let id = role_id(&e, &role)?;
        let admin_id = role_id(&e, &admin_role)?;

        let key = DataKey::RoleAdmin(id);
        let previous = match ttl::get::<u64>(&e, &key) {
            Some(previous) => role_symbol(&e, previous),
            None => Symbol::new(&e, ""),
        };
        ttl::set(&e, &key, &admin_id);
        events::RoleAdminChanged {
            role,
            previous_admin_role: previous,
            new_admin_role: admin_role,
        }
        .publish(&e);
        Ok(())
    }

    // Step one of two: a handover to a mistyped address would hand the upgrade
    // authority — the one power that survives a broken provider — to an
    // address nobody controls.
    /// Offer the admin role to `new_admin` until `live_until_ledger`. Nothing
    /// changes until they accept; a `live_until_ledger` of 0 cancels the offer
    /// to `new_admin`. Admin only.
    pub fn transfer_admin_role(
        e: Env,
        new_admin: Address,
        live_until_ledger: u32,
    ) -> Result<(), Error> {
        ttl::extend_instance(&e);
        transfer_admin(&e, &new_admin, live_until_ledger)
    }

    /// Accept the pending admin offer. Authorised by the account offered.
    /// Rejects a missing or expired offer.
    pub fn accept_admin_transfer(e: Env) -> Result<(), Error> {
        ttl::extend_instance(&e);
        accept_transfer(&e)
    }

    /// Give up the admin role for good: every admin-gated call, upgrade
    /// included, then fails. Admin only; rejected while an offer is open.
    pub fn renounce_admin(e: Env) -> Result<(), Error> {
        ttl::extend_instance(&e);
        renounce(&e)
    }
}
