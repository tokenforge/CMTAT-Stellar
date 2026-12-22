// Unit tests for `holder.ts` against a stubbed RPC.
//
// The holder client's correctness argument is provable only against a stub: the
// ambiguous cursor case (row 1 of `holder.ts`'s table) needs a network state
// that is *deliberately* hard to interpret, not one that happens to occur on
// a live run once. `FakeServer` below fakes exactly the two RPC surfaces
// `holder.ts` touches — `getLedgerEntries` (raw ledger-key presence, the
// mechanism every archived/absent distinction rests on) and
// `simulateTransaction` (contract reads: `balance`, `total_supply`,
// `get_all_snapshots`, `get_next_snapshots`, `snapshot_balance_of`,
// `snapshot_total_supply`, and the vault's `claimable`) — so every case in
// the table can be constructed directly rather than waited for.
//
// Run with `npm test` (`node --test` via `ts-node/register`).

import assert from 'node:assert/strict';
import { randomBytes } from 'node:crypto';
import test from 'node:test';

import {
  Address,
  Keypair,
  SorobanDataBuilder,
  StrKey,
  nativeToScVal,
  scValToNative,
  xdr,
} from '@stellar/stellar-sdk';

import { NETWORKS } from './config';
import {
  accountCursorKey,
  accountEntryKey,
  instanceKey,
  snapshotTimeKey,
  supplyEntryKey,
} from './ledger';
import { TrackedKey, classifyKey, isExpired, partitionKeys, selectExpired } from './ledger';
import { Ctx, DEFAULT_MAX_FEE } from './rpc';
import { buildKeySet, readRegistry, scanEvents } from './snapshot';
import { emptyIndex } from './state';
import {
  balanceAt,
  claimable,
  resolveBalanceViaContract,
  searchBracket,
  supplyAt,
  verifyBracket,
} from './holder';

// ---------------------------------------------------------------------------
// A fake network: raw ledger entries plus canned contract-call results.
// ---------------------------------------------------------------------------

function randomContract(): string {
  return StrKey.encodeContract(randomBytes(32));
}

function randomAccount(): string {
  return Keypair.random().publicKey();
}

/** `SnapshotCursor { k_next, last_covers_up_to }`, as the contract stores it. */
function cursorVal(kNext: number, lastCoversUpTo: bigint): xdr.ScVal {
  return nativeToScVal(
    { k_next: kNext, last_covers_up_to: lastCoversUpTo },
    { type: { k_next: ['symbol', 'u32'], last_covers_up_to: ['symbol', 'u64'] } },
  );
}

/** `SnapshotEntry { covers_up_to_time, value }`, as the contract stores it. */
function entryVal(coversUpToTime: bigint, value: bigint): xdr.ScVal {
  return nativeToScVal(
    { covers_up_to_time: coversUpToTime, value },
    { type: { covers_up_to_time: ['symbol', 'u64'], value: ['symbol', 'i128'] } },
  );
}

/** Wrap a bare value into the `xdr.LedgerEntryData` shape `getLedgerEntries` returns. */
function wrapContractData(key: xdr.LedgerKey, val: xdr.ScVal): xdr.LedgerEntryData {
  const inner = key.contractData();
  const entry = new xdr.ContractDataEntry({
    ext: new xdr.ExtensionPoint(0),
    contract: inner.contract(),
    key: inner.key(),
    durability: inner.durability(),
    val,
  });
  return xdr.LedgerEntryData.contractData(entry);
}

/** The bare `ScVal` an instance entry's storage map decodes to, given `{name: value}` fields. */
function instanceStorage(storage: Array<{ name: string; val: xdr.ScVal }>): xdr.ScVal {
  const map = storage.map(
    (s) => new xdr.ScMapEntry({ key: nativeToScVal(s.name, { type: 'symbol' }), val: s.val }),
  );
  const instance = new xdr.ScContractInstance({
    executable: xdr.ContractExecutable.contractExecutableStellarAsset(),
    storage: map,
  });
  return xdr.ScVal.scvContractInstance(instance);
}


/** `DataKey::Balance(Address)` — built here only to stand in as an archived key. */
function balanceKeyForTest(contractId: string, account: string): xdr.LedgerKey {
  return xdr.LedgerKey.contractData(
    new xdr.LedgerKeyContractData({
      contract: Address.fromString(contractId).toScAddress(),
      key: xdr.ScVal.scvVec([
        nativeToScVal('Balance', { type: 'symbol' }),
        new Address(account).toScVal(),
      ]),
      durability: xdr.ContractDataDurability.persistent(),
    }),
  );
}

type SimOutcome =
  | { kind: 'value'; val: xdr.ScVal }
  /**
   * `keys` are the ledger keys the network claims need restoring. Supplying
   * REAL keys matters: `rpc.ts` reads them out of the preamble's footprint and
   * the holder client reports those, rather than guessing which key archived.
   * A stub that faked the preamble would leave that extraction untested.
   */
  | { kind: 'restore'; keys?: xdr.LedgerKey[] }
  | { kind: 'error'; message: string };

/**
 * Stands in for `rpc.Server`. Only the two methods `holder.ts` (through
 * `ledger.ts` and `rpc.ts`) actually calls are implemented — `getLedgerEntries`
 * against a plain map of encoded keys, `simulateTransaction` dispatched by
 * contract method name, matching how `rpc.Api.isSimulationError` /
 * `isSimulationRestore` duck-type their input (`"error" in sim`,
 * `"transactionData" in sim` plus a truthy `restorePreamble.transactionData`).
 */
class FakeServer {
  private entries = new Map<string, { val: xdr.LedgerEntryData; liveUntilLedgerSeq: number }>();
  private calls = new Map<string, (args: unknown[]) => SimOutcome>();

