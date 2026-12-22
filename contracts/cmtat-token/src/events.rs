//! Events.
//!
//! Event shapes are part of the interface, not decoration. Stellar wallets and
//! indexers classify token activity by topic, so a wrong shape makes a
//! conforming token invisible — and, for an enforcement action, makes a
//! regulatory seizure indistinguishable from a voluntary transfer.
//!
//! # The encoding rule
//!
//! SEP-41 defines **two** valid data encodings for every event — a
//! single-value/vec form and a map form — and requires consumers to support
//! both. That is a genuine choice, and this contract makes it by one test:
//!
//! > **Emit what OpenZeppelin's RWA token emits.** That token is the shape
//! > T-REX tooling on Stellar is written against, so matching it is what lets
//! > an issuer's existing ERC-3643 systems read this token unchanged.
//!
//! So `approve`, `burn` and `mint` use the map form (`{ amount }`,
//! `{ amount, live_until_ledger }`); `transfer` uses single-value and switches
//! to the map form only to carry a muxed id, as does `mint`. `clawback` has no
//! RWA counterpart and keeps SEP-41's single-value form. A consumer that reads
//! `data["amount"]` handles every map event here, and SEP-41 obliges a generic
//! indexer to handle both forms.
//!
//! **Every key is always published.** A map-form event omits a field whose
//! value is void or `None` unless declared `sparse = false` (CAP-86,
//! soroban-sdk 28). Every map-form event, in every contract of this
//! suite, declares `sparse = false` — unconditionally, not only those with an
//! `Option` field — so a cleared provider or engine still publishes its key
//! with a void value, and an indexer never has to
//! tell "absent" from "unset". `scripts/event-sparse-status.sh` (run by
//! `check.sh`) fails on a map-form event without it.
//!
//! # Two rules that are easy to get backwards
//!
//! - **`forced_burn` emits `clawback`, not `burn`.** SEP-41: *"A clawback is a
//!   type of burn … No separate `burn` or `transfer` event is emitted alongside
//!   the `clawback` event."* An enforcement seizure emitted as `burn` would be
//!   recorded by every indexer as a voluntary cancellation.
//! - **`forced_transfer` emits `transfer`.** Supply is unchanged, so it is not
//!   a clawback.
//!
//! An **additional** CMTAT enforcement event accompanies the SEP-41 one, so a
//! court-ordered seizure is externally identifiable, and is
//! defined below as [`ForcedTransfer`] and [`ForcedBurn`]. SEP-41 forbids only
//! `burn` and `transfer` alongside `clawback`, not a CMTAT-specific event. The
//! reason is that SEP-41's `transfer` names `from` and `to` but cannot name the
//! **enforcer**, and who ordered a seizure is the first thing a regulator asks
//! (divergence D-16).
//!
//! Note the deliberate asymmetry recorded as **D-23**: `mint` and `burn` carry
//! no operator identity, so a role-gated `issuer_burn` is *not* attributable
//! from the event stream the way a `forced_burn` is.
//!
//! SEP-41 event shapes cross-checked against
//! `stellar-protocol/ecosystem/sep-0041.md` §Events, and against OpenZeppelin
//! stellar-contracts, packages/tokens/src/fungible/mod.rs (MIT).
//! https://github.com/OpenZeppelin/stellar-contracts

use soroban_sdk::{contractevent, Address, BytesN, Env, String};

// ---------------------------------------------------------------------------
// SEP-41
// ---------------------------------------------------------------------------

/// `["transfer", from, to]`, data `amount: i128`.
#[contractevent(data_format = "single-value")]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Transfer {
    #[topic]
    pub from: Address,
    #[topic]
    pub to: Address,
    pub amount: i128,
}

// Same topic as [`Transfer`] — SEP-41 requires it — with the map encoding,
// which is the only one that can carry the muxed id. Resolving a muxed
// destination to its underlying `Address` before the guards is necessary but
// not sufficient: the id has to survive to the event, or the off-chain
// sub-account attribution is lost.
/// `["transfer", from, to]`, data `{ amount, to_muxed_id }`.
#[contractevent(topics = ["transfer"], sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MuxedTransfer {
    #[topic]
    pub from: Address,
    #[topic]
    pub to: Address,
    pub amount: i128,
    pub to_muxed_id: Option<u64>,
}

