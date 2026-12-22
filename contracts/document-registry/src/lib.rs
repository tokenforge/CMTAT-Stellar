//! ERC-1643 document registry — a prospectus, a key information document,
//! annual reports: the documents an issuer accumulates over an instrument's
//! life, each a name, URI and hash.
//!
//! **Beyond the spec, and deliberately so.** No numbered CMTAT functionality
//! covers this. Spec §4.1 mentions an optional "'Document' module, which calls
//! an IERC-1643 'engine' for document management"; the *mandatory* document
//! reference — equivalency ID 2, the single "reference to any legally required
//! documentation" — is `cmtat-token`'s `terms()` and is unaffected by anything
//! here. The two readings are separate; do not conflate them.
//!
//! Adapted from the reference's `DocumentERC1643Module.sol` (MPL-2.0) for the
//! semantics, and from OpenZeppelin stellar-contracts,
//! packages/tokens/src/rwa/extensions/doc_manager/ (MIT) for the Soroban
//! shape. https://github.com/CMTA/CMTAT ·
//! https://github.com/OpenZeppelin/stellar-contracts
//!
//! # A separate deployable, and what that does and does not mean
//!
//! The registry lives outside `cmtat-token` because documents have no
//! hot path — no transfer, mint or burn touches them — and they change more
//! often than the token does. CMTA ships **both** an in-contract module and an
//! external engine, so this is a placement choice, not a divergence, and
//! `reference-divergence.md` carries no row for it.
//!
//! ⚠ **The re-emission guarantee is conditional, and the condition is
//! operational rather than enforced.** This registry has no binding to a
//! token: its `set_document` / `remove_document` are public entry points that
//! authenticate `caller` against *this contract's* authority and nothing else.
//! So a registry `DOCUMENT` holder can write here directly, and the token then
//! serves that document with no token-side event ever emitted — which is
//! exactly the observability gap the re-emission exists to close.
//!
//! The reference does not answer this, and it is worth being precise about
//! why: **CMTA ships no production document engine.** The only implementation
//! in the repository is `DocumentEngineMock`, whose access control is a
//! deliberate no-op — *"in the engine-delegation flow the CMTAT token already
//! enforces `DOCUMENT_ENGINE_ROLE` before forwarding to the engine, and tests
//! may also call the engine directly"* — and which says of itself "not
//! suitable for production". Direct writes are *more* freely available there
//! than here, so this is not a divergence and ours is the stricter of the two.
//!
//! What it is not is a guarantee. There is no token binding (the shape
//! `rule-whitelist` uses for its executor), so an issuer who wants every
//! document change observable on the token must grant `DOCUMENT` here only to
//! the parties who go through the token.
//!
//! What it does *not* mean is that the token has no document surface.
//! `DocumentEngineModule.sol` — CMTA's own external-engine variant — keeps the
//! entire ERC-1643 surface on the token and forwards each call here, and
//! `cmtat-token/src/documents.rs` does the same. An integrator subscribes to
//! the token, so the token re-emits `DocumentUpdated` and `DocumentRemoved` on
//! its own address; this contract emits them on its address as well. **Both
//! emissions are intended.** The reference's comment gives the reason:
//! "ERC-1643 is a per-contract interface and integrators subscribe to the
//! token that exposes {setDocument}; without this re-emission the update would
//! only be observable on the engine's address."
//!
//! # Two places the two sources disagree, and how each was settled
//!
//! `CONTRIBUTING.md`'s order of authority decides both: CMTA governs *what* this
//! does, OpenZeppelin governs *how* it is written in Rust.
//!
//! - **A missing document does not revert.** OpenZeppelin's `get_document`
//!   panics `DocumentNotFound`; `draft-IERC1643.sol` states that "a missing
//!   document yields empty values and does not revert", and CMTA's suite
//!   asserts it twice. Ours returns `Option<RegistryDocument>` — CMTA's
//!   behaviour in this workspace's encoding for absence, following D-26:
//!   `Option` over an `address(0)` sentinel. An empty-value sentinel
//!   would additionally be unable to distinguish a missing document from one
//!   registered with an empty URI.
//! - **`DocumentRemoved` carries the removed values.** OpenZeppelin's event
//!   carries only the name. CMTA's carries name, uri and hash, and
//!   `testRemoveDocumentEmitsDocumentRemoved` asserts the payload — an indexer
//!   told only *that* a document went cannot record *which*. Hence the
//!   read-before-delete in [`DocumentRegistryContract::remove_document`].
//!
//! # Bind it, or the token's document surface fails closed
//!
//! Deploying this contract is not enough. The token must be pointed at it:
//!
//! ```text
//! token.set_document_registry(registry)
//! ```
//!
//! Omit that and the token's `set_document` raises `DocumentRegistryNotSet`
//! and its `get_document` returns `None` — fail-closed, and far milder than
//! the `ExecutorNotSet` outage a missed `rule.bind_executor` causes, since no
//! transfer depends on it. It is in the runbook's binding checklist all the
//! same (`docs/runbook.md` §3).

