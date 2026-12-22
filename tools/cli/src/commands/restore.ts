// `cmtat-cli restore` — bring an account's archived snapshot data back.
//
// Restoration is the transaction submitter's act and the submitter's fee: an
// archived entry never reaches contract logic, so this cannot be a contract
// function. What it can be is an ordinary command.
//
// # It does not need the index
//
// `refresh` is the issuer's command and refuses to run without the account
// index. This one is the *holder's*, and a holder has no index — so it works
// from the account alone, reading the cursor to learn how many entries there
// are. When the cursor is itself archived that read fails, which is why this
// runs in two rounds: restore the cursor, re-read it, then restore the entries
// it names. The same dependency from the other side: if an account's cursor
// archives, that account's entire history is undiscoverable until it is
// restored.

import { Address, Keypair, nativeToScVal } from '@stellar/stellar-sdk';

import { NetworkConfig } from '../config';
import {
  SNAPSHOT_EXTEND_LEDGERS,
  accountCursorKey,
  accountEntryKey,
  extendTtl,
  instanceKey,
  isExpired,
  readEntries,
  selectExpired,
  restoreEntries,
  snapshotTimeKey,
} from '../ledger';
import { signerFrom } from '../keys';
import { ContractLife, Labelled, codeKey, describeUnsupported, discoverContracts, readContractLives } from '../contracts';
import { CODE_TTL_THRESHOLD, Ctx, connect, errorText, extendCodeTtl, read } from '../rpc';
import { incompleteLine, restoreFreezes } from '../freezes';
import { restoreRoles } from '../roles';
import { loadIndex } from '../state';
import { readAccountCursors, readInstance, resolveDeployment } from '../snapshot';

export interface RestoreOpts {
  token: string;
  /** The snapshot engine. Omit to read it from the token. */
  engine?: string;
  /** Omit when restoring only the instance. */
  account?: string;
  /** Also restore the token's archived built-in role entries. */
  roles?: boolean;
  /** Also restore the archived freeze entries of the accounts the index knows (`freezes.ts`). */
  freezes?: boolean;
  /** The index `freezes` reads; the issuer's, so only with `freezes`. */
  state?: string;
  time?: string;
  secret?: string;
  /** Extend to the full 120 days after restoring, rather than leaving the network minimum. */
  extend?: boolean;
  /** Other contracts of this deployment to restore. */
  contracts?: string[];
  /** The largest fee to offer for one transaction (`--max-fee`); default the u32 maximum. */
  maxFee?: bigint;
}

export async function restoreCommand(network: NetworkConfig, opts: RestoreOpts): Promise<number> {
  // The token, engine and registry restores come first: they are the ones whose
  // loss stops transfers. A failure in the role part is reported, exits
  // non-zero, and never prevents them.
  let snapshots = 0;
  const contractsCode = { value: 0 };
  try {
    snapshots = await restoreSnapshotData(network, opts, contractsCode);
  } catch (err) {
    if (!opts.roles && !opts.freezes) throw err;
    console.error(errorText(err));
    snapshots = 2;
  }
  snapshots = Math.max(snapshots, contractsCode.value);
  let roles = 0;
  if (opts.roles) {
    try {
      roles = await restoreRolesPart(network, opts);
    } catch (err) {
      console.error(`roles    FAILED — ${errorText(err)}`);
      roles = 2;
    }
  }
  let freezes = 0;
  if (opts.freezes) {
    try {
      freezes = await restoreFreezesPart(network, opts);
    } catch (err) {
      console.error(`freezes  FAILED — ${errorText(err)}`);
      freezes = 2;
    }
  }
  return Math.max(snapshots, roles, freezes);
}

/**
 * Restore the archived freeze entries the token's reads name, and every tracked
 * freeze entry past its TTL, for every account the index knows (`freezes.ts`).
 * Exit codes as the role part: 1 when something was repaired or the index's
 * freeze record is incomplete (`freezeCoverage`), 0 when there was nothing to
 * do, 2 without an index or when a read or entry still needs a restore
 * afterwards.
 */
