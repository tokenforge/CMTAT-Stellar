//! Distribution vault: the CMTAT Distribution module (spec items 27-32).
//!
//! A separate deployable from `cmtat-token`, not a module inside it — this
//! contract takes custody of a third-party **settlement** asset (the token
//! being distributed, e.g. a stablecoin) rather than the security itself, and
//! that custody is exactly the kind of state the mandatory core must stay
//! free of. The dependency runs one way: this vault reads the CMTAT
//! token's snapshots through [`cmtat_types::SnapshotReader`]; the token knows
//! nothing of the vault.
//!
//! # Scope
//!
//! Items 27 (create) and 29 (fund) — see [`distribution::create_distribution`]
//! and [`distribution::deposit`] — plus item 28 (eligibility) and item 30
//! (claim), `eligibility.rs` and `claim.rs`. Items 31-32 (schedule/unschedule)
//! are `schedule.rs` — a grouped batch of item 27's, not new payment
//! machinery of their own; see that module's doc for why.
//!
//! # Authorisation
//!
//! Mirrors `rule-engine/src/auth.rs`: a built-in owner set at construction,
//! an optional role provider, and an account holding
//! [`cmtat_types::roles::ADMIN`] passing every role check. See `auth.rs`.

#![no_std]

mod auth;
mod claim;
mod distribution;
mod eligibility;
mod errors;
mod pause;
mod schedule;
mod storage;

#[cfg(test)]
mod test;

pub use errors::Error;
pub use schedule::ScheduledPayment;

use soroban_sdk::{contract, contractevent, contractimpl, contracttype, Address, Env};

use storage::{is_initialised, set_instance, InstanceKey};

// The ownership events are `cmtat_types::ownership`'s, shared by the four
// contracts that hand over ownership.
pub use cmtat_types::ownership::{
    OwnershipTransferProposed, OwnershipTransferred, RoleProviderSet,
};

/// Where a distribution stands in its lifecycle. Advances one step at a time;
/// nothing here moves it backward.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DistributionState {
    /// `create_distribution` has run; awaiting `deposit`.
    Created,
    /// `deposit` has moved the declared amount into the vault; awaiting
    /// `open_claims`.
    Funded,
    /// Denominator fixed and claims open.
    Open,
    // Appended, not inserted — variant names serialise, so a new variant is
    // safe only at the end (`storage.rs`'s own "keys are named, not
    // numbered" rule, which applies equally to a `#[contracttype]` enum's
    // variants). `unschedule_distributions` (`schedule.rs`) is the only
    // writer.
    /// `unschedule_distributions` cancelled this member before its record
    /// date. Terminal: nothing advances a `Cancelled` distribution further.
    /// Kept as a record rather than deleted — see `schedule.rs`'s module doc
    /// for why "not found" would be the wrong answer here.
    Cancelled,
    // At the end for the same reason as `Cancelled`, and distinct from it: reading
    // `Cancelled` in `distribution(id).state` would tell an operator that this
    // member was *unscheduled*, when in fact its deposit was swept — a
    // different fact, and the wrong one to act on. The same precision this
    // contract draws between `NotFunded` and `DistributionCancelled`.
    //
    // Terminal, and load-bearing. `claim::add_paid` bounds `paid` by `amount`
    // (V-1), so `paid == amount` refuses every further claim on its own;
    // terminality is a second, independent reason to refuse a second payout
    // out of the shared settlement-token balance, and the one that does not
    // depend on the arithmetic being right.
    /// `reclaim` has swept this distribution's remainder. Terminal.
    Reclaimed,
}

// `snapshot_supply` and `paid` start at 0 and are written by `open_claims`
// (`eligibility.rs`) and `claim`/`distribute`/`reclaim` (`claim.rs`)
// respectively.
/// One distribution record.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Distribution {
    /// The asset being distributed — not the CMTAT token itself.
    pub settlement_token: Address,
    /// The CMTAT token snapshot time entitlements are computed from.
    pub snapshot_time: u64,
    /// The total amount of `settlement_token` this distribution pays out.
    pub amount: i128,
    /// The time after which unclaimed entitlements may be reclaimed. `None`
    /// means no deadline.
    pub claim_deadline: Option<u64>,
    /// This distribution's lifecycle stage.
    pub state: DistributionState,
    /// The snapshot's total supply, which every share is computed against,
    /// excluded holders included. `0` until `state == Open`.
    pub snapshot_supply: i128,
    /// The amount already paid out by `claim` and the pushes, topped up to
    /// `amount` by `reclaim`.
    pub paid: i128,
}

#[contract]
pub struct DistributionVaultContract;

#[contractimpl]
impl DistributionVaultContract {
    // A constructor rather than a separate `initialize()`, same reasoning as
    // `cmtat-token` and `rule-engine`: no window in which the contract
    // exists, is reachable, and has no owner.
    /// Deploy-time construction.
    ///
    /// * `owner` — the built-in authority.
    /// * `role_provider` — optional. `None` means the owner is the sole
    ///   authority.
    /// * `snapshot_engine` — the snapshot engine this vault reads. Irrevocable
    ///   — see [`Self::snapshot_engine`].
    pub fn __constructor(
        e: Env,
        owner: Address,
        role_provider: Option<Address>,
        snapshot_engine: Address,
    ) -> Result<(), Error> {
        if is_initialised(&e) {
            return Err(Error::AlreadyInitialised);
        }

        set_instance(&e, &InstanceKey::Owner, &owner);
        set_instance(&e, &InstanceKey::RoleProvider, &role_provider);
        set_instance(&e, &InstanceKey::SnapshotEngine, &snapshot_engine);
        set_instance(&e, &InstanceKey::NextDistributionId, &0u64);
        set_instance(&e, &InstanceKey::NextScheduleId, &0u64);
        storage::extend_instance(&e);

        Constructed { owner, role_provider, snapshot_engine: snapshot_engine.clone() }.publish(&e);
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Ownership and the role provider — mirrors `rule-engine`'s own copy of
    // `cmtat-token`'s owner-or-provider model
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

    // -----------------------------------------------------------------------
    // The snapshot engine
    // -----------------------------------------------------------------------

    // No setter exists, deliberately. Every stored `snapshot_supply` and every
    // unclaimed entitlement is denominated in one token's snapshots — a swap
    // would silently reinterpret them as belonging to a different token's
    // supply and balances.
    /// The snapshot engine this vault reads. Fixed at construction.
    pub fn snapshot_engine(e: Env) -> Result<Address, Error> {
        storage::extend_instance(&e);
        storage::snapshot_engine(&e)
    }
}

// ---------------------------------------------------------------------------
// Events — construction, ownership and the role provider
// ---------------------------------------------------------------------------
//
// Distribution create/fund events live in `distribution.rs`, next to the
// entry points that emit them.

/// The vault was constructed. Records the configuration chosen at deploy
/// time, so it is discoverable from the event stream rather than only by
/// reading state.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Constructed {
    #[topic]
    pub owner: Address,
    pub role_provider: Option<Address>,
    pub snapshot_engine: Address,
}
