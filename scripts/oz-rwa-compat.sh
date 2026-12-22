#!/usr/bin/env bash
# How far does each token variant's interface match OpenZeppelin's RWA token?
#
# OpenZeppelin's RWA token (`stellar-contracts`, `examples/rwa/token`) is the
# shape T-REX (ERC-3643) tooling on Stellar is written against. This
# compares the compiled interfaces, not the source: `stellar contract info
# interface` on OpenZeppelin's wasm and on each of our three variants, graded
# per function and event at three levels (docs/trex-compatibility.md):
#
#   wire   what a raw invocation or an indexer sees: positional argument types,
#          the success value (a `Result<T, Error>` is `T` on success and a
#          contract error on failure either way; a `MuxedAddress` parameter
#          accepts an address), event topics by type, and event data keys
#   names  argument names too, which a client passing arguments by name uses
#          (`stellar contract invoke -- f --arg`, generated bindings)
#   spec   the declared spec exactly
#
# Usage: scripts/oz-rwa-compat.sh <stellar-contracts checkout> [--markdown]
#
# Builds OpenZeppelin's example with `stellar contract build` into a temporary
# target directory, so the checkout is left as it was, and reads our wasm from
# target/ (run scripts/build-wasm.sh first). Report only: it changes nothing and
# gates nothing; `contracts/cmtat-token/tests/variant_wasm.rs` holds the
# signatures the token matches.
#
# Signatures only. Error numbers are compared as declared, not as raised, and
# nothing here compares roles, behaviour, or which error a situation raises;
# docs/trex-compatibility.md covers those from the sources.
set -euo pipefail

OZ="${1:?usage: $0 <stellar-contracts checkout> [--markdown]}"
FORMAT="${2:-}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WORK="$(mktemp -d)"
trap 'rm -rf "${WORK:?}"' EXIT

OZ_COMMIT="$(git -C "$OZ" rev-parse --short HEAD)"
CARGO_TARGET_DIR="$WORK/target" stellar contract build --quiet \
  --manifest-path "$OZ/Cargo.toml" --package rwa-token-example --out-dir "$WORK/oz" \
  > "$WORK/build.log" 2>&1 || { cat "$WORK/build.log" >&2; exit 1; }
stellar contract info interface --wasm "$WORK/oz/rwa_token_example.wasm" --output json > "$WORK/oz.json" 2>/dev/null
for v in light standard standard_debt; do
  stellar contract info interface --output json \
    --wasm "$ROOT/target/wasm32v1-none/release/cmtat_token_$v.wasm" > "$WORK/$v.json" 2>/dev/null
done

uv run python -I - "$WORK" "$OZ_COMMIT" "$FORMAT" <<'PY'
import json
import sys
from pathlib import Path

work, oz_commit, fmt = Path(sys.argv[1]), sys.argv[2], sys.argv[3]
VARIANTS = ["light", "standard", "standard_debt"]
LABEL = {"light": "Light", "standard": "Standard", "standard_debt": "Standard+Debt"}


def ty(entry):
    # stellar-cli 28 names the field "type"; 27 named it "type_".
    return entry["type"] if "type" in entry else entry["type_"]


def load(name):
    out = {"fn": {}, "ev": [], "err": {}}
    for entry in json.loads((work / f"{name}.json").read_text()):
        kind, v = next(iter(entry.items()))
        if kind == "function_v0":
            out["fn"][v["name"]] = ([(i["name"], ty(i)) for i in v["inputs"]], v["outputs"])
        elif kind == "event_v0":
            out["ev"].append((v["name"], tuple(v["prefix_topics"]), v["params"], v["data_format"]))
        elif kind == "udt_error_enum_v0":
            for c in v["cases"]:
                out["err"][c["value"]] = f"{v['name']}::{c['name']}"
    return out


def unwrap(outputs):
    if len(outputs) == 1 and isinstance(outputs[0], dict) and "result" in outputs[0]:
        ok = outputs[0]["result"]["ok_type"]
        return [] if ok == "void" else [ok]
    return outputs


def accepts(ours, theirs):
    return ours == theirs or (ours == "muxed_address" and theirs == "address")


def grade_fn(theirs, ours):
    if ours is None:
        return "missing"
    (ti, to), (oi, oo) = theirs, ours
    if (ti, to) == (oi, oo):
        return "spec"
    wire = len(ti) == len(oi) and all(accepts(o[1], t[1]) for t, o in zip(ti, oi)) and unwrap(to) == unwrap(oo)
    if not wire:
        return "no"
    return "names" if [n for n, _ in ti] == [n for n, _ in oi] else "wire"


def event_shape(params, data_format):
    topics = [ty(p) for p in params if p["location"] == "topic_list"]
    data = {p["name"]: ty(p) for p in params if p["location"] == "data"}
    return topics, data_format, data


