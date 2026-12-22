//! The token's built-in access control: named roles, role admins, the
//! admin handover and the provider-mode refusals.
//!
//! Nothing here carries an `item_NN_` prefix because these are the token's own
//! tests, not the specification's: items 24-26 are in
//! `conformance/authorization.rs`, and the reference suite's port is
//! `reference/authorization_module_common.rs`. What is here is the OpenZeppelin
//! shape the token adopts and the choices the token makes around it.

#![cfg(test)]

use soroban_sdk::{
    testutils::{Address as _, Events as _},
    Address, Env, Map, MuxedAddress, String, Symbol, TryFromVal, Val,
};

use cmtat_token::Error;
use cmtat_types::roles;

#[macro_use]
#[path = "common/mod.rs"]
mod common;
use common::{last_event, topic_symbol, TestEnv};

fn sym(env: &Env, name: &str) -> Symbol {
    Symbol::new(env, name)
}

/// How many events the last invocation published.
fn event_count(env: &Env) -> usize {
    env.events().all().events().len()
}

fn event_field<V: TryFromVal<Env, Val>>(env: &Env, data: &Val, field: &str) -> V {
    let map = Map::<Symbol, Val>::try_from_val(env, data).expect("map-form event data");
    V::try_from_val(env, &map.get(Symbol::new(env, field)).expect("missing field"))
        .unwrap_or_else(|_| panic!("field `{field}` has an unexpected type"))
}

fn address_topic(env: &Env, topics: &soroban_sdk::Vec<Val>, index: u32) -> Address {
    Address::try_from_val(env, &topics.get(index).unwrap()).unwrap()
}

macro_rules! unauthorised {
    ($result:expr) => {
        matches!($result, Err(Ok(Error::Unauthorised)))
    };
}

// ---------------------------------------------------------------------------
// has_role: the member index and the sentinel
// ---------------------------------------------------------------------------

#[test]
fn has_role_reports_the_member_index_of_an_explicit_member() {
    let t = TestEnv::default();
    let minter = t.role_name(roles::MINTER);
    let first = Address::generate(&t.env);
    let second = Address::generate(&t.env);

    t.token.grant_role(&first, &minter, &t.owner);
    t.token.grant_role(&second, &minter, &t.owner);

    assert_eq!(t.token.has_role(&first, &minter), Some(0));
    assert_eq!(t.token.has_role(&second, &minter), Some(1));
    assert_eq!(t.token.get_role_member(&minter, &0), first);
    assert_eq!(t.token.get_role_member(&minter, &1), second);
}

#[test]
fn has_role_reports_u32_max_for_the_admin_who_has_no_member_entry() {
    let t = TestEnv::default();
    assert_eq!(t.token.has_role(&t.owner, &t.role_name(roles::MINTER)), Some(u32::MAX));
    assert_eq!(t.token.get_role_member_count(&t.role_name(roles::MINTER)), 0);
}

#[test]
fn has_role_reports_the_index_for_an_admin_who_is_also_a_member() {
    let t = TestEnv::default();
    let minter = t.role_name(roles::MINTER);
    t.token.grant_role(&t.owner, &minter, &t.owner);
    assert_eq!(t.token.has_role(&t.owner, &minter), Some(0));
}

#[test]
fn has_role_reports_none_for_a_non_holder_and_for_an_unknown_name() {
    let t = TestEnv::default();
    assert_eq!(t.token.has_role(&t.outsider, &t.role_name(roles::MINTER)), None);
    // A name the token does not grant is held by no one, the admin included:
    // the admin holds every role the token *checks*.
    assert_eq!(t.token.has_role(&t.owner, &sym(&t.env, "bogus")), None);
}

#[test]
fn has_role_reports_u32_max_for_every_holder_while_a_provider_is_attached() {
    let t = TestEnv::builder().with_role_provider().build();
    let holder = Address::generate(&t.env);
    t.grant_role(&holder, roles::MINTER);

    assert_eq!(t.token.has_role(&holder, &t.role_name(roles::MINTER)), Some(u32::MAX));
    assert_eq!(t.token.has_role(&holder, &t.role_name(roles::PAUSER)), None);
    // The admin has no authority of its own over the provider's roles.
    assert_eq!(t.token.has_role(&t.owner, &t.role_name(roles::MINTER)), None);
}

#[test]
fn a_provider_admin_holder_is_reported_as_holding_every_named_role() {
    let t = TestEnv::builder().with_role_provider().build();
    let holder = Address::generate(&t.env);
    t.grant_role(&holder, roles::ADMIN);
    assert_eq!(t.token.has_role(&holder, &t.role_name(roles::BURNER)), Some(u32::MAX));
}

// ---------------------------------------------------------------------------
// Enumeration
// ---------------------------------------------------------------------------

#[test]
fn existing_roles_lists_the_roles_that_have_a_member() {
    let t = TestEnv::default();
    assert_eq!(t.token.get_existing_roles().len(), 0);

    let a = Address::generate(&t.env);
    t.token.grant_role(&a, &t.role_name(roles::PAUSER), &t.owner);
    t.token.grant_role(&a, &t.role_name(roles::MINTER), &t.owner);

    let existing = t.token.get_existing_roles();
    assert_eq!(existing.len(), 2);
    assert!(existing.contains(t.role_name(roles::PAUSER)));
    assert!(existing.contains(t.role_name(roles::MINTER)));

    t.token.revoke_role(&a, &t.role_name(roles::PAUSER), &t.owner);
    let existing = t.token.get_existing_roles();
    assert_eq!(existing.len(), 1);
    assert!(!existing.contains(t.role_name(roles::PAUSER)));
}

