// Run from the repository root:  node --test desktop/dashboard/tests-js/*.test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import { followModel, modelLine, modelRow, notYet, stillToCome } from '../frontend/src/modelNote.js';

const model = (state) => ({ state, bytes: 127_493_916 });

test('while the model comes it is said what is going on, how much, and that it is once', () => {
  assert.equal(modelLine(model('fetching')), 'Getting ready to search by meaning. This happens once (122 MB).');
  assert.equal(modelLine(model('missing')), '', 'nobody is fetching it, so nobody says so');
  assert.equal(modelLine(model('ready')), '');
  assert.equal(modelLine(null), '');
  assert.match(modelLine(model('failed')), /safe, and found by their words\. Geniuz tries again by itself\.$/);
  assert.equal(modelRow(model('ready')), '');
  assert.match(modelRow({ ...model('ready'), stands_in: true }), /the service you set up stands in$/);
  assert.match(modelRow(model('missing'), 0), /^Comes with the first memory/);
  assert.match(modelRow(model('missing'), 3), /^Comes with the next memory or search/);
  for (const s of ['fetching', 'missing', 'failed']) assert.ok(modelRow(model(s)));
});

test('it is followed from when it is wanted until it is here, and not after', async (t) => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const settle = async () => { for (let i = 0; i < 6; i += 1) await Promise.resolve(); };
  let state = 'missing';
  let asked = 0;
  const said = [];
  const { wanted } = followModel({ read: async () => { asked += 1; if (state === 'fails') throw new Error('no'); return model(state); }, say: (l) => said.push(l) });
  await settle();
  t.mock.timers.tick(600_000); await settle();
  assert.deepEqual([asked, said], [1, ['']], 'not wanted: asked once');
  wanted(); await settle();
  assert.equal(said.at(-1), '');
  state = 'fetching'; t.mock.timers.tick(3000); await settle();
  assert.match(said.at(-1), /^Getting ready/);
  state = 'failed'; t.mock.timers.tick(3000); await settle();
  assert.match(said.at(-1), /tries again by itself/);
  state = 'fails'; t.mock.timers.tick(30_000); await settle();
  assert.match(said.at(-1), /tries again by itself/, 'what was said stands');
  state = 'ready'; t.mock.timers.tick(30_000); await settle();
  assert.equal(said.at(-1), '');
  const until = asked;
  wanted(); t.mock.timers.tick(600_000); await settle();
  assert.equal(asked, until);
});

test('how many wait is said, and who sees to it', () => {
  const service = { ...model('ready'), stands_in: true };
  assert.equal(notYet(3, model('failed')), '3 not yet \u00b7 Geniuz tries again by itself');
  assert.equal(notYet(3, service), notYet(3, model('failed')));
  assert.equal(notYet(1, model('fetching')), '1 not yet \u00b7 once the search model is here');
  assert.deepEqual([model('fetching'), model('missing'), model('failed'), service, model('ready'), null].map(stillToCome), [true, true, true, true, false, false]);
});
