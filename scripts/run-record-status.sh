#!/usr/bin/env bash
# Do the committed run records describe *this* source?
#
# # Why this exists
#
# A run record's `commit` field is stamped from `git rev-parse HEAD` at run
# time, and the run that matters is the one made *before* the commit — so the
# field routinely names a commit that does not contain the code that ran. What
# ties a record to code is `wasmHashes` (`tools/cli/runs/README.md`), because
# those values come from the ledger's own response to `uploadContractWasm`
# rather than from a local digest.
#
# A wrong `commit` field does not make the evidence unsound: the build is
# byte-reproducible across paths, so the hashes can be checked against any tree.
#
# So: run the comparison instead of asserting it.
#
# # What it does NOT buy
#
# It compares recorded hashes against **whatever is in `target/`**, so it must
# run after `build-wasm.sh` — against a stale target it would compare the
# records to yesterday's contracts and cheerfully report ANCHORED. `check.sh`
# orders it accordingly.
#
# It says nothing about whether a record's `commit` field is *correct*. It
# answers only "do these bytes reproduce from the tree in front of me" — which
# is the question an assessor actually asks, and the one the `commit` field
# cannot answer at all.
#
# It does not verify that the deployment on the public network still exists, or
# that the steps in the record were meaningful. It checks bytes.
#
# # Why PARTIAL is not a failure
#
# Older records are *expected* to drift: a record matches on the contracts that
# have not changed since it was made and not on those that have. A record going
# stale is not a defect. What is a defect is
# a hash filed under the wrong contract — `rule_engine`'s recorded hash matching
# the `rule_whitelist` artifact would mean the CLI uploaded one contract's
# bytecode under another's name, and that is the only thing here that exits 1.
#
# `--require-current` adds the stricter rule: the newest `ok: true`
# testnet record per scenario (`happy-path`, `roles`) and variant must be fully
# ANCHORED. That is deliberately opt-in — as a default it would make `check.sh`
# red on every contract edit until someone re-ran testnet, and a gate that is
# red by default is a gate people stop reading.

set -uo pipefail
cd "$(dirname "$0")/.."

REQUIRE_CURRENT=0
case "${1:-}" in
  '')                 ;;
  --require-current)  REQUIRE_CURRENT=1 ;;
  # Rejected rather than ignored. The only argument here is the one that makes
  # this stricter, so silently swallowing `--require_current` or `--require`
  # would report a pass that nobody asked for — the failure mode where a gate
  # is present, green, and inert.
  *) printf 'usage: %s [--require-current]\n' "$0" >&2; exit 2 ;;
esac

REQUIRE_CURRENT="$REQUIRE_CURRENT" python3 - <<'PY'
import glob, hashlib, json, os, re, sys

ART = 'target/wasm32v1-none/release'
RUNS = 'tools/cli/runs'
require_current = os.environ['REQUIRE_CURRENT'] == '1'

wasms = sorted(glob.glob(f'{ART}/*.wasm'))
if not wasms:
    print(f'FAIL  no wasm in {ART} — run ./scripts/build-wasm.sh first')
    sys.exit(1)

# hash -> artifact name, for the current tree.
by_hash = {}
for p in wasms:
    by_hash[hashlib.sha256(open(p, 'rb').read()).hexdigest()] = os.path.basename(p)[:-5]

# Committed counterparts the scenarios deploy but this workspace does not
# build: `permission55`, which `scenario roles` deploys from the fixture the
# Rust suites test against (`fixtures/README.md`). A record's hash for it is
# anchored by the committed file, as the others are by `target/`.
for p in sorted(glob.glob('fixtures/*.wasm')):
    by_hash[hashlib.sha256(open(p, 'rb').read()).hexdigest()] = os.path.basename(p)[:-5]

# A record's `wasmHashes` keys are contract names, and one of them is not an
# artifact name: the token is deployed from whichever variant the run selected,
# so `cmtat_token` legitimately resolves to any of the three wrappers.
#
# ⚠ Spelled out rather than matched by prefix. `cmtat_token` is a prefix of
# `cmtat_token_standard` which is a prefix of `cmtat_token_standard_debt`, so a
# prefix match confuses them — silently comparing Standard against
# Standard+Debt, for one.
ALIASES = {
    'cmtat_token': {
        'cmtat_token_light',
        'cmtat_token_standard',
        'cmtat_token_standard_debt',
    },
}


