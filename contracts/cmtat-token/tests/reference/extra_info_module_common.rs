//! Ported from CMTA/CMTAT `test/common/ExtraInfoModuleCommon.js`
//! at v3.3.0-rc3 (`658672f1`). MPL-2.0.
//! https://github.com/CMTA/CMTAT
//!
//! Reference structure: one `context('Token structure')` block, reproduced
//! here without the wrapper. Fixture values taken from `test/deploymentUtils.js`:
//! `tokenId = 'CMTAT_ISIN'`, `TERMS = ['doc1', 'https://example.com/doc1', <hash>]`,
//! `information = 'CMTAT_info'`.
//!
//! # Where this port deliberately differs
//!
//! - **Fixture setup.** The reference's `terms` and `information` are
//!   constructor arguments — `ExtraInformationModule.__init_unchained` takes
//!   them directly. Our constructor takes only `name`, `symbol`, `decimals`
//!   and `token_id` (`config.rs::TokenAttributes`); `terms` and `information`
//!   have no constructor parameter and start unset, matching `attributes.rs`'s
//!   contract. `deployed()` below reproduces the
//!   reference's fixture by calling `set_terms`/`set_information` once, right
//!   after construction, before each test — the observable end state a test
//!   sees is identical either way.
//! - **Variants.** The suite runs in every variant, since Light has `token_id`
//!   and `terms` (divergences D-57, D-67). `information` is Standard's, so in
//!   Light `deployed()` skips `set_information` and its two tests are gated.
//! - **The role name.** JS's `this.admin` is not literally an "admin" here —
//!   it is whichever address the fixture granted `EXTRA_INFORMATION_ROLE` to,
//!   which is `TestEnv`'s `owner` under the owner-only path (no role
//!   provider configured, so the owner is the sole authority for every role).
//! - **The revert.** The reference asserts
//!   `AccessControlUnauthorizedAccount(address1, EXTRA_INFORMATION_ROLE)`; we
//!   have no per-role error code (`errors.rs`), so every unauthorised setter
//!   call surfaces the same `Error::Unauthorised` regardless of which role was
//!   missing.
//! - **`lastModified` is ported, not dropped.** `config.rs`'s `Document`
//!   carries `last_modified` — stamped by the contract from
//!   `e.ledger().timestamp()`, never supplied by the caller — so
//!   `checkTerms`'s `block.timestamp` sub-assertion is ported in full and is
//!   not a divergence.

#![allow(unused_imports)]

use soroban_sdk::{
    testutils::Address as _, Address, BytesN, Env, Map, String, Symbol, TryFromVal, Val,
};

use cmtat_token::{Document, Error};

use crate::assert_err;
use crate::common::{last_event, topic_symbol, TestEnv};

const TOKEN_ID: &str = "CMTAT_ISIN";
const TERMS_NAME: &str = "doc1";
const TERMS_URI: &str = "https://example.com/doc1";
#[cfg(feature = "standard")]
const INFORMATION: &str = "CMTAT_info";

/// The three caller-supplied fields of the reference's fixture document.
///
/// The reference's hash is a specific keccak256 digest (`keccak256("doc1Hash")`);
/// only its presence and round-trip fidelity matter here, so a fixed stand-in
/// is used rather than porting the literal value. `last_modified` is absent
/// because the contract stamps it — see the module doc comment.
fn fixture_terms(env: &Env) -> (String, String, BytesN<32>) {
    (
        String::from_str(env, TERMS_NAME),
        String::from_str(env, TERMS_URI),
        BytesN::from_array(env, &[0x6a; 32]),
    )
}

/// The reference's fixture: `tokenId`, `terms` and `information` all set, as
/// they would be at construction in Solidity. See the module doc comment on
/// why this contract reaches the same state via two setter calls instead.
fn deployed() -> TestEnv {
    let env = TestEnv::builder().token_id(TOKEN_ID).build();
    let (name, uri, hash) = fixture_terms(&env.env);
    env.token.set_terms(&env.owner, &name, &uri, &hash);
    #[cfg(feature = "standard")]
    env.token.set_information(&env.owner, &String::from_str(&env.env, INFORMATION));
    env
}

#[test]
fn test_has_the_defined_token_id() {
    let env = deployed();
    assert_eq!(env.token.token_id(), String::from_str(&env.env, TOKEN_ID));
}

#[test]
fn test_has_the_defined_terms() {
    let env = deployed();
    let (name, uri, hash) = fixture_terms(&env.env);
    let stored = env.token.terms().unwrap();
    assert_eq!(stored.name, name);
    assert_eq!(stored.uri, uri);
    assert_eq!(stored.hash, hash);
}

