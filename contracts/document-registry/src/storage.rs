//! Storage keys and entry lifetimes.
//!
//! Two tiers, following `rule-whitelist/src/storage.rs`: instance storage for
//! the small always-read configuration (owner, role provider, the document
//! count and the cap), persistent storage for the documents themselves.
//!
//! **Keys are named, not numbered** — a `#[contracttype]` enum serialises as
//! its variant name, so renaming one silently orphans every entry already
//! written under the old name. Treat a variant name as part of the deployed
//! data format.
//!
//! # The index, and why it is flat rather than bucketed
//!
//! Adapted from OpenZeppelin stellar-contracts,
//! packages/tokens/src/rwa/extensions/doc_manager/storage.rs (MIT).
//! https://github.com/OpenZeppelin/stellar-contracts
//!
//! Their model is a name -> index map over **buckets of 50** documents, each
//! bucket one `Vec<(BytesN<32>, Document)>` entry, sized for their
//! `MAX_DOCUMENTS` of 5,000. We keep their index discipline and their
//! swap-and-pop removal, and drop the bucketing:
//!
//! - An issuer has a prospectus, a key information document and some annual
//!   reports. At that scale a bucket makes every read pull a 50-entry vector
//!   and every write rewrite one.
//! - Flat keys make [`remove_document`](crate::DocumentRegistryContract::remove_document)
//!   touch three small entries instead of read-modify-writing a shared vector.
//!
//! The swap-and-pop itself is kept verbatim in effect: removing a document
//! that is not last moves the last one into the freed slot, so indices stay
//! contiguous `0..count` and removal stays O(1). Contiguity is what makes
//! [`all_documents`](crate::DocumentRegistryContract::all_documents)
//! expressible at all — Soroban has no storage enumeration, so every key must
//! be derivable from a counter (the same constraint snapshots work under).
//!
//! **A consequence worth stating, because it is observable:** an index is not
//! stable across removals, and `all_documents` therefore returns names in
//! storage order rather than insertion order. The reference has exactly this
//! property, for exactly this reason, and its own
//! `testCanRemoveDocumentAndCompactArrayWhenNotLast` pins the behaviour.

use soroban_sdk::{contracttype, BytesN, Env};

use cmtat_types::RegistryDocument;

/// Ledgers per day at the 5-second close target, matching every other
/// contract here.
const DAY_IN_LEDGERS: u32 = 17_280;

/// Instance TTL: extend to 120 days when below 90. Holds the owner, the role
/// provider, the count and the cap — if it archives, every entry point fails
/// until someone restores it.
const INSTANCE_EXTEND: u32 = 120 * DAY_IN_LEDGERS;
const INSTANCE_THRESHOLD: u32 = 90 * DAY_IN_LEDGERS;

/// Document TTL: extend to 120 days when below 90.
///
/// The same tier `cmtat-token` gives balances and `snapshot-engine` gives
/// snapshot entries. A
/// prospectus is referenced rarely — potentially not once in a year — so this
/// registry is a realistic archival candidate, and the refresh obligation
/// snapshot data carries applies here in miniature. `cmtat-cli refresh`
/// does not cover it; the runbook (`docs/runbook.md` §1) says what does.
const DOCUMENT_EXTEND: u32 = 120 * DAY_IN_LEDGERS;
const DOCUMENT_THRESHOLD: u32 = 90 * DAY_IN_LEDGERS;

/// Default cap on registered documents.
///
/// Far beyond any issuer's document set — a prospectus, a key information
/// document and an annual report a year for a century. The number that matters
/// is the ceiling below, not this.
pub const DEFAULT_MAX_DOCUMENTS: u32 = 100;

