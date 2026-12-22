//! Freeze state — reads.
//!
//! The guards in [`crate::validate`] read freeze state here; an absent entry
//! reads as "nothing frozen". The mutators, their role gating, their events and
//! their tests are in [`crate::freeze`] for the whole-address flag (items
//! 12-14) and [`crate::partial_freeze`] for the amount (38-40). This file is
//! the sole writer of both keys.
//!
//! # Two different things, both called "freeze"
//!
//! - **Address freeze** (items 12-14) blocks an *address*: no tokens in, none
//!   out, until unfrozen. One boolean.
//! - **Partial freeze** (item 38) blocks an *amount* within an otherwise
//!   ordinary account — the anti-double-spend tool for the window between a
//!   trade and its settlement. A number.
//!
//! They are independent. An address can be frozen with no partial freeze, or
//! carry a partial freeze while unfrozen, and the reference gates them on
//! separate roles (`ENFORCER_ROLE` and `ERC20ENFORCER_ROLE`).

use soroban_sdk::{Address, Env};

use crate::storage::DataKey;
use crate::ttl;

/// Is this address frozen? Item 14.
///
/// A public view. Item 14 says the function "must be accessible, at a minimum,
/// to the issuer and the target token holder", and adds that "on public
/// blockchains, the function should generally be available to everyone, since
/// all data is publicly visible". Soroban contract data is publicly readable,
/// so the minimum-access requirement is satisfied trivially and the
/// public-blockchain guidance applies directly (`conformance.md`).
pub fn is_frozen(e: &Env, account: &Address) -> bool {
    ttl::get(e, &DataKey::AddressFrozen(account.clone())).unwrap_or(false)
}

/// Freeze or unfreeze an address. Items 12-13.
///
/// The entry points, their role gating and their event live in
/// [`crate::freeze`]; this is only the storage write, kept beside
/// [`is_frozen`] so that **one module owns each key**. An auditor asking "what
/// can change freeze state?" reads this file and finds every path, rather than
/// grepping for a `DataKey` variant across the crate. The same rule applies to
/// [`DataKey::FrozenTokens`], where it matters more: the saturation invariant
/// there is easy to break from a second write site (`reference-divergence.md`
/// D-2).
///
/// An unfreeze removes the entry rather than storing `false`, which
/// [`is_frozen`] reads the same way. A stored `false` carries rent for
/// nothing, and once archived it must be restored, at the submitter's cost,
/// before the account's next transfer. On the EVM the reference's `false`
/// write clears the slot, so removal is the same outcome here. OpenZeppelin's
/// RWA token stores `false`.
pub fn set_frozen(e: &Env, account: &Address, frozen: bool) {
    let key = DataKey::AddressFrozen(account.clone());
    if frozen {
        ttl::set(e, &key, &true);
    } else {
        ttl::remove(e, &key);
    }
}

/// The partially-frozen amount held against this account. Item 40.
///
/// May exceed the account's balance. See [`crate::balance::active_balance`] —
/// the resulting active balance saturates at zero rather than underflowing.
pub fn frozen_tokens(e: &Env, account: &Address) -> i128 {
    ttl::get(e, &DataKey::FrozenTokens(account.clone())).unwrap_or(0)
}

/// Set the partially-frozen amount held against `account`. Item 38.
///
/// Kept beside [`frozen_tokens`] so **one module owns**
/// [`DataKey::FrozenTokens`] — [`crate::partial_freeze`]'s three mutators
/// (`freeze_partial_tokens`, `unfreeze_partial_tokens`, `set_frozen_tokens`,
/// and the batch forms of the first two), [`crate::forced`]'s
/// unfreeze-before-move adjustment and `recover_balance`'s freeze migration
/// all converge on this key, and the saturation invariant
/// ([`crate::balance::active_balance`], `reference-divergence.md` D-2) is
/// exactly what breaks if a write site appears elsewhere.
///
/// May legitimately set the frozen amount **above** the account's balance —
/// the reference's `setFrozenTokens` does the same, and every reader
/// saturates on the way out rather than this function preventing the state.
///
/// A zero amount removes the entry, for the reason [`set_frozen`] removes an
/// unfreeze: [`frozen_tokens`] reads absence as zero, and a stored `0` carries
/// rent for nothing. OpenZeppelin's RWA token stores `0`.
#[cfg(feature = "standard")]
pub fn set_frozen_tokens(e: &Env, account: &Address, amount: i128) {
    let key = DataKey::FrozenTokens(account.clone());
    if amount == 0 {
        ttl::remove(e, &key);
    } else {
        ttl::set(e, &key, &amount);
    }
}

#[cfg(test)]
mod test {
    use soroban_sdk::{testutils::Address as _, vec, Address, Env, String};

    use super::{is_frozen, set_frozen};
    use crate::config::{TokenAttributes, TokenConfig};
    use crate::storage::DataKey;
    use crate::{CmtatToken, CmtatTokenClient};

