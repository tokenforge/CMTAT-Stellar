//! What is shared between the deployables in CMTAT-Stellar.
//!
//! Everything in this crate is shared between the token and at least one other
//! deployable — the rule engine, its rules, the role provider, or the
//! distribution vault. Nothing that stays inside `cmtat-token` belongs here.
//!
//! **Mostly, but not only, types.** [`auth`] crosses no contract boundary: it
//! is one implementation of a check every contract here needs. The admission
//! rule is *shared meaning* — a boundary type with two definitions and a
//! security check with several are the same defect. Nothing in [`auth`]
//! reaches `contractspecv0`; see its header.
//!
//! The crate exists so that no boundary type has two definitions: two copies
//! drift.
//!
//! Compliance-hook shapes adapted from OpenZeppelin stellar-contracts,
//! packages/tokens/src/rwa/compliance/mod.rs (MIT).
//! https://github.com/OpenZeppelin/stellar-contracts

#![no_std]

use soroban_sdk::{contractclient, contracttype, Address, Env};

// The authorisation check itself, not merely the role ids it reads. `auth.rs`'s
// header says why one copy of `owner`, `role_provider`, `has_role` and
// `require_role` is the only defensible number, and which neighbouring
// duplication it deliberately leaves alone.
pub mod auth;
pub mod ownership;

// ---------------------------------------------------------------------------
// Compliance boundary — token -> rule engine
// ---------------------------------------------------------------------------

// The reference has no separate mint/burn engine call: `_mintOverride` and
// `_burnOverride` route through the *same* `_checkTransferred` hook using the
// zero address as the discriminant
// (`CMTAT/contracts/modules/0_CMTATBaseCommon.sol:129,140`). Soroban's
// `Address` has no zero value, so the sentinel has no equivalent and the
// operation must be named.
/// Which operation is being reported to the rule engine.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComplianceHook {
    /// Tokens moved from one holder to another.
    Transferred,
    // The reference's `transferred(0, to, value)`.
    /// Tokens were created.
    Created,
    // The reference's `transferred(from, 0, value)`.
    /// Tokens were destroyed.
    Destroyed,
}

// A separate axis from `ComplianceHook`: a forced mint and a standard mint are
// both mints. Forced operations do **not** bypass the machinery — they pass
// through it carrying `Forced`, and each rule decides for itself whether its
// policy applies. A true bypass would silently desynchronise every stateful
// rule (`reference-divergence.md` D-8).
/// Under whose authority an operation runs.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransferKind {
    /// The holder moves their own tokens.
    Standard,
    // Matches the reference's `_checkTransferred(spender, from, to, value)`.
    /// A delegate moves the holder's tokens via `transfer_from`; carries the
    /// spender.
    Delegated(Address),
    // The reference has no separate mint/burn hook: `_mintOverride` and
    // `_burnOverride` route through `_checkTransferred(spender, from, to,
    // value)` with the zero address as the other party, so `spender` is the
    // operator. That is load-bearing, not decoration — `RuleMintAllowanceBase`
    // debits `mintAllowance[spender]` from it, and its three-argument fallback
    // is a deliberate no-op because "no minter identity" makes the rule
    // inexpressible. Without this variant a per-minter issuance quota cannot be
    // written on Soroban at all: every `created` call would look alike.
    //
    // Deliberately not `Delegated`, which means "a spender is moving someone
    // else's tokens under an allowance". A rule checking the allowance
    // relationship, or exempting delegated moves from a holder-facing policy,
    // would misread a mint if the two shared a variant.
    /// A role-holder acted on the token's own behalf — `mint`, `issuer_burn`,
    /// their batch forms, `burn_and_mint`. Carries the operator.
    Operator(Address),
    /// An enforcement action: `forced_transfer` or `forced_burn`. Policy rules
    /// should exempt this kind; bookkeeping rules must still apply it.
    Forced,
    // Declared though unreachable because this enum crosses the token -> rule
    // boundary: adding a variant after rules are deployed forces every rule
    // author to rebuild. Reserving it costs one unreachable match arm.
    // `recover_balance` is item 37's forced transfer and reports `Forced`;
    // OpenZeppelin reports a recovery kind.
    /// Reserved, never emitted. `recover_balance` reports `Forced`.
    Recovery,
}

