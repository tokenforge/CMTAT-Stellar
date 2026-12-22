//! The token's half of the snapshot boundary — attach an engine, and call it.
//!
//! Items 15-20 are a separate deployable. What is left here is the attachment
//! and one call on the write path; the registry, the resolution and every read
//! live in `snapshot-engine`.
//!
//! Mirrors the reference's `SnapshotEngineModule.sol`: `setSnapshotEngine` is
//! `onlySnapshooter`, rejects setting the value it already holds
//! (`CMTAT_SnapshotModule_SameValue`), and the token calls the engine from its
//! `_update` when one is set.
//!
//! # There are no snapshot *reads* here, and there must never be
//!
//! Resolution falls through to a holder's current balance, so the engine calls
//! back into the token to get it. Reached through the token that callback is
//! re-entrancy — `token → engine → token` — and the host rejects it with
//! `Error(Context, InvalidAction)`. Verified, not assumed.
//!
//! A forwarding `snapshot_balance_of` on this contract would therefore compile
//! and would fail the first time anyone used it. Readers go to the engine
//! directly; `cmtat_types::SnapshotReader` is the client and the distribution
//! vault binds the engine's address, not the token's.
//!
//! # Attachment is one-way, because detaching is the one way to lose evidence
//! # silently
//!
//! **Ours, no reference counterpart.** With no engine attached the token
//! records nothing and every transfer still succeeds — so an operator who
//! detaches a working engine gets a healthy-looking token whose entitlement
//! evidence for that window was never written. Not archived, not restorable:
//! never written.
//!
//! That is a *fail-open* hole, and it is the opposite of how the rest of this
//! system behaves. The rule engine fails closed: forget `bind_executor` and
//! every transfer aborts with `ExecutorNotSet` — an outage, but a loud one
//! (divergence D-29, runbook §3).
//!
//! So an engine can be **attached and replaced, never removed**. Replacement
//! stays open because it is the only escape from an engine that has become
//! unreachable, and a replacement path that first had to *call* the outgoing
//! engine would not be an escape at all.
//!
//! ⚠ **The rule is unconditional, because the condition does not hold.** "Refuse
//! to detach an engine that holds any snapshot" is defeated in two calls by
//! the same role: replace the engine holding history with a fresh one whose
//! `snapshot_count()` is `0`, then detach. The guard passes, the token ends
//! detached, and the evidence is stranded — exactly the outcome it exists to
//! prevent. A rule with a same-role bypass is not an invariant.
//! `replace_then_detach_cannot_strand_history` pins it.
//!
//! The cost is that an issuer who attaches an engine cannot go back to having
//! none. That is deliberate and cheap: they can still replace it, and a token
//! that never wants snapshots simply never attaches one. What it buys is that
//! "this token has been recording since T" cannot be quietly falsified.
//!
//! # An engine bound to another token is refused at attach
//!
//! The engine authenticates its writer as the address it stored at *its* own
//! construction. Attach one bound elsewhere and it authenticates against an
//! address that never calls it, so **every transfer, mint and burn reverts** —
//! and recovery is replacement-only, because the wrong engine holds another
//! token's history. One comparison at attach time removes the whole failure
//! mode, and it is the only moment the check is cheap.

use soroban_sdk::{Address, Env};

use cmtat_types::{roles, SnapshotEngineClient};

use crate::errors::Error;
use crate::storage::{get_instance, set_instance, InstanceKey};
use crate::{auth, events};

/// The attached engine, or `None`.
pub fn engine(e: &Env) -> Option<Address> {
    get_instance::<Option<Address>>(e, &InstanceKey::SnapshotEngine).flatten()
}

/// When the current engine was attached, or `None` if none ever has been.
pub fn engine_bound_since(e: &Env) -> Option<u64> {
    get_instance::<u64>(e, &InstanceKey::SnapshotEngineBoundSince)
}

// `Option<Address>` rather than an `address(0)` sentinel, as `rule_engine.rs`
// does for the same reason (divergence D-26's shape).
/// Attach or replace the snapshot engine — never detach. `SNAPSHOOTER`,
/// matching the reference's `onlySnapshooter`.
pub fn set_engine(e: &Env, caller: &Address, new: Option<Address>) -> Result<(), Error> {
    auth::require_role(e, caller, roles::SNAPSHOOTER)?;

    let current = engine(e);
    if current == new {
        return Err(Error::SnapshotEngineUnchanged);
    }

    match &new {
        // One-way. Not "unless it holds history" — that rule is bypassable by
        // replacing first; see this module's header.
        None => {
            if current.is_some() {
                return Err(Error::SnapshotEngineCannotBeDetached);
            }
        }
        // The incoming engine is asked what it is bound to. Deliberately the
        // *incoming* one and never the outgoing one: replacement is the escape
        // hatch for an engine that has become unreachable, and a check that
        // called it would close the hatch at the moment it is needed.
        Some(next) => {
            if SnapshotEngineClient::new(e, next).bound_token() != e.current_contract_address() {
                return Err(Error::SnapshotEngineBoundElsewhere);
            }
        }
    }

    set_instance(e, &InstanceKey::SnapshotEngine, &new);
    // Stamped on every attachment, including a re-attachment of an engine this
    // token used before — which is exactly the case the stamp exists to make
    // visible. See `InstanceKey::SnapshotEngineBoundSince` and SN-14.
    set_instance(e, &InstanceKey::SnapshotEngineBoundSince, &e.ledger().timestamp());
    events::SnapshotEngineSet { caller: caller.clone(), previous: current, engine: new }.publish(e);
    Ok(())
}

// The reference's `_update` calls `operateOnTransfer` only when an engine is
// set; with none, a token pays nothing at all for a module it does not use,
// which is half of why snapshot is an external engine.
//
// **One call per operation, not one per account.** The engine walks its
// pending registry once and decides for both sides — the shape of the engine's
// write path, and of `operateOnTransfer(from, to, balanceFrom, balanceTo,
// totalSupply)` in the reference.
/// Report pre-change state to the attached engine, if there is one.
///
/// Call **before** mutating balances: what the engine records is the
/// pre-change state, and reversing that order silently corrupts every
/// entitlement computed from it.
pub fn record(
    e: &Env,
    from: Option<&Address>,
    to: Option<&Address>,
    pre_from: i128,
    pre_to: i128,
    pre_supply: i128,
) {
    let Some(engine) = engine(e) else { return };
    SnapshotEngineClient::new(e, &engine).operate_on_transfer(
        &from.cloned(),
        &to.cloned(),
        &pre_from,
        &pre_to,
        &pre_supply,
    );
}
