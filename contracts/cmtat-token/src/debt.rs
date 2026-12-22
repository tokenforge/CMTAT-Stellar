//! Debt module — optional. Spec §3.2.5, items 33-36, plus the §3.1.1 debt
//! attributes.
//!
//! > "A number of events may occur during the lifetime of a debt instrument.
//! > Contrary to corporate actions, some of these events typically involve
//! > third parties (e.g. a bond agent or a rating agency). The issuer may in
//! > such cases wish to delegate the relevant functions to the relevant third
//! > parties."
//!
//! Each of items 33-36 is annotated "(bond agent function)" in the spec — the
//! delegation rationale is part of the requirement, not colour, which is why
//! [`roles::DEBT`] is its own grantable role rather than folded into `ADMIN`.
//!
//! The attributes are **stored, not computed with**: dates, day-count and
//! business-day conventions are strings in the reference, and nothing performs
//! arithmetic on any of them. You cannot compute a coupon from a string date,
//! so an on-chain interest engine was never part of CMTAT and building one
//! would be invention rather than equivalence.
//!
//! # Reference
//!
//! `contracts/modules/wrapper/options/DebtModule.sol` (the three setters and
//! two getters), `contracts/interfaces/modules/IDebtModule.sol` (the three
//! events), `contracts/interfaces/tokenization/ICMTAT.sol` (the
//! `CreditEvents`/`DebtIdentifier`/`DebtInstrument`/`DebtInformation` structs,
//! which live in `crate::config`). Pinned at `CMTA/CMTAT` v3.3.0-rc3
//! (`658672f1`).
//!
//! # One function per item-group, not one function per item
//!
//! There is no `flag_default`/`remove_default_flag`/`flag_redeemed` entry
//! point for each of items 33-35: the reference exposes all three through a
//! single `setCreditEvents(CreditEvents)`, and item 34 ("remove default
//! flag") is simply `set_credit_events` called with `flag_default: false`.
//! Do not invent narrower entry points — the caller reconstructs the whole
//! struct, and nothing on this side preserves the untouched fields for them
//! (`tests/conformance/debt.rs`'s
//! `item_34_clearing_the_default_flag_leaves_other_credit_events_unchanged`
//! is the test proving the caller must do this themselves).
//!
//! # Plain writes, no guards but the role check
//!
//! The reference's docstring on `setCreditEvents` warns "the values of all
//! attributes will be changed even if the new values are the same as the
//! current ones" — a plain write, not a change-detecting one, and every call
//! emits its event regardless. All three setters here are the same: no
//! pause, deactivation or freeze check, matching the reference, whose only
//! modifier on any of the three is `onlyDebtManager`.
//!
//! # `set_debt_instrument` replaces only the instrument half
//!
//! The reference writes `$._debt.debtInstrument = debtInstrument_` — the
//! `debtIdentifier` already stored survives untouched. This reads the stored
//! [`DebtInformation`] (or an empty one), replaces just its `debt_instrument`,
//! and writes the whole struct back.

use soroban_sdk::{contractimpl, Address, Env};

use cmtat_types::roles;

use crate::config::{CreditEvents, DebtInformation, DebtInstrument};
use crate::errors::Error;
use crate::storage::{get_instance, set_instance, InstanceKey};
use crate::{auth, events, ttl, CmtatToken, CmtatTokenArgs, CmtatTokenClient};

/// The stored debt information, or an empty one if nothing has been set yet.
/// Never fails: spec §3.1.1's debt bullets are all "(if applicable)", so a
/// non-debt token must read back cleanly.
fn stored_debt(e: &Env) -> DebtInformation {
    get_instance(e, &InstanceKey::Debt).unwrap_or_else(|| DebtInformation::empty(e))
}

/// The stored credit events, or an empty one if nothing has been set yet.
fn stored_credit_events(e: &Env) -> CreditEvents {
    get_instance(e, &InstanceKey::CreditEvents).unwrap_or_else(|| CreditEvents::empty(e))
}