/// Hard ceiling on the cap, and it is arithmetic rather than taste.
///
/// `all_documents` is reachable **inside a transaction** rather than only by
/// simulation, because the token forwards to it
/// (`cmtat-token/src/documents.rs`), so it has to fit a real footprint.
///
/// # The derivation
///
/// - **It is 2N+2, not N+1.** Each document is *two* keys, `Entry(i)` and
///   `Index(name)`, and `all_documents` touches both (`touch_index`, which
///   keeps the two TTLs in step). Measured: 10 documents → 22 entries,
///   100 → 202, 190 → 382.
/// - **The governing limit is `tx_max_footprint_entries` = 400, not
///   `tx_max_disk_read_entries` = 200.** Live entries meter as
///   `memory_read_entries`, and the measured footprints report
///   `disk_read_entries: 0`. Confirmed against live testnet settings at
///   protocol 27: there is no separate per-transaction `memory_read_entries`
///   limit, so 400 is the bound that applies.
///
/// **190 is therefore safe — 382 of 400, about 16 entries of headroom.**
///
/// What this means for anything added later: a **third** key per document, or
/// more entries on the forwarding path, blows the real limit. The margin is
/// 16 entries.
///
/// `snapshot-engine`'s `MAX_PENDING_SNAPSHOTS_CEILING` (D-39) reaches the same
/// figure from the write-entry limit.
pub const MAX_DOCUMENTS_CEILING: u32 = 190;

/// Maximum length of a document URI, in bytes.
///
/// **The cap on document *count* is not the binding constraint, and one
/// without the other is not enough.** OpenZeppelin's `doc_manager` — the source
/// this storage layer is adapted from — carries both a `MAX_DOCUMENTS` and a
/// `MAX_URI_LEN` of 200, and the URI cap is the one that binds first:
/// `tx_max_disk_read_bytes` = 200,000 governs once entries average over
/// ~1 KB. At 190 documents with kilobyte URIs, `all_documents` becomes
/// unexecutable long before the document count matters — and `all_documents`
/// being executable is the *entire* reason the count is capped.
///
/// 300 rather than OpenZeppelin's 200: an IPFS CID with a gateway prefix and a
/// path runs past 200 comfortably, and a URI an issuer cannot express is a
/// worse failure than a slightly smaller safety margin. 190 x 300 = 57 KB of
/// URI, an order of magnitude under the byte limit.
pub const MAX_URI_LEN: u32 = 300;

/// Instance storage: configuration and singletons.
#[contracttype]
pub enum InstanceKey {
    /// [`soroban_sdk::Address`] — the built-in owner. Authority when no
    /// role provider is configured.
    Owner,
    /// [`soroban_sdk::Address`] — a proposed owner awaiting acceptance.
    PendingOwner,
    /// `Option<Address>` — the role provider. Absent means the owner is the
    /// sole authority.
    RoleProvider,
    /// `u32` — how many documents are registered. Indices are contiguous
    /// `0..count`.
    Count,
    /// `u32` — the cap on [`InstanceKey::Count`]. Absent means
    /// [`DEFAULT_MAX_DOCUMENTS`].
    MaxDocuments,
}

