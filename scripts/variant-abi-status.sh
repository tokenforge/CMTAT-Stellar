#!/usr/bin/env bash
# Does each deployment variant export exactly the surface it is defined to have?
#
# # Why this exists
#
# The token ships as three variants — Light, Standard, Standard+Debt — selected
# by Cargo features over one core crate. Two things hold about the mechanism,
# and the second is the reason for this file:
#
#   1. `#[contractimpl]` exports and the `contractspecv0` spec section **do**
#      survive the rlib -> cdylib boundary. A wrapper needs only
#      `use cmtat_token as _;`, not a re-export.
#
#   2. Cargo features subtract exports per variant **only under `-p`**.
#      `cargo build --workspace` unifies features across the dependency graph,
#      so the feature-free wrapper exports the debt-gated function anyway. It
#      compiles clean. It would deploy clean.
#
# That second one is a silent wrong answer under a green build. A Light token built by a `--workspace`
# invocation carries debt entry points it is defined not to have, and nothing
# anywhere else would notice — not `cargo test`, not the size gate, not
# `surface-status.sh`, which asks whether an entry point is *documented*, never
# whether it should *exist in this variant*.
#
# The mitigation cannot be "remember to pass -p": discipline does not survive a
# year, but a register does. So: this script builds each variant per-package,
# reads the ABI off the wasm, and diffs it against a checked-in expectation that
# a reviewer can read as *"this is Light's surface"*.
#
# # The ABI comes from the wasm, never from the source
#
# Same reasoning as `surface-status.sh`, and the same extraction: a source grep
# runs past `#[contractimpl]` into the mock contracts in `#[cfg(test)] mod test`
# and cannot see what the macro actually exports. `contractspecv0` in the built
# wasm *is* the ABI.
#
# # Nesting is asserted, not assumed
#
# Our three variants nest — Light's surface is a subset of Standard's, which is
# a subset of Standard+Debt's — and that is worth checking mechanically because
# **the reference's do not**. `forcedBurn` is defined at `0_CMTATBaseCore.sol:240`
# and nowhere else, so upstream it is a Light-only entry point that Standard
# lacks. Ours nest only because we carry `forced_burn` and `forced_transfer`
# together in every variant that has either.
#
# So the subset check is testing a real decision, not a tautology. If it ever
# fails, either a module was gated the wrong way round or that pairing changed.
#
#   ./scripts/variant-abi-status.sh           diff each variant, non-zero on drift
#   ./scripts/variant-abi-status.sh --bless   rewrite the expectations from the build

set -uo pipefail
cd "$(dirname "$0")/.."

# **Collation is pinned.**
#
# The register files in `docs/abi/` are written by `--bless` in one run and read
# by `comm` in another, possibly on another machine. `comm` requires both inputs
# ordered by the *current* locale's collation, and C compares raw bytes while
# `en_US.UTF-8` compares by letter first, treating case and punctuation as lesser
# differences. Our symbol names hit both halves of that, for example:
#
#     C order                     en_US.UTF-8 order          differs by
#     type DistributionState      type DistributionsScheduled  case:  'S' < 's' by
#     type DistributionsScheduled type DistributionState       byte, but "state" >
#                                                              "sscheduled" by letter
#
#     fn permission55             fn permission_set_id         punctuation: '5' <
#     fn permission_set_id        fn permission55              '_' by byte, not by
#                                                              letter-first weight
#
#     type TransferRequestRejected type TransferRequested      case, as above
#     type TransferRequested       type TransferRequestRejected
#
# ⚠ **Two of the three are case, one is punctuation** — so this is *not* fixed by
# `sort -f`, which would be wrong for all three and would look right for two.
# Pin the collation; do not try to match it.
#
# The result of a collation mismatch is not a missed drift — it is an *invented*
# one. `comm` walks two differently-ordered streams and emits the same symbol on
# both sides:
#
#     distribution-vault  55  1  1  <--
#             + type DistributionState
#             - type DistributionState
#
# Some registers (`distribution-vault`, `rule-conditional-transfer`,
# `p55-adapter`) sort differently under `en_US.UTF-8` and `LC_ALL=C`; the rest
# do not. Unpinned, the gate reports phantom drift on those registers on one
# machine and is green on another — and **C is what a CI runner brings**.
#
# `LC_ALL=C` is the right pin rather than any particular locale: it is the one
# collation that is identical on every machine, so a blessed register is
# reproducible rather than a property of whoever ran `--bless`.
export LC_ALL=C

WASM_DIR="target/wasm32v1-none/release"
# Under docs/, not contracts/: these files are a register, and every other
# register in this project lives in docs/.
ABI_DIR="docs/abi"

