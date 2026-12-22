// The snapshot keyspace, as the refresh tool sees it.
//
// Importable as a module, not only reachable as a command: the holder
// client reads the same cursors and brackets the same entries, and the fee
// policy is two-sided — the issuer pre-restores in bulk, a holder self-serves
// for one balance. Two implementations of "which key holds this" would be two
// chances to get the bracketing wrong, on the path that pays money.

import { Address, scValToNative, xdr } from '@stellar/stellar-sdk';

import {
  EntryState,
  TrackedKey,
  accountCursorKey,
  accountEntryKey,
  readEntries,
  readInstanceStorage,
  snapshotTimeKey,
  supplyEntryKey,
} from './ledger';
import { Ctx, ledgerTime, read } from './rpc';
import { TokenIndex, observe, observeFreeze } from './state';

/** A cursor, as stored: `SnapshotCursor { k_next, last_covers_up_to }`. */
export interface Cursor {
  kNext: number;
  /** `u64` on-chain — kept exact, never narrowed to `number`. */
  lastCoversUpTo: bigint;
}

export interface Registry {
  /**
   * Slot times by index, `undefined` where the slot could not be read.
   *
   * **Sparse, and length `count`, so `all[i]` is always `SnapshotTime(i)`.**
   * Compacting it — archived slots simply omitted — would silently put `all` in
   * a different index space from `count` and `eligible`, so `all[eligible]`
   * would read the wrong time.
   */
  all: Array<bigint | undefined>;
  /** Times still in the future. */
  pending: bigint[];
  /** `N`, the number of registry slots. */
  count: number;
  /** Indices whose slot could not be read — archived, or never written. */
  archived: number[];
  /**
   * Index of the **eligible** slot: the most recent snapshot whose time has
   * already passed. `undefined` when none has.
   *
   * Compared against `ledgerTime` — the RPC node's own latest close time, which
   * is the clock the contract judges "created" against: "created" is a time
   * comparison, not an event. Not a local wall clock, which would
   * disagree near a boundary.
   */
  eligible?: number;
  /**
   * Archived indices that could actually **be** the eligible slot.
   *
   * A strict subset of `archived`: a slot below the known eligible one has
   * passed but is not the most recent that did, and a slot above the first
   * known pending one is provably in the future. Neither can be eligible.
   *
   * This is a list rather than a boolean because consumers need the per-index
   * answer. `eligibleUncertain` alone would have `buildKeySet` mark **every**
   * archived slot `[possibly eligible]` — including ones this derivation proves
   * cannot be, which is the label an operator reads to decide what is breaking
   * transfers.
   */
  candidates: number[];
  /**
   * **The eligible index is a guess, because an unreadable slot could be it.**
   *
   * Eligibility is a property of *all* N slots, and an absent slot's time is
   * unknown — not "not passed". Skipping archived slots when deriving this
   * would let a readable *earlier* slot inherit the label, and the eligible slot
   * is precisely the one most likely to be archived: it is read by every
   * transfer forever and refreshed by nothing else. So the failure case would
   * hand the priority to a healthy key and leave the broken one unmarked.
   *
   * When this is set, treat every index in `archived` as possibly-eligible and
   * restore them first.
   */
  eligibleUncertain: boolean;
}

/**
 * Read the registry **without calling the contract.**
 *
 * Both facts here matter and neither is obvious:
 *
 * **1. It must not be a contract call.** `get_all_snapshots` reads *every*
 * `SnapshotTime(i)`, so a single archived slot makes that simulation demand a
 * restore and throw — so `refresh` and `status` would die with a stack trace
 * on exactly the failure they exist to report. The registry is the
 * write-critical tier: while a slot is archived, transfers fail, and the tool
 * that would extend it could not start. Raw `getLedgerEntries` reads report an
 * archived slot as absent instead, which is what lets it be *reported* and
 * *restored*. `N` comes from `snapshot_count` in instance storage, so the
 * derivation needs no contract either.
 *
 * **2. Eligibility is judged on the ledger's clock, not this machine's.** The
 * contract decides "created" by comparing against `ledger.timestamp()`, so a
 * tool comparing against wall-clock time would disagree with it near a
 * boundary. `ledgerTime` reads the RPC node's own latest close time, which is
 * that same clock.
 *
 * One read also avoids a race: taking `all` and `pending` from two independent
 * simulations against potentially different ledgers lets a `schedule_snapshot`
 * landing between them make the subtraction wrong.
 */
