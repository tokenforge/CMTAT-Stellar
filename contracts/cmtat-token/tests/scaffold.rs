//! The scaffold's own tests, not the specification's.
//!
//! Nothing here carries an `item_NN_` prefix, because nothing here enforces a
//! numbered functionality. These cover construction, the two authorisation
//! paths, the admin handover and the upgrade guard — the platform
//! machinery every module builds on.
//!
//! Spec coverage lives in `conformance.rs`; behavioural equivalence with CMTAT
//! Solidity lives in `reference.rs`.

#![cfg(test)]

use soroban_sdk::{
    testutils::{Address as _, BytesN as _, MockAuth, MockAuthInvoke},
    Address, BytesN, IntoVal, MuxedAddress, String,
};

use cmtat_token::{Error, CONTRACT_VERSION, STORAGE_VERSION};
use cmtat_types::roles;

#[path = "common/mod.rs"]
mod common;
use common::TestEnv;

// ---------------------------------------------------------------------------
// Construction
// ---------------------------------------------------------------------------

#[test]
fn constructor_sets_owner_and_versions() {
    let t = TestEnv::default();
    assert_eq!(t.token.get_admin(), Some(t.owner.clone()));
    assert_eq!(t.token.storage_version(), STORAGE_VERSION);
    assert_eq!(t.token.version(), String::from_str(&t.env, CONTRACT_VERSION));
}

#[test]
fn constructor_without_provider_leaves_none() {
    let t = TestEnv::default();
    assert_eq!(t.token.role_provider(), None);
}

#[test]
fn constructor_with_provider_records_it() {
    let t = TestEnv::builder().with_role_provider().build();
    assert!(t.token.role_provider().is_some());
}

#[test]
fn constructor_rejects_decimals_above_the_cap() {
    // `decimals` is irrevocable, so an absurd value cannot be corrected later.
    //
    // This asserts only that construction *failed*, not which error was raised:
    // `env.register` has no `try_` form, so a constructor error surfaces as a
    // panic rather than a typed result. The precise error is pinned by
    // `constructor_rejects_decimals_above_the_cap_with_a_named_error` in
    // `src/test.rs`, which can call the constructor directly.
    let result = std::panic::catch_unwind(|| TestEnv::builder().decimals(19).build());
    assert!(result.is_err(), "construction should fail for decimals > MAX_DECIMALS");
}

// ---------------------------------------------------------------------------
// Role provider
// ---------------------------------------------------------------------------

#[test]
fn role_provider_can_be_replaced_and_removed_by_the_owner() {
    let t = TestEnv::builder().with_role_provider().build();
    let original = t.token.role_provider().expect("provider configured");

    // Replaced: a second provider deployed and swapped in. An issuer migrating
    // their role infrastructure must not have to redeploy the token.
    let replacement = t.env.register(common::MockRoleProvider, ());
    t.token.set_role_provider(&t.owner, &Some(replacement.clone()));
    assert_eq!(t.token.role_provider(), Some(replacement));
    assert_ne!(t.token.role_provider(), Some(original));

    // Removed: back to the built-in roles — the configuration a
    // mandatory-modules-only deployment runs in, which must remain reachable.
    t.token.set_role_provider(&t.owner, &None);
    assert_eq!(t.token.role_provider(), None);
}

#[test]
fn role_provider_cannot_be_set_by_a_non_owner() {
    let t = TestEnv::default();
    assert_err!(t.token.try_set_role_provider(&t.outsider, &None), Error::Unauthorised);
}

// ---------------------------------------------------------------------------
// Upgrade
// ---------------------------------------------------------------------------

#[test]
fn upgrade_rejects_a_non_owner() {
    let t = TestEnv::default();
    let hash = BytesN::<32>::random(&t.env);
    assert_err!(t.token.try_upgrade(&hash, &t.outsider), Error::Unauthorised);
}

#[test]
fn upgrade_authority_is_the_owner_even_with_a_provider_configured() {
    // Deliberate: the owner outranks the provider on upgrade, so a
    // misconfigured or compromised provider cannot brick the token.
    let t = TestEnv::builder().with_role_provider().build();
    let outsider = Address::generate(&t.env);

    // Not even ADMIN — the role that maps to the reference's
    // `DEFAULT_ADMIN_ROLE`, which in CMTAT Solidity *is* the upgrade authority
    // via `PROXY_UPGRADE_ROLE`'s admin. Here it confers nothing over upgrade.
    for role_id in [
        cmtat_types::roles::ADMIN,
        cmtat_types::roles::PAUSER,
        cmtat_types::roles::MINTER,
        cmtat_types::roles::BURNER,
        cmtat_types::roles::ENFORCER,
        cmtat_types::roles::FORCED_TRANSFER,
    ] {
        t.grant_role(&outsider, role_id);
    }

    let hash = BytesN::<32>::random(&t.env);
    assert_err!(t.token.try_upgrade(&hash, &outsider), Error::Unauthorised);
}

