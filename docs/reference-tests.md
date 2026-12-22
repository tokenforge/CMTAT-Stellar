# Ported reference test suite — register

Tracks the port of CMTA's own test suites to Rust, file by file. Each
source repository is pinned separately: `CMTA/CMTAT` for §A,
`CMTA/SnapshotEngine` for the snapshot suites in §A2 (see there for why the
snapshot port does not come from CMTAT), `CMTA/IncomeVault` for §A3, and
`CMTA/Rules` and `CMTA/RuleEngine` for §A4.

**Pinned references:** `CMTA/CMTAT` at **v3.3.0-rc3**, commit `658672f1`
(2026-07-31), for §A; `CMTA/SnapshotEngine` at **v0.5.0**, commit `aa08935`
(2026-06-09), for §A2; §A3 and §A4 name their own. Every ported module names **its own** source repository
and commit in its header. A port without a pin is not evidence — the suite it
was taken from must be identifiable, and with several sources in play, naming the
wrong one is as bad as naming none.

**Why this file exists.** The end state is an executable equivalency argument:
*we ported CMTA's own suite, we pass it, except for these documented
divergences.* An assessor can run that. The register is what makes "except for
these" checkable rather than a claim, so **a skipped test needs a recorded
reason, and the reasons are part of the equivalency evidence**.

⚠ **A skip's reason can expire.** A *topology* reason describes where a module
lives (in the token or in a separate contract), and nothing in this repository
notices when that changes: the suite stays green and the arithmetic still sums.
When a module moves, re-read every row whose reason cites its placement.

## Rules

- **A failing port is a finding.** Either the implementation is wrong — fix it —
  or the difference is deliberate, and then it needs a row in
  `reference-divergence.md`. Never weaken a ported test to make it pass.
- **Never delete a test.** Skip it with a reason.
- Two `#[ignore]` reasons, distinguished on sight:
  `#[ignore = "not implemented"]` is work outstanding;
  `#[ignore = "platform: …"]` is work that will never be done, deliberately.

## Status vocabulary

| Status | Meaning |
| --- | --- |
| `not ported` | Not yet started |
| `in progress` | Some tests ported, module not complete |
| `ported` | Every test in the file is either passing or skipped with a reason |
| `skipped` | The whole file is platform-meaningless here; reason recorded |
| `superseded` | A newer copy of the same suite lives in another CMTA repository and is ported from there instead; the row stays so the file is still accounted for |
| `n/a` | Not a test file (helpers, fixtures) |

## A. Behaviour suites — `CMTA/CMTAT`, `test/common/`

The 41 files below are the reusable suites; the runners in §B apply them per
deployment variant. **These are the porting unit.**

