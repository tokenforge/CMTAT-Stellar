// `cmtat-cli refresh` — extend the TTL of every key the snapshot obligation
// covers.
//
// Getting it wrong destroys entitlement evidence. Not the code — the code
// below is a loop over `ExtendFootprintTTLOp`. The consequence is that the
// loop must be given the right **set** of keys, and the right set is not
// derivable from the chain. That is why this command refuses to run without an
// index rather than refreshing whatever it can find.

import { Keypair } from '@stellar/stellar-sdk';

import {
  describeLife,
  describeReferenceIssue,
  describeUnsupportedSet,
  discoverContracts,
  lifeExpired,
  partitionUnsupported,
  readContractLives,
  readReferenceLives,
  referenceIssue,
  restoreHint,
} from '../contracts';
import { NetworkConfig } from '../config';
import {
  DAY_IN_LEDGERS,
  MAX_BATCH,
  SNAPSHOT_EXTEND_LEDGERS,
  TrackedKey,
  extendTtl,
  classifyKey,
  headroom,
  instanceKey,
  partitionKeys,
  readEntries,
} from '../ledger';
import { signerFrom } from '../keys';
import { Ctx, connect, errorText, extendCodeTtl } from '../rpc';
import { checkFreezes } from '../freezes';
import { checkRoles } from '../roles';
import { buildKeySet, resolveDeployment } from '../snapshot';
import { noteEngine, loadIndex, saveIndex, withIndexLock } from '../state';

/**
 * Refresh anything with less than this left. Matches the snapshot engine's own
 * `SNAPSHOT_THRESHOLD` (`contracts/snapshot-engine/src/storage.rs`), so a refreshed entry and a freshly written one sit
 * on the same cadence rather than drifting into two.
 *
 * Overridable with `--threshold`, because the runbook's recommended cadence is
 * deliberately *more* frequent than the obligation requires: the tool's TTLs
 * are 120 days, and a monthly cycle leaves three chances to notice a missed
 * run. An operator refreshing on a fixed calendar wants every key extended on
 * the day they run, not only the ones already inside 90 days.
 */
const DEFAULT_THRESHOLD_DAYS = 90;

export interface RefreshOpts {
  token: string;
  /**
   * The snapshot engine. Omit to read it from the token.
   *
   * Pass it explicitly when an engine has been **replaced**: the token points
   * at the new one, while the old one's keys still need extending for as long
   * as its history is being kept.
   */
  engine?: string;
  dryRun?: boolean;
  batch?: number;
  secret?: string;
  state?: string;
  /** Days of remaining headroom below which a key is refreshed. Default 90. */
  thresholdDays?: number;
  /** Other contracts of this deployment to keep alive. */
  contracts?: string[];
  /** The largest fee to offer for one transaction (`--max-fee`); default the u32 maximum. */
  maxFee?: bigint;
  /** External references checked by the operator, as `<contract>:<owner>:<tag hex>` (`--accept-reference`). */
  acceptReferences?: string[];
}

export async function refreshCommand(network: NetworkConfig, opts: RefreshOpts): Promise<number> {
  // `refresh` writes the index too — it folds each live cursor's `k_next` back
  // in, which is the cached value that rescues an account whose cursor later
  // archives. So it takes the same lock as `index`.
  try {
    // The contracts' own instance and code entries first, then the token's
    // role entries, both outside the index lock: they need no index and no
    // engine. Then the freeze entries, which read the index but do not write
    // it. A failure in any is reported and exits non-zero but must not stop
    // the parts after it.
    let contracts = 0;
    try {
      contracts = await refreshContracts(network, opts);
    } catch (err) {
      console.error(`contracts   FAILED — ${errorText(err)}\n`);
      contracts = 2;
    }
    let roles = 0;
    try {
      roles = await refreshRoles(network, opts);
    } catch (err) {
      console.error(`roles   FAILED — ${errorText(err)}\n`);
      roles = 2;
    }
    let freezes = 0;
    try {
      freezes = await refreshFreezes(network, opts);
    } catch (err) {
      console.error(`freezes FAILED — ${errorText(err)}\n`);
      freezes = 2;
    }
    const snapshots = await withIndexLock(network.name, opts.token, opts.state, () =>
      refreshBody(network, opts),
    );
    return Math.max(contracts, roles, freezes, snapshots);
  } catch (err) {
    console.error(errorText(err));
    return 2;
  }
}

