//! An emergency stop on the vault's outflows. No spec item.
//!
//! # Why a vault needs one at all
//!
//! Items 27-32 say nothing about pausing, and the Distribution module has no
//! pause of its own in the specification. This exists because of what the
//! contract *holds*: a third party's settlement asset, paid out on a schedule
//! nobody can interrupt once `open_claims` has run.
//!
//! Without it the vault would have no halt of any kind. `open_claims` is
//! one-way, there is no way to close claims for a distribution, and one
//! created with `claim_deadline: None` could not be stopped at all — a
//! mis-parameterised distribution could only be waited out. `CMTA/IncomeVault`
//! has three independent stops (`pause()`, `setStatusClaim(time, false)`, and
//! a rejecting rule), and CMTAT's own Pause module is **mandatory** for the
//! token (items 6-8) on the same reasoning. `IncomeVault`'s
//! `testHolderCannotClaimIfPaused` covers it (`reference-tests.md` §A3).
//!
//! # What it stops, and what it deliberately does not
//!
//! The invariant is **"while paused, no settlement token leaves the vault"** —
//! chosen because that is the property an auditor can check by reading three
//! call sites, and the one that matters in an emergency.
//!
//! So [`claim`](crate::DistributionVaultContract::claim), the shared loop
//! behind [`distribute`](crate::DistributionVaultContract::distribute) and
//! [`distribute_best_effort`](crate::DistributionVaultContract::distribute_best_effort),
//! and [`reclaim`](crate::DistributionVaultContract::reclaim) are gated.
//!
//! `deposit` is **not**, and that is deliberate rather than an oversight:
//! value *entering* the vault is not the hazard a stop exists for, and an
//! issuer who wants to fund a distribution while the payout path is halted
//! should be able to. Blocking it would buy a tidier sentence and nothing else.
//!
//! The administrative entry points — `create_distribution`, `set_eligibility`,
//! `schedule_distributions`, `unschedule_distributions` — are not gated
//! either. None of them moves a token, and blocking them would stop an
//! operator repairing the configuration that caused the pause.
//!
//! ⚠ **`open_claims` is gated although it moves no token.** This file's
//! opening paragraph names `open_claims` being one-way as a reason the vault
//! needs a halt at all. "None of them moves a token" is true of it and is the
//! wrong test: `open_claims` fixes `snapshot_supply` permanently, and
//! `AlreadyOpen` makes it unrepeatable — so ungated, during a pause called
//! *because* something is wrong, an engine in doubt or an operator key
//! believed compromised, the same operator could still commit a distribution
//! to a denominator nobody has checked, irreversibly, payable the moment the
//! pause lifts.
//!
//! Gating it costs the repair path nothing: `set_eligibility`, which every
//! payout reads when it pays, is the repair; `open_claims` is the commitment.
//!
//! # Shape
//!
//! Mirrors `cmtat-token/src/pause.rs` deliberately, down to the error and
//! event names: an issuer operating both contracts should not have to learn
//! two vocabularies for the same idea. [`roles::PAUSER`] is reused rather than
//! given a distribution-specific twin — a separate role earns its place only
//! when a distinct operator exists, and "the person who halts the token" and
//! "the person who halts its vault" are the same authority.
//!
//! Unlike the token's, this pause has no interaction with deactivation: the
//! vault has none.

use soroban_sdk::{contractevent, contractimpl, Address, Env};

use cmtat_types::roles;

use crate::errors::Error;
use crate::{
    storage, DistributionVaultContract, DistributionVaultContractArgs,
    DistributionVaultContractClient,
};

/// Rejects with [`Error::Paused`] when the vault's outflows are halted.
///
/// Called by every path that moves settlement tokens out, and by `open_claims`
/// and `set_claim_deadline`. Not a
/// `validate_*` guard in the token's sense — the vault has no guard module —
/// but the same idea: one named check, called explicitly, greppable.
pub fn require_not_paused(e: &Env) -> Result<(), Error> {
    if storage::paused(e) {
        return Err(Error::Paused);
    }
    Ok(())
}

#[contractimpl]
impl DistributionVaultContract {
    /// Halt every path that moves settlement tokens out of the vault —
    /// `claim`, both pushes and `reclaim` — and `open_claims` and
    /// `set_claim_deadline`. `PAUSER` only.
    ///
    /// Deposits and the other administrative calls are unaffected. Rejects with
    /// [`Error::Paused`] if already paused.
    // ⚠ **Accepted risk: a pause spanning a claim deadline nullifies that
    // window.** `claim_deadline` is wall-clock and this gate stops `claim` and
    // both pushes, so pausing before a window closes and unpausing after it
    // has lapsed leaves entitled holders with nothing and the whole deposit
    // sweepable by `reclaim` to any address. A deadline, once set, cannot be
    // moved: `set_claim_deadline` only adds one where there is none, while the
    // reference's `setTimeLimitToWithdraw` changes the vault's limit at any
    // time (D-60).
    //
    // Known and **deliberately not prevented**: a CMTAT vault's
    // operators are identified and accountable, so this is treated as a
    // governance residual rather than a protocol one. The real fix, if that
    // assessment changes, is to freeze the deadline for the duration of a
    // pause — not an extension setter, which only helps an operator who wants
    // to do the right thing.
    //
    // Executable, not just written down:
    // `accepted_risk_a_pause_spanning_the_deadline_nullifies_the_claim_window`.
    pub fn pause(e: Env, caller: Address) -> Result<(), Error> {
        storage::extend_instance(&e);
        crate::auth::require_role(&e, &caller, roles::PAUSER)?;

        if storage::paused(&e) {
            return Err(Error::Paused);
        }
        storage::set_paused(&e, true);

        Paused { pauser: caller }.publish(&e);
        Ok(())
    }

    /// Resume payouts. `PAUSER` only. Rejects with [`Error::NotPaused`] if the
    /// vault is not paused.
    pub fn unpause(e: Env, caller: Address) -> Result<(), Error> {
        storage::extend_instance(&e);
        crate::auth::require_role(&e, &caller, roles::PAUSER)?;

        if !storage::paused(&e) {
            return Err(Error::NotPaused);
        }
        storage::set_paused(&e, false);

        Unpaused { pauser: caller }.publish(&e);
        Ok(())
    }

    /// Are the vault's outflows halted?
    ///
    /// A public view: no `require_auth`, no caller argument.
    pub fn paused(e: Env) -> bool {
        storage::extend_instance(&e);
        storage::paused(&e)
    }
}

/// `["paused"]`, data `{ pauser }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Paused {
    pub pauser: Address,
}

/// `["unpaused"]`, data `{ pauser }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Unpaused {
    pub pauser: Address,
}
