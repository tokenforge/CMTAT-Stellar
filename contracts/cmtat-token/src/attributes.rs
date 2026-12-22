//! Token attributes — spec §3.1.1's unnumbered bullet list (name, ticker
//! symbol, token ID, terms), plus item 11's `decimals`, plus `information`, a
//! reference-derived extra with no spec item.
//!
//! # What lives here and what does not
//!
//! `decimals` has **no setter**: it is set at construction and irrevocable
//! (divergence D-10), and its getter belongs to the SEP-41 `decimals()`
//! trait member in `sep41.rs`, not here. `name` and `symbol` **do** get
//! setters, because the reference makes them mutable
//! (`TokenAttributeModule.setName`/`setSymbol`) — their getters are also
//! SEP-41 trait members and live in `sep41.rs`; only the setters are ours.
//!
//! `token_id`, `terms` and `information` have both their getters and setters
//! here: none of the three has a SEP-41 counterpart.
//!
//! # Role gating, taken from the reference rather than re-derived
//!
//! `TokenAttributeModule.sol`'s `setName`/`setSymbol` are `onlyTokenAttributeManager`,
//! which `0_CMTATBaseCore.sol` resolves to `onlyRole(DEFAULT_ADMIN_ROLE)` —
//! [`cmtat_types::roles::ADMIN`]. `ExtraInformationModule.sol`'s `setTokenId`,
//! `setTerms` and `setInformation` are all `onlyExtraInfoManager`, i.e.
//! `EXTRA_INFORMATION_ROLE` — [`cmtat_types::roles::EXTRA_INFORMATION`]. Two
//! different roles for what looks like one "attributes" surface; that split is
//! the reference's, not ours, and is preserved deliberately.
//!
//! None of these setters checks pause or deactivation, matching the
//! reference: their only modifier is the role check.

// `terms` is in every variant, though the reference's Light (`CMTATBaseCore`)
// does not inherit `ExtraInformationModule`: criterion 2 makes it mandatory
// (divergence D-67).
use soroban_sdk::{contractimpl, Address, BytesN, Env, String};

use cmtat_types::roles;

use crate::config::{require_string_len, Document, TokenAttributes};
use crate::errors::Error;
use crate::storage::{get_instance, set_instance, InstanceKey};
use crate::{auth, events, ttl, CmtatToken, CmtatTokenArgs, CmtatTokenClient};

fn attributes(e: &Env) -> Result<TokenAttributes, Error> {
    get_instance(e, &InstanceKey::Attributes).ok_or(Error::NotInitialised)
}

#[contractimpl]
impl CmtatToken {
    // -----------------------------------------------------------------------
    // Reads — public views, no auth
    // -----------------------------------------------------------------------

    // Equivalency ID 5 — optional in the criteria, but they add: "For CMTAT
    // reference implementations, `tokenId` and `version` SHOULD both be
    // included." We include both (`docs/open-questions.md` asks whether
    // this project counts as one).
    /// ISIN or other identifier. Spec §3.1.1. Empty string means unset.
    pub fn token_id(e: Env) -> String {
        ttl::extend_instance(&e);
        attributes(&e).map(|a| a.token_id).unwrap_or_else(|_| String::from_str(&e, ""))
    }

    // Equivalency ID 2, mandatory.
    /// The reference to legally required documentation. Spec §3.1.1. `None`
    /// if the issuer has not set it yet.
    pub fn terms(e: Env) -> Option<Document> {
        ttl::extend_instance(&e);
        get_instance(&e, &InstanceKey::Terms)
    }

    // Not a spec attribute and not an equivalency ID — a reference-derived
    // extra (`ICMTATBase.information`).
    /// Free descriptive field. Empty string means unset.
    #[cfg(feature = "standard")]
    pub fn information(e: Env) -> String {
        ttl::extend_instance(&e);
        get_instance(&e, &InstanceKey::Information).unwrap_or_else(|| String::from_str(&e, ""))
    }

    // -----------------------------------------------------------------------
    // Setters — role-gated
    // -----------------------------------------------------------------------