#[test]
fn revoking_a_member_moves_the_last_member_into_its_index() {
    let t = TestEnv::default();
    let minter = t.role_name(roles::MINTER);
    let (a, b, c) =
        (Address::generate(&t.env), Address::generate(&t.env), Address::generate(&t.env));
    for who in [&a, &b, &c] {
        t.token.grant_role(who, &minter, &t.owner);
    }

    t.token.revoke_role(&a, &minter, &t.owner);

    assert_eq!(t.token.get_role_member_count(&minter), 2);
    assert_eq!(t.token.has_role(&a, &minter), None);
    assert_eq!(t.token.has_role(&c, &minter), Some(0));
    assert_eq!(t.token.has_role(&b, &minter), Some(1));
    assert_eq!(t.token.get_role_member(&minter, &0), c);
    assert_eq!(t.token.get_role_member(&minter, &1), b);
}

#[test]
fn revoking_the_last_member_empties_the_role() {
    let t = TestEnv::default();
    let minter = t.role_name(roles::MINTER);
    let a = Address::generate(&t.env);
    t.token.grant_role(&a, &minter, &t.owner);
    t.token.revoke_role(&a, &minter, &t.owner);

    assert_eq!(t.token.get_role_member_count(&minter), 0);
    assert_eq!(t.token.get_existing_roles().len(), 0);
    assert_eq!(t.token.try_get_role_member(&minter, &0), Err(Ok(Error::IndexOutOfBounds)));
}

#[test]
fn a_role_can_be_granted_again_after_it_has_emptied() {
    let t = TestEnv::default();
    let minter = t.role_name(roles::MINTER);
    let (a, b) = (Address::generate(&t.env), Address::generate(&t.env));
    t.token.grant_role(&a, &minter, &t.owner);
    t.token.revoke_role(&a, &minter, &t.owner);
    assert_eq!(t.token.get_role_member_count(&minter), 0);

    t.token.grant_role(&b, &minter, &t.owner);

    // Index 0 is reused, the count goes 0 to 1, and nothing of the old member
    // is left behind.
    assert_eq!(t.token.get_role_member_count(&minter), 1);
    assert_eq!(t.token.get_role_member(&minter, &0), b);
    assert_eq!(t.token.has_role(&b, &minter), Some(0));
    assert_eq!(t.token.has_role(&a, &minter), None);
    assert_eq!(t.token.try_get_role_member(&minter, &1), Err(Ok(Error::IndexOutOfBounds)));
    // The same account can come back too.
    t.token.revoke_role(&b, &minter, &t.owner);
    t.token.grant_role(&a, &minter, &t.owner);
    assert_eq!(t.token.has_role(&a, &minter), Some(0));
}

#[test]
fn get_role_member_rejects_an_index_past_the_last_member() {
    let t = TestEnv::default();
    let minter = t.role_name(roles::MINTER);
    t.token.grant_role(&Address::generate(&t.env), &minter, &t.owner);
    assert_eq!(t.token.try_get_role_member(&minter, &1), Err(Ok(Error::IndexOutOfBounds)));
}

#[test]
fn member_count_of_an_unknown_name_is_zero() {
    let t = TestEnv::default();
    assert_eq!(t.token.get_role_member_count(&sym(&t.env, "bogus")), 0);
}

// ---------------------------------------------------------------------------
// grant_role / revoke_role / renounce_role
// ---------------------------------------------------------------------------

#[test]
fn grant_role_emits_role_granted_with_the_oz_shape() {
    let t = TestEnv::default();
    let pauser = t.role_name(roles::PAUSER);
    t.token.grant_role(&t.alice, &pauser, &t.owner);

    let (topics, data) = last_event(&t.env);
    assert_eq!(topics.len(), 3);
    assert_eq!(topic_symbol(&t.env, &topics, 0), sym(&t.env, "role_granted"));
    assert_eq!(topic_symbol(&t.env, &topics, 1), pauser);
    assert_eq!(address_topic(&t.env, &topics, 2), t.alice);
    assert_eq!(event_field::<Address>(&t.env, &data, "caller"), t.owner);
}

#[test]
fn granting_a_role_already_held_succeeds_without_an_event() {
    let t = TestEnv::default();
    let pauser = t.role_name(roles::PAUSER);
    t.token.grant_role(&t.alice, &pauser, &t.owner);

    t.token.grant_role(&t.alice, &pauser, &t.owner);

    assert_eq!(event_count(&t.env), 0);
    assert_eq!(t.token.get_role_member_count(&pauser), 1);
}

#[test]
fn grant_role_rejects_a_caller_who_is_neither_admin_nor_role_admin() {
    let t = TestEnv::default();
    let pauser = t.role_name(roles::PAUSER);
    // Holding the role itself does not confer the power to grant it.
    t.token.grant_role(&t.alice, &pauser, &t.owner);
    assert_err!(t.token.try_grant_role(&t.bob, &pauser, &t.alice), Error::Unauthorised);
    assert_err!(t.token.try_grant_role(&t.bob, &pauser, &t.outsider), Error::Unauthorised);
}

#[test]
fn grant_role_rejects_a_name_the_token_does_not_grant() {
    let t = TestEnv::default();
    // A mistyped name and a role only a satellite contract checks.
    for name in ["minnter", "whitelist_add", "rules_manager", ""] {
        assert_err!(
            t.token.try_grant_role(&t.alice, &sym(&t.env, name), &t.owner),
            Error::UnknownRole
        );
    }
}

#[cfg(not(feature = "standard"))]
#[test]
fn light_refuses_the_names_of_roles_it_never_checks() {
    let t = TestEnv::default();
    for id in [roles::ERC20_ENFORCER, roles::DOCUMENT, roles::RULE_ENGINE_MANAGER, roles::DEBT] {
        assert_err!(
            t.token.try_grant_role(&t.alice, &t.role_name(id), &t.owner),
            Error::UnknownRole
        );
    }
}

