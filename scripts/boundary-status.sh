#!/usr/bin/env bash
# Could any companion contract move to a repository of its own today?
#
# # Why this exists
#
# The suite lives in one repository, and each companion contract is kept so
# that it could leave at any time. That holds as long as no contract's
# code reaches into another's: a companion depends on `soroban-sdk` and
# `cmtat-types` and nothing else, and talks to the token and to the other
# companions only through the traits and clients `cmtat-types` defines. A path
# dependency added for convenience would break that silently, under a green
# build, so this gate checks it.
#
# What it checks:
#
# - every workspace package's normal and build dependencies are on the list
#   below for its kind. A third-party crate is refused too: linking one is a
#   deliberate base-layer decision, and that decision adds it here;
# - no source file under `contracts/*/src` or `crates/*/src` names a file in
#   another crate by relative path, as `contractimport!`, `include_bytes!`,
#   `include_str!` or `#[path]` would. A test fixture under `fixtures/` is allowed.
#
# Dev-dependencies are not checked. A companion's tests may use the token, and
# the token's tests use every companion: after a split those become git
# dev-dependencies, and nothing that ships changes.
#
# Usage: scripts/boundary-status.sh

set -uo pipefail
cd "$(dirname "$0")/.."

# Without jq the dependency loop below reads nothing and would pass.
command -v jq >/dev/null || { echo "FAIL: jq is required"; exit 1; }

fail=0

allowed_for () {
  case "$1" in
    cmtat-types)                 echo "soroban-sdk" ;;
    cmtat-token-light|cmtat-token-standard|cmtat-token-standard-debt)
                                 echo "cmtat-token" ;;
    *)                           echo "soroban-sdk cmtat-types" ;;
  esac
}

metadata=$(cargo metadata --format-version 1 --no-deps --locked) || {
  echo "FAIL: cargo metadata"; exit 1; }

while IFS=$'\t' read -r pkg dep; do
  [ -z "$pkg" ] && continue
  allowed=$(allowed_for "$pkg")
  case " $allowed " in
    *" $dep "*) ;;
    *) echo "FAIL: $pkg depends on $dep (allowed: $allowed)"; fail=1 ;;
  esac
done < <(jq -r '.packages[] | .name as $p
  | .dependencies[] | select(.kind == null or .kind == "build")
  | "\($p)\t\(.name)"' <<<"$metadata")

# A string literal that leaves the crate, other than into `fixtures/`: two or
# more `../` segments, which from `<crate>/src/` is outside it, or one that
# starts `/../`, the form appended to `env!("CARGO_MANIFEST_DIR")`, where one
# segment is enough. Matching the literal rather than the macro catches an
# argument on its own line. Comment lines are skipped.
crossings=$(grep -rnE '"((\.\./){2,}|/\.\./)' contracts/*/src crates/*/src 2>/dev/null \
  | grep -vE '^[^:]+:[0-9]+:[[:space:]]*//' \
  | grep -vE '"/?(\.\./)+fixtures/' || true)
if [ -n "$crossings" ]; then
  echo "FAIL: source names a file in another crate:"
  echo "$crossings"
  fail=1
fi

packages=$(jq '.packages | length' <<<"$metadata")
if [ "$fail" -eq 0 ]; then
  echo "ok: $packages packages; every companion depends on soroban-sdk and cmtat-types only"
fi
exit "$fail"
