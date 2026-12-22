//! Contract errors.
//!
//! # Codes are permanent
//!
//! A Soroban error crosses the wire as a number. Clients, indexers, the holder
//! client and the CLI scenarios all map that number back to a meaning, so
//! a code is part of the deployed interface: **never renumber, never reuse**.
//!
//! # OpenZeppelin's number where the meaning is the same
//!
//! T-REX tooling on Stellar decodes errors against OpenZeppelin's RWA token,
//! which raises the codes of the modules it is built from: fungible (100-114),
//! RWA (300-314), pausable (1000-1001), access control (2000-2010) and role
//! transfer (2200-2203); its RWA extensions number 320-399 (the document
//! extension 380-382 among them). Where one of ours means the same, it has
//! that number. Ours with no OpenZeppelin counterpart keep their module's
//! range, and none sits on a number that stack uses, so no code of ours
//! decodes as a different OpenZeppelin error.
//!
//! | Range | Module |
//! | --- | --- |
//! | 1xx | OpenZeppelin fungible codes; initialisation and arithmetic at 190-195 |
//! | 2xx | Authorisation with no OpenZeppelin counterpart |
//! | 3xx | OpenZeppelin RWA codes: balances, frozen addresses, batches, documents (380) |
//! | 4xx | Deactivation (item 9) |
//! | 5xx | Enforcement the reference names separately (items 12-14, 37-40) |
//! | 6xx | Validation and the rule engine (items 21-23) |
//! | 7xx | Snapshot engine attachment (items 15-20 are `snapshot-engine`) |
//! | 8xx | Debt, documents and attributes (items 33-36) |
//! | 1000-1001 | OpenZeppelin pausable codes (items 6-8) |
//! | 2000-2010, 2200-2203 | OpenZeppelin access-control and role-transfer codes |
//!
//! The token owns every code below 10,000. Each other contract in this
//! repository owns a band of its own from 11,000 up (divergence D-50), so an
//! error forwarded through the token never decodes as one of the token's.
//!
//! # Errors carry the explanation
//!
//! Soroban has no revert strings — the reasoning has to live in the variant
//! name, in its doc comment, and in the client tooling that renders the code.
//! [`Error::SelfBurnNotPermitted`] is the case that matters most: a holder who
//! calls `burn` deserves to learn *why* a security cannot be cancelled by its
//! holder, not just that the call failed.

