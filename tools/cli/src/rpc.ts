/**
 * Talking to a Soroban network: accounts, invocations, and the restore path.
 *
 * # Why the restore handling lives here and not in a command
 *
 * Persistent entries archive, and a reader must restore before they can
 * read. Off-chain that is not automatic —
 * an archived entry may read as absent over RPC — so **every** invocation
 * this CLI makes goes through {@link invoke}, which checks the simulation's
 * `restorePreamble` and submits the restore first. From Protocol 23 the RPC
 * instead marks the entries for automatic restore in the transaction data,
 * which the submission restores. {@link read}, which never submits, reports
 * a `restorePreamble` as {@link RestoreNeededError} and returns a marked
 * simulation's value, which is the value a restore would bring back. Putting it in one place
 * means no command can forget it, which is the same argument the contract
 * makes for `ttl::extend` being a single function.
 */
import {
  Account,
  Address,
  BASE_FEE,
  Contract,
  FeeBumpTransaction,
  Keypair,
  Operation,
  SorobanDataBuilder,
  Transaction,
  TransactionBuilder,
  rpc,
  scValToNative,
  xdr,
} from '@stellar/stellar-sdk';

import {
  NETWORKS,
  NetworkConfig,
  ROLES,
  ROLE_NAMES,
  TEST_NETWORKS,
  allowsHttp,
  resolveNetworkConfig,
  rpcOrigin,
  scrubRpc,
} from './config';

export interface Ctx {
  network: NetworkConfig;
  server: rpc.Server;
  source: Keypair;
  /**
   * The largest fee, in stroops, this context offers for one transaction
   * (`--max-fee`; default {@link DEFAULT_MAX_FEE}). Checked before anything is
   * signed for submission: the resource fee comes from the RPC's simulation,
   * and nothing else bounds what a fee bump may offer.
   */
  maxFee: bigint;
}

/**
 * Retry a **transport** failure, never a contract one.
 *
 * A four-minute gate run dying on one `ECONNRESET` is noise, and noise in a
 * gate teaches people to re-run it until it passes — which is how a real
 * failure gets waved through. So transient socket errors are retried.
 *
 * The line this must not cross: anything the *contract* said. A simulation
 * error, a contract error code, a failed transaction — those are results, and
 * retrying them would be exactly the "swallow the error" defect `expectRejected`
 * guards against. Only errors that never reached the host are retried, matched
 * on transport-level identifiers alone.
 */
export async function withRetry<T>(what: string, body: () => Promise<T>): Promise<T> {
  const TRANSPORT = [
    'ECONNRESET',
    'ETIMEDOUT',
    'ENOTFOUND',
    'EAI_AGAIN',
    'socket hang up',
    'network timeout',
    'fetch failed',
  ];
  let lastErr: unknown;
  for (let attempt = 1; attempt <= 4; attempt += 1) {
    try {
      return await body();
    } catch (err) {
      const msg = messageOf(err);
      const transient = TRANSPORT.some((t) => msg.includes(t));
      if (!transient) throw err;
      lastErr = err;
      const backoff = 1000 * attempt;
      console.log(`       (transport error on ${what}, retrying in ${backoff}ms: ${msg})`);
      await new Promise((r) => setTimeout(r, backoff));
    }
  }
  throw lastErr;
}

/**
 * **Read your own writes.** A public RPC endpoint is load-balanced: a read sent
 * right after a transaction settles can reach a node a few ledgers behind,
 * which then answers from before that transaction — a balance not yet moved, a
 * binding not yet set, an account not yet funded, a stale sequence number that
 * gets the next submission rejected with `txBadSeq`. Testnet's public
 * endpoint does this: scenario steps fail on such reads while the ledger shows
 * each write has landed.
 *
 * So the process keeps the highest ledger any of its own transactions or
 * friendbot fundings landed in ({@link sawLedger}), and every ledger read and
 * simulation refuses an answer from a node behind it, retrying until one has
 * caught up. Both raw calls report the answering node's `latestLedger`, and
 * every read in the SDK goes through one of the two, `getAccount` included.
 */
let seenLedger = 0;

/** Raise the read floor to `ledger`, a ledger this process's own write landed in. */
export function sawLedger(ledger: number | undefined): void {
  if (typeof ledger === 'number' && Number.isFinite(ledger) && ledger > seenLedger) seenLedger = ledger;
}

/** The read floor: no read is accepted from a node behind this ledger. */
export function readFloor(): number {
  return seenLedger;
}

/** How long a read waits for a lagging node before failing, rather than answering stale. */
export const READ_FLOOR_TIMEOUT_MS = 60_000;

/**
 * Make `server`'s raw ledger reads and simulations refuse answers from behind
 * {@link readFloor}. Exported for its test; {@link connect} applies it.
 */
export function readYourWrites(server: rpc.Server, pauseMs = 1_000): rpc.Server {
  const raw = server as unknown as Record<string, (...args: unknown[]) => Promise<{ latestLedger?: number }>>;
  for (const name of ['_getLedgerEntries', '_simulateTransaction']) {
    const original = raw[name].bind(server);
    raw[name] = async (...args: unknown[]) => {
      const deadline = Date.now() + READ_FLOOR_TIMEOUT_MS;
      for (;;) {
        const res = await original(...args);
        const floor = readFloor();
        if (typeof res?.latestLedger !== 'number' || res.latestLedger >= floor) return res;
        if (Date.now() > deadline) {
          throw new Error(
            `${name.slice(1)}: the RPC stayed behind this run's own last write ` +
              `(answered at ledger ${res.latestLedger}, wrote at ${floor}) for ${READ_FLOOR_TIMEOUT_MS / 1000}s`,
          );
        }
        await new Promise((r) => setTimeout(r, pauseMs));
      }
    };
  }
  return server;
}