/// `["approve", from, spender]`, data `{ amount, live_until_ledger }`.
///
/// The only place the allowance's expiry becomes externally observable.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Approve {
    #[topic]
    pub from: Address,
    #[topic]
    pub spender: Address,
    pub amount: i128,
    pub live_until_ledger: u32,
}

/// `["burn", from]`, data `{ amount }`.
///
/// The **voluntary** cancellation path only. An enforcement burn emits
/// [`Clawback`].
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Burn {
    #[topic]
    pub from: Address,
    pub amount: i128,
}

/// `["mint", to]`, data `{ amount }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Mint {
    #[topic]
    pub to: Address,
    pub amount: i128,
}

/// `["mint", to]`, data `{ amount, to_muxed_id }`.
#[contractevent(topics = ["mint"], sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MuxedMint {
    #[topic]
    pub to: Address,
    pub amount: i128,
    pub to_muxed_id: Option<u64>,
}

/// `["clawback", from]`, data `amount: i128`.
///
/// Emitted by `forced_burn` and by nothing else. SEP-41 requires that an action
/// emitting `clawback` actually reduce total supply.
#[contractevent(data_format = "single-value")]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Clawback {
    #[topic]
    pub from: Address,
    pub amount: i128,
}

/// Emit a transfer, carrying the muxed id when there is one.
pub fn transfer(e: &Env, from: &Address, to: &Address, amount: i128, to_muxed_id: Option<u64>) {
    match to_muxed_id {
        None => Transfer { from: from.clone(), to: to.clone(), amount }.publish(e),
        Some(_) => {
            MuxedTransfer { from: from.clone(), to: to.clone(), amount, to_muxed_id }.publish(e)
        }
    }
}

pub fn approve(e: &Env, from: &Address, spender: &Address, amount: i128, live_until_ledger: u32) {
    Approve { from: from.clone(), spender: spender.clone(), amount, live_until_ledger }.publish(e);
}

pub fn burn(e: &Env, from: &Address, amount: i128) {
    Burn { from: from.clone(), amount }.publish(e);
}

pub fn mint(e: &Env, to: &Address, amount: i128, to_muxed_id: Option<u64>) {
    match to_muxed_id {
        None => Mint { to: to.clone(), amount }.publish(e),
        Some(_) => MuxedMint { to: to.clone(), amount, to_muxed_id }.publish(e),
    }
}

/// Emit a clawback. Use for `forced_burn` only, and emit nothing else with it.
pub fn clawback(e: &Env, from: &Address, amount: i128) {
    Clawback { from: from.clone(), amount }.publish(e);
}

// ---------------------------------------------------------------------------
// Enforcement — items 12-14
// ---------------------------------------------------------------------------
//
// Not a SEP-41 event and not constrained by it — a CMTAT module event, like
// `Constructed` and `RoleProviderSet`. The reference emits
// `AddressFrozen(account, freeze, _msgSender(), data)`
// (`EnforcementModule.sol`, `_addAddressToTheList`): four arguments, where
// `data` is a free-form compliance-reason blob from an ERC-7551-style overload
// we are not taking, as with burn's reason parameter
// (`issuance.rs`). Dropping `data` is a divergence (see
// `docs/reference-divergence.md` D-21). Carrying the enforcer's
// identity, which the reference's event also does, is the part that is not
// optional: a frozen address whose freezer is unknown is not auditable.
//
// `freeze.rs`'s `batch_set_address_frozen` emits one of these per account, not
// a batch-level event — the same choice as for `batch_mint` and
// `batch_burn` (divergence D-19).
//
// The layout is OpenZeppelin's RWA `AddressFrozen` — the flag is a topic and
// the data map is otherwise empty — so T-REX tooling filtering on
// `["address_frozen", account, true]` finds it. `enforcer` is an extra data
// key, which the map form permits and a consumer of the RWA layout ignores.

/// `["address_frozen", account, frozen]`, data `{ enforcer }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AddressFrozen {
    #[topic]
    pub account: Address,
    #[topic]
    pub frozen: bool,
    pub enforcer: Address,
}

