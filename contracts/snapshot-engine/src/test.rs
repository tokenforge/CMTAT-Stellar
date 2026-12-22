//! Unit tests for items 15-20.
//!
//! The registry's ordering invariants, the resolution corners, the role gate,
//! the pending cap. The snapshot calls go to this engine and the balance calls
//! go to the token, because a snapshot only means anything relative to
//! balances that moved.

#![cfg(test)]

use soroban_sdk::{
    testutils::{Address as _, Events as _, Ledger as _},
    Address, Env, Event, MuxedAddress, String, Val,
};

extern crate std;
use cmtat_types::roles;

use cmtat_token::{CmtatToken, CmtatTokenClient, TokenAttributes, TokenConfig};

use crate::Error;
use crate::{SnapshotEngineContract, SnapshotEngineContractClient};

/// A stand-in for `p55-adapter`, local to this module: unit tests in a library
/// crate cannot reach an integration-test harness such as `cmtat-token`'s
/// `tests/common/mod.rs`.
#[soroban_sdk::contract]
struct MockRoleProvider;

#[soroban_sdk::contractimpl]
impl MockRoleProvider {
    pub fn set_role(e: Env, account: Address, role_id: u64, granted: bool) {
        e.storage().persistent().set(&(account, role_id), &granted);
    }

    pub fn has_role(e: Env, account: Address, role_id: u64) -> bool {
        e.storage().persistent().get(&(account, role_id)).unwrap_or(false)
    }
}

struct World {
    env: Env,
    token: Address,
    engine: Address,
    owner: Address,
    provider: Option<Address>,
}

fn deploy(with_provider: bool, config: TokenConfig) -> World {
    let env = Env::default();
    env.mock_all_auths();
    // A fixed, non-zero starting timestamp: `time <= 0` would make every
    // "must be in the future" check trivially true and hide an inverted
    // comparison.
    env.ledger().set_timestamp(1_000_000);
    let owner = Address::generate(&env);
    let provider = if with_provider { Some(env.register(MockRoleProvider, ())) } else { None };
    let attributes = TokenAttributes {
        name: String::from_str(&env, "Test"),
        symbol: String::from_str(&env, "TST"),
        decimals: 0,
        token_id: String::from_str(&env, ""),
    };
    let token = env.register(CmtatToken, (owner.clone(), provider.clone(), attributes, config));

    // Bound to the token at construction and irrevocable, as CMTA's
    // `SnapshotEngineBase` binds its ERC-20.
    let engine =
        env.register(SnapshotEngineContract, (owner.clone(), provider.clone(), token.clone()));

    // `set_snapshot_engine` is `SNAPSHOOTER`; with a provider configured
    // the owner holds nothing by default, so the grant is borrowed
    // for the wiring and withdrawn — several tests below assert what the
    // owner does *not* hold.
    if let Some(p) = &provider {
        env.as_contract(p, || {
            MockRoleProvider::set_role(env.clone(), owner.clone(), roles::SNAPSHOOTER, true);
        });
    }
    CmtatTokenClient::new(&env, &token).set_snapshot_engine(&owner, &Some(engine.clone()));
    if let Some(p) = &provider {
        env.as_contract(p, || {
            MockRoleProvider::set_role(env.clone(), owner.clone(), roles::SNAPSHOOTER, false);
        });
    }

    World { env, token, engine, owner, provider }
}

fn grant(w: &World, account: &Address, role_id: u64) {
    let provider = w.provider.as_ref().expect("built without a role provider");
    w.env.as_contract(provider, || {
        MockRoleProvider::set_role(w.env.clone(), account.clone(), role_id, true);
    });
}

fn assert_only_event<E: Event>(w: &World, expected: &E) {
    let want: soroban_sdk::Vec<(Address, soroban_sdk::Vec<Val>, Val)> = soroban_sdk::vec![
        &w.env,
        (w.engine.clone(), expected.topics(&w.env), expected.data(&w.env))
    ];
    assert_eq!(w.env.events().all(), want);
}

fn now(w: &World) -> u64 {
    w.env.ledger().timestamp()
}

// -----------------------------------------------------------------------
// schedule_snapshot — role gate
// -----------------------------------------------------------------------

#[test]
fn schedule_snapshot_succeeds_with_no_role_provider_configured() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let t = now(&w) + 100;

    engine.schedule_snapshot(&w.owner, &t);

    assert!(engine.snapshot_exists(&t));
}

#[test]
fn schedule_snapshot_succeeds_with_the_snapshooter_role() {
    let w = deploy(true, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let snapshooter = Address::generate(&w.env);
    grant(&w, &snapshooter, roles::SNAPSHOOTER);
    let t = now(&w) + 100;

    engine.schedule_snapshot(&snapshooter, &t);

    assert!(engine.snapshot_exists(&t));
}

#[test]
fn schedule_snapshot_by_an_outsider_is_rejected() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let outsider = Address::generate(&w.env);
    let t = now(&w) + 100;

    assert_eq!(engine.try_schedule_snapshot(&outsider, &t), Err(Ok(Error::Unauthorised)));
}

/// A holder of some **other** role cannot schedule. Pairs with the
/// outsider test above — `deactivate.rs`'s doc comment explains why the
/// pairing matters: an address holding nothing is denied under every
/// possible gate, so only a *different-role* holder can prove the gate is
/// wired to `SNAPSHOOTER` and not something else.
#[test]
fn schedule_snapshot_by_a_holder_of_a_different_role_is_rejected() {
    let w = deploy(true, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let pauser = Address::generate(&w.env);
    grant(&w, &pauser, roles::PAUSER);
    let t = now(&w) + 100;

    assert_eq!(engine.try_schedule_snapshot(&pauser, &t), Err(Ok(Error::Unauthorised)));
}

#[test]
fn schedule_snapshot_emits_its_event() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let t = now(&w) + 100;

    engine.schedule_snapshot(&w.owner, &t);

    assert_only_event(
        &w,
        &crate::SnapshotScheduled { caller: w.owner.clone(), old_time: None, new_time: t },
    );
}

// -----------------------------------------------------------------------
// schedule_snapshot_not_optimized — role gate
// -----------------------------------------------------------------------