export async function readRegistry(
  ctx: Ctx,
  engine: string,
  snapshotCount?: number,
): Promise<Registry> {
  let count = snapshotCount;
  if (count === undefined) {
    const instance = await readInstance(ctx, engine);
    if (!instance.present) {
      // The same absence-as-a-value hazard `restoreRegistry` refuses, one layer
      // up: an unreadable instance would otherwise yield an empty registry and
      // no error at all.
      throw new Error(
        'the instance is not readable, so the registry cannot be enumerated. ' +
          'Restore it first: cmtat-cli restore --token <id> --engine <id> --extend',
      );
    }
    count = instance.snapshotCount ?? 0;
  }
  if (count === 0) {
    return {
      all: [],
      pending: [],
      count: 0,
      archived: [],
      candidates: [],
      eligible: undefined,
      eligibleUncertain: false,
    };
  }

  const keys = Array.from({ length: count }, (_, i) => snapshotTimeKey(engine, i));
  const states = await readEntries(ctx, keys);
  const now = BigInt(await ledgerTime(ctx));

  // Indexed, not compacted: `all[i]` is `SnapshotTime(i)` whether or not it
  // could be read, so every consumer shares one index space.
  const all: Array<bigint | undefined> = new Array(count).fill(undefined);
  const pending: bigint[] = [];
  const archived: number[] = [];
  let eligible: number | undefined;
  let firstPending: number | undefined;

  states.forEach((st, i) => {
    if (!st.present || st.value === undefined || st.value === null) {
      archived.push(i);
      return;
    }
    const t = BigInt(st.value as bigint | number);
    all[i] = t;
    if (t > now) {
      pending.push(t);
      if (firstPending === undefined) firstPending = i;
    } else {
      eligible = i;
    }
  });

  // An unreadable slot below the first *readable* pending one could be the real
  // eligible slot — its time is unknown, and "unknown" is not "not passed". The
  // registry is sorted ascending, so an archived index is a candidate only when
  // it sits above the best known eligible and below the first known pending.
  //
  // Kept as the list rather than collapsed to a boolean: callers label and
  // prioritise per index, and handing them only "some slot is uncertain" makes
  // them treat all archived slots alike.
  const upper = firstPending ?? count;
  const candidates = archived.filter(
    (i) => i < upper && (eligible === undefined || i > eligible),
  );

  return { all, pending, count, archived, candidates, eligible, eligibleUncertain: candidates.length > 0 };
}

/**
 * Decode a `SnapshotCursor`, or `undefined` if it is not one.
 *
 * **A missing field returns `undefined`, never a zero.** A `0` default for
 * `last_covers_up_to` is not a harmless placeholder: it feeds the
 * fall-through guard `last_covers_up_to < T`, and `0n < T` passes for every
 * timestamp — so a cursor that failed to decode would license falling through
 * to the *current* balance for any record date. That is absence interpreted as
 * a known value, in the module whose stated rule is that absence is never
 * interpreted.
 *
 * `lastCoversUpTo` stays a `bigint`. It is a `u64` on-chain and `holder.ts`
 * keeps the same field exact; narrowing it to `number` here would mean one
 * field, two precisions, feeding a guard on the money path.
 */
