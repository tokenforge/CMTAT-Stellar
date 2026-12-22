# Operator runbook

For whoever operates a deployed CMTAT-Stellar token. It covers the jobs that
have no on-chain enforcement — the ones that fail silently, months later, if
nobody does them.

§1 and §2 exist because Soroban charges rent for state and deletes nothing that
is paid for. The rest are here because operators meet them in ordinary
operation: swapping a variant, wiring a stack up, pausing, and a payout that
does not reach every holder.

**Read §1 before §2.** The snapshot refresh obligation is the famous one, but
instance archival is bigger, simpler, and fails harder.

The risks this document asks you to *operate* around are catalogued in
`docs/security-notes.md`, which is the enumeration an assessor or a
threat-modelling session needs and this runbook deliberately is not.

---

## 1. Keep the contracts alive at all

**Every contract has two ledger entries that archive on their own clock: its
instance and its code. The contracts keep their instances alive by being used;
keeping their code alive is the operator's duty.**

| entry | kept alive by | archives after | what needs a restore first |
| --- | --- | --- | --- |
| **token** instance | every call to the token; `cmtat-cli refresh` | 120 days with no call and no refresh | everything on the token: `balance`, `name`, every entry point |
| **engine** instance | every balance change on the token, through the write hook; `refresh` | 120 days | every balance *change* on the token, transfers included, since each calls the write hook. Reads of the token do not |
| every other contract's instance | its own calls; `refresh` | 120 days | that contract |
| **every contract's code** | **`cmtat-cli refresh` only** | 120 days after the last extension | every call to every contract running that code |

**Code is not extended by any call.** Every entry point extends its contract's
instance and never its code, so no holder pays code rent for a transfer or a
claim. Code rent is priced on the parsed module's in-memory size, about 17
times the wasm size, which makes it the largest rent in the stack.

**`refresh` keeps the whole deployment alive.** It finds the token, the
contracts the token points at (snapshot engine, rule engine, document registry,
role provider), the rule engine's rules and a `p55-adapter`'s `permission55`.
Nothing points at the distribution vault, so name it, and any other contract
the token does not reach, with `--contract`:

```
cmtat-cli refresh --token <token> --contract <vault>
```

It prints one line per contract and extends every instance and code entry with
fewer days left than `--threshold` (default 90) to 120 days:

```
contract  token             C…  instance 112.3 days  code 85.0 days
contract  snapshot engine   C…  instance 112.3 days  code 112.0 days
contract  contract          C…  instance 40.1 days  code 101.4 days
  ok  1 instance(s) extended to 120.0 days  <hash>
       token: code extended to 120 days (fee …)
```

Instances go in one transaction; each code entry goes in its own, straight to
120 days. The signing key needs funds and no role. A fee above a plain
transaction's u32 `fee` field, 4,294,967,295 stroops, can go out as a fee bump
paid by the signing key, but only under `--max-fee <stroops>`, which defaults to
that same 4,294,967,295. The fee offered is the RPC's simulation padded about
15%, and the key must hold the whole offer even though the network charges
only what was consumed. On mainnet at the rate read on 2026-10-14 no code entry needs more; a run
that does names the transaction and the fee and sends nothing. Two contracts running the same
wasm share one code entry, reported as `code shared with <label>`, and so do
other deployments of the same build: an entry another issuer has just extended
reads 120 days and is left alone. Do not rely on that: another issuer's refresh
carries no duty to yours, and `status` cannot tell whose extension it was.

A link `refresh` cannot follow, because an entry it reads is archived, is
printed as `NOT CHECKED` with what it could not see, and the run exits 1 with
the restore command to run: the contracts behind that link were not kept
alive. It also exits 1 for an archived contract, and for an accepted
reference's `REFERENCE` line (§4).

**Cadence: monthly, with the snapshot refresh (§2), and after every
`upgrade`.** The clock runs from the last *extension*, not the last run: with
the default threshold of 90 days, a run less than 30 days after an extension
extends nothing. A 91-day schedule would leave only 29 days of margin; an
irregular one should pass `--threshold 120`, which extends everything on every
run. An upgrade's new wasm is a fresh upload, at the network minimum, and must
be refreshed at once.
`status` takes the same `--contract` list, and both take the same
`--accept-reference` values (§4), and `status` exits 1 when any instance or code
entry is under 14 days, archived, or behind a link it could not follow, or when
an accepted reference prints a `REFERENCE` line; both exit 2 for a contract run
from an external reference that is not accepted:

```
contract   rule engine       C…  instance ARCHIVED or no such contract  code unknown (instance archived, so the wasm hash is not known)
contract   vault             C…  instance 112.0 days  code 11.4 days
           NOT CHECKED  the rule engine's rules (an entry it reads is archived; restore first)
           ARCHIVED  rule engine C…
           run 'cmtat-cli restore --token <token> --contract <vault> --extend'
           LOW       vault C…  under 14 days left; run 'cmtat-cli refresh'
```

`restore` prints a `LEFT` line for anything it still could not reach after
restoring what it found, and exits 2.

**If the duty is missed**, the deployment keeps working while it is used, and
its code archives 120 days after the last extension. A wallet or client that
simulates before submitting then gets the archived code in its restore list and
pays the restore (Protocol 23): the rent lands on whichever caller comes first,
and a client that does not simulate fails. A restore pays 120 days of code rent
in one transaction on mainnet, at a rate that rises with the network's live
state and with the rent settings validators vote on; for a large code entry it
can exceed a plain transaction's u32 `fee` field. Until the code
is restored, every call that touches the contract has to restore it first: a
caller that simulates gets it in its restore list and its submission pays the
restore, and one that does not simulate fails. Above the field the restore
needs a fee bump: `cmtat-cli restore --max-fee <stroops>` sends one, a
wallet's automatic restore may not (SN-23). Treat a missed refresh as an
incident, not a cost. `cmtat-cli restore --token <token> --extend` (with the
same `--contract` list) restores every archived instance and code entry of the
deployment, each code entry in its own transaction, and extends them to 120
days. The signing key pays the rent, so fund it for the whole offer; a run that
fails part-way names the transactions it already committed, and a rerun picks
up what is still archived.

**A failed call does not count.** A TTL bump is a ledger write, and a
transaction whose invocation reverts has all its state changes discarded,
including that one. A token throwing errors at everybody is not being kept warm
by them.

The exposure is a deployment that is **dormant** — issued, distributed, and
then quiet, which is the normal life of a security token between corporate
actions — and whose operator does not run `refresh`.

**Role grants are persistent entries and archive like balances.** The token's
built-in roles keep each grant as `RoleMember`, and a role's member count,
member list and role admin as `RoleCount`, `RoleAccount` and `RoleAdmin`, each
extended to 120 days only when a transaction reads or writes it. A role used
daily keeps its grants warm but not its count and member list, and a dormant
`pauser` or `enforcer` grant archives whole.

A client that simulates before it submits gets the archived role entries in its
restore list automatically (Protocol 23; appendix, the archival probe), so a revocation of a compromised
operator, or a dormant pauser's emergency `pause`, costs a restore step and does
not fail outright. `cmtat-cli refresh` extends the role entries that are still
live, by default those with under 90 days left; it keeps them alive only if
it runs within 120 days of their last extension, and it does not restore. `status` finds archived entries by
simulating the token's own role reads (`get_role_member_count`,
`get_role_member`, `get_role_admin`, `has_role`), which name every member, and
checking each entry's TTL; an RPC that answers with a `restorePreamble` names
the archived entries itself, and one at Protocol 23 or later answers as though
they were restored, marking the entries for automatic restore (appendix, the
archival probe). It exits 1 on any archived entry it sees, by its TTL or by a
mark. `restore --roles` restores the keys a preamble names or a read marks, and
every role entry the ledger shows past its TTL, re-reads, and repeats until
nothing is left. The marks matter if eviction removes an entry from what
`getLedgerEntries` returns: full eviction has not been observed (appendix), and
if it happens, only the marks name such an entry. Every report of an archived
entry names it, by contract and kind.
Exit codes: 1 when something was repaired, was found archived or past its TTL,
or needs the operator's attention (a freeze `ALARM`, an `INCOMPLETE` freeze
check), 0 when there was nothing to do, 2 on a failure, a usage error, or a
read or entry that still needs a restore. A failure prints its message and no
stack; `CMTAT_DEBUG=1` adds the stack to every failure that carries one, which
a provider's JSON-RPC error does not, and the stack of the error it wraps, if
any. A token with
a role provider attached has no built-in entries; the reads say so and the
commands exit 0.

