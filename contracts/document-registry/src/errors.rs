//! Contract errors.
//!
//! Own numbering space, in a band no other contract here uses — and that
//! second part is load-bearing rather than tidy.
//!
//! # Why 15xxx and not 1xx
//!
//! **A Soroban contract error crosses a contract boundary as a bare number.**
//! It carries no contract identity, so when the token forwards a call here and
//! this contract rejects it, the caller receives `Error(Contract, N)` and the
//! *token's* generated client decodes `N` against the *token's* error enum.
//!
//! Numbered from 100, an error here could sit on one of the token's numbers —
//! a 300 would be the token's `InsufficientBalance` — and a rejected document
//! would reach the caller as a balance error on a call that moved no tokens.
//!
//! So the band is disjoint from `cmtat-token`'s, which owns everything below
//! 10,000.
//! Nothing here can be mistaken for a token error. Every satellite owns a
//! band:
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
//! Codes are permanent once deployed: a code is part of the deployed
//! interface — never renumber after that point, never reuse.
//!
//! | Range | Area |
//! | --- | --- |
//! | 150xx | Initialisation |
//! | 151xx | Authorisation and ownership |
//! | 152xx | Documents |

use soroban_sdk::contracterror;

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Error {
    // -----------------------------------------------------------------------
    // Initialisation (150xx)
    // -----------------------------------------------------------------------
    /// The constructor has already run.
    AlreadyInitialised = 15000,
    // Reachable only if the contract is invoked without construction, which
    // `__constructor` makes impossible for a normally deployed instance.
    /// A value was read before the constructor ran.
    NotInitialised = 15001,

    // -----------------------------------------------------------------------
    // Authorisation and ownership (151xx)
    // -----------------------------------------------------------------------
    // Covers both authorisation paths: the role provider when one is
    // configured, the built-in owner when none is.
    /// The caller does not hold the required role and is not the owner.
    /// `DOCUMENT` to set or remove a document, `ADMIN` for the document cap,
    /// owner for ownership transfer and the role-provider swap.
    Unauthorised = 15100,
    /// `accept_ownership` was called by an account with no pending proposal
    /// in its name.
    NotPendingOwner = 15101,
    /// The offer of ownership expired before it was accepted.
    TransferExpired = 15102,
    /// `live_until_ledger` is before the current ledger or past the
    /// network's maximum.
    InvalidLiveUntilLedger = 15103,

    // -----------------------------------------------------------------------
    // Documents (152xx)
    // -----------------------------------------------------------------------
    // The reference's `ERC1643MissingDocument`. Note the asymmetry, which is
    // the reference's and is deliberate on both sides: *removing* an
    // unregistered document is an error, *reading* one is not — `get_document`
    // returns `None`.
    /// No document is registered under that name.
    DocumentNotFound = 15200,
    // The reference's `ERC1643InvalidName`. Soroban's `BytesN<32>` has an
    // all-zero value and it is constructible, unlike `Address` — so unlike the
    // zero-address cases skipped throughout the ported suites, this one ports.
    /// The all-zero name is not a valid document name.
    InvalidDocumentName = 15201,
    /// The registry already holds `max_documents` documents.
    TooManyDocuments = 15202,
    /// A cap of zero would disable the registry rather than bound it.
    MaxDocumentsZeroNotAllowed = 15203,
    /// The requested cap is below the number of documents already registered.
    MaxDocumentsBelowCurrentCount = 15204,
    /// The requested cap is above `MAX_DOCUMENTS_CEILING`, beyond which
    /// `all_documents` could not be read inside one transaction's footprint.
    MaxDocumentsAboveCeiling = 15205,
    /// The document URI is longer than `MAX_URI_LEN`.
    UriTooLong = 15206,
}
