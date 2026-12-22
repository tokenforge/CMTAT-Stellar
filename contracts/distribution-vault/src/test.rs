//! Unit tests for the distribution vault: items 27-32 (create, eligibility,
//! deposit, claim and push, schedule and unschedule), pause, reclaim and the
//! snapshot-engine binding.
//!
//! The main mocks:
//!
//! - [`MockSnapshotEngine`] — stands in for the snapshot engine this vault reads
//!   snapshots from. Implements [`cmtat_types::SnapshotReader`] against
//!   settable storage, holding per-holder balances and a supply per time.
//! - [`MockRoleProvider`] — matches `rule-engine`'s own copy of the same
//!   pattern.
//!
//! The settlement asset is the SDK's built-in Stellar Asset Contract
//! (`register_stellar_asset_contract_v2`), not a mock — `deposit` moves a real
//! SEP-41 balance, and the "depositor is short" case needs a token that
//! actually enforces that.

#![cfg(test)]

/// An arbitrary window offset for tests where the length is irrelevant.
///
/// ⚠ Not a rule. The contract enforces **no** minimum claim window — the spec
/// has no concept of one and `CMTA/IncomeVault` leaves the length to its
/// operator (D-60). The 30 days are arbitrary; any positive offset would
/// do.
const WINDOW: u64 = 30 * 24 * 60 * 60;

use soroban_sdk::{
    contract, contractimpl,
    testutils::{Address as _, AuthorizedFunction, Ledger as _, MockAuth, MockAuthInvoke},
    token, Address, Env, IntoVal, Symbol, Vec,
};

use cmtat_types::{roles, SnapshotReader};

extern crate std;
use crate::errors::Error;
use crate::schedule::ScheduledPayment;
use crate::{DistributionState, DistributionVaultContract, DistributionVaultContractClient};

// ---------------------------------------------------------------------------
// Mock CMTAT token — the snapshot source
// ---------------------------------------------------------------------------

#[contract]
struct MockSnapshotEngine;

#[contractimpl]
impl MockSnapshotEngine {
    pub fn set_snapshot_exists(e: Env, time: u64, exists: bool) {
        e.storage().persistent().set(&(Symbol::new(&e, "exists"), time), &exists);
    }
    pub fn set_balance(e: Env, time: u64, holder: Address, balance: i128) {
        e.storage().persistent().set(&(Symbol::new(&e, "bal"), time, holder), &balance);
    }
    pub fn set_supply(e: Env, time: u64, supply: i128) {
        e.storage().persistent().set(&(Symbol::new(&e, "supply"), time), &supply);
    }
}

#[contractimpl]
impl SnapshotReader for MockSnapshotEngine {
    fn snapshot_exists(e: Env, time: u64) -> bool {
        e.storage().persistent().get(&(Symbol::new(&e, "exists"), time)).unwrap_or(false)
    }
    fn snapshot_balance_of_exact(e: Env, time: u64, holder: Address) -> i128 {
        e.storage().persistent().get(&(Symbol::new(&e, "bal"), time, holder)).unwrap()
    }
    fn snapshot_total_supply_exact(e: Env, time: u64) -> i128 {
        e.storage().persistent().get(&(Symbol::new(&e, "supply"), time)).unwrap()
    }
    fn bound_token(e: Env) -> Address {
        e.storage().persistent().get(&Symbol::new(&e, "token")).unwrap()
    }
}

// ---------------------------------------------------------------------------
// Mock CMTAT token — the other half of the binding V-1's guard walks
// ---------------------------------------------------------------------------
//
// The vault's engine check is a round trip: engine -> `bound_token` ->
// `snapshot_engine`, required to come back to the engine it started from. So
// the harness needs a token, and the mock engine needs to name it, which is
// why every test in this file goes through `deploy` rather than registering
// the engine itself.
//
// `set_snapshot_engine` here is what a real token's `set_snapshot_engine`
// does, and it is what `orphan_engine` uses to reproduce V-1: point the token
// somewhere else and the vault's engine is no longer current.

#[contract]
struct MockToken;

#[contractimpl]
impl MockToken {
    /// Stamps `bound_since` from the ledger clock, exactly as the real token's
    /// `set_engine` does — including on a *re*-attachment, which is the case
    /// SN-14 exists for.
    pub fn set_snapshot_engine(e: Env, engine: Option<Address>) {
        e.storage().persistent().set(&Symbol::new(&e, "engine"), &engine);
        e.storage().persistent().set(&Symbol::new(&e, "since"), &e.ledger().timestamp());
    }
    pub fn snapshot_engine(e: Env) -> Option<Address> {
        e.storage().persistent().get(&Symbol::new(&e, "engine")).unwrap_or(None)
    }
    pub fn snapshot_engine_bound_since(e: Env) -> Option<u64> {
        e.storage().persistent().get(&Symbol::new(&e, "since"))
    }
}

// ---------------------------------------------------------------------------
// Role provider mock, matching `rule-engine`'s own copy
// ---------------------------------------------------------------------------

#[contract]
struct MockRoleProvider;

#[contractimpl]
impl MockRoleProvider {
    pub fn set_role(e: Env, account: Address, role_id: u64, granted: bool) {
        e.storage().persistent().set(&(account, role_id), &granted);
    }
    pub fn has_role(e: Env, account: Address, role_id: u64) -> bool {
        e.storage().persistent().get(&(account, role_id)).unwrap_or(false)
    }
}

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

struct World {
    env: Env,
    vault: Address,
    owner: Address,
    provider: Option<Address>,
    cmtat: Address,
    /// The token the mock engine names as its own, and which names the engine
    /// back. `orphan_engine` breaks that second half.
    token: Address,
}

fn deploy(with_provider: bool) -> World {
    let env = Env::default();
    env.mock_all_auths();
    let owner = Address::generate(&env);
    let provider = if with_provider { Some(env.register(MockRoleProvider, ())) } else { None };
    let token = env.register(MockToken, ());
    let cmtat = env.register(MockSnapshotEngine, ());
    // Bound both ways, which is the healthy state every test but the V-1 ones
    // assumes: the engine names the token, the token names the engine.
    env.as_contract(&cmtat, || {
        env.storage().persistent().set(&Symbol::new(&env, "token"), &token);
    });
    env.as_contract(&token, || {
        MockToken::set_snapshot_engine(env.clone(), Some(cmtat.clone()));
    });
    let vault =
        env.register(DistributionVaultContract, (owner.clone(), provider.clone(), cmtat.clone()));
    World { env, vault, owner, provider, cmtat, token }
}

/// Point the token at a *different* engine, leaving the vault bound to the old
/// one. This is `set_snapshot_engine` on a real token (D-53) and it is the
/// sanctioned operation that opens V-1.
fn orphan_engine(w: &World) {
    let other = Address::generate(&w.env);
    w.env.as_contract(&w.token, || {
        MockToken::set_snapshot_engine(w.env.clone(), Some(other));
    });
}

fn grant(w: &World, account: &Address, role_id: u64) {
    let provider = w.provider.as_ref().expect("built without a role provider");
    w.env.as_contract(provider, || {
        MockRoleProvider::set_role(w.env.clone(), account.clone(), role_id, true);
    });
}

fn set_snapshot(w: &World, time: u64, exists: bool) {
    w.env.as_contract(&w.cmtat, || {
        MockSnapshotEngine::set_snapshot_exists(w.env.clone(), time, exists)
    });
}

fn set_balance(w: &World, time: u64, holder: &Address, balance: i128) {
    w.env.as_contract(&w.cmtat, || {
        MockSnapshotEngine::set_balance(w.env.clone(), time, holder.clone(), balance)
    });
}

fn set_supply(w: &World, time: u64, supply: i128) {
    w.env.as_contract(&w.cmtat, || MockSnapshotEngine::set_supply(w.env.clone(), time, supply));
}

/// Move the ledger clock to `time`. `TestEnv::default()`/`deploy` starts at
/// timestamp 0, so a test needing a moment before "now" must call this first
/// — advancing rather than subtracting avoids an underflow.
fn advance_to(w: &World, time: u64) {
    w.env.ledger().set_timestamp(time);
}

/// A fresh Stellar Asset Contract to use as a settlement token, and its
/// admin.
fn settlement_token(w: &World) -> (Address, Address) {
    let admin = Address::generate(&w.env);
    let sac = w.env.register_stellar_asset_contract_v2(admin.clone());
    (sac.address(), admin)
}

// `admin` is not read: the client mints against the SAC's own stored admin,
// authorised implicitly under `mock_all_auths`. Taken as a parameter anyway
// so every call site reads as "mint from this token's admin", matching how
// `settlement_token` hands the pair back.
fn mint(e: &Env, token: &Address, _admin: &Address, to: &Address, amount: i128) {
    token::StellarAssetClient::new(e, token).mint(to, &amount);
}

/// Create a distribution at `snapshot_time = 100` (marked scheduled) for
/// `amount`, on a fresh settlement token. Returns the id, the settlement
/// token and its admin.
fn seed_distribution(w: &World, amount: i128) -> (u64, Address, Address) {
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, admin) = settlement_token(w);
    set_snapshot(w, 100, true);
    let id = client.create_distribution(&w.owner, &settlement, &100, &amount, &None);
    (id, settlement, admin)
}

// ---------------------------------------------------------------------------
// Construction and ownership
// ---------------------------------------------------------------------------

#[test]
fn constructor_records_the_token_and_owner() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    assert_eq!(client.owner(), w.owner);
    assert_eq!(client.snapshot_engine(), w.cmtat);
    assert_eq!(client.role_provider(), None);
    assert_eq!(client.distribution_count(), 0);
}

#[test]
fn ownership_transfer_needs_acceptance() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);

    client.transfer_ownership(&w.owner, &alice, &(client.env.ledger().sequence() + 1_000));
    assert_eq!(client.owner(), w.owner);
    assert_eq!(client.pending_owner(), Some(alice.clone()));

    client.accept_ownership(&alice);
    assert_eq!(client.owner(), alice);
    assert_eq!(client.pending_owner(), None);
}

#[test]
fn ownership_transfer_rejects_a_non_owner() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let outsider = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    assert_eq!(
        client.try_transfer_ownership(&outsider, &alice, &(client.env.ledger().sequence() + 1_000)),
        Err(Ok(Error::Unauthorised))
    );
}

// The deadline and the withdrawal are `cmtat_types::ownership`'s, tested in
// full in `document-registry`; this checks that they reach this contract's own
// error codes.
#[test]
fn ownership_offer_deadline_errors_carry_this_contracts_codes() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    w.env.ledger().set_sequence_number(w.env.ledger().sequence() + 100);
    let seq = w.env.ledger().sequence();

    assert_eq!(
        client.try_transfer_ownership(&w.owner, &alice, &(seq - 1)),
        Err(Ok(Error::InvalidLiveUntilLedger))
    );
    client.transfer_ownership(&w.owner, &alice, &(seq + 10));
    client.transfer_ownership(&w.owner, &alice, &0);
    assert_eq!(client.pending_owner(), None);

    client.transfer_ownership(&w.owner, &alice, &(seq + 10));
    w.env.ledger().set_sequence_number(seq + 11);
    assert_eq!(client.try_accept_ownership(&alice), Err(Ok(Error::TransferExpired)));
    assert_eq!(client.owner(), w.owner);
}

#[test]
fn role_provider_can_be_replaced_and_removed_by_the_owner() {
    let w = deploy(true);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let original = client.role_provider().expect("provider configured");
    let replacement = w.env.register(MockRoleProvider, ());

    client.set_role_provider(&w.owner, &Some(replacement.clone()));
    assert_eq!(client.role_provider(), Some(replacement));
    assert_ne!(client.role_provider(), Some(original));

    client.set_role_provider(&w.owner, &None);
    assert_eq!(client.role_provider(), None);
}

// ---------------------------------------------------------------------------
// create_distribution — item 27
// ---------------------------------------------------------------------------

#[test]
fn create_records_the_settlement_token() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);
    set_snapshot(&w, 100, true);

    let id = client.create_distribution(&w.owner, &settlement, &100, &1_000, &None);
    assert_eq!(client.distribution(&id).settlement_token, settlement);
}

#[test]
fn create_records_the_amount() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);
    set_snapshot(&w, 100, true);

    let id = client.create_distribution(&w.owner, &settlement, &100, &1_000, &None);
    assert_eq!(client.distribution(&id).amount, 1_000);
}

#[test]
fn create_returns_incrementing_ids() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);
    set_snapshot(&w, 100, true);

    let first = client.create_distribution(&w.owner, &settlement, &100, &10, &None);
    let second = client.create_distribution(&w.owner, &settlement, &100, &20, &None);
    assert_eq!(first, 0);
    assert_eq!(second, 1);
}

#[test]
fn create_accepts_a_still_pending_snapshot_time() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);
    // A time not yet reached — item 27 explicitly permits a future snapshot.
    // The mock answering `true` regardless of "now" is exactly what a still-
    // pending scheduled snapshot looks like from this vault's perspective.
    set_snapshot(&w, 999_999, true);

    let id = client.create_distribution(&w.owner, &settlement, &999_999, &10, &None);
    assert_eq!(client.distribution(&id).snapshot_time, 999_999);
}

#[test]
fn create_rejects_a_time_that_is_not_a_scheduled_snapshot() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);
    // Never marked scheduled.

    assert_eq!(
        client.try_create_distribution(&w.owner, &settlement, &100, &10, &None),
        Err(Ok(Error::SnapshotNotScheduled))
    );
}

#[test]
fn create_rejects_zero_amount() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);
    set_snapshot(&w, 100, true);

    assert_eq!(
        client.try_create_distribution(&w.owner, &settlement, &100, &0, &None),
        Err(Ok(Error::InvalidAmount))
    );
}

#[test]
fn create_rejects_negative_amount() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);
    set_snapshot(&w, 100, true);

    assert_eq!(
        client.try_create_distribution(&w.owner, &settlement, &100, &-1, &None),
        Err(Ok(Error::InvalidAmount))
    );
}

#[test]
fn create_rejects_a_deadline_at_or_before_the_snapshot_time() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);
    set_snapshot(&w, 100, true);

    assert_eq!(
        client.try_create_distribution(&w.owner, &settlement, &100, &10, &Some(100)),
        Err(Ok(Error::ClaimDeadlineBeforeSnapshot)),
        "a deadline equal to the snapshot time must be rejected"
    );
    assert_eq!(
        client.try_create_distribution(&w.owner, &settlement, &100, &10, &Some(50)),
        Err(Ok(Error::ClaimDeadlineBeforeSnapshot)),
        "a deadline before the snapshot time must be rejected"
    );
}

#[test]
fn create_accepts_no_deadline() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);
    set_snapshot(&w, 100, true);

    let id = client.create_distribution(&w.owner, &settlement, &100, &10, &None);
    assert_eq!(client.distribution(&id).claim_deadline, None);
}

#[test]
fn two_distributions_may_share_a_record_date() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);
    set_snapshot(&w, 100, true);

    let first = client.create_distribution(&w.owner, &settlement, &100, &10, &None);
    let second = client.create_distribution(&w.owner, &settlement, &100, &20, &None);
    assert_ne!(first, second);
    assert_eq!(client.distribution(&first).snapshot_time, 100);
    assert_eq!(client.distribution(&second).snapshot_time, 100);
}

#[test]
fn two_distributions_may_name_different_settlement_tokens() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement_a, _admin_a) = settlement_token(&w);
    let (settlement_b, _admin_b) = settlement_token(&w);
    set_snapshot(&w, 100, true);

    let first = client.create_distribution(&w.owner, &settlement_a, &100, &10, &None);
    let second = client.create_distribution(&w.owner, &settlement_b, &100, &10, &None);
    assert_eq!(client.distribution(&first).settlement_token, settlement_a);
    assert_eq!(client.distribution(&second).settlement_token, settlement_b);
}

// ---------------------------------------------------------------------------
// deposit — item 29
// ---------------------------------------------------------------------------

#[test]
fn deposit_moves_exactly_the_declared_amount_into_the_vault() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (id, settlement, admin) = seed_distribution(&w, 1_000);
    mint(&w.env, &settlement, &admin, &w.owner, 1_000);

    client.deposit(&w.owner, &id);

    let token_client = token::TokenClient::new(&w.env, &settlement);
    assert_eq!(token_client.balance(&w.vault), 1_000);
    assert_eq!(token_client.balance(&w.owner), 0);
    assert_eq!(client.distribution(&id).state, DistributionState::Funded);
}

#[test]
fn deposit_rejects_a_second_deposit() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (id, settlement, admin) = seed_distribution(&w, 1_000);
    mint(&w.env, &settlement, &admin, &w.owner, 2_000);

    client.deposit(&w.owner, &id);
    assert_eq!(client.try_deposit(&w.owner, &id), Err(Ok(Error::AlreadyFunded)));
}

#[test]
fn deposit_rejects_an_unknown_distribution() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    assert_eq!(client.try_deposit(&w.owner, &999), Err(Ok(Error::DistributionNotFound)));
}

#[test]
fn deposit_fails_when_the_depositor_is_short() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (id, settlement, admin) = seed_distribution(&w, 1_000);
    mint(&w.env, &settlement, &admin, &w.owner, 500); // short of the declared 1,000

    let result = client.try_deposit(&w.owner, &id);
    assert!(result.is_err(), "an underfunded depositor must not be able to fund the distribution");
    assert_eq!(
        client.distribution(&id).state,
        DistributionState::Created,
        "a failed deposit must not leave the distribution funded"
    );
}

// ---------------------------------------------------------------------------
// Authorisation — create_distribution
//
// Mirrors `rule-engine/src/test.rs`'s own block: "correct role succeeds",
// "a different (non-ADMIN) role fails", both with a role provider configured
// and with none (owner-only).
// ---------------------------------------------------------------------------

#[test]
fn create_distribution_succeeds_for_the_operator_role() {
    let w = deploy(true);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::DISTRIBUTION_OPERATOR);
    let (settlement, _admin) = settlement_token(&w);
    set_snapshot(&w, 100, true);

    let id = client.create_distribution(&caller, &settlement, &100, &10, &None);
    assert_eq!(client.distribution(&id).amount, 10);
}

#[test]
fn create_distribution_rejects_a_caller_holding_an_unrelated_role() {
    let w = deploy(true);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let caller = Address::generate(&w.env);
    // A real role, just the wrong one for this entry point — and deliberately
    // not ADMIN, which would pass every check and prove nothing about
    // DISTRIBUTION_OPERATOR specifically.
    grant(&w, &caller, roles::DISTRIBUTION_DEPOSITOR);
    let (settlement, _admin) = settlement_token(&w);
    set_snapshot(&w, 100, true);

    assert_eq!(
        client.try_create_distribution(&caller, &settlement, &100, &10, &None),
        Err(Ok(Error::Unauthorised))
    );
}

#[test]
fn create_distribution_owner_only_succeeds_for_the_owner() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);
    set_snapshot(&w, 100, true);

    let id = client.create_distribution(&w.owner, &settlement, &100, &10, &None);
    assert_eq!(client.distribution(&id).amount, 10);
}

#[test]
fn create_distribution_owner_only_rejects_an_outsider() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let outsider = Address::generate(&w.env);
    let (settlement, _admin) = settlement_token(&w);
    set_snapshot(&w, 100, true);

    assert_eq!(
        client.try_create_distribution(&outsider, &settlement, &100, &10, &None),
        Err(Ok(Error::Unauthorised))
    );
}

// **Which** address `require_role` authenticates for `create_distribution` —
// the caller, not the owner. Every other test in this file runs under
// `mock_all_auths`, where a `require_auth` succeeds whoever it names, so the
// "rejects an outsider" tests above prove the *role gate* fired and say
// nothing about which address was actually asked to authorise. Only a
// targeted `MockAuth` naming one address distinguishes that — see
// `rule-engine/src/test.rs`'s `require_role_authenticates_the_caller_not_the_owner`
// for the same property pinned there.
#[test]
fn create_distribution_authenticates_the_caller_not_the_owner() {
    let w = deploy(true);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let operator = Address::generate(&w.env);
    grant(&w, &operator, roles::DISTRIBUTION_OPERATOR);
    let (settlement, _admin) = settlement_token(&w);
    set_snapshot(&w, 100, true);

    let args: soroban_sdk::Vec<soroban_sdk::Val> =
        (operator.clone(), settlement.clone(), 100u64, 10i128, Option::<u64>::None)
            .into_val(&w.env);

    // Only the owner authorises. `operator` holds the role, so the role check
    // passes — the call must still fail, because `operator`'s own
    // authorisation was never obtained.
    let refused = client
        .mock_auths(&[MockAuth {
            address: &w.owner,
            invoke: &MockAuthInvoke {
                contract: &w.vault,
                fn_name: "create_distribution",
                args: args.clone(),
                sub_invokes: &[],
            },
        }])
        .try_create_distribution(&operator, &settlement, &100, &10, &None);
    assert!(
        matches!(refused, Err(Err(_))),
        "authorising only the owner must not permit a call made by the operator; got {:?}",
        refused
    );

    // Only the caller authorises: must succeed.
    client
        .mock_auths(&[MockAuth {
            address: &operator,
            invoke: &MockAuthInvoke {
                contract: &w.vault,
                fn_name: "create_distribution",
                args,
                sub_invokes: &[],
            },
        }])
        .create_distribution(&operator, &settlement, &100, &10, &None);
}

// ---------------------------------------------------------------------------
// Authorisation — deposit
// ---------------------------------------------------------------------------

#[test]
fn deposit_succeeds_for_the_depositor_role() {
    let w = deploy(true);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let operator = Address::generate(&w.env);
    grant(&w, &operator, roles::DISTRIBUTION_OPERATOR);
    let (settlement, admin) = settlement_token(&w);
    set_snapshot(&w, 100, true);
    let id = client.create_distribution(&operator, &settlement, &100, &1_000, &None);

    let depositor = Address::generate(&w.env);
    grant(&w, &depositor, roles::DISTRIBUTION_DEPOSITOR);
    mint(&w.env, &settlement, &admin, &depositor, 1_000);

    client.deposit(&depositor, &id);
    assert_eq!(client.distribution(&id).state, DistributionState::Funded);
}

#[test]
fn deposit_rejects_a_caller_holding_an_unrelated_role() {
    let w = deploy(true);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let operator = Address::generate(&w.env);
    grant(&w, &operator, roles::DISTRIBUTION_OPERATOR);
    let (settlement, admin) = settlement_token(&w);
    set_snapshot(&w, 100, true);
    let id = client.create_distribution(&operator, &settlement, &100, &1_000, &None);

    // A real role, just the wrong one for `deposit` — and deliberately not
    // ADMIN.
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::DISTRIBUTION_OPERATOR);
    mint(&w.env, &settlement, &admin, &caller, 1_000);

    assert_eq!(client.try_deposit(&caller, &id), Err(Ok(Error::Unauthorised)));
}

