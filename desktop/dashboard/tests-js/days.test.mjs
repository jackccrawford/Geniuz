// Run from the repository root:  node --test desktop/dashboard/tests-js/*.test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import { mosaicOfDays, levels, beforeDay, endOfDay, nextKept, dayName, dayOf, weeksToShow, spanWords, monthsUnder, weekBegins, daysBeside, startingFrom } from '../frontend/src/days.js';

const monday = new Date(2026, 11, 21, 17, 0); // a Monday

test('the last column holds today, and the days to come are left out', () => {
  const m = mosaicOfDays([{ date: '2026-12-21', count: 3 }, { date: '2026-12-20', count: 1 }], monday, 26);
  assert.equal(m.weeks.length, 26);
  assert.ok(m.weeks.every((w) => w.length === 7));
  const last = m.weeks.at(-1);
  assert.deepEqual(last.map((d) => d?.day ?? null), ['2026-12-20', '2026-12-21', null, null, null, null, null]);
  assert.equal(m.total, 4);
  assert.equal(m.busiest, null, 'two days are too few to have a busiest');
  const all = m.weeks.flat().filter(Boolean).map((d) => d.day);
  assert.equal(new Set(all).size, all.length, 'each day once, over the change of clocks too');
  assert.equal(all.length, 25 * 7 + 2);
});

test('what is older than the mosaic, or not yet, is not counted', () => {
  const m = mosaicOfDays([{ date: '2020-01-01', count: 9 }, { date: '2026-12-25', count: 9 }], monday, 4);
  assert.equal(m.total, 0);
  assert.equal(m.busiest, null);
  assert.ok(m.weeks.flat().every((d) => !d || d.level === 0));
});

test('one enormous day does not leave the others dark', () => {
  const l = levels(new Map([['a', 1], ['b', 1], ['c', 2], ['c2', 2], ['d', 5], ['e', 9], ['f', 5000], ['g', 0]]));
  assert.deepEqual([...l.entries()].sort().map(([d, n]) => d + n), ['a1', 'b1', 'c1', 'c21', 'd2', 'e2', 'f4']);
  assert.equal(l.has('g'), false);
  assert.equal(levels(new Map([['a', 4]])).get('a'), 1, 'a single day is not the busiest of anything');
});

test('the end of a day is its last second here, in the time memories are stored in', () => {
  const end = new Date(endOfDay('2026-12-20').replace(' ', 'T') + 'Z');
  assert.equal(dayName(end), '2026-12-20');
  assert.equal(dayName(new Date(end.getTime() + 1000)), '2026-12-21');
  assert.equal(dayName(dayOf('2026-03-08')), '2026-03-08');
  for (const day of ['2026-12-20', '2026-03-09', '2026-11-02']) {
    const eve = new Date(beforeDay(day).replace(' ', 'T') + 'Z');
    assert.equal(dayName(new Date(eve.getTime() + 1000)), day);
    assert.notEqual(dayName(eve), day);
  }
  assert.equal(beforeDay('2026-12-21'), endOfDay('2026-12-20'));
});

test('the arrows go from one day that holds something to the next', () => {
  const cells = [{ count: 1 }, { count: 0 }, null, { count: 2 }];
  assert.equal(nextKept(cells, 0, 1), 3);
  assert.equal(nextKept(cells, 3, -1), 0);
  assert.equal(nextKept(cells, 3, 1), 3);
});

test('as many weeks as fit, half a year at least, none from before the first memory', () => {
  const today = new Date(2026, 11, 22, 1);
  const since = (date) => [{ date, count: 3 }];
  assert.equal(weeksToShow(since('2025-08-01'), today, 40.7), 40);
  assert.equal(weeksToShow(since('2025-08-01'), today, 90), 53);
  assert.equal(weeksToShow(since('2025-08-01'), today, 12), 26);
  assert.equal(weeksToShow(since('2026-12-01'), today, 90), 26);
  assert.equal(weeksToShow(null, today, NaN), 26);
  const weeks = weeksToShow(since('2026-04-08'), today, 90);
  assert.ok(mosaicOfDays([], today, weeks).weeks[0].some((c) => c.day === '2026-04-08'), 'the first memory is in the first week shown');
});

test('the span is said as it is', () => {
  assert.deepEqual([26, 27, 39, 48, 53].map(spanWords), ['in the last six months', 'in the last six months', 'in the last nine months', 'in the last eleven months', 'in the last year']);
});

