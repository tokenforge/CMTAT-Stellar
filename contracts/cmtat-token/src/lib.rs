//! CMTAT security token for Stellar / Soroban.
//!
//! Implements the CMTAT Framework Functional Specifications (June 2026), whose
//! 42 numbered functionalities are the acceptance criterion. Every public
//! function maps to a numbered item or is documented as a platform-specific
//! addition; `docs/conformance.md` holds the map.
//!
//! # What is in here
//!
//! The mandatory modules — Base (items 1-11) and Enforcement (items 12-14) —
//! and every optional module that belongs in the token rather than beside it:
//! debt (33-36), ERC-20 enforcement (37-42), and the ERC-1643 forwarding
//! surface, plus the attachment points for the two engines.
//!
//! What is **not** here: snapshot (15-20) is `snapshot-engine` and the
//! token keeps only `snapshot_engine` / `set_snapshot_engine`; distribution
//! (27-32) is the vault; roles (24-26) are `access.rs` and, as a replacement,
//! the provider; the rules behind items 21-23 are separate deployables.
//!
//! `docs/conformance.md` maps every entry point below to its spec item or
//! records it as a platform-specific addition, and is the register to trust
//! over this comment.
//!
//! # How the ABI is composed
//!
//! Rust has no implementation inheritance, so the reference's module chain has
//! no equivalent. What Soroban offers instead is that **the union of several
//! `#[contractimpl]` blocks forms the exported interface** — so each module
//! adds its own block against the same `CmtatToken` type, in its own file,
//! without reopening anyone else's. The SEP-41 surface is
//! `impl TokenInterface for CmtatToken`, taking the signatures from the SDK's
//! own trait so that signature compatibility is enforced by the compiler
//! rather than by review.
//!
//! # Two argument orders, and which one a function takes
//!
//! These functions have OpenZeppelin's RWA token's signature exactly — name,
//! argument names, argument order — with the authorising `operator` **last**:
//! `mint`, `batch_mint`, `batch_burn`, `forced_transfer`,
//! `batch_forced_transfer`, `set_address_frozen`, `batch_set_address_frozen`,
//! `freeze_partial_tokens`, `unfreeze_partial_tokens` and their batch forms;
//! so do `is_frozen`, `get_frozen_tokens` and `batch_transfer`, which has the
//! sender first because the sender is the authorising party. That token is
//! the shape T-REX (ERC-3643) tooling on Stellar is written against, so an
//! issuer's existing systems call these unchanged.
//!
//! ⚠ `batch_transfer` matches in signature only. The RWA token's lets any
//! holder send their own tokens; ours requires `MINTER`, as the reference's
//! `batchTransfer` does (`ERC20MintModule`, `onlyMinter`). A holder calling it
//! through T-REX tooling is rejected with `Unauthorised`.
//!
//! The access-control surface — `has_role`, `grant_role`, `revoke_role`,
//! `renounce_role`, `set_role_admin`, `get_role_member` and the rest, the admin
//! handover and their events — has OpenZeppelin's signatures too: the role
//! argument is a `Symbol` name and `has_role` returns an `Option<u32>`
//! (`access.rs`).
//!
//! `upgrade(new_wasm_hash, operator)` has the signature of OpenZeppelin's
//! `Upgradeable` trait (`contract-utils`), so an upgrader or governance
//! contract written against its `UpgradeableClient` calls this one unchanged.
//!
//! Two that the RWA token also exports do **not** match, each for a reason
//! that outranks it:
//!
//! - `burn` is SEP-41's holder burn, `burn(from, amount)`. The RWA token's
//!   `burn(user_address, amount, operator)` is our `issuer_burn` (divergence
//!   D-14).
//! - SEP-41's own functions keep SEP-41's argument names — `balance(id)`,
//!   `approve(from, ..)`, `allowance(from, spender)` — where the RWA token
//!   renames them `account` and `owner`. Positional callers are unaffected;
//!   a client that passes these by name does not match.
//!
//! Every other role-gated function takes the authorising `caller` **first**.
//! Two have an OpenZeppelin counterpart and still do not match it:
//!
//! - `issuer_burn` is the RWA token's `burn`, above. The names differ, so
//!   moving `caller` to the end would match nothing.
//! - `set_document` and `remove_document` correspond to the `DocumentManager`
//!   trait of OpenZeppelin's document-manager extension, whose argument names,
//!   `Document` struct and events differ from the CMTA shapes these follow. An
//!   order matching on its own would not let that trait's client use them.
//!
//! No other has an OpenZeppelin counterpart.
//! `variant_wasm.rs` pins the matching signatures against the compiled wasm.

