// The contracts of one deployment, as liveness obligations.
//
// Each contract has two ledger entries that archive on their own clock: its
// instance (`ContractData(LedgerKeyContractInstance)`, which carries the
// instance storage) and its wasm code (`ContractCode(hash)`). Contracts extend
// their own instance on every call; the code entry is the operator's, and an
// idle deployment lets both lapse. `refresh` extends them, `status` reports
// them and `restore` brings an archived one back.
//
// # How the set is found
//
// The token names its attached contracts (`snapshot_engine`, `rule_engine`,
// `document_registry`, `role_provider`), the rule engine names its rules, and a
// `p55-adapter` role provider names the `permission55` it reads. Anything none
// of them points at, such as a distribution vault, is passed by the operator
// as `--contract`. A link that cannot be followed because an entry is archived
// is reported, never dropped: a contract nobody checks is a contract whose
// code lapses with the run reporting success.
//
// # Why the code hash is read from the instance
//
// The instance's executable is the only place the wasm hash is recorded, so an
// archived instance means the hash, and with it the code entry, cannot be
// learned. That is reported as such rather than guessed. A Stellar Asset
// Contract has a built-in executable and no code entry at all.
//
// # Why any other executable is reported, and not followed
//
// Since protocol 28 an instance can name its code by an external reference
// (CAP-85): an owner contract's tag, which the owner can repoint without the
// contract's `upgrade`, and so past deactivation (TA-6). stellar-cli's
// `contract deploy` and this CLI's scenarios deploy from wasm hashes, so on a
// contract deployed with either a reference means the code is no longer what
// was deployed; on a third party's rule or `permission55` it may
// be legitimate. Unless accepted (below), it is never resolved through the
// reference, and it is never read as an asset contract — a monitor that followed the tag would report
// swapped code as healthy — and it is reported per contract, so `status` and
// `refresh` exit 2 while every other contract is still read and maintained:
// stopping at the first one would protect nothing (anyone may extend or
// restore), and would let the healthy contracts archive.
//
// A reference the operator has checked and trusts is accepted with
// `--accept-reference <contract>:<owner>:<tag hex>`, which names the whole
// reference, its tag as hex so the value is safe to paste into a shell. The
// value is the operator's statement that the contract is a third party's and
// its owner trusted: `cmtat-cli` cannot tell who deployed a contract, so it
// refuses acceptance only on the token, where a reference is an incident
// whoever deployed it (runbook §4). An accepted contract does not set exit 2.
// The owner's tag entry and the code entry it names are then read, and an
// archived, unresolvable or low one exits 1 on its own report line; low is
// under REFERENCE_LOW_DAYS, not the 14-day warning, because nothing here
// extends them: they are the reference owner's.

import { Address, rpc, xdr } from '@stellar/stellar-sdk';

import { DAY_IN_LEDGERS, EntryState, MAX_BATCH, headroom, instanceKey, isExpired } from './ledger';
import { Ctx, RestoreNeededError, errorText, read, withRetry } from './rpc';

export interface Labelled {
  label: string;
  id: string;
}

export interface ContractLife extends Labelled {
  instance: EntryState;
  /** Hex wasm hash; absent for an asset contract, or when the instance is archived. */
  wasmHash?: string;
  /** The code entry, when `wasmHash` is known. */
  code?: EntryState;
  /** The label of the earlier contract that listed this same code entry. */
  codeSharedWith?: string;
  /** A Stellar Asset Contract: no code entry exists. */
  asset?: boolean;
  /** The executable's arm when it is neither a wasm hash nor an asset contract; nothing is known of its code. */
  unsupported?: string;
  /** For an external reference (CAP-85): the owner and the tag's bytes, as hex, the instance names. */
  reference?: { owner: string; tagHex: string };
  /** Set by {@link readReferenceLives} on an accepted reference. */
  accepted?: boolean;
  /** The owner's tag entry, for an accepted reference. */
  tagEntry?: EntryState;
  /** The code entry the tag names, when the tag entry holds a 32-byte hash. */
  referenceCode?: EntryState;
  /** The hash the tag names. */
  referenceHash?: string;
}

