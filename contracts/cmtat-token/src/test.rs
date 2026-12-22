//! Unit tests for the crate's internal logic.
//!
//! Everything here is internal to the crate and unreachable from an integration
//! test: the validators, the balance primitive and the allowance store have no
//! public entry points of their own. They are also the parts most worth
//! testing directly — [`crate::validate`] is the security
//! boundary, and its **order** of checks is behaviour, since it decides which
//! error a rejected operation returns.
//!
//! Storage access needs a contract context, hence `env.as_contract`.

#![cfg(test)]

use soroban_sdk::{
    testutils::{Address as _, Ledger as _},
    Address, Env, Event, Map, String, Symbol, TryFromVal, Val, Vec,
};

use cmtat_types::{AccountSnapshot, TransferKind};

use crate::config::{TokenAttributes, TokenConfig};
use crate::errors::Error;
use crate::storage::{set_instance, DataKey, InstanceKey};
use crate::{allowance, balance, enforcement, events, validate, CmtatToken};

/// A registered contract and its environment, so internal helpers can be
/// exercised inside a contract context.
struct Ctx {
    env: Env,
    address: Address,
}

fn ctx() -> Ctx {
    let env = Env::default();
    env.mock_all_auths();
    let owner = Address::generate(&env);
    let attributes = TokenAttributes {
        name: String::from_str(&env, "Test"),
        symbol: String::from_str(&env, "TST"),
        decimals: 0,
        token_id: String::from_str(&env, ""),
    };
    let address = env.register(
        CmtatToken,
        (owner, None::<Address>, attributes, TokenConfig::reference_default()),
    );
    Ctx { env, address }
}

impl Ctx {
    fn with<T>(&self, f: impl FnOnce() -> T) -> T {
        self.env.as_contract(&self.address, f)
    }

    fn set_paused(&self, paused: bool) {
        self.with(|| set_instance(&self.env, &InstanceKey::Paused, &paused));
    }

    fn set_deactivated(&self, deactivated: bool) {
        self.with(|| set_instance(&self.env, &InstanceKey::Deactivated, &deactivated));
    }

    fn set_config(&self, config: TokenConfig) {
        self.with(|| set_instance(&self.env, &InstanceKey::Config, &config));
    }

    fn freeze_address(&self, account: &Address) {
        self.with(|| enforcement::set_frozen(&self.env, account, true));
    }

    // Used only by tests that are themselves Standard-only; gated with them so
    // the Light profile does not lint it as dead code.
    #[cfg(feature = "standard")]
    fn set_frozen_tokens(&self, account: &Address, amount: i128) {
        self.with(|| enforcement::set_frozen_tokens(&self.env, account, amount));
    }
}

fn snapshot_of(address: &Address, balance: i128, frozen: i128) -> AccountSnapshot {
    AccountSnapshot { address: address.clone(), balance, frozen }
}

/// An empty contract, used only to obtain a contract context with **no**
/// constructed token state. `CmtatToken` itself cannot be registered without
/// constructor arguments, so this is how a test reaches the constructor's own
/// rejection paths.
#[soroban_sdk::contract]
pub struct BareContext;

#[soroban_sdk::contractimpl]
impl BareContext {}

// ---------------------------------------------------------------------------
// Balance accounting
// ---------------------------------------------------------------------------

#[test]
fn update_mints_burns_and_transfers() {
    let c = ctx();
    let alice = Address::generate(&c.env);
    let bob = Address::generate(&c.env);

    c.with(|| {
        balance::update(&c.env, None, Some(&alice), 100).unwrap();
        assert_eq!(balance::balance(&c.env, &alice), 100);
        assert_eq!(balance::total_supply(&c.env), 100);

        balance::update(&c.env, Some(&alice), Some(&bob), 40).unwrap();
        assert_eq!(balance::balance(&c.env, &alice), 60);
        assert_eq!(balance::balance(&c.env, &bob), 40);
        // A transfer moves tokens between holders and changes nothing about how
        // many are in circulation (item 1).
        assert_eq!(balance::total_supply(&c.env), 100);

        balance::update(&c.env, Some(&bob), None, 40).unwrap();
        assert_eq!(balance::balance(&c.env, &bob), 0);
        assert_eq!(balance::total_supply(&c.env), 60);
    });
}

#[test]
fn update_rejects_more_than_the_balance() {
    let c = ctx();
    let alice = Address::generate(&c.env);
    let bob = Address::generate(&c.env);

    c.with(|| {
        balance::update(&c.env, None, Some(&alice), 10).unwrap();
        assert_eq!(
            balance::update(&c.env, Some(&alice), Some(&bob), 11),
            Err(Error::InsufficientBalance)
        );
        // The failed attempt left nothing behind.
        assert_eq!(balance::balance(&c.env, &alice), 10);
        assert_eq!(balance::balance(&c.env, &bob), 0);
    });
}

#[test]
fn update_rejects_a_negative_amount() {
    let c = ctx();
    let alice = Address::generate(&c.env);
    c.with(|| {
        assert_eq!(balance::update(&c.env, None, Some(&alice), -1), Err(Error::NegativeAmount));
    });
}

#[test]
fn update_of_zero_is_a_no_op() {
    // SEP-41 permits zero-value transfers, and the reference's active-balance
    // check returns valid for a zero value. Recording a snapshot entry for a
    // balance that did not change would be wrong.
    let c = ctx();
    let alice = Address::generate(&c.env);
    let bob = Address::generate(&c.env);
    c.with(|| {
        assert_eq!(balance::update(&c.env, Some(&alice), Some(&bob), 0), Ok(()));
        assert_eq!(balance::balance(&c.env, &alice), 0);
        assert_eq!(balance::total_supply(&c.env), 0);
    });
}

