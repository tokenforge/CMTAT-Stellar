// Contract discovery and the instance/code reads `contracts.ts` builds on, against a mocked RPC.

import assert from 'node:assert/strict';
import test from 'node:test';

import { Address, Keypair, SorobanDataBuilder, StrKey, nativeToScVal, xdr } from '@stellar/stellar-sdk';

import { NETWORKS } from './config';
import {
  codeKey,
  describeLife,
  discoverContracts,
  instanceExecutable,
  isMissingFunction,
  lifeExpired,
  lifeLow,
  readContractLives,
  restoreHint,
  describeUnsupported,
  UnsupportedExecutableError,
} from './contracts';
import { refreshContractsWith } from './commands/refresh';
import { contractsRestoreSummary } from './commands/restore';
import { contractsStatusWith } from './commands/status';
import { instanceKey } from './ledger';
import { Ctx } from './rpc';

const id = (n: number) => StrKey.encodeContract(Buffer.alloc(32, n));
const TOKEN = id(1);
const ENGINE = id(2);
const RULES = id(3);
const DOCS = id(4);
const PROVIDER = id(5);
const ADAPTER = id(6);
const HASH_A = 'aa'.repeat(32);
const HASH_B = 'bb'.repeat(32);

const MISSING =
  'HostError: Error(WasmVm, MissingValue)\n\nEvent log (newest first):\n   0: [Diagnostic Event] ' +
  'contract:CAAA, topics:[error, Error(WasmVm, MissingValue)], data:["trying to invoke non-existent contract function", rule_engine]';

function instanceEntry(contract: string, hash: string | 'asset' | 'external', liveUntil: number) {
  const executable =
    hash === 'asset'
      ? xdr.ContractExecutable.contractExecutableStellarAsset()
      : hash === 'external'
        ? xdr.ContractExecutable.contractExecutableExternalRef(
            new xdr.ContractExecutableExternalRef({
              executableOwner: new Address(id(7)).toScAddress(),
              tag: 'cmtat',
            }),
          )
        : xdr.ContractExecutable.contractExecutableWasm(Buffer.from(hash, 'hex'));
  const val = xdr.LedgerEntryData.contractData(
    new xdr.ContractDataEntry({
      ext: new xdr.ExtensionPoint(0),
      contract: new Address(contract).toScAddress(),
      key: xdr.ScVal.scvLedgerKeyContractInstance(),
      durability: xdr.ContractDataDurability.persistent(),
      val: xdr.ScVal.scvContractInstance(new xdr.ScContractInstance({ executable, storage: null })),
    }),
  );
  return { key: instanceKey(contract), val, liveUntilLedgerSeq: liveUntil };
}

/** The owner's tag entry `instanceEntry`'s 'external' names: owner id(7), tag 'cmtat', holding `value`. */
function tagEntry(value: xdr.ScVal, liveUntil: number) {
  const key = xdr.LedgerKey.contractData(
    new xdr.LedgerKeyContractData({
      contract: new Address(id(7)).toScAddress(),
      key: xdr.ScVal.scvExecutableTag(Buffer.from('cmtat')),
      durability: xdr.ContractDataDurability.persistent(),
    }),
  );
  const val = xdr.LedgerEntryData.contractData(
    new xdr.ContractDataEntry({
      ext: new xdr.ExtensionPoint(0),
      contract: new Address(id(7)).toScAddress(),
      key: xdr.ScVal.scvExecutableTag(Buffer.from('cmtat')),
      durability: xdr.ContractDataDurability.persistent(),
      val: value,
    }),
  );
  return { key, val, liveUntilLedgerSeq: liveUntil };
}

function codeEntry(hash: string, liveUntil: number) {
  const val = xdr.LedgerEntryData.contractCode(
    new xdr.ContractCodeEntry({
      ext: new xdr.ContractCodeEntryExt(0),
      hash: Buffer.from(hash, 'hex'),
      code: Buffer.alloc(0),
    }),
  );
  return { key: codeKey(hash), val, liveUntilLedgerSeq: liveUntil };
}

type Reply = { value: string | string[] | null } | { error: string } | { restore: true };

class FakeServer {
  replies = new Map<string, Reply>(); // `${contract}.${method}`
  ledger = new Map<string, ReturnType<typeof instanceEntry> | ReturnType<typeof codeEntry>>();
  lookups: string[][] = [];

  put(e: ReturnType<typeof instanceEntry> | ReturnType<typeof codeEntry>) {
    this.ledger.set(e.key.toXDR('base64'), e);
  }

  sequence = 1;

  async getLatestLedger() {
    return { sequence: this.sequence };
  }

  async getLedgerEntries(...keys: xdr.LedgerKey[]) {
    this.lookups.push(keys.map((k) => k.toXDR('base64')));
    // Reversed, to prove the caller matches by key and not by position.
    const entries = keys.flatMap((k) => this.ledger.get(k.toXDR('base64')) ?? []).reverse();
    return { entries, latestLedger: 1 };
  }

  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  async simulateTransaction(tx: any) {
    const inv = tx.operations[0].func.invokeContract();
    const contract = Address.fromScAddress(inv.contractAddress()).toString();
    const r = this.replies.get(`${contract}.${inv.functionName().toString()}`);
    if (!r) return { error: `no reply scripted for ${contract}.${inv.functionName().toString()}` };
    if ('error' in r) return { error: r.error };
    if ('restore' in r) {
      const data = new SorobanDataBuilder().setReadOnly([instanceKey(contract)]).build();
      return {
        transactionData: {},
        restorePreamble: { transactionData: new SorobanDataBuilder(data), minResourceFee: '100' },
      };
    }
    const retval =
      r.value === null
        ? xdr.ScVal.scvVoid()
        : Array.isArray(r.value)
          ? xdr.ScVal.scvVec(r.value.map((a) => new Address(a).toScVal()))
          : nativeToScVal(r.value, { type: 'address' });
    return { transactionData: {}, result: { retval } };
  }
}

