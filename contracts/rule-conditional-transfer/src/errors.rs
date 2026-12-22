//! Contract errors.
//!
//! Own numbering space — this is a separate deployable from `cmtat-token`,
//! `rule-engine` and `rule-whitelist`; codes are permanent for the same
//! reason as all three: a Soroban error crosses the wire as a number, so a
//! code is part of the deployed interface — never renumber, never reuse.
//!
//! | Range | Area |
//! | --- | --- |
//! | 131xx | Initialisation |
//! | 132xx | Authorisation |
//! | 133xx | Transfer requests (items 21-22) |
//!
//!
//! **A Soroban contract error crosses a contract boundary as a bare number.**
//! It carries no contract identity, so when contract A calls contract B and B
//! rejects, the caller receives `Error(Contract, N)` and *A's* generated client
//! decodes `N` against *A's* error enum.
//!
//! Contracts sharing one numbering space would make that decode actively wrong
//! wherever calls cross — a `rule-engine` error in the token's range would read
//! as a token error on a path the token takes for **every transfer**.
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
    // Initialisation (131xx)
    // -----------------------------------------------------------------------
    /// The constructor has already run.
    AlreadyInitialised = 13100,
    // Reachable only if the contract is invoked without construction, which
    // `__constructor` makes impossible for a normally deployed instance.
    /// A value was read before the constructor wrote it.
    NotInitialised = 13101,

    // -----------------------------------------------------------------------
    // Authorisation (132xx)
    // -----------------------------------------------------------------------
    // Covers both authorisation paths: the role provider when one is
    // configured, the built-in owner when none is (mirrored from
    // `rule-engine/src/auth.rs`).
    /// The caller does not hold `roles::CONDITIONAL_TRANSFER_OPERATOR` (or,
    /// for `bind_executor`, `roles::COMPLIANCE_MANAGER`; for
    /// `unbind_executor`, `roles::ADMIN`), and is not the owner. Returned by `approve_transfer`,
    /// `cancel_transfer_approval`, `reset_approval`, `approve_request`,
    /// `reject_request`, `bind_executor` and `unbind_executor` — never by `request_transfer`,
    /// which has no role check.
    Unauthorised = 13200,
    // Single-target binding, not a set — see
    // [`crate::storage::InstanceKey::Executor`].
    /// `bind_executor` was called while an executor is already bound.
    ExecutorAlreadyBound = 13201,
    /// A notify hook (`transferred`/`created`/`destroyed`) was called with no
    /// executor bound, or `unbind_executor` was called with none to unbind.
    ExecutorNotSet = 13202,

    // -----------------------------------------------------------------------
    // Transfer requests (133xx)
    // -----------------------------------------------------------------------
    /// The amount is not one this entry point accepts.
    ///
    /// `request_transfer` rejects zero and negative alike — a holder has
    /// nothing to ask approval for. `approve_transfer` and `reset_approval`
    /// reject only **negative**: zero is a valid, meaningful approval there,
    /// and `reset_approval` is how such an entry is cleared, since
    /// `transferred` no-ops at zero and can never consume it
    /// (`reference-divergence.md` D-36).
    InvalidAmount = 13300,
    /// `approve_request`/`reject_request`/`request` named an id this contract
    /// has no record of.
    RequestNotFound = 13301,
    /// `approve_request`/`reject_request` named a request that has already
    /// been decided (approved or rejected) — a decision is final, there is
    /// no re-approval or re-rejection.
    RequestNotPending = 13302,
    // Mirrors the reference's
    // `RuleConditionalTransferLightMultiToken_TransferApprovalNotFound`.
    /// `cancel_transfer_approval` named a `(token, from, to, amount)` tuple
    /// with no outstanding approval to cancel.
    ApprovalNotFound = 13303,
}