#[test]
fn deposit_owner_only_succeeds_for_the_owner() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (id, settlement, admin) = seed_distribution(&w, 500);
    mint(&w.env, &settlement, &admin, &w.owner, 500);

    client.deposit(&w.owner, &id);
    assert_eq!(client.distribution(&id).state, DistributionState::Funded);
}

#[test]
fn deposit_owner_only_rejects_an_outsider() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (id, settlement, admin) = seed_distribution(&w, 500);
    let outsider = Address::generate(&w.env);
    mint(&w.env, &settlement, &admin, &outsider, 500);

    assert_eq!(client.try_deposit(&outsider, &id), Err(Ok(Error::Unauthorised)));
}

// **Which** address `deposit` authenticates — the depositor, not merely
// someone. Every other `deposit` test runs under `mock_all_auths`, which is
// blind to identity. `deposit` calls `require_role` and then the settlement
// token's own `transfer`, both of which authenticate `caller` — so an
// `e.auths()` assertion after a normal call, rather than a full `MockAuth`
// tree covering both invocations, is what pins the property without
// duplicating the token's own auth wiring.
#[test]
fn deposit_authenticates_the_depositor_not_another_role_holder() {
    let w = deploy(true);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let operator = Address::generate(&w.env);
    grant(&w, &operator, roles::DISTRIBUTION_OPERATOR);
    let (settlement, admin) = settlement_token(&w);
    set_snapshot(&w, 100, true);
    let id = client.create_distribution(&operator, &settlement, &100, &500, &None);

    let depositor = Address::generate(&w.env);
    grant(&w, &depositor, roles::DISTRIBUTION_DEPOSITOR);
    mint(&w.env, &settlement, &admin, &depositor, 500);

    client.deposit(&depositor, &id);

    let deposit_fn = Symbol::new(&w.env, "deposit");
    let authorised_by_depositor = w.env.auths().iter().any(|(address, invocation)| {
        *address == depositor
            && matches!(
                &invocation.function,
                AuthorizedFunction::Contract((contract, name, _))
                    if *contract == w.vault && *name == deposit_fn
            )
    });
    assert!(
        authorised_by_depositor,
        "expected `depositor`, not `operator` or the owner, to appear as the address that \
         authorised `deposit`"
    );
}

// ===========================================================================
// Eligibility (item 28) and claim (item 30)
// ===========================================================================

/// [`seed_distribution`], funded: mints `amount` to the owner and deposits
/// it, leaving the distribution in state `Funded`.
fn seed_funded(w: &World, amount: i128) -> (u64, Address, Address) {
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (id, settlement, admin) = seed_distribution(w, amount);
    mint(&w.env, &settlement, &admin, &w.owner, amount);
    client.deposit(&w.owner, &id);
    (id, settlement, admin)
}

/// [`seed_funded`], moved past `snapshot_time = 100` with the given holder
/// balances and total supply set, and opened for claims. No claim deadline —
/// see [`seed_opened_with_deadline`] for the cases that need one (`reclaim`).
fn seed_opened(
    w: &World,
    amount: i128,
    supply: i128,
    balances: &[(&Address, i128)],
) -> (u64, Address, Address) {
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (id, settlement, admin) = seed_funded(w, amount);
    set_supply(w, 100, supply);
    for (holder, balance) in balances {
        set_balance(w, 100, holder, *balance);
    }
    advance_to(w, 101);
    client.open_claims(&w.owner, &id);
    (id, settlement, admin)
}

/// [`seed_opened`], with an explicit `claim_deadline` — `reclaim`'s gate is
/// `claim_deadline.is_some()`, which `seed_distribution`'s always-`None`
/// deadline can never satisfy.
fn seed_opened_with_deadline(
    w: &World,
    amount: i128,
    supply: i128,
    balances: &[(&Address, i128)],
    deadline: u64,
) -> (u64, Address, Address) {
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, admin) = settlement_token(w);
    set_snapshot(w, 100, true);
    let id = client.create_distribution(&w.owner, &settlement, &100, &amount, &Some(deadline));
    mint(&w.env, &settlement, &admin, &w.owner, amount);
    client.deposit(&w.owner, &id);
    set_supply(w, 100, supply);
    for (holder, balance) in balances {
        set_balance(w, 100, holder, *balance);
    }
    advance_to(w, 101);
    client.open_claims(&w.owner, &id);
    (id, settlement, admin)
}

// ---------------------------------------------------------------------------
// set_eligibility / is_eligible — item 28, one flag per account
// ---------------------------------------------------------------------------

/// Has the vault a persistent entry under `key`?
fn stored(w: &World, key: &crate::storage::DataKey) -> bool {
    w.env.as_contract(&w.vault, || w.env.storage().persistent().has(key))
}

#[test]
fn accounts_are_eligible_by_default() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    assert!(client.is_eligible(&alice));
    assert!(!stored(&w, &crate::storage::DataKey::Ineligible(alice)));
}

#[test]
fn set_eligibility_excludes_and_readmits() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let key = crate::storage::DataKey::Ineligible(alice.clone());

    client.set_eligibility(&w.owner, &alice, &false);
    assert!(!client.is_eligible(&alice));
    assert!(stored(&w, &key));

    // Re-admission removes the entry: absent and eligible read the same.
    client.set_eligibility(&w.owner, &alice, &true);
    assert!(client.is_eligible(&alice));
    assert!(!stored(&w, &key));
}

#[test]
fn set_eligibility_rejects_excluding_an_already_excluded_account() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    client.set_eligibility(&w.owner, &alice, &false);
    assert_eq!(
        client.try_set_eligibility(&w.owner, &alice, &false),
        Err(Ok(Error::AlreadyIneligible))
    );
}

#[test]
fn set_eligibility_rejects_readmitting_an_account_not_excluded() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    assert_eq!(client.try_set_eligibility(&w.owner, &alice, &true), Err(Ok(Error::NotIneligible)));
}

/// No cap: each exclusion is its own entry, and nothing reads them all.
#[test]
fn any_number_of_accounts_can_be_excluded() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    for _ in 0..200 {
        let account = Address::generate(&w.env);
        client.set_eligibility(&w.owner, &account, &false);
        assert!(!client.is_eligible(&account));
    }
}

// ---------------------------------------------------------------------------
// open_claims — the created-snapshot gate and the denominator
// ---------------------------------------------------------------------------

#[test]
fn open_claims_rejects_a_distribution_still_created() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (id, ..) = seed_distribution(&w, 1_000);
    advance_to(&w, 101);
    assert_eq!(client.try_open_claims(&w.owner, &id), Err(Ok(Error::NotFunded)));
}

#[test]
fn open_claims_rejects_a_second_call() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let (id, ..) = seed_opened(&w, 1_000, 1_000, &[(&alice, 1_000)]);
    assert_eq!(client.try_open_claims(&w.owner, &id), Err(Ok(Error::AlreadyOpen)));
}

/// The token resolves a
/// scheduled-but-not-yet-reached time to the holder's *current* balance
/// (`cmtat_types::SnapshotReader`'s doc comment), so without this check
/// `open_claims` could fix a denominator and every payout against figures
/// that have not actually crystallised.
#[test]
fn open_claims_rejects_a_snapshot_whose_time_has_not_yet_passed() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (id, ..) = seed_funded(&w, 1_000);
    set_supply(&w, 100, 1_000);
    // Never advanced past `snapshot_time = 100` — still at timestamp 0.
    assert_eq!(client.try_open_claims(&w.owner, &id), Err(Ok(Error::SnapshotNotYetCreated)));
}

/// The pending queue stays mutable up to the moment its time passes
/// (`schedule_snapshot`'s own contract), so a time that named a scheduled
/// snapshot at `create_distribution` may not any longer by `open_claims`.
#[test]
fn open_claims_rejects_a_snapshot_unscheduled_between_create_and_open() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (id, ..) = seed_funded(&w, 1_000);
    set_supply(&w, 100, 1_000);
    advance_to(&w, 101);
    set_snapshot(&w, 100, false);
    assert_eq!(client.try_open_claims(&w.owner, &id), Err(Ok(Error::SnapshotNotScheduled)));
}

#[test]
fn open_claims_rejects_a_snapshot_with_no_supply() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (id, ..) = seed_funded(&w, 1_000);
    set_supply(&w, 100, 0);
    advance_to(&w, 101);
    assert_eq!(client.try_open_claims(&w.owner, &id), Err(Ok(Error::NoSnapshotSupply)));
}

/// The denominator is the snapshot's whole supply, excluded holders included.
#[test]
fn open_claims_divides_by_the_whole_snapshot_supply_and_emits() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let (id, ..) = seed_funded(&w, 1_000);
    set_supply(&w, 100, 900);
    set_balance(&w, 100, &alice, 300);
    set_balance(&w, 100, &bob, 600);
    client.set_eligibility(&w.owner, &bob, &false);
    advance_to(&w, 101);
    client.open_claims(&w.owner, &id);
    assert_eq!(client.distribution(&id).snapshot_supply, 900);
    assert_eq!(client.distribution(&id).state, DistributionState::Open);
}

/// Every holder excluded still opens: the shares stay in the vault.
#[test]
fn open_claims_succeeds_with_every_holder_excluded() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    client.set_eligibility(&w.owner, &alice, &false);
    let (id, ..) = seed_opened(&w, 1_000, 1_000, &[(&alice, 1_000)]);
    assert_eq!(client.distribution(&id).snapshot_supply, 1_000);
    assert_eq!(client.try_claim(&alice, &id), Err(Ok(Error::NotEligible)));
}

// ---------------------------------------------------------------------------
// An excluded share — held, paid on re-admission, swept by reclaim
// ---------------------------------------------------------------------------

/// The other holders are paid their own share, not the excluded one's, and
/// the excluded share stays in the vault.
#[test]
fn an_excluded_share_stays_in_the_vault() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let carol = Address::generate(&w.env);
    client.set_eligibility(&w.owner, &carol, &false);
    let (id, settlement, _admin) =
        seed_opened(&w, 900, 900, &[(&alice, 300), (&bob, 300), (&carol, 300)]);

    assert_eq!(client.claimable(&id, &carol), 0);
    assert_eq!(client.try_claim(&carol, &id), Err(Ok(Error::NotEligible)));
    assert_eq!(client.claim(&alice, &id), 300);
    assert_eq!(client.claim(&bob, &id), 300);
    assert_eq!(token::TokenClient::new(&w.env, &settlement).balance(&w.vault), 300);
}

/// Excluded when claims opened, re-admitted later: paid the share kept for
/// them.
#[test]
fn an_excluded_holder_readmitted_after_open_is_paid_their_share() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let carol = Address::generate(&w.env);
    client.set_eligibility(&w.owner, &carol, &false);
    let (id, settlement, _admin) = seed_opened(&w, 900, 900, &[(&alice, 600), (&carol, 300)]);
    assert_eq!(client.try_claim(&carol, &id), Err(Ok(Error::NotEligible)));

    client.set_eligibility(&w.owner, &carol, &true);
    assert_eq!(client.claimable(&id, &carol), 300);
    assert_eq!(client.claim(&carol, &id), 300);
    assert_eq!(client.claim(&alice, &id), 600);
    assert_eq!(token::TokenClient::new(&w.env, &settlement).balance(&w.vault), 0);
}

/// Excluded after claims opened and before claiming: refused, and the rate
/// the others are paid does not move.
#[test]
fn a_holder_excluded_after_open_is_refused_and_the_rate_does_not_move() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let carol = Address::generate(&w.env);
    let (id, ..) = seed_opened(&w, 900, 900, &[(&alice, 300), (&bob, 300), (&carol, 300)]);

    let alice_paid = client.claim(&alice, &id);
    client.set_eligibility(&w.owner, &carol, &false);
    assert_eq!(client.try_claim(&carol, &id), Err(Ok(Error::NotEligible)));
    assert_eq!(client.claim(&bob, &id), alice_paid);
}

/// Excluded after already claiming: nothing to undo, and nothing fails.
#[test]
fn excluding_a_holder_who_already_claimed_changes_nothing() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let (id, settlement, _admin) = seed_opened(&w, 900, 900, &[(&alice, 900)]);
    assert_eq!(client.claim(&alice, &id), 900);

    client.set_eligibility(&w.owner, &alice, &false);
    assert!(client.has_claimed(&id, &alice));
    assert_eq!(client.claimable(&id, &alice), 0);
    assert_eq!(token::TokenClient::new(&w.env, &settlement).balance(&alice), 900);
}

/// An excluded share not claimed by the deadline is swept by `reclaim` with
/// the rest of the residue.
#[test]
fn an_excluded_share_not_claimed_is_reclaimed_after_the_deadline() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let carol = Address::generate(&w.env);
    client.set_eligibility(&w.owner, &carol, &false);
    let (id, settlement, _admin) =
        seed_opened_with_deadline(&w, 900, 900, &[(&alice, 600), (&carol, 300)], 200);
    assert_eq!(client.claim(&alice, &id), 600);

    advance_to(&w, 201);
    let dest = Address::generate(&w.env);
    assert_eq!(client.reclaim(&w.owner, &id, &dest), 300);
    assert_eq!(token::TokenClient::new(&w.env, &settlement).balance(&dest), 300);
}

/// No order of exclusion, opening, claiming, pushing and re-admission pays out
/// more than the deposit: every share is computed against the same whole
/// supply, so the shares sum to at most the deposit whoever is paid.
#[test]
fn no_exclusion_pattern_pays_out_more_than_the_deposit() {
    // Holder balances at the snapshot, chosen so integer division leaves a
    // residue; supply 1,000 against a deposit of 997.
    const BALANCES: [i128; 4] = [101, 233, 299, 367];
    const AMOUNT: i128 = 997;
    // Each pattern: (excluded before open, toggled after open, by push?).
    for pattern in 0u32..64 {
        let w = deploy(false);
        let client = DistributionVaultContractClient::new(&w.env, &w.vault);
        let holders: std::vec::Vec<Address> =
            BALANCES.iter().map(|_| Address::generate(&w.env)).collect();
        for (i, holder) in holders.iter().enumerate() {
            if pattern & (1 << i) != 0 {
                client.set_eligibility(&w.owner, holder, &false);
            }
        }
        let balances: std::vec::Vec<(&Address, i128)> = holders.iter().zip(BALANCES).collect();
        let (id, settlement, _admin) = seed_opened(&w, AMOUNT, 1_000, &balances);

        // Pay half the holders, toggle everyone's flag, pay the rest by push.
        for holder in &holders[..2] {
            let _ = client.try_claim(holder, &id);
        }
        for holder in &holders {
            let eligible = client.is_eligible(holder);
            client.set_eligibility(&w.owner, holder, &!eligible);
        }
        let batch = Vec::from_slice(&w.env, &holders);
        if pattern & 16 != 0 {
            client.distribute(&w.owner, &id, &batch);
        } else {
            client.distribute_best_effort(&w.owner, &id, &batch);
        }
        if pattern & 32 != 0 {
            for holder in &holders {
                let eligible = client.is_eligible(holder);
                client.set_eligibility(&w.owner, holder, &!eligible);
                let _ = client.try_claim(holder, &id);
            }
        }

        let paid = client.distribution(&id).paid;
        let held = token::TokenClient::new(&w.env, &settlement).balance(&w.vault);
        assert!(paid <= AMOUNT, "pattern {pattern}: paid {paid} of {AMOUNT}");
        assert_eq!(held, AMOUNT - paid, "pattern {pattern}: the vault holds the rest");
    }
}

// ---------------------------------------------------------------------------
// claim — item 30
// ---------------------------------------------------------------------------

#[test]
fn claim_pays_pro_rata() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let (id, settlement, _admin) = seed_opened(&w, 900, 900, &[(&alice, 300), (&bob, 600)]);
    let paid = client.claim(&alice, &id);
    assert_eq!(paid, 300); // 900 * 300 / 900
    let token_client = token::TokenClient::new(&w.env, &settlement);
    assert_eq!(token_client.balance(&alice), 300);
    assert_eq!(client.distribution(&id).paid, 300);
}

#[test]
fn claim_rejects_a_double_claim() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let (id, ..) = seed_opened(&w, 1_000, 1_000, &[(&alice, 1_000)]);
    client.claim(&alice, &id);
    assert_eq!(client.try_claim(&alice, &id), Err(Ok(Error::AlreadyClaimed)));
}

#[test]
fn claim_rejects_while_created_or_funded() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);

    let (id_created, ..) = seed_distribution(&w, 1_000);
    assert_eq!(client.try_claim(&alice, &id_created), Err(Ok(Error::ClaimsNotOpen)));

    let (id_funded, ..) = seed_funded(&w, 1_000);
    assert_eq!(client.try_claim(&alice, &id_funded), Err(Ok(Error::ClaimsNotOpen)));
}

#[test]
fn claim_rejects_after_the_deadline() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let (id, ..) = seed_opened_with_deadline(&w, 1_000, 1_000, &[(&alice, 1_000)], 150);
    advance_to(&w, 151);
    assert_eq!(client.try_claim(&alice, &id), Err(Ok(Error::ClaimWindowClosed)));
}

// The symmetry `distribute` exists to keep: the operator push and the holder's
// own claim pay the same entitlement from the same frozen inputs, so they must
// agree about the deadline. Disagreeing would let a holder be refused at
// `deadline + 1` and paid at `deadline + 1` in the same breath, and would leave
// `distribute` racing `reclaim` for the same balance.
#[test]
fn distribute_rejects_after_the_deadline_exactly_as_claim_does() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let (id, ..) = seed_opened_with_deadline(&w, 1_000, 1_000, &[(&alice, 1_000)], 150);

    // One second before: both paths are open.
    advance_to(&w, 150);
    assert!(client.try_claim(&alice, &id).is_ok(), "the claim path is open at the deadline");

    let (id2, ..) = seed_opened_with_deadline(&w, 1_000, 1_000, &[(&alice, 1_000)], 300);
    advance_to(&w, 301);
    let holders = soroban_sdk::vec![&w.env, alice.clone()];
    assert_eq!(
        client.try_distribute(&w.owner, &id2, &holders),
        Err(Ok(Error::ClaimWindowClosed)),
        "distribute must refuse past the deadline on the same terms as claim"
    );
    assert_eq!(
        client.try_distribute_best_effort(&w.owner, &id2, &holders),
        Err(Ok(Error::ClaimWindowClosed))
    );
    assert_eq!(client.try_claim(&alice, &id2), Err(Ok(Error::ClaimWindowClosed)));
    assert_eq!(client.distribution(&id2).paid, 0, "nothing may be paid past the deadline");
}

#[test]
fn claim_rejects_no_snapshot_balance() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let outsider = Address::generate(&w.env);
    let (id, ..) = seed_opened(&w, 1_000, 1_000, &[(&alice, 1_000), (&outsider, 0)]);
    assert_eq!(client.try_claim(&outsider, &id), Err(Ok(Error::NoSnapshotBalance)));
}

/// The case the whole module exists for: entitlement crystallises at the
/// snapshot, so a holder who has since sold everything still claims their
/// snapshot share, and whoever bought from them — holding nothing at the
/// snapshot — claims nothing.
#[test]
fn a_holder_who_has_since_sold_still_claims_their_snapshot_share() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    // Alice held 300 of 900 at the snapshot; Bob held nothing then — he
    // bought only afterward.
    let (id, settlement, _admin) = seed_opened(&w, 900, 900, &[(&alice, 300), (&bob, 0)]);

    let paid = client.claim(&alice, &id);
    assert_eq!(paid, 300);
    assert_eq!(client.try_claim(&bob, &id), Err(Ok(Error::NoSnapshotBalance)));
    let token_client = token::TokenClient::new(&w.env, &settlement);
    assert_eq!(token_client.balance(&bob), 0);
}

// ---------------------------------------------------------------------------
// distribute
// ---------------------------------------------------------------------------

#[test]
fn distribute_skips_claimed_and_ineligible_holders_without_aborting() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let carol = Address::generate(&w.env);
    client.set_eligibility(&w.owner, &carol, &false);
    let (id, settlement, _admin) =
        seed_opened(&w, 900, 900, &[(&alice, 300), (&bob, 300), (&carol, 300)]);
    client.claim(&alice, &id);

    let holders = Vec::from_array(&w.env, [alice.clone(), bob.clone(), carol.clone()]);
    client.distribute(&w.owner, &id, &holders);

    let token_client = token::TokenClient::new(&w.env, &settlement);
    assert_eq!(token_client.balance(&alice), 300, "untouched by distribute — already self-claimed");
    assert_eq!(token_client.balance(&bob), 300, "paid by distribute");
    assert_eq!(token_client.balance(&carol), 0, "skipped: ineligible");
    assert_eq!(token_client.balance(&w.vault), 300, "carol's share stays in the vault");
    assert!(client.has_claimed(&id, &bob));
}

/// Both pushes read the flag when they pay, not when claims opened: a holder
/// excluded after opening is skipped, and one re-admitted after opening is
/// paid, by either path.
#[test]
fn both_pushes_follow_the_flag_as_it_stands_at_payout() {
    for best_effort in [false, true] {
        let w = deploy(false);
        let client = DistributionVaultContractClient::new(&w.env, &w.vault);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        client.set_eligibility(&w.owner, &bob, &false);
        let (id, settlement, _admin) = seed_opened(&w, 600, 600, &[(&alice, 300), (&bob, 300)]);
        client.set_eligibility(&w.owner, &alice, &false);
        client.set_eligibility(&w.owner, &bob, &true);

        let holders = Vec::from_array(&w.env, [alice.clone(), bob.clone()]);
        if best_effort {
            client.distribute_best_effort(&w.owner, &id, &holders);
        } else {
            client.distribute(&w.owner, &id, &holders);
        }

        let token_client = token::TokenClient::new(&w.env, &settlement);
        assert_eq!(token_client.balance(&alice), 0, "excluded after open: {best_effort}");
        assert_eq!(token_client.balance(&bob), 300, "re-admitted after open: {best_effort}");
        assert!(!client.has_claimed(&id, &alice));
    }
}

// ---------------------------------------------------------------------------
// distribute and distribute_best_effort — a holder the token will not pay
// ---------------------------------------------------------------------------
//
// The two push paths differ only here, as `IncomeVault` v2's do: `distribute`
// is all or nothing, `distribute_best_effort` skips the holder and pays the
// rest.

/// The all-zero ed25519 key as a classic account. It has no trustline for any
/// asset, so a Stellar Asset Contract refuses to pay it (error 13).
const NO_TRUSTLINE_ACCOUNT: &str = "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF";