const ctxOf = (server: FakeServer): Ctx =>
  ({ network: NETWORKS.local, server: server as unknown as Ctx['server'], source: Keypair.random() }) as Ctx;

function fullToken(): FakeServer {
  const s = new FakeServer();
  s.replies.set(`${TOKEN}.snapshot_engine`, { value: ENGINE });
  s.replies.set(`${TOKEN}.rule_engine`, { value: RULES });
  s.replies.set(`${RULES}.rules`, { value: [] });
  s.replies.set(`${TOKEN}.document_registry`, { value: DOCS });
  s.replies.set(`${TOKEN}.role_provider`, { value: PROVIDER });
  s.replies.set(`${PROVIDER}.permission55`, { value: ADAPTER });
  return s;
}

test('discovery lists the token and what it points at, in order, with labels', async () => {
  const found = await discoverContracts(ctxOf(fullToken()), TOKEN, [id(9)]);
  assert.deepEqual(found, [
    { label: 'token', id: TOKEN },
    { label: 'snapshot engine', id: ENGINE },
    { label: 'rule engine', id: RULES },
    { label: 'document registry', id: DOCS },
    { label: 'role provider', id: PROVIDER },
    { label: 'permission55', id: ADAPTER },
    { label: 'contract', id: id(9) },
  ]);
});

test("discovery follows the rule engine to its rules, which sit on every transfer's path", async () => {
  const s = fullToken();
  s.replies.set(`${RULES}.rules`, { value: [id(7), id(8)] });
  const found = await discoverContracts(ctxOf(s), TOKEN);
  assert.deepEqual(
    found.filter((c) => c.label === 'rule').map((c) => c.id),
    [id(7), id(8)],
  );
});

test('a link behind an archived entry is reported as unread, never dropped', async () => {
  const s = fullToken();
  s.replies.set(`${RULES}.rules`, { restore: true });
  s.replies.set(`${PROVIDER}.permission55`, { restore: true });
  const unread: string[] = [];
  const found = await discoverContracts(ctxOf(s), TOKEN, [], unread);
  assert.equal(unread.length, 2);
  assert.ok(unread[0].startsWith("the rule engine's rules"));
  assert.ok(unread[1].startsWith("the role provider's permission55"));
  // What could be read is still listed.
  assert.ok(found.some((c) => c.label === 'document registry'));
});

test('an archived token is listed alone, with its attachments reported unread', async () => {
  const s = fullToken();
  s.replies.set(`${TOKEN}.snapshot_engine`, { restore: true });
  const unread: string[] = [];
  const found = await discoverContracts(ctxOf(s), TOKEN, [id(9)], unread);
  assert.deepEqual(found.map((c) => c.label), ['token', 'contract']);
  assert.equal(unread.length, 1);
  assert.ok(unread[0].startsWith("the token's attached contracts"));
});

test('discovery skips a null attachment', async () => {
  const s = fullToken();
  s.replies.set(`${TOKEN}.snapshot_engine`, { value: null });
  s.replies.set(`${TOKEN}.role_provider`, { value: null });
  const found = await discoverContracts(ctxOf(s), TOKEN);
  assert.deepEqual(found.map((c) => c.label), ['token', 'rule engine', 'document registry']);
});

test('on Light, a missing rule_engine and document_registry are skipped', async () => {
  const s = new FakeServer();
  s.replies.set(`${TOKEN}.snapshot_engine`, { value: ENGINE });
  s.replies.set(`${TOKEN}.rule_engine`, { error: MISSING });
  s.replies.set(`${TOKEN}.document_registry`, { error: MISSING });
  s.replies.set(`${TOKEN}.role_provider`, { value: null });
  const found = await discoverContracts(ctxOf(s), TOKEN);
  assert.deepEqual(found.map((c) => c.label), ['token', 'snapshot engine']);
});

