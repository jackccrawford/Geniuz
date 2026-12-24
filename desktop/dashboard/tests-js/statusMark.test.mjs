// Run from the repository root:  node --test desktop/dashboard/tests-js/*.test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import { askWhen, lookAtStatus, lookNowAndThen, onWhatNeeds, sayWhatNeeds, statusWords, FIRST_LOOK, APART, NOW_AND_THEN, WHILE_MARKED } from '../frontend/src/statusMark.js';
import { waiting, whatNeeds, statusSummary } from '../frontend/src/statusSummary.js';

const settle = async () => { for (let i = 0; i < 6; i += 1) await Promise.resolve(); };
const begin = (t, answers) => {
  t.mock.timers.enable({ apis: ['setTimeout', 'setInterval', 'Date'] });
  const seen = { looks: 0, said: [], may: true };
  const { ask } = lookNowAndThen({ look: async () => { seen.looks += 1; const a = answers.length > 1 ? answers.shift() : answers[0]; if (a === 'fails') throw new Error('no'); return a; }, say: (n) => seen.said.push(n), may: () => seen.may });
  const pass = async (ms) => { t.mock.timers.tick(ms); await settle(); };
  return { seen, ask, pass };
};

test('one look a moment after the window opens, and few after that', async (t) => {
  const { seen, pass } = begin(t, [false]);
  await pass(FIRST_LOOK - 1);
  assert.equal(seen.looks, 0);
  await pass(1);
  assert.deepEqual([seen.looks, seen.said], [1, [false]]);
  for (let i = 0; i < 60; i += 1) await pass(60_000);
  assert.ok(seen.looks <= 1 + 60 * 60_000 / NOW_AND_THEN, `${seen.looks} in an hour`);
});

test('asked for again and again it looks once, and the last asking is not lost', async (t) => {
  const { seen, ask, pass } = begin(t, [true, false]);
  await pass(FIRST_LOOK);
  for (let i = 0; i < 20; i += 1) { ask(); await pass(100); }
  assert.equal(seen.looks, 1);
  await pass(APART);
  assert.deepEqual([seen.looks, seen.said], [2, [true, false]], 'put right meanwhile, and seen');
});

test('what couldn\u2019t be told changes nothing, and nothing is asked while the window is hidden', async (t) => {
  const { seen, ask, pass } = begin(t, [true, null, 'fails', false]);
  await pass(FIRST_LOOK);
  for (let i = 0; i < 2; i += 1) { ask(); await pass(APART); }
  assert.deepEqual([seen.looks, seen.said], [3, [true]]);
  seen.may = false;
  ask(); await pass(APART);
  assert.equal(seen.looks, 3);
  seen.may = true;
  ask(); await pass(APART);
  assert.deepEqual(seen.said, [true, false]);
});

test('a mark is looked at again sooner, so that it doesn\u2019t outlast what it stands for', async (t) => {
  const { seen, pass } = begin(t, [true, true, false]);
  await pass(FIRST_LOOK);
  await pass(WHILE_MARKED); await pass(WHILE_MARKED);
  assert.deepEqual(seen.said, [true, true, false]);
  for (let i = 0; i < 4; i += 1) await pass(WHILE_MARKED);
  assert.equal(seen.looks, 3, 'and no oftener than before once it is gone');
});

test('two looks are never under way at once, and one whose answer comes too late isn\u2019t said', async (t) => {
  t.mock.timers.enable({ apis: ['setTimeout', 'Date'] });
  const open = [];
  const said = [];
  let may = true;
  const { ask } = lookNowAndThen({ look: () => new Promise((ok) => open.push(ok)), say: (n) => said.push(n), may: () => may });
  t.mock.timers.tick(FIRST_LOOK); await settle();
  for (let i = 0; i < 5; i += 1) { ask(); t.mock.timers.tick(APART); await settle(); }
  assert.equal(open.length, 1, 'the first has not answered yet');
  // Status has been opened meanwhile, and says it itself.
  may = false; open[0](true); await settle();
  assert.deepEqual(said, []);
  may = true; ask(); t.mock.timers.tick(APART); await settle();
  assert.equal(open.length, 2);
  open[1](true); await settle();
  assert.deepEqual(said, [true]);
});

test('a clock set back stops nothing', async (t) => {
  t.mock.timers.enable({ apis: ['setTimeout', 'Date'], now: 1_800_000_000_000 });
  let looks = 0;
  const { ask } = lookNowAndThen({ look: async () => { looks += 1; return false; }, say: () => {} });
  t.mock.timers.tick(FIRST_LOOK); await settle();
  assert.equal(looks, 1);
  t.mock.timers.setTime(1_800_000_000_000 - 3 * 3600_000);
  ask(); t.mock.timers.tick(APART); await settle();
  assert.equal(looks, 2, 'asked for: looked at no later than ever');
  t.mock.timers.tick(NOW_AND_THEN); await settle();
  assert.equal(looks, 3, 'and now and then as before');
});