// A balance that reaches zero is removed, not stored as 0, as
// a Solidity mapping holds no distinct "zero" entry. Every balance change goes
// through `update`, so this covers mint, burn, transfer and the forced paths.
#[test]
fn a_balance_that_reaches_zero_leaves_no_entry() {
    let c = ctx();
    let alice = Address::generate(&c.env);
    let bob = Address::generate(&c.env);
    let has_entry = |account: &Address| {
        c.with(|| c.env.storage().persistent().has(&DataKey::Balance(account.clone())))
    };

    c.with(|| balance::update(&c.env, None, Some(&alice), 100).unwrap());
    assert!(has_entry(&alice));

    // A self-transfer of the whole balance is not a balance reaching zero.
    c.with(|| balance::update(&c.env, Some(&alice), Some(&alice), 100).unwrap());
    assert!(has_entry(&alice));
    assert_eq!(c.with(|| balance::balance(&c.env, &alice)), 100);

    // Transferred out in full.
    c.with(|| balance::update(&c.env, Some(&alice), Some(&bob), 100).unwrap());
    assert!(!has_entry(&alice));
    assert_eq!(c.with(|| balance::balance(&c.env, &alice)), 0);

    // Received again: the entry comes back with the new balance.
    c.with(|| balance::update(&c.env, Some(&bob), Some(&alice), 30).unwrap());
    assert!(has_entry(&alice));
    assert_eq!(c.with(|| balance::balance(&c.env, &alice)), 30);

    // Burnt to zero.
    c.with(|| balance::update(&c.env, Some(&bob), None, 70).unwrap());
    assert!(!has_entry(&bob));
    assert_eq!(c.with(|| balance::balance(&c.env, &bob)), 0);
    assert_eq!(c.with(|| balance::total_supply(&c.env)), 30);
}

#[cfg(feature = "standard")]
#[test]
fn active_balance_saturates_when_frozen_exceeds_balance() {
    // `frozen > balance` is reachable through `set_frozen_tokens`, and the
    // reference tolerates it. With `overflow-checks = true` a naive subtraction
    // would panic rather than return zero (divergence D-2).
    let c = ctx();
    let alice = Address::generate(&c.env);
    c.with(|| {
        balance::update(&c.env, None, Some(&alice), 100).unwrap();
    });
    c.set_frozen_tokens(&alice, 250);

    c.with(|| {
        assert_eq!(enforcement::frozen_tokens(&c.env, &alice), 250);
        assert_eq!(balance::active_balance(&c.env, &alice), 0);
    });
}

#[cfg(feature = "standard")]
#[test]
fn active_balance_is_balance_minus_frozen() {
    let c = ctx();
    let alice = Address::generate(&c.env);
    c.with(|| balance::update(&c.env, None, Some(&alice), 100).unwrap());
    c.set_frozen_tokens(&alice, 30);
    c.with(|| assert_eq!(balance::active_balance(&c.env, &alice), 70));
}

// ---------------------------------------------------------------------------
// Allowances
// ---------------------------------------------------------------------------

#[test]
fn allowance_survives_until_its_expiry_ledger() {
    let c = ctx();
    let owner = Address::generate(&c.env);
    let spender = Address::generate(&c.env);
    let expiry = c.env.ledger().sequence() + 100;

    c.with(|| {
        allowance::set_allowance(&c.env, &owner, &spender, 50, expiry).unwrap();
        assert_eq!(allowance::allowance(&c.env, &owner, &spender), 50);
    });

    // Still valid on the expiry ledger itself.
    c.env.ledger().set_sequence_number(expiry);
    c.with(|| assert_eq!(allowance::allowance(&c.env, &owner, &spender), 50));

    // Gone the ledger after.
    c.env.ledger().set_sequence_number(expiry + 1);
    c.with(|| assert_eq!(allowance::allowance(&c.env, &owner, &spender), 0));
}

#[test]
fn an_expired_allowance_cannot_be_spent() {
    let c = ctx();
    let owner = Address::generate(&c.env);
    let spender = Address::generate(&c.env);
    let expiry = c.env.ledger().sequence() + 10;

    c.with(|| allowance::set_allowance(&c.env, &owner, &spender, 50, expiry).unwrap());
    c.env.ledger().set_sequence_number(expiry + 1);
    c.with(|| {
        assert_eq!(
            allowance::spend_allowance(&c.env, &owner, &spender, 1),
            Err(Error::InsufficientAllowance)
        );
    });
}

#[test]
fn spending_reduces_the_allowance_without_changing_its_expiry() {
    // SEP-41 requires `transfer_from` and `burn_from` to reduce an allowance
    // "without changing when it expires".
    let c = ctx();
    let owner = Address::generate(&c.env);
    let spender = Address::generate(&c.env);
    let expiry = c.env.ledger().sequence() + 100;

    c.with(|| {
        allowance::set_allowance(&c.env, &owner, &spender, 50, expiry).unwrap();
        allowance::spend_allowance(&c.env, &owner, &spender, 20).unwrap();
        assert_eq!(allowance::allowance(&c.env, &owner, &spender), 30);
    });

    // The expiry is unchanged: still valid at the original ledger, gone after.
    c.env.ledger().set_sequence_number(expiry);
    c.with(|| assert_eq!(allowance::allowance(&c.env, &owner, &spender), 30));
    c.env.ledger().set_sequence_number(expiry + 1);
    c.with(|| assert_eq!(allowance::allowance(&c.env, &owner, &spender), 0));
}

#[test]
fn spending_more_than_approved_is_rejected() {
    let c = ctx();
    let owner = Address::generate(&c.env);
    let spender = Address::generate(&c.env);
    let expiry = c.env.ledger().sequence() + 100;

    c.with(|| {
        allowance::set_allowance(&c.env, &owner, &spender, 50, expiry).unwrap();
        assert_eq!(
            allowance::spend_allowance(&c.env, &owner, &spender, 51),
            Err(Error::InsufficientAllowance)
        );
        assert_eq!(allowance::allowance(&c.env, &owner, &spender), 50);
    });
}

