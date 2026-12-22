# Divergence from the reference implementation

Every place this implementation behaves differently from [CMTAT Solidity][ref],
with the reason. A divergence from the reference is allowed, but it must be
deliberate, justified, and recorded here — never accidental
(`CONTRIBUTING.md`).

An empty row is a bug. If behaviour differs and is not listed, either the
difference is unintended or this file is out of date.

Entries are not sorted — the number is an identifier, not a position, and a
number is never reused, so some are absent. Index:

| | | |
| --- | --- | --- |
| D-0 | The variant composition has no reference counterpart | topology |
| D-1 | Guard composition: explicit validators | platform-forced |
| D-2 | `forced_transfer` does not burn | deliberate |
| D-3 | `forced_transfer` and the from→to allowance | settled — behaviour matches, event does not |
| D-4 | `burn_from` needs `burner_from` on the spender | follows the reference; diverges from SEP-41 |
| D-5 | Allowances carry an explicit expiry field | part platform, part policy |
| D-6 | Deactivation blocks upgrades | deliberate; precondition adopted |
| D-7 | Forced operations after deactivation | behaviour built, follows reference; question ⚠ open for CMTA |
| D-8 | Forced operations use `TransferKind` | improvement |
| D-9 | Snapshot storage model, creation semantics, archival reads | platform-forced |
| D-10 | `decimals` irrevocable | matches reference |
| D-11 | Roles in the token; an attached provider replaces them | deliberate |
| D-12 | Pause vs mint/burn configurable | spec-delegated |
| D-14 | SEP-41 `burn` reverts for holders in the reference setting | two-way conflict |
| D-15 | No holder registry | omission, made explicit |
| D-16 | Forced operations emit SEP-41 events **and** a CMTAT one | forced by SEP-41; settled |
| D-17 | The role-gated cancellation is named `issuer_burn` | platform-forced |
| D-18 | Forced operations have a dedicated role | deliberate |
| D-19 | Batch operations emit per-item SEP-41 events | forced by SEP-41 |
| D-20 | Attribute-change events carry their payload once | encoding; deliberate additions at construction |
| D-21 | `AddressFrozen` drops the reference's `data` field | scope, matching burn's reason parameter |
| D-22 | An empty batch is a no-op; only a length mismatch is rejected | follows OpenZeppelin's RWA token |
| D-23 | `mint` / `burn` events carry no operator identity | forced by SEP-41 |
| D-24 | The rule engine's enforcement point moves from notify to gate | deliberate |
| D-25 | A rule rejection is a `bool`, not an ERC-1404 restriction code | scope |
| D-26 | `currency_contract` is an explicit enum, not an `address(0)` sentinel | platform-forced |
| D-27 | Debt events carry the acting caller | improvement |
| D-28 | The rule engine may be attached by a non-admin role | deliberate |
| D-29 | Rules bind one executor; the reference binds a set | deliberate |
| D-30 | The whitelist does not screen the delegated spender | omission, made explicit |
| D-31 | Batch whitelist events report the input, not the effect | diagnostics |
| D-32 | Mint and burn carry the operator, not a spender sentinel | platform-forced |
| D-33 | `set_max_rules` rejects a cap below the current rule count | stricter, deliberate |
| D-34 | Registering a rule checks the address, not the interface | platform-forced |
| D-35 | `MAX_DECIMALS = 18` bounds an irrevocable value | platform addition |
| D-36 | Approval entry points reject a negative amount | parity of behaviour |
| D-37 | The conditional-transfer request layer has no reference counterpart | addition, spec-driven |
| D-38 | One exported name loses a word to a platform limit | platform-forced |
| D-39 | A cap on pending snapshots the reference does not have | stricter, deliberate |
| D-40 | Snapshot events carry the caller, and an `Option` not a `0` sentinel | additive |
| D-41 | The two `snapshotInfoBatch` overloads are not carried | omission, made explicit |
| D-42 | `set_document_registry` requires `ADMIN`, not the document role | deliberate |
| D-43 | The document role is checked on **both** contracts | topology |
| D-44 | The registry caps document count and URI length | stricter, deliberate |
| D-45 | `get_document` returns `Option`, not flat empty values | encoding |
| D-46 | The token raises `DocumentNotFound` before forwarding a removal | diagnostics |
| D-47 | The ERC-7551 `setTerms` overload is named `set_terms_document` | platform-forced |
| D-48 | `set_terms_document` rejects when no terms exist | behaviour, no reference state |
| D-49 | Document writes emit an actor alongside the ERC-1643 events | additive |
| D-50 | Error codes are banded per contract; the token's carry OpenZeppelin's numbers | platform-forced |
| D-51 | `document_count` / `document_name_at` have no reference counterpart | platform-forced |
| D-52 | The pre-flight surface weighs the amount; the reference's does not | deliberate |
| D-53 | A snapshot engine can be attached and replaced, never detached | stricter, deliberate |
| D-54 | The engine is called **before** the balance update; the reference calls after | deliberate ⚠ open |
| D-55 | No batch entry point caps its length; the network bounds it | matches the reference and OpenZeppelin |
| D-56 | Every string stored in instance storage is length-capped | stricter, deliberate |
| D-57 | Light keeps `token_id`; the reference's Light has no `ExtraInformationModule` | deliberate, constructor-driven |
| D-58 | Light **and Standard** can bind a snapshot engine; upstream only debt/debtEngine/snapshot can | follows the external snapshot engine |
| D-59 | The vault refuses to pay against a snapshot engine the token has replaced | addition, no reference counterpart |
| D-60 | The claim window is per-distribution and optional; the reference's is one global, mutable value | deliberate |
| D-61 | The rule engine skips zero-value notifications; the reference passes them through | stricter, deliberate |
| D-62 | `batchBalanceOf` is not carried | omission, made explicit |
| D-63 | Cross-chain and CCIP are out of scope | scope |
| D-64 | `recover_balance` has no reference counterpart | addition |
| D-65 | A frozen sender and a frozen recipient are one error | platform-forced, follows OpenZeppelin |
| D-67 | Light has `terms`; the reference's Light has no `ExtraInformationModule` | deliberate, criterion 2 |
| D-68 | `forced_burn` follows each reference base on freezing | follows reference per variant |
| D-69 | `approveAndTransferIfAllowed` is not carried | platform-forced |
| D-70 | The constructor takes no terms or information | deliberate, constructor-driven |

### Items 27-32 add no entries, deliberately

This file records divergence from **CMTAT Solidity**. There is no CMTAT Solidity
for the Distribution module: CMTA's equivalency criteria attach one note to the
whole block — *"No direct CMTAT Solidity equivalent is currently defined for
these items; they are implementation-specific."*

`CMTA/IncomeVault` is prior art, not the reference: it is a separate
repository, outside CMTAT. Departing from it is not divergence, so no rows are
filed for it.

The vault's departures from `IncomeVault` are listed with their reasons in
"The vault and `IncomeVault`" at the end of this file. Stated here so that the
absence of numbered rows reads as a decision rather than an omission.

[ref]: https://github.com/CMTA/CMTAT
[spec]: https://cmta.ch/content/8cad806da33b5cd9a43849f6d0bafe5f/cmtat-framework-functional-specifications-june-2026.pdf

## Which reference are we comparing against?

CMTAT ships **two bases with materially different guard architectures**, and
statements about "the reference" are ambiguous unless they name one:

| | `CMTATBaseCore` (Light) | `CMTATBaseCommon` (Standard) |
| --- | --- | --- |
| Guard composition | four named guards over six entry points | one `virtual` hook `_checkTransferred`, extended by modules that `override` it and dispatch to the parent **by explicit name** (`CMTATBaseCommon._checkTransferred(...)`), not via `super` |
| `forcedBurn` / `forcedTransfer` | yes / no | no / yes |
| Rule engine | no | yes |
| Snapshot | no | **also no** — see below |
| Reentrancy protection | no | `ReentrancyGuardTransient` at deployment |

**Snapshot is not part of `CMTATStandardStandalone`.** The contract's own title
line says so: *"CMTAT standard version for a standalone deployment (without
proxy) — no snapshot engine."* Its full chain —

```
CMTATStandardStandalone
  → CMTATBaseERC7551Enforcement (7_) → CMTATBaseERC2771 (6_)
  → CMTATBaseERC20CrossChain (5_)    → CMTATBaseERC1404 (4_)
  → CMTATBaseRuleEngine (3_)         → CMTATBaseAccessControl (2_)
  → CMTATBaseCommon (0_) + CMTATBaseDocument (1_)
```

— never reaches `CMTATBaseSnapshot` or `SnapshotEngineModule`. Snapshot is the
separate `contracts/deployment/snapshot/` variant. The equivalency "CMTAT
Extended" table marks "On-chain snapshot: Standard ✔", but that classifies
feature *families*, not this contract.

Two consequences of that chain worth noting: **documents are already in the
Standard deployment** (via `1_CMTATBaseDocument`), and the ERC-1404
restriction-code surface is Standard-only (via `4_`), which is why
`TRANSFER_REJECTED_SPENDER_FROZEN` exists there and not in Light.

Our feature set is closest to **Standard**, plus `forced_burn` from Light (which
CMTA explicitly permits) and debt folded in; snapshot is an attached engine
rather than folded in, as it is in every CMTAT deployment variant. Our
guard *composition* matches neither — see D-1.

---

## D-0 — The variant composition has no reference counterpart

**Reference:** **no single CMTAT contract carries them all.** Each feature is a
separate deployment variant — `light/`, `snapshot/`, `debt/`, `allowlist/`,
`holderList/`, `permit/` — and `CMTA/SnapshotEngine`'s README says plainly why:
*"These local deployment variants intentionally do not include
`CMTATBaseSnapshot` / `setSnapshotEngine` support. That combination pushed the
deployment bytecode above the EVM smart contract size limit."* Their all-in-one
internal-snapshot variant sits at **23.963 KiB against EIP-170's 24.576**.

**Ours:** three deployment variants — Light, Standard, Standard+Debt — selected
by Cargo features over one core library. Documents
and snapshot live in contracts of their own; what
is a divergence is not the *count* but the *composition*, because no CMTAT
variant combines debt with the rest of the Standard chain: `4_CMTATBaseDebt`
sits on the `3_CMTATBaseRuleEngine` chain and never reaches
`7_CMTATBaseERC7551Enforcement`.

**Why:** Soroban's `contract_max_size_bytes` is **131,072** — 5.3× EVM's
ceiling. The constraint that forced CMTA to split is weaker, not absent, and it
is not what drives ours.

So CMTA's split answers a genuinely tighter budget — EIP-170 is real and 24,576
bytes is not negotiable — and ours does not answer a size limit at all. What
drives our split is CMTA's modularity condition.

**This is a genuine topology divergence and should be stated as one.** Each
*individual* feature does have an in-token variant somewhere in CMTA's repos —
`DocumentERC1643Module.sol` + `1_CMTATBaseDocument.sol` (already in the Standard
chain), `wrapper/options/DebtModule.sol` + `4_CMTATBaseDebt.sol`, and for
snapshot `CMTA/SnapshotEngine`'s `CMTATInternalSnapshotBase.sol` /
`CMTATStandaloneInternalSnapshot.sol`. But "each part exists in-token somewhere"
does not make the *combination* something the reference offers.

*(Note `0_CMTATBaseSnapshot.sol` and `SnapshotEngineModule.sol` are the
**external**-engine integration, not in-token variants — `SnapshotEngineModule`'s
header reads "through a SnapshotEngine (external contract)".)*

**Mitigation.** Compiled wasm size is tracked by `scripts/build-wasm.sh` with a
warning threshold (**125 KiB**). Crossing it is the trigger to revisit this topology with data.

The equivalency criteria (template v0.4.0) map against CMTAT **v3.3.0-rc3**,
the source this file compares with, and against RuleEngine v3.0.0-rc6 and Rules
v0.6.0, the pinned versions (`reference-checkouts.md`).

---

## D-1 — Guard composition: explicit validators, not inheritance

**Reference:** Standard layers guards by overriding `_checkTransferred` and
dispatching to the parent by explicit name; Light hardcodes four named guards.

**Ours:** named `validate_transfer` / `validate_mint` / `validate_burn` /
`validate_approve` functions, called explicitly.

**Why:** Rust has no implementation inheritance and no `super`, so Standard's
mechanism has no equivalent. The chosen shape follows OpenZeppelin's Soroban
idiom, which uses a named validator once an operation has several checks.

---

## D-2 — `forced_transfer` does not burn

**Reference:** `ERC20EnforcementModuleInternal._forcedTransfer` burns when the
destination is the zero address:

```solidity
if (to == address(0)) { ERC20Upgradeable._burn(from, value); }
else { /* spend allowance, then */ ERC20Upgradeable._transfer(from, to, value); }
```

**Ours:** `forced_transfer` never burns; `forced_burn` is the only forced
cancellation path. On Standard it is the burn branch above under its own name:
no freeze required, `_unfreezeTokens` first (D-68).

**Why:** partly forced — Soroban's `Address` has no zero value, so the sentinel
does not exist. Also aligns with CMTA's own preference where both functions are
present: *"only `forcedBurn` SHOULD burn tokens, and `forcedTransfer` SHOULD NOT
burn tokens."*