    // The reference's docstring warns the value "will be changed even if
    // the new value is the same as the current one" — i.e. a plain write,
    // not a change-detecting one.
    /// Set the token ID. Requires `EXTRA_INFORMATION_ROLE`. Always
    /// overwrites and emits its event, even if unchanged.
    pub fn set_token_id(e: Env, caller: Address, token_id: String) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &caller, roles::EXTRA_INFORMATION)?;
        require_string_len(&token_id)?;

        let mut attrs = attributes(&e)?;
        attrs.token_id = token_id.clone();
        set_instance(&e, &InstanceKey::Attributes, &attrs);

        events::TokenId { token_id }.publish(&e);
        Ok(())
    }

    // Loose args rather than a [`Document`] deliberately: accepting a whole
    // `Document` would put `last_modified` in the signature as a field that
    // is silently overwritten, which an issuer could reasonably read as a
    // way to backdate a change to a security's terms. The reference draws
    // the same line with two types — `IERC1643CMTAT.DocumentInfo` in,
    // `IERC1643.Document` stored — and OpenZeppelin's `doc_manager` draws it
    // with loose arguments, as here.
    /// Set the terms document. Requires `EXTRA_INFORMATION_ROLE`. Takes
    /// `name`, `uri`, `hash`; `last_modified` is stamped by the contract,
    /// not caller-supplied.
    pub fn set_terms(
        e: Env,
        caller: Address,
        name: String,
        uri: String,
        hash: BytesN<32>,
    ) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &caller, roles::EXTRA_INFORMATION)?;
        require_string_len(&name)?;
        require_string_len(&uri)?;

        let last_modified = e.ledger().timestamp();
        let terms = Document { name, uri, hash, last_modified };
        set_instance(&e, &InstanceKey::Terms, &terms);

        events::Terms { name: terms.name, uri: terms.uri, hash: terms.hash, last_modified }
            .publish(&e);
        Ok(())
    }

    // `EXTRA_INFORMATION_ROLE` in the reference.
    /// Set the free descriptive `information` field.
    #[cfg(feature = "standard")]
    pub fn set_information(e: Env, caller: Address, information: String) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &caller, roles::EXTRA_INFORMATION)?;
        require_string_len(&information)?;

        set_instance(&e, &InstanceKey::Information, &information);

        events::Information { information }.publish(&e);
        Ok(())
    }

    // The role split from the three setters above is covered in the module
    // doc comment ("Role gating, taken from the reference rather than
    // re-derived").
    //
    // The reference's `setName` docstring warns that renaming does not
    // refresh a cached EIP-712 domain separator used by ERC-2612 `permit`.
    // That hazard is EVM-specific — Soroban authorisation is native and has
    // no signature-domain cache — so there is nothing to port; noted here so
    // the omission is legible as a choice rather than an oversight.
    /// Set the token name. Requires `ADMIN` role — note this is a
    /// **different** role from `set_token_id`/`set_terms`/`set_information`.
    pub fn set_name(e: Env, caller: Address, name: String) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &caller, roles::ADMIN)?;
        require_string_len(&name)?;

        let mut attrs = attributes(&e)?;
        attrs.name = name.clone();
        set_instance(&e, &InstanceKey::Attributes, &attrs);

        events::Name { name }.publish(&e);
        Ok(())
    }

    // `DEFAULT_ADMIN_ROLE` in the reference.
    /// Set the token symbol. Same role requirement as [`Self::set_name`].
    pub fn set_symbol(e: Env, caller: Address, symbol: String) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &caller, roles::ADMIN)?;
        require_string_len(&symbol)?;

        let mut attrs = attributes(&e)?;
        attrs.symbol = symbol.clone();
        set_instance(&e, &InstanceKey::Attributes, &attrs);

        events::Symbol { symbol }.publish(&e);
        Ok(())
    }

    // -----------------------------------------------------------------------
    // ERC-7551 — `ERC7551Module.sol`
    // -----------------------------------------------------------------------
    //
    // Three of the four members of `IERC7551Document`; the fourth,
    // `setTerms(name, uri, hash)`, is `set_terms` above and belongs to a
    // different Solidity module (`ExtraInformationModule`). No spec item
    // covers any of them.
    //
    // They live in this file because two of them read and write
    // `InstanceKey::Terms`, and the whole point of
    // `set_terms_document` is that it must agree with `set_terms` about the
    // document's `name`. One file owning that key is what keeps the two in
    // step.

    /// Hash of the terms document, or `None` if no terms are set.
    ///
    /// The same value [`Self::terms`] returns in its `hash` field — this is an
    /// accessor, not separate state, so the two can never disagree.
    #[cfg(feature = "standard")]
    pub fn terms_hash(e: Env) -> Option<BytesN<32>> {
        ttl::extend_instance(&e);
        get_instance::<Document>(&e, &InstanceKey::Terms).map(|d| d.hash)
    }

    // Genuinely distinct state from `information`, in the reference too: it
    // keeps `_metadata` in `ERC7551Module`'s own ERC-7201 slot, separate from
    // `ICMTATBase.information`. The `///` below has to carry the distinction
    // because nothing on-chain can enforce it and an issuer who conflates the
    // two will populate the wrong one.
    /// Pointer to off-chain metadata for this token — a URL or reference hash.
    /// Empty string means unset.
    ///
    /// Not [`Self::information`], which is a free description **of the token**.
    /// This field points **at a document**.
    #[cfg(feature = "standard")]
    pub fn meta_data(e: Env) -> String {
        ttl::extend_instance(&e);
        get_instance(&e, &InstanceKey::MetaData).unwrap_or_else(|| String::from_str(&e, ""))
    }

    /// Set the off-chain metadata pointer. `EXTRA_INFORMATION_ROLE`.
    ///
    /// Not [`Self::set_information`], which sets a free description **of the
    /// token**. This sets a pointer **at a document**.
    #[cfg(feature = "standard")]
    pub fn set_meta_data(e: Env, caller: Address, meta_data: String) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &caller, roles::EXTRA_INFORMATION)?;
        require_string_len(&meta_data)?;

        set_instance(&e, &InstanceKey::MetaData, &meta_data);

        events::MetaData { meta_data }.publish(&e);
        Ok(())
    }

    // The ERC-7551 `setTerms(bytes32 hash_, string calldata uri_)` overload.
    // Soroban has no overloading, so it needs its own name; this is the
    // reference's own internal name for the operation
    // (`ERC7551Module.setTerms` calls `_setTermsDocument(hash_, uri_)`), which
    // makes the mapping legible to an assessor without a gloss. Divergence in
    // name only — recorded because a reviewer diffing the two interfaces will
    // otherwise read it as a missing function.
    //
    // **Preserving the name is the whole point**, and it is what the
    // reference does (NM-22, a Nethermind AuditAgent finding; CMTAT's
    // `doc/security/tools/nethermind-audit-agent/v3.3.0-rc2/audit_agent_report_v3.3.0-rc2-feedback.md`).
    // Its comment:
    // "The ERC-7551 signature carries no document name, so only the document
    // (uri + hash) is updated. Forwarding an empty name through `_setTerms`
    // would silently erase a name set through the {ICMTATBase-setTerms}
    // overload."
    //
    // Rejecting when no terms exist follows from the same reasoning rather
    // than being a separate choice: with nothing to preserve, the only
    // alternative is writing an empty name. An issuer sets terms through
    // `set_terms` first.
    //
    // ⚠ **That does not make an empty name unreachable.** `set_terms` checks
    // only the maximum length, so `set_terms(caller, "", uri, hash)` stores an
    // empty name and this function then faithfully preserves it. The guard tests whether the *key* exists, not
    // whether the name is present. The reference has no such validation
    // either, so the behaviour matches it.
    /// Update the terms document's `uri` and `hash`, **keeping its existing
    /// name**. `EXTRA_INFORMATION_ROLE`.
    ///
    /// Rejects when no terms have been set — use [`Self::set_terms`], which
    /// takes the name.
    #[cfg(feature = "standard")]
    pub fn set_terms_document(
        e: Env,
        caller: Address,
        hash: BytesN<32>,
        uri: String,
    ) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &caller, roles::EXTRA_INFORMATION)?;
        require_string_len(&uri)?;

        let existing =
            get_instance::<Document>(&e, &InstanceKey::Terms).ok_or(Error::TermsNotSet)?;
        let last_modified = e.ledger().timestamp();
        let terms = Document { name: existing.name, uri, hash, last_modified };
        set_instance(&e, &InstanceKey::Terms, &terms);

        // **Both events, because the reference emits both.**
        // `_setTermsDocument` ends with `emit Terms($._terms)` — the full
        // post-state, name included — and `ERC7551Module.setTerms` then emits
        // the two-field ERC-7551 `Terms(hash_, uri_)` on top.
        //
        // Emitting only the ERC-7551 one would be a defect: an indexer
        // following the canonical `terms` topic would see nothing for an
        // ERC-7551 update and serve stale terms indefinitely, with no error
        // and no signal it had missed a write. The two-field event cannot
        // substitute — it carries no name, so a consumer cannot reconstruct
        // the document from it.
        events::Terms {
            name: terms.name.clone(),
            uri: terms.uri.clone(),
            hash: terms.hash.clone(),
            last_modified,
        }
        .publish(&e);
        events::TermsDocument { uri: terms.uri, hash: terms.hash, last_modified }.publish(&e);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Unit tests — role gating and events for the setters above
