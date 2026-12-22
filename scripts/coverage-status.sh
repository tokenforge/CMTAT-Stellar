#!/usr/bin/env bash
# Line coverage of the Rust contract suite, against a 90% floor.
#
# # Why this exists
#
# This script checks that line coverage of the authored contract code is at
# least 90%. Every other "coverage" figure here is a register count (spec
# items, ported suites, exported entry points), which answers a different
# question. A figure nobody can reproduce is a claim.
#
# # The four profiles are merged, and that is not optional
#
# `cargo test --workspace` unifies Cargo features and always builds the token as
# Standard+Debt (see `check.sh`). A coverage run over it alone would report
# every Light- or Standard-only line — the `#[cfg(not(feature = ...))]` arms —
# as uncovered, and every Standard+Debt line as the whole truth. So this runs
# exactly the four test invocations `check.sh` runs, without reporting, and
# merges their profiles into one figure.
#
# `cargo llvm-cov clean` first, because the merge is of *every* profile on disk:
# leftovers from an earlier run would be folded in, and a line covered only by
# a test that has since been deleted would still count.
#
# # What counts
#
# Authored source under `contracts/` and `crates/`. Excluded, because test code
# executes itself and would inflate the figure:
#
# - anything under a `tests/` directory, and `test.rs` / `test_*.rs` /
#   `*_test.rs` files;
# - inline `#[cfg(test)] mod … { … }` blocks inside source files.
#
# The second needs parsing, and it changes the total.
#
# # What it does NOT buy
#
# - **Lines, not branches or behaviour.** A covered line was executed by some
#   test; nothing says any test asserted what it did. `conformance.md` carries
#   that question.
# - **Native, not wasm.** Soroban unit tests run the contracts as native Rust.
#   That is the standard way to measure them, and the deployed wasm is compiled
#   from the same source — but it is not the artifact itself.
# - **Not the CLI.** `tools/cli` is TypeScript with its own runner; its figure
#   is not included here and not gated.
#
# # Pass and fail
#
# Exits 1 if the **total** is below 90% — the floor applies to the code as a
# whole. Crates below 90% are marked `<--` and do not fail on their own:
# `cmtat-types` has so few instrumented lines that one line moves it by several
# points, and a per-crate floor there would be a gate on noise.
#
# Needs `cargo-llvm-cov` and the toolchain's `llvm-tools` component. `check.sh`
# skips this when they are absent, as it skips the CLI without `node_modules`.
#
# Must run after `build-wasm.sh`: `tests/variant_wasm.rs` `include_bytes!`s the
# variant artifacts, so the workspace profile does not compile without them.

set -uo pipefail
cd "$(dirname "$0")/.."

MIN=90

case "${1:-}" in
  '') ;;
  # No options: the floor is the target, not a knob. Rejected rather than
  # ignored, so a mistyped flag cannot produce a pass nobody asked for.
  *) printf 'usage: %s\n' "$0" >&2; exit 2 ;;
esac

if ! cargo llvm-cov --version >/dev/null 2>&1; then
  cat >&2 <<'EOF'
cargo-llvm-cov is not installed. It needs the pinned toolchain's llvm-tools:

  rustup component add llvm-tools-preview --toolchain 1.97.1
  cargo install cargo-llvm-cov --locked
EOF
  exit 2
fi

LCOV="target/llvm-cov/lcov.info"
mkdir -p "$(dirname "$LCOV")"

# Quiet on success; on failure the test output is what explains it, so it is
# replayed rather than discarded.
LOG=$(mktemp)
trap 'rm -f "$LOG"' EXIT
profile () {
  if ! cargo llvm-cov --no-report "$@" >"$LOG" 2>&1; then
    cat "$LOG" >&2
    printf '\nFAILED — tests failed under instrumentation: cargo llvm-cov %s\n' "$*" >&2
    exit 1
  fi
}

