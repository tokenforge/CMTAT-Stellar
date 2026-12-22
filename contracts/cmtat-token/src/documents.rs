//! The ERC-1643 document surface, forwarding to an external registry.
//!
//! **The registry itself is `contracts/document-registry`**, a separate
//! deployable. This file is the token's half: the same six functions
//! `DocumentEngineModule.sol` puts on the token, each forwarding to the
//! configured registry.
//!
//! No spec item covers any of this. Spec §4.1's optional "'Document' module,
//! which calls an IERC-1643 'engine' for document management" is the nearest
//! thing, and it is not one of the 42. The *mandatory* document reference —
//! equivalency ID 2 — is [`attributes`](crate::attributes)' `terms()` and has
//! nothing to do with this file.
//!
//! # Why the token keeps this surface at all
//!
//! The registry lives outside the token; that does not mean the token
//! keeps nothing. CMTA's own external-engine variant keeps **the entire
//! ERC-1643 surface on the token** and forwards each call, and this is that
//! shape rather than a thinner one, because the reference's reason for it is
//! sound on Soroban too: ERC-1643 is a *per-contract* interface, and an
//! integrator watching a token for document changes should not have to
//! discover a second address to watch.
//!
//! Hence the re-emission. `set_document` and `remove_document` publish
//! `DocumentUpdated` / `DocumentRemoved` **on the token's address** after
//! forwarding, and the registry publishes its own on its address. Both are
//! intended; the reference says so in a source comment:
//!
//! > "Persist in the engine (which reverts on invalid input, e.g. the zero
//! > name), then re-emit the standard ERC-1643 event on the token's own
//! > address. ERC-1643 is a per-contract interface and integrators subscribe
//! > to the token that exposes {setDocument}; without this re-emission the
//! > update would only be observable on the engine's address. The engine also
//! > emits, on its own address."
//!
//! # Validation lives in the registry, not here
//!
//! The zero-name rejection, the cap and the role check all run in the
//! registry, and this file does not duplicate them — the reference does the
//! same, forwarding and letting the engine revert. Two consequences worth
//! knowing before reading the bodies:
//!
//! - **The `caller` is authenticated twice on the write paths.** The token's
//!   `require_role` proves the call is theirs and checks `DOCUMENT` *in the
//!   token's* authority structure; the registry then checks `DOCUMENT` in its
//!   own, which may be a different owner and a different provider. A caller
//!   writing a document needs the role on both. That is a genuine consequence
//!   of the registry being independently owned.
//!
//!   ⚠ **This is a property of the write paths only.** It would be vacuous
//!   were `set_document_registry` itself gated on `DOCUMENT`: a caller who
//!   lacked standing in the registry could simply point the token at one where
//!   they had it. That swap requires `ADMIN` — see the comment on
//!   `set_document_registry` — which is what makes the sentence above true.
//! - **Errors surface as the registry's codes**, not the token's, for anything
//!   the registry rejects. `remove_document` is the one exception: it must read
//!   the document before deleting it anyway, so it raises the token's own
//!   [`Error::DocumentNotFound`] rather than forwarding a call that would
//!   certainly trap.

use soroban_sdk::{contractimpl, Address, BytesN, Env, String, Vec};

use cmtat_types::{roles, DocumentRegistryClient, RegistryDocument};

use crate::errors::Error;
use crate::storage::{get_instance, set_instance, InstanceKey};
use crate::{auth, events, ttl, CmtatToken, CmtatTokenArgs, CmtatTokenClient};

/// The configured registry, if any.
///
/// Absent is a normal state: documents are optional, and a token deployed
/// without a registry answers `get_document` with `None` and rejects the
/// writes.
pub fn configured(e: &Env) -> Option<Address> {
    get_instance::<Option<Address>>(e, &InstanceKey::DocumentRegistry).flatten()
}

fn client(e: &Env) -> Result<DocumentRegistryClient<'_>, Error> {
    let registry = configured(e).ok_or(Error::DocumentRegistryNotSet)?;
    Ok(DocumentRegistryClient::new(e, &registry))
}

#[contractimpl]
impl CmtatToken {
    /// The document registered under `name`, or `None`.
    ///
    /// `None` both when no registry is attached and when the registry holds no
    /// such document — the two are indistinguishable here deliberately, as
    /// they are in the reference, which returns empty values in both cases.
    pub fn get_document(e: Env, name: BytesN<32>) -> Option<RegistryDocument> {
        ttl::extend_instance(&e);
        let registry = configured(&e)?;
        DocumentRegistryClient::new(&e, &registry).get_document(&name)
    }

    /// Every registered document name. Empty when no registry is attached.
    pub fn all_documents(e: Env) -> Vec<BytesN<32>> {
        ttl::extend_instance(&e);
        match configured(&e) {
            Some(registry) => DocumentRegistryClient::new(&e, &registry).all_documents(),
            None => Vec::new(&e),
        }
    }

