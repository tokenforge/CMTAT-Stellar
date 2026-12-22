//! Pause and unpause — writes. Items 6-8.
//!
//! [`crate::state`] owns the **read** side and the module doc comment there
//! explains the storage model and the deactivation coupling. This file
//! holds the mutators, their role gating and their events — the write side, as
//! `freeze.rs` is for items 12-14.
//!
//! # Reference
//!
//! `PauseModule.sol`, `onlyPauseManager` (`PAUSER_ROLE` —
//! [`cmtat_types::roles::PAUSER`]). `pause()`/`unpause()` wrap OpenZeppelin's
//! `PausableUpgradeable._pause()`/`_unpause()`, whose own `whenNotPaused` /
//! `whenPaused` preconditions are what [`Error::Paused`] and
//! [`Error::NotPaused`] port here. `paused()` is
//! [`crate::state::is_paused`], already built and exposed as a public view by
//! [`CmtatToken::paused`] below.
//!
//! # `unpause` rejects while deactivated
//!
//! `require(!$._isDeactivated, CMTAT_PauseModule_ContractIsDeactivated())`.
//! This is the reference's actual irreversibility mechanism for item 9:
//! once `deactivate_contract` has run, the contract is permanently paused,
//! because the one function that could lift the pause refuses to. Reported as
//! [`Error::Deactivated`] here — the same error the transfer, mint and burn
//! guards already use for the same condition.

use soroban_sdk::{contractimpl, Address, Env};

use cmtat_types::roles;

use crate::errors::Error;
use crate::{auth, events, state, ttl, validate, CmtatToken, CmtatTokenArgs, CmtatTokenClient};

