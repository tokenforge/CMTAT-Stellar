//! The authorisation check, written once.
//!
//! # Two paths, and every contract here works with either
//!
//! ```text
//! provider configured  ->  provider.has_role(caller, role_id)
//! no provider          ->  caller == owner  ||  built-in grant(role_id, caller)
//! ```
//!
//! The built-in grant is the contract's own, if it keeps any: the token holds
//! OpenZeppelin-shaped role assignments and answers it through
//! [`AuthStore::built_in_grant`]. Every other contract keeps none and answers
//! `false`, so for them the second path is the owner alone.
//!
//! Authorization (items 24-26) is an **optional** module, but pausing,
//! freezing and minting are mandatory functionality. Routing every privileged
//! action through an external role provider would leave a mandatory-only
//! deployment with nobody able to do any of them — unusable in exactly the
//! configuration spec §2.6 cares most about, where tokens serve as pointers
//! and only the mandatory functions are used. Hence the built-in owner.
//!
//! §3 marks each functionality as the issuer's or the user's and draws no
//! finer distinction, and §3.2.3's rationale says why: *"Issuers may wish to
//! implement a role-based access control to the token functionalities, rather
//! than distinguish only between issuer and user."* An issuer who declines
//! role granularity grants no role and the owner holds every authority, which
//! is that binary model; one who wants it grants roles on the token or
//! attaches a provider.
//!
//! # Three consequences worth stating plainly
//!
//! - **With a provider configured, the owner holds no roles.** The owner is not
//!   silently granted `PAUSER` or `MINTER`; if the issuer wants that, they
//!   grant it in the provider. The exceptions are the token's upgrade and the
//!   admin functions (`set_role_provider`, the admin handover), which stay the
//!   owner's.
//! - **Where a contract can be upgraded, that is always the owner's**, provider
//!   or not. Of the seven contracts sharing this check only `cmtat-token` has an
//!   `upgrade` entry point, so this bullet is about it alone. The escape hatch
//!   is deliberate — a misconfigured or compromised provider must not be able
//!   to brick the token permanently — and it means the provider's authority is
//!   not absolute, since an owner can upgrade to code that ignores it. This is
//!   intentional.
//! - **Every privileged entry point takes an explicit `caller`** and calls
//!   `caller.require_auth()` before the role check. Soroban has no
//!   `msg.sender`, and threading the caller keeps authorisation greppable
//!   instead of implicit.
//!
//! Both paths need conformance coverage for every privileged action: the same
//! operation with a provider configured, and without one.
//!
//! # Why this lives in the boundary crate
//!
//! `owner`, `role_provider`, `has_role` and `require_role` — including the
//! security-relevant "check the specific role, then fall back to `ADMIN`" —
//! are needed by every contract here. A copy per contract is the mistake this
//! crate exists to prevent, restated in its module header: *"a boundary type
//! with two definitions is a boundary with two meanings"*. With a copy per
//! contract, a change to the admin-fallback semantics would need an
//! independently-verified edit in each, with nothing to catch a partial one.
//!
//! # What is deliberately *not* here
//!
//! `propose_owner`, `accept_ownership` and `set_role_provider` — the two-step
//! pending-owner state machine of `rule-engine`, `distribution-vault`,
//! `document-registry` and `snapshot-engine` — live in
//! [`crate::ownership`]. They need storage **writes**, which breach the
//! ceiling below, so they reach storage through a second trait,
//! [`crate::ownership::OwnershipStore`], that this check never sees. The
//! token's admin handover is OpenZeppelin's shape instead and lives in
//! `cmtat-token/src/access.rs`.
//!
//! # The shape, and its deliberate ceiling
//!
//! The check needs the owner and the role provider out of *instance* storage,
//! and each contract has its own `InstanceKey` enum. The keys are each
//! contract's own data format — a renamed variant orphans every entry already
//! written — so they stay put and [`AuthStore`] supplies the reads instead.
//!
//! ⚠ **Three trait methods, each a single storage read, is the ceiling.** The
//! third, [`AuthStore::built_in_grant`], is defaulted to `false`, so a contract
//! with no built-in roles implements the other two. This is the
//! security boundary, and a boundary that dispatches on data is one an auditor
//! cannot read off the source — the same rule
//! `cmtat-token/src/validate.rs` states for the guard path. If this starts
//! needing a generic dispatcher, stop and reconsider rather than growing the
//! trait.
//!
//! Each contract keeps its own error enum: error codes are permanent per
//! contract and must not be unified. [`AuthError`] is the shared vocabulary,
//! mapped at each contract's thin `auth` wrapper.
//!
//! # Where this module's tests are
//!
//! Not here. Exercising it needs a deployed contract with instance storage and
//! a role provider to call, which this crate has none of — so coverage is in
//! the **seven** consumers — `cmtat-token`, `rule-engine`, `rule-whitelist`,
//! `rule-conditional-transfer`, `distribution-vault`, `document-registry` and
//! `snapshot-engine` — and a mutation here should fail tests in all seven. That is the check to run
//! after changing anything in this file; "the crate still builds" means
//! nothing, and `cmtat-types` has no test that would notice.

use soroban_sdk::{Address, Env};

use crate::{roles, RoleProviderClient};