#[test]
fn schedule_snapshot_not_optimized_succeeds_with_the_snapshooter_role() {
    let w = deploy(true, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let snapshooter = Address::generate(&w.env);
    grant(&w, &snapshooter, roles::SNAPSHOOTER);
    let t = now(&w) + 100;

    engine.schedule_snapshot_not_optimized(&snapshooter, &t);

    assert!(engine.snapshot_exists(&t));
}

#[test]
fn schedule_snapshot_not_optimized_by_a_holder_of_a_different_role_is_rejected() {
    let w = deploy(true, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let pauser = Address::generate(&w.env);
    grant(&w, &pauser, roles::PAUSER);
    let t = now(&w) + 100;

    assert_eq!(
        engine.try_schedule_snapshot_not_optimized(&pauser, &t),
        Err(Ok(Error::Unauthorised))
    );
}

/// The load-bearing property from the module doc comment: the generic
/// scheduler can never insert **before** a slot whose time has already
/// passed, because every entry point rejects `time <= now` before it ever
/// reads the registry — so an attempt to plant a snapshot inside history
/// fails the same way a plain past-time schedule does, not by silently
/// landing before the already-created slots.
#[test]
fn schedule_snapshot_not_optimized_cannot_insert_before_an_already_created_snapshot() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let created = now(&w) + 10;
    engine.schedule_snapshot(&w.owner, &created);
    w.env.ledger().set_timestamp(created + 1); // `created` is now in the past

    let past_insert = created - 5;
    assert_eq!(
        engine.try_schedule_snapshot_not_optimized(&w.owner, &past_insert),
        Err(Ok(Error::SnapshotTimeInPast))
    );
}

// -----------------------------------------------------------------------
// reschedule_snapshot — role gate
// -----------------------------------------------------------------------

#[test]
fn reschedule_snapshot_succeeds_with_the_snapshooter_role() {
    let w = deploy(true, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let snapshooter = Address::generate(&w.env);
    grant(&w, &snapshooter, roles::SNAPSHOOTER);
    let t = now(&w) + 100;
    engine.schedule_snapshot(&snapshooter, &t);
    let new_t = t + 10;

    engine.reschedule_snapshot(&snapshooter, &t, &new_t);

    assert!(engine.snapshot_exists(&new_t));
    assert!(!engine.snapshot_exists(&t));
}

#[test]
fn reschedule_snapshot_by_a_holder_of_a_different_role_is_rejected() {
    let w = deploy(true, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let admin = Address::generate(&w.env);
    grant(&w, &admin, roles::ADMIN);
    let t = now(&w) + 100;
    engine.schedule_snapshot(&admin, &t);
    let debt_role_holder = Address::generate(&w.env);
    grant(&w, &debt_role_holder, roles::DEBT);

    assert_eq!(
        engine.try_reschedule_snapshot(&debt_role_holder, &t, &(t + 10)),
        Err(Ok(Error::Unauthorised))
    );
}

// -----------------------------------------------------------------------
// reschedule_snapshot — pinning both ordering bounds
// -----------------------------------------------------------------------
//
// `SnapshotEngine_SnapshotTimestampAfterNextSnapshot` and
// `SnapshotEngine_SnapshotTimestampBeforePreviousSnapshot` both collapse
// to `Error::SnapshotTimeNotOrdered` (`errors.rs`'s 16xxx range), so the
// ported reference tests for each bound cannot tell "swapped the
// two bounds" from "correctly rejected" by error code alone — see
// `tests/reference/snapshot_rescheduling.rs`'s module doc comment. This
// triple pins both bounds directly against the middle slot's own
// neighbours, with a passing case showing where the boundary actually is.

#[test]
fn reschedule_snapshot_rejects_at_or_before_the_previous_slot() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let prev = now(&w) + 100;
    let middle = now(&w) + 200;
    let next = now(&w) + 300;
    engine.schedule_snapshot(&w.owner, &prev);
    engine.schedule_snapshot(&w.owner, &middle);
    engine.schedule_snapshot(&w.owner, &next);

    assert_eq!(
        engine.try_reschedule_snapshot(&w.owner, &middle, &prev),
        Err(Ok(Error::SnapshotTimeNotOrdered))
    );
}

#[test]
fn reschedule_snapshot_rejects_at_or_after_the_next_slot() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let prev = now(&w) + 100;
    let middle = now(&w) + 200;
    let next = now(&w) + 300;
    engine.schedule_snapshot(&w.owner, &prev);
    engine.schedule_snapshot(&w.owner, &middle);
    engine.schedule_snapshot(&w.owner, &next);

    assert_eq!(
        engine.try_reschedule_snapshot(&w.owner, &middle, &(next + 10)),
        Err(Ok(Error::SnapshotTimeNotOrdered))
    );
}

#[test]
fn reschedule_snapshot_accepts_strictly_between_the_neighbours() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let prev = now(&w) + 100;
    let middle = now(&w) + 200;
    let next = now(&w) + 300;
    engine.schedule_snapshot(&w.owner, &prev);
    engine.schedule_snapshot(&w.owner, &middle);
    engine.schedule_snapshot(&w.owner, &next);

    let between = prev + 50; // strictly between prev and next
    engine.reschedule_snapshot(&w.owner, &middle, &between);

    let all = engine.get_all_snapshots();
    assert_eq!(all.len(), 3);
    assert_eq!(all.get(0).unwrap(), prev);
    assert_eq!(all.get(1).unwrap(), between);
    assert_eq!(all.get(2).unwrap(), next);
}

// -----------------------------------------------------------------------
// get_snapshots — the registry, paged
// -----------------------------------------------------------------------

#[test]
fn get_snapshots_pages_the_registry_and_never_fails_out_of_range() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let none: soroban_sdk::Vec<u64> = soroban_sdk::vec![&w.env];
    // An empty registry: every range is empty.
    assert_eq!(engine.get_snapshots(&0, &10), none);

    let times: [u64; 5] = core::array::from_fn(|i| now(&w) + 100 * (i as u64 + 1));
    for t in times {
        engine.schedule_snapshot(&w.owner, &t);
    }
    let all = engine.get_all_snapshots();
    let page = |start: u32, len: u32| engine.get_snapshots(&start, &len);

    assert_eq!(page(0, 5), all, "the full range");
    assert_eq!(page(0, 2), soroban_sdk::vec![&w.env, times[0], times[1]]);
    assert_eq!(page(2, 2), soroban_sdk::vec![&w.env, times[2], times[3]]);
    assert_eq!(page(4, 2), soroban_sdk::vec![&w.env, times[4]], "a range past the end is cut");
    assert_eq!(page(1, 0), none, "an empty range");
    assert_eq!(page(5, 1), none, "a start at the end");
    assert_eq!(page(9, 3), none, "a start past the end");
    assert_eq!(page(3, u32::MAX), soroban_sdk::vec![&w.env, times[3], times[4]], "len u32::MAX");
    assert_eq!(page(u32::MAX, u32::MAX), none, "start u32::MAX");
}

// -----------------------------------------------------------------------
// unschedule_last_snapshot — role gate
// -----------------------------------------------------------------------

