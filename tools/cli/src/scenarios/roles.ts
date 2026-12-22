/**
 * Both access-control paths, end to end, on a real network.
 *
 * Built-in roles → refusals → SEP-41 cancellation by role → an attached
 * `permission55` provider → detached again → the admin handover. Every step
 * asserts; the run exits non-zero if any fails.
 *
 * # What this is actually for
 *
 * `happy-path` never grants a role: the issuer is the admin and does
 * everything, so it proves only that the admin holds every role. This
 * scenario exercises the two paths an issuer actually chooses between, and
 * the switch from one to the other.
 *
 * The provider path is the one most exposed by the gap between `soroban-sdk`'s
 * test environment and a real ledger. Every role check on a provider-managed
 * token is a cross-contract call chain — token → `p55-adapter` →
 * `permission55` — and the test environment resolves that chain in-process,
 * with no footprint, no fees and, under `mock_all_auths`, no real
 * authorisation. Here each grant on `permission55` is a real transaction
 * signed by its real minter, and each role check crosses two contract
 * boundaries on the ledger.
 *
 * # Which `permission55`
 *
 * The committed fixture, `fixtures/permission55.wasm`, pinned by hash in
 * `fixtures/README.md` — the same bytes the Rust suites test against. It is
 * deployed here as a counterpart for the scenario, exactly as the Rust suites
 * register it; nothing in any contract build depends on it.
 *
 * # Admin semantics under a provider
 *
 * With a provider attached, the provider decides every role, the admin's
 * included: the token's admin holds only what the provider grants it, and a
 * provider-granted `ADMIN` holds every role (`cmtat_types::auth::has_role`).
 * What the provider can never reach is the token's own admin-only calls —
 * `set_role_provider`, the admin handover and upgrade — which check the stored
 * admin directly, so a provider cannot lock the issuer out. Both halves are
 * asserted below for `set_role_provider`, against a provider that grants the
 * admin nothing and one that grants a stranger `ADMIN`. Upgrade, and a
 * provider that traps, are the Rust suites' (`tests/access_control.rs`,
 * `tests/conformance/authorization.rs`): neither needs a real ledger to show.
 */
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { Keypair, StrKey, scValToNative, xdr } from '@stellar/stellar-sdk';

import { CAPABILITIES, ERRORS, NetworkConfig, REPO_ROOT, ROLES, ROLE_NAMES, TokenVariant, WASM_DIR, wasmArtifact } from '../config';
import { actorNames, fund, makeActors } from '../keys';
import { SCENARIO_MAX_FEE, connect, deployContract, invoke, read, uploadWasm } from '../rpc';
import { Run } from '../run';
import { addr, buildWasm, i128, none, str, sym, tokenAttributes, tokenConfig, u32, u64 } from '../deploy';
import { buildRoleKeySet, trackedRoleKeys } from '../roles';
import { readEntries } from '../ledger';
import { addressFrozenKey } from '../freezes';
import { scanEvents } from '../snapshot';
import { emptyIndex, saveIndex } from '../state';
import { refreshCommand } from '../commands/refresh';
import { statusCommand } from '../commands/status';

/// `has_role`'s answer for a holder with no member entry: the admin, or any
/// holder while a provider is attached.
const NO_MEMBER_ENTRY = 4294967295;

/// Matches `permission55::permission_roles::ROLE_ID_STRIDE`, as `p55-adapter`
/// does: a role on `permission55` is `permission_set_id * 1000 + role_id`.
const P55_ROLE_ID_STRIDE = 1000n;

const PERMISSION55_WASM = path.join(REPO_ROOT, 'fixtures/permission55.wasm');

const LEDGERS_PER_DAY = 17_280;

/// Run a CLI command in-process, keeping its exit code and what it printed, so
/// a step can assert on the report and not only on the exit code.
async function captured(body: () => Promise<number>): Promise<{ code: number; out: string }> {
  const log = console.log;
  const lines: string[] = [];
  console.log = (...args: unknown[]) => {
    lines.push(args.map(String).join(' '));
    log(...args);
  };
  try {
    return { code: await body(), out: lines.join('\n') };
  } finally {
    console.log = log;
  }
}

export async function roles(
  network: NetworkConfig,
  opts: { skipBuild?: boolean; variant?: TokenVariant; maxFee?: bigint },
) {
  const variant: TokenVariant = opts.variant ?? 'standard-debt';
  const run = new Run('roles', network.name, new Date().toISOString(), !!opts.skipBuild);
  run.record.variant = variant;
  console.log(`\ncmtat roles on ${network.name} — ${variant} token\n`);
  // Inside `guard` for the reason `happy-path` gives: a build failure above it
  // would write no record at all.
  return run.guard(async () => {
    if (!opts.skipBuild) {
      console.log('  building contracts...');
      buildWasm();
    }
    await rolesBody(run, network, variant, opts.maxFee ?? SCENARIO_MAX_FEE);
  });
}

