// Unit tests for the pure parts of `rpc.ts`: the code-TTL plan, fee sealing, the read floor and
// the RPC's network check; and for `config.ts`'s network resolution.
import assert from 'node:assert/strict';
import { test } from 'node:test';

import {
  Account,
  Address,
  Keypair,
  Networks,
  Operation,
  SorobanDataBuilder,
  TransactionBuilder,
  rpc,
  xdr,
} from '@stellar/stellar-sdk';

import { NETWORKS, NetworkConfig, ROLES, TEST_NETWORKS, resolveNetworkConfig, rpcSecrets, scrubRpc } from './config';
import { addressFrozenKey } from './freezes';
import { roleAccountKey, roleMemberKey } from './roles';
import { markedData } from './testkit';
import {
  CODE_TTL_TARGET,
  CODE_TTL_THRESHOLD,
  Ctx,
  DEFAULT_MAX_FEE,
  LEDGERS_PER_DAY,
  MAX_RESOURCE_FEE,
  MAX_TX_FEE,
  assemble,
  checkMaxFee,
  codeExtendTo,
  RestoreNeededError,
  errorText,
  invoke,
  keyName,
  read,
  readFloor,
  readMarked,
  readYourWrites,
  rpcNetworkMismatch,
  sawLedger,
  selectNetwork,
  seal,
  submitRestore,
} from './rpc';

test('code at or above the threshold needs no extension', () => {
  assert.equal(codeExtendTo(CODE_TTL_THRESHOLD), undefined);
  assert.equal(codeExtendTo(CODE_TTL_TARGET), undefined);
});

test('fresh code (7 days) is extended to 120 days in one step', () => {
  assert.equal(codeExtendTo(7 * LEDGERS_PER_DAY), 120 * LEDGERS_PER_DAY);
});

test('code between 60 and 90 days is extended to the target', () => {
  assert.equal(codeExtendTo(75 * LEDGERS_PER_DAY), CODE_TTL_TARGET);
});

test('a threshold above the target still extends, never past the target', () => {
  const high = 130 * LEDGERS_PER_DAY;
  assert.equal(codeExtendTo(119 * LEDGERS_PER_DAY, high), CODE_TTL_TARGET);
  // More life than the target: "extending" it to 120 days would be a no-op that pays.
  assert.equal(codeExtendTo(125 * LEDGERS_PER_DAY, high), undefined);
  assert.equal(codeExtendTo(10 * LEDGERS_PER_DAY, high), CODE_TTL_TARGET);
  assert.equal(codeExtendTo(high, high), undefined);
});

test('a lower threshold leaves code that is above it alone', () => {
  assert.equal(codeExtendTo(80 * LEDGERS_PER_DAY, 30 * LEDGERS_PER_DAY), undefined);
  assert.equal(codeExtendTo(20 * LEDGERS_PER_DAY, 30 * LEDGERS_PER_DAY), CODE_TTL_TARGET);
});

// An extension of one code entry, assembled against a simulation that asks
// for `resourceFee`.
function extension(kp: Keypair, resourceFee: bigint, minResourceFee = 0n) {
  const key = xdr.LedgerKey.contractCode(new xdr.LedgerKeyContractCode({ hash: Buffer.alloc(32, 7) }));
  const data = new SorobanDataBuilder().setReadOnly([key]).build();
  const tx = new TransactionBuilder(new Account(kp.publicKey(), '1'), {
    fee: '100',
    networkPassphrase: Networks.TESTNET,
  })
    .addOperation(Operation.extendFootprintTtl({ extendTo: CODE_TTL_TARGET }))
    .setSorobanData(data)
    .setTimeout(60)
    .build();
  const simData = new SorobanDataBuilder(data.toXDR()).setResourceFee(resourceFee.toString());
  const sim = {
    id: '1',
    latestLedger: 1,
    events: [],
    _parsed: true,
    transactionData: simData,
    minResourceFee: resourceFee.toString(),
    cost: { cpuInsns: '0', memBytes: '0' },
  } as unknown as rpc.Api.SimulateTransactionSuccessResponse;
  return assemble(tx, sim, 'test extension', minResourceFee);
}