/// An opened 900-unit distribution against a supply of 900, as the seed
/// helpers build one, but keeping the
/// Stellar Asset Contract handle the seed helpers drop. Issuer flags and
/// per-holder authorization live on that handle.
fn opened_with_sac(
    w: &World,
    holders: &[(&Address, i128)],
    deadline: Option<u64>,
) -> (u64, soroban_sdk::testutils::StellarAssetContract) {
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let sac = w.env.register_stellar_asset_contract_v2(Address::generate(&w.env));
    set_snapshot(w, 100, true);
    let id = client.create_distribution(&w.owner, &sac.address(), &100, &900, &deadline);
    token::StellarAssetClient::new(&w.env, &sac.address()).mint(&w.owner, &900);
    client.deposit(&w.owner, &id);
    set_supply(w, 100, 900);
    for (holder, balance) in holders {
        set_balance(w, 100, holder, *balance);
    }
    advance_to(w, 101);
    client.open_claims(&w.owner, &id);
    (id, sac)
}

/// Revoke `holder`'s authorization for the settlement asset, as a regulated
/// issuer may. Needs the issuer's revocable flag, as on the network.
fn deauthorize(w: &World, sac: &soroban_sdk::testutils::StellarAssetContract, holder: &Address) {
    sac.issuer().set_flag(soroban_sdk::testutils::IssuerFlags::RevocableFlag);
    token::StellarAssetClient::new(&w.env, &sac.address()).set_authorized(holder, &false);
}

fn vault_emitted<E: soroban_sdk::Event>(w: &World, event: &E) -> bool {
    vault_emitted_by(&w.env, &w.vault, event)
}

fn vault_emitted_by<E: soroban_sdk::Event>(env: &Env, vault: &Address, event: &E) -> bool {
    use soroban_sdk::testutils::Events as _;
    env.events().all().events().contains(&event.to_xdr(env, vault))
}

fn skipped(w: &World, id: u64, holder: &Address, amount: i128, reason: u32) -> bool {
    vault_emitted(w, &crate::claim::PayoutSkipped { id, holder: holder.clone(), amount, reason })
}

#[test]
fn distribute_is_all_or_nothing_when_a_holder_has_no_trustline() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let unpayable = Address::from_str(&w.env, NO_TRUSTLINE_ACCOUNT);
    let (id, sac) = opened_with_sac(&w, &[(&alice, 450), (&unpayable, 450)], None);

    // The token's own error (13, trustline missing), passed through.
    assert_eq!(
        client.try_distribute(
            &w.owner,
            &id,
            &Vec::from_array(&w.env, [alice.clone(), unpayable.clone()])
        ),
        Err(Err(soroban_sdk::InvokeError::Contract(13)))
    );
    assert_eq!(
        token::TokenClient::new(&w.env, &sac.address()).balance(&alice),
        0,
        "nobody in the batch is paid, alice included"
    );
    assert!(!client.has_claimed(&id, &alice));
    assert_eq!(client.distribution(&id).paid, 0);
}

#[test]
fn distribute_is_all_or_nothing_when_a_holder_is_revoked() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let (id, sac) = opened_with_sac(&w, &[(&alice, 450), (&bob, 450)], None);
    deauthorize(&w, &sac, &bob);

    assert_eq!(
        client.try_distribute(
            &w.owner,
            &id,
            &Vec::from_array(&w.env, [alice.clone(), bob.clone()])
        ),
        Err(Err(soroban_sdk::InvokeError::Contract(11)))
    );
    assert_eq!(token::TokenClient::new(&w.env, &sac.address()).balance(&alice), 0);
    assert!(!client.has_claimed(&id, &alice));
}

// `distribute` records before it transfers, as `claim` does, so both emit
// `claimed` ahead of the settlement token's own `transfer` event; an indexer
// pairing the two by position sees one order for every holder-paid event.
#[test]
fn distribute_emits_claimed_before_the_token_transfer_as_claim_does() {
    use soroban_sdk::testutils::Events as _;
    use soroban_sdk::Event as _;
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let (id, _sac) = opened_with_sac(&w, &[(&alice, 900)], None);

    client.distribute(&w.owner, &id, &Vec::from_array(&w.env, [alice.clone()]));

    let all = w.env.events().all();
    let events = all.events();
    let claimed =
        crate::claim::Claimed { id, holder: alice.clone(), amount: 900 }.to_xdr(&w.env, &w.vault);
    let at_claimed = events.iter().position(|e| *e == claimed).expect("claimed");
    let at_transfer = events
        .iter()
        .position(|e| e.contract_id != claimed.contract_id)
        .expect("the token's transfer event");
    assert!(at_claimed < at_transfer, "claimed at {at_claimed}, transfer at {at_transfer}");
}

#[test]
fn best_effort_skips_a_holder_without_a_trustline_and_pays_the_rest() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let unpayable = Address::from_str(&w.env, NO_TRUSTLINE_ACCOUNT);
    let (id, sac) = opened_with_sac(&w, &[(&alice, 450), (&unpayable, 450)], None);

    let left = client.distribute_best_effort(
        &w.owner,
        &id,
        &Vec::from_array(&w.env, [alice.clone(), unpayable.clone()]),
    );

    // Events first: the test environment keeps only the latest call's.
    assert!(skipped(&w, id, &unpayable, 450, 13), "the token's error 13 is the reason");
    // `Claimed` before the transfer would announce a payment that never happened.
    assert!(!vault_emitted(
        &w,
        &crate::claim::Claimed { id, holder: unpayable.clone(), amount: 450 }
    ));
    assert!(
        vault_emitted(
            &w,
            &crate::claim::Distributed { id, caller: w.owner.clone(), holders_paid: 1 }
        ),
        "the skipped holder is not counted as paid"
    );
    assert_eq!(left, Vec::from_array(&w.env, [unpayable.clone()]), "returned to the caller");
    assert_eq!(
        token::TokenClient::new(&w.env, &sac.address()).balance(&alice),
        450,
        "paid, whatever happens to the holder next to her"
    );
    assert!(client.has_claimed(&id, &alice));
    assert!(!client.has_claimed(&id, &unpayable), "skipped, so still owed");
    assert_eq!(client.distribution(&id).paid, 450, "only the payment that landed counts");
}

#[test]
fn a_skipped_holder_can_claim_once_the_issuer_reauthorizes_them() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let (id, sac) = opened_with_sac(&w, &[(&alice, 450), (&bob, 450)], None);
    deauthorize(&w, &sac, &bob);

    client.distribute_best_effort(
        &w.owner,
        &id,
        &Vec::from_array(&w.env, [alice.clone(), bob.clone()]),
    );
    assert!(skipped(&w, id, &bob, 450, 11), "the token's error 11 is the reason");
    assert!(!client.has_claimed(&id, &bob));
    // `claim` pays through the same transfer, so it is refused for the same
    // reason until the cause is fixed — and refused without marking anything.
    // The asset's own error (11, balance deauthorized), not one of the vault's:
    // no vault code is 11, so it does not decode against the vault's enum.
    assert_eq!(client.try_claim(&bob, &id), Err(Err(soroban_sdk::InvokeError::Contract(11))));
    assert!(!client.has_claimed(&id, &bob));

    token::StellarAssetClient::new(&w.env, &sac.address()).set_authorized(&bob, &true);
    assert_eq!(client.claim(&bob, &id), 450);
    assert_eq!(token::TokenClient::new(&w.env, &sac.address()).balance(&bob), 450);
    assert_eq!(client.distribution(&id).paid, 900);
}

#[test]
fn a_skipped_holder_is_paid_by_a_later_push() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let bob = Address::generate(&w.env);
    let (id, sac) = opened_with_sac(&w, &[(&bob, 900)], None);
    deauthorize(&w, &sac, &bob);
    let batch = Vec::from_array(&w.env, [bob.clone()]);

    client.distribute_best_effort(&w.owner, &id, &batch);
    assert!(vault_emitted(
        &w,
        &crate::claim::Distributed { id, caller: w.owner.clone(), holders_paid: 0 }
    ));

    token::StellarAssetClient::new(&w.env, &sac.address()).set_authorized(&bob, &true);
    client.distribute(&w.owner, &id, &batch);
    assert!(vault_emitted(
        &w,
        &crate::claim::Distributed { id, caller: w.owner.clone(), holders_paid: 1 }
    ));
    assert!(client.has_claimed(&id, &bob));
    assert_eq!(token::TokenClient::new(&w.env, &sac.address()).balance(&bob), 900);
}

/// A classic `G...` account that exists on the test ledger, written the way
/// `register_stellar_asset_contract_v2` writes its issuer. The SAC's `trust`
/// needs the account to exist.
fn classic_account(w: &World, key: u8) -> Address {
    extern crate std;
    use soroban_sdk::xdr::{
        AccountEntry, AccountEntryExt, AccountId, LedgerEntry, LedgerEntryData, LedgerEntryExt,
        LedgerKey, LedgerKeyAccount, PublicKey, ScAddress, SequenceNumber, Thresholds, Uint256,
    };
    use soroban_sdk::TryFromVal;
    let id = AccountId(PublicKey::PublicKeyTypeEd25519(Uint256([key; 32])));
    let k = std::rc::Rc::new(LedgerKey::Account(LedgerKeyAccount { account_id: id.clone() }));
    let v = std::rc::Rc::new(LedgerEntry {
        data: LedgerEntryData::Account(AccountEntry {
            account_id: id.clone(),
            balance: 100_000_000,
            flags: 0,
            home_domain: Default::default(),
            inflation_dest: None,
            num_sub_entries: 0,
            seq_num: SequenceNumber(0),
            thresholds: Thresholds([1; 4]),
            signers: Default::default(),
            ext: AccountEntryExt::V0,
        }),
        last_modified_ledger_seq: 0,
        ext: LedgerEntryExt::V0,
    });
    w.env.host().add_ledger_entry(&k, &v, None).expect("account entry");
    Address::try_from_val(&w.env, &ScAddress::Account(id)).expect("a classic account")
}

// A *classic* account, trustlined through the SAC's own `trust` and then
// revoked: the case the network meets, where the other revocation tests here
// revoke a contract address's balance.
#[test]
fn best_effort_skips_a_revoked_classic_account() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let classic = classic_account(&w, 7);
    let (id, sac) = opened_with_sac(&w, &[(&alice, 450), (&classic, 450)], None);
    let admin = token::StellarAssetClient::new(&w.env, &sac.address());
    admin.trust(&classic);
    deauthorize(&w, &sac, &classic);

    let left = client.distribute_best_effort(
        &w.owner,
        &id,
        &Vec::from_array(&w.env, [alice.clone(), classic.clone()]),
    );

    assert!(skipped(&w, id, &classic, 450, 11), "revoked, not missing: 11, not 13");
    assert_eq!(left, Vec::from_array(&w.env, [classic.clone()]));
    admin.set_authorized(&classic, &true);
    assert_eq!(client.claim(&classic, &id), 450);
}

// The limit on the follow-up: a skipped share is still subject to the claim
// window, and `reclaim` sweeps it with the rest once the window closes.
#[test]
fn a_skipped_share_is_reclaimed_with_the_rest_after_the_deadline() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let (id, sac) = opened_with_sac(&w, &[(&alice, 450), (&bob, 450)], Some(200));
    deauthorize(&w, &sac, &bob);
    client.distribute_best_effort(
        &w.owner,
        &id,
        &Vec::from_array(&w.env, [alice.clone(), bob.clone()]),
    );

    advance_to(&w, 201);
    assert_eq!(client.try_claim(&bob, &id), Err(Ok(Error::ClaimWindowClosed)));
    let dest = Address::generate(&w.env);
    assert_eq!(client.reclaim(&w.owner, &id, &dest), 450, "bob's unpaid share");
}

/// A non-SAC settlement token with two switches: `set_returns_value` makes
/// `transfer` return `true` instead of nothing, as an upgraded token might —
/// `deposit` needs the void shape, hence the switch — and `set_refuses` makes it
/// refuse one recipient. It has no `authorized`, as no non-SAC token need.
#[contract]
struct ScriptedToken;

#[contractimpl]
impl ScriptedToken {
    pub fn set_returns_value(e: Env, on: bool) {
        e.storage().instance().set(&Symbol::new(&e, "returns"), &on);
    }
    pub fn set_refuses(e: Env, holder: Address) {
        e.storage().instance().set(&Symbol::new(&e, "refuses"), &holder);
    }
    pub fn mint(e: Env, to: Address, amount: i128) {
        let balance = Self::balance(e.clone(), to.clone());
        e.storage().persistent().set(&to, &(balance + amount));
    }
    pub fn balance(e: Env, id: Address) -> i128 {
        e.storage().persistent().get(&id).unwrap_or(0)
    }
    pub fn transfer(
        e: Env,
        from: Address,
        to: soroban_sdk::MuxedAddress,
        amount: i128,
    ) -> soroban_sdk::Val {
        let to = to.address();
        let refused: Option<Address> = e.storage().instance().get(&Symbol::new(&e, "refuses"));
        assert!(refused != Some(to.clone()), "refused");
        let from_balance = Self::balance(e.clone(), from.clone());
        assert!(from_balance >= amount, "insufficient");
        e.storage().persistent().set(&from, &(from_balance - amount));
        let to_balance = Self::balance(e.clone(), to.clone());
        e.storage().persistent().set(&to, &(to_balance + amount));
        let returns: bool =
            e.storage().instance().get(&Symbol::new(&e, "returns")).unwrap_or(false);
        if returns {
            true.into_val(&e)
        } else {
            soroban_sdk::Val::VOID.to_val()
        }
    }
}

/// Two 900-unit distributions on a [`ScriptedToken`], both funded, the first
/// opened with `holders` against a supply of 900. The second is there so the
/// vault holds more than one distribution's money, as it would in use.
fn opened_with_scripted_token(
    w: &World,
    holders: &[(&Address, i128)],
) -> (u64, ScriptedTokenClient<'static>) {
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let settlement = w.env.register(ScriptedToken, ());
    let token = ScriptedTokenClient::new(&w.env, &settlement);
    set_snapshot(w, 100, true);
    let id = client.create_distribution(&w.owner, &settlement, &100, &900, &None);
    let other = client.create_distribution(&w.owner, &settlement, &100, &900, &None);
    token.mint(&w.owner, &1800);
    client.deposit(&w.owner, &id);
    client.deposit(&w.owner, &other);
    set_supply(w, 100, 900);
    for (holder, balance) in holders {
        set_balance(w, 100, holder, *balance);
    }
    advance_to(w, 101);
    client.open_claims(&w.owner, &id);
    (id, token)
}

// A transfer that returns a value comes back from `try_transfer` as
// `Ok(Err(_))`, and the value cannot say whether money moved: this token lands
// the transfer and returns `true`, and another could refuse and return
// `false`. Recorded as paid, the second would lose a holder's entitlement;
// recorded as refused, the first would pay them again on every listing — here,
// out of a second distribution's deposit. So the batch fails, as `distribute`
// and `claim` do, and the host reverts the transfer.
#[test]
fn best_effort_fails_on_a_transfer_that_returns_a_value() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let bob = Address::generate(&w.env);
    let (id, token) = opened_with_scripted_token(&w, &[(&bob, 450)]);

    token.set_returns_value(&true);
    assert_eq!(
        client.try_distribute_best_effort(
            &w.owner,
            &id,
            &Vec::from_array(&w.env, [bob.clone(), bob.clone()])
        ),
        Err(Ok(Error::TransferReturnedValue))
    );
    assert_eq!(token.balance(&bob), 0, "the landed transfer is reverted with the batch");
    assert!(!client.has_claimed(&id, &bob));
    assert_eq!(client.distribution(&id).paid, 0);
}

// The strict path does what `claim` does with such a token: the SDK cannot
// convert the value to `()`, and the call fails. Nothing moves.
#[test]
fn distribute_fails_on_a_transfer_that_returns_a_value() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let bob = Address::generate(&w.env);
    let (id, token) = opened_with_scripted_token(&w, &[(&bob, 450)]);

    token.set_returns_value(&true);
    assert!(client.try_distribute(&w.owner, &id, &Vec::from_array(&w.env, [bob.clone()])).is_err());
    assert_eq!(token.balance(&bob), 0);
    assert!(!client.has_claimed(&id, &bob));
}

// ---------------------------------------------------------------------------
// distribute_best_effort — a vault that cannot pay
// ---------------------------------------------------------------------------
//
// A SAC checks the sender before the receiver, so a vault that cannot pay fails
// every transfer the way a refused holder fails one. Without `VaultCannotPay`
// that would be a `PayoutSkipped` for every holder and a call that succeeded,
// pointing the operator at holders with nothing wrong with them.

#[test]
fn best_effort_fails_with_vault_cannot_pay_when_the_vault_is_deauthorized() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let (id, sac) = opened_with_sac(&w, &[(&alice, 450), (&bob, 450)], None);
    deauthorize(&w, &sac, &w.vault);

    assert_eq!(
        client.try_distribute_best_effort(
            &w.owner,
            &id,
            &Vec::from_array(&w.env, [alice.clone(), bob.clone()])
        ),
        Err(Ok(Error::VaultCannotPay))
    );
    assert!(!client.has_claimed(&id, &alice));
    assert_eq!(client.distribution(&id).paid, 0);
}

// The partial case: the clawback leaves enough for the first holder, not the
// second. The whole batch fails, the first payment with it, rather than paying
// one holder and blaming the next.
#[test]
fn best_effort_fails_with_vault_cannot_pay_after_a_clawback_from_the_vault() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let sac = w.env.register_stellar_asset_contract_v2(Address::generate(&w.env));
    // Clawback must be enabled before the vault's balance exists; a balance
    // inherits the flag when it is created.
    sac.issuer().set_flag(soroban_sdk::testutils::IssuerFlags::ClawbackEnabledFlag);
    set_snapshot(&w, 100, true);
    let id = client.create_distribution(&w.owner, &sac.address(), &100, &900, &None);
    token::StellarAssetClient::new(&w.env, &sac.address()).mint(&w.owner, &900);
    client.deposit(&w.owner, &id);
    set_supply(&w, 100, 900);
    set_balance(&w, 100, &alice, 450);
    set_balance(&w, 100, &bob, 450);
    advance_to(&w, 101);
    client.open_claims(&w.owner, &id);
    token::StellarAssetClient::new(&w.env, &sac.address()).clawback(&w.vault, &300);

    assert_eq!(
        client.try_distribute_best_effort(
            &w.owner,
            &id,
            &Vec::from_array(&w.env, [alice.clone(), bob.clone()])
        ),
        Err(Ok(Error::VaultCannotPay))
    );
    assert_eq!(token::TokenClient::new(&w.env, &sac.address()).balance(&alice), 0);
    assert!(!client.has_claimed(&id, &alice));
}

// SN-21, an accepted risk, pinned so the note describes what the vault does: a
// clawback after distribution A is funded is charged to B, funded correctly
// afterwards, because both draw on one balance. If this ever fails, SN-21 has
// been closed and its note is out of date.
#[test]
fn sn21_a_shortfall_lands_on_the_distribution_paid_last() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let sac = w.env.register_stellar_asset_contract_v2(Address::generate(&w.env));
    sac.issuer().set_flag(soroban_sdk::testutils::IssuerFlags::ClawbackEnabledFlag);
    let admin = token::StellarAssetClient::new(&w.env, &sac.address());
    set_snapshot(&w, 100, true);
    set_supply(&w, 100, 900);
    set_balance(&w, 100, &alice, 450);
    set_balance(&w, 100, &bob, 450);
    admin.mint(&w.owner, &1_800);
    let a = client.create_distribution(&w.owner, &sac.address(), &100, &900, &None);
    client.deposit(&w.owner, &a);
    admin.clawback(&w.vault, &300);
    let b = client.create_distribution(&w.owner, &sac.address(), &100, &900, &None);
    client.deposit(&w.owner, &b);
    advance_to(&w, 101);
    client.open_claims(&w.owner, &a);
    client.open_claims(&w.owner, &b);
    let both = Vec::from_array(&w.env, [alice.clone(), bob.clone()]);

    assert_eq!(client.distribute_best_effort(&w.owner, &a, &both).len(), 0, "A paid in full");
    assert_eq!(
        client.try_distribute_best_effort(&w.owner, &b, &both),
        Err(Ok(Error::VaultCannotPay)),
        "B, funded correctly, is the one that comes up short"
    );
    assert_eq!(client.claim(&alice, &b), 450);
    assert_eq!(client.try_claim(&bob, &b), Err(Err(soroban_sdk::InvokeError::Contract(10))));
}

// The diagnostic asks the token for `authorized`, which only a SAC has. On any
// other token that call fails, and it must not take the batch down with it. The
// token panics rather than returning a contract error, so the reason is 0.
#[test]
fn a_refused_holder_is_still_skipped_on_a_token_without_authorized() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let (id, token) = opened_with_scripted_token(&w, &[(&alice, 450), (&bob, 450)]);
    token.set_refuses(&bob);

    client.distribute_best_effort(
        &w.owner,
        &id,
        &Vec::from_array(&w.env, [alice.clone(), bob.clone()]),
    );

    // Events first: the test environment keeps only the latest call's.
    assert!(skipped(&w, id, &bob, 450, 0));
    assert_eq!(token.balance(&alice), 450);
    assert!(!client.has_claimed(&id, &bob));
}

// ---------------------------------------------------------------------------
// reclaim
// ---------------------------------------------------------------------------

// A second `reclaim` moves no money either way — `amount - paid` is zero once swept — but the
// terminal state exists precisely so a reclaimed distribution cannot be acted
// on again, and an untested guard is one that can be deleted silently.
#[test]
fn reclaim_rejects_an_already_reclaimed_distribution() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let (id, settlement, _admin) =
        seed_opened_with_deadline(&w, 1_000, 1_000, &[(&alice, 1_000)], 200);
    advance_to(&w, 201);

    let dest = Address::generate(&w.env);
    assert_eq!(client.reclaim(&w.owner, &id, &dest), 1_000);
    assert_eq!(client.distribution(&id).state, DistributionState::Reclaimed);

    assert_eq!(
        client.try_reclaim(&w.owner, &id, &dest),
        Err(Ok(Error::AlreadyReclaimed)),
        "a swept distribution is terminal, not merely empty"
    );
    assert_eq!(
        token::TokenClient::new(&w.env, &settlement).balance(&dest),
        1_000,
        "and the second call moved nothing"
    );
}

