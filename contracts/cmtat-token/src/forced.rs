//! Forced operations — item 37 (`forced_transfer`, and `recover_balance`),
//! and `forced_burn` (no spec item — CMTA's extended-features table; on
//! Standard, the reference's `forcedTransfer(from, address(0))` under its own
//! name, D-2, D-68).
//!
//! `recover_balance`'s freeze migration follows OpenZeppelin stellar-contracts,
//! packages/tokens/src/rwa/storage.rs, `RWA::recover_balance` (MIT).
//! https://github.com/OpenZeppelin/stellar-contracts
//!
//! # Reference
//!
//! `ERC20EnforcementModuleInternal._forcedTransfer` +
//! `ERC20EnforcementModule.forcedTransfer` for the transfer half;
//! `0_CMTATBaseCore.sol`'s `forcedBurn` for the burn half on Light, and
//! `_forcedTransfer`'s burn branch for it on Standard (D-68). Gated here on a
//! **single** dedicated role, [`cmtat_types::roles::FORCED_TRANSFER`] — the
//! reference gates both on `DEFAULT_ADMIN_ROLE` through two distinct hooks
//! that resolve to the same role; giving the pair their own grantable role
//! instead is a deliberate divergence, recorded as `reference-divergence.md`
//! D-18.
//!
//! # `forced_transfer` never burns — D-2
//!
//! The reference burns when `to == address(0)`. Soroban's `Address` has no
//! zero value, so that sentinel does not exist here, and `forced_transfer`
//! never reduces supply — `forced_burn` is the only cancellation path. This
//! also matches CMTA's own preference where an implementation has both
//! functions: "only `forcedBurn` SHOULD burn tokens, and `forcedTransfer`
//! SHOULD NOT burn tokens" (divergence D-2).
//!
//! # Both forced operations ignore pause and deactivation, unconditionally
//!
//! Not configurable. Item 6's pause delegation is scoped to "token creation
//! and deletion operations"; neither forced operation is either, and an
//! issuer able to block a court-ordered transfer or cancellation by pausing
//! the contract would defeat the purpose of item 37. This falls out of
//! [`validate::validate_transfer`]'s existing `TransferKind::Forced` branch
//! for `forced_transfer`, which skips every token-side check including
//! deactivation. `forced_burn`
//! has no shared validator to route through (`validate_burn` refuses a
//! frozen holder, whose tokens this function exists to reach), so it is
//! written here directly, deliberately mirroring
//! that same "ignore pause and deactivation" shape rather than reusing
//! `validate_burn`.
//!
//! **Whether this is the right call for deactivation is still an open
//! question**, not one this file settles: `reference-divergence.md` D-7
//! records it as an unresolved conflict between a literal reading of item
//! 9 ("the issuer can no longer create or cancel tokens") and the reference's
//! ERC-8343-cited position that forced operations survive deactivation. What
//! this file does is keep both forced paths **consistent with each other** —
//! `forced_transfer` ignores deactivation via `validate_transfer`'s
//! Forced-kind skip, and `forced_burn` matches it rather than being a second,
//! differently-behaved forced path.

#[cfg(feature = "standard")]
use soroban_sdk::Vec;
use soroban_sdk::{contractimpl, Address, Env};

use cmtat_types::{roles, ComplianceHook, TransferKind};

use crate::errors::Error;
use crate::{
    auth, balance, enforcement, events, rule_engine, ttl, validate, CmtatToken, CmtatTokenArgs,
    CmtatTokenClient,
};
// Only `spend_allowance_capped` reaches the allowance ledger, and only
// `forced_transfer` calls that — both Standard's. `forced_burn`, which is
// Light's half of the pair, spends no allowance.
#[cfg(feature = "standard")]
use crate::allowance;

/// Release frozen tokens ahead of a forced move. Line-for-line port of the
/// reference's `_unfreezeTokens(account, value)` — read this against it
/// before changing anything here.
///
/// Rejects with [`Error::ExceedsAvailableBalance`] if `value` exceeds the
/// account's total balance (the reference's own
/// `CMTAT_ERC20EnforcementModule_ValueExceedsAvailableBalance`, the same code
/// `freeze_partial_tokens` uses for its bound). Otherwise computes the
/// **saturating** active balance and, only if `value` exceeds it, reduces the
/// frozen amount by exactly the shortfall — never by the whole `value`, and
/// never past zero. Emits [`events::TokensUnfrozen`] only when it actually
/// released something, matching the reference's own conditional emit.
#[cfg(feature = "standard")]
fn unfreeze_for_forced_move(e: &Env, account: &Address, value: i128) -> Result<(), Error> {
    let bal = balance::balance(e, account);
    if value > bal {
        return Err(Error::ExceedsAvailableBalance);
    }

    let frozen = enforcement::frozen_tokens(e, account);
    // Frozen amounts can be > balance through `set_frozen_tokens`; saturate
    // rather than underflow (`reference-divergence.md` D-2).
    let active = if frozen >= bal { 0 } else { bal - frozen };

    if value > active {
        let to_unfreeze = value - active;
        // Safe: derivable that `frozen >= to_unfreeze` in both branches above
        // — see `partial_freeze.rs`'s module doc comment on the invariant,
        // and `docs/reference-divergence.md` D-2's saturation note.
        let new_frozen = frozen - to_unfreeze;
        enforcement::set_frozen_tokens(e, account, new_frozen);
        events::TokensUnfrozen { account: account.clone(), amount: to_unfreeze, total: new_frozen }
            .publish(e);
    }
    Ok(())
}

/// Spend `min(allowance(from, to), amount)` of the from→to allowance, leaving
/// an unlimited approval (`i128::MAX`) untouched. Mirrors the reference's
/// `_forcedTransfer` allowance block: `if (currentAllowance > 0 &&
/// currentAllowance < type(uint256).max)`. Emits **nothing**: SEP-41
/// has no `Spend` event, and `transfer_from` already spends allowances
/// silently on this contract, so enforcement is consistent with the
/// delegated path rather than special.
#[cfg(feature = "standard")]
fn spend_allowance_capped(
    e: &Env,
    from: &Address,
    to: &Address,
    amount: i128,
) -> Result<(), Error> {
    let current = allowance::allowance(e, from, to);
    if current > 0 && current < i128::MAX {
        let spent = if current < amount { current } else { amount };
        // Never errors: `spent <= current` by construction, and
        // `spend_allowance` only rejects a shortfall, which cannot occur here.
        allowance::spend_allowance(e, from, to, spent)?;
    }
    Ok(())
}

