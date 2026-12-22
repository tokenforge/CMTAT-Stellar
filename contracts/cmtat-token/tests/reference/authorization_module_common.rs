//! Ported from CMTA/CMTAT
//! `test/common/AuthorizationModule/AuthorizationModuleCommon.js`
//! at v3.3.0-rc3 (`658672f1`), the register's pin; the file is identical at
//! rc4 (`3d9b0e9e`). MPL-2.0.
//! https://github.com/CMTA/CMTAT
//!
//! Reference structure: one `context` block, `Authorization`, 5 tests. Each is
//! ported twice, because the token has two authorisation configurations:
//!
//! - **On the token's own interface**, with no role provider: the `_on_the_token`
//!   tests. `grant_role`, `revoke_role`, `renounce_role` and the admin handover
//!   are the token's, and the reference's `RoleGranted` / `RoleRevoked`
//!   assertions port as the token's own events.
//! - **Through a role provider**, where granting is the provider's and the
//!   token only answers `has_role`: the tests without that suffix.
//!
//! # Address mapping
//!
//! - `this.admin` -> `env.owner`. On the token it is the admin; against a
//!   provider it is granted `ADMIN` there.
//! - `this.address1` -> `env.alice`.
//! - `this.address2` -> `env.outsider`, "an account holding no authority" for
//!   the two negative tests.
//!
//! # Where this port differs from the reference
//!
//! - **`DEFAULT_ADMIN_ROLE` is not a grantable role name.** The reference's
//!   `testAdminCanTransmitAdminship` grants `DEFAULT_ADMIN_ROLE` and then
//!   renounces it; the token's admin moves by `transfer_admin_role` and
//!   `accept_admin_transfer`, a two-step handover with an expiry (divergence
//!   D-11). The port asserts the observable property the reference
//!   checks: the new admin holds the power and the old one no longer does.
//! - **Against a provider, `RoleGranted` / `RoleRevoked` are the provider's
//!   events,** not the token's, so those assertions have no token-side
//!   counterpart and are noted rather than dropped silently.
//! - **The provider tests ask for `ADMIN` by the name `admin`,** which only
//!   `has_role` takes, and cross-check it with `set_name`, which is
//!   `ADMIN`-gated, standing in for the reference's
//!   `hasRole(DEFAULT_ADMIN_ROLE, ..)`.
//! - **The two `testCannotNonAdmin...` provider tests build against the real
//!   `p55-adapter` + `permission55` stack.** `MockRoleProvider` enforces
//!   nothing, so porting against it would prove nothing; the reference's own
//!   comment on both (`/* Already tested by OpenZeppelin library */`) says the
//!   same in Solidity terms. `permission55::mint`/`burn` require the caller be
//!   a registered minter/burner and reject with `NotMinter`/`NotBurner`
//!   otherwise, independently of Soroban's mocked-auth machinery.

#![allow(unused_imports)]

use soroban_sdk::{
    testutils::Ledger as _, Address, Env, Map, MuxedAddress, String, Symbol, TryFromVal, Val,
};

use cmtat_token::Error;
use cmtat_types::roles;

use crate::common::{last_event, topic_symbol, TestEnv};

/// `hasRole(DEFAULT_ADMIN_ROLE, ..)`, by the name `admin` and by what only
/// `ADMIN` confers (`set_name` is `ADMIN`-gated). A non-admin is refused with
/// `Unauthorised` specifically, not with just any error.
fn can_act_as_admin(env: &TestEnv, who: &Address) -> bool {
    let name = String::from_str(&env.env, "Renamed");
    let by_name = env.token.has_role(who, &Symbol::new(&env.env, "admin")).is_some();
    let by_call = match env.token.try_set_name(who, &name) {
        Ok(_) => true,
        Err(e) => {
            assert!(matches!(e, Ok(Error::Unauthorised)), "refused with {e:?}");
            false
        }
    };
    assert_eq!(by_name, by_call, "has_role(admin) and the ADMIN-gated call disagree");
    by_name
}

/// The `caller` a `role_granted` / `role_revoked` event carries as data.
fn event_caller(env: &Env, data: &Val) -> Address {
    let map = Map::<Symbol, Val>::try_from_val(env, data).expect("map-form event data");
    Address::try_from_val(env, &map.get(Symbol::new(env, "caller")).unwrap()).unwrap()
}