/// Persistent storage: the documents and their index.
#[contracttype]
pub enum DataKey {
    /// `u32` — the index a document name is stored at. Absent means the name
    /// is not registered, which is what makes `get_document` a single lookup.
    Index(BytesN<32>),
    // The name is carried in the entry as well as being the `Index` key,
    // because `all_documents` walks indices and has no other route back to
    // the names. That is one duplication the swap-and-pop keeps in step
    // deliberately: moving an entry rewrites both its slot and its `Index`.
    /// `(BytesN<32>, RegistryDocument)` — the name and document at this index.
    /// Contiguous `0..count`.
    Entry(u32),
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

/// True once the constructor has run.
pub fn is_initialised(e: &Env) -> bool {
    e.storage().instance().has(&InstanceKey::Owner)
}

/// Extend the instance TTL. Called at the top of every entry point, views
/// included — a view whose backing entry has archived answers nothing until
/// someone restores it.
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

/// How many documents are registered.
pub fn count(e: &Env) -> u32 {
    get_instance(e, &InstanceKey::Count).unwrap_or(0)
}

pub fn set_count(e: &Env, count: u32) {
    set_instance(e, &InstanceKey::Count, &count);
}

/// The cap on registered documents. [`DEFAULT_MAX_DOCUMENTS`] until set.
pub fn max_documents(e: &Env) -> u32 {
    get_instance(e, &InstanceKey::MaxDocuments).unwrap_or(DEFAULT_MAX_DOCUMENTS)
}

pub fn set_max_documents(e: &Env, max: u32) {
    set_instance(e, &InstanceKey::MaxDocuments, &max);
}

/// The index `name` is stored at, or `None` if it is not registered.
pub fn index_of(e: &Env, name: &BytesN<32>) -> Option<u32> {
    let key = DataKey::Index(name.clone());
    let index: Option<u32> = e.storage().persistent().get(&key);
    if index.is_some() {
        e.storage().persistent().extend_ttl(&key, DOCUMENT_THRESHOLD, DOCUMENT_EXTEND);
    }
    index
}

/// Extend an existing `Index` key's TTL without reading it into memory.
///
/// Exists because [`entry`] refreshes only the `Entry` half of a record.
/// Enumeration walks entries by index and never looks a name up, so without
/// this the two halves of one document drift apart in lifetime — see
/// `all_documents`.
pub fn touch_index(e: &Env, name: &BytesN<32>) {
    let key = DataKey::Index(name.clone());
    if e.storage().persistent().has(&key) {
        e.storage().persistent().extend_ttl(&key, DOCUMENT_THRESHOLD, DOCUMENT_EXTEND);
    }
}

pub fn set_index(e: &Env, name: &BytesN<32>, index: u32) {
    let key = DataKey::Index(name.clone());
    e.storage().persistent().set(&key, &index);
    e.storage().persistent().extend_ttl(&key, DOCUMENT_THRESHOLD, DOCUMENT_EXTEND);
}

pub fn remove_index(e: &Env, name: &BytesN<32>) {
    e.storage().persistent().remove(&DataKey::Index(name.clone()));
}

/// The (name, document) pair at `index`.
///
/// Returns `None` only when the key was never written — i.e. `index` is out of
/// range. Within `0..count` on a live registry it is always present.
///
/// ⚠ **An archived entry does not read as `None`.** An archived persistent
/// entry fails the transaction at footprint resolution, before contract logic
/// runs. The SDK's own sentence is: "Persistent entries might expire and be
/// removed from the ledger if they run out of the rent balance. However,
/// **expired entries can be restored** and they cannot be recreated." The
/// restorability clause is the one the whole recovery path depends on.
///
/// That distinction is load-bearing rather than pedantic. If archival *did*
/// surface as `None`, [`index_of`] would return `None` for an archived index
/// and `set_document` would take its create arm — writing a second entry under
/// a name that still lives at another index, duplicating the document and
/// leaving one copy permanently unreachable. The host's behaviour is the only
/// thing preventing that, so it should be relied on knowingly.
pub fn entry(e: &Env, index: u32) -> Option<(BytesN<32>, RegistryDocument)> {
    let key = DataKey::Entry(index);
    let value: Option<(BytesN<32>, RegistryDocument)> = e.storage().persistent().get(&key);
    if value.is_some() {
        e.storage().persistent().extend_ttl(&key, DOCUMENT_THRESHOLD, DOCUMENT_EXTEND);
    }
    value
}

pub fn set_entry(e: &Env, index: u32, name: &BytesN<32>, document: &RegistryDocument) {
    let key = DataKey::Entry(index);
    e.storage().persistent().set(&key, &(name.clone(), document.clone()));
    e.storage().persistent().extend_ttl(&key, DOCUMENT_THRESHOLD, DOCUMENT_EXTEND);
}

pub fn remove_entry(e: &Env, index: u32) {
    e.storage().persistent().remove(&DataKey::Entry(index));
}