// ---------------------------------------------------------------------------
//
// Not conformance tests: the *spec* names no role for any of these, so the
// gating asserted here is reference-derived (`ExtraInformationModule.sol`,
// `TokenAttributeModule.sol`), which is exactly what `CONTRIBUTING.md`'s conformance
// rule says does not belong in `tests/conformance/`. Both authorisation paths,
// the token's own roles and an attached provider, need coverage, so this
// module carries its own minimal role-provider double — the one in
// `tests/common/mod.rs` is only reachable from integration tests, not from a
// unit test compiled into the library crate.
#[cfg(test)]
mod test {
    use soroban_sdk::{
        contract, contractimpl,
        testutils::{Address as _, Events as _},
        Address, BytesN, Env, Event, String,
    };

    use cmtat_types::roles;

    use crate::config::{TokenAttributes, TokenConfig};
    use crate::errors::Error;
    use crate::storage::{set_instance, InstanceKey};
    use crate::CmtatToken;

    /// A stand-in for `p55-adapter`, duplicated from `tests/common/mod.rs`'s
    /// `MockRoleProvider` because unit tests in the library crate cannot reach
    /// the integration test harness.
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

    struct Ctx {
        env: Env,
        address: Address,
        owner: Address,
        outsider: Address,
        /// `Some` only when the test built with a role provider configured.
        provider: Option<Address>,
    }

