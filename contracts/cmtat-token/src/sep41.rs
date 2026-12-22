//! SEP-41 surface: the token interface every Stellar wallet and indexer
//! assumes (`CONTRIBUTING.md`'s hard constraint), plus the one platform addition
//! that has to sit beside it.
//!
//! # This file owns all ten SEP-41 members
//!
//! [`soroban_sdk::token::TokenInterface`] is one trait; a Rust `impl` block
//! cannot be split across files, so this file implements every
//! member even though several belong to other modules by *feature*:
//! `decimals`, `name` and `symbol` read attributes whose setters live in the
//! attributes module, and `burn` / `burn_from` carry item 41's self-cancellation
//! and holder-approved cancellation, whose conformance tests belong to
//! that module too. Their bodies are complete here — implementing the SDK's own trait
//! rather than hand-writing ten functions makes signature compatibility a
//! compiler guarantee instead of a review item. The paths this file owns by
//! feature are items 1, 2, 3 and 42.
//!
//! `total_supply` is not one of the ten — the trait has no such function — so
//! it is exposed from a second `#[contractimpl]` block as a platform-specific
//! addition, matching OpenZeppelin's `FungibleToken::total_supply` precedent.
//!
//! # Trait methods cannot return `Result`
//!
//! `TokenInterface`'s signatures come straight from the SDK, which is the
//! point: SEP-41 compatibility is then enforced by the compiler rather than by
//! review. The cost is that a failed guard or a failed accounting step has
//! nowhere to return an `Err` to, so every fallible internal call here funnels
//! through [`unwrap_or_panic`], which turns it into `panic_with_error!`. The
//! error crosses the wire identically either way; the generated `try_*` client
//! still yields `Err(Ok(Error::X))`.
//!
//! # Every balance change goes through `balance::update`
//!
//! Guards are the named `validate_*` functions in [`crate::validate`], called
//! explicitly and in the order that file documents — this file does not
//! reorder or add to that pipeline. The caller emits the event; `update` never
//! does, because the correct shape differs by operation.

use soroban_sdk::{
    contractimpl, panic_with_error, token::TokenInterface, Address, Env, MuxedAddress, String,
};

use cmtat_types::TransferKind;

use crate::config::TokenAttributes;
use crate::errors::Error;
use crate::storage::{get_instance, InstanceKey};
use crate::{
    allowance, balance, events, ttl, validate, CmtatToken, CmtatTokenArgs, CmtatTokenClient,
};

/// Every `TokenInterface` method is `Result`-free by signature. This is the
/// one seam where a failed guard or a failed accounting step gets resolved
/// into the same contract error a `Result`-returning entry point would have
/// produced.
fn unwrap_or_panic<T>(e: &Env, result: Result<T, Error>) -> T {
    match result {
        Ok(value) => value,
        Err(err) => panic_with_error!(e, err),
    }
}

/// The constructor always writes this before the contract is reachable
/// (`storage::is_initialised`), so the panic path is unreachable for a
/// normally deployed instance — kept explicit rather than `.unwrap()` so an
/// auditor sees which named error would fire if that ever stopped holding.
fn attributes(e: &Env) -> TokenAttributes {
    get_instance(e, &InstanceKey::Attributes)
        .unwrap_or_else(|| panic_with_error!(e, Error::NotInitialised))
}

#[contractimpl]
impl TokenInterface for CmtatToken {
    fn allowance(env: Env, from: Address, spender: Address) -> i128 {
        ttl::extend_instance(&env);
        allowance::allowance(&env, &from, &spender)
    }

    // `validate_approve` and `set_allowance` already implement the
    // zero-amount carve-out; this is only the wiring.
    /// Item 42. A zero amount is a revocation and always succeeds — paused,
    /// frozen on either side, or with an expiry already in the past.
    fn approve(env: Env, from: Address, spender: Address, amount: i128, live_until_ledger: u32) {
        ttl::extend_instance(&env);
        from.require_auth();
        unwrap_or_panic(&env, validate::validate_approve(&env, &from, &spender, amount));
        unwrap_or_panic(
            &env,
            allowance::set_allowance(&env, &from, &spender, amount, live_until_ledger),
        );
        events::approve(&env, &from, &spender, amount, live_until_ledger);
    }

    /// Item 2.
    fn balance(env: Env, id: Address) -> i128 {
        ttl::extend_instance(&env);
        balance::balance(&env, &id)
    }

