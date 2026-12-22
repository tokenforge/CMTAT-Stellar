//! Storage keys, tiers, and the storage version.
//!
//! Read this before adding a key anywhere in the contract.
//!
//! # Three rules
//!
//! **1. Keys are named, not numbered.** A `#[contracttype]` enum serialises as
//! its variant *name*, so appending, reordering or removing a variant is safe,
//! and **renaming one silently orphans every entry already written under the
//! old name**. Treat a variant name as part of the deployed data format. Retire
//! a key by leaving it here with a comment; never rename it.
//!
//! **2. The tier is a semantic choice, not an optimisation.** See the table
//! below. `Temporary` is used **nowhere in this contract**: temporary entries
//! are deleted permanently and cannot be restored, and every piece of state
//! here is either live token accounting or entitlement evidence.
//!
//! | Data | Tier | Why |
//! | --- | --- | --- |
//! | Config, attributes, owner, flags, total supply | Instance | Small, read on nearly every call, one shared TTL |
//! | Balances, frozen amounts, freeze flags, role grants | Persistent | Must survive; archival is recoverable. A grant is extended only when a transaction touches it, so a dormant `pauser` or a role's count and member list can archive and need a restore before a revocation or an emergency call (`tools/cli` `refresh` keeps them alive) |
//! | Allowances | Persistent + explicit `expires_at_ledger` | Recoverable entry, validity enforced in code |
//!
//! Allowances deserve the emphasis. Stock SEP-41 — and OpenZeppelin's
//! `Base::set_allowance` — puts them in **temporary** storage with TTL = expiry,
//! which fuses two separable things: how long the entry lives, and whether the
//! approval still counts. A standing venue approval that goes idle is then
//! destroyed rather than archived, and only the holder can recreate it. This
//! contract separates the axes deliberately: persistent tier, explicit expiry
//! field, checked in code.
//!
//! **3. Every key must be derivable.** Soroban has no storage enumeration — a
//! contract cannot list its own keys. Anything that must be walked later (the
//! snapshot refresh obligation) needs a counter or cursor stored alongside
//! it, or it becomes unreachable.

use soroban_sdk::{contracttype, Address, Env};

// The version a token's data was written under: recorded at construction, and
// readable through `storage_version()`. It is a label, not a guard — `upgrade`
// does not check it. A check there would run in
// the outgoing build, so it could not stop an upgrade into a build that
// misreads the layout; and nothing rewrites the stored value after
// construction, so its only reachable effect would be to refuse every later
// upgrade, the one that fixes the mistake included.
//
// Why the layout changes only by addition: a read is tolerant (CAP-86). It
// drops a key the struct lacks, reads a missing `Option` field as `None`, and
// traps only on a missing non-`Option` field, so a layout mismatch is more
// often silent than loud. A struct passed as a function argument decodes the same
// way, so a client that sends a field the contract does not have loses it without
// an error (`scripts/cli-struct-status.sh`).
//
// This build writes 1, for the layout below. The value changes only with a
// layout change that cannot be made by addition.
/// The storage layout version this build writes at construction.
///
/// ⚠ **Never bump it.** The layout changes only by addition: new keys,
/// and new `Option` fields on stored structs that are not also arguments. A
/// change that cannot be made that way needs a migration design first.
pub const STORAGE_VERSION: u32 = 1;

/// Contract semantic version, returned by `version()`.
///
/// Spec §4.1 names it ("BaseModule which contains the smart contract
/// version"); the reference implements `IERC3643Version`. It labels the
/// release and is the same in every variant, and nothing enforces a bump
/// between builds. The code behind an unchanged contract id is identified by
/// its wasm hash: the instance entry records it, `Constructed` carries the
/// starting one and `Upgraded` each later one.
pub const CONTRACT_VERSION: &str = "0.1.0";

