#!/usr/bin/env bash
# Does any contract extend its own code? (Code rent is the operator's.)
#
# # Why this exists, and why it is an allowlist
#
# `storage().instance().extend_ttl[_with_limits]` and
# `deployer().extend_ttl[_with_limits]` extend the instance **and** the code,
# and `extend_ttl_for_code[_with_limits]` the code alone, so every one is refused
# in contract source; `deployer().extend_ttl_for_contract_instance[_with_limits]`
# is the instance-only form.
#
# A line-by-line text match for the refused calls cannot hold that line:
# `cargo fmt` itself splits a long `e.storage().instance().extend_ttl(…)` across
# three lines, a local binding (`let d = e.deployer(); d.extend_ttl(…)`) hides
# the receiver, and a new code-extending API would not be named. So this reads
# each source file with comments stripped and method chains joined, and accepts
# an `extend_ttl*` call only on a receiver it knows extends no code:
#
#   <…>.persistent().extend_ttl*    persistent data entries
#   <…>.temporary().extend_ttl*     temporary data entries
#   <…>.deployer().extend_ttl_for_contract_instance*   the instance only
#   <…>.executable_refs().extend_ttl*                  reference entries (CAP-85)
#
# Anything else fails, including a call on a local binding: spell the receiver
# out. Contract and shared-crate sources (`contracts/*/src`, `crates/`) are
# read; test sources (`src/test.rs`) are excluded. Only the token's
# variants also have a wasm test of this (`tests/variant_wasm.rs`).
#
# Usage: scripts/code-extension-status.sh

set -uo pipefail
cd "$(dirname "$0")/.."

python3 - <<'PY'
import pathlib, re, sys

ALLOWED = re.compile(
    r"(\.persistent\(\)\.extend_ttl\w*"
    r"|\.temporary\(\)\.extend_ttl\w*"
    r"|\.deployer\(\)\.extend_ttl_for_contract_instance\w*"
    r"|\.executable_refs\(\)\.extend_ttl\w*)\s*\($"
)
call = re.compile(r"extend_ttl\w*\s*\(")

bad = []
checked = 0
for path in sorted(pathlib.Path("contracts").glob("*/src/**/*.rs")) + sorted(
    pathlib.Path("crates").rglob("*.rs")
):
    if path.name == "test.rs":
        continue
    src = path.read_text()
    # Strip comments, keeping line count so reported lines stay right.
    src = re.sub(r"/\*.*?\*/", lambda m: "\n" * m.group(0).count("\n"), src, flags=re.S)
    src = re.sub(r"//[^\n]*", "", src)
    lines = src.split("\n")
    # Join each line that starts with `.` onto the line before it.
    joined, origin = [], []
    for i, line in enumerate(lines, 1):
        if line.lstrip().startswith(".") and joined:
            joined[-1] += line.strip()
        else:
            joined.append(line)
            origin.append(i)
    for text, line_no in zip(joined, origin):
        compact = re.sub(r"\s+", "", text)
        for m in call.finditer(compact):
            checked += 1
            head = compact[: m.end()]
            if not ALLOWED.search(head):
                bad.append(f"{path}:{line_no}  {compact[max(0, m.start() - 50): m.end()]}")

if bad:
    print("FAIL  calls that may extend contract code:")
    for b in bad:
        print(f"        {b}")
    print("      Use deployer().extend_ttl_for_contract_instance for the instance, and")
    print("      spell the receiver out rather than calling through a binding.")
    sys.exit(1)
print(f"ok    {checked} extend_ttl calls, none on contract code")
PY