function decodeCursor(value: unknown): Cursor | undefined {
  if (value === undefined || value === null) return undefined;
  const v = value as { k_next?: number | bigint; last_covers_up_to?: number | bigint };
  if (v.k_next === undefined || v.last_covers_up_to === undefined) return undefined;
  return {
    kNext: Number(v.k_next),
    lastCoversUpTo: BigInt(v.last_covers_up_to),
  };
}

/**
 * Read `AccountCursor(A)` for many accounts at once.
 *
 * A `present: false` result is **not** interpreted here. It means either "this
 * account never moved" or "the cursor archived", and those are the two halves
 * of the ambiguity `holder.ts` exists to resolve; deciding it needs the index and
 * the registry, which are the caller's.
 */
export async function readAccountCursors(
  ctx: Ctx,
  engine: string,
  accounts: string[],
): Promise<Map<string, EntryState & { cursor?: Cursor }>> {
  const keys = accounts.map((a) => accountCursorKey(engine, a));
  const states = await readEntries(ctx, keys);
  const out = new Map<string, EntryState & { cursor?: Cursor }>();
  accounts.forEach((a, i) => {
    const s = states[i];
    out.set(a, { ...s, cursor: decodeCursor(s.value) });
  });
  return out;
}

/**
 * The two contract ids every maintenance command needs, and why one is not
 * enough.
 *
 * Items 15-20 are their own deployable, which splits the refresh
 * obligation across two addresses:
 *
 * - **the engine** holds every persistent snapshot key — the registry, the
 *   cursors, the entries — so it is what gets extended and restored;
 * - **the token** emits the `transfer`/`mint`/`burn`/`clawback` events the
 *   account index is derived from, and the engine emits none of them.
 *
 * **A single-address tool fails silently in both directions**, which is the
 * whole reason this type exists rather than a bare string. Pointed at the token
 * it finds no snapshot keys and reports "nothing to extend"; pointed at the
 * engine it finds no transfer events and refreshes an empty account set. Both
 * exit zero and both look like a clean run.
 */
export interface Deployment {
  /** Where the transfer events are. */
  token: string;
  /** Where the snapshot keys are. `undefined` when no engine is attached. */
  engine?: string;
}

/**
 * Resolve the engine for `token`, preferring an explicit override.
 *
 * With `--engine` given, that address is used and the token is not consulted —
 * which is the case that matters after an engine has been **replaced**, since
 * the token then points at the new one while the old one's keys still need
 * refreshing until its history is migrated or abandoned.
 *
 * With `--engine` omitted the token is asked. Three outcomes, and none of them
 * is silent:
 *
 * - an address: used, and printed so the operator can see which one;
 * - `None`: the token records no snapshots at all, so there is nothing for the
 *   refresh obligation to cover. Reported as that, not as an empty success;
 * - unreadable: the token's own instance has archived, which is a bigger
 *   problem than snapshots and the runbook's §1 rather than §2.
 */
export async function resolveDeployment(
  ctx: Ctx,
  token: string,
  engineOverride?: string,
): Promise<Deployment & { source: 'flag' | 'token' }> {
  if (engineOverride) return { token, engine: engineOverride, source: 'flag' };
  const engine = await read<string | null>(ctx, token, 'snapshot_engine');
  return { token, engine: engine ?? undefined, source: 'token' };
}

export interface InstanceState {
  present: boolean;
  liveUntilLedgerSeq?: number;
  snapshotCount?: number;
  supplyCursor?: Cursor;
  /**
   * The undecoded `SupplyCursor` value, when instance storage held one.
   *
   * Present-but-undecodable and never-written are different facts, and callers
   * that fall through to a live figure must be able to tell them apart —
   * `supplyCursor: undefined` alone conflates them.
   */
  rawSupplyCursor?: unknown;
}

