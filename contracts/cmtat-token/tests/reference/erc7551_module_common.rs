//! Ported from `CMTA/CMTAT` `test/common/ERC7551ModuleCommon.js` at
//! **v3.3.0-rc3**, commit `658672f1` (2026-07-31).
//!
//! 6 tests, all real — nothing here depends on a zero address, a `data`
//! parameter or a proxy, which are what force skips elsewhere in the port.
//!
//! # Not an enforcement suite
//!
//! It tests **documents**, not items 37-40: `ERC7551Module.sol`
//! exposes `setMetaData`, `metaData`, `termsHash` and a two-argument
//! `setTerms(bytes32, string)`. It sits next to the enforcement suites in the
//! reference only because one deployment variant imports all three
//! (`test/deployment/erc7551/deploymentERC7551Upgradeable.test.js`).
//!
//! # The two `setTerms` are different modules and must not be conflated
//!
//! The three-argument `setTerms(name, uri, hash)` is ported in
//! `extra_info_module_common.rs` — that is `ExtraInformationModule`. This file
//! covers the ERC-7551 **overload**, which Soroban cannot express as an
//! overload and which is `set_terms_document` here.
//!
//! `testERC7551SetTermsPreservesDocumentName` is the load-bearing test: it
//! pins the reference's NM-22 behaviour, and it is the one test here that must
//! never be softened.

use soroban_sdk::testutils::{Address as _, Events as _};
use soroban_sdk::{Address, String, Symbol, TryFromVal, Val};

use cmtat_token::Error;
use cmtat_types::roles;

use crate::assert_err;
use crate::common::{doc_hash, TestEnv};

/// Every event the token published in the **most recent** invocation, as
/// `(topics, data)`.
///
/// ⚠ **Call this immediately after the mutating call.** `events().all()`
/// reflects the last invocation only, so any read-back in between — even a pure
/// getter — clears what you were about to assert on.
///
/// Returning only the first topic *symbol* would assert that an event fired
/// and nothing about what it carried: replacing `TermsDocument`'s payload with
/// garbage would leave the suite green. The JS asserts `.withArgs(...)`; so
/// must this.
fn events_emitted(env: &soroban_sdk::Env, token: &Address) -> soroban_sdk::Vec<(Symbol, Val)> {
    use soroban_sdk::xdr;
    let all = env.events().all();
    let mut out = soroban_sdk::Vec::new(env);
    for event in all.filter_by_contract(token).events().iter() {
        let xdr::ContractEventBody::V0(body) = &event.body;
        let Some(first) = body.topics.first() else { continue };
        let Ok(v) = Val::try_from_val(env, first) else { continue };
        let Ok(sym) = Symbol::try_from_val(env, &v) else { continue };
        out.push_back((sym, Val::try_from_val(env, &body.data).unwrap()));
    }
    out
}

/// The `data` map of the event named `topic`, or `None` if it did not fire.
fn payload_of(
    env: &soroban_sdk::Env,
    token: &Address,
    topic: &str,
) -> Option<soroban_sdk::Map<Symbol, Val>> {
    for (name, data) in events_emitted(env, token).iter() {
        if name == Symbol::new(env, topic) {
            return Some(soroban_sdk::Map::try_from_val(env, &data).unwrap());
        }
    }
    None
}

/// The reference's `TERMS` fixture: name, uri, hash.
fn set_initial_terms(env: &TestEnv) -> (String, String) {
    let name = String::from_str(&env.env, "Terms");
    let uri = String::from_str(&env.env, "https://example.com/doc1");
    env.token.set_terms(&env.owner, &name, &uri, &doc_hash(&env.env, 1));
    (name, uri)
}

#[test]
fn test_has_the_defined_terms() {
    let env = TestEnv::default();
    env.advance_time(1_700_000_000);
    let (name, uri) = set_initial_terms(&env);

    let terms = env.token.terms().expect("set");
    assert_eq!(terms.name, name);
    assert_eq!(terms.uri, uri);
    // The reference's `checkTerms` compares `result[1][2]` against the block
    // timestamp — the contract's own stamp, not a caller-supplied value.
    assert_eq!(terms.last_modified, env.env.ledger().timestamp());
}

