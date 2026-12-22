# Security notes

Accepted risks, trust assumptions, and residuals — the things that are true
about this system's security and are **not** discoverable by reading the code,
because they are decisions not to act, or reliance on something outside the
code, or the leftover after a fix.

## Why this file exists separately

Each item below is documented where it lives — in a divergence entry, a code
comment, a test. That is right for a maintainer, who arrives at the relevant file. It is
wrong for an assessor or a threat-modelling session, who needs to *enumerate*
them and has no way to. This is that enumeration.

**It is deliberately not a findings list.** It says what is true of the code as it
is: what is accepted, what is relied on, and which attacks particular guards
exist to stop, so that nobody removes one as redundant.

## How to use it for STRIDE

The **Category** column is a STRIDE hint, not an analysis. Almost everything in
this system lands in two buckets, and that is itself the useful observation:

- **Denial of service** dominates, and it takes an unusual form — *fund lock*
  and *operation availability* rather than traffic. Soroban's storage archival
  produces most of it, and the assets are already in the contract when it bites.
- **Elevation of privilege** is second, and every instance is a *privileged*
  actor exceeding an intended boundary rather than an unprivileged one crossing
  it.
- ⚠ **Spoofing is not thin.** Without the vault's engine-binding guard, an
  unprivileged account that never held a security could be paid a real
  distribution, repeatedly, from fresh addresses (**V-1**, §2b). Not a privileged actor exceeding a boundary — an
  ordinary one crossing it.

Tampering and Information disclosure are thin here for structural reasons worth
stating once: authentication is the host's (`require_auth`), all contract state
is public by design (spec item 20's "anyone may know"), and there is no
off-chain trusted input other than the role provider. **Spoofing has no such
structural reason** — its one path, V-1, sits at the first place two contracts
have to agree about a third's state.

**Repudiation depends on event retention.** Every
privileged action emits an event carrying its caller, but nothing here analyses
event retention, and Soroban RPC keeps events for a bounded window far shorter
than an instrument's life. Whether the audit trail survives long enough to
be evidence is an open question, not a documented property.

---

## 1. Trust assumptions

Things relied on that no test in this repository can demonstrate.

⚠ **TA-1 is the exception**, and it is worth stating rather than quietly
leaving it in the list. `a_read_entering_at_the_engine_may_call_back_into_the_token`
exercises Soroban's re-entrancy rule directly, and the `Error(Context, InvalidAction)`
behind the snapshot engine's read path (`conformance.md`, snapshot engine
section) is the same property observed from the other side. It stays in this table because what the table records is the *reliance*,
and `snapshot-engine`'s whole read path depends on the rule's **direction** as
well as its existence.

| # | Assumption | If it were false | Category |
| --- | --- | --- | --- |
| TA-1 | **Soroban forbids re-entrancy.** The pre-state `AccountSnapshot` is read, then validated, then applied; nothing can mutate a balance in between. In-window external calls are `has_role` into the role provider and `operate_on_transfer` into the snapshot engine | The snapshot-vs-apply window becomes exploitable and the guard chain validates against stale state. This is the platform property the whole validator design rests on | Tampering |
| TA-2 | **The role provider is honest and available.** It is issuer-chosen, called during the window above, and its `has_role` answer is taken as fact | A malicious provider grants itself every role; an unavailable one fails privileged operations closed | Elevation of privilege |
| TA-3 | **`ADMIN` is total.** `ADMIN` is a fallback for every role check, by design | An `ADMIN` compromise is a complete compromise of the affected contract. No mitigation exists or is intended — this is the shape of the design, recorded so it is not mistaken for an oversight | Elevation of privilege |
| TA-4 | **The operator runs the refresh obligation.** Snapshot data outlives any TTL the network permits, so it must be re-extended indefinitely, forever. Items 15-20 live in the snapshot engine, so this spans **two contracts**: the keys are the engine's, the account set is derived from the token's events | Entitlement evidence becomes unreadable until someone pays to restore it — and per SN-4 below, worse than that | Denial of service |
| TA-5 | **A snapshot engine is attached, and stays attached.** A token with none records nothing and transfers normally. Nothing on-chain can *require* one, because a token that never declares a dividend legitimately has none | Every transfer in the unattached window has entitlement evidence that was **never written** — not archived, not restorable, so no restore recovers it. Mitigated one-directionally only: once attached, an engine can be replaced but never detached (D-53), and the scenarios' deployment verifies the attachment, as runbook §3 has an issuer's deployment do by hand — but neither helps a deployment that was never wired. Runbook §3 | Denial of service |
| TA-6 | **Every contract is deployed from a wasm hash.** From protocol 28 (live on both networks) a contract can be deployed from an executable reference (CAP-85), whose owner can repoint its code at any time without calling it (`tests/executable_ref.rs`). The contracts cannot detect it: `executable()` resolves the reference | Deactivation (item 9) and the admin-only `upgrade` protect nothing, and the seven deployables with no `upgrade` become mutable by a third party. stellar-cli's `contract deploy` and `cmtat-cli`'s scenarios deploy from wasm hashes; `cmtat-cli`'s `status` and `refresh` report any contract they reach from the token, or are named with `--engine` or `--contract` (the distribution vault among them), whose executable is not a wasm hash or a Stellar Asset Contract and exit 2, unless the operator has accepted that exact reference as a trusted third party's (`--accept-reference`, refused on the token; the tool cannot tell who deployed a contract), while `refresh` and `restore` go on maintaining every other contract; a deployment by other tooling can also be checked once from its instance ledger entry (runbook §4, with the pinned stellar-cli) | Tampering |

