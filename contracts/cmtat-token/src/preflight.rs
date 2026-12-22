//! The read-only pre-flight surface: `can_transfer`, `can_transfer_from`,
//! `can_send`, `can_receive` — the reference's `canTransfer`, `canTransferFrom`,
//! `canSend`, `canReceive`. On the token, because the token knows the pause,
//! freeze and deactivation state the rule engine does not.
//!
//! Not here, deliberately: `detectTransferRestriction` /
//! `messageForTransferRestriction` (the ERC-1404 code space, D-25), and
//! `can_create` / `can_destroy` — the reference asks its mint and burn
//! pre-flight questions with `address(0)` on one side, which Soroban has no way
//! to express.
//!
//! Wider than the reference's guard set: ours also applies
//! `require_non_negative` and `require_sufficient_active_balance`, where the
//! reference weighs only the freeze and pause flags. One-directional — we
//! answer `false` where it answers `true`, never the reverse. Divergence D-52.
//!
//! # These are views, and they must not write
//!
//! Every function below routes through [`crate::validate::check_transfer`],
//! which is [`crate::validate::validate_transfer`] **minus the notify**. That
//! is the whole reason the split exists: a view built on `validate_transfer`
//! would mutate rule state merely by being asked a question, advancing a
//! conditional-transfer rule's approval count on a simulation.
//!
//! They do call the rule engine's **gate**, which is required for the answer to
//! mean anything — a pre-flight consulting only the token's own guards would
//! return `true` for a transfer the engine is about to reject.
//!
//! # A `true` here is not a guarantee
//!
//! The answer describes the ledger as it stands. Anything can change between
//! the question and the transaction — a freeze, a pause, a rule swap, or the
//! sender simply spending the balance. This is a pre-flight check, exactly as
//! the reference's is, and the real entry point remains the only authority.

use soroban_sdk::{contractimpl, Address, Env};

use cmtat_types::TransferKind;

use crate::{balance, ttl, validate, CmtatToken, CmtatTokenArgs, CmtatTokenClient};

#[contractimpl]
impl CmtatToken {
    /// Whether transferring `amount` from `from` to `to` would be permitted now.
    /// Checks pause, deactivation, freeze, active balance and the rule engine.
    /// A pre-flight check, not a guarantee.
    pub fn can_transfer(e: Env, from: Address, to: Address, amount: i128) -> bool {
        ttl::extend_instance(&e);
        let f = balance::account_snapshot(&e, &from);
        let t = balance::account_snapshot(&e, &to);
        validate::check_transfer(&e, &f, &t, amount, &TransferKind::Standard).is_ok()
    }

    // The allowance is deliberately NOT checked: this answers whether a
    // transfer is *permitted*, not whether it would *succeed*. Matches the
    // reference, whose `_canTransferFrom` never reads `_allowances`.
    /// Whether `spender` would be permitted to transfer `amount` from `from` to
    /// `to` now. As `can_transfer`, plus the spender's own freeze status.
    /// Does not check the allowance — see `allowance`.
    pub fn can_transfer_from(
        e: Env,
        spender: Address,
        from: Address,
        to: Address,
        amount: i128,
    ) -> bool {
        ttl::extend_instance(&e);
        let f = balance::account_snapshot(&e, &from);
        let t = balance::account_snapshot(&e, &to);

        // `Delegated` carries the spender, so `check_transfer` applies the
        // spender's own freeze check. Passing it as a separate parameter would
        // let the freeze check and the rule engine be told about different
        // addresses — see `validate_transfer`'s note.
        let kind = TransferKind::Delegated(spender.clone());
        validate::check_transfer(&e, &f, &t, amount, &kind).is_ok()
    }

    /// Whether `account` may send. False when the address is frozen (item 12).
    pub fn can_send(e: Env, account: Address) -> bool {
        ttl::extend_instance(&e);
        validate::require_can_send(&e, &account).is_ok()
    }

    /// Whether `account` may receive. False when the address is frozen (item 12).
    pub fn can_receive(e: Env, account: Address) -> bool {
        ttl::extend_instance(&e);
        validate::require_can_receive(&e, &account).is_ok()
    }
}
