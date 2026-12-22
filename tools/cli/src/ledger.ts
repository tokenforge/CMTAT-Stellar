// Ledger-entry access: building the keys, reading their TTLs, extending them,
// and restoring them.
//
// This is the layer `rpc.ts` deliberately does not have. `rpc.ts` speaks in
// contract *invocations* — simulate, sign, submit, decode a return value. The
// snapshot refresh obligation is not expressible that way: a TTL extension
// names ledger entries directly and never enters contract logic, and an
// archived entry never reaches contract logic at all. So the refresh tool needs
// to address the ledger the way the network does, by key.
//
// # Why the keys are constructed here rather than read from the contract
//
// Soroban has no storage enumeration — a contract cannot list its own keys, and
// the snapshot data model exists to make every key derivable from a counter
// instead. That derivation has to live somewhere off-chain, and this file is
// where. It is therefore a **duplicate of the contract's storage layout**, in
// the same way `config.ts`'s `ROLES` and `ERRORS` duplicate the Rust
// constants: if `DataKey` in `contracts/snapshot-engine/src/storage.rs` is renamed
// or reordered, this file is silently wrong and the refresh extends nothing.
//
// A renamed `#[contracttype]` variant already orphans every entry written under
// the old name, so the layout is
// close to immutable in practice — but the coupling is real.

import {
  Account,
  Address,
  Keypair,
  Operation,
  SorobanDataBuilder,
  TransactionBuilder,
  nativeToScVal,
  rpc,
  scValToNative,
  xdr,
} from '@stellar/stellar-sdk';

import { Ctx, assemble, checkMaxFee, messageOf, seal, withRetry } from './rpc';

/** Ledgers per day at the 5s target close time. `ledger_target_close_time_milliseconds` = 5,000. */
export const DAY_IN_LEDGERS = 17_280;

// `tx_max_disk_read_entries`, read from live testnet settings at protocol 27,
// and the same on mainnet (protocol 29) and testnet (protocol 30) on 2026-11-04,
// as are the other limits below.
//
// This is the limit that binds: `ExtendFootprintTTLOp`
// takes its entries in the **read-only** footprint, so the read-entry limit governs rather than
// `tx_max_footprint_entries` (400). `tx_max_disk_read_bytes` (200,000) binds
// first once entries average over ~1 KB; a snapshot entry is two integers and
// nowhere near it, but a future entry shape must be checked against it rather
// than assumed.
export const MAX_BATCH = 200;

// `tx_max_write_ledger_entries`, which is what bounds a **restore**.
//
// Same value as `MAX_BATCH` today — both read 200 from live testnet settings at
// protocol 27 — but a separate constant, because they are independent network
// parameters that can diverge at any protocol upgrade and the reasoning above
// does not transfer: `RestoreFootprintOp` puts its entries in the **read-write**
// footprint, so the write-entry limit governs, not the read one.
//
// Two names with one value cost nothing. The alternative is that a divergence
// surfaces as a **partial restore** — `restoreEntries` throws over the limit,
// but `restore.ts` chunks, so earlier chunks are already committed and the
// account is left half-recovered.
//
// `tx_max_write_bytes` (132,096) is the second bound here, since a restore
// writes each entry's full contents rather than just touching its TTL. A
// snapshot entry is two integers, so 200 of them are nowhere near it.
export const MAX_RESTORE_BATCH = 200;

// What the snapshot engine's own `SNAPSHOT_EXTEND`
// (`contracts/snapshot-engine/src/storage.rs`) uses. Matching it means a
// refreshed entry sits exactly where a freshly written one would, so the two
// paths cannot drift into different cadences.
export const SNAPSHOT_EXTEND_LEDGERS = 120 * DAY_IN_LEDGERS;

/**
 * A Rust `#[contracttype]` enum variant carrying fields encodes as
 * `ScVec([Symbol(VariantName), ...fields])`. Unit variants encode the same way
 * with no fields.
 */
export function variant(name: string, ...fields: xdr.ScVal[]): xdr.ScVal {
  return xdr.ScVal.scvVec([nativeToScVal(name, { type: 'symbol' }), ...fields]);
}

