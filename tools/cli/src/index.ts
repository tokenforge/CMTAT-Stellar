#!/usr/bin/env node
/**
 * `cmtat-cli` — scenarios, which deploy test stacks, and maintenance of a deployment.
 *
 * The scenarios are tests, not one-off deploy evidence. Each is self-asserting and exits
 * non-zero on failure, so the exit code is the result and the prose is
 * commentary.
 */
import { Command } from 'commander';

import { NetworkConfig, TOKEN_VARIANTS, TokenVariant, rpcSecrets } from './config';
import { indexCommand } from './commands/index-cmd';
import { refreshCommand } from './commands/refresh';
import { restoreCommand } from './commands/restore';
import { statusCommand } from './commands/status';
import { balanceAtCommand } from './commands/balance-at';
import { probeDeployCommand, probeStatusCommand } from './commands/probe';
import { happyPath } from './scenarios/happy-path';
import { roles } from './scenarios/roles';
import { SCENARIO_MAX_FEE, errorText, selectNetwork } from './rpc';

const program = new Command();

// commander's own usage errors exit 2 too, as every other here does; exit 1
// means something was repaired, found archived or needs attention (runbook
// §1). A stray argument is one: `status --token C… mainnet` has lost its `-n`.
// Set before any command is added, which inherits both.
program.exitOverride((err) => {
  process.exit(err.exitCode === 0 ? 0 : 2);
});
program.allowExcessArguments(false);