async function rolesBody(
  run: Run,
  network: NetworkConfig,
  variant: TokenVariant,
  maxFee: bigint,
): Promise<void> {
  const can = CAPABILITIES[variant];
  const actors = await makeActors(network);
  // The account the admin role is handed to at the end. Not in `Actors`
  // because no other scenario needs it.
  const carol = Keypair.random();
  await fund(network, carol);
  run.record.actors = { ...actorNames(actors), carol: carol.publicKey() };

  const { issuer, alice, bob, stranger } = actors;
  const ctx = connect(network, issuer, maxFee);
  const A = (k: Keypair) => addr(k.publicKey());
  const as = (k: Keypair) => ({ signer: k });

  // -- deploy ---------------------------------------------------------------

  let token = '';
  // Where `index` starts: no token event can precede it.
  const deployLedger = (await ctx.server.getLatestLedger()).sequence;
  let p55 = '';
  let adapter = '';
  let setId = 0n;

  await run.step('deploy the token, no role provider', async () => {
    const wasm = fs.readFileSync(path.join(WASM_DIR, `${wasmArtifact('cmtat_token', variant)}.wasm`));
    run.record.wasmHashes.cmtat_token = await uploadWasm(ctx, wasm);
    token = await deployContract(ctx, run.record.wasmHashes.cmtat_token, [
      A(issuer),
      none(),
      tokenAttributes('CMTA Roles', 'CMTAR', 0, 'CH0000000002'),
      tokenConfig(),
    ], 'cmtat_token');
    run.record.contracts.cmtat_token = token;
    return { ok: true, detail: token };
  });

  await run.step('deploy permission55 from the fixture; the issuer may mint and burn roles', async () => {
    const wasm = fs.readFileSync(PERMISSION55_WASM);
    run.record.wasmHashes.permission55 = await uploadWasm(ctx, wasm);
    p55 = await deployContract(ctx, run.record.wasmHashes.permission55, [A(issuer)], 'permission55');
    run.record.contracts.permission55 = p55;
    await invoke(ctx, p55, 'set_minter', [A(issuer), xdr.ScVal.scvBool(true)], as(issuer));
    await invoke(ctx, p55, 'set_burner', [A(issuer), xdr.ScVal.scvBool(true)], as(issuer));
    const minter = await read<boolean>(ctx, p55, 'is_minter', [A(issuer)]);
    const burner = await read<boolean>(ctx, p55, 'is_burner', [A(issuer)]);
    return { ok: minter && burner, expected: 'minter and burner', actual: `minter ${minter}, burner ${burner}` };
  });

  await run.step('create a permission set and deploy p55-adapter bound to it', async () => {
    const r = await invoke<bigint>(ctx, p55, 'create_permission_set', [str('cmtat-roles-scenario')], as(issuer));
    setId = BigInt(r.returnValue);
    const wasm = fs.readFileSync(path.join(WASM_DIR, `${wasmArtifact('p55_adapter', variant)}.wasm`));
    run.record.wasmHashes.p55_adapter = await uploadWasm(ctx, wasm);
    adapter = await deployContract(ctx, run.record.wasmHashes.p55_adapter, [addr(p55), u64(setId)], 'p55_adapter');
    run.record.contracts.p55_adapter = adapter;
    const boundTo = await read<string>(ctx, adapter, 'permission55');
    const boundSet = BigInt(await read<bigint>(ctx, adapter, 'permission_set_id'));
    return {
      ok: boundTo === p55 && boundSet === setId,
      expected: `${p55} / set ${setId}`,
      actual: `${boundTo} / set ${boundSet}`,
    };
  });

  const p55Role = (roleId: bigint) => u64(setId * P55_ROLE_ID_STRIDE + roleId);
  const hasRole = (k: Keypair, name: string) => read<number | null>(ctx, token, 'has_role', [A(k), sym(name)]);
  const pauseRoundTrip = async (k: Keypair) => {
    const a = await invoke(ctx, token, 'pause', [A(k)], as(k));
    const paused = await read<boolean>(ctx, token, 'paused');
    await invoke(ctx, token, 'unpause', [A(k)], as(k));
    const after = await read<boolean>(ctx, token, 'paused');
    return { ok: paused && !after, expected: 'paused, then not', actual: `paused ${paused}, then ${after}`, hash: a.hash };
  };
  const grant = (account: Keypair, role: string, caller: Keypair) =>
    invoke(ctx, token, 'grant_role', [A(account), sym(role), A(caller)], as(caller));
  const revoke = (account: Keypair, role: string, caller: Keypair) =>
    invoke(ctx, token, 'revoke_role', [A(account), sym(role), A(caller)], as(caller));
  const setProvider = (provider: string | null, caller: Keypair) =>
    invoke(ctx, token, 'set_role_provider', [A(caller), provider ? addr(provider) : none()], as(caller));

  // -- built-in roles -------------------------------------------------------

  await run.expect('the constructor owner is the admin', issuer.publicKey(), () =>
    read<string>(ctx, token, 'get_admin'),
  );
  await run.expect('has_role(issuer, admin) answers without a member entry', NO_MEMBER_ENTRY, () =>
    hasRole(issuer, 'admin'),
  );
  await run.expect('no role provider is attached', null, () => read<string | null>(ctx, token, 'role_provider'));
  await run.step('the admin pauses and unpauses without any grant', () => pauseRoundTrip(issuer));
  await run.expectRejected('a stranger cannot pause', ERRORS.TOKEN_UNAUTHORISED, () =>
    invoke(ctx, token, 'pause', [A(stranger)], as(stranger)),
  );
  await run.expectRejected('a stranger cannot grant a role', ERRORS.TOKEN_UNAUTHORISED, () =>
    grant(stranger, ROLE_NAMES.PAUSER, stranger),
  );

  await run.step('the admin grants pauser to alice; role_granted is emitted', async () => {
    const r = await grant(alice, ROLE_NAMES.PAUSER, issuer);
    const ev = tokenEvent(r.events, token, 'role_granted');
    const ok =
      !!ev &&
      ev.topics[1] === ROLE_NAMES.PAUSER &&
      ev.topics[2] === alice.publicKey() &&
      (ev.data as Record<string, unknown>).caller === issuer.publicKey();
    return {
      ok,
      expected: `role_granted [pauser, ${alice.publicKey()}] { caller: issuer }`,
      actual: ev ? JSON.stringify(ev) : 'no role_granted event',
      hash: r.hash,
    };
  });
  await run.expect('has_role(alice, pauser) is her member index', 0, () => hasRole(alice, ROLE_NAMES.PAUSER));
  await run.step('enumeration lists alice as the one pauser', async () => {
    const count = await read<number>(ctx, token, 'get_role_member_count', [sym(ROLE_NAMES.PAUSER)]);
    const member = await read<string>(ctx, token, 'get_role_member', [sym(ROLE_NAMES.PAUSER), u32(0)]);
    const existing = await read<string[]>(ctx, token, 'get_existing_roles');
    const actual = `count ${count}, member ${member}, existing [${existing.join(', ')}]`;
    const expected = `count 1, member ${alice.publicKey()}, existing [pauser]`;
    return { ok: actual === expected, expected, actual };
  });
  await run.step('alice pauses and unpauses on her grant', () => pauseRoundTrip(alice));

  await run.step('the admin grants minter to bob, who mints 100 to alice', async () => {
    await grant(bob, ROLE_NAMES.MINTER, issuer);
    const r = await invoke(ctx, token, 'mint', [A(alice), i128(100n), A(bob)], as(bob));
    const bal = BigInt(await read<bigint>(ctx, token, 'balance', [A(alice)]));
    return { ok: bal === 100n, expected: '100', actual: String(bal), hash: r.hash };
  });

  await run.expectRejected('admin is not a grantable role', ERRORS.TOKEN_ADMIN_NOT_GRANTABLE, () =>
    grant(bob, 'admin', issuer),
  );
  // A satellite's role: it has an id, and no name on the token.
  await run.expectRejected('a role with no name on the token is unknown', ERRORS.TOKEN_UNKNOWN_ROLE, () =>
    grant(bob, 'rules_manager', issuer),
  );
  // Each build accepts only the names it checks.
  const unchecked = !can.documents ? ROLE_NAMES.DOCUMENT : !can.debt ? ROLE_NAMES.DEBT : undefined;
  if (unchecked) {
    await run.expectRejected(`'${unchecked}' is not a role this build checks`, ERRORS.TOKEN_UNKNOWN_ROLE, () =>
      grant(bob, unchecked, issuer),
    );
  } else {
    run.skip('a role name this build does not check', 'Standard+Debt checks every named role');
  }

  await run.step('the admin makes pauser the role admin of minter', async () => {
    const r = await invoke(ctx, token, 'set_role_admin', [sym(ROLE_NAMES.MINTER), sym(ROLE_NAMES.PAUSER)], as(issuer));
    const roleAdmin = await read<string | null>(ctx, token, 'get_role_admin', [sym(ROLE_NAMES.MINTER)]);
    return { ok: roleAdmin === ROLE_NAMES.PAUSER, expected: 'pauser', actual: String(roleAdmin), hash: r.hash };
  });
  await run.step('alice, as role admin, grants minter to the stranger and revokes it', async () => {
    await grant(stranger, ROLE_NAMES.MINTER, alice);
    const held = await hasRole(stranger, ROLE_NAMES.MINTER);
    const r = await revoke(stranger, ROLE_NAMES.MINTER, alice);
    const after = await hasRole(stranger, ROLE_NAMES.MINTER);
    return {
      ok: held === 1 && after === null,
      expected: 'member index 1, then not held',
      actual: `${held}, then ${after}`,
      hash: r.hash,
    };
  });
  await run.expectRejected('bob holds no role admin over pauser', ERRORS.TOKEN_UNAUTHORISED, () =>
    grant(stranger, ROLE_NAMES.PAUSER, bob),
  );

  // -- the CLI's role maintenance, against live entries ---------------------

  const state = path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'cmtat-roles-')), 'state.json');

  // pauser: count, account(0), member(alice); minter: count, account(0),
  // member(bob), and its role admin. The stranger's minter entries were
  // removed on revoke.
  await run.step('the CLI finds the seven live role entries, none archived', async () => {
    const set = await buildRoleKeySet(ctx, token);
    const { keys, states } = await trackedRoleKeys(ctx, set);
    const live = states.filter((s) => s.present).length;
    return {
      ok: !set.provider && set.archived.length === 0 && keys.length === 7 && live === 7,
      expected: '7 keys, 7 present, none archived',
      actual: `${keys.length} keys, ${live} present, ${set.archived.length} archived: ${keys.map((k) => k.label).join(', ')}`,
    };
  });
  // A freeze on an address that never held a token: only a freeze event
  // names it, so only the index's freeze record can bring it to `refresh`.
  const frozenOnly = Keypair.random().publicKey();
  await run.step('freeze an address that never held a token; the index records it', async () => {
    const r = await invoke(ctx, token, 'set_address_frozen', [addr(frozenOnly), xdr.ScVal.scvBool(true), A(issuer)], as(issuer));
    const index = emptyIndex(network.name, token, deployLedger);
    await scanEvents(ctx, token, deployLedger, index);
    saveIndex(index, state);
    const recorded = Object.keys(index.freezeAccounts ?? {});
    return {
      ok: recorded.length === 1 && recorded[0] === frozenOnly,
      expected: `freezeAccounts [${frozenOnly}]`,
      actual: `[${recorded.join(', ')}]`,
      hash: r.hash,
    };
  });

  // The entries were written minutes ago at 120 days, so "at least 119 days
  // afterwards" would also hold for a refresh that extended nothing. A 121-day
  // threshold makes all seven stale; each must then live strictly longer than
  // it did before the refresh.
  await run.step('cmtat-cli refresh extends all seven and the freeze entry, each beyond its previous TTL', async () => {
    const set = await buildRoleKeySet(ctx, token);
    const { keys: roleKeys } = await trackedRoleKeys(ctx, set);
    const keys = [...roleKeys, { key: addressFrozenKey(token, frozenOnly) }];
    const before = await readEntries(ctx, keys.map((k) => k.key));
    const { code, out } = await captured(() =>
      refreshCommand(network, { token, state, thresholdDays: 121, secret: issuer.secret(), maxFee }),
    );
    const after = await readEntries(ctx, keys.map((k) => k.key));
    const now = (await ctx.server.getLatestLedger()).sequence;
    const longer = after.filter((a, i) => (a.liveUntilLedgerSeq ?? 0) > (before[i].liveUntilLedgerSeq ?? 0)).length;
    const minDays = Math.min(...after.map((a) => ((a.liveUntilLedgerSeq ?? 0) - now) / LEDGERS_PER_DAY));
    const reported =
      out.includes('roles   7 readable, 0 warm, 7 to extend, 0 past TTL') &&
      out.includes('freezes 1 account(s) named by freeze events') &&
      out.includes('1 entry readable, 0 warm, 1 to extend, 0 past TTL');
    return {
      ok: code === 0 && reported && longer === 8 && minDays >= 119,
      expected: "exit 0, '7 to extend' and the freeze's '1 to extend' reported, 8 of 8 TTLs longer, each >= 119 days",
      actual: `exit ${code}, reported ${reported}, ${longer} of ${keys.length} longer, shortest ${minDays.toFixed(1)} days`,
    };
  });
  await run.step('cmtat-cli status reports the seven entries healthy', async () => {
    const { code, out } = await captured(() => statusCommand(network, { token, state }));
    const reported = out.includes('roles      7 readable key(s), 0 past TTL');
    return { ok: code === 0 && reported, expected: "exit 0, '7 readable key(s), 0 past TTL'", actual: `exit ${code}, reported ${reported}` };
  });

  await run.step('bob renounces minter', async () => {
    const r = await invoke(ctx, token, 'renounce_role', [sym(ROLE_NAMES.MINTER), A(bob)], as(bob));
    const held = await hasRole(bob, ROLE_NAMES.MINTER);
    const count = await read<number>(ctx, token, 'get_role_member_count', [sym(ROLE_NAMES.MINTER)]);
    return { ok: held === null && count === 0, expected: 'not held, count 0', actual: `${held}, count ${count}`, hash: r.hash };
  });

  // -- SEP-41 cancellation: `burner_self` and `burner_from` ------------------
  //
  // Alice holds 100 (bob's mint above). `tokenConfig()` deploys with
  // `allow_self_burn` off, so only the roles decide; the pause stops both paths
  // whatever `pause_affects_burn` says.

  const balanceOf = async (k: Keypair) => BigInt(await read<bigint>(ctx, token, 'balance', [A(k)]));
  const burn = (k: Keypair, amount: bigint) => invoke(ctx, token, 'burn', [A(k), i128(amount)], as(k));
  const burnFrom = (spender: Keypair, from: Keypair, amount: bigint) =>
    invoke(ctx, token, 'burn_from', [A(spender), A(from), i128(amount)], as(spender));

  await run.expectRejected('alice cannot burn her own tokens without burner_self', ERRORS.TOKEN_SELF_BURN_NOT_PERMITTED, () =>
    burn(alice, 10n),
  );
  await run.step('the admin grants burner_self to alice, who burns 10', async () => {
    await grant(alice, ROLE_NAMES.BURNER_SELF, issuer);
    const r = await burn(alice, 10n);
    const bal = await balanceOf(alice);
    return { ok: bal === 90n, expected: '90', actual: String(bal), hash: r.hash };
  });
  await run.step('alice approves bob for 20', async () => {
    const expiry = (await ctx.server.getLatestLedger()).sequence + 1_000;
    const r = await invoke(ctx, token, 'approve', [A(alice), A(bob), i128(20n), u32(expiry)], as(alice));
    const allowance = BigInt(await read<bigint>(ctx, token, 'allowance', [A(alice), A(bob)]));
    return { ok: allowance === 20n, expected: '20', actual: String(allowance), hash: r.hash };
  });
  await run.expectRejected('an allowance alone does not let bob burn_from: he holds no burner_from', ERRORS.TOKEN_UNAUTHORISED, () =>
    burnFrom(bob, alice, 10n),
  );
  await run.step('the admin grants burner_from to bob, who burns 10 of alice against the allowance', async () => {
    await grant(bob, ROLE_NAMES.BURNER_FROM, issuer);
    const r = await burnFrom(bob, alice, 10n);
    const bal = await balanceOf(alice);
    const allowance = BigInt(await read<bigint>(ctx, token, 'allowance', [A(alice), A(bob)]));
    return {
      ok: bal === 80n && allowance === 10n,
      expected: 'balance 80, allowance 10',
      actual: `balance ${bal}, allowance ${allowance}`,
      hash: r.hash,
    };
  });
  await run.step('the admin pauses', async () => {
    const r = await invoke(ctx, token, 'pause', [A(issuer)], as(issuer));
    const paused = await read<boolean>(ctx, token, 'paused');
    return { ok: paused, expected: 'paused', actual: String(paused), hash: r.hash };
  });
  await run.expectRejected('while paused, alice cannot burn despite burner_self', ERRORS.TOKEN_PAUSED, () =>
    burn(alice, 1n),
  );
  await run.expectRejected('while paused, bob cannot burn_from despite burner_from', ERRORS.TOKEN_PAUSED, () =>
    burnFrom(bob, alice, 1n),
  );
  await run.step('the admin unpauses and revokes both burn grants; pauser remains', async () => {
    await invoke(ctx, token, 'unpause', [A(issuer)], as(issuer));
    await revoke(alice, ROLE_NAMES.BURNER_SELF, issuer);
    const r = await revoke(bob, ROLE_NAMES.BURNER_FROM, issuer);
    const paused = await read<boolean>(ctx, token, 'paused');
    const existing = await read<string[]>(ctx, token, 'get_existing_roles');
    const bal = await balanceOf(alice);
    const actual = `paused ${paused}, existing [${existing.join(', ')}], balance ${bal}`;
    const expected = 'paused false, existing [pauser], balance 80';
    return { ok: actual === expected, expected, actual, hash: r.hash };
  });

  await run.expectRejected('a provider cannot be attached while a built-in grant exists', ERRORS.TOKEN_BUILT_IN_ROLES_NOT_EMPTY, () =>
    setProvider(adapter, issuer),
  );
  await run.expectRejected('only the admin attaches a provider', ERRORS.TOKEN_UNAUTHORISED, () =>
    setProvider(adapter, alice),
  );
  await run.step('the admin revokes alice; role_revoked is emitted and no grant remains', async () => {
    const r = await revoke(alice, ROLE_NAMES.PAUSER, issuer);
    const ev = tokenEvent(r.events, token, 'role_revoked');
    const existing = await read<string[]>(ctx, token, 'get_existing_roles');
    const ok =
      existing.length === 0 &&
      !!ev &&
      ev.topics[1] === ROLE_NAMES.PAUSER &&
      ev.topics[2] === alice.publicKey() &&
      (ev.data as Record<string, unknown>).caller === issuer.publicKey();
    return {
      ok,
      expected: `role_revoked [pauser, ${alice.publicKey()}] { caller: issuer }, existing []`,
      actual: `${ev ? JSON.stringify(ev) : 'no role_revoked event'}, existing [${existing.join(', ')}]`,
      hash: r.hash,
    };
  });
  await run.expectRejected('alice can no longer pause', ERRORS.TOKEN_UNAUTHORISED, () =>
    invoke(ctx, token, 'pause', [A(alice)], as(alice)),
  );

  // -- permission55 as the role provider ------------------------------------

  await run.step('the admin attaches p55-adapter; role_provider_set is emitted', async () => {
    const r = await setProvider(adapter, issuer);
    const ev = tokenEvent(r.events, token, 'role_provider_set');
    const provider = await read<string | null>(ctx, token, 'role_provider');
    const evProvider = ev ? (ev.data as Record<string, unknown>).provider : undefined;
    return {
      ok: provider === adapter && evProvider === adapter,
      expected: `role_provider ${adapter}, event provider ${adapter}`,
      actual: `role_provider ${provider}, event provider ${String(evProvider)}`,
      hash: r.hash,
    };
  });

  await run.expectRejected('grant_role is refused: roles are managed by the provider', ERRORS.TOKEN_ROLES_MANAGED_BY_PROVIDER, () =>
    grant(alice, ROLE_NAMES.PAUSER, issuer),
  );
  await run.expectRejected('revoke_role is refused', ERRORS.TOKEN_ROLES_MANAGED_BY_PROVIDER, () =>
    revoke(alice, ROLE_NAMES.PAUSER, issuer),
  );
  await run.expectRejected('set_role_admin is refused', ERRORS.TOKEN_ROLES_MANAGED_BY_PROVIDER, () =>
    invoke(ctx, token, 'set_role_admin', [sym(ROLE_NAMES.MINTER), sym(ROLE_NAMES.PAUSER)], as(issuer)),
  );
  await run.expectRejected('get_role_member_count is refused', ERRORS.TOKEN_ROLES_MANAGED_BY_PROVIDER, () =>
    read(ctx, token, 'get_role_member_count', [sym(ROLE_NAMES.PAUSER)]),
  );
  await run.expectRejected('get_existing_roles is refused', ERRORS.TOKEN_ROLES_MANAGED_BY_PROVIDER, () =>
    read(ctx, token, 'get_existing_roles'),
  );

  await run.expect('the token admin holds no ADMIN the provider has not granted', null, () => hasRole(issuer, 'admin'));
  await run.expectRejected('so the token admin cannot pause', ERRORS.TOKEN_UNAUTHORISED, () =>
    invoke(ctx, token, 'pause', [A(issuer)], as(issuer)),
  );

  await run.expect('alice holds no pauser before the provider grants it', null, () => hasRole(alice, ROLE_NAMES.PAUSER));
  await run.step('permission55 grants pauser to alice; the token sees it', async () => {
    const r = await invoke(ctx, p55, 'mint', [A(issuer), A(alice), p55Role(ROLES.PAUSER)], as(issuer));
    const held = await hasRole(alice, ROLE_NAMES.PAUSER);
    return { ok: held === NO_MEMBER_ENTRY, expected: String(NO_MEMBER_ENTRY), actual: String(held), hash: r.hash };
  });
  await run.step('alice pauses and unpauses through the provider', () => pauseRoundTrip(alice));
  await run.step('permission55 grants minter to bob, who mints 50 to alice', async () => {
    await invoke(ctx, p55, 'mint', [A(issuer), A(bob), p55Role(ROLES.MINTER)], as(issuer));
    const r = await invoke(ctx, token, 'mint', [A(alice), i128(50n), A(bob)], as(bob));
    const bal = BigInt(await read<bigint>(ctx, token, 'balance', [A(alice)]));
    // 100 minted, 20 cancelled by the burn steps above, 50 minted here.
    return { ok: bal === 130n, expected: '130', actual: String(bal), hash: r.hash };
  });
  await run.expectRejected('a provider minter cannot pause: roles stay separate', ERRORS.TOKEN_UNAUTHORISED, () =>
    invoke(ctx, token, 'pause', [A(bob)], as(bob)),
  );
  await run.expectRejected('a provider pauser cannot mint', ERRORS.TOKEN_UNAUTHORISED, () =>
    invoke(ctx, token, 'mint', [A(alice), i128(1n), A(alice)], as(alice)),
  );
  // The adapter's composite id, on the ledger: the same role in another
  // permission set is another token id on permission55 and must not count.
  await run.step('a minter grant in another permission set does not count', async () => {
    const r = await invoke<bigint>(ctx, p55, 'create_permission_set', [str('cmtat-roles-other-set')], as(issuer));
    const other = BigInt(r.returnValue);
    const m = await invoke(ctx, p55, 'mint', [A(issuer), A(stranger), u64(other * P55_ROLE_ID_STRIDE + ROLES.MINTER)], as(issuer));
    const held = await hasRole(stranger, ROLE_NAMES.MINTER);
    return {
      ok: other !== setId && held === null,
      expected: `another set than ${setId}, has_role null`,
      actual: `set ${other}, has_role ${held}`,
      hash: m.hash,
    };
  });
  await run.step('permission55 revokes alice; the token sees it', async () => {
    const r = await invoke(ctx, p55, 'burn', [A(issuer), A(alice), p55Role(ROLES.PAUSER)], as(issuer));
    const held = await hasRole(alice, ROLE_NAMES.PAUSER);
    return { ok: held === null, expected: 'null', actual: String(held), hash: r.hash };
  });
  await run.expectRejected('alice can no longer pause', ERRORS.TOKEN_UNAUTHORISED, () =>
    invoke(ctx, token, 'pause', [A(alice)], as(alice)),
  );

  await run.step("permission55 grants its ADMIN to the stranger, who holds every role", async () => {
    await invoke(ctx, p55, 'mint', [A(issuer), A(stranger), p55Role(ROLES.ADMIN)], as(issuer));
    const admin = await hasRole(stranger, 'admin');
    const pauser = await hasRole(stranger, ROLE_NAMES.PAUSER);
    const rt = await pauseRoundTrip(stranger);
    return {
      ok: admin === NO_MEMBER_ENTRY && pauser === NO_MEMBER_ENTRY && rt.ok,
      expected: `admin ${NO_MEMBER_ENTRY}, pauser ${NO_MEMBER_ENTRY}, pause round trip`,
      actual: `admin ${admin}, pauser ${pauser}, ${rt.actual}`,
      hash: rt.hash,
    };
  });
  await run.expectRejected("a provider ADMIN cannot detach the provider: that is the token admin's", ERRORS.TOKEN_UNAUTHORISED, () =>
    setProvider(null, stranger),
  );

  await run.step('the CLI reports a provider and nothing to maintain', async () => {
    const set = await buildRoleKeySet(ctx, token);
    const code = await statusCommand(network, { token, state });
    return { ok: set.provider && code === 0, expected: 'provider, exit 0', actual: `provider ${set.provider}, exit ${code}` };
  });

  await run.step('the token admin detaches the provider', async () => {
    const r = await setProvider(null, issuer);
    const provider = await read<string | null>(ctx, token, 'role_provider');
    return { ok: provider === null, expected: 'null', actual: String(provider), hash: r.hash };
  });

  // -- back to built-in roles -----------------------------------------------

  await run.expectRejected('provider grants no longer count: bob cannot mint', ERRORS.TOKEN_UNAUTHORISED, () =>
    invoke(ctx, token, 'mint', [A(alice), i128(1n), A(bob)], as(bob)),
  );
  await run.step('the admin is the admin again, and the stranger is not', async () => {
    const issuerAdmin = await hasRole(issuer, 'admin');
    const strangerAdmin = await hasRole(stranger, 'admin');
    return {
      ok: issuerAdmin === NO_MEMBER_ENTRY && strangerAdmin === null,
      expected: `issuer ${NO_MEMBER_ENTRY}, stranger null`,
      actual: `issuer ${issuerAdmin}, stranger ${strangerAdmin}`,
    };
  });

  // -- the admin handover ---------------------------------------------------

  await run.expectRejected('an offer past the maximum entry lifetime is refused', ERRORS.TOKEN_INVALID_TRANSFER_LIVE_UNTIL_LEDGER, async () => {
    const latest = (await ctx.server.getLatestLedger()).sequence;
    return invoke(ctx, token, 'transfer_admin_role', [A(carol), u32(latest + 10_000_000)], as(issuer));
  });
  await run.step('the admin offers the role to carol, then cancels', async () => {
    const latest = (await ctx.server.getLatestLedger()).sequence;
    await invoke(ctx, token, 'transfer_admin_role', [A(carol), u32(latest + 1000)], as(issuer));
    const r = await invoke(ctx, token, 'transfer_admin_role', [A(carol), u32(0)], as(issuer));
    const ev = tokenEvent(r.events, token, 'admin_transfer_initiated');
    const ok = !!ev && (ev.data as Record<string, unknown>).live_until_ledger === 0;
    return { ok, expected: 'admin_transfer_initiated with live_until_ledger 0', actual: ev ? JSON.stringify(ev) : 'no event', hash: r.hash };
  });
  await run.expectRejected('carol cannot accept a cancelled offer', ERRORS.TOKEN_NO_PENDING_TRANSFER, () =>
    invoke(ctx, token, 'accept_admin_transfer', [], as(carol)),
  );
  await run.step('the admin offers the role to carol again; admin_transfer_initiated is emitted', async () => {
    const latest = (await ctx.server.getLatestLedger()).sequence;
    const r = await invoke(ctx, token, 'transfer_admin_role', [A(carol), u32(latest + 1000)], as(issuer));
    const ev = tokenEvent(r.events, token, 'admin_transfer_initiated');
    const admin = await read<string>(ctx, token, 'get_admin');
    const data = (ev?.data ?? {}) as Record<string, unknown>;
    const ok =
      admin === issuer.publicKey() &&
      !!ev &&
      ev.topics[1] === issuer.publicKey() &&
      data.new_admin === carol.publicKey() &&
      data.live_until_ledger === latest + 1000;
    return {
      ok,
      expected: `admin still the issuer; event [issuer] { new_admin: carol, live_until_ledger: ${latest + 1000} }`,
      actual: `admin ${admin}; event ${ev ? JSON.stringify(ev) : 'none'}`,
      hash: r.hash,
    };
  });
  await run.expectRejected('the admin cannot renounce while an offer is open', ERRORS.TOKEN_TRANSFER_IN_PROGRESS, () =>
    invoke(ctx, token, 'renounce_admin', [], as(issuer)),
  );
  await run.step('carol accepts; admin_transfer_completed is emitted', async () => {
    const r = await invoke(ctx, token, 'accept_admin_transfer', [], as(carol));
    const ev = tokenEvent(r.events, token, 'admin_transfer_completed');
    const admin = await read<string>(ctx, token, 'get_admin');
    const ok =
      admin === carol.publicKey() &&
      !!ev &&
      ev.topics[1] === carol.publicKey() &&
      (ev.data as Record<string, unknown>).previous_admin === issuer.publicKey();
    return {
      ok,
      expected: `admin ${carol.publicKey()}, event [${carol.publicKey()}] { previous_admin: issuer }`,
      actual: `admin ${admin}, event ${ev ? JSON.stringify(ev) : 'none'}`,
      hash: r.hash,
    };
  });
  await run.expectRejected('the previous admin can no longer grant', ERRORS.TOKEN_UNAUTHORISED, () =>
    grant(alice, ROLE_NAMES.PAUSER, issuer),
  );
  await run.step('the new admin attaches the provider again', async () => {
    const r = await setProvider(adapter, carol);
    const provider = await read<string | null>(ctx, token, 'role_provider');
    return { ok: provider === adapter, expected: adapter, actual: String(provider), hash: r.hash };
  });

  // Last, because it cannot be undone. Renouncing with a provider attached
  // pins it: roles stay the provider's and nobody can swap it out.
  await run.step('the new admin renounces with the provider attached; there is no admin', async () => {
    const r = await invoke(ctx, token, 'renounce_admin', [], as(carol));
    const ev = tokenEvent(r.events, token, 'admin_renounced');
    const admin = await read<string | null>(ctx, token, 'get_admin');
    const ok = admin === null && !!ev && ev.topics[1] === carol.publicKey();
    return {
      ok,
      expected: `get_admin null, admin_renounced [${carol.publicKey()}]`,
      actual: `${admin}, ${ev ? JSON.stringify(ev) : 'no event'}`,
      hash: r.hash,
    };
  });
  await run.expectRejected('the provider is pinned: detaching fails with AdminNotSet', ERRORS.TOKEN_ADMIN_NOT_SET, () =>
    setProvider(null, carol),
  );
  await run.step('permission55 still governs roles: it grants pauser, alice pauses', async () => {
    await invoke(ctx, p55, 'mint', [A(issuer), A(alice), p55Role(ROLES.PAUSER)], as(issuer));
    return pauseRoundTrip(alice);
  });
  await run.step('and revoking on permission55 still takes effect', async () => {
    const r = await invoke(ctx, p55, 'burn', [A(issuer), A(alice), p55Role(ROLES.PAUSER)], as(issuer));
    const held = await hasRole(alice, ROLE_NAMES.PAUSER);
    return { ok: held === null, expected: 'null', actual: String(held), hash: r.hash };
  });
  await run.expectRejected('alice can no longer pause', ERRORS.TOKEN_UNAUTHORISED, () =>
    invoke(ctx, token, 'pause', [A(alice)], as(alice)),
  );

  fs.rmSync(path.dirname(state), { recursive: true, force: true });
}

/** The first event `contract` emitted whose first topic is `name`, decoded. */
function tokenEvent(
  events: xdr.ContractEvent[],
  contract: string,
  name: string,
): { topics: unknown[]; data: unknown } | undefined {
  for (const e of events) {
    const from = e.contractId();
    if (!from || StrKey.encodeContract(Buffer.from(from as unknown as Uint8Array)) !== contract) continue;
    const body = e.body().v0();
    const topics = body.topics().map((t) => scValToNative(t));
    if (topics[0] === name) return { topics, data: scValToNative(body.data()) };
  }
  return undefined;
}
