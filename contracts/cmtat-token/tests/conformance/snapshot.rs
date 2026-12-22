//! Snapshot module — optional. Spec §3.2.1, items 15-20.
//!
//! > "A snapshot determines the number of tokens recorded on various ledger
//! > addresses at a specific point in time … This function allows a particular
//! > action to be executed at a time determined in advance, guaranteeing that
//! > each token benefits once (but only once) from the corporate action."
//!
//! # Two things to know before writing these
//!
//! **The lifecycle is forward-only.** Snapshots are *scheduled* for a future
//! time and *created* when that time arrives; items 19-20 read only a "created"
//! snapshot and item 18 only a "scheduled, but not yet created" one. There is
//! no way to create a snapshot for a moment already past, and the spec never
//! asks for one.
//!
//! **Creation is a time comparison, not an act.** Soroban has no scheduler, so
//! nothing runs when a scheduled time arrives. A snapshot is created when
//! `ledger.timestamp() >= scheduled_time`; recording the balances is a separate
//! lazy act that can happen later without changing whether the snapshot exists
//! (divergence D-9). Tests advance the ledger clock with
//! `TestEnv::advance_time` rather than calling anything.

#![allow(unused_imports)]

use snapshot_engine::Error as EngineError;
use soroban_sdk::MuxedAddress;

use cmtat_token::Error;

use crate::assert_err;
use crate::common::TestEnv;

// ===========================================================================
// Item 15 — Schedule a snapshot
// ===========================================================================
// "For a particular CMTAT token, the issuer may schedule the creation of a
//  snapshot at a certain time. The time of the newly scheduled snapshot cannot
//  be before the time of the latest scheduled, but not yet created, snapshot."

#[test]
fn item_15_schedule_records_the_requested_time() {
    let env = TestEnv::default();
    let now = env.env.ledger().timestamp();
    let t = now + 100;

    env.engine.schedule_snapshot(&env.owner, &t);

    let pending = env.engine.get_next_snapshots();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending.get(0).unwrap(), t);
}

/// "cannot be before the time of the latest scheduled, but not yet created,
/// snapshot".
#[test]
fn item_15_schedule_rejects_a_time_before_the_latest_pending_snapshot() {
    let env = TestEnv::default();
    let now = env.env.ledger().timestamp();
    let latest = now + 200;
    env.engine.schedule_snapshot(&env.owner, &latest);

    let before = latest - 50;
    assert_err!(
        env.engine.try_schedule_snapshot(&env.owner, &before),
        EngineError::SnapshotTimeNotOrdered
    );
}

#[test]
fn item_15_schedule_accepts_a_time_after_the_latest_pending_snapshot() {
    let env = TestEnv::default();
    let now = env.env.ledger().timestamp();
    let first = now + 100;
    env.engine.schedule_snapshot(&env.owner, &first);

    let second = first + 100;
    env.engine.schedule_snapshot(&env.owner, &second);

    let pending = env.engine.get_next_snapshots();
    assert_eq!(pending.len(), 2);
    assert_eq!(pending.get(0).unwrap(), first);
    assert_eq!(pending.get(1).unwrap(), second);
}

/// The constraint is against the latest *pending* snapshot. A snapshot whose
/// time has passed is already created, so it no longer constrains scheduling.
#[test]
fn item_15_schedule_is_not_constrained_by_an_already_created_snapshot() {
    let env = TestEnv::default();
    let now = env.env.ledger().timestamp();
    let created = now + 10;
    env.engine.schedule_snapshot(&env.owner, &created);
    env.advance_time(20); // `created`'s time has now passed

    let next = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &next);

    let pending = env.engine.get_next_snapshots();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending.get(0).unwrap(), next);
}

// ===========================================================================
// Item 16 — Reschedule a snapshot
// ===========================================================================
// "The issuer can change the time of a scheduled snapshot. The new scheduled
//  time cannot be before the time of the previously scheduled snapshot or
//  after the time of the next scheduled snapshot (i.e. scheduled snapshots
//  cannot be reordered)."

