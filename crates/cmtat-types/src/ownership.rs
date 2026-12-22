//! Ownership transfer and the role-provider swap, written once for the
//! companion contracts.
//!
//! `distribution-vault`, `document-registry`, `rule-engine` and
//! `snapshot-engine` each keep a built-in owner who can hand the contract over
//! in two steps and attach, replace or remove the role provider. The two
//! rules trim this surface away, and the token has OpenZeppelin's admin
//! handover instead (`cmtat-token/src/access.rs`). This module is the four
//! contracts' one state machine and one set of events.
//!
//! # Why a second trait rather than a larger `AuthStore`
//!
//! [`AuthStore`] is the authorisation check's view of storage, and it is capped
//! at single reads: it is the security boundary, and a boundary that
//! dispatches on data is one an auditor cannot read off the source. Ownership
//! transfer needs writes. [`OwnershipStore`] carries them, and the check never
//! sees it, so verifying the check means reading [`AuthStore`] alone.
//!
//! The storage keys stay each contract's own, as for [`AuthStore`]: a renamed
//! key orphans every entry already written.
//!
//! # The two steps
//!
//! `propose_owner` records a pending owner and a deadline, the ledger
//! `live_until_ledger`, and nothing changes until that address calls
//! `accept_ownership` on or before it. A mistyped proposal is replaced by the
//! next one, so a typo cannot strand the contract; it can also be withdrawn,
//! by proposing the same address with a deadline of `0`, and it lapses at its
//! deadline in any case. The deadline must lie between the current ledger and
//! the network's maximum (`max_live_until_ledger`).
//!
//! These semantics are OpenZeppelin's, as in the token's admin handover
//! (`cmtat-token/src/access.rs`): `transfer_role` and `accept_transfer` in
//! `packages/access/src/role_transfer/storage.rs` (MIT), v0.8.0 `ddc327e`.
//! Two differences, both the companions' own. The pending owner lives in
//! instance storage with the deadline beside it, rather than in a temporary
//! entry, because the deadline is checked explicitly on every accept either
//! way and the companions keep everything in instance storage. And
//! `accept_ownership` takes the caller as an argument, as every companion
//! entry point does, so a stranger is refused `NotPendingOwner` before the
//! deadline is looked at.
//!
//! `propose_owner` and
//! `set_role_provider` are owner-gated and ignore any role provider: they are
//! the powers that must survive a broken provider, and a provider able to
//! replace itself could lock the owner out. `accept_ownership` is authorised by
//! the pending owner alone.
//!
//! # Tests
//!
//! In the four consumers, as for [`crate::auth`]: this crate has no deployed
//! contract to run them against.

use soroban_sdk::{contractevent, Address, Env};

use crate::auth::{require_owner, AuthError, AuthStore};

/// What an ownership call can refuse for.
///
/// A plain Rust enum, like [`AuthError`]: it never crosses a contract boundary,
/// and each contract maps it onto its own numbered errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnershipError {
    /// The owner check refused, or no owner is recorded.
    Auth(AuthError),
    /// `accept_ownership` was called by an address that is not the pending
    /// owner, or with no transfer pending; or a withdrawal named an address
    /// with no open offer.
    NotPendingOwner,
    /// The pending owner's deadline has passed.
    TransferExpired,
    /// A proposal's `live_until_ledger` is before the current ledger or past
    /// the network's maximum.
    InvalidLiveUntilLedger,
}

impl From<AuthError> for OwnershipError {
    fn from(err: AuthError) -> Self {
        OwnershipError::Auth(err)
    }
}

/// The storage writes ownership transfer needs, beside the reads of
/// [`AuthStore`]. Implemented once per contract against its own instance keys.
///
/// The pending owner is stored with its deadline, `(address, live_until_ledger)`,
/// expired or not; [`open_offer`] is the reading that applies the deadline.
pub trait OwnershipStore: AuthStore {
    fn set_owner(e: &Env, owner: &Address);
    fn pending_owner(e: &Env) -> Option<(Address, u32)>;
    fn set_pending_owner(e: &Env, proposed: &Address, live_until_ledger: u32);
    fn clear_pending_owner(e: &Env);
    fn set_role_provider(e: &Env, provider: &Option<Address>);
}

