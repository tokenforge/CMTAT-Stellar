// The persisted account index.
//
// # Why this file exists at all
//
// The snapshot engine stores one entry per account move, keyed `AccountEntry(A, k)`
// with `k` running `0..k_next-1` from `AccountCursor(A)`. Every one of those
// keys is derivable — *given `A`*. Nothing on-chain yields the set of `A`.
//
// Soroban has no storage enumeration, so the contract cannot list its own keys;
// there is no holder registry, and that is a deliberate choice rather than a
// platform limit (`reference-divergence.md` D-15); and `AccountCursor(A)` is
// only readable by someone who already has `A`. The set of accounts that have
// ever moved is recoverable from **event history** and from nowhere else.
//
// Soroban RPC retains events for a window far shorter than the monthly refresh
// cycle, let alone the life of the instrument. So the tool has to keep the set
// itself, incrementally, and the consequence is plain: **losing this file is
// an incident, not an inconvenience.** It is rebuildable only from an
// archive source — Hubble, Galexie, a captive-core replay — never from RPC.
//
// The failure it exists to prevent: a tool that rebuilds its set from RPC on
// every run silently refreshes only *recent* movers, and the accounts it misses
// are dormant holders — the population nobody watches,
// and the one whose entitlement evidence is worth the most.
//
// # What it is not
//
// **There is no on-chain cross-check for the account side.** `snapshot_count`
// and the supply cursor bound what the index should contain for total supply;
// nothing bounds it for accounts. This file cannot be validated, only kept. The
// commands say so in their output rather than implying otherwise.

import fs from 'fs';
import path from 'path';

import { REPO_ROOT } from './config';

export const STATE_DIR = path.join(REPO_ROOT, 'tools/cli/state');

/** What the last freeze events naming one account imply. */
export interface FreezeRecord {
  /** Ledger of the last freeze event naming the account. */
  ledger: number;
  /** From the last `address_frozen` event read; absent if there was none. */
  frozen?: boolean;
  /** Ledger of the `address_frozen` event `frozen` comes from. */
  frozenAt?: number;
  /**
   * The frozen amount after the last `tokens_frozen` / `tokens_unfrozen`
   * event read, as a decimal string (an `i128` does not survive JSON as a
   * number); absent if there was none.
   */
  frozenTokens?: string;
  /** Ledger of the event `frozenTokens` comes from. */
  frozenTokensAt?: number;
  /**
   * Ledger of an `address_frozen` event, later than `frozenAt`, whose state
   * could not be decoded. `frozen` is then the state before it, which the
   * token's reads may rightly contradict, so `checkFreezes` reports this
   * instead of comparing.
   */
  unreadFrozenAt?: number;
  /** The same, for a `tokens_frozen` / `tokens_unfrozen` event's total. */
  unreadTokensAt?: number;
}

/** What the index knows about one account. */
export interface AccountRecord {
  /**
   * Last-known `k_next` from `AccountCursor(A)`.
   *
   * Cached rather than always re-read, because it is what makes the index
   * survive the failure it is designed for: if an account's cursor archives,
   * the cursor can no longer tell us how many entries that account has, and
   * without this number `AccountEntry(A, k)` becomes unenumerable: that
   * account's entire history is undiscoverable until it is restored.
   * With it, the entries can still be named, extended and restored.
   */
  kNext: number;
  /**
   * Last-known `last_covers_up_to` from the same cursor, as a decimal **string**.
   *
   * A `u64` does not survive JSON as a number — `JSON.parse` yields a `number`
   * and silently loses precision above 2^53. Stored as a string so the on-disk
   * index is exact, and parsed back with `BigInt`.
   */
  lastCoversUpTo: string;
  /** Ledger at which this account was first seen in an event. */
  firstSeenLedger: number;
  /** Ledger at which this account was last seen in an event. */
  lastSeenLedger: number;
}

