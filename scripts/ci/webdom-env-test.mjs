#!/usr/bin/env node
// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0
// The shipped shim's environment reader: a launch theme reads under the name every other
// target uses, so a pref it overrides can tell that the launch set one.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import vm from 'node:vm';
import test from 'node:test';
const source = fs.readFileSync(new URL('../../crates/day-cli/resources/web/shim.js', import.meta.url), 'utf8');
function read(url, key) {
  const context = vm.createContext({
    TextEncoder, TextDecoder, Blob, URLSearchParams, location: new URL(url),
    document: {addEventListener() {}}, ResizeObserver: class {},
  });
  vm.runInContext(source.replace('export async function start', 'async function start') + `
    wasm = {memory: {buffer: new ArrayBuffer(65536)}};
    globalThis.read = (key) => {
      const bytes = utf8enc.encode(key); mem().set(bytes, 0);
      const length = env.day_dom_env(0, bytes.length, 1024, 512);
      return new TextDecoder().decode(mem().slice(1024, 1024 + length));
    };
  `, context);
  return context.read(key);
}
test('a launch theme reads as DAY_THEME', () => {
  assert.equal(read('https://fixture.invalid/?theme=dark', 'DAY_THEME'), 'dark');
  assert.equal(read('https://fixture.invalid/?theme=light', 'DAY_THEME'), 'light');
  assert.equal(read('https://fixture.invalid/', 'DAY_THEME'), '');
});
test('another launch variable reads from the query parameter of its own name', () => {
  assert.equal(read('https://fixture.invalid/?DAY_FIXTURE=on', 'DAY_FIXTURE'), 'on');
  assert.equal(read('https://fixture.invalid/', 'DAY_FIXTURE'), '');
});
