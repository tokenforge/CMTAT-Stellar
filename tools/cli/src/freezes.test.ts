// The freeze-entry keys `freezes.ts` derives, the reads that prove them, the
// exit codes of the check, and the index's freeze record.

import assert from 'node:assert/strict';
import test from 'node:test';

import { Address, Keypair, SorobanDataBuilder, nativeToScVal, scValToNative, xdr } from '@stellar/stellar-sdk';

import { NETWORKS } from './config';
import { addressFrozenKey, buildFreezeKeySet, checkFreezes, freezeCoverage, frozenTokensKey, restoreFreezes } from './freezes';
import { Ctx } from './rpc';
import { scanEvents } from './snapshot';
import { markedData } from './testkit';
import { FreezeRecord, TokenIndex, beginFreezeRecord, emptyIndex, observe, observeFreeze, settleFreezeRecord } from './state';

const TOKEN = 'CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2KM';
const NOW = 5_000_000;
const THRESHOLD = 90 * 17_280;

function variantName(k: xdr.LedgerKey): string {
  return k.contractData().key().vec()![0].sym().toString();
}

test('the two freeze keys are named for the DataKey variants and are persistent', () => {
  const account = Keypair.random().publicKey();
  const keys = [addressFrozenKey(TOKEN, account), frozenTokensKey(TOKEN, account)];
  assert.deepEqual(keys.map(variantName), ['AddressFrozen', 'FrozenTokens']);
  for (const k of keys) assert.equal(k.contractData().durability().name, 'persistent');
});

// ---------------------------------------------------------------------------
// A mocked RPC: simulation by method and account, ledger entries by key
// ---------------------------------------------------------------------------

type Outcome =
  | { kind: 'value'; val: xdr.ScVal }
  | { kind: 'restore'; keys: xdr.LedgerKey[] }
  /** Protocol 23: answered as though restored, with `keys` marked for automatic restore. */
  | { kind: 'marked'; val: xdr.ScVal; keys: xdr.LedgerKey[] }
  | { kind: 'error'; message: string };

class FakeServer {
  handler: (method: string, account: string) => Outcome = (m) => (m === 'is_frozen' ? frozen(false) : amount(0n));
  calls: string[] = [];
  pages: unknown[] = [];
  /** Ledger entries present, by key XDR, with their live-until ledger. */
  entries = new Map<string, number>();

  setEntry(key: xdr.LedgerKey, liveUntil = NOW + 120 * 17_280): void {
    this.entries.set(key.toXDR('base64'), liveUntil);
  }

  async getLatestLedger() {
    return { sequence: NOW };
  }

  async getEvents() {
    return this.pages.shift() ?? { events: [], latestLedger: NOW };
  }

  async getLedgerEntries(...keys: xdr.LedgerKey[]) {
    const entries = keys.flatMap((k) => {
      const live = this.entries.get(k.toXDR('base64'));
      return live === undefined
        ? []
        : [{ key: k, liveUntilLedgerSeq: live, val: xdr.LedgerEntryData.contractData(contractDataEntry(k)) }];
    });
    return { entries, latestLedger: NOW };
  }

  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  async simulateTransaction(tx: any) {
    const inv = tx.operations[0].func.invokeContract();
    const method = inv.functionName().toString();
    const account = scValToNative(inv.args()[0]) as string;
    this.calls.push(`${method}(${account})`);
    const out = this.handler(method, account);
    if (out.kind === 'error') return { error: out.message };
    if (out.kind === 'restore') {
      const data = new SorobanDataBuilder().setReadOnly(out.keys).build();
      return {
        transactionData: {},
        restorePreamble: { transactionData: new SorobanDataBuilder(data), minResourceFee: '100' },
      };
    }
    if (out.kind === 'marked') return { transactionData: markedData(out.keys), result: { retval: out.val } };
    return { transactionData: {}, result: { retval: out.val } };
  }
}

function contractDataEntry(k: xdr.LedgerKey): xdr.ContractDataEntry {
  const cd = k.contractData();
  return new xdr.ContractDataEntry({
    ext: new xdr.ExtensionPoint(0),
    contract: cd.contract(),
    key: cd.key(),
    durability: cd.durability(),
    val: xdr.ScVal.scvBool(true),
  });
}

const ctxOf = (server: FakeServer): Ctx =>
  ({ network: NETWORKS.local, server: server as unknown as Ctx['server'], source: Keypair.random() }) as Ctx;

const frozen = (v: boolean): Outcome => ({ kind: 'value', val: xdr.ScVal.scvBool(v) });
const amount = (n: bigint): Outcome => ({ kind: 'value', val: nativeToScVal(n, { type: 'i128' }) });
const xdrOf = (keys: { key: xdr.LedgerKey }[]) => keys.map((k) => k.key.toXDR('base64'));
const MISSING: Outcome = {
  kind: 'error',
  message: 'HostError: Error(WasmVm, MissingValue) "trying to invoke non-existent contract function", get_frozen_tokens',
};

