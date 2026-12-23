// Run from the repository root:  node --test desktop/dashboard/tests-js/*.test.mjs
//
// The icon chooser: what a search finds, what counts as an emoji to offer, and where
// the arrow keys go (frontend/src/faceSearch.js).

import test from 'node:test';
import assert from 'node:assert/strict';
import { searchFaces, looksLikeEmoji, nextCell } from '../frontend/src/faceSearch.js';

const GROUPS = [
  { name: 'Work', choices: [
    { emoji: '💰', tint: 'amber', words: 'money finance budget costs expenses' },
    { emoji: '📋', tint: 'slate', words: 'tasks to-do list checklist clipboard' },
    { emoji: '🧾', tint: 'slate', words: 'receipts invoices bills taxes' },
  ] },
  { name: 'Life', choices: [
    { emoji: '🌱', tint: 'moss', words: 'garden plants growing seeds allotment' },
    { emoji: '❤️', tint: 'rose', words: 'family love personal relationships' },
  ] },
];
const found = (typed) => searchFaces(GROUPS, typed).map((c) => c.emoji).join(' ');

test('a search finds the faces whose words begin with what was typed', () => {
  assert.equal(found('mon'), '💰');
  assert.equal(found('MON'), '💰', 'in any case');
  assert.equal(found('  garden  '), '🌱');
  assert.equal(found('bud'), '💰');
  assert.equal(found('oney'), '', 'the middle of a word finds nothing');
  assert.equal(found('do'), '📋', 'each part of a hyphened word is a word');
  assert.equal(found('t'), '📋 🧾', 'in the order they are offered');
});

test('every word typed must be found, in any order', () => {
  assert.equal(found('seeds garden'), '🌱');
  assert.equal(found('garden money'), '');
  assert.equal(found('fam lov'), '❤️');
});

test('a group\'s name finds everything in it, and an emoji finds itself', () => {
  assert.equal(found('life'), '🌱 ❤️');
  assert.equal(found('work'), '💰 📋 🧾');
  assert.equal(found('🌱'), '🌱');
  assert.equal(found('❤️'), '❤️');
});

test('nothing typed finds nothing, and nothing to search is no error', () => {
  assert.equal(found(''), '');
  assert.equal(found('   '), '');
  assert.deepEqual(searchFaces(null, 'x'), []);
  assert.deepEqual(searchFaces([{ name: 'Empty' }], 'x'), []);
});

test('what is offered as "any emoji" is one emoji and never words', () => {
  for (const yes of ['🦊', '👨‍👩‍👧', '1️⃣', '#️⃣', '🇫🇷', '⛷️', '❤️', '👋🏽', ' 🦊 ', '⭐']) {
    assert.equal(looksLikeEmoji(yes), true, yes);
  }
  for (const no of ['', '  ', 'fox', 'a🦊', '🦊a', '7', '!!', '-', '🦊 🦊', 'é', '二', '🦊'.repeat(13), null, undefined]) {
    assert.equal(looksLikeEmoji(no), false, String(no));
  }
});

test('arrow keys move along a line and between lines of unequal length', () => {
  // Three rows: 8 cells (one line), 11 cells (lines of 8 and 3), 2 cells.
  const rows = [8, 11, 2];
  const go = (at, key) => nextCell(rows, at, key, 8);
  assert.equal(go(0, 'ArrowRight'), 1);
  assert.equal(go(7, 'ArrowRight'), 8, 'on to the next row');
  assert.equal(go(20, 'ArrowRight'), 20, 'the last cell stays');
  assert.equal(go(0, 'ArrowLeft'), 0, 'the first cell stays');
  assert.equal(go(8, 'ArrowLeft'), 7, 'back to the row before');
  assert.equal(go(3, 'ArrowDown'), 11, 'same column, next line');
  assert.equal(go(11, 'ArrowDown'), 18, 'a shorter line: its last cell (16, 17, 18)');
  assert.equal(go(13, 'ArrowDown'), 18);
  assert.equal(go(8, 'ArrowDown'), 16);
  assert.equal(go(18, 'ArrowDown'), 20, 'into the last row, which has two');
  assert.equal(go(16, 'ArrowDown'), 19);
  assert.equal(go(19, 'ArrowDown'), 19, 'the last line stays');
  assert.equal(go(19, 'ArrowUp'), 16);
  assert.equal(go(20, 'ArrowUp'), 17);
  assert.equal(go(16, 'ArrowUp'), 8);
  assert.equal(go(11, 'ArrowUp'), 3);
  assert.equal(go(3, 'ArrowUp'), -1, 'up out of the top line: back to the box');
  assert.equal(go(12, 'Home'), 0);
  assert.equal(go(12, 'End'), 20);
});

test('arrow keys with nothing, or from nowhere, do no harm', () => {
  assert.equal(nextCell([], 0, 'ArrowDown', 8), 0);
  assert.equal(nextCell([3], -1, 'ArrowRight', 8), 0, 'from outside, to the first');
  assert.equal(nextCell([3], 7, 'ArrowLeft', 8), 0);
  assert.equal(nextCell([9], 2, 'Enter', 8), 2, 'any other key leaves it where it is');
  // One row used as a line of its own length: the colours.
  assert.equal(nextCell([9], 8, 'ArrowRight', 9), 8);
  assert.equal(nextCell([9], 4, 'ArrowLeft', 9), 3);
});

test('words joined by a hyphen are found as they are written', () => {
  const groups = [{ name: 'Work', choices: [{ emoji: '\u2705', tint: 'green', words: 'to-do list' }, { emoji: '\u{1F4DA}', tint: 'blue', words: 'books' }] }];
  assert.deepEqual(searchFaces(groups, 'to-do').map((c) => c.emoji), ['\u2705']);
  assert.deepEqual(searchFaces(groups, '-'), []);
});
test('only what the program would take as one emoji is offered', () => {
  for (const one of ['\u{1F98A}', '\u{1F469}\u200D\u{1F4BB}', '\u{1F1EB}\u{1F1F7}', '1\uFE0F\u20E3', '\u270D\u{1F3FD}', '\u2764\uFE0F']) assert.ok(looksLikeEmoji(one), one);
  for (const not of ['\u{1F98A}\u2B50', '\u{1F34B}\u202E', '\u202E\u{1F34B}', '\u{1F34B}\u200F']) assert.ok(!looksLikeEmoji(not), JSON.stringify(not));
});
