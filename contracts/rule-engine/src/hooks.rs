//! The `cmtat_types::RuleEngine` boundary — what a bound token talks to.
//!
//! Six functions, two families:
//!
//! - **Gate** (`can_transfer`/`can_create`/`can_destroy`) — unauthenticated
//!   public views. No `require_auth`, matching the reference, where
//!   `canTransfer` and the detect functions are ungated while only the
//!   state-changing hooks carry `onlyBoundToken` — this is what lets a wallet
//!   pre-flight a transfer off-chain. **An unbound token's gate raises
//!   `TokenNotBound`** rather than answering `false`.
//!
//!   Answering `false` would be equally fail-closed, but it would be a *lie
//!   about the reason*: the token maps a `false` to
//!   `TransferRejectedByRuleEngine`, so an operator who attached an engine and
//!   forgot `bind_token` is told a compliance rule refused their transfer.
//!   Nothing in the message points at the binding, and the notify path's
//!   precise `TokenNotBound` is unreachable on an ordinary operation because
//!   the gate runs first and aborts. "This engine does not serve that token" is
//!   not the same answer as "policy says no", and a simulation is better served
//!   by the truth than by a plausible falsehood.
//! - **Notify** (`transferred`/`created`/`destroyed`) — state-changing, may
//!   **not** reject. Requires **both** halves of authentication:
//!
//!   ```text
//!   token.require_auth();                 // the token proves it is the caller
//!   if !is_bound(token) { panic; }         // and it is a token this engine trusts
//!   ```
//!
//!   Without `require_auth`, `token` is an unauthenticated parameter and any
//!   contract could report movements as any token. Without the bound check,
//!   an unbound token could drive rule state that only a bound one should
//!   reach. Each half is independently load-bearing — `src/test.rs` proves
//!   both by deleting the line that guards it.
//!
//! Both families consult the same flat, ordered rule list
//! (`storage::rules`): gate ANDs the rules' answers together, short-circuiting
//! on the first `false`; notify calls every rule unconditionally, since a
//! notification cannot be rejected.
//!
//! # A trapping rule aborts the call — except on the forced path
//!
//! No `try_invoke` wrapping on ordinary operations. If a registered rule traps,
//! the whole operation aborts — failing closed rather than silently
//! desynchronising a stateful rule or disguising a broken contract as a policy
//! rejection.
//!
//! ⚠ **`TransferKind::Forced` is the exception.** The three notify hooks below
//! call `try_transferred` / `try_created` / `try_destroyed` and discard the
//! result when the operation is forced, so a trapping rule cannot block a court
//! order. A rule that exhausts the transaction's resource limits still can,
//! since no `try_` catches that (`security-notes.md` SN-24). The cost — a bookkeeping rule silently not recorded during a seizure
//! — is recorded as `security-notes.md` SN-3. The escape hatch is
//! `registry::remove_rule`, which does **not** consult the rules at
//! all and so is unaffected by one of them trapping —
//! `remove_rule_works_while_a_trapping_rule_is_registered` in `src/test.rs`
//! pins this.

use soroban_sdk::{contractimpl, panic_with_error, Address, Env};

use cmtat_types::{AccountSnapshot, RuleClient, RuleEngine, TransferKind};

use crate::errors::Error;
use crate::{storage, RuleEngineContract, RuleEngineContractArgs, RuleEngineContractClient};

// **A rule may not block an enforcement action.**
//
// D-24 promises that a rule cannot stop a seizure. Skipping the gate
// covers a *rejecting* rule — forced operations skip the gate entirely — but
// not a **trapping** one: a panic in a notify hook aborts the caller's whole
// invocation, the `forced_transfer` included. Both rules this project ships
// panic `ExecutorNotSet` when unbound, so without this a single
// `unbind_executor` would disarm every court order against every bound token.
//
// So on `TransferKind::Forced` each rule is called through `try_*` and its
// failure discarded. **Per rule, not per batch** — a rule that traps is skipped
// and the others are still notified, which the token's own `try_` could not
// do: there, one bad rule would rob every well-behaved rule of the same
// notification.
//
// It swallows nothing on a non-forced path: there the rule *is* the policy and
// failing closed is correct. The engine's own failures below (`TokenNotBound`)
// are this contract's to raise and the token's to absorb: on the forced path
// the token calls these hooks through `try_*` as well (`cmtat-token`'s
// `rule_engine::notify`), so unbinding the token cannot block a seizure
// either.
fn notify_transferred(
    e: &Env,
    rule: &Address,
    token: &Address,
    from: &AccountSnapshot,
    to: &AccountSnapshot,
    amount: i128,
    kind: &TransferKind,
) {
    let client = RuleClient::new(e, rule);
    if matches!(kind, TransferKind::Forced) {
        let _ = client.try_transferred(token, from, to, &amount, kind);
    } else {
        client.transferred(token, from, to, &amount, kind);
    }
}