const rec = (r: Partial<FreezeRecord> = {}): FreezeRecord => ({ ledger: 1_200, ...r });

/**
 * An index that scanned 1,000..2,000 from the token's deployment at 1,000 and
 * recorded `freezes`, with `holders` as movers.
 */
function indexWith(freezes: Record<string, FreezeRecord> | undefined, holders: string[] = []): TokenIndex {
  const index = emptyIndex('local', TOKEN, 1_000);
  index.scannedThroughLedger = 2_000;
  index.deployedAtLedger = 1_000;
  if (freezes === undefined) delete index.freezeAccounts;
  else index.freezeAccounts = freezes;
  for (const h of holders) observe(index, h, 1_100);
  return index;
}

const quiet = () => {};

// ---------------------------------------------------------------------------
// buildFreezeKeySet
// ---------------------------------------------------------------------------

test('a frozen address and a partial freeze are each a key; an account with neither has none', async () => {
  const a = Keypair.random().publicKey();
  const b = Keypair.random().publicKey();
  const none = Keypair.random().publicKey();
  const server = new FakeServer();
  server.handler = (m, acc) => (m === 'is_frozen' ? frozen(acc === a) : amount(acc === b ? 40n : 0n));

  const set = await buildFreezeKeySet(ctxOf(server), TOKEN, { [a]: rec(), [b]: rec(), [none]: rec() }, []);

  // Accounts are read in address order, and these addresses are random.
  assert.deepEqual(
    xdrOf(set.keys).sort(),
    [addressFrozenKey(TOKEN, a).toXDR('base64'), frozenTokensKey(TOKEN, b).toXDR('base64')].sort(),
  );
  assert.equal(set.archived.length, 0);
  assert.equal(set.disagree.length, 0);
});

test('on Light, get_frozen_tokens is missing: asked once, and only AddressFrozen is tracked', async () => {
  const a = Keypair.random().publicKey();
  const b = Keypair.random().publicKey();
  const server = new FakeServer();
  server.handler = (m) => (m === 'is_frozen' ? frozen(true) : MISSING);

  const set = await buildFreezeKeySet(ctxOf(server), TOKEN, { [a]: rec(), [b]: rec() }, []);

  assert.equal(set.keys.length, 2);
  assert.ok(set.keys.every((k) => variantName(k.key) === 'AddressFrozen'));
  assert.equal(server.calls.filter((c) => c.startsWith('get_frozen_tokens')).length, 1);
});

test('a restore preamble on either read reports it archived, naming its keys, never "not frozen"', async () => {
  const a = Keypair.random().publicKey();
  const server = new FakeServer();
  server.handler = (m, acc) =>
    m === 'is_frozen'
      ? { kind: 'restore', keys: [addressFrozenKey(TOKEN, acc)] }
      : { kind: 'restore', keys: [frozenTokensKey(TOKEN, acc)] };

  const set = await buildFreezeKeySet(ctxOf(server), TOKEN, { [a]: rec() }, []);

  assert.equal(set.keys.length, 0);
  assert.deepEqual(set.archived.map((r) => r.what), [`is_frozen(${a})`, `get_frozen_tokens(${a})`]);
  assert.deepEqual(set.archived[1].keys.map((k) => k.toXDR('base64')), [frozenTokensKey(TOKEN, a).toXDR('base64')]);
});

test('a token reporting less frozen than the last freeze event is a disagreement', async () => {
  const a = Keypair.random().publicKey();
  const b = Keypair.random().publicKey();
  const server = new FakeServer();
  const set = await buildFreezeKeySet(
    ctxOf(server),
    TOKEN,
    { [a]: rec({ frozen: true }), [b]: rec({ frozenTokens: '40' }) },
    [],
  );
  assert.equal(set.disagree.length, 2);
  assert.ok(set.disagree.some((d) => d.startsWith(`is_frozen(${a}) is false`)));
  assert.ok(set.disagree.some((d) => d.startsWith(`get_frozen_tokens(${b}) is 0`)));
});

test('a token reporting more frozen than the record is a disagreement too', async () => {
  const a = Keypair.random().publicKey();
  const b = Keypair.random().publicKey();
  const server = new FakeServer();
  server.handler = (m, acc) => (m === 'is_frozen' ? frozen(acc === a) : amount(acc === b ? 70n : 0n));
  const set = await buildFreezeKeySet(
    ctxOf(server),
    TOKEN,
    { [a]: rec({ frozen: false, frozenAt: 1_100 }), [b]: rec({ frozenTokens: '40', frozenTokensAt: 1_150 }) },
    [],
  );
  assert.deepEqual(set.disagree.sort(), [
    `get_frozen_tokens(${b}) is 70; its freeze event at ledger 1150 left 40`,
    `is_frozen(${a}) is true; its address_frozen event at ledger 1100 set false`,
  ].sort());
});

