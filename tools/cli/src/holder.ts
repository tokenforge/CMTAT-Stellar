// The holder client.
//
// # The one rule this file exists to enforce
//
// "Absence is never interpreted." An off-chain RPC read returns `present:
// false` for a key that was **never written** and for a key that **archived**
// identically — `ledger.ts`'s `EntryState` doc comment says so, and `snapshot.ts`
// repeats it at `readAccountCursors`. On-chain, an archived entry is safe by
// construction: the transaction traps during apply rather than executing on
// missing data. Off-chain there is no such protection, and a client that
// silently treats "absent" as "use the current balance" computes a **wrong**
// historical balance in the direction that pays money — a holder who sat
// through a record date and then sold would be paid on a current balance of
// zero.
//
// So every function here reads `AccountCursor(A)` (or the supply cursor)
// FIRST and treats it as the authority, per this table:
//
// | `AccountCursor(A)`     | entry `k` reads absent | meaning        | action |
// | ---------------------- | ----------------------- | -------------- | ------ |
// | absent                 | —                        | ambiguous      | distinguish before answering |
// | present, `k < k_next`  | absent                   | archived       | report archived, caller restores |
// | present, `k >= k_next` | absent                   | never written  | fall through, only after `last_covers_up_to < T` |
//
// # Two independent read paths, and why both exist
//
// `searchBracket` below is the **hint path**: this client computes its own
// candidate `k` by binary search directly over ledger entries — the same
// `locate_entry` binary search `contracts/snapshot-engine/src/lib.rs` runs
// on-chain, just walked with `getLedgerEntries` instead of storage reads —
// and then explicitly verifies the bracket the engine's read path relies on:
// `entry[k-1].covers_up_to_time < T <= entry[k].covers_up_to_time`. A wrong
// `k` fails that check closed rather than returning a number.
//
// `resolveBalanceViaContract` / `resolveSupplyViaContract` are the
// **hintless path**: no client-side `k` at all, just the contract's own
// `snapshot_balance_of` / `snapshot_total_supply` view, which does the
// identical binary search server-side in one round trip, answered by
// simulation without submitting a transaction. `balanceAt`
// / `supplyAt` use the hint path by default, because reading raw ledger
// entries ourselves is the only way to say *which* key archived; the
// hintless path is the fallback and exists so the two can be cross-checked
// against each other, which the test suite does for every case.
//
// # Row 1's resolution: ask the contract, because it cannot be fooled
//
// Row 1 is **not resolvable from `AccountCursor(A)` alone** — a never-active
// account and one whose cursor archived read identically absent over RPC.
//
// It *is* resolvable by asking the contract. A simulation never reads an
// archived entry as absent: an RPC either names it for restore (a
// `restorePreamble`, which `read` reports as `RestoreNeededError`), or, from
// Protocol 23, answers as though it were restored and marks it in the
// transaction data's `archivedSorobanEntries`. So
// a simulated `snapshot_balance_of` distinguishes precisely the two cases RPC
// cannot: an archived cursor — or any archived entry behind it — produces
// "restore me" or the recorded figure, never the fall-through to the current
// balance. That is a property of the network, not an inference from
// circumstantial evidence.
//
// ⚠ **A heuristic here has a hole.** Refusing only when the contract has
// created a snapshot *and* the account currently holds a nonzero balance, and
// falling through to the live figure otherwise, misses that **a cursor is
// never deleted when a balance reaches zero** — a holder who held through a
// record date and then sold everything keeps a cursor recording the pre-sale
// balance. Let that cursor archive and such a rule sees `absent` +
// `balance == 0` and answers **0**, paying nothing for an entitlement that has
// already crystallised. That is exactly the holder this client exists to
// protect.
//
// It is reachable, not theoretical: `get_active_balance` is public and
// unauthenticated, so any *submitted* call to it extends `Balance(A)` to 120
// days while touching no cursor — a dashboard can keep the balance warm while
// the snapshot history archives underneath it.

import { Address, nativeToScVal, scValToNative, xdr } from '@stellar/stellar-sdk';

