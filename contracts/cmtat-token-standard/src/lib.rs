#![no_std]
//! CMTAT Standard — the deployable wrapper.
//!
//! **There is no code here, and there must not be.** See
//! `cmtat-token-light/src/lib.rs` for why this crate is empty, why linking the
//! core is sufficient to carry the ABI across, and why an empty body would fail
//! loudly rather than silently.
//!
//! # What Standard is
//!
//! `CMTATStandardStandalone` in the reference: Light's surface plus the rule
//! engine, the ERC-1643 document forwarding and the ERC-7551 surface,
//! `information` (Light already has `token_id` and `terms`, D-57 and D-67), and
//! `ERC20EnforcementModule` — forced transfer, partial freeze and
//! `set_frozen_tokens`.
//!
//! **The pre-flight reads are not Standard's** — `can_transfer`,
//! `can_transfer_from`, `can_send` and `can_receive` are in Light, correctly:
//! `CMTATBaseCore` reaches them through `ValidationModuleAllowance` →
//! `ValidationModuleCore` → `ValidationModule`. **Nor is `token_id`** — it is in
//! Light too, deliberately, and `reference-divergence.md` D-57 is the entry that
//! says why.
//!
//! Not here: debt (items 33-36), which is `cmtat-token-standard-debt`'s wasm
//! (`cmtat-token` itself is `rlib`-only and produces none). Snapshot
//! (items 15-20) is not a variant axis at all — it is an address this token
//! binds at runtime.

// `as _` links the crate without importing a name.
//
// **`soroban_sdk` is deliberately NOT named here.** It supplies the
// `#[panic_handler]`, so naming it satisfies the link on its own: a wrapper
// carrying `use soroban_sdk as _;` and nothing else builds clean into a
// wasm of about 330 bytes with zero exports, which is why `build-wasm.sh` has a
// size floor. With only this line, dropping it fails to link — which is what
// the header claims.
use cmtat_token as _;