# variant | cargo package | wasm basename
#
# ⚠ Hand-maintained, with the same weakness `surface-status.sh` documents: a
# missing row does not fail, it silently narrows the check. Adding a variant
# means adding it here in the same commit.
#
# ⚠ **The hazard is wider than the token.** `cmtat-token`'s `standard` feature
# enables `cmtat-types/documents`, so *any* invocation resolving more than one
# package compiles `RegistryDocument` into every `cmtat-types` dependent.
# `stellar contract build` strips an unreachable type from the spec and builds
# one package at a time, so that leak does not reach an artifact; a
# *reachable* type from a gated module would.
# `surface-status.sh` reads functions and not types, and `build-wasm.sh` reports
# size with no per-contract expectation.
#
# So every deployable is registered here, not just the variants. The non-token
# rows have no feature dimension — their expectation simply asserts that their
# surface matches the register.
#
# ⚠ **Be precise about what this buys, because it is not leak detection.** This
# script rebuilds each package on its own before extracting, so it overwrites a
# leaked artifact with a correct one and can never *observe* a leak another build
# left on disk.
#
# What it does buy is **drift between source and register** for all ten
# deployables — an unintended ABI change fails here whichever contract it lands
# in. The defence against a leaked *artifact* is
# elsewhere: `build-wasm.sh` always builds per package, and the CLI's `deployAll`
# calls it before uploading, so nothing deploys bytes that a per-package build
# did not just produce.
VARIANTS=(
  "light|cmtat-token-light|cmtat_token_light"
  "standard|cmtat-token-standard|cmtat_token_standard"
  "standard-debt|cmtat-token-standard-debt|cmtat_token_standard_debt"
  "snapshot-engine|snapshot-engine|snapshot_engine"
  "distribution-vault|distribution-vault|distribution_vault"
  "document-registry|document-registry|document_registry"
  "rule-engine|rule-engine|rule_engine"
  "rule-whitelist|rule-whitelist|rule_whitelist"
  "rule-conditional-transfer|rule-conditional-transfer|rule_conditional_transfer"
  "p55-adapter|p55-adapter|p55_adapter"
)

# Ordered least- to most-featured. Each must be a subset of the next, and any
# variant named here must also appear in VARIANTS. Pairs where either side is
# not yet built are skipped with a note rather than failed.
NESTING=(light standard standard-debt)

BLESS=0
for arg in "$@"; do
  case "$arg" in
    --bless) BLESS=1 ;;
    *) echo "unknown option: $arg" >&2; exit 2 ;;
  esac
done

command -v stellar >/dev/null || { echo "the stellar CLI is required" >&2; exit 1; }
# The register must describe the artifact that ships, so it is built by the
# same pinned CLI as `build-wasm.sh` (`scripts/stellar-cli-pin.sh`).
source "$(dirname "$0")/stellar-cli-pin.sh"
require_pinned_stellar_cli || exit 1
require_default_target_dir || exit 1
require_no_rustflags || exit 1

mkdir -p "$ABI_DIR"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

status=0

# --- build and extract, one package at a time -------------------------------
#
# One package per build is load-bearing, not tidiness. See the header: a
# `--workspace` build here unifies features and this gate would compare every
# variant against the union of all of them, passing while proving the opposite
# of what it claims. `stellar contract build --package` builds one manifest at a
# time, and it is the only wasm build soroban-sdk 28 accepts, because it strips
# the spec (`scripts/build-wasm.sh`); the register describes the artifact that
# ships.
for row in "${VARIANTS[@]}"; do
  IFS='|' read -r variant pkg wasm <<< "$row"
  printf 'building %-16s (stellar contract build --package %s)\n' "$variant" "$pkg"
  if ! stellar contract build --package "$pkg" --locked >/dev/null 2>"$TMP/$variant.err"; then
    printf 'FAIL  %-16s build failed:\n' "$variant"
    sed 's/^/        /' "$TMP/$variant.err" | tail -20
    status=1
    continue
  fi
  require_optimised "$TMP/$variant.err" "$pkg" || { status=1; continue; }
  [[ -f "$WASM_DIR/$wasm.wasm" ]] || {
    printf 'FAIL  %-16s no wasm at %s\n' "$variant" "$WASM_DIR/$wasm.wasm"
    status=1; continue; }

  # **Functions and types both**, because both are exported surface.
  #
  # `surface-status.sh` reads only functions, which is right for the question it
  # asks — is every entry point documented? It is wrong for this one: a type is
  # published surface too, since an integrator generating bindings sees it.
  # A `#[contracttype]` emits its own `contractspecv0` entry; the CLI strips it
  # wherever no exported function or event reaches it. A type still
  # reachable from a gated module ships, and this register is what shows it.
  #
  # `__constructor` is deploy-time construction, not callable surface — excluded
  # here for the same reason `surface-status.sh` excludes it.
  iface=$(stellar contract info interface --wasm "$WASM_DIR/$wasm.wasm" 2>/dev/null)
  {
    printf '%s\n' "$iface" | grep -oE '^    fn [a-z_0-9]+' | sed 's/^    fn /fn /' \
      | grep -v '^fn __constructor$'
    printf '%s\n' "$iface" | grep -oE '^pub (struct|enum) [A-Za-z0-9_]+' \
      | sed -E 's/^pub (struct|enum) /type /'
  } | sort -u > "$TMP/$variant.abi"