  /** `val` is the bare value a real ledger entry would decode to — this wraps it. */
  setEntry(key: xdr.LedgerKey, val: xdr.ScVal, liveUntilLedgerSeq = 5_000_000): void {
    this.entries.set(key.toXDR('base64'), { val: wrapContractData(key, val), liveUntilLedgerSeq });
  }

  onCall(method: string, handler: (args: unknown[]) => SimOutcome): void {
    this.calls.set(method, handler);
  }

  /** Pages `getEvents` will return, in order. */
  private eventPages: Array<{ events?: unknown[]; cursor?: string; latestLedger?: number; oldestLedger?: number }> = [];
  private eventPage = 0;
  /** What `ledgerTime` will report, via `getTransaction`. */
  latestLedgerCloseTime = '1000';

  setEventPages(pages: FakeServer['eventPages']): void {
    this.eventPages = pages;
    this.eventPage = 0;
  }

  async getEvents() {
    const page = this.eventPages[this.eventPage] ?? { events: [], latestLedger: 5_000_000 };
    this.eventPage += 1;
    return page;
  }

  async getTransaction() {
    return { status: 'NOT_FOUND', latestLedgerCloseTime: this.latestLedgerCloseTime };
  }

  async getLatestLedger() {
    return { sequence: 5_000_000 };
  }

  async getLedgerEntries(...keys: xdr.LedgerKey[]) {
    const entries: Array<{ key: xdr.LedgerKey; liveUntilLedgerSeq: number; val: xdr.LedgerEntryData }> =
      [];
    for (const k of keys) {
      const found = this.entries.get(k.toXDR('base64'));
      if (found) entries.push({ key: k, liveUntilLedgerSeq: found.liveUntilLedgerSeq, val: found.val });
    }
    return { entries, latestLedger: 5_000_000 };
  }

  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  async simulateTransaction(tx: any) {
    const op = tx.operations[0];
    const inv = op.func.invokeContract();
    const method = inv.functionName().toString();
    const args = inv.args().map((a: xdr.ScVal) => scValToNative(a));
    const handler = this.calls.get(method);
    if (!handler) throw new Error(`FakeServer: no handler registered for '${method}'`);
    const outcome = handler(args);
    if (outcome.kind === 'error') return { error: outcome.message };
    if (outcome.kind === 'restore') {
      const data = new SorobanDataBuilder().setReadOnly(outcome.keys ?? []).build();
      return {
        transactionData: {},
        restorePreamble: {
          transactionData: new SorobanDataBuilder(data),
          minResourceFee: '100',
        },
      };
    }
    return { transactionData: {}, result: { retval: outcome.val } };
  }
}

function fakeCtx(server: FakeServer): Ctx {
  return { network: NETWORKS.local, server: server as unknown as Ctx['server'], source: Keypair.random(), maxFee: DEFAULT_MAX_FEE };
}

/** No pending snapshots by default: `get_all_snapshots` / `get_next_snapshots` both empty. */
function noSnapshotsCreated(server: FakeServer): void {
  server.onCall('get_all_snapshots', () => ({ kind: 'value', val: nativeToScVal([], { type: 'u64' }) }));
  server.onCall('get_next_snapshots', () => ({ kind: 'value', val: nativeToScVal([], { type: 'u64' }) }));
}

/**
 * One already-created snapshot: `get_all_snapshots` returns it,
 * `get_next_snapshots` is empty. Registers the registry's *contract-call* form.
 *
 * ⚠ `readRegistry` does not call the contract — it reads `SnapshotTime(i)`
 * raw, precisely so an archived slot reports instead of throwing. These two
 * handlers are therefore **not reached** by `balanceAt`/`supplyAt`, and exist
 * only so a test that does drive a contract-call path still has them. Do not
 * read their presence as coverage of the registry: the tests that genuinely
 * cover it are the `readRegistry:` tests further down, which set the raw
 * entries.
 */
function oneSnapshotCreated(server: FakeServer, time: bigint): void {
  server.onCall('get_all_snapshots', () => ({
    kind: 'value',
    val: nativeToScVal([time], { type: 'u64' }),
  }));
  server.onCall('get_next_snapshots', () => ({ kind: 'value', val: nativeToScVal([], { type: 'u64' }) }));
}

function balanceHandler(value: bigint): (args: unknown[]) => SimOutcome {
  return () => ({ kind: 'value', val: nativeToScVal(value, { type: 'i128' }) });
}

// ---------------------------------------------------------------------------
// Row 2: cursor present, k < k_next, the entry itself reads absent
// ---------------------------------------------------------------------------

test('row 2: an entry inside 0..k_next reading absent is reported archived, never fallen through', async () => {
  const token = randomContract();
  const engine = randomContract();
  const account = randomAccount();
  const server = new FakeServer();

  // k_next = 2: two entries were written. Only entry 0 is live; entry 1 has
  // archived. The query time falls after entry 0's coverage, so the search
  // must land on entry 1 and find it absent.
  server.setEntry(accountCursorKey(engine, account), cursorVal(2, 500n));
  server.setEntry(accountEntryKey(engine, account, 0), entryVal(100n, 10n));
  // accountEntryKey(engine, account, 1) deliberately not set — archived.

  const answer = await balanceAt(fakeCtx(server), { token, engine }, account, 150n);

  assert.equal(answer.kind, 'archived');
  if (answer.kind === 'archived') {
    assert.equal(answer.keys.length, 1);
    assert.match(answer.keys[0].label, /AccountEntry.*1\)/);
  }
});

// ---------------------------------------------------------------------------
// Row 3: cursor present, k >= k_next — fall through, but only once verified
// ---------------------------------------------------------------------------

