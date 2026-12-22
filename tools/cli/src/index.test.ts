// The command line's network wiring, run as a process: which commands take
// mainnet, which RPC each uses, and what each refuses. RPCs are a stub on this
// machine, so no test reaches a network.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import * as fs from 'node:fs';
import * as http from 'node:http';
import { AddressInfo } from 'node:net';
import * as os from 'node:os';
import * as path from 'node:path';
import { test } from 'node:test';

import { Keypair, Networks } from '@stellar/stellar-sdk';

import { NETWORKS } from './config';
import { rpcNetworkMismatch, rpcServer } from './rpc';

const TOKEN = 'CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2KM';
const MAINTENANCE = ['index', 'status', 'refresh', 'restore', 'balance-at'];
const extra = (cmd: string) => (cmd === 'balance-at' ? ['--time', '1'] : []);

/**
 * Run `cmtat-cli args` with no CMTAT_* variables but `env`'s, returning its
 * exit code and stderr. Asynchronous, so a stub in this process can answer it.
 * `preload` is a module loaded first.
 */
function cli(
  args: string[],
  env: Record<string, string> = {},
  preload?: string,
): Promise<{ code: number | null; stderr: string }> {
  const base = Object.fromEntries(Object.entries(process.env).filter(([k]) => !k.startsWith('CMTAT_')));
  const pre = preload ? ['--require', preload] : [];
  const child = spawn(process.execPath, ['--require', 'ts-node/register', ...pre, path.join(__dirname, 'index.ts'), ...args], {
    env: { ...base, ...env, TS_NODE_TRANSPILE_ONLY: '1' },
  });
  let stderr = '';
  child.stderr.on('data', (d) => (stderr += d));
  child.stdout.resume();
  const timer = setTimeout(() => child.kill(), 60_000);
  return new Promise((resolve) =>
    child.on('close', (code) => {
      clearTimeout(timer);
      resolve({ code, stderr });
    }),
  );
}

/**
 * A JSON-RPC stub on a loopback port: `getNetwork` answers `passphrase`, or
 * the JSON-RPC error `getNetworkError`; every other method answers HTTP 500,
 * or with `echo` a JSON-RPC error quoting the request's path, as a provider
 * rejecting a key might; with `hang`, nothing is ever answered.
 */
async function stubRpc(
  opts: { passphrase?: string; getNetworkError?: { code: number; message: string }; echo?: boolean; hang?: boolean } = {},
): Promise<{ url: string; methods: string[]; close: () => Promise<void> }> {
  const methods: string[] = [];
  const server = http.createServer((req, res) => {
    let body = '';
    req.on('data', (d) => (body += d));
    req.on('end', () => {
      if (opts.hang) return;
      const call = JSON.parse(body) as { id: number; method: string };
      methods.push(call.method);
      const reply = (r: object) =>
        res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({ jsonrpc: '2.0', id: call.id, ...r }));
      if (call.method !== 'getNetwork') {
        if (opts.echo) reply({ error: { code: -32001, message: `key not allowed for ${req.url}` } });
        else res.writeHead(500).end();
        return;
      }
      if (opts.getNetworkError) reply({ error: opts.getNetworkError });
      else reply({ result: { passphrase: opts.passphrase ?? Networks.PUBLIC, protocolVersion: 29 } });
    });
  });
  await new Promise<void>((r) => server.listen(0, '127.0.0.1', r));
  const { port } = server.address() as AddressInfo;
  return {
    url: `http://127.0.0.1:${port}/v1/SECRETKEY1234567`,
    methods,
    close: () =>
      new Promise((r) => {
        server.closeAllConnections();
        server.close(() => r());
      }),
  };
}

/** A valid seed for an account nobody funded: enough to get past the key check. */
const SEED = Keypair.random().secret();

test('the scenarios and the probe refuse mainnet', async () => {
  for (const args of [
    ['scenario', 'roles', '-n', 'mainnet'],
    ['probe', 'deploy', '-n', 'mainnet', '--secret', 'S'],
    ['probe', 'status', '--probe', TOKEN, '-n', 'mainnet'],
  ]) {
    const r = await cli(args);
    assert.equal(r.code, 2, args.join(' '));
    assert.match(r.stderr, /unknown network 'mainnet' — expected testnet, local/, args.join(' '));
  }
});

test('every maintenance command takes mainnet, and refuses it without an RPC', async () => {
  for (const cmd of MAINTENANCE) {
    const r = await cli([cmd, '--token', TOKEN, '-n', 'mainnet', ...extra(cmd)]);
    assert.equal(r.code, 2, cmd);
    assert.match(r.stderr, /no RPC for mainnet: pass --rpc-url <url> or set CMTAT_RPC_URL/, cmd);
  }
});