test('the alarm names the ledger of the event its state comes from, not the last freeze event', async () => {
  const a = Keypair.random().publicKey();
  const set = await buildFreezeKeySet(
    ctxOf(new FakeServer()),
    TOKEN,
    { [a]: rec({ ledger: 1_400, frozen: true, frozenAt: 1_200, frozenTokens: '0', frozenTokensAt: 1_400 }) },
    [],
  );
  assert.deepEqual(set.disagree, [`is_frozen(${a}) is false; its address_frozen event at ledger 1200 set true`]);
});

test('a freeze with no event in a record kept from the deployment is an alarm; in a partial record it is not', async () => {
  const a = Keypair.random().publicKey();
  const holder = Keypair.random().publicKey();
  const server = new FakeServer();
  server.handler = (m) => (m === 'is_frozen' ? frozen(true) : amount(30n));
  server.setEntry(addressFrozenKey(TOKEN, holder));
  const recorded = { [a]: rec() };

  const complete = await buildFreezeKeySet(ctxOf(server), TOKEN, recorded, [holder], true);
  assert.deepEqual(complete.disagree.sort(), [
    `AddressFrozen exists for ${holder}; no freeze event in the index names it`,
    `get_frozen_tokens(${a}) is 30; no freeze event in the index sets an amount`,
    `is_frozen(${a}) is true; no address_frozen event in the index sets it`,
  ].sort());

  const partial = await buildFreezeKeySet(ctxOf(server), TOKEN, recorded, [holder], false);
  assert.deepEqual(partial.disagree, [], 'an index that began after the deployment may not have seen the freeze');
});

test('an undecodable freeze event is reported, and its stale state is not compared', async () => {
  const a = Keypair.random().publicKey();
  const set = await buildFreezeKeySet(
    ctxOf(new FakeServer()),
    TOKEN,
    { [a]: rec({ ledger: 1_300, frozen: true, frozenAt: 1_200, unreadFrozenAt: 1_300 }) },
    [],
    true,
  );
  assert.deepEqual(set.unread, [`the index could not decode the address_frozen event for ${a} at ledger 1300`]);
  assert.deepEqual(set.disagree, []);
});

test('check: an undecodable event is an alarm that does not send the operator back to index, exit 1', async () => {
  const a = Keypair.random().publicKey();
  const server = new FakeServer();
  server.handler = (m) => (m === 'is_frozen' ? frozen(true) : amount(0n));
  server.setEntry(addressFrozenKey(TOKEN, a));
  const lines: string[] = [];
  const r = await checkFreezes(
    ctxOf(server),
    TOKEN,
    indexWith({ [a]: rec({ frozen: true, frozenAt: 1_100, unreadFrozenAt: 1_200, frozenTokens: '0' }) }),
    NOW,
    THRESHOLD,
    (l) => lines.push(l),
    '',
  );
  assert.equal(r.code, 1);
  const alarm = lines.find((l) => l.includes('could not decode'));
  assert.ok(alarm && /re-indexing reads the same event again/.test(alarm) && !alarm.includes("run 'cmtat-cli index'"), lines.join('\n'));
});

test('check: on a record kept from the deployment a freeze with no event alarms; on a later one it does not', async () => {
  const a = Keypair.random().publicKey();
  const server = new FakeServer();
  server.handler = (m) => (m === 'is_frozen' ? frozen(true) : amount(0n));
  server.setEntry(addressFrozenKey(TOKEN, a));
  const run = async (index: TokenIndex) => {
    const lines: string[] = [];
    await checkFreezes(ctxOf(server), TOKEN, index, NOW, THRESHOLD, (l) => lines.push(l), '');
    return lines.filter((l) => l.startsWith('ALARM'));
  };
  assert.equal((await run(indexWith({ [a]: rec({ frozenTokens: '0' }) }))).length, 1);
  const late = indexWith({ [a]: rec({ frozenTokens: '0' }) });
  delete late.deployedAtLedger;
  assert.deepEqual(await run(late), []);
});

test('holders outside the freeze record are checked by key, with one read only to tell the variant', async () => {
  const holder = Keypair.random().publicKey();
  const other = Keypair.random().publicKey();
  const server = new FakeServer();
  server.setEntry(frozenTokensKey(TOKEN, holder));

  const set = await buildFreezeKeySet(ctxOf(server), TOKEN, {}, [holder, other]);

  assert.deepEqual(xdrOf(set.keys), [frozenTokensKey(TOKEN, holder).toXDR('base64')]);
  assert.deepEqual(server.calls, [`get_frozen_tokens(${holder})`]);
});