/// One forced move: the body of `forced_transfer` and of each item of
/// `batch_forced_transfer`. The role check is the caller's.
#[cfg(feature = "standard")]
fn forced_transfer_one(
    e: &Env,
    operator: &Address,
    from: Address,
    to: Address,
    amount: i128,
) -> Result<(), Error> {
    if from == to {
        return Err(Error::SelfTransferNotAllowed);
    }

    let from_snapshot = balance::account_snapshot(e, &from);
    let to_snapshot = balance::account_snapshot(e, &to);
    validate::validate_transfer(e, &from_snapshot, &to_snapshot, amount, &TransferKind::Forced)?;

    unfreeze_for_forced_move(e, &from, amount)?;
    spend_allowance_capped(e, &from, &to, amount)?;
    balance::update(e, Some(&from), Some(&to), amount)?;

    events::transfer(e, &from, &to, amount, None);
    events::ForcedTransfer { enforcer: operator.clone(), from, to, amount }.publish(e);
    Ok(())
}

#[contractimpl]
impl CmtatToken {
    // Passes [`TransferKind::Forced`] through [`validate::validate_transfer`]
    // rather than bypassing it — the rule engine must still learn the
    // movement happened, or a stateful rule desynchronises (divergence
    // D-8). `from == to` is checked **first**, before any accounting,
    // because the move would otherwise be a no-op that still releases
    // frozen tokens via the unfreeze step below. The enforcer's identity is
    // not otherwise recoverable from the SEP-41 stream, which is why
    // `ForcedTransfer` is emitted after `transfer` rather than folded into
    // it.
    // The role is divergence D-18; the allowance spend is D-3;
    // never burning is D-2.
    /// Move `amount` from `from` to `to` without the holder's consent. Item
    /// 37. `FORCED_TRANSFER` role.
    ///
    /// Rejects `from == to` ([`Error::SelfTransferNotAllowed`]) and an amount
    /// above `from`'s total balance ([`Error::ExceedsAvailableBalance`]).
    /// Releases frozen tokens as needed to cover the move but **never
    /// burns** — supply is unchanged; use `forced_burn` to cancel tokens.
    /// Ignores pause and deactivation. Spends the from→to allowance, capped
    /// at its current value; an unlimited allowance is untouched.
    ///
    /// Emits SEP-41 `transfer`, then [`events::ForcedTransfer`].
    // Standard's. The split is the reference's own and it is not symmetric:
    // `forcedBurn` is defined at `0_CMTATBaseCore.sol:240` and nowhere else,
    // so upstream it is Light-only, while `forcedTransfer` comes from
    // `ERC20EnforcementModule` which only `CMTATBaseCommon` inherits. We
    // carry both wherever either appears, which is why our variants nest
    // and the reference's do not.
    #[cfg(feature = "standard")]
    pub fn forced_transfer(
        e: Env,
        from: Address,
        to: Address,
        amount: i128,
        operator: Address,
    ) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &operator, roles::FORCED_TRANSFER)?;
        forced_transfer_one(&e, &operator, from, to, amount)
    }

    // Not in the reference, which has no batch forced transfer. Present because
    // OpenZeppelin's RWA token has it, under this name and with this argument
    // order, and T-REX tooling calls it (ERC-3643's `batchForcedTransfer`).
    /// Force `amounts[i]` from `from_list[i]` to `to_list[i]`, for each `i`, in
    /// one call. Item 37, batched. `FORCED_TRANSFER` role.
    ///
    /// The three lists must be the same length
    /// ([`Error::InvalidBatch`]). Each item is checked and applied as in
    /// `forced_transfer`, so any rejection reverts the whole call. Emits
    /// `transfer` then `forced_transfer` per item.
    #[cfg(feature = "standard")]
    pub fn batch_forced_transfer(
        e: Env,
        from_list: Vec<Address>,
        to_list: Vec<Address>,
        amounts: Vec<i128>,
        operator: Address,
    ) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &operator, roles::FORCED_TRANSFER)?;
        let len = from_list.len();
        if to_list.len() != len || amounts.len() != len {
            return Err(Error::InvalidBatch);
        }

        for i in 0..len {
            forced_transfer_one(
                &e,
                &operator,
                from_list.get(i).unwrap(),
                to_list.get(i).unwrap(),
                amounts.get(i).unwrap(),
            )?;
        }
        Ok(())
    }

    // Not in the reference, which recovers a lost wallet with
    // `forcedTransfer` (ERC-7943: "used for regulatory compliance or recovery
    // scenarios"). Present because OpenZeppelin's RWA token has it, under this
    // name and argument order, and T-REX tooling calls it (ERC-3643's
    // `recoveryAddress`); it is item 37's forced transfer of the whole
    // balance, with the freeze state following the investor.
    //
    // OpenZeppelin's version also requires `new_account` to be the identity
    // registry's recovery target for `old_account`. This token has no
    // identity stack (CMTAT carries ERC-3643 "without on-chain identity"), so
    // the `FORCED_TRANSFER` role is the whole authorisation. The rule engine
    // learns of the move as a forced transfer, where OpenZeppelin reports a
    // distinct recovery kind.
    //
    // The order is OpenZeppelin's: the address freeze moves first, so it
    // follows the investor even when the old account holds nothing. Freezing
    // `new_account` is ENFORCER's power, not FORCED_TRANSFER's, so moving the
    // freeze needs both roles: with the forced-transfer role alone, a frozen
    // `old_account` would let its holder freeze any address while moving
    // nothing. The frozen amount that moves is exactly what the forced move
    // releases on the old account, so a frozen figure above the balance (D-2)
    // leaves its excess where it was. The forced move spends an allowance from
    // `old_account` to `new_account` as `forced_transfer` does, where
    // OpenZeppelin leaves allowances alone.
    /// Move all of `old_account`'s tokens to `new_account`, a lost wallet's
    /// replacement. `FORCED_TRANSFER` role. Standard only.
    ///
    /// If `old_account` is frozen, `new_account` is frozen too, which also
    /// needs the `ENFORCER` role. A partially frozen amount on `old_account` is
    /// frozen again on `new_account`. Rejects `old_account == new_account`
    /// ([`Error::SelfTransferNotAllowed`]).
    /// Ignores pause and deactivation. Returns `false`, having moved nothing,
    /// when `old_account` holds no tokens.
    ///
    /// Emits `address_frozen` if the freeze moves, then `transfer` and
    /// `forced_transfer` (with `tokens_unfrozen` and `tokens_frozen` around
    /// them if a frozen amount moves), then `recovery_success`.
    #[cfg(feature = "standard")]
    pub fn recover_balance(
        e: Env,
        old_account: Address,
        new_account: Address,
        operator: Address,
    ) -> Result<bool, Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &operator, roles::FORCED_TRANSFER)?;
        if old_account == new_account {
            return Err(Error::SelfTransferNotAllowed);
        }

        if enforcement::is_frozen(&e, &old_account) {
            if !auth::has_role(&e, &operator, roles::ENFORCER) {
                return Err(Error::Unauthorised);
            }
            enforcement::set_frozen(&e, &new_account, true);
            events::AddressFrozen {
                account: new_account.clone(),
                frozen: true,
                enforcer: operator.clone(),
            }
            .publish(&e);
        }

        let amount = balance::balance(&e, &old_account);
        if amount == 0 {
            return Ok(false);
        }

        let frozen_before = enforcement::frozen_tokens(&e, &old_account);
        forced_transfer_one(&e, &operator, old_account.clone(), new_account.clone(), amount)?;
        let released = frozen_before - enforcement::frozen_tokens(&e, &old_account);
        if released > 0 {
            let total = enforcement::frozen_tokens(&e, &new_account)
                .checked_add(released)
                .ok_or(Error::BalanceOverflow)?;
            enforcement::set_frozen_tokens(&e, &new_account, total);
            events::TokensFrozen { account: new_account.clone(), amount: released, total }
                .publish(&e);
        }

        events::RecoverySuccess { old_account, new_account }.publish(&e);
        Ok(true)
    }

    // Standard `burn` refuses a frozen address (CMTA's MUST NOT,
    // `validate.rs`'s `validate_burn`), and this reaches the tokens it never
    // touches. It does not route through `validate_burn` itself — that
    // validator refuses the frozen holder this function exists to reach,
    // and unlike `forced_transfer` there is no `TransferKind`-skip
    // branch to lean on for burn — so the rule engine is notified directly,
    // carrying [`TransferKind::Forced`], so stateful rules stay in step
    // (divergence D-8).
    //
    // Each variant follows its own reference base (D-68). Light's
    // `forcedBurn` requires a whole-address freeze and goes straight to
    // `_burn`. The reference's Standard has no `forcedBurn`: it cancels through
    // `forcedTransfer(from, address(0))`, whose `_forcedTransfer` requires no
    // freeze and calls `_unfreezeTokens` before `_burn`, so on Standard this
    // releases frozen tokens through [`unfreeze_for_forced_move`], as
    // `forced_transfer` does. `forced_burn_rejects_an_unfrozen_target` and
    // `forced_burn_releases_frozen_tokens_as_needed` pin the two.
    // Not one of the 42 — CMTA's extended-features table, the route to tokens
    // a standard `burn` can never reach. The role is
    // divergence D-18. `clawback` rather than `burn` because SEP-41 forbids
    // emitting both, and a seizure recorded as a voluntary cancellation would
    // mislead every indexer.
    /// Cancel `amount` tokens from `from` without the holder's consent.
    /// `FORCED_TRANSFER` role. Rejects an amount above `from`'s balance.
    /// Ignores pause and deactivation.
    ///
    /// Light: requires `from` to be frozen by `set_address_frozen`, else
    /// [`Error::AddressIsNotFrozen`]. Standard: any holder, frozen or not;
    /// releases as much of a partial freeze as the burn needs, emitting
    /// `tokens_unfrozen`.
    ///
    /// Emits SEP-41 `clawback`, then [`events::ForcedBurn`].
    pub fn forced_burn(e: Env, caller: Address, from: Address, amount: i128) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &caller, roles::FORCED_TRANSFER)?;
        validate::require_non_negative(amount)?;

        #[cfg(not(feature = "standard"))]
        if !enforcement::is_frozen(&e, &from) {
            return Err(Error::AddressIsNotFrozen);
        }

        let from_snapshot = balance::account_snapshot(&e, &from);
        rule_engine::notify(
            &e,
            &ComplianceHook::Destroyed,
            Some(&from_snapshot),
            None,
            amount,
            &TransferKind::Forced,
        );

        #[cfg(feature = "standard")]
        unfreeze_for_forced_move(&e, &from, amount)?;
        balance::update(&e, Some(&from), None, amount)?;

        events::clawback(&e, &from, amount);
        events::ForcedBurn { enforcer: caller, from, amount }.publish(&e);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------
