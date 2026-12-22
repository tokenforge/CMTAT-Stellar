//! Ported from `CMTA/CMTAT` `test/common/DocumentModule/DocumentModuleCommon.js`
//! and `test/common/DocumentModule/DocumentModuleSetDocumentEngineCommon.js` at
//! **v3.3.0-rc3**, commit `658672f1` (2026-07-31).
//!
//! 31 tests, 4 of them skipped; see `docs/reference-tests.md`.
//!
//! # Driven through the token, as the reference drives it
//!
//! Every test in the source calls `this.cmtat.setDocument(…)` — the **token** —
//! not a registry. Here the registry is a separate deployable and the
//! token forwards to it (`cmtat-token/src/documents.rs`), which is CMTA's own
//! external-engine shape, so porting faithfully means driving the token and
//! letting the forwarding carry the call. That also makes this suite the only
//! place the two halves are proven to agree; the registry's own mechanics live
//! in `document-registry/src/test.rs`.
//!
//! The reference's `beforeEach` picks `DOCUMENT_ENGINE_ROLE` when the contract
//! exposes `documentEngine()` and `DOCUMENT_ROLE` otherwise. We have one role
//! for both halves — `roles::DOCUMENT` — so the distinction has no counterpart
//! and the ported tests use it throughout.

use soroban_sdk::testutils::{Address as _, Events as _};
use soroban_sdk::{Address, BytesN, Env, Map, String, Symbol, TryFromVal, Val};

use cmtat_token::Error;

use cmtat_types::roles;

use crate::assert_err;
use crate::common::{attach_registry, doc_hash, doc_name, last_event, topic_symbol, TestEnv};

/// True if `addr` published a document event named `topic` carrying `name`,
/// `uri` and `hash`.
///
/// Filtering **by address** is the whole point: the dual-emission property is
/// that the same event appears on the token's address *and* the registry's, so
/// an assertion blind to the emitter cannot see it. The shared `last_event`
/// helper drops the address, hence this one.
fn emitted_document_event(
    env: &Env,
    addr: &Address,
    topic: &str,
    name: &BytesN<32>,
    uri: &String,
    hash: &BytesN<32>,
) -> bool {
    use soroban_sdk::{xdr, Map};
    let events = env.events().all();
    for event in events.filter_by_contract(addr).events().iter() {
        let xdr::ContractEventBody::V0(body) = &event.body;
        let mut topics = soroban_sdk::Vec::<Val>::new(env);
        for t in body.topics.iter() {
            topics.push_back(Val::try_from_val(env, t).unwrap());
        }
        if topics.len() < 2 || topic_symbol(env, &topics, 0) != Symbol::new(env, topic) {
            continue;
        }
        if BytesN::<32>::try_from_val(env, &topics.get(1).unwrap()).unwrap() != *name {
            continue;
        }
        let data = Val::try_from_val(env, &body.data).unwrap();
        let map = Map::<Symbol, Val>::try_from_val(env, &data).unwrap();
        let got_uri =
            String::try_from_val(env, &map.get(Symbol::new(env, "uri")).unwrap()).unwrap();
        let got_hash =
            BytesN::<32>::try_from_val(env, &map.get(Symbol::new(env, "hash")).unwrap()).unwrap();
        if got_uri == *uri && got_hash == *hash {
            return true;
        }
    }
    false
}

// `testCanReturnTheRightAddressIfSet` — the reference skips itself unless the
// engine was wired at deployment; ours is wired by `attach_registry`, so it
// ports as a real assertion rather than a skip.
#[test]
fn test_can_return_the_right_address_if_set() {
    let env = TestEnv::default();
    let registry = attach_registry(&env);
    assert_eq!(env.token.document_registry(), Some(registry.address));
}