#[test]
fn a_non_zero_approval_rejects_an_expiry_in_the_past() {
    let c = ctx();
    let owner = Address::generate(&c.env);
    let spender = Address::generate(&c.env);
    c.env.ledger().set_sequence_number(100);

    c.with(|| {
        assert_eq!(
            allowance::set_allowance(&c.env, &owner, &spender, 1, 99),
            Err(Error::InvalidLiveUntilLedger)
        );
    });
}

#[test]
fn a_revocation_accepts_an_expiry_in_the_past() {
    // SEP-41: "Cannot be less than the current ledger number unless the amount
    // is being set to 0."
    let c = ctx();
    let owner = Address::generate(&c.env);
    let spender = Address::generate(&c.env);
    c.env.ledger().set_sequence_number(100);

    c.with(|| {
        allowance::set_allowance(&c.env, &owner, &spender, 10, 200).unwrap();
        assert_eq!(allowance::set_allowance(&c.env, &owner, &spender, 0, 0), Ok(()));
        assert_eq!(allowance::allowance(&c.env, &owner, &spender), 0);
    });
}

// ---------------------------------------------------------------------------
// Validators — composition and order
// ---------------------------------------------------------------------------

#[test]
fn transfer_is_permitted_in_the_default_state() {
    let c = ctx();
    let alice = Address::generate(&c.env);
    let bob = Address::generate(&c.env);
    c.with(|| {
        assert_eq!(
            validate::validate_transfer(
                &c.env,
                &snapshot_of(&alice, 100, 0),
                &snapshot_of(&bob, 0, 0),
                10,
                &TransferKind::Standard,
            ),
            Ok(())
        );
    });
}

#[test]
fn transfer_is_blocked_while_paused() {
    let c = ctx();
    let alice = Address::generate(&c.env);
    let bob = Address::generate(&c.env);
    c.set_paused(true);
    c.with(|| {
        assert_eq!(
            validate::validate_transfer(
                &c.env,
                &snapshot_of(&alice, 100, 0),
                &snapshot_of(&bob, 0, 0),
                10,
                &TransferKind::Standard,
            ),
            Err(Error::Paused)
        );
    });
}

#[test]
fn transfer_is_blocked_when_the_sender_is_frozen() {
    let c = ctx();
    let alice = Address::generate(&c.env);
    let bob = Address::generate(&c.env);
    c.freeze_address(&alice);
    c.with(|| {
        assert_eq!(
            validate::validate_transfer(
                &c.env,
                &snapshot_of(&alice, 100, 0),
                &snapshot_of(&bob, 0, 0),
                10,
                &TransferKind::Standard,
            ),
            Err(Error::AddressFrozen)
        );
    });
}

#[test]
fn transfer_is_blocked_when_the_recipient_is_frozen() {
    // Item 12 blocks transfers "to or from" a frozen address. The `to`
    // direction is the one implementers miss.
    let c = ctx();
    let alice = Address::generate(&c.env);
    let bob = Address::generate(&c.env);
    c.freeze_address(&bob);
    c.with(|| {
        assert_eq!(
            validate::validate_transfer(
                &c.env,
                &snapshot_of(&alice, 100, 0),
                &snapshot_of(&bob, 0, 0),
                10,
                &TransferKind::Standard,
            ),
            Err(Error::AddressFrozen)
        );
    });
}

#[test]
fn transfer_is_blocked_when_the_spender_is_frozen() {
    // The reference checks the spender separately from sender and recipient.
    // The spender reaches the validator inside `TransferKind::Delegated`, which
    // is also what the rule engine is told — one value, so the freeze check and
    // the compliance report cannot describe different addresses.
    let c = ctx();
    let spender = Address::generate(&c.env);
    let alice = Address::generate(&c.env);
    let bob = Address::generate(&c.env);
    c.freeze_address(&spender);
    c.with(|| {
        assert_eq!(
            validate::validate_transfer(
                &c.env,
                &snapshot_of(&alice, 100, 0),
                &snapshot_of(&bob, 0, 0),
                10,
                &TransferKind::Delegated(spender.clone()),
            ),
            Err(Error::AddressFrozen)
        );
    });
}

#[test]
fn a_delegated_transfer_with_an_unfrozen_spender_is_permitted() {
    let c = ctx();
    let spender = Address::generate(&c.env);
    let alice = Address::generate(&c.env);
    let bob = Address::generate(&c.env);
    c.with(|| {
        assert_eq!(
            validate::validate_transfer(
                &c.env,
                &snapshot_of(&alice, 100, 0),
                &snapshot_of(&bob, 0, 0),
                10,
                &TransferKind::Delegated(spender.clone()),
            ),
            Ok(())
        );
    });
}

#[test]
fn transfer_is_blocked_when_the_active_balance_is_too_low() {
    // Item 38: only the unfrozen portion may move.
    let c = ctx();
    let alice = Address::generate(&c.env);
    let bob = Address::generate(&c.env);
    c.with(|| {
        assert_eq!(
            validate::validate_transfer(
                &c.env,
                &snapshot_of(&alice, 100, 80),
                &snapshot_of(&bob, 0, 0),
                30,
                &TransferKind::Standard,
            ),
            Err(Error::InsufficientActiveBalance)
        );
        // 20 is available and passes.
        assert_eq!(
            validate::validate_transfer(
                &c.env,
                &snapshot_of(&alice, 100, 80),
                &snapshot_of(&bob, 0, 0),
                20,
                &TransferKind::Standard,
            ),
            Ok(())
        );
    });
}

