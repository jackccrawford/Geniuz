// Run from the repository root:  node --test desktop/dashboard/tests-js/*.test.mjs
//
// The list in the dashboard's Memories page follows what is kept while it is open.
// These pin the rule it follows by (frontend/src/follow.js).

import test from 'node:test';
import assert from 'node:assert/strict';
import { takeNewest, newLabel, steadyRead, onCount, pagesRemain, pagedList } from '../frontend/src/follow.js';

// A folder as the store returns it, newest first: memory n is the n-th ever kept.
const folder = (count) => Array.from({ length: count }, (_, i) => ({ uuid: `m${count - i}` }));
const ids = (list) => list.map((m) => m.uuid);
const PAGE = 100;

test('nothing new leaves the list as it is, the very same list', () => {
  const loaded = folder(250).slice(0, 100);
  const took = takeNewest(loaded, folder(250).slice(0, PAGE));
  assert.equal(took.added, 0);
  assert.equal(took.restarted, false);
  assert.equal(took.loaded, loaded);
});

test('new memories lead, in order, and nothing held is lost or doubled', () => {
  const loaded = folder(250).slice(0, 200); // m250 … m51
  const took = takeNewest(loaded, folder(263).slice(0, PAGE)); // m263 … m164
  assert.equal(took.added, 13);
  assert.equal(took.restarted, false);
  assert.deepEqual(ids(took.loaded), ids(folder(263).slice(0, 213)));
});

test('a list that had dropped doubles while paging is whole again from the newest', () => {
  // 100 read, 13 arrive, the next page then repeats 13: the list holds 187, m250 … m64.
  const loaded = folder(250).slice(0, 187);
  const took = takeNewest(loaded, folder(263).slice(0, PAGE));
  assert.equal(took.added, 13);
  // An unbroken run from the newest, so its length is where the next page starts.
  assert.deepEqual(ids(took.loaded), ids(folder(263).slice(0, 200)));
});

test('more new memories than a page holds: the list starts again from the page', () => {
  const loaded = folder(250).slice(0, 200);
  const page = folder(400).slice(0, PAGE); // m400 … m301, none of them held
  const took = takeNewest(loaded, page);
  assert.equal(took.restarted, true);
  assert.equal(took.added, PAGE);
  assert.deepEqual(ids(took.loaded), ids(page));
  assert.notEqual(took.loaded, page, 'a copy, so the page is not changed later through the list');
});

test('one fewer than a page still joins: the last memory of the page is one held', () => {
  const loaded = folder(250).slice(0, 100);
  const took = takeNewest(loaded, folder(349).slice(0, PAGE)); // m349 … m250
  assert.equal(took.restarted, false);
  assert.equal(took.added, 99);
  assert.deepEqual(ids(took.loaded), ids(folder(349).slice(0, 199)));
});

test('a folder smaller than a page, all of it on screen, takes the new ones', () => {
  const took = takeNewest(folder(7), folder(9));
  assert.equal(took.added, 2);
  assert.equal(took.restarted, false);
  assert.deepEqual(ids(took.loaded), ids(folder(9)));
});

test('a memory that lands inside the page takes its place there', () => {
  const loaded = folder(250).slice(0, 150);
  const page = folder(250).slice(0, PAGE - 1);
  page.splice(40, 0, { uuid: 'brought-in' }); // dated between two memories already shown
  const took = takeNewest(loaded, page);
  assert.equal(took.added, 1);
  assert.equal(ids(took.loaded)[40], 'brought-in');
  assert.equal(took.loaded.length, 151);
  assert.deepEqual(ids(took.loaded).filter((u) => u !== 'brought-in'), ids(loaded));
});

test('the line that says how many', () => {
  assert.equal(newLabel(1), '1 new memory');
  assert.equal(newLabel(13), '13 new memories');
});

// ---- What the list does on hearing the folder's count ----------------------------

test('no more than the list accounts for: nothing, whoever is reading', () => {
  for (const oldestFirst of [false, true]) for (const more of [false, true]) for (const reading of [false, true]) {
    assert.equal(onCount({ now: 131, total: 131, oldestFirst, more, reading }), 'nothing');
    assert.equal(onCount({ now: 130, total: 131, oldestFirst, more, reading }), 'nothing');
    assert.equal(onCount({ now: undefined, total: 131, oldestFirst, more, reading }), 'nothing', 'a folder the count does not name');
  }
});

test('newest first: a reader is told, and with nobody reading the list takes them in', () => {
  for (const more of [false, true]) {
    assert.equal(onCount({ now: 134, total: 131, oldestFirst: false, more, reading: true }), 'tell');
    assert.equal(onCount({ now: 134, total: 131, oldestFirst: false, more, reading: false }), 'show');
  }
});

