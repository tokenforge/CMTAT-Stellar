//! Partial freeze — items 38-40.
//!
//! [`crate::enforcement`] owns [`crate::storage::DataKey::FrozenTokens`] and
//! the read side: `frozen_tokens` (item 40's storage read) and the write
//! helper `set_frozen_tokens`, kept there so **one module owns the key** —
//! see that file's doc comment on why three write paths converging on one
//! key makes this matter more than anywhere else in the contract. This file
//! adds the three mutators, batch forms of the first two (each item applied
//! as the single call would), their role gating, their events, and the two
//! public views: `get_active_balance` (item 39, reading
//! [`crate::balance::active_balance`])
//! and `get_frozen_tokens` (item 40, the client-facing name for
//! `enforcement::frozen_tokens`, matching the reference's `getFrozenTokens`).
//!
//! # Reference
//!
//! `ERC20EnforcementModuleInternal.sol` (the accounting) +
//! `ERC20EnforcementModule.sol` (the roles and the public entry points),
//! `onlyERC20Enforcer` (`ERC20ENFORCER_ROLE` —
//! [`cmtat_types::roles::ERC20_ENFORCER`]). Deliberately a **different** role
//! from address freeze's `ENFORCER_ROLE` ([`cmtat_types::roles::ENFORCER`],
//! `freeze.rs`) — the reference gates the two separately, and so do we.
//!
//! # The three mutators differ, deliberately — read this before touching any
//! # of them
//!
//! - [`CmtatToken::freeze_partial_tokens`] **requires**
//!   `balance >= frozen + amount`, rejecting with
//!   [`Error::ExceedsAvailableBalance`] otherwise.
//! - [`CmtatToken::unfreeze_partial_tokens`] **requires** `frozen >= amount`,
//!   rejecting with [`Error::ExceedsFrozenBalance`] otherwise.
//! - [`CmtatToken::set_frozen_tokens`] may set the frozen amount **above the
//!   balance freely** — the reference's own comment: "Frozen amounts can be >
//!   balance through setFrozenTokens." But it **reverts when the new value
//!   equals the current one** — `CMTAT_ERC20EnforcementModule_ValueEqualCurrentFrozenTokens`,
//!   [`Error::FrozenTokensUnchanged`] here — rather than silently accepting a
//!   no-op call.
//!
//! # The invariant is saturation, not `frozen <= balance`
//!
//! `frozen > balance` is a **reachable, legitimate state**, produced directly
//! by `set_frozen_tokens`. Nothing here prevents it; every reader saturates
//! instead — [`crate::balance::active_balance`] and
//! [`cmtat_types::AccountSnapshot::free`] both return zero rather than
//! underflowing, which matters more in Rust than in Solidity: with
//! `overflow-checks = true` a naive `balance - frozen` **panics** instead of
//! returning 0 (`reference-divergence.md` D-2).
//!
//! # No zero-address checks
//!
//! `_freezePartialTokens` / `_unfreezePartialTokens` / `_setFrozenTokens` each
//! reject `address(0)` (`CMTAT_ERC20EnforcementModule_ZeroAddressNotAllowed`).
//! Soroban's `Address` has no zero value — there is nothing of that shape to
//! construct — so there is no check to port; this is a platform fact, not a
//! decision, matching `freeze.rs`'s identical note for address freeze.

use soroban_sdk::{contractimpl, Address, Env, Vec};

use cmtat_types::roles;

use crate::errors::Error;
use crate::{
    auth, balance, enforcement, events, ttl, validate, CmtatToken, CmtatTokenArgs, CmtatTokenClient,
};

