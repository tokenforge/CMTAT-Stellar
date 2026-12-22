//! Allowances — storage model and accounting. Item 42.
//!
//! `approve`, `allowance`, `transfer_from` and `burn_from` go through these
//! helpers. The storage model is settled here because it is a storage
//! decision, and it is the one place this contract deliberately departs from
//! how every other Soroban token does it.
//!
//! # Two axes SEP-41 fuses, and this contract separates
//!
//! | Axis | Question | Ours |
//! | --- | --- | --- |
//! | Storage tier | what happens when the *entry's* TTL runs out | **Persistent** — archived, restorable, never destroyed |
//! | Validity | how the contract decides an approval still counts | explicit `expires_at_ledger`, checked in code |
//!
//! Stock SEP-41 — and OpenZeppelin's `Base::set_allowance` — writes allowances
//! to **temporary** storage with TTL = expiry, so approval validity is enforced
//! by the storage layer. That is wrong for this domain. Allowance durations
//! here are bimodal: hours-to-days for per-trade DvP, and *years* for standing
//! authority granted to a venue, custodian or transfer agent at onboarding. The
//! long case dominates, because security tokens trade rarely.
//!
//! And the failure mode lands exactly on the common case: a standing approval,
//! rarely exercised, is the one most likely to be long idle at the moment it is
//! finally needed. Under temporary storage it is *destroyed* and only the
//! holder can recreate it — reaching an institutional holder and getting a
//! signature through their process, which is a failed settlement rather than an
//! inconvenience. Under this model the same scenario costs a restore fee.
//!
//! Keeping the expiry in a **field** is what makes an archived-then-restored
//! allowance come back correctly *invalid*. Do not re-fuse the axes.
//!
//! # The expiry field is mandatory; a finite duration is not
//!
//! SEP-41 makes `live_until_ledger` a required argument, so every approval
//! carries an expiry and a caller must state one consciously. But **no maximum
//! is imposed**: `u32::MAX` means "does not expire", and that is a supported
//! choice, not an oversight. A standing venue or custodian approval is meant to
//! last the life of the relationship.
//!
//! The safety property that a forced-renewal policy would have bought is
//! bought differently here: nothing is ever irrecoverably lost, because the
//! entry is persistent and therefore archived rather than destroyed. The worst
//! case is a restore, not a re-approval that only the holder can perform.
//!
//! Persistent storage with **no** expiry field, TTL-bumped on every read, would
//! be the worst combination: allowances both immortal and restorable.

use soroban_sdk::{contracttype, Address, Env};

use crate::errors::Error;
use crate::storage::{AllowanceKey, DataKey};
use crate::ttl;

/// An approval: how much, and until when.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Allowance {
    pub amount: i128,
    /// Ledger sequence at which this approval stops counting. Checked in code
    /// on every read — never inferred from whether the entry still exists.
    pub expires_at_ledger: u32,
}

fn key(owner: &Address, spender: &Address) -> DataKey {
    DataKey::Allowance(AllowanceKey { owner: owner.clone(), spender: spender.clone() })
}

/// The approval at `k` if it has not expired. Reads without extending, so an
/// expired entry is judged before anything is spent on it.
fn live(e: &Env, k: &DataKey) -> Option<Allowance> {
    let a: Allowance = e.storage().persistent().get(k)?;
    (a.expires_at_ledger >= e.ledger().sequence()).then_some(a)
}

/// The live allowance, or zero.
///
/// Writes nothing but a live entry's TTL. An expired entry reads as zero and is
/// left alone: it costs nothing while idle (rent is prepaid when a TTL is
/// extended), archives when its TTL runs out, and is overwritten by the next
/// `approve`, which restores it first if it has archived. A read that deleted
/// it would keep the deletion only inside a submitted transaction, never in a
/// wallet's simulated read, and would make the entry read-write in every
/// footprint that reads it after expiry.
pub fn allowance(e: &Env, owner: &Address, spender: &Address) -> i128 {
    let k = key(owner, spender);
    match live(e, &k) {
        Some(a) => {
            ttl::extend(e, &k);
            a.amount
        }
        None => 0,
    }
}

/// Set an approval.
///
/// `live_until_ledger` is validated **unless the amount is zero**. SEP-41:
/// "Cannot be less than the current ledger number unless the amount is being
/// set to 0." A zero-amount approve is a revocation — it can only reduce what a
/// spender may move — and both authorities exempt it from every restriction.
/// The reference is explicit about why: blocking it "would leave a holder
/// unable to sever ties with a compromised or sanctioned spender for the whole
/// duration of the restriction".
///
/// Emits nothing: the caller emits, because `approve` and the internal spend
/// path have different event shapes.
pub fn set_allowance(
    e: &Env,
    owner: &Address,
    spender: &Address,
    amount: i128,
    live_until_ledger: u32,
) -> Result<(), Error> {
    if amount < 0 {
        return Err(Error::NegativeAmount);
    }

    let k = key(owner, spender);

    if amount == 0 {
        // Revocation. Accepted with any expiry, including one already past.
        ttl::remove(e, &k);
        return Ok(());
    }

    if live_until_ledger < e.ledger().sequence() {
        return Err(Error::InvalidLiveUntilLedger);
    }

    // **No maximum duration is enforced, deliberately.** `live_until_ledger`
    // may be set arbitrarily far ahead, and `u32::MAX` is the idiom for "does
    // not expire" — roughly 680 years at the 5-second close target.
    //
    // This is the point of separating the two axes, taken to its conclusion. A
    // standing authority granted to a venue, custodian or transfer agent at
    // onboarding is meant to last the life of the relationship; forcing its
    // renewal on a schedule set by *storage mechanics* would make the contract's
    // safety hygiene the holder's settlement risk. Note what the alternative
    // would have been: bounding by `e.ledger().max_live_until_ledger()` — the
    // network's ~180-day entry ceiling — caps *validity* at the *entry
    // lifetime*, which is exactly the fusion this design exists to avoid.
    //
    // The cost is real and is accepted rather than hidden: an allowance idle
    // past its TTL is **archived**, and the next `transfer_from` against it
    // fails until someone restores the entry. It is never destroyed — that is
    // what the persistent tier buys, and why temporary storage would have been
    // the wrong answer even though every other Soroban token uses it here. The
    // restore path is client tooling, not contract code (archived entries never
    // reach contract logic), so the holder client that snapshot reads already
    // need carries allowances too.

    ttl::set(e, &k, &Allowance { amount, expires_at_ledger: live_until_ledger });
    Ok(())
}

