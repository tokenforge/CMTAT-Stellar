//! Ported from CMTA/CMTAT `test/common/CMTATIntegrationCommon.js`
//! at v3.3.0-rc3 (`658672f1`). MPL-2.0.
//! https://github.com/CMTA/CMTAT
//!
//! Reference structure: one `context('CMTAT integration test')` block, four
//! `it(...)`, reproduced here as four flat `#[test]` functions in the
//! reference's own order.
//!
//! **This is the only reference suite that exercises modules against each
//! other rather than in isolation** — attributes, issuance, pause and
//! deactivation in the same test — which is where a defect between two modules
//! shows, so it is ported in full.
//!
//! # Address mapping
//!
//! `address1` -> `alice`, `address2` -> `bob`, `address3` -> `outsider`,
//! `admin` -> `owner` (with no role provider configured, the owner is
//! the sole authority and therefore holds every role the reference's fixture
//! grants to `admin`).
//!
//! # Where this port deliberately differs, or cannot port at all
//!
//! - **`testSupportRightInterface`** is ERC-165 interface introspection.
//!   Soroban has no counterpart to port `supportsInterface` against — the
//!   same gap already recorded in
//!   `validation_module_set_rule_engine_common.rs`'s
//!   `test_can_return_the_right_interface`. `#[ignore = "platform: ..."]`.
//! - **`testCMTATIntegration`'s cross-chain half is not ported.** The
//!   reference's `crosschainMint` call and its `CrosschainMint` event
//!   assertion are the tail of this test. Cross-chain mint/burn roles are out
//!   of scope (`docs/reference-tests.md`'s skip row for
//!   `common/ERC20CrossChainModuleCommon.js`: "Cross-chain mint/burn roles are
//!   not one of the 42 and are not in scope"). Everything up to and including
//!   the standard `mint` call and its events is ported below; the
//!   `crosschainMint` tail is omitted, not silently — see the doc comment on
//!   [`test_cmtat_integration`] for exactly where the port stops.
//! - **`testCMTATIntegration`'s mint assertion checks one event, not two.**
//!   The reference asserts both `Transfer(0x0, to, value)` and `Mint(sender,
//!   to, value, data)`; this contract emits `mint` alone
//!   (`erc20_mint_module_common.rs`'s own divergence note — Soroban's
//!   `Address` has no zero value and SEP-41 defines a `mint` event, so
//!   `Transfer` is not additionally emitted).
//! - **`testAdminCanUpdateInformation`'s initial value differs from the
//!   reference's fixture.** The reference's `information` is a constructor
//!   argument (`ExtraInformationModule.__init_unchained`) and its fixture sets
//!   it to `'CMTAT_info'`. Our constructor takes no `information` parameter
//!   (`attributes.rs`'s module doc comment; `extra_info_module_common.rs`
//!   reproduces the reference fixture explicitly via a post-construction
//!   `set_information` call for exactly this reason). This file uses
//!   `TestEnv::default()`, which does neither, so the initial value asserted
//!   below is this harness's actual unset value — an empty string — not
//!   `'CMTAT_info'`.
//! - **`testCanDeactivatedByAdminIfContractIsPaused`'s middle block is
//!   dropped.** `detectTransferRestriction(From)` and
//!   `messageForTransferRestriction` are the ERC-1404 restriction-code surface,
//!   which has no counterpart here (`docs/reference-divergence.md` D-25: a
//!   rule's rejection is a `bool`). `canTransfer` and `canTransferFrom` are in
//!   `src/preflight.rs` and tested in `tests/preflight.rs`. The **outcome**
//!   each view predicts (the transfer itself reverting) is asserted directly.
//! - **A deactivated-but-paused transfer surfaces `Error::Deactivated`, not
//!   the reference's `EnforcedPause`.** `pause_module_common.rs`'s
//!   `test_can_deactivated_by_admin_if_contract_is_paused` records this: this
//!   contract keeps an explicit deactivation check on the
//!   transfer path as defence in depth, and it runs before the pause check.

#![allow(unused_imports)]

use soroban_sdk::{Address, Env, Map, MuxedAddress, String, Symbol, TryFromVal, Val};

use cmtat_token::Error;

use crate::common::{last_event, sep41_amount, topic_symbol, TestEnv};
use crate::{assert_err, assert_void_err};

// Used only by the Standard-only integration walk.
#[cfg(feature = "standard")]
const VALUE1: i128 = 20;

#[test]
#[ignore = "platform: no ERC-165 interface introspection on Soroban; the reference asserts \
            supportsInterface(IAccessControl/IERC165/IERC721/IERC5679/IERC7943/IERC8343/IERC1643) \
            against the deployed token, which has no counterpart here — same gap as \
            validation_module_set_rule_engine_common.rs's test_can_return_the_right_interface"]
fn test_support_right_interface() {
    todo!()
}