/**
 * How long one RPC request may take. Without it an RPC that accepts and never
 * answers holds a scheduled run for Node's five-minute default per attempt,
 * retried as a transport error, neither failing nor finishing. A timeout's
 * error is not a transport error ({@link withRetry}), so the part fails at
 * once: "timeout of … exceeded" when no answer began, and the SDK's "Cannot
 * convert undefined or null to object" when one began and stalled.
 */
export const RPC_TIMEOUT_MS = 60_000;

/**
 * The RPC client for `network`, with a request timeout. Set on the client's
 * defaults: `rpc.Server` declares a `timeout` option and reads only `headers`
 * and `allowHttp` (`@stellar/stellar-sdk` 16.4.1).
 */
export function rpcServer(network: NetworkConfig, timeoutMs: number = RPC_TIMEOUT_MS): rpc.Server {
  const server = new rpc.Server(network.rpcUrl, { allowHttp: allowsHttp(network.rpcUrl) });
  server.httpClient.defaults.timeout = timeoutMs;
  return server;
}

/**
 * What a failure says. The SDK throws a JSON-RPC error as a plain object, which
 * `String` prints as `[object Object]`. fetch's "fetch failed" keeps its reason
 * (a refused connection, an unknown host, a certificate) in `cause`. With
 * CMTAT_DEBUG set, an `Error` prints its stack as well, and the stack of its
 * `cause` when that is an `Error` too: an error rethrown with more context
 * keeps the original on `cause`, and its stack is the one that shows where the
 * failure started.
 */
export function errorText(err: unknown): string {
  const text = messageOf(err);
  if (!(err instanceof Error) || !process.env.CMTAT_DEBUG || !err.stack) return text;
  const cause = err.cause instanceof Error && err.cause.stack ? `\nCaused by: ${err.cause.stack}` : '';
  return `${text}\n${err.stack}${cause}`;
}

/** The error's text without its stack: what {@link errorText} prints when CMTAT_DEBUG is unset. */
export function messageOf(err: unknown): string {
  if (err instanceof Error) {
    const cause = err.cause as { code?: unknown; message?: unknown } | undefined;
    const why = cause && typeof cause === 'object' ? (cause.code ?? cause.message) : undefined;
    return typeof why === 'string' && !err.message.includes(why) ? `${err.message} (${why})` : err.message;
  }
  if (err && typeof err === 'object') {
    const { code, message } = err as { code?: unknown; message?: unknown };
    if (typeof message === 'string') return code === undefined ? message : `${message} (${String(code)})`;
    try {
      return JSON.stringify(err, (_k, v) => (typeof v === 'bigint' ? v.toString() : v));
    } catch {
      return String(err);
    }
  }
  return String(err);
}

export function connect(network: NetworkConfig, source: Keypair, maxFee: bigint = DEFAULT_MAX_FEE): Ctx {
  return {
    network,
    server: readYourWrites(rpcServer(network)),
    source,
    maxFee,
  };
}

/**
 * Why the RPC at `network.rpcUrl` cannot serve `network`, or `undefined` when
 * it can. An operator's `--rpc-url` may point at another network, and the
 * mismatch is otherwise quiet: reads answer from that network, and only a
 * submission fails, on its signature.
 */
export async function rpcNetworkMismatch(
  network: NetworkConfig,
  server: Pick<rpc.Server, 'getNetwork'> = rpcServer(network),
): Promise<string | undefined> {
  const { passphrase } = await withRetry('getNetwork', () => server.getNetwork());
  if (passphrase === network.networkPassphrase) return undefined;
  return `the RPC at ${rpcOrigin(network.rpcUrl)} serves '${passphrase}', not ${network.name} ('${network.networkPassphrase}')`;
}

/**
 * The network a command runs against, or why it cannot run: a usage error,
 * which the caller reports with exit 2, as it does every failure to run.
 *
 * `testOnly` is the scenarios' and the probe's: {@link TEST_NETWORKS} and
 * their bundled RPCs, `$CMTAT_RPC_URL` ignored. Every other command takes any
 * network, and an RPC from `rpcUrl` or else `$CMTAT_RPC_URL`, which mainnet
 * requires; an RPC so named is asked which network it serves before anything
 * runs. On mainnet a `secret` passed as an argument is refused: it would stay
 * in shell history and the process list, and nothing stops the fee payer from
 * being the issuer's admin.
 */
export async function selectNetwork(
  name: string,
  opts: { rpcUrl?: string; testOnly?: boolean; secret?: string },
  env: NodeJS.ProcessEnv = process.env,
  mismatch: (network: NetworkConfig) => Promise<string | undefined> = rpcNetworkMismatch,
): Promise<NetworkConfig | string> {
  const rpcUrl = opts.testOnly ? undefined : opts.rpcUrl?.trim() || env.CMTAT_RPC_URL;
  const network = resolveNetworkConfig(name, rpcUrl, opts.testOnly ? TEST_NETWORKS : undefined);
  if (typeof network === 'string') return network;
  if (network.name === 'mainnet' && opts.secret !== undefined) {
    return 'on mainnet, pass the signing key in CMTAT_SECRET_KEY, not --secret';
  }
  if (network.rpcUrl === NETWORKS[network.name].rpcUrl) return network;
  try {
    return (await mismatch(network)) ?? network;
  } catch (err) {
    // The SDK or the provider may quote the URL, whose path or query may hold a key.
    const msg = scrubRpc(errorText(err).split('\n')[0], network.rpcUrl);
    return `cannot ask the RPC at ${rpcOrigin(network.rpcUrl)} which network it serves: ${msg}`;
  }
}