// Installed before anything is parsed, so that commander's own usage errors,
// which quote a mistyped `--rpc-urll=<url>` whole, are redacted too: every
// argument, or the part after an `=`, that is an http(s) URL once trimmed, as
// the URL used is, and CMTAT_RPC_URL.
redactOutput(
  [...process.argv.slice(2).flatMap((a) => [a, a.slice(a.indexOf('=') + 1)]), process.env.CMTAT_RPC_URL ?? '']
    .map((a) => a.trim())
    .filter((a) => /^https?:\/\//i.test(a)),
);

/**
 * Replace, in everything this process prints, each part of each of `urls` that
 * may hold a key: a provider's error text may echo it, and a command prints
 * that text in its `FAILED` lines.
 */
function redactOutput(urls: string[]): void {
  const secrets = [...new Set(urls.flatMap(rpcSecrets))].sort((a, b) => b.length - a.length);
  if (secrets.length === 0) return;
  const scrub = (text: string) => secrets.reduce((t, x) => t.split(x).join('<redacted>'), text);
  for (const stream of [process.stdout, process.stderr]) {
    const write = stream.write.bind(stream) as (chunk: unknown, ...rest: unknown[]) => boolean;
    stream.write = ((chunk: unknown, ...rest: unknown[]) =>
      write(typeof chunk === 'string' ? scrub(chunk) : chunk, ...rest)) as typeof stream.write;
  }
}

/** Resolve `--variant`, or exit 2 the way every other usage error here does. */
function resolveVariant(name: string): TokenVariant {
  if (!(TOKEN_VARIANTS as string[]).includes(name)) {
    console.error(`unknown variant '${name}' — expected ${TOKEN_VARIANTS.join(', ')}`);
    process.exit(2);
  }
  return name as TokenVariant;
}

/** Resolve `--network` and `--rpc-url` (`selectNetwork`), or exit 2 the way every other usage error here does. */
async function resolveNetwork(
  name: string,
  opts: { rpcUrl?: string; testOnly?: boolean; secret?: string } = {},
): Promise<NetworkConfig> {
  const network = await selectNetwork(name, opts);
  if (typeof network === 'string') {
    console.error(network);
    process.exit(2);
  }
  return network;
}

const NETWORK_HELP = 'testnet | local | mainnet (mainnet needs --rpc-url)';
const TEST_NETWORK_HELP = 'testnet | local';
const RPC_URL_HELP = "the RPC to use; or set CMTAT_RPC_URL. Default: the network's bundled one, of which mainnet has none";


/**
 * Parse a numeric option, or exit 2.
 *
 * `Number('abc')` is `NaN`, and NaN does not fail loudly here — it fails
 * *quietly*: `--threshold abc` makes every `h < NaN` comparison false, so every
 * key counts as warm, `refresh` reports "nothing to extend" and exits 0 having
 * extended nothing. `--from-ledger abc` is worse, because the SDK drops a
 * falsy `startLedger` from the JSON-RPC request entirely and the scan silently
 * starts somewhere else.
 */
function numericOption(
  name: string,
  raw: string | undefined,
  opts: { min: number } = { min: 0 },
): number | undefined {
  if (raw === undefined) return undefined;
  const n = Number(raw);
  // Integers only, and at least `opts.min`: `--batch 0` would make the dry run
  // print "Infinity transaction(s)" and the live path throw on an empty batch.
  if (!Number.isFinite(n) || !Number.isInteger(n) || n < opts.min) {
    console.error(`${name} must be an integer >= ${opts.min}, got '${raw}'`);
    process.exit(2);
  }
  return n;
}

/**
 * `--max-fee`, in stroops: a positive integer, which may exceed 2^53, so
 * parsed as a bigint.
 */
function maxFeeOption(raw: string | undefined): bigint | undefined {
  if (raw === undefined) return undefined;
  if (!/^[1-9][0-9]*$/.test(raw)) {
    console.error(`--max-fee must be a positive integer number of stroops, got '${raw}'`);
    process.exit(2);
  }
  return BigInt(raw);
}

const MAX_FEE_HELP =
  'largest fee in stroops to offer for one transaction; default 4294967295, a plain ' +
  "transaction's u32 maximum. A large code entry's 120-day extension or restore can need more, sent as a fee bump";

/** commander's repeatable-option accumulator. */
const collect = (value: string, previous: string[]): string[] => [...previous, value];

const CONTRACT_HELP =
  'another contract of this deployment to keep alive that the token does not point at, e.g. the distribution vault';

const ACCEPT_REFERENCE_HELP =
  "a third party's external reference you have checked and trust, as <contract>:<owner>:<tag hex>, exactly as " +
  'the UNSUPPORTED line prints it (refused on the token, and when the owner is not a contract); it then does ' +
  'not set exit 2, and its tag entry and code are reported, exit 1 when archived, unresolvable, reporting no TTL ' +
  'or under 45 days (TA-6)';

/** The options every maintenance command shares. */
function maintenance(cmd: Command): Command {
  return cmd
    .requiredOption('--token <id>', 'the deployed cmtat_token contract id')
    // Optional, and resolved from the token when omitted — but *named*, because
    // items 15-20 live in their own contract and a tool given only one
    // address fails silently in both directions. Pass it explicitly after an
    // engine has been replaced: the token points at the new one while the old
    // one's keys still need refreshing.
    .option('--engine <id>', 'the snapshot engine contract id (default: read from the token)')
    .option('-n, --network <network>', NETWORK_HELP, 'testnet')
    .option('--rpc-url <url>', RPC_URL_HELP)
    .option('--state <path>', 'account index file (default tools/cli/state/<network>-<token>.json)');
}

program
  .name('cmtat-cli')
  .description('Exercise the CMTAT-Stellar contract stack on a test network, and maintain a deployment.')
  .version('0.1.0');

program
  .command('scenario')
  .description('Run a scenario end to end against a network, asserting every step.')
  .argument('<name>', 'scenario to run: happy-path | roles')
  .option('-n, --network <network>', TEST_NETWORK_HELP, 'testnet')
  .option('--skip-build', 'use the wasm already in target/, do not rebuild')
  .option(
    '--variant <variant>',
    `token variant to deploy: ${TOKEN_VARIANTS.join(' | ')}`,
    'standard-debt',
  )
  .option(
    '--max-fee <stroops>',
    'largest fee in stroops to offer for one transaction; default 10000000000, a testnet budget ' +
      "within a friendbot account's 10,000 XLM: fresh code's 120-day extension needs a fee bump there",
    String(SCENARIO_MAX_FEE),
  )
  .action(async (name: string, opts: { network: string; skipBuild?: boolean; variant: string; maxFee: string }) => {
    const network = await resolveNetwork(opts.network, { testOnly: true });
    const variant = resolveVariant(opts.variant);
    const maxFee = maxFeeOption(opts.maxFee);
    let code = 1;
    switch (name) {
      case 'happy-path':
        code = await happyPath(network, { skipBuild: opts.skipBuild, variant, maxFee });
        break;
      case 'roles':
        code = await roles(network, { skipBuild: opts.skipBuild, variant, maxFee });
        break;
      default:
        console.error(`unknown scenario '${name}'`);
        process.exit(2);
    }
    process.exit(code);
  });

// The snapshot maintenance commands.
//
// `index` comes first in this list on purpose: `refresh` and `status` both
// refuse to run without the account index it builds, because the set of
// accounts holding snapshot entries is recoverable from event history and from
// nowhere else.

maintenance(
  program
    .command('index')
    .description('Build or extend the persisted account index from event history.'),
)
  .option('--from-ledger <n>', 'scan from this ledger (required on first run; archive-replay path)')
  .action(async (opts: { token: string; network: string; rpcUrl?: string; state?: string; fromLedger?: string }) => {
    const network = await resolveNetwork(opts.network, { rpcUrl: opts.rpcUrl });
    process.exit(
      await indexCommand(network, {
        token: opts.token,
        state: opts.state,
        fromLedger: numericOption('--from-ledger', opts.fromLedger),
      }),
    );
  });

maintenance(
  program
    .command('refresh')
    .description('Extend the TTL of every key the snapshot refresh obligation covers.'),
)
  .option('--contract <id>', CONTRACT_HELP, collect, [] as string[])
  .option('--dry-run', 'report what would be extended; submit nothing and write nothing')
  .option('--batch <n>', `keys per transaction (max ${200})`, '200')
  .option('--threshold <days>', 'refresh keys with fewer than this many days left', '90')
  .option('--max-fee <stroops>', MAX_FEE_HELP)
  .option('--accept-reference <spec>', ACCEPT_REFERENCE_HELP, collect, [] as string[])
  .option('--secret <seed>', 'signing key; or set CMTAT_SECRET_KEY, which mainnet requires. Needs funds, no role')
  .action(
    async (opts: {
      token: string;
      engine?: string;
      network: string;
      rpcUrl?: string;
      state?: string;
      dryRun?: boolean;
      batch?: string;
      threshold?: string;
      maxFee?: string;
      secret?: string;
      contract: string[];
      acceptReference: string[];
    }) => {
      const network = await resolveNetwork(opts.network, { rpcUrl: opts.rpcUrl, secret: opts.secret });
      process.exit(
        await refreshCommand(network, {
          contracts: opts.contract,
          acceptReferences: opts.acceptReference,
          token: opts.token,
          engine: opts.engine,
          state: opts.state,
          dryRun: opts.dryRun,
          batch: numericOption('--batch', opts.batch, { min: 1 }),
          thresholdDays: numericOption('--threshold', opts.threshold, { min: 0 }),
          maxFee: maxFeeOption(opts.maxFee),
          secret: opts.secret,
        }),
      );
    },
  );

maintenance(
  program.command('status').description('TTL headroom per tier, and index freshness.'),
)
  .option('--contract <id>', CONTRACT_HELP, collect, [] as string[])
  .option('--accept-reference <spec>', ACCEPT_REFERENCE_HELP, collect, [] as string[])
  .action(
    async (opts: {
      token: string;
      engine?: string;
      network: string;
      rpcUrl?: string;
      state?: string;
      contract: string[];
      acceptReference: string[];
    }) => {
      const network = await resolveNetwork(opts.network, { rpcUrl: opts.rpcUrl });
      process.exit(
        await statusCommand(network, {
          token: opts.token,
          engine: opts.engine,
          state: opts.state,
          contracts: opts.contract,
          acceptReferences: opts.acceptReference,
        }),
      );
    },
  );

// `restore` is the holder's command and a holder has no index, so it works from
// the account alone. The one exception is `--freezes`, the issuer's: the index
// is the only list of frozen addresses, and `--state` names it.
program
  .command('restore')
  .description("Restore an account's archived snapshot data so it can be read again.")
  .requiredOption('--token <id>', 'the deployed cmtat_token contract id')
  .option('--engine <id>', 'the snapshot engine contract id (default: read from the token)')
  .option('--account <account>', "the account whose history to restore; omit to restore only the instance entries")
  .option('-n, --network <network>', NETWORK_HELP, 'testnet')
  .option('--rpc-url <url>', RPC_URL_HELP)
  .option('--time <unix>', 'after restoring, read the balance at this time')
  .option('--contract <id>', CONTRACT_HELP, collect, [] as string[])
  .option('--roles', "also restore the token's archived built-in role entries")
  .option('--freezes', "also restore the archived freeze entries of the accounts the index knows")
  .option('--state <path>', 'the index --freezes reads (default: tools/cli/state/<network>-<token>.json)')
  .option('--extend', 'extend to 120 days after restoring, not the network minimum (7 days on testnet)')
  .option('--max-fee <stroops>', MAX_FEE_HELP)
  .option('--secret <seed>', 'signing key; or set CMTAT_SECRET_KEY, which mainnet requires. Needs funds, no role')
  .action(
    async (opts: {
      token: string;
      engine?: string;
      account?: string;
      network: string;
      rpcUrl?: string;
      time?: string;
      roles?: boolean;
      freezes?: boolean;
      state?: string;
      extend?: boolean;
      maxFee?: string;
      secret?: string;
      contract: string[];
    }) => {
      const network = await resolveNetwork(opts.network, { rpcUrl: opts.rpcUrl, secret: opts.secret });
      process.exit(
        await restoreCommand(network, {
          contracts: opts.contract,
          token: opts.token,
          engine: opts.engine,
          account: opts.account,
          time: opts.time,
          roles: opts.roles,
          freezes: opts.freezes,
          state: opts.state,
          extend: opts.extend,
          maxFee: maxFeeOption(opts.maxFee),
          secret: opts.secret,
        }),
      );
    },
  );

// The holder client. Read-only, needs no key, and
// takes no `--state`: it is the *holder's* command and a holder has no index.
//
// Its whole job is to refuse rather than guess. An archived key may read as
// absent over RPC exactly as a never-written one does (unobserved so far, but
// assumed), and "absent -> use the current balance" computes a silently
// wrong historical balance in the direction that pays money.
program
  .command('balance-at')
  .description("A holder's historical balance at a record date, or a refusal to guess one.")
  .requiredOption('--token <id>', 'the deployed cmtat_token contract id')
  .option('--engine <id>', 'the snapshot engine contract id (default: read from the token)')
  .requiredOption('--time <unix>', 'the record date, unix seconds')
  .option('--account <account>', 'the holder; omit to ask for total supply instead')
  .option('-n, --network <network>', NETWORK_HELP, 'testnet')
  .option('--rpc-url <url>', RPC_URL_HELP)
  .option('--secret <seed>', 'optional, and refused on mainnet; reading needs no funded account')
  .action(
    async (opts: {
      token: string;
      engine?: string;
      time: string;
      account?: string;
      network: string;
      rpcUrl?: string;
      secret?: string;
    }) => {
      const network = await resolveNetwork(opts.network, { rpcUrl: opts.rpcUrl, secret: opts.secret });
      process.exit(
        await balanceAtCommand(network, {
          token: opts.token,
          engine: opts.engine,
          time: opts.time,
          account: opts.account,
          secret: opts.secret,
        }),
      );
    },
  );

// The archival probe: real archival, observed on a public network.
//
// Separate from the maintenance commands above, and deliberately so: those
// exist to *prevent* archival, this one exists to *cause* it. It addresses its
// own throwaway contract and never names a token.
const probe = program
  .command('probe')
  .description('Deploy and watch an entry nobody keeps alive, to observe real archival.');

probe
  .command('deploy')
  .description('Deploy the probe, write one entry, and record which keys to watch.')
  .option('-n, --network <network>', TEST_NETWORK_HELP, 'testnet')
  .option('--skip-build', 'use the wasm already in tools/archival-probe/target/')
  .option('--secret <seed>', 'signing key; default is a throwaway funded from friendbot')
  .action(async (opts: { network: string; skipBuild?: boolean; secret?: string }) => {
    const network = await resolveNetwork(opts.network, { testOnly: true });
    process.exit(
      await probeDeployCommand(network, { secret: opts.secret, skipBuild: opts.skipBuild }),
    );
  });

probe
  .command('status')
  .description('Report both probe keys\' TTL, and what a caller invoking it now gets.')
  .requiredOption('--probe <id>', 'the deployed probe contract id')
  .option('-n, --network <network>', TEST_NETWORK_HELP, 'testnet')
  .option('--record', 'append this observation to the probe record')
  .action(async (opts: { probe: string; network: string; record?: boolean }) => {
    const network = await resolveNetwork(opts.network, { testOnly: true });
    process.exit(await probeStatusCommand(network, { probe: opts.probe, record: opts.record }));
  });

// A command that throws has failed to run, which is exit 2: exit 1 means
// something was repaired, found archived or needs attention (runbook §1). The
// stack only with CMTAT_DEBUG set (`errorText`): most throws are an operator's
// to act on, not a bug.
program.parseAsync(process.argv).catch((err) => {
  console.error(errorText(err));
  process.exit(2);
});