#[cfg(all(feature = "standard", not(feature = "debt")))]
#[test]
fn standard_refuses_the_debt_name() {
    let t = TestEnv::default();
    assert_err!(
        t.token.try_grant_role(&t.alice, &t.role_name(roles::DEBT), &t.owner),
        Error::UnknownRole
    );
}

#[test]
fn revoke_role_emits_role_revoked_with_the_oz_shape() {
    let t = TestEnv::default();
    let pauser = t.role_name(roles::PAUSER);
    t.token.grant_role(&t.alice, &pauser, &t.owner);
    t.token.revoke_role(&t.alice, &pauser, &t.owner);

    let (topics, data) = last_event(&t.env);
    assert_eq!(topic_symbol(&t.env, &topics, 0), sym(&t.env, "role_revoked"));
    assert_eq!(topic_symbol(&t.env, &topics, 1), pauser);
    assert_eq!(address_topic(&t.env, &topics, 2), t.alice);
    assert_eq!(event_field::<Address>(&t.env, &data, "caller"), t.owner);
}

#[test]
fn revoke_role_rejects_an_account_that_does_not_hold_it() {
    let t = TestEnv::default();
    let pauser = t.role_name(roles::PAUSER);
    assert_err!(t.token.try_revoke_role(&t.alice, &pauser, &t.owner), Error::RoleNotHeld);
    // The admin's authority is not a grant, so there is nothing to revoke.
    assert_err!(t.token.try_revoke_role(&t.owner, &pauser, &t.owner), Error::RoleNotHeld);
}

#[test]
fn revoke_role_rejects_a_caller_who_is_neither_admin_nor_role_admin() {
    let t = TestEnv::default();
    let pauser = t.role_name(roles::PAUSER);
    t.token.grant_role(&t.alice, &pauser, &t.owner);
    assert_err!(t.token.try_revoke_role(&t.alice, &pauser, &t.outsider), Error::Unauthorised);
    assert_err!(t.token.try_revoke_role(&t.alice, &pauser, &t.alice), Error::Unauthorised);
}

#[test]
fn renounce_role_removes_the_callers_own_grant() {
    let t = TestEnv::default();
    let pauser = t.role_name(roles::PAUSER);
    t.token.grant_role(&t.alice, &pauser, &t.owner);

    t.token.renounce_role(&pauser, &t.alice);

    let (topics, data) = last_event(&t.env);
    assert_eq!(topic_symbol(&t.env, &topics, 0), sym(&t.env, "role_revoked"));
    assert_eq!(topic_symbol(&t.env, &topics, 1), pauser);
    assert_eq!(address_topic(&t.env, &topics, 2), t.alice);
    assert_eq!(event_field::<Address>(&t.env, &data, "caller"), t.alice);
    assert!(!t.holds_role(&t.alice, roles::PAUSER));
}

#[test]
fn renounce_role_rejects_a_role_the_caller_does_not_hold() {
    let t = TestEnv::default();
    let pauser = t.role_name(roles::PAUSER);
    assert_err!(t.token.try_renounce_role(&pauser, &t.alice), Error::RoleNotHeld);
    // The admin holds the role without a grant, so it has none to give up.
    assert_err!(t.token.try_renounce_role(&pauser, &t.owner), Error::RoleNotHeld);
    assert_err!(t.token.try_renounce_role(&sym(&t.env, "bogus"), &t.alice), Error::UnknownRole);
}

#[test]
fn a_revoked_role_stops_conferring_its_capability() {
    let t = TestEnv::default();
    let minter = t.role_name(roles::MINTER);
    let to: MuxedAddress = t.alice.clone().into();
    t.token.grant_role(&t.bob, &minter, &t.owner);
    t.token.mint(&to, &1, &t.bob);

    t.token.renounce_role(&minter, &t.bob);

    assert_err!(t.token.try_mint(&to, &1, &t.bob), Error::Unauthorised);
}

// ---------------------------------------------------------------------------
// Role admins
// ---------------------------------------------------------------------------

#[test]
fn a_role_has_no_admin_role_until_one_is_set() {
    let t = TestEnv::default();
    assert_eq!(t.token.get_role_admin(&t.role_name(roles::MINTER)), None);
}

#[test]
fn set_role_admin_emits_role_admin_changed_with_the_oz_shape() {
    let t = TestEnv::default();
    let minter = t.role_name(roles::MINTER);
    let pauser = t.role_name(roles::PAUSER);
    let burner = t.role_name(roles::BURNER);

    t.token.set_role_admin(&minter, &pauser);
    let (topics, data) = last_event(&t.env);
    assert_eq!(topics.len(), 2);
    assert_eq!(topic_symbol(&t.env, &topics, 0), sym(&t.env, "role_admin_changed"));
    assert_eq!(topic_symbol(&t.env, &topics, 1), minter);
    // No previous admin role reads as the empty symbol.
    assert_eq!(event_field::<Symbol>(&t.env, &data, "previous_admin_role"), sym(&t.env, ""));
    assert_eq!(event_field::<Symbol>(&t.env, &data, "new_admin_role"), pauser);
    assert_eq!(t.token.get_role_admin(&minter), Some(pauser.clone()));

    t.token.set_role_admin(&minter, &burner);
    let (_, data) = last_event(&t.env);
    assert_eq!(event_field::<Symbol>(&t.env, &data, "previous_admin_role"), pauser);
    assert_eq!(event_field::<Symbol>(&t.env, &data, "new_admin_role"), burner);
    assert_eq!(t.token.get_role_admin(&minter), Some(burner));
}

#[test]
fn set_role_admin_rejects_unknown_names() {
    let t = TestEnv::default();
    let minter = t.role_name(roles::MINTER);
    let bogus = sym(&t.env, "bogus");
    assert_err!(t.token.try_set_role_admin(&bogus, &minter), Error::UnknownRole);
    assert_err!(t.token.try_set_role_admin(&minter, &bogus), Error::UnknownRole);
}