async function account(ctx: Ctx, kp: Keypair): Promise<Account> {
  return withRetry('getAccount', () => ctx.server.getAccount(kp.publicKey()));
}

/** Poll until a submitted transaction leaves PENDING. */
async function settle(ctx: Ctx, hash: string): Promise<rpc.Api.GetTransactionResponse> {
  const deadline = Date.now() + 90_000;
  // Ledgers close every ~5s; polling faster only burns requests.
  for (;;) {
    const got = await withRetry('getTransaction', () => ctx.server.getTransaction(hash));
    if (got.status !== rpc.Api.GetTransactionStatus.NOT_FOUND) {
      // Applied, successfully or not: no later read may come from before it.
      sawLedger(got.ledger);
      return got;
    }
    if (Date.now() > deadline) throw new Error(`transaction ${hash} did not settle within 90s`);
    await new Promise((r) => setTimeout(r, 2_000));
  }
}

/**
 * The largest fee a plain transaction envelope can carry: its `fee` field is a
 * u32. A Soroban transaction whose fee is larger goes out as a fee bump
 * ({@link seal}).
 */
export const MAX_TX_FEE = 4_294_967_295n;

/**
 * The largest resource fee stellar-core accepts on any transaction, fee bump
 * included: `MAX_RESOURCE_FEE = 1LL << 50` in `TransactionFrame.cpp`, about
 * 112 million XLM.
 */
export const MAX_RESOURCE_FEE = 1n << 50n;

/**
 * The default `--max-fee`: what a plain transaction's u32 field can carry, so
 * by default the CLI offers no more than a plain transaction could. A fee
 * bump above it is sent only when the operator raises the ceiling. The fee
 * offered is the RPC's simulated resource fee, padded about 15%; the network
 * charges what the transaction consumed and refunds the rest, but the payer
 * must hold the whole offer.
 */
export const DEFAULT_MAX_FEE = MAX_TX_FEE;

/**
 * The scenarios' `--max-fee` default, a testnet budget: fresh code on testnet
 * lives 7 days, and its 120-day extension needs a fee bump (5,402,818,127
 * offered for the vault's code on testnet). About 2.3 times the u32 maximum, within a
 * friendbot account's 10,000 XLM.
 */
export const SCENARIO_MAX_FEE = 10_000_000_000n;

/** Ledgers per day at the 5-second close time. */
export const LEDGERS_PER_DAY = 17_280;

/** Code entries below this remaining life are extended before a deploy. */
export const CODE_TTL_THRESHOLD = 90 * LEDGERS_PER_DAY;

/** The life the CLI extends a contract's code to; contracts never extend it. */
export const CODE_TTL_TARGET = 120 * LEDGERS_PER_DAY;

/**
 * The `extendTo` (ledgers from now) that brings a code entry with `remaining`
 * ledgers of life up to {@link CODE_TTL_TARGET}, in one transaction, or
 * `undefined` when the entry is already at or above `thresholdLedgers`
 * (default {@link CODE_TTL_THRESHOLD}), or at or above the target itself: an
 * extension to less life than the entry has is a no-op that still pays.
 */
export function codeExtendTo(
  remaining: number,
  thresholdLedgers: number = CODE_TTL_THRESHOLD,
): number | undefined {
  if (remaining >= thresholdLedgers || remaining >= CODE_TTL_TARGET) return undefined;
  return CODE_TTL_TARGET;
}

/**
 * Set a built Soroban transaction's declared resource fee. The `fee` field
 * gets `inclusionFee` plus that resource fee when the sum fits its u32, and
 * `inclusionFee` alone when it does not, for {@link seal} to wrap the
 * transaction in a fee bump.
 *
 * `tx` must have been built with a resource fee that keeps its own `fee`
 * field encodable: the SDK's builder adds the resource fee to the field, and
 * an over-u32 field fails at signing with an opaque XDR error.
 */
function declareResourceFee(tx: Transaction, inclusionFee: bigint, resourceFee: bigint, what: string): Transaction {
  // `inclusionFee` is the whole of `tx`'s classic fee: every caller builds its
  // transaction with `BASE_FEE` and a zero or placeholder resource fee.
  if (resourceFee > MAX_RESOURCE_FEE) {
    throw new Error(`${what}: resource fee ${resourceFee} stroops exceeds the network maximum ${MAX_RESOURCE_FEE}`);
  }
  const env = tx.toEnvelope();
  const total = inclusionFee + resourceFee;
  env.v1().tx().fee(Number(total <= MAX_TX_FEE ? total : inclusionFee));
  env.v1().tx().ext().sorobanData().resourceFee(xdr.Int64.fromString(resourceFee.toString()));
  return TransactionBuilder.fromXDR(env, tx.networkPassphrase) as Transaction;
}

/** Whether `tx` declares more resource fee than its own `fee` field covers. */
function needsFeeBump(tx: Transaction): boolean {
  const data = tx.toEnvelope().v1().tx().ext().value() as xdr.SorobanTransactionData | undefined;
  if (!data || typeof (data as { resourceFee?: unknown }).resourceFee !== 'function') return false;
  return BigInt(data.resourceFee().toString()) > BigInt(tx.fee);
}