// ---------------------------------------------------------------------------
// `require_auth` fires on the role-gated path — the shared choke point
// ---------------------------------------------------------------------------
//
// **Why these exist, and why they are not redundant with the `..._rejects_a_non_owner`
// tests above.** Those prove the *role* lookup works: an address without the
// role is refused. They say nothing about whether the caller proved the call
// was theirs, because the harness mocks all authorisations by default and a
// mocked `require_auth()` succeeds for any address — including one that never
// signed anything.
//
// So without the tests below, deleting `caller.require_auth();` from
// `require_role` and `require_owner` — the two functions every privileged
// write in this contract routes through — leaves the **entire** suite green.
// Only deleting the call and running the suite makes this class of hole
// visible.
//
// ⚠ **The call to delete is not in this crate.**
// `auth::require_role` and `auth::require_owner` here are one-line delegations;
// the `require_auth` calls live in `cmtat_types::auth`, shared by the seven
// contracts here that check roles. Deleting them from *this* file is a no-op
// edit that will show green and prove nothing. Edit
// `crates/cmtat-types/src/auth.rs` instead — and expect the other six
// contracts' tests to fail too, which is the point of there being one copy.
//
// What that would cost: anyone could call `mint(attacker, n, owner_address)`,
// naming the owner as the authorising address, without holding the owner's key. The same for
// pause, unpause, deactivate, freeze, forced transfer, forced burn and upgrade
// — impersonation by naming an address you do not control.
//
// The harness's own doc comment identifies exactly this risk for `transfer`,
// and `item_03_transfer_requires_the_senders_authorisation` covers it there.
// The role-gated path is the higher-leverage target: two shared functions
// behind most of the contract.
//
// Coverage is per entry point rather than only against `require_role` and
// `require_owner` directly, so that a later refactor giving one caller its own
// bespoke check cannot silently reopen the hole for that caller alone. That
// property is also what lets the check live in a shared crate without
// re-deriving this block: the tests name entry points, not the implementation
// behind them.

// `auth::require_role` is covered by the pause, unpause, deactivate, freeze,
// partial-freeze and both forced tests; `auth::require_owner` by the role-provider
// and upgrade ones. The admin handover authenticates in `access.rs` itself,
// the admin for an offer and the offered account on acceptance, covered by
// the handover tests here and in `access_control.rs`. There is deliberately **no** test aimed at either shared
// function directly:
//
// - one against `require_role` would be a duplicate of the pause test below,
//   differing only in name — and a name promising coverage a body does not add
//   is worse than no test;
// - one against `require_owner` would duplicate the role-provider test below
//   in the same way.
//
// `upgrade` needs more than a named caller (as `set_snapshot_engine` does, below).
// With a dummy wasm hash, `update_current_contract` fails at the host whether
// or not `require_auth` ran, `assert_auth_required!` cannot tell that host
// error from an authorisation one, and the test survives the mutation it
// exists to catch. So `upgrade_requires_the_owners_authorisation` uploads a
// real wasm, and proves the upgrade goes through once authorised.

// **Which** address `auth::require_role` authenticates — the caller, not the
// owner.
//
// Without this test the gap on a role-gated path is hidden by an accident.
// Rewriting the shared `require_role` to call `owner.require_auth()` instead
// of `caller.require_auth()` does fail unit tests in `attributes::test` and
// `debt::test` — but every one of them fails with `Error(Auth,
// ExistingValue)`, "frame is already authorized": those tests invoke two entry
// points inside one `c.with(|| ...)` host frame, so the owner gets asked
// twice. That is the SDK's double-`require_auth` trap firing, not a
// wrong-address assertion, and it would vanish the moment those tests used
// the client. Both integration suites — conformance and reference — stay
// entirely green.
//
// `mock_all_auths` and `stop_mocking_auths` are both blind here: the first
// succeeds whoever is named, the second fails whoever is named. So this asks
// the question directly instead — under `mock_all_auths` the host *records*
// each `require_auth`, and `env.auths()` reports the address it was asked for
// on the last invocation. The assertion is on that identity, not on whether
// the call succeeded.
//
// A provider is configured deliberately: with one, the owner holds no roles at
// all, so `pauser` and the owner are genuinely distinct authorities and
// naming the wrong one cannot accidentally still be right.
//
// `require_owner` has no such test because the same mutation there changes no
// successful call: it returns `Ok` only when `caller == owner`, so both
// versions name one address.
#[test]
fn require_role_authenticates_the_caller_not_the_owner() {
    let t = TestEnv::builder().with_role_provider().build();
    let pauser = Address::generate(&t.env);
    t.grant_role(&pauser, roles::PAUSER);

    t.token.pause(&pauser);

    let auths = t.env.auths();
    assert_eq!(auths.len(), 1, "expected exactly one authorisation; got {:?}", auths);
    assert_eq!(
        auths[0].0, pauser,
        "`pause` must require the *caller's* authorisation, not the owner's"
    );
}

// The **ordering** inside `auth::require_role`: `require_auth()` runs before
// the role check, so an unauthenticated caller cannot use the error to learn
// who holds which role.
//
// This is not the duplicate ruled out above. Every test in this block names a
// caller who *holds* the role being checked (`t.owner`, the sole authority
// when no provider is configured), and both orderings fail identically for
// them — the role check passes, then `require_auth` fails. Only a caller
// holding **neither** the role nor the authorisation separates the two:
//
//   require_auth first  ->  host auth failure          (Err(Err(_)))
//   role check first    ->  Error::Unauthorised        (Err(Ok(_)))
//
// and that second shape is the leak: a contract error tells an anonymous
// prober that this address lacks `PAUSER`, which is precisely what running
// `require_auth` first is documented in `cmtat_types::auth` to prevent.
//
// This test pins the order for every contract that uses the shared version.
#[test]
fn require_role_authenticates_before_it_checks_the_role() {
    let t = TestEnv::default();
    t.stop_mocking_auths();
    // `alice` holds no role and has authorised nothing.
    assert_auth_required!(t.token.try_pause(&t.alice));
}

