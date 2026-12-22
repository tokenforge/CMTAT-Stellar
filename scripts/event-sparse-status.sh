#!/usr/bin/env bash
# Does every map-form event publish all of its keys?
#
# # Why this exists
#
# A `#[contractevent]` in map form leaves out any field whose value is void or
# `None` (CAP-86, "sparse" events, soroban-sdk 28) unless the event is declared
# `sparse = false`. That changes the wire format an indexer sees — a
# cleared role provider or engine would publish no `provider` / `engine` key at
# all instead of a void one — and it does so silently, under a green build.
#
# The suite publishes every key: **every map-form event declares
# `sparse = false`**, whatever its fields (`cmtat-token/src/events.rs`, module
# header). The rule is unconditional on purpose. A rule keyed on the field types
# ("events with an `Option` field") has to recognise every spelling of
# "can be void" — an `Option` behind a type alias, a unit field, a struct with
# any visibility — and a gate that reads source text cannot. Declaring it
# everywhere costs nothing on the wire for an event with no void field, and
# leaves nothing for the gate to recognise. Single-value and vec events carry
# no map, so the flag does not apply to them (on either it is a compile error).
#
# What it cannot parse — an event declared through `cfg_attr`, through an
# aliased path (`sdk::contractevent`) or a renamed import, or an attribute whose
# arguments hold a `)` inside a string — it does not skip: every
# `contractevent` token outside comments and `use` lines must belong to an
# attribute it matched, or the gate fails.
#
# Usage: scripts/event-sparse-status.sh

set -uo pipefail
cd "$(dirname "$0")/.."

python3 - <<'PY'
import pathlib, re, sys

files = sorted(pathlib.Path("contracts").glob("*/src/**/*.rs")) + sorted(
    pathlib.Path("crates").rglob("*.rs")
)
# Comments are stripped first, so a comment quoting an attribute is not counted
# as an event and a comment inside an attribute cannot satisfy the check; every
# attribute is then matched wherever it sits, two on one line included.
attr = re.compile(
    r"#\[\s*(?:::)?(?:soroban_sdk\s*::\s*)?contractevent\s*(\((?P<args>[^)]*)\))?\s*\]"
)


def strip_comments(src):
    src = re.sub(r"/\*.*?\*/", lambda m: "\n" * m.group(0).count("\n"), src, flags=re.S)
    return re.sub(r"//[^\n]*", "", src)
item = re.compile(r"\b(?:pub(?:\s*\([^)]*\))?\s+)?struct\s+(?P<name>\w+)")

token = re.compile(r"\bcontractevent\b")
use_stmt = re.compile(r"\buse\b[^;]*;", re.S)

bad = []
unparsed = []
checked = single = 0
for path in files:
    src = strip_comments(path.read_text())
    matched = list(attr.finditer(src))
    tokens = len(token.findall(use_stmt.sub("", src)))
    if tokens != len(matched):
        unparsed.append(f"{path}: {tokens} `contractevent` tokens, {len(matched)} parsed attributes")
    for m in matched:
        args = m.group("args") or ""
        if re.search(r'data_format\s*=\s*"(single-value|vec)"', args):
            single += 1
            continue
        checked += 1
        if not re.search(r"\bsparse\s*=\s*false\b", args):
            line = src[: m.start()].count("\n") + 1
            s = item.search(src, m.end())
            bad.append(f"{path}:{line} {s.group('name') if s else '?'}")

if unparsed:
    print("FAIL  `contractevent` used in a form this gate cannot parse:")
    for u in unparsed:
        print(f"        {u}")
    print("      Write the attribute as #[contractevent(...)] or #[soroban_sdk::contractevent(...)].")
    sys.exit(1)
if bad:
    print("FAIL  map-form events without `sparse = false`:")
    for b in bad:
        print(f"        {b}")
    print("      Add `sparse = false` to the #[contractevent(...)] attribute.")
    sys.exit(1)
print(f"ok    {checked} map-form events, all `sparse = false` ({single} single-value or vec)")
PY
