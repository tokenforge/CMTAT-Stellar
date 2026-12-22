/**
 * The archival probe: deploy an entry nobody keeps alive, then watch it die.
 *
 * # Why this exists
 *
 * The snapshot refresh obligation rests on one claim — that a persistent entry whose TTL
 * lapses is **archived, not deleted**, and can be restored and extended. The
 * runbook's appendix demonstrates the full cycle on a *local* network, but only by lowering
 * `min_persistent_ttl` from 120,960 to 60. That is not a setting a public
 * network has, and "we proved it on a network we reconfigured" is a weaker
 * sentence than an assessor deserves.
 *
 * On testnet the floor is `min_persistent_ttl` = **120,960 ledgers, exactly 7.0
 * days** at the 5s target close, read from live network settings at protocol 27
 * — not the ~5.7 hours the SDF archival page gives, which
 * disagrees with the live value. Nothing can start an entry below that floor,
 * so an entry cannot be aged out inside a session. It has to be abandoned for a
 * week.
 *
 * Hence: deploy a contract that writes one entry and never extends it, record
 * exactly which ledger keys to watch, and come back.
 *
 * # What the probe observes that the local demonstration does not
 *
 * The appendix's local demonstration uses an uploaded contract-code entry,
 * because the snapshot engine extends every snapshot write to 120 days and
 * that ceiling cannot be lowered. A code
 * entry is one step removed from what matters here, which is contract **data**
 * entries (`AccountCursor`, `AccountEntry`, `SnapshotTime`) and the **instance**
 * entry. This probe has both, in the same categories, on the public network.
 *
 * It also demonstrates runbook §1 —
 * instance archival, the failure that takes the whole contract down rather than
 * only its history — since the probe's entry points deliberately never call
 * `ttl::extend_instance` as every `cmtat-token` entry point does.
 *
 * # The record is the deliverable
 *
 * A week is longer than a session, so the artifact has to survive being put
 * down. `probe/<network>-<contract>.json` carries the ledger keys as base64
 * XDR, so anyone can check the claim against the network with their own tools
 * and without this repository.
 */
import * as fs from 'fs';
import * as path from 'path';
import { execSync } from 'child_process';
import * as crypto from 'crypto';

import { Keypair, nativeToScVal, xdr } from '@stellar/stellar-sdk';

import { NetworkConfig, REPO_ROOT } from '../config';
import { Ctx, RestoreNeededError, connect, messageOf, deployContract, invoke, readMarked, uploadWasm } from '../rpc';
import { fund, signerFrom } from '../keys';
import {
  EntryState,
  classifyKey,
  contractData,
  daysFromLedgers,
  instanceKey,
  readEntries,
  variant,
} from '../ledger';

const PROBE_DIR = path.join(REPO_ROOT, 'tools/cli/probe');
const PROBE_CRATE = path.join(REPO_ROOT, 'tools/archival-probe');
const PROBE_WASM = path.join(PROBE_CRATE, 'target/wasm32v1-none/release/archival_probe.wasm');

/**
 * The probe's single persistent key: `Key::Probe`, a unit variant.
 *
 * Derived here rather than in `ledger.ts` because that file mirrors
 * `cmtat-token/src/storage.rs` and this is a different contract.
 */
function probeDataKey(contractId: string): xdr.LedgerKey {
  return contractData(contractId, variant('Probe'));
}

export interface ProbeRecord {
  network: string;
  contractId: string;
  wasmHash: string;
  wasmSha256: string;
  deployedAt: string;
  deployLedger: number;
  value: number;
  /** Live network settings at deploy time — the numbers the prediction rests on. */
  settings: { minPersistentTtl: number; maxEntryTtl: number; startingEvictionScanLevel: number };
  /** Base64 XDR, so the record can be checked without this repository. */
  keys: { instance: string; data: string };
  /** What the entries looked like immediately after the write. */
  atDeploy: { instance: Observed; data: Observed };
  /** The ledger each entry's TTL is predicted to lapse at, and roughly when. */
  predictedExpiry: { instanceLedger?: number; dataLedger?: number; approxAt?: string };
  observations: Observation[];
}

export interface Observed {
  present: boolean;
  liveUntilLedgerSeq?: number;
  headroomLedgers?: number;
  headroomDays?: number;
  verdict: string;
}

interface Observation {
  at: string;
  ledger: number;
  instance: Observed;
  data: Observed;
  /** What a caller simulating `read()` actually gets — the archived state from the outside. */
  invocation: string;
}

function recordPath(network: string, contractId: string): string {
  return path.join(PROBE_DIR, `${network}-${contractId}.json`);
}