// `["ownership_transfer_proposed", current_owner, proposed_owner]`, data
// `{ live_until_ledger }`. A withdrawal publishes it with `live_until_ledger`
// 0, as OpenZeppelin's `OwnershipTransfer` and the token's
// `AdminTransferInitiated` do.
/// Ownership offered to `proposed_owner` until `live_until_ledger`; 0 means
/// the offer was withdrawn.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OwnershipTransferProposed {
    #[topic]
    pub current_owner: Address,
    #[topic]
    pub proposed_owner: Address,
    pub live_until_ledger: u32,
}

/// `["ownership_transferred", previous_owner, new_owner]`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OwnershipTransferred {
    #[topic]
    pub previous_owner: Address,
    #[topic]
    pub new_owner: Address,
}

/// `["role_provider_set"]`, data `{ provider }`; `None` removes the provider.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RoleProviderSet {
    pub provider: Option<Address>,
}

/// The pending owner, while the offer is open. An expired offer reads as
/// absent.
pub fn open_offer<S: OwnershipStore>(e: &Env) -> Option<Address> {
    S::pending_owner(e)
        .filter(|(_, live_until)| e.ledger().sequence() <= *live_until)
        .map(|(address, _)| address)
}

/// Offer ownership to `proposed` until the ledger `live_until_ledger`. Owner
/// only. Replaces any earlier offer; nothing else changes until the proposed
/// address accepts. A `live_until_ledger` of 0 withdraws the open offer to
/// `proposed`.
pub fn propose_owner<S: OwnershipStore>(
    e: &Env,
    caller: &Address,
    proposed: &Address,
    live_until_ledger: u32,
) -> Result<(), OwnershipError> {
    require_owner::<S>(e, caller)?;
    if live_until_ledger == 0 {
        if open_offer::<S>(e).as_ref() != Some(proposed) {
            return Err(OwnershipError::NotPendingOwner);
        }
        S::clear_pending_owner(e);
    } else {
        if live_until_ledger < e.ledger().sequence()
            || live_until_ledger > e.ledger().max_live_until_ledger()
        {
            return Err(OwnershipError::InvalidLiveUntilLedger);
        }
        S::set_pending_owner(e, proposed, live_until_ledger);
    }
    OwnershipTransferProposed {
        current_owner: caller.clone(),
        proposed_owner: proposed.clone(),
        live_until_ledger,
    }
    .publish(e);
    Ok(())
}

/// Accept a pending transfer on or before its deadline. Authorised by the
/// pending owner alone.
pub fn accept_ownership<S: OwnershipStore>(
    e: &Env,
    caller: &Address,
) -> Result<(), OwnershipError> {
    caller.require_auth();
    let (pending, live_until) = S::pending_owner(e).ok_or(OwnershipError::NotPendingOwner)?;
    if pending != *caller {
        return Err(OwnershipError::NotPendingOwner);
    }
    if e.ledger().sequence() > live_until {
        return Err(OwnershipError::TransferExpired);
    }
    let previous = S::owner(e).ok_or(OwnershipError::Auth(AuthError::NotInitialised))?;
    S::set_owner(e, caller);
    S::clear_pending_owner(e);
    OwnershipTransferred { previous_owner: previous, new_owner: caller.clone() }.publish(e);
    Ok(())
}

/// Attach, replace or remove the role provider. Owner only.
pub fn set_role_provider<S: OwnershipStore>(
    e: &Env,
    caller: &Address,
    provider: Option<Address>,
) -> Result<(), OwnershipError> {
    require_owner::<S>(e, caller)?;
    S::set_role_provider(e, &provider);
    RoleProviderSet { provider }.publish(e);
    Ok(())
}