// Soroban forbids reentrancy and the token is still on the call stack while a
// rule runs, so a rule cannot call back into the token to read a balance —
// everything it needs must be handed to it. Free balance is `balance - frozen`,
// saturating at zero; `frozen > balance` is reachable and tolerated
// (`reference-divergence.md` D-2). The same value is what `snapshot`'s
// copy-on-write needs.
/// One account as it stood *before* the operation that triggered the hook.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountSnapshot {
    /// The account this describes.
    pub address: Address,
    /// Total balance before the operation — including any frozen portion.
    pub balance: i128,
    /// The partially-frozen portion of `balance`, before the operation.
    pub frozen: i128,
}

impl AccountSnapshot {
    /// Balance available to move: `balance - frozen`, saturating at zero.
    ///
    /// Never write this subtraction by hand. `frozen > balance` is reachable
    /// through `set_frozen_tokens`, the reference saturates rather than
    /// treating it as an invariant violation, and with `overflow-checks = true`
    /// a bare subtraction panics instead of returning 0.
    pub fn free(&self) -> i128 {
        if self.frozen >= self.balance {
            0
        } else {
            self.balance - self.frozen
        }
    }
}

// ---------------------------------------------------------------------------
// Rule engine boundary — token -> rule engine -> rule
// ---------------------------------------------------------------------------

/// The token's view of its configured rule engine.
///
/// Two families of hook, and the distinction is load-bearing:
///
/// - **Gate** (`can_*`) — a view. May reject by returning `false`, never
///   called on a forced operation (a forced move cannot be rejected, only
///   recorded), and unauthenticated so a wallet can pre-flight a transfer
///   off-chain.
/// - **Notify** (`transferred`/`created`/`destroyed`) — state-changing, may
///   **not** reject, and is called for **every** operation including forced
///   ones, so a stateful rule stays in step. A true bypass would silently
///   desynchronise it.
///
/// `kind` is carried on all six hooks, including create/destroy where nothing
/// branches on it today — this trait crosses a contract boundary, and adding a
/// parameter after rules are deployed would force every rule author to
/// rebuild. Same reasoning that reserved [`TransferKind::Recovery`].
///
/// A rule cannot call back into the token to read a balance — Soroban forbids
/// reentrancy and the token is still on the call stack while a hook runs — so
/// [`AccountSnapshot`] is handed in rather than an address.
#[contractclient(name = "RuleEngineClient")]
pub trait RuleEngine {
    /// May the sender move `amount` from `from` to `to`? `false` fails closed
    /// on a compliance rejection; a token the engine does not recognise as
    /// bound raises `TokenNotBound` instead of answering `false` — see
    /// `rule-engine/src/hooks.rs`'s module doc comment on why that distinction
    /// matters to a caller simulating the call.
    fn can_transfer(
        e: Env,
        token: Address,
        from: AccountSnapshot,
        to: AccountSnapshot,
        amount: i128,
        kind: TransferKind,
    ) -> bool;
    /// May `amount` be minted to `to`?
    fn can_create(
        e: Env,
        token: Address,
        to: AccountSnapshot,
        amount: i128,
        kind: TransferKind,
    ) -> bool;
    /// May `amount` be burned from `from`?
    fn can_destroy(
        e: Env,
        token: Address,
        from: AccountSnapshot,
        amount: i128,
        kind: TransferKind,
    ) -> bool;

    /// Tokens moved from `from` to `to`. Requires `token.require_auth()` and
    /// that `token` is bound; the caller aborts, it does not return `false`.
    fn transferred(
        e: Env,
        token: Address,
        from: AccountSnapshot,
        to: AccountSnapshot,
        amount: i128,
        kind: TransferKind,
    );
    /// Tokens were created for `to`.
    fn created(e: Env, token: Address, to: AccountSnapshot, amount: i128, kind: TransferKind);
    /// Tokens were destroyed from `from`.
    fn destroyed(e: Env, token: Address, from: AccountSnapshot, amount: i128, kind: TransferKind);
}

