// `cmtat-cli status` — the monitoring surface.
//
// What an operator puts on a dashboard: TTL headroom per tier, days to the next
// required refresh, index freshness.
//
// # Simulation does not extend anything
//
// Worth stating here because this command is the one most likely to be run on a
// schedule and mistaken for maintenance. TTL extension is a ledger *write*.
// `ttl::get` bumps an entry on read, but only when that read happens inside a
// **submitted** transaction. Everything below is `getLedgerEntries`, which is
// not a transaction — a monitoring tool that polls by simulation refreshes
// nothing, and will report a healthy contract right up until it archives.

import { NetworkConfig } from '../config';
import {
  DAY_IN_LEDGERS,
  Tier,
  headroom,
  instanceKey,
  isExpired,
  partitionKeys,
  readEntries,
} from '../ledger';
import {
  LOW_HEADROOM_DAYS,
  describeLife,
  describeReferenceIssue,
  describeUnsupportedSet,
  discoverContracts,
  lifeExpired,
  lifeLow,
  partitionUnsupported,
  readContractLives,
  readReferenceLives,
  referenceIssue,
  restoreHint,
} from '../contracts';
import { Ctx, connect, errorText } from '../rpc';
import { checkFreezes } from '../freezes';
import { checkRoles } from '../roles';
import { buildKeySet, resolveDeployment } from '../snapshot';
import { loadIndex } from '../state';
import { Keypair } from '@stellar/stellar-sdk';

export interface StatusOpts {
  token: string;
  /** The snapshot engine. Omit to read it from the token. */
  engine?: string;
  state?: string;
  /** Other contracts of this deployment to report on. */
  contracts?: string[];
  /** External references checked by the operator, as `<contract>:<owner>:<tag hex>` (`--accept-reference`). */
  acceptReferences?: string[];
}

const TIER_ORDER: Tier[] = ['registry', 'cursor', 'entry'];

/** Mirrors `refresh`'s own default, rather than repeating the literal 90. */
const DEFAULT_THRESHOLD_DAYS = 90;

export async function statusCommand(network: NetworkConfig, opts: StatusOpts): Promise<number> {
  // A failure reading the contracts or the role entries must not hide the
  // parts after them.
  let contracts = 0;
  try {
    contracts = await contractsStatus(network, opts);
  } catch (err) {
    console.error(`contracts  FAILED — ${errorText(err)}\n`);
    contracts = 2;
  }
  let roles = 0;
  try {
    roles = await rolesStatus(network, opts.token);
  } catch (err) {
    console.error(`roles      FAILED — ${errorText(err)}\n`);
    roles = 2;
  }
  let freezes = 0;
  try {
    freezes = await freezesStatus(network, opts);
  } catch (err) {
    console.error(`freezes    FAILED — ${errorText(err)}\n`);
    freezes = 2;
  }
  const snapshots = await snapshotStatus(network, opts);
  return Math.max(contracts, roles, freezes, snapshots);
}

/**
 * Instance and code liveness of every contract of the deployment. Exit 1
 * when any of them is archived, behind a link that could not be followed, or
 * under {@link LOW_HEADROOM_DAYS}; exit 2 when any runs an executable that is
 * not a wasm hash, unless it is an external reference `acceptReferences` names
 * (TA-6).
 */
export async function contractsStatus(network: NetworkConfig, opts: StatusOpts): Promise<number> {
  return contractsStatusWith(connect(network, Keypair.random()), opts);
}

/** {@link contractsStatus} against a given connection, so a test can supply one. */
export async function contractsStatusWith(ctx: Ctx, opts: StatusOpts): Promise<number> {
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
  for (const l of lives) console.log(`contract   ${describeLife(l, now)}`);
  for (const u of unread) console.log(`           NOT CHECKED  ${u}`);
  const archived = lives.filter((l) => lifeExpired(l, now));
  for (const l of archived) console.log(`           ARCHIVED  ${l.label} ${l.id}`);
  if (archived.length > 0 || unread.length > 0) {
    console.log(`           run '${restoreHint(opts.token, opts.contracts, opts.engine)}'`);
  }
  const low = lives.filter((l) => !lifeExpired(l, now) && lifeLow(l, now));
  for (const l of low) {
    console.log(`           LOW       ${l.label} ${l.id}  under ${LOW_HEADROOM_DAYS} days left; run 'cmtat-cli refresh'`);
  }
  for (const line of describeUnsupportedSet(unsupported, now)) console.log(`           ${line}`);
  const issues = unsupported.known.flatMap((l) => {
    const issue = referenceIssue(l, now);
    return issue ? [describeReferenceIssue(l, issue)] : [];
  });
  for (const line of issues) console.log(`           ${line}`);
  console.log('');
  if (unsupported.refused.length > 0) return 2;
  return archived.length > 0 || unread.length > 0 || low.length > 0 || issues.length > 0 ? 1 : 0;
}

/**
 * The token's built-in role entries: archive like balances, so a dormant
 * grant can need a restore before the revocation or emergency call that wants
 * it. The token's own reads say which entries are archived (`roles.ts`), so an
 * archived one is never reported as healthy, and exit 0 means every read
 * succeeded.
 */
async function rolesStatus(network: NetworkConfig, token: string): Promise<number> {
  const ctx = connect(network, Keypair.random());
  const now = (await ctx.server.getLatestLedger()).sequence;
  const { provider, keys, part, archived, code } = await checkRoles(ctx, token, now, DEFAULT_THRESHOLD_DAYS * DAY_IN_LEDGERS);
  if (provider) {
    console.log('roles      a role provider is attached: no built-in role entries to maintain\n');
    return 0;
  }
  for (const line of archived) console.log(`roles      ARCHIVED  ${line}`);
  console.log(
    `roles      ${keys.length} readable key(s), ${part.expired.length} past TTL, ` +
      `earliest ${part.earliest === undefined ? '—' : `${days(part.earliest)} days`}`,
  );
  for (const k of part.expired.slice(0, 20)) console.log(`             ARCHIVED  ${k.label}`);
  if (code !== 0) {
    console.log("           run 'cmtat-cli restore --roles' (members behind an archived entry are not listed above)");
  }
  console.log('');
  return code;
}

/**
 * The token's freeze entries, for every account the index knows (`freezes.ts`):
 * the same reads and exit codes as `refresh`'s freeze part, without extending.
 */
async function freezesStatus(network: NetworkConfig, opts: StatusOpts): Promise<number> {
  const ctx = connect(network, Keypair.random());
  const now = (await ctx.server.getLatestLedger()).sequence;
  const index = loadIndex(network.name, opts.token, opts.state);
  const check = await checkFreezes(
    ctx,
    opts.token,
    index,
    now,
    DEFAULT_THRESHOLD_DAYS * DAY_IN_LEDGERS,
    console.log,
    'freezes    ',
  );
  console.log('');
  return check.code;
}

