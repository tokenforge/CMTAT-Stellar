//! The guards. One named validator per operation.
//!
//! This file is the security boundary. It is meant to be read top to bottom by
//! someone who wants to know what a transfer checks, so keep it literal: no
//! indirection, no data-driven dispatch, no cleverness.
//!
//! # Why named functions rather than the reference's shape
//!
//! CMTAT Solidity ships **two** bases with different guard architectures.
//! `CMTATBaseCore` (Light) hardcodes four named guards across six entry points.
//! `CMTATBaseCommon` (Standard) has one `virtual` hook, `_checkTransferred`,
//! whose body is only the active-balance check, with pause, freeze,
//! deactivation and the rule engine layered by modules that `override` it and
//! dispatch to the parent **by explicit name**:
//!
//! ```solidity
//! // 3_CMTATBaseRuleEngine.sol
//! function _checkTransferred(address spender, address from, address to, uint256 value)
//!     internal virtual override(CMTATBaseCommon) {
//!     CMTATBaseCommon._checkTransferred(spender, from, to, value);
//!     ValidationModuleRuleEngine._transferred(spender, from, to, value);
//! }
//! ```
//!
//! Rust has no implementation inheritance and nothing to dispatch to, so
//! Standard's mechanism has no equivalent, and Light's hardcodes composition.
//! We take the semantics from the reference and the shape from Soroban:
//! OpenZeppelin's `rwa/storage.rs` uses one named validator as soon as an
//! operation has several checks, and every CMTAT operation has several
//! (divergence D-1).
//!
//! Attribute macros are reserved for a genuinely single, unconditional,
//! parameterless check. They are not the composition mechanism here.
//!
//! # Static pipeline, runtime behaviours
//!
//! Which guards apply to which operation is **static** and lives as code below.
//! Whether a spec-delegated behaviour is enabled is **runtime** and appears as
//! a branch *inside* the relevant validator, reading [`TokenConfig`]. Configure
//! behaviours, never the pipeline. There is no stored list of guard ids per
//! operation: that would make the security boundary mutable state and leave an
//! auditor unable to tell from the source what runs on a transfer.
//!
//! # Check order is behaviour, not style
//!
//! The order decides *which* error a rejected operation returns, and both the
//! conformance suite and the ported reference suite assert error identity. The
//! order below follows the Standard chain, where a transfer resolves as:
//!
//! 1. `CMTATBaseCommon._checkTransferred` -> `_checkActiveBalanceAndRevert(from, value)`
//! 2. `ValidationModuleRuleEngine._transferred` ->
//!    `_canTransferGenericByModuleAndRevert(spender, from, to)`, which for a
//!    standard transfer is `_requireNotPaused()` then frozen(spender),
//!    frozen(from), frozen(to)
//! 3. the rule engine's `transferred`, which reverts if any rule rejects
//!
//! So the active-balance check runs **before** pause — which is easy to assume
//! backwards — and the frozen checks run in spender, from, to order.
//!
//! **One deliberate addition:** a transfer here also checks deactivation. The
//! reference does not, and says why: "We don't check the deactivate status
//! because the contract will be in the pause state if deactivated. This removes
//! a supplementary check and reduces runtime gas cost." That holds because
//! `deactivateContract()` requires the contract to be paused first — a
//! precondition we adopt too (divergence D-6).
//!
//! **The check stays regardless.**
//! Note where the reference's shortcut actually applies: only to standard
//! transfer and approve. `_canMintByModuleAndRevert` and
//! `_canBurnByModuleAndRevert` call `_requireNotDeactivated()` outright and
//! never consult the pause at all — so `validate_mint` and `validate_burn`
//! below are faithful, not additions. On transfer and approve the check is
//! redundant under the precondition and is kept as defence in depth: one
//! storage read, in exchange for a validator that states its own preconditions
//! instead of depending on an invariant established in `deactivate_contract`.
//! The visible consequence is that a deactivated contract rejects transfers
//! with `Deactivated` rather than `Paused`. **Do not remove this as
//! duplication.**

use soroban_sdk::{Address, Env};

use cmtat_types::{roles, AccountSnapshot, ComplianceHook, TransferKind};

use crate::config::TokenConfig;
use crate::errors::Error;
use crate::storage::{get_instance, InstanceKey};
use crate::{auth, enforcement, rule_engine, state};

fn config(e: &Env) -> TokenConfig {
    get_instance(e, &InstanceKey::Config).unwrap_or_else(TokenConfig::reference_default)
}