async function refreshBody(network: NetworkConfig, opts: RefreshOpts): Promise<number> {
  const thresholdLedgers = (opts.thresholdDays ?? DEFAULT_THRESHOLD_DAYS) * DAY_IN_LEDGERS;
  const batch = Math.min(opts.batch ?? MAX_BATCH, MAX_BATCH);
  if (opts.batch !== undefined && opts.batch > MAX_BATCH) {
    console.log(
      `note: --batch ${opts.batch} capped at ${MAX_BATCH} (tx_max_disk_read_entries; ` +
        `ExtendFootprintTTLOp takes its entries in the read-only footprint)`,
    );
  }


  // A dry run needs no key, and the runbook makes it the documented first
  // execution — so do not demand one before we know whether we will submit.
  const signer = opts.dryRun ? undefined : signerFrom(opts.secret);
  const ctx = connect(network, signer ?? Keypair.random(), opts.maxFee);

  const latest = await ctx.server.getLatestLedger();
  const now = latest.sequence;

  // Keys come from the engine, events from the token, and neither address can
  // be silently wrong — see `resolveDeployment`.
  const deployment = await resolveDeployment(ctx, opts.token, opts.engine);
  if (!deployment.engine) {
    console.log(`token   ${opts.token}`);
    console.log(
      'engine  none attached — this token records no snapshots, so there is\n' +
        '        nothing for the refresh obligation to cover. That is a valid\n' +
        '        configuration, not a fault; if you expected one, check\n' +
        "        `snapshot_engine` on the token.",
    );
    return 0;
  }

  // A mismatched or unreadable index is an operator mistake, not a crash: it
  // gets the same clean exit-2 treatment as an unknown network rather than a
  // stack trace from the top-level handler.
  let index;
  try {
    index = loadIndex(network.name, opts.token, opts.state);
  } catch (err) {
    console.error(errorText(err));
    return 2;
  }
  if (!index) {
    console.error(
      `no index at ${network.name}-${opts.token}. Run 'cmtat-cli index --from-ledger N' first.\n` +
        `  Refreshing without one would extend the registry and nothing else — every account's\n` +
        `  entries would archive on schedule with the run reporting success.`,
    );
    return 2;
  }
  const engineChanged = noteEngine(index, deployment.engine);
  if (engineChanged) {
    console.log(`WARNING  ${engineChanged}\n`);
  }

  const set = await buildKeySet(ctx, deployment.engine, index);
  const states = await readEntries(
    ctx,
    set.keys.map((k) => k.key),
  );

  const stale: TrackedKey[] = [];
  const absent: TrackedKey[] = [];
  let warm = 0;
  let earliest: number | undefined;


  // Three outcomes, not two. `liveUntilLedgerSeq` is optional on a present
  // entry, and pushing such a key into `absent` would report it as a missed
  // refresh window AND exclude it from the extend set, which is the worst
  // pair: alarming about a key while declining to fix it. Extend it instead,
  // and count it separately.
  // The grouping is `partitionKeys`, not a loop here — see its doc comment for
  // why the *use* of the rule lives beside the rule.
  const part = partitionKeys(set.keys, states, now, thresholdLedgers);
  absent.push(...part.expired);
  stale.push(...part.stale);
  const unknownTtl = part.unknownTtl;
  warm = part.warm.length;
  earliest = part.earliest;

  console.log(`token   ${opts.token}`);
  console.log(
    `engine  ${deployment.engine}` +
      (deployment.source === 'token' ? '  (read from the token)' : '  (--engine)'),
  );
  console.log(`ledger  ${now}`);
  console.log(
    `keys    ${set.keys.length} tracked ` +
      `(registry ${count(set.keys, 'registry')}, cursors ${count(set.keys, 'cursor')}, ` +
      `entries ${count(set.keys, 'entry')})\n`,
  );

  // The instance is reported here and extended by `refreshContracts`. Its
  // contents (`snapshot_count`, `supply_cursor`) are not separately addressable
  // ledger entries, which is why the root set is a separate tier.
  if (!set.instance.present) {
    // Exit non-zero immediately. With the instance archived `buildKeySet`
    // returns no keys at all, so `absent` is empty and the ordinary exit
    // arithmetic below would report **success on a token nobody can read** —
    // the worst possible output from a command whose job is to notice exactly
    // this. Reported and returned here rather than falling through.
    console.log("instance  ARCHIVED — restore it first; the engine's whole state is unreadable,");
    console.log('          and while it is, the token cannot transfer either.');
    console.log(`          cmtat-cli restore --token ${opts.token} --engine ${deployment.engine} --extend`);
    console.log('\nNothing else can be checked until it is back: every entry point is failing,');
    console.log('and no key set can be derived from a contract that cannot be called.');
    return 1;
  } else {
    const h = (set.instance.liveUntilLedgerSeq ?? now) - now;
    console.log(
      `instance  ${days(h)} days — extended by the contracts part of this command; an\n` +
        `          attached engine also by every balance change on the token, a replaced one by nothing else.\n`,
    );
  }

  if (absent.length > 0) {
    console.log(
      `ALARM   ${absent.length} key(s) are past their TTL — a refresh window was missed.\n` +
        `        (Some may still read as present: TTL expiry and eviction are different events,\n` +
        `        and an extend on an expired entry is accepted but does nothing.)`,
    );
    for (const k of absent.slice(0, 20)) console.log(`          ${k.label}`);
    if (absent.length > 20) console.log(`          … and ${absent.length - 20} more`);
    const blind = set.cursorAbsent.filter((a) => (index.accounts[a]?.kNext ?? 0) === 0);
    if (blind.length > 0) {
      console.log(
        `\n        ⚠ ${blind.length} account(s) have an absent cursor AND no cached entry count, so\n` +
          `        NO entry keys were named for them at all — their history is outside this run\n` +
          `        entirely, not merely stale. Restore their cursors first:\n` +
          blind.slice(0, 10).map((a) => `          cmtat-cli restore --token <id> --account ${a}`).join('\n'),
      );
    }
    if (set.cursorAbsent.length > 0) {
      console.log(
        `\n        ${set.cursorAbsent.length} of these are account cursors. Their entry counts came\n` +
          `        from the index's cached k_next, so the entry keys listed above are what the index\n` +
          `        last knew — not what the chain currently confirms.`,
      );
    }
    console.log(`\n        Run 'cmtat-cli restore' before refreshing: an archived entry cannot be\n        extended, only restored and then extended.\n`);
  }

  if (unknownTtl.length > 0) {
    console.log(
      `note    ${unknownTtl.length} key(s) are present but reported no TTL; extending them anyway.`,
    );
  }
  console.log(`warm    ${warm} key(s) above the ${days(thresholdLedgers)}-day threshold`);
  console.log(`stale   ${stale.length} key(s) to extend`);
  if (earliest !== undefined) {
    console.log(`earliest TTL outstanding: ${days(earliest)} days`);
  }

  // **Fold the live cursors into the index before any early return.**
  //
  // This is the only writer of the cached `k_next` anywhere in the CLI. Placed
  // after the dry-run return or the "nothing to extend" return, it would never
  // run on a healthy cadence — every key warm, nothing stale — and the cache
  // would stay 0 forever. The cache exists precisely to name an account's
  // entries after its cursor archives, so it would be systematically empty
  // exactly when it is needed, and `buildKeySet` would then contribute **no
  // entry keys at all** for that account while `refresh` reported success.
  let cached = 0;
  for (const [addr, st] of set.cursors) {
    if (!st.cursor) continue;
    const rec = index.accounts[addr];
    if (!rec) continue;
    rec.kNext = st.cursor.kNext;
    rec.lastCoversUpTo = st.cursor.lastCoversUpTo.toString();
    cached += 1;
  }
  // A dry run reports and writes nothing. The flag is documented as "submit
  // nothing" and the runbook makes it the standard first execution, so an
  // operator reads it as read-only — mutating state/*.json under it would be a
  // surprise, even though the data written is accurate.
  if (cached > 0 && !opts.dryRun) saveIndex(index, opts.state);

  if (opts.dryRun) {
    console.log(`\nDRY RUN — nothing submitted. ${stale.length} extension(s) would be sent in ` +
      `${Math.ceil(stale.length / batch)} transaction(s).`);
    return absent.length > 0 ? 1 : 0;
  }

  if (stale.length === 0) {
    console.log('\nnothing to extend.');
    return absent.length > 0 ? 1 : 0;
  }

  // `--batch` still chunks here, because it is an operator-facing knob that can
  // be set BELOW the network limit; `extendTtl` enforces the network ceiling
  // underneath regardless, so neither can be got wrong from here.
  let sent = 0;
  let extended = 0;
  for (let i = 0; i < stale.length; i += batch) {
    const chunk = stale.slice(i, i + batch);
    const hashes = await extendTtl(
      ctx,
      chunk.map((k) => k.key),
      SNAPSHOT_EXTEND_LEDGERS,
      signer!,
    );
    sent += hashes.length;
    // Counted from what each transaction actually carried. Reporting
    // `stale.length` here would claim the full plan even on a run that covered
    // fewer keys.
    extended += chunk.length;
    for (const h of hashes) {
      console.log(`  ok  ${chunk.length} key(s) extended to ${days(SNAPSHOT_EXTEND_LEDGERS)} days  ${h}`);
    }
  }

  console.log(`\nextended ${extended} key(s) in ${sent} transaction(s).`);
  return absent.length > 0 ? 1 : 0;
}