#[test]
fn the_active_balance_check_precedes_the_pause_check() {
    // Order is behaviour, not style: it decides which error a rejected transfer
    // returns, and ported reference tests assert error identity. The Standard
    // chain runs `_checkActiveBalanceAndRevert` before
    // `_canTransferGenericByModuleAndRevert`, which is easy to assume backwards.
    let c = ctx();
    let alice = Address::generate(&c.env);
    let bob = Address::generate(&c.env);
    c.set_paused(true);
    c.with(|| {
        assert_eq!(
            validate::validate_transfer(
                &c.env,
                &snapshot_of(&alice, 100, 100),
                &snapshot_of(&bob, 0, 0),
                10,
                &TransferKind::Standard,
            ),
            Err(Error::InsufficientActiveBalance)
        );
    });
}

#[test]
fn a_forced_transfer_ignores_every_token_side_check() {
    // Pause, freeze on both sides, and a fully frozen balance: a court order
    // must not be defeatable by any of them.
    let c = ctx();
    let alice = Address::generate(&c.env);
    let bob = Address::generate(&c.env);
    c.set_paused(true);
    c.set_deactivated(true);
    c.freeze_address(&alice);
    c.freeze_address(&bob);

    c.with(|| {
        assert_eq!(
            validate::validate_transfer(
                &c.env,
                &snapshot_of(&alice, 100, 100),
                &snapshot_of(&bob, 0, 0),
                100,
                &TransferKind::Forced,
            ),
            Ok(())
        );
    });
}

#[test]
fn mint_checks_deactivation_and_the_recipient_but_not_pause_in_the_reference_setting() {
    let c = ctx();
    let alice = Address::generate(&c.env);

    // Paused, reference setting: mint is permitted, matching the reference.
    c.set_paused(true);
    c.with(|| {
        assert_eq!(
            validate::validate_mint(
                &c.env,
                &snapshot_of(&alice, 0, 0),
                10,
                &TransferKind::Standard
            ),
            Ok(())
        );
    });

    // The issuer may configure the other behaviour (item 6).
    c.set_config(TokenConfig { pause_affects_mint: true, ..TokenConfig::reference_default() });
    c.with(|| {
        assert_eq!(
            validate::validate_mint(
                &c.env,
                &snapshot_of(&alice, 0, 0),
                10,
                &TransferKind::Standard
            ),
            Err(Error::Paused)
        );
    });
}

#[test]
fn mint_is_blocked_when_the_recipient_is_frozen() {
    let c = ctx();
    let alice = Address::generate(&c.env);
    c.freeze_address(&alice);
    c.with(|| {
        assert_eq!(
            validate::validate_mint(
                &c.env,
                &snapshot_of(&alice, 0, 0),
                10,
                &TransferKind::Standard
            ),
            Err(Error::AddressFrozen)
        );
    });
}

#[test]
fn mint_is_blocked_once_deactivated() {
    let c = ctx();
    let alice = Address::generate(&c.env);
    c.set_deactivated(true);
    c.with(|| {
        assert_eq!(
            validate::validate_mint(
                &c.env,
                &snapshot_of(&alice, 0, 0),
                10,
                &TransferKind::Standard
            ),
            Err(Error::Deactivated)
        );
    });
}

#[test]
fn self_burn_is_refused_to_an_ordinary_holder_in_the_reference_setting() {
    // With `allow_self_burn` off, a holder does not cancel their own securities.
    let c = ctx();
    let alice = Address::generate(&c.env);
    c.with(|| {
        assert_eq!(
            validate::require_self_burn_permitted(&c.env, &alice),
            Err(Error::SelfBurnNotPermitted)
        );
    });
}

#[test]
fn self_burn_is_permitted_to_every_holder_when_the_issuer_enabled_it() {
    let c = ctx();
    let alice = Address::generate(&c.env);
    c.set_config(TokenConfig { allow_self_burn: true, ..TokenConfig::reference_default() });
    c.with(|| {
        assert_eq!(validate::require_self_burn_permitted(&c.env, &alice), Ok(()));
    });
}

#[test]
fn burn_from_is_refused_to_a_spender_without_burner_from() {
    let c = ctx();
    let spender = Address::generate(&c.env);
    c.with(|| {
        assert_eq!(validate::require_burner_from(&c.env, &spender), Err(Error::Unauthorised));
    });
}

/// Partial freeze reserves tokens against a pending settlement (item 38), and
/// the reference enforces that reservation on **burn** as well as transfer:
/// `_burnOverride` routes through the shared `_checkTransferred` hook with the
/// real holder as `from`, and that hook's base body is
/// `_checkActiveBalanceAndRevert(from, value)`.
///
/// Without this, an authorised burner could destroy tokens already sold and
/// awaiting delivery — the exact double-spend the mechanism exists to prevent.
/// Reachable through every burn path: `burn`, `burn_from`, `issuer_burn`,
/// `batch_burn`, and the burn half of `burn_and_mint`.
#[test]
fn burn_respects_a_partial_freeze() {
    let c = ctx();
    let alice = Address::generate(&c.env);
    c.with(|| {
        // 100 held, 80 frozen against a pending trade: 20 may be burned.
        assert_eq!(
            validate::validate_burn(
                &c.env,
                &snapshot_of(&alice, 100, 80),
                20,
                true,
                &TransferKind::Standard,
            ),
            Ok(())
        );
        // 21 reaches into the reserved 80 and must be refused — note the error
        // is *not* InsufficientBalance: the holder does hold 100.
        assert_eq!(
            validate::validate_burn(
                &c.env,
                &snapshot_of(&alice, 100, 80),
                21,
                true,
                &TransferKind::Standard,
            ),
            Err(Error::InsufficientActiveBalance)
        );
    });
}