#[test]
fn test_can_set_and_get_a_document() {
    let env = TestEnv::default();
    // The reference asserts `lastModified > 0`, which holds trivially on the
    // EVM because `block.timestamp` is never zero. Soroban's test ledger
    // starts at 0, so the clock is advanced to keep the assertion meaning what
    // it means — that the contract stamped the document — rather than
    // weakening it to `>= 0`, which would assert nothing.
    env.advance_time(1_700_000_000);
    attach_registry(&env);
    let name = doc_name(&env.env, "doc1");
    let uri = String::from_str(&env.env, "https://github.com/CMTA/CMTAT");
    let hash = doc_hash(&env.env, 1);

    env.token.set_document(&env.owner, &name, &uri, &hash);

    let doc = env.token.get_document(&name).expect("registered");
    assert_eq!(doc.uri, uri);
    assert_eq!(doc.hash, hash);
    assert!(doc.last_modified > 0);
}

#[test]
fn test_cannot_set_document_by_non_document_role() {
    let env = TestEnv::builder().with_role_provider().build();
    attach_registry(&env);
    let stranger = Address::generate(&env.env);
    let name = doc_name(&env.env, "doc1");
    let uri = String::from_str(&env.env, "https://github.com/CMTA/CMTAT");

    assert_err!(
        env.token.try_set_document(&stranger, &name, &uri, &doc_hash(&env.env, 1)),
        Error::Unauthorised
    );
}

#[test]
fn test_can_update_a_document() {
    let env = TestEnv::default();
    env.advance_time(1_700_000_000); // see `test_can_set_and_get_a_document`
    attach_registry(&env);
    let name = doc_name(&env.env, "doc1");
    let uri1 = String::from_str(&env.env, "https://github.com/CMTA/CMTAT");
    let uri2 = String::from_str(&env.env, "https://github.com/CMTA/CMTAT/V2");

    env.token.set_document(&env.owner, &name, &uri1, &doc_hash(&env.env, 1));
    env.token.set_document(&env.owner, &name, &uri2, &doc_hash(&env.env, 2));

    let doc = env.token.get_document(&name).expect("registered");
    assert_eq!(doc.uri, uri2);
    assert_eq!(doc.hash, doc_hash(&env.env, 2));
    assert!(doc.last_modified > 0);
}

// The dual-emission property. `testSetDocumentEmitsDocumentUpdated` asserts on
// the **token's** address — "on the DocumentEngine variant the token re-emits
// the event on its own address" — which is exactly what `documents.rs` does
// and why the token forwards the ERC-1643 surface rather than leaving it to the
// registry.
#[test]
fn test_set_document_emits_document_updated() {
    let env = TestEnv::default();
    let registry = attach_registry(&env);
    let name = doc_name(&env.env, "doc1");
    let uri = String::from_str(&env.env, "https://github.com/CMTA/CMTAT");
    let hash = doc_hash(&env.env, 1);

    env.token.set_document(&env.owner, &name, &uri, &hash);

    assert!(
        emitted_document_event(
            &env.env,
            &env.token_address,
            "document_updated",
            &name,
            &uri,
            &hash
        ),
        "the token must re-emit DocumentUpdated on its own address"
    );

    // And the registry emits its own, on its address. Both are intended —
    // `documents.rs` quotes the reference's reasoning.
    assert!(
        emitted_document_event(&env.env, &registry.address, "document_updated", &name, &uri, &hash),
        "the registry must emit on its own address too"
    );
}

#[test]
fn test_remove_document_emits_document_removed() {
    let env = TestEnv::default();
    attach_registry(&env);
    let name = doc_name(&env.env, "doc1");
    let uri = String::from_str(&env.env, "https://github.com/CMTA/CMTAT");
    let hash = doc_hash(&env.env, 1);
    env.token.set_document(&env.owner, &name, &uri, &hash);

    env.token.remove_document(&env.owner, &name);

    // The payload is the point: an indexer told only *that* a document went
    // cannot record *which*.
    assert!(
        emitted_document_event(
            &env.env,
            &env.token_address,
            "document_removed",
            &name,
            &uri,
            &hash
        ),
        "DocumentRemoved must carry the removed uri and hash"
    );
}

