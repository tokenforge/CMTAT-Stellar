//! Ported from CMTA/CMTAT `test/common/ValidationModule/ValidationModuleCommon.js`
//! at v3.3.0-rc3 (`658672f1`). MPL-2.0.
//! https://github.com/CMTA/CMTAT
//!
//! Reference structure: five `context` blocks — `RuleEngineTransferTest`,
//! `RuleEngineTransferFromTest`, `RuleEngineMintTest`,
//! `ValidationModuleMintBurnFrozenTest`, `ValidationModuleSendReceiveCheckTest`
//! — reproduced here as five `mod`s of the same name, snake-cased. Two of the
//! reference's own tests share the exact name
//! `testCanDetectTransferRestrictionValidTransfer`, one in the transfer
//! `context` and one in the mint `context`; the `mod` split is what lets both
//! keep that name rather than inventing one.
//!
//! Address mapping, matching `erc20_base_module_common.rs`'s own fixture:
//! `address1` -> `alice` (31), `address2` -> `bob` (32), `address3` ->
//! `outsider` (33), `admin` -> `owner`.
//!
//! # This suite runs through `preflight.rs`
//!
//! Every test below that is not fully platform-dropped depends on one of
//! `can_transfer`/`can_transfer_from`/`can_send`/`can_receive` — see
//! `preflight.rs`'s module doc comment.
//!
//! # Where this port deliberately differs, or cannot port at all
//!
//! - **`detectTransferRestriction` / `messageForTransferRestriction`** — the
//!   ERC-1404 code space — do not exist on this token (D-25). Where a
//!   reference test asserts *both* halves, only the `canTransfer`/
//!   `canTransferFrom` half is ported; the dropped half is noted on the test.
//!   Where a test asserts *only* the code-space half, the whole test is
//!   `#[ignore = "platform + D-25: ..."]`, matching
//!   `validation_module_set_rule_engine_common.rs`'s own precedent.
//! - **`ZERO_ADDRESS` as the mint/burn pre-flight sentinel.** The reference
//!   asks "may this be minted/burned?" by calling `canTransfer(ZERO_ADDRESS,
//!   to, amount)` / `canTransfer(from, ZERO_ADDRESS, amount)`. Soroban's
//!   `Address` has no zero value to construct, and `preflight.rs` deliberately
//!   does not add `can_create`/`can_destroy` token-side views to stand in for
//!   it (see that file's module doc comment for why). The two
//!   `ValidationModuleMintBurnFrozenTest` tests are *entirely* this
//!   assertion and are dropped whole; the `RuleEngineMintTest` tests that
//!   *mix* a `ZERO_ADDRESS` preflight with a real `mint`/`batch_mint` call keep
//!   the real-operation half and drop only the preflight half, each noted
//!   inline — the same "port what's real, document what's not" rule the
//!   D-25 split follows, just for a different unavailable primitive.
//! - **`testCanReturnTheRightAddressIfSet`** is conditioned in the reference
//!   on `this.definedAtDeployment`, which is `false` for the Standard
//!   deployment variant this file (like every other file in this directory)
//!   ports against — so the reference itself calls `this.skip()` on this test
//!   for the suite being ported. Recorded as a platform skip rather than
//!   silently omitted, because a stub that says nothing would look like an
//!   oversight rather than an already-skipped reference test.
//!
//! # `can_transfer_from` does not consult the allowance
//!
//! `can_transfer_from` does not AND the rule-engine gate with
//! `allowance::allowance(from, spender) >= amount`, even though a view
//! answering `true` for a transfer that would then fail can look misleading.
//! The reference's `canTransferFrom`
//! (`ValidationModuleRuleEngine._canTransferFrom`) never consults the ERC-20
//! allowance at all — only `ValidationModuleCore`'s guards and the rule
//! engine — and `RuleEngineTransferFromTest`'s fixture grants no allowance
//! anywhere, so `testCanTransferFrom` and `testCanTransferFromWithoutRuleEngine`
//! expect `true` for a spender holding none.
//!
//! **The reference is right**, and the tests port as written: this
//! surface answers "is this transfer *permitted*", a compliance question, and
//! folding in "has the spender been approved for enough", a sufficiency
//! question already answerable from `allowance()`, leaves a caller unable to
//! tell the two apart. `preflight.rs` carries the full reasoning. Both tests
//! port unmodified and pass, and **no divergence is recorded**.
//!
//! Elsewhere in the `RuleEngineTransferFromTest` context, the one test with a
//! real `transfer_from` call
//! (`test_cannot_transfer_from_if_not_allowed_by_rule_engine`) needs no
//! allowance, because `sep41::transfer_from` calls `validate_transfer` —
//! which reaches the rule-engine gate — *before* `spend_allowance` runs,
//! exactly as the reference's `_checkTransferred` runs before
//! `ERC20BaseModule.transferFrom` in `0_CMTATBaseCommon.sol`. So a
//! rule-engine rejection is observable on both platforms without ever
//! granting an allowance.
//!
//! # Enforcement point: gate, not notify (D-24)
//!
//! The reference's `RuleEngine_InvalidTransfer` comes out of `transferred()`,
//! which re-runs `canTransferFrom` and reverts if it now disagrees (see
//! `RuleEngineMock.sol`'s `transferred`). Ours rejects at the **gate**
//! (`can_transfer`/`can_create`), before the operation runs at all, surfacing
//! as `Error::TransferRejectedByRuleEngine`. Both fail closed before any
//! balance moves, so every ported revert assertion below only checks *that*
//! it rejects, not *which* internal call rejected it — the observable
//! contract-level behaviour matches; the mechanism is the recorded D-24
//! divergence.

