//! Conditional-transfer compliance rule — spec items 21-22.
//!
//! - Item 21: "Send a request for validation of a particular transfer to the
//!   issuer."
//! - Item 22: "Approve / reject a request for validation of a particular
//!   transfer."
//!
//! One composable [`cmtat_types::Rule`], consulted by a `rule-engine`
//! (`contracts/rule-engine/`) alongside whatever other rules an issuer has
//! registered.
//!
//! Adapted from the reference's `RuleConditionalTransferLightMultiTokenBase`,
//! MPL-2.0,
//! `src/rules/operation/abstract/RuleConditionalTransferLightMultiTokenBase.sol`.
//! https://github.com/CMTA/Rules
//!
//! # Two layers: reference-parity approvals, plus a request layer the
//! # reference does not have
//!
//! In the `CMTA/Rules` repository, `_transferHash(address token, address
//! from, address to, uint256 value)` and every public entry point on the reference rule —
//! `approveTransfer`, `cancelTransferApproval`, `resetApproval`,
//! `approvedCount` — take `token` explicitly and operate on a bare
//! `mapping(bytes32 => uint256) approvalCounts`. **There is no holder-side
//! request function anywhere in the reference** — no `createTransferRequest`,
//! no `requestTransfer`. `approveTransfer` is issuer-initiated from nothing;
//! an older, non-`Light` `RuleConditionalTransfer` variant *did* have a
//! request step, but the `Light` variant that survives dropped it.
//!
//! Item 21 — "Send a request … **to the issuer**" — names the *holder* as
//! the requester. The spec outranks the reference
//! (`CONTRIBUTING.md`'s order of authority), so this rule builds both:
//!
//! - **Approvals** — [`Self::approve_transfer`], [`Self::cancel_transfer_approval`],
//!   [`Self::approval_count`] — straight reference parity. A plain per-tuple
//!   count the issuer can grant or revoke with no request involved at all,
//!   exactly as `RuleConditionalTransferLightMultiTokenBase` does it.
//! - **Requests** — [`Self::request_transfer`], [`Self::approve_request`],
//!   [`Self::reject_request`], [`Self::request`] — this port's own addition,
//!   with no reference counterpart, built to satisfy item 21. A request is a
//!   holder-facing way to *obtain* an approval:
//!   [`Self::approve_request`] does nothing but call the same internal
//!   increment [`Self::approve_transfer`] calls, plus mark the request
//!   `Approved` for the record. Once approved, a request's contribution to
//!   the count is fungible with every other approval for the same tuple —
//!   see `storage.rs`'s module doc comment on why there is no `Consumed`
//!   status.
//!
//! `can_transfer` reads only the approval count; it knows nothing about
//! requests. `reject_request` marks a request `Rejected` and touches the
//! approval count not at all — rejecting a stale or duplicate request must
//! never revoke an approval that came from a different route (a separate
//! `approve_transfer`, or another request for the same tuple).
//!
//! Recorded as `reference-divergence.md` **D-37**: item 21 has no reference
//! counterpart at all, in the same category as `information` and the two
//! `DebtIdentifier` extras.
//!
//! # Rewritten, not translated (D-24)
//!
//! The reference's own `_transferred` **reverts** when no matching approval
//! exists (`RuleConditionalTransferLightMultiToken_TransferNotApproved`) —
//! rejecting from inside the notify hook. Here rejection is `can_transfer`
//! returning `false`; `transferred` below never rejects, not even when no
//! approval exists for the tuple it is told about. That is exactly what lets
//! a forced transfer (which bypasses the gate entirely) still reach
//! `transferred` without reverting — see `cmtat_types::RuleEngine`'s doc
//! comment and `hooks.rs` in `rule-engine`.
//!
//! # Mint and burn are exempt, matching the reference
//!
//! The reference's `_transferred`/`_detectTransferRestrictionForToken` both
//! special-case `from == address(0) || to == address(0)` as "nothing to
//! approve, always OK" — there is no approval for issuance or redemption,
//! only for a transfer between two holders. Soroban has no zero address, but
//! `cmtat_types::ComplianceHook` already routes mint and burn to their own
//! `can_create`/`can_destroy` hooks, so the equivalent here is simpler:
//! those two gates always return `true`, and `created`/`destroyed` are
//! no-ops.
//!
//! # `amount == 0` is a no-op
//!
//! Soroban's `transfer_from(victim, anyone, 0)` reaches the notify hooks
//! without the holder's authorisation — the permissionless-zero-value case.
//! `transferred` returns immediately for `amount == 0` rather than touching
//! any approval-count accounting, so that call can never desynchronise state
//! at no cost. (The reference has no equivalent guard; it was never exposed
//! to a Soroban-style zero-value notify, so this is a Soroban-specific
//! hardening, not a divergence from an explicit reference decision.)
//!
//! # Notify hooks require the bound executor
//!
//! Soroban has no `msg.sender`, so a rule cannot inspect who is calling it.
//! Without a guard, `transferred`/`created`/`destroyed` are public,
//! unauthenticated entry points — and for this rule that is not merely
//! theoretical: an approval is a count decremented by `transferred`, so
//! anyone could call it directly for a tuple they read off an approving
//! event and grief a holder's legitimately approved transfer down to zero,
//! entirely outside the rule engine that is supposed to gate it.
//! [`RuleConditionalTransferContract::bind_executor`] records the single
//! rule engine authorised to call the notify hooks; each hook then calls
//! `executor.require_auth()`, which succeeds only for a call the bound
//! engine itself makes. Single-target, not a set — matching the reference's
//! `RuleMintAllowanceBase::bindToken`, whose own doc comment gives the
//! reason (sharing one rule's state across several engines/tokens).
//!
//! # Deployment ordering: bind the executor before any traffic
//!
//! **Three bindings are required, and each fails differently if missed:**
//!
//! ```text
//! engine.bind_token(token)        // the engine accepts the token
//! token.set_rule_engine(engine)   // the token consults the engine
//! rule.bind_executor(engine)      // THIS rule accepts the engine
//! ```
//!
//! The third is the one that is easy to forget, because the first two are
//! enough to make a deployment *look* wired. Register this rule with an engine
//! and omit `bind_executor`, and the notify hooks raise `ExecutorNotSet` — the
//! engine calls every registered rule's notify unconditionally, so **every
//! transfer, mint and burn on every bound token aborts** until someone binds
//! it.
//!
//! It fails closed, which is the right direction, and the wired path is proven
//! end to end in `cmtat-token`'s `tests/conformance/validation.rs`. But an
//! operator meets it as a total outage rather than a warning, so the ordering
//! is in the runbook (`docs/runbook.md` §3), not only in a test fixture. Same argument
//! `cmtat-token`'s `tests/rule_engine_stack.rs` makes for `bind_token`: a
//! binding nobody forgot in a unit test is exactly the one forgotten in
//! production.

