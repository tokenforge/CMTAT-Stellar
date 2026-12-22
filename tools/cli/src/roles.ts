// The token's built-in role entries, as refresh obligations.
//
// Grants are persistent entries with the balance lifetime (`ttl.rs`). An entry
// is extended only when a transaction reads or writes it, so a role used daily
// still has its `RoleCount` and `RoleAccount` entries archive after ~120 days,
// and a dormant `pauser` or `enforcer` grant archives whole. Both are
// recoverable by a restore, which costs a transaction before the call that
// needed them: a revocation of a compromised operator, or an emergency `pause`.
// `refresh` keeps them alive, `status` reports any archived role entry, and
// `restore --roles` brings archived ones back.
//
// # How archived entries are found: the simulation and the TTL
//
// The token's own reads name the members. An RPC that answers a read touching
// an archived entry with a `restorePreamble` names exactly the keys to restore
// (`rpc.ts` `read`, which throws `RestoreNeededError` carrying them). From
// Protocol 23 it answers as though the entry were restored instead, so the
// reads succeed, name every member, and the archived ones are found from their
// TTL (`trackedRoleKeys`). So this module guesses nothing:
//
// - `get_role_member_count(name)`, then `get_role_member(name, i)` for each
//   `i < count`, name the accounts, and so their `RoleMember(account, id)` keys;
//   `get_role_admin(name)` says whether a `RoleAdmin` entry exists.
// - `has_role(account, name)` for each member reads `RoleMember(account, id)`
//   through `member_index`, so an archived grant is named by its own read.
//   `RoleMember` is read by no other call here.
// - A key never written simulates fine (count 0, `None`). An archived key
//   is named by a preamble, or read and found from its TTL, and marked for
//   automatic restore by the read. Only a key behind a successful simulated read is
//   "proven" (`keys`). `RoleCount` is proven when the count is above zero,
//   since a member was granted through it; at zero it is optional, kept only
//   if `getLedgerEntries` returns it, since a count never granted was never
//   written.
// - `RolesManagedByProvider` (204) from these reads means a provider is attached
//   and there are no built-in grants: nothing to maintain.
// - Any other failure, transport or contract, propagates. It is never read as a
//   statement about the entries.
//
// Keys are by role *id* (`DataKey` in `storage.rs`), named here from
// `ROLE_NAMES` and `ROLES`. A role the build does not accept reads as count 0.

import { Address, nativeToScVal, xdr } from '@stellar/stellar-sdk';

import { ERRORS, ROLES, ROLE_NAMES } from './config';
import { Partition, TrackedKey, contractData, isExpired, partitionKeys, readEntries, variant } from './ledger';
import { Ctx, RestoreNeededError, keyName, readMarked } from './rpc';

/** `[name, id]` for every role the token can grant by name, from the two mirrors. */
export const NAMED_ROLES: Array<[string, bigint]> = (
  Object.keys(ROLE_NAMES) as Array<keyof typeof ROLE_NAMES>
).map((k) => [ROLE_NAMES[k], ROLES[k]]);

const u64 = (id: bigint) => nativeToScVal(id, { type: 'u64' });
const u32 = (i: number) => nativeToScVal(i, { type: 'u32' });

export const roleCountKey = (token: string, id: bigint) =>
  contractData(token, variant('RoleCount', u64(id)));
export const roleAdminKey = (token: string, id: bigint) =>
  contractData(token, variant('RoleAdmin', u64(id)));
export const roleAccountKey = (token: string, id: bigint, i: number) =>
  contractData(token, variant('RoleAccount', u64(id), u32(i)));
export const roleMemberKey = (token: string, account: string, id: bigint) =>
  contractData(token, variant('RoleMember', new Address(account).toScVal(), u64(id)));

export interface ArchivedRead {
  /** The token read that needed a restore, e.g. `get_role_member_count(pauser)`. */
  what: string;
  /** Exactly the ledger keys the network named. */
  keys: xdr.LedgerKey[];
}