#[test]
fn test_admin_can_change_token_id() {
    let env = deployed();
    let new_id = String::from_str(&env.env, "CMTAT_TOKENID");
    env.token.set_token_id(&env.owner, &new_id);
    // JS asserts a `TokenId` event, `withArgs('CMTAT_TOKENID', 'CMTAT_TOKENID')`
    // — the reference duplicates the value (indexed hash + plain string) to
    // make a dynamic-length type filterable; this contract carries it once
    // (`events.rs`'s module doc comment on the Attributes events).
    let (topics, data) = last_event(&env.env);
    assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "token_id"));
    let map = Map::<Symbol, Val>::try_from_val(&env.env, &data).unwrap();
    let emitted =
        String::try_from_val(&env.env, &map.get(Symbol::new(&env.env, "token_id")).unwrap())
            .unwrap();
    assert_eq!(emitted, new_id);
    assert_eq!(env.token.token_id(), new_id);
}

#[test]
fn test_cannot_non_admin_change_token_id() {
    let env = deployed();
    let attempted_id = String::from_str(&env.env, "CMTAT_TOKENID");
    assert_err!(env.token.try_set_token_id(&env.outsider, &attempted_id), Error::Unauthorised);
    // Unchanged after the failed update.
    assert_eq!(env.token.token_id(), String::from_str(&env.env, TOKEN_ID));
}

#[test]
fn test_admin_can_update_terms() {
    let env = deployed();
    let new_name = String::from_str(&env.env, "doc2");
    let new_uri = String::from_str(&env.env, "https://example.com/doc2");
    let new_hash = BytesN::from_array(&env.env, &[0xe4; 32]);
    env.token.set_terms(&env.owner, &new_name, &new_uri, &new_hash);
    // JS asserts a `Terms` event carrying the tab-struct
    // `(name, (uri, hash, blockTimestamp))` — all four parts are ported,
    // including the timestamp, which the reference stamps with
    // `block.timestamp` and this contract with `e.ledger().timestamp()`.
    let (topics, data) = last_event(&env.env);
    assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "terms"));
    let map = Map::<Symbol, Val>::try_from_val(&env.env, &data).unwrap();
    let emitted_name =
        String::try_from_val(&env.env, &map.get(Symbol::new(&env.env, "name")).unwrap()).unwrap();
    let emitted_uri =
        String::try_from_val(&env.env, &map.get(Symbol::new(&env.env, "uri")).unwrap()).unwrap();
    let emitted_hash =
        BytesN::<32>::try_from_val(&env.env, &map.get(Symbol::new(&env.env, "hash")).unwrap())
            .unwrap();
    let emitted_last_modified =
        u64::try_from_val(&env.env, &map.get(Symbol::new(&env.env, "last_modified")).unwrap())
            .unwrap();
    assert_eq!(emitted_name, new_name);
    assert_eq!(emitted_uri, new_uri);
    assert_eq!(emitted_hash, new_hash);
    assert_eq!(emitted_last_modified, env.env.ledger().timestamp());

    let stored = env.token.terms().unwrap();
    assert_eq!(stored.name, new_name);
    assert_eq!(stored.uri, new_uri);
    assert_eq!(stored.hash, new_hash);
    assert_eq!(stored.last_modified, env.env.ledger().timestamp());
}

#[test]
fn test_cannot_non_admin_update_terms() {
    let env = deployed();
    let attempted = (
        String::from_str(&env.env, "doc2"),
        String::from_str(&env.env, "https://example.com/doc2"),
        BytesN::from_array(&env.env, &[0xe4; 32]),
    );
    assert_err!(
        env.token.try_set_terms(&env.outsider, &attempted.0, &attempted.1, &attempted.2),
        Error::Unauthorised
    );
    // Terms are unchanged after the reverted update.
    let (name, uri, hash) = fixture_terms(&env.env);
    let stored = env.token.terms().unwrap();
    assert_eq!(stored.name, name);
    assert_eq!(stored.uri, uri);
    assert_eq!(stored.hash, hash);
}

#[cfg(feature = "standard")]
#[test]
fn test_admin_can_update_information() {
    let env = deployed();
    let new_information = String::from_str(&env.env, "new info available");
    env.token.set_information(&env.owner, &new_information);
    // JS asserts an `Information` event, `withArgs('new info available')`.
    let (topics, data) = last_event(&env.env);
    assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "information"));
    let map = Map::<Symbol, Val>::try_from_val(&env.env, &data).unwrap();
    let emitted =
        String::try_from_val(&env.env, &map.get(Symbol::new(&env.env, "information")).unwrap())
            .unwrap();
    assert_eq!(emitted, new_information);
    assert_eq!(env.token.information(), new_information);
}

#[cfg(feature = "standard")]
#[test]
fn test_cannot_non_admin_update_information() {
    let env = deployed();
    let attempted_information = String::from_str(&env.env, "new info available");
    assert_err!(
        env.token.try_set_information(&env.outsider, &attempted_information),
        Error::Unauthorised
    );
    assert_eq!(env.token.information(), String::from_str(&env.env, INFORMATION));
}