// The vault's worst failure mode: `reclaim` without a state guard.
//
// Without it, `reclaim` pays `amount - paid` for a distribution in ANY state,
// so one that was never funded still pays out its full declared amount — and
// because distributions share one settlement-token balance, that comes out of
// other distributions' real deposits.
//
// ⚠ `create_preauthorised` orders the deadline against `now` as well as
// against the snapshot (`create_rejects_a_deadline_that_has_already_lapsed`),
// so the phantom is created with a live window and the clock is advanced past
// it. The two guards are independent and each must hold on its own — the
// clock check is a guard at the door, not a replacement for the one on the
// safe.
#[test]
fn reclaim_cannot_pay_out_a_distribution_that_was_never_funded() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, admin) = settlement_token(&w);

    // An honest, funded distribution. Its deposit is what the attacker wants.
    set_snapshot(&w, 100, true);
    let honest = client.create_distribution(&w.owner, &settlement, &100, &1_000, &None);
    mint(&w.env, &settlement, &admin, &w.owner, 1_000);
    client.deposit(&w.owner, &honest);
    assert_eq!(token::TokenClient::new(&w.env, &settlement).balance(&w.vault), 1_000);

    advance_to(&w, 5_000);

    // A phantom: never funded, naming the same past snapshot, with a window
    // that is live when it is created and lapsed one tick later.
    let phantom = client.create_distribution(&w.owner, &settlement, &100, &1_000, &Some(5_001));
    assert_eq!(client.distribution(&phantom).state, DistributionState::Created);
    advance_to(&w, 5_002);

    let thief = Address::generate(&w.env);
    assert_eq!(
        client.try_reclaim(&w.owner, &phantom, &thief),
        Err(Ok(Error::NotFunded)),
        "an unfunded distribution must never pay out"
    );
    assert_eq!(token::TokenClient::new(&w.env, &settlement).balance(&thief), 0);
    assert_eq!(
        token::TokenClient::new(&w.env, &settlement).balance(&w.vault),
        1_000,
        "the honest distribution's deposit must be untouched"
    );
}

#[test]
fn reclaim_rejects_a_cancelled_distribution() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);

    set_snapshot(&w, 1_000, true);
    let batch = Vec::from_array(&w.env, [ScheduledPayment { snapshot_time: 1_000, amount: 10 }]);
    let schedule_id = client.schedule_distributions(&w.owner, &settlement, &batch, &Some(50));
    let id = client.schedule(&schedule_id).get(0).unwrap();
    client.unschedule_distributions(&w.owner, &schedule_id);
    assert_eq!(client.distribution(&id).state, DistributionState::Cancelled);

    advance_to(&w, 2_000); // well past the 1_050 deadline
    let dest = Address::generate(&w.env);
    assert_eq!(
        client.try_reclaim(&w.owner, &id, &dest),
        Err(Ok(Error::DistributionCancelled)),
        "a cancelled distribution holds no funds and must not pay out"
    );
}

// A funded distribution whose snapshot is unscheduled on the token side can
// never be opened, so no holder
// can ever claim against it; with no `claim_deadline` there would be no path
// out at all and the deposit would be locked in the contract forever. The token
// owes the vault nothing and may reschedule freely, so this is reachable by
// ordinary token-side administration.
#[test]
fn reclaim_rescues_a_funded_distribution_whose_snapshot_was_unscheduled() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, admin) = settlement_token(&w);

    set_snapshot(&w, 1_000, true);
    // Non-zero, so this exercises the *snapshot-gone* branch of the rescue and
    // not the zero-supply one. A real token's `_exact` reads
    // succeed for any time that is a scheduled snapshot, so the fixture has to
    // supply one; the mock's `unwrap` is what makes the omission loud.
    set_supply(&w, 1_000, 500);
    let id = client.create_distribution(&w.owner, &settlement, &1_000, &500, &None);
    mint(&w.env, &settlement, &admin, &w.owner, 500);
    client.deposit(&w.owner, &id);

    // Still openable, so there is no escape yet — the deposit is not the
    // withdraw role's to take while holders may still be paid.
    let dest = Address::generate(&w.env);
    assert_eq!(client.try_reclaim(&w.owner, &id, &dest), Err(Ok(Error::ClaimWindowOpen)));

    // The token's snapshooter removes the snapshot. Nothing can open this now.
    set_snapshot(&w, 1_000, false);
    advance_to(&w, 1_001);
    assert_eq!(client.try_open_claims(&w.owner, &id), Err(Ok(Error::SnapshotNotScheduled)));

    assert_eq!(client.reclaim(&w.owner, &id, &dest), 500, "the deposit must not be stranded");
    assert_eq!(token::TokenClient::new(&w.env, &settlement).balance(&dest), 500);
}

// `claimable` is the figure an integrator shows a holder, so the one thing it
// must never do is disagree with `claim`.
#[test]
fn claimable_agrees_with_claim_across_the_deadline() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let (id, settlement, _admin) =
        seed_opened_with_deadline(&w, 1_000, 1_000, &[(&alice, 1_000)], 200);

    assert_eq!(client.claimable(&id, &alice), 1_000, "before the deadline");
    advance_to(&w, 200);
    assert_eq!(client.claimable(&id, &alice), 1_000, "at the deadline, claim still succeeds");

    advance_to(&w, 201);
    assert_eq!(
        client.try_claim(&alice, &id),
        Err(Ok(Error::ClaimWindowClosed)),
        "claim refuses past the deadline"
    );
    assert_eq!(
        client.claimable(&id, &alice),
        0,
        "so claimable must not still advertise an entitlement"
    );

    // And after the remainder has been swept, it must certainly not name money
    // that has already left the vault. `reclaim` makes the distribution
    // terminal, so both now refuse for the same reason — which is the property
    // this test is for: `claimable` and `claim` must never disagree, whatever
    // the answer is.
    let dest = Address::generate(&w.env);
    client.reclaim(&w.owner, &id, &dest);
    assert_eq!(token::TokenClient::new(&w.env, &settlement).balance(&w.vault), 0);
    assert_eq!(
        client.try_claimable(&id, &alice),
        Err(Ok(Error::ClaimsNotOpen)),
        "a swept distribution is terminal"
    );
    assert_eq!(
        client.try_claim(&alice, &id),
        Err(Ok(Error::ClaimsNotOpen)),
        "and claim says exactly the same thing"
    );
}

#[test]
fn reclaim_rejects_before_the_deadline() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let (id, ..) = seed_opened_with_deadline(&w, 1_000, 1_000, &[(&alice, 1_000)], 200);
    let dest = Address::generate(&w.env);
    assert_eq!(client.try_reclaim(&w.owner, &id, &dest), Err(Ok(Error::ClaimWindowOpen)));
}

#[test]
fn reclaim_rejects_a_distribution_with_no_deadline() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let (id, ..) = seed_opened(&w, 1_000, 1_000, &[(&alice, 1_000)]);
    let dest = Address::generate(&w.env);
    assert_eq!(client.try_reclaim(&w.owner, &id, &dest), Err(Ok(Error::ClaimWindowOpen)));
}

#[test]
fn reclaim_pays_exactly_the_unclaimed_residue() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let (id, settlement, _admin) =
        seed_opened_with_deadline(&w, 900, 900, &[(&alice, 300), (&bob, 600)], 200);

    client.claim(&alice, &id); // pays 300, leaving bob's 600 unclaimed

    advance_to(&w, 201);
    let dest = Address::generate(&w.env);
    let reclaimed = client.reclaim(&w.owner, &id, &dest);
    assert_eq!(reclaimed, 600); // 900 - 300 already paid

    let token_client = token::TokenClient::new(&w.env, &settlement);
    assert_eq!(token_client.balance(&dest), 600);
    assert_eq!(client.distribution(&id).paid, 900);
}

/// Two distributions may share one settlement token
/// (`two_distributions_may_name_different_settlement_tokens` covers the
/// reverse). Reclaiming one must not touch what the other's
/// claimants were already paid, and must sweep only its own residue — never
/// the vault's raw balance in that token, which the other distribution's
/// still-unclaimed funds also sit in.
#[test]
fn two_distributions_sharing_a_settlement_token_are_accounted_separately() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let (settlement, admin) = settlement_token(&w);

    set_snapshot(&w, 100, true);
    let first = client.create_distribution(&w.owner, &settlement, &100, &500, &Some(200));
    let second = client.create_distribution(&w.owner, &settlement, &100, &400, &Some(200));
    mint(&w.env, &settlement, &admin, &w.owner, 900);
    client.deposit(&w.owner, &first);
    client.deposit(&w.owner, &second);

    set_supply(&w, 100, 1_000);
    set_balance(&w, 100, &alice, 500);
    set_balance(&w, 100, &bob, 500);
    advance_to(&w, 101);
    client.open_claims(&w.owner, &first);
    client.open_claims(&w.owner, &second);

    let alice_first = client.claim(&alice, &first);
    let bob_first = client.claim(&bob, &first);
    assert_eq!(alice_first, 250);
    assert_eq!(bob_first, 250);

    // `second` was never claimed against.
    advance_to(&w, 201);
    let dest = Address::generate(&w.env);
    let reclaimed = client.reclaim(&w.owner, &second, &dest);
    assert_eq!(reclaimed, 400);

    let token_client = token::TokenClient::new(&w.env, &settlement);
    assert_eq!(token_client.balance(&alice), 250, "first's claimants must be untouched");
    assert_eq!(token_client.balance(&bob), 250, "first's claimants must be untouched");
    assert_eq!(token_client.balance(&dest), 400);
    assert_eq!(token_client.balance(&w.vault), 0, "the whole 900 across both is now accounted for");
}

// ---------------------------------------------------------------------------
// Authorisation — set_eligibility
// ---------------------------------------------------------------------------

#[test]
fn set_eligibility_succeeds_for_the_operator_role() {
    let w = deploy(true);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::DISTRIBUTION_OPERATOR);
    let alice = Address::generate(&w.env);
    client.set_eligibility(&caller, &alice, &false);
    assert!(!client.is_eligible(&alice));
}

#[test]
fn set_eligibility_rejects_a_caller_holding_an_unrelated_role() {
    let w = deploy(true);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::DISTRIBUTION_DEPOSITOR); // real role, wrong one, not ADMIN
    let alice = Address::generate(&w.env);
    assert_eq!(client.try_set_eligibility(&caller, &alice, &false), Err(Ok(Error::Unauthorised)));
}

#[test]
fn set_eligibility_owner_only_succeeds_for_the_owner() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    client.set_eligibility(&w.owner, &alice, &false);
    assert!(!client.is_eligible(&alice));
}

#[test]
fn set_eligibility_owner_only_rejects_an_outsider() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let outsider = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    assert_eq!(client.try_set_eligibility(&outsider, &alice, &false), Err(Ok(Error::Unauthorised)));
}

// ---------------------------------------------------------------------------
// Authorisation — open_claims
// ---------------------------------------------------------------------------

#[test]
fn open_claims_succeeds_for_the_operator_role() {
    let w = deploy(true);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::DISTRIBUTION_OPERATOR);
    // `seed_funded` calls `create_distribution`/`deposit` as `w.owner`, who
    // holds no roles under a configured provider — grant the setup
    // roles too, so only the entry point under test is what's being checked.
    grant(&w, &w.owner, roles::DISTRIBUTION_OPERATOR);
    grant(&w, &w.owner, roles::DISTRIBUTION_DEPOSITOR);
    let alice = Address::generate(&w.env);
    let (id, ..) = seed_funded(&w, 1_000);
    set_supply(&w, 100, 1_000);
    set_balance(&w, 100, &alice, 1_000);
    advance_to(&w, 101);
    client.open_claims(&caller, &id);
    assert_eq!(client.distribution(&id).state, DistributionState::Open);
}

#[test]
fn open_claims_rejects_a_caller_holding_an_unrelated_role() {
    let w = deploy(true);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::DISTRIBUTION_DEPOSITOR);
    grant(&w, &w.owner, roles::DISTRIBUTION_OPERATOR);
    grant(&w, &w.owner, roles::DISTRIBUTION_DEPOSITOR);
    let alice = Address::generate(&w.env);
    let (id, ..) = seed_funded(&w, 1_000);
    set_supply(&w, 100, 1_000);
    set_balance(&w, 100, &alice, 1_000);
    advance_to(&w, 101);
    assert_eq!(client.try_open_claims(&caller, &id), Err(Ok(Error::Unauthorised)));
}

#[test]
fn open_claims_owner_only_succeeds_for_the_owner() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let (id, ..) = seed_funded(&w, 1_000);
    set_supply(&w, 100, 1_000);
    set_balance(&w, 100, &alice, 1_000);
    advance_to(&w, 101);
    client.open_claims(&w.owner, &id);
    assert_eq!(client.distribution(&id).state, DistributionState::Open);
}

#[test]
fn open_claims_owner_only_rejects_an_outsider() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let outsider = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let (id, ..) = seed_funded(&w, 1_000);
    set_supply(&w, 100, 1_000);
    set_balance(&w, 100, &alice, 1_000);
    advance_to(&w, 101);
    assert_eq!(client.try_open_claims(&outsider, &id), Err(Ok(Error::Unauthorised)));
}

// ---------------------------------------------------------------------------
// Authorisation — distribute
// ---------------------------------------------------------------------------

#[test]
fn distribute_succeeds_for_the_operator_role() {
    let w = deploy(true);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::DISTRIBUTION_OPERATOR);
    // `seed_opened` runs `create_distribution`/`deposit`/`open_claims` as
    // `w.owner`, who holds no roles under a configured provider.
    grant(&w, &w.owner, roles::DISTRIBUTION_OPERATOR);
    grant(&w, &w.owner, roles::DISTRIBUTION_DEPOSITOR);
    let alice = Address::generate(&w.env);
    let (id, settlement, _admin) = seed_opened(&w, 1_000, 1_000, &[(&alice, 1_000)]);
    let holders = Vec::from_array(&w.env, [alice.clone()]);
    client.distribute(&caller, &id, &holders);
    let token_client = token::TokenClient::new(&w.env, &settlement);
    assert_eq!(token_client.balance(&alice), 1_000);
}

#[test]
fn distribute_rejects_a_caller_holding_an_unrelated_role() {
    let w = deploy(true);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::DISTRIBUTION_DEPOSITOR);
    grant(&w, &w.owner, roles::DISTRIBUTION_OPERATOR);
    grant(&w, &w.owner, roles::DISTRIBUTION_DEPOSITOR);
    let alice = Address::generate(&w.env);
    let (id, ..) = seed_opened(&w, 1_000, 1_000, &[(&alice, 1_000)]);
    let holders = Vec::from_array(&w.env, [alice.clone()]);
    assert_eq!(client.try_distribute(&caller, &id, &holders), Err(Ok(Error::Unauthorised)));
    assert_eq!(
        client.try_distribute_best_effort(&caller, &id, &holders),
        Err(Ok(Error::Unauthorised))
    );
}

#[test]
fn distribute_owner_only_succeeds_for_the_owner() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let (id, settlement, _admin) = seed_opened(&w, 1_000, 1_000, &[(&alice, 1_000)]);
    let holders = Vec::from_array(&w.env, [alice.clone()]);
    client.distribute(&w.owner, &id, &holders);
    let token_client = token::TokenClient::new(&w.env, &settlement);
    assert_eq!(token_client.balance(&alice), 1_000);
}

#[test]
fn distribute_owner_only_rejects_an_outsider() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let outsider = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let (id, ..) = seed_opened(&w, 1_000, 1_000, &[(&alice, 1_000)]);
    let holders = Vec::from_array(&w.env, [alice.clone()]);
    assert_eq!(client.try_distribute(&outsider, &id, &holders), Err(Ok(Error::Unauthorised)));
}

// ---------------------------------------------------------------------------
// Authorisation — reclaim
// ---------------------------------------------------------------------------

#[test]
fn reclaim_succeeds_for_the_withdraw_role() {
    let w = deploy(true);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::DISTRIBUTION_WITHDRAW);
    // `seed_opened_with_deadline` runs `create_distribution`/`deposit`/
    // `open_claims` as `w.owner`, who holds no roles under a configured
    // provider.
    grant(&w, &w.owner, roles::DISTRIBUTION_OPERATOR);
    grant(&w, &w.owner, roles::DISTRIBUTION_DEPOSITOR);
    let alice = Address::generate(&w.env);
    let (id, settlement, _admin) =
        seed_opened_with_deadline(&w, 1_000, 1_000, &[(&alice, 1_000)], 200);
    advance_to(&w, 201);
    let dest = Address::generate(&w.env);
    let reclaimed = client.reclaim(&caller, &id, &dest);
    assert_eq!(reclaimed, 1_000);
    let token_client = token::TokenClient::new(&w.env, &settlement);
    assert_eq!(token_client.balance(&dest), 1_000);
}

#[test]
fn reclaim_rejects_a_caller_holding_an_unrelated_role() {
    let w = deploy(true);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::DISTRIBUTION_OPERATOR); // real role, wrong one, not ADMIN
    grant(&w, &w.owner, roles::DISTRIBUTION_OPERATOR);
    grant(&w, &w.owner, roles::DISTRIBUTION_DEPOSITOR);
    let alice = Address::generate(&w.env);
    let (id, ..) = seed_opened_with_deadline(&w, 1_000, 1_000, &[(&alice, 1_000)], 200);
    advance_to(&w, 201);
    let dest = Address::generate(&w.env);
    assert_eq!(client.try_reclaim(&caller, &id, &dest), Err(Ok(Error::Unauthorised)));
}

#[test]
fn reclaim_owner_only_succeeds_for_the_owner() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let (id, settlement, _admin) =
        seed_opened_with_deadline(&w, 1_000, 1_000, &[(&alice, 1_000)], 200);
    advance_to(&w, 201);
    let dest = Address::generate(&w.env);
    let reclaimed = client.reclaim(&w.owner, &id, &dest);
    assert_eq!(reclaimed, 1_000);
    let token_client = token::TokenClient::new(&w.env, &settlement);
    assert_eq!(token_client.balance(&dest), 1_000);
}

#[test]
fn reclaim_owner_only_rejects_an_outsider() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let outsider = Address::generate(&w.env);
    let alice = Address::generate(&w.env);
    let (id, ..) = seed_opened_with_deadline(&w, 1_000, 1_000, &[(&alice, 1_000)], 200);
    advance_to(&w, 201);
    let dest = Address::generate(&w.env);
    assert_eq!(client.try_reclaim(&outsider, &id, &dest), Err(Ok(Error::Unauthorised)));
}

// `claim` takes no role — it authenticates the holder directly. Every other
// test above runs under `mock_all_auths`, where a `require_auth` succeeds
// whoever it names, so this is the one place that matters: does `claim`
// actually ask the *holder*, or would authorising anyone (the owner, say) let
// them claim on the holder's behalf? A targeted `MockAuth`, not
// `mock_all_auths`, is what distinguishes the two — same reasoning as
// `create_distribution_authenticates_the_caller_not_the_owner` above.
#[test]
fn claim_requires_the_holders_own_authorisation() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let (id, ..) = seed_opened(&w, 1_000, 1_000, &[(&alice, 1_000)]);

    let args: soroban_sdk::Vec<soroban_sdk::Val> = (alice.clone(), id).into_val(&w.env);

    // Only the owner authorises — must fail.
    let refused = client
        .mock_auths(&[MockAuth {
            address: &w.owner,
            invoke: &MockAuthInvoke {
                contract: &w.vault,
                fn_name: "claim",
                args: args.clone(),
                sub_invokes: &[],
            },
        }])
        .try_claim(&alice, &id);
    assert!(
        matches!(refused, Err(Err(_))),
        "authorising only the owner must not permit alice's own claim; got {:?}",
        refused
    );

    // Only alice authorises: must succeed.
    let paid = client
        .mock_auths(&[MockAuth {
            address: &alice,
            invoke: &MockAuthInvoke {
                contract: &w.vault,
                fn_name: "claim",
                args,
                sub_invokes: &[],
            },
        }])
        .claim(&alice, &id);
    assert_eq!(paid, 1_000);
}

#[test]
fn schedule_rejects_a_zero_claim_period() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);
    set_snapshot(&w, 100, true);
    let batch = Vec::from_array(&w.env, [ScheduledPayment { snapshot_time: 100, amount: 10 }]);

    // Not `ClaimDeadlineBeforeSnapshot`: that is what a zero period *causes*
    // downstream, and it names a field the caller never passed.
    assert_eq!(
        client.try_schedule_distributions(&w.owner, &settlement, &batch, &Some(0)),
        Err(Ok(Error::ClaimPeriodZero))
    );
    assert_eq!(client.schedule_count(), 0, "no schedule id may be allocated for a rejected batch");
}

// The per-holder cost of `distribute`. `distribute` does strictly
// more per element than either of the other bounded loops — one cross-contract
// read *and*, for a paying holder, one cross-contract transfer.
#[test]
fn distribute_cost_scales_with_holder_count() {
    fn cost(n: u32) -> i64 {
        let w = deploy(false);
        let client = DistributionVaultContractClient::new(&w.env, &w.vault);
        let mut holders = Vec::new(&w.env);
        for _ in 0..n {
            holders.push_back(Address::generate(&w.env));
        }
        let (id, ..) = seed_funded(&w, 1_000);
        set_supply(&w, 100, 1_000);
        for h in holders.iter() {
            set_balance(&w, 100, &h, (1_000 / n) as i128);
        }
        advance_to(&w, 101);
        client.open_claims(&w.owner, &id);
        client.distribute(&w.owner, &id, &holders);
        w.env.cost_estimate().resources().instructions
    }

    let cost_one = cost(1);
    let cost_ten = cost(10);
    assert!(cost_ten > cost_one, "ten holders must cost more to pay than one");
    let marginal = (cost_ten - cost_one) / 9;
    // Loose regression guard, same reasoning as its two siblings: re-measure
    // the published fit from a fresh run rather than pinning this figure.
    assert!(
        marginal < 5_000_000,
        "marginal per-holder cost of distribute grew far past its measured baseline; \
         re-measure the fit in SN-22 — got {marginal}"
    );
}

// ===========================================================================
// Schedules (items 31, 32)
// ===========================================================================

/// Build a batch of `n` payments, each on its own scheduled snapshot time
/// starting at `first_time`, and mark every one of those times scheduled on
/// the mock token.
fn payments(w: &World, first_time: u64, n: u32, amount: i128) -> Vec<ScheduledPayment> {
    let mut payments = Vec::new(&w.env);
    for i in 0..n {
        let t = first_time + i as u64;
        set_snapshot(w, t, true);
        payments.push_back(ScheduledPayment { snapshot_time: t, amount });
    }
    payments
}

#[test]
fn schedule_creates_one_distribution_per_payment_each_independently_fundable_and_claimable() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, admin) = settlement_token(&w);
    let alice = Address::generate(&w.env);

    let batch = Vec::from_array(
        &w.env,
        [
            ScheduledPayment { snapshot_time: 100, amount: 300 },
            ScheduledPayment { snapshot_time: 200, amount: 700 },
        ],
    );
    set_snapshot(&w, 100, true);
    set_snapshot(&w, 200, true);

    let schedule_id = client.schedule_distributions(&w.owner, &settlement, &batch, &None);
    let ids = client.schedule(&schedule_id);
    assert_eq!(ids.len(), 2);
    let (id0, id1) = (ids.get(0).unwrap(), ids.get(1).unwrap());
    assert_eq!(client.distribution(&id0).snapshot_time, 100);
    assert_eq!(client.distribution(&id0).amount, 300);
    assert_eq!(client.distribution(&id1).snapshot_time, 200);
    assert_eq!(client.distribution(&id1).amount, 700);

    // Each member funds and pays out on its own — nothing ties the two
    // together but sharing a schedule id.
    mint(&w.env, &settlement, &admin, &w.owner, 1_000);
    client.deposit(&w.owner, &id0);
    client.deposit(&w.owner, &id1);

    set_supply(&w, 100, 300);
    set_balance(&w, 100, &alice, 300);
    advance_to(&w, 101);
    client.open_claims(&w.owner, &id0);
    assert_eq!(client.claim(&alice, &id0), 300);

    set_supply(&w, 200, 700);
    set_balance(&w, 200, &alice, 700);
    advance_to(&w, 201);
    client.open_claims(&w.owner, &id1);
    assert_eq!(client.claim(&alice, &id1), 700);
}

