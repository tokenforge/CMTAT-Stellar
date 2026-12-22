// The role-entry keys `roles.ts` derives, and the name mirror they rest on.

import assert from 'node:assert/strict';
import test from 'node:test';

import { Keypair, SorobanDataBuilder, nativeToScVal, scValToNative, xdr } from '@stellar/stellar-sdk';

import { NETWORKS, ROLES } from './config';
import { Ctx } from './rpc';
import { markedData } from './testkit';

import {
  NAMED_ROLES,
  buildRoleKeySet,
  checkRoles,
  describeArchived,
  isRoleKey,
  restoreRoles,
  roleAccountKey,
  roleAdminKey,
  roleCountKey,
  roleMemberKey,
} from './roles';

const TOKEN = 'CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2KM';
const ACCOUNT = Keypair.random().publicKey();

function variantName(k: xdr.LedgerKey): string {
  const key = k.contractData().key();
  return key.vec()![0].sym().toString();
}

test('the four role keys are named for the DataKey variants and are persistent', () => {
  const keys = [
    roleCountKey(TOKEN, 5n),
    roleAdminKey(TOKEN, 5n),
    roleAccountKey(TOKEN, 5n, 0),
    roleMemberKey(TOKEN, ACCOUNT, 5n),
  ];
  assert.deepEqual(keys.map(variantName), ['RoleCount', 'RoleAdmin', 'RoleAccount', 'RoleMember']);
  for (const k of keys) {
    assert.equal(k.contractData().durability().name, 'persistent');
  }
});

test('keys differ by role id and by index', () => {
  const a = roleCountKey(TOKEN, 5n).toXDR('base64');
  assert.notEqual(a, roleCountKey(TOKEN, 10n).toXDR('base64'));
  assert.notEqual(
    roleAccountKey(TOKEN, 5n, 0).toXDR('base64'),
    roleAccountKey(TOKEN, 5n, 1).toXDR('base64'),
  );
});

test('every named role has a distinct name and id', () => {
  assert.equal(NAMED_ROLES.length, 13);
  assert.equal(new Set(NAMED_ROLES.map(([n]) => n)).size, NAMED_ROLES.length);
  assert.equal(new Set(NAMED_ROLES.map(([, id]) => id)).size, NAMED_ROLES.length);
});

// ---------------------------------------------------------------------------
// The reads, against a mocked simulation
// ---------------------------------------------------------------------------

type Outcome =
  | { kind: 'value'; val: unknown; type?: string }
  | { kind: 'restore'; keys: xdr.LedgerKey[] }
  /** Protocol 23: answered as though restored, with `keys` marked for automatic restore. */
  | { kind: 'marked'; val: unknown; type?: string; keys: xdr.LedgerKey[] }
  | { kind: 'error'; message: string };

/** Stands in for `rpc.Server`: `simulateTransaction` dispatched by method and args. */
class FakeServer {
  handler: (method: string, args: unknown[]) => Outcome = () => ({ kind: 'value', val: 0, type: 'u32' });
  calls: string[] = [];
  /** Ledger entries present, by key XDR, with their live-until ledger. */
  entries = new Map<string, number>();

  async getLatestLedger() {
    return { sequence: 1_000 };
  }

  async getLedgerEntries(...keys: xdr.LedgerKey[]) {
    const entries = keys.flatMap((k) => {
      const live = this.entries.get(k.toXDR('base64'));
      return live === undefined
        ? []
        : [{ key: k, liveUntilLedgerSeq: live, val: xdr.LedgerEntryData.contractData(dataEntry(k)) }];
    });
    return { entries, latestLedger: 1_000 };
  }

  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  async simulateTransaction(tx: any) {
    const inv = tx.operations[0].func.invokeContract();
    const method = inv.functionName().toString();
    const args = inv.args().map((a: xdr.ScVal) => scValToNative(a));
    this.calls.push(`${method}(${args.join(',')})`);
    const out = this.handler(method, args);
    if (out.kind === 'error') return { error: out.message };
    if (out.kind === 'restore') {
      const data = new SorobanDataBuilder().setReadOnly(out.keys).build();
      return {
        transactionData: {},
        restorePreamble: { transactionData: new SorobanDataBuilder(data), minResourceFee: '100' },
      };
    }
    const retval = nativeToScVal(out.val, { type: out.type as never });
    if (out.kind === 'marked') return { transactionData: markedData(out.keys), result: { retval } };
    return { transactionData: {}, result: { retval } };
  }
}