// ---------------------------------------------------------------------------
// Individual checks
// ---------------------------------------------------------------------------
// Small, single-purpose, and named after what they require. A validator reads
// as its own checklist.

pub fn require_non_negative(amount: i128) -> Result<(), Error> {
    if amount < 0 {
        return Err(Error::NegativeAmount);
    }
    Ok(())
}

pub fn require_not_paused(e: &Env) -> Result<(), Error> {
    if state::is_paused(e) {
        return Err(Error::Paused);
    }
    Ok(())
}

pub fn require_not_deactivated(e: &Env) -> Result<(), Error> {
    if state::is_deactivated(e) {
        return Err(Error::Deactivated);
    }
    Ok(())
}

/// The address must not be frozen for **sending**.
pub fn require_can_send(e: &Env, account: &Address) -> Result<(), Error> {
    if enforcement::is_frozen(e, account) {
        return Err(Error::AddressFrozen);
    }
    Ok(())
}

/// The address must not be frozen for **receiving**. The same error as for
/// sending: OpenZeppelin's RWA token has one.
pub fn require_can_receive(e: &Env, account: &Address) -> Result<(), Error> {
    if enforcement::is_frozen(e, account) {
        return Err(Error::AddressFrozen);
    }
    Ok(())
}

/// The account must hold enough **unfrozen** balance. Items 38-39.
///
/// Uses the pre-operation snapshot rather than re-reading storage, so the
/// validator judges the same state the caller had and the rule engine will see.
///
/// Two details taken from the reference's `_checkActiveBalance`: a zero value
/// always passes, even when `frozen >= balance`; and where `frozen == 0` there
/// is no active-balance check at all — an insufficient *total* balance is
/// caught later by the balance arithmetic, with its own error.
pub fn require_sufficient_active_balance(
    from: &AccountSnapshot,
    amount: i128,
) -> Result<(), Error> {
    if amount == 0 || from.frozen == 0 {
        return Ok(());
    }
    if from.free() < amount {
        return Err(Error::InsufficientActiveBalance);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Validators — one per operation
// ---------------------------------------------------------------------------

/// Guards for a holder transfer, a delegated transfer, and the forced path.
///
/// For a delegated transfer the spender comes from `TransferKind::Delegated`,
/// matching the reference's `_checkTransferred(spender, from, to, value)`, where
/// the spender is checked **separately** from sender and recipient.
///
/// # Forced transfers pass through, they do not bypass
///
/// With [`TransferKind::Forced`] every token-side check is skipped — the
/// reference's `_forcedTransfer` moves tokens through the ERC-20 primitive
/// directly, "without the pause/deactivation validation applied to holder
/// transfers and standard issuance", and it does not consult freeze state
/// because releasing frozen tokens is precisely its job. But the rule engine is
/// still notified, carrying the kind, so stateful rules stay in step. A literal
/// bypass would desynchronise them (divergence D-8).
///
/// This is **not** configurable. Item 6 delegates pause behaviour for "token
/// creation and deletion operations"; a forced enforcement transfer is neither,
/// and a configuration in which the issuer could block a court-ordered transfer
/// by pausing the contract would defeat the purpose of item 37.
///
/// The caller still owes two things on the forced path that live with the
/// operation rather than here: rejecting `from == to`, and the frozen-accounting
/// adjustment (`_unfreezeTokens`) before anything moves.
pub fn validate_transfer(
    e: &Env,
    from: &AccountSnapshot,
    to: &AccountSnapshot,
    amount: i128,
    kind: &TransferKind,
) -> Result<(), Error> {
    check_transfer(e, from, to, amount, kind)?;
    rule_engine::notify(e, &ComplianceHook::Transferred, Some(from), Some(to), amount, kind);
    Ok(())
}

/// Everything [`validate_transfer`] checks, without the notify.
///
/// Split out so the read-only pre-flight surface ([`crate::preflight`]) can ask
/// "would this be permitted?" against the **identical** guard chain.
///
/// The split is not cosmetic and the direction matters. A view that called
/// `validate_transfer` would run `rule_engine::notify`, which is a
/// state-mutating cross-contract call into every registered rule — asking a
/// question would advance a conditional-transfer rule's approval count. And a
/// pre-flight that reimplemented the chain instead would be a second copy of
/// the security boundary, free to drift from the one that actually enforces.
/// One body, two callers, is the only shape with neither failure.
pub fn check_transfer(
    e: &Env,
    from: &AccountSnapshot,
    to: &AccountSnapshot,
    amount: i128,
    kind: &TransferKind,
) -> Result<(), Error> {
    require_non_negative(amount)?;

    // `Forced` only. `Recovery` is reserved and never emitted —
    // `recover_balance` reports `Forced` — and it is deliberately **not**
    // grouped with `Forced` here: a kind nothing emits gets no exemption, so it
    // fails closed and takes the full check set.
    if !matches!(kind, TransferKind::Forced) {
        require_sufficient_active_balance(from, amount)?;
        require_not_deactivated(e)?;
        require_not_paused(e)?;
        // The spender comes out of the kind rather than from a parameter of its
        // own. Passing it separately would let a caller check one address's
        // freeze status while telling the rule engine about another — a
        // divergence that no test would catch, because both halves would look
        // right in isolation.
        if let TransferKind::Delegated(spender) = kind {
            require_can_send(e, spender)?;
        }
        require_can_send(e, &from.address)?;
        require_can_receive(e, &to.address)?;
        rule_engine::gate(e, &ComplianceHook::Transferred, Some(from), Some(to), amount, kind)?;
    }

    Ok(())
}

/// Guards for minting. Item 4.
///
/// Mint has its **own** guard path in the reference — `_canMintByModuleAndRevert`,
/// not the transfer guard — and the differences are easy to miss:
///
/// - it checks **deactivation**, not pause;
/// - it rejects a **frozen recipient**;
/// - it never checks partial freeze, because the recipient's existing frozen
///   amount has nothing to do with tokens being created.
///
/// Pause is a branch here rather than a fixed check because item 6 delegates it
/// to the issuer: *"It is up to the issuer to decide whether token creation and
/// deletion operations are also affected by the pause."* Default is permitted,
/// matching every reference variant (divergence D-12).
pub fn validate_mint(
    e: &Env,
    to: &AccountSnapshot,
    amount: i128,
    kind: &TransferKind,
) -> Result<(), Error> {
    require_non_negative(amount)?;
    require_not_deactivated(e)?;
    if config(e).pause_affects_mint {
        require_not_paused(e)?;
    }
    require_can_receive(e, &to.address)?;
    rule_engine::gate(e, &ComplianceHook::Created, None, Some(to), amount, kind)?;

    rule_engine::notify(e, &ComplianceHook::Created, None, Some(to), amount, kind);
    Ok(())
}

/// May `from` cancel its own tokens through SEP-41 `burn`? Item 41.
///
/// Only with the `BURNER_SELF` role, which `allow_self_burn` grants to every
/// holder. The reference's `burn(uint256)` asks for `BURNER_SELF_ROLE`; the
/// issuer's `BURNER` does not suffice, as it does not there.
pub fn require_self_burn_permitted(e: &Env, from: &Address) -> Result<(), Error> {
    if config(e).allow_self_burn || auth::has_role(e, from, roles::BURNER_SELF) {
        Ok(())
    } else {
        Err(Error::SelfBurnNotPermitted)
    }
}

/// May `spender` cancel a holder's tokens through SEP-41 `burn_from`? Items 41
/// and 42.
///
/// Only with the `BURNER_FROM` role, read on the spender as the reference's
/// `burnFrom` reads `BURNER_FROM_ROLE` on its caller. The role is the issuer's
/// authorisation; the allowance, spent afterwards, is the holder's (D-4).
pub fn require_burner_from(e: &Env, spender: &Address) -> Result<(), Error> {
    if auth::has_role(e, spender, roles::BURNER_FROM) {
        Ok(())
    } else {
        Err(Error::Unauthorised)
    }
}

/// Guards for the standard burn path. Items 5 and 41.
///
/// Mirrors mint: deactivation, pause, frozen holder. Who may cancel is the
/// caller's check, made before this runs: the `BURNER` role for the issuer's
/// paths, `BURNER_SELF` or `allow_self_burn` for SEP-41 `burn`, `BURNER_FROM`
/// on the spender for `burn_from`.
///
/// **A frozen address cannot be burned from, ever.** CMTA is a MUST NOT — "In
/// the standard burn function, tokens from a frozen wallet MUST NOT be
/// burnable" — and `forced_burn` is the only route for those tokens. On Light
/// it *requires* a frozen target, so there the two are exact opposites on
/// freeze; on Standard it takes any holder (D-68).
///
/// `always_paused` is `true` for SEP-41 `burn` and `burn_from`, which stop
/// whenever the token is paused, as the reference's `whenNotPaused` on
/// `_authorizeSelfBurn` and `_authorizeBurnFrom` makes them. The issuer's
/// paths pass `false` and follow `pause_affects_burn` (item 6).
pub fn validate_burn(
    e: &Env,
    from: &AccountSnapshot,
    amount: i128,
    always_paused: bool,
    kind: &TransferKind,
) -> Result<(), Error> {
    require_non_negative(amount)?;

    // The reference's `whenNotPaused` sits in these paths' modifier, so it runs
    // before any check on the account. Deactivation is reported first, as
    // everywhere here: a deactivated token is always paused, and the
    // reference reports the pause instead.
    if always_paused {
        require_not_deactivated(e)?;
        require_not_paused(e)?;
    }

    // Partial freeze applies to burn, not only to transfer — the reference runs
    // this check on both, and omitting it here would let a burn destroy tokens
    // reserved against a pending settlement, which is the whole purpose of item
    // 38. The chain is easy to miss because it runs through the *shared* hook:
    //
    //   _burnOverride(account, value)                     0_CMTATBaseCommon.sol
    //     -> _checkTransferred(_msgSender(), account, address(0), value)
    //          ^ note `from` is the real holder, not the zero address
    //     -> ERC20EnforcementModuleInternal._checkActiveBalanceAndRevert(from, value)
    //
    // Mint reaches the same hook as `_checkTransferred(sender, address(0), to,
    // value)`, so its `from` *is* the zero address and the check is vacuous
    // there — which is why `validate_mint` correctly has no equivalent, and why
    // the asymmetry is deliberate rather than an oversight.
    //
    // Ordering follows the reference: the active-balance check sits in the base
    // hook and therefore runs before the deactivation and frozen checks that
    // `_transferred` layers on top, exactly as in `validate_transfer`.
    require_sufficient_active_balance(from, amount)?;
    require_not_deactivated(e)?;
    if config(e).pause_affects_burn {
        require_not_paused(e)?;
    }
    require_can_send(e, &from.address)?;
    rule_engine::gate(e, &ComplianceHook::Destroyed, Some(from), None, amount, kind)?;

    rule_engine::notify(e, &ComplianceHook::Destroyed, Some(from), None, amount, kind);
    Ok(())
}

/// Guards for granting an allowance. Item 42.
///
/// **Approve is validated at all**, which is not obvious from the spec text —
/// the reference validates the allowance *domain* (owner and spender) rather
/// than transfer semantics.
///
/// **A revocation always succeeds.** `amount == 0` returns before any check,
/// including while paused and including when either party is frozen. Both
/// authorities exempt it, and the reason is the case where it matters most:
/// blocking it "would leave a holder unable to sever ties with a compromised or
/// sanctioned spender for the whole duration of the restriction". An
/// implementer who reads only "approve is validated" gets this backwards.
///
/// # The deactivation check is ours, for the same reason as on the transfer path
///
/// The reference's `_canAuthorizeAllowanceByModuleAndRevert` checks pause and
/// the two `_canSend`s, and **nothing else** — no deactivation check. It does
/// not need one: `deactivateContract()` requires the contract to be paused
/// first, so a deactivated contract is a paused contract and the pause check
/// already refuses. Under that precondition the observable behaviour is
/// identical to ours; without it, a deactivated-but-unpaused contract would
/// keep granting fresh approvals on a token that can no longer move.
///
/// So this is the same coupling as on the transfer path — and it is handled
/// the same way: this token adopts the paused-first precondition, which
/// makes this check redundant, and keeps it anyway as defence in depth. See the
/// module header above for why that redundancy is deliberate rather than an
/// oversight. The cost is one storage read on a non-zero approve. **Do not
/// remove it as duplication.**
pub fn validate_approve(
    e: &Env,
    owner: &Address,
    spender: &Address,
    amount: i128,
) -> Result<(), Error> {
    require_non_negative(amount)?;

    if amount == 0 {
        return Ok(());
    }

    require_not_deactivated(e)?;
    require_not_paused(e)?;
    require_can_send(e, owner)?;
    // The reference checks `_canSend(spender)` — not `_canReceive` — because an
    // allowance authorises the *spender* to move tokens, which is a send.
    require_can_send(e, spender)?;
    Ok(())
}
