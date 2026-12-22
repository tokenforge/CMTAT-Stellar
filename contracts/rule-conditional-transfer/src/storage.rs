//! Storage keys, entry lifetimes, and the request record itself.
//!
//! Two independent layers, both keyed to include `token` — see the module doc
//! comment in `lib.rs` on why: this rule may be bound into an engine that
//! serves several tokens, and the reference's own multi-token variant
//! exists specifically because its single-token sibling cross-contaminates in
//! exactly that setup. The reference's own entry points — `approveTransfer`,
//! `cancelTransferApproval`, `resetApproval`, `approvedCount` — all take
//! `token` explicitly, confirming the reading.
//!
//! - **Approvals** (`ApprovalCount(token, from, to, amount)`) — a plain `u32`
//!   count, exactly the reference's `approvalCounts[hash]` shape. Fungible by
//!   design: two approvals for an identical tuple permit two transfers, and
//!   nothing here remembers *which* approval was which. `can_transfer` reads
//!   `count > 0`; `transferred` decrements by one.
//! - **Requests** (`Request(id)`) — the full record for one holder-initiated
//!   request: who, to whom, how much, and its current [`RequestStatus`]. This
//!   layer has no reference counterpart (module doc comment) and exists only
//!   to give a holder a way to *obtain* an approval — once
//!   [`crate::RuleConditionalTransferContract::approve_request`] increments
//!   the approval count, the request's job is done; the count it fed is
//!   indistinguishable from one added by
//!   [`crate::RuleConditionalTransferContract::approve_transfer`] (the direct,
//!   reference-parity path with no prior request).
//! - **`InstanceKey::Nonce`** — a monotonic counter folded into the request
//!   id's hash, so two identical `(token, from, to, amount)` requests get two
//!   distinct ids and can both be outstanding at once. Approvals need no such
//!   nonce — they are a count, not a set of identities.

use soroban_sdk::{contracttype, xdr::ToXdr, Address, BytesN, Env};

/// Ledgers per day at the 5-second close target, matching the rest of this
/// project.
const DAY_IN_LEDGERS: u32 = 17_280;

const INSTANCE_EXTEND: u32 = 120 * DAY_IN_LEDGERS;
const INSTANCE_THRESHOLD: u32 = 90 * DAY_IN_LEDGERS;

const ENTRY_EXTEND: u32 = 120 * DAY_IN_LEDGERS;
const ENTRY_THRESHOLD: u32 = 90 * DAY_IN_LEDGERS;

// There is no `Consumed` variant: once approved, a request's contribution to
// the approval count is fungible with every other approval for the same
// tuple (including one added directly via `approve_transfer`), so no
// specific request can be said to be "the one" a later transfer consumed.
// `Approved` records the historical fact that this request was granted, not
// whether its approval is still outstanding.
/// The lifecycle of one request. Terminal once anything but `Pending` — there
/// is no re-approval or re-rejection.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RequestStatus {
    /// Awaiting the issuer's decision (item 21).
    Pending,
    /// Approved — fed one unit into the approval count for its tuple (item
    /// 22).
    Approved,
    /// Rejected; permanent, and leaves the approval count untouched (item
    /// 22) — approving a *different* request, or a direct
    /// `approve_transfer`, for the same tuple is unaffected by this one being
    /// rejected.
    Rejected,
}

/// One holder-initiated request to move `amount` of `token` from `from` to
/// `to`. Immutable except for [`Self::status`].
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TransferRequest {
    pub token: Address,
    pub from: Address,
    pub to: Address,
    pub amount: i128,
    pub status: RequestStatus,
}

