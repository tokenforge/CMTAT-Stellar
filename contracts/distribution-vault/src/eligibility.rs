//! Set eligibility (item 28), and `open_claims`, which fixes a distribution's
//! denominator.
//!
//! # Item 28
//!
//! > "Flag a given users' tokens as being eligible or non-eligible to receive
//! > distributions (default: eligible)."
//!
//! Read as **account-level**, and read **when a distribution pays**: `claim`,
//! both pushes and `claimable` each consult the account's flag at the moment
//! they pay, so an exclusion or a re-admission takes effect for every
//! distribution not yet paid to that account. See
//! `cmtat-token/tests/conformance/distribution.rs`'s `item_28_*` tests, and
//! `docs/conformance.md`'s readings table, for the recorded reading.
//!
//! # The denominator is the snapshot's whole supply
//!
//! An excluded holder's share is not redistributed to the others. It stays in
//! the vault, and is paid if the holder is re-admitted before the window
//! closes, or is swept by `reclaim` once it has. This follows CMTA's
//! IncomeVault, which divides by the full snapshot supply and refuses a holder
//! frozen on the vault at each payout. It is also what makes the flag safe to read live:
//! every holder's share is computed against the same supply, whoever is
//! excluded, so no order of exclusion, opening, claiming and re-admission can
//! pay out more than the deposit. And it is why there is no cap on how many
//! accounts can be excluded: `open_claims` reads no excluded balance, and each
//! payout reads one flag.
//!
//! A distribution with no `claim_deadline` has no `reclaim`: an excluded share
//! stays in the vault until the holder is re-admitted, or until the issuer
//! adds a deadline (`set_claim_deadline`), which closes the window for
//! every holder.
//!
//! # `open_claims` — a platform addition, no spec item
//!
//! Item 30 says claims are paid "according to the token balance at the
//! snapshot", but says nothing about *when* the amount each holder is owed
//! becomes fixed. **The token's snapshot may still be pending.**
//! `snapshot_balance_of_exact` resolves a scheduled-but-not-yet-reached time
//! to the holder's *current* balance (`cmtat_types::SnapshotReader`'s own doc
//! comment) — deliberate token behaviour, pinned by a token test, but exactly
//! wrong for a distribution: it would let a claim be computed against a moving
//! balance before the record date has actually occurred. So `open_claims`
//! checks both that the time names a scheduled snapshot *and* that the time
//! has passed, with distinct errors so an operator can tell "cancelled" from
//! "not yet", and then records the snapshot's total supply as the denominator.

use soroban_sdk::{contractevent, contractimpl, Address, Env};

use cmtat_types::{roles, SnapshotReaderClient};

use crate::claim::require_current_engine;
use crate::errors::Error;
use crate::{
    storage, DistributionState, DistributionVaultContract, DistributionVaultContractArgs,
    DistributionVaultContractClient,
};

#[contractimpl]
impl DistributionVaultContract {
    /// Flag `account` eligible or ineligible (item 28). `DISTRIBUTION_OPERATOR`
    /// only. Takes effect for every payout made afterwards, in any
    /// distribution.
    ///
    /// Excluding an account already excluded, or re-admitting one not
    /// excluded, is rejected ([`Error::AlreadyIneligible`],
    /// [`Error::NotIneligible`]).
    pub fn set_eligibility(
        e: Env,
        caller: Address,
        account: Address,
        eligible: bool,
    ) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_operator(&e, &caller)?;

        let ineligible = storage::is_ineligible(&e, &account);
        if eligible && !ineligible {
            return Err(Error::NotIneligible);
        }
        if !eligible && ineligible {
            return Err(Error::AlreadyIneligible);
        }
        storage::set_ineligible(&e, &account, !eligible);