#[test]
fn item_16_reschedule_changes_the_time() {
    let env = TestEnv::default();
    let now = env.env.ledger().timestamp();
    let old_time = now + 100;
    env.engine.schedule_snapshot(&env.owner, &old_time);

    let new_time = now + 200;
    env.engine.reschedule_snapshot(&env.owner, &old_time, &new_time);

    assert!(!env.engine.snapshot_exists(&old_time));
    let pending = env.engine.get_next_snapshots();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending.get(0).unwrap(), new_time);
}

/// "cannot be before the time of the previously scheduled snapshot".
#[test]
fn item_16_reschedule_rejects_a_time_before_the_previous_snapshot() {
    let env = TestEnv::default();
    let now = env.env.ledger().timestamp();
    let prev = now + 100;
    let target = now + 200;
    env.engine.schedule_snapshot(&env.owner, &prev);
    env.engine.schedule_snapshot(&env.owner, &target);

    let too_early = prev - 10;
    assert_err!(
        env.engine.try_reschedule_snapshot(&env.owner, &target, &too_early),
        EngineError::SnapshotTimeNotOrdered
    );
}

/// "or after the time of the next scheduled snapshot".
#[test]
fn item_16_reschedule_rejects_a_time_after_the_next_snapshot() {
    let env = TestEnv::default();
    let now = env.env.ledger().timestamp();
    let target = now + 100;
    let next = now + 200;
    env.engine.schedule_snapshot(&env.owner, &target);
    env.engine.schedule_snapshot(&env.owner, &next);

    let too_late = next + 10;
    assert_err!(
        env.engine.try_reschedule_snapshot(&env.owner, &target, &too_late),
        EngineError::SnapshotTimeNotOrdered
    );
}

/// "scheduled snapshots cannot be reordered" — stated as the reason for the
/// two bounds, and worth asserting as a property in its own right.
#[test]
fn item_16_reschedule_preserves_the_order_of_the_queue() {
    let env = TestEnv::default();
    let now = env.env.ledger().timestamp();
    let t1 = now + 100;
    let t2 = now + 200;
    let t3 = now + 300;
    env.engine.schedule_snapshot(&env.owner, &t1);
    env.engine.schedule_snapshot(&env.owner, &t2);
    env.engine.schedule_snapshot(&env.owner, &t3);

    let new_t2 = now + 250; // strictly between t1 and t3
    env.engine.reschedule_snapshot(&env.owner, &t2, &new_t2);

    let pending = env.engine.get_next_snapshots();
    assert_eq!(pending.len(), 3);
    assert_eq!(pending.get(0).unwrap(), t1);
    assert_eq!(pending.get(1).unwrap(), new_t2);
    assert_eq!(pending.get(2).unwrap(), t3);
}

/// Item 16 governs "a scheduled snapshot", and §3.2.1 consistently separates
/// *scheduled* from *created* (items 18 vs 19-20). A snapshot whose time has
/// passed is created, so its time is history and cannot be moved.
#[test]
fn item_16_reschedule_rejects_an_already_created_snapshot() {
    let env = TestEnv::default();
    let now = env.env.ledger().timestamp();
    let t = now + 10;
    env.engine.schedule_snapshot(&env.owner, &t);
    env.advance_time(20);

    assert_err!(
        env.engine.try_reschedule_snapshot(&env.owner, &t, &(now + 500)),
        EngineError::SnapshotNotUnschedulable
    );
}

/// With a single pending snapshot there is no neighbour to bound the new time,
/// so item 16's two ordering clauses are both vacuous — and the forward-only
/// lifecycle is the only thing left stopping a reschedule into the past.
#[test]
fn item_16_reschedule_rejects_a_past_time_with_no_neighbour_to_bound_it() {
    let env = TestEnv::default();
    // The default ledger starts at timestamp 0, so a test that needs a moment
    // *before* `now` has to establish one first or the subtraction underflows.
    env.advance_time(1_000);
    let now = env.env.ledger().timestamp();
    let t = now + 100;
    env.engine.schedule_snapshot(&env.owner, &t);

    assert_err!(
        env.engine.try_reschedule_snapshot(&env.owner, &t, &(now - 50)),
        EngineError::SnapshotTimeInPast
    );
}

