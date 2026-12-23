// Run from the repository root:  node --test desktop/dashboard/tests-js/*.test.mjs
//
// The Lately page: every folder's newest memories in one list (frontend/src/lately.js).

import test from 'node:test';
import assert from 'node:assert/strict';
import { groupLately, latelyCounts, newestOf, pageAfter, withNextPage, foldRun, openingWords } from '../frontend/src/lately.js';

// The day a time falls on, as the page works it out: here, simply its date.
const day = (at) => at.slice(0, 10);
const m = (uuid, folder, created_at) => ({ uuid, folder, created_at, gist: uuid });
const MEMORIES = [
  m('c3', 'clients', '2026-03-05 16:00:00'),
  m('c2', 'clients', '2026-03-05 15:00:00'),
  m('g2', 'garden', '2026-03-05 09:00:00'),
  m('c1', 'clients', '2026-03-05 08:00:00'),
  m('g1', 'garden', '2026-03-04 20:00:00'),
  m('g0', 'garden', '2026-03-04 07:00:00'),
  m('r1', 'reading', '2026-03-01 12:00:00'),
];
const shape = (grouped) => grouped.days.map((d) => `${day(d.at)}: ${d.runs.map((r) => `${r.folder}[${r.items.map((i) => i.uuid + (i.isNew ? '*' : '')).join(' ')}]`).join(' ')}`);

test('memories stand by day, and those that follow one another in a folder stand together', () => {
  assert.deepEqual(shape(groupLately(MEMORIES, null, day)), [
    '2026-03-05: clients[c3 c2] garden[g2] clients[c1]',
    '2026-03-04: garden[g1 g0]',
    '2026-03-01: reading[r1]',
  ]);
});

test('a folder that comes back later in a day, or on another day, is named again', () => {
  const grouped = groupLately(MEMORIES, null, day);
  assert.equal(grouped.days[0].runs.filter((r) => r.folder === 'clients').length, 2);
  // Garden's run does not carry over midnight: the day line stands between.
  assert.equal(grouped.days[0].runs[1].items.length, 1);
  assert.equal(grouped.days[1].runs[0].items.length, 2);
});

test('what was kept after the last look is new, and nothing is on a first look', () => {
  const first = groupLately(MEMORIES, null, day);
  assert.equal(first.fresh, 0);
  assert.ok(first.days.every((d) => d.runs.every((r) => r.items.every((i) => i.isNew === false))));

  const later = groupLately(MEMORIES, '2026-03-05 09:00:00', day);
  assert.equal(later.fresh, 2);
  assert.deepEqual(shape(later)[0], '2026-03-05: clients[c3* c2*] garden[g2] clients[c1]', 'the one seen last is not new');

  assert.equal(groupLately(MEMORIES, '2026-03-05 16:00:00', day).fresh, 0, 'all seen');
  assert.equal(groupLately(MEMORIES, '2020-01-01 00:00:00', day).fresh, 7, 'all new');
  assert.equal(groupLately(MEMORIES, '', day).fresh, 0, 'an empty time is no time');
});

test('a memory keeps everything it came with', () => {
  const [one] = groupLately([{ uuid: 'x', folder: 'f', created_at: '2026-01-01 00:00:00', gist: 'g', content: 'c', images: 2 }], null, day).days[0].runs[0].items;
  assert.deepEqual(one, { uuid: 'x', folder: 'f', created_at: '2026-01-01 00:00:00', gist: 'g', content: 'c', images: 2, isNew: false });
});

test('nothing to show is no days, whatever was passed', () => {
  for (const none of [[], null, undefined]) {
    assert.deepEqual(groupLately(none, '2026-01-01 00:00:00', day), { days: [], fresh: 0 });
  }
});

test('the day is the one the page says, not the one in the time', () => {
  // A time just after midnight UTC is the evening before, west of Greenwich.
  const evening = (at) => (at < '2026-03-05 08:00:00' ? 'the 4th' : 'the 5th');
  const grouped = groupLately([m('a', 'f', '2026-03-05 09:00:00'), m('b', 'f', '2026-03-05 01:00:00'), m('c', 'f', '2026-03-04 23:00:00')], null, evening);
  assert.deepEqual(grouped.days.map((d) => d.runs[0].items.map((i) => i.uuid).join(' ')), ['a', 'b c']);
});

test('the counts are said as a person would say them', () => {
  assert.equal(latelyCounts(0, 0), 'Nothing has been kept yet.');
  assert.equal(latelyCounts(1, 1), '1 memory in one folder');
  assert.equal(latelyCounts(5, 1), '5 memories in one folder');
  assert.equal(latelyCounts(1204, 9, (n) => n.toLocaleString('en-US')), '1,204 memories in 9 folders');
  assert.equal(latelyCounts(2, 2), '2 memories in 2 folders');
});

test('the newest of what is shown is found wherever it stands', () => {
  assert.equal(newestOf(MEMORIES), '2026-03-05 16:00:00');
  assert.equal(newestOf([...MEMORIES].reverse()), '2026-03-05 16:00:00');
  assert.equal(newestOf([]), null);
  assert.equal(newestOf(null), null);
});