use soroban_sdk::contracterror;

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Error {
    // -----------------------------------------------------------------------
    // OpenZeppelin fungible codes (100-114); ours at 190+
    // -----------------------------------------------------------------------
    /// The spender's allowance is below the amount requested.
    InsufficientAllowance = 101,
    // Bounding the upper end by the network's maximum entry lifetime — as a
    // temporary-storage implementation must, because there the TTL *is* the
    // expiry — would cap validity at the storage lifetime and re-fuse the
    // two axes this design separates. SEP-41 states the zero-amount
    // exemption explicitly ("Cannot be less than the current ledger number
    // unless the amount is being set to 0"), and so does the reference.
    // That is the only condition that raises this: there is no upper bound
    // (`u32::MAX` means "does not expire"). An admin offer's expiry is
    // `InvalidTransferLiveUntilLedger` (2201), as OpenZeppelin numbers the two.
    /// A non-zero approval's `live_until_ledger` is in the past. A
    /// **zero-amount** approve, a revocation, is always accepted regardless of
    /// its expiry.
    InvalidLiveUntilLedger = 102,
    // SEP-41 uses `i128` throughout, so this is reachable on every
    // amount-taking function and must be rejected explicitly.
    // OpenZeppelin's fungible `LessThanZero`, the number its RWA token raises
    // for a negative amount everywhere but a partial freeze or unfreeze (301).
    /// Amount is negative.
    NegativeAmount = 103,
    // OpenZeppelin's `MathOverflow`.
    /// Total supply would exceed `i128::MAX`.
    SupplyOverflow = 104,
    /// The constructor has already run.
    AlreadyInitialised = 190,
    /// A value was read before the constructor wrote it. Reachable only if the
    /// contract is invoked without construction, which `__constructor` makes
    /// impossible for a normally deployed instance.
    NotInitialised = 191,
    // The spec requires zero — "decimal numbers must be set to zero …
    // unless the law governing the tokenized security allows the transfer
    // of fractions" — and decimals is irrevocable after construction
    // (divergence D-10).
    /// `decimals` exceeds the maximum this contract will accept.
    InvalidDecimals = 192,
    // Distinct from [`Error::SupplyOverflow`] on purpose: an individual
    // balance cannot exceed total supply, so this is unreachable while
    // supply accounting holds — which makes it a useful signal that
    // something else has gone wrong, rather than a variant of the supply
    // error.
    /// An account's balance would exceed `i128::MAX`.
    BalanceOverflow = 194,
    // Internal: reachable only from a caller that passed `None` for both,
    // which would be a programming error rather than a user input.
    /// A balance update was requested with neither a source nor a destination.
    NothingToUpdate = 195,

    // -----------------------------------------------------------------------
    // Authorisation with no OpenZeppelin counterpart (2xx)
    // -----------------------------------------------------------------------
    // 200-202 and 206-211 are unused: those conditions carry OpenZeppelin's
    // numbers, below.
    /// Not a role this token grants by name.
    UnknownRole = 203,
    // The one error here whose text is meant for a person: an issuer who calls
    // `grant_role` on a provider-managed token must learn where to go.
    /// Roles are managed by the attached role provider; read `role_provider()`
    /// and manage them there.
    RolesManagedByProvider = 204,
    /// A role provider cannot be attached while any built-in role is granted.
    BuiltInRolesNotEmpty = 205,
    // The admin is held by one address, as in OpenZeppelin's module: it is not
    // a role to grant, so only `has_role` takes the name.
    /// `admin` is not a grantable role: the admin is one address, handed over
    /// with `transfer_admin_role`.
    AdminNotGrantable = 212,

    // -----------------------------------------------------------------------
    // OpenZeppelin RWA codes (300-314)
    // -----------------------------------------------------------------------
    /// The account's total balance is below the amount requested.
    InsufficientBalance = 300,
    // One error for a frozen sender and a frozen recipient, as OpenZeppelin
    // has it. The reference has two, `ERC7943CannotSend(address)` and
    // `ERC7943CannotReceive(address)`, each naming the address; a Soroban
    // error carries no payload, so neither could say which address anyway.
    /// The sender or the recipient is frozen (item 12). Determine which from
    /// `is_frozen`.
    AddressFrozen = 302,
    // Mirrors `ERC7943InsufficientUnfrozenBalance`; OpenZeppelin's
    // `InsufficientFreeTokens`.
    /// The account's **active** (unfrozen) balance is below the amount
    /// requested (items 38-39).
    InsufficientActiveBalance = 303,
    // 308 and 309 are OpenZeppelin's `OnchainIdNotSet` and `VersionNotSet`,
    // which this token does not raise.
    // OpenZeppelin's `BatchSizeMismatch`.
    /// A batch operation was given lists of differing lengths.
    InvalidBatch = 314,
    // OpenZeppelin's document extension's `DocumentNotFound` (ERC-1643).
    /// No document with that name.
    DocumentNotFound = 380,

    // -----------------------------------------------------------------------
    // Deactivation (4xx)
    // -----------------------------------------------------------------------
    // 400 and 401 are unused: pausing carries OpenZeppelin's numbers, below.
    /// The contract is deactivated (item 9). Permanent and irreversible.
    Deactivated = 402,
    /// The contract is already deactivated.
    AlreadyDeactivated = 403,

    // -----------------------------------------------------------------------
    // Enforcement the reference names separately (5xx). OpenZeppelin covers
    // 503 and 504 with its general 303 and 300; ours keep the reference's
    // distinction.
    // -----------------------------------------------------------------------
    // 500-502 are unused: those conditions carry OpenZeppelin's numbers,
    // above.
    /// Amount exceeds the account's frozen balance (item 38, unfreeze path).
    ExceedsFrozenBalance = 503,
    /// A partial freeze or a forced operation would exceed the account's
    /// balance. Standard only.
    ExceedsAvailableBalance = 504,
    // Light only. The reference's Light is identical:
    // `require(EnforcementModule.isFrozen(account), CMTAT_BurnEnforcement_AddressIsNotFrozen())`
    // The reference's Standard cancels through `forcedTransfer`, which
    // has no such check, and so does ours (D-68).
    /// On Light, `forced_burn` requires the target to be frozen.
    AddressIsNotFrozen = 505,
    // See `reference-divergence.md` D-2. The move would be a no-op, but the
    // unfreeze that precedes it would still release the frozen tokens —
    // rejected rather than allowed silently.
    /// `forced_transfer` was called with `from == to`.
    SelfTransferNotAllowed = 506,
    // The rationale is the equivalency criteria's "Self-Burn" section: issuer-only
    // cancellation "reflects legal requirements in several jurisdictions", and
    // an implementation MAY offer self-burn where its legal or business context
    // allows (divergence D-14).
    /// Self-burn is not permitted.
    ///
    /// This security is cancelled by its issuer or an address the issuer
    /// authorised, not by its holder. A holder who wants to exit transfers the
    /// tokens, or asks the issuer to cancel them.
    ///
    /// An issuer whose legal context permits holder cancellation grants the
    /// holder the `burner_self` role, or deploys with `allow_self_burn`. Client
    /// tooling **must** render this explanation; a bare code does not meet the
    /// intent.
    SelfBurnNotPermitted = 507,
    // Mirrors the reference's
    // `CMTAT_ERC20EnforcementModule_ValueEqualCurrentFrozenTokens`
    // (`setFrozenTokens`).
    /// `set_frozen_tokens` was called with the account's current frozen
    /// amount (item 38) — a no-op, rejected rather than silently accepted.
    FrozenTokensUnchanged = 508,

    // -----------------------------------------------------------------------
    // Validation and rule engine (6xx)
    // -----------------------------------------------------------------------
    // The engine's own revert is more specific; this is the code the token
    // surfaces when it aggregates its guard chain and the engine's verdict.
    /// The rule engine rejected the operation (items 21-23).
    TransferRejectedByRuleEngine = 600,
    /// No rule engine is configured, and this operation requires one.
    RuleEngineNotSet = 601,
    // Mirrors the reference's `CMTAT_ValidationModule_SameValue`. The
    // redundant write itself is harmless; the point is the event —
    // `rule_engine_set` would report a compliance-policy change that never
    // happened.
    /// `set_rule_engine` was called with the engine already configured —
    /// including `None` when none is configured.
    RuleEngineUnchanged = 602,

    // -----------------------------------------------------------------------
    // Snapshot engine (7xx) — items 15-20 live in `snapshot-engine`.
    // The registry's own conditions are that contract's, in its 16000s band;
    // what is here is the *attachment*.
    /// This token already points at that snapshot engine.
    SnapshotEngineUnchanged = 711,
    // Ours, no reference counterpart. A token with no engine records nothing
    // and transfers happily, so detaching destroys entitlement evidence with no
    // visible symptom. `snapshot_engine.rs`'s header has the reasoning,
    // including why this is one-way rather than conditional on what the engine
    // currently holds.
    /// Once attached, a snapshot engine can be replaced but never removed.
    SnapshotEngineCannotBeDetached = 712,
    // Also ours. Checked at attach time because it is the only moment it is
    // cheap: an engine bound elsewhere authenticates against an address that
    // never calls it, so every balance change reverts.
    /// That engine is bound to a different token.
    SnapshotEngineBoundElsewhere = 713,

    // -----------------------------------------------------------------------
    // Debt, documents, attributes (8xx)
    // -----------------------------------------------------------------------
    // 800 is unused: a missing document carries OpenZeppelin's number, above.
    /// No document registry is attached to this token.
    DocumentRegistryNotSet = 802,
    /// The document registry is already set to that value.
    DocumentRegistryUnchanged = 803,
    /// No terms document has been set, so there is no name to preserve.
    /// Use `set_terms`, which takes one.
    TermsNotSet = 804,
    // Every string this raises for is written to **instance** storage, which
    // every entry point reads on every call — so an oversized one is a
    // permanent tax on the whole contract, not a one-off cost to the writer.
    // `document-registry`'s `UriTooLong` is the same guard on the same
    // reasoning (D-44); this is that standard applied to the token's own
    // attribute surface.
    /// A string argument is longer than `MAX_STRING_LEN` bytes.
    StringTooLong = 805,

    // -----------------------------------------------------------------------
    // OpenZeppelin pausable codes (1000-1001)
    // -----------------------------------------------------------------------
    // OpenZeppelin's `EnforcedPause`.
    /// The contract is paused (item 6).
    Paused = 1000,
    // OpenZeppelin's `ExpectedPause`.
    /// The contract is not paused, and this operation requires it to be.
    NotPaused = 1001,

    // -----------------------------------------------------------------------
    // OpenZeppelin access-control and role-transfer codes
    // -----------------------------------------------------------------------
    // Covers both authorisation paths: the role provider when one is
    // configured, the built-in admin and grants when none is.
    // OpenZeppelin's `Unauthorized`.
    /// The caller does not hold the required role, and is not the admin.
    Unauthorised = 2000,
    // After `renounce_admin` this is what every admin-gated call returns,
    // upgrade included.
    /// There is no admin: it was renounced. Admin-gated calls fail for good.
    AdminNotSet = 2001,
    /// No member at that index for the role.
    IndexOutOfBounds = 2002,
    /// The account does not hold the role.
    RoleNotHeld = 2007,
    /// An admin transfer is pending; the admin cannot renounce until it
    /// is cancelled or expires.
    TransferInProgress = 2009,
    /// No admin transfer is pending (or none for the named account).
    NoPendingTransfer = 2200,
    // OpenZeppelin's role-transfer `InvalidLiveUntilLedger`; renamed here
    // because the fungible error of that name is 102.
    /// An admin transfer offer's `live_until_ledger` is in the past or beyond
    /// the network's maximum ledger.
    InvalidTransferLiveUntilLedger = 2201,
    /// The account named does not match the pending admin transfer.
    InvalidPendingAccount = 2202,
    /// The pending admin transfer's `live_until_ledger` has passed.
    TransferExpired = 2203,
}