/// A single composable rule, called by the engine with the same six-function
/// shape it was itself called with. An issuer composes a rule *set*;
/// neither the token nor the engine is rebuilt to change a rule.
///
/// A rule that does not care about an operation returns `true` (gate) or
/// no-ops (notify) — a genuinely mint-only rule still sits in the same flat
/// list as every other rule and discriminates on `from`/`to`/`kind` inside
/// itself, matching the reference's `RuleMintAllowanceBase`. There is no
/// per-hook registry to opt into.
///
/// # ⚠ A rule must not call back into the token, directly or indirectly
///
/// Everything a rule needs is passed in — that is what [`AccountSnapshot`] is
/// for. The reason is not efficiency: **Soroban refuses re-entry into any
/// contract already on the call stack**, and a rule runs with the token on it.
///
/// The constraint is wider than "do not call the token", because the host's
/// check scans the *whole* stack rather than the immediate caller. So this
/// aborts the transfer:
///
/// ```text
/// token → rule_engine → your_rule → snapshot_engine → token   ✗
/// ```
///
/// and it is not a contrived path. A rule enforcing "the holder must have held
/// tokens at the last record date" would read `snapshot_balance_of`, which
/// resolves by falling through to the holder's *current* balance — read from
/// the token. The rule looks correct, passes a unit test against a mock, and
/// reverts every transfer on a real deployment with
/// `Error(Context, InvalidAction)`.
///
/// **If a rule needs historical state, take it as a parameter or mirror it in
/// the rule's own storage.** The same applies to any other contract that reads
/// the token: reachable from a token operation, it cannot be called.
///
/// Pinned by `token_to_engine_to_token_is_refused_as_re_entrancy` in
/// `snapshot-engine`, which asserts the host behaviour this warning rests on.
#[contractclient(name = "RuleClient")]
pub trait Rule {
    fn can_transfer(
        e: Env,
        token: Address,
        from: AccountSnapshot,
        to: AccountSnapshot,
        amount: i128,
        kind: TransferKind,
    ) -> bool;
    fn can_create(
        e: Env,
        token: Address,
        to: AccountSnapshot,
        amount: i128,
        kind: TransferKind,
    ) -> bool;
    fn can_destroy(
        e: Env,
        token: Address,
        from: AccountSnapshot,
        amount: i128,
        kind: TransferKind,
    ) -> bool;

    fn transferred(
        e: Env,
        token: Address,
        from: AccountSnapshot,
        to: AccountSnapshot,
        amount: i128,
        kind: TransferKind,
    );
    fn created(e: Env, token: Address, to: AccountSnapshot, amount: i128, kind: TransferKind);
    fn destroyed(e: Env, token: Address, from: AccountSnapshot, amount: i128, kind: TransferKind);
}

// ---------------------------------------------------------------------------
// Snapshot boundary — distribution vault -> snapshot engine
// ---------------------------------------------------------------------------

// ⚠ **The reader on the other end of this is the snapshot engine, not the
// token**. A vault constructed
// against a token address finds none of these reads. The vault binds the
// **engine**.
//
// The dependency runs one way only: the vault reads, and neither the
// token nor the engine knows anything of the vault, which is what keeps the
// mandatory core standalone. Three snapshot reads are all a distribution
// needs; the fourth, `bound_token`, is how the vault checks the binding.
//
// **On declaring `i128` where the token returns `Result<i128, Error>`.** That
// is the ordinary `contractclient` pattern — the generated non-`try_` method
// traps on a returned error — and here it is safe rather than merely
// conventional, because the vault only ever calls the two `_exact` reads after
// `open_claims` has established that the snapshot exists *and* that its time
// has passed. From that moment the registry entry is immutable: the engine's
// three mutators (`reschedule_snapshot`, `unschedule_last_snapshot`,
// `unschedule_snapshot_unoptimized`) each reject `time <= now`, so a created
// snapshot can be neither moved nor removed and the reads provably cannot
// fail. Before that moment the time is still mutable, which is why
// `snapshot_exists` is re-checked at `open_claims` and not only at create.
//
// ⚠ **One call site is not covered by that argument.** `reclaim`'s rescue
// reads `snapshot_total_supply_exact` on a **`Funded`** distribution — one
// `open_claims` has by definition never run on — so "after `open_claims` has
// established" does not hold there. That call site binds the existence check to
// a `let` and guards the read with it explicitly, rather than leaning on `||`
// short-circuiting.
/// The distribution vault's view of the snapshot engine it pays against.
#[contractclient(name = "SnapshotReaderClient")]
pub trait SnapshotReader {
    /// Is a snapshot scheduled at exactly `time`, created or pending?
    fn snapshot_exists(e: Env, time: u64) -> bool;
    /// `holder`'s balance at `time`. Traps unless `time` is a scheduled
    /// snapshot — see this trait's note on why that cannot happen in the
    /// vault's call path.
    fn snapshot_balance_of_exact(e: Env, time: u64, holder: Address) -> i128;
    /// Total supply at `time`, on the same terms.
    fn snapshot_total_supply_exact(e: Env, time: u64) -> i128;

