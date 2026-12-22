//! Claim a distribution (item 30), plus `distribute`, `distribute_best_effort`
//! and `reclaim` — platform additions, no spec item.
//!
//! # Item 30
//!
//! > "Allow token holders to claim their share of a deposit, identified by a
//! > deposit Identification, according to the token balance at the snapshot
//! > created at the defined time/height."
//!
//! Pro rata against the denominator `open_claims` (`eligibility.rs`) fixed —
//! `Distribution::snapshot_supply`, the snapshot's whole supply, never the
//! live `snapshot_total_supply_exact`. Eligibility is the account's flag, read
//! when each payout is made (item 28): an excluded holder's share stays in
//! the vault, paid if they are re-admitted in time, swept by `reclaim` if not.
//!
//! # `distribute`, `distribute_best_effort` and `reclaim`
//!
//! None has a spec item. The two pushes are the operator's counterpart to a
//! holder's own `claim` — same computation, same inputs, so a holder
//! who never calls in gets paid anyway. Both skip a holder already claimed,
//! flagged ineligible, or with no snapshot balance rather than aborting the
//! batch.
//! They differ only on a holder the settlement token will not pay, and follow
//! `CMTA/IncomeVault` v2.0.0-rc0 in doing so: `distribute` is all or nothing,
//! as its `distributeDividend` is, and `distribute_best_effort` skips the
//! holder with `PayoutSkipped`, as its `distributeDividendBestEffort` does, so
//! one bad address in a large push need not block every other holder in it.
//! A vault that can tell it cannot pay — its balance short, or, on a Stellar
//! Asset Contract, its own authorization revoked — is not skipped past; that
//! fails the batch with `VaultCannotPay`.
//!
//! **An excluded holder is where the two differ from `IncomeVault`.** Its
//! frozen holder is a transfer restriction, so `distributeDividend` reverts on
//! one and `distributeDividendBestEffort` skips it with
//! `DividendDistributionSkipped`. Here both pushes skip an excluded holder
//! silently, as they skip one already paid, and `Distributed.holders_paid`
//! counts who was paid. The exclusion is not a refusal the operator meets by
//! surprise: `set_eligibility` and both pushes need the same
//! `DISTRIBUTION_OPERATOR` role, and the `EligibilitySet` events record every
//! exclusion.
//!
//! `reclaim` sweeps what is left of a **funded** or open distribution —
//! normally once `claim_deadline` has passed, when what remains is the
//! unclaimed amount plus integer division's floor residue (at most
//! `holders - 1` units, per this module's `payout`).
//!
//! `reclaim` has a second path with no deadline in it, and it is there to
//! prevent funds being locked forever: a funded distribution whose snapshot has
//! been unscheduled or rescheduled away on the token side can never be opened,
//! so no holder can ever claim against it, and with no `claim_deadline` set
//! there would otherwise be no way to get the deposit back out. The token owes
//! the vault nothing and may reschedule freely (the dependency runs one way,
//! vault to token), so that is reachable through ordinary token-side
//! administration rather than only through malice.
//!
//! What `reclaim` must **never** do is pay out for a distribution that was
//! never funded. Without a state guard it would pay `amount - paid` in any
//! state, and because distributions share one settlement-token balance that
//! money would come out of other distributions' deposits. See its own comment.

use soroban_sdk::{contractevent, contractimpl, token, Address, Env, MuxedAddress, Vec, U256};

use cmtat_types::{roles, EngineBindingClient, SnapshotReaderClient};

use crate::errors::Error;
use crate::{
    storage, DistributionState, DistributionVaultContract, DistributionVaultContractArgs,
    DistributionVaultContractClient,
};

// **There is no minimum notice, as in the reference.**
//
// A minimum notice period would have no basis in either authority. Checked
// against both:
//
// - **The specification says nothing about claim deadlines at all.** Items 27-32
//   describe deposit, eligibility, claim and schedule; the window is not a
//   spec concept, so nothing about its length can be derived from the spec.
// - **`CMTA/IncomeVault` has a deadline and sets no minimum either.** Its
//   `timeLimitToWithdraw` is the operator's to choose.
//
// So the reference treats the window length as entirely the issuer's, and a
// floor would be this implementation legislating a policy neither authority
// asks for. What applies is the **add-only** rule, which is stricter than the
// reference — a deadline may be introduced where there is
// none but never changed, so a window holders were already promised stays as
// it is.
//
// Recorded as divergence D-60.

/// `amount * balance / snapshot_supply`, floored. The sum of every holder's
/// payout is therefore at most `amount` — the difference is the residue
/// `reclaim` sweeps.
///
/// # The product is computed in 256 bits, and it has to be
///
/// `amount * balance` overflows `i128` at realistic settings even though the
/// *result* never comes close. `decimals` is issuer-configurable to 18 (D-35)
/// and the settlement asset's decimals are whatever its issuer chose, so an
/// 18/18 pairing makes a 1,000-token distribution `1e21` and a holding of one
/// whole security token `1e18` — a product of `1e39` against an `i128` ceiling
/// of `1.7e38`. Nothing about that is exotic.
///
/// The failure lands in the worst possible place. `open_claims` does no
/// arithmetic on `amount`, so it succeeds; the settlement asset is already in
/// the vault by then; and *every* `claim` and `distribute` afterwards reverts
/// with `AmountOverflow`. The money is locked, not lost, but there is no path
/// that pays it out.
///
/// The reference computes the same product in `uint256` and never meets this.
///
/// **Narrowing back is safe, and not by luck.** Every holder's snapshot
/// balance is part of `snapshot_supply`, the snapshot's whole supply, so
/// `balance <= snapshot_supply` and the quotient is bounded by `amount`, itself
/// an `i128`. The `try_from` below is a belt-and-braces check
/// on that reasoning rather than a case anyone expects to hit.
fn payout(e: &Env, amount: i128, balance: i128, snapshot_supply: i128) -> Result<i128, Error> {
    // `U256` is unsigned, so a negative would wrap into an enormous positive
    // rather than failing. Every call site already guarantees these are
    // positive; the guard is here because this function must not depend on
    // that being true of a future one.
    if amount < 0 || balance < 0 {
        return Err(Error::InvalidAmount);
    }
    // `snapshot_supply > 0` is an `open_claims` invariant (`Error::NoSnapshotSupply`
    // otherwise), so this division never sees a zero denominator.
    if snapshot_supply <= 0 {
        return Err(Error::NoSnapshotSupply);
    }

    let numerator = U256::from_u128(e, amount as u128).mul(&U256::from_u128(e, balance as u128));
    let quotient = numerator.div(&U256::from_u128(e, snapshot_supply as u128));

    let quotient = quotient.to_u128().ok_or(Error::AmountOverflow)?;
    i128::try_from(quotient).map_err(|_| Error::AmountOverflow)
}

