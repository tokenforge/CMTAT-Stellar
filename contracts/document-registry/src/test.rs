//! Unit tests for the registry itself.
//!
//! Harness mirrors `rule-whitelist/src/test.rs`'s `World`/`deploy`/`grant`
//! shape. The **ported** `DocumentModuleCommon.js` suite lives in
//! `cmtat-token/tests/reference/document_module_common.rs` rather than here,
//! and deliberately: every test in that file calls `this.cmtat.setDocument(…)`
//! — the *token* — so porting it faithfully means driving the token's
//! forwarding surface, which also proves the wiring the reference's own
//! `DocumentEngineModule` variant has.
//!
//! What belongs here is what the reference suite cannot reach from the token
//! side: the cap, the authorisation matrix on both paths, the ownership
//! surface, and the swap-and-pop at each of its three positions.

#![cfg(test)]

use soroban_sdk::Event;
use soroban_sdk::{
    contract, contractimpl,
    testutils::{Address as _, Events as _, Ledger as _},
    Address, BytesN, Env, String, Val, Vec,
};

use cmtat_types::roles;

use crate::errors::Error;
use crate::{DocumentRegistryContract, DocumentRegistryContractClient, MAX_DOCUMENTS_CEILING};

// ---------------------------------------------------------------------------
// Role provider mock, matching `rule-whitelist`'s own copy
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
    registry: Address,
    owner: Address,
    provider: Option<Address>,
}

impl World {
    fn client(&self) -> DocumentRegistryContractClient<'_> {
        DocumentRegistryContractClient::new(&self.env, &self.registry)
    }
}

fn deploy(with_provider: bool) -> World {
    let env = Env::default();
    env.mock_all_auths();
    let owner = Address::generate(&env);
    let provider = if with_provider { Some(env.register(MockRoleProvider, ())) } else { None };
    let registry = env.register(DocumentRegistryContract, (owner.clone(), provider.clone()));
    World { env, registry, owner, provider }
}

fn grant(w: &World, account: &Address, role_id: u64) {
    let provider = w.provider.as_ref().expect("built without a role provider");
    w.env.as_contract(provider, || {
        MockRoleProvider::set_role(w.env.clone(), account.clone(), role_id, true);
    });
}

/// A 32-byte name from a short label, matching the reference's
/// `ethers.encodeBytes32String('doc1')`: right-padded with zeros.
fn name(env: &Env, label: &str) -> BytesN<32> {
    let mut bytes = [0u8; 32];
    bytes[..label.len()].copy_from_slice(label.as_bytes());
    BytesN::from_array(env, &bytes)
}

fn hash(env: &Env, byte: u8) -> BytesN<32> {
    BytesN::from_array(env, &[byte; 32])
}

fn uri(env: &Env, s: &str) -> String {
    String::from_str(env, s)
}

/// Assert that `all_documents` reports exactly `labels`, in any order.
///
/// Order-independent deliberately: removal swaps the last entry into the freed
/// slot, so storage order is not insertion order and a test that pinned the
/// sequence would be asserting an implementation detail the reference does not
/// promise either.
fn assert_listed(env: &Env, names: &Vec<BytesN<32>>, labels: &[&str]) {
    assert_eq!(names.len(), labels.len() as u32, "unexpected document count: {names:?}");
    for label in labels {
        assert!(names.contains(name(env, label)), "expected {label} in {names:?}");
    }
}

/// The error a *void* entry point raises. The four `DocumentRegistry` trait
/// methods return `()` rather than `Result`, so a guard surfaces as a trap
/// carrying the contract error code rather than as `Err(Ok(Error::X))` — see
/// `unwrap` in `lib.rs` for why the bodies are still written as `Result`.
#[allow(clippy::type_complexity)]
fn trap(
    error: Error,
) -> Result<
    Result<(), soroban_sdk::ConversionError>,
    Result<soroban_sdk::Error, soroban_sdk::InvokeError>,
> {
    Err(Ok(soroban_sdk::Error::from_contract_error(error as u32)))
}

/// Assert the registry published exactly these events, in this order.
///
/// The two document writes publish two events each — the ERC-1643 one, whose
/// shape is fixed, and the `DocumentFiled` companion carrying the actor (see
/// `lib.rs`). A helper that can only say "exactly one" would force those tests
/// to be loosened to "contains"; naming the whole expected sequence keeps them
/// exact, and still fails if a third event appears.
fn assert_events(w: &World, expected: &[(Vec<Val>, Val)]) {
    let mut want: Vec<(Address, Vec<Val>, Val)> = Vec::new(&w.env);
    for (topics, data) in expected {
        want.push_back((w.registry.clone(), topics.clone(), *data));
    }
    assert_eq!(w.env.events().all(), want);
}

/// Adapt a typed event into the pair [`assert_events`] compares.
fn ev<E: Event>(w: &World, e: E) -> (Vec<Val>, Val) {
    (e.topics(&w.env), e.data(&w.env))
}

// ---------------------------------------------------------------------------
// Construction
// ---------------------------------------------------------------------------

#[test]
fn constructor_sets_the_owner_and_provider() {
    let w = deploy(true);
    let c = w.client();
    assert_eq!(c.owner(), w.owner);
    assert_eq!(c.role_provider(), w.provider);
    assert_eq!(c.pending_owner(), None);
    assert_eq!(c.max_documents(), crate::DEFAULT_MAX_DOCUMENTS);
    assert_eq!(c.all_documents().len(), 0);
}

#[test]
fn constructor_without_a_provider_leaves_the_owner_as_sole_authority() {
    let w = deploy(false);
    let c = w.client();
    assert_eq!(c.role_provider(), None);
    // The mandatory path must work with no role provider configured.
    assert!(c.has_role(&w.owner, &roles::DOCUMENT));
}

// ---------------------------------------------------------------------------
// set_document / get_document
// ---------------------------------------------------------------------------

