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
  assert.ok(said.includes(String(before.getDate())), said);
  assert.match(timeUnder('2019-03-04 12:00:00', dayKey(at(noon))), /2019/, 'the year, where it is another');
  assert.equal(timeUnder('not a time', dayKey(at(noon))), '');
});