test('any other failure propagates; it is never read as a statement about the entries', async () => {
  const server = new FakeServer();
  server.handler = () => ({ kind: 'error', message: 'HostError: Error(Contract, #1)' });
  await assert.rejects(buildFreezeKeySet(ctxOf(server), TOKEN, { [Keypair.random().publicKey()]: rec() }, []));
});

// ---------------------------------------------------------------------------
// checkFreezes: exit codes
// ---------------------------------------------------------------------------

test('check: no index is "not checked", exit 2', async () => {
  const r = await checkFreezes(ctxOf(new FakeServer()), TOKEN, undefined, NOW, THRESHOLD, quiet, '');
  assert.equal(r.code, 2);
});

test('check: a healthy record exits 0 and names nothing to extend', async () => {
  const a = Keypair.random().publicKey();
  const server = new FakeServer();
  server.handler = (m) => (m === 'is_frozen' ? frozen(true) : amount(0n));
  server.setEntry(addressFrozenKey(TOKEN, a));
  const r = await checkFreezes(ctxOf(server), TOKEN, indexWith({ [a]: rec({ frozen: true }) }), NOW, THRESHOLD, quiet, '');
  assert.equal(r.code, 0);
  assert.equal(r.stale.length, 0);
});

test('check: an entry inside the threshold is returned to extend, exit 0', async () => {
  const a = Keypair.random().publicKey();
  const server = new FakeServer();
  server.handler = (m) => (m === 'is_frozen' ? frozen(true) : amount(0n));
  server.setEntry(addressFrozenKey(TOKEN, a), NOW + 10 * 17_280);
  const r = await checkFreezes(ctxOf(server), TOKEN, indexWith({ [a]: rec({ frozen: true }) }), NOW, THRESHOLD, quiet, '');
  assert.equal(r.code, 0);
  assert.deepEqual(xdrOf(r.stale), [addressFrozenKey(TOKEN, a).toXDR('base64')]);
});

test('check: an entry past its TTL exits 1', async () => {
  const a = Keypair.random().publicKey();
  const server = new FakeServer();
  server.handler = (m) => (m === 'is_frozen' ? frozen(true) : amount(0n));
  server.setEntry(addressFrozenKey(TOKEN, a), NOW - 1);
  const lines: string[] = [];
  const r = await checkFreezes(ctxOf(server), TOKEN, indexWith({ [a]: rec({ frozen: true }) }), NOW, THRESHOLD, (l) => lines.push(l), '');
  assert.equal(r.code, 1);
  assert.ok(!lines.some((l) => l.includes('ALARM')), lines.join('\n'));
});

test('check: a record whose scan began after the deployment is incomplete, exit 1', async () => {
  const a = Keypair.random().publicKey();
  const server = new FakeServer();
  server.handler = (m) => (m === 'is_frozen' ? frozen(true) : amount(0n));
  server.setEntry(addressFrozenKey(TOKEN, a));
  const index = indexWith({ [a]: rec({ frozen: true }) });
  delete index.deployedAtLedger;
  const lines: string[] = [];
  const r = await checkFreezes(ctxOf(server), TOKEN, index, NOW, THRESHOLD, (l) => lines.push(l), '');
  assert.equal(r.code, 1);
  assert.ok(lines.some((l) => /^INCOMPLETE — this index's scan began at ledger 1000, after the token's deployment/.test(l)), lines.join('\n'));
});

test('coverage: complete only from the deployment, partial after it, none without a record', () => {
  assert.equal(freezeCoverage(indexWith({})), 'complete');
  const late = indexWith({});
  delete late.deployedAtLedger;
  assert.equal(freezeCoverage(late), 'partial');
  assert.equal(freezeCoverage(indexWith(undefined)), 'none');
  const fresh = emptyIndex('local', TOKEN, 1_000);
  assert.equal(freezeCoverage(fresh), 'none', 'a new index has scanned nothing');
  // A rebuild that failed after the constructed event: its coverage never moved back.
  const failedRebuild = indexWith({});
  failedRebuild.scannedFromLedger = 1_500;
  assert.equal(freezeCoverage(failedRebuild), 'partial');
});

test('check: an archived read exits 1', async () => {
  const a = Keypair.random().publicKey();
  const server = new FakeServer();
  server.handler = (m, acc) => (m === 'is_frozen' ? { kind: 'restore', keys: [addressFrozenKey(TOKEN, acc)] } : MISSING);
  const r = await checkFreezes(ctxOf(server), TOKEN, indexWith({ [a]: rec() }), NOW, THRESHOLD, quiet, '');
  assert.equal(r.code, 1);
});

test('check: a disagreement exits 1', async () => {
  const a = Keypair.random().publicKey();
  const r = await checkFreezes(
    ctxOf(new FakeServer()),
    TOKEN,
    indexWith({ [a]: rec({ frozen: true }) }),
    NOW,
    THRESHOLD,
    quiet,
    '',
  );
  assert.equal(r.code, 1);
});