/**
 * `snapshot_count` and `supply_cursor` ride the **instance** entry — they are
 * not separately addressable keys, and the refresh tool cannot extend them on
 * their own. `ttl::extend_instance` runs at the top of every entry point, so
 * the instance stays warm on any activity at all; the exposure is a contract
 * with *no calls of any kind* for 120 days, and that failure is total rather
 * than snapshot-specific. See the runbook.
 *
 * **This is the engine's instance, not the token's.** They are separate
 * contracts with separate TTLs, because items 15-20 are their own deployable,
 * so there are two such clocks to watch. The engine's is warmed by the write
 * hook — every transfer, mint and burn on an attached token calls it — so a token in use
 * keeps its engine alive; the exposure is a token that goes quiet.
 */
export async function readInstance(ctx: Ctx, engine: string): Promise<InstanceState> {
  const { present, liveUntilLedgerSeq, storage } = await readInstanceStorage(ctx, engine);
  if (!present) return { present: false };
  return {
    present: true,
    liveUntilLedgerSeq,
    snapshotCount: storage.SnapshotCount === undefined ? undefined : Number(storage.SnapshotCount),
    supplyCursor: decodeCursor(storage.SupplyCursor),
    rawSupplyCursor: storage.SupplyCursor,
  };
}

export interface KeySet {
  /** In refresh order: registry (eligible first), then cursors, then entries. */
  keys: TrackedKey[];
  registry: Registry;
  instance: InstanceState;
  cursors: Map<string, EntryState & { cursor?: Cursor }>;
  /** Accounts whose cursor read absent — reported, never silently skipped. */
  cursorAbsent: string[];
}

/**
 * Every persistent key the refresh obligation covers, in the order it must be
 * walked.
 *
 * **These are the *engine's* keys.** Items 15-20 live outside `cmtat-token`,
 * so `engine` here is the snapshot engine's contract id and never the token's. Pointed at a token this function finds `snapshot_count`
 * absent, returns an empty key set, and every caller reports a clean run having
 * extended nothing — which is why [`resolveDeployment`] refuses to guess.
 *
 * Order is not cosmetic. The registry goes first with the **eligible slot
 * first within it**, because that slot is read by the write path's step-1 walk
 * on *every balance change* — an archived registry slot fails transfers, not
 * merely historical queries, and the slot at risk *for transfers* is the
 * eligible one on a token that had a snapshot long ago and has scheduled
 * nothing since. A token that keeps scheduling stays warm by accident; a token
 * that stopped does not.
 *
 * **The whole registry is swept, not just that slot, and the reason is a second
 * one.** `first_pending_index` and `locate` are binary searches over the entire
 * `0..N-1` range, so their first probe is the *middle* slot — historical, cold,
 * touched by no transfer. They gate `schedule_snapshot`, `snapshot_exists`,
 * reschedule and unschedule; and the distribution vault calls `snapshot_exists`
 * from both `open_claims` and `reclaim`. So one archived cold slot stops
 * scheduling and stops every dividend, while transfers keep working and
 * monitoring keeps reporting health.
 *
 * That is the trap in the sentence above: reasoning only about transfers makes
 * the cold middle look skippable, and the cold middle is what gates the money.
 * Do not narrow this sweep.
 *
 * Cursors come next, because an archived cursor makes an account's whole
 * history undiscoverable. Entries come last: each one costs someone a restore
 * before they can read, which is the mild failure.
 */