## 2. Accepted risks

Decided, with reasoning, and with the condition that would reverse the decision.

### AR-1 — A pause spanning a claim deadline nullifies that window

**Category:** Denial of service (fund lock), with an Elevation-of-privilege
flavour: the actor is privileged and exceeds an intended boundary.

`claim_deadline` is wall-clock and `pause` gates `claim` and both pushes, so a
`PAUSER` can pause before a window closes, let it lapse, unpause, and `reclaim`
the whole deposit to any address. Reproduced: a holder entitled to 1,000 ended
with 0.

**Accepted** on the basis that a CMTAT vault's operators are
identified and accountable rather than anonymous, and that the same key already
chooses where reclaimed funds go.

**Reverses if** the vault is ever operated by parties who are not
contractually accountable to the holders, or if an issuer requires the claim
window to be a guarantee rather than an undertaking. The fix is then to freeze
the deadline for the duration of a pause — not a deadline-extension setter,
which only helps an operator who wants to do the right thing.

Pinned by `accepted_risk_a_pause_spanning_the_deadline_nullifies_the_claim_window`.

### AR-2 — An exclusion spanning a claim deadline sends that share to `reclaim`

**Category:** Elevation of privilege: the actor is privileged and can move a
holder's share to an address of its choosing.

Eligibility is read at payout, and `set_eligibility` and `reclaim` are
both operator actions. A `DISTRIBUTION_OPERATOR` can exclude a holder just
before a distribution's `claim_deadline`, re-admit them just after it, and a
`distribution_withdraw` holder can then `reclaim` that holder's share to any
address. Reproduced: supply 900, carol holds 300 of a 900 deposit, deadline
200; excluded at 199, re-admitted at 201, `reclaim` returns 300.

**Accepted** on AR-1's basis: a CMTAT vault's operators are
identified and accountable, and the same keys already choose where reclaimed
funds go. Both changes are public: each emits `EligibilitySet` with the
account, the caller and the flag, so the window in which a holder was excluded
can be shown afterwards. AR-1's remedy does not cover this one: freezing the
deadline during a pause does nothing to an exclusion.

**Reverses if** AR-1 reverses, or if an issuer must show that an exclusion was
not used to divert a share. The fix is then a per-distribution record of each
holder excluded when the window closed, which `reclaim` would hold back for
that holder instead of sweeping.

Pinned by `accepted_risk_an_exclusion_spanning_the_deadline_leaves_the_share_to_reclaim`.

## 2b. What the vault's guards stop

Each guard below looks removable when read alone. This section says what happens
without it.

### V-1 — an orphaned snapshot engine would pay live balances to anyone

**Category: Spoofing / theft, unprivileged. Stopped** by the vault's binding check —
`Error::SnapshotEngineNotCurrent` (14419).

Four links:

1. `snapshot_balance_of_exact` rejects a *time* that was never scheduled, then
   resolves through `resolve_account`, which falls through to the bound token's
   **live** balance for any account with no entry covering that time. That is
   correct by design and matches the reference's `_valueAt` — an account that
   never moved holds today what it held then.
2. It stops being correct the moment an engine stops being told about transfers,
   because then *no* account has entries and every one of them resolves live.
3. The vault's claim marker is `Claimed(id, address)`. The same tokens moved to
   a fresh address are a fresh claim.
4. The vault's engine binding is **constructor-only, with no setter**, while the
   token's `set_snapshot_engine` may replace its engine — sanctioned, and the
   documented escape from an unreachable one (D-53, SN-6).