/// Ports `testAdminCanTransmitAdminship`, against a role provider.
///
/// Reference: admin grants `DEFAULT_ADMIN_ROLE` to `address1`, checks
/// `hasRole`, renounces its own `DEFAULT_ADMIN_ROLE`, checks `hasRole` is now
/// false, then has `address1` mint — proving the new admin actually holds the
/// power, not just the flag.
#[test]
fn test_admin_can_transmit_adminship() {
    let env = TestEnv::builder().with_role_provider().build();

    // Arrange: env.owner starts holding ADMIN, playing the reference's
    // already-admin `this.admin` (granted once at the reference's
    // deployment).
    env.grant_role(&env.owner, roles::ADMIN);
    assert!(can_act_as_admin(&env, &env.owner));

    // Act: admin transmits adminship to address1.
    env.grant_role(&env.alice, roles::ADMIN);
    assert!(can_act_as_admin(&env, &env.alice));

    // Act: admin renounces its own admin role.
    env.revoke_role(&env.owner, roles::ADMIN);
    assert!(!can_act_as_admin(&env, &env.owner));

    // New admin can mint. No separate MINTER grant: ADMIN holds every role,
    // exactly as the reference's own admin-superset does.
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.alice);
    assert_eq!(env.token.balance(&env.alice), 100);
}

/// Ports `testAdminCanGrantRole`, against a role provider.
///
/// Reference: admin grants `PAUSER_ROLE` to `address1`, checks `hasRole`, and
/// asserts a `RoleGranted` event — the event is the provider's (see header),
/// so only the `hasRole` half ports here; the event is asserted by
/// [`test_admin_can_grant_role_on_the_token`].
#[test]
fn test_admin_can_grant_role() {
    let env = TestEnv::builder().with_role_provider().build();
    assert!(!env.holds_role(&env.alice, roles::PAUSER));

    env.grant_role(&env.alice, roles::PAUSER);

    assert!(env.holds_role(&env.alice, roles::PAUSER));
}

/// Ports `testAdminCanRevokeRole`, against a role provider.
///
/// Reference: arranges `address1` holding `PAUSER_ROLE`, revokes it, checks
/// `hasRole` is now false, and asserts a `RoleRevoked` event — again the
/// provider's, not the token's (see header).
#[test]
fn test_admin_can_revoke_role() {
    let env = TestEnv::builder().with_role_provider().build();
    env.grant_role(&env.alice, roles::PAUSER);
    assert!(env.holds_role(&env.alice, roles::PAUSER));

    env.revoke_role(&env.alice, roles::PAUSER);

    assert!(!env.holds_role(&env.alice, roles::PAUSER));
}

// ---------------------------------------------------------------------------
// The two negative tests build against the real `permission55` stack — see
// the header's "Where this port differs from the reference" section for why
// `MockRoleProvider` cannot stand in here.
// ---------------------------------------------------------------------------

/// A second binding to the same fixture `permission55.wasm`
/// (`fixtures/README.md`), purely to name its `Error` variants.
/// `tests/common/mod.rs`'s own import is a private `mod`, so this file cannot
/// reach `common::permission55::Error` through it — this points a fresh
/// client at the identical contract address `TestEnv` already deployed, the
/// same technique `contracts/p55-adapter/src/test.rs` uses for the same
/// reason ("duplicated here ... purely to compute the ids").
mod permission55 {
    soroban_sdk::contractimport!(
        file = "../../fixtures/permission55.wasm",
        sha256 = "94d2e132de909dcd4e78d3d944126eb5ec21e0166955eebf0845370f54db8614",
    );
}

/// Matches `permission55::permission_roles::ROLE_ID_STRIDE`, duplicated for
/// the same reason `tests/common/mod.rs` and `p55-adapter/src/test.rs`
/// duplicate it: to compute the composite role id directly, bypassing
/// `TestEnv::grant_role`'s authorised operator — bypassing it is the point of
/// both tests below.
const STRIDE: u64 = 1000;