done

echo

# --- diff against the checked-in expectation --------------------------------
printf '%-18s %9s %9s %9s\n' "variant" "exported" "added" "removed"
printf -- '------------------------------------------------------\n'

for row in "${VARIANTS[@]}"; do
  IFS='|' read -r variant pkg wasm <<< "$row"
  [[ -f "$TMP/$variant.abi" ]] || continue
  built="$TMP/$variant.abi"
  expected="$ABI_DIR/$variant.abi"
  n=$(wc -l < "$built" | tr -d ' ')

  if (( BLESS )); then
    cp "$built" "$expected"
    printf '%-18s %9s   blessed\n' "$variant" "$n"
    continue
  fi

  if [[ ! -f "$expected" ]]; then
    printf '%-18s %9s   FAIL — no expectation at %s\n' "$variant" "$n" "$expected"
    printf '%s\n' "        run --bless once, then read the file before committing it"
    status=1
    continue
  fi

  # **Compare against a re-sorted copy, not the file as stored.** The pin at the
  # top makes `--bless` write a canonical order, but correctness must not
  # *depend* on the stored order: a register hand-edited, resolved through a
  # merge, or blessed by an older checkout would otherwise produce the phantom
  # drift described above — and phantom drift reads as a real finding, which is
  # the expensive failure. Order is a presentation property of the register;
  # membership is the thing this gate is about.
  sort -u "$expected" > "$TMP/$variant.expected"
  added=$(comm -23 "$built" "$TMP/$variant.expected")
  removed=$(comm -13 "$built" "$TMP/$variant.expected")
  na=$([[ -z "$added" ]] && echo 0 || printf '%s\n' "$added" | wc -l | tr -d ' ')
  nr=$([[ -z "$removed" ]] && echo 0 || printf '%s\n' "$removed" | wc -l | tr -d ' ')

  printf '%-18s %9s %9s %9s' "$variant" "$n" "$na" "$nr"
  if [[ -n "$added$removed" ]]; then
    printf '   <--\n'
    [[ -n "$added" ]]   && printf '%s\n' "$added"   | sed 's/^/        + /'
    [[ -n "$removed" ]] && printf '%s\n' "$removed" | sed 's/^/        - /'
    status=1
  else
    printf '\n'
  fi

  # Reported, never failed. A non-canonical register is harmless to the
  # comparison — that is the point of the re-sort above — but it makes the next
  # `--bless` produce a diff of pure reordering on top of whatever really
  # changed, which is how a real change gets lost in the noise.
  if ! cmp -s "$expected" "$TMP/$variant.expected"; then
    printf '        note: %s is not in canonical order; --bless normalises it\n' "$expected"
  fi
done

# --- nesting ----------------------------------------------------------------
echo
printf 'nesting (each variant a subset of the next)\n'
printf -- '------------------------------------------------------\n'
prev=""
for v in "${NESTING[@]}"; do
  if [[ ! -f "$TMP/$v.abi" ]]; then
    printf '%-18s not built yet — skipped\n' "$v"
    continue
  fi
  if [[ -n "$prev" ]]; then
    extra=$(comm -23 "$TMP/$prev.abi" "$TMP/$v.abi")
    if [[ -n "$extra" ]]; then
      printf '%-18s FAIL — %s exports what %s does not:\n' "$prev -> $v" "$prev" "$v"
      printf '%s\n' "$extra" | sed 's/^/        /'
      status=1
    else
      printf '%-18s ok\n' "$prev -> $v"
    fi
  fi
  prev="$v"
done
[[ -z "$prev" ]] && printf 'no variants built\n'

echo
if (( BLESS )); then
  printf 'blessed. Read the diff before committing: an expectation file is the\n'
  printf 'definition of a variant surface, and blessing a leak makes it official.\n'
  exit 0
fi
if (( status )); then
  printf 'DRIFT — a variant exports a surface it is not defined to have, or has\n'
  printf '        lost one it is. If the change is intended, update the expectation\n'
  printf '        with --bless and say why in the commit; if it is not, the usual\n'
  printf '        cause is a build that unified features (see the header).\n'
  exit 1
fi
printf 'every variant exports exactly its defined surface.\n'