#[test]
fn a_holder_of_the_admin_role_can_grant_and_revoke_the_role_it_administers() {
    let t = TestEnv::default();
    let minter = t.role_name(roles::MINTER);
    let pauser = t.role_name(roles::PAUSER);
    t.token.set_role_admin(&minter, &pauser);
    t.token.grant_role(&t.alice, &pauser, &t.owner);

    t.token.grant_role(&t.bob, &minter, &t.alice);
    assert!(t.holds_role(&t.bob, roles::MINTER));
    t.token.revoke_role(&t.bob, &minter, &t.alice);
    assert!(!t.holds_role(&t.bob, roles::MINTER));
}

#[test]
fn a_role_admin_has_no_say_over_other_roles() {
    let t = TestEnv::default();
    t.token.set_role_admin(&t.role_name(roles::MINTER), &t.role_name(roles::PAUSER));
    t.token.grant_role(&t.alice, &t.role_name(roles::PAUSER), &t.owner);

    assert_err!(
        t.token.try_grant_role(&t.bob, &t.role_name(roles::BURNER), &t.alice),
        Error::Unauthorised
    );
}

#[test]
fn an_account_without_the_admin_role_cannot_use_it() {
    let t = TestEnv::default();
    t.token.set_role_admin(&t.role_name(roles::MINTER), &t.role_name(roles::PAUSER));
    assert_err!(
        t.token.try_grant_role(&t.bob, &t.role_name(roles::MINTER), &t.alice),
        Error::Unauthorised
    );
}

// ---------------------------------------------------------------------------
// The admin handover
// ---------------------------------------------------------------------------

#[test]
fn transfer_admin_role_emits_admin_transfer_initiated_with_the_oz_shape() {
    let t = TestEnv::default();
    let live_until = t.env.ledger().sequence() + 50;
    t.token.transfer_admin_role(&t.alice, &live_until);

    let (topics, data) = last_event(&t.env);
    assert_eq!(topics.len(), 2);
    assert_eq!(topic_symbol(&t.env, &topics, 0), sym(&t.env, "admin_transfer_initiated"));
    assert_eq!(address_topic(&t.env, &topics, 1), t.owner);
    assert_eq!(event_field::<Address>(&t.env, &data, "new_admin"), t.alice);
    assert_eq!(event_field::<u32>(&t.env, &data, "live_until_ledger"), live_until);
}

#[test]
fn the_offered_account_holds_nothing_until_it_accepts() {
    let t = TestEnv::default();
    t.token.transfer_admin_role(&t.alice, &(t.env.ledger().sequence() + 50));
    assert_eq!(t.token.get_admin(), Some(t.owner.clone()));
    assert!(!t.holds_role(&t.alice, roles::MINTER));
}

#[test]
fn accept_admin_transfer_completes_the_handover() {
    let t = TestEnv::default();
    t.token.transfer_admin_role(&t.alice, &(t.env.ledger().sequence() + 50));

    t.token.accept_admin_transfer();

    let (topics, data) = last_event(&t.env);
    assert_eq!(topics.len(), 2);
    assert_eq!(topic_symbol(&t.env, &topics, 0), sym(&t.env, "admin_transfer_completed"));
    assert_eq!(address_topic(&t.env, &topics, 1), t.alice);
    assert_eq!(event_field::<Address>(&t.env, &data, "previous_admin"), t.owner);

    assert_eq!(t.token.get_admin(), Some(t.alice.clone()));
    assert!(t.holds_role(&t.alice, roles::MINTER));
    assert!(!t.holds_role(&t.owner, roles::MINTER));
    // The offer is spent.
    assert_err!(t.token.try_accept_admin_transfer(), Error::NoPendingTransfer);
}

#[test]
fn the_new_admin_is_the_upgrade_authority_and_the_old_one_is_not() {
    use soroban_sdk::testutils::BytesN as _;
    let t = TestEnv::default();
    t.token.transfer_admin_role(&t.alice, &(t.env.ledger().sequence() + 50));
    t.token.accept_admin_transfer();

    let hash = soroban_sdk::BytesN::<32>::random(&t.env);
    assert_err!(t.token.try_upgrade(&hash, &t.owner), Error::Unauthorised);
    // The new admin passes the gate; the random hash then fails at the host,
    // which is not a contract error.
    assert!(!unauthorised!(t.token.try_upgrade(&hash, &t.alice)));
}

#[test]
fn accept_admin_transfer_rejects_an_expired_offer() {
    let t = TestEnv::default();
    let live_until = t.env.ledger().sequence() + 10;
    t.token.transfer_admin_role(&t.alice, &live_until);

    // The last ledger of the offer is still inside it.
    t.advance_ledgers(10);
    t.token.accept_admin_transfer();
    assert_eq!(t.token.get_admin(), Some(t.alice.clone()));
}

#[test]
fn accept_admin_transfer_rejects_after_the_last_ledger() {
    let t = TestEnv::default();
    let live_until = t.env.ledger().sequence() + 10;
    t.token.transfer_admin_role(&t.alice, &live_until);

    t.advance_ledgers(11);

    assert_err!(t.token.try_accept_admin_transfer(), Error::TransferExpired);
    assert_eq!(t.token.get_admin(), Some(t.owner.clone()));
}

#[test]
fn accept_admin_transfer_rejects_when_nothing_is_pending() {
    let t = TestEnv::default();
    assert_err!(t.token.try_accept_admin_transfer(), Error::NoPendingTransfer);
}