#![no_std]

mod auth;
mod errors;
pub(crate) mod storage;

#[cfg(test)]
mod test;

pub use errors::Error;
pub use storage::{DEFAULT_MAX_DOCUMENTS, MAX_DOCUMENTS_CEILING, MAX_URI_LEN};

use soroban_sdk::{contract, contractevent, contractimpl, Address, BytesN, Env, String, Vec};

use cmtat_types::{roles, DocumentRegistry, RegistryDocument};

// The ownership events are `cmtat_types::ownership`'s, shared by the four
// contracts that hand over ownership.
pub use cmtat_types::ownership::{
    OwnershipTransferProposed, OwnershipTransferred, RoleProviderSet,
};

#[contract]
pub struct DocumentRegistryContract;

#[contractimpl]
impl DocumentRegistryContract {
    // A constructor rather than a separate `initialize()` — no window in
    // which the contract exists, is reachable, and has no owner.
    /// Deploy-time construction.
    ///
    /// * `owner` — the built-in authority, used when `role_provider` is `None`
    ///   or does not recognise the caller.
    /// * `role_provider` — optional. `None` means the owner is the sole
    ///   authority.
    pub fn __constructor(
        e: Env,
        owner: Address,
        role_provider: Option<Address>,
    ) -> Result<(), Error> {
        if storage::is_initialised(&e) {
            return Err(Error::AlreadyInitialised);
        }

        storage::set_instance(&e, &storage::InstanceKey::Owner, &owner);
        storage::set_instance(&e, &storage::InstanceKey::RoleProvider, &role_provider);
        storage::extend_instance(&e);

        Constructed { owner, role_provider }.publish(&e);
        Ok(())
    }

    // -----------------------------------------------------------------------
    // The document cap
    // -----------------------------------------------------------------------

    /// The cap on registered documents. 100 until changed.
    pub fn max_documents(e: Env) -> u32 {
        storage::extend_instance(&e);
        storage::max_documents(&e)
    }

