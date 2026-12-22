/**
 * Keypairs for a run.
 *
 * **Throwaway by design.** Every account this CLI uses is generated per run and
 * funded from friendbot; nothing here ever touches an operator's own key. That
 * is not only hygiene — it is what makes the scenarios repeatable: a run that
 * depends on a pre-existing funded account fails when testnet resets, for a
 * reason unrelated to the code under test.
 *
 * **No secret material is written anywhere.** [`actorNames`] records public keys
 * only, and nothing else in this CLI serialises a seed.
 *
 * If a run ever needs to be reproduced from its keys, writing them is a change to
 * argue for, not a default.
 */
import { Keypair } from '@stellar/stellar-sdk';

import { sawLedger } from './rpc';

import { NetworkConfig } from './config';

export interface Actors {
  /** Deploys the contracts and owns them. The issuer, in CMTAT terms. */
  issuer: Keypair;
  alice: Keypair;
  bob: Keypair;
  /** Holds no role — every access-control assertion needs one of these. */
  stranger: Keypair;
  /**
   * Issues the settlement asset the distribution pays in.
   *
   * **Deliberately not the CMTAT issuer.** A classic asset's issuer cannot
   * hold its own asset — the SAC rejects it with "operation invalid on
   * issuer" — so a single-account setup cannot fund a distribution at all.
   * Two issuers is also the realistic shape: an equity issuer pays a dividend
   * in someone else's stablecoin.
   */
  settlementIssuer: Keypair;
}

export async function fund(network: NetworkConfig, kp: Keypair): Promise<void> {
  if (!network.friendbotUrl) throw new Error(`no friendbot configured for ${network.name}`);
  const url = `${network.friendbotUrl}?addr=${encodeURIComponent(kp.publicKey())}`;
  const res = await fetch(url);
  if (res.ok) {
    // Friendbot answers with the funding transaction; later reads must not come
    // from before its ledger, or the account reads as not found (`rpc.ts`).
    const body = (await res.json().catch(() => undefined)) as { ledger?: number } | undefined;
    sawLedger(body?.ledger);
    return;
  }
  const body = await res.text();
  // Already-funded is not an error: a re-run against a still-live account is
  // the normal case on a local network.
  if (!body.includes('op_already_exists') && !body.includes('already funded')) {
    throw new Error(`friendbot refused ${kp.publicKey()}: ${res.status} ${body.slice(0, 200)}`);
  }
}

export async function makeActors(network: NetworkConfig): Promise<Actors> {
  const actors: Actors = {
    issuer: Keypair.random(),
    alice: Keypair.random(),
    bob: Keypair.random(),
    stranger: Keypair.random(),
    settlementIssuer: Keypair.random(),
  };
  // Sequentially rather than in parallel: friendbot rate-limits, and a run
  // that fails at account creation is the least informative failure there is.
  for (const kp of Object.values(actors)) await fund(network, kp);
  return actors;
}

export function actorNames(actors: Actors): Record<string, string> {
  return Object.fromEntries(
    Object.entries(actors).map(([name, kp]) => [name, (kp as Keypair).publicKey()]),
  );
}

/**
 * The signer for a maintenance command (`refresh`, `restore`).
 *
 * Unlike the scenario actors above, these commands act on a **real deployed
 * token**, so the key cannot be a throwaway — it has to be an account someone
 * has funded. Sourced from `--secret` or `$CMTAT_SECRET_KEY`, never from a file
 * this repo writes.
 *
 * The two commands need funds but no privilege. `ExtendFootprintTTLOp` and
 * `RestoreFootprintOp` name ledger entries directly and never enter contract
 * logic, so they carry no authorisation check at all — **anyone may refresh or
 * restore anyone's entries, and pays for doing so.** That is what makes the
 * two-sided fee policy for snapshot data possible: an issuer pre-restores in bulk ahead of a
 * distribution, and a holder self-serves for one balance, without either
 * needing a role.
 */
export function signerFrom(secret?: string): Keypair {
  const seed = secret ?? process.env.CMTAT_SECRET_KEY;
  if (!seed) {
    throw new Error(
      'no signing key: set CMTAT_SECRET_KEY, or off mainnet pass --secret <seed>. ' +
        'The account only needs funds — refresh and restore require no role.',
    );
  }
  try {
    return Keypair.fromSecret(seed.trim());
  } catch {
    throw new Error('the signing key is not a valid Stellar secret seed (S...)');
  }
}