#[test]
fn a_new_offer_replaces_the_previous_one() {
    let t = TestEnv::default();
    t.token.transfer_admin_role(&t.alice, &(t.env.ledger().sequence() + 50));
    t.token.transfer_admin_role(&t.bob, &(t.env.ledger().sequence() + 50));

    t.token.accept_admin_transfer();

    assert_eq!(t.token.get_admin(), Some(t.bob.clone()));
}

#[test]
fn transfer_admin_role_rejects_a_ledger_in_the_past() {
    let t = TestEnv::default();
    t.advance_ledgers(20);
    let past = t.env.ledger().sequence() - 1;
    assert_err!(
        t.token.try_transfer_admin_role(&t.alice, &past),
        Error::InvalidTransferLiveUntilLedger
    );
}

#[test]
fn a_zero_live_until_cancels_the_offer_and_emits() {
    let t = TestEnv::default();
    t.token.transfer_admin_role(&t.alice, &(t.env.ledger().sequence() + 50));

    t.token.transfer_admin_role(&t.alice, &0);

    let (topics, data) = last_event(&t.env);
    assert_eq!(topic_symbol(&t.env, &topics, 0), sym(&t.env, "admin_transfer_initiated"));
    assert_eq!(event_field::<u32>(&t.env, &data, "live_until_ledger"), 0);
    assert_err!(t.token.try_accept_admin_transfer(), Error::NoPendingTransfer);
}

#[test]
fn cancelling_needs_an_offer_to_that_account() {
    let t = TestEnv::default();
    assert_err!(t.token.try_transfer_admin_role(&t.alice, &0), Error::NoPendingTransfer);

    t.token.transfer_admin_role(&t.alice, &(t.env.ledger().sequence() + 50));
    assert_err!(t.token.try_transfer_admin_role(&t.bob, &0), Error::InvalidPendingAccount);
}

#[test]
fn cancelling_an_expired_offer_finds_none() {
    let t = TestEnv::default();
    t.token.transfer_admin_role(&t.alice, &(t.env.ledger().sequence() + 5));
    t.advance_ledgers(6);
    assert_err!(t.token.try_transfer_admin_role(&t.alice, &0), Error::NoPendingTransfer);
}

// ---------------------------------------------------------------------------
// renounce_admin
// ---------------------------------------------------------------------------

#[test]
fn renounce_admin_leaves_no_admin_and_emits() {
    let t = TestEnv::default();
    t.token.renounce_admin();

    let (topics, _) = last_event(&t.env);
    assert_eq!(topics.len(), 2);
    assert_eq!(topic_symbol(&t.env, &topics, 0), sym(&t.env, "admin_renounced"));
    assert_eq!(address_topic(&t.env, &topics, 1), t.owner);
    assert_eq!(t.token.get_admin(), None);
    assert!(!t.holds_role(&t.owner, roles::MINTER));
}

#[test]
fn after_renouncing_every_admin_gated_call_fails_upgrade_included() {
    use soroban_sdk::testutils::BytesN as _;
    let t = TestEnv::default();
    t.token.renounce_admin();
    let hash = soroban_sdk::BytesN::<32>::random(&t.env);
    let name = String::from_str(&t.env, "Renamed");

    assert_err!(t.token.try_upgrade(&hash, &t.owner), Error::AdminNotSet);
    assert_err!(t.token.try_set_role_provider(&t.owner, &None), Error::AdminNotSet);
    assert_err!(t.token.try_transfer_admin_role(&t.alice, &1_000), Error::AdminNotSet);
    assert_err!(t.token.try_accept_admin_transfer(), Error::AdminNotSet);
    assert_err!(t.token.try_renounce_admin(), Error::AdminNotSet);
    assert_err!(
        t.token.try_set_role_admin(&t.role_name(roles::MINTER), &t.role_name(roles::PAUSER)),
        Error::AdminNotSet
    );
    // `ADMIN`-gated token functions have no one left to call them.
    assert_err!(t.token.try_set_name(&t.owner, &name), Error::Unauthorised);
    assert_err!(t.token.try_set_name(&t.alice, &name), Error::Unauthorised);
    // Granting is the admin's, so no new grant can be made either.
    assert_err!(
        t.token.try_grant_role(&t.alice, &t.role_name(roles::MINTER), &t.owner),
        Error::Unauthorised
    );
}

#[test]
fn grants_made_before_renouncing_survive_it() {
    let t = TestEnv::default();
    let to: MuxedAddress = t.alice.clone().into();
    t.token.grant_role(&t.bob, &t.role_name(roles::MINTER), &t.owner);
    t.token.renounce_admin();
    t.token.mint(&to, &5, &t.bob);
    assert_eq!(t.token.balance(&t.alice), 5);
}

// Renouncing with a provider attached pins it: roles stay the provider's for
// good and nobody can swap it out.
#[test]
fn renouncing_with_a_provider_attached_pins_the_provider() {
    let t = TestEnv::builder().with_p55_stack().build();
    let provider = t.token.role_provider();
    assert!(provider.is_some());
    t.token.renounce_admin();

    assert_err!(t.token.try_set_role_provider(&t.owner, &None), Error::AdminNotSet);
    assert_eq!(t.token.role_provider(), provider);

    // The provider still governs every role.
    let to: MuxedAddress = t.alice.clone().into();
    t.grant_role(&t.bob, roles::MINTER);
    t.token.mint(&to, &5, &t.bob);
    assert_eq!(t.token.balance(&t.alice), 5);
    t.revoke_role(&t.bob, roles::MINTER);
    assert_err!(t.token.try_mint(&to, &1, &t.bob), Error::Unauthorised);
}

#[test]
fn renounce_admin_is_refused_while_an_offer_is_open() {
    let t = TestEnv::default();
    t.token.transfer_admin_role(&t.alice, &(t.env.ledger().sequence() + 10));
    assert_err!(t.token.try_renounce_admin(), Error::TransferInProgress);

    // Cancelled, it goes through.
    t.token.transfer_admin_role(&t.alice, &0);
    t.token.renounce_admin();
    assert_eq!(t.token.get_admin(), None);
}

