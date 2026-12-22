//! The real token against the real rule engine.
//!
//! Every other test of the compliance boundary uses a mock on one side or the
//! other: `cmtat-token`'s unit tests drive a `MockEngine`, and the engine's own
//! tests drive mock `Rule` contracts. Both are the right shape for what they
//! test, and between them they leave one thing unproven — that the two real
//! contracts actually fit together.
//!
//! Two things live only here:
//!
//! - **`bind_token` and the token's `require_auth` line up.** The engine's
//!   authentication is two halves — the token proves it is the caller, and the
//!   engine checks that caller is bound. A `MockEngine` has no binding concept,
//!   so a token attached with `set_rule_engine` but never bound looks fine in
//!   every unit test and fails on the first transfer in production. That is an
//!   operational trap, and `an_attached_but_unbound_engine_blocks_every_transfer`
//!   is what makes it visible.
//! - **The generated client and the trait agree at runtime**, not just at
//!   compile time.
//!
//! Follows the precedent already set for the role provider, where items 24-25
//! exercise the real `p55-adapter` stack rather than `MockRoleProvider`.

#![cfg(test)]
// Standard only: every test here binds a real rule engine to the token, and
// `set_rule_engine` does not exist in Light.
#![cfg(feature = "standard")]

use soroban_sdk::{
    contract, contractimpl, testutils::Address as _, Address, Env, String, Symbol, Vec,
};

use cmtat_token::{CmtatToken, CmtatTokenClient, TokenAttributes, TokenConfig};
use cmtat_types::{AccountSnapshot, Rule, TransferKind};
use rule_engine::{RuleEngineContract, RuleEngineContractClient};

#[path = "common/mod.rs"]
mod common;

use common::TestEnv;

// ---------------------------------------------------------------------------
// A rule that records what it saw, and can be switched to reject or to trap
// ---------------------------------------------------------------------------

fn reject_key(e: &Env) -> Symbol {
    Symbol::new(e, "reject")
}
fn notify_key(e: &Env) -> Symbol {
    Symbol::new(e, "notified")
}
fn kind_key(e: &Env) -> Symbol {
    Symbol::new(e, "kind")
}
fn trap_key(e: &Env) -> Symbol {
    Symbol::new(e, "trap")
}

#[contract]
struct ProbeRule;

#[contractimpl]
impl ProbeRule {
    pub fn set_rejecting(e: Env, value: bool) {
        e.storage().instance().set(&reject_key(&e), &value);
    }
    /// Panic in every notify hook, while the gate still answers `true`.
    pub fn set_trapping(e: Env, value: bool) {
        e.storage().instance().set(&trap_key(&e), &value);
    }
    pub fn notifications(e: Env) -> u32 {
        e.storage().instance().get(&notify_key(&e)).unwrap_or(0)
    }
    pub fn last_kind(e: Env) -> Option<TransferKind> {
        e.storage().instance().get(&kind_key(&e))
    }
}

fn rejecting(e: &Env) -> bool {
    e.storage().instance().get(&reject_key(e)).unwrap_or(false)
}

fn record(e: &Env, kind: &TransferKind) {
    if e.storage().instance().get(&trap_key(e)).unwrap_or(false) {
        panic!("probe rule traps on notify");
    }
    let n: u32 = e.storage().instance().get(&notify_key(e)).unwrap_or(0);
    e.storage().instance().set(&notify_key(e), &(n + 1));
    e.storage().instance().set(&kind_key(e), kind);
}

