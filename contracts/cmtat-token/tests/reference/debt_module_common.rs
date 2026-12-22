//! Ported from CMTA/CMTAT `test/common/DebtModule/DebtModuleCommon.js`
//! at v3.3.0-rc3 (`658672f1`). MPL-2.0.
//! https://github.com/CMTA/CMTAT
//!
//! Reference structure: one `context('Debt Module test')` block, reproduced
//! here without the wrapper. Fixture values taken directly from the JS
//! `beforeEach`: `interestRate = 500` (5.00%), `parValue = 1000000`,
//! `minimumDenomination = 200`, `'CMTA'`/`'Capital Market'`/`'Guarantor A'`/
//! `'debtHolder A'` for the identifier, `'AAA'` for the rating, and the dated
//! strings below verbatim.
//!
//! # Where this port deliberately differs
//!
//! - **The role name.** JS's `this.admin` is not literally an "admin" here —
//!   it is whichever address the fixture granted `DEBT_ROLE` to, which is
//!   `TestEnv`'s `owner` on the owner-only path (no role provider).
//! - **The revert.** The reference asserts
//!   `AccessControlUnauthorizedAccount(address2, DEBT_ROLE)`; this contract has
//!   no per-role error code (`errors.rs`), so every unauthorised setter call
//!   surfaces the same `Error::Unauthorised` regardless of which role was
//!   missing.
//! - **`currencyContract`.** The JS fixture uses `0x000...dEaD` — an arbitrary
//!   non-zero address, not the zero-address "unset" sentinel — so it ports
//!   directly to `CurrencyContract::Contract(Address::generate(..))`; nothing
//!   about the sentinel
//!   question (divergence D-26) is exercised by this suite.
//! - **The event data.** `DebtLogEvent`/`DebtInstrumentLogEvent` are
//!   payload-free in the reference, same as here; only `to.emit(...)` is
//!   ported, not an `.withArgs(...)`, since there are no args on either
//!   side. `CreditEventsLogEvent` is the same shape on the reference, but
//!   this contract's `CreditEventsSet` carries the values (`events.rs`'s
//!   module doc comment) — ported as an extra, stronger assertion rather
//!   than a divergence, since it is additional coverage, not a mismatch.

#![allow(unused_imports)]

use soroban_sdk::{testutils::Address as _, Address, Env, Map, String, Symbol, TryFromVal, Val};

use cmtat_token::{
    CreditEvents, CurrencyContract, DebtIdentifier, DebtInformation, DebtInstrument, Error,
};

use crate::assert_err;
use crate::common::{last_event, topic_symbol, TestEnv};

fn fixture_debt_identifier(env: &Env) -> DebtIdentifier {
    DebtIdentifier {
        issuer_name: String::from_str(env, "CMTA"),
        issuer_description: String::from_str(env, "Capital Market"),
        guarantor: String::from_str(env, "Guarantor A"),
        debt_holder: String::from_str(env, "debtHolder A"),
    }
}

fn fixture_debt_instrument(env: &Env) -> DebtInstrument {
    DebtInstrument {
        interest_rate: 500, // Example: 5.00%
        par_value: 1_000_000,
        minimum_denomination: 200,
        maturity_date: String::from_str(env, "2025-12-31"),
        interest_schedule_format: String::from_str(env, "Semi-Annual"),
        interest_payment_date: String::from_str(env, "2024-06-30"),
        day_count_convention: String::from_str(env, "30/360"),
        business_day_convention: String::from_str(env, "Following"),
        issuance_date: String::from_str(env, "2024-01-01"),
        coupon_payment_frequency: String::from_str(env, "Semi-Annual"),
        currency_contract: CurrencyContract::Contract(Address::generate(env)),
        currency: String::from_str(env, "USDC"),
    }
}

fn fixture_debt(env: &Env) -> DebtInformation {
    DebtInformation {
        debt_identifier: fixture_debt_identifier(env),
        debt_instrument: fixture_debt_instrument(env),
    }
}

fn fixture_credit_events(env: &Env) -> CreditEvents {
    CreditEvents { flag_default: false, flag_redeemed: false, rating: String::from_str(env, "AAA") }
}

/// Assert the last event is `["<name>", actor]`, no data — the shape of
/// [`cmtat_token`]'s `DebtSet`/`DebtInstrumentSet`, mirroring the reference's
/// payload-free `DebtLogEvent`/`DebtInstrumentLogEvent`.
fn assert_actor_only_event(env: &Env, name: &str, actor: &Address) {
    let (topics, data) = last_event(env);
    assert_eq!(topics.len(), 2);
    assert_eq!(topic_symbol(env, &topics, 0), Symbol::new(env, name));
    assert_eq!(Address::try_from_val(env, &topics.get(1).unwrap()).unwrap(), *actor);
    let map = Map::<Symbol, Val>::try_from_val(env, &data).unwrap();
    assert!(map.is_empty());
}

/// Assert the last event is `["credit_events_set", actor]`, data
/// `{ flag_default, flag_redeemed, rating }`.
fn assert_credit_events_set_event(env: &Env, actor: &Address, expected: &CreditEvents) {
    let (topics, data) = last_event(env);
    assert_eq!(topics.len(), 2);
    assert_eq!(topic_symbol(env, &topics, 0), Symbol::new(env, "credit_events_set"));
    assert_eq!(Address::try_from_val(env, &topics.get(1).unwrap()).unwrap(), *actor);
    let map = Map::<Symbol, Val>::try_from_val(env, &data).unwrap();
    assert_eq!(
        bool::try_from_val(env, &map.get(Symbol::new(env, "flag_default")).unwrap()).unwrap(),
        expected.flag_default
    );
    assert_eq!(
        bool::try_from_val(env, &map.get(Symbol::new(env, "flag_redeemed")).unwrap()).unwrap(),
        expected.flag_redeemed
    );
    assert_eq!(
        String::try_from_val(env, &map.get(Symbol::new(env, "rating")).unwrap()).unwrap(),
        expected.rating
    );
}