test('row 3: k_next reached and last_covers_up_to < T falls through to the live balance', async () => {
  const token = randomContract();
  const engine = randomContract();
  const account = randomAccount();
  const server = new FakeServer();

  server.setEntry(accountCursorKey(engine, account), cursorVal(1, 300n));
  server.setEntry(accountEntryKey(engine, account, 0), entryVal(300n, 50n));
  server.onCall('balance', balanceHandler(77n));

  const answer = await balanceAt(fakeCtx(server), { token, engine }, account, 400n);

  assert.deepEqual(answer, { kind: 'value', balance: 77n, via: 'fallthrough' });
});

test('row 3: an exact bracket match returns the recorded entry, not the live balance', async () => {
  const token = randomContract();
  const engine = randomContract();
  const account = randomAccount();
  const server = new FakeServer();

  server.setEntry(accountCursorKey(engine, account), cursorVal(2, 700n));
  server.setEntry(accountEntryKey(engine, account, 0), entryVal(200n, 10n));
  server.setEntry(accountEntryKey(engine, account, 1), entryVal(700n, 99n));
  // No 'balance' handler registered: if the code wrongly fell through here,
  // the test would fail on "no handler registered" rather than silently
  // passing with the wrong number.

  const answer = await balanceAt(fakeCtx(server), { token, engine }, account, 500n);

  assert.deepEqual(answer, { kind: 'value', balance: 99n, via: 'entry' });
});

test(
  'row 3: fall-through only happens after last_covers_up_to < T is verified, ' +
    'and refuses on an inconsistent cursor rather than guessing',
  async () => {
    const token = randomContract();
    const engine = randomContract();
    const account = randomAccount();
    const server = new FakeServer();

    // Deliberately inconsistent: the cursor claims coverage through 900, but
    // the one entry it should be describing only covers up to 300. The
    // search still lands on k_next (300 < 500), so a client that trusted the
    // search result alone would fall through here — this is exactly the
    // check that must stop it.
    server.setEntry(accountCursorKey(engine, account), cursorVal(1, 900n));
    server.setEntry(accountEntryKey(engine, account, 0), entryVal(300n, 50n));
    server.onCall('balance', balanceHandler(999n)); // would be silently wrong if reached

    await assert.rejects(
      () => balanceAt(fakeCtx(server), { token, engine }, account, 500n),
      /internal inconsistency/,
    );
  },
);

// ---------------------------------------------------------------------------
// Row 1: cursor absent — the case that must be proved, not guessed
// ---------------------------------------------------------------------------

test('row 1: cursor absent, but the contract can still answer — falls through to its figure', async () => {
  const token = randomContract();
  const engine = randomContract();
  const account = randomAccount();
  const server = new FakeServer();

  oneSnapshotCreated(server, 1_000n);
  // The oracle: `snapshot_balance_of` simulates cleanly, which PROVES nothing
  // in the read path is archived — an archived cursor could not have produced
  // a number.
  server.onCall('snapshot_balance_of', balanceHandler(500n));

  const answer = await balanceAt(fakeCtx(server), { token, engine }, account, 1_500n);

  assert.deepEqual(answer, { kind: 'value', balance: 500n, via: 'fallthrough' });
});

test('row 1: cursor absent, no snapshot ever created — conclusive, falls through', async () => {
  const token = randomContract();
  const engine = randomContract();
  const account = randomAccount();
  const server = new FakeServer();

  noSnapshotsCreated(server);
  server.onCall('snapshot_balance_of', balanceHandler(42n));

  const answer = await balanceAt(fakeCtx(server), { token, engine }, account, 1_500n);

  assert.deepEqual(answer, { kind: 'value', balance: 42n, via: 'fallthrough' });
});

// The case a heuristic gets wrong (see `holder.ts`'s header).
//
// A cursor is never deleted when a balance reaches zero, so a holder who held
// through a record date and then sold EVERYTHING still has one. A rule that
// refuses only on a nonzero live balance sees `cursor absent` +
// `live balance == 0` and answers 0 — paying nothing for an entitlement that
// has already crystallised, which is exactly the holder this check exists
// to protect.
//
// Under the oracle the live balance is not consulted at all: the archived
// cursor makes the contract demand a restore, and that is reported.
test('row 1: a zero live balance does NOT license falling through when the cursor archived', async () => {
  const token = randomContract();
  const engine = randomContract();
  const account = randomAccount();
  const server = new FakeServer();

  oneSnapshotCreated(server, 1_000n);
  // The account holds nothing today...
  server.onCall('balance', balanceHandler(0n));
  // ...but its history is archived, so the contract cannot answer. The network
  // names the cursor as the key needing restoration, and the client must report
  // *that* key rather than one it inferred.
  server.onCall('snapshot_balance_of', () => ({
    kind: 'restore',
    keys: [accountCursorKey(engine, account)],
  }));

  const answer = await balanceAt(fakeCtx(server), { token, engine }, account, 1_500n);

  assert.equal(
    answer.kind,
    'archived',
    'a zero current balance must never be reported as the historical one when the cursor archived',
  );
  if (answer.kind === 'archived') {
    assert.equal(answer.keys.length, 1);
    assert.match(answer.keys[0].label, /AccountCursor/);
    assert.deepEqual(
      answer.keys[0].key.toXDR('base64'),
      accountCursorKey(engine, account).toXDR('base64'),
      'the reported key must be the one the network asked for, not a guess',
    );
  }
});

