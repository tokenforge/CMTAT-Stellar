#!/usr/bin/env bash
# Build the contracts for wasm and report their size against the network limit.
#
# Why this is tracked rather than assumed: every deployable must fit Soroban's
# `contract_max_size_bytes` of 131,072, and the token's variants are the largest
# single contracts (`reference-divergence.md` D-0). "Should
# fit" is not "will fit"; tracking the number means a module's placement can
# be revisited with data rather than after a failed deploy.

set -euo pipefail

cd "$(dirname "$0")/.."

LIMIT=131072   # contract_max_size_bytes, from `stellar network settings`
WARN=128000    # 125 KiB: ~3 KiB before LIMIT stops the build outright. The
               # largest deployable, the Standard+Debt token, is well under it;
               # a WARN means a contract has grown to within reach of the limit.
               #
               # This script prints the live size of every deployable, and no
               # comment should compete with it: a figure written here goes
               # stale the next time anyone adds a line.
               #
               # Do not raise the line to silence a WARN — that is the signal
               # to split something.

# **Per package, never `--workspace` and never a bare `cargo build`.**
#
# Not tidiness. A build that resolves the whole workspace at once **unifies
# Cargo features across the dependency graph**, so with the token shipped as
# feature-selected variants, a
# blanket build hands every variant the union of every variant's features. It
# compiles, it is the right size, and the Light wasm exports the debt module.
#
# Building per package also means a feature added to any other crate cannot
# reintroduce the leak silently, in a script whose output is a size table
# nobody reads for correctness.
#
# `scripts/variant-abi-status.sh` is the check that would *catch* such a leak;
# this loop is what prevents it.
PACKAGES=()
while IFS= read -r p; do PACKAGES+=("$p"); done < <(
  cargo metadata --no-deps --format-version 1 \
    | python3 -c 'import json,sys; [print(p["name"]) for p in json.load(sys.stdin)["packages"] if any(t["crate_types"]==["cdylib","rlib"] or "cdylib" in t["crate_types"] for t in p["targets"])]' \
    | sort
)

# **`stellar contract build`, not `cargo build`.** soroban-sdk 28 emits a spec
# entry for every type and relies on the build system to strip the
# ones unreachable from the contract boundary ("spec shaking v2"); a plain
# `cargo build` for wasm is refused by the SDK's build script. The CLI builds
# one manifest per package (`cargo rustc --manifest-path=…`), so the per-package
# rule above holds.
#
# The CLI changes the artifact in four ways a plain cargo build would not:
#
# - **It compiles with `--crate-type=cdylib`**, overriding a crate's declared
#   `["cdylib", "rlib"]`. Cargo suppresses LTO for a unit that also produces an
#   `rlib` (`cmtat-token/Cargo.toml`), so the seven deployables declared that
#   way — the engines, rules, vault, registry and adapter — are LTO'd by this
#   build and are not by `cargo build -p`, which roughly halves their code. The
#   token wrappers are `cdylib`-only, so they are LTO'd either way.
# - It strips the contract spec. The SDK's spec-shaking markers stay in the
#   data section.
# - It writes its own version and commit into a second `contractmetav0`
#   section (`cliver`).
# - It runs wasm-opt over the result, its default and this repository's choice:
#   a smaller artifact, so a cheaper upload and less code rent.
#
# It also remaps registry paths (`--remap-path-prefix`); with this release
# profile that changes no byte, and the build reproduces from another directory.
#
# `--locked` refuses to build if `Cargo.lock` would change. A CLI built without
# its `additional-libs` feature prints the pinned version line but skips wasm-opt
# with a warning, so each build's stderr is checked for it. The CLI version and
# commit are pinned and checked, and so is the target directory
# (`scripts/stellar-cli-pin.sh`).
source "$(dirname "$0")/stellar-cli-pin.sh"
require_pinned_stellar_cli
require_default_target_dir
require_no_rustflags
build_err="$(mktemp)"
trap 'rm -f "$build_err"' EXIT
for p in "${PACKAGES[@]}"; do
  # stderr is shown once the package is built, not as it streams.
  if ! stellar contract build --package "$p" --locked 2>"$build_err"; then
    cat "$build_err" >&2
    exit 1
  fi
  cat "$build_err" >&2
  require_optimised "$build_err" "$p"
done

status=0

# Report what was **built**, not what happens to be lying in the output
# directory, and say so loudly when the two differ.
#
# Cargo never deletes an artifact it has stopped producing, so a glob over the
# output directory reports a crate's leftover `.wasm` as a deployable after the
# crate has stopped building it. A stale artifact there could be uploaded by the
# CLI or read by `surface-status.sh` as the contract's ABI.
EXPECTED=()
for p in "${PACKAGES[@]}"; do EXPECTED+=("${p//-/_}.wasm"); done

for wasm in target/wasm32v1-none/release/*.wasm; do
  [[ -e "$wasm" ]] || continue
  name=$(basename "$wasm")
  known=0
  for e in "${EXPECTED[@]}"; do [[ "$name" == "$e" ]] && known=1; done
  if (( ! known )); then
    printf 'STALE %-28s %8s bytes — no crate builds this any more. Delete it:\n' \
      "$name" "$(wc -c < "$wasm" | tr -d ' ')"
    printf '        rm %s\n' "$wasm"
    status=1
  fi
done

for p in "${PACKAGES[@]}"; do
  name="${p//-/_}.wasm"
  wasm="target/wasm32v1-none/release/$name"
  [[ -e "$wasm" ]] || {
    printf 'FAIL  %-28s not produced by `stellar contract build --package %s`\n' "$name" "$p"
    status=1; continue; }
  size=$(wc -c < "$wasm" | tr -d ' ')
  pct=$((size * 100 / LIMIT))

  # **A floor as well as a ceiling.** A ceiling alone passes a wrapper that has
  # lost its `use cmtat_token as _;` but still carries `use soroban_sdk as _;`
  # (`cmtat-token-light/src/lib.rs`): the SDK supplies the panic handler, so it
  # links, and builds clean into a wasm of a few hundred bytes with zero
  # exported entry points, which the size table would report as `ok … 0% of
  # limit`. Losing `use cmtat_token as _;` without that line fails to link
  # instead, and `set -e` stops the build loop above.
  #
  # 1 KiB is below any real contract here (the smallest is `p55_adapter`) and
  # well above the empty artifact, so it discriminates
  # "linked nothing" from "small contract" without needing a per-crate
  # expectation. `variant-abi-status.sh` is what checks the *surface*; this only
  # catches the artifact being empty.
  FLOOR=1024
  if [[ "$size" -lt "$FLOOR" ]]; then
    printf 'FAIL  %-28s %8s bytes — implausibly small; this build linked nothing\n' \
      "$name" "$size"
    status=1
    continue
  fi

  if [[ "$size" -ge "$LIMIT" ]]; then
    printf 'FAIL  %-28s %8s bytes  %3s%% of limit — exceeds contract_max_size_bytes\n' \
      "$name" "$size" "$pct"
    status=1
  elif [[ "$size" -ge "$WARN" ]]; then
    printf 'WARN  %-28s %8s bytes  %3s%% of limit — over the 125 KiB threshold\n' \
      "$name" "$size" "$pct"
  else
    printf 'ok    %-28s %8s bytes  %3s%% of limit\n' "$name" "$size" "$pct"
  fi
done

exit "$status"