# A record that names its variant narrows the alias to that variant's wrapper,
# so a `standard` record whose token hash is the Light build is MISFILED, not
# ANCHORED.
TOKEN_ARTIFACT = {
    'light': 'cmtat_token_light',
    'standard': 'cmtat_token_standard',
    'standard-debt': 'cmtat_token_standard_debt',
}


def permitted(key, variant=None):
    if key == 'cmtat_token' and variant in TOKEN_ARTIFACT:
        return {TOKEN_ARTIFACT[variant]}
    return ALIASES.get(key, {key})


status = 0
counts = {'ANCHORED': 0, 'PARTIAL': 0, 'STALE': 0, 'NO HASHES': 0}
records = {}

for path in sorted(glob.glob(f'{RUNS}/*.json')):
    d = json.load(open(path))
    hashes = d.get('wasmHashes') or {}
    name = os.path.basename(path)

    if not hashes:
        counts['NO HASHES'] += 1
        records[name] = ('NO HASHES', d)
        print(f'  ----  {name}  (no wasmHashes — aborted before deployment)')
        continue

    matched, misfiled = [], []
    for key, h in hashes.items():
        art = by_hash.get(h)
        if art is None:
            continue
        matched.append(key)
        if art not in permitted(key, d.get('variant')):
            misfiled.append((key, art, h))

    # A misfiled hash still reproduces from *some* artifact, so the arithmetic
    # alone would print ANCHORED — the good verdict, in the more prominent
    # place, one line above the failure. Say MISFILED instead.
    if misfiled:
        verdict = 'MISFILED'
    elif len(matched) == len(hashes):
        verdict = 'ANCHORED'
    elif matched:
        verdict = 'PARTIAL'
    else:
        verdict = 'STALE'
    counts[verdict] = counts.get(verdict, 0) + 1
    records[name] = (verdict, d)

    commit = (d.get('commit') or '?')[:8]
    print(f'  {verdict:9s} {name}  {len(matched)}/{len(hashes)} reproduce  '
          f'(commit field: {commit})')

    for key, art, h in misfiled:
        print(f'  FAIL      {name}: `{key}` hash {h[:16]}… is the '
              f'{art} artifact — a contract deployed under another\'s name')
        status = 1

total = sum(counts.values())
print()
print(f'  {counts["ANCHORED"]} anchored · {counts["PARTIAL"]} partial · '
      f'{counts["STALE"]} stale · {counts["NO HASHES"]} without hashes'
      + (f' · {counts["MISFILED"]} misfiled' if counts.get('MISFILED') else '')
      + f'  ({total} record{"" if total == 1 else "s"})')

# The evidence subset: newest ok:true testnet record per scenario
# and variant.
#
# The variant tag sits between a fixed prefix and the ISO timestamp, so it is
# anchored on both sides here. An unanchored `-standard-` would also match every
# `-standard-debt-` record.
SCENARIOS = ('happy-path', 'roles')
VARIANTS = ('light', 'standard', 'standard-debt')
newest = {}
for name, (verdict, d) in records.items():
    if d.get('network') != 'testnet' or not d.get('ok'):
        continue
    # `ok` is the harness's verdict; recompute it from the steps rather than
    # trust the field alone.
    if not all(st.get('ok') for st in d.get('steps', [])):
        print(f'  FAIL      {name}: ok is true but a step failed')
        status = 1
        continue
    for sc in SCENARIOS:
        for v in VARIANTS:
            if re.match(rf'^{re.escape(sc)}-testnet-{re.escape(v)}-\d{{4}}-\d\d-\d\dT', name):
                # The filename is what selects the record; the record must agree.
                if d.get('scenario') != sc or d.get('variant') != v:
                    print(f'  FAIL      {name}: records scenario {d.get("scenario")!r}, '
                          f'variant {d.get("variant")!r}')
                    status = 1
                    continue
                if (sc, v) not in newest or name > newest[(sc, v)][0]:
                    newest[(sc, v)] = (name, verdict)

print()
for sc in SCENARIOS:
    for v in VARIANTS:
        label = f'{sc} {v}'
        if (sc, v) not in newest:
            print(f'  newest testnet {label:25s} — none recorded')
            if require_current:
                status = 1
            continue
        name, verdict = newest[(sc, v)]
        print(f'  newest testnet {label:25s} {verdict}  {name}')
        if require_current and verdict != 'ANCHORED':
            print(f'  FAIL      the {label} evidence no longer describes this source — re-run '
                  f'`scenario {sc} -n testnet --variant {v}`')
            status = 1

sys.exit(status)
PY