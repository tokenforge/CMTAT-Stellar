/**
 * The scenario harness: steps that assert, and a run record that is evidence.
 *
 * # Why a scenario asserts instead of printing
 *
 * A run that only prints what happened pushes the checking onto whoever reads
 * the transcript. So every step states its
 * expectation, `check` compares, and the process exits non-zero if any step
 * fails. The exit code is the result; the prose is commentary.
 *
 * # Why the record is committed
 *
 * Recorded runs are evidence. A run record
 * holds the network, the commit, every contract id and wasm hash, and every
 * step with its transaction hash and verdict — which is what makes "it passed"
 * checkable a year later by someone who was not there.
 */
import * as fs from 'fs';
import * as path from 'path';
import { execSync } from 'child_process';

import { RUNS_DIR } from './config';
import { messageOf } from './rpc';

export interface StepRecord {
  name: string;
  ok: boolean;
  /**
   * Set when the step was **not applicable to this run** — a variant without
   * the surface it exercises — rather than attempted.
   *
   * Deliberately distinct from `ok`. A skipped step must never count as a pass:
   * the whole value of a run record is that "59 of 59" means fifty-nine things
   * were actually asserted, and a variant that quietly reports the full tally
   * while running fewer is the exact defect the variant ABI gate exists to
   * prevent on the contract side.
   */
  skipped?: boolean;
  detail?: string;
  expected?: string;
  actual?: string;
  hash?: string;
  ms: number;
}

export interface RunRecord {
  scenario: string;
  network: string;
  startedAt: string;
  finishedAt?: string;
  commit: string;
  treeClean: boolean;
  actors: Record<string, string>;
  contracts: Record<string, string>;
  wasmHashes: Record<string, string>;
  steps: StepRecord[];
  ok: boolean;
  /** True when `--skip-build` was passed, so the wasm may predate the commit. */
  skippedBuild: boolean;
  /** Which token variant this run deployed. */
  variant?: string;
  /**
   * The fee-bump step's evidence: the fresh code entry, the transaction
   * that extended it, and the fee offered and charged, in stroops.
   */
  feeBumpProbe?: { wasmHash: string; tx?: string; fee?: string; charged?: string };
  /** Set when every step passed but the run cannot be tied to its commit. */
  provisional?: string;
  /**
   * Set whenever the recorded `commit` cannot be trusted to contain the code
   * that ran — so a reader cannot take the hash at face value.
   */
  commitCaveat?: string;
}

export class Run {
  readonly record: RunRecord;
  private failed = 0;

  constructor(scenario: string, network: string, startedAt: string, skippedBuild = false) {
    let commit = 'unknown';
    let treeClean = false;
    try {
      commit = execSync('git rev-parse HEAD', { encoding: 'utf8' }).trim();
      treeClean = execSync('git status --porcelain', { encoding: 'utf8' }).trim() === '';
    } catch {
      /* not a git checkout; the record says so rather than guessing */
    }
    this.record = {
      scenario,
      network,
      startedAt,
      commit,
      treeClean,
      actors: {},
      contracts: {},
      wasmHashes: {},
      steps: [],
      ok: true,
      skippedBuild,
    };
  }

  /**
   * Run one step. `body` returns a verdict; a thrown error is a failed step,
   * not a crashed run — the remaining steps still run, because knowing whether
   * a later stage also broke is most of the diagnostic value.
   */
  async step(
    name: string,
    body: () => Promise<{ ok: boolean; expected?: string; actual?: string; hash?: string; detail?: string }>,
  ): Promise<void> {
    const started = Date.now();
    let rec: StepRecord;
    try {
      const out = await body();
      rec = { name, ms: Date.now() - started, ...out };
    } catch (err) {
      rec = {
        name,
        ok: false,
        ms: Date.now() - started,
        detail: messageOf(err),
      };
    }
    if (!rec.ok) {
      this.failed += 1;
      this.record.ok = false;
    }
    this.record.steps.push(rec);
    const mark = rec.ok ? 'ok  ' : 'FAIL';
    const suffix = rec.ok
      ? rec.detail
        ? `  ${rec.detail}`
        : ''
      : `\n      expected: ${rec.expected ?? '(see detail)'}` +
        `\n      actual:   ${rec.actual ?? rec.detail ?? '(none)'}`;
    console.log(`  ${mark} ${name}${suffix}`);
  }

  /** A step whose whole job is an equality assertion. */
  /**
   * Record that a step was not applicable to this variant.
   *
   * Prints and stores it, so the run record shows what was *not* asserted. It
   * does not count toward the pass tally — see `StepRecord.skipped`.
   */
  skip(name: string, why: string): void {
    this.record.steps.push({ name, ok: true, skipped: true, detail: why, ms: 0 });
    console.log(`  skip ${name}  ${why}`);
  }

  async expect<T>(name: string, expected: T, body: () => Promise<T>): Promise<void> {
    await this.step(name, async () => {
      const actual = await body();
      const e = stringify(expected);
      const a = stringify(actual);
      return { ok: e === a, expected: e, actual: a };
    });
  }

  /**
   * A step that must revert **with a specific contract error code**.
   *
   * `expect` the code, not merely a failure. Accepting any thrown value proves
   * nothing: it passes for a misspelled method, a wrong argument type, a
   * missing account, an HTTP 500 and — worst — a 90-second node timeout, which
   * turns a stalled network into a green run.
   *
   * The concrete case it lets through: change `mint`'s role guard to a role
   * nobody holds, and `a stranger cannot mint` still "passes" while
   * `mint 1000 to alice` fails. The negative test carries no information in
   * either direction.
   */
  async expectRejected(name: string, code: number, body: () => Promise<unknown>): Promise<void> {
    await this.step(name, async () => {
      try {
        await body();
        return { ok: false, expected: `rejected with contract error ${code}`, actual: 'the call succeeded' };
      } catch (err) {
        const msg = messageOf(err);
        // Both shapes the host produces for a contract error.
        const hit =
          msg.includes(`Error(Contract, #${code})`) || msg.includes(`Contract(${code})`);
        return hit
          ? { ok: true, detail: `contract error ${code}` }
          : {
              ok: false,
              expected: `rejected with contract error ${code}`,
              actual: firstLine(msg),
            };
      }
    });
  }

  /**
   * Run `body`, guaranteeing the run record is written even if it throws.
   *
   * Everything between steps — destructuring a deploy result, a helper that
   * submits its own transactions — is outside `step()`'s catch, so without this
   * a throw there would propagate past `finish()` and **no record would be
   * written at all**, discarding every verdict already collected, in precisely
   * the failure cases the record exists to explain.
   */
  async guard(body: () => Promise<void>): Promise<number> {
    try {
      await body();
    } catch (err) {
      this.record.ok = false;
      this.failed += 1;
      this.record.steps.push({
        name: 'scenario aborted outside a step',
        ok: false,
        ms: 0,
        detail: err instanceof Error ? `${messageOf(err)}\n${err.stack ?? ''}` : messageOf(err),
      });
      console.log(`  FAIL scenario aborted: ${messageOf(err)}`);
    }
    return this.finish();
  }

