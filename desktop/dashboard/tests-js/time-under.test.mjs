// A memory's time in the list: the clock alone under its own day, and its date under another.
import test from 'node:test';
import assert from 'node:assert/strict';
import { dayKey, timeShort, timeUnder } from '../frontend/src/stream-ui.js';

const at = (d) => d.toISOString().slice(0, 19).replace('T', ' ');

test('a memory under another day than its own says which day it is from', () => {
  const now = new Date();
  const noon = new Date(now.getFullYear(), now.getMonth(), now.getDate(), 12);
  const before = new Date(noon.getTime() - 86400000);
  assert.equal(timeUnder(at(noon), dayKey(at(noon))), timeShort(at(noon)));
  const said = timeUnder(at(before), dayKey(at(noon)));
  assert.ok(said.endsWith(`, ${timeShort(at(before))}`), said);
  // In the words and digits of whoever runs this.
  const part = (d, of) => d.toLocaleDateString(undefined, of).match(/\p{N}+/u)[0];
  assert.ok(said.includes(part(before, { day: 'numeric' })), said);
  const old = new Date(now.getFullYear() - 7, 2, 4, 12);
  assert.ok(timeUnder(at(old), dayKey(at(noon))).includes(part(old, { year: 'numeric' })), 'the year, where it is another');
  assert.equal(timeUnder('not a time', dayKey(at(noon))), '');
});