    impl Ctx {
        fn with<T>(&self, f: impl FnOnce() -> T) -> T {
            self.env.as_contract(&self.address, f)
        }

        /// Grant `role_id` to `account` through the configured provider.
        /// Panics if no provider is configured: these tests grant on the
        /// provider, and the built-in roles are `tests/access_control.rs`'s.
        fn grant(&self, account: &Address, role_id: u64) {
            let provider = self.provider.clone().expect("built without .with_role_provider()");
            self.env.as_contract(&provider, || {
                MockRoleProvider::set_role(self.env.clone(), account.clone(), role_id, true);
            });
        }
    }

    fn build(with_provider: bool) -> Ctx {
        let env = Env::default();
        env.mock_all_auths();
        let owner = Address::generate(&env);
        let outsider = Address::generate(&env);
        let attributes = TokenAttributes {
            name: String::from_str(&env, "Test"),
            symbol: String::from_str(&env, "TST"),
            decimals: 0,
            token_id: String::from_str(&env, ""),
        };
        let address = env.register(
            CmtatToken,
            (owner.clone(), None::<Address>, attributes, TokenConfig::reference_default()),
        );

        let provider = if with_provider {
            let provider_address = env.register(MockRoleProvider, ());
            env.as_contract(&address, || {
                set_instance(&env, &InstanceKey::RoleProvider, &Some(provider_address.clone()));
            });
            Some(provider_address)
        } else {
            None
        };

        Ctx { env, address, owner, outsider, provider }
    }

    /// Assert that `expected` is the only event `c`'s token published during
    /// the call under test. Compares against `ContractEvents`' own
    /// `PartialEq<Vec<(Address, Vec<Val>, Val)>>` impl, built from the same
    /// `Event::topics`/`Event::data` the contract call itself used to publish
    /// — so this checks the actual publish, not a hand re-derivation of it.
    fn assert_only_event<E: Event>(c: &Ctx, expected: E) {
        let expected_events = soroban_sdk::vec![
            &c.env,
            (c.address.clone(), expected.topics(&c.env), expected.data(&c.env))
        ];
        assert_eq!(c.env.events().all(), expected_events);
    }

    // -----------------------------------------------------------------------
    // MAX_STRING_LEN — every setter that writes text into instance storage
    // -----------------------------------------------------------------------
    //
    // What these pin: every one of the six setters below writes into
    // **instance** storage, which every entry point reads on every call, so
    // none may accept a string of any length. The guard rejects anything over
    // `MAX_STRING_LEN` with `StringTooLong` instead of storing it and reading it
    // back at full length on every call. `document-registry` caps
    // the same thing (`MAX_URI_LEN`, D-44); this is that standard applied here.
    //
    // Both directions are tested per setter. The over-length case is the
    // cap; the exactly-at-the-limit case is the off-by-one in the other
    // direction, since an issuer must be able to use the documented limit and
    // not one byte less. `document-registry`'s pair of tests draws the same
    // line.