#[test]
fn unschedule_last_snapshot_succeeds_with_the_snapshooter_role() {
    let w = deploy(true, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let snapshooter = Address::generate(&w.env);
    grant(&w, &snapshooter, roles::SNAPSHOOTER);
    let t = now(&w) + 100;
    engine.schedule_snapshot(&snapshooter, &t);

    engine.unschedule_last_snapshot(&snapshooter, &t);

    assert!(!engine.snapshot_exists(&t));
}

#[test]
fn unschedule_last_snapshot_by_a_holder_of_a_different_role_is_rejected() {
    let w = deploy(true, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let admin = Address::generate(&w.env);
    grant(&w, &admin, roles::ADMIN);
    let t = now(&w) + 100;
    engine.schedule_snapshot(&admin, &t);
    let enforcer = Address::generate(&w.env);
    grant(&w, &enforcer, roles::ENFORCER);

    assert_eq!(engine.try_unschedule_last_snapshot(&enforcer, &t), Err(Ok(Error::Unauthorised)));
}

// -----------------------------------------------------------------------
// `set_max_pending_snapshots` — the guards that make a mis-set cap
// recoverable rather than permanent. Without a setter,
// `max_pending_snapshots: 0` would disable items 15-17 for the life of the
// contract. Assertions are behavioural — what the cap permits — rather than
// reads of stored config, since the effect is the thing that matters.

#[test]
fn set_max_pending_snapshots_requires_admin() {
    let w = deploy(true, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let admin = Address::generate(&w.env);
    let snapshooter = Address::generate(&w.env);
    grant(&w, &admin, roles::ADMIN);
    grant(&w, &snapshooter, roles::SNAPSHOOTER);
    let now = now(&w);

    // A snapshooter may schedule, but may not raise their own ceiling:
    // ADMIN holds every role, and not the reverse.
    engine.schedule_snapshot(&snapshooter, &(now + 100));
    assert_eq!(
        engine.try_set_max_pending_snapshots(&snapshooter, &50),
        Err(Ok(Error::Unauthorised))
    );
    assert_ne!(roles::SNAPSHOOTER, roles::ADMIN);

    engine.set_max_pending_snapshots(&admin, &1);
    assert_eq!(
        engine.try_schedule_snapshot(&snapshooter, &(now + 200)),
        Err(Ok(Error::TooManyPendingSnapshots))
    );
}

// -----------------------------------------------------------------------
// token_config — the token's configuration reader
// -----------------------------------------------------------------------

#[test]
fn token_config_returns_every_field_as_constructed() {
    // Deliberately none of them at their default, so a getter that returned
    // `TokenConfig::reference_default()` instead of stored state would fail
    // rather than coincide.
    let config =
        TokenConfig { allow_self_burn: true, pause_affects_burn: false, pause_affects_mint: false };
    let w = deploy(false, config.clone());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let token = CmtatTokenClient::new(&w.env, &w.token);

    assert_eq!(token.token_config(), config);
    // the cap is the engine's, and carries its own default
    assert_eq!(engine.max_pending_snapshots(), crate::DEFAULT_MAX_PENDING_SNAPSHOTS);
}

/// The cap is a standalone instance key in a *different contract* from
/// `TokenConfig`, so a read-modify-write of `TokenConfig` cannot be at stake.
/// What is worth asserting is the property that separation creates: changing
/// the cap on the engine leaves the token's own configuration alone, across
/// the contract boundary.
#[test]
fn changing_the_engines_cap_does_not_touch_the_tokens_config() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let token = CmtatTokenClient::new(&w.env, &w.token);
    let before = token.token_config();
    assert_eq!(engine.max_pending_snapshots(), 100);

    engine.set_max_pending_snapshots(&w.owner, &7);

    assert_eq!(engine.max_pending_snapshots(), 7);
    assert_eq!(token.token_config(), before);
}

/// Deployed with **no** mocked auths, which is the whole point. Under
/// `mock_all_auths` a `require_auth` succeeds whichever address it names,
/// so a test asserting the value round-trips would pass even if the read
/// demanded authorisation — proving nothing about *who may call it*. The
/// same applies to items 11 and 14 (`conformance.md`).
///
/// Here a missing-auth panic is the failure mode, so the test passing *is*
/// the evidence that the read is permissionless.
#[test]
fn token_config_is_readable_by_anyone() {
    let env = Env::default();
    env.ledger().set_timestamp(1_000_000);
    let owner = Address::generate(&env);
    let attributes = TokenAttributes {
        name: String::from_str(&env, "Test"),
        symbol: String::from_str(&env, "TST"),
        decimals: 0,
        token_id: String::from_str(&env, ""),
    };
    let token = env.register(
        CmtatToken,
        (owner, None::<Address>, attributes, TokenConfig::reference_default()),
    );

    let cfg = CmtatTokenClient::new(&env, &token).token_config();

    assert!(!cfg.allow_self_burn);
}

/// `set_max_pending_snapshots` emits `MaxPendingSnapshotsSet`.
#[test]
fn set_max_pending_snapshots_emits_its_event() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);

    engine.set_max_pending_snapshots(&w.owner, &7);

    assert_only_event(&w, &crate::MaxPendingSnapshotsSet { caller: w.owner.clone(), max: 7 });
}

#[test]
fn set_max_pending_snapshots_rejects_zero() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    assert_eq!(
        engine.try_set_max_pending_snapshots(&w.owner, &0),
        Err(Ok(Error::MaxPendingSnapshotsZeroNotAllowed))
    );
}

/// The ceiling exists because a cap above it makes the generic mutators
/// unexecutable: they rewrite one ledger entry per pending slot, against a
/// network limit of 200 writes per transaction.
#[test]
fn set_max_pending_snapshots_rejects_a_cap_above_the_ceiling() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    assert_eq!(
        engine.try_set_max_pending_snapshots(&w.owner, &(crate::MAX_PENDING_SNAPSHOTS_CEILING + 1)),
        Err(Ok(Error::MaxPendingSnapshotsAboveCeiling))
    );
    // The ceiling itself is accepted.
    engine.set_max_pending_snapshots(&w.owner, &crate::MAX_PENDING_SNAPSHOTS_CEILING);
}

/// The engine takes no cap at construction, so the setter is the
/// only route and carries the only guard. The property: a cap above
/// `MAX_PENDING_SNAPSHOTS_CEILING` cannot be reached.
#[test]
fn the_cap_can_never_exceed_the_ceiling() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);

    assert_eq!(
        engine.try_set_max_pending_snapshots(&w.owner, &(crate::MAX_PENDING_SNAPSHOTS_CEILING + 1)),
        Err(Ok(Error::MaxPendingSnapshotsAboveCeiling))
    );
    assert_eq!(engine.max_pending_snapshots(), crate::DEFAULT_MAX_PENDING_SNAPSHOTS);
}

#[test]
fn set_max_pending_snapshots_rejects_a_cap_below_the_pending_count() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let now = now(&w);
    engine.schedule_snapshot(&w.owner, &(now + 100));
    engine.schedule_snapshot(&w.owner, &(now + 200));
    engine.schedule_snapshot(&w.owner, &(now + 300));

    assert_eq!(
        engine.try_set_max_pending_snapshots(&w.owner, &2),
        Err(Ok(Error::MaxPendingSnapshotsBelowCurrentCount))
    );
    // Equal to the current count is allowed; it forbids growth, not the
    // status quo.
    engine.set_max_pending_snapshots(&w.owner, &3);
    assert_eq!(
        engine.try_schedule_snapshot(&w.owner, &(now + 400)),
        Err(Ok(Error::TooManyPendingSnapshots))
    );
}

/// Only *pending* snapshots count against the cap, so crossing one frees a
/// slot and lowering the cap afterwards is legitimate.
#[test]
fn a_created_snapshot_no_longer_counts_against_the_cap() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let now = now(&w);
    engine.schedule_snapshot(&w.owner, &(now + 100));
    engine.schedule_snapshot(&w.owner, &(now + 200));
    w.env.ledger().set_timestamp(now + 150); // the first is now created

    engine.set_max_pending_snapshots(&w.owner, &1);
    assert_eq!(
        engine.try_schedule_snapshot(&w.owner, &(now + 300)),
        Err(Ok(Error::TooManyPendingSnapshots))
    );
}

/// The cap lives on the engine with the queue it bounds and the
/// engine is constructed without one, so there is exactly one way to set it
/// and one guard on it. The property this defends is that a cap of zero can
/// never be reached.
#[test]
fn the_cap_can_never_be_set_to_zero() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);

    assert_eq!(
        engine.try_set_max_pending_snapshots(&w.owner, &0),
        Err(Ok(Error::MaxPendingSnapshotsZeroNotAllowed))
    );
    assert_eq!(engine.max_pending_snapshots(), crate::DEFAULT_MAX_PENDING_SNAPSHOTS);
}

