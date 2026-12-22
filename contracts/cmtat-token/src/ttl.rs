//! Entry lifetimes.
//!
//! Soroban entries carry a time-to-live. Persistent entries whose TTL runs out
//! are **archived, not deleted** — unreadable until someone restores them, and
//! restoration is performed and paid for by the transaction submitter, not by
//! contract code. Nothing here can prevent archival; these helpers only push it
//! further out.
//!
//! The ceiling is the network's `max_entry_ttl`, read from live settings:
//! **3,110,400 ledgers ≈ 180 days** at the 5-second close target. No entry can
//! be extended beyond it, so every long-lived value in this contract needs
//! periodic re-extension for as long as it must remain readable. For snapshot
//! data that obligation is permanent.
//!
//! Values below sit well under the ceiling. Extending *to* the maximum would
//! save calls but leaves no headroom if the network setting is ever lowered,
//! and `extend_ttl` is charged only when the current TTL is already below the
//! threshold, so a generous bump costs nothing on a warm entry.

use soroban_sdk::Env;

use crate::storage::DataKey;

/// Ledgers per day at the 5-second close target.
pub const DAY_IN_LEDGERS: u32 = 17_280;

/// Instance TTL: extend to 120 days when below 90.
///
/// Deliberately long. The instance entry holds the owner, the config and the pause and deactivation
/// flags — if it archives, **every** call fails until someone restores it,
/// including `balance`. A security token can legitimately sit untouched for
/// months between corporate actions, which is exactly the dormancy an
/// aggressive instance TTL protects against.
pub const INSTANCE_EXTEND: u32 = 120 * DAY_IN_LEDGERS;
pub const INSTANCE_THRESHOLD: u32 = 90 * DAY_IN_LEDGERS;

/// Balance, freeze and role-grant TTL: extend to 120 days when below 90.
///
/// A holder who neither sends nor receives for four months has their balance
/// entry archived. The balance is not lost and their next transaction restores
/// it, but the cost falls on whoever submits — which is why the holder client
/// has to make restoring an ordinary action.
pub const BALANCE_EXTEND: u32 = 120 * DAY_IN_LEDGERS;
pub const BALANCE_THRESHOLD: u32 = 90 * DAY_IN_LEDGERS;

/// Allowance TTL: extend to 120 days when below 90, **on use**.
///
/// Independent of the allowance's own `expires_at_ledger`, and that separation
/// is deliberate. The TTL governs whether the entry is cheap to
/// read; the field governs whether the approval counts. Bumping on use means
/// only genuinely idle delegations archive, while a five-year standing
/// approval to a settlement agent stays valid whether or not its entry has
/// been touched.
pub const ALLOWANCE_EXTEND: u32 = 120 * DAY_IN_LEDGERS;
pub const ALLOWANCE_THRESHOLD: u32 = 90 * DAY_IN_LEDGERS;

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

/// Extend a persistent entry, choosing the tier from the key.
///
/// One function rather than three so a new key cannot quietly get the wrong
/// lifetime: the match is exhaustive, and adding a variant to [`DataKey`] fails
/// to compile until its lifetime is chosen deliberately.
pub fn extend(e: &Env, key: &DataKey) {
    let (threshold, extend_to) = match key {
        DataKey::Balance(_)
        | DataKey::FrozenTokens(_)
        | DataKey::AddressFrozen(_)
        | DataKey::RoleMember(..)
        | DataKey::RoleAccount(..)
        | DataKey::RoleCount(_)
        | DataKey::RoleAdmin(_) => (BALANCE_THRESHOLD, BALANCE_EXTEND),
        DataKey::Allowance(_) => (ALLOWANCE_THRESHOLD, ALLOWANCE_EXTEND),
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

/// Remove a persistent entry.
///
/// Used only where absence and the default value mean the same thing to every
/// reader: a balance that reaches zero (`balance.rs`), an allowance
/// revoked or spent to zero, the role-grant entries `RoleMember` and
/// `RoleAccount` (`access.rs`), where absence is no grant, and an address
/// unfrozen or a partial freeze released to zero (`enforcement.rs`). A
/// `RoleCount` is never removed, so that its absence cannot mean "emptied".
/// Snapshot data lives in the snapshot engine, which records zero balances.
///
/// A removed entry reads like one never written, whichever key it is. Whether
/// archival can make a *written* entry read that way off-chain is unverified:
/// the runbook's testnet archival probe still reads present two months past its
/// TTL. For a freeze that question is open (`docs/open-questions.md`).
pub fn remove(e: &Env, key: &DataKey) {
    e.storage().persistent().remove(key);
}
