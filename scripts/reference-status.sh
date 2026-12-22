#!/usr/bin/env bash
# Report ported-reference-suite coverage, and check the register against the tree.
#
# The sibling of `conformance-status.sh`, and it exists for the same reason:
# `docs/reference-tests.md` is the register that the argument to an assessor
# rests on — *"we ported CMTA's own suite and we pass it, except for these
# documented divergences"* — and a register nobody checks drifts.
#
# The drift it catches is invisible to every other gate: a suite listed
# `not ported` in the changeset that ports it, or an `#[ignore]` reason citing
# a contract surface that exists. Both leave `cargo test` green.
#
# What this checks, none of which `cargo test` can tell you:
#
#   1. every ported suite file is named in the register        (drift, one way)
#   2. no register row says `not ported` for a file that exists (drift, the other)
#   3. the measured pass/skip counts, per suite and in total, so the register's
#      prose can be compared against them
#   4. optionally, that the register accounts for every upstream reference file
#
# Counts are measured from a real test run, never accumulated by hand.
#
#   ./scripts/reference-status.sh                  summary + drift check
#   ./scripts/reference-status.sh --list           per-suite detail
#   ./scripts/reference-status.sh --check-upstream also fetch CMTA/CMTAT's file
#                                                  list and report anything the
#                                                  register never mentions
#
# Exits non-zero on any drift, so it can gate a commit.

set -euo pipefail

cd "$(dirname "$0")/.."

REGISTER="docs/reference-tests.md"
SUITE_DIR="contracts/cmtat-token/tests/reference"
# The pinned upstream, matching every ported file's header.
UPSTREAM_TAG="v3.3.0-rc3"

LIST=0
CHECK_UPSTREAM=0
for arg in "$@"; do
  case "$arg" in
    --list) LIST=1 ;;
    --check-upstream) CHECK_UPSTREAM=1 ;;
    *) echo "unknown option: $arg" >&2; exit 2 ;;
  esac
done

[[ -f "$REGISTER" ]]  || { echo "register not found at $REGISTER" >&2; exit 1; }
[[ -d "$SUITE_DIR" ]] || { echo "suite not found at $SUITE_DIR" >&2; exit 1; }

# `--list` on the test binary would give names without pass/skip, so run it.
# `--no-fail-fast` because a red suite must still be countable.
RESULTS=$(mktemp)
trap 'rm -f "$RESULTS"' EXIT
cargo test -p cmtat-token --test reference --no-fail-fast 2>&1 \
  | grep -E '^test .* \.\.\. (ok|ignored)' > "$RESULTS" || true

python3 - "$REGISTER" "$SUITE_DIR" "$RESULTS" "$LIST" "$CHECK_UPSTREAM" "$UPSTREAM_TAG" <<'PY'
import collections, json, os, re, sys, urllib.request

register_path, suite_dir, results_path, do_list, check_upstream, tag = sys.argv[1:7]
do_list, check_upstream = do_list == '1', check_upstream == '1'
register = open(register_path).read()

# The eight §A2 files come from CMTA/SnapshotEngine, not CMTA/CMTAT, and are
# counted separately because the register reports them separately.
A2 = {'snapshot_scheduling', 'snapshot_rescheduling', 'snapshot_unschedule',
      'snapshot_get_next', 'snapshot_zero_planned', 'snapshot_one_planned',
      'snapshot_multiple_planned', 'snapshot_exact'}

per = collections.defaultdict(lambda: [0, 0])
for line in open(results_path):
    m = re.match(r'^test (\S+) \.\.\. (ok|ignored)', line)
    if not m:
        continue
    name, status = m.groups()
    if '::' not in name:      # the registration-guard test, not a ported case
        continue
    per[name.split('::')[0]][0 if status == 'ok' else 1] += 1

files = sorted(f[:-3] for f in os.listdir(suite_dir) if f.endswith('.rs'))
problems = []

if do_list:
    print(f'{"suite":44s}{"pass":>5}{"skip":>6}')
    print('-' * 55)