#[test]
fn pause_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_pause(&t.owner));
}

#[test]
fn unpause_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    t.token.pause(&t.owner);
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_unpause(&t.owner));
}

#[test]
fn deactivate_contract_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    t.token.pause(&t.owner);
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_deactivate_contract(&t.owner));
}

#[test]
fn set_address_frozen_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_set_address_frozen(&t.alice, &true, &t.owner));
}

#[cfg(feature = "standard")]
#[test]
fn freeze_partial_tokens_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_freeze_partial_tokens(&t.alice, &1, &t.owner));
}

#[cfg(feature = "standard")]
/// The seizure path. Of everything in this block, an unauthenticated
/// `forced_transfer` is the one an attacker would reach for first.
#[test]
fn forced_transfer_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_forced_transfer(&t.alice, &t.bob, &1, &t.owner));
}

#[test]
fn forced_burn_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_forced_burn(&t.owner, &t.alice, &1));
}

#[test]
fn transfer_admin_role_requires_the_admins_authorisation() {
    let t = TestEnv::default();
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_transfer_admin_role(&t.bob, &1_000));
}

#[test]
fn set_role_provider_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_set_role_provider(&t.owner, &None));
}

// Uploads the compiled Light wasm as the upgrade target, so like
// `variant_wasm.rs` it needs a prior wasm build. Any valid wasm would do; the
// token under test is still the native one, so a mutation of `require_owner`
// is visible without rebuilding.
#[test]
fn upgrade_requires_the_owners_authorisation() {
    const WASM: &[u8] =
        include_bytes!("../../../target/wasm32v1-none/release/cmtat_token_light.wasm");
    let t = TestEnv::default();
    let hash = t.env.deployer().upload_contract_wasm(WASM);
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_upgrade(&hash, &t.owner));

    // The same call, authorised, succeeds: the failure above was the missing
    // signature and nothing else.
    t.env.mock_all_auths();
    t.token.upgrade(&hash, &t.owner);
}

// OpenZeppelin's `Upgradeable` trait as `stellar-contracts` v0.8.0 (`ddc327e`)
// declares it, in `packages/contract-utils/src/upgradeable/mod.rs`. A client
// generated from it is what an upgrader or governance contract built on
// OpenZeppelin holds.
#[soroban_sdk::contractclient(name = "OzUpgradeableClient")]
#[allow(dead_code)]
trait OzUpgradeable {
    fn upgrade(e: soroban_sdk::Env, new_wasm_hash: BytesN<32>, operator: Address);
}

#[test]
fn an_openzeppelin_upgradeable_client_upgrades_the_token() {
    const WASM: &[u8] =
        include_bytes!("../../../target/wasm32v1-none/release/cmtat_token_light.wasm");
    let t = TestEnv::default();
    let hash = t.env.deployer().upload_contract_wasm(WASM);
    let oz = OzUpgradeableClient::new(&t.env, &t.token.address);
    assert!(oz.try_upgrade(&hash, &t.outsider).is_err());
    oz.upgrade(&hash, &t.owner);
}

// The remaining privileged mutators. These route through the same
// `auth::require_role` as their siblings above and so are safe today for the
// same reason — which is exactly why they are covered rather than assumed:
// leaning on the shared choke point is the assumption this block exists to
// stop relying on, and omitting them while stating that rationale would be
// the block contradicting itself.

#[test]
fn batch_set_address_frozen_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let accounts = soroban_sdk::vec![&t.env, t.alice.clone()];
    let frozen = soroban_sdk::vec![&t.env, true];
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_batch_set_address_frozen(&accounts, &frozen, &t.owner));
}

#[cfg(feature = "standard")]
#[test]
fn unfreeze_partial_tokens_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_unfreeze_partial_tokens(&t.alice, &1, &t.owner));
}

#[cfg(feature = "standard")]
#[test]
fn batch_freeze_partial_tokens_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let accounts = soroban_sdk::vec![&t.env, t.alice.clone()];
    let amounts = soroban_sdk::vec![&t.env, 1i128];
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_batch_freeze_partial_tokens(&accounts, &amounts, &t.owner));
}

#[cfg(feature = "standard")]
#[test]
fn batch_unfreeze_partial_tokens_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let accounts = soroban_sdk::vec![&t.env, t.alice.clone()];
    let amounts = soroban_sdk::vec![&t.env, 1i128];
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_batch_unfreeze_partial_tokens(&accounts, &amounts, &t.owner));
}

#[cfg(feature = "standard")]
#[test]
fn batch_forced_transfer_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let from = soroban_sdk::vec![&t.env, t.alice.clone()];
    let to = soroban_sdk::vec![&t.env, t.bob.clone()];
    let amounts = soroban_sdk::vec![&t.env, 1i128];
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_batch_forced_transfer(&from, &to, &amounts, &t.owner));
}