async function restoreFreezesPart(network: NetworkConfig, opts: RestoreOpts): Promise<number> {
  const index = loadIndex(network.name, opts.token, opts.state);
  if (!index) {
    console.log("freezes  no index: run 'cmtat-cli index --from-ledger <the ledger the token was deployed at>'");
    return 2;
  }
  const signer = signerFrom(opts.secret);
  const ctx = connect(network, signer, opts.maxFee);
  const r = await restoreFreezes(
    ctx,
    opts.token,
    index,
    (keys) => restoreEntries(ctx, keys, signer),
    opts.extend ? (keys) => extendTtl(ctx, keys, SNAPSHOT_EXTEND_LEDGERS, signer) : undefined,
    console.log,
  );
  console.log(`freezes  ${r.restored} key(s) restored`);
  const incomplete = incompleteLine(index, '         ');
  if (incomplete) console.log(incomplete);
  if (r.left.length > 0) {
    for (const a of r.left) console.log(`  LEFT   ${a.what} still needs a restore`);
    return 2;
  }
  if (!opts.extend && r.restored > 0) {
    console.log('         restored entries sit at the network minimum TTL, 7 days on testnet and 120 on mainnet; below 120, add --extend or run refresh');
  }
  return r.restored > 0 || incomplete ? 1 : 0;
}

/**
 * Restore the archived role entries the token's own reads name, and every
 * tracked role entry past its TTL (`roles.ts`), re-reading until nothing is
 * left or the rounds run out. Exit codes follow the snapshot part of this
 * command: 1 when something was repaired, 0 when there was nothing to do, 2
 * when a read or entry still needs a restore afterwards.
 */
async function restoreRolesPart(network: NetworkConfig, opts: RestoreOpts): Promise<number> {
  const signer = signerFrom(opts.secret);
  const ctx = connect(network, signer, opts.maxFee);
  const r = await restoreRoles(
    ctx,
    opts.token,
    (keys) => restoreEntries(ctx, keys, signer),
    opts.extend ? (keys) => extendTtl(ctx, keys, SNAPSHOT_EXTEND_LEDGERS, signer) : undefined,
    console.log,
  );
  if (r.provider) {
    console.log('roles    a role provider is attached: no built-in role entries to restore');
    return 0;
  }
  console.log(`roles    ${r.restored} key(s) restored`);
  if (r.left.length > 0) {
    for (const a of r.left) console.log(`  LEFT   ${a.what} still needs a restore`);
    return 2;
  }
  if (!opts.extend && r.restored > 0) {
    console.log('         restored entries sit at the network minimum TTL, 7 days on testnet and 120 on mainnet; below 120, add --extend or run refresh');
  }
  return r.restored > 0 ? 1 : 0;
}

/**
 * Restore the expired instance and code entries of every contract of the
 * deployment, and with `--extend` extend what was restored. Only
 * expired entries are acted on. Exit 1 when something was restored, 0 when
 * nothing was needed. An instance goes first: it holds the wasm hash, so an
 * archived one hides its code entry until it is back. A contract whose
 * executable is not a wasm hash is reported and does not change the exit code:
 * this is also the holder's command, and what to do about such a contract is
 * the operator's decision (runbook), which `status` and `refresh` exit 2 for.
 */