    fn max_len_string(e: &Env) -> String {
        String::from_str(e, &"x".repeat(crate::config::MAX_STRING_LEN as usize))
    }

    fn over_len_string(e: &Env) -> String {
        String::from_str(e, &"x".repeat(crate::config::MAX_STRING_LEN as usize + 1))
    }

    // Runs in every variant; the setters only Standard has are gated statement
    // by statement, so Light's four (`set_name`, `set_symbol`, `set_token_id`,
    // `set_terms`) are pinned in Light too.
    #[test]
    fn every_instance_string_setter_rejects_an_over_long_value() {
        let c = build(false);
        let long = over_len_string(&c.env);
        let hash = BytesN::from_array(&c.env, &[1u8; 32]);

        c.with(|| {
            assert_eq!(
                CmtatToken::set_token_id(c.env.clone(), c.owner.clone(), long.clone()),
                Err(Error::StringTooLong)
            );
        });
        #[cfg(feature = "standard")]
        c.with(|| {
            assert_eq!(
                CmtatToken::set_information(c.env.clone(), c.owner.clone(), long.clone()),
                Err(Error::StringTooLong)
            );
        });
        c.with(|| {
            assert_eq!(
                CmtatToken::set_name(c.env.clone(), c.owner.clone(), long.clone()),
                Err(Error::StringTooLong)
            );
        });
        c.with(|| {
            assert_eq!(
                CmtatToken::set_symbol(c.env.clone(), c.owner.clone(), long.clone()),
                Err(Error::StringTooLong)
            );
        });
        #[cfg(feature = "standard")]
        c.with(|| {
            assert_eq!(
                CmtatToken::set_meta_data(c.env.clone(), c.owner.clone(), long.clone()),
                Err(Error::StringTooLong)
            );
        });
        // Both string arguments, one at a time: a guard on `name` alone would
        // leave `uri` — the longer of the two in practice — unbounded.
        let short = String::from_str(&c.env, "ok");
        c.with(|| {
            assert_eq!(
                CmtatToken::set_terms(
                    c.env.clone(),
                    c.owner.clone(),
                    long.clone(),
                    short.clone(),
                    hash.clone()
                ),
                Err(Error::StringTooLong)
            );
        });
        c.with(|| {
            assert_eq!(
                CmtatToken::set_terms(
                    c.env.clone(),
                    c.owner.clone(),
                    short.clone(),
                    long.clone(),
                    hash.clone()
                ),
                Err(Error::StringTooLong)
            );
        });

        // Nothing was written: the rejected values must not be observable.
        c.with(|| {
            #[cfg(feature = "standard")]
            {
                assert_eq!(CmtatToken::information(c.env.clone()).len(), 0);
                assert_eq!(CmtatToken::meta_data(c.env.clone()).len(), 0);
            }
            assert_eq!(CmtatToken::token_id(c.env.clone()).len(), 0);
            assert!(CmtatToken::terms(c.env.clone()).is_none());
        });
    }

    #[cfg(feature = "standard")]
    // The ERC-7551 overload takes a `uri` and preserves the stored name, so it
    // is a seventh way into `InstanceKey::Terms` and needs the guard of its
    // own. It rejects when no terms exist, hence the `set_terms` first.
    #[test]
    fn set_terms_document_rejects_an_over_long_uri() {
        let c = build(false);
        let hash = BytesN::from_array(&c.env, &[1u8; 32]);
        let short = String::from_str(&c.env, "ok");
        c.with(|| {
            CmtatToken::set_terms(
                c.env.clone(),
                c.owner.clone(),
                short.clone(),
                short.clone(),
                hash.clone(),
            )
            .expect("terms set");
        });
        let long = over_len_string(&c.env);
        c.with(|| {
            assert_eq!(
                CmtatToken::set_terms_document(
                    c.env.clone(),
                    c.owner.clone(),
                    hash.clone(),
                    long.clone()
                ),
                Err(Error::StringTooLong)
            );
        });
        c.with(|| {
            assert_eq!(CmtatToken::terms(c.env.clone()).expect("still set").uri, short);
        });
    }