export async function buildKeySet(ctx: Ctx, engine: string, index: TokenIndex): Promise<KeySet> {
  // **The instance is read first, and the order is load-bearing.**
  //
  // `readInstance` is a raw `getLedgerEntries` call and reports an archived
  // instance as `present: false`. `readRegistry` refuses an unreadable instance
  // outright — it throws rather than return an empty registry.
  //
  // With the reads the other way round, the "instance ARCHIVED — the whole
  // contract is unreadable" branches in `refresh` and `status` would be
  // unreachable: `readRegistry` would throw first, and the operator would get a
  // stack trace from the top-level handler instead of the one diagnosis that
  // tells them what is wrong.
  const instance = await readInstance(ctx, engine);
  if (!instance.present) {
    return {
      keys: [],
      registry: {
        all: [],
        pending: [],
        count: 0,
        archived: [],
        candidates: [],
        eligible: undefined,
        eligibleUncertain: false,
      },
      instance,
      cursors: new Map(),
      cursorAbsent: [],
    };
  }

  const registry = await readRegistry(ctx, engine, instance.snapshotCount);
  const accounts = Object.keys(index.accounts).sort();
  const cursors = await readAccountCursors(ctx, engine, accounts);

  const keys: TrackedKey[] = [];

  // Registry tier. The slots that could be the eligible one go first — by
  // `candidates`, not by `archived`: an archived slot the derivation proves
  // cannot be eligible is still worth restoring, but it is not what an operator
  // should be looking at while transfers are failing.
  const order: number[] = [];
  order.push(...registry.candidates);
  if (registry.eligible !== undefined && !order.includes(registry.eligible)) {
    order.push(registry.eligible);
  }
  for (let i = 0; i < registry.count; i += 1) {
    if (!order.includes(i)) order.push(i);
  }
  for (const i of order) {
    const isEligible = i === registry.eligible;
    const isCandidate = registry.candidates.includes(i);
    const suffix = isEligible
      ? registry.eligibleUncertain
        ? ' [eligible?]'
        : ' [eligible]'
      : isCandidate
        ? ' [possibly eligible]'
        : '';
    keys.push({
      tier: 'registry',
      label: `SnapshotTime(${i})${suffix}`,
      key: snapshotTimeKey(engine, i),
    });
  }

  // Cursor tier.
  for (const a of accounts) {
    keys.push({
      tier: 'cursor',
      label: `AccountCursor(${short(a)})`,
      key: accountCursorKey(engine, a),
    });
  }

  // Entry tier. `k_next` comes from the live cursor when it is readable and
  // from the index's cached copy when it is not — which is the case the cache
  // exists for: a cursor that has archived can no longer say how many entries
  // its account has, and without a number those entries cannot be named.
  const cursorAbsent: string[] = [];
  for (const a of accounts) {
    const state = cursors.get(a);
    const live = state?.cursor?.kNext;
    const cached = index.accounts[a]?.kNext ?? 0;
    if (!state?.present) cursorAbsent.push(a);
    const kNext = live ?? cached;
    for (let k = 0; k < kNext; k += 1) {
      keys.push({
        tier: 'entry',
        label: `AccountEntry(${short(a)}, ${k})`,
        key: accountEntryKey(engine, a, k),
      });
    }
  }

  const supplyK = instance.supplyCursor?.kNext ?? 0;
  for (let k = 0; k < supplyK; k += 1) {
    keys.push({ tier: 'entry', label: `SupplyEntry(${k})`, key: supplyEntryKey(engine, k) });
  }

  return { keys, registry, instance, cursors, cursorAbsent };
}

export function short(account: string): string {
  return `${account.slice(0, 5)}…${account.slice(-4)}`;
}

/** Token events that name an account whose balance changed. */
const MOVER_TOPICS = new Set(['transfer', 'mint', 'burn', 'clawback']);

/**
 * Token events that name an account whose freeze state changed. Recorded in
 * `freezeAccounts`, not as movers: a freeze moves no balance and writes no
 * snapshot entry (`freezes.ts`).
 */
const FREEZE_TOPICS = new Set(['address_frozen', 'tokens_frozen', 'tokens_unfrozen']);

export interface ScanResult {
  observed: number;
  newAccounts: number;
  fromLedger: number;
  throughLedger: number;
}

/**
 * Fold event history into the index.
 *
 * Filters by contract rather than by topic, and classifies client-side. A topic
 * filter would be cheaper, but every account this misses is a dormant holder
 * whose entitlement evidence stops being refreshed — and the cost of that is
 * not symmetric with the cost of reading some extra events.
 *
 * Checks `startLedger` against the window the RPC reports before trusting any
 * page, rather than relying on the node to object. Relying on the RPC choosing
 * to error would leave `index-cmd` presenting *any* failure as probably a
 * retention problem. `getEvents` returns `oldestLedger` on every page, so the
 * window is knowable rather than guessable.
 */