    /// Set the cap on registered documents. `ADMIN` role.
    ///
    /// Rejects zero, a cap below the number already registered, and anything
    /// above 190 — beyond which `all_documents` could not be read inside one
    /// transaction's footprint.
    pub fn set_max_documents(e: Env, caller: Address, max: u32) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::ADMIN)?;

        // Three guards, mirroring `rule-engine`'s `set_max_rules` (D-33) and
        // `snapshot-engine`'s `set_max_pending_snapshots` (D-39) guard for guard.
        // Zero would disable the registry rather than bound it.
        if max == 0 {
            return Err(Error::MaxDocumentsZeroNotAllowed);
        }
        if max > MAX_DOCUMENTS_CEILING {
            return Err(Error::MaxDocumentsAboveCeiling);
        }
        if max < storage::count(&e) {
            return Err(Error::MaxDocumentsBelowCurrentCount);
        }

        storage::set_max_documents(&e, max);
        MaxDocumentsSet { caller, max }.publish(&e);
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Recovery from archival
    // -----------------------------------------------------------------------
    //
    // **`all_documents` is not a recovery path, and that is the whole reason
    // this exists.** It reads every entry in one call, so if any single one has
    // archived the call fails at footprint resolution — and without this it
    // would be the *only* route from `count` to a name.
    //
    // The consequence: the names needed to build a restore footprint exist only
    // inside the archived entries, so an operator without an off-chain copy
    // could enumerate nothing, restore nothing, and have no on-chain way out.
    // The registry has no `upgrade` entry point (`auth.rs`), so there is no
    // second chance either.
    //
    // One index at a time is the answer. Each call touches a single entry, so a
    // caller can walk `0..document_count()` and restore whichever indices fail
    // individually — which is exactly what a client's restore loop needs, and
    // what `all_documents` cannot offer at any registry size.

    // -----------------------------------------------------------------------
    // Authorisation surface — mirrors `cmtat-token` and the vault
    // -----------------------------------------------------------------------

    /// The built-in owner.
    pub fn owner(e: Env) -> Result<Address, Error> {
        storage::extend_instance(&e);
        auth::owner(&e)
    }

    /// The address offered ownership, while the offer is open. An expired
    /// offer reads as none.
    pub fn pending_owner(e: Env) -> Option<Address> {
        storage::extend_instance(&e);
        auth::pending_owner(&e)
    }

    /// The configured role provider, if any.
    pub fn role_provider(e: Env) -> Option<Address> {
        storage::extend_instance(&e);
        auth::role_provider(&e)
    }

    /// True if `account` holds `role_id` here. Public and unauthenticated.
    pub fn has_role(e: Env, account: Address, role_id: u64) -> bool {
        storage::extend_instance(&e);
        auth::has_role(&e, &account, role_id)
    }

    /// Offer ownership to `new_owner` until the ledger `live_until_ledger`.
    /// Owner only. Nothing changes until they accept; a `live_until_ledger` of
    /// 0 withdraws the offer to `new_owner`.
    pub fn transfer_ownership(
        e: Env,
        caller: Address,
        new_owner: Address,
        live_until_ledger: u32,
    ) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::propose_owner(&e, &caller, &new_owner, live_until_ledger)
    }

    /// Accept a proposed ownership transfer. Step two of two.
    pub fn accept_ownership(e: Env, caller: Address) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::accept_ownership(&e, &caller)
    }

    /// Attach, replace or remove the role provider. Owner-gated.
    pub fn set_role_provider(
        e: Env,
        caller: Address,
        provider: Option<Address>,
    ) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::set_role_provider(&e, &caller, provider)
    }
}

// ---------------------------------------------------------------------------
// The ERC-1643 surface itself, as `cmtat_types::DocumentRegistry`
// ---------------------------------------------------------------------------
//
// Implemented through the shared trait rather than as four inherent functions,
// so the signatures the token's `DocumentRegistryClient` calls cannot drift
// from the ones this contract exports: a change here that the client does not
// match fails to compile rather than failing at run time on a live deployment.
// The same reason `rule-whitelist` implements `cmtat_types::Rule`.

#[contractimpl]
impl DocumentRegistry for DocumentRegistryContract {
    /// The document registered under `name`, or `None` if there is none.
    ///
    /// Does not revert on an unregistered name — see the module documentation.
    fn get_document(e: Env, name: BytesN<32>) -> Option<RegistryDocument> {
        storage::extend_instance(&e);
        let index = storage::index_of(&e, &name)?;
        storage::entry(&e, index).map(|(_, document)| document)
    }