#[contractimpl]
impl Rule for ProbeRule {
    fn can_transfer(
        e: Env,
        _t: Address,
        _f: AccountSnapshot,
        _to: AccountSnapshot,
        _a: i128,
        _k: TransferKind,
    ) -> bool {
        !rejecting(&e)
    }
    fn can_create(e: Env, _t: Address, _to: AccountSnapshot, _a: i128, _k: TransferKind) -> bool {
        !rejecting(&e)
    }
    fn can_destroy(e: Env, _t: Address, _f: AccountSnapshot, _a: i128, _k: TransferKind) -> bool {
        !rejecting(&e)
    }
    fn transferred(
        e: Env,
        _t: Address,
        _f: AccountSnapshot,
        _to: AccountSnapshot,
        _a: i128,
        k: TransferKind,
    ) {
        record(&e, &k);
    }
    fn created(e: Env, _t: Address, _to: AccountSnapshot, _a: i128, k: TransferKind) {
        record(&e, &k);
    }
    fn destroyed(e: Env, _t: Address, _f: AccountSnapshot, _a: i128, k: TransferKind) {
        record(&e, &k);
    }
}

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

struct Stack {
    env_: TestEnv,
    engine: RuleEngineContractClient<'static>,
    engine_address: Address,
    rule: Address,
}

/// Token + engine + one rule. `bind` binds the token to the engine; `attach`
/// points the token at the engine. Separated because a test that wants to
/// observe the unbound path must mint its balances *before* attaching — an
/// unbound engine refuses `can_create` too, so seeding afterwards would fail
/// for the very reason under test and hide which call actually broke.
fn wire_with(bind: bool, attach: bool) -> Stack {
    let t = TestEnv::default();
    let e = t.env.clone();

    let engine_address = e.register(RuleEngineContract, (t.owner.clone(), None::<Address>));
    let engine = RuleEngineContractClient::new(&e, &engine_address);

    let rule = e.register(ProbeRule, ());
    engine.add_rule(&t.owner, &rule);

    if bind {
        engine.bind_token(&t.owner, &t.token_address);
    }
    if attach {
        t.token.set_rule_engine(&t.owner, &Some(engine_address.clone()));
    }

    Stack { env_: t, engine, engine_address, rule }
}

fn wire(bind: bool) -> Stack {
    wire_with(bind, true)
}

fn notifications(s: &Stack) -> u32 {
    let e = s.env_.env.clone();
    e.as_contract(&s.rule, || ProbeRule::notifications(e.clone()))
}

fn last_kind(s: &Stack) -> Option<TransferKind> {
    let e = s.env_.env.clone();
    e.as_contract(&s.rule, || ProbeRule::last_kind(e.clone()))
}

fn set_trapping(s: &Stack, value: bool) {
    let e = s.env_.env.clone();
    e.as_contract(&s.rule, || ProbeRule::set_trapping(e.clone(), value));
}

fn set_rejecting(s: &Stack, value: bool) {
    let e = s.env_.env.clone();
    e.as_contract(&s.rule, || ProbeRule::set_rejecting(e.clone(), value));
}