/// Instance storage: configuration and the id-nonce counter.
#[contracttype]
pub enum InstanceKey {
    // Mirrors `rule-engine`'s and `rule-whitelist`'s own copy of the same
    // pattern.
    /// [`Address`] — the built-in owner.
    Owner,
    /// `Option<Address>` — the role provider. Absent means the owner is the
    /// sole authority.
    RoleProvider,
    /// `u64` — folded into every request id's hash input so two identical
    /// `(token, from, to, amount)` requests never collide.
    Nonce,
    // Single-target binding, not a set: mirrors the reference's
    // `RuleMintAllowanceBase::bindToken`, whose own doc comment gives the
    // reason — sharing one rule's state across several engines/tokens is
    // exactly what binding a single executor prevents.
    /// [`Address`] — the single rule engine authorised to invoke this rule's
    /// notify hooks (`transferred`/`created`/`destroyed`).
    Executor,
}

/// Persistent storage: per-request and per-tuple entries.
#[contracttype]
pub enum DataKey {
    /// [`TransferRequest`] — the full record for one request.
    Request(BytesN<32>),
    // The reference's `approvalCounts[hash]`, this port's
    // `(token, from, to, amount)` tuple in place of a `bytes32` hash.
    /// `u32` — the approval count for this `(token, from, to, amount)`
    /// tuple.
    ApprovalCount(Address, Address, Address, i128),
}

pub fn get_instance<V: soroban_sdk::TryFromVal<Env, soroban_sdk::Val>>(
    e: &Env,
    key: &InstanceKey,
) -> Option<V> {
    e.storage().instance().get(key)
}

pub fn set_instance<V: soroban_sdk::IntoVal<Env, soroban_sdk::Val>>(
    e: &Env,
    key: &InstanceKey,
    value: &V,
) {
    e.storage().instance().set(key, value);
}

pub fn has_instance(e: &Env, key: &InstanceKey) -> bool {
    e.storage().instance().has(key)
}

/// True once the constructor has run.
pub fn is_initialised(e: &Env) -> bool {
    has_instance(e, &InstanceKey::Owner)
}

/// Extend the instance TTL. Called at the top of every entry point, gate
/// views included — a view whose backing entry has archived answers nothing
/// until someone restores it.
pub fn extend_instance(e: &Env) {
    // The instance only, never the code: keeping the code alive is the
    // operator's (`cmtat-cli refresh`), so no ordinary caller pays its
    // rent. `storage().instance().extend_ttl` would extend both.
    e.deployer().extend_ttl_for_contract_instance(
        e.current_contract_address(),
        INSTANCE_THRESHOLD,
        INSTANCE_EXTEND,
    );
}

/// Derive a fresh, unique request id from the request's own fields plus the
/// next nonce. `Env::crypto().sha256` over the XDR encoding of
/// `(token, from, to, amount, nonce)` — deterministic given its inputs, but
/// the nonce (incremented on every call) guarantees a fresh id even when the
/// same transfer is requested twice.
pub fn next_request_id(
    e: &Env,
    token: &Address,
    from: &Address,
    to: &Address,
    amount: i128,
) -> BytesN<32> {
    let nonce: u64 = get_instance(e, &InstanceKey::Nonce).unwrap_or(0);
    set_instance(e, &InstanceKey::Nonce, &(nonce + 1));

    let bytes = (token.clone(), from.clone(), to.clone(), amount, nonce).to_xdr(e);
    e.crypto().sha256(&bytes).to_bytes()
}

/// The request record for `id`, extending its TTL when present.
pub fn get_request(e: &Env, id: &BytesN<32>) -> Option<TransferRequest> {
    let key = DataKey::Request(id.clone());
    let request: Option<TransferRequest> = e.storage().persistent().get(&key);
    if request.is_some() {
        e.storage().persistent().extend_ttl(&key, ENTRY_THRESHOLD, ENTRY_EXTEND);
    }
    request
}

pub fn set_request(e: &Env, id: &BytesN<32>, request: &TransferRequest) {
    let key = DataKey::Request(id.clone());
    e.storage().persistent().set(&key, request);
    e.storage().persistent().extend_ttl(&key, ENTRY_THRESHOLD, ENTRY_EXTEND);
}