/// Establish that `engine` is still the token's snapshot engine.
/// [`Error::SnapshotEngineNotCurrent`] if it is not.
///
// **Two cross-contract reads, and where they are placed is the whole design.**
// `engine.bound_token()` then `token.snapshot_engine()`, requiring the round
// trip to come back to `engine`. See `cmtat_types::EngineBinding` for why the
// token is the only authority on this and the engine cannot answer for itself.
//
// Called **once per entry point, never per holder.** The two pushes loop over
// holders and are bounded by measured fits; putting this inside the loop would
// scale a fixed check by N and eat headroom that was expensively derived.
// `claim` pays one holder, so once there is once anyway.
//
// **On every claim-path call, not only `open_claims`.** Checking at the gate
// alone would leave a window open: an engine replaced *after* claims open, on
// a distribution already accepting claims.
// The cost is two reads on a path that is not in a loop, against a failure that
// pays strangers out of holders' money.
//
// **Not on `reclaim`, deliberately.** `reclaim` sweeps to the issuer rather
// than paying holders, and it is the recovery from exactly this state: let the
// window lapse, take the deposit back. Gating it would convert V-1 from a
// payout hole into a fund lock, which is a trade this project refuses. Its rescue
// branch does read the engine, and against an orphaned one that read returns a
// live supply — which makes the rescue *less* likely to fire, so the
// conservative direction.
pub(crate) fn require_current_engine(
    e: &Env,
    engine: &Address,
    snapshot_time: u64,
) -> Result<(), Error> {
    let token = SnapshotReaderClient::new(e, engine).bound_token();
    let binding = EngineBindingClient::new(e, &token);
    if binding.snapshot_engine().as_ref() != Some(engine) {
        return Err(Error::SnapshotEngineNotCurrent);
    }
    // **Identity is not enough, and this second test is the whole of SN-14.**
    // The check above is point-in-time. `set_engine` refuses only
    // `current == new`, so E1 -> E2 -> E1 is ordinary administration and the
    // identity test passes afterwards — while E1 heard nothing for the whole of
    // E2's tenure, so every account that moved in that window has no entry
    // covering the record date and resolves to its *live* balance. V-1 again,
    // with the guard green.
    //
    // Requiring the attachment to predate the record date turns "is this the
    // token's engine?" into "has it been the token's engine continuously since
    // the balances we are about to pay against were taken?". Re-attachment
    // rewrites the stamp, so the churned case fails closed — correctly, because
    // those balances genuinely cannot be trusted.
    //
    // **The `None` arm catches upgrades, not virgin tokens.** A token that
    // never attached an engine is already
    // rejected three lines above, where `snapshot_engine()` returns `None` and
    // fails the identity test — `set_engine` cannot produce `Some(engine)` with
    // an absent stamp. The only state that reaches here is a token that
    // reports an engine and no stamp, which only an upgrade from code that does
    // not write the stamp can produce.
    //
    // For such a token the guard fails closed on every record date and cannot
    // be talked round: `set_engine` stamps `now`, and re-attaching the same
    // address is refused as `SnapshotEngineUnchanged`, so restoring identity
    // takes two hops and both stamp later than any past snapshot. Failing
    // closed is the right direction: an unstamped token cannot evidence
    // continuity.
    // **`<`, not `<=`, and the difference is a real window.** A balance change
    // *at* `snapshot_time` is already after the record date as far as the
    // engine is concerned — `eligible_snapshot_time` returns the newest slot
    // with `t <= now` — so it must be recorded. With `<=`, an engine attached
    // in the same ledger as the record date passes the guard while any transfer
    // earlier in that ledger went unrecorded, and those accounts fall through
    // to their live balances: V-1 exactly, with this guard green. Stellar
    // ledgers hold many transactions, so that is not a single-slot race.
    // Rejecting attachment during the record-date ledger itself costs nothing —
    // it is the one case that cannot be trusted.
    match binding.snapshot_engine_bound_since() {
        Some(since) if since < snapshot_time => Ok(()),
        _ => Err(Error::SnapshotEngineNotCurrent),
    }
}

/// Add `amount` to a distribution's running `paid`, refusing to take it past
/// `total`. [`Error::DistributionExhausted`] if it would.
///
// **The invariant `payout`'s doc above reasons from is not self-enforcing, and
// that is why this exists.** That argument runs: every holder's snapshot
// balance is part of `snapshot_supply`, so the balances divided sum to the
// supply divided by, so the payouts sum to at most `amount`, however many
// holders are excluded or re-admitted along the way. Every step is
// true *of snapshot balances*. It says nothing about what happens when the
// figures the vault reads are not snapshot balances — and
// `snapshot_balance_of_exact` returns a **live** balance for any account with
// no recorded entry at the record date, which is every account once an engine
// stops being told about transfers.
//
// So without this bound the sum could exceed `amount`.
//
// It is a backstop and not a fix: it bounds the damage to one distribution's
// own deposit instead of the whole shared settlement balance. What lets a
// stranger be paid at all is upstream of here.
fn add_paid(paid: i128, amount: i128, total: i128) -> Result<i128, Error> {
    let next = paid.checked_add(amount).ok_or(Error::AmountOverflow)?;
    if next > total {
        return Err(Error::DistributionExhausted);
    }
    Ok(next)
}

// Asked by `distribute_best_effort` only after a transfer from the vault has
// failed, to tell whose failure it was. A Stellar Asset Contract checks the
// sender before the receiver, so a vault that cannot pay fails every transfer
// in a batch exactly as a refused holder fails one — same call, and for
// revocation the same error code (11) — so without this a revoked vault would
// be reported as one `PayoutSkipped` per holder.
//
// Two questions, both answerable for a SAC: is the vault's balance below what
// this holder is owed (a clawback from the vault, a downward rebase, SN-10), and
// has the asset's issuer revoked the vault itself. The balance is shared by
// every distribution in the asset, so the first answer says the vault is short,
// not which distribution is (SN-21). `authorized` is SAC-only; on
// any other SEP-41 token the call fails and is read as no information, so there
// a revoked vault still surfaces as skips. Both are `try_` calls for the same
// reason: a diagnostic must not become a new way for the batch to fail.
fn vault_cannot_pay(e: &Env, settlement: &Address, vault: &Address, amount: i128) -> bool {
    if matches!(token::TokenClient::new(e, settlement).try_balance(vault), Ok(Ok(b)) if b < amount)
    {
        return true;
    }
    matches!(token::StellarAssetClient::new(e, settlement).try_authorized(vault), Ok(Ok(false)))
}