#[test]
fn test_cannot_set_document_with_zero_name() {
    let env = TestEnv::default();
    attach_registry(&env);
    let zero = BytesN::from_array(&env.env, &[0u8; 32]);
    let uri = String::from_str(&env.env, "https://github.com/CMTA/CMTAT");

    // Asserts the *specific* registry error, not merely that something failed.
    //
    // `is_err()` would prove nothing: it passes for an unauthorised caller, an
    // unbound registry or a full one. Worse, it passes through an error-code
    // collision — a registry error numbered 300 would be the token's
    // `InsufficientBalance` — which is exactly what a weak assertion
    // hides. The registry occupies a disjoint band and the code is checked by
    // value.
    let result = env.token.try_set_document(&env.owner, &zero, &uri, &doc_hash(&env.env, 1));
    assert_eq!(
        result,
        Err(Err(soroban_sdk::InvokeError::Contract(
            document_registry::Error::InvalidDocumentName as u32
        ))),
        "the all-zero name must be rejected under the registry's own error code"
    );
}

#[test]
fn test_cannot_remove_missing_document() {
    let env = TestEnv::default();
    attach_registry(&env);
    assert_err!(
        env.token.try_remove_document(&env.owner, &doc_name(&env.env, "unknown")),
        Error::DocumentNotFound
    );
}

// `testCanGetNullValueIfNoDocument` — the load-bearing one. OpenZeppelin's
// `doc_manager` panics here; `draft-IERC1643.sol` requires empty values and no
// revert, and this is where our `Option` encoding of that is pinned.
#[test]
fn test_can_get_null_value_if_no_document() {
    let env = TestEnv::default();
    attach_registry(&env);
    assert_eq!(env.token.get_document(&doc_name(&env.env, "doc1")), None);
}

#[test]
fn test_can_remove_a_document() {
    let env = TestEnv::default();
    attach_registry(&env);
    let name = doc_name(&env.env, "doc1");
    let uri = String::from_str(&env.env, "https://github.com/CMTA/CMTAT");
    env.token.set_document(&env.owner, &name, &uri, &doc_hash(&env.env, 1));

    env.token.remove_document(&env.owner, &name);

    assert_eq!(env.token.get_document(&name), None);
}

#[test]
fn test_cannot_remove_document_by_non_document_role() {
    let env = TestEnv::builder().with_role_provider().build();
    attach_registry(&env);
    let name = doc_name(&env.env, "doc1");
    let uri = String::from_str(&env.env, "https://github.com/CMTA/CMTAT");
    env.token.set_document(&env.owner, &name, &uri, &doc_hash(&env.env, 1));
    let stranger = Address::generate(&env.env);

    assert_err!(env.token.try_remove_document(&stranger, &name), Error::Unauthorised);
}

#[test]
fn test_can_return_all_document_names() {
    let env = TestEnv::default();
    attach_registry(&env);
    let name1 = doc_name(&env.env, "doc1");
    let name2 = doc_name(&env.env, "doc2");
    let uri1 = String::from_str(&env.env, "https://github.com/CMTA/CMTAT");
    let uri2 = String::from_str(&env.env, "https://github.com/CMTA/CMTAT/V2");

    env.token.set_document(&env.owner, &name1, &uri1, &doc_hash(&env.env, 1));
    env.token.set_document(&env.owner, &name2, &uri2, &doc_hash(&env.env, 2));

    let names = env.token.all_documents();
    assert_eq!(names.len(), 2);
    assert!(names.contains(name1));
    assert!(names.contains(name2));
}

