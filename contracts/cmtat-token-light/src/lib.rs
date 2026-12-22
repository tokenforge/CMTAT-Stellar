#![no_std]
//! CMTAT Light — the deployable wrapper.
//!
//! **There is no code here, and there must not be.** This crate exists to
//! produce one wasm from `cmtat-token` with one feature set. Every line of
//! behaviour lives in the core crate; anything written here would be a module
//! that only one variant has and that no test suite links.
//!
//! # Why linking the core is enough
//!
//! `#[contractimpl]` emits `#[no_mangle] extern "C"` entry points and a
//! `contractspecv0` custom section. Both survive the rlib -> cdylib boundary
//! intact — verified on every run of `scripts/variant-abi-status.sh`, which
//! reads the ABI back off this crate's wasm. The wrapper does **not** need to re-export the contract
//! type.
//!
//! It does need to name the core crate, and **only** the core crate. Dropping
//! that line fails to link with "`#[panic_handler]` function required" — a loud
//! failure, and therefore a safe one.
//!
//! ⚠ That guarantee holds only while the wrapper does not also carry
//! `use soroban_sdk as _;`. The panic handler comes from the SDK, so that line
//! alone satisfies the link and produces a **wasm of about 330 bytes with zero
//! exports** that builds clean. The line is decorative and it disarms the one safety
//! property the shape rests on.
//!
//! # What Light is
//!
//! `0_CMTATBaseCore.sol` in the reference, traced module by module: mint, burn,
//! forced burn, pause, address freeze, attributes, allowances, roles, plus
//! `token_id` and `terms` from `ExtraInformationModule` (divergences D-57,
//! D-67). No rule engine, no documents, no debt, no `information`, and none of
//! `ERC20EnforcementModule` — so no forced transfer and no partial freeze.
//!
//! Note that this set is **not** a subset of the reference's Standard:
//! `forcedBurn` is defined at `0_CMTATBaseCore.sol:240` and nowhere else, so
//! upstream it is Light-only. Ours nests because `forced_burn` and
//! `forced_transfer` ship together wherever either appears.

// `as _` links the crate without importing a name.
//
// **`soroban_sdk` is deliberately NOT named here.** It supplies the
// `#[panic_handler]`, so naming it satisfies the link on its own: a wrapper
// carrying `use soroban_sdk as _;` and nothing else builds clean into a
// wasm of about 330 bytes with zero exports, which `build-wasm.sh` would report as
// `ok … 0% of limit` without its size floor. With
// only this line, dropping it fails to link — which is what the header claims.
use cmtat_token as _;
