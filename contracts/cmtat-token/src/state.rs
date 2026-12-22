//! Pause and deactivation state — reads.
//!
//! As with [`crate::enforcement`], this is the read side, which the guards use.
//! The mutators are in [`crate::pause`] and [`crate::deactivate`], with their
//! roles, events and tests (items 6-10). This file is the sole writer of both
//! keys.
//!
//! # Deactivation is final, and that includes upgrades
//!
//! Spec item 9: the contract is *"permanently and irreversibly"* deactivated.
//! If upgrade survived deactivation, an upgrade could simply clear the flag and
//! the guarantee would be nominal — so the upgrade guard checks this too, not
//! only the transfer path (divergence D-6).
//!
//! The reference achieves permanence differently and more subtly than its own
//! natspec suggests: `deactivateContract()` requires the contract to be paused
//! first, and `unpause()` then refuses while deactivated
//! (`require(!$._isDeactivated, CMTAT_PauseModule_ContractIsDeactivated())`).
//! Transfers are blocked *via* the pause rather than by a second check, which
//! `ValidationModule` states outright: "We don't check the deactivate status
//! because the contract will be in the pause state if deactivated."
//!
//! **We adopt that paused-first precondition** (divergence D-6):
//! `deactivate_contract` rejects with [`crate::Error::NotPaused`] unless the
//! contract is already paused, and `unpause` refuses once deactivated.
//!
//! **And we keep the explicit deactivation checks anyway.** The reference's
//! shortcut is narrower than its own comment suggests — it covers *standard
//! transfer and approve only*, since `_canMintByModuleAndRevert` and
//! `_canBurnByModuleAndRevert` call `_requireNotDeactivated()` directly. On our
//! side the pause could not stand in for the check on mint and burn in any
//! case: `pause_affects_mint` / `pause_affects_burn` are configurable, and
//! *permitted* in the reference setting, so a deactivated-but-mintable contract is
//! reachable the moment the check is removed. On transfer and approve the
//! checks genuinely are redundant under the precondition and are retained as
//! defence in depth — one storage read, in exchange for each validator stating
//! its own preconditions rather than depending on an invariant established in
//! another function. This is deliberate; do not remove it.

use soroban_sdk::Env;

use crate::storage::{get_instance, set_instance, InstanceKey};

/// Is the contract paused? Item 8.
pub fn is_paused(e: &Env) -> bool {
    get_instance(e, &InstanceKey::Paused).unwrap_or(false)
}

/// Is the contract deactivated? Item 10. One-way; never returns to false.
pub fn is_deactivated(e: &Env) -> bool {
    get_instance(e, &InstanceKey::Deactivated).unwrap_or(false)
}

/// Set the pause flag. The sole writer of [`InstanceKey::Paused`] — see
/// `enforcement.rs`'s `set_frozen` for why that matters: an auditor asking "what
/// can change pause state?" should have exactly one file to read.
///
/// No no-op guard, matching the reference's `PausableUpgradeable`, which
/// writes and emits unconditionally. [`crate::pause`] enforces the actual
/// `whenNotPaused`/`whenPaused` preconditions before calling this; this
/// function itself performs no check.
pub fn set_paused(e: &Env, paused: bool) {
    set_instance(e, &InstanceKey::Paused, &paused);
}

/// Deactivate the contract. The sole writer of [`InstanceKey::Deactivated`].
/// One-way: there is no argument to un-set it, matching item 9's "permanently
/// and irreversibly".
pub fn set_deactivated(e: &Env) {
    set_instance(e, &InstanceKey::Deactivated, &true);
}
