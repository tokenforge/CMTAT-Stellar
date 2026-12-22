/**
 * Networks, paths, and the contracts this workspace deploys.
 *
 * One place so a scenario cannot disagree with a deploy about which network it
 * is on or which wasm it is talking to.
 */
import * as path from 'path';
import { Networks } from '@stellar/stellar-sdk';

export type NetworkName = 'testnet' | 'local' | 'mainnet';

export interface NetworkConfig {
  name: NetworkName;
  /** Empty when the CLI ships none: the operator names one with `--rpc-url`. */
  rpcUrl: string;
  networkPassphrase: string;
  friendbotUrl?: string;
  /**
   * Seconds of claim window the distribution scenario opens, measured from
   * ledger time at `create_distribution`.
   *
   * The window has to span six transactions — create, fund, exclude,
   * open_claims, re-admit, claim — because `open_claims` rejects with `ClaimWindowClosed` (14412)
   * once the deadline has passed, and `create_distribution` rejects a deadline
   * already behind the clock (`ClaimDeadlineInPast`, 14305). Then it has to
   * *expire* before `reclaim`, which refuses while the window is open (14413).
   *
   * So this is bounded on both sides and it is **network-dependent**: a margin
   * that fits a local network closing ledgers in about a second does not fit
   * testnet. Sized generously rather than tightly;
   * the cost of a margin that is too large is only the wait, and the cost of
   * one too small is a red scenario that looks like a contract defect.
   *
   * Absent where no scenario runs.
   */
  claimDeadlineMarginSeconds?: number;
}

export const NETWORKS: Record<NetworkName, NetworkConfig> = {
  testnet: {
    name: 'testnet',
    rpcUrl: 'https://soroban-testnet.stellar.org',
    networkPassphrase: Networks.TESTNET,
    friendbotUrl: 'https://friendbot.stellar.org',
    // ~5s ledgers, plus real network round-trips per transaction.
    claimDeadlineMarginSeconds: 150,
  },
  // `stellar container start local` — used for the archival scenario, which
  // cannot run on a public network: no entry can start below
  // `min_persistent_ttl` (~7 days) and the snapshot engine extends its writes
  // to 120, so observing a real archival needs settings we control.
  local: {
    name: 'local',
    rpcUrl: 'http://localhost:8000/rpc',
    networkPassphrase: Networks.STANDALONE,
    friendbotUrl: 'http://localhost:8000/friendbot',
    // ~1s ledgers, six transactions.
    claimDeadlineMarginSeconds: 25,
  },
  // The public network, for the maintenance commands only: the scenarios and
  // the probe deploy throwaway test contracts and run only on
  // {@link TEST_NETWORKS}. No RPC is bundled: which provider to trust with a
  // security token's maintenance is the operator's choice, made with `--rpc-url`
  // or `$CMTAT_RPC_URL`. Its transaction limits are testnet's (`ledger.ts`, read
  // from both on 2026-11-04); its `min_persistent_ttl` is 2,073,600 ledgers, 120
  // days, where testnet's is 7, so a restore there already pays 120 days.
  mainnet: {
    name: 'mainnet',
    rpcUrl: '',
    networkPassphrase: Networks.PUBLIC,
  },
};

/** The networks with a friendbot, where the scenarios and the probe run. */
export const TEST_NETWORKS: NetworkName[] = ['testnet', 'local'];

/** `url`'s scheme, host and port: what may be printed of an RPC URL, whose path or query may hold an API key. */
export function rpcOrigin(url: string): string {
  try {
    return new URL(url).origin;
  } catch {
    return '<the RPC URL given>';
  }
}

/**
 * The parts of an RPC URL that may hold a key, longest first: each path
 * segment and query value of 8 characters or more, raw, decoded, decoded with
 * `+` read as a space, and fully percent-encoded. A provider may echo any of them in an error. A
 * shorter part is left alone, so that a path like `/mainnet` does not redact
 * every mention of the network; so is the host.
 */