/**
 * Extend the instance and code entries of every contract of the deployment
 * that is inside the threshold, one line per contract. An archived one
 * cannot be extended: it is reported, with exit 1, and `restore` brings it
 * back. Extending is the healthy cadence and exits 0, like the role part. A
 * contract whose executable is not a wasm hash has no code entry of its own to
 * extend: it is reported, with exit 2 unless it is an external reference
 * `acceptReferences` names, and every other contract is still extended (TA-6).
 */
export async function refreshContracts(network: NetworkConfig, opts: RefreshOpts): Promise<number> {
  const signer = opts.dryRun ? undefined : signerFrom(opts.secret);
  return refreshContractsWith(connect(network, signer ?? Keypair.random(), opts.maxFee), signer, opts);
}

/** {@link refreshContracts} against a given connection, so a test can supply one. */
export async function refreshContractsWith(
  ctx: Ctx,
  signer: Keypair | undefined,
  opts: RefreshOpts,
): Promise<number> {
  const thresholdLedgers = (opts.thresholdDays ?? DEFAULT_THRESHOLD_DAYS) * DAY_IN_LEDGERS;
  const now = (await ctx.server.getLatestLedger()).sequence;

  const unread: string[] = [];
  const lives = await readContractLives(
    ctx,
    await discoverContracts(ctx, opts.token, opts.contracts, unread, opts.engine),
  );
  // Accepted references are resolved before anything is reported, so their
  // tag and code count towards the archived and low checks below.
  const unsupported = partitionUnsupported(lives, opts.acceptReferences, unread.length > 0);
  await readReferenceLives(ctx, unsupported.known);
  for (const l of lives) console.log(`contract  ${describeLife(l, now)}`);
  for (const u of unread) console.log(`          NOT CHECKED  ${u}`);

  // Never below what an extension would reach: at a threshold above 120 days an
  // entry with more life than that would be "extended" to less, a no-op that
  // still pays the fee.
  const needs = (st: Parameters<typeof classifyKey>[0]) => {
    const v = classifyKey(st, now, thresholdLedgers);
    if (v === 'unknownTtl') return true;
    return v === 'stale' && (headroom(st, now) ?? 0) < SNAPSHOT_EXTEND_LEDGERS;
  };
  const instances = lives.filter((l) => needs(l.instance));
  const codes = lives.filter((l) => l.wasmHash && !l.codeSharedWith && l.code && needs(l.code));

  if (opts.dryRun) {
    console.log(
      `contracts DRY RUN — nothing submitted. ${instances.length} instance(s) and ` +
        `${codes.length} code entr${codes.length === 1 ? 'y' : 'ies'} would be extended.`,
    );
  } else {
    if (instances.length > 0) {
      const hashes = await extendTtl(
        ctx,
        instances.map((l) => instanceKey(l.id)),
        SNAPSHOT_EXTEND_LEDGERS,
        signer!,
      );
      for (const h of hashes) {
        console.log(`  ok  ${instances.length} instance(s) extended to ${days(SNAPSHOT_EXTEND_LEDGERS)} days  ${h}`);
      }
    }
    for (const l of codes) {
      await extendCodeTtl(ctx, l.wasmHash!, l.label, signer!, thresholdLedgers);
    }
  }

  const archived = lives.filter((l) => lifeExpired(l, now));
  for (const l of archived) console.log(`          ARCHIVED  ${l.label} ${l.id}`);
  if (archived.length > 0 || unread.length > 0) {
    console.log(`          run '${restoreHint(opts.token, opts.contracts, opts.engine)}'`);
  }
  for (const line of describeUnsupportedSet(unsupported, now)) console.log(`          ${line}`);
  const issues = unsupported.known.flatMap((l) => {
    const issue = referenceIssue(l, now);
    return issue ? [describeReferenceIssue(l, issue)] : [];
  });
  for (const line of issues) console.log(`          ${line}`);
  console.log('');
  if (unsupported.refused.length > 0) return 2;
  return archived.length > 0 || unread.length > 0 || issues.length > 0 ? 1 : 0;
}

