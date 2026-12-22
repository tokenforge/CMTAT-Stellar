//! Storage keys and entry lifetimes.
//!
//! Two tiers, same reasoning as `rule-engine/src/storage.rs`: instance storage
//! for the small, always-read configuration (owner, role provider, the two
//! mint/burn flags), persistent storage for the whitelist itself — a
//! per-address entry, so whitelisting a thousand investors does not bloat the
//! one instance entry every gate call already reads.
//!
//! **Keys are named, not numbered** — a `#[contracttype]` enum serialises as
//! its variant name, so renaming one silently orphans every entry already
//! written under the old name. Treat a variant name as part of the deployed
//! data format.

use soroban_sdk::{contracttype, Address, Env};

/// Ledgers per day at the 5-second close target, matching `cmtat-token` and
/// `rule-engine`.
const DAY_IN_LEDGERS: u32 = 17_280;

/// Instance TTL: extend to 120 days when below 90. Holds the owner, the role
/// provider and the mint/burn flags — if it archives, the gate views a wallet
/// pre-flights off-chain answer nothing until someone restores it.
const INSTANCE_EXTEND: u32 = 120 * DAY_IN_LEDGERS;
const INSTANCE_THRESHOLD: u32 = 90 * DAY_IN_LEDGERS;

/// Whitelist-entry TTL: extend to 120 days when below 90, same tier as a
/// token's own balance entries.
const ENTRY_EXTEND: u32 = 120 * DAY_IN_LEDGERS;
const ENTRY_THRESHOLD: u32 = 90 * DAY_IN_LEDGERS;

/// Instance storage: configuration and singletons.
#[contracttype]
pub enum InstanceKey {
    // Mirrors `cmtat-token`'s owner-or-provider model and `rule-engine`'s own
    // copy of the same pattern.
    /// [`Address`] — the built-in owner.
    Owner,
    /// `Option<Address>` — the role provider. Absent means the owner is the
    /// sole authority.
    RoleProvider,
    // Mint is normally permitted for a whitelist rule — matches the
    // reference's `allowMintBurn` constructor argument.
    /// `bool` — whether the mint gate (`can_create`) may succeed at all,
    /// independent of whitelist membership. Defaults to `true`.
    AllowMint,
    /// `bool` — the burn-side counterpart of [`InstanceKey::AllowMint`].
    /// Defaults to `true`.
    AllowBurn,
    // Mirrors the reference's `RuleMintAllowanceBase::bindToken`: sharing one
    // rule's state across several engines/tokens is exactly what binding a
    // single executor prevents.
    /// [`Address`] — the single rule engine authorised to invoke this rule's
    /// notify hooks (`transferred`/`created`/`destroyed`). Single-target
    /// binding, not a set.
    Executor,
}

/// Persistent storage: per-address entries.
#[contracttype]
pub enum DataKey {
    // A never-listed address and an explicitly-removed one look the same to
    // [`is_whitelisted`] and cost nothing to store.
    /// `bool` — is this address whitelisted? Presence and `true` are
    /// equivalent; a removed entry is deleted rather than set to `false`.
    Whitelisted(Address),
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

/// Is `account` whitelisted? Extends the entry's TTL when it exists,
/// mirroring `rule-engine/src/storage.rs`'s `is_bound`.
pub fn is_whitelisted(e: &Env, account: &Address) -> bool {
    let key = DataKey::Whitelisted(account.clone());
    let listed: bool = e.storage().persistent().get(&key).unwrap_or(false);
    if listed {
        e.storage().persistent().extend_ttl(&key, ENTRY_THRESHOLD, ENTRY_EXTEND);
    }
    listed
}

/// Add or remove `account`. Removal deletes the entry outright rather than
/// writing `false` — nothing needs to distinguish "never listed" from
/// "removed", and a deleted entry costs nothing to keep alive.
pub fn set_whitelisted(e: &Env, account: &Address, listed: bool) {
    let key = DataKey::Whitelisted(account.clone());
    if listed {
        e.storage().persistent().set(&key, &true);
        e.storage().persistent().extend_ttl(&key, ENTRY_THRESHOLD, ENTRY_EXTEND);
    } else {
        e.storage().persistent().remove(&key);
    }
}

/// Whether the mint gate may succeed at all. `true` until `set_allow_mint` is
/// called, matching the reference's `allowMintBurn` default of permitting
/// both.
pub fn allow_mint(e: &Env) -> bool {
    get_instance(e, &InstanceKey::AllowMint).unwrap_or(true)
}

pub fn set_allow_mint(e: &Env, allow: bool) {
    set_instance(e, &InstanceKey::AllowMint, &allow);
}

/// The burn-side counterpart of [`allow_mint`].
pub fn allow_burn(e: &Env) -> bool {
    get_instance(e, &InstanceKey::AllowBurn).unwrap_or(true)
}

pub fn set_allow_burn(e: &Env, allow: bool) {
    set_instance(e, &InstanceKey::AllowBurn, &allow);
}

/// The bound executor, if any. `None` before the first `bind_executor` call,
/// or after `unbind_executor`.
pub fn executor(e: &Env) -> Option<Address> {
    get_instance(e, &InstanceKey::Executor)
}

pub fn set_executor(e: &Env, executor: &Address) {
    set_instance(e, &InstanceKey::Executor, executor);
}

/// Remove the bound executor outright, so a later `executor()` again reads
/// `None` rather than some deliberately-invalid sentinel address.
pub fn clear_executor(e: &Env) {
    e.storage().instance().remove(&InstanceKey::Executor);
}