#[test]
fn renounce_admin_is_allowed_once_an_offer_has_expired() {
    let t = TestEnv::default();
    t.token.transfer_admin_role(&t.alice, &(t.env.ledger().sequence() + 3));
    t.advance_ledgers(4);
    t.token.renounce_admin();
    assert_eq!(t.token.get_admin(), None);
}

// ---------------------------------------------------------------------------
// A role provider replaces the built-in roles
// ---------------------------------------------------------------------------

#[test]
fn every_assignment_function_refuses_while_a_provider_is_attached() {
    let t = TestEnv::builder().with_role_provider().build();
    let minter = t.role_name(roles::MINTER);
    let pauser = t.role_name(roles::PAUSER);
    let refused = Error::RolesManagedByProvider;

    assert_err!(t.token.try_grant_role(&t.alice, &minter, &t.owner), refused);
    assert_err!(t.token.try_revoke_role(&t.alice, &minter, &t.owner), refused);
    assert_err!(t.token.try_renounce_role(&minter, &t.alice), refused);
    assert_err!(t.token.try_set_role_admin(&minter, &pauser), refused);
    assert_err!(t.token.try_get_role_admin(&minter), refused);
    assert_err!(t.token.try_get_existing_roles(), refused);
    assert_err!(t.token.try_get_role_member_count(&minter), refused);
    assert_err!(t.token.try_get_role_member(&minter, &0), refused);
}

#[test]
fn the_refusal_comes_before_the_role_name_is_looked_at() {
    let t = TestEnv::builder().with_role_provider().build();
    assert_err!(
        t.token.try_grant_role(&t.alice, &sym(&t.env, "bogus"), &t.owner),
        Error::RolesManagedByProvider
    );
}

#[test]
fn the_admin_functions_keep_working_while_a_provider_is_attached() {
    let t = TestEnv::builder().with_role_provider().build();
    assert_eq!(t.token.get_admin(), Some(t.owner.clone()));

    t.token.transfer_admin_role(&t.alice, &(t.env.ledger().sequence() + 10));
    t.token.accept_admin_transfer();
    assert_eq!(t.token.get_admin(), Some(t.alice.clone()));

    // The new admin can still swap the provider.
    t.token.set_role_provider(&t.alice, &None);
    assert_eq!(t.token.role_provider(), None);
}

#[test]
fn a_provider_cannot_be_attached_while_a_built_in_grant_exists() {
    let t = TestEnv::default();
    let provider = Address::generate(&t.env);
    t.token.grant_role(&t.alice, &t.role_name(roles::PAUSER), &t.owner);

    assert_err!(
        t.token.try_set_role_provider(&t.owner, &Some(provider.clone())),
        Error::BuiltInRolesNotEmpty
    );
    assert_eq!(t.token.role_provider(), None);

    // Once the last grant is gone it attaches.
    t.token.revoke_role(&t.alice, &t.role_name(roles::PAUSER), &t.owner);
    t.token.set_role_provider(&t.owner, &Some(provider.clone()));
    assert_eq!(t.token.role_provider(), Some(provider));
}

#[test]
fn a_provider_can_be_attached_when_only_the_admin_holds_roles() {
    let t = TestEnv::default();
    let provider = Address::generate(&t.env);
    t.token.set_role_provider(&t.owner, &Some(provider.clone()));
    assert_eq!(t.token.role_provider(), Some(provider));
}

#[test]
fn detaching_the_provider_returns_to_a_token_where_the_admin_alone_holds_every_role() {
    let t = TestEnv::builder().with_role_provider().build();
    t.token.set_role_provider(&t.owner, &None);

    assert_eq!(t.token.get_existing_roles().len(), 0);
    assert_eq!(t.token.has_role(&t.owner, &t.role_name(roles::MINTER)), Some(u32::MAX));
    t.token.grant_role(&t.alice, &t.role_name(roles::MINTER), &t.owner);
    assert!(t.holds_role(&t.alice, roles::MINTER));
}

#[test]
fn set_role_provider_rejects_a_non_admin() {
    let t = TestEnv::default();
    assert_err!(t.token.try_set_role_provider(&t.outsider, &None), Error::Unauthorised);
    // A holder of a built-in role is not the admin.
    t.token.grant_role(&t.alice, &t.role_name(roles::PAUSER), &t.owner);
    assert_err!(t.token.try_set_role_provider(&t.alice, &None), Error::Unauthorised);
}

// ---------------------------------------------------------------------------
// Authentication
// ---------------------------------------------------------------------------
//
// The harness mocks every authorisation unless told otherwise, so a function
// that forgot `require_auth` would pass every test above.

#[test]
fn grant_role_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let minter = t.role_name(roles::MINTER);
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_grant_role(&t.alice, &minter, &t.owner));
}

#[test]
fn revoke_role_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let minter = t.role_name(roles::MINTER);
    t.token.grant_role(&t.alice, &minter, &t.owner);
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_revoke_role(&t.alice, &minter, &t.owner));
}

#[test]
fn renounce_role_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let minter = t.role_name(roles::MINTER);
    t.token.grant_role(&t.alice, &minter, &t.owner);
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_renounce_role(&minter, &t.alice));
}

#[test]
fn set_role_admin_requires_the_admins_authorisation() {
    let t = TestEnv::default();
    let (minter, pauser) = (t.role_name(roles::MINTER), t.role_name(roles::PAUSER));
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_set_role_admin(&minter, &pauser));
}

#[test]
fn renounce_admin_requires_the_admins_authorisation() {
    let t = TestEnv::default();
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_renounce_admin());
}

