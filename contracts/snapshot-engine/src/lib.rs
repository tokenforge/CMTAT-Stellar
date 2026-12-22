//! On-chain snapshot engine — spec items 15-20, for one CMTAT token.
//!
//! > "A snapshot determines the number of tokens recorded on various ledger
//! > addresses at a specific point in time … This function allows a particular
//! > action to be executed at a time determined in advance, guaranteeing that
//! > each token benefits once (but only once) from the corporate action."
//!
//! # Why this is not inside `cmtat-token`
//!
//! Inside the token the module would take a large share of the 131,072-byte
//! contract limit, while the cross-contract call costs a fraction of the
//! 400,000,000 instruction ceiling — `engine_cost_per_transfer` in
//! `src/test.rs` measures the current figures. A recording transfer is
//! roughly twice a bare one.
//!
//! The design is an index-keyed registry with per-account cursors and
//! span-covering entries, and a forward-only lifecycle. `CMTA/SnapshotEngine`
//! is a separate repository too, so the placement is a match with the
//! reference rather than a divergence.
//!
//! # One token, bound at construction, irrevocable
//!
//! Unlike `rule-engine`, which serves many tokens and must be told which
//! one is calling, this engine serves exactly one. CMTA's does the same —
//! `SnapshotEngineBase` takes its ERC-20 in the constructor and gates on
//! `msg.sender != address(erc20)`.
//!
//! The reason is not economy, it is that **every key in this contract is
//! denominated in one token's balances**. A rebindable engine would silently
//! reinterpret an entire history of entitlement evidence as belonging to a
//! different instrument. That is the same argument `distribution-vault` makes
//! about its own `snapshot_engine`, and it applies here with more force, because
//! the vault holds money that can be recovered and this holds evidence that
//! cannot be recreated — snapshots are forward-only, so a record date that has
//! passed can never be scheduled again.
//!
//! # The one call that runs engine → token
//!
//! Resolution falls through to a holder's **current** balance when the queried
//! time is later than every recorded entry, and this contract
//! does not hold balances. So [`live_balance`] calls back into the token.
//!
//! **That is legal only because of where the call starts.** A reader entering
//! at this engine leaves the token off the call stack. The same read reached
//! *through* the token would be re-entrancy and the host rejects it — verified,
//! `Error(Context, InvalidAction)`. It is why the token has no forwarding
//! snapshot reads and must never grow one: such a function would compile and
//! would fail the first time anybody called it.

#![no_std]

mod auth;
mod errors;
mod storage;

#[cfg(test)]
mod test;

pub use errors::Error;
pub use storage::{SnapshotCursor, SnapshotEntry};

use soroban_sdk::{contract, contractevent, contractimpl, Address, Env, Vec};

use cmtat_types::{roles, LiveBalanceClient};

use storage::{extend_instance, get_instance, set_instance, DataKey, InstanceKey};

// The ownership events are `cmtat_types::ownership`'s, shared by the four
// contracts that hand over ownership.
pub use cmtat_types::ownership::{
    OwnershipTransferProposed, OwnershipTransferred, RoleProviderSet,
};

/// Default pending-queue cap: roughly 25 years of quarterly record dates
/// queued at once.
pub const DEFAULT_MAX_PENDING_SNAPSHOTS: u32 = 100;

// Where 190 comes from, since a round number picked by feel would be worse
// than none. `tx_max_write_ledger_entries` is **200** (from
// `stellar network settings`). The worst case is
// `schedule_snapshot_not_optimized` inserting at the front of the pending
// region: it shifts every pending slot right by one, then writes the new slot
// and the count — roughly `pending + 2` write entries. So `pending <= 198` is
// the true bound, and a cap of exactly 200 would still permit a queue whose
// generic insert cannot execute.
//
// 190 leaves margin for the other entries a transaction carries and for the
// setting being *network configuration rather than a protocol constant* — it
// can be lowered. If it is raised instead, this is merely conservative.
//
// Reads are not the binding constraint: a transfer's tail-walk reads one slot
// per pending snapshot against `tx_max_footprint_entries` = 400.
/// Maximum `max_pending_snapshots` this engine will accept.
///
/// Arithmetic, not taste — see the block above (divergence D-39).
pub const MAX_PENDING_SNAPSHOTS_CEILING: u32 = 190;

#[contract]
pub struct SnapshotEngineContract;

#[contractimpl]
impl SnapshotEngineContract {
    // A constructor rather than a separate `initialize()`: there is then no
    // window in which the engine exists, is reachable, and has no owner. Same
    // shape as every other contract here.
    /// Deploy-time construction.
    ///
    /// # Arguments
    ///
    /// * `owner` — the built-in authority. Required.
    /// * `role_provider` — optional; the `p55-adapter` in a normal deployment.
    /// * `token` — the CMTAT token this engine records for. **Irrevocable.**
    pub fn __constructor(
        e: Env,
        owner: Address,
        role_provider: Option<Address>,
        token: Address,
    ) -> Result<(), Error> {
        if storage::is_initialised(&e) {
            return Err(Error::AlreadyInitialised);
        }
        set_instance(&e, &InstanceKey::Owner, &owner);
        set_instance(&e, &InstanceKey::RoleProvider, &role_provider);
        set_instance(&e, &InstanceKey::BoundToken, &token);
        extend_instance(&e);

        Constructed { owner, role_provider, token }.publish(&e);
        Ok(())
    }