// `variant` and `contractData` are exported, unlike the derivations below them.
// The split is deliberate: these two are generic XDR plumbing that any Soroban
// contract's keys are built from, whereas everything below duplicates
// **the snapshot engine's** storage layout specifically. `commands/probe.ts` addresses
// a different contract with a different layout, so it takes the plumbing and
// derives its own key rather than having a row added here — which would make
// this file's opening claim (that it mirrors `storage.rs`) untrue.
export function contractData(
  contractId: string,
  key: xdr.ScVal,
  durability: xdr.ContractDataDurability = xdr.ContractDataDurability.persistent(),
): xdr.LedgerKey {
  return xdr.LedgerKey.contractData(
    new xdr.LedgerKeyContractData({
      contract: Address.fromString(contractId).toScAddress(),
      key,
      durability,
    }),
  );
}

/**
 * Which tier of the refresh obligation a key belongs to: the snapshot
 * engine's four, the token's built-in role entries, which `roles.ts` names, and its freeze
 * entries, which `freezes.ts` names.
 */
export type Tier = 'instance' | 'registry' | 'cursor' | 'entry' | 'role' | 'freeze';

export interface TrackedKey {
  tier: Tier;
  /** Human-readable, for the report: `SnapshotTime(3)`, `AccountEntry(GABC…XYZ, 2)`. */
  label: string;
  key: xdr.LedgerKey;
}

/**
 * The instance entry. Carries `snapshot_count` and `supply_cursor` inside its
 * storage map — they are *not* separately addressable ledger entries, so this
 * key is the only way to reach them and the tool cannot extend them
 * independently of everything else in the instance.
 */
export function instanceKey(contractId: string): xdr.LedgerKey {
  return contractData(contractId, xdr.ScVal.scvLedgerKeyContractInstance());
}

export function snapshotTimeKey(contractId: string, i: number): xdr.LedgerKey {
  return contractData(contractId, variant('SnapshotTime', nativeToScVal(i, { type: 'u32' })));
}

export function accountCursorKey(contractId: string, account: string): xdr.LedgerKey {
  return contractData(contractId, variant('AccountCursor', new Address(account).toScVal()));
}

export function accountEntryKey(contractId: string, account: string, k: number): xdr.LedgerKey {
  return contractData(
    contractId,
    variant('AccountEntry', new Address(account).toScVal(), nativeToScVal(k, { type: 'u32' })),
  );
}

export function supplyEntryKey(contractId: string, k: number): xdr.LedgerKey {
  return contractData(contractId, variant('SupplyEntry', nativeToScVal(k, { type: 'u32' })));
}

/**
 * What the network says about one key.
 *
 * `present: false` is **ambiguous and must never be interpreted here.** Soroban
 * RPC omits archived entries from `getLedgerEntries` exactly as it omits
 * entries that were never written, so absence alone cannot distinguish the two.
 * Resolving it needs the cursor as the authority (`holder.ts`),
 * which is a caller's job and not this function's.
 */
export interface EntryState {
  present: boolean;
  liveUntilLedgerSeq?: number;
  /** Native-decoded value, when the entry is present. */
  value?: unknown;
}

/**
 * Read up to `MAX_BATCH` keys at a time and report each one's state.
 *
 * Results are returned positionally against `keys`, because the RPC response
 * omits absent entries entirely and the caller needs to know *which* key was
 * absent, not merely how many were.
 */
export async function readEntries(ctx: Ctx, keys: xdr.LedgerKey[]): Promise<EntryState[]> {
  const out: EntryState[] = keys.map(() => ({ present: false }));
  for (let i = 0; i < keys.length; i += MAX_BATCH) {
    const chunk = keys.slice(i, i + MAX_BATCH);
    const res = await ctx.server.getLedgerEntries(...chunk);
    // Match responses back to requests by XDR identity: the response order is
    // not guaranteed to follow the request order, and absent entries are simply
    // missing, so index arithmetic would misalign every result after the first
    // archived key — which is precisely the population this tool exists to find.
    const byKey = new Map<string, (typeof res.entries)[number]>();
    for (const e of res.entries) byKey.set(e.key.toXDR('base64'), e);
    chunk.forEach((k, j) => {
      const found = byKey.get(k.toXDR('base64'));
      if (!found) return;
      out[i + j] = {
        present: true,
        liveUntilLedgerSeq: found.liveUntilLedgerSeq,
        value: decodeContractDataValue(found.val),
      };
    });
  }
  return out;
}