export function rpcSecrets(url: string): string[] {
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    return [url];
  }
  const decode = (x: string) => {
    try {
      return decodeURIComponent(x);
    } catch {
      return x;
    }
  };
  const out = new Set<string>();
  const add = (raw: string) => {
    if (raw.length < 8) return;
    const decoded = decode(raw);
    for (const form of [raw, decoded, decode(raw.replace(/\+/g, ' ')), encodeURIComponent(decoded)]) out.add(form);
  };
  for (const seg of parsed.pathname.split('/')) add(seg);
  for (const pair of parsed.search.slice(1).split('&')) add(pair.slice(pair.indexOf('=') + 1));
  return [...out].sort((a, b) => b.length - a.length);
}

/** `text` with every {@link rpcSecrets} part of `url` replaced. */
export function scrubRpc(text: string, url: string): string {
  return rpcSecrets(url).reduce((t, secret) => t.split(secret).join('<redacted>'), text);
}

/** Whether `url` is plain http, read as the guard in {@link resolveNetworkConfig} reads it. */
export function allowsHttp(url: string): boolean {
  try {
    return new URL(url).protocol === 'http:';
  } catch {
    return false;
  }
}

const LOOPBACK = new Set(['localhost', '127.0.0.1', '[::1]']);

/**
 * The network a command runs against, with the RPC it names: `rpcUrl` when
 * given, else the bundled one. A string is a usage error, for the caller to
 * report: an unknown name, a network outside `allowed`, no RPC at all, an RPC
 * that is not an http(s) URL, one carrying a user name or password, which no
 * request can send and every error would print, or, on mainnet, plain http to
 * another machine, whose answers anyone on the path could forge.
 */
export function resolveNetworkConfig(
  name: string,
  rpcUrl: string | undefined,
  allowed: NetworkName[] = Object.keys(NETWORKS) as NetworkName[],
): NetworkConfig | string {
  const network = (allowed as string[]).includes(name) ? NETWORKS[name as NetworkName] : undefined;
  if (!network) return `unknown network '${name}' — expected ${allowed.join(', ')}`;
  const url = rpcUrl?.trim() || network.rpcUrl;
  if (!url) return `no RPC for ${name}: pass --rpc-url <url> or set CMTAT_RPC_URL`;
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    return `the RPC URL for ${name} is not a URL`;
  }
  if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
    return `the RPC at ${rpcOrigin(url)} is neither http nor https`;
  }
  if (parsed.username || parsed.password) {
    return `the RPC URL for ${name} carries a user name or password, which cannot be sent; put a key in its path or query`;
  }
  if (name === 'mainnet' && parsed.protocol === 'http:' && !LOOPBACK.has(parsed.hostname)) {
    return `the RPC at ${parsed.origin} is plain http to another machine; use https`;
  }
  return { ...network, rpcUrl: url };
}

export const REPO_ROOT = path.resolve(__dirname, '../../..');
export const WASM_DIR = path.join(REPO_ROOT, 'target/wasm32v1-none/release');
export const RUNS_DIR = path.join(REPO_ROOT, 'tools/cli/runs');

/**
 * The deployables, in dependency order.
 *
 * Order matters for deployment, not just for tidiness: the snapshot
 * engine takes the token's address in its constructor and the vault takes the
 * engine's, so the token comes before the engine and the engine before the
 * vault. Nothing else has a construction-time dependency — the rest are wired
 * afterwards, and that wiring is the part an operator forgets (see
 * `wiringSteps` in `deploy.ts`).
 */
export const CONTRACTS = [
  'cmtat_token',
  'snapshot_engine',
  'document_registry',
  'rule_engine',
  'rule_whitelist',
  'rule_conditional_transfer',
  'distribution_vault',
  'p55_adapter',
] as const;

export type ContractName = (typeof CONTRACTS)[number];

/**
 * The token's deployment variants.
 *
 * `cmtat_token` is a **deployment role** — "the token in this deployment" — and
 * is a key in every saved record under `runs/`. The wasm behind it is a
 * **choice of three**. Keeping the two separate is what makes deploying Light a
 * flag rather than a rename through every stored deployment.
 */