function declared(tx: ReturnType<typeof extension>): bigint {
  return BigInt(tx.toEnvelope().v1().tx().ext().sorobanData().resourceFee().toString());
}

test('a fee that fits the u32 field is sent as a plain transaction', () => {
  const kp = Keypair.random();
  const tx = extension(kp, 1_000_000n);
  const sealed = seal(tx, [kp]);
  assert.equal(sealed.feeBumped, false);
  assert.equal(sealed.fee, 1_000_100n);
  assert.equal(declared(tx), 1_000_000n);
});

test('a fee above the u32 field is declared in full and sent as a fee bump', () => {
  const kp = Keypair.random();
  const resourceFee = 5_680_156_140n;
  const tx = extension(kp, resourceFee);
  // The inner fee field holds the inclusion fee only; the resource fee is declared in full.
  assert.equal(BigInt(tx.fee), 100n);
  assert.equal(declared(tx), resourceFee);
  const sealed = seal(tx, [kp]);
  assert.equal(sealed.feeBumped, true);
  assert.ok(sealed.fee > MAX_TX_FEE);
  // buildFeeBumpTransaction: the base fee times (operations + 1), plus the resource fee.
  assert.equal(sealed.fee, resourceFee + 200n);
  const env = sealed.envelope.toEnvelope();
  assert.equal(env.switch().name, 'envelopeTypeTxFeeBump');
  assert.equal(env.feeBump().signatures().length, 1);
  assert.equal(env.feeBump().tx().innerTx().v1().signatures().length, 1);
});

test('a resource-fee floor above the u32 field forces a fee bump; below the simulation it changes nothing', () => {
  const kp = Keypair.random();
  const forced = extension(kp, 600_000_000n, MAX_TX_FEE + 1n);
  assert.equal(declared(forced), MAX_TX_FEE + 1n);
  const sealed = seal(forced, [kp]);
  assert.equal(sealed.feeBumped, true);
  assert.ok(sealed.fee > MAX_TX_FEE);
  assert.equal(declared(extension(kp, 600_000_000n, 1_000n)), 600_000_000n);
});

test('a resource-fee floor that fits the u32 field is still declared, in a plain transaction', () => {
  const kp = Keypair.random();
  const tx = extension(kp, 1_000_000n, 2_000_000_000n);
  assert.equal(declared(tx), 2_000_000_000n);
  assert.equal(BigInt(tx.fee), 2_000_000_100n);
  assert.equal(seal(tx, [kp]).feeBumped, false);
});

test('the boundary: exactly the u32 maximum is plain, one stroop more is a fee bump', () => {
  const kp = Keypair.random();
  assert.equal(seal(extension(kp, MAX_TX_FEE - 100n), [kp]).feeBumped, false);
  assert.equal(seal(extension(kp, MAX_TX_FEE - 99n), [kp]).feeBumped, true);
});

test('a resource fee of exactly the network maximum is declared, one stroop more is refused by name', () => {
  const kp = Keypair.random();
  assert.equal(declared(extension(kp, MAX_RESOURCE_FEE)), MAX_RESOURCE_FEE);
  assert.throws(() => extension(kp, MAX_RESOURCE_FEE + 1n), /test extension: resource fee .* network maximum/);
});

test('assembling over the u32 field leaves the caller\'s simulation untouched', () => {
  const kp = Keypair.random();
  const key = xdr.LedgerKey.contractCode(new xdr.LedgerKeyContractCode({ hash: Buffer.alloc(32, 7) }));
  const data = new SorobanDataBuilder().setReadOnly([key]).build();
  const tx = new TransactionBuilder(new Account(kp.publicKey(), '1'), { fee: '100', networkPassphrase: Networks.TESTNET })
    .addOperation(Operation.extendFootprintTtl({ extendTo: CODE_TTL_TARGET }))
    .setSorobanData(data)
    .setTimeout(60)
    .build();
  const sim = {
    _parsed: true,
    transactionData: new SorobanDataBuilder(data.toXDR()).setResourceFee('5000000000'),
    minResourceFee: '5000000000',
    cost: { cpuInsns: '0', memBytes: '0' },
    events: [],
    latestLedger: 1,
    id: '1',
  } as unknown as rpc.Api.SimulateTransactionSuccessResponse;
  assemble(tx, sim, 'test');
  assert.equal(sim.transactionData.build().resourceFee().toString(), '5000000000');
});

