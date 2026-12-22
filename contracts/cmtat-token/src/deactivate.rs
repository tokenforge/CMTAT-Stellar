//! Deactivation — writes. Items 9-10.
//!
//! [`crate::state`] owns the **read** side and the module doc comment there
//! explains the storage model, the paused-first precondition, and why the
//! explicit deactivation checks on mint/burn/transfer stay anyway
//! (divergence D-6). This file adds the one mutator, its role gating and its
//! event.
//!
//! # Reference
//!
//! `PauseModule.sol`, `onlyDeactivateContractManager`
//! (`DEFAULT_ADMIN_ROLE` — [`cmtat_types::roles::ADMIN`]).
//! `deactivateContract()` requires the contract be paused first
//! (`PausableUpgradeable._requirePaused()`), then rejects a second call with
//! `AlreadyDeactivated`. `deactivated()` is [`crate::state::is_deactivated`],
//! already built and exposed as a public view by
//! [`CmtatToken::deactivated`] below.
//!
//! # No reactivation function, deliberately
//!
//! Item 9: "permanently and irreversibly". There is no counterpart to
//! `pause`/`unpause`'s pair here, and none should be added — the *only* path
//! back is closed off by `unpause` refusing while deactivated.

use soroban_sdk::{contractimpl, Address, Env};

use cmtat_types::roles;

use crate::errors::Error;
use crate::{auth, events, state, ttl, CmtatToken, CmtatTokenArgs, CmtatTokenClient};

#[contractimpl]
impl CmtatToken {
    // `DEFAULT_ADMIN_ROLE` in the reference. The paused-first requirement is
    // the reference's own precondition, `PausableUpgradeable._requirePaused()`.
    /// Deactivate the contract. Item 9. Requires
    /// [`cmtat_types::roles::ADMIN`].
    ///
    /// Requires the contract to already be paused, rejecting with
    /// [`Error::NotPaused`] otherwise. Rejects a second call with
    /// [`Error::AlreadyDeactivated`]. One-way: there is no function to undo
    /// this.
    pub fn deactivate_contract(e: Env, caller: Address) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &caller, roles::ADMIN)?;

        if !state::is_paused(&e) {
            return Err(Error::NotPaused);
        }
        if state::is_deactivated(&e) {
            return Err(Error::AlreadyDeactivated);
        }

        state::set_deactivated(&e);
        events::Deactivated { admin: caller }.publish(&e);
        Ok(())
    }

    // "Any person may know" — same access-scope reading as `paused`,
    // `is_frozen`, `has_role`. This is only the entry-point wiring; the read
    // itself lives in `state.rs`.
    /// Is the contract deactivated? Item 10.
    ///
    /// A public view: no `require_auth`, no caller argument.
    pub fn deactivated(e: Env) -> bool {
        ttl::extend_instance(&e);
        state::is_deactivated(&e)
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------
//
// Conformance for items 9-10 lives in `tests/conformance/base.rs`; the
// reference port lives in `tests/reference/pause_module_common.rs`. What
// belongs here, matching `pause.rs`'s split: both authorisation paths, the
// outsider rejection, deactivate-while-unpaused, deactivate-twice, and the
// event shape.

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

    fn assert_only_event<E: Event>(w: &World, expected: &E) {
        let want: soroban_sdk::Vec<(Address, soroban_sdk::Vec<Val>, Val)> = soroban_sdk::vec![
            &w.env,
            (w.token.clone(), expected.topics(&w.env), expected.data(&w.env))
        ];
        assert_eq!(w.env.events().all(), want);
    }

    // -----------------------------------------------------------------------
    // deactivate_contract — both authorisation paths, the outsider
    // -----------------------------------------------------------------------

    #[test]
    fn deactivate_contract_succeeds_with_no_role_provider_configured() {
        // With no provider, the owner is the sole authority.
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        client.pause(&w.owner);

        client.deactivate_contract(&w.owner);

        assert!(client.deactivated());
    }

    #[test]
    fn deactivate_contract_succeeds_with_a_role_provider_configured() {
        let w = deploy(true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let admin = Address::generate(&w.env);
        grant(&w, &admin, roles::ADMIN);
        // ADMIN holds PAUSER too (`auth::has_role`), so no separate grant.
        client.pause(&admin);

        client.deactivate_contract(&admin);

        assert!(client.deactivated());
    }

    #[test]
    fn deactivate_contract_by_a_non_admin_is_rejected() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let outsider = Address::generate(&w.env);
        client.pause(&w.owner);

        assert_eq!(client.try_deactivate_contract(&outsider), Err(Ok(Error::Unauthorised)));
        assert!(!client.deactivated());
    }

    /// A holder of some **other** role cannot deactivate. This is a different
    /// claim from the test above, and the gap between them is not academic.
    ///
    /// `deactivate_contract_by_a_non_admin_is_rejected` uses an address holding
    /// *nothing*, so it proves only "no role → denied". It cannot detect the
    /// gate being wired to the **wrong** role, because an address holding
    /// nothing is denied under every possible gate.
    ///
    /// Nor can the positive test detect it: `auth::has_role` treats
    /// [`roles::ADMIN`] as holding every role (matching
    /// `AccessControlModule.hasRole`), so an `ADMIN` caller satisfies a
    /// `SNAPSHOOTER` check just as readily as an `ADMIN` one. Rewire this
    /// function to any other role and both of those tests still pass; this one
    /// fails.
    ///
    /// What that would cost is the whole contract: deactivation is
    /// irreversible and closes the upgrade path, so a mis-gated
    /// `deactivate_contract` lets any role-holder permanently terminate the
    /// token. The same reasoning applies to every other `ADMIN`-gated
    /// operation: pair the outsider test with a wrong-role one.
    #[test]
    fn deactivate_contract_by_a_holder_of_a_different_role_is_rejected() {
        let w = deploy(true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let snapshooter = Address::generate(&w.env);
        grant(&w, &snapshooter, roles::SNAPSHOOTER);
        // With a provider configured the owner holds no roles, so the
        // pause this precondition needs has to come from a real role-holder.
        let admin = Address::generate(&w.env);
        grant(&w, &admin, roles::ADMIN);
        client.pause(&admin);

        assert_eq!(client.try_deactivate_contract(&snapshooter), Err(Ok(Error::Unauthorised)));
        assert!(!client.deactivated());
    }

    // -----------------------------------------------------------------------
    // the paused-first precondition and irreversibility
    // -----------------------------------------------------------------------

    #[test]
    fn deactivate_contract_while_not_paused_is_rejected() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);

        assert_eq!(client.try_deactivate_contract(&w.owner), Err(Ok(Error::NotPaused)));
        assert!(!client.deactivated());
    }

    #[test]
    fn deactivate_contract_called_twice_is_rejected() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        client.pause(&w.owner);
        client.deactivate_contract(&w.owner);

        assert_eq!(client.try_deactivate_contract(&w.owner), Err(Ok(Error::AlreadyDeactivated)));
    }

    #[test]
    fn deactivate_contract_emits_its_event() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        client.pause(&w.owner);

        client.deactivate_contract(&w.owner);

        assert_only_event(&w, &crate::events::Deactivated { admin: w.owner.clone() });
    }

    // -----------------------------------------------------------------------
    // deactivated
    // -----------------------------------------------------------------------

    #[test]
    fn deactivated_is_false_before_any_deactivation() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        assert!(!client.deactivated());
    }
}