    /// The token this engine records for. Fixed at construction.
    pub fn bound_token(e: Env) -> Result<Address, Error> {
        extend_instance(&e);
        bound(&e)
    }

    // ⚠ **The token does not call this**: attachment is one-way (divergence
    // D-53), so nothing token-side needs to ask whether a detach is safe.
    //
    // It exists because it is the cheapest thing an operator can call to confirm a
    // fresh engine really is fresh — which is the check the deployment
    // checklist in the runbook's §3 asks for — and because `snapshot-engine`
    // has no other way to answer "has this recorded anything yet".
    /// How many snapshots are scheduled, created or pending.
    pub fn snapshot_count(e: Env) -> u32 {
        extend_instance(&e);
        count(&e)
    }

    // A setter with no reader is the gap `token_config` closes on the token.
    // Same gap, same answer — an integrator cannot predict whether
    // `schedule_snapshot` will be accepted without it.
    /// The maximum number of **pending** (not yet created) snapshots.
    pub fn max_pending_snapshots(e: Env) -> u32 {
        extend_instance(&e);
        max_pending(&e)
    }

    /// The built-in owner.
    pub fn owner(e: Env) -> Result<Address, Error> {
        extend_instance(&e);
        auth::owner(&e)
    }

    /// The address offered ownership, while the offer is open. An expired
    /// offer reads as none.
    pub fn pending_owner(e: Env) -> Option<Address> {
        extend_instance(&e);
        auth::pending_owner(&e)
    }

    /// The configured role provider, if any.
    pub fn role_provider(e: Env) -> Option<Address> {
        extend_instance(&e);
        auth::role_provider(&e)
    }

    /// Does `account` hold `role_id`?
    pub fn has_role(e: Env, account: Address, role_id: u64) -> bool {
        extend_instance(&e);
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
        extend_instance(&e);
        auth::propose_owner(&e, &caller, &new_owner, live_until_ledger)
    }

    /// Accept a proposed ownership transfer. Step two of two.
    pub fn accept_ownership(e: Env, caller: Address) -> Result<(), Error> {
        extend_instance(&e);
        auth::accept_ownership(&e, &caller)
    }

    /// Attach, replace or remove the role provider. Owner-gated.
    pub fn set_role_provider(
        e: Env,
        caller: Address,
        provider: Option<Address>,
    ) -> Result<(), Error> {
        extend_instance(&e);
        auth::set_role_provider(&e, &caller, provider)
    }

    // The reference's `ISnapshotEngine.operateOnTransfer(from, to, balanceFrom,
    // balanceTo, totalSupply)`, which is already the shape the write path
    // wants: one call per operation carrying both pre-balances and the
    // pre-supply, so the pending registry is walked once rather than once per
    // account.
    //
    // `Option<Address>` where the reference passes `address(0)`: Soroban has no
    // zero `Address` for the mint/burn sentinel.
    //
    // **Authenticated against the stored token, not a parameter.** Single-token
    // (see this module's header), so the engine already knows the only valid
    // caller and a passed address would be a parameter with one legal value.
    /// Record pre-change state for a balance-changing operation.
    ///
    /// Callable only by the bound token. `None` for `from` means creation,
    /// `None` for `to` means destruction; balances are as they stood
    /// **before** the change.
    pub fn operate_on_transfer(
        e: Env,
        from: Option<Address>,
        to: Option<Address>,
        balance_from: i128,
        balance_to: i128,
        total_supply: i128,
    ) -> Result<(), Error> {
        extend_instance(&e);
        require_bound_token(&e)?;

        // Computed once per operation, not once per account — a transfer
        // touches two and must walk the pending suffix a single time.
        let t_eligible = eligible_snapshot_time(&e);
        if t_eligible.is_none() {
            return Ok(());
        }

        if let Some(from) = from {
            record_account_pre_state(&e, &from, balance_from, t_eligible);
        } else {
            record_supply_pre_state(&e, total_supply, t_eligible);
        }
        if let Some(to) = to {
            record_account_pre_state(&e, &to, balance_to, t_eligible);
        } else {
            record_supply_pre_state(&e, total_supply, t_eligible);
        }
        Ok(())
    }