export async function scanEvents(
  ctx: Ctx,
  token: string,
  startLedger: number,
  index: TokenIndex,
): Promise<ScanResult> {
  const before = Object.keys(index.accounts).length;
  let observed = 0;
  let cursor: string | undefined;
  let through = startLedger;
  let latest = (await ctx.server.getLatestLedger()).sequence;
  let pageCount = 0;

  for (;;) {
    const req = cursor
      ? ({
          filters: [{ type: 'contract' as const, contractIds: [token] }],
          cursor,
          limit: 200,
        } as never)
      : ({
          filters: [{ type: 'contract' as const, contractIds: [token] }],
          startLedger,
          limit: 200,
        } as never);

    const page = await ctx.server.getEvents(req);
    latest = page.latestLedger ?? latest;

    // The window, straight from the node. An out-of-window start is a real
    // incident — it means the index has fallen behind RPC retention and only an
    // archive replay can close the gap — so it must not be softened into a
    // partial scan that reports success.
    // **First page only.** The window advances while a long scan runs, so
    // re-checking a fixed `startLedger` against each page would throw
    // mid-scan even though page one already proved the start was in-window —
    // and the caller would discard every account found so far while reporting
    // it as a retention failure. Once the start is proven in-window, the
    // window moving is not evidence of a gap in what was already read.
    const oldest = pageCount === 0 ? (page as { oldestLedger?: number }).oldestLedger : undefined;
    pageCount += 1;
    if (oldest !== undefined && startLedger < oldest) {
      throw new Error(
        `ledger ${startLedger} is outside this RPC's event retention window, which begins at ` +
          `${oldest}. Scanning from here would silently cover only part of the history. ` +
          `Rebuild from an archive source (Hubble, Galexie, a captive-core replay).`,
      );
    }

    for (const ev of page.events ?? []) {
      const topics = ev.topic ?? [];
      if (topics.length === 0) continue;
      let head: unknown;
      try {
        head = scValToNative(topics[0]);
      } catch {
        continue;
      }
      if (typeof head !== 'string') continue;
      if (head === 'constructed') {
        // The token's deployment: a freeze record from here is complete
        // (`TokenIndex.deployedAtLedger`).
        index.deployedAtLedger = ev.ledger;
        through = Math.max(through, ev.ledger);
        continue;
      }
      if (FREEZE_TOPICS.has(head)) {
        // `["address_frozen", account, frozen]` and `["tokens_*", account]`,
        // data `{ amount, total }` (`events.rs`). A no-op on an index without a
        // freeze record; see `TokenIndex.freezeAccounts`.
        const account = topics[1] ? addressFromTopic(topics[1]) : undefined;
        if (!account && index.freezeAccounts) {
          // No account to file it under: kept by ledger, so the check reports
          // it rather than the record silently missing it.
          const at = new Set(index.undecodedFreezeAt ?? []).add(ev.ledger);
          index.undecodedFreezeAt = [...at].sort((x, y) => x - y);
        }
        if (account) {
          observeFreeze(
            index,
            account,
            ev.ledger,
            head === 'address_frozen'
              ? { frozen: boolOf(topics[2]) }
              : { frozenTokens: totalOf((ev as { value?: xdr.ScVal }).value) },
          );
        }
        through = Math.max(through, ev.ledger);
        continue;
      }
      if (!MOVER_TOPICS.has(head)) continue;

      for (const t of topics.slice(1)) {
        const account = addressFromTopic(t);
        if (!account) continue;
        observe(index, account, ev.ledger);
        observed += 1;
      }
      through = Math.max(through, ev.ledger);
    }

    // **Do not stop on an empty page.** The RPC bounds how many ledgers it will
    // scan per request, so a page with zero matching events but a live cursor
    // means "nothing in *this window*", not "nothing left" — a contract whose
    // first activity is beyond the first window would otherwise index as empty.
    //
    // So paginate until the cursor reaches the head, and treat a cursor that
    // fails to advance as the terminating condition rather than looping forever.
    const nextLedger = ledgerOfCursor(page.cursor);
    if (nextLedger !== undefined) through = Math.max(through, nextLedger);

    // **Only the third condition may claim coverage to the chain head.**
    //
    // If the RPC returns an empty cursor, or echoes the requested one back, at
    // some ledger X far short of head, the scan stops at X. Recording
    // `scannedThroughLedger = latest` there would have the next run resume at
    // `latest`, so (X, latest] would be scanned by *no* run, ever — while the
    // command printed `ledgers A..latest` and exited ok. Every account whose
    // only activity fell in that window would be permanently missing, which is
    // the dormant-holder loss this file exists to prevent.
    if (nextLedger !== undefined && nextLedger >= latest) {
      through = Math.max(through, latest);
      break;
    }
    if (!page.cursor || page.cursor === cursor) {
      // Stopped early. `through` keeps whatever the cursor last proved, so the
      // next run resumes from there rather than from a head we never reached.
      console.log(
        `note: the event scan stopped at ledger ${through} without reaching head (${latest}). ` +
          `Coverage is recorded to ${through}; re-run to continue.`,
      );
      break;
    }
    cursor = page.cursor;
  }

  index.scannedThroughLedger = through;
  index.scannedFromLedger = Math.min(index.scannedFromLedger, startLedger);

  return {
    observed,
    newAccounts: Object.keys(index.accounts).length - before,
    fromLedger: startLedger,
    throughLedger: through,
  };
}