**Freezes are persistent entries and archive like balances.** `AddressFrozen`
and, on Standard, `FrozenTokens` are extended only when a successful
transaction reads or writes them. Every transaction of a frozen address fails,
discarding any extension, so a long address freeze archives 90 to 120 days
after the issuer last wrote it unless someone submits an `is_frozen` call; a partial freeze is kept warm by its holder's
own transfers and by transfers to it, which a dormant holder never makes.
On-chain an archived freeze still holds, since an entry is restored before it
is read; anyone reading the freeze off-chain needs a restore first.

`cmtat-cli refresh` extends them, and `status` reports them, for every account
the index knows, two ways. Every account a freeze event named
(`address_frozen`, `tokens_frozen`, `tokens_unfrozen`) is in the index's freeze
record, with the state its last freeze event implies: the token's own reads
(`is_frozen`, `get_frozen_tokens`) say which entries exist, a read that needs a
restore is reported `ARCHIVED`, never read as "not frozen", and a read that
answers otherwise than the last event, less frozen or more, is an `ALARM` (an
event `index` has not scanned yet, or one it lost), naming the ledger of the
event its state comes from. Every write of a freeze emits its event with the
new state, and the record keeps the latest of each kind, so the comparison is
exact. On a record
kept from the token's deployment, a freeze with no event at all is an `ALARM`
too: a frozen recorded account with no `address_frozen` event, a frozen amount
with no amount event, or a holder outside the record with a freeze entry. A
freeze event whose state the index could not decode keeps the account's
earlier state and is reported as an `ALARM` instead of being compared; one
whose account the index could not decode is kept by its ledger and reported as
an `ALARM` too. Re-indexing reads the same
event again, so either needs a code fix, and meanwhile the address's state is
read from the token or an explorer. Every other holder in the
index is checked by its two ledger keys. `cmtat-cli restore --freezes` restores
what the reads name, by a preamble or a mark for automatic restore, and every
tracked freeze entry the ledger shows past its TTL, holders' included, with
`--extend` to 120 days.

**What it needs.** Nothing on-chain lists frozen addresses, so the freeze part
needs the index, kept current by `index` (§2) — on every token, including one
with no snapshot engine, whose snapshot part needs none. Without an index the
part exits 2. An index built before the freeze record existed, or whose
`--from-ledger` rebuild did not reach its earlier coverage, has no freeze record:
holders are still checked by key, the part reports `INCOMPLETE` and exits 1,
and an address frozen without ever holding a token is not covered. Rebuild it
with `cmtat-cli index --from-ledger <the ledger the token was deployed at>`; on a
token older than the RPC's event retention that needs an archive source (§2),
and until then the record stays absent rather than partial. A freeze record
counts as complete only once the index has seen the token's `constructed`
event and its finished scans reach back to it: a frozen address can neither send nor receive, so a freeze set before
the index's coverage began appears in no event it saw. A rebuild that fails
leaves the freeze record as it was before the rebuild began. A record from a later
start is reported `INCOMPLETE` too, and exits 1, in `status`, `refresh` and
`restore --freezes` alike. An `ALARM` points at `index` and, if it persists, at
comparing the address's freeze events with an explorer; no command repairs a
disagreement. Because the comparison is exact, a freeze, unfreeze or change of
a frozen amount since the last `index` run may appear as an `ALARM` until
`index` runs again: a scheduled `status` or `refresh` runs `index` immediately
before, or its alarms become routine and stop being read.

### Documents archive, and `refresh` does not extend them

The document registry extends a document's entries to 120 days whenever a
transaction writes or reads them. A document nobody touches in a transaction for
that long archives. `refresh` extends the registry's instance and code, not its
document entries, and `status` does not report them. `all_documents` reads every
entry, so one archived document costs its caller a restore. To keep them alive,
submit `all_documents` at least every 90 days, as a transaction: it extends every
document, and a simulation extends nothing. To recover, read the names one at a
time with `document_count` and `document_name_at` and restore each (divergence
D-51).

### The engine's counters ride its instance

`snapshot_count` and `supply_cursor` live in the **engine's** instance storage.
They are not separately addressable ledger entries: they live and archive with
the instance entry, which `refresh` extends with the other contracts'
instances. If it has archived already:

```
cmtat-cli restore --token <id> --extend
```

`--account` is optional; omitted, it restores the deployment's instances and
code and the registry. The engine is resolved from the token, so no `--engine`
is needed unless one has been replaced. `--extend` matters, because a restored
entry returns with the network minimum TTL (7.00 days) rather than 120.

### What it looks like when it has happened

`balance()` fails. `name()` fails. Every entry point fails, because the
transaction cannot even be applied — its footprint names an archived entry.
`cmtat-cli status` reports it unmistakably:

```
token instance   ARCHIVED — the token is unreadable; `balance` is failing too.
                 cmtat-cli restore --token <id> --extend
```

or, for the other clock:

```
engine instance  ARCHIVED — every balance change on the token fails while
                 this is true, transfers included, and no snapshot can be read.
                 cmtat-cli restore --token <id> --engine <id> --extend
```

**Do not reach for `set_snapshot_engine(None)` to get transfers moving again.**
Detaching an engine is refused outright for exactly this reason (divergence
D-53: attachment is one-way, replace but never remove) — and even where it
would be permitted, a token transferring with no engine records nothing, and
that window's entitlement evidence is then
never written rather than merely unreadable. Restore is the remedy.

**The data is not lost.** Persistent entries are archived, never deleted.
Restore it and everything returns. A contract's code entry pays 120 days of
rent in its one restoring transaction on mainnet, and above a plain
transaction's u32 `fee` field `cmtat-cli restore --max-fee <stroops>` sends it
as a fee bump. That path rests on reading stellar-core: a restore above the
field has not been run (SN-23).

---

## 2. The snapshot refresh obligation

Spec items 19–20 are stored on-chain in full, forever. Nothing on Stellar
is stored forever for free: `max_entry_ttl` is 3,110,400 ledgers — **180 days** —
and no entry can be given a longer one. Snapshot data intended to outlive that
must be re-extended, indefinitely.

⚠ **This data is in the snapshot engine, not the token.** Items 15–20 are their
own deployable, which means every command below needs **two** contract
ids and neither substitutes for the other:

| | holds | why the tool needs it |
| --- | --- | --- |
| the **engine** | the registry, the cursors, the entries | these are the keys that get extended and restored |
| the **token** | the `transfer` / `mint` / `burn` / `clawback` events | the account set is derived from them; the engine emits none |

⚠ **Replacing a snapshot engine costs more than TTL bookkeeping.** The token
stamps when its current engine was attached (SN-14), and a distribution vault
refuses to pay against an engine that was not attached *before* the record date.
So a replacement:

- stops every **open** distribution in every vault bound to the old engine from
  paying further claims, permanently — the stamp only moves forward;
- makes a **funded, unopened** distribution permanently unopenable. Its deposit
  is recoverable through `reclaim`, which treats a stranded engine as one of its
  permanent-unopenability cases, with no deadline and no waiting;
- cannot be undone by pointing the token back. Re-attaching re-stamps to *now*,
  which is after any past record date, so the guard stays closed — deliberately,
  because the engine heard nothing while it was detached.

**Sequence a replacement after outstanding distributions have been claimed or
reclaimed**, or accept that they end at `reclaim`. `security-notes.md` SN-14
has the failure it prevents. A
distribution with an excluded holder and no deadline is never claimed in full:
close it first, as §4's "Excluding accounts" says, or its held share can only
be reclaimed.

`--engine` is **optional and resolved from the token** when omitted. Pass it
explicitly in one situation: after an engine
has been **replaced**, when the token points at the new one while the old one's
keys still need extending.

**Given only one address, the tool would fail silently in both directions** —
pointed at the token it finds no snapshot keys and reports "nothing to extend";
pointed at the engine it finds no transfer events and refreshes an empty account
set. Both exit zero. That is why the resolution is explicit and printed on every
run rather than inferred quietly.

**Getting it wrong does not destroy the data.** It makes a holder pay to restore it before they
can prove what they held on a record date — and it does that at the worst
possible moment, which is during a dividend dispute.

### Cadence, and who owns it