export interface TokenIndex {
  token: string;
  network: string;
  /**
   * The earliest ledger event history has been folded in from.
   *
   * Accounts that moved *before* this and never since are **not in this index
   * and cannot be discovered from RPC.** This number is the honest statement of
   * how far back the index's claim extends, and `status` prints it for that
   * reason.
   */
  scannedFromLedger: number;
  /** The latest ledger folded in. The next incremental scan resumes here. */
  scannedThroughLedger: number;
  accounts: Record<string, AccountRecord>;
  /**
   * The snapshot engine this index was last refreshed against.
   *
   * Recorded, not used to *locate* anything — the engine is resolved from the
   * token (or `--engine`) on every run. It is here so that a **replacement** is
   * noticed: the account set stays valid across one, since it is derived from
   * the token's events, but the keys it names live in whichever engine is
   * attached now. Refreshing after a replacement extends the new engine's keys
   * and leaves the old one's to archive, which may be exactly right or exactly
   * wrong depending on whether that history is still wanted. Either way the
   * operator should be told, not left to infer it.
   *
   * ⚠ **Optional and not reflected in `version`, deliberately, against the rule
   * below.** The rule exists so a stale file fails loudly rather than being read
   * with the wrong shape. This field is additive and optional — a file without
   * it parses correctly and simply has no previous engine to compare against.
   * A bump would force every operator to rebuild an index that is an incident
   * to lose, to gain nothing. The next non-additive change bumps to 3.
   */
  engine?: string;
  /**
   * Every account a freeze event has named, with the freeze state the last
   * such event implies, so `refresh` can keep its freeze entries alive and
   * notice when the token disagrees (`freezes.ts`). Nothing on-chain lists
   * frozen addresses, as nothing lists holders.
   *
   * Optional and not reflected in `version`, as `engine` is not. An index
   * without it has no freeze coverage, and adding the field on a resumed scan
   * would claim coverage for ledgers scanned without it — so only a scan of the
   * whole range keeps it: a new index, or `index
   * --from-ledger` at or before `scannedFromLedger` that reaches the earlier
   * `scannedThroughLedger` ({@link beginFreezeRecord},
   * {@link settleFreezeRecord}). `refresh` reports an index without it rather
   * than reading its absence as "nothing frozen".
   */
  freezeAccounts?: Record<string, FreezeRecord>;
  /**
   * The ledger of the token's `constructed` event, once a scan has seen it. A
   * freeze record is complete only with it: a frozen address can neither send
   * nor receive, so a freeze set before the index's coverage began appears in
   * no event the index saw. Optional and additive, as `freezeAccounts` is.
   */
  deployedAtLedger?: number;
  /**
   * Ledgers of freeze events whose account the index could not decode, so
   * that no record holds them; `checkFreezes` reports each. Optional and
   * additive, as `freezeAccounts` is.
   */
  undecodedFreezeAt?: number[];
  updatedAt: string;
  /** Bumped if the on-disk shape ever changes, so a stale file fails loudly. */
  version: 2;
}

function statePath(network: string, token: string, override?: string): string {
  if (override) return override;
  return path.join(STATE_DIR, `${network}-${token}.json`);
}