    // Every variant, as above.
    #[test]
    fn a_string_of_exactly_the_maximum_length_is_accepted() {
        let c = build(false);
        let exact = max_len_string(&c.env);
        let hash = BytesN::from_array(&c.env, &[1u8; 32]);

        #[cfg(feature = "standard")]
        c.with(|| {
            assert_eq!(
                CmtatToken::set_information(c.env.clone(), c.owner.clone(), exact.clone()),
                Ok(())
            );
        });
        #[cfg(feature = "standard")]
        c.with(|| {
            assert_eq!(CmtatToken::information(c.env.clone()), exact);
        });
        c.with(|| {
            assert_eq!(
                CmtatToken::set_terms(
                    c.env.clone(),
                    c.owner.clone(),
                    exact.clone(),
                    exact.clone(),
                    hash.clone()
                ),
                Ok(())
            );
        });
        c.with(|| {
            assert_eq!(CmtatToken::terms(c.env.clone()).expect("set").uri, exact);
        });
        #[cfg(feature = "standard")]
        c.with(|| {
            assert_eq!(
                CmtatToken::set_meta_data(c.env.clone(), c.owner.clone(), exact.clone()),
                Ok(())
            );
            assert_eq!(CmtatToken::meta_data(c.env.clone()), exact);
        });
        c.with(|| {
            assert_eq!(CmtatToken::set_name(c.env.clone(), c.owner.clone(), exact.clone()), Ok(()));
        });
        c.with(|| {
            assert_eq!(
                CmtatToken::set_symbol(c.env.clone(), c.owner.clone(), exact.clone()),
                Ok(())
            );
        });
        c.with(|| {
            assert_eq!(
                CmtatToken::set_token_id(c.env.clone(), c.owner.clone(), exact.clone()),
                Ok(())
            );
        });
        c.with(|| {
            let stored = super::attributes(&c.env).expect("attributes");
            assert_eq!(
                (stored.name, stored.symbol, stored.token_id),
                (exact.clone(), exact.clone(), exact)
            );
        });
    }

    // -----------------------------------------------------------------------
    // set_token_id — EXTRA_INFORMATION_ROLE
    // -----------------------------------------------------------------------

    #[test]
    fn set_token_id_owner_only_path() {
        let c = build(false);
        c.with(|| {
            assert_eq!(
                CmtatToken::set_token_id(
                    c.env.clone(),
                    c.owner.clone(),
                    String::from_str(&c.env, "ISIN1")
                ),
                Ok(())
            );
            assert_eq!(CmtatToken::token_id(c.env.clone()), String::from_str(&c.env, "ISIN1"));
            assert_eq!(
                CmtatToken::set_token_id(
                    c.env.clone(),
                    c.outsider.clone(),
                    String::from_str(&c.env, "ISIN2")
                ),
                Err(Error::Unauthorised)
            );
        });
    }

    #[test]
    fn set_token_id_role_provider_path() {
        let c = build(true);
        let holder = Address::generate(&c.env);
        c.grant(&holder, roles::EXTRA_INFORMATION);
        c.with(|| {
            assert_eq!(
                CmtatToken::set_token_id(
                    c.env.clone(),
                    holder.clone(),
                    String::from_str(&c.env, "ISIN1")
                ),
                Ok(())
            );
            // The owner holds no roles once a provider is configured.
            assert_eq!(
                CmtatToken::set_token_id(
                    c.env.clone(),
                    c.owner.clone(),
                    String::from_str(&c.env, "ISIN2")
                ),
                Err(Error::Unauthorised)
            );
        });
    }

    #[test]
    fn set_token_id_emits_its_event() {
        let c = build(false);
        let token_id = String::from_str(&c.env, "ISIN1");
        c.with(|| {
            CmtatToken::set_token_id(c.env.clone(), c.owner.clone(), token_id.clone()).unwrap();
        });
        assert_only_event(&c, crate::events::TokenId { token_id });
    }

    // -----------------------------------------------------------------------
    // set_terms — EXTRA_INFORMATION_ROLE
    // -----------------------------------------------------------------------

    /// The three caller-supplied fields of a terms document. `last_modified`
    /// is deliberately absent: the contract stamps it, so a test cannot supply
    /// one, which is the property being preserved.
    fn doc_parts(e: &Env, name: &str, uri: &str, byte: u8) -> (String, String, BytesN<32>) {
        (String::from_str(e, name), String::from_str(e, uri), BytesN::from_array(e, &[byte; 32]))
    }