// Two asymmetries inherited verbatim from `SnapshotBase.sol`. Neither is a
// bug, and without a test a future reader "tidying" either cannot tell a
// correction from a regression.

/// `reschedule_snapshot` raises `SnapshotAlreadyExists` for a collision
/// with the **next** slot but `SnapshotTimeNotOrdered` for one with the
/// **previous** slot, because the previous-side guard is `new_time <= prev`
/// and swallows equality. `SnapshotBase.sol` splits them the same way
/// (`newTime == nextSnapshotTime` -> `SnapshotAlreadyExists`;
/// `newTime <= prev` -> `SnapshotTimestampBeforePreviousSnapshot`).
#[test]
fn reschedule_snapshot_rejects_a_collision_with_the_previous_slot() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let now = now(&w);
    let prev = now + 100;
    let target = now + 200;
    engine.schedule_snapshot(&w.owner, &prev);
    engine.schedule_snapshot(&w.owner, &target);

    assert_eq!(
        engine.try_reschedule_snapshot(&w.owner, &target, &prev),
        Err(Ok(Error::SnapshotTimeNotOrdered))
    );
    let next = now + 300;
    engine.schedule_snapshot(&w.owner, &next);
    assert_eq!(
        engine.try_reschedule_snapshot(&w.owner, &target, &next),
        Err(Ok(Error::SnapshotAlreadyExists))
    );
}

/// The `_exact` reads require the time to be **scheduled**, not *created*:
/// a still-pending snapshot passes the guard and resolves to the current
/// value. That is the reference's behaviour — `_snapshotExists` searches
/// `_scheduledSnapshots` entire, with no comparison against `now` — and
/// `ERC20SnapshotModuleCommonExact.js` pins it deliberately, scheduling at
/// `+30`, advancing `10`, and expecting the call to succeed.
///
/// Recorded because it is a live hazard for the distribution vault, which may
/// name a still-scheduled snapshot (item 27 identifies a distribution by
/// time): reading
/// before the record date arrives yields the holder's *current* balance
/// dressed as an exact answer. The vault must check the snapshot is
/// created; this contract deliberately does not.
#[test]
fn exact_reads_accept_a_scheduled_but_not_yet_created_time() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let t = now(&w) + 100;
    engine.schedule_snapshot(&w.owner, &t);

    assert_eq!(engine.snapshot_total_supply_exact(&t), 0);
    assert_eq!(engine.snapshot_balance_of_exact(&t, &w.owner), 0);
}

// unschedule_snapshot_unoptimized — role gate, and the forward-only
// property in the other direction
// -----------------------------------------------------------------------

#[test]
fn unschedule_snapshot_unoptimized_succeeds_with_the_snapshooter_role() {
    let w = deploy(true, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let snapshooter = Address::generate(&w.env);
    grant(&w, &snapshooter, roles::SNAPSHOOTER);
    let t1 = now(&w) + 10;
    let t2 = now(&w) + 20;
    engine.schedule_snapshot(&snapshooter, &t1);
    engine.schedule_snapshot(&snapshooter, &t2);

    engine.unschedule_snapshot_unoptimized(&snapshooter, &t1);

    assert!(!engine.snapshot_exists(&t1));
    assert!(engine.snapshot_exists(&t2));
}

#[test]
fn unschedule_snapshot_unoptimized_by_a_holder_of_a_different_role_is_rejected() {
    let w = deploy(true, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let admin = Address::generate(&w.env);
    grant(&w, &admin, roles::ADMIN);
    let t = now(&w) + 100;
    engine.schedule_snapshot(&admin, &t);
    let burner = Address::generate(&w.env);
    grant(&w, &burner, roles::BURNER);

    assert_eq!(
        engine.try_unschedule_snapshot_unoptimized(&burner, &t),
        Err(Ok(Error::Unauthorised))
    );
}

/// The load-bearing property, mirrored: the generic unscheduler can never
/// remove a slot whose time has already passed — every entry point
/// rejects `time <= now` before it ever searches the registry, so an
/// already-created snapshot cannot be erased by this path either.
#[test]
fn unschedule_snapshot_unoptimized_cannot_remove_an_already_created_snapshot() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let created = now(&w) + 10;
    engine.schedule_snapshot(&w.owner, &created);
    w.env.ledger().set_timestamp(created + 1); // `created` is now in the past

    assert_eq!(
        engine.try_unschedule_snapshot_unoptimized(&w.owner, &created),
        Err(Ok(Error::SnapshotNotUnschedulable))
    );
    assert!(engine.snapshot_exists(&created));
}

// -----------------------------------------------------------------------
// max_pending_snapshots
// -----------------------------------------------------------------------

#[test]
fn schedule_snapshot_rejects_past_the_configured_cap() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    // The cap lives with the queue it bounds, so it is set on the
    // engine rather than chosen at the token's construction.
    engine.set_max_pending_snapshots(&w.owner, &2);
    engine.schedule_snapshot(&w.owner, &(now(&w) + 10));
    engine.schedule_snapshot(&w.owner, &(now(&w) + 20));

    assert_eq!(
        engine.try_schedule_snapshot(&w.owner, &(now(&w) + 30)),
        Err(Ok(Error::TooManyPendingSnapshots))
    );
}

#[test]
fn schedule_snapshot_not_optimized_rejects_past_the_configured_cap() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    // The cap lives with the queue it bounds, so it is set on the
    // engine rather than chosen at the token's construction.
    engine.set_max_pending_snapshots(&w.owner, &2);
    engine.schedule_snapshot(&w.owner, &(now(&w) + 10));
    engine.schedule_snapshot(&w.owner, &(now(&w) + 30));

    assert_eq!(
        engine.try_schedule_snapshot_not_optimized(&w.owner, &(now(&w) + 20)),
        Err(Ok(Error::TooManyPendingSnapshots))
    );
}

/// A created (past) snapshot never counts against the cap — only the
/// *pending* suffix does, matching `max_pending_snapshots`'s own name.
#[test]
fn schedule_snapshot_cap_does_not_count_already_created_snapshots() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    // The cap lives with the queue it bounds, so it is set on the
    // engine rather than chosen at the token's construction.
    engine.set_max_pending_snapshots(&w.owner, &1);
    let created = now(&w) + 10;
    engine.schedule_snapshot(&w.owner, &created);
    w.env.ledger().set_timestamp(created + 1);

    // The cap is 1, and one snapshot already exists — but it is now in
    // the past, so scheduling a fresh pending one must still succeed.
    engine.schedule_snapshot(&w.owner, &(now(&w) + 10));

    assert!(engine.snapshot_exists(&(w.env.ledger().timestamp() + 10)));
}

// -----------------------------------------------------------------------
// Write path — items 19-20
// -----------------------------------------------------------------------

/// The line a later optimisation deletes: a first-time recipient's
/// pre-change balance is zero, and that entry must still be written, or
/// their historical balance resolves forward to their current one.
#[test]
fn record_account_pre_state_writes_a_zero_pre_balance_for_a_first_time_recipient() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let token = CmtatTokenClient::new(&w.env, &w.token);
    let t = now(&w) + 10;
    engine.schedule_snapshot(&w.owner, &t);
    w.env.ledger().set_timestamp(t + 1);

    let recipient = Address::generate(&w.env);
    let to: MuxedAddress = recipient.clone().into();
    token.mint(&to, &100, &w.owner); // recipient's first-ever balance change

    assert_eq!(engine.snapshot_balance_of(&t, &recipient), 0);
}