test('check: an index without a freeze record checks its holders and exits 1, incomplete', async () => {
  const holder = Keypair.random().publicKey();
  const server = new FakeServer();
  server.setEntry(addressFrozenKey(TOKEN, holder));
  const lines: string[] = [];
  const r = await checkFreezes(ctxOf(server), TOKEN, indexWith(undefined, [holder]), NOW, THRESHOLD, (l) => lines.push(l), '');
  assert.equal(r.code, 1);
  assert.equal(r.set?.keys.length, 1);
  assert.ok(lines.some((l) => l.includes('INCOMPLETE')));
});

test('check: an index that never scanned past its first ledger is incomplete, record or not', async () => {
  const index = emptyIndex('local', TOKEN, 1_000);
  const r = await checkFreezes(ctxOf(new FakeServer()), TOKEN, index, NOW, THRESHOLD, quiet, '');
  assert.equal(r.code, 1);
});

// ---------------------------------------------------------------------------
// The index's freeze record
// ---------------------------------------------------------------------------

const sym = (s: string) => nativeToScVal(s, { type: 'symbol' });
const addr = (a: string) => new Address(a).toScVal();
const total = (n: bigint) =>
  nativeToScVal({ amount: n, total: n }, { type: { amount: ['symbol', 'i128'], total: ['symbol', 'i128'] } });
/** One page that ends at head, so `scanEvents` stops after it. */
const page = (events: unknown[]) => ({
  events,
  cursor: `${(BigInt(NOW) << 32n).toString()}-0`,
  latestLedger: NOW,
});

test('freeze events record their account and implied state in freezeAccounts, not as a mover', async () => {
  const frozenOnly = Keypair.random().publicKey();
  const partial = Keypair.random().publicKey();
  const server = new FakeServer();
  server.pages = [
    page([
      { topic: [sym('address_frozen'), addr(frozenOnly), xdr.ScVal.scvBool(true)], ledger: 1_200 },
      { topic: [sym('tokens_frozen'), addr(partial)], value: total(60n), ledger: 1_300 },
      { topic: [sym('tokens_unfrozen'), addr(partial)], value: total(25n), ledger: 1_400 },
    ]),
  ];
  const index = emptyIndex('local', TOKEN, 1_000);

  await scanEvents(ctxOf(server), TOKEN, 1_000, index);

  assert.deepEqual(index.freezeAccounts, {
    [frozenOnly]: { ledger: 1_200, frozen: true, frozenAt: 1_200 },
    [partial]: { ledger: 1_400, frozenTokens: '25', frozenTokensAt: 1_400 },
  });
  assert.deepEqual(Object.keys(index.accounts), []);
});

test('an undecodable freeze event keeps the earlier state, marked unread, until one that decodes', async () => {
  const a = Keypair.random().publicKey();
  const server = new FakeServer();
  server.pages = [
    page([
      { topic: [sym('address_frozen'), addr(a), xdr.ScVal.scvBool(true)], ledger: 1_200 },
      { topic: [sym('tokens_frozen'), addr(a)], value: total(60n), ledger: 1_250 },
      { topic: [sym('address_frozen'), addr(a), sym('garbled')], ledger: 1_300 },
      { topic: [sym('tokens_unfrozen'), addr(a)], value: xdr.ScVal.scvVoid(), ledger: 1_350 },
    ]),
  ];
  const index = emptyIndex('local', TOKEN, 1_000);
  await scanEvents(ctxOf(server), TOKEN, 1_000, index);
  assert.deepEqual(index.freezeAccounts?.[a], {
    ledger: 1_350,
    frozen: true,
    frozenAt: 1_200,
    frozenTokens: '60',
    frozenTokensAt: 1_250,
    unreadFrozenAt: 1_300,
    unreadTokensAt: 1_350,
  });

  server.pages = [page([{ topic: [sym('address_frozen'), addr(a), xdr.ScVal.scvBool(false)], ledger: 1_400 }])];
  index.scannedThroughLedger = 1_350;
  await scanEvents(ctxOf(server), TOKEN, 1_351, index);
  assert.equal(index.freezeAccounts?.[a].frozen, false);
  assert.equal(index.freezeAccounts?.[a].unreadFrozenAt, undefined, 'a later event that decodes clears the mark');
  assert.equal(index.freezeAccounts?.[a].unreadTokensAt, 1_350, 'but only for its own kind');
});

