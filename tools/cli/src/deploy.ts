/**
 * Build, upload, deploy and **wire** the whole stack.
 *
 * # The wiring is the part that goes wrong
 *
 * Deploying seven contracts is mechanical. Connecting them is not:
 * the compliance stack needs three kinds of binding, and the third is the
 * forgettable one, because the first two make a deployment *look* wired.
 *
 * ```text
 * engine.bind_token(token)          the engine accepts the token
 * token.set_rule_engine(engine)     the token consults the engine
 * rule.bind_executor(engine)        each rule accepts the engine   <-- forgotten
 * token.set_document_registry(reg)  the token's document surface
 * token.set_snapshot_engine(snap)   the token records snapshot pre-state
 * ```
 *
 * Omit the third and every transfer, mint and burn on every bound token aborts
 * with `ExecutorNotSet`, because the engine calls each registered rule's notify
 * hook unconditionally. It fails closed, which is the right direction, but an
 * operator meets it as a total outage rather than a warning.
 *
 * So each step in {@link wiringSteps} applies a binding **and then verifies it by
 * reading it back**. A binding nobody forgot in a unit test is exactly the one forgotten
 * in production, and a deploy that silently half-wires is worse than one that
 * fails.
 */
import * as fs from 'fs';
import * as path from 'path';
import { execSync } from 'child_process';
import { Address, Keypair, nativeToScVal, xdr } from '@stellar/stellar-sdk';

import {
  CAPABILITIES,
  CONTRACTS,
  ContractName,
  ROLES,
  REPO_ROOT,
  TokenVariant,
  VariantCapabilities,
  wasmArtifact,
  WASM_DIR,
} from './config';
import { Ctx, deployContract, invoke, read, uploadWasm } from './rpc';
import { Actors } from './keys';

export interface Deployment {
  contracts: Record<string, string>;
  wasmHashes: Record<string, string>;
}

export function buildWasm(): void {
  execSync('./scripts/build-wasm.sh', { cwd: REPO_ROOT, stdio: 'inherit' });
}

/**
 * `wasm` with a custom section appended. A custom section changes the code
 * hash and nothing that runs, so the result uploads as a fresh code entry of
 * the same module: the fee-bump scenario step uses it to get a code entry at
 * the network's minimum TTL without touching any deployment's code.
 */
export function withCustomSection(wasm: Buffer, name: string, payload: Buffer): Buffer {
  const leb = (n: number) => {
    const out: number[] = [];
    do {
      let b = n & 0x7f;
      n >>>= 7;
      if (n) b |= 0x80;
      out.push(b);
    } while (n);
    return Buffer.from(out);
  };
  const nm = Buffer.from(name);
  const body = Buffer.concat([leb(nm.length), nm, payload]);
  return Buffer.concat([wasm, Buffer.from([0]), leb(body.length), body]);
}

export function wasmPath(name: ContractName, variant: TokenVariant): string {
  // The deployment role and the build artifact are not the same name for the
  // token — see TOKEN_WASM in config.ts.
  return path.join(WASM_DIR, `${wasmArtifact(name, variant)}.wasm`);
}

const sym = (s: string) => nativeToScVal(s, { type: 'symbol' });
const addr = (a: string) => new Address(a).toScVal();
const str = (s: string) => nativeToScVal(s, { type: 'string' });
const u32 = (n: number) => nativeToScVal(n, { type: 'u32' });
const u64 = (n: bigint) => nativeToScVal(n, { type: 'u64' });
const i128 = (n: bigint) => nativeToScVal(n, { type: 'i128' });
const none = () => xdr.ScVal.scvVoid();
const some = (v: xdr.ScVal) => v;

export { addr, i128, none, some, str, sym, u32, u64 };

/** `TokenAttributes` — name, symbol, decimals, token_id. */
export function tokenAttributes(name: string, symbol: string, decimals: number, tokenId: string) {
  return nativeToScVal(
    { name, symbol, decimals, token_id: tokenId },
    {
      type: {
        name: ['symbol', null],
        symbol: ['symbol', null],
        decimals: ['symbol', 'u32'],
        token_id: ['symbol', null],
      },
    },
  );
}