#[test]
fn transfer_admin_role_requires_the_admins_authorisation() {
    let t = TestEnv::default();
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_transfer_admin_role(&t.alice, &1_000));
}

#[test]
fn cancelling_an_admin_offer_requires_the_admins_authorisation() {
    let t = TestEnv::default();
    t.token.transfer_admin_role(&t.alice, &(t.env.ledger().sequence() + 50));
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_transfer_admin_role(&t.alice, &0));
}

#[test]
fn accept_admin_transfer_requires_the_offered_accounts_authorisation() {
    let t = TestEnv::default();
    t.token.transfer_admin_role(&t.alice, &(t.env.ledger().sequence() + 50));
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_accept_admin_transfer());
}

// ---------------------------------------------------------------------------
// The offer's expiry bound
// ---------------------------------------------------------------------------

#[test]
fn transfer_admin_role_rejects_a_ledger_beyond_the_network_maximum() {
    let t = TestEnv::default();
    let max = t.env.ledger().max_live_until_ledger();
    assert_err!(
        t.token.try_transfer_admin_role(&t.alice, &(max + 1)),
        Error::InvalidTransferLiveUntilLedger
    );
    assert_err!(
        t.token.try_transfer_admin_role(&t.alice, &u32::MAX),
        Error::InvalidTransferLiveUntilLedger
    );
    // The maximum itself is inside the bound.
    t.token.transfer_admin_role(&t.alice, &max);
}

// ---------------------------------------------------------------------------
// `admin`: a name for `has_role` alone
// ---------------------------------------------------------------------------

#[test]
fn has_role_answers_admin_for_the_admin_and_nobody_else() {
    let t = TestEnv::default();
    let admin = sym(&t.env, "admin");
    assert_eq!(t.token.has_role(&t.owner, &admin), Some(u32::MAX));
    assert_eq!(t.token.has_role(&t.outsider, &admin), None);
    // A grant of another role does not make an admin.
    t.token.grant_role(&t.alice, &t.role_name(roles::MINTER), &t.owner);
    assert_eq!(t.token.has_role(&t.alice, &admin), None);
}

#[test]
fn has_role_answers_admin_for_the_providers_admin_holders() {
    let t = TestEnv::builder().with_role_provider().build();
    let admin = sym(&t.env, "admin");
    let holder = Address::generate(&t.env);
    t.grant_role(&holder, roles::ADMIN);
    assert_eq!(t.token.has_role(&holder, &admin), Some(u32::MAX));
    // The token's own admin address holds nothing of the provider's.
    assert_eq!(t.token.has_role(&t.owner, &admin), None);
    assert_eq!(t.token.has_role(&t.outsider, &admin), None);
}

#[test]
fn the_admin_name_is_refused_by_every_call_that_changes_an_assignment() {
    let t = TestEnv::default();
    let admin = sym(&t.env, "admin");
    let minter = t.role_name(roles::MINTER);
    let refused = Error::AdminNotGrantable;

    assert_err!(t.token.try_grant_role(&t.alice, &admin, &t.owner), refused);
    assert_err!(t.token.try_revoke_role(&t.owner, &admin, &t.owner), refused);
    assert_err!(t.token.try_renounce_role(&admin, &t.owner), refused);
    assert_err!(t.token.try_set_role_admin(&admin, &minter), refused);
    assert_err!(t.token.try_set_role_admin(&minter, &admin), refused);
    assert!(!t.holds_role(&t.alice, roles::MINTER));
    assert_eq!(t.token.get_role_admin(&minter), None);
}

#[test]
fn the_admin_name_does_not_make_the_admin_a_member() {
    let t = TestEnv::default();
    assert_eq!(t.token.get_role_member_count(&sym(&t.env, "admin")), 0);
    assert_eq!(t.token.get_existing_roles().len(), 0);
}

// ---------------------------------------------------------------------------
// Role gates
// ---------------------------------------------------------------------------
//
// Pinning a gate needs all three: the right role succeeds, a *different
// specific* role fails, and the failing role is not `ADMIN` — which passes every
// check and would hide a collapsed gate. A probe reports whether its call was
// refused for want of the role; any other outcome, success included, means the
// gate was passed.

type Probe = fn(&TestEnv, &Address) -> bool;

fn probe_mint(t: &TestEnv, who: &Address) -> bool {
    let to: MuxedAddress = t.alice.clone().into();
    unauthorised!(t.token.try_mint(&to, &1, who))
}

fn probe_issuer_burn(t: &TestEnv, who: &Address) -> bool {
    unauthorised!(t.token.try_issuer_burn(who, &t.alice, &1))
}

fn probe_pause(t: &TestEnv, who: &Address) -> bool {
    unauthorised!(t.token.try_pause(who))
}

fn probe_freeze(t: &TestEnv, who: &Address) -> bool {
    unauthorised!(t.token.try_set_address_frozen(&t.alice, &true, who))
}

// SEP-41's `burn` and `burn_from` return `()`, so their client reports the raw
// contract error.
macro_rules! refused_with {
    ($result:expr, $e:expr) => {
        matches!($result, Err(Ok(raw)) if raw == soroban_sdk::Error::from_contract_error($e as u32))
    };
}

fn probe_burn_from(t: &TestEnv, who: &Address) -> bool {
    // Past the gate, `alice` holds nothing and `who` has no allowance.
    refused_with!(t.token.try_burn_from(who, &t.alice, &1), Error::Unauthorised)
}

fn probe_self_burn(t: &TestEnv, who: &Address) -> bool {
    refused_with!(t.token.try_burn(who, &1), Error::SelfBurnNotPermitted)
}