/**
 * Assemble a simulated transaction with the simulated resource fee in full.
 *
 * When the fee does not fit the envelope's u32 `fee` field the transaction is
 * built with only the inclusion fee in that field, and {@link seal} sends it
 * as a fee bump, whose fee is an i64.
 */
export function assemble(
  tx: Transaction,
  sim: rpc.Api.SimulateTransactionSuccessResponse | rpc.Api.SimulateTransactionRestoreResponse,
  what: string,
  minResourceFee: bigint = 0n,
): Transaction {
  // `assembleTransaction` takes exactly one operation, and a built
  // transaction's `fee` is already the total inclusion fee.
  const inclusionFee = BigInt(tx.fee);
  const simulated = BigInt(sim.transactionData.build().resourceFee().toString());
  // A floor above the simulation only raises the refundable budget: the
  // network charges what is used and refunds the rest.
  const resourceFee = simulated > minResourceFee ? simulated : minResourceFee;
  if (resourceFee === simulated && inclusionFee + resourceFee <= MAX_TX_FEE) {
    return rpc.assembleTransaction(tx, sim).build();
  }
  // A placeholder keeps the built `fee` field encodable; the real resource fee
  // is declared on the envelope afterwards. On a copy: the caller's simulation
  // keeps its fee.
  const placeholder = {
    ...sim,
    transactionData: new SorobanDataBuilder(sim.transactionData.build().toXDR()).setResourceFee(1),
  } as typeof sim;
  return declareResourceFee(rpc.assembleTransaction(tx, placeholder).build(), inclusionFee, resourceFee, what);
}

/** What {@link seal} returns, ready to send. */
export interface Sealed {
  envelope: Transaction | FeeBumpTransaction;
  /** The fee the envelope offers: the fee bump's when there is one. */
  fee: bigint;
  feeBumped: boolean;
}

/**
 * Sign `tx`, and when it declares more resource fee than its u32 `fee` field
 * can hold, wrap it in a fee bump paid by the same account.
 *
 * Code rent is priced on the parsed module's in-memory size, so extending or
 * restoring a large module's code can cost more than a u32 fee field holds: on
 * testnet a 7-to-120-day extension of the vault's code offered
 * 5,402,818,127 stroops and was charged 4,698,097,089. A fee bump's fee is an
 * i64, and since protocol 23 stellar-core lets a fee-bumped Soroban
 * transaction declare a resource fee above its inner `fee` field
 * (`TransactionFrame.cpp` in stellar-core v29.0.0, "allow fee bump
 * transactions to have an inner transaction with insufficient full fee"), up
 * to {@link MAX_RESOURCE_FEE}. What this CLI offers is bounded by the
 * context's `maxFee` ({@link checkMaxFee}).
 */
export function seal(tx: Transaction, signers: Keypair[]): Sealed {
  for (const s of signers) tx.sign(s);
  if (!needsFeeBump(tx)) return { envelope: tx, fee: BigInt(tx.fee), feeBumped: false };
  const payer = signers.find((s) => s.publicKey() === tx.source);
  if (!payer) throw new Error(`fee bump: the transaction source ${tx.source} is not among the signers`);
  const bump = TransactionBuilder.buildFeeBumpTransaction(payer, BASE_FEE, tx, tx.networkPassphrase);
  bump.sign(payer);
  return { envelope: bump, fee: BigInt(bump.fee), feeBumped: true };
}

/**
 * Refuse a sealed transaction whose offered fee exceeds the context's
 * `maxFee`, before it is sent.
 */
export function checkMaxFee(ctx: Ctx, sealed: Sealed, what: string): void {
  const max = ctx.maxFee ?? DEFAULT_MAX_FEE;
  if (sealed.fee <= max) return;
  throw new Error(
    `${what}: offered fee ${sealed.fee} stroops${sealed.feeBumped ? ' (as a fee bump)' : ''} exceeds ` +
      `--max-fee ${max}; nothing was sent. A large code entry's 120-day extension or restore can ` +
      `exceed ${MAX_TX_FEE} on its own: raise --max-fee to allow it, and fund the signing key ` +
      `for the whole offer.`,
  );
}

/** The fee a settled transaction was charged, when the node reports it. */
export function feeCharged(settled: rpc.Api.GetTransactionResponse): bigint | undefined {
  try {
    const r = (settled as { resultXdr?: xdr.TransactionResult }).resultXdr;
    return r ? BigInt(r.feeCharged().toString()) : undefined;
  } catch {
    return undefined;
  }
}

async function signSend(ctx: Ctx, tx: Transaction, signers: Keypair[], what: string) {
  const sealed = seal(tx, signers);
  checkMaxFee(ctx, sealed, what);
  const sent = await withRetry('sendTransaction', () => ctx.server.sendTransaction(sealed.envelope));
  if (sent.status === 'ERROR') {
    throw new Error(
      `${what}: submission rejected (offered fee ${sealed.fee} stroops${sealed.feeBumped ? ', fee bump' : ''}): ` +
        JSON.stringify(sent.errorResult, null, 2),
    );
  }
  const settled = await settle(ctx, sent.hash);
  if (settled.status !== rpc.Api.GetTransactionStatus.SUCCESS) {
    throw new Error(`transaction ${sent.hash} failed: ${settled.status}\n${diagnose(settled)}`);
  }
  return { hash: sent.hash, response: settled, sealed };
}