test('an RPC URL with surrounding whitespace is used, and its key still redacted', async () => {
  for (const [args, env] of [
    [(url: string) => ['--rpc-url', ` ${url}`], () => ({})],
    [() => [], (url: string) => ({ CMTAT_RPC_URL: `\n${url} ` })],
  ] as [(u: string) => string[], (u: string) => Record<string, string>][]) {
    const rpc = await stubRpc({ echo: true });
    try {
      const r = await cli(['status', '--token', TOKEN, '-n', 'mainnet', ...args(rpc.url)], env(rpc.url));
      assert.equal(r.code, 2);
      assert.match(r.stderr, /key not allowed for \/v1\/<redacted>/);
      assert.doesNotMatch(r.stderr, /SECRETKEY1234567/);
    } finally {
      await rpc.close();
    }
  }
});

test('every maintenance command asks the RPC named by --rpc-url, or else by CMTAT_RPC_URL', async () => {
  const rpc = await stubRpc({ passphrase: Networks.TESTNET });
  try {
    for (const cmd of MAINTENANCE) {
      for (const [args, env] of [
        [['--rpc-url', rpc.url], {}],
        [[], { CMTAT_RPC_URL: rpc.url }],
        [['--rpc-url', '  '], { CMTAT_RPC_URL: rpc.url }],
      ] as [string[], Record<string, string>][]) {
        const what = `${cmd} ${args.join(' ')} ${Object.keys(env).join(' ')}`;
        const r = await cli([cmd, '--token', TOKEN, '-n', 'mainnet', ...args, ...extra(cmd)], env);
        assert.equal(r.code, 2, what);
        assert.match(r.stderr, /serves 'Test SDF Network ; September 2015', not mainnet/, what);
        assert.doesNotMatch(r.stderr, /SECRETKEY1234567/, what);
      }
    }
  } finally {
    await rpc.close();
  }
});

test('a command that signs refuses --secret on mainnet before asking the RPC anything', async () => {
  const rpc = await stubRpc();
  try {
    for (const cmd of ['refresh', 'restore', 'balance-at']) {
      const r = await cli([cmd, '--token', TOKEN, '-n', 'mainnet', '--rpc-url', rpc.url, '--secret', 'S', ...extra(cmd)]);
      assert.equal(r.code, 2, cmd);
      assert.match(r.stderr, /on mainnet, pass the signing key in CMTAT_SECRET_KEY, not --secret/, cmd);
    }
    assert.deepEqual(rpc.methods, []);
  } finally {
    await rpc.close();
  }
});

test("an RPC refusing the network check exits 2 with the provider's reason and no stack trace", async () => {
  const rpc = await stubRpc({ getNetworkError: { code: -32001, message: 'invalid API key' } });
  try {
    const r = await cli(['status', '--token', TOKEN, '-n', 'mainnet', '--rpc-url', rpc.url]);
    assert.equal(r.code, 2);
    assert.match(r.stderr, /cannot ask the RPC at http:\/\/127\.0\.0\.1:\d+ which network it serves: .*invalid API key/);
    assert.doesNotMatch(r.stderr, /\[object Object\]|SECRETKEY1234567|\n\s+at /);
  } finally {
    await rpc.close();
  }
});

test('a read failing after the network check exits 2, not 1', async () => {
  for (const [cmd, env] of [
    ['status', {}],
    ['restore', { CMTAT_SECRET_KEY: SEED }],
  ] as [string, Record<string, string>][]) {
    const rpc = await stubRpc();
    try {
      const r = await cli([cmd, '--token', TOKEN, '-n', 'mainnet', '--rpc-url', rpc.url], env);
      assert.equal(r.code, 2, cmd);
      assert.ok(rpc.methods.some((m) => m !== 'getNetwork'), `${cmd}: ${rpc.methods.join(' ')}`);
    } finally {
      await rpc.close();
    }
  }
});

test("a provider's error is printed as its text, without the key it echoes, and without a stack", async () => {
  for (const [cmd, env] of [
    ['status', {}],
    ['refresh', { CMTAT_SECRET_KEY: SEED }],
    ['restore', { CMTAT_SECRET_KEY: SEED }],
    ['index', {}],
  ] as [string, Record<string, string>][]) {
    const rpc = await stubRpc({ echo: true });
    try {
      const r = await cli([cmd, '--token', TOKEN, '-n', 'mainnet', '--rpc-url', rpc.url, ...(cmd === 'index' ? ['--from-ledger', '1'] : [])], env);
      assert.equal(r.code, 2, cmd);
      assert.match(r.stderr, /key not allowed for \/v1\/<redacted>/, cmd);
      assert.doesNotMatch(r.stderr, /SECRETKEY1234567|\[object Object\]|\n\s+at /, cmd);
    } finally {
      await rpc.close();
    }
  }
});