**Carried over deliberately:** `_forcedTransfer` calls `_unfreezeTokens(from,
value)` *before* moving anything, and rejects `from == to` ("A self forced
transfer moves no token, but `_unfreezeTokens` would still release the frozen
ones"). Both are retained.

⚠ **The invariant is saturation, not ordering.** Omitting the unfreeze does not
corrupt items 39/40 by leaving `frozen > balance`: the reference *tolerates*
that condition and defends against it:

```solidity
// Frozen amounts can be > balance through setFrozenTokens.
if (frozenTokens >= balance) { return 0; }
return balance - frozenTokens;
```

So `frozen > balance` is a reachable, legitimate state — `setFrozenTokens` can
produce it directly — and the requirement is that **active balance saturates at
0**, in both `_getActiveBalanceOf` and `_checkActiveBalance`. Getting this
backwards in Rust is worse than in Solidity: with `overflow-checks = true` (this
workspace's release profile) a naive `balance - frozen` **panics**.
Item 39 must saturate;
`item_39_active_balance_saturates_at_zero_when_frozen_exceeds_balance` sets
frozen above balance and asserts an active balance of zero rather than a trap.

---

## D-3 — `forced_transfer` spends the from→to allowance, but emits no event

**Reference:** reduces `allowance(from, to)` by `min(allowance, value)`, citing
an [ERC-3643 discussion][erc3643]. Two details that change the code:

- **Infinite approvals are left untouched.** The guard is
  `if (currentAllowance > 0 && currentAllowance < type(uint256).max)`, so a
  max-value allowance is skipped entirely rather than decremented.
- **`Approval` is suppressed, `Spend` is emitted instead.**
  `_approve(from, to, remaining, false)` — the `false` disables the `Approval`
  event — followed by `emit IERC20Allowance.Spend(from, to, spentAllowance)`,
  "consistent with `transferFrom` / `burnFrom`".

**Ours:** we **do** spend it, on the same terms — `min(allowance, value)`, with
an unlimited approval (`i128::MAX`) left untouched and `expires_at_ledger`
carried through unchanged. We emit **nothing**.

**So what remains divergent is the event, not the behaviour.** The reference's
reasoning for spending is sound and not EVM-specific: if `from` approved `to`
for X and an enforcer forcibly moves X to `to`, an intact allowance lets `to`
pull the same amount again — double-counting, and a windfall for the
beneficiary of an enforcement action.

The event has no SEP-41 counterpart and nothing was invented to replace it.
`transfer_from` on this contract **already** spends allowances silently, so
enforcement is consistent with the delegated path rather than special: allowance
consumption is observable as a decrement on `allowance()`, on every path, and
the ported suite asserts it that way. Emitting
SEP-41's `approve` would be worse than silence — it would report to every
indexer that the holder granted a fresh approval, which is exactly the reading
`_approve(..., false)` exists to suppress.

[erc3643]: https://ethereum-magicians.org/t/erc-3643-the-t-rex-token-standard/6844/11

**Status:** settled.

---

## D-4 — `burn_from` needs `burner_from` on the spender

**Reference / equivalency:** `burnFrom` (`ERC20CrossChainModule`) asks for
`BURNER_FROM_ROLE` on its caller, the spender, and is `whenNotPaused`; it then
spends the holder's allowance. Equivalency ID 12, "User-approved cancellation",
is that arrangement: the holder approves, an address the issuer authorised
cancels. ID 11 lists `burnFrom` under "Cancel tokens — role-restricted
(issuer/burner authorized)". Only the reference's Standard bases have it; its
Light and plain Debt have neither `burnFrom` nor self-burn.

**Ours:** the same rule. `burn_from(spender, from, amount)` needs the
`burner_from` role on `spender` (else `Unauthorised`), the holder's allowance,
and an unpaused token, whatever `allow_self_burn` says. It exists in all three
variants, because SEP-41 requires it.

**Why recorded:** it diverges from **SEP-41**, under which any spender with an
allowance may call `burn_from`. A spender the holder approved, but the issuer
did not authorise, is refused. CMTAT wins on the ground D-14 gives: cancelling
a security is the issuer's act or that of an address it authorised, and the
holder's approval alone does not make one. `allow_self_burn` lets a holder
cancel alone; it does not turn every spender into an issuer.

**One difference in order.** The reference spends the allowance before the
checks on the holder (active balance, deactivation, freeze, rule engine); ours
spends it after them, as `transfer_from` does here and in the reference. Both
refuse the same calls, but a call that fails twice reports the holder's state
here and `ERC20InsufficientAllowance` there. A refused call writes nothing in
either.

**And one in the error.** On a deactivated token, which is always paused,
`burn_from` and `burn` report `Deactivated`; the reference's
`whenNotPaused` reports `EnforcedPause` first
(`ERC20CrossChainModuleCommon.js`, `testCannotBeBurnFromIfContractIsDeactivated`
and `testCannotBeBurnIfContractIsDeactivated`). Both refuse the call. The
explicit deactivation check is kept on every path (D-6), and the ported tests
assert `Deactivated`.

---

## D-5 — Allowances carry an explicit expiry field

**Reference:** ERC-20 allowances never expire.

**Ours:** persistent storage with a mandatory `expires_at_ledger`, validity
enforced by a code check; an expired allowance reads as zero.

**Why, precisely.** Two things get conflated here, so separate them:

- **SEP-41 already forces an expiry parameter.** `approve` takes
  `live_until_ledger: u32` as a required argument, and "an expired entry …
  should be treated as a 0 amount allowance". With SEP-41's interface kept
  exactly, a never-expiring allowance cannot be *expressed* through it.
- **The storage tier is not forced.** An allowance can persist indefinitely in
  persistent storage — the 180-day cap governs the entry's TTL, and persistent
  entries are archived and restorable, not destroyed. Left untouched it
  becomes expensive to reach, not invalid.

**Settled: no maximum duration is enforced.** The caller chooses the duration
per approval, and `u32::MAX` means "does not expire".

The EVM drain vector is a *stranded* approval,
not a long one, and the answer to it here is unconditional revocability — a
zero-amount approve is exempt from every check, so it works while paused and
while the spender is frozen. Expiry is the wrong instrument for that job and
would break standing venue authority as a side effect.

This keeps us **close** to the reference, where ERC-20 allowances never expire
at all. What remains divergent is the presence of
the expiry *field* — which SEP-41 forces — not its duration.

Keeping the expiry in a **field** rather than relying on storage expiry is what
makes an archived-then-restored allowance come back correctly *invalid* — the
two axes (storage tier vs. validity semantics) must not be re-fused.

---

## D-6 — Deactivation blocks upgrades

**Reference:** `PauseModule.deactivateContract` natspec: *"With a proxy
architecture, it is still possible to rollback by deploying a new implementation
which sets the variable to false."* The equivalency criteria carve this out
explicitly — ID 17: *"Must permanently disable the token (except in
upgradeability patterns where deactivation behavior is explicitly defined)."*

**Ours:** deactivation blocks upgrades, making it genuinely irreversible.

**Why:** spec item 9 says "permanently and irreversibly". We take the stricter
reading, which the criteria permit rather than require.

**The reference is stronger on-chain than the natspec suggests.** `unpause()`
itself reverts once deactivated —
`require(!$._isDeactivated, CMTAT_PauseModule_ContractIsDeactivated())` — so a
deployed reference contract is permanently frozen and the proxy redeployment the
natspec mentions is the *only* escape. Consequence:
`item_09_deactivate_cannot_be_undone` must assert that **unpause reverts**, not
merely that the flag persists.

**The paused-before-deactivation precondition is adopted**, and the
explicit checks stay. `deactivateContract()` calls `_requirePaused()` first, and
the transfer path then relies on it —
`_canTransferStandardByModuleAndRevert`: *"We don't check the deactivate status
because the contract will be in the pause state if deactivated. This removes a
supplementary check and reduces runtime gas cost."*

**But that shortcut is narrower than it looks, and that is what decides the
question.** It covers **standard transfer and approve only**. Mint and burn check deactivation *explicitly and
unconditionally* in the reference, and do not check pause at all:

```solidity
function _canMintByModuleAndRevert(address to) internal view virtual {
    _requireNotDeactivated();
    if (EnforcementModule.isFrozen(to)) revert ERC7943CannotReceive(to);
}
```

(`ValidationModule.sol`; `_canBurnByModuleAndRevert` mirrors it.) So
paused-first does not remove the need for a deactivation check across the whole
contract.

**We keep the explicit checks everywhere, deliberately.** On mint and burn there
is no alternative: our pause-on-mint and pause-on-burn are configurable, and
*permitted* in the reference setting, so "deactivated ⟹ paused ⟹ blocked" does not hold
there — a token built with `pause_affects_mint = false` would still mint after
deactivation if it relied on the pause. On transfer and approve the checks
genuinely are redundant under the precondition, and stay anyway as defence in
depth: one storage read, in exchange for every validator stating its own
preconditions rather than depending on an invariant set in another function.
**This redundancy is intentional — do not remove it.**

Two consequences worth stating: the error surfaced on the transfer path is
`Deactivated` rather than `Paused`, which a ported reference test asserting
error identity would notice; and `deactivate_contract` rejects with
`Error::NotPaused` when the contract is unpaused, which is what makes
`PauseModuleCommon.js`'s `testCannotDeactivatedIfNotInPause` portable rather
than a skip.

A revocation is exempt from the approve-path check, as it is from every other.

---

## D-7 — `forced_burn` after deactivation

**Reference:** **both** forced operations survive deactivation, per ERC-8343.
`_forcedTransfer`'s docstring is explicit that it covers the pair: *"forced
transfer/burn is the enforcer's regulatory tool and, per ERC-8343, a named
privileged operation that remains available after deactivation."* `forcedBurn`
additionally requires the target to be **frozen**, and both are authorised by
`DEFAULT_ADMIN_ROLE`.

`forced_transfer` sits in exactly the same position as `forcedBurn`, and the
question to CMTA must cover both — a court order can require a *transfer* as
readily as a cancellation.

**Ours: both forced paths survive deactivation**, following the reference.

`validate_transfer` skips *every* token-side check for `TransferKind::Forced`,
deactivation included, so `forced_transfer` takes the reference's position
through that skip. `forced_burn` does not route through a validator at all, so
its deactivation behaviour is written explicitly, matching `forced_transfer`
deliberately rather than letting the two forced paths disagree with each
other. Two forced operations differing on whether a terminated
contract still permits them would be worse than either answer.

**The question is still open and still CMTA's**, and the position here is
**provisional**. The argument for it: item 9 constrains *the issuer* — "the
issuer can no longer create or cancel tokens" — and says nothing about an
enforcer acting under a legal instruction, which is the reconciling reading the
reference relies on. The argument against: read as a whole, "permanently and
irreversibly deactivate the smart contract" sits awkwardly with any operation
still moving tokens afterwards.

**If CMTA answers the other way, both paths change together** — a deactivation
check in `forced_burn`, and removing `Forced` from `validate_transfer`'s skip
for that one check only. `forced.rs` carries a unit test asserting the current
behaviour precisely so that change is deliberate rather than silent.

**Status:** open — the *question*. The *behaviour* is defined.

---

## D-8 — Forced operations use a `TransferKind` discriminant

**Reference:** forced paths are separate functions that skip the guards.

**Ours:** forced operations pass `TransferKind::Forced` through the same
machinery; checks that should not apply are skipped by kind.

**Why:** a true bypass silently desynchronises stateful rules — a counting rule
must still learn the transfer happened. Follows OpenZeppelin's RWA compliance
hook, which takes a `TransferKind`.

**Cost:** the rule engine is called during a seizure, so a rule or engine whose
notification exhausts the transaction's resource limits can stop one until it is
removed, which no `try_` call prevents (`security-notes.md` SN-24). The
reference's forced transfer calls no rule, so nothing in its rule engine can
stop it.

---

## D-16 — Forced operations emit SEP-41 events and a CMTAT one

**Reference:** there are **two distinct `ForcedTransfer` events**, not one
reused:

| Declared in | Signature | Emitted by |
| --- | --- | --- |
| `draft-IERC7943.sol:84` | `ForcedTransfer(from, to, amount)` | `ERC20EnforcementModuleInternal._forcedTransfer` — the non-7551 enforcement path |
| `draft-IERC7551.sol:67` | `ForcedTransfer(operator, from, to, value, data)` | `ERC20EnforcementERC7551Module.forcedTransfer`, and Light's `forcedBurn` with `to = address(0)` |

`CMTATStandardStandalone` reaches `ERC20EnforcementERC7551Module` via `7_`, so
the variant we are closest to emits the **5-argument ERC-7551 form**.

**Ours:** SEP-41's events. `forced_burn` emits **`clawback`**, `forced_transfer`
emits **`transfer`** (supply unchanged).

**Why:** SEP-41 event shapes are a hard constraint and Stellar indexers
classify by them, so a CMTAT-only event would leave a regulatory seizure
invisible to every wallet and explorer on the network.

SEP-41 is unusually accommodating here, which helps: *"This SEP has purposely
not added `mint()`, `init_asset()`, nor `clawback()` functions to give contracts
more flexibility to implement and name these functions as they see fit… The only
requirement is for `mint` and `clawback` events to be emitted during minting and
clawback actions."* So `forced_burn` may be named and shaped as CMTA requires,
provided the event is emitted and supply actually falls.

**Settled: we emit an additional CMTAT event on both paths.**

```rust
ForcedTransfer { enforcer, from, to, amount }   // alongside `transfer`
ForcedBurn     { enforcer, from, amount }       // alongside `clawback`
```

The decisive argument is not that a seizure should carry a label. It is that
**the SEP-41 `transfer` event names `from` and `to` and does not name the
enforcer.** Who ordered the seizure is information the SEP-41 stream cannot
express at all, and it is the first thing a regulator or an issuer's auditor
asks for. A forced transfer would otherwise be indistinguishable from a
voluntary one, with the authorising party unrecoverable.

The additional event is permitted alongside `clawback` as well as `transfer`.
SEP-41's Clawback Event section is specific: *"A clawback is a type of burn: it
reduces both the holder's balance and the total supply by the amount clawed
back. The `clawback` event itself indicates the burn. No separate **burn** or
**transfer** event is emitted alongside the `clawback` event."* Two named
events, not exclusivity. Only `burn` and `transfer` are excluded; a CMTAT
enforcement event is not.

**Two scope calls inside this one.** No `data` parameter — the reference's
free-form compliance-reason blob comes from an ERC-7551 overload, and burn
declines the equivalent too rather than putting an argument on every call for a
field nothing reads. But **do** mirror `TokensUnfrozen`:
`ERC20EnforcementERC7551Module.forcedTransfer` compares the frozen amount before
and after and emits it when the amount fell, which is a real change to what item
40 reports and would otherwise be invisible.

---

## D-9 — Snapshot storage model

**Reference:** per-account arrays of `(ids, values)` resolved by
`findUpperBound`. The authority
is **`CMTA/SnapshotEngine`**, which spec §4.1 names and the equivalency criteria
map IDs 32–37 to. The data model lives in `contracts/library/SnapshotBase.sol`
and the resolution in its private `_valueAt`; `CMTATInternalSnapshotBase` is a
deployment base over it, not the model. Same resolution semantics; read
`SnapshotBase.sol` when implementing.

**Ours:** per-move entries keyed `(account, k)` holding
`(covers_up_to_time, balance)`, with a cursor, resolved by binary search.

**Why:** Soroban has no iterable collections and no key range queries, so an
array with binary search has no direct equivalent. Contiguous integer keys plus
a monotonic `covers_up_to_time` reproduce `findUpperBound` semantics.

**Additions beyond the reference:** the requirement that zero balances be
recorded.

⚠ **There is no hint read path.** Every read is the binary search, so there is
no caller-supplied hint to check.

**A second divergence: when a snapshot *exists*.**
Both sides materialise **lazily**, on ordinary token activity rather than at the
scheduled instant — the reference's `operateOnTransfer` -> `_snapshotUpdate` ->
`_setCurrentSnapshot` advances its current-snapshot pointer only when someone
transacts, and `poke()` exists precisely because nothing runs on its own there
either.

What differs is that the reference *keeps* that pointer as state, while we hold
none: the eligible snapshot is recomputed from the registry on each write. So
existence for us is a pure time comparison with no materialisation state
anywhere, `poke()` has no counterpart,
and `SnapshotMaterialized` has no moment at which to fire.
`ERC20SnapshotModuleCommonMaterialized.js` is skipped for this reason
(`reference-tests.md` §A2).

The platform constraint behind it: Soroban has no scheduler, so
nothing can run at the scheduled instant and creation cannot be an event.

**Third: historical reads may require a restore.** Because snapshot entries can
archive, a third party reading the ledger directly sees an archived entry rather
than a balance. Spec item 20's "anyone may know" therefore means "anyone with
the tooling, or willing to pay the restore" — where the reference's `view` is
always readable. Documented for CMTA; the mitigation is the holder client
(`tools/cli/src/holder.ts`).

**The placement is the external engine.** Items 15–20 live in `snapshot-engine`
— the shape spec §4.1 names, the only one CMTAT's own
production deployment variants use, and the one `CMTA/SnapshotEngine` exists to
be. The two files in CMTAT that expose snapshot scheduling on a token are both
under `contracts/mocks/`.

CMTA also publishes an in-token placement: `SnapshotEngine` ships
`contracts/base/CMTATInternalSnapshotBase.sol`, which mixes the scheduler into
CMTAT and declares `SNAPSHOOTER_ROLE` on the token, and
`test/CMTATStandaloneSnapshot.test.js` runs the common suite against it with
`this.transferEngineMock = this.cmtat`. Both placements are CMTA's; we build the
external one, so for items 15–20 there is no placement divergence to defend.

---

## D-10 — `decimals` mutability

**Reference:** the constructor field is named `decimalsIrrevocable` — set once,
never changeable.

**Ours:** a required constructor argument, with no default, and **irrevocable
thereafter** — matching the reference. An admin-settable form is rejected,
since changing decimals on a live security token reinterprets every balance
already recorded.

---

## D-14 — SEP-41 semantics: `burn` reverts for holders in the reference setting

**This is a divergence from SEP-41, not from CMTAT** — recorded here because it
is one of the two places, with D-4, where the project's two external authorities
give opposite instructions, and because every token deployed in the reference setting, the
one that matches CMTAT Solidity, has it.

**SEP-41** declares as a required trait member:

```rust
fn burn(env: Env, from: Address, amount: i128);   // "Burn amount from from"
```

authorised by `from` — the holder. A wallet exposing a burn button expects it to
work.

**CMTA** marks it absent from CMTAT Solidity: *"Token holders cannot burn their
own tokens; only authorized addresses can burn"*, and *"Only the issuer and
authorized addresses (not the token holder) can burn a token in CMTAT Solidity,
which reflects legal requirements in several jurisdictions."* The same criteria
permit it where the legal or business context allows.

**Ours:** the function exists with SEP-41's exact signature, so signature
compatibility holds; but with `allow_self_burn` off — **the reference setting** — it
reverts with `SelfBurnNotPermitted`, carrying CMTA's reasoning, for a holder
without the `burner_self` role. `burn_from` needs a spender the issuer
authorised (D-4).

**Why CMTA wins:** this is a CMTAT token before it is a SEP-41 token. An issuer
whose legal context permits holder cancellation sets `allow_self_burn` and gets
SEP-41's `burn` semantics; `burn_from` still needs the issuer's role (D-4).

**Consequence to communicate:** integrators must not assume `burn` succeeds.
The error is a named variant with an explanation, and the holder client must
render it.

**The flag diverges in both directions.** With `allow_self_burn = false` (the
reference setting) we diverge from **SEP-41**, as above. With it `true` we diverge from
**CMTAT Solidity** — the criteria's Implementation Details table says
"Self-Burn for everyone — ✘ Not permitted", and no reference variant allows it;
the criteria permit it all the same where the legal context allows, and ask the
implementation to state the legal basis (`runbook.md` §4). `false` matches
CMTAT Solidity, so on `burn` a deployment with it diverges only from SEP-41.
Structurally identical to D-12.

**Settled:** the issuer passes the flag at deployment,
with no default; **off** is the reference setting, and the repository's test
deployments use it. The interface stays complete, the failure is explicit, and
anyone requiring all SEP-41 functions to be present finds them — and finds out
why this one refuses. Recommending **on** was considered and rejected: holder
self-cancellation is not an appropriate behaviour for a
security token unless the issuer's legal context permits it.

---

## D-11 — Roles live in the token; an attached provider replaces them

**Reference:** OpenZeppelin `AccessControl` inside the token, in every variant
(`AccessControlModule` wrapping `AccessControlUpgradeable`, inherited by
`CMTATBaseCore` and so by Light). `DEFAULT_ADMIN_ROLE` is granted once at
initialisation and holds every role; every other role is granted explicitly.

**Ours:** the same model, adapted from OpenZeppelin's Stellar access control
rather than the Solidity one, in all three variants: the constructor's `owner`
is the admin and holds every role, and every other role is granted on the token.
The model is the reference's. What differs:

- **One admin.** The reference's `DEFAULT_ADMIN_ROLE` is a role several
  accounts can hold. Ours is one address, as in OpenZeppelin's Stellar module,
  handed over with `transfer_admin_role` and never granted
  (`AdminNotGrantable`). With no provider the admin-gated functions —
  deactivation, `set_name`, `set_symbol`, the document and terms calls — cannot
  be delegated; with a provider, every holder of its `ADMIN` passes them.

- **An optional role provider replaces the token's roles.** Attached,
  `permission55` behind `p55-adapter` answers every role check; the token's
  grant, revoke, role-admin and enumeration functions refuse with
  `RolesManagedByProvider`, and a provider cannot be attached while any built-in
  grant exists. The reference has no such configuration. It is an opt-in for
  issuers administering several contracts from one permission system, and never
  a second authority beside the token's. CMTA removed CMTAT's external
  `AuthorizationEngine` in v3.0.0, judging it "better to manage access control
  directly in CMTAT". The default here does; the opt-in provider manages roles
  outside the token, which is that judgement's exception, and is raised with
  CMTA (`open-questions.md`).
- **Roles are named by `Symbol`**, with the OZ Stellar signatures
  (`has_role(account, role) -> Option<u32>`), where the reference uses
  `bytes32` hashes and a `bool`. Platform and T-REX shape.
- **An unknown role name is refused** (`UnknownRole`). The reference accepts a
  grant under any `bytes32`, which confers nothing if no function checks it.
- **The admin handover is two-step with an expiry** (`transfer_admin_role`,
  `accept_admin_transfer`), where the reference's `DEFAULT_ADMIN_ROLE` is granted
  and revoked like any role.

Item 26 is satisfied in **both** configurations; items 24 and 25 by the token's
own interface with no provider, and by the deployment with one.

---

## D-12 — Pause does not necessarily permit mint and burn

**Reference:** the role-restricted mint and burn are permitted while paused,
with no setting. The equivalency Implementation Details table: "Mint while
pause ✔ / Burn while pause ✔", and in code `_canMintByModuleAndRevert` /
`_canBurnByModuleAndRevert` check deactivation and frozen status but never
`paused()`. Its `burnFrom` and self-`burn` carry `whenNotPaused` and stop.

**Ours:** the issuer's mint and burn configurable, with no default; `false`
for both is the reference setting. SEP-41's `burn` and `burn_from` stop whenever the token
is paused, as the reference's `burn(uint256)` and `burnFrom` do.

**Why:** spec item 6 delegates it explicitly — "It is up to the issuer to decide
whether token creation and deletion operations are also affected by the pause" —
and a choice the spec delegates to the issuer is exposed rather than hardcoded.

**Consequence:** a deployment configured the other way behaves differently from
every CMTAT Solidity variant. A deployment with both settings `false` does not
diverge.

---

## D-15 — No holder registry

**Reference:** CMTAT **has one**, as an optional module.
`IHolderListModule`: *"Maintain on-chain the list of the addresses holding a
non-zero balance … The holder set is a view over `balanceOf`: an address belongs
to it if and only if its balance is non-zero."* It ships as
`8_CMTATBaseHolderList.sol` + `wrapper/options/HolderListModule.sol`, with its
own `deployment/holderList/` variants, exposing `holderCount`, `holderByIndex`,
`isHolder`, `holders`, `holdersInRange` and emitting `HolderAdded` /
`HolderRemoved`.

**Ours:** omitted. Every design that would need one was instead built to avoid
needing one.

**Why:** it is an optional module with **no spec item** — nothing in the 42
requires holder enumeration — and maintaining it costs a write on every
balance-change that crosses zero, on the hot path, forever. Snapshot
copy-on-write and the vault's per-address eligibility flag both deliver their
results without it.

**This is a decision, not an assumption.** Snapshot storage is not chunked,
partly because chunking needs a holder registry to populate, and the vault flags
the excluded accounts rather than marking the eligible ones, because holders
cannot be enumerated. Those arguments are sound for *our* design, but
enumeration is not impossible in CMTAT. Recorded here so the choice is visible
as a choice.

**Revisit if** a requirement appears that genuinely needs enumeration — a
push-based distribution, or CMTA expecting the module for equivalency. Adding it
later is additive; the cost is the hot-path write, not the data model.

---

## D-17 — the role-gated cancellation is named `issuer_burn`

**Reference:** `ERC20BurnModule.burn(address account, uint256 value)`,
`onlyBurner` — a burner cancelling another address's tokens without that
holder's consent — plus `batchBurn`. Equivalency ID 11 lists `burn` /
`batchBurn` / `burnFrom`.

**Ours:** `issuer_burn(caller, account, amount)` and
`batch_burn(user_addresses, amounts, operator)`. `burn(from, amount)` and
`burn_from(spender, from, amount)` keep SEP-41's exact signatures (their
semantics are D-14 and D-4);
`forced_burn` and `burn_and_mint` keep the reference's names.