#[test]
fn a_document_can_be_set_and_read_back() {
    let w = deploy(false);
    let c = w.client();
    let n = name(&w.env, "doc1");
    c.set_document(&w.owner, &n, &uri(&w.env, "ipfs://one"), &hash(&w.env, 1));

    let doc = c.get_document(&n).expect("registered");
    assert_eq!(doc.uri, uri(&w.env, "ipfs://one"));
    assert_eq!(doc.hash, hash(&w.env, 1));
    assert_eq!(doc.last_modified, w.env.ledger().timestamp());
}

#[test]
fn an_unregistered_name_reads_as_absent_rather_than_reverting() {
    // The one place OpenZeppelin's `doc_manager` and CMTA disagree on
    // behaviour: OZ panics `DocumentNotFound`, `draft-IERC1643.sol` specifies
    // that a missing document "yields empty values and does not revert".
    // CMTA governs *what*, so this must not panic.
    let w = deploy(false);
    assert_eq!(w.client().get_document(&name(&w.env, "nope")), None);
}

#[test]
fn updating_a_document_replaces_it_without_adding_a_second_entry() {
    let w = deploy(false);
    let c = w.client();
    let n = name(&w.env, "doc1");
    c.set_document(&w.owner, &n, &uri(&w.env, "ipfs://one"), &hash(&w.env, 1));
    c.set_document(&w.owner, &n, &uri(&w.env, "ipfs://two"), &hash(&w.env, 2));

    let doc = c.get_document(&n).expect("registered");
    assert_eq!(doc.uri, uri(&w.env, "ipfs://two"));
    assert_eq!(doc.hash, hash(&w.env, 2));
    assert_eq!(c.all_documents().len(), 1);
}

#[test]
fn updating_a_document_restamps_last_modified() {
    let w = deploy(false);
    let c = w.client();
    let n = name(&w.env, "doc1");
    c.set_document(&w.owner, &n, &uri(&w.env, "ipfs://one"), &hash(&w.env, 1));
    let first = c.get_document(&n).expect("registered").last_modified;

    w.env.ledger().set_timestamp(first + 500);
    c.set_document(&w.owner, &n, &uri(&w.env, "ipfs://two"), &hash(&w.env, 2));

    // The stamp is the contract's, evidencing *when* the document
    // changed. A caller cannot supply it and an update cannot leave it stale.
    assert_eq!(c.get_document(&n).expect("registered").last_modified, first + 500);
}

// The cap that actually binds `all_documents` is URI *bytes*, not document
// count (`MAX_URI_LEN`), so this is the guard keeping enumeration executable.
#[test]
fn an_over_long_uri_is_rejected() {
    let w = deploy(false);
    let c = w.client();
    let long = String::from_str(&w.env, &"u".repeat((crate::MAX_URI_LEN + 1) as usize));
    assert_eq!(
        c.try_set_document(&w.owner, &name(&w.env, "doc1"), &long, &hash(&w.env, 1)),
        trap(Error::UriTooLong)
    );
    assert_eq!(c.all_documents().len(), 0, "the rejected document must not be stored");
}

#[test]
fn a_uri_of_exactly_the_maximum_length_is_accepted() {
    // Off-by-one in the other direction: an issuer must be able to use the
    // documented limit, not one byte less.
    let w = deploy(false);
    let c = w.client();
    let exact = String::from_str(&w.env, &"u".repeat(crate::MAX_URI_LEN as usize));
    c.set_document(&w.owner, &name(&w.env, "doc1"), &exact, &hash(&w.env, 1));
    assert_eq!(c.get_document(&name(&w.env, "doc1")).expect("stored").uri, exact);
}

// Every registry event is asserted, because an unasserted emission can be
// deleted with the suite green. Each is the only signal an operator or indexer
// gets for the state change it reports.
#[test]
fn every_registry_event_carries_its_payload() {
    // No provider: the owner is the sole authority, so every call below
    // is authorised and the events are what is under test rather than the
    // gates — which their own tests cover.
    let w = deploy(false);
    let c = w.client();

    c.set_max_documents(&w.owner, &7);
    assert_events(&w, &[ev(&w, crate::MaxDocumentsSet { caller: w.owner.clone(), max: 7 })]);

    let heir = Address::generate(&w.env);
    let until = w.env.ledger().sequence() + 1_000;
    c.transfer_ownership(&w.owner, &heir, &until);
    assert_events(
        &w,
        &[ev(
            &w,
            crate::OwnershipTransferProposed {
                current_owner: w.owner.clone(),
                proposed_owner: heir.clone(),
                live_until_ledger: until,
            },
        )],
    );

    c.accept_ownership(&heir);
    assert_events(
        &w,
        &[ev(
            &w,
            crate::OwnershipTransferred {
                previous_owner: w.owner.clone(),
                new_owner: heir.clone(),
            },
        )],
    );

    c.set_role_provider(&heir, &None);
    assert_events(&w, &[ev(&w, crate::RoleProviderSet { provider: None })]);
}

/// The ownership events are `cmtat_types::ownership`'s, shared by the four
/// contracts that hand over ownership, so this pins their wire layout for all
/// four: both addresses are topics, and the data map is empty. The test above
/// compares against the struct and would follow any change to it.
#[test]
fn ownership_events_carry_both_addresses_as_topics() {
    use soroban_sdk::{IntoVal, Map, Symbol, TryFromVal};

    let w = deploy(false);
    let c = w.client();
    let heir = Address::generate(&w.env);

    let last = |w: &World| {
        let raw = w.env.events().all();
        let event = raw.events().last().expect("no event was published");
        let soroban_sdk::xdr::ContractEventBody::V0(body) = &event.body;
        let mut topics = Vec::<Val>::new(&w.env);
        for topic in body.topics.iter() {
            topics.push_back(Val::try_from_val(&w.env, topic).unwrap());
        }
        let data = Map::<Symbol, Val>::try_from_val(&w.env, &body.data).unwrap();
        (topics, data)
    };

    let until = w.env.ledger().sequence() + 1_000;
    c.transfer_ownership(&w.owner, &heir, &until);
    let (topics, data) = last(&w);
    let want: Vec<Val> =
        (Symbol::new(&w.env, "ownership_transfer_proposed"), w.owner.clone(), heir.clone())
            .into_val(&w.env);
    assert_eq!(topics, want);
    assert_eq!(data.len(), 1);
    let deadline = data.get(Symbol::new(&w.env, "live_until_ledger")).expect("no deadline in data");
    assert_eq!(u32::try_from_val(&w.env, &deadline).unwrap(), until);

    c.accept_ownership(&heir);
    let (topics, data) = last(&w);
    let want: Vec<Val> =
        (Symbol::new(&w.env, "ownership_transferred"), w.owner.clone(), heir.clone())
            .into_val(&w.env);
    assert_eq!(topics, want);
    assert_eq!(data.len(), 0);
}