// ---------------------------------------------------------------------------
// Partial freeze and forced operations — items 37-40
// ---------------------------------------------------------------------------
//
// Not SEP-41 events, except where noted. The reference's freeze pair is
// `IERC7943FungibleEnforcementEventAndError.Frozen(account, newTotal)` plus
// ERC-3643's `TokensFrozen(account, delta)` / `TokensUnfrozen(account, delta)`
// — two overlapping events per freeze action, from two interfaces layered on
// one another rather than two pieces of information (D-20's reasoning,
// restated here for the partial-freeze pair). Ours carries the delta and the
// new total once, in a single event, following `AddressFrozen`'s precedent
// above.
//
// `ForcedTransfer`/`ForcedBurn` **accompany** the SEP-41 `transfer`/`clawback`
// events `forced.rs` emits — they never replace them (divergence D-16).
// SEP-41's `transfer`/`clawback` name `from` and `to` but never the party who
// ordered the seizure, which is the first thing a regulator or an issuer's
// auditor asks for. `forced_burn` must **never**
// emit [`Burn`] alongside [`Clawback`] — SEP-41's Clawback Event section
// forbids exactly that pairing, and there is a named test for it
// (`forced.rs`).

// Emitted by `freeze_partial_tokens` and by `set_frozen_tokens` when it
// raises the frozen amount. `forced_transfer` has no freeze side — only
// [`TokensUnfrozen`] applies there; see `forced.rs`.
/// `["tokens_frozen", account]`, data `{ amount, total }`. `amount` is the
/// delta just frozen; `total` is the frozen balance afterwards.
#[cfg(feature = "standard")]
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TokensFrozen {
    #[topic]
    pub account: Address,
    pub amount: i128,
    pub total: i128,
}

// Also emitted by `forced_transfer` and `forced_burn` when they release frozen
// tokens ahead of a forced move, mirroring the reference's `_unfreezeTokens`
// (D-68).
/// `["tokens_unfrozen", account]`, data `{ amount, total }`. Mirrors
/// [`TokensFrozen`].
#[cfg(feature = "standard")]
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TokensUnfrozen {
    #[topic]
    pub account: Address,
    pub amount: i128,
    pub total: i128,
}

/// `["forced_transfer", enforcer, from, to]`, data `{ amount }`. Accompanies
/// the SEP-41 `transfer` event [`forced.rs`] emits for the same call — never
/// replaces it. Supply is unchanged: `forced_transfer` never burns
/// (`reference-divergence.md` D-2).
#[cfg(feature = "standard")]
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForcedTransfer {
    #[topic]
    pub enforcer: Address,
    #[topic]
    pub from: Address,
    #[topic]
    pub to: Address,
    pub amount: i128,
}

/// `["recovery_success", old_account, new_account]`, no data. OpenZeppelin's
/// RWA event of the same name and layout. Follows the `transfer` and
/// `forced_transfer` events of the move `recover_balance` makes.
#[cfg(feature = "standard")]
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecoverySuccess {
    #[topic]
    pub old_account: Address,
    #[topic]
    pub new_account: Address,
}

/// `["forced_burn", enforcer, from]`, data `{ amount }`. Accompanies the
/// SEP-41 [`Clawback`] event — never [`Burn`]. See the section doc comment.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForcedBurn {
    #[topic]
    pub enforcer: Address,
    #[topic]
    pub from: Address,
    pub amount: i128,
}

// ---------------------------------------------------------------------------
// Pause and deactivation — items 6-10
// ---------------------------------------------------------------------------
//
// Not SEP-41 events and not constrained by it — CMTAT module events, like
// `AddressFrozen` above. The reference emits `Paused(account)` /
// `Unpaused(account)` from OpenZeppelin's `PausableUpgradeable` and
// `Deactivated(_msgSender())` from `IERC8343`. Carrying the actor's identity
// is the part that is not optional, for the same reason as `AddressFrozen`:
// a pause or a permanent deactivation whose caller is unknown is not
// auditable.
//
// `paused` and `unpaused` carry the actor as **data**, not as a topic, because
// OpenZeppelin's RWA token emits them with the event name as the only topic.
// Stellar RPC topic filters match on the number of topics, so a filter written
// for that token's `["paused"]` would miss a second topic. `deactivated`
// has no RWA counterpart and keeps the actor as a topic.

/// `["paused"]`, data `{ pauser }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Paused {
    pub pauser: Address,
}

/// `["unpaused"]`, data `{ pauser }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Unpaused {
    pub pauser: Address,
}