**Why — the platform, not a preference.** EVM has `msg.sender`; Soroban has no
equivalent. Authorisation is per-address and explicit, so **every** role-gated
function here takes the authorising address as an argument —
`pause(caller)`, `mint(to, amount, operator)`,
`set_address_frozen(user_address, freeze, operator)`. That shape difference is
systematic and appears in every module; where the function is also
OpenZeppelin's RWA token's, the argument comes last, as there.

`burn` is the single place where it collides with a name SEP-41 has reserved for
different semantics. CMTAT's `burn(account, value)` is the burner cancelling
*someone else's* tokens; SEP-41's `burn(from, amount)` is the holder cancelling
their *own*. Same name, same two arguments, opposite authoriser — and with the
mandatory `caller` the CMTAT one becomes three arguments, so it could not occupy
that name even in principle. Soroban has no overloading. The alternative is to
drop SEP-41's `burn`, which would break SEP-41 compatibility and leave a
wallet's burn button silently meaning "the issuer cancels this holder's securities".

**The name is CMTA's own.** Equivalency ID 11's note calls for "a dedicated
**issuer**/authorized **burn** path for forced cancellation scenarios". "Issuer"
is precise rather than loose: spec §3 defines issuer functionalities as those
"activated (or 'called') by the issuer **or another person designated by the
issuer**", so a delegate holding `BURNER` acts as the issuer in the spec's terms.

**The batch keeps the reference's name**, `batchBurn`, because no name collides
there: SEP-41 has no batch form. It is also OpenZeppelin's RWA token's name for
the same operation. It batches `issuer_burn`, not SEP-41's `burn`, and
its trailing `operator` is what tells it apart from a holder burn, which takes
none.

**No specification divergence.** The spec names no functions — item 5 is prose,
"Cancel a given number of tokens from a given ledger address" — and §3
anticipates this case: "Additional platform-specific functionalities may be
required for compliance with certain platform-specific application programming
interfaces (APIs)."

---

## D-18 — forced operations have a dedicated role

**Reference:** both forced operations are gated on `DEFAULT_ADMIN_ROLE`, through
two distinct hooks that resolve to the same role —
`_authorizeForcedBurn` (`0_CMTATBaseCore.sol:280`) and
`_authorizeForcedTransfer` (`2_CMTATBaseAccessControl.sol:106`, which every
overriding variant forwards to). Seizing a holder's tokens therefore requires
full admin. Note this is distinct from `ERC20ENFORCER_ROLE`, which gates the
partial-freeze operations (`2_CMTATBaseAccessControl.sol:100`).

**Ours:** a dedicated `FORCED_TRANSFER` role covering `forced_transfer` and
`forced_burn`, in `permission55`'s consumer band, grantable to any number of
addresses and revocable like any other.

**Why:** least privilege. An issuer can delegate court-ordered enforcement to a
compliance officer or transfer agent without also handing them the power to
change the token's configuration, its attributes, or its rule engine.

**The cost, stated plainly:** it *widens* who may hold seizure power, because
that power does not travel with admin and must be granted deliberately. An
issuer who wants the reference's behaviour grants `FORCED_TRANSFER` to exactly
the addresses that hold `ADMIN`. Both arrangements are defensible; the
equivalency assessment names the role at criterion 22.

**No specification divergence.** Item 37 names no role, and the spec's base
model distinguishes only issuer from user — role granularity arrives with the
optional Authorization module (§3.2.3).

---

## D-19 — Batch operations emit one SEP-41 event per item

**Reference:** a single batch-level event. `ERC20BurnModule.batchBurn` emits one
`BatchBurn(sender, accounts, values, data)`; batch mint likewise.

**Ours:** `batch_mint` and `batch_burn` emit one SEP-41 `mint` / `burn`
event **per item**, and no batch-level event at all. `batch_set_address_frozen`,
`batch_forced_transfer` and the two batch partial freezes follow the same rule
with their single-item events.

**Why:** SEP-41 requires a `mint` event "during minting actions" and a `burn`
event during burns. A batch to N recipients is N minting actions. One
batch-level event would leave every Stellar wallet and indexer blind to N
issuances, which breaks the hard constraint that event shapes match SEP-41 —
and unlike a naming difference this one is invisible to the holder rather than
merely unfamiliar.

**The cost, stated plainly:** `tx_max_contract_events_size_bytes` is 16,384, so
per-item events bound how large a batch an issuer may submit. That is the right
place for the limit to bite — it constrains batch *size* rather than event
*correctness*, and the issuer sees a failed transaction rather than silently
unindexed issuance.

---

## D-20 — Attribute-change events carry their payload once

**Reference:** `ICMTAT` declares `TokenId`, `Terms` and `Information`;
`TokenAttributeModule` declares `Name` and `Symbol`. **Three of the five**
duplicate their payload — once hashed into an indexed topic, once again as
plain data — which is the EVM idiom for making a dynamic-length type
filterable:

```solidity
event TokenId(string indexed newTokenIdIndexed, string newTokenId);   // ICMTAT.sol:41
event Name  (string indexed newNameIndexed,    string newName);       // TokenAttributeModule.sol:24
event Symbol(string indexed newSymbolIndexed,  string newSymbol);     // TokenAttributeModule.sol:25
```

and `ExtraInformationModule.sol:149` emits one literally as
`emit TokenId(tokenId_, tokenId_)`.

⚠ The other two do **not**: `event Information(string newInformation)` and
`event Terms(CMTATTerms newTerm)` each take a single argument. For those two
there is no duplication to diverge from — our single-payload shape
matches the reference rather than departing from it, and only the topic
differs.

**Ours:** each event carries its value once, as data, with the event's own name
as the topic — consistent with the lifecycle events already in `events.rs`.

**Why:** Soroban topics are typed and need no hash-for-filtering workaround.
Carrying a second copy of every string would imitate a workaround this platform
does not have.

**At construction.** The reference's Standard initializer emits `TokenId`,
through the same `_setTokenId` (`ExtraInformationModule.sol:47`), but writes
`_name` and `_symbol` without emitting `Name` or `Symbol`
(`TokenAttributeModule.sol:52-53`). Its Light initializer emits none of the
three: `CMTATBaseCore` has no `ExtraInformationModule` (D-57). Ours publishes
all three from the constructor in every variant, after `Constructed`, so an
attribute's history starts at deployment with the event a consumer already
follows. `Name` and `Symbol` at construction are therefore an addition in
every variant, and `TokenId` one in Light. The reference's Standard initializer
also emits `Terms` and `Information`; neither is a constructor argument here
(D-70).

**No specification divergence.** None of these five events has a spec item.