        EligibilitySet { caller, account, eligible }.publish(&e);
        Ok(())
    }

    // No list view: the flags are one entry per account, so the excluded set
    // is followed through `EligibilitySet` events, which the issuer indexes
    // from deployment (runbook §4).
    /// Is `account` currently eligible? The flag every payout reads.
    pub fn is_eligible(e: Env, account: Address) -> bool {
        storage::extend_instance(&e);
        !storage::is_ineligible(&e, &account)
    }

    /// Open distribution `id` for payment, fixing its denominator at the
    /// snapshot's total supply. `DISTRIBUTION_OPERATOR` only. Not a spec item —
    /// see this module's doc comment.
    ///
    /// Requires state `Funded` ([`Error::NotFunded`] / [`Error::AlreadyOpen`]),
    /// the snapshot to still be scheduled ([`Error::SnapshotNotScheduled`])
    /// and for its time to have passed ([`Error::SnapshotNotYetCreated`]).
    /// Rejects a snapshot supply of zero ([`Error::NoSnapshotSupply`])
    /// and a `claim_deadline` that has already passed
    /// ([`Error::ClaimWindowClosed`]) — the deposit stays reclaimable.
    pub fn open_claims(e: Env, caller: Address, id: u64) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_operator(&e, &caller)?;
        // **Pause-gated.** `pause.rs`'s header cites `open_claims` being
        // one-way as a reason the vault needs a halt at all. That it moves no
        // token is the wrong test: this call fixes `snapshot_supply`
        // permanently, and `AlreadyOpen` makes it unrepeatable. During a pause
        // called *because* the configuration is wrong — an operator key
        // believed compromised, an engine in doubt — that same operator could
        // still open the distribution against a denominator nobody has
        // checked, irreversibly.
        crate::pause::require_not_paused(&e)?;

        let mut record = storage::get_distribution(&e, id).ok_or(Error::DistributionNotFound)?;
        // Deliberately an exhaustive match with no wildcard. A new
        // `DistributionState` variant must fail to compile here rather than
        // fall through to a default — this is the gate that decides whether a
        // distribution may start paying out, and a state nobody considered
        // should stop the build, not silently take some branch.
        match record.state {
            DistributionState::Created => return Err(Error::NotFunded),
            DistributionState::Open => return Err(Error::AlreadyOpen),
            // Not `NotFunded`. A cancelled distribution is a different fact
            // from an unfunded one, and this contract already draws that
            // distinction where it matters — `SnapshotNotScheduled` versus
            // `SnapshotNotYetCreated`, so an operator can tell "it was
            // cancelled" from "it has not happened yet". Collapsing the two
            // here would tell whoever is debugging a missing payment to go
            // and fund something that can never be funded.
            DistributionState::Cancelled => return Err(Error::DistributionCancelled),
            DistributionState::Reclaimed => return Err(Error::AlreadyReclaimed),
            DistributionState::Funded => {}
        }

        let snapshot_engine = storage::snapshot_engine(&e)?;
        // **Before the supply read, not after.** This call is what fixes the
        // denominator every later claim divides by, so an engine that is no
        // longer the token's would bake a live total supply into
        // `snapshot_supply` permanently — the one figure in a distribution
        // that can never be recomputed. `claim` and `distribute` check again
        // for the engine replaced after this point (V-1).
        require_current_engine(&e, &snapshot_engine, record.snapshot_time)?;
        let reader = SnapshotReaderClient::new(&e, &snapshot_engine);

        // Re-checked here, not only at `create_distribution`: the pending
        // queue stays mutable (reschedule, unschedule) right up until its
        // time passes, so a time that named a scheduled snapshot at create
        // time may not any longer.
        if !reader.snapshot_exists(&record.snapshot_time) {
            return Err(Error::SnapshotNotScheduled);
        }
        // The token resolves a still-pending time to the *current* balance
        // (this module's header) — without this check `open_claims` could
        // fix a denominator, and every subsequent claim, against figures
        // that have not actually crystallised yet.
        if record.snapshot_time > e.ledger().timestamp() {
            return Err(Error::SnapshotNotYetCreated);
        }
        // The creation-time deadline check cannot cover this. A distribution
        // created with a perfectly good window — deadline in the future, after
        // its snapshot — still lapses if nobody opens it in time, and
        // `open_claims` has no deadline of its own to force the issue. Opening
        // then would emit `ClaimsOpened` and set `state = Open` for a window
        // every subsequent `claim` refuses, which is the same dead-on-arrival
        // shape `create_preauthorised`'s second ordering check closes, reached
        // by waiting instead of by bad input.
        //
        // The same `>` the payout paths use, so this refuses to open exactly
        // when a claim would be refused — the symmetry `claim.rs` keeps between
        // `claim`, both pushes and `claimable`, extended to the gate in front
        // of all of them.
        //
        // Not a lock: the deposit is still recoverable. `reclaim` takes a
        // `Funded` distribution whose window has closed, which is precisely the
        // state this leaves behind.
        if let Some(deadline) = record.claim_deadline {
            if e.ledger().timestamp() > deadline {
                return Err(Error::ClaimWindowClosed);
            }
        }

        // The whole supply, excluded holders included (this module's
        // header): an excluded share stays in the vault rather than going to the
        // other holders.
        let snapshot_supply = reader.snapshot_total_supply_exact(&record.snapshot_time);
        if snapshot_supply <= 0 {
            return Err(Error::NoSnapshotSupply);
        }

        record.snapshot_supply = snapshot_supply;
        record.state = DistributionState::Open;
        storage::set_distribution(&e, id, &record);

        ClaimsOpened { caller, id, snapshot_supply }.publish(&e);
        Ok(())
    }
}

/// Role checks specific to this module.
mod auth {
    use super::*;

    pub fn require_operator(e: &Env, caller: &Address) -> Result<(), Error> {
        crate::auth::require_role(e, caller, roles::DISTRIBUTION_OPERATOR)
    }
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

/// `["eligibility_set", account]`, data `{ caller, eligible }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EligibilitySet {
    #[topic]
    pub account: Address,
    pub caller: Address,
    pub eligible: bool,
}

/// `["claims_opened", id]`, data `{ caller, snapshot_supply }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClaimsOpened {
    #[topic]
    pub id: u64,
    pub caller: Address,
    pub snapshot_supply: i128,
}