test('the fee ceiling: an offer at --max-fee passes, one stroop over is refused before sending', () => {
  const kp = Keypair.random();
  const sealed = seal(extension(kp, 5_000_000_000n), [kp]);
  const ctx = { maxFee: sealed.fee } as Ctx;
  assert.doesNotThrow(() => checkMaxFee(ctx, sealed, 'x'));
  assert.throws(() => checkMaxFee({ maxFee: sealed.fee - 1n } as Ctx, sealed, 'x'), /x: offered fee .* exceeds --max-fee .* nothing was sent/);
  // The default ceiling is the u32 maximum, so a fee bump needs it raised.
  assert.equal(DEFAULT_MAX_FEE, MAX_TX_FEE);
  assert.throws(() => checkMaxFee({ maxFee: DEFAULT_MAX_FEE } as Ctx, sealed, 'x'), /--max-fee 4294967295/);
});

// `submitRestore` against a fake server that records what is sent.
class RestoreServer {
  sent: xdr.TransactionEnvelope[] = [];
  async getAccount(id: string) {
    return new Account(id, '1');
  }
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  async sendTransaction(envelope: any) {
    this.sent.push(envelope.toEnvelope());
    return { status: 'PENDING', hash: 'h' };
  }
  async getTransaction() {
    return { status: 'SUCCESS' };
  }
}

function preamble(dataFee: bigint, minResourceFee: bigint) {
  const key = xdr.LedgerKey.contractCode(new xdr.LedgerKeyContractCode({ hash: Buffer.alloc(32, 3) }));
  return {
    minResourceFee: minResourceFee.toString(),
    transactionData: new SorobanDataBuilder().setReadWrite([key]).setResourceFee(dataFee.toString()),
  } as unknown as Parameters<typeof submitRestore>[1];
}

function restoreCtx(server: RestoreServer, maxFee: bigint): Ctx {
  return { network: NETWORKS.testnet, server: server as unknown as Ctx['server'], source: Keypair.random(), maxFee };
}

function innerOf(env: xdr.TransactionEnvelope) {
  return env.switch().name === 'envelopeTypeTxFeeBump' ? env.feeBump().tx().innerTx().v1().tx() : env.v1().tx();
}

test('the invoke-time restore declares the larger of the preamble\'s two fees, plain under the u32 field', async () => {
  for (const [dataFee, minFee] of [[0n, 1_000_000n], [1_000_000n, 0n], [1_000_000n, 1_000_000n]]) {
    const server = new RestoreServer();
    const kp = Keypair.random();
    await submitRestore(restoreCtx(server, DEFAULT_MAX_FEE), preamble(dataFee, minFee), kp);
    assert.equal(server.sent.length, 1);
    assert.equal(server.sent[0].switch().name, 'envelopeTypeTx');
    const inner = innerOf(server.sent[0]);
    assert.equal(BigInt(inner.ext().sorobanData().resourceFee().toString()), 1_000_000n);
    assert.equal(BigInt(inner.fee()), 1_000_100n);
  }
});

test('the invoke-time restore over the u32 field is a fee bump, sent only under a raised --max-fee', async () => {
  const fee = 5_000_000_000n;
  const refused = new RestoreServer();
  await assert.rejects(
    submitRestore(restoreCtx(refused, DEFAULT_MAX_FEE), preamble(fee, fee), Keypair.random()),
    /restore: offered fee .* exceeds --max-fee/,
  );
  assert.equal(refused.sent.length, 0);

  const server = new RestoreServer();
  await submitRestore(restoreCtx(server, 10_000_000_000n), preamble(fee, fee), Keypair.random());
  assert.equal(server.sent.length, 1);
  assert.equal(server.sent[0].switch().name, 'envelopeTypeTxFeeBump');
  assert.equal(BigInt(innerOf(server.sent[0]).ext().sorobanData().resourceFee().toString()), fee);
  assert.equal(BigInt(server.sent[0].feeBump().tx().fee().toString()), fee + 200n);
});