#[test]
fn test_can_remove_document_and_compact_array_when_not_last() {
    let env = TestEnv::default();
    env.advance_time(1_700_000_000); // see `test_can_set_and_get_a_document`
    attach_registry(&env);
    let name1 = doc_name(&env.env, "doc1");
    let name2 = doc_name(&env.env, "doc2");
    let uri1 = String::from_str(&env.env, "https://github.com/CMTA/CMTAT");
    let uri2 = String::from_str(&env.env, "https://github.com/CMTA/CMTAT/V2");
    env.token.set_document(&env.owner, &name1, &uri1, &doc_hash(&env.env, 1));
    env.token.set_document(&env.owner, &name2, &uri2, &doc_hash(&env.env, 2));

    // Remove the first inserted document to execute the swap path.
    env.token.remove_document(&env.owner, &name1);

    let names = env.token.all_documents();
    assert_eq!(names.len(), 1);
    assert_eq!(names.get(0).expect("one name"), name2);

    assert_eq!(env.token.get_document(&name1), None);
    let remaining = env.token.get_document(&name2).expect("kept");
    assert_eq!(remaining.uri, uri2);
    assert_eq!(remaining.hash, doc_hash(&env.env, 2));
    assert!(remaining.last_modified > 0);
}

// `setDocumentEngine` rejects a same-value set in the reference
// (`CMTAT_DocumentEngineModule_SameValue`), and `set_document_registry` does
// the same. Without this test, removing the guard keeps the suite green.
//
// The harm is not the redundant write but the event — `DocumentRegistrySet` is
// how an indexer learns the document source changed, and re-emitting it for a
// set that changed nothing reports a change that did not happen.
#[test]
fn test_cannot_be_set_by_admin_with_the_same_value() {
    let env = TestEnv::default();
    let registry = attach_registry(&env);

    assert_err!(
        env.token.try_set_document_registry(&env.owner, &Some(registry.address.clone())),
        Error::DocumentRegistryUnchanged
    );

    // And `None` -> `None` is the same no-op, which is the case a guard
    // written as an address comparison alone would miss.
    env.token.set_document_registry(&env.owner, &None);
    assert_err!(
        env.token.try_set_document_registry(&env.owner, &None),
        Error::DocumentRegistryUnchanged
    );

    // A genuine change is still permitted afterwards.
    env.token.set_document_registry(&env.owner, &Some(registry.address));
}

// `testCanBeSetByAdmin` — the reference asserts a `DocumentEngine` event
// carrying the new engine address; our counterpart is `DocumentRegistrySet`,
// which additionally carries the caller (see `events.rs`'s doc comment on why
// ours does and the reference's does not).
#[test]
fn test_can_be_set_by_admin() {
    let env = TestEnv::default();
    let registry_owner = Address::generate(&env.env);
    let registry_address = env.env.register(
        document_registry::DocumentRegistryContract,
        (registry_owner, Option::<Address>::None),
    );

    env.token.set_document_registry(&env.owner, &Some(registry_address.clone()));

    let (topics, data) = last_event(&env.env);
    assert_eq!(topic_symbol(&env.env, &topics, 0), Symbol::new(&env.env, "document_registry_set"));
    assert_eq!(Address::try_from_val(&env.env, &topics.get(1).unwrap()).unwrap(), env.owner);
    let map = Map::<Symbol, Val>::try_from_val(&env.env, &data).unwrap();
    assert_eq!(
        Option::<Address>::try_from_val(
            &env.env,
            &map.get(Symbol::new(&env.env, "registry")).unwrap()
        )
        .unwrap(),
        Some(registry_address)
    );
}

// `testCannotBeSetByNonAdmin` — the reference gates `setDocumentEngine` on
// `DOCUMENT_ENGINE_ROLE`; ours gates `set_document_registry` on `ADMIN`
// (`documents.rs`'s doc comment on why it is separated from `DOCUMENT`).
// `env.outsider` holds neither.
#[test]
fn test_cannot_be_set_by_non_admin() {
    let env = TestEnv::default();
    let registry_owner = Address::generate(&env.env);
    let registry_address = env.env.register(
        document_registry::DocumentRegistryContract,
        (registry_owner, Option::<Address>::None),
    );

    assert_err!(
        env.token.try_set_document_registry(&env.outsider, &Some(registry_address)),
        Error::Unauthorised
    );
}