async function snapshotStatus(network: NetworkConfig, opts: StatusOpts): Promise<number> {
  const ctx = connect(network, Keypair.random());


  const latest = await ctx.server.getLatestLedger();
  const now = latest.sequence;
  const deployment = await resolveDeployment(ctx, opts.token, opts.engine);
  if (!deployment.engine) {
    console.log(`token   ${opts.token}`);
    console.log('engine  none attached — this token records no snapshots.');
    console.log(`ledger  ${now}`);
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
    console.error(`no index at ${network.name}-${opts.token}. Run 'cmtat-cli index' first.`);
    return 2;
  }
  const set = await buildKeySet(ctx, deployment.engine, index);

  // **Both instances, because there are two clocks.** The token's and the
  // engine's archive independently, and they fail differently: an archived
  // token instance stops everything including `balance`, while an archived engine instance stops every balance *change*
  // on the token — transfers included — but leaves reads working. Reporting one
  // and not the other is how a dashboard shows green on a token that cannot
  // move.
  const tokenInstance = await readEntries(ctx, [instanceKey(opts.token)]);
  const tokenLive = tokenInstance[0]?.liveUntilLedgerSeq;

  console.log(`token   ${opts.token}`);
  console.log(
    `engine  ${deployment.engine}` +
      (deployment.source === 'token' ? '  (read from the token)' : '  (--engine)'),
  );
  console.log(`ledger  ${now}\n`);

  // **`isExpired`, not `present`.** RPC returns an entry that is past its TTL
  // but not yet evicted, so `present` is `true` for hundreds of ledgers after
  // the entry stopped being usable. Keyed on `present`, this branch would fall
  // through, print a *negative* headroom figure and return 0: `status`
  // reporting a healthy token whose every call fails.
  //
  // `restore.ts` tests the same condition with `isExpired` and `refresh.ts`
  // routes through `partitionKeys`.
  if (isExpired(tokenInstance[0], now)) {
    console.log("token instance   ARCHIVED — the token is unreadable; `balance` is failing too.");
    console.log(`                 cmtat-cli restore --token ${opts.token} --extend`);
    return 1;
  }
  console.log(`token instance   ${days((tokenLive ?? now) - now)} days of headroom`);

  // The instance tier is first and separate, because its failure is not
  // snapshot-specific but total: if the instance archives, `balance` fails too,
  // and every other entry point with it. Walking more keys cannot fix it —
  // `snapshot_count` and `supply_cursor` ride this entry and are not separately
  // addressable. `refresh` extends the entry itself, and `restore` brings an
  // archived one back.
  if (!set.instance.present) {
    // Non-zero, and returned here. `buildKeySet` yields no keys when the
    // instance is archived, so the tier loop below would print nothing and the
    // exit arithmetic would say 0 — a dashboard polling this would show green
    // on a dead token.
    console.log("engine instance  ARCHIVED — every balance change on the token fails while");
    console.log('                 this is true, transfers included, and no snapshot can be read.');
    console.log(
      `                 cmtat-cli restore --token ${opts.token} --engine ${deployment.engine} --extend`,
    );
    return 1;
  } else {
    const h = (set.instance.liveUntilLedgerSeq ?? now) - now;
    console.log(
      `engine instance  ${days(h)} days of headroom` +
        `   (warmed by the token's write hook: any transfer, mint or burn extends it)`,
    );
    console.log(
      `                 snapshot_count=${set.instance.snapshotCount ?? '?'} ` +
        `supply_cursor.k_next=${set.instance.supplyCursor?.kNext ?? 0}\n`,
    );
  }

  // The one on-chain cross-check this tool has. `snapshot_count` says how many
  // registry slots should exist; `readRegistry` reports how many actually
  // decoded. A mismatch means slots are archived or unreadable, and it is the
  // only registry-side inconsistency that is detectable at all — the account
  // side has no bound (see state/README.md).
  const expected = set.instance.snapshotCount ?? 0;
  if (set.registry.all.length !== expected) {
    console.log(
      `WARNING    snapshot_count says ${expected} registry slot(s), but only ` +
        `${set.registry.all.length} could be read.\n` +
        `           The difference is archived or undecodable — and the registry is the tier\n` +
        `           whose loss stops transfers. Run 'cmtat-cli restore --token <id> --extend'.\n`,
    );
  }

  const states = await readEntries(
    ctx,
    set.keys.map((k) => k.key),
  );

  let worst: { label: string; ledgers: number } | undefined;
  const archived: string[] = [];

  for (const tier of TIER_ORDER) {
    const idx = set.keys.map((k, i) => ({ k, i })).filter(({ k }) => k.tier === tier);
    if (idx.length === 0) continue;

    // Same grouping as `refresh`, from the same function.
    const part = partitionKeys(
      idx.map(({ k }) => k),
      idx.map(({ i }) => states[i]),
      now,
      DEFAULT_THRESHOLD_DAYS * DAY_IN_LEDGERS,
    );
    for (const k of part.expired) archived.push(k.label);
    const min = part.earliest;
    const minLabel =
      min === undefined
        ? ''
        : (idx.find(({ i }) => headroom(states[i], now) === min)?.k.label ?? '');
    const tierArchived = part.expired.length;
    console.log(
      `${tier.padEnd(10)} ${idx.length} keys, ${tierArchived} absent, ` +
        `earliest ${min === undefined ? '—' : `${days(min)} days (${minLabel})`}`,
    );
    if (min !== undefined && (worst === undefined || min < worst.ledgers)) {
      worst = { label: minLabel, ledgers: min };
    }
  }

  console.log(
    `\nindex      ${Object.keys(index.accounts).length} accounts, ` +
      `ledgers ${index.scannedFromLedger}..${index.scannedThroughLedger}, ` +
      `updated ${index.updatedAt}`,
  );
  // The advice is conditional on there being something to catch up on, so a
  // freshly rebuilt index does not tell an operator to re-run the command they
  // have just run.
  const behind = Math.max(0, latest.sequence - index.scannedThroughLedger);
  console.log(
    behind === 0
      ? '           level with head'
      : `           ${behind} ledgers behind head — run 'cmtat-cli index' to catch up`,
  );

  if (archived.length > 0) {
    console.log(`\nALARM  ${archived.length} key(s) are past their TTL — a refresh window was missed:`);
    for (const label of archived.slice(0, 20)) console.log(`         ${label}`);
    if (archived.length > 20) console.log(`         … and ${archived.length - 20} more`);
    console.log(
      `\n       Absent is ambiguous over RPC — archived, or never written. For a registry slot\n` +
        `       or a cursor of a known account it means archived. Run 'cmtat-cli restore'.`,
    );
  }

  if (worst) {
    const due = worst.ledgers - DEFAULT_THRESHOLD_DAYS * DAY_IN_LEDGERS;
    console.log(
      due >= 0
        ? `\nnext refresh due in ${days(due)} days ` +
            `(earliest key ${worst.label}, ${days(worst.ledgers)} days out)`
        : `\nrefresh is OVERDUE by ${days(-due)} days ` +
            `(earliest key ${worst.label}, only ${days(worst.ledgers)} days left)`,
    );
    console.log(
      `           (against refresh's default --threshold ${DEFAULT_THRESHOLD_DAYS}; ` +
        `a run with a different threshold moves this)`,
    );
  }

  return archived.length > 0 ? 1 : 0;
}

function days(ledgers: number): string {
  return (ledgers / DAY_IN_LEDGERS).toFixed(1);
}
