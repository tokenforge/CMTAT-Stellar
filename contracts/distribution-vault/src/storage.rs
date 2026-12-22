//! Storage keys and entry lifetimes.
//!
//! Two tiers, same reasoning as `rule-engine/src/storage.rs`: instance storage
//! for the small, always-read configuration (owner, role provider, the snapshot
//! engine, the id counters), persistent storage for the per-distribution
//! and per-holder records — a per-entry cost, so a thousand claims does not
//! bloat the one instance entry every call already reads.
//!
//! **Keys are named, not numbered** — a `#[contracttype]` enum serialises as
//! its variant name, so renaming one silently orphans every entry already
//! written under the old name. Treat a variant name as part of the deployed
//! data format.

use soroban_sdk::{contracttype, Address, Env, Vec};

/// Ledgers per day at the 5-second close target, matching `cmtat-token` and
/// `rule-engine`.
const DAY_IN_LEDGERS: u32 = 17_280;

/// Instance TTL: extend to 120 days when below 90. Holds the owner, the role
/// provider, the snapshot engine and the id counters — if it archives, every call
/// fails until someone restores it.
const INSTANCE_EXTEND: u32 = 120 * DAY_IN_LEDGERS;
const INSTANCE_THRESHOLD: u32 = 90 * DAY_IN_LEDGERS;

/// Distribution-record TTL: extend to 120 days when below 90, same tier as a
/// token's own balance entries — a distribution can stay open for claims long
/// after it was created.
const DISTRIBUTION_EXTEND: u32 = 120 * DAY_IN_LEDGERS;
const DISTRIBUTION_THRESHOLD: u32 = 90 * DAY_IN_LEDGERS;

/// Instance storage: configuration and singletons.
#[contracttype]
pub enum InstanceKey {
    // Mirrors `cmtat-token`'s built-in owner and role provider, and
    // `rule-engine`'s own copy of the same pattern.
    /// [`Address`] — the built-in owner.
    Owner,
    /// [`Address`] — a proposed owner awaiting acceptance (two-step transfer).
    PendingOwner,
    /// `Option<Address>` — the role provider. Absent means the owner is the
    /// sole authority.
    RoleProvider,
    /// [`Address`] — the snapshot engine this vault reads. Set once at
    /// construction; irrevocable (`lib.rs`'s `snapshot_engine`).
    SnapshotEngine,
    /// `u64` — the next id `create_distribution` will allocate.
    NextDistributionId,
    /// `u64` — the next id `schedule_distributions` will allocate.
    NextScheduleId,
    // No spec item — an emergency stop on outflows only (`pause.rs`).
    /// `bool` — are the vault's outflows halted? Absent means not paused.
    Paused,
}

/// Persistent storage: per-distribution and per-holder entries.
#[contracttype]
pub enum DataKey {
    /// [`crate::Distribution`] — one distribution record, keyed by the id
    /// `create_distribution` returned.
    Distribution(u64),
    /// `bool` — has `Address` already claimed against distribution `u64`?
    /// Only ever written `true`; absence means "not claimed".
    Claimed(u64, Address),
    /// `Vec<u64>` — the distribution ids making up schedule `u64`, in the
    /// order `schedule_distributions` created them. Keyed by the id
    /// `schedule_distributions` returned.
    Schedule(u64),
    // One entry per excluded account, as CMTA's IncomeVault keeps one freeze
    // per address on the vault: no list, so nothing is scanned and nothing caps how many
    // accounts can be excluded. Every payout path reads the flag live,
    // when it pays. An archived entry is archived, not absent: a call that
    // touches it must restore it first, and then reads it as excluded. The
    // restore and the extension last only if that call succeeds, so the
    // excluded holder's own refused claim keeps neither: an exclusion nothing
    // else reads archives 120 days after it was set or last read, and still
    // blocks the payout (runbook §4).
    /// `bool` — is `Address` excluded from distributions (item 28)? Only ever
    /// written `true`; absence means eligible.
    Ineligible(Address),
}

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

pub fn has_instance(e: &Env, key: &InstanceKey) -> bool {
    e.storage().instance().has(key)
}

/// True once the constructor has run.
pub fn is_initialised(e: &Env) -> bool {
    has_instance(e, &InstanceKey::Owner)
}

/// Extend the instance TTL. Called at the top of every entry point, gate
/// views included — a view whose backing entry has archived answers nothing
/// until someone restores it.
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

/// The snapshot engine this vault reads. [`Error::NotInitialised`] before
/// construction — mirrors [`crate::auth::owner`]'s treatment of a missing
/// singleton.
pub fn snapshot_engine(e: &Env) -> Result<Address, crate::Error> {
    get_instance(e, &InstanceKey::SnapshotEngine).ok_or(crate::Error::NotInitialised)
}

/// The next distribution id, without consuming it.
pub fn next_distribution_id(e: &Env) -> u64 {
    get_instance(e, &InstanceKey::NextDistributionId).unwrap_or(0)
}

