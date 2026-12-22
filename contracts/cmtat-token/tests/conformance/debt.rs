//! Debt module — optional. Spec §3.2.5, items 33-36.
//!
//! > "A number of events may occur during the lifetime of a debt instrument.
//! > Contrary to corporate actions, some of these events typically involve
//! > third parties (e.g. a bond agent or a rating agency). The issuer may in
//! > such cases wish to delegate the relevant functions to the relevant third
//! > parties."
//!
//! Each of items 33-36 is annotated "(bond agent function)" in the spec — the
//! delegation rationale is part of the requirement, not colour.
//!
//! The attributes are **stored, not computed with**: dates, day-count and
//! business-day conventions are strings in the reference, and nothing performs
//! arithmetic on any of them. You cannot compute a coupon from a string date,
//! so an on-chain interest engine was never part of CMTAT and building one
//! would be invention rather than equivalence.

#![allow(unused_imports)]

use soroban_sdk::{testutils::Address as _, Address, String};

use cmtat_token::{
    CreditEvents, CurrencyContract, DebtIdentifier, DebtInformation, DebtInstrument,
};
use cmtat_types::roles;

use crate::common::TestEnv;

// ===========================================================================
// Item 33 — Flag as default
// ===========================================================================
// "The tokens are flagged as representing debt instruments in respect of which
//  the issuer has defaulted (bond agent function)."

#[test]
fn item_33_default_flag_can_be_set() {
    let env = TestEnv::default();
    let credit_events = CreditEvents {
        flag_default: true,
        flag_redeemed: false,
        rating: String::from_str(&env.env, ""),
    };

    // Panics on a contract error, so completing is the assertion that the
    // call succeeded; `item_33_default_flag_is_readable` checks the value.
    env.token.set_credit_events(&env.owner, &credit_events);
}

#[test]
fn item_33_default_flag_is_readable() {
    let env = TestEnv::default();
    let credit_events = CreditEvents {
        flag_default: true,
        flag_redeemed: false,
        rating: String::from_str(&env.env, ""),
    };
    env.token.set_credit_events(&env.owner, &credit_events);

    assert!(env.token.credit_events().flag_default);
}

/// "(bond agent function)" — the issuer may delegate it to a third party, so
/// the capability must be grantable to an address that is not the issuer.
#[test]
fn item_33_default_flag_can_be_set_by_a_delegated_bond_agent() {
    let env = TestEnv::builder().with_role_provider().build();
    let bond_agent = Address::generate(&env.env);
    env.grant_role(&bond_agent, roles::DEBT);
    let credit_events = CreditEvents {
        flag_default: true,
        flag_redeemed: false,
        rating: String::from_str(&env.env, ""),
    };

    // The bond agent holds only DEBT — no other role, and is not the owner —
    // and can still set the flag.
    env.token.set_credit_events(&bond_agent, &credit_events);

    assert!(env.token.credit_events().flag_default);
}

// ===========================================================================
// Item 34 — Remove default flag
// ===========================================================================
// "The tokens are no longer flagged as representing debt instruments in respect
//  of which the issuer has defaulted (bond agent function)."

#[test]
fn item_34_default_flag_can_be_cleared() {
    let env = TestEnv::default();
    env.token.set_credit_events(
        &env.owner,
        &CreditEvents {
            flag_default: true,
            flag_redeemed: false,
            rating: String::from_str(&env.env, ""),
        },
    );
    assert!(env.token.credit_events().flag_default);

    // Item 34 has no dedicated entry point: it is `set_credit_events` again,
    // this time with `flag_default: false`.
    env.token.set_credit_events(
        &env.owner,
        &CreditEvents {
            flag_default: false,
            flag_redeemed: false,
            rating: String::from_str(&env.env, ""),
        },
    );

    assert!(!env.token.credit_events().flag_default);
}

/// The reference exposes items 33-36 through a single
/// `setCreditEvents(CreditEvents)`, so clearing the default flag must leave the
/// other credit events untouched rather than resetting the struct.
#[test]
fn item_34_clearing_the_default_flag_leaves_other_credit_events_unchanged() {
    let env = TestEnv::default();
    let rating = String::from_str(&env.env, "AAA");
    env.token.set_credit_events(
        &env.owner,
        &CreditEvents { flag_default: true, flag_redeemed: true, rating: rating.clone() },
    );

    // The caller must resupply the fields they want kept — there is no
    // partial-update path, so this proves the *behaviour*, not that the
    // contract does the preserving for them.
    env.token.set_credit_events(
        &env.owner,
        &CreditEvents { flag_default: false, flag_redeemed: true, rating: rating.clone() },
    );

    let read = env.token.credit_events();
    assert!(!read.flag_default);
    assert!(read.flag_redeemed);
    assert_eq!(read.rating, rating);
}

// ===========================================================================
// Item 35 — Flag as redeemed
// ===========================================================================
// "The tokens are flagged as representing debt instruments that have been
//  redeemed (bond agent function)."

#[test]
fn item_35_redeemed_flag_can_be_set() {
    let env = TestEnv::default();
    let credit_events = CreditEvents {
        flag_default: false,
        flag_redeemed: true,
        rating: String::from_str(&env.env, ""),
    };

    env.token.set_credit_events(&env.owner, &credit_events);
}

#[test]
fn item_35_redeemed_flag_is_readable() {
    let env = TestEnv::default();
    let credit_events = CreditEvents {
        flag_default: false,
        flag_redeemed: true,
        rating: String::from_str(&env.env, ""),
    };
    env.token.set_credit_events(&env.owner, &credit_events);

    assert!(env.token.credit_events().flag_redeemed);
}

// ===========================================================================
// Item 36 — Set rating
// ===========================================================================
// "The tokens are flagged as representing debt instruments that have been given
//  a particular rating (bond agent)."