export interface RoleKeySet {
  /** A role provider is attached, so there are no built-in role entries. */
  provider: boolean;
  /** Entries the reads proved exist, whose TTL is worth reporting and extending. */
  keys: TrackedKey[];
  /** Entries that may exist: absent after successful reads means never written. */
  optional: TrackedKey[];
  /** Reads that needed a restore first. Reads behind them are not followed. */
  archived: ArchivedRead[];
  /**
   * Reads the network answered as though restored, with the entries it marks
   * for automatic restore (`rpc.ts` `archivedKeys`). If eviction removes an
   * entry from what `getLedgerEntries` returns, which has not been observed
   * (runbook appendix, the archival probe), only these marks name it.
   */
  marked: ArchivedRead[];
}

const asRestore = (err: unknown): RestoreNeededError | undefined =>
  err instanceof RestoreNeededError ? err : undefined;

/** `RolesManagedByProvider`; the simulation error text carries `Error(Contract, #<code>)`. */
const isProviderRefusal = (err: unknown): boolean =>
  err instanceof Error &&
  err.message.includes(`Error(Contract, #${ERRORS.TOKEN_ROLES_MANAGED_BY_PROVIDER})`);

const sym = (name: string) => nativeToScVal(name, { type: 'symbol' });

export async function buildRoleKeySet(ctx: Ctx, token: string): Promise<RoleKeySet> {
  const out: RoleKeySet = { provider: false, keys: [], optional: [], archived: [], marked: [] };
  const read = async <T>(c: Ctx, contract: string, method: string, args: xdr.ScVal[], what: string): Promise<T> => {
    const { value, archived } = await readMarked<T>(c, contract, method, args);
    if (archived.length > 0) out.marked.push({ what, keys: archived });
    return value;
  };
  for (const [name, id] of NAMED_ROLES) {
    let count: number;
    try {
      count = Number(await read<number>(ctx, token, 'get_role_member_count', [sym(name)], `get_role_member_count(${name})`));
    } catch (err) {
      if (isProviderRefusal(err)) return { ...out, provider: true };
      const r = asRestore(err);
      if (!r) throw err;
      out.archived.push({ what: `get_role_member_count(${name})`, keys: r.keys });
      continue;
    }
    (count > 0 ? out.keys : out.optional).push({ tier: 'role', label: `RoleCount(${name})`, key: roleCountKey(token, id) });

    for (let i = 0; i < count; i++) {
      let account: string;
      try {
        account = await read<string>(ctx, token, 'get_role_member', [sym(name), u32(i)], `get_role_member(${name}, ${i})`);
      } catch (err) {
        const r = asRestore(err);
        if (!r) throw err;
        out.archived.push({ what: `get_role_member(${name}, ${i})`, keys: r.keys });
        continue;
      }
      out.keys.push({ tier: 'role', label: `RoleAccount(${name}, ${i})`, key: roleAccountKey(token, id, i) });
      // `has_role` is the read that touches `RoleMember`.
      try {
        await read(ctx, token, 'has_role', [new Address(account).toScVal(), sym(name)], `has_role(${account}, ${name})`);
      } catch (err) {
        const r = asRestore(err);
        if (!r) throw err;
        out.archived.push({ what: `has_role(${account}, ${name})`, keys: r.keys });
        continue;
      }
      out.keys.push({
        tier: 'role',
        label: `RoleMember(${account}, ${name})`,
        key: roleMemberKey(token, account, id),
      });
    }

    try {
      const admin = await read<string | null>(ctx, token, 'get_role_admin', [sym(name)], `get_role_admin(${name})`);
      if (admin) {
        out.keys.push({ tier: 'role', label: `RoleAdmin(${name})`, key: roleAdminKey(token, id) });
      }
    } catch (err) {
      const r = asRestore(err);
      if (!r) throw err;
      out.archived.push({ what: `get_role_admin(${name})`, keys: r.keys });
    }
  }
  return out;
}

