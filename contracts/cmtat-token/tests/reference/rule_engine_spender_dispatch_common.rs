//! Ported from CMTA/CMTAT
//! `test/common/ValidationModule/RuleEngineSpenderDispatchCommon.js`
//! at v3.3.0-rc3 (`658672f1`). MPL-2.0.
//! https://github.com/CMTA/CMTAT
//!
//! Reference structure: one `context` block, `'RuleEngine transferred -
//! spender dispatch'`.
//!
//! # What this suite is actually for
//!
//! The reference dispatches between two Solidity overloads —
//! `transferred(spender, from, to, value)` for a `transferFrom`, and
//! `transferred(from, to, value)` for a direct `transfer`/`mint`/`burn`, where
//! the omitted spender is implicitly `address(0)`. Soroban has no overloading
//! and no zero address, so `cmtat_types::TransferKind` replaces both: a
//! delegated move carries `TransferKind::Delegated(spender)`, everything else
//! carries `TransferKind::Standard` (`crates/cmtat-types/src/lib.rs`). This
//! suite is the proof that the replacement carries the *same information* —
//! specifically, that a delegated transfer's `kind` names the **spender**
//! (the approved third party), not the holder whose tokens moved.
//!
//! # Port shape
//!
//! The reference's `RuleEngineSpenderRecorderMock` is a bespoke `IRuleEngine`
//! that records the last overload and spender it saw. The Soroban equivalent
//! is a real `contracts/rule-engine` deployment (matching
//! `tests/rule_engine_stack.rs`'s precedent for exercising the real engine
//! rather than a mock on either side) with one registered `Rule` — this
//! file's `RecorderRule` — that records the last `TransferKind` it was
//! notified with. "Was the spender-aware overload used, and with which
//! spender" becomes "was `kind` a `Delegated(addr)`, and which `addr`".
//!
//! Mint happens **before** the engine is attached, mirroring the reference's
//! own ordering comment ("Mint before wiring the engine so the recorder only
//! sees the call under test") — `validate_mint` also gates through the
//! engine, so seeding afterwards would record an extra, unrelated
//! notification and make "the call under test" ambiguous.

#![cfg(test)]

use soroban_sdk::{contract, contractimpl, Address, Env, MuxedAddress};

use cmtat_types::{AccountSnapshot, Rule, TransferKind};
use rule_engine::{RuleEngineContract, RuleEngineContractClient};

use crate::common::TestEnv;

// ---------------------------------------------------------------------------
// A rule that records only the last `TransferKind` it was notified with —
// the Soroban stand-in for "which overload, and which spender".
// ---------------------------------------------------------------------------

#[contract]
struct RecorderRule;

#[contractimpl]
impl RecorderRule {
    pub fn last_kind(e: Env) -> Option<TransferKind> {
        e.storage().instance().get(&soroban_sdk::symbol_short!("kind"))
    }
}

#[contractimpl]
impl Rule for RecorderRule {
    fn can_transfer(
        _e: Env,
        _t: Address,
        _f: AccountSnapshot,
        _to: AccountSnapshot,
        _a: i128,
        _k: TransferKind,
    ) -> bool {
        true
    }
    fn can_create(_e: Env, _t: Address, _to: AccountSnapshot, _a: i128, _k: TransferKind) -> bool {
        true
    }
    fn can_destroy(_e: Env, _t: Address, _f: AccountSnapshot, _a: i128, _k: TransferKind) -> bool {
        true
    }
    fn transferred(
        e: Env,
        _t: Address,
        _f: AccountSnapshot,
        _to: AccountSnapshot,
        _a: i128,
        kind: TransferKind,
    ) {
        e.storage().instance().set(&soroban_sdk::symbol_short!("kind"), &kind);
    }
    fn created(_e: Env, _t: Address, _to: AccountSnapshot, _a: i128, _k: TransferKind) {}
    fn destroyed(_e: Env, _t: Address, _f: AccountSnapshot, _a: i128, _k: TransferKind) {}
}

fn last_kind(env: &Env, rule: &Address) -> Option<TransferKind> {
    let e = env.clone();
    env.as_contract(rule, || RecorderRule::last_kind(e.clone()))
}

/// Mint `amount` to `who`, then wire a fresh engine with one `RecorderRule`
/// and bind the token — matching the reference's "mint before attaching" so
/// the recorder only ever sees the call under test.
fn wire_after_minting(
    env: &TestEnv,
    who: &Address,
    amount: i128,
) -> (RuleEngineContractClient<'static>, Address) {
    env.token.mint(who, &amount, &env.owner);

    let engine_address = env.env.register(RuleEngineContract, (env.owner.clone(), None::<Address>));
    let engine = RuleEngineContractClient::new(&env.env, &engine_address);
    let rule = env.env.register(RecorderRule, ());
    engine.add_rule(&env.owner, &rule);
    engine.bind_token(&env.owner, &env.token_address);
    env.token.set_rule_engine(&env.owner, &Some(engine_address));

    (engine, rule)
}

const BALANCE: i128 = 100;
const AMOUNT: i128 = 10;

/// A non-zero spender (approved third party) must route to the
/// spender-carrying kind — `TransferKind::Delegated(spender)`, naming
/// `address2`, not `address1` (the holder).
#[test]
fn test_transfer_from_uses_spender_aware_overload() {
    let env = TestEnv::default();
    let address1 = env.alice.clone();
    let address2 = env.bob.clone();
    let address3 = env.outsider.clone();
    let (_engine, rule) = wire_after_minting(&env, &address1, BALANCE);

    let expiry = env.env.ledger().sequence() + 100;
    env.token.approve(&address1, &address2, &AMOUNT, &expiry);
    env.token.transfer_from(&address2, &address1, &address3, &AMOUNT);

    assert_eq!(last_kind(&env.env, &rule), Some(TransferKind::Delegated(address2)));
}

/// A direct transfer carries no spender at all — `TransferKind::Standard`,
/// the Soroban stand-in for the reference's `spender == address(0)`.
#[test]
fn test_direct_transfer_uses_legacy_overload() {
    let env = TestEnv::default();
    let address1 = env.alice.clone();
    let address3 = env.outsider.clone();
    let (_engine, rule) = wire_after_minting(&env, &address1, BALANCE);

    let to_muxed: MuxedAddress = address3.into();
    env.token.transfer(&address1, &to_muxed, &AMOUNT);

    assert_eq!(last_kind(&env.env, &rule), Some(TransferKind::Standard));
}