/**
 * `TokenConfig::reference_default()` — the settings that match CMTAT Solidity
 * in every behaviour reachable through them.
 *
 * Spelled out rather than defaulted, because these are exactly the choices the
 * spec delegates to the issuer, and a scenario that does not say which side of
 * each it is testing is not evidence of anything.
 */
// ⚠ **This struct is hand-built and nothing type-checks it against the
// contract** except `scripts/cli-struct-status.sh`. `nativeToScVal` produces
// whatever map it is given, and the contract decodes it tolerantly (CAP-86): it
// drops an unknown key and reads a missing `Option` field as `None`. The two
// structs built here have no `Option` field, so a field missing from them still
// fails at the host, and an extra one — a field the contract has dropped —
// deploys silently.
//
// Neither `tsc` nor the Rust tests (which build `TokenConfig` in Rust, where
// the compiler checks it) see a mismatch. Any change to
// `config.rs`'s `TokenConfig` has to be mirrored here by hand.
export function tokenConfig() {
  return nativeToScVal(
    {
      pause_affects_mint: false,
      pause_affects_burn: false,
      allow_self_burn: false,
    },
    {
      type: {
        pause_affects_mint: ['symbol', null],
        pause_affects_burn: ['symbol', null],
        allow_self_burn: ['symbol', null],
      },
    },
  );
}

export async function deployAll(
  ctx: Ctx,
  actors: Actors,
  variant: TokenVariant = 'standard-debt',
): Promise<Deployment> {
  const issuer = actors.issuer.publicKey();
  const wasmHashes: Record<string, string> = {};
  const contracts: Record<string, string> = {};

  for (const name of CONTRACTS) {
    const wasm = fs.readFileSync(wasmPath(name, variant));
    wasmHashes[name] = await uploadWasm(ctx, wasm);
  }

  // The token first: the snapshot engine takes its address at construction,
  // and no constructor can be re-run afterwards.
  contracts.cmtat_token = await deployContract(ctx, wasmHashes.cmtat_token, [
    addr(issuer),
    none(),
    tokenAttributes('CMTA Token', 'CMTAT', 0, 'CH0000000001'),
    tokenConfig(),
  ], 'cmtat_token');

  for (const name of ['document_registry', 'rule_engine', 'rule_whitelist', 'rule_conditional_transfer'] as const) {
    contracts[name] = await deployContract(ctx, wasmHashes[name], [addr(issuer), none()], name);
  }

  // After the token, because it binds one irrevocably at construction — the
  // reverse of the token's own attachment, which is a later `set_snapshot_engine`
  // call. Two contracts each naming the other cannot both do it in a
  // constructor, so one side has to be a wiring step; the engine's binding is
  // the one that must not be changeable, so the token's is the mutable half.
  contracts.snapshot_engine = await deployContract(ctx, wasmHashes.snapshot_engine, [
    addr(issuer),
    none(),
    addr(contracts.cmtat_token),
  ], 'snapshot_engine');

  // The vault reads snapshots, so it binds the **engine**, not the token.
  // It calls the token only to check that the engine is still the
  // token's own (`snapshot_engine`, `snapshot_engine_bound_since`; SN-14).
  contracts.distribution_vault = await deployContract(ctx, wasmHashes.distribution_vault, [
    addr(issuer),
    none(),
    addr(contracts.snapshot_engine),
  ], 'distribution_vault');

  return { contracts, wasmHashes };
}

export interface WiringStep {
  name: string;
  apply: () => Promise<void>;
  verify: () => Promise<boolean>;
  /**
   * The token capability this binding requires, if any.
   *
   * A step declares **what it needs**, and the filter below reads it. The
   * filter does not match on `step.name`: a renamed step keeps its filter, and
   * naming a capability that does not exist is a type error.
   */
  needs?: keyof VariantCapabilities;
}

/**
 * The binding checklist, as executable steps that each verify themselves.
 *
 * Returned rather than run so a scenario can report each one as its own step —
 * "the wiring succeeded" is not a useful verdict when the interesting failure
 * is *which* binding was missed.
 */
