// Run from the repository root:  node --test desktop/dashboard/tests-js/*.test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import { foldersWithNew, windowLook, writeSeen } from '../frontend/src/whatsNew.js';

const F = [
  { uuid: 'a', memories: 5, last_written: '2026-12-22 09:00:00' },
  { uuid: 'b', memories: 2, last_written: '2026-12-20 09:00:00' },
  { uuid: 'c', memories: 0, last_written: null },
];
test('a folder is marked when it holds something kept since the last look', () => {
  assert.deepEqual([...foldersWithNew(F, '2026-12-21 00:00:00')], ['a']);
  assert.deepEqual([...foldersWithNew(F, '2026-12-22 09:00:00')], [], 'the newest shown is not new');
  assert.equal(foldersWithNew(F, null).size, 0, 'a first look marks nothing');
});
test('a folder that has been shown is not marked, until it gets something more', () => {
  const opened = new Map([['a', '2026-12-22 09:00:00']]);
  assert.equal(foldersWithNew(F, '2026-12-21 00:00:00', opened).size, 0);
  assert.equal(foldersWithNew([{ ...F[0], last_written: '2026-12-22 09:00:01' }], '2026-12-21 00:00:00', opened).size, 1);
});

const storage = () => { const m = new Map(); return { getItem: (k) => m.get(k) ?? null, setItem: (k, v) => m.set(k, String(v)), removeItem: (k) => m.delete(k) }; };
test('the page loaded again is the same look, once, and only if Lately is the first page', () => {
  globalThis.localStorage = storage();
  writeSeen('2026-12-22 08:00:00');
  const session = storage();
  const first = windowLook(session);
  assert.equal(first.since, '2026-12-22 08:00:00');
  assert.equal(first.resume(), null, 'a new window has no look to go on with');
  first.lookedAt('2026-12-20 00:00:00', 'then');
  first.show('a', '2026-12-22 09:00:00');
  first.show('a', '2026-12-21 09:00:00');
  const again = windowLook(session);
  assert.equal(foldersWithNew(F, again.since, again.opened).has('a'), false, 'a folder shown stays shown');
  assert.equal(foldersWithNew(F, again.since, again.opened).has('b'), true, 'one not shown keeps its dot');
  assert.deepEqual(again.resume(), { seen: '2026-12-20 00:00:00', looked: 'then' });
  assert.equal(again.resume(), null);
  const other = windowLook(session);
  other.moveOn();
  assert.equal(other.resume(), null);
  session.setItem('geniuz.look', '{"since":4}');
  assert.equal(windowLook(session).since, '2026-12-22 08:00:00', 'what makes no sense is not followed');
});

test('a look kept in a shape it never had does not stop the window from opening', () => {
  const session = { getItem: () => JSON.stringify({ since: '2026-12-01 00:00:00', looked: null, opened: [null, 3, ['a'], ['b', '2026-12-02 00:00:00']] }), setItem() {} };
  assert.deepEqual([...windowLook(session).opened], [['b', '2026-12-02 00:00:00']]);
});