#[test]
fn test_admin_can_update_terms() {
    let env = TestEnv::default();
    env.advance_time(1_700_000_000);
    let (name, _) = set_initial_terms(&env);

    let new_uri = String::from_str(&env.env, "https://example.com/doc2");
    let new_hash = doc_hash(&env.env, 2);
    env.token.set_terms_document(&env.owner, &new_hash, &new_uri);

    // Events first — a getter in between would clear them.
    //
    // The JS asserts the event *and its arguments*; so does this. **Both** must
    // fire: the reference's `_setTermsDocument` emits the full `Terms`, and the
    // ERC-7551 overload emits its own two-field one on top. Emitting only the
    // second would be a defect, and asserting only that they fire would not
    // catch a wrong payload.
    let erc7551 = payload_of(&env.env, &env.token_address, "terms_document")
        .expect("the ERC-7551 event must fire");
    assert_eq!(
        String::try_from_val(&env.env, &erc7551.get(Symbol::new(&env.env, "uri")).unwrap())
            .unwrap(),
        new_uri
    );
    assert_eq!(
        soroban_sdk::BytesN::<32>::try_from_val(
            &env.env,
            &erc7551.get(Symbol::new(&env.env, "hash")).unwrap()
        )
        .unwrap(),
        new_hash
    );

    let canonical = payload_of(&env.env, &env.token_address, "terms").expect(
        "the canonical Terms event must fire too — an indexer following it must not \
                 miss an ERC-7551 update",
    );
    // And it carries the *preserved* name, which is the field the ERC-7551
    // event cannot supply and the whole reason both are emitted.
    assert_eq!(
        String::try_from_val(&env.env, &canonical.get(Symbol::new(&env.env, "name")).unwrap())
            .unwrap(),
        name
    );
    assert_eq!(
        String::try_from_val(&env.env, &canonical.get(Symbol::new(&env.env, "uri")).unwrap())
            .unwrap(),
        new_uri
    );

    let terms = env.token.terms().expect("set");
    // The ERC-7551 overload carries no name, so the existing one is kept.
    assert_eq!(terms.name, name);
    assert_eq!(terms.uri, new_uri);
    assert_eq!(terms.hash, new_hash);
    assert_eq!(env.token.terms_hash(), Some(new_hash));
}

// NM-22 (Nethermind AuditAgent v3.3.0-rc2): the ERC-7551
// `setTerms(bytes32,string)` overload carries no document name, so it must
// leave the existing one alone.
#[test]
fn test_erc7551_set_terms_preserves_document_name() {
    let env = TestEnv::default();
    env.advance_time(1_700_000_000);
    let (name, uri) = set_initial_terms(&env);

    let new_uri = String::from_str(&env.env, "https://example.com/doc3");
    let new_hash = doc_hash(&env.env, 3);

    // Arrange: the token is deployed with a named terms document.
    let before = env.token.terms().expect("set");
    assert_eq!(before.name, name);
    assert_eq!(before.uri, uri);

    // Act: update through the ERC-7551 overload.
    env.token.set_terms_document(&env.owner, &new_hash, &new_uri);

    // Assert: uri and hash updated, name untouched.
    let terms = env.token.terms().expect("set");
    assert_eq!(terms.name, name);
    assert_eq!(terms.uri, new_uri);
    assert_eq!(terms.hash, new_hash);
    assert_eq!(env.token.terms_hash(), Some(new_hash));
}

#[test]
fn test_cannot_non_admin_update_terms() {
    let env = TestEnv::builder().with_role_provider().build();
    env.advance_time(1_700_000_000);
    env.grant_role(&env.owner, roles::EXTRA_INFORMATION);
    set_initial_terms(&env);
    let stranger = Address::generate(&env.env);

    assert_err!(
        env.token.try_set_terms_document(
            &stranger,
            &doc_hash(&env.env, 9),
            &String::from_str(&env.env, "https://example.com/evil")
        ),
        Error::Unauthorised
    );
}

#[test]
fn test_admin_can_update_metadata() {
    let env = TestEnv::default();
    let new_metadata = String::from_str(&env.env, "https://example.com/metadata2");

    env.token.set_meta_data(&env.owner, &new_metadata);

    // Events first — the getter below would clear them.
    // The JS asserts `.to.emit(this.cmtat, 'MetaData').withArgs(NEW_METADATA)`;
    // this is the repository's assertion on `events::MetaData`.
    let payload =
        payload_of(&env.env, &env.token_address, "meta_data").expect("MetaData must fire");
    assert_eq!(
        String::try_from_val(&env.env, &payload.get(Symbol::new(&env.env, "meta_data")).unwrap())
            .unwrap(),
        new_metadata,
        "MetaData must carry the value that was set"
    );

    assert_eq!(env.token.meta_data(), new_metadata);
}