    #[test]
    fn set_terms_owner_only_path() {
        let c = build(false);
        let (name, uri, hash) = doc_parts(&c.env, "Terms", "https://example.com/terms", 1);
        c.with(|| {
            assert_eq!(
                CmtatToken::set_terms(
                    c.env.clone(),
                    c.owner.clone(),
                    name.clone(),
                    uri.clone(),
                    hash.clone()
                ),
                Ok(())
            );
            let stored = CmtatToken::terms(c.env.clone()).unwrap();
            assert_eq!(stored.name, name);
            assert_eq!(stored.uri, uri);
            assert_eq!(stored.hash, hash);
            assert_eq!(stored.last_modified, c.env.ledger().timestamp());
            assert_eq!(
                CmtatToken::set_terms(c.env.clone(), c.outsider.clone(), name, uri, hash),
                Err(Error::Unauthorised)
            );
        });
    }

    #[test]
    fn set_terms_role_provider_path() {
        let c = build(true);
        let holder = Address::generate(&c.env);
        c.grant(&holder, roles::EXTRA_INFORMATION);
        let (name, uri, hash) = doc_parts(&c.env, "Terms", "https://example.com/terms", 1);
        c.with(|| {
            assert_eq!(
                CmtatToken::set_terms(
                    c.env.clone(),
                    holder,
                    name.clone(),
                    uri.clone(),
                    hash.clone()
                ),
                Ok(())
            );
            assert_eq!(
                CmtatToken::set_terms(c.env.clone(), c.owner.clone(), name, uri, hash),
                Err(Error::Unauthorised)
            );
        });
    }

    #[test]
    fn set_terms_emits_its_event() {
        let c = build(false);
        let (name, uri, hash) = doc_parts(&c.env, "Terms", "https://example.com/terms", 1);
        let last_modified = c.env.ledger().timestamp();
        c.with(|| {
            CmtatToken::set_terms(
                c.env.clone(),
                c.owner.clone(),
                name.clone(),
                uri.clone(),
                hash.clone(),
            )
            .unwrap();
        });
        assert_only_event(&c, crate::events::Terms { name, uri, hash, last_modified });
    }

    // -----------------------------------------------------------------------
    // set_information — EXTRA_INFORMATION_ROLE
    // -----------------------------------------------------------------------

    #[cfg(feature = "standard")]
    #[test]
    fn set_information_owner_only_path() {
        let c = build(false);
        c.with(|| {
            assert_eq!(
                CmtatToken::set_information(
                    c.env.clone(),
                    c.owner.clone(),
                    String::from_str(&c.env, "info")
                ),
                Ok(())
            );
            assert_eq!(CmtatToken::information(c.env.clone()), String::from_str(&c.env, "info"));
            assert_eq!(
                CmtatToken::set_information(
                    c.env.clone(),
                    c.outsider.clone(),
                    String::from_str(&c.env, "other")
                ),
                Err(Error::Unauthorised)
            );
        });
    }

    #[cfg(feature = "standard")]
    #[test]
    fn set_information_role_provider_path() {
        let c = build(true);
        let holder = Address::generate(&c.env);
        c.grant(&holder, roles::EXTRA_INFORMATION);
        c.with(|| {
            assert_eq!(
                CmtatToken::set_information(
                    c.env.clone(),
                    holder,
                    String::from_str(&c.env, "info")
                ),
                Ok(())
            );
            assert_eq!(
                CmtatToken::set_information(
                    c.env.clone(),
                    c.owner.clone(),
                    String::from_str(&c.env, "other")
                ),
                Err(Error::Unauthorised)
            );
        });
    }

    #[cfg(feature = "standard")]
    #[test]
    fn set_information_emits_its_event() {
        let c = build(false);
        let information = String::from_str(&c.env, "info");
        c.with(|| {
            CmtatToken::set_information(c.env.clone(), c.owner.clone(), information.clone())
                .unwrap();
        });
        assert_only_event(&c, crate::events::Information { information });
    }

    // -----------------------------------------------------------------------
    // set_name / set_symbol — ADMIN, distinct from the three roles above
    // -----------------------------------------------------------------------

    #[test]
    fn set_name_owner_only_path() {
        let c = build(false);
        c.with(|| {
            assert_eq!(
                CmtatToken::set_name(
                    c.env.clone(),
                    c.owner.clone(),
                    String::from_str(&c.env, "New")
                ),
                Ok(())
            );
            assert_eq!(
                CmtatToken::set_name(
                    c.env.clone(),
                    c.outsider.clone(),
                    String::from_str(&c.env, "Other")
                ),
                Err(Error::Unauthorised)
            );
        });
    }