    // The reference's `_scheduleSnapshot`: append-only, `O(1)`.
    /// Schedule a snapshot at `time`. Item 15. `SNAPSHOOTER_ROLE` in the
    /// reference.
    ///
    /// `time` must be after the latest **pending** (not yet created)
    /// snapshot, if any. Rejects with [`Error::SnapshotTimeInPast`] if `time`
    /// is not in the future, [`Error::SnapshotAlreadyExists`] if it equals the
    /// latest pending snapshot, [`Error::SnapshotTimeNotOrdered`] if it
    /// precedes it, and [`Error::TooManyPendingSnapshots`] past the
    /// configured cap.
    pub fn schedule_snapshot(e: Env, caller: Address, time: u64) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::SNAPSHOOTER)?;

        let now = e.ledger().timestamp();
        if time <= now {
            return Err(Error::SnapshotTimeInPast);
        }

        let n = count(&e);
        if n > 0 {
            let last = slot_time(&e, n - 1);
            if time == last {
                return Err(Error::SnapshotAlreadyExists);
            }
            if time < last {
                return Err(Error::SnapshotTimeNotOrdered);
            }
        }
        check_pending_cap(&e, now, n)?;

        set_slot_time(&e, n, time);
        set_count(&e, n + 1);

        crate::SnapshotScheduled { caller, old_time: None, new_time: time }.publish(&e);
        Ok(())
    }

    // The reference's `_scheduleSnapshotNotOptimized`: locate, then shift the
    // pending suffix right by one. `O(N)` worst case. This half carries the
    // reference's name exactly; only its counterpart could not — see
    // `unschedule_snapshot_unoptimized`.
    // Not itself a spec requirement (see `cmtat-token/tests/conformance/snapshot.rs`).
    /// Schedule a snapshot at `time`, anywhere in the pending queue rather
    /// than only after the latest one. Item 15's generic variant.
    ///
    /// Same rejections as [`Self::schedule_snapshot`], with
    /// [`Error::SnapshotTimeNotOrdered`] unreachable here: any `time` after
    /// `now` always has a place in the queue that keeps it ordered.
    pub fn schedule_snapshot_not_optimized(
        e: Env,
        caller: Address,
        time: u64,
    ) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::SNAPSHOOTER)?;

        let now = e.ledger().timestamp();
        if time <= now {
            return Err(Error::SnapshotTimeInPast);
        }

        let n = count(&e);
        let (found, idx) = locate(&e, time, n);
        if found {
            return Err(Error::SnapshotAlreadyExists);
        }
        check_pending_cap(&e, now, n)?;

        let mut i = n;
        while i > idx {
            let t = slot_time(&e, i - 1);
            set_slot_time(&e, i, t);
            i -= 1;
        }
        set_slot_time(&e, idx, time);
        set_count(&e, n + 1);

        crate::SnapshotScheduled { caller, old_time: None, new_time: time }.publish(&e);
        Ok(())
    }

    // The reference's `_rescheduleSnapshot`: rewrite one slot in place, `N`
    // unchanged — never a shift, because the slot's *position* does not move,
    // only its time.
    /// Change the time of a scheduled snapshot. Item 16.
    ///
    /// `old_time` must currently be scheduled and still in the future.
    /// `new_time` must stay strictly between the previous and next scheduled
    /// snapshots (if either exists), so the queue's order is preserved.
    /// Rejects with [`Error::SnapshotNotUnschedulable`] if `old_time` has
    /// already passed, [`Error::SnapshotTimeInPast`] if `new_time` has,
    /// [`Error::NoSnapshotScheduled`] if the registry is empty,
    /// [`Error::SnapshotNotFound`] if `old_time` is not currently scheduled,
    /// and [`Error::SnapshotTimeNotOrdered`] / [`Error::SnapshotAlreadyExists`]
    /// if `new_time` would reorder the queue.
    pub fn reschedule_snapshot(
        e: Env,
        caller: Address,
        old_time: u64,
        new_time: u64,
    ) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::SNAPSHOOTER)?;

        let now = e.ledger().timestamp();
        if old_time <= now {
            return Err(Error::SnapshotNotUnschedulable);
        }
        if new_time <= now {
            return Err(Error::SnapshotTimeInPast);
        }

        let n = count(&e);
        if n == 0 {
            return Err(Error::NoSnapshotScheduled);
        }
        let (found, idx) = locate(&e, old_time, n);
        if !found {
            return Err(Error::SnapshotNotFound);
        }

        if idx + 1 < n {
            let next = slot_time(&e, idx + 1);
            if new_time > next {
                return Err(Error::SnapshotTimeNotOrdered);
            }
            if new_time == next {
                return Err(Error::SnapshotAlreadyExists);
            }
        }
        if idx > 0 {
            let prev = slot_time(&e, idx - 1);
            if new_time <= prev {
                return Err(Error::SnapshotTimeNotOrdered);
            }
        }

        set_slot_time(&e, idx, new_time);

        crate::SnapshotScheduled { caller, old_time: Some(old_time), new_time }.publish(&e);
        Ok(())
    }

    // The reference's `_unscheduleLastSnapshot`: pop the tail, `O(1)`.
    /// Cancel the **last** scheduled snapshot. Item 17.
    ///
    /// `time` must equal the latest scheduled snapshot's time and still be in
    /// the future. Rejects with [`Error::SnapshotNotUnschedulable`] if it has
    /// already passed, [`Error::NoSnapshotScheduled`] if the registry is
    /// empty, [`Error::SnapshotNotFound`] if it is not the last scheduled
    /// snapshot.
    pub fn unschedule_last_snapshot(e: Env, caller: Address, time: u64) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::SNAPSHOOTER)?;

        let now = e.ledger().timestamp();
        if time <= now {
            return Err(Error::SnapshotNotUnschedulable);
        }

        let n = count(&e);
        if n == 0 {
            return Err(Error::NoSnapshotScheduled);
        }
        if slot_time(&e, n - 1) != time {
            return Err(Error::SnapshotNotFound);
        }

        remove_slot(&e, n - 1);
        set_count(&e, n - 1);

        crate::SnapshotUnscheduled { caller, time }.publish(&e);
        Ok(())
    }

    // The reference's `_unscheduleSnapshotNotOptimized`: locate, then shift
    // the remainder of the pending suffix left by one. `O(N)` worst case.
    //
    // **One word, on one function, forced by a hard platform limit.**
    //
    // `unschedule_snapshot_not_optimized` — the reference's name transliterated
    // — is **33 bytes**, one over Soroban's ceiling on an exported contract
    // function name (`error: contract function name is too long: 33, max is
    // 32`).
    //
    // `unoptimized` is the shortest contraction that keeps the reference's
    // word rather than substituting a different one, at 31 bytes. Its
    // counterpart `schedule_snapshot_not_optimized` fits at 31 and therefore
    // carries the reference's name **exactly** — "unschedule" is two letters
    // longer than "schedule", and that is the whole of the difference. The
    // name avoids `opt`, which reads as `optional`, and Snapshot is an
    // optional module.
    //
    // Divergence: naming only, behaviour identical; see
    // `reference-divergence.md`.
    //
    // Unlike `unschedule_last_snapshot`, this has **no explicit empty-registry
    // check** — the reference's `_unscheduleSnapshotNotOptimized` goes
    // straight to the search, where `_unscheduleLastSnapshot` guards
    // `length == 0` first. The asymmetry is the reference's own and is kept:
    // an empty registry here surfaces `SnapshotNotFound` (from the search),
    // never `NoSnapshotScheduled`.
    // Not itself a spec requirement (see `cmtat-token/tests/conformance/snapshot.rs`).
    /// Cancel a scheduled snapshot at any position in the pending queue,
    /// rather than only the last one. Item 17's generic variant.
    ///
    /// Rejects with [`Error::SnapshotNotUnschedulable`] if `time` has already
    /// passed, [`Error::SnapshotNotFound`] otherwise — including when the
    /// registry is empty (contrast [`Self::unschedule_last_snapshot`], which
    /// raises [`Error::NoSnapshotScheduled`] for that case).
    pub fn unschedule_snapshot_unoptimized(
        e: Env,
        caller: Address,
        time: u64,
    ) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::SNAPSHOOTER)?;

        let now = e.ledger().timestamp();
        if time <= now {
            return Err(Error::SnapshotNotUnschedulable);
        }

        let n = count(&e);
        let (found, idx) = locate(&e, time, n);
        if !found {
            return Err(Error::SnapshotNotFound);
        }

        for i in idx..n - 1 {
            let t = slot_time(&e, i + 1);
            set_slot_time(&e, i, t);
        }
        remove_slot(&e, n - 1);
        set_count(&e, n - 1);

        crate::SnapshotUnscheduled { caller, time }.publish(&e);
        Ok(())
    }

    // "Anyone may know" — same access-scope reading as `paused`, `is_frozen`,
    // `has_role`. Item 18.
    /// Scheduled snapshots not yet created — those with `time` still in the
    /// future. Item 18.
    ///
    /// A public view: no `require_auth`, no caller argument.
    pub fn get_next_snapshots(e: Env) -> Vec<u64> {
        storage::extend_instance(&e);
        let n = count(&e);
        let now = e.ledger().timestamp();
        let start = first_pending_index(&e, now, n);
        let mut out = Vec::new(&e);
        for i in start..n {
            out.push_back(slot_time(&e, i));
        }
        out
    }

    // Platform addition, no spec item: the full registry, created and
    // pending alike, as the reference's `getAllSnapshots` returns.
    //
    // ⚠ Bounded by the network's read limit, not by anything here: it reads
    // one persistent entry per snapshot, and the registry only grows, since
    // only pending snapshots can be unscheduled. Measured with the engine as
    // Wasm, it fits 398 snapshots, reading two more entries besides, and is
    // refused at 399 (`tests/wasm_fit.rs`, against the 400-entry footprint
    // limit). `get_snapshots` pages the same answer.
    /// Every snapshot in the registry, created and pending alike. Reads one
    /// entry per snapshot: a long registry is read with `get_snapshots`.
    ///
    /// A public view: no `require_auth`, no caller argument.
    pub fn get_all_snapshots(e: Env) -> Vec<u64> {
        storage::extend_instance(&e);
        let n = count(&e);
        snapshots_in(&e, 0, n)
    }

    // Platform addition, no spec item: `get_all_snapshots`, paged, so the
    // whole registry stays readable on-chain however long it grows.
    // Neither CMTA's Solidity SnapshotEngine nor IncomeVault has a
    // ranged view; on the EVM a view is bounded by the node's gas cap for
    // `eth_call`, not by a count of entries. Out-of-range requests return
    // what exists and never fail, so a client can page with `snapshot_count`
    // without reading it first. Created snapshots form a prefix that never
    // moves; a pending one can be unscheduled or rescheduled between two
    // pages, so a client paging into the pending region re-reads it.
    /// Slots `start` to `start + len - 1` of the registry, in time order,
    /// created and pending alike: as much of that range as exists, never an
    /// error. `snapshot_count` is the end.
    ///
    /// A public view: no `require_auth`, no caller argument.
    pub fn get_snapshots(e: Env, start: u32, len: u32) -> Vec<u64> {
        storage::extend_instance(&e);
        let n = count(&e);
        snapshots_in(&e, start, start.saturating_add(len).min(n))
    }

    // Platform addition supporting the entry points above and the balance
    // walk.
    /// Is a snapshot scheduled at exactly `time`, created or pending?
    ///
    /// A public view: no `require_auth`, no caller argument.
    pub fn snapshot_exists(e: Env, time: u64) -> bool {
        storage::extend_instance(&e);
        let n = count(&e);
        locate(&e, time, n).0
    }

    // ------------------------------------------------------------------
    // Read path — items 19-20
    // ------------------------------------------------------------------
    //
    // The reference's `_valueAt` (`SnapshotBase.sol`), restated: a snapshot
    // answers "what did this address hold at `time`?" by finding the first
    // recorded entry that covers `time` and returning it; if none does,
    // `time` is later than every recorded change, so the current value is
    // the answer. `locate_entry` is the binary search, `resolve_account` /
    // `resolve_supply` are the fall-through.
    //
    // All five are ungated — item 20: "anyone may know".

    // **"every", not "any", and the word is load-bearing.** This `///` ships in
    // `contractspecv0` and is what an integrator reads. Read as "later than
    // *some* recorded change" it describes the precise fall-through error to
    // avoid — resolving a time before the account's latest entry to the
    // *current* balance, which pays a holder who sat through the record date
    // and then exited.
    // The reference's `_snapshotBalanceOf`.
    /// `holder`'s balance at `time`, or the current balance if `time` is
    /// later than **every** recorded change. Item 20. A public view. Silently
    /// resolves an unscheduled `time` to current — use
    /// [`Self::snapshot_balance_of_exact`] to reject that.
    pub fn snapshot_balance_of(e: Env, time: u64, holder: Address) -> i128 {
        storage::extend_instance(&e);
        resolve_account(&e, time, &holder, || live_balance(&e, &holder))
    }

    // The reference's `_snapshotTotalSupply`.
    /// Total supply at `time`, or the current supply if `time` is later than
    /// **every** recorded change. Item 19. A public view; see
    /// [`Self::snapshot_total_supply_exact`] for the rejecting form.
    pub fn snapshot_total_supply(e: Env, time: u64) -> i128 {
        storage::extend_instance(&e);
        resolve_supply(&e, time, || live_total_supply(&e))
    }

    // The reference's `_snapshotBalanceOfExact` (`_requireSnapshotExists` +
    // `_snapshotBalanceOf`).
    /// [`Self::snapshot_balance_of`], but rejecting a `time` that was never a
    /// scheduled snapshot rather than silently resolving to the current
    /// balance.
    pub fn snapshot_balance_of_exact(e: Env, time: u64, holder: Address) -> Result<i128, Error> {
        storage::extend_instance(&e);
        require_snapshot_exists(&e, time)?;
        Ok(resolve_account(&e, time, &holder, || live_balance(&e, &holder)))
    }

    // The reference's `_snapshotTotalSupplyExact`.
    /// [`Self::snapshot_total_supply`], but rejecting a `time` that was
    /// never a scheduled snapshot.
    pub fn snapshot_total_supply_exact(e: Env, time: u64) -> Result<i128, Error> {
        storage::extend_instance(&e);
        require_snapshot_exists(&e, time)?;
        Ok(resolve_supply(&e, time, || live_total_supply(&e)))
    }

    // The reference's `_snapshotInfo`: the two most-asked-together figures in
    // one call.
    //
    // Its two `snapshotInfoBatch` overloads (`SnapshotStateInternal.sol:11-24`)
    // are **not carried** — Soroban has no overloading, so both would need
    // invented names, and a client can loop. Recorded as
    // divergence D-41; noted here because the omission is otherwise
    // invisible from the code.
    /// `(balance, total_supply)` of `holder` at `time`, per
    /// [`Self::snapshot_balance_of`] / [`Self::snapshot_total_supply`].
    pub fn snapshot_info(e: Env, time: u64, holder: Address) -> (i128, i128) {
        storage::extend_instance(&e);
        let bal = resolve_account(&e, time, &holder, || live_balance(&e, &holder));
        let supply = resolve_supply(&e, time, || live_total_supply(&e));
        (bal, supply)
    }

    // The sibling of `rule-engine`'s `set_max_rules` (D-33), and deliberately
    // identical in shape: same `ADMIN` gate, same two guards, same event. Both
    // bound a collection whose size costs one ledger entry per element, and
    // without a setter a mis-set cap would be permanent, the constructor being
    // its only other writer.
    //
    // `ADMIN` rather than `SNAPSHOOTER`: the admin holds every role
    // but a snapshooter does not hold `ADMIN`, so a snapshooter cannot raise
    // their own ceiling.
    /// Change the maximum number of **pending** snapshots. Requires `ADMIN`.
    ///
    /// Rejects zero, and any value below the number currently pending.
    pub fn set_max_pending_snapshots(e: Env, caller: Address, max: u32) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::ADMIN)?;

        if max == 0 {
            return Err(Error::MaxPendingSnapshotsZeroNotAllowed);
        }
        if max > MAX_PENDING_SNAPSHOTS_CEILING {
            return Err(Error::MaxPendingSnapshotsAboveCeiling);
        }
        let n = count(&e);
        let pending = n - first_pending_index(&e, e.ledger().timestamp(), n);
        if max < pending {
            return Err(Error::MaxPendingSnapshotsBelowCurrentCount);
        }

        set_instance(&e, &InstanceKey::MaxPendingSnapshots, &max);

        crate::MaxPendingSnapshotsSet { caller, max }.publish(&e);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Read path helpers — items 19-20