/// `["deactivated", admin]`, no data. One-way: emitted at most once per
/// deployed contract.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Deactivated {
    #[topic]
    pub admin: Address,
}

// ---------------------------------------------------------------------------
// Contract lifecycle
// ---------------------------------------------------------------------------
//
// Platform-specific, with no spec item: Soroban upgrades wasm natively and has
// no proxy. The code identity follows the reference's UUPS deployment,
// whose ERC-1967 proxy emits `Upgraded(implementation)` when it is deployed and
// on every upgrade: here `Constructed` carries the starting wasm hash and
// `Upgraded` each later one. The module events — pause, freeze,
// snapshot, debt, attributes — follow the same convention:
// the struct name in lower snake case is the topic.
//
// `wasm_hash` is the code the constructor ran as. For a contract deployed from
// an executable reference it is the hash the reference pointed at then, and
// says nothing of later repointing (security-notes TA-6).
/// The contract was constructed. Records the configuration an issuer chose and
/// `wasm_hash`, the code the contract runs, so both are discoverable from the
/// event stream rather than only by reading state.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Constructed {
    #[topic]
    pub owner: Address,
    pub role_provider: Option<Address>,
    pub decimals: u32,
    pub pause_affects_mint: bool,
    pub pause_affects_burn: bool,
    pub allow_self_burn: bool,
    pub wasm_hash: BytesN<32>,
}

// The six access-control events below have OpenZeppelin's shapes exactly —
// topics, data fields and their order — from `stellar-contracts`
// `packages/access/src/access_control/mod.rs` (MIT).
// https://github.com/OpenZeppelin/stellar-contracts

/// A role was granted. Topics: `role`, `account`; data: `caller`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RoleGranted {
    #[topic]
    pub role: soroban_sdk::Symbol,
    #[topic]
    pub account: Address,
    pub caller: Address,
}

/// A role was revoked or renounced. Topics: `role`, `account`; data: `caller`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RoleRevoked {
    #[topic]
    pub role: soroban_sdk::Symbol,
    #[topic]
    pub account: Address,
    pub caller: Address,
}

/// A role's admin role changed. An empty `previous_admin_role` means none was
/// set.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RoleAdminChanged {
    #[topic]
    pub role: soroban_sdk::Symbol,
    pub previous_admin_role: soroban_sdk::Symbol,
    pub new_admin_role: soroban_sdk::Symbol,
}

/// The admin offered the role to `new_admin`. A `live_until_ledger` of 0
/// cancels the offer.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminTransferInitiated {
    #[topic]
    pub current_admin: Address,
    pub new_admin: Address,
    pub live_until_ledger: u32,
}

/// The offered admin accepted.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminTransferCompleted {
    #[topic]
    pub new_admin: Address,
    pub previous_admin: Address,
}

/// The admin renounced; the token has no admin from here on.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminRenounced {
    #[topic]
    pub admin: Address,
}

/// The role provider was set, replaced, or removed.
///
/// Removing it (`provider: None`) returns the token to its built-in roles,
/// with the admin holding every one.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RoleProviderSet {
    pub provider: Option<Address>,
}

// Emitted by the outgoing code: a wasm swap takes effect only once the
// invocation completes, so `CONTRACT_VERSION` here is the replaced build's.
// The event therefore names the installed code by its hash, as ERC-1967's
// `Upgraded(address indexed implementation)` does in the reference's UUPS
// proxy, and labels the version it carries as the previous one. The new
// version is the new code's own `version()`. `storage_version` is not carried:
// it is a label never rewritten after construction, so it would say
// nothing about the upgrade. OpenZeppelin's `upgrade` emits no event.
/// The contract wasm was replaced. `new_wasm_hash` is the code now
/// installed; `previous_version` is the `version()` of the code replaced.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Upgraded {
    #[topic]
    pub new_wasm_hash: BytesN<32>,
    pub previous_version: String,
}

