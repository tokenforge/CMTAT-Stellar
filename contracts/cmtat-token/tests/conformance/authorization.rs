//! Authorization module — optional. Spec §3.2.3, items 24-26.
//!
//! > "Rationale: Issuers may wish to implement a role-based access control to
//! > the token functionalities, rather than distinguish only between issuer and
//! > user."
//!
//! The rationale is worth reading carefully, because it sets the shape of the
//! whole authorisation design: the spec's *base* model is binary — issuer or
//! user — and role granularity is what this optional module adds. That is why
//! the token has a built-in admin and treats the role provider as optional:
//! with the module absent, the binary model must still work.
//!
//! Items 24-26 are answered by the token's own interface with no provider
//! (`grant_role`, `revoke_role`, `has_role`), and by the deployment with one:
//! roles then resolve through `p55-adapter` to `permission55`. Every privileged
//! action needs coverage on **both** paths — with a provider and without — and
//! each item below has both.

#![allow(unused_imports)]

use soroban_sdk::{testutils::Address as _, Address};

use cmtat_types::roles;

use crate::common::TestEnv;

// ===========================================================================
// Item 24 — Grant role
// ===========================================================================
// "Grant a role to a given account."
//
// With no provider, granting and revoking are the token's own `grant_role` and
// `revoke_role`; the `*_with_no_provider` tests below go through that
// interface. With one, they happen on `permission55`, where the role
// assignments live. The `p55` tests exercise the real stack —
// `permission55` (from the committed fixture) plus `p55-adapter` plus the
// token — because that is the only way to prove the three contracts agree
// about what a role is: a `MockRoleProvider` would agree with whatever
// composite id the adapter computes and prove nothing about the arithmetic
// connecting them.

#[test]
fn item_24_a_granted_role_is_reported_as_held() {
    let env = TestEnv::builder().with_p55_stack().build();
    let operator = Address::generate(&env.env);

    env.grant_role(&operator, roles::MINTER);

    assert!(env.holds_role(&operator, roles::MINTER));
}

/// A role is only meaningful if it confers the capability it names.
#[test]
fn item_24_a_granted_role_confers_its_capability() {
    let env = TestEnv::builder().with_p55_stack().build();
    let minter = Address::generate(&env.env);
    let alice = Address::generate(&env.env);
    let to: soroban_sdk::MuxedAddress = alice.clone().into();

    env.grant_role(&minter, roles::MINTER);

    env.token.mint(&to, &100, &minter);
    assert_eq!(env.token.balance(&alice), 100);
}

/// "to a **given** account" — the grant is per-account and does not leak.
#[test]
fn item_24_granting_a_role_does_not_affect_other_accounts() {
    let env = TestEnv::builder().with_p55_stack().build();
    let minter = Address::generate(&env.env);
    let bystander = Address::generate(&env.env);

    env.grant_role(&minter, roles::MINTER);

    assert!(env.holds_role(&minter, roles::MINTER));
    assert!(!env.holds_role(&bystander, roles::MINTER));
}

/// With no provider the token's own interface grants: the admin names the
/// account and the role.
#[test]
fn item_24_a_granted_role_is_reported_as_held_with_no_provider() {
    let env = TestEnv::default();
    assert!(env.token.role_provider().is_none());
    let operator = Address::generate(&env.env);

    env.token.grant_role(&operator, &env.role_name(roles::MINTER), &env.owner);

    assert!(env.holds_role(&operator, roles::MINTER));
}

#[test]
fn item_24_a_role_granted_with_no_provider_confers_its_capability() {
    let env = TestEnv::default();
    let minter = Address::generate(&env.env);
    let alice = Address::generate(&env.env);
    let to: soroban_sdk::MuxedAddress = alice.clone().into();

    env.token.grant_role(&minter, &env.role_name(roles::MINTER), &env.owner);

    env.token.mint(&to, &100, &minter);
    assert_eq!(env.token.balance(&alice), 100);
}

