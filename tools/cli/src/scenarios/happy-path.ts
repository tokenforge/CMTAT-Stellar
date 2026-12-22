/**
 * The happy path, end to end, on a real network.
 *
 * Deploy → wire → issue → move → snapshot → distribute → claim, plus the
 * document surface. Every step asserts; the run exits non-zero if any fails.
 *
 * # What this is actually for
 *
 * The Rust test suites run in `soroban-sdk`'s test environment, which does
 * not archive entries, does not charge fees, does not enforce footprint limits
 * and resolves cross-contract calls in-process. This runs on a real ledger. The
 * two things most exposed by that gap are:
 *
 * 1. **The vault's cross-contract snapshot reads.** `open_claims` and `claim`
 *    compute entitlements from `snapshot_balance_of` and
 *    `snapshot_total_supply` called *into the snapshot engine*, across a
 *    contract boundary. The vault custodies a third
 *    party's settlement asset on the strength of those numbers.
 * 2. **The wiring.** Six bindings on Standard and Standard+Debt, four on
 *    Light, one kind of which fails closed as a total outage if missed (see
 *    `deploy.ts`).
 *
 * Both are step-by-step here rather than bundled, so a failure names itself.
 *
 * # A hazard of the real ledger, not of this scenario
 *
 * A transfer that **simulates before a record date and applies after it**
 * traps: `scecExceededLimit`, "trying to access contract data key outside of
 * the footprint", on `AccountCursor(holder)`.
 *
 * The cause is structural, not a bug. The engine's write path only records a
 * pre-state when a snapshot's time has already passed
 * (`eligible_snapshot_time`), so the *footprint itself* is a function of
 * `ledger().timestamp()`. Simulate at T-1 and the footprint has no cursor
 * keys; apply at T+1 and the contract must write them. The host refuses.
 *
 * It fails **closed** — no wrong state is written and a resubmission after the
 * boundary succeeds — but any transfer submitted in the seconds before a
 * record date is exposed, and an ordinary wallet simulates and submits exactly
 * this way. Nothing in the contract can fix it; the mitigations are
 * client-side (pad the footprint with the cursor keys, or retry). It is
 * precisely the class of thing `soroban-sdk`'s test environment cannot produce.
 */
import * as crypto from 'crypto';
import * as fs from 'fs';
import { Keypair, StrKey, nativeToScVal, scValToNative, xdr } from '@stellar/stellar-sdk';

import { CAPABILITIES, ERRORS, NetworkConfig, TokenVariant } from '../config';
import { Actors, actorNames, makeActors } from '../keys';
import {
  CODE_TTL_THRESHOLD,
  CODE_TTL_TARGET,
  Ctx,
  LEDGERS_PER_DAY,
  MAX_TX_FEE,
  SCENARIO_MAX_FEE,
  connect,
  extendCodeTtl,
  invoke,
  ledgerTime,
  read,
  uploadWasm,
} from '../rpc';
import { Run } from '../run';
import {
  addr,
  buildWasm,
  deployAll,
  i128,
  none,
  some,
  str,
  u32,
  u64,
  wasmPath,
  wiringSteps,
  withCustomSection,
} from '../deploy';
import { discoverContracts, readContractLives } from '../contracts';
import { contractsStatus } from '../commands/status';
import { refreshContracts } from '../commands/refresh';

/// The dividend pool for the main distribution, deliberately **not** equal to
/// the token supply and **not** evenly divisible by either holding.
///
/// At 1000 against a supply of 1000, `amount * balance / snapshot_supply`
/// reduces to `balance` — so the two claimable assertions would assert
/// `claimable == snapshot_balance`, an identity, and replacing the entire payout
/// formula with `Ok(balance)` would pass the gate, on the one number the vault
/// custodies a third party's asset with.
///
/// 300 against 1000 avoids that identity but leaves a narrower one: 300 divides
/// evenly into both 750 and 250 (225 and 75 exactly), so
/// `distribution-vault/src/claim.rs`'s `payout` —
/// `amount.checked_mul(balance) / snapshot_supply` — would never exercise
/// integer flooring, and a rounding bug in that division would pass.
///
/// 301 against 1000 does: `301 * 750 / 1000 = 225.75` floors to `225`, and
/// `301 * 250 / 1000 = 75.25` floors to `75`. `225 + 75 = 300`, one short of
/// `301` — `payout`'s doc comment calls this the floor residue `reclaim`
/// sweeps, "at most `holders - 1` units". This distribution has no
/// `claim_deadline`, so nothing ever reclaims it here: the residue is
/// asserted directly, as the vault's own leftover settlement balance, once
/// both holders have claimed (below).
const DIVIDEND = 301n;

/// A second, small distribution against the same record date. Its purpose is
/// narrow: excluding a holder must leave the others' shares where they were.
/// `open_claims` (`eligibility.rs`) divides by the snapshot's whole supply,
/// so with bob excluded alice is still owed `50 * 750 / 1000 = 37`, not
/// the `50` a denominator shrunk by bob's 250 would give her. Nothing above
/// ever excludes a holder, so this is the only point the two denominators
/// differ. Bob's share is held, not lost: re-admitted inside the window he
/// claims `50 * 250 / 1000 = 12`. Alice does not claim, so `reclaim` takes her
/// 37 and the unit of floor residue, 38, and the vault's balance is checked in
/// isolation from the flooring assertions above.
const ELIGIBILITY_DIVIDEND = 50n;

/// A third distribution, pushed by the operator rather than claimed, past a
/// holder the settlement asset will not pay: both push paths, and a classic
/// account whose authorization the issuer has revoked, on a real ledger rather
/// than one a test writes by hand.
///
/// 40 against an eligible 1000 divides exactly (30 and 10): flooring is
/// `DIVIDEND`'s job, and this distribution tests who is paid, not how much.
const PUSH_DIVIDEND = 40n;

const HASH_A = xdr.ScVal.scvBytes(Buffer.alloc(32, 1));
const HASH_B = xdr.ScVal.scvBytes(Buffer.alloc(32, 2));
const docName = (label: string) => {
  const b = Buffer.alloc(32);
  b.write(label);
  return xdr.ScVal.scvBytes(b);
};