/// Ports `testCannotNonAdminGrantRole`, against a role provider.
///
/// Reference: `address2`, holding no role, calls `grantRole` and reverts with
/// `AccessControlUnauthorizedAccount`; `hasRole` is unaffected. Marked in the
/// reference itself as "Already tested by OpenZeppelin library" — ours is the
/// equivalent statement about `permission55`: `env.outsider` is not a
/// registered minter, so `permission55::mint` — the operation
/// `TestEnv::grant_role` performs on this stack — rejects with `NotMinter`
/// before the token ever observes a change.
#[test]
fn test_cannot_non_admin_grant_role() {
    let env = TestEnv::builder().with_p55_stack().build();
    let p55 = env.p55.as_ref().expect("built with .with_p55_stack()");
    let role_id = p55.adapter.permission_set_id() * STRIDE + roles::PAUSER;
    let client = permission55::Client::new(&env.env, &p55.permission55.address);

    assert!(!env.holds_role(&env.alice, roles::PAUSER));

    assert_eq!(
        client.try_mint(&env.outsider, &env.alice, &role_id),
        Err(Ok(permission55::Error::NotMinter))
    );

    assert!(!env.holds_role(&env.alice, roles::PAUSER));
}

/// Ports `testCannotNonAdminRevokeRole`, against a role provider.
///
/// Reference: arranges `address1` holding `PAUSER_ROLE`, then `address2`
/// calls `revokeRole` and reverts with `AccessControlUnauthorizedAccount`;
/// `hasRole` still holds. Same substitution as
/// [`test_cannot_non_admin_grant_role`]: `env.outsider` is not a registered
/// burner, so `permission55::burn` rejects with `NotBurner`.
#[test]
fn test_cannot_non_admin_revoke_role() {
    let env = TestEnv::builder().with_p55_stack().build();
    let p55 = env.p55.as_ref().expect("built with .with_p55_stack()");
    let role_id = p55.adapter.permission_set_id() * STRIDE + roles::PAUSER;
    let client = permission55::Client::new(&env.env, &p55.permission55.address);

    // Arrange, through the authorised operator.
    env.grant_role(&env.alice, roles::PAUSER);
    assert!(env.holds_role(&env.alice, roles::PAUSER));

    assert_eq!(
        client.try_burn(&env.outsider, &env.alice, &role_id),
        Err(Ok(permission55::Error::NotBurner))
    );

    assert!(env.holds_role(&env.alice, roles::PAUSER));
}

// ---------------------------------------------------------------------------
// The same five, on the token's own interface — no role provider
// ---------------------------------------------------------------------------

/// Ports `testAdminCanTransmitAdminship`, on the token.
///
/// Reference: the admin grants `DEFAULT_ADMIN_ROLE` to `address1`, renounces
/// its own, then has `address1` mint. Here the handover is the two-step offer
/// and acceptance, and the events are the offer's and the acceptance's.
#[test]
fn test_admin_can_transmit_adminship_on_the_token() {
    let env = TestEnv::default();
    let live_until = env.env.ledger().sequence() + 100;

    env.token.transfer_admin_role(&env.alice, &live_until);
    let (topics, data) = last_event(&env.env);
    assert_eq!(
        topic_symbol(&env.env, &topics, 0),
        Symbol::new(&env.env, "admin_transfer_initiated")
    );
    assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.owner);
    let map = Map::<Symbol, Val>::try_from_val(&env.env, &data).unwrap();
    assert_eq!(
        Address::try_from_val(&env.env, &map.get(Symbol::new(&env.env, "new_admin")).unwrap())
            .unwrap(),
        env.alice
    );
    assert_eq!(
        u32::try_from_val(&env.env, &map.get(Symbol::new(&env.env, "live_until_ledger")).unwrap())
            .unwrap(),
        live_until
    );

    // Until accepted, the offerer is still the admin.
    assert_eq!(env.token.get_admin(), Some(env.owner.clone()));

    env.token.accept_admin_transfer();
    let (topics, data) = last_event(&env.env);
    assert_eq!(
        topic_symbol(&env.env, &topics, 0),
        Symbol::new(&env.env, "admin_transfer_completed")
    );
    assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.alice);
    let map = Map::<Symbol, Val>::try_from_val(&env.env, &data).unwrap();
    assert_eq!(
        Address::try_from_val(&env.env, &map.get(Symbol::new(&env.env, "previous_admin")).unwrap())
            .unwrap(),
        env.owner
    );

    // The old admin holds nothing; the new one holds everything.
    assert_eq!(env.token.get_admin(), Some(env.alice.clone()));
    assert!(!env.holds_role(&env.owner, roles::MINTER));
    assert!(env.holds_role(&env.alice, roles::MINTER));

    // New admin can mint.
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.alice);
    assert_eq!(env.token.balance(&env.alice), 100);
}