/// Allocate a distribution id: read the counter, advance it by one, return
/// what was read.
pub fn allocate_distribution_id(e: &Env) -> u64 {
    let id = next_distribution_id(e);
    set_instance(e, &InstanceKey::NextDistributionId, &(id + 1));
    id
}

/// Load a distribution record, extending its TTL — mirrors
/// `rule-engine::storage::is_bound`'s "extend on every read that finds
/// something" rule.
pub fn get_distribution(e: &Env, id: u64) -> Option<crate::Distribution> {
    let key = DataKey::Distribution(id);
    let distribution = e.storage().persistent().get(&key);
    if distribution.is_some() {
        e.storage().persistent().extend_ttl(&key, DISTRIBUTION_THRESHOLD, DISTRIBUTION_EXTEND);
    }
    distribution
}

/// Write a distribution record and extend its TTL.
pub fn set_distribution(e: &Env, id: u64, distribution: &crate::Distribution) {
    let key = DataKey::Distribution(id);
    e.storage().persistent().set(&key, distribution);
    e.storage().persistent().extend_ttl(&key, DISTRIBUTION_THRESHOLD, DISTRIBUTION_EXTEND);
}

// ---------------------------------------------------------------------------
// Eligibility (item 28) — one flag per account
// ---------------------------------------------------------------------------

/// Is `account` excluded? Extends the entry when it finds one, same tier as a
/// distribution record.
pub fn is_ineligible(e: &Env, account: &Address) -> bool {
    let key = DataKey::Ineligible(account.clone());
    let flagged: Option<bool> = e.storage().persistent().get(&key);
    if flagged.is_some() {
        e.storage().persistent().extend_ttl(&key, DISTRIBUTION_THRESHOLD, DISTRIBUTION_EXTEND);
    }
    flagged.unwrap_or(false)
}

/// Exclude `account`, or re-admit it. Re-admission removes the entry, since
/// absent and eligible read the same.
pub fn set_ineligible(e: &Env, account: &Address, ineligible: bool) {
    let key = DataKey::Ineligible(account.clone());
    if !ineligible {
        e.storage().persistent().remove(&key);
        return;
    }
    e.storage().persistent().set(&key, &true);
    e.storage().persistent().extend_ttl(&key, DISTRIBUTION_THRESHOLD, DISTRIBUTION_EXTEND);
}

/// Are the vault's outflows halted? Absent means not paused, so a vault that
/// has never been paused costs no entry.
pub fn paused(e: &Env) -> bool {
    get_instance(e, &InstanceKey::Paused).unwrap_or(false)
}

pub fn set_paused(e: &Env, paused: bool) {
    set_instance(e, &InstanceKey::Paused, &paused);
}

// ---------------------------------------------------------------------------
// Claims (item 30) — one flag per (distribution, holder)
// ---------------------------------------------------------------------------

/// Has `holder` already claimed against distribution `id`? Only ever written
/// `true` — see [`DataKey::Claimed`].
pub fn has_claimed(e: &Env, id: u64, holder: &Address) -> bool {
    let key = DataKey::Claimed(id, holder.clone());
    let claimed = e.storage().persistent().has(&key);
    if claimed {
        e.storage().persistent().extend_ttl(&key, DISTRIBUTION_THRESHOLD, DISTRIBUTION_EXTEND);
    }
    claimed
}

pub fn mark_claimed(e: &Env, id: u64, holder: &Address) {
    let key = DataKey::Claimed(id, holder.clone());
    e.storage().persistent().set(&key, &true);
    e.storage().persistent().extend_ttl(&key, DISTRIBUTION_THRESHOLD, DISTRIBUTION_EXTEND);
}

// ---------------------------------------------------------------------------
// Schedules (items 31-32) — a batch of distribution ids, grouped and
// cancelled together
// ---------------------------------------------------------------------------

/// The next schedule id, without consuming it.
pub fn next_schedule_id(e: &Env) -> u64 {
    get_instance(e, &InstanceKey::NextScheduleId).unwrap_or(0)
}

/// Allocate a schedule id: read the counter, advance it by one, return what
/// was read. Mirrors [`allocate_distribution_id`].
pub fn allocate_schedule_id(e: &Env) -> u64 {
    let id = next_schedule_id(e);
    set_instance(e, &InstanceKey::NextScheduleId, &(id + 1));
    id
}

/// The distribution ids making up schedule `id`, extending its TTL. Mirrors
/// [`get_distribution`].
pub fn get_schedule(e: &Env, id: u64) -> Option<Vec<u64>> {
    let key = DataKey::Schedule(id);
    let schedule = e.storage().persistent().get(&key);
    if schedule.is_some() {
        e.storage().persistent().extend_ttl(&key, DISTRIBUTION_THRESHOLD, DISTRIBUTION_EXTEND);
    }
    schedule
}

/// Write a schedule's member ids and extend its TTL.
pub fn set_schedule(e: &Env, id: u64, members: &Vec<u64>) {
    let key = DataKey::Schedule(id);
    e.storage().persistent().set(&key, members);
    e.storage().persistent().extend_ttl(&key, DISTRIBUTION_THRESHOLD, DISTRIBUTION_EXTEND);
}