#[test]
fn schedule_members_carry_snapshot_time_plus_claim_period_as_their_deadline() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);
    let batch = Vec::from_array(
        &w.env,
        [
            ScheduledPayment { snapshot_time: 100, amount: 10 },
            ScheduledPayment { snapshot_time: 200, amount: 10 },
        ],
    );
    set_snapshot(&w, 100, true);
    set_snapshot(&w, 200, true);

    let schedule_id = client.schedule_distributions(&w.owner, &settlement, &batch, &Some(50));
    let ids = client.schedule(&schedule_id);
    assert_eq!(client.distribution(&ids.get(0).unwrap()).claim_deadline, Some(150));
    assert_eq!(client.distribution(&ids.get(1).unwrap()).claim_deadline, Some(250));
}

#[test]
fn schedule_with_no_claim_period_gives_every_member_no_deadline() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);
    let batch = payments(&w, 100, 1, 10);

    let schedule_id = client.schedule_distributions(&w.owner, &settlement, &batch, &None);
    let id = client.schedule(&schedule_id).get(0).unwrap();
    assert_eq!(client.distribution(&id).claim_deadline, None);
}

#[test]
fn schedule_distributions_rejects_an_empty_batch() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);
    let empty: Vec<ScheduledPayment> = Vec::new(&w.env);
    assert_eq!(
        client.try_schedule_distributions(&w.owner, &settlement, &empty, &None),
        Err(Ok(Error::EmptyPaymentSchedule))
    );
}

/// The important one: a bad payment anywhere in the batch must abort the
/// *whole* call, not leave the earlier payments' distributions sitting
/// around under no schedule. Reusing `create_distribution` as a plain
/// function call (`schedule.rs`'s module doc) is what makes this true for
/// free — the entire top-level invocation unwinds together.
#[test]
fn schedule_distributions_rejects_the_whole_batch_on_one_bad_snapshot() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);
    set_snapshot(&w, 100, true);
    // 200 is never marked scheduled.
    let batch = Vec::from_array(
        &w.env,
        [
            ScheduledPayment { snapshot_time: 100, amount: 10 },
            ScheduledPayment { snapshot_time: 200, amount: 10 },
        ],
    );
    assert_eq!(
        client.try_schedule_distributions(&w.owner, &settlement, &batch, &None),
        Err(Ok(Error::SnapshotNotScheduled))
    );
    assert_eq!(
        client.distribution_count(),
        0,
        "the first payment's distribution must not survive a later payment's rejection"
    );
    assert_eq!(client.schedule_count(), 0, "no schedule id may be allocated for a rejected batch");
}

// ---------------------------------------------------------------------------
// unschedule_distributions — item 32
// ---------------------------------------------------------------------------

// The money-safety case, and the one its sibling below cannot reach.
//
// In `unschedule_cancels_only_future_created_members` the funded member's
// record date has already passed by the time `unschedule` runs, so it is the
// `snapshot_time > now` guard that spares it — the `state == Created` guard is
// never load-bearing there. Drop the state check and that test still passes.
//
// A member funded *before* its record date is the case that matters: cancelling
// it would strand the deposit outright, because a `Cancelled` distribution can
// never be opened for claims and `reclaim` needs a `claim_deadline` that a
// `None`-period schedule does not have. So the settlement tokens would sit in
// the vault with no path out at all.
#[test]
fn unschedule_leaves_a_funded_member_alone_even_before_its_record_date() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, admin) = settlement_token(&w);

    set_snapshot(&w, 1_000, true); // funded, and its record date is still ahead
    set_snapshot(&w, 2_000, true); // never funded -> the one that may cancel

    let batch = Vec::from_array(
        &w.env,
        [
            ScheduledPayment { snapshot_time: 1_000, amount: 10 },
            ScheduledPayment { snapshot_time: 2_000, amount: 10 },
        ],
    );
    let schedule_id = client.schedule_distributions(&w.owner, &settlement, &batch, &None);
    let ids = client.schedule(&schedule_id);
    let (id_funded, id_unfunded) = (ids.get(0).unwrap(), ids.get(1).unwrap());

    mint(&w.env, &settlement, &admin, &w.owner, 100);
    client.deposit(&w.owner, &id_funded);

    // Both record dates are still in the future here, so `snapshot_time > now`
    // holds for both and only the state guard can tell them apart.
    assert!(w.env.ledger().timestamp() < 1_000);

    let cancelled = client.unschedule_distributions(&w.owner, &schedule_id);
    assert_eq!(cancelled, 1, "only the unfunded member may be cancelled");
    assert_eq!(
        client.distribution(&id_funded).state,
        DistributionState::Funded,
        "a funded member must survive unschedule, or its deposit is stranded: a Cancelled \
         distribution can never be opened, and reclaim needs a deadline this schedule has none of"
    );
    assert_eq!(client.distribution(&id_unfunded).state, DistributionState::Cancelled);

    // And the deposit is still reachable: the funded member can still be opened
    // and paid once its record date arrives.
    let holder = Address::generate(&w.env);
    set_supply(&w, 1_000, 10);
    set_balance(&w, 1_000, &holder, 10);
    advance_to(&w, 1_001);
    client.open_claims(&w.owner, &id_funded);
    assert_eq!(client.claim(&holder, &id_funded), 10);
}

/// All four states a schedule member can be in when `unschedule_distributions`
/// runs, in one test: only the still-`Created`, still-future member may be
/// cancelled.
#[test]
fn unschedule_cancels_only_future_created_members() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, admin) = settlement_token(&w);
    let holder = Address::generate(&w.env);

    set_snapshot(&w, 1_000, true); // stays Created and future -> cancellable
    set_snapshot(&w, 50, true); // funded
    set_snapshot(&w, 60, true); // opened
    set_snapshot(&w, 70, true); // Created, but its record date will have passed

    let batch = Vec::from_array(
        &w.env,
        [
            ScheduledPayment { snapshot_time: 1_000, amount: 10 },
            ScheduledPayment { snapshot_time: 50, amount: 10 },
            ScheduledPayment { snapshot_time: 60, amount: 10 },
            ScheduledPayment { snapshot_time: 70, amount: 10 },
        ],
    );
    let schedule_id = client.schedule_distributions(&w.owner, &settlement, &batch, &None);
    let ids = client.schedule(&schedule_id);
    let (id_future, id_funded, id_opened, id_past) =
        (ids.get(0).unwrap(), ids.get(1).unwrap(), ids.get(2).unwrap(), ids.get(3).unwrap());

    mint(&w.env, &settlement, &admin, &w.owner, 100);
    client.deposit(&w.owner, &id_funded);

    client.deposit(&w.owner, &id_opened);
    set_supply(&w, 60, 10);
    set_balance(&w, 60, &holder, 10);
    advance_to(&w, 61);
    client.open_claims(&w.owner, &id_opened);

    advance_to(&w, 101); // past id_past's 70, well before id_future's 1_000

    let cancelled = client.unschedule_distributions(&w.owner, &schedule_id);
    assert_eq!(cancelled, 1);
    assert_eq!(client.distribution(&id_future).state, DistributionState::Cancelled);
    assert_eq!(
        client.distribution(&id_funded).state,
        DistributionState::Funded,
        "money already moved — a schedule cancels payments, not settlements"
    );
    assert_eq!(client.distribution(&id_opened).state, DistributionState::Open);
    assert_eq!(
        client.distribution(&id_past).state,
        DistributionState::Created,
        "past its record date, so not cancellable even though never funded"
    );
}

#[test]
fn unschedule_of_an_already_fully_cancelled_schedule_returns_zero() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);
    let batch = payments(&w, 1_000, 1, 10);
    let schedule_id = client.schedule_distributions(&w.owner, &settlement, &batch, &None);

    assert_eq!(client.unschedule_distributions(&w.owner, &schedule_id), 1);
    assert_eq!(
        client.unschedule_distributions(&w.owner, &schedule_id),
        0,
        "cancelling an already-cancelled schedule is not an error"
    );
}

#[test]
fn unschedule_of_an_unknown_schedule_is_an_error() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    assert_eq!(
        client.try_unschedule_distributions(&w.owner, &999),
        Err(Ok(Error::ScheduleNotFound))
    );
}

// ---------------------------------------------------------------------------
// A cancelled distribution — pinning `eligibility.rs`'s and `distribution.rs`'s
// `Cancelled` arms, which exist because a collapsed error would tell
// an operator debugging a missing payment to go and fund something that can
// never be funded.
// ---------------------------------------------------------------------------

#[test]
fn a_cancelled_distribution_rejects_deposit_with_distribution_cancelled_not_already_funded() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, admin) = settlement_token(&w);
    let batch = payments(&w, 1_000, 1, 10);
    let schedule_id = client.schedule_distributions(&w.owner, &settlement, &batch, &None);
    let id = client.schedule(&schedule_id).get(0).unwrap();
    client.unschedule_distributions(&w.owner, &schedule_id);

    mint(&w.env, &settlement, &admin, &w.owner, 10);
    assert_eq!(client.try_deposit(&w.owner, &id), Err(Ok(Error::DistributionCancelled)));
}

#[test]
fn a_cancelled_distribution_rejects_open_claims_with_distribution_cancelled_not_not_funded() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);
    let batch = payments(&w, 1_000, 1, 10);
    let schedule_id = client.schedule_distributions(&w.owner, &settlement, &batch, &None);
    let id = client.schedule(&schedule_id).get(0).unwrap();
    client.unschedule_distributions(&w.owner, &schedule_id);

    assert_eq!(client.try_open_claims(&w.owner, &id), Err(Ok(Error::DistributionCancelled)));
}

// ---------------------------------------------------------------------------
// Authorisation — schedule_distributions
// ---------------------------------------------------------------------------

#[test]
fn schedule_distributions_succeeds_for_the_operator_role() {
    let w = deploy(true);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::DISTRIBUTION_OPERATOR);
    let (settlement, _admin) = settlement_token(&w);
    let batch = payments(&w, 100, 1, 10);

    let schedule_id = client.schedule_distributions(&caller, &settlement, &batch, &None);
    assert_eq!(client.schedule(&schedule_id).len(), 1);
}

#[test]
fn schedule_distributions_rejects_a_caller_holding_an_unrelated_role() {
    let w = deploy(true);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let caller = Address::generate(&w.env);
    // A real role, just the wrong one — and deliberately not ADMIN, which
    // would pass every check and prove nothing about DISTRIBUTION_OPERATOR
    // specifically.
    grant(&w, &caller, roles::DISTRIBUTION_DEPOSITOR);
    let (settlement, _admin) = settlement_token(&w);
    let batch = payments(&w, 100, 1, 10);

    assert_eq!(
        client.try_schedule_distributions(&caller, &settlement, &batch, &None),
        Err(Ok(Error::Unauthorised))
    );
}

#[test]
fn schedule_distributions_owner_only_succeeds_for_the_owner() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);
    let batch = payments(&w, 100, 1, 10);

    let schedule_id = client.schedule_distributions(&w.owner, &settlement, &batch, &None);
    assert_eq!(client.schedule(&schedule_id).len(), 1);
}

#[test]
fn schedule_distributions_owner_only_rejects_an_outsider() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let outsider = Address::generate(&w.env);
    let (settlement, _admin) = settlement_token(&w);
    let batch = payments(&w, 100, 1, 10);

    assert_eq!(
        client.try_schedule_distributions(&outsider, &settlement, &batch, &None),
        Err(Ok(Error::Unauthorised))
    );
}

// ---------------------------------------------------------------------------
// Authorisation — unschedule_distributions
// ---------------------------------------------------------------------------

#[test]
fn unschedule_distributions_succeeds_for_the_operator_role() {
    let w = deploy(true);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::DISTRIBUTION_OPERATOR);
    // The setup call runs as `w.owner`, who holds no roles under a configured
    // provider.
    grant(&w, &w.owner, roles::DISTRIBUTION_OPERATOR);
    let (settlement, _admin) = settlement_token(&w);
    let batch = payments(&w, 1_000, 1, 10);
    let schedule_id = client.schedule_distributions(&w.owner, &settlement, &batch, &None);

    assert_eq!(client.unschedule_distributions(&caller, &schedule_id), 1);
}

#[test]
fn unschedule_distributions_rejects_a_caller_holding_an_unrelated_role() {
    let w = deploy(true);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let caller = Address::generate(&w.env);
    grant(&w, &caller, roles::DISTRIBUTION_DEPOSITOR); // real role, wrong one, not ADMIN
    grant(&w, &w.owner, roles::DISTRIBUTION_OPERATOR);
    let (settlement, _admin) = settlement_token(&w);
    let batch = payments(&w, 1_000, 1, 10);
    let schedule_id = client.schedule_distributions(&w.owner, &settlement, &batch, &None);

    assert_eq!(
        client.try_unschedule_distributions(&caller, &schedule_id),
        Err(Ok(Error::Unauthorised))
    );
}

#[test]
fn unschedule_distributions_owner_only_succeeds_for_the_owner() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);
    let batch = payments(&w, 1_000, 1, 10);
    let schedule_id = client.schedule_distributions(&w.owner, &settlement, &batch, &None);

    assert_eq!(client.unschedule_distributions(&w.owner, &schedule_id), 1);
}

#[test]
fn unschedule_distributions_owner_only_rejects_an_outsider() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let outsider = Address::generate(&w.env);
    let (settlement, _admin) = settlement_token(&w);
    let batch = payments(&w, 1_000, 1, 10);
    let schedule_id = client.schedule_distributions(&w.owner, &settlement, &batch, &None);

    assert_eq!(
        client.try_unschedule_distributions(&outsider, &schedule_id),
        Err(Ok(Error::Unauthorised))
    );
}

// ---------------------------------------------------------------------------
// The per-payment cost of `schedule_distributions`
// ---------------------------------------------------------------------------

/// Measures the CPU-instruction cost `schedule_distributions` scales with per
/// payment. A regular, non-ignored test, so a sharp regression fails the suite.
#[test]
fn schedule_distributions_cost_scales_with_payment_count() {
    fn cost(n: u32) -> i64 {
        let w = deploy(false);
        let client = DistributionVaultContractClient::new(&w.env, &w.vault);
        let (settlement, _admin) = settlement_token(&w);
        let batch = payments(&w, 100, n, 10);
        client.schedule_distributions(&w.owner, &settlement, &batch, &None);
        w.env.cost_estimate().resources().instructions
    }

    // Kept small because the default test `Env`'s budget is well under
    // mainnet's, and each payment here is a genuine cross-contract call into
    // `MockSnapshotEngine`, not free bookkeeping. `0` is not a usable baseline —
    // an empty batch is rejected before doing any work — so this starts at 1.
    let cost_one = cost(1);
    let cost_ten = cost(10);
    assert!(cost_ten > cost_one, "ten payments must cost more to schedule than one");
    let marginal = (cost_ten - cost_one) / 9;
    // A loose regression guard, not a precision claim: re-measure from a fresh
    // run rather than pinning this exact figure.
    assert!(
        marginal < 5_000_000,
        "marginal per-payment cost of schedule_distributions grew far past its measured baseline; \
         re-measure the fit in SN-22 — got {marginal}"
    );
}

// The rescue path's own drain. A `reclaim` that swept a funded-but-unopenable
// distribution and set `paid = amount`, but left `state == Funded`, would leave
// it reopenable. `claim::add_paid` bounds `paid` by `amount` (V-1); this test
// guards the terminality, which is the reason that does not rest on the
// arithmetic.
//
// So if the snapshot reappeared at the same time, `open_claims` would accept it
// (Funded + exists + passed), claims would reopen, and `payout` would compute
// against the full `record.amount` a second time. Every step is ordinary administration:
// `schedule_snapshot` takes any future time and `unschedule` only refuses past
// ones, so schedule -> fund -> unschedule -> rescue-reclaim -> schedule again
// is entirely legal on the token side.
#[test]
fn a_rescued_distribution_cannot_be_reopened_if_its_snapshot_returns() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, admin) = settlement_token(&w);
    let alice = Address::generate(&w.env);

    // An honest distribution, funded. Its deposit is what would be stolen.
    set_snapshot(&w, 100, true);
    let honest = client.create_distribution(&w.owner, &settlement, &100, &500, &None);
    mint(&w.env, &settlement, &admin, &w.owner, 500);
    client.deposit(&w.owner, &honest);

    // The one that gets rescued.
    set_snapshot(&w, 1_000, true);
    let rescued = client.create_distribution(&w.owner, &settlement, &1_000, &500, &None);
    mint(&w.env, &settlement, &admin, &w.owner, 500);
    client.deposit(&w.owner, &rescued);
    assert_eq!(token::TokenClient::new(&w.env, &settlement).balance(&w.vault), 1_000);

    // Snapshot withdrawn token-side, so the rescue applies.
    set_snapshot(&w, 1_000, false);
    let dest = Address::generate(&w.env);
    assert_eq!(client.reclaim(&w.owner, &rescued, &dest), 500);
    assert_eq!(token::TokenClient::new(&w.env, &settlement).balance(&w.vault), 500);

    // The snapshot comes back at the same time — legal on the token side.
    set_snapshot(&w, 1_000, true);
    set_supply(&w, 1_000, 500);
    set_balance(&w, 1_000, &alice, 500);
    advance_to(&w, 1_001);

    assert_eq!(
        client.try_open_claims(&w.owner, &rescued),
        Err(Ok(Error::AlreadyReclaimed)),
        "a distribution whose deposit has already been swept must be terminal"
    );
    assert_eq!(
        token::TokenClient::new(&w.env, &settlement).balance(&w.vault),
        500,
        "the honest distribution's deposit must be untouched"
    );
}

// ---------------------------------------------------------------------------
// Pause — no spec item; the vault's emergency stop
// ---------------------------------------------------------------------------

#[test]
fn pause_halts_every_path_that_moves_settlement_tokens_out() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let (id, ..) =
        seed_opened_with_deadline(&w, 1_000, 1_000, &[(&alice, 500), (&bob, 500)], 5_000);

    client.pause(&w.owner);
    assert!(client.paused());

    let holders = soroban_sdk::vec![&w.env, bob.clone()];
    assert_eq!(client.try_claim(&alice, &id), Err(Ok(Error::Paused)));
    assert_eq!(client.try_distribute(&w.owner, &id, &holders), Err(Ok(Error::Paused)));
    assert_eq!(client.try_distribute_best_effort(&w.owner, &id, &holders), Err(Ok(Error::Paused)));
    advance_to(&w, 5_001);
    let dest = Address::generate(&w.env);
    assert_eq!(client.try_reclaim(&w.owner, &id, &dest), Err(Ok(Error::Paused)));
    assert_eq!(client.distribution(&id).paid, 0, "nothing may leave while paused");
}

// The invariant is "no settlement token leaves the vault", not "nothing
// happens". Value entering is not the hazard a stop exists for, and an
// operator must still be able to repair the configuration that caused the
// pause.
#[test]
fn pause_does_not_block_deposits_or_administration() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, admin) = settlement_token(&w);
    client.pause(&w.owner);

    set_snapshot(&w, 100, true);
    let id = client.create_distribution(&w.owner, &settlement, &100, &1_000, &None);
    mint(&w.env, &settlement, &admin, &w.owner, 1_000);
    client.deposit(&w.owner, &id);
    assert_eq!(client.distribution(&id).state, DistributionState::Funded);

    let excluded = Address::generate(&w.env);
    client.set_eligibility(&w.owner, &excluded, &false);
    assert!(!client.is_eligible(&excluded));

    // ⚠ **`open_claims` is not among them: it is gated.** `pause.rs`'s
    // header cites `open_claims` being one-way as a reason the vault needs a
    // halt, although it moves no token. The call fixes `snapshot_supply`
    // permanently, and `AlreadyOpen`
    // makes it unrepeatable, so during a pause called *because* something is
    // wrong the same operator could otherwise commit the distribution
    // irreversibly.
    //
    // The repair path is what this test exists to protect, and it is untouched:
    // `create_distribution`, `deposit` and `set_eligibility` above all still
    // work while paused.
    let holder = Address::generate(&w.env);
    set_supply(&w, 100, 1_000);
    set_balance(&w, 100, &holder, 1_000);
    set_balance(&w, 100, &excluded, 0);
    advance_to(&w, 101);
    assert_eq!(
        client.try_open_claims(&w.owner, &id),
        Err(Ok(Error::Paused)),
        "the commitment is halted; the repair calls above are not"
    );

    client.unpause(&w.owner);
    client.open_claims(&w.owner, &id);
    assert_eq!(client.distribution(&id).state, DistributionState::Open);
}

#[test]
fn unpause_restores_payouts() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let (id, ..) = seed_opened_with_deadline(&w, 1_000, 1_000, &[(&alice, 1_000)], 5_000);

    client.pause(&w.owner);
    assert_eq!(client.try_claim(&alice, &id), Err(Ok(Error::Paused)));
    client.unpause(&w.owner);
    assert!(!client.paused());
    assert_eq!(client.claim(&alice, &id), 1_000);
}

#[test]
fn pause_rejects_a_second_pause_and_unpause_rejects_an_unpaused_vault() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    assert_eq!(client.try_unpause(&w.owner), Err(Ok(Error::NotPaused)));
    client.pause(&w.owner);
    assert_eq!(client.try_pause(&w.owner), Err(Ok(Error::Paused)));
}

#[test]
fn a_vault_starts_unpaused() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    assert!(!client.paused());
}

#[test]
fn pause_succeeds_for_the_pauser_role() {
    let w = deploy(true);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let pauser = Address::generate(&w.env);
    grant(&w, &pauser, roles::PAUSER);
    client.pause(&pauser);
    assert!(client.paused());
}

#[test]
fn pause_rejects_a_caller_holding_an_unrelated_role() {
    let w = deploy(true);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let caller = Address::generate(&w.env);
    // A real role, the wrong one — and deliberately not ADMIN, which passes
    // every check and would prove nothing about PAUSER specifically.
    grant(&w, &caller, roles::DISTRIBUTION_DEPOSITOR);
    assert_eq!(client.try_pause(&caller), Err(Ok(Error::Unauthorised)));
    assert_eq!(client.try_unpause(&caller), Err(Ok(Error::Unauthorised)));
}

