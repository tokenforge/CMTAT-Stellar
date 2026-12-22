//! Contract errors.
//!
//! Own numbering space — this is a separate deployable from `cmtat-token` and
//! `rule-engine` and does not draw from either's error range. Codes are
//! permanent for the same reason as the token's: a Soroban error crosses the
//! wire as a number, so a code is part of the deployed interface — never
//! renumber, never reuse.
//!
//! | Range | Area |
//! | --- | --- |
//! | 141xx | Initialisation and ownership |
//! | 142xx | Authorisation |
//! | 143xx | Distribution create/fund |
//! | 144xx | Eligibility and claim |
//! | 145xx | Schedules |
//! | 146xx | Pause |
//! | 147xx | Terminal states |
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
    // Initialisation and ownership (141xx)
    // -----------------------------------------------------------------------
    /// The constructor has already run.
    AlreadyInitialised = 14100,
    /// A value was read before the constructor wrote it.
    NotInitialised = 14101,

    // -----------------------------------------------------------------------
    // Authorisation (142xx)
    // -----------------------------------------------------------------------
    /// The caller does not hold the required role, and is not the owner.
    Unauthorised = 14200,
    /// The caller is not the pending owner, or no transfer is pending.
    NotPendingOwner = 14201,
    /// The offer of ownership expired before it was accepted.
    TransferExpired = 14202,
    /// `live_until_ledger` is before the current ledger or past the
    /// network's maximum.
    InvalidLiveUntilLedger = 14203,

    // -----------------------------------------------------------------------
    // Distribution create/fund (143xx)
    // -----------------------------------------------------------------------
    /// No distribution is stored under the given id.
    DistributionNotFound = 14300,
    /// `amount` was zero or negative.
    InvalidAmount = 14301,
    /// `snapshot_time` does not name a scheduled snapshot on the CMTAT token —
    /// created or still pending.
    SnapshotNotScheduled = 14302,
    /// `claim_deadline` was at or before `snapshot_time`.
    ClaimDeadlineBeforeSnapshot = 14303,
    /// `deposit` was called for a distribution already in state `Funded` or
    /// later.
    AlreadyFunded = 14304,
    // Separate from `ClaimDeadlineBeforeSnapshot`, not folded into it, on this
    // file's own "an error naming the wrong quantity sends whoever is debugging
    // to the wrong field" rule: the two orderings are independent, and only one
    // of them mentions the clock. A caller told "before the snapshot" about a
    // deadline that is *after* its snapshot would go and check the snapshot.
    /// `claim_deadline` is at or before the current ledger time.
    ClaimDeadlineInPast = 14305,
    /// Less of the settlement token reached the vault than the distribution
    /// declares. The asset skims transfers; it cannot fund this distribution.
    DepositUnderFunded = 14306,

    // -----------------------------------------------------------------------
    // Eligibility and claim (144xx)
    // -----------------------------------------------------------------------
    /// `open_claims` found no supply at the distribution's snapshot.
    NoSnapshotSupply = 14400,
    /// A checked arithmetic operation would have overflowed or underflowed.
    AmountOverflow = 14401,
    /// `set_eligibility` tried to exclude an account already excluded.
    AlreadyIneligible = 14402,
    /// `set_eligibility` tried to re-admit an account not excluded.
    NotIneligible = 14403,
    /// `open_claims` was called before the distribution's snapshot time has
    /// passed. Distinct from [`Error::SnapshotNotScheduled`] so an operator
    /// can tell "it hasn't happened yet" from "it was cancelled".
    SnapshotNotYetCreated = 14405,
    /// `open_claims` was called for a distribution not yet in state `Funded`.
    NotFunded = 14406,
    /// `open_claims` was called for a distribution already in state `Open`.
    AlreadyOpen = 14407,
    /// `claim` or a push was called before `open_claims`.
    ClaimsNotOpen = 14408,
    /// `claim` was called by a holder who has already claimed against this
    /// distribution.
    AlreadyClaimed = 14409,
    /// `claim` was called by a holder flagged ineligible.
    NotEligible = 14410,
    /// `claim` was called by a holder with no balance at the snapshot.
    NoSnapshotBalance = 14411,
    /// `claim` was called after the distribution's `claim_deadline`.
    ClaimWindowClosed = 14412,
    /// `reclaim` was called before the distribution's `claim_deadline` has
    /// passed, or the distribution has no deadline at all.
    ClaimWindowOpen = 14413,
    // **A backstop, not a business rule, and it should be unreachable.**
    // Entitlements are pro-rata over the fixed `snapshot_supply`, so the
    // claims of a distribution sum to at most its `amount` — integer division
    // leaves a residue below, never above. Reaching this means the snapshot
    // balances the vault read do not sum to the supply it divided by, and the
    // only known way that happens is a snapshot engine that has stopped being
    // told about transfers (see `claim.rs`'s `require_current_engine`).
    //
    // It is here because the failure it bounds is not "one distribution pays
    // too much": every distribution shares one settlement-token balance, so an
    // unbounded overpayment walks straight into other distributions' deposits.
    // Without it, six claims against a 300-unit distribution take
    // the vault to zero and leave a fully funded second distribution with
    // nothing.
    /// A claim would take this distribution past its own `amount`. Refused:
    /// the settlement balance is shared with every other distribution, and
    /// paying past `amount` spends theirs.
    DistributionExhausted = 14418,
    // **This is what stops V-1; `DistributionExhausted` above only bounds its
    // blast radius.** The vault's engine is set at construction and has no
    // setter, while the token's `set_snapshot_engine` may replace its engine —
    // sanctioned, and the documented escape from an unreachable one (D-53).
    // After such a replacement the vault reads an engine nothing updates, and
    // an engine with no entries answers every balance query with the holder's
    // *live* balance.
    //
    // ⚠ **Do not prescribe re-pointing here.** The guard is
    // a point-in-time round trip, not evidence of continuous binding.
    // `set_engine` refuses only `current == new`, so E1 -> E2 -> E1 is ordinary
    // administration — and afterwards the round trip passes while E1 received
    // no `operate_on_transfer` for the whole of E2's tenure. Every account that
    // moved in that window has no entry and resolves to its live balance: V-1
    // again, with the guard green. See SN-14.
    /// The snapshot engine this vault was built against was not continuously
    /// this token's engine across the record date, so its balances would be
    /// live figures rather than historical ones. Let the claim window lapse and
    /// `reclaim`, or pay from a vault bound to the token's current engine.
    /// Re-pointing the token back at this engine does **not** clear it: every
    /// attachment restamps, and the stamp must predate the record date.
    SnapshotEngineNotCurrent = 14419,
    // **S-4.** Without `set_claim_deadline`, a distribution created with
    // `claim_deadline: None` and then opened could never be reclaimed:
    // `window_closed` is `false` for `None` forever, and `reclaim`'s emergency
    // rescue only fires for `Funded`. Every unclaimed unit — including the
    // floor residue, which is left on almost every distribution — would be
    // locked in the vault permanently.
    //
    // There is no minimum claim notice: neither authority asks for one — the
    // specification has no concept of a claim window, and `CMTA/IncomeVault`
    // leaves the length to its operator.
    /// This distribution already has a `claim_deadline`. It may be added where
    /// there is none, never changed — shortening one would retract a window
    /// holders were already promised.
    ClaimDeadlineAlreadySet = 14420,
    // Distinct from a skipped holder because the remedy is on the issuer's
    // side, not the holder's, and every holder in the batch would otherwise be
    // named as the cause. See `vault_cannot_pay` in `claim.rs`.
    /// `distribute_best_effort` failed because the vault itself cannot pay: its
    /// settlement balance is short of what a holder is owed, or the settlement
    /// asset's issuer has revoked the vault's authorization. No holder is at
    /// fault.
    VaultCannotPay = 14422,
    // A named error where `claim` and `distribute` hit an untyped trap on the
    // same token, because only the best-effort path inspects the result. See
    // SN-20.
    /// `distribute_best_effort` failed because the settlement token's
    /// `transfer` returned a value, which SEP-41's does not; whether money
    /// moved cannot be told from it.
    TransferReturnedValue = 14423,

    // -----------------------------------------------------------------------
    // Schedules (145xx)
    // -----------------------------------------------------------------------
    /// `schedule_distributions` was called with an empty `payments` batch.
    EmptyPaymentSchedule = 14500,
    /// No schedule is stored under the given id.
    ScheduleNotFound = 14502,
    /// `deposit` or `open_claims` was called for a distribution cancelled by
    /// `unschedule_distributions`. Terminal — distinct from
    /// [`Error::NotFunded`] and [`Error::AlreadyFunded`] so an operator can
    /// tell a cancelled member from one merely awaiting its deposit.
    DistributionCancelled = 14503,
    // A zero period yields `deadline == snapshot_time` for every member, which
    // `create_preauthorised` then rejects as `ClaimDeadlineBeforeSnapshot` —
    // failing the whole batch with an error naming a field the caller never
    // passed. Caught up front instead, so the message names the argument that
    // is actually wrong.
    /// `schedule_distributions` was given `Some(0)` as the claim period. Use
    /// `None` for no deadline; a zero-length claim window is not a deadline,
    /// it is a distribution nobody can ever claim from.
    ClaimPeriodZero = 14504,
    // Distinct from `AmountOverflow` on the same reasoning as
    // `DistributionCancelled` is distinct from `NotFunded`: an error naming the
    // wrong quantity sends whoever is debugging to the wrong field.
    // `AmountOverflow` reads as money; this is a `u64` clock.
    /// `snapshot_time + claim_period` overflowed `u64` in
    /// `schedule_distributions`.
    ClaimDeadlineOverflow = 14505,

    // -----------------------------------------------------------------------
    // Pause (146xx)
    // -----------------------------------------------------------------------
    // Same names as `cmtat-token`'s `Paused` / `NotPaused`, deliberately: an
    // issuer operating both should not learn two vocabularies for one idea.
    // The numbers differ because error codes are permanent per contract and
    // must never be unified across them.
    /// An outflow was attempted while the vault is paused, or `pause` was
    /// called on an already-paused vault.
    Paused = 14600,
    /// `unpause` was called on a vault that is not paused.
    NotPaused = 14601,

    // -----------------------------------------------------------------------
    // Terminal states (147xx)
    // -----------------------------------------------------------------------
    /// The distribution's remainder has already been swept by `reclaim`.
    /// Terminal — distinct from [`Error::DistributionCancelled`] because the
    /// two describe different histories and an operator acts on them
    /// differently.
    AlreadyReclaimed = 14700,
}