// ---------------------------------------------------------------------------

fn require_snapshot_exists(e: &Env, time: u64) -> Result<(), Error> {
    let n = count(e);
    if locate(e, time, n).0 {
        Ok(())
    } else {
        Err(Error::SnapshotNotFound)
    }
}

// `current` is a closure, not an `i128`, and that is load-bearing rather than
// stylistic. Rust evaluates arguments first, so passing the value would make
// **every** historical read pay a cross-contract call into the token —
// including the common case where an entry is found and the fall-through is
// discarded. `snapshot_info` would pay two.
/// `holder`'s recorded balance at `time`, falling through to `current` only
/// when `time` is later than every recorded entry. **Not** a general "absent
/// means unchanged" rule — an unrecorded time *before* the account's latest
/// entry resolves forward to the entry that covers it, never to `current`;
/// `locate_entry`'s binary search is what makes that automatic.
fn resolve_account(e: &Env, time: u64, account: &Address, current: impl Fn() -> i128) -> i128 {
    let cursor = account_cursor(e, account);
    locate_entry(cursor.k_next, time, |k| account_entry(e, account, k)).unwrap_or_else(current)
}

/// [`resolve_account`], for total supply.
fn resolve_supply(e: &Env, time: u64, current: impl Fn() -> i128) -> i128 {
    let cursor = supply_cursor(e);
    locate_entry(cursor.k_next, time, |k| supply_entry(e, k)).unwrap_or_else(current)
}