export async function happyPath(
  network: NetworkConfig,
  opts: { skipBuild?: boolean; variant?: TokenVariant; maxFee?: bigint },
) {
  const variant: TokenVariant = opts.variant ?? 'standard-debt';
  const run = new Run('happy-path', network.name, new Date().toISOString(), !!opts.skipBuild);
  run.record.variant = variant;
  console.log(`\ncmtat happy-path on ${network.name} — ${variant} token\n`);
  // **Inside `guard`, not before it.** Above the guard, a build failure — a
  // STALE artifact, an over-limit contract, three parallel runs contending on
  // one target directory — would throw past `finish()` and write no record at
  // all, discarding every verdict, against the guarantee `run.ts` documents.
  return run.guard(async () => {
    if (!opts.skipBuild) {
      console.log('  building contracts...');
      buildWasm();
    }
    await happyPathBody(run, network, variant, opts.maxFee ?? SCENARIO_MAX_FEE);
  });
}

async function happyPathBody(
  run: Run,
  network: NetworkConfig,
  variant: TokenVariant,
  maxFee: bigint,
): Promise<void> {
  // Capabilities, not a variant name: a step says *what it needs*, so a fourth
  // variant would touch `config.ts` and nothing here.
  const can = CAPABILITIES[variant];

  const actors = await makeActors(network);
  run.record.actors = actorNames(actors);
  const ctx = connect(network, actors.issuer, maxFee);
  const issuer = actors.issuer;
  const sign = { signer: issuer };

  // -- deploy ---------------------------------------------------------------

  let d!: Awaited<ReturnType<typeof deployAll>>;
  await run.step('deploy and construct the seven stack contracts', async () => {
    d = await deployAll(ctx, actors, variant);
    run.record.contracts = d.contracts;
    run.record.wasmHashes = d.wasmHashes;
    // Names the contracts rather than counting them: a count is a constant no
    // input can falsify. `p55_adapter` is uploaded but not instantiated, hence
    // seven rather than the eight `CONTRACTS` lists.
    const want = [
      'cmtat_token',
      'snapshot_engine',
      'document_registry',
      'rule_engine',
      'rule_whitelist',
      'rule_conditional_transfer',
      'distribution_vault',
    ];
    const missing = want.filter((n) => !d.contracts[n]);
    return {
      ok: missing.length === 0,
      expected: want.join(', '),
      actual: missing.length ? `missing: ${missing.join(', ')}` : Object.keys(d.contracts).join(', '),
    };
  });

  const token = d.contracts.cmtat_token;
  const vault = d.contracts.distribution_vault;
  // Items 15-20 are their own deployable: scheduling and every
  // historical read go here, and the vault binds this address rather than the
  // token's.
  const engine = d.contracts.snapshot_engine;
  const registry = d.contracts.document_registry;

  // -- wiring, each binding verified by reading it back ---------------------

  for (const step of wiringSteps(ctx, d, actors, variant)) {
    await run.step(step.name, async () => {
      await step.apply();
      const ok = await step.verify();
      return { ok, expected: 'binding readable afterwards', actual: ok ? 'readable' : 'NOT SET' };
    });
  }

  // -- attributes -----------------------------------------------------------

  await run.expect('token name', 'CMTA Token', () => read<string>(ctx, token, 'name'));
  await run.expect('token symbol', 'CMTAT', () => read<string>(ctx, token, 'symbol'));
  await run.expect('decimals is 0, as deployed: the spec admits no fractions unless the law permits them', 0, () => read<number>(ctx, token, 'decimals'));
  await run.expect('token id', 'CH0000000001', () => read<string>(ctx, token, 'token_id'));

  // -- issuance -------------------------------------------------------------

  await run.step('mint 1000 to alice', async () => {
    const r = await invoke(ctx, token, 'mint', [addr(actors.alice.publicKey()), i128(1000n), addr(issuer.publicKey())], sign);
    return { ok: true, hash: r.hash };
  });
  await run.expect('alice holds 1000', 1000n, () =>
    read<bigint>(ctx, token, 'balance', [addr(actors.alice.publicKey())]),
  );
  await run.expect('total supply is 1000', 1000n, () => read<bigint>(ctx, token, 'total_supply'));

  // -- a transfer, through the real rule engine -----------------------------
  //
  // The engine is attached and bound but has no rules registered, so this
  // proves the gate/notify round trip works across a real ledger rather than
  // that any particular rule does.

  await run.step('alice transfers 250 to bob', async () => {
    const r = await invoke(
      ctx,
      token,
      'transfer',
      [addr(actors.alice.publicKey()), addr(actors.bob.publicKey()), i128(250n)],
      { signer: actors.alice },
    );
    return { ok: true, hash: r.hash };
  });
  await run.expect('alice holds 750', 750n, () =>
    read<bigint>(ctx, token, 'balance', [addr(actors.alice.publicKey())]),
  );
  await run.expect('bob holds 250', 250n, () =>
    read<bigint>(ctx, token, 'balance', [addr(actors.bob.publicKey())]),
  );

  // -- access control, on a real ledger -------------------------------------

  // Naming the code is the point: without it the step also passes when `mint`
  // is broken for everyone.
  await run.expectRejected('a stranger cannot mint', ERRORS.TOKEN_UNAUTHORISED, () =>
    invoke(ctx, token, 'mint', [addr(actors.stranger.publicKey()), i128(1n), addr(actors.stranger.publicKey())], {
      signer: actors.stranger,
    }),
  );

  // -- documents, through the forwarding surface ----------------------------
  //
  // Proves the token's forwarding to the registry across two contracts and two
  // authority structures: the
  // issuer owns both here, which is the ordinary case, but the registry
  // applies its own check regardless.

  // ERC-1643 forwarding is Standard's. On Light the registry is deployed
  // but unreachable from the token, so these four steps are **not run** rather
  // than run-and-skipped — a scenario that reported them as passed would be
  // asserting a surface the variant does not have.
  if (can.documents) {
    await run.step('register a prospectus through the token', async () => {
      const r = await invoke(
        ctx,
        token,
        'set_document',
        [addr(issuer.publicKey()), docName('prospectus'), str('https://example.com/prospectus.pdf'), HASH_A],
        sign,
      );
      return { ok: true, hash: r.hash };
    });
    await run.step('the document reads back through the token', async () => {
      const doc = await read<{ uri: string; hash: Buffer; last_modified: bigint }>(ctx, token, 'get_document', [
        docName('prospectus'),
      ]);
      return {
        // The hash is the field a document registry exists for — binding a URI
        // to content. Unless it is read back, storing an all-zero hash
        // regardless of input would pass this step.
        ok:
          doc?.uri === 'https://example.com/prospectus.pdf' &&
          doc.last_modified > 0n &&
          Buffer.from(doc.hash).equals(Buffer.alloc(32, 1)),
        expected: 'uri, the hash as supplied, and a contract-stamped last_modified',
        actual: doc
          ? `${doc.uri} / ${Buffer.from(doc.hash).toString('hex').slice(0, 16)}… @ ${doc.last_modified}`
          : 'absent',
      };
    });
    await run.step('and directly from the registry', async () => {
      const doc = await read<{ uri: string } | null>(ctx, registry, 'get_document', [docName('prospectus')]);
      return { ok: doc?.uri === 'https://example.com/prospectus.pdf', expected: 'same document', actual: String(doc?.uri) };
    });
    await run.expect('an unregistered name reads as absent, not an error', null, () =>
      read<unknown>(ctx, token, 'get_document', [docName('nope')]).then((v) => v ?? null),
    );
  } else {
    run.skip('the ERC-1643 document surface', 'not in this variant — 4 steps not run');
  }

  // -- snapshot -------------------------------------------------------------
  //
  // The record date. Scheduled a little ahead, then crossed — a snapshot is
  // "created" when `ledger.timestamp() >= scheduled_time` and nothing runs at
  // the instant itself, so crossing it is a matter of waiting for ledgers
  // to close, which on a real network they do on their own.

  // The margin is measured against the **ledger's** clock, not this
  // machine's. `ledgerTime` reads the RPC node's `latestLedgerCloseTime`
  // rather than `Date.now()`, on the same reasoning `snapshot.ts`'s
  // `readRegistry` gives for deriving `eligible` from `get_next_snapshots()`
  // instead of a local comparison: the contract judges "created" against
  // `ledger().timestamp()`, and a margin computed from a clock the contract
  // does not use can disagree with it near the boundary.
  //
  // The margin has to outlast the scheduling transaction plus the next read,
  // or "one snapshot pending" reads 0 because the date has already passed. On
  // testnet the two can take about 19 seconds, so
  // 60 leaves room; the wait below costs whatever is left of it.
  const nowLedger = await ledgerTime(ctx);
  const recordDate = BigInt(nowLedger + 60);

  await run.step(`schedule a snapshot at ${recordDate}`, async () => {
    const r = await invoke(ctx, engine, 'schedule_snapshot', [addr(issuer.publicKey()), u64(recordDate)], sign);
    return { ok: true, hash: r.hash };
  });
  await run.expect('one snapshot pending', 1, async () =>
    (await read<unknown[]>(ctx, engine, 'get_next_snapshots')).length,
  );

  await run.expect('the snapshot exists as soon as it is scheduled', true, () =>
    read<boolean>(ctx, engine, 'snapshot_exists', [u64(recordDate)]),
  );

  // **Wait on ledger time, not wall time**, and the difference is not
  // pedantry.
  //
  // `snapshot_exists` answers "is a snapshot scheduled at exactly this time,
  // created *or pending*", so it is true the moment you schedule and says
  // nothing about whether the time has passed. The observable signal for
  // *created* is the pending queue emptying: `get_next_snapshots` filters to
  // snapshots still ahead of the ledger clock.
  //
  // Waiting on `Date.now()` instead crosses the boundary between **simulation
  // and apply**, and that is a real hazard rather than a test artifact — see
  // the note at the top of this file.
  await run.step('wait for the record date to pass, by ledger time', async () => {
    const deadline = Date.now() + 180_000;
    for (;;) {
      const pending = await read<unknown[]>(ctx, engine, 'get_next_snapshots');
      if (pending.length === 0) return { ok: true, detail: 'pending queue empty' };
      if (Date.now() > deadline) {
        return { ok: false, expected: 'pending queue empty', actual: `${pending.length} still pending` };
      }
      await new Promise((r) => setTimeout(r, 3000));
    }
  });

  // A move *after* the record date. This is the whole reason snapshots exist:
  // alice's entitlement crystallised at the record date and must not follow
  // the tokens she sells afterwards.
  await run.step('alice sells 750 to bob after the record date', async () => {
    const r = await invoke(
      ctx,
      token,
      'transfer',
      [addr(actors.alice.publicKey()), addr(actors.bob.publicKey()), i128(750n)],
      { signer: actors.alice },
    );
    return { ok: true, hash: r.hash };
  });
  await run.expect('alice now holds 0', 0n, () =>
    read<bigint>(ctx, token, 'balance', [addr(actors.alice.publicKey())]),
  );
  await run.expect('but her snapshot balance is still 750', 750n, () =>
    read<bigint>(ctx, engine, 'snapshot_balance_of', [u64(recordDate), addr(actors.alice.publicKey())]),
  );
  await run.expect('snapshot total supply is 1000', 1000n, () =>
    read<bigint>(ctx, engine, 'snapshot_total_supply', [u64(recordDate)]),
  );

  // -- distribution, the vault's cross-contract snapshot read on a real ledger --

  const settlement = await deploySettlementToken(ctx, actors);
  run.record.contracts.settlement_token = settlement;

  // `deposit` pulls the amount from the depositor, so the CMTAT issuer has to
  // hold the settlement asset first. Minted by the *settlement* issuer, which
  // is a different account for the reason `deploySettlementToken` explains.
  await run.step('settlement issuer mints the dividend to the CMTAT issuer', async () => {
    const r = await invoke(ctx, settlement, 'mint', [addr(issuer.publicKey()), i128(DIVIDEND)], {
      signer: actors.settlementIssuer,
    });
    return { ok: true, hash: r.hash };
  });

  let distId = 0;
  await run.step('create a distribution against the record date', async () => {
    const r = await invoke<number>(
      ctx,
      vault,
      'create_distribution',
      [addr(issuer.publicKey()), addr(settlement), u64(recordDate), i128(DIVIDEND), none()],
      sign,
    );
    distId = Number(r.returnValue ?? 0);
    return { ok: true, hash: r.hash, detail: `id ${distId}` };
  });

  await run.step('fund the distribution', async () => {
    const r = await invoke(ctx, vault, 'deposit', [addr(issuer.publicKey()), u64(BigInt(distId))], sign);
    return { ok: true, hash: r.hash };
  });
  // The vault's own balance, read directly — not inferred from a claimant's
  // side. `301` landing here, rather than in some intermediate account, is
  // the fact the vault custodies a third party's asset on.
  await run.expect('the vault itself now holds the 301 just deposited', 301n, () =>
    read<bigint>(ctx, settlement, 'balance', [addr(vault)]),
  );

  await run.step('open claims — freezes the denominator', async () => {
    const r = await invoke(ctx, vault, 'open_claims', [addr(issuer.publicKey()), u64(BigInt(distId))], sign);
    return { ok: true, hash: r.hash };
  });

  // floor(301 * 750 / 1000) = floor(225.75) = 225 — a real multiply, divide
  // and floor, not an identity (see `DIVIDEND`'s doc comment).
  await run.expect(
    'alice is owed 225: floor(301 x 750/1000), pro rata to the 750 she held at the record date',
    225n,
    () => read<bigint>(ctx, vault, 'claimable', [u64(BigInt(distId)), addr(actors.alice.publicKey())]),
  );
  // Not "bob, who bought after the record date" — that transfer happens
  // *after* this snapshot and plays no part in this figure. He is owed 75 for
  // the 250 he held *before* the record date, from the earlier transfer.
  await run.expect(
    'bob is owed 75: floor(301 x 250/1000), pro rata to the 250 he held before the record date',
    75n,
    () => read<bigint>(ctx, vault, 'claimable', [u64(BigInt(distId)), addr(actors.bob.publicKey())]),
  );

  await run.step('alice claims', async () => {
    const r = await invoke(ctx, vault, 'claim', [addr(actors.alice.publicKey()), u64(BigInt(distId))], {
      signer: actors.alice,
    });
    return { ok: true, hash: r.hash };
  });
  await run.expect('alice was paid 225 of the settlement asset', 225n, () =>
    read<bigint>(ctx, settlement, 'balance', [addr(actors.alice.publicKey())]),
  );
  await run.expect('the vault now holds 76 (301 - 225), bob\'s share still inside it', 76n, () =>
    read<bigint>(ctx, settlement, 'balance', [addr(vault)]),
  );
  // With a non-degenerate dividend the vault still holds bob's share, so the
  // second claim tests the claimed flag rather than an empty vault.
  await run.expectRejected('and cannot claim twice', ERRORS.VAULT_ALREADY_CLAIMED, () =>
    invoke(ctx, vault, 'claim', [addr(actors.alice.publicKey()), u64(BigInt(distId))], { signer: actors.alice }),
  );
  await run.expect('alice is recorded as having claimed', true, () =>
    read<boolean>(ctx, vault, 'has_claimed', [u64(BigInt(distId)), addr(actors.alice.publicKey())]),
  );
  await run.expect('and her claimable is now 0', 0n, () =>
    read<bigint>(ctx, vault, 'claimable', [u64(BigInt(distId)), addr(actors.alice.publicKey())]),
  );

  await run.step('bob claims', async () => {
    const r = await invoke(ctx, vault, 'claim', [addr(actors.bob.publicKey()), u64(BigInt(distId))], {
      signer: actors.bob,
    });
    return { ok: true, hash: r.hash };
  });
  await run.expect('bob was paid 75 of the settlement asset', 75n, () =>
    read<bigint>(ctx, settlement, 'balance', [addr(actors.bob.publicKey())]),
  );
  await run.expect('bob is recorded as having claimed', true, () =>
    read<boolean>(ctx, vault, 'has_claimed', [u64(BigInt(distId)), addr(actors.bob.publicKey())]),
  );
  await run.expect('and his claimable is now 0', 0n, () =>
    read<bigint>(ctx, vault, 'claimable', [u64(BigInt(distId)), addr(actors.bob.publicKey())]),
  );
  // What happens to the stranded unit: 301 - 225 - 75 = 1. Both real holders
  // have now claimed everything `claim` will ever give them, and this
  // distribution has no `claim_deadline`, so `reclaim` stays unreachable until
  // `set_claim_deadline` adds one (`claim.rs`'s `ClaimWindowOpen` guard has no
  // deadline to pass). The floor residue is not lost or misdirected — it just sits in the
  // vault, visible only by reading the vault's own balance directly.
  await run.expect(
    'the vault holds only the stranded unit left by integer flooring: 301 - 225 - 75 = 1',
    1n,
    () => read<bigint>(ctx, settlement, 'balance', [addr(vault)]),
  );

  // -- a second distribution, isolating the denominator and reclaim ---------
  //
  // See `ELIGIBILITY_DIVIDEND`'s doc comment. It exists to prove an excluded
  // holder's share is not handed to the others, that it is paid when he is
  // re-admitted, and to exercise `reclaim` on a real ledger.

  await run.step('settlement issuer mints the second, smaller pool', async () => {
    const r = await invoke(ctx, settlement, 'mint', [addr(issuer.publicKey()), i128(ELIGIBILITY_DIVIDEND)], {
      signer: actors.settlementIssuer,
    });
    return { ok: true, hash: r.hash };
  });

  let distId2 = 0;
  // **A deadline in the near future, then waited out — not one already past.**
  //
  // `recordDate + 1` would be behind the ledger already, since the ledger has
  // long since moved past `recordDate`, and `reclaim` would need no waiting —
  // but `create_distribution` rejects a deadline at or before the current
  // ledger time outright (`ClaimDeadlineInPast`, 14305), because a distribution
  // that can never be claimed is not a thing an issuer can have meant to
  // create.
  //
  // So: create it with a real margin, and wait the deadline out the way this
  // scenario already waits for the record date — on **ledger** time, never
  // `Date.now()`, for the reason given at that step.
  //
  // **The margin is per network** (`config.ts`): six transactions run inside
  // the window, and testnet closes ledgers more slowly than a local network.
  // Too small a margin fails with `ClaimWindowClosed` — a scenario bug presenting as a contract
  // defect, which is the shape worth recognising: the vault behaves correctly
  // at both ends and only the harness's sense of time is wrong.
  const margin = network.claimDeadlineMarginSeconds;
  if (margin === undefined) throw new Error(`no claim-deadline margin configured for ${network.name}`);
  const deadline2 = BigInt(await ledgerTime(ctx)) + BigInt(margin);
  await run.step(`create a second distribution, deadline at ${deadline2}`, async () => {
    const r = await invoke<number>(
      ctx,
      vault,
      'create_distribution',
      [
        addr(issuer.publicKey()),
        addr(settlement),
        u64(recordDate),
        i128(ELIGIBILITY_DIVIDEND),
        some(u64(deadline2)),
      ],
      sign,
    );
    distId2 = Number(r.returnValue ?? 0);
    return { ok: true, hash: r.hash, detail: `id ${distId2}` };
  });

  await run.step('fund the second distribution', async () => {
    const r = await invoke(ctx, vault, 'deposit', [addr(issuer.publicKey()), u64(BigInt(distId2))], sign);
    return { ok: true, hash: r.hash };
  });
  await run.expect('the vault now holds 51: the stranded unit plus the new deposit', 51n, () =>
    read<bigint>(ctx, settlement, 'balance', [addr(vault)]),
  );

  await run.step('exclude bob: every payout to him stops until he is re-admitted', async () => {
    const r = await invoke(
      ctx,
      vault,
      'set_eligibility',
      [addr(issuer.publicKey()), addr(actors.bob.publicKey()), xdr.ScVal.scvBool(false)],
      sign,
    );
    return { ok: true, hash: r.hash };
  });

  await run.step('open claims on the second distribution', async () => {
    const r = await invoke(ctx, vault, 'open_claims', [addr(issuer.publicKey()), u64(BigInt(distId2))], sign);
    return { ok: true, hash: r.hash };
  });
  // The assertions this whole distribution exists for: the denominator is the
  // snapshot's whole supply, 1000, with bob excluded, and alice's share is
  // computed against it. Every prior claimable figure was computed with nobody
  // excluded, where the two candidate denominators are indistinguishable.
  await run.expect(
    'snapshot_supply is 1000, the whole snapshot supply, with bob excluded',
    1000n,
    async () => (await read<{ snapshot_supply: bigint }>(ctx, vault, 'distribution', [u64(BigInt(distId2))]))
      .snapshot_supply,
  );
  await run.expect("alice is owed 50 * 750 / 1000 = 37: bob's exclusion does not enlarge her share", 37n, () =>
    read<bigint>(ctx, vault, 'claimable', [u64(BigInt(distId2)), addr(actors.alice.publicKey())]),
  );
  await run.expect('bob, excluded, can claim nothing from this distribution while excluded', 0n, () =>
    read<bigint>(ctx, vault, 'claimable', [u64(BigInt(distId2)), addr(actors.bob.publicKey())]),
  );
  await run.expectRejected('and his claim is refused', ERRORS.VAULT_NOT_ELIGIBLE, () =>
    invoke(ctx, vault, 'claim', [addr(actors.bob.publicKey()), u64(BigInt(distId2))], { signer: actors.bob }),
  );

  // On a real ledger: bob's share was held, not handed to
  // alice, so re-admitting him inside the window pays it. These two
  // transactions run before the deadline, inside the margin above.
  await run.step('re-admit bob before the deadline', async () => {
    const r = await invoke(
      ctx,
      vault,
      'set_eligibility',
      [addr(issuer.publicKey()), addr(actors.bob.publicKey()), xdr.ScVal.scvBool(true)],
      sign,
    );
    return { ok: true, hash: r.hash };
  });
  await run.expect('bob is owed his held share, 50 * 250 / 1000 = 12', 12n, () =>
    read<bigint>(ctx, vault, 'claimable', [u64(BigInt(distId2)), addr(actors.bob.publicKey())]),
  );
  await run.step('bob claims his held share', async () => {
    const r = await invoke<bigint>(ctx, vault, 'claim', [addr(actors.bob.publicKey()), u64(BigInt(distId2))], {
      signer: actors.bob,
    });
    const paid = r.returnValue ?? 0n;
    return { ok: paid === 12n, expected: '12', actual: String(paid), hash: r.hash };
  });
  await run.expect('bob now holds 87 of the settlement asset: his 75 and his held 12', 87n, () =>
    read<bigint>(ctx, settlement, 'balance', [addr(actors.bob.publicKey())]),
  );

  // `reclaim` refuses while the deadline is still ahead of the ledger clock —
  // the money is still claimable, and taking it back would be taking it from
  // someone. Wait it out on ledger time, mirroring the record-date wait above.
  await run.step('wait for the claim deadline to pass, by ledger time', async () => {
    const giveUp = Date.now() + 180_000;
    for (;;) {
      const now = BigInt(await ledgerTime(ctx));
      if (now > deadline2) return { ok: true, detail: `ledger at ${now}, past ${deadline2}` };
      if (Date.now() > giveUp) {
        return { ok: false, expected: `ledger past ${deadline2}`, actual: `ledger at ${now}` };
      }
      await new Promise((r) => setTimeout(r, 3000));
    }
  });

  await run.step("reclaim the second distribution — alice's unclaimed 37 and the floor residue", async () => {
    const r = await invoke<bigint>(
      ctx,
      vault,
      'reclaim',
      [addr(issuer.publicKey()), u64(BigInt(distId2)), addr(issuer.publicKey())],
      sign,
    );
    const paid = r.returnValue ?? 0n;
    return {
      ok: paid === 38n,
      expected: "38 (the pool of 50 less bob's 12: alice's 37 plus one unit of floor residue)",
      actual: String(paid),
    };
  });
  // The isolation `reclaim` must keep: reclaiming distribution 2 must
  // move exactly distribution 2's own money, and must not touch the stranded
  // unit sitting in the vault from distribution 1. The vault balance returns
  // to exactly what it was before the second distribution existed.
  await run.expect(
    "the vault is back to holding only distribution 1's stranded unit: reclaim did not touch it",
    1n,
    () => read<bigint>(ctx, settlement, 'balance', [addr(vault)]),
  );

  // -- a third distribution: the two push paths, and who they cannot pay ----
  //
  // See `PUSH_DIVIDEND`'s doc comment. Two refusals in turn, and the vault must
  // tell them apart: the settlement issuer revoking the *vault* is the vault's
  // failure and fails the batch (`VaultCannotPay`); revoking a *holder* is
  // theirs. Then the two push paths on the same refused holder: `distribute`
  // refuses the whole batch, `distribute_best_effort` pays everyone else.

  await run.step('settlement issuer mints the third pool', async () => {
    const r = await invoke(ctx, settlement, 'mint', [addr(issuer.publicKey()), i128(PUSH_DIVIDEND)], {
      signer: actors.settlementIssuer,
    });
    return { ok: true, hash: r.hash };
  });

  let distId3 = 0;
  await run.step('create a third distribution against the same record date', async () => {
    const r = await invoke<number>(
      ctx,
      vault,
      'create_distribution',
      [addr(issuer.publicKey()), addr(settlement), u64(recordDate), i128(PUSH_DIVIDEND), none()],
      sign,
    );
    distId3 = Number(r.returnValue ?? 0);
    return { ok: true, hash: r.hash, detail: `id ${distId3}` };
  });

  await run.step('fund the third distribution', async () => {
    const r = await invoke(ctx, vault, 'deposit', [addr(issuer.publicKey()), u64(BigInt(distId3))], sign);
    return { ok: true, hash: r.hash };
  });

  await run.step('open claims on the third distribution', async () => {
    const r = await invoke(ctx, vault, 'open_claims', [addr(issuer.publicKey()), u64(BigInt(distId3))], sign);
    return { ok: true, hash: r.hash };
  });

  const pushBoth = <T = unknown>(method: 'distribute' | 'distribute_best_effort') =>
    invoke<T>(
      ctx,
      vault,
      method,
      [
        addr(issuer.publicKey()),
        u64(BigInt(distId3)),
        // Bob first: the payable holder ahead of the refused one, so the
        // all-or-nothing step shows a payment reverted, not merely never made.
        xdr.ScVal.scvVec([addr(actors.bob.publicKey()), addr(actors.alice.publicKey())]),
      ],
      sign,
    );
  const setAuthorized = (who: string, authorized: boolean) =>
    invoke(ctx, settlement, 'set_authorized', [addr(who), xdr.ScVal.scvBool(authorized)], {
      signer: actors.settlementIssuer,
    });

  await run.step('the settlement issuer revokes the vault itself', async () => {
    const r = await setAuthorized(vault, false);
    return { ok: true, hash: r.hash };
  });
  await run.expectRejected(
    'distribute_best_effort fails with VaultCannotPay rather than blaming alice and bob',
    ERRORS.VAULT_CANNOT_PAY,
    () => pushBoth('distribute_best_effort'),
  );
  await run.step('the settlement issuer restores the vault', async () => {
    const r = await setAuthorized(vault, true);
    return { ok: true, hash: r.hash };
  });

  await run.step("the settlement issuer revokes alice's authorization", async () => {
    const r = await setAuthorized(actors.alice.publicKey(), false);
    return { ok: true, hash: r.hash };
  });
  // All or nothing: the asset's own error, and bob — payable — is not paid
  // either.
  await run.expectRejected(
    'distribute refuses the whole batch with the asset\'s error',
    ERRORS.SAC_BALANCE_DEAUTHORIZED,
    () => pushBoth('distribute'),
  );
  await run.expect('so bob, paid first in the batch, was reverted with it: still his 87 (75 + 12)', 87n, () =>
    read<bigint>(ctx, settlement, 'balance', [addr(actors.bob.publicKey())]),
  );
  // The events, read back from the settled transaction: without them this step
  // would pass a push that dropped alice silently, and the event an operator is
  // told to watch for (runbook §5) would never have been seen on a ledger.
  let pushEvents: xdr.ContractEvent[] = [];
  let left: string[] = [];
  await run.step('distribute_best_effort to alice and bob — alice is skipped, bob is paid', async () => {
    const r = await pushBoth<string[]>('distribute_best_effort');
    pushEvents = r.events;
    left = r.returnValue ?? [];
    return { ok: true, hash: r.hash };
  });
  await run.expect('it returned alice as skipped', actors.alice.publicKey(), async () =>
    left.join(','),
  );
  await run.expect(
    'the vault emitted payout_skipped for alice: owed 30, reason 11 (revoked)',
    `${actors.alice.publicKey()} 30 11`,
    async () => {
      const e = vaultEvent(pushEvents, vault, 'payout_skipped', distId3);
      return e ? `${e.holder} ${e.amount} ${e.reason}` : 'no payout_skipped event';
    },
  );
  await run.expect('and distributed with holders_paid 1', 1, async () => {
    const e = vaultEvent(pushEvents, vault, 'distributed', distId3);
    return e ? Number(e.holders_paid) : -1;
  });
  await run.expect('bob was pushed 10, floor(40 x 250/1000), on top of his 87', 97n, () =>
    read<bigint>(ctx, settlement, 'balance', [addr(actors.bob.publicKey())]),
  );
  await run.expect('alice was skipped: nothing is recorded against her', false, () =>
    read<boolean>(ctx, vault, 'has_claimed', [u64(BigInt(distId3)), addr(actors.alice.publicKey())]),
  );
  await run.expect('and she is still owed 30, floor(40 x 750/1000)', 30n, () =>
    read<bigint>(ctx, vault, 'claimable', [u64(BigInt(distId3)), addr(actors.alice.publicKey())]),
  );
  await run.expect("the vault holds alice's 30 and distribution 1's stranded unit", 31n, () =>
    read<bigint>(ctx, settlement, 'balance', [addr(vault)]),
  );
  // `claim` pays through the same transfer, so while the cause stands it is
  // refused for the same reason — the asset's own error, not one of ours.
  await run.expectRejected(
    "alice's own claim is refused while she is revoked",
    ERRORS.SAC_BALANCE_DEAUTHORIZED,
    () => invoke(ctx, vault, 'claim', [addr(actors.alice.publicKey()), u64(BigInt(distId3))], {
      signer: actors.alice,
    }),
  );

  await run.step('the settlement issuer restores alice', async () => {
    const r = await setAuthorized(actors.alice.publicKey(), true);
    return { ok: true, hash: r.hash };
  });
  await run.step('alice claims what distribute_best_effort skipped', async () => {
    const r = await invoke(ctx, vault, 'claim', [addr(actors.alice.publicKey()), u64(BigInt(distId3))], {
      signer: actors.alice,
    });
    return { ok: true, hash: r.hash };
  });
  await run.expect('alice was paid her 30, on top of her 225', 255n, () =>
    read<bigint>(ctx, settlement, 'balance', [addr(actors.alice.publicKey())]),
  );
  await run.expect("the vault is back to distribution 1's stranded unit", 1n, () =>
    read<bigint>(ctx, settlement, 'balance', [addr(vault)]),
  );

  // -- keeping the deployment alive -----------------------------------------
  //
  // Contracts extend only their own instance; code is the operator's. These
  // are the contracts parts of `cmtat-cli status` and `refresh`, given every
  // contract of the stack: the snapshot half of those commands needs an index
  // this scenario does not build.

  const every = Object.values(d.contracts);
  // At a 121-day threshold every entry is stale, so each must outlive what it
  // had before, the code entries included, unless it already had the full 120
  // days before the refresh: a code entry is shared by every deployment of the
  // same wasm, so another deployment's refresh may just have extended it.
  await run.step('cmtat-cli refresh extends every instance and code entry', async () => {
    const nowBefore = (await ctx.server.getLatestLedger()).sequence;
    const before = await readContractLives(ctx, await discoverContracts(ctx, token, every));
    const code = await refreshContracts(network, {
      token,
      contracts: every,
      thresholdDays: 121,
      secret: issuer.secret(),
      maxFee,
    });
    const after = await readContractLives(ctx, await discoverContracts(ctx, token, every));
    // Skipped is right only for an entry that already had the full 120 days
    // before the refresh ran; anything less must have grown.
    const grew = (pick: (l: (typeof after)[number]) => number | undefined) =>
      after.filter((l, i) => {
        const v = pick(l);
        const was = pick(before[i]);
        return v !== undefined && (v > (was ?? 0) || (was ?? 0) - nowBefore >= 120 * 17_280);
      }).length;
    const instances = grew((l) => l.instance.liveUntilLedgerSeq);
    const codes = after.filter((l) => !l.codeSharedWith && !l.asset).length;
    const codesGrew = grew((l) => (l.codeSharedWith || l.asset ? undefined : l.code?.liveUntilLedgerSeq));
    return {
      ok: code === 0 && instances === after.length && codesGrew === codes,
      expected: `exit 0, ${after.length} instances and ${codes} code entries longer or at 120 days`,
      actual: `exit ${code}, ${instances} instances and ${codesGrew} of ${codes} code entries longer or at 120 days`,
    };
  });

  // After the refresh, nothing is archived or low: the settlement asset's
  // instance starts at the 7-day testnet minimum and is only extended above.
  await run.step('cmtat-cli status then lists every contract alive, none low, and exits 0', async () => {
    const lives = await readContractLives(ctx, await discoverContracts(ctx, token, every));
    const code = await contractsStatus(network, { token, contracts: every });
    // The settlement asset is a Stellar Asset Contract: an instance and no
    // code entry.
    const alive = lives.filter((l) => l.instance.present && (l.asset || l.code?.present)).length;
    return {
      ok: code === 0 && lives.length === every.length && alive === every.length,
      expected: `exit 0, ${every.length} contracts, each instance and code present (or an asset contract)`,
      actual: `exit ${code}, ${lives.length} contracts, ${alive} with instance and code present`,
    };
  });
  // A code extension whose fee is above the u32 limit goes out as one
  // fee-bumped transaction (SN-23). A copy of the largest artifact, the
  // Standard+Debt token, with a one-off custom section is a fresh code entry at
  // testnet's 7-day minimum, so no deployment's code is touched.
  //
  // Whether its 120-day extension really costs more than the u32 field depends
  // on testnet's rent price, which varies. So the step declares a resource fee
  // just above the field, and the path runs whatever the price. It shows the
  // network accepting and refunding such a declaration, not a charge above the
  // field.
  // Declaring more than is needed only raises the refundable budget: the
  // network charges what the extension uses, and the step asserts that too. A
  // restore pays its rent the same way; testnet cannot show one over the limit,
  // since a restore there pays 7 days.
  if (network.name !== 'testnet') {
    run.skip('a code extension above the u32 fee limit', 'testnet only: needs its 7-day minimum TTL and rent rate — 1 step not run');
  } else {
    await run.step('a fresh code entry is extended to 120 days in one fee-bumped transaction offering more than the u32 field', async () => {
      const wasm = withCustomSection(
        fs.readFileSync(wasmPath('cmtat_token', 'standard-debt')),
        'cmtat_fee_bump_probe',
        crypto.randomBytes(16),
      );
      const hash = await uploadWasm(ctx, wasm);
      const ext = await extendCodeTtl(ctx, hash, 'token copy', issuer, CODE_TTL_THRESHOLD, MAX_TX_FEE + 1n);
      const key = xdr.LedgerKey.contractCode(new xdr.LedgerKeyContractCode({ hash: Buffer.from(hash, 'hex') }));
      const [entries, latest] = await Promise.all([ctx.server.getLedgerEntries(key), ctx.server.getLatestLedger()]);
      const left = (entries.entries[0]?.liveUntilLedgerSeq ?? 0) - latest.sequence;
      run.record.feeBumpProbe = ext
        ? { wasmHash: hash, tx: ext.hash, fee: ext.fee.toString(), charged: ext.charged?.toString() }
        : { wasmHash: hash };
      // The offered fee is what must fit the u32 field, so it is what the step
      // asserts on; the charge is what the extension used, below the offer.
      return {
        ok:
          !!ext &&
          ext.feeBumped &&
          ext.fee > MAX_TX_FEE &&
          ext.charged !== undefined &&
          ext.charged < ext.fee &&
          left >= CODE_TTL_TARGET - 10,
        expected: `one fee-bumped transaction offering more than ${MAX_TX_FEE}, charged less, code at 120 days`,
        actual: ext
          ? `${ext.feeBumped ? 'fee-bumped' : 'plain'}, offered ${ext.fee}, charged ${ext.charged ?? 'unreported'}, ` +
            `code at ${(left / LEDGERS_PER_DAY).toFixed(2)} days`
          : 'no extension was made',
      };
    });
  }

  // -- recover_balance, T-REX's lost-wallet recovery ------------------------
  //
  // Bob holds all 1000 by now. His wallet is "lost": part of his balance and
  // his address are frozen first, so the move has to carry both.

  if (!can.erc20Enforcement) {
    run.skip('recover_balance', 'not in this variant — 3 steps not run');
    return;
  }
  const bob = actors.bob.publicKey();
  const replacement = Keypair.random().publicKey();
  run.record.actors.replacement = replacement;
  await run.step("the issuer freezes 100 of bob's tokens, then his address", async () => {
    await invoke(ctx, token, 'freeze_partial_tokens', [addr(bob), i128(100n), addr(issuer.publicKey())], sign);
    const r = await invoke(ctx, token, 'set_address_frozen', [addr(bob), xdr.ScVal.scvBool(true), addr(issuer.publicKey())], sign);
    return { ok: true, hash: r.hash };
  });
  await run.step("recover_balance moves bob's 1000 to a replacement wallet; recovery_success is emitted", async () => {
    const r = await invoke<boolean>(ctx, token, 'recover_balance', [addr(bob), addr(replacement), addr(issuer.publicKey())], sign);
    const ev = r.events
      .map((e) => e.body().v0())
      .map((b) => b.topics().map((t) => scValToNative(t)))
      .find((t) => t[0] === 'recovery_success');
    const moved = BigInt(await read<bigint>(ctx, token, 'balance', [addr(replacement)]));
    const left = BigInt(await read<bigint>(ctx, token, 'balance', [addr(bob)]));
    const ok = r.returnValue === true && moved === 1000n && left === 0n && !!ev && ev[1] === bob && ev[2] === replacement;
    return {
      ok,
      expected: `true, replacement 1000, bob 0, recovery_success [${bob}, ${replacement}]`,
      actual: `${r.returnValue}, replacement ${moved}, bob ${left}, ${ev ? JSON.stringify(ev) : 'no recovery_success'}`,
      hash: r.hash,
    };
  });
  await run.step('the freeze follows: the replacement is frozen, and 100 of its tokens', async () => {
    const frozen = await read<boolean>(ctx, token, 'is_frozen', [addr(replacement)]);
    const amount = BigInt(await read<bigint>(ctx, token, 'get_frozen_tokens', [addr(replacement)]));
    const leftFrozen = BigInt(await read<bigint>(ctx, token, 'get_frozen_tokens', [addr(bob)]));
    return {
      ok: frozen && amount === 100n && leftFrozen === 0n,
      expected: 'frozen, 100 frozen on the replacement, 0 left on bob',
      actual: `frozen ${frozen}, ${amount} on the replacement, ${leftFrozen} left on bob`,
    };
  });
}