#[contractimpl]
impl CmtatToken {
    /// Items 33-35: set the default flag, redeemed flag, and rating, all at
    /// once. Requires `DEBT_ROLE`. Always overwrites and emits its event,
    /// even if unchanged (see module doc — reconstruct the whole struct;
    /// untouched fields are not preserved for you).
    pub fn set_credit_events(e: Env, caller: Address, events: CreditEvents) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &caller, roles::DEBT)?;
        // The debt attributes are 13 of the 20 strings in instance storage —
        // the largest share of the surface the string cap exists to bound.
        // Capping the seven in `attributes.rs` and not these would have left the
        // guard decorative. See `crate::config::MAX_STRING_LEN`.
        events.require_string_lens()?;

        set_instance(&e, &InstanceKey::CreditEvents, &events);

        crate::events::CreditEventsSet {
            actor: caller,
            flag_default: events.flag_default,
            flag_redeemed: events.flag_redeemed,
            rating: events.rating,
        }
        .publish(&e);
        Ok(())
    }

    /// Items 33-36's flags and rating. Never fails — reads back
    /// [`CreditEvents::empty`] on a token where nothing has been set.
    pub fn credit_events(e: Env) -> CreditEvents {
        ttl::extend_instance(&e);
        stored_credit_events(&e)
    }

    /// Set the whole debt information: identifier and instrument together.
    /// Requires `DEBT_ROLE`. Always overwrites and emits its event, even if
    /// unchanged.
    pub fn set_debt(e: Env, caller: Address, debt: DebtInformation) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &caller, roles::DEBT)?;
        debt.require_string_lens()?;

        set_instance(&e, &InstanceKey::Debt, &debt);

        events::DebtSet { actor: caller }.publish(&e);
        Ok(())
    }

    /// The stored debt information. Never fails — reads back
    /// [`DebtInformation::empty`] on a non-debt token.
    pub fn debt(e: Env) -> DebtInformation {
        ttl::extend_instance(&e);
        stored_debt(&e)
    }

    // The reference: `$._debt.debtInstrument = debtInstrument_` — see the
    // module doc comment's "`set_debt_instrument` replaces only the
    // instrument half" section.
    /// Replace only the debt instrument half of the stored debt information;
    /// the debt identifier is left as previously set. Requires `DEBT_ROLE`.
    /// Always overwrites and emits its event, even if unchanged.
    pub fn set_debt_instrument(
        e: Env,
        caller: Address,
        instrument: DebtInstrument,
    ) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &caller, roles::DEBT)?;
        instrument.require_string_lens()?;

        let mut debt = stored_debt(&e);
        debt.debt_instrument = instrument;
        set_instance(&e, &InstanceKey::Debt, &debt);

        events::DebtInstrumentSet { actor: caller }.publish(&e);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Unit tests — role gating, event shapes, the instrument/identifier split
// ---------------------------------------------------------------------------
//
// Conformance for items 33-36 and the debt attributes lives in
// `tests/conformance/debt.rs`; the reference port lives in
// `tests/reference/debt_module_common.rs`. What belongs here: both
// authorisation paths, a holder of a *different* role denied (guarding
// against the "any role passes" false-pass trap), the instrument/identifier
// split, and getters on a fresh token.

#[cfg(test)]
mod test {
    use soroban_sdk::{
        contract, contractimpl,
        testutils::{Address as _, Events as _},
        Address, Env, Event, String,
    };

    use cmtat_types::roles;

    use crate::config::{
        CreditEvents, DebtIdentifier, DebtInformation, DebtInstrument, TokenAttributes, TokenConfig,
    };
    use crate::errors::Error;
    use crate::storage::{set_instance, InstanceKey};
    use crate::CmtatToken;

    /// A stand-in for `p55-adapter`, duplicated from `tests/common/mod.rs` —
    /// unit tests in the library crate cannot reach the integration test
    /// harness. See `attributes.rs`'s copy for the same note.
    #[contract]
    struct MockRoleProvider;

    #[contractimpl]
    impl MockRoleProvider {
        pub fn set_role(e: Env, account: Address, role_id: u64, granted: bool) {
            e.storage().persistent().set(&(account, role_id), &granted);
        }
        pub fn has_role(e: Env, account: Address, role_id: u64) -> bool {
            e.storage().persistent().get(&(account, role_id)).unwrap_or(false)
        }
    }

    struct Ctx {
        env: Env,
        address: Address,
        owner: Address,
        outsider: Address,
        /// `Some` only when the test built with a role provider configured.
        provider: Option<Address>,
    }

    impl Ctx {
        fn with<T>(&self, f: impl FnOnce() -> T) -> T {
            self.env.as_contract(&self.address, f)
        }

        /// Grant `role_id` to `account` through the configured provider.
        fn grant(&self, account: &Address, role_id: u64) {
            let provider = self.provider.clone().expect("built without .with_role_provider()");
            self.env.as_contract(&provider, || {
                MockRoleProvider::set_role(self.env.clone(), account.clone(), role_id, true);
            });
        }
    }

