// Run from the repository root:  node --test desktop/dashboard/tests-js/*.test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import { connectedApp, howToConnect, noneSeen, sentenceFor } from '../frontend/src/talk.js';

test('the AI that is connected is called what a person calls it', () => {
  const apps = (...names) => ({ apps: names.map((name) => ({ name })) });
  assert.equal(connectedApp(apps(), { claude_desktop_has_geniuz: true }), 'Claude');
  assert.equal(connectedApp(null, { claude_desktop_has_geniuz: true }), 'Claude');
  assert.equal(connectedApp(apps('Cursor', 'Claude Code'), null), 'Claude Code');
  assert.equal(connectedApp(apps('Claude Code', 'Claude Desktop'), null), 'Claude');
  assert.equal(connectedApp(apps(null, 'Codex app'), { claude_desktop_has_geniuz: false }), 'Codex');
  assert.equal(connectedApp(apps(null), null), 'your AI app');
  assert.equal(connectedApp(apps(), { claude_desktop_has_geniuz: false }), null, 'none, so none is named');
});

test('there is something to say for any folder, in its own name', () => {
  assert.equal(sentenceFor('Work'), 'Remember in Work that we moved the launch to May, so there is time to test.');
  assert.match(sentenceFor('Home'), /^Remember in Home that/);
  assert.equal(sentenceFor('Garden'), 'Ask me a few things about Garden, and remember the answers there.');
});

test('each kind of AI has a way to be connected, and the Mac\u2019s is the Mac\u2019s', () => {
  assert.match(howToConnect(true)[0].how, /menu bar app connects it/);
  assert.match(howToConnect(false)[0].how, /geniuz mcp install/);
  for (const h of howToConnect(false)) assert.doesNotMatch(h.how, /menu bar/);
});

test('on Windows, where only Claude Desktop can be seen, nothing is said of the others but that', () => {
  assert.match(noneSeen(false).says, /none is connected yet that Geniuz can see/);
  assert.doesNotMatch(noneSeen(true).says, /none is connected/);
  assert.match(noneSeen(true).says, /Claude Desktop isn\u2019t connected yet\. If you use another AI app, it may be/);
  assert.deepEqual([noneSeen(true).maybe, noneSeen(false).maybe], [true, false]);
});