export type TokenVariant = 'light' | 'standard' | 'standard-debt';

export const TOKEN_VARIANTS: TokenVariant[] = ['light', 'standard', 'standard-debt'];

export const TOKEN_WASM: Record<TokenVariant, string> = {
  light: 'cmtat_token_light',
  standard: 'cmtat_token_standard',
  'standard-debt': 'cmtat_token_standard_debt',
};

/**
 * What each variant can be asked to do, so a scenario can skip rather than fail.
 *
 * Derived from the same split as `docs/abi/*.abi`, and deliberately expressed as
 * capabilities rather than as a variant name: a step should say *"this needs a
 * rule engine"*, not *"skip unless standard"*, so adding a fourth variant later
 * touches this table and nothing else.
 */
export interface VariantCapabilities {
  /** `set_rule_engine` exists — the Validation module can be bound. */
  ruleEngine: boolean;
  /** `set_document_registry` and the ERC-1643 forwarding surface exist. */
  documents: boolean;
  /** The debt module (items 33-36) exists. */
  debt: boolean;
  /** `forced_transfer` and the partial-freeze surface exist. */
  erc20Enforcement: boolean;
  /** `information` and the ERC-7551 metadata pointer exist. `terms` is in every variant (D-67). */
  extraInformation: boolean;
}

export const CAPABILITIES: Record<TokenVariant, VariantCapabilities> = {
  light: {
    ruleEngine: false,
    documents: false,
    debt: false,
    erc20Enforcement: false,
    extraInformation: false,
  },
  standard: {
    ruleEngine: true,
    documents: true,
    debt: false,
    erc20Enforcement: true,
    extraInformation: true,
  },
  'standard-debt': {
    ruleEngine: true,
    documents: true,
    debt: true,
    erc20Enforcement: true,
    extraInformation: true,
  },
};

/** The wasm artifact for a deployable, given the chosen token variant. */
export function wasmArtifact(name: ContractName, variant: TokenVariant): string {
  return name === 'cmtat_token' ? TOKEN_WASM[variant] : name;
}

/**
 * Role ids, mirroring `cmtat_types::roles`.
 *
 * Duplicated across the boundary deliberately and narrowly: this is a
 * different language and the values are permanent once deployed
 * (`cmtat-types`' own doc comment says so). Any addition here must match that
 * file — it is the one place in this CLI where a silent drift would be
 * invisible rather than a compile error.
 */
export const ROLES = {
  ADMIN: 1n,
  MINTER: 5n,
  BURNER: 10n,
  PAUSER: 11n,
  ENFORCER: 12n,
  ERC20_ENFORCER: 13n,
  FORCED_TRANSFER: 14n,
  SNAPSHOOTER: 15n,
  DEBT: 16n,
  DOCUMENT: 17n,
  EXTRA_INFORMATION: 18n,
  RULE_ENGINE_MANAGER: 19n,
  RULES_MANAGER: 20n,
  COMPLIANCE_MANAGER: 22n,
  WHITELIST_ADD: 24n,
  WHITELIST_REMOVE: 25n,
  DISTRIBUTION_OPERATOR: 26n,
  DISTRIBUTION_DEPOSITOR: 27n,
  DISTRIBUTION_WITHDRAW: 28n,
  BURNER_FROM: 29n,
  BURNER_SELF: 30n,
} as const;

/**
 * The names the token's built-in access control grants roles by,
 * mirroring `cmtat_types::roles::NAMED`: `grant_role`, `revoke_role` and
 * `has_role` take these `Symbol`s, not the ids above. Permanent from first
 * deployment, like the ids. `has_role` also takes `admin`, for `ADMIN`, and no
 * call that changes an assignment does; no role only a satellite contract
 * checks has a name. A build accepts the
 * subset it checks: Light has no `erc20_enforcer`, `document` or
 * `rule_engine_manager`, and only Standard+Debt has `debt`.
 */
