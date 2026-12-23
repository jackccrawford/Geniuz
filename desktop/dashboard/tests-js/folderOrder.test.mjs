// Run from the repository root:  node --test desktop/dashboard/tests-js/*.test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import { CHOICES, ORDERS, orderFrom, pressed } from '../frontend/src/folderOrder.js';

const F = [
  { name: 'Finn 10', memories: 3, last_written: '2026-12-20 08:00:00' },
  { name: 'finn 2', memories: 9, last_written: '2026-12-22 08:00:00', pinned: true },
  { name: 'Empty', memories: 0, last_written: null },
  { name: 'Aurora', memories: 3, last_written: '2026-12-21 08:00:00' },
];
const names = (k) => [...F].sort(ORDERS[k].by).map((f) => f.name);

test('each order, and a pin holds nothing on top', () => {
  assert.deepEqual(names('recent'), ['finn 2', 'Aurora', 'Finn 10', 'Empty']);
  assert.deepEqual(names('oldest'), ['Finn 10', 'Aurora', 'finn 2', 'Empty'], 'an empty folder is last both ways');
  assert.deepEqual(names('az'), ['Aurora', 'Empty', 'finn 2', 'Finn 10']);
  assert.deepEqual(names('za'), ['Finn 10', 'finn 2', 'Empty', 'Aurora']);
  assert.deepEqual(names('most'), ['finn 2', 'Aurora', 'Finn 10', 'Empty']);
  assert.deepEqual(names('fewest'), ['Empty', 'Aurora', 'Finn 10', 'finn 2']);
});
test('pressed once an order is taken, pressed again it is turned round', () => {
  for (const c of CHOICES) {
    assert.equal(pressed(c, ORDERS[c].turned), c);
    assert.equal(pressed(c, c), ORDERS[c].turned);
    for (const other of CHOICES) if (other !== c) assert.equal(pressed(c, ORDERS[other].turned), c);
  }
});
test('an order chosen before is kept; nothing chosen, or nonsense, is the newest first', () => {
  assert.deepEqual(['za', null, '', 'constructor', 'size'].map(orderFrom), ['za', 'recent', 'recent', 'recent', 'recent']);
});

test('names that differ by an accent or a capital turn round with the rest', () => {
  const names = (order) => ['\u00e9', 'e', 'E', 'd'].map((name) => ({ name, memories: 0 })).sort(ORDERS[order].by).map((f) => f.name);
  assert.deepEqual(names('za'), names('az').reverse());
  assert.equal(names('az')[0], 'd');
});