// **Holder batches are not capped**, as no token batch is (divergence D-55):
// `holders` is transient input, and an oversized batch fails the operator's own
// transaction, in simulation, with nothing written. Measured with every
// contract registered as Wasm and the network's limits enforced — each holder
// costs an eligibility-flag read, a snapshot-engine read and a settlement
// transfer, with the vault's `Claimed` event and the asset's own transfer event
// (`security-notes.md` SN-22, `cmtat-token/tests/wasm_fit_probe.rs`):
//
//     settlement asset            holders   binding limit
//     Stellar Asset Contract      38        events
//     a CMTAT token               42        footprint
//
// An excluded holder is skipped before any transfer, so a batch with nobody
// excluded is the costliest and is what is measured. Those holders have no
// snapshot history. Each doubling of a holder's history adds a ledger entry to
// the footprint, so against long histories the 400-entry limit binds below
// these figures; the batch then fails in simulation and is sent in smaller
// parts. `distribute_best_effort` is measured with every holder refused: 63,
// memory binding. `security-notes.md` SN-22 carries the figures; an operator with more holders pays them in several calls, and
// [`DistributionVaultContract::claim`] is always available to the holder.

#[contractimpl]
impl DistributionVaultContract {
    /// Claim `id`'s pro-rata share. No role — item 30 is a holder
    /// functionality; `holder` authorises directly.
    ///
    /// Requires claims to be open ([`Error::ClaimsNotOpen`]), the claim
    /// window (if any) not yet closed ([`Error::ClaimWindowClosed`]), no
    /// prior claim ([`Error::AlreadyClaimed`]), `holder` not flagged
    /// ineligible ([`Error::NotEligible`]), and a positive snapshot
    /// balance ([`Error::NoSnapshotBalance`]). Returns the amount paid.
    pub fn claim(e: Env, holder: Address, id: u64) -> Result<i128, Error> {
        storage::extend_instance(&e);
        holder.require_auth();
        crate::pause::require_not_paused(&e)?;

        let mut record = storage::get_distribution(&e, id).ok_or(Error::DistributionNotFound)?;
        if record.state != DistributionState::Open {
            return Err(Error::ClaimsNotOpen);
        }
        if let Some(deadline) = record.claim_deadline {
            if e.ledger().timestamp() > deadline {
                return Err(Error::ClaimWindowClosed);
            }
        }
        if storage::has_claimed(&e, id, &holder) {
            return Err(Error::AlreadyClaimed);
        }
        if storage::is_ineligible(&e, &holder) {
            return Err(Error::NotEligible);
        }

        let snapshot_engine = storage::snapshot_engine(&e)?;
        require_current_engine(&e, &snapshot_engine, record.snapshot_time)?;
        let balance = SnapshotReaderClient::new(&e, &snapshot_engine)
            .snapshot_balance_of_exact(&record.snapshot_time, &holder);
        if balance <= 0 {
            return Err(Error::NoSnapshotBalance);
        }
        let amount = payout(&e, record.amount, balance, record.snapshot_supply)?;

        // Write before the external transfer. Soroban forbids reentrancy so
        // no guard is strictly needed, but the ordering is free and leaves
        // nothing to clean up if the token call ever trapped.
        storage::mark_claimed(&e, id, &holder);
        record.paid = add_paid(record.paid, amount, record.amount)?;
        storage::set_distribution(&e, id, &record);

        Claimed { id, holder: holder.clone(), amount }.publish(&e);

        let settlement = token::TokenClient::new(&e, &record.settlement_token);
        let vault = e.current_contract_address();
        let to: MuxedAddress = holder.into();
        settlement.transfer(&vault, &to, &amount);

        Ok(amount)
    }

    // The deadline is checked by both push paths on exactly the same terms as
    // in `claim`, and that symmetry is deliberate. `claim` and the pushes pay
    // the same entitlement, computed from the same inputs, and differ
    // only in who initiates — so a holder refused at `deadline + 1` on their
    // own claim, but paid at `deadline + 1` by an operator push, would mean the
    // vault gives two answers to one question.
    //
    // It also removes a race. `reclaim` becomes available the instant the
    // deadline passes, so an ungated push would leave two operator paths live
    // at once with opposite meanings — one paying holders, one sweeping the
    // same balance to the issuer.
    //
    // **All or nothing, as `IncomeVault` does it in both versions.** v2.0.0-rc0
    // keeps `distributeDividend` strict on purpose — "so a blocked address
    // cannot be silently dropped from a payout the operator believes
    // succeeded" (`IncomeVaultRestricted.sol:178-183`) — and adds a separate
    // `distributeDividendBestEffort`, which is `distribute_best_effort` below.
    // One difference: upstream's revert names the blocked address, and a
    // Soroban contract error is a bare number, so here the token's own error
    // comes back and the address is in the simulation's diagnostic events.
    /// Push `id`'s payout to each of `holders`. `DISTRIBUTION_OPERATOR` only.
    ///
    /// All or nothing: a holder the settlement token will not pay fails the
    /// whole call with the token's error; [`Self::distribute_best_effort`]
    /// skips them instead. Rejects after `claim_deadline`
    /// ([`Error::ClaimWindowClosed`]), as [`Self::claim`] does. Silently skips
    /// a holder already claimed, flagged ineligible, or with no snapshot
    /// balance, so a duplicate address in `holders` is paid at most
    /// once.
    pub fn distribute(
        e: Env,
        caller: Address,
        id: u64,
        holders: Vec<Address>,
    ) -> Result<(), Error> {
        push(&e, caller, id, holders, false).map(|_| ())
    }

    /// As [`Self::distribute`], but a holder the settlement token will not pay
    /// is skipped with [`PayoutSkipped`] and stays owed until `claim_deadline`.
    /// Returns the skipped holders. Fails with [`Error::VaultCannotPay`] if the
    /// vault's own balance is short, or if a Stellar Asset Contract has
    /// revoked the vault.
    pub fn distribute_best_effort(
        e: Env,
        caller: Address,
        id: u64,
        holders: Vec<Address>,
    ) -> Result<Vec<Address>, Error> {
        push(&e, caller, id, holders, true)
    }

