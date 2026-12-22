//! Balances, total supply, and the one primitive that moves them.
//!
//! # Every balance change goes through [`update`]
//!
//! The Snapshot module (items 15-20) needs the **pre-change** balance of every account whose balance moves. If
//! mint, burn, transfer and the forced paths each wrote balances directly, a
//! path that forgot the snapshot would silently escape it.
//!
//! So there is exactly one writer. It captures the pre-state, hands it to
//! [`crate::snapshot_engine`], and only then mutates. The pre-state is not a callback
//! but a value computed early and passed along.
//!
//! [`update`] does **not** emit events and does **not** run guards. Emission
//! differs by operation — `forced_burn` emits `clawback` where `burn` emits
//! `burn` — and guards differ by operation too. Both belong to the caller.
//!
//! # The balance model is the reference's
//!
//! An account has a **total** balance, and separately a frozen *amount*
//! ([`crate::enforcement`]). The active balance is derived by saturating
//! subtraction. Storing active and frozen as two balances that add up would
//! make `frozen > balance` unrepresentable, and that state is reachable and
//! tolerated in the reference (D-2). It would also break snapshots, which
//! record the **total** balance.

use soroban_sdk::{Address, Env};

use cmtat_types::AccountSnapshot;

use crate::errors::Error;
use crate::storage::{get_instance, set_instance, DataKey, InstanceKey};
use crate::{snapshot_engine, ttl};

/// Total balance of `account`, including any frozen portion. Item 2.
pub fn balance(e: &Env, account: &Address) -> i128 {
    ttl::get(e, &DataKey::Balance(account.clone())).unwrap_or(0)
}

/// Tokens in circulation. Item 1.
///
/// Not a SEP-41 function — its trait is ten functions and this is not one of
/// them — but mandatory here, and OpenZeppelin's `FungibleToken` trait includes
/// it too, so there is precedent for the addition.
pub fn total_supply(e: &Env) -> i128 {
    get_instance(e, &InstanceKey::TotalSupply).unwrap_or(0)
}

/// Balance available to move: total minus frozen, **saturating at zero**.
/// Items 39 and 38.
///
/// The saturation is required, not defensive. `frozen > balance` is reachable
/// through `set_frozen_tokens` and the reference tolerates it, saturating in
/// both `_getActiveBalanceOf` and `_checkActiveBalance`:
///
/// Verbatim, from `ERC20EnforcementModuleInternal._getActiveBalanceOf`:
///
/// ```solidity
/// uint256 balance = ERC20Upgradeable.balanceOf(account);
/// uint256 frozenTokens = $._frozenTokens[account];
/// // Frozen amounts can be > balance through setFrozenTokens.
/// if (frozenTokens >= balance) {
///     return 0;
/// }
/// return balance - frozenTokens;
/// ```
///
/// In Rust this matters more than in Solidity: with `overflow-checks = true`
/// the naive subtraction **panics** rather than merely underflowing, so the
/// difference between saturating and not is a trap versus a correct zero
/// (`reference-divergence.md` D-2).
// Item 39's public getter, `CmtatToken::get_active_balance`, calls this
// (`partial_freeze.rs`). It is the only caller, and it is Standard's. The
// transfer guard does *not* go through here: `validate::require_sufficient_
// active_balance` reads the pre-state snapshot's `frozen` field directly, so
// it stays in Light's pipeline textually unchanged and is simply inert there,
// because no Light entry point can set `frozen` above zero.
#[cfg(feature = "standard")]
pub fn active_balance(e: &Env, account: &Address) -> i128 {
    let total = balance(e, account);
    let frozen = crate::enforcement::frozen_tokens(e, account);
    if frozen >= total {
        0
    } else {
        total - frozen
    }
}

/// Capture `account` as it stands **now**, before any mutation.
///
/// Call this before touching balances or freeze state. Two consumers depend on
/// the pre-operation figures: the validators, which decide against the state
/// the caller actually had, and the rule engine, which cannot read the token
/// back (Soroban forbids reentrancy and the token is still on the call stack
/// while a rule runs), so everything a rule needs must be handed to it.
pub fn account_snapshot(e: &Env, account: &Address) -> AccountSnapshot {
    AccountSnapshot {
        address: account.clone(),
        balance: balance(e, account),
        frozen: crate::enforcement::frozen_tokens(e, account),
    }
}