def grade_ev(theirs, candidates):
    t_topics, t_fmt, t_data = event_shape(*theirs)
    best = "missing"
    for params, data_format in candidates:
        o_topics, o_fmt, o_data = event_shape(params, data_format)
        if o_topics != t_topics or o_fmt != t_fmt:
            best = "no" if best == "missing" else best
            continue
        if t_fmt != "map":
            # positional data: compare the value types in order
            if list(o_data.values()) == list(t_data.values()):
                return "identical"
            best = "no" if best == "missing" else best
            continue
        if o_data == t_data:
            return "identical"
        if all(o_data.get(k) == t for k, t in t_data.items()):
            best = "superset"
        elif best == "missing":
            best = "no"
    return best


oz = load("oz")
ours = {v: load(v) for v in VARIANTS}

fn_rows = [(name, {v: grade_fn(f, ours[v]["fn"].get(name)) for v in VARIANTS}) for name, f in sorted(oz["fn"].items())]
ev_rows = []
for struct, prefix, params, data_format in oz["ev"]:
    grades = {}
    for v in VARIANTS:
        cands = [(p, f) for _, pre, p, f in ours[v]["ev"] if pre == prefix]
        grades[v] = grade_ev((params, data_format), cands)
    ev_rows.append((struct, "/".join(prefix), grades))
err_rows = [(code, name, {v: ours[v]["err"].get(code) for v in VARIANTS}) for code, name in sorted(oz["err"].items())]

FN_MARK = {"spec": "spec", "names": "names", "wire": "wire", "no": "**no**", "missing": "—"}
EV_MARK = {"identical": "identical", "superset": "adds data keys", "no": "**no**", "missing": "—"}

def count(rows, v, keys):
    return sum(g[v] in keys for *_, g in rows)

print(f"OpenZeppelin stellar-contracts {oz_commit}, examples/rwa/token: "
      f"{len(oz['fn'])} functions, {len(oz['ev'])} events, {len(oz['err'])} error codes\n")
print("| | " + " | ".join(LABEL[v] for v in VARIANTS) + " |")
print("| --- | " + " | ".join("---" for _ in VARIANTS) + " |")
rows = [
    ("functions match on the wire", lambda v: count(fn_rows, v, {"spec", "names", "wire"})),
    ("… and by argument name", lambda v: count(fn_rows, v, {"spec", "names"})),
    ("… and in the declared spec", lambda v: count(fn_rows, v, {"spec"})),
    ("functions that differ on the wire", lambda v: count(fn_rows, v, {"no"})),
    ("functions absent", lambda v: count(fn_rows, v, {"missing"})),
    ("events identical", lambda v: count(ev_rows, v, {"identical"})),
    ("events that add data keys", lambda v: count(ev_rows, v, {"superset"})),
    ("events that differ", lambda v: count(ev_rows, v, {"no"})),
    ("events absent", lambda v: count(ev_rows, v, {"missing"})),
    ("OpenZeppelin error numbers ours also declares, same meaning", None),
    ("our functions beyond OpenZeppelin's", lambda v: len(set(ours[v]["fn"]) - set(oz["fn"]))),
]
for label, f in rows:
    if f is None:
        cells = []
        for v in VARIANTS:
            same = sum(1 for code, _, g in err_rows if g[v] is not None)
            cells.append(str(same))
        print(f"| {label} | " + " | ".join(cells) + " |")
        continue
    total = len(oz["fn"]) if label.startswith(("functions", "…")) else len(oz["ev"]) if label.startswith("events") else ""
    print(f"| {label} | " + " | ".join(f"{f(v)}" + (f" / {total}" if total else "") for v in VARIANTS) + " |")

if fmt == "--markdown":
    print("\n| function | " + " | ".join(LABEL[v] for v in VARIANTS) + " |")
    print("| --- | " + " | ".join("---" for _ in VARIANTS) + " |")
    for name, g in fn_rows:
        print(f"| `{name}` | " + " | ".join(FN_MARK[g[v]] for v in VARIANTS) + " |")
    print("\n| event | topics | " + " | ".join(LABEL[v] for v in VARIANTS) + " |")
    print("| --- | --- | " + " | ".join("---" for _ in VARIANTS) + " |")
    for struct, prefix, g in ev_rows:
        # A topic ours declares more than once (a plain and a muxed form) is
        # graded by its best match; say so, since the other form may differ.
        def mark(v):
            n = sum(1 for _, pre, _, _ in ours[v]["ev"] if "/".join(pre) == prefix)
            return EV_MARK[g[v]] + (f" ({n} declarations)" if n > 1 else "")
        print(f"| `{struct}` | `{prefix}` | " + " | ".join(mark(v) for v in VARIANTS) + " |")
    print("\n| code | OpenZeppelin | ours |")
    print("| --- | --- | --- |")
    for code, name, g in err_rows:
        mine = g["standard_debt"]
        print(f"| {code} | `{name}` | {('`' + mine + '`') if mine else '—'} |")
PY
