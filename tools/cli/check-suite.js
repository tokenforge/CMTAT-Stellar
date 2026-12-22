#!/usr/bin/env node
// Does `npm test` actually run every test file in this tree?
//
// `npm test` runs under `sh`, where `**` is not recursive — it is just `*`. So
// an unquoted `src/**/*.test.ts` expands to whatever `src/*/*.test.ts` matches,
// and node never sees the other test files: they stop running and the suite
// stays green. This script fails unless the test glob is quoted, so node
// expands it, and every `.test.ts` file sits under `src/`, where it reaches.
//
// It is a `pretest` script, not a test: with the glob broken, a guard test
// file would be one of the files that stops running, so it would be excluded
// by the very failure it detects. `pretest` runs on the npm lifecycle, so no
// glob can exclude it.
//
// `node --test` with no pattern finds only the top-level files here — its
// default discovery does not reach nested `.ts` — so leaving discovery to node
// is not an alternative.

const fs = require('fs');
const path = require('path');

const ROOT = __dirname;
let bad = 0;
const fail = (msg) => { console.error(`check-suite: ${msg}`); bad += 1; };

// The glob being *quoted* is only half of it: node has to be a version that
// expands globs for `--test` at all, and that is node 22. On node 20 the
// pattern matches nothing and the run still exits 0 — the same silent-green
// failure this file checks for, reached by a different route, and one
// that CI would wave through on whatever node its runner image happens to
// carry.
//
// Asserted here rather than left to `engines`, which npm only enforces under
// `engine-strict`, and which nothing checks when the suite is invoked directly.
const MIN_NODE_MAJOR = 22;
const nodeMajor = Number(process.versions.node.split('.')[0]);
if (nodeMajor < MIN_NODE_MAJOR) {
  fail(
    `node ${process.versions.node} does not expand the --test glob; ` +
    `the suite would report success having run nothing. Need node >= ${MIN_NODE_MAJOR}.`,
  );
}

function walk(dir, found = []) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    if (e.name === 'node_modules' || e.name === 'dist') continue;
    const full = path.join(dir, e.name);
    if (e.isDirectory()) walk(full, found);
    else if (e.name.endsWith('.test.ts')) found.push(path.relative(ROOT, full));
  }
  return found;
}

const script = JSON.parse(fs.readFileSync(path.join(ROOT, 'package.json'), 'utf8')).scripts.test;

// Quoted, so node expands the glob rather than sh.
if (!/--test\s+(['"])\.?\/?src\/\*\*\/\*\.test\.ts\1/.test(script)) {
  fail(`the test glob must be quoted so node expands it, not sh.\n  got: ${script}`);
}

const onDisk = walk(ROOT).sort();
if (onDisk.length === 0) fail('found no test files at all — this walk is broken');

const outside = onDisk.filter((f) => !f.startsWith(`src${path.sep}`));
if (outside.length) {
  fail(`these test files are outside src/ and will never run: ${outside.join(', ')}`);
}

if (bad) process.exit(1);
console.log(`check-suite: ok — ${onDisk.length} test file(s), all reachable by the test glob`);