    // **S-4: the state with no exit.**
    //
    // `reclaim` needs `window_closed`, which is `false` for `claim_deadline:
    // None` at every timestamp there is. Its emergency rescue is the other way
    // out, and that fires only for `state == Funded`. So a distribution created
    // without a deadline and then *opened* could never be resolved without this
    // call: every unclaimed unit would stay in the vault permanently, including
    // the floor residue that integer division leaves on very nearly every
    // distribution.
    //
    // # Why this, and not one of the two simpler answers
    //
    // **Not "reject `claim_deadline: None` at creation".** A perpetual claim
    // window is a supported shape, and the CLI happy-path scenario chooses it.
    // Removing it to fix its consequence is the wrong trade.
    //
    // **Not "extend the rescue to `Open`".** The rescue may fire before a
    // window closes only because it fires where *no entitlement can ever
    // exist* — an unopenable distribution has no claimants. An open one does,
    // and sweeping it would take money from holders who still have a right to
    // it. That line is the whole reason the rescue is safe and it must not be
    // crossed.
    //
    // So: give the state an exit that respects the claimants. A deadline may be
    // **added** where there is none and never changed where there is one.
    // That converts "locked forever" into "recoverable" without handing an
    // operator a way to retract a window holders were already promised.
    //
    // **`DISTRIBUTION_OPERATOR`, because that is where the reference puts it.**
    // `setTimeLimitToWithdraw` — IncomeVault's only control over the claim
    // window — is `onlyRole(INCOME_VAULT_OPERATOR_ROLE)`
    // (`IncomeVaultRestricted.sol:113`), while `withdraw` / `withdrawAll` are
    // `INCOME_VAULT_WITHDRAW_ROLE`. Configuring the window and taking the money
    // out are separate roles upstream, and this is configuration.
    /// Set a `claim_deadline` on a distribution that has none.
    /// `DISTRIBUTION_OPERATOR` only.
    ///
    /// Refuses if one is already set ([`Error::ClaimDeadlineAlreadySet`]) — a
    /// deadline may be added, never changed, so a window holders were promised
    /// cannot be retracted. Ordered after the snapshot and after now, on the
    /// same terms as `create_distribution`; how long the window runs is the
    /// issuer's choice. This is how a distribution opened with no deadline
    /// becomes reclaimable.
    pub fn set_claim_deadline(
        e: Env,
        caller: Address,
        id: u64,
        deadline: u64,
    ) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_operator(&e, &caller)?;
        // **Pause-gated, and the reason is AR-1 rather than tidiness.** `pause`
        // stops `claim` and `distribute`; starting a countdown to `reclaim`
        // while no holder is able to claim would be starting a clock nobody can
        // beat.
        //
        // ⚠ Note what this call does to AR-1 even so. A distribution with no
        // deadline is *immune* to it — there is no window to pause across —
        // and this call gives it one. The accepted risk is the same in shape
        // and wider in reach, and that is recorded rather than left for
        // someone to notice.
        crate::pause::require_not_paused(&e)?;

        let mut record = storage::get_distribution(&e, id).ok_or(Error::DistributionNotFound)?;
        // **`Open` only, not `Funded`.** Accepting both would copy `reclaim`'s
        // state arm without copying the condition that makes it safe there.
        //
        // S-4 is a lock on distributions holders can already claim from.
        // `Funded` is not that: `claim` requires `Open`, and only
        // `DISTRIBUTION_OPERATOR` can open. Accepting `Funded` would let
        // `DISTRIBUTION_WITHDRAW` set a deadline on a distribution nobody was
        // ever able to claim from, wait out the notice, and sweep the whole
        // deposit — a window holders never had, rather than one they were
        // promised. `reclaim`'s own `Funded` arm is safe only because it is
        // paired with an objectively checkable "permanently unopenable" test.
        //
        // Nothing is lost: an openable `Funded` distribution is opened first,
        // and a permanently unopenable one — including one whose engine was
        // orphaned — is `reclaim`'s rescue case.
        match record.state {
            DistributionState::Open => {}
            DistributionState::Funded => return Err(Error::ClaimsNotOpen),
            DistributionState::Created => return Err(Error::NotFunded),
            DistributionState::Cancelled => return Err(Error::DistributionCancelled),
            DistributionState::Reclaimed => return Err(Error::AlreadyReclaimed),
        }
        if record.claim_deadline.is_some() {
            return Err(Error::ClaimDeadlineAlreadySet);
        }

        // **Both orderings, exactly as `create_preauthorised` requires them.**
        //
        // A `Funded` distribution's `snapshot_time` may still be in the future,
        // and being merely in the future says nothing about where that sits. A
        // deadline set between the two passes the clock check and lands
        // *before* the record date, which reopens by a new door precisely the
        // hole `create_preauthorised` closes: the distribution opens cleanly
        // when its snapshot arrives, `claim` refuses every holder as past the
        // deadline, and `reclaim` sweeps the whole deposit to whatever address
        // the withdrawer names.
        //
        // ⚠ **Unreachable, and kept.** Restricting this call to `Open` (see
        // the state match above) subsumes it: opening requires
        // `snapshot_time <= now` and a deadline must be strictly after now, so
        // `deadline > now >= snapshot_time` holds by construction, on the
        // clock check alone (D-60).
        // Defence in depth, on the same reasoning as `reclaim`'s sign check —
        // and the reason it is unreachable is itself pinned by a test, because
        // that reason is what could regress.
        if deadline <= record.snapshot_time {
            return Err(Error::ClaimDeadlineBeforeSnapshot);
        }

        // Ordered against the clock on the same terms as `create_distribution`,
        // and no further: a window that closes in the ledger it opened is not a
        // window, but how long a real one runs is the issuer's to choose.
        if deadline <= e.ledger().timestamp() {
            return Err(Error::ClaimDeadlineInPast);
        }

