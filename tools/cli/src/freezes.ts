// The token's freeze entries, as refresh obligations (criterion 21).
//
// `AddressFrozen(A)` and `FrozenTokens(A)` are persistent entries with the
// balance lifetime (`ttl.rs`), extended only when a successful transaction
// reads or writes them. Every transaction of a frozen address fails, discarding
// any extension, so a long address freeze archives 90-120 days after the issuer
// last wrote it, unless someone submits an `is_frozen` call. A partial freeze is extended by its holder's own successful
// transfers and by any transfer to it, which a dormant holder never makes. On-
// chain an archived freeze still holds, since an entry is restored before it is
// read; criterion 21 asks that any person be able to determine it, and an
// archived entry is readable only by simulating a call that reads it, which
// the RPC answers as though the entry were restored. `refresh` keeps them
// alive, so that a read by ledger key answers too.
//
// # Which accounts
//
// Nothing on-chain lists the frozen addresses, so the index provides them, two
// ways:
//
// - **The freeze record** (`TokenIndex.freezeAccounts`): every account a freeze
//   event (`address_frozen`, `tokens_frozen`, `tokens_unfrozen`) has named, with
//   the state the last such event implies. For these the token's own reads are
//   the authority: `is_frozen` and `get_frozen_tokens` are simulated, and a read
//   that would touch an archived entry is named by a preamble, or answered as
//   though restored and found from its TTL, as for the role entries
//   (`roles.ts`). A read that answers otherwise than the record is an alarm:
//   an event the index has not scanned yet, or one it lost; on a record kept
//   from the token's deployment, a freeze with no event at all is one too.
//   Every write of a freeze emits its event with the new state, and the record
//   keeps each kind's latest (`observeFreeze`), so the comparison is exact both
//   ways. An event the index could not decode is reported, not compared, and
//   one whose account it could not decode is reported by its ledger.
// - **The holders** (`TokenIndex.accounts`), which cover an index without a
//   freeze record: their two keys are read directly, in batches, and an entry
//   that exists is tracked. This cannot tell a freeze whose entry the network
//   no longer returns from no freeze, so it narrows the gap rather than closing
//   it.
//
// An address frozen before the index's coverage began, and never a holder
// since, is in neither. The coverage is printed with every check.
//
// The token removes `AddressFrozen` at `false` and `FrozenTokens` at 0, so an
// entry exists exactly when `is_frozen` answers `true` or `get_frozen_tokens`
// more than 0. `get_frozen_tokens` is Standard's; on Light it is not exported,
// and only `AddressFrozen` is tracked.

import { Address, xdr } from '@stellar/stellar-sdk';

import { isMissingFunction } from './contracts';
import { TrackedKey, contractData, isExpired, partitionKeys, readEntries, variant } from './ledger';
import { ArchivedRead, describeArchived } from './roles';
import { Ctx, RestoreNeededError, keyName, readMarked } from './rpc';
import { short } from './snapshot';
import { FreezeRecord, TokenIndex, accountsOf } from './state';

export const addressFrozenKey = (token: string, account: string): xdr.LedgerKey =>
  contractData(token, variant('AddressFrozen', new Address(account).toScVal()));
export const frozenTokensKey = (token: string, account: string): xdr.LedgerKey =>
  contractData(token, variant('FrozenTokens', new Address(account).toScVal()));

export interface FreezeKeySet {
  /** Entries the reads proved exist, whose TTL is worth reporting and extending. */
  keys: TrackedKey[];
  /** Reads that needed a restore first. */
  archived: ArchivedRead[];
  /**
   * Reads the network answered as though restored, with the entries it marks
   * for automatic restore (`rpc.ts` `archivedKeys`). If eviction removes an
   * entry from what `getLedgerEntries` returns, which has not been observed
   * (runbook appendix, the archival probe), only these marks name it.
   */
  marked: ArchivedRead[];
  /** Where the token's answer and the index's record differ, one line each. */
  disagree: string[];
  /** Freeze events the index could not decode, one line each; not compared. */
  unread: string[];
}

const asRestore = (err: unknown): RestoreNeededError | undefined =>
  err instanceof RestoreNeededError ? err : undefined;

const frozenKey = (token: string, a: string): TrackedKey => ({
  tier: 'freeze',
  label: `AddressFrozen(${short(a)})`,
  key: addressFrozenKey(token, a),
});
const tokensKey = (token: string, a: string): TrackedKey => ({
  tier: 'freeze',
  label: `FrozenTokens(${short(a)})`,
  key: frozenTokensKey(token, a),
});