#![allow(unused_imports)]

use soroban_sdk::{
    contract, contractimpl, contracttype, testutils::Ledger as _, vec, Address, Env, MuxedAddress,
};

use cmtat_token::Error;
use cmtat_types::{AccountSnapshot, RuleEngine, TransferKind};

use crate::common::TestEnv;
use crate::{assert_err, assert_void_err};

// ---------------------------------------------------------------------------
// Shared fixture and mock engine
// ---------------------------------------------------------------------------

/// `mint_token_amounts_fixture` under another name — matches
/// `erc20_base_module_common.rs`'s own helper exactly (31/32/33 to
/// alice/bob/outsider), which is this suite's own reference fixture too
/// (`test/standard/modules/ValidationModule/ValidationModule.test.js`'s
/// `beforeEach`).
fn mint_fixture(env: &TestEnv) {
    let to_alice: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to_alice, &31, &env.owner);
    let to_bob: MuxedAddress = env.bob.clone().into();
    env.token.mint(&to_bob, &32, &env.owner);
    let to_outsider: MuxedAddress = env.outsider.clone().into();
    env.token.mint(&to_outsider, &33, &env.owner);
}

/// Taken verbatim from the reference's `test/utils.js` at the pinned commit,
/// and matching `RuleMock.sol` / `RuleMockMint.sol`: a plain transfer or burn
/// (`from != address(0)`) is rejected once `amount >= 20`; a mint
/// (`from == address(0)`) is rejected once `amount >= 25`.
const RULE_MOCK_AMOUNT_MAX: i128 = 20;
const RULE_MOCK_MINT_AMOUNT_MAX: i128 = 25;

/// Stand-in for the reference's `RuleEngineMock` — specifically its
/// `RuleMock` + `RuleMockMint` pair (the two constants above).
/// `RuleSpenderAuthorized` is `SpenderAuthorizedEngine` below;
/// `RuleTokenHolderTracker` is not ported, as no test in this file uses it.
///
/// Implements `cmtat_types::RuleEngine` directly, the same shape
/// `common/mod.rs`'s `RecordingEngine` uses, rather than going through
/// `contracts/rule-engine`'s registry: this suite is about the token's own
/// gate/notify wiring, not the registry's composition mechanics, which
/// `contracts/rule-engine/src/test.rs` already covers.
#[contract]
struct AmountCapEngine;