// The counterpart, and the reason the key is taken from the preamble at all:
// `snapshot_balance_of` also reads `Balance(A)` on its fall-through path. When
// THAT is what archived, telling the holder to restore the cursor sends them
// after the wrong key — `restore` would succeed, the read would fail
// identically, and there is no way out of the loop.
test('row 1: the reported key is whichever one actually archived, not always the cursor', async () => {
  const token = randomContract();
  const engine = randomContract();
  const account = randomAccount();
  const server = new FakeServer();

  oneSnapshotCreated(server, 1_000n);
  server.onCall('snapshot_balance_of', () => ({
    kind: 'restore',
    keys: [balanceKeyForTest(token, account)],
  }));

  const answer = await balanceAt(fakeCtx(server), { token, engine }, account, 1_500n);

  assert.equal(answer.kind, 'archived');
  if (answer.kind === 'archived') {
    assert.match(answer.keys[0].label, /Balance/);
    assert.doesNotMatch(answer.keys[0].label, /AccountCursor/);
  }
});

test('row 1: cursor absent and the contract read needs restoring — archived', async () => {
  const token = randomContract();
  const engine = randomContract();
  const account = randomAccount();
  const server = new FakeServer();

  server.onCall('snapshot_balance_of', () => ({ kind: 'restore' }));

  const answer = await balanceAt(fakeCtx(server), { token, engine }, account, 1_500n);

  assert.equal(answer.kind, 'archived');
});

test('row 1: an unrecognised failure REFUSES rather than reporting a number', async () => {
  const token = randomContract();
  const engine = randomContract();
  const account = randomAccount();
  const server = new FakeServer();

  server.onCall('snapshot_balance_of', () => {
    throw new Error('rpc exploded');
  });

  const answer = await balanceAt(fakeCtx(server), { token, engine }, account, 1_500n);

  assert.equal(answer.kind, 'ambiguous');
  if (answer.kind === 'ambiguous') {
    assert.match(answer.why, /rpc exploded/);
  }
});

// ---------------------------------------------------------------------------
// The hint path and the search path must agree
// ---------------------------------------------------------------------------

test('the hint path (direct ledger reads) and the search/hintless path (the contract\'s own view) agree', async () => {
  const token = randomContract();
  const engine = randomContract();
  const account = randomAccount();
  const server = new FakeServer();

  server.setEntry(accountCursorKey(engine, account), cursorVal(2, 700n));
  server.setEntry(accountEntryKey(engine, account, 0), entryVal(200n, 10n));
  server.setEntry(accountEntryKey(engine, account, 1), entryVal(700n, 99n));
  server.onCall('snapshot_balance_of', () => ({ kind: 'value', val: nativeToScVal(99n, { type: 'i128' }) }));

  const ctx = fakeCtx(server);
  const viaSearch = await searchBracket(ctx, (k) => accountEntryKey(engine, account, k), 2, 500n);
  const viaContract = await resolveBalanceViaContract(ctx, token, account, 500n);

  assert.equal(viaSearch.kind, 'bracket');
  if (viaSearch.kind === 'bracket') assert.equal(viaSearch.value, viaContract);
});

// ---------------------------------------------------------------------------
// A wrong hint fails closed
// ---------------------------------------------------------------------------

test('verifyBracket rejects a wrong k rather than returning the value at it', async () => {
  const token = randomContract();
  const engine = randomContract();
  const account = randomAccount();
  const server = new FakeServer();

  server.setEntry(accountEntryKey(engine, account, 0), entryVal(100n, 10n));
  server.setEntry(accountEntryKey(engine, account, 1), entryVal(500n, 99n));

  const ctx = fakeCtx(server);
  const keyFor = (k: number) => accountEntryKey(engine, account, k);

  // Time 50 correctly brackets k=0 (there is no k=-1, so only the upper
  // bound applies: 50 <= 100). k=1 is the wrong hint for this time — its own
  // lower bound, entry[0].covers_up_to_time=100, is not < 50.
  const verdict = await verifyBracket(ctx, keyFor, 1, 2, 50n);

  assert.deepEqual(verdict, { ok: false, reason: 'bracket-mismatch' });
});

// ---------------------------------------------------------------------------
// supplyAt — the instance-embedded cursor
// ---------------------------------------------------------------------------

test('supplyAt: supply cursor absent from a live instance is conclusive, not ambiguous', async () => {
  const token = randomContract();
  const engine = randomContract();
  const server = new FakeServer();

  server.setEntry(
    instanceKey(engine),
    instanceStorage([{ name: 'SnapshotCount', val: nativeToScVal(0, { type: 'u32' }) }]),
  );
  server.onCall('total_supply', () => ({ kind: 'value', val: nativeToScVal(12_345n, { type: 'i128' }) }));

  const answer = await supplyAt(fakeCtx(server), { token, engine }, 1_000n);

  assert.deepEqual(answer, { kind: 'value', balance: 12_345n, via: 'fallthrough' });
});

test('supplyAt: archived instance is reported archived, with no live figure available at all', async () => {
  const token = randomContract();
  const engine = randomContract();
  const server = new FakeServer();
  // Instance key deliberately never set.

  const answer = await supplyAt(fakeCtx(server), { token, engine }, 1_000n);

  assert.equal(answer.kind, 'archived');
  if (answer.kind === 'archived') assert.match(answer.keys[0].label, /instance/);
});

test('supplyAt: a bracket match resolves from the supply entry', async () => {
  const token = randomContract();
  const engine = randomContract();
  const server = new FakeServer();

  server.setEntry(
    instanceKey(engine),
    instanceStorage([{ name: 'SupplyCursor', val: cursorVal(1, 900n) }]),
  );
  server.setEntry(supplyEntryKey(engine, 0), entryVal(900n, 5_000n));

  const answer = await supplyAt(fakeCtx(server), { token, engine }, 400n);

  assert.deepEqual(answer, { kind: 'value', balance: 5_000n, via: 'entry' });
});

// ---------------------------------------------------------------------------
// claimable — against the distribution vault
// ---------------------------------------------------------------------------