/**
 * The data of the first event `contract` emitted with topics `[name, id]`, or
 * `undefined`. The vault's events carry a map of named fields as data.
 */
function vaultEvent(
  events: xdr.ContractEvent[],
  contract: string,
  name: string,
  id: number,
): Record<string, unknown> | undefined {
  for (const e of events) {
    const from = e.contractId();
    if (!from || StrKey.encodeContract(Buffer.from(from as unknown as Uint8Array)) !== contract) continue;
    const body = e.body().v0();
    const topics = body.topics().map((t) => scValToNative(t));
    if (topics[0] === name && Number(topics[1]) === id) {
      return scValToNative(body.data()) as Record<string, unknown>;
    }
  }
  return undefined;
}

/**
 * A Stellar Asset Contract to pay the distribution in, plus the trustlines
 * holders need to receive it.
 *
 * # Two things the classic ledger adds
 *
 * Neither shows up in `soroban-sdk`'s environment unless a test builds the
 * classic side itself. `distribution-vault`'s tests refuse a `G...` address
 * with no trustline, and write a classic account whose trustline they revoke;
 * this scenario meets both on a real ledger:
 *
 * 1. **A classic asset's issuer cannot hold its own asset.** The SAC rejects
 *    it — "operation invalid on issuer" — so the CMTAT issuer cannot both mint
 *    the settlement asset and deposit it. Hence a separate `settlementIssuer`.
 * 2. **A `G...` account needs a trustline before it can be paid.** Contracts
 *    hold SAC balances in contract storage and need nothing; classic accounts
 *    do not. The vault deposit worked without one only because the vault is a
 *    contract — the *claim* is where it bites, and a distribution whose
 *    holders cannot receive is a distribution that cannot pay.
 *
 * An issuer paying in a SAC has to check that holders are trustlined. Nothing stops a batch that includes one who is not:
 * `distribute` then fails the whole batch, and `distribute_best_effort` skips
 * them. The SAC's `authorized` answers the question per holder in advance — it
 * fails with error 13 for a holder with no trustline rather than returning
 * `false`.
 *
 * The issuer is made **revocable** (`AUTH_REVOCABLE`), as a regulated payout
 * asset's issuer would be, so the third distribution can revoke the vault and
 * a holder. It is set before any trustline exists and changes nothing the
 * first two distributions do.
 */