#[contractimpl]
impl RuleEngine for AmountCapEngine {
    fn can_transfer(
        _e: Env,
        _token: Address,
        _from: AccountSnapshot,
        _to: AccountSnapshot,
        amount: i128,
        _kind: TransferKind,
    ) -> bool {
        amount < RULE_MOCK_AMOUNT_MAX
    }
    fn can_create(
        _e: Env,
        _token: Address,
        _to: AccountSnapshot,
        amount: i128,
        _kind: TransferKind,
    ) -> bool {
        amount < RULE_MOCK_MINT_AMOUNT_MAX
    }
    fn can_destroy(
        _e: Env,
        _token: Address,
        _from: AccountSnapshot,
        amount: i128,
        _kind: TransferKind,
    ) -> bool {
        amount < RULE_MOCK_AMOUNT_MAX
    }
    fn transferred(
        _e: Env,
        token: Address,
        _from: AccountSnapshot,
        _to: AccountSnapshot,
        _amount: i128,
        _kind: TransferKind,
    ) {
        token.require_auth();
    }
    fn created(_e: Env, token: Address, _to: AccountSnapshot, _amount: i128, _kind: TransferKind) {
        token.require_auth();
    }
    fn destroyed(
        _e: Env,
        token: Address,
        _from: AccountSnapshot,
        _amount: i128,
        _kind: TransferKind,
    ) {
        token.require_auth();
    }
}

/// Deploy an [`AmountCapEngine`] and attach it, mirroring `common/mod.rs`'s
/// `attach_recording_engine` (including its role-provider handling, unused by
/// every test below since they all build with `TestEnv::default()`, kept for
/// parity so a future test that adds `.with_role_provider()` does not have to
/// rediscover this).
fn attach_amount_cap_engine(env: &TestEnv) -> Address {
    let addr = env.env.register(AmountCapEngine, ());
    if env.provider.is_some() {
        env.grant_role(&env.owner, cmtat_types::roles::RULE_ENGINE_MANAGER);
    }
    env.token.set_rule_engine(&env.owner, &Some(addr.clone()));
    addr
}

/// The `RuleSpenderAuthorized` half of the reference's `RuleEngineMock`:
/// a **delegated** transfer is permitted only when the spender is the
/// authorised one. Everything else passes.
///
/// The spender is read out of [`TransferKind::Delegated`] rather than taken as
/// a parameter, which is the same reason `validate_transfer` does it that way:
/// there is exactly one address the freeze check and the rule can be told
/// about, so they cannot be told about different ones.
#[contracttype]
enum SpenderKey {
    Authorized,
}

#[contract]
struct SpenderAuthorizedEngine;

#[contractimpl]
impl RuleEngine for SpenderAuthorizedEngine {
    fn can_transfer(
        e: Env,
        _token: Address,
        _from: AccountSnapshot,
        _to: AccountSnapshot,
        _amount: i128,
        kind: TransferKind,
    ) -> bool {
        match kind {
            TransferKind::Delegated(spender) => {
                let allowed: Address = e.storage().instance().get(&SpenderKey::Authorized).unwrap();
                spender == allowed
            }
            _ => true,
        }
    }
    fn can_create(
        _e: Env,
        _token: Address,
        _to: AccountSnapshot,
        _amount: i128,
        _kind: TransferKind,
    ) -> bool {
        true
    }
    fn can_destroy(
        _e: Env,
        _token: Address,
        _from: AccountSnapshot,
        _amount: i128,
        _kind: TransferKind,
    ) -> bool {
        true
    }
    fn transferred(
        _e: Env,
        token: Address,
        _from: AccountSnapshot,
        _to: AccountSnapshot,
        _amount: i128,
        _kind: TransferKind,
    ) {
        token.require_auth();
    }
    fn created(_e: Env, token: Address, _to: AccountSnapshot, _amount: i128, _kind: TransferKind) {
        token.require_auth();
    }
    fn destroyed(
        _e: Env,
        token: Address,
        _from: AccountSnapshot,
        _amount: i128,
        _kind: TransferKind,
    ) {
        token.require_auth();
    }
}

fn attach_spender_authorized_engine(env: &TestEnv, spender: &Address) -> Address {
    let addr = env.env.register(SpenderAuthorizedEngine, ());
    env.env.as_contract(&addr, || {
        env.env.storage().instance().set(&SpenderKey::Authorized, spender);
    });
    if env.provider.is_some() {
        env.grant_role(&env.owner, cmtat_types::roles::RULE_ENGINE_MANAGER);
    }
    env.token.set_rule_engine(&env.owner, &Some(addr.clone()));
    addr
}