**So a permitted admin action puts the system into state 2, and 2 + 3 pays
strangers.** The trigger that matters is not a misconfiguration; it is the
supported operation.

**Without the binding check and `add_paid`'s bound**, against a 300-unit
distribution over a 300-unit supply, six addresses that held nothing at the
record date would each be paid 100: `paid` would reach 600 against an `amount`
of 300, the vault would go to zero, and a second, separately funded
distribution would be left unable to pay anyone. The over-paid distribution
could not be reclaimed either (S-3). The `v1_*` and
`deposit_is_refused_against_an_orphaned_engine` tests in
`distribution-vault/src/test.rs` pin the binding check.

**The guard checks the binding; it does not change the read.** `open_claims`,
`claim`, both pushes and `claimable` establish that the vault's engine is
still the token's — `engine.bound_token()` → `token.snapshot_engine()`, required
to round-trip — before reading any balance they will pay against. The
divergence it creates is D-59.

**The read stays as it is, deliberately.** With the binding intact
the fall-through is sound and provably so: a snapshot must be scheduled before
its time, scheduling happens on an attached engine, and an attached engine sees
every subsequent transfer — so anyone who moved after attachment has an entry,
and anyone who did not still holds what they held. Only severing the binding
breaks that. Making `_exact` refuse to fall through would break every dormant
holder, which is the typical holder.

**A backstop, not the guard**: `add_paid` (`Error::DistributionExhausted`, 14418)
refuses a claim that would take a distribution past its own `amount`. It bounds
the blast radius, and is kept because reaching it means the balances the vault
divided do not sum to the supply it divided by — a condition the binding check prevents but
does not detect. It changes
"every distribution's funds" to "this distribution's funds" and nothing else.

**Recovery.** `reclaim` is deliberately not gated: it sweeps to the issuer
rather than paying holders, and gating it would convert a payout hole into a
fund lock. Re-pointing the token does **not** restore claims (SN-14):
re-attachment rewrites `SnapshotEngineBoundSince` to *now*, later than any past
record date, so the guard stays closed — deliberately, because the engine heard
nothing while it was detached. The check **is** a latch, and that is the point.
The sound exits are `reclaim` (which treats a stranded engine as permanent
unopenability) or a vault built against the token's current engine.

**Pinned** by the `v1_*` tests in `distribution-vault/src/test.rs`. With the guard
removed, the ones that still pass are those asserting what the guard does not
change: a current engine pays normally, an orphaned one is still reclaimable.

### S-3 — `reclaim` never hands a negative amount to the settlement asset

**Category: Denial of service (fund lock) + diagnostics.** Defence in depth.

`reclaim` computes `record.amount.checked_sub(record.paid)`. `checked_sub`
guards overflow, **not sign** — with `paid > amount` it returns an ordinary
negative `i128`. Passed on to `settlement.transfer`, nothing would be stolen: the
Stellar Asset Contract refuses a negative amount. But the distribution could
never be resolved, and the refusal would reach the operator as
`Contract(8)` — a code from outside this vault's 14000s band, which the vault's
own generated client cannot decode. Measured: `Err(Err(Contract(8)))`. That is
exactly the cross-contract decoding failure `errors.rs`'s module header warns
about, landing on a money path.

So `reclaim` checks the sign. **Unreachable given `add_paid`**, and guarded anyway. One comparison, and it is
the difference between a vault error naming its cause and an opaque abort from
a contract the operator never called. Recorded here as defence in depth so it is
not later deleted as dead code. `Error::DistributionExhausted`.

### S-4 — why `set_claim_deadline` exists

**Category: Denial of service (fund lock).** Without it, nobody could release the
money, the issuer included.

`reclaim` needs `window_closed`, which is `false` for `claim_deadline: None` at
every timestamp there is; its emergency rescue fires only for `state == Funded`.
So a distribution created without a deadline and then **opened** could never be
resolved, and every unclaimed unit would stay in the vault — including
the floor residue that integer division leaves on very nearly every
distribution.

**The setter adds an exit rather than removing the configuration.** `None` is a
supported shape, so it is not rejected at creation. Extending `reclaim`'s rescue to `Open` is also rejected:
the rescue may fire before a window closes *only* because it fires where no
entitlement can ever exist, and an open distribution has claimants.