/** Whether a simulation error says the called function is not exported by the contract. */
export function isMissingFunction(err: unknown): boolean {
  const msg = errorText(err);
  return (
    msg.includes('non-existent contract function') || msg.includes('Error(WasmVm, MissingValue)')
  );
}

/** The `Option<address>` read `method` returns on `contract`, or null when none is attached. */
async function optionalAddress(
  ctx: Ctx,
  contract: string,
  method: string,
  skipIfMissing: boolean,
): Promise<string | null> {
  try {
    return (await read<string | null>(ctx, contract, method)) ?? null;
  } catch (err) {
    // `rule_engine` and `document_registry` are not exported by the Light
    // variant, nor `permission55` by a provider that is not a `p55-adapter`.
    if (skipIfMissing && isMissingFunction(err)) return null;
    throw err;
  }
}

/**
 * The token and every contract it points at, then the operator's `extra` ids.
 * Deduplicated by id, the first label kept. A link that could not be followed
 * because an entry it reads is archived is added to `unread`; the caller must
 * report it.
 */
export async function discoverContracts(
  ctx: Ctx,
  token: string,
  extra: string[] = [],
  unread: string[] = [],
  engine?: string,
): Promise<Labelled[]> {
  const found: Labelled[] = [{ label: 'token', id: token }];
  const follow = async (what: string, body: () => Promise<void>) => {
    try {
      await body();
    } catch (err) {
      if (!(err instanceof RestoreNeededError)) throw err;
      unread.push(`${what} (an entry it reads is archived; restore first)`);
    }
  };
  const attached: Array<[string, string, boolean]> = [
    ['snapshot engine', 'snapshot_engine', false],
    ['rule engine', 'rule_engine', true],
    ['document registry', 'document_registry', true],
    ['role provider', 'role_provider', false],
  ];
  await follow("the token's attached contracts", async () => {
    for (const [label, method, skipIfMissing] of attached) {
      const id = await optionalAddress(ctx, token, method, skipIfMissing);
      if (!id) continue;
      found.push({ label, id });
      if (method === 'rule_engine') {
        // Every rule sits on every transfer's path.
        await follow("the rule engine's rules", async () => {
          for (const rule of await read<string[]>(ctx, id, 'rules')) {
            found.push({ label: 'rule', id: rule });
          }
        });
      }
      if (method === 'role_provider') {
        await follow("the role provider's permission55", async () => {
          // Only a `p55-adapter` provider has one.
          const p55 = await optionalAddress(ctx, id, 'permission55', true);
          if (p55) found.push({ label: 'permission55', id: p55 });
        });
      }
    }
  });
  // `--engine`: a replaced engine whose history is kept. Nothing calls it any
  // more, so nothing but this keeps it alive.
  if (engine) found.push({ label: 'snapshot engine (--engine)', id: engine });
  for (const id of extra) found.push({ label: 'contract', id });

  const seen = new Set<string>();
  return found.filter((c) => (seen.has(c.id) ? false : (seen.add(c.id), true)));
}

/** The restore command that acts on every contract a report named. */
export function restoreHint(token: string, extra: string[] = [], engine?: string): string {
  const flags = (engine ? ` --engine ${engine}` : '') + extra.map((c) => ` --contract ${c}`).join('');
  return `cmtat-cli restore --token ${token}${flags} --extend`;
}

/** An instance whose executable is neither a wasm hash nor a Stellar Asset Contract. */
export class UnsupportedExecutableError extends Error {
  constructor(
    readonly arm: string,
    readonly reference?: { owner: string; tagHex: string },
  ) {
    super(`executable is ${arm}, not a wasm hash or a Stellar Asset Contract`);
  }
}

/**
 * The wasm hash of an instance entry, or `'asset'` for a Stellar Asset
 * Contract. Throws {@link UnsupportedExecutableError} for any other executable.
 */