/// The reference answers per path: its issuer `burn` runs while paused, its
/// `burnFrom` and self-`burn` do not (`whenNotPaused`). So the issuer's paths
/// follow `pause_affects_burn` and SEP-41's always stop.
#[test]
fn a_pause_stops_a_sep41_burn_and_in_the_reference_setting_not_an_issuer_burn() {
    let c = ctx();
    let alice = Address::generate(&c.env);
    c.set_paused(true);
    c.with(|| {
        let burn = |always_paused| {
            validate::validate_burn(
                &c.env,
                &snapshot_of(&alice, 100, 0),
                10,
                always_paused,
                &TransferKind::Standard,
            )
        };
        assert_eq!(burn(false), Ok(()));
        assert_eq!(burn(true), Err(Error::Paused));
    });
}

#[test]
fn burn_is_blocked_when_the_holder_is_frozen() {
    // CMTA is a MUST NOT here: "In the standard burn function, tokens from a
    // frozen wallet MUST NOT be burnable." `forced_burn` is the only route.
    let c = ctx();
    let alice = Address::generate(&c.env);
    c.freeze_address(&alice);
    c.with(|| {
        assert_eq!(
            validate::validate_burn(
                &c.env,
                &snapshot_of(&alice, 100, 0),
                10,
                true,
                &TransferKind::Standard,
            ),
            Err(Error::AddressFrozen)
        );
    });
}

#[test]
fn approve_is_validated_like_a_send_on_both_parties() {
    let c = ctx();
    let owner = Address::generate(&c.env);
    let spender = Address::generate(&c.env);

    c.with(|| assert_eq!(validate::validate_approve(&c.env, &owner, &spender, 10), Ok(())));

    c.freeze_address(&spender);
    c.with(|| {
        assert_eq!(
            validate::validate_approve(&c.env, &owner, &spender, 10),
            Err(Error::AddressFrozen)
        );
    });
}

#[test]
fn a_revocation_is_always_authorised() {
    // The case that matters: severing ties with a compromised or sanctioned
    // spender must not be blocked by a pause or by the freeze that was imposed
    // *because* they were compromised.
    let c = ctx();
    let owner = Address::generate(&c.env);
    let spender = Address::generate(&c.env);
    c.set_paused(true);
    c.set_deactivated(true);
    c.freeze_address(&owner);
    c.freeze_address(&spender);

    c.with(|| assert_eq!(validate::validate_approve(&c.env, &owner, &spender, 0), Ok(())));
}

// ---------------------------------------------------------------------------
// Event shapes (SEP-41)
// ---------------------------------------------------------------------------
//
// Event shapes are part of the interface, and `CONTRIBUTING.md` makes them a hard
// constraint — so they are asserted here rather than assumed. These tests pin
// the encoding decision recorded in `events.rs`, so the shape is verified
// rather than claimed.
//
// The `#[contractevent]` macro implements `Event::topics` and `Event::data`,
// which is what makes the shape checkable without publishing and decoding XDR.

fn topic_symbol(e: &Env, topics: &Vec<Val>, index: u32) -> Symbol {
    Symbol::try_from_val(e, &topics.get(index).unwrap()).unwrap()
}

#[test]
fn transfer_event_matches_sep41_single_value_form() {
    // SEP-41: topics ["transfer", from, to]; single-value data `i128`.
    let e = Env::default();
    let from = Address::generate(&e);
    let to = Address::generate(&e);
    let event = events::Transfer { from: from.clone(), to: to.clone(), amount: 42 };

    let topics = event.topics(&e);
    assert_eq!(topics.len(), 3);
    assert_eq!(topic_symbol(&e, &topics, 0), Symbol::new(&e, "transfer"));
    assert_eq!(Address::try_from_val(&e, &topics.get(1).unwrap()).unwrap(), from);
    assert_eq!(Address::try_from_val(&e, &topics.get(2).unwrap()).unwrap(), to);

    assert_eq!(i128::try_from_val(&e, &event.data(&e)).unwrap(), 42);
}

#[test]
fn muxed_transfer_event_shares_the_transfer_topic_and_carries_the_id() {
    // SEP-41 permits the map form on `transfer`, and it is the only encoding
    // that can carry `to_muxed_id`. The topic must stay `"transfer"` — a muxed
    // transfer is not a different event.
    let e = Env::default();
    let from = Address::generate(&e);
    let to = Address::generate(&e);
    let event = events::MuxedTransfer { from, to, amount: 42, to_muxed_id: Some(7) };

    let topics = event.topics(&e);
    assert_eq!(topics.len(), 3);
    assert_eq!(topic_symbol(&e, &topics, 0), Symbol::new(&e, "transfer"));

    let data = Map::<Symbol, Val>::try_from_val(&e, &event.data(&e)).unwrap();
    assert_eq!(i128::try_from_val(&e, &data.get(Symbol::new(&e, "amount")).unwrap()).unwrap(), 42);
    assert_eq!(
        Option::<u64>::try_from_val(&e, &data.get(Symbol::new(&e, "to_muxed_id")).unwrap())
            .unwrap(),
        Some(7)
    );
}

