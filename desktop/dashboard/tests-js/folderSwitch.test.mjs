// Run from the repository root:  node --test desktop/dashboard/tests-js/*.test.mjs
//
// Which folder and page the window ends on (frontend/src/folderSwitch.js).

import test from 'node:test';
import assert from 'node:assert/strict';
import { folderSwitcher } from '../frontend/src/folderSwitch.js';

const windowOn = (folder, surface = 'recent') => {
  const w = { folder, surface, told: folder, waits: [], failures: [], stayed: 0, asks: 0 };
  w.go = (page) => { w.surface = page; w.asks += 1; };
  w.press = folderSwitcher({
    onScreen: () => w.folder,
    surface: () => w.surface,
    asks: () => w.asks,
    chosen: () => {},
    read: (uuid) => { w.told = uuid; return new Promise((ok, no) => w.waits.push({ ok: () => ok(uuid), no })); },
    show: (uuid, page) => { w.folder = uuid; w.surface = page; },
    stay: () => { w.stayed += 1; w.go('recent'); },
    failed: (e) => w.failures.push(e),
  });
  return w;
};

test('a folder pressed is shown, on its list, from any page', async () => {
  const w = windowOn('A', 'settings');
  const p = w.press('B');
  w.waits[0].ok();
  await p;
  assert.deepEqual([w.folder, w.surface], ['B', 'recent']);
});

test('the folder on screen is read again only when another is on its way', async () => {
  const w = windowOn('A', 'settings');
  await w.press('A');
  assert.deepEqual([w.stayed, w.waits.length, w.surface], [1, 0, 'recent']);

  const b = w.press('B');
  const a = w.press('A');
  assert.equal(w.told, 'A', 'the program is told of A again');
  w.waits[0].ok();
  w.waits[1].ok();
  await Promise.all([a, b]);
  assert.equal(w.folder, 'A');
  await w.press('A');
  assert.equal(w.stayed, 2, 'and nothing is on its way any more');
});

test('of two folders pressed, the last is shown whichever is read first', async () => {
  const w = windowOn('A');
  const b = w.press('B');
  const c = w.press('C');
  w.waits[1].ok();
  await c;
  w.waits[0].ok();
  await b;
  assert.equal(w.folder, 'C');
});

test('a page asked for while a folder was on its way stays', async () => {
  const w = windowOn('A');
  const b = w.press('B');
  w.go('settings');
  w.waits[0].ok();
  await b;
  assert.deepEqual([w.folder, w.surface], ['B', 'settings']);
});

test('a failure is told only of the folder still wanted, and ends the wait', async () => {
  const w = windowOn('A');
  const b = w.press('B');
  const c = w.press('C');
  w.waits[0].no(new Error('gone'));
  await b;
  assert.equal(w.failures.length, 0);
  w.waits[1].no(new Error('gone too'));
  await c;
  assert.equal(w.failures.length, 1);
  await w.press('A');
  assert.equal(w.stayed, 1);
});

test('the page the folder was pressed on, asked for again, stays too', async () => {
  const w = windowOn('A', 'settings');
  const b = w.press('B');
  w.go('settings');
  w.waits[0].ok();
  await b;
  assert.deepEqual([w.folder, w.surface], ['B', 'settings']);
});