#[test]
fn test_cannot_non_admin_update_metadata() {
    let env = TestEnv::builder().with_role_provider().build();
    let stranger = Address::generate(&env.env);
    let new_metadata = String::from_str(&env.env, "https://example.com/metadata2");

    assert_err!(env.token.try_set_meta_data(&stranger, &new_metadata), Error::Unauthorised);

    // The reference asserts the field is still the empty default afterwards.
    assert_eq!(env.token.meta_data(), String::from_str(&env.env, ""));
}

// ---------------------------------------------------------------------------
// Beyond the reference suite
// ---------------------------------------------------------------------------

// No reference counterpart: there `terms()` is a struct that always exists, so
// there is no "terms not set" state for the overload to meet. Ours is an
// `Option`, which creates one — and the only alternatives are rejecting or
// writing an empty name, the second being exactly what NM-22 exists to
// prevent.
#[test]
fn set_terms_document_rejects_when_no_terms_exist() {
    let env = TestEnv::default();
    assert_eq!(env.token.terms(), None);

    assert_err!(
        env.token.try_set_terms_document(
            &env.owner,
            &doc_hash(&env.env, 1),
            &String::from_str(&env.env, "https://example.com/doc1")
        ),
        Error::TermsNotSet
    );
}

#[test]
fn terms_hash_is_absent_before_terms_are_set() {
    let env = TestEnv::default();
    assert_eq!(env.token.terms_hash(), None);
}

// `terms_hash` is an accessor over `terms().hash`, not separate state — so no
// sequence of operations can make the two disagree. Pinned because the cheap
// wrong implementation is a second stored field.
#[test]
fn terms_hash_always_agrees_with_terms() {
    let env = TestEnv::default();
    env.advance_time(1_700_000_000);
    set_initial_terms(&env);
    assert_eq!(env.token.terms_hash(), Some(env.token.terms().expect("set").hash));

    env.token.set_terms_document(
        &env.owner,
        &doc_hash(&env.env, 7),
        &String::from_str(&env.env, "https://example.com/doc7"),
    );
    assert_eq!(env.token.terms_hash(), Some(env.token.terms().expect("set").hash));

    // …including after the *three*-argument setter, which is a different
    // module in the reference and the place a duplicated field would drift.
    env.token.set_terms(
        &env.owner,
        &String::from_str(&env.env, "Replaced"),
        &String::from_str(&env.env, "https://example.com/doc8"),
        &doc_hash(&env.env, 8),
    );
    assert_eq!(env.token.terms_hash(), Some(env.token.terms().expect("set").hash));
}

#[test]
fn set_terms_document_restamps_last_modified() {
    let env = TestEnv::default();
    env.advance_time(1_700_000_000);
    set_initial_terms(&env);
    let first = env.token.terms().expect("set").last_modified;

    env.advance_time(500);
    env.token.set_terms_document(
        &env.owner,
        &doc_hash(&env.env, 2),
        &String::from_str(&env.env, "https://example.com/doc2"),
    );

    assert_eq!(env.token.terms().expect("set").last_modified, first + 500);
}

// `meta_data` and `information` are distinct state — two interfaces and two
// ERC-7201 slots in the reference too. Writing one must not disturb the other,
// which is the only on-chain half of a distinction the rest of which lives in
// the entry points' documentation.
#[test]
fn meta_data_and_information_are_independent() {
    let env = TestEnv::default();
    let meta = String::from_str(&env.env, "https://example.com/metadata");
    let info = String::from_str(&env.env, "A description of the token");

    env.token.set_meta_data(&env.owner, &meta);
    env.token.set_information(&env.owner, &info);

    assert_eq!(env.token.meta_data(), meta);
    assert_eq!(env.token.information(), info);

    let meta2 = String::from_str(&env.env, "https://example.com/metadata2");
    env.token.set_meta_data(&env.owner, &meta2);
    assert_eq!(env.token.meta_data(), meta2);
    assert_eq!(env.token.information(), info);
}