test('claimable: a plain value passes through', async () => {
  const vault = randomContract();
  const account = randomAccount();
  const server = new FakeServer();
  server.onCall('claimable', () => ({ kind: 'value', val: nativeToScVal(250n, { type: 'i128' }) }));

  const answer = await claimable(fakeCtx(server), vault, 7n, account);

  assert.deepEqual(answer, { kind: 'value', amount: 250n });
});

test('claimable: a restore-needed read is reported archived, not mistaken for "not entitled"', async () => {
  const vault = randomContract();
  const account = randomAccount();
  const server = new FakeServer();
  server.onCall('claimable', () => ({ kind: 'restore' }));

  const answer = await claimable(fakeCtx(server), vault, 7n, account);

  assert.equal(answer.kind, 'archived');
});

test('claimable: a contract rejection (e.g. an unknown distribution) is reported as an error', async () => {
  const vault = randomContract();
  const account = randomAccount();
  const server = new FakeServer();
  server.onCall('claimable', () => ({ kind: 'error', message: 'HostError: ... DistributionNotFound ...' }));

  const answer = await claimable(fakeCtx(server), vault, 999n, account);

  assert.equal(answer.kind, 'error');
});

/** Alias of `instanceKey`, for readability. */
const instanceKeyFor = instanceKey;

/** Instance storage from a plain `{ SnapshotCount: n }`-shaped object. */
function instanceVal(fields: Record<string, number>): xdr.ScVal {
  return instanceStorage(
    Object.entries(fields).map(([name, v]) => ({ name, val: nativeToScVal(v, { type: 'u32' }) })),
  );
}

// ---------------------------------------------------------------------------
// Guards a mutation would otherwise loosen unnoticed
// ---------------------------------------------------------------------------
//
// Each of the three below pins an invariant that a mutation can loosen without
// failing any other test. They are grouped because they share a cause: all
// three sit on paths whose *happy* behaviour is well tested, so nothing else
// notices when the invariant itself is loosened.

/**
 * The fall-through guard is `last_covers_up_to < T`, strictly. Loosening it to
 * `<=` passes every other test, because the other inconsistency test uses a
 * cursor claiming coverage far beyond `T` — where both operators agree.
 *
 * The boundary is where they differ, and it is the case that pays money: if the
 * cursor covers up to exactly `T`, then `T` is inside recorded history and the
 * answer must come from an entry. Falling through would report the holder's
 * **current** balance for a record date their own history covers.
 */
test('the fall-through guard is strict: coverage up to exactly T must not fall through', async () => {
  const token = randomContract();
  const engine = randomContract();
  const account = randomAccount();
  const server = new FakeServer();

  // The cursor says its history covers through exactly 500, but the entry it
  // names stops at 300 — so the search falls through while the cursor says it
  // should not have.
  server.setEntry(accountCursorKey(engine, account), cursorVal(1, 500n));
  server.setEntry(accountEntryKey(engine, account, 0), entryVal(300n, 50n));
  server.onCall('balance', balanceHandler(999n));

  await assert.rejects(
    () => balanceAt(fakeCtx(server), { token, engine }, account, 500n),
    /internal inconsistency/,
    'T === last_covers_up_to is inside recorded history; falling through would report 999',
  );
});

/**
 * An event scan that stops before the chain head must not record coverage to
 * the head. Recording it means the next run resumes past the gap, so the window
 * is scanned by no run ever — and every account whose only activity fell inside
 * it is permanently missing from the index.
 */
test('scanEvents does not claim coverage to head when it stops early', async () => {
  const token = randomContract();
  const engine = randomContract();
  const server = new FakeServer();
  const index = emptyIndex('testnet', token, 1_000);

  // One page, well short of head (latestLedger 5,000,000), returning a cursor
  // identical to the one requested — the "stuck" case.
  const stuck = '4294967296-0'; // TOID for ledger 1, event 0
  server.setEventPages([{ events: [], cursor: stuck, latestLedger: 5_000_000 }]);

  await scanEvents(fakeCtx(server), token, 1_000, index);

  assert.notEqual(
    index.scannedThroughLedger,
    5_000_000,
    'a scan that never reached head must not record coverage to head',
  );
  assert.ok(
    index.scannedThroughLedger < 5_000_000,
    `expected coverage short of head, got ${index.scannedThroughLedger}`,
  );
});

/**
 * `readRegistry` decides which slot is *eligible* — the most recent whose time
 * has already passed — and the write path reads that slot on every balance
 * change. The comparison is `t > now` for pending, so a slot at exactly `now`
 * has passed and is eligible. Flipping it to `>=` makes the eligible slot the
 * previous one, which is the key `refresh` then extends first.
 */
test('readRegistry: a slot at exactly the current ledger time counts as passed', async () => {
  const token = randomContract();
  const engine = randomContract();
  const server = new FakeServer();
  server.latestLedgerCloseTime = '1000';

  server.setEntry(instanceKeyFor(engine), instanceVal({ SnapshotCount: 2 }));
  server.setEntry(snapshotTimeKey(engine, 0), nativeToScVal(900n, { type: 'u64' }));
  server.setEntry(snapshotTimeKey(engine, 1), nativeToScVal(1000n, { type: 'u64' }));

  const registry = await readRegistry(fakeCtx(server), engine, 2);

  assert.equal(registry.eligible, 1, 'a slot whose time equals now has passed');
  assert.equal(registry.pending.length, 0);
});

