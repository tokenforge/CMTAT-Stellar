//! Address freeze — writes. Items 12-14.
//!
//! [`crate::enforcement`] owns the **read** side and the module doc comment
//! there explains the storage model and the distinction from partial freeze
//! (item 38). This file holds the mutators, their role gating and their event —
//! the write side.
//!
//! # Reference
//!
//! `EnforcementModule.sol`, `onlyEnforcer` (`ENFORCER_ROLE` —
//! [`cmtat_types::roles::ENFORCER`]). One function serves both freeze and
//! unfreeze, `setAddressFrozen(account, status)`; kept here as
//! [`CmtatToken::set_address_frozen`]. `isFrozen` is
//! [`crate::enforcement::is_frozen`], already built and exposed as a public
//! view by [`CmtatToken::is_frozen`] below.
//!
//! # No zero-address check
//!
//! `EnforcementModuleInternal._addAddressToTheList` rejects `address(0)`
//! (`CMTAT_Enforcement_ZeroAddressNotAllowed`). Soroban's `Address` has no zero
//! value — there is nothing of that shape to construct — so there is no check
//! to port; this is a platform fact, not a decision.
//!
//! # Setting the same status twice is not rejected
//!
//! The reference writes and emits unconditionally, with no no-op guard, and
//! the port keeps that: freezing an already-frozen address (or unfreezing an
//! already-unfrozen one) succeeds and still emits.
//!
//! # The event drops `data` — divergence
//!
//! The reference emits `AddressFrozen(account, freeze, _msgSender(), data)`,
//! where `data` is a free-form compliance-reason blob from an ERC-7551-style
//! overload. `burn` omits the equivalent parameter for the same reason
//! (`issuance.rs`): no SEP-41 counterpart, and nothing here to carry it.
//! Recorded as divergence D-21 (`docs/reference-divergence.md`). Carrying
//! the enforcer's identity, which the reference's event also does, is the part
//! that is not optional: a frozen address whose freezer is unknown is not
//! auditable.
//!
//! # `batch_set_address_frozen` emits one event per account
//!
//! Same shape as `batch_mint` / `batch_burn` (`issuance.rs`), not one
//! batch-level event — the issuance precedent, recorded as divergence D-19.

use soroban_sdk::{contractimpl, Address, Env, Vec};

use cmtat_types::roles;

use crate::errors::Error;
use crate::{auth, enforcement, events, ttl, CmtatToken, CmtatTokenArgs, CmtatTokenClient};

/// The two lists must be the same length — the same rule as `issuance.rs`'s
/// copy. An empty batch is a no-op and any size is accepted, as in
/// OpenZeppelin's RWA token (divergences D-22 and D-55). The reference also
/// rejects an empty list, with a separate error
/// (`CMTAT_Enforcement_EmptyAccounts`).
fn require_matching_batch(accounts_len: u32, frozen_len: u32) -> Result<(), Error> {
    if accounts_len != frozen_len {
        return Err(Error::InvalidBatch);
    }
    Ok(())
}