tot = {'A': [0, 0], 'A2': [0, 0]}
for f in files:
    passed, skipped = per.get(f, [0, 0])
    section = 'A2' if f in A2 else 'A'
    tot[section][0] += passed
    tot[section][1] += skipped

    if f'{f}.rs' not in register:
        problems.append(f'{f}.rs is ported but never named in {register_path}')
    if re.search(rf'`{re.escape(f)}\.rs`\s*\|\s*not ported', register):
        problems.append(f'{f}.rs exists and passes, but the register still says "not ported"')
    if passed == 0 and skipped == 0:
        problems.append(f'{f}.rs ran no tests at all — is it declared in tests/reference.rs?')

    # Per-row checks. The totals check below catches a wrong grand total; these
    # catch a wrong *row*: one describing work since done, while the arithmetic
    # elsewhere still sums.
    row = next((l for l in register.splitlines()
                if f'`{f}.rs`' in l and ('**ported**' in l or '**in progress**' in l)), None)
    if row:
        # (a) An explicit "K skipped" that disagrees with the tree. Only the
        #     skip figure is checked, never the pass figure: several rows
        #     legitimately count upstream tests only and add ours separately
        #     ("all 13 of this file real and passing ... the module holds 31"), so a pass
        #     comparison would false-positive on exactly the rows doing the
        #     right thing.
        m = re.search(r'(?:;|,)\s*(?:(\d+)|none)\s+(?:skipped|ignored)', row)
        if m:
            claimed = int(m.group(1)) if m.group(1) else 0
            if claimed != skipped:
                problems.append(
                    f'{f}.rs: the register says {claimed} skipped, the tree measures {skipped}')
        # (b) Stale blocker language on a suite with nothing skipped: a row
        #     calling tests "blocked" on a dependency that exists.
        if skipped == 0:
            for phrase in ('blocked', 'not fixed', 'still blocks', 'not implemented'):
                if phrase in row.lower():
                    problems.append(
                        f'{f}.rs: nothing is skipped, but its row still says "{phrase}"')
                    break

    if do_list:
        print(f'{f:44s}{passed:>5}{skipped:>6}' + ('   §A2' if section == 'A2' else ''))

if check_upstream:
    url = f'https://api.github.com/repos/CMTA/CMTAT/git/trees/{tag}?recursive=1'
    try:
        tree = json.load(urllib.request.urlopen(url, timeout=30))['tree']
        common = sorted(p['path'][len('test/'):] for p in tree
                        if p['path'].startswith('test/common/') and p['path'].endswith('.js'))
        missing = [c for c in common if c not in register]
        print(f'\nupstream {tag}: {len(common)} files under test/common/, '
              f'{len(missing)} unaccounted for in the register')
        for m in missing:
            problems.append(f'upstream {m} is not mentioned anywhere in the register')
    except Exception as exc:                                   # noqa: BLE001
        print(f'\nupstream check skipped: {exc}')

# The register states its totals in prose. Parse and compare them: a count kept
# by hand is a count that drifts.
for section, pattern in (
    ('A',  r"§A's (\d+) ported files: (\d+) real and passing, (\d+)\s*\n?\s*skipped"),
    ('A2', r"§A2 adds (\d+) real and (\d+) skipped\s*\n?\s*across (\d+) files"),
):
    m = re.search(pattern, register)
    if not m:
        problems.append(f'could not find §{section}\'s stated totals in the register')
        continue
    if section == 'A':
        n_files, n_pass, n_skip = (int(x) for x in m.groups())
        actual = (len(files) - len(A2 & set(files)), tot['A'][0], tot['A'][1])
    else:
        n_pass, n_skip, n_files = (int(x) for x in m.groups())
        actual = (len(A2 & set(files)), tot['A2'][0], tot['A2'][1])
    if (n_files, n_pass, n_skip) != actual:
        problems.append(
            f'§{section}: register says {n_files} files / {n_pass} passing / {n_skip} skipped, '
            f'tree measures {actual[0]} / {actual[1]} / {actual[2]}'
        )

print()
print(f'§A  (CMTA/CMTAT)      {len(files) - len(A2 & set(files)):>3} files  '
      f'{tot["A"][0]:>4} passing  {tot["A"][1]:>3} skipped')
print(f'§A2 (SnapshotEngine)  {len(A2 & set(files)):>3} files  '
      f'{tot["A2"][0]:>4} passing  {tot["A2"][1]:>3} skipped')
print()
print('Counts are measured, not accumulated. A skip is only legitimate with a')
print(f'reason recorded in {register_path} — this script cannot judge that.')

if problems:
    print(f'\nDRIFT — {len(problems)} problem(s):')
    for p in problems:
        print(f'  - {p}')
    sys.exit(1)
print('\nno drift: every ported suite is registered and no row contradicts the tree.')
PY