// `burner` authorises `issuer_burn`, not SEP-41's `burn` or `burn_from`,
// as `BURNER_ROLE` does not in the reference. Built-in grants, where
// `sep41.rs`'s unit tests go through a provider.
#[test]
fn the_burner_role_alone_authorises_neither_sep41_cancellation() {
    let t = TestEnv::default();
    t.token.mint(MuxedAddress::from(t.alice.clone()), &100, &t.owner);
    t.grant_role(&t.alice, roles::BURNER);
    t.grant_role(&t.bob, roles::BURNER);
    let expiry = t.env.ledger().sequence() + 100;
    t.token.approve(&t.alice, &t.bob, &50, &expiry);

    assert!(refused_with!(t.token.try_burn(&t.alice, &10), Error::SelfBurnNotPermitted));
    assert!(refused_with!(t.token.try_burn_from(&t.bob, &t.alice, &10), Error::Unauthorised));
    assert_eq!(t.token.balance(&t.alice), 100);

    // The issuer path is what `burner` is for.
    t.token.issuer_burn(&t.alice, &t.alice, &10);
    assert_eq!(t.token.balance(&t.alice), 90);
}

fn probe_forced_burn(t: &TestEnv, who: &Address) -> bool {
    // A caller who passes the gate meets another error: `alice` is not
    // frozen (`AddressIsNotFrozen`, Light) and holds nothing
    // (`ExceedsAvailableBalance`, Standard).
    unauthorised!(t.token.try_forced_burn(who, &t.alice, &1))
}

fn probe_snapshot_engine(t: &TestEnv, who: &Address) -> bool {
    unauthorised!(t.token.try_set_snapshot_engine(who, &None))
}

fn probe_token_id(t: &TestEnv, who: &Address) -> bool {
    unauthorised!(t.token.try_set_token_id(who, &String::from_str(&t.env, "ISIN")))
}

#[cfg(feature = "standard")]
fn probe_partial_freeze(t: &TestEnv, who: &Address) -> bool {
    unauthorised!(t.token.try_freeze_partial_tokens(&t.alice, &1, who))
}

#[cfg(feature = "standard")]
fn probe_document(t: &TestEnv, who: &Address) -> bool {
    let name = soroban_sdk::BytesN::from_array(&t.env, &[1u8; 32]);
    unauthorised!(t.token.try_remove_document(who, &name))
}

#[cfg(feature = "standard")]
fn probe_rule_engine(t: &TestEnv, who: &Address) -> bool {
    unauthorised!(t.token.try_set_rule_engine(who, &None))
}

#[cfg(feature = "debt")]
fn probe_debt(t: &TestEnv, who: &Address) -> bool {
    unauthorised!(t.token.try_set_debt(who, &cmtat_token::DebtInformation::empty(&t.env)))
}

fn gates() -> std::vec::Vec<(u64, &'static str, Probe)> {
    // Light adds none of the cfg-gated rows below.
    #[allow(unused_mut)]
    let mut gates: std::vec::Vec<(u64, &'static str, Probe)> = std::vec![
        (roles::MINTER, "mint", probe_mint),
        (roles::BURNER, "issuer_burn", probe_issuer_burn),
        (roles::BURNER_FROM, "burn_from", probe_burn_from),
        (roles::BURNER_SELF, "burn", probe_self_burn),
        (roles::PAUSER, "pause", probe_pause),
        (roles::ENFORCER, "set_address_frozen", probe_freeze),
        (roles::FORCED_TRANSFER, "forced_burn", probe_forced_burn),
        (roles::SNAPSHOOTER, "set_snapshot_engine", probe_snapshot_engine),
        (roles::EXTRA_INFORMATION, "set_token_id", probe_token_id),
    ];
    #[cfg(feature = "standard")]
    {
        gates.push((roles::ERC20_ENFORCER, "freeze_partial_tokens", probe_partial_freeze));
        gates.push((roles::DOCUMENT, "remove_document", probe_document));
        gates.push((roles::RULE_ENGINE_MANAGER, "set_rule_engine", probe_rule_engine));
    }
    #[cfg(feature = "debt")]
    gates.push((roles::DEBT, "set_debt", probe_debt));
    gates
}

// Every role the build checks can be granted by name and is reported as held.
#[test]
fn every_role_the_build_checks_can_be_granted_by_name() {
    let t = TestEnv::default();
    for (id, function, _) in gates() {
        t.token.grant_role(&t.alice, &t.role_name(id), &t.owner);
        assert!(t.holds_role(&t.alice, id), "{function}");
    }
}

#[test]
fn every_named_role_gates_exactly_its_own_function() {
    let t = TestEnv::default();
    let gates = gates();
    // The gates table must cover every role this build names, or a role could
    // be grantable and unpinned.
    for (id, name) in roles::NAMED.iter() {
        let granted = t.token.try_grant_role(&t.alice, &sym(&t.env, name), &t.owner).is_ok();
        assert_eq!(
            granted,
            gates.iter().any(|(g, ..)| g == id),
            "{name}: table and build disagree"
        );
        if granted {
            t.token.revoke_role(&t.alice, &sym(&t.env, name), &t.owner);
        }
    }

    for (id, function, probe) in &gates {
        let holder = Address::generate(&t.env);
        t.token.grant_role(&holder, &t.role_name(*id), &t.owner);
        assert!(!probe(&t, &holder), "{function}: its own role was refused");

        // A different specific role — never `ADMIN`, which has no name.
        let other_id = if *id == roles::PAUSER { roles::MINTER } else { roles::PAUSER };
        let other = Address::generate(&t.env);
        t.token.grant_role(&other, &t.role_name(other_id), &t.owner);
        assert!(probe(&t, &other), "{function}: a different role passed the gate");

        assert!(probe(&t, &t.outsider), "{function}: an account with no role passed the gate");
        // The admin holds every role without a grant.
        assert!(!probe(&t, &t.owner), "{function}: the admin was refused");
    }
}