export async function buildFreezeKeySet(
  ctx: Ctx,
  token: string,
  recorded: Record<string, FreezeRecord>,
  holders: string[],
  complete = false,
): Promise<FreezeKeySet> {
  const out: FreezeKeySet = { keys: [], archived: [], marked: [], disagree: [], unread: [] };
  const readOne = async <T>(method: string, account: string, arg: xdr.ScVal[]): Promise<T | undefined> => {
    try {
      const { value, archived } = await readMarked<T>(ctx, token, method, arg);
      if (archived.length > 0) out.marked.push({ what: `${method}(${account})`, keys: archived });
      return value;
    } catch (err) {
      const r = asRestore(err);
      if (!r) throw err;
      out.archived.push({ what: `${method}(${account})`, keys: r.keys });
      return undefined;
    }
  };
  // Cleared on the first read that finds `get_frozen_tokens` missing: the
  // token is Light, and no account has a `FrozenTokens` entry. `answered` is
  // set once a read finds it present.
  let partial = true;
  let answered = false;
  for (const account of Object.keys(recorded).sort()) {
    const rec = recorded[account];
    const arg = [new Address(account).toScVal()];
    const at = (ledger: number | undefined) => (ledger === undefined ? `at or before ledger ${rec.ledger}` : `at ledger ${ledger}`);
    if (rec.unreadFrozenAt !== undefined) {
      out.unread.push(`the index could not decode the address_frozen event for ${account} at ledger ${rec.unreadFrozenAt}`);
    }
    if (rec.unreadTokensAt !== undefined) {
      out.unread.push(`the index could not decode the freeze event for ${account}'s frozen amount at ledger ${rec.unreadTokensAt}`);
    }

    const frozen = await readOne<boolean>('is_frozen', account, arg);
    if (frozen === true) out.keys.push(frozenKey(token, account));
    if (frozen !== undefined && rec.unreadFrozenAt === undefined) {
      const expected = rec.frozen ?? (complete ? false : undefined);
      if (expected !== undefined && frozen !== expected) {
        out.disagree.push(
          rec.frozen === undefined
            ? `is_frozen(${account}) is true; no address_frozen event in the index sets it`
            : `is_frozen(${account}) is ${frozen}; its address_frozen event ${at(rec.frozenAt)} set ${rec.frozen}`,
        );
      }
    }

    if (!partial) continue;
    let amount: bigint | undefined;
    try {
      const v = await readOne<bigint | number>('get_frozen_tokens', account, arg);
      amount = v === undefined ? undefined : BigInt(v);
      answered = true;
    } catch (err) {
      if (!isMissingFunction(err)) throw err;
      partial = false;
      continue;
    }
    if (amount !== undefined && amount > 0n) out.keys.push(tokensKey(token, account));
    if (amount !== undefined && rec.unreadTokensAt === undefined) {
      const expected = rec.frozenTokens !== undefined ? BigInt(rec.frozenTokens) : complete ? 0n : undefined;
      if (expected !== undefined && amount !== expected) {
        out.disagree.push(
          rec.frozenTokens === undefined
            ? `get_frozen_tokens(${account}) is ${amount}; no freeze event in the index sets an amount`
            : `get_frozen_tokens(${account}) is ${amount}; its freeze event ${at(rec.frozenTokensAt)} left ${rec.frozenTokens}`,
        );
      }
    }
  }

  const others = holders.filter((a) => !(a in recorded));
  // No recorded account settled the variant: ask once, so that the holder path
  // on Light reads no `FrozenTokens` key. A read that needs a restore leaves it
  // unsettled, and the keys are read; an absent one costs nothing.
  if (partial && !answered && others.length > 0) {
    try {
      await readMarked(ctx, token, 'get_frozen_tokens', [new Address(others[0]).toScVal()]);
    } catch (err) {
      if (isMissingFunction(err)) partial = false;
      else if (!asRestore(err)) throw err;
    }
  }
  const candidates = others.flatMap((a) => [
    { a, name: 'AddressFrozen', k: frozenKey(token, a) },
    ...(partial ? [{ a, name: 'FrozenTokens', k: tokensKey(token, a) }] : []),
  ]);
  const states = await readEntries(ctx, candidates.map((c) => c.k.key));
  candidates.forEach(({ a, name, k }, i) => {
    if (!states[i].present) return;
    out.keys.push(k);
    // A record kept from the deployment names every account a freeze event
    // named, so an entry for any other account is a freeze it never saw.
    if (complete) out.disagree.push(`${name} exists for ${a}; no freeze event in the index names it`);
  });
  return out;
}

