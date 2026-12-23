// Run from the repository root:  node --test desktop/dashboard/tests-js/*.test.mjs
//
// What a window says when the Geniuz it runs has been installed over (frontend/src/outdated.js).

import test from 'node:test';
import assert from 'node:assert/strict';
import { OUTDATED, outdatedAdvice } from '../frontend/src/outdated.js';

test('on a Mac the window is closed; elsewhere the program is quit from the tray', () => {
  assert.match(outdatedAdvice(true), /^Close this window/);
  assert.match(outdatedAdvice(false), /tray/);
  assert.notEqual(outdatedAdvice(true), outdatedAdvice(false));
});

test('the line says what happened, and holds no markup', () => {
  assert.match(OUTDATED, /installed again/);
  for (const text of [OUTDATED, outdatedAdvice(true), outdatedAdvice(false)]) {
    assert.doesNotMatch(text, /[<>&]/, 'it is put into the page as it is');
  }
});