#[test]
fn approve_event_matches_sep41_map_form() {
    // SEP-41: topics ["approve", from, spender]; map data { amount,
    // live_until_ledger } — the form OpenZeppelin's RWA token emits (see
    // `events.rs`). The expiry is the only place the explicit allowance expiry
    // becomes externally observable.
    let e = Env::default();
    let from = Address::generate(&e);
    let spender = Address::generate(&e);
    let event = events::Approve {
        from: from.clone(),
        spender: spender.clone(),
        amount: 10,
        live_until_ledger: 5_000,
    };

    let topics = event.topics(&e);
    assert_eq!(topics.len(), 3);
    assert_eq!(topic_symbol(&e, &topics, 0), Symbol::new(&e, "approve"));
    assert_eq!(Address::try_from_val(&e, &topics.get(1).unwrap()).unwrap(), from);
    assert_eq!(Address::try_from_val(&e, &topics.get(2).unwrap()).unwrap(), spender);

    let data = Map::<Symbol, Val>::try_from_val(&e, &event.data(&e)).unwrap();
    assert_eq!(data.len(), 2);
    assert_eq!(i128::try_from_val(&e, &data.get(Symbol::new(&e, "amount")).unwrap()).unwrap(), 10);
    assert_eq!(
        u32::try_from_val(&e, &data.get(Symbol::new(&e, "live_until_ledger")).unwrap()).unwrap(),
        5_000
    );
}

#[test]
fn burn_mint_and_clawback_events_match_sep41() {
    let e = Env::default();
    let account = Address::generate(&e);

    let burn = events::Burn { from: account.clone(), amount: 3 };
    let topics = burn.topics(&e);
    assert_eq!(topics.len(), 2);
    assert_eq!(topic_symbol(&e, &topics, 0), Symbol::new(&e, "burn"));
    let data = Map::<Symbol, Val>::try_from_val(&e, &burn.data(&e)).unwrap();
    assert_eq!(data.len(), 1);
    assert_eq!(i128::try_from_val(&e, &data.get(Symbol::new(&e, "amount")).unwrap()).unwrap(), 3);

    let mint = events::Mint { to: account.clone(), amount: 4 };
    let topics = mint.topics(&e);
    assert_eq!(topics.len(), 2);
    assert_eq!(topic_symbol(&e, &topics, 0), Symbol::new(&e, "mint"));
    let data = Map::<Symbol, Val>::try_from_val(&e, &mint.data(&e)).unwrap();
    assert_eq!(data.len(), 1);
    assert_eq!(i128::try_from_val(&e, &data.get(Symbol::new(&e, "amount")).unwrap()).unwrap(), 4);

    // `forced_burn` emits this and *not* `burn`: SEP-41 says the clawback event
    // itself indicates the burn, and forbids a `burn` or `transfer` event
    // alongside it. Emitting `burn` would have indexers record a regulatory
    // seizure as a voluntary cancellation.
    let clawback = events::Clawback { from: account, amount: 5 };
    let topics = clawback.topics(&e);
    assert_eq!(topics.len(), 2);
    assert_eq!(topic_symbol(&e, &topics, 0), Symbol::new(&e, "clawback"));
    assert_eq!(i128::try_from_val(&e, &clawback.data(&e)).unwrap(), 5);
}

#[test]
fn an_allowance_can_be_granted_that_never_expires() {
    // No maximum duration is enforced: `u32::MAX` is the "does not expire"
    // idiom, ~680 years at the 5-second close target. The standing authority a
    // venue or custodian holds for the life of a relationship must be
    // expressible, and its renewal must not be scheduled by storage mechanics.
    let c = ctx();
    let owner = Address::generate(&c.env);
    let spender = Address::generate(&c.env);

    c.with(|| {
        // No upper bound is enforced. Contrast the ~180-day ceiling a
        // storage-expiry design would impose here.
        allowance::set_allowance(&c.env, &owner, &spender, 500, u32::MAX).unwrap();
        assert_eq!(allowance::allowance(&c.env, &owner, &spender), 500);
    });

    // A decade later — far past any entry TTL, so in practice the entry has
    // archived and been restored — it is still live and still spendable.
    const TEN_YEARS_OF_LEDGERS: u32 = 10 * 365 * 17_280;
    c.env.ledger().set_sequence_number(c.env.ledger().sequence() + TEN_YEARS_OF_LEDGERS);
    c.with(|| {
        assert_eq!(allowance::allowance(&c.env, &owner, &spender), 500);
        assert_eq!(allowance::spend_allowance(&c.env, &owner, &spender, 200), Ok(()));
        assert_eq!(allowance::allowance(&c.env, &owner, &spender), 300);
    });
}

#[test]
fn a_never_expiring_allowance_can_still_be_revoked() {
    // This is what makes an unbounded duration safe rather than reckless. The
    // EVM failure mode that matters is not a *long* approval, it is a
    // *stranded* one: forgotten authority to a contract that has since been
    // compromised, which the holder cannot withdraw. Here the withdrawal path
    // is always open, so "never expires" never means "cannot be undone".
    let c = ctx();
    let owner = Address::generate(&c.env);
    let spender = Address::generate(&c.env);

    c.with(|| {
        allowance::set_allowance(&c.env, &owner, &spender, 500, u32::MAX).unwrap();
        assert_eq!(allowance::allowance(&c.env, &owner, &spender), 500);

        // A zero-amount approve is the revocation.
        allowance::set_allowance(&c.env, &owner, &spender, 0, 0).unwrap();
        assert_eq!(allowance::allowance(&c.env, &owner, &spender), 0);
        assert_eq!(
            allowance::spend_allowance(&c.env, &owner, &spender, 1),
            Err(Error::InsufficientAllowance)
        );
    });
}

#[test]
fn a_never_expiring_allowance_can_be_revoked_under_every_restriction() {
    // The revocation must survive exactly the conditions under which a holder
    // most needs it: the contract paused, and the spender frozen *because* they
    // were compromised. If a freeze could pin an unbounded approval in place,
    // the enforcement tool would be protecting the attacker.
    let c = ctx();
    let owner = Address::generate(&c.env);
    let spender = Address::generate(&c.env);

    c.with(|| allowance::set_allowance(&c.env, &owner, &spender, 500, u32::MAX).unwrap());

    c.set_paused(true);
    c.freeze_address(&spender);
    c.freeze_address(&owner);

    c.with(|| {
        assert_eq!(validate::validate_approve(&c.env, &owner, &spender, 0), Ok(()));
        allowance::set_allowance(&c.env, &owner, &spender, 0, 0).unwrap();
        assert_eq!(allowance::allowance(&c.env, &owner, &spender), 0);
    });
}