#[cfg(feature = "standard")]
#[test]
fn set_frozen_tokens_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_set_frozen_tokens(&t.owner, &t.alice, &1));
}

// Moves a holder's whole balance and can freeze `new_account`, which makes it
// the most valuable of these entry points to impersonate.
#[cfg(feature = "standard")]
#[test]
fn recover_balance_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_recover_balance(&t.alice, &t.bob, &t.owner));
}

#[test]
fn set_snapshot_engine_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    // `None`, not a fresh address: the token asks an incoming engine what it is
    // bound to, and calling an address with no contract behind it is a host
    // error too, which `assert_auth_required!` would accept even with
    // `require_auth` deleted. Detaching an attached engine reaches no other
    // contract; once authorised it is refused with a contract error.
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_set_snapshot_engine(&t.owner, &None));
}

/// `accept_admin_transfer` takes no `caller`: it authenticates the account the
/// admin offered the role to, read from storage. It routes through neither
/// shared gate, so it is not covered by the mutation that motivated this
/// block, and needs its own test for the same reason the others do: nothing
/// else would notice if that `require_auth` were dropped.
#[test]
fn accept_admin_transfer_requires_the_offered_accounts_authorisation() {
    let t = TestEnv::default();
    t.token.transfer_admin_role(&t.bob, &1_000);
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_accept_admin_transfer());
}

// ---------------------------------------------------------------------------
// The issuance and attribute mutators, closing the same class
// ---------------------------------------------------------------------------
//
// The mutation this block guards against — dropping `caller.require_auth()`
// from `require_role`, in `cmtat_types::auth` — reaches issuance and
// attributes exactly as it reaches the mutators above. `mint` and
// `issuer_burn` are the two functions in this contract that create and destroy
// value, which makes them the *first* thing an impersonation attack would
// reach for, not an afterthought.
//
// Covering them here is deliberate: this block's rationale is per-entry-point
// coverage, so every privileged entry point is in it.
//
// `burn_and_mint` is the interesting one: it requires **two** roles and so
// calls `require_auth` exactly once with two `has_role` checks after it,
// which is a different shape from every other entry point and worth pinning
// separately.

#[test]
fn mint_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let to: soroban_sdk::MuxedAddress = t.alice.clone().into();
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_mint(&to, &10, &t.owner));
}

#[test]
fn batch_mint_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let to = soroban_sdk::vec![&t.env, t.alice.clone()];
    let amounts = soroban_sdk::vec![&t.env, 10i128];
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_batch_mint(&to, &amounts, &t.owner));
}

#[test]
fn issuer_burn_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_issuer_burn(&t.owner, &t.alice, &10));
}

#[test]
fn batch_burn_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let accounts = soroban_sdk::vec![&t.env, t.alice.clone()];
    let amounts = soroban_sdk::vec![&t.env, 10i128];
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_batch_burn(&accounts, &amounts, &t.owner));
}

#[test]
fn batch_transfer_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let to = soroban_sdk::vec![&t.env, t.alice.clone()];
    let amounts = soroban_sdk::vec![&t.env, 10i128];
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_batch_transfer(&t.owner, &to, &amounts));
}

/// The two-role entry point: one `require_auth`, then `BURNER` and
/// `MINTER` checked separately. A second `require_role` call here would abort
/// at the host, so this path cannot be written like the others — which is
/// precisely why it needs its own test rather than being assumed covered.
///
/// Removing `require_auth` from `auth::require_role` and `auth::require_owner` fails
/// every other test in this block and leaves *this one passing*, because
/// `burn_and_mint` calls `caller.require_auth()` itself and never reaches
/// either shared gate. Only removing that `caller.require_auth()` call in
/// `issuance.rs` fails it. So this is
/// the one entry point the shared-choke-point argument genuinely does not
/// cover — the concrete case the per-entry-point rationale was written for.
#[test]
fn burn_and_mint_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_burn_and_mint(&t.owner, &t.alice, &t.bob, &10, &10));
}

#[test]
fn set_token_id_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let value = String::from_str(&t.env, "ISIN");
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_set_token_id(&t.owner, &value));
}

#[test]
fn set_terms_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let name = String::from_str(&t.env, "Prospectus");
    let uri = String::from_str(&t.env, "https://example.invalid/p.pdf");
    let hash = BytesN::<32>::random(&t.env);
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_set_terms(&t.owner, &name, &uri, &hash));
}

#[cfg(feature = "standard")]
#[test]
fn set_information_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let value = String::from_str(&t.env, "info");
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_set_information(&t.owner, &value));
}

#[cfg(feature = "standard")]
#[test]
fn set_meta_data_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let value = String::from_str(&t.env, "meta");
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_set_meta_data(&t.owner, &value));
}

#[cfg(feature = "standard")]
#[test]
fn set_terms_document_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let hash = BytesN::<32>::random(&t.env);
    let uri = String::from_str(&t.env, "https://example.invalid/t.pdf");
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_set_terms_document(&t.owner, &hash, &uri));
}

#[test]
fn set_name_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let value = String::from_str(&t.env, "Renamed");
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_set_name(&t.owner, &value));
}

#[test]
fn set_symbol_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let value = String::from_str(&t.env, "RNM");
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_set_symbol(&t.owner, &value));
}