    fn build(with_provider: bool) -> Ctx {
        let env = Env::default();
        env.mock_all_auths();
        let owner = Address::generate(&env);
        let outsider = Address::generate(&env);
        let attributes = TokenAttributes {
            name: String::from_str(&env, "Test"),
            symbol: String::from_str(&env, "TST"),
            decimals: 0,
            token_id: String::from_str(&env, ""),
        };
        let address = env.register(
            CmtatToken,
            (owner.clone(), None::<Address>, attributes, TokenConfig::reference_default()),
        );

        let provider = if with_provider {
            let provider_address = env.register(MockRoleProvider, ());
            env.as_contract(&address, || {
                set_instance(&env, &InstanceKey::RoleProvider, &Some(provider_address.clone()));
            });
            Some(provider_address)
        } else {
            None
        };

        Ctx { env, address, owner, outsider, provider }
    }

    /// See `attributes.rs`'s copy for the reasoning: compares against the
    /// contract's own `Event::topics`/`Event::data`, so this checks the
    /// actual publish, not a hand re-derivation of it.
    fn assert_only_event<E: Event>(c: &Ctx, expected: E) {
        let expected_events = soroban_sdk::vec![
            &c.env,
            (c.address.clone(), expected.topics(&c.env), expected.data(&c.env))
        ];
        assert_eq!(c.env.events().all(), expected_events);
    }

    fn sample_credit_events(env: &Env) -> CreditEvents {
        CreditEvents {
            flag_default: true,
            flag_redeemed: false,
            rating: String::from_str(env, "AAA"),
        }
    }

    fn sample_debt_identifier(env: &Env) -> DebtIdentifier {
        DebtIdentifier {
            issuer_name: String::from_str(env, "CMTA"),
            issuer_description: String::from_str(env, "Capital Market"),
            guarantor: String::from_str(env, "Guarantor A"),
            debt_holder: String::from_str(env, "debtHolder A"),
        }
    }

    fn sample_debt_instrument(env: &Env) -> DebtInstrument {
        DebtInstrument {
            interest_rate: 500,
            par_value: 1_000_000,
            minimum_denomination: 200,
            issuance_date: String::from_str(env, "2024-01-01"),
            maturity_date: String::from_str(env, "2025-12-31"),
            coupon_payment_frequency: String::from_str(env, "Semi-Annual"),
            interest_schedule_format: String::from_str(env, "Semi-Annual"),
            interest_payment_date: String::from_str(env, "2024-06-30"),
            day_count_convention: String::from_str(env, "30/360"),
            business_day_convention: String::from_str(env, "Following"),
            currency: String::from_str(env, "USDC"),
            currency_contract: crate::config::CurrencyContract::Unset,
        }
    }

    fn sample_debt(env: &Env) -> DebtInformation {
        DebtInformation {
            debt_identifier: sample_debt_identifier(env),
            debt_instrument: sample_debt_instrument(env),
        }
    }

    // -----------------------------------------------------------------------
    // set_credit_events / credit_events — DEBT role
    // -----------------------------------------------------------------------

    #[test]
    fn set_credit_events_owner_only_path() {
        let c = build(false);
        let events = sample_credit_events(&c.env);
        c.with(|| {
            assert_eq!(
                CmtatToken::set_credit_events(c.env.clone(), c.owner.clone(), events.clone()),
                Ok(())
            );
            assert_eq!(CmtatToken::credit_events(c.env.clone()), events);
            assert_eq!(
                CmtatToken::set_credit_events(c.env.clone(), c.outsider.clone(), events.clone()),
                Err(Error::Unauthorised)
            );
        });
    }

    #[test]
    fn set_credit_events_role_provider_path() {
        let c = build(true);
        let holder = Address::generate(&c.env);
        c.grant(&holder, roles::DEBT);
        let events = sample_credit_events(&c.env);
        c.with(|| {
            assert_eq!(
                CmtatToken::set_credit_events(c.env.clone(), holder, events.clone()),
                Ok(())
            );
            // With a provider configured, the owner holds no roles.
            assert_eq!(
                CmtatToken::set_credit_events(c.env.clone(), c.owner.clone(), events),
                Err(Error::Unauthorised)
            );
        });
    }