    // `caller` stays first although OpenZeppelin's `DocumentManager` puts
    // `operator` last: the rest of its surface differs too, so the order alone
    // would buy no compatibility.
    /// Register a document in the attached registry, or update an existing
    /// one. `DOCUMENT` role, **here and in the registry**.
    ///
    /// Rejects when no registry is attached; the registry additionally rejects
    /// the all-zero name, an over-long uri, and a new document beyond its cap.
    pub fn set_document(
        e: Env,
        caller: Address,
        name: BytesN<32>,
        uri: String,
        hash: BytesN<32>,
    ) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &caller, roles::DOCUMENT)?;

        client(&e)?.set_document(&caller, &name, &uri, &hash);
        events::DocumentUpdated { name: name.clone(), uri, hash }.publish(&e);
        events::DocumentFiled { caller, name, removed: false }.publish(&e);
        Ok(())
    }

    /// Remove a document from the attached registry. `DOCUMENT` role, **here
    /// and in the registry**.
    ///
    /// Rejects when no registry is attached or the document is not registered.
    pub fn remove_document(e: Env, caller: Address, name: BytesN<32>) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &caller, roles::DOCUMENT)?;

        let client = client(&e)?;
        // Read before removing: `DocumentRemoved` carries the removed values,
        // and reading afterwards would emit an empty payload. The reference
        // does exactly this, and its comment gives the same reason.
        //
        // The `ok_or` is where this diverges from the reference by one step:
        // there, a missing document is caught by the engine's own revert on the
        // forwarded call. Catching it here costs nothing extra — the read has
        // already happened — and surfaces a token error code rather than a
        // trap from another contract.
        let document = client.get_document(&name).ok_or(Error::DocumentNotFound)?;
        client.remove_document(&caller, &name);

        events::DocumentRemoved { name: name.clone(), uri: document.uri, hash: document.hash }
            .publish(&e);
        events::DocumentFiled { caller, name, removed: true }.publish(&e);
        Ok(())
    }

    // These two exist *because* `all_documents` fails wholesale if any single
    // entry has archived — so an integrator working from the token's surface,
    // which is the surface the
    // forwarding design exists to give them, would meet that failure with no
    // recovery route and have to go find the second address anyway.
    /// How many documents the attached registry holds. Zero when none is
    /// attached.
    pub fn document_count(e: Env) -> u32 {
        ttl::extend_instance(&e);
        match configured(&e) {
            Some(registry) => DocumentRegistryClient::new(&e, &registry).document_count(),
            None => 0,
        }
    }

    // Reads one entry where `all_documents` reads them all, which is what
    // makes an index-by-index restore walk possible.
    /// The document name at `index`, or `None`. Use with
    /// [`Self::document_count`] to walk an archived registry one entry at a
    /// time.
    pub fn document_name_at(e: Env, index: u32) -> Option<BytesN<32>> {
        ttl::extend_instance(&e);
        let registry = configured(&e)?;
        DocumentRegistryClient::new(&e, &registry).document_name_at(&index)
    }

    /// The attached document registry, if any.
    pub fn document_registry(e: Env) -> Option<Address> {
        ttl::extend_instance(&e);
        configured(&e)
    }

    // **`ADMIN`, not `DOCUMENT` — and this is a deliberate divergence.**
    //
    // The reference gates `setDocumentEngine` on the same `onlyDocumentManager`
    // modifier as `setDocument` and `removeDocument`. We separate them, because
    // this workspace draws a line the reference does not need to:
    //
    // - `set_rule_engine` is `RULE_ENGINE_MANAGER`, "separated from `ADMIN`
    //   because swapping the engine swaps the whole compliance policy,
    //   not just one privileged operation";
    // - `set_max_pending_snapshots` is `ADMIN` rather than `SNAPSHOOTER` "so a
    //   snapshooter cannot raise their own ceiling".
    //
    // The authority to change the machinery is kept apart from the authority
    // to use it. Gated on `DOCUMENT`, this entry point would break that: a
    // compliance officer granted `DOCUMENT` to file annual reports — and
    // deliberately granted nothing on the registry — could deploy their own
    // registry, point the token at it, and have `get_document` serve their
    // documents as the issuer's, detaching the real one and its
    // contract-stamped `last_modified` evidence with a single call.
    //
    // The reason it reaches further here than in the reference is our own
    // topology: there the engine trusts its token, so "document manager" is one
    // authority. We gave the registry an independent owner precisely so it
    // would not be — and that separation is what a `DOCUMENT`-gated swap
    // discards.
    //
    // **What this does and does not buy, stated exactly.** `ADMIN` subsumes
    // every role, so the split holds against a `DOCUMENT`-only holder and
    // **not** against an admin: a token `ADMIN` with no standing in the
    // registry can point the token at one they own and then write to it, since
    // the write gate admits them by the same fallback.
    //
    // That is the intended model rather than a gap — an admin changes where
    // documents live, a document filer files documents — and an admin can
    // already `upgrade` the token's wasm, so they are not a party this
    // separates against. It is written down because the split is easy to read
    // as general, and it is not. A dedicated `DOCUMENT_REGISTRY_MANAGER` would
    // make it general and match `set_rule_engine` exactly; the token keeps
    // the simpler model, with `ADMIN` alone setting the registry.
    //
    // Pinned in both directions: `the_document_role_cannot_swap_the_registry`
    // and `admin_reaches_the_write_gate_by_the_admin_fallback`.
    /// Attach, replace or remove the document registry. **`ADMIN` role** —
    /// `DOCUMENT` does not confer it. Rejects a set that changes nothing.
    pub fn set_document_registry(
        e: Env,
        caller: Address,
        registry: Option<Address>,
    ) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &caller, roles::ADMIN)?;

        // Matches the reference's `CMTAT_DocumentEngineModule_SameValue`, and
        // matches `set_rule_engine`'s own reasoning: the harm is not the
        // redundant write but the event, which is how an indexer learns the
        // document source changed. Re-emitting it for a set that changed
        // nothing reports a change that did not happen. Covers `None` ->
        // `None` as well as an unchanged address.
        if configured(&e) == registry {
            return Err(Error::DocumentRegistryUnchanged);
        }

        set_instance(&e, &InstanceKey::DocumentRegistry, &registry);
        events::DocumentRegistrySet { caller, registry }.publish(&e);
        Ok(())
    }
}