test('a look is asked for on coming to the front, for another folder, on leaving Status, and for a newer Geniuz', () => {
  const [win, doc] = [new EventTarget(), new EventTarget()];
  let tell;
  let asked = 0;
  const at = (uuid, currentSurface) => ({ currentSurface, folders: { folders: [{ uuid: 'a', current: uuid === 'a' }, { uuid: 'b', current: uuid === 'b' }] } });
  askWhen(() => { asked += 1; }, { win, doc, subscribe: (f) => { tell = f; }, state: () => at('a', 'lately') });
  const after = (what) => { const was = asked; what(); return asked - was; };
  assert.equal(after(() => win.dispatchEvent(new Event('focus'))), 1);
  assert.equal(after(() => doc.dispatchEvent(new Event('geniuz:outdated'))), 1);
  assert.equal(after(() => tell(at('a', 'recent'))), 0, 'another page');
  assert.equal(after(() => tell(at('b', 'recent'))), 1, 'another folder');
  assert.equal(after(() => tell(at('b', 'status'))), 0, 'Status looks for itself');
  assert.equal(after(() => tell(at('b', 'status'))), 0);
  assert.equal(after(() => tell(at('b', 'lately'))), 1, 'Status left');
});

test('what the page says reaches the mark, in words too, until the mark is gone', () => {
  const doc = new EventTarget();
  const shown = [];
  let there = true;
  onWhatNeeds((needs) => shown.push(needs), () => there, doc);
  sayWhatNeeds(true, doc); sayWhatNeeds(false, doc);
  there = false;
  sayWhatNeeds(true, doc);
  assert.deepEqual(shown, [true, false]);
  assert.match(statusWords(true).label, /^Status, something needs your attention$/);
  assert.equal(statusWords(false).label, 'Status');
});

const well = { memory_count: 4, embedding_count: 4, indexed_pct: 100, embedding_model: 'm', data_dir: '/a', claude_desktop_configured: true, claude_desktop_has_geniuz: true, claude_desktop_home: null };
const late = { apps: [{ name: 'Claude Desktop', open: 1, older: 1, unsure: 0, older_in: [] }] };
test('the mark and the page go by the same list', () => {
  const says = (read) => statusSummary(whatNeeds({ status: well, servers: { apps: [] }, list: { folders: [{ name: 'Garden', current: true }] }, ...read }).needs).says;
  assert.deepEqual(says({}), []);
  assert.match(says({ servers: late })[0], /^Claude Desktop is still using the older Geniuz/);
  assert.deepEqual(says({ update: { version: '9.0.0' } }), ['Geniuz 9.0.0 is available.']);
  assert.deepEqual(says({ update: { version: '9.0.0' }, stale: 'Installed again.' }), ['Installed again.']);
  assert.deepEqual(says({ status: { ...well, embedding_count: 3, indexed_pct: 75 } }), ['1 memory in Garden can\'t be found by meaning yet, only by words.']);
  assert.deepEqual(says({ status: { ...well, claude_desktop_home: '/b' } }), ['Claude Desktop is given another data location than the one this window shows.']);
  assert.deepEqual(says({ status: { ...well, claude_desktop_has_geniuz: false } }), ['Claude Desktop is here, and Geniuz isn\u2019t in its settings.']);
  const some = { ...well, embedding_count: 1, indexed_pct: 25 };
  // Geniuz sees to the model by itself, with a service in its place or not: nothing for the person to do.
  for (const model of [{ state: 'fetching' }, { state: 'missing' }, { state: 'failed' }, { state: 'ready', stands_in: true }]) {
    const { needs, indexed } = whatNeeds({ status: some, servers: { apps: [] }, model });
    assert.deepEqual([needs, indexed], [[], 'none'], `${JSON.stringify(model)}: no mark on the row, nor beside Status`);
    assert.equal(statusSummary(needs).head, 'Nothing needs your attention');
  }
  assert.equal(says({ status: some, model: { state: 'ready' } }).length, 1);
  assert.equal(whatNeeds({ status: { ...well, embedding_count: 1, indexed_pct: 25 }, servers: null }).needs[0].state, 'bad');
});

test('a look by what the program answers; one that can\u2019t be read is no answer', async () => {
  const api = (over = {}) => ({ getStatus: async () => well, serversRunning: async () => ({ apps: [] }), getUpdate: async () => null, searchModel: async () => ({ state: 'ready' }), ...over });
  const no = async () => { throw new Error('no'); };
  assert.equal(await lookAtStatus(api()), false);
  assert.equal(await lookAtStatus(api({ serversRunning: async () => late })), true);
  assert.equal(await lookAtStatus(api({ getUpdate: async () => ({ newer: { version: '9.0.0' } }) })), true);
  assert.equal(await lookAtStatus(api(), { outdated: true }), true);
  for (const over of [{ getStatus: no }, { serversRunning: no }, { getStatus: async () => null }, { serversRunning: async () => null }]) assert.equal(await lookAtStatus(api(over)), null);
  assert.equal(await lookAtStatus(api({ getUpdate: no, searchModel: no })), false, 'these two are not needed for an answer');
  assert.equal(await lookAtStatus(api({ getStatus: no }), { noFolders: true }), false);
});

test('how many wait is counted where it can be', () => {
  assert.deepEqual([well, { ...well, embedding_count: 1 }, { memory_count: 0, embedding_count: 0 }, { memory_count: 4, embedding_count: null }, null].map(waiting), [0, 3, 0, 0, 0]);
});