/// Move `amount`: out of `from` if given, into `to` if given.
///
/// | `from` | `to` | Operation |
/// | --- | --- | --- |
/// | `Some` | `Some` | transfer — supply unchanged |
/// | `None` | `Some` | mint — supply increases |
/// | `Some` | `None` | burn — supply decreases |
/// | `None` | `None` | rejected: nothing to do |
///
/// Runs **no guards**: callers validate first. Emits **no events**: callers
/// emit, because the correct event differs by operation.
pub fn update(
    e: &Env,
    from: Option<&Address>,
    to: Option<&Address>,
    amount: i128,
) -> Result<(), Error> {
    if amount < 0 {
        return Err(Error::NegativeAmount);
    }
    if from.is_none() && to.is_none() {
        return Err(Error::NothingToUpdate);
    }

    // A zero-amount call is a no-op for balances but is *not* rejected: SEP-41
    // permits zero-value transfers, and the reference's active-balance check
    // explicitly returns valid for a zero value. Recording a snapshot entry for
    // a balance that did not change would be harmless but pointless — the
    // stored value would equal the current one — so return before touching
    // anything. The reference has no such short-circuit; the difference is
    // invisible to every query for exactly that reason.
    if amount == 0 {
        return Ok(());
    }

    // Read every pre-value before anything is validated or written. These are
    // what the snapshot engine records, and a **zero** pre-balance for a
    // first-time recipient is required, not skippable: without the entry their
    // historical balance resolves forward to their current one and they
    // over-claim.
    let pre_from = from.map_or(0, |a| balance(e, a));
    let pre_to = to.map_or(0, |a| balance(e, a));
    let pre_supply = total_supply(e);

    // **Validate before reporting.** The engine call is a state change in
    // another contract, and it must not be made for an operation that is about
    // to fail. Nothing is written here; the checks run before the mutation
    // below so that ordering holds, source side first.
    let minted_supply = if from.is_some() {
        if pre_from < amount {
            return Err(Error::InsufficientBalance);
        }
        pre_supply
    } else {
        pre_supply.checked_add(amount).ok_or(Error::SupplyOverflow)?
    };
    if to.is_some() {
        pre_to.checked_add(amount).ok_or(Error::BalanceOverflow)?;
    } else {
        // Unreachable while `from`'s balance covered `amount` and the sum of
        // balances equals supply, but checked rather than assumed: an
        // underflow here would trap under `overflow-checks`.
        if pre_supply < amount {
            return Err(Error::InsufficientBalance);
        }
    }

    // Pre-state second, mutation third. Reversing these records the
    // post-change balance against the snapshot boundary and silently corrupts
    // every entitlement computed from it.
    snapshot_engine::record(e, from, to, pre_from, pre_to, pre_supply);

    if let Some(from) = from {
        set_balance(e, from, pre_from - amount);
    } else {
        set_instance(e, &InstanceKey::TotalSupply, &minted_supply);
    }

    if let Some(to) = to {
        // **Re-read rather than reuse `pre_to`.** For a self-transfer `to` and
        // `from` are the same entry and the write above already moved it, so
        // crediting the hoisted pre-balance would restore the original figure
        // *and* keep the credit — creating `amount` tokens out of nothing and
        // breaking the supply invariant.
        //
        // The pre-values above are what the snapshot engine is told, which is
        // correct in both cases: for a self-transfer the engine records the
        // account once and its second call is a no-op.
        //
        // The ported `test_can_transfer_to_self` pins this.
        let current = balance(e, to);
        set_balance(e, to, current.checked_add(amount).ok_or(Error::BalanceOverflow)?);
    } else {
        set_instance(e, &InstanceKey::TotalSupply, &(pre_supply - amount));
    }

    Ok(())
}

// A zero balance is no entry, as in the reference's mapping, where zero and
// never-written are the same slot. [`balance`] reads an
// absent entry as 0, so no reader can tell the two apart, and a former holder
// leaves no entry behind to pay rent on or to restore before receiving again.
// The snapshot engine is unaffected: it is told the pre-change balance by
// value, above, never by reading this entry.
fn set_balance(e: &Env, account: &Address, value: i128) {
    let key = DataKey::Balance(account.clone());
    if value == 0 {
        ttl::remove(e, &key);
    } else {
        ttl::set(e, &key, &value);
    }
}