test('a rebuild from the deployment fills in an older event of a kind the record lacks, and raises no alarm', async () => {
  const a = Keypair.random().publicKey();
  const server = new FakeServer();
  // An index started late saw only the partial freeze.
  server.pages = [page([{ topic: [sym('tokens_frozen'), addr(a)], value: total(25n), ledger: 6_000 }])];
  const index = emptyIndex('local', TOKEN, 5_000);
  await scanEvents(ctxOf(server), TOKEN, 5_000, index);
  // `index --from-ledger <deployment>` folds the older events into the same record.
  server.pages = [
    page([
      { topic: [sym('constructed'), addr(Keypair.random().publicKey())], ledger: 1_000 },
      { topic: [sym('address_frozen'), addr(a), xdr.ScVal.scvBool(true)], ledger: 2_000 },
      { topic: [sym('tokens_frozen'), addr(a)], value: total(25n), ledger: 6_000 },
    ]),
  ];
  await scanEvents(ctxOf(server), TOKEN, 1_000, index);
  assert.deepEqual(index.freezeAccounts?.[a], {
    ledger: 6_000,
    frozen: true,
    frozenAt: 2_000,
    frozenTokens: '25',
    frozenTokensAt: 6_000,
  });

  server.handler = (m) => (m === 'is_frozen' ? frozen(true) : amount(25n));
  const set = await buildFreezeKeySet(ctxOf(server), TOKEN, index.freezeAccounts!, [], true);
  assert.deepEqual(set.disagree, []);
});

test('an older event of the same kind never overrides a later one', async () => {
  const a = Keypair.random().publicKey();
  const index = emptyIndex('local', TOKEN, 1_000);
  observeFreeze(index, a, 2_000, { frozen: false });
  observeFreeze(index, a, 1_500, { frozen: true });
  observeFreeze(index, a, 1_800, { frozenTokens: '10' });
  assert.deepEqual(index.freezeAccounts?.[a], { ledger: 2_000, frozen: false, frozenAt: 2_000, frozenTokens: '10', frozenTokensAt: 1_800 });
});

test("the token's constructed event marks the index as covering its deployment", async () => {
  const server = new FakeServer();
  const owner = Keypair.random().publicKey();
  server.pages = [page([{ topic: [sym('constructed'), addr(owner)], ledger: 1_050 }])];
  const index = emptyIndex('local', TOKEN, 1_000);
  await scanEvents(ctxOf(server), TOKEN, 1_000, index);
  assert.equal(index.deployedAtLedger, 1_050);
  assert.deepEqual(Object.keys(index.accounts), [], 'the owner is not a mover');
});

test('an index without a freeze record does not start one on a resumed scan', async () => {
  const server = new FakeServer();
  server.pages = [page([{ topic: [sym('address_frozen'), addr(Keypair.random().publicKey()), xdr.ScVal.scvBool(true)], ledger: 1_200 }])];
  const index = indexWith(undefined);

  await scanEvents(ctxOf(server), TOKEN, 2_000, index);

  assert.equal(index.freezeAccounts, undefined);
});

test('a record begins only on a scan from the start of the range, and never over an existing one', () => {
  assert.equal(beginFreezeRecord(indexWith(undefined), 1_001), false, 'a resumed scan');
  const whole = indexWith(undefined);
  assert.equal(beginFreezeRecord(whole, 1_000), true);
  assert.deepEqual(whole.freezeAccounts, {});
  assert.equal(beginFreezeRecord(indexWith({}), 1_000), false, 'already recorded');
});

test('a begun record is kept only if the scan reached the earlier coverage', () => {
  const failed = indexWith({});
  assert.equal(settleFreezeRecord(failed, true, undefined, 2_000, undefined), false);
  assert.equal(failed.freezeAccounts, undefined);

  const short = indexWith({});
  assert.equal(settleFreezeRecord(short, true, 1_999, 2_000, undefined), false);
  assert.equal(short.freezeAccounts, undefined);

  const whole = indexWith({});
  assert.equal(settleFreezeRecord(whole, true, 2_000, 2_000, undefined), true);
  assert.deepEqual(whole.freezeAccounts, {});

  const existing = indexWith({});
  assert.equal(settleFreezeRecord(existing, false, undefined, 2_000, {}), true, 'not begun here: kept, as it was before');
  assert.deepEqual(existing.freezeAccounts, {});
});

// ---------------------------------------------------------------------------
// restoreFreezes: entries past their TTL that no read flags
// ---------------------------------------------------------------------------

/** A restore that brings each key back at the network minimum, recording what it was given. */
function restorer(server: FakeServer, got: string[]) {
  return async (keys: xdr.LedgerKey[]) => {
    for (const k of keys) {
      got.push(k.toXDR('base64'));
      server.setEntry(k, NOW + 120 * 17_280);
    }
    return ['h'];
  };
}

test('restore: a holder-path entry past its TTL is restored', async () => {
  const h = Keypair.random().publicKey();
  const server = new FakeServer();
  server.handler = (m) => (m === 'get_frozen_tokens' ? MISSING : frozen(false));
  server.setEntry(addressFrozenKey(TOKEN, h), NOW - 10);
  const got: string[] = [];
  const r = await restoreFreezes(ctxOf(server), TOKEN, indexWith(undefined, [h]), restorer(server, got), undefined, quiet);
  assert.deepEqual(got, [addressFrozenKey(TOKEN, h).toXDR('base64')]);
  assert.equal(r.restored, 1);
  assert.deepEqual(r.left, []);
});