//
// Conformance for item 37 lives in `tests/conformance/enforcement_optional.rs`;
// the reference port lives in `tests/reference/erc20_enforcement_module_common.rs`
// and `erc20_enforcement_erc7551_module_common.rs`. What belongs here: both
// authorisation paths, the `from == to` rejection, the unfreeze-before-move
// adjustment across its branches, `forced_burn`'s frozen-target requirement
// (Light) and its release of frozen tokens (Standard), the no-`burn`-event
// assertion, and the allowance-spend cap.

#[cfg(test)]
mod test {
    use soroban_sdk::{
        testutils::{Address as _, Events as _},
        Address, Env, String, Symbol, TryFromVal, Val,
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

    fn seed(w: &World, account: &Address, amount: i128) {
        w.env.as_contract(&w.token, || {
            balance::update(&w.env, None, Some(account), amount).unwrap();
        });
    }

    /// Every event the token published during the call under test, in order,
    /// decoded to `(topics, data)`. Needed here (rather than
    /// `assert_only_event`, which requires the call to have published exactly one event) because
    /// both `forced_transfer` and `forced_burn` publish **two** events per
    /// call — the SEP-41 one, then the CMTAT enforcement one — and
    /// proving `forced_burn` never emits `burn` alongside `clawback` needs to
    /// see the whole set, not just the last entry. Mirrors
    /// `tests/common/mod.rs`'s `last_event` decode, generalised to every
    /// entry — duplicated here rather than shared since unit tests in the
    /// library crate cannot reach the integration test harness.
    fn all_events(w: &World) -> soroban_sdk::Vec<(soroban_sdk::Vec<Val>, Val)> {
        use soroban_sdk::xdr;
        let raw = w.env.events().all();
        let mut result = soroban_sdk::Vec::new(&w.env);
        for event in raw.events().iter() {
            let xdr::ContractEventBody::V0(body) = &event.body;
            let mut topics = soroban_sdk::Vec::<Val>::new(&w.env);
            for topic in body.topics.iter() {
                topics.push_back(Val::try_from_val(&w.env, topic).unwrap());
            }
            let data = Val::try_from_val(&w.env, &body.data).unwrap();
            result.push_back((topics, data));
        }
        result
    }

    /// The event-name topic (index 0) of a decoded `(topics, data)` pair.
    fn event_name(w: &World, topics: &soroban_sdk::Vec<Val>) -> Symbol {
        Symbol::try_from_val(&w.env, &topics.get(0).unwrap()).unwrap()
    }

    // -----------------------------------------------------------------------
    // forced_transfer — both authorisation paths, self-transfer, allowance
    // -----------------------------------------------------------------------

    #[cfg(feature = "standard")]
    #[test]
    fn forced_transfer_succeeds_with_no_role_provider_configured() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        seed(&w, &alice, 100);

        client.forced_transfer(&alice, &bob, &40, &w.owner);

        assert_eq!(client.balance(&alice), 60);
        assert_eq!(client.balance(&bob), 40);
    }