function decodeContractDataValue(entry: xdr.LedgerEntryData): unknown {
  if (entry.switch().name !== 'contractData') return undefined;
  return scValToNative(entry.contractData().val());
}

/**
 * The instance entry's storage map, decoded to a plain object keyed by the
 * `InstanceKey` variant name.
 *
 * `snapshot_count` and `supply_cursor` live here rather than in keys of their
 * own.
 */
export async function readInstanceStorage(
  ctx: Ctx,
  contractId: string,
): Promise<{ present: boolean; liveUntilLedgerSeq?: number; storage: Record<string, unknown> }> {
  const res = await ctx.server.getLedgerEntries(instanceKey(contractId));
  const entry = res.entries[0];
  if (!entry) return { present: false, storage: {} };

  const storage: Record<string, unknown> = {};
  const instance = entry.val.contractData().val().instance();
  for (const kv of instance.storage() ?? []) {
    const k = scValToNative(kv.key());
    // An `InstanceKey` unit variant decodes to the bare variant name.
    const name = Array.isArray(k) ? String(k[0]) : String(k);
    storage[name] = scValToNative(kv.val());
  }
  return { present: true, liveUntilLedgerSeq: entry.liveUntilLedgerSeq, storage };
}

/**
 * Extend the TTL of every key in `keys` to `extendTo` ledgers from now.
 *
 * The keys go in the **read-only** footprint: `ExtendFootprintTTLOp` reads the
 * entries it bumps, and that is why `tx_max_disk_read_entries` is the limit
 * that bounds the batch rather than the write-entry or total-footprint ones.
 *
 * Caller must keep `keys.length <= MAX_BATCH`.
 */
export async function extendTtl(
  ctx: Ctx,
  keys: xdr.LedgerKey[],
  extendTo: number,
  signer: Keypair,
): Promise<string[]> {
  if (keys.length === 0) throw new Error('extendTtl called with no keys');
  // Chunk here, not at the call site. See `restoreEntries` for why.
  if (keys.length > MAX_BATCH) {
    const hashes: string[] = [];
    for (let i = 0; i < keys.length; i += MAX_BATCH) {
      hashes.push(...(await extendTtl(ctx, keys.slice(i, i + MAX_BATCH), extendTo, signer)));
    }
    return hashes;
  }

  const source = await withRetry('getAccount', () => ctx.server.getAccount(signer.publicKey()));
  const data = new SorobanDataBuilder().setReadOnly(keys).build();
  const tx = new TransactionBuilder(source as Account, {
    fee: '100',
    networkPassphrase: ctx.network.networkPassphrase,
  })
    .setSorobanData(data)
    .addOperation(Operation.extendFootprintTtl({ extendTo }))
    .setTimeout(60)
    .build();

  return [await submitPrepared(ctx, tx, signer, keys, 'readOnly')];
}

/**
 * Restore archived entries so they can be read again.
 *
 * The keys go in the **read-write** footprint — a restore writes them back into
 * the live state. Restoration cannot be a contract function: an archived
 * entry never reaches contract logic, because the transaction fails during
 * apply if its footprint names one with no restore entry. It is the submitter's
 * act and the submitter's fee.
 *
 * The restored entry comes back with the network minimum TTL and must then be
 * extended again — callers that care about durability should follow this with
 * `extendTtl`.
 */
