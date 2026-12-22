//! Tests against the real `permission55`, not a mock.
//!
//! A mock would agree with whatever composite id the adapter computes and
//! prove nothing about the one thing worth testing: the composite-id
//! arithmetic (see the crate-root doc comment). These exercise `p55-adapter`
//! against the actual compiled contract, loaded from the committed fixture —
//! `fixtures/README.md` records its provenance and explains why loading it
//! here, from `#[cfg(test)]`, is legitimate while importing it into contract
//! source would not be.

#![cfg(test)]

use soroban_sdk::{
    testutils::{Address as _, Events as _},
    Address, Env, IntoVal, Map, Symbol, Val, Vec,
};

use cmtat_types::roles;

use crate::{P55Adapter, P55AdapterClient, ROLE_ID_STRIDE};

/// `sha256` pins the import to the committed file, matching
/// `fixtures/README.md`, so a silently swapped artifact fails to compile
/// rather than changing what these tests exercise without anyone noticing.
mod permission55 {
    soroban_sdk::contractimport!(
        file = "../../fixtures/permission55.wasm",
        sha256 = "94d2e132de909dcd4e78d3d944126eb5ec21e0166955eebf0845370f54db8614",
    );
}

/// Matches `permission55::permission_roles::ROLE_ID_STRIDE`, duplicated here
/// (rather than depending on the fixture's private module) purely to compute
/// the ids these tests grant directly through the real contract's `mint`.
const STRIDE: u64 = 1000;

/// A deployed `permission55` with one address authorised to mint and burn
/// every role, and the pieces a test needs to grant or revoke one directly —
/// bypassing the adapter, since the adapter itself never mints or burns.
struct World {
    env: Env,
    p55: permission55::Client<'static>,
    operator: Address,
}

impl World {
    fn new() -> Self {
        let env = Env::default();
        env.mock_all_auths();

        let admin = Address::generate(&env);
        let operator = Address::generate(&env);

        let p55_address = env.register(permission55::WASM, (admin,));
        let p55 = permission55::Client::new(&env, &p55_address);
        p55.set_minter(&operator, &true);
        p55.set_burner(&operator, &true);

        World { env, p55, operator }
    }

    /// Deploy an adapter bound to `permission_set_id`.
    fn adapter(&self, permission_set_id: u64) -> P55AdapterClient<'static> {
        let address = self.env.register(P55Adapter, (self.p55.address.clone(), permission_set_id));
        P55AdapterClient::new(&self.env, &address)
    }

    /// Grant `role_id` under `permission_set_id` to `account`, directly
    /// through `permission55::mint` — the same mechanism `permission55`'s own
    /// whitelist/blacklist entry points use internally.
    fn grant(&self, account: &Address, permission_set_id: u64, role_id: u64) {
        let id = permission_set_id * STRIDE + role_id;
        self.p55.mint(&self.operator, account, &id);
    }

    fn revoke(&self, account: &Address, permission_set_id: u64, role_id: u64) {
        let id = permission_set_id * STRIDE + role_id;
        self.p55.burn(&self.operator, account, &id);
    }
}

// The binding is immutable, so construction is the only moment
// an indexer can learn it from the event stream. The expectation is built by
// hand, not from the event struct, so this pins the wire shape the `///`
// promises: `["constructed", permission55]`, data `{ permission_set_id }`.
#[test]
fn construction_announces_the_binding() {
    // Two bindings, so a constructor publishing a fixed id fails one of them.
    for set_id in [7u64, 42] {
        let w = World::new();
        let adapter = w.adapter(set_id);

        let topics: Vec<Val> = soroban_sdk::vec![
            &w.env,
            Symbol::new(&w.env, "constructed").into_val(&w.env),
            w.p55.address.into_val(&w.env),
        ];
        let mut data: Map<Symbol, Val> = Map::new(&w.env);
        data.set(Symbol::new(&w.env, "permission_set_id"), set_id.into_val(&w.env));
        let expected: Vec<(Address, Vec<Val>, Val)> =
            soroban_sdk::vec![&w.env, (adapter.address.clone(), topics, data.into_val(&w.env))];
        assert_eq!(w.env.events().all(), expected, "set {set_id}");
    }
}

#[test]
fn adapter_exposes_its_binding() {
    let world = World::new();
    let adapter = world.adapter(7);
    assert_eq!(adapter.permission55(), world.p55.address);
    assert_eq!(adapter.permission_set_id(), 7);
}

#[test]
fn a_granted_role_is_reported() {
    let world = World::new();
    let adapter = world.adapter(7);
    let alice = Address::generate(&world.env);

    world.grant(&alice, 7, roles::MINTER);

    assert!(adapter.has_role(&alice, &roles::MINTER));
}