async function restoreContractsPart(ctx: Ctx, opts: RestoreOpts, signer: Keypair): Promise<number> {
  const restoredInstances: string[] = [];
  const restoredCode: Array<{ hash: string; label: string }> = [];
  const unsupported = new Map<string, ContractLife>();
  // A contract named only by an archived one (the token's attachments behind
  // its archived code, a rule behind an archived rule engine) comes into view
  // once that one is back: discover again until nothing new is restored.
  let unread: string[] = [];
  for (let pass = 0; pass < 4; pass += 1) {
    unread = [];
    const found = await discoverContracts(ctx, opts.token, opts.contracts, unread, opts.engine);
    const before = restoredInstances.length + restoredCode.length;
    await restoreRounds(ctx, found, signer, restoredInstances, restoredCode, unsupported);
    if (unread.length === 0 || restoredInstances.length + restoredCode.length === before) break;
  }
  if (opts.extend) {
    if (restoredInstances.length > 0) {
      const hs = await extendTtl(
        ctx,
        restoredInstances.map(instanceKey),
        SNAPSHOT_EXTEND_LEDGERS,
        signer,
      );
      console.log(`  ok     ${restoredInstances.length} instance(s) extended to 120 days  ${hs.join(' ')}`);
    }
    for (const c of restoredCode) {
      await extendCodeTtl(ctx, c.hash, c.label, signer, CODE_TTL_THRESHOLD);
    }
  }
  const summary = contractsRestoreSummary(
    restoredInstances.length + restoredCode.length,
    unread,
    [...unsupported.values()],
    !!opts.extend,
  );
  for (const line of summary.lines) console.log(line);
  return summary.code;
}

/**
 * What the contracts part of `restore` reports, and its exit code. "Every
 * entry is live" is said only of what was checked: the code behind an
 * external reference is not.
 */
export function contractsRestoreSummary(
  restored: number,
  unread: string[],
  unsupported: ContractLife[],
  extend: boolean,
): { lines: string[]; code: number } {
  const lines = unread.map((u) => `  LEFT   ${u}`);
  // No acceptance hint: `restore` takes no --accept-reference, and is not failed by one.
  for (const l of unsupported) lines.push(`  ${describeUnsupported(l)}`);
  if (restored === 0 && unread.length === 0) {
    lines.push(
      unsupported.length === 0
        ? 'contracts  every instance and code entry is live'
        : 'contracts  every instance is live, and every code entry this command checks; the code behind ' +
            'the reference(s) above is not checked',
    );
  } else if (restored > 0 && !extend) {
    lines.push('contracts  restored entries sit at the network minimum TTL, 7 days on testnet and 120 on mainnet; below 120, add --extend or run refresh');
  }
  return { lines, code: unread.length > 0 ? 2 : restored > 0 ? 1 : 0 };
}

/** Restore the expired instances of `found`, then the code entries they reveal. */
async function restoreRounds(
  ctx: Ctx,
  found: Labelled[],
  signer: Keypair,
  restoredInstances: string[],
  restoredCode: Array<{ hash: string; label: string }>,
  unsupported: Map<string, ContractLife>,
): Promise<void> {
  for (const round of ['instance', 'code'] as const) {
    const now = (await ctx.server.getLatestLedger()).sequence;
    const lives = await readContractLives(ctx, found);
    for (const l of lives) if (l.unsupported) unsupported.set(l.id, l);
    const keys =
      round === 'instance'
        ? lives.filter((l) => isExpired(l.instance, now))
        : lives.filter((l) => l.wasmHash && !l.codeSharedWith && l.code && isExpired(l.code, now));
    if (keys.length === 0) continue;
    const hashes = await restoreEntries(
      ctx,
      keys.map((l) => (round === 'instance' ? instanceKey(l.id) : codeKey(l.wasmHash!))),
      signer,
    );
    for (const l of keys) {
      console.log(`  ok     ${l.label} ${round} restored`);
      if (round === 'instance') restoredInstances.push(l.id);
      else restoredCode.push({ hash: l.wasmHash!, label: l.label });
    }
    console.log(`           ${hashes.join(' ')}`);
  }
}