    /// The token this engine records for, fixed at its construction.
    ///
    /// The vault reads it to reach [`EngineBinding::snapshot_engine`] and
    /// check the binding still points back — see `claim.rs`'s
    /// `require_current_engine`.
    fn bound_token(e: Env) -> Address;
}

// ---------------------------------------------------------------------------
// Engine-currency boundary — distribution vault -> token (V-1)
// ---------------------------------------------------------------------------

// **Why the vault has to ask the token, rather than trusting the engine it was
// given.** The two reads above answer "what did this address hold at `time`?",
// and the engine answers by finding the newest entry covering `time`, falling
// through to the holder's *live* balance when it has none. That fall-through is
// correct and matches the reference's `_valueAt` — an account that never moved
// holds today what it held then — but it is correct only while the engine is
// still being told about transfers.
//
// An engine that has stopped being told has no entries for anybody, so *every*
// account resolves live. Combined with a claim marker keyed per
// `(distribution, address)`, that pays a stranger, and pays them again from the
// next address. Measured without the vault's check: six addresses that held
// nothing at the record date each take a full pro-rata share and empty the
// vault (V-1, `security-notes.md` §2b).
//
// The vault cannot detect that from anything the engine says about itself — an
// orphaned engine's storage is indistinguishable from a live engine nobody has
// transacted on. The one authority on whether an engine is still current is the
// **token**, whose `set_snapshot_engine` is what orphaned it. So the vault
// walks the binding out and back: engine -> `bound_token` -> `snapshot_engine`,
// and requires the round trip to return the engine it started from.
//
// Declared as its own trait rather than added to [`LiveBalance`]: that one is
// the *engine's* view of the token and travels engine -> token inside a read
// the vault started. This is the vault's own call, on its own stack, and
// conflating them would let a future change to one silently widen the other.
/// What the distribution vault needs from the token, to establish that the
/// snapshot engine it was constructed against is still that token's engine.
#[contractclient(name = "EngineBindingClient")]
pub trait EngineBinding {
    /// The token's current snapshot engine, or `None` if it has never had one.
    fn snapshot_engine(e: Env) -> Option<Address>;

    /// When that engine was attached, or `None` if none ever has been.
    ///
    /// The identity check above is point-in-time and a token may re-attach an
    /// engine it used before, so identity alone does not establish that the
    /// engine was listening across a given record date. This does.
    fn snapshot_engine_bound_since(e: Env) -> Option<u64>;
}

// ---------------------------------------------------------------------------
// Snapshot write boundary — token -> snapshot engine
// ---------------------------------------------------------------------------

// The reference's `ISnapshotEngine.operateOnTransfer(from, to, balanceFrom,
// balanceTo, totalSupply)` (`SnapshotEngineBase.sol`), which is already the
// shape the engine's write path wants: **one call per balance-changing operation**,
// carrying both accounts' pre-balances and the pre-supply, so the engine walks
// its pending registry once rather than once per account.
//
// `Option<Address>` where the reference passes `address(0)`: Soroban has no
// zero `Address` to use as the mint/burn sentinel, the same substitution
// `ComplianceHook` makes for the rule engine (divergence D-26's shape).
//
// **No `token` parameter, unlike [`RuleEngine`].** That trait passes the
// caller's own address because one rule engine serves many tokens and it
// must learn which. A snapshot engine serves exactly one — CMTA's does too,
// binding it in the constructor and gating on
// `msg.sender != address(erc20)` — so the engine already knows the answer and
// authenticates the token it stored. A passed token address would be a
// parameter with exactly one valid value and a mismatch case to get wrong.
/// The snapshot engine's write hook, called by the token it is bound to.
#[contractclient(name = "SnapshotEngineClient")]
pub trait SnapshotEngine {
    /// Record pre-change state for a balance-changing operation.
    ///
    /// `None` for `from` means creation, `None` for `to` means destruction.
    /// Balances are as they stood **before** the change. Authorised as the
    /// bound token; no other caller is accepted.
    fn operate_on_transfer(
        e: Env,
        from: Option<Address>,
        to: Option<Address>,
        balance_from: i128,
        balance_to: i128,
        total_supply: i128,
    );

