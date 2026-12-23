// Run from the repository root:  node --test desktop/dashboard/tests-js/*.test.mjs
//
// The Settings page saves a change as it is made (frontend/src/liveSettings.js).

import test from 'node:test';
import assert from 'node:assert/strict';
import { liveSettings } from '../frontend/src/liveSettings.js';

const START = { version: 1, launch_at_login: false, autocorrect: false, recent_memories_count: 5 };

// A store that answers when told to, and remembers every save it was asked for.
const store = () => {
  const asked = [];
  const save = (next, base) => new Promise((done, fail) => asked.push({ next, base, done, fail }));
  return { asked, save };
};
// Everything the page was told to show, in order.
const page = () => {
  const told = [];
  return { told, onChange: (shown, error) => told.push({ shown, error }) };
};
const settle = () => new Promise((r) => setImmediate(r));

test('a change is shown at once and saved at once, with nothing to press', async () => {
  const s = store(), p = page();
  const live = liveSettings(START, s.save, p.onChange);
  live.change({ launch_at_login: true });

  assert.equal(live.shown().launch_at_login, true, 'the switch shows on straight away');
  assert.equal(p.told.length, 1);
  assert.equal(s.asked.length, 1, 'and the save has been asked for');
  assert.deepEqual(s.asked[0].next, { ...START, launch_at_login: true });
  assert.deepEqual(s.asked[0].base, START, 'given what it was changed from, so only that field is written');
  assert.equal(live.saving(), true);

  s.asked[0].done({ ...START, launch_at_login: true });
  await settle();
  assert.equal(live.saving(), false);
  assert.equal(live.stored().launch_at_login, true);
  assert.equal(p.told.at(-1).error, null);
});

test('two quick changes are saved one after the other, the second over what the first left', async () => {
  const s = store(), p = page();
  const live = liveSettings(START, s.save, p.onChange);
  live.change({ launch_at_login: true });
  live.change({ recent_memories_count: 8 });

  assert.deepEqual(live.shown(), { ...START, launch_at_login: true, recent_memories_count: 8 }, 'both show at once');
  assert.equal(s.asked.length, 1, 'the second waits for the first');

  // The store answers the first with something changed elsewhere meanwhile.
  const afterFirst = { ...START, launch_at_login: true, autocorrect: true };
  s.asked[0].done(afterFirst);
  await settle();
  assert.equal(s.asked.length, 2);
  assert.deepEqual(s.asked[1].base, afterFirst, 'changed from the settings as the first save left them');
  assert.deepEqual(s.asked[1].next, { ...afterFirst, recent_memories_count: 8 });
  assert.equal(live.shown().autocorrect, true, 'what changed elsewhere shows too');
  assert.equal(live.saving(), true);

  s.asked[1].done({ ...afterFirst, recent_memories_count: 8 });
  await settle();
  assert.equal(live.saving(), false);
  assert.deepEqual(live.shown(), { ...afterFirst, recent_memories_count: 8 });
});

test('a save that fails puts the page back to what is stored, and says why', async () => {
  const s = store(), p = page();
  const live = liveSettings(START, s.save, p.onChange);
  live.change({ launch_at_login: true });
  live.change({ autocorrect: true });
  assert.equal(live.shown().launch_at_login, true);

  s.asked[0].fail(new Error('settings.json could not be read'));
  await settle();
  assert.deepEqual(live.shown(), START, 'neither change shows: neither happened');
  assert.equal(s.asked.length, 1, 'the change that waited behind it is not tried on its own');
  assert.match(String(p.told.at(-1).error?.message), /could not be read/);
  assert.equal(live.saving(), false);

  // The next change is saved as any other.
  live.change({ autocorrect: true });
  assert.equal(s.asked.length, 2);
  assert.deepEqual(s.asked[1].base, START);
  s.asked[1].done({ ...START, autocorrect: true });
  await settle();
  assert.equal(live.shown().autocorrect, true);
  assert.equal(p.told.at(-1).error, null, 'and the earlier error is not said again');
});

test('the page is told while a save is still under way, and again when it is done', async () => {
  const s = store();
  const seen = [];
  const live = liveSettings(START, s.save, () => seen.push(live.saving()));
  live.change({ autocorrect: true });
  assert.deepEqual(seen, [true], 'told of the change with the save already on its way');
  live.change({ launch_at_login: true });
  assert.deepEqual(seen, [true, true]);
  s.asked[0].done({ ...START, autocorrect: true });
  await settle();
  assert.deepEqual(seen, [true, true, true], 'one stored, one still on its way');
  s.asked[1].done({ ...START, autocorrect: true, launch_at_login: true });
  await settle();
  assert.deepEqual(seen, [true, true, true, false], 'and told again once nothing is on its way');
});

test('the answer to a change made during a save comes when that change is stored', async () => {
  const s = store(), p = page();
  const live = liveSettings(START, s.save, p.onChange);
  live.change({ launch_at_login: true });
  let done = false;
  live.change({ autocorrect: true }).then(() => { done = true; });
  await settle();
  assert.equal(done, false);
  s.asked[0].done(s.asked[0].next);
  await settle();
  assert.equal(done, false, 'the first is stored, this one is not');
  s.asked[1].done(s.asked[1].next);
  await settle();
  assert.equal(done, true);
  assert.equal(live.stored().autocorrect, true);
});