#![no_std]

mod access;
mod allowance;
mod attributes;
mod auth;
mod balance;
mod config;
mod deactivate;
// Items 33-36. The one numbered module the reference itself ships both in-token
// (`deployment/debt/`) and as a separate engine (`CMTA/DebtEngine`), which is
// what makes it a variant axis rather than a divergence.
#[cfg(feature = "debt")]
mod debt;
// The ERC-1643 forwarding surface and the ERC-7551 document attributes. Both
// are Standard's: the reference reaches `CMTATBaseDocument` through
// `2_CMTATBaseAccessControl`, which `CMTATBaseCore` — Light — does not inherit.
#[cfg(feature = "standard")]
mod documents;
mod enforcement;
mod errors;
mod events;
mod forced;
mod freeze;
mod issuance;
// `ERC20EnforcementModule` — items 38-41. Standard's: `CMTATBaseCommon`
// inherits it and `CMTATBaseCore` does not, which is the same line the
// reference draws. The frozen *accounting* the
// forced paths rely on lives in `balance.rs`, not here, so Light keeps a
// coherent active balance without this module's entry points.
#[cfg(feature = "standard")]
mod partial_freeze;
mod pause;
mod preflight;
mod rule_engine;
mod sep41;
mod snapshot_engine;
mod state;
mod storage;
mod ttl;
mod validate;

#[cfg(all(test, feature = "standard", feature = "debt"))]
mod storage_layout;
#[cfg(test)]
mod test;

pub use config::Document;
#[cfg(feature = "debt")]
pub use config::{CreditEvents, CurrencyContract, DebtIdentifier, DebtInformation, DebtInstrument};
pub use config::{TokenAttributes, TokenConfig};
pub use errors::Error;
pub use storage::{CONTRACT_VERSION, STORAGE_VERSION};

use soroban_sdk::{contract, contractimpl, Address, BytesN, ContractExecutable, Env, String};

use config::MAX_DECIMALS;
use storage::{set_instance, InstanceKey};

#[contract]
pub struct CmtatToken;

#[contractimpl]
impl CmtatToken {
    // A constructor rather than a separate `initialize()` call: there is then
    // no window in which the contract exists, is reachable, and has no owner.
    // For a security token that window is not a theoretical concern, and
    // `permission55` already takes this shape.
    //
    // `decimals` is made irrevocable here because changing it on a live
    // security token would reinterpret every balance already recorded.
    //
    // `config` lets the issuer choose wherever the spec delegates a choice;
    // [`TokenConfig::reference_default`] matches CMTAT Solidity in
    // every behaviour reachable through it.
    /// Deploy-time construction.
    ///
    /// # Arguments
    ///
    /// * `owner` — the admin. Required. It holds every role while no role
    ///   provider is attached, grants the others, and is the upgrade authority
    ///   always.
    /// * `role_provider` — optional. The `p55-adapter` in a normal
    ///   deployment; `None` for a mandatory-modules-only token.
    /// * `attributes` — name, symbol, `decimals`, `token_id`. **`decimals`
    ///   is irrevocable.**
    /// * `config` — the issuer's choices where the spec delegates one.
    pub fn __constructor(
        e: Env,
        owner: Address,
        role_provider: Option<Address>,
        attributes: TokenAttributes,
        config: TokenConfig,
    ) -> Result<(), Error> {
        if storage::is_initialised(&e) {
            return Err(Error::AlreadyInitialised);
        }
        if attributes.decimals > MAX_DECIMALS {
            return Err(Error::InvalidDecimals);
        }
        // Without this the setters' cap would be decorative: a token could be
        // born with a 60 KiB name and no entry point could ever shrink the
        // instance entry back. See `config::MAX_STRING_LEN`.
        attributes.require_string_lens()?;

        set_instance(&e, &InstanceKey::StorageVersion, &STORAGE_VERSION);
        set_instance(&e, &InstanceKey::Owner, &owner);
        set_instance(&e, &InstanceKey::RoleProvider, &role_provider);
        set_instance(&e, &InstanceKey::Attributes, &attributes);
        set_instance(&e, &InstanceKey::Config, &config);
        ttl::extend_instance(&e);

        events::Constructed {
            owner,
            role_provider,
            decimals: attributes.decimals,
            pause_affects_mint: config.pause_affects_mint,
            pause_affects_burn: config.pause_affects_burn,
            allow_self_burn: config.allow_self_burn,
            wasm_hash: own_wasm_hash(&e),
        }
        .publish(&e);
        // The attributes' own change events, so a consumer following `Name`,
        // `Symbol` and `TokenId` has the starting value from the event stream,
        // not only from state. `decimals` is in `Constructed`, being immutable.
        events::Name { name: attributes.name }.publish(&e);
        events::Symbol { symbol: attributes.symbol }.publish(&e);
        events::TokenId { token_id: attributes.token_id }.publish(&e);

        Ok(())
    }

