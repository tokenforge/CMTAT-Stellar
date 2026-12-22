//! Error codes — the 16000s band.
//!
//! Own numbering space, in a band no other contract here uses, for the reason
//! `document-registry/src/errors.rs` sets out at length: a Soroban contract
//! error crosses a boundary as a bare number carrying no contract identity, so
//! a caller decoding an engine error against the *token's* enum would name the
//! wrong condition confidently (divergence D-50).
//!
//! That hazard is sharper here than anywhere else in this repository. This
//! engine sits on the token's **write path** — every transfer, mint and burn
//! calls it — so a mis-decoded error surfaces during ordinary token operation
//! rather than in a rarely-used administrative call.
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
//! | 16000s | lifecycle |
//! | 16100s | authorisation |
//! | 16200s | the registry (items 15-17) |
//! | 16300s | reads (items 19-20) |
//! | 16400s | the pending cap |

use soroban_sdk::contracterror;

/// Why an engine call was rejected.
#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Error {
    /// The engine has already been constructed.
    AlreadyInitialised = 16000,
    /// The engine has not been constructed.
    NotInitialised = 16001,

    /// The caller does not hold the required role.
    Unauthorised = 16100,
    /// The caller is not the address a transfer of ownership was proposed to.
    NotPendingOwner = 16101,
    /// The offer of ownership expired before it was accepted.
    TransferExpired = 16103,
    /// `live_until_ledger` is before the current ledger or past the
    /// network's maximum.
    InvalidLiveUntilLedger = 16104,
    // The bound-token check is `require_auth`, which fails with a *host* auth
    // error, so it has no contract code.
    /// The time given is not in the future.
    SnapshotTimeInPast = 16200,
    /// A snapshot is already scheduled at that time.
    SnapshotAlreadyExists = 16201,
    /// The time given would place this snapshot before an earlier one.
    SnapshotTimeNotOrdered = 16202,
    /// No snapshot is scheduled.
    NoSnapshotScheduled = 16203,
    /// No snapshot is scheduled at that time.
    SnapshotNotFound = 16204,
    /// That snapshot time has already passed, so it can no longer be
    /// rescheduled or unscheduled.
    SnapshotNotUnschedulable = 16205,

    /// The pending queue is full.
    TooManyPendingSnapshots = 16400,
    /// A cap of zero would disable scheduling rather than bound it.
    MaxPendingSnapshotsZeroNotAllowed = 16401,
    /// The cap given is below the number of snapshots already pending.
    MaxPendingSnapshotsBelowCurrentCount = 16402,
    /// The cap given is above the measured ceiling.
    MaxPendingSnapshotsAboveCeiling = 16403,
}