        record.claim_deadline = Some(deadline);
        storage::set_distribution(&e, id, &record);
        ClaimDeadlineSet { id, caller, deadline }.publish(&e);
        Ok(())
    }

    /// Reclaim `id`'s unclaimed remainder to `to`. `DISTRIBUTION_WITHDRAW`
    /// only.
    ///
    /// The distribution must be `Funded` or `Open` — a distribution that was
    /// never funded pays out nothing ([`Error::NotFunded`]), and a cancelled
    /// one is rejected ([`Error::DistributionCancelled`]).
    ///
    /// Requires either a `claim_deadline` that has passed, or — for a
    /// `Funded` distribution only — that its snapshot no longer exists on the
    /// token, which means it can never be opened and no holder can ever claim
    /// against it. [`Error::ClaimWindowOpen`] otherwise.
    ///
    /// Transfers exactly `amount - paid` of this distribution's own
    /// settlement token, never the vault's raw balance, which several
    /// distributions may share. Returns the amount reclaimed.
    pub fn reclaim(e: Env, caller: Address, id: u64, to: Address) -> Result<i128, Error> {
        storage::extend_instance(&e);
        auth::require_withdraw(&e, &caller)?;
        crate::pause::require_not_paused(&e)?;

        let mut record = storage::get_distribution(&e, id).ok_or(Error::DistributionNotFound)?;

        // **The money must actually have arrived for THIS id.** Without this,
        // `reclaim` pays `amount - paid` for a distribution in *any* state,
        // including one that was never funded — and since several
        // distributions share one settlement-token balance, that payout comes
        // out of other distributions' real deposits.
        //
        // The attack would need no waiting: `create_distribution` requires only
        // that `claim_deadline > snapshot_time` and that the snapshot exists,
        // and an *already-created* snapshot is long past, so a deadline of
        // `snapshot_time + 1` is lapsed the moment it is written. Create a
        // phantom distribution naming any past snapshot for any amount, then
        // reclaim it, and the vault is drained to whatever it holds.
        //
        // Exhaustive, no wildcard: a new `DistributionState` must break this
        // build rather than fall into some default branch, on the same
        // reasoning as `open_claims`.
        match record.state {
            // Funded is allowed as well as Open, and deliberately: it is the
            // only escape for a distribution that can never be opened. See the
            // unopenable branch below.
            DistributionState::Funded | DistributionState::Open => {}
            DistributionState::Created => return Err(Error::NotFunded),
            DistributionState::Cancelled => return Err(Error::DistributionCancelled),
            DistributionState::Reclaimed => return Err(Error::AlreadyReclaimed),
        }

        // Normally: the claim window has closed and what remains is the
        // floor-division residue plus whatever nobody claimed.
        // ⚠ This comparison is wall-clock, and a pause does not stop it. See
        // the accepted-risk note on `pause::pause`: a pause spanning the
        // deadline converts "unclaimed funds return after a fair window" into
        // "there was no window". Known, accepted, and pinned by a test that
        // asserts the weakness so a change to it fails loudly.
        let window_closed = match record.claim_deadline {
            Some(deadline) => e.ledger().timestamp() > deadline,
            None => false,
        };

        // The rescue. A funded distribution whose snapshot has been
        // unscheduled or rescheduled away on the token side can never be
        // opened — `open_claims` requires `snapshot_exists` — so no holder can
        // ever claim against it. With no `claim_deadline` there would then be
        // no path out at all and the deposit would be locked in this contract
        // permanently. The token owes the vault nothing and may reschedule
        // freely (the dependency runs one way, vault to token), so this is
        // reachable by ordinary token-side administration, not only by malice.
        //
        // Safe to allow: if the snapshot is gone, nobody's entitlement exists
        // to be taken. The condition is objectively checkable on-chain rather
        // than asserted by the caller.
        if !window_closed {
            let snapshot_engine = storage::snapshot_engine(&e)?;
            let reader = SnapshotReaderClient::new(&e, &snapshot_engine);
            // Two ways a funded distribution can be **permanently** unopenable,
            // and both are objectively checkable here rather than asserted by
            // the caller. That is the line this rescue must not cross: it
            // releases money before the claim window closes, so it may only
            // fire where no entitlement can ever exist.
            // **The existence check is bound to a `let` and the supply read
            // nested under it, deliberately.** `snapshot_total_supply_exact`
            // traps on a time that is not in the registry — the client declares
            // it as bare `i128`, so an engine-side `Err` becomes a host trap —
            // and `cmtat-types` argues that is safe because the vault calls the
            // two `_exact` reads after `open_claims` has established that the
            // snapshot exists. **That is not true of this call site**, as
            // `cmtat-types` notes: `reclaim`'s rescue runs on a `Funded`
            // distribution, which by definition `open_claims` has never run on.
            //
            // `||` short-circuiting alone — the read in the right operand of
            // `!exists || (...)` — would be load-bearing and invisible: swapping
            // the operands, hoisting the read into a `let` for readability, or
            // splitting the condition into two `if`s would each turn the
            // recovery path into a trap, on the one distribution the recovery
            // exists for.
            let exists = reader.snapshot_exists(&record.snapshot_time);
            // **A third permanent way to be unopenable.**
            // `require_current_engine` refuses `open_claims`
            // when the vault's engine is no longer the token's across this
            // record date, and `bound_since` only ever moves *forward* — every
            // attachment stamps the current ledger time — so once it is past
            // `snapshot_time` it can never come back. `open_claims` is
            // therefore permanently impossible, `set_claim_deadline` is
            // `Open`-only, and without this a distribution funded before the
            // engine was replaced would have no exit at all.
            //
            // That state is reached by two operations this project calls
            // ordinary: fund a distribution, then replace the engine (D-53
            // requires replacement to stay possible). The `deposit` guard
            // closes only the *forward* ordering — deposit
            // against an already-orphaned engine — and does nothing for the more
            // likely one.
            //
            // Safe on the rescue's own terms, which is the line it must not
            // cross: it releases money before a window closes only where **no
            // entitlement can ever exist**. Here no claim can ever be computed,
            // because the only call that could fix `snapshot_supply` is
            // permanently refused. Objectively checkable on-chain, not asserted
            // by the caller.
            let engine_stranded =
                require_current_engine(&e, &snapshot_engine, record.snapshot_time).is_err();
            let unopenable = record.state == DistributionState::Funded
                && (engine_stranded
                    // The snapshot was unscheduled or rescheduled away token
                    // side, so `open_claims` can never pass `snapshot_exists`.
                    || !exists
                    // Or the token had no supply at that moment, so
                    // `snapshot_supply` would be zero and `open_claims`
                    // returns `NoSnapshotSupply` forever. A past snapshot's total
                    // supply cannot change, which is what makes this
                    // permanent rather than merely current.
                    //
                    // Reachable without malice: schedule a snapshot, let its
                    // time pass before the token is issued, then distribute
                    // against it.
                    // ⚠ **Bounded by the clock.** For a `snapshot_time` still
                    // in the future this read falls through to the token's
                    // *live* supply; without the bound, a forward-dated
                    // distribution created while the token had not yet minted
                    // would read `0` and satisfy "permanently unopenable" —
                    // letting
                    // `DISTRIBUTION_WITHDRAW` sweep the deposit immediately,
                    // with no deadline and no notice, before the record date it
                    // was funded for had even arrived. `open_claims` gates the
                    // equivalent read with `SnapshotNotYetCreated`, and so does
                    // this.
                    //
                    // A past snapshot's supply cannot change, which is what
                    // makes the zero-supply case permanent — and that argument
                    // is true only of a *past* snapshot.
                    // Guarded by `exists` explicitly, not by operand order.
                    || (exists
                        && record.snapshot_time <= e.ledger().timestamp()
                        && reader.snapshot_total_supply_exact(&record.snapshot_time) <= 0));
            if !unopenable {
                return Err(Error::ClaimWindowOpen);
            }
        }

        // **`checked_sub` guards overflow, not sign, and the difference is the
        // whole of S-3.** `amount - paid` with `paid > amount` is an ordinary
        // negative `i128`, nowhere near `i128::MIN`, so `checked_sub` returns
        // `Some(-n)` and hands a negative amount to `settlement.transfer`. The
        // Stellar Asset Contract refuses it, so no value moves — but the
        // distribution becomes permanently unresolvable and the refusal
        // surfaces as an undiagnosable trap from a contract the operator did
        // not call.
        //
        // ⚠ **Unreachable given `add_paid` (V-1's blast-radius bound), and kept
        // anyway.** No public path can drive `paid` past `amount`. This is
        // one comparison, and it is the difference between a vault error that
        // names its cause and an opaque abort from a foreign contract, should
        // any future path reach the state. Defence in depth, recorded as such
        // so nobody later deletes it as dead.
        let amount = record.amount.checked_sub(record.paid).ok_or(Error::AmountOverflow)?;
        if amount < 0 {
            return Err(Error::DistributionExhausted);
        }
        record.paid = record.amount;
        // **Terminal, as well as paid in full.** `paid = amount` already stops a
        // second payout — `add_paid` refuses anything past `amount` — and the
        // terminal state stops the distribution re-entering the claim path at
        // all. Left in `Funded`, a swept distribution whose snapshot
        // reappeared at the same time — `schedule_snapshot` accepts
        // any future time, and `unschedule` refuses only past ones, so
        // schedule -> fund -> unschedule -> rescue-reclaim -> schedule again is
        // ordinary administration — `open_claims` would accept it, and only
        // `add_paid` would stand between its holders and the shared
        // settlement-token balance, i.e. other distributions' deposits. Two
        // independent guards, not one.
        //
        // The state guard above closes the same path from the `Created` side.
        // Pinned by `a_rescued_distribution_cannot_be_reopened_if_its_snapshot_returns`.
        record.state = DistributionState::Reclaimed;
        storage::set_distribution(&e, id, &record);

        Reclaimed { caller, id, to: to.clone(), amount }.publish(&e);

        let settlement = token::TokenClient::new(&e, &record.settlement_token);
        let vault = e.current_contract_address();
        let to_muxed: MuxedAddress = to.into();
        settlement.transfer(&vault, &to_muxed, &amount);

        Ok(amount)
    }

    // -----------------------------------------------------------------------
    // Views
    // -----------------------------------------------------------------------

    /// What `holder` would receive from `claim(id)` right now. `0` if the
    /// claim window has closed, or if `holder` has already claimed, is
    /// ineligible, or held nothing at the snapshot. For an ineligible holder
    /// `0` is not "nothing owed": the share is held, and paid on re-admission.
    pub fn claimable(e: Env, id: u64, holder: Address) -> Result<i128, Error> {
        storage::extend_instance(&e);
        let record = storage::get_distribution(&e, id).ok_or(Error::DistributionNotFound)?;
        if record.state != DistributionState::Open {
            return Err(Error::ClaimsNotOpen);
        }
        // `0` rather than an error, and past the deadline as well as the other
        // three cases. This view exists so an integrator can show a holder what
        // `claim` would pay them, so the one thing it must never do is disagree
        // with `claim` — and `claim` refuses past `claim_deadline`. Reporting a
        // positive figure after the deadline would show holders an entitlement
        // they cannot take, and after `reclaim` has swept the remainder it
        // would name money that has already left the vault.
        //
        // An error would be the wrong shape: nothing is malformed about asking,
        // and "you would receive nothing" is the true answer.
        if let Some(deadline) = record.claim_deadline {
            if e.ledger().timestamp() > deadline {
                return Ok(0);
            }
        }
        if storage::has_claimed(&e, id, &holder) {
            return Ok(0);
        }
        if storage::is_ineligible(&e, &holder) {
            return Ok(0);
        }
        let snapshot_engine = storage::snapshot_engine(&e)?;
        // **An error, not `0`, and this is the one place that asymmetry is
        // right.** The three cases above return `0` because "you would receive
        // nothing" is the true answer to a well-formed question. This one is
        // not that: the holder may well be owed something, and the vault has
        // just established it cannot say how much. Reporting `0` would tell a
        // holder they have no entitlement when what is true is that the
        // entitlement cannot currently be computed — and it would agree with
        // `claim` only in the trivial sense that both decline.
        require_current_engine(&e, &snapshot_engine, record.snapshot_time)?;
        let balance = SnapshotReaderClient::new(&e, &snapshot_engine)
            .snapshot_balance_of_exact(&record.snapshot_time, &holder);
        if balance <= 0 {
            return Ok(0);
        }
        payout(&e, record.amount, balance, record.snapshot_supply)
    }

    /// Has `holder` already claimed against distribution `id`?
    pub fn has_claimed(e: Env, id: u64, holder: Address) -> bool {
        storage::extend_instance(&e);
        storage::has_claimed(&e, id, &holder)
    }
}

