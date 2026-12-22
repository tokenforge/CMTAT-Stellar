//! Schedule and unschedule a batch of distributions — spec items 31 and 32.
//!
//! # Item 31
//!
//! > "31. Distribution schedule: Define a schedule for interest payments [and
//! > repayment of the par value at maturity], based on the token attributes."
//!
//! # Item 32
//!
//! > "32. Distribution unschedule: Cancel the previously set schedule for
//! > interest payments [and repayment of the principal amount at maturity]."
//!
//! # What a "schedule" is here, and what it cannot be
//!
//! On-chain derivation from the CMTAT debt attributes
//! (`cmtat-token/src/config.rs`'s `DebtInstrument`) is not available, and that
//! is deliberate, not an oversight. `coupon_payment_frequency`,
//! `interest_payment_date`, `maturity_date` and `interest_schedule_format` are
//! free-text `String`s — the reference's own `ICMTATDebt` shape — so no
//! payment date can be derived from them by any contract. `par_value` and
//! `interest_rate` are numeric, but `interest_rate` carries no defined scale
//! (`config.rs`: "Nothing here interprets the scale — that reading is the
//! caller's"), so deriving a payment amount from it would mean inventing
//! basis points on an issuer's behalf. Soroban also has no scheduler, so
//! nothing here could fire on a date even if one were computed.
//!
//! So a schedule is **a grouped batch of item-27 distributions** — one per
//! issuer-supplied `(snapshot_time, amount)` pair, created and cancelled
//! together. Items 31-32 add no new payment machinery of their own; they
//! group and ungroup item 27's `create_distribution`. That grouping is what
//! makes item 32's "cancel the previously set schedule" precise: a schedule,
//! not a single distribution.
//!
//! # `claim_period` is a duration, not an absolute deadline
//!
//! Each created distribution gets `claim_deadline = Some(snapshot_time +
//! claim_period)`, or `None` if `claim_period` is `None`. A single absolute
//! deadline cannot work across payments at different record dates: it would
//! already be in the past for the later ones. `CMTA/IncomeVault`'s own
//! `timeLimitToWithdraw` agrees — it too is a duration added to the record
//! date, not a fixed instant.
//!
//! # Reusing `create_distribution` rather than duplicating its guards
//!
//! Every member of a schedule is created by
//! `distribution::create_preauthorised` — the body
//! [`DistributionVaultContract::create_distribution`] itself runs after its
//! authorisation check, not a second copy of its guards. That is what makes
//! "the same guards" and "the same event" true by construction instead of by
//! keeping two copies in sync. The authorisation is checked once, for the
//! whole call: a second `require_auth()` for the same address in one call
//! frame would abort. It also gives the batch its atomicity for free — this is a plain function
//! call, not a cross-contract invocation, so a later payment's rejection
//! aborts the whole top-level call and every earlier write in this batch
//! unwinds with it, the same as any other guard failure in this contract.

use soroban_sdk::{contractevent, contractimpl, contracttype, Address, Env, Vec};

use cmtat_types::roles;

use crate::errors::Error;
use crate::{
    storage, DistributionState, DistributionVaultContract, DistributionVaultContractArgs,
    DistributionVaultContractClient,
};

// **Payment batches are not capped**, as no token batch is (divergence D-55):
// `payments` is transient input, and an oversized batch fails the operator's
// own transaction, in simulation, with nothing written. Each member is a full
// `create_distribution` — its own id, persistent write and
// `DistributionCreated` event — and with every contract registered as Wasm and
// the network's limits enforced, the event limit binds first: **54** payments
// fit and the host refuses 55 (`security-notes.md` SN-22).

/// One member of a schedule: a record date and the amount due at it.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduledPayment {
    /// The CMTAT token snapshot time this payment is computed from — must
    /// name a scheduled snapshot, exactly as `create_distribution`'s own
    /// `snapshot_time` requires.
    pub snapshot_time: u64,
    /// The amount due at `snapshot_time`.
    pub amount: i128,
}

