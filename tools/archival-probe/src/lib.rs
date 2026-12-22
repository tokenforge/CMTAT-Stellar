//! An entry that nobody keeps alive.
//!
//! The snapshot design rests on a claim that needs testing on a public
//! network: that a persistent entry whose TTL lapses is *archived, not
//! deleted*, and can be restored and extended. The local network demonstrates
//! the cycle (`runbook.md`, appendix), but only by lowering
//! `min_persistent_ttl` to 60 — a setting testnet does not have.
//!
//! On testnet the floor is `min_persistent_ttl` = 120,960 ledgers, exactly 7
//! days at the 5s target close, and nothing can start an entry below it. So an
//! entry cannot be aged out inside a session; it has to be left alone for a
//! week. That is the only reason this crate exists.
//!
//! # Why the CMTAT contracts cannot play this role
//!
//! Every `cmtat-token` entry point calls `ttl::extend_instance` on the way in,
//! and every snapshot write extends its entry to 120 days. The contract is
//! built to make exactly this failure impossible, which is correct and which
//! also means it can never demonstrate the failure. A probe has to be a
//! contract that does the wrong thing on purpose.
//!
//! # What it must not do
//!
//! **Nothing here may call `extend_ttl`, on any storage type, ever.** That is
//! the entire specification. A single extend anywhere resets the clock and the
//! week starts again — and it would do so silently, because the write would
//! still succeed and the entry would still read back.
//!
//! It also takes no authorisation. There is nothing to protect: the contract
//! holds one `u32` that exists to be abandoned.
//!
//! # Not a deliverable
//!
//! Outside the root workspace, so it is never one of the ten deployables and
//! never appears in `scripts/build-wasm.sh`'s size report.

#![no_std]

use soroban_sdk::{contract, contractimpl, contracttype, Env};

#[contracttype]
pub enum Key {
    /// The one persistent entry, and the whole point of the contract.
    Probe,
}

#[contract]
pub struct ArchivalProbe;

#[contractimpl]
impl ArchivalProbe {
    /// Write the probe entry. Extends nothing, so it starts at
    /// `min_persistent_ttl` and decays from there.
    pub fn write(e: Env, value: u32) {
        e.storage().persistent().set(&Key::Probe, &value);
    }

    /// Read the probe entry.
    ///
    /// The read itself is incidental — what this is for is the *failure*. Once
    /// the entry is archived, a transaction naming it cannot be applied at all
    /// unless it carries a restore, so invoking this is how the archived state
    /// is observed from the caller's side rather than from a TTL field.
    pub fn read(e: Env) -> Option<u32> {
        e.storage().persistent().get(&Key::Probe)
    }
}