/**
 * Submit the restore transaction a simulation asked for.
 *
 * This is the restore mechanism, and the reason it is not a contract
 * function: an archived entry never reaches contract logic, so restoring is
 * something the *submitter* does and pays for.
 */
export async function submitRestore(
  ctx: Ctx,
  preamble: rpc.Api.SimulateTransactionRestoreResponse['restorePreamble'],
  signer: Keypair,
) {
  const src = await account(ctx, signer);
  const data = preamble.transactionData.build();
  // The larger of the two figures the preamble carries: `minResourceFee`, and
  // the resource fee its transaction data declares.
  const declared = BigInt(data.resourceFee().toString());
  const minimum = BigInt(preamble.minResourceFee);
  const resourceFee = declared > minimum ? declared : minimum;
  // Built with a placeholder resource fee, declared in full afterwards: a
  // large code entry's restore can cost more than the u32 `fee` field holds.
  data.resourceFee(xdr.Int64.fromString('1'));
  const tx = new TransactionBuilder(src, {
    fee: BASE_FEE,
    networkPassphrase: ctx.network.networkPassphrase,
  })
    .setSorobanData(data)
    .addOperation(Operation.restoreFootprint({}))
    .setTimeout(60)
    .build();
  return signSend(ctx, declareResourceFee(tx, BigInt(BASE_FEE), resourceFee, 'restore'), [signer], 'restore');
}

/**
 * Pull the failure out of a settled transaction.
 *
 * Worth the code: a transaction that **simulated cleanly and then trapped on
 * apply** is the one class of failure the contract test suite cannot produce,
 * and the raw `resultXdr` says only `invokeHostFunctionTrapped`. The
 * diagnostic events in the meta say which host function and why. Without this
 * the gate reports "it failed" and an operator is no better off than before
 * they ran it.
 */
function diagnose(settled: rpc.Api.GetTransactionResponse): string {
  const lines: string[] = [];
  const anySettled = settled as unknown as {
    resultXdr?: { toXDR(fmt: string): string };
    diagnosticEventsXdr?: unknown[];
    resultMetaXdr?: unknown;
  };
  try {
    const events = (settled as unknown as { diagnosticEventsXdr?: xdr.DiagnosticEvent[] })
      .diagnosticEventsXdr;
    if (events?.length) {
      for (const ev of events) {
        try {
          const body = ev.event().body().v0();
          const topics = body
            .topics()
            .map((t) => JSON.stringify(scValToNative(t)))
            .join(', ');
          lines.push(`    [${topics}] ${JSON.stringify(scValToNative(body.data()))}`);
        } catch {
          lines.push('    (undecodable diagnostic event)');
        }
      }
    }
  } catch {
    /* fall through to the raw result below */
  }
  if (!lines.length && anySettled.resultXdr) {
    try {
      lines.push(`    resultXdr: ${anySettled.resultXdr.toXDR('base64')}`);
    } catch {
      /* nothing more to say */
    }
  }
  return lines.length ? lines.join('\n') : '    (no diagnostic events returned by the node)';
}

/**
 * Thrown by {@link read} when the network answers with a `restorePreamble`,
 * carrying the ledger keys it named. A simulation that marks entries for
 * automatic restore instead answers, and {@link readMarked} returns those.
 *
 * The keys are the ones the network named, so they are what it actually wants
 * restored rather than what the caller assumed. The message names them, so an
 * operator sees which contract's entry is archived, not only that one is.
 */
export class RestoreNeededError extends Error {
  readonly keys: xdr.LedgerKey[];

  constructor(method: string, keys: xdr.LedgerKey[]) {
    super(
      `${method} needs ${keys.length === 1 ? 'an archived entry' : keys.length > 1 ? `${keys.length} archived entries` : 'archived entries'} restored first` +
        `${keys.length ? `: ${keys.map(keyName).join(', ')}` : ''} — this is a read path, ` +
        `so restoring is the caller's decision, not ours. Run \`cmtat-cli restore\`.`,
    );
    this.name = 'RestoreNeededError';
    this.keys = keys;
  }
}

/** Role ids by name, for naming role entries: the ids' own names where the token grants by another. */
const ROLE_BY_ID = new Map<bigint, string>(
  (Object.keys(ROLES) as Array<keyof typeof ROLES>).map((k) => [
    ROLES[k],
    (ROLE_NAMES as Record<string, string>)[k] ?? k.toLowerCase(),
  ]),
);

/**
 * A ledger key as an operator reads it: the contract and which of its entries,
 * `CABC…WXYZ instance`, `CABC…WXYZ AddressFrozen(GABC…WXYZ)` (a `DataKey`
 * variant and its fields, a role id by its name), or the code's hash.
 */