// ===========================================================================
// context('RuleEngineTransferTest')
// ===========================================================================

mod rule_engine_transfer_test {
    use super::*;

    #[test]
    #[ignore = "platform: the reference conditions this test on \
                `this.definedAtDeployment`, which is false for the Standard deployment variant \
                this file ports — the reference itself `this.skip()`s this test here too. This \
                token has no deploy-time rule-engine wiring at all; `set_rule_engine` is \
                post-deploy only (validation_module_set_rule_engine_common.rs)"]
    fn test_can_return_the_right_address_if_set() {
        todo!()
    }

    #[test]
    fn test_can_transfer_without_rule_engine() {
        let env = TestEnv::default();
        mint_fixture(&env);
        attach_amount_cap_engine(&env);
        env.token.set_rule_engine(&env.owner, &None);

        assert!(env.token.can_transfer(&env.alice, &env.bob, &10));
    }

    /// `detectTransferRestriction` half dropped under D-25; the `canTransfer`
    /// half is real.
    #[test]
    fn test_can_detect_transfer_restriction_valid_transfer() {
        let env = TestEnv::default();
        mint_fixture(&env);
        attach_amount_cap_engine(&env);

        assert!(env.token.can_transfer(&env.alice, &env.bob, &11));
    }

    #[test]
    #[ignore = "platform + D-25: no messageForTransferRestriction on this token — a rule's \
                rejection is a bool, not an ERC-1404 restriction code \
                (docs/reference-divergence.md D-25); this test's only assertion is against it"]
    fn test_can_return_message_valid_transfer() {
        todo!()
    }

    /// `detectTransferRestriction` half dropped under D-25; the `canTransfer`
    /// half is real: `RULE_MOCK_AMOUNT_MAX + 1 = 21` exceeds the transfer cap.
    #[test]
    fn test_can_detect_transfer_restriction_with_amount_too_high() {
        let env = TestEnv::default();
        mint_fixture(&env);
        attach_amount_cap_engine(&env);

        assert!(!env.token.can_transfer(&env.alice, &env.bob, &(RULE_MOCK_AMOUNT_MAX + 1)));
    }

    #[test]
    #[ignore = "platform + D-25: no messageForTransferRestriction on this token — a rule's \
                rejection is a bool, not an ERC-1404 restriction code \
                (docs/reference-divergence.md D-25); this test's only assertion is against it"]
    fn test_can_return_message_with_amount_too_high() {
        todo!()
    }

    #[test]
    #[ignore = "platform + D-25: no messageForTransferRestriction on this token — a rule's \
                rejection is a bool, not an ERC-1404 restriction code \
                (docs/reference-divergence.md D-25); this test's only assertion is against it"]
    fn test_can_return_message_with_unknown_restriction_code() {
        todo!()
    }

    #[test]
    fn test_can_transfer_allowed_by_rule() {
        let env = TestEnv::default();
        mint_fixture(&env);
        attach_amount_cap_engine(&env);
        const AMOUNT: i128 = 11;

        assert!(env.token.can_transfer(&env.alice, &env.bob, &AMOUNT));

        let to: MuxedAddress = env.bob.clone().into();
        env.token.transfer(&env.alice, &to, &AMOUNT);

        assert_eq!(env.token.balance(&env.alice), 31 - AMOUNT);
        assert_eq!(env.token.balance(&env.bob), 32 + AMOUNT);
        assert_eq!(env.token.balance(&env.outsider), 33);
    }

    #[test]
    fn test_cannot_transfer_if_not_allowed_by_rule() {
        let env = TestEnv::default();
        mint_fixture(&env);
        attach_amount_cap_engine(&env);
        let amount = RULE_MOCK_AMOUNT_MAX + 1;

        assert!(!env.token.can_transfer(&env.alice, &env.bob, &amount));
        // `outsider` plays `address3`, an arbitrary non-approved spender —
        // the amount cap alone is enough to reject this regardless of any
        // allowance question.
        assert!(!env.token.can_transfer_from(&env.outsider, &env.alice, &env.bob, &amount));

        let to: MuxedAddress = env.bob.clone().into();
        assert_void_err!(
            env.token.try_transfer(&env.alice, &to, &amount),
            Error::TransferRejectedByRuleEngine
        );
    }

