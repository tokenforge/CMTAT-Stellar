#!/usr/bin/env bash
# Everything that must be green before a commit, in one command.
#
# # Why this exists
#
# A register drifts silently unless a gate checks it, and a gate nobody
# remembers to run is not a gate.
#
# So: one command, and the README points at it.
#
# # Order is load-bearing
#
# `surface-status.sh` reads each deployable's compiled ABI, so the wasm has to
# exist and be current. `build-wasm.sh` runs before every check that reads it,
# for that reason and not for tidiness — against a stale `target/` the surface check would compare the
# register to yesterday's contract and pass.
#
# # It reports everything, then fails
#
# Deliberately not fail-fast. A red run should tell you all of what is wrong in
# one pass; stopping at the first failure turns a five-minute fix into five
# five-minute cycles, and that is what makes people skip the gate.

set -uo pipefail
cd "$(dirname "$0")/.."

FAILED=()

run () {
  local name="$1"; shift
  printf '\n\033[1m==> %s\033[0m\n' "$name"
  if "$@"; then
    return 0
  fi
  FAILED+=("$name")
  return 0
}

run "cargo fmt --check"        cargo fmt --all --check
# Code rent is the operator's: no contract may extend its own code. An
# allowlist over comment-stripped, chain-joined source (`scripts/code-extension-status.sh`
# says why a line match is not enough). Only the token's variants also have a
# wasm test of it (`tests/variant_wasm.rs`).
run "no code extension"        ./scripts/code-extension-status.sh
# Every map-form event declares `sparse = false`, so soroban-sdk 28 cannot drop
# a void field from the wire (CAP-86; `cmtat-token/src/events.rs`).
run "event keys (sparse = false)" ./scripts/event-sparse-status.sh
# Each companion depends on `soroban-sdk` and `cmtat-types` only, so any of them
# could move to a repository of its own.
run "repository boundary"      ./scripts/boundary-status.sh
# **Before everything that reads the built wasm**, which is almost everything.
# `surface-status`, `variant-abi-status` and `cli-struct-status` read the
# compiled ABI. So does `cargo test`, because `tests/variant_wasm.rs`,
# `tests/executable_ref.rs`, `tests/scaffold.rs` (the `upgrade` auth test),
# `tests/wasm_fit_probe.rs`, `snapshot-engine/tests/wasm_fit.rs` and
# `distribution-vault/tests/wasm_fit.rs` `include_bytes!` the built artifacts — and so does **`cargo clippy
# --all-targets`**, which compiles those same test targets.
#
# ⚠ Clippy placed above this line passes on a developer machine, because a
# populated `target/` is the normal local state, and fails on a clean checkout
# with "couldn't read cmtat_token_light.wasm" — the one state a local gate
# structurally cannot reproduce.
run "build-wasm (size)"        ./scripts/build-wasm.sh
run "cargo clippy"             cargo clippy --workspace --all-targets -- -D warnings
# `--workspace` unifies features, so the line above lints the **full** variant and
# only that. The reduced profiles can carry lint failures while it reports green
# — the same blindness the reduced *test* profiles below exist to close, in the
# other tool.
run "clippy (light)"           cargo clippy -p cmtat-token --no-default-features --all-targets -- -D warnings
run "clippy (standard)"        cargo clippy -p cmtat-token --no-default-features --features standard --all-targets -- -D warnings
run "cargo test"               cargo test --workspace
# The workspace run above is the **full** variant and cannot be anything else:
# `--workspace` unifies Cargo features across the graph, so it always resolves
# `cmtat-token` to the union of every dependent's features (`standard` + `debt`).
# A green run there says nothing about Light and Standard — the unification
# hazard that threatens the *builds* is what keeps the *tests* green.
#
# So the reduced profiles have to be their own invocations, per package, with
# features named explicitly. They are not a subset being re-run for the sake of
# it: they compile a different contract, and a guard that is inert in Light
# (`require_sufficient_active_balance`) or a module that is absent from it is
# only exercised here.
run "cargo test (light)"       cargo test -p cmtat-token --no-default-features
run "cargo test (standard)"    cargo test -p cmtat-token --no-default-features --features standard
# `snapshot-engine` is the one *other* crate whose tests drive a real token,
# because a snapshot means nothing without balances that moved. A
# Light token can bind an engine (divergence D-58), so that is a deployable
# configuration. The workspace run above covers only the full token, by
# unification; this is the Light half: the engine's dev-dependency on the token
# has `default-features = false`, so without `--features token-full` it is Light.
run "cargo test (engine+light)" cargo test -p snapshot-engine
# Line coverage against a 90% floor.
# Re-runs the four test profiles above under instrumentation and merges them —
# a workspace-only run would count the reduced variants' code as uncovered.
# Skipped rather than failed without the tool, like the CLI below: it needs
# `cargo-llvm-cov` and `llvm-tools`, and a checkout without them should still
# be able to run every other gate. See the script's header.
if cargo llvm-cov --version >/dev/null 2>&1; then
  run "coverage (>= 90%)"      ./scripts/coverage-status.sh
else
  printf '\n\033[1m==> coverage\033[0m\nskipped — see scripts/coverage-status.sh for the two install commands\n'
fi
run "conformance register"     ./scripts/conformance-status.sh
run "ported-suite register"    ./scripts/reference-status.sh
run "exported-surface map"     ./scripts/surface-status.sh
# Asks the question surface-status cannot: not "is this entry point documented?"
# but "should it exist in *this variant* at all?" Guards against a Cargo feature
# unification handing a Light token the debt module — which compiles, deploys,
# and is invisible to every other gate here.
run "variant ABI"              ./scripts/variant-abi-status.sh
# Also after build-wasm: it reads the compiled ABI. Guards the constructor
# arguments the CLI hand-builds, which no type-checker and no Rust test can see;
# a mismatch there fails a deployment, or deploys with fields silently dropped
# or defaulted (CAP-86).
run "cli constructor structs"  ./scripts/cli-struct-status.sh
# Needs no wasm — it reads directories and prose — but grouped with the other
# register checks because that is what it is. Catches a deployable missing from
# a list that claims to enumerate them, which every other gate stays green
# through.
run "deployable coverage"      ./scripts/deployable-status.sh
# Also after build-wasm, and for the same reason as `surface-status`: it compares
# the committed run records' `wasmHashes` against the artifacts in `target/`, so
# a stale target would have it compare the evidence to yesterday's contracts and
# report ANCHORED. Green here is informational: a record going stale is
# expected. It exits 1 only on a hash filed under the wrong contract.
# `--require-current`, the stricter rule, is not passed here on purpose; see
# that script's header.
run "run-record anchoring"     ./scripts/run-record-status.sh

# The CLI has its own suite and its own guard (`pretest`), and it is skipped
# rather than failed when dependencies are not installed — a Rust-only change
# should not be blocked by a missing node_modules.
if [[ -d tools/cli/node_modules ]]; then
  run "cmtat-cli tests"        bash -c 'cd tools/cli && npm test --silent'
  run "cmtat-cli typecheck"    bash -c 'cd tools/cli && npx tsc --noEmit'
else
  printf '\n\033[1m==> cmtat-cli\033[0m\nskipped — run `npm install` in tools/cli to include it\n'
fi

printf '\n%s\n' "----------------------------------------------------------"
if (( ${#FAILED[@]} )); then
  printf '\033[1mFAILED (%d):\033[0m\n' "${#FAILED[@]}"
  for f in "${FAILED[@]}"; do printf '  - %s\n' "$f"; done
  exit 1
fi
printf '\033[1mall checks passed\033[0m\n'