export function loadIndex(
  network: string,
  token: string,
  override?: string,
): TokenIndex | undefined {
  const file = statePath(network, token, override);
  if (!fs.existsSync(file)) return undefined;
  const parsed = JSON.parse(fs.readFileSync(file, 'utf8')) as TokenIndex;

  // Format version 1 stores `lastCoversUpTo` as a JSON number, version 2 as a
  // decimal string, because a `u64` does not survive `JSON.parse` intact above
  // 2^53. A version 1 file is converted in place rather than rejected: the
  // field is re-derived on the next refresh anyway, and rebuilding an index is
  // costly to an operator.
  const version = (parsed as { version?: number }).version;
  if (version === 1) {
    for (const rec of Object.values(parsed.accounts ?? {})) {
      rec.lastCoversUpTo = String(rec.lastCoversUpTo ?? '0');
    }
    parsed.version = 2;
  } else if (version !== 2) {
    throw new Error(`${file}: unrecognised index version ${version}`);
  }

  // `--state <path>` lets a caller name any file, so the file's own idea of
  // what it describes has to be checked against what was asked for. Loading a
  // mismatched index is not a harmless mistake: `buildKeySet` takes the *keys*
  // from the requested token but the *account set* from this file, so `refresh`
  // would report success while extending an unrelated population — and `index`
  // would fold this token's accounts into the wrong file and overwrite its
  // ledger range, destroying that file's coverage claim too.
  if (parsed.token !== token || parsed.network !== network) {
    throw new Error(
      `${file} describes ${parsed.network}/${parsed.token}, but ${network}/${token} was requested. ` +
        `Refusing to use it: refreshing from the wrong index extends the wrong accounts and ` +
        `reports success.`,
    );
  }
  return parsed;
}

export function saveIndex(index: TokenIndex, override?: string): string {
  const file = statePath(index.network, index.token, override);
  fs.mkdirSync(path.dirname(file), { recursive: true });
  index.updatedAt = new Date().toISOString();
  // Write to a sibling and rename, so an interrupted write cannot truncate the
  // one artifact from which entitlement evidence can be found. The rename is
  // atomic within a filesystem; the temp file sits beside the target to keep it
  // there.
  // A unique temp name, so two writers can never interleave into one scratch
  // file and publish a blend — the lock makes that unreachable today, but the
  // temp name should not be the only thing standing between them.
  const tmp = `${file}.${process.pid}.tmp`;
  try {
    writeThenRename(tmp, file, JSON.stringify(index, null, 2) + '\n');
  } catch (err) {
    // Do not leave a scratch file behind on a failed save. Its name does not
    // match `state/*.json`, so a leaked one shows up in `git status` as an
    // untracked file nobody can explain.
    try {
      fs.unlinkSync(tmp);
    } catch {
      /* never created, or already gone */
    }
    throw err;
  }
  return file;
}

function writeThenRename(tmp: string, file: string, contents: string): void {
  const fd = fs.openSync(tmp, 'w');
  try {
    fs.writeFileSync(fd, contents);
    // Without this the rename can be durable while the contents are not, so a
    // crash could publish a truncated index. Three lines, on the one artifact
    // that cannot be rebuilt from RPC.
    fs.fsyncSync(fd);
  } finally {
    fs.closeSync(fd);
  }
  fs.renameSync(tmp, file);
  try {
    const dir = fs.openSync(path.dirname(file), 'r');
    fs.fsyncSync(dir);
    fs.closeSync(dir);
  } catch {
    // Directory fsync is not portable everywhere; the file fsync above is the
    // part that matters.
  }
}

export function emptyIndex(network: string, token: string, fromLedger: number): TokenIndex {
  return {
    token,
    network,
    scannedFromLedger: fromLedger,
    scannedThroughLedger: fromLedger,
    accounts: {},
    freezeAccounts: {},
    updatedAt: new Date().toISOString(),
    version: 2,
  };
}

/** Fold one observed account/ledger pair into the index. */
export function observe(index: TokenIndex, account: string, ledger: number): void {
  const existing = index.accounts[account];
  if (!existing) {
    index.accounts[account] = {
      kNext: 0,
      lastCoversUpTo: '0',
      firstSeenLedger: ledger,
      lastSeenLedger: ledger,
    };
    return;
  }
  existing.firstSeenLedger = Math.min(existing.firstSeenLedger, ledger);
  existing.lastSeenLedger = Math.max(existing.lastSeenLedger, ledger);
}