    fn setup() -> (Env, Address, Address, Address) {
        let env = Env::default();
        env.mock_all_auths();
        let owner = Address::generate(&env);
        let attributes = TokenAttributes {
            name: String::from_str(&env, "Test"),
            symbol: String::from_str(&env, "TST"),
            decimals: 0,
            token_id: String::from_str(&env, ""),
        };
        let token = env.register(
            CmtatToken,
            (owner.clone(), None::<Address>, attributes, TokenConfig::reference_default()),
        );
        let alice = Address::generate(&env);
        (env, token, owner, alice)
    }

    fn stored(e: &Env, token: &Address, key: &DataKey) -> bool {
        e.as_contract(token, || e.storage().persistent().has(key))
    }

    #[test]
    fn unfreezing_an_address_removes_its_entry() {
        let (env, token, owner, alice) = setup();
        let client = CmtatTokenClient::new(&env, &token);
        let key = DataKey::AddressFrozen(alice.clone());

        client.set_address_frozen(&alice, &true, &owner);
        assert!(stored(&env, &token, &key));
        client.set_address_frozen(&alice, &false, &owner);

        assert!(!stored(&env, &token, &key));
        assert!(!client.is_frozen(&alice));
    }

    #[test]
    fn a_batch_unfreeze_removes_each_entry_and_a_refreeze_restores_it() {
        let (env, token, owner, alice) = setup();
        let client = CmtatTokenClient::new(&env, &token);
        let bob = Address::generate(&env);
        let both = vec![&env, alice.clone(), bob.clone()];

        client.batch_set_address_frozen(&both, &vec![&env, true, true], &owner);
        client.batch_set_address_frozen(&both, &vec![&env, false, true], &owner);
        assert!(!stored(&env, &token, &DataKey::AddressFrozen(alice.clone())));
        assert!(stored(&env, &token, &DataKey::AddressFrozen(bob.clone())));

        client.set_address_frozen(&alice, &true, &owner);
        assert!(stored(&env, &token, &DataKey::AddressFrozen(alice.clone())));
        assert!(client.is_frozen(&alice));
    }

    #[test]
    fn unfreezing_an_address_never_frozen_writes_nothing() {
        let (env, token, _, alice) = setup();
        env.as_contract(&token, || {
            set_frozen(&env, &alice, false);
            assert!(!env.storage().persistent().has(&DataKey::AddressFrozen(alice.clone())));
            assert!(!is_frozen(&env, &alice));
        });
    }

    #[cfg(feature = "standard")]
    mod partial {
        use soroban_sdk::{vec, Address, Env};

        use super::{setup, stored};
        use crate::storage::DataKey;
        use crate::{balance, CmtatTokenClient};

        fn seed(e: &Env, token: &Address, account: &Address, amount: i128) {
            e.as_contract(token, || balance::update(e, None, Some(account), amount).unwrap());
        }

        #[test]
        fn releasing_a_partial_freeze_to_zero_removes_its_entry() {
            let (env, token, owner, alice) = setup();
            let client = CmtatTokenClient::new(&env, &token);
            let key = DataKey::FrozenTokens(alice.clone());
            seed(&env, &token, &alice, 100);

            client.freeze_partial_tokens(&alice, &30, &owner);
            assert!(stored(&env, &token, &key));
            client.unfreeze_partial_tokens(&alice, &30, &owner);
            assert!(!stored(&env, &token, &key));

            client.freeze_partial_tokens(&alice, &30, &owner);
            client.set_frozen_tokens(&owner, &alice, &0);
            assert!(!stored(&env, &token, &key));

            client.freeze_partial_tokens(&alice, &30, &owner);
            client.forced_transfer(&alice, &owner, &100, &owner);
            assert!(!stored(&env, &token, &key));
            assert_eq!(client.get_frozen_tokens(&alice), 0);
        }

        #[test]
        fn a_partial_release_keeps_the_entry_and_a_release_to_zero_removes_it() {
            let (env, token, owner, alice) = setup();
            let client = CmtatTokenClient::new(&env, &token);
            let key = DataKey::FrozenTokens(alice.clone());
            seed(&env, &token, &alice, 100);

            client.freeze_partial_tokens(&alice, &30, &owner);
            client.batch_unfreeze_partial_tokens(
                &vec![&env, alice.clone()],
                &vec![&env, 10],
                &owner,
            );
            assert!(stored(&env, &token, &key));
            assert_eq!(client.get_frozen_tokens(&alice), 20);

            client.batch_unfreeze_partial_tokens(
                &vec![&env, alice.clone()],
                &vec![&env, 20],
                &owner,
            );
            assert!(!stored(&env, &token, &key));

            client.freeze_partial_tokens(&alice, &30, &owner);
            assert!(stored(&env, &token, &key));
            client.forced_burn(&owner, &alice, &100);
            assert!(!stored(&env, &token, &key));
        }

        #[test]
        fn freezing_zero_on_a_fresh_account_writes_nothing() {
            let (env, token, owner, alice) = setup();
            let client = CmtatTokenClient::new(&env, &token);
            seed(&env, &token, &alice, 100);

            client.freeze_partial_tokens(&alice, &0, &owner);

            assert!(!stored(&env, &token, &DataKey::FrozenTokens(alice.clone())));
        }
    }
}