// ---------------------------------------------------------------------------
// Attributes — spec §3.1.1, no spec item numbers
// ---------------------------------------------------------------------------
//
// Not SEP-41 events and not constrained by it. The reference declares
// `TokenId`, `Terms` and `Information` on `ICMTATBase`
// (`interfaces/tokenization/ICMTAT.sol`) and `Name`/`Symbol` on
// `TokenAttributeModule.sol`; the shapes below carry the same information, not
// the same encoding. Solidity indexes a `string` by hashing it into the topic
// *and* repeating the plain value in data — an idiom for making a
// dynamic-length type filterable that Soroban's typed topics do not need, so
// we emit the value once.
//
// `Terms` does carry the reference's `lastModified`, as `last_modified`. It is
// stamped by the contract from `e.ledger().timestamp()` and never supplied by
// the caller — `set_terms` takes the other three fields individually so there
// is no argument through which an issuer could backdate a change to a
// security's terms.

// Equivalency ID 5.
/// The token ID (ISIN or other identifier) was set or updated. Spec §3.1.1.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TokenId {
    pub token_id: String,
}

// Equivalency ID 2, mandatory.
/// The reference to legally required documentation (`terms`) was set or
/// updated.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Terms {
    pub name: String,
    pub uri: String,
    pub hash: BytesN<32>,
    // Ledger timestamp the contract stamped on this update.
    pub last_modified: u64,
}

// No spec item, no equivalency ID.
/// The free descriptive `information` field was set or updated.
#[cfg(feature = "standard")]
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Information {
    pub information: String,
}

// `name` is mutable in the reference (`TokenAttributeModule.setName`),
// matching CMTAT Solidity; see `reference-divergence.md` D-10 on why
// `decimals` is the one attribute that is not. `Name`, `Symbol` and `TokenId`
// are also published by the constructor.
/// The token name was set or changed.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Name {
    pub name: String,
}

/// The token symbol was set or changed.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Symbol {
    pub symbol: String,
}

// ---------------------------------------------------------------------------
// Debt — items 33-36
// ---------------------------------------------------------------------------
//
// Not SEP-41 events and not constrained by it. The reference's
// `IDebtModule.sol` deliberately emits three payload-free events —
// `DebtLogEvent`, `CreditEventsLogEvent`, `DebtInstrumentLogEvent` — and says
// why: "This interface emits lightweight log events to minimize contract
// size." This project runs close to its own wasm size ceiling, so that
// reasoning applies with equal force here; the full values are always
// available from `debt()`/`credit_events()`.
//
// `actor` (the caller) is carried on all three, which the reference's own
// events do not carry at all — divergence D-27. As with
// `AddressFrozen`/`ForcedTransfer` above, an actor whose identity is
// not recoverable from the event stream is not auditable, and each of items
// 33-36 is explicitly a "(bond agent function)" the issuer may delegate — so
// who exercised it matters at least as much as for an enforcement action.

// Carries its values directly, unlike [`DebtSet`]/[`DebtInstrumentSet`]
// below: an indexer tracking default/redeemed status should not have to
// re-read `credit_events()` for every update.
/// `["credit_events_set", actor]`, data `{ flag_default, flag_redeemed,
/// rating }`. Items 33-35.
#[cfg(feature = "debt")]
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CreditEventsSet {
    #[topic]
    pub actor: Address,
    pub flag_default: bool,
    pub flag_redeemed: bool,
    pub rating: String,
}

// Payload-free, matching the reference's `DebtLogEvent`.
/// `["debt_set", actor]`, no data. Read the values back via `debt()`.
#[cfg(feature = "debt")]
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DebtSet {
    #[topic]
    pub actor: Address,
}

// Matches the reference's payload-free `DebtInstrumentLogEvent`.
/// `["debt_instrument_set", actor]`, no data. Emitted by
/// `set_debt_instrument`, which replaces only the instrument half of the
/// stored debt information; the identifier half is untouched.
#[cfg(feature = "debt")]
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DebtInstrumentSet {
    #[topic]
    pub actor: Address,
}

/// `["rule_engine_set"]`, data `{ caller, engine }`. `engine: None` returns
/// the token to no compliance policy at all — the configuration a
/// mandatory-modules-only deployment runs in.
#[cfg(feature = "standard")]
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RuleEngineSet {
    pub caller: Address,
    pub engine: Option<Address>,
}