export function keyName(key: xdr.LedgerKey): string {
  const short = (s: string) => `${s.slice(0, 4)}…${s.slice(-4)}`;
  switch (key.switch().name) {
    case 'contractCode':
      return `code ${short(key.contractCode().hash().toString('hex'))}`;
    case 'contractData': {
      const cd = key.contractData();
      const k = cd.key();
      let what = 'data';
      if (k.switch().name === 'scvLedgerKeyContractInstance') what = 'instance';
      else if (k.switch().name === 'scvSymbol') what = k.sym().toString();
      else if (k.switch().name === 'scvVec' && k.vec()?.[0]?.switch().name === 'scvSymbol') {
        const [head, ...fields] = k.vec()!;
        what = head.sym().toString();
        const role = what.startsWith('Role');
        const field = (v: xdr.ScVal): string => {
          switch (v.switch().name) {
            case 'scvAddress':
              return short(Address.fromScAddress(v.address()).toString());
            case 'scvU64': {
              const n = BigInt(v.u64().toString());
              return (role && ROLE_BY_ID.get(n)) || n.toString();
            }
            case 'scvU32':
              return String(v.u32());
            case 'scvSymbol':
              return v.sym().toString();
            default:
              return '…';
          }
        };
        if (fields.length > 0) what += `(${fields.map(field).join(', ')})`;
      }
      return `${short(Address.fromScAddress(cd.contract()).toString())} ${what}`;
    }
    default:
      return key.switch().name;
  }
}

/** The keys of a `restorePreamble`'s footprint. */
function preambleKeys(preamble: rpc.Api.SimulateTransactionRestoreResponse['restorePreamble']): xdr.LedgerKey[] {
  const fp = preamble.transactionData.build().resources().footprint();
  return [...fp.readOnly(), ...fp.readWrite()];
}

/**
 * The entries a successful simulation marks for automatic restore. From
 * Protocol 23 the RPC answers a call that touches an archived entry with no
 * `restorePreamble`: it simulates as if the entry were restored, and lists it,
 * by its index in the read-write footprint, in the transaction data's
 * `archivedSorobanEntries`, which a submission then restores and pays for.
 * Observed on testnet at protocol 30, ledger 5,554,009, on the archival probe
 * (runbook appendix). The index is into the read-write footprint (CAP-0066);
 * one outside it is a malformed answer, and throws.
 */
export function archivedKeys(sim: rpc.Api.SimulateTransactionResponse): xdr.LedgerKey[] {
  if (!rpc.Api.isSimulationSuccess(sim)) return [];
  const builder = sim.transactionData as unknown as { build?: () => xdr.SorobanTransactionData };
  if (typeof builder?.build !== 'function') return [];
  const data = builder.build();
  if (data.ext().switch() !== 1) return [];
  const readWrite = data.resources().footprint().readWrite();
  return data
    .ext()
    .resourceExt()
    .archivedSorobanEntries()
    .map((i) => {
      const k = readWrite[i];
      if (k === undefined) throw new Error(`simulation marks entry ${i} for restore, outside its ${readWrite.length}-entry read-write footprint`);
      return k;
    });
}

export interface InvokeResult<T = unknown> {
  hash: string;
  returnValue: T;
  /** Archived entries were restored: by a separate restore first, or by this transaction itself. */
  restored: boolean;
  /**
   * The contract events the transaction emitted, from every contract it
   * touched, in order. Read back from the settled transaction, so these are
   * what the ledger recorded, not what simulation predicted.
   */
  events: xdr.ContractEvent[];
}

/**
 * Invoke a contract function, restoring archived entries first if the network
 * says they are needed.
 *
 * `signer` defaults to the context's source account. A different signer is
 * needed wherever the contract authenticates a `caller` that is not the
 * transaction source — which is most privileged calls here, since every
 * privileged entry point takes an explicit `caller` and calls
 * `require_auth()` on it.
 *
 * No `fee` option. `assemble` sets the real resource fee from simulation
 * regardless of what `TransactionBuilder` is given here, so
 * `BASE_FEE` (the classic-fee floor) does not need to vary, and no command in
 * this CLI's scope has a reason to override it. An option no caller supplies
 * is surface nothing exercises, and a CLI flag for it is the same dead
 * parameter one layer up. Add both together if a caller needs them.
 */
export async function invoke<T = unknown>(
  ctx: Ctx,
  contractId: string,
  method: string,
  args: xdr.ScVal[],
  opts: { signer?: Keypair } = {},
): Promise<InvokeResult<T>> {
  const signer = opts.signer ?? ctx.source;
  const src = await account(ctx, signer);
  const contract = new Contract(contractId);

  let tx = new TransactionBuilder(src, {
    fee: BASE_FEE,
    networkPassphrase: ctx.network.networkPassphrase,
  })
    .addOperation(contract.call(method, ...args))
    .setTimeout(60)
    .build();

  let sim = await withRetry('simulateTransaction', () => ctx.server.simulateTransaction(tx));
  let restored = false;

  if (rpc.Api.isSimulationRestore(sim)) {
    // The archived-entry case. Restore, then re-simulate against the restored
    // state — the original simulation's footprint is not reusable, because the
    // restore changed the entries it referred to.
    await submitRestore(ctx, sim.restorePreamble, signer);
    restored = true;
    const refreshed = await account(ctx, signer);
    tx = new TransactionBuilder(refreshed, {
      fee: BASE_FEE,
      networkPassphrase: ctx.network.networkPassphrase,
    })
      .addOperation(contract.call(method, ...args))
      .setTimeout(60)
      .build();
    sim = await ctx.server.simulateTransaction(tx);
  }

  if (rpc.Api.isSimulationError(sim)) {
    throw new Error(`${method} failed in simulation: ${sim.error}`);
  }

  // From Protocol 23 the simulation marks archived entries instead of
  // returning a preamble, and the submitted transaction restores them. Read
  // before submitting: `archivedKeys` refuses a malformed marking, and a throw
  // after the transaction landed would report a state change as a failure.
  const restoresItself = archivedKeys(sim).length > 0;
  const prepared = assemble(tx, sim, method);
  const { hash, response } = await signSend(ctx, prepared, [signer], method);
  if (restoresItself) restored = true;

  const success = response.status === rpc.Api.GetTransactionStatus.SUCCESS;
  const returnValue =
    success && response.returnValue ? (scValToNative(response.returnValue) as T) : (undefined as T);
  const events = success ? (response.events?.contractEventsXdr ?? []).flat() : [];

  return { hash, returnValue, restored, events };
}