test('any other read error propagates, including a missing snapshot_engine', async () => {
  const s = fullToken();
  s.replies.set(`${TOKEN}.rule_engine`, { error: 'HostError: Error(Contract, #7)' });
  await assert.rejects(discoverContracts(ctxOf(s), TOKEN), /Error\(Contract, #7\)/);

  const t = fullToken();
  t.replies.set(`${TOKEN}.snapshot_engine`, { error: MISSING });
  await assert.rejects(discoverContracts(ctxOf(t), TOKEN), /MissingValue/);
});

test('a role provider without permission55 is tolerated', async () => {
  const s = fullToken();
  s.replies.set(`${PROVIDER}.permission55`, { error: MISSING });
  const found = await discoverContracts(ctxOf(s), TOKEN);
  assert.ok(!found.some((c) => c.label === 'permission55'));
  assert.ok(found.some((c) => c.label === 'role provider'));
});

test('a provider whose permission55 is none adds nothing', async () => {
  const s = fullToken();
  s.replies.set(`${PROVIDER}.permission55`, { value: null });
  const found = await discoverContracts(ctxOf(s), TOKEN);
  assert.ok(!found.some((c) => c.label === 'permission55'));
});

test('discovery deduplicates by id and keeps the first label', async () => {
  const found = await discoverContracts(ctxOf(fullToken()), TOKEN, [ENGINE, id(9), id(9), TOKEN]);
  assert.equal(found.filter((c) => c.id === ENGINE).length, 1);
  assert.equal(found.find((c) => c.id === ENGINE)!.label, 'snapshot engine');
  assert.equal(found.filter((c) => c.id === id(9)).length, 1);
  assert.equal(found.filter((c) => c.id === TOKEN).length, 1);
});

test('the host error for a missing export is recognised, others are not', () => {
  assert.equal(isMissingFunction(new Error(MISSING)), true);
  assert.equal(isMissingFunction(new Error('x: trying to invoke non-existent contract function')), true);
  assert.equal(isMissingFunction(new Error('Error(Contract, #5)')), false);
  assert.equal(isMissingFunction(new Error('Error(WasmVm, InvalidAction)')), false);
});

test('the instance parser yields the wasm hash, and the code key built from it', () => {
  const e = instanceEntry(TOKEN, HASH_A, 100);
  assert.equal(instanceExecutable(e.val), HASH_A);
  const k = codeKey(HASH_A);
  assert.equal(k.switch().name, 'contractCode');
  assert.equal(Buffer.from(k.contractCode().hash()).toString('hex'), HASH_A);
});

test('a Stellar Asset Contract instance yields no code key', async () => {
  assert.equal(instanceExecutable(instanceEntry(TOKEN, 'asset', 100).val), 'asset');
  const s = new FakeServer();
  s.put(instanceEntry(TOKEN, 'asset', 500));
  const [l] = await readContractLives(ctxOf(s), [{ label: 'token', id: TOKEN }]);
  assert.equal(l.asset, true);
  assert.equal(l.wasmHash, undefined);
  assert.equal(l.code, undefined);
  assert.match(describeLife(l, 100), /code n\/a/);
  assert.equal(s.lookups.length, 1, 'no code read is issued');
  assert.equal(s.lookups[0].length, 1);
});

// CAP-85 (protocol 28): the code behind an external reference can be swapped
// without the contract's `upgrade`, so it is reported rather than followed.
test('an external-reference executable is refused, after a round trip through XDR', () => {
  const e = instanceEntry(TOKEN, 'external', 100);
  const decoded = xdr.LedgerEntryData.fromXDR(e.val.toXDR('base64'), 'base64');
  assert.throws(() => instanceExecutable(decoded), (err: unknown) => {
    assert.ok(err instanceof UnsupportedExecutableError);
    assert.match((err as Error).message, /contractExecutableExternalRef/);
    assert.deepEqual((err as UnsupportedExecutableError).reference, {
      owner: id(7),
      tagHex: Buffer.from('cmtat').toString('hex'),
    });
    return true;
  });
});

test('an external-reference contract is marked, and the others are still read', async () => {
  const s = new FakeServer();
  s.put(instanceEntry(TOKEN, HASH_A, 900));
  s.put(instanceEntry(ENGINE, 'external', 800));
  s.put(codeEntry(HASH_A, 600));
  const [token, engine] = await readContractLives(ctxOf(s), [
    { label: 'token', id: TOKEN },
    { label: 'snapshot engine', id: ENGINE },
  ]);
  assert.equal(engine.unsupported, 'contractExecutableExternalRef');
  assert.equal(engine.wasmHash, undefined, 'never resolved through the reference');
  assert.equal(engine.asset, undefined, 'never read as an asset contract');
  assert.equal(engine.code, undefined);
  assert.match(describeLife(engine, 100), /code UNSUPPORTED \(contractExecutableExternalRef\)/);
  assert.match(describeUnsupported(engine), new RegExp(`^UNSUPPORTED  snapshot engine ${ENGINE}: `));
  assert.equal(token.wasmHash, HASH_A);
  assert.equal(token.code?.liveUntilLedgerSeq, 600, "the token's code entry is still read");
});

test('two contracts on one wasm share one code read', async () => {
  const s = new FakeServer();
  s.put(instanceEntry(TOKEN, HASH_A, 900));
  s.put(instanceEntry(ENGINE, HASH_A, 800));
  s.put(instanceEntry(RULES, HASH_B, 700));
  s.put(codeEntry(HASH_A, 600));
  s.put(codeEntry(HASH_B, 500));
  const lives = await readContractLives(ctxOf(s), [
    { label: 'token', id: TOKEN },
    { label: 'snapshot engine', id: ENGINE },
    { label: 'rule engine', id: RULES },
  ]);
  const codeLookup = s.lookups[1];
  assert.equal(codeLookup.length, 2, 'one code key per distinct hash');
  assert.equal(lives[0].codeSharedWith, undefined);
  assert.equal(lives[1].codeSharedWith, 'token');
  assert.equal(lives[1].code?.liveUntilLedgerSeq, 600);
  assert.equal(lives[2].codeSharedWith, undefined);
  assert.equal(lives[2].code?.liveUntilLedgerSeq, 500);
  assert.equal(lives[0].instance.liveUntilLedgerSeq, 900);
  assert.equal(lives[1].instance.liveUntilLedgerSeq, 800);
  assert.match(describeLife(lives[1], 100), /code shared with token/);
});

test('an archived instance hides the hash and is reported expired', async () => {
  const s = new FakeServer();
  const [l] = await readContractLives(ctxOf(s), [{ label: 'token', id: TOKEN }]);
  assert.equal(l.instance.present, false);
  assert.equal(l.wasmHash, undefined);
  assert.equal(l.code, undefined);
  assert.equal(lifeExpired(l, 100), true);
  assert.match(describeLife(l, 100), /instance ARCHIVED .*code unknown/);
});

test('an expired code entry makes the contract expired, a live one does not', async () => {
  const s = new FakeServer();
  s.put(instanceEntry(TOKEN, HASH_A, 900));
  s.put(codeEntry(HASH_A, 50));
  const [l] = await readContractLives(ctxOf(s), [{ label: 'token', id: TOKEN }]);
  assert.equal(lifeExpired(l, 100), true);
  assert.equal(lifeExpired(l, 40), false);
  assert.match(describeLife(l, 100), /code ARCHIVED/);
});

test('an entry under 14 days is low, before it archives; an archived one is not low but expired', () => {
  const now = 1_000_000;
  const day = 17_280;
  const life = (inst: number, code: number) => ({
    label: 'vault',
    id: id(9),
    instance: { present: true, liveUntilLedgerSeq: now + inst * day },
    wasmHash: HASH_A,
    code: { present: true, liveUntilLedgerSeq: now + code * day },
  });
  assert.equal(lifeLow(life(100, 100), now), false);
  assert.equal(lifeLow(life(100, 13), now), true);
  assert.equal(lifeLow(life(13, 100), now), true);
  assert.equal(lifeLow(life(100, 20), now), false);
  const archived = life(100, -1);
  assert.equal(lifeLow(archived, now), false);
  assert.equal(lifeExpired(archived, now), true);
  // A shared code entry is judged where it was first listed.
  assert.equal(lifeLow({ ...life(100, 13), codeSharedWith: 'token' }, now), false);
});

// `status`'s contracts part, end to end against the mock: the exit code is what
// a monitor acts on.
async function statusExit(edit: (s: FakeServer) => void): Promise<number> {
  const day = 17_280;
  const s = fullToken();
  s.sequence = 1_000_000;
  for (const c of [TOKEN, ENGINE, RULES, DOCS, PROVIDER, ADAPTER]) s.put(instanceEntry(c, HASH_A, s.sequence + 100 * day));
  s.put(codeEntry(HASH_A, s.sequence + 100 * day));
  edit(s);
  const log = console.log;
  console.log = () => {};
  try {
    return await contractsStatusWith(ctxOf(s), { token: TOKEN });
  } finally {
    console.log = log;
  }
}

test('status exits 0 for a healthy deployment', async () => {
  assert.equal(await statusExit(() => {}), 0);
});

test('status exits 1 for a code entry under 14 days, before it archives', async () => {
  assert.equal(await statusExit((s) => s.put(codeEntry(HASH_A, s.sequence + 13 * 17_280))), 1);
  assert.equal(await statusExit((s) => s.put(codeEntry(HASH_A, s.sequence + 15 * 17_280))), 0);
});

test('status exits 1 for an archived instance and for a link it could not follow', async () => {
  assert.equal(await statusExit((s) => s.ledger.delete(instanceKey(DOCS).toXDR('base64'))), 1);
  assert.equal(await statusExit((s) => s.replies.set(`${RULES}.rules`, { restore: true })), 1);
});

test('status exits 2 when a contract runs an external reference, reporting the rest', async () => {
  const lines: string[] = [];
  const log = console.log;
  console.log = (...a: unknown[]) => void lines.push(a.join(' '));
  let code: number;
  try {
    const s = fullToken();
    s.sequence = 1_000_000;
    for (const c of [TOKEN, ENGINE, RULES, DOCS, PROVIDER, ADAPTER]) s.put(instanceEntry(c, HASH_A, s.sequence + 100 * 17_280));
    s.put(codeEntry(HASH_A, s.sequence + 100 * 17_280));
    s.put(instanceEntry(TOKEN, 'external', s.sequence + 100 * 17_280));
    code = await contractsStatusWith(ctxOf(s), { token: TOKEN });
  } finally {
    console.log = log;
  }
  assert.equal(code, 2);
  assert.ok(lines.some((l) => l.includes(`UNSUPPORTED  token ${TOKEN}`)));
  assert.ok(lines.some((l) => l.includes(`snapshot engine`) && l.includes('days')), 'the other contracts are still reported');
});

test('refresh still extends every other contract when one runs an external reference', async () => {
  const lines: string[] = [];
  const log = console.log;
  console.log = (...a: unknown[]) => void lines.push(a.join(' '));
  let code: number;
  try {
    const s = fullToken();
    s.sequence = 1_000_000;
    // Every entry inside the 90-day threshold, so each needs an extension.
    for (const c of [TOKEN, ENGINE, RULES, DOCS, PROVIDER, ADAPTER]) s.put(instanceEntry(c, HASH_A, s.sequence + 10 * 17_280));
    s.put(codeEntry(HASH_A, s.sequence + 10 * 17_280));
    s.put(instanceEntry(RULES, 'external', s.sequence + 10 * 17_280));
    code = await refreshContractsWith(ctxOf(s), undefined, { token: TOKEN, dryRun: true });
  } finally {
    console.log = log;
  }
  assert.equal(code, 2);
  assert.ok(lines.some((l) => l.includes(`UNSUPPORTED  rule engine ${RULES}`)), lines.join('\n'));
  assert.ok(
    lines.some((l) => /6 instance\(s\) and 1 code entry would be extended/.test(l)),
    `every instance and the token's code are still extended:\n${lines.join('\n')}`,
  );
});

// The reference `instanceEntry` writes for 'external': owner id(7), tag 'cmtat', in hex.
const KNOWN = (contract: string) => `${contract}:${id(7)}:${Buffer.from('cmtat').toString('hex')}`;
const DAYS = 17_280;

/**
 * `status` on a healthy deployment whose rule engine runs an external reference
 * whose tag names `HASH_B`, every entry 100 days out, after `change`.
 */
async function statusWithReference(
  accept: string[],
  change: (s: FakeServer) => void = () => {},
  at: string = RULES,
): Promise<{ code: number; lines: string[] }> {
  const lines: string[] = [];
  const log = console.log;
  console.log = (...a: unknown[]) => void lines.push(a.join(' '));
  try {
    const s = fullToken();
    s.sequence = 1_000_000;
    for (const c of [TOKEN, ENGINE, RULES, DOCS, PROVIDER, ADAPTER]) s.put(instanceEntry(c, HASH_A, s.sequence + 100 * DAYS));
    s.put(codeEntry(HASH_A, s.sequence + 100 * DAYS));
    s.put(instanceEntry(at, 'external', s.sequence + 100 * DAYS));
    s.put(tagEntry(xdr.ScVal.scvBytes(Buffer.from(HASH_B, 'hex')), s.sequence + 100 * DAYS));
    s.put(codeEntry(HASH_B, s.sequence + 100 * DAYS));
    change(s);
    return { code: await contractsStatusWith(ctxOf(s), { token: TOKEN, acceptReferences: accept }), lines };
  } finally {
    console.log = log;
  }
}

test('the unsupported line prints the --accept-reference value, the tag in hex', async () => {
  const { code, lines } = await statusWithReference([]);
  assert.equal(code, 2);
  assert.ok(lines.some((l) => l.includes(`--accept-reference ${KNOWN(RULES)}`)), lines.join('\n'));
});

test('an accepted reference exits 0 when it and everything else is healthy', async () => {
  const { code, lines } = await statusWithReference([KNOWN(RULES)]);
  assert.equal(code, 0, lines.join('\n'));
  assert.ok(lines.some((l) => l.includes(`KNOWN REFERENCE  rule engine ${RULES}`) && l.includes('"cmtat"')));
  assert.ok(!lines.some((l) => l.includes('UNSUPPORTED')), lines.join('\n'));
});

test("an accepted reference does not mask another contract's archival or low headroom", async () => {
  const archived = await statusWithReference([KNOWN(RULES)], (s) => s.ledger.delete(instanceKey(DOCS).toXDR('base64')));
  assert.equal(archived.code, 1);
  const low = await statusWithReference([KNOWN(RULES)], (s) => s.put(codeEntry(HASH_A, s.sequence + 13 * DAYS)));
  assert.equal(low.code, 1);
});

test("an accepted reference's own tag entry and code are monitored: archived, low or unresolvable exits 1", async () => {
  const tagGone = await statusWithReference([KNOWN(RULES)], (s) => s.ledger.delete(tagEntry(xdr.ScVal.scvVoid(), 0).key.toXDR('base64')));
  assert.equal(tagGone.code, 1, tagGone.lines.join('\n'));
  const tagLow = await statusWithReference([KNOWN(RULES)], (s) =>
    s.put(tagEntry(xdr.ScVal.scvBytes(Buffer.from(HASH_B, 'hex')), s.sequence + 13 * DAYS)),
  );
  assert.equal(tagLow.code, 1);
  const codeGone = await statusWithReference([KNOWN(RULES)], (s) => s.ledger.delete(codeKey(HASH_B).toXDR('base64')));
  assert.equal(codeGone.code, 1);
  const codeLow = await statusWithReference([KNOWN(RULES)], (s) => s.put(codeEntry(HASH_B, s.sequence + 13 * DAYS)));
  assert.equal(codeLow.code, 1);
  const notAHash = await statusWithReference([KNOWN(RULES)], (s) =>
    s.put(tagEntry(xdr.ScVal.scvBytes(Buffer.alloc(4)), s.sequence + 100 * DAYS)),
  );
  assert.equal(notAHash.code, 1);
  assert.ok(notAHash.lines.some((l) => l.includes('code unknown (the tag names no code)')), notAHash.lines.join('\n'));
});

test('an acceptance names the whole reference: another tag, owner or contract is still refused', async () => {
  const other = Buffer.from('other').toString('hex');
  for (const accept of [`${RULES}:${id(7)}:${other}`, `${RULES}:${id(8)}:${Buffer.from('cmtat').toString('hex')}`, `${RULES}:${id(7)}:cmtat`, KNOWN(DOCS), RULES]) {
    const { code, lines } = await statusWithReference([accept]);
    assert.equal(code, 2, accept);
    assert.ok(lines.some((l) => l.includes(`UNSUPPORTED  rule engine ${RULES}`)), accept);
    assert.ok(lines.some((l) => l.includes(`NOTE  --accept-reference ${accept} matches no contract`)), accept);
  }
});

test('a reference on the token cannot be accepted, and is offered no acceptance', async () => {
  const offered = await statusWithReference([], () => {}, TOKEN);
  assert.ok(offered.lines.some((l) => l.includes('a reference on the token cannot be accepted')), offered.lines.join('\n'));
  assert.ok(!offered.lines.some((l) => l.includes('accept it with --accept-reference')));
  const { code, lines } = await statusWithReference([KNOWN(TOKEN)], () => {}, TOKEN);
  assert.equal(code, 2);
  assert.ok(lines.some((l) => l.includes(`UNSUPPORTED  token ${TOKEN}`)));
  assert.ok(lines.some((l) => l.includes('names the token: a reference there is an incident')), lines.join('\n'));
});

test('every other contract can be accepted: cmtat-cli cannot tell who deployed it', async () => {
  for (const c of [ENGINE, RULES, DOCS, PROVIDER, ADAPTER]) {
    const { code, lines } = await statusWithReference([KNOWN(c)], () => {}, c);
    assert.equal(code, 0, `${c}\n${lines.join('\n')}`);
  }
});

test('a reference whose owner is not a contract is not offered and cannot be accepted', async () => {
  const account = Keypair.random().publicKey();
  const set = (s: FakeServer) => {
    const e = instanceEntry(RULES, 'external', s.sequence + 100 * DAYS);
    e.val.contractData().val().instance().executable().externalRef().executableOwner(new Address(account).toScAddress());
    s.put(e);
  };
  const offered = await statusWithReference([], set);
  assert.ok(offered.lines.some((l) => l.includes('is not a contract, so the reference cannot be resolved or accepted')), offered.lines.join('\n'));
  const spec = `${RULES}:${account}:${Buffer.from('cmtat').toString('hex')}`;
  const { code, lines } = await statusWithReference([spec], set);
  assert.equal(code, 2);
  assert.ok(lines.some((l) => l.includes('the owner is not a contract')), lines.join('\n'));
});

test("an accepted reference's tag entry past its TTL but not yet evicted exits 1", async () => {
  const { code, lines } = await statusWithReference([KNOWN(RULES)], (s) =>
    s.put(tagEntry(xdr.ScVal.scvBytes(Buffer.from(HASH_B, 'hex')), s.sequence - 1)),
  );
  assert.equal(code, 1, lines.join('\n'));
  assert.ok(lines.some((l) => l.includes("REFERENCE ARCHIVED: the owner's tag entry")), lines.join('\n'));
});

test('a reference warns 45 days ahead, and its problems are not sent to restore or refresh', async () => {
  const { code, lines } = await statusWithReference([KNOWN(RULES)], (s) => s.put(codeEntry(HASH_B, s.sequence + 40 * DAYS)));
  assert.equal(code, 1, '40 days is under the 45-day reference warning, though over the 14-day one');
  assert.ok(lines.some((l) => l.startsWith('           REFERENCE LOW: 40.0 days') && l.includes('under 45')), lines.join('\n'));
  const fine = await statusWithReference([KNOWN(RULES)], (s) => s.put(codeEntry(HASH_B, s.sequence + 50 * DAYS)));
  assert.equal(fine.code, 0, fine.lines.join('\n'));
  const under = await statusWithReference([KNOWN(RULES)], (s) => s.put(codeEntry(HASH_B, s.sequence + 45 * DAYS - 1)));
  assert.equal(under.code, 1, 'one ledger under 45 days');
  const at = await statusWithReference([KNOWN(RULES)], (s) => s.put(codeEntry(HASH_B, s.sequence + 45 * DAYS)));
  assert.equal(at.code, 0, 'exactly 45 days is not low');
  assert.ok(!lines.some((l) => l.includes("run 'cmtat-cli")), lines.join('\n'));
});

test('the tag is shown escaped: no control, format or separator character reaches a line', async () => {
  const tag = Buffer.from('a\nb‮c d\u0085e', 'utf8');
  const set = (s: FakeServer) => {
    const e = instanceEntry(RULES, 'external', s.sequence + 100 * DAYS);
    e.val.contractData().val().instance().executable().externalRef().tag(tag);
    s.put(e);
  };
  const spec = `${RULES}:${id(7)}:${tag.toString('hex')}`;
  const { lines } = await statusWithReference([spec], set);
  const line = lines.find((l) => l.includes('KNOWN REFERENCE  rule engine'));
  assert.ok(line, lines.join('\n'));
  assert.ok(!/[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/u.test(line!), line);
  assert.ok(line!.includes('\\u{202e}') && line!.includes('\\u{2028}') && line!.includes('\\u{85}'), line);
});

test('one tag entry shared by several accepted references is read once', async () => {
  const s = fullToken();
  s.sequence = 1_000_000;
  s.replies.set(`${RULES}.rules`, { value: [id(10), id(11)] });
  for (const c of [TOKEN, ENGINE, DOCS, PROVIDER, ADAPTER]) s.put(instanceEntry(c, HASH_A, s.sequence + 100 * DAYS));
  for (const c of [RULES, id(10), id(11)]) s.put(instanceEntry(c, 'external', s.sequence + 100 * DAYS));
  s.put(codeEntry(HASH_A, s.sequence + 100 * DAYS));
  s.put(tagEntry(xdr.ScVal.scvBytes(Buffer.from(HASH_B, 'hex')), s.sequence + 100 * DAYS));
  s.put(codeEntry(HASH_B, s.sequence + 100 * DAYS));
  const log = console.log;
  console.log = () => {};
  let code: number;
  try {
    code = await contractsStatusWith(ctxOf(s), { token: TOKEN, acceptReferences: [RULES, id(10), id(11)].map(KNOWN) });
  } finally {
    console.log = log;
  }
  assert.equal(code, 0);
  const tagKeyXdr = tagEntry(xdr.ScVal.scvVoid(), 0).key.toXDR('base64');
  assert.ok(s.lookups.some((b) => b.includes(tagKeyXdr)), 'the tag entry is read');
  for (const batch of s.lookups) assert.ok(batch.filter((k) => k === tagKeyXdr).length <= 1, 'no duplicate key in one request');
});

test('an acceptance whose contract has an archived instance says so', async () => {
  const { code, lines } = await statusWithReference([KNOWN(RULES)], (s) => s.ledger.delete(instanceKey(RULES).toXDR('base64')));
  assert.equal(code, 1);
  assert.ok(lines.some((l) => l.includes("not checked: the rule engine's instance is archived")), lines.join('\n'));
});

test('refresh with an accepted reference exits 1 for an archived contract, extending the rest and not the reference', async () => {
  const lines: string[] = [];
  const log = console.log;
  console.log = (...a: unknown[]) => void lines.push(a.join(' '));
  let code: number;
  try {
    const s = fullToken();
    s.sequence = 1_000_000;
    for (const c of [TOKEN, ENGINE, RULES, DOCS, PROVIDER, ADAPTER]) s.put(instanceEntry(c, HASH_A, s.sequence + 10 * DAYS));
    s.put(codeEntry(HASH_A, s.sequence + 10 * DAYS));
    s.put(instanceEntry(RULES, 'external', s.sequence + 10 * DAYS));
    s.put(tagEntry(xdr.ScVal.scvBytes(Buffer.from(HASH_B, 'hex')), s.sequence + 100 * DAYS));
    s.put(codeEntry(HASH_B, s.sequence + 10 * DAYS));
    s.put(instanceEntry(DOCS, HASH_A, s.sequence - 1));
    code = await refreshContractsWith(ctxOf(s), undefined, { token: TOKEN, dryRun: true, acceptReferences: [KNOWN(RULES)] });
  } finally {
    console.log = log;
  }
  assert.equal(code, 1, lines.join('\n'));
  assert.ok(lines.some((l) => l.includes(`ARCHIVED  document registry ${DOCS}`)), lines.join('\n'));
  assert.ok(lines.some((l) => l.includes(`KNOWN REFERENCE  rule engine ${RULES}`)));
  assert.ok(
    lines.some((l) => /5 instance\(s\) and 1 code entry would be extended/.test(l)),
    `every live instance, the accepted contract's included, and only the token's code, not the code the tag names:\n${lines.join('\n')}`,
  );
});

test('refresh exits 1 when only an accepted reference is archived or low, everything else healthy', async () => {
  const cases: Array<[string, (s: FakeServer) => void]> = [
    ['tag archived', (s) => s.ledger.delete(tagEntry(xdr.ScVal.scvVoid(), 0).key.toXDR('base64'))],
    ['code low', (s) => s.put(codeEntry(HASH_B, s.sequence + 30 * DAYS))],
  ];
  for (const [what, change] of cases) {
    const lines: string[] = [];
    const log = console.log;
    console.log = (...a: unknown[]) => void lines.push(a.join(' '));
    let code: number;
    try {
      const s = fullToken();
      s.sequence = 1_000_000;
      for (const c of [TOKEN, ENGINE, RULES, DOCS, PROVIDER, ADAPTER]) s.put(instanceEntry(c, HASH_A, s.sequence + 100 * DAYS));
      s.put(codeEntry(HASH_A, s.sequence + 100 * DAYS));
      s.put(instanceEntry(RULES, 'external', s.sequence + 100 * DAYS));
      s.put(tagEntry(xdr.ScVal.scvBytes(Buffer.from(HASH_B, 'hex')), s.sequence + 100 * DAYS));
      s.put(codeEntry(HASH_B, s.sequence + 100 * DAYS));
      change(s);
      code = await refreshContractsWith(ctxOf(s), undefined, { token: TOKEN, dryRun: true, acceptReferences: [KNOWN(RULES)] });
    } finally {
      console.log = log;
    }
    assert.equal(code, 1, `${what}\n${lines.join('\n')}`);
    assert.ok(lines.some((l) => l.includes('REFERENCE ')), what);
    assert.ok(!lines.some((l) => l.includes("run 'cmtat-cli restore")), `${what}: not sent to restore`);
  }
});

test('a reference tag holding no wasm hash is reported as unresolvable', async () => {
  const { code, lines } = await statusWithReference([KNOWN(RULES)], (s) =>
    s.put(tagEntry(xdr.ScVal.scvBytes(Buffer.alloc(4)), s.sequence + 100 * DAYS)),
  );
  assert.equal(code, 1);
  assert.ok(lines.some((l) => l.includes('REFERENCE UNRESOLVABLE: the tag entry holds no 32-byte wasm hash')), lines.join('\n'));
});

test('a reference tag or code entry that reports no TTL exits 1 and is not shown as 0 days', async () => {
  const noTtl = <T extends { liveUntilLedgerSeq: number }>(e: T): T => ({ ...e, liveUntilLedgerSeq: undefined as unknown as number });
  for (const [what, change] of [
    ['code', (s: FakeServer) => s.put(noTtl(codeEntry(HASH_B, 0)))],
    ['tag', (s: FakeServer) => s.put(noTtl(tagEntry(xdr.ScVal.scvBytes(Buffer.from(HASH_B, 'hex')), 0)))],
  ] as const) {
    const { code, lines } = await statusWithReference([KNOWN(RULES)], change);
    assert.equal(code, 1, `${what}\n${lines.join('\n')}`);
    assert.ok(lines.some((l) => l.includes('REFERENCE UNKNOWN TTL')), what);
    assert.ok(lines.some((l) => l.includes(`${what === 'tag' ? 'tag entry' : 'code'} TTL not reported`)), `${what}\n${lines.join('\n')}`);
    assert.ok(!lines.some((l) => /(^|\s)0\.0 days/.test(l)), `${what}: nothing shows 0 days\n${lines.join('\n')}`);
  }
});

test('an absent tag entry is described as archived, since a tag entry cannot be deleted', async () => {
  const { code, lines } = await statusWithReference([KNOWN(RULES)], (s) => s.ledger.delete(tagEntry(xdr.ScVal.scvVoid(), 0).key.toXDR('base64')));
  assert.equal(code, 1);
  assert.ok(lines.some((l) => l.includes('tag entry absent, code unknown (no tag entry to read it from)')), lines.join('\n'));
  assert.ok(lines.some((l) => l.includes("REFERENCE ABSENT: the owner's tag entry is archived (a tag entry cannot be deleted)")), lines.join('\n'));
  assert.ok(!lines.some((l) => l.includes('removed')), lines.join('\n'));
});

test('the KNOWN REFERENCE line carries the hex that is matched, and a quote or backslash in the tag stays inside its quotes', async () => {
  const tag = Buffer.from('x" (00), accepted \\', 'utf8');
  const set = (s: FakeServer) => {
    const e = instanceEntry(RULES, 'external', s.sequence + 100 * DAYS);
    e.val.contractData().val().instance().executable().externalRef().tag(tag);
    s.put(e);
  };
  const { lines } = await statusWithReference([`${RULES}:${id(7)}:${tag.toString('hex')}`], set);
  const line = lines.find((l) => l.includes('KNOWN REFERENCE  rule engine'));
  assert.ok(line, lines.join('\n'));
  assert.ok(line!.includes(`tag "x\\" (00), accepted \\\\" (${tag.toString('hex')})`), line);
});

test('the reference warning is the same 45 days in refresh, whatever --threshold says', async () => {
  for (const [thresholdDays, codeDays, want] of [[150, 120, 0], [0, 40, 1], [90, 50, 0]] as const) {
    const lines: string[] = [];
    const log = console.log;
    console.log = (...a: unknown[]) => void lines.push(a.join(' '));
    let code: number;
    try {
      const s = fullToken();
      s.sequence = 1_000_000;
      for (const c of [TOKEN, ENGINE, RULES, DOCS, PROVIDER, ADAPTER]) s.put(instanceEntry(c, HASH_A, s.sequence + 120 * DAYS));
      s.put(codeEntry(HASH_A, s.sequence + 120 * DAYS));
      s.put(instanceEntry(RULES, 'external', s.sequence + 120 * DAYS));
      s.put(tagEntry(xdr.ScVal.scvBytes(Buffer.from(HASH_B, 'hex')), s.sequence + 120 * DAYS));
      s.put(codeEntry(HASH_B, s.sequence + codeDays * DAYS));
      code = await refreshContractsWith(ctxOf(s), undefined, {
        token: TOKEN,
        dryRun: true,
        thresholdDays,
        acceptReferences: [KNOWN(RULES)],
      });
    } finally {
      console.log = log;
    }
    assert.equal(code, want, `--threshold ${thresholdDays}, code at ${codeDays} days\n${lines.join('\n')}`);
  }
});

test('an acceptance for a contract behind a link that was not followed says it may not have been reached', async () => {
  const { lines } = await statusWithReference([`${id(10)}:${id(7)}:00`], (s) => s.replies.set(`${RULES}.rules`, { restore: true }));
  assert.ok(lines.some((l) => l.includes('or its contract was not reached (NOT CHECKED above)')), lines.join('\n'));
  const reached = await statusWithReference([`${id(10)}:${id(7)}:00`]);
  assert.ok(reached.lines.some((l) => l.includes('matches no contract')), reached.lines.join('\n'));
  assert.ok(!reached.lines.some((l) => l.includes('not reached')), 'no hint when every link was followed');
});

test('restore prints no acceptance hint, since it takes no --accept-reference', () => {
  const ext = {
    label: 'rule',
    id: RULES,
    instance: { present: true },
    unsupported: 'contractExecutableExternalRef',
    reference: { owner: id(7), tagHex: Buffer.from('cmtat').toString('hex') },
  };
  const { lines } = contractsRestoreSummary(0, [], [ext as never], false);
  assert.ok(lines.some((l) => l.includes(`UNSUPPORTED  rule ${RULES}`)));
  assert.ok(!lines.some((l) => l.includes('--accept-reference')), lines.join('\n'));
  assert.match(describeUnsupported(ext as never, true), /--accept-reference /, 'status and refresh do offer it');
});

test('--engine adds a replaced engine, which nothing points at any more', async () => {
  const s = fullToken();
  const old = id(12);
  const found = await discoverContracts(ctxOf(s), TOKEN, [], [], old);
  assert.ok(found.some((c) => c.id === old && c.label === 'snapshot engine (--engine)'));
  // The current engine passed as --engine is not listed twice.
  const same = await discoverContracts(ctxOf(s), TOKEN, [], [], ENGINE);
  assert.equal(same.filter((c) => c.id === ENGINE).length, 1);
});

test('the restore hint carries --engine and every --contract', () => {
  assert.equal(
    restoreHint(TOKEN, [id(9)], id(12)),
    `cmtat-cli restore --token ${TOKEN} --engine ${id(12)} --contract ${id(9)} --extend`,
  );
});

test('restore never says every code entry is live when one runs an external reference', () => {
  const ext = { label: 'rule', id: RULES, instance: { present: true }, unsupported: 'contractExecutableExternalRef' };
  const plain = contractsRestoreSummary(0, [], [], false);
  assert.deepEqual(plain, { lines: ['contracts  every instance and code entry is live'], code: 0 });
  const withRef = contractsRestoreSummary(0, [], [ext as never], false);
  assert.equal(withRef.code, 0, 'a holder restoring their own entries is not failed by it');
  assert.ok(withRef.lines.some((l) => l.includes(`UNSUPPORTED  rule ${RULES}`)));
  assert.ok(!withRef.lines.some((l) => l.includes('every instance and code entry is live')), withRef.lines.join('\n'));
});