  finish(): number {
    this.record.finishedAt = new Date().toISOString();

    // **A dirty tree is a caveat, not a failure.**
    //
    // A run that verifies uncommitted changes has a dirty tree by definition,
    // and the record names the commit it started from, so a reader can see what
    // it was run against. `ok` stays true; `commitCaveat` says the tree was
    // dirty.
    //
    // What ties a record to code is `wasmHashes`, not `commit`: those are
    // sha256 of the deployed bytecode, so a reader can check them against a
    // build of any commit and get a real answer. `commit` and `treeClean`
    // stay recorded, and the caveat says what they do and do not prove.
    //
    // `--skip-build` is different and does downgrade: there the record cannot
    // vouch for the bytecode at all, because nothing rebuilt it.
    if (this.record.ok && this.record.skippedBuild) {
      this.record.ok = false;
      this.record.provisional = 'the build was skipped (--skip-build)';
      this.record.commitCaveat =
        `The wasm was not rebuilt, so the hashes below may describe an older tree than ` +
        `the source at ${this.record.commit.slice(0, 12)}. Re-run without --skip-build.`;
      console.log(
        `\nPROVISIONAL  every step passed, but the build was skipped, so the deployed ` +
          `bytecode cannot be tied to this source at all.`,
      );
    } else if (this.record.ok && this.record.commit === 'unknown') {
      // Running outside a git checkout, so there is no commit to name.
      //
      // The record is still evidence: `wasmHashes` is what ties it to code, and
      // those are real. What it must not do is carry `ok: true` with no commit
      // and leave a reader to notice: this one cannot be tied to its commit.
      this.record.commitCaveat =
        `No git checkout was present at run time, so no commit could be recorded. The ` +
        `bytecode this run exercised is identified by the wasmHashes below; tie it to ` +
        `source by rebuilding a candidate commit and comparing them.`;
      console.log(
        `\nNOTE  no commit recorded — run from outside a git checkout. The wasmHashes ` +
          `identify the bytecode; see the record's commitCaveat.`,
      );
    } else if (this.record.ok && !this.record.treeClean) {
      this.record.commitCaveat =
        `HEAD at run time was ${this.record.commit.slice(0, 12)} and the working tree was ` +
        `not clean: \`git status --porcelain\` listed changed or untracked files, which may ` +
        `or may not touch source. The bytecode this run exercised is identified by the ` +
        `wasmHashes below, not by that commit; scripts/run-record-status.sh compares them ` +
        `with a build of the tree it runs in.`;
    }

    fs.mkdirSync(RUNS_DIR, { recursive: true });
    const stamp = this.record.startedAt.replace(/[:.]/g, '-');
    // **The variant is part of the filename**, so a Light run cannot be mistaken
    // for the Standard+Debt one at a glance, and three runs started in the same
    // second cannot collide. A record without a variant gets no tag.
    const tag = this.record.variant ? `-${this.record.variant}` : '';
    const file = path.join(
      RUNS_DIR,
      `${this.record.scenario}-${this.record.network}${tag}-${stamp}.json`,
    );
    fs.writeFileSync(file, JSON.stringify(this.record, null, 2) + '\n');

    // Skipped steps are excluded from the tally rather than counted as passes.
    // "56/56" on a variant that ran 56 of a possible 60 is honest; "60/60"
    // would not be, and the whole point of the record is that the number means
    // what it says.
    const skipped = this.record.steps.filter((s) => s.skipped).length;
    const total = this.record.steps.length - skipped;
    const variant = this.record.variant ? ` [${this.record.variant}]` : '';

    console.log(
      `\n${this.record.ok ? 'PASS' : this.record.provisional ? 'PROVISIONAL' : 'FAIL'}  ` +
        `${this.record.scenario} on ${this.record.network}${variant}: ` +
        `${total - this.failed}/${total} steps` +
        (skipped ? `, ${skipped} not applicable to this variant` : ''),
    );
    console.log(`      run record: ${path.relative(process.cwd(), file)}`);
    return this.record.ok ? 0 : 1;
  }
}

function stringify(v: unknown): string {
  if (typeof v === 'bigint') return v.toString();
  if (Array.isArray(v)) return `[${v.map(stringify).join(', ')}]`;
  if (v && typeof v === 'object') {
    return JSON.stringify(v, (_k, x) => (typeof x === 'bigint' ? x.toString() : x));
  }
  return String(v);
}

function firstLine(s: string): string {
  const line = s.split('\n')[0];
  return line.length > 160 ? `${line.slice(0, 157)}...` : line;
}
