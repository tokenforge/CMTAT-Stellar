//! Token attributes — spec §3.1.1 prose. **No spec item numbers.**
//!
//! The spec states these as a bulleted list rather than numbered
//! functionalities, so the tests carry an `attr_` prefix and name the
//! equivalency ID in the comment instead. `docs/conformance.md` tracks them in
//! its own table.
//!
//! > "The smart contract must include certain basic information on the tokens,
//! > namely: • Name • Ticker symbol (optional) • Token ID (ISIN or other
//! > identifier) (optional) • Reference to any legally required documentation
//! > about the distributed ledger or the smart contract, such as the
//! > tokenization terms, the terms of the instrument and other relevant
//! > documents (e.g. prospectus or key information document)."
//!
//! The debt attributes from the same section are covered in `debt.rs`.

#![allow(unused_imports)]

use soroban_sdk::{testutils::Address as _, Address, BytesN, String};

use cmtat_token::Document;

use crate::common::TestEnv;

/// "• Name". Mandatory (equivalency ID 1), and SEP-41 requires `name()`.
#[test]
fn attr_name_is_readable() {
    let env = TestEnv::builder().name("Test Security Token").build();
    assert_eq!(env.token.name(), String::from_str(&env.env, "Test Security Token"));
}

/// "• Ticker symbol (optional)". Optional in the criteria too (equivalency
/// ID 4), which add that an official CMTAT implementation SHOULD provide one;
/// SEP-41 requires `symbol()` regardless.
#[test]
fn attr_symbol_is_readable() {
    let env = TestEnv::builder().symbol("TST").build();
    assert_eq!(env.token.symbol(), String::from_str(&env.env, "TST"));
}

/// "• Token ID (ISIN or other identifier) (optional)" — equivalency ID 5.
/// Optional, but the criteria add "For CMTAT reference implementations,
/// `tokenId` and `version` SHOULD both be included." We include both.
#[test]
fn attr_token_id_is_readable() {
    let env = TestEnv::builder().token_id("CMTAT_ISIN").build();
    assert_eq!(env.token.token_id(), String::from_str(&env.env, "CMTAT_ISIN"));
}

/// "• Reference to any legally required documentation…" — equivalency ID 2,
/// mandatory. Stored as a document reference (name, URI, hash), the shape
/// ERC-1643 uses, so a reader can verify what they fetched. Unset until the
/// issuer sets it — `token_id` and `information` read as the empty string
/// when unset, but `terms` has no natural "empty" document, so it is
/// `Option<Document>` instead.
#[test]
fn attr_terms_is_readable() {
    let env = TestEnv::default();
    assert_eq!(env.token.terms(), None);

    let name = String::from_str(&env.env, "Tokenization Terms");
    let uri = String::from_str(&env.env, "https://example.com/terms");
    let hash = BytesN::from_array(&env.env, &[7u8; 32]);
    env.token.set_terms(&env.owner, &name, &uri, &hash);

    let stored = env.token.terms().unwrap();
    assert_eq!(stored.name, name);
    assert_eq!(stored.uri, uri);
    assert_eq!(stored.hash, hash);
    // Stamped by the contract, not supplied by the caller — the setter takes
    // no such argument, so this is the only value it could carry.
    assert_eq!(stored.last_modified, env.env.ledger().timestamp());
}

#[test]
fn attr_terms_can_be_updated_by_the_issuer() {
    let env = TestEnv::default();
    let uri1 = String::from_str(&env.env, "https://example.com/doc1");
    env.token.set_terms(
        &env.owner,
        &String::from_str(&env.env, "doc1"),
        &uri1,
        &BytesN::from_array(&env.env, &[1u8; 32]),
    );
    let first = env.token.terms().unwrap();
    assert_eq!(first.uri, uri1);

    // Move the clock so a re-stamped `last_modified` is distinguishable from
    // the first one, and the update is visible as an update.
    env.advance_time(3600);

    let uri2 = String::from_str(&env.env, "https://example.com/doc2");
    env.token.set_terms(
        &env.owner,
        &String::from_str(&env.env, "doc2"),
        &uri2,
        &BytesN::from_array(&env.env, &[2u8; 32]),
    );
    let second = env.token.terms().unwrap();
    assert_eq!(second.uri, uri2);
    assert!(second.last_modified > first.last_modified);
}

#[cfg(feature = "standard")]
/// **Not a spec attribute and not an equivalency ID.** `information` is a free
/// descriptive field on `ICMTATBase` with its own event; it is a
/// reference-derived extra, documented as a platform-specific addition per
/// `CONTRIBUTING.md`'s mapping rule.
#[test]
fn attr_information_is_readable() {
    let env = TestEnv::default();
    assert_eq!(env.token.information(), String::from_str(&env.env, ""));

    env.token.set_information(&env.owner, &String::from_str(&env.env, "CMTAT_info"));
    assert_eq!(env.token.information(), String::from_str(&env.env, "CMTAT_info"));
}
