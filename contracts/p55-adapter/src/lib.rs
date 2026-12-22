//! Adapts `permission55` to the CMTAT [`RoleProvider`] interface.
//!
//! This is the **default** role provider a CMTAT token binds to, but the
//! token itself only ever talks to `cmtat_types::RoleProvider` — a single
//! method. This crate is the thin translation between that one-method view
//! and `permission55`'s actual shape, an ERC-1155-style balance ledger where
//! a role is a non-transferable token id.
//!
//! # What this adapter is, and is not
//!
//! It answers `has_role` and nothing else. It does **not** grant or revoke —
//! spec items 24 and 25 are satisfied on `permission55` itself, where the
//! role assignments live, not through a pass-through here. Adding
//! `grant_role`/`revoke_role` to this crate would duplicate a check
//! `permission55` already makes (who may mint/burn a role token) and would
//! force every alternative `RoleProvider` to grow the same two mutating
//! methods to answer one boolean question — the same reasoning
//! `cmtat_types::auth::has_role` gives for keeping items 24/25 off the token.
//!
//! `permission55` itself is never modified by this crate or by deploying it:
//! the adapter carries every CMTAT-specific translation, so `permission55`
//! stays independent of CMTAT.
//!
//! # The composite id
//!
//! `permission55` addresses a role as a single `u64`, composed from two
//! numbers: which **permission set** (a namespace an issuer or operator
//! owns) and which **role** within it. `permission55::permission_roles`
//! computes it as
//!
//! ```text
//! composite_id = permission_set_id * ROLE_ID_STRIDE + role_value
//! ```
//!
//! with `ROLE_ID_STRIDE = 1000`, reserving `1..=9` of each set for
//! `permission55`'s own built-in roles and leaving `10..=999` free for a
//! consumer contract. `cmtat_types::roles` uses both bands: it reuses `1`,
//! `3`, `5` where the meaning genuinely matches (`ADMIN`, `WHITELIST_ADMIN`,
//! `MINTER`) and takes ids from `10` up for CMTAT-specific roles. This adapter is
//! bound to one `permission_set_id` at construction and adds the offset on
//! every call — the token never sees a composite id, only a role id.
//!
//! **This arithmetic is the whole substance of this crate.** A wrong stride
//! or a collision with the reserved band would be invisible against a mock
//! that simply agrees with whatever the adapter computes, which is why
//! `src/test.rs` exercises the real `permission55` from the committed
//! fixture rather than a stand-in (`fixtures/README.md`).
//!
//! `permission55` composes ids with **saturating** arithmetic
//! (`composite_role_id` in `permission_roles.rs`), so that an out-of-range
//! `permission_set_id` maps to an id rather than aborting the call. This
//! adapter uses the same saturating arithmetic for the same reason and to stay
//! consistent with the contract it is answering on behalf of: a `has_role`
//! view should never trap.
//!
//! ⚠ **Saturation collapses; it does not scatter.** It does not spread
//! out-of-range sets across distinct unheld ids — it collapses **every**
//! `role_id` in such a set onto the same `u64::MAX`. `has_role(x, ADMIN)`,
//! `has_role(x, MINTER)` and `has_role(x, FORCED_TRANSFER)` then become one
//! query, so a single balance at that id would confer every CMTAT role: the
//! total compromise TA-3 reserves for `ADMIN`, reached without an `ADMIN`
//! grant. And that nobody holds a balance there is an assumption about
//! `permission55`'s state, not something this contract establishes.
//!
//! The binding is immutable, so `__constructor` refuses a `permission_set_id`
//! that would saturate, and the view keeps the property that matters: for any
//! adapter that can be deployed, `has_role` answers rather than trapping, and
//! the answer for an unheld id is simply "no role granted".
//!
//! ⚠ **The guard bounds the residue rather than eliminating it, and the
//! difference is worth stating.** `permission_set_id > u64::MAX /
//! ROLE_ID_STRIDE` is refused, but at the largest *permitted* set id
//! `saturating_add` still collapses `role_id` values from 616 upward onto
//! `u64::MAX`. No CMTAT role is in that band — this header reserves `1..=9` per
//! set and the ids the token queries are at most 30 — so no privilege is
//! conferred. What is bounded is the collapse, not removed.