/**
 * Fold one freeze event into the index's freeze record. Events arrive in ledger
 * order, so a later one overrides an earlier one, and an event older than what
 * the record holds **for its own kind** never does. Per kind, not per record:
 * a rebuild from the token's deployment (`index --from-ledger`) folds older
 * events into a record that already holds later ones, and an older
 * `address_frozen` must still fill a record that so far has only an amount.
 * A no-op on an index without a freeze record.
 *
 * `update` carries the state the event decoded to, `undefined` when it could
 * not be decoded. That keeps the earlier state and marks it unread
 * (`unreadFrozenAt`, `unreadTokensAt`) rather than erasing it, and a later
 * event of the same kind that decodes clears the mark.
 */
export function observeFreeze(
  index: TokenIndex,
  account: string,
  ledger: number,
  update: { frozen: boolean | undefined } | { frozenTokens: string | undefined },
): void {
  if (!index.freezeAccounts) return;
  const rec = index.freezeAccounts[account] ?? { ledger };
  // The ledger this kind's state is from. A record without the per-kind
  // ledgers has only `ledger`, which then bounds both kinds.
  const latest = (at: number | undefined, unread: number | undefined, held: boolean) =>
    Math.max(at ?? (held ? rec.ledger : -1), unread ?? -1);
  const kindLedger =
    'frozen' in update
      ? latest(rec.frozenAt, rec.unreadFrozenAt, rec.frozen !== undefined)
      : latest(rec.frozenTokensAt, rec.unreadTokensAt, rec.frozenTokens !== undefined);
  if (ledger < kindLedger) return;
  const next: FreezeRecord = { ...rec, ledger: Math.max(rec.ledger, ledger) };
  if ('frozen' in update) {
    if (update.frozen === undefined) next.unreadFrozenAt = ledger;
    else {
      next.frozen = update.frozen;
      next.frozenAt = ledger;
      delete next.unreadFrozenAt;
    }
  } else if (update.frozenTokens === undefined) next.unreadTokensAt = ledger;
  else {
    next.frozenTokens = update.frozenTokens;
    next.frozenTokensAt = ledger;
    delete next.unreadTokensAt;
  }
  index.freezeAccounts[account] = next;
}

/**
 * Start a freeze record on an index that has none, when a scan from `start`
 * covers its whole range. Returns whether it did; the caller then settles it
 * with {@link settleFreezeRecord} once the scan has ended.
 */
export function beginFreezeRecord(index: TokenIndex, start: number): boolean {
  if (index.freezeAccounts || start > index.scannedFromLedger) return false;
  index.freezeAccounts = {};
  return true;
}

/**
 * Settle the freeze record once a scan has ended. A record
 * {@link beginFreezeRecord} started is kept only if the scan reached
 * `previousThrough`, the end of the index's coverage before it: a scan that
 * failed (`reached` undefined) or stopped short would otherwise leave a record
 * with a hole the next resumed scan never fills, since it resumes from the
 * earlier `scannedThroughLedger`. A record that existed before is put back as
 * `before` held it when the scan failed. A rebuild folds older events into it,
 * and one that fails part-way through a ledger can leave that ledger's earlier
 * event standing over the later one it never reached, which no resumed scan
 * corrects, since it starts after that ledger. A failed resumed scan loses
 * nothing by this: the next one reads the same ledgers again. Returns whether
 * a record begun by this scan was kept.
 */
export function settleFreezeRecord(
  index: TokenIndex,
  began: boolean,
  reached: number | undefined,
  previousThrough: number,
  before: Record<string, FreezeRecord> | undefined,
): boolean {
  if (!began) {
    if (reached === undefined) index.freezeAccounts = before;
    return true;
  }
  if (reached !== undefined && reached >= previousThrough) return true;
  delete index.freezeAccounts;
  return false;
}

export function accountsOf(index: TokenIndex): string[] {
  return Object.keys(index.accounts).sort();
}