#[test]
fn pause_owner_only_path() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let outsider = Address::generate(&w.env);
    assert_eq!(client.try_pause(&outsider), Err(Ok(Error::Unauthorised)));
    client.pause(&w.owner);
    assert!(client.paused());
}

// ---------------------------------------------------------------------------
// reclaim's rescue — the second permanently-unopenable case
// ---------------------------------------------------------------------------

/// A funded distribution against a snapshot at which the token had **no
/// supply** can never be opened, and without the rescue the deposit would be
/// locked in the vault forever.
///
/// Reachable without malice: schedule a snapshot, let its time pass before the
/// token is issued, then distribute against it. With `claim_deadline: None` —
/// an accepted input, see `create_accepts_no_deadline` — `open_claims` returns
/// `NoSnapshotSupply` forever, and only the rescue lets `reclaim` through.
#[test]
fn reclaim_rescues_a_funded_distribution_whose_snapshot_had_no_supply() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, admin) = settlement_token(&w);

    set_snapshot(&w, 100, true);
    set_supply(&w, 100, 0);

    let id = client.create_distribution(&w.owner, &settlement, &100, &1_000, &None);
    mint(&w.env, &settlement, &admin, &w.owner, 1_000);
    client.deposit(&w.owner, &id);
    advance_to(&w, 200);

    // Still permanently unopenable — the rescue does not change that.
    assert_eq!(client.try_open_claims(&w.owner, &id), Err(Ok(Error::NoSnapshotSupply)));

    // But the deposit has a way out.
    client.reclaim(&w.owner, &id, &w.owner);

    let bal = soroban_sdk::token::TokenClient::new(&w.env, &settlement);
    assert_eq!(bal.balance(&w.vault), 0, "the deposit is recovered");
    assert_eq!(bal.balance(&w.owner), 1_000);
    // Terminal, on the same reasoning as the snapshot-gone rescue: a
    // reopenable swept distribution would pay twice out of the shared
    // settlement balance. `claim::add_paid` also refuses that (V-1); the
    // terminality is the independent guard.
    assert_eq!(client.distribution(&id).state, DistributionState::Reclaimed);
}

/// **The negative that keeps the rescue narrow.** Excluding every holder does
/// not make a distribution unopenable: the denominator is the snapshot's whole
/// supply, so it opens, and its shares wait in the vault. The rescue,
/// which may release a deposit before any window closes, must therefore not
/// fire. Only permanently unopenable states qualify.
///
/// Without this, excluding every holder would be an unconditional early
/// withdrawal for any funded distribution, which is the wider rescue this
/// deliberately does not offer.
#[test]
fn reclaim_does_not_rescue_a_distribution_whose_holders_are_all_excluded() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, admin) = settlement_token(&w);
    let holder = Address::generate(&w.env);

    set_snapshot(&w, 100, true);
    set_supply(&w, 100, 1_000);
    set_balance(&w, 100, &holder, 1_000);

    let id = client.create_distribution(&w.owner, &settlement, &100, &1_000, &None);
    mint(&w.env, &settlement, &admin, &w.owner, 1_000);
    client.deposit(&w.owner, &id);
    client.set_eligibility(&w.owner, &holder, &false);
    advance_to(&w, 200);

    assert_eq!(client.try_reclaim(&w.owner, &id, &w.owner), Err(Ok(Error::ClaimWindowOpen)));
    client.open_claims(&w.owner, &id);
    assert_eq!(client.distribution(&id).state, DistributionState::Open);
    assert_eq!(client.try_reclaim(&w.owner, &id, &w.owner), Err(Ok(Error::ClaimWindowOpen)));

    // Re-admitted, the holder is paid the share that waited for them.
    client.set_eligibility(&w.owner, &holder, &true);
    assert_eq!(client.claim(&holder, &id), 1_000);
}

// ---------------------------------------------------------------------------
// Accepted risk: a pause spanning the claim window nullifies it
// ---------------------------------------------------------------------------

/// **This test asserts a known weakness, not desired behaviour.** It exists so
/// the weakness is executable rather than a paragraph nobody re-reads, and so
/// that any change to it — deliberate or accidental — fails here first.
///
/// `claim_deadline` is wall-clock and `pause` gates `claim` and `distribute`,
/// so a single `PAUSER` can pause before the window closes, let it lapse,
/// unpause, and `reclaim` the entire deposit to any address. A holder who was
/// entitled to the whole distribution and never had a chance to take it ends
/// with nothing. A deadline, once set, cannot be moved (`set_claim_deadline`
/// only adds one where there is none; D-60).
///
/// **Accepted** (AR-1) on the basis that a CMTAT vault's
/// operators are identified and accountable rather than anonymous, so the
/// residual is a governance matter rather than a protocol one. Two remedies are
/// deliberately not taken: freezing the deadline for the duration
/// of a pause, and adding a deadline-extension setter. If the risk assessment
/// changes, the first is the real fix — the second only lets a well-intentioned
/// operator repair damage, and the risk is about an operator who is not.
#[test]
fn accepted_risk_a_pause_spanning_the_deadline_nullifies_the_claim_window() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, admin) = settlement_token(&w);
    let holder = Address::generate(&w.env);
    let destination = Address::generate(&w.env);

    set_snapshot(&w, 100, true);
    set_supply(&w, 100, 1_000);
    set_balance(&w, 100, &holder, 1_000);

    // A window that looks fair: ~900 seconds of claim time.
    let id = client.create_distribution(&w.owner, &settlement, &100, &1_000, &Some(1_000));
    mint(&w.env, &settlement, &admin, &w.owner, 1_000);
    client.deposit(&w.owner, &id);
    advance_to(&w, 101);
    client.open_claims(&w.owner, &id);

    // The holder is entitled to all of it and could take it now.
    assert_eq!(client.claimable(&id, &holder), 1_000);

    client.pause(&w.owner);
    advance_to(&w, 500);
    assert_eq!(client.try_claim(&holder, &id), Err(Ok(Error::Paused)));
    advance_to(&w, 1_001); // the window lapses while nobody can claim
    client.unpause(&w.owner);

    // The entitlement is gone — the clock ran while the door was locked.
    assert_eq!(client.claimable(&id, &holder), 0);
    assert_eq!(client.try_claim(&holder, &id), Err(Ok(Error::ClaimWindowClosed)));

    // And the whole deposit is sweepable to an arbitrary address.
    assert_eq!(client.reclaim(&w.owner, &id, &destination), 1_000);
    let bal = token::TokenClient::new(&w.env, &settlement);
    assert_eq!(bal.balance(&destination), 1_000);
    assert_eq!(bal.balance(&holder), 0, "the holder got nothing they were owed");
}

// ---------------------------------------------------------------------------
// A claim window that was closed before it opened
// ---------------------------------------------------------------------------
//
// Ordering `claim_deadline` against `snapshot_time` alone is not enough. Item
// 27 permits naming an already-created snapshot, so that ordering says nothing
// about whether the window is still open: a deadline of `snapshot_time + 1`
// against last year's snapshot passes it and is lapsed before it is written.
//
// Without the clock check, end to end: created, funded, `open_claims`
// returning `Open`, `claim` refusing every holder with `ClaimWindowClosed`,
// and `reclaim` handing the entire 1,000 to an address of the caller's
// choosing. Distinct from AR-1 (`security-notes.md`), which needs a `PAUSER`
// and a wait; this needs neither.

/// The lapsed-at-creation distribution: a real, long-past snapshot and a
/// deadline one second after it. Refused at creation — before the
/// depositor's money is in the vault, which is the only point at which
/// refusing costs nobody anything.
#[test]
fn create_rejects_a_deadline_that_has_already_lapsed() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);
    set_snapshot(&w, 100, true);
    advance_to(&w, 5_000); // the snapshot at 100 is long past

    assert_eq!(
        client.try_create_distribution(&w.owner, &settlement, &100, &1_000, &Some(101)),
        Err(Ok(Error::ClaimDeadlineInPast))
    );
    assert_eq!(client.distribution_count(), 0, "nothing may be left behind");
}

/// The boundary: a deadline of exactly *now* closes in the ledger it opened,
/// so it is refused on the same reasoning as `ClaimPeriodZero`. One second
/// later is a real window and is accepted.
#[test]
fn create_rejects_a_deadline_of_exactly_now_and_accepts_the_next_second() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);
    set_snapshot(&w, 100, true);
    advance_to(&w, 5_000);

    assert_eq!(
        client.try_create_distribution(&w.owner, &settlement, &100, &1_000, &Some(5_000)),
        Err(Ok(Error::ClaimDeadlineInPast))
    );
    client.create_distribution(&w.owner, &settlement, &100, &1_000, &Some(5_001));
}

/// The ordering errors stay distinct. A deadline before its snapshot is still
/// `ClaimDeadlineBeforeSnapshot` even when it is also in the past, because
/// that is the ordering the caller has to fix first.
#[test]
fn create_names_the_snapshot_ordering_first_when_both_orderings_fail() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);
    set_snapshot(&w, 100, true);
    advance_to(&w, 5_000);

    assert_eq!(
        client.try_create_distribution(&w.owner, &settlement, &100, &1_000, &Some(50)),
        Err(Ok(Error::ClaimDeadlineBeforeSnapshot))
    );
}

/// The same defect reached by waiting rather than by bad input: a distribution
/// created with a perfectly good window, funded, and then simply not opened
/// until the window lapsed. Nothing forces an operator to call `open_claims`
/// promptly, so this needs no mistake at creation at all.
///
/// `open_claims` must refuse, and refusing must not lock the deposit in —
/// `reclaim`'s `Funded`-with-a-closed-window path is exactly the state it
/// leaves behind, so the money comes back out.
#[test]
fn open_claims_refuses_a_window_that_lapsed_before_it_was_opened() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, admin) = settlement_token(&w);
    let holder = Address::generate(&w.env);
    let destination = Address::generate(&w.env);

    set_snapshot(&w, 100, true);
    set_supply(&w, 100, 1_000);
    set_balance(&w, 100, &holder, 1_000);

    // Created at t=0 with a window running to 200 — good on both orderings.
    let id = client.create_distribution(&w.owner, &settlement, &100, &1_000, &Some(200));
    mint(&w.env, &settlement, &admin, &w.owner, 1_000);
    client.deposit(&w.owner, &id);

    advance_to(&w, 201); // the operator was late
    assert_eq!(client.try_open_claims(&w.owner, &id), Err(Ok(Error::ClaimWindowClosed)));
    assert_eq!(client.distribution(&id).state, DistributionState::Funded);

    // Not a lock: the deposit is still recoverable in full.
    assert_eq!(client.reclaim(&w.owner, &id, &destination), 1_000);
    assert_eq!(token::TokenClient::new(&w.env, &settlement).balance(&destination), 1_000);
}

/// The negative that keeps the gate narrow: a window still open at
/// `open_claims` is unaffected, including on the last second of it.
#[test]
fn open_claims_still_accepts_a_window_open_on_its_final_second() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let holder = Address::generate(&w.env);
    let (id, ..) = seed_opened_with_deadline(&w, 1_000, 1_000, &[(&holder, 1_000)], 200);
    assert_eq!(client.distribution(&id).state, DistributionState::Open);

    // And the same at the deadline itself, which `claim` still honours.
    let w2 = deploy(false);
    let client2 = DistributionVaultContractClient::new(&w2.env, &w2.vault);
    let (settlement, admin) = settlement_token(&w2);
    let holder2 = Address::generate(&w2.env);
    set_snapshot(&w2, 100, true);
    set_supply(&w2, 100, 1_000);
    set_balance(&w2, 100, &holder2, 1_000);
    let id2 = client2.create_distribution(&w2.owner, &settlement, &100, &1_000, &Some(200));
    mint(&w2.env, &settlement, &admin, &w2.owner, 1_000);
    client2.deposit(&w2.owner, &id2);
    advance_to(&w2, 200);
    client2.open_claims(&w2.owner, &id2);
    assert_eq!(client2.claim(&holder2, &id2), 1_000);
}

/// `schedule_distributions` derives every member's deadline as `snapshot_time
/// + claim_period`, so a batch on past record dates with a short period
/// produces the same lapsed windows one at a time. The whole batch aborts —
/// no member is left behind, on the same terms as a bad snapshot
/// (`schedule_distributions_rejects_the_whole_batch_on_one_bad_snapshot`).
#[test]
fn schedule_rejects_a_batch_whose_derived_deadlines_have_already_lapsed() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (settlement, _admin) = settlement_token(&w);
    let batch = payments(&w, 100, 3, 500);
    advance_to(&w, 5_000); // every record date is past, and so is every deadline

    assert_eq!(
        client.try_schedule_distributions(&w.owner, &settlement, &batch, &Some(10)),
        Err(Ok(Error::ClaimDeadlineInPast))
    );
    assert_eq!(client.distribution_count(), 0);
    assert_eq!(client.schedule_count(), 0);
}

// ---------------------------------------------------------------------------
// Under-funding: a settlement asset that skims transfers
// ---------------------------------------------------------------------------
//
// Recording the declared amount without measuring what arrived would leave a
// vault funded by a fee-on-transfer asset opening claims against a pool it
// does not hold: 1,000 declared, 990 delivered, the first of two equal holders
// paid in full and the second receiving a bare host `Abort` — not a named
// error, and permanent, because nothing can top the vault up afterwards.
//
// The settlement token is chosen per distribution here, so every deposit is
// measured.

/// A settlement asset that skims 1% of every transfer. Only the three members
/// the vault actually calls — `transfer`, and `balance` for the measurement —
/// plus a `mint` for the fixtures.
#[contract]
struct MockFeeToken;

#[contractimpl]
impl MockFeeToken {
    pub fn mint(e: Env, to: Address, amount: i128) {
        let b: i128 = e.storage().persistent().get(&to).unwrap_or(0);
        e.storage().persistent().set(&to, &(b + amount));
    }

    pub fn balance(e: Env, id: Address) -> i128 {
        e.storage().persistent().get(&id).unwrap_or(0)
    }

    /// Debits the sender `amount`, credits the recipient `amount - amount/100`.
    pub fn transfer(e: Env, from: Address, to: Address, amount: i128) {
        let from_balance: i128 = e.storage().persistent().get(&from).unwrap_or(0);
        if from_balance < amount {
            panic!("insufficient balance");
        }
        e.storage().persistent().set(&from, &(from_balance - amount));
        let to_balance: i128 = e.storage().persistent().get(&to).unwrap_or(0);
        e.storage().persistent().set(&to, &(to_balance + amount - amount / 100));
    }
}

/// A settlement asset that credits *more* than it was sent — the shape of a
/// rebase upward landing between the two balance reads. Accepted: rejecting a
/// deposit that over-delivered would help nobody.
#[contract]
struct MockRewardingToken;

#[contractimpl]
impl MockRewardingToken {
    pub fn mint(e: Env, to: Address, amount: i128) {
        let b: i128 = e.storage().persistent().get(&to).unwrap_or(0);
        e.storage().persistent().set(&to, &(b + amount));
    }

    pub fn balance(e: Env, id: Address) -> i128 {
        e.storage().persistent().get(&id).unwrap_or(0)
    }

    pub fn transfer(e: Env, from: Address, to: Address, amount: i128) {
        let from_balance: i128 = e.storage().persistent().get(&from).unwrap_or(0);
        e.storage().persistent().set(&from, &(from_balance - amount));
        let to_balance: i128 = e.storage().persistent().get(&to).unwrap_or(0);
        e.storage().persistent().set(&to, &(to_balance + amount + amount / 100));
    }
}

/// The skim, refused at the only moment refusing is cheap. The whole
/// invocation unwinds, so the distribution is left `Created` and the
/// depositor keeps their money — an operator can pick a different asset
/// rather than discovering the shortfall through a stranded holder.
#[test]
fn deposit_rejects_a_settlement_asset_that_delivers_less_than_declared() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let settlement = w.env.register(MockFeeToken, ());
    let fee_token = MockFeeTokenClient::new(&w.env, &settlement);

    set_snapshot(&w, 100, true);
    let id = client.create_distribution(&w.owner, &settlement, &100, &1_000, &None);
    fee_token.mint(&w.owner, &1_000);

    assert_eq!(client.try_deposit(&w.owner, &id), Err(Ok(Error::DepositUnderFunded)));
    assert_eq!(client.distribution(&id).state, DistributionState::Created);
    assert_eq!(fee_token.balance(&w.vault), 0, "the whole invocation unwound");
    assert_eq!(fee_token.balance(&w.owner), 1_000, "including the debit");
}

/// The reason it has to be caught at `deposit` and not left to the claim path:
/// without the guard the vault reaches `Open` holding less than it owes, pays
/// the early claimants in full, and gives the last one a bare `Abort`. This
/// asserts that state stays unreachable — the
/// distribution never opens, so no holder is ever told they have an
/// entitlement the vault cannot honour.
#[test]
fn an_underfunded_distribution_never_reaches_open() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let settlement = w.env.register(MockFeeToken, ());
    let fee_token = MockFeeTokenClient::new(&w.env, &settlement);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);

    set_snapshot(&w, 100, true);
    set_supply(&w, 100, 1_000);
    set_balance(&w, 100, &alice, 500);
    set_balance(&w, 100, &bob, 500);

    let id = client.create_distribution(&w.owner, &settlement, &100, &1_000, &None);
    fee_token.mint(&w.owner, &1_000);
    assert!(client.try_deposit(&w.owner, &id).is_err());

    advance_to(&w, 101);
    assert_eq!(client.try_open_claims(&w.owner, &id), Err(Ok(Error::NotFunded)));
    assert_eq!(client.try_claim(&alice, &id), Err(Ok(Error::ClaimsNotOpen)));
}

/// The guard is one-sided on purpose. An asset that over-delivers funds the
/// distribution normally; the surplus is untracked dust, since `reclaim`
/// sweeps `amount - paid` and never the raw balance.
#[test]
fn deposit_accepts_a_settlement_asset_that_delivers_more_than_declared() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let settlement = w.env.register(MockRewardingToken, ());
    let rewarding = MockRewardingTokenClient::new(&w.env, &settlement);

    set_snapshot(&w, 100, true);
    let id = client.create_distribution(&w.owner, &settlement, &100, &1_000, &None);
    rewarding.mint(&w.owner, &1_000);

    client.deposit(&w.owner, &id);
    assert_eq!(client.distribution(&id).state, DistributionState::Funded);
    assert_eq!(client.distribution(&id).amount, 1_000, "the declared amount is untouched");
    assert_eq!(rewarding.balance(&w.vault), 1_010);
}

/// The measurement must be of *this* deposit, not of the vault's balance in
/// the asset — several distributions share one settlement token, so a vault
/// already holding another distribution's deposit must neither mask a
/// shortfall nor be mistaken for the incoming funds.
#[test]
fn the_deposit_measurement_is_of_the_delta_not_the_vaults_balance() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let settlement = w.env.register(MockFeeToken, ());
    let fee_token = MockFeeTokenClient::new(&w.env, &settlement);

    // The vault already holds plenty of this asset — enough to cover the
    // shortfall of the deposit that follows, if the check looked at the total.
    fee_token.mint(&w.vault, &10_000);

    set_snapshot(&w, 100, true);
    let id = client.create_distribution(&w.owner, &settlement, &100, &1_000, &None);
    fee_token.mint(&w.owner, &1_000);

    assert_eq!(client.try_deposit(&w.owner, &id), Err(Ok(Error::DepositUnderFunded)));
    assert_eq!(fee_token.balance(&w.vault), 10_000, "and the pre-existing holding is untouched");
}

// ---------------------------------------------------------------------------
// `open_claims` against the real snapshot engine
// ---------------------------------------------------------------------------
//
// [`MockSnapshotEngine`]'s `snapshot_balance_of_exact` is one map lookup. The
// real engine reads the account cursor, binary-searches its entries, and for
// an account with nothing recorded falls through to the bound token, a second
// cross-contract hop, so the mock understates the per-account cost several
// times over. The tests below use the real engine, so the entries they count
// are the ones a deployed vault reads.

/// The bound token, as far as the snapshot engine is concerned: the two
/// members of [`cmtat_types::LiveBalance`] its fall-through read calls. A
/// dormant account — which is what an ineligible one typically is — has
/// nothing recorded at the snapshot, so that fall-through is the path these
/// measurements actually take, and the expensive one.
///
/// The figures are deliberately round rather than realistic: every holder
/// resolves to 100 out of a supply of 1,000,000, which is enough for
/// `distribute` to pay each of them and for `open_claims` to find a positive
/// supply.
#[contract]
struct MockLiveBalanceToken;

#[contractimpl]
impl MockLiveBalanceToken {
    pub fn balance(_e: Env, _holder: Address) -> i128 {
        100
    }

    pub fn total_supply(_e: Env) -> i128 {
        1_000_000
    }

    // V-1's guard walks engine -> `bound_token` -> `snapshot_engine`, so a
    // token used in a real-engine measurement has to close the loop or every
    // call it measures reverts before doing any work. These three measurements
    // are the reason the check is hoisted out of the per-account loops: they
    // are what would have paid for it otherwise.
    pub fn set_snapshot_engine(e: Env, engine: Option<Address>) {
        e.storage().persistent().set(&Symbol::new(&e, "engine"), &engine);
        e.storage().persistent().set(&Symbol::new(&e, "since"), &e.ledger().timestamp());
    }

    pub fn snapshot_engine(e: Env) -> Option<Address> {
        e.storage().persistent().get(&Symbol::new(&e, "engine")).unwrap_or(None)
    }

    pub fn snapshot_engine_bound_since(e: Env) -> Option<u64> {
        e.storage().persistent().get(&Symbol::new(&e, "since"))
    }
}

/// The footprint of one `open_claims` with `n` excluded accounts, against the
/// **real** `snapshot-engine` contract.
fn real_engine_open_claims_footprint(n: u32) -> u32 {
    use snapshot_engine::{SnapshotEngineContract, SnapshotEngineContractClient};

    let env = Env::default();
    env.mock_all_auths();
    let owner = Address::generate(&env);
    let token = env.register(MockLiveBalanceToken, ());
    let engine =
        env.register(SnapshotEngineContract, (owner.clone(), None::<Address>, token.clone()));
    env.as_contract(&token, || {
        MockLiveBalanceToken::set_snapshot_engine(env.clone(), Some(engine.clone()));
    });
    SnapshotEngineContractClient::new(&env, &engine).schedule_snapshot(&owner, &100);

    let vault = env.register(DistributionVaultContract, (owner.clone(), None::<Address>, engine));
    let client = DistributionVaultContractClient::new(&env, &vault);

    let admin = Address::generate(&env);
    let settlement = env.register_stellar_asset_contract_v2(admin).address();
    let id = client.create_distribution(&owner, &settlement, &100, &1_000, &None);
    token::StellarAssetClient::new(&env, &settlement).mint(&owner, &1_000);
    client.deposit(&owner, &id);

    for _ in 0..n {
        client.set_eligibility(&owner, &Address::generate(&env), &false);
    }

    env.ledger().set_timestamp(101);
    env.cost_estimate().budget().reset_unlimited();
    client.open_claims(&owner, &id);
    let r = env.cost_estimate().resources();
    r.disk_read_entries + r.memory_read_entries + r.write_entries
}