test('a fee bump needs the transaction source among the signers', () => {
  const kp = Keypair.random();
  const tx = extension(kp, 5_000_000_000n);
  assert.throws(() => seal(tx, [Keypair.random()]), /not among the signers/);
});

// ---------------------------------------------------------------------------
// Read your own writes: a read answered from a node behind this process's last
// write is retried until a node has caught up, and never returned stale.

function laggingServer(answers: number[]): { server: rpc.Server; calls: () => number } {
  let n = 0;
  const raw = {
    async _getLedgerEntries() {
      const latestLedger = answers[Math.min(n, answers.length - 1)];
      n += 1;
      return { latestLedger, entries: [] };
    },
    async _simulateTransaction() {
      const latestLedger = answers[Math.min(n, answers.length - 1)];
      n += 1;
      return { latestLedger };
    },
  };
  return { server: raw as unknown as rpc.Server, calls: () => n };
}

test('a read from a node behind the last write is retried until one has caught up', async () => {
  sawLedger(5_000_010);
  const { server, calls } = laggingServer([5_000_008, 5_000_009, 5_000_010]);
  readYourWrites(server, 0);
  const res = await (server as unknown as { _getLedgerEntries: () => Promise<{ latestLedger: number }> })._getLedgerEntries();
  assert.equal(res.latestLedger, 5_000_010);
  assert.equal(calls(), 3);
});

test('a simulation is held to the same floor as a ledger read', async () => {
  sawLedger(5_000_020);
  const { server, calls } = laggingServer([5_000_019, 5_000_021]);
  readYourWrites(server, 0);
  const res = await (server as unknown as { _simulateTransaction: () => Promise<{ latestLedger: number }> })._simulateTransaction();
  assert.equal(res.latestLedger, 5_000_021);
  assert.equal(calls(), 2);
});

test('a read at or past the floor is answered at once', async () => {
  sawLedger(5_000_030);
  const { server, calls } = laggingServer([5_000_030]);
  readYourWrites(server, 0);
  await (server as unknown as { _getLedgerEntries: () => Promise<unknown> })._getLedgerEntries();
  assert.equal(calls(), 1);
  assert.ok(readFloor() >= 5_000_030);
});

test('the floor only rises: an older ledger does not lower it', () => {
  sawLedger(5_000_040);
  sawLedger(5_000_001);
  sawLedger(undefined);
  assert.equal(readFloor(), 5_000_040);
});

test('mainnet resolves only with an RPC, which it does not bundle', () => {
  assert.equal(NETWORKS.mainnet.rpcUrl, '');
  assert.equal(NETWORKS.mainnet.networkPassphrase, Networks.PUBLIC);
  assert.equal(NETWORKS.mainnet.friendbotUrl, undefined);
  assert.match(String(resolveNetworkConfig('mainnet', undefined)), /no RPC for mainnet/);
  assert.match(String(resolveNetworkConfig('mainnet', '  ')), /no RPC for mainnet/);
  const net = resolveNetworkConfig('mainnet', 'https://rpc.example');
  assert.ok(typeof net !== 'string');
  assert.equal(net.rpcUrl, 'https://rpc.example');
  assert.equal(net.networkPassphrase, Networks.PUBLIC);
  assert.equal(NETWORKS.mainnet.rpcUrl, '', 'resolving does not change the table');
});