fn approval_count_key(token: &Address, from: &Address, to: &Address, amount: i128) -> DataKey {
    DataKey::ApprovalCount(token.clone(), from.clone(), to.clone(), amount)
}

/// The current approval count for this exact `(token, from, to, amount)`.
/// Extends the entry's TTL when non-zero.
pub fn approval_count(e: &Env, token: &Address, from: &Address, to: &Address, amount: i128) -> u32 {
    let key = approval_count_key(token, from, to, amount);
    let count: u32 = e.storage().persistent().get(&key).unwrap_or(0);
    if count > 0 {
        e.storage().persistent().extend_ttl(&key, ENTRY_THRESHOLD, ENTRY_EXTEND);
    }
    count
}

/// Increment the approval count by one and return the new (post-increment)
/// value — mirrors the reference's `TransferApproved` event, which carries
/// the post-increment count (`RuleConditionalTransferLightUnit.t.sol`'s
/// `testApproveTransfer_EmitsPostIncrementCount`).
pub fn increment_approval_count(
    e: &Env,
    token: &Address,
    from: &Address,
    to: &Address,
    amount: i128,
) -> u32 {
    let key = approval_count_key(token, from, to, amount);
    let count: u32 = e.storage().persistent().get(&key).unwrap_or(0) + 1;
    e.storage().persistent().set(&key, &count);
    e.storage().persistent().extend_ttl(&key, ENTRY_THRESHOLD, ENTRY_EXTEND);
    count
}

/// Discard every approval for `(token, from, to, amount)` in one write,
/// returning the count that was cleared, or `None` if there was none.
///
/// Mirrors the reference's `resetApproval`. Distinct from
/// [`decrement_approval_count`], which removes exactly one — the reference
/// keeps both for the same reason: one is the routine revocation, the other
/// is cleanup for a tuple whose approvals can no longer be consumed.
pub fn clear_approval_count(
    e: &Env,
    token: &Address,
    from: &Address,
    to: &Address,
    amount: i128,
) -> Option<u32> {
    let key = approval_count_key(token, from, to, amount);
    let count: u32 = e.storage().persistent().get(&key).unwrap_or(0);
    if count == 0 {
        return None;
    }
    e.storage().persistent().remove(&key);
    Some(count)
}

/// Decrement the approval count by one, if it is non-zero. Returns the new
/// count, or `None` if it was already zero — the caller distinguishes
/// "nothing to consume" (a silent no-op; `transferred` must never reject)
/// from "there was, and now there is one less" (`cancel_transfer_approval`,
/// which does reject on `None`, matching the reference's
/// `RuleConditionalTransferLightMultiToken_TransferApprovalNotFound`).
pub fn decrement_approval_count(
    e: &Env,
    token: &Address,
    from: &Address,
    to: &Address,
    amount: i128,
) -> Option<u32> {
    let key = approval_count_key(token, from, to, amount);
    let count: u32 = e.storage().persistent().get(&key).unwrap_or(0);
    if count == 0 {
        return None;
    }
    let remaining = count - 1;
    if remaining == 0 {
        e.storage().persistent().remove(&key);
    } else {
        e.storage().persistent().set(&key, &remaining);
        e.storage().persistent().extend_ttl(&key, ENTRY_THRESHOLD, ENTRY_EXTEND);
    }
    Some(remaining)
}

/// The bound executor, if any. `None` before the first `bind_executor` call,
/// or after `unbind_executor`.
pub fn executor(e: &Env) -> Option<Address> {
    get_instance(e, &InstanceKey::Executor)
}

pub fn set_executor(e: &Env, executor: &Address) {
    set_instance(e, &InstanceKey::Executor, executor);
}

/// Remove the bound executor outright, so a later `executor()` again reads
/// `None` rather than some deliberately-invalid sentinel address.
pub fn clear_executor(e: &Env) {
    e.storage().instance().remove(&InstanceKey::Executor);
}