    // -----------------------------------------------------------------------
    // Contract identity
    // -----------------------------------------------------------------------

    // No spec item, but spec §4.1 names it ("BaseModule which contains the
    // smart contract version"), it is equivalency ID 6, and the reference
    // implements `IERC3643Version`.
    // The release label, the same in all three variants of one release, and
    // not bumped by any rule between builds. What identifies the code behind
    // an unchanged contract id is its wasm hash: the instance ledger entry
    // records it, read with Stellar RPC `getLedgerEntries` (runbook §4), and
    // `Constructed` and `Upgraded` carry it. A contract
    // deployed from an executable reference records the reference instead
    // (security-notes TA-6).
    /// Contract semantic version: the release, shared by every variant. The
    /// installed code is identified by its wasm hash, which the contract
    /// instance records.
    pub fn version(e: Env) -> String {
        ttl::extend_instance(&e);
        String::from_str(&e, CONTRACT_VERSION)
    }

    /// The storage layout version this contract's data was written under: a
    /// label, fixed at 1, not checked on upgrade.
    pub fn storage_version(e: Env) -> u32 {
        ttl::extend_instance(&e);
        storage::storage_version(&e)
    }

    // -----------------------------------------------------------------------
    // Role provider
    // -----------------------------------------------------------------------
    //
    // The roles and the admin handover — `has_role`, `grant_role`,
    // `transfer_admin_role` and the rest — are `access.rs`'s.

    /// The configured role provider, if any.
    pub fn role_provider(e: Env) -> Option<Address> {
        ttl::extend_instance(&e);
        auth::role_provider(&e)
    }