    #[test]
    fn set_name_role_provider_path_requires_admin_not_extra_information() {
        let c = build(true);
        // Holding EXTRA_INFORMATION is not enough — set_name is gated on
        // ADMIN, the reference's DEFAULT_ADMIN_ROLE, a different role.
        let extra_info_holder = Address::generate(&c.env);
        c.grant(&extra_info_holder, roles::EXTRA_INFORMATION);
        let admin = Address::generate(&c.env);
        c.grant(&admin, roles::ADMIN);
        c.with(|| {
            assert_eq!(
                CmtatToken::set_name(
                    c.env.clone(),
                    extra_info_holder,
                    String::from_str(&c.env, "New")
                ),
                Err(Error::Unauthorised)
            );
            assert_eq!(
                CmtatToken::set_name(c.env.clone(), admin, String::from_str(&c.env, "New")),
                Ok(())
            );
        });
    }

    /// The reference's `AccessControlModule.hasRole` returns true for **every**
    /// role when the account holds `DEFAULT_ADMIN_ROLE`, and CMTA's criteria
    /// state the same at ID 31. So an admin reaches the extra-information
    /// setters without a separate `EXTRA_INFORMATION` grant.
    ///
    /// This is the converse of
    /// `set_name_role_provider_path_requires_admin_not_extra_information`:
    /// together they pin that the implication runs one way only — admin implies
    /// every role, no other role implies admin.
    #[test]
    fn an_admin_holds_every_role_without_a_separate_grant() {
        let c = build(true);
        let admin = Address::generate(&c.env);
        c.grant(&admin, roles::ADMIN);
        c.with(|| {
            // Gated on EXTRA_INFORMATION, which this account was never granted.
            assert_eq!(
                CmtatToken::set_token_id(
                    c.env.clone(),
                    admin.clone(),
                    String::from_str(&c.env, "ISIN1")
                ),
                Ok(())
            );
            // And an account holding neither is still refused, so the rule
            // widens admin rather than opening the gate to everyone.
            assert_eq!(
                CmtatToken::set_token_id(
                    c.env.clone(),
                    c.outsider.clone(),
                    String::from_str(&c.env, "ISIN2")
                ),
                Err(Error::Unauthorised)
            );
        });
    }

    #[test]
    fn set_name_emits_its_event() {
        let c = build(false);
        let name = String::from_str(&c.env, "New");
        c.with(|| {
            CmtatToken::set_name(c.env.clone(), c.owner.clone(), name.clone()).unwrap();
        });
        assert_only_event(&c, crate::events::Name { name });
    }

    #[test]
    fn set_symbol_owner_only_path() {
        let c = build(false);
        c.with(|| {
            assert_eq!(
                CmtatToken::set_symbol(
                    c.env.clone(),
                    c.owner.clone(),
                    String::from_str(&c.env, "NEW")
                ),
                Ok(())
            );
            assert_eq!(
                CmtatToken::set_symbol(
                    c.env.clone(),
                    c.outsider.clone(),
                    String::from_str(&c.env, "OTH")
                ),
                Err(Error::Unauthorised)
            );
        });
    }

    #[test]
    fn set_symbol_role_provider_path_requires_admin_not_extra_information() {
        let c = build(true);
        let extra_info_holder = Address::generate(&c.env);
        c.grant(&extra_info_holder, roles::EXTRA_INFORMATION);
        let admin = Address::generate(&c.env);
        c.grant(&admin, roles::ADMIN);
        c.with(|| {
            assert_eq!(
                CmtatToken::set_symbol(
                    c.env.clone(),
                    extra_info_holder,
                    String::from_str(&c.env, "NEW")
                ),
                Err(Error::Unauthorised)
            );
            assert_eq!(
                CmtatToken::set_symbol(c.env.clone(), admin, String::from_str(&c.env, "NEW")),
                Ok(())
            );
        });
    }

    #[test]
    fn set_symbol_emits_its_event() {
        let c = build(false);
        let symbol = String::from_str(&c.env, "NEW");
        c.with(|| {
            CmtatToken::set_symbol(c.env.clone(), c.owner.clone(), symbol.clone()).unwrap();
        });
        assert_only_event(&c, crate::events::Symbol { symbol });
    }

    // -----------------------------------------------------------------------
    // decimals — no setter exists
    // -----------------------------------------------------------------------
    //
    // There is deliberately nothing to call here. This is not a gap: the
    // absence of a `set_decimals` entry point *is* the property, and it is
    // enforced at compile time by there being no such method on `CmtatToken`
    // for any test — this one included — to call.
}
