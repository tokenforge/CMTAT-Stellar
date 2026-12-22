//! Ported from CMTA/CMTAT
//! `test/common/ValidationModule/ValidationModuleSetRuleEngineCommon.js`
//! at v3.3.0-rc3 (`658672f1`). MPL-2.0.
//! https://github.com/CMTA/CMTAT
//!
//! Reference structure: one `context` block, `RuleEngineSetTest`.
//!
//! # Where this port deliberately differs, or cannot port at all
//!
//! - **`testCanReturnTheRightInterface`, `testCanReturnMessageWithNoRuleEngineAndUnknownRestrictionCode`,
//!   `testCanDetectTransferRestrictionValidTransferWithoutRuleEngine`** exercise
//!   ERC-165 interface introspection and the token's own built-in
//!   `detectTransferRestriction`/`messageForTransferRestriction` (ERC-1404).
//!   Neither exists here: Soroban has no interface-introspection equivalent to
//!   port `supportsInterface` against, and a rule's rejection is a `bool`, not
//!   an ERC-1404 restriction code — settled as `docs/reference-divergence.md`
//!   D-25. All three are `#[ignore = "platform: ..."]`.
//! - **`testCanNotBeSetByAdminWithTheSameValue` is ported for real.** The
//!   reference's `setRuleEngine` reverts with
//!   `CMTAT_ValidationModule_SameValue` when set to its current value; without
//!   the same check ours would silently re-emit `rule_engine_set` with no state
//!   change. `rule_engine.rs` returns `Error::RuleEngineUnchanged` and this
//!   test is real and passing.
//! - **`testCanBeSetByAdmin`**'s reference asserts against `ZERO_ADDRESS` for
//!   "no engine attached"; ported against `None` (Soroban's `Address` has no
//!   zero value).
//! - **Role gating differs.** The reference gates `setRuleEngine` on
//!   `DEFAULT_ADMIN_ROLE`; ours gates on `RULE_ENGINE_MANAGER`
//!   (`crates/cmtat-types/src/lib.rs`'s own doc comment on the role — swapping
//!   the engine swaps the whole compliance policy, so it is separated from
//!   plain admin). That is the token's own role list (`cmtat_types::roles`),
//!   not a new divergence — `test_cannot_be_set_by_non_admin`
//!   below still asserts `Error::Unauthorised` for an outsider, which is the
//!   observable property the reference's own test checks.

#![allow(unused_imports)]

use soroban_sdk::{testutils::Address as _, Address, Map, Symbol, TryFromVal, Val};

use cmtat_token::Error;
use rule_engine::RuleEngineContract;

use crate::assert_err;
use crate::common::{last_event, topic_symbol, TestEnv};

#[test]
#[ignore = "platform: no ERC-165 interface introspection on Soroban; the reference asserts \
            supportsInterface(IRuleEngine/IERC1404/IERC1404Extend/IERC165/IERC721) against its \
            RuleEngineMock, which has no counterpart here"]
fn test_can_return_the_right_interface() {
    todo!()
}

#[test]
fn test_can_be_set_by_admin() {
    let env = TestEnv::default();
    assert_eq!(env.token.rule_engine(), None);

    let engine_address = env.env.register(RuleEngineContract, (env.owner.clone(), None::<Address>));

    env.token.set_rule_engine(&env.owner, &Some(engine_address.clone()));

    let (topics, data) = last_event(&env.env);
    assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "rule_engine_set"));
    let map = Map::<Symbol, Val>::try_from_val(&env.env, &data).unwrap();
    assert_eq!(
        Option::<Address>::try_from_val(
            &env.env,
            &map.get(Symbol::new(&env.env, "engine")).unwrap()
        )
        .unwrap(),
        Some(engine_address.clone())
    );
    assert_eq!(
        Address::try_from_val(&env.env, &map.get(Symbol::new(&env.env, "caller")).unwrap())
            .unwrap(),
        env.owner
    );

    assert_eq!(env.token.rule_engine(), Some(engine_address));
}

/// The reference:
///
/// ```solidity
/// await expect(
///   this.cmtat.connect(this.admin).setRuleEngine(await this.cmtat.ruleEngine())
/// ).to.be.revertedWithCustomError(this.cmtat, 'CMTAT_ValidationModule_SameValue')
/// ```
///
/// Without an equivalent check `set_rule_engine` would re-emit
/// `rule_engine_set` for a set that changed nothing. Its absence would be a
/// **bug**, not a divergence: nothing on this platform obstructs the check,
/// and the harm is not the redundant write but the event, which is how an
/// indexer learns the compliance policy changed. `Error::RuleEngineUnchanged` (602) is the counterpart.
#[test]
fn test_can_not_be_set_by_admin_with_the_same_value() {
    let env = TestEnv::default();
    let engine_address = env.env.register(RuleEngineContract, (env.owner.clone(), None::<Address>));

    env.token.set_rule_engine(&env.owner, &Some(engine_address.clone()));

    assert_err!(
        env.token.try_set_rule_engine(&env.owner, &Some(engine_address.clone())),
        Error::RuleEngineUnchanged
    );

    // The reference's test only covers an unchanged address; `None` -> `None`
    // is the same no-op reached by the other route and is rejected too.
    let fresh = TestEnv::default();
    assert_err!(fresh.token.try_set_rule_engine(&fresh.owner, &None), Error::RuleEngineUnchanged);

    // ...and a genuine change is still accepted, so the guard is not simply
    // refusing everything.
    let other = env.env.register(RuleEngineContract, (env.owner.clone(), None::<Address>));
    env.token.set_rule_engine(&env.owner, &Some(other.clone()));
    assert_eq!(env.token.rule_engine(), Some(other));
}

#[test]
fn test_cannot_be_set_by_non_admin() {
    let env = TestEnv::default();
    let engine_address = env.env.register(RuleEngineContract, (env.owner.clone(), None::<Address>));

    assert_err!(
        env.token.try_set_rule_engine(&env.outsider, &Some(engine_address)),
        Error::Unauthorised
    );
}

#[test]
#[ignore = "platform + D-25: no detectTransferRestriction/messageForTransferRestriction on this \
            token — a rule's rejection is a bool, not an ERC-1404 restriction code \
            (docs/reference-divergence.md D-25)"]
fn test_can_return_message_with_no_rule_engine_and_unknown_restriction_code() {
    todo!()
}

#[test]
#[ignore = "platform + D-25: no detectTransferRestriction on this token — a rule's rejection is \
            a bool, not an ERC-1404 restriction code (docs/reference-divergence.md D-25)"]
fn test_can_detect_transfer_restriction_valid_transfer_without_rule_engine() {
    todo!()
}