/// What an authorisation check can refuse for.
///
/// A plain Rust enum, deliberately **not** a `#[contracterror]`: it never
/// crosses a contract boundary and so costs no `contractspecv0` bytes. Each
/// contract maps it onto its own numbered error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthError {
    /// The caller does not hold the required role, or is not the owner.
    Unauthorised,
    /// No owner is recorded: the contract was never constructed, or the token's
    /// admin renounced the role.
    NotInitialised,
}

/// The storage reads an authorisation check needs.
///
/// Implemented once per contract against that contract's own `InstanceKey`.
pub trait AuthStore {
    /// The built-in owner, or `None` if the contract was never constructed
    /// (or, on the token, has renounced the admin role).
    fn owner(e: &Env) -> Option<Address>;
    /// The configured role provider, if any.
    fn role_provider(e: &Env) -> Option<Address>;
    /// Whether `account` holds `role_id` through a grant this contract keeps
    /// itself. Read only when no role provider is configured. A contract that
    /// keeps no grants leaves the default.
    fn built_in_grant(_e: &Env, _account: &Address, _role_id: u64) -> bool {
        false
    }
}

/// True if `account` holds `role_id` under whichever path is configured.
///
/// A view in the sense that matters — it performs no `require_auth` and writes
/// nothing. Item 26 ("know whether a given account has a given role") is
/// answered from here.
///
/// ⚠ **It can still trap.** When a role provider is configured, this makes a
/// cross-contract call, and an unreachable, archived or reentrant provider
/// fails out of the host. A caller cannot treat this as infallible.
///
/// # The admin holds every role
///
/// An account holding [`roles::ADMIN`] passes **every** role check without
/// having been granted each role separately. This is the reference's own semantic, not an invention —
/// `AccessControlModule.sol:41-51`, quoted verbatim:
///
/// ```solidity
///     function hasRole(
///         bytes32 role,
///         address account
///     ) public view virtual override(AccessControlUpgradeable) returns (bool) {
///         // The Default Admin has all roles
///         if (AccessControlUpgradeable.hasRole(DEFAULT_ADMIN_ROLE, account)) {
///             return true;
///         } else {
///             return AccessControlUpgradeable.hasRole(role, account);
///         }
///     }
/// ```
///
/// and CMTA's equivalency criteria state it too, at ID 31: "In CMTAT
/// `AccessControlModule`, `DEFAULT_ADMIN_ROLE` is treated as having all roles
/// in `hasRole`."
///
/// **The consequence to be aware of:** `ADMIN` therefore also confers
/// [`roles::FORCED_TRANSFER`] — the power to seize a holder's tokens — and
/// [`roles::BURNER`]. That does not undo divergence D-18, whose actual benefit
/// is that seizure *can* be delegated without handing over admin; an issuer who
/// wants least privilege simply does not grant `ADMIN` to operators.
///
/// It lives here rather than in `p55-adapter` because it is CMTAT semantics: a
/// role provider is a store of role assignments, and every alternative provider
/// should inherit this rule rather than reimplement it.
pub fn has_role<S: AuthStore>(e: &Env, account: &Address, role_id: u64) -> bool {
    match S::role_provider(e) {
        Some(provider) => {
            let client = RoleProviderClient::new(e, &provider);
            // The specific role first, then ADMIN — not the other way round.
            // Both orders return the same boolean; they differ only in cost.
            // This order costs a single cross-contract call for an operator
            // holding the role they are exercising, which is the common case.
            // The second call is made whenever the first misses — so an admin
            // acting without an explicit grant pays it, and so does every
            // rejected caller. Reversing the order would invert that, charging
            // two calls to the common case instead.
            client.has_role(account, &role_id)
                || (role_id != roles::ADMIN && client.has_role(account, &roles::ADMIN))
        }
        // The owner first: it is an instance read the call has already paid
        // for, where a grant is a persistent entry of its own. The reverse of
        // the provider path's order, for the reverse reason — there the
        // specific role is the cheap probe, here the owner is.
        None => {
            matches!(S::owner(e), Some(o) if o == *account)
                || S::built_in_grant(e, account, role_id)
        }
    }
}

/// Authorise `caller` for `role_id`: proves the call is theirs, then checks the
/// role.
///
/// The order matters: `require_auth` first means an unauthorised caller cannot
/// use the error to probe who holds which role.
///
/// There is **no counterpart ordering in the reference to mirror**. Solidity's
/// `onlyRole`
/// modifier is a role check and nothing else — `msg.sender` is authenticated by
/// the EVM before the call ever reaches the contract, so there are not two
/// steps to sequence. Soroban has no `msg.sender`: proving the call is the
/// caller's is an explicit act this function must perform itself, and putting
/// it first is our reasoning, not the reference's.
pub fn require_role<S: AuthStore>(
    e: &Env,
    caller: &Address,
    role_id: u64,
) -> Result<(), AuthError> {
    caller.require_auth();
    if has_role::<S>(e, caller, role_id) {
        Ok(())
    } else {
        Err(AuthError::Unauthorised)
    }
}

/// Authorise `caller` as the owner, regardless of any configured provider.
///
/// Used for upgrade and for ownership transfer — the two powers that must
/// survive a broken provider.
pub fn require_owner<S: AuthStore>(e: &Env, caller: &Address) -> Result<(), AuthError> {
    caller.require_auth();
    match S::owner(e) {
        None => Err(AuthError::NotInitialised),
        Some(o) if o == *caller => Ok(()),
        Some(_) => Err(AuthError::Unauthorised),
    }
}