    /// Guards against proving only "no role -> denied": a holder of a
    /// *different* role must be refused too, not just an outsider holding
    /// nothing.
    #[test]
    fn set_credit_events_denies_a_holder_of_a_different_role() {
        let c = build(true);
        let pauser = Address::generate(&c.env);
        c.grant(&pauser, roles::PAUSER);
        let events = sample_credit_events(&c.env);
        c.with(|| {
            assert_eq!(
                CmtatToken::set_credit_events(c.env.clone(), pauser, events),
                Err(Error::Unauthorised)
            );
        });
    }

    #[test]
    fn set_credit_events_emits_its_event() {
        let c = build(false);
        let events = sample_credit_events(&c.env);
        c.with(|| {
            CmtatToken::set_credit_events(c.env.clone(), c.owner.clone(), events.clone()).unwrap();
        });
        assert_only_event(
            &c,
            crate::events::CreditEventsSet {
                actor: c.owner.clone(),
                flag_default: events.flag_default,
                flag_redeemed: events.flag_redeemed,
                rating: events.rating,
            },
        );
    }

    #[test]
    fn credit_events_getter_returns_empty_by_default() {
        let c = build(false);
        c.with(|| {
            assert_eq!(CmtatToken::credit_events(c.env.clone()), CreditEvents::empty(&c.env));
        });
    }

    // -----------------------------------------------------------------------
    // set_debt / debt — DEBT role
    // -----------------------------------------------------------------------

    #[test]
    fn set_debt_owner_only_path() {
        let c = build(false);
        let debt = sample_debt(&c.env);
        c.with(|| {
            assert_eq!(CmtatToken::set_debt(c.env.clone(), c.owner.clone(), debt.clone()), Ok(()));
            assert_eq!(CmtatToken::debt(c.env.clone()), debt);
            assert_eq!(
                CmtatToken::set_debt(c.env.clone(), c.outsider.clone(), debt),
                Err(Error::Unauthorised)
            );
        });
    }

    #[test]
    fn set_debt_role_provider_path() {
        let c = build(true);
        let holder = Address::generate(&c.env);
        c.grant(&holder, roles::DEBT);
        let debt = sample_debt(&c.env);
        c.with(|| {
            assert_eq!(CmtatToken::set_debt(c.env.clone(), holder, debt.clone()), Ok(()));
            assert_eq!(
                CmtatToken::set_debt(c.env.clone(), c.owner.clone(), debt),
                Err(Error::Unauthorised)
            );
        });
    }

    #[test]
    fn set_debt_denies_a_holder_of_a_different_role() {
        let c = build(true);
        let pauser = Address::generate(&c.env);
        c.grant(&pauser, roles::PAUSER);
        let debt = sample_debt(&c.env);
        c.with(|| {
            assert_eq!(CmtatToken::set_debt(c.env.clone(), pauser, debt), Err(Error::Unauthorised));
        });
    }

    #[test]
    fn set_debt_emits_its_event() {
        let c = build(false);
        let debt = sample_debt(&c.env);
        c.with(|| {
            CmtatToken::set_debt(c.env.clone(), c.owner.clone(), debt).unwrap();
        });
        assert_only_event(&c, crate::events::DebtSet { actor: c.owner.clone() });
    }

    #[test]
    fn debt_getter_returns_empty_by_default() {
        let c = build(false);
        c.with(|| {
            assert_eq!(CmtatToken::debt(c.env.clone()), DebtInformation::empty(&c.env));
        });
    }

    // -----------------------------------------------------------------------
    // set_debt_instrument — DEBT role, preserves the identifier half
    // -----------------------------------------------------------------------

    #[test]
    fn set_debt_instrument_owner_only_path() {
        let c = build(false);
        let instrument = sample_debt_instrument(&c.env);
        c.with(|| {
            assert_eq!(
                CmtatToken::set_debt_instrument(c.env.clone(), c.owner.clone(), instrument.clone()),
                Ok(())
            );
            assert_eq!(CmtatToken::debt(c.env.clone()).debt_instrument, instrument);
            assert_eq!(
                CmtatToken::set_debt_instrument(c.env.clone(), c.outsider.clone(), instrument),
                Err(Error::Unauthorised)
            );
        });
    }

    #[test]
    fn set_debt_instrument_role_provider_path() {
        let c = build(true);
        let holder = Address::generate(&c.env);
        c.grant(&holder, roles::DEBT);
        let instrument = sample_debt_instrument(&c.env);
        c.with(|| {
            assert_eq!(
                CmtatToken::set_debt_instrument(c.env.clone(), holder, instrument.clone()),
                Ok(())
            );
            assert_eq!(
                CmtatToken::set_debt_instrument(c.env.clone(), c.owner.clone(), instrument),
                Err(Error::Unauthorised)
            );
        });
    }