// Both push paths, one loop, so the two cannot drift apart: the guards, the
// skips for an expected condition and the bound on `paid` are shared, and only
// what happens when the settlement token refuses a holder differs.
fn push(
    e: &Env,
    caller: Address,
    id: u64,
    holders: Vec<Address>,
    best_effort: bool,
) -> Result<Vec<Address>, Error> {
    storage::extend_instance(e);
    auth::require_operator(e, &caller)?;
    crate::pause::require_not_paused(e)?;

    let mut record = storage::get_distribution(e, id).ok_or(Error::DistributionNotFound)?;
    if record.state != DistributionState::Open {
        return Err(Error::ClaimsNotOpen);
    }
    if let Some(deadline) = record.claim_deadline {
        if e.ledger().timestamp() > deadline {
            return Err(Error::ClaimWindowClosed);
        }
    }

    let snapshot_engine = storage::snapshot_engine(e)?;
    // Once, above the loop: a per-holder check would scale a fixed cost with
    // the batch.
    require_current_engine(e, &snapshot_engine, record.snapshot_time)?;
    let reader = SnapshotReaderClient::new(e, &snapshot_engine);
    let settlement = token::TokenClient::new(e, &record.settlement_token);
    let vault = e.current_contract_address();

    let mut holders_paid: u32 = 0;
    let mut skipped = Vec::new(e);
    for holder in holders.iter() {
        if storage::has_claimed(e, id, &holder) {
            continue;
        }
        if storage::is_ineligible(e, &holder) {
            continue;
        }
        let balance = reader.snapshot_balance_of_exact(&record.snapshot_time, &holder);
        if balance <= 0 {
            continue;
        }
        let amount = payout(e, record.amount, balance, record.snapshot_supply)?;

        // Fails the whole call rather than `continue`-ing past it, unlike
        // the skips above. Those are expected conditions — already paid,
        // not eligible. Exhaustion is not: it means the balances being
        // divided do not sum to the supply they are divided by, and
        // quietly paying the rest of the batch out of a distribution that
        // is already over its own amount is the behaviour this bound
        // exists to stop. Soroban reverts the transaction, so nothing is
        // half-paid. Computed before the transfer so the bound is checked
        // whether or not the payment lands; applied only if it does.
        let paid = add_paid(record.paid, amount, record.amount)?;

        let to: MuxedAddress = holder.clone().into();
        if best_effort {
            match settlement.try_transfer(&vault, &to, &amount) {
                Ok(Ok(())) => {}
                // **A value back from `transfer` fails the batch**, as it
                // fails `distribute` and `claim`, whose plain `transfer`
                // cannot convert it either. SEP-41's `transfer` returns
                // nothing, and a value cannot tell the vault whether money
                // moved: a token may land the transfer and return `true`, or
                // refuse and return `false`. Recorded as paid, the second
                // loses the holder's entitlement; recorded as refused, the
                // first pays them again on every retry. A named error rather
                // than the trap `distribute` and `claim` hit, so an operator
                // can tell it apart. SN-20.
                // Returning the error reverts the call, the landed transfer
                // with it.
                Ok(Err(_)) => return Err(Error::TransferReturnedValue),
                // **The holder is skipped, and stays owed.** A Stellar Asset
                // Contract refuses an account with no trustline for the asset
                // (its error 13), one whose authorization the issuer has
                // revoked (11), and one whose trustline cannot take the
                // amount (10). All are ordinary for a regulated payout asset.
                //
                // Safe because nothing is recorded for the holder unless the
                // payment lands — the claimed flag, `paid` and `Claimed` all
                // come after it — and a failed `try_` call has its own state
                // changes rolled back by the host. Transfer-then-record is the
                // opposite of the order `claim` uses, and of `IncomeVault`'s,
                // which records first against re-entrancy; on Soroban either
                // is sound, because the host forbids re-entrancy (TA-1). So
                // the holder can `claim`, or be pushed again, once the cause is
                // cured — `claim` pays through the same transfer and is
                // refused for the same reason until then — and `reclaim`
                // sweeps the share once `claim_deadline` passes. Upstream's
                // best-effort path gets the same per-holder atomicity a
                // different way, by a self-call wrapped in `try`/`catch`.
                //
                // **A vault that cannot pay is not a holder that cannot be
                // paid.** A Stellar Asset Contract checks the sender before the
                // receiver, so a vault that cannot pay fails every transfer in
                // the batch the way a refused holder fails one. The vault asks
                // whether the fault is its own (`vault_cannot_pay`), and if so
                // fails the batch with `VaultCannotPay` rather than naming
                // every holder in it.
                //
                // Not every failure reaches here: the host does not let a
                // `try_` call recover from running out of budget or from
                // touching a ledger entry outside the transaction's footprint.
                // A holder whose refusal is cured between simulation and
                // submission — a trustline added, a limit raised, an
                // authorization restored — makes the SAC write an entry the
                // footprint holds read-only, and the whole batch fails. It
                // succeeds when simulated again; a holder who keeps doing it
                // is left out of the batch and claims.
                Err(refused) => {
                    if vault_cannot_pay(e, &record.settlement_token, &vault, amount) {
                        return Err(Error::VaultCannotPay);
                    }
                    let reason = match refused {
                        Ok(error) => soroban_sdk::InvokeError::from(error),
                        Err(invoke) => invoke,
                    };
                    let reason = match reason {
                        soroban_sdk::InvokeError::Contract(code) => code,
                        soroban_sdk::InvokeError::Abort => 0,
                    };
                    PayoutSkipped { id, holder: holder.clone(), amount, reason }.publish(e);
                    skipped.push_back(holder);
                    continue;
                }
            }
        }
        storage::mark_claimed(e, id, &holder);
        record.paid = paid;
        Claimed { id, holder, amount }.publish(e);
        if !best_effort {
            // After recording, as `claim` does, so the two emit `claimed` in
            // the same place relative to the token's own event. A refusal
            // fails the call with the token's error and the host reverts the
            // batch, every earlier payment in it included.
            settlement.transfer(&vault, &to, &amount);
        }
        holders_paid += 1;
    }
    storage::set_distribution(e, id, &record);

    Distributed { caller, id, holders_paid }.publish(e);
    Ok(skipped)
}