    /// How many snapshots the engine has scheduled, created or pending.
    fn snapshot_count(e: Env) -> u32;

    /// The token this engine records for, fixed at its construction.
    ///
    /// Read by the token when attaching, so that an engine bound to a
    /// *different* token is refused at the one moment it is cheap to refuse.
    /// Attached, such an engine reverts every transfer, mint and burn — it
    /// authenticates against an address that never calls it.
    fn bound_token(e: Env) -> Address;
}

// ---------------------------------------------------------------------------
// Live-balance boundary — snapshot engine -> token
// ---------------------------------------------------------------------------

// ⚠ **This is the one call in the system that runs engine → token, and it is
// legal only because of where it starts.** Resolution falls through to a
// holder's *current* balance when the queried time is later than every
// recorded entry, and the engine does not hold balances. A
// reader entering at the engine leaves the token off the call stack, so the
// engine may call into it.
//
// The same call from inside a token operation would be re-entrancy and the
// host rejects it (`Error(Context, InvalidAction)`, verified). That is why the
// token has no forwarding snapshot reads: adding one would compile and would
// fail the first time it was used.
/// What the snapshot engine needs from the token it is bound to.
#[contractclient(name = "LiveBalanceClient")]
pub trait LiveBalance {
    /// `holder`'s balance now. SEP-41.
    fn balance(e: Env, holder: Address) -> i128;
    /// Total supply now. Spec item 1.
    fn total_supply(e: Env) -> i128;
}

// ---------------------------------------------------------------------------
// Role provider boundary — token -> p55-adapter
// ---------------------------------------------------------------------------

/// The only question the token asks about roles.
///
/// `permission55` answers it as `balance_of(account, composite_id) > 0`, but
/// that is the adapter's business. Exposing an ERC-1155 balance here would
/// force every alternative provider to mimic a multi-token contract to answer
/// a boolean.
///
/// Declared as a client rather than imported from a compiled artifact: a
/// `contractimport!` of the provider's wasm would couple the build to one
/// provider's build output.
#[contractclient(name = "RoleProviderClient")]
pub trait RoleProvider {
    /// True if `account` holds `role_id`.
    fn has_role(e: Env, account: Address, role_id: u64) -> bool;
}

// ---------------------------------------------------------------------------
// Document registry boundary — token -> registry
// ---------------------------------------------------------------------------

// Here rather than in `document-registry` because both sides need it: the
// registry stores it, and `cmtat-token` returns it from the four forwarding
// entry points that mirror `DocumentEngineModule.sol`. A boundary type with
// two definitions is a boundary with two meanings — the reason this crate
// exists.
//
// Deliberately *not* `cmtat-token`'s `config::Document`, which carries a
// `name` field. There the name is a field of the single terms document; here
// the name is the registry **key**, so a `name` inside the value would be a
// second copy of the key that nothing keeps in step. The reference draws the
// same line: `IERC1643.Document` is `{ uri, documentHash, lastModified }`
// with `bytes32 name` as the mapping key.
/// One registered document. Its name is the key it is stored under, not a
/// field.
#[cfg(feature = "documents")]
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegistryDocument {
    /// Where the document can be fetched.
    pub uri: soroban_sdk::String,
    /// Hash of the document's content, so a reader can verify what they
    /// fetched is what the issuer registered.
    pub hash: soroban_sdk::BytesN<32>,
    /// Ledger timestamp of the last on-chain modification. Stamped by the
    /// contract, never supplied by the caller.
    pub last_modified: u64,
}

// The `caller` argument on the two writes is Soroban's replacement for
// `msg.sender`, as everywhere else in this workspace: the registry
// authenticates it and checks the `DOCUMENT` role against its own authority
// structure, which is independent of the token's.
/// The token's view of its attached document registry.
#[cfg(feature = "documents")]
#[contractclient(name = "DocumentRegistryClient")]
pub trait DocumentRegistry {
    /// The document registered under `name`, or `None` if there is none.
    ///
    /// Absent rather than a revert: `draft-IERC1643.sol` specifies that "a
    /// missing document yields empty values and does not revert", and
    /// `Option` is this workspace's encoding of that condition (D-26's shape).
    fn get_document(e: Env, name: soroban_sdk::BytesN<32>) -> Option<RegistryDocument>;