// ---------------------------------------------------------------------------
// The debt module's mutators, closing the same class
// ---------------------------------------------------------------------------

#[cfg(feature = "debt")]
#[test]
fn set_credit_events_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let value = cmtat_token::CreditEvents {
        flag_default: true,
        flag_redeemed: false,
        rating: String::from_str(&t.env, "AAA"),
    };
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_set_credit_events(&t.owner, &value));
}

#[cfg(feature = "debt")]
#[test]
fn set_debt_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let value = cmtat_token::DebtInformation {
        debt_identifier: cmtat_token::DebtIdentifier {
            issuer_name: String::from_str(&t.env, "CMTA"),
            issuer_description: String::from_str(&t.env, "Capital Market"),
            guarantor: String::from_str(&t.env, "Guarantor A"),
            debt_holder: String::from_str(&t.env, "debtHolder A"),
        },
        debt_instrument: cmtat_token::DebtInstrument {
            interest_rate: 500,
            par_value: 1_000_000,
            minimum_denomination: 200,
            issuance_date: String::from_str(&t.env, "2024-01-01"),
            maturity_date: String::from_str(&t.env, "2025-12-31"),
            coupon_payment_frequency: String::from_str(&t.env, "Semi-Annual"),
            interest_schedule_format: String::from_str(&t.env, "Semi-Annual"),
            interest_payment_date: String::from_str(&t.env, "2024-06-30"),
            day_count_convention: String::from_str(&t.env, "30/360"),
            business_day_convention: String::from_str(&t.env, "Following"),
            currency: String::from_str(&t.env, "USDC"),
            currency_contract: cmtat_token::CurrencyContract::Unset,
        },
    };
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_set_debt(&t.owner, &value));
}

#[cfg(feature = "debt")]
#[test]
fn set_debt_instrument_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let value = cmtat_token::DebtInstrument {
        interest_rate: 500,
        par_value: 1_000_000,
        minimum_denomination: 200,
        issuance_date: String::from_str(&t.env, "2024-01-01"),
        maturity_date: String::from_str(&t.env, "2025-12-31"),
        coupon_payment_frequency: String::from_str(&t.env, "Semi-Annual"),
        interest_schedule_format: String::from_str(&t.env, "Semi-Annual"),
        interest_payment_date: String::from_str(&t.env, "2024-06-30"),
        day_count_convention: String::from_str(&t.env, "30/360"),
        business_day_convention: String::from_str(&t.env, "Following"),
        currency: String::from_str(&t.env, "USDC"),
        currency_contract: cmtat_token::CurrencyContract::Unset,
    };
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_set_debt_instrument(&t.owner, &value));
}

// ---------------------------------------------------------------------------
// The rule engine's mutator, closing the same class
// ---------------------------------------------------------------------------

#[cfg(feature = "standard")]
#[test]
fn set_rule_engine_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let engine = Address::generate(&t.env);
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_set_rule_engine(&t.owner, &Some(engine.clone())));
}

// ---------------------------------------------------------------------------
// The document mutators, closing the same class
// ---------------------------------------------------------------------------
//
// No registry is attached. Authorised, `set_document` and `remove_document`
// are then refused with a contract error before reaching another contract,
// and `set_document_registry` succeeds, so only the missing signature can
// produce the host error these assert.

#[cfg(feature = "standard")]
#[test]
fn set_document_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let name = BytesN::<32>::random(&t.env);
    let uri = String::from_str(&t.env, "https://example.invalid/d.pdf");
    let hash = BytesN::<32>::random(&t.env);
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_set_document(&t.owner, &name, &uri, &hash));
}

#[cfg(feature = "standard")]
#[test]
fn remove_document_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let name = BytesN::<32>::random(&t.env);
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_remove_document(&t.owner, &name));
}

#[cfg(feature = "standard")]
#[test]
fn set_document_registry_requires_the_callers_authorisation() {
    let t = TestEnv::default();
    let registry = Address::generate(&t.env);
    t.stop_mocking_auths();
    assert_auth_required!(t.token.try_set_document_registry(&t.owner, &Some(registry)));
}

// ---------------------------------------------------------------------------
// SEP-41 `approve` — the privileged-ish path with no role to bind it
// ---------------------------------------------------------------------------
//
// Every *role-gated* mutator is covered by the block above, and
// `transfer_from`'s spender side is proven in `enforcement_optional.rs` — but
// `approve` is neither. It is the grantor's own signature and nothing else
// standing between an attacker and an allowance debiting someone else's
// balance; without this test, deleting `from.require_auth()` from
// `sep41::approve` leaves the suite green.
//
// A targeted `MockAuth`, not this block's usual `stop_mocking_auths` shape.
// `approve` has **no role check** to bind the address, so — like item 21's
// `request_transfer` — withdrawing all authorisation would prove only that
// *something* must sign. Proving it must be the **grantor** is the whole point,
// and only a targeted auth can. (`assert_auth_required!` does not apply here
// either: `approve` comes from SEP-41's `TokenInterface`, returns `()`, and
// surfaces its failure as a host error the macro deliberately does not match.)