import { accountEntryKey, instanceKey, readEntries, supplyEntryKey } from './ledger';
import { Ctx, RestoreNeededError, errorText, read } from './rpc';
import { Cursor, readAccountCursors, readInstance, short } from './snapshot';

// ---------------------------------------------------------------------------
// The answer shape — never a bare number
// ---------------------------------------------------------------------------

/** A ledger key this client could not read, with a human label for it. */
export interface ArchivedKeyRef {
  label: string;
  key: xdr.LedgerKey;
}

/**
 * What `balanceAt` / `supplyAt` return. Never a bare number: `value` is the
 * only case that carries one, and `via` says whether it came from a recorded
 * entry or from falling through to the live balance — the distinction the
 * whole module exists to get right.
 */
export type BalanceAnswer =
  | { kind: 'value'; balance: bigint; via: 'entry' | 'fallthrough' }
  | { kind: 'archived'; keys: ArchivedKeyRef[] }
  | { kind: 'ambiguous'; why: string };

export type ClaimAnswer =
  | { kind: 'value'; amount: bigint }
  /** `keys` are the ledger keys the network named, same as `BalanceAnswer`. */
  | { kind: 'archived'; detail: string; keys: ArchivedKeyRef[] }
  | { kind: 'error'; detail: string };

// ---------------------------------------------------------------------------
// Small local helpers
// ---------------------------------------------------------------------------

const u64 = (n: bigint) => nativeToScVal(n, { type: 'u64' });
const addr = (a: string) => new Address(a).toScVal();

/**
 * "The network needs an archived entry restored before it can answer", which
 * `read` reports as `RestoreNeededError` (`rpc.ts`).
 */
function isRestoreNeeded(err: unknown): err is RestoreNeededError {
  return err instanceof RestoreNeededError;
}

/**
 * The keys the network actually asked to have restored, labelled.
 *
 * Naming them from the simulation's `restorePreamble` rather than guessing is what stops the
 * holder being sent after the wrong key — see `RestoreNeededError`.
 */
function archivedFrom(err: RestoreNeededError): ArchivedKeyRef[] {
  return err.keys.map((key, i) => ({ label: describeKey(key, i), key }));
}

/**
 * Best-effort human label for a contract-data ledger key.
 *
 * **Includes the contract id**, because a restore footprint can span more than
 * one contract — the vault's `claimable` reads into the token — and a label
 * without it invites restoring the wrong contract's keys.
 */
function describeKey(key: xdr.LedgerKey, i: number): string {
  try {
    if (key.switch().name !== 'contractData') return `ledger key #${i}`;
    const cd = key.contractData();
    const contract = Address.fromScAddress(cd.contract()).toString();
    const scv = cd.key();
    if (scv.switch().name === 'scvLedgerKeyContractInstance') {
      return `${short(contract)}: the contract instance`;
    }
    const native = scValToNative(scv) as unknown;
    if (Array.isArray(native)) {
      const [variant, ...fields] = native as [string, ...unknown[]];
      // Only abbreviate strkeys. `short()` on an ordinary string mangles it
      // into nonsense like `terms…erms`.
      const shown = fields.map((f) =>
        typeof f === 'string' && /^[GC][A-Z2-7]{55}$/.test(f) ? short(f) : String(f),
      );
      return `${short(contract)}: ${shown.length ? `${variant}(${shown.join(', ')})` : String(variant)}`;
    }
    return `${short(contract)}: ledger key #${i}`;
  } catch {
    return `ledger key #${i}`;
  }
}

/** Decode a `SnapshotEntry { covers_up_to_time, value }`. */
function decodeEntry(value: unknown): { coversUpToTime: bigint; value: bigint } | undefined {
  if (value === undefined || value === null) return undefined;
  const v = value as { covers_up_to_time?: bigint | number; value?: bigint | number };
  if (v.covers_up_to_time === undefined) return undefined;
  return { coversUpToTime: BigInt(v.covers_up_to_time), value: BigInt(v.value ?? 0) };
}

// ---------------------------------------------------------------------------
// The bracket check — shared by the account and supply read paths
// ---------------------------------------------------------------------------

export type BracketResult =
  | { kind: 'bracket'; k: number; value: bigint }
  | { kind: 'archived'; k: number }
  | { kind: 'fallthrough' };