// ---------------------------------------------------------------------------
// Deactivation — every path it guards
// ---------------------------------------------------------------------------
//
// `require_not_deactivated` is wired into five paths: transfer, mint, burn,
// approve and upgrade. Two of those — transfer and approve — are additions over
// the reference, which reaches the same end state through its paused-first
// precondition instead — a precondition this token adopts too, which
// makes those two checks redundant and deliberately retained (divergence D-6). A
// divergence that ships untested is one that gets quietly reverted by someone
// who cannot tell it was deliberate, so each path is pinned here.

#[test]
fn transfer_is_blocked_once_deactivated() {
    let c = ctx();
    let alice = Address::generate(&c.env);
    let bob = Address::generate(&c.env);
    c.set_deactivated(true);
    c.with(|| {
        assert_eq!(
            validate::validate_transfer(
                &c.env,
                &snapshot_of(&alice, 100, 0),
                &snapshot_of(&bob, 0, 0),
                10,
                &TransferKind::Standard,
            ),
            Err(Error::Deactivated)
        );
    });
}

#[test]
fn burn_is_blocked_once_deactivated() {
    // Item 9: "Once the contract is deactivated, the issuer can no longer
    // create or cancel tokens." An authorised burner is refused too — the
    // restriction is on the contract, not on the caller's standing.
    let c = ctx();
    let alice = Address::generate(&c.env);
    c.set_deactivated(true);
    c.with(|| {
        assert_eq!(
            validate::validate_burn(
                &c.env,
                &snapshot_of(&alice, 100, 0),
                10,
                true,
                &TransferKind::Standard,
            ),
            Err(Error::Deactivated)
        );
    });
}

#[test]
fn a_non_zero_approve_is_blocked_once_deactivated() {
    let c = ctx();
    let owner = Address::generate(&c.env);
    let spender = Address::generate(&c.env);
    c.set_deactivated(true);
    c.with(|| {
        assert_eq!(
            validate::validate_approve(&c.env, &owner, &spender, 10),
            Err(Error::Deactivated)
        );
        // …but the revocation still gets through.
        assert_eq!(validate::validate_approve(&c.env, &owner, &spender, 0), Ok(()));
    });
}

#[test]
fn upgrade_is_blocked_once_deactivated() {
    // The check that makes item 9's "permanently and irreversibly" real. If
    // upgrade survived deactivation, an upgrade could simply clear the flag and
    // the guarantee would be nominal — which is precisely the carve-out the
    // equivalency criteria permit and we decline (divergence D-6).
    use soroban_sdk::testutils::BytesN as _;

    let c = ctx();
    let client = crate::CmtatTokenClient::new(&c.env, &c.address);
    let owner = client.get_admin().unwrap();
    let hash = soroban_sdk::BytesN::<32>::random(&c.env);

    c.set_deactivated(true);

    // The **owner** is refused — the one address that holds upgrade authority
    // unconditionally, even over a configured role provider. So this is
    // deactivation rejecting the call and not authorisation: a non-owner gets
    // `Unauthorised`, which `scaffold.rs` pins separately.
    //
    // It is also refused *before* the wasm is looked at: the hash is random and
    // not an uploaded contract, so reaching the deployer would raise a host
    // error rather than this contract error.

    c.set_deactivated(true);
    assert_eq!(client.try_upgrade(&hash, &owner), Err(Ok(Error::Deactivated)));
}

#[test]
fn constructor_rejects_decimals_above_the_cap_with_a_named_error() {
    // The integration-test version of this can only assert that construction
    // panicked, because `env.register` has no `try_` form. Calling the
    // constructor directly pins *which* error, which is what a client mapping
    // the code will render.
    let e = Env::default();
    e.mock_all_auths();
    let owner = Address::generate(&e);
    let address = e.register(
        CmtatToken,
        (
            owner.clone(),
            None::<Address>,
            TokenAttributes {
                name: String::from_str(&e, "Test"),
                symbol: String::from_str(&e, "TST"),
                decimals: 0,
                token_id: String::from_str(&e, ""),
            },
            TokenConfig::reference_default(),
        ),
    );

    // A second construction on the same instance also exercises the
    // already-initialised guard, so both constructor rejections are pinned.
    e.as_contract(&address, || {
        assert_eq!(
            CmtatToken::__constructor(
                e.clone(),
                owner.clone(),
                None,
                TokenAttributes {
                    name: String::from_str(&e, "Test"),
                    symbol: String::from_str(&e, "TST"),
                    decimals: 19,
                    token_id: String::from_str(&e, ""),
                },
                TokenConfig::reference_default(),
            ),
            Err(Error::AlreadyInitialised)
        );
    });

    // On an *unconstructed* instance the decimals check is the one that fires.
    // The contract cannot be registered without constructor arguments, so the
    // constructor is called inside a bare contract context instead — it only
    // touches the current contract's instance storage, which is what makes that
    // valid here.
    let fresh = Env::default();
    fresh.mock_all_auths();
    let fresh_owner = Address::generate(&fresh);
    let fresh_address = fresh.register(BareContext, ());
    fresh.as_contract(&fresh_address, || {
        assert_eq!(
            CmtatToken::__constructor(
                fresh.clone(),
                fresh_owner,
                None,
                TokenAttributes {
                    name: String::from_str(&fresh, "Test"),
                    symbol: String::from_str(&fresh, "TST"),
                    decimals: crate::config::MAX_DECIMALS + 1,
                    token_id: String::from_str(&fresh, ""),
                },
                TokenConfig::reference_default(),
            ),
            Err(Error::InvalidDecimals)
        );
    });
}

