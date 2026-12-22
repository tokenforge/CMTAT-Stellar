//! Create and fund a distribution — spec items 27 and 29.
//!
//! # Create (item 27)
//!
//! > "27. Distribution create parameters: Define settlement token (i.e. the
//! > token that is to be distributed), identify a (past or future) block
//! > time/height for distribution snapshot, and amount to be distributed."
//!
//! # Fund (item 29)
//!
//! > "29. Distribution set deposit: Send deposit amount for claiming
//! > settlement tokens to token holders flagged as eligible."
//!
//! Deliberately **no amount argument** on [`DistributionVaultContract::deposit`]
//! — item 27 already fixed the amount. Accepting one here would invite a
//! funded amount that disagrees with the declared one.

use soroban_sdk::{contractevent, contractimpl, token, Address, Env, MuxedAddress};

use cmtat_types::{roles, SnapshotReaderClient};

use crate::errors::Error;
use crate::{
    storage, Distribution, DistributionState, DistributionVaultContract,
    DistributionVaultContractArgs, DistributionVaultContractClient,
};

#[contractimpl]
impl DistributionVaultContract {
    /// Create a distribution. `DISTRIBUTION_OPERATOR` only.
    ///
    /// `snapshot_time` must name a snapshot already scheduled on the bound
    /// CMTAT token — created or still pending; item 27 explicitly permits a
    /// future time. Rejects a non-positive `amount`
    /// ([`Error::InvalidAmount`]) and a `claim_deadline` at or before
    /// `snapshot_time` ([`Error::ClaimDeadlineBeforeSnapshot`]) or at or
    /// before now ([`Error::ClaimDeadlineInPast`]).
    pub fn create_distribution(
        e: Env,
        caller: Address,
        settlement_token: Address,
        snapshot_time: u64,
        amount: i128,
        claim_deadline: Option<u64>,
    ) -> Result<u64, Error> {
        storage::extend_instance(&e);
        auth::require_operator(&e, &caller)?;
        create_preauthorised(&e, caller, settlement_token, snapshot_time, amount, claim_deadline)
    }

    /// Fund distribution `id` with exactly its declared amount.
    /// `DISTRIBUTION_DEPOSITOR` only. Rejects an unknown distribution
    /// ([`Error::DistributionNotFound`]), a cancelled one
    /// ([`Error::DistributionCancelled`]), one already swept
    /// ([`Error::AlreadyReclaimed`]) and one already funded
    /// ([`Error::AlreadyFunded`]).
    ///
    /// The vault's balance is measured either side of the transfer: a
    /// settlement asset that delivers less than the declared amount is
    /// rejected ([`Error::DepositUnderFunded`]) rather than silently
    /// under-funding every claim.
    pub fn deposit(e: Env, caller: Address, id: u64) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_depositor(&e, &caller)?;

        let mut record = storage::get_distribution(&e, id).ok_or(Error::DistributionNotFound)?;
        // Checked before the `!= Created` guard below, and separately from it.
        // That guard alone already rejects a cancelled distribution — but it
        // does so as `AlreadyFunded`, which is not merely unhelpful, it is
        // false: a cancelled member never was funded and never can be. Same
        // reasoning as `open_claims`' `Cancelled` arm.
        if record.state == DistributionState::Cancelled {
            return Err(Error::DistributionCancelled);
        }
        if record.state == DistributionState::Reclaimed {
            return Err(Error::AlreadyReclaimed);
        }
        if record.state != DistributionState::Created {
            return Err(Error::AlreadyFunded);
        }

        // **The moment money becomes lockable, so the moment to refuse it.**
        //
        // `require_current_engine` guards the four paying paths, and this
        // guards the *money-in* path. After a legitimate engine
        // replacement — sanctioned by D-53, and the whole premise of V-1 — the
        // vault stays bound to the old engine permanently. Every subsequent
        // `deposit` would then accept funds into a distribution `open_claims`
        // can never open. That is not an exotic state: it is the steady state
        // after an operation the token is explicitly allowed to perform.
        //
        // ⚠ `set_claim_deadline` is no way out for such a deposit: `deposit`
        // produces `Funded` and `set_claim_deadline` is `Open`-only. Only
        // `reclaim`'s rescue, which treats a stranded engine as permanent
        // unopenability, gets it back. Refusing the deposit outright turns
        // that into an immediate error naming its cause, before any value has
        // moved.
        //
        // `create_distribution` is deliberately left unguarded: it moves
        // nothing, the engine can be replaced between create and deposit
        // anyway, and this is the check that actually protects the funds.
        crate::claim::require_current_engine(
            &e,
            &storage::snapshot_engine(&e)?,
            record.snapshot_time,
        )?;

