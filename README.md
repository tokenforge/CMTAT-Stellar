# CMTAT-Stellar

A [CMTAT](https://cmta.ch) security-token implementation for Stellar / Soroban,
in Rust.

The goal is a contract suite that satisfies the **CMTAT Framework Functional
Specifications (June 2026)** on Soroban, and that CMTA can accept as the Stellar
implementation. The specification is the standard; CMTAT's Solidity
implementation is the accepted interpretation of it, so we rebuild that
interpretation here rather than re-deriving one — and every place we do
something else is recorded, with its reason.

## Status

**Feature-complete against the specification, pending CMTA review.**

- **41 of 42 spec items covered by the Standard+Debt variant**, several of
  them, item 28 among them, on readings open with CMTA
  (`docs/conformance.md`'s readings table), plus item 9 covered with two
  readings not yet chosen — the spec sentences are ambiguous, not the code,
  and all are escalated to CMTA (`docs/open-questions.md`). Standard covers 37 and Light 30, on the
  same basis; the items they lack are the ones the reference's
  own Light and Standard lack.
  `docs/conformance.md` is the register, names the variant per item, and is what
  an assessor should read.
- **Ten deployables**, all within Soroban's 131,072-byte contract limit — the
  token ships as three deployment variants, following the reference's own set.
- **All tests pass, none fail.** Every skipped test carries its reason in its
  `#[ignore]` attribute. Skipped ported tests are also listed in
  `docs/reference-tests.md`, most often for a Solidity mechanism Soroban does
  not have, such as the zero `Address`, ERC-165 introspection or a proxy. The
  rest are measurement probes, run by hand, and ported rule tests that Soroban
  cannot express, each explained in its own file. One skip is work
  outstanding: `batch_balance_of`, which is not part of SEP-41 and is not
  built.
- CMTA's own test suite is ported module by module; `docs/reference-tests.md`
  tracks it file by file.

Run `./scripts/check.sh` for
the current numbers rather than trusting the ones above — registers drift, which
is why seven of that script's gates check registers rather than code.

## Compared with T-REX and ERC-7551

Modelled on the comparison in CMTAT's own documentation (`doc/README.md`,
"Comparison of CMTAT and other tokenization frameworks"). On Stellar, T-REX
(ERC-3643) tooling is written against OpenZeppelin's RWA token, so that is the
T-REX column, judged by its library and noting where its example token differs.
ERC-7551 is an interface standard, not an implementation, so its column says
what the standard asks for.

✔ supported · ✘ not supported · Partial: supported within the limits stated · **Standard+** = the Standard and
Standard+Debt variants, not Light; **Standard+Debt** = that variant only; unmarked = all three · for ERC-7551: **required** (MUST),
**recommended** (SHOULD), **not covered**. A ✔ that names a contract (rule
engine, `rule-whitelist`, `rule-conditional-transfer`, document registry,
snapshot engine, distribution vault, `p55-adapter`) means that contract is deployed beside the token and
maintained with it; `permission55` is deployed beside it but maintained in
[its own repository](https://github.com/tokenforge/permission55-stellar).

| | CMTAT-Stellar | T-REX on Stellar | ERC-7551 |
| --- | --- | --- | --- |
| Compared | this repository | OpenZeppelin `stellar-contracts` release v0.8.0 (`ddc327e`, 2026-10-20, `soroban-sdk` 28): the RWA module, its example token, `stellar-access` and `contract-utils`. v0.8.0 is the first release with the seven compliance modules and the token's batch functions | Draft, as in `CMTA/CMTAT` `doc/ERCSpecification/draft-erc-7551-ewpg.md` at `3d9b0e9e` |
| Behind it | built to the [CMTA](https://cmta.ch) specification; not yet reviewed or accepted by CMTA | [OpenZeppelin](https://www.openzeppelin.com) | the working group of the German Federal Association of Crypto Registrars |
| **Token interface** | | | |
| SEP-41 | ✔ every function; `burn` refuses an ordinary holder unless the issuer allows self-burn, and `burn_from` needs a spender the issuer authorised, since in CMTAT only the issuer and the addresses it authorises cancel | Partial: no holder `burn` or `burn_from`; `burn` is the operator's | not covered: it extends an underlying token |
| **Regulatory** | | | |
| Mint and burn by an operator | ✔ `mint`, refused to a frozen address; `issuer_burn` takes only unfrozen tokens of an unfrozen address (ERC-7551's `burn` may use frozen tokens); `forced_burn` takes a frozen address's on Light, and on Standard any holder's, unfreezing tokens as needed | ✔; `burn` unfreezes tokens as needed | required |
| Mint and burn events naming the operator and a `data` note | Partial: the standard Stellar `mint` and `burn` events, without either; a forced burn emits `clawback` and `forced_burn`, not `burn` | Partial: the same `mint` and `burn` events, without either | required: `Mint` and `Burn` events with the operator and a `data` field, whose content is optional |
| Enforcement events (forced transfer, tokens frozen and unfrozen, terms, metadata) | ✔ Standard+, without a `data` note; `tokens_frozen` carries the frozen total. Light has only the terms event | Partial: freeze events, including when a forced transfer takes frozen tokens; a forced transfer has no event of its own besides `transfer`; no terms or metadata events, though `doc_manager` emits `document_updated` with a document's URI and hash | required for the events of `freezePartialTokens` and `unfreezePartialTokens` (by the function text; its events list says recommended), recommended for the rest, including `TokensUnfrozen` from burn or forced transfer |
| Pause | ✔ | ✔ | required |
| Mint, burn and forced transfer still work while paused | ✔ unless the issuer chooses to pause minting or burning; forced transfer is Standard+ | Partial: minting is refused while paused; burn, forced transfer and recovery work | recommended for mint and burn, by their own text (SHOULD NOT prevent); the `paused` text states all three are unaffected, without a keyword |
| Unpause only once terms are on-chain | ✘, as in the CMTA reference | ✘ | required |
| Address freeze | ✔ | ✔ | not covered |
| A frozen address cannot spend an allowance | ✔ for `transfer_from`; `burn_from` checks only the holder, not the spender | ✘, by design (`rwa/storage.rs`) | not covered |
| Partial token freeze | ✔ Standard+ | ✔ | required |
| Active and frozen balance views | ✔ `get_active_balance`, `get_frozen_tokens`, Standard+ | Partial: `get_frozen_tokens`; the free balance is a library function the token does not export | required |
| Forced transfer | ✔ Standard+, by the `forced_transfer` role; returns nothing where ERC-7551 returns a `bool` | ✔, by the `manager` role in the example; also returns nothing | required |
| Wallet recovery | ✔ Standard+ | ✔, the identity verifier must name the new account | not covered |
| Read-only transfer check (`can_transfer`, `can_transfer_from`) | ✔, false while paused; where tokens are partially frozen (Standard+) it also weighs the unfrozen balance (D-52), which ERC-7551 leaves out of scope, so it can answer false where ERC-7551 would answer true | ✘ on the token: compliance runs inside the transfer; the library's `validate_transfer` is not exported | required |
| Conditional transfers through external rules | ✔ rule engine with `rule-whitelist` and `rule-conditional-transfer`, Standard+ | ✔ compliance contract; seven modules, released in v0.8.0 (country allow and restrict, lockup, transfer limits, maximum balance, supply limit, transfer allow) | not covered |
| Allowlist | ✔ `rule-whitelist`, Standard+ | ✔ through identity, or the transfer-allow module (v0.8.0), which passes a transfer when either party is listed | not covered |
| On-chain identity | ✘: none ships; a rule could check one | ✔ an identity verifier is required; claims-based by default, others pluggable | not covered, and its rationale rejects a mandatory identity layer |
| Irreversible deactivation | ✔ | ✘ | not covered |
| Document management (ERC-1643) | ✔ document registry, Standard+ | ✔ `doc_manager` extension; not in the example token | not covered |
| Terms hash on-chain | ✔ `terms` in every variant, `terms_hash` Standard+ (none until terms are set) | ✘ no terms accessor; `doc_manager` can store any document's hash | required |
| Metadata | Partial: `meta_data` points at a document, Standard+; ERC-7551 asks for a JSON object | ✘ | required |
| Security identifier (ISIN or other) | ✔ `token_id` | ✘ | not covered |
| Debt instruments | ✔ Standard+Debt | ✘ | not covered |
| Balance snapshots | ✔ snapshot engine | ✘; voting checkpoints exist, for governance | not covered |
| Income distribution | ✔ distribution vault | ✘; a Merkle distributor exists, for claim distributions | not covered |
| **Technical** | | | |
| Decimals | ✔ chosen at construction, then irrevocable | ✔ chosen by the implementer; the example uses 7 | not covered |
| Role-based access control | ✔ up to thirteen roles, by variant; the token's admin holds every role while no role provider is attached, and the provider's `ADMIN` does with one, which OpenZeppelin's admin does not; `manager` is not one of them | ✔ any role, with role admins; the example gives every operator function to one `manager` role, and pause to the admin | not covered; operator functions are recommended to be restricted |
| External role provider | ✔ `permission55`, through `p55-adapter` | ✘ not shipped; operator functions leave authorisation to the implementer | not covered |
| Batch operations | ✔; Light, having no forced transfer or partial freeze, has no batch forms of them | ✔ | not covered |
| A `data` note on mint, burn, forced transfer, freeze and unfreeze | ✘ | ✘ | required in the signatures; its use is optional |
| Upgradeable | ✔ `upgrade`: by the admin, immediate, no timelock | ✔ `upgradeable` module; not in the example token | recommended |
| Contract version on-chain | ✔ `version` | Partial: `version` refuses until a version is stored, and neither the library nor the example stores one | not covered |
| Muxed destinations | ✔ | ✔; the example token refuses them, to show how an issuer opts out | not covered |
| **Other** | | | |
| Language | Rust, Soroban | Rust, Soroban | Solidity interface |
| Licence | MPL-2.0 | MIT | CC0 |
| Security audit | ✘ none. Known risks are in `docs/security-notes.md` | the RWA module at the release candidates audited for v0.5.0 (audit and re-audit), and parts of it for v0.6.0 and v0.7.0. v0.8.0 ships a **diff audit** of two ranges ending at snapshots dated 2026-09-18; in the RWA module its scope lists the token (`rwa/mod.rs`, `rwa/storage.rs`, including the new batch functions), identity verification with its claim-topics registry and registry storage, the `doc_manager` extension and the `max_balance` module's storage. The RWA token's changes after the snapshots are the report's own fixes, reviewed at the pull-request level; the compliance modules' error renumbering (#928) and the other six modules are outside it. Its base (`fbfde38`, 2026-08-14) is not covered by any published report: the 31 RWA commits since the v0.7.0 audit's target, including the compliance-module restructure and v0.8.0-rc.3, are unaudited as far as the published reports show | — |

**ERC-7551 conformance cannot be claimed.** Light has no partial freeze,
forced transfer, `terms_hash` or metadata. Standard and Standard+Debt carry ERC-7551's
functions under Soroban names, but not its `data` parameters, its event shapes
(operator and `data` fields; `Terms(hash, uri)`), a JSON metadata object, a `bool` from forced transfer,
or the terms gate on unpause. Its two-argument `setTerms(hash, uri)` is
`set_terms_document`, which only updates terms already set; the first terms go
through `set_terms`, which also takes a name.

**Upkeep on Stellar.** Contract code archives 120 days after it was last
extended. No call in these contracts extends it, so the operator runs `cmtat-cli refresh`
monthly (`docs/runbook.md` §1). Once archived, every call to the
contract fails until someone restores the code (SN-23).

**Against OpenZeppelin's interface.** Where it shares a function or event with
OpenZeppelin's RWA token, this token takes its shape, except for SEP-41's own
functions and the constructor, which carries CMTAT's attributes. The
Standard variants match 41 of its 48 functions on the wire, 38 with argument
names too, and 17 of its 19 events by topic: 12 identical, and 5 with extra
data fields.
Some functions with the same signature behave differently: `docs/trex-compatibility.md`
lists those and why.

## Layout

```
contracts/cmtat-token/               the token's core library — every module, not deployed itself
contracts/cmtat-token-light/         variant: the reference's CMTATBaseCore surface, plus token_id and terms
contracts/cmtat-token-standard/      variant: CMTATStandardStandalone
contracts/cmtat-token-standard-debt/ variant: the above plus items 33-36
contracts/snapshot-engine/           items 15-20, bound to one token
contracts/rule-engine/               the compliance registry
contracts/rule-whitelist/            item 23, as a rule
contracts/rule-conditional-transfer/ items 21-22, as a rule
contracts/distribution-vault/        items 27-32; holds the settlement asset
contracts/document-registry/         ERC-1643 documents
contracts/p55-adapter/               roles, via permission55
crates/cmtat-types/                  types that cross a contract boundary
fixtures/                            permission55, for tests and local deployment
tools/cli/                           deployment, scenarios, snapshot maintenance
docs/                                the design record — read these first
scripts/                             the gates, which check.sh runs, and oz-rwa-compat.sh, a report
```

## Documentation

| File | What it holds |
| --- | --- |
| `CONTRIBUTING.md` | The authorities, the hard constraints, and how to build, test and contribute |
| `docs/conformance.md` | Spec item → equivalency ID → tests → status |
| `docs/reference-divergence.md` | Every deliberate difference from CMTAT Solidity |
| `docs/open-questions.md` | Readings of the spec and criteria that only CMTA can confirm |
| `docs/trex-compatibility.md` | How far the token matches OpenZeppelin's RWA token, the shape T-REX tooling expects: signatures measured from the wasm, roles and behaviour read from both sources |
| `docs/security-notes.md` | Accepted risks, trust assumptions and residuals — the STRIDE input |
| `docs/reference-tests.md` | The port of CMTA's own test suite, file by file |
| `docs/reference-checkouts.md` | The repositories this one cites, and the commit each is cited at |
| `docs/runbook.md` | For whoever operates a deployed token — the jobs with no on-chain enforcement |

## Building and testing

```sh
./scripts/check.sh               # everything below, in order — run before a commit
```

**What it needs on the machine:**

| | |
| --- | --- |
| the `stellar` CLI on `PATH`, **exactly 28.1.0**, built with its default features (Homebrew's is) | it builds every wasm (`stellar contract build`), and three gates read the compiled ABI through it. The version is pinned and checked (`scripts/stellar-cli-pin.sh`), because the CLI's output is part of the artifact |
| `python3` and `jq` | several gates parse JSON and the compiled ABI with them |
| `uv` | only for `scripts/oz-rwa-compat.sh` and `tools/archival-probe/verify-no-extend.sh`, which `check.sh` does not run |
| **Node ≥ 22** | `tools/cli`'s `engines` field. On Node 20 the `pretest` guard stops the CLI suite rather than let it silently run nothing |
| `cargo-llvm-cov` and the toolchain's `llvm-tools` | only for the coverage gate, which `check.sh` skips without them: `rustup component add llvm-tools-preview --toolchain 1.97.1`, then `cargo install cargo-llvm-cov --locked` |
| nothing about your locale | `variant-abi-status.sh` pins `LC_ALL=C` itself, so the ambient collation cannot turn an unmodified tree red on a C-locale machine |

It reports every failure rather than stopping at the first, and wraps:

```sh
cargo fmt --all --check
./scripts/code-extension-status.sh # no contract extends its own code
./scripts/event-sparse-status.sh # every map-form event publishes all its keys
./scripts/build-wasm.sh          # release wasm (pinned stellar-cli) + size against the network limit
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p cmtat-token --no-default-features --all-targets -- -D warnings
cargo clippy -p cmtat-token --no-default-features --features standard --all-targets -- -D warnings
cargo test --workspace           # every crate, token at Standard+Debt
cargo test -p cmtat-token --no-default-features                      # Light
cargo test -p cmtat-token --no-default-features --features standard  # Standard
cargo test -p snapshot-engine    # the engine against a *Light* token
./scripts/coverage-status.sh     # line coverage vs a 90% floor (skipped without cargo-llvm-cov)
./scripts/conformance-status.sh  # coverage per spec item
./scripts/reference-status.sh    # the ported suite vs its register
./scripts/surface-status.sh      # every exported entry point vs conformance.md
./scripts/variant-abi-status.sh  # each variant's ABI vs its checked-in register
./scripts/cli-struct-status.sh   # the CLI's constructor structs vs the ABI
./scripts/deployable-status.sh   # every deployable named in every list
./scripts/run-record-status.sh   # committed run records vs the wasm this tree builds
cd tools/cli && npm test         # the CLI, plus its own suite-coverage guard
cd tools/cli && npx tsc --noEmit
```

**The reduced-profile runs are not repetition, in either tool.** `--workspace`
unifies Cargo features and therefore always resolves the token to Standard+Debt,
so Light and Standard are untested and unlinted by it.

**`build-wasm.sh` runs before every check that reads the wasm, and that position is load-bearing.** Four of the
checks after it read the built artifacts directly — `surface-status`,
`variant-abi-status`, `cli-struct-status` and `run-record-status` — and so do
`cargo test`, `coverage-status.sh` and **`cargo clippy --all-targets`**, all of
which compile the tests that `include_bytes!` the built wasm:
`tests/variant_wasm.rs` (each variant), `tests/executable_ref.rs` (Light and
Standard), `tests/scaffold.rs` (Light, as the `upgrade` target),
`tests/wasm_fit_probe.rs` (the token, engines, rule and vault),
`distribution-vault/tests/wasm_fit.rs` (the token, engine and vault) and
`snapshot-engine/tests/wasm_fit.rs` (the token and engine).
Clippy placed above the build passes on a developer machine, because a populated
`target/` is the normal local state, and fails on a clean checkout with "couldn't
read `cmtat_token_light.wasm`". To run the gates as a clean checkout would, delete
`target/wasm32v1-none/release/*.wasm` first.

**Seven of these are register checks, and they exist because registers drift
silently.** A drifted register leaves the suite green and its arithmetic still
summing; `cargo test` cannot see any of it. The seventh, `run-record-status.sh`,
checks a register that is easy to overlook: the committed testnet evidence in
`tools/cli/runs/`, whose recorded bytecode hashes either reproduce from this
tree or do not describe it.

**There is no CI.** `./scripts/check.sh` is run by hand, and it is the only
enforcement there is — nothing on a server will catch a skipped gate. Untested
CI that looks like a gate is worse than none.

If CI is added, have it call `./scripts/check.sh` rather than restate the
steps — that is the one thing that stops a gate existing in one place and not
the other — and note that the build itself and three further gates need the
`stellar` CLI on `PATH`, at the pinned version (`scripts/stellar-cli-pin.sh`),
which no Rust image carries.

Requires the pinned toolchain in `rust-toolchain.toml` and the pinned stellar-cli
(`scripts/stellar-cli-pin.sh`); `Cargo.lock` is committed. All three are
load-bearing: an auditor who cannot reproduce the deployed bytecode cannot
confirm that the source they reviewed is the contract that runs.

## Three layers of tests, three questions

| Layer | Question | Source |
| --- | --- | --- |
| Conformance | Does this satisfy the CMTAT *specification*? | Spec text, items 1-42 |
| Ported reference suite | Does this *behave like* CMTAT Solidity? | `CMTA/CMTAT` `test/` |
| Unit | Does this work? | Ours |

Conformance tests are written from the spec before the implementation, and they
do not bend: a failure means the code is wrong.

## Authors

Written by tokenforge GmbH:

- Andreas Berghammer <andreas@tokenforge.io>
- Markus Kluge <markus@tokenforge.io>
- Lukas Steigerwald <lukas.steigerwald@tokenforge.io>

## Licence

Copyright 2026 tokenforge GmbH.

MPL-2.0, matching the other CMTAT implementations. Code adapted from elsewhere
carries an attribution header naming its source and licence.
OpenZeppelin's notice for the code adapted from it is in
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md). To report a vulnerability, see
[SECURITY.md](SECURITY.md).
