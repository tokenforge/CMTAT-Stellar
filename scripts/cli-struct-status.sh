#!/usr/bin/env bash
# Do the CLI's hand-built constructor structs still match the contract ABI?
#
# # Why this exists
#
# `tools/cli/src/deploy.ts` builds `TokenAttributes` and `TokenConfig` by hand
# with `nativeToScVal`, because a constructor argument has to be an `ScVal` and
# there is no generated client for a constructor. Nothing checks those field
# lists against the contract:
#
#   - `tsc` cannot — the map is a plain object literal and `nativeToScVal`
#     accepts whatever it is given;
#   - the Rust tests cannot — they construct `TokenConfig` in Rust, where the
#     compiler checks it;
#   - `surface-status.sh` cannot — it compares *entry points* to the register,
#     not struct shapes.
#
# And the host does not catch most of it either. A struct
# argument decodes tolerantly (CAP-86): a key the struct lacks is dropped,
# and a missing `Option` field reads as `None`. Only a missing non-`Option`
# field, or a field of the wrong type, still fails the deploy transaction. So a
# field removed from a Rust struct, or an `Option` field added to one, without
# the matching TS change passes `tsc`, every Rust test **and the deployment**,
# and the token runs on a configuration the issuer did not send. This gate is
# the only place it shows.
#
# # What it does not check
#
# Field **names and count**, not types or order. A `bool` silently becoming a
# `u32` would pass here and fail at the host exactly as before. Names are what
# actually drifts — fields get added and removed — and a shallow check that runs
# is worth more than a deep one that does not.

set -uo pipefail
cd "$(dirname "$0")/.."

# The full variant. The constructor's argument structs are core-crate types and
# identical across all three, so the superset is the right one to read: a
# thinner variant could only ever omit a field this check already covers.
WASM="target/wasm32v1-none/release/cmtat_token_standard_debt.wasm"
DEPLOY="tools/cli/src/deploy.ts"

[[ -f "$WASM" ]] || {
  echo "no wasm at $WASM — run ./scripts/build-wasm.sh first" >&2; exit 1; }
command -v stellar >/dev/null || {
  echo "the 'stellar' CLI is not on PATH; cannot read the compiled ABI" >&2; exit 1; }

IFACE=$(stellar contract info interface --wasm "$WASM" 2>/dev/null)

# The fields the contract declares, from the compiled ABI.
abi_fields () {
  printf '%s\n' "$IFACE" \
    | awk -v s="pub struct $1 {" 'index($0,s){f=1;next} f&&/^}/{exit} f' \
    | sed -n 's/^ *pub \([a-z_0-9]*\):.*/\1/p' | sort
}

# The fields the CLI sends, from its `type: { … }` map — the authoritative half
# of `nativeToScVal`, since that is what decides the map's length.
cli_fields () {
  awk -v fn="function $1" '
    index($0,fn){f=1} f&&/type: \{/{t=1;next} t&&/^ *\},?$/{exit} t
  ' "$DEPLOY" | sed -n "s/^ *\([a-z_0-9]*\):.*/\1/p" | sort
}

status=0
printf '%-20s %s\n' "struct" "result"
printf -- '------------------------------------------------\n'

for pair in "TokenAttributes:tokenAttributes" "TokenConfig:tokenConfig"; do
  struct="${pair%%:*}"; fn="${pair##*:}"
  want=$(abi_fields "$struct")
  got=$(cli_fields "$fn")

  if [[ -z "$want" ]]; then
    printf '%-20s FAIL — not found in the compiled ABI\n' "$struct"; status=1; continue
  fi
  if [[ -z "$got" ]]; then
    printf '%-20s FAIL — no type map found for %s() in %s\n' "$struct" "$fn" "$DEPLOY"
    status=1; continue
  fi
  if [[ "$want" == "$got" ]]; then
    printf '%-20s ok — %s field(s) match\n' "$struct" "$(wc -l <<<"$want" | tr -d ' ')"
  else
    printf '%-20s MISMATCH\n' "$struct"
    printf '  contract declares : %s\n' "$(tr '\n' ' ' <<<"$want")"
    printf '  the CLI sends     : %s\n' "$(tr '\n' ' ' <<<"$got")"
    comm -23 <(printf '%s\n' "$want") <(printf '%s\n' "$got") \
      | sed 's/^/  missing from the CLI: /'
    comm -13 <(printf '%s\n' "$want") <(printf '%s\n' "$got") \
      | sed 's/^/  sent but not declared: /'
    status=1
  fi
done