test('readRegistry: a slot in the future is pending and does not become eligible', async () => {
  const token = randomContract();
  const engine = randomContract();
  const server = new FakeServer();
  server.latestLedgerCloseTime = '1000';

  server.setEntry(instanceKeyFor(engine), instanceVal({ SnapshotCount: 2 }));
  server.setEntry(snapshotTimeKey(engine, 0), nativeToScVal(900n, { type: 'u64' }));
  server.setEntry(snapshotTimeKey(engine, 1), nativeToScVal(1001n, { type: 'u64' }));

  const registry = await readRegistry(fakeCtx(server), engine, 2);

  assert.equal(registry.eligible, 0);
  assert.deepEqual(registry.pending, [1001n]);
});

/**
 * The eligible slot is the one most likely to be archived — it is read by every
 * transfer forever and refreshed by nothing else — so the derivation has to
 * survive it being unreadable.
 *
 * Slots [900 past, 950 past AND ARCHIVED, 1001 future] at now=1000. The true
 * eligible slot is index 1. Skipping archived slots would let index 0 inherit
 * the label: a healthy key would get the priority, and the broken one would
 * appear as an ordinary slot with no marker — in exactly the scenario the label
 * exists for.
 */
test('readRegistry: an archived slot that could be the eligible one is flagged, not skipped past', async () => {
  const token = randomContract();
  const engine = randomContract();
  const server = new FakeServer();
  server.latestLedgerCloseTime = '1000';

  server.setEntry(instanceKeyFor(engine), instanceVal({ SnapshotCount: 3 }));
  server.setEntry(snapshotTimeKey(engine, 0), nativeToScVal(900n, { type: 'u64' }));
  // index 1 deliberately not set — archived.
  server.setEntry(snapshotTimeKey(engine, 2), nativeToScVal(1001n, { type: 'u64' }));

  const registry = await readRegistry(fakeCtx(server), engine, 3);

  assert.deepEqual(registry.archived, [1]);
  assert.equal(
    registry.eligibleUncertain,
    true,
    'an unreadable slot below the first pending one could be the eligible slot',
  );
  // `all` stays indexed, so slot times line up with their own indices.
  assert.equal(registry.all.length, 3);
  assert.equal(registry.all[0], 900n);
  assert.equal(registry.all[1], undefined);
  assert.equal(registry.all[2], 1001n);
});

test('readRegistry: with every slot readable, eligibility is certain', async () => {
  const token = randomContract();
  const engine = randomContract();
  const server = new FakeServer();
  server.latestLedgerCloseTime = '1000';

  server.setEntry(instanceKeyFor(engine), instanceVal({ SnapshotCount: 2 }));
  server.setEntry(snapshotTimeKey(engine, 0), nativeToScVal(900n, { type: 'u64' }));
  server.setEntry(snapshotTimeKey(engine, 1), nativeToScVal(1001n, { type: 'u64' }));

  const registry = await readRegistry(fakeCtx(server), engine, 2);

  assert.equal(registry.eligibleUncertain, false);
  assert.equal(registry.eligible, 0);
});

/**
 * An archived slot ABOVE the first pending one cannot be eligible — the
 * registry is sorted ascending, so it is later than a time already in the
 * future. Flagging it would make the warning fire on healthy tokens, and a
 * warning that fires routinely is one that gets ignored.
 */
test('readRegistry: an archived slot above the first pending one does not raise uncertainty', async () => {
  const token = randomContract();
  const engine = randomContract();
  const server = new FakeServer();
  server.latestLedgerCloseTime = '1000';

  server.setEntry(instanceKeyFor(engine), instanceVal({ SnapshotCount: 3 }));
  server.setEntry(snapshotTimeKey(engine, 0), nativeToScVal(900n, { type: 'u64' }));
  server.setEntry(snapshotTimeKey(engine, 1), nativeToScVal(1001n, { type: 'u64' }));
  // index 2 archived, but it sits after a slot already known to be pending.

  const registry = await readRegistry(fakeCtx(server), engine, 3);

  assert.deepEqual(registry.archived, [2]);
  assert.equal(registry.eligible, 0);
  assert.equal(registry.eligibleUncertain, false);
});

/** An unreadable instance is not an empty registry. */
test('readRegistry: refuses rather than reporting an empty registry for an archived instance', async () => {
  const token = randomContract();
  const engine = randomContract();
  const server = new FakeServer();
  // No instance entry set at all.
  await assert.rejects(() => readRegistry(fakeCtx(server), engine), /instance is not readable/);
});

/**
 * An archived slot BELOW the known eligible one raises no uncertainty.
 *
 * Slots are sorted ascending, so a slot below one that has already passed has
 * also passed — but it is not the *most recent* passed slot, which is what
 * "eligible" means. Flagging it would fire the warning on a token whose
 * eligible slot is perfectly healthy, and a warning that fires routinely is one
 * that gets ignored.
 */
test('readRegistry: an archived slot below the known eligible one raises no uncertainty', async () => {
  const token = randomContract();
  const engine = randomContract();
  const server = new FakeServer();
  server.latestLedgerCloseTime = '1000';

  server.setEntry(instanceKeyFor(engine), instanceVal({ SnapshotCount: 3 }));
  // index 0 archived — but index 1 is readable and has passed, so 1 is eligible
  // and 0 cannot be.
  server.setEntry(snapshotTimeKey(engine, 1), nativeToScVal(950n, { type: 'u64' }));
  server.setEntry(snapshotTimeKey(engine, 2), nativeToScVal(1001n, { type: 'u64' }));

  const registry = await readRegistry(fakeCtx(server), engine, 3);

  assert.deepEqual(registry.archived, [0]);
  assert.equal(registry.eligible, 1);
  assert.equal(
    registry.eligibleUncertain,
    false,
    'a slot below the known eligible one has passed, but is not the most recent that did',
  );
});