So `set_claim_deadline` adds a deadline where there is none and never changes
one that exists. `DISTRIBUTION_OPERATOR`, matching the reference's
`setTimeLimitToWithdraw`. **No minimum window**: neither the specification,
which says nothing about claim deadlines at all, nor `CMTA/IncomeVault`, which
leaves the length to its operator, supports one, and a floor would be this implementation substituting its policy for the
issuer's (D-60). Two further reasons against one: AR-1 already accepts
something stronger — a `PAUSER` can pause across a deadline and reclaim
everything — so a floor would guard the ordinary case and not a hostile
operator; and if a jurisdiction's statutory unclaimed-property period is the
right number, that is a legal question rather than one to answer with a
constant. How long a window runs is the issuer's choice, as it is upstream.

### Smaller guards, and what each stops

| Guard | Without it |
| --- | --- |
| `reclaim` reads `snapshot_total_supply_exact` only when the snapshot exists | The read traps on a `Funded` distribution whose snapshot was never scheduled: a trap on the recovery path, on the distribution the recovery exists for |
| `open_claims` is gated by `pause` | During a pause called because the configuration is wrong, an operator could still fix the denominator, irreversibly |
| The rule engine's three notify hooks skip a zero amount | `transfer_from(victim, anyone, 0)` needs no allowance, so anyone could change a stateful rule's records. Rules therefore do not see zero-value notifications (D-61) |
| `p55-adapter`'s constructor refuses a `permission_set_id` whose ids saturate | **Every** `role_id` of such a set collapses onto `u64::MAX`, so one balance there would confer every CMTAT role |
| `reclaim`'s rescue treats a stranded engine as permanent unopenability | Funding a distribution and then replacing the engine, both permitted, would shut `open_claims`, `set_claim_deadline` and `reclaim` at once. The rescue is sound because `bound_since` only moves forward |
| `bound_since < snapshot_time` is strict | An engine attached in the record-date ledger would pass while transfers earlier in that ledger went unrecorded: V-1 with the guard green |

## 3. Residuals

What each guard does not reach, and how far each network limit does.