export async function restoreEntries(
  ctx: Ctx,
  keys: xdr.LedgerKey[],
  signer: Keypair,
): Promise<string[]> {
  if (keys.length === 0) throw new Error('restoreEntries called with no keys');

  // **Chunked here rather than by the caller, deliberately.**
  //
  // Throwing when handed more keys than the limit would make picking the right
  // constant every caller's problem — and `MAX_BATCH` and `MAX_RESTORE_BATCH`
  // derive from different network parameters (`tx_max_disk_read_entries` for
  // the read-only footprint an extend uses, `tx_max_write_ledger_entries` for
  // the read-write footprint a restore uses). A caller that chunks a *restore*
  // with the *extend* constant works while both are 200, but the moment they
  // diverge that loop throws partway through with earlier chunks already
  // committed, leaving an account half-restored — the exact partial-restore
  // failure the two constants exist to prevent, on the tier whose loss stops
  // transfers.
  //
  // A limit a caller can get wrong is a limit in the wrong place. Callers pass
  // whatever they have and get one hash per submitted transaction.
  //
  // **A code entry goes alone.** A restore counts the entry's bytes as writes,
  // and both networks cap a transaction at 132,096 written bytes
  // (`txMaxWriteBytes`, read 2026-10-14) against a contract of up to 131,072:
  // the Standard+Debt token's code and the vault's together are 164,174. One
  // code entry fits by construction, since it was uploaded in one transaction.
  //
  // Several transactions are not atomic, so a failure names what was already
  // committed: a rerun recomputes what is still archived.
  const code = keys.filter((k) => k.switch().name === 'contractCode');
  if (code.length > 0 && keys.length > 1) {
    const rest = keys.filter((k) => k.switch().name !== 'contractCode');
    const hashes: string[] = [];
    try {
      if (rest.length > 0) hashes.push(...(await restoreEntries(ctx, rest, signer)));
      for (const k of code) hashes.push(...(await restoreEntries(ctx, [k], signer)));
    } catch (err) {
      // `messageOf`, not `errorText`: the top-level handler prints this error
      // with `errorText`, and under CMTAT_DEBUG a stack folded into the
      // message here would print twice. The inner error stays on `cause`.
      throw new Error(
        `${messageOf(err)}\n(already committed before this failure: ${hashes.length ? hashes.join(' ') : 'nothing'})`,
        { cause: err },
      );
    }
    return hashes;
  }
  if (keys.length > MAX_RESTORE_BATCH) {
    const hashes: string[] = [];
    for (let i = 0; i < keys.length; i += MAX_RESTORE_BATCH) {
      hashes.push(...(await restoreEntries(ctx, keys.slice(i, i + MAX_RESTORE_BATCH), signer)));
    }
    return hashes;
  }

  const source = await withRetry('getAccount', () => ctx.server.getAccount(signer.publicKey()));
  const data = new SorobanDataBuilder().setReadWrite(keys).build();
  const tx = new TransactionBuilder(source as Account, {
    fee: '100',
    networkPassphrase: ctx.network.networkPassphrase,
  })
    .setSorobanData(data)
    .addOperation(Operation.restoreFootprint({}))
    .setTimeout(60)
    .build();

  return [await submitPrepared(ctx, tx, signer, keys, 'readWrite')];
}


/**
 * Throw unless every key we asked for is still in the prepared transaction's
 * footprint. See the call site for why this is not paranoia.
 *
 * Assumes a plain v1 transaction, which is all `extendTtl` and `restoreEntries`
 * build. A fee-bump envelope would throw on `.v1()`; that is a precondition of
 * the two callers rather than a case to handle. A non-Soroban transaction is
 * handled — `ext().sorobanData()` returns `undefined` rather than throwing.
 */
function assertFootprintRetains(
  prepared: ReturnType<TransactionBuilder['build']>,
  keys: xdr.LedgerKey[],
  side: 'readOnly' | 'readWrite',
): void {
  const data = (prepared as unknown as { toEnvelope(): xdr.TransactionEnvelope })
    .toEnvelope()
    .v1()
    .tx()
    .ext()
    .sorobanData();
  if (!data) throw new Error('the prepared transaction carries no Soroban data');

  // Check the side the operation requires, not the union. `ExtendFootprintTTLOp`
  // needs its entries in **readOnly** specifically — that is the whole reason
  // `MAX_BATCH` derives from the read limit — so a key that preparation moved
  // into readWrite must not pass a check whose error message claims otherwise.
  //
  // Retention only: preparation *adding* keys is not checked. That would extend
  // more than reported rather than less, which is not the direction that loses
  // entitlement evidence.
  const fp = data.resources().footprint();
  const present = new Set((side === 'readOnly' ? fp.readOnly() : fp.readWrite()).map((k) => k.toXDR('base64')));
  const missing = keys.filter((k) => !present.has(k.toXDR('base64')));
  if (missing.length > 0) {
    throw new Error(
      `preparation dropped ${missing.length} of ${keys.length} key(s) from the ${side} footprint. ` +
        `Submitting would silently cover fewer entries than reported. This is a network or SDK ` +
        `behaviour change, not a transient error.`,
    );
  }
}

/**
 * Simulate to learn the resource fee, then sign and submit.
 *
 * Both operations here carry a hand-built footprint. `assemble` goes through
 * `assembleTransaction`, which replaces `sorobanData` wholesale — so the
 * footprint is checked afterwards rather than assumed to have survived. See
 * `assertFootprintRetains`. A fee above the u32 cap goes out as a fee bump
 * (`seal`).
 */