#[test]
fn approve_requires_the_grantor_specifically_not_the_spender() {
    let t = TestEnv::default();
    let expiry = 1_000u32;

    // Only the *spender* authorises: must fail. Were `approve` to check the
    // spender instead of the grantor, an attacker could mint themselves an
    // allowance against any balance on the ledger.
    let refused = t
        .token
        .mock_auths(&[MockAuth {
            address: &t.bob,
            invoke: &MockAuthInvoke {
                contract: &t.token_address,
                fn_name: "approve",
                args: (t.alice.clone(), t.bob.clone(), 100i128, expiry).into_val(&t.env),
                sub_invokes: &[],
            },
        }])
        .try_approve(&t.alice, &t.bob, &100, &expiry);
    assert!(refused.is_err(), "the spender must not be able to grant themselves an allowance");
    assert_eq!(t.token.allowance(&t.alice, &t.bob), 0);

    // Only the grantor authorises: must succeed.
    t.token
        .mock_auths(&[MockAuth {
            address: &t.alice,
            invoke: &MockAuthInvoke {
                contract: &t.token_address,
                fn_name: "approve",
                args: (t.alice.clone(), t.bob.clone(), 100i128, expiry).into_val(&t.env),
                sub_invokes: &[],
            },
        }])
        .approve(&t.alice, &t.bob, &100, &expiry);
    assert_eq!(t.token.allowance(&t.alice, &t.bob), 100);
}

// The approval keeps the fungible error (102); an admin offer's expiry has its
// own (2201).
#[test]
fn approve_refuses_a_past_expiry_with_the_approval_error() {
    let t = TestEnv::default();
    t.advance_ledgers(20);
    let past = t.env.ledger().sequence() - 1;
    assert_void_err!(
        t.token.try_approve(&t.alice, &t.bob, &1, &past),
        Error::InvalidLiveUntilLedger
    );
    // A revocation is accepted whatever its expiry.
    t.token.approve(&t.alice, &t.bob, &0, &past);
}

// ---------------------------------------------------------------------------
// The rest of the SEP-41 surface: *which* address authorises
// ---------------------------------------------------------------------------
//
// These five methods are holder-authorised with **no role check**, so
// the address named in `require_auth` *is* the whole authorisation. Everywhere
// else a role check binds the address even if the auth call names the wrong
// one; here nothing does.
//
// `stop_mocking_auths` cannot catch this by construction: withdrawing every
// authorisation fails identically whichever address was asked. The
// item_03 / item_41 / item_42 tests are real and prove the call happens — they
// simply cannot prove *who*. Only a targeted `MockAuth` can.
//
// Without these, swapping `transfer`'s `from` for `to`, or `transfer_from`'s
// `spender` for `from`, leaves every other test green — and `burn_from`'s
// authorisation could be deleted outright, undetected, which would let anyone
// burn tokens against someone else's allowance.

/// `transfer` must require the **sender**, not the recipient.
#[test]
fn transfer_requires_the_sender_specifically_not_the_recipient() {
    let t = TestEnv::default();
    t.token.mint(MuxedAddress::from(t.alice.clone()), &100, &t.owner);
    let to: MuxedAddress = t.bob.clone().into();

    let refused = t
        .token
        .mock_auths(&[MockAuth {
            address: &t.bob,
            invoke: &MockAuthInvoke {
                contract: &t.token_address,
                fn_name: "transfer",
                args: (t.alice.clone(), to.clone(), 40i128).into_val(&t.env),
                sub_invokes: &[],
            },
        }])
        .try_transfer(&t.alice, &to, &40);
    assert!(refused.is_err(), "the recipient must not be able to pull tokens");
    assert_eq!(t.token.balance(&t.alice), 100);

    t.token
        .mock_auths(&[MockAuth {
            address: &t.alice,
            invoke: &MockAuthInvoke {
                contract: &t.token_address,
                fn_name: "transfer",
                args: (t.alice.clone(), to.clone(), 40i128).into_val(&t.env),
                sub_invokes: &[],
            },
        }])
        .transfer(&t.alice, &to, &40);
    assert_eq!(t.token.balance(&t.bob), 40);
}

/// `transfer_from` must require the **spender**, not the holder.
///
/// If it took the holder's authorisation instead, the allowance mechanism
/// would invert: the party who granted it would have to sign each spend, and a
/// delegate holding a valid allowance could not use it.
#[test]
fn transfer_from_requires_the_spender_specifically_not_the_holder() {
    let t = TestEnv::default();
    t.token.mint(MuxedAddress::from(t.alice.clone()), &100, &t.owner);
    t.token.approve(&t.alice, &t.bob, &50, &1_000);

    let refused = t
        .token
        .mock_auths(&[MockAuth {
            address: &t.alice,
            invoke: &MockAuthInvoke {
                contract: &t.token_address,
                fn_name: "transfer_from",
                args: (t.bob.clone(), t.alice.clone(), t.outsider.clone(), 40i128).into_val(&t.env),
                sub_invokes: &[],
            },
        }])
        .try_transfer_from(&t.bob, &t.alice, &t.outsider, &40);
    assert!(refused.is_err(), "the holder's signature must not stand in for the spender's");
    assert_eq!(t.token.balance(&t.alice), 100);

    t.token
        .mock_auths(&[MockAuth {
            address: &t.bob,
            invoke: &MockAuthInvoke {
                contract: &t.token_address,
                fn_name: "transfer_from",
                args: (t.bob.clone(), t.alice.clone(), t.outsider.clone(), 40i128).into_val(&t.env),
                sub_invokes: &[],
            },
        }])
        .transfer_from(&t.bob, &t.alice, &t.outsider, &40);
    assert_eq!(t.token.balance(&t.outsider), 40);
}