// `testTokenReEmitsStandardDocumentEvents` — setting and removing a document
// through the token publishes ERC-1643's events on the token's own address.
#[test]
fn test_token_re_emits_standard_document_events() {
    let env = TestEnv::default();
    attach_registry(&env);
    let name = doc_name(&env.env, "doc1");
    let uri = String::from_str(&env.env, "https://github.com/CMTA/CMTAT");
    let hash = doc_hash(&env.env, 1);

    env.token.set_document(&env.owner, &name, &uri, &hash);
    assert!(
        emitted_document_event(
            &env.env,
            &env.token_address,
            "document_updated",
            &name,
            &uri,
            &hash
        ),
        "the token must emit DocumentUpdated on its own address"
    );

    env.token.remove_document(&env.owner, &name);
    assert!(
        emitted_document_event(
            &env.env,
            &env.token_address,
            "document_removed",
            &name,
            &uri,
            &hash
        ),
        "the token must emit DocumentRemoved on its own address"
    );
}

// Skipped from `DocumentModuleSetDocumentEngineCommon.js`:
//
// - `testCanInitializeWithDocumentEngine`, `testCanInitializeWithoutDocumentEngine`,
//   `testCannotInitializeTwice` — proxy-initialiser tests. The reference deploys
//   `CMTATDocumentEngineModuleMock` behind an upgradeable proxy and exercises
//   `initialize(...)` directly, including calling it a second time to prove
//   `InvalidInitialization` fires. A Soroban contract is constructed once at
//   deployment (`__constructor`), so there is no separate `initialize` entry
//   point to call once, twice, or with/without an engine.
// - `testAdvertisesERC1643Interface` — asserts `supportsInterface` for
//   `IERC1643_INTERFACEID`/`IERC165_INTERFACEID`. Soroban has no interface
//   introspection, so there is no counterpart call.
#[test]
#[ignore = "platform: Soroban constructs a contract once, at deploy; there is no proxy initializer to call"]
fn test_can_initialize_with_document_engine() {
    todo!()
}

#[test]
#[ignore = "platform: Soroban constructs a contract once, at deploy; there is no proxy initializer to call"]
fn test_can_initialize_without_document_engine() {
    todo!()
}

#[test]
#[ignore = "platform: Soroban constructs a contract once, at deploy; there is no proxy initializer to call twice"]
fn test_cannot_initialize_twice() {
    todo!()
}

#[test]
#[ignore = "platform: no ERC-165 interface introspection on Soroban"]
fn test_advertises_erc1643_interface() {
    todo!()
}

#[test]
fn the_recovery_pair_is_reachable_from_the_token() {
    let env = TestEnv::default();
    attach_registry(&env);
    for (label, byte) in [("doc1", 1u8), ("doc2", 2)] {
        env.token.set_document(
            &env.owner,
            &doc_name(&env.env, label),
            &String::from_str(&env.env, "u"),
            &doc_hash(&env.env, byte),
        );
    }

    assert_eq!(env.token.document_count(), 2);
    let listed = env.token.all_documents();
    for index in 0..env.token.document_count() {
        assert!(listed.contains(env.token.document_name_at(&index).expect("in range")));
    }
    assert_eq!(env.token.document_name_at(&2), None);
}

#[test]
fn the_recovery_pair_is_inert_on_an_unattached_token() {
    let env = TestEnv::default();
    assert_eq!(env.token.document_count(), 0);
    assert_eq!(env.token.document_name_at(&0), None);
}

// ---------------------------------------------------------------------------
// Positive gate tests — a caller holding exactly one role
// ---------------------------------------------------------------------------
//
// **A rejection test cannot pin which role gates an operation.** It shows only
// that *some* check fired. Pinning a gate needs a caller who holds exactly the
// role under test and nothing else, in provider mode — because `ADMIN` is a
// fallback for every check and, with no provider, the owner passes
// everything.
//
// Without them, swapping `set_document_registry` from `ADMIN` to `PAUSER`, or
// the document writes from `DOCUMENT` to `ADMIN`, leaves every other test
// green.