test('oldest first, the whole folder on screen: a reader is told there too', () => {
  // A reply moves its thread to the end of the list, so it must not arrive by itself.
  assert.equal(onCount({ now: 61, total: 60, oldestFirst: true, more: false, reading: true }), 'tell');
  assert.equal(onCount({ now: 61, total: 60, oldestFirst: true, more: false, reading: false }), 'show');
});

test('oldest first with pages still to come: only the count moves, reading or not', () => {
  for (const reading of [false, true]) {
    assert.equal(onCount({ now: 901, total: 900, oldestFirst: true, more: true, reading }), 'count');
  }
});

// ---- Whether pages are still to come -----------------------------------------------

test('a full page means more, in either order', () => {
  for (const oldestFirst of [false, true]) {
    assert.equal(pagesRemain({ got: 100, pageSize: 100, oldestFirst, served: 200, total: 250 }), true);
  }
});

test('newest first, a short page ends the list', () => {
  assert.equal(pagesRemain({ got: 50, pageSize: 100, oldestFirst: false, served: 250, total: 251 }), false);
});

test('oldest first, a short page does not end the list while the folder holds more', () => {
  // 250 handed over, and a 251st was kept while that page was on its way.
  assert.equal(pagesRemain({ got: 50, pageSize: 100, oldestFirst: true, served: 250, total: 251 }), true);
  assert.equal(pagesRemain({ got: 50, pageSize: 100, oldestFirst: true, served: 250, total: 250 }), false);
  assert.equal(pagesRemain({ got: 0, pageSize: 100, oldestFirst: true, served: 100, total: 100 }), false, 'exactly one page');
});

test('an empty page ends the list, whatever the count says', () => {
  // Fewer handed over than the folder is said to hold, and nothing came: asking again
  // would get nothing again, so the list is at its end.
  assert.equal(pagesRemain({ got: 0, pageSize: 100, oldestFirst: true, served: 250, total: 251 }), false);
  assert.equal(pagesRemain({ got: 0, pageSize: 100, oldestFirst: false, served: 250, total: 251 }), false);
  assert.equal(pagesRemain({ got: 0, pageSize: 0, oldestFirst: true, served: 0, total: 5 }), false, 'even where an empty page is a full one');
});

// ---- A count and a page that agree --------------------------------------------------

// A folder that grows by `grows[n]` memories just after its n-th page is read.
function growingFolder(start, grows) {
  let count = start;
  const calls = { stats: 0, page: 0 };
  return {
    calls,
    readStats: async () => { calls.stats++; return { total_memories: count }; },
    readPage: async () => { const page = folder(count).slice(0, PAGE); count += grows[calls.page++] || 0; return page; },
  };
}

test('a quiet folder: one page, counted before and after', async () => {
  const f = growingFolder(250, []);
  const read = await steadyRead(f.readStats, f.readPage);
  assert.equal(read.steady, true);
  assert.equal(read.stats.total_memories, 250);
  assert.equal(read.page[0].uuid, 'm250');
  assert.deepEqual(f.calls, { stats: 2, page: 1 });
});

test('a memory kept while the page was read: the page is read again, and then they agree', async () => {
  const f = growingFolder(250, [1]);
  const read = await steadyRead(f.readStats, f.readPage);
  assert.equal(read.steady, true);
  assert.equal(read.stats.total_memories, 251);
  assert.equal(read.page[0].uuid, 'm251', 'the newest memory is on the page it is numbered from');
  assert.deepEqual(f.calls, { stats: 3, page: 2 });
});

test('a folder written to without pause: given up on with the count from before the last page', async () => {
  const f = growingFolder(250, [1, 1, 1, 1, 1]);
  const read = await steadyRead(f.readStats, f.readPage, 3);
  assert.equal(read.steady, false);
  assert.deepEqual(f.calls, { stats: 4, page: 3 });
  // The last page was read at 252 and holds m252. The count goes by 252, not the 253 read
  // after it: nothing is counted that is not on the page.
  assert.equal(read.page[0].uuid, 'm252');
  assert.equal(read.stats.total_memories, 252);
});

// ---- pagedList: a folder that is written to while a list of it is read ----------------

/**
 * A folder of memories a minute apart, `t` their time, and a list of it that starts from
 * `day`: newest first the first one no newer than it, oldest first the first no older.
 * `lands(n, when)` is called before the n-th page's place is asked for ('before'), between
 * that and the page ('between') and after the page ('after'), and says at which times more land.
 */