// ===========================================================================
// context('Debt Module test')
// ===========================================================================

#[test]
fn test_can_set_and_get_debt_correctly() {
    let env = TestEnv::default();
    let debt_base = fixture_debt(&env.env);

    env.token.set_debt(&env.owner, &debt_base);

    assert_actor_only_event(&env.env, "debt_set", &env.owner);

    let debt = env.token.debt();
    // debt identifier
    assert_eq!(debt.debt_identifier.issuer_name, debt_base.debt_identifier.issuer_name);
    assert_eq!(
        debt.debt_identifier.issuer_description,
        debt_base.debt_identifier.issuer_description
    );
    assert_eq!(debt.debt_identifier.guarantor, debt_base.debt_identifier.guarantor);
    assert_eq!(debt.debt_identifier.debt_holder, debt_base.debt_identifier.debt_holder);
    // debt instrument
    assert_eq!(debt.debt_instrument.interest_rate, debt_base.debt_instrument.interest_rate);
    assert_eq!(debt.debt_instrument.par_value, debt_base.debt_instrument.par_value);
    assert_eq!(
        debt.debt_instrument.minimum_denomination,
        debt_base.debt_instrument.minimum_denomination
    );
    assert_eq!(debt.debt_instrument.maturity_date, debt_base.debt_instrument.maturity_date);
    assert_eq!(
        debt.debt_instrument.interest_schedule_format,
        debt_base.debt_instrument.interest_schedule_format
    );
    assert_eq!(
        debt.debt_instrument.interest_payment_date,
        debt_base.debt_instrument.interest_payment_date
    );
    assert_eq!(
        debt.debt_instrument.day_count_convention,
        debt_base.debt_instrument.day_count_convention
    );
    assert_eq!(
        debt.debt_instrument.business_day_convention,
        debt_base.debt_instrument.business_day_convention
    );
    assert_eq!(debt.debt_instrument.issuance_date, debt_base.debt_instrument.issuance_date);
    assert_eq!(
        debt.debt_instrument.coupon_payment_frequency,
        debt_base.debt_instrument.coupon_payment_frequency
    );
}

#[test]
fn test_can_set_and_get_debt_instrument_correctly() {
    let env = TestEnv::default();
    let debt_base = fixture_debt(&env.env);

    env.token.set_debt_instrument(&env.owner, &debt_base.debt_instrument);

    assert_actor_only_event(&env.env, "debt_instrument_set", &env.owner);

    let debt = env.token.debt();
    // debt instrument
    assert_eq!(debt.debt_instrument.interest_rate, debt_base.debt_instrument.interest_rate);
    assert_eq!(debt.debt_instrument.par_value, debt_base.debt_instrument.par_value);
    assert_eq!(
        debt.debt_instrument.minimum_denomination,
        debt_base.debt_instrument.minimum_denomination
    );
    assert_eq!(debt.debt_instrument.maturity_date, debt_base.debt_instrument.maturity_date);
    assert_eq!(
        debt.debt_instrument.interest_schedule_format,
        debt_base.debt_instrument.interest_schedule_format
    );
    assert_eq!(
        debt.debt_instrument.interest_payment_date,
        debt_base.debt_instrument.interest_payment_date
    );
    assert_eq!(
        debt.debt_instrument.day_count_convention,
        debt_base.debt_instrument.day_count_convention
    );
    assert_eq!(
        debt.debt_instrument.business_day_convention,
        debt_base.debt_instrument.business_day_convention
    );
    assert_eq!(debt.debt_instrument.issuance_date, debt_base.debt_instrument.issuance_date);
    assert_eq!(
        debt.debt_instrument.coupon_payment_frequency,
        debt_base.debt_instrument.coupon_payment_frequency
    );
}

#[test]
fn test_cannot_be_set_debt_without_debt_role() {
    let env = TestEnv::default();
    let debt_base = fixture_debt(&env.env);

    assert_err!(
        env.token.try_set_debt_instrument(&env.outsider, &debt_base.debt_instrument),
        Error::Unauthorised
    );

    // Without reason
    assert_err!(env.token.try_set_debt(&env.outsider, &debt_base), Error::Unauthorised);
}

#[test]
fn test_can_set_and_get_credit_events_correctly() {
    let env = TestEnv::default();
    let credit_events = fixture_credit_events(&env.env);

    env.token.set_credit_events(&env.owner, &credit_events);

    assert_credit_events_set_event(&env.env, &env.owner, &credit_events);

    let events = env.token.credit_events();
    assert_eq!(events.flag_default, credit_events.flag_default);
    assert_eq!(events.flag_redeemed, credit_events.flag_redeemed);
    assert_eq!(events.rating, credit_events.rating);
}

#[test]
fn test_cannot_be_set_credit_event_without_debt_role() {
    let env = TestEnv::default();
    let credit_events = fixture_credit_events(&env.env);

    assert_err!(
        env.token.try_set_credit_events(&env.outsider, &credit_events),
        Error::Unauthorised
    );
}
