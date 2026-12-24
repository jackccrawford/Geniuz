// Run from the repository root:  node --test desktop/dashboard/tests-js/*.test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import { closingWords } from '../frontend/src/closingNote.js';

test('where there may be no tray, or a click on it does nothing, the card doesn\u2019t say otherwise', () => {
  const linux = closingWords(false);
  assert.doesNotMatch(`${linux.head} ${linux.says}`, /click|in the tray/);
  assert.match(linux.says, /Open Dashboard in the menu of its tray icon, if your desktop shows one/);
  assert.match(linux.says, /this window\u2019s File menu/, 'a way out without a tray');
  assert.match(closingWords(true).says, /click the Geniuz icon in the tray/);
});