#![no_std]

mod errors;
mod storage;

#[cfg(test)]
mod test;

pub use errors::Error;
pub use storage::{RequestStatus, TransferRequest};

use soroban_sdk::{contract, contractevent, contractimpl, panic_with_error, Address, BytesN, Env};

use cmtat_types::{roles, AccountSnapshot, Rule, TransferKind};

// ---------------------------------------------------------------------------
// Authorisation — this rule's binding of `cmtat_types::auth`.
//
// The check itself — the two paths, the built-in owner, the `ADMIN`
// fallback and `require_auth` before the role check — lives in one place
// and is shared with the token, the engine and the sibling rule. Read
// `cmtat_types::auth` rather than restating it here: its header covers the two
// paths, `has_role` the admin fallback, `require_role` the ordering.
//
// Trimmed to what this rule needs: no ownership transfer and no role-provider
// replacement, since nothing in this rule's entry points requires either.
// ---------------------------------------------------------------------------

mod auth {
    use super::*;

    use cmtat_types::auth::{AuthError, AuthStore};

    impl From<AuthError> for Error {
        fn from(err: AuthError) -> Self {
            match err {
                AuthError::Unauthorised => Error::Unauthorised,
                AuthError::NotInitialised => Error::NotInitialised,
            }
        }
    }