test('an RPC must be a URL, and plain http only to this machine', () => {
  assert.match(String(resolveNetworkConfig('mainnet', 'rpc.example')), /not a URL/);
  assert.match(String(resolveNetworkConfig('mainnet', 'http://rpc.example/key123')), /plain http to another machine; use https/);
  assert.doesNotMatch(String(resolveNetworkConfig('mainnet', 'http://rpc.example/key123')), /key123/);
  assert.match(String(resolveNetworkConfig('mainnet', 'ftp://rpc.example')), /neither http nor https/);
  for (const local of ['http://localhost:8000/rpc', 'http://127.0.0.1:8000', 'http://[::1]:8000']) {
    assert.ok(typeof resolveNetworkConfig('mainnet', local) !== 'string', local);
  }
  // A quickstart reached from another container serves no https; off mainnet, http goes anywhere.
  for (const name of ['local', 'testnet']) {
    assert.ok(typeof resolveNetworkConfig(name, 'http://host.docker.internal:8000/rpc') !== 'string', name);
  }
  assert.match(String(resolveNetworkConfig('local', 'http://u:SECRETPASS@localhost:8000')), /carries a user name or password/);
  assert.doesNotMatch(String(resolveNetworkConfig('local', 'http://u:SECRETPASS@localhost:8000')), /SECRETPASS/);
});

test('a bundled RPC is kept unless one is named', () => {
  const net = resolveNetworkConfig('testnet', undefined);
  assert.ok(typeof net !== 'string');
  assert.equal(net.rpcUrl, NETWORKS.testnet.rpcUrl);
  const other = resolveNetworkConfig('testnet', 'http://localhost:9000/rpc');
  assert.ok(typeof other !== 'string');
  assert.equal(other.rpcUrl, 'http://localhost:9000/rpc');
});

test('an unknown network name is refused', () => {
  assert.match(String(resolveNetworkConfig('futurenet', undefined)), /unknown network 'futurenet' — expected testnet, local, mainnet/);
  assert.match(String(resolveNetworkConfig('constructor', undefined)), /unknown network/);
});

test('an RPC serving another network is named, by origin only, and the right one passes', async () => {
  const serving = (passphrase: string) => ({
    getNetwork: async () => ({ passphrase }) as unknown as rpc.Api.GetNetworkResponse,
  });
  const mainnet = { ...NETWORKS.mainnet, rpcUrl: 'https://rpc.example/v1/secretkey' };
  assert.equal(await rpcNetworkMismatch(mainnet, serving(Networks.PUBLIC)), undefined);
  const wrong = String(await rpcNetworkMismatch(mainnet, serving(Networks.TESTNET)));
  assert.match(wrong, /the RPC at https:\/\/rpc\.example serves 'Test SDF Network ; September 2015', not mainnet/);
  assert.doesNotMatch(wrong, /secretkey/);
});

// selectNetwork: what the command line resolves to, with the RPC check stubbed.

/** A check that records which networks it was asked about and answers `answer`. */
function checker(answer: string | undefined | Error = undefined) {
  const asked: NetworkConfig[] = [];
  const check = async (n: NetworkConfig) => {
    asked.push(n);
    if (answer instanceof Error) throw answer;
    return answer;
  };
  return { asked, check };
}

test('the scenarios and the probe refuse mainnet, and ignore CMTAT_RPC_URL', async () => {
  assert.deepEqual(TEST_NETWORKS, ['testnet', 'local']);
  const c = checker();
  const env = { CMTAT_RPC_URL: 'https://rpc.example' };
  assert.match(
    String(await selectNetwork('mainnet', { testOnly: true, rpcUrl: 'https://rpc.example' }, env, c.check)),
    /unknown network 'mainnet' — expected testnet, local/,
  );
  const net = await selectNetwork('testnet', { testOnly: true }, env, c.check);
  assert.ok(typeof net !== 'string');
  assert.equal(net.rpcUrl, NETWORKS.testnet.rpcUrl);
  assert.equal(c.asked.length, 0, 'the bundled RPC is not asked');
});