/**
 * How much of the freeze state an index covers: `complete` when its freeze
 * record runs from the token's deployment, `partial` when it records freeze
 * events but began after the deployment, so a freeze set earlier is in none of
 * them, and `none` when it records no freeze events or has scanned nothing.
 */
export function freezeCoverage(index: TokenIndex): 'complete' | 'partial' | 'none' {
  if (index.scannedThroughLedger <= index.scannedFromLedger || !index.freezeAccounts) return 'none';
  // Both, not the event alone: a rebuild that fails part-way has seen the
  // `constructed` event, but only a finished scan moves `scannedFromLedger`
  // back (`scanEvents`), so the ledgers between were never scanned.
  return index.deployedAtLedger !== undefined && index.scannedFromLedger <= index.deployedAtLedger ? 'complete' : 'partial';
}

/** The `INCOMPLETE` line for an index whose coverage is not complete. */
export function incompleteLine(index: TokenIndex, prefix: string): string | undefined {
  const pad = ' '.repeat(prefix.length);
  const coverage = freezeCoverage(index);
  if (coverage === 'complete') return undefined;
  const why =
    coverage === 'partial'
      ? `this index's scan began at ledger ${index.scannedFromLedger}, after the token's deployment, so an ` +
        `address frozen before then is in no event it saw and is checked only if it is a holder`
      : `this index ${index.scannedThroughLedger > index.scannedFromLedger ? 'records no freeze events' : 'has scanned nothing'}: ` +
        `only holders were checked, by key, and an address frozen without ever holding a token is not`;
  return (
    `${prefix}INCOMPLETE — ${why}.\n` +
    `${pad}Rebuild it with 'cmtat-cli index --from-ledger <the ledger the token was deployed at>'.`
  );
}

export interface FreezeCheck {
  /** 0 healthy; 1 archived, past TTL, disagreeing or incomplete; 2 not checked at all. */
  code: number;
  /** Entries inside the threshold, for the caller to extend. */
  stale: TrackedKey[];
  set?: FreezeKeySet;
}

/**
 * Read the freeze entries of every account the index knows (see the header)
 * and report them, one line per finding, each through `log` with `prefix`.
 * Extends nothing: `refresh` extends `stale`, `status` only reports.
 */
export async function checkFreezes(
  ctx: Ctx,
  token: string,
  index: TokenIndex | undefined,
  now: number,
  thresholdLedgers: number,
  log: (line: string) => void,
  prefix: string,
): Promise<FreezeCheck> {
  const pad = ' '.repeat(prefix.length);
  if (!index) {
    log(`${prefix}NOT CHECKED — no index; run 'cmtat-cli index --from-ledger <the ledger the token was deployed at>'`);
    return { code: 2, stale: [] };
  }
  // An index whose scan never got past its first ledger covers nothing,
  // freeze record or not.
  const coverage = freezeCoverage(index);
  const recorded = coverage === 'none' ? undefined : index.freezeAccounts;
  const holders = accountsOf(index);
  const set = await buildFreezeKeySet(ctx, token, recorded ?? {}, holders, coverage === 'complete');
  const states = await readEntries(ctx, set.keys.map((k) => k.key));
  const part = partitionKeys(set.keys, states, now, thresholdLedgers);
  const archived = describeArchived(set, part.expired);
  for (const line of archived) log(`${prefix}ARCHIVED  ${line}  (cmtat-cli restore --freezes)`);
  for (const line of set.disagree) {
    log(
      `${prefix}ALARM     ${line}; run 'cmtat-cli index'. If it persists, the token and the index disagree ` +
        `about this address: compare its freeze events with an explorer before relying on either`,
    );
  }
  const undecoded = coverage === 'none' ? [] : (index.undecodedFreezeAt ?? []);
  for (const at of undecoded) {
    log(
      `${prefix}ALARM     the index could not decode the account of a freeze event at ledger ${at}, so no record ` +
        `holds it; re-indexing reads the same event again. Read that ledger's events from an explorer, and report ` +
        `the event: decoding it needs a code fix`,
    );
  }
  for (const line of set.unread) {
    log(
      `${prefix}ALARM     ${line}, so its state is unknown here; re-indexing reads the same event again. ` +
        `Read the address's freeze state from the token or an explorer, and report the event: decoding it needs a code fix`,
    );
  }
  log(
    `${prefix}${Object.keys(recorded ?? {}).length} account(s) named by freeze events, ${holders.length} holder(s); ` +
      `${set.keys.length} entr${set.keys.length === 1 ? 'y' : 'ies'} readable, ${part.warm.length} warm, ` +
      `${part.stale.length} to extend, ${part.expired.length} past TTL; ` +
      `index ledgers ${index.scannedFromLedger}..${index.scannedThroughLedger}`,
  );
  for (const k of part.expired.slice(0, 20)) log(`${pad}PAST TTL  ${k.label}  (cmtat-cli restore --freezes)`);
  const incomplete = incompleteLine(index, prefix);
  if (incomplete) log(incomplete);
  const bad =
    archived.length > 0 ||
    set.disagree.length > 0 ||
    set.unread.length > 0 ||
    undecoded.length > 0 ||
    part.expired.length > 0 ||
    incomplete !== undefined;
  return { code: bad ? 1 : 0, stale: part.stale, set };
}