async function submitPrepared(
  ctx: Ctx,
  tx: ReturnType<TransactionBuilder['build']>,
  signer: Keypair,
  keys: xdr.LedgerKey[],
  expect: 'readOnly' | 'readWrite',
): Promise<string> {
  // Every network call here goes through `withRetry`, the same transport-error
  // policy `rpc.ts`'s own `invoke`/`read` use. It matters more here than there:
  // `refresh` and `restore` are the two commands the entitlement evidence
  // depends on, and an unretried `ECONNRESET` part-way through a batch aborts
  // the run. `withRetry` retries transport failures only — never a simulation
  // error or a contract rejection, which are results rather than accidents.
  const sim = await withRetry('simulateTransaction', () => ctx.server.simulateTransaction(tx));
  if (rpc.Api.isSimulationError(sim)) throw new Error(`${expect} footprint simulation failed: ${sim.error}`);
  const prepared = assemble(tx, sim, `${keys.length}-key ${expect === 'readOnly' ? 'extension' : 'restore'}`);

  // **Verify the footprint we built survived preparation.**
  //
  // Simulation is not used only to price them: `assemble` goes through
  // `assembleTransaction`, which sets
  // `sorobanData` from the simulation response **wholesale** rather than
  // merging. The hand-built footprint survives only because the RPC echoes it
  // back for extend/restore operations — nothing but this check enforces it.
  //
  // A silent narrowing would be the worst possible failure here: the run
  // reports "N keys extended" while the network extended fewer, and the
  // difference archives on schedule. So check it, and fail loudly instead.
  assertFootprintRetains(prepared, keys, expect);

  const sealed = seal(prepared, [signer]);
  checkMaxFee(ctx, sealed, `${keys.length}-key ${expect === 'readOnly' ? 'extension' : 'restore'}`);
  const { envelope } = sealed;

  const sent = await withRetry('sendTransaction', () => ctx.server.sendTransaction(envelope));
  if (sent.status === 'ERROR') {
    throw new Error(
      `submit rejected (offered fee ${sealed.fee} stroops${sealed.feeBumped ? ', fee bump' : ''}): ` +
        JSON.stringify(sent.errorResult),
    );
  }
  // `PENDING` is the only status that means "now poll for it". `TRY_AGAIN_LATER`
  // and `DUPLICATE` falling into the poll below would surface 90 seconds later
  // as "transaction <hash> finished NOT_FOUND" — a retryable condition reported
  // as a mystery.
  if (sent.status !== 'PENDING') {
    throw new Error(
      `submit returned ${sent.status} rather than PENDING for ${sent.hash}. ` +
        `TRY_AGAIN_LATER means the node is congested — re-run. ` +
        `DUPLICATE means this exact transaction is already in flight.`,
    );
  }

  const deadline = Date.now() + 90_000;
  let settled = await withRetry('getTransaction', () => ctx.server.getTransaction(sent.hash));
  while (settled.status === 'NOT_FOUND' && Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 2000));
    settled = await withRetry('getTransaction', () => ctx.server.getTransaction(sent.hash));
  }
  if (settled.status !== 'SUCCESS') {
    throw new Error(`transaction ${sent.hash} finished ${settled.status}`);
  }
  return sent.hash;
}

/** Ledgers of headroom, or `undefined` when the entry is absent. */
export function headroom(state: EntryState, currentLedger: number): number | undefined {
  if (!state.present || state.liveUntilLedgerSeq === undefined) return undefined;
  return state.liveUntilLedgerSeq - currentLedger;
}

/**
 * Whether an entry is past its TTL and can no longer be extended — it must be
 * **restored** first.
 *
 * # Why this is not the same as `!present`
 *
 * TTL expiry and eviction are two different events, and there is a window
 * between them. An entry whose TTL has lapsed but which the eviction scan has
 * not yet reached is **still returned by `getLedgerEntries`**, with
 * `liveUntilLedgerSeq` at or below the current ledger. Verified on a local
 * network: an entry that expired at ledger 218 was still `present: true` at
 * ledger 727.
 *
 * In that window an `ExtendFootprintTTLOp` naming the entry **succeeds and does
 * nothing.** Measured: `liveUntilLedgerSeq` was 0 before the extend and 0
 * after, with the transaction accepted. So a `refresh` that classifies the key
 * as merely stale extends it and reports success over an entry it has not
 * touched — the exact "covers a subset, reports success" failure this tool is
 * written to avoid, and not one source review reveals.
 *
 * A `restore` that acts only on keys that read *absent* misses it from the
 * other side, because these read present.
 *
 * The remedy is restore-then-extend, and it is demonstrated: the same key went
 * `liveUntil 0` -> restore -> `835` (58 ledgers, the network minimum) -> extend
 * -> `5778`.
 */