#[test]
fn a_role_never_granted_is_not_reported() {
    let world = World::new();
    let adapter = world.adapter(7);
    let alice = Address::generate(&world.env);

    assert!(!adapter.has_role(&alice, &roles::MINTER));
}

/// A `role_id` at or beyond the stride cannot straddle into the next
/// permission set.
///
/// Without the bound, an adapter on set 7 asked about `role_id = 1005` would
/// compute `7 * 1000 + 1005 = 8005` — set **8**'s role 5 — and report whether
/// `alice` holds an unrelated deployment's `Minter`. The grant below is real,
/// under set 8, so this test fails against the unbounded arithmetic rather
/// than merely asserting a constant.
///
/// Spec item 26 is "know whether a given account has a given role": answering
/// about a *different* role is a wrong answer, not a harmless one.
#[test]
fn a_role_id_beyond_the_stride_cannot_reach_another_permission_set() {
    let world = World::new();
    let alice = Address::generate(&world.env);

    // alice genuinely holds MINTER under set 8.
    world.grant(&alice, 8, roles::MINTER);

    let adapter = world.adapter(7);
    assert!(!adapter.has_role(&alice, &roles::MINTER));

    // 7 * 1000 + 1005 would be 8005 = set 8, role 5 — exactly what she holds.
    assert!(!adapter.has_role(&alice, &(ROLE_ID_STRIDE + roles::MINTER)));

    // The boundary itself is out of range: role ids are 0..=999 within a set.
    assert!(!adapter.has_role(&alice, &ROLE_ID_STRIDE));
}

/// Set isolation: the same `role_id` granted under permission set *A* is not
/// visible to an adapter bound to set *B*. This is the test that catches a
/// wrong stride — a mock that simply agreed with the adapter's own
/// arithmetic could never fail it.
#[test]
fn a_role_granted_under_one_set_is_not_visible_under_another() {
    let world = World::new();
    let alice = Address::generate(&world.env);

    world.grant(&alice, 7, roles::MINTER);

    let adapter_a = world.adapter(7);
    let adapter_b = world.adapter(8);

    assert!(adapter_a.has_role(&alice, &roles::MINTER));
    assert!(!adapter_b.has_role(&alice, &roles::MINTER));
}

/// Both bands resolve through the same adapter: a role reused from
/// `permission55`'s own reserved `1..=9` band (`MINTER = 5`, matching
/// `TokenRole::Minter`) and one from the `10..=999` extension band CMTAT
/// takes for itself (`BURNER = 10`).
#[test]
fn both_the_reused_band_and_the_extension_band_resolve() {
    let world = World::new();
    let adapter = world.adapter(3);
    let alice = Address::generate(&world.env);
    let bob = Address::generate(&world.env);

    world.grant(&alice, 3, roles::MINTER);
    world.grant(&bob, 3, roles::BURNER);

    assert!(adapter.has_role(&alice, &roles::MINTER));
    assert!(!adapter.has_role(&alice, &roles::BURNER));
    assert!(adapter.has_role(&bob, &roles::BURNER));
    assert!(!adapter.has_role(&bob, &roles::MINTER));
}

#[test]
fn revoking_a_role_flips_the_answer_back_to_false() {
    let world = World::new();
    let adapter = world.adapter(1);
    let alice = Address::generate(&world.env);

    world.grant(&alice, 1, roles::PAUSER);
    assert!(adapter.has_role(&alice, &roles::PAUSER));

    world.revoke(&alice, 1, roles::PAUSER);
    assert!(!adapter.has_role(&alice, &roles::PAUSER));
}

/// ⚠ **An out-of-range `permission_set_id` cannot be deployed.**
///
/// Saturation does not land on *an* id nobody holds — it collapses **every**
/// `role_id` onto the same `u64::MAX`, so `has_role(x, ADMIN)`,
/// `has_role(x, MINTER)` and `has_role(x, FORCED_TRANSFER)` become one query
/// and a single balance there would confer every CMTAT role. "Nobody holds a
/// balance under it" is an assumption about another contract's state, not a
/// property this one establishes.
///
/// The binding is immutable, so the refusal belongs at construction.
#[test]
#[should_panic(expected = "saturates the composite role id space")]
fn an_out_of_range_permission_set_id_cannot_be_constructed() {
    let world = World::new();
    let _ = world.adapter(u64::MAX);
}

/// The property that matters for an adapter that *can* be built: `has_role`
/// answers rather than trapping,
/// including at the largest permissible set id — using a role id in the band
/// the token actually queries, which is the band that matters. Ids from 616
/// upward still collapse there; see the crate header on why that is bounded
/// rather than eliminated.
#[test]
fn the_largest_permissible_set_id_still_answers_without_trapping() {
    let world = World::new();
    let adapter = world.adapter(u64::MAX / 1000);
    let alice = Address::generate(&world.env);

    assert!(!adapter.has_role(&alice, &roles::MINTER));
}