// ---------------------------------------------------------------------------
// Snapshot engine attachment
// ---------------------------------------------------------------------------
//
// The three events of items 15-18 — `SnapshotScheduled`,
// `SnapshotUnscheduled`, `MaxPendingSnapshotsSet` — belong to
// `snapshot-engine` and are emitted on *its* address. An indexer watches the
// engine for them.
//
// This one has no reference counterpart: `SnapshotEngineModule.sol` emits
// `SnapshotEngine(ISnapshotEngine indexed)` carrying the new engine alone
// (declared at `ISnapshotEngineModule.sol:20`, emitted at
// `SnapshotEngineModule.sol:88`). Ours carries the
// caller and the previous value as well, matching D-40's shape for the
// snapshot events and D-16's reasoning for enforcement — who changed a
// policy-bearing pointer, and what it was before, is the part worth having.
/// `["snapshot_engine_set", caller]`, data `{ previous, engine }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SnapshotEngineSet {
    #[topic]
    pub caller: Address,
    pub previous: Option<Address>,
    pub engine: Option<Address>,
}

// ---------------------------------------------------------------------------
// Documents — re-emitted on the token's own address
// ---------------------------------------------------------------------------
//
// The registry emits its own copy on its own address; both are intended. See
// `documents.rs`'s module doc comment for the reference's reasoning, which is
// that ERC-1643 is a per-contract interface and an integrator watching the
// token must see the change without discovering a second address.
//
// Field for field with the reference's `DocumentUpdated(bytes32 indexed name,
// string uri, bytes32 documentHash)`.

/// `["document_updated", name]`, data `{ uri, hash }`. Emitted by
/// `set_document`.
#[cfg(feature = "standard")]
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DocumentUpdated {
    #[topic]
    pub name: BytesN<32>,
    pub uri: String,
    pub hash: BytesN<32>,
}

/// `["document_removed", name]`, data `{ uri, hash }`. Emitted by
/// `remove_document`, carrying the values it removed.
#[cfg(feature = "standard")]
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DocumentRemoved {
    #[topic]
    pub name: BytesN<32>,
    pub uri: String,
    pub hash: BytesN<32>,
}

// **A companion event, not a wider one** — the same answer as for forced
// operations, and for the same reason.
//
// ERC-1643's `DocumentUpdated`/`DocumentRemoved` carry no actor, and matching
// them field for field is what lets an assessor check conformance by shape. But
// "an actor whose identity is not recoverable from the event stream is not
// auditable" is applied to `AddressFrozen`,
// `ForcedTransfer`, all three debt events and the snapshot events. Documents
// are legal evidence carrying a contract-stamped `last_modified`, so who filed
// one belongs in the event stream too.
//
// D-16 resolves the identical conflict for enforcement: emit the standard event
// **and** a CMTAT one alongside, rather than bending the standard event's
// shape.
/// `["document_filed", caller, name]`, data `{ removed }`. Accompanies
/// `DocumentUpdated`/`DocumentRemoved`.
#[cfg(feature = "standard")]
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DocumentFiled {
    #[topic]
    pub caller: Address,
    #[topic]
    pub name: BytesN<32>,
    pub removed: bool,
}

// No reference counterpart: `DocumentEngineModule` emits `DocumentEngine(addr)`
// with no caller. Ours carries the caller for the same reason every other
// attribute event here does — who changed the document source is the part an
// operator needs afterwards.
/// `["document_registry_set", caller]`, data `{ registry }`. Emitted by
/// `set_document_registry`.
#[cfg(feature = "standard")]
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DocumentRegistrySet {
    #[topic]
    pub caller: Address,
    pub registry: Option<Address>,
}

// ---------------------------------------------------------------------------
// ERC-7551
// ---------------------------------------------------------------------------

/// `["meta_data"]`, data `{ meta_data }`. Emitted by `set_meta_data`.
#[cfg(feature = "standard")]
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MetaData {
    pub meta_data: String,
}

// Two events named `Terms` in the reference — `ICMTATBase`'s carries the
// document name, `IERC7551Document`'s does not — and Soroban gives an event
// its struct's name, so the second needs a distinct one for the same reason
// its function does. Named after the operation that emits it.
//
// Deliberately *not* merged with `Terms` above: the payloads differ, and an
// indexer must be able to tell a full replacement from a name-preserving
// partial update. Merging them would report every partial update as if the
// name had been re-asserted.
/// `["terms_document"]`, data `{ uri, hash, last_modified }`. Emitted by
/// `set_terms_document`.
#[cfg(feature = "standard")]
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TermsDocument {
    pub uri: String,
    pub hash: BytesN<32>,
    pub last_modified: u64,
}