/**
 * Read a contract function without submitting anything.
 *
 * **This does not extend any TTL**, and that is a trap: TTL
 * extension is a ledger write, so a monitoring tool that polls by simulation
 * refreshes nothing and will report a healthy contract right up until it
 * archives. Use {@link invoke} when the refresh is the point.
 */
export async function read<T = unknown>(
  ctx: Ctx,
  contractId: string,
  method: string,
  args: xdr.ScVal[] = [],
): Promise<T> {
  return (await readMarked<T>(ctx, contractId, method, args)).value;
}

/** {@link read}, with the entries the simulation marks for automatic restore ({@link archivedKeys}). */
export async function readMarked<T = unknown>(
  ctx: Ctx,
  contractId: string,
  method: string,
  args: xdr.ScVal[] = [],
): Promise<{ value: T; archived: xdr.LedgerKey[] }> {
  // The source account is **constructed locally, not fetched.** A read is
  // simulated and never submitted, so the sequence number is never used and the
  // account need not exist on the network at all.
  //
  // This matters beyond saving a round-trip: `status` and `balance-at` are
  // read-only commands that a holder or a monitoring job runs, and requiring a
  // *funded* account to ask a question would put a funding step in front of
  // every read. Item 20's "anyone may know" is weaker if
  // reading a historical balance first requires an account someone paid for.
  const src = new Account(ctx.source.publicKey(), '0');
  const tx = new TransactionBuilder(src, {
    fee: BASE_FEE,
    networkPassphrase: ctx.network.networkPassphrase,
  })
    .addOperation(new Contract(contractId).call(method, ...args))
    .setTimeout(60)
    .build();

  const sim = await withRetry('simulateTransaction', () => ctx.server.simulateTransaction(tx));
  if (rpc.Api.isSimulationError(sim)) {
    throw new Error(`${method} failed in simulation: ${sim.error}`);
  }
  if (rpc.Api.isSimulationRestore(sim)) {
    // Attach the **actual** keys the network says need restoring.
    //
    // Without them a caller can only guess, and the obvious guess is wrong:
    // reporting `AccountCursor(A)` for any restore-needed result misses that
    // `snapshot_balance_of` also reads `Balance(A)` on its fall-through path.
    // When `Balance(A)` is the archived one, the holder is told to run a
    // command that restores cursors and entries and never touches it — so the
    // restore succeeds, the read fails identically, and there is no way out of
    // the loop.
    throw new RestoreNeededError(method, preambleKeys(sim.restorePreamble));
  }
  // From Protocol 23 an archived entry comes back as a value, computed as
  // though restored, with the entry marked (`archivedKeys`). A restore brings
  // back the same entry, so the value is the true one and is returned; what is
  // archived is found from the entries' TTL (`status`, `restore`).
  // Not `undefined as T`. A read that produced no result is a failure, and
  // returning a lie typed as the caller's success type surfaces downstream as
  // `balance  undefined` printed where a number belongs.
  if (!('result' in sim) || !sim.result) {
    throw new Error(`${method} simulated without returning a value`);
  }
  return { value: scValToNative(sim.result.retval) as T, archived: archivedKeys(sim) };
}

/**
 * The current ledger's own close time, in Unix seconds — the clock the
 * contract judges against (`ledger().timestamp()`), never this machine's.
 *
 * A scenario that computes "20 seconds from now" from `Date.now()` and a
 * scenario that computes it from the RPC node's ledger clock can disagree —
 * the same class of mistake `snapshot.ts`'s `readRegistry` avoids by deriving
 * the eligible slot from `get_next_snapshots()` rather than a local clock. So
 * this reads the RPC's own notion of "now" instead of the caller's.
 *
 * `getTransaction` reports `latestLedgerCloseTime` regardless of whether the
 * queried hash exists — it is metadata about the node's ledger state, not
 * about the transaction — so a lookup on a well-formed but unused hash is a
 * free way to read it without submitting anything.
 */
export async function ledgerTime(ctx: Ctx): Promise<number> {
  const got = await withRetry('getTransaction', () => ctx.server.getTransaction('0'.repeat(64)));

  // `Number(...)` is load-bearing, not defensive tidying. The RPC returns
  // `latestLedgerCloseTime` as a **string**, and the SDK's type says `number`,
  // so nothing here or in `tsc` objects — but `ledgerTime(ctx) + 20` then
  // concatenates instead of adding, turning a record date into one thousands
  // of years out, which a scenario then waits for until it times out. The type
  // checker cannot catch it.
  const closeTime = Number(got.latestLedgerCloseTime);
  if (!Number.isFinite(closeTime) || closeTime <= 0) {
    throw new Error(`ledgerTime: RPC returned an unusable close time: ${got.latestLedgerCloseTime}`);
  }
  return closeTime;
}