/// Freeze `amount` more of `account`'s balance. The body of
/// `freeze_partial_tokens` and of each item of its batch; the role check is the
/// caller's.
fn freeze_partial_tokens_one(e: &Env, account: Address, amount: i128) -> Result<(), Error> {
    validate::require_non_negative(amount)?;

    let bal = balance::balance(e, &account);
    let current_frozen = enforcement::frozen_tokens(e, &account);
    let new_frozen = current_frozen.checked_add(amount).ok_or(Error::ExceedsAvailableBalance)?;
    if bal < new_frozen {
        return Err(Error::ExceedsAvailableBalance);
    }

    enforcement::set_frozen_tokens(e, &account, new_frozen);
    events::TokensFrozen { account, amount, total: new_frozen }.publish(e);
    Ok(())
}

/// Release `amount` of `account`'s frozen balance. The body of
/// `unfreeze_partial_tokens` and of each item of its batch; the role check is
/// the caller's.
fn unfreeze_partial_tokens_one(e: &Env, account: Address, amount: i128) -> Result<(), Error> {
    validate::require_non_negative(amount)?;

    let current_frozen = enforcement::frozen_tokens(e, &account);
    if current_frozen < amount {
        return Err(Error::ExceedsFrozenBalance);
    }
    // Safe: `current_frozen >= amount`, both non-negative.
    let new_frozen = current_frozen - amount;

    enforcement::set_frozen_tokens(e, &account, new_frozen);
    events::TokensUnfrozen { account, amount, total: new_frozen }.publish(e);
    Ok(())
}

/// The two lists must be the same length — the same rule as `issuance.rs`'s
/// and `freeze.rs`'s copies (divergences D-22 and D-55).
fn require_matching_batch(accounts_len: u32, amounts_len: u32) -> Result<(), Error> {
    if accounts_len != amounts_len {
        return Err(Error::InvalidBatch);
    }
    Ok(())
}