/**
 * An archived slot BETWEEN two pending slots raises no uncertainty either.
 *
 * This pins that the bound is the *first* pending index, not the last. Taking
 * the last would put every archived slot below the end of the pending tail into
 * the candidate set, flagging slots that are provably in the future.
 */
test('readRegistry: an archived slot between two pending slots raises no uncertainty', async () => {
  const token = randomContract();
  const engine = randomContract();
  const server = new FakeServer();
  server.latestLedgerCloseTime = '1000';

  server.setEntry(instanceKeyFor(engine), instanceVal({ SnapshotCount: 4 }));
  server.setEntry(snapshotTimeKey(engine, 0), nativeToScVal(900n, { type: 'u64' }));
  server.setEntry(snapshotTimeKey(engine, 1), nativeToScVal(1001n, { type: 'u64' }));
  // index 2 archived, sandwiched between two known-pending slots.
  server.setEntry(snapshotTimeKey(engine, 3), nativeToScVal(1003n, { type: 'u64' }));

  const registry = await readRegistry(fakeCtx(server), engine, 4);

  assert.deepEqual(registry.archived, [2]);
  assert.equal(registry.eligible, 0);
  assert.equal(
    registry.eligibleUncertain,
    false,
    'a slot above one already known to be pending is itself pending',
  );
});

/** Every slot archived: nothing is known, so eligibility is entirely uncertain. */
test('readRegistry: with every slot archived, eligibility is uncertain and all are candidates', async () => {
  const token = randomContract();
  const engine = randomContract();
  const server = new FakeServer();
  server.latestLedgerCloseTime = '1000';

  server.setEntry(instanceKeyFor(engine), instanceVal({ SnapshotCount: 2 }));
  // Neither slot set.

  const registry = await readRegistry(fakeCtx(server), engine, 2);

  assert.deepEqual(registry.archived, [0, 1]);
  assert.equal(registry.eligible, undefined);
  assert.equal(registry.eligibleUncertain, true);
  assert.deepEqual(registry.all, [undefined, undefined]);
});

/**
 * Archived slots on BOTH sides of a readable eligible one — the only shape
 * where treating `archived` and `candidates` as the same set is observable.
 *
 * Slots [0 archived, 1 readable-past, 2 archived, 3 readable-future, 4 archived]
 * at now=1000. Only index 2 can be the eligible slot:
 *   - index 0 is below the known eligible, so it passed *earlier* than slot 1;
 *   - index 4 is above a slot already known to be pending, so it is later still.
 *
 * `eligibleUncertain` alone is a single boolean, and would have `buildKeySet`
 * mark all three `[possibly eligible]` once any one qualifies — pointing an
 * operator at slots that provably are not what is breaking transfers.
 */
test('readRegistry: candidates exclude archived slots that provably cannot be eligible', async () => {
  const token = randomContract();
  const engine = randomContract();
  const server = new FakeServer();
  server.latestLedgerCloseTime = '1000';

  server.setEntry(instanceKeyFor(engine), instanceVal({ SnapshotCount: 5 }));
  server.setEntry(snapshotTimeKey(engine, 1), nativeToScVal(950n, { type: 'u64' }));
  server.setEntry(snapshotTimeKey(engine, 3), nativeToScVal(1001n, { type: 'u64' }));

  const registry = await readRegistry(fakeCtx(server), engine, 5);

  assert.deepEqual(registry.archived, [0, 2, 4], 'all three are archived and need restoring');
  assert.deepEqual(
    registry.candidates,
    [2],
    'only the slot between the known eligible and the first known pending can be eligible',
  );
  assert.equal(registry.eligible, 1);
  assert.equal(registry.eligibleUncertain, true);
});

/**
 * And the labelling/ordering must follow `candidates`, not `archived` — the
 * assertion above is on the derivation, this one is on what the operator reads.
 */
test('buildKeySet: only genuine candidates are labelled [possibly eligible], and they come first', async () => {
  const token = randomContract();
  const engine = randomContract();
  const account = randomAccount();
  const server = new FakeServer();
  server.latestLedgerCloseTime = '1000';

  server.setEntry(instanceKeyFor(engine), instanceVal({ SnapshotCount: 5 }));
  server.setEntry(snapshotTimeKey(engine, 1), nativeToScVal(950n, { type: 'u64' }));
  server.setEntry(snapshotTimeKey(engine, 3), nativeToScVal(1001n, { type: 'u64' }));

  const index = emptyIndex('testnet', token, 1_000);
  index.accounts[account] = {
    kNext: 0,
    lastCoversUpTo: '0',
    firstSeenLedger: 1_000,
    lastSeenLedger: 1_000,
  };

  const set = await buildKeySet(fakeCtx(server), engine, index);
  const registryKeys = set.keys.filter((k) => k.tier === 'registry');

  assert.equal(registryKeys[0].label, 'SnapshotTime(2) [possibly eligible]');
  const flagged = registryKeys.filter((k) => k.label.includes('possibly eligible'));
  assert.equal(flagged.length, 1, 'slots 0 and 4 are archived but cannot be eligible');

  // Every slot still gets a key exactly once — restoring is still needed for
  // all three archived ones, only the priority and the label differ.
  assert.equal(registryKeys.length, 5);
  const indices = registryKeys.map((k) => Number(/SnapshotTime\((\d)\)/.exec(k.label)![1])).sort();
  assert.deepEqual(indices, [0, 1, 2, 3, 4]);
});

// ---------------------------------------------------------------------------
// TTL expiry is not eviction
// ---------------------------------------------------------------------------
//
// An entry whose TTL has lapsed but which the eviction scan has not yet
// reached is STILL returned by `getLedgerEntries`, with `liveUntilLedgerSeq` at
// or below the current ledger. An `ExtendFootprintTTLOp` on it is accepted and
// leaves the TTL unchanged, so a `refresh` that treats it as stale reports
// success over a key it has not touched, and a `restore` that acts only on keys
// that read absent skips it.

