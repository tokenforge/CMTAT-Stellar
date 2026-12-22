# Archival probe records

Evidence, on a public network, for the claim the snapshot refresh obligation
(runbook §2) rests on: that a persistent entry whose TTL lapses is **archived,
not deleted**, and can be restored and extended.

These records are committed, like `runs/` and unlike `state/`. They are a
public-network observation anyone can re-check, not operator data.

## Why a probe is needed at all

`min_persistent_ttl` on testnet is **120,960 ledgers — exactly 7.00 days** at
the 5s target close, read from live settings at protocol 27. Nothing can start
an entry below that floor, and `cmtat-token` extends every snapshot write to 120
days on top of it. So no CMTAT entry can be aged out inside a session, and the
contract is *built* to make this failure impossible — which is correct, and
which is also why it can never demonstrate the failure.

The runbook's appendix demonstrated the full expire → restore → extend cycle on
a **local** network, but only by lowering `min_persistent_ttl` to 60. "We proved
it on a network we reconfigured" is a weaker sentence than an assessor deserves,
and the entry used there was contract *code*, one step removed from the
contract *data* entries the refresh obligation is about.

So: `tools/archival-probe` is a contract that writes one persistent entry and
never extends it, deployed and then left alone for a week.

## What each record contains

`<network>-<contractId>.json`:

| Field | |
| --- | --- |
| `keys.instance`, `keys.data` | the two ledger keys as **base64 XDR** — the point of the record. Anyone can query these against the network with their own tools, without this repository |
| `settings` | live `state_archival` values at deploy time. The prediction rests on `min_persistent_ttl`, so a stale copy would make the record confidently wrong about when to come back |
| `atDeploy`, `predictedExpiry` | the starting state and the ledger each entry should lapse at |
| `observations[]` | appended by `probe status --record`, one per visit |
| `wasmHash`, `wasmSha256` | identical by construction — Soroban's wasm hash *is* the sha256 of the blob. Both are recorded so that identity is visible rather than assumed |

## The two entries, and why both

- **data** — `Key::Probe`, a persistent contract-data entry. The same category
  as `AccountCursor`, `AccountEntry` and `SnapshotTime`, which is what the
  refresh obligation is about.
- **instance** — the contract's own instance entry. Every `cmtat-token` entry
  point calls `ttl::extend_instance`, so the token's instance rides on any
  activity at all; the probe's entry points deliberately do not. This is
  therefore the first thing that can demonstrate **runbook §1**, instance
  archival — the failure that takes the whole contract down rather than only its
  history.

They expire within a ledger of each other, so they cannot be observed
independently on this probe. Separating them would mean keeping the instance
warm with a periodic `ExtendFootprintTTLOp` while the data entry runs down; that
is a second probe, not a change to this one.

## Rules while a probe is running

**Nothing may touch the contract.** Any invocation that writes, and any
`ExtendFootprintTTLOp` naming these keys, restarts the week. `probe status` is
safe: it reads by ledger key and simulates, and a simulation is never submitted,
so it extends nothing (runbook §2, "Monitoring does not refresh").

`tools/archival-probe/verify-no-extend.sh` proves the contract itself cannot
reset the clock — it checks the compiled wasm's host-function imports, because
`extend_ttl` lowers to `l.7` (data) and `l.8` (instance) and Soroban's imports
are numbered, never named. Grepping the wasm for "extend" returns clean for a
contract that extends on every call.

## Commands

```
cmtat-cli probe deploy  [-n testnet]                    # starts the clock
cmtat-cli probe status  --probe <id> [-n testnet] [--record]
```

`probe status` exits 0 while both entries are live and 1 once either has lapsed,
so it can be polled without parsing prose.

## What to expect, in order

1. **Warm** — `present: true`, headroom counting down from 7.00 days.
2. **Past TTL, still present** — `liveUntilLedgerSeq <= currentLedger` while
   `present` stays `true`. TTL expiry and eviction are different events, and
   this window between them is the state an operator meets first. An
   `ExtendFootprintTTLOp` here is **accepted and does nothing**; the entry must
   be restored first.
3. **Evicted** — `present: false`. Reached when the eviction scan gets to it;
   `starting_eviction_scan_level` is 7 on testnet. The probe's record does not
   contain this stage.

Past its TTL, the RPC reports an entry with `liveUntilLedgerSeq` 0, so the
record's headroom for it is the current ledger, negated; the record's later
observations are stage 2 in that form, with a simulated `read()` still
succeeding. `docs/runbook.md`, "Archival on a real network", has the full
account.

The probe records stage 2 on a public network.

## Testnet resets

Stellar testnet is reset periodically, which destroys the probe. That is a lost
experiment, not a finding — redeploy and start the week again. It is the reason
the record carries the deploy time and the settings it was started under.