        // State first, then the external call — the same order `claim` and
        // `reclaim` use. On Soroban either order is safe (there is no
        // reentrancy, and a failed cross-contract transfer aborts the whole
        // invocation, reverting this write with it), so the argument here is
        // uniformity rather than safety.
        //
        // ⚠ `distribute_best_effort` is the exception, and for a reason: it
        // skips a holder the settlement token will not pay, and a skip must
        // leave nothing recorded, so it records only after the payment lands.
        // `push` in `claim.rs` has the argument.
        record.state = DistributionState::Funded;
        storage::set_distribution(&e, id, &record);

        Deposited { caller: caller.clone(), id, amount: record.amount }.publish(&e);

        // **Measured, not assumed.** A fee-on-transfer settlement asset debits
        // the depositor `amount` and credits the vault less. Unguarded, the
        // vault would open claims against a pool it does not hold: every
        // entitlement is computed from the declared `amount`, the early
        // claimants are paid in full, and the last ones get a bare host `Abort`
        // when the vault's balance runs out, with no recovery, since nothing
        // can top the vault up afterwards. So `deposit` measures the vault's
        // balance before and after the transfer and fails if less than
        // `amount` arrived.
        //
        // A **guard, not a re-record**, and that distinction is the whole
        // design. Writing what arrived back into `record.amount` would repair
        // the arithmetic and break something worse: item 27 fixes the amount at
        // creation, this module's header refuses a `deposit` amount argument
        // for exactly that reason, and silently restating it here would mean
        // holders' entitlements no longer match the distribution that was
        // announced to them. So the deposit fails instead, while the only
        // person inconvenienced is the operator who chose the asset — before
        // any holder depends on it.
        //
        // Measured on every deposit because the settlement token is chosen per
        // distribution here, not once per vault as in `CMTA/IncomeVault`.
        //
        // Two `balance` reads on a path taken once per distribution — next to
        // nothing beside the per-claim cost this protects.
        //
        // What it does **not** cover: an asset that rebases *downward after* a
        // good deposit. No deposit-time check can see that, and the honest
        // answer is that this closes fee-on-transfer and only the funding half
        // of rebasing.
        let settlement = token::TokenClient::new(&e, &record.settlement_token);
        let vault = e.current_contract_address();
        let before = settlement.balance(&vault);
        let to: MuxedAddress = vault.clone().into();
        settlement.transfer(&caller, &to, &record.amount);
        let received =
            settlement.balance(&vault).checked_sub(before).ok_or(Error::AmountOverflow)?;