async function deploySettlementToken(ctx: Ctx, actors: Actors): Promise<string> {
  const { Asset, AuthRevocableFlag, Operation, TransactionBuilder, BASE_FEE, rpc, Address } =
    await import('@stellar/stellar-sdk');
  const asset = new Asset('USDX', actors.settlementIssuer.publicKey());

  // A classic operation, submitted and waited for. Used for the issuer's flag
  // and the trustlines; a Soroban transaction holds exactly one operation, so
  // neither can ride along with the contract's creation.
  const submitClassic = async (
    signer: Keypair,
    op: xdr.Operation,
    what: string,
  ) => {
    const csrc = await ctx.server.getAccount(signer.publicKey());
    const classicTx = new TransactionBuilder(csrc, {
      fee: BASE_FEE,
      networkPassphrase: ctx.network.networkPassphrase,
    })
      .addOperation(op)
      .setTimeout(60)
      .build();
    classicTx.sign(signer);
    const res = await ctx.server.sendTransaction(classicTx);
    if (res.status === 'ERROR') throw new Error(`${what} rejected`);
    const deadline = Date.now() + 90_000;
    for (;;) {
      const got = await ctx.server.getTransaction(res.hash);
      if (got.status === rpc.Api.GetTransactionStatus.SUCCESS) return;
      if (got.status === rpc.Api.GetTransactionStatus.FAILED) throw new Error(`${what} failed`);
      if (Date.now() > deadline) throw new Error(`${what} did not settle within 90s`);
      await new Promise((r) => setTimeout(r, 2000));
    }
  };

  // A revocable issuer (see above), before any trustline exists.
  await submitClassic(
    actors.settlementIssuer,
    Operation.setOptions({ setFlags: AuthRevocableFlag }),
    'setOptions(AUTH_REVOCABLE) on the settlement issuer',
  );

  // The contract itself.
  const src = await ctx.server.getAccount(actors.settlementIssuer.publicKey());
  const tx = new TransactionBuilder(src, {
    fee: BASE_FEE,
    networkPassphrase: ctx.network.networkPassphrase,
  })
    .addOperation(Operation.createStellarAssetContract({ asset: asset.toString() }))
    .setTimeout(60)
    .build();
  const sim = await ctx.server.simulateTransaction(tx);
  if (rpc.Api.isSimulationError(sim)) throw new Error(`SAC deploy failed: ${sim.error}`);
  const prepared = rpc.assembleTransaction(tx, sim).build();
  prepared.sign(actors.settlementIssuer);
  const sent = await ctx.server.sendTransaction(prepared);
  // Both checks match `rpc.ts`'s `signSend`/`settle`. A refused submission
  // (`ERROR`, `TRY_AGAIN_LATER`) still populates `hash`, so
  // without the status check the loop polls a transaction that will never
  // exist, and without the deadline it does so forever. A gate that hangs
  // produces no exit code, no record and no verdict.
  if (sent.status === 'ERROR') {
    throw new Error(`SAC deploy rejected: ${JSON.stringify(sent.errorResult)}`);
  }
  let contractId = '';
  const sacDeadline = Date.now() + 90_000;
  for (;;) {
    const got = await ctx.server.getTransaction(sent.hash);
    if (got.status === rpc.Api.GetTransactionStatus.SUCCESS) {
      contractId = Address.fromScVal(got.returnValue!).toString();
      break;
    }
    if (got.status === rpc.Api.GetTransactionStatus.FAILED) {
      throw new Error(`SAC deploy failed: ${JSON.stringify(got)}`);
    }
    if (Date.now() > sacDeadline) throw new Error('SAC deploy did not settle within 90s');
    await new Promise((r) => setTimeout(r, 2000));
  }

  // Trustlines for every classic account that will hold it: the CMTAT issuer
  // (who deposits) and the two holders (who claim).
  for (const holder of [actors.issuer, actors.alice, actors.bob]) {
    await submitClassic(holder, Operation.changeTrust({ asset }), `changeTrust for ${holder.publicKey()}`);
  }

  return contractId;
}