function dataEntry(k: xdr.LedgerKey): xdr.ContractDataEntry {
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

const PAUSER = 'pauser';

test('a token with nothing granted simulates cleanly: no keys, nothing archived, no provider', async () => {
  const server = new FakeServer();
  server.handler = (m) =>
    m === 'get_role_member_count'
      ? { kind: 'value', val: 0, type: 'u32' }
      : { kind: 'value', val: null as never, type: undefined };
  const set = await buildRoleKeySet(ctxOf(server), TOKEN);
  assert.equal(set.provider, false);
  assert.equal(set.archived.length, 0);
  assert.equal(set.keys.length, 0);
  assert.equal(set.optional.length, NAMED_ROLES.length);
});

test('members are named from the token reads, and their ledger keys follow', async () => {
  const member = Keypair.random().publicKey();
  const server = new FakeServer();
  server.handler = (m, args) => {
    if (m === 'get_role_member_count') return { kind: 'value', val: args[0] === PAUSER ? 1 : 0, type: 'u32' };
    if (m === 'get_role_member') return { kind: 'value', val: member, type: 'address' };
    return { kind: 'value', val: null as never, type: undefined };
  };
  const set = await buildRoleKeySet(ctxOf(server), TOKEN);
  const id = NAMED_ROLES.find(([n]) => n === PAUSER)![1];
  const keys = set.keys.map((k) => k.key.toXDR('base64'));
  assert.ok(keys.includes(roleAccountKey(TOKEN, id, 0).toXDR('base64')));
  assert.ok(keys.includes(roleMemberKey(TOKEN, member, id).toXDR('base64')));
  assert.equal(set.archived.length, 0);
});

test('a restore preamble names exactly the keys to restore, and the role is reported archived', async () => {
  const named = [roleCountKey(TOKEN, 11n)];
  const server = new FakeServer();
  server.handler = (m, args) =>
    m === 'get_role_member_count' && args[0] === PAUSER
      ? { kind: 'restore', keys: named }
      : { kind: 'value', val: 0, type: 'u32' };
  const set = await buildRoleKeySet(ctxOf(server), TOKEN);
  assert.equal(set.archived.length, 1);
  assert.equal(set.archived[0].what, `get_role_member_count(${PAUSER})`);
  assert.deepEqual(
    set.archived[0].keys.map((k) => k.toXDR('base64')),
    named.map((k) => k.toXDR('base64')),
  );
});

test('RolesManagedByProvider means a provider is attached, not a failure', async () => {
  const server = new FakeServer();
  server.handler = () => ({ kind: 'error', message: 'HostError: Error(Contract, #204)' });
  const set = await buildRoleKeySet(ctxOf(server), TOKEN);
  assert.equal(set.provider, true);
  assert.equal(set.archived.length, 0);
});

test('any other simulation error is a failure and is not relabelled', async () => {
  const server = new FakeServer();
  server.handler = () => ({ kind: 'error', message: 'HostError: Error(Contract, #203)' });
  await assert.rejects(buildRoleKeySet(ctxOf(server), TOKEN), /#203/);
});

test('restoreRoles restores the named keys, re-reads, and ends when every read succeeds', async () => {
  const named = [roleCountKey(TOKEN, 11n)];
  let restored = false;
  const server = new FakeServer();
  server.handler = (m, args) =>
    m === 'get_role_member_count' && args[0] === PAUSER && !restored
      ? { kind: 'restore', keys: named }
      : { kind: 'value', val: 0, type: 'u32' };
  const seen: string[][] = [];
  const r = await restoreRoles(
    ctxOf(server),
    TOKEN,
    async (keys) => {
      seen.push(keys.map((k) => k.toXDR('base64')));
      restored = true;
      return ['hash'];
    },
    undefined,
    () => undefined,
  );
  assert.deepEqual(seen, [named.map((k) => k.toXDR('base64'))]);
  assert.equal(r.restored, 1);
  assert.equal(r.left.length, 0);
});

test('restoreRoles reports what is still archived once its rounds are spent', async () => {
  const server = new FakeServer();
  server.handler = (m, args) =>
    m === 'get_role_member_count' && args[0] === PAUSER
      ? { kind: 'restore', keys: [roleCountKey(TOKEN, 11n)] }
      : { kind: 'value', val: 0, type: 'u32' };
  const r = await restoreRoles(ctxOf(server), TOKEN, async () => ['h'], undefined, () => undefined, 2);
  assert.equal(r.left.length, 1);
});

test('a failing restore propagates; it is never read as a statement about the keys', async () => {
  const server = new FakeServer();
  server.handler = (m, args) =>
    m === 'get_role_member_count' && args[0] === PAUSER
      ? { kind: 'restore', keys: [roleCountKey(TOKEN, 11n)] }
      : { kind: 'value', val: 0, type: 'u32' };
  await assert.rejects(
    restoreRoles(ctxOf(server), TOKEN, async () => { throw new Error('submit rejected'); }, undefined, () => undefined),
    /submit rejected/,
  );
});

test('--extend extends exactly what was restored', async () => {
  const named = [roleCountKey(TOKEN, 11n)];
  let restored = false;
  const server = new FakeServer();
  server.handler = (m, args) =>
    m === 'get_role_member_count' && args[0] === PAUSER && !restored
      ? { kind: 'restore', keys: named }
      : { kind: 'value', val: 0, type: 'u32' };
  let extended: string[] = [];
  await restoreRoles(
    ctxOf(server),
    TOKEN,
    async () => { restored = true; return ['h']; },
    async (keys) => { extended = keys.map((k) => k.toXDR('base64')); return ['e']; },
    () => undefined,
  );
  assert.deepEqual(extended, named.map((k) => k.toXDR('base64')));
});

// ---------------------------------------------------------------------------
// An archived RoleMember, which only `has_role` reads
// ---------------------------------------------------------------------------

test('an archived RoleMember is named by the has_role preamble, restored, and then reads', async () => {
  const member = Keypair.random().publicKey();
  const id = NAMED_ROLES.find(([n]) => n === PAUSER)![1];
  const memberKey = roleMemberKey(TOKEN, member, id);
  const instance = xdr.LedgerKey.contractData(
    new xdr.LedgerKeyContractData({
      contract: memberKey.contractData().contract(),
      key: xdr.ScVal.scvLedgerKeyContractInstance(),
      durability: xdr.ContractDataDurability.persistent(),
    }),
  );
  let restored = false;
  const server = new FakeServer();
  server.handler = (m, args) => {
    if (m === 'get_role_member_count') return { kind: 'value', val: args[0] === PAUSER ? 1 : 0, type: 'u32' };
    if (m === 'get_role_member') return { kind: 'value', val: member, type: 'address' };
    if (m === 'has_role') {
      return restored
        ? { kind: 'value', val: 0, type: 'u32' }
        : { kind: 'restore', keys: [memberKey, instance] };
    }
    return { kind: 'value', val: null as never, type: undefined };
  };

  const before = await buildRoleKeySet(ctxOf(server), TOKEN);
  assert.equal(before.archived.length, 1);
  assert.match(before.archived[0].what, /^has_role\(/);
  assert.ok(before.archived[0].keys.some((k) => k.toXDR('base64') === memberKey.toXDR('base64')));
  // Not proven: no successful read stands behind the RoleMember key.
  assert.ok(!before.keys.some((k) => k.key.toXDR('base64') === memberKey.toXDR('base64')));

  let extended: xdr.LedgerKey[] = [];
  const r = await restoreRoles(
    ctxOf(server),
    TOKEN,
    async () => {
      restored = true;
      return ['h'];
    },
    async (keys) => {
      extended = keys;
      return ['e'];
    },
    () => undefined,
  );
  assert.equal(r.left.length, 0);
  // `--extend` touches only the role entry, never the instance the preamble also named.
  assert.deepEqual(extended.map((k) => k.toXDR('base64')), [memberKey.toXDR('base64')]);

  const after = await buildRoleKeySet(ctxOf(server), TOKEN);
  assert.equal(after.archived.length, 0);
  assert.ok(after.keys.some((k) => k.key.toXDR('base64') === memberKey.toXDR('base64')));
});

test('isRoleKey accepts the four role variants of this token and nothing else', () => {
  const account = Keypair.random().publicKey();
  for (const k of [
    roleCountKey(TOKEN, 5n),
    roleAdminKey(TOKEN, 5n),
    roleAccountKey(TOKEN, 5n, 0),
    roleMemberKey(TOKEN, account, 5n),
  ]) {
    assert.equal(isRoleKey(TOKEN, k), true);
  }
  assert.equal(isRoleKey('C' + 'B'.repeat(55), roleCountKey(TOKEN, 5n)), false);
  assert.equal(
    isRoleKey(
      TOKEN,
      xdr.LedgerKey.contractData(
        new xdr.LedgerKeyContractData({
          contract: roleCountKey(TOKEN, 5n).contractData().contract(),
          key: xdr.ScVal.scvLedgerKeyContractInstance(),
          durability: xdr.ContractDataDurability.persistent(),
        }),
      ),
    ),
    false,
  );
});

test('restoreRoles restores a role entry past its TTL that every simulation still reads', async () => {
  const member = Keypair.random().publicKey();
  const server = new FakeServer();
  server.handler = (m, args) => {
    if (m === 'get_role_member_count') return { kind: 'value', val: args[0] === PAUSER ? 1 : 0, type: 'u32' };
    if (m === 'get_role_member') return { kind: 'value', val: member, type: 'address' };
    if (m === 'has_role') return { kind: 'value', val: 0, type: 'u32' };
    return { kind: 'value', val: null as never, type: undefined };
  };
  const set = await buildRoleKeySet(ctxOf(server), TOKEN);
  assert.equal(set.archived.length, 0);
  assert.ok(set.keys.length > 0);
  // Every proven key live, but one lapsed: present, its TTL at 0, as the testnet probe reads.
  for (const k of set.keys) server.entries.set(k.key.toXDR('base64'), 1_000_000);
  const lapsed = set.keys[0].key.toXDR('base64');
  server.entries.set(lapsed, 0);

  const seen: string[] = [];
  const r = await restoreRoles(
    ctxOf(server),
    TOKEN,
    async (keys) => {
      for (const k of keys) {
        seen.push(k.toXDR('base64'));
        server.entries.set(k.toXDR('base64'), 1_000_000);
      }
      return ['h'];
    },
    undefined,
    () => undefined,
  );
  assert.deepEqual(seen, [lapsed]);
  assert.equal(r.restored, 1);
  assert.deepEqual(r.left, []);
});

test('restoreRoles restores a role entry evicted from the ledger, found only because a read marks it', async () => {
  const member = Keypair.random().publicKey();
  const key = roleMemberKey(TOKEN, member, ROLES.PAUSER);
  const server = new FakeServer();
  server.handler = (m, args) => {
    if (m === 'get_role_member_count') return { kind: 'value', val: args[0] === PAUSER ? 1 : 0, type: 'u32' };
    if (m === 'get_role_member') return { kind: 'value', val: member, type: 'address' };
    if (m === 'has_role') {
      // Not in the ledger entries at all, so no TTL reveals it.
      return server.entries.has(key.toXDR('base64'))
        ? { kind: 'value', val: 0, type: 'u32' }
        : { kind: 'marked', val: 0, type: 'u32', keys: [key] };
    }
    return { kind: 'value', val: null as never, type: undefined };
  };
  const seen: string[] = [];
  let extended: string[] = [];
  const r = await restoreRoles(
    ctxOf(server),
    TOKEN,
    async (keys) => {
      for (const k of keys) {
        seen.push(k.toXDR('base64'));
        server.entries.set(k.toXDR('base64'), 1_000_000);
      }
      return ['h'];
    },
    async (keys) => {
      extended = keys.map((k) => k.toXDR('base64'));
      return ['e'];
    },
    () => undefined,
  );
  assert.deepEqual(seen, [key.toXDR('base64')]);
  assert.equal(r.restored, 1);
  assert.deepEqual(r.left, []);
  assert.deepEqual(extended, [key.toXDR('base64')]);
});

test('restoreRoles leaves an entry a read still marks after its restore, and does not extend it', async () => {
  const member = Keypair.random().publicKey();
  const key = roleMemberKey(TOKEN, member, ROLES.PAUSER);
  const server = new FakeServer();
  server.handler = (m, args) => {
    if (m === 'get_role_member_count') return { kind: 'value', val: args[0] === PAUSER ? 1 : 0, type: 'u32' };
    if (m === 'get_role_member') return { kind: 'value', val: member, type: 'address' };
    if (m === 'has_role') return { kind: 'marked', val: 0, type: 'u32', keys: [key] };
    return { kind: 'value', val: null as never, type: undefined };
  };
  let extended: xdr.LedgerKey[] | undefined;
  const r = await restoreRoles(
    ctxOf(server),
    TOKEN,
    async () => ['h'],
    async (keys) => {
      extended = keys;
      return ['e'];
    },
    () => undefined,
  );
  assert.equal(r.restored, 1);
  assert.equal(extended?.some((k) => k.toXDR('base64') === key.toXDR('base64')) ?? false, false);
  assert.ok(r.left.some((l) => l.what === `has_role(${member}, ${PAUSER})`));
});

test('a RoleCount with members is a proven key, and one with none is optional', async () => {
  const member = Keypair.random().publicKey();
  const server = new FakeServer();
  server.handler = (m, args) => {
    if (m === 'get_role_member_count') return { kind: 'value', val: args[0] === PAUSER ? 1 : 0, type: 'u32' };
    if (m === 'get_role_member') return { kind: 'value', val: member, type: 'address' };
    if (m === 'has_role') return { kind: 'value', val: 0, type: 'u32' };
    return { kind: 'value', val: null as never, type: undefined };
  };
  const set = await buildRoleKeySet(ctxOf(server), TOKEN);
  const count = roleCountKey(TOKEN, ROLES.PAUSER).toXDR('base64');
  assert.ok(set.keys.some((k) => k.key.toXDR('base64') === count));
  assert.ok(!set.optional.some((k) => k.key.toXDR('base64') === count));
  assert.ok(set.optional.length > 0, 'a role with no member keeps an optional count');
});

test('describeArchived names the keys, and lists each marked entry once, leaving out those already past TTL', () => {
  const a = roleMemberKey(TOKEN, ACCOUNT, ROLES.PAUSER);
  const b = roleCountKey(TOKEN, ROLES.PAUSER);
  const c = roleAdminKey(TOKEN, ROLES.PAUSER);
  const lines = describeArchived(
    {
      archived: [{ what: 'get_role_admin(pauser)', keys: [c] }],
      marked: [
        { what: 'has_role(x, pauser)', keys: [a, b] },
        { what: 'get_role_member_count(pauser)', keys: [b] },
      ],
    },
    [{ tier: 'role', label: 'RoleMember', key: a }],
  );
  assert.deepEqual(lines, [
    'get_role_admin(pauser) needs 1 key(s) restored: CAAA…D2KM RoleAdmin(pauser)',
    '1 entry the reads touch is archived, marked for automatic restore: CAAA…D2KM RoleCount(pauser)',
  ]);
  assert.deepEqual(describeArchived({ archived: [], marked: [{ what: 'x', keys: [a] }] }, [{ tier: 'role', label: '', key: a }]), []);
});

test('restoreRoles leaves an entry still past its TTL after its restore, without restoring it twice', async () => {
  const member = Keypair.random().publicKey();
  const server = new FakeServer();
  server.handler = (m, args) => {
    if (m === 'get_role_member_count') return { kind: 'value', val: args[0] === PAUSER ? 1 : 0, type: 'u32' };
    if (m === 'get_role_member') return { kind: 'value', val: member, type: 'address' };
    if (m === 'has_role') return { kind: 'value', val: 0, type: 'u32' };
    return { kind: 'value', val: null as never, type: undefined };
  };
  const set = await buildRoleKeySet(ctxOf(server), TOKEN);
  for (const k of set.keys) server.entries.set(k.key.toXDR('base64'), 1_000_000);
  server.entries.set(set.keys[0].key.toXDR('base64'), 0);
  let calls = 0;
  let extended: xdr.LedgerKey[] | undefined;
  const r = await restoreRoles(
    ctxOf(server),
    TOKEN,
    async () => {
      calls += 1;
      return ['h'];
    },
    async (keys) => {
      extended = keys;
      return ['e'];
    },
    () => undefined,
  );
  assert.equal(calls, 1);
  // An extend on a key still past its TTL would be accepted and do nothing.
  assert.equal(extended, undefined);
  assert.equal(r.left.length, 1);
  assert.match(r.left[0].what, / past its TTL$/);
});

// ---------------------------------------------------------------------------
// checkRoles: what `status` and `refresh` report and exit with
// ---------------------------------------------------------------------------

/** One pauser, `member`, with `has_role` answered by `hasRole`, every key it names live until `live`. */
function onePauser(member: string, hasRole: () => Outcome, live = 1_000_000): FakeServer {
  const server = new FakeServer();
  server.handler = (m, args) => {
    if (m === 'get_role_member_count') return { kind: 'value', val: args[0] === PAUSER ? 1 : 0, type: 'u32' };
    if (m === 'get_role_member') return { kind: 'value', val: member, type: 'address' };
    if (m === 'has_role') return hasRole();
    return { kind: 'value', val: null as never, type: undefined };
  };
  for (const k of [
    roleCountKey(TOKEN, ROLES.PAUSER),
    roleAccountKey(TOKEN, ROLES.PAUSER, 0),
    roleMemberKey(TOKEN, member, ROLES.PAUSER),
  ]) {
    server.entries.set(k.toXDR('base64'), live);
  }
  return server;
}

const ok = (): Outcome => ({ kind: 'value', val: 0, type: 'u32' });

test('checkRoles: live entries exit 0 and report nothing archived', async () => {
  const r = await checkRoles(ctxOf(onePauser(ACCOUNT, ok)), TOKEN, 1_000, 100);
  assert.equal(r.code, 0);
  assert.equal(r.keys.length, 3);
  assert.deepEqual(r.archived, []);
});

test('checkRoles: an entry a read marks for automatic restore is reported by account and role, exit 1', async () => {
  const key = roleMemberKey(TOKEN, ACCOUNT, ROLES.PAUSER);
  const r = await checkRoles(ctxOf(onePauser(ACCOUNT, () => ({ kind: 'marked', val: 0, type: 'u32', keys: [key] }))), TOKEN, 1_000, 100);
  assert.equal(r.code, 1);
  assert.equal(r.archived.length, 1);
  assert.ok(r.archived[0].includes(`RoleMember(${ACCOUNT.slice(0, 4)}…${ACCOUNT.slice(-4)}, pauser)`), r.archived[0]);
});

test('checkRoles: an entry past its TTL exits 1 and is reported once, from its TTL', async () => {
  const r = await checkRoles(ctxOf(onePauser(ACCOUNT, ok, 500)), TOKEN, 1_000, 100);
  assert.equal(r.code, 1);
  assert.equal(r.part.expired.length, 3);
  assert.deepEqual(r.archived, []);
});

test('checkRoles: a read refused for a restore exits 1', async () => {
  const key = roleMemberKey(TOKEN, ACCOUNT, ROLES.PAUSER);
  const r = await checkRoles(ctxOf(onePauser(ACCOUNT, () => ({ kind: 'restore', keys: [key] }))), TOKEN, 1_000, 100);
  assert.equal(r.code, 1);
  assert.match(r.archived[0], /^has_role\(.*, pauser\) needs 1 key\(s\) restored: /);
});

test('checkRoles: with a role provider there is nothing to maintain, exit 0', async () => {
  const server = new FakeServer();
  server.handler = () => ({ kind: 'error', message: 'HostError: Error(Contract, #204)' });
  const r = await checkRoles(ctxOf(server), TOKEN, 1_000, 100);
  assert.equal(r.provider, true);
  assert.equal(r.code, 0);
});