fn seed(s: &Stack, who: &Address, amount: i128) {
    s.env_.token.mint(who, &amount, &s.env_.owner);
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

/// The whole point of the file: a real transfer, through a real engine, to a
/// real rule — gated and then notified.
#[test]
fn a_real_transfer_is_gated_and_notified_end_to_end() {
    let s = wire(true);
    let alice = Address::generate(&s.env_.env);
    let bob = Address::generate(&s.env_.env);
    seed(&s, &alice, 100);
    let before = notifications(&s);

    let bob_muxed: soroban_sdk::MuxedAddress = bob.clone().into();
    s.env_.token.transfer(&alice, &bob_muxed, &40);

    assert_eq!(s.env_.token.balance(&bob), 40);
    assert_eq!(notifications(&s), before + 1);
    assert_eq!(last_kind(&s), Some(TransferKind::Standard));
}

/// A rule saying no, through the real engine, actually stops a transfer.
#[test]
fn a_real_rejecting_rule_blocks_a_transfer() {
    let s = wire(true);
    let alice = Address::generate(&s.env_.env);
    let bob = Address::generate(&s.env_.env);
    seed(&s, &alice, 100);
    set_rejecting(&s, true);

    let bob_muxed: soroban_sdk::MuxedAddress = bob.clone().into();
    assert!(s.env_.token.try_transfer(&alice, &bob_muxed, &40).is_err());
    assert_eq!(s.env_.token.balance(&alice), 100);
}

/// The burn sibling of `a_real_rejecting_rule_blocks_a_transfer`.
///
/// Pins `validate_burn`'s `rule_engine::gate(...)` call. Without it a standard
/// `issuer_burn` would silently skip every registered compliance rule,
/// reachable by anyone holding `BURNER` rather than `FORCED_TRANSFER`.
#[test]
fn a_real_rejecting_rule_blocks_a_burn() {
    let s = wire(true);
    let alice = Address::generate(&s.env_.env);
    seed(&s, &alice, 100);
    set_rejecting(&s, true);

    assert!(s.env_.token.try_issuer_burn(&s.env_.owner, &alice, &10).is_err());
    assert_eq!(s.env_.token.balance(&alice), 100, "a rejected burn must not destroy tokens");
}

/// ...and the forced path still gets through, so the gate above is scoped to
/// the standard path rather than blocking enforcement.
#[test]
fn a_rejecting_rule_blocks_a_standard_burn_but_not_a_forced_one() {
    let s = wire(true);
    let alice = Address::generate(&s.env_.env);
    seed(&s, &alice, 100);
    set_rejecting(&s, true);

    assert!(s.env_.token.try_issuer_burn(&s.env_.owner, &alice, &10).is_err());

    s.env_.token.set_address_frozen(&alice, &true, &s.env_.owner);
    s.env_.token.forced_burn(&s.env_.owner, &alice, &10);
    assert_eq!(s.env_.token.balance(&alice), 90);
}

/// **The operational trap this file exists to expose.** `set_rule_engine`
/// succeeds on its own; the engine refuses to serve a token it was never bound
/// to. An issuer who attaches an engine and forgets `bind_token` has a token
/// that cannot transfer, and no unit test on either side would have shown it,
/// because a mock engine has no binding to forget.
#[test]
fn an_attached_but_unbound_engine_blocks_every_transfer() {
    let s = wire_with(false, false);
    let alice = Address::generate(&s.env_.env);
    let bob = Address::generate(&s.env_.env);
    seed(&s, &alice, 100); // while no engine is attached
    s.env_.token.set_rule_engine(&s.env_.owner, &Some(s.engine_address.clone()));

    assert!(!s.engine.is_token_bound(&s.env_.token_address));

    let bob_muxed: soroban_sdk::MuxedAddress = bob.clone().into();
    assert!(s.env_.token.try_transfer(&alice, &bob_muxed, &40).is_err());
    assert_eq!(s.env_.token.balance(&alice), 100);
}

/// ...and binding afterwards fixes it, so the failure above is the binding and
/// not something else.
#[test]
fn binding_the_token_afterwards_unblocks_transfers() {
    let s = wire_with(false, false);
    let alice = Address::generate(&s.env_.env);
    let bob = Address::generate(&s.env_.env);
    seed(&s, &alice, 100); // while no engine is attached
    s.env_.token.set_rule_engine(&s.env_.owner, &Some(s.engine_address.clone()));

    s.engine.bind_token(&s.env_.owner, &s.env_.token_address);

    let bob_muxed: soroban_sdk::MuxedAddress = bob.clone().into();
    s.env_.token.transfer(&alice, &bob_muxed, &40);
    assert_eq!(s.env_.token.balance(&bob), 40);
}

/// The load-bearing property of separate gate and notify hooks, end to end
/// rather than against a mock: a rule that rejects everything cannot stop a
/// seizure, but still learns of it.
#[test]
fn a_real_rejecting_rule_cannot_block_a_forced_transfer() {
    let s = wire(true);
    let alice = Address::generate(&s.env_.env);
    let bob = Address::generate(&s.env_.env);
    seed(&s, &alice, 100);
    set_rejecting(&s, true);
    let before = notifications(&s);

    s.env_.token.forced_transfer(&alice, &bob, &40, &s.env_.owner);

    assert_eq!(s.env_.token.balance(&bob), 40);
    assert_eq!(notifications(&s), before + 1);
    assert_eq!(last_kind(&s), Some(TransferKind::Forced));
}

/// Same for the burn half.
#[test]
fn a_real_rejecting_rule_cannot_block_a_forced_burn() {
    let s = wire(true);
    let alice = Address::generate(&s.env_.env);
    seed(&s, &alice, 100);
    s.env_.token.set_address_frozen(&alice, &true, &s.env_.owner);
    set_rejecting(&s, true);
    let before = notifications(&s);

    s.env_.token.forced_burn(&s.env_.owner, &alice, &40);

    assert_eq!(s.env_.token.balance(&alice), 60);
    assert_eq!(notifications(&s), before + 1);
    assert_eq!(last_kind(&s), Some(TransferKind::Forced));
}

/// Unbinding is a live kill-switch, not just a constructor-time setting.
#[test]
fn unbinding_the_token_stops_transfers_again() {
    let s = wire(true);
    let alice = Address::generate(&s.env_.env);
    let bob = Address::generate(&s.env_.env);
    seed(&s, &alice, 100);

    s.engine.unbind_token(&s.env_.owner, &s.env_.token_address);

    let bob_muxed: soroban_sdk::MuxedAddress = bob.clone().into();
    assert!(s.env_.token.try_transfer(&alice, &bob_muxed, &40).is_err());
}

/// ...but not a seizure. Unbinding makes every engine notify hook panic
/// `TokenNotBound`, which the engine's per-rule `try_*` does not reach, so the
/// engine's owner could otherwise block enforcement until `RULE_ENGINE_MANAGER`
/// detaches the engine. The token calls the engine through `try_*` on the
/// forced path, and the seizure completes with the engine still attached.
#[test]
fn an_unbound_engine_cannot_block_a_forced_transfer() {
    let s = wire(true);
    let alice = Address::generate(&s.env_.env);
    let bob = Address::generate(&s.env_.env);
    seed(&s, &alice, 100);

    s.engine.unbind_token(&s.env_.owner, &s.env_.token_address);

    s.env_.token.forced_transfer(&alice, &bob, &40, &s.env_.owner);

    assert_eq!(s.env_.token.balance(&alice), 60, "the seizure must complete");
    assert_eq!(s.env_.token.balance(&bob), 40);
}

/// Same for the burn half, which reaches the engine through `destroyed`.
#[test]
fn an_unbound_engine_cannot_block_a_forced_burn() {
    let s = wire(true);
    let alice = Address::generate(&s.env_.env);
    seed(&s, &alice, 100);
    s.env_.token.set_address_frozen(&alice, &true, &s.env_.owner);

    s.engine.unbind_token(&s.env_.owner, &s.env_.token_address);

    s.env_.token.forced_burn(&s.env_.owner, &alice, &40);

    assert_eq!(s.env_.token.balance(&alice), 60);
    assert_eq!(s.env_.token.total_supply(), 60, "supply must fall");
}

/// The other side of the forced path's `try_*`: on an ordinary operation a
/// failure in the notification still aborts it. A rule that lets the gate pass
/// and then traps in `created` or `destroyed` stops the mint and the burn;
/// `a_trapping_rule_still_blocks_an_ordinary_transfer` (conformance) covers
/// `transferred`.
#[test]
fn a_rule_trapping_on_notify_blocks_an_ordinary_mint_and_burn() {
    let s = wire(true);
    let alice = Address::generate(&s.env_.env);
    seed(&s, &alice, 100);
    set_trapping(&s, true);

    assert!(s.env_.token.try_mint(&alice, &10, &s.env_.owner).is_err(), "mint must fail closed");
    assert!(
        s.env_.token.try_issuer_burn(&s.env_.owner, &alice, &10).is_err(),
        "burn must fail closed"
    );
    assert_eq!(s.env_.token.balance(&alice), 100);
    assert_eq!(s.env_.token.total_supply(), 100);
}

/// ...while the same trapping rule cannot stop a forced burn.
#[test]
fn a_rule_trapping_on_notify_cannot_block_a_forced_burn() {
    let s = wire(true);
    let alice = Address::generate(&s.env_.env);
    seed(&s, &alice, 100);
    s.env_.token.set_address_frozen(&alice, &true, &s.env_.owner);
    set_trapping(&s, true);

    s.env_.token.forced_burn(&s.env_.owner, &alice, &40);

    assert_eq!(s.env_.token.balance(&alice), 60);
}

/// Detaching the engine is the token-side escape hatch, and it must leave a
/// working token behind — this is half of what makes trap-propagation safe,
/// the other half being that the engine's own management path never
/// calls a rule.
#[test]
fn detaching_the_engine_restores_a_working_token() {
    let s = wire(true);
    let alice = Address::generate(&s.env_.env);
    let bob = Address::generate(&s.env_.env);
    seed(&s, &alice, 100);
    set_rejecting(&s, true);

    let bob_muxed: soroban_sdk::MuxedAddress = bob.clone().into();
    assert!(s.env_.token.try_transfer(&alice, &bob_muxed, &40).is_err());

    s.env_.token.set_rule_engine(&s.env_.owner, &None);

    s.env_.token.transfer(&alice, &bob_muxed, &40);
    assert_eq!(s.env_.token.balance(&bob), 40);
}

/// Mint and burn reach the engine through their own hooks, not through
/// `transferred` — the sentinel the reference uses has no Soroban equivalent,
/// so this proves the explicit `ComplianceHook` routing works against a real
/// engine.
#[test]
fn mint_and_burn_reach_a_real_rule() {
    let s = wire(true);
    let alice = Address::generate(&s.env_.env);

    let before = notifications(&s);
    seed(&s, &alice, 100);
    assert_eq!(notifications(&s), before + 1, "mint should notify");

    let after_mint = notifications(&s);
    s.env_.token.issuer_burn(&s.env_.owner, &alice, &10);
    assert_eq!(notifications(&s), after_mint + 1, "burn should notify");
}

/// A rejecting rule blocks issuance too, not only transfers.
#[test]
fn a_real_rejecting_rule_blocks_a_mint() {
    let s = wire(true);
    let alice = Address::generate(&s.env_.env);
    set_rejecting(&s, true);

    assert!(s.env_.token.try_mint(&alice, &100, &s.env_.owner).is_err());
    assert_eq!(s.env_.token.balance(&alice), 0);
}

/// The engine serves several tokens at once, and each is bound
/// independently — the property that makes one deployed engine a shared
/// compliance policy rather than a per-token contract.
#[test]
fn one_engine_serves_two_tokens_independently() {
    let s = wire(true);
    let e = s.env_.env.clone();

    // A second token in the SAME environment. `TestEnv::default()` would build
    // its own `Env`, and an address minted there is a mis-tagged reference here.
    let second = e.register(
        CmtatToken,
        (
            s.env_.owner.clone(),
            None::<Address>,
            TokenAttributes {
                name: String::from_str(&e, "Second"),
                symbol: String::from_str(&e, "SND"),
                decimals: 0,
                token_id: String::from_str(&e, ""),
            },
            TokenConfig::reference_default(),
        ),
    );
    let second_client = CmtatTokenClient::new(&e, &second);
    second_client.set_rule_engine(&s.env_.owner, &Some(s.engine_address.clone()));

    // Both point at one engine; only the first is bound.
    assert!(s.engine.is_token_bound(&s.env_.token_address));
    assert!(!s.engine.is_token_bound(&second));

    // Binding the second is independent, and neither disturbs the rule set.
    s.engine.bind_token(&s.env_.owner, &second);
    assert!(s.engine.is_token_bound(&s.env_.token_address));
    assert!(s.engine.is_token_bound(&second));

    let rules: Vec<Address> = s.engine.rules();
    assert_eq!(rules.len(), 1);
}

// ---------------------------------------------------------------------------
// A rule attached directly, with no engine
// ---------------------------------------------------------------------------
//
// `Rule` and `RuleEngine` have the same six functions (`cmtat-types`), so a
// rule can be the token's engine: `set_rule_engine` points at the rule, and the
// rule binds the token as its executor. The reference supports the same wiring
// ("A rule can be plugged directly into a token", `CMTA/Rules` README;
// `CMTATIntegrationDirect.t.sol`); these tests hold it.
//
// A rule takes one executor, so a rule attached directly serves one token.
// The last test pins that limit.

use rule_conditional_transfer::{
    RuleConditionalTransferContract, RuleConditionalTransferContractClient,
};
use rule_whitelist::{RuleWhitelistContract, RuleWhitelistContractClient};
use soroban_sdk::testutils::{MockAuth, MockAuthInvoke};
use soroban_sdk::{IntoVal, MuxedAddress};

fn direct_whitelist(t: &TestEnv) -> (Address, RuleWhitelistContractClient<'static>) {
    let e = &t.env;
    let rule_address = e.register(RuleWhitelistContract, (t.owner.clone(), None::<Address>));
    let rule = RuleWhitelistContractClient::new(e, &rule_address);
    rule.bind_executor(&t.owner, &t.token_address);
    t.token.set_rule_engine(&t.owner, &Some(rule_address.clone()));
    (rule_address, rule)
}

fn list(t: &TestEnv, rule: &RuleWhitelistContractClient, addrs: &[&Address]) {
    let mut v = Vec::new(&t.env);
    for a in addrs {
        v.push_back((*a).clone());
    }
    rule.add_to_whitelist(&t.owner, &v);
}

#[test]
fn a_whitelist_attached_directly_gates_mints_and_transfers() {
    let t = TestEnv::default();
    let (_, rule) = direct_whitelist(&t);
    let alice = Address::generate(&t.env);
    let bob = Address::generate(&t.env);
    let carol = Address::generate(&t.env);
    list(&t, &rule, &[&alice, &bob]);

    t.token.mint(&alice, &100, &t.owner);
    assert!(t.token.try_mint(&carol, &1, &t.owner).is_err(), "an unlisted recipient");

    let bob_muxed: MuxedAddress = bob.clone().into();
    t.token.transfer(&alice, &bob_muxed, &40);
    assert_eq!(t.token.balance(&bob), 40);

    let carol_muxed: MuxedAddress = carol.clone().into();
    assert!(t.token.try_transfer(&alice, &carol_muxed, &10).is_err());
    assert_eq!(t.token.balance(&alice), 60);
}

/// The conditional-transfer rule keeps state, so its notify hook must run with
/// the token as executor: the approval is consumed, and a second identical
/// transfer is refused.
#[test]
fn a_conditional_transfer_rule_attached_directly_consumes_its_approval() {
    let t = TestEnv::default();
    let e = &t.env;
    let rule_address =
        e.register(RuleConditionalTransferContract, (t.owner.clone(), None::<Address>));
    let rule = RuleConditionalTransferContractClient::new(e, &rule_address);
    rule.bind_executor(&t.owner, &t.token_address);
    t.token.set_rule_engine(&t.owner, &Some(rule_address));

    let alice = Address::generate(e);
    let bob = Address::generate(e);
    t.token.mint(&alice, &100, &t.owner);

    let bob_muxed: MuxedAddress = bob.clone().into();
    assert!(t.token.try_transfer(&alice, &bob_muxed, &40).is_err(), "not yet approved");

    rule.approve_transfer(&t.owner, &t.token_address, &alice, &bob, &40);
    t.token.transfer(&alice, &bob_muxed, &40);
    assert_eq!(t.token.balance(&bob), 40);
    assert_eq!(rule.approval_count(&t.token_address, &alice, &bob, &40), 0);

    assert!(t.token.try_transfer(&alice, &bob_muxed, &40).is_err(), "the approval is spent");
}

/// A second token attached to the same rule is refused at the rule's notify
/// hook, which requires the bound executor, the first token. Only the holder
/// authorises here, so the refusal comes from that check and not from a
/// mocked signature; the first token, under the same single authorisation,
/// is the control.
#[test]
fn a_rule_attached_directly_serves_only_the_token_it_binds() {
    let t = TestEnv::default();
    let e = t.env.clone();
    let (rule_address, rule) = direct_whitelist(&t);
    let alice = Address::generate(&e);
    let bob = Address::generate(&e);
    list(&t, &rule, &[&alice, &bob]);

    let second = e.register(
        CmtatToken,
        (
            t.owner.clone(),
            None::<Address>,
            TokenAttributes {
                name: String::from_str(&e, "Second"),
                symbol: String::from_str(&e, "SND"),
                decimals: 0,
                token_id: String::from_str(&e, ""),
            },
            TokenConfig::reference_default(),
        ),
    );
    let second_client = CmtatTokenClient::new(&e, &second);
    // Minted before attaching, so the mint is not what the test observes.
    second_client.mint(&alice, &100, &t.owner);
    second_client.set_rule_engine(&t.owner, &Some(rule_address));
    t.token.mint(&alice, &100, &t.owner);

    let bob_muxed: MuxedAddress = bob.clone().into();
    let args: soroban_sdk::Vec<soroban_sdk::Val> =
        (alice.clone(), bob_muxed.clone(), 40i128).into_val(&e);
    let first_invoke = MockAuthInvoke {
        contract: &t.token_address,
        fn_name: "transfer",
        args: args.clone(),
        sub_invokes: &[],
    };
    let second_invoke =
        MockAuthInvoke { contract: &second, fn_name: "transfer", args, sub_invokes: &[] };

    t.token
        .mock_auths(&[MockAuth { address: &alice, invoke: &first_invoke }])
        .transfer(&alice, &bob_muxed, &40);
    assert_eq!(t.token.balance(&bob), 40);

    let refused = second_client
        .mock_auths(&[MockAuth { address: &alice, invoke: &second_invoke }])
        .try_transfer(&alice, &bob_muxed, &40);
    assert!(refused.is_err());
    assert_eq!(second_client.balance(&alice), 100);

    // Mint and burn notify the rule the same way, and are refused the same
    // way. Only the issuer authorises each; the first token is the control.
    let alice_muxed: MuxedAddress = alice.clone().into();
    let mint_args: soroban_sdk::Vec<soroban_sdk::Val> =
        (alice_muxed.clone(), 5i128, t.owner.clone()).into_val(&e);
    let burn_args: soroban_sdk::Vec<soroban_sdk::Val> =
        (t.owner.clone(), alice.clone(), 5i128).into_val(&e);
    for (token, client, should_pass) in
        [(&t.token_address, &t.token, true), (&second, &second_client, false)]
    {
        let before = client.balance(&alice);
        let mint = MockAuthInvoke {
            contract: token,
            fn_name: "mint",
            args: mint_args.clone(),
            sub_invokes: &[],
        };
        let minted = client.mock_auths(&[MockAuth { address: &t.owner, invoke: &mint }]).try_mint(
            &alice_muxed,
            &5,
            &t.owner,
        );
        assert_eq!(minted.is_ok(), should_pass, "mint");

        let burn = MockAuthInvoke {
            contract: token,
            fn_name: "issuer_burn",
            args: burn_args.clone(),
            sub_invokes: &[],
        };
        let burned = client
            .mock_auths(&[MockAuth { address: &t.owner, invoke: &burn }])
            .try_issuer_burn(&t.owner, &alice, &5);
        assert_eq!(burned.is_ok(), should_pass, "burn");
        assert_eq!(client.balance(&alice), before);
    }
}