test('restore: a recorded entry past its TTL that simulation still reads is restored', async () => {
  const a = Keypair.random().publicKey();
  const server = new FakeServer();
  server.handler = (m) => (m === 'is_frozen' ? frozen(true) : MISSING);
  server.setEntry(addressFrozenKey(TOKEN, a), 0);
  const got: string[] = [];
  const r = await restoreFreezes(
    ctxOf(server),
    TOKEN,
    indexWith({ [a]: rec({ frozen: true }) }),
    restorer(server, got),
    undefined,
    quiet,
  );
  assert.deepEqual(got, [addressFrozenKey(TOKEN, a).toXDR('base64')]);
  assert.equal(r.restored, 1);
  assert.deepEqual(r.left, []);
});

test('restore: an entry evicted from the ledger, found only because a read marks it, is restored', async () => {
  const a = Keypair.random().publicKey();
  const key = addressFrozenKey(TOKEN, a);
  const server = new FakeServer();
  // Not in the ledger entries at all, so no TTL reveals it.
  server.handler = (m) =>
    m === 'is_frozen'
      ? server.entries.has(key.toXDR('base64'))
        ? frozen(true)
        : { kind: 'marked', val: xdr.ScVal.scvBool(true), keys: [key] }
      : MISSING;
  const got: string[] = [];
  let extended: string[] = [];
  const r = await restoreFreezes(
    ctxOf(server),
    TOKEN,
    indexWith({ [a]: rec({ frozen: true }) }),
    restorer(server, got),
    async (keys) => {
      extended = keys.map((k) => k.toXDR('base64'));
      return ['e'];
    },
    quiet,
  );
  assert.deepEqual(got, [key.toXDR('base64')]);
  assert.equal(r.restored, 1);
  assert.deepEqual(r.left, []);
  assert.deepEqual(extended, [key.toXDR('base64')]);
});

test('restore: an entry a read still marks after its restore is left, and not extended', async () => {
  const a = Keypair.random().publicKey();
  const key = addressFrozenKey(TOKEN, a);
  const server = new FakeServer();
  server.handler = (m) => (m === 'is_frozen' ? { kind: 'marked', val: xdr.ScVal.scvBool(true), keys: [key] } : MISSING);
  let calls = 0;
  let extended: xdr.LedgerKey[] | undefined;
  const r = await restoreFreezes(
    ctxOf(server),
    TOKEN,
    indexWith({ [a]: rec({ frozen: true }) }),
    async () => {
      calls += 1;
      return ['h'];
    },
    async (keys) => {
      extended = keys;
      return ['e'];
    },
    quiet,
  );
  assert.equal(calls, 1);
  assert.equal(extended, undefined);
  assert.deepEqual(r.left.map((l) => l.what), [`is_frozen(${a})`]);
});

test('restore: an entry still past its TTL after its restore is left, not restored again', async () => {
  const h = Keypair.random().publicKey();
  const server = new FakeServer();
  server.handler = (m) => (m === 'get_frozen_tokens' ? MISSING : frozen(false));
  server.setEntry(addressFrozenKey(TOKEN, h), NOW - 10);
  let calls = 0;
  let extended: xdr.LedgerKey[] | undefined;
  const r = await restoreFreezes(
    ctxOf(server),
    TOKEN,
    indexWith(undefined, [h]),
    async () => {
      calls += 1;
      return ['h'];
    },
    async (keys) => {
      extended = keys;
      return ['e'];
    },
    quiet,
  );
  assert.equal(calls, 1);
  // An extend on a key still past its TTL would be accepted and do nothing.
  assert.equal(extended, undefined);
  assert.equal(r.left.length, 1);
  assert.match(r.left[0].what, /^AddressFrozen\(.*\) past its TTL$/);
});

test('restore: nothing past its TTL and nothing archived restores nothing', async () => {
  const a = Keypair.random().publicKey();
  const server = new FakeServer();
  server.handler = (m) => (m === 'is_frozen' ? frozen(true) : MISSING);
  server.setEntry(addressFrozenKey(TOKEN, a));
  const r = await restoreFreezes(ctxOf(server), TOKEN, indexWith({ [a]: rec() }), async () => assert.fail('no restore'), undefined, quiet);
  assert.equal(r.restored, 0);
  assert.deepEqual(r.left, []);
});