test('a maintenance command takes --rpc-url, else CMTAT_RPC_URL, and asks it which network it serves', async () => {
  const env = { CMTAT_RPC_URL: 'https://env.example' };
  const c = checker();
  const fromFlag = await selectNetwork('mainnet', { rpcUrl: 'https://flag.example' }, env, c.check);
  assert.ok(typeof fromFlag !== 'string');
  assert.equal(fromFlag.rpcUrl, 'https://flag.example');
  const fromEnv = await selectNetwork('mainnet', {}, env, c.check);
  assert.ok(typeof fromEnv !== 'string');
  assert.equal(fromEnv.rpcUrl, 'https://env.example');
  const emptyFlag = await selectNetwork('mainnet', { rpcUrl: '' }, env, c.check);
  assert.ok(typeof emptyFlag !== 'string');
  assert.equal(emptyFlag.rpcUrl, 'https://env.example', 'an empty --rpc-url does not hide CMTAT_RPC_URL');
  assert.deepEqual(c.asked.map((n) => n.rpcUrl), ['https://flag.example', 'https://env.example', 'https://env.example']);
  // CMTAT_RPC_URL pointing at mainnet with the default -n testnet: asked, not trusted.
  const t = checker('the RPC serves mainnet');
  assert.equal(await selectNetwork('testnet', {}, env, t.check), 'the RPC serves mainnet');
  assert.equal(t.asked.length, 1);
});

test('an RPC that cannot be asked is a usage error, not a throw', async () => {
  const c = checker(new Error('401 Unauthorized at https://rpc.example/key12345\nstack line'));
  const got = await selectNetwork('mainnet', { rpcUrl: 'https://rpc.example/key12345' }, {}, c.check);
  assert.equal(got, 'cannot ask the RPC at https://rpc.example which network it serves: 401 Unauthorized at https://rpc.example/<redacted>');
  // The SDK throws a JSON-RPC error as a plain object.
  const plain = async () => {
    throw { code: -32001, message: 'rate limited' };
  };
  const got2 = String(await selectNetwork('mainnet', { rpcUrl: 'https://rpc.example/key' }, {}, plain));
  assert.match(got2, /which network it serves: .*rate limited/);
});

test('on mainnet a --secret argument is refused; elsewhere it is taken', async () => {
  const c = checker();
  assert.match(
    String(await selectNetwork('mainnet', { rpcUrl: 'https://rpc.example', secret: 'S...' }, {}, c.check)),
    /on mainnet, pass the signing key in CMTAT_SECRET_KEY, not --secret/,
  );
  assert.equal(c.asked.length, 0);
  assert.ok(typeof (await selectNetwork('testnet', { secret: 'S...' }, {}, c.check)) !== 'string');
});

test("an RPC URL's path segments and query values of 8 characters or more are redacted, raw and decoded", () => {
  const url = 'https://rpc.example/mainnet/v1/abcdef123456789?apikey=k%2Fey01234&b64=ab+cd%2Bef&net=public';
  const secrets = rpcSecrets(url);
  for (const part of ['abcdef123456789', 'k%2Fey01234', 'k/ey01234', 'ab+cd%2Bef', 'ab+cd+ef', 'ab cd+ef', 'ab%2Bcd%2Bef']) {
    assert.ok(secrets.includes(part), part);
  }
  for (const part of ['mainnet', 'v1', 'public', '/mainnet/v1/abcdef123456789', 'rpc.example']) {
    assert.ok(!secrets.includes(part), part);
  }
  assert.equal(
    scrubRpc('denied abcdef123456789 for k%2Fey01234 and ab+cd%2Bef at https://rpc.example/mainnet/v1/abcdef123456789', url),
    'denied <redacted> for <redacted> and <redacted> at https://rpc.example/mainnet/v1/<redacted>',
  );
  assert.equal(scrubRpc('saved to state/mainnet-C.json', url), 'saved to state/mainnet-C.json');
  assert.deepEqual(rpcSecrets('https://rpc.example/?KEY12345'), ['KEY12345']);
  assert.deepEqual(rpcSecrets('https://rpc.example'), []);
});

test("a failure's text keeps fetch's reason and a JSON-RPC error's code", () => {
  const refused = new TypeError('fetch failed', { cause: Object.assign(new Error('connect ECONNREFUSED'), { code: 'ECONNREFUSED' }) });
  assert.equal(errorText(refused), 'fetch failed (ECONNREFUSED)');
  assert.equal(errorText(new Error('fetch failed', { cause: new Error('certificate has expired') })), 'fetch failed (certificate has expired)');
  assert.equal(errorText(new Error('getaddrinfo ENOTFOUND x', { cause: { code: 'ENOTFOUND' } })), 'getaddrinfo ENOTFOUND x');
  assert.equal(errorText({ code: -32001, message: 'rate limited' }), 'rate limited (-32001)');
  assert.equal(errorText(new Error('plain')), 'plain');
});