    /// Every registered document name, in storage order.
    ///
    /// Storage order, not insertion order: removing a document moves the last
    /// one into the freed slot.
    ///
    /// Reads one entry per document. If any has archived, this call cannot
    /// execute at all — use [`Self::document_name_at`] to recover the names one
    /// at a time and restore them.
    fn all_documents(e: Env) -> Vec<BytesN<32>> {
        storage::extend_instance(&e);
        let count = storage::count(&e);
        let mut names = Vec::new(&e);
        for index in 0..count {
            if let Some((name, _)) = storage::entry(&e, index) {
                // Refresh the `Index` key too, not only the `Entry`.
                //
                // Enumeration is the natural read pattern and the one the token
                // forwards. Touching only half of each record, a registry that
                // is only ever enumerated would keep every `Entry` alive
                // indefinitely while every `Index` aged out — leaving
                // `all_documents` listing names that `get_document`,
                // `set_document` and `remove_document` could not reach without
                // an off-chain restore.
                //
                // `storage.rs` calls the name/index duplication "one
                // duplication the swap-and-pop keeps in step deliberately";
                // the TTLs have to be kept in step as well.
                storage::touch_index(&e, &name);
                names.push_back(name);
            }
        }
        names
    }

    // `caller` stays first although OpenZeppelin's `DocumentManager` puts
    // `operator` last: the rest of its surface differs too, so its order alone
    // would not make its client work here.
    /// Register a new document or update an existing one. `DOCUMENT` role.
    ///
    /// `last_modified` is stamped by the contract. Rejects the all-zero name,
    /// and rejects a new document once `max_documents` are registered —
    /// updating an existing one is always permitted.
    fn set_document(e: Env, caller: Address, name: BytesN<32>, uri: String, hash: BytesN<32>) {
        storage::extend_instance(&e);
        unwrap(&e, set_document_inner(&e, caller, name, uri, hash));
    }

    /// Remove a registered document. `DOCUMENT` role.
    ///
    /// Rejects a name that is not registered. Emits the removed document's
    /// uri and hash, read before the deletion.
    fn remove_document(e: Env, caller: Address, name: BytesN<32>) {
        storage::extend_instance(&e);
        unwrap(&e, remove_document_inner(&e, caller, name));
    }

    /// How many documents are registered. Indices run `0..document_count()`.
    fn document_count(e: Env) -> u32 {
        storage::extend_instance(&e);
        storage::count(&e)
    }

    /// The name stored at `index`, or `None` if the index is out of range.
    ///
    /// Reads exactly one entry, unlike [`Self::all_documents`] — so a caller
    /// recovering an archived registry can walk the indices and restore them
    /// one by one. Indices are not stable across removals.
    fn document_name_at(e: Env, index: u32) -> Option<BytesN<32>> {
        storage::extend_instance(&e);
        let (name, _) = storage::entry(&e, index)?;
        // Both halves, exactly as `all_documents` does.
        //
        // This function is documented as the archival **recovery** path.
        // Refreshing only the `Entry`, an operator walking `0..document_count()`
        // to rebuild a restore footprint would refresh every `Entry` and let
        // every `Index` age out, manufacturing the unreachable-names state they
        // were recovering from.
        storage::touch_index(&e, &name);
        Some(name)
    }
}

// `cmtat_types::DocumentRegistry`'s two writes return `()` rather than
// `Result`, because the generated client is what the token calls and a
// cross-contract failure surfaces as a trap either way. The bodies are written
// as `Result` regardless — an early `?` is how every other contract here
// expresses a guard — and this converts at the boundary. `panic_with_error!`
// preserves the contract error code, so a caller still sees
// `DocumentNotFound` rather than an opaque trap.
fn unwrap(e: &Env, result: Result<(), Error>) {
    if let Err(error) = result {
        soroban_sdk::panic_with_error!(e, error);
    }
}