**The same reasoning covers the enforcement events.** The reference emits
*three* overlapping freeze events per action across ERC-7943
(`Frozen(account, newTotal)`), ERC-3643 (`TokensFrozen(account, delta)`) and
ERC-7551 (the same plus `data`) — the residue of three interfaces layered on one
another, not three pieces of information. Ours carries the delta and the new
total once, in a single event.

---

## D-21 — `AddressFrozen` drops the reference's `data` field

**Reference:** `EnforcementModule._addAddressToTheList` emits
`AddressFrozen(account, freeze, _msgSender(), data)` — four arguments, where
`data` is a free-form compliance-reason blob supplied through an ERC-7551-style
`setAddressFrozen(account, freeze, data)` overload.

**Ours:** `["address_frozen", account, frozen]`, data `{ enforcer }` — the
layout of OpenZeppelin's RWA `AddressFrozen` with the enforcer as an extra data
key. The enforcer is kept; `data` is not, and the overload that carries it is not implemented.

**Why:** the same call made for burn's reason parameter — an optional
free-form blob that no on-chain logic reads, in exchange for an extra argument
on every enforcement call. Declined for now rather than permanently; if CMTA
asks for it, adding an overload is cheap and breaks nothing.

**What is *not* dropped is the enforcer's identity.** A frozen address whose
freezer is unknown is not auditable, and that half of the reference's event is
the half that carries information. Same reasoning as D-16.

---

## D-22 — an empty batch is a no-op; only a length mismatch is rejected

**Reference:** two distinct custom errors, raised by two separate `require`s in
`EnforcementModuleLibrary._checkInput`:

```solidity
error CMTAT_Enforcement_EmptyAccounts();
error CMTAT_Enforcement_AccountsValueslengthMismatch();

require(accounts.length > 0,                  CMTAT_Enforcement_EmptyAccounts());
require(accounts.length == status.length,     CMTAT_Enforcement_AccountsValueslengthMismatch());
```

`ERC20MintModule` and `ERC20BurnModule` reject an empty list the same way
(`CMTAT_MintModule_EmptyTos`, `CMTAT_BurnModule_EmptyAccounts`).

**Ours:** an empty batch succeeds and does nothing, and a length mismatch is
`Error::InvalidBatch` (314) — in `freeze.rs`, in `issuance.rs` for `batch_mint`,
`batch_burn` and `batch_transfer`, in `partial_freeze.rs` for its two batches,
and in `forced.rs` across `batch_forced_transfer`'s three lists.

**Why:** OpenZeppelin's RWA token does exactly this — its batches check only
`require_equal_lengths` — and the token takes that token's behaviour where
the two share a function, so that T-REX tooling meets what it expects. An empty
batch harms nothing: it writes nothing and emits nothing. One difference remains:
OpenZeppelin's `batch_transfer` checks pause before its loop, so on a paused
token an empty `batch_transfer` reverts there and succeeds here. Every
non-empty batch is rejected on a paused token in both.

**The cost.** Three ported tests that assert the reference's empty-batch
rejection are skipped with this as their recorded reason:
`test_cannot_batch_mint_if_tos_is_empty`,
`test_cannot_batch_transfer_if_tos_is_empty` and
`test_cannot_batch_burn_if_accounts_is_empty`.
`test_cannot_batch_frozen_if_accounts_is_empty` still passes: it pairs an empty
account list with a two-item flag list, which is a length mismatch.

---

## D-23 — `mint` and `burn` events carry no operator identity

**Reference:** the operator is in the event. `ERC20BurnModule` emits
`Burn(_msgSender(), account, value, data)` and the mint side likewise, so an
observer can see *who* performed a role-gated issuance or cancellation, not only
whose balance changed. The reference's own tests assert it —
`.withArgs(sender, this.address1, VALUE1, REASON_EVENT)`.

**Ours:** SEP-41's shapes, which have no operator field. `Mint { to, amount }`
and `Burn { from, amount }`. `issuer_burn` is third-party-authorised — a burner
cancelling *someone else's* tokens — so the party who acted is not recoverable
from the event stream at all. The ported tests consequently cannot assert it.

**Why:** SEP-41 event shapes are a hard constraint, and every Stellar
wallet and indexer classifies by them. Adding a field to `mint` or `burn` would
break that; emitting an *additional* CMTAT event is permitted but not done.

**⚠ Note the inconsistency with D-16, which is deliberate but worth stating.**
Forced operations *do* carry the actor: `ForcedTransfer { enforcer, .. }` and
`ForcedBurn { enforcer, .. }` exist precisely because "who ordered the
seizure" is the first thing a regulator asks. The same argument applies with
less force to `issuer_burn` — a cancellation the holder did not consent to — and
is not applied there. The distinction drawn is that seizure is an *enforcement*
action against a holder's will, while issuance and cancellation are ordinary
issuer operations whose authority is already established by the role. That is a
judgement, not a derivation, and CMTA may disagree.

**Also merged here:** the reference emits `Transfer(from, 0x0, value)` alongside
`Burn`, and `Transfer(0x0, to, value)` alongside `Mint`, using the zero address
as the discriminant. Soroban has no zero address and SEP-41 defines `mint` and
`burn` as complete events in their own right, so we emit one event, not two.

---

## D-24 — the rule engine's enforcement point moves from notify to gate

**Reference.** CMTAT's write path calls **only** `transferred` on the engine,
never `canTransfer`. The chain is `_checkTransferred` ->
`ValidationModuleRuleEngine._transferred` -> `_callRuleEngineTransferred` ->
`ruleEngine_.transferred(...)`, and `IRuleEngine.transferred`'s natspec is
*"Must revert if the transfer is invalid"*. `canTransfer` / `canTransferFrom` on
the token are `public view` and are reached only by an off-chain caller
simulating a transfer.

**Ours.** Enforcement lives in the gate (`can_transfer` / `can_create` /
`can_destroy`), which returns `false`; the notify hooks (`transferred` /
`created` / `destroyed`) record state and may not reject. Both run on the write
path, gate first.

**Why.** It is the only way to make the forced-operation guarantee structural.
Item 37's seizure must not be blockable by a compliance rule, and with a single
hook that both enforces and records, "notify but do not gate" can only be a
convention rules are asked to honour. Splitting the families means a rule author
cannot block a seizure by rejecting it, and the forced path's `try_` calls mean
not by trapping either; a notification that exhausts the transaction's resource
limits still can, until the rule is removed (`security-notes.md` SN-24).

**Two consequences, both real.**

1. **A rule ported from `CMTA/Rules` must be rewritten, not translated.** It
   rejects by returning `false` from `can_*` and must never reject in `*ed`.
   This lands on every rule this project ships.
2. **Cross-contract calls per ordinary operation go from `N + 1` to `2N + 2`** —
   22 rather than 11 at `max_rules = 10`. Sequential, so call depth is
   unaffected.

---

## D-25 — a rule rejection is a `bool`, not an ERC-1404 restriction code

**Reference.** A rule's gate returns a `uint8` ERC-1404 restriction code
(`detectTransferRestriction`, 0 = `TRANSFER_OK`), and `RuleEngineBase`
aggregates them: the first non-zero code wins, and
`messageForTransferRestriction` renders it. So a rejected transfer carries a
machine-readable reason chosen by the rule that rejected it.

**Ours.** `can_*` returns `bool`. The token raises a single
`Error::TransferRejectedByRuleEngine`. The reason is lost.

**Why.** The detect surface is on the **token**, which aggregates its
own guard chain (paused, deactivated, frozen — conditions the engine cannot
see) with the engine's verdict. Reproducing a per-rule code space underneath
that would give two overlapping diagnostic channels. The `bool` matches the
reference's own `canTransfer`, which also returns `bool`; what is dropped is the
richer optional `IRuleEngineERC1404` extension.

**Not a divergence from OpenZeppelin's panic-to-reject idiom** — this register
compares against CMTAT Solidity, not OpenZeppelin. Rejecting by value rather than by panic is deliberate:
a panic crossing two contract boundaries inside a view leaves the token unable
to distinguish "rejected" from "engine broken", and those need different
operator responses.

**Open:** if CMTA asks for the restriction-code surface, it is additive — the
codes would hang off the token's detect function, not off `can_*`.

---

## D-26 — `currency_contract` is an explicit enum, not an `address(0)` sentinel

**Reference.** `ICMTATDebt.DebtInstrument.currencyContract` is an `address`,
with `address(0)` as the implicit "not set" reading. The suite's fixture
populates it with a placeholder (`0x000...dEaD`).

**Ours.** `config::DebtInstrument::currency_contract` is
`CurrencyContract::{Unset, Contract(Address)}`.

**Why.** Soroban's `Address` has no zero value, so the sentinel has no
equivalent — the same platform fact D-2 rests on — and "unset" needs a value of
its own. It is an enum rather than `Option<Address>` because `DebtInstrument` is
a contract argument, and from soroban-sdk 28 a struct argument decodes
tolerantly (CAP-86): a client that misspelt an `Option` field's key would
get `None` with no error. A misspelt key for an enum field fails the call
instead. Behaviourally the
same as the reference; only the encoding differs.

**`Option` stays the encoding of absence everywhere else.** A positional
argument or a return value is not decoded field by field, so CAP-86 does not
reach it, and `Option<Address>` over a sentinel is the idiom the other
citations of D-26 follow (`snapshot_engine`, `rule_engine`, `get_document`).
Only a field of a struct argument needs the enum.

---

## D-27 — debt events carry the acting caller

**Reference.** `IDebtModule`'s `DebtLogEvent`, `CreditEventsLogEvent` and
`DebtInstrumentLogEvent` take **no parameters at all**, and the interface says
why: *"This interface emits lightweight log events to minimize contract size."*