    // The keys stay in this crate's `storage.rs` — they are its own data
    // format, and a renamed variant orphans every entry already written.
    /// This rule's binding of [`cmtat_types::auth`]: two instance reads.
    pub struct Store;

    impl AuthStore for Store {
        fn owner(e: &Env) -> Option<Address> {
            storage::get_instance(e, &storage::InstanceKey::Owner)
        }

        fn role_provider(e: &Env) -> Option<Address> {
            storage::get_instance::<Option<Address>>(e, &storage::InstanceKey::RoleProvider)
                .flatten()
        }
    }

    /// Authorise `caller` for `role_id`. `require_auth` first, then the role;
    /// an `ADMIN` holder passes every check. See `cmtat_types::auth`.
    pub fn require_role(e: &Env, caller: &Address, role_id: u64) -> Result<(), Error> {
        cmtat_types::auth::require_role::<Store>(e, caller, role_id).map_err(Error::from)
    }
}

#[contract]
pub struct RuleConditionalTransferContract;

#[contractimpl]
impl RuleConditionalTransferContract {
    // A constructor rather than a separate `initialize()`, same reasoning as
    // the sibling rule crates: no window in which the contract exists, is
    // reachable, and has no owner.
    /// Deploy-time construction.
    ///
    /// * `owner` — the built-in authority, used when `role_provider` is
    ///   `None` or does not recognise the caller. Authorises every mutator
    ///   below except [`Self::request_transfer`], which needs no role — see
    ///   its doc comment.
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
    // Reference parity — the issuer approves directly, no prior request.
    // `CONDITIONAL_TRANSFER_OPERATOR`-gated, exactly like the request layer's
    // approve/reject — the reference's dedicated `OPERATOR_ROLE`
    // (`RuleConditionalTransferLightMultiToken.sol:55`), deliberately
    // distinct from both `WHITELIST_ADMIN` and `COMPLIANCE_MANAGER` so
    // neither of those silently grants the power to approve arbitrary
    // transfers.
    // -----------------------------------------------------------------------

