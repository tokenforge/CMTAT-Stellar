# CMTAT Equivalency Assessment Criteria

**Assessment.** A filled copy of CMTA's equivalency assessment template, for CMTAT-Stellar. The
template is CMTA's, published under MPL-2.0 at
<https://github.com/CMTA/CMTAT-equivalency-assessment> (`bac6380`). Its text
and its pre-filled cells are carried over unchanged. This repository adds the
cells and prose prompts the template leaves blank, the architecture diagram, two
compliance tables for the further variants, and the paragraphs marked
**Assessment** with what follows them. The template's relative link to its
changelog resolves only in the template's own repository:
<https://github.com/CMTA/CMTAT-equivalency-assessment/blob/bac6380/CHANGELOG.md>.

## Table of Contents

- [Document Version](#document-version)
- [Metadata](#metadata)
- [How to Use This Document](#how-to-use-this-document)
- [General Note](#general-note)
- [Warning](#warning)
- [Architecture](#architecture)
  - [Underlying ledger](#underlying-ledger)
  - [Smart contract layer](#smart-contract-layer)
  - [Layer of each CMTAT module](#layer-of-each-cmtat-module)
- [Summary](#summary)
  - [Scope of the count](#scope-of-the-count)
  - [Answer values](#answer-values)
  - [Compliance table](#compliance-table)
- [CMTAT Function Equivalency Table](#cmtat-function-equivalency-table)
  - [Token Attributes](#token-attributes)
    - [Token module](#token-module)
  - [Pause module (mandatory)](#pause-module-mandatory)
    - [Enforcement](#enforcement)
    - [Transfer restriction (optional)](#transfer-restriction-optional)
    - [Access Control](#access-control)
    - [Snapshot (optional)](#snapshot-optional)
    - [Dividend (optional)](#dividend-optional)
    - [Credit Events (optional)](#credit-events-optional)
  - [Debt (optional)](#debt-optional)
- [Guideline for New Blockchain Implementations](#guideline-for-new-blockchain-implementations)
  - [Freeze](#freeze)
  - [Restriction (optional)](#restriction-optional)
  - [Version](#version)
  - [CMTAT Extended](#cmtat-extended)
  - [Forced Burn and Forced Transfer](#forced-burn-and-forced-transfer)
  - [Implementation Details](#implementation-details)
  - [Self-Burn](#self-burn)
  - [Cross-Chain Bridge Support](#cross-chain-bridge-support)
  - [Privacy and Confidentiality](#privacy-and-confidentiality)
- [Supplementary features](#supplementary-features)
- [Conclusion](#conclusion)
- [Reference](#reference)

## Document Version

Two distinct versions MUST be distinguished: the version of **this template**, as published by CMTA, and the version of the **filled assessment** produced for the implementation being approved.

| Version | Value |
|---|---|
| Template version — this document, as published by CMTA; pre-filled, MUST NOT be modified by the author of an assessment | `v0.4.0` |
| Assessment version — the filled document, set by its author | `v0.1.0` |

> Every assessment MUST fill this table, so that it records both the template it originates from and its own version. Only the second row is for the author to complete: the template version above is pre-filled and MUST be carried over unchanged, since an assessment is produced by filling a copy of this document and the value above **is** the version it was filled from.
>
> An assessment written as a separate report, which reproduces the criteria instead of filling this file, MUST reproduce this table with it.
>
>  The two numbers are independent: a filled assessment MAY be revised — for example after a new release of the implementation being approved — without any change to the template, and a new template version MAY be published without the existing assessments being refilled.
>
> Note:
>
> - versions with the `rc` suffix are draft versions.
> - version before `1.0` are also draft versions
> - both notes above apply to the template version and to the assessment version.
> - the template version MUST always be recorded next to the assessment version: criteria IDs are sequential over the whole document and MAY be renumbered from one template version to the next, so an answer given against an earlier template cannot be read against a later one without checking the [changelog](https://github.com/CMTA/CMTAT-equivalency-assessment/blob/main/CHANGELOG.md).

## Metadata

This section identifies the implementation being assessed. It MUST be completed before the [CMTAT Function Equivalency Table](#cmtat-function-equivalency-table), together with the assessment version in [Document Version](#document-version).

| Field | Value |
|---|---|
| Implementation name | CMTAT-Stellar, in three deployment variants: **Light** (`cmtat-token-light`), **Standard** (`cmtat-token-standard`) and **Standard+Debt** (`cmtat-token-standard-debt`), with seven companion contracts (see [Architecture](#architecture)) |
| Target blockchain or distributed ledger | Stellar, through its smart contract platform Soroban |
| Implementation language | Rust (`no_std`), compiled to WebAssembly, on `soroban-sdk` 28.x |
| Implementation version | `0.1.0`, as returned by `version()` (criterion 6) |
| Source repository and commit | The repository this document is in, at the commit that contains it |
| Assessment date | 2026-12-18 |
| Assessed by | tokenforge GmbH, the implementer: a self-assessment, submitted for review by CMTA |

The *Implementation version* is the version of the token implementation itself, as returned by criterion 6 when that criterion is supported. It is neither the assessment version nor the template version.

**Assessment.** **Three variants, one document.** The token ships as three variants, following CMTAT Solidity's own Light, Standard and Debt split; they are three builds of one Rust library, selected by Cargo features. The template has one *Present* column, so each answer in it is for **Standard+Debt**, the fullest variant. Where Light or Standard answers differently, the *Implementation details* cell says so first, in bold. The [Summary](#summary) gives a compliance table for each variant.

**The evidence.** Every criterion below is backed by tests in the repository: a conformance suite indexed by the specification's item numbers (1–42), the ported CMTAT Solidity test suite, and unit tests. `docs/conformance.md` maps each specification item to its tests and to its criterion ID. On Stellar testnet, two scenarios have been run against all three variants, and their records are in `tools/cli/runs/` (`docs/runbook.md`, appendix). `scripts/run-record-status.sh --require-current` checks that every wasm hash in the newest record of each reproduces from this source. Every exported function of each variant is listed in `docs/abi/{light,standard,standard-debt}.abi`, which the repository's check script (`scripts/check.sh`) verifies against the compiled contracts.

**Where the implementation differs from CMTAT Solidity**, the difference is recorded in `docs/reference-divergence.md` with its reason. The entries are cited below as D-*n*.

## How to Use This Document

- Fill the document in this order: **Architecture** first, then **CMTAT Function Equivalency Table**, then **Summary**, then **Conclusion**.
- Before starting, fill **[Metadata](#metadata)** — what is being assessed — and the assessment version in **[Document Version](#document-version)**, next to the template version the assessment is filled from.
- Use the **[Architecture](#architecture)** to describe the underlying ledger and, if any, the smart contract layer, so that the answers in the tables can be read in the context of the target blockchain.
- Use the **CMTAT Function Equivalency Table** as the fillable assessment checklist. Each criterion MUST be answered with `y`, `partial`, or `n` in the *Present in implementation being approved* column (see [Answer values](#answer-values)).
- Use the **Summary** to give the aggregated compliance result of the implementation being approved with the CMTAT standard.
- Use the **Conclusion** to describe, in broad terms, how the implementation being approved works and where it differs from CMTAT.
- Use **Guideline for New Blockchain Implementations** as reference guidance when designing or mapping non-Solidity implementations.

## General Note

- The listed functionalities are the **minimal set** required for each module.
- The key words "MUST", "MUST NOT", "REQUIRED", "SHOULD", and "MAY" in this document are to be interpreted as described in [RFC 2119](https://www.rfc-editor.org/info/rfc2119) and [RFC 8174](https://www.rfc-editor.org/info/rfc8174).

## Warning

An implementation MAY satisfy the CMTAT standard while still failing to meet the criteria required for tokenized shares under Swiss law at the underlying-ledger level. In particular, compliance with CMTAT does not, by itself, demonstrate that decentralization-related legal criteria are satisfied.

## Architecture

> This section MUST be completed **before** the [CMTAT Function Equivalency Table](#cmtat-function-equivalency-table), right after the [Metadata](#metadata). It describes the platform on which the implementation being approved runs, so that a reader can follow the answers given in the tables without prior knowledge of the target blockchain.
>
> CMTAT Solidity assumes an EVM ledger: an account-based state, a token implemented as a single smart contract holding every balance, and roles enforced by that contract. On another ledger, a criterion MAY be satisfied by a different layer — a native feature of the ledger, a smart contract, or an off-chain component — and a reader cannot judge an answer without knowing which. This section records that context once, so that the tables do not have to repeat it criterion by criterion.
>
> The **underlying ledger** is the main point of this section and MUST always be described. The **smart contract layer** MUST be described when the implementation being approved relies on smart contracts, and MUST otherwise be stated as absent.
>
> Each of the two is described twice: first in a general description written as prose, which explains how the layer works as a whole, then in a table, which records the specific aspects the criteria depend on. The description gives the reader the overall picture; the table is the reference to come back to while reading the criteria.
>
> An architecture diagram SHOULD be included, showing the ledger, the smart contracts (if any), the external components, and the actors holding the CMTAT roles.

```mermaid
flowchart LR
  subgraph actors[Actors]
    admin[Issuer admin]
    ops[Role holders:<br/>minter, burner, pauser,<br/>enforcer, forced_transfer, ...]
    holder[Token holder]
  end
  subgraph soroban[Stellar ledger: Soroban contracts]
    token[CMTAT token<br/>Light / Standard / Standard+Debt]
    snap[snapshot-engine]
    re[rule-engine]
    wl[rule-whitelist]
    ct[rule-conditional-transfer]
    vault[distribution-vault]
    docs[document-registry]
    p55[p55-adapter]
    perm[permission55<br/>role provider]
  end
  admin --> token
  ops --> token
  ops2[Role holders on the companions:<br/>snapshooter, whitelist, distribution operator, ...]
  ops2 --> snap
  ops2 --> wl
  ops2 --> ct
  ops2 --> vault
  holder --> token
  holder --> vault
  holder --> ct
  token -- every balance change --> snap
  token -- gate and notify --> re
  re --> wl
  re --> ct
  token -- optional --> p55 --> perm
  token -- ERC-1643 forwarding --> docs
  vault -- reads balances at a snapshot --> snap
  vault -- checks the token's current engine --> token
  snap -- reads live balances --> token
  vault -- pays in --> settle[settlement token]
```

**Assessment.** Every contract except the token is optional, and each is deployed and attached separately. Light cannot attach the rule engine or the document registry.

### Underlying ledger

> Describe how the ledger on which the token is issued works, insofar as it affects the CMTAT criteria.

**General description**

> One to three paragraphs, written for a reader who knows CMTAT Solidity but not the target blockchain. They MUST explain how the ledger works as a whole, and SHOULD cover:
>
> - who runs the ledger, and how a transaction is submitted, ordered, validated and recorded;
> - what an account, an address or a holder is on this ledger, and where the state of the ledger is kept;
> - how a token exists on this ledger: as a native asset, as the state of a smart contract, or as both;
> - the path of a token transfer, from the holder signing it to its final recording.
>
> The description SHOULD point out where the ledger differs most from an EVM ledger, since these are the differences the reader will meet in the criteria.

Stellar is a public, permissionless ledger. Its validators agree on each ledger with the Stellar Consensus Protocol, a federated Byzantine agreement, and close a new ledger about every five seconds. Once a ledger closes, the transactions in it are final; there are no forks to reorganise them. Anyone may submit a transaction to a validator, and the network's protocol settings (resource limits, fees, rent) change only by validator vote.

A holder is an address. An account address (`G…`) is an Ed25519 public key, a contract address (`C…`) identifies a contract, and a muxed address (`M…`) is an account address carrying a 64-bit sub-account id, which exchanges use for customer deposits. Since protocol 20, Stellar runs smart contracts on **Soroban**: WebAssembly contracts whose state is kept in ledger entries owned by the contract. A Stellar token can be a *classic asset*, issued by an account and held through trustlines, or the state of a Soroban contract. **This token is a Soroban contract.** Its balances are contract data entries keyed by the holder's address, and it does not use a classic asset or its Stellar Asset Contract.

A transfer is a transaction that invokes the token's `transfer` function. The holder authorises it by signing an authorisation entry for that exact call, which the contract verifies with `require_auth`. The transaction's source account, which pays the fees, may be someone else. The contract runs its checks and updates the two balance entries, and the call either completes or fails as a whole.

Two differences from an EVM ledger recur in the criteria:

- **State expires unless kept alive.** Every Soroban ledger entry has a time to live. A persistent entry nobody extends is archived: it is not deleted, any account may restore it by paying for the restore, and a transaction cannot use it until it is restored. The token extends an entry whenever a successful call reads or writes it, so a dormant holder's balance, freeze, frozen amount and role grants archive 90–120 days after their last use and are restored on next use. The distribution vault's exclusion flags (criterion 39) archive the same way, 120 days after they were set or last read. On-chain this fails closed: an archived freeze still stops its holder's transfers, and no balance or grant is lost. Off-chain, an archived entry on testnet was still readable, and simulated without a restore, about 63 days past its time to live; full eviction has not been observed. This bears on criteria 8, 21, 25 and 39. The operator keeps the contracts' code and instances, the snapshot history, the token's role grants (criterion 31) and the freezes of the addresses in its account index (criteria 21 and 25) alive with `cmtat-cli refresh` (`docs/runbook.md` §1 and §2); it does not extend balances. Restoring a large code entry needs a fee-bumped transaction only if its rent exceeds a plain transaction's fee field. At mainnet's rate read on 2026-10-14, extending any of these contracts' code to 120 days stayed below that field. A restore pays for the same 120 days, but no restore above the field has been observed (`docs/runbook.md` §1, `docs/security-notes.md` SN-23).
- **There is no zero address.** Soroban's `Address` has no null value, so mint and burn are separate operations rather than transfers from or to `address(0)`, and an unset reference is an `Option`.

**Details**

> Each aspect below SHOULD be answered; an aspect that does not apply MUST be stated as such rather than left blank.

| Aspect | What to describe | Implementation being approved |
|---|---|---|
| Ledger type and governance | Public or private, permissionless or permissioned; who operates the nodes or validators, and who can change the ledger rules. | Public and permissionless. Validators are run by independent organisations, including the Stellar Development Foundation. Protocol upgrades and network settings are adopted by validator vote. |
| Consensus and finality | Consensus mechanism, and whether finality is probabilistic or deterministic; time to finality. | Stellar Consensus Protocol (federated Byzantine agreement). Deterministic finality when a ledger closes, about every five seconds. |
| State model | Account-based, UTXO, eUTXO, object-based or other; where a holder's balance is recorded. | Account-based, with typed ledger entries. A holder's balance is a persistent contract data entry of the token contract, keyed by the holder's address. |
| Native asset support | Whether the ledger offers a native token or asset primitive (for example SPL Token, Stellar asset, Algorand ASA, Cardano native asset), and whether the token being approved uses it. | Stellar offers classic assets, with the Stellar Asset Contract as their SEP-41 interface. **Not used**: the token is a Soroban contract implementing SEP-41, Stellar's token interface standard, itself. |
| Native compliance features | Controls enforced by the ledger itself and available to the issuer (for example freeze, clawback, authorization flags, transfer hooks, issuer-controlled accounts). | Classic assets offer authorisation flags (authorisation required, revocable, clawback). **Not used**, since the token is not a classic asset. Every CMTAT control is enforced by the token contract. |
| Identity and addresses | How addresses are derived (public key, script hash, contract address), whether accounts must be created or opted in before receiving the token, and multi-signature or account-abstraction support. | Account addresses are Ed25519 public keys; contract addresses derive from the deployer and a salt; muxed addresses add a 64-bit id. Receiving the token needs no trustline or other opt-in. Accounts support multi-signature thresholds natively, and a contract can act as an account by implementing `__check_auth` (account abstraction). No on-chain identity layer is used. |
| Transactions and fees | Transaction structure (single call, batched operations, atomicity), who pays the fees, and any limit relevant to the token (size, compute budget, storage rent or deposit). | A Soroban transaction invokes one contract function, which may call other contracts, and is atomic. The source account pays an inclusion fee and a resource fee; a fee-bump transaction lets a third party pay. Each transaction is bounded in CPU instructions, memory, ledger entries read and written, and bytes; a contract's code is at most 131,072 bytes. Ledger entries pay rent to extend their time to live. The batch functions have no length cap; the network limits bound them (D-55). |
| Time source | How time is exposed to the token logic (block timestamp, ledger close time, slot, block height), relevant to the scheduled criteria such as Snapshot and Debt. | The ledger's close time in seconds, `e.ledger().timestamp()`, used by the snapshot engine and the distribution vault; the ledger sequence number, used for times to live and allowance expiry. |
| Data visibility | Whether balances, transfers and token state are public, or confidential to some parties; see also [Privacy and Confidentiality](#privacy-and-confidentiality). | Public. Every ledger entry and every event is readable by anyone. |

### Smart contract layer

> Describe how the token logic runs on the ledger described above. If the implementation being approved uses no smart contract — for example a native asset configured through ledger operations only — state it here and describe instead how the token is configured and administered.

**General description**

> One to three paragraphs explaining how the smart contracts of the implementation being approved work on that ledger. They SHOULD cover:
>
> - how a contract is deployed, called and executed, and how its state is stored;
> - which contracts make up the token, and the role of each;
> - how a call made by a holder or by the issuer reaches the token logic, and which checks it goes through before the state changes;
> - how the contracts use the native features of the ledger, where they rely on them rather than reimplementing them.
>
> The description SHOULD compare the design with CMTAT Solidity, where a single contract holds the balances and enforces the roles, and the rule engine and snapshot engine are optional external contracts.

A Soroban contract is WebAssembly code uploaded once and instantiated with a constructor; the instance has its own address and its own storage. Storage comes in three kinds: *instance* storage, read on every call and used here for the token's attributes, configuration and pause and deactivation flags; *persistent* entries, used for each holder's balance, freeze status, frozen amount, allowances and role grants; and *temporary* entries, not used for token state.

**As in CMTAT Solidity, one contract holds the balances and enforces the roles**: the token, built in one of three variants. The other contracts are optional and attached by the issuer: the **snapshot engine** (criteria 32–37, CMTA's `SnapshotEngine`), the **rule engine** with its **whitelist** and **conditional-transfer** rules (criteria 26–28, CMTA's `RuleEngine` and `Rules`), the **distribution vault** (criteria 38–43, after CMTA's `IncomeVault`), the **document registry** (ERC-1643), and the **p55-adapter**, which lets a `permission55` contract act as the token's role provider. A holder or an issuer calls the token directly; the token checks the caller's authorisation with `require_auth`, then the role, then the operation's guards in a fixed order (see [Conclusion](#conclusion)), and only then changes state, calling the attached engines in the same transaction.

The token relies on the ledger for signature verification, multi-signature and fee payment, and uses none of its native asset features. The distribution vault pays in any SEP-41 token, which may be a classic asset through its Stellar Asset Contract. Where CMTAT Solidity composes modules through inheritance, the Rust code composes them as functions selected at build time; the behaviour is taken from CMTAT Solidity, the structure is not (D-0, D-1).

**Details**

| Aspect | What to describe | Implementation being approved |
|---|---|---|
| Execution environment | Virtual machine or runtime (for example SVM, Soroban, Move VM, Plutus, DAML/Canton), and the implementation language. | Soroban (WebAssembly). Rust, `no_std`, `soroban-sdk` 28.x, built with a pinned `stellar contract build` and a committed `Cargo.lock`, so the deployed bytecode can be reproduced. |
| Components | The contracts, programs or modules that make up the token, and how they are linked (single contract, composition, cross-contract calls, on-chain registry). | Ten deployables: the token in three variants, and seven companion contracts (snapshot engine, rule engine, whitelist rule, conditional-transfer rule, distribution vault, document registry, `permission55` adapter). They are linked by cross-contract calls to addresses the issuer sets. |
| Token state location | Where balances, supply, roles and attributes are stored (contract storage, per-holder accounts, native ledger entries). | In the token contract's storage: attributes, configuration, supply and flags in instance storage; balances, freezes, frozen amounts, allowances and role grants in persistent entries per holder. Snapshots live in the snapshot engine's storage, distributions in the vault's. |
| External dependencies | Libraries, standards and external contracts relied upon (for example a rule engine, a snapshot engine, an oracle, a bridge). | `soroban-sdk` only, as a library. Code adapted from OpenZeppelin `stellar-contracts` (MIT) is attributed in the source. Standards followed: SEP-41 (token interface), OpenZeppelin's RWA token signatures where SEP-41 does not govern, ERC-1643 (documents). Optional external contracts as listed above; no oracle and no bridge. |
| Deployment and ownership | How the token is deployed, which account controls it after deployment, and how administrative rights are transferred. | Uploaded and instantiated from a wasm hash, by stellar-cli's `contract deploy`; the repository itself deploys only in `cmtat-cli`'s test scenarios and archival probe, on testnet and local networks. The constructor sets the admin, an optional role provider, the attributes and the issuer settings. The admin is handed over in two steps with an expiry (`transfer_admin_role`, `accept_admin_transfer`), and can be renounced. |
| Upgradeability | Immutable, proxy, native code upgrade, or redeployment with migration; who can upgrade, and under which control. | The token: native code upgrade, `upgrade(new_wasm_hash, operator)`, which keeps the address and the storage. Admin only, and refused once the token is deactivated (D-6). The companion contracts are immutable and are replaced by redeployment. |

### Layer of each CMTAT module

> Indicate which layer implements each CMTAT module in the implementation being approved, so that each table below can be read in context. Use `ledger` (native ledger feature), `contract` (smart contract layer), `off-chain` (component outside the ledger), a combination of them, or `none` when the module is not implemented.

| CMTAT module | CMTAT Solidity | Layer (implementation being approved) | Comment |
|---|---|---|---|
| Token attributes | `contract` | `contract` | In the token, all variants. |
| Mint and burn | `contract` | `contract` | In the token, all variants. |
| Pause and deactivation | `contract` | `contract` | In the token, all variants. |
| Enforcement (freeze, partial freeze, forced transfer) | `contract` | `contract` | In the token. Light has freeze and forced burn, without partial freeze or forced transfer, as CMTAT Light. |
| Transfer restriction | `contract` — external rule engine | `contract` — external rule engine | `rule-engine` with `rule-whitelist` and `rule-conditional-transfer`. Standard and Standard+Debt; `none` on Light, which cannot attach a rule engine. |
| Access control | `contract` | `contract` | In the token, all variants; optionally an external role provider (`permission55` through `p55-adapter`) replaces the token's own grants. |
| Snapshot | `contract` — external snapshot engine | `contract` — external snapshot engine | `snapshot-engine`, attachable by all three variants (D-58). |
| Dividend | `none` — no CMTAT Solidity module; prototype in [IncomeVault](https://github.com/CMTA/IncomeVault) | `contract` | `distribution-vault`, usable with all three variants. |
| Credit events and debt | `contract` | `contract` | In the token, Standard+Debt only; `none` on Light and Standard. |

##### Note

> This subsection MAY describe what the tables above do not capture: the reasons for the architectural choices, the trust assumptions placed on the ledger operators or on the issuer, and the points where the architecture of the implementation being approved differs most from CMTAT Solidity.

**Assessment.** The architecture follows CMTAT Solidity's: one token contract, with the snapshot engine, the rule engine and its rules as optional external contracts, and the same variant split. Three points differ:

- **The variants are three builds of one library**, each its own deployable contract. Optional modules are chosen when the token is built, not by runtime flags, and each variant's exported functions are fixed in a checked register.
- **The distribution vault is a contract here.** CMTAT Solidity has no dividend module; the vault follows CMTA's `IncomeVault` prototype.
- **Roles can come from an external provider.** With none attached, the token keeps its own role grants, as CMTAT Solidity does; with one attached, grants are managed on the provider, and the token answers role queries from it (D-11).

**Trust assumptions.** The issuer's admin controls the token, including upgrades until deactivation. The ledger's validators are trusted to order and finalise transactions, not with any token authority. Every contract is deployed from a wasm hash: since protocol 28 a contract can also be deployed from an *executable reference* whose owner can replace its code without calling it, and a token deployed that way would not be protected by deactivation or by the admin-only upgrade. stellar-cli's `contract deploy` and `cmtat-cli`'s scenarios deploy from wasm hashes, and `cmtat-cli status` and `refresh` report any contract whose executable is neither a wasm hash nor a Stellar Asset Contract, among those they reach from the token or are named with `--engine` or `--contract`, unless the operator has accepted that exact reference; the distribution vault is checked only when named (`docs/security-notes.md` TA-6).

## Summary

> This section MUST be completed **after** the [CMTAT Function Equivalency Table](#cmtat-function-equivalency-table). It summarizes the compliance of the implementation being approved with the CMTAT standard.

### Scope of the count

The equivalency table contains **61 numbered criteria**:

| Category | Count | IDs |
|---|---:|---|
| Mandatory | 19 | 1–3, 7–11, 14–21, 29–31 |
| Optional | 42 | 4–6, 12–13, 22–28, 32–61 |

Each criterion MUST be counted exactly once. The tables of the [Architecture](#architecture) section describe the platform and are not criteria. The non-numbered tables ([CMTAT Extended](#cmtat-extended), [Implementation Details](#implementation-details), [Cross-Chain Bridge Support](#cross-chain-bridge-support), [Restriction](#restriction-optional), [Privacy and Confidentiality](#privacy-and-confidentiality)) are **not** part of this count; they SHOULD be commented in the [Conclusion](#conclusion) instead.

### Answer values

Each criterion MUST be answered with exactly one of the following values in the *Present in implementation being approved* column:

| Value | Meaning |
|---|---|
| `y` | **Present** — an equivalent feature exists and covers the requirement, even if the name, the signature, or the chain-level mechanism differs from CMTAT Solidity. |
| `partial` | **Partial** — an equivalent feature exists but covers only a part of the requirement, or covers it with a restriction, a different access control model, or different semantics. |
| `n` | **Absent** — no equivalent feature is available in the implementation being approved. |

### Compliance table

| Answer         | Mandatory (19) | Optional (42) |
| -------------- | -------------: | ------------: |
| Present (`y`)  |             18 |            42 |
| Partial        |              1 |             0 |
| Absent (`n`)   |              0 |             0 |

Each column MUST sum to its total: 19 for mandatory criteria, 42 for optional criteria.

An implementation SHOULD be considered equivalent to CMTAT only if **no mandatory criterion is answered `n`**. Any mandatory criterion answered `partial` MUST be justified in the note below.

#### Note

> This subsection MUST explain the figures given in the compliance table, and in particular:
>
> - **every `partial` answer**: which part of the requirement is covered, which part is not, and why (chain-level limitation, legal or business choice, different access control model, feature planned for a later version);
> - **every mandatory `n` answer**: why the requirement cannot be met, and what compensating measure (if any) exists;
> - **optional modules left out by design**: when a whole optional module (for example Dividend, Debt, or Snapshot) is answered `n`, it SHOULD be stated once here rather than criterion by criterion.
>
> Example of an entry:
>
> > *Criterion 17 (Deactivate contract) — Partial: the implementation permanently blocks all transfers and mints, but the account itself cannot be deleted from the ledger, since the chain runtime does not allow it. The deactivated state is irreversible and publicly readable.*

<details><summary>Example of a filled compliance table</summary>

| Answer         | Mandatory (19) | Optional (42) |
| -------------- | -------------: | ------------: |
| Present (`y`)  |             16 |             7 |
| Partial        |              3 |             4 |
| Absent (`n`)   |              0 |            31 |

</details>

**Assessment.**

The table above is for **Standard+Debt**, whose answers fill the tables below. The other two variants:

**Standard:**

| Answer         | Mandatory (19) | Optional (42) |
| -------------- | -------------: | ------------: |
| Present (`y`)  |             18 |            25 |
| Partial        |              1 |             0 |
| Absent (`n`)   |              0 |            17 |

**Light:**

| Answer         | Mandatory (19) | Optional (42) |
| -------------- | -------------: | ------------: |
| Present (`y`)  |             18 |            18 |
| Partial        |              1 |             0 |
| Absent (`n`)   |              0 |            24 |

**No variant answers `n` on a mandatory criterion; each answers criterion 17 `partial`, justified first below.** Four mandatory answers carry a note a reviewer should read:

- *Criterion 17 (Deactivate contract) — `partial`.* Deactivation is permanent for a token deployed from a wasm hash, which is how stellar-cli's `contract deploy` deploys (see the trust assumptions under [Architecture](#architecture)), publicly readable, and blocks mint, burn, transfer, unpause and upgrade. It does not block the forced operations: the admin, which holds every role, and any holder of the `forced_transfer` role can still cancel tokens with `forced_burn`, where functionality 9 says "Once the contract is deactivated, the issuer can no longer create or cancel tokens". That is the part not covered. They can also still move tokens with `forced_transfer`, which functionality 9 does not mention; both survive deactivation (D-7), and the question to CMTA covers both. CMTAT Solidity behaves the same way for its admin: its `forcedBurn` and `forcedTransfer` require `DEFAULT_ADMIN_ROLE`, and `_forcedTransfer` deliberately skips the pause and deactivation checks (ERC-8343), so read strictly, the same answer applies to it. Here the power can reach further, since `forced_transfer` can be granted to others (D-18); an issuer who wants the reference's arrangement grants it to no one but the admin. Whether CMTA reads that sentence strictly, and whether tokens must be cancelled before or during deactivation, which neither implementation enforces, are open with CMTA.
- *Criterion 21 (Know frozen status) — `y`.* `is_frozen` is public. A freeze is a persistent entry and archives like a balance (see [Underlying ledger](#underlying-ledger)), but its holder's activity does not keep it alive, since every transfer of a frozen holder fails; a submitted `is_frozen` call extends it, so anyone can, at the cost of a transaction. The operator keeps freezes alive with `cmtat-cli refresh`, which extends the freeze entries of every address the operator's account index has seen in a freeze event and of every holder it lists; the index has to be kept current from the token's deployment, since nothing on-chain lists frozen addresses (`docs/runbook.md` §1). A freeze nobody keeps alive archives 90–120 days after it was set, and many freezes last longer. On-chain the address stays frozen, and any person can still determine the status, by restoring the entry, which anyone may do, and, as observed on testnet so far, by reading the archived entry directly. Whether that suffices for a freeze outside the operator's index, or one the operator does not refresh, is open with CMTA.
- *Criterion 14 (Pause tokens) — `y`.* Whether mint and the issuer's burns stop while paused is set by the issuer at deployment, with no default (functionality 6 leaves the choice to the issuer); with both settings off, as in the repository's test deployments, they continue, as in CMTAT Solidity. The SEP-41 `burn` and `burn_from` stop whenever the token is paused, following CMTAT Solidity's `whenNotPaused` on `burn(uint256)` and `burnFrom`. Whether functionality 6's delegation also covers those paths is open with CMTA.
- *Criterion 11 (Cancel tokens) — `y`.* The SEP-41 `burn` keeps its holder-authorised signature but refuses a holder the issuer has not authorised; see the [Token module](#token-module) note.

**None of the 42 optional criteria is answered `partial`.**

**Optional answers that rest on readings open with CMTA:**

- *Criterion 39 (Distribution set eligibility) — `y` in every variant.* Any number of accounts can be excluded. The flag is read at each payout, and each share is computed against the snapshot's whole supply, so an excluded holder's share stays in the vault: paid if the holder is re-admitted while the claim window is open, swept by `reclaim` after it. Functionalities 28-30 name no time for the flag, nor whether it is per address or per distribution, and functionality 29's "to token holders flagged as eligible" can also be read as shrinking the denominator to the eligible holders. CMTA's `IncomeVault` makes the same choices, and its amendment C-4 (`CMTA/IncomeVault` `doc/cmtat-standard/CMTAT-Distribution-Amendments.md`) lists the timing and per-address questions as open; we list all three (`docs/open-questions.md`). `IncomeVault`'s own coverage table rates functionality 28 ◑, "different mechanism", because it has no eligibility flag, only an address freeze evaluated at payout. Ours has a stored flag per address, set and read as functionality 28 describes, so we answer `y`; the readings it rests on are what is open. One limit follows from the flag being per address: one distribution cannot be withheld from a holder while another is paid, where their claim windows overlap. Whether a withheld share may go to the issuer after the window is a legal question for the issuer.
- *Criterion 42 (Distribution schedule) — `y` in every variant.* `schedule_distributions` defines a schedule from dates and amounts the issuer supplies, and functionality 31's "based on the token attributes" is read as the issuer's obligation: the debt attributes a derivation would need are free text, as in CMTAT Solidity's `ICMTATDebt`, and Light and Standard carry none. Whether functionality 31 requires the contract to derive the schedule is open with CMTA; if it does, criterion 42 is `partial` in every variant, and each table above moves one optional answer from `y` to `partial`.
- *Criterion 32 (Schedule a snapshot) — `y`.* `schedule_snapshot` keeps functionality 15's order; `schedule_snapshot_not_optimized`, carried as in CMTAT Solidity, inserts between pending snapshots. Whether the ordering constraint also binds it is open with CMTA; if it does, the remedy is removing that function.
- *Criterion 37 (Snapshot balance) — `y`.* A snapshot records the total balance, partially frozen tokens included, which the pro-rata arithmetic of a distribution needs. Functionality 20 does not state the basis, and the question is open with CMTA.
- *Criterion 38 (Distribution create parameters) — `y` in every variant.* Each distribution names its own settlement token, as functionality 27 words it. On a debt token the vault does not compare it with the debt attribute `currency_contract` (§3.1.1's "Currency of payments"), which is read as descriptive. CMTA's IncomeVault, which pays every distribution in one token fixed at deployment, reads no debt attribute either. Whether a distribution on a debt token must settle in that currency is open with CMTA; if it must, criterion 38 is `partial` on Standard+Debt until a vault that refuses a mismatched settlement token is deployed, since the vault has no `upgrade`.

**Optional modules left out by design:**

- **Light** has no partial freeze, forced transfer, active or frozen balance (criteria 22–25), no transfer restriction (26–28), no credit events (44–47) and no debt attributes (48–49, 51–61), as CMTAT Light has none of them. Light and Standard answer criterion 50 with `y`, since it is the token id and the terms' document hash, both of which every variant carries.
- **Standard** has no credit events (44–47) and no debt attributes (48–49, 51–61), as CMTAT Standard has none.

Light carries `terms` (criterion 2), which CMTAT Light does not, so that no variant answers `n` on a mandatory criterion, as CMTA/CMTAT#406 proposes for the reference (D-67). Light also carries `tokenId` (criterion 5), so that every variant shares one constructor, whose arguments a deployer builds by hand, and because the criteria advise reference implementations to include it (D-57); #406 would keep it out of CMTAT Light, so here Light diverges from a stated upstream intent. Every variant can attach the snapshot engine and the distribution vault, so criteria 32–43 are answered for Light and Standard as for Standard+Debt; CMTAT Light and Standard have no snapshot engine (D-58).

## CMTAT Function Equivalency Table

**Assessment: reading the answers.** Each *Present* answer is for Standard+Debt. Where Light or Standard differs, the *Implementation details* cell says so first, in bold. Role names in the *Access Control* column are the token's own (`minter`, `burner`, …); `admin` is the single administrator address set at construction, which holds every role, as `DEFAULT_ADMIN_ROLE` does in CMTAT Solidity, as long as no role provider is attached. Soroban has no `msg.sender`, so write functions take the acting address as an argument and verify its signature with `require_auth`; `set_role_admin` and the admin-handover functions authorise the stored admin, or the pending admin, instead.

### Token Attributes

#### Mandatory
| ID | Requirement | CMTAT Solidity corresponding feature | Access Control (CMTAT Solidity) | Notes | Present in implementation being approved (`y/partial/n`) | Access Control (implementation being approved) | Implementation details |
|---|---|---|---|---|---|---|---|
| 1 | Name attribute | ERC20 `name` | Public (`view`) |  | `y` | Public (read); `admin` (`set_name`) | `name()`, SEP-41. Set at construction; `set_name` updates it. |
| 2 | Reference to legally required documentation | `terms` | Public (`view`) |  | `y` | Public (read); `extra_information` (`set_terms`) | `terms()` returns the document's name, URI, 32-byte hash and last-modified time. `set_terms(caller, name, uri, hash)`. In every variant, Light included (D-67). |
| 3 | Decimals (no fractions by default) | ERC20 `decimals` | Public (`view`) | - Decimals MUST be set to zero unless governing law permits fractions.<br />- The value MUST be readable, since a holder cannot interpret a balance without it.<br />- CMTAT Solidity allows configurable decimals at deployment | `y` | Public (read); set once at construction | `decimals()`, SEP-41. Set at construction, at most 18, and irrevocable afterwards, as CMTAT Solidity's `decimalsIrrevocable`. The constructor takes the issuer's value; the test scenarios deploy with 0. |

For CMTAT reference implementations, decimals SHOULD be configurable rather than defaulting to zero, to support use cases beyond tokenized shares in Switzerland.

##### Note

> This subsection can be used to detail how mandatory token attributes are implemented and to document specific legal, business, or chain-specific cases.

**Assessment.** The contract takes decimals at deployment, which meets the recommendation above. The issuer sets it in the constructor arguments, and the repository's test deployments use zero, following the specification's "decimal numbers must be set to zero … unless the law governing the tokenized security allows the transfer of fractions"; the constructor has no default for it, as CMTAT Solidity's `decimalsIrrevocable` has none (`docs/conformance.md`, functionality 11). Every attribute string is capped at 300 bytes (D-56): attributes live in instance storage, which every call reads, so an unbounded one would raise the cost of every call.

#### Optional
| ID | Requirement | CMTAT Solidity corresponding feature | Access Control (CMTAT Solidity) | Notes | Present in implementation being approved (`y/partial/n`) | Access Control (implementation being approved) | Implementation details |
|---|---|---|---|---|---|---|---|
| 4 | Ticker symbol attribute | ERC20 `symbol` | Public (`view`) | Optional in the CMTA framework, which lists the attribute as "Ticker symbol (optional)". | `y` | Public (read); `admin` (`set_symbol`) | `symbol()`, SEP-41, which requires it. All variants. |
| 5 | Token ID attribute | `tokenId` | Public (`view`) | Optional parameter. | `y` | Public (read); `extra_information` (`set_token_id`) | `token_id()`, for example an ISIN. All variants, Light included (D-57). |
| 6 | Version attribute | `version()` (`IERC3643Version`, implemented by `VersionModule`) | Public (`view`) | Returns the version of the token implementation, for example `"3.2.0"`. In CMTAT Solidity the value is a constant of the contract code: it changes only through a new deployment or an upgrade, and it is not settable at runtime. | `y` | Public | `version()` returns `"0.1.0"`, a constant compiled into the code. See [Version](#version). |

An official CMTAT implementation SHOULD provide a ticker symbol (criterion 4): every CMTA reference implementation carries one, and a symbol SHOULD be set wherever the token is intended to be held in a wallet or admitted to trading.

For CMTAT reference implementations, `tokenId` and `version` SHOULD both be included.

##### Note

> This subsection can be used to detail optional token attributes implemented by the target system and to explain specific cases where an optional field is omitted or represented differently.

**Assessment.** All three recommendations above are met in every variant. Standard and Standard+Debt also carry `information`, `meta_data` and the ERC-7551 `terms_hash` and two-argument terms setter (`set_terms_document`, D-47), the first as CMTAT Standard does; CMTAT Solidity carries the ERC-7551 functions in its separate ERC-7551 deployment.

#### Token module

##### Mandatory

| ID | Requirement | CMTAT Solidity corresponding feature | Access Control (CMTAT Solidity) | Notes | Present in implementation being approved (`y/partial/n`) | Access Control (implementation being approved) | Implementation details |
|---|---|---|---|---|---|---|---|
| 7 | Know total supply | ERC20 `totalSupply` | Public (`view`) |  | `y` | Public | `total_supply()`. SEP-41 has no such function; the token adds it. |
| 8 | Know balance | ERC20 `balanceOf` | Public (`view`) |  | `y` | Public | `balance(id)`, SEP-41. |
| 9 | Transfer tokens | ERC20 `transfer` | Token holder (`msg.sender`) |  | `y` | The holder (`from.require_auth()`) | `transfer(from, to, amount)`, SEP-41, accepting a muxed recipient; `transfer_from(spender, from, to, amount)` against an allowance. Refused while paused or deactivated, from or to a frozen address, above the active balance, or by the rule engine. |
| 10 | Create tokens | `mint` / `batchMint` | Role-restricted (issuer/minter authorized) |  | `y` | `minter` | `mint(to, amount, operator)` and `batch_mint(to_list, amounts, operator)`. Refused to a frozen recipient, while deactivated, by the rule engine, and while paused if the issuer chose so (`pause_affects_mint`; off is CMTAT Solidity's behaviour). |
| 11 | Cancel tokens | `burn` / `batchBurn` / `burnFrom` | Role-restricted (issuer/burner authorized) | Implementations SHOULD use a dedicated issuer/authorized burn path for forced cancellation scenarios. | `y` | `burner` (`issuer_burn`, `batch_burn`); `burner_from` and the holder's allowance (`burn_from`); `forced_transfer` (`forced_burn`) | `issuer_burn(caller, account, amount)` and `batch_burn(user_addresses, amounts, operator)` are CMTAT Solidity's role-restricted `burn` and `batchBurn`, renamed because SEP-41 owns `burn` (D-17). `burn_from` is criterion 12. Forced cancellation has its own path, `forced_burn(caller, from, amount)`. A frozen holder's tokens are not burnable by the standard paths. |

#### Optional

| ID   | Requirement | CMTAT Solidity corresponding feature            | Access Control (CMTAT Solidity) | Notes                                                        | Present in implementation being approved (`y/partial/n`) | Access Control (implementation being approved) | Implementation details |
|---|---|---|---|---|---|---|---|
| 12   | User-approved cancellation | `burnFrom(address account, uint256 value)` | Role-restricted (`BURNER_FROM_ROLE`) **and** an ERC-20 allowance granted by the token holder | The token holder authorizes the cancellation with an `approve`, and the issuer, or an address it has authorized such as a bridge, performs it. It lets the issuer distinguish a cancellation made to manage supply from one made to carry out a court order. Cancellation by the issuer alone is criterion 11; cancellation by the holder alone is not offered by default — see [Self-Burn](#self-burn). | `y` | `burner_from` on the spender, **and** an allowance granted by the holder | `burn_from(spender, from, amount)`, SEP-41's signature with CMTAT Solidity's rule: a spender without `burner_from` is refused, an allowance alone is not enough (D-4). Refused while paused, as `burnFrom` is. All variants. |
| 13   | Approve     | ERC20 `approve(address spender, uint256 value)` | Token holder                    | Grants a delegate permission to transfer a specific amount of tokens from the token account. This is optional, but implementations SHOULD include it since secondary market capability may depend on delegated approval to automate trading and settlement for regulated entities. Issuers SHOULD consult relevant trading and settlement venues if listing is contemplated. | `y` | The holder (`from.require_auth()`) | `approve(from, spender, amount, live_until_ledger)`, SEP-41. An allowance carries an expiry ledger, after which it reads as zero (D-5). All variants. |

##### Note

> This subsection can be used to detail how each mandatory function is implemented, including role model, execution flow, and specific chain-level behavior.

**Assessment.** SEP-41, the Stellar token interface, declares `burn(from, amount)` authorised by the holder. A CMTAT token keeps the signature, so wallets and indexers work unchanged, but follows CMTAT Solidity's rule: `burn` succeeds only for a holder granted `burner_self`, CMTAT Solidity's `BURNER_SELF_ROLE`, or when the issuer deployed with `allow_self_burn`; otherwise it refuses with `SelfBurnNotPermitted`, whose text explains why (D-14). See [Self-Burn](#self-burn).

An allowance does not say what it is for: a spender holding `burner_from` may cancel the approved amount or transfer it with `transfer_from`, as in CMTAT Solidity. The runbook advises keeping `burner_from` off addresses that holders approve for settlement.

### Pause module (mandatory)

| ID   | Requirement         | CMTAT Solidity corresponding feature | Access Control (CMTAT Solidity)           | Notes                                                        | Present in implementation being approved (`y/partial/n`) | Access Control (implementation being approved) | Implementation details |
|---|---|---|---|---|---|---|---|
| 14   | Pause tokens        | `pause`                              | Role-restricted (pauser/admin authorized) | Pause must prevent all transfers until `unpause` is called.  | `y` | `pauser` | `pause(caller)`. Blocks `transfer`, `transfer_from`, and the SEP-41 `burn` and `burn_from`. Mint and the issuer's burns continue unless the issuer chose otherwise at deployment (`pause_affects_mint`, `pause_affects_burn`), as in CMTAT Solidity. The forced operations are not blocked, as in CMTAT Solidity. |
| 15   | Unpause tokens      | `unpause`                            | Role-restricted (pauser/admin authorized) |                                                              | `y` | `pauser` | `unpause(caller)`. Refused once deactivated, which is what makes deactivation irreversible, as in CMTAT Solidity. |
| 16   | Know pause status   | `paused()`                           | Public (`view`)                           | Any person MUST be able to determine whether the token is paused; a pause that cannot be read leaves a holder unable to tell why a transfer was refused. | `y` | Public | `paused()`. The flag is in instance storage, which every successful call extends, so it stays readable while the token is in use. |
| 17   | Deactivate contract | `deactivateContract`                 | Role-restricted (admin authorized)        | Must permanently disable the token (except in upgradeability patterns where deactivation behavior is explicitly defined). | `partial` | `admin` | `deactivate_contract(caller)`. Requires the token to be paused, as in CMTAT Solidity. Permanently blocks mint, burn, transfer, unpause and upgrade (D-6). The forced operations remain, as in CMTAT Solidity, for the admin and the `forced_transfer` role (D-7, D-18), so `forced_burn` still cancels tokens, which functionality 9 rules out; the administrative functions (freeze, roles, attributes) remain too. See the note in the [Summary](#summary). |
| 18   | Know deactivate status | `deactivated()`                   | Public (`view`)                           | Any person MUST be able to determine whether the token has been deactivated. In CMTAT Solidity the function is declared by the draft `IERC8343` interface. | `y` | Public | `deactivated()`. Instance storage, as criterion 16. |

##### Note

> This subsection can be used to detail how each mandatory function is implemented, including role model, execution flow, and specific chain-level behavior.

**Assessment.** The specification leaves it to the issuer whether a pause also affects creation and deletion (functionality 6), so the token exposes that choice as two settings, fixed at deployment and readable with `token_config()` (D-12). They govern `mint`, `batch_mint`, `issuer_burn`, `batch_burn` and `burn_and_mint`. The SEP-41 `burn` and `burn_from` stop whenever the token is paused, following CMTAT Solidity's `whenNotPaused` on `burn(uint256)` and `burnFrom`. Whether CMTA reads functionality 6's delegation as covering those paths too is an open question.

Deactivating blocks the admin-only `upgrade` (D-6). CMTAT Solidity's upgradeable deployments define no such rule; on Soroban an upgrade replaces the code in place, so a deactivated token that could still be upgraded would not be permanently disabled.

#### Enforcement

#### Mandatory

| ID   | Requirement | CMTAT Solidity corresponding feature                         | Access Control (CMTAT Solidity)               | Notes                                                        | Present in implementation being approved (`y/partial/n`) | Access Control (implementation being approved) | Implementation details |
|---|---|---|---|---|---|---|---|
| 19   | Freeze      | `freeze` or `setAddressFrozen(true)` *(inferred from extracted PDF text)* | Role-restricted (compliance/admin authorized) | Must block transfers to and from a given address. Single-function implementations are acceptable if they set a frozen status. | `y` | `enforcer` | `set_address_frozen(user_address, true, operator)` and `batch_set_address_frozen`. Blocks transfers from and to the address, its use as a `transfer_from` spender, a mint to it, and the standard burns of its tokens. |
| 20   | Unfreeze    | `unfreeze` or `setAddressFrozen(false)` *(inferred from extracted PDF text)* | Role-restricted (compliance/admin authorized) | Single-function implementations are acceptable if they clear a frozen status. | `y` | `enforcer` | `set_address_frozen(user_address, false, operator)` and the batch form. Unfreezing removes the entry. |
| 21   | Know frozen status | `isFrozen(address account)` | Public (`view`) | Any person MUST be able to determine whether a given address is frozen. On a ledger providing confidentiality the reading MAY be restricted to the issuer, the holder concerned and the third parties the issuer authorizes — see [Privacy and Confidentiality](#privacy-and-confidentiality). | `y` | Public | `is_frozen(user_address)`. Stellar is public, so no restriction applies. The operator's `cmtat-cli refresh` keeps the freezes of the addresses in its account index alive; an archived freeze still holds on-chain and anyone can restore it. See the note in the [Summary](#summary). |



#### Optional

| ID   | Requirement        | CMTAT Solidity corresponding feature                         | Access Control (CMTAT Solidity)                  | Notes                                                        | Present in implementation being approved (`y/partial/n`) | Access Control (implementation being approved) | Implementation details |
|---|---|---|---|---|---|---|---|
| 22   | Enforce a transfer | `forcedTransfer(address from, address to, uint256 value)`    | Role-restricted (operator/compliance authorized) | Enforcement transfer is performed via `forcedTransfer`.      | `y` | `forced_transfer` | **Light: `n`**, as CMTAT Light. `forced_transfer(from, to, amount, operator)` and `batch_forced_transfer`; `recover_balance(old_account, new_account, operator)` moves a whole balance to a holder's new address; if the old address is frozen, the new one is frozen too, and the operator also needs `enforcer`. Releases the frozen amount it moves, as CMTAT Solidity. Does not burn (D-2): Soroban has no zero address, and `forced_burn` cancels. A dedicated role, where CMTAT Solidity requires `DEFAULT_ADMIN_ROLE` (D-18). |
| 23   | Partial freeze     | `freezePartialTokens(address account, uint256 value)` / `unfreezePartialTokens(address account, uint256 value)` | Role-restricted (operator/compliance authorized) | Intended only to block a sold amount to avoid double-spend during settlement. | `y` | `erc20_enforcer` | **Light: `n`**, as CMTAT Light. `freeze_partial_tokens(user_address, amount, operator)`, `unfreeze_partial_tokens`, their batch forms, and `set_frozen_tokens(caller, account, amount)`, CMTAT Solidity's `setFrozenTokens`. |
| 24   | Know active balance | `getActiveBalanceOf(address account)` | Public (`view`) | The balance the holder can still transfer, that is the total balance less the partially frozen amount. Only meaningful where partial freeze (criterion 23) is offered. | `y` | Public | **Light: `n`**, as criterion 23. `get_active_balance(account)`; zero when the frozen amount exceeds the balance, as in CMTAT Solidity. |
| 25   | Know frozen balance | `getFrozenTokens(address account)` | Public (`view`) | The partially frozen amount held on an address. Declared by the draft `IERC7943` interface in CMTAT Solidity. On a ledger providing confidentiality the reading MAY be restricted in the same way as the frozen status (criterion 21). | `y` | Public | **Light: `n`**, as criterion 23. `get_frozen_tokens(user_address)`. |



##### Note

> This subsection can be used to detail how each mandatory function is implemented, including role model, execution flow, and specific chain-level behavior.

**Assessment.** Freeze is a single function with a boolean, as in CMTAT Solidity and ERC-3643; its name and argument order follow OpenZeppelin's RWA token for Stellar, so T-REX tooling on Stellar calls it unchanged. A frozen sender and a frozen recipient are refused with one error, `AddressFrozen` (D-65).

#### Transfer restriction (optional)

| ID   | Requirement                   | CMTAT Solidity corresponding feature                         | Access Control (CMTAT Solidity)                         | Notes                                                        | Present in implementation being approved (`y/partial/n`) | Access Control (implementation being approved) | Implementation details |
|---|---|---|---|---|---|---|---|
| 26   | Conditional transfer request  | `RuleConditionalTransferLight.detectTransferRestriction(from, to, value)` / `detectTransferRestrictionFrom(spender, from, to, value)` and `approvedCount(from, to, value)` | Public (`view`)                                         | Request is represented by a transfer restricted until approval count is non-zero. | `y` | The holder (`request_transfer`); public (reads) | **Light: `n`**: Light cannot attach a rule engine. `rule-conditional-transfer`: `request_transfer(token, from, to, amount)`, authorised by the holder; `request` and `approval_count(token, from, to, amount)` read the state. The token's `can_transfer` answers whether the transfer would pass. |
| 27   | Conditional transfer approval | `RuleConditionalTransferLight.approveTransfer(from, to, value)` (or `approveAndTransferIfAllowed`) | Role-restricted (compliance/approver authorized)        | Approval is consumed on transfer via `transferred(...)`; cancellation via `cancelTransferApproval(...)`. | `y` | `conditional_transfer_operator`, on the rule (its owner, or a holder through `permission55`) | **Light: `n`**, as criterion 26. `approve_request` and `reject_request` answer a request; `approve_transfer`, `cancel_transfer_approval` and `reset_approval` are `RuleConditionalTransferLight`'s operator path. The approval is consumed by the transfer. The request layer has no CMTAT Solidity counterpart (D-37). `approveAndTransferIfAllowed` is not carried: it relies on re-entering the rule, which Soroban refuses (D-69). |
| 28   | Assign to whitelist           | CMTAT Allowlist: `setAddressAllowlist(account, status)`, `batchSetAddressAllowlist(accounts, status)`, `isAllowlisted(account)`; Rules whitelist: `addAddress`, `removeAddress`, `addAddresses`, `removeAddresses`, `isAddressListed` | Role-restricted for setters; public (`view`) for checks | CMTAT Allowlist and Rules whitelist are alternative whitelist implementations. | `y` | `whitelist_add`, `whitelist_remove`, on the rule (its owner, or a holder through `permission55`); public (`is_whitelisted`) | **Light: `n`**, as criterion 26. `rule-whitelist`, the Rules whitelist: `add_to_whitelist(caller, accounts)`, `remove_from_whitelist(caller, accounts)`, `is_whitelisted(account)`. No integrated allowlist. |

##### Note

> This subsection can be used to detail the different transfer restrictions available.

**Assessment.** The restrictions are rules registered in `rule-engine`, which the token calls before every transfer, mint and burn; see [Restriction](#restriction-optional). A rule answers with a boolean rather than an ERC-1404 code (D-25), and enforcement happens in the gate call before the state changes rather than in the notification after it (D-24). The rules are separate contracts, as in CMTAT Solidity; Light lacks only the means to attach the engine.

#### Access Control

| ID   | Requirement      | CMTAT Solidity corresponding feature                         | Access Control (CMTAT Solidity)                 | Notes                                                        | Present in implementation being approved (`y/partial/n`) | Access Control (implementation being approved) | Implementation details |
|---|---|---|---|---|---|---|---|
| 29   | Grant role       | `grantRole(bytes32 role, address account)` (OpenZeppelin AccessControl via CMTAT/Rules modules) | Role admin (`DEFAULT_ADMIN_ROLE` or role admin) | Used for roles such as `ALLOWLIST_ROLE`, `DEBT_ROLE`, `OPERATOR_ROLE`, `COMPLIANCE_MANAGER_ROLE`. | `y` | `admin`, or a holder of the role's admin role | `grant_role(account, role, caller)`, with the role named by a symbol such as `minter`. All variants. With a role provider attached, roles are granted on the provider and the token refuses with `RolesManagedByProvider`. |
| 30   | Revoke role      | `revokeRole(bytes32 role, address account)`                  | Role admin (`DEFAULT_ADMIN_ROLE` or role admin) | AccessControl role removal.                                  | `y` | `admin`, or a holder of the role's admin role | `revoke_role(account, role, caller)`; `renounce_role` for a holder's own grant. All variants. As criterion 29 with a provider. |
| 31   | Role attribution | `hasRole(bytes32 role, address account)` / `getRoleAdmin(bytes32 role)` | Public (`view`)                                 | In CMTAT `AccessControlModule`, `DEFAULT_ADMIN_ROLE` is treated as having all roles in `hasRole`. | `y` | Public | `has_role(account, role)` and `get_role_admin(role)`. The admin holds every role, as in CMTAT Solidity. With a provider attached, `has_role` answers from the provider and `get_role_admin` refuses with `RolesManagedByProvider`. All variants. |

##### Note

> This subsection can be used to detail the concrete authorization model (roles, admins, delegates, approvers) and implementation-specific exceptions. It MAY also be relevant to explain how access control works in the implementation being approved.

**Assessment.** The token keeps its own role grants, as CMTAT Solidity's `AccessControlModule` does. The admin is one address, set at construction and handed over in two steps (`transfer_admin_role`, `accept_admin_transfer`); it is not granted or revoked like a role (`AdminNotGrantable`). Each role can be given its own admin role (`set_role_admin`), and the members of a role can be enumerated, as with OpenZeppelin's access control.

The token's roles are `minter`, `burner`, `burner_from`, `burner_self`, `pauser`, `enforcer`, `erc20_enforcer`, `forced_transfer`, `snapshooter`, `debt`, `document`, `extra_information` and `rule_engine_manager`, named after CMTAT Solidity's role constants where one exists. A variant accepts the names of the roles it checks: Light 9, Standard 12, Standard+Debt 13.

Optionally, an issuer attaches a role provider, `permission55`, through `p55-adapter`; grants are then managed there, and the token answers `has_role` from it (D-11). The companion contracts each carry their own owner and optional provider, so the snapshot, rule and vault roles are held on those contracts, as CMTA's `SnapshotEngine` declares `SNAPSHOOTER_ROLE` on the engine. Unlike the token, a companion contract keeps no role grants of its own: without a provider, its owner holds every role, and delegating one requires `permission55`. The snapshot engine, the rule engine and the vault can attach it later; the two rules take their owner and provider at construction and cannot change either, so delegating, for example, whitelist management to a compliance officer needs the rule deployed with `permission55` attached, or deployed again. CMTA's engines and rules, in their `AccessControl` deployments, grant roles themselves.

#### Snapshot (optional)
| ID | Requirement | CMTAT Solidity corresponding feature | Access Control (CMTAT Solidity) | Notes | Present in implementation being approved (`y/partial/n`) | Access Control (implementation being approved) | Implementation details |
|---|---|---|---|---|---|---|---|
| 32 | Schedule a snapshot | `scheduleSnapshot(uint256 time)` | Role-restricted (snapshot scheduler/admin authorized) | SnapshotEngine `ISnapshotScheduler`. | `y` | `snapshooter`, on the engine (its owner, or a holder through `permission55`) | `snapshot-engine`: `schedule_snapshot(caller, time)`, after the last scheduled snapshot; `schedule_snapshot_not_optimized` inserts between scheduled ones; whether functionality 15's ordering constraint also binds it is open with CMTA (`docs/conformance.md`). All variants (D-58). |
| 33 | Reschedule a snapshot | `rescheduleSnapshot(uint256 oldTime, uint256 newTime)` | Role-restricted (snapshot scheduler/admin authorized) | `newTime` must stay between adjacent scheduled snapshots (not before previous / not after next). | `y` | `snapshooter`, on the engine (its owner, or a holder through `permission55`) | `reschedule_snapshot(caller, old_time, new_time)`, bounded by the adjacent scheduled snapshots. All variants. |
| 34 | Unschedule a snapshot | `unscheduleLastSnapshot(uint256 time)` / `unscheduleSnapshotNotOptimized(uint256 time)` | Role-restricted (snapshot scheduler/admin authorized) | `unscheduleLastSnapshot` is restricted to the latest scheduled snapshot; `unscheduleSnapshotNotOptimized` supports generic unscheduling. | `y` | `snapshooter`, on the engine (its owner, or a holder through `permission55`) | `unschedule_last_snapshot(caller, time)` and `unschedule_snapshot_unoptimized`, whose name loses a word to Soroban's 32-byte limit on function names (D-38). All variants. |
| 35 | Snapshot time | `getAllSnapshots()` / `getNextSnapshots()` | Public (`view`) | Returns created snapshot times and pending scheduled times. | `y` | Public | `get_all_snapshots()` and `get_next_snapshots()`. All variants. `get_all_snapshots()` reads one ledger entry per snapshot and fits a transaction up to 398 snapshots, measured; `get_snapshots(start, len)` returns the same list in pages, for a longer history. |
| 36 | Snapshot total supply | `snapshotTotalSupply(uint256 time)` | Public (`view`) | `ISnapshotState`. | `y` | Public | `snapshot_total_supply(time)`; `snapshot_total_supply_exact` refuses a time that was never a snapshot. All variants. |
| 37 | Snapshot balance | `snapshotBalanceOf(uint256 time, address tokenHolder)` | Public (`view`) | `ISnapshotState` (see also `snapshotInfo`). | `y` | Public | `snapshot_balance_of(time, holder)`, `snapshot_balance_of_exact` and `snapshot_info`. Records the total balance, partially frozen tokens included; functionality 20 does not state the basis, and the question is open with CMTA. All variants. |
##### Note

> This subsection can be used to detail snapshot scheduling and query behavior, including timing constraints and permission specifics.

**Assessment.** The snapshot engine is a separate contract bound to one token at construction, as CMTA's `SnapshotEngine` v0.5.0 is; the token calls it on every balance change. The token attaches an engine with `set_snapshot_engine` (`snapshooter`) and cannot detach it, only replace it (D-53): a detached engine would silently stop recording. The number of pending snapshots is capped, settable by the engine's admin (D-39), because each balance change walks the pending queue. Times are the ledger's close time in seconds.

Snapshot history is kept in persistent entries, which the operator keeps alive (D-9, runbook §2); a snapshot entry that archives is restored before it is read again.

#### Dividend (optional)

| ID | Requirement | CMTAT Solidity corresponding feature | Access Control (CMTAT Solidity) | Notes | Present in implementation being approved (`y/partial/n`) | Access Control (implementation being approved) | Implementation details |
|---|---|---|---|---|---|---|---|
| 38 | Distribution create parameters |  |  |  | `y` | `distribution_operator`, on the vault (its owner, or a holder through `permission55`) | `distribution-vault`: `create_distribution(caller, settlement_token, snapshot_time, amount, …)`, against a past or scheduled snapshot. The settlement token is not compared with a debt token's `currency_contract`; see the [Summary](#summary). All variants. |
| 39 | Distribution set eligibility |  |  |  | `y` | `distribution_operator`, on the vault (its owner, or a holder through `permission55`) | `set_eligibility(caller, account, eligible)`, with no limit on excluded accounts. The flag is read when a payout is made; an excluded holder's share is computed against the snapshot's whole supply and stays in the vault, paid on re-admission or swept by `reclaim` after the claim deadline; both readings are open with CMTA, see the [Summary](#summary). All variants. |
| 40 | Distribution set deposit |  |  |  | `y` | `distribution_depositor`, on the vault (its owner, or a holder through `permission55`) | `deposit(caller, id)` transfers the amount fixed at creation into the vault. All variants. |
| 41 | Distribution claim deposit |  |  |  | `y` | The holder | `claim(holder, id)` pays pro rata to the snapshot balance, once per distribution and address; `distribute` and `distribute_best_effort` push payments for the operator. All variants. |
| 42 | Distribution schedule |  |  |  | `y` | `distribution_operator`, on the vault (its owner, or a holder through `permission55`) | `schedule_distributions(caller, settlement_token, payments, claim_period)` creates a group of distributions from dates and amounts the issuer supplies. Basing them on the instrument's terms is the issuer's obligation, as functionality 31's "based on the token attributes" is read in `docs/conformance.md`: the attributes a derivation would need (`issuance_date`, `maturity_date`, `interest_payment_date`, `coupon_payment_frequency`, `interest_schedule_format`, `day_count_convention`, `business_day_convention`) are free text, as in CMTAT Solidity's `ICMTATDebt`, so nothing on-chain can derive the dates from them; the reading is open with CMTA. One call fits 54 payments, a measured network limit, and each payment's record date must be a scheduled snapshot, of which the engine holds at most 100 pending by default (settable up to 190), so a long instrument's schedule is defined in parts, and each record date's snapshot must be scheduled before that date passes (`docs/runbook.md` §4). All variants. |
| 43 | Distribution unschedule |  |  |  | `y` | `distribution_operator`, on the vault (its owner, or a holder through `permission55`) | `unschedule_distributions(caller, schedule_id)` cancels the members still unfunded and in the future. All variants. |
##### Note

> This subsection can be used to detail dividend/distribution workflow specifics and jurisdiction- or product-specific handling rules. No direct CMTAT Solidity equivalent is currently defined for these items; they are implementation-specific. However, a prototype is available on the CMTA GitHub organization: https://github.com/CMTA/IncomeVault

**Assessment.** The vault follows CMTA's `IncomeVault`: a distribution is created against a snapshot, funded, opened for claims once its snapshot has been created, then claimed or pushed, and an optional claim deadline lets the holder of the vault's `distribution_withdraw` role reclaim the remainder. It pays in any SEP-41 token, and refuses to pay against a snapshot engine the token has replaced (D-59). The schedule takes its dates and amounts from the issuer: the attributes a derivation would need are free text, as in CMTAT Solidity, so "based on the token attributes" is the issuer's obligation, the reading recorded in `docs/conformance.md` for functionality 31 and open with CMTA. On Light and Standard, which carry no debt attributes, a schedule rests entirely on the issuer's figures. The vault can be paused, which stops all payments out of it. An excluded holder's share is not given to the other holders: it stays in the vault, and `reclaim` sweeps it once the claim deadline has passed. A distribution created without a deadline can be given one with `set_claim_deadline` once its claims are open, which ends the window for every holder (`docs/runbook.md` §4).

#### Credit Events (optional)
| ID | Requirement | CMTAT Solidity corresponding feature | Access Control (CMTAT Solidity) | Notes | Present in implementation being approved (`y/partial/n`) | Access Control (implementation being approved) | Implementation details |
|---|---|---|---|---|---|---|---|
| 44 | Flag as default | `setCreditEvents(CreditEvents)` -> `creditEvents().flagDefault` | Role-restricted (issuer/compliance/admin authorized) | Managed in `ICMTATCreditEvents.CreditEvents`. | `y` | `debt` | **Light, Standard: `n`**, as CMTAT Light and Standard. `set_credit_events(caller, events)` with `flag_default`; `credit_events()` reads it. |
| 45 | Remove default flag | `setCreditEvents(CreditEvents)` with `flagDefault = false` | Role-restricted (issuer/compliance/admin authorized) | Same function as ID 44 with a different value. | `y` | `debt` | **Light, Standard: `n`**. As criterion 44, `flag_default = false`. |
| 46 | Flag as redeemed | `setCreditEvents(CreditEvents)` -> `creditEvents().flagRedeemed` | Role-restricted (issuer/compliance/admin authorized) | Managed in `ICMTATCreditEvents.CreditEvents`. | `y` | `debt` | **Light, Standard: `n`**. As criterion 44, `flag_redeemed`. |
| 47 | Set rating | `setCreditEvents(CreditEvents)` -> `creditEvents().rating` | Role-restricted (issuer/compliance/admin authorized) | Managed in `ICMTATCreditEvents.CreditEvents`. | `y` | `debt` | **Light, Standard: `n`**. As criterion 44, `rating` (a string). |
##### Note

> This subsection can be used to detail how credit event states are updated, governed, and audited in the implementation being approved.

**Assessment.** As in CMTAT Solidity, the three credit events are one structure written as a whole; every write emits an event naming the acting address (D-27).

### Debt (optional)
| ID | Attribute | CMTAT Solidity corresponding feature | Access Control (CMTAT Solidity) | Notes | Present in implementation being approved (`y/partial/n`) | Access Control (implementation being approved) | Implementation details |
|---|---|---|---|---|---|---|---|
| 48 | Guarantor identifier | `debt().debtIdentifier.guarantor` (set via `setDebt`) | Read: public (`view`); write: role-restricted (`setDebt`) | Debt module (`ICMTATDebt.DebtIdentifier`). | `y` | Public (read); `debt` (`set_debt`) | **Light, Standard: `n`**. `debt().debt_identifier.guarantor`. |
| 49 | Debtholder representative identifier | `debt().debtIdentifier.debtHolder` (set via `setDebt`) | Read: public (`view`); write: role-restricted (`setDebt`) | Debt module (`ICMTATDebt.DebtIdentifier`). | `y` | Public (read); `debt` (`set_debt`) | **Light, Standard: `n`**. `debt().debt_identifier.debt_holder`. |
| 50 | Unique identifier / hash | `tokenId()` and `terms().doc.documentHash` | Public (`view`) | `tokenId` is optional (implementations MAY omit it); document hash is in `terms` metadata. | `y` | Public | `token_id()` and `terms().hash`. Every variant, since both functions are in every variant; `terms()` returns nothing until the issuer sets the terms. |
| 51 | Issuance date | `debt().debtInstrument.issuanceDate` (set via `setDebt` / `setDebtInstrument`) | Read: public (`view`); write: role-restricted (`setDebt*`) | Debt module (`ICMTATDebt.DebtInstrument`). | `y` | Public (read); `debt` (`set_debt*`) | **Light, Standard: `n`**. `debt().debt_instrument.issuance_date` (string). |
| 52 | Currency of payments | `debt().debtInstrument.currency` / `debt().debtInstrument.currencyContract` | Read: public (`view`); write: role-restricted (`setDebt*`) | Supports symbol-like string and token/asset contract address. | `y` | Public (read); `debt` (`set_debt*`) | **Light, Standard: `n`**. `currency` (string) and `currency_contract`, an explicit `Contract(address)` or `Unset` (D-26). |
| 53 | Par value | `debt().debtInstrument.parValue` | Read: public (`view`); write: role-restricted (`setDebt*`) | Debt module (`uint256`). | `y` | Public (read); `debt` (`set_debt*`) | **Light, Standard: `n`**. `par_value` (`i128`). |
| 54 | Minimum denomination | `debt().debtInstrument.minimumDenomination` | Read: public (`view`); write: role-restricted (`setDebt*`) | Debt module (`uint256`). | `y` | Public (read); `debt` (`set_debt*`) | **Light, Standard: `n`**. `minimum_denomination` (`i128`). |
| 55 | Maturity date | `debt().debtInstrument.maturityDate` | Read: public (`view`); write: role-restricted (`setDebt*`) | Debt module (`string`). | `y` | Public (read); `debt` (`set_debt*`) | **Light, Standard: `n`**. `maturity_date` (string). |
| 56 | Interest rate | `debt().debtInstrument.interestRate` | Read: public (`view`); write: role-restricted (`setDebt*`) | Debt module (`uint256`). | `y` | Public (read); `debt` (`set_debt*`) | **Light, Standard: `n`**. `interest_rate` (`i128`). |
| 57 | Coupon payment frequency | `debt().debtInstrument.couponPaymentFrequency` | Read: public (`view`); write: role-restricted (`setDebt*`) | Debt module (`string`). | `y` | Public (read); `debt` (`set_debt*`) | **Light, Standard: `n`**. `coupon_payment_frequency` (string). |
| 58 | Interest schedule format: A) start date/end date/period; B) start date/end date/day of period; C) date 1/date 2/date 3 | `debt().debtInstrument.interestScheduleFormat` | Read: public (`view`); write: role-restricted (`setDebt*`) | Debt module (`string`). | `y` | Public (read); `debt` (`set_debt*`) | **Light, Standard: `n`**. `interest_schedule_format` (string). |
| 59 | Interest payment date: A) period; B) specific date | `debt().debtInstrument.interestPaymentDate` | Read: public (`view`); write: role-restricted (`setDebt*`) | Debt module (`string`). | `y` | Public (read); `debt` (`set_debt*`) | **Light, Standard: `n`**. `interest_payment_date` (string). |
| 60 | Day count convention | `debt().debtInstrument.dayCountConvention` | Read: public (`view`); write: role-restricted (`setDebt*`) | Debt module (`string`). | `y` | Public (read); `debt` (`set_debt*`) | **Light, Standard: `n`**. `day_count_convention` (string). |
| 61 | Business day convention | `debt().debtInstrument.businessDayConvention` | Read: public (`view`); write: role-restricted (`setDebt*`) | Debt module (`string`). | `y` | Public (read); `debt` (`set_debt*`) | **Light, Standard: `n`**. `business_day_convention` (string). |
##### Note

> This subsection can be used to detail supplementary attributes and to explain specific representation or governance choices made by the implementation being approved.

**Assessment.** The debt attributes follow CMTAT Solidity's `ICMTATDebt`: `set_debt(caller, debt)` writes both structures, `set_debt_instrument(caller, instrument)` the instrument alone without touching the identifier. The identifier also carries `issuer_name` and `issuer_description`, as in CMTAT Solidity. Amounts are signed 128-bit integers, Soroban's token amount type. Every string is capped at 300 bytes (D-56).

## Guideline for New Blockchain Implementations

If you create a version for another blockchain, use this section to build a correspondence table between the CMTAT framework, the CMTAT Solidity version, and your implementation.

### Freeze

> To be compatible with [ERC-3643](https://eips.ethereum.org/EIPS/eip-3643), freeze in CMTAT Solidity is implemented with a single function: `setAddressFrozen(targetAddress, frozenStatus)`. For non-EVM blockchains, implementations MAY separate this into two distinct functions:

```solidity
freeze(address targetAddress)
unfreeze(address targetAddress)
```

##### Note

> This subsection can be used to detail the choice made by the implementation being approved.

**Assessment.** A single function, `set_address_frozen(user_address, freeze, operator)`, with a batch form. The name and argument order are OpenZeppelin's RWA token's, the ERC-3643 shape on Stellar, so ERC-3643 tooling on Stellar calls it unchanged.

### Restriction (optional)

> Transfer restrictions are criteria 26–28 and are optional. The table below is a **reference catalogue** of the restrictions the CMTAT Solidity stack can apply, taken from the [Rules](https://github.com/CMTA/Rules) repository; it is not part of the equivalency count. An implementation MAY offer any subset of these restrictions, none of them, or restrictions that have no CMTAT Solidity equivalent.

In CMTAT Solidity a restriction is a **rule**: a contract that answers whether a movement of value is allowed.

- A rule is plugged directly into the token, or several rules are composed behind a **RuleEngine**, which returns the first non-zero restriction code — so the order of the rules decides which code a rejection reports.
- Each rule exposes a **read path** — `detectTransferRestriction` / `canTransfer` and their `…From` variants — which MUST NOT revert and returns an [ERC-1404](https://eips.ethereum.org/EIPS/eip-1404) restriction code, `0` meaning no restriction.
- Each rule also exposes a **write path** — `transferred`, `created`, `destroyed` — called by the token once it has decided to move the value. It reverts to block the operation and MAY update the rule state.

Mint and burn use the same path with one party missing — a mint is a movement from the zero address, a burn a movement to the zero address — so a rule does not necessarily apply to them. The table states, for each restriction, what it checks on a transfer, on a mint, and on a burn.

| Restriction | CMTAT Solidity rule | On transfer | On mint | On burn | Notes | Present in implementation being approved (`y/partial/n`) | Implementation details |
|---|---|---|---|---|---|---|---|
| Whitelist | `RuleWhitelist` | Sender and receiver MUST be listed; the spender of a `transferFrom` optionally | Not checked | Not checked |  | `partial` | `rule-whitelist`. On transfer, sender and receiver must be listed. `partial` because the optional spender check is not offered (D-30). On mint the recipient must be listed and on burn the holder, and the issuer can close either entirely (`set_allow_mint`, `set_allow_burn`), as CMTA's `RuleWhitelist` does. |
| Aggregated whitelists | `RuleWhitelistWrapper` | Sender and receiver MUST be listed in at least one of the aggregated lists | Not checked | Not checked | An empty wrapper rejects every transfer (fail-closed). | `n` |  |
| Receiver whitelist | `RuleReceiverWhitelist` | Receiver only | Receiver MUST be listed | Not checked | Reproduces ERC-3643 eligibility: screening only the receiver lets a de-listed holder still exit a position. | `n` |  |
| Spender whitelist | `RuleSpenderWhitelist` | Spender of a `transferFrom` MUST be listed; sender and receiver are not checked | Not checked | Not checked |  | `n` |  |
| Blacklist | `RuleBlacklist` | Blocks a listed sender, receiver or spender | Blocks a listed minter | Blocks a listed burner |  | `n` | The token's own freeze (criteria 19–21) blocks a listed sender, receiver or spender, a mint to a frozen address, and the standard burns of a frozen holder. |
| Sanctions list | `RuleSanctionsList` | Blocks a sanctioned sender, receiver or spender | Blocks a sanctioned minter | Blocks a sanctioned burner | Reads an external sanctions oracle. An unset oracle allows everything (fail-open). | `n` |  |
| Whitelist and frozen list (ERC-2980) | `RuleERC2980` | Receiver MUST be whitelisted; sender, receiver and spender MUST NOT be frozen | Blocks a frozen minter | Blocks a frozen burner |  | `n` |  |
| Identity registry | `RuleIdentityRegistry` | Receiver MUST be verified; sender and spender are opt-in checks | Not checked | Not checked | Calls `isVerified` on an ERC-3643 identity registry. An unset registry allows everything (fail-open). | `n` |  |
| Maximum total supply | `RuleMaxTotalSupply`, `RuleMaxTotalSupplyERC3643` | Not checked | Rejects a mint that would take the total supply over the cap | Not checked | The `…ERC3643` variant exists because an ERC-3643 token calls compliance after moving the value. | `n` |  |
| Reserve-backed supply cap | `RuleChainlinkPoR`, `RuleChainlinkPoRERC3643` | Not checked | Rejects a mint that would take the total supply over the reserves reported by a proof-of-reserve feed | Not checked | A missing, broken or stale feed rejects every mint (fail-closed). | `n` |  |
| Maximum balance per address | `RuleMaxBalance` | Receiver's balance after the transfer MUST stay under the cap | Receiver's balance after the mint MUST stay under the cap | Not checked | The cap counts tokens per address, so splitting a position across wallets defeats it unless one address per investor is enforced. | `n` |  |
| Conditional transfer | `RuleConditionalTransferLight`, `RuleConditionalTransferLightMultiToken` | The exact transfer MUST have been approved beforehand; the approval is consumed | Not checked | Not checked | Criteria 20–21. | `y` | `rule-conditional-transfer`, criteria 26–27. One rule instance serves several tokens: approvals are keyed by token, as in the `…MultiToken` form. |
| Per-minter quota | `RuleMintAllowance` | Not checked | Debits the minter's quota and rejects the mint once it is exhausted | Not checked | Needs the token to forward the spender on mint (CMTAT `v3.3` or later). | `n` |  |

##### Note

> This subsection can be used to detail which restrictions the implementation being approved applies, where the logic lives (in the token, in an external module, or in the chain runtime), in which order the restrictions are evaluated, and what a rejected operation returns to the caller — a revert, an error code, or a status returned by a read-only entry point.
>
> Restrictions that have no CMTAT Solidity equivalent SHOULD be listed here as well, together with the behaviour of each restriction when its external data source (oracle, registry, list) is unset or unavailable: rejecting every operation (fail-closed) and allowing every operation (fail-open) are both defensible, but the choice MUST be explicit.

**Assessment.** Two rules ship, each a separate contract: the whitelist and the conditional transfer. They are registered in `rule-engine`, at most ten by default (CMTA's own cap, settable), and the token calls the engine on every transfer, mint and burn, after its own checks. The engine asks each rule in registration order; the first refusal aborts the transaction with the token error `TransferRejectedByRuleEngine`, and the token's read-only `can_transfer` returns `false` for the same case. The engine then notifies each rule, which records state and refuses nothing on policy grounds (D-24). Forced operations are not gated by the rules, as in CMTAT Solidity, where they bypass the rule engine; the rules are notified of them, and a failure in that notification, whether of a rule or of the engine itself, is ignored. An engine that has unbound the token therefore stops every ordinary operation until `rule_engine_manager` detaches or replaces it, but not a forced one.

**Fail behaviour.** With no rule engine attached, the token applies no restriction beyond its own (fail-open, as CMTAT Solidity with no engine). A rule that has no engine bound as its caller aborts every notification (`ExecutorNotSet`), so every non-forced operation fails (fail-closed), although the token's read-only `can_transfer` still answers `true`; an empty whitelist refuses every transfer. Neither rule reads an external data source. The rule set is the issuer's composition: every catalogue restriction marked `n` above can be added as a further rule contract without changing the token.

### Version

> CMTAT Solidity exposes the version of the implementation through the ERC-3643 function `version()`, provided by the `VersionModule`. The returned value is a compile-time constant (for example `"3.2.0"`) following [semantic versioning](https://semver.org/). It identifies the version of the token implementation; it is neither the version of the issued security nor the version of this assessment document.
>
> Versioning is an optional feature (criterion 6). Implementations on other blockchains MAY expose it differently:
>
> - as a constant returned by a read-only entry point, as in CMTAT Solidity;
> - through the chain-native contract or package metadata, when the target chain already versions the deployed code;
> - as a state variable restricted to an administrator role. In that case, the implementation MUST ensure that the value cannot be desynchronized from the deployed code, typically by writing it only in the initialization or upgrade path.
>
> For an upgradeable implementation, the version SHOULD be updated by the upgrade itself, so that an off-chain observer can always determine which code is live.

##### Note

> This subsection can be used to detail the choice made by the implementation being approved.

**Assessment.** A constant returned by a read-only entry point, as in CMTAT Solidity: `version()` returns `"0.1.0"`, compiled into the code. An upgrade replaces the code and with it the constant. No rule requires the constant to change between builds, and it is the same in all three variants of a release, so what identifies the live code exactly is its wasm hash: the contract instance records it, `Constructed` carries the starting hash and `Upgraded` each later one, with the replaced code's version as `previous_version`, since the outgoing code emits the event. A contract deployed from an executable reference records the reference instead (see the trust assumptions under [Architecture](#architecture)). A separate `storage_version()` labels the storage layout.

### CMTAT Extended

In the table below, the CMTAT framework extended features are mapped to Solidity features.

| CMTAT Functionalities | CMTAT Solidity corresponding features | CMTAT Allowlist | CMTAT Light | CMTAT Debt | CMTAT Standard | Present in implementation being approved (`y/partial/n`) | Implementation details |
|---|---|---|---|---|---|---|---|
| On-chain snapshot | `snapshotModule` and `snapshotEngine` | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | <strong><span style="color: #b00020;">&#x2718;</span></strong> | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | `y` | `snapshot-engine`, an external engine; all three variants (D-58). In CMTAT Solidity only the debt, debt-engine and snapshot families attach one; `CMTATStandardStandalone` and `CMTATBaseAllowlist` inherit no snapshot module, although the columns above mark CMTAT Allowlist and CMTAT Standard ✔. |
| Forced transfer | `forcedTransfer` | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | <strong><span style="color: #b00020;">&#x2718;</span></strong> | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | `y` | **Light: `n`**, as CMTAT Light. Criterion 22; does not burn (D-2). |
| Forced burn | `forcedBurn` | <strong><span style="color: #b00020;">&#x2718;</span></strong> | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | <strong><span style="color: #b00020;">&#x2718;</span></strong> | <strong><span style="color: #b00020;">&#x2718;</span></strong> | `y` | All variants. On Light it requires a frozen address, as CMTAT Light's `forcedBurn`; on Standard and Standard+Debt it does not, and releases frozen tokens first, as CMTAT Standard's `forcedTransfer(from, address(0))` (D-68). |
| Freeze partial token | `freezePartialTokens` / `unfreezePartialTokens` | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | <strong><span style="color: #b00020;">&#x2718;</span></strong> | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | `y` | **Light: `n`**, as CMTAT Light. Criterion 23. |
| Integrated whitelisting/allowlisting | CMTAT Allowlist | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | <strong><span style="color: #b00020;">&#x2718;</span></strong> | <strong><span style="color: #b00020;">&#x2718;</span></strong> | <strong><span style="color: #b00020;">&#x2718;</span></strong> | `n` | No variant corresponds to CMTAT Allowlist; the whitelist is a rule (next row). |
| External whitelisting/allowlisting | CMTAT with rule whitelist | <strong><span style="color: #b00020;">&#x2718;</span></strong> | <strong><span style="color: #b00020;">&#x2718;</span></strong> | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | `y` | **Light: `n`**. `rule-whitelist` through the rule engine (criterion 28). |
| RuleEngine / transfer hook | CMTAT with RuleEngine | <strong><span style="color: #b00020;">&#x2718;</span></strong> | <strong><span style="color: #b00020;">&#x2718;</span></strong> | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | `y` | **Light: `n`**. `rule-engine`, attached with `set_rule_engine` by `rule_engine_manager` (D-28). |
| Upgradeability | CMTAT Upgradeable version | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | `y` | All variants. Soroban's native code upgrade, `upgrade(new_wasm_hash, operator)`, `admin` only, refused once deactivated (D-6). |
| Fee payer / gasless | CMTAT with ERC-2771 module | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | <strong><span style="color: #b00020;">&#x2718;</span></strong> | <strong><span style="color: #b00020;">&#x2718;</span></strong> | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | `n` | No contract-level forwarder or meta-transaction module. The ledger's own fee sponsorship is described in the note below. |

##### Note

> This section can be used to detail supplementary features implemented beyond the mandatory baseline and specific cases in the target chain. For non-EVM blockchains, it MAY be relevant to explain how gasless/gas sponsorship and upgradeability work in the particular blockchain targeted.

**Assessment.**

**Fee payer.** Soroban separates the authorisation of a call from the payment of its fee. A holder signs an authorisation entry for one specific call, and any other account may submit the transaction and pay its fees; a fee-bump transaction also lets a third party pay for a transaction already signed. A holder can therefore transfer without paying the fee, with no forwarder contract and no change to the token. Whether this ledger feature counts as equivalent to the ERC-2771 module is left to CMTA; the token itself carries nothing for it, hence `n`.

**Upgradeability.** An upgrade replaces the token's code in place, keeping its address and storage; there is no proxy. A token whose admin has renounced (`renounce_admin`) can no longer be upgraded, and neither can a deactivated one. The settings described in this document as fixed at deployment (decimals, the two pause settings, `allow_self_burn`) hold unless the admin upgrades the code, which keeps the storage, as an upgradeable CMTAT Solidity deployment's do.

### Forced Burn and Forced Transfer

> In the standard burn function, tokens from a frozen wallet MUST NOT be burnable. CMTAT offers `forcedTransfer` to force a transfer or a burn.
>
> If `forcedTransfer` is not available, implementations MAY implement only `forcedBurn` (as in CMTAT Light). Implementations MAY also implement both. In that case, only `forcedBurn` SHOULD burn tokens, and `forcedTransfer` SHOULD NOT burn tokens.
>
> With the CMTAT Solidity version, when `forcedTransfer` is available, `forcedBurn` is not implemented to reduce contract code size. This limitation MAY not apply to other blockchains.

##### Note

> This subsection can be used to detail the choice made by the implementation being approved.

**Assessment.** Light implements only `forced_burn`, as CMTAT Light. Standard and Standard+Debt implement both: `forced_burn` burns and `forced_transfer` does not, as the guidance above recommends (D-2). Soroban has no zero address to pass to `forced_transfer`, so a burn could not be expressed through it in any case. Both take the `forced_transfer` role. The standard burn paths refuse a frozen address.

### Implementation Details

| Functionalities | CMTAT Solidity | Access Control (CMTAT Solidity) | Note | Present in implementation being approved (`y/partial/n`) | Access Control (implementation being approved) | Implementation details |
|---|---|---|---|---|---|---|
| Mint while pause | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | Role-restricted (minter/issuer authorized) | Dedicated cross-chain mint (for example `crosschainMint`) cannot be performed while paused. | `y` | `minter` | With `pause_affects_mint` off, as in CMTAT Solidity. The issuer sets it at deployment, with no default, and may turn it on to stop mint while paused; the test scenarios deploy with both pause settings off. |
| Burn while pause | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | Role-restricted (burner/issuer authorized) | Dedicated cross-chain burn (for example `crosschainBurn`) cannot be performed while paused. | `y` | `burner` | `issuer_burn`, `batch_burn` and `burn_and_mint`, with `pause_affects_burn` off, as in CMTAT Solidity; the issuer sets it at deployment and may turn it on to stop them. The SEP-41 `burn` and `burn_from` are refused while paused, as CMTAT Solidity's `burn(uint256)` and `burnFrom`. |
| Self-Burn for everyone | <strong><span style="color: #b00020;">&#x2718;</span></strong> | Not permitted | Token holders cannot burn their own tokens; only authorized addresses can burn. | `n` | Not permitted with `allow_self_burn` off | `burn` refuses a holder without `burner_self` (`SelfBurnNotPermitted`). An issuer whose legal context permits it may deploy with `allow_self_burn`; see [Self-Burn](#self-burn). |
| Self-Burn for authorized addresses | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | Role-restricted (authorized burner) |  | `y` | `burner_self` | SEP-41 `burn(from, amount)` by a holder granted `burner_self`, CMTAT Solidity's `BURNER_SELF_ROLE`. |
| Standard burn on a frozen address | <strong><span style="color: #b00020;">&#x2718;</span></strong> | Not permitted in standard burn path | Requires `forcedTransfer` or `forcedBurn`. | `n` | Not permitted | `burn`, `burn_from`, `issuer_burn` and `batch_burn` refuse a frozen address with `AddressFrozen`. |
| Burn tokens with `forcedTransfer` | <strong><span style="color: #1e7e34;">&#x2714;</span></strong> | Role-restricted (operator/compliance authorized) | See notes above. | `n` | — | `forced_transfer` does not burn; `forced_burn` is the forced cancellation path, `forced_transfer` role (D-2). On Standard and Standard+Debt it behaves as CMTAT Standard's burn through `forcedTransfer`: no freeze required, frozen tokens released (D-68). |

##### Note

> This subsection can be used to detail how the implementation being approved behaves in each case above, including the role model and the specific chain-level behavior while the token is paused or an address is frozen.

**Assessment.** The two pause settings are fixed at deployment and readable with `token_config()`. The forced operations ignore the pause, as in CMTAT Solidity, since they are the enforcer's tool for exactly those situations. They also ignore a freeze, except that Light's `forced_burn` requires one, as CMTAT Light's `forcedBurn` does.

### Self-Burn

> Only the issuer and authorized addresses (not the token holder) can burn a token in CMTAT Solidity, which reflects legal requirements in several jurisdictions.
>
> The CMTA framework permits it: functionality 41, *user-approved cancel*, states that the functionality "also allows token holders to cancel their own tokens". An implementation MAY therefore offer self-burn where its legal or business context allows. The holder-authorized cancellation that the issuer performs is criterion 12; what is described here is the cancellation the holder performs alone.
>
> An implementation that does offer self-burn SHOULD state so here, together with the legal basis on which it is offered, so that an assessment records which of the two arrangements was adopted rather than leaving it to be inferred.

**Assessment.** Not offered with `allow_self_burn` off, which is CMTAT Solidity's arrangement and the setting of the repository's test deployments; the issuer passes the flag at deployment, with no default. The issuer may permit it in two ways: per holder, by granting the `burner_self` role, as CMTAT Solidity's `BURNER_SELF_ROLE`; or for every holder, by deploying with `allow_self_burn`, which cannot be changed afterwards. Self-burn is then the SEP-41 `burn(from, amount)`, authorised by the holder and refused while paused or from a frozen address. A holder without permission receives `SelfBurnNotPermitted`, whose text tells the holder to transfer the tokens or ask the issuer to cancel them.

The legal basis is the issuer's to establish. The runbook (`docs/runbook.md` §4) requires the issuer to record the governing law and the clause permitting holder cancellation before granting `burner_self` or enabling `allow_self_burn`. `cmtat-cli`'s test scenarios deploy with `allow_self_burn` off.

### Cross-Chain Bridge Support

> **This feature is NOT part of the CMTAT specification directly.** Cross-chain transferability is not a requirement of the CMTAT standard and is not part of the equivalency criteria above. It is an **optional module offered by the CMTAT Solidity implementation**, documented here only as a reference so that new implementations MAY map equivalent functionality if they choose to support bridging. An implementation MAY be fully CMTAT-equivalent without providing any cross-chain capability.

CMTAT Solidity supports cross-chain bridging through a **burn-and-mint** model rather than lock-and-mint: tokens are burned on the source chain by an authorized bridge and minted on the destination chain by an authorized bridge. Two complementary standards are implemented in the optional cross-chain module:

- **[ERC-7802](https://eips.ethereum.org/EIPS/eip-7802)** — a minimal, bridge-agnostic interface for cross-chain mint and burn. This is the primitive that any compliant token bridge can call.
- **[Chainlink CCIP](https://docs.chain.link/ccip) (Cross-Chain Token / CCT standard)** — administrative hooks (`CCIPModule`) that let the token register with the CCIP token admin registry.

A third arrangement sits **outside** the token rather than in it: **[CMTAT-LayerZero](https://github.com/CMTA/CMTAT-LayerZero)** is an adapter built on the LayerZero V2 OFT standard, which holds the bridge authorization itself and calls the token to burn on the source chain and mint on the destination chain. It ships in two forms:

- `LayerZeroAdapterERC7802` — calls the ERC-7802 entry points described above, and is the form CMTA recommends where the token implements ERC-7802;
- `LayerZeroAdapter` — calls the ERC-3643 `mint` and `burn` where the token does not, which is the reuse case described below.

Each adapter carries its own pause, controlled by the adapter owner and independent of the token's. An implementation MAY support several bridges at once; each one then holds its own authorization, so that one can be revoked without interrupting the others.

The cross-chain mint/burn entry points are **not** the standard `mint` / `burn` functions: they are dedicated functions restricted to the trusted bridge via a specific role, and they are blocked while the contract is paused (consistent with the *Mint while pause* / *Burn while pause* rows in [Implementation Details](#implementation-details)).

In CMTAT Solidity, the standard `mint` and `burn` remain available while the contract is paused: the pause check is carried by the authorization hook of each entry point (`_checkTokenBridge` is `whenNotPaused`, `_authorizeMint` is not), not by the shared mint/burn path.

An implementation that does **not** provide dedicated cross-chain entry points, and instead reuses the standard `mint` and `burn` functions for bridge operations:

- SHOULD apply the pause check to those functions on the bridge path, so that a cross-chain movement is subject to the same checks as a standard transfer;
- otherwise lets tokens keep moving across chains while transfers are frozen on each of them — a bridge burn on the source chain followed by a bridge mint on the destination chain is economically a transfer between two chains;
- SHOULD state which of the other transfer checks (freeze, partial freeze, allowlist, rule engine or transfer hook) the bridge path enforces, and why any of them is skipped.

| Requirement | CMTAT Solidity corresponding feature | Access Control (CMTAT Solidity) | Notes | Present in implementation being approved (`y/partial/n`) | Access Control (implementation being approved) | Implementation details |
|---|---|---|---|---|---|---|
| Cross-chain mint (ERC-7802) | `crosschainMint(address to, uint256 value)` | Role-restricted (`CROSS_CHAIN_ROLE`, trusted token bridge); blocked while paused | Authenticates the bridge with `msg.sender` (not `_msgSender()`) so a relayer/forwarder cannot impersonate the bridge. Emits `CrosschainMint`. | `n` | — | Out of scope (D-63). |
| Cross-chain burn (ERC-7802) | `crosschainBurn(address from, uint256 value)` | Role-restricted (`CROSS_CHAIN_ROLE`, trusted token bridge); blocked while paused | Does **not** require an ERC-20 allowance from `from`, following the Optimism Superchain ERC-20 and OpenZeppelin `ERC20Bridgeable` design. Emits `CrosschainBurn`. | `n` | — | Out of scope (D-63). |
| Advertise ERC-7802 support | `supportsInterface(type(IERC7802).interfaceId)` | Public (`view`) | ERC-165 discovery so bridges can detect ERC-7802 compatibility. | `n` | — | Soroban has no ERC-165 equivalent. |
| Set CCIP admin | `setCCIPAdmin(address newAdmin)` | Role-restricted (`DEFAULT_ADMIN_ROLE`) | Chainlink CCIP (CCT) integration. The CCIP admin only registers the token with the CCIP token admin registry and has no other powers; 1-step transfer, `address(0)` revokes. | `n` | — | Out of scope (D-63). |
| Get CCIP admin | `getCCIPAdmin()` | Public (`view`) | Returns the current CCIP admin. | `n` | — | Out of scope (D-63). |
| Bridge burn against an allowance | `burnFrom(address account, uint256 value)` | Role-restricted (`BURNER_FROM_ROLE`); blocked while paused; **and** an ERC-20 allowance granted by `account` | Declared by the same `ERC20CrossChainModule` as the ERC-7802 entry points, and usable by a Chainlink CCIP token pool — the interface notes it carries no `data` parameter for that reason. Spends the allowance and emits `Spend` alongside `BurnFrom`. Same function as criterion 12; see the note below on when to prefer it to `crosschainBurn`. | `y` | `burner_from` on the spender, and an allowance granted by the holder; refused while paused | `burn_from(spender, from, amount)`, criterion 12. Emits SEP-41's `burn` event. |

##### Note

> - The trusted bridge holds `CROSS_CHAIN_ROLE`. A bridge MAY `renounceRole` to drop its privileges; this only deprives it of cross-chain mint/burn and has no other effect, but such a bridge should then be considered compromised and not reused.
> - `burnFrom` and `crosschainBurn` bound the bridge's authority differently, and the choice between them is a trust decision rather than a matter of style. `crosschainBurn` deliberately requires no allowance, so a bridge holding `CROSS_CHAIN_ROLE` can cancel the tokens of **any** address; `burnFrom` spends an allowance, so the amount a bridge can cancel is capped per holder by what that holder has approved, and a compromised bridge cannot reach a holder who has approved nothing. The cost is that the holder MUST approve first, which adds a transaction to the bridge flow and does not suit a design in which the bridge burns without the holder acting.
> - CMTAT Solidity also exposes self-`burn` (guarded by `BURNER_SELF_ROLE`) alongside bridging, likewise role-restricted and blocked while paused.
> - This subsection can be used to detail whether and how the implementation being approved supports bridging, which standard(s) or bridge(s) it targets, and the trust/role model applied to the bridge on the target chain. For non-EVM blockchains, ERC-7802 and CCIP may not be directly applicable; an equivalent burn-and-mint bridge model MAY be documented instead.

**Assessment.** No bridge is supported, and no dedicated cross-chain entry point exists (D-63). A bridge that holds `burner_from` and `minter` could reuse `burn_from` and `mint`: `burn_from` then stops while paused and enforces the freeze, partial freeze and rule engine, as for any burn; `mint` continues while paused unless the issuer set `pause_affects_mint`, and enforces the freeze on the recipient and the rule engine. An issuer planning such a use SHOULD set `pause_affects_mint`, as the guidance above recommends; the setting applies to every mint and is fixed at deployment.

### Privacy and Confidentiality

> **This section is NOT part of the CMTAT specification and is NOT an equivalency criterion.** CMTAT Solidity targets public EVM chains, where all token state is readable by anyone. This section exists so that an implementation targeting a blockchain or a distributed ledger offering some level of privacy or confidentiality can document what stays public, what is hidden, and who is still able to read it.
>
> On a public EVM chain, every element of the table below is public: contract storage is readable by any node even when a variable is declared `private` in Solidity, and every transfer, mint, burn, freeze, and allowlist update is visible in the transaction data and in the emitted events. An implementation on a privacy-enabled ledger MAY hide part of this state. It MUST then document how the hidden state is protected, and who can still read it — in particular whether the issuer retains the visibility required by the CMTAT features it claims (snapshot, dividend, forced transfer, freeze).
>

#### Visibility values

| Value | Meaning |
|---|---|
| `public` | Readable by anyone with access to the ledger, as in CMTAT Solidity. |
| `private` | Not readable from the ledger; only the holder of a specific right (private key, view key, role, node, disclosure credential) can read it. |
| `partial` | Partly hidden — for example the amount is encrypted but the participants are public, the value is visible only to the parties of the transaction, or it is disclosed only in aggregated or delayed form. |

#### Privacy table

| Data | Visibility in CMTAT Solidity | Visibility in the implementation being approved (`public/private/partial`) | Available to the issuer (`y/n`) | Other readers (role or address) | Implementation details |
|---|---|---|---|---|---|
| Balance of an address | `public` — `balanceOf` is a public view function and the balance mapping is readable from storage | `public` | `y` | Everyone | `balance(id)`, and the balance ledger entry itself. |
| Transfer amount | `public` — carried in the transaction calldata and in the `Transfer` event | `public` | `y` | Everyone | In the transaction and in SEP-41's `transfer` event. |
| Transfer participants (sender and recipient) | `public` — indexed `from` and `to` in the `Transfer` event | `public` | `y` | Everyone | Topics of the `transfer` event; a muxed recipient's id is in the event data. |
| Total supply | `public` — `totalSupply` is a public view function; mint and burn are publicly traceable | `public` | `y` | Everyone | `total_supply()`; the `mint` and `burn` events, and `clawback` for `forced_burn`. |
| Token decimals | `public` — `decimals` is a public view function | `public` | `y` | Everyone | `decimals()`. |
| Frozen / blacklisted addresses | `public` — `isFrozen` / `getFrozenTokens` are public view functions and freeze operations emit events | `public` | `y` | Everyone | `is_frozen`, `get_frozen_tokens`, and the freeze events. |
| Allowlisted / whitelisted addresses (if applicable) | `public` — `isAllowlisted` (CMTAT Allowlist) and `isAddressListed` (Rules whitelist) are public view functions | `public` | `y` | Everyone | `is_whitelisted` on `rule-whitelist`, and its events. |

#### Readers

> Typical readers to consider when filling the *Other readers* column. An implementation SHOULD list every case that applies, not only the most restrictive one:
>
> - **everyone** — the value is public on the ledger;
> - **the account holder** — an address can read its own balance and its own transfers, but not those of other holders;
> - **the counterparty of a transfer** — sender and recipient both see the amount, third parties do not;
> - **the issuer or an administrator role** — able to read all balances, typically because the corporate actions covered by this document (snapshot, dividend, forced transfer, freeze) require it;
> - **an auditor, a regulator, or a court-appointed third party** — granted a read credential (view key, decryption share, observer node) permanently or on request;
> - **the operator of the ledger or the validator nodes** — on a permissioned ledger the nodes hosting the data may see it even when the public cannot;
> - **nobody** — the value is recoverable only by the key holder, and is lost with the key.

##### Note

> This subsection is here to provide additional notes regarding privacy and confidentiality. It SHOULD describe **how privacy and confidentiality work on the particular blockchain targeted**, for example: encrypted balances under homomorphic encryption, a shielded pool with zero-knowledge proofs and view keys, confidential amounts with range proofs, per-participant data segregation on a permissioned ledger, or off-chain balances anchored on-chain by a commitment.
>
> It SHOULD also state the consequences for the CMTAT features: how the total supply can be audited when individual balances are hidden, how a snapshot or a dividend is computed on hidden balances, how the freeze and allowlist checks are enforced without revealing the lists, and what an issuer, an auditor, or a regulator has to do to obtain a disclosure.
>
> Privacy MUST NOT remove a mandatory capability: if the issuer cannot read a balance, the implementation MUST still explain how it performs the operations the mandatory criteria require on that balance.

**Assessment.** The implementation offers no confidentiality: Stellar is a public ledger, and every ledger entry and event of the token is readable by anyone, as on a public EVM chain. No read function is restricted. The specification's functionality 14 requires the frozen status to be readable at least by the issuer and the holder, and says it should generally be available to everyone on a public ledger; it is.

One Stellar-specific point: a persistent entry that is archived can no longer be read by a contract until it is restored, though an archived entry has so far stayed readable off-chain. This affects availability, not confidentiality; see criterion 21 in the [Summary](#summary).

## Supplementary features

> This section MAY be used to document supplementary features beyond the CMTAT standard that are present in the implementation being approved.

**Assessment.** Each is described, with its reason, in `docs/conformance.md`.

- **SEP-41 interface.** The full Stellar token interface: `transfer_from`, `allowance`, and the SEP-41 events, so wallets, exchanges and indexers on Stellar handle the token without integration work. Muxed recipients are accepted and reported in the events.
- **ERC-3643 signatures as OpenZeppelin's RWA token has them.** Where SEP-41 does not govern a function, the token uses the name, argument order and events of OpenZeppelin's RWA token for Stellar, the ERC-3643 shape that T-REX tooling on Stellar is written against. It carries no on-chain identity layer, as CMTAT Solidity does not.
- **Batch functions.** `batch_mint`, `batch_burn`, `batch_set_address_frozen`, `batch_transfer` (role-restricted, as CMTAT Solidity's `batchTransfer`), and on Standard and Standard+Debt `batch_forced_transfer` and the two batch partial freezes. Soroban has no multicall, so a batch is a function. No length cap; the network limits apply (D-55).
- **`burn_and_mint`.** Cancels on one address and creates on another in one call, as CMTAT Solidity's `burnAndMint`.
- **`recover_balance`.** Moves a lost wallet's whole balance and frozen amount to the holder's new address, and freezes the new address if the old one was frozen, ERC-3643's recovery (D-64). Standard and Standard+Debt.
- **Pre-flight reads.** `can_transfer`, `can_transfer_from`, `can_send` and `can_receive` answer whether an operation would be permitted, using the operation's own guard chain (D-52). They do not check the total balance, which the operation checks last, nor the rules' notification step, nor, for `can_transfer_from`, the allowance, so they can answer `true` for a transfer that then fails. With a rule engine attached that has unbound the token, or a rule whose check fails, they fail with that error rather than answer `false`.
- **Document registry.** ERC-1643's `get_document`, `all_documents`, `set_document` and `remove_document`, forwarded to a separate `document-registry` contract (Standard and Standard+Debt).
- **ERC-7551 attributes.** `meta_data`, `terms_hash` and `set_terms_document` (Standard and Standard+Debt).
- **Readable configuration.** `token_config()` returns the issuer settings, so an integrator can tell whether `burn` is open to holders and whether mint and burn continue while paused.
- **Optional external role provider.** `permission55`, through `p55-adapter`.
- **Two-step admin handover with expiry, and admin renunciation.**

## Conclusion

> This section MUST describe, in broad terms, **how the implementation being approved works technically**, so that a reader who has not gone through the tables can understand the design and its main differences with the CMTAT specification. It SHOULD cover at least the following points:
>
> - **Token model and architecture**: a short recap of the [Architecture](#architecture) section — the token primitive used, how balances, total supply and decimals are represented, and how the components are linked — without repeating it in full.
> - **Access control model**: which roles exist, who holds the administrator role, how roles are granted and revoked, and how these roles map to the CMTAT roles.
> - **Transfer control flow**: which checks are applied on a transfer (pause, freeze, partial freeze, allowlist, rule engine or transfer hook), in which order, and where this logic lives (inside the token, in an external module, or in the chain runtime).
> - **Issuance and cancellation**: the mint and burn paths, forced transfer and forced burn, and the behaviour on a frozen address or while the contract is paused.
> - **Data and metadata storage**: how terms, `tokenId`, debt attributes, and credit events are stored (on-chain state, hash with off-chain document, or chain-native metadata).
> - **Main differences with the CMTAT Solidity implementation**, and the reason for each one (chain constraints, legal context, performance, code size).
> - **Known limitations** and features that are planned but not yet implemented.
>
> The [Summary](#summary) gives the counts; this section gives the technical explanation behind them and MUST stay consistent with it.

**Assessment.**

**Token model and architecture.** The token is a Soroban smart contract on Stellar, not a native Stellar asset. It implements SEP-41, Stellar's token interface, and CMTAT's functions beside it. Balances are signed 128-bit integers in one persistent ledger entry per holder; the total supply and the decimals, set at deployment (0 in the repository's test deployments) and fixed afterwards, are in the contract's instance storage. It ships in three variants, Light, Standard and Standard+Debt, matching CMTAT Solidity's, and optional companion contracts provide the snapshot engine, the rule engine and its rules, the distribution vault, the document registry and an external role provider. They are linked by cross-contract calls to addresses the issuer sets.

**Access control model.** One admin address, set at deployment, holds every role, as `DEFAULT_ADMIN_ROLE` does in CMTAT Solidity. It grants and revokes the token's thirteen roles (Light checks nine, Standard twelve), named after CMTAT Solidity's role constants where one exists (`forced_transfer` and `rule_engine_manager` have none), and can delegate a role's administration through a role admin. The admin is handed over in two steps with an expiry, or renounced. Alternatively, an external `permission55` provider manages the grants. The companion contracts carry their own owners, handed over in two steps with an expiry as the token's admin is, and roles.

**Transfer control flow.** In the token, then in the rule engine, in this order: the amount is not negative; where a partial freeze exists, the sender's active balance (balance less partially frozen tokens) covers it; the token is not deactivated; it is not paused; on `transfer_from`, the spender is not frozen; the sender is not frozen; the recipient is not frozen; the rule engine, if attached, accepts it. Then the rules are notified and `transfer_from` spends the allowance; the balance update then refuses an ordinary insufficient balance, the attached snapshot engine records the pre-transfer balances, and the balances change. All of it is one atomic transaction.

**Issuance and cancellation.** `mint` and `batch_mint` (`minter`) create; `issuer_burn` and `batch_burn` (`burner`) cancel; `burn_from` cancels with the holder's allowance by a `burner_from` spender; `burn` cancels a holder's own tokens only with `burner_self` or `allow_self_burn`. None of these reaches a frozen address. Mint and the issuer's burns continue while paused unless the issuer chose otherwise; the SEP-41 `burn` and `burn_from` stop. `forced_transfer` and `forced_burn` (`forced_transfer`) ignore pause, freeze and deactivation, as in CMTAT Solidity; on Light, `forced_burn` requires a frozen address, as CMTAT Light's `forcedBurn` does.

**Data and metadata storage.** On-chain, in the token's instance storage: `terms` as a name, URI, 32-byte hash of the off-chain document and last-modified time; `token_id`, `information` and `meta_data` as strings; the debt attributes and credit events as structures following `ICMTATDebt` and `ICMTATCreditEvents`. Every string is capped at 300 bytes. Further documents are held by the ERC-1643 document registry.

**Main differences with CMTAT Solidity**, each recorded with its reason in `docs/reference-divergence.md`. Two differences from SEP-41 follow CMTAT Solidity and are not listed: `burn` refuses a holder without `burner_self` (D-14), and `burn_from` needs a `burner_from` spender (D-4).

| Difference | Reason |
| --- | --- |
| An issuer may open self-burn to every holder with `allow_self_burn`, fixed at deployment; CMTAT Solidity has no such setting | The specification permits holder cancellation where the issuer's legal context allows it (functionality 41) |
| `forced_transfer` spends the from→to allowance as CMTAT Solidity does, but emits no allowance event (D-3) | SEP-41 has no such event, and its `approve` event would report a fresh approval |
| The role-restricted burn is `issuer_burn` (D-17) | SEP-41 owns the name `burn` |
| `forced_transfer` does not burn; `forced_burn` cancels, and exists in every variant (D-2) | Soroban has no zero address |
| On Standard and Standard+Debt, `forced_burn` needs no freeze and releases frozen tokens; on Light it requires a freeze (D-68) | Each variant follows its own reference base: CMTAT Standard cancels through `forcedTransfer(from, address(0))`, CMTAT Light through `forcedBurn` |
| The snapshot engine is called before the balance update, where CMTAT Solidity calls it after (D-54, open) | The engine receives the pre-transfer balances either way; the order is an open point (D-54) |
| Forced operations have their own `forced_transfer` role, where CMTAT Solidity requires `DEFAULT_ADMIN_ROLE` (D-18) | Least privilege: court-ordered enforcement can be delegated without full administrative power |
| Deactivation also blocks upgrades (D-6) | A native upgrade replaces the code in place |
| Mint and the issuer's burns while paused are issuer settings, with no default; off is CMTAT Solidity's behaviour (D-12) | The specification delegates the choice to the issuer (functionality 6) |
| Allowances carry an expiry ledger (D-5) | SEP-41's `approve` signature |
| The rule engine enforces in a gate before the state changes, separate from the notification, and answers with a boolean, not an ERC-1404 code (D-24, D-25) | With enforcement separate from notification, neither a rule nor the engine can block a forced operation by rejecting it or trapping, though one can by exhausting the transaction's resources (SN-24); the token's `can_transfer` already combines its own checks with the rules' verdict, so a per-rule code space would be a second channel |
| A snapshot engine can be replaced but never detached; pending snapshots are capped (D-53, D-39) | A detached engine would silently stop recording; each transfer walks the pending queue |
| Light carries `terms` (D-67) | So that no variant answers `n` on a mandatory criterion, as CMTA/CMTAT#406 proposes |
| Light carries `token_id` (D-57) | One constructor for every variant, whose arguments a deployer builds by hand, and criterion 5's advice to reference implementations; #406 would keep it out of Light |
| Light and Standard can attach the snapshot engine, which CMTAT Light and Standard cannot (D-58) | Otherwise their issuers could never take a snapshot, and the distribution vault needs one |
| Every stored string is capped at 300 bytes (D-56) | Instance storage is read on every call |
| Error codes are numbered in a band per contract; the token's take OpenZeppelin's numbers where they share an error (D-50) | A Soroban error crosses a contract boundary as a bare number, so without bands a forwarded error would decode as a different one |

**Privacy.** Every row of the Privacy table is public, as on a public EVM chain: Stellar's ledger state and Soroban events are readable by any node, and the implementation adds no confidentiality layer, so no mandatory capability depends on one.

**Known limitations.**

- **Three questions are open with CMTA** on mandatory criteria: whether an archived freeze meets criterion 21, what functionality 9's deactivation sentences require (criterion 17), and whether functionality 6's delegation covers the SEP-41 burn paths (criterion 14). Five more bear on optional criteria 32, 37, 38, 39 and 42. Two of them would make an answer `partial`: whether functionality 31 requires the contract to derive a distribution schedule from the token's attributes (criterion 42, every variant), and whether a distribution on a debt token must settle in its currency of payments (criterion 38, Standard+Debt). They are explained in the [Summary](#summary).
- **Ledger entries must be kept alive.** Entries nobody uses archive after their time to live. The operator runs `cmtat-cli refresh` for the contracts, the snapshot history, the role grants and the freezes of the addresses in its account index, and any other archived entry is restored before it is used. Should rent rates rise so far that restoring a large code entry exceeds a plain transaction's fee field, it needs a fee-bumped transaction, which a wallet's automatic restore does not send (SN-23).
- **Not built:** an issuer deployment command (an issuer deploys with stellar-cli's `contract deploy` and writes the constructor arguments; `cmtat-cli` deploys only in its test scenarios and archival probe), cross-chain bridging (D-63), an integrated allowlist variant, ERC-1404 restriction codes, the rules of CMTA's catalogue other than the whitelist and conditional transfer, the whitelist's optional spender check (D-30), an ERC-2771 forwarder, ERC-165 interface discovery, `snapshotInfoBatch` (D-41) and a holder registry (D-15).
- **No security audit** of this implementation has been performed yet.

## Reference

Submodules used in this project and current checked-out versions:

| Submodule | Repository | Version | Commit |
|---|---|---|---|
| CMTAT | https://github.com/CMTA/CMTAT | `v3.3.0-rc3` | `658672f190d56d3f61663a7d6d51962b8980df70` |
| SnapshotEngine | https://github.com/CMTA/SnapshotEngine | `v0.5.0` | `aa089353605cd1b0e555d22b62aa4fbeaae7df25` |
| RuleEngine | https://github.com/CMTA/RuleEngine | `v3.0.0-rc6` | `ca75429c581a2eb9043e4719561e941d0b2e1206` |
| Rules | https://github.com/CMTA/Rules | `v0.6.0` | `283efe723225c89729fd618852a9c2705a47180b` |
| CMTAT-Confidential | https://github.com/CMTA/CMTAT-Confidential | `v1.0.0` | `285ed93721dfbbc147932bd450aa057126e70e84` |
| CMTAT-LayerZero | https://github.com/CMTA/CMTAT-LayerZero | `v0.2.0` + 1 commit | `e57ca4f076e44ed5a08fdfce9379e2a82925d7cf` |
| private-CMTAT-aztec | https://github.com/taurushq-io/private-CMTAT-aztec | `0.1.1` + 25 commits | `61f4220d5565840fd4fcdd2b723c9f55eb824c60` |

The first four are the implementations the criteria are mapped against. The last three are referenced by the [Cross-Chain Bridge Support](#cross-chain-bridge-support) and [Privacy and Confidentiality](#privacy-and-confidentiality) sections, which are outside the equivalency count.

**Assessment.** This implementation was compared against the first four rows above, at those commits. The repository records the checkouts used (`docs/reference-checkouts.md`).