| # | Residual | Category |
| --- | --- | --- |
| SN-1 | **`ADMIN` can still rebind a rule's executor.** `unbind_executor` is `ADMIN`-only so a `COMPLIANCE_MANAGER` cannot seize a rule's notify hooks; `ADMIN` can, as TA-3 already implies | Elevation of privilege |
| SN-2 | **Nothing checks a bound executor is really a rule engine.** A malicious contract can impersonate one. The role boundary is the mitigation, not an address check — and an interface probe would not help, since a hostile contract can answer it | Spoofing |
| SN-3 | **A bookkeeping rule that fails during a seizure is silently not recorded.** Forced operations call rules through `try_*` so a trapping rule cannot block a court order, and the token calls the engine through `try_*` on the same path so an engine that traps, or that has unbound the token, cannot either; the cost is that a legitimate failure is also discarded, for one rule when a rule fails and for every rule when the engine does: after `unbind_token` the engine records no seizure until the token is bound again. Deliberate: a regulatory order outranks a rule's accounting | Repudiation |
| SN-4 | **Cold snapshot-registry archival stops scheduling and all distributions while transfers keep working.** `first_pending_index` and `locate` binary-search the whole registry, so their first probe is a cold historical slot. The refresh tool sweeps every slot, so exposure is bounded by refresh cadence rather than eliminated. ⚠ **The registry is the engine's**, so the failure surfaces as a cross-contract call failing, which an operator will first read as "the engine is broken" rather than "one ledger entry needs restoring" | Denial of service |
| SN-5 | **`reclaim` depends on `snapshot_total_supply_exact`**, so SN-4 can block the zero-supply rescue path until the slot is restored. The snapshot-gone rescue is unaffected — the check short-circuits | Denial of service |
| SN-6 | **A replaced snapshot engine leaves its history behind.** Detaching is refused outright; replacing deliberately is not, because replacement is the only escape from an unreachable engine (D-53). The old engine's entries stay where they are and archive unless separately refreshed with `--engine`. The archiving is the residual, and after a replacement a vault bound to the old engine refuses every payout; `reclaim` is its recovery path. The severe consequence — a vault reading an engine nothing updates, which would pay live balances — is stopped by the binding check: the vault refuses to pay against an engine the token is no longer bound to (`SnapshotEngineNotCurrent`, **V-1**) | Denial of service **and** Spoofing — see V-1 |
| SN-7 | **A deployed contract that is not a rule still registers.** `add_rule` establishes that the candidate is a deployed Wasm contract, which is the only half of `ERC165Checker`'s job Soroban can express — a contract's ABI is not queryable on-chain. So an operator can still register the wrong contract and discover it as a total transfer outage on every bound token. `RULES_MANAGER`-gated, recoverable in one `remove_rule`. A behavioural probe was considered and rejected: it cannot distinguish "not a rule" from "a rule that dislikes fabricated arguments", and would make a rule whose gate legitimately traps unregisterable (D-34) | Denial of service |
| SN-8 | **A vault has no cap on excluded accounts.** Each exclusion is one `Ineligible(account)` entry, read only when that account is paid, and `open_claims` reads none, so no network limit bounds how many accounts an issuer excludes. Each entry pays its own rent while extended. It is extended, and restored if archived, by any successful call that reads it; the excluded holder's own refused claim is rolled back, restore and extension with it, so an exclusion nothing else reads archives 120 days after it was set or last read. An archived flag still refuses the payout: a call must restore it first, and then reads it as excluded. `cmtat-cli refresh` does not extend these flags (runbook §4) | — |
| SN-9 | **The snapshot engine is called once per batch element, not once per batch.** `batch_transfer` and its siblings loop, and each iteration is a separate `operate_on_transfer` that walks the pending registry again. Bounded rather than closed: the network bounds a batch — with an engine attached and the contracts as Wasm, the footprint binds at 48 items with a snapshot due and the instruction limit at 34–35 at the engine's maximum queue depth, and `batch_forced_transfer` lowest, at 26 and 29 (footprint) (SN-15, SN-22, divergence D-55). The walk counts down from the newest, so its length *is* the pending count, which is the whole of SN-15; the shape is per-element and would need a batch hook on the engine to change. "Thousands of persistent reads" is not reachable | Denial of service |
| SN-10 | **A settlement asset that rebases downward after a good deposit still under-funds.** `deposit` measures the vault's balance either side of the transfer and rejects a shortfall, which closes fee-on-transfer completely; it cannot close rebasing, because the shortfall appears after the only moment the vault is looking. Tail claimants revert forever on a distribution that was correctly funded at the time, and so does a push once it reaches them: `distribute` with the asset's own error, `distribute_best_effort` with `VaultCannotPay`. No deposit-time check reaches this — the mitigation is operator diligence over a settlement asset that is per-distribution and unvetted. Closing it would mean measuring on every claim rather than once per deposit, and is worth doing only if a rebasing asset is ever actually proposed for a security-token payout, which would itself be the thing to question first | Denial of service |
| SN-11 | **Upgrading a live token to a *different variant's* wasm is accepted, and silently disables whatever the thinner variant lacks.** `upgrade` gates on owner and not-deactivated only, so a Standard token accepts the Light wasm. **Demonstrated**: a bound, rejecting rule engine blocked a transfer; after the upgrade the identical transfer succeeded and moved tokens, with no error, no event and no `rule_engine()` getter left to observe the stale binding. Separately, 60 of a holder's 100 tokens stayed frozen and enforced while every entry point that could unfreeze them was gone. **Not guarded, deliberately**: `upgrade` already accepts arbitrary wasm, so an owner who can do this can do strictly worse, and a variant check would stop only the honest mistake while implying a safety the operation does not have. The mitigation is that the failure modes are written down — runbook §2b, "Swapping a token between variants" — rather than discovered | Elevation of privilege / Tampering |
| SN-12 | **A claim requires the token contract to be readable, even where the engine alone could answer it.** The vault's binding check calls `token.snapshot_engine()` on every paying call, including a claim by a holder *with* a recorded snapshot entry, which would otherwise not touch the token at all — only the fall-through does. So an archived token instance fails every claim, including ones the engine could answer alone. Not designed away: the token is the only authority on which engine is current, so the coupling is the fix. Bounded by the same operator obligation as TA-4/§1 of the runbook, and the archived-token case is catastrophic for other reasons anyway | Denial of service |
| SN-13 | **AR-1 reaches distributions created without a deadline.** A distribution with `claim_deadline: None` has no window for a `PAUSER` to pause across, but `set_claim_deadline` creates one where an operator chooses to. The accepted risk is unchanged in shape; it covers that configuration too. Mitigated only partly: `set_claim_deadline` is itself pause-gated, so the clock cannot be *started* while claims are frozen, but it can be started and then paused across | Denial of service (fund lock) |
| SN-14 | **An identity check alone would not stop E1 → E2 → E1**, so the vault also checks when the engine was attached. The token stamps `SnapshotEngineBoundSince` on every attachment — including a re-attachment, which is the case that matters — exposes it as `snapshot_engine_bound_since()`, and the vault requires `bound_since < record.snapshot_time`. Identity alone asks "is this the token's engine?"; the stamp asks "has it been, continuously, since the balances we are about to pay against were taken?". Re-attachment rewrites the stamp, so the churned case fails closed — correctly, because those balances cannot be trusted. Pinned by `v1_repointing_the_token_does_not_restore_claims` | Spoofing / theft |
| SN-15 | **The pending queue and a batch spend the same footprint.** `footprint = 6 + 4·items + 1·pending` with snapshots pending and none due, `10 + 8·items` with a snapshot due, read from `resources()` with natively registered contracts and asserted in `issuance.rs`, and the host refuses a batch past 400 entries (`the_host_refuses_a_batch_past_the_footprint_limit`: 51 items fit at 190 pending, 52 do not). A deployed batch also reads the code entry of every contract it calls (token, engine, and rule engine and rules when attached); the figures measured with the contracts as Wasm include those reads. With the contracts as Wasm and a snapshot due, it is the limit that binds a deployed token, at 48 items; at a full pending queue the instruction limit binds first, at 34–35 (divergence D-55). No batch entry point caps its length, so a batch past any limit fails atomically, in simulation, with nothing written. ⚠ **A probe that does not reset `Env`'s default test budget, which is far below mainnet, measures the harness** and reports fits the network exceeds; measure with `resources()` and with the contracts as Wasm | Denial of service |
| SN-16 | **Settlement tokens not attributable to a live distribution are locked in the vault forever.** The only outbound transfers are a holder payout (`claim`, and the push loop both `distribute` paths share, `claim.rs`'s `push`) and `reclaim` of exactly `amount − paid`. There is no sweep, no owner withdrawal, no raw-balance rescue. `deposit` accepts a surplus deliberately (`distribution.rs`, the comment beginning "Under-funding only") and calls it "untracked dust… dust in the vault harms nobody" — true of the rebase case it has in mind, and the same property covers an unbounded amount arriving by ordinary mistake, since the vault address is public in every `DistributionCreated` event. `IncomeVault` has `withdrawAll` for this; ours has no counterpart. **Accepted**, deliberately: every outflow stays tied to a distribution. The closure, if one is wanted, is a sweep bounded at `balance − Σ outstanding obligations` | Denial of service |
| SN-17 | **`distribute`'s cost scales with holders, not with excluded accounts.** `distribute` reads one eligibility flag per holder, so its cost is `O(holders)` whoever is excluded, and an excluded holder is skipped before any transfer. With the contracts as Wasm, 38 holders fit on a Stellar Asset Contract (events) and 42 on a CMTAT token (footprint, SN-22). Those holders have no snapshot history: each doubling of a holder's history adds a ledger entry, so against long histories the footprint binds below these figures (`claim.rs`). `distribute_at_its_measured_fit_with_excluded_holders` holds the largest batch, every other holder excluded, to the mainnet instruction limit. A holder's own `claim` is unaffected | Denial of service |
| SN-18 | **No minimum claim window, on either path that sets a deadline** (D-60). The specification has no concept of a claim window and `CMTA/IncomeVault` leaves the length to its operator, so a floor would be this implementation setting a policy neither authority asks for. `create_distribution` and `set_claim_deadline` apply the same rule — a deadline must be after the snapshot and after now — and how long a window runs is the issuer's | — |
| SN-19 | **`p55-adapter`'s constructor bound is a bare `panic!`, the only one in non-test contract code.** Every other constructor in the suite returns `Result<_, Error>` with a typed code, so a failed `p55-adapter` deployment surfaces as an untyped host error rather than a decodable one. Deploy-time only — nothing a live contract reaches — and the alternative is giving the adapter an error enum it otherwise has no need for, which is more surface than the check warrants. **Accepted.** If the adapter ever gains an error enum for another reason, this is the first thing to move into it | — |
| SN-20 | **A settlement token whose `transfer` returns a value cannot be paid out by any path.** SEP-41's `transfer` returns nothing, and a returned value cannot tell the vault whether money moved — a token may land the transfer and return `true`, or refuse and return `false`. So every outbound path fails on it: `claim`, `distribute` and `reclaim` with an untyped trap, because the SDK cannot convert the value, and `distribute_best_effort` deliberately, with `TransferReturnedValue`, rather than record a refusal as a payment or a payment as a refusal. `deposit` fails the same way, so such a token cannot fund a distribution; the case needs one that changes behaviour after the deposit, such as an upgraded non-SAC token, and then **the deposit is locked**. **Accepted**: the settlement token is per-distribution and chosen by the operator, and a token that breaks SEP-41's signature is not one to choose | Denial of service |
| SN-21 | **A shortfall in the vault's balance of an asset is charged to whichever distribution in that asset is paid last, not to the one that suffered it.** Every distribution paid in one asset draws on one balance. `deposit` measures each deposit, but nothing afterwards reconciles the balance against what is still owed, so after a clawback from the vault, or a downward rebase (SN-10), payouts keep succeeding until the balance runs out — on a distribution that may have been funded correctly after the loss. `vault_cannot_pay` compares the balance with one holder's payout, so `VaultCannotPay` says the vault is short, not which distribution is. Pinned by `sn21_a_shortfall_lands_on_the_distribution_paid_last`: distribution A deposited 900, 300 clawed back, distribution B deposited 900; A is paid in full, B fails with `VaultCannotPay`, and one of B's holders cannot claim. The closure is to compare the balance with Σ(`amount` − `paid`) over the asset's funded and open distributions, which needs a per-asset obligations total. **Accepted** as a known risk: the runbook tells an operator, after a clawback or a downward rebase, to compare the vault's balance with what every distribution in that asset still owes | Denial of service |
| SN-22 | **Batches whose items call another contract are bounded by the network, and which limit binds depends on the stack.** Each cross-contract call starts a Wasm instance, which natively registered contracts do not, so a cap measured natively is too high. From protocol 28 the host refunds an instance's linear memory when its call returns (`soroban-env-host` 28, rs-soroban-env #1716), so memory accumulates only for the calls still on the stack. Measured with every contract running as Wasm, the Standard+Debt token included, against `InvocationResourceLimits::mainnet()`, by `cmtat-token/tests/wasm_fit_probe.rs` — largest that fits: `distribute`, holders **38** on a Stellar Asset Contract (events) and **42** on a CMTAT token (footprint), for holders with no snapshot history — each doubling of a holder's history adds a ledger entry, so against long histories the footprint binds below these, by an amount not measured; such a batch fails atomically in simulation and is sent in smaller parts, so the cost is a failed simulation, not a stuck distribution; `distribute_best_effort` with every holder refused, **63** (memory), under the same no-history caveat, since it reads each holder's snapshot before the refusal; `schedule_distributions`, payments **54** (events); the token's batches, per entry point and configuration, in divergence D-55 — `batch_mint`, `batch_burn` and `batch_transfer` **48** with a snapshot due (footprint) and **34–35** at a full pending queue (instructions), `batch_forced_transfer` **26** and **29** (footprint); with whitelist rules and no engine, `batch_mint` / `batch_transfer` **64–66** with one rule and **13** with ten (memory). A single `transfer` with ten rules uses 6.0 MB. The partial-freeze and address-freeze batches call no other contract and are bound by the event limit. The network charges memory the same way: a 50-item `batch_mint` on a testnet token with a snapshot engine attached simulates successfully, where charging each instance until the transaction ends would need about 66 MB. Transient batches are not capped, as in OpenZeppelin's RWA token: the token's seven batches, `distribute`, `distribute_best_effort` and `schedule_distributions` take any length, fail atomically in simulation with nothing written when too large, and publish their measured fits (D-55, `claim.rs`, `schedule.rs`). Exclusions need no bound: `open_claims` reads no excluded account, so a distribution cannot become unopenable however many accounts are excluded; with the contracts as Wasm it reads the same ledger entries with 200 accounts excluded as with none (`distribution-vault/tests/wasm_fit.rs`) | Denial of service; fund lock |
| SN-23 | **Contract code is kept alive by the operator alone, and restoring a large code entry needs a fee bump.** Contracts extend only their own instance; every code entry archives 120 days after `cmtat-cli refresh` last extended it, an upgrade's new wasm included. Until someone restores it, every call that touches the contract has to restore it first: a caller that simulates gets it in its restore list and its submission pays the restore, and one that does not simulate fails. Restoring is unpermissioned: a simulating caller can restore and pay, so the cost kept off holders lands on whichever caller comes first. A restore pays the network's minimum persistent TTL in one transaction: 7 days on testnet, 120 on mainnet. Rent is charged per KB, at a rate that rises with the network's live state above mainnet's floor of 1,000 per KB, so as live state grows a large code entry's restore can exceed a plain transaction's 4,294,967,295 `fee` field. A fee bump carries it: since protocol 23 a fee-bumped transaction may declare a resource fee above its inner `fee` field, up to 2^50 stroops (stellar-core v29.0.0). `cmtat-cli` sends such a transaction as a fee bump when `--max-fee` allows it (default 4,294,967,295, so raising it is the operator's decision) and restores each code entry in its own transaction. The payer must hold the whole offer. A wallet's automatic restore without a fee bump fails on such an entry. **Accepted** as the operator's duty: `status` exits 1 on any archived or unreachable contract and on any entry under 14 days, and the monthly `refresh` keeps code alive (`runbook.md` §1) — except for any contract run from an external reference: `status` and `refresh` report each one and exit 2, which stands in for the exit 1 above until the operator accepts that exact reference with `--accept-reference`; an accepted one's tag entry and the code it names are then read, and set exit 1 in `status` and `refresh` when archived, unresolvable or reporting no TTL, or under 45 days (a monthly `status` plus two weeks, since nothing extends them; the runbook requires `status` at least monthly with an accepted reference); they are not extended or restored, so keeping them alive rests on the reference's owner (TA-6). Exit 2 from a part that could not run, such as a missing index, still covers exit 1. A code restore above the field has not been observed, since testnet's pays 7 days; it rests on reading the source | Availability |
| SN-24 | **A rule or engine can still stop a seizure by exhausting the transaction's resources.** A `try_` call catches a contract's error or trap, not a failure past the transaction's CPU, memory or ledger-footprint limits, which aborts the whole transaction whatever catches it (soroban-env-host 28.0.2, `HostError::is_recoverable`). So a rule or engine whose notification costs more than the forced operation can afford stops `forced_transfer` and `forced_burn` until `remove_rule`, which never calls a rule, or `set_rule_engine(None)` on the token removes it: one administrative transaction. The cost can grow without malice, as a rule's own state grows. The reference's forced transfer calls no rule, so nothing in its rule engine can stop it (divergence D-8). **Accepted**: the same bound as for a trapping rule on ordinary operations | Availability |

## 4. Input bounds, and where there is none

| Input | Bound | Error |
| --- | --- | --- |
| `claim_deadline` at creation | After the snapshot time **and** after now | `ClaimDeadlineInPast` (14305) |
| Amount received by `deposit` | Not less than the declared amount, measured as the vault's balance either side of the transfer, so a fee-on-transfer asset is refused. A later rebase is not (SN-10) | `DepositUnderFunded` (14306) |
| An attribute string | 300 bytes (`MAX_STRING_LEN`) | `StringTooLong` (805) |
| A rule's address | A deployed Wasm contract. Not an interface check (SN-7, D-34) | `RuleNotAContract` (11406) |
| Excluded accounts per vault | None: `open_claims` reads no excluded account (SN-8) | — |
| Scheduled payments per call | None: the network bounds it, at 54 (events) | — |
| Holders per `distribute` call | None: the network bounds it, at 38 (events) for holders with no snapshot history (SN-22) | — |
| Items per token batch | None: the network bounds it (SN-9, SN-22, divergence D-55) | — |

A batch past the network's limits fails atomically, in simulation, with nothing
written, and no fixed cap can know what an issuer attaches.

**How to measure one of these limits.** Instructions are rarely the limit that
binds: events, footprint and memory are reached first. A figure extrapolated
from instructions, or measured against a mock or a natively registered contract,
is too high. Measure with every contract running as Wasm, against
`InvocationResourceLimits::mainnet()`.

## 5. What has been checked and found clean

Stated because an enumeration of risks with no counterweight misleads. Each was
checked at the code level. Entries say what was *checked* rather than what is
*absent*: a review that finds nothing is evidence, not a proof. This
implementation has had no security audit.

- The supply invariant (Σ balances == `total_supply`) cannot be broken:
  `balance.rs` is the sole writer of both keys and every mutation routes through
  one `update`.
- All fifteen amount-taking entry points guard against negative amounts; no
  arithmetic is unchecked.
- No frozen-token escape on any spend path.
- Allowance semantics match SEP-41 including expiry-in-field; an
  archived-then-restored allowance returns correctly invalid.
- **No temporary storage anywhere**, which structurally closes the whole class
  of "an entry expiring silently flips a security default" — no double-claim, no
  unfreeze-by-archival.
- In the vault: double-claim *by the same address*, reentrancy-ordering and
  denominator-freeze hold, and `add_paid` (`Error::DistributionExhausted`,
  14418) bounds `paid` by `amount`. Note what that does and does
  not mean: the marker is per `(distribution, address)`,
  so the same *tokens* can claim again from a new address — harmless while
  balances come from a current snapshot engine, and the second half of V-1 when
  they do not.
- Authentication precedes every role check in every contract that has one — nine
of the ten deployables — and the
  optional-role-provider design degrades safely to the admin alone.

## Maintaining this file

Add an entry when a decision is taken **not** to guard something, when a guard
leaves something uncovered, or when a property is relied on that no test can
demonstrate. Each entry names where it is enforced or pinned, so this file
stays an index rather than becoming a second source of truth that can drift
from the first.