    // Mirrors the reference's `approveTransfer`.
    /// Grant one approval for `(token, from, to, amount)`, straight from the
    /// issuer with no request involved. Fungible with an approval obtained
    /// via [`Self::approve_request`]: both simply increment the same count.
    pub fn approve_transfer(
        e: Env,
        caller: Address,
        token: Address,
        from: Address,
        to: Address,
        amount: i128,
    ) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::CONDITIONAL_TRANSFER_OPERATOR)?;
        // The reference's `uint256` cannot carry a negative; `i128` can, and a
        // negative-amount approval is unconsumable by construction because the
        // token rejects a negative transfer before the rule is ever reached.
        if amount < 0 {
            return Err(Error::InvalidAmount);
        }

        do_approve(&e, &caller, &token, &from, &to, amount);
        Ok(())
    }

    // Mirrors the reference's `cancelTransferApproval`.
    /// Revoke one outstanding approval for `(token, from, to, amount)`.
    /// [`Error::ApprovalNotFound`] if the count is already zero.
    pub fn cancel_transfer_approval(
        e: Env,
        caller: Address,
        token: Address,
        from: Address,
        to: Address,
        amount: i128,
    ) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::CONDITIONAL_TRANSFER_OPERATOR)?;

        let remaining = storage::decrement_approval_count(&e, &token, &from, &to, amount)
            .ok_or(Error::ApprovalNotFound)?;
        TransferApprovalCancelled { caller, token, from, to, amount, remaining }.publish(&e);
        Ok(())
    }

    // Mirrors the reference's `resetApproval`.
    //
    // Kept alongside `cancel_transfer_approval` for the reference's own reason:
    // cancelling removes exactly one approval, this discards the whole count in
    // a single call. The reference's primary use — clearing approvals stranded
    // by an `unbindToken` — has no counterpart here, since this rule binds one
    // executor rather than a set of tokens. Its *second* use does apply: an
    // approval under a tuple no transfer can match is otherwise permanent, and
    // `amount == 0` is exactly such a tuple, since `transferred` no-ops there.
    //
    // Unlike the reference this rejects a negative `amount`, which its
    // `uint256` parameter makes unrepresentable — matching its behaviour, not
    // merely its signature.
    /// Discard **every** outstanding approval for `(token, from, to, amount)`,
    /// returning the count cleared. [`Error::ApprovalNotFound`] if there is
    /// none, [`Error::InvalidAmount`] if `amount` is negative.
    pub fn reset_approval(
        e: Env,
        caller: Address,
        token: Address,
        from: Address,
        to: Address,
        amount: i128,
    ) -> Result<u32, Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::CONDITIONAL_TRANSFER_OPERATOR)?;
        if amount < 0 {
            return Err(Error::InvalidAmount);
        }

        let cleared = storage::clear_approval_count(&e, &token, &from, &to, amount)
            .ok_or(Error::ApprovalNotFound)?;
        TransferApprovalReset { caller, token, from, to, amount, cleared }.publish(&e);
        Ok(cleared)
    }

    // Mirrors the reference's `approvedCount`.
    /// The current approval count for `(token, from, to, amount)`. A public,
    /// unauthenticated view.
    pub fn approval_count(e: Env, token: Address, from: Address, to: Address, amount: i128) -> u32 {
        storage::extend_instance(&e);
        storage::approval_count(&e, &token, &from, &to, amount)
    }

    // -----------------------------------------------------------------------
    // Item 21 — the holder's request. No role check. No reference
    // counterpart (module doc comment).
    // -----------------------------------------------------------------------

    // **Item 21's requester is the holder, not the issuer** — the spec's
    // "Send a request … to the issuer" names the sender as the one who asks.
    // The reference has no gate here either, but for a different reason — it
    // has no such function at all. Getting this backwards would invert the
    // entire item 21/22 flow.
    /// Request approval to move `amount` of `token` from `from` to `to`.
    /// Callable by `from` only (`from.require_auth()`); no role required.
    ///
    /// Two calls with identical `(token, from, to, amount)` each get a
    /// distinct id and may both be outstanding at once — see
    /// [`storage::next_request_id`].
    pub fn request_transfer(
        e: Env,
        token: Address,
        from: Address,
        to: Address,
        amount: i128,
    ) -> Result<BytesN<32>, Error> {
        storage::extend_instance(&e);
        from.require_auth();

        if amount <= 0 {
            return Err(Error::InvalidAmount);
        }

        let id = storage::next_request_id(&e, &token, &from, &to, amount);
        let request = TransferRequest {
            token: token.clone(),
            from: from.clone(),
            to: to.clone(),
            amount,
            status: RequestStatus::Pending,
        };
        storage::set_request(&e, &id, &request);

        TransferRequested { id: id.clone(), token, from, to, amount }.publish(&e);
        Ok(id)
    }

    // -----------------------------------------------------------------------
    // Item 22 — the issuer's decision on a request.
    // `CONDITIONAL_TRANSFER_OPERATOR`-gated.
    // -----------------------------------------------------------------------

    /// Approve `id`. Only a `Pending` request may be approved — an already
    /// decided one is final. Increments the same approval count as
    /// [`Self::approve_transfer`].
    pub fn approve_request(e: Env, caller: Address, id: BytesN<32>) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::CONDITIONAL_TRANSFER_OPERATOR)?;

        let mut request = storage::get_request(&e, &id).ok_or(Error::RequestNotFound)?;
        if request.status != RequestStatus::Pending {
            return Err(Error::RequestNotPending);
        }
        request.status = RequestStatus::Approved;
        storage::set_request(&e, &id, &request);
        do_approve(&e, &caller, &request.token, &request.from, &request.to, request.amount);

        TransferRequestApproved { id, caller }.publish(&e);
        Ok(())
    }

    // Item 21 leaves nothing to say a holder cannot call
    // [`Self::request_transfer`] again for the same transfer, which mints a
    // fresh id — so rejection does not need to be undoable to be workable.
    // Touching the approval count would be wrong regardless: a rejected
    // request never contributed to it, so rejecting one must not revoke an
    // approval granted by a different route for the same tuple.
    /// Reject `id`. Only a `Pending` request may be rejected; rejection is
    /// permanent — there is no re-request under the same id.
    ///
    /// Touches the approval count not at all.
    pub fn reject_request(e: Env, caller: Address, id: BytesN<32>) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::CONDITIONAL_TRANSFER_OPERATOR)?;

        let mut request = storage::get_request(&e, &id).ok_or(Error::RequestNotFound)?;
        if request.status != RequestStatus::Pending {
            return Err(Error::RequestNotPending);
        }
        request.status = RequestStatus::Rejected;
        storage::set_request(&e, &id, &request);

        TransferRequestRejected { id, caller }.publish(&e);
        Ok(())
    }

    /// The request record for `id`, or `None` if this contract has no record
    /// of it. A public, unauthenticated view.
    pub fn request(e: Env, id: BytesN<32>) -> Option<TransferRequest> {
        storage::extend_instance(&e);
        storage::get_request(&e, &id)
    }

    // -----------------------------------------------------------------------
    // Executor binding — `COMPLIANCE_MANAGER`
    // -----------------------------------------------------------------------
    //
    // Soroban has no `msg.sender`, so this rule cannot inspect who is calling
    // its notify hooks directly. Instead it stores the address of the one
    // rule engine authorised to invoke them, and each notify hook calls
    // `executor.require_auth()` — which succeeds only when the bound engine
    // is genuinely the caller (Soroban grants invoker auth to a contract for
    // the calls it directly makes), and fails for anyone calling the hook
    // directly. The binding stops anyone else from calling `transferred` to
    // consume an approval `can_transfer` never checked; see
    // `ref_transferred_only_bound_token` and
    // `an_unauthorised_direct_call_to_transferred_does_not_consume_an_approval`
    // in `src/test.rs`.

    /// Bind `executor` as the sole rule engine authorised to call this rule's
    /// notify hooks. Rejects a second binding while one is already held
    /// ([`Error::ExecutorAlreadyBound`]) — call [`Self::unbind_executor`]
    /// first to rebind.
    pub fn bind_executor(e: Env, caller: Address, executor: Address) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::COMPLIANCE_MANAGER)?;

        if storage::executor(&e).is_some() {
            return Err(Error::ExecutorAlreadyBound);
        }
        storage::set_executor(&e, &executor);
        ExecutorBound { caller, executor }.publish(&e);
        Ok(())
    }

    /// Unbind the current executor. [`Error::ExecutorNotSet`] if none is
    /// bound.
    // **`ADMIN`, not `COMPLIANCE_MANAGER`, and the asymmetry with
    // `bind_executor` is the point.**
    //
    // `bind_executor` already refuses while an executor is held, so the only
    // route to a *rebind* is through here. If a `COMPLIANCE_MANAGER` could
    // unbind, it could bind an address it controls, then call the notify hooks
    // directly — signing for itself, which is exactly what
    // `executor.require_auth()` asks for — and consume holders' approvals at
    // will.
    //
    // That is precisely the power this crate's own tests assert the role must
    // not have. Binding stays at `COMPLIANCE_MANAGER` because the first
    // binding is ordinary deployment wiring against a rule holding no state;
    // taking it away is the destructive half and needs the higher role.
    //
    // Residual, stated rather than hidden: `ADMIN` can still do this, and
    // nothing here checks the bound address is really an engine — a malicious
    // contract can impersonate one. The role boundary is the mitigation, not
    // the address check.
    pub fn unbind_executor(e: Env, caller: Address) -> Result<(), Error> {
        storage::extend_instance(&e);
        auth::require_role(&e, &caller, roles::ADMIN)?;

        let executor = storage::executor(&e).ok_or(Error::ExecutorNotSet)?;
        storage::clear_executor(&e);
        ExecutorUnbound { caller, executor }.publish(&e);
        Ok(())
    }

    /// The bound executor, or `None` if none is bound. A public,
    /// unauthenticated view.
    pub fn executor(e: Env) -> Option<Address> {
        storage::extend_instance(&e);
        storage::executor(&e)
    }
}