// ---------------------------------------------------------------------------
// Write path — items 19-20
// ---------------------------------------------------------------------------

// The reference's `_updateAccountSnapshot` (`SnapshotBase._updateSnapshot`),
// restated for a cursor instead of an appended array: one entry per
// snapshot-boundary crossed, not one per operation, so an account that never
// moves during a covered span is never written for it.
/// Record `account`'s balance as it stood before a change about to be
/// applied, if a snapshot boundary was crossed since it was last recorded.
///
/// Called for every account whose balance
/// moves, including a recipient whose pre-balance is zero — recording that
/// zero is required, not skippable.
///
/// `t_eligible` is [`eligible_snapshot_time`]'s result, computed once by the
/// caller and shared across every account and supply call in the same
/// operation.
pub fn record_account_pre_state(
    e: &Env,
    account: &Address,
    pre_balance: i128,
    t_eligible: Option<u64>,
) {
    let Some(t) = t_eligible else { return };
    let cursor = account_cursor(e, account);
    if t > cursor.last_covers_up_to {
        set_account_entry(
            e,
            account,
            cursor.k_next,
            &SnapshotEntry { covers_up_to_time: t, value: pre_balance },
        );
        set_account_cursor(
            e,
            account,
            &SnapshotCursor { k_next: cursor.k_next + 1, last_covers_up_to: t },
        );
    }
}