test("with CMTAT_DEBUG, a failure's text carries its own stack and its cause's, each once", () => {
  const inner = new Error('restore failed');
  const outer = new Error(`${inner.message}\n(already committed before this failure: nothing)`, { cause: inner });
  const saved = process.env.CMTAT_DEBUG;
  process.env.CMTAT_DEBUG = '1';
  try {
    const text = errorText(outer);
    assert.ok(text.includes(`Caused by: ${inner.stack}`));
    assert.equal(text.split(inner.stack!).length - 1, 1);
    assert.ok(text.includes(outer.stack!));
  } finally {
    if (saved === undefined) delete process.env.CMTAT_DEBUG;
    else process.env.CMTAT_DEBUG = saved;
  }
});

test('a read marked for automatic restore returns its value and names the marked key (Protocol 23)', async () => {
  const contract = 'CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2KM';
  const key = (sym: string) =>
    xdr.LedgerKey.contractData(
      new xdr.LedgerKeyContractData({
        contract: Address.fromString(contract).toScAddress(),
        key: xdr.ScVal.scvSymbol(sym),
        durability: xdr.ContractDataDurability.persistent(),
      }),
    );
  // A read-only entry ahead of the read-write ones: the index is into the
  // read-write footprint, so reading it as into the whole one names `ReadOnly`.
  const [readOnly, live, archived] = [key('ReadOnly'), key('Live'), key('Archived')];
  const answer = (indices: number[]) => ({
    transactionData: new SorobanDataBuilder(
      new xdr.SorobanTransactionData({
        ext: new xdr.SorobanTransactionDataExt(1, new xdr.SorobanResourcesExtV0({ archivedSorobanEntries: indices })),
        resources: new xdr.SorobanResources({
          footprint: new xdr.LedgerFootprint({ readOnly: [readOnly], readWrite: [live, archived] }),
          instructions: 0,
          diskReadBytes: 0,
          writeBytes: 0,
        }),
        resourceFee: new xdr.Int64(0),
      }).toXDR('base64'),
    ),
    minResourceFee: '0',
    result: { auth: [], retval: xdr.ScVal.scvU32(7) },
    latestLedger: 1,
  });
  let indices = [1];
  const server = { simulateTransaction: async () => answer(indices) };
  const ctx = { network: NETWORKS.local, server, source: Keypair.random() } as unknown as Ctx;

  // The value a restore would bring back, returned rather than refused.
  assert.equal(await read<number>(ctx, contract, 'get'), 7);
  const r = await readMarked<number>(ctx, contract, 'get');
  assert.equal(r.value, 7);
  assert.deepEqual(r.archived.map((k) => k.toXDR('base64')), [archived.toXDR('base64')]);

  indices = [];
  assert.deepEqual((await readMarked(ctx, contract, 'get')).archived, []);

  // An index outside the read-write footprint is a malformed answer.
  indices = [2];
  await assert.rejects(readMarked(ctx, contract, 'get'), /outside its 2-entry read-write footprint/);
});