// ===========================================================================
// Item 17 — Unschedule a snapshot
// ===========================================================================
// "For a particular scheduled snapshot, the issuer can cancel a previously
//  scheduled snapshot. The unscheduled snapshot must be the last scheduled
//  snapshot, and its time must be in the future."
//
// `CMTA/SnapshotEngine` at `aa08935` implements **both** `unscheduleLastSnapshot` and
// `unscheduleSnapshotNotOptimized`, and our registry needs no change of shape
// to carry either.
//
// **These tests assert the last-only form, and must keep doing so.** Item 17
// says "the unscheduled snapshot must be the last scheduled snapshot" — the
// generic form is not a spec requirement, so it belongs in unit tests and in
// the ported suite (`snapshot_unschedule.rs`), never in a conformance test
// name. Asserting it here would smuggle an equivalency extra into the
// specification's column.

#[test]
fn item_17_unschedule_removes_the_last_scheduled_snapshot() {
    let env = TestEnv::default();
    let now = env.env.ledger().timestamp();
    let t = now + 100;
    env.engine.schedule_snapshot(&env.owner, &t);

    env.engine.unschedule_last_snapshot(&env.owner, &t);

    assert!(!env.engine.snapshot_exists(&t));
    assert_eq!(env.engine.get_next_snapshots().len(), 0);
}

/// "must be the last scheduled snapshot".
#[test]
fn item_17_unschedule_rejects_a_snapshot_that_is_not_the_last() {
    let env = TestEnv::default();
    let now = env.env.ledger().timestamp();
    let t1 = now + 100;
    let t2 = now + 200;
    env.engine.schedule_snapshot(&env.owner, &t1);
    env.engine.schedule_snapshot(&env.owner, &t2);

    assert_err!(
        env.engine.try_unschedule_last_snapshot(&env.owner, &t1),
        EngineError::SnapshotNotFound
    );
    assert!(env.engine.snapshot_exists(&t1));
}

/// "its time must be in the future" — the decisive sentence for the
/// forward-only model: once a snapshot's time has passed it is created, and a
/// created snapshot cannot be withdrawn.
#[test]
fn item_17_unschedule_rejects_a_snapshot_whose_time_has_passed() {
    let env = TestEnv::default();
    let now = env.env.ledger().timestamp();
    let t = now + 10;
    env.engine.schedule_snapshot(&env.owner, &t);
    env.advance_time(20); // `t`'s time has now passed

    assert_err!(
        env.engine.try_unschedule_last_snapshot(&env.owner, &t),
        EngineError::SnapshotNotUnschedulable
    );
    assert!(env.engine.snapshot_exists(&t));
}

// ===========================================================================
// Item 18 — Snapshot time
// ===========================================================================
// "For a particular scheduled, but not yet created, snapshot, anyone may know
//  the snapshot time."

/// "anyone may know" — proven the same way `item_01_total_supply_...` proves
/// it for total supply: disable auth mocking after scheduling, then call the
/// read with no caller argument. If it needed `require_auth`, this would
/// panic on the missing authorisation rather than merely returning a value.
#[test]
fn item_18_scheduled_snapshot_time_is_readable_by_anyone() {
    let env = TestEnv::default();
    let now = env.env.ledger().timestamp();
    let t = now + 100;
    env.engine.schedule_snapshot(&env.owner, &t);

    env.stop_mocking_auths();
    // The spec sentence is about knowing the *time*, so the assertion has to
    // read the time back. `snapshot_exists(&t)` alone is a boolean about a
    // value the test already holds, and would pass with `get_next_snapshots`
    // completely broken.
    let pending = env.engine.get_next_snapshots();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending.get(0).unwrap(), t);
    assert!(env.engine.snapshot_exists(&t));
}