test('each month is named where it begins, and names do not touch', () => {
  for (const [today, n] of [[new Date(2026, 11, 22), 26], [new Date(2026, 11, 22), 53], [new Date(2026, 2, 1), 40]]) {
    const { weeks } = mosaicOfDays([], today, n);
    const m = monthsUnder(weeks);
    for (const { week, date } of m.slice(1)) assert.ok(weeks[week].some((c) => c && c.day === dayName(new Date(date.getFullYear(), date.getMonth(), 1))));
    for (let i = 1; i < m.length; i += 1) assert.ok(m[i].week - m[i - 1].week >= 3);
    assert.ok(m.length >= 5);
  }
});

test('the busiest day is singled out only among enough days to mean something', () => {
  const today = new Date(2026, 11, 22);
  const of = (n) => mosaicOfDays(Array.from({ length: n }, (_, i) => ({ date: `2026-12-${String(22 - i).padStart(2, '0')}`, count: i + 1 })), today).busiest;
  assert.deepEqual([0, 1, 2, 6].map(of), [null, null, null, null]);
  assert.deepEqual(of(7), { day: '2026-12-16', count: 7 });
});

test('the busiest day is one day, or none is singled out', () => {
  const week = (counts) => new Map(counts.map((n, i) => [`2026-12-0${i + 1}`, n]));
  const two = levels(week([1, 1, 2, 2, 3, 9, 9]));
  assert.equal(two.get('2026-12-06'), two.get('2026-12-07'), 'as many, so as bright');
  assert.ok(![...two.values()].includes(4));
  assert.equal(levels(week([1, 1, 2, 2, 3, 8, 9])).get('2026-12-07'), 4);
  assert.deepEqual([...new Set(levels(week([1, 1, 1, 1, 1, 1, 1])).values())], [1]);
  const m = mosaicOfDays([...week([1, 1, 2, 2, 3, 9, 9])].map(([date, count]) => ({ date, count })), monday, 26);
  assert.equal(m.busiest, null);
});

test('a week begins where the reader\u2019s does, and today is still in the last one', () => {
  assert.deepEqual(['en-US', 'de-DE', 'en-GB', 'ar-EG'].map(weekBegins), [0, 1, 1, 6]);
  assert.equal(weekBegins('not a locale'), 0);
  const days = (begins, today = monday) => mosaicOfDays([], today, 26, begins).weeks.at(-1).map((d) => d?.day ?? null);
  assert.deepEqual(days(1), ['2026-12-21', null, null, null, null, null, null]);
  assert.deepEqual(days(1, new Date(2026, 11, 20, 9)).at(-1), '2026-12-20', 'a Sunday ends a week that begins on Monday');
  assert.deepEqual(days(6).slice(0, 3), ['2026-12-19', '2026-12-20', '2026-12-21']);
  // Kept first on a Sunday: a week of its own where weeks begin on Monday.
  const since = [{ date: '2026-05-31', count: 1 }];
  assert.equal(weeksToShow(since, monday, 90, 0), 30);
  assert.equal(weeksToShow(since, monday, 90, 1), 31);
});

test('the days named beside the mosaic stand by their own rows', () => {
  for (const begins of [0, 1, 6]) {
    const week = mosaicOfDays([], new Date(2026, 11, 26, 9), 3, begins).weeks[1];
    const beside = daysBeside(begins);
    assert.deepEqual(beside.map((b) => b.day).sort(), [1, 3, 5]);
    for (const { row, day } of beside) assert.equal(dayOf(week[row].day).getDay(), day);
  }
  assert.deepEqual(daysBeside(0).map((b) => b.row), [1, 3, 5]);
  assert.deepEqual(daysBeside(1).map((b) => b.row), [0, 2, 4]);
});

test('a list from a day begins at that day\u2019s edge, in either order, and holds what is on its side of it', async () => {
  const day = '2026-12-20';
  const stored = (d) => d.toISOString().slice(0, 19).replace('T', ' ');
  // The first and last second of the day, here, and those beside them.
  const [eve, first, last, next] = [[19, 23, 59, 59], [20, 0, 0, 0], [20, 23, 59, 59], [21, 0, 0, 0]].map((t) => ({ created_at: stored(new Date(2026, 11, ...t)) }));
  const folder = [next, next, next, last, first, eve, eve];
  const placeOf = async (at) => ({ after: folder.filter((m) => m.created_at > at).length, total: folder.length });
  const newest = startingFrom(day, false, placeOf);
  assert.deepEqual(await newest.place(), { before: 3, total: 7 });
  assert.deepEqual([eve, first, last, next].map(newest.belongs), [true, true, true, false]);
  const oldest = startingFrom(day, true, placeOf);
  assert.deepEqual(await oldest.place(), { before: 2, total: 7 });
  assert.deepEqual([eve, first, last, next].map(oldest.belongs), [false, true, true, true]);
  folder.push(next);
  assert.deepEqual(await newest.place(), { before: 4, total: 8 }, 'asked again each time');
});