/// Consume `amount` of the spender's allowance.
///
/// **Must not change the expiry.** SEP-41 requires `transfer_from` and
/// `burn_from` to reduce an allowance "without changing when it expires"; the
/// entry's TTL is bumped on use (that is the storage tier, a different axis),
/// but `expires_at_ledger` is carried through untouched.
pub fn spend_allowance(
    e: &Env,
    owner: &Address,
    spender: &Address,
    amount: i128,
) -> Result<(), Error> {
    if amount < 0 {
        return Err(Error::NegativeAmount);
    }
    if amount == 0 {
        return Ok(());
    }

    let k = key(owner, spender);
    // Not extended here: the branches below either remove the entry or rewrite
    // it, and `ttl::set` extends.
    let current = live(e, &k).ok_or(Error::InsufficientAllowance)?;

    if current.amount < amount {
        return Err(Error::InsufficientAllowance);
    }

    let remaining = current.amount - amount;
    if remaining == 0 {
        ttl::remove(e, &k);
    } else {
        ttl::set(e, &k, &Allowance { amount: remaining, ..current });
    }
    Ok(())
}

#[cfg(test)]
mod test {
    use soroban_sdk::{
        testutils::{storage::Persistent as _, Address as _, Ledger as _},
        Address, Env, String,
    };

    use super::{allowance, key, spend_allowance, Allowance};
    use crate::config::{TokenAttributes, TokenConfig};
    use crate::errors::Error;
    use crate::CmtatToken;

    /// A token, a holder and a spender, with the ledger past sequence 0 so an
    /// expiry can lie in the past.
    fn setup() -> (Env, Address, Address, Address) {
        let env = Env::default();
        env.ledger().set_sequence_number(100);
        let attributes = TokenAttributes {
            name: String::from_str(&env, "Test"),
            symbol: String::from_str(&env, "TST"),
            decimals: 0,
            token_id: String::from_str(&env, ""),
        };
        let token = env.register(
            CmtatToken,
            (
                Address::generate(&env),
                None::<Address>,
                attributes,
                TokenConfig::reference_default(),
            ),
        );
        let (owner, spender) = (Address::generate(&env), Address::generate(&env));
        (env, token, owner, spender)
    }

    /// Writes the entry without extending it, so it starts at the network's
    /// minimum TTL, far below `ALLOWANCE_THRESHOLD`: any extension on read
    /// would show.
    fn write(e: &Env, owner: &Address, spender: &Address, expires_at_ledger: u32) {
        let a = Allowance { amount: 50, expires_at_ledger };
        e.storage().persistent().set(&key(owner, spender), &a);
    }

    fn ttl(e: &Env, owner: &Address, spender: &Address) -> u32 {
        e.storage().persistent().get_ttl(&key(owner, spender))
    }

    #[test]
    fn reading_an_expired_allowance_neither_extends_nor_removes_it() {
        let (env, token, owner, spender) = setup();
        env.as_contract(&token, || {
            write(&env, &owner, &spender, 99);
            let before = ttl(&env, &owner, &spender);
            assert_eq!(allowance(&env, &owner, &spender), 0);
            assert!(env.storage().persistent().has(&key(&owner, &spender)));
            assert_eq!(ttl(&env, &owner, &spender), before);
        });
    }

    // The control for the test above: the same read of a live allowance does
    // extend, so an unchanged TTL there is the expiry check at work.
    #[test]
    fn reading_a_live_allowance_extends_it() {
        let (env, token, owner, spender) = setup();
        env.as_contract(&token, || {
            write(&env, &owner, &spender, 100);
            let before = ttl(&env, &owner, &spender);
            assert_eq!(allowance(&env, &owner, &spender), 50);
            assert!(ttl(&env, &owner, &spender) > before);
        });
    }

    #[test]
    fn spending_an_expired_allowance_is_refused_and_touches_nothing() {
        let (env, token, owner, spender) = setup();
        env.as_contract(&token, || {
            write(&env, &owner, &spender, 99);
            let before = ttl(&env, &owner, &spender);
            assert_eq!(
                spend_allowance(&env, &owner, &spender, 1),
                Err(Error::InsufficientAllowance)
            );
            assert!(env.storage().persistent().has(&key(&owner, &spender)));
            assert_eq!(ttl(&env, &owner, &spender), before);
        });
    }
}