        // Under-funding only. A surplus — a rebase upward between the two reads
        // — is left alone rather than failing an otherwise good deposit; it
        // becomes untracked dust, since `reclaim` sweeps `amount - paid` and
        // never the raw balance. Dust in the vault harms nobody; a rejected
        // deposit of the right size would.
        //
        // ⚠ **"Harms nobody" is true of a rebase, and not of the property it
        // rests on.** Nothing in this contract can move a settlement balance
        // that is not attributable to a distribution — all three outbound
        // transfers are `amount`-derived — so a surplus from *any* cause is
        // locked here permanently, and the vault's address is public in every
        // `DistributionCreated` event, so a mis-addressed transfer is
        // unrecoverable.
        //
        // **Accepted with the lock** (SN-16): every outflow stays tied to a
        // distribution.
        if received < record.amount {
            return Err(Error::DepositUnderFunded);
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Views
    // -----------------------------------------------------------------------

    /// The distribution stored under `id`.
    pub fn distribution(e: Env, id: u64) -> Result<Distribution, Error> {
        storage::extend_instance(&e);
        storage::get_distribution(&e, id).ok_or(Error::DistributionNotFound)
    }

    /// How many distributions have been created.
    pub fn distribution_count(e: Env) -> u64 {
        storage::extend_instance(&e);
        storage::next_distribution_id(&e)
    }
}

// Item 27's whole body, with the role check lifted out to the caller.
//
// **Why this exists, and why it is not named `_unchecked`.** Every value
// guard below is still applied — `amount`, the snapshot's existence, the
// deadline's ordering. The *only* thing the caller takes responsibility for
// is authorising the operator, exactly once, before calling in. Naming it
// `unchecked` would tell a reader that a shortcut exists here, and there is
// none.
//
// The reason it is separate at all is a Soroban constraint, not tidiness.
// `schedule_distributions` (`schedule.rs`) authorises its caller and then
// creates one distribution per scheduled payment. Routing those through the
// `create_distribution` entry point would run `caller.require_auth()` a second
// time in the *same* host call frame — a plain associated-function call opens
// no new frame, unlike a genuine cross-contract invocation such as `deposit`'s
// `settlement.transfer` — and the host permits one recorded invocation per
// frame. The result is `Error(Auth, ExistingValue)` ("frame is already
// authorized") on a batch of any size, including one.
//
// A free function rather than an associated one, deliberately: anything `pub`
// inside the `#[contractimpl]` block above becomes an exported contract entry
// point, and this must not be callable from outside — it is the path with no
// role check on it.
pub(crate) fn create_preauthorised(
    e: &Env,
    caller: Address,
    settlement_token: Address,
    snapshot_time: u64,
    amount: i128,
    claim_deadline: Option<u64>,
) -> Result<u64, Error> {
    if amount <= 0 {
        return Err(Error::InvalidAmount);
    }

    // Re-checked, together with `time <= now`, at `open_claims` — the whole
    // pending queue stays mutable (reschedule, unschedule) until its time
    // passes, so this only establishes that `snapshot_time` names *some*
    // scheduled snapshot, not that it is final.
    let snapshot_engine = storage::snapshot_engine(e)?;
    if !SnapshotReaderClient::new(e, &snapshot_engine).snapshot_exists(&snapshot_time) {
        return Err(Error::SnapshotNotScheduled);
    }

    // Two orderings, and both are needed. `snapshot_time` may be in the past —
    // item 27 explicitly permits naming an already-created snapshot — so
    // ordering the deadline against it alone says nothing about whether the
    // window is still open. A deadline of `snapshot_time + 1` against a
    // snapshot from last year passes the first check and is already lapsed.
    //
    // Without the second check: a distribution that creates, funds and
    // *opens* cleanly, that no holder can ever claim from (`claim` refuses past
    // the deadline), and whose whole deposit `reclaim` sweeps to any address
    // the withdrawer names — reachable with no waiting and no pause. Distinct
    // from AR-1 in `security-notes.md`, which needs a pause: this would need
    // only a badly-ordered pair of numbers.
    //
    // `<=` rather than `<`, matching `ClaimPeriodZero`'s reasoning in
    // `errors.rs`: a window that closes in the same ledger it opened is not a
    // deadline, it is a distribution nobody can claim from.
    if let Some(deadline) = claim_deadline {
        if deadline <= snapshot_time {
            return Err(Error::ClaimDeadlineBeforeSnapshot);
        }
        if deadline <= e.ledger().timestamp() {
            return Err(Error::ClaimDeadlineInPast);
        }
    }

    let id = storage::allocate_distribution_id(e);
    let record = Distribution {
        settlement_token: settlement_token.clone(),
        snapshot_time,
        amount,
        claim_deadline,
        state: DistributionState::Created,
        snapshot_supply: 0,
        paid: 0,
    };
    storage::set_distribution(e, id, &record);

    DistributionCreated { caller, id, settlement_token, snapshot_time, amount }.publish(e);
    Ok(id)
}

/// Role checks specific to this module — split out so `create_distribution`
/// and `deposit` read as their spec behaviour first.
mod auth {
    use super::*;

    pub fn require_operator(e: &Env, caller: &Address) -> Result<(), Error> {
        crate::auth::require_role(e, caller, roles::DISTRIBUTION_OPERATOR)
    }

    pub fn require_depositor(e: &Env, caller: &Address) -> Result<(), Error> {
        crate::auth::require_role(e, caller, roles::DISTRIBUTION_DEPOSITOR)
    }
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------
//
// Every privileged mutator above carries the acting `caller` — an actor not
// recoverable from the event stream is not auditable, as on `cmtat-token`'s
// `AddressFrozen`/`ForcedTransfer`.

/// `["distribution_created", id]`, data `{ caller, settlement_token,
/// snapshot_time, amount }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DistributionCreated {
    #[topic]
    pub id: u64,
    pub caller: Address,
    pub settlement_token: Address,
    pub snapshot_time: u64,
    pub amount: i128,
}

/// `["deposited", id]`, data `{ caller, amount }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Deposited {
    #[topic]
    pub id: u64,
    pub caller: Address,
    pub amount: i128,
}