    /// Every registered document name, in storage order.
    fn all_documents(e: Env) -> soroban_sdk::Vec<soroban_sdk::BytesN<32>>;

    /// Register a new document or update an existing one. `DOCUMENT` role.
    fn set_document(
        e: Env,
        caller: Address,
        name: soroban_sdk::BytesN<32>,
        uri: soroban_sdk::String,
        hash: soroban_sdk::BytesN<32>,
    );

    /// Remove a registered document. `DOCUMENT` role. Rejects an unregistered
    /// name.
    fn remove_document(e: Env, caller: Address, name: soroban_sdk::BytesN<32>);

    /// How many documents are registered. Indices run `0..document_count()`.
    fn document_count(e: Env) -> u32;

    /// The name at `index`, or `None` if out of range. Reads one entry, so a
    /// caller recovering an archived registry can walk indices individually
    /// where `all_documents` would fail wholesale.
    fn document_name_at(e: Env, index: u32) -> Option<soroban_sdk::BytesN<32>>;
}

/// Role identifiers passed to the role provider.
///
/// `permission55` composes ids as `permission_set_id * 1000 + role_value` and
/// reserves 1..=9 of each set for its own `TokenRole`, leaving **10..=999 free
/// for consumer contracts** (`contracts/permission55/src/permission_roles.rs` in
/// `tokenforge/permission55-stellar`). We reuse
/// 1..=9 only where the meaning genuinely matches and take the extension band
/// for everything CMTAT-specific. The adapter adds the permission-set offset;
/// the token never sees a composite id.
///
/// Ids are permanent. A deployed issuer's role grants are keyed by these
/// numbers, so a value is never reused and never removed — a removed id
/// silently orphans grants already recorded against it.
pub mod roles {
    /// Full authority. `permission55` `TokenRole::Admin`; the reference's
    /// `DEFAULT_ADMIN_ROLE`.
    pub const ADMIN: u64 = 1;
    // `permission55` `TokenRole::WhitelistAdmin`. Retained because the
    // permission set defines it, but **no contract here checks it**: the
    // whitelist rule splits its authorities three ways, following
    // `RuleWhitelist.sol` — see `WHITELIST_ADD` / `WHITELIST_REMOVE` below and
    // `ADMIN` for the mint/burn flags.
    /// `permission55` `TokenRole::WhitelistAdmin`. Unused by these contracts.
    pub const WHITELIST_ADMIN: u64 = 3;
    /// `permission55` `TokenRole::Minter`. The reference's `MINTER_ROLE`.
    pub const MINTER: u64 = 5;