/** Upload a wasm blob and return its hash. */
export async function uploadWasm(ctx: Ctx, wasm: Buffer): Promise<string> {
  const src = await account(ctx, ctx.source);
  const tx = new TransactionBuilder(src, {
    fee: BASE_FEE,
    networkPassphrase: ctx.network.networkPassphrase,
  })
    .addOperation(Operation.uploadContractWasm({ wasm }))
    .setTimeout(120)
    .build();

  const sim = await ctx.server.simulateTransaction(tx);
  if (rpc.Api.isSimulationError(sim)) throw new Error(`upload failed: ${sim.error}`);
  const prepared = assemble(tx, sim, 'upload');
  const { response } = await signSend(ctx, prepared, [ctx.source], 'upload');
  if (!response.returnValue) throw new Error('upload returned no wasm hash');
  return Buffer.from(response.returnValue.bytes()).toString('hex');
}

/**
 * Extend a wasm code entry to {@link CODE_TTL_TARGET} when it has less than
 * {@link CODE_TTL_THRESHOLD} left, in one transaction (see {@link seal} for a
 * fee above {@link MAX_TX_FEE}).
 *
 * Contracts never extend their own code, and a fresh upload on testnet
 * lives 7 days, so a deploy extends it first.
 */
export async function ensureCodeTtl(ctx: Ctx, wasmHash: string, label: string): Promise<void> {
  await extendCodeTtl(ctx, wasmHash, label, ctx.source, CODE_TTL_THRESHOLD);
}

/** What {@link extendCodeTtl} did; `undefined` when the entry needed nothing. */
export interface CodeExtension {
  extendTo: number;
  hash: string;
  /** The fee offered, the fee bump's when there is one. */
  fee: bigint;
  charged: bigint | undefined;
  feeBumped: boolean;
}

/**
 * {@link ensureCodeTtl} with a caller-supplied signer and threshold, for the
 * maintenance commands that keep deployed contracts' code alive.
 */
export async function extendCodeTtl(
  ctx: Ctx,
  wasmHash: string,
  label: string,
  signer: Keypair,
  thresholdLedgers: number,
  // Declare at least this resource fee. Only `scenario happy-path` sets it,
  // above the u32 field, so the fee-bump path is exercised on testnet whatever
  // testnet's rent costs that day.
  minResourceFee: bigint = 0n,
): Promise<CodeExtension | undefined> {
  const key = xdr.LedgerKey.contractCode(
    new xdr.LedgerKeyContractCode({ hash: Buffer.from(wasmHash, 'hex') }),
  );
  const entries = await withRetry('getLedgerEntries', () => ctx.server.getLedgerEntries(key));
  const entry = entries.entries[0];
  if (!entry || entry.liveUntilLedgerSeq === undefined) {
    throw new Error(`${label}: code entry ${wasmHash} not found (archived, or never uploaded)`);
  }
  const latest = await withRetry('getLatestLedger', () => ctx.server.getLatestLedger());
  const extendTo = codeExtendTo(entry.liveUntilLedgerSeq - latest.sequence, thresholdLedgers);
  if (extendTo === undefined) return undefined;
  const src = await account(ctx, signer);
  const tx = new TransactionBuilder(src, {
    fee: BASE_FEE,
    networkPassphrase: ctx.network.networkPassphrase,
  })
    .addOperation(Operation.extendFootprintTtl({ extendTo }))
    .setSorobanData(new SorobanDataBuilder().setReadOnly([key]).build())
    .setTimeout(120)
    .build();
  const sim = await withRetry('simulateTransaction', () => ctx.server.simulateTransaction(tx));
  if (rpc.Api.isSimulationError(sim)) throw new Error(`${label}: code extension failed: ${sim.error}`);
  const prepared = assemble(tx, sim, `${label} code extension`, minResourceFee);
  const { hash, response, sealed } = await signSend(ctx, prepared, [signer], `${label} code extension`);
  const charged = feeCharged(response);
  console.log(
    `       ${label}: code extended to ${Math.round(extendTo / LEDGERS_PER_DAY)} days ` +
      `(fee ${sealed.fee}${sealed.feeBumped ? ', fee-bumped' : ''}, charged ${charged ?? 'unreported'})`,
  );
  return { extendTo, hash, fee: sealed.fee, charged, feeBumped: sealed.feeBumped };
}

/**
 * Deploy a contract from an uploaded wasm hash, running its constructor.
 * Fresh code is extended first (see {@link ensureCodeTtl}); `label` names the
 * contract in that output and in fee errors.
 */
export async function deployContract(
  ctx: Ctx,
  wasmHash: string,
  constructorArgs: xdr.ScVal[],
  label: string = wasmHash.slice(0, 16),
): Promise<string> {
  await ensureCodeTtl(ctx, wasmHash, label);
  const src = await account(ctx, ctx.source);
  const tx = new TransactionBuilder(src, {
    fee: BASE_FEE,
    networkPassphrase: ctx.network.networkPassphrase,
  })
    .addOperation(
      Operation.createCustomContract({
        wasmHash: Buffer.from(wasmHash, 'hex'),
        address: Address.fromString(ctx.source.publicKey()),
        constructorArgs,
      }),
    )
    .setTimeout(120)
    .build();

  const sim = await ctx.server.simulateTransaction(tx);
  if (rpc.Api.isSimulationError(sim)) throw new Error(`deploy failed: ${sim.error}`);
  const prepared = assemble(tx, sim, `${label} deploy`);
  const { response } = await signSend(ctx, prepared, [ctx.source], `${label} deploy`);
  if (!response.returnValue) throw new Error('deploy returned no contract address');
  return Address.fromScVal(response.returnValue).toString();
}