export function wiringSteps(
  ctx: Ctx,
  d: Deployment,
  actors: Actors,
  variant: TokenVariant = 'standard-debt',
): WiringStep[] {
  // Two of the bindings do not exist on every variant. They are filtered
  // out at the end rather than guarded inside `apply`, so a skipped binding
  // never appears in the run record as a step that "passed" — it is absent,
  // which is what actually happened.
  const can = CAPABILITIES[variant];
  const issuer = actors.issuer;
  const signer = { signer: issuer };
  const token = d.contracts.cmtat_token;
  const engine = d.contracts.rule_engine;

  const steps: WiringStep[] = [
    {
      name: 'engine.bind_token(token)',
      apply: async () => {
        await invoke(ctx, engine, 'bind_token', [addr(issuer.publicKey()), addr(token)], signer);
      },
      verify: async () => read<boolean>(ctx, engine, 'is_token_bound', [addr(token)]),
    },
    {
      name: 'token.set_rule_engine(engine)',
      needs: 'ruleEngine',
      apply: async () => {
        await invoke(ctx, token, 'set_rule_engine', [addr(issuer.publicKey()), some(addr(engine))], signer);
      },
      verify: async () => (await read<string | null>(ctx, token, 'rule_engine')) === engine,
    },
    {
      // The forgettable one. Both rules, not just the one a scenario happens
      // to exercise: the engine calls *every* registered rule's notify hook.
      name: 'rule_whitelist.bind_executor(engine)',
      apply: async () => {
        await invoke(ctx, d.contracts.rule_whitelist, 'bind_executor', [addr(issuer.publicKey()), addr(engine)], signer);
      },
      verify: async () =>
        (await read<string | null>(ctx, d.contracts.rule_whitelist, 'executor')) === engine,
    },
    {
      name: 'rule_conditional_transfer.bind_executor(engine)',
      apply: async () => {
        await invoke(
          ctx,
          d.contracts.rule_conditional_transfer,
          'bind_executor',
          [addr(issuer.publicKey()), addr(engine)],
          signer,
        );
      },
      verify: async () =>
        (await read<string | null>(ctx, d.contracts.rule_conditional_transfer, 'executor')) === engine,
    },
    {
      name: 'token.set_document_registry(registry)',
      needs: 'documents',
      apply: async () => {
        await invoke(
          ctx,
          token,
          'set_document_registry',
          [addr(issuer.publicKey()), some(addr(d.contracts.document_registry))],
          signer,
        );
      },
      verify: async () =>
        (await read<string | null>(ctx, token, 'document_registry')) === d.contracts.document_registry,
    },
    {
      // **The step an operator forgets, and it fails *open*.** Omit this and
      // the token transfers perfectly happily while recording no snapshot
      // pre-state at all — no error, no warning, and the entitlement evidence
      // for every transfer until someone notices is not archived-and-restorable
      // but never written. Compare `rule.bind_executor` above, which fails
      // closed with `ExecutorNotSet` and is therefore self-announcing.
      //
      // The token refuses to *detach* an engine holding history (divergence
      // D-53), but nothing can make it refuse to run without one ever having
      // been attached — a token that never declares a dividend is a legitimate
      // configuration. So this step is the guard, and `verify` is what makes it
      // one.
      name: 'token.set_snapshot_engine(engine)',
      apply: async () => {
        await invoke(
          ctx,
          token,
          'set_snapshot_engine',
          [addr(issuer.publicKey()), some(addr(d.contracts.snapshot_engine))],
          signer,
        );
      },
      verify: async () =>
        (await read<string | null>(ctx, token, 'snapshot_engine')) === d.contracts.snapshot_engine,
    },
  ];

  // Light has neither entry point, so these bindings are not "skipped" so much
  // as inapplicable — the compliance stack and the registry are unreachable
  // from that variant by construction (`conformance.md`, "Coverage is per
  // variant"). The rules' own `bind_executor` steps stay: they bind a rule to
  // the engine, which is true regardless of whether any token can reach it.
  return steps.filter((step) => step.needs === undefined || can[step.needs]);
}

export { ROLES };