/// "to a **given** account" — the grant is per-account and does not leak.
#[test]
fn item_24_granting_a_role_with_no_provider_does_not_affect_other_accounts() {
    let env = TestEnv::default();
    let minter = Address::generate(&env.env);
    let bystander = Address::generate(&env.env);

    env.token.grant_role(&minter, &env.role_name(roles::MINTER), &env.owner);

    assert!(env.holds_role(&minter, roles::MINTER));
    assert!(!env.holds_role(&bystander, roles::MINTER));
    // Nor does it spread to the grantee's other roles.
    assert!(!env.holds_role(&minter, roles::PAUSER));
}

// ===========================================================================
// Item 25 — Revoke role
// ===========================================================================
// "Revoke a role from the given account."

#[test]
fn item_25_a_revoked_role_is_no_longer_reported_as_held() {
    let env = TestEnv::builder().with_p55_stack().build();
    let operator = Address::generate(&env.env);

    env.grant_role(&operator, roles::MINTER);
    assert!(env.holds_role(&operator, roles::MINTER));

    env.revoke_role(&operator, roles::MINTER);
    assert!(!env.holds_role(&operator, roles::MINTER));
}

#[test]
fn item_25_a_revoked_role_no_longer_confers_its_capability() {
    let env = TestEnv::builder().with_p55_stack().build();
    let minter = Address::generate(&env.env);
    let alice = Address::generate(&env.env);
    let to: soroban_sdk::MuxedAddress = alice.clone().into();

    env.grant_role(&minter, roles::MINTER);
    env.token.mint(&to, &100, &minter);
    assert_eq!(env.token.balance(&alice), 100);

    env.revoke_role(&minter, roles::MINTER);
    assert_eq!(env.token.try_mint(&to, &50, &minter), Err(Ok(cmtat_token::Error::Unauthorised)));
    assert_eq!(env.token.balance(&alice), 100);
}

#[test]
fn item_25_a_revoked_role_is_no_longer_reported_as_held_with_no_provider() {
    let env = TestEnv::default();
    let operator = Address::generate(&env.env);

    env.token.grant_role(&operator, &env.role_name(roles::MINTER), &env.owner);
    assert!(env.holds_role(&operator, roles::MINTER));

    env.token.revoke_role(&operator, &env.role_name(roles::MINTER), &env.owner);
    assert!(!env.holds_role(&operator, roles::MINTER));
}

#[test]
fn item_25_a_role_revoked_with_no_provider_no_longer_confers_its_capability() {
    let env = TestEnv::default();
    let minter = Address::generate(&env.env);
    let alice = Address::generate(&env.env);
    let to: soroban_sdk::MuxedAddress = alice.clone().into();

    env.token.grant_role(&minter, &env.role_name(roles::MINTER), &env.owner);
    env.token.mint(&to, &100, &minter);

    env.token.revoke_role(&minter, &env.role_name(roles::MINTER), &env.owner);
    assert_eq!(env.token.try_mint(&to, &50, &minter), Err(Ok(cmtat_token::Error::Unauthorised)));
    assert_eq!(env.token.balance(&alice), 100);
}

// ===========================================================================
// Item 26 — Role attribution
// ===========================================================================
// "Know whether a given account has a given role."

#[test]
fn item_26_role_attribution_is_readable() {
    let env = TestEnv::builder().with_role_provider().build();
    let operator = Address::generate(&env.env);
    env.grant_role(&operator, roles::MINTER);
    assert!(env.holds_role(&operator, roles::MINTER));
}

#[test]
fn item_26_role_attribution_is_false_for_a_role_never_granted() {
    let env = TestEnv::builder().with_role_provider().build();
    let operator = Address::generate(&env.env);
    env.grant_role(&operator, roles::MINTER);
    // Granted one role, asked about another: the answer is per-role, and a
    // grant does not leak across roles.
    assert!(!env.holds_role(&operator, roles::PAUSER));
    // And an account granted nothing holds nothing.
    assert!(!env.holds_role(&env.outsider, roles::MINTER));
}