/**
 * The ledger a paging cursor points at.
 *
 * The cursor is `"<toid>-<eventIndex>"`, and the TOID packs the ledger sequence
 * in its high 32 bits. It exceeds `Number.MAX_SAFE_INTEGER`, so it must be
 * parsed as a `BigInt` — reading it as a `Number` silently loses precision and
 * yields a ledger that drifts, which would make the loop's termination test
 * wrong rather than merely imprecise.
 */
function ledgerOfCursor(cursor: string | undefined): number | undefined {
  if (!cursor) return undefined;
  const [toid] = cursor.split('-');
  try {
    return Number(BigInt(toid) >> 32n);
  } catch {
    // **Throw rather than return `undefined`.** The loop's head test is
    // `nextLedger !== undefined && nextLedger >= latest`, and `through`
    // advances only on a parsed ledger, so an unparsed cursor would leave the
    // scan unable to say how far it reached. If the cursor format ever changes,
    // that must surface as a loud failure, not as a scan that runs without
    // recording its coverage.
    throw new Error(
      `unrecognised event cursor '${cursor}': cannot tell how far the scan reached, ` +
        `so the account index would be silently incomplete. This needs a code fix.`,
    );
  }
}

function boolOf(v: xdr.ScVal | undefined): boolean | undefined {
  try {
    const native = v ? scValToNative(v) : undefined;
    return typeof native === 'boolean' ? native : undefined;
  } catch {
    return undefined;
  }
}

/** The `total` of a `tokens_frozen` / `tokens_unfrozen` event's data map. */
function totalOf(v: xdr.ScVal | undefined): string | undefined {
  try {
    const total = v ? (scValToNative(v) as { total?: unknown }).total : undefined;
    return typeof total === 'bigint' || typeof total === 'number' ? String(total) : undefined;
  } catch {
    return undefined;
  }
}

function addressFromTopic(topic: xdr.ScVal): string | undefined {
  try {
    const native = scValToNative(topic);
    if (typeof native === 'string' && (native.startsWith('G') || native.startsWith('C'))) {
      return native;
    }
    if (native instanceof Address) return native.toString();
  } catch {
    return undefined;
  }
  return undefined;
}