export function instanceExecutable(val: xdr.LedgerEntryData): string | 'asset' | undefined {
  if (val.switch().name !== 'contractData') return undefined;
  const exec = val.contractData().val().instance().executable();
  switch (exec.switch().name) {
    case 'contractExecutableWasm':
      return Buffer.from(exec.wasmHash()).toString('hex');
    case 'contractExecutableStellarAsset':
      return 'asset';
    case 'contractExecutableExternalRef': {
      let reference: { owner: string; tagHex: string } | undefined;
      // A reference that does not decode is still reported, without the value
      // that would accept it, rather than failing the whole contracts part.
      try {
        const ref = exec.externalRef();
        reference = {
          owner: Address.fromScAddress(ref.executableOwner()).toString(),
          tagHex: Buffer.from(ref.tag()).toString('hex'),
        };
      } catch {
        reference = undefined;
      }
      throw new UnsupportedExecutableError(exec.switch().name, reference);
    }
    default:
      throw new UnsupportedExecutableError(exec.switch().name);
  }
}

export function codeKey(wasmHash: string): xdr.LedgerKey {
  return xdr.LedgerKey.contractCode(
    new xdr.LedgerKeyContractCode({ hash: Buffer.from(wasmHash, 'hex') }),
  );
}

type Raw = Map<string, rpc.Api.LedgerEntryResult>;

/** Read keys in batches, indexed by key XDR so a response's order and omissions cannot misalign. */
async function readRaw(ctx: Ctx, keys: xdr.LedgerKey[]): Promise<Raw> {
  const out: Raw = new Map();
  for (let i = 0; i < keys.length; i += MAX_BATCH) {
    const chunk = keys.slice(i, i + MAX_BATCH);
    const res = await withRetry('getLedgerEntries', () => ctx.server.getLedgerEntries(...chunk));
    for (const e of res.entries) out.set(e.key.toXDR('base64'), e);
  }
  return out;
}

const stateOf = (e: rpc.Api.LedgerEntryResult | undefined): EntryState =>
  e ? { present: true, liveUntilLedgerSeq: e.liveUntilLedgerSeq } : { present: false };

/** Each contract's instance and code entries. Two contracts on one wasm share one code read. */
export async function readContractLives(ctx: Ctx, contracts: Labelled[]): Promise<ContractLife[]> {
  const inst = await readRaw(ctx, contracts.map((c) => instanceKey(c.id)));
  const lives: ContractLife[] = contracts.map((c) => {
    const entry = inst.get(instanceKey(c.id).toXDR('base64'));
    const life: ContractLife = { ...c, instance: stateOf(entry) };
    let exe: string | undefined;
    try {
      exe = entry ? instanceExecutable(entry.val) : undefined;
    } catch (err) {
      if (!(err instanceof UnsupportedExecutableError)) throw err;
      life.unsupported = err.arm;
      if (err.reference) life.reference = err.reference;
    }
    if (exe === 'asset') life.asset = true;
    else if (exe) life.wasmHash = exe;
    return life;
  });

  const hashes = [...new Set(lives.flatMap((l) => (l.wasmHash ? [l.wasmHash] : [])))];
  const code = await readRaw(ctx, hashes.map(codeKey));
  const owner = new Map<string, string>();
  for (const l of lives) {
    if (!l.wasmHash) continue;
    l.code = stateOf(code.get(codeKey(l.wasmHash).toXDR('base64')));
    const first = owner.get(l.wasmHash);
    if (first) l.codeSharedWith = first;
    else owner.set(l.wasmHash, l.label);
  }
  return lives;
}

/** Whether anything this contract needs is past its TTL, or cannot be learned because the instance is. */
export function lifeExpired(l: ContractLife, now: number): boolean {
  return (
    isExpired(l.instance, now) ||
    // An archived instance hides the hash: the code entry cannot be checked.
    (l.code !== undefined && isExpired(l.code, now))
  );
}