**Ours.** All three carry `actor` as a topic. `DebtSet` and `DebtInstrumentSet`
carry nothing else, following the reference's size reasoning — which applies
here, where every byte of the token counts against one 131,072-byte limit
(`scripts/build-wasm.sh` prints each variant's share). `CreditEventsSet`
additionally carries `flag_default`, `flag_redeemed` and `rating`.

**Why the asymmetry is deliberate.** `CreditEvents` is two booleans and a short
string, and those flags are exactly what an indexer following items 33-35 needs
to observe; `DebtInformation` is sixteen fields, mostly free text, of no
interest to an event consumer who can read `debt()`. Paying for one and not the
other is the point.

**Why `actor` at all.** Same rule as `AddressFrozen { enforcer }` and
`ForcedTransfer { enforcer }` (D-16, D-21): an actor whose identity is not
recoverable from the event stream is not auditable. It matters more here than
elsewhere — each of items 33-36 is annotated "(bond agent function)" in the
spec, so the actor is expected to be a delegated third party rather than the
issuer.

---

## D-28 — the rule engine may be attached by a non-admin role

**Reference.** `CMTAT/contracts/modules/3_CMTATBaseRuleEngine.sol:179` —
`_authorizeRuleEngineManagement()` is `onlyRole(DEFAULT_ADMIN_ROLE)`.

**Ours.** `set_rule_engine` gates on `roles::RULE_ENGINE_MANAGER` (id 19),
separately grantable.

**Why.** Attaching or replacing the engine swaps the *entire* compliance policy
in one call, which is a distinct, delegable job — the same reasoning as D-18's
dedicated seizure role. An issuer wanting the reference's behaviour grants
`RULE_ENGINE_MANAGER` to nobody and uses `ADMIN`, which satisfies every role
check.

---

## D-29 — rules bind exactly one executor; the reference binds a set

**Reference.** Rule contracts gate their state-changing hooks on the caller:
`RuleConditionalTransferLightMultiTokenBase.transferred` is
`onlyTransferExecutor`, `created`/`destroyed` are `onlyBoundToken`, and the
bound callers are an `EnumerableSet`. `RuleMintAllowanceBase.bindToken` is the
exception and enforces **single-target** binding —
`require(getTokenBound() == address(0), RuleMintAllowance_TokenAlreadyBound())`
— because "one allowance state" must not be "shared across several
RuleEngines/tokens".

**Ours.** Every rule binds exactly one executor, following that stateful-rule
precedent rather than the general one, and authenticates it with
`executor.require_auth()`.

**Why one, not a set.** Soroban has no `_msgSender()`, so a rule cannot inspect
its caller and test it against a set. It can only name the executor in advance
and require that address to have authorised the call — which invoker auth
satisfies when, and only when, the engine really is the caller. Supporting a set
would mean every hook taking the engine's address as a parameter and
authenticating it, adding ABI surface to permit a configuration whose own
reference implementation warns against it.

⚠ **The guard is what stops a direct call.** Without it, any address could call
a rule's `transferred` directly, bypassing the engine, and consume an issuer's
conditional-transfer approval — anonymously, repeatably, defeating items 21-22.
The rules implement the same six functions as the engine, and carry the same
`require_auth` + bound check the engine does.

---

## D-30 — the whitelist does not screen the delegated spender

**Reference.** `RuleWhitelistBase` takes a `checkSpender_` constructor flag;
when set, a delegated transfer also requires the *spender* to be whitelisted,
not only sender and recipient. The default is `false`.

**Ours.** Not implemented in either setting.

**Why.** A default-configuration reference deployment behaves identically, so
nothing is lost in the common case. What we lack is the ability to turn it on —
a capability gap rather than a behavioural difference.

**Reversible cheaply:** one storage flag and one check in `can_transfer`. Add it
if an issuer asks, or if CMTA's assessment treats the flag as required rather
than optional.

---

## D-31 — batch whitelist events report the input, not the effect

**Reference.** `RuleAddressSet` emits `AddAddresses(targets, added, skipped)`
and `RemoveAddresses(targets, removed, skipped)` — counts of what actually
changed.

**Ours.** `AddressesWhitelisted { caller, accounts }` carries the raw input
list, so an indexer cannot distinguish ten new additions from ten addresses that
were already listed.

**Why.** Low value against the cost of computing and carrying the counts on
every batch. Recorded rather than fixed; if an indexer needs the distinction it
can diff against `is_whitelisted`.

---

## D-32 — mint and burn carry the operator, not a spender sentinel

**Reference.** There is no separate mint/burn hook. `_mintOverride` and
`_burnOverride` both route through
`_checkTransferred(spender, from, to, value)` using the zero address as the
other party, so a mint arrives as `transferred(minter, address(0), to, value)`.
The `spender` slot carries the operator, and that is load-bearing rather than
incidental: `RuleMintAllowanceBase` debits `mintAllowance[spender]` from it, and
its three-argument overload is a deliberate no-op because without a minter
identity the rule cannot function.

**Ours.** `ComplianceHook::Created` / `Destroyed` name the operation, and
`TransferKind::Operator(Address)` carries the minter or burner. Same
information, named rather than inferred.

**Why.** Soroban's `Address` has no zero value, so the sentinel that marks a
mint in the reference does not exist — the operation has to be named.
Once it is named, the operator has nowhere to ride along and needs its own
variant.

**What it would cost not to do this.** With `TransferKind::Standard` on all five
issuance paths, every `created` call looks alike, so a per-minter quota rule
could only permit everything or refuse everything — `RuleMintAllowance` would be
unportable, and eight ported reference tests depend on it. They run and pass.

**Related:** D-8 (forced operations use a `TransferKind` discriminant).

---

## D-33 — `set_max_rules` rejects a cap below the current rule count

**Reference.** `RulesManagementModule._setMaxRules` checks only
`maxRules_ == 0`. Lowering the cap below the number of rules already registered
succeeds, leaving the engine transiently over its own limit until rules are
removed.

**Ours.** Rejected with `Error::MaxRulesBelowCurrentCount`. Same call — five
rules registered, cap lowered to two — succeeds there and reverts here.

**Why.** The cap exists to bound the per-transfer cost of iterating the rule
set, and a state where `rules_count() > max_rules()` makes that bound
advisory. Refusing is the smaller surprise: an operator who wants a lower cap
removes rules first, in an order they choose, rather than discovering the
engine is over its limit and having the removal order decided for them.

**Direction matters.** This is *stricter* than the reference, not looser — it
refuses a state the reference tolerates. Nothing an issuer can do here is
something they could not do there.

---

## D-34 — registering a rule checks the address, not the interface

**Reference.** `RuleEngineBase._checkRule` overrides
`RulesManagementModule._checkRule` (zero address, then duplicate) and adds
`ERC165Checker.supportsInterface(rule_, IRULE_INTERFACE_ID)`, reverting with
`RuleEngine_RuleInvalidInterface`. That check is *safe* rather than merely
strict: `ERC165Checker` staticcalls with a gas cap and answers `false` for an
EOA and for a contract that does not advertise `IRule`, so both operator
errors are rejected at registration without ever reverting inside the
candidate.

**Ours.** `add_rule` and `set_rules` require the candidate to be a **deployed
Wasm contract** — `Address::executable()` must be `Some(Executable::Wasm(_))`,
otherwise [`Error::RuleNotAContract`] (11406). That rejects an account
(`G...`), a Stellar Asset Contract, and an address with nothing deployed at
it. It does **not** establish that the contract answers `Rule`.

**Why the check stops there.** Soroban has no interface introspection: a
contract's ABI is not queryable on-chain, so half of `ERC165Checker`'s job —
"does this advertise `IRule`" — has no expression here at all. The half that
does is a single host call against the address's ledger entry, with no
invocation, no arguments and no side effects.

⚠ **What the address check prevents**, reproduced by execution: without it, an
address with nothing deployed at it registers cleanly, and the next gated
operation on *every* bound token then fails with
`Error(Context, InvalidAction)` — a bare host abort carrying no contract error
code, naming neither the engine nor the rule, and **identical** to the abort a
deployed contract without a `can_transfer` produces. Recoverable in one
`remove_rule` and `RULES_MANAGER`-gated, but neither loud nor diagnosable at
the point of the mistake.

**A behavioural probe was considered and rejected**, and the reasoning is the
reason this row stays a divergence rather than closing. Calling `can_transfer`
once at registration with fabricated arguments would also catch a contract
with no such function — but ERC-165 asks a static, argument-free question that
cannot fail for policy reasons, whereas a probe necessarily runs the
candidate's real logic on inputs we made up, and so conflates *"not a rule"*
with *"a rule that dislikes these arguments"*. Measured in the SDK's test
host, a missing contract, a contract without the function, and a rule that
merely panicked all return the same `Error(Context, InvalidAction)`; only a
`panic_with_error!` is distinguishable. Rejecting on any failure would make a
rule whose gate traps unregisterable — contradicting the deliberate position
in `hooks.rs` that a trapping rule propagates and `remove_rule` is the escape
hatch — and could permanently block a legitimate rule that validates its
`token` argument, with no override. It would not close the hole either: a rule
that answers a probe and traps on real input still bricks the engine.

**What remains, stated plainly.** A deployed contract that is not a rule still
registers, and is still discovered at the first gated operation as a total
outage across every bound token. That limit is pinned deliberately, by
`a_deployed_contract_that_is_not_a_rule_is_still_accepted`, so
`RuleNotAContract` is never read as "the engine validates rules".

**Mitigation available to an issuer:** register a rule against a
test deployment, or call `can_transfer` once after registering, before relying
on the engine.

**The list polarity is not carried either.** Rules v0.6.0 gives its list
rules `isAllowList()` (`IAddressListPolarity`: `true` for the whitelist and the
receiver whitelist, `false` for the blacklist). Its only caller is
`RuleWhitelistWrapperBase._checkRule`, which refuses a deny-list child, because
the wrapper admits an address listed in *any* child and a blacklist child would
admit the addresses it was meant to block. `rule-whitelist` does not export it.
Nothing here aggregates lists: the engine requires every rule to pass, so a
rule's polarity never changes the engine's verdict.

---

## D-35 — `MAX_DECIMALS = 18` bounds an irrevocable value

**Reference.** `decimals` is a `uint8` with no explicit ceiling beyond the
type's own 255.

**Ours.** Construction rejects `decimals > 18` with `Error::InvalidDecimals`.

**Why.** `decimals` is irrevocable after construction (D-10), so a typo is
permanent and re-deployment is the only remedy. 10^18 already consumes a fifth
of `i128`'s range before a single whole token is issued, so values above it are
not a configuration anyone reaches deliberately. The spec requires zero, no
fractional parts, unless the governing law permits them, so
the bound cannot exclude a compliant configuration.

---

## D-36 — approval entry points reject a negative amount

**Reference.** `approveTransfer` and `resetApproval` take `uint256`. A negative
amount is unrepresentable, so no check is needed or possible.

**Ours.** `i128`, chosen for consistency with SEP-41's amount type across the
whole suite, *can* represent a negative — so `approve_transfer` and
`reset_approval` reject one with `Error::InvalidAmount`.

**Why this is parity, not divergence.** An approval keyed at a negative amount
could never be consumed: the token rejects a negative transfer long before the
rule is reached, so the entry would be permanent, unreachable state. Rejecting
it reproduces the reference's *behaviour*; matching its signature literally
would not.

**Zero is deliberately still permitted**, exactly as in the reference — and
`reset_approval` is how such an entry is cleared, which is the reference's own
second stated use for that function.

---

## D-37 — the conditional-transfer request layer has no reference counterpart

**Reference.** `CMTA/Rules`' `RuleConditionalTransferLight` — including the
`…MultiToken` variants — has **no holder-initiated request step at all**. Its
surface is operator-only: `approveTransfer` increments a per-tuple approval
count, `cancelTransferApproval` decrements it, `resetApproval` clears it. A grep
of that repository's `src/` and `test/` finds no `createTransferRequest`,
`requestTransfer` or equivalent. The older non-Light variant had one; the
variant that survives dropped it.

**Ours.** Four entry points with no counterpart there: `request_transfer`,
`approve_request`, `reject_request` and `request`, backed by a `TransferRequest`
record with `Pending` / `Approved` / `Rejected` status.

**Why.** The specification requires it, and the specification outranks the
reference. Item 21 is *"Send a request for validation of a particular transfer
to the issuer"* — and it carries the **User** icon, not the Issuer one, so the
holder asks and the issuer decides. Item 22 is *"Approve / reject **a request**"*,
which reads as requests being first-class objects rather than bare approvals.
An operator-only counter cannot express either.

**The two layers are deliberately separate**, and the split is what keeps both
authorities honest:

- **Approvals** — keyed by `(token, from, to, amount)` (`ApprovalCount`),
  fungible, counted.
  `can_transfer` reads only this; `transferred` consumes one. Straight parity
  with the reference.
- **Requests** — keyed with a nonce so a holder may have two identical requests
  outstanding, each with its own status. Approving one feeds a unit into the
  approval count for its tuple.

`reject_request` therefore touches **no** approval count: a rejected request
never contributed one, so rejecting it must not revoke an approval granted by a
separate route for the same tuple. Two tests pin that
(`reject_request_does_not_touch_an_approval_from_a_different_route` and its
per-request sibling).

**Category.** Same as `information` and `DebtIdentifier`'s `issuer_name` /
`issuer_description`: implemented surface with no reference equivalent, recorded
here so it is visibly a decision rather than an accident.

⚠ **Open question for CMTA**, in `open-questions.md`: does CMTA consider
item 21 satisfied by issuer-initiated approval alone? If so this layer is
functionality nobody asked for; if not, their shipped rule does not meet item
21.

---

## D-38 — one exported name loses a word to a platform limit

**Reference.** `scheduleSnapshotNotOptimized(uint256)` and
`unscheduleSnapshotNotOptimized(uint256)`, both external entry points declared
on `ISnapshotScheduler` and implemented in `SnapshotSchedulerModule.sol`. They
insert into, and remove from, the middle of the pending queue rather than only
its end.

**Ours.** `schedule_snapshot_not_optimized` — the reference's name
transliterated **exactly** — and `unschedule_snapshot_unoptimized`. Behaviour is
identical on both, and both are covered by the ported suite. The divergence is
one word on one function.

**Why, and it is not a preference.** `unschedule_snapshot_not_optimized` is
**33 bytes** against Soroban's 32-byte ceiling on an exported contract function
name. Verified against the compiler rather than inferred from the count:

```text
error: contract function name is too long: 33, max is 32
```

and the crate does not build. No configuration permits that name.

`unoptimized` is the shortest contraction that keeps the reference's own word
rather than substituting a different one, at 31 bytes. Its counterpart fits at
31 and is therefore **unchanged** — "unschedule" is two letters longer than
"schedule", and that is the entire difference between the two halves.

**Rejected.** `_generic` for both: it invents a name where only one was needed
and gives back a name we could have kept. `generic` appears nowhere in the
specification and nowhere in `SnapshotEngine` — only once in equivalency
criteria ID 34, as prose describing what the function supports. Also `not_opt`,
which fits at 27, but whose `opt` reads as `optional`; that is loaded vocabulary
here, since Snapshot **is** an optional module (spec §3.2), so the abbreviation
states something plausible and false to anyone reading the ABI without
documentation.

---

## D-39 — a cap on pending snapshots, which the reference does not have

**Reference.** `_scheduledSnapshots` (`SnapshotBase.sol:50`) is an unbounded
dynamic array. No limit exists in `SnapshotBase.sol`; the only ceiling is block
gas.

**Ours.** `max_pending_snapshots`, defaulting to **100**, enforced by
`check_pending_cap` on both schedule paths. Exceeding it returns
`Error::TooManyPendingSnapshots`. It is the engine's own instance value with its
own getter and setter, not a `TokenConfig` field — it bounds the
engine's queue, so an issuer setting it on the token would be configuring
nothing.

**Why.** Two costs the reference does not carry are unbounded without it. The
write path walks one registry slot per *pending* snapshot on every balance
change; and both insert-anywhere mutators shift the pending suffix, one storage
write per slot, against `tx_max_write_ledger_entries` = 200. On the EVM both are
memory operations inside a single call frame. Here each slot is its own ledger
entry.

**Direction: stricter than the reference.** An issuer can schedule 101 pending
snapshots on CMTAT and cannot here. **Adjustable at any time** by
`set_max_pending_snapshots`, `ADMIN`-gated, so an issuer approaching the ceiling
raises it without redeploying — but never to zero, and never above
`MAX_PENDING_SNAPSHOTS_CEILING = 190`. It mirrors `rule-engine`'s
`set_max_rules` (D-33) guard for guard, including the refusal to set a cap below
the collection's current size.

**The ceiling is the platform speaking, not policy.**
`tx_max_write_ledger_entries` is 200, and a worst-case generic insert rewrites
one ledger entry per pending slot plus the new slot and the count. Above ~198
the very operations this cap bounds stop being executable, so the cap has a cap.
The reference needs neither: on the EVM both mutators are memory operations
inside a single call frame.

The default of 100 is ours; there is no CMTA figure to adopt, unlike
`max_rules`, whose default is CMTA's own.

`TokenConfig` has three fields and none of them is the cap. The token's three
settings are policy an issuer commits to for the life of the token, while this
is a platform bound with no policy content — which is exactly why it can live in
another contract without an issuer noticing.

---

## D-40 — snapshot events carry the caller, and an `Option` rather than a `0` sentinel

**Reference.** `SnapshotSchedule(uint256 oldTime, uint256 newTime)`, where
`oldTime = 0` means "newly scheduled", and `SnapshotUnschedule(uint256 time)`
(`ISnapshotBase.sol:14,20`). Neither names the caller.

**Ours.** `SnapshotScheduled { caller, old_time: Option<u64>, new_time }` and
`SnapshotUnscheduled { caller, time }`, `caller` as a topic.

**Two changes, and they are not equally substantive.**

**`caller` is the substantive one.** Items 15-17 are all `SNAPSHOOTER_ROLE`-gated
and move a record date, which decides who is paid. Which snapshooter did it is
the fact an auditor wants, and the reference's event cannot express it. Same
reasoning already recorded for `AddressFrozen` and `ForcedTransfer` in D-16.

**`Option<u64>` is idiom, not necessity.** Timestamp `0` is genesis, so the
reference's sentinel is not ambiguous in practice and nothing forced this. It is
the idiomatic Rust encoding, self-documenting at the ABI, and it does not
reserve a value that is in principle a legitimate timestamp. Stated plainly
because the stronger claim — that `0` would collide — would not survive an
assessor checking it.

**Revisit if it proves awkward for consumers.** The choice is deliberate but not
load-bearing: if `Option<u64>` turns out to be difficult to work with from the
ABI — for indexers, wallets or the holder client — a plain
`u64` with a documented sentinel is an acceptable fallback, and only this row
changes.

**Additive either way.** No information the reference's events carry is lost. An
indexer written against the reference's two-field shape sees an extra topic and
a differently-encoded first field. Not SEP-41 events, so its event-shape
constraint does not reach them.

Consistent with D-16.

---

## D-41 — the two `snapshotInfoBatch` overloads are not carried

**Reference.** `snapshotInfoBatch(uint256, address[])` and
`snapshotInfoBatch(uint256[], address[])`, both declared on `ISnapshotState` and
implemented in `SnapshotStateInternal.sol:11-24`.

**Ours.** Neither. `snapshot_info` carries the single-holder, single-time case;
callers wanting many loop over it.

**Why.** Soroban has no function overloading, so the two would need invented
names — and both are convenience wrappers over reads we already expose, adding
no capability. In the reference's own suite the only caller is the
`checkSnapshot` test helper.

**Nothing is lost to a *user*, because these are reads.** The batched
convenience belongs in the open-source holder client: a client-side wrapper can offer "balances for these addresses at
this snapshot" over the single reads, and the caller never sees the difference.
What differs is the number of on-chain calls, not what can be known — and for a
view answered by simulation, that cost falls on the reader rather than the
ledger.

**Revisit for the distribution vault.** `distribute` reads its holders'
balances one cross-contract call at a time; the event limit binds it
at 38 holders with no snapshot history, and the footprint below that against long histories (SN-22); below either, those calls are its cost. A batched engine read would save real calls
there rather than a client-side loop — the one place the client-side answer
above does not reach.

**One consequence for the ported suite, and it is this row's doing rather than
the port's.** The reference's `checkSnapshot` helper asserts `snapshotInfo`
**and** both batch forms at every check. Ours asserts `snapshot_total_supply`,
`snapshot_balance_of` and `snapshot_info` — the batch assertions have no
counterpart to make. That is the single place in the whole snapshot port where
our tests assert less than CMTA's; everywhere else the port is complete or the
skip is platform-forced.

---

## Assessed, with no entry of their own

- **Rule engine interface shape against `IRuleEngine`** (`canTransfer` /
  `canTransferFrom` mandatory, ERC-1404 detect optional): the shape is the
  gate/notify split, recorded as **D-24**, and the dropped ERC-1404 code
  surface as **D-25**. Note `created` / `destroyed` are **not** called by CMTAT
  — mint and burn reach the engine through `transferred` with a zero-address
  sentinel, which Soroban cannot express, hence `ComplianceHook` and
  `TransferKind`.
- **One engine instance serving several tokens:** yes, and it **matches**
  the reference — `onlyBoundToken` checks membership of an
  `EnumerableSet.AddressSet`, not equality with one address, so the reference
  engine is already multi-token.
- **Reentrancy protection** — the reference guards the rule-engine callback with
  `ReentrancyGuardTransient`: Soroban forbids reentrancy outright, so a
  registry of N rules does not multiply a reentrancy surface; the hazard
  `ReentrancyGuardTransient` guards against does not exist here. What replaces
  it is a hard interface constraint, not a guard: a rule cannot read the token
  during validation, so everything it needs is passed in as an
  `AccountSnapshot`. `RuleEngineReentrancyCommon.js` is a skipped,
  platform-meaningless port with this as its recorded reason.
- **Zero-value rule calls** — the reference requires stateful rules to be a
  no-op for zero value, because `transferFrom(victim, anyone, 0)` is
  permissionless: the engine skips zero-value notifications (**D-61**).
- **Approve's zero-value revocation carve-out**, which both the reference and
  SEP-41 exempt from restriction: kept. A revocation always succeeds
  (`validate_approve`).
---

## D-42 — `set_document_registry` requires `ADMIN`, not the document role

**Reference:** `DocumentEngineModule.sol` gates `setDocumentEngine`,
`setDocument` and `removeDocument` on the same `onlyDocumentManager` modifier.

**Ours:** writing a document is `DOCUMENT`; changing *where documents live* is
`ADMIN`.

**Why:** this workspace separates the authority to change machinery from the
authority to use it. `set_rule_engine` is `RULE_ENGINE_MANAGER` "because
swapping the engine swaps the whole compliance policy, not just one privileged
operation"; `set_max_pending_snapshots` is `ADMIN` rather than `SNAPSHOOTER` "so
a snapshooter cannot raise their own ceiling". On `DOCUMENT`, this entry point
would break that rule: a compliance officer granted `DOCUMENT` to file annual reports
could deploy their own registry, point the token at it, and have `get_document`
serve their documents as the issuer's — detaching the real record and its
contract-stamped `last_modified` evidence with one call.

It reaches further here than in the reference because of our topology: there the
engine trusts its token, so "document manager" is a single authority. The
registry has an independent owner precisely so it is not, and a
`DOCUMENT`-gated swap would discard that.

**The scope of the split, stated exactly.** `ADMIN` subsumes every role,
so this separates authority against a `DOCUMENT`-only holder and **not** against
an admin: a token `ADMIN` with no standing in the registry can swap in one they
own and write to it.

That is the intended model — an admin changes where documents live, a document
filer files documents — and an admin can already `upgrade` the token's wasm, so
they are not a party this separates against. A dedicated
`DOCUMENT_REGISTRY_MANAGER` would make the split general and match the
`set_rule_engine` precedent exactly; **considered and declined** in favour of the
simpler two-role model.

Note also that reference fidelity points at neither: CMTA's two document roles
(`DOCUMENT_ROLE`, `DOCUMENT_ENGINE_ROLE`) are **per-variant, not per-operation**
— within the engine variant all three writes share `onlyDocumentManager`. The
argument for splitting is auditability, not CMTA's shape.

Pinned in both directions by `the_document_role_cannot_swap_the_registry` and
`admin_reaches_the_write_gate_by_the_admin_fallback`.

---

## D-43 — the document role is checked on both contracts

**Reference:** the token checks `DOCUMENT_ENGINE_ROLE` and forwards; the engine
applies its own access control, which in the only implementation CMTA ships
(`DocumentEngineMock`) is a deliberate no-op — *"in the engine-delegation flow
the CMTAT token already enforces `DOCUMENT_ENGINE_ROLE` before forwarding"*.

**Ours:** the token checks `DOCUMENT` in its own authority structure and the
registry checks `DOCUMENT` in its own, which may be a different owner and a
different provider. A caller writing through the token needs the role on both.

**Why:** the registry is independently owned, so it cannot delegate its
access control to a token it has no binding to. **CMTA ships no production
document engine**, so there is no reference behaviour to match here and ours is
the stricter of the two.

**Consequences worth knowing.** A caller signs a two-node auth tree rather than
one — proven on real testnet, not only under `mock_all_auths`. And the registry
has no token binding, so a registry `DOCUMENT` holder can write directly, with
no token-side event: the re-emission guarantee is operational, not enforced.
`document-registry/src/lib.rs` states that in full.

---

## D-44 — the registry caps document count and URI length

**Reference:** no cap of any kind. `_documentNames` is an unbounded `bytes32[]`
and `setDocument` validates only the name.

**Ours:** `max_documents` (100, ceiling 190, `ADMIN`-settable) and
`MAX_URI_LEN` (300).

**Why:** `all_documents` returns every name in one call and is reachable inside
a transaction because the token forwards to it, so it has to fit a real
footprint — 2N+2 entries against `tx_max_footprint_entries` = 400. The EVM
charges memory where Soroban charges a ledger entry per key, so the reference
needs no bound and we do. Third instance of the pattern, after `max_rules`
and `max_pending_snapshots` (D-39).

**The URI cap binds first.** OpenZeppelin's `doc_manager` — the adapted
source — carries both caps, and of the two the URI one binds first:
`tx_max_disk_read_bytes` = 200,000 governs once entries average over ~1 KB. 300 rather than their 200,
because an IPFS CID with a gateway prefix and a path runs past 200 comfortably.

---

## D-45 — `get_document` returns `Option`, not flat empty values

**Reference:** `getDocument` returns `(uri, documentHash, lastModified)` flat,
and `draft-IERC1643.sol` is explicit that "a missing document yields empty
values and does not revert".

**Ours:** `Option<RegistryDocument>`, `None` when unregistered.

**Why:** the same behaviour — absent, not a revert — in this workspace's
encoding for absence, following D-26: `Option` over an `address(0)`
sentinel. A flat sentinel additionally cannot distinguish a missing document
from one registered with an empty URI, which the reference's ABI forces and ours
need not inherit. Note this is the opposite of OpenZeppelin's `doc_manager`,
which panics `DocumentNotFound`; CMTA governs behaviour, OpenZeppelin the
Soroban idiom.

---

## D-46 — the token raises `DocumentNotFound` before forwarding a removal

**Reference:** `DocumentEngineModule.removeDocument` reads the document, then
forwards, and the *engine's* `require(key != 0, ERC1643MissingDocument())`
produces the revert.

**Ours:** the token checks the read it has already performed and raises its own
`DocumentNotFound`, without forwarding.

**Why:** the read happens either way — `DocumentRemoved` carries the removed
values — so catching it costs nothing and surfaces a token error code rather
than a trap from another contract. Same outcome, better diagnostics.

**Consequence:** the same condition reports under two codes depending on entry
point — the token's `DocumentNotFound` = 380 through the forwarding surface, the
registry's = 15200 when called directly.

---

## D-47 — the ERC-7551 `setTerms` overload is named `set_terms_document`

**Reference:** two functions named `setTerms` — a three-argument one on
`ExtraInformationModule` and a two-argument ERC-7551 overload.

**Ours:** `set_terms` and `set_terms_document`. Soroban has no overloading.

**Why:** the name is the reference's own internal name for the operation —
`ERC7551Module.setTerms` calls `_setTermsDocument(hash_, uri_)` — so the mapping
is legible to an assessor without a gloss. Behaviour is the reference's,
including that it preserves the existing document name (NM-22, a Nethermind
AuditAgent finding; CMTAT's
`doc/security/tools/nethermind-audit-agent/v3.3.0-rc2/audit_agent_report_v3.3.0-rc2-feedback.md`).

---

## D-48 — `set_terms_document` rejects when no terms exist

**Reference:** cannot reject. Its `terms()` is a struct that always exists, so
the ERC-7551 overload writes uri and hash over a zero-valued document and
produces a nameless one.

**Ours:** `Error::TermsNotSet`. Ours is an `Option`, which creates a state the
reference does not have, and the only alternative is writing an empty name —
which is what NM-22 exists to prevent.

**Consequence, stated because it is the part worth challenging:** an ERC-7551
client whose only document write is `setTerms(hash, uri)` works against the
reference and fails here until `set_terms` has been called once. The interface
defines no other setter, so that is a real integration difference, not a corner
case.

---

## D-49 — document writes emit an actor alongside the ERC-1643 events

**Reference:** `DocumentUpdated(bytes32 indexed name, string uri, bytes32
documentHash)` and `DocumentRemoved` likewise. No actor.

**Ours:** both events field for field as above, **plus** a `DocumentFiled`
event carrying `caller`, `name` and whether the write was a removal.

**Why:** as stated three times in `events.rs`, "an actor whose identity is not recoverable from the event stream is not auditable" — and
applied to `AddressFrozen`, `ForcedTransfer`, the debt events and the snapshot
events. Documents are legal evidence carrying a contract-stamped
`last_modified`; who filed one is the part the standard events lack.

**A companion rather than a wider event**, which is D-16's answer to the
identical conflict for forced operations: the standard event keeps its exact
shape so an assessor can check conformance by it, and the actor rides alongside.
Emitted on both addresses.

---

## D-50 — error codes are banded per contract; the token's carry OpenZeppelin's numbers

**Reference:** Solidity custom errors are selectors derived from name and
signature, so a forwarded revert is unambiguous about which contract raised it.

**Ours:** a Soroban contract error crosses a boundary as a bare number carrying
no contract identity, so a caller's client decodes it against the *caller's*
enum. Each contract therefore owns a band: `cmtat-token` everything below
10,000, `rule-engine` the 11000s, `rule-whitelist` 12000s,
`rule-conditional-transfer` 13000s, `distribution-vault` 14000s,
`document-registry` 15000s, `snapshot-engine` 16000s.

**Why, and it is not a precaution.** Without bands, a forwarded error decodes
as a different one. With every contract numbering from 100, `rule-engine`'s
`TokenNotBound` (300) reaches a caller through the token as the token's
`InsufficientBalance` (300), on a path every transfer takes.

**Why the token's band is the low one.** T-REX tooling decodes against
OpenZeppelin's RWA token, so the token's codes are OpenZeppelin's wherever the
meaning is the same, pausable (1000-1001) and access control (2000s) included.
The satellites sit above them.

Codes are permanent.

---

## D-51 — `document_count` and `document_name_at` have no reference counterpart

**Reference:** `getAllDocuments()` alone.

**Ours:** both, plus the per-index pair, on the registry and forwarded by the
token.

**Why:** Soroban archives persistent entries and the EVM does not.
`all_documents` reads one entry per document, so a single archived entry makes
it unexecutable — and without the per-index pair it is the only route from the
count to a name, leaving an operator no on-chain way to build a restore
footprint. The registry has no `upgrade` entry point, so there is no second
chance either. The per-index accessors read one entry each, so a recovery walk
can restore them individually.

---

## D-52 — `can_transfer` weighs the amount; the reference's `canTransfer` does not

**Reference.** `ValidationModuleCore.canTransfer(from, to, value)` answers from
the freeze flags of the spender, sender and recipient, the pause flag and the
rule engine. The active balance is checked on the transfer itself
(`CMTATBaseCommon._checkTransferred`). Deactivation needs no check of its own,
because a deactivated contract is always paused.

**Ours.** `can_transfer` routes through `validate::check_transfer`, the guard
chain the real transfer runs, minus the rule-engine notify:

| Guard | Reference's view | Ours |
| --- | --- | --- |
| `isFrozen` on spender / from / to | yes | yes |
| paused | yes | yes |
| deactivated | through pause | yes |
| rule engine | yes | yes |
| non-negative amount | not needed (`uint256`) | yes |
| sufficient active balance | on the transfer | yes (applies only when `frozen != 0`) |

**Why.** The view runs the guards the real entry point runs, so a `false` from
it is always a transfer that would be rejected.

**One-directional, which is what makes it safe.** We can answer `false` where
the reference answers `true`, never the reverse. There is no input on which we
permit something the reference forbids.

**Not a divergence despite appearances:** the active-balance check is
*conditional* in both codebases. `require_sufficient_active_balance` is a port
of `_checkActiveBalance` and both short-circuit when `frozen == 0`, so with
nothing partially frozen ours does not weigh the amount either and the views agree. The gap
opens only once item 38's partial freeze is in play.

**Consequence for the ported suite:** none observable.
`validation_module_common.rs` and `validation_module_common_core.rs` pass
unmodified, and `erc20_enforcement_module_common.rs`'s two
`testCanTransferTokenIfActiveBalanceIsEnough` tests depend on this surface and
pass.

**Related.** D-25 records what the pre-flight surface *drops* (the ERC-1404 code
space). This records what it *adds*. Together they are the full account of how
ours differs from `ValidationModuleCore`'s.

---

## D-53 — a snapshot engine can be attached and replaced, never detached

**Reference.** `setSnapshotEngine(ISnapshotEngine)` accepts any address
including the zero one, gated by `onlySnapshooter` and rejecting only a
same-value set (`CMTAT_SnapshotModule_SameValue`). There is no check on what the
outgoing engine holds. `_update` then simply stops calling it.

**Ours.** `set_snapshot_engine(caller, None)` always fails with
`Error::SnapshotEngineCannotBeDetached` once an engine is attached. Attachment
is **one-way**: attach and replace, never remove. Attaching additionally
verifies the incoming engine's `bound_token()` is this token, rejecting
otherwise with `Error::SnapshotEngineBoundElsewhere`.

**Why.** A detached engine fails *open*. The token keeps transferring, every
balance moves normally, and nothing is recorded — so the entitlement evidence
for that window is not archived-and-restorable, it was never written. Every
other failure of this kind in this system is loud: forget `bind_executor` on a
rule and every transfer aborts with `ExecutorNotSet` (D-29, runbook §3). An
external snapshot engine has no such property of its own, and this gives it one.

⚠ **Detachment is refused unconditionally, not on a condition.** A conditional
rule — refuse only while the attached engine's `snapshot_count()` is non-zero,
with replacement unguarded — is defeated in two calls by the same `SNAPSHOOTER`
role: replace the engine holding history with a fresh one whose count is `0`,
then detach. A rule with a same-role bypass is not an invariant.

**Why replacement is unguarded**, which is the part worth challenging: the
situation an operator needs replacement for is an engine that has become
*unreachable*, and a replacement path that first has to call the outgoing engine
would not work in precisely that case. So the check that exists runs against the
**incoming** engine, never the outgoing one. The cost is that a replaced
engine's history stays where it is; the `SnapshotEngineSet` event carries the
previous address so it can be found.

**The second cost, stated because it is the one an issuer meets:** a token that
has attached an engine can never return to recording nothing. That is
deliberate. An issuer who attached one by mistake replaces it; an issuer who
never wants snapshots never attaches one. What it buys is that "this token has
been recording since T" cannot be quietly falsified by anyone holding the role
that manages snapshots.

Pinned by `detaching_an_engine_with_no_snapshots_is_also_refused`,
`replace_then_detach_cannot_strand_history`, `an_engine_holding_snapshots_may_still_be_replaced`
and `an_engine_bound_to_another_token_cannot_be_attached`.

---

## D-54 — the engine is called before the balance update, the reference calls after

**Reference.** `0_CMTATBaseSnapshot.sol` reads the pre-values into locals,
performs `ERC20Upgradeable._update`, and *then* calls the engine:

```solidity
uint256 fromBalanceBefore = balanceOf(from);
uint256 toBalanceBefore   = balanceOf(to);
uint256 totalSupplyBefore = totalSupply();
ERC20Upgradeable._update(from, to, amount);
snapshotEngineLocal.operateOnTransfer(from, to, fromBalanceBefore, toBalanceBefore, totalSupplyBefore);
```

`ISnapshotEngine.sol` states the reason in its own docstring: *"To avoid
re-entrancy risk, you can store the different values (balance, totalSupply) in a
local variable and perform the call to the snapshotEngine **after** the
{_update} hook."*

**Ours.** `balance::update` validates, calls `snapshot_engine::record`, then
mutates. Same values reported either way — the engine receives pre-values as
arguments in both designs — but the call sits on the other side of the write.

**Why.** Honestly: nothing requires it. The ordering is a precondition only for
a recording step that reads balances itself, and the engine does not — it
receives pre-values as arguments.

**Is it wrong?** Not on Soroban, and this is the part that needs stating rather
than assuming. The reference's reason is re-entrancy: on the EVM the engine
could call back into a token whose balances had not yet moved. Soroban forbids
re-entrancy outright — `token → engine → token` is refused by the host
(`Error(Context, InvalidAction)`, pinned by
`token_to_engine_to_token_is_refused_as_re_entrancy`) — so the hazard the
reference's ordering avoids cannot occur here at all.

**What it costs anyway**, and why this is recorded as ⚠ open rather than
settled: the reference's shape is structurally incapable of a self-transfer
double-credit, because it reports from locals *after* the write rather than
reasoning about pre-values around it. Ours is not, and only a test stands
between that class of bug and the supply invariant. Matching the reference here
would cost one reordering and would remove the whole class. The order is kept,
because reordering changes the token's balance-write path.

---

## D-55 — no batch entry point caps its length; the network bounds it

Not a divergence in behaviour: the reference and OpenZeppelin's RWA token cap
no batch either. The entry records what bounds a batch on Soroban instead, and
how far each one reaches. The distribution vault's transient batches —
`distribute`, `distribute_best_effort`, `schedule_distributions` — follow the
same rule, with their fits in `security-notes.md` SN-22.

**Reference:** no cap. `batchMint`, `batchBurn`, `batchTransfer` and
`batchSetAddressFrozen` validate only the arrays' shape
(`EnforcementModuleLibrary._checkInput` and its siblings); the array may be any
length the block gas limit permits.

**OpenZeppelin's RWA token:** no cap either. Its batches check only that the
lists have equal lengths, and its module documentation says batch size "is
bounded by the per-transaction network limits rather than by the library, which
cannot know how many compliance modules are registered", publishes measured
fits for its default stack, and asks each deployment to measure its own.

**Ours:** the same, following OpenZeppelin. `batch_mint`, `batch_burn`, `batch_transfer`,
`batch_set_address_frozen`, `batch_forced_transfer`,
`batch_freeze_partial_tokens` and `batch_unfreeze_partial_tokens` take any
length. An oversized batch fails atomically, with nothing written, and fails in
simulation before it is submitted, naming the network limit it exceeded.

**Why no cap.** What fits depends on what the issuer attaches — a snapshot
engine and its pending queue, a rule engine and its rules — and the token cannot
know that. A fixed cap therefore promises a fit it cannot deliver: a shared cap
of 40 would admit `batch_forced_transfer` batches no transaction can carry, and
40-item `batch_mint` batches that exceed the instruction limit once a snapshot
engine holds a full pending queue.

**Measured fits** on the soroban-sdk 28 build. The largest
batch that executes, with every contract registered as Wasm (the Standard+Debt
token and the snapshot engine), checked against `InvocationResourceLimits::mainnet()`
the way the host checks it. No role provider; the limit that refuses one item
more is in brackets. Holders were funded before the snapshot fell due, so each
item records both accounts' pre-state — the costlier case. Reproduce with
`cmtat-token/tests/wasm_fit_probe.rs`.

| Entry point | Token alone | Snapshot engine, a snapshot due | Snapshot engine, 190 pending |
| --- | --- | --- | --- |
| `batch_mint` | 98 (footprint) | 48 (footprint) | 35 (instructions) |
| `batch_burn` | 98 (footprint) | 48 (footprint) | 35 (instructions) |
| `batch_transfer` | 97 (footprint) | 48 (footprint) | 34 (instructions) |
| `batch_forced_transfer` | 39 (events) | 26 (footprint) | 29 (footprint) |
| `batch_set_address_frozen` | 85 (events) | 85 (events) | 85 (events) |
| `batch_freeze_partial_tokens` | 81 (events) | 81 (events) | 81 (events) |
| `batch_unfreeze_partial_tokens` | 81 (events) | 81 (events) | 81 (events) |

- **Footprint and instructions bind once an engine is attached**, not memory:
  every item calls the engine, and from protocol 28 the host refunds each
  call's Wasm memory when it returns (`security-notes.md` SN-22). With a
  snapshot due the footprint model `10 + 8·items` reaches 400 at 48; with 190
  pending the engine's per-item work reaches the instruction limit first.
- **A rule engine lowers the first four rows further**, and there memory does
  bind, because a rule call is nested inside the token's call: with one
  whitelist rule and no snapshot engine, `batch_mint` fits 66 items and
  `batch_transfer` 64; with ten rules, 13 each (SN-22). An issuer with rules
  measures their own configuration.
- **Events** bind `batch_forced_transfer` with the token alone: each item emits
  SEP-41's `transfer` and the CMTAT `forced_transfer` enforcement event,
  412 bytes together. OpenZeppelin's forced transfer emits only the first.
- The freeze batches call no other contract, so attaching an engine leaves them
  unchanged.

**Pinned in the tree**, with natively registered contracts, which isolates the
limits other than memory: `batch_forced_transfer_is_bounded_by_the_network_event_limit`
(39 fit, 40 refused), `the_host_refuses_a_batch_past_the_footprint_limit` (51
fit at 190 pending, 52 refused), and the two footprint models in `issuance.rs`:
`6 + 4·items + 1·pending` with snapshots pending and none due, `10 + 8·items`
with a snapshot due, measured natively; a deployed batch also reads the code
entry of every contract it calls, which the figures measured as Wasm include.

**Re-measure** when an entry point's per-item work or events change, and before
quoting a figure to an issuer: they describe this version of the token, not a
later one.

Recorded in `security-notes.md` §4.

---

## D-56 — every string stored in instance storage is length-capped

**Reference:** no cap on any of them. `setName`, `setSymbol`, `setTokenId`,
`setTerms`, `setInformation`, the ERC-7551 metadata pointer and the whole debt
attribute set take `string calldata` of any length.

**Ours:** `MAX_STRING_LEN` = 300 bytes, raising `Error::StringTooLong` (805),
enforced on all seven setters, on the ERC-7551 `set_terms_document` overload, on
the three debt setters, and in the constructor.

**Why.** Every one of these writes into **instance** storage, which
`ttl::extend_instance` and the guards read on *every* entry point of the
contract. An oversized string is therefore not a cost to the account that wrote
it but a permanent tax on every caller, and no entry point can shrink the entry
afterwards. The reference has no equivalent: on the EVM these live in separate
ERC-7201 slots that only their own getters touch.

**300 is `document-registry`'s `MAX_URI_LEN`, deliberately the same number**
(D-44). The values are of one kind: `terms.uri` and `meta_data`
are URIs, where 300 is what an IPFS CID behind a gateway with a path needs; the
rest are identifiers and dates. The ceiling that actually matters is the
instance entry — `contract_data_entry_size_bytes` = 65,536 against **20**
strings in instance storage — and 20 x 300 = 6,000 bytes is under a tenth of it,
so no combination of maximum-length strings can approach the limit.

**The constructor is capped too**, and that is the half most easily missed: it
writes `name`, `symbol` and `token_id` directly, so without it the setters'
guard would be decorative on a token born oversized.

**`information` is the field this constrains most**, and it is accepted rather
than overlooked — the reference treats it as free text. An issuer wanting prose
has `terms`, `meta_data` and the document registry, all of which point *at*
a document instead of inlining it into the entry every caller reads.

Recorded in `security-notes.md` §4.


---

## D-57 — Light keeps `token_id`; the reference's Light has no `ExtraInformationModule`

**Reference:** `tokenId`, `terms` and `information` are one module,
`ExtraInformationModule`, entering the chain at `0_CMTATBaseCommon.sol:30` (it is *initialised* in `2_CMTATBaseAccessControl`, not inherited there).
`CMTATBaseCore` — Light — inherits none of it, so `CMTATStandaloneLight` has
none of the three, and its constructor takes only
`(admin, ERC20Attributes_)` where Standard's also takes
`extraInformationAttributes_`.

**Ours:** Light drops `information` but **keeps** `token_id` and
`set_token_id`, and `terms` and `set_terms` (D-67). Standard and Standard+Debt
have all three.

**Why: the constructor.** `TokenAttributes` bundles `name`, `symbol`,
`decimals` and `token_id`, so dropping `token_id` from Light does not remove an
entry point — it changes `__constructor`'s signature per variant. That
signature is hand-built as an `ScVal` map in `tools/cli/src/deploy.ts`, which no
type-checker and no Rust test can see: a moved field passes `tsc` and every Rust
test, and either fails the deployment or deploys with the field silently
dropped or defaulted (CAP-86).
`scripts/cli-struct-status.sh` is the only check on it. Splitting the
constructor three ways would multiply that surface by three.

A Light variant that is a superset of the reference's Light by one identifier
field (besides `terms`, D-67) is a far cheaper thing to defend at equivalency than a per-variant
constructor is to build safely.

**Equivalency ID 5 cuts the same way.** It is optional in the criteria, but they
add: "For CMTAT reference implementations, `tokenId` and `version` SHOULD both
be included." We include both; whether this project counts as a reference
implementation is asked in `open-questions.md`. A variant that omitted it would be arguing against that
advice to match a structural detail of Solidity inheritance.

**Revisit when** CMTA/CMTAT#406 lands: it puts token id outside the reference's
Light ("other extra information (e.g token id, information) should not be
included"), so D-57 then diverges from a stated upstream intent rather than
from an inheritance detail, and the constructor argument has to be weighed
against that.

**What Light does drop** is what carries no such advice and no constructor
entanglement: `information`/`set_information`, plus the ERC-7551 `meta_data`,
`terms_hash` and `set_terms_document`, which are Standard's
throughout.

---

## D-58 — Light **and Standard** can bind a snapshot engine; upstream only the debt, debtEngine and snapshot families can

**Reference:** snapshot is a whole deployment family of its own
(`deployment/snapshot/`, `7_CMTATBaseERC2771Snapshot`), and neither
`CMTATStandaloneLight` nor `CMTATStandardStandalone` has any of it —
Standard's own title says "without snapshot engine".

**Ours:** all three variants keep `snapshot_engine` and `set_snapshot_engine`.

**Why.** ⚠ **There is snapshot code in the token that *could* be gated.**
`cmtat-token/src/lib.rs` declares `mod snapshot_engine;` and
`balance.rs` calls `snapshot_engine::record(...)` on the balance-update path,
which is the direct analogue of `0_CMTATBaseSnapshot.sol`'s `_update` override,
the very code the reference gates by variant.

It is not gated because items 15-20 themselves live in
`contracts/snapshot-engine`, what the token retains is a recording hook plus an
optional address, and removing the binding would mean a Light issuer could never
attach an engine they might later need, for no saving worth measuring.

This is the reason the variant matrix is three rather than four: snapshot is a
deploy-time axis, not a build-time one, which is also why it collapses out of the mapping from the
reference's eleven deployment families onto ours.


---

## D-59 — the vault refuses to pay against a snapshot engine the token has replaced

**Reference.** In `CMTA/CMTAT` the token keeps its snapshots in an external
engine, set with `setSnapshotEngine` and replaceable. `CMTA/IncomeVault`
(v2.0.0-rc0) reads holder balances from an `ISnapshotSource` given at
construction, which `setDividendSnapshotSource` may replace while no claim
period is open.

**Ours.** `open_claims`, `claim`, both pushes and `claimable` establish that the
engine the vault was constructed against is still the engine the token names —
`engine.bound_token()` → `token.snapshot_engine()`, required to round-trip —
and that it has been attached since before the record date, which the token
reports through `snapshot_engine_bound_since`. Both are checked before any
balance they will pay against is read. `Error::SnapshotEngineNotCurrent` (14419).

**Why.** The token's engine binding is replaceable by design (D-53, because
replacement is the only escape from an unreachable engine), the vault's is fixed
at construction, and nothing else keeps them in step. The engine's read path
falls through to a holder's *live* balance when no entry covers the queried
time, which is correct only while the engine is being told about transfers.

An engine that has stopped hearing has no entries for anybody, so every account
resolves live, and the claim marker is per `(distribution, address)`. Measured
without the check: six addresses holding nothing at the record date each take a
full share, the vault empties, and a second funded distribution is stranded. The
attack it stops is `security-notes.md` §2b, V-1.

**So the token has an entry point with no counterpart in `CMTA/CMTAT`,
`snapshot_engine_bound_since`, and the vault an error code with none in
`CMTA/IncomeVault`.** They exist because our vault reads an engine the token can
replace and cannot be re-pointed itself, not because our reading of the
specification differs.

---

## D-60 — the claim window is per-distribution and optional; the reference's is one global, mutable value

**Reference.** `CMTA/IncomeVault` holds one `timeLimitToWithdraw` for the vault,
counted from each record date and set by `INCOME_VAULT_OPERATOR_ROLE`
(`setTimeLimitToWithdraw`).

**Ours.** `claim_deadline: Option<u64>` per distribution, fixed at creation.
`set_claim_deadline` may introduce one where there is none and **never change
one that exists**; `DISTRIBUTION_OPERATOR`, matching the reference's role.

**Why per-distribution.** A vault holding several distributions against
different record dates is the ordinary case here, and one global limit
would make the window a property of the vault rather than of the offer. An issuer
can run a 30-day window for one dividend and an open-ended one for another.

**Why optional.** `None` means claims never lapse. It is the configuration our
own CLI scenario chooses.

**Why add-only, which is *stricter* than the reference.** A
published window is a promise to holders, so it is never shortened. What we do
allow — introducing a deadline where a distribution had none — exists because
without it a `None` distribution could never be resolved and its remainder would
be locked permanently (`security-notes.md` S-4).

⚠ **There is no minimum claim notice.** Neither authority supports one: the
specification has no concept of a claim window at all, and the reference leaves
the length to the operator. Legislating a floor would be this
implementation substituting its own policy for the issuer's.

---

## D-61 — the rule engine skips zero-value notifications; the reference passes them through

**Reference.** `RuleEngineBase`'s `transferred` / `created` / `destroyed` forward
the `value` they are given, zero included, and each rule decides what a
zero-value notification means to it.

**Ours.** The engine's three notify hooks return immediately for `amount == 0`.

**Why.** `transfer_from(victim, anyone, 0)` requires no allowance —
`spend_allowance` returns `Ok` at zero — so **any** address can drive the notify
path against an arbitrary `(from, to)` pair. A stateful rule that consumes state
on notification can therefore be griefed by a stranger. This is not
hypothetical: `rule-conditional-transfer` guards zero for exactly that reason and
its header records the attack — an approval read off an event and consumed down
to zero.

Both rules shipped here guard it themselves. The divergence is that we do not
*rely on every future rule doing so*, on a registry whose premise is
that issuers compose their own rule sets and whose `add_rule` admits any
deployed contract (D-34, SN-7).

**The cost, stated plainly.** A rule cannot observe a zero-value
operation — an audit rule counting attempts, say. That is a real capability
removed, which is why this is recorded.
If CMTA judges the notification more valuable than the griefing vector, the
guard moves from the engine to a documented obligation on rule authors, which is
where the reference leaves it.

---

## D-62 — `batchBalanceOf` is not carried

**Reference.** `ERC20BaseModule.batchBalanceOf(address[])` returns
`(uint256[] balances, uint256 totalSupply_)`
(`modules/wrapper/core/ERC20BaseModule.sol:84`). `0_CMTATBaseCore` inherits
`ERC20BaseModule`, so it is present in **every** deployment variant, Light
included.

**Ours.** Absent. `contracts/cmtat-token/tests/reference/erc20_base_module_common.rs`
carries the ported test, `#[ignore]`d with the reason.

**Why.** A pure convenience read: `balance` is public and a caller can loop.
Soroban charges the caller for the loop either way, and the batching saves a
round trip rather than a fee. Against that, every exported entry point costs
`contractspecv0` bytes in all three variants, and the token is the contract that
competes hardest for that budget.

**Not a scope judgement about the reference's design** — the same argument
carries `snapshotInfoBatch`'s two overloads out (D-41). Where CMTA batches a read
purely to save round trips, we have not followed; where a batch changes
*semantics*, we have (the batch write entry points, each atomic).

**Reversible cheaply if CMTA asks.** It is one function over an existing read,
with no state and no new type.

---

## D-63 — cross-chain and CCIP are out of scope

**Reference.** `5_CMTATBaseERC20CrossChain` combines `ERC20CrossChainModule`
with `CCIPModule`, and **`CMTATStandardStandalone` inherits it** — via
`7_CMTATBaseERC7551Enforcement` → `6_CMTATBaseERC2771` → `5_`. So the variant
ours is closest to carries `crosschainMint` / `crosschainBurn`, a
`getCCIPAdmin`, and the Chainlink integration.

**Ours.** None of the cross-chain half. Cross-chain is out of scope, and
`reference-tests.md` skips `CCIPModuleCommon.js` and
`ERC20CrossChainModuleCommon.js`'s cross-chain contexts on that basis.
`ERC20CrossChainModule`'s other half, `burnFrom` and `burn(uint256)` behind
`BURNER_FROM_ROLE` and `BURNER_SELF_ROLE`, is carried by SEP-41's `burn_from`
and `burn` (D-4).

**Why.** Chainlink CCIP is an EVM bridging protocol with no Stellar deployment;
there is nothing to integrate against. `crosschainMint`/`crosschainBurn` are the
CCTP-style mint/burn pair a bridge calls, and a bridge that does not exist cannot
call them. Shipping the surface without the counterparty would publish entry
points that no caller can use and that an auditor would have to reason about.

⚠ **This is a real gap against the Standard chain, not a naming difference**, and
it is the largest single omission in this implementation. It is recorded here
because `reference-tests.md` states only the test consequence, not that the
*variant we claim equivalence with* carries the module. If Stellar gains a CMTA-sanctioned bridge, this is the
first thing to revisit.

---

## D-64 — `recover_balance` has no reference counterpart

**Reference:** none. A lost wallet is recovered with `forcedTransfer`, which
ERC-7943 describes as "used for regulatory compliance or recovery scenarios".

**Ours:** `recover_balance(old_account, new_account, operator)` in Standard and
Standard+Debt: a forced transfer of the whole balance behind the same
`FORCED_TRANSFER` role, with a wallet-level freeze and the released frozen
amount following the investor, and a `recovery_success` event.

**Why:** OpenZeppelin's RWA token carries it under this name and T-REX tooling
calls it. It is no new issuer power: its effect is one `forced_transfer`
plus the freeze an enforcer could make, and moving a wallet-level freeze needs
the `ENFORCER` role as well.

---

## D-65 — a frozen sender and a frozen recipient are one error

**Reference:** `ERC7943CannotSend(address)` and `ERC7943CannotReceive(address)`,
two errors, each naming the frozen address.

**Ours:** `AddressFrozen` (302), for either side.

**Why:** a Soroban contract error carries no payload, so neither error could
name the address; `is_frozen` says which side is frozen either way. One error
with OpenZeppelin's number is the one T-REX tooling decodes.

---

## D-67 — Light has `terms`; the reference's Light has no `ExtraInformationModule`

**Reference.** `terms` and `setTerms` belong to `ExtraInformationModule`, which
`CMTATBaseCore`, the base of `CMTATStandaloneLight`, does not inherit (D-57). So
CMTAT Light has no reference to legally required documentation.

**Ours.** Light has `terms` and `set_terms` (`EXTRA_INFORMATION`, as in
Standard), the `Document` type and the `terms` event. Of the rest of
`ExtraInformationModule`, `information` stays Standard's and `token_id` is in
Light (D-57). The ERC-7551 surface (`meta_data`, `terms_hash`,
`set_terms_document`) and the document registry stay Standard's.

**Why.** Criterion 2, "Reference to legally required documentation", is
mandatory in the equivalency criteria (template v0.4.0), and the spec lists the
attribute in §3.1.1 without "(optional)". Without it Light would answer `n` on a
mandatory criterion, and the template says an implementation SHOULD be
considered equivalent only if none is answered `n`. CMTA/CMTAT#406 ("Light
variant should include terms", open) proposes the same for the reference. It
also puts "other extra information (e.g token id, information)" outside Light:
ours follows it for `information`, not for `token_id`, which D-57 keeps.

**Revisit when** #406 lands upstream: compare its function names, whether it
carries `setTerms`, and its event against ours, and close this entry if they
match. D-57 is revisited at the same time.

---

## D-68 — `forced_burn` follows each reference base on freezing

**Reference.** Only `CMTATBaseCore` (Light) has `forcedBurn`
(`0_CMTATBaseCore.sol:240`). It requires `isFrozen(account)` and goes straight
to `_burn`. The Standard base cancels through `forcedTransfer(from,
address(0))` instead. Its `_forcedTransfer` requires no freeze, and calls
`_unfreezeTokens(from, value)` before `_burn`: a value above the balance is
refused, and frozen tokens are released by the shortfall against the active
balance.

**Ours.** Every variant has `forced_burn`, and each follows its own
base. On Light it requires a whole-address freeze (`AddressIsNotFrozen`). On
Standard and Standard+Debt it takes any holder, releases frozen tokens as
`_unfreezeTokens` does, with a `tokens_unfrozen` event, and refuses an amount
above the balance with `ExceedsAvailableBalance`, the reference's
`ValueExceedsAvailableBalance`. Light refuses that amount with
`InsufficientBalance`, as the ERC-20 `_burn` under Light's `forcedBurn` does.

**Who can cancel.** On Light a forced cancellation takes two roles: `ENFORCER`
freezes the address, then `FORCED_TRANSFER` burns. On Standard,
`FORCED_TRANSFER` alone cancels any holder's tokens. The reference's Standard
gives the same power to `DEFAULT_ADMIN_ROLE` through `forcedTransfer`; ours
gives it to the role D-18 separates out, so an issuer granting
`FORCED_TRANSFER` on Standard grants cancellation of any holding.

**Why this is recorded.** One function behaves differently per variant, and
on Standard it stands in for a call the reference makes through another
function (D-2). The spec sets no freeze condition on cancellation: item 5
covers "court orders requiring the cancellation of specific tokens" without
one. On Standard, `forced_burn` is also the one call that cancels the frozen
part of a holder's balance; `issuer_burn` cancels only the active balance, so
it would need the freeze released first. The reference's tests for
the Standard behaviour, `testCanForceTransferBurnFromAddress1ToAddress2AsAdminAndUnfreezeTokens`
and `testCanForceBurnWithForceTransferAsAdmin`, run against `forced_burn`
(`tests/reference/erc20_enforcement_module_common.rs`).

---

## D-69 — `approveAndTransferIfAllowed` is not carried: it cannot run on Soroban

**Reference.** `CMTA/Rules`' `RuleConditionalTransferLight` and its
`…MultiToken` variant offer `approveAndTransferIfAllowed`, and criterion 27
names it as an alternative to `approveTransfer`.

**Ours.** No such entry point. The helper records an approval and then calls the
token's `transferFrom` itself, relying on the token's compliance callback to
re-enter the rule and consume that approval within the same call; Rules v0.6.0
reverts if it was not consumed. On Soroban the rule is still on the call stack
when the token calls back, and the host refuses re-entry into any contract
already on it (`cmtat_types::Rule`, pinned by
`token_to_engine_to_token_is_refused_as_re_entrancy`). Here the issuer
approves and the holder transfers, in two transactions. The three ported tests that exercise
the helper are ignored with this reason.

**Category.** Platform-forced omission.

---

## D-70 — The constructor takes no terms or information; they are set after it

**Reference.** Standard's initializer takes `ExtraInformationAttributes`,
which carry `tokenId`, `terms` and `information`, and emits `TokenId`, `Terms`
and `Information` from them (`ExtraInformationModule.sol:40-52`). Light's takes
`(admin, ERC20Attributes_)` only, and has none of the three (D-57, D-67).

**Ours.** In every variant the constructor takes `token_id`, inside
`TokenAttributes` (D-57), and neither `terms` nor `information`.
`EXTRA_INFORMATION` sets them afterwards: `set_terms` in every variant,
`set_information` in Standard and Standard+Debt, each emitting its event. Until
then `terms()` returns `None` and `information()` an empty string. Nothing
gates issuance on them, so a token can be minted before its terms are set, as a
reference token initialised with an empty `terms` can.

**Why: the constructor.** Its argument is built by hand as an `ScVal` map in
`tools/cli/src/deploy.ts`, which only `scripts/cli-struct-status.sh` checks
(D-57). `terms` is a struct of its own, and each field added to that map is one
more that a mistake drops or defaults silently (CAP-86). The setters exist
in every variant that has the attribute, so the issuer gives up a single
transaction, not a capability.

**What follows.** Setting the terms before the first issuance is the issuer's
step, and the contract does not enforce the order.

**Category.** Deliberate, constructor-driven.

---

## The vault and `IncomeVault`

`CMTA/IncomeVault` is prior art for items 27-32, not the reference, so its
differences from our distribution vault carry no D-numbers ("Items 27-32 add no
entries, deliberately", above). They are listed here with their reasons,
against v2.0.0-rc0 (`11caacb`).

| | `IncomeVault` | Ours | Why |
| --- | --- | --- | --- |
| Settlement token | one per vault, fixed at deployment | named by each distribution | Item 27 makes "Define settlement token" a create parameter. One vault can pay a dividend in one currency and a coupon in another |
| What identifies a distribution | the snapshot `time`, so one distribution per record date | a `u64` id; several distributions may share a record date | Item 30: "identified by a deposit Identification" |
| Amount | funded by `deposit(time, amount)`, in one or several deposits | declared at creation; `deposit` takes no amount and funds it exactly once, before claims open | Item 27 makes the amount a create parameter and item 29 funds it. The figure a share is computed from cannot move once claims are open |
| Deposit accounting | records the amount deposited | measures the vault's balance either side of the transfer and rejects a shortfall (`DepositUnderFunded`); a surplus is accepted | Each distribution here may use a different settlement token, so each deposit is measured: a fee-on-transfer asset would leave the last claimants unpayable. A later downward rebase is not covered (SN-10), and a surplus cannot be withdrawn (SN-16) |
| Opening claims | `setStatusClaim(time, bool)` opens, closes and reopens | `open_claims` is one-way and requires a funded distribution and a snapshot whose time has passed | It fixes the denominator, so reopening would put the denominator back in play. `pause` is the emergency stop, vault-wide |
| Claim window | one `timeLimitToWithdraw` for the vault, set by the operator | per distribution and optional; a deadline may be added where there is none, never changed | D-60 |
| Issuer recovery | `withdraw(time, …)` and `withdrawAll` | `reclaim` only: `amount - paid` of one distribution, once its deadline has passed or if it can never be opened | Recovery here is tied to one distribution whose claims have ended. The cost is SN-16 |
| Claiming for someone else | a holder appoints an operator with ERC-7540's `setOperator` or an ERC-7741 signature (`authorizeOperator`); the payout always goes to the holder | none: `claim` requires the holder's own authorisation | A holder who cannot act is paid by `distribute` or `distribute_best_effort`, a contract account authorises through its own `__check_auth`, and fee sponsorship lets another party pay the fee. The vault has no `upgrade`, so a claim operator cannot be added to a deployed vault |
| A holder the settlement token will not pay | `distributeDividend` is all or nothing; `distributeDividendBestEffort` skips the holder | the same pair: `distribute` is all or nothing, `distribute_best_effort` skips the holder and returns them | On Stellar the refusal is ordinary: a Stellar Asset Contract refuses an account with no trustline, one whose authorization is revoked, and one whose trustline cannot take the amount. The differences in detail are below |
| An excluded holder on the push paths | the strict push reverts on a frozen holder, the best-effort push skips them with `DividendDistributionSkipped` | both pushes skip them without an event | The role that pushes is the role that excludes |
| Rule engine on a payout | checked on a claim and on a push | not called | Our hooks are typed against the bound CMTAT token. A settlement-token payment would give the engine an amount in the wrong asset and account snapshots of the wrong ledger, and would corrupt a stateful rule. Item 28's flag is the vault's own way to refuse an address |
| Roles | four: operator, deposit, distribute, withdraw | three: operator, depositor, withdraw; pushing belongs to the operator | A push only pays entitled holders an entitlement already fixed, so it needs no operator of its own |

**How `distribute_best_effort` differs from `distributeDividendBestEffort`:**

- **Atomicity per holder.** `IncomeVault` wraps a call to itself in `try`/`catch`. Ours
  transfers through `try_transfer` and records the claim only once the payment
  lands; the host rolls back a failed call's own state. The guarantee is the
  same: a holder is paid and recorded, or neither.
- **The vault's own failure.** Ours adds `VaultCannotPay`: the batch fails when
  the vault's balance is short, or when a Stellar Asset Contract has revoked the
  vault.
- **A payout past the distribution's amount.** `IncomeVault` raises
  `IncomeVault_NotEnoughAmount` inside the caught call, so it skips that holder.
  Ours fails the whole batch with `DistributionExhausted`, on both pushes: it
  means the snapshot balances do not sum to the supply they were divided by,
  which is not a condition of that holder.
- **The cause of a skip.** Its event carries the raw revert data. A Soroban
  contract error is a number, so `PayoutSkipped.reason` is the token's error
  code, or 0 when the call failed without one.
- **The return value.** `IncomeVault` returns the number paid and the skipped holders. Ours
  returns the skipped holders; the number paid is `holders_paid` in the
  `distributed` event.