cargo llvm-cov clean --workspace >/dev/null 2>&1
profile --workspace
profile -p cmtat-token --no-default-features
profile -p cmtat-token --no-default-features --features standard
profile -p snapshot-engine
cargo llvm-cov report --lcov --output-path "$LCOV" >/dev/null 2>&1 || {
  printf 'FAILED — could not merge the profiles into %s\n' "$LCOV" >&2
  exit 1
}

python3 - "$LCOV" "$PWD/" "$MIN" <<'PY'
import re, sys
from collections import defaultdict

lcov_path, root, floor = sys.argv[1], sys.argv[2], float(sys.argv[3])

def is_test_file(rel):
    return '/tests/' in rel or re.search(r'/(test|test_[^/]*|[^/]*_test)\.rs$', rel) is not None

def cfg_test_lines(path):
    """1-based line numbers inside `#[cfg(test)] mod … { … }` blocks."""
    try:
        src = open(path).read().split('\n')
    except OSError:
        return set()
    out, i = set(), 0
    while i < len(src):
        if re.match(r'\s*#\[cfg\(test\)\]', src[i]):
            j = i + 1
            while j < len(src) and (src[j].strip().startswith('#[') or not src[j].strip()):
                j += 1
            if j < len(src) and re.match(r'\s*(pub(\([^)]*\))?\s+)?mod\s+\w+\s*\{', src[j]):
                depth, k, started = 0, j, False
                while k < len(src):
                    code = re.sub(r'//.*', '', src[k])
                    depth += code.count('{') - code.count('}')
                    started = started or '{' in code
                    if started and depth <= 0:
                        break
                    k += 1
                out.update(range(i + 1, k + 2))
                i = k + 1
                continue
        i += 1
    return out

# Profiles from four invocations can each carry a record for the same file;
# a line is covered if any of them executed it.
records, cur = defaultdict(dict), None
for raw in open(lcov_path):
    raw = raw.strip()
    if raw.startswith('SF:'):
        cur = raw[3:]
    elif raw.startswith('DA:') and cur:
        ln, hits = (int(x) for x in raw[3:].split(',')[:2])
        records[cur][ln] = max(records[cur].get(ln, 0), hits)

crates, files = defaultdict(lambda: [0, 0]), []
for path, lines in records.items():
    if not path.startswith(root):
        continue
    rel = path[len(root):]
    if not rel.startswith(('contracts/', 'crates/')) or is_test_file(rel):
        continue
    skip = cfg_test_lines(path)
    kept = [h for ln, h in lines.items() if ln not in skip]
    if not kept:
        continue
    hit = sum(1 for h in kept if h > 0)
    crate = '/'.join(rel.split('/')[:2])
    crates[crate][0] += hit
    crates[crate][1] += len(kept)
    files.append((rel, hit, len(kept)))

if not files:
    print('FAILED — the merged profile names no source under contracts/ or crates/.')
    sys.exit(1)

pct = lambda h, t: h / t * 100
print(f'{"crate":40}{"covered":>9}{"lines":>7}{"%":>8}')
print('-' * 64)
for c, (h, t) in sorted(crates.items()):
    print(f'{c:40}{h:>9}{t:>7}{pct(h, t):>7.1f}%' + ('   <--' if pct(h, t) < floor else ''))
H = sum(v[0] for v in crates.values())
T = sum(v[1] for v in crates.values())
print('-' * 64)
print(f'{"total (authored, non-test)":40}{H:>9}{T:>7}{pct(H, T):>7.1f}%')

print('\nlowest-covered files (20+ instrumented lines):')
for rel, h, t in sorted((f for f in files if f[2] >= 20), key=lambda f: f[1] / f[2])[:5]:
    print(f'  {pct(h, t):5.1f}%  {t - h:4} uncovered  {rel}')

print(f'\nper-line detail: {lcov_path}')
if pct(H, T) < floor:
    print(f'\nBELOW FLOOR — {pct(H, T):.1f}% against the {floor:.0f}% floor.')
    sys.exit(1)
print(f'\nabove floor: {pct(H, T):.1f}% of authored lines covered (floor: {floor:.0f}%).')
PY
