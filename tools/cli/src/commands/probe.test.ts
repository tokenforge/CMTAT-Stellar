// Unit tests for the probe's reading of an entry's state.
//
// # Why these exist, given the probe is throwaway
//
// The probe's *whole* point is the state it reaches in a week. Everything
// exercised on the day it is deployed is the `warm` branch; the `expired` and
// evicted branches — the ones the experiment is for — cannot be reached on
// testnet before then, and a defect in them would only show a week later.
//
// So the states are constructed here instead of waited for. The same argument
// `holder.test.ts` makes about the ambiguous-cursor case, applied to time.
//
// Run with `npm test`.

import assert from 'node:assert/strict';
import test from 'node:test';

import { EntryState } from '../ledger';
import { fmt, observe } from './probe';

const NOW = 4_310_129;

test('a fresh entry is warm, and its headroom is reported in days', () => {
  // A freshly written entry: liveUntil = now + min_persistent_ttl.
  const o = observe({ present: true, liveUntilLedgerSeq: NOW + 120_960 }, NOW);
  assert.equal(o.verdict, 'warm');
  assert.equal(o.headroomLedgers, 120_960);
  assert.equal(o.headroomDays, 7);
  assert.match(fmt('data', o), /7\.00 days left {2}\[warm\]/);
});

// The state the probe is deployed to reach: past its TTL but **still
// present**, because TTL expiry and eviction are different events.
// `classifyKey` is the single rule that reads this state, so `refresh` does
// not report success over such keys.
test('past its TTL but not yet evicted reads present AND expired', () => {
  const o = observe({ present: true, liveUntilLedgerSeq: NOW - 1 }, NOW);
  assert.equal(o.present, true, 'the eviction scan has not reached it');
  assert.equal(o.verdict, 'expired');
  assert.match(fmt('data', o), /EXPIRED {2}\[expired\]/);
});

// The boundary, spelled out because `<=` versus `<` here decides whether the
// last live ledger is reported as dead.
test('liveUntil exactly equal to the current ledger is already expired', () => {
  assert.equal(observe({ present: true, liveUntilLedgerSeq: NOW }, NOW).verdict, 'expired');
  assert.equal(observe({ present: true, liveUntilLedgerSeq: NOW + 1 }, NOW).verdict, 'warm');
});

// The far end: the eviction scan has removed it. `starting_eviction_scan_level`
// is 7 on testnet, so this is the state that takes longest to reach.
test('an evicted entry reads absent, and says so rather than reporting zero days', () => {
  const o = observe({ present: false }, NOW);
  assert.equal(o.verdict, 'expired');
  assert.equal(o.headroomLedgers, undefined, 'no headroom, not zero headroom');
  assert.equal(o.headroomDays, undefined);
  assert.match(fmt('data', o), /ABSENT — evicted, or never written/);
});

// `present: true` with no TTL is a real RPC shape, and it must not be read as
// expired: `classifyKey` calls it `unknownTtl` precisely so a missing field
// does not raise a false alarm on a healthy entry.
test('present with no reported TTL is unknownTtl, not expired', () => {
  const o = observe({ present: true }, NOW);
  assert.equal(o.verdict, 'unknownTtl');
  assert.equal(o.headroomLedgers, undefined);
});

// The probe reports what *is* and never an opinion about when to act — it
// passes threshold 0 to `classifyKey` for that reason. An entry one ledger from
// death is still `warm` here, and that is deliberate: `stale` is `refresh`'s
// judgement, made against `refresh`'s threshold, and a probe that borrowed it
// would report a policy where an observation belongs.
test('the probe never reports stale, however little headroom is left', () => {
  const states: EntryState[] = [
    { present: true, liveUntilLedgerSeq: NOW + 1 },
    { present: true, liveUntilLedgerSeq: NOW + 100 },
    { present: true, liveUntilLedgerSeq: NOW + 120_959 },
  ];
  for (const s of states) assert.equal(observe(s, NOW).verdict, 'warm');
});