/**
 * Restore what the freeze reads name, whether by a preamble or by marking it
 * for automatic restore, and every tracked entry the ledger shows past its
 * TTL, re-read, and repeat while a round restores something new (an archived
 * instance hides the entries behind it). Each kind reaches entries the others
 * miss: an entry found on the holder path is never read through the token, so
 * no simulation names it, and `status` reports it from its TTL; an entry
 * evicted from the ledger, if `getLedgerEntries` stops returning it (not
 * observed; runbook appendix), is named only by a simulation that marks it.
 * `restore` and `extend` are the caller's: a failure in either throws out of
 * here. Returns the reads still needing a restore afterwards and the entries
 * still past their TTL.
 */
export async function restoreFreezes(
  ctx: Ctx,
  token: string,
  index: TokenIndex,
  restore: (keys: xdr.LedgerKey[]) => Promise<string[]>,
  extend: ((keys: xdr.LedgerKey[]) => Promise<string[]>) | undefined,
  log: (line: string) => void,
  maxRounds = 3,
): Promise<{ restored: number; left: ArchivedRead[] }> {
  const recorded = index.freezeAccounts ?? {};
  const holders = accountsOf(index);
  let restored = 0;
  const done = new Map<string, xdr.LedgerKey>();
  const pastTtl = async (s: FreezeKeySet): Promise<TrackedKey[]> => {
    const states = await readEntries(ctx, s.keys.map((k) => k.key));
    const now = (await ctx.server.getLatestLedger()).sequence;
    return s.keys.filter((k, i) => states[i].present && isExpired(states[i], now));
  };
  let set = await buildFreezeKeySet(ctx, token, recorded, holders);
  let expired = await pastTtl(set);
  const pending = (s: FreezeKeySet, exp: TrackedKey[]) => s.archived.length > 0 || s.marked.length > 0 || exp.length > 0;
  for (let round = 1; round <= maxRounds && pending(set, expired); round++) {
    const keys = new Map<string, xdr.LedgerKey>();
    for (const a of [...set.archived, ...set.marked]) for (const k of a.keys) keys.set(k.toXDR('base64'), k);
    for (const k of expired) keys.set(k.key.toXDR('base64'), k.key);
    for (const x of done.keys()) keys.delete(x);
    if (keys.size === 0) break;
    const hashes = await restore([...keys.values()]);
    const sent = (k: xdr.LedgerKey) => keys.has(k.toXDR('base64'));
    for (const a of [...set.archived, ...set.marked]) {
      const named = a.keys.filter(sent);
      if (named.length > 0) log(`  ok     ${a.what}: ${named.map(keyName).join(', ')}`);
    }
    for (const k of expired) if (sent(k.key)) log(`  ok     ${k.label}: past its TTL`);
    log(`  ok     ${keys.size} key(s) restored  ${hashes.join(' ')}`);
    restored += keys.size;
    for (const [x, k] of keys) done.set(x, k);
    set = await buildFreezeKeySet(ctx, token, recorded, holders);
    expired = await pastTtl(set);
  }
  // Not one still past its TTL or still archived: an extend there is accepted
  // and does nothing.
  const freezeKeys = new Set(set.keys.map((k) => k.key.toXDR('base64')));
  const lapsedNow = new Set([
    ...expired.map((k) => k.key.toXDR('base64')),
    ...[...set.archived, ...set.marked].flatMap((a) => a.keys.map((k) => k.toXDR('base64'))),
  ]);
  const toExtend = [...done.entries()].filter(([x]) => freezeKeys.has(x) && !lapsedNow.has(x)).map(([, k]) => k);
  if (extend && toExtend.length > 0) {
    const hs = await extend(toExtend);
    log(`  ok     ${toExtend.length} freeze key(s) extended to 120 days  ${hs.join(' ')}`);
  }
  const lapsed = expired.map((k) => ({ what: `${k.label} past its TTL`, keys: [k.key] }));
  return { restored, left: [...set.archived, ...set.marked, ...lapsed] };
}