/// `burn_from` must require the **spender** — a hole no other test covers.
/// `bob` holds `BURNER_FROM`, so only his authorisation is missing.
#[test]
fn burn_from_requires_the_spender_specifically_not_the_holder() {
    let t = TestEnv::default();
    t.grant_role(&t.bob, cmtat_types::roles::BURNER_FROM);
    t.token.mint(MuxedAddress::from(t.alice.clone()), &100, &t.owner);
    t.token.approve(&t.alice, &t.bob, &50, &1_000);

    let refused = t
        .token
        .mock_auths(&[MockAuth {
            address: &t.alice,
            invoke: &MockAuthInvoke {
                contract: &t.token_address,
                fn_name: "burn_from",
                args: (t.bob.clone(), t.alice.clone(), 40i128).into_val(&t.env),
                sub_invokes: &[],
            },
        }])
        .try_burn_from(&t.bob, &t.alice, &40);
    assert!(refused.is_err(), "burning against an allowance must require the spender");
    assert_eq!(t.token.balance(&t.alice), 100);

    t.token
        .mock_auths(&[MockAuth {
            address: &t.bob,
            invoke: &MockAuthInvoke {
                contract: &t.token_address,
                fn_name: "burn_from",
                args: (t.bob.clone(), t.alice.clone(), 40i128).into_val(&t.env),
                sub_invokes: &[],
            },
        }])
        .burn_from(&t.bob, &t.alice, &40);
    assert_eq!(t.token.balance(&t.alice), 60);
}