/// Shared by [`RuleConditionalTransferContract::approve_transfer`] and
/// [`RuleConditionalTransferContract::approve_request`]: increment the
/// approval count and emit the one event both paths agree on, so an indexer
/// watching only `TransferApproved` sees a consistent post-increment count
/// regardless of which route granted it.
fn do_approve(
    e: &Env,
    caller: &Address,
    token: &Address,
    from: &Address,
    to: &Address,
    amount: i128,
) {
    let count = storage::increment_approval_count(e, token, from, to, amount);
    TransferApproved {
        caller: caller.clone(),
        token: token.clone(),
        from: from.clone(),
        to: to.clone(),
        amount,
        count,
    }
    .publish(e);
}

// ---------------------------------------------------------------------------
// The `cmtat_types::Rule` boundary
// ---------------------------------------------------------------------------

#[contractimpl]
impl Rule for RuleConditionalTransferContract {
    // Without this check every transfer would be permitted regardless of
    // approval state.
    /// `true` only when the approval count for this exact
    /// `(token, from, to, amount)` is non-zero.
    fn can_transfer(
        e: Env,
        token: Address,
        from: AccountSnapshot,
        to: AccountSnapshot,
        amount: i128,
        _kind: TransferKind,
    ) -> bool {
        storage::extend_instance(&e);
        storage::approval_count(&e, &token, &from.address, &to.address, amount) > 0
    }