#[test]
fn document_role_alone_can_write_through_the_token() {
    let env = TestEnv::builder().with_role_provider().build();
    let registry = attach_registry(&env);

    let filer = Address::generate(&env.env);
    env.grant_role(&filer, roles::DOCUMENT);
    // Standing in the registry too — the write path checks both (see the
    // module doc). Ownership is the registry's only authority here.
    registry.client.transfer_ownership(
        &env.owner,
        &filer,
        &(registry.client.env.ledger().sequence() + 1_000),
    );
    registry.client.accept_ownership(&filer);

    let name = doc_name(&env.env, "ar2026");
    let uri = String::from_str(&env.env, "https://example.com/ar2026.pdf");
    env.token.set_document(&filer, &name, &uri, &doc_hash(&env.env, 7));

    // Asserting the write *landed*, not merely that authorisation passed.
    let doc = env.token.get_document(&name).expect("written");
    assert_eq!(doc.uri, uri);
    assert_eq!(doc.hash, doc_hash(&env.env, 7));

    env.token.remove_document(&filer, &name);
    assert_eq!(env.token.get_document(&name), None);
}

#[test]
fn admin_alone_can_swap_the_registry() {
    let env = TestEnv::builder().with_role_provider().build();
    attach_registry(&env);

    let admin = Address::generate(&env.env);
    env.grant_role(&admin, roles::ADMIN);

    let other_owner = Address::generate(&env.env);
    let other = env.env.register(
        document_registry::DocumentRegistryContract,
        (other_owner, Option::<Address>::None),
    );
    env.token.set_document_registry(&admin, &Some(other.clone()));
    assert_eq!(env.token.document_registry(), Some(other));
}

// `PAUSER` is the swap named above, so it is the one worth naming: an
// unrelated role must not reach either gate.
#[test]
fn an_unrelated_role_reaches_neither_document_gate() {
    let env = TestEnv::builder().with_role_provider().build();
    let registry = attach_registry(&env);
    let pauser = Address::generate(&env.env);
    env.grant_role(&pauser, roles::PAUSER);

    assert_err!(
        env.token.try_set_document(
            &pauser,
            &doc_name(&env.env, "doc1"),
            &String::from_str(&env.env, "u"),
            &doc_hash(&env.env, 1)
        ),
        Error::Unauthorised
    );
    assert_err!(
        env.token.try_set_document_registry(&pauser, &Some(registry.address)),
        Error::Unauthorised
    );
}

// `DOCUMENT` must not reach the swap, and `ADMIN` reaching the write is not a
// gap but the admin's stated fallback — pinned so the asymmetry is deliberate rather
// than assumed.
#[test]
fn admin_reaches_the_write_gate_by_the_admin_fallback() {
    let env = TestEnv::builder().with_role_provider().build();
    let registry = attach_registry(&env);

    let admin = Address::generate(&env.env);
    env.grant_role(&admin, roles::ADMIN);
    registry.client.transfer_ownership(
        &env.owner,
        &admin,
        &(registry.client.env.ledger().sequence() + 1_000),
    );
    registry.client.accept_ownership(&admin);

    // Not granted DOCUMENT, yet passes the DOCUMENT gate: the admin holds
    // every role. This is the direction the `ADMIN` split does **not**
    // separate.
    env.token.set_document(
        &admin,
        &doc_name(&env.env, "doc1"),
        &String::from_str(&env.env, "u"),
        &doc_hash(&env.env, 1),
    );
    assert!(env.token.get_document(&doc_name(&env.env, "doc1")).is_some());
}

