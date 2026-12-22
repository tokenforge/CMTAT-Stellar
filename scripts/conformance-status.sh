#!/usr/bin/env bash
# Report conformance coverage per spec item.
#
# `cargo test` cannot tell you this: ignored tests are *skipped*, not failed, so
# a green run says nothing about how much of the specification is covered.
# `docs/conformance.md` is the register; this script is the check that the
# register still matches the tree.
#
# Coverage is counted in **items, out of 42** — never in tests. Items carry
# different numbers of requirement sentences, so a test tally is meaningless.
# An item counts as covered only when *every requirement sentence in it* is
# covered, which no script can determine: this reports which items still have
# ignored stubs, and the register records the judgement.
#
#   ./scripts/conformance-status.sh          summary
#   ./scripts/conformance-status.sh --list   per-item detail

set -euo pipefail

cd "$(dirname "$0")/.."
SUITE="contracts/cmtat-token/tests/conformance"

if [[ ! -d "$SUITE" ]]; then
  echo "conformance suite not found at $SUITE" >&2
  exit 1
fi

total_stubs=0
total_live=0
covered_items=0
partial_items=0
untouched_items=0
detail=""

for n in $(seq -w 1 42); do
  # Count tests for this item, and how many are still ignored. A test is
  # "live" when its `#[ignore]` line has been removed.
  stubs=$(grep -rn "fn item_${n}_" "$SUITE" | wc -l | tr -d ' ')
  ignored=$(grep -rB2 "fn item_${n}_" "$SUITE" | grep -c '#\[ignore' || true)
  live=$((stubs - ignored))

  total_stubs=$((total_stubs + stubs))
  total_live=$((total_live + live))

  if [[ "$stubs" -eq 0 ]]; then
    status="MISSING — no stub exists; every item must have at least a stub"
    untouched_items=$((untouched_items + 1))
  elif [[ "$live" -eq 0 ]]; then
    status="not started ($stubs stubs)"
    untouched_items=$((untouched_items + 1))
  elif [[ "$ignored" -eq 0 ]]; then
    status="all $stubs tests live"
    covered_items=$((covered_items + 1))
  else
    status="in progress ($live of $stubs live)"
    partial_items=$((partial_items + 1))
  fi
  detail+=$(printf "  item %s  %s\n" "$n" "$status")
  detail+=$'\n'
done

# The §3.1.1 token attributes — name, ticker symbol, token id, terms — and the
# debt attributes carry **no spec item number**: the specification states them
# as prose bullets rather than numbered functionalities, so their tests use an
# `attr_` prefix and `docs/conformance.md` tracks them in a separate table.
# They are still conformance tests, so a count that ignored them would report a
# smaller tree than the one `cargo test` runs.
attr_stubs=$(grep -rn "fn attr_" "$SUITE" | wc -l | tr -d ' ')
attr_ignored=$(grep -rB2 "fn attr_" "$SUITE" | grep -c '#\[ignore' || true)
attr_live=$((attr_stubs - attr_ignored))

if [[ "${1:-}" == "--list" ]]; then
  printf '%s' "$detail"
  printf "  attributes  %s of %s live (no spec item number)\n" "$attr_live" "$attr_stubs"
  echo
fi

echo "items with every test live : $covered_items of 42"
echo "items in progress          : $partial_items"
echo "items not started          : $untouched_items"
echo "attribute tests            : $attr_live live, $attr_ignored ignored, $attr_stubs total"
echo "tests: $((total_live + attr_live)) live, \
$(( (total_stubs - total_live) + attr_ignored )) ignored, $((total_stubs + attr_stubs)) total"
echo
echo "'every test live' is not the same as 'covered'. An item is covered when"
echo "every requirement sentence in it is covered — a judgement, recorded in"
echo "docs/conformance.md. This script only checks the tree against the stubs."
