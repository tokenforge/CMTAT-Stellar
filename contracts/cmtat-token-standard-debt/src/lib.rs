#![no_std]
//! CMTAT Standard + Debt — the deployable wrapper, and the full token.
//!
//! **There is no code here, and there must not be.** See
//! `cmtat-token-light/src/lib.rs` for why this crate is empty and why linking
//! the core carries the ABI across intact.
//!
//! # The artifact
//!
//! Its artifact is `cmtat_token_standard_debt.wasm`, under that one name and no
//! alias: two names for one thing invite the wrong one being used.
//!
//! It exports the full token's entry points, as listed in
//! `docs/abi/standard-debt.abi`.
//!
//! # What Standard+Debt is
//!
//! Standard, plus items 33-36. The reference ships the equivalent as
//! `deployment/debt/`, though not by this composition: `4_CMTATBaseDebt` sits
//! on the `3_CMTATBaseRuleEngine` chain and never reaches
//! `7_CMTATBaseERC7551Enforcement`, so upstream it is a *shorter* chain that
//! also carries snapshot. Ours is the composition Solidity's inheritance could
//! not express and Cargo features can — a divergence in shape, not in the set.

// `as _` links the crate without importing a name.
//
// **`soroban_sdk` is deliberately NOT named here.** It supplies the
// `#[panic_handler]`, so naming it satisfies the link on its own: a wrapper
// carrying `use soroban_sdk as _;` and nothing else builds clean into a
// wasm of about 330 bytes with zero exports, which `build-wasm.sh` would report as
// `ok … 0% of limit` without its size floor. With
// only this line, dropping it fails to link — which is what the header claims.
use cmtat_token as _;
