# Recorded scenario runs

Evidence, not logs. Recorded CLI runs land here, and they are **committed
deliberately** — a run record is what makes "the stack works on testnet"
checkable by someone who was not there.

Each file holds the network, the git commit and whether the tree was clean, every
contract id and wasm hash, every actor's public key, and every step with its
transaction hash and verdict.

## Reading one

Three verdicts, and the middle one matters most:

| `ok` | `provisional` | Meaning |
| --- | --- | --- |
| `true` | absent | Every step passed. **This says nothing about the commit** — see below. |
| `false` | set | Every step passed, but the build was skipped (`--skip-build`), so the deployed bytecode cannot be tied to this source at all. |
| `false` | absent | A step failed. |

A dirty tree does not set `provisional`.

**`wasmHashes` is what ties a record to code, and `commitCaveat` is what tells
you how far to trust `commit`.** Read both.

`wasmHashes` is stronger evidence than it looks: the values come from the
ledger's own response to `uploadContractWasm`, not from a local digest, so a
record cannot name bytes that were not actually deployed. What it cannot tell
you *by itself* is whether any commit reproduces them — so run the check.

## Run the check: `scripts/run-record-status.sh`

A `commit` field can be wrong while the evidence is sound: it is whatever HEAD
was when the run started, and the code that ran may not have been committed yet.
The hashes settle it. The build is byte-reproducible, at any path and from an
empty `target/`, so anyone can repeat the comparison.

The script does it for every record here at once, against whatever the current
tree builds:

| verdict | meaning |
| --- | --- |
| `ANCHORED` | every recorded hash reproduces from this tree |
| `PARTIAL` | some do — the normal state of an older record, where the contracts that have changed since no longer match |
| `STALE` | none do |
| `MISFILED` | a hash is filed under the wrong contract's name. The only verdict that fails |

It runs in `check.sh` after `build-wasm.sh` — the order matters, because against
a stale `target/` it would compare these records to yesterday's contracts and
report `ANCHORED`. A record drifting to `PARTIAL` is not a failure. To check
that the records describe this source, run
`./scripts/run-record-status.sh --require-current`, which fails unless the newest
passing testnet record of each scenario, `happy-path` and `roles`, for each of
the three variants still reproduces. A `roles` record's `permission55` hash is
anchored by `fixtures/permission55.wasm` rather than by `target/`.

**A provisional record is not evidence of a passing build.** It says the
*scenario* passed against *some* bytecode. The commit field still names a
commit, and that commit may not contain the code that ran — which is precisely
why the verdict is downgraded rather than the fact being left in a field nobody
reads.

A failed step carries `expected` and `actual`, and — for a transaction that
**simulated cleanly and then trapped on apply** — the decoded diagnostic events,
which are the only place that failure explains itself. A run that aborts between
steps still writes a record, with the abort as its final step.

## The keys are throwaway, and no secret is recorded

Every account is generated per run and funded from friendbot, so a run never
depends on an account surviving a testnet reset — which is what makes this a
repeatable gate rather than a one-off.

**Only public keys are written.** No seed or secret appears in a run record or
in any other committed file.

## What is kept

The newest `ok: true` run per scenario, network and variant, plus any run that
recorded a finding.

A run made from a working tree with uncommitted changes records
`treeClean: false`. That is a caveat, not a failure: the hashes below still say
what ran.

What ties a record to code is `wasmHashes`: sha256 of each deployed contract, so
anyone can build a commit and compare. `commit` and `treeClean` say what HEAD was
and whether it matched; the hashes say what actually ran.