    #[cfg(feature = "standard")]
    #[test]
    fn forced_transfer_succeeds_with_a_role_provider_configured() {
        let w = deploy(true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let enforcer = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        grant(&w, &enforcer, roles::FORCED_TRANSFER);
        seed(&w, &alice, 100);

        client.forced_transfer(&alice, &bob, &40, &enforcer);

        assert_eq!(client.balance(&bob), 40);
    }

    #[cfg(feature = "standard")]
    #[test]
    fn forced_transfer_by_a_non_enforcer_is_rejected() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let outsider = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        seed(&w, &alice, 100);

        assert_eq!(
            client.try_forced_transfer(&alice, &bob, &40, &outsider),
            Err(Ok(Error::Unauthorised))
        );
        assert_eq!(client.balance(&alice), 100);
    }

    #[cfg(feature = "standard")]
    /// Guards the `from == to` check in `forced_transfer`: without it, this
    /// fails.
    #[test]
    fn forced_transfer_rejects_a_self_transfer() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.freeze_partial_tokens(&alice, &50, &w.owner);

        assert_eq!(
            client.try_forced_transfer(&alice, &alice, &50, &w.owner),
            Err(Ok(Error::SelfTransferNotAllowed))
        );
        // The frozen tokens were not released by the rejected attempt.
        assert_eq!(client.get_frozen_tokens(&alice), 50);
        assert_eq!(client.balance(&alice), 100);
    }

    #[cfg(feature = "standard")]
    /// Guards the `unfreeze_for_forced_move` call inside `forced_transfer`:
    /// without it, this fails — the active balance would stay stale at 10
    /// instead of reflecting the release.
    #[test]
    fn forced_transfer_releases_only_the_shortfall_when_it_unfreezes() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.freeze_partial_tokens(&alice, &60, &w.owner);
        // active balance is 40; moving 70 must release exactly 30.

        client.forced_transfer(&alice, &bob, &70, &w.owner);

        assert_eq!(client.get_frozen_tokens(&alice), 30);
        assert_eq!(client.balance(&alice), 30);
        assert_eq!(client.get_active_balance(&alice), 0);
    }

    #[cfg(feature = "standard")]
    /// The unfreeze step must not fire — and must not error — when the
    /// active balance already covers the move.
    #[test]
    fn forced_transfer_does_not_unfreeze_when_the_active_balance_already_covers_it() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.freeze_partial_tokens(&alice, &5, &w.owner);

        client.forced_transfer(&alice, &bob, &20, &w.owner);

        assert_eq!(client.get_frozen_tokens(&alice), 5);
    }

    #[cfg(feature = "standard")]
    #[test]
    fn forced_transfer_rejects_a_value_exceeding_the_total_balance() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        seed(&w, &alice, 50);

        assert_eq!(
            client.try_forced_transfer(&alice, &bob, &51, &w.owner),
            Err(Ok(Error::ExceedsAvailableBalance))
        );
    }

    #[cfg(feature = "standard")]
    #[test]
    fn forced_transfer_never_reduces_total_supply() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        seed(&w, &alice, 100);
        let supply_before = client.total_supply();

        client.forced_transfer(&alice, &bob, &40, &w.owner);

        assert_eq!(client.total_supply(), supply_before);
    }

    #[cfg(feature = "standard")]
    #[test]
    fn forced_transfer_succeeds_while_paused() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.pause(&w.owner);

        client.forced_transfer(&alice, &bob, &40, &w.owner);

        assert_eq!(client.balance(&bob), 40);
    }

    #[cfg(feature = "standard")]
    #[test]
    fn forced_transfer_spends_the_from_to_allowance_capped() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        seed(&w, &alice, 100);
        let expiry = w.env.ledger().sequence() + 100;
        client.approve(&alice, &bob, &10, &expiry);

        client.forced_transfer(&alice, &bob, &40, &w.owner);

        // Only the 10 that existed is spent — capped, not the full 40.
        assert_eq!(client.allowance(&alice, &bob), 0);
    }

    #[cfg(feature = "standard")]
    #[test]
    fn forced_transfer_leaves_an_unlimited_allowance_untouched() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.approve(&alice, &bob, &i128::MAX, &u32::MAX);

        client.forced_transfer(&alice, &bob, &40, &w.owner);

        assert_eq!(client.allowance(&alice, &bob), i128::MAX);
    }

    #[cfg(feature = "standard")]
    #[test]
    fn forced_transfer_emits_transfer_then_forced_transfer() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        seed(&w, &alice, 100);

        client.forced_transfer(&alice, &bob, &40, &w.owner);

        let events = all_events(&w);
        assert_eq!(events.len(), 2);
        let (t0, _) = events.get(0).unwrap();
        assert_eq!(event_name(&w, &t0), Symbol::new(&w.env, "transfer"));
        let (t1, _) = events.get(1).unwrap();
        assert_eq!(event_name(&w, &t1), Symbol::new(&w.env, "forced_transfer"));
    }

    #[cfg(feature = "standard")]
    /// The unfreeze adjustment's own event must land **before** the
    /// transfer/forced_transfer pair, matching the reference's call order —
    /// `_unfreezeTokens` runs before `_transfer`.
    #[test]
    fn forced_transfer_emits_tokens_unfrozen_before_transfer_when_it_unfreezes() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.freeze_partial_tokens(&alice, &60, &w.owner);

        client.forced_transfer(&alice, &bob, &70, &w.owner);

        let events = all_events(&w);
        assert_eq!(events.len(), 3);
        let (t0, _) = events.get(0).unwrap();
        assert_eq!(event_name(&w, &t0), Symbol::new(&w.env, "tokens_unfrozen"));
        let (t1, _) = events.get(1).unwrap();
        assert_eq!(event_name(&w, &t1), Symbol::new(&w.env, "transfer"));
        let (t2, _) = events.get(2).unwrap();
        assert_eq!(event_name(&w, &t2), Symbol::new(&w.env, "forced_transfer"));
    }

    // -----------------------------------------------------------------------
    // batch_forced_transfer
    // -----------------------------------------------------------------------

    #[cfg(feature = "standard")]
    #[test]
    fn batch_forced_transfer_moves_each_triple_with_both_events_per_item() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        let carol = Address::generate(&w.env);
        seed(&w, &alice, 100);
        seed(&w, &bob, 50);

        client.batch_forced_transfer(
            &soroban_sdk::vec![&w.env, alice.clone(), bob.clone()],
            &soroban_sdk::vec![&w.env, carol.clone(), carol.clone()],
            &soroban_sdk::vec![&w.env, 30, 50],
            &w.owner,
        );

        let events = all_events(&w);
        let names: soroban_sdk::Vec<Symbol> = soroban_sdk::Vec::from_iter(
            &w.env,
            events.iter().map(|(topics, _)| event_name(&w, &topics)),
        );
        let transfer = Symbol::new(&w.env, "transfer");
        let forced = Symbol::new(&w.env, "forced_transfer");
        assert_eq!(
            names,
            soroban_sdk::vec![&w.env, transfer.clone(), forced.clone(), transfer, forced]
        );
        assert_eq!(client.balance(&alice), 70);
        assert_eq!(client.balance(&bob), 0);
        assert_eq!(client.balance(&carol), 80);
    }

    /// A rejected later item reverts the earlier ones, including the frozen
    /// tokens an earlier item released.
    #[cfg(feature = "standard")]
    #[test]
    fn batch_forced_transfer_is_atomic() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.freeze_partial_tokens(&alice, &100, &w.owner);

        assert_eq!(
            client.try_batch_forced_transfer(
                &soroban_sdk::vec![&w.env, alice.clone(), bob.clone()],
                &soroban_sdk::vec![&w.env, bob.clone(), bob.clone()],
                &soroban_sdk::vec![&w.env, 30, 1],
                &w.owner,
            ),
            Err(Ok(Error::SelfTransferNotAllowed))
        );
        assert_eq!(client.balance(&alice), 100);
        assert_eq!(client.get_frozen_tokens(&alice), 100);
    }

    #[cfg(feature = "standard")]
    // The role check runs before the shape check, as in OpenZeppelin's RWA
    // token: a caller without the role learns nothing about the batch. An
    // empty batch cannot show the order, so a mismatched one does.
    #[test]
    fn batch_forced_transfer_checks_the_role_before_the_batch_shape() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let outsider = Address::generate(&w.env);
        let two = soroban_sdk::vec![&w.env, Address::generate(&w.env), Address::generate(&w.env)];
        let one = soroban_sdk::vec![&w.env, Address::generate(&w.env)];
        assert_eq!(
            client.try_batch_forced_transfer(
                &two,
                &one,
                &soroban_sdk::vec![&w.env, 1i128],
                &outsider
            ),
            Err(Ok(Error::Unauthorised))
        );
    }

    #[cfg(feature = "standard")]
    #[test]
    fn batch_forced_transfer_rejects_a_bad_batch_and_a_non_enforcer() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        let outsider = Address::generate(&w.env);
        seed(&w, &alice, 100);
        let from = soroban_sdk::vec![&w.env, alice.clone()];
        let to = soroban_sdk::vec![&w.env, bob.clone()];
        let empty: soroban_sdk::Vec<Address> = soroban_sdk::vec![&w.env];

        // An empty batch is a no-op, as in OpenZeppelin's RWA token (D-22).
        assert_eq!(
            client.try_batch_forced_transfer(&empty, &empty, &soroban_sdk::vec![&w.env], &w.owner),
            Ok(Ok(()))
        );
        // Each of the three lengths can be the odd one out.
        assert_eq!(
            client.try_batch_forced_transfer(
                &soroban_sdk::vec![&w.env, alice.clone(), alice.clone()],
                &to,
                &soroban_sdk::vec![&w.env, 1],
                &w.owner
            ),
            Err(Ok(Error::InvalidBatch))
        );
        assert_eq!(
            client.try_batch_forced_transfer(
                &from,
                &soroban_sdk::vec![&w.env, bob.clone(), bob.clone()],
                &soroban_sdk::vec![&w.env, 1],
                &w.owner
            ),
            Err(Ok(Error::InvalidBatch))
        );
        assert_eq!(
            client.try_batch_forced_transfer(
                &from,
                &to,
                &soroban_sdk::vec![&w.env, 1, 2],
                &w.owner
            ),
            Err(Ok(Error::InvalidBatch))
        );
        assert_eq!(
            client.try_batch_forced_transfer(&from, &to, &soroban_sdk::vec![&w.env, 1], &outsider),
            Err(Ok(Error::Unauthorised))
        );
        assert_eq!(client.balance(&alice), 100);
    }

    // The event limit binds first here: each item emits SEP-41's `transfer`
    // and the CMTAT `forced_transfer` enforcement event, 412 bytes
    // together, against the network's 16,384 per transaction. With no engine
    // attached, 39 items fit and 40 do not (D-55). The budget is unlimited, so
    // the only limit left to fail is the event size.
    #[cfg(feature = "standard")]
    #[test]
    fn batch_forced_transfer_is_bounded_by_the_network_event_limit() {
        extern crate std;
        fn run(n: u32) -> Result<(), std::string::String> {
            let w = deploy(false);
            let client = CmtatTokenClient::new(&w.env, &w.token);
            let mut from = soroban_sdk::Vec::new(&w.env);
            let mut to = soroban_sdk::Vec::new(&w.env);
            let mut amounts = soroban_sdk::Vec::new(&w.env);
            for _ in 0..n {
                let a = Address::generate(&w.env);
                seed(&w, &a, 100);
                from.push_back(a);
                to.push_back(Address::generate(&w.env));
                amounts.push_back(50i128);
            }
            w.env.cost_estimate().budget().reset_unlimited();
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                client.batch_forced_transfer(&from, &to, &amounts, &w.owner);
            }))
            .map_err(|e| {
                e.downcast_ref::<std::string::String>()
                    .cloned()
                    .or_else(|| e.downcast_ref::<&str>().map(|s| std::string::String::from(*s)))
                    .unwrap_or_default()
            })
        }
        assert!(run(39).is_ok(), "39 items fit the event limit");
        let refused = run(40).expect_err("40 items exceed it");
        assert!(
            refused.contains("contract events size bytes"),
            "refused for the event limit, not another: {refused}"
        );
    }

    #[cfg(feature = "standard")]
    #[test]
    fn batch_forced_transfer_requires_the_forced_transfer_role() {
        let w = deploy(true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let forcer = Address::generate(&w.env);
        let enforcer = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        grant(&w, &forcer, roles::FORCED_TRANSFER);
        grant(&w, &enforcer, roles::ENFORCER);
        seed(&w, &alice, 100);
        let from = soroban_sdk::vec![&w.env, alice.clone()];
        let to = soroban_sdk::vec![&w.env, bob.clone()];
        let amounts = soroban_sdk::vec![&w.env, 10];

        assert_eq!(
            client.try_batch_forced_transfer(&from, &to, &amounts, &enforcer),
            Err(Ok(Error::Unauthorised))
        );
        client.batch_forced_transfer(&from, &to, &amounts, &forcer);
        assert_eq!(client.balance(&bob), 10);
    }

    // -----------------------------------------------------------------------
    // forced_burn — both authorisation paths, per-variant freezing (D-68)
    // -----------------------------------------------------------------------

    #[test]
    fn forced_burn_succeeds_with_no_role_provider_configured() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.set_address_frozen(&alice, &true, &w.owner);

        client.forced_burn(&w.owner, &alice, &40);

        assert_eq!(client.balance(&alice), 60);
    }

    #[test]
    fn forced_burn_succeeds_with_a_role_provider_configured() {
        let w = deploy(true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let enforcer = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        // Both roles: FORCED_TRANSFER to call `forced_burn`, ENFORCER to
        // freeze the target first — separate grants, same divergence D-18
        // does not merge them.
        grant(&w, &enforcer, roles::FORCED_TRANSFER);
        grant(&w, &enforcer, roles::ENFORCER);
        seed(&w, &alice, 100);
        client.set_address_frozen(&alice, &true, &enforcer);

        client.forced_burn(&enforcer, &alice, &40);

        assert_eq!(client.balance(&alice), 60);
    }

    #[test]
    fn forced_burn_by_a_non_enforcer_is_rejected() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let outsider = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.set_address_frozen(&alice, &true, &w.owner);

        assert_eq!(client.try_forced_burn(&outsider, &alice, &40), Err(Ok(Error::Unauthorised)));
        assert_eq!(client.balance(&alice), 100);
    }

    /// Guards the frozen check inside `forced_burn`: without it, this fails.
    /// Light's guard only.
    #[cfg(not(feature = "standard"))]
    #[test]
    fn forced_burn_rejects_an_unfrozen_target() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);

        assert_eq!(
            client.try_forced_burn(&w.owner, &alice, &40),
            Err(Ok(Error::AddressIsNotFrozen))
        );
        assert_eq!(client.balance(&alice), 100);
    }

    #[test]
    fn forced_burn_succeeds_while_paused() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.set_address_frozen(&alice, &true, &w.owner);
        client.pause(&w.owner);

        client.forced_burn(&w.owner, &alice, &40);

        assert_eq!(client.balance(&alice), 60);
    }

    #[cfg(feature = "standard")]
    /// Both forced paths survive **deactivation**, following the reference —
    /// and this test exists to make reversing that a deliberate act.
    ///
    /// ⚠ **This is the reading taken on an open question**, not a settled
    /// requirement, which is why it is a unit test and not a conformance one.
    /// The reference keeps both forced operations alive after deactivation,
    /// citing ERC-8343: *"forced transfer/burn is the enforcer's regulatory
    /// tool and, per ERC-8343, a named privileged operation that remains
    /// available after deactivation."* Spec item 9 says the **issuer** can no
    /// longer create or cancel tokens, and says nothing about an enforcer —
    /// which is the reconciling reading, but it is inference, not text.
    ///
    /// The question is open (`docs/open-questions.md`, divergence D-7). The
    /// two forced paths behave the same way: a reading that forced operations
    /// stop at deactivation would mean a deactivation check here and removing
    /// `Forced` from `validate_transfer`'s skip for that one check, with this
    /// test changing alongside.
    ///
    /// Note the deactivation must be preceded by a pause.
    #[test]
    fn forced_operations_survive_deactivation() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.set_address_frozen(&alice, &true, &w.owner);

        client.pause(&w.owner);
        client.deactivate_contract(&w.owner);
        assert!(client.deactivated());

        // The seizure path stays open on a terminated contract.
        client.forced_transfer(&alice, &bob, &30, &w.owner);
        assert_eq!(client.balance(&bob), 30);

        client.forced_burn(&w.owner, &alice, &40);
        assert_eq!(client.balance(&alice), 30);
    }

    #[cfg(feature = "standard")]
    /// The reference's Standard cancels through `forcedTransfer(from,
    /// address(0))`, which needs no address freeze and releases frozen tokens
    /// before burning: only the shortfall against the active balance, and with
    /// a `TokensUnfrozen` event.
    #[test]
    fn forced_burn_releases_frozen_tokens_as_needed() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.freeze_partial_tokens(&alice, &70, &w.owner);

        client.forced_burn(&w.owner, &alice, &50);

        let events = all_events(&w);
        assert_eq!(events.len(), 3);
        let (t0, _) = events.get(0).unwrap();
        assert_eq!(event_name(&w, &t0), Symbol::new(&w.env, "tokens_unfrozen"));
        // Active balance was 30, so 20 of the 70 are released.
        assert_eq!(client.balance(&alice), 50);
        assert_eq!(client.get_frozen_tokens(&alice), 50);
    }

    #[cfg(feature = "standard")]
    /// A burn within the active balance releases nothing.
    #[test]
    fn forced_burn_within_the_active_balance_releases_nothing() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.freeze_partial_tokens(&alice, &70, &w.owner);

        client.forced_burn(&w.owner, &alice, &30);

        assert_eq!(all_events(&w).len(), 2);
        assert_eq!(client.get_frozen_tokens(&alice), 70);
    }

    /// Standard: the reference's `_unfreezeTokens` refuses a value above the
    /// balance with `ValueExceedsAvailableBalance`, before anything is burned.
    /// Light: the ERC-20 `_burn` under Light's `forcedBurn` refuses it as an
    /// insufficient balance.
    #[test]
    fn forced_burn_above_the_balance_is_rejected() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.set_address_frozen(&alice, &true, &w.owner);

        #[cfg(feature = "standard")]
        let expected = Error::ExceedsAvailableBalance;
        #[cfg(not(feature = "standard"))]
        let expected = Error::InsufficientBalance;
        assert_eq!(client.try_forced_burn(&w.owner, &alice, &101), Err(Ok(expected)));
        assert_eq!(client.balance(&alice), 100);
    }

    #[test]
    fn forced_burn_reduces_total_supply() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.set_address_frozen(&alice, &true, &w.owner);
        let supply_before = client.total_supply();

        client.forced_burn(&w.owner, &alice, &40);

        assert_eq!(client.total_supply(), supply_before - 40);
    }

    #[test]
    fn forced_burn_emits_clawback_and_forced_burn() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.set_address_frozen(&alice, &true, &w.owner);

        client.forced_burn(&w.owner, &alice, &40);

        let events = all_events(&w);
        assert_eq!(events.len(), 2);
        let (t0, _) = events.get(0).unwrap();
        assert_eq!(event_name(&w, &t0), Symbol::new(&w.env, "clawback"));
        let (t1, _) = events.get(1).unwrap();
        assert_eq!(event_name(&w, &t1), Symbol::new(&w.env, "forced_burn"));
    }

    /// Guards `forced_burn`'s use of `events::clawback`: with `events::burn`
    /// in its place, this fails.
    /// SEP-41's Clawback Event section: "No separate burn or transfer event
    /// is emitted alongside the clawback event" — nothing in the type system
    /// stops `forced_burn` from calling both, so this is a named,
    /// carried-forward requirement rather than an incidental check.
    #[test]
    fn forced_burn_never_emits_a_burn_event() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        client.set_address_frozen(&alice, &true, &w.owner);

        client.forced_burn(&w.owner, &alice, &40);

        let events = all_events(&w);
        for i in 0..events.len() {
            let (topics, _) = events.get(i).unwrap();
            assert_ne!(
                event_name(&w, &topics),
                Symbol::new(&w.env, "burn"),
                "forced_burn must never emit a burn event alongside clawback"
            );
        }
    }

    // -----------------------------------------------------------------------
    // recover_balance
    // -----------------------------------------------------------------------

    #[cfg(feature = "standard")]
    fn names(w: &World) -> soroban_sdk::Vec<Symbol> {
        let mut out = soroban_sdk::Vec::new(&w.env);
        for (topics, _) in all_events(w).iter() {
            out.push_back(event_name(w, &topics));
        }
        out
    }

    #[cfg(feature = "standard")]
    #[test]
    fn recover_balance_moves_the_whole_balance_and_emits_recovery_success_last() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let lost = Address::generate(&w.env);
        let new = Address::generate(&w.env);
        seed(&w, &lost, 100);

        assert!(client.recover_balance(&lost, &new, &w.owner));
        let events = names(&w);
        let (topics, _) = all_events(&w).get(2).unwrap();
        assert_eq!(client.balance(&lost), 0);
        assert_eq!(client.balance(&new), 100);
        assert_eq!(client.total_supply(), 100);
        assert_eq!(
            events,
            soroban_sdk::vec![
                &w.env,
                Symbol::new(&w.env, "transfer"),
                Symbol::new(&w.env, "forced_transfer"),
                Symbol::new(&w.env, "recovery_success"),
            ]
        );
        assert_eq!(Address::try_from_val(&w.env, &topics.get(1).unwrap()).unwrap(), lost);
        assert_eq!(Address::try_from_val(&w.env, &topics.get(2).unwrap()).unwrap(), new);
    }

    #[cfg(feature = "standard")]
    #[test]
    fn recover_balance_moves_the_address_freeze_even_with_nothing_to_move() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let lost = Address::generate(&w.env);
        let new = Address::generate(&w.env);
        client.set_address_frozen(&lost, &true, &w.owner);

        assert!(!client.recover_balance(&lost, &new, &w.owner));
        assert_eq!(names(&w), soroban_sdk::vec![&w.env, Symbol::new(&w.env, "address_frozen")]);
        assert!(client.is_frozen(&new));
    }

    #[cfg(feature = "standard")]
    #[test]
    fn recover_balance_moves_a_frozen_address_and_its_tokens() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let lost = Address::generate(&w.env);
        let new = Address::generate(&w.env);
        seed(&w, &lost, 100);
        client.set_address_frozen(&lost, &true, &w.owner);

        assert!(client.recover_balance(&lost, &new, &w.owner));
        assert!(client.is_frozen(&new));
        assert_eq!(client.balance(&new), 100);
    }

    #[cfg(feature = "standard")]
    #[test]
    fn recover_balance_freezes_the_moved_frozen_amount_again() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let lost = Address::generate(&w.env);
        let new = Address::generate(&w.env);
        seed(&w, &lost, 100);
        client.freeze_partial_tokens(&lost, &30, &w.owner);

        assert!(client.recover_balance(&lost, &new, &w.owner));
        let events = names(&w);
        assert_eq!(client.get_frozen_tokens(&lost), 0);
        assert_eq!(client.get_frozen_tokens(&new), 30);
        assert_eq!(client.get_active_balance(&new), 70);
        assert_eq!(
            events,
            soroban_sdk::vec![
                &w.env,
                Symbol::new(&w.env, "tokens_unfrozen"),
                Symbol::new(&w.env, "transfer"),
                Symbol::new(&w.env, "forced_transfer"),
                Symbol::new(&w.env, "tokens_frozen"),
                Symbol::new(&w.env, "recovery_success"),
            ]
        );
    }

    // A frozen figure above the balance (D-2): only what the move released
    // follows the investor; the excess stays where it was.
    #[cfg(feature = "standard")]
    #[test]
    fn recover_balance_moves_only_the_released_part_of_an_oversized_frozen_amount() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let lost = Address::generate(&w.env);
        let new = Address::generate(&w.env);
        seed(&w, &lost, 100);
        client.set_frozen_tokens(&w.owner, &lost, &150);

        assert!(client.recover_balance(&lost, &new, &w.owner));
        assert_eq!(client.get_frozen_tokens(&lost), 50);
        assert_eq!(client.get_frozen_tokens(&new), 100);
    }

    #[cfg(feature = "standard")]
    #[test]
    fn recover_balance_adds_to_a_frozen_amount_the_new_account_already_has() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let lost = Address::generate(&w.env);
        let new = Address::generate(&w.env);
        seed(&w, &lost, 100);
        seed(&w, &new, 10);
        client.freeze_partial_tokens(&lost, &30, &w.owner);
        client.freeze_partial_tokens(&new, &5, &w.owner);

        client.recover_balance(&lost, &new, &w.owner);
        let events = all_events(&w);
        let (_, refrozen) = events
            .iter()
            .find(|(t, _)| event_name(&w, t) == Symbol::new(&w.env, "tokens_frozen"))
            .unwrap();
        assert_eq!(i128::try_from_val(&w.env, &data_field(&w, &refrozen, "amount")).unwrap(), 30);
        assert_eq!(i128::try_from_val(&w.env, &data_field(&w, &refrozen, "total")).unwrap(), 35);
        assert_eq!(client.get_frozen_tokens(&new), 35);
        assert_eq!(client.balance(&new), 110);
    }

    #[cfg(feature = "standard")]
    #[test]
    fn recover_balance_rejects_a_self_recovery_and_a_caller_without_the_role() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let lost = Address::generate(&w.env);
        let new = Address::generate(&w.env);
        let outsider = Address::generate(&w.env);
        seed(&w, &lost, 100);

        assert_eq!(
            client.try_recover_balance(&lost, &lost, &w.owner),
            Err(Ok(Error::SelfTransferNotAllowed))
        );
        assert_eq!(
            client.try_recover_balance(&lost, &new, &outsider),
            Err(Ok(Error::Unauthorised))
        );
        assert_eq!(client.balance(&lost), 100);
    }

    #[cfg(feature = "standard")]
    #[test]
    fn recover_balance_succeeds_with_a_role_provider_configured() {
        let w = deploy(true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let operator = Address::generate(&w.env);
        let lost = Address::generate(&w.env);
        let new = Address::generate(&w.env);
        seed(&w, &lost, 100);
        grant(&w, &operator, roles::FORCED_TRANSFER);

        assert!(client.recover_balance(&lost, &new, &operator));
        assert_eq!(client.balance(&new), 100);
    }

    #[cfg(feature = "standard")]
    #[test]
    fn recover_balance_succeeds_while_paused() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let lost = Address::generate(&w.env);
        let new = Address::generate(&w.env);
        seed(&w, &lost, 100);
        client.pause(&w.owner);

        assert!(client.recover_balance(&lost, &new, &w.owner));
        assert_eq!(client.balance(&new), 100);
    }

    #[cfg(feature = "standard")]
    fn data_field(w: &World, data: &Val, key: &str) -> Val {
        let map = soroban_sdk::Map::<Symbol, Val>::try_from_val(&w.env, data).unwrap();
        map.get(Symbol::new(&w.env, key)).unwrap()
    }

    // The freeze and a frozen amount both move: every event, in order, and the
    // data a T-REX indexer reads from the freeze events.
    #[cfg(feature = "standard")]
    #[test]
    fn recover_balance_emits_every_event_in_order_with_its_data() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let lost = Address::generate(&w.env);
        let new = Address::generate(&w.env);
        seed(&w, &lost, 100);
        client.freeze_partial_tokens(&lost, &30, &w.owner);
        client.set_address_frozen(&lost, &true, &w.owner);

        client.recover_balance(&lost, &new, &w.owner);
        let events = all_events(&w);
        let mut names = soroban_sdk::Vec::<Symbol>::new(&w.env);
        for (topics, _) in events.iter() {
            names.push_back(event_name(&w, &topics));
        }
        assert_eq!(
            names,
            soroban_sdk::vec![
                &w.env,
                Symbol::new(&w.env, "address_frozen"),
                Symbol::new(&w.env, "tokens_unfrozen"),
                Symbol::new(&w.env, "transfer"),
                Symbol::new(&w.env, "forced_transfer"),
                Symbol::new(&w.env, "tokens_frozen"),
                Symbol::new(&w.env, "recovery_success"),
            ]
        );
        let (frozen_topics, frozen_data) = events.get(0).unwrap();
        assert_eq!(Address::try_from_val(&w.env, &frozen_topics.get(1).unwrap()).unwrap(), new);
        assert_eq!(
            Address::try_from_val(&w.env, &data_field(&w, &frozen_data, "enforcer")).unwrap(),
            w.owner
        );
        let (_, refrozen) = events.get(4).unwrap();
        assert_eq!(i128::try_from_val(&w.env, &data_field(&w, &refrozen, "amount")).unwrap(), 30);
        assert_eq!(i128::try_from_val(&w.env, &data_field(&w, &refrozen, "total")).unwrap(), 30);
    }

    // As OpenZeppelin's: the freeze is applied and reported even when the
    // replacement is already frozen.
    #[cfg(feature = "standard")]
    #[test]
    fn recover_balance_reports_the_freeze_on_an_already_frozen_replacement() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let lost = Address::generate(&w.env);
        let new = Address::generate(&w.env);
        client.set_address_frozen(&lost, &true, &w.owner);
        client.set_address_frozen(&new, &true, &w.owner);

        assert!(!client.recover_balance(&lost, &new, &w.owner));
        assert_eq!(names(&w), soroban_sdk::vec![&w.env, Symbol::new(&w.env, "address_frozen")]);
        assert!(client.is_frozen(&new));
    }

    // Freezing the replacement is ENFORCER's power: the forced-transfer role
    // alone may recover an unfrozen account and must not freeze anyone.
    #[cfg(feature = "standard")]
    #[test]
    fn recover_balance_moves_a_freeze_only_for_a_caller_who_is_also_enforcer() {
        let w = deploy(true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let operator = Address::generate(&w.env);
        let enforcer = Address::generate(&w.env);
        let frozen = Address::generate(&w.env);
        let victim = Address::generate(&w.env);
        grant(&w, &operator, roles::FORCED_TRANSFER);
        grant(&w, &enforcer, roles::ENFORCER);
        client.set_address_frozen(&frozen, &true, &enforcer);

        assert_eq!(
            client.try_recover_balance(&frozen, &victim, &operator),
            Err(Ok(Error::Unauthorised))
        );
        assert!(!client.is_frozen(&victim));

        grant(&w, &operator, roles::ENFORCER);
        assert!(!client.recover_balance(&frozen, &victim, &operator));
        assert!(client.is_frozen(&victim));
    }

    // The forced move spends an allowance from the old account to the new one,
    // capped, as `forced_transfer` does.
    #[cfg(feature = "standard")]
    #[test]
    fn recover_balance_spends_an_allowance_from_old_to_new_as_forced_transfer_does() {
        let w = deploy(false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let lost = Address::generate(&w.env);
        let new = Address::generate(&w.env);
        seed(&w, &lost, 100);
        let expiry = w.env.ledger().sequence() + 1_000;
        client.approve(&lost, &new, &40, &expiry);

        client.recover_balance(&lost, &new, &w.owner);
        assert_eq!(client.allowance(&lost, &new), 0);
        assert_eq!(client.balance(&new), 100);
    }
}