// [`crate::ttl`] bumps this TTL on every entry point to keep it from
// archiving.
/// Instance storage: configuration and singletons, sharing one TTL. If it
/// archives, every call fails until someone restores it.
#[contracttype]
pub enum InstanceKey {
    // `u32` — [`STORAGE_VERSION`] as written by the constructor.
    StorageVersion,
    // [`Address`] — the admin, the constructor's `owner`. Holds every
    // role when no role provider is configured, and is the upgrade authority
    // always. Absent once the admin has renounced. The key is named `Owner`;
    // a key's name is its storage identity.
    Owner,
    // `(Address, u32)` — the account offered the admin role and the last
    // ledger at which it may accept. Two-step handover, so a typo cannot strand
    // the contract. Instance tier with the expiry checked in code, not a
    // temporary entry: a temporary entry is deleted when its TTL runs out and
    // cannot be restored, and nothing here is temporary (rule 2 above).
    PendingOwner,
    // Mandatory modules must work with no optional module configured, and
    // Authorization (items 24-26) is optional.
    // `Option<Address>` — the role provider (`p55-adapter`). Absent means
    // the owner is the sole authority.
    RoleProvider,
    // [`crate::config::TokenConfig`] — the issuer's runtime choices.
    Config,
    // [`crate::config::TokenAttributes`] — name, symbol, decimals, token id.
    Attributes,
    // `bool` — pause state (items 6-8). Absent means not paused.
    Paused,
    // `bool` — deactivation (items 9-10). One-way; absent means active.
    Deactivated,
    // `i128` — total supply (item 1).
    TotalSupply,
    // `Option<Address>` — the rule engine, when one is attached.
    RuleEngine,
    // [`crate::config::Document`] — the reference to legally required
    // documentation (equivalency ID 2, mandatory). Absence means the issuer
    // has not set it yet; the entry point returns `Option<Document>`.
    Terms,
    // `String` — free descriptive field (`ICMTATBase`). No spec item, no
    // equivalency ID. Empty string means unset.
    Information,
    // Distinct from `Information` in the reference as well as here: it keeps
    // `_metadata` in `ERC7551Module`'s own ERC-7201 slot. One describes the
    // token, the other points at a document.
    // `String` — ERC-7551 off-chain metadata pointer. Empty string means
    // unset.
    MetaData,
    // [`crate::config::DebtInformation`] — debt identifier plus debt
    // instrument (items 33-36's attributes). Absent means unset; the
    // `debt()` getter returns [`crate::config::DebtInformation::empty`]
    // rather than failing, matching the spec's "(if applicable)" bullets.
    // **Not gated behind `feature = "debt"`, and it cannot be.** `#[contracttype]`
    // is an attribute macro: it receives the variant list before `#[cfg]`
    // stripping runs, so it emits conversion impls naming `Debt` while the enum
    // itself has had the variant removed — `no variant named Debt found for
    // enum InstanceKey`.
    //
    // The cost is that Light's published spec lists storage-key names for state
    // it never writes, counted off the built wasm: `InstanceKey` carries **six**
    // unwritable names in Light — `RuleEngine`, `Information`, `MetaData`,
    // `Debt`, `CreditEvents`, `DocumentRegistry` — plus `DataKey::FrozenTokens`.
    // (`Terms` is written in every variant, D-67.) The same macro constraint
    // applies to every one of them, and to `Error`, whose variants all ship in
    // all three builds. That is visible to someone reading the interface
    // and reachable by nobody: `InstanceKey` is a key type, not a callable
    // surface, and the debt entry points that would write these are not compiled
    // in. The
    // types that *are* worth gating — `DebtInformation` and the rest — are
    // separate declarations and are gated.
    Debt,
    // [`crate::config::CreditEvents`] — items 33-36's default/redeemed flags
    // and rating. Absent means unset; the `credit_events()` getter returns
    // [`crate::config::CreditEvents::empty`] rather than failing.
    // Ungated for the same reason as `Debt` above.
    CreditEvents,
    // The engine is a separate deployable and independently owned,
    // so this is an address the token consults, not state it governs.
    // `Option<Address>` — the snapshot engine, when one is attached. Absent
    // means this token records no snapshot pre-state at all.
    SnapshotEngine,
    // `u64` — the ledger timestamp at which the *current* engine was attached,
    // rewritten on every `set_snapshot_engine`. Absent when none has ever been
    // attached.
    //
    // **This exists because the vault's binding check could not be trusted
    // without it (SN-14).** That check asks "is this engine the token's
    // engine?", which is a point-in-time answer: `set_engine` refuses only
    // `current == new`, so E1 -> E2 -> E1 is ordinary administration and the
    // check passes afterwards — while E1 heard nothing for the whole of E2's
    // tenure and every account that moved in that window resolves to its live
    // balance. The stamp turns the question into "has this engine been the
    // token's engine continuously since the record date?", which is the one
    // that actually protects a payout.
    SnapshotEngineBoundSince,
    // The registry is a separate deployable and independently owned, so
    // this is an address the token consults, not state it governs.
    // `Option<Address>` — the ERC-1643 document registry, when one is
    // attached. Absent means the token's document surface is inert.
    DocumentRegistry,
}

