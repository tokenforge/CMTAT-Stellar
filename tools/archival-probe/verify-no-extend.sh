#!/usr/bin/env bash
# Prove the probe cannot extend a TTL — the one property it has.
#
# The probe is only valid if nothing it does resets the entry's clock. That is
# a claim about compiled bytecode, not about source: a helper added three calls
# down would still be an extend, and the write would still succeed, and the
# entry would still read back. The failure is silent and costs a week.
#
# So check the wasm's host-function imports. `extend_ttl` on persistent storage
# lowers to `l.7` (`extend_contract_data_ttl`) and on instance storage to `l.8`
# (`extend_current_contract_instance_and_code_ttl`) — established by building
# variants that call each and diffing the import sets against this one.
#
# Note what does NOT work: grepping the wasm for "extend". Soroban's imports are
# numbered, never named, so that search returns clean for a contract that
# extends on every call.

set -euo pipefail
cd "$(dirname "$0")"

WASM=target/wasm32v1-none/release/archival_probe.wasm
[[ -f "$WASM" ]] || { echo "no wasm at $WASM — run cargo build --release --target wasm32v1-none"; exit 2; }

# Each wasm import is: modlen, mod, namelen, name, ... — so `01 6C 01 37` is
# the two-byte module "l" followed by the one-byte name "7".
uv run python - "$WASM" <<'PY'
import sys, pathlib
blob = pathlib.Path(sys.argv[1]).read_bytes()
BANNED = {b"\x01l\x017": "l.7  extend_contract_data_ttl",
          b"\x01l\x018": "l.8  extend_current_contract_instance_and_code_ttl"}
found = [d for sig, d in BANNED.items() if sig in blob]
if found:
    print("FAIL  the probe imports a TTL-extension host function:")
    for d in found:
        print(f"        {d}")
    print("      It resets the clock it exists to let run down. See src/lib.rs.")
    sys.exit(1)
print(f"ok    no TTL-extension import in {len(blob)}-byte wasm — the probe cannot extend anything")
PY