#[contractimpl]
impl CmtatToken {
    // `ERC20ENFORCER_ROLE` in the reference.
    /// Freeze `amount` **more** of `user_address`'s balance, on top of whatever is
    /// already frozen. Item 38.
    ///
    /// Requires `balance >= frozen + amount` —
    /// [`Error::ExceedsAvailableBalance`] otherwise. Emits [`events::TokensFrozen`].
    pub fn freeze_partial_tokens(
        e: Env,
        user_address: Address,
        amount: i128,
        operator: Address,
    ) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &operator, roles::ERC20_ENFORCER)?;
        freeze_partial_tokens_one(&e, user_address, amount)
    }

    // `ERC20ENFORCER_ROLE` in the reference.
    /// Release `amount` of `user_address`'s frozen balance. Item 38.
    ///
    /// Requires `frozen >= amount` — [`Error::ExceedsFrozenBalance`]
    /// otherwise. Emits [`events::TokensUnfrozen`].
    pub fn unfreeze_partial_tokens(
        e: Env,
        user_address: Address,
        amount: i128,
        operator: Address,
    ) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &operator, roles::ERC20_ENFORCER)?;
        unfreeze_partial_tokens_one(&e, user_address, amount)
    }

    // Not in the reference, which has no batch form of either partial-freeze
    // call. Added because OpenZeppelin's RWA token has both, under these names
    // and with this argument order, and T-REX tooling calls them (ERC-3643's
    // `batchFreezePartialTokens`).
    /// Freeze `amounts[i]` more of `user_addresses[i]`'s balance, for each `i`,
    /// in one call. Item 38, batched. `ERC20_ENFORCER` role.
    ///
    /// The lists must be the same length ([`Error::InvalidBatch`]).
    /// Each item is checked as in `freeze_partial_tokens`; any rejection
    /// reverts the whole call. One `tokens_frozen` event per item.
    pub fn batch_freeze_partial_tokens(
        e: Env,
        user_addresses: Vec<Address>,
        amounts: Vec<i128>,
        operator: Address,
    ) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &operator, roles::ERC20_ENFORCER)?;
        require_matching_batch(user_addresses.len(), amounts.len())?;

        for i in 0..user_addresses.len() {
            freeze_partial_tokens_one(&e, user_addresses.get(i).unwrap(), amounts.get(i).unwrap())?;
        }
        Ok(())
    }

    // As `batch_freeze_partial_tokens`: ERC-3643's `batchUnfreezePartialTokens`,
    // with no reference counterpart.
    /// Release `amounts[i]` of `user_addresses[i]`'s frozen balance, for each
    /// `i`, in one call. Item 38, batched. `ERC20_ENFORCER` role.
    ///
    /// The lists must be the same length ([`Error::InvalidBatch`]).
    /// Each item is checked as in `unfreeze_partial_tokens`; any rejection
    /// reverts the whole call. One `tokens_unfrozen` event per item.
    pub fn batch_unfreeze_partial_tokens(
        e: Env,
        user_addresses: Vec<Address>,
        amounts: Vec<i128>,
        operator: Address,
    ) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &operator, roles::ERC20_ENFORCER)?;
        require_matching_batch(user_addresses.len(), amounts.len())?;

        for i in 0..user_addresses.len() {
            unfreeze_partial_tokens_one(
                &e,
                user_addresses.get(i).unwrap(),
                amounts.get(i).unwrap(),
            )?;
        }
        Ok(())
    }

    // Emits exactly one of the two events, mirroring `_setFrozenTokens`'s own
    // unfreeze-if-lower / freeze-if-higher split. The no-op rejection matches
    // the reference's refusal of a no-op call — see the module doc comment.
    // `ERC20ENFORCER_ROLE` in the reference.
    /// Set `account`'s frozen amount directly, to any non-negative value —
    /// **including above the account's balance**. Item 38.
    ///
    /// Reverts with [`Error::FrozenTokensUnchanged`] if `amount` equals the
    /// current frozen amount. Otherwise emits [`events::TokensFrozen`] or
    /// [`events::TokensUnfrozen`], depending on the direction of the change.
    pub fn set_frozen_tokens(
        e: Env,
        caller: Address,
        account: Address,
        amount: i128,
    ) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &caller, roles::ERC20_ENFORCER)?;
        validate::require_non_negative(amount)?;

        let current = enforcement::frozen_tokens(&e, &account);
        if amount == current {
            return Err(Error::FrozenTokensUnchanged);
        }

        enforcement::set_frozen_tokens(&e, &account, amount);
        if amount > current {
            events::TokensFrozen { account, amount: amount - current, total: amount }.publish(&e);
        } else {
            events::TokensUnfrozen { account, amount: current - amount, total: amount }.publish(&e);
        }
        Ok(())
    }

    // The access-scope reading (no `require_auth`, no caller argument)
    // matches `crate::enforcement::is_frozen` and `Self::get_frozen_tokens`.
    /// The unfrozen balance available to move: `balance - frozen`, saturating
    /// at zero. Item 39. A public view: no `require_auth`, no caller argument.
    pub fn get_active_balance(e: Env, account: Address) -> i128 {
        ttl::extend_instance(&e);
        balance::active_balance(&e, &account)
    }

    // Same access-scope reading as `Self::get_active_balance`.
    /// The partially-frozen amount held against `user_address`. Item 40. A public
    /// view: no `require_auth`, no caller argument.
    pub fn get_frozen_tokens(e: Env, user_address: Address) -> i128 {
        ttl::extend_instance(&e);
        enforcement::frozen_tokens(&e, &user_address)
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------
//
// Conformance for items 37-40 lives in `tests/conformance/enforcement_optional.rs`;
// the reference port lives in `tests/reference/erc20_enforcement_module_common.rs`
// and `erc20_enforcement_erc7551_module_common.rs`. What belongs here,
// matching `freeze.rs`'s split: both authorisation paths, the three
// mutators' bounds, `set_frozen_tokens` above balance, the equal-value
// rejection, active-balance saturation, and the event shapes and payloads.

#[cfg(test)]
mod test {
    use soroban_sdk::{
        testutils::{Address as _, Events as _},
        Address, Env, Event, String, Val,
    };

    use cmtat_types::roles;

    use crate::config::{TokenAttributes, TokenConfig};
    use crate::errors::Error;
    use crate::{balance, CmtatToken, CmtatTokenClient};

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

    /// Credit `account` directly through the balance primitive — see
    /// `sep41.rs`'s copy for why this is the sanctioned pathway rather than a
    /// bypass.
    fn seed(w: &World, account: &Address, amount: i128) {
        w.env.as_contract(&w.token, || {
            balance::update(&w.env, None, Some(account), amount).unwrap();
        });
    }

    fn assert_only_event<E: Event>(w: &World, expected: E) {
        let want: soroban_sdk::Vec<(Address, soroban_sdk::Vec<Val>, Val)> = soroban_sdk::vec![
            &w.env,
            (w.token.clone(), expected.topics(&w.env), expected.data(&w.env))
        ];
        assert_eq!(w.env.events().all(), want);
    }

    // -----------------------------------------------------------------------
    // freeze_partial_tokens — both authorisation paths, bounds, event
    // -----------------------------------------------------------------------

    #[test]
    fn freeze_partial_tokens_succeeds_with_no_role_provider_configured() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);

        client.freeze_partial_tokens(&alice, &40, &w.owner);

        assert_eq!(client.get_frozen_tokens(&alice), 40);
    }

    #[test]
    fn freeze_partial_tokens_succeeds_with_a_role_provider_configured() {
        let w = deploy(true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let enforcer = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        grant(&w, &enforcer, roles::ERC20_ENFORCER);
        seed(&w, &alice, 100);

        client.freeze_partial_tokens(&alice, &40, &enforcer);

        assert_eq!(client.get_frozen_tokens(&alice), 40);
    }

    #[test]
    fn freeze_partial_tokens_by_a_non_enforcer_is_rejected() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let outsider = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);

        assert_eq!(
            client.try_freeze_partial_tokens(&alice, &40, &outsider),
            Err(Ok(Error::Unauthorised))
        );
        assert_eq!(client.get_frozen_tokens(&alice), 0);
    }

    #[test]
    fn freeze_partial_tokens_rejects_exceeding_the_balance() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);

        assert_eq!(
            client.try_freeze_partial_tokens(&alice, &101, &w.owner),
            Err(Ok(Error::ExceedsAvailableBalance))
        );
    }

    /// Freezing accumulates on top of the existing frozen amount, rather than
    /// replacing it — `40 + 30 > 100` must be rejected even though `30 <=
    /// 100` alone would not be.
    #[test]
    fn freeze_partial_tokens_accumulates_and_bounds_against_the_total() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.freeze_partial_tokens(&alice, &70, &w.owner);

        assert_eq!(
            client.try_freeze_partial_tokens(&alice, &31, &w.owner),
            Err(Ok(Error::ExceedsAvailableBalance))
        );
        client.freeze_partial_tokens(&alice, &30, &w.owner);
        assert_eq!(client.get_frozen_tokens(&alice), 100);
    }

    #[test]
    fn freeze_partial_tokens_emits_its_event() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);

        client.freeze_partial_tokens(&alice, &40, &w.owner);

        assert_only_event(
            &w,
            crate::events::TokensFrozen { account: alice, amount: 40, total: 40 },
        );
    }

    // -----------------------------------------------------------------------
    // unfreeze_partial_tokens — both authorisation paths, bounds, event
    // -----------------------------------------------------------------------

    #[test]
    fn unfreeze_partial_tokens_succeeds_with_no_role_provider_configured() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.freeze_partial_tokens(&alice, &40, &w.owner);

        client.unfreeze_partial_tokens(&alice, &15, &w.owner);

        assert_eq!(client.get_frozen_tokens(&alice), 25);
    }

    #[test]
    fn unfreeze_partial_tokens_succeeds_with_a_role_provider_configured() {
        let w = deploy(true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let enforcer = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        grant(&w, &enforcer, roles::ERC20_ENFORCER);
        seed(&w, &alice, 100);
        client.freeze_partial_tokens(&alice, &40, &enforcer);

        client.unfreeze_partial_tokens(&alice, &15, &enforcer);

        assert_eq!(client.get_frozen_tokens(&alice), 25);
    }

    #[test]
    fn unfreeze_partial_tokens_by_a_non_enforcer_is_rejected() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let outsider = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.freeze_partial_tokens(&alice, &40, &w.owner);

        assert_eq!(
            client.try_unfreeze_partial_tokens(&alice, &10, &outsider),
            Err(Ok(Error::Unauthorised))
        );
        assert_eq!(client.get_frozen_tokens(&alice), 40);
    }

    #[test]
    fn unfreeze_partial_tokens_rejects_exceeding_the_frozen_amount() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.freeze_partial_tokens(&alice, &40, &w.owner);

        assert_eq!(
            client.try_unfreeze_partial_tokens(&alice, &41, &w.owner),
            Err(Ok(Error::ExceedsFrozenBalance))
        );
        assert_eq!(client.get_frozen_tokens(&alice), 40);
    }

    #[test]
    fn unfreeze_partial_tokens_emits_its_event() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.freeze_partial_tokens(&alice, &40, &w.owner);

        client.unfreeze_partial_tokens(&alice, &15, &w.owner);

        assert_only_event(
            &w,
            crate::events::TokensUnfrozen { account: alice, amount: 15, total: 25 },
        );
    }

    // -----------------------------------------------------------------------
    // set_frozen_tokens — both authorisation paths, above-balance, equal-value
    // -----------------------------------------------------------------------

    #[test]
    fn set_frozen_tokens_succeeds_with_no_role_provider_configured() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);

        client.set_frozen_tokens(&w.owner, &alice, &40);

        assert_eq!(client.get_frozen_tokens(&alice), 40);
    }

    #[test]
    fn set_frozen_tokens_succeeds_with_a_role_provider_configured() {
        let w = deploy(true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let enforcer = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        grant(&w, &enforcer, roles::ERC20_ENFORCER);
        seed(&w, &alice, 100);

        client.set_frozen_tokens(&enforcer, &alice, &40);

        assert_eq!(client.get_frozen_tokens(&alice), 40);
    }

    #[test]
    fn set_frozen_tokens_by_a_non_enforcer_is_rejected() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let outsider = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);

        assert_eq!(
            client.try_set_frozen_tokens(&outsider, &alice, &40),
            Err(Ok(Error::Unauthorised))
        );
        assert_eq!(client.get_frozen_tokens(&alice), 0);
    }

    /// The module's central invariant: `set_frozen_tokens`
    /// may exceed the balance freely, and every reader saturates rather than
    /// panicking (`reference-divergence.md` D-2).
    #[test]
    fn set_frozen_tokens_may_exceed_the_balance() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);

        client.set_frozen_tokens(&w.owner, &alice, &150);

        assert_eq!(client.get_frozen_tokens(&alice), 150);
        assert_eq!(client.get_active_balance(&alice), 0);
    }

    #[test]
    fn set_frozen_tokens_rejects_the_current_value() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.set_frozen_tokens(&w.owner, &alice, &40);

        assert_eq!(
            client.try_set_frozen_tokens(&w.owner, &alice, &40),
            Err(Ok(Error::FrozenTokensUnchanged))
        );
    }

    /// Zero is a legitimate target when the current amount is non-zero — the
    /// unfreeze branch of `_setFrozenTokens`.
    #[test]
    fn set_frozen_tokens_can_release_everything() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.set_frozen_tokens(&w.owner, &alice, &40);

        client.set_frozen_tokens(&w.owner, &alice, &0);

        assert_eq!(client.get_frozen_tokens(&alice), 0);
    }

    #[test]
    fn set_frozen_tokens_emits_tokens_frozen_when_raising_the_amount() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.set_frozen_tokens(&w.owner, &alice, &40);

        client.set_frozen_tokens(&w.owner, &alice, &55);

        assert_only_event(
            &w,
            crate::events::TokensFrozen { account: alice, amount: 15, total: 55 },
        );
    }

    #[test]
    fn set_frozen_tokens_emits_tokens_unfrozen_when_lowering_the_amount() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.set_frozen_tokens(&w.owner, &alice, &40);

        client.set_frozen_tokens(&w.owner, &alice, &25);

        assert_only_event(
            &w,
            crate::events::TokensUnfrozen { account: alice, amount: 15, total: 25 },
        );
    }

    // -----------------------------------------------------------------------
    // get_active_balance — item 39, including saturation
    // -----------------------------------------------------------------------

    #[test]
    fn get_active_balance_is_balance_minus_frozen() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.freeze_partial_tokens(&alice, &35, &w.owner);

        assert_eq!(client.get_active_balance(&alice), 65);
    }

    #[test]
    fn get_active_balance_saturates_at_zero_when_frozen_exceeds_balance() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.set_frozen_tokens(&w.owner, &alice, &150);

        assert_eq!(client.get_active_balance(&alice), 0);
    }

    // -----------------------------------------------------------------------
    // get_frozen_tokens — item 40
    // -----------------------------------------------------------------------

    #[test]
    fn get_frozen_tokens_is_zero_by_default() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        assert_eq!(client.get_frozen_tokens(&alice), 0);
    }

    // -----------------------------------------------------------------------
    // batch_freeze_partial_tokens / batch_unfreeze_partial_tokens
    // -----------------------------------------------------------------------

    #[test]
    fn batch_freeze_partial_tokens_freezes_each_holder_and_emits_per_item() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        seed(&w, &alice, 100);
        seed(&w, &bob, 50);

        client.batch_freeze_partial_tokens(
            &soroban_sdk::vec![&w.env, alice.clone(), bob.clone()],
            &soroban_sdk::vec![&w.env, 40, 50],
            &w.owner,
        );

        let first = crate::events::TokensFrozen { account: alice.clone(), amount: 40, total: 40 };
        let second = crate::events::TokensFrozen { account: bob.clone(), amount: 50, total: 50 };
        let want: soroban_sdk::Vec<(Address, soroban_sdk::Vec<Val>, Val)> = soroban_sdk::vec![
            &w.env,
            (w.token.clone(), first.topics(&w.env), first.data(&w.env)),
            (w.token.clone(), second.topics(&w.env), second.data(&w.env))
        ];
        assert_eq!(w.env.events().all(), want);
        assert_eq!(client.get_frozen_tokens(&alice), 40);
        assert_eq!(client.get_frozen_tokens(&bob), 50);
    }

    /// A rejection on a later item reverts the earlier ones: the batch is one
    /// operation, as the single-item calls it repeats are.
    #[test]
    fn batch_freeze_partial_tokens_is_atomic() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        seed(&w, &alice, 100);
        seed(&w, &bob, 50);

        assert_eq!(
            client.try_batch_freeze_partial_tokens(
                &soroban_sdk::vec![&w.env, alice.clone(), bob.clone()],
                &soroban_sdk::vec![&w.env, 40, 51],
                &w.owner,
            ),
            Err(Ok(Error::ExceedsAvailableBalance))
        );
        assert_eq!(client.get_frozen_tokens(&alice), 0);
    }

    // The role check runs before the shape check, as in OpenZeppelin's RWA
    // token: a caller without the role learns nothing about the batch. An
    // empty batch cannot show the order, so a mismatched one does.
    #[test]
    fn the_partial_freeze_batches_check_the_role_before_the_batch_shape() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let outsider = Address::generate(&w.env);
        let two = soroban_sdk::vec![&w.env, Address::generate(&w.env), Address::generate(&w.env)];
        let one = soroban_sdk::vec![&w.env, 1i128];
        assert_eq!(
            client.try_batch_freeze_partial_tokens(&two, &one, &outsider),
            Err(Ok(Error::Unauthorised))
        );
        assert_eq!(
            client.try_batch_unfreeze_partial_tokens(&two, &one, &outsider),
            Err(Ok(Error::Unauthorised))
        );
    }

    #[test]
    fn batch_freeze_partial_tokens_rejects_a_bad_batch_and_a_non_enforcer() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let outsider = Address::generate(&w.env);
        seed(&w, &alice, 100);
        let one = soroban_sdk::vec![&w.env, alice.clone()];

        // An empty batch is a no-op, as in OpenZeppelin's RWA token (D-22).
        assert_eq!(
            client.try_batch_freeze_partial_tokens(
                &soroban_sdk::vec![&w.env],
                &soroban_sdk::vec![&w.env],
                &w.owner
            ),
            Ok(Ok(()))
        );
        assert_eq!(
            client.try_batch_freeze_partial_tokens(
                &one,
                &soroban_sdk::vec![&w.env, 1, 2],
                &w.owner
            ),
            Err(Ok(Error::InvalidBatch))
        );
        assert_eq!(
            client.try_batch_freeze_partial_tokens(&one, &soroban_sdk::vec![&w.env, -1], &w.owner),
            Err(Ok(Error::NegativeAmount))
        );
        assert_eq!(
            client.try_batch_freeze_partial_tokens(&one, &soroban_sdk::vec![&w.env, 1], &outsider),
            Err(Ok(Error::Unauthorised))
        );
    }

    #[test]
    fn batch_freeze_partial_tokens_takes_sixty_items() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let n = 60;
        let mut accounts = soroban_sdk::Vec::new(&w.env);
        let mut amounts = soroban_sdk::Vec::new(&w.env);
        for _ in 0..n {
            let a = Address::generate(&w.env);
            seed(&w, &a, 10);
            accounts.push_back(a);
            amounts.push_back(5i128);
        }
        w.env.cost_estimate().budget().reset_unlimited();

        client.batch_freeze_partial_tokens(&accounts, &amounts, &w.owner);

        assert_eq!(client.get_frozen_tokens(&accounts.get(n - 1).unwrap()), 5);
    }

    #[test]
    fn batch_unfreeze_partial_tokens_releases_each_holder_and_is_atomic() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        seed(&w, &alice, 100);
        seed(&w, &bob, 50);
        client.freeze_partial_tokens(&alice, &40, &w.owner);
        client.freeze_partial_tokens(&bob, &50, &w.owner);
        let both = soroban_sdk::vec![&w.env, alice.clone(), bob.clone()];

        assert_eq!(
            client.try_batch_unfreeze_partial_tokens(
                &both,
                &soroban_sdk::vec![&w.env, 10, 51],
                &w.owner
            ),
            Err(Ok(Error::ExceedsFrozenBalance))
        );
        assert_eq!(client.get_frozen_tokens(&alice), 40);

        client.batch_unfreeze_partial_tokens(&both, &soroban_sdk::vec![&w.env, 10, 50], &w.owner);
        assert_eq!(client.get_frozen_tokens(&alice), 30);
        assert_eq!(client.get_frozen_tokens(&bob), 0);
    }

    #[test]
    fn batch_unfreeze_partial_tokens_requires_the_erc20_enforcer_role() {
        let w = deploy(true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let enforcer = Address::generate(&w.env);
        let address_enforcer = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        grant(&w, &enforcer, roles::ERC20_ENFORCER);
        grant(&w, &address_enforcer, roles::ENFORCER);
        seed(&w, &alice, 100);
        client.freeze_partial_tokens(&alice, &40, &enforcer);
        let one = soroban_sdk::vec![&w.env, alice.clone()];

        // The address-freeze role is a different role (see the module doc).
        assert_eq!(
            client.try_batch_unfreeze_partial_tokens(
                &one,
                &soroban_sdk::vec![&w.env, 10],
                &address_enforcer
            ),
            Err(Ok(Error::Unauthorised))
        );
        client.batch_unfreeze_partial_tokens(&one, &soroban_sdk::vec![&w.env, 10], &enforcer);
        assert_eq!(client.get_frozen_tokens(&alice), 30);
    }
}