    /// Always `true` — mint has no counterpart approval to check.
    fn can_create(
        _e: Env,
        _token: Address,
        _to: AccountSnapshot,
        _amount: i128,
        _kind: TransferKind,
    ) -> bool {
        true
    }

    /// Always `true` — burn has no counterpart approval to check.
    fn can_destroy(
        _e: Env,
        _token: Address,
        _from: AccountSnapshot,
        _amount: i128,
        _kind: TransferKind,
    ) -> bool {
        true
    }

    // Never rejects: a forced transfer that bypassed `can_transfer` still
    // reaches this hook and must not trap, or the forced-operation
    // guarantee breaks. A no-op with nothing to consume is also fine — there
    // is no state to desynchronise, so an unapproved `transferred` simply
    // consumes nothing.
    /// Consumes one approval for this exact tuple, if the count is non-zero.
    /// Never rejects — a no-op for `amount == 0` or when there is nothing to
    /// consume. Requires the bound executor's authorisation
    /// ([`Error::ExecutorNotSet`] if none is bound).
    fn transferred(
        e: Env,
        token: Address,
        from: AccountSnapshot,
        to: AccountSnapshot,
        amount: i128,
        kind: TransferKind,
    ) {
        storage::extend_instance(&e);
        let executor = match storage::executor(&e) {
            Some(executor) => executor,
            None => panic_with_error!(&e, Error::ExecutorNotSet),
        };
        executor.require_auth();
        if amount == 0 {
            return;
        }
        // **A seizure must not spend the holder's own approval.**
        //
        // An approval is permission the *holder* obtained for a transfer they
        // intended to make; a court order moving the same amount to the same
        // address is a different act that happens to look identical from here.
        // If a `forced_transfer` consumed the approval, a seizure of
        // alice->bob 50 would make alice's own approved transfer of 50 fail.
        //
        // `TransferKind` exists precisely so a rule can tell these
        // apart — "policy rules should exempt this kind; bookkeeping rules must
        // still apply it". This is a policy rule, so it exempts.
        if matches!(kind, TransferKind::Forced) {
            return;
        }
        if let Some(remaining) =
            storage::decrement_approval_count(&e, &token, &from.address, &to.address, amount)
        {
            TransferConsumed { token, from: from.address, to: to.address, amount, remaining }
                .publish(&e);
        }
    }