/// Ports `testAdminCanGrantRole`, on the token.
///
/// Reference: admin grants `PAUSER_ROLE` to `address1`, checks `hasRole`, and
/// asserts `RoleGranted(PAUSER_ROLE, address1, admin)`.
#[test]
fn test_admin_can_grant_role_on_the_token() {
    let env = TestEnv::default();
    let pauser = env.role_name(roles::PAUSER);
    assert!(!env.holds_role(&env.alice, roles::PAUSER));

    env.token.grant_role(&env.alice, &pauser, &env.owner);

    let (topics, data) = last_event(&env.env);
    assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "role_granted"));
    assert_eq!(topic_symbol(&env.env, &topics, 1), pauser);
    assert_eq!(Address::try_from_val(&env.env, &topics.get(2).unwrap()).unwrap(), env.alice);
    assert_eq!(event_caller(&env.env, &data), env.owner);
    assert!(env.holds_role(&env.alice, roles::PAUSER));
}

/// Ports `testAdminCanRevokeRole`, on the token.
///
/// Reference: arranges `address1` holding `PAUSER_ROLE`, revokes it, checks
/// `hasRole` is false, and asserts `RoleRevoked(PAUSER_ROLE, address1, admin)`.
#[test]
fn test_admin_can_revoke_role_on_the_token() {
    let env = TestEnv::default();
    let pauser = env.role_name(roles::PAUSER);
    env.token.grant_role(&env.alice, &pauser, &env.owner);
    assert!(env.holds_role(&env.alice, roles::PAUSER));

    env.token.revoke_role(&env.alice, &pauser, &env.owner);

    let (topics, data) = last_event(&env.env);
    assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "role_revoked"));
    assert_eq!(topic_symbol(&env.env, &topics, 1), pauser);
    assert_eq!(Address::try_from_val(&env.env, &topics.get(2).unwrap()).unwrap(), env.alice);
    assert_eq!(event_caller(&env.env, &data), env.owner);
    assert!(!env.holds_role(&env.alice, roles::PAUSER));
}

/// Ports `testCannotNonAdminGrantRole`, on the token.
///
/// Reference: `address2`, holding no role, calls `grantRole` and reverts with
/// `AccessControlUnauthorizedAccount`; `hasRole` is unaffected.
#[test]
fn test_cannot_non_admin_grant_role_on_the_token() {
    let env = TestEnv::default();
    let pauser = env.role_name(roles::PAUSER);
    assert!(!env.holds_role(&env.alice, roles::PAUSER));

    assert_eq!(
        env.token.try_grant_role(&env.alice, &pauser, &env.outsider),
        Err(Ok(Error::Unauthorised))
    );

    assert!(!env.holds_role(&env.alice, roles::PAUSER));
}

/// Ports `testCannotNonAdminRevokeRole`, on the token.
///
/// Reference: arranges `address1` holding `PAUSER_ROLE`, then `address2`
/// calls `revokeRole` and reverts with `AccessControlUnauthorizedAccount`;
/// `hasRole` still holds.
#[test]
fn test_cannot_non_admin_revoke_role_on_the_token() {
    let env = TestEnv::default();
    let pauser = env.role_name(roles::PAUSER);
    env.token.grant_role(&env.alice, &pauser, &env.owner);
    assert!(env.holds_role(&env.alice, roles::PAUSER));

    assert_eq!(
        env.token.try_revoke_role(&env.alice, &pauser, &env.outsider),
        Err(Ok(Error::Unauthorised))
    );

    assert!(env.holds_role(&env.alice, roles::PAUSER));
}