/**
 * Run `body` holding an exclusive lock on this token's index file.
 *
 * `saveIndex` is already crash-safe — it writes a sibling and renames, so an
 * interrupted write cannot truncate the file. What it cannot prevent is a **lost
 * update**: two `index` runs both read the same state, both scan, and the second
 * rename silently discards whatever the first discovered. For a file that is an
 * incident to lose, and which cannot be validated against anything on-chain,
 * losing half of it quietly is the wrong failure.
 *
 * `wx` is the whole mechanism: `open` with `O_CREAT | O_EXCL` fails if the file
 * exists, atomically, which is exactly a mutex. The lock records who holds it so
 * a stale one after a crash can be identified and removed by hand rather than
 * guessed at.
 */
export async function withIndexLock<T>(
  network: string,
  token: string,
  override: string | undefined,
  body: () => Promise<T>,
): Promise<T> {
  const lockFile = `${statePath(network, token, override)}.lock`;
  fs.mkdirSync(path.dirname(lockFile), { recursive: true });

  let fd: number;
  try {
    fd = fs.openSync(lockFile, 'wx');
  } catch (err) {
    if ((err as NodeJS.ErrnoException).code === 'EEXIST') {
      const held = readLock(lockFile);
      const alive = held.pid !== undefined && isRunning(held.pid);
      throw new Error(
        `${lockFile} is held by ${held.text}.\n` +
          (alive
            ? `That process is still running. Wait for it to finish.`
            : `That process is NOT running, so the lock is stale — most likely a run that was ` +
              `interrupted.\n` +
              `Delete the lock file to continue:\n  rm ${lockFile}`) +
          `\nThe lock is never removed on a timer: a lock that expired on its own would let two ` +
          `runs\noverlap on the one file whose loss is an incident.`,
      );
    }
    throw err;
  }

  // **No signal handler, deliberately.** Releasing the lock on SIGINT/SIGTERM
  // and re-raising would spare a stale lock after a Ctrl-C, but
  // `process.kill(process.pid, sig)` only *queues* the signal: execution
  // continues for a short window in which `body()` is still running with the
  // lock already unlinked — and for `refresh`, `body()` calls `saveIndex`. That
  // is the exact lost update the lock exists to prevent, narrowed to a
  // millisecond rather than removed.
  //
  // Convenience is not worth the defect. A lock left by an interrupted run is
  // *diagnosable* instead: the pid is recorded, and the holder check below
  // tells the operator whether that process is still alive and what to do if
  // it is not.
  try {
    fs.writeSync(fd, `pid ${process.pid} since ${new Date().toISOString()}\n`);
    return await body();
  } finally {
    fs.closeSync(fd);
    try {
      fs.unlinkSync(lockFile);
    } catch {
      /* already gone */
    }
  }
}

function readLock(file: string): { text: string; pid?: number } {
  try {
    const text = fs.readFileSync(file, 'utf8').trim();
    const m = /^pid (\d+)/.exec(text);
    return { text, pid: m ? Number(m[1]) : undefined };
  } catch {
    return { text: '(unreadable)' };
  }
}

/** Signal 0 tests for existence without delivering anything. */
function isRunning(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (err) {
    return (err as NodeJS.ErrnoException).code === 'EPERM';
  }
}

/**
 * Warn when the engine has changed under an existing index.
 *
 * Deliberately a warning and not an error. A replacement is legitimate — it is
 * the only escape from an unreachable engine (divergence D-53) — and refusing
 * to run would leave an operator unable to refresh the engine they have just
 * moved to. What must not happen is the change passing unremarked.
 */
export function noteEngine(index: TokenIndex, engine: string): string | undefined {
  const previous = index.engine;
  index.engine = engine;
  if (previous && previous !== engine) {
    return (
      `the snapshot engine changed since this index was last written:\n` +
      `  was  ${previous}\n` +
      `  now  ${engine}\n` +
      `The account set is still valid — it comes from the token's events — but the keys\n` +
      `refreshed below are the new engine's. The previous engine's history is not\n` +
      `extended by this run and will archive unless it is refreshed with --engine.`
    );
  }
  return undefined;
}