#![no_std]

use soroban_sdk::{
    contract, contractclient, contractevent, contractimpl, contracttype, Address, Env,
};

use cmtat_types::RoleProvider;

#[cfg(test)]
mod test;

/// Stride between permission sets in the composite-role-id space, matching
/// `permission55::permission_roles::ROLE_ID_STRIDE`. A composite id is
/// `permission_set_id * ROLE_ID_STRIDE + role_id`.
const ROLE_ID_STRIDE: u64 = 1000;

/// Instance TTL: extend to 120 days when below 90 — same tier `cmtat-token`
/// gives its own instance entry, and for the same reason. This binding
/// (which `permission55`, which permission set) is small, read on every
/// call, and if it archives the adapter answers nothing until someone
/// restores it.
const DAY_IN_LEDGERS: u32 = 17_280;
const INSTANCE_EXTEND: u32 = 120 * DAY_IN_LEDGERS;
const INSTANCE_THRESHOLD: u32 = 90 * DAY_IN_LEDGERS;

/// `permission55`'s `balance_of`, the only entry point this adapter calls.
///
/// Declared as a client rather than imported from a compiled artifact
/// (`contractimport!` on a wasm path): that would couple the build to a
/// build directory outside this workspace and make this contract undeployable by
/// anyone else (see `fixtures/README.md` for why the same import is
/// legitimate from `#[cfg(test)]`).
///
/// `#[allow(unused)]`: the trait itself is never called through directly —
/// only `Permission55Client`, which `#[contractclient]` generates from it —
/// so rustc sees the trait declaration as dead code. Same workaround
/// OpenZeppelin `stellar-contracts` uses for the same macro
/// (`packages/accounts/src/policies/mod.rs`).
#[allow(unused)]
#[contractclient(name = "Permission55Client")]
trait Permission55Interface {
    fn balance_of(e: Env, owner: Address, id: u64) -> u128;
}

#[contracttype]
enum DataKey {
    /// [`Address`] — the bound `permission55` deployment.
    Permission55,
    /// `u64` — the permission set within it this adapter answers for.
    PermissionSetId,
}

fn bump_instance(e: &Env) {
    // The instance only, never the code: keeping the code alive is the
    // operator's (`cmtat-cli refresh`), so no ordinary caller pays its
    // rent. `storage().instance().extend_ttl` would extend both.
    e.deployer().extend_ttl_for_contract_instance(
        e.current_contract_address(),
        INSTANCE_THRESHOLD,
        INSTANCE_EXTEND,
    );
}

// The binding decides every role answer for every token using this adapter,
// and it is immutable, so construction is the only moment it can be announced.
// The topic is the `permission55` deployment, so an indexer can filter on it.
// The filter is not proof: any contract can publish
// `["constructed", <address>]`, and the token and other contracts of this
// suite publish `["constructed", owner]`. An indexer takes an adapter's
// binding from a contract it has confirmed runs the adapter's wasm, or reads
// `permission55()` and `permission_set_id()` from it.
/// `["constructed", permission55]`, data `{ permission_set_id }`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Constructed {
    #[topic]
    pub permission55: Address,
    pub permission_set_id: u64,
}

#[contract]
pub struct P55Adapter;