export function observe(state: EntryState, currentLedger: number): Observed {
  const h = state.present && state.liveUntilLedgerSeq !== undefined
    ? state.liveUntilLedgerSeq - currentLedger
    : undefined;
  return {
    present: state.present,
    liveUntilLedgerSeq: state.liveUntilLedgerSeq,
    headroomLedgers: h,
    headroomDays: h === undefined ? undefined : Number(daysFromLedgers(h).toFixed(2)),
    // Threshold 0: this command reports what *is*, and never has an opinion
    // about when to act. `refresh` owns that judgement and its own threshold.
    verdict: classifyKey(state, currentLedger, 0),
  };
}

export function fmt(label: string, o: Observed): string {
  if (!o.present) return `  ${label.padEnd(10)} ABSENT — evicted, or never written`;
  const days = o.headroomDays ?? 0;
  const when = o.verdict === 'expired' ? 'EXPIRED' : `${days.toFixed(2)} days left`;
  return `  ${label.padEnd(10)} liveUntil=${o.liveUntilLedgerSeq}  ${when}  [${o.verdict}]`;
}

async function currentLedger(ctx: Ctx): Promise<number> {
  const latest = await ctx.server.getLatestLedger();
  return latest.sequence;
}

async function archivalSettings(network: NetworkConfig) {
  // Read from the network rather than hardcoded, because the whole prediction
  // below is `min_persistent_ttl` and a stale copy of it would make the record
  // confidently wrong about the date to come back on.
  const out = execSync(`stellar network settings --network ${network.name}`, {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'ignore'],
  });
  const parsed = JSON.parse(out);
  for (const entry of parsed.updated_entry ?? []) {
    if (entry.state_archival) {
      return {
        minPersistentTtl: entry.state_archival.min_persistent_ttl,
        maxEntryTtl: entry.state_archival.max_entry_ttl,
        startingEvictionScanLevel: entry.state_archival.starting_eviction_scan_level,
      };
    }
  }
  throw new Error('could not read state_archival from `stellar network settings`');
}

/** Simulate `read()` and report what a caller sees, without restoring anything. */
async function tryRead(ctx: Ctx, contractId: string): Promise<string> {
  try {
    const { value, archived } = await readMarked<number | undefined>(ctx, contractId, 'read', []);
    const marked = archived.length === 0 ? '' :
      `; simulation marks ${archived.length} archived entry/entries for restore, which a submitted invocation restores and pays for`;
    return `ok — read() returned ${JSON.stringify(value)}${marked}`;
  } catch (err) {
    if (err instanceof RestoreNeededError) {
      return `RESTORE NEEDED — simulation reports ${err.keys.length} archived entry/entries; ` +
        `the invocation cannot be applied without a restore`;
    }
    return `FAILED — ${messageOf(err)}`;
  }
}