// ---------------------------------------------------------------------------
// Every exported mutator has one of the tests above
// ---------------------------------------------------------------------------
//
// The per-entry-point rule is only as good as the list it is applied to, so the
// list is not kept by hand. Every function in this variant's register
// (`docs/abi/`, which `variant-abi-status.sh` holds against the compiled wasm)
// is either a view in `VIEWS` or has an authorisation test, in any file under
// `tests/`, of one of two shapes:
//
// - `try_<fn>(` inside an `assert_auth_required!` or
//   `assert_void_auth_required!`, the shape most of this file uses;
// - a test named `<fn>_requires_the_…_specifically_not_the_…`, the
//   targeted-`MockAuth` shape that `approve`, `transfer`, `transfer_from` and
//   `burn_from` need because they have no role to bind the address.
//
// A new exported function therefore fails this test until it is given one or
// the other. Only a compiled, un-ignored top-level `#[test]` counts, read from
// source with comments removed, so a doc example or an ignored stub does not;
// a test inside an inline nested module is not counted at all. A feature gate
// on the test, on its file (`#![cfg]`) or on the `mod` line that includes its
// file is honoured. A form of feature gate the parser does not know, including
// any `cfg_attr`, fails this test until it is taught the form.
#[test]
fn every_exported_mutator_has_an_authorisation_test() {
    // Read-only entry points: they take no caller and write nothing.
    const VIEWS: &[&str] = &[
        "all_documents",
        "allowance",
        "balance",
        "can_receive",
        "can_send",
        "can_transfer",
        "can_transfer_from",
        "credit_events",
        "deactivated",
        "debt",
        "decimals",
        "document_count",
        "document_name_at",
        "document_registry",
        "get_active_balance",
        "get_admin",
        "get_document",
        "get_existing_roles",
        "get_frozen_tokens",
        "get_role_admin",
        "get_role_member",
        "get_role_member_count",
        "has_role",
        "information",
        "is_frozen",
        "meta_data",
        "name",
        "paused",
        "role_provider",
        "rule_engine",
        "snapshot_engine",
        "snapshot_engine_bound_since",
        "storage_version",
        "symbol",
        "terms",
        "terms_hash",
        "token_config",
        "token_id",
        "total_supply",
        "version",
    ];
    #[cfg(feature = "debt")]
    const REGISTER: &str = "standard-debt.abi";
    #[cfg(all(feature = "standard", not(feature = "debt")))]
    const REGISTER: &str = "standard.abi";
    #[cfg(not(feature = "standard"))]
    const REGISTER: &str = "light.abi";

    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let functions = |register: &str| -> std::vec::Vec<std::string::String> {
        std::fs::read_to_string(root.join("../../docs/abi").join(register))
            .expect("ABI register")
            .lines()
            .filter_map(|line| line.strip_prefix("fn "))
            .map(|name| name.trim().into())
            .collect()
    };

    // Every view is a function of the largest variant, so a renamed or removed
    // one cannot linger here and hide its replacement.
    let largest = functions("standard-debt.abi");
    let stale: std::vec::Vec<_> =
        VIEWS.iter().filter(|view| !largest.iter().any(|f| f == *view)).collect();
    assert!(stale.is_empty(), "not in standard-debt.abi: {:?}", stale);

    // Does this attribute line gate its item out of this build? Only the forms
    // the suite uses are understood; any other feature gate fails the test
    // rather than being read as "compiled".
    let gated_off = |line: &str| -> bool {
        let line = line.trim();
        if line.starts_with("#[cfg_attr(") || line.starts_with("#![cfg_attr(") {
            panic!("unrecognised gate on a test or test module: {line}")
        }
        if !line.starts_with("#[cfg(") && !line.starts_with("#![cfg(") || line.contains("cfg(test)")
        {
            return false;
        }
        if line.ends_with(r#"cfg(feature = "standard")]"#) {
            !cfg!(feature = "standard")
        } else if line.ends_with(r#"cfg(feature = "debt")]"#) {
            !cfg!(feature = "debt")
        } else if line.ends_with(r#"cfg(not(feature = "standard"))]"#) {
            cfg!(feature = "standard")
        } else if line.ends_with(r#"cfg(all(feature = "standard", not(feature = "debt")))]"#) {
            !(cfg!(feature = "standard") && !cfg!(feature = "debt"))
        } else {
            panic!("unrecognised gate on a test or test module: {line}")
        }
    };

    // Every test source with comments removed: `/* … */` blocks, whole comment
    // lines, and a trailing `//` outside a string literal.
    let strip = |text: &str| -> std::string::String {
        let mut text = std::string::String::from(text);
        while let Some(open) = text.find("/*") {
            let close = text[open..].find("*/").map_or(text.len(), |c| open + c + 2);
            text.replace_range(open..close, "");
        }
        let mut code = std::string::String::new();
        for line in text.lines() {
            let mut end = line.len();
            for (at, _) in line.match_indices("//") {
                if line[..at].matches('"').count() % 2 == 0 {
                    end = at;
                    break;
                }
            }
            if !line[..end].trim().is_empty() {
                code.push_str(&line[..end]);
                code.push('\n');
            }
        }
        code
    };
    let mut sources = std::vec::Vec::new();
    let mut dirs = std::vec![root.join("tests")];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("tests directory") {
            let path = entry.expect("directory entry").path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|x| x == "rs") {
                let text = std::fs::read_to_string(&path).expect("test source");
                sources.push((path, strip(&text)));
            }
        }
    }

    // Files gated out of this build: by their own `#![cfg]`, or by the
    // attributes on the `mod` line that includes them (`#[path]` honoured).
    let mut off = std::vec::Vec::new();
    for (path, code) in &sources {
        if code.lines().any(|l| l.starts_with("#![cfg(") && gated_off(l)) {
            off.push(path.clone());
        }
        let lines: std::vec::Vec<&str> = code.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            let Some(module) = line.strip_prefix("mod ").and_then(|m| m.strip_suffix(';')) else {
                continue;
            };
            let attributes: std::vec::Vec<&str> =
                lines[..i].iter().rev().take_while(|l| l.starts_with("#[")).copied().collect();
            if !attributes.iter().any(|l| gated_off(l)) {
                continue;
            }
            let file = attributes
                .iter()
                .find_map(|l| l.strip_prefix("#[path = \"").and_then(|p| p.strip_suffix("\"]")));
            off.push(match file {
                Some(file) => path.parent().expect("test directory").join(file),
                None => path.with_extension("").join(module).with_extension("rs"),
            });
        }
    }

    // Each top-level item with its attributes, split at a closing brace in
    // column 0. Only a `#[test]` that is compiled here and not ignored counts.
    let mut covered = std::collections::BTreeSet::new();
    for (path, code) in &sources {
        if off.contains(path) {
            continue;
        }
        for item in code.split("\n}\n") {
            let attributes = || item.lines().filter(|l| l.starts_with("#["));
            if !attributes().any(|l| l == "#[test]")
                || attributes().any(|l| l.starts_with("#[ignore"))
                || attributes().any(&gated_off)
            {
                continue;
            }
            for (at, _) in item.match_indices("auth_required!(") {
                let before =
                    item[..at].trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '_');
                if !matches!(&item[before.len()..at], "assert_" | "assert_void_") {
                    continue;
                }
                // The macro's argument, up to its matching parenthesis.
                let call = &item[at + "auth_required!(".len()..];
                let mut depth = 1;
                let end = call
                    .char_indices()
                    .find(|&(_, c)| {
                        depth += match c {
                            '(' => 1,
                            ')' => -1,
                            _ => 0,
                        };
                        depth == 0
                    })
                    .map_or(call.len(), |(i, _)| i);
                let call = &call[..end];
                for (try_at, _) in call.match_indices("try_") {
                    let name = &call[try_at + 4..];
                    let end = name.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
                    covered.insert(name[..end.unwrap_or(name.len())].to_owned());
                }
            }
            let Some(at) = item.find("\nfn ") else { continue };
            let name = &item[at + 4..];
            let name = &name[..name.find('(').unwrap_or(0)];
            if let Some((function, rest)) = name.split_once("_requires_the_") {
                if rest.contains("specifically_not_the_") {
                    covered.insert(function.to_owned());
                }
            }
        }
    }

    let uncovered: std::vec::Vec<_> = functions(REGISTER)
        .into_iter()
        .filter(|f| !VIEWS.contains(&f.as_str()) && !covered.contains(f))
        .collect();
    assert!(uncovered.is_empty(), "{REGISTER}: no authorisation test for {:?}", uncovered);
}