function dayList({ count = 500, day = 450, oldestFirst = false, lands = () => [], first = 100 }) {
  let id = 0;
  const row = (t) => ({ uuid: `r${(id += 1)}`, t });
  let folder = Array.from({ length: count }, (_, i) => row(count - i));
  const there = folder.slice();
  const inOrder = () => (oldestFirst ? folder.slice().reverse() : folder);
  const land = (times) => { folder = [...times.map(row), ...folder].sort((a, b) => b.t - a.t); };
  const before = () => folder.filter((m) => (oldestFirst ? m.t < day : m.t > day)).length;
  const asked = [];
  let n = 0;
  const list = pagedList({
    first: inOrder().slice(before(), before() + first), skipped: before(), total: folder.length, pageSize: first, oldestFirst,
    belongs: (m) => (oldestFirst ? m.t >= day : m.t <= day),
    place: async () => { const at = { before: before(), total: folder.length }; land(lands(n, 'between')); return at; },
    read: async (at) => { asked.push(at); const page = inOrder().slice(at, at + first); land(lands(n, 'after')); return page; },
  });
  return {
    list, asked,
    async toTheEnd() { for (let k = 0; list.more; k += 1) { assert.ok(k < 200, `still asking: ${asked.slice(-5)}`); n += 1; land(lands(n, 'before')); await list.next(); } },
    /** Every row that was there and belongs to the list, and which of them it hasn't. */
    missed: () => there.filter((m) => (oldestFirst ? m.t >= day : m.t <= day) && !list.loaded.some((x) => x.uuid === m.uuid)).length,
    strays: () => list.loaded.filter((m) => (oldestFirst ? m.t < day : m.t > day)).length,
    twice: () => list.loaded.length - new Set(list.loaded.map((m) => m.uuid)).size,
    total: () => folder.length,
  };
}
const times = (n, t) => Array.from({ length: n }, () => t);
const onlyFurther = (asked) => asked.every((at, i) => !i || at > asked[i - 1]);

test('a list from a day holds nothing newer than it, however many are kept between two counts', async () => {
  for (const many of [1, 30, 100, 250, 1000]) {
    const l = dayList({ lands: (n, when) => (n === 2 && when === 'before' ? times(many, 600) : []) });
    await l.toTheEnd();
    assert.deepEqual([l.strays(), l.missed(), l.twice()], [0, 0, 0], `${many} kept`);
    assert.equal(l.list.loaded.length, 450);
    assert.ok(l.asked.length <= 6, `${l.asked.length} pages: those newer than the day are passed by, not read through`);
    l.list.loaded.forEach((m, i) => assert.equal(l.list.total - l.list.skipped - i, m.t, 'each has its own number'));
  }
});

test('rows that land inside the list, as from a clock set back, never have it ask for one page twice', async () => {
  for (const many of [1, 99, 100, 101, 350]) {
    const l = dayList({ lands: (n, when) => (n === 1 && when === 'before' ? times(many, 440) : []) });
    await l.toTheEnd();
    assert.ok(onlyFurther(l.asked), `${l.asked}`);
    assert.deepEqual([l.strays(), l.missed(), l.twice()], [0, 0, 0], `${many} landed`);
    assert.ok(l.asked.length <= Math.ceil((450 + many) / 100), `${l.asked.length} pages for ${450 + many} rows`);
  }
});

test('wherever rows land, and whenever, none that was there is missed, in either order', async () => {
  let h = 7;
  const chance = (n) => { h = (Math.imul(h, 1103515245) + 12345) & 0x7fffffff; return (h >> 8) % n; };
  for (let run = 0; run < 400; run += 1) {
    const oldestFirst = run % 2 === 1;
    const day = oldestFirst ? 50 : 450;
    const l = dayList({ oldestFirst, day, lands: (n, when) => (n > 6 || chance(3) ? [] : Array.from({ length: chance(260) }, () => (chance(2) ? chance(500) : 600 + n))) });
    await l.toTheEnd();
    assert.ok(onlyFurther(l.asked), `run ${run}: ${l.asked}`);
    assert.deepEqual([l.strays(), l.missed(), l.twice()], [0, 0, 0], `run ${run}`);
  }
});

test('told meanwhile that the day has moved, the list goes on from there', async () => {
  let arrive;
  const rows = Array.from({ length: 400 }, (_, i) => ({ uuid: `m${i}` }));
  const l = pagedList({ first: rows.slice(50, 150), skipped: 50, total: 400, pageSize: 100, read: (at) => new Promise((ok) => { arrive = () => ok(rows.slice(at, at + 100)); }) });
  const page = l.next();
  l.placed({ before: 300, total: 650 });
  arrive(); await page;
  assert.deepEqual([l.skipped, l.total, l.served], [300, 650, 300]);
  // Nothing is taken from a page no longer wanted.
  const held = l.loaded;
  const unwanted = l.next(() => false); arrive();
  assert.equal(await unwanted, false);
  assert.equal(l.loaded, held);
});

test('oldest first from a day, what is kept once its end is reached is still to come', async () => {
  const l = dayList({ count: 120, day: 50, oldestFirst: true });
  assert.equal(l.list.more, false);
  l.list.placed({ before: 49, total: 121 });
  assert.equal(l.list.more, true);
});