    // ---- CMTAT extension band: 10..=999 -------------------------------------
    /// Cancel tokens (item 5). Reference `BURNER_ROLE`.
    pub const BURNER: u64 = 10;
    /// Pause and unpause (items 6-7). Reference `PAUSER_ROLE`.
    pub const PAUSER: u64 = 11;
    /// Freeze and unfreeze an address (items 12-13). Reference `ENFORCER_ROLE`.
    pub const ENFORCER: u64 = 12;
    /// Partial freeze of a balance (item 38). Reference `ERC20ENFORCER_ROLE` —
    /// deliberately distinct from [`ENFORCER`], as in the reference.
    pub const ERC20_ENFORCER: u64 = 13;
    /// Enforce a transfer (item 37) and `forced_burn`.
    ///
    /// **This is a divergence, and a larger one than "we renamed a role".** The
    /// reference gates *both* operations on `DEFAULT_ADMIN_ROLE` — two separate
    /// hooks, one role: `_authorizeForcedBurn` at `0_CMTATBaseCore.sol:280` and
    /// `_authorizeForcedTransfer` at `2_CMTATBaseAccessControl.sol:106`, which
    /// every variant that overrides it simply forwards to. So in CMTAT
    /// Solidity, seizing a holder's tokens requires full admin.
    ///
    /// We give the pair a dedicated, separately grantable role instead, so an
    /// issuer can delegate court-ordered enforcement to a compliance officer
    /// without handing over the contract. Least privilege, but it *widens* who
    /// can seize relative to the reference unless the issuer is careful — which
    /// is exactly why it is a row in `reference-divergence.md` (D-18), not a
    /// footnote.
    pub const FORCED_TRANSFER: u64 = 14;
    /// Schedule, reschedule, unschedule snapshots (items 15-17). Reference
    /// `SNAPSHOOTER_ROLE`.
    pub const SNAPSHOOTER: u64 = 15;
    /// Credit events and debt attributes (items 33-36). Reference `DEBT_ROLE`,
    /// the spec's "bond agent function".
    pub const DEBT: u64 = 16;
    /// The ERC-1643 document registry. Reference `DOCUMENT_ROLE`.
    pub const DOCUMENT: u64 = 17;
    /// `token_id`, `terms` and `information` (spec §3.1.1 attributes).
    /// Reference `EXTRA_INFORMATION_ROLE`.
    pub const EXTRA_INFORMATION: u64 = 18;
    /// Attach or replace the rule engine. The reference gates this on
    /// `DEFAULT_ADMIN_ROLE`; separated here because swapping the rule engine
    /// swaps the whole compliance policy.
    pub const RULE_ENGINE_MANAGER: u64 = 19;
    /// Add/remove/set/clear rules on the rule engine. Reference
    /// `RulesManagementModule.onlyRulesManager`.
    pub const RULES_MANAGER: u64 = 20;
    /// Bind or unbind a token on the rule engine. Reference
    /// `ERC3643ComplianceModule._onlyComplianceManager`, the hook its binding
    /// check delegates to. Also used by
    /// individual rules (`rule-whitelist`, `rule-conditional-transfer`) to
    /// gate binding their own single-executor authority — the same
    /// authorisation question, one level down the call chain.
    pub const COMPLIANCE_MANAGER: u64 = 22;
    /// Approve/reject a transfer request on `rule-conditional-transfer`
    /// (items 21-22). Reference `RuleConditionalTransferLightMultiToken`'s
    /// `OPERATOR_ROLE` — deliberately distinct from both
    /// [`WHITELIST_ADMIN`] and [`COMPLIANCE_MANAGER`], so granting either of
    /// those does not silently also grant the power to approve arbitrary
    /// transfers.
    pub const CONDITIONAL_TRANSFER_OPERATOR: u64 = 23;

    // The reference splits the address-set authorities in two
    // (`RuleAddressSetRolesStorage.sol`) so an issuer can delegate one without
    // the other: adding admits a holder, removing strands one. A KYC provider
    // is the obvious holder of the first and not the second. Collapsing them
    // onto `WHITELIST_ADMIN` would widen what that grant confers without
    // saying so in its name.
    /// Add addresses to the whitelist. Reference `ADDRESS_LIST_ADD_ROLE`.
    pub const WHITELIST_ADD: u64 = 24;
    /// Remove addresses from the whitelist. Reference
    /// `ADDRESS_LIST_REMOVE_ROLE`.
    pub const WHITELIST_REMOVE: u64 = 25;

    // The distribution vault, items 27-32. `IncomeVault`
    // separates deposit, distribute, withdraw and operator; we merge distribute
    // into [`DISTRIBUTION_OPERATOR`], since
    // pushing a payment can only pay entitled holders an entitlement already
    // fixed at `open_claims`.
    /// Create a distribution, set eligibility, open claims, schedule and
    /// unschedule, and push payments to holders. `IncomeVault`'s
    /// `INCOME_VAULT_OPERATOR_ROLE` together with its
    /// `INCOME_VAULT_DISTRIBUTE_ROLE`.
    pub const DISTRIBUTION_OPERATOR: u64 = 26;
    /// Fund a created distribution with its settlement tokens (item 29).
    /// `IncomeVault`'s `INCOME_VAULT_DEPOSIT_ROLE`. Separate from
    /// [`DISTRIBUTION_OPERATOR`] because it decides *whose* settlement tokens
    /// move.
    pub const DISTRIBUTION_DEPOSITOR: u64 = 27;
    /// Reclaim the unclaimed residue of a distribution once its claim window
    /// has closed. `IncomeVault`'s `INCOME_VAULT_WITHDRAW_ROLE`.
    pub const DISTRIBUTION_WITHDRAW: u64 = 28;
    /// Cancel a holder's tokens against their allowance, through SEP-41
    /// `burn_from` (item 41). Reference `BURNER_FROM_ROLE`, checked on the
    /// spender.
    pub const BURNER_FROM: u64 = 29;
    /// Cancel one's own tokens through SEP-41 `burn` (item 41). Reference
    /// `BURNER_SELF_ROLE`. `allow_self_burn` grants it to every holder.
    pub const BURNER_SELF: u64 = 30;