// The attack the `ADMIN` gate on `set_document_registry` prevents, and the
// reason it diverges from the reference.
//
// A compliance officer is granted `DOCUMENT` so they can file annual reports,
// and deliberately granted nothing on the registry. If swapping the registry
// were also `DOCUMENT`-gated, that separation would be worth nothing: they
// would point the token at a registry they own and have `get_document` serve
// their documents as the issuer's.
#[test]
fn the_document_role_cannot_swap_the_registry() {
    let env = TestEnv::builder().with_role_provider().build();
    attach_registry(&env);

    let officer = Address::generate(&env.env);
    env.grant_role(&officer, roles::DOCUMENT);

    // Filing additionally needs standing in the registry — that is the dual
    // check, covered by `token_role_alone_does_not_authorise_the_registry`
    // below. What this test pins is the *other* half: holding `DOCUMENT` must
    // not let them route around that requirement by swapping the registry for
    // one where they do have standing.
    let theirs = env.env.register(
        document_registry::DocumentRegistryContract,
        (officer.clone(), Option::<Address>::None),
    );
    assert_err!(env.token.try_set_document_registry(&officer, &Some(theirs)), Error::Unauthorised);
}

// The unattached-registry paths, including `DocumentRegistryNotSet`. The
// module documentation advertises this behaviour, so it is exercised here.
#[test]
fn an_unattached_token_reads_empty_and_rejects_writes() {
    let env = TestEnv::default();

    assert_eq!(env.token.document_registry(), None);
    assert_eq!(env.token.get_document(&doc_name(&env.env, "doc1")), None);
    assert_eq!(env.token.all_documents().len(), 0);

    assert_err!(
        env.token.try_set_document(
            &env.owner,
            &doc_name(&env.env, "doc1"),
            &String::from_str(&env.env, "u"),
            &doc_hash(&env.env, 1)
        ),
        Error::DocumentRegistryNotSet
    );
    assert_err!(
        env.token.try_remove_document(&env.owner, &doc_name(&env.env, "doc1")),
        Error::DocumentRegistryNotSet
    );
}

// Detaching is permitted and returns the token to the unattached state — the
// counterpart of the reference's "clearing to `address(0)`".
#[test]
fn the_registry_can_be_detached() {
    let env = TestEnv::default();
    let registry = attach_registry(&env);
    env.token.set_document(
        &env.owner,
        &doc_name(&env.env, "doc1"),
        &String::from_str(&env.env, "u"),
        &doc_hash(&env.env, 1),
    );

    env.token.set_document_registry(&env.owner, &None);

    assert_eq!(env.token.document_registry(), None);
    assert_eq!(env.token.get_document(&doc_name(&env.env, "doc1")), None);
    assert_err!(
        env.token.try_set_document(
            &env.owner,
            &doc_name(&env.env, "doc2"),
            &String::from_str(&env.env, "u"),
            &doc_hash(&env.env, 2)
        ),
        Error::DocumentRegistryNotSet
    );

    // The registry still holds the document — detaching the token does not
    // destroy the record, which is the property that makes the registry's
    // independent ownership worth having.
    assert!(registry.client.get_document(&doc_name(&env.env, "doc1")).is_some());
}

// The role is checked on *both* contracts, which the reference has no
// counterpart for — there the engine trusts its token. Not in the reference
// suite; kept here because it is the property most likely to surprise an
// operator and it belongs next to the ported tests that establish the shape.
#[test]
fn token_role_alone_does_not_authorise_the_registry() {
    let env = TestEnv::default();
    let owner = Address::generate(&env.env);
    let address = env.env.register(
        document_registry::DocumentRegistryContract,
        (owner.clone(), Option::<Address>::None),
    );
    env.token.set_document_registry(&env.owner, &Some(address));

    // The token's owner passes the token's own `DOCUMENT` check and is then
    // refused by the registry, which has never heard of them.
    // Asserts the **registry's** `Unauthorised` by code, not merely that
    // something failed. `is_err()` would also pass if the token's own gate
    // fired, which is the opposite of what this test is named for — and it is
    // the same weak pattern this file condemns above.
    assert_eq!(
        env.token.try_set_document(
            &env.owner,
            &doc_name(&env.env, "doc1"),
            &String::from_str(&env.env, "u"),
            &doc_hash(&env.env, 1),
        ),
        Err(Err(soroban_sdk::InvokeError::Contract(document_registry::Error::Unauthorised as u32))),
        "the registry must apply its own authority, not the token's"
    );
}