// Under the margin even a 91-day refresh schedule leaves (29 days), so a
// schedule that runs never trips it; a missed run shows two weeks before archival.
/** `status` warns, and exits 1, when anything has less than this left. */
export const LOW_HEADROOM_DAYS = 14;

/**
 * Whether a live instance or code entry has less than `days` left: the warning
 * that comes before archival, so a missed `refresh` shows while it can still
 * be extended rather than only once it needs a restore.
 */
export function lifeLow(l: ContractLife, now: number, days = LOW_HEADROOM_DAYS): boolean {
  const low = (st: EntryState | undefined) =>
    st !== undefined && st.present && !isExpired(st, now) && (headroom(st, now) ?? 0) < days * DAY_IN_LEDGERS;
  return low(l.instance) || (!l.codeSharedWith && low(l.code));
}

// An archived entry is evicted from live state, so an absent instance is
// either archived or an id that was never a contract: RPC cannot tell which.
const daysLeft = (st: EntryState, now: number): string =>
  !st.present
    ? 'ARCHIVED or no such contract'
    : isExpired(st, now)
      ? 'ARCHIVED'
      : `${((headroom(st, now) ?? 0) / DAY_IN_LEDGERS).toFixed(1)} days`;

// For a tag or code entry: absent is handled by the caller, and a missing TTL
// is shown as such rather than as 0 days.
const entryDays = (st: EntryState, now: number): string => {
  if (isExpired(st, now)) return 'ARCHIVED';
  const h = headroom(st, now);
  return h === undefined ? 'TTL not reported' : `${(h / DAY_IN_LEDGERS).toFixed(1)} days`;
};

/**
 * The warning for a contract whose executable is not a wasm hash, naming what
 * it is and where the runbook says what to do. With `hint`, it ends with the
 * value that would accept it, or says why there is none.
 */
export function describeUnsupported(l: ContractLife, hint = false): string {
  let tail = '';
  if (hint) {
    const spec = referenceSpec(l);
    if (l.label === 'token') tail = '; a reference on the token cannot be accepted';
    else if (spec && l.reference!.owner.startsWith('C')) {
      tail = `; if this is a third party's contract and you trust its owner (runbook §4, step 3), accept it with --accept-reference ${spec}`;
    }
    else if (l.reference) tail = `; its owner ${l.reference.owner} is not a contract, so the reference cannot be resolved or accepted`;
    else if (l.unsupported === 'contractExecutableExternalRef') tail = '; its reference does not decode, so it cannot be accepted';
  }
  return (
    `UNSUPPORTED  ${l.label} ${l.id}: executable is ${l.unsupported}, not a wasm hash — ` +
    `its code can be changed by the reference's owner without the contract's upgrade, ` +
    `and is not checked or kept alive here (runbook, "Permanent only for a contract deployed from a wasm hash")` +
    tail
  );
}

/** The `--accept-reference` value that accepts this contract's reference as it stands. */
export function referenceSpec(l: ContractLife): string | undefined {
  return l.reference ? `${l.id}:${l.reference.owner}:${l.reference.tagHex}` : undefined;
}

/**
 * The tag as text for a report line: quoted, with every control, format and
 * line-separator character escaped, so a tag cannot add, reorder or disguise
 * a line. The hex beside it is what is matched.
 */