/// An account that moves once and then sits idle through several later
/// snapshot boundaries must still resolve correctly at each — no entry is
/// ever written for those later boundaries (nothing changed to trigger
/// one), so the read path has to fall through to the current value, and
/// that value has to still be right.
#[test]
fn a_dormant_account_resolves_forward_across_several_snapshots() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let token = CmtatTokenClient::new(&w.env, &w.token);
    let alice = Address::generate(&w.env);
    let to: MuxedAddress = alice.clone().into();
    token.mint(&to, &100, &w.owner);

    let t1 = now(&w) + 10;
    engine.schedule_snapshot(&w.owner, &t1);
    w.env.ledger().set_timestamp(t1 + 1);

    let bob = Address::generate(&w.env);
    let to_bob: MuxedAddress = bob.clone().into();
    token.transfer(&alice, &to_bob, &20); // alice's only move: 100 -> 80

    let t2 = w.env.ledger().timestamp() + 10;
    let t3 = t2 + 10;
    engine.schedule_snapshot(&w.owner, &t2);
    engine.schedule_snapshot(&w.owner, &t3);
    w.env.ledger().set_timestamp(t3 + 1); // both now passed; alice never touched again

    assert_eq!(engine.snapshot_balance_of(&t1, &alice), 100); // the recorded entry
    assert_eq!(engine.snapshot_balance_of(&t2, &alice), 80); // falls through to current
    assert_eq!(engine.snapshot_balance_of(&t3, &alice), 80); // falls through to current
    assert_eq!(token.balance(&alice), 80);
}

/// The case not even the reference suite covers: a **second snapshot is
/// already pending** — not scheduled after the fact, as in the test
/// above, but scheduled *before* the move and still pending at the
/// moment it happens. The move must be stamped with `t1` (the one
/// already passed), not `t2` (the one still pending) — a write that got
/// this backwards would still pass every test that only ever queries at
/// or before `t1`; only a query at `t2`, after the account has gone
/// dormant, tells the two apart.
#[test]
fn reading_at_a_pending_snapshot_with_no_activity_since_falls_through_to_current() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let token = CmtatTokenClient::new(&w.env, &w.token);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let to: MuxedAddress = alice.clone().into();
    token.mint(&to, &100, &w.owner);

    let t1 = now(&w) + 10;
    let t2 = now(&w) + 20;
    engine.schedule_snapshot(&w.owner, &t1);
    engine.schedule_snapshot(&w.owner, &t2); // still pending when the transfer below happens
    w.env.ledger().set_timestamp(t1 + 1); // only t1 has passed

    let to_bob: MuxedAddress = bob.clone().into();
    token.transfer(&alice, &to_bob, &30); // alice's only move: 100 -> 70, stamped with t1

    w.env.ledger().set_timestamp(t2 + 1); // t2 has now passed too; alice never touched since

    // No entry covers t2 — the correct answer falls through to current.
    // A write wrongly stamped with the pending t2 would return 100 here
    // instead of 70.
    assert_eq!(engine.snapshot_balance_of(&t2, &alice), 70);
    assert_eq!(token.balance(&alice), 70);
}

/// Total supply cannot be derived from balances and is item 30's
/// denominator, so it gets the same recording as an account — on **both**
/// mint and burn, not just one.
#[test]
fn supply_is_recorded_on_both_mint_and_burn() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let token = CmtatTokenClient::new(&w.env, &w.token);
    let alice = Address::generate(&w.env);
    let to: MuxedAddress = alice.clone().into();
    token.mint(&to, &100, &w.owner);

    let t1 = now(&w) + 10;
    engine.schedule_snapshot(&w.owner, &t1);
    w.env.ledger().set_timestamp(t1 + 1);
    token.mint(&to, &50, &w.owner); // supply 100 -> 150, recording 100 at t1

    assert_eq!(engine.snapshot_total_supply(&t1), 100);

    let t2 = w.env.ledger().timestamp() + 10;
    engine.schedule_snapshot(&w.owner, &t2);
    w.env.ledger().set_timestamp(t2 + 1);
    token.issuer_burn(&w.owner, &alice, &30); // supply 150 -> 120, recording 150 at t2

    assert_eq!(engine.snapshot_total_supply(&t2), 150);
    assert_eq!(token.total_supply(), 120);
}

/// The plain reads silently fall through to the current value for any
/// `time`; the `…_exact` pair exists to reject one that was never
/// scheduled instead.
#[test]
fn exact_reads_reject_a_time_that_was_never_scheduled() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let t = now(&w) + 10;
    engine.schedule_snapshot(&w.owner, &t);

    let never_scheduled = t + 1;
    assert_eq!(
        engine.try_snapshot_balance_of_exact(&never_scheduled, &w.owner),
        Err(Ok(Error::SnapshotNotFound))
    );
    assert_eq!(
        engine.try_snapshot_total_supply_exact(&never_scheduled),
        Err(Ok(Error::SnapshotNotFound))
    );
}

/// A transfer computes `eligible_snapshot_time` once and shares it across
/// both accounts, rather than each end of the transfer computing its own —
/// checked directly against storage: both accounts' sole entry must be
/// stamped against the *later* of the two passed snapshots, matching
/// exactly, not merely agreeing by coincidence of the test data.
#[test]
fn a_transfer_shares_one_eligible_snapshot_time_between_both_accounts() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let token = CmtatTokenClient::new(&w.env, &w.token);
    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let to: MuxedAddress = alice.clone().into();
    token.mint(&to, &100, &w.owner);

    let t1 = now(&w) + 10;
    let t2 = now(&w) + 20;
    engine.schedule_snapshot(&w.owner, &t1);
    engine.schedule_snapshot(&w.owner, &t2);
    w.env.ledger().set_timestamp(t2 + 1); // both slots passed; eligible time is t2, not t1

    let to_bob: MuxedAddress = bob.clone().into();
    token.transfer(&alice, &to_bob, &30);

    w.env.as_contract(&w.engine, || {
        let alice_cursor = super::account_cursor(&w.env, &alice);
        let bob_cursor = super::account_cursor(&w.env, &bob);
        assert_eq!(alice_cursor.k_next, 1);
        assert_eq!(bob_cursor.k_next, 1);
        let alice_entry = super::account_entry(&w.env, &alice, 0);
        let bob_entry = super::account_entry(&w.env, &bob, 0);
        assert_eq!(alice_entry.covers_up_to_time, t2);
        assert_eq!(bob_entry.covers_up_to_time, t2);
        assert_eq!(alice_entry.value, 100);
        assert_eq!(bob_entry.value, 0);
    });
}

// ---------------------------------------------------------------------------
// The boundary itself — token and engine as separate contracts
// ---------------------------------------------------------------------------

/// **The fail-open hole, asserted closed.** With no engine attached the token
/// records nothing and every transfer still succeeds, so detaching a live
/// engine would destroy entitlement evidence with no visible symptom. The rule
/// engine fails *closed* in the same situation (`ExecutorNotSet`, D-29); this
/// is the guard that gives snapshot the same posture.
#[test]
fn detaching_an_engine_that_holds_snapshots_is_refused() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let token = CmtatTokenClient::new(&w.env, &w.token);
    engine.schedule_snapshot(&w.owner, &(now(&w) + 10));

    assert_eq!(
        token.try_set_snapshot_engine(&w.owner, &None),
        Err(Ok(cmtat_token::Error::SnapshotEngineCannotBeDetached))
    );
    assert_eq!(token.snapshot_engine(), Some(w.engine.clone()));
}