export type BracketVerdict =
  | { ok: true; value: bigint }
  | { ok: false; reason: 'archived-lower' | 'archived-upper' | 'bracket-mismatch' };

/**
 * The engine's read-path bracket check, given a candidate `k`: verify
 * `entry[k-1].covers_up_to_time < T <= entry[k].covers_up_to_time`, and
 * return `entry[k].value` only if it holds.
 *
 * This is the property that makes a hint safe to trust: **a wrong `k` fails
 * closed.** An account going 100 -> 0 -> 500 with entries at T3=100 and
 * T7=0 could otherwise be queried at T5 by pointing at the T3 entry and
 * reporting 100 instead of the true 0 — this check is what rejects that.
 *
 * Exported so the "wrong hint fails closed" property is directly testable
 * against a deliberately bad `k`, not merely observed as a side effect of
 * {@link searchBracket} always computing the right one.
 */
export async function verifyBracket(
  ctx: Ctx,
  keyFor: (k: number) => xdr.LedgerKey,
  k: number,
  kNext: number,
  time: bigint,
): Promise<BracketVerdict> {
  if (k < 0 || k >= kNext) {
    throw new Error(`verifyBracket: k=${k} is out of range 0..${kNext} — that is the fall-through case`);
  }
  const [upperState] = await readEntries(ctx, [keyFor(k)]);
  if (!upperState.present) return { ok: false, reason: 'archived-upper' };
  const upper = decodeEntry(upperState.value);
  if (!upper) return { ok: false, reason: 'archived-upper' };

  if (k > 0) {
    const [lowerState] = await readEntries(ctx, [keyFor(k - 1)]);
    if (!lowerState.present) return { ok: false, reason: 'archived-lower' };
    const lower = decodeEntry(lowerState.value);
    if (!lower) return { ok: false, reason: 'archived-lower' };
    if (!(lower.coversUpToTime < time)) return { ok: false, reason: 'bracket-mismatch' };
  }
  if (!(time <= upper.coversUpToTime)) return { ok: false, reason: 'bracket-mismatch' };
  return { ok: true, value: upper.value };
}

/**
 * The **hint path**. Binary search entries `0..kNext` for the first whose
 * `covers_up_to_time >= time` — the client-side mirror of the contract's own
 * `locate_entry` (`contracts/snapshot-engine/src/lib.rs`), walked with
 * `getLedgerEntries` instead of storage reads — then verify the bracket
 * explicitly via {@link verifyBracket}.
 *
 * Any index inside `0..kNext` that reads absent during the search is
 * unambiguously archived: `kNext` came from a live, present cursor, so every
 * entry below it is a key the write path definitely created (the write path
 * never skips writing a zero pre-balance, and a cursor's `k_next` only ever
 * grows). There is no "never written" explanation available for a gap inside
 * `0..k_next` the way there is for the cursor itself.
 */
export async function searchBracket(
  ctx: Ctx,
  keyFor: (k: number) => xdr.LedgerKey,
  kNext: number,
  time: bigint,
): Promise<BracketResult> {
  let lo = 0;
  let hi = kNext;
  while (lo < hi) {
    const mid = lo + Math.floor((hi - lo) / 2);
    const [state] = await readEntries(ctx, [keyFor(mid)]);
    if (!state.present) return { kind: 'archived', k: mid };
    const entry = decodeEntry(state.value);
    if (!entry) return { kind: 'archived', k: mid };
    if (entry.coversUpToTime < time) lo = mid + 1;
    else hi = mid;
  }
  if (lo >= kNext) return { kind: 'fallthrough' };

  const verdict = await verifyBracket(ctx, keyFor, lo, kNext, time);
  if (!verdict.ok) {
    if (verdict.reason === 'archived-lower' || verdict.reason === 'archived-upper') {
      return { kind: 'archived', k: lo };
    }
    // The search converged to a `k` whose own bracket check then fails: a
    // logic defect, not a data problem, since every entry the search visited
    // was present and the registry is monotone by construction. Surface it
    // loudly rather than silently falling back to a guess.
    throw new Error(
      `internal error: computed hint k=${lo} failed its own bracket check for time=${time}`,
    );
  }
  return { kind: 'bracket', k: lo, value: verdict.value };
}

