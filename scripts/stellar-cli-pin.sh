# Sourced, not run: the stellar-cli every wasm in this repository is built
# with, and the checks that keep a build honest about where it ran.
#
# # Why the CLI is pinned like the compiler
#
# The wasm is built by `stellar contract build`, not by cargo directly,
# and the CLI's output is part of the artifact's bytes:
#
# - it writes its own version **and commit** into the contract meta (`cliver`,
#   readable with `stellar contract info meta --wasm <file>`);
# - it strips the contract spec (spec shaking v2), with its own code;
# - it compiles each package with `--crate-type=cdylib`, which decides whether
#   a crate declared `["cdylib", "rlib"]` is LTO'd;
# - it runs wasm-opt, bundled in the CLI, over the result.
#
# So the same source, `Cargo.lock` and toolchain give a different wasm hash
# under a different CLI — including a CLI that reports the same version but was
# built from another commit, since `cliver` records both. `rust-toolchain.toml`
# pins the compiler and rustup enforces it; nothing enforces a CLI unless a
# script does, so this file does, on version and commit.
#
# 28.1.0 matches the SDK's major version, reads protocol-28 ledger entries
# (`stellar-xdr` 28), and carries wasm-opt when built with its default
# `additional-libs` feature, as the Homebrew formula is; `require_optimised`
# checks that on every build, since the version line cannot. To move the pin: install the CLI, change both values,
# rebuild, and expect every wasm hash to change (`docs/runbook.md`, run records).

STELLAR_CLI_PIN="28.1.0"
STELLAR_CLI_PIN_COMMIT="c0f4d0da891bbf214c08b8c5035ae6db80e9a3bd"

# Fails (returns 1) unless `stellar --version` reports exactly the pinned
# version and commit. Callers decide whether that aborts.
require_pinned_stellar_cli() {
  if ! command -v stellar >/dev/null; then
    echo "FAIL  the stellar CLI is required on PATH (pinned: $STELLAR_CLI_PIN)" >&2
    return 1
  fi
  local line want
  line=$(stellar --version 2>/dev/null | head -n 1)
  want="stellar $STELLAR_CLI_PIN ($STELLAR_CLI_PIN_COMMIT)"
  if [[ "$line" != "$want" ]]; then
    echo "FAIL  found: ${line:-<no version output>}" >&2
    echo "      this repository builds with: $want" >&2
    echo "      (scripts/stellar-cli-pin.sh). A different CLI produces different wasm bytes." >&2
    return 1
  fi
}

# Fails (returns 1) unless Cargo's target directory is ./target.
# `stellar contract build` writes wherever `cargo metadata` says the target
# directory is — set by `CARGO_TARGET_DIR`, `CARGO_BUILD_TARGET_DIR` or
# `build.target-dir` in any `.cargo/config.toml` up the tree — while every
# script and test that reads the wasm reads ./target/wasm32v1-none/release. With
# the two apart, a build would land in one place and be measured, registered
# and tested from another, stale one, and pass. So this asks Cargo, the same
# source of truth the CLI uses, rather than inspecting any one setting.
require_default_target_dir() {
  local have want
  have=$(cargo metadata --format-version 1 --no-deps 2>/dev/null \
    | python3 -c 'import json, os, sys; print(os.path.realpath(json.load(sys.stdin)["target_directory"]))') || {
    echo "FAIL  could not read the target directory from \`cargo metadata\`" >&2
    return 1
  }
  want=$(python3 -c 'import os, sys; print(os.path.realpath(sys.argv[1]))' "$(pwd -P)/target")
  if [[ "$have" != "$want" ]]; then
    echo "FAIL  Cargo's target directory is $have; the wasm gates read $want." >&2
    echo "      Unset CARGO_TARGET_DIR / CARGO_BUILD_TARGET_DIR, or remove build.target-dir," >&2
    echo "      for this repository's scripts." >&2
    return 1
  fi
}

# Fails (returns 1) if rustflags reach the build from anywhere: an environment
# variable or a Cargo config file. `RUSTFLAGS`, `CARGO_ENCODED_RUSTFLAGS` and
# the target-specific form make the CLI skip its path remapping with only a
# warning; a `rustflags` key in a config file (`[build]`, `[target.<triple>]`,
# a `cfg(…)` target, dotted or inline-table form)
# overrides the CLI's own `CARGO_BUILD_RUSTFLAGS`, which drops the remapping
# too; and any of them changes the compiled bytes. Cargo reads
# `.cargo/config[.toml]` in this directory and every parent up to `/`, and in
# `$CARGO_HOME` (default `~/.cargo`), so all of those are checked.
require_no_rustflags() {
  local v found=0
  for v in RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS CARGO_TARGET_WASM32V1_NONE_RUSTFLAGS; do
    if [[ -n "${!v:-}" ]]; then
      echo "FAIL  $v is set; it changes the wasm this repository builds. Unset it." >&2
      found=1
    fi
  done
  local cfg
  while IFS= read -r cfg; do
    echo "FAIL  $cfg sets rustflags; it changes the wasm this repository builds." >&2
    found=1
  done < <(python3 - "$(pwd -P)" "${CARGO_HOME:-$HOME/.cargo}" <<'PY'
import os, re, sys
start, cargo_home = sys.argv[1], sys.argv[2]
dirs, d = [], start
while True:
    dirs.append(os.path.join(d, ".cargo"))
    parent = os.path.dirname(d)
    if parent == d:
        break
    d = parent
dirs.append(cargo_home)
seen = set()
for base in dirs:
    for name in ("config", "config.toml"):
        f = os.path.realpath(os.path.join(base, name))
        if f in seen or not os.path.isfile(f):
            continue
        seen.add(f)
        with open(f, encoding="utf-8", errors="replace") as fh:
            for line in fh:
                if re.search(r"\brustflags\s*=", line.split("#", 1)[0]):
                    print(f)
                    break
PY
  )
  return "$found"
}

# The version line does not say whether the CLI was built with its
# `additional-libs` feature, and one built without it — `cargo install
# --no-default-features`, the usual install on a headless Linux box — prints the
# pinned line, skips wasm-opt with a warning on stderr and exits 0. So the
# optimiser is checked on each build's own output: pass the file holding the
# CLI's stderr (`--quiet` would suppress the warning, so do not build quietly).
require_optimised() {
  local log="$1" pkg="$2"
  if grep -q "Optimization skipped" "$log"; then
    echo "FAIL  $pkg: stellar-cli skipped wasm-opt (built without its additional-libs feature);" >&2
    echo "      the artifact is not the optimised build this repository ships." >&2
    return 1
  fi
}