    /// Attach, replace or remove the role provider. Admin only. Attaching is
    /// rejected while any built-in role is granted.
    pub fn set_role_provider(
        e: Env,
        caller: Address,
        provider: Option<Address>,
    ) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::set_role_provider(&e, &caller, provider)
    }

    // -----------------------------------------------------------------------
    // Snapshot engine (items 15-20)
    // -----------------------------------------------------------------------

    // Items 15-20 are a separate deployable. These two are all that is left of
    // them here, mirroring `SnapshotEngineModule.sol`'s own accessor pair —
    // and there is deliberately no forwarding *read*, because the engine calls
    // back into this contract for a live balance and reaching that through the
    // token would be re-entrancy. `snapshot_engine.rs`'s header has the
    // detail; readers go to the engine directly.
    /// The attached snapshot engine, or `None`.
    pub fn snapshot_engine(e: Env) -> Option<Address> {
        ttl::extend_instance(&e);
        snapshot_engine::engine(&e)
    }

    // **Exists for one consumer and one failure (SN-14).** The distribution
    // vault asks whether its engine is still this token's engine. That is a
    // point-in-time answer, and `set_snapshot_engine` refuses only
    // `current == new` — so E1 -> E2 -> E1 is ordinary administration, after
    // which the answer is "yes" while E1 heard nothing for the whole of E2's
    // tenure. Every account that moved in that window then resolves to its
    // *live* balance, which is the V-1 payout hole with the vault's guard
    // green.
    //
    // Comparing this against a record date turns the question into "has this
    // engine been attached continuously since then?", which is the one a payout
    // depends on. Re-attachment rewrites the stamp, so the churned case fails
    // closed — correctly, because those balances genuinely cannot be trusted.
    /// When the current snapshot engine was attached, or `None` if none ever
    /// has been. Re-attaching an engine resets it.
    pub fn snapshot_engine_bound_since(e: Env) -> Option<u64> {
        ttl::extend_instance(&e);
        snapshot_engine::engine_bound_since(&e)
    }

    /// Attach or replace the snapshot engine, never detach. Requires
    /// `SNAPSHOOTER`.
    ///
    /// Attachment is one-way. With no engine attached this token records
    /// nothing and every transfer still succeeds, so detaching would destroy
    /// entitlement evidence with no visible symptom. Replacing is permitted —
    /// it is the only way out of an engine that has become unreachable — and
    /// leaves the old engine's history where it is. The incoming engine must
    /// be bound to this token.
    pub fn set_snapshot_engine(
        e: Env,
        caller: Address,
        engine: Option<Address>,
    ) -> Result<(), Error> {
        ttl::extend_instance(&e);
        snapshot_engine::set_engine(&e, &caller, engine)
    }

    // -----------------------------------------------------------------------
    // Upgrade
    // -----------------------------------------------------------------------

    // Soroban upgrades natively, preserving contract id and storage, so none
    // of the Solidity proxy machinery is needed and only the authorisation
    // around it needs designing.
    //
    // The admin authorises, never the role provider, because a misconfigured
    // or compromised provider must not be able to brick the token
    // permanently.
    //
    // Deactivation blocks upgrades because item 9 requires the contract be
    // deactivated "permanently and irreversibly"; if upgrade survived, an
    // upgrade could simply clear the flag and the guarantee would be
    // nominal. This is stricter than the reference, which can roll back by
    // deploying a new implementation behind its proxy — the equivalency
    // criteria permit that carve-out, and we decline it (divergence D-6).
    //
    // The signature is OpenZeppelin's `Upgradeable::upgrade`, operator last;
    // its checks are ours, since OpenZeppelin's leaves them to the implementor.
    /// Replace the contract wasm.
    ///
    /// Admin only — never the role provider. Reverts if the contract is
    /// deactivated; deactivation cannot be lifted by an upgrade.
    pub fn upgrade(e: Env, new_wasm_hash: BytesN<32>, operator: Address) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_owner(&e, &operator)?;
        validate::require_not_deactivated(&e)?;

        // No storage-version check. One would run in this, the outgoing,
        // build: it could not stop an upgrade into a build that misreads the
        // stored layout, and since nothing rewrites `StorageVersion` after
        // construction, its only reachable effect would be to refuse every
        // later upgrade. The layout changes only by addition instead, and the
        // stored version is a label (`storage.rs`).
        e.deployer().update_current_contract(ContractExecutable::Wasm(new_wasm_hash.clone()));

        events::Upgraded {
            new_wasm_hash,
            previous_version: String::from_str(&e, CONTRACT_VERSION),
        }
        .publish(&e);
        Ok(())
    }
}

// The code this contract runs, for `Constructed`. The host writes the instance
// before it calls the constructor, so the contract's own address already
// resolves. A deployment from an executable reference (CAP-85) yields the hash
// the reference points at when the constructor runs, not the reference
// (security-notes TA-6).
fn own_wasm_hash(e: &Env) -> BytesN<32> {
    match e.current_contract_address().executable() {
        Some(soroban_sdk::Executable::Wasm(hash)) => hash,
        _ => panic!("a token runs from wasm"),
    }
}