#[contractimpl]
impl DistributionVaultContract {
    /// Define a schedule of `payments` (item 31). `DISTRIBUTION_OPERATOR`
    /// only.
    ///
    /// Each payment is created exactly as [`Self::create_distribution`] would
    /// create it on its own — same guards, same `DistributionCreated` event —
    /// with `claim_deadline` derived as `snapshot_time + claim_period`
    /// (module doc) rather than taken as a parameter. Rejects an empty batch
    /// ([`Error::EmptyPaymentSchedule`]).
    /// Any payment `create_distribution` itself would reject aborts the whole
    /// call — no partial schedule, and no partial distribution, is left
    /// behind.
    pub fn schedule_distributions(
        e: Env,
        caller: Address,
        settlement_token: Address,
        payments: Vec<ScheduledPayment>,
        claim_period: Option<u64>,
    ) -> Result<u64, Error> {
        storage::extend_instance(&e);
        auth::require_operator(&e, &caller)?;

        if payments.is_empty() {
            return Err(Error::EmptyPaymentSchedule);
        }
        if claim_period == Some(0) {
            return Err(Error::ClaimPeriodZero);
        }

        let mut ids = Vec::new(&e);
        for payment in payments.iter() {
            let deadline = match claim_period {
                // A duration added to *this* payment's own record date, not
                // one deadline shared across the batch — module doc.
                Some(period) => Some(
                    payment
                        .snapshot_time
                        .checked_add(period)
                        .ok_or(Error::ClaimDeadlineOverflow)?,
                ),
                None => None,
            };
            // Not the public `create_distribution` entry point: that calls
            // `caller.require_auth()` itself, and Soroban does not allow a
            // second `require_auth()` for the same address in the same call
            // frame (a plain associated-function call, unlike a
            // cross-contract invocation, does not open a new one) — the
            // operator check above already authorised this whole call.
            // `create_preauthorised` is `distribution.rs`'s auth-free body,
            // shared so this reuses its exact guards and event rather than
            // duplicating them.
            let id = crate::distribution::create_preauthorised(
                &e,
                caller.clone(),
                settlement_token.clone(),
                payment.snapshot_time,
                payment.amount,
                deadline,
            )?;
            ids.push_back(id);
        }

        let schedule_id = storage::allocate_schedule_id(&e);
        let count = ids.len();
        storage::set_schedule(&e, schedule_id, &ids);

        DistributionsScheduled { caller, schedule_id, count, settlement_token }.publish(&e);
        Ok(schedule_id)
    }

    /// Cancel every member of schedule `schedule_id` still cancellable (item
    /// 32). `DISTRIBUTION_OPERATOR` only.
    ///
    /// A member is cancellable when it is still `Created` **and** its record
    /// date has not yet passed — a `Funded` or `Open` member is left alone
    /// (money has already moved, or the entitlement is already fixed), and so
    /// is a `Created` member whose `snapshot_time` has already passed, for
    /// the same reason `open_claims` treats that moment as the entitlement's
    /// cutoff. Cancelling zero members is **not** an error — an unknown
    /// `schedule_id` is ([`Error::ScheduleNotFound`]). Returns the number
    /// cancelled.
    pub fn unschedule_distributions(
        e: Env,
        caller: Address,
        schedule_id: u64,
    ) -> Result<u32, Error> {
        storage::extend_instance(&e);
        auth::require_operator(&e, &caller)?;

        let ids = storage::get_schedule(&e, schedule_id).ok_or(Error::ScheduleNotFound)?;
        let now = e.ledger().timestamp();
        let mut cancelled: u32 = 0;
        for id in ids.iter() {
            // A schedule can only name ids `schedule_distributions` itself
            // wrote, so a missing record here would be this contract's own
            // bug, not bad input — `expect`, not a propagated error.
            let mut record = storage::get_distribution(&e, id).expect("schedule member must exist");
            if record.state == DistributionState::Created && record.snapshot_time > now {
                record.state = DistributionState::Cancelled;
                storage::set_distribution(&e, id, &record);
                cancelled += 1;
            }
        }

        DistributionsUnscheduled { caller, schedule_id, cancelled }.publish(&e);
        Ok(cancelled)
    }

    // -----------------------------------------------------------------------
    // Views
    // -----------------------------------------------------------------------

    /// The distribution ids making up schedule `schedule_id`, in the order
    /// `schedule_distributions` created them.
    pub fn schedule(e: Env, schedule_id: u64) -> Result<Vec<u64>, Error> {
        storage::extend_instance(&e);
        storage::get_schedule(&e, schedule_id).ok_or(Error::ScheduleNotFound)
    }

    /// How many schedules have been created.
    pub fn schedule_count(e: Env) -> u64 {
        storage::extend_instance(&e);
        storage::next_schedule_id(&e)
    }
}

/// Role checks specific to this module — mirrors `distribution.rs`,
/// `eligibility.rs` and `claim.rs`'s own local `mod auth`, each a private
/// binding onto `crate::auth::require_role` rather than a shared one, so
/// every module reads its guard next to the entry point it gates.
mod auth {
    use super::*;

    pub fn require_operator(e: &Env, caller: &Address) -> Result<(), Error> {
        crate::auth::require_role(e, caller, roles::DISTRIBUTION_OPERATOR)
    }
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

/// `["distributions_scheduled", schedule_id]`, data `{ caller, count,
/// settlement_token }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DistributionsScheduled {
    #[topic]
    pub schedule_id: u64,
    pub caller: Address,
    pub count: u32,
    pub settlement_token: Address,
}

/// `["distributions_unscheduled", schedule_id]`, data `{ caller, cancelled
/// }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DistributionsUnscheduled {
    #[topic]
    pub schedule_id: u64,
    pub caller: Address,
    pub cancelled: u32,
}