#[cfg(feature = "standard")]
/// Ported through the reference's standard `mint` call and its events. **The
/// `crosschainMint` tail is not ported** — see the module doc comment,
/// citing `docs/reference-tests.md`'s skip row for
/// `common/ERC20CrossChainModuleCommon.js`.
#[test]
fn test_cmtat_integration() {
    let env = TestEnv::default();

    // ============ ERC20 Base Module ============
    let new_name = String::from_str(&env.env, "New Name");
    env.token.set_name(&env.owner, &new_name);
    // Assert the event *before* any read — `Events::all()` returns only what
    // the last invocation published, and `name()` below is itself an
    // invocation (`common/mod.rs`'s `last_event` doc comment).
    // JS asserts a `Name` event, `withArgs(NEW_NAME, NEW_NAME)` — the
    // reference duplicates the value (indexed hash + plain string) to make a
    // dynamic-length type filterable; this contract carries it once
    // (`events.rs`'s module doc comment on the Attributes events).
    {
        let (topics, data) = last_event(&env.env);
        assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "name"));
        let map = Map::<Symbol, Val>::try_from_val(&env.env, &data).unwrap();
        let emitted =
            String::try_from_val(&env.env, &map.get(Symbol::new(&env.env, "name")).unwrap())
                .unwrap();
        assert_eq!(emitted, new_name);
    }
    assert_eq!(env.token.name(), new_name);

    // ============ ERC-7551 information ============
    // Reference gates this block on `this.erc7551`; this contract always
    // carries the ERC-7551 metadata surface (`attributes.rs`), so it always
    // runs here.
    let new_metadata = String::from_str(&env.env, "https://example.com/metadata2");
    env.token.set_meta_data(&env.owner, &new_metadata);
    {
        let (topics, data) = last_event(&env.env);
        assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "meta_data"));
        let map = Map::<Symbol, Val>::try_from_val(&env.env, &data).unwrap();
        let emitted =
            String::try_from_val(&env.env, &map.get(Symbol::new(&env.env, "meta_data")).unwrap())
                .unwrap();
        assert_eq!(emitted, new_metadata);
    }
    assert_eq!(env.token.meta_data(), new_metadata);

    // ============ ERC20 MintModule ============
    let to: MuxedAddress = env.alice.clone().into();
    env.token.mint(&to, &VALUE1, &env.owner);

    // Assert event first — `Events::all()` returns only what the last
    // invocation published (`common/mod.rs`'s `last_event` doc comment).
    // Only `mint` is asserted, not `Transfer` — see the module doc comment.
    {
        let (topics, data) = last_event(&env.env);
        assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "mint"));
        assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.alice);
        assert_eq!(sep41_amount(&env.env, &data), VALUE1);
    }

    assert_eq!(env.token.balance(&env.alice), VALUE1);
    assert_eq!(env.token.total_supply(), VALUE1);

    // ============ Cross Chain Mint ============
    // Not ported — out of scope. See the module doc comment.
}

#[cfg(feature = "standard")]
/// The reference's fixture initialises `information` to `'CMTAT_info'` via a
/// constructor argument this contract has no equivalent of; `TestEnv::default()`
/// leaves it unset instead, so the initial value asserted here is this
/// harness's actual empty string, not the reference's literal — see the
/// module doc comment.
#[test]
fn test_admin_can_update_information() {
    let env = TestEnv::default();
    assert_eq!(env.token.information(), String::from_str(&env.env, ""));

    let new_information = String::from_str(&env.env, "new info available");
    env.token.set_information(&env.owner, &new_information);

    // Event before any read — see `test_cmtat_integration`'s comment on why.
    let (topics, data) = last_event(&env.env);
    assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "information"));
    let map = Map::<Symbol, Val>::try_from_val(&env.env, &data).unwrap();
    let emitted =
        String::try_from_val(&env.env, &map.get(Symbol::new(&env.env, "information")).unwrap())
            .unwrap();
    assert_eq!(emitted, new_information);
    assert_eq!(env.token.information(), new_information);
}

/// The important one: pause, then deactivate, then confirm both flags, the
/// event, that a transfer now reverts, and that `unpause` is refused —
/// the actual irreversibility mechanism for item 9.
///
/// The reference's middle block — `canTransfer`, `canTransferFrom`,
/// `detectTransferRestrictionFrom`, `detectTransferRestriction`,
/// `messageForTransferRestriction` — is dropped here; see the module doc
/// comment: the restriction-code views have no counterpart (D-25), and
/// `canTransfer` and `canTransferFrom` are tested in `tests/preflight.rs`. The
/// **outcome** those views would have predicted (the transfer reverts) is
/// still asserted directly, via `transferFrom` as well as `transfer`.
#[test]
fn test_can_deactivated_by_admin_if_contract_is_paused() {
    const AMOUNT_TO_TRANSFER: i128 = 10;
    let env = TestEnv::default();
    env.token.pause(&env.owner);

    env.token.deactivate_contract(&env.owner);

    // Event before any read — see `test_cmtat_integration`'s comment on why.
    // emits a Deactivated event, carrying the caller.
    {
        let (topics, data) = last_event(&env.env);
        assert_eq!(topics.len(), 2);
        assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "deactivated"));
        assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.owner);
        let map = Map::<Symbol, Val>::try_from_val(&env.env, &data).unwrap();
        assert!(map.is_empty());
    }

    assert!(env.token.deactivated());
    // Contract is in pause state.
    assert!(env.token.paused());

    // Transfer is reverted because the contract is deactivated. The
    // reference expects `EnforcedPause` here; this contract surfaces
    // `Error::Deactivated` instead — see the module doc comment
    // (already recorded by `pause_module_common.rs`).
    let dest: MuxedAddress = env.bob.clone().into();
    assert_void_err!(
        env.token.try_transfer(&env.alice, &dest, &AMOUNT_TO_TRANSFER),
        Error::Deactivated
    );

    // Same outcome via transferFrom, standing in for the dropped
    // `canTransferFrom`/`detectTransferRestrictionFrom` assertions — the
    // reference's `address3` (outsider) acting as spender.
    assert_void_err!(
        env.token.try_transfer_from(&env.outsider, &env.alice, &env.bob, &AMOUNT_TO_TRANSFER),
        Error::Deactivated
    );

    // Unpause is reverted — the actual irreversibility mechanism.
    assert_err!(env.token.try_unpause(&env.owner), Error::Deactivated);
}
