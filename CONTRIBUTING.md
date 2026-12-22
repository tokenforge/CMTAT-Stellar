# Contributing to CMTAT-Stellar

This repository implements the CMTAT security-token framework on Stellar /
Soroban. Contributions are welcome: code, tests, documentation, and reports of
anything that disagrees with the specification or with CMTA's Solidity
implementation.

## Where behaviour is decided

Two sources govern what the contracts do, in this order:

1. The **CMTAT Framework Functional Specifications** (June 2026), which number
   the functionalities 1–42. Those numbers are used throughout this repository.
2. **CMTAT in Solidity** ([CMTA/CMTAT](https://github.com/CMTA/CMTAT)), the
   accepted interpretation of the specification. Its test suite is often the
   clearest statement of intended behaviour.

**Order of authority.** The specification first; the Solidity implementation
where the specification is silent or ambiguous. A
divergence from the reference is allowed, but it must be deliberate, justified,
and recorded in [`docs/reference-divergence.md`](docs/reference-divergence.md) —
never accidental.

**Two questions, two authorities.** *What* the contract must do and *how* that
is written on Soroban are answered in different places:

| Question | Consult |
| --- | --- |
| **What** must this do? Semantics, guard placement, which role, what the spec requires | The specification, then CMTAT Solidity |
| **How** is that written in Rust / Soroban? Idiom, storage, macros, traits, testing | [OpenZeppelin `stellar-contracts`](https://github.com/OpenZeppelin/stellar-contracts) |

Take the semantics from the reference and the shape from Soroban: Solidity's
inheritance has no Rust equivalent, so its structure is not ported. The exact
commits this repository cites are in
[`docs/reference-checkouts.md`](docs/reference-checkouts.md).

When a change touches behaviour, cite the spec item or the reference code it
follows. Design choices are documented beside the code they govern. Read them
before changing something they cover, and say so in your pull request if you
think one of them is wrong.

Where the specification is ambiguous, record the reading taken in
`docs/conformance.md` and add the question for CMTA to
[`docs/open-questions.md`](docs/open-questions.md), rather than choosing
silently. Where it leaves a choice to the issuer, expose the choice instead of
hardcoding one answer.

## Setting up

| You need | Why |
| --- | --- |
| `rustup` | The toolchain is pinned in `rust-toolchain.toml` and installed automatically, so the contract bytecode is reproducible |
| the `stellar` CLI on `PATH`, **exactly 28.1.0**, built with its default features (Homebrew's is; a `--no-default-features` build skips wasm-opt and the build refuses it) | It builds every wasm, and three checks read the compiled contract interface through it. The build checks the version (`scripts/stellar-cli-pin.sh`), because a different CLI gives different bytecode |
| `python3` and `jq` | Several checks parse JSON and the compiled contract interface with them |
| `uv` | Only for `scripts/oz-rwa-compat.sh` and `tools/archival-probe/verify-no-extend.sh`, which `check.sh` does not run |
| Node 22 or later | For the CLI in `tools/cli` (`npm install` there once) |
| `cargo-llvm-cov` and `llvm-tools` (optional) | For the coverage check. Without them `check.sh` skips it |

## Building and testing

Run the full check before opening a pull request. It must pass:

```sh
./scripts/check.sh
```

It reports every failure in one pass rather than stopping at the first. Two
things about this repository catch people out:

- **The token ships as three contracts** (Light, Standard, Standard+Debt),
  selected by Cargo features. `cargo test --workspace` and
  `cargo build --workspace` always resolve the token to Standard+Debt, so they
  say nothing about the other two. `check.sh` tests each variant separately;
  when building a single contract by hand, build one package at a time:

  ```sh
  stellar contract build --package <package> --locked
  ```

  From `soroban-sdk` 28 a plain `cargo build` for wasm is refused: only
  `stellar contract build` strips the contract spec the SDK emits. Typed by
  hand it checks nothing; use the pinned CLI (`scripts/stellar-cli-pin.sh`), or
  `./scripts/build-wasm.sh`, which checks it.

- **Several checks compare the code against registers kept in `docs/`.** If
  you add, remove or rename an exported function, update the mapping in
  `docs/conformance.md` and regenerate the interface register with
  `./scripts/variant-abi-status.sh --bless`. `./scripts/surface-status.sh --list`
  names any exported function the register is missing.

## Hard constraints

- **The token interface stays SEP-41 compatible.** Every SEP-41 function keeps
  its exact signature, and event shapes match, because Stellar wallets and
  indexers depend on them. Semantics are a different matter: where SEP-41 and
  CMTA conflict, the security-token requirement wins and the divergence is
  recorded. Both current conflicts are on cancellation (divergences D-4 and
  D-14).
- **The token stays signature-compatible with OpenZeppelin's RWA token**
  wherever the two share a function or event and SEP-41 does not govern it: same
  name, argument names and order, same event topics and data. T-REX
  tooling on Stellar is written against that token.
- **Every public function maps to a numbered spec item, or is explicitly
  documented as a platform-specific addition.** Keep the mapping table in
  `docs/conformance.md` current.
- **Mandatory modules (Base, Enforcement) must work with no optional module
  configured**, including with no role provider.
- **`decimals`, `pause_affects_mint`, `pause_affects_burn` and
  `allow_self_burn` are required constructor arguments with no default.** They
  are the issuer's choices. `decimals` is irrevocable.
- **Error codes and role ids are permanent.** Clients match on the number, and
  role grants are stored under the id, so a published number is never changed,
  removed or given a new meaning.

## Tests

Three layers answer three questions:

| Layer | Question | Source |
| --- | --- | --- |
| Conformance | Does this satisfy the CMTAT *specification*? | Spec text, items 1–42 |
| Ported reference suite | Does this *behave like* CMTAT Solidity? | `CMTA/CMTAT` `test/` |
| Unit | Does this work? | This repository |

- **Conformance tests come from the specification.** They are named after the
  spec item they enforce (`item_09_deactivate_blocks_mint`) and quote the spec
  sentence above the test. A conformance test asserts what the *spec* requires;
  anything drawn from the reference or from a design decision here is a unit
  test.
- **An item is covered only when every requirement sentence in it is covered**,
  not when it has a test. Coverage is counted in items and always names the
  variant.
- **Conformance tests do not bend.** A failing one means the code is wrong. It
  changes only if the reading of the spec was wrong, and that change is recorded
  in `docs/conformance.md` with the wording that supports it. A test is never
  deleted, and a passing one is never ignored again.
- **Ported tests** carry a header naming the source file and the pinned commit.
  One that fails is a bug or a divergence. One that is meaningless on Soroban is
  skipped with a recorded reason, never dropped.
- **`docs/reference-tests.md` is updated with the port.** Change a row and its
  tallies in the same edit: `scripts/reference-status.sh` checks each row's
  skip figure and the test totals against the tree, but not the file counts in
  the coverage table or the split of skips by category. Keep blocker words ("blocked", "not
  fixed", "still blocks", "not implemented") out of a row with nothing skipped,
  because the script reads them as a stale row.
- **Negative cases are requirements.** Cover paused, frozen, deactivated and
  non-compliant paths.

## Conventions

- **Doc comments on exported items are deployed bytecode.** `///` comments on
  contract functions, contract types (with their fields and variants) and error
  variants are compiled into the contract, where they can outweigh the code.
  Keep them to what a caller needs: what it does, who may call it, what it
  rejects. Put rationale in ordinary `//` comments or the module's `//!` header,
  which cost nothing. The exception is text a client shows to a user, such as
  `Error::SelfBurnNotPermitted`.
- **Documentation describes the current state.** No change history, no issue
  numbers, no commit hashes of this repository. When you correct a statement or
  a figure, search for every other place that makes it: a partial fix leaves two
  versions standing.
- **Formatting and lints** follow `cargo fmt` and `cargo clippy -- -D warnings`,
  both run by `check.sh`.

## Licensing and attribution

The repository is licensed under [MPL-2.0](LICENSE), as are the other CMTAT
implementations, and contributions are accepted under the same licence.

- Code adapted from another project carries a header naming the source file and
  its licence:

  ```rust
  // Freeze accounting adapted from OpenZeppelin stellar-contracts,
  // packages/tokens/src/rwa/storage.rs (MIT).
  // https://github.com/OpenZeppelin/stellar-contracts
  ```
- Prefer proven code to new code: depend on it if it builds and its licence
  allows, otherwise adapt it, otherwise write it and say why nothing fitted.
- Permissively licensed sources (MIT, Apache-2.0, BSD, ISC) may be adapted with
  their copyright notice preserved. Copyleft (GPL, AGPL, LGPL, SSPL) and
  unlicensed code may not be copied.
- New dependencies must build against `soroban-sdk` 28.x and be pinned to a
  version. Name them in your pull request: every crate is part of what an
  auditor has to review.

## Issues and pull requests

Open an issue to suggest a feature, ask about a behaviour, or report a bug.
**Do not report a security vulnerability in a public issue**; report it
privately as described in [SECURITY.md](SECURITY.md).

A pull request should cover one topic, pass `./scripts/check.sh`, keep the
registers in `docs/` current, and name the spec items or reference behaviour it
affects.