test('a read refused for a restore names the archived keys, so the operator knows which contract', () => {
  const contract = 'CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2KM';
  const instance = xdr.LedgerKey.contractData(
    new xdr.LedgerKeyContractData({
      contract: Address.fromString(contract).toScAddress(),
      key: xdr.ScVal.scvLedgerKeyContractInstance(),
      durability: xdr.ContractDataDurability.persistent(),
    }),
  );
  const balance = xdr.LedgerKey.contractData(
    new xdr.LedgerKeyContractData({
      contract: Address.fromString(contract).toScAddress(),
      key: xdr.ScVal.scvVec([xdr.ScVal.scvSymbol('Balance'), Address.fromString(contract).toScVal()]),
      durability: xdr.ContractDataDurability.persistent(),
    }),
  );
  const code = xdr.LedgerKey.contractCode(new xdr.LedgerKeyContractCode({ hash: Buffer.alloc(32, 0xab) }));
  assert.deepEqual([instance, balance, code].map(keyName), ['CAAA…D2KM instance', 'CAAA…D2KM Balance(CAAA…D2KM)', 'code abab…abab']);
  // The fields name the entry: the account, and a role by its name, not its id.
  const holder = 'GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF';
  assert.deepEqual(
    [roleMemberKey(contract, holder, ROLES.PAUSER), roleAccountKey(contract, ROLES.ADMIN, 2), addressFrozenKey(contract, holder)].map(keyName),
    ['CAAA…D2KM RoleMember(GAAA…AWHF, pauser)', 'CAAA…D2KM RoleAccount(admin, 2)', 'CAAA…D2KM AddressFrozen(GAAA…AWHF)'],
  );
  const err = new RestoreNeededError('snapshot_engine', [instance, code]);
  assert.match(err.message, /^snapshot_engine needs 2 archived entries restored first: CAAA…D2KM instance, code abab…abab — /);
});

test('invoke reports a restore when its simulation marks entries the transaction restores (Protocol 23)', async () => {
  const contract = 'CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2KM';
  const archived = xdr.LedgerKey.contractData(
    new xdr.LedgerKeyContractData({
      contract: Address.fromString(contract).toScAddress(),
      key: xdr.ScVal.scvSymbol('Archived'),
      durability: xdr.ContractDataDurability.persistent(),
    }),
  );
  const run = async (marked: xdr.LedgerKey[]) => {
    const source = Keypair.random();
    const server = {
      getAccount: async () => new Account(source.publicKey(), '1'),
      simulateTransaction: async () => ({
        transactionData: marked.length ? markedData(marked) : new SorobanDataBuilder(),
        minResourceFee: '0',
        result: { auth: [], retval: xdr.ScVal.scvU32(7) },
        latestLedger: 1,
        _parsed: true,
      }),
      sendTransaction: async () => ({ status: 'PENDING', hash: 'h' }),
      getTransaction: async () => ({
        status: rpc.Api.GetTransactionStatus.SUCCESS,
        ledger: 2,
        returnValue: xdr.ScVal.scvU32(7),
      }),
    };
    const ctx = { network: NETWORKS.local, server, source, maxFee: DEFAULT_MAX_FEE } as unknown as Ctx;
    return invoke<number>(ctx, contract, 'get', []);
  };
  const marked = await run([archived]);
  assert.equal(marked.returnValue, 7);
  assert.equal(marked.restored, true);
  assert.equal((await run([])).restored, false);
});

test('invoke refuses a malformed restore marking before it submits, never after the transaction landed', async () => {
  const contract = 'CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2KM';
  const source = Keypair.random();
  const data = markedData([]).build();
  // A mark at index 3 of an empty read-write footprint.
  data.ext(new xdr.SorobanTransactionDataExt(1, new xdr.SorobanResourcesExtV0({ archivedSorobanEntries: [3] })));
  let sent = 0;
  const server = {
    getAccount: async () => new Account(source.publicKey(), '1'),
    simulateTransaction: async () => ({
      transactionData: new SorobanDataBuilder(data.toXDR('base64')),
      minResourceFee: '0',
      result: { auth: [], retval: xdr.ScVal.scvU32(7) },
      latestLedger: 1,
      _parsed: true,
    }),
    sendTransaction: async () => {
      sent += 1;
      return { status: 'PENDING', hash: 'h' };
    },
    getTransaction: async () => ({ status: rpc.Api.GetTransactionStatus.SUCCESS, ledger: 2 }),
  };
  const ctx = { network: NETWORKS.local, server, source, maxFee: DEFAULT_MAX_FEE } as unknown as Ctx;
  await assert.rejects(invoke(ctx, contract, 'get', []), /outside its 0-entry read-write footprint/);
  assert.equal(sent, 0);
});
