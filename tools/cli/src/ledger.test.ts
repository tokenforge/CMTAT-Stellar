// Unit tests for `restoreEntries`' transaction plan, against a fake server:
// which keys go in which transaction, and when a transaction is fee-bumped.
import assert from 'node:assert/strict';
import { test } from 'node:test';

import { Account, Keypair, SorobanDataBuilder, StrKey, xdr } from '@stellar/stellar-sdk';

import { NETWORKS } from './config';
import { codeKey } from './contracts';
import { instanceKey, restoreEntries } from './ledger';
import { Ctx } from './rpc';

interface Sent {
  feeBump: boolean;
  keys: string[];
}

class FakeServer {
  sent: Sent[] = [];
  constructor(private resourceFee: (keys: xdr.LedgerKey[]) => bigint) {}

  async getAccount(id: string) {
    return new Account(id, String(this.sent.length));
  }

  // Echo the hand-built footprint back, as the RPC does for a restore, priced
  // by the scripted fee.
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  async simulateTransaction(tx: any) {
    const data = tx.toEnvelope().v1().tx().ext().sorobanData() as xdr.SorobanTransactionData;
    const keys = data.resources().footprint().readWrite();
    const fee = this.resourceFee(keys);
    return {
      _parsed: true,
      id: '1',
      latestLedger: 1,
      events: [],
      minResourceFee: fee.toString(),
      cost: { cpuInsns: '0', memBytes: '0' },
      transactionData: new SorobanDataBuilder(data.toXDR()).setResourceFee(fee.toString()),
    };
  }

  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  async sendTransaction(envelope: any) {
    const env = envelope.toEnvelope() as xdr.TransactionEnvelope;
    const feeBump = env.switch().name === 'envelopeTypeTxFeeBump';
    const inner = feeBump ? env.feeBump().tx().innerTx().v1() : env.v1();
    const keys = inner.tx().ext().sorobanData().resources().footprint().readWrite();
    this.sent.push({ feeBump, keys: keys.map((k) => k.toXDR('base64')) });
    return { status: 'PENDING', hash: `h${this.sent.length}` };
  }

  async getTransaction() {
    return { status: 'SUCCESS' };
  }
}

const ctxOf = (server: FakeServer, maxFee = 10_000_000_000n): Ctx =>
  ({ network: NETWORKS.local, server: server as unknown as Ctx['server'], source: Keypair.random(), maxFee }) as Ctx;

const contract = (n: number) => StrKey.encodeContract(Buffer.alloc(32, n));
const b64 = (k: xdr.LedgerKey) => k.toXDR('base64');

test('each code entry is restored in its own transaction, the other keys together', async () => {
  const server = new FakeServer(() => 1_000n);
  const a = instanceKey(contract(1));
  const b = instanceKey(contract(2));
  const x = codeKey('11'.repeat(32));
  const y = codeKey('22'.repeat(32));
  const hashes = await restoreEntries(ctxOf(server), [a, x, b, y], Keypair.random());
  assert.deepEqual(hashes, ['h1', 'h2', 'h3']);
  assert.deepEqual(
    server.sent.map((s) => s.keys),
    [[b64(a), b64(b)], [b64(x)], [b64(y)]],
  );
});

test('a single code entry is one transaction', async () => {
  const server = new FakeServer(() => 1_000n);
  const x = codeKey('11'.repeat(32));
  await restoreEntries(ctxOf(server), [x], Keypair.random());
  assert.deepEqual(server.sent.map((s) => s.keys), [[b64(x)]]);
});

test('a code restore above the u32 fee limit is fee-bumped, the rest is not', async () => {
  const server = new FakeServer((keys) =>
    keys.some((k) => k.switch().name === 'contractCode') ? 5_000_000_000n : 1_000n,
  );
  const a = instanceKey(contract(1));
  const x = codeKey('11'.repeat(32));
  await restoreEntries(ctxOf(server), [a, x], Keypair.random());
  assert.deepEqual(
    server.sent.map((s) => s.feeBump),
    [false, true],
  );
});

test('over the fee ceiling, the code restore is refused and the committed transaction is named', async () => {
  const server = new FakeServer((keys) =>
    keys.some((k) => k.switch().name === 'contractCode') ? 5_000_000_000n : 1_000n,
  );
  const a = instanceKey(contract(1));
  const x = codeKey('11'.repeat(32));
  await assert.rejects(
    restoreEntries(ctxOf(server, 4_294_967_295n), [a, x], Keypair.random()),
    /exceeds --max-fee[\s\S]*already committed before this failure: h1/,
  );
  // The instance restore went through; the code restore was never sent.
  assert.equal(server.sent.length, 1);
  assert.deepEqual(server.sent[0].keys, [b64(a)]);
});