// The reference's `_updateTotalSupplySnapshot`.
/// Record total supply as it stood before a change about to be applied, if a
/// snapshot boundary was crossed since it was last recorded.
///
/// Called on mint and burn — the only
/// operations that move supply. Total supply cannot be derived from
/// balances (there is no holder registry) and is the denominator of item
/// 30's pro-rata, so it gets the identical treatment [`record_account_pre_state`]
/// gives an account.
pub fn record_supply_pre_state(e: &Env, pre_supply: i128, t_eligible: Option<u64>) {
    let Some(t) = t_eligible else { return };
    let cursor = supply_cursor(e);
    if t > cursor.last_covers_up_to {
        set_supply_entry(
            e,
            cursor.k_next,
            &SnapshotEntry { covers_up_to_time: t, value: pre_supply },
        );
        set_supply_cursor(e, &SnapshotCursor { k_next: cursor.k_next + 1, last_covers_up_to: t });
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------
//
// Conformance for items 15-20 lives in `cmtat-token/tests/conformance/snapshot.rs`;
// the reference port in `cmtat-token/tests/reference/snapshot_*.rs`. What belongs here:
// both authorisation paths and the wrong-role rejection for each mutator, the
// cap, and that neither insert-anywhere mutator can ever touch a slot whose
// time has already passed. For the write path (items 19-20): the
// zero pre-balance write, forward resolution for a dormant account, supply
// recorded on both mint and burn, the `…_exact` rejection, and that a
// transfer shares one `eligible_snapshot_time` between both accounts rather
// than computing it twice — checked directly against storage, not just
// through the read path, since two independently-computed values could
// coincidentally agree on the test data without the property actually
// holding.

// ---------------------------------------------------------------------------
// Registry primitives
// ---------------------------------------------------------------------------

/// The pending-queue cap. Defaults to 100 — roughly 25 years of quarterly
/// record dates queued at once.
fn max_pending(e: &Env) -> u32 {
    get_instance(e, &InstanceKey::MaxPendingSnapshots).unwrap_or(DEFAULT_MAX_PENDING_SNAPSHOTS)
}

/// N — the number of scheduled slots, `0` if the registry is empty.
fn count(e: &Env) -> u32 {
    get_instance(e, &InstanceKey::SnapshotCount).unwrap_or(0)
}

fn set_count(e: &Env, n: u32) {
    set_instance(e, &InstanceKey::SnapshotCount, &n);
}

/// Slot `i`'s scheduled time. Panics if `i` is out of range — every caller
/// here holds `i < count(e)` by construction.
fn slot_time(e: &Env, i: u32) -> u64 {
    storage::get(e, &DataKey::SnapshotTime(i)).expect("snapshot registry slot missing")
}

/// Slots `start..end` in order; empty when `start >= end`.
fn snapshots_in(e: &Env, start: u32, end: u32) -> Vec<u64> {
    let mut out = Vec::new(e);
    for i in start..end {
        out.push_back(slot_time(e, i));
    }
    out
}

fn set_slot_time(e: &Env, i: u32, time: u64) {
    storage::set(e, &DataKey::SnapshotTime(i), &time);
}

fn remove_slot(e: &Env, i: u32) {
    e.storage().persistent().remove(&DataKey::SnapshotTime(i));
}

/// Binary search the sorted registry for `time`. Returns `(true, i)` if slot
/// `i` holds exactly `time`; otherwise `(false, i)`, where `i` is the index
/// that keeps the registry sorted if `time` were inserted there.
///
/// The reference's `_findScheduledSnapshotIndex`, expressed as one lower-bound
/// search rather than a call into `Arrays.findUpperBound` plus an exact-match
/// check — Soroban storage has no library to call, so this inlines the same
/// logic directly against `slot_time`.
fn locate(e: &Env, time: u64, n: u32) -> (bool, u32) {
    let mut lo: u32 = 0;
    let mut hi: u32 = n;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if slot_time(e, mid) < time {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    (lo < n && slot_time(e, lo) == time, lo)
}

/// The index of the first slot whose time is still in the future —
/// equivalently, how many of the first `n` slots have already been created.
/// The registry is sorted, so this is the partition point between "time <=
/// now" and "time > now". Mirrors the reference's
/// `_findScheduledMostRecentPastSnapshot`, but as a stateless binary search
/// rather than a cursor-advanced linear scan: this contract keeps no
/// `_currentSnapshotIndex`, so every call re-derives the split.
fn first_pending_index(e: &Env, now: u64, n: u32) -> u32 {
    let mut lo: u32 = 0;
    let mut hi: u32 = n;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if slot_time(e, mid) > now {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    lo
}

/// Reject if scheduling one more snapshot would leave more than
/// `max_pending_snapshots` slots with `time > now`. Called by both schedule
/// paths after their own ordering checks and before writing.
fn check_pending_cap(e: &Env, now: u64, n: u32) -> Result<(), Error> {
    let pending = n - first_pending_index(e, now, n);
    if pending + 1 > max_pending(e) {
        return Err(Error::TooManyPendingSnapshots);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// The pre-state seam's own storage — items 19-20
// ---------------------------------------------------------------------------
//
// Two parallel structures, one for total supply (a singleton, instance
// storage) and one per account (persistent storage, per `storage.rs`'s
// table): a cursor giving the next free entry slot and the coverage of the
// most recent one, and the entries themselves, indexed contiguously from 0.

const EMPTY_CURSOR: SnapshotCursor = SnapshotCursor { k_next: 0, last_covers_up_to: 0 };

fn account_cursor(e: &Env, account: &Address) -> SnapshotCursor {
    storage::get(e, &DataKey::AccountCursor(account.clone())).unwrap_or(EMPTY_CURSOR)
}

fn set_account_cursor(e: &Env, account: &Address, cursor: &SnapshotCursor) {
    storage::set(e, &DataKey::AccountCursor(account.clone()), cursor);
}

fn account_entry(e: &Env, account: &Address, k: u32) -> SnapshotEntry {
    storage::get(e, &DataKey::AccountEntry(account.clone(), k))
        .expect("snapshot account entry missing")
}

fn set_account_entry(e: &Env, account: &Address, k: u32, entry: &SnapshotEntry) {
    storage::set(e, &DataKey::AccountEntry(account.clone(), k), entry);
}

fn supply_cursor(e: &Env) -> SnapshotCursor {
    get_instance(e, &InstanceKey::SupplyCursor).unwrap_or(EMPTY_CURSOR)
}

fn set_supply_cursor(e: &Env, cursor: &SnapshotCursor) {
    set_instance(e, &InstanceKey::SupplyCursor, cursor);
}

fn supply_entry(e: &Env, k: u32) -> SnapshotEntry {
    storage::get(e, &DataKey::SupplyEntry(k)).expect("snapshot supply entry missing")
}

fn set_supply_entry(e: &Env, k: u32, entry: &SnapshotEntry) {
    storage::set(e, &DataKey::SupplyEntry(k), entry);
}

/// The most recent snapshot slot whose time has already passed — `T_eligible`
/// — or `None` if the registry is empty or every scheduled slot is still
/// pending.
///
/// Walks back from the last slot while its time is still in the future,
/// stopping at the first slot already created: one read per *pending*
/// snapshot, bounded by `max_pending_snapshots`.
///
/// **This is never the latest scheduled slot when one is pending.** They
/// coincide only when nothing is pending.
///
/// Call once per balance-changing operation, from [`operate_on_transfer`],
/// and pass the result to both [`record_account_pre_state`] and
/// [`record_supply_pre_state`] — a transfer touches two accounts and must
/// walk this once, not twice.
pub(crate) fn eligible_snapshot_time(e: &Env) -> Option<u64> {
    let n = count(e);
    if n == 0 {
        return None;
    }
    let now = e.ledger().timestamp();
    let mut i = n - 1;
    loop {
        let t = slot_time(e, i);
        if t <= now {
            return Some(t);
        }
        if i == 0 {
            return None;
        }
        i -= 1;
    }
}

/// Binary search entries `0..k_next` for the first whose `covers_up_to_time
/// >= time`, returning its value. `None` if `time` is later than every
/// recorded entry — correct as "unchanged since" **only** in that case; see
/// the read-path entry points for how the `None` case is resolved.
fn locate_entry<F: Fn(u32) -> SnapshotEntry>(k_next: u32, time: u64, get: F) -> Option<i128> {
    let mut lo: u32 = 0;
    let mut hi: u32 = k_next;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if get(mid).covers_up_to_time < time {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    if lo < k_next {
        Some(get(lo).value)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// The bound token
// ---------------------------------------------------------------------------

fn bound(e: &Env) -> Result<Address, Error> {
    get_instance(e, &InstanceKey::BoundToken).ok_or(Error::NotInitialised)
}

// The reference's `onlyBoundToken`. Soroban has no `msg.sender`, so the token
// proves it is the caller with `require_auth` on its own address — the same
// mechanism `rule-engine` uses, minus the parameter, because there is
// only one address this can ever be.
fn require_bound_token(e: &Env) -> Result<(), Error> {
    bound(e)?.require_auth();
    Ok(())
}

// ---------------------------------------------------------------------------
// The live-balance callback — engine → token
// ---------------------------------------------------------------------------

// ⚠ Legal only from a reader that entered at this contract. See the module
// header: reached through the token this is re-entrancy and the host refuses
// it.
fn live_balance(e: &Env, holder: &Address) -> i128 {
    let token = bound(e).expect("engine not initialised");
    LiveBalanceClient::new(e, &token).balance(holder)
}

fn live_total_supply(e: &Env) -> i128 {
    let token = bound(e).expect("engine not initialised");
    LiveBalanceClient::new(e, &token).total_supply()
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

/// `["constructed"]`, data `{ owner, role_provider, token }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Constructed {
    pub owner: Address,
    pub role_provider: Option<Address>,
    pub token: Address,
}

// Carries the caller and an `Option` rather than a `0` sentinel (divergence
// D-40).
/// `["snapshot_scheduled", caller]`, data `{ old_time, new_time }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SnapshotScheduled {
    #[topic]
    pub caller: Address,
    pub old_time: Option<u64>,
    pub new_time: u64,
}

/// `["snapshot_unscheduled", caller]`, data `{ time }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SnapshotUnscheduled {
    #[topic]
    pub caller: Address,
    pub time: u64,
}

/// `["max_pending_snapshots_set", caller]`, data `{ max }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MaxPendingSnapshotsSet {
    #[topic]
    pub caller: Address,
    pub max: u32,
}