#[contractimpl]
impl CmtatToken {
    /// Freeze or unfreeze `user_address`. Items 12-13. `ENFORCER_ROLE` in the
    /// reference.
    pub fn set_address_frozen(
        e: Env,
        user_address: Address,
        freeze: bool,
        operator: Address,
    ) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &operator, roles::ENFORCER)?;

        enforcement::set_frozen(&e, &user_address, freeze);
        events::AddressFrozen { account: user_address, frozen: freeze, enforcer: operator }
            .publish(&e);
        Ok(())
    }

    // Parallel-vector shape matches the reference's
    // `batchSetAddressFrozen(address[], bool[])`, which mixes freezes and
    // unfreezes in a single call (`testAdminCanBatchPartialFreezeAddress`) —
    // a shared bool cannot express that.
    /// Freeze or unfreeze several addresses in one call. Items 12-13, batched.
    ///
    /// `user_addresses` and `freeze_list` are **parallel vectors**, not one
    /// shared bool. Must be the same length ([`Error::InvalidBatch`]).
    /// Emits one `address_frozen` event per account, not a batch-level event.
    pub fn batch_set_address_frozen(
        e: Env,
        user_addresses: Vec<Address>,
        freeze_list: Vec<bool>,
        operator: Address,
    ) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &operator, roles::ENFORCER)?;
        require_matching_batch(user_addresses.len(), freeze_list.len())?;

        for i in 0..user_addresses.len() {
            let account = user_addresses.get(i).unwrap();
            let status = freeze_list.get(i).unwrap();
            enforcement::set_frozen(&e, &account, status);
            events::AddressFrozen { account, frozen: status, enforcer: operator.clone() }
                .publish(&e);
        }
        Ok(())
    }

    // This is only the entry-point wiring; the read itself lives in
    // `enforcement.rs`, alongside `frozen_tokens` (item 40). See `crate::enforcement::is_frozen`'s doc comment for the
    // access-scope reading.
    /// Is `user_address` frozen? Item 14.
    ///
    /// A public view: no `require_auth`, no caller argument.
    pub fn is_frozen(e: Env, user_address: Address) -> bool {
        ttl::extend_instance(&e);
        enforcement::is_frozen(&e, &user_address)
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------
//
// Conformance for items 12-14 lives in `tests/conformance/enforcement_mandatory.rs`;
// the reference port lives in `tests/reference/enforcement_module_common.rs`.
// What belongs here is what those suites cannot own from inside the library
// crate: both authorisation paths for both entry points, the outsider
// rejection, batch rejection shapes, a mixed freeze/unfreeze batch, the
// freeze/unfreeze round trip, and the event shape and count.

#[cfg(test)]
mod test {
    use soroban_sdk::{
        testutils::{Address as _, Events as _},
        vec, Address, Env, Event, String, Val,
    };

    use cmtat_types::roles;

    use crate::config::{TokenAttributes, TokenConfig};
    use crate::errors::Error;
    use crate::{CmtatToken, CmtatTokenClient};

    /// A stand-in for `p55-adapter`, local to this module per the convention
    /// `issuance.rs` and `attributes.rs` already established: unit tests in the
    /// library crate cannot reach `tests/common/mod.rs`'s harness.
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

    /// Assert that `expected` is the **only** sequence of events the token
    /// published during the call under test, in order. Generalises
    /// `attributes.rs`'s single-event `assert_only_event` to N events, needed
    /// here to prove a batch of N accounts emits N events.
    fn assert_only_events<E: Event>(w: &World, expected: &[E]) {
        let mut want: soroban_sdk::Vec<(Address, soroban_sdk::Vec<Val>, Val)> =
            soroban_sdk::Vec::new(&w.env);
        for ev in expected {
            want.push_back((w.token.clone(), ev.topics(&w.env), ev.data(&w.env)));
        }
        assert_eq!(w.env.events().all(), want);
    }

    // -----------------------------------------------------------------------
    // set_address_frozen — both authorisation paths, and the outsider
    // -----------------------------------------------------------------------

    #[test]
    fn set_address_frozen_succeeds_with_no_role_provider_configured() {
        // With no provider, the owner is the sole authority and is
        // therefore the enforcer.
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);

        client.set_address_frozen(&alice, &true, &w.owner);

        assert!(client.is_frozen(&alice));
    }

    #[test]
    fn set_address_frozen_succeeds_with_a_role_provider_configured() {
        let w = deploy(true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let enforcer = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        grant(&w, &enforcer, roles::ENFORCER);

        client.set_address_frozen(&alice, &true, &enforcer);

        assert!(client.is_frozen(&alice));
    }

    #[test]
    fn set_address_frozen_by_a_non_enforcer_is_rejected() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let outsider = Address::generate(&w.env);
        let alice = Address::generate(&w.env);

        assert_eq!(
            client.try_set_address_frozen(&alice, &true, &outsider),
            Err(Ok(Error::Unauthorised))
        );
        assert!(!client.is_frozen(&alice));
    }

    #[test]
    fn set_address_frozen_round_trips_freeze_and_unfreeze() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        assert!(!client.is_frozen(&alice));

        client.set_address_frozen(&alice, &true, &w.owner);
        assert!(client.is_frozen(&alice));

        client.set_address_frozen(&alice, &false, &w.owner);
        assert!(!client.is_frozen(&alice));
    }

    /// Setting the same status twice is not rejected — no no-op guard, matching
    /// the reference — and still emits both times.
    #[test]
    fn set_address_frozen_accepts_the_same_status_twice() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);

        client.set_address_frozen(&alice, &true, &w.owner);
        client.set_address_frozen(&alice, &true, &w.owner);

        assert!(client.is_frozen(&alice));
    }

    #[test]
    fn set_address_frozen_emits_its_event() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);

        client.set_address_frozen(&alice, &true, &w.owner);

        assert_only_events(
            &w,
            &[crate::events::AddressFrozen {
                account: alice,
                frozen: true,
                enforcer: w.owner.clone(),
            }],
        );
    }

    // -----------------------------------------------------------------------
    // batch_set_address_frozen — both authorisation paths, rejection shapes
    // -----------------------------------------------------------------------

    #[test]
    fn batch_set_address_frozen_succeeds_with_no_role_provider_configured() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);

        client.batch_set_address_frozen(
            &vec![&w.env, alice.clone(), bob.clone()],
            &vec![&w.env, true, true],
            &w.owner,
        );

        assert!(client.is_frozen(&alice));
        assert!(client.is_frozen(&bob));
    }

    #[test]
    fn batch_set_address_frozen_succeeds_with_a_role_provider_configured() {
        let w = deploy(true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let enforcer = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        grant(&w, &enforcer, roles::ENFORCER);

        client.batch_set_address_frozen(
            &vec![&w.env, alice.clone()],
            &vec![&w.env, true],
            &enforcer,
        );

        assert!(client.is_frozen(&alice));
    }

    #[test]
    fn batch_set_address_frozen_by_a_non_enforcer_is_rejected() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let outsider = Address::generate(&w.env);
        let alice = Address::generate(&w.env);

        assert_eq!(
            client.try_batch_set_address_frozen(
                &vec![&w.env, alice.clone()],
                &vec![&w.env, true],
                &outsider
            ),
            Err(Ok(Error::Unauthorised))
        );
        assert!(!client.is_frozen(&alice));
    }

    // As OpenZeppelin's RWA token does; the reference rejects it (D-22).
    #[test]
    fn batch_set_address_frozen_accepts_an_empty_batch_as_a_no_op() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        assert_eq!(
            client.try_batch_set_address_frozen(&vec![&w.env], &vec![&w.env], &w.owner),
            Ok(Ok(()))
        );
        assert!(w.env.events().all().events().is_empty());
    }

    // The role check runs before the shape check, as in OpenZeppelin's RWA
    // token: a caller without the role learns nothing about the batch. An
    // empty batch cannot show the order, so a mismatched one does.
    #[test]
    fn batch_set_address_frozen_checks_the_role_before_the_batch_shape() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let outsider = Address::generate(&w.env);
        let two = vec![&w.env, Address::generate(&w.env), Address::generate(&w.env)];
        assert_eq!(
            client.try_batch_set_address_frozen(&two, &vec![&w.env, true], &outsider),
            Err(Ok(Error::Unauthorised))
        );
    }

    #[test]
    fn batch_set_address_frozen_rejects_a_length_mismatch() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        assert_eq!(
            client.try_batch_set_address_frozen(
                &vec![&w.env, alice, bob],
                &vec![&w.env, true],
                &w.owner
            ),
            Err(Ok(Error::InvalidBatch))
        );
    }

    /// The parallel-vectors shape is the whole point: one call both freezes
    /// and unfreezes, matching `testAdminCanBatchPartialFreezeAddress`.
    #[test]
    fn batch_set_address_frozen_mixes_freezes_and_unfreezes_in_one_call() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        let carol = Address::generate(&w.env);
        client.set_address_frozen(&alice, &true, &w.owner);
        client.set_address_frozen(&bob, &true, &w.owner);

        // alice and bob unfrozen, carol newly frozen — one call.
        client.batch_set_address_frozen(
            &vec![&w.env, alice.clone(), bob.clone(), carol.clone()],
            &vec![&w.env, false, false, true],
            &w.owner,
        );

        assert!(!client.is_frozen(&alice));
        assert!(!client.is_frozen(&bob));
        assert!(client.is_frozen(&carol));
    }

    /// N accounts, N events — not one batch-level event (divergence D-19).
    #[test]
    fn batch_set_address_frozen_emits_one_event_per_account() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);

        client.batch_set_address_frozen(
            &vec![&w.env, alice.clone(), bob.clone()],
            &vec![&w.env, true, false],
            &w.owner,
        );

        assert_only_events(
            &w,
            &[
                crate::events::AddressFrozen {
                    account: alice,
                    frozen: true,
                    enforcer: w.owner.clone(),
                },
                crate::events::AddressFrozen {
                    account: bob,
                    frozen: false,
                    enforcer: w.owner.clone(),
                },
            ],
        );
    }

    // -----------------------------------------------------------------------
    // is_frozen
    // -----------------------------------------------------------------------

    #[test]
    fn is_frozen_is_false_for_an_address_never_frozen() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        assert!(!client.is_frozen(&alice));
    }

    // -----------------------------------------------------------------------
    // Batch size — bounded by the network, not by the token (D-55)
    // -----------------------------------------------------------------------
    //
    // The sibling of `issuance.rs`'s tests. This entry point is the cheapest of
    // the batches — one ledger entry per account and no engine call — so a
    // batch of sixty fits easily.

    #[test]
    fn batch_set_address_frozen_takes_sixty_items() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let n = 60;
        let mut accounts = soroban_sdk::Vec::new(&w.env);
        let mut flags = soroban_sdk::Vec::new(&w.env);
        for _ in 0..n {
            accounts.push_back(Address::generate(&w.env));
            flags.push_back(true);
        }
        w.env.cost_estimate().budget().reset_unlimited();

        client.batch_set_address_frozen(&accounts, &flags, &w.owner);

        assert!(client.is_frozen(&accounts.get(n - 1).unwrap()));
    }
}