fn notify_created(
    e: &Env,
    rule: &Address,
    token: &Address,
    to: &AccountSnapshot,
    amount: i128,
    kind: &TransferKind,
) {
    let client = RuleClient::new(e, rule);
    if matches!(kind, TransferKind::Forced) {
        let _ = client.try_created(token, to, &amount, kind);
    } else {
        client.created(token, to, &amount, kind);
    }
}

fn notify_destroyed(
    e: &Env,
    rule: &Address,
    token: &Address,
    from: &AccountSnapshot,
    amount: i128,
    kind: &TransferKind,
) {
    let client = RuleClient::new(e, rule);
    if matches!(kind, TransferKind::Forced) {
        let _ = client.try_destroyed(token, from, &amount, kind);
    } else {
        client.destroyed(token, from, &amount, kind);
    }
}

#[contractimpl]
impl RuleEngine for RuleEngineContract {
    fn can_transfer(
        e: Env,
        token: Address,
        from: AccountSnapshot,
        to: AccountSnapshot,
        amount: i128,
        kind: TransferKind,
    ) -> bool {
        storage::extend_instance(&e);
        if !storage::is_bound(&e, &token) {
            panic_with_error!(&e, Error::TokenNotBound);
        }
        for rule in storage::rules(&e).iter() {
            let client = RuleClient::new(&e, &rule);
            if !client.can_transfer(&token, &from, &to, &amount, &kind) {
                return false;
            }
        }
        true
    }

    fn can_create(
        e: Env,
        token: Address,
        to: AccountSnapshot,
        amount: i128,
        kind: TransferKind,
    ) -> bool {
        storage::extend_instance(&e);
        if !storage::is_bound(&e, &token) {
            panic_with_error!(&e, Error::TokenNotBound);
        }
        for rule in storage::rules(&e).iter() {
            let client = RuleClient::new(&e, &rule);
            if !client.can_create(&token, &to, &amount, &kind) {
                return false;
            }
        }
        true
    }

    fn can_destroy(
        e: Env,
        token: Address,
        from: AccountSnapshot,
        amount: i128,
        kind: TransferKind,
    ) -> bool {
        storage::extend_instance(&e);
        if !storage::is_bound(&e, &token) {
            panic_with_error!(&e, Error::TokenNotBound);
        }
        for rule in storage::rules(&e).iter() {
            let client = RuleClient::new(&e, &rule);
            if !client.can_destroy(&token, &from, &amount, &kind) {
                return false;
            }
        }
        true
    }

    fn transferred(
        e: Env,
        token: Address,
        from: AccountSnapshot,
        to: AccountSnapshot,
        amount: i128,
        kind: TransferKind,
    ) {
        storage::extend_instance(&e);
        token.require_auth();
        if !storage::is_bound(&e, &token) {
            panic_with_error!(&e, Error::TokenNotBound);
        }
        // **A zero-value notification can be driven by anybody.**
        // `transfer_from(victim, anyone, 0)` needs no allowance —
        // `spend_allowance` returns `Ok` at zero — so any address can drive the
        // notify path against an arbitrary `(from, to)` pair. The engine
        // therefore returns before notifying any rule at zero, which covers
        // every registered rule, including rules this project does not write.
        // `rule-conditional-transfer`'s header describes the harm to a stateful
        // rule: an approval read off an event, griefed down to zero by a
        // stranger.
        //
        // ⚠ Rule authors must know the consequence: a stateful rule does not see
        // zero-value notifications. A movement of nothing is not an event a rule
        // should be able to be griefed with. It is stated here and in
        // `security-notes.md` (D-61).
        if amount == 0 {
            return;
        }
        for rule in storage::rules(&e).iter() {
            notify_transferred(&e, &rule, &token, &from, &to, amount, &kind);
        }
    }

    fn created(e: Env, token: Address, to: AccountSnapshot, amount: i128, kind: TransferKind) {
        storage::extend_instance(&e);
        token.require_auth();
        if !storage::is_bound(&e, &token) {
            panic_with_error!(&e, Error::TokenNotBound);
        }
        // Same reasoning as `transferred` above.
        if amount == 0 {
            return;
        }
        for rule in storage::rules(&e).iter() {
            notify_created(&e, &rule, &token, &to, amount, &kind);
        }
    }

    fn destroyed(e: Env, token: Address, from: AccountSnapshot, amount: i128, kind: TransferKind) {
        storage::extend_instance(&e);
        token.require_auth();
        if !storage::is_bound(&e, &token) {
            panic_with_error!(&e, Error::TokenNotBound);
        }
        // Same reasoning as `transferred` above.
        if amount == 0 {
            return;
        }
        for rule in storage::rules(&e).iter() {
            notify_destroyed(&e, &rule, &token, &from, amount, &kind);
        }
    }
}