#[test]
fn construction_announces_the_owner_and_provider() {
    // `Constructed` is how an indexer learns a registry exists at all.
    let env = Env::default();
    env.mock_all_auths();
    let owner = Address::generate(&env);
    let provider = env.register(MockRoleProvider, ());
    let registry = env.register(DocumentRegistryContract, (owner.clone(), Some(provider.clone())));

    let want = crate::Constructed { owner: owner.clone(), role_provider: Some(provider) };
    let expected: Vec<(Address, Vec<Val>, Val)> =
        soroban_sdk::vec![&env, (registry, want.topics(&env), want.data(&env))];
    assert_eq!(env.events().all(), expected);
}

#[test]
fn the_all_zero_name_is_rejected() {
    // The reference's `ERC1643InvalidName`. Reachable here because
    // `BytesN<32>` has a constructible zero value, unlike `Address`.
    let w = deploy(false);
    let zero = BytesN::from_array(&w.env, &[0u8; 32]);
    let result =
        w.client().try_set_document(&w.owner, &zero, &uri(&w.env, "ipfs://x"), &hash(&w.env, 1));
    assert_eq!(result, trap(Error::InvalidDocumentName));
}

// ---------------------------------------------------------------------------
// remove_document
// ---------------------------------------------------------------------------

#[test]
fn removing_a_document_makes_it_read_as_absent() {
    let w = deploy(false);
    let c = w.client();
    let n = name(&w.env, "doc1");
    c.set_document(&w.owner, &n, &uri(&w.env, "ipfs://one"), &hash(&w.env, 1));
    c.remove_document(&w.owner, &n);

    assert_eq!(c.get_document(&n), None);
    assert_eq!(c.all_documents().len(), 0);
}

#[test]
fn removing_an_unregistered_document_is_rejected() {
    // Note the asymmetry with `get_document`, which is the reference's and is
    // deliberate on both sides: reading a missing document is not an error,
    // removing one is (`ERC1643MissingDocument`).
    let w = deploy(false);
    let result = w.client().try_remove_document(&w.owner, &name(&w.env, "nope"));
    assert_eq!(result, trap(Error::DocumentNotFound));
}

#[test]
fn removing_the_last_document_needs_no_swap() {
    let w = deploy(false);
    let c = w.client();
    for (label, byte) in [("doc1", 1u8), ("doc2", 2), ("doc3", 3)] {
        c.set_document(&w.owner, &name(&w.env, label), &uri(&w.env, "u"), &hash(&w.env, byte));
    }
    c.remove_document(&w.owner, &name(&w.env, "doc3"));

    assert_eq!(c.get_document(&name(&w.env, "doc3")), None);
    assert_listed(&w.env, &c.all_documents(), &["doc1", "doc2"]);
    // The survivors must still resolve — a swap that ran when it should not
    // have would corrupt one of these.
    assert_eq!(c.get_document(&name(&w.env, "doc1")).expect("kept").hash, hash(&w.env, 1));
    assert_eq!(c.get_document(&name(&w.env, "doc2")).expect("kept").hash, hash(&w.env, 2));
}

#[test]
fn removing_the_first_document_swaps_the_last_into_its_slot() {
    // The reference's `testCanRemoveDocumentAndCompactArrayWhenNotLast`, at
    // the position that exercises the swap: index 0 of 3.
    let w = deploy(false);
    let c = w.client();
    for (label, byte) in [("doc1", 1u8), ("doc2", 2), ("doc3", 3)] {
        c.set_document(&w.owner, &name(&w.env, label), &uri(&w.env, "u"), &hash(&w.env, byte));
    }
    c.remove_document(&w.owner, &name(&w.env, "doc1"));

    assert_eq!(c.get_document(&name(&w.env, "doc1")), None);
    assert_listed(&w.env, &c.all_documents(), &["doc2", "doc3"]);
    // The moved document must be reachable *by name* afterwards, which is the
    // half a swap-and-pop gets wrong when it forgets to rewrite the index.
    assert_eq!(c.get_document(&name(&w.env, "doc3")).expect("moved").hash, hash(&w.env, 3));
    assert_eq!(c.get_document(&name(&w.env, "doc2")).expect("kept").hash, hash(&w.env, 2));
}

#[test]
fn removing_a_middle_document_swaps_the_last_into_its_slot() {
    let w = deploy(false);
    let c = w.client();
    for (label, byte) in [("doc1", 1u8), ("doc2", 2), ("doc3", 3)] {
        c.set_document(&w.owner, &name(&w.env, label), &uri(&w.env, "u"), &hash(&w.env, byte));
    }
    c.remove_document(&w.owner, &name(&w.env, "doc2"));

    assert_listed(&w.env, &c.all_documents(), &["doc1", "doc3"]);
    assert_eq!(c.get_document(&name(&w.env, "doc3")).expect("moved").hash, hash(&w.env, 3));
}

#[test]
fn a_document_can_be_re_added_after_removal() {
    // The index is deleted on removal, so a re-add must take the *new* path
    // and increment the count rather than reusing a stale index.
    let w = deploy(false);
    let c = w.client();
    let n = name(&w.env, "doc1");
    c.set_document(&w.owner, &n, &uri(&w.env, "ipfs://one"), &hash(&w.env, 1));
    c.remove_document(&w.owner, &n);
    c.set_document(&w.owner, &n, &uri(&w.env, "ipfs://again"), &hash(&w.env, 9));

    assert_eq!(c.get_document(&n).expect("re-added").hash, hash(&w.env, 9));
    assert_eq!(c.all_documents().len(), 1);
}