test('the unread frozen amount is reported, and its stale amount is not compared', async () => {
  const a = Keypair.random().publicKey();
  const server = new FakeServer();
  server.handler = (m) => (m === 'is_frozen' ? frozen(false) : amount(40n));
  const set = await buildFreezeKeySet(
    ctxOf(server),
    TOKEN,
    { [a]: rec({ ledger: 1_300, frozenTokens: '10', frozenTokensAt: 1_200, unreadTokensAt: 1_300 }) },
    [],
    true,
  );
  assert.deepEqual(set.unread, [`the index could not decode the freeze event for ${a}'s frozen amount at ledger 1300`]);
  assert.deepEqual(set.disagree, []);
});

test('a record without per-kind ledgers: its ledger bounds both kinds, and the alarm says so', async () => {
  const a = Keypair.random().publicKey();
  const index = emptyIndex('local', TOKEN, 1_000);
  // An index without per-kind ledgers: no `frozenAt` or `frozenTokensAt`.
  index.freezeAccounts = { [a]: { ledger: 2_000, frozen: true, frozenTokens: '5' } };
  observeFreeze(index, a, 1_500, { frozen: false });
  observeFreeze(index, a, 1_500, { frozenTokens: '0' });
  assert.deepEqual(index.freezeAccounts[a], { ledger: 2_000, frozen: true, frozenTokens: '5' }, 'older events change nothing');
  observeFreeze(index, a, 2_500, { frozenTokens: '7' });
  assert.deepEqual(index.freezeAccounts[a], { ledger: 2_500, frozen: true, frozenTokens: '7', frozenTokensAt: 2_500 });

  const server = new FakeServer();
  server.handler = (m) => (m === 'is_frozen' ? frozen(false) : amount(7n));
  const set = await buildFreezeKeySet(ctxOf(server), TOKEN, index.freezeAccounts, [], true);
  assert.deepEqual(set.disagree, [`is_frozen(${a}) is false; its address_frozen event at or before ledger 2500 set true`]);
});

test('a rebuild that fails part-way through a ledger puts the earlier record back', () => {
  const a = Keypair.random().publicKey();
  // A resumed scan saw ledger 2_000 whole: frozen, then unfrozen.
  const index = indexWith({ [a]: rec({ ledger: 2_000, frozen: false, frozenAt: 2_000 }) });
  const before = structuredClone(index.freezeAccounts);
  // `index --from-ledger <deployment>` folds ledger 2_000's first event and fails before its second.
  observeFreeze(index, a, 2_000, { frozen: true });
  assert.equal(index.freezeAccounts?.[a].frozen, true);
  assert.equal(settleFreezeRecord(index, false, undefined, 3_000, before), true);
  assert.deepEqual(index.freezeAccounts, before);

  // A scan that finished keeps what it folded.
  const done = indexWith({ [a]: rec() });
  observeFreeze(done, a, 2_000, { frozen: true });
  settleFreezeRecord(done, false, 3_000, 3_000, {});
  assert.equal(done.freezeAccounts?.[a].frozen, true);
});

test('on Light with no recorded account, the holder path asks for get_frozen_tokens once and reads no FrozenTokens key', async () => {
  const holder = Keypair.random().publicKey();
  const server = new FakeServer();
  server.handler = (m) => (m === 'is_frozen' ? frozen(false) : MISSING);
  server.setEntry(addressFrozenKey(TOKEN, holder));
  const asked: string[] = [];
  const getLedgerEntries = server.getLedgerEntries.bind(server);
  server.getLedgerEntries = async (...keys: xdr.LedgerKey[]) => {
    asked.push(...keys.map(variantName));
    return getLedgerEntries(...keys);
  };
  const set = await buildFreezeKeySet(ctxOf(server), TOKEN, {}, [holder]);
  assert.deepEqual(server.calls, [`get_frozen_tokens(${holder})`]);
  assert.deepEqual(asked, ['AddressFrozen']);
  assert.deepEqual(xdrOf(set.keys), [addressFrozenKey(TOKEN, holder).toXDR('base64')]);
});

test('a freeze event whose account cannot be decoded is kept by ledger and alarms, exit 1', async () => {
  const server = new FakeServer();
  server.pages = [
    page([
      { topic: [sym('address_frozen'), sym('not-an-address'), xdr.ScVal.scvBool(true)], ledger: 1_300 },
      { topic: [sym('tokens_frozen')], value: total(5n), ledger: 1_200 },
    ]),
  ];
  const index = indexWith({});
  await scanEvents(ctxOf(server), TOKEN, 1_000, index);
  assert.deepEqual(index.undecodedFreezeAt, [1_200, 1_300]);
  assert.deepEqual(index.freezeAccounts, {});

  const lines: string[] = [];
  const r = await checkFreezes(ctxOf(new FakeServer()), TOKEN, index, NOW, THRESHOLD, (l) => lines.push(l), '');
  assert.equal(r.code, 1);
  assert.ok(lines.some((l) => l.startsWith('ALARM') && l.includes('ledger 1300')), lines.join('\n'));
});