/// Role checks specific to this module.
mod auth {
    use super::*;

    pub fn require_operator(e: &Env, caller: &Address) -> Result<(), Error> {
        crate::auth::require_role(e, caller, roles::DISTRIBUTION_OPERATOR)
    }

    pub fn require_withdraw(e: &Env, caller: &Address) -> Result<(), Error> {
        crate::auth::require_role(e, caller, roles::DISTRIBUTION_WITHDRAW)
    }
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

// The doc makes no claim that `holder` authorised the call. On the
// `distribute` path only the operator authorises, and the holder is a payee,
// not a signer. The doc ships in `contractspecv0`, where an auditor reading the
// contract spec would take such a claim as evidence that push payments carry
// holder consent, and no consent claim holds on both paths.
//
// Where it falls relative to the settlement token's own `transfer` event:
// before it from `claim` and `distribute`, which record first, and after it
// from `distribute_best_effort`, which records only once the payment lands.
/// `["claimed", id]`, data `{ holder, amount }`. Emitted by `claim` and both
/// pushes — `holder` is who was paid, not necessarily who called.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Claimed {
    #[topic]
    pub id: u64,
    pub holder: Address,
    pub amount: i128,
}

// ⚠ **Declared after `Claimed`, never between `Claimed`'s `///` and `Claimed`
// itself.** Adding a `#[contractevent]` immediately before an existing one
// silently steals its doc comment, and `contractspecv0` then describes the new
// event with the old one's text and leaves the old one undocumented.
//
// Emitted rather than left silent because this is the one call that can turn a
// perpetual claim window into a closing one. An indexer showing holders "you
// have until X" needs the moment X came into existence — and `caller` because a
// privileged mutator whose actor is not recoverable from the event stream is not
// auditable.
/// `["claim_deadline_set", id]`, data `{ caller, deadline }`. Emitted by
/// `set_claim_deadline` when a distribution that had no deadline is given one.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClaimDeadlineSet {
    #[topic]
    pub id: u64,
    pub caller: Address,
    pub deadline: u64,
}

