#!/usr/bin/env bash
# Is every deployable named everywhere a reader looks for the list of them?
#
# # Why this exists
#
# Adding a contract to the workspace means adding it to several hand-maintained
# lists, none of which fails when it is missing — it just quietly describes a
# smaller system:
#
#   - `scripts/surface-status.sh`'s CONTRACTS array, where a missing entry
#     leaves the ABI gate passing over part of the system;
#   - `README.md`, its count and its layout.
#
# `check.sh` stays green through any of these without this gate.
#
# # What it does NOT do
#
# It checks the one thing that is mechanically decidable: **does the set of
# directories under `contracts/` appear in every list that claims to enumerate
# them?** Prose claims about *where a module lives* are not checked, because a
# text search cannot tell them from legitimate discussion of CMTA's own
# in-token variants; they need a reader's check whenever a module moves.

set -uo pipefail
cd "$(dirname "$0")/.."

# Where a reader goes for "what are the deployables?" Each must name all of them.
TARGETS=(
  "README.md"
  "scripts/surface-status.sh"
)

# **A deployable is a crate that builds a `cdylib`, not a directory under
# `contracts/`.**
#
# The two are not the same set: `contracts/cmtat-token` is an `rlib`-only core
# library that three wrapper crates compile from, and is not deployed, and a
# directory that holds no crate is not a deployable either.
#
# Asking Cargo is both more accurate and mechanically decidable. It also means a
# new deployable is picked up by declaring `crate-type = ["cdylib"]`, which is
# the thing that actually makes it one.
#
# Portable to bash 3.2, which is what macOS ships — `mapfile` is bash 4+ and
# this script is run locally far more often than in CI.
DIRS=()
while IFS= read -r d; do DIRS+=("$d"); done < <(
  cargo metadata --no-deps --format-version 1 \
    | python3 -c 'import json,sys
for p in json.load(sys.stdin)["packages"]:
    if any("cdylib" in t["crate_types"] for t in p["targets"]):
        print(p["name"])' \
    | sort
)

status=0
printf '%d deployable(s) (cdylib crates): %s\n\n' "${#DIRS[@]}" "$(printf '%s ' "${DIRS[@]}")"
printf '%-34s %s\n' "file" "missing"
printf -- '--------------------------------------------------------------\n'

for t in "${TARGETS[@]}"; do
  [[ -f "$t" ]] || { printf '%-34s FAIL — file not found\n' "$t"; status=1; continue; }
  missing=()
  for d in "${DIRS[@]}"; do
    # Both spellings: `snapshot-engine` (directory, docs) and `snapshot_engine`
    # (crate, wasm, the CONTRACTS array).
    #
    # **The trailing guard is load-bearing.** `cmtat-token-standard` is a
    # substring of `cmtat-token-standard-debt`, so with a bare substring match a
    # file naming only the latter would silently satisfy both.
    #
    # Guarding only the trailing side is deliberate — a name may legitimately be
    # preceded by `/`, `` ` `` or nothing at all, but anything that continues the
    # identifier means it is a *different* name.
    grep -qE -- "${d}(\$|[^-_a-zA-Z0-9])" "$t" \
      || grep -qE -- "${d//-/_}(\$|[^-_a-zA-Z0-9])" "$t" \
      || missing+=("$d")
  done
  if ((${#missing[@]})); then
    printf '%-34s %s\n' "$t" "${missing[*]}"
    status=1
  else
    printf '%-34s none\n' "$t"
  fi
done

printf -- '--------------------------------------------------------------\n'
if (( status )); then
  cat >&2 <<'EOF'

GAP — a deployable is missing from a list that claims to enumerate them.
      A missing entry does not fail anything on its own; it silently narrows
      what the other gates check and what a reader believes exists. Add it in
      the same change that creates the contract.
EOF
  exit 1
fi
echo "every deployable is named in every list that enumerates them."