// ---------------------------------------------------------------------------
// The hintless path — the contract's own view, one round trip
// ---------------------------------------------------------------------------

/**
 * The **hintless path** for a balance: ask the contract's own
 * `snapshot_balance_of`, which runs the identical resolution server-side.
 * No client-side `k`, no archived-key detail — just a number, or a thrown
 * "needs restore" from {@link read} if anything it touches has archived.
 *
 * Kept as the fallback and as the cross-check {@link searchBracket} is
 * tested against, not as `balanceAt`'s default: it cannot say *which* key
 * archived, only that one did.
 */
/**
 * The two addresses a holder-side answer needs.
 *
 * A historical balance is resolved from the **engine's** cursors and entries,
 * but the fall-through case — a holder who has not moved since the record date
 * has no entry, and their answer *is* their current balance — is read from the
 * **token**. Both are genuinely required and neither can be inferred from the
 * other off-chain, which is why this is a pair rather than one address.
 *
 * On-chain the engine performs that fall-through itself by calling back into
 * the token; this client cannot rely on that alone, because its whole purpose
 * is to tell *absent because never written* from *absent because archived*,
 * and the contract's answer collapses the two.
 */
export interface HolderTarget {
  token: string;
  engine: string;
}

export async function resolveBalanceViaContract(
  ctx: Ctx,
  engine: string,
  account: string,
  time: bigint,
): Promise<bigint> {
  return read<bigint>(ctx, engine, 'snapshot_balance_of', [u64(time), addr(account)]);
}

/** {@link resolveBalanceViaContract}, for total supply. */
export async function resolveSupplyViaContract(
  ctx: Ctx,
  engine: string,
  time: bigint,
): Promise<bigint> {
  return read<bigint>(ctx, engine, 'snapshot_total_supply', [u64(time)]);
}

// ---------------------------------------------------------------------------
// balanceAt
// ---------------------------------------------------------------------------

/**
 * `holder`'s balance at `time`. Never guesses across an archived key — see
 * the module header for the table this implements.
 */
export async function balanceAt(
  ctx: Ctx,
  where: HolderTarget,
  account: string,
  time: bigint,
): Promise<BalanceAnswer> {
  const { token, engine } = where;
  const cursors = await readAccountCursors(ctx, engine, [account]);
  const state = cursors.get(account)!;

  if (!state.present) {
    return resolveAmbiguousCursor(ctx, engine, account, time);
  }

  const cursor = state.cursor!;
  const keyFor = (k: number) => accountEntryKey(engine, account, k);

  if (cursor.kNext > 0) {
    const bracket = await searchBracket(ctx, keyFor, cursor.kNext, time);
    if (bracket.kind === 'archived') {
      return {
        kind: 'archived',
        keys: [{ label: `AccountEntry(${short(account)}, ${bracket.k})`, key: keyFor(bracket.k) }],
      };
    }
    if (bracket.kind === 'bracket') {
      return { kind: 'value', balance: bracket.value, via: 'entry' };
    }
    // `bracket.kind === 'fallthrough'`: falls through below, after the
    // `last_covers_up_to < T` check required before trusting it.
  }

  // Row 3: present cursor, `k >= k_next` (including `k_next === 0`, an empty
  // cursor with nothing recorded yet). Fall through only once verified —
  // this is not "absent means unchanged", it is "T is provably later than
  // every recorded entry".
  if (!(BigInt(cursor.lastCoversUpTo) < time)) {
    throw new Error(
      `internal inconsistency: fell through to k_next=${cursor.kNext} but ` +
        `last_covers_up_to=${cursor.lastCoversUpTo} is not < time=${time}`,
    );
  }
  return fetchLiveBalance(ctx, token, account);
}

