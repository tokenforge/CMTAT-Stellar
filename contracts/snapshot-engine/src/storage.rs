//! Storage keys and entry lifetimes.
//!
//! **This is the snapshot data model.** The registry is index-keyed, the
//! cursors are contiguous, one entry covers a span.
//!
//! **Keys are named, not numbered** — a `#[contracttype]` enum serialises as
//! its variant name, so renaming one silently orphans every entry already
//! written under the old name. Treat a variant name as part of the deployed
//! data format. The refresh tooling and any ledger-level analysis read these
//! key *names* too.
//!
//! # Two tiers, and why the split is not cosmetic
//!
//! Instance storage holds what every call reads — the owner, the role
//! provider, the bound token, `snapshot_count`, the supply cursor and the
//! pending cap. Persistent storage holds the registry and the entitlement
//! evidence.
//!
//! The reason to care: the instance half rides `extend_instance` on any call at all, while the
//! persistent half needs the refresh tool to walk it. **Never move a snapshot
//! entry or cursor into instance storage** to save a read — it would make the
//! evidence unrecoverable as a unit if the instance archived, and it would
//! grow an entry that has a 64 KiB ceiling.
//!
//! **Nothing here is temporary storage, ever.** Temporary entries are deleted
//! permanently and are unrecoverable; persistent entries are archived and can
//! be restored. That distinction is what makes the whole refresh obligation
//! survivable, and it is the one property of this file that must never be
//! traded for cost.

use soroban_sdk::{contracttype, Address, Env};

/// Ledgers per day at the 5-second close target, matching every other
/// contract here.
pub const DAY_IN_LEDGERS: u32 = 17_280;

/// Instance TTL: extend to 120 days when below 90.
///
/// If this archives, every entry point fails — including the write hook, which
/// means **the bound token cannot transfer** until someone restores it. That
/// is the price of keeping this engine outside the token, and the runbook
/// carries it. The engine's instance is warmed by the write hook itself, so a
/// token in use keeps its engine alive without anyone thinking about it; the
/// exposure is a token that goes quiet for 120 days.
pub const INSTANCE_EXTEND: u32 = 120 * DAY_IN_LEDGERS;
pub const INSTANCE_THRESHOLD: u32 = 90 * DAY_IN_LEDGERS;

/// Snapshot TTL: extend to 120 days when below 90.
///
/// Entitlement evidence. The same generous window the token gives balances, so
/// a registry that goes quiet for months after its last scheduled snapshot is
/// not archived out from under `get_all_snapshots` or the write path's walk.
pub const SNAPSHOT_EXTEND: u32 = 120 * DAY_IN_LEDGERS;
pub const SNAPSHOT_THRESHOLD: u32 = 90 * DAY_IN_LEDGERS;

/// Instance-storage keys.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstanceKey {
    // The built-in authority. Present from construction; its presence is
    // also what `is_initialised` tests.
    Owner,
    // Proposed owner, awaiting acceptance. Two-step, as everywhere here.
    PendingOwner,
    // The optional role provider.
    RoleProvider,
    // The token this engine records for. Set at construction, **irrevocable**
    // — see `lib.rs`.
    BoundToken,
    // N: the number of scheduled slots, contiguous `0..N-1` in
    // [`DataKey::SnapshotTime`].
    SnapshotCount,
    // [`SnapshotCursor`] for total supply. Items 19-20.
    SupplyCursor,
    // The pending-queue cap. Here, not in the token's `TokenConfig`: it bounds
    // *this* contract's queue, so an issuer setting it on the token would be
    // configuring nothing.
    MaxPendingSnapshots,
}

/// Persistent-storage keys.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DataKey {
    // Sorted ascending and contiguous with [`InstanceKey::SnapshotCount`].
    SnapshotTime(u32),
    // [`SnapshotCursor`] for an account. Items 19-20.
    AccountCursor(Address),
    // `k` contiguous per account, `0..k_next` in `AccountCursor`.
    AccountEntry(Address, u32),
    // `k` contiguous, `0..k_next` in `InstanceKey::SupplyCursor`.
    SupplyEntry(u32),
}

// A shared shape for both `SupplyCursor`/`AccountCursor` and their entries —
// the two structures are structurally identical (`account_cursor` /
// `supply_cursor`), so one pair of types serves both rather than duplicating
// per-domain copies.
/// A snapshot-entry cursor.
#[contracttype]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SnapshotCursor {
    pub k_next: u32,
    pub last_covers_up_to: u64,
}

/// One snapshot entry.
#[contracttype]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SnapshotEntry {
    pub covers_up_to_time: u64,
    pub value: i128,
}

// ---------------------------------------------------------------------------
// Instance helpers
// ---------------------------------------------------------------------------

pub fn get_instance<V: soroban_sdk::TryFromVal<Env, soroban_sdk::Val>>(
    e: &Env,
    key: &InstanceKey,
) -> Option<V> {
    e.storage().instance().get(key)
}

pub fn set_instance<V: soroban_sdk::IntoVal<Env, soroban_sdk::Val>>(
    e: &Env,
    key: &InstanceKey,
    value: &V,
) {
    e.storage().instance().set(key, value);
}

pub fn is_initialised(e: &Env) -> bool {
    e.storage().instance().has(&InstanceKey::Owner)
}

// ---------------------------------------------------------------------------
// Entry lifetimes
// ---------------------------------------------------------------------------

/// Extend the instance TTL. Called at the top of every entry point.
pub fn extend_instance(e: &Env) {
    // The instance only, never the code: keeping the code alive is the
    // operator's (`cmtat-cli refresh`), so no ordinary caller pays its
    // rent. `storage().instance().extend_ttl` would extend both.
    e.deployer().extend_ttl_for_contract_instance(
        e.current_contract_address(),
        INSTANCE_THRESHOLD,
        INSTANCE_EXTEND,
    );
}

/// Extend a persistent entry.
///
/// One tier here, unlike the token's three — every persistent key in this
/// contract is entitlement evidence and gets the same treatment. The match is
/// still exhaustive so that adding a [`DataKey`] variant has to choose a
/// lifetime deliberately rather than inheriting one.
pub fn extend(e: &Env, key: &DataKey) {
    let (threshold, extend_to) = match key {
        DataKey::SnapshotTime(_)
        | DataKey::AccountCursor(_)
        | DataKey::AccountEntry(_, _)
        | DataKey::SupplyEntry(_) => (SNAPSHOT_THRESHOLD, SNAPSHOT_EXTEND),
    };
    e.storage().persistent().extend_ttl(key, threshold, extend_to);
}

/// Read a persistent entry, extending its TTL if it exists.
pub fn get<V: soroban_sdk::TryFromVal<Env, soroban_sdk::Val>>(e: &Env, key: &DataKey) -> Option<V> {
    let value = e.storage().persistent().get(key);
    if value.is_some() {
        extend(e, key);
    }
    value
}

/// Write a persistent entry and extend its TTL.
pub fn set<V: soroban_sdk::IntoVal<Env, soroban_sdk::Val>>(e: &Env, key: &DataKey, value: &V) {
    e.storage().persistent().set(key, value);
    extend(e, key);
}

// Deliberately no `remove` for entries or cursors. The token's `ttl::remove`
// is used only where absence and zero mean the same thing: a revoked or spent
// allowance, a role grant, and an address unfrozen or a partial freeze
// released to zero.
// Here they do not: the holder client reads an entry the account cursor says
// was written, but finds absent, as archived and restores it, so a removed
// entry would read as one to restore. `remove_slot` in `lib.rs` removes a
// *pending registry slot* and is a different thing — nothing has been recorded
// against it.
