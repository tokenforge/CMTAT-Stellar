//! Contract errors.
//!
//! Own numbering space — this is a separate deployable from `cmtat-token` and
//! does not draw from its error ranges.
//! Codes are permanent for the same reason as the token's: a Soroban error
//! crosses the wire as a number, so a code is part of the deployed interface —
//! never renumber, never reuse.
//!
//! | Range | Area |
//! | --- | --- |
//! | 111xx | Initialisation and ownership |
//! | 112xx | Authorisation |
//! | 113xx | Token binding |
//! | 114xx | Rule management |
//!
//!
//! **A Soroban contract error crosses a contract boundary as a bare number.**
//! It carries no contract identity, so when contract A calls contract B and B
//! rejects, the caller receives `Error(Contract, N)` and *A's* generated client
//! decodes `N` against *A's* error enum.
//!
//! Contracts sharing one numbering space would make that decode actively wrong
//! wherever calls cross: a `rule-engine` error could read as one of the token's
//! own errors on a path the token takes for **every transfer**.
//!
//! So each contract owns a thousands band from 11,000 up, and `cmtat-token`
//! keeps everything below 10,000 because it is the hub every caller decodes
//! against:
//!
//! | Contract | Band |
//! | --- | --- |
//! | `cmtat-token` | below 10,000, with OpenZeppelin's numbers where the meaning matches |
//! | `rule-engine` | 11000s |
//! | `rule-whitelist` | 12000s |
//! | `rule-conditional-transfer` | 13000s |
//! | `distribution-vault` | 14000s |
//! | `document-registry` | 15000s |
//! | `snapshot-engine` | 16000s |
//!
//! A code is part of the deployed interface: permanent once deployed,
//! never renumbered after that point, never reused.
//!

use soroban_sdk::contracterror;

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Error {
    // -----------------------------------------------------------------------
    // Initialisation and ownership (111xx)
    // -----------------------------------------------------------------------
    /// The constructor has already run.
    AlreadyInitialised = 11100,
    /// A value was read before the constructor wrote it.
    NotInitialised = 11101,

    // -----------------------------------------------------------------------
    // Authorisation (112xx)
    // -----------------------------------------------------------------------
    /// The caller does not hold the required role, and is not the owner.
    Unauthorised = 11200,
    /// The caller is not the pending owner, or no transfer is pending.
    NotPendingOwner = 11201,
    /// The offer of ownership expired before it was accepted.
    TransferExpired = 11202,
    /// `live_until_ledger` is before the current ledger or past the
    /// network's maximum.
    InvalidLiveUntilLedger = 11203,

    // -----------------------------------------------------------------------
    // Token binding (113xx)
    // -----------------------------------------------------------------------
    // The gate views raise this for an unbound token rather than answering
    // `false` — see `hooks.rs`'s module doc: `false` is equally fail-closed
    // but tells the caller a policy rule refused them, when the truth is that
    // this engine does not serve that token.
    /// The token is not bound to this engine. Raised by the notify hooks
    /// (`transferred`/`created`/`destroyed`), by `unbind_token`, and by the
    /// gate views (`can_*`).
    TokenNotBound = 11300,
    /// `bind_token` was called for a token already bound.
    TokenAlreadyBound = 11301,

    // -----------------------------------------------------------------------
    // Rule management (114xx)
    // -----------------------------------------------------------------------
    // Mirrors the reference's `EnumerableSet`-backed `_rules`, which rejects
    // duplicates on insert.
    /// `add_rule` or `set_rules` named a rule already registered.
    RuleAlreadyExists = 11400,
    /// `remove_rule` named a rule that is not registered.
    RuleNotFound = 11401,
    /// The rule list would exceed the configured cap.
    MaxRulesExceeded = 11402,
    // A zero cap would make every future `add_rule` unreachable, so it is
    // rejected outright rather than accepted as a de-facto "no rules
    // allowed" setting.
    /// `set_max_rules` was called with `max == 0`.
    MaxRulesZeroNotAllowed = 11403,
    /// `set_max_rules` was given a cap below the current rule count. Rejected
    /// rather than silently truncating the list.
    MaxRulesBelowCurrentCount = 11404,
    // Matches the reference's `RuleEngine_RulesManagementModule_ArrayIsEmpty`.
    /// `set_rules` was called with an empty vector. `clear_rules` is the
    /// explicit way to empty the list.
    EmptyRuleList = 11405,
    // The nearest safe analogue of the reference's
    // `RuleEngine_RuleInvalidInterface`, and deliberately weaker — see
    // `registry::require_deployed_contract` and D-34. It is **not** an
    // interface check: any deployed Wasm contract passes.
    /// The candidate rule is not a deployed Wasm contract — an account
    /// (`G...`), a Stellar Asset Contract, or an address with nothing
    /// deployed at it.
    RuleNotAContract = 11406,
}