    /// Item 3.
    fn transfer(env: Env, from: Address, to: MuxedAddress, amount: i128) {
        ttl::extend_instance(&env);
        from.require_auth();

        // Resolved before any guard: a muxed recipient must not escape
        // enforcement, and the id has to survive to the event or the
        // off-chain sub-account attribution is lost.
        let to_addr = to.address();
        let to_muxed_id = to.id();

        let from_snapshot = balance::account_snapshot(&env, &from);
        let to_snapshot = balance::account_snapshot(&env, &to_addr);

        unwrap_or_panic(
            &env,
            validate::validate_transfer(
                &env,
                &from_snapshot,
                &to_snapshot,
                amount,
                &TransferKind::Standard,
            ),
        );
        unwrap_or_panic(&env, balance::update(&env, Some(&from), Some(&to_addr), amount));
        events::transfer(&env, &from, &to_addr, amount, to_muxed_id);
    }

    /// Item 3, delegated path.
    fn transfer_from(env: Env, spender: Address, from: Address, to: Address, amount: i128) {
        ttl::extend_instance(&env);
        spender.require_auth();

        let from_snapshot = balance::account_snapshot(&env, &from);
        let to_snapshot = balance::account_snapshot(&env, &to);

        // The spender comes out of the kind rather than a parameter of its
        // own — see `validate::validate_transfer`'s docs on why passing it
        // separately would let the freeze check and the rule engine be told
        // about different addresses.
        let kind = TransferKind::Delegated(spender.clone());
        unwrap_or_panic(
            &env,
            validate::validate_transfer(&env, &from_snapshot, &to_snapshot, amount, &kind),
        );
        unwrap_or_panic(&env, allowance::spend_allowance(&env, &from, &spender, amount));
        unwrap_or_panic(&env, balance::update(&env, Some(&from), Some(&to), amount));
        events::transfer(&env, &from, &to, amount, None);
    }

    // SEP-41 declares `burn` holder-authorised; in CMTAT Solidity a holder
    // does not cancel their own securities (divergence D-14).
    // The reference's `burn(uint256)` asks for `BURNER_SELF_ROLE` and
    // `whenNotPaused`; `allow_self_burn` grants the role to every holder. The
    // permission is checked first, as the reference's modifier is.
    /// Items 5 and 41. Cancels the caller's own tokens. **Refused** with
    /// `SelfBurnNotPermitted`, unless `from` holds the `burner_self` role or
    /// the issuer enabled `allow_self_burn`. Refused while paused.
    fn burn(env: Env, from: Address, amount: i128) {
        ttl::extend_instance(&env);
        from.require_auth();

        unwrap_or_panic(&env, validate::require_self_burn_permitted(&env, &from));
        let from_snapshot = balance::account_snapshot(&env, &from);
        unwrap_or_panic(
            &env,
            validate::validate_burn(&env, &from_snapshot, amount, true, &TransferKind::Standard),
        );
        unwrap_or_panic(&env, balance::update(&env, Some(&from), None, amount));
        events::burn(&env, &from, amount);
    }

    // The reference's `burnFrom` asks for `BURNER_FROM_ROLE` on the caller,
    // the spender, and `whenNotPaused`, then spends the allowance (D-4). The
    // role is the issuer's authorisation; the allowance is the holder's.
    /// Items 5, 41 and 42. Cancels `from`'s tokens against `spender`'s
    /// allowance. `spender` needs the `burner_from` role, else
    /// `Unauthorised`. Refused while paused.
    fn burn_from(env: Env, spender: Address, from: Address, amount: i128) {
        ttl::extend_instance(&env);
        spender.require_auth();

        unwrap_or_panic(&env, validate::require_burner_from(&env, &spender));
        let from_snapshot = balance::account_snapshot(&env, &from);
        unwrap_or_panic(
            &env,
            validate::validate_burn(
                &env,
                &from_snapshot,
                amount,
                true,
                &TransferKind::Delegated(spender.clone()),
            ),
        );
        unwrap_or_panic(&env, allowance::spend_allowance(&env, &from, &spender, amount));
        unwrap_or_panic(&env, balance::update(&env, Some(&from), None, amount));
        events::burn(&env, &from, amount);
    }

    /// Item 11. Irrevocable after construction; the setter does not exist.
    fn decimals(env: Env) -> u32 {
        ttl::extend_instance(&env);
        attributes(&env).decimals
    }

    // The mutable setter belongs to the attributes package.
    /// Not a spec item; SEP-41 requires it regardless.
    fn name(env: Env) -> String {
        ttl::extend_instance(&env);
        attributes(&env).name
    }

    // The mutable setter belongs to the attributes package.
    /// Not a spec item; SEP-41 requires it regardless.
    fn symbol(env: Env) -> String {
        ttl::extend_instance(&env);
        attributes(&env).symbol
    }
}