    #[test]
    fn set_debt_instrument_denies_a_holder_of_a_different_role() {
        let c = build(true);
        let pauser = Address::generate(&c.env);
        c.grant(&pauser, roles::PAUSER);
        let instrument = sample_debt_instrument(&c.env);
        c.with(|| {
            assert_eq!(
                CmtatToken::set_debt_instrument(c.env.clone(), pauser, instrument),
                Err(Error::Unauthorised)
            );
        });
    }

    #[test]
    fn set_debt_instrument_emits_its_event() {
        let c = build(false);
        let instrument = sample_debt_instrument(&c.env);
        c.with(|| {
            CmtatToken::set_debt_instrument(c.env.clone(), c.owner.clone(), instrument).unwrap();
        });
        assert_only_event(&c, crate::events::DebtInstrumentSet { actor: c.owner.clone() });
    }

    /// Delete-the-guard candidate: replace `debt.debt_instrument = instrument`
    /// with a fresh `DebtInformation` in `set_debt_instrument` and this must
    /// start failing — the reference writes only
    /// `$._debt.debtInstrument = debtInstrument_`, leaving `debtIdentifier`
    /// untouched.
    #[test]
    fn set_debt_instrument_preserves_the_previously_set_debt_identifier() {
        let c = build(false);
        let identifier = sample_debt_identifier(&c.env);
        let first_instrument = sample_debt_instrument(&c.env);
        // Two separate `as_contract` entries — not two calls chained inside
        // one — because the mocked-auth host tracks `require_auth` per
        // top-level invocation: a second `caller.require_auth()` for the same
        // address inside one still-open frame trips `Error(Auth,
        // ExistingValue)`, which every other privileged entry point in this
        // contract also avoids by going through a real client call.
        c.with(|| {
            CmtatToken::set_debt(
                c.env.clone(),
                c.owner.clone(),
                DebtInformation {
                    debt_identifier: identifier.clone(),
                    debt_instrument: first_instrument,
                },
            )
            .unwrap();
        });

        let mut replacement = sample_debt_instrument(&c.env);
        replacement.interest_rate = 750;
        c.with(|| {
            CmtatToken::set_debt_instrument(c.env.clone(), c.owner.clone(), replacement.clone())
                .unwrap();
        });

        c.with(|| {
            let stored = CmtatToken::debt(c.env.clone());
            assert_eq!(stored.debt_identifier, identifier);
            assert_eq!(stored.debt_instrument, replacement);
        });
    }

    /// D-26: `currency_contract` is an enum so that a misspelt key fails the
    /// call. From soroban-sdk 28 a struct argument decodes tolerantly (CAP-86):
    /// an unknown key is dropped and a missing `Option` field reads as `None`.
    /// Sent with its key misspelt, the field is missing — which an `Option`
    /// would have absorbed silently, and this enum does not.
    #[test]
    fn a_misspelt_currency_contract_key_is_refused_not_read_as_unset() {
        use soroban_sdk::{vec, IntoVal, Map, Symbol, TryFromVal, Val};

        let c = build(false);
        let mut instrument = sample_debt_instrument(&c.env);
        instrument.currency_contract =
            crate::config::CurrencyContract::Contract(Address::generate(&c.env));
        let as_val: Val = instrument.into_val(&c.env);
        let mut map: Map<Symbol, Val> = Map::try_from_val(&c.env, &as_val).unwrap();
        let field = Symbol::new(&c.env, "currency_contract");
        let value = map.get(field.clone()).unwrap();
        map.remove(field);
        map.set(Symbol::new(&c.env, "currency_contrakt"), value);

        let args = vec![&c.env, c.owner.into_val(&c.env), map.into_val(&c.env)];
        let result = c.env.try_invoke_contract::<Val, soroban_sdk::Error>(
            &c.address,
            &Symbol::new(&c.env, "set_debt_instrument"),
            args,
        );
        assert!(result.is_err(), "a misspelt currency_contract key must not decode");
        c.with(|| {
            let stored: Option<DebtInformation> =
                crate::storage::get_instance(&c.env, &InstanceKey::Debt);
            assert!(stored.is_none(), "and nothing is stored");
        });
    }
}