    /// The reference seeds the admin with `[1, MAX+1, 2]` so the rejected item
    /// fails on the **amount cap** and not on a shortfall — and the first item
    /// is the admin paying itself, so the rejection provably comes from the
    /// second. The engine is attached after the seeding, since `mint_fixture`'s
    /// amounts would themselves trip the mint cap.
    #[test]
    fn test_cannot_batch_transfer_if_not_allowed_by_rule() {
        let env = TestEnv::default();
        let to_admin =
            soroban_sdk::vec![&env.env, env.owner.clone(), env.owner.clone(), env.owner.clone()];
        let amounts = soroban_sdk::vec![&env.env, 1i128, RULE_MOCK_AMOUNT_MAX + 1, 2];
        env.token.batch_mint(&to_admin, &amounts, &env.owner);
        attach_amount_cap_engine(&env);

        let tos =
            soroban_sdk::vec![&env.env, env.owner.clone(), env.alice.clone(), env.bob.clone()];
        assert_err!(
            env.token.try_batch_transfer(&env.owner, &tos, &amounts),
            Error::TransferRejectedByRuleEngine
        );
    }
}

// ===========================================================================
// context('RuleEngineTransferFromTest')
// ===========================================================================

mod rule_engine_transfer_from_test {
    use super::*;

    /// Reference `testCanTransferFrom`: the reference's `RuleEngineMock`
    /// composes `RuleSpenderAuthorized`, which permits a delegated transfer
    /// only when the **spender** is on its list. `admin` is authorised and
    /// answers `true`; `address2` is not and answers `false`.
    ///
    /// Note what this test is really about, and what it is not: **no allowance
    /// is granted anywhere in it**, and the reference still expects `true`.
    /// `canTransferFrom` asks whether a delegated transfer is *permitted*, not
    /// whether the spender has been approved for enough — see the comment on
    /// [`cmtat_token::CmtatToken::can_transfer_from`]. Folding the allowance in
    /// would make this test unportable.
    #[test]
    fn test_can_transfer_from() {
        let env = TestEnv::default();
        mint_fixture(&env);
        attach_spender_authorized_engine(&env, &env.owner);

        // `owner` stands in for the reference's `admin`, the authorised spender.
        assert!(env.token.can_transfer_from(&env.owner, &env.alice, &env.bob, &10));

        // `bob` is not on the rule's list.
        assert!(!env.token.can_transfer_from(&env.bob, &env.alice, &env.owner, &10));
    }

    /// Reference `testCanTransferFromWithoutRuleEngine`: with no engine
    /// attached, both directions answer `true`. Again with no allowance
    /// granted — this is the case that pins that `can_transfer_from` does not
    /// consult one.
    #[test]
    fn test_can_transfer_from_without_rule_engine() {
        let env = TestEnv::default();
        mint_fixture(&env);
        assert_eq!(env.token.rule_engine(), None);

        assert!(env.token.can_transfer_from(&env.alice, &env.owner, &env.bob, &10));
        assert!(env.token.can_transfer_from(&env.alice, &env.bob, &env.owner, &10));
    }

    /// Needs no approve step, matching the reference's own fixture-free test:
    /// both `false` answers hold on the amount cap alone, and the real
    /// `transfer_from` reverts from the rule-engine gate *before*
    /// `spend_allowance` runs — see the module doc comment.
    #[test]
    fn test_cannot_transfer_from_if_not_allowed_by_rule_engine() {
        let env = TestEnv::default();
        mint_fixture(&env);
        attach_amount_cap_engine(&env);
        let amount = RULE_MOCK_AMOUNT_MAX + 1;

        assert!(!env.token.can_transfer(&env.alice, &env.bob, &amount));
        assert!(!env.token.can_transfer_from(&env.alice, &env.bob, &env.owner, &amount));

        assert_void_err!(
            env.token.try_transfer_from(&env.alice, &env.bob, &env.owner, &amount),
            Error::TransferRejectedByRuleEngine
        );
    }