/**
 * Extend the token's built-in role entries that are inside the
 * threshold. An archived one cannot be extended: it is reported, with exit 1,
 * and `restore --roles` brings it back. See `roles.ts`.
 */
async function refreshRoles(network: NetworkConfig, opts: RefreshOpts): Promise<number> {
  const thresholdLedgers = (opts.thresholdDays ?? DEFAULT_THRESHOLD_DAYS) * DAY_IN_LEDGERS;
  const signer = opts.dryRun ? undefined : signerFrom(opts.secret);
  const ctx = connect(network, signer ?? Keypair.random(), opts.maxFee);
  const now = (await ctx.server.getLatestLedger()).sequence;

  const { provider, keys, part, archived, code } = await checkRoles(ctx, opts.token, now, thresholdLedgers);
  if (provider) {
    console.log('roles   a role provider is attached: no built-in role entries to maintain\n');
    return 0;
  }
  for (const line of archived) {
    console.log(`roles   ARCHIVED  ${line}  (cmtat-cli restore --roles)`);
  }
  console.log(
    `roles   ${keys.length} readable, ${part.warm.length} warm, ${part.stale.length} to extend, ` +
      `${part.expired.length} past TTL`,
  );
  for (const k of part.expired.slice(0, 20)) {
    console.log(`          ARCHIVED  ${k.label}  (cmtat-cli restore --roles)`);
  }
  if (!opts.dryRun && part.stale.length > 0) {
    const hashes = await extendTtl(
      ctx,
      part.stale.map((k) => k.key),
      SNAPSHOT_EXTEND_LEDGERS,
      signer!,
    );
    for (const h of hashes) console.log(`  ok  role entries extended to ${days(SNAPSHOT_EXTEND_LEDGERS)} days  ${h}`);
  }
  console.log('');
  return code;
}

