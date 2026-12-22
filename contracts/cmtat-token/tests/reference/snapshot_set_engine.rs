//! Ported from `CMTA/CMTAT`
//! `test/common/SnapshotModuleCommon/SnapshotModuleSetSnapshotEngineCommon.js`
//! at `v3.3.0-rc3` (`658672f1`). MPL-2.0.
//! https://github.com/CMTA/CMTAT
//!
//! Items 15-20 are their own deployable, wired to the token as an external
//! engine, so this suite describes our topology exactly and three of its six
//! tests port for real.
//!
//! # What ports, and what does not
//!
//! The reference has two `context` blocks:
//!
//! - **`SnapshotEngineInitializerTest`** (3 tests) — `initialize` with an
//!   engine, with the zero address, and twice. **Skipped, platform:** Soroban
//!   constructs once at deploy and has no proxy `initialize` to call a second
//!   time, there is no zero `Address` to pass, and our engine is attached
//!   by a later `set_snapshot_engine` rather than at construction. The same
//!   three `Initializable` skips `document_module_common.rs` records.
//! - **`SnapshotEngineSetTest`** (3 tests) — all three below, real.
//!
//! # Address and name mapping
//!
//! `this.admin` -> `owner` (with no role provider the owner holds every
//! role, including `SNAPSHOOTER`). `this.address1` -> `alice`, an arbitrary
//! non-admin caller. `SnapshotEngineMock` -> a second real
//! `SnapshotEngineContract`, because we have one and a mock would prove less.
//!
//! The reference's event is `SnapshotEngine(address)`; ours is
//! `SnapshotEngineSet { caller, previous, engine }` — it carries the caller and
//! the previous value as well, the shape D-40 established for the snapshot
//! events and D-16 for enforcement.

use soroban_sdk::{testutils::Address as _, Address};

use cmtat_token::Error;
use snapshot_engine::SnapshotEngineContract;

use crate::assert_err;
use crate::common::TestEnv;

/// `testCanBeSetByAdmin`.
#[test]
fn test_can_be_set_by_admin() {
    let env = TestEnv::default();
    let replacement = env.env.register(
        SnapshotEngineContract,
        (env.owner.clone(), None::<Address>, env.token_address.clone()),
    );

    env.token.set_snapshot_engine(&env.owner, &Some(replacement.clone()));

    assert_eq!(env.token.snapshot_engine(), Some(replacement));
}

/// `testCannotBeSetByAdminWithTheSameValue` — the reference's
/// `CMTAT_SnapshotModule_SameValue`.
#[test]
fn test_cannot_be_set_by_admin_with_the_same_value() {
    let env = TestEnv::default();
    let current = env.token.snapshot_engine();
    assert_eq!(current, Some(env.engine_address.clone()));

    assert_err!(
        env.token.try_set_snapshot_engine(&env.owner, &current),
        Error::SnapshotEngineUnchanged
    );
}

/// `testCannotBeSetByNonAdmin`. The reference asserts
/// `AccessControlUnauthorizedAccount(address1, SNAPSHOOTER_ROLE)`; ours has one
/// `Unauthorised` code rather than a per-role error (divergence D-50's banding
/// note), so the role is asserted by construction — the harness grants `alice`
/// nothing.
#[test]
fn test_cannot_be_set_by_non_admin() {
    let env = TestEnv::builder().with_role_provider().build();
    let outsider = Address::generate(&env.env);
    let replacement = env.env.register(
        SnapshotEngineContract,
        (env.owner.clone(), None::<Address>, env.token_address.clone()),
    );

    assert_err!(
        env.token.try_set_snapshot_engine(&outsider, &Some(replacement)),
        Error::Unauthorised
    );
}

// ---------------------------------------------------------------------------
// `SnapshotEngineInitializerTest` — skipped, and here rather than absent
// ---------------------------------------------------------------------------
//
// These three are stubs so the register and the tree agree on the count —
// `reference-status.sh` compares
// them.

/// `testCanInitializeWithSnapshotEngine`.
#[test]
#[ignore = "platform: Soroban constructs once at deploy; our engine is attached by a \
            later set_snapshot_engine, not passed to the constructor"]
fn test_can_initialize_with_snapshot_engine() {
    unreachable!("platform-skipped — see the #[ignore] reason");
}

/// `testCanInitializeWithZeroSnapshotEngine`.
#[test]
#[ignore = "platform: Soroban's Address has no zero value to initialise with; \
            'no engine' is None, which is the default state anyway"]
fn test_can_initialize_with_zero_snapshot_engine() {
    unreachable!("platform-skipped — see the #[ignore] reason");
}

/// `testCannotCallInitializeWithEnginesTwice`.
#[test]
#[ignore = "platform: no proxy initialize to call twice — the constructor runs once \
            at deploy and cannot be re-entered"]
fn test_cannot_call_initialize_with_engines_twice() {
    unreachable!("platform-skipped — see the #[ignore] reason");
}