/// ⚠ **Even an engine with no snapshots cannot be detached.** A rule
/// permitting that, on the reasoning that there is nothing to strand, is a
/// bypass: an attacker replaces with a fresh empty engine and the condition is
/// satisfied. Attachment is one-way, so an engine that has recorded nothing is
/// refused too.
///
/// The issuer who attached one by mistake is not locked in — they replace it.
/// What they cannot do is return the token to recording nothing.
#[test]
fn detaching_an_engine_with_no_snapshots_is_also_refused() {
    let w = deploy(false, TokenConfig::reference_default());
    let token = CmtatTokenClient::new(&w.env, &w.token);

    assert_eq!(
        token.try_set_snapshot_engine(&w.owner, &None),
        Err(Ok(cmtat_token::Error::SnapshotEngineCannotBeDetached))
    );
    assert_eq!(token.snapshot_engine(), Some(w.engine.clone()));
}

/// **Replacement is deliberately not guarded**, and this pins the asymmetry so
/// that a later "consistency" fix cannot quietly close it. Replacing must not
/// call the outgoing engine, because the case an operator needs it for is an
/// outgoing engine that has become unreachable.
#[test]
fn an_engine_holding_snapshots_may_still_be_replaced() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let token = CmtatTokenClient::new(&w.env, &w.token);
    engine.schedule_snapshot(&w.owner, &(now(&w) + 10));

    let replacement =
        w.env.register(SnapshotEngineContract, (w.owner.clone(), None::<Address>, w.token.clone()));
    token.set_snapshot_engine(&w.owner, &Some(replacement.clone()));

    assert_eq!(token.snapshot_engine(), Some(replacement));
}

/// A token with no engine attached transfers normally and records nothing.
///
/// Asserted rather than assumed, because it is the behaviour the guard above
/// exists to make unreachable *by accident* — it stays reachable on purpose,
/// for a token that never declares a dividend and pays nothing for snapshots.
#[test]
fn a_token_with_no_engine_transfers_and_records_nothing() {
    let w = deploy(false, TokenConfig::reference_default());
    // A token that has **never** been attached, not one detached afterwards:
    // attachment is one-way, so the detached state is unreachable and this
    // test would otherwise be asserting something the contract forbids.
    let token_address = w.env.register(
        CmtatToken,
        (
            w.owner.clone(),
            None::<Address>,
            TokenAttributes {
                name: String::from_str(&w.env, "Unattached"),
                symbol: String::from_str(&w.env, "UNA"),
                decimals: 0,
                token_id: String::from_str(&w.env, ""),
            },
            TokenConfig::reference_default(),
        ),
    );
    let token = CmtatTokenClient::new(&w.env, &token_address);
    assert_eq!(token.snapshot_engine(), None);

    let alice = Address::generate(&w.env);
    let bob = Address::generate(&w.env);
    let to: MuxedAddress = alice.clone().into();
    token.mint(&to, &100, &w.owner);
    let to_bob: MuxedAddress = bob.clone().into();
    token.transfer(&alice, &to_bob, &30);

    assert_eq!(token.balance(&alice), 70);
    assert_eq!(token.balance(&bob), 30);
    w.env.as_contract(&w.engine, || {
        assert_eq!(super::account_cursor(&w.env, &alice).k_next, 0);
        assert_eq!(super::account_cursor(&w.env, &bob).k_next, 0);
    });
}

/// Only the bound token may report a balance change. Without this the engine's
/// entire history is writable by anyone — `operate_on_transfer` takes the
/// balances as arguments, so a forged call is a forged entitlement.
#[test]
fn operate_on_transfer_rejects_a_caller_that_is_not_the_bound_token() {
    let env = Env::default();
    env.ledger().set_timestamp(1_000_000);
    let owner = Address::generate(&env);
    let attributes = TokenAttributes {
        name: String::from_str(&env, "Test"),
        symbol: String::from_str(&env, "TST"),
        decimals: 0,
        token_id: String::from_str(&env, ""),
    };
    let token = env.register(
        CmtatToken,
        (owner.clone(), None::<Address>, attributes, TokenConfig::reference_default()),
    );
    let engine_address =
        env.register(SnapshotEngineContract, (owner.clone(), None::<Address>, token.clone()));
    let engine = SnapshotEngineContractClient::new(&env, &engine_address);

    // No `mock_all_auths`: the bound token has not authorised anything, so the
    // `require_auth` inside `operate_on_transfer` is the thing under test.
    let alice = Address::generate(&env);
    let result = engine.try_operate_on_transfer(&Some(alice), &None, &1_000, &0, &1_000);

    assert!(result.is_err(), "an unauthorised caller must not be able to write history");
}

/// **The re-entrancy direction, pinned.** `security-notes.md` lists "Soroban
/// forbids re-entrancy" as TA-1 — a trust assumption with no test, and the
/// property this engine's read path depends on. A reader entering at the
/// engine leaves the token off the stack, so the callback for the live balance
/// is legal; that is what this asserts, and it is why the token carries no
/// forwarding snapshot read.
#[test]
fn a_read_entering_at_the_engine_may_call_back_into_the_token() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let token = CmtatTokenClient::new(&w.env, &w.token);
    let alice = Address::generate(&w.env);
    let to: MuxedAddress = alice.clone().into();
    token.mint(&to, &100, &w.owner);

    let t = now(&w) + 10;
    engine.schedule_snapshot(&w.owner, &t);
    w.env.ledger().set_timestamp(t + 1);

    // Alice has not moved since the snapshot, so she has no entry and
    // resolution must fall through to her *current* balance — the one read
    // that crosses back into the token.
    assert_eq!(engine.snapshot_balance_of(&t, &alice), 100);
    assert_eq!(engine.snapshot_total_supply(&t), 100);
}

// ---------------------------------------------------------------------------
// The re-entrancy rule itself, both directions
// ---------------------------------------------------------------------------
//
// `cmtat-token`'s `snapshot_engine.rs` and `conformance.md` both assert that
// `token → engine → token` is refused with `Error(Context, InvalidAction)`.
// These tests are what verify it in the tree rather than in prose.
//
// This is the smallest pair of contracts that exercises the host rule directly,
// in both directions, without needing the token to grow a forwarding read it
// must never have.

#[soroban_sdk::contract]
struct Outer;

#[soroban_sdk::contractimpl]
impl Outer {
    /// Stands in for the token's `balance` — the thing an engine calls back for.
    pub fn value(_e: Env) -> i128 {
        42
    }

    /// Stands in for a forwarding read on the token: Outer → Inner → Outer.
    pub fn forward(e: Env, inner: Address) -> i128 {
        InnerClient::new(&e, &inner).call_back(&e.current_contract_address())
    }
}

#[soroban_sdk::contract]
struct Inner;

#[soroban_sdk::contractimpl]
impl Inner {
    /// Stands in for the engine's fall-through read.
    pub fn call_back(e: Env, outer: Address) -> i128 {
        OuterClient::new(&e, &outer).value()
    }
}

