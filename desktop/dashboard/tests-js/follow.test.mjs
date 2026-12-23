// Run from the repository root:  node --test desktop/dashboard/tests-js/*.test.mjs
//
// The list in the dashboard's Memories page follows what is kept while it is open.
// These pin the rule it follows by (frontend/src/follow.js).

import test from 'node:test';
import assert from 'node:assert/strict';
import { takeNewest, newLabel, steadyRead, onCount, pagesRemain, nextFromDay } from '../frontend/src/follow.js';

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

test('a list that starts from a day misses none and numbers them right, whenever a memory is kept', () => {
  const PAGE = 100;
  // The page's own arithmetic (surfaces/recent.js), over a folder kept in while it is read:
  // `kept` memories arrive before page `keepBefore`; it is heard of before page
  // `hearBefore`, or while that page is on its way (`during`).
  const walk = (keepBefore, hearBefore, during, kept = 1) => {
    let folder = Array.from({ length: 500 }, (_, i) => 500 - i); // newest first, by number
    let [total, skipped] = [500, 50];
    let loaded = folder.slice(skipped, skipped + PAGE);
    let served = skipped + PAGE;
    const hear = () => { skipped = folder.indexOf(450); total = folder.length; served = skipped + loaded.length; };
    for (let page = 1; page < 12; page += 1) {
      if (page === keepBefore) folder = [...Array.from({ length: kept }, (_, i) => 500 + kept - i), ...folder];
      if (page === hearBefore && !during) hear();
      const askedAt = served;
      const next = folder.slice(askedAt, askedAt + PAGE);
      if (page === hearBefore && during) hear();
      const heldBefore = loaded.length;
      loaded = loaded.concat(next.filter((n) => !loaded.includes(n)));
      served = nextFromDay({ skipped, held: loaded.length, heldBefore, askedAt, got: next.length });
    }
    return loaded.every((n, i) => n === total - skipped - i) && loaded.length === 450;
  };
  for (const during of [false, true]) {
    for (const [keep, heard] of [[1, 1], [1, 2], [2, 3], [2, 4], [3, 3]]) {
      for (const many of [1, 30, 100]) assert.ok(walk(keep, heard, during, many), `${many} kept before page ${keep}, heard ${during ? 'during' : 'before'} ${heard}`);
    }
  }
});