test('the list goes on from its oldest memory, naming those shown that were kept in that second', () => {
  assert.deepEqual(pageAfter(MEMORIES), { at: '2026-03-01 12:00:00', shown: ['r1'] });
  // Three kept in the second the list ends at, two of them on it so far.
  const tied = [m('x', 'f', '2026-03-05 10:00:00'), m('t1', 'f', '2026-03-05 09:00:00'), m('t2', 'g', '2026-03-05 09:00:00')];
  assert.deepEqual(pageAfter(tied), { at: '2026-03-05 09:00:00', shown: ['t1', 't2'] });
  assert.deepEqual(pageAfter([m('only', 'f', '2026-03-05 09:00:00')]), { at: '2026-03-05 09:00:00', shown: ['only'] });
  // One kept in the same second further up the list is not the end of it, but was shown.
  const apart = [m('t1', 'f', '2026-03-05 09:00:00'), m('y', 'f', '2026-03-05 09:00:00')];
  assert.deepEqual(pageAfter(apart).shown, ['t1', 'y']);
  assert.equal(pageAfter([]), null);
  assert.equal(pageAfter(null), null);
});

test('a further page is added after the list, and a memory already there is not added twice', () => {
  const first = MEMORIES.slice(0, 3);
  const next = [MEMORIES[2], MEMORIES[3], MEMORIES[4]];
  assert.deepEqual(withNextPage(first, next).map((x) => x.uuid), ['c3', 'c2', 'g2', 'c1', 'g1']);
  assert.deepEqual(withNextPage(first, []).map((x) => x.uuid), ['c3', 'c2', 'g2']);
  assert.deepEqual(withNextPage(first, [MEMORIES[0]]).map((x) => x.uuid), ['c3', 'c2', 'g2'], 'nothing new: the list is as it was');
  assert.deepEqual(withNextPage(null, next).map((x) => x.uuid), ['g2', 'c1', 'g1']);
  assert.deepEqual(withNextPage(first, null).length, 3);
  assert.notEqual(withNextPage(first, next), first, 'a new list: the one given is not changed');
  assert.equal(first.length, 3);
});

test('a long run is folded to its first few, a short one is whole', () => {
  const run = (n, fresh = 0) => Array.from({ length: n }, (_, i) => ({ uuid: String(i), isNew: i < fresh }));
  assert.equal(foldRun(run(4)).rest, 0);
  const long = foldRun(run(12, 5));
  assert.deepEqual([long.shown.map((m) => m.uuid), long.rest, long.restNew], [['0', '1', '2'], 9, 2]);
  assert.equal(foldRun(run(12), true).shown.length, 12);
});

test('the words under a headline begin with something new', () => {
  assert.equal(openingWords('# Roof quote\n\nHartwell came by.\n---\nTwo weeks.', 'Roof'), 'Roof quote\nHartwell came by.\nTwo weeks.');
  assert.equal(openingWords('Roof quote, from Hartwell:\n\nNine thousand.', 'Hartwell | roof quote from Tuesday'), 'Nine thousand.');
  assert.equal(openingWords('Roof quote from Hartwell', 'Hartwell | roof quote from Tuesday'), 'Roof quote from Hartwell', 'never left with nothing');
  assert.equal(openingWords('Roof quote.\nNine.', 'Roof quote Tuesday'), 'Roof quote.\nNine.', 'two words are too few to call a repeat');
  assert.equal(openingWords('Roof quote was refused\nWhy.', 'Roof quote'), 'Roof quote was refused\nWhy.', 'a line that adds a word stays');
  assert.equal(openingWords('屋根 の 見積\n九千', '屋根 の 見積 火曜'), '九千');
  assert.equal(openingWords(null, null), '');
});

test('a preview never turns code round', () => {
  assert.equal(openingWords('Clean up:\n```sh\n# rm -rf build\n\n---\n  make\n```\n# After\nDone.', 'x'), 'Clean up:\n# rm -rf build\n---\n  make\nAfter\nDone.');
  assert.equal(openingWords('~~~\n# off', 'x'), '# off', 'a fence never closed');
  assert.equal(openingWords('````\n```\n# in\n```\n# still\n````\n# Out', 'x'), '```\n# in\n```\n# still\nOut', 'a fence inside a longer one');
  assert.equal(openingWords('~~~\n```\n# y\n~~~', 'x'), '```\n# y');
  assert.equal(openingWords('```npm test```\n# Heading', 'x'), '```npm test```\nHeading', 'a line that closes itself is no fence');
});

test('a fence of tildes can say anything after them, and a ruled line can be spaced', () => {
  assert.equal(openingWords('~~~ c~d\n# not a heading\n~~~\nafter', 'x'), '# not a heading\nafter');
  assert.equal(openingWords('```one``` line\n# Heading', 'x'), '```one``` line\nHeading');
  assert.equal(openingWords('one\n- - -\n* * *\n_ _ _\ntwo\n- - a', 'x'), 'one\ntwo\n- - a');
});