fn set_document_inner(
    e: &Env,
    caller: Address,
    name: BytesN<32>,
    uri: String,
    hash: BytesN<32>,
) -> Result<(), Error> {
    auth::require_role(e, &caller, roles::DOCUMENT)?;

    // The reference's `require(name != bytes32(0), ERC1643InvalidName())`.
    // Unlike the zero-*address* cases skipped throughout the ported suites,
    // `BytesN<32>` has a constructible all-zero value, so this guard is
    // reachable and its reference test ports for real.
    if name == BytesN::from_array(e, &[0u8; 32]) {
        return Err(Error::InvalidDocumentName);
    }
    // Bounds the axis that actually binds — see `MAX_URI_LEN`. The document
    // count cap alone does not keep `all_documents` executable.
    if uri.len() > storage::MAX_URI_LEN {
        return Err(Error::UriTooLong);
    }

    let last_modified = e.ledger().timestamp();
    let document = RegistryDocument { uri, hash, last_modified };

    match storage::index_of(e, &name) {
        // An update. Never bounded by the cap: refusing to update a
        // prospectus because the registry is full would be a worse failure
        // than the one the cap exists to prevent.
        Some(index) => storage::set_entry(e, index, &name, &document),
        None => {
            let count = storage::count(e);
            if count >= storage::max_documents(e) {
                return Err(Error::TooManyDocuments);
            }
            storage::set_entry(e, count, &name, &document);
            storage::set_index(e, &name, count);
            storage::set_count(e, count + 1);
        }
    }

    DocumentUpdated { name: name.clone(), uri: document.uri, hash: document.hash }.publish(e);
    DocumentFiled { caller, name, removed: false }.publish(e);
    Ok(())
}

fn remove_document_inner(e: &Env, caller: Address, name: BytesN<32>) -> Result<(), Error> {
    auth::require_role(e, &caller, roles::DOCUMENT)?;

    let index = storage::index_of(e, &name).ok_or(Error::DocumentNotFound)?;
    // Read before deleting: `DocumentRemoved` carries the removed values, and
    // the reference asserts the payload. Reading afterwards would emit an
    // empty one.
    let (_, document) = storage::entry(e, index).ok_or(Error::DocumentNotFound)?;

    // Swap-and-pop, from OpenZeppelin's `remove_document`: move the last entry
    // into the freed slot so indices stay contiguous `0..count` and removal
    // stays O(1). `all_documents` depends on that contiguity, and the
    // reference does the same thing to its `_documentNames` array.
    let last = storage::count(e) - 1;
    if index != last {
        let (last_name, last_document) = storage::entry(e, last).ok_or(Error::DocumentNotFound)?;
        storage::set_entry(e, index, &last_name, &last_document);
        storage::set_index(e, &last_name, index);
    }
    storage::remove_entry(e, last);
    storage::remove_index(e, &name);
    storage::set_count(e, last);

    DocumentRemoved { name: name.clone(), uri: document.uri, hash: document.hash }.publish(e);
    DocumentFiled { caller, name, removed: true }.publish(e);
    Ok(())
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

/// `["constructed"]`, data `{ owner, role_provider }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Constructed {
    pub owner: Address,
    pub role_provider: Option<Address>,
}

// Matches the reference's `DocumentUpdated(bytes32 indexed name, string uri,
// bytes32 documentHash)` field for field. OpenZeppelin's carries a `timestamp`
// as well; dropped, because `last_modified` is readable from the document and
// D-20's precedent is that attribute events carry their payload once.
/// `["document_updated", name]`, data `{ uri, hash }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DocumentUpdated {
    #[topic]
    pub name: BytesN<32>,
    pub uri: String,
    pub hash: BytesN<32>,
}

// Carries the removed values, matching the reference. OpenZeppelin's carries
// only the name — see the module documentation for why that is the wrong half
// to keep.
/// `["document_removed", name]`, data `{ uri, hash }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DocumentRemoved {
    #[topic]
    pub name: BytesN<32>,
    pub uri: String,
    pub hash: BytesN<32>,
}

// The registry's half — see `cmtat-token/src/events.rs`'s `DocumentFiled`
// for the reasoning. ERC-1643's two events keep their exact shape; the actor
// rides alongside, as D-16 does for enforcement.
/// `["document_filed", caller, name]`, data `{ removed }`. Accompanies
/// `DocumentUpdated`/`DocumentRemoved` on this contract's own address.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DocumentFiled {
    #[topic]
    pub caller: Address,
    #[topic]
    pub name: BytesN<32>,
    pub removed: bool,
}

/// `["max_documents_set", caller]`, data `{ max }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MaxDocumentsSet {
    #[topic]
    pub caller: Address,
    pub max: u32,
}