#[contractimpl]
impl CmtatToken {
    /// Item 1. Total token supply. Not a `TokenInterface` member — exposed
    /// here as a platform addition (see module docs).
    pub fn total_supply(e: Env) -> i128 {
        ttl::extend_instance(&e);
        balance::total_supply(&e)
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------
//
// Conformance for items 1-3 and 42 lives in `tests/conformance/base.rs` and
// `tests/conformance/enforcement_optional.rs`; the reference port lives in
// `tests/reference/erc20_base_module_common.rs`. What belongs here is what
// those suites cannot own: the burn paths (items 5/41's conformance tests are
// a different module's, so only unit coverage lives here) and both
// authorisation paths for the one role-gated check this file makes.

#[cfg(test)]
mod test {
    use soroban_sdk::{
        testutils::{Address as _, Events as _},
        Address, Env, Event as _, String,
    };

    use cmtat_types::roles;

    use crate::config::{TokenAttributes, TokenConfig};
    use crate::errors::Error;
    use crate::{balance, CmtatToken, CmtatTokenClient};

    /// A minimal stand-in for `p55-adapter`, local to this module so these
    /// tests do not depend on the integration harness in `tests/common`.
    /// Mirrors that harness's `MockRoleProvider` exactly: answers only
    /// `has_role`, which is the point of a neutral interface.
    #[soroban_sdk::contract]
    struct MockRoleProvider;

    #[soroban_sdk::contractimpl]
    impl MockRoleProvider {
        pub fn set_role(e: Env, account: Address, role_id: u64, granted: bool) {
            e.storage().persistent().set(&(account, role_id), &granted);
        }

        pub fn has_role(e: Env, account: Address, role_id: u64) -> bool {
            e.storage().persistent().get(&(account, role_id)).unwrap_or(false)
        }
    }

    struct World {
        env: Env,
        token: Address,
        owner: Address,
        /// `Some` only when built `with_provider(true)`.
        provider: Option<Address>,
    }

    fn deploy(config: TokenConfig, with_provider: bool) -> World {
        let env = Env::default();
        env.mock_all_auths();
        let owner = Address::generate(&env);
        let provider = if with_provider { Some(env.register(MockRoleProvider, ())) } else { None };
        let attributes = TokenAttributes {
            name: String::from_str(&env, "Test"),
            symbol: String::from_str(&env, "TST"),
            decimals: 0,
            token_id: String::from_str(&env, ""),
        };
        let token = env.register(CmtatToken, (owner.clone(), provider.clone(), attributes, config));
        World { env, token, owner, provider }
    }

    /// Seed a balance directly through the same primitive every mutator uses.
    /// Not a bypass: `balance::update` *is* the sanctioned pre-mutation
    /// pathway (see `balance.rs`), and `mint`'s own guards are another
    /// module's, so this is how a unit test here gets tokens into existence
    /// without going through `mint`.
    fn seed(world: &World, account: &Address, amount: i128) {
        world.env.as_contract(&world.token, || {
            balance::update(&world.env, None, Some(account), amount).unwrap();
        });
    }

    /// `TokenInterface` methods return `()`, not `Result`, so the generated
    /// `try_*` client cannot infer our contract error type from the Rust
    /// signature the way it does for a `Result`-returning entry point — its
    /// `Err(Ok(_))` payload is the raw `soroban_sdk::Error` a panic surfaces,
    /// not `crate::errors::Error` directly. Convert to compare against a named
    /// variant.
    fn contract_error(e: Error) -> soroban_sdk::Error {
        soroban_sdk::Error::from_contract_error(e as u32)
    }

    fn grant(w: &World, account: &Address, role_id: u64) {
        let provider = w.provider.as_ref().expect("built without a role provider");
        MockRoleProviderClient::new(&w.env, provider).set_role(account, &role_id, &true);
    }

    fn approve(w: &World, owner: &Address, spender: &Address, amount: i128) {
        let expiry = w.env.ledger().sequence() + 100;
        CmtatTokenClient::new(&w.env, &w.token).approve(owner, spender, &amount, &expiry);
    }

    // -----------------------------------------------------------------------
    // burn — the holder's own cancellation: `allow_self_burn` or `BURNER_SELF`
    // -----------------------------------------------------------------------

    #[test]
    fn burn_refuses_an_ordinary_holder_in_the_reference_setting() {
        let w = deploy(TokenConfig::reference_default(), false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        // Not the owner, who holds every role with no provider.
        seed(&w, &alice, 100);

        assert_eq!(
            client.try_burn(&alice, &10),
            Err(Ok(contract_error(Error::SelfBurnNotPermitted)))
        );
        assert_eq!(client.balance(&alice), 100);
        assert_eq!(client.total_supply(), 100);
    }

    #[test]
    fn burn_succeeds_for_an_ordinary_holder_when_allow_self_burn_is_enabled() {
        let config = TokenConfig { allow_self_burn: true, ..TokenConfig::reference_default() };
        let w = deploy(config, false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);

        client.burn(&alice, &40);

        let raw_events = w.env.events().all();
        assert_eq!(
            raw_events.events().last().unwrap(),
            &crate::events::Burn { from: alice.clone(), amount: 40 }.to_xdr(&w.env, &w.token)
        );

        assert_eq!(client.balance(&alice), 60);
        assert_eq!(client.total_supply(), 60);
    }

    #[test]
    fn burn_succeeds_for_a_holder_with_burner_self() {
        let w = deploy(TokenConfig::reference_default(), true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        grant(&w, &alice, roles::BURNER_SELF);

        client.burn(&alice, &10);

        assert_eq!(client.balance(&alice), 90);
    }

    // The reference's `BURNER_ROLE` authorises the issuer's burn of any
    // account, and `burn(uint256)` asks for `BURNER_SELF_ROLE` alone.
    #[test]
    fn burn_refuses_a_holder_with_only_the_burner_role() {
        let w = deploy(TokenConfig::reference_default(), true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        grant(&w, &alice, roles::BURNER);

        assert_eq!(
            client.try_burn(&alice, &10),
            Err(Ok(contract_error(Error::SelfBurnNotPermitted)))
        );
    }

    // The permission is the first question: a holder who may not cancel
    // learns that, not that their active balance is short.
    #[cfg(feature = "standard")]
    #[test]
    fn the_self_burn_refusal_precedes_the_partial_freeze_check() {
        let w = deploy(TokenConfig::reference_default(), false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.freeze_partial_tokens(&alice, &80, &w.owner);

        assert_eq!(
            client.try_burn(&alice, &21),
            Err(Ok(contract_error(Error::SelfBurnNotPermitted)))
        );
    }

    #[test]
    fn the_owner_can_burn_with_no_role_provider_configured() {
        // With no provider the owner holds every role, `BURNER_SELF`
        // included, as the reference's `DEFAULT_ADMIN_ROLE` does.
        let w = deploy(TokenConfig::reference_default(), false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        seed(&w, &w.owner, 100);

        client.burn(&w.owner, &25);

        assert_eq!(client.balance(&w.owner), 75);
    }

    // The reference's `_authorizeSelfBurn` is `whenNotPaused`, whatever
    // the issuer chose for its own burn.
    #[test]
    fn burn_is_refused_while_paused_even_when_permitted() {
        let config = TokenConfig { allow_self_burn: true, ..TokenConfig::reference_default() };
        assert!(!config.pause_affects_burn);
        let w = deploy(config, false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.pause(&w.owner);

        assert_eq!(client.try_burn(&alice, &10), Err(Ok(contract_error(Error::Paused))));
        assert_eq!(client.balance(&alice), 100);
    }

    #[test]
    fn burn_on_a_deactivated_token_reports_deactivation() {
        let config = TokenConfig { allow_self_burn: true, ..TokenConfig::reference_default() };
        let w = deploy(config, false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.pause(&w.owner);
        client.deactivate_contract(&w.owner);

        assert_eq!(client.try_burn(&alice, &10), Err(Ok(contract_error(Error::Deactivated))));
    }

    // -----------------------------------------------------------------------
    // burn_from — `BURNER_FROM` on the spender, plus the holder's allowance
    // -----------------------------------------------------------------------

    // Criterion 12's arrangement: an ordinary holder approves an address the
    // issuer authorised, which cancels against that allowance.
    #[test]
    fn burn_from_by_a_spender_with_burner_from_spends_the_allowance() {
        let w = deploy(TokenConfig::reference_default(), true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let issuer = Address::generate(&w.env);
        seed(&w, &alice, 100);
        grant(&w, &issuer, roles::BURNER_FROM);
        approve(&w, &alice, &issuer, 50);

        client.burn_from(&issuer, &alice, &30);

        assert_eq!(client.balance(&alice), 70);
        assert_eq!(client.allowance(&alice, &issuer), 20);
        assert_eq!(client.total_supply(), 70);
    }

    // The pair that pins *whose* role is read: the holder holds every burn
    // role, the spender none. With the role read on the holder instead, both
    // fail; read on either, only this one does.
    #[test]
    fn burn_from_consults_the_spenders_role_not_the_holders() {
        let config = TokenConfig { allow_self_burn: true, ..TokenConfig::reference_default() };
        let w = deploy(config, true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let spender = Address::generate(&w.env);
        seed(&w, &alice, 100);
        for role in [roles::BURNER, roles::BURNER_FROM, roles::BURNER_SELF] {
            grant(&w, &alice, role);
        }
        approve(&w, &alice, &spender, 50);

        assert_eq!(
            client.try_burn_from(&spender, &alice, &10),
            Err(Ok(contract_error(Error::Unauthorised)))
        );
        assert_eq!(client.balance(&alice), 100);
        // The refusal precedes the spend.
        assert_eq!(client.allowance(&alice, &spender), 50);
    }

    #[test]
    fn burn_from_by_a_spender_with_only_the_burner_role_is_refused() {
        let w = deploy(TokenConfig::reference_default(), true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let spender = Address::generate(&w.env);
        seed(&w, &alice, 100);
        grant(&w, &spender, roles::BURNER);
        approve(&w, &alice, &spender, 50);

        assert_eq!(
            client.try_burn_from(&spender, &alice, &10),
            Err(Ok(contract_error(Error::Unauthorised)))
        );
    }

    #[test]
    fn the_owner_can_burn_from_a_holder_with_no_role_provider_configured() {
        let w = deploy(TokenConfig::reference_default(), false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        approve(&w, &alice, &w.owner, 50);

        client.burn_from(&w.owner, &alice, &10);

        assert_eq!(client.balance(&alice), 90);
    }

    #[test]
    fn burn_from_without_an_allowance_is_rejected() {
        let w = deploy(TokenConfig::reference_default(), true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let spender = Address::generate(&w.env);
        seed(&w, &alice, 100);
        grant(&w, &spender, roles::BURNER_FROM);

        assert_eq!(
            client.try_burn_from(&spender, &alice, &10),
            Err(Ok(contract_error(Error::InsufficientAllowance)))
        );
    }

    // The reference's `_authorizeBurnFrom` is `whenNotPaused`.
    #[test]
    fn burn_from_is_refused_while_paused() {
        let w = deploy(TokenConfig::reference_default(), false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        approve(&w, &alice, &w.owner, 50);
        client.pause(&w.owner);

        assert_eq!(
            client.try_burn_from(&w.owner, &alice, &10),
            Err(Ok(contract_error(Error::Paused)))
        );
        assert_eq!(client.allowance(&alice, &w.owner), 50);
    }

    // A frozen holder's tokens go through `forced_burn`, never `burn_from`.
    #[test]
    fn burn_from_refuses_a_frozen_holder() {
        let w = deploy(TokenConfig::reference_default(), false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        approve(&w, &alice, &w.owner, 50);
        client.set_address_frozen(&alice, &true, &w.owner);

        assert_eq!(
            client.try_burn_from(&w.owner, &alice, &10),
            Err(Ok(contract_error(Error::AddressFrozen)))
        );
        client.forced_burn(&w.owner, &alice, &10);
        assert_eq!(client.balance(&alice), 90);
    }

    // -----------------------------------------------------------------------
    // transfer_from
    // -----------------------------------------------------------------------

    #[test]
    fn transfer_from_fails_with_no_allowance() {
        let w = deploy(TokenConfig::reference_default(), false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        let spender = Address::generate(&w.env);
        seed(&w, &alice, 100);

        assert_eq!(
            client.try_transfer_from(&spender, &alice, &bob, &10),
            Err(Ok(contract_error(Error::InsufficientAllowance)))
        );
        assert_eq!(client.balance(&alice), 100);
        assert_eq!(client.balance(&bob), 0);
    }

    #[test]
    fn transfer_from_spends_the_allowance_and_moves_the_tokens() {
        let w = deploy(TokenConfig::reference_default(), false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        let spender = Address::generate(&w.env);
        seed(&w, &alice, 100);

        let expiry = w.env.ledger().sequence() + 100;
        client.approve(&alice, &spender, &40, &expiry);
        client.transfer_from(&spender, &alice, &bob, &25);

        assert_eq!(client.balance(&alice), 75);
        assert_eq!(client.balance(&bob), 25);
        assert_eq!(client.allowance(&alice, &spender), 15);
    }

    // -----------------------------------------------------------------------
    // Attributes
    // -----------------------------------------------------------------------

    #[test]
    fn decimals_name_and_symbol_read_the_constructed_attributes() {
        let w = deploy(TokenConfig::reference_default(), false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        assert_eq!(client.decimals(), 0);
        assert_eq!(client.name(), String::from_str(&w.env, "Test"));
        assert_eq!(client.symbol(), String::from_str(&w.env, "TST"));
    }
}