async function restoreSnapshotData(
  network: NetworkConfig,
  opts: RestoreOpts,
  contractsCode: { value: number },
): Promise<number> {
  const signer = signerFrom(opts.secret);
  const ctx = connect(network, signer, opts.maxFee);

  console.log(`token    ${opts.token}`);
  console.log(`account  ${opts.account ?? '(none — token-wide keys only)'}`);
  console.log(`payer    ${signer.publicKey()}  (no role needed — restoring is unpermissioned)\n`);

  // Every "does this need restoring?" decision below is `isExpired`, not
  // `!present`. An entry past its TTL that the eviction scan has not yet
  // reached still reads present, and an extend on it is accepted but does
  // nothing — so a command that only restored absent keys would skip exactly
  // the entries whose extension had silently failed.
  const nowLedger = (await ctx.server.getLatestLedger()).sequence;

  // Round zero: the instance.
  //
  // If the instance entry has archived the contract cannot be called at all —
  // `balance` fails, every entry point fails — and no amount of restoring an
  // account's cursor helps, because reading it still means invoking the
  // contract. It has to come back first.
  //
  // `status` and `balance-at` *detect* an archived instance and tell the
  // operator to run this command, so it has to be able to fix one, not only
  // `AccountCursor`/`AccountEntry` keys. Advice pointing at a command that
  // cannot act on it is worse than no advice.
  // **Two instances, because items 15-20 are their own deployable,
  // and the token's goes first.** `resolveDeployment` asks the token which
  // engine it points at, which is itself a contract call — so an archived token
  // instance has to come back before the engine can even be identified.
  const tokenInstance = await readEntries(ctx, [instanceKey(opts.token)]);
  if (isExpired(tokenInstance[0], nowLedger)) {
    console.log('token instance archived — restoring it first; nothing can be read until it is back.');
    const [hash] = await restoreEntries(ctx, [instanceKey(opts.token)], signer);
    console.log(`  ok     token instance restored  ${hash}`);
    if (opts.extend) {
      const [h] = await extendTtl(ctx, [instanceKey(opts.token)], SNAPSHOT_EXTEND_LEDGERS, signer);
      console.log(`  ok     token instance extended to 120 days  ${h}`);
    }
  }

  // The token is readable now, so its attached contracts can be named. A
  // failure here is reported and never stops the snapshot restore below.
  try {
    contractsCode.value = await restoreContractsPart(ctx, opts, signer);
  } catch (err) {
    console.error(`contracts  FAILED — ${errorText(err)}`);
    contractsCode.value = 2;
  }

  const deployment = await resolveDeployment(ctx, opts.token, opts.engine);
  if (!deployment.engine) {
    console.log(
      'no snapshot engine attached to this token, so there is no snapshot state to\n' +
        'restore. The token instance above is all this command can act on.',
    );
    return 0;
  }
  const engine = deployment.engine;
  console.log(
    `engine   ${engine}` + (deployment.source === 'token' ? '  (read from the token)' : '  (--engine)'),
  );

  // The engine's own instance carries `snapshot_count` and the supply cursor.
  // Archived, it stops every balance change on the token — transfers included —
  // because the write hook cannot be called.
  const engineInstance = await readEntries(ctx, [instanceKey(engine)]);
  if (isExpired(engineInstance[0], nowLedger)) {
    console.log('engine instance archived — the token cannot transfer until this is back.');
    const [hash] = await restoreEntries(ctx, [instanceKey(engine)], signer);
    console.log(`  ok     engine instance restored  ${hash}`);
    if (opts.extend) {
      const [h] = await extendTtl(ctx, [instanceKey(engine)], SNAPSHOT_EXTEND_LEDGERS, signer);
      console.log(`  ok     engine instance extended to 120 days  ${h}`);
    }
  }

  // Round half: the snapshot registry.
  //
  // Token-wide, so it runs whether or not an account was named — and it is the
  // **write-critical** tier. An archived `SnapshotTime(i)` fails *transfers*,
  // not merely historical queries, because the write path walks the registry on
  // every balance change. Every other archived key costs somebody a
  // restore before they can read; this one stops the token moving.
  //
  // `refresh` and `status` both list archived registry slots in their ALARM
  // output and point at this command, and the runbook's worked example names
  // `SnapshotTime(0) [eligible]` as the thing to fix — so this is their remedy.
  const registryRestored = await restoreRegistry(ctx, engine, signer, opts.extend === true);

  if (!opts.account) {
    console.log(
      `\nno --account given, so only the contract-wide keys were considered ` +
        `(both instances and the registry).`,
    );
    // Non-zero when something was actually broken and repaired, so a monitor
    // can tell "the registry was fine" from "the registry was archived and I
    // fixed it" — the second warrants an operator reading the output.
    return registryRestored > 0 ? 1 : 0;
  }
  const account = opts.account;
  void registryRestored;

  // Round one: the cursor.
  let cursors = await readAccountCursors(ctx, engine, [account]);
  let state = cursors.get(account)!;

  let cursorRestored = false;
  if (isExpired(state, nowLedger)) {
    console.log('cursor   absent — restoring it first, because nothing else can be named without it.');
    const [hash] = await restoreEntries(ctx, [accountCursorKey(engine, account)], signer);
    console.log(`  ok     cursor restored  ${hash}`);
    cursorRestored = true;
    cursors = await readAccountCursors(ctx, engine, [account]);
    state = cursors.get(account)!;
    if (isExpired(state, nowLedger)) {
      console.error(
        '\nFAIL   the cursor is still absent after a restore. That means it was never written:\n' +
          '       this account has no snapshot history, rather than archived history.\n' +
          '       Its historical balance falls through to the current balance — but only after a\n' +
          '       client verifies that, which `cmtat-cli balance-at` does and this command does not.',
      );
      return 1;
    }
  }

  if (!state.cursor) {
    throw new Error(
      "the cursor entry is present but could not be decoded, so this command cannot tell how " +
        'many entries the account has. Reporting it as "no history" would be a guess.',
    );
  }
  const kNext = state.cursor.kNext;
  console.log(`cursor   live, k_next=${kNext}, last_covers_up_to=${state.cursor.lastCoversUpTo}`);

  if (kNext === 0) {
    console.log('\nnothing to restore: the account has never had a balance recorded.');
    return 0;
  }

  // Round two: the entries the cursor names.
  const entryKeys = Array.from({ length: kNext }, (_, k) => accountEntryKey(engine, account, k));
  const entryStates = await readEntries(ctx, entryKeys);
  const archived = selectExpired(entryKeys, entryStates, nowLedger);

  console.log(`entries  ${kNext} named, ${archived.length} past their TTL`);

  if (archived.length === 0) {
    console.log('entries  nothing to restore: every entry is live.');
  } else {
    const hashes = await restoreEntries(ctx, archived, signer);
    console.log(
      `  ok     ${archived.length} entry/entries restored in ${hashes.length} transaction(s)`,
    );
    for (const h of hashes) console.log(`           ${h}`);
  }

  // **`--extend` is decided by whether anything was restored, not by whether an
  // *entry* was.** A restored key returns with the network minimum TTL, so
  // leaving it there means the holder is back within days.
  //
  // Hence outside the `else` above, which the single most common shape skips:
  // a cursor is written once and entries accumulate per move, so the cursor is
  // the first thing to archive and its entries are often still live. In that
  // case `archived.length === 0`, the command prints "nothing to restore: every
  // entry is live", and inside the `else` the cursor it has just restored would
  // be left at the network minimum, 7 days on testnet — precisely what the flag
  // is passed to prevent, reported as a success.
  const restoredSomething = cursorRestored || archived.length > 0;
  if (restoredSomething && opts.extend) {
    const all = [accountCursorKey(engine, account), ...entryKeys];
    const hashes = await extendTtl(ctx, all, SNAPSHOT_EXTEND_LEDGERS, signer);
    console.log(
      `  ok     ${all.length} key(s) extended to 120 days in ${hashes.length} transaction(s)`,
    );
  } else if (restoredSomething) {
    console.log(
      '\n  note   restored keys return with the network minimum TTL, 7 days on testnet and 120 on mainnet.\n' +
        '         Below 120, pass --extend to put them back on the normal footing.',
    );
  }

  if (opts.time !== undefined) {
    const t = BigInt(opts.time);
    const balance = await read<bigint>(ctx, engine, 'snapshot_balance_of', [
      u64(t),
      addr(account),
    ]);
    console.log(`\nbalance at ${t}: ${balance}`);
    console.log(
      `  This is 'snapshot_balance_of', which resolves ANY timestamp — a time that was never a\n` +
        `  record date silently returns the current balance. Use 'snapshot_balance_of_exact' or\n` +
        `  'cmtat-cli balance-at' if you need that distinguished.`,
    );
  }

  return 0;
}