| Reference file | Spec items | Our module | Status |
| --- | --- | --- | --- |
| `common/ERC20BaseModuleCommon.js` | 1-3, 42 | `erc20_base_module_common.rs` | **ported** — 24 of 25 tests real and passing; 1 ignored with a reason: the missing `batch_balance_of` (not SEP-41, not built). The three `approve` tests confirm the reference's `_canSend(spender)` reading — a frozen **spender** is refused, with `AddressFrozen`, because an allowance authorises the spender to *move* tokens. The tests that need a balance use the reference's own `TOKEN_AMOUNTS = [31, 32, 33]` fixture. Two reference tests share the exact name `testTransferFromOneAccountToAnother`; ported as `transfer::…` and `transfer_from::…`, nested `mod`s named after their reference `context` blocks so neither name had to be invented |
| `common/ERC20MintModuleCommon.js` | 4 | `erc20_mint_module_common.rs` | **ported** — 30 of 34 tests real and passing; 4 skipped with a reason: 2 on the reason parameter (no SEP-41 counterpart), and 2 on an empty batch being a no-op here, as in OpenZeppelin's RWA token (`test_cannot_batch_mint_if_tos_is_empty`, `test_cannot_batch_transfer_if_tos_is_empty`; divergence D-22). The rule-engine spender-propagation tests pass because `issuance.rs` passes `TransferKind::Operator(caller)` on `mint`/`batch_mint`. The whole `batchTransfer` context — the reference's `_minterTransferOverride`, a minter moving *its own* tokens under `onlyMinter` — ports in full against `batch_transfer`. Includes that a **frozen minter can still mint and batch-mint** — the freeze check falls on the recipient, not the caller |
| `common/ERC20BurnModuleCommon.js` | 5, 41 | `erc20_burn_module_common.rs` | **ported** — 30 of 31 tests real and passing; 1 skipped with a reason: `test_cannot_batch_burn_if_accounts_is_empty`, because an empty batch is a no-op here, as in OpenZeppelin's RWA token (divergence D-22). The rule-engine operator-propagation tests pass because `issuance.rs` passes `TransferKind::Operator(caller)` on `issuer_burn`/`batch_burn`. `burn` here is `issuer_burn` (item 5's issuer-authorised cancellation), not `sep41::burn` — see `issuance.rs`'s module doc. Confirms `burn_and_mint` requires **both** `BURNER` and `MINTER` (`test_cannot_burn_and_mint_without_minter_role` / `..._without_burner_role`, both still built `.with_role_provider()`). One reference test is misnamed at source — `testCannotBeBatchBurnIfToIsFrozen` freezes the burn *source*; burn has no destination. Name kept verbatim, noted in a doc comment |
| `common/AuthorizationModule/AuthorizationModuleCommon.js` | 24-26 | `authorization_module_common.rs` | **ported** — all 10 tests real and passing: the reference's 5, each in the token's two configurations. With no provider they run against the token's own `grant_role`, `revoke_role` and admin handover, and the reference's `RoleGranted` / `RoleRevoked` assertions are the token's own events. `testAdminCanTransmitAdminship` grants `DEFAULT_ADMIN_ROLE`, which has no name on the token: it ports as the two-step handover, asserting the same property (the new admin holds the power, the old one does not). Against a provider the events are the provider's, so only the `hasRole` halves port; the two `testCannotNonAdmin…` tests run against the real `p55-adapter` stack so `NotMinter`/`NotBurner` are named precisely |
| `common/ExtraInfoModuleCommon.js` | attributes | `extra_info_module_common.rs` | **ported** — all 8 tests pass |
| `common/VersionModuleCommon.js` | — (`version()`) | `version_module_common.rs` | **ported** — 1 test passes, against our own `CONTRACT_VERSION` rather than the reference's package version (see file header) |
| `common/PauseModuleCommon.js` | 6-10 | `pause_module_common.rs` | **ported** — all 15 tests real and passing, none skipped; includes `testCannotDeactivatedIfNotInPause`, the load-bearing test for deactivation requiring a prior pause |
| `common/EnforcementModuleCommon.js` | 12-14 | `enforcement_module_common.rs` | **ported** — 17 of 21 tests real and passing; 4 skipped with a reason: 3 on Soroban's `Address` having no zero value to construct (`testCannotFreezeZeroAddress`, `testCannotBatchFreezeZeroAddress`, and `testCannotFreezeZeroAddressWithoutReason`, which also lacks the overload below), and 1 on the missing `data`/reason parameter itself, which has no SEP-41 counterpart (`testReasonParameterCanBeEmptyString`) |
| `common/ERC20EnforcementModuleCommon.js` | 37-40 | `erc20_enforcement_module_common.rs` | **ported** — 48 of 56 tests real and passing; 8 skipped with a reason, all on Soroban's `Address` having no zero value to construct. The two burns through `forcedTransfer(…, ZERO_ADDRESS, …)` run against `forced_burn`, the same cancellation on Standard (D-2, D-68). `testCanTransferTokenIfActiveBalanceIsEnough`, in both the `freeze` and `set_frozen_tokens` contexts, runs against the `canTransfer`/`canTransferFrom` surface `src/preflight.rs` provides. Structured as three modules mirroring the reference's three `context` blocks — top-level (`'Enforcement'`, forced transfer, no name collisions), `freeze` (`freezePartialTokens`/`unfreezePartialTokens`) and `set_frozen_tokens` (`setFrozenTokens`) — the latter two nested because they share several test names verbatim, following `erc20_base_module_common.rs`'s precedent for the two `testTransferFromOneAccountToAnother`s |
| `common/ERC20EnforcementERC7551ModuleCommon.js` | 37-40 | `erc20_enforcement_erc7551_module_common.rs` | **ported** — 1 of 4 tests real and passing; 3 skipped with a reason. Three of the four exist solely to prove the ERC-7551 `bytes data` overload's event carries the reason payload verbatim; this package carries no `data` parameter anywhere and no such overload exists here, so there is nothing partial to port — the plain call's event shape those three tests would otherwise re-assert is already fully covered by `erc20_enforcement_module_common.rs`. Only `testGetActiveBalanceOf`, which is not about `data` at all, ports for real |
| `common/ERC7551ModuleCommon.js` | — (ERC-7551 documents) | `erc7551_module_common.rs` | **ported** — all 6 real and passing, none skipped, plus 5 of ours for states the reference cannot reach (`terms()` is a struct there, an `Option` here). **Not an enforcement suite**; see below |
| `common/ValidationModule/ValidationModuleCommon.js` | 21-23 | `validation_module_common.rs` | **ported** — 19 of 27 real and passing; 8 skipped with a reason: 4 on `messageForTransferRestriction` (the ERC-1404 code space, D-25), 3 on `canTransfer` with a zero address as the mint/burn pre-flight sentinel (Soroban has no zero `Address`), and 1 the reference itself skips for this deployment variant. Five `mod`s mirror the five `context` blocks, which is what lets both `testCanDetectTransferRestrictionValidTransfer`s keep their name |
| `common/ValidationModule/ValidationModuleCommonCore.js` | 21-23 | `validation_module_common_core.rs` | **ported** — all 4 tests real and passing |
| `common/ValidationModule/ValidationModuleSetRuleEngineCommon.js` | 21-23 | `validation_module_set_rule_engine_common.rs` | **ported** — 3 of 6 tests real and passing; 3 skipped with a reason: 1 on this token having no ERC-165 interface introspection, and 2 on it carrying no `detectTransferRestriction`/`messageForTransferRestriction` surface (a rule's rejection is a `bool`, not an ERC-1404 restriction code — D-25). `testCanNotBeSetByAdminWithTheSameValue` passes: `rule_engine.rs` returns `Error::RuleEngineUnchanged` on a same-value set |
| `common/ValidationModule/RuleEngineSpenderDispatchCommon.js` | 21-23 | `rule_engine_spender_dispatch_common.rs` | **ported** — both tests real and passing. Proves `TransferKind::Delegated(spender)` carries the same information as the reference's 4-arg `transferred(spender, from, to, value)` overload — specifically that a `transfer_from`'s `kind` names the **spender**, not the holder — against a real `contracts/rule-engine` deployment with a recording `Rule`, not a mock on either side |
| `common/ValidationModule/proxy/ValidationModuleProxyCommon.js` | 21-23 | — | **skipped — platform.** Proxy deployment |
| `common/ValidationModule/RuleEngineReentrancyCommon.js` | — | — | **skipped — platform.** Soroban forbids reentrancy outright, so the hazard this suite guards against cannot occur; the reference's `ReentrancyGuardTransient` has no counterpart. Confirmed by OpenZeppelin: "Soroban forbids reentrancy, and the token contract is still on the call stack while a hook runs" |
| `common/AllowlistModuleCommon.js` | 23 | — | **skipped — design.** The in-token allowlist is the *alternative* to the rules path; equivalency ID 28 lists the two as alternatives and we take rules |
| `common/DebtModule/DebtModuleCommon.js` | 33-36 | `debt_module_common.rs` | **ported** — 5 of 5 tests real and passing |
| `common/DebtModule/DebtEngineModuleCommon.js` | 33-36 | — | **skipped — topology.** Debt is in-token here, not an external engine (divergence D-0). The behaviour is covered by `DebtModuleCommon`; this file tests the engine wiring |
| `common/DebtModule/DebtModuleSetDebtEngineCommon.js` | 33-36 | — | **skipped — topology.** As above |
| `common/SnapshotModuleCommon/SnapshotModuleCommonScheduling.js` | 15 | — | **superseded** — ported from `CMTA/SnapshotEngine` instead; see §A2 |
| `common/SnapshotModuleCommon/SnapshotModuleCommonRescheduling.js` | 16 | — | **superseded** — see §A2 |
| `common/SnapshotModuleCommon/SnapshotModuleCommonUnschedule.js` | 17 | — | **superseded** — see §A2. Settles the generic-vs-last-only question: the reference implements **both** forms, and our snapshot engine's registry carries them without change |
| `common/SnapshotModuleCommon/SnapshotModuleCommonGetNextSnapshot.js` | 18 | — | **superseded** — see §A2. Carries one test the `SnapshotEngine` copy does not, `testCanReturnTheRightAddressIfSet`, which asserts the token's `snapshotEngine()` address accessor; carried in `snapshot_get_next.rs` (§A2), skipped as the reference skips it |
| `common/SnapshotModuleCommon/global/SnapshotModuleZeroPlannedSnapshot.js` | 15-20 | — | **superseded** — see §A2 |
| `common/SnapshotModuleCommon/global/SnapshotModuleOnePlannedSnapshotTest.js` | 15-20 | — | **superseded** — see §A2 |
| `common/SnapshotModuleCommon/global/SnapshotModuleMultiplePlannedTest.js` | 15-20 | — | **superseded** — see §A2 |
| `common/SnapshotModuleCommon/SnapshotModuleSetSnapshotEngineCommon.js` | 15-20 | `snapshot_set_engine.rs` | **ported** — 3 of 6 tests real and passing; 3 skipped with a reason. Items 15-20 are their own deployable, so this external-engine suite describes our topology exactly. The whole `SnapshotEngineSetTest` context ports: `testCanBeSetByAdmin`, `testCannotBeSetByAdminWithTheSameValue` (our `SnapshotEngineUnchanged`), `testCannotBeSetByNonAdmin`. Skipped: the three `SnapshotEngineInitializerTest` tests — Soroban constructs once at deploy with no proxy `initialize` to call twice, no zero `Address` to initialise with, and our engine is attached by a later call rather than at construction |
| `common/SnapshotModuleCommon/proxy/SnapshotModuleProxyCommon.js` | 15-20 | — | **skipped — platform.** Proxy deployment; Soroban upgrades wasm natively |
| `common/SnapshotModuleCommon/SnapshotModuleUtils/SnapshotModuleUtils.js` | — | — | `n/a` — helpers |
| `common/DocumentModule/DocumentModuleCommon.js` | — | `document_module_common.rs` | **ported** — all 13 of this file real and passing. The module holds 31 tests, 27 real; 4 skipped, all from the row below: these 13; nine for `DocumentModuleSetDocumentEngineCommon.js` (row below), five real and four skipped, because `an_unattached_token_reads_empty_and_rejects_writes` covers two of its tests; and nine of ours for properties the reference has no counterpart for — the dual authority, the `ADMIN` gate, the detached path, the recovery pair, and positive gate tests. Driven through the **token**, as the reference drives it: every test there calls `this.cmtat.setDocument(…)`, and here the token forwards to the registry |
| `common/DocumentModule/DocumentModuleSetDocumentEngineCommon.js` | — | `document_module_common.rs` (in part) | **ported** — 6 of 10 real and passing; 4 skipped with a reason. The token forwards the full document surface, so this suite describes our topology. Ported: `testCanBeSetByAdmin`, `testCannotBeSetByNonAdmin`, `testTokenReEmitsStandardDocumentEvents`, and — behaviourally, under our own names — `testCanNotBeSetByAdminWithTheSameValue`, `testGetEmptyDocumentsIfNoDocumentEngine` and `testCannotSetDocumentWithoutEngine` (both in `an_unattached_token_reads_empty_and_rejects_writes`). Skipped: the three `Initializable` tests (Soroban constructs once at deploy; no proxy `initialize` to call) and `testAdvertisesERC1643Interface` (no ERC-165 introspection) |
| `common/HolderListModuleCommon.js` | — | — | **skipped — omitted module.** No spec item requires holder enumeration and we maintain no registry (divergence D-15) |
| `common/CMTATIntegrationCommon.js` | several | `cmtat_integration_common.rs` | **ported** — 3 of 4 real and passing; 1 skipped on ERC-165 interface introspection, which Soroban has no counterpart for. `testCMTATIntegration`'s `crosschainMint` tail is not ported (cross-chain is out of scope) and the omission is stated on the test rather than left implicit |
| `common/MetaTxModuleCommon.js` | — | — | **skipped — platform.** ERC-2771 meta-transactions. Soroban's answer is fee-bump and sponsorship at the protocol level; gasless is not one of the 42 |
| `common/MetaTxMsgDataCommon.js` | — | — | **skipped — platform.** As above |
| `common/PermitModuleCommon.js` | — | — | **skipped — platform.** ERC-2612 permit is an EVM signature scheme; Soroban authorisation is native and SEP-41 has no counterpart |
| `common/MulticallModuleCommon.js` | — | — | **skipped — platform.** Soroban batches natively; our batch functions are tested directly |
| `common/ERC20CrossChainModuleCommon.js` | 41, 42 | `erc20_cross_chain_module_common.rs` | **ported** — 14 of 32 real and passing: the `burn sender tokens` and `burnFrom` contexts, against SEP-41's `burn` (`burner_self`) and `burn_from` (`burner_from` on the spender), divergence D-4. 18 skipped as out of scope: the three cross-chain contexts, `crosschainMint` and `crosschainBurn` (divergence D-63). Refusals carry our errors, and a deactivated token reports `Deactivated` where the reference's modifier reports the pause |
| `common/CCIPModuleCommon.js` | — | — | **skipped — out of scope.** Chainlink CCIP integration |

### `ERC7551ModuleCommon.js` is a document suite, not an enforcement one

**It tests no enforcement at all.** `ERC7551Module.sol` exposes
`setMetaData`, `metaData`, `termsHash` and a two-argument
`setTerms(bytes32 hash, string uri)` overload — the ERC-7551 *document*
interface. It is bundled with the enforcement suites only because
`test/deployment/erc7551/deploymentERC7551Upgradeable.test.js` imports all three
for one deployment variant.

That surface is document surface, so it is covered with the ERC-1643 document
registry, in `erc7551_module_common.rs`. The
three-argument `setTerms(name, uri, hash)` is ported separately, in
`extra_info_module_common.rs`: that is `ExtraInformationModule`, a different
Solidity module, and the two should not be conflated.

Three facts the port depends on, read from `ERC7551Module.sol` directly:

- **`termsHash()` is a pure accessor** — the reference's entire body is
  `return terms().doc.documentHash;`, over a field our `Document` already
  carries.
- **`metaData` is genuinely new state**, not a duplicate of `information`: the
  reference keeps it in `ERC7551Module`'s own ERC-7201 slot, separate from
  `ICMTATBase.information`, which `extra_info_module_common.rs` covers.
- **The two-argument `setTerms` is a deliberate partial update** — it changes
  uri and hash while *preserving* the document name, because "forwarding an
  empty name through `_setTerms` would silently erase a name set through the
  {ICMTATBase-setTerms} overload". Soroban's lack of overloading means it needs
  its own name; that behaviour must survive the rename.

### The two document suites

Read at `658672f1`.

**`DocumentModuleCommon.js` is 13 tests.** It covers set, update,
remove, the two events with their payloads, the zero-name rejection, the
missing-document rejection, the swap-and-compact path, `getAllDocuments`, and —
load-bearing — `testCanGetNullValueIfNoDocument`, which asserts that reading an
unregistered name returns empty values and **does not revert**. That last one
disagrees with OpenZeppelin's Soroban `doc_manager`, which panics
`DocumentNotFound` (divergence D-45).

**`DocumentModuleSetDocumentEngineCommon.js` is 10 tests.** The registry is a
separate deployable, so this suite tests the topology we have. It is also the
suite that shows what CMTA's external-engine shape actually is:

> `DocumentEngineModule.sol` keeps **the whole ERC-1643 surface on the token** —
> `getDocument`, `getAllDocuments`, `setDocument`, `removeDocument` — and
> forwards each to the engine, adding `documentEngine()` / `setDocumentEngine()`.
> It re-emits `DocumentUpdated` and `DocumentRemoved` **on the token's own
> address**, with a source comment giving the reason: *"ERC-1643 is a
> per-contract interface and integrators subscribe to the token that exposes
> {setDocument}; without this re-emission the update would only be observable on
> the engine's address."* `testTokenReEmitsStandardDocumentEvents` asserts it.

So "the registry is external" does not by itself say whether the token keeps a
document surface, and CMTA's answer to that is *yes, all of it*. Ours keeps it
too, forwarding all of it.


## A.1 Which profile each suite runs in

Three profiles, matching the three deployables:

```
cargo test -p cmtat-token                                             full
cargo test -p cmtat-token --no-default-features --features standard   standard
cargo test -p cmtat-token --no-default-features                       light
```

**The default is "every profile".** A suite appears below only if it is gated,
so this table is a list of exceptions rather than a classification of all 41 —
and a suite that stops appearing here has been widened to every variant, which
should be a deliberate change with a reason.

### Whole suites, gated at the declaration in `tests/reference.rs`

| Suite | Runs in | Why |
| --- | --- | --- |
| `erc20_enforcement_module_common.rs` | standard, full | `ERC20EnforcementModule` — `CMTATBaseCommon` inherits it, `CMTATBaseCore` does not |
| `erc20_enforcement_erc7551_module_common.rs` | standard, full | same module, ERC-7551 event shapes |
| `validation_module_common.rs` | standard, full | `ValidationModuleCommon.js`, the rule-engine variant. **The reference splits this itself** — `validation_module_common_core.rs` is the port of `ValidationModuleCommonCore.js`, `CMTATBaseCore`'s half, and runs in every profile |
| `validation_module_set_rule_engine_common.rs` | standard, full | the rule-engine setter |
| `rule_engine_spender_dispatch_common.rs` | standard, full | drives a bound engine |
| `document_module_common.rs` | standard, full | ERC-1643 forwarding |
| `erc7551_module_common.rs` | standard, full | the ERC-7551 document surface |
| `debt_module_common.rs` | **full only** | items 33-36 |

And in `tests/conformance.rs`: `conformance/validation.rs` is standard-and-full
(items 21-23 need an engine bound), `conformance/debt.rs` is full only.

### Suites that are split test by test

These run in every profile, with named tests gated because they reach for
surface a thinner variant lacks. The gate is on the individual `#[test]`.

| Suite | Gated tests | Feature |
| --- | --- | --- |
| `erc20_mint_module_common.rs` | 6 — the rule-engine spender-propagation context | `standard` |
| `erc20_burn_module_common.rs` | 5 — same, plus `burn_and_mint` operator propagation | `standard` |
| `erc20_cross_chain_module_common.rs` | 2 — `burn_from`'s spender propagation to a rule engine | `standard` |
| `cmtat_integration_common.rs` | 2 — the integration walk touches `information` | `standard` |
| `extra_info_module_common.rs` | 2 — `information`; `token_id` and `terms` run in Light too (D-57, D-67) | `standard` |
| `conformance/attributes.rs` | 1 — `information` | `standard` |
| `conformance/enforcement_optional.rs` | 19 — items 37-40, except item 37's `forced_burn` consent test | `standard` |
| `conformance/snapshot.rs` | 1 — records total, not active, balance | `standard` |
| `conformance/distribution.rs` | 1 — schedules against a debt attribute | `debt` |
| `tests/scaffold.rs` | 15 `standard`, 3 `debt` — the authorisation matrix |  |
| `tests/preflight.rs` | 3 — engine notification, partial freeze | `standard` |
| `tests/rule_engine_stack.rs` | whole binary | `standard` |

### What no gate can check

That a gate is **deserved**. Gating a suite that would have compiled in Light
narrows coverage silently, and a module that is not compiled leaves nothing to
assert against. `gates_name_real_features_and_the_full_profile_runs_everything`
checks that every gate names a real feature, that the full profile skips
nothing, and prints each reduced profile's skip list — it cannot check the
judgement. **This table is the record that carries that risk**, which is why
widening a `#[cfg]` belongs in review and in a row here.

## A2. Snapshot behaviour suites — `CMTA/SnapshotEngine`, `test/ERC20SnapshotModuleCommon/`

**Pinned reference:** `CMTA/SnapshotEngine` at **v0.5.0**, commit `aa08935`
(2026-06-09) — a different repository and a different pin from §A. Ported
modules for items 15-20 name *this* commit, not CMTAT's.

### Why the port source is `SnapshotEngine`, not CMTAT

Items 15-20 port from `CMTA/SnapshotEngine` rather than CMTAT's
`test/common/SnapshotModuleCommon/`. Three facts settle it, all read
at the pinned commits:

- **`SnapshotEngine`'s suites cover the larger surface.** CMTAT's deploy
  `CMTAT/contracts/mocks/SnapshotEngineMock.sol`, whose base
  `mocks/library/snapshot/SnapshotModuleBase.sol` has no `poke()`, no
  `snapshotExists`, no `snapshotBalanceOfExact` / `snapshotTotalSupplyExact`,
  and no `SnapshotMaterialized` event. All five exist in `SnapshotEngine`
  v0.5.0.
- **`SnapshotEngine`'s suite is a strict superset.** Every CMTAT snapshot test
  appears there under the same name, plus `…CommonExact.js` and
  `…CommonMaterialized.js`. The single exception is
  `testCanReturnTheRightAddressIfSet`, which asserts the token's
  `snapshotEngine()` address accessor. The token exports `snapshot_engine`, and
  that accessor is covered by `snapshot_set_engine.rs`'s
  `test_can_be_set_by_admin`, through the richer
  `SnapshotModuleSetSnapshotEngineCommon.js` suite; the row at §A is the one to
  read.
- **CMTA ships two shapes, and we build the external one**.
  `contracts/base/CMTATInternalSnapshotBase.sol` mixes the scheduler
  into CMTAT and declares `SNAPSHOOTER_ROLE` on the token, and
  `test/CMTATStandaloneSnapshot.test.js` runs the common suite with
  `this.transferEngineMock = this.cmtat`. But spec §4.1 names only the external
  engine, and in CMTAT v3.3.0-rc3 no production deployment variant exposes
  snapshot scheduling on the token at all — the two files that do are both under
  `contracts/mocks/`.

### One test taken from CMTAT's copy

*"can remove a random snapshot with the snapshoter role"* is ported from CMTAT's
copy of the suite: five snapshots are scheduled, the third is unscheduled, and
`[t1, t2, t4, t5]` remain.

| Reference file | Spec items | Our module | Status |
| --- | --- | --- | --- |
| `ERC20SnapshotModuleCommon/ERC20SnapshotModuleCommonScheduling.js` | 15 | `snapshot_scheduling.rs` | **ported** — all 11 tests real and passing. Two contexts: `scheduleSnapshot` (append-only) and `scheduleSnapshotNotOptimized`, exported here as `schedule_snapshot_not_optimized` (naming divergence, behaviour identical). The reference's three distinct ordering errors collapse onto our single `SnapshotTimeNotOrdered`; noted in the file header, with queue-state assertions and a unit triple compensating for the lost discrimination |
| `ERC20SnapshotModuleCommon/ERC20SnapshotModuleCommonRescheduling.js` | 16 | `snapshot_rescheduling.rs` | **ported** — all 11 tests real and passing, including `reverts_if_no_snapshot_exits` (reference title kept), which pins `NoSnapshotScheduled` against the empty registry rather than `SnapshotNotFound` |
| `ERC20SnapshotModuleCommon/ERC20SnapshotModuleCommonUnschedule.js` | 17 | `snapshot_unschedule.rs` | **ported** — all 12 tests real and passing, across `unscheduleLastSnapshot` and `unscheduleSnapshotNotOptimized` (exported as `unschedule_snapshot_unoptimized` — the reference's name is 33 bytes, one over Soroban's ceiling). One test follows CMTAT's copy, per the note above. Pins the reference's own asymmetry: the last-only form guards the empty registry explicitly (`NoSnapshotScheduled`), the generic form does not and surfaces `SnapshotNotFound` from its search |
| `ERC20SnapshotModuleCommon/ERC20SnapshotModuleCommonGetNextSnapshot.js` | 18 | `snapshot_get_next.rs` | **ported** — all 3 tests real and passing; 1 skipped with a reason. The fourth is taken from **CMTAT's** copy of this suite: `testCanReturnTheRightAddressIfSet`, which the reference runs only when the engine was set at deployment (`definedAtDeployment`) — none of its snapshot deployments does, and ours is attached by a later `set_snapshot_engine` — so it is skipped here as there, with the real assertion against `snapshot_engine` as its body. Its provenance is stated in the file header — it is the one place a test in a `SnapshotEngine`-pinned file comes from elsewhere |
| `ERC20SnapshotModuleCommon/ERC20SnapshotModuleCommonExact.js` | 19-20 | `snapshot_exact.rs` | **ported** — all 3 tests real and passing. **Not in CMTAT's suite at all.** `snapshotExists`, and the `…Exact` reads that reject a timestamp that was never a scheduled snapshot instead of silently resolving it to the current value |
| `ERC20SnapshotModuleCommon/ERC20SnapshotModuleCommonMaterialized.js` | 15-20 | — | **skipped — design.** All 3 tests exercise `poke()` and `SnapshotMaterialized`, and neither has a counterpart here: we keep no materialisation pointer, recomputing the eligible snapshot on each write, so there is nothing for `poke()` to advance and no moment at which the event could fire (divergence D-9). **Not in CMTAT's suite at all** |
| `ERC20SnapshotModuleCommon/global/ERC20SnapshotModuleZeroPlannedSnapshot.js` | 15-20 | `snapshot_zero_planned.rs` | **ported** — 1 test real and passing. Cannot detect a wrong stamp: with no snapshot scheduled there is nothing to stamp against (see the Multiple row) |
| `ERC20SnapshotModuleCommon/global/ERC20SnapshotModuleOnePlannedSnapshotTest.js` | 15-20 | `snapshot_one_planned.rs` | **ported** — all 3 tests real and passing. Also cannot detect a wrong stamp: with a single snapshot already passed and nothing pending, the last scheduled slot *is* the eligible one, so the naive implementation passes this whole file (see the Multiple row) |
| `ERC20SnapshotModuleCommon/global/ERC20SnapshotModuleMultiplePlannedTest.js` | 15-20 | `snapshot_multiple_planned.rs` | **ported** — all 4 tests real and passing, and **this is the load-bearing file of the whole snapshot port**. It is the only reference suite that schedules several snapshots and advances past only the first, creating the one state in which "latest scheduled" and "most recently passed" differ. Stamping with the last scheduled slot instead of the eligible one fails 3 of its 4 tests, and passes every other reference suite. Do not simplify its assertions — the "values now" check, not the check at the snapshot time, is what bites |
| `ERC20SnapshotModuleCommon/registerSnapshotCommonSuites.js` | — | — | `n/a` — suite registry |
| `ERC20SnapshotModuleCommon/ERC20SnapshotModuleUtils/*.js` | — | — | `n/a` — helpers (`checkArraySnapshot`, the authorization assertion) |

Nine behaviour files, **51 tests** — 48 to port, 3 skipped with a reason.
**Complete.** The four scheduling suites (37 tests) carry the one
cross-sourced skip described in the GetNextSnapshot row; the three `global/`
files and `…CommonExact.js` are 11 tests. **48 real and passing, 3
skipped with a recorded reason** — the whole `SnapshotEngine` behaviour suite. The repository's remaining test files
(`ERC20SnapshotModule.test.js`, `CMTATSnapshot.test.js`,
`CMTATStandaloneSnapshot.test.js`, `ERC20SnapshotModuleOwnable2Step.test.js`,
`SnapshotEngineDeploy.test.js`, `CMTATInternalSnapshotBase.behavior.js`) are
variant runners in the sense of §B — they apply the nine suites to a deployment
shape — with the exception of `CMTATInternalSnapshotBase.behavior.js`, whose
three tests assert only that the internal variant still forwards `approve`,
`transferFrom` and the metadata accessors to the CMTAT base. That is
inheritance plumbing with no Rust counterpart; **skipped — platform**.

## B. Variant runners — `deployment/`, `proxy/`, `standard/`

The remaining 80 files apply the §A suites to a specific deployment variant.
They do not carry behaviour of their own, so there is nothing to port file by
file.

We ship **three** deployment variants, and the §A
suites run **once per variant**. So what the runners in `deployment/light/`,
`deployment/debt/` and the `CMTATStandardStandalone` root express — *this subset
of the behaviour suites applies to this variant* — is expressed here too, by
Cargo features rather than by a file per runner. There is no file-by-file port
because we do the same thing by another mechanism.

**This is part of the equivalency argument.** A runner's whole content is the
pairing of a variant with the suites that apply to it, and §A.1 above is that
pairing, checked by the compiler and by
`gates_name_real_features_and_the_full_profile_runs_everything` rather than
asserted in prose.

Two groups are skipped for a stronger reason than redundancy:

- **`proxy/**` and `deployment/*UUPS*`, `deployment/*Upgradeable*`** — proxy and
  UUPS deployment. Soroban upgrades wasm natively, preserving contract id and
  storage, so none of the Solidity proxy machinery exists here.
- **`standard/modules/MetaTx*`** — meta-transactions, as in §A.

`test/utils.js` and `test/deploymentUtils.js` are helpers (`n/a`); their
role-constant definitions were consulted when mapping role ids in
`cmtat-types::roles`.

## A3. Distribution — `CMTA/IncomeVault`, `test/`

**Pinned reference:** `CMTA/IncomeVault` at `7786360`.

### Why this section reads differently from §A and §A2

`IncomeVault` is **not** the reference. CMTA's equivalency criteria attach one
note to items 27-32: *"No direct CMTAT Solidity equivalent is currently defined
for these items; they are implementation-specific."* It is a separate
repository, outside CMTAT.

So the obligation to port does not attach the way it does to `CMTAT` and
`SnapshotEngine`: there is no intended behaviour here that we are bound to
reproduce. **The section exists anyway**, because the case for porting is that
*"contracts encode what was implemented; tests encode what was intended"* — and
these 33 tests show why a vault needs a pause (see the section below).

What follows is therefore an accounting of all 33, not a port: which behaviours
our suite already covers equivalently, which we deliberately do not have, and
why. No test file was translated line by line, and none should be without a
reason to.

| Reference file | Tests | Ours | Status |
| --- | --- | --- | --- |
| `IncomeVault.t.sol` | 8 | `distribution-vault/src/test.rs`, `conformance/distribution.rs` | **accounted** — 7 covered equivalently (claim with one holder and with two, claim refused before claims open, claim refused past the deadline, claim refused with no deposit — ours as `ClaimsNotOpen`, since an unfunded distribution can never reach `Open` — `testHolderCannotClaimIfPaused`, as `pause_halts_every_path_that_moves_settlement_tokens_out`, and `testHolderCannotClaimIfHolderAddressIsFrozen`, which freezes the holder on the vault itself after claims open, as `a_holder_excluded_after_open_is_refused_and_the_rate_does_not_move`, item 28's flag being our per-address refusal). 1 not applicable: `...IfTooEarly` (unreachable — `open_claims` cannot run before the record date, so there is no too-early window to test) |
| `IncomeVaultBatch.t.sol` | 5 | — | **not applicable** — all 5 exercise `claimDividendBatch`. Claiming several distributions in one call is not one of the 42 items and is not offered |
| `IncomeVaultRestricted.t.sol` | 12 | `distribution-vault/src/test.rs` | **accounted** — 8 covered equivalently: the deposit role can deposit, a time-scoped withdraw (our `reclaim`), and all six `testCannotAttacker*` role-rejection cases, which our three-test-per-gate matrix covers more strictly (right role succeeds, a different role fails, and the failing role is deliberately not `ADMIN`). 4 not applicable: `testAdminCanWithdrawAll` (no `withdrawAll` — recovery here is `reclaim`, per distribution), `testCanAdminSetStatusClaim` / `testCanAdminUnsetStatusClaim` (`open_claims` is one-way), `testCanAdminSetTimeLimitToWithdraw` (our deadline belongs to one distribution and cannot be changed once set, not a mutable contract-wide variable) |
| `RuleEngineIntegration.t.sol` | 8 | — | **not applicable** — the vault's own rule engine, deliberately not carried. Our `RuleEngine` hooks are typed against the bound CMTAT token (`can_transfer(token, from: AccountSnapshot, to: AccountSnapshot, amount, kind)`), so asking them about a *settlement*-token movement would feed the engine an amount in the wrong asset and account snapshots describing the wrong ledger, corrupting any stateful rule. Reason recorded in `reference-divergence.md`, "The vault and `IncomeVault`" |

### Halting claims: the vault's pause

`testHolderCannotClaimIfPaused` asserts that a paused vault refuses claims —
`IncomeVault` calls `__Pausable_init_unchained()` and exposes `pause()`.

`IncomeVault` has three ways to halt claims: `pause()` stops everything,
`setStatusClaim(time, false)` closes one record date, and a rejecting rule
blocks an individual payout. A vault with none of them cannot stop claims by any
means once `open_claims` has run until the `claim_deadline` passes, and cannot
stop a distribution created with no deadline at all — an unacceptable state for
a contract custodying a third party's assets. CMTAT's own Pause module is
*mandatory* (items 6-8) for exactly this reason, though it governs the token
rather than a vault.

**Ours is `distribution-vault/src/pause.rs`**: a `PAUSER`-gated
`pause` / `unpause` / `paused`, mirroring `cmtat-token/src/pause.rs` down to the
error and event names. It halts the paths that move settlement tokens out —
`claim`, `distribute`, `distribute_best_effort`, `reclaim` — and `open_claims`
and `set_claim_deadline`, and deliberately leaves `deposit` and the other
administrative calls open, because the invariant worth having is "while
paused, no settlement token leaves the vault", not "nothing happens": value
entering is not the hazard, and an operator must still be able to repair the
configuration that caused the pause.

This is the case for porting in practice: `IncomeVault`'s tests show that a
vault needs this.

## A4. Rules — `CMTA/Rules` and `CMTA/RuleEngine`

**Pinned references:** `CMTA/Rules` at **v0.6.0**, commit `283efe7`;
`CMTA/RuleEngine` at **v3.0.0-rc6**, commit `ca75429`. The ports live beside
the code they test, as the `ref_` tests in `contracts/rule-whitelist/src/test.rs`
and `contracts/rule-conditional-transfer/src/test.rs`, one Rust test per
reference `test*` name. `scripts/reference-status.sh` reads only
`cmtat-token`'s suite, so the counts below come from
`cargo test -p <rule> ref_`.

Three directories of `CMTA/Rules` cover the two rules built here. Six of their
32 files are ported; the table accounts for the rest.

**`test/RuleWhitelist/`** (18 files, 91 tests) → `rule-whitelist`

| Reference file | Tests | Status |
| --- | --- | --- |
| `RuleWhitelist.t.sol` | 18 | **ported** — 11 passing, 7 ignored with a reason: 2 on the ERC-1404 restriction-code interface (the rule answers through `cmtat_types::Rule`'s boolean gates), 3 on the `contains` and `isVerified` aliases and the `listedAddressCount` view, which are not exported, and 2 on the spender check (divergence D-30) |
| `RuleWhitelistAdd.t.sol` | 8 | **ported** — 6 passing, 2 ignored: Soroban has no zero address |
| `RuleWhitelistRemove.t.sol` | 4 | **ported** — all passing |
| `RuleWhitelistDeployment.t.sol` | 2 | **ported** — 1 passing, 1 ignored: the zero address as owner |
| `WhitelistWrapper.t.sol`, `CMTATIntegrationWhitelistWrapper.t.sol`, `RuleWhitelistWrapperRuleEngineIntegration.t.sol`, `AccessControl/RuleWhitelistWrapperAccessControlRoleMembers.t.sol`, `Ownable/RuleWhitelistWrapperOwnable2Step.t.sol` | 35 | **skipped** — no `RuleWhitelistWrapper` is built (the assessment's Aggregated whitelists row is `n`) |
| `AccessControl/RuleWhitelistAccessControl.t.sol`, `AccessControl/RuleWhitelistAccessControlOZ.t.sol`, `AccessControl/RuleWhitelistAccessControlRoleMembers.t.sol` | 9 | **skipped** — the rule manages no roles itself: its roles come from the built-in owner or a role provider, so there is no `grantRole`, `revokeRole` or member list to test. The role gate on adding and removing is tested in the rule's unit tests |
| `Ownable/RuleWhitelistOwnableAccessControl.t.sol`, `Ownable/RuleWhitelistOwnable2Step.t.sol` | 1 | **skipped** — one deployment, owner plus optional role provider, in place of the reference's AccessControl, Ownable and Ownable2Step variants |
| `Ownable/RuleWhitelistOwnableCheckSpender.t.sol` | 1 | **skipped** — no spender check (divergence D-30) |
| `CMTATIntegration.t.sol`, `CMTATRuleEngineIntegration.t.sol`, `RuleEngineIntegration.t.sol` | 13 | **not ported** — the token, engine and rule together are tested end to end in `cmtat-token/tests/conformance/validation.rs` (item 23) and `rule_engine_stack.rs`, written from the spec rather than from these files |

**`test/RuleConditionalTransferLight/`** (8 files, 45 tests) and
**`test/RuleConditionalTransferLightMultiToken/`** (6 files, 29 tests) →
`rule-conditional-transfer`

| Reference file | Tests | Status |
| --- | --- | --- |
| `RuleConditionalTransferLightUnit.t.sol` | 10 | **ported** — 7 passing, 3 ignored: the zero address as owner, and 2 on the reference's `bindToken`, which this rule does not have (it binds one executor; approvals are keyed by token) |
| `RuleConditionalTransferLightMultiToken.t.sol` | 5 | **ported** — 1 passing, 4 ignored: 3 on `approveAndTransferIfAllowed`, which cannot run on Soroban (divergence D-69), and 1 on `bindToken` |
| `RuleConditionalTransferLightApproveAndTransfer.t.sol` | 7 | **skipped** — the same helper (D-69) |
| `TransferHashPreimage.t.sol` | 4 | **skipped** — pins the keccak preimage of the reference's approval key. Ours is a typed storage key, `ApprovalCount(token, from, to, amount)`, with no hash to reproduce |
| `RuleConditionalTransferLightAccessControlRoleMembers.t.sol`, `Ownable/RuleConditionalTransferLightOwnable2StepAccessControl.t.sol`, `Ownable/ConditionalTransferOwnable2StepBindingAuthorization.t.sol` | 10 | **skipped** — as for the whitelist: no roles managed in the rule, and one deployment in place of the Ownable variants |
| `RuleConditionalTransferLightBindRuleEngine.t.sol`, `RuleConditionalTransferLightRuleEngineIntegration.t.sol`, `CMTATIntegrationDirectMultiToken.t.sol`, `MultiTokenGuardReverts.t.sol`, `MultiTokenPreflightView.t.sol`, `MultiTokenSurface.t.sol`, `RuleConditionalTransferLightMultiTokenRuleEngineIntegration.t.sol` | 38 | **not ported** — binding, engine integration and the multi-token surface are tested in the rule's unit tests, in `conformance/validation.rs` (items 21–22) and, for a rule attached without an engine, in `rule_engine_stack.rs`, all written from the spec and from our rule-engine design rather than from these files. Three tests here exercise `approveAndTransferIfAllowed` (one in `BindRuleEngine`, two in `MultiTokenGuardReverts`) and would be skipped under D-69 |

**`CMTA/RuleEngine`** (30 files, 277 tests): **not ported**. The engine's behaviour is tested by
`contracts/rule-engine/src/test.rs` and by the token's end-to-end tests above.

**Totals for the ported files:** `rule-whitelist` 32 tests, 22 passing and 10
ignored; `rule-conditional-transfer` 15 tests, 8 passing and 7 ignored. Every
ignored test carries a `platform:` reason.

## Coverage

**§A — `CMTA/CMTAT` at `658672f1`:**

| | Count |
| --- | --- |
| Reference test files at the pinned commit | 121 |
| Behaviour suites (`test/common/`) | 41 |
| Ported | **21** |
| In progress | **0** |
| Skipped with a recorded reason | **12** |
| Helpers (`n/a`) | 1 |
| Superseded — ported from `SnapshotEngine` instead (§A2) | 7 |
| Not started | **0** |

**§A2 — `CMTA/SnapshotEngine` at `aa08935`:**

| | Count |
| --- | --- |
| Behaviour suites (`test/ERC20SnapshotModuleCommon/`) | 9 |
| Ported | 8 |
| Skipped with a recorded reason | 1 |
| Helpers (`n/a`) | 2 |
| Not started | 0 |

Counts cover §A and §A2 only, and count **reference files**, not tests.

The 21 ported reference files of §A land in 20 Rust files, because both
document suites share `document_module_common.rs`.

**Individual tests across §A's 20 ported files: 275 real and passing, 58
skipped with a reason** (333 total), measured from the tree rather than
accumulated by hand — `cargo test -p cmtat-token --test reference`, counting
every test outside the eight §A2 snapshot files. §A2 adds 48 real and 1 skipped
across 8 files.

⚠ **`reference-status.sh` checks these three totals against the tree.** Read
the script output rather than trusting the sentence.

Of §A's **58**, **none is outstanding work except one**, and the split is worth
stating precisely because it is the sentence the equivalency argument turns on:

| | Count | |
| --- | --- | --- |
| **Platform-impossible** | **30** | 15 need a zero `Address` Soroban does not have (including three `canTransfer(ZERO_ADDRESS, …)` pre-flight cases); 6 need a `data`/reason parameter with no SEP-41 counterpart; 3 need ERC-165 introspection; 5 need a proxy `initialize` or a constructor-time snapshot engine, which a contract constructed once at deploy does not have; 1 the reference itself skips for this deployment variant |
| **Deliberate divergence** | **9** | 6 D-25 — a rule's rejection is a `bool`, not an ERC-1404 restriction code, so `detectTransferRestriction` / `messageForTransferRestriction` have nothing to assert against; 3 D-22 — an empty batch is a no-op, as in OpenZeppelin's RWA token |
| **Out of scope** | **18** | the three cross-chain contexts of `ERC20CrossChainModuleCommon.js`, `crosschainMint` and `crosschainBurn` (divergence D-63) |
| **Actionable** | **1** | `batch_balance_of`, which is not SEP-41 and is not built |

§A2's one skip is `test_can_return_the_right_address_if_set`, which the
reference itself skips for these deployments (the materialisation suite,
divergence D-9, is a skipped file, not ignored tests). The whole port stands at
**59 skips**: 58 in §A plus 1 in §A2, measured by `./scripts/reference-status.sh`
and matching the 59 that `cargo test --test reference` reports ignored.

The category split is read from the `#[ignore]` reasons in the tree, and **no
gate checks it:** `reference-status.sh` parses only the totals sentences
above, and this table is prose in a shape its regex does not match.