    // The token's built-in role functions take names, not ids, because
    // OpenZeppelin's access control addresses roles by `Symbol` and T-REX
    // tooling is written against that. Each name is the reference's role name,
    // lowercased and without `_ROLE`, where the reference has one; `forced_transfer`
    // (D-18) and `rule_engine_manager` (D-28) are ours. **Both the name and the id are permanent
    // once deployed**: a renamed name orphans the grants made under
    // it, as a renamed storage key would.
    //
    // A role earns a name when the token itself checks it. Left out on
    // purpose: `ADMIN`, which is named only for `has_role` ([`ADMIN_NAME`]), `WHITELIST_ADMIN` (no
    // contract checks it) and every id only a satellite contract checks
    // (`RULES_MANAGER`, `COMPLIANCE_MANAGER`, `CONDITIONAL_TRANSFER_OPERATOR`,
    // `WHITELIST_ADD`, `WHITELIST_REMOVE` and the three distribution roles).
    // Those satellites keep the owner-or-provider check, and a name here
    // would let the token accept a grant that confers nothing.
    /// The name `has_role` accepts for [`ADMIN`], and for nothing else: the
    /// admin is one address, handed over by `transfer_admin_role`, so the
    /// token's grant, revoke, renounce and role-admin calls refuse this name.
    pub const ADMIN_NAME: &str = "admin";

    /// The ids the token grants by name, with their names. A token build
    /// accepts the subset it checks (`cmtat-token/src/access.rs`).
    pub const NAMED: [(u64, &str); 13] = [
        (MINTER, "minter"),
        (BURNER, "burner"),
        (BURNER_FROM, "burner_from"),
        (BURNER_SELF, "burner_self"),
        (PAUSER, "pauser"),
        (ENFORCER, "enforcer"),
        (ERC20_ENFORCER, "erc20_enforcer"),
        (FORCED_TRANSFER, "forced_transfer"),
        (SNAPSHOOTER, "snapshooter"),
        (DEBT, "debt"),
        (DOCUMENT, "document"),
        (EXTRA_INFORMATION, "extra_information"),
        (RULE_ENGINE_MANAGER, "rule_engine_manager"),
    ];

    /// The permanent name of `role_id`, if it has one.
    pub fn name_of(role_id: u64) -> Option<&'static str> {
        let mut i = 0;
        while i < NAMED.len() {
            if NAMED[i].0 == role_id {
                return Some(NAMED[i].1);
            }
            i += 1;
        }
        None
    }

    // NOTE: `set_allow_mint` / `set_allow_burn` on the whitelist rule take
    // [`ADMIN`], matching `RuleWhitelist._authorizeMintBurnManager` ->
    // `onlyRole(DEFAULT_ADMIN_ROLE)`. They are issuance policy, not list
    // membership, and do not belong to whoever maintains the list.

    // NOTE: upgrade has no role id. Upgrade authority is the **owner**, always,
    // even when a provider is configured — a misconfigured or compromised
    // provider must not be able to brick the token.
}

#[cfg(test)]
mod test {
    use super::*;
    use soroban_sdk::testutils::Address as _;

    #[test]
    fn free_saturates_when_frozen_exceeds_balance() {
        let e = Env::default();
        let snapshot =
            AccountSnapshot { address: Address::generate(&e), balance: 100, frozen: 250 };
        assert_eq!(snapshot.free(), 0);
    }

    #[test]
    fn free_is_balance_minus_frozen() {
        let e = Env::default();
        let snapshot = AccountSnapshot { address: Address::generate(&e), balance: 100, frozen: 40 };
        assert_eq!(snapshot.free(), 60);
    }

    #[test]
    fn free_is_zero_at_the_boundary() {
        let e = Env::default();
        let snapshot =
            AccountSnapshot { address: Address::generate(&e), balance: 100, frozen: 100 };
        assert_eq!(snapshot.free(), 0);
    }
}
