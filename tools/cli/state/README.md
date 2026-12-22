# Account indexes

`cmtat-cli index` writes one file per deployment here,
`<network>-<token>.json`. Override the location with `--state`.

**These files are not committed, and that is deliberate.** They are operator
data, not repository evidence, and a copy living in a git checkout would imply
the repository is the backup. It is not.

## What the file is

The set of accounts that have ever held a balance in the token, plus each one's
last-known snapshot cursor.

`cmtat-cli refresh` extends the TTL of the keys this file names. **An account
missing here is an account whose snapshot entries are never refreshed**, and it
archives on schedule with the refresh reporting success.

## Why it cannot be regenerated on demand

There is no way to derive the account set from the chain. Soroban has no storage
enumeration, so the contract cannot list its own keys; there is no holder
registry, and that is a deliberate choice (`docs/reference-divergence.md` D-15);
and `AccountCursor(A)` is only readable by someone who already has `A`.

The set is recoverable from **event history and nowhere else**, and Soroban RPC
retains events for a window far shorter than the monthly refresh cycle
(`docs/runbook.md`). Beyond
that window it needs an archive source — Hubble, Galexie, or a captive-core
replay — via `index --from-ledger N`.

## The obligation

- **Back these files up with the same seriousness as a key.** Losing one is
  an incident, not an inconvenience. The entitlement evidence itself is safe
  on-chain; what is fragile is knowing where to look for it.
- **They cannot be validated.** `snapshot_count` and the supply cursor bound
  what the file should contain for total supply. Nothing bounds the account
  side. A short index and a complete one look identical.
- **Never rebuild from RPC alone after a loss.** That silently recovers only
  recent movers, and the accounts it misses are dormant holders — the population
  with the most to lose and the least chance of noticing.

See `docs/runbook.md` §2.