#[contractimpl]
impl P55Adapter {
    // Immutable because the adapter holds no role assignments of its own —
    // it has nothing to reconfigure. A different binding is a different
    // deployment.
    /// Bind this adapter to one `permission55` deployment and one permission
    /// set within it. Both are immutable thereafter.
    pub fn __constructor(e: Env, permission55: Address, permission_set_id: u64) {
        // **Saturation does not scatter out-of-range sets across unheld ids; it
        // collapses them onto one.** `composite_id` saturates. For any
        // `permission_set_id > u64::MAX / ROLE_ID_STRIDE` every `role_id`
        // saturates to the *same* `u64::MAX`, so `has_role(x, ADMIN)`,
        // `has_role(x, MINTER)` and `has_role(x, FORCED_TRANSFER)` become one
        // query — a single balance at that id would confer every
        // CMTAT role, which is the total compromise TA-3 reserves for `ADMIN`,
        // reached without an `ADMIN` grant.
        //
        // "Nobody holds a balance under it" is an assumption about another
        // contract's state, not a property this one establishes. The guard
        // immediately below in `composite_id` already refuses a straddling
        // `role_id` rather than answering silently; this is the same refusal in
        // the other dimension.
        //
        // ⚠ **`>` not `>=`, so this bounds the collapse rather than removing
        // it.** At exactly `u64::MAX / ROLE_ID_STRIDE` the product is
        // `18_446_744_073_709_551_000`, so `role_id` from 616 upward still
        // saturates to `u64::MAX`. That band holds no CMTAT role — the ids the
        // token queries are at most 30 — so nothing is conferred, and
        // tightening to `>=` would take a legitimate set id off the range for
        // no gain.
        //
        // Rejected at construction rather than per call: the binding is
        // immutable, so one check at deploy time covers every later read, and a
        // panic here is a failed deployment rather than a live contract with a
        // collapsed role space.
        // ⚠ A bare `panic!`, and the only one in non-test contract code here —
        // every other constructor in the suite returns `Result<_, Error>` with a
        // typed code, so this surfaces as an untyped host error. Deploy-time
        // only, and giving this adapter an error enum for one check is more
        // exported surface than the check warrants. Accepted; SN-19.
        if permission_set_id > u64::MAX / ROLE_ID_STRIDE {
            panic!("permission_set_id saturates the composite role id space");
        }
        e.storage().instance().set(&DataKey::Permission55, &permission55);
        e.storage().instance().set(&DataKey::PermissionSetId, &permission_set_id);
        bump_instance(&e);
        Constructed { permission55, permission_set_id }.publish(&e);
    }

    // Lets a caller verify the bound deployment from outside, without
    // trusting the adapter's own `has_role` answers.
    /// The bound `permission55` deployment.
    pub fn permission55(e: Env) -> Address {
        bump_instance(&e);
        e.storage().instance().get(&DataKey::Permission55).expect("not initialised")
    }

    /// The permission set this adapter answers for.
    pub fn permission_set_id(e: Env) -> u64 {
        bump_instance(&e);
        e.storage().instance().get(&DataKey::PermissionSetId).expect("not initialised")
    }
}

/// `cmtat_types::RoleProvider`, implemented against the trait's own
/// signature so the compiler enforces ABI compatibility with what
/// `cmtat-token`'s `RoleProviderClient` expects to call — the same
/// discipline `cmtat-token` itself uses for `impl TokenInterface for
/// CmtatToken` (SEP-41 signature compatibility is a hard constraint;
/// checking it at compile time beats checking it by review).
#[contractimpl]
impl RoleProvider for P55Adapter {
    fn has_role(e: Env, account: Address, role_id: u64) -> bool {
        bump_instance(&e);
        let permission55: Address =
            e.storage().instance().get(&DataKey::Permission55).expect("not initialised");
        let permission_set_id: u64 =
            e.storage().instance().get(&DataKey::PermissionSetId).expect("not initialised");

        // A role id must fit inside its permission set, or the composite id
        // straddles into the next one and this view answers a question nobody
        // asked. Bound to `set 5` and queried with `role_id = 1005`, the
        // arithmetic below would otherwise give `5 * 1000 + 1005 = 6005` —
        // permission set **6**'s role 5 — and report whether the account holds
        // an unrelated deployment's `Minter`. Spec item 26 is "know whether a
        // given account has a given role"; silently answering about a
        // different role fails it.
        //
        // `false` rather than a panic: this is a permissionless view, the
        // honest answer to "does this account hold role 1005" is "no, that is
        // not a role", and trapping would let any caller turn a read into a
        // failed transaction. Same instinct as the saturating arithmetic below.
        if role_id >= ROLE_ID_STRIDE {
            return false;
        }

        // Saturating, matching permission55's own `composite_role_id`: an
        // out-of-range `permission_set_id` must land on an id nobody holds
        // rather than panic.
        let composite_id = permission_set_id.saturating_mul(ROLE_ID_STRIDE).saturating_add(role_id);

        let client = Permission55Client::new(&e, &permission55);
        client.balance_of(&account, &composite_id) > 0
    }
}