export async function probeDeployCommand(
  network: NetworkConfig,
  opts: { secret?: string; skipBuild?: boolean; value?: number },
): Promise<number> {
  if (!opts.skipBuild) {
    console.log('building the probe…');
    execSync('cargo build --release --target wasm32v1-none', { cwd: PROBE_CRATE, stdio: 'inherit' });
  }
  // The guard is the probe's only correctness property, so it runs on the way
  // to every deploy rather than being something to remember.
  execSync('./verify-no-extend.sh', { cwd: PROBE_CRATE, stdio: 'inherit' });

  const wasm = fs.readFileSync(PROBE_WASM);
  const wasmSha256 = crypto.createHash('sha256').update(wasm).digest('hex');

  // A throwaway funded from friendbot, exactly as the scenarios use: the
  // deployer is irrelevant to the experiment. The contract and its entries
  // outlive the key, and nothing here needs a role — `write` takes no
  // authorisation at all.
  const signer = opts.secret ? signerFrom(opts.secret) : Keypair.random();
  if (!opts.secret) await fund(network, signer);
  const ctx = connect(network, signer);

  const settings = await archivalSettings(network);
  console.log(
    `\n${network.name}: min_persistent_ttl=${settings.minPersistentTtl} ledgers ` +
      `(${daysFromLedgers(settings.minPersistentTtl).toFixed(2)} days), ` +
      `starting_eviction_scan_level=${settings.startingEvictionScanLevel}`,
  );

  console.log('\nuploading…');
  const wasmHash = await uploadWasm(ctx, wasm);
  console.log(`  wasm hash   ${wasmHash}`);
  console.log(`  sha256      ${wasmSha256}`);

  console.log('deploying…');
  const contractId = await deployContract(ctx, wasmHash, []);
  console.log(`  contract    ${contractId}`);

  const value = opts.value ?? 1;
  console.log(`writing the probe entry (value=${value})…`);
  // Deliberately `invoke`, not `read`: the entry has to actually be written.
  await invoke(ctx, contractId, 'write', [nativeToScVal(value, { type: 'u32' })], { signer });

  const ledger = await currentLedger(ctx);
  const keys = { instance: instanceKey(contractId), data: probeDataKey(contractId) };
  const [inst, data] = await readEntries(ctx, [keys.instance, keys.data]);
  const atDeploy = { instance: observe(inst, ledger), data: observe(data, ledger) };

  console.log(`\nat ledger ${ledger}:`);
  console.log(fmt('instance', atDeploy.instance));
  console.log(fmt('data', atDeploy.data));

  const dataExpiry = atDeploy.data.liveUntilLedgerSeq;
  const instExpiry = atDeploy.instance.liveUntilLedgerSeq;
  const soonest = Math.min(dataExpiry ?? Infinity, instExpiry ?? Infinity);
  const approxAt = Number.isFinite(soonest)
    ? new Date(Date.now() + ((soonest - ledger) * 5_000)).toISOString()
    : undefined;

  const record: ProbeRecord = {
    network: network.name,
    contractId,
    wasmHash,
    wasmSha256,
    deployedAt: new Date().toISOString(),
    deployLedger: ledger,
    value,
    settings,
    keys: {
      instance: keys.instance.toXDR('base64'),
      data: keys.data.toXDR('base64'),
    },
    atDeploy,
    predictedExpiry: { instanceLedger: instExpiry, dataLedger: dataExpiry, approxAt },
    observations: [],
  };

  fs.mkdirSync(PROBE_DIR, { recursive: true });
  const out = recordPath(network.name, contractId);
  fs.writeFileSync(out, `${JSON.stringify(record, null, 2)}\n`);

  console.log(`\nrecord      ${path.relative(REPO_ROOT, out)}`);
  console.log(
    `\nCome back after ~${daysFromLedgers(settings.minPersistentTtl).toFixed(1)} days ` +
      `(around ${approxAt?.slice(0, 10)}) and run:\n` +
      `  cmtat-cli probe status --probe ${contractId}\n`,
  );
  console.log(
    'Until then, nothing must touch this contract. Any invocation that writes, and any\n' +
      'ExtendFootprintTTLOp naming these keys, restarts the week.',
  );
  return 0;
}

export async function probeStatusCommand(
  network: NetworkConfig,
  opts: { probe: string; record?: boolean },
): Promise<number> {
  // Read-only, so an unfunded throwaway is enough — `read()` never submits.
  const ctx = connect(network, Keypair.random());
  const ledger = await currentLedger(ctx);
  const keys = [instanceKey(opts.probe), probeDataKey(opts.probe)];
  const [inst, data] = await readEntries(ctx, keys);
  const observed = { instance: observe(inst, ledger), data: observe(data, ledger) };

  console.log(`probe ${opts.probe} on ${network.name}, at ledger ${ledger}:\n`);
  console.log(fmt('instance', observed.instance));
  console.log(fmt('data', observed.data));

  const invocation = await tryRead(ctx, opts.probe);
  console.log(`\n  invocation  ${invocation}`);

  // Restated wherever it could be misread: past-TTL and evicted are different states, and only the
  // second reads absent.
  for (const [label, o] of Object.entries(observed)) {
    if (o.verdict === 'expired' && o.present) {
      console.log(
        `\n  note: ${label} is past its TTL but still reads present — the eviction scan\n` +
          '        has not reached it. An ExtendFootprintTTLOp here is accepted and does\n' +
          '        nothing; it must be restored first.',
      );
    }
  }

  const file = recordPath(network.name, opts.probe);
  if (opts.record) {
    if (!fs.existsSync(file)) {
      console.error(`\nno record at ${path.relative(REPO_ROOT, file)} — cannot append`);
      return 2;
    }
    const rec: ProbeRecord = JSON.parse(fs.readFileSync(file, 'utf8'));
    rec.observations.push({
      at: new Date().toISOString(),
      ledger,
      instance: observed.instance,
      data: observed.data,
      invocation,
    });
    fs.writeFileSync(file, `${JSON.stringify(rec, null, 2)}\n`);
    console.log(`\nappended to ${path.relative(REPO_ROOT, file)}`);
  }

  // Exit code carries the finding: 0 while the entries are alive, 1 once
  // either has lapsed. That makes this pollable from a scheduler without
  // parsing the prose.
  return observed.instance.verdict === 'expired' || observed.data.verdict === 'expired' ? 1 : 0;
}