#[test]
fn item_18_all_pending_snapshot_times_are_readable() {
    let env = TestEnv::default();
    let now = env.env.ledger().timestamp();
    let t1 = now + 100;
    let t2 = now + 200;
    env.engine.schedule_snapshot(&env.owner, &t1);
    env.engine.schedule_snapshot(&env.owner, &t2);

    env.stop_mocking_auths();
    let pending = env.engine.get_next_snapshots();

    assert_eq!(pending.len(), 2);
    assert_eq!(pending.get(0).unwrap(), t1);
    assert_eq!(pending.get(1).unwrap(), t2);
}

// ===========================================================================
// Item 19 — Snapshot total supply
// ===========================================================================
// "For a particular created snapshot, anyone may know the total number of
//  tokens that were in circulation at the snapshot creation time."

#[test]
fn item_19_snapshot_total_supply_is_the_supply_at_creation_time() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);
    env.advance_time(20); // `t` has passed: the snapshot now exists

    assert_eq!(env.engine.snapshot_total_supply(&t), 100);
}

/// "at the snapshot creation time" — supply moving afterwards must not change
/// the recorded figure.
#[test]
fn item_19_snapshot_total_supply_is_unaffected_by_a_later_mint() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);
    env.advance_time(20);

    env.token.mint(&to, &50, &env.owner); // after the record date

    assert_eq!(env.engine.snapshot_total_supply(&t), 100);
    assert_eq!(env.token.total_supply(), 150);
}

#[test]
fn item_19_snapshot_total_supply_is_unaffected_by_a_later_burn() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);
    env.advance_time(20);

    env.token.issuer_burn(&env.owner, &env.alice, &40); // after the record date

    assert_eq!(env.engine.snapshot_total_supply(&t), 100);
    assert_eq!(env.token.total_supply(), 60);
}

/// Nothing runs at the scheduled instant, so the figure is recorded lazily by
/// the first supply change after creation. A snapshot crossed with no
/// subsequent activity must still read correctly.
#[test]
fn item_19_snapshot_total_supply_reads_correctly_with_no_activity_after_creation() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);
    env.advance_time(20); // `t` has passed; nothing has moved supply since

    assert_eq!(env.engine.snapshot_total_supply(&t), 100);
}

/// "**anyone** may know" — the same clause items 18 and 20 carry: no role, no
/// allowance, no relationship.
#[test]
fn item_19_snapshot_total_supply_is_readable_by_anyone() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);
    env.advance_time(20);

    env.stop_mocking_auths();
    assert_eq!(env.engine.snapshot_total_supply(&t), 100);
}

// ===========================================================================
// Item 20 — Snapshot balance
// ===========================================================================
// "For a particular created snapshot and a particular ledger address, anyone
//  may know the number of tokens recorded on the relevant ledger address at the
//  snapshot creation time."

#[test]
fn item_20_snapshot_balance_is_the_balance_at_creation_time() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);
    env.advance_time(20);

    assert_eq!(env.engine.snapshot_balance_of(&t, &env.alice), 100);
}

/// The case the module exists for: a holder who sold after the record date is
/// still the one recorded at it.
#[test]
fn item_20_snapshot_balance_is_unaffected_by_a_later_transfer() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);
    env.advance_time(20);

    let to_bob: MuxedAddress = env.bob.clone().into();
    env.token.transfer(&env.alice, &to_bob, &40); // a partial transfer, after the record date

    assert_eq!(env.engine.snapshot_balance_of(&t, &env.alice), 100);
    assert_eq!(env.token.balance(&env.alice), 60);
}

