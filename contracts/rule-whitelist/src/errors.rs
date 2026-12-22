//! Contract errors.
//!
//! Own numbering space — this is a separate deployable from `cmtat-token` and
//! `rule-engine`; codes are permanent for the same reason as both: a Soroban
//! error crosses the wire as a number, so a code is part of the deployed
//! interface — never renumber, never reuse.
//!
//! | Range | Area |
//! | --- | --- |
//! | 121xx | Initialisation |
//! | 122xx | Authorisation |
//!
//!
//! **A Soroban contract error crosses a contract boundary as a bare number.**
//! It carries no contract identity, so when contract A calls contract B and B
//! rejects, the caller receives `Error(Contract, N)` and *A's* generated client
//! decodes `N` against *A's* error enum.
//!
//! Contracts sharing one numbering space would make that decode actively wrong
//! wherever calls cross — numbered from 300, a `rule-engine` error would read
//! as the token's `InsufficientBalance` on a path the token takes for **every
//! transfer**.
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
    // Initialisation (121xx)
    // -----------------------------------------------------------------------
    /// The constructor has already run.
    AlreadyInitialised = 12100,
    // Reachable only if the contract is invoked without construction, which
    // `__constructor` makes impossible for a normally deployed instance.
    /// A value was read before the constructor ran.
    NotInitialised = 12101,

    // -----------------------------------------------------------------------
    // Authorisation (122xx)
    // -----------------------------------------------------------------------
    // Covers both authorisation paths: the role provider when one is
    // configured, the built-in owner when none is (mirrored from
    // `rule-engine/src/auth.rs`).
    /// The caller does not hold the required role and is not the owner.
    /// `WHITELIST_ADD` to add, `WHITELIST_REMOVE` to remove, `ADMIN` for the
    /// mint/burn flags, `COMPLIANCE_MANAGER` to bind the executor, `ADMIN` to
    /// unbind it.
    Unauthorised = 12200,
    // Single-target binding, not a set — see
    // [`crate::storage::InstanceKey::Executor`].
    /// `bind_executor` was called while an executor is already bound.
    ExecutorAlreadyBound = 12201,
    /// A notify hook (`transferred`/`created`/`destroyed`) was called with no
    /// executor bound, or `unbind_executor` was called with none to unbind.
    ExecutorNotSet = 12202,
}
