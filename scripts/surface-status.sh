#!/usr/bin/env bash
# Check every exported entry point against docs/conformance.md.
#
# `CONTRIBUTING.md`: *"Every public function maps to a numbered spec item, or is
# explicitly documented as a platform-specific addition. Keep the mapping table
# in `docs/conformance.md` current."* That rule is the one an equivalency assessor can test mechanically —
# they read the deployed ABI and look for it in our register — so it is the one
# worth gating rather than trusting.
#
# # The ABI comes from the wasm, never from the source
#
# Parsing `pub fn` out of `contracts/*/src/*.rs` is wrong twice over: it runs
# past `#[contractimpl]` blocks into the mock contracts defined inside
# `#[cfg(test)] mod test`, and it cannot see what the macro actually exports.
#
# `contractspecv0` in the built wasm *is* the ABI. It is what a client generates
# bindings from and what an assessor reads. Ask it.
#
# # Matching is on a backticked name
#
# A bare-substring search would call `rule` mapped because the word "rules"
# appears in prose. So a name counts as mapped only when it appears **backticked**
# — the convention every per-entry-point table already follows.
#
# The match allows anything non-identifier after the name, because the register
# writes `can_transfer(from, to, amount)` and `version()` as well as bare
# `terms_hash`, and all three genuinely name the function. The guard is on the
# trailing character, so `can_transfer` does not match inside `can_transfer_from`.
#
# Note what this rule demands and why it is the right demand: a spec-item row
# reading "| 3 | Transfer tokens | 8 | all 7 `item_03_*` |" does **not** map
# `transfer`, because nothing in it says the function is called `transfer`. An
# assessor works from the deployed ABI inwards, so the register has to be
# searchable by ABI name.
#
#   ./scripts/surface-status.sh            summary, exit non-zero on any gap
#   ./scripts/surface-status.sh --list     name every unmapped entry point

set -euo pipefail
cd "$(dirname "$0")/.."

REGISTER="docs/conformance.md"
WASM_DIR="target/wasm32v1-none/release"
# ⚠ **This list is hand-maintained, and that is a known weakness.** A missing
# entry does not fail; it silently narrows the check — a deployable left out
# here has its whole ABI unmapped and invisible — which is the same defect this
# script exists to catch in `conformance.md`.
#
# Adding a deployable to the workspace means adding it here, in the same commit.
#
# **The token appears once, as `cmtat_token_standard_debt`**, even though three
# variants are built. That variant's surface is a superset of the other two — a
# relation `variant-abi-status.sh` asserts on every run rather than assuming —
# so checking it checks all three, and listing all three here would report the
# same entry points three times and make a real gap harder to see.
#
# `cmtat-token-light` and `cmtat-token-standard` are named in the comment above
# so that `deployable-status.sh`, which requires every deployable to appear in
# this file, finds them. That is a slightly awkward coupling and it is the
# honest one: they *are* deployables, and this script deliberately does not
# check them.
CONTRACTS=(cmtat_token_standard_debt snapshot_engine distribution_vault document_registry
           rule_engine rule_whitelist rule_conditional_transfer p55_adapter)

LIST=0
for arg in "$@"; do
  case "$arg" in
    --list) LIST=1 ;;
    *) echo "unknown option: $arg" >&2; exit 2 ;;
  esac
done

[[ -f "$REGISTER" ]] || { echo "register not found at $REGISTER" >&2; exit 1; }

command -v stellar >/dev/null || { echo "the stellar CLI is required" >&2; exit 1; }

for c in "${CONTRACTS[@]}"; do
  [[ -f "$WASM_DIR/$c.wasm" ]] || {
    echo "no wasm for $c — run ./scripts/build-wasm.sh first" >&2; exit 1; }
done

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

for c in "${CONTRACTS[@]}"; do
  # `__constructor` is deploy-time construction, not a callable surface, and is
  # excluded everywhere rather than needing a row per contract.
  stellar contract info interface --wasm "$WASM_DIR/$c.wasm" 2>/dev/null \
    | grep -oE '^    fn [a-z_0-9]+' | sed 's/    fn //' \
    | grep -v '^__constructor$' | sort -u > "$TMP/$c.txt"
done

python3 - "$REGISTER" "$TMP" "$LIST" "${CONTRACTS[@]}" <<'PY'
import re, sys, pathlib

register_path, tmp, do_list, *contracts = sys.argv[1:]
do_list = do_list == '1'
register = pathlib.Path(register_path).read_text()

total = unmapped_total = 0
rows, gaps = [], []
for c in contracts:
    names = [n for n in pathlib.Path(f'{tmp}/{c}.txt').read_text().split() if n]
    # A backtick, the name, then anything that is not more identifier. The
    # register legitimately writes `can_transfer(from, to, amount)` and
    # `version()` as well as a bare `terms_hash`, and all three name the
    # function. The trailing guard is what keeps `can_transfer` from matching
    # inside `can_transfer_from`.
    missing = [n for n in names
               if not re.search(rf'`{re.escape(n)}(?![a-z0-9_])', register)]
    total += len(names)
    unmapped_total += len(missing)
    rows.append((c, len(names), len(missing)))
    if missing:
        gaps.append((c, missing))

print(f'{"deployable":30}{"exported":>9}{"unmapped":>10}')
print('-' * 49)
for c, n, m in rows:
    print(f'{c:30}{n:>9}{m:>10}' + ('' if m == 0 else '   <--'))
print('-' * 49)
print(f'{"total":30}{total:>9}{unmapped_total:>10}')

if do_list and gaps:
    print()
    for c, missing in gaps:
        print(f'{c}:')
        for n in missing:
            print(f'    {n}')

if unmapped_total:
    print(f'\nGAP — {unmapped_total} exported entry point(s) are named nowhere in')
    print(f'      {register_path}. CONTRIBUTING.md requires every public function to map to a')
    print('      numbered spec item or be documented as a platform-specific addition.')
    print('      Run with --list to name them.')
    sys.exit(1)

print('\nno gap: every exported entry point is named in the register.')
PY