/// `open_claims` reads no excluded account: the same footprint with none
/// excluded and with fifty. This is what lets the vault exclude any number of
/// accounts. Instructions are not compared: in this harness they grow with all
/// the state the test has written, which the fifty exclusions add to, not only
/// with what the call reads.
#[test]
fn open_claims_reads_the_same_entries_however_many_accounts_are_excluded() {
    assert_eq!(real_engine_open_claims_footprint(0), real_engine_open_claims_footprint(50));
}

/// A vault reading the **real** `snapshot-engine`, with `n` record dates
/// scheduled on it and `amount` of a settlement asset minted to the owner.
/// Returns the env, the owner, the vault, the settlement token and the
/// scheduled times.
fn real_engine_world(n: u32, amount: i128) -> (Env, Address, Address, Address, Vec<u64>) {
    use snapshot_engine::{SnapshotEngineContract, SnapshotEngineContractClient};

    let env = Env::default();
    env.mock_all_auths();
    let owner = Address::generate(&env);
    let token = env.register(MockLiveBalanceToken, ());
    let engine =
        env.register(SnapshotEngineContract, (owner.clone(), None::<Address>, token.clone()));
    env.as_contract(&token, || {
        MockLiveBalanceToken::set_snapshot_engine(env.clone(), Some(engine.clone()));
    });
    let engine_client = SnapshotEngineContractClient::new(&env, &engine);

    let mut times = Vec::new(&env);
    for i in 0..n {
        let t = 1_000 + (i as u64) * 100;
        engine_client.schedule_snapshot(&owner, &t);
        times.push_back(t);
    }

    let vault = env.register(DistributionVaultContract, (owner.clone(), None::<Address>, engine));
    let settlement = env.register_stellar_asset_contract_v2(Address::generate(&env)).address();
    token::StellarAssetClient::new(&env, &settlement).mint(&owner, &amount);
    (env, owner, vault, settlement, times)
}

/// A measured-fit guard for `schedule_distributions`, as
/// [`distribute_at_its_measured_fit_with_excluded_holders`] is for `distribute`. At 150 payments the host refuses the call on
/// **459 footprint entries against a cap of 400, and 44,652 bytes of contract
/// events against a cap of 16,384**. The events cap is one no
/// instruction-based derivation can find — a `DistributionCreated` event costs
/// about 296 bytes, so 16,384 bytes is fewer than 55 payments however cheap
/// the CPU is.
///
/// Run at **31** payments, well inside the 54 that fit with every contract as
/// Wasm (SN-22, events binding). Native registration pays no Wasm memory, so
/// this pins the instruction cost at that size, not the fit itself.
#[test]
fn schedule_at_its_measured_fit_stays_within_the_instruction_budget() {
    extern crate std;

    let n = 31;
    let (env, owner, vault, settlement, times) = real_engine_world(n, 1_000);
    let client = DistributionVaultContractClient::new(&env, &vault);

    let mut batch = Vec::new(&env);
    for t in times.iter() {
        batch.push_back(ScheduledPayment { snapshot_time: t, amount: 10 });
    }

    env.cost_estimate().budget().reset_unlimited();
    client.schedule_distributions(&owner, &settlement, &batch, &None);
    let cost = env.cost_estimate().resources().instructions;
    std::println!("schedule_distributions, real engine, {n} payments {cost:>12}");

    assert!(
        cost < 20_000_000,
        "{n} payments must stay within 40,000,000 instructions, halved for the Wasm x2 \
         margin. Got {cost}; re-measure the fit in SN-22."
    );
}

/// And for `distribute`. Natively, the host refuses the call from about 38
/// holders upward on the contract-events cap — a `Claimed` event plus the
/// settlement token's own transfer event costs roughly 420 bytes per holder.
///
/// Run at **14** holders, well inside the 38 that fit with every contract as
/// Wasm for holders with no snapshot history (SN-22, events binding). Native registration pays no Wasm memory, so
/// this pins the instruction cost at that size, not the fit itself.
#[test]
fn distribute_at_its_measured_fit_stays_within_the_instruction_budget() {
    extern crate std;

    let n = 14;
    let (env, owner, vault, settlement, times) = real_engine_world(1, 100_000);
    let client = DistributionVaultContractClient::new(&env, &vault);
    let record_date = times.get(0).expect("one scheduled time");

    let id = client.create_distribution(&owner, &settlement, &record_date, &100_000, &None);
    client.deposit(&owner, &id);
    env.ledger().set_timestamp(record_date + 1);
    client.open_claims(&owner, &id);

    let mut holders = Vec::new(&env);
    for _ in 0..n {
        holders.push_back(Address::generate(&env));
    }

    env.cost_estimate().budget().reset_unlimited();
    client.distribute(&owner, &id, &holders);
    let cost = env.cost_estimate().resources().instructions;
    std::println!("distribute, real engine, {n} holders {cost:>12}");

    assert!(
        cost < 20_000_000,
        "{n} holders must stay within 40,000,000 instructions, halved for the Wasm x2 \
         margin. Got {cost}; re-measure the fit in SN-22."
    );
}

// `distribute_best_effort` at the same fit. Every refused holder costs a
// failed transfer plus the two calls `vault_cannot_pay` makes to rule out the
// vault, so a batch of nothing but refusals is the path's worst case and has to
// fit the same budget. Classic accounts with no trustline, so the SAC refuses
// each one (error 13) while the vault itself can pay.
#[test]
fn best_effort_at_its_measured_fit_with_every_holder_refused_fits_the_budget() {
    extern crate std;
    use soroban_sdk::xdr::{AccountId, PublicKey, ScAddress, Uint256};
    use soroban_sdk::TryFromVal;

    let n = 14;
    let (env, owner, vault, settlement, times) = real_engine_world(1, 100_000);
    let client = DistributionVaultContractClient::new(&env, &vault);
    let record_date = times.get(0).expect("one scheduled time");

    let id = client.create_distribution(&owner, &settlement, &record_date, &100_000, &None);
    client.deposit(&owner, &id);
    env.ledger().set_timestamp(record_date + 1);
    client.open_claims(&owner, &id);

    let mut holders = Vec::new(&env);
    for i in 0..n {
        let key = PublicKey::PublicKeyTypeEd25519(Uint256([i as u8 + 1; 32]));
        let account = ScAddress::Account(AccountId(key));
        holders.push_back(Address::try_from_val(&env, &account).expect("a classic account"));
    }

    env.cost_estimate().budget().reset_unlimited();
    let left = client.distribute_best_effort(&owner, &id, &holders);
    let resources = env.cost_estimate().resources();
    let cost = resources.instructions;
    let events = resources.contract_events_size_bytes;
    std::println!("distribute, real engine, {n} holders all refused        {cost:>12} {events:>6}");

    assert!(
        vault_emitted_by(
            &env,
            &vault,
            &crate::claim::Distributed { id, caller: owner.clone(), holders_paid: 0 }
        ),
        "every holder refused, none paid, and the call still succeeded"
    );
    assert_eq!(left.len(), n, "refused by the token, not skipped for a zero balance");
    assert!(
        cost < 20_000_000,
        "the all-refused batch must fit the same budget as the all-paid one. Got {cost} at \
         {n} holders."
    );
}

// ---------------------------------------------------------------------------
// V-1 — an orphaned snapshot engine must not be paid against
// ---------------------------------------------------------------------------
//
// The chain:
//
//   1. `snapshot_balance_of_exact` rejects a *time* that was never scheduled,
//      then resolves through `resolve_account`, which falls through to the
//      bound token's **live** balance for any account with no entry covering
//      that time. That is correct by design and matches the reference's
//      `_valueAt`: an account that never moved holds today what it held then.
//   2. It stops being correct the moment an engine stops being told about
//      transfers, because then *no* account has entries and every one of them
//      resolves live.
//   3. The claim marker is `Claimed(id, address)`, so the same tokens moved to
//      a fresh address are a fresh claim.
//   4. The vault's engine binding is constructor-only, while the token's
//      `set_snapshot_engine` may **replace** its engine (D-53) — sanctioned,
//      and the documented escape from an unreachable one.
//
// So a permitted admin action puts the system into state 2, and 2 + 3 pays
// strangers. Without the binding check and `add_paid`'s bound, six addresses
// that held nothing at the record date would each be paid 100 against a
// 300-unit distribution, emptying the vault and leaving a second, correctly
// funded distribution unable to pay anybody. The `v1_*` tests below pin that
// this does not happen.
//
// **Why the fall-through is not itself the bug.** With the
// binding intact it is sound, and provably so: a snapshot must be scheduled
// before its time, scheduling happens on an attached engine, and an attached
// engine sees every subsequent transfer — so anyone who moved after attachment
// has an entry, and anyone who did not still holds what they held. Only
// severing the binding breaks that, which is why the guard is the binding
// check and not a change to the read.

/// The V-1 sequence, refused. A real `snapshot-engine` with a scheduled
/// snapshot and no `operate_on_transfer` ever delivered — the state a replaced
/// engine is left in.
#[contract]
struct SmallSupplyToken;

#[contractimpl]
impl SmallSupplyToken {
    pub fn balance(_e: Env, _holder: Address) -> i128 {
        100
    }
    pub fn total_supply(_e: Env) -> i128 {
        300
    }
    pub fn set_snapshot_engine(e: Env, engine: Option<Address>) {
        e.storage().persistent().set(&Symbol::new(&e, "engine"), &engine);
        e.storage().persistent().set(&Symbol::new(&e, "since"), &e.ledger().timestamp());
    }
    pub fn snapshot_engine(e: Env) -> Option<Address> {
        e.storage().persistent().get(&Symbol::new(&e, "engine")).unwrap_or(None)
    }
    pub fn snapshot_engine_bound_since(e: Env) -> Option<u64> {
        e.storage().persistent().get(&Symbol::new(&e, "since"))
    }
}

/// A vault over a real engine, bound both ways, holding two equally funded
/// distributions that share one settlement balance. Returns everything needed
/// to orphan the engine afterwards.
#[allow(clippy::type_complexity)]
fn v1_world() -> (Env, DistributionVaultContractClient<'static>, Address, Address, Address, u64, u64)
{
    use snapshot_engine::{SnapshotEngineContract, SnapshotEngineContractClient};

    let env = Env::default();
    env.mock_all_auths();
    let owner = Address::generate(&env);
    let token = env.register(SmallSupplyToken, ());
    let engine =
        env.register(SnapshotEngineContract, (owner.clone(), None::<Address>, token.clone()));
    env.as_contract(&token, || {
        SmallSupplyToken::set_snapshot_engine(env.clone(), Some(engine.clone()));
    });
    SnapshotEngineContractClient::new(&env, &engine).schedule_snapshot(&owner, &100);

    let vault =
        env.register(DistributionVaultContract, (owner.clone(), None::<Address>, engine.clone()));
    let client = DistributionVaultContractClient::new(&env, &vault);

    let admin = Address::generate(&env);
    let settlement = token::StellarAssetClient::new(
        &env,
        &env.register_stellar_asset_contract_v2(admin).address(),
    );
    let settlement_addr = settlement.address.clone();
    settlement.mint(&owner, &600);

    let d1 = client.create_distribution(&owner, &settlement_addr, &100, &300, &None);
    client.deposit(&owner, &d1);
    let d2 = client.create_distribution(&owner, &settlement_addr, &100, &300, &None);
    client.deposit(&owner, &d2);

    env.ledger().set_timestamp(101);
    (env, client, vault, settlement_addr, token, d1, d2)
}

/// Point the real world's token at a different engine — `set_snapshot_engine`
/// on a real token, the sanctioned operation that opens V-1.
fn orphan_real_engine(env: &Env, token: &Address) {
    let other = Address::generate(env);
    env.as_contract(token, || {
        SmallSupplyToken::set_snapshot_engine(env.clone(), Some(other));
    });
}

/// **The headline.** The exact sequence that would empty the vault stops at
/// the first call, and the money stays where it is.
#[test]
fn v1_orphaned_engine_cannot_be_paid_against() {
    let (env, client, vault, settlement, token, d1, d2) = v1_world();
    orphan_real_engine(&env, &token);

    assert_eq!(
        client.try_open_claims(&client.owner(), &d1),
        Err(Ok(Error::SnapshotEngineNotCurrent)),
        "an orphaned engine must not open claims: six strangers would empty the vault"
    );

    assert_eq!(
        token::TokenClient::new(&env, &settlement).balance(&vault),
        600,
        "both deposits intact"
    );
    assert_eq!(client.distribution(&d2).amount, 300);
}

/// The same world with the binding intact still works — the guard rejects the
/// orphaned case and nothing else.
#[test]
fn v1_guard_does_not_disturb_a_current_engine() {
    let (env, client, _vault, _settlement, _token, d1, _d2) = v1_world();
    client.open_claims(&client.owner(), &d1);
    assert_eq!(
        client.claim(&Address::generate(&env), &d1),
        100,
        "the fall-through is sound while the engine is current, and is unchanged"
    );
}

/// **An engine replaced *after* claims are already open.** A gate-only check
/// would leave this live.
#[test]
fn v1_engine_replaced_after_claims_open_stops_further_claims() {
    let (env, client, _vault, _settlement, token, d1, _d2) = v1_world();
    client.open_claims(&client.owner(), &d1);
    assert_eq!(client.claim(&Address::generate(&env), &d1), 100, "one legitimate claim first");

    orphan_real_engine(&env, &token);

    assert_eq!(
        client.try_claim(&Address::generate(&env), &d1),
        Err(Ok(Error::SnapshotEngineNotCurrent)),
        "an already-open distribution must stop paying too"
    );
}

/// Every paying entry point, and the view that predicts them. `distribute` is
/// checked once above its loop, not per holder.
#[test]
fn v1_guard_covers_every_paying_entry_point() {
    let w = deploy(false);
    set_snapshot(&w, 100, true);
    set_supply(&w, 100, 1_000);
    let holder = Address::generate(&w.env);
    set_balance(&w, 100, &holder, 500);

    let admin = Address::generate(&w.env);
    let settlement = token::StellarAssetClient::new(
        &w.env,
        &w.env.register_stellar_asset_contract_v2(admin).address(),
    );
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    settlement.mint(&w.owner, &1_000);
    let id = client.create_distribution(&w.owner, &settlement.address, &100, &1_000, &None);
    client.deposit(&w.owner, &id);
    advance_to(&w, 101);
    client.open_claims(&w.owner, &id);

    orphan_engine(&w);

    assert_eq!(client.try_claim(&holder, &id), Err(Ok(Error::SnapshotEngineNotCurrent)), "claim");
    assert_eq!(
        client.try_distribute(&w.owner, &id, &Vec::from_array(&w.env, [holder.clone()])),
        Err(Ok(Error::SnapshotEngineNotCurrent)),
        "distribute"
    );
    assert_eq!(
        client.try_claimable(&id, &holder),
        Err(Ok(Error::SnapshotEngineNotCurrent)),
        "claimable errors rather than reporting 0 — the holder may well be owed something, \
         and what is true is that the vault cannot say how much"
    );
}

/// **The recovery must stay open.** Gating `reclaim` too would convert a
/// payout hole into a fund lock, which is a trade this project refuses.
#[test]
fn v1_reclaim_still_recovers_a_deposit_from_an_orphaned_engine() {
    let w = deploy(false);
    set_snapshot(&w, 100, true);
    set_supply(&w, 100, 1_000);
    let holder = Address::generate(&w.env);
    set_balance(&w, 100, &holder, 500);

    let admin = Address::generate(&w.env);
    let settlement = token::StellarAssetClient::new(
        &w.env,
        &w.env.register_stellar_asset_contract_v2(admin).address(),
    );
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    settlement.mint(&w.owner, &1_000);
    let id = client.create_distribution(&w.owner, &settlement.address, &100, &1_000, &Some(200));
    client.deposit(&w.owner, &id);
    advance_to(&w, 101);
    client.open_claims(&w.owner, &id);

    orphan_engine(&w);
    advance_to(&w, 201);

    client.reclaim(&w.owner, &id, &w.owner);
    assert_eq!(
        token::TokenClient::new(&w.env, &settlement.address).balance(&w.owner),
        1_000,
        "the deposit comes back out; an orphaned engine locks nothing"
    );
}

/// **SN-14.** Re-pointing a token at an engine it used before is
/// ordinary administration — `set_engine` refuses only `current == new`. The
/// identity half of the guard passes afterwards, so without the `bound_since`
/// stamp this would restore claims against an engine that had heard nothing
/// for the whole of the other engine's tenure: V-1 again, with the guard green.
///
/// ⚠ The mock token answers `100` for every address, so "restored" and "still
/// orphaned" are indistinguishable through it. The stamp is what makes the
/// difference observable — re-attachment rewrites it, so it is not before
/// the record date and the guard fails closed.
#[test]
fn v1_repointing_the_token_does_not_restore_claims() {
    let (env, client, _vault, _settlement, token, d1, _d2) = v1_world();
    let engine = client.snapshot_engine();
    orphan_real_engine(&env, &token);
    assert_eq!(
        client.try_open_claims(&client.owner(), &d1),
        Err(Ok(Error::SnapshotEngineNotCurrent))
    );

    // Point it back. Identity is restored; continuity is not, and continuity is
    // what a payout depends on.
    env.as_contract(&token, || {
        SmallSupplyToken::set_snapshot_engine(env.clone(), Some(engine));
    });
    assert_eq!(
        client.try_open_claims(&client.owner(), &d1),
        Err(Ok(Error::SnapshotEngineNotCurrent)),
        "the engine missed everything that happened while it was detached; \
         re-attaching cannot make those balances trustworthy again"
    );
}

/// The other side of the same stamp: an engine attached **before** the record
/// date and never swapped is unaffected. Without this, `bound_since` would be a
/// guard that refuses everything.
#[test]
fn v1_an_engine_attached_before_the_record_date_still_pays() {
    let (env, client, _vault, _settlement, _token, d1, _d2) = v1_world();
    client.open_claims(&client.owner(), &d1);
    assert_eq!(
        client.claim(&Address::generate(&env), &d1),
        100,
        "continuous attachment since before the snapshot is the normal case"
    );
}

// ---------------------------------------------------------------------------
// S-3 / S-4
// ---------------------------------------------------------------------------

/// Build a funded, open distribution with **no** `claim_deadline` — the
/// configuration S-4 locks. Returns the settlement client and the id.
fn open_distribution_without_deadline(w: &World) -> (Address, u64) {
    set_snapshot(w, 100, true);
    set_supply(w, 100, 1_000);
    let admin = Address::generate(&w.env);
    let settlement = token::StellarAssetClient::new(
        &w.env,
        &w.env.register_stellar_asset_contract_v2(admin).address(),
    );
    settlement.mint(&w.owner, &1_000);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let id = client.create_distribution(&w.owner, &settlement.address, &100, &1_000, &None);
    client.deposit(&w.owner, &id);
    advance_to(w, 101);
    client.open_claims(&w.owner, &id);
    (settlement.address.clone(), id)
}

/// **S-4, without the exit.** An open distribution with no deadline cannot be
/// reclaimed — not now, not at any future timestamp.
#[test]
fn s4_an_open_distribution_without_a_deadline_cannot_be_reclaimed() {
    let w = deploy(false);
    let (_settlement, id) = open_distribution_without_deadline(&w);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);

    for t in [200u64, 100_000, 10_000_000, u64::MAX / 2] {
        advance_to(&w, t);
        assert_eq!(
            client.try_reclaim(&w.owner, &id, &w.owner),
            Err(Ok(Error::ClaimWindowOpen)),
            "no timestamp closes a window that has no deadline"
        );
    }
}

/// The exit. A deadline may be added, and after it passes `reclaim` works.
#[test]
fn s4_set_claim_deadline_unlocks_reclaim() {
    let w = deploy(false);
    let (settlement, id) = open_distribution_without_deadline(&w);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);

    let deadline = 101 + WINDOW;
    client.set_claim_deadline(&w.owner, &id, &deadline);
    assert_eq!(client.distribution(&id).claim_deadline, Some(deadline));

    assert_eq!(
        client.try_reclaim(&w.owner, &id, &w.owner),
        Err(Ok(Error::ClaimWindowOpen)),
        "the notice period is real: the window is not closed until it passes"
    );

    advance_to(&w, deadline + 1);
    client.reclaim(&w.owner, &id, &w.owner);
    assert_eq!(
        token::TokenClient::new(&w.env, &settlement).balance(&w.owner),
        1_000,
        "the deposit comes back once holders have had their notice"
    );
}

/// It adds, it does not shorten. A window holders were promised cannot be
/// retracted through this call.
#[test]
fn s4_a_deadline_that_exists_cannot_be_changed() {
    let w = deploy(false);
    set_snapshot(&w, 100, true);
    set_supply(&w, 100, 1_000);
    let admin = Address::generate(&w.env);
    let settlement = token::StellarAssetClient::new(
        &w.env,
        &w.env.register_stellar_asset_contract_v2(admin).address(),
    );
    settlement.mint(&w.owner, &1_000);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let far = 10_000_000u64;
    let id = client.create_distribution(&w.owner, &settlement.address, &100, &1_000, &Some(far));
    client.deposit(&w.owner, &id);
    advance_to(&w, 101);
    // Opened first: `set_claim_deadline` is `Open`-only, so a Funded
    // distribution is refused by the state guard before the already-set guard
    // is reached, and this test is about the latter.
    client.open_claims(&w.owner, &id);

    assert_eq!(
        client.try_set_claim_deadline(&w.owner, &id, &(101 + WINDOW)),
        Err(Ok(Error::ClaimDeadlineAlreadySet)),
        "shortening a promised window is what this call must never do"
    );
    assert_eq!(client.distribution(&id).claim_deadline, Some(far));
}

/// The only clock rule is the one `create_distribution` also applies: a
/// deadline must be in the future. **There is no minimum window** — the spec has
/// no concept of one and `CMTA/IncomeVault` leaves the length to its operator
/// (D-60).
#[test]
fn s4_a_new_deadline_must_still_be_in_the_future() {
    let w = deploy(false);
    let (_settlement, id) = open_distribution_without_deadline(&w);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);

    assert_eq!(
        client.try_set_claim_deadline(&w.owner, &id, &101),
        Err(Ok(Error::ClaimDeadlineInPast)),
        "the current ledger time is not a future deadline"
    );
    // One second is a legal window: how long it runs is the issuer's choice.
    client.set_claim_deadline(&w.owner, &id, &102);
    assert_eq!(client.distribution(&id).claim_deadline, Some(102));
}