test('isExpired: an entry past its TTL counts as expired even while it still reads present', () => {
  assert.equal(isExpired({ present: true, liveUntilLedgerSeq: 100 }, 200), true);
  assert.equal(isExpired({ present: true, liveUntilLedgerSeq: 0 }, 727), true);
});

test('isExpired: the boundary ledger is expired, not live', () => {
  // liveUntil === now means the last ledger it was alive for has closed.
  assert.equal(isExpired({ present: true, liveUntilLedgerSeq: 500 }, 500), true);
  assert.equal(isExpired({ present: true, liveUntilLedgerSeq: 501 }, 500), false);
});

test('isExpired: an absent entry is expired', () => {
  assert.equal(isExpired({ present: false }, 500), true);
});

test('isExpired: present with an unknown TTL is NOT treated as expired', () => {
  // Extend it rather than alarming about it, since we have no evidence it has
  // lapsed.
  assert.equal(isExpired({ present: true, liveUntilLedgerSeq: undefined }, 500), false);
});

// ---------------------------------------------------------------------------
// The shared classification rule
// ---------------------------------------------------------------------------
//
// `isExpired` being well covered is not enough: every CALL SITE can be reverted
// to an absence-only test without failing it, because tests of the helper do
// not exercise its use. These cover the verdict the commands actually switch on.

test('classifyKey: an expired entry is never extendable, however much headroom the number implies', () => {
  // liveUntil below `now` yields a large negative headroom, which a
  // headroom-only reading takes as "very stale, extend it" — an extend that is
  // accepted and does nothing. It is `expired`, and only a restore fixes it.
  assert.equal(classifyKey({ present: true, liveUntilLedgerSeq: 0 }, 727, 90 * 17280), 'expired');
  assert.equal(classifyKey({ present: false }, 727, 90 * 17280), 'expired');
});

test('classifyKey: inside the threshold is stale, outside it is warm', () => {
  const threshold = 90 * 17280;
  const now = 1_000_000;
  assert.equal(classifyKey({ present: true, liveUntilLedgerSeq: now + threshold - 1 }, now, threshold), 'stale');
  assert.equal(classifyKey({ present: true, liveUntilLedgerSeq: now + threshold }, now, threshold), 'warm');
  assert.equal(classifyKey({ present: true, liveUntilLedgerSeq: now + threshold + 1 }, now, threshold), 'warm');
});

test('classifyKey: present with no TTL is extendable, not alarmed', () => {
  assert.equal(
    classifyKey({ present: true, liveUntilLedgerSeq: undefined }, 1_000, 90 * 17280),
    'unknownTtl',
  );
});

test('classifyKey: the expiry boundary — liveUntil === now is expired', () => {
  assert.equal(classifyKey({ present: true, liveUntilLedgerSeq: 500 }, 500, 1_000), 'expired');
  assert.equal(classifyKey({ present: true, liveUntilLedgerSeq: 501 }, 500, 1_000), 'stale');
});

// ---------------------------------------------------------------------------
// The grouping the commands act on
// ---------------------------------------------------------------------------
//
// `classifyKey` being covered is not enough: every call site could ignore it
// and still pass. These cover the grouping itself, which is what `refresh`,
// `status` and `restore` share.

const tk = (label: string): TrackedKey => ({
  tier: 'entry',
  label,
  key: accountEntryKey(randomContract(), randomAccount(), 0),
});

test('partitionKeys: an expired key goes to expired, never to stale', () => {
  const now = 1_000;
  const keys = [tk('expired-present'), tk('absent'), tk('live')];
  const states = [
    { present: true, liveUntilLedgerSeq: 0 },
    { present: false },
    { present: true, liveUntilLedgerSeq: now + 10_000 },
  ];

  const p = partitionKeys(keys, states, now, 5_000);

  assert.deepEqual(p.expired.map((k) => k.label), ['expired-present', 'absent']);
  assert.equal(p.stale.length, 0, 'an expired key must never be queued for extension');
  assert.deepEqual(p.warm.map((k) => k.label), ['live']);
});

test('partitionKeys: unknown-TTL keys are extendable and not alarmed', () => {
  const keys = [tk('no-ttl')];
  const states = [{ present: true, liveUntilLedgerSeq: undefined }];

  const p = partitionKeys(keys, states, 1_000, 5_000);

  assert.deepEqual(p.unknownTtl.map((k) => k.label), ['no-ttl']);
  assert.deepEqual(p.stale.map((k) => k.label), ['no-ttl']);
  assert.equal(p.expired.length, 0);
});

test('partitionKeys: earliest ignores expired and unknown-TTL keys', () => {
  const now = 1_000;
  const keys = [tk('expired'), tk('no-ttl'), tk('near'), tk('far')];
  const states = [
    { present: true, liveUntilLedgerSeq: 0 },
    { present: true, liveUntilLedgerSeq: undefined },
    { present: true, liveUntilLedgerSeq: now + 100 },
    { present: true, liveUntilLedgerSeq: now + 9_000 },
  ];

  const p = partitionKeys(keys, states, now, 5_000);

  assert.equal(p.earliest, 100, 'a negative headroom from an expired key must not become "earliest"');
});

test('selectExpired: picks expired-but-present keys, which absence alone misses', () => {
  const now = 1_000;
  const items = ['a', 'b', 'c'];
  const states = [
    { present: true, liveUntilLedgerSeq: 0 }, // expired, still present
    { present: false }, // gone
    { present: true, liveUntilLedgerSeq: now + 5 }, // live
  ];

  assert.deepEqual(selectExpired(items, states, now), ['a', 'b']);
});
