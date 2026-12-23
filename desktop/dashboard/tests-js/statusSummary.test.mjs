// Run from the repository root:  node --test desktop/dashboard/tests-js/*.test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import { ofFolders, ofServers, statusSummary } from '../frontend/src/statusSummary.js';

test('all is well only when nothing needs a look', () => {
  assert.deepEqual(statusSummary([false, null, undefined, 0, '']), { state: 'ok', head: 'Nothing needs your attention', says: [] });
});
test('what needs a look is named, and the worst of it colours the line', () => {
  const warn = { state: 'warn', says: 'a' }, bad = { state: 'bad', says: 'b' };
  assert.deepEqual(statusSummary([warn]), { state: 'warn', head: 'One thing needs your attention', says: ['a'] });
  assert.deepEqual(statusSummary([warn, false, bad]), { state: 'bad', head: 'Two things need your attention', says: ['a', 'b'] });
  assert.equal(statusSummary(Array(7).fill(warn)).head, '7 things need your attention');
});
test('folders the window refuses or can\'t reach are named', () => {
  assert.equal(statusSummary(ofFolders({ blocked: 0, unavailable: 0 })).state, 'ok');
  assert.equal(statusSummary(ofFolders(null)).state, 'ok');
  assert.deepEqual(statusSummary(ofFolders({ blocked: 1, unavailable: 2 })).says, ['One folder is not shown: a copy of one that is here.', '2 folders are out of reach just now.']);
});

test('AI apps still running the Geniuz from before the last update are said, and nothing else is', () => {
  assert.deepEqual(ofServers({ running: 0, older: 0, unsure: 0 }), { need: null, row: null });
  assert.equal(ofServers(null).row.says, '\u2014', 'what could not be read is not passed over');
  assert.deepEqual(ofServers({ running: 3, older: 0, unsure: 0 }), { need: null, row: { state: 'ok', says: '3, all running the installed Geniuz' } });
  assert.equal(ofServers({ running: 1, older: 0 }).row.says, 'One, running the installed Geniuz');
  const some = ofServers({ running: 8, older: 2, unsure: 0 });
  assert.equal(some.row.says, '2 of 8 are running the older Geniuz');
  assert.equal(statusSummary([some.need]).head, 'One thing needs your attention');
  assert.match(some.need.says, /^One or more AI apps .* are still using .*Quit each and open it again/);
  assert.match(ofServers({ running: 3, older: 1, unsure: 0 }).need.says, /^An AI app .* is still using .*Quit it and open it again/);
  const maybe = ofServers({ running: 1, older: 0, unsure: 1 });
  assert.equal(maybe.row.state, 'warn', 'no tick while one could not be told');
  assert.equal(maybe.row.says, '1 of 2 may be running the older Geniuz');
  assert.match(maybe.need.says, / may be still using /);
  assert.equal(ofServers({ running: 2, older: 1, unsure: 1 }).row.says, '1 of 3 is running the older Geniuz, 1 more may be');
  assert.equal(ofServers({ running: 1, older: 1, unsure: 0 }).row.says, 'One, running the older Geniuz');
  assert.equal(ofServers({ running: 2, older: 2, unsure: 0 }).row.says, '2, all running the older Geniuz');
  assert.equal(ofServers({ running: 0, older: 0, unsure: 1 }).row.says, 'One, which may be running the older Geniuz');
});

test('a folder that is here and cannot be opened is said, as something wrong', () => {
  const { state, says } = statusSummary(ofFolders({ blocked: 0, unavailable: 0, unusable: 1 }));
  assert.equal(state, 'bad');
  assert.match(says[0], /^One folder is here and can\u2019t be opened/);
});

test('a geniuz command older than the window is said, with what helps', () => {
  const none = ofServers({ running: 0, older: 0, unsure: 0, command: '5.3.0' });
  assert.match(none.need.says, /command is 5\.3\.0, older than this window.*install script/);
  assert.equal(none.row, null, 'no app is running it now');
  const one = ofServers({ running: 1, older: 0, unsure: 0, command: '5.3.0' });
  assert.deepEqual(one.row, { state: 'warn', says: 'One, running Geniuz 5.3.0 or older' });
  assert.equal(ofServers({ running: 1, older: 0, unsure: 0, command: null }).need, null);
});

test('on a Mac, the way to end an app that stays in the background is said, in the Dock\u2019s words', () => {
  const old = { running: 2, older: 1, unsure: 0 };
  assert.match(ofServers(old, true).need.says, /Control-click it and choose Stop Running in Background first\.$/);
  assert.doesNotMatch(ofServers(old).need.says, /Dock/);
});