/**
 * The tracked keys with a TTL to report: the proven ones, plus an optional one
 * that `getLedgerEntries` returns. An optional key that reads absent after
 * successful reads was never written.
 */
export async function trackedRoleKeys(
  ctx: Ctx,
  set: RoleKeySet,
): Promise<{ keys: TrackedKey[]; states: Awaited<ReturnType<typeof readEntries>> }> {
  const optStates = await readEntries(ctx, set.optional.map((k) => k.key));
  const keys = [...set.keys, ...set.optional.filter((_, i) => optStates[i].present)];
  const states = await readEntries(ctx, keys.map((k) => k.key));
  return { keys, states };
}

const ROLE_VARIANTS = ['RoleMember', 'RoleCount', 'RoleAccount', 'RoleAdmin'];

function variantOf(key: xdr.LedgerKey): string | undefined {
  if (key.switch().name !== 'contractData') return undefined;
  const k = key.contractData().key();
  if (k.switch().name !== 'scvVec') return undefined;
  const first = k.vec()?.[0];
  return first && first.switch().name === 'scvSymbol' ? first.sym().toString() : undefined;
}

/** Whether `key` is one of this token's four role entries. */
export function isRoleKey(token: string, key: xdr.LedgerKey): boolean {
  if (key.switch().name !== 'contractData') return false;
  if (Address.fromScAddress(key.contractData().contract()).toString() !== token) return false;
  return ROLE_VARIANTS.includes(variantOf(key) ?? '');
}

/**
 * Human-readable lines for what needs a restore: each read refused for one,
 * naming its keys, then one line for the entries the reads mark for automatic
 * restore, each named once, leaving out those `expired` already reports from
 * their TTL.
 */
export function describeArchived(
  set: { archived: ArchivedRead[]; marked: ArchivedRead[] },
  expired: TrackedKey[] = [],
): string[] {
  const lines = set.archived.map((a) => `${a.what} needs ${a.keys.length} key(s) restored: ${a.keys.map(keyName).join(', ')}`);
  const shown = new Set(expired.map((k) => k.key.toXDR('base64')));
  const marked = new Map<string, xdr.LedgerKey>();
  for (const a of set.marked) for (const k of a.keys) if (!shown.has(k.toXDR('base64'))) marked.set(k.toXDR('base64'), k);
  if (marked.size > 0) {
    lines.push(
      `${marked.size} entr${marked.size === 1 ? 'y the reads touch is' : 'ies the reads touch are'} archived, ` +
        `marked for automatic restore: ${[...marked.values()].map(keyName).join(', ')}`,
    );
  }
  return lines;
}

export interface RoleCheck {
  /** 0 healthy; 1 an entry archived or past its TTL. */
  code: number;
  /** A role provider is attached: no built-in role entries. */
  provider: boolean;
  /** The tracked keys, grouped by what a refresh does with them. */
  keys: TrackedKey[];
  part: Partition;
  /** {@link describeArchived}'s lines for this set. */
  archived: string[];
}

/**
 * Read the role entries and classify them, for `status` and `refresh` to
 * print: an entry is bad if a read needs it restored, marks it for automatic
 * restore, or the ledger shows it past its TTL. Extends nothing.
 */
export async function checkRoles(ctx: Ctx, token: string, now: number, thresholdLedgers: number): Promise<RoleCheck> {
  const set = await buildRoleKeySet(ctx, token);
  if (set.provider) {
    return { code: 0, provider: true, keys: [], part: partitionKeys([], [], now, thresholdLedgers), archived: [] };
  }
  const { keys, states } = await trackedRoleKeys(ctx, set);
  const part = partitionKeys(keys, states, now, thresholdLedgers);
  const archived = describeArchived(set, part.expired);
  const code = archived.length > 0 || part.expired.length > 0 ? 1 : 0;
  return { code, provider: false, keys, part, archived };
}