    /// The reference's `canTransferFrom(admin, alice, bob, AMOUNT)` preflight
    /// is covered by `test_can_transfer_from` above. This test covers the real
    /// operation: approve, then transfer_from, both under the amount cap.
    #[test]
    fn test_can_approve_allowed_by_rule_engine() {
        let env = TestEnv::default();
        mint_fixture(&env);
        attach_amount_cap_engine(&env);
        const AMOUNT: i128 = 11;

        let expiry = env.env.ledger().sequence() + 100;
        env.token.approve(&env.alice, &env.owner, &AMOUNT, &expiry);
        assert_eq!(env.token.allowance(&env.alice, &env.owner), AMOUNT);

        env.token.transfer_from(&env.owner, &env.alice, &env.bob, &AMOUNT);

        assert_eq!(env.token.balance(&env.alice), 31 - AMOUNT);
        assert_eq!(env.token.balance(&env.bob), 32 + AMOUNT);
    }
}

// ===========================================================================
// context('RuleEngineMintTest')
// ===========================================================================

mod rule_engine_mint_test {
    use super::*;

    #[test]
    #[ignore = "platform: canTransfer(ZERO_ADDRESS, to, amount) is the reference's mint \
                pre-flight sentinel — Soroban's Address has no zero value to construct, and \
                preflight.rs deliberately adds no can_create token-side view to stand in for it \
                (see that file's module doc comment)"]
    fn test_can_mint_without_rule_engine() {
        todo!()
    }

    /// Same body as
    /// `rule_engine_transfer_test::test_can_detect_transfer_restriction_valid_transfer` — despite
    /// the `context` name, the reference's own assertions here use
    /// `address1`/`address2`, never `ZERO_ADDRESS`, so nothing about this test
    /// is actually mint-specific. Ported under its own name (`mod`) rather
    /// than merged with the transfer-context version, per the reference's own
    /// duplicate name.
    #[test]
    fn test_can_detect_transfer_restriction_valid_transfer() {
        let env = TestEnv::default();
        mint_fixture(&env);
        attach_amount_cap_engine(&env);

        assert!(env.token.can_transfer(&env.alice, &env.bob, &11));
    }

    /// As above: the `canTransfer` half here is called with
    /// `address1`/`address2`, never `ZERO_ADDRESS` — only the dropped
    /// `detectTransferRestriction` half uses it. `RULE_MOCK_MINT_AMOUNT_MAX +
    /// 1 = 26` also exceeds the *transfer* cap (20), so the expected `false`
    /// holds under [`AmountCapEngine`] regardless of which cap the
    /// reference's mock would actually have applied to a real mint.
    #[test]
    fn test_can_detect_transfer_restriction_wit_mint_amount_too_high() {
        let env = TestEnv::default();
        mint_fixture(&env);
        attach_amount_cap_engine(&env);

        assert!(!env.token.can_transfer(&env.alice, &env.bob, &(RULE_MOCK_MINT_AMOUNT_MAX + 1)));
    }

    #[test]
    #[ignore = "platform + D-25: no messageForTransferRestriction on this token — a rule's \
                rejection is a bool, not an ERC-1404 restriction code \
                (docs/reference-divergence.md D-25); this test's only assertion is against it"]
    fn test_can_return_message_with_mint_amount_too_high() {
        todo!()
    }

    /// The reference's `canTransfer(ZERO_ADDRESS, address2, AMOUNT)` and
    /// `ruleEngineMock.canTransfer(ZERO_ADDRESS, ...)` preflight assertions
    /// are dropped — no zero address to construct, no `can_create` token view
    /// (see `test_can_mint_without_rule_engine` above). What survives: `mint`
    /// succeeds for real when the amount is under the mint cap.
    #[test]
    fn test_can_mint_allowed_by_rule() {
        let env = TestEnv::default();
        mint_fixture(&env);
        attach_amount_cap_engine(&env);
        const AMOUNT: i128 = 11;

        let to: MuxedAddress = env.bob.clone().into();
        env.token.mint(&to, &AMOUNT, &env.owner);

        assert_eq!(env.token.balance(&env.bob), 32 + AMOUNT);
        assert_eq!(env.token.balance(&env.outsider), 33);
    }

    /// Same drop as `test_can_mint_allowed_by_rule` above for the
    /// zero-address preflight halves and the dropped detect half; the real
    /// `mint` reverting via the rule engine's gate is ported.
    #[test]
    fn test_cannot_mint_if_not_allowed_by_rule() {
        let env = TestEnv::default();
        mint_fixture(&env);
        attach_amount_cap_engine(&env);
        let amount = RULE_MOCK_MINT_AMOUNT_MAX + 1;

        let to: MuxedAddress = env.bob.clone().into();
        assert_err!(
            env.token.try_mint(&to, &amount, &env.owner),
            Error::TransferRejectedByRuleEngine
        );
    }

    #[test]
    fn test_cannot_batch_mint_if_not_allowed_by_rule() {
        let env = TestEnv::default();
        mint_fixture(&env);
        attach_amount_cap_engine(&env);

        let holders =
            soroban_sdk::vec![&env.env, env.owner.clone(), env.alice.clone(), env.bob.clone()];
        let amounts = soroban_sdk::vec![&env.env, 10i128, 15, RULE_MOCK_MINT_AMOUNT_MAX + 1];

        assert_err!(
            env.token.try_batch_mint(&holders, &amounts, &env.owner),
            Error::TransferRejectedByRuleEngine
        );
        // Soroban invocations are atomic: the whole batch rolls back, none of
        // the earlier-in-batch mints stick.
        assert_eq!(env.token.balance(&env.owner), 0);
        assert_eq!(env.token.balance(&env.alice), 31);
        assert_eq!(env.token.balance(&env.bob), 32);
    }
}

