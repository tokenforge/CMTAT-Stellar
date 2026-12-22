// `cmtat-cli balance-at` — a holder's own client for a historical balance or
// total supply.
//
// Thin: all of the correctness work is `holder.ts`'s. This file's job is to
// connect, print the answer plainly, and turn a refusal into an actionable
// next step — "run restore" for archived data, an explanation for ambiguous
// data — rather than a stack trace.
//
// **No funded account required to ask.** `rpc.ts`'s `read` constructs its
// source account locally rather than fetching it, precisely so a read-only
// question does not need a funding step in front of it; this command follows
// that by defaulting to a throwaway key when `--secret` is not given. Item
// 20's "anyone may know" is weaker if finding out requires an
// account someone has paid for.

import { Keypair, nativeToScVal } from '@stellar/stellar-sdk';

import { NetworkConfig } from '../config';
import { BalanceAnswer, balanceAt, supplyAt } from '../holder';
import { signerFrom } from '../keys';
import { connect, read } from '../rpc';
import { resolveDeployment } from '../snapshot';

export interface BalanceAtOpts {
  token: string;
  /** The snapshot engine. Omit to read it from the token. */
  engine?: string;
  /** Omit to ask for total supply instead of one account's balance. */
  account?: string;
  /** Unix timestamp, seconds — the same unit `snapshot_balance_of` takes. */
  time: string;
  secret?: string;
}

export async function balanceAtCommand(network: NetworkConfig, opts: BalanceAtOpts): Promise<number> {
  const signer = opts.secret ? signerFrom(opts.secret) : Keypair.random();
  const ctx = connect(network, signer);
  const time = BigInt(opts.time);

  console.log(`token    ${opts.token}`);
  if (opts.account) console.log(`account  ${opts.account}`);
  else console.log(`account  (none — asking for total supply)`);
  console.log(`time     ${time}`);
  console.log(`reader   ${signer.publicKey()}  (no role needed — reading is unpermissioned)\n`);

  // **Say plainly whether this time was ever a record date.**
  //
  // `snapshot_balance_of` and this client both resolve ANY timestamp: a time
  // that was never scheduled silently resolves to whatever entry covers it, or
  // falls through to the current balance. `restore` warns about that trap too;
  // this command is the holder-facing one, whose entire job is not to mislead,
  // and without this check a holder a day out on a record date would get a
  // confidently-labelled wrong number.
  // The engine answers the snapshot questions; the token answers `balance`.
  const deployment = await resolveDeployment(ctx, opts.token, opts.engine);
  if (!deployment.engine) {
    console.error('FAIL   no snapshot engine is attached to this token, so it has no history to');
    console.error('       read. There is no time at which a recorded balance exists.');
    return 2;
  }
  const where = { token: opts.token, engine: deployment.engine };
  console.log(`engine   ${where.engine}`);

  const exists = await read<boolean>(ctx, where.engine, 'snapshot_exists', [u64(time)]);
  if (!exists) {
    console.log(
      `WARNING  ${time} is not a scheduled snapshot time on this token.\n` +
        `         Any figure below is what the balance resolves to at that moment, NOT an\n` +
        `         entitlement as of a record date. Check the date against 'get_all_snapshots'.\n`,
    );
  }

  const answer: BalanceAnswer = opts.account
    ? await balanceAt(ctx, where, opts.account, time)
    : await supplyAt(ctx, where, time);

  return report(answer, { ...opts, engine: where.engine });
}

function report(answer: BalanceAnswer, opts: BalanceAtOpts): number {
  switch (answer.kind) {
    case 'value': {
      const noun = opts.account ? 'balance' : 'total supply';
      console.log(`${noun}  ${answer.balance}`);
      console.log(
        answer.via === 'entry'
          ? '  (from a recorded snapshot entry — this is the historical figure at that time)'
          : '  (fallen through to the current figure — verified to be correct for this time, ' +
              'not merely absent)',
      );
      return 0;
    }
    case 'archived': {
      console.error('FAIL   the data needed to answer this is archived, not absent.');
      console.error('       An archived entry is safe on-chain, but unreadable over RPC until restored.');
      console.error('       Archived key(s):');
      for (const k of answer.keys) console.error(`         ${k.label}`);
      console.error(
        `\n       Run: cmtat-cli restore --token ${opts.token} --engine ${opts.engine}` +
          (opts.account ? ` --account ${opts.account}` : '') +
          '\n       then re-run this command. Restoring costs the submitter a small fee and needs no role.',
      );
      return 1;
    }
    case 'ambiguous': {
      console.error('REFUSED  this client cannot determine the answer with confidence, and will not guess.');
      console.error(`         ${answer.why}`);
      return 2;
    }
  }
}

const u64 = (n: bigint) => nativeToScVal(n, { type: 'u64' });