| | |
| --- | --- |
| **Hard deadline** | **120 days** — what `refresh` and the contract both write |
| Refresh threshold | 90 days remaining (the snapshot engine's `storage::SNAPSHOT_THRESHOLD`) |
| Platform ceiling | 180 days (`max_entry_ttl`) — **nothing here reaches it** |
| **Recommended cadence** | **monthly**, on a calendar, with an owner |

⚠ **The deadline is 120 days, not 180.** `max_entry_ttl` is the longest TTL the
*network* permits, but no code in this system asks for it: the snapshot engine's
`storage::SNAPSHOT_EXTEND` writes 120 days and `cmtat-cli refresh` extends to
exactly the same 120. **A missed quarter is not recoverable.** Refresh on day 0, miss day 91, run again on
day 182 — the entries archived on day 120.

At 120 days, a quarterly cadence leaves 29 days of margin and one skipped run
destroys it. Monthly leaves three chances to notice.

### The commands

```
cmtat-cli index      --token <id> [-n testnet|local|mainnet] [--rpc-url <url>] [--from-ledger N] [--state <path>]
cmtat-cli status     --token <id> [--engine <id>] [-n testnet|local|mainnet] [--rpc-url <url>] [--state <path>] [--contract <id>]... [--accept-reference <spec>]...
cmtat-cli refresh    --token <id> [--engine <id>] [-n testnet|local|mainnet] [--rpc-url <url>] [--dry-run] [--threshold 90] [--batch 200] [--contract <id>]... [--accept-reference <spec>]...
cmtat-cli restore    --token <id> [--engine <id>] [-n testnet|local|mainnet] [--rpc-url <url>] [--account <account>] [--time <unix>] [--roles] [--freezes [--state <path>]] [--extend]
cmtat-cli balance-at --token <id> [--engine <id>] [-n testnet|local|mainnet] [--rpc-url <url>] --time <unix> [--account <account>]
```

**`index` takes no `--engine`, and that is not an oversight.** It reads the
token's event history and nothing else — the engine emits no transfer events, so
naming it there would be meaningless. Every other command touches snapshot keys
and therefore needs both.

**`-n, --network` defaults to `testnet` on every command.** Omit it against a
local network and the tool queries testnet, finds no index, and exits 2 with
`no index at testnet-<token>` — which names the network but not the mistake.
It also selects the state file, which is `<network>-<token>.json`.

**On mainnet, pass `-n mainnet` to every command and name the RPC, with
`$CMTAT_RPC_URL` or `--rpc-url <url>`.** The CLI bundles no mainnet RPC, since
which provider to trust is the operator's choice, and exits 2 without one.
Prefer the variable when the URL carries an API key in its path or query, as
many providers' do: an argument stays in shell history and the process list.
The CLI's own messages name only the URL's scheme, host and port, so a key
carried in the host name is printed. In everything it prints, from its first
line, it replaces each path segment and query value of 8 characters or more of
`$CMTAT_RPC_URL` and of any URL among its arguments, raw, decoded and
percent-encoded, including in a provider's error text that echoes them; a
shorter one is printed, so that a path like `/mainnet` is not redacted from
every line, and so is a key a provider echoes in some other encoding. It refuses a URL with a user
name or password. A provider that authenticates by request header cannot be
used. On mainnet it refuses plain `http` to another machine, whose answers
anyone on the path could forge. It asks any RPC it is given which network that RPC
serves, and exits 2 when it is not the one `-n` names, or cannot be asked:
reads would otherwise answer from the other network, and only a submission
would fail. On mainnet the signing key goes in `$CMTAT_SECRET_KEY`, and
`--secret` is refused, for the same reason as the URL. The scenarios and the
archival probe refuse mainnet: they deploy throwaway test contracts. Mainnet's
`min_persistent_ttl` is 120 days, so a restored entry there already has the
life `restore --extend` gives it.

`restore`'s `--account` is optional — omitted, it restores the contract-wide
keys: **both instance entries** (§1) and any archived registry slot. Only
per-account cursors and entries are skipped. It restores the token's instance
first by necessity — asking the token which engine it points at is itself a
contract call, so an archived token instance has to come back before the engine
can even be named. `balance-at` is the holder's read: it answers a
historical balance, or **refuses** with exit 2, but never guesses. Omit its `--account` for
total supply.

`refresh` and `restore` submit transactions and need a funded key, via
`$CMTAT_SECRET_KEY` or, off mainnet, `--secret`. **The key needs funds and no role.**
`ExtendFootprintTTLOp` and `RestoreFootprintOp` never enter contract logic, so
they carry no authorisation check — anyone may refresh or restore anyone's
entries, and pays for doing so. That is what lets the issuer restore ahead of a
record date and any holder restore their own.

### The procedure

**Step 1 — catch the index up.**

```
cmtat-cli index --token <id>
```

⚠ **This step cannot first run at refresh time.** `index` resumes from the last
ledger it scanned, and Soroban RPC retains events for a window measured in
**days** — far shorter than any refresh cadence. Resume from 30 or 90 days ago
and the scan is refused outright, leaving only an archive replay.

So **`index` runs on its own, much shorter schedule — daily, and in any case
inside the RPC retention window — not as step 1 of a monthly job.** Step 1 here
is a catch-up before the refresh, and it only succeeds because the index is
already current. If this step ever reports a retention error, the index has
already fallen behind and the archive-replay path is the only way back.

**Step 2 — look before you write.** `--dry-run` is the documented first
execution, every time, not just the first time:

```
cmtat-cli refresh --token <id> --contract <vault> --dry-run
```

Read five things in the output: the `contract` lines (no `ARCHIVED`, no `NOT
CHECKED`, every contract of the deployment listed, §1), the `freezes` lines (no
`ARCHIVED`, `PAST TTL`, `ALARM`, `INCOMPLETE` or `NOT CHECKED`, §1), the **ALARM** block (should be absent),
the `stale` count (should be plausible), and `earliest TTL outstanding` (should
be comfortably above zero).

**Step 3 — refresh.**

```
cmtat-cli refresh --token <id> --contract <vault>
```

with the payer's key in `$CMTAT_SECRET_KEY`, and on mainnet `-n mainnet` and
the RPC as above.

This one run also keeps every contract's instance and code alive (§1).
Snapshot keys are batched at 200 per transaction — `tx_max_disk_read_entries`, which is the
limit that binds because `ExtendFootprintTTLOp` takes its entries in the
read-only footprint.

**Derived from network settings, not measured.** The largest batch submitted
is **5 keys**. Treat 200 as the
ceiling the settings imply, and expect the first large refresh to be the
measurement.

**Step 4 — back the index up.** See below. This is not optional.

### The index, and why losing it is an incident

`cmtat-cli refresh` walks the accounts the index names. **There is no way to
derive that set from the chain.** Soroban has no storage enumeration, there is
no holder registry (a deliberate choice — `reference-divergence.md` D-15), and
`AccountCursor(A)` is only readable if you already have `A`. The set of accounts
that ever moved is recoverable from **event history and nothing else**, and
Soroban RPC retains events for a window far shorter than one refresh cycle.

So:

- **The index file is authoritative.** Default location
  `tools/cli/state/<network>-<token>.json`; override with `--state`.
- **Back it up with the same seriousness as a key.** It is the only artifact
  from which the entitlement evidence can be *found*. The evidence itself is
  safe on-chain; what is fragile is knowing where to look.
- **It cannot be validated on-chain.** `snapshot_count` and the supply cursor
  bound what it should contain for total supply. **Nothing bounds the account
  side.** A short index and a correct index look identical.
- **Losing it means an archive replay** — Hubble, Galexie, or a captive-core
  replay — via `index --from-ledger N`. Not an RPC rebuild. An RPC rebuild
  silently recovers only recent movers, and the accounts it misses are dormant
  holders: exactly the population with the most to lose and the least chance of
  noticing.
- **One run at a time.** `index` and `refresh` both write this file and take an
  exclusive lock (`<file>.lock`) for the whole read-scan-write. A second run
  refuses with exit 2 and names the holder — and checks whether that process is
  still alive, so the message distinguishes "wait for it" from "stale, delete
  it". `status` and `balance-at` are read-only and take no lock.

  If a run is interrupted the lock is left behind **deliberately**. It is never
  released on a timer or on a signal: both would let a second run start while
  the first was still writing, which is the lost update the lock exists to
  prevent. Delete it by hand once the named process is confirmed gone.

`index` refuses to start without an explicit `--from-ledger` rather than
quietly beginning at the edge of the retention window, and errors rather than
truncating if the start ledger is outside it. Both refusals exist because the
truncated run *looks like a success*.

### A missed window

`refresh` and `status` both report absent keys as an **ALARM** and exit
non-zero:

```
ALARM   2 key(s) are past their TTL — a refresh window was missed.
          SnapshotTime(0) [eligible]
          AccountCursor(GAHLY…6KZR)
```

Two things not to read past. **"Past their TTL" is not the same as "absent"** —
an entry whose TTL lapsed but which the eviction scan has not yet reached still
*reads* as present, and an extend on it is accepted while doing nothing, so both
commands classify on expiry rather than absence. And `status` prints the same
alarm ending in a colon rather than a full stop, with a different indent: do not
grep for one spelling and assume it covers both.

Then, **in this order**:

1. **Token-wide keys first.**

   ```
   cmtat-cli restore --token <id> --extend
   ```

   With no `--account` this restores the instance and any archived registry
   slot. Registry slots come first because they are **write-critical** — while
   one is archived, transfers fail, not merely historical reads (see below).
2. **Then each affected holder.**

   ```
   cmtat-cli restore --token <id> --account <account> --extend
   ```

   `--extend` matters: a restored key comes back with the network minimum TTL,
   which is **`min_persistent_ttl` = 120,960 ledgers, exactly 7.00 days** at the
   5s target close. So without it you are back here in a week.

   **That figure is measured on the public network, not read off a settings
   dump.** The archival probe (`tools/cli/probe/`) deployed a persistent entry
   to testnet at protocol 27 and it started with 120,959 ledgers of headroom.
   The SDF archival page gives a far shorter figure —
   `current_ledger_number + 4095`, about 5.7 hours. The live setting governs,
   and on this network it is 30× more generous.
   A week is the number.

   The tooling reads it at runtime rather than trusting either source: `probe`
   pulls `state_archival` from the network on every deploy. `refresh` and
   `restore` do not — they extend to an explicit 120 days and so never depend on the floor, but a
   message that quotes it would.
3. **Re-run `refresh`.** An archived entry cannot be extended, only restored and
   then extended, so restore always comes first.

### The registry slot that stops transfers

Most of this obligation is read-critical: an archived entry costs someone a
restore before they can read it. **One tier is write-critical.**

The write path walks `SnapshotTime(i)` on *every balance change*, to find the
most recent snapshot whose time has passed. If that slot has archived,
**transfers fail** — not just historical queries.

The slot at risk is the **eligible** one on a token that had a snapshot long ago
and has scheduled nothing since. It is read by every transfer, forever, and
nothing else refreshes it. A token that keeps scheduling stays warm by accident;
a token that stopped does not.

So `refresh` extends the whole registry with the eligible slot **first**.
`status` is where you see it, per tier:

```
registry   4 keys, 0 absent, earliest 118.4 days (SnapshotTime(2) [eligible])
```

(`refresh` reports the registry only as part of its aggregate `keys N tracked`
line; the per-tier breakdown above is `status`'s format.)

Never treat old snapshot slots as cold data. On the write path the oldest live
slot is the hottest key in the contract — and the section below gives a second,
independent reason that has nothing to do with transfers.

### The cold middle of the registry, and why the sweep is not optional

The paragraph above explains why the **eligible** slot must stay warm. There is
a second, independent reason the *whole* registry must, and it fails in the
opposite direction — quietly.

`eligible_snapshot_time` walks backwards from the newest slot, so a transfer
only ever touches the pending tail plus the eligible slot. But three other
readers are **binary searches over the whole `0..N-1` range**, and a binary
search's first probe is the middle slot — an arbitrary historical one that no
transfer has touched in years:

| Reader | Reached from | What breaks if its probe hits an archived slot |
| --- | --- | --- |
| `first_pending_index` | `schedule_snapshot`, `schedule_snapshot_not_optimized` (via the pending cap), `get_next_snapshots` | **no new snapshot can be scheduled** |
| `locate` | `snapshot_exists`, reschedule, unschedule | `snapshot_exists` fails — and the distribution vault's `open_claims` **and** `reclaim` both call it, so **no dividend can be opened or swept** |

So the failure is: transfers keep working, monitoring that watches transfers
reports a healthy token, and the issuer discovers it at the moment they declare
a dividend or schedule a record date. Nothing about it is loud.

This is why `refresh` sweeps `SnapshotTime(0..N-1)` in full rather than the
eligible slot and the pending tail. **Do not optimise that sweep down** — the
transfer argument alone would justify skipping the cold middle, and the cold
middle is exactly what gates scheduling and the whole distribution path.

**If a registry slot has already archived, the token is not moving.** Transfers,
mints and burns all fail until it is back. The remedy is the token-wide restore,
which needs no account and no role:

```
cmtat-cli restore --token <id> --extend
```

Do this before anything else in a missed-window recovery — a holder's archived
entry costs that holder a restore, but an archived registry slot costs everyone
the ability to transact.

### Monitoring does not refresh

`cmtat-cli status` is a read. **TTL extension is a ledger write.** `ttl::get`
bumps an entry on read, but only when the read happens inside a *submitted*
transaction — and `status`, like any simulation-based monitor, submits nothing.

A dashboard polling `status` refreshes nothing and will report a healthy
contract right up until it archives. It tells you when to act; it is not the
acting.

---

## 2b. Swapping a token between variants — read before you do it

**A token can be upgraded to any variant's wasm, and the contract will not stop
you.** `upgrade` checks the owner and that the contract is not deactivated, and
nothing else. The token's instance records the wasm hash it runs, and
`Constructed` and `Upgraded` carry it, but the contract holds no list of which
hash is which variant, so it does not compare. You do: see the end of this
section.

**This is not guarded and will not be.** `upgrade` already accepts arbitrary
wasm: an owner who can swap variants can upload anything at all, which is
strictly worse. A variant check would prevent only the honest mistake while
implying a safety the operation does not have. What follows is therefore a
warning, not a railing.

**Upward (Light → Standard → Standard+Debt) is safe.** It adds entry points for
state that is currently absent, and it widens one existing power: on Light,
`forced_burn` cancels only a frozen address's tokens, so it needs `ENFORCER` to
freeze first; on Standard, `FORCED_TRANSFER` alone cancels any holder's tokens
(divergence D-68). Review who holds `FORCED_TRANSFER` before upgrading.

**Downward silently disables things, and the state stays behind.** Demonstrated
by upgrading a live Standard token to the Light wasm:

| what survives in storage | what happens after the downgrade |
| --- | --- |
| the bound rule engine | **Never consulted or notified again.** A rejecting engine that blocked a transfer one call earlier let the identical transfer through, moved the tokens, and emitted nothing. `rule_engine()` is gone too, so the stale binding cannot be read back through the ABI — only by raw ledger inspection. Stateful rules (conditional-transfer approvals) desynchronise, which is exactly what divergence D-8 exists to prevent |
| `frozen_tokens` per account | **Enforced but unfixable.** 60 of a holder's 100 tokens stayed frozen — a 50 transfer failed, 40 succeeded — while `set_frozen_tokens`, `freeze_partial_tokens`, `unfreeze_partial_tokens`, `forced_transfer` and their batch forms are all absent. `get_frozen_tokens` and `get_active_balance` are gone as well, so the holder cannot even see why. Only upgrading back restores the ability to release them |
| `information`, `meta_data`, the document registry binding | Unreadable and unwritable; the values remain. `terms` stays readable and writable: Light has it (D-67) |
| the debt attributes (Standard+Debt → either other) | Same |

**If you must go downward**, release every partial freeze and unbind the rule
engine *before* the upgrade, while the entry points still exist. Nothing checks
that you did.

**After any upgrade, check what is installed.** Compare the `new_wasm_hash`
topic of the `upgraded` event, or the instance's executable read as in §4, with
the hash of the intended variant's wasm built from this tree. A mismatch means
the wrong variant, or a build you cannot reproduce, is live.

**After any upgrade, run `refresh`.** The new wasm is a fresh upload, at the
network's minimum TTL (7 days on testnet), and no call extends code.

---

## 3. Wiring a compliance stack

**Which bindings exist depends on the variant.** The order below is the order to make them in; the columns say which
variants have the token-side entry point at all.

```text
                                                       light  standard  +debt
engine.bind_token(caller, token)                        n/a      ✔       ✔
token.set_rule_engine(caller, engine)                    ✘       ✔       ✔
rule.bind_executor(caller, engine)   ← fails CLOSED     n/a      ✔       ✔
token.set_document_registry(caller, r)  optional         ✘       ✔       ✔
token.set_snapshot_engine(caller, snap) ← fails OPEN      ✔       ✔       ✔
```

⚠ **On Light, two of these do not exist.** `set_rule_engine` and
`set_document_registry` are absent from `cmtat_token_light.wasm`. An operator
running Light cannot make them and does not need to — the rule engine and the
document registry are unreachable from that token by construction. `n/a` marks a
call on another contract that is pointless without the token-side binding it
pairs with.

The count is variant-dependent; the table above is the answer and no prose here
should restate it as a number.

⚠ **Do not confuse the two engines.** `engine` above is the *rule* engine
(items 21-23); `snap` is the *snapshot* engine (items 15-20). They
are separate contracts with separate roles — `RULE_ENGINE_MANAGER` attaches one,
`SNAPSHOOTER` the other — and the snapshot engine binds its token in its own
constructor rather than through a `bind_token` call.

**The last line is the dangerous one, and it is dangerous in the opposite way
to the third.** Omit `rule.bind_executor` and every transfer aborts with
`ExecutorNotSet`: an outage, but one that announces itself within minutes. Omit
`token.set_snapshot_engine` and **nothing happens at all** — the token transfers
perfectly, records no snapshot pre-state, and the entitlement evidence for every
transfer until someone notices was never written. Not archived, not restorable.

Nothing on-chain can catch that omission, because a token with no snapshot
engine is a legitimate configuration: an issuer who never declares a dividend
should not have to deploy one. The guard that *does* exist is one-directional —
the token refuses to **detach** an engine at all once one is attached
(divergence D-53) — which protects a working deployment but cannot protect one
that was never wired. So verify it explicitly:

```text
token.snapshot_engine()   ->  Some(<the engine you deployed>)
```

The scenarios' deployment (`tools/cli/src/deploy.ts`) makes this call and
verifies that read. An issuer deploying with stellar-cli makes the read itself,
which is what makes it a checklist rather than a hope.

Every one takes an authenticated `caller` as its first argument; it is elided
nowhere else in this document and shown here because these are the calls an
operator actually types. One `bind_executor` is needed **per rule**, and each
rule is registered with `add_rule`.

**The first two make a deployment look wired.** Reads come back, the engine is
attached, the token names it. Omit the third and **every transfer, mint and burn
on every bound token aborts** with `ExecutorNotSet`, because the engine calls
each registered rule's notify hook unconditionally.

It fails closed, which is right, and it proves the path is wired end to end. But
an operator meets it as a **total outage**, not a warning — so it is a checklist
item, not a footnote. Repeat `rule.bind_executor(engine)` for *every* rule in
the set.

⚠ **There is one more step, and it is the one that makes the bindings above do
anything:**

```text
engine.add_rule(rule)           # or set_rules([...]) — register the rule set
```

Until a rule is registered, the engine's rule list is empty, every gate returns
`true`, and **the compliance stack enforces nothing** — while the bindings
above read back correctly. A deployment can pass every wiring check and apply no
policy at all. Note the consequence for the warning above: with no rule
registered, omitting `bind_executor` causes no outage either, because there is
nothing to notify.

**`cmtat-cli scenario happy-path` does not register a rule**, so it verifies the
bindings above but is *not* a reference for a compliance-enforcing deployment.
Treat it as a reference for the plumbing only, and confirm `rules_count()` is
what you expect before believing a stack is enforcing anything.

Call `token.can_transfer(from, to, amount)` once after each `add_rule`. The
engine does not check that a registered address is a rule (divergence D-34), and
one that is not aborts every gated operation on every bound token.

### One rule, without an engine

**With one rule, the engine can be left out.** Bind the
token as the rule's executor first, then point the token at the rule:

```text
rule.bind_executor(caller, token)
token.set_rule_engine(caller, rule)
```

In the other order, a live token refuses every ordinary operation between the
two transactions, because the rule has no executor to accept its notify hook.
Then confirm:

```text
rule.executor()   ->  Some(<the token>)
```

A rule wired this way serves that one token. A second token pointed at it has
its ordinary transfers, mints and burns refused, and neither its preflight nor
its error says why: the rule's gate answers `true`, and the operation aborts
with a host error, `Error(Context, InvalidAction)`. To share a rule, or to
add a second one, put the rules behind an engine.

---

## 4. Two irreversible neighbours

### Deactivation requires a prior pause, and cannot be undone

`deactivate_contract` is permanent. There is no reactivation, by design.

It also requires the contract to be **paused first** — and that ordering
is the irreversibility mechanism, not a nicety: once deactivated, `unpause`
itself refuses. So the sequence is:

```
pause()                →  transfers stop, reversibly
deactivate_contract()  →  permanent; unpause() now reverts forever
```

Whether `pause` also stops **mint and burn** is an issuer choice fixed at
initialisation (`TokenConfig` — item 6 delegates it explicitly). Check what
your token was configured with rather than assuming; with both settings off,
the reference setting, both continue while paused.

If you pause intending to resume, resume. Do not run `deactivate_contract` to
"tidy up".

### Self-burn needs a recorded legal basis, whether by flag or by role

Two things let a holder cancel their own tokens through `burn` (item 41).
`TokenConfig.allow_self_burn` lets every holder. Like the two pause
settings, it is written once, at initialisation, and no entry point changes it
afterwards; only new code could, through `upgrade` or, for a token deployed
from an executable reference, from outside (next subsection). `token_config()`
returns it to anyone. It has no default; `false` is the reference setting. The `burner_self` role lets one
holder, and the issuer can grant it at any time, to any number of holders. A
wallet that reads only `token_config()` therefore cannot tell whether a given
holder may cancel; `has_role(holder, burner_self)` answers that.

**Before deploying with `allow_self_burn = true`, or granting `burner_self`,**
record the legal basis on
which holders may cancel the instrument: the governing law and the clause of
the instrument's terms that permits it, and where that record is kept. The
contract cannot know this; only the issuer can. This follows the equivalency
template's Self-Burn section, which asks it of an implementation:

> An implementation that does offer self-burn SHOULD state so here, together
> with the legal basis on which it is offered, so that an assessment records
> which of the two arrangements was adopted rather than leaving it to be
> inferred.

What the flag changes:

- **On:** any holder passes the self-burn check on SEP-41's `burn`, as SEP-41
  declares it; the other burn guards still apply (deactivation, the pause,
  freeze, partial freeze, the rule engine). The token then diverges from CMTAT
  Solidity, where no variant lets every holder cancel (divergence D-14).
- **Off,** the reference setting: `burn` refuses a holder without the `burner_self` role
  with `SelfBurnNotPermitted`, which diverges from SEP-41 (D-14). Grant
  `burner_self` to a holder to let that one holder cancel.

Neither setting touches `burn_from`. It needs a spender holding `burner_from`,
against the holder's allowance, so a holder who wants to exit can approve an
address the issuer authorised, which then cancels (criterion 12, D-4). Grant
`burner_from` only to addresses the issuer means to cancel on its behalf.

**An allowance does not say what it is for.** A spender holding `burner_from`
may cancel the approved amount or `transfer_from` it, as in the reference,
where `burnFrom` spends the same ERC-20 allowance. So a holder who approves a
redemption agent to cancel also lets it transfer, and a settlement agent
holders approve for transfers can cancel what they approved if it holds
`burner_from`. Keep the two roles on different addresses: grant `burner_from`
to an address holders approve only for cancellation, never to one they approve
for settlement.

SEP-41's `burn` and `burn_from` both stop while the token is paused, whatever
`pause_affects_burn` says; that setting governs only the issuer's own burns.

`cmtat-cli` has no deployment command: only its scenarios deploy, always with
`allow_self_burn = false` (`tools/cli/src/deploy.ts`), so no tool here prompts
for the setting or could turn it on unasked. An issuer deploys with stellar-cli
and sets it in the constructor arguments. This runbook has no deployment
section; this one is where the record is asked for, and a deployment that turns
the flag on makes the record above first.

### Permanent only for a contract deployed from a wasm hash

From protocol 28 a contract can also be deployed from an **executable
reference** (CAP-85): its code is then whatever another contract, the
reference's owner, points it at, and the owner can repoint it at any time
without calling the contract. Deactivation and the admin-only `upgrade`
then protect nothing: a deactivated token's code can be swapped from outside,
and so can the code of the seven deployables that have no `upgrade` at all.
The contract cannot detect it — `executable()` resolves the reference and
reports a wasm hash.

So **deploy every contract from a wasm hash**, which is what stellar-cli's
`contract deploy` and `cmtat-cli`'s scenarios do, and verify a deployment made by any other tooling before relying on it:
read the contract's **instance ledger entry** (Stellar RPC `getLedgerEntries`
on its `contract-data` instance key) and check that its `executable` is a wasm
hash, not a reference. With the pinned stellar-cli, against a mainnet RPC of
your choice (the CLI ships no default one for mainnet):

```sh
stellar ledger entry fetch contract-data --contract <C…> --instance \
  --rpc-url <mainnet RPC URL> \
  --network-passphrase "Public Global Stellar Network ; September 2015" \
  --output json
```

and check that `entries[0].val.contract_data.val.contract_instance.executable`
is `{"wasm": "<hash>"}`, and that the hash is the one this tree builds. A
Stellar Asset Contract shows `"stellar_asset"`. An empty `entries` list, which
exits 0, means the instance is archived or the id is not a contract: nothing
has been verified.

`cmtat-cli status` makes the first of those checks on every contract it reports
on, on every run; it does not compare the hash with a build. An instance whose executable is neither a wasm hash nor a Stellar
Asset Contract is reported as `UNSUPPORTED <label> <C…>: executable is
contractExecutableExternalRef …`, and unless it is accepted (step 3) `status`
and `refresh` exit 2; `restore` reports it too. Unless accepted, it is never
followed through the reference, so its code is not reported as healthy;
accepted or not, `cmtat-cli` never extends or restores that code. Both commands
go on maintaining every other contract — refusing them would only let the
healthy contracts archive.
While any such line is printed, exit 2 also covers the exit 1 of an archived or
low contract, so a schedule that alarms on exit 1 does not fire.

On seeing one:

1. **Find whose it is.** The CLI checks what the token points at — snapshot
   engine, rule engine, rules, document registry, role provider and its
   `permission55` — plus `--engine` and every `--contract`. A contract
   deployed with stellar-cli's `contract deploy`, or by `cmtat-cli`'s
   scenarios, is never a reference; a third party's rule or
   `permission55` may legitimately be one (CAP-85's "fleet" deployments). The
   CLI cannot tell who deployed a contract: the labels name a contract's role,
   and an issuer may deploy a rule engine and rules too. Check your own
   deployment records.
2. **On a contract you deployed — the token, the engines, the document
   registry, the rule engine and rules you deployed, a
   `p55-adapter`, the vault — it is an incident.** Their code can be swapped by
   the reference's owner whatever the admin does (TA-6). Deactivation and
   `upgrade` do not help. Treat the token as compromised.
3. **On a third party's contract**, decide whether to trust the reference's
   owner as you trust its admin. If not, detach or replace it — `set_rule_engine`
   for a rule engine, the rule engine's own setters for a rule, a new role
   provider for `permission55`. If you do, pass the value the line ends with,
   `--accept-reference <contract>:<owner>:<tag hex>`, to every scheduled
   `status` and `refresh`; the tag is hex, so the value is safe to paste. The
   value is your statement that the contract is a third party's and that you
   trust its owner; the CLI checks only that it matches the instance exactly,
   and refuses it on the token, where a reference is an incident whoever
   deployed it. The contract is then reported as `KNOWN REFERENCE` and does not
   set exit 2. Its instance is checked like any other contract's. The owner's
   tag entry and the code entry the tag names are read, and a
   `REFERENCE ABSENT`, `ARCHIVED`, `UNRESOLVABLE`, `UNKNOWN TTL` or `LOW` line
   sets exit 1. Low there is under 45 days, in `status` and `refresh` alike and
   whatever `--threshold` says, not 14 days, because nothing in `cmtat-cli`
   extends them. **With an accepted reference, run `status` at least monthly**:
   45 days is a 31-day month plus two weeks, so a monthly check sees the
   warning before archival, and a quarterly one can step over it. An owner
   extending to 120 days under 90 on the monthly cadence of §2 stays above
   about 59 and does not trip it; one on a quarterly cadence falls to 29 and
   trips it for about 16 days a quarter. ABSENT means archived: the network
   does not let a tag entry be deleted. The value names the whole reference: an
   instance naming another owner or tag is refused, an owner that is not a
   contract cannot be resolved and is refused, an accepted value that matches
   no contract is reported, and so is one whose contract's instance is
   archived.
4. The tag entry and the code it names belong to the reference's owner:
   `refresh` and `restore` do not extend or restore them, and a `REFERENCE`
   line names no `cmtat-cli` command. Agree with the owner who keeps them
   alive; anyone can, with the network's TTL operations.

A command's exit code is the highest of its parts' — contracts, roles and, for
`status` and `refresh`, freezes and the snapshot index. A part that could not
run exits 2 (no index, a failed read), and that still covers the contracts
part's 1. The freeze part exits 1 when its index has no freeze record, since it
then checks holders only.

### The vault's pause stops the way out as well as the way in

`distribution_vault`'s `pause` gates every path that moves settlement tokens
out — `claim`, `distribute`, `distribute_best_effort` **and `reclaim`** — and
also `open_claims` and `set_claim_deadline`. It does not unwind a funded
distribution and does not stop the token — holders still transfer, and
snapshots are still recorded.

The part worth knowing before you use it: **`reclaim` is the issuer's route to
recover unclaimed settlement assets, and pausing blocks it too.** So pausing to
investigate also freezes your own ability to pull the funds back out, and the
only way to reach them is to unpause — which re-opens claims at the same moment.
Pause stops payouts; it is not a way to hold funds still while you decide.

It is not an undo.

### Excluding accounts, and where an excluded share goes

`set_eligibility(caller, account, false)` excludes an account from every
distribution's payouts until `set_eligibility(caller, account, true)`
re-admits it. There is no limit on how many accounts can be excluded.
The flag is read when a payout is made, by `claim` and by both pushes, so an
exclusion takes effect for every payout not yet made, including in a
distribution already open, and a re-admission does the same.

An excluded holder's share is **not** given to the other holders: each share is
computed against the snapshot's whole supply. The share stays in the vault:

- **Re-admitted while the claim window is open**, the holder claims it, or a
  push pays it.
- **Still excluded when the window closes**, it is part of what `reclaim`
  sweeps.

`claimable` shows an excluded holder `0`: what `claim` would pay now, not what
is owed. Both pushes skip an excluded holder without an event; the
`Distributed` event's `holders_paid` counts who was paid.

**Size `amount` on the whole supply.** Each share is the holder's balance over
the snapshot's whole supply, so excluding your own treasury or an escrow
account does not enlarge anyone else's share. If you size `amount` on the
circulating supply, every holder is underpaid, and the excluded accounts'
shares sit in the vault until `reclaim`. Set `amount` to the per-token rate
times the snapshot's total supply.

**An exclusion covers every distribution, and cannot single one out.** The
flag is per address. To withhold one distribution from a holder whose other
distributions must still be paid:

- if that distribution's window closes before the next one opens, exclude the
  holder, let the window close, `reclaim`, and re-admit them;
- if the windows overlap, or a distribution has no deadline, the vault cannot
  do it: re-admitting the holder releases every held share at once, the
  withheld one included. Exclude them until the windows close, and pay the
  shares that were not withheld from the reclaimed funds, outside the vault.

**Changing an exclusion near a deadline is visible.** Excluding a holder just
before a deadline and re-admitting them just after it sends their share to
`reclaim`. Each change emits `EligibilitySet` with its caller, and the vault
does not prevent the sequence (`security-notes.md` AR-2). Change exclusions
near a deadline only with a recorded reason.

**A distribution without a `claim_deadline` never closes**, so a share whose
holder stays excluded stays in the vault. To recover it, add a deadline with
`set_claim_deadline` and `reclaim` after it; there is no other route. That
ends the window for **every** holder of the distribution, not only the
excluded one, so announce it as you would any deadline. If exclusions are
likely, give the distribution a deadline when you create it.

**Before replacing the snapshot engine**, close every open distribution in
which someone is excluded: re-admit the holder so they can claim, or let the
deadline pass (adding one with `set_claim_deadline` if there is none) and
`reclaim`. Once the engine is replaced, an open distribution on the old one
pays nobody (§2), and a held share can then only be reclaimed, not paid
to its holder.

**Exclusions archive, and `refresh` does not extend them.** Each exclusion is
one ledger entry, extended by any successful call that reads it. The excluded
holder's own refused claim does not extend it, so an exclusion nothing else
reads archives 120 days after it was set or last read. An archived exclusion
still refuses the payout, so this fails closed. But `cmtat-cli refresh`,
`status` and `restore` cover the token's freezes and not the vault's
exclusions: an archived one costs the next payout to that holder a restore.
Keep the
register of exclusions, as below, and check them with `is_eligible` when you
check the token's freezes.

`is_eligible(account)` answers for one account. The vault keeps no list of
excluded accounts: the `EligibilitySet` events are the on-chain record of who
is excluded, and RPC keeps events only for a bounded window. **Index them from
the vault's deployment, or keep the register you exclude from off-chain**, as
you keep the sanctions and KYC records that drive it. `cmtat-cli` does not
index them. Without either, the excluded set can be rebuilt only by replaying
ledger history.

**Where an expired share goes.** `reclaim` sends a closed distribution's
remainder, excluded shares included, to the address its caller names. Whether
a share withheld from an excluded holder may go to the issuer, or must be held
for that holder, is a legal question for the issuer; until it is answered for
your jurisdiction, reclaim to an address that keeps
such shares identifiable.

### A long payment schedule is defined in parts, each before its first date

Each payment of `schedule_distributions` names a record date that must already
be a scheduled snapshot, and the engine holds at most 100 pending snapshots
(`set_max_pending_snapshots`, up to 190), shared with every other snapshot the
token has scheduled; one call fits 54 payments, a measured network limit
(SN-22). An instrument with more payments than one call fits is scheduled in
several calls, and one with more record dates than the pending snapshots allow,
a monthly one beyond about eight years at the default 100, has its later
snapshots scheduled as earlier ones are created. Schedule each snapshot before
its record date: snapshots are forward-only, so a record date that
passes unscheduled can never be created, and nothing can be distributed against
it. Nothing in the tooling reminds you; keep the next part's first date in the
issuer's calendar. Cancelling a schedule (item 32) takes one
`unschedule_distributions` per part.

## 5. A push payout that does not reach every holder

There are two ways to push a distribution's payout to holders, and they differ
only on a holder the settlement asset will not pay. They follow `CMTA/IncomeVault`
v2, which has the same pair:

| | a holder the asset will not pay |
| --- | --- |
| `distribute` | **fails the whole batch** with the asset's own error. Nobody in it is paid. Use it when a payout must reach everyone or no one |
| `distribute_best_effort` | **skips them** and pays everyone else. Returns the skipped holders |

Both skip, silently and without an event, a holder already paid, one
excluded (`is_eligible` false) at the time of the push, and one with no balance
at the record date.

### After `distribute` fails

The error is the settlement asset's, not the vault's: on a Stellar Asset
Contract, 13 for a holder with no trustline, 11 for one whose authorization is
revoked, 10 for one whose trustline cannot take the amount (its limit, or open
buy offers) — and 10 or 11 equally when it is **the vault** that is short or
revoked, since the asset checks the sender first. The error does not name the
holder; the simulation's diagnostic events do. Remove the holder and push
again, or use `distribute_best_effort`.

### After `distribute_best_effort`

It can succeed having paid only some of the batch. **Read its events, or its
return value, not just its status:**

| event | means |
| --- | --- |
| `claimed` `{ holder, amount }` | paid |
| `payout_skipped` `{ holder, amount, reason }` | not paid; `amount` is what they are still owed, `reason` the asset's error code (0 if it failed without one) |
| `distributed` `{ caller, holders_paid }` | the batch's total |

Its `claimed` events follow the asset's own `transfer` event; `claim` and
`distribute` emit theirs before it.

**A skipped holder is still owed**, and nothing is recorded against them:

1. Cure the cause. On a Stellar Asset Contract, by `reason`:
   - **13** — no trustline. The holder adds one.
   - **11** — revoked. The asset's issuer restores their authorization.
   - **10** — their trustline cannot take the amount. The holder raises its
     limit or cancels open buy offers.
   - **14** — on a native-XLM settlement asset, the account does not exist
     and the amount is below the reserve a new account needs. At or above it,
     the transfer creates the account.

   The asset's `authorized(holder)` returns `false` while a holder is revoked,
   and fails with error 13 while they have no trustline; it says nothing about
   a limit.
2. Then push them again, or let them `claim`. Until the cause is cured their
   own `claim` fails too, with the same error.
3. Do it before `claim_deadline`. After it, `reclaim` sweeps their share with
   the rest.

Retrying is safe: a paid holder is recorded and not paid twice, and a skipped
one is simply tried again. A batch can also fail outright when a skipped
holder's cause is cured between simulating it and submitting it; simulate
again. A holder whose state keeps changing is better left out of the batch to
claim for themselves.

**`VaultCannotPay` (14422) is the vault's own failure, never a holder's.** The
whole batch failed and nobody was paid. Either the vault's balance of the
settlement asset is short of what a holder is owed — a clawback from the vault,
or a rebase downward (SN-10) — or the asset's issuer has revoked the vault's own
authorization. Check the asset's `balance(vault)` and `authorized(vault)`.
Retrying will not help; a revoked vault needs the issuer to restore it, and a
shortfall needs the vault topped up. **A shortfall is in the vault's balance of
the asset, which every distribution in that asset shares**, so it surfaces on
whichever distribution is paid when the balance runs out, not necessarily the
one that lost the funds (SN-21). Compare the balance with what all of them
still owe.

⚠ The vault can tell a revoked vault apart only on a Stellar Asset Contract,
which is the one kind of token with `authorized`. On any other settlement token
it detects only a shortfall: if that token refuses the vault for any other
reason — a pause, a freeze, a block list — it shows up as every holder in the
batch being skipped. **Every holder in a batch skipped is a sign to check the
vault before any of the holders.**

---

## Appendix — what is exercised on a ledger, and what is not

### The evidence

`cmtat-cli` has two scenarios, `happy-path` and `roles`, and each runs on all
three variants. A passing testnet run of each is recorded in `tools/cli/runs/`,
one file per scenario and variant. A record names the commit and whether the
tree was clean, every contract id and transaction hash, every step with its
result, and the sha256 of every contract as the ledger returned it at upload.

The hashes are what tie a record to code. `./scripts/run-record-status.sh`
compares them with what this tree builds: ANCHORED (all match), PARTIAL or
STALE. It runs in `check.sh`, where a drifted record does not fail. Run it with
`--require-current` to check that the records describe this source: it fails unless the newest
passing record of each scenario and variant still reproduces in full.

### What `happy-path` exercises

- **Deployment and wiring** (§3): the token, the snapshot engine, the rule
  engine and both rule contracts, the distribution vault and the document
  registry, each binding read back.
- **Snapshots and a distribution**: a record date passes, tokens move after it,
  and each holder claims pro rata to the balance at the record date.
- **Eligibility**, on a second distribution of 50 with 750 and 250 of 1000
  held: the 250-holder is excluded; the other is still owed 37, because the
  denominator is the whole supply. The excluded holder's claim is refused with
  `NotEligible` (14410). Re-admitted before the deadline, they claim their held
  12, and `reclaim` after it returns 38: the unclaimed 37 and one unit of floor
  residue.
- **Both pushes**, on a third distribution. With the vault revoked by the
  settlement issuer, `distribute_best_effort` fails with `VaultCannotPay`
  (14422). With one holder revoked, `distribute` fails with the asset's error 11
  and the payment ahead of it in the batch is reverted too;
  `distribute_best_effort` on the same batch pays the other holder, returns the
  revoked one and emits `payout_skipped` for them. That holder's own `claim` is
  refused with 11 until they are restored.
- **Contract liveness**: `refresh` extends every instance and code entry of
  the stack, and `status` then reports each alive.
- **A code fee above a plain transaction's u32 `fee` field**, sent as a fee bump.
- **Documents** (Standard and Standard+Debt): one filed and read back through
  the token.
- **`recover_balance`** (Standard and Standard+Debt): a wallet with a frozen
  address and frozen tokens is recovered to a fresh account, with both freezes.

### What `roles` exercises

It deploys the token, `permission55` (`fixtures/README.md`) and `p55-adapter`.

- **Built-in roles.** The admin acts without a grant; a stranger can neither
  pause nor grant (2000). A grant confers the capability and is enumerable.
  `admin` cannot be granted (212); a role the token does not name, or that the
  variant does not check, is unknown (203). A role admin grants and revokes the
  role it administers. `renounce_role` and `revoke_role` remove access.
- **Cancellation by role.** `burn` is refused to a holder without
  `burner_self`, and `burn_from` to a spender with an allowance but without
  `burner_from`; each succeeds once granted, and both are refused while paused.
- **The CLI.** `refresh` extends every role entry, and the freeze entry of an
  address that never held a token; `status` reports them healthy, and reports no
  role entries to maintain once a provider is attached.
- **Switching.** Attaching a provider is refused while a built-in grant exists
  (205), and to anyone but the admin (2000).
- **A provider attached.** The token's own grant functions refuse with
  204. The token's admin holds no role the provider has not granted. A role
  minted on `permission55` is seen across both contract boundaries; the same
  role in another permission set does not count; burning it removes the access. A
  provider `ADMIN` holds every role but cannot detach the provider. Detached, the
  provider's grants stop counting.
- **Admin handover.** An offer past the network's maximum entry lifetime is
  refused (2201), and a cancelled one cannot be accepted (2200). The admin cannot
  renounce while an offer is open (2009). After acceptance the previous admin
  can no longer grant.
- **Renounced with the provider attached.** There is no admin, detaching fails
  with 2001, and grants on `permission55` still take effect.

### What no scenario exercises

These are covered by the Rust suites only:

- `forced_transfer` and `forced_burn` (and so the `clawback` event an indexer
  would see), `issuer_burn`, `transfer_from`, the batch entry points,
  `deactivate`, `upgrade` and the debt attributes;
- a registered rule accepting or rejecting a transfer, and a
  conditional-transfer request and approval;
- `schedule_distributions`;
- a companion's ownership handover;
- the snapshot half of the maintenance commands. `index`, `status`,
  `refresh --dry-run` and `balance-at` have been run by hand against a
  Standard+Debt deployment on testnet, where `balance-at` returned a recorded
  750 for a holder whose live balance was 0. Light and Standard bind the same
  engine through the same entry points. A submitted `refresh` of snapshot keys
  has not been run on any network.

### Running them

```
cmtat-cli scenario happy-path -n testnet --variant standard-debt
cmtat-cli scenario roles      -n testnet --variant light
```

- **Start from a clean tree.** A record's `treeClean` counts untracked files, so
  the record of the previous run has to be moved or committed first.
- **Light runs fewer steps**: the entry points it lacks are reported as not
  applicable.
- **A failure can be the network's.** An HTTP 502 from the public RPC fails a step
  with a network error; rerun that variant. The public RPC also answers reads
  from before the run's own writes; the CLI refuses a read from a node behind its
  own last write.
- **Timing is ledger time.** The record date and the claim deadline are set a
  margin ahead, and the margin is per network (`config.ts`), because testnet
  closes ledgers more slowly than a local network. Too small a margin fails with
  `ClaimWindowClosed` (14412), or finds a snapshot created before the step that
  expected it pending: a harness setting, not a contract defect.
- **Fresh code is extended at deploy.** An upload on testnet lives 7 days, and
  contracts never extend their own code, so the CLI extends each fresh code
  entry to 120 days before creating the contract. On mainnet an upload already
  carries 120 days.
- **Rent prices move.** The same 120-day extension of the same code can be
  charged several times more or less a few days apart. The fee-bump step
  therefore declares a resource fee above the u32 field rather than relying on
  the price to exceed it, and the unused part is refunded.
- **When every contract's code is new, let one variant finish its uploads before
  starting the next.** Several stacks uploading fresh code at the same moment can
  fail with `scecExceededLimit`.

### Archival on a real network

**Demonstrated: the expire → restore → extend cycle, on a local network.**

The whole refresh obligation rests on this claim. Reproduced with the shipped
`ledger.ts` code against a persistent entry nothing extends (an uploaded
contract-code entry), on a network with `min_persistent_ttl` lowered to 60:

```
fresh:         liveUntil=937  now=878   expired=false
after TTL:     liveUntil=0    now=938   expired=true   present=TRUE
after extend:  liveUntil=0                              <-- extend does NOT fix it
after restore: liveUntil=1001 now=942   headroom=59
then extend:   liveUntil=5944           headroom=5000
```

Three facts came out of it:

1. **A restored entry returns with the network minimum TTL** — headroom 59
   against a `min_persistent_ttl` of 60 — and must then be extended again.
2. **TTL expiry and eviction are different events, and an entry between them
   still reads as present.** The entry above was `present: true` with a lapsed
   TTL for hundreds of ledgers. An `ExtendFootprintTTLOp` on it is **accepted
   and does nothing**, so a tool that classifies on absence reports success over
   a key it has not touched. `refresh` and `restore` classify on expiry rather
   than absence.
3. **The remedy is restore-then-extend, in that order.** An expired entry cannot
   be extended, only restored and then extended.

**Still not demonstrated: full eviction.** Getting an entry past its TTL is a
minute's work; getting the eviction scan to actually remove it is not, and did
not happen within a session even with `starting_eviction_scan_level` lowered to
1. That matters less than it sounds — the post-TTL state above is the one an
operator meets first, and it is covered — but the fully-evicted case remains
untested.

**On tuning a local network:** `min_persistent_ttl` (120,960 → 60) and
`starting_eviction_scan_level` (7 → 1) can both be lowered and were.
`max_entry_ttl` **cannot** — 200, 1,000 and 4,096 were each refused by
stellar-core as an invalid upgrade set. That is why the cycle above uses an
entry nothing extends rather than a CMTAT snapshot entry: the contract extends
every snapshot write to 120 days, and that ceiling cannot be brought down.

**On testnet specifically:** a CMTAT snapshot entry cannot be aged out in a
session there either. `min_persistent_ttl` is 120,960 ledgers — 7.00 days —
nothing can start an entry lower, and the contract extends every snapshot write
to 120 days immediately.

**The testnet probe** is the public-network half of this record.
`tools/archival-probe` is a contract that writes one persistent entry and never
extends it — verified against its compiled wasm, since `extend_ttl` lowers to
host import `l.7` for data and `l.8` for instance and grepping the source is
not proof. It sits at `CCJLCEIM62RXYFGVFX7F2QK2JVY7XKWKMNBR5SUWRAPBRRMPEHFKTBU2`;
its instance and data entries' TTL ended at ledger 4,431,087/4,431,088
(2026-08-31). **Recorded at ledger 5,106,422 (2026-10-09):** both entries
report `liveUntilLedgerSeq` 0 and `present: true`, and a simulated `read()`
succeeds. **Recorded again at ledger 5,516,911 (2026-11-02)**, about 63 days
past the TTL: unchanged. **At ledger 5,554,009 (2026-11-04, protocol 30)** the
simulation's transaction data was read as well: it carries no
`restorePreamble`, and it marks all three entries in its read-write footprint,
the data, the instance and the code, in `archivedSorobanEntries`. So the RPC
simulates the call as though the entries were restored and names them for
restore, and a submission would restore them and pay for it (Protocol 23). The
dormant-pauser case of §1 is this one: an emergency `pause` whose role entry
has archived costs a restore and does not fail. `cmtat-cli`'s reads take the
value, which is the one a restore brings back, and its maintenance commands
find archived entries from their TTL; `probe status` reports the marking
(`rpc.ts`, `archivedKeys`). Whether the entries are ones the eviction scan has not reached is
still not visible from outside; full eviction remains unobserved.

Nothing may touch it: any write, any restore, and any `ExtendFootprintTTLOp`
naming those keys changes what it evidences. `cmtat-cli probe status --probe <id>` is
safe — it reads by ledger key and simulates, and a simulation submits nothing
(see "Monitoring does not refresh"). `tools/cli/probe/README.md` carries the
record format, the ledger keys as base64 XDR so the claim is checkable without
this repository, and what to expect at each stage.

It may also close the eviction gap above for free: testnet has a real backlog
for the scan to work through, which the local network did not.