/// Persistent storage: per-account and per-entry data.
#[contracttype]
pub enum DataKey {
    // This is the reference's model (`balanceOf` + a separate
    // `frozenTokens`), and it is not negotiable: item 20 records the total,
    // and the active balance is derived by saturating subtraction (D-2).
    // `i128` — an account's **total** balance, frozen portion included. The
    // active (unfrozen) balance is derived separately.
    Balance(Address),
    // `i128` — the partially-frozen portion of an account's balance (item 38).
    // May legitimately exceed [`DataKey::Balance`]; see
    // [`crate::balance::active_balance`]. Not written as `0`: absent is zero.
    FrozenTokens(Address),
    // `bool` — whole-address freeze (items 12-14). Distinct from
    // [`DataKey::FrozenTokens`]: this blocks the address, that blocks an
    // amount. Not written as `false`: absent is not frozen.
    AddressFrozen(Address),
    // [`crate::allowance::Allowance`] — amount plus its own expiry.
    Allowance(AllowanceKey),
    // The built-in role assignments, adapted from OpenZeppelin
    // `stellar-contracts` `access_control/storage.rs` (MIT) and keyed by role
    // id, not name: the names are the OpenZeppelin-facing surface, the ids are
    // what the checks and the provider interface use. No `ExistingRoles` list
    // is kept — the role table is fixed and short, so it is derived from the
    // counts.
    //
    // `u32` — the account's position in the role's member list. Presence of
    // this entry *is* the grant.
    RoleMember(Address, u64),
    // [`Address`] — the member at `(role, index)`, indexes `0..count`.
    RoleAccount(u64, u32),
    // `u32` — how many accounts hold the role: zero once the last has left, absent
    // only before the first grant (or archived).
    RoleCount(u64),
    // `u64` — the role whose holders may grant and revoke this one.
    RoleAdmin(u64),
}

// A struct rather than a two-field variant so the pair reads the same way
// everywhere it appears.
/// Composite key for an allowance: owner plus spender.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AllowanceKey {
    pub owner: Address,
    pub spender: Address,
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

pub fn has_instance(e: &Env, key: &InstanceKey) -> bool {
    e.storage().instance().has(key)
}

/// True once the constructor has run. Used only to reject a second
/// initialisation; with `__constructor` there is no window in which this is
/// false and the contract is reachable.
pub fn is_initialised(e: &Env) -> bool {
    has_instance(e, &InstanceKey::StorageVersion)
}

/// The storage layout version this contract's data was written under.
pub fn storage_version(e: &Env) -> u32 {
    get_instance(e, &InstanceKey::StorageVersion).unwrap_or(0)
}
