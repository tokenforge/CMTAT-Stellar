// Unit test for `withCustomSection`: the appended section is well-formed and
// changes nothing but the module's custom sections.
import assert from 'node:assert/strict';
import * as fs from 'fs';
import { test } from 'node:test';

import { wasmPath, withCustomSection } from './deploy';

// The tsconfig carries no DOM or WebAssembly typings; node provides the global.
// eslint-disable-next-line @typescript-eslint/no-explicit-any
const WebAssembly = (globalThis as any).WebAssembly;

test('an appended custom section leaves a valid module that carries it', () => {
  // The smallest valid module, so the test does not depend on a build.
  const empty = Buffer.from([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]);
  const payload = Buffer.alloc(200, 9); // over 127 bytes: a two-byte LEB128 size
  const out = withCustomSection(empty, 'cmtat_fee_bump_probe', payload);
  const mod = new WebAssembly.Module(out);
  const got = WebAssembly.Module.customSections(mod, 'cmtat_fee_bump_probe');
  assert.equal(got.length, 1);
  assert.deepEqual(Buffer.from(got[0]), payload);
});

test('on the built vault, the exports are unchanged', { skip: !fs.existsSync(wasmPath('distribution_vault', 'standard-debt')) }, () => {
  const wasm = fs.readFileSync(wasmPath('distribution_vault', 'standard-debt'));
  const before = WebAssembly.Module.exports(new WebAssembly.Module(wasm));
  const after = WebAssembly.Module.exports(new WebAssembly.Module(withCustomSection(wasm, 'x', Buffer.from('y'))));
  assert.deepEqual(after, before);
});