#[test]
fn item_36_rating_can_be_set() {
    let env = TestEnv::default();
    let rating = String::from_str(&env.env, "AAA");
    let credit_events = CreditEvents { flag_default: false, flag_redeemed: false, rating };

    env.token.set_credit_events(&env.owner, &credit_events);
}

#[test]
fn item_36_rating_is_readable() {
    let env = TestEnv::default();
    let rating = String::from_str(&env.env, "AAA");
    env.token.set_credit_events(
        &env.owner,
        &CreditEvents { flag_default: false, flag_redeemed: false, rating: rating.clone() },
    );

    assert_eq!(env.token.credit_events().rating, rating);
}

#[test]
fn item_36_rating_can_be_updated() {
    let env = TestEnv::default();
    env.token.set_credit_events(
        &env.owner,
        &CreditEvents {
            flag_default: false,
            flag_redeemed: false,
            rating: String::from_str(&env.env, "AAA"),
        },
    );
    assert_eq!(env.token.credit_events().rating, String::from_str(&env.env, "AAA"));

    let updated = String::from_str(&env.env, "BBB");
    env.token.set_credit_events(
        &env.owner,
        &CreditEvents { flag_default: false, flag_redeemed: false, rating: updated.clone() },
    );

    assert_eq!(env.token.credit_events().rating, updated);
}

// ===========================================================================
// Debt attributes — spec §3.1.1, "Additional attributes applicable to tokens
// used for debt securities". No item numbers; equivalency IDs 48-61.
// ===========================================================================
// "• Guarantor identifier (if applicable) • Debtholder representative
//  identifier (if applicable) • Unique identifier / hash (if applicable)
//  • Issuance date • Currency of payments (if applicable) • Par value
//  (principal amount) (if applicable) • Minimum denomination (if applicable)
//  • Maturity date (if applicable) • Interest rate (if applicable) • Coupon
//  payment frequency (if applicable) • Interest schedule format (if
//  applicable) … • Interest payment date … • Day count convention • Business
//  day convention"

fn fixture_instrument(env: &TestEnv) -> DebtInstrument {
    DebtInstrument {
        interest_rate: 500,
        par_value: 1_000_000,
        minimum_denomination: 200,
        issuance_date: String::from_str(&env.env, "2024-01-01"),
        maturity_date: String::from_str(&env.env, "2025-12-31"),
        coupon_payment_frequency: String::from_str(&env.env, "Semi-Annual"),
        interest_schedule_format: String::from_str(&env.env, "Semi-Annual"),
        interest_payment_date: String::from_str(&env.env, "2024-06-30"),
        day_count_convention: String::from_str(&env.env, "30/360"),
        business_day_convention: String::from_str(&env.env, "Following"),
        currency: String::from_str(&env.env, "USDC"),
        currency_contract: CurrencyContract::Contract(Address::generate(&env.env)),
    }
}

fn fixture_identifier(env: &TestEnv) -> DebtIdentifier {
    DebtIdentifier {
        issuer_name: String::from_str(&env.env, "CMTA"),
        issuer_description: String::from_str(&env.env, "Capital Market"),
        guarantor: String::from_str(&env.env, "Guarantor A"),
        debt_holder: String::from_str(&env.env, "debtHolder A"),
    }
}

#[test]
fn attr_debt_instrument_attributes_are_readable() {
    let env = TestEnv::default();
    let instrument = fixture_instrument(&env);

    env.token.set_debt_instrument(&env.owner, &instrument);

    let read = env.token.debt().debt_instrument;
    assert_eq!(read, instrument);
}

#[test]
fn attr_debt_identifier_attributes_are_readable() {
    let env = TestEnv::default();
    let debt = DebtInformation {
        debt_identifier: fixture_identifier(&env),
        debt_instrument: fixture_instrument(&env),
    };

    env.token.set_debt(&env.owner, &debt);

    let read = env.token.debt().debt_identifier;
    assert_eq!(read, debt.debt_identifier);
}

/// "(if applicable)" on almost every bullet: a token that is not a debt
/// instrument leaves them unset, and reading them must not fail.
#[test]
fn attr_debt_attributes_are_absent_by_default() {
    let env = TestEnv::default();

    let debt = env.token.debt();
    assert_eq!(debt.debt_identifier.issuer_name, String::from_str(&env.env, ""));
    assert_eq!(debt.debt_identifier.issuer_description, String::from_str(&env.env, ""));
    assert_eq!(debt.debt_identifier.guarantor, String::from_str(&env.env, ""));
    assert_eq!(debt.debt_identifier.debt_holder, String::from_str(&env.env, ""));

    assert_eq!(debt.debt_instrument.interest_rate, 0);
    assert_eq!(debt.debt_instrument.par_value, 0);
    assert_eq!(debt.debt_instrument.minimum_denomination, 0);
    assert_eq!(debt.debt_instrument.issuance_date, String::from_str(&env.env, ""));
    assert_eq!(debt.debt_instrument.maturity_date, String::from_str(&env.env, ""));
    assert_eq!(debt.debt_instrument.coupon_payment_frequency, String::from_str(&env.env, ""));
    assert_eq!(debt.debt_instrument.interest_schedule_format, String::from_str(&env.env, ""));
    assert_eq!(debt.debt_instrument.interest_payment_date, String::from_str(&env.env, ""));
    assert_eq!(debt.debt_instrument.day_count_convention, String::from_str(&env.env, ""));
    assert_eq!(debt.debt_instrument.business_day_convention, String::from_str(&env.env, ""));
    assert_eq!(debt.debt_instrument.currency, String::from_str(&env.env, ""));
    assert_eq!(debt.debt_instrument.currency_contract, CurrencyContract::Unset);
}