# The role names and ids the CLI mirrors (`tools/cli/src/config.ts` `ROLES` and
# `ROLE_NAMES`, which `roles.ts` builds its keys from) against
# `cmtat_types::roles`. Both are permanent once deployed, and a drifted
# copy would name keys that do not exist: refresh would extend nothing and
# report success.
RUST_ROLES="crates/cmtat-types/src/lib.rs"
CONFIG="tools/cli/src/config.ts"
rust_roles=$(awk '
  /pub const [A-Z0-9_]+: u64 = [0-9]+;/ { split($3,c,":"); gsub(/;/,"",$6); id[c[1]]=$6 }
  /^ *\([A-Z0-9_]+, "[a-z0-9_]+"\),/ { gsub(/[(),"]/,""); print $1 "=" $2 "=" id[$1] }
' "$RUST_ROLES" | sort)
cli_roles=$(awk '
  /export const ROLES = \{/ {r=1;next} /export const ROLE_NAMES = \{/ {n=1;next}
  /^\} as const;/ {r=0;n=0}
  r { split($0,a,":"); gsub(/ /,"",a[1]); v=a[2]; gsub(/[ n,]/,"",v); id[a[1]]=v }
  n { split($0,a,":"); gsub(/ /,"",a[1]); v=a[2]; gsub(/[ \x27,]/,"",v); nm[a[1]]=v; order[++k]=a[1] }
  END { for (i=1;i<=k;i++) print order[i] "=" nm[order[i]] "=" id[order[i]] }
' "$CONFIG" | sort)
if [[ -n "$rust_roles" && "$rust_roles" == "$cli_roles" ]]; then
  printf '%-20s ok — %s role name(s) match\n' "role names" "$(wc -l <<<"$rust_roles" | tr -d ' ')"
else
  printf '%-20s MISMATCH\n' "role names"
  printf '  cmtat_types::roles::NAMED : %s\n' "$(tr '\n' ' ' <<<"$rust_roles")"
  printf '  tools/cli config.ts       : %s\n' "$(tr '\n' ' ' <<<"$cli_roles")"
  status=1
fi

# The contract error codes the CLI mirrors (`ERRORS` in config.ts) against each
# contract's `errors.rs`, by prefix and variant name:
# TOKEN_ROLES_MANAGED_BY_PROVIDER <-> cmtat-token's RolesManagedByProvider,
# VAULT_ALREADY_CLAIMED <-> distribution-vault's AlreadyClaimed. `SAC_` entries
# are the Stellar Asset Contract's own codes and have no errors.rs here.
for pair in "TOKEN:cmtat-token" "VAULT:distribution-vault" "REGISTRY:document-registry"; do
  prefix=${pair%%:*}; crate=${pair#*:}
  errors_rs="contracts/$crate/src/errors.rs"
  rust_errs=$(sed -n 's/^ *\([A-Z][A-Za-z0-9]*\) = \([0-9]*\),.*/\1=\2/p' "$errors_rs" | sort)
  cli_errs=$(sed -n "s/^ *${prefix}_\([A-Z0-9_]*\): \([0-9]*\),.*/\1=\2/p" "$CONFIG" | awk -F= '{
    n=split(tolower($1), w, "_"); s=""; for (i=1;i<=n;i++) s = s toupper(substr(w[i],1,1)) substr(w[i],2); print s "=" $2 }' | sort)
  # `VAULT_CANNOT_PAY` is the vault's `VaultCannotPay`: the variant name starts
  # with the prefix, which the line above strips. Sorted again after the
  # rename, because `comm` needs both lists in order.
  if [[ "$prefix" == "VAULT" ]]; then
    cli_errs=$(sed 's/^CannotPay=/VaultCannotPay=/' <<<"$cli_errs" | sort)
  fi
  bad_errs=$(comm -13 <(printf '%s\n' "$rust_errs") <(printf '%s\n' "$cli_errs"))
  if [[ -n "$cli_errs" && -z "$bad_errs" ]]; then
    printf '%-20s ok — %s %s error code(s) match\n' "error codes" "$(wc -l <<<"$cli_errs" | tr -d ' ')" "$crate"
  else
    printf '%-20s MISMATCH (%s: CLI entries with no identical errors.rs variant: %s)\n' "error codes" "$crate" "$(tr '\n' ' ' <<<"$bad_errs")"
    status=1
  fi
done

printf -- '------------------------------------------------\n'
if (( status )); then
  cat >&2 <<'EOF'

MISMATCH — the CLI's constructor arguments differ from the compiled ABI. On
      soroban-sdk 28 a deployment with them may succeed and silently drop or
      default the differing fields (CAP-86); only some mismatches fail at the host.
      Fix tools/cli/src/deploy.ts to match the contract, not the other way round.
EOF
else
  echo "the CLI's constructor arguments match the compiled ABI."
fi
exit $status