export function isExpired(state: EntryState, currentLedger: number): boolean {
  if (!state.present) return true;
  if (state.liveUntilLedgerSeq === undefined) return false;
  return state.liveUntilLedgerSeq <= currentLedger;
}

export function daysFromLedgers(ledgers: number): number {
  return ledgers / DAY_IN_LEDGERS;
}

/** What a refresh should do about one key. */
export type KeyVerdict =
  /** Past its TTL, or gone. Cannot be extended — must be restored first. */
  | 'expired'
  /** Live, but inside the refresh threshold. Extend it. */
  | 'stale'
  /** Live with room to spare. Leave it. */
  | 'warm'
  /** Present, but the network reported no TTL. Extend it; do not alarm. */
  | 'unknownTtl';

/**
 * The single rule for what state a tracked key is in.
 *
 * **One function because there is one rule.** Derived independently by
 * `refresh`, `status` and `restore`, it drifts: an expired-but-unevicted key
 * reads present, so an absence test would have `refresh` extend it (accepted,
 * no effect, reported as success) while `restore` skips it.
 *
 * A shared *predicate* alone is not enough: a call site can still fall back to
 * an absence-only test while every test of the predicate passes. Returning a
 * verdict that callers switch on — rather than a boolean they re-interpret —
 * is what makes the call sites testable.
 */
export function classifyKey(
  state: EntryState,
  currentLedger: number,
  thresholdLedgers: number,
): KeyVerdict {
  if (isExpired(state, currentLedger)) return 'expired';
  const h = headroom(state, currentLedger);
  if (h === undefined) return 'unknownTtl';
  return h < thresholdLedgers ? 'stale' : 'warm';
}

/** Keys grouped by what a refresh should do with them. */
export interface Partition {
  /** Cannot be extended; needs a restore first. */
  expired: TrackedKey[];
  /** To be extended — includes `unknownTtl`, which is extendable. */
  stale: TrackedKey[];
  /** Present but with no TTL reported; a subset of `stale`. */
  unknownTtl: TrackedKey[];
  warm: TrackedKey[];
  /** Smallest known headroom in ledgers, ignoring expired and unknown keys. */
  earliest?: number;
}

/**
 * Group tracked keys by verdict.
 *
 * Pure, and separate from the commands, because the *rule* in `classifyKey`
 * alone leaves every call site able to ignore it and still pass every test, as
 * no test exercises the commands.
 * Having the grouping here too puts the decision an operator actually sees under
 * test without stubbing a network.
 *
 * `states` is positional against `keys`, as `readEntries` returns it.
 */
export function partitionKeys(
  keys: TrackedKey[],
  states: EntryState[],
  currentLedger: number,
  thresholdLedgers: number,
): Partition {
  const out: Partition = { expired: [], stale: [], unknownTtl: [], warm: [] };
  keys.forEach((k, i) => {
    const st = states[i] ?? { present: false };
    switch (classifyKey(st, currentLedger, thresholdLedgers)) {
      case 'expired':
        out.expired.push(k);
        return;
      case 'unknownTtl':
        out.unknownTtl.push(k);
        out.stale.push(k);
        return;
      case 'stale':
        out.stale.push(k);
        break;
      case 'warm':
        out.warm.push(k);
        break;
    }
    const h = headroom(st, currentLedger);
    if (h !== undefined && (out.earliest === undefined || h < out.earliest)) out.earliest = h;
  });
  return out;
}

/**
 * The keys that need restoring: expired, whether or not they still read as
 * present. Absence alone would skip every entry sitting between TTL expiry and
 * eviction — the state in which an extend silently does nothing.
 */
export function selectExpired<T>(items: T[], states: EntryState[], currentLedger: number): T[] {
  return items.filter((_, i) => isExpired(states[i] ?? { present: false }, currentLedger));
}