// The constructor is the seam that would have made `attributes.rs`'s string
// cap decorative: it writes `name`, `symbol` and `token_id` straight to
// instance storage, and no entry point can shrink that entry afterwards. Same
// `BareContext` technique as the decimals case above, and for the same reason.
#[test]
fn the_constructor_rejects_an_over_long_attribute_string() {
    let fresh = Env::default();
    fresh.mock_all_auths();
    let owner = Address::generate(&fresh);
    let address = fresh.register(BareContext, ());
    let long = String::from_str(&fresh, &"x".repeat(crate::config::MAX_STRING_LEN as usize + 1));

    for attributes in [
        TokenAttributes {
            name: long.clone(),
            symbol: String::from_str(&fresh, "TST"),
            decimals: 0,
            token_id: String::from_str(&fresh, ""),
        },
        TokenAttributes {
            name: String::from_str(&fresh, "Test"),
            symbol: long.clone(),
            decimals: 0,
            token_id: String::from_str(&fresh, ""),
        },
        TokenAttributes {
            name: String::from_str(&fresh, "Test"),
            symbol: String::from_str(&fresh, "TST"),
            decimals: 0,
            token_id: long.clone(),
        },
    ] {
        fresh.as_contract(&address, || {
            assert_eq!(
                CmtatToken::__constructor(
                    fresh.clone(),
                    owner.clone(),
                    None,
                    attributes.clone(),
                    TokenConfig::reference_default(),
                ),
                Err(Error::StringTooLong)
            );
        });
    }
}

// ---------------------------------------------------------------------------
// Storage versioning
// ---------------------------------------------------------------------------
//
// Unit tests rather than integration ones because they have to write
// `InstanceKey::StorageVersion` directly, which is crate-private.

/// `upgrade` does not compare the stored layout version with this build's,
/// whether the stored one is older or newer: the call gets past every
/// check the contract makes and fails only on a wasm hash that was never
/// uploaded — no contract error. `tests/variant_wasm.rs` shows the upgrade
/// itself going through.
#[test]
fn upgrade_does_not_check_the_storage_version() {
    for stored in [0u32, 2] {
        let c = ctx();
        let client = crate::CmtatTokenClient::new(&c.env, &c.address);
        let owner = client.get_admin().unwrap();
        c.env.as_contract(&c.address, || {
            set_instance(&c.env, &InstanceKey::StorageVersion, &stored);
        });
        let hash = soroban_sdk::BytesN::<32>::from_array(&c.env, &[7u8; 32]);
        let result = client.try_upgrade(&hash, &owner);
        assert!(
            matches!(result, Err(Err(_))),
            "stored {stored}: only the host may refuse, not a contract error: {result:?}"
        );
    }
}

/// The layout changes only by addition, so the constant never changes.
#[test]
fn storage_version_is_one() {
    assert_eq!(crate::STORAGE_VERSION, 1);
}

/// An emptied role keeps its `RoleCount` entry, as zero. An absent entry then
/// means only "never granted, or archived", which `tools/cli` relies on.
#[test]
fn an_emptied_role_keeps_a_zero_role_count_entry() {
    let c = ctx();
    let client = crate::CmtatTokenClient::new(&c.env, &c.address);
    let owner = client.get_admin().unwrap();
    let who = Address::generate(&c.env);
    let role = Symbol::new(&c.env, "pauser");
    let key = DataKey::RoleCount(cmtat_types::roles::PAUSER);

    assert!(!c.with(|| c.env.storage().persistent().has(&key)));
    client.grant_role(&who, &role, &owner);
    assert_eq!(c.with(|| c.env.storage().persistent().get::<_, u32>(&key)), Some(1));
    client.revoke_role(&who, &role, &owner);
    assert_eq!(c.with(|| c.env.storage().persistent().get::<_, u32>(&key)), Some(0));
}

// The constructor announces the issuer's configuration, then each
// attribute through the same event a later change publishes, so a consumer
// that follows `Name`, `Symbol` and `TokenId` has their starting values from
// the event stream alone. Runs in every variant's test pass.
#[test]
fn construction_announces_the_configuration_and_the_attributes() {
    use soroban_sdk::testutils::Events as _;

    let env = Env::default();
    env.mock_all_auths();
    let owner = Address::generate(&env);
    let config = TokenConfig::reference_default();
    let attributes = TokenAttributes {
        name: String::from_str(&env, "Bond 2031"),
        symbol: String::from_str(&env, "B31"),
        decimals: 2,
        token_id: String::from_str(&env, "CH0012345678"),
    };
    let address = env
        .register(CmtatToken, (owner.clone(), None::<Address>, attributes.clone(), config.clone()));

    let constructed = events::Constructed {
        owner,
        role_provider: None,
        decimals: 2,
        pause_affects_mint: config.pause_affects_mint,
        pause_affects_burn: config.pause_affects_burn,
        allow_self_burn: config.allow_self_burn,
        wasm_hash: match address.executable() {
            Some(soroban_sdk::Executable::Wasm(hash)) => hash,
            other => panic!("{other:?}"),
        },
    };
    let name = events::Name { name: attributes.name };
    let symbol = events::Symbol { symbol: attributes.symbol };
    let token_id = events::TokenId { token_id: attributes.token_id };
    let expected: Vec<(Address, Vec<Val>, Val)> = soroban_sdk::vec![
        &env,
        (address.clone(), constructed.topics(&env), constructed.data(&env)),
        (address.clone(), name.topics(&env), name.data(&env)),
        (address.clone(), symbol.topics(&env), symbol.data(&env)),
        (address, token_id.topics(&env), token_id.data(&env)),
    ];
    assert_eq!(env.events().all(), expected);
}