// Local ScVal helpers rather than importing deploy.ts, which pulls in the wasm
// build path this command has no business touching.
const u64 = (n: bigint) => nativeToScVal(n, { type: 'u64' });
const addr = (a: string) => new Address(a).toScVal();

/**
 * Restore any archived `SnapshotTime(i)` slots.
 *
 * The registry is the one tier whose archival is **write-critical**: the write
 * path's step-1 walk reads it on every balance change, so an archived slot
 * fails transfers rather than merely historical reads. The slot most at
 * risk *for transfers* is the *eligible* one on a token that had a snapshot
 * long ago and has scheduled nothing since — read by every transfer forever,
 * and refreshed by nothing else.
 *
 * **But every slot matters, including the cold middle.** `snapshot_exists`,
 * reschedule, unschedule and the pending-snapshot cap are binary searches over
 * the whole `0..N-1` range, so their first probe is an arbitrary historical
 * slot. If it has archived, scheduling stops and — because the distribution
 * vault's `open_claims` and `reclaim` both call `snapshot_exists` — dividends
 * stop, while ordinary transfers carry on looking healthy. That is why this
 * restores every archived slot rather than the eligible one.
 *
 * `N` comes from `snapshot_count`, which lives in instance storage — so this
 * must run after the instance has been restored, and it does.
 */