/// **S-3.** `checked_sub` guards overflow, not sign. `paid > amount` produces
/// an ordinary negative `i128`; handed to `settlement.transfer`, the Stellar
/// Asset Contract refuses it — no value moves, but the distribution becomes
/// unresolvable and the refusal surfaces as an undiagnosable trap from a
/// contract the operator never called.
///
/// ⚠ **No public path reaches this, given `add_paid`**, so the state is written
/// straight into storage. That is the point of the test rather than a
/// shortcut: the guard is defence in depth, and defence in depth that cannot
/// be exercised is indistinguishable from dead code.
#[test]
fn s3_reclaim_refuses_a_negative_remainder_with_its_own_error() {
    let w = deploy(false);
    let (_settlement, id) = open_distribution_without_deadline(&w);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);

    // Corrupt `paid` past `amount`, the state V-1 produces without `add_paid`.
    w.env.as_contract(&w.vault, || {
        let mut record = crate::storage::get_distribution(&w.env, id).unwrap();
        record.paid = record.amount + 500;
        crate::storage::set_distribution(&w.env, id, &record);
    });

    let deadline = 101 + WINDOW;
    client.set_claim_deadline(&w.owner, &id, &deadline);
    advance_to(&w, deadline + 1);

    assert_eq!(
        client.try_reclaim(&w.owner, &id, &w.owner),
        Err(Ok(Error::DistributionExhausted)),
        "a vault error naming its cause, not an opaque abort from the asset contract"
    );
}

/// The `snapshot_time` ordering guard in `set_claim_deadline` is
/// **unreachable** because the call is restricted to `Open`: opening requires
/// `snapshot_time <= now` and a deadline must be strictly after now, so the
/// deadline is always after the snapshot, on the clock check alone (D-60). The
/// guard is kept as defence in depth — this pins the reason it is
/// unreachable, which is the thing that could regress.
#[test]
fn s4_the_snapshot_ordering_guard_is_unreachable_because_open_implies_it() {
    let w = deploy(false);
    let far_snapshot = 400 * 24 * 60 * 60;
    set_snapshot(&w, far_snapshot, true);
    set_supply(&w, far_snapshot, 1_000);
    let admin = Address::generate(&w.env);
    let settlement = token::StellarAssetClient::new(
        &w.env,
        &w.env.register_stellar_asset_contract_v2(admin).address(),
    );
    settlement.mint(&w.owner, &1_000);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let id =
        client.create_distribution(&w.owner, &settlement.address, &far_snapshot, &1_000, &None);
    client.deposit(&w.owner, &id);

    // Refused — but by the state guard, which fires first. Reaching
    // `ClaimDeadlineBeforeSnapshot` would need an Open distribution whose
    // snapshot is still future, and `open_claims` makes that impossible.
    assert_eq!(
        client.try_set_claim_deadline(&w.owner, &id, &(WINDOW + 1)),
        Err(Ok(Error::ClaimsNotOpen)),
        "the state guard closes this now; the ordering guard sits behind it"
    );
}

/// A pause stops `claim`, so it must also stop the clock that runs out on
/// claiming. Without this, a `PAUSER` could freeze claims, set a deadline, let
/// it lapse while nobody could act, and reclaim — AR-1's shape, reachable
/// through `set_claim_deadline` on a distribution with no deadline to pause
/// across.
#[test]
fn s4_set_claim_deadline_is_refused_while_paused() {
    // Owner-only: with no role provider every role check falls back to
    // the owner, so this exercises the pause gate rather than the grant plumbing.
    let w = deploy(false);
    let (_settlement, id) = open_distribution_without_deadline(&w);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);

    client.pause(&w.owner);
    assert_eq!(
        client.try_set_claim_deadline(&w.owner, &id, &(101 + WINDOW)),
        Err(Ok(Error::Paused)),
        "no starting the claim countdown while claims are frozen"
    );

    client.unpause(&w.owner);
    client.set_claim_deadline(&w.owner, &id, &(101 + WINDOW));
}

/// `deposit` is the moment funds become lockable. An orphaned engine makes
/// `open_claims` impossible, so accepting a deposit against one funds a
/// distribution that cannot pay out. `set_claim_deadline` is `Open`-only, so
/// it does not apply here; `reclaim`'s rescue is the exit. Refusing at the
/// door is better than that.
#[test]
fn deposit_is_refused_against_an_orphaned_engine() {
    let w = deploy(false);
    set_snapshot(&w, 100, true);
    set_supply(&w, 100, 1_000);
    let admin = Address::generate(&w.env);
    let settlement = token::StellarAssetClient::new(
        &w.env,
        &w.env.register_stellar_asset_contract_v2(admin).address(),
    );
    settlement.mint(&w.owner, &1_000);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let id = client.create_distribution(&w.owner, &settlement.address, &100, &1_000, &None);

    orphan_engine(&w);

    assert_eq!(
        client.try_deposit(&w.owner, &id),
        Err(Ok(Error::SnapshotEngineNotCurrent)),
        "no taking money into a vault that cannot pay it out"
    );
    assert_eq!(
        token::TokenClient::new(&w.env, &settlement.address).balance(&w.vault),
        0,
        "and nothing moved"
    );
}

/// `set_claim_deadline` must refuse a `Funded`
/// distribution. Accepting one would let `DISTRIBUTION_WITHDRAW` start a
/// countdown on a distribution nobody could ever claim from — `claim` requires
/// `Open`, and only `DISTRIBUTION_OPERATOR` opens — then sweep the deposit
/// after a window holders never had. `reclaim`'s own `Funded` arm is safe only
/// because it is paired with an objectively checkable unopenable test.
#[test]
fn s4_set_claim_deadline_refuses_a_funded_but_unopened_distribution() {
    let w = deploy(false);
    set_snapshot(&w, 100, true);
    set_supply(&w, 100, 1_000);
    let admin = Address::generate(&w.env);
    let settlement = token::StellarAssetClient::new(
        &w.env,
        &w.env.register_stellar_asset_contract_v2(admin).address(),
    );
    settlement.mint(&w.owner, &1_000);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let id = client.create_distribution(&w.owner, &settlement.address, &100, &1_000, &None);
    client.deposit(&w.owner, &id);
    advance_to(&w, 101);

    assert_eq!(
        client.try_set_claim_deadline(&w.owner, &id, &(101 + WINDOW)),
        Err(Ok(Error::ClaimsNotOpen)),
        "a window holders never had is not a window to close"
    );

    // Opening it first is the supported route, and it works.
    client.open_claims(&w.owner, &id);
    client.set_claim_deadline(&w.owner, &id, &(101 + WINDOW));
}

/// `reclaim`'s zero-supply rescue reads the snapshot supply, which for a
/// *future* snapshot time falls through to the token's live supply. Without a
/// clock bound, a forward-dated distribution funded before the token minted
/// would read `0`, satisfy "permanently unopenable", and could be swept
/// immediately — no deadline, no notice, before its record date arrived.
/// `open_claims` gates the equivalent read with `SnapshotNotYetCreated`.
#[test]
fn reclaim_rescue_does_not_fire_on_a_snapshot_that_has_not_happened_yet() {
    let w = deploy(false);
    let future = 500_000u64;
    set_snapshot(&w, future, true);
    set_supply(&w, future, 0);
    let admin = Address::generate(&w.env);
    let settlement = token::StellarAssetClient::new(
        &w.env,
        &w.env.register_stellar_asset_contract_v2(admin).address(),
    );
    settlement.mint(&w.owner, &1_000);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let id = client.create_distribution(&w.owner, &settlement.address, &future, &1_000, &None);
    client.deposit(&w.owner, &id);

    advance_to(&w, 101);
    assert_eq!(
        client.try_reclaim(&w.owner, &id, &w.owner),
        Err(Ok(Error::ClaimWindowOpen)),
        "the record date has not arrived; nothing about this distribution is settled"
    );
    assert_eq!(
        token::TokenClient::new(&w.env, &settlement.address).balance(&w.vault),
        1_000,
        "and the deposit stays put"
    );

    // Once the time has passed, a genuinely zero-supply snapshot is permanently
    // unopenable and the rescue is correct.
    advance_to(&w, future + 1);
    client.reclaim(&w.owner, &id, &w.owner);
}

/// Why `reclaim`'s rescue covers a stranded engine: without it, SN-14's guard
/// and S-4's `Open`-only rule would together strand a deposit. Fund a distribution with no deadline, then replace the engine —
/// sanctioned by D-53 — and every other exit is shut: `open_claims` refused by
/// the guard, `set_claim_deadline` refused as `ClaimsNotOpen`, and the
/// snapshot-based rescue cases not firing because an orphaned engine still
/// holds the snapshot and answers a positive live supply.
///
/// `bound_since` only moves forward, so the state is permanent — which is what
/// qualifies it for the rescue: no claim can ever be computed, so no
/// entitlement can ever exist.
#[test]
fn an_orphaned_engine_does_not_strand_a_funded_deposit() {
    let w = deploy(false);
    set_snapshot(&w, 100, true);
    set_supply(&w, 100, 1_000);
    let admin = Address::generate(&w.env);
    let settlement = token::StellarAssetClient::new(
        &w.env,
        &w.env.register_stellar_asset_contract_v2(admin).address(),
    );
    settlement.mint(&w.owner, &1_000);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let id = client.create_distribution(&w.owner, &settlement.address, &100, &1_000, &None);
    client.deposit(&w.owner, &id);
    advance_to(&w, 101);

    // The engine is replaced after the money is in — the ordinary ordering.
    orphan_engine(&w);

    assert_eq!(
        client.try_open_claims(&w.owner, &id),
        Err(Ok(Error::SnapshotEngineNotCurrent)),
        "claims can never open against a stranded engine"
    );
    assert_eq!(
        client.try_set_claim_deadline(&w.owner, &id, &(101 + WINDOW)),
        Err(Ok(Error::ClaimsNotOpen)),
        "and the S-4 exit is Open-only, deliberately"
    );

    // So `reclaim` must be the way out, with no deadline and no waiting.
    client.reclaim(&w.owner, &id, &w.owner);
    assert_eq!(
        token::TokenClient::new(&w.env, &settlement.address).balance(&w.owner),
        1_000,
        "the deposit comes back; no other on-chain exit exists"
    );
    assert_eq!(client.distribution(&id).state, DistributionState::Reclaimed);
}

/// `bound_since == snapshot_time` must be refused.
/// A balance change *at* the record date is already after it as far as the
/// engine is concerned, so an engine attached in that same ledger may have
/// missed transfers earlier in it — and those accounts then resolve to their
/// live balances, which is V-1 with this guard green.
#[test]
fn an_engine_attached_in_the_record_date_ledger_is_refused() {
    let w = deploy(false);
    set_snapshot(&w, 100, true);
    set_supply(&w, 100, 1_000);
    let holder = Address::generate(&w.env);
    set_balance(&w, 100, &holder, 500);
    let admin = Address::generate(&w.env);
    let settlement = token::StellarAssetClient::new(
        &w.env,
        &w.env.register_stellar_asset_contract_v2(admin).address(),
    );
    settlement.mint(&w.owner, &1_000);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let id = client.create_distribution(&w.owner, &settlement.address, &100, &1_000, &None);
    client.deposit(&w.owner, &id);

    // Re-stamp the binding at exactly the record date, then try to open there.
    advance_to(&w, 100);
    w.env.as_contract(&w.token, || {
        MockToken::set_snapshot_engine(w.env.clone(), Some(w.cmtat.clone()));
    });
    advance_to(&w, 101);

    assert_eq!(
        client.try_open_claims(&w.owner, &id),
        Err(Ok(Error::SnapshotEngineNotCurrent)),
        "attachment in the record-date ledger cannot vouch for that ledger's earlier transactions"
    );
}

/// `distribute` reads each holder's eligibility flag, one entry per holder.
/// At the largest batch that fits with every contract as Wasm, with
/// every other holder excluded, it stays within the mainnet instruction limit
/// (SN-17).
#[test]
fn distribute_at_its_measured_fit_with_excluded_holders() {
    extern crate std;
    use snapshot_engine::{SnapshotEngineContract, SnapshotEngineContractClient};

    let env = Env::default();
    env.mock_all_auths();
    let owner = Address::generate(&env);
    let token = env.register(MockLiveBalanceToken, ());
    let engine =
        env.register(SnapshotEngineContract, (owner.clone(), None::<Address>, token.clone()));
    env.as_contract(&token, || {
        MockLiveBalanceToken::set_snapshot_engine(env.clone(), Some(engine.clone()));
    });
    SnapshotEngineContractClient::new(&env, &engine).schedule_snapshot(&owner, &100);

    let vault = env.register(DistributionVaultContract, (owner.clone(), None::<Address>, engine));
    let client = DistributionVaultContractClient::new(&env, &vault);
    let admin = Address::generate(&env);
    let settlement = env.register_stellar_asset_contract_v2(admin).address();
    let id = client.create_distribution(&owner, &settlement, &100, &1_000_000, &None);
    token::StellarAssetClient::new(&env, &settlement).mint(&owner, &1_000_000);
    client.deposit(&owner, &id);

    let mut holders = Vec::new(&env);
    // 38: the largest that fits as Wasm on a Stellar Asset Contract, for
    // holders with no snapshot history (SN-22).
    for i in 0..38 {
        let holder = Address::generate(&env);
        if i % 2 == 1 {
            client.set_eligibility(&owner, &holder, &false);
        }
        holders.push_back(holder);
    }
    env.ledger().set_timestamp(101);
    env.cost_estimate().budget().reset_unlimited();
    client.open_claims(&owner, &id);

    env.cost_estimate().budget().reset_unlimited();
    client.distribute(&owner, &id, &holders);
    let cost = env.cost_estimate().resources().instructions;
    std::println!("distribute, 38 holders, 19 excluded = {cost} instructions");

    // Mainnet is 400,000,000; halve for a real Wasm contract's VM instantiation,
    // which a natively registered one does not pay.
    assert!(
        cost <= 200_000_000,
        "a full distribute with excluded holders must still land on mainnet — got {cost}"
    );
}

// ---------------------------------------------------------------------------
// Boundaries and payloads: the record date, the deadline second, the rescue's
// Funded-only condition, set_claim_deadline's role check, the eligibility
// event, the exclusion flag's TTL, and the push edges
// ---------------------------------------------------------------------------

#[test]
fn open_claims_is_refused_one_second_before_the_record_date() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (id, ..) = seed_funded(&w, 1_000);
    set_supply(&w, 100, 1_000);
    advance_to(&w, 99);
    assert_eq!(client.try_open_claims(&w.owner, &id), Err(Ok(Error::SnapshotNotYetCreated)));
}

#[test]
fn open_claims_is_accepted_at_exactly_the_record_date() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (id, ..) = seed_funded(&w, 1_000);
    set_supply(&w, 100, 1_000);
    advance_to(&w, 100);
    client.open_claims(&w.owner, &id);
    assert_eq!(client.distribution(&id).state, DistributionState::Open);
}

#[test]
fn the_claims_opened_event_carries_the_snapshot_supply() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (id, ..) = seed_funded(&w, 1_000);
    set_supply(&w, 100, 900);
    advance_to(&w, 101);
    client.open_claims(&w.owner, &id);
    assert!(vault_emitted(
        &w,
        &crate::eligibility::ClaimsOpened { id, caller: w.owner.clone(), snapshot_supply: 900 }
    ));
}

#[test]
fn the_eligibility_set_event_names_the_account_the_caller_and_the_flag() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    client.set_eligibility(&w.owner, &alice, &false);
    assert!(vault_emitted(
        &w,
        &crate::eligibility::EligibilitySet {
            account: alice.clone(),
            caller: w.owner.clone(),
            eligible: false
        }
    ));
    client.set_eligibility(&w.owner, &alice, &true);
    assert!(vault_emitted(
        &w,
        &crate::eligibility::EligibilitySet {
            account: alice,
            caller: w.owner.clone(),
            eligible: true
        }
    ));
}

fn ineligible_flag_ttl(w: &World, account: &Address) -> u32 {
    use soroban_sdk::testutils::storage::Persistent as _;
    w.env.as_contract(&w.vault, || {
        w.env.storage().persistent().get_ttl(&crate::storage::DataKey::Ineligible(account.clone()))
    })
}

#[test]
fn an_exclusion_is_written_with_the_distribution_ttl() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    client.set_eligibility(&w.owner, &alice, &false);
    assert_eq!(ineligible_flag_ttl(&w, &alice), 120 * 17_280);
}

#[test]
fn reading_an_exclusion_extends_it() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    client.set_eligibility(&w.owner, &alice, &false);
    w.env.ledger().with_mut(|l| l.sequence_number += 31 * 17_280);
    assert!(!client.is_eligible(&alice));
    assert_eq!(ineligible_flag_ttl(&w, &alice), 120 * 17_280);
}

#[test]
fn claimable_is_zero_once_claimed() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let (id, ..) = seed_opened(&w, 1_000, 1_000, &[(&alice, 1_000)]);
    client.claim(&alice, &id);
    assert_eq!(client.claimable(&id, &alice), 0);
}

#[test]
fn both_pushes_pay_at_exactly_the_deadline() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let (id, ..) = seed_opened_with_deadline(&w, 1_000, 1_000, &[(&alice, 500), (&bob, 500)], 150);
    advance_to(&w, 150);
    client.distribute(&w.owner, &id, &soroban_sdk::vec![&w.env, alice.clone()]);
    client.distribute_best_effort(&w.owner, &id, &soroban_sdk::vec![&w.env, bob.clone()]);
    assert_eq!(client.distribution(&id).paid, 1_000);
}

#[test]
fn a_push_does_not_touch_a_zero_balance_address() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let nobody = Address::generate(&w.env);
    let (id, ..) = seed_opened(&w, 1_000, 1_000, &[(&alice, 1_000), (&nobody, 0)]);
    client.distribute(&w.owner, &id, &soroban_sdk::vec![&w.env, nobody.clone()]);
    assert!(!client.has_claimed(&id, &nobody));
}

#[test]
fn reclaim_is_refused_at_exactly_the_deadline_while_claim_still_pays() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let (id, ..) = seed_opened_with_deadline(&w, 1_000, 1_000, &[(&alice, 1_000)], 200);
    advance_to(&w, 200);
    let dest = Address::generate(&w.env);
    assert_eq!(client.try_reclaim(&w.owner, &id, &dest), Err(Ok(Error::ClaimWindowOpen)));
    assert_eq!(client.claim(&alice, &id), 1_000);
}

#[test]
fn reclaiming_a_fully_paid_distribution_returns_zero_and_closes_it() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let (id, ..) = seed_opened_with_deadline(&w, 1_000, 1_000, &[(&alice, 1_000)], 200);
    client.claim(&alice, &id);
    advance_to(&w, 201);
    assert_eq!(client.reclaim(&w.owner, &id, &Address::generate(&w.env)), 0);
    assert_eq!(client.distribution(&id).state, DistributionState::Reclaimed);
}

#[test]
fn the_rescue_fires_at_exactly_the_record_date_when_there_is_no_supply() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let (id, ..) = seed_funded(&w, 1_000);
    set_supply(&w, 100, 0);
    advance_to(&w, 100);
    assert_eq!(client.reclaim(&w.owner, &id, &Address::generate(&w.env)), 1_000);
}

#[test]
fn an_open_distribution_on_a_replaced_engine_is_not_swept_before_its_deadline() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let (id, ..) = seed_opened_with_deadline(&w, 1_000, 1_000, &[(&alice, 1_000)], 200);
    orphan_engine(&w);
    assert_eq!(
        client.try_reclaim(&w.owner, &id, &Address::generate(&w.env)),
        Err(Ok(Error::ClaimWindowOpen))
    );
}

#[test]
fn set_claim_deadline_rejects_an_unauthorised_caller() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let (id, ..) = seed_opened(&w, 1_000, 1_000, &[(&alice, 1_000)]);
    let outsider = Address::generate(&w.env);
    assert_eq!(client.try_set_claim_deadline(&outsider, &id, &102), Err(Ok(Error::Unauthorised)));
}

#[test]
fn an_excluded_holder_is_refused_on_a_distribution_with_a_deadline() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let carol = Address::generate(&w.env);
    client.set_eligibility(&w.owner, &carol, &false);
    let (id, ..) = seed_opened_with_deadline(&w, 900, 900, &[(&alice, 600), (&carol, 300)], 200);
    assert_eq!(client.try_claim(&carol, &id), Err(Ok(Error::NotEligible)));
}

// Exclusion rests on trusting the operator: an exclusion set before the deadline and
// lifted after it leaves the share to `reclaim`. The EligibilitySet events make
// both changes public; nothing on-chain prevents them (security-notes AR-2).
#[test]
fn accepted_risk_an_exclusion_spanning_the_deadline_leaves_the_share_to_reclaim() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let carol = Address::generate(&w.env);
    let (id, ..) = seed_opened_with_deadline(&w, 900, 900, &[(&alice, 600), (&carol, 300)], 200);
    assert_eq!(client.claim(&alice, &id), 600);
    advance_to(&w, 199);
    client.set_eligibility(&w.owner, &carol, &false);
    advance_to(&w, 201);
    client.set_eligibility(&w.owner, &carol, &true);
    assert_eq!(client.claimable(&id, &carol), 0);
    assert_eq!(client.reclaim(&w.owner, &id, &Address::generate(&w.env)), 300);
}

// The flag is per address, so it cannot withhold one distribution and release
// another: re-admission pays every open distribution the holder was excluded
// from.
#[test]
fn re_admission_releases_every_open_distribution_at_once() {
    let w = deploy(false);
    let client = DistributionVaultContractClient::new(&w.env, &w.vault);
    let alice = Address::generate(&w.env);
    let carol = Address::generate(&w.env);
    let (first, settlement, admin) = seed_opened(&w, 900, 900, &[(&alice, 600), (&carol, 300)]);
    set_snapshot(&w, 150, true);
    let second = client.create_distribution(&w.owner, &settlement, &150, &90, &None);
    mint(&w.env, &settlement, &admin, &w.owner, 90);
    client.deposit(&w.owner, &second);
    set_supply(&w, 150, 900);
    set_balance(&w, 150, &alice, 600);
    set_balance(&w, 150, &carol, 300);
    advance_to(&w, 151);
    client.open_claims(&w.owner, &second);
    client.set_eligibility(&w.owner, &carol, &false);
    assert_eq!(client.try_claim(&carol, &first), Err(Ok(Error::NotEligible)));
    assert_eq!(client.try_claim(&carol, &second), Err(Ok(Error::NotEligible)));
    client.set_eligibility(&w.owner, &carol, &true);
    assert_eq!(client.claim(&carol, &first), 300);
    assert_eq!(client.claim(&carol, &second), 30);
}