/// No role, no relationship to the token. Built without mocked auths, matching
/// the other permissionless reads: were `has_role` ever to require
/// `require_auth`, this would fail on the missing auth entry rather than
/// returning a value.
///
/// ⚠ The public read is **not** justified by *"any person may know"*. That
/// phrase appears four times in the spec — for
/// items 1, 8, 10 and 11 — but **not for item 26**, whose entire text is
/// *"Role attribution: Know whether a given account has a given role."* Item 26
/// also carries the Issuer icon, not the User one. The public read is the
/// right call, for a reason the spec does not supply and we must: Soroban
/// contract data is readable by anyone over RPC, so an access-restricted view
/// would restrict nothing. Recorded in `docs/conformance.md`'s readings table.
#[test]
fn item_26_role_attribution_is_readable_by_anyone() {
    let env = TestEnv::builder().with_role_provider().without_mocked_auths().build();
    assert!(!env.holds_role(&env.outsider, roles::MINTER));
}

/// With no provider configured the token answers from its own assignments.
/// The admin is the constructor's `owner` and holds **every** role
/// without a grant of its own — the same admin-holds-everything semantic the
/// provider path gets from `AccessControlModule.sol`. The two configurations
/// differ in where assignments are stored, not in what the question means.
/// `ADMIN` is asked by the name `admin`, which only `has_role` takes.
#[test]
fn item_26_role_attribution_answers_with_no_provider_configured() {
    let env = TestEnv::default();
    assert!(env.token.role_provider().is_none());

    let admin = soroban_sdk::Symbol::new(&env.env, "admin");

    assert!(env.holds_role(&env.owner, roles::MINTER));
    assert!(env.holds_role(&env.owner, roles::PAUSER));
    assert!(env.token.has_role(&env.owner, &admin).is_some());
    assert_eq!(env.token.get_admin(), Some(env.owner.clone()));

    assert!(!env.holds_role(&env.outsider, roles::MINTER));
    assert!(env.token.has_role(&env.outsider, &admin).is_none());
}

/// The grant, not the admin's standing, is what an operator holds: a granted
/// role is reported for that role alone.
#[test]
fn item_26_role_attribution_with_no_provider_is_per_role() {
    let env = TestEnv::default();
    let operator = Address::generate(&env.env);
    env.token.grant_role(&operator, &env.role_name(roles::MINTER), &env.owner);

    assert!(env.holds_role(&operator, roles::MINTER));
    assert!(!env.holds_role(&operator, roles::PAUSER));
    assert!(!env.holds_role(&env.outsider, roles::MINTER));
}

/// The reference's `AccessControlModule.hasRole` returns true for every role
/// when the account holds `DEFAULT_ADMIN_ROLE`, and CMTA's criteria state it at
/// ID 31. Item 26 asks what roles an account has, so the answer has to reflect
/// that rule rather than only the literal grants.
#[test]
fn item_26_an_admin_is_reported_as_holding_every_role() {
    let env = TestEnv::builder().with_role_provider().build();
    let admin = Address::generate(&env.env);
    env.grant_role(&admin, roles::ADMIN);

    let admin_name = soroban_sdk::Symbol::new(&env.env, "admin");
    assert!(env.token.has_role(&admin, &admin_name).is_some());
    // And through what only `ADMIN` confers: `set_name` is `ADMIN`-gated.
    let name = soroban_sdk::String::from_str(&env.env, "Renamed");
    env.token.set_name(&admin, &name);
    assert!(env.holds_role(&admin, roles::MINTER));
    assert!(env.holds_role(&admin, roles::FORCED_TRANSFER));

    // One way only: holding another role does not confer admin.
    let minter = Address::generate(&env.env);
    env.grant_role(&minter, roles::MINTER);
    assert!(env.token.has_role(&minter, &admin_name).is_none());
    assert_eq!(env.token.try_set_name(&minter, &name), Err(Ok(cmtat_token::Error::Unauthorised)));
}
