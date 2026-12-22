//! Storage keys and entry lifetimes.
//!
//! Two tiers, same reasoning as `cmtat-token/src/storage.rs` and `ttl.rs`:
//! instance storage for the small, always-read state (owner, role provider,
//! the rule list, the cap), persistent storage for the token bindings — a
//! per-token entry, so binding a hundred tokens does not bloat the one
//! instance entry every call already reads.
//!
//! **Keys are named, not numbered** — a `#[contracttype]` enum serialises as
//! its variant name, so renaming one silently orphans every entry already
//! written under the old name. Treat a variant name as part of the deployed
//! data format.

use soroban_sdk::{contracttype, Address, Env, Vec};

/// Ledgers per day at the 5-second close target, matching `cmtat-token`.
const DAY_IN_LEDGERS: u32 = 17_280;

/// Instance TTL: extend to 120 days when below 90. Holds the owner, the role
/// provider, the rule list and the cap — if it archives, every call fails
/// until someone restores it, including the gate views a wallet pre-flights
/// off-chain.
const INSTANCE_EXTEND: u32 = 120 * DAY_IN_LEDGERS;
const INSTANCE_THRESHOLD: u32 = 90 * DAY_IN_LEDGERS;

/// Bound-token TTL: extend to 120 days when below 90, same tier as a token's
/// own balance entries.
const BOUND_TOKEN_EXTEND: u32 = 120 * DAY_IN_LEDGERS;
const BOUND_TOKEN_THRESHOLD: u32 = 90 * DAY_IN_LEDGERS;

/// `DEFAULT_MAX_RULES` from the reference's `RulesManagementModule` — CMTA's
/// own default, not OpenZeppelin's fixed `MAX_MODULES = 20`.
pub const DEFAULT_MAX_RULES: u32 = 10;

/// Instance storage: configuration and singletons.
#[contracttype]
pub enum InstanceKey {
    // Mirrors `cmtat-token`'s built-in owner and role provider.
    /// [`Address`] — the built-in owner.
    Owner,
    /// [`Address`] — a proposed owner awaiting acceptance (two-step transfer).
    PendingOwner,
    // Same as the token's mandatory modules.
    /// `Option<Address>` — the role provider. Absent means the owner is the
    /// sole authority — this engine must work with none configured.
    RoleProvider,
    /// `Vec<Address>` — the registered rules, in consultation order.
    Rules,
    /// `u32` — the maximum number of rules this engine will accept.
    MaxRules,
}

/// Persistent storage: per-token entries.
#[contracttype]
pub enum DataKey {
    /// `bool` — is this token bound? Presence and `true` are equivalent;
    /// unbinding removes the entry rather than writing `false`, so an
    /// unrecognised token and an explicitly-unbound one look the same to
    /// [`is_bound`] and cost nothing to store.
    BoundToken(Address),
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

/// The registered rules, in consultation order. Empty when none are
/// registered — a fresh engine or one that has just been [`clear_rules`]-ed.
pub fn rules(e: &Env) -> Vec<Address> {
    get_instance(e, &InstanceKey::Rules).unwrap_or_else(|| Vec::new(e))
}

/// Overwrite the whole rule list. The single point every mutator routes
/// through, so "every change to the list is one write" holds structurally.
pub fn set_rules(e: &Env, rules: &Vec<Address>) {
    set_instance(e, &InstanceKey::Rules, rules);
}

/// The current rule cap. [`DEFAULT_MAX_RULES`] until `set_max_rules` is
/// called — matching the reference's `_maxRules = DEFAULT_MAX_RULES` field
/// initialiser, since Soroban's constructor has to set this explicitly rather
/// than relying on a field default.
pub fn max_rules(e: &Env) -> u32 {
    get_instance(e, &InstanceKey::MaxRules).unwrap_or(DEFAULT_MAX_RULES)
}

pub fn set_max_rules(e: &Env, max: u32) {
    set_instance(e, &InstanceKey::MaxRules, &max);
}

/// Is `token` bound? Extends the entry's TTL when it exists, mirroring
/// `cmtat-token/src/ttl.rs`'s `get`.
pub fn is_bound(e: &Env, token: &Address) -> bool {
    let key = DataKey::BoundToken(token.clone());
    let bound: bool = e.storage().persistent().get(&key).unwrap_or(false);
    if bound {
        e.storage().persistent().extend_ttl(&key, BOUND_TOKEN_THRESHOLD, BOUND_TOKEN_EXTEND);
    }
    bound
}

/// Bind or unbind `token`. Unbinding removes the entry outright rather than
/// writing `false` — nothing needs to distinguish "never bound" from
/// "unbound", and a removed entry costs nothing to keep alive.
pub fn set_bound(e: &Env, token: &Address, bound: bool) {
    let key = DataKey::BoundToken(token.clone());
    if bound {
        e.storage().persistent().set(&key, &true);
        e.storage().persistent().extend_ttl(&key, BOUND_TOKEN_THRESHOLD, BOUND_TOKEN_EXTEND);
    } else {
        e.storage().persistent().remove(&key);
    }
}