/// A holder who sat through the record date and exited afterwards must resolve
/// to the balance they held *then*, not to their current one. Getting this
/// backwards pays them on their most recent entitlement only — precisely the
/// case the module protects.
///
/// A **second, still-pending** snapshot is scheduled alongside the record
/// date and left unadvanced-to. This is deliberate, not incidental: with only
/// one snapshot in the registry, "stamp the write with the latest scheduled
/// slot" and "stamp it with the most recent one already *passed*" are the
/// same slot, so a naive implementation that gets this backwards would still
/// pass a single-snapshot version of this test. With a second slot still
/// pending, the two stamps diverge, and only a query *between* them —
/// `env.env.ledger().timestamp()` below, after `t1` but before `t2` — tells
/// them apart: a correct write falls through to the current (post-exit)
/// balance there, while a write wrongly stamped with the pending `t2` would
/// still match and wrongly return the pre-exit balance.
#[test]
fn item_20_snapshot_balance_of_a_holder_who_has_since_exited_is_the_historical_balance() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    let t1 = env.env.ledger().timestamp() + 10;
    let t2 = env.env.ledger().timestamp() + 20;
    env.engine.schedule_snapshot(&env.owner, &t1);
    env.engine.schedule_snapshot(&env.owner, &t2);
    env.advance_time(15); // `t1` has passed: alice held 100 at the record date; `t2` is still pending

    let to_bob: MuxedAddress = env.bob.clone().into();
    env.token.transfer(&env.alice, &to_bob, &100); // alice exits entirely, after `t1` but before `t2`

    // At the record date: the recorded, historical balance.
    assert_eq!(env.engine.snapshot_balance_of(&t1, &env.alice), 100);
    // Now (between `t1` and `t2`): current — a read that fell through to
    // "current" for the *record date* query above, or one whose write stamped
    // the pending `t2` instead of the passed `t1`, would each get one of
    // these two assertions backwards.
    assert_eq!(env.engine.snapshot_balance_of(&env.env.ledger().timestamp(), &env.alice), 0);
    assert_eq!(env.token.balance(&env.alice), 0);
}

/// A first-time recipient's pre-change balance is zero and **that entry must be
/// recorded**. Skipping it as "nothing to record" makes their historical
/// balance resolve to their current one and they over-claim. This is exactly
/// the line a later optimisation deletes, which is why it has a named test.
#[test]
fn item_20_snapshot_balance_of_a_first_time_recipient_is_zero() {
    let env = TestEnv::default();
    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);
    env.advance_time(20); // `t` has passed; alice has never held tokens

    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner); // alice's first-ever balance change

    assert_eq!(env.engine.snapshot_balance_of(&t, &env.alice), 0);
    assert_eq!(env.token.balance(&env.alice), 100);
}

#[cfg(feature = "standard")]
/// "the number of tokens **recorded on** the relevant ledger address" — the
/// total, including any partially-frozen portion, not the active balance.
/// Recorded reading (`docs/conformance.md`): freezing is a transfer
/// restriction, not a forfeiture of economic rights, and item 30's pro-rata
/// only closes if numerator and denominator agree. **Open for CMTA.**
#[test]
fn item_20_snapshot_balance_records_the_total_not_the_active_balance() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    env.token.set_frozen_tokens(&env.owner, &env.alice, &40); // 60 active, 100 total
    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);
    env.advance_time(20);

    let to_bob: MuxedAddress = env.bob.clone().into();
    env.token.transfer(&env.alice, &to_bob, &10); // touches the balance, forcing the record

    assert_eq!(env.engine.snapshot_balance_of(&t, &env.alice), 100); // total, frozen included
    assert_eq!(env.token.get_active_balance(&env.alice), 50); // 90 total - 40 frozen
}

/// "anyone may know" — no role, no allowance, no relationship.
#[test]
fn item_20_snapshot_balance_is_readable_by_anyone() {
    let env = TestEnv::default();
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &100, &env.owner);
    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);
    env.advance_time(20);

    env.stop_mocking_auths();
    assert_eq!(env.engine.snapshot_balance_of(&t, &env.alice), 100);
}