#[test]
fn removing_every_document_leaves_an_empty_registry() {
    let w = deploy(false);
    let c = w.client();
    for (label, byte) in [("doc1", 1u8), ("doc2", 2)] {
        c.set_document(&w.owner, &name(&w.env, label), &uri(&w.env, "u"), &hash(&w.env, byte));
    }
    c.remove_document(&w.owner, &name(&w.env, "doc1"));
    c.remove_document(&w.owner, &name(&w.env, "doc2"));

    assert_eq!(c.all_documents().len(), 0);
    // And the registry still works afterwards — a count that underflowed
    // would fail here rather than above.
    c.set_document(&w.owner, &name(&w.env, "doc3"), &uri(&w.env, "u"), &hash(&w.env, 3));
    assert_eq!(c.all_documents().len(), 1);
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

#[test]
fn set_document_emits_document_updated_with_its_payload() {
    let w = deploy(false);
    let c = w.client();
    let n = name(&w.env, "doc1");
    c.set_document(&w.owner, &n, &uri(&w.env, "ipfs://one"), &hash(&w.env, 1));

    let updated = ev(
        &w,
        crate::DocumentUpdated {
            name: n.clone(),
            uri: uri(&w.env, "ipfs://one"),
            hash: hash(&w.env, 1),
        },
    );
    let filed = ev(&w, crate::DocumentFiled { caller: w.owner.clone(), name: n, removed: false });
    assert_events(&w, &[updated, filed]);
}

#[test]
fn remove_document_emits_the_values_it_removed() {
    // The half OpenZeppelin's event drops. An indexer told only *that* a
    // document went cannot record *which* — and the reference asserts the
    // payload (`testRemoveDocumentEmitsDocumentRemoved`).
    let w = deploy(false);
    let c = w.client();
    let n = name(&w.env, "doc1");
    c.set_document(&w.owner, &n, &uri(&w.env, "ipfs://one"), &hash(&w.env, 1));
    c.remove_document(&w.owner, &n);

    let removed = ev(
        &w,
        crate::DocumentRemoved {
            name: n.clone(),
            uri: uri(&w.env, "ipfs://one"),
            hash: hash(&w.env, 1),
        },
    );
    let filed = ev(&w, crate::DocumentFiled { caller: w.owner.clone(), name: n, removed: true });
    assert_events(&w, &[removed, filed]);
}

// ---------------------------------------------------------------------------
// Recovery from archival
// ---------------------------------------------------------------------------

// The per-index accessors exist so an operator can rebuild a restore footprint
// without `all_documents`, which reads every entry at once and therefore
// cannot execute if any one of them has archived. Archival itself is not
// observable in this environment; what is testable — and what the recovery
// walk depends on — is that the two accessors agree with `all_documents`
// name-for-name and bound correctly at the ends.
#[test]
fn documents_can_be_enumerated_one_index_at_a_time() {
    let w = deploy(false);
    let c = w.client();
    for (label, byte) in [("doc1", 1u8), ("doc2", 2), ("doc3", 3)] {
        c.set_document(&w.owner, &name(&w.env, label), &uri(&w.env, "u"), &hash(&w.env, byte));
    }

    assert_eq!(c.document_count(), 3);
    let listed = c.all_documents();
    for index in 0..c.document_count() {
        let one = c.document_name_at(&index).expect("in range");
        assert!(listed.contains(one), "per-index walk must agree with all_documents");
    }
    assert_eq!(c.document_name_at(&3), None, "one past the end is out of range");

    // And it tracks removals, including the swap.
    c.remove_document(&w.owner, &name(&w.env, "doc1"));
    assert_eq!(c.document_count(), 2);
    assert_eq!(c.document_name_at(&2), None, "the freed slot is out of range again");
    let after = c.all_documents();
    for index in 0..c.document_count() {
        assert!(after.contains(c.document_name_at(&index).expect("in range")));
    }
}

// ---------------------------------------------------------------------------
// Entry lifetimes — the two halves of a record must age together
// ---------------------------------------------------------------------------

// `all_documents` walks entries by index and never looks a name up, so the
// natural thing for it to refresh is the `Entry` half of every record alone.
// Enumeration is the natural read pattern and the one the token forwards, so a
// registry that is only ever listed would keep its entries alive indefinitely
// while every index aged out — leaving `all_documents` reporting names that
// `get_document`, `set_document` and `remove_document` could not reach without
// an off-chain restore.
//
// The test environment exposes TTLs, so this is pinned rather than argued.
#[test]
fn all_documents_refreshes_both_halves_of_each_record() {
    use soroban_sdk::testutils::storage::Persistent as _;
    use soroban_sdk::testutils::Ledger as _;

    let w = deploy(false);
    let c = w.client();
    let n = name(&w.env, "doc1");
    c.set_document(&w.owner, &n, &uri(&w.env, "u"), &hash(&w.env, 1));

    let index_key = crate::storage::DataKey::Index(n.clone());
    let entry_key = crate::storage::DataKey::Entry(0);

    // Let both halves decay by the same amount.
    let start = w.env.ledger().sequence();
    w.env.ledger().set_sequence_number(start + 30 * 17_280);

    let (index_before, entry_before) = w.env.as_contract(&w.registry, || {
        (
            w.env.storage().persistent().get_ttl(&index_key),
            w.env.storage().persistent().get_ttl(&entry_key),
        )
    });

    c.all_documents();

    let (index_after, entry_after) = w.env.as_contract(&w.registry, || {
        (
            w.env.storage().persistent().get_ttl(&index_key),
            w.env.storage().persistent().get_ttl(&entry_key),
        )
    });

    assert!(entry_after > entry_before, "enumeration must refresh the Entry half");
    assert!(
        index_after > index_before,
        "enumeration must refresh the Index half too — otherwise `all_documents` \
         lists names that nothing else can reach"
    );
    assert_eq!(index_after, entry_after, "the two halves of one record must age together");
}

// The recovery walker needs the same TTL symmetry as `all_documents`, and for
// a stronger reason: it exists so an operator can rebuild a restore footprint
// one index at a time. Refreshing only the `Entry` half would let every
// `Index` age out *during the recovery walk itself*.
//
// Mirrors `all_documents_refreshes_both_halves_of_each_record` deliberately,
// so neither walker can lose the symmetry without a failing test.
#[test]
fn document_name_at_refreshes_both_halves_of_each_record() {
    use soroban_sdk::testutils::storage::Persistent as _;
    use soroban_sdk::testutils::Ledger as _;

    let w = deploy(false);
    let c = w.client();
    let n = name(&w.env, "doc1");
    c.set_document(&w.owner, &n, &uri(&w.env, "u"), &hash(&w.env, 1));

    let index_key = crate::storage::DataKey::Index(n.clone());
    let entry_key = crate::storage::DataKey::Entry(0);

    let start = w.env.ledger().sequence();
    w.env.ledger().set_sequence_number(start + 30 * 17_280);

    let (index_before, entry_before) = w.env.as_contract(&w.registry, || {
        (
            w.env.storage().persistent().get_ttl(&index_key),
            w.env.storage().persistent().get_ttl(&entry_key),
        )
    });

    assert_eq!(c.document_name_at(&0), Some(n));

    let (index_after, entry_after) = w.env.as_contract(&w.registry, || {
        (
            w.env.storage().persistent().get_ttl(&index_key),
            w.env.storage().persistent().get_ttl(&entry_key),
        )
    });

    assert!(entry_after > entry_before, "the recovery walk must refresh the Entry half");
    assert!(
        index_after > index_before,
        "and the Index half — otherwise the recovery walk ages out the very keys \
         it is walking to recover"
    );
    assert_eq!(index_after, entry_after, "the two halves must age together");
}

// Documents are legal evidence with a contract-stamped `last_modified`; who
// filed one must be recoverable from the event stream. ERC-1643's own events
// carry no actor, so the actor rides in a companion event rather than bending
// their shape — D-16's answer for enforcement, applied here.
#[test]
fn filing_a_document_records_who_filed_it() {
    let w = deploy(false);
    let c = w.client();
    let n = name(&w.env, "doc1");

    c.set_document(&w.owner, &n, &uri(&w.env, "u"), &hash(&w.env, 1));
    let updated = ev(
        &w,
        crate::DocumentUpdated { name: n.clone(), uri: uri(&w.env, "u"), hash: hash(&w.env, 1) },
    );
    let filed_set =
        ev(&w, crate::DocumentFiled { caller: w.owner.clone(), name: n.clone(), removed: false });
    assert_events(&w, &[updated, filed_set]);

    c.remove_document(&w.owner, &n);
    let removed = ev(
        &w,
        crate::DocumentRemoved { name: n.clone(), uri: uri(&w.env, "u"), hash: hash(&w.env, 1) },
    );
    let filed_rm = ev(&w, crate::DocumentFiled { caller: w.owner.clone(), name: n, removed: true });
    assert_events(&w, &[removed, filed_rm]);
}

// ---------------------------------------------------------------------------
// The cap
// ---------------------------------------------------------------------------

#[test]
fn a_new_document_beyond_the_cap_is_rejected() {
    let w = deploy(false);
    let c = w.client();
    c.set_max_documents(&w.owner, &2);
    c.set_document(&w.owner, &name(&w.env, "doc1"), &uri(&w.env, "u"), &hash(&w.env, 1));
    c.set_document(&w.owner, &name(&w.env, "doc2"), &uri(&w.env, "u"), &hash(&w.env, 2));

    let result =
        c.try_set_document(&w.owner, &name(&w.env, "doc3"), &uri(&w.env, "u"), &hash(&w.env, 3));
    assert_eq!(result, trap(Error::TooManyDocuments));
}

#[test]
fn updating_an_existing_document_is_permitted_at_the_cap() {
    // Refusing to update a prospectus because the registry is full would be a
    // worse failure than the one the cap prevents.
    let w = deploy(false);
    let c = w.client();
    c.set_max_documents(&w.owner, &1);
    let n = name(&w.env, "doc1");
    c.set_document(&w.owner, &n, &uri(&w.env, "ipfs://one"), &hash(&w.env, 1));
    c.set_document(&w.owner, &n, &uri(&w.env, "ipfs://two"), &hash(&w.env, 2));

    assert_eq!(c.get_document(&n).expect("updated").hash, hash(&w.env, 2));
}

#[test]
fn a_cap_of_zero_is_rejected() {
    let w = deploy(false);
    assert_eq!(
        w.client().try_set_max_documents(&w.owner, &0),
        Err(Ok(Error::MaxDocumentsZeroNotAllowed))
    );
}

#[test]
fn a_cap_above_the_ceiling_is_rejected() {
    let w = deploy(false);
    assert_eq!(
        w.client().try_set_max_documents(&w.owner, &(MAX_DOCUMENTS_CEILING + 1)),
        Err(Ok(Error::MaxDocumentsAboveCeiling))
    );
    // And the ceiling itself is permitted — an off-by-one here would make the
    // documented bound unreachable.
    w.client().set_max_documents(&w.owner, &MAX_DOCUMENTS_CEILING);
    assert_eq!(w.client().max_documents(), MAX_DOCUMENTS_CEILING);
}

#[test]
fn a_cap_below_the_current_count_is_rejected() {
    // D-33's guard: lowering the cap under what is already stored would leave
    // the registry in a state its own invariant forbids.
    let w = deploy(false);
    let c = w.client();
    for (label, byte) in [("doc1", 1u8), ("doc2", 2)] {
        c.set_document(&w.owner, &name(&w.env, label), &uri(&w.env, "u"), &hash(&w.env, byte));
    }
    assert_eq!(
        c.try_set_max_documents(&w.owner, &1),
        Err(Ok(Error::MaxDocumentsBelowCurrentCount))
    );
    // Equal to the count is fine.
    c.set_max_documents(&w.owner, &2);
    assert_eq!(c.max_documents(), 2);
}

// ---------------------------------------------------------------------------
// Authorisation — both paths, for every privileged entry point
// ---------------------------------------------------------------------------

#[test]
fn without_a_provider_only_the_owner_may_write() {
    let w = deploy(false);
    let c = w.client();
    let stranger = Address::generate(&w.env);

    assert_eq!(
        c.try_set_document(&stranger, &name(&w.env, "doc1"), &uri(&w.env, "u"), &hash(&w.env, 1)),
        trap(Error::Unauthorised)
    );
    c.set_document(&w.owner, &name(&w.env, "doc1"), &uri(&w.env, "u"), &hash(&w.env, 1));
    assert_eq!(c.try_remove_document(&stranger, &name(&w.env, "doc1")), trap(Error::Unauthorised));
    assert_eq!(c.try_set_max_documents(&stranger, &5), Err(Ok(Error::Unauthorised)));
}

#[test]
fn with_a_provider_the_document_role_may_write() {
    let w = deploy(true);
    let c = w.client();
    let manager = Address::generate(&w.env);
    grant(&w, &manager, roles::DOCUMENT);

    c.set_document(&manager, &name(&w.env, "doc1"), &uri(&w.env, "u"), &hash(&w.env, 1));
    // Assert the write *landed*. Calling both mutators and asserting nothing
    // would prove authorisation only, never that the operation did anything.
    let doc = c.get_document(&name(&w.env, "doc1")).expect("written");
    assert_eq!(doc.uri, uri(&w.env, "u"));
    assert_eq!(doc.hash, hash(&w.env, 1));

    c.remove_document(&manager, &name(&w.env, "doc1"));
    assert_eq!(c.get_document(&name(&w.env, "doc1")), None);
    assert_eq!(c.all_documents().len(), 0);
}

#[test]
fn with_a_provider_an_unrelated_role_may_not_write() {
    let w = deploy(true);
    let c = w.client();
    let pauser = Address::generate(&w.env);
    grant(&w, &pauser, roles::PAUSER);

    assert_eq!(
        c.try_set_document(&pauser, &name(&w.env, "doc1"), &uri(&w.env, "u"), &hash(&w.env, 1)),
        trap(Error::Unauthorised)
    );
}

#[test]
fn with_a_provider_the_admin_role_passes_the_document_check() {
    // `ADMIN` is checked as a fallback after the specific role, so an
    // admin passes every check without being granted each role.
    let w = deploy(true);
    let c = w.client();
    let admin = Address::generate(&w.env);
    grant(&w, &admin, roles::ADMIN);

    c.set_document(&admin, &name(&w.env, "doc1"), &uri(&w.env, "u"), &hash(&w.env, 1));
    c.set_max_documents(&admin, &7);
    assert_eq!(c.max_documents(), 7);
}

#[test]
fn with_a_provider_the_owner_holds_no_document_role() {
    // Not a gap — the shared check says so in as many words: "with a provider
    // configured, the owner holds no roles. The owner is not silently granted
    // `PAUSER` or `MINTER`; if the issuer wants that, they grant it in the
    // provider." The fallback is *no provider* -> owner, not *provider
    // misses* -> owner, and conflating the two would silently widen every
    // privileged path on every contract sharing the check.
    //
    // The owner keeps the powers that must survive a broken provider —
    // ownership transfer and the provider swap — because those go through
    // `require_owner`, which ignores the provider entirely. Pinned below.
    let w = deploy(true);
    let c = w.client();
    assert!(!c.has_role(&w.owner, &roles::DOCUMENT));
    assert_eq!(
        c.try_set_document(&w.owner, &name(&w.env, "doc1"), &uri(&w.env, "u"), &hash(&w.env, 1)),
        trap(Error::Unauthorised)
    );

    // …and the escape hatch still works: the owner can point the registry at a
    // provider that does recognise them.
    c.set_role_provider(&w.owner, &None);
    c.set_document(&w.owner, &name(&w.env, "doc1"), &uri(&w.env, "u"), &hash(&w.env, 1));
}

#[test]
fn the_document_role_does_not_confer_ownership_powers() {
    // `set_role_provider` and the ownership transfer are owner-gated
    // precisely so a provider cannot replace itself — a `DOCUMENT` holder
    // must not reach them either.
    let w = deploy(true);
    let c = w.client();
    let manager = Address::generate(&w.env);
    grant(&w, &manager, roles::DOCUMENT);

    assert_eq!(c.try_set_role_provider(&manager, &None), Err(Ok(Error::Unauthorised)));
    assert_eq!(
        c.try_transfer_ownership(&manager, &manager, &(c.env.ledger().sequence() + 1_000)),
        Err(Ok(Error::Unauthorised))
    );
}

// ---------------------------------------------------------------------------
// Ownership — the surface the two rules deliberately omit (see `auth.rs`)
// ---------------------------------------------------------------------------

#[test]
fn ownership_transfer_takes_two_steps() {
    let w = deploy(false);
    let c = w.client();
    let heir = Address::generate(&w.env);

    c.transfer_ownership(&w.owner, &heir, &(c.env.ledger().sequence() + 1_000));
    // Step one changes nothing: a typo cannot strand the registry.
    assert_eq!(c.owner(), w.owner);
    assert_eq!(c.pending_owner(), Some(heir.clone()));

    c.accept_ownership(&heir);
    assert_eq!(c.owner(), heir);
    assert_eq!(c.pending_owner(), None);
}

#[test]
fn only_the_proposed_owner_may_accept() {
    let w = deploy(false);
    let c = w.client();
    let heir = Address::generate(&w.env);
    let stranger = Address::generate(&w.env);

    c.transfer_ownership(&w.owner, &heir, &(c.env.ledger().sequence() + 1_000));
    assert_eq!(c.try_accept_ownership(&stranger), Err(Ok(Error::NotPendingOwner)));
    assert_eq!(c.owner(), w.owner);
}

#[test]
fn accepting_with_no_proposal_outstanding_is_rejected() {
    let w = deploy(false);
    let stranger = Address::generate(&w.env);
    assert_eq!(w.client().try_accept_ownership(&stranger), Err(Ok(Error::NotPendingOwner)));
}

// The deadline and the withdrawal are OpenZeppelin's semantics
// (`cmtat_types::ownership`): an offer to a mistyped address can be taken
// back, and one nobody takes up lapses instead of waiting for whoever later
// controls that address.
#[test]
fn an_ownership_offer_can_be_accepted_on_its_deadline() {
    let w = deploy(false);
    let c = w.client();
    let heir = Address::generate(&w.env);
    let until = w.env.ledger().sequence() + 10;
    c.transfer_ownership(&w.owner, &heir, &until);

    w.env.ledger().set_sequence_number(until);
    assert_eq!(c.pending_owner(), Some(heir.clone()));
    c.accept_ownership(&heir);
    assert_eq!(c.owner(), heir);
}

#[test]
fn an_ownership_offer_lapses_after_its_deadline() {
    let w = deploy(false);
    let c = w.client();
    let heir = Address::generate(&w.env);
    let stranger = Address::generate(&w.env);
    let until = w.env.ledger().sequence() + 10;
    c.transfer_ownership(&w.owner, &heir, &until);

    w.env.ledger().set_sequence_number(until + 1);
    assert_eq!(c.pending_owner(), None, "an expired offer reads as none");
    assert_eq!(c.try_accept_ownership(&heir), Err(Ok(Error::TransferExpired)));
    assert_eq!(c.try_accept_ownership(&stranger), Err(Ok(Error::NotPendingOwner)));
    assert_eq!(c.owner(), w.owner);

    // A lapsed offer cannot be withdrawn, only replaced.
    assert_eq!(c.try_transfer_ownership(&w.owner, &heir, &0), Err(Ok(Error::NotPendingOwner)));
    c.transfer_ownership(&w.owner, &heir, &(until + 11));
    c.accept_ownership(&heir);
    assert_eq!(c.owner(), heir);
}

#[test]
fn an_ownership_offer_can_be_withdrawn() {
    let w = deploy(false);
    let c = w.client();
    let heir = Address::generate(&w.env);
    let other = Address::generate(&w.env);

    assert_eq!(
        c.try_transfer_ownership(&w.owner, &heir, &0),
        Err(Ok(Error::NotPendingOwner)),
        "nothing to withdraw yet"
    );

    c.transfer_ownership(&w.owner, &heir, &(w.env.ledger().sequence() + 1_000));
    assert_eq!(
        c.try_transfer_ownership(&w.owner, &other, &0),
        Err(Ok(Error::NotPendingOwner)),
        "a withdrawal names the address it withdraws from"
    );
    assert_eq!(c.try_transfer_ownership(&heir, &heir, &0), Err(Ok(Error::Unauthorised)));
    assert_eq!(c.pending_owner(), Some(heir.clone()));

    c.transfer_ownership(&w.owner, &heir, &0);
    assert_events(
        &w,
        &[ev(
            &w,
            crate::OwnershipTransferProposed {
                current_owner: w.owner.clone(),
                proposed_owner: heir.clone(),
                live_until_ledger: 0,
            },
        )],
    );
    assert_eq!(c.pending_owner(), None);
    assert_eq!(c.try_accept_ownership(&heir), Err(Ok(Error::NotPendingOwner)));
    assert_eq!(c.owner(), w.owner);
}

#[test]
fn an_ownership_offer_needs_a_deadline_the_network_can_hold() {
    let w = deploy(false);
    let c = w.client();
    let heir = Address::generate(&w.env);
    w.env.ledger().set_sequence_number(w.env.ledger().sequence() + 100);
    let seq = w.env.ledger().sequence();
    let max = w.env.ledger().max_live_until_ledger();

    assert_eq!(
        c.try_transfer_ownership(&w.owner, &heir, &(seq - 1)),
        Err(Ok(Error::InvalidLiveUntilLedger))
    );
    assert_eq!(
        c.try_transfer_ownership(&w.owner, &heir, &(max + 1)),
        Err(Ok(Error::InvalidLiveUntilLedger))
    );
    assert_eq!(c.pending_owner(), None);

    // Both ends are inclusive, and a second offer to the same address moves
    // its deadline.
    c.transfer_ownership(&w.owner, &heir, &seq);
    assert_eq!(c.pending_owner(), Some(heir.clone()));
    c.transfer_ownership(&w.owner, &heir, &max);
    w.env.ledger().set_sequence_number(seq + 1);
    assert_eq!(c.pending_owner(), Some(heir));
}

#[test]
fn the_new_owner_carries_the_document_authority() {
    // The point of keeping the ownership surface here at all: the registry
    // stamps `last_modified` itself, so its documents cannot be migrated to a
    // fresh deployment without destroying that evidence (`auth.rs`).
    let w = deploy(false);
    let c = w.client();
    let heir = Address::generate(&w.env);
    c.transfer_ownership(&w.owner, &heir, &(c.env.ledger().sequence() + 1_000));
    c.accept_ownership(&heir);

    c.set_document(&heir, &name(&w.env, "doc1"), &uri(&w.env, "u"), &hash(&w.env, 1));
    assert_eq!(
        c.try_set_document(&w.owner, &name(&w.env, "doc2"), &uri(&w.env, "u"), &hash(&w.env, 2)),
        trap(Error::Unauthorised)
    );
}

// `transfer_ownership` must go through `require_owner`, not
// `require_role(ADMIN)`, and only this test tells the two apart.
//
// The hazard it opens is the one `auth.rs` exists to close: owner-gated powers
// have to survive a broken provider. Under that mutation a provider-granted
// `ADMIN` could propose *themselves* as owner, so a compromised or
// misconfigured provider escalates to ownership. The identical mutation on
// `set_role_provider` fails two tests; this is their twin.
#[test]
fn a_provider_granted_admin_cannot_take_ownership() {
    let w = deploy(true);
    let c = w.client();
    let admin = Address::generate(&w.env);
    grant(&w, &admin, roles::ADMIN);

    // Passes every *role* check — including this contract's `DOCUMENT` gate.
    c.set_document(&admin, &name(&w.env, "doc1"), &uri(&w.env, "u"), &hash(&w.env, 1));

    // And still cannot reach ownership, because that routes through
    // `require_owner`, which ignores the provider entirely.
    assert_eq!(
        c.try_transfer_ownership(&admin, &admin, &(c.env.ledger().sequence() + 1_000)),
        Err(Ok(Error::Unauthorised))
    );
    assert_eq!(c.try_set_role_provider(&admin, &None), Err(Ok(Error::Unauthorised)));
    assert_eq!(c.owner(), w.owner);
}

// `set_max_documents` gated on `DOCUMENT` instead of `ADMIN` would pass any
// test whose caller holds `ADMIN` — which passes a `DOCUMENT` gate too. The
// distinguishing case is a caller holding `DOCUMENT` and nothing
// else.
//
// The cap bounds what a document manager may do; letting them raise it is the
// "a snapshooter cannot raise their own ceiling" rule from `snapshot-engine`.
#[test]
fn the_document_role_cannot_raise_its_own_cap() {
    let w = deploy(true);
    let c = w.client();
    let manager = Address::generate(&w.env);
    grant(&w, &manager, roles::DOCUMENT);

    // They can file documents.
    c.set_document(&manager, &name(&w.env, "doc1"), &uri(&w.env, "u"), &hash(&w.env, 1));

    // They cannot change the bound on how many they may file.
    assert_eq!(c.try_set_max_documents(&manager, &50), Err(Ok(Error::Unauthorised)));
    assert_eq!(c.max_documents(), crate::DEFAULT_MAX_DOCUMENTS);
}

#[test]
fn the_role_provider_can_be_replaced_by_the_owner() {
    let w = deploy(true);
    let c = w.client();
    c.set_role_provider(&w.owner, &None);
    assert_eq!(c.role_provider(), None);
    // And the owner is still the authority afterwards, which is what makes
    // this the power that survives a broken provider.
    c.set_document(&w.owner, &name(&w.env, "doc1"), &uri(&w.env, "u"), &hash(&w.env, 1));
}

// ---------------------------------------------------------------------------
// Authentication — `require_auth`, not merely the role check
// ---------------------------------------------------------------------------
//
// **`mock_all_auths()` makes every signature succeed**, so a suite that never
// turns it off cannot tell an authenticated call from an unauthenticated one:
// deleting `caller.require_auth()` from `accept_ownership` outright would
// leave such a suite green.
//
// `env.set_auths(&[])` clears the mocked set, so any entry point that calls
// `require_auth` fails — and one that does not, passes, which is the failure
// these tests exist to catch.

/// Assert a call failed for want of **authorisation**, not for want of a role.
///
/// The distinction matters: a contract error means the role check ran and
/// rejected — proving the opposite of what is being tested. An auth failure is
/// not a contract error, so the wrapped error's *type* is the signal.
/// The signal is the wrapped error's **type**, not the wrapper's shape.
///
/// A `Result`-returning entry point surfaces a rejected role as
/// `Err(Ok(Error::Unauthorised))`, but a `()`-returning one — the four
/// `DocumentRegistry` trait methods — surfaces *every* failure as `Err(Ok(..))`,
/// auth failures included. So the outer shape cannot distinguish them and
/// `ScErrorType::Contract` is what does: an auth failure is a `Context` error,
/// a rejected role is a `Contract` one. Mirrors `assert_void_auth_required!` in
/// `cmtat-token/tests/common/mod.rs`, for the same reason.
macro_rules! assert_auth_required {
    ($result:expr) => {
        match $result {
            Err(Ok(e)) => assert!(
                !soroban_sdk::Error::from(e).is_type(soroban_sdk::xdr::ScErrorType::Contract),
                "expected an authorisation failure, but got contract error {:?} — that \
                 proves the role check ran, not that `require_auth` was called",
                e
            ),
            Err(Err(_)) => {}
            Ok(_) => panic!("expected an authorisation failure; the call succeeded"),
        }
    };
}

#[test]
fn set_document_requires_the_callers_authorisation() {
    let w = deploy(false);
    let c = w.client();
    w.env.set_auths(&[]);
    assert_auth_required!(c.try_set_document(
        &w.owner,
        &name(&w.env, "doc1"),
        &uri(&w.env, "u"),
        &hash(&w.env, 1)
    ));
}

#[test]
fn remove_document_requires_the_callers_authorisation() {
    let w = deploy(false);
    let c = w.client();
    c.set_document(&w.owner, &name(&w.env, "doc1"), &uri(&w.env, "u"), &hash(&w.env, 1));
    w.env.set_auths(&[]);
    assert_auth_required!(c.try_remove_document(&w.owner, &name(&w.env, "doc1")));
}

#[test]
fn set_max_documents_requires_the_callers_authorisation() {
    let w = deploy(false);
    let c = w.client();
    w.env.set_auths(&[]);
    assert_auth_required!(c.try_set_max_documents(&w.owner, &5));
}

#[test]
fn transfer_ownership_requires_the_callers_authorisation() {
    let w = deploy(false);
    let c = w.client();
    let heir = Address::generate(&w.env);
    w.env.set_auths(&[]);
    assert_auth_required!(c.try_transfer_ownership(
        &w.owner,
        &heir,
        &(c.env.ledger().sequence() + 1_000)
    ));
}

// `accept_ownership` calls `require_auth` directly rather than through the shared check, so nothing
// else covers it.
#[test]
fn accept_ownership_requires_the_callers_authorisation() {
    let w = deploy(false);
    let c = w.client();
    let heir = Address::generate(&w.env);
    c.transfer_ownership(&w.owner, &heir, &(c.env.ledger().sequence() + 1_000));

    w.env.set_auths(&[]);
    assert_auth_required!(c.try_accept_ownership(&heir));
    // And the transfer did not happen.
    w.env.mock_all_auths();
    assert_eq!(c.owner(), w.owner);
}

#[test]
fn set_role_provider_requires_the_callers_authorisation() {
    let w = deploy(true);
    let c = w.client();
    w.env.set_auths(&[]);
    assert_auth_required!(c.try_set_role_provider(&w.owner, &None));
}

// ---------------------------------------------------------------------------
// Construction guard
// ---------------------------------------------------------------------------

#[test]
fn the_constructor_cannot_run_twice() {
    let w = deploy(false);
    let result = w.env.as_contract(&w.registry, || {
        DocumentRegistryContract::__constructor(w.env.clone(), w.owner.clone(), None)
    });
    assert_eq!(result, Err(Error::AlreadyInitialised));
}