test('a missing signing key names the variable, without a stack', async () => {
  const rpc = await stubRpc();
  try {
    const r = await cli(['restore', '--token', TOKEN, '-n', 'mainnet', '--rpc-url', rpc.url]);
    assert.equal(r.code, 2);
    assert.match(r.stderr, /no signing key: set CMTAT_SECRET_KEY, or off mainnet pass --secret <seed>/);
    assert.doesNotMatch(r.stderr, /\n\s+at /);
  } finally {
    await rpc.close();
  }
});

test("commander's usage errors exit 2, a stray argument among them, and help exits 0", async () => {
  for (const args of [
    ['status', '-n', 'mainnet'],
    ['status', '--token', TOKEN, '--rpc', 'https://x'],
    ['status', '--token', TOKEN, 'mainnet'],
    ['no-such-command'],
  ]) {
    assert.equal((await cli(args)).code, 2, args.join(' '));
  }
  assert.equal((await cli(['status', '--help'])).code, 0);
  assert.equal((await cli(['--version'])).code, 0);
});

// Its own timeout: without the request timeout the call waits out Node's
// five-minute default, four times.
test('an RPC that never answers fails at the request timeout', { timeout: 10_000 }, async () => {
  const rpc = await stubRpc({ hang: true });
  try {
    const started = Date.now();
    await assert.rejects(
      rpcNetworkMismatch({ ...NETWORKS.mainnet, rpcUrl: rpc.url }, rpcServer({ ...NETWORKS.mainnet, rpcUrl: rpc.url }, 300)),
      /timeout of 300 ?ms exceeded/,
    );
    assert.ok(Date.now() - started < 5_000);
  } finally {
    await rpc.close();
  }
});

test("a mistyped option carrying the RPC URL is refused by commander without printing the key", async () => {
  for (const arg of [
    '--rpcurl=https://rpc.example/v1/SECRETKEY1234567',
    '--rpc-urll=https://rpc.example/v1/SECRETKEY1234567',
    '--rpc-urll= https://rpc.example/v1/SECRETKEY1234567',
  ]) {
    const r = await cli(['status', '--token', TOKEN, '-n', 'mainnet', arg]);
    assert.equal(r.code, 2, arg);
    assert.match(r.stderr, /unknown option/, arg);
    assert.doesNotMatch(r.stderr, /SECRETKEY1234567/, arg);
  }
});

test('an RPC URL carrying a password is refused without printing it', async () => {
  const r = await cli(['status', '--token', TOKEN, '-n', 'mainnet', '--rpc-url', 'https://user:SECRETPASS@rpc.example/x']);
  assert.equal(r.code, 2);
  assert.match(r.stderr, /carries a user name or password/);
  assert.doesNotMatch(r.stderr, /SECRETPASS/);
});

test('an event scan that fails exits 2, and keeps what it found', async () => {
  // The stub cannot build a ledger header, so the latest ledger is answered here.
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'cmtat-cli-'));
  const preload = path.join(dir, 'latest.js');
  fs.writeFileSync(
    preload,
    `require(${JSON.stringify(require.resolve('@stellar/stellar-sdk'))}).rpc.Server.prototype.getLatestLedger = ` +
      `async () => ({ id: 'aa', sequence: 1000, protocolVersion: 29 });\n`,
  );
  const rpc = await stubRpc({ echo: true });
  try {
    const state = path.join(dir, 'index.json');
    const r = await cli(['index', '--token', TOKEN, '-n', 'mainnet', '--rpc-url', rpc.url, '--from-ledger', '900', '--state', state], {}, preload);
    assert.equal(r.code, 2, r.stderr);
    assert.match(r.stderr, /FAIL {2}event scan from ledger 900: key not allowed for .*<redacted>/);
    assert.doesNotMatch(r.stderr, /\n\s+at /);
    assert.ok(rpc.methods.includes('getEvents'), rpc.methods.join(' '));
    // A failure the command catches itself carries its stack under CMTAT_DEBUG
    // too, when it has one: an HTTP 500 does, a JSON-RPC error object does not.
    const failing = await stubRpc();
    try {
      const debug = await cli(
        ['index', '--token', TOKEN, '-n', 'mainnet', '--rpc-url', failing.url, '--from-ledger', '900', '--state', state],
        { CMTAT_DEBUG: '1' },
        preload,
      );
      assert.equal(debug.code, 2);
      assert.match(debug.stderr, /status code 500\n\s*\w*Error.*\n\s+at /);
      assert.doesNotMatch(debug.stderr, /SECRETKEY1234567/);
    } finally {
      await failing.close();
    }
  } finally {
    await rpc.close();
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
