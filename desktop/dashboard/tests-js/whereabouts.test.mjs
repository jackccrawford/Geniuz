// Run from the repository root:  node --test desktop/dashboard/tests-js/*.test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import { leftOn, noteLeft, notePlace, landOn, handOver, takeBackHandover, whereToStart } from '../frontend/src/whereabouts.js';

const storage = () => {
  const m = new Map();
  return { getItem: (k) => m.get(k) ?? null, setItem: (k, v) => m.set(k, String(v)), removeItem: (k) => m.delete(k) };
};
const state = { currentSurface: 'find', searchQuery: 'beds', searchFolders: ['G'], searchSince: '7d', sortDirection: 'asc', folders: { big: 1 } };

test('a new window has nowhere to go back to', () => {
  assert.deepEqual(whereToStart(storage(), storage()), { place: null, folder: null });
});

test('loaded again, the window keeps its page and what was looked for', () => {
  const [local, session] = [storage(), storage()];
  notePlace(session, state);
  const { folders, ...kept } = state;
  assert.deepEqual(whereToStart(local, session), { place: kept, folder: null });
  assert.deepEqual(whereToStart(local, session).place, kept, 'and again the next time');
  landOn(session, 'recent');
  assert.equal(whereToStart(local, session).place.currentSurface, 'recent');
});

test('opened again, the page, the folder and the draft come along, once', () => {
  const [local, before, after] = [storage(), storage(), storage()];
  before.setItem('geniuz.keepDraft', JSON.stringify({ gist: 'half', content: 'written' }));
  before.setItem('geniuz.look', JSON.stringify({ since: 'then', opened: [] }));
  assert.equal(handOver(local, before, { ...state, currentSurface: 'remember' }, 'G', 1000), true);
  const got = whereToStart(local, after, 5000);
  assert.deepEqual([got.place.currentSurface, got.folder], ['remember', 'G']);
  assert.deepEqual(JSON.parse(after.getItem('geniuz.keepDraft')), { gist: 'half', content: 'written' });
  assert.equal(JSON.parse(after.getItem('geniuz.look')).since, 'then', 'and what was marked as new');
  assert.deepEqual(whereToStart(local, storage(), 5000), { place: null, folder: null }, 'only once');
});

test('a handover from another day, or one taken back, is not followed', () => {
  const [local, session] = [storage(), storage()];
  handOver(local, session, state, 'G', 1000);
  assert.equal(whereToStart(local, storage(), 1000 + 3 * 60 * 1000).place, null);
  handOver(local, session, state, 'G', 1000);
  takeBackHandover(local);
  assert.equal(whereToStart(local, storage(), 1001).place, null);
});

test('what is no page, or can\'t be stored, is no place', () => {
  const session = storage();
  session.setItem('geniuz.place', '{"currentSurface":"<script>"}');
  assert.equal(whereToStart(storage(), session).place, null);
  session.setItem('geniuz.place', 'not json');
  assert.equal(whereToStart(storage(), session).place, null);
  const broken = { getItem() { throw new Error('no'); }, setItem() { throw new Error('no'); }, removeItem() { throw new Error('no'); } };
  assert.deepEqual(whereToStart(broken, broken), { place: null, folder: null });
  assert.equal(handOver(broken, broken, state, 'G'), false);
});

test('a window that was not opened again after all keeps its own newer draft', () => {
  const [local, session] = [storage(), storage()];
  notePlace(session, { ...state, currentSurface: 'remember' });
  session.setItem('geniuz.keepDraft', '{"gist":"older"}');
  handOver(local, session, state, 'G', 1000);
  session.setItem('geniuz.keepDraft', '{"gist":"newer"}');
  assert.deepEqual([whereToStart(local, session, 2000).place.currentSurface, session.getItem('geniuz.keepDraft')], ['remember', '{"gist":"newer"}']);
});

const on = (currentSurface, folder, more = {}) => ({ currentSurface, folders: { folders: [{ uuid: 'A' }, { uuid: folder, current: true }] }, ...more });

test('opened another day, the page and the folder it was closed on, and no words', () => {
  const local = storage();
  assert.equal(leftOn(local), null);
  noteLeft(local, on('recent', 'G', { searchQuery: 'beds' }));
  assert.deepEqual(leftOn(local), { place: { currentSurface: 'recent' }, folder: 'G' });
  noteLeft(local, on('lately', 'G'));
  assert.equal(leftOn(local).place.currentSurface, 'lately');
  assert.ok(!local.getItem('geniuz.leftOn').includes('beds'));
});

test('a page of words that were typed is not come back to, its folder is', () => {
  const local = storage();
  for (const page of ['find', 'remember']) {
    noteLeft(local, on(page, 'G'));
    assert.equal(leftOn(local), null, `${page}, and nowhere before it`);
  }
  noteLeft(local, on('recent', 'G'));
  for (const page of ['find', 'remember']) {
    noteLeft(local, on(page, 'H', { searchQuery: 'beds' }));
    assert.deepEqual(leftOn(local), { place: { currentSurface: 'recent' }, folder: 'H' }, page);
  }
});

test('with no folder, with nonsense stored, or nowhere to store it', () => {
  const local = storage();
  noteLeft(local, on('recent', 'G'));
  noteLeft(local, { currentSurface: 'recent', folders: null });
  assert.equal(leftOn(local).folder, 'G', 'folders that were not read are no reason to forget one');
  for (const odd of ['{"page":"recent","folder":null}', 'not json', '{"page":"<script>"}', '{"page":"find","folder":"G"}', '7']) {
    local.setItem('geniuz.leftOn', odd);
    assert.equal(leftOn(local), null, odd);
  }
  const broken = { getItem() { throw new Error('no'); }, setItem() { throw new Error('no'); } };
  noteLeft(broken, on('recent', 'G'));
  assert.equal(leftOn(broken), null);
});