/**
 * Restore what the simulations name, by a preamble or by marking it for
 * automatic restore, and every tracked role entry the ledger shows past its TTL, re-read, and repeat until nothing is left or `maxRounds`
 * is spent (a restored count reveals members that may themselves be archived,
 * one more round per level). The second kind covers what `status` reports from
 * the TTL whether or not a simulation names it. `restore` and
 * `extend` are the caller's: a failure in either throws out of here, so a
 * submit error is a failure, not a statement about the keys. `left` holds the
 * reads still needing a restore and the entries still past their TTL.
 */
export async function restoreRoles(
  ctx: Ctx,
  token: string,
  restore: (keys: xdr.LedgerKey[]) => Promise<string[]>,
  extend: ((keys: xdr.LedgerKey[]) => Promise<string[]>) | undefined,
  log: (line: string) => void,
  maxRounds = 5,
): Promise<{ restored: number; left: ArchivedRead[]; provider: boolean }> {
  let restored = 0;
  const done = new Map<string, xdr.LedgerKey>();
  const pastTtl = async (s: RoleKeySet): Promise<TrackedKey[]> => {
    if (s.provider) return [];
    const { keys, states } = await trackedRoleKeys(ctx, s);
    const now = (await ctx.server.getLatestLedger()).sequence;
    return keys.filter((k, i) => states[i].present && isExpired(states[i], now));
  };
  let set = await buildRoleKeySet(ctx, token);
  let expired = await pastTtl(set);
  const pending = (s: RoleKeySet, exp: TrackedKey[]) => s.archived.length > 0 || s.marked.length > 0 || exp.length > 0;
  for (let round = 1; round <= maxRounds && pending(set, expired) && !set.provider; round++) {
    const keys = new Map<string, xdr.LedgerKey>();
    for (const a of [...set.archived, ...set.marked]) for (const k of a.keys) keys.set(k.toXDR('base64'), k);
    for (const k of expired) keys.set(k.key.toXDR('base64'), k.key);
    for (const x of done.keys()) keys.delete(x);
    if (keys.size === 0) break;
    const list = [...keys.values()];
    const hashes = await restore(list);
    const sent = (k: xdr.LedgerKey) => keys.has(k.toXDR('base64'));
    for (const a of [...set.archived, ...set.marked]) {
      const named = a.keys.filter(sent);
      if (named.length > 0) log(`  ok     ${a.what}: ${named.map(keyName).join(', ')}`);
    }
    for (const k of expired) if (sent(k.key)) log(`  ok     ${k.label}: past its TTL`);
    log(`  ok     ${list.length} key(s) restored  ${hashes.join(' ')}`);
    restored += list.length;
    for (const [x, k] of keys) done.set(x, k);
    set = await buildRoleKeySet(ctx, token);
    expired = await pastTtl(set);
  }
  // Only the role entries: a restore list may also name the instance or code,
  // which ride entry points and are not this module's to extend. And not one
  // still past its TTL or still archived: an extend there is accepted and does
  // nothing.
  const lapsedNow = new Set([
    ...expired.map((k) => k.key.toXDR('base64')),
    ...[...set.archived, ...set.marked].flatMap((a) => a.keys.map((k) => k.toXDR('base64'))),
  ]);
  const roleKeys = [...done.entries()]
    .filter(([x, k]) => isRoleKey(token, k) && !lapsedNow.has(x))
    .map(([, k]) => k);
  if (extend && roleKeys.length > 0) {
    const hs = await extend(roleKeys);
    log(`  ok     ${roleKeys.length} role key(s) extended to 120 days  ${hs.join(' ')}`);
  }
  const lapsed = expired.map((k) => ({ what: `${k.label} past its TTL`, keys: [k.key] }));
  return { restored, left: [...set.archived, ...set.marked, ...lapsed], provider: set.provider };
}