/**
 * Extend the token's freeze entries that are inside the threshold, for every
 * account the index knows (`freezes.ts`). An archived one cannot be extended:
 * it is reported, with exit 1, as is a freeze the token no longer reports and
 * an index whose freeze record is missing. Without an index nothing is
 * checked: exit 2, as for any part that could not run.
 */
async function refreshFreezes(network: NetworkConfig, opts: RefreshOpts): Promise<number> {
  const thresholdLedgers = (opts.thresholdDays ?? DEFAULT_THRESHOLD_DAYS) * DAY_IN_LEDGERS;
  const index = loadIndex(network.name, opts.token, opts.state);
  const signer = opts.dryRun ? undefined : signerFrom(opts.secret);
  const ctx = connect(network, signer ?? Keypair.random(), opts.maxFee);
  const now = (await ctx.server.getLatestLedger()).sequence;

  const check = await checkFreezes(ctx, opts.token, index, now, thresholdLedgers, console.log, 'freezes ');
  if (!opts.dryRun && check.stale.length > 0) {
    const hashes = await extendTtl(
      ctx,
      check.stale.map((k) => k.key),
      SNAPSHOT_EXTEND_LEDGERS,
      signer!,
    );
    for (const h of hashes) {
      console.log(`  ok  freeze entries extended to ${days(SNAPSHOT_EXTEND_LEDGERS)} days  ${h}`);
    }
  }
  console.log('');
  return check.code;
}

function count(keys: TrackedKey[], tier: string): number {
  return keys.filter((k) => k.tier === tier).length;
}

function days(ledgers: number): string {
  return (ledgers / DAY_IN_LEDGERS).toFixed(1);
}