#[contractimpl]
impl CmtatToken {
    // The reference's `whenNotPaused` precondition (`EnforcedPause`) is what
    // `Error::Paused` ports here — see the module doc comment. `PAUSER_ROLE`
    // in the reference.
    /// Pause the contract. Item 6.
    ///
    /// Rejects with [`Error::Paused`] if already paused.
    pub fn pause(e: Env, caller: Address) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &caller, roles::PAUSER)?;
        validate::require_not_paused(&e)?;

        state::set_paused(&e, true);
        events::Paused { pauser: caller }.publish(&e);
        Ok(())
    }

    // `Error::NotPaused` ports the reference's `whenPaused` precondition
    // (`ExpectedPause`) — see the module doc comment for the `Error::Deactivated`
    // mechanism.
    //
    // **Deactivation is checked first, matching the reference.**
    // `PauseModule.unpause()` runs its explicit
    // `require(!$._isDeactivated, …)` in the function body, *before*
    // `PausableUpgradeable._unpause()`'s own `whenPaused` modifier fires.
    //
    // The order is currently unobservable either way — "deactivated but not
    // paused" is unreachable, since `deactivate_contract` requires a pause
    // and only a successful `unpause` clears one. It is written this way so
    // that this function's behaviour does not depend on an invariant
    // established in a *different* function: a change to `deactivate_contract`,
    // or any second writer of either flag, would otherwise make the order
    // matter. `PAUSER_ROLE` in the reference.
    /// Unpause the contract. Item 7.
    ///
    /// Rejects with [`Error::Deactivated`] if the contract has been
    /// deactivated, and with [`Error::NotPaused`] if it is not paused.
    pub fn unpause(e: Env, caller: Address) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &caller, roles::PAUSER)?;
        validate::require_not_deactivated(&e)?;
        if !state::is_paused(&e) {
            return Err(Error::NotPaused);
        }

        state::set_paused(&e, false);
        events::Unpaused { pauser: caller }.publish(&e);
        Ok(())
    }

    // "Any person may know" — same access-scope reading as `is_frozen`,
    // `has_role`, etc. This is only the entry-point wiring; the read itself
    // lives in `state.rs`.
    /// Is the contract paused? Item 8.
    ///
    /// A public view: no `require_auth`, no caller argument.
    pub fn paused(e: Env) -> bool {
        ttl::extend_instance(&e);
        state::is_paused(&e)
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------
//
// Conformance for items 6-8 lives in `tests/conformance/base.rs`; the
// reference port lives in `tests/reference/pause_module_common.rs`. What
// belongs here, matching `freeze.rs`'s split: both authorisation paths for
// each entry point, the outsider rejection, the double-pause/double-unpause
// rejections, unpause-while-deactivated, and the event shapes.

#[cfg(test)]
mod test {
    use soroban_sdk::{
        testutils::{Address as _, Events as _},
        Address, Env, Event, String, Val,
    };

    use cmtat_types::roles;

    use crate::config::{TokenAttributes, TokenConfig};
    use crate::errors::Error;
    use crate::{CmtatToken, CmtatTokenClient};

    /// A stand-in for `p55-adapter`, local to this module — see `freeze.rs`'s
    /// copy for why unit tests in the library crate cannot reach
    /// `tests/common/mod.rs`'s harness.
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
        provider: Option<Address>,
    }

    fn deploy(with_provider: bool) -> World {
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
        let token = env.register(
            CmtatToken,
            (owner.clone(), provider.clone(), attributes, TokenConfig::reference_default()),
        );
        World { env, token, owner, provider }
    }

    fn grant(w: &World, account: &Address, role_id: u64) {
        let provider = w.provider.as_ref().expect("built without a role provider");
        w.env.as_contract(provider, || {
            MockRoleProvider::set_role(w.env.clone(), account.clone(), role_id, true);
        });
    }

    /// Assert `expected` is the only event the token published during the call
    /// under test. Mirrors `attributes.rs`'s `assert_only_event`.
    fn assert_only_event<E: Event>(w: &World, expected: &E) {
        let want: soroban_sdk::Vec<(Address, soroban_sdk::Vec<Val>, Val)> = soroban_sdk::vec![
            &w.env,
            (w.token.clone(), expected.topics(&w.env), expected.data(&w.env))
        ];
        assert_eq!(w.env.events().all(), want);
    }

    // -----------------------------------------------------------------------
    // pause — both authorisation paths, the outsider, double-pause
    // -----------------------------------------------------------------------

    #[test]
    fn pause_succeeds_with_no_role_provider_configured() {
        // With no provider, the owner is the sole authority.
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);

        client.pause(&w.owner);

        assert!(client.paused());
    }

    #[test]
    fn pause_succeeds_with_a_role_provider_configured() {
        let w = deploy(true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let pauser = Address::generate(&w.env);
        grant(&w, &pauser, roles::PAUSER);

        client.pause(&pauser);

        assert!(client.paused());
    }

    #[test]
    fn pause_by_a_non_pauser_is_rejected() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let outsider = Address::generate(&w.env);

        assert_eq!(client.try_pause(&outsider), Err(Ok(Error::Unauthorised)));
        assert!(!client.paused());
    }

    #[test]
    fn pause_while_already_paused_is_rejected() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        client.pause(&w.owner);

        assert_eq!(client.try_pause(&w.owner), Err(Ok(Error::Paused)));
    }

    #[test]
    fn pause_emits_its_event() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);

        client.pause(&w.owner);

        assert_only_event(&w, &crate::events::Paused { pauser: w.owner.clone() });
    }

    // -----------------------------------------------------------------------
    // unpause — both authorisation paths, the outsider, double-unpause,
    // unpause-while-deactivated
    // -----------------------------------------------------------------------

    #[test]
    fn unpause_succeeds_with_no_role_provider_configured() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        client.pause(&w.owner);

        client.unpause(&w.owner);

        assert!(!client.paused());
    }

    #[test]
    fn unpause_succeeds_with_a_role_provider_configured() {
        let w = deploy(true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let pauser = Address::generate(&w.env);
        grant(&w, &pauser, roles::PAUSER);
        client.pause(&pauser);

        client.unpause(&pauser);

        assert!(!client.paused());
    }

    #[test]
    fn unpause_by_a_non_pauser_is_rejected() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let outsider = Address::generate(&w.env);
        client.pause(&w.owner);

        assert_eq!(client.try_unpause(&outsider), Err(Ok(Error::Unauthorised)));
        assert!(client.paused());
    }

    #[test]
    fn unpause_while_not_paused_is_rejected() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);

        assert_eq!(client.try_unpause(&w.owner), Err(Ok(Error::NotPaused)));
    }

    /// The reference's actual irreversibility mechanism for item 9.
    #[test]
    fn unpause_while_deactivated_is_rejected() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        client.pause(&w.owner);
        client.deactivate_contract(&w.owner);

        assert_eq!(client.try_unpause(&w.owner), Err(Ok(Error::Deactivated)));
        assert!(client.paused());
    }

    #[test]
    fn unpause_emits_its_event() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        client.pause(&w.owner);

        client.unpause(&w.owner);

        assert_only_event(&w, &crate::events::Unpaused { pauser: w.owner.clone() });
    }

    // -----------------------------------------------------------------------
    // paused
    // -----------------------------------------------------------------------

    #[test]
    fn paused_is_false_before_any_pause() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        assert!(!client.paused());
    }
}