    /// No-op; mint has no counterpart approval (see [`Self::can_create`]).
    /// Still requires the bound executor's authorisation — see
    /// [`Self::transferred`].
    fn created(e: Env, _token: Address, _to: AccountSnapshot, _amount: i128, _kind: TransferKind) {
        storage::extend_instance(&e);
        let executor = match storage::executor(&e) {
            Some(executor) => executor,
            None => panic_with_error!(&e, Error::ExecutorNotSet),
        };
        executor.require_auth();
    }

    /// No-op; burn has no counterpart approval (see [`Self::can_destroy`]).
    /// Still requires the bound executor's authorisation — see
    /// [`Self::transferred`].
    fn destroyed(
        e: Env,
        _token: Address,
        _from: AccountSnapshot,
        _amount: i128,
        _kind: TransferKind,
    ) {
        storage::extend_instance(&e);
        let executor = match storage::executor(&e) {
            Some(executor) => executor,
            None => panic_with_error!(&e, Error::ExecutorNotSet),
        };
        executor.require_auth();
    }
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------
//
// Every privileged mutator carries the acting `caller`; `request_transfer`
// carries `from` in its place, since it has no privileged caller distinct
// from the holder, as in `cmtat-token`'s `AddressFrozen`/`ForcedTransfer`.

/// The rule was constructed. Records the configuration chosen at deploy time.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Constructed {
    #[topic]
    pub owner: Address,
    pub role_provider: Option<Address>,
}

/// An approval was granted for `(token, from, to, amount)`, whether directly
/// via `approve_transfer` or via an approved request. `count` is the
/// post-increment value — mirrors the reference's `TransferApproved`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TransferApproved {
    pub caller: Address,
    pub token: Address,
    pub from: Address,
    pub to: Address,
    pub amount: i128,
    pub count: u32,
}

/// Every approval for `(token, from, to, amount)` was discarded at once.
/// `cleared` is how many there were. Mirrors the reference's
/// `TransferApprovalReset`.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TransferApprovalReset {
    pub caller: Address,
    pub token: Address,
    pub from: Address,
    pub to: Address,
    pub amount: i128,
    pub cleared: u32,
}

/// One approval for `(token, from, to, amount)` was cancelled directly by the
/// issuer. `remaining` is the post-decrement count.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TransferApprovalCancelled {
    pub caller: Address,
    pub token: Address,
    pub from: Address,
    pub to: Address,
    pub amount: i128,
    pub remaining: u32,
}

/// One approval for `(token, from, to, amount)` was consumed by a matching
/// `transferred` call. `remaining` is the post-decrement count.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TransferConsumed {
    pub token: Address,
    pub from: Address,
    pub to: Address,
    pub amount: i128,
    pub remaining: u32,
}

/// A holder requested approval of a specific transfer.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TransferRequested {
    #[topic]
    pub id: BytesN<32>,
    pub token: Address,
    pub from: Address,
    pub to: Address,
    pub amount: i128,
}

/// `id` was approved.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TransferRequestApproved {
    #[topic]
    pub id: BytesN<32>,
    pub caller: Address,
}

/// `id` was rejected.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TransferRequestRejected {
    #[topic]
    pub id: BytesN<32>,
    pub caller: Address,
}

/// `executor` was bound as the sole rule engine authorised to call this
/// rule's notify hooks.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExecutorBound {
    #[topic]
    pub executor: Address,
    pub caller: Address,
}

/// `executor` was unbound.
#[contractevent(sparse = false)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExecutorUnbound {
    #[topic]
    pub executor: Address,
    pub caller: Address,
}