/// **The legal direction.** A reader entering at the engine leaves the token off
/// the call stack, so the callback for a live balance is permitted. This is what
/// `snapshot_balance_of`'s fall-through relies on.
#[test]
fn engine_to_token_is_permitted_when_the_token_is_not_on_the_stack() {
    let e = Env::default();
    let outer = e.register(Outer, ());
    let inner = e.register(Inner, ());

    assert_eq!(InnerClient::new(&e, &inner).call_back(&outer), 42);
}

/// **The illegal direction, and the reason the token has no forwarding read.**
/// Entered through the token, the same callback re-enters a contract already on
/// the stack and the host refuses it. A forwarding `snapshot_balance_of` on
/// `cmtat-token` would compile and would fail the first time anyone called it.
#[test]
fn token_to_engine_to_token_is_refused_as_re_entrancy() {
    let e = Env::default();
    let outer = e.register(Outer, ());
    let inner = e.register(Inner, ());

    let result = OuterClient::new(&e, &outer).try_forward(&inner);

    assert!(
        result.is_err(),
        "the host must refuse re-entry into a contract already on the call stack; \
         if this ever passes, the engine's placement and the absence of a forwarding \
         read on the token both need revisiting"
    );
}

/// **The bypass, closed.** A guard that only refuses to detach an engine
/// holding snapshots is defeated in two calls — replace with a fresh engine
/// whose count is `0`, then detach. Attachment is one-way, so both the direct
/// and the two-step route are refused.
#[test]
fn replace_then_detach_cannot_strand_history() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let token = CmtatTokenClient::new(&w.env, &w.token);
    engine.schedule_snapshot(&w.owner, &(now(&w) + 10));

    // Direct detach is refused, as advertised.
    assert!(token.try_set_snapshot_engine(&w.owner, &None).is_err());

    // Two calls, same role: replace first, then try again.
    let fresh =
        w.env.register(SnapshotEngineContract, (w.owner.clone(), None::<Address>, w.token.clone()));
    token.set_snapshot_engine(&w.owner, &Some(fresh.clone()));

    assert_eq!(
        token.try_set_snapshot_engine(&w.owner, &None),
        Err(Ok(cmtat_token::Error::SnapshotEngineCannotBeDetached)),
        "replacing first must not open a detach the direct route refuses"
    );
    assert_eq!(token.snapshot_engine(), Some(fresh));
}

/// An engine bound to a different token is refused at attach — the one moment
/// it is cheap. Attached, it would revert every balance change, and recovery
/// would be replacement-only.
#[test]
fn an_engine_bound_to_another_token_cannot_be_attached() {
    let w = deploy(false, TokenConfig::reference_default());
    let token = CmtatTokenClient::new(&w.env, &w.token);
    let other_token = w.env.register(
        CmtatToken,
        (
            w.owner.clone(),
            None::<Address>,
            TokenAttributes {
                name: String::from_str(&w.env, "Other"),
                symbol: String::from_str(&w.env, "OTH"),
                decimals: 0,
                token_id: String::from_str(&w.env, ""),
            },
            TokenConfig::reference_default(),
        ),
    );
    let foreign =
        w.env.register(SnapshotEngineContract, (w.owner.clone(), None::<Address>, other_token));

    assert_eq!(
        token.try_set_snapshot_engine(&w.owner, &Some(foreign)),
        Err(Ok(cmtat_token::Error::SnapshotEngineBoundElsewhere))
    );
}

// ---------------------------------------------------------------------------
// What the engine actually costs, measured rather than quoted
// ---------------------------------------------------------------------------

/// The engine's placement outside the token rests on a cost measurement, and
/// this is the test that produces its figures.
///
/// Three cases, because the cost is not one number and quoting one misleads:
///
/// - **no engine attached** — the token makes no call at all, which is what an
///   issuer who never declares a dividend pays;
/// - **attached, nothing to record** — one cross-contract call that finds no
///   eligible snapshot and returns;
/// - **attached, recording** — the operative case, writing pre-state for both
///   accounts. This is the expensive one and the one worth quoting.
///
/// Native test-env instructions. A deployed Wasm engine pays VM instantiation
/// on top, so treat these as a floor.
#[test]
fn engine_cost_per_transfer() {
    fn measure(attach: bool, cross_a_snapshot: bool) -> i64 {
        let w = if attach {
            deploy(false, TokenConfig::reference_default())
        } else {
            let w = deploy(false, TokenConfig::reference_default());
            // A never-attached token — attachment is one-way, so it cannot be
            // undone on `w.token`.
            let token = w.env.register(
                CmtatToken,
                (
                    w.owner.clone(),
                    None::<Address>,
                    TokenAttributes {
                        name: String::from_str(&w.env, "Bare"),
                        symbol: String::from_str(&w.env, "BAR"),
                        decimals: 0,
                        token_id: String::from_str(&w.env, ""),
                    },
                    TokenConfig::reference_default(),
                ),
            );
            World { token, ..w }
        };
        let token = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        let to: MuxedAddress = alice.clone().into();
        token.mint(&to, &1_000, &w.owner);

        if cross_a_snapshot {
            let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
            let t = now(&w) + 10;
            engine.schedule_snapshot(&w.owner, &t);
            w.env.ledger().set_timestamp(t + 1);
        }

        let to_bob: MuxedAddress = bob.clone().into();
        w.env.cost_estimate().budget().reset_default();
        token.transfer(&alice, &to_bob, &30);
        w.env.cost_estimate().resources().instructions
    }

    let bare = measure(false, false);
    let idle = measure(true, false);
    let recording = measure(true, true);

    std::println!("transfer, no engine attached      {bare:>10}");
    std::println!("transfer, attached, nothing to do {idle:>10}  (+{})", idle - bare);
    std::println!("transfer, attached, recording     {recording:>10}  (+{})", recording - bare);
    std::println!("tx_max_instructions                400000000");

    // Assertions, not just print: the placement rests on even the recording
    // case being nowhere near the ceiling. Generous bounds — this pins
    // the order of magnitude, not the exact figure, which will drift.
    assert!(recording > idle, "recording must cost more than an idle hop");
    assert!(
        recording < 400_000_000 / 100,
        "a recording transfer should stay under 1% of tx_max_instructions; \
         if this fires, the engine's cost argument needs re-examining, not this bound"
    );
}

// -----------------------------------------------------------------------
// Ownership and the role provider
// -----------------------------------------------------------------------
//
// Thin wrappers over `cmtat_types::auth`, which the token's suite covers —
// but these are this engine's own exported entry points, and an ownership
// transfer nobody has run is the first gap an auditor names, whatever it
// delegates to.

#[test]
fn constructor_records_the_owner_and_the_provider() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    assert_eq!(engine.owner(), w.owner);
    assert_eq!(engine.pending_owner(), None);
    assert_eq!(engine.role_provider(), None);

    let w = deploy(true, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    assert_eq!(engine.role_provider(), w.provider);
}