/// `["distributed", id]`, data `{ caller, holders_paid }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Distributed {
    #[topic]
    pub id: u64,
    pub caller: Address,
    pub holders_paid: u32,
}

// `Claimed`'s shape plus a cause, so an indexer reads both the same way. Not
// one-to-one with `holders`: a holder skipped as already paid, ineligible or
// with no snapshot balance gets neither event, and one listed twice and refused
// gets this one twice. `amount` is what the holder is still owed, so the
// operator can follow up without recomputing it. `reason` is upstream's
// `DividendDistributionSkipped` revert data, as far as Soroban has one: the
// token's contract error code — on a Stellar Asset Contract 13 for no
// trustline, 11 for revoked, 10 for a trustline that cannot take the amount —
// or 0 when the call failed some other way. The runbook's remedy depends on
// which.
//
// A failure the vault can trace to itself fails the call with `VaultCannotPay`
// instead — but on a token other than a Stellar Asset Contract only a shortfall
// is traceable, so there a vault refused for any other reason still emits this,
// once per holder. See `vault_cannot_pay`. Declared after `Distributed`, not
// between an existing event and its doc comment — see the note above
// `ClaimDeadlineSet`.
/// `["payout_skipped", id]`, data `{ holder, amount, reason }`. Emitted by
/// `distribute_best_effort` when the transfer to `holder` fails for a reason
/// the vault cannot trace to itself. `reason` is the token's error code, or 0.
/// `holder` stays owed.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PayoutSkipped {
    #[topic]
    pub id: u64,
    pub holder: Address,
    pub amount: i128,
    pub reason: u32,
}

/// `["reclaimed", id]`, data `{ caller, to, amount }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Reclaimed {
    #[topic]
    pub id: u64,
    pub caller: Address,
    pub to: Address,
    pub amount: i128,
}

#[cfg(test)]
mod test {
    use super::*;

    // These call `payout` directly rather than through a deployed vault. The
    // overflow it guards against needs an 18-decimal settlement asset paired
    // with an 18-decimal CMTAT, and the end-to-end fixtures use small figures —
    // nothing there exercises `amount` above 1000, which is six orders of
    // magnitude below where this starts to matter.

    /// One whole security token out of a thousand, both sides at 18 decimals.
    /// `amount * balance` is `1e39` here — the product `i128` cannot hold, and
    /// the arithmetic that would make every claim revert after the money is
    /// already deposited.
    #[test]
    fn payout_survives_an_18_by_18_decimal_pairing() {
        let e = Env::default();
        let amount = 1_000_i128 * 10_i128.pow(18); // 1,000 settlement tokens
        let balance = 10_i128.pow(18); // one CMTAT token
        let snapshot_supply = 1_000_i128 * 10_i128.pow(18); // 1,000 in issue

        assert_eq!(payout(&e, amount, balance, snapshot_supply), Ok(10_i128.pow(18)));
    }

    /// The extreme the type allows: `i128::MAX` on both inputs. Nothing can
    /// overflow a 256-bit product, so the only question is whether narrowing
    /// back succeeds — and it does, because the quotient is bounded by `amount`.
    #[test]
    fn payout_holds_at_the_limits_of_i128() {
        let e = Env::default();
        assert_eq!(payout(&e, i128::MAX, i128::MAX, i128::MAX), Ok(i128::MAX));
    }

    /// The property the residue depends on: division floors, so the sum of
    /// payouts is at most `amount` and `reclaim` sweeps the difference.
    #[test]
    fn payout_floors_and_leaves_the_residue() {
        let e = Env::default();
        // 301 across holders of 3 and 1 out of 4: 225 + 75 = 300, one stranded.
        assert_eq!(payout(&e, 301, 3, 4), Ok(225));
        assert_eq!(payout(&e, 301, 1, 4), Ok(75));
    }

    /// `U256` is unsigned: a negative would wrap to an enormous positive rather
    /// than failing, so the guard has to precede the conversion.
    #[test]
    fn payout_rejects_negative_inputs_rather_than_wrapping() {
        let e = Env::default();
        assert_eq!(payout(&e, -1, 10, 10), Err(Error::InvalidAmount));
        assert_eq!(payout(&e, 10, -1, 10), Err(Error::InvalidAmount));
        assert_eq!(payout(&e, 10, 10, 0), Err(Error::NoSnapshotSupply));
        assert_eq!(payout(&e, 10, 10, -5), Err(Error::NoSnapshotSupply));
    }
}

#[cfg(test)]
mod add_paid_test {
    use super::*;

    // `add_paid` is a backstop: V-1's binding check closes the only route that
    // reaches it, so no end-to-end test can exercise it. It is tested here
    // directly.

    #[test]
    fn accumulates_up_to_the_total() {
        assert_eq!(add_paid(0, 40, 100), Ok(40));
        assert_eq!(add_paid(40, 60, 100), Ok(100), "landing exactly on the total is fine");
    }

    #[test]
    fn refuses_the_step_that_would_exceed_the_total() {
        assert_eq!(add_paid(100, 1, 100), Err(Error::DistributionExhausted));
        assert_eq!(add_paid(0, 101, 100), Err(Error::DistributionExhausted));
    }

    // Distinct from exhaustion: `i128` cannot hold the sum at all. Kept
    // separate because the two say different things to an operator — one means
    // the vault refused to overpay, the other means the figures are nonsense.
    #[test]
    fn overflow_is_not_reported_as_exhaustion() {
        assert_eq!(add_paid(i128::MAX, 1, i128::MAX), Err(Error::AmountOverflow));
    }
}