// ===========================================================================
// context('ValidationModuleMintBurnFrozenTest')
// ===========================================================================
//
// Both tests are *entirely* the `canTransfer(..., ZERO_ADDRESS, ...)` /
// `canTransfer(ZERO_ADDRESS, ..., ...)` mint/burn pre-flight — there is no
// real operation anywhere in either test to port instead. See the module doc
// comment.

mod validation_module_mint_burn_frozen_test {
    use super::*;

    #[test]
    #[ignore = "platform: canTransfer(ZERO_ADDRESS, to, amount) — no zero Address to construct on \
                Soroban and no can_create token view (preflight.rs's module doc comment)"]
    fn test_can_transfer_returns_false_for_mint_to_frozen_address() {
        todo!()
    }

    #[test]
    #[ignore = "platform: canTransfer(from, ZERO_ADDRESS, amount) — no zero Address to construct \
                on Soroban and no can_destroy token view (preflight.rs's module doc comment)"]
    fn test_can_transfer_returns_false_for_burn_from_frozen_address() {
        todo!()
    }
}

// ===========================================================================
// context('ValidationModuleSendReceiveCheckTest')
// ===========================================================================
//
// Fully portable: `can_send`/`can_receive` are freeze-only questions with no
// rule engine, ERC-1404 code space, or zero address involved.

mod validation_module_send_receive_check_test {
    use super::*;

    #[test]
    fn test_can_send_returns_true_for_unfrozen_address() {
        let env = TestEnv::default();
        mint_fixture(&env);

        assert!(env.token.can_send(&env.alice));
    }

    #[test]
    fn test_can_send_returns_false_for_frozen_address() {
        let env = TestEnv::default();
        mint_fixture(&env);
        env.token.set_address_frozen(&env.alice, &true, &env.owner);

        assert!(!env.token.can_send(&env.alice));
    }

    #[test]
    fn test_can_receive_returns_true_for_unfrozen_address() {
        let env = TestEnv::default();
        mint_fixture(&env);

        assert!(env.token.can_receive(&env.bob));
    }

    #[test]
    fn test_can_receive_returns_false_for_frozen_address() {
        let env = TestEnv::default();
        mint_fixture(&env);
        env.token.set_address_frozen(&env.bob, &true, &env.owner);

        assert!(!env.token.can_receive(&env.bob));
    }
}