#[test]
fn ownership_transfer_needs_acceptance() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let alice = Address::generate(&w.env);

    let until = w.env.ledger().sequence() + 1_000;
    engine.transfer_ownership(&w.owner, &alice, &until);
    assert_only_event(
        &w,
        &crate::OwnershipTransferProposed {
            current_owner: w.owner.clone(),
            proposed_owner: alice.clone(),
            live_until_ledger: until,
        },
    );
    assert_eq!(engine.owner(), w.owner, "nothing changes until the proposed owner accepts");
    assert_eq!(engine.pending_owner(), Some(alice.clone()));

    engine.accept_ownership(&alice);
    assert_only_event(
        &w,
        &crate::OwnershipTransferred { previous_owner: w.owner.clone(), new_owner: alice.clone() },
    );
    assert_eq!(engine.owner(), alice);
    assert_eq!(engine.pending_owner(), None);
}

// The deadline and the withdrawal are `cmtat_types::ownership`'s, tested in
// full in `document-registry`; this checks that they reach this contract's own
// error codes.
#[test]
fn ownership_offer_deadline_errors_carry_this_contracts_codes() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let alice = Address::generate(&w.env);
    w.env.ledger().set_sequence_number(w.env.ledger().sequence() + 100);
    let seq = w.env.ledger().sequence();

    assert_eq!(
        engine.try_transfer_ownership(&w.owner, &alice, &(seq - 1)),
        Err(Ok(Error::InvalidLiveUntilLedger))
    );
    engine.transfer_ownership(&w.owner, &alice, &(seq + 10));
    engine.transfer_ownership(&w.owner, &alice, &0);
    assert_eq!(engine.pending_owner(), None);

    engine.transfer_ownership(&w.owner, &alice, &(seq + 10));
    w.env.ledger().set_sequence_number(seq + 11);
    assert_eq!(engine.try_accept_ownership(&alice), Err(Ok(Error::TransferExpired)));
    assert_eq!(engine.owner(), w.owner);
}

#[test]
fn ownership_transfer_rejects_a_non_owner() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let outsider = Address::generate(&w.env);

    assert_eq!(
        engine.try_transfer_ownership(
            &outsider,
            &outsider,
            &(engine.env.ledger().sequence() + 1_000)
        ),
        Err(Ok(Error::Unauthorised))
    );
    assert_eq!(engine.pending_owner(), None);
}

#[test]
fn accept_ownership_rejects_anyone_but_the_proposed_owner() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let alice = Address::generate(&w.env);
    let outsider = Address::generate(&w.env);

    assert_eq!(
        engine.try_accept_ownership(&outsider),
        Err(Ok(Error::NotPendingOwner)),
        "nothing has been proposed"
    );

    engine.transfer_ownership(&w.owner, &alice, &(engine.env.ledger().sequence() + 1_000));
    assert_eq!(engine.try_accept_ownership(&outsider), Err(Ok(Error::NotPendingOwner)));
    // Not even the current owner can complete the transfer on the proposed
    // owner's behalf — acceptance is what proves the new key is live.
    assert_eq!(engine.try_accept_ownership(&w.owner), Err(Ok(Error::NotPendingOwner)));
    assert_eq!(engine.owner(), w.owner);
    assert_eq!(engine.pending_owner(), Some(alice));
}

// With no provider configured every role *is* ownership, so a transfer
// has to move all of it: the old owner loses the snapshot schedule as well as
// the owner-only calls.
#[test]
fn a_transferred_engine_answers_to_its_new_owner_only() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let alice = Address::generate(&w.env);
    engine.transfer_ownership(&w.owner, &alice, &(engine.env.ledger().sequence() + 1_000));
    engine.accept_ownership(&alice);

    assert_eq!(engine.try_set_role_provider(&w.owner, &None), Err(Ok(Error::Unauthorised)));
    assert_eq!(
        engine.try_transfer_ownership(
            &w.owner,
            &w.owner,
            &(engine.env.ledger().sequence() + 1_000)
        ),
        Err(Ok(Error::Unauthorised))
    );
    assert!(!engine.has_role(&w.owner, &roles::SNAPSHOOTER));
    let t = now(&w) + 100;
    assert_eq!(engine.try_schedule_snapshot(&w.owner, &t), Err(Ok(Error::Unauthorised)));

    assert!(engine.has_role(&alice, &roles::SNAPSHOOTER));
    engine.schedule_snapshot(&alice, &t);
    assert!(engine.snapshot_exists(&t));
}

// **The owner's powers do not route through the provider, and that is the
// point of them.** `transfer_ownership` and `set_role_provider` are the two
// that must survive a broken or hostile provider, so a provider granting
// `ADMIN` — which implies every *role* — must still confer neither.
#[test]
fn admin_from_the_provider_confers_no_owner_power() {
    let w = deploy(true, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let admin = Address::generate(&w.env);
    grant(&w, &admin, roles::ADMIN);
    assert!(engine.has_role(&admin, &roles::SNAPSHOOTER), "ADMIN implies every role");

    assert_eq!(
        engine.try_transfer_ownership(&admin, &admin, &(engine.env.ledger().sequence() + 1_000)),
        Err(Ok(Error::Unauthorised))
    );
    assert_eq!(engine.try_set_role_provider(&admin, &None), Err(Ok(Error::Unauthorised)));
    assert_eq!(engine.owner(), w.owner);
    assert_eq!(engine.role_provider(), w.provider);

    // And the owner keeps both while holding no role at all.
    assert!(!engine.has_role(&w.owner, &roles::SNAPSHOOTER));
    engine.set_role_provider(&w.owner, &None);
    assert_eq!(engine.role_provider(), None);
}

#[test]
fn role_provider_can_be_replaced_and_removed_by_the_owner() {
    let w = deploy(true, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let replacement = w.env.register(MockRoleProvider, ());

    engine.set_role_provider(&w.owner, &Some(replacement.clone()));
    assert_only_event(&w, &crate::RoleProviderSet { provider: Some(replacement.clone()) });
    assert_eq!(engine.role_provider(), Some(replacement));

    engine.set_role_provider(&w.owner, &None);
    assert_only_event(&w, &crate::RoleProviderSet { provider: None });
    assert_eq!(engine.role_provider(), None);
    // Removing it hands every role back to the owner, as at a provider-less
    // construction.
    assert!(engine.has_role(&w.owner, &roles::SNAPSHOOTER));
}

#[test]
fn set_role_provider_rejects_a_non_owner() {
    let w = deploy(true, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let outsider = Address::generate(&w.env);

    assert_eq!(engine.try_set_role_provider(&outsider, &None), Err(Ok(Error::Unauthorised)));
    assert_eq!(engine.role_provider(), w.provider);
}

#[test]
fn has_role_consults_the_provider_when_one_is_configured() {
    let w = deploy(true, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let snapshooter = Address::generate(&w.env);
    let outsider = Address::generate(&w.env);
    grant(&w, &snapshooter, roles::SNAPSHOOTER);

    assert!(engine.has_role(&snapshooter, &roles::SNAPSHOOTER));
    assert!(!engine.has_role(&snapshooter, &roles::ADMIN), "a role does not imply ADMIN");
    assert!(!engine.has_role(&outsider, &roles::SNAPSHOOTER));
}

#[test]
fn has_role_without_a_provider_is_ownership() {
    let w = deploy(false, TokenConfig::reference_default());
    let engine = SnapshotEngineContractClient::new(&w.env, &w.engine);
    let outsider = Address::generate(&w.env);

    assert!(engine.has_role(&w.owner, &roles::SNAPSHOOTER));
    assert!(engine.has_role(&w.owner, &roles::ADMIN));
    assert!(!engine.has_role(&outsider, &roles::SNAPSHOOTER));
}