async function restoreRegistry(
  ctx: Ctx,
  token: string,
  signer: Keypair,
  extend: boolean,
): Promise<number> {
  const instance = await readInstance(ctx, token);
  if (!instance.present) {
    // Absence is not "no slots". Most plausibly this is read-after-write lag
    // right after the instance restore above — and treating it as an empty
    // registry would skip the WRITE-CRITICAL tier and exit 0, reading an
    // absence as a value. Fail loudly instead.
    throw new Error(
      'the instance is not readable, so the registry cannot be enumerated. ' +
        'If it was just restored, wait for the next ledger and re-run.',
    );
  }
  const count = instance.snapshotCount ?? 0;
  if (count === 0) {
    console.log('registry no slots scheduled — nothing to restore.');
    return 0;
  }

  const keys = Array.from({ length: count }, (_, i) => snapshotTimeKey(token, i));
  const states = await readEntries(ctx, keys);
  const nowLedger = (await ctx.server.getLatestLedger()).sequence;
  const archived = selectExpired(keys, states, nowLedger);

  console.log(`registry ${count} slot(s), ${archived.length} past their TTL`);
  if (archived.length === 0) return 0;

  console.log('         these are WRITE-critical: while archived, transfers fail, not just reads.');
  const restoreHashes = await restoreEntries(ctx, archived, signer);
  console.log(
    `  ok     ${archived.length} registry slot(s) restored in ${restoreHashes.length} transaction(s)`,
  );
  if (extend) {
    const extendHashes = await extendTtl(ctx, keys, SNAPSHOT_EXTEND_LEDGERS, signer);
    console.log(
      `  ok     ${keys.length} registry slot(s) extended to 120 days in ${extendHashes.length} transaction(s)`,
    );
  }
  return archived.length;
}
