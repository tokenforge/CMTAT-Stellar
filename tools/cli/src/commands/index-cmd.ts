// `cmtat-cli index` — build or extend the persisted account index.
//
// This is the command everything else depends on, and the one whose failure is
// silent. `refresh` walks the accounts this index names; an account missing
// here is an account whose snapshot entries are never extended, and it archives
// on schedule with nobody watching.

import { NetworkConfig } from '../config';
import { connect, errorText } from '../rpc';
import { scanEvents } from '../snapshot';
import { freezeCoverage } from '../freezes';
import { beginFreezeRecord, emptyIndex, loadIndex, saveIndex, settleFreezeRecord, withIndexLock } from '../state';
import { Keypair } from '@stellar/stellar-sdk';

export interface IndexOpts {
  token: string;
  fromLedger?: number;
  state?: string;
}

export async function indexCommand(network: NetworkConfig, opts: IndexOpts): Promise<number> {
  // The lock spans read-scan-write, not just the write: the hazard is a lost
  // update, and two runs that both read before either writes produce one.
  try {
    return await withIndexLock(network.name, opts.token, opts.state, () =>
      indexBody(network, opts),
    );
  } catch (err) {
    console.error(errorText(err));
    return 2;
  }
}

async function indexBody(network: NetworkConfig, opts: IndexOpts): Promise<number> {
  // Read-only: `getEvents` needs no account, so a random keypair satisfies the
  // Ctx shape without ever being used to sign or to pay.
  const ctx = connect(network, Keypair.random());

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
  const latest = await ctx.server.getLatestLedger();

  let start: number;
  if (opts.fromLedger !== undefined) {
    // The archive-replay path. An explicit `--from-ledger` is also how an
    // operator rebuilds after losing the file, which is why it does not
    // require the index to be absent.
    start = opts.fromLedger;
    if (!index) {
      index = emptyIndex(network.name, opts.token, start);
    } else if (start > index.scannedThroughLedger) {
      // Refuse. Scanning from ahead of where coverage ends leaves
      // (scannedThroughLedger, start) scanned by no run ever, while
      // `scannedFromLedger` keeps its old lower value via `Math.min` — so
      // `status` would print one contiguous range over a hole. The field's
      // whole job is to be the honest statement of how far back the claim
      // extends.
      console.error(
        `--from-ledger ${start} is ahead of this index's coverage, which ends at ` +
          `${index.scannedThroughLedger}.\n` +
          `  Ledgers ${index.scannedThroughLedger}..${start} would be scanned by nothing, and the\n` +
          `  index would still report one unbroken range. Pass --from-ledger ` +
          `${index.scannedThroughLedger} or lower\n  to close the gap, or start a fresh index file ` +
          `with --state if you mean to track a different range.`,
      );
      return 2;
    }
  } else if (index) {
    // Resume. Re-scan the last folded ledger rather than the next one: an
    // event at exactly `scannedThroughLedger` may have been the page boundary,
    // and `observe` is idempotent, so overlapping costs nothing and a gap
    // costs a dormant holder.
    start = index.scannedThroughLedger;
  } else {
    // No index and no explicit start. Do **not** quietly begin at the edge of
    // the retention window — that is the silent failure: the run looks
    // successful and covers only recent movers.
    console.error(
      `no index at ${network.name}-${opts.token}. Pass --from-ledger N to say how far ` +
        `back to scan.\n` +
        `  N should be the ledger the token was deployed at, not "recent" — an account ` +
        `that moved before N\n  and never since is not discoverable from RPC, and this ` +
        `index is the only place it would be recorded.`,
    );
    return 2;
  }

  // A scan from the start of the index's range covers every freeze event in
  // it, so the freeze record may begin here, and is kept only if the scan gets
  // as far as the earlier coverage did (`TokenIndex.freezeAccounts`).
  // A failed scan puts an existing record back as it was (`settleFreezeRecord`).
  const previousThrough = index.scannedThroughLedger;
  const freezesBefore = index.freezeAccounts && structuredClone(index.freezeAccounts);
  const beganFreezes = beginFreezeRecord(index, start);

  console.log(`scanning ${opts.token} from ledger ${start} (latest ${latest.sequence})`);

  let result;
  try {
    result = await scanEvents(ctx, opts.token, start, index);
  } catch (err) {
    const msg = errorText(err);
    // Persist first. `observe` is idempotent and `through` is monotonic, so
    // whatever the scan folded in before it failed is valid — discarding it
    // would throw away real accounts and then advise an archive replay, which
    // is the opposite of what happened.
    // The accounts, yes; the freeze record, no. One this scan started would
    // cover only the ledgers before the failure, and nothing would rescan the
    // rest; an existing one goes back to its state before the scan.
    const partial = Object.keys(index.accounts).length;
    const keptFreezes = settleFreezeRecord(index, beganFreezes, undefined, previousThrough, freezesBefore);
    const file = saveIndex(index, opts.state);
    console.error(`\nFAIL  event scan from ledger ${start}: ${msg}`);
    console.error(
      `      ${partial} account(s) discovered before the failure were saved to ${file}; ` +
        `nothing was lost.`,
    );
    if (!keptFreezes) {
      console.error('      The freeze record this scan started was not kept: it would have a gap.');
    }
    console.error(
      `\n  If this is a retention error, ledger ${start} is older than this RPC keeps events for.\n` +
        `  That is expected — RPC's window is far shorter than the refresh cycle — and it is what\n` +
        `  the archive-replay path exists for. Rebuild from an archive source (Hubble, Galexie, a\n` +
        `  captive-core replay) or point --rpc-url at a node with deeper retention. Do NOT re-run with\n` +
        `  a later --from-ledger to make this succeed: it would silently drop every account whose\n` +
        `  last move was before that ledger.`,
    );
    return 2;
  }

  if (!settleFreezeRecord(index, beganFreezes, result.throughLedger, previousThrough, freezesBefore)) {
    console.log(
      `note: the scan stopped at ledger ${result.throughLedger}, before this index's earlier coverage ` +
        `ended (${previousThrough}), so it starts no freeze record. Re-run with the same --from-ledger.`,
    );
  }
  const file = saveIndex(index, opts.state);
  const total = Object.keys(index.accounts).length;

  console.log(
    `\nok    ${result.observed} account mentions folded in, ${result.newAccounts} new\n` +
      `      ${total} accounts known, ${Object.keys(index.freezeAccounts ?? {}).length} named by freeze events` +
      `${{ complete: '', partial: ' (the scan began after the deployment: freeze record incomplete)', none: ' (no freeze record)' }[freezeCoverage(index)]}, ledgers ${index.scannedFromLedger}..${index.scannedThroughLedger}\n` +
      `      ${file}`,
  );
  console.log(
    `\n  This index is authoritative and cannot be validated on-chain: snapshot_count and the\n` +
      `  supply cursor bound the supply side, but nothing bounds the account side. Losing it is an\n` +
      `  incident — back it up with the same seriousness as a key. It is rebuildable only from an\n` +
      `  archive source, never from RPC.`,
  );
  return 0;
}