/**
 * Row 1: `AccountCursor(A)` reads absent — the case that cannot be settled from
 * ledger reads alone, because an archived entry and a never-written one are
 * byte-for-byte the same absence over RPC.
 *
 * **Resolved by asking the contract, which cannot be fooled by it.** An
 * archived entry is never simulated as absent: an RPC names it for restore, or
 * from Protocol 23 answers as though it were restored. So a
 * `snapshot_balance_of` simulation is an oracle that distinguishes exactly the
 * two cases RPC cannot — an archived cursor (or an archived entry behind it)
 * produces "restore me" or the recorded figure, never the fall-through.
 *
 * # Why not a heuristic
 *
 * Refusing only when `hasCreatedSnapshot && liveBalance > 0n`, and otherwise
 * falling through to the live balance, has a hole, and it is the precise
 * failure this whole module exists to prevent: **a cursor is never deleted
 * when a balance reaches zero.** A holder who held through a record date and
 * then sold everything still has a cursor recording the pre-sale balance. Let
 * that cursor archive and such a rule sees `absent` + `liveBalance == 0` and
 * answers **0** — paying nothing for an entitlement that has already
 * crystallised. That is exactly the holder this client exists to protect.
 *
 * The two entries also genuinely diverge in liveness, so this is reachable
 * rather than theoretical: `get_active_balance` is public and unauthenticated,
 * and any submitted call to it extends `Balance(A)` to 120 days while touching
 * no cursor at all. A routine dashboard keeps the balance warm while the
 * snapshot history quietly archives underneath it.
 *
 * No `hasCreatedSnapshot` check is needed either: where no snapshot was ever
 * created the contract falls through by itself and says so, which is the same
 * answer arrived at without guessing.
 */
async function resolveAmbiguousCursor(
  ctx: Ctx,
  engine: string,
  account: string,
  time: bigint,
): Promise<BalanceAnswer> {
  try {
    const balance = await read<bigint>(ctx, engine, 'snapshot_balance_of', [u64(time), addr(account)]);
    // The contract resolved it without needing anything restored, so the
    // absence is genuinely "never written" and this is the contract's own
    // answer rather than our inference from it.
    return { kind: 'value', balance, via: 'fallthrough' };
  } catch (err) {
    if (isRestoreNeeded(err)) {
      return { kind: 'archived', keys: archivedFrom(err) };
    }
    // Anything else — an RPC fault, a contract error we do not recognise — is
    // still a case where we do not know the answer, and this is a holder-facing
    // tool. Refusing with the reason attached beats both a stack trace and, far
    // worse, a number we cannot stand behind.
    return {
      kind: 'ambiguous',
      why:
        `AccountCursor(${short(account)}) reads absent, and the contract could not be asked to ` +
        `settle whether that is archival or simply no history: ` +
        `${errorText(err)}. ` +
        `No balance is reported, because an absent cursor read as "never moved" is exactly the ` +
        `mistake that pays a holder on a balance they no longer have.`,
    };
  }
}

async function fetchLiveBalance(ctx: Ctx, token: string, account: string): Promise<BalanceAnswer> {
  try {
    const balance = await read<bigint>(ctx, token, 'balance', [addr(account)]);
    return { kind: 'value', balance, via: 'fallthrough' };
  } catch (err) {
    if (isRestoreNeeded(err)) {
      return { kind: 'archived', keys: archivedFrom(err) };
    }
    throw err;
  }
}

// ---------------------------------------------------------------------------
// supplyAt
// ---------------------------------------------------------------------------

/**
 * Total supply at `time`. Structurally simpler than {@link balanceAt}: the
 * supply cursor lives inside the **instance** entry rather than a key of its
 * own, and instance storage archives and restores as one unit — there is no
 * way for `supply_cursor` to be separately archived while the rest of the
 * instance read back live. So once `readInstance` succeeds, `supplyCursor`
 * being absent from it is conclusive ("never written"), not merely likely —
 * unlike row 1 for an account, this needs no heuristic at all.
 */