const tagText = (tagHex: string): string =>
  JSON.stringify(Buffer.from(tagHex, 'hex').toString('utf8')).replace(
    /[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/gu,
    (c) => `\\u{${c.codePointAt(0)!.toString(16)}}`,
  );

/**
 * Split `lives` into the contracts whose executable is unsupported and not
 * accepted, and those whose reference `accepted` names exactly. `notes` says
 * why an accepted value accepted nothing.
 */
export function partitionUnsupported(
  lives: ContractLife[],
  accepted: string[] = [],
  unreached = false,
): { refused: ContractLife[]; known: ContractLife[]; notes: string[] } {
  const refused: ContractLife[] = [];
  const known: ContractLife[] = [];
  const notes: string[] = [];
  const used = new Set<string>();
  for (const l of lives) {
    if (!l.unsupported) continue;
    const spec = referenceSpec(l);
    if (spec === undefined || !accepted.includes(spec)) {
      refused.push(l);
      continue;
    }
    used.add(spec);
    if (l.label === 'token') {
      refused.push(l);
      notes.push(`NOTE  --accept-reference ${spec} names the token: a reference there is an incident (runbook §4) and is not accepted`);
    } else if (!l.reference!.owner.startsWith('C')) {
      refused.push(l);
      notes.push(`NOTE  --accept-reference ${spec}: the owner is not a contract, so the reference cannot be resolved and is not accepted`);
    } else {
      known.push(l);
    }
  }
  for (const a of accepted) {
    if (used.has(a)) continue;
    const l = lives.find((c) => a.startsWith(`${c.id}:`));
    notes.push(
      l && !l.instance.present
        ? `NOTE  --accept-reference ${a} not checked: the ${l.label}'s instance is archived, so its executable cannot be read`
        : `NOTE  --accept-reference ${a} matches no contract's executable; nothing was accepted by it` +
            (unreached ? ', or its contract was not reached (NOT CHECKED above)' : ''),
    );
  }
  return { refused, known, notes };
}

/** The owner contract's tag entry for a reference. */
function tagKey(ref: { owner: string; tagHex: string }): xdr.LedgerKey {
  return xdr.LedgerKey.contractData(
    new xdr.LedgerKeyContractData({
      contract: new Address(ref.owner).toScAddress(),
      key: xdr.ScVal.scvExecutableTag(Buffer.from(ref.tagHex, 'hex')),
      durability: xdr.ContractDataDurability.persistent(),
    }),
  );
}

/**
 * For each accepted reference, read the owner's tag entry and the code entry
 * the tag names, for liveness only. They go in `tagEntry` and
 * `referenceCode`, never in `wasmHash` and `code`, so nothing extends or
 * restores them and the instance checks do not count them;
 * {@link referenceIssue} does.
 */
export async function readReferenceLives(ctx: Ctx, known: ContractLife[]): Promise<void> {
  const keys = new Map<string, xdr.LedgerKey>();
  for (const l of known) {
    const k = tagKey(l.reference!);
    keys.set(k.toXDR('base64'), k);
  }
  const tags = await readRaw(ctx, [...keys.values()]);
  for (const l of known) {
    l.accepted = true;
    const entry = tags.get(tagKey(l.reference!).toXDR('base64'));
    l.tagEntry = stateOf(entry);
    if (!entry || entry.val.switch().name !== 'contractData') continue;
    const v = entry.val.contractData().val();
    if (v.switch().name === 'scvBytes' && v.bytes().length === 32) l.referenceHash = Buffer.from(v.bytes()).toString('hex');
  }
  const hashes = [...new Set(known.flatMap((l) => (l.referenceHash ? [l.referenceHash] : [])))];
  const code = await readRaw(ctx, hashes.map(codeKey));
  for (const l of known) {
    if (l.referenceHash) l.referenceCode = stateOf(code.get(codeKey(l.referenceHash).toXDR('base64')));
  }
}

// Nothing in `cmtat-cli` extends an accepted reference's tag entry or the code
// it names, so the 14-day warning, which assumes the next `refresh` puts an
// entry back to 120 days, is too late for them. 45 days is a 31-day month plus
// two weeks: a `status` run at least monthly, which the runbook requires with
// an accepted reference (§4, step 3), sees the warning before archival. An
// owner extending to 120 days under 90 on the runbook's recommended monthly
// cadence (§2) stays above about 59 and does not trip it; one on a quarterly
// cadence falls to 29 and trips it for about 16 days a quarter. The same for
// `status` and `refresh`, whatever `--threshold`.
/** `status` and `refresh` exit 1 when an accepted reference's tag entry or code has less than this left. */
export const REFERENCE_LOW_DAYS = 45;

/**
 * What is wrong with an accepted reference's tag entry or the code it names:
 * absent or archived, not resolvable to a code entry, reporting no TTL, or
 * under {@link REFERENCE_LOW_DAYS} left.
 */
export function referenceIssue(l: ContractLife, now: number): string | undefined {
  if (!l.accepted || !l.tagEntry) return undefined;
  // The host refuses to delete an executable-tag entry, so an absent one is archived.
  if (!l.tagEntry.present) return "ABSENT: the owner's tag entry is archived (a tag entry cannot be deleted)";
  if (isExpired(l.tagEntry, now)) return "ARCHIVED: the owner's tag entry";
  // The host writes a tag entry only as a 32-byte hash of uploaded wasm, so this
  // fires only if that rule changes; reported rather than read as healthy.
  if (!l.referenceHash || !l.referenceCode) return 'UNRESOLVABLE: the tag entry holds no 32-byte wasm hash';
  if (isExpired(l.referenceCode, now)) return `ARCHIVED: the code ${l.referenceHash} the tag names`;
  const tagLeft = headroom(l.tagEntry, now);
  const codeLeft = headroom(l.referenceCode, now);
  if (tagLeft === undefined || codeLeft === undefined) {
    return 'UNKNOWN TTL: the tag entry or the code it names reported no TTL, so it cannot be shown to be live';
  }
  const left = Math.min(tagLeft, codeLeft);
  if (left < REFERENCE_LOW_DAYS * DAY_IN_LEDGERS) {
    return `LOW: ${(left / DAY_IN_LEDGERS).toFixed(1)} days left on the tag entry or the code it names, under ${REFERENCE_LOW_DAYS}`;
  }
  return undefined;
}

/** The report line for a contract whose external reference was accepted. */
export function describeKnownReference(l: ContractLife, now: number): string {
  const st = l.tagEntry;
  const tag = !st ? 'not read' : !st.present ? 'absent' : entryDays(st, now);
  const code = l.referenceCode
    ? entryDays(l.referenceCode, now)
    : st?.present
      ? 'unknown (the tag names no code)'
      : 'unknown (no tag entry to read it from)';
  return (
    `KNOWN REFERENCE  ${l.label} ${l.id}: runs from ${l.reference!.owner} tag ${tagText(l.reference!.tagHex)} ` +
    `(${l.reference!.tagHex}), accepted with --accept-reference; tag entry ${tag}, code ${code}. Both are the ` +
    `reference owner's: reported here, not extended or restored`
  );
}

/** The line for an accepted reference whose entries need its owner's attention. */
export function describeReferenceIssue(l: ContractLife, issue: string): string {
  return (
    `REFERENCE ${issue} — ${l.label} ${l.id}; cmtat-cli does not extend or restore it: ` +
    `the reference's owner must, or anyone can extend a live entry or restore an archived one ` +
    `with the network's TTL operations`
  );
}

/** Every line a report prints for the contracts `partitionUnsupported` split. */
export function describeUnsupportedSet(p: ReturnType<typeof partitionUnsupported>, now: number): string[] {
  return [
    ...p.refused.map((l) => describeUnsupported(l, true)),
    ...p.known.map((l) => describeKnownReference(l, now)),
    ...p.notes,
  ];
}

/** One report line: label, id, instance days left, code days left. */
export function describeLife(l: ContractLife, now: number): string {
  let code: string;
  if (l.accepted) code = `KNOWN REFERENCE, ${l.referenceCode ? entryDays(l.referenceCode, now) : 'unknown'}`;
  else if (l.unsupported) code = `UNSUPPORTED (${l.unsupported})`;
  else if (l.asset) code = 'n/a';
  else if (!l.code) code = 'unknown (instance archived, so the wasm hash is not known)';
  else if (l.codeSharedWith) code = `shared with ${l.codeSharedWith}`;
  else code = daysLeft(l.code, now);
  return `${l.label.padEnd(17)} ${l.id}  instance ${daysLeft(l.instance, now)}  code ${code}`;
}