export const ROLE_NAMES = {
  MINTER: 'minter',
  BURNER: 'burner',
  BURNER_FROM: 'burner_from',
  BURNER_SELF: 'burner_self',
  PAUSER: 'pauser',
  ENFORCER: 'enforcer',
  ERC20_ENFORCER: 'erc20_enforcer',
  FORCED_TRANSFER: 'forced_transfer',
  SNAPSHOOTER: 'snapshooter',
  DEBT: 'debt',
  DOCUMENT: 'document',
  EXTRA_INFORMATION: 'extra_information',
  RULE_ENGINE_MANAGER: 'rule_engine_manager',
} as const;

/**
 * Contract error codes this CLI asserts on.
 *
 * Same duplication hazard as {@link ROLES} and the same answer: this is a
 * different language, the values are permanent once deployed, and a
 * drift here is invisible rather than a compile error. **Any change to a Rust
 * `errors.rs` must be mirrored here.**
 *
 * Codes are banded per contract because a Soroban error crosses a contract
 * boundary as a bare number with no contract identity — so a forwarded
 * rejection would otherwise decode against the *caller's* enum. `cmtat-token`
 * holds everything below 10,000 as the hub, with OpenZeppelin's numbers where
 * the meaning matches; each satellite owns a thousands band from 11,000.
 *
 * A renumbering not mirrored here fails the scenario's assertion rather than
 * passing unnoticed, which is the whole reason it names a code rather than
 * accepting any error.
 */
export const ERRORS = {
  /** `cmtat-token` — the caller holds neither the role nor the admin. */
  TOKEN_UNAUTHORISED: 2000,
  /** `cmtat-token` — `burn` by a holder without `burner_self`, `allow_self_burn` off. */
  TOKEN_SELF_BURN_NOT_PERMITTED: 507,
  /** `cmtat-token` — the token is paused. */
  TOKEN_PAUSED: 1000,
  /** `cmtat-token` — the admin was renounced; admin-gated calls fail for good. */
  TOKEN_ADMIN_NOT_SET: 2001,
  /** `cmtat-token` — not a role name this build grants. */
  TOKEN_UNKNOWN_ROLE: 203,
  /** `cmtat-token` — roles are managed by the attached role provider. */
  TOKEN_ROLES_MANAGED_BY_PROVIDER: 204,
  /** `cmtat-token` — a provider cannot be attached while a built-in grant exists. */
  TOKEN_BUILT_IN_ROLES_NOT_EMPTY: 205,
  /** `cmtat-token` — no admin handover offer is open (or none for that account). */
  TOKEN_NO_PENDING_TRANSFER: 2200,
  /** `cmtat-token` — the admin cannot renounce while a handover offer is open. */
  TOKEN_TRANSFER_IN_PROGRESS: 2009,
  /** `cmtat-token` — `admin` is answerable by `has_role` but never granted. */
  TOKEN_ADMIN_NOT_GRANTABLE: 212,
  /** `cmtat-token` — an admin offer's `live_until_ledger` in the past or past the network maximum. */
  TOKEN_INVALID_TRANSFER_LIVE_UNTIL_LEDGER: 2201,
  /** `cmtat-token` — no document registry is attached. */
  TOKEN_DOCUMENT_REGISTRY_NOT_SET: 802,
  /** `distribution-vault` — this holder has already claimed this distribution. */
  VAULT_ALREADY_CLAIMED: 14409,
  /** `distribution-vault` — the holder is excluded from distributions (item 28). */
  VAULT_NOT_ELIGIBLE: 14410,
  /** `distribution-vault` — `distribute_best_effort` failed because the vault itself cannot pay. */
  VAULT_CANNOT_PAY: 14422,
  /**
   * A Stellar Asset Contract's `BalanceDeauthorizedError` — not ours, and not
   * in any band: the asset's issuer has revoked the balance. Reaches a caller
   * through the vault's `claim`, `distribute` and `reclaim` as the SAC's own
   * number.
   */
  SAC_BALANCE_DEAUTHORIZED: 11,
  /** `document-registry` — the all-zero document name. */
  REGISTRY_INVALID_DOCUMENT_NAME: 15201,
} as const;