export async function supplyAt(ctx: Ctx, where: HolderTarget, time: bigint): Promise<BalanceAnswer> {
  const { token, engine } = where;
  const instance = await readInstance(ctx, engine);
  if (!instance.present) {
    // The engine's instance itself has archived. Every call to the engine
    // fails until it is restored, so this is the one case where nothing at
    // all — not even a fall-through to the live figure — can be answered
    // without a restore first.
    return { kind: 'archived', keys: [{ label: 'engine instance', key: instanceKey(engine) }] };
  }

  // A supply cursor that is present-but-undecodable is NOT the same as one that
  // was never written. Falling through to the live supply for both, with no
  // verification — where `balanceAt` runs the `last_covers_up_to < T` check for
  // the same situation — would be absence interpreted as a known value, on the
  // denominator of item 30's pro-rata: resolving the supply too low makes every
  // claimant over-claim.
  if (instance.supplyCursor === undefined) {
    if (instance.rawSupplyCursor !== undefined) {
      return {
        kind: 'ambiguous',
        why:
          `the supply cursor is present in instance storage but could not be decoded, so this ` +
          `client cannot tell what it covers. Refusing rather than falling through to the ` +
          `current total supply, which is the denominator every claim divides by.`,
      };
    }
    // Genuinely never written: no mint or burn has ever crossed a snapshot.
    return fetchLiveSupply(ctx, token);
  }
  if (instance.supplyCursor.kNext === 0) {
    // Written but empty. Falling through is right only if the cursor agrees
    // that nothing it covers reaches `time` — the same check `balanceAt` makes.
    if (!(instance.supplyCursor.lastCoversUpTo < time)) {
      return {
        kind: 'ambiguous',
        why:
          `the supply cursor covers up to ${instance.supplyCursor.lastCoversUpTo}, which is not ` +
          `before ${time}, yet it holds no entries. Refusing rather than reporting the current ` +
          `total supply as the historical one.`,
      };
    }
    return fetchLiveSupply(ctx, token);
  }

  const cursor: Cursor = instance.supplyCursor;
  const keyFor = (k: number) => supplyEntryKey(engine, k);
  const bracket = await searchBracket(ctx, keyFor, cursor.kNext, time);

  if (bracket.kind === 'archived') {
    return { kind: 'archived', keys: [{ label: `SupplyEntry(${bracket.k})`, key: keyFor(bracket.k) }] };
  }
  if (bracket.kind === 'bracket') {
    return { kind: 'value', balance: bracket.value, via: 'entry' };
  }

  if (!(BigInt(cursor.lastCoversUpTo) < time)) {
    throw new Error(
      `internal inconsistency: fell through to k_next=${cursor.kNext} but ` +
        `last_covers_up_to=${cursor.lastCoversUpTo} is not < time=${time}`,
    );
  }
  return fetchLiveSupply(ctx, token);
}

async function fetchLiveSupply(ctx: Ctx, token: string): Promise<BalanceAnswer> {
  try {
    const supply = await read<bigint>(ctx, token, 'total_supply', []);
    return { kind: 'value', balance: supply, via: 'fallthrough' };
  } catch (err) {
    if (isRestoreNeeded(err)) {
      return { kind: 'archived', keys: archivedFrom(err) };
    }
    throw err;
  }
}

// ---------------------------------------------------------------------------
// claimable — against contracts/distribution-vault
// ---------------------------------------------------------------------------

/**
 * What `holder` would receive from `claim(id)` right now, per the vault's
 * own `claimable` view (`contracts/distribution-vault/src/claim.rs`) — `0`
 * if claims are closed, already claimed, ineligible, or nothing was held at
 * the snapshot. Internally reads `snapshot_balance_of_exact` on the snapshot
 * engine, so
 * an archived snapshot entry surfaces the same way any other archived read
 * does: `read` throws, and this wraps that into `{ kind: 'archived' }` rather
 * than letting the caller mistake it for "not entitled".
 */
export async function claimable(
  ctx: Ctx,
  vault: string,
  distributionId: bigint,
  account: string,
): Promise<ClaimAnswer> {
  try {
    const amount = await read<bigint>(ctx, vault, 'claimable', [u64(distributionId), addr(account)]);
    return { kind: 'value', amount };
  } catch (err) {
    if (isRestoreNeeded(err)) {
      // Say WHICH key archived, as the balance path does. Note the vault read
      // spans two contracts, so the footprint can name keys on the token as
      // well as the vault; `describeKey` includes the contract id for that
      // reason.
      return { kind: 'archived', detail: err.message, keys: archivedFrom(err) };
    }
    return { kind: 'error', detail: errorText(err) };
  }
}
