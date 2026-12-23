// A folder's face: its mosaic stays the one it had, colours are names and nothing
// else, and an emoji or a mosaic is drawn from what the folder holds.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { TINTS, TINT_NAMES, tintOf, mosaicTiles, mosaicSvg, lookOf } from '../frontend/src/face.js';

const sha = (text) => createHash('sha256').update(text).digest('hex').slice(0, 16);

// What 5.3.5 drew for these, taken from its own code before the mosaic moved here.
const AS_IT_WAS = [
  ['000000B1-0000-4000-8000-000000000000', 'cde9b960aa3d9a28'],
  ['13625F6B-0000-4000-8000-000000000000', 'a1fbb9477e9b7b4d'],
  ['Work', '2df6702c3a5b04cd'],
  ['96a3ac4e-1111-4222-8333-444455556666', 'afef89fea51b69c0'],
];

test('a folder with no colour keeps the mosaic it has always had', () => {
  for (const [seed, was] of AS_IT_WAS) {
    assert.equal(sha(mosaicSvg(seed)), was, seed);
    assert.equal(sha(mosaicSvg(seed, '')), was, `${seed}, no colour named`);
    assert.equal(sha(mosaicSvg(seed, 'teal')), was, `${seed}, teal is the mark's own`);
    assert.equal(sha(lookOf({ uuid: seed }).svg), was, `${seed}, as a folder`);
  }
});

test('a colour changes a mosaic\'s colours and never where its tiles are', () => {
  const seed = AS_IT_WAS[0][0];
  const tiles = mosaicTiles(seed);
  assert.equal(tiles.length, 9);
  const drawn = new Set();
  for (const name of TINT_NAMES) {
    const svg = mosaicSvg(seed, name);
    drawn.add(svg);
    const c = TINTS[name];
    const fills = [...svg.matchAll(/fill="(#[0-9A-Fa-f]{6})"/g)].map((m) => m[1]);
    assert.equal(fills[0], c.ground, `${name}: the ground`);
    const want = { a: c.a, b: c.b, light: '#F2EADA', spark1: c.sparks[0], spark2: c.sparks[1] };
    assert.deepEqual(fills.slice(1), tiles.map((t) => want[t]), `${name}: each tile in its place`);
  }
  assert.equal(drawn.size, TINT_NAMES.length, 'every colour draws a mosaic of its own');
});

test('every mosaic has a tile that is lit', () => {
  for (let i = 0; i < 5000; i += 1) {
    const tiles = mosaicTiles(`folder-${i}`);
    assert.ok(tiles.some((t) => t !== 'a' && t !== 'b'), `folder-${i} is all one colour`);
  }
});

test('the colours are the eight the core names, each with its own spark colours', () => {
  // The same list, in the same order, as TINTS in src/folders/mod.rs.
  assert.deepEqual(TINT_NAMES, ['teal', 'moss', 'amber', 'coral', 'rose', 'plum', 'sky', 'slate']);
  for (const name of TINT_NAMES) {
    const c = TINTS[name];
    for (const colour of [c.a, c.b, c.ground, ...c.sparks]) assert.match(colour, /^#[0-9A-F]{6}$/, `${name}: ${colour}`);
    assert.ok(!c.sparks.includes(c.a), `${name}: a spark the colour of the tiles around it can't be seen`);
    assert.equal(c.sparks.length, 2);
  }
});

test('a name that is no colour stands for none, whatever it is', () => {
  for (const bad of ['red', 'Teal', ' teal', '#E0A43B', 'constructor', 'toString', '__proto__', 'hasOwnProperty', '', null, undefined, 3, {}]) {
    assert.equal(tintOf(bad), '', String(bad));
  }
  assert.equal(tintOf('plum'), 'plum');
  assert.equal(sha(mosaicSvg('Work', 'constructor')), AS_IT_WAS[2][1], 'drawn as no colour');
});

test('a face is the emoji where there is one, and the mosaic where there is none', () => {
  assert.deepEqual(lookOf({ uuid: 'x', face: '🌱', tint: 'moss' }), { kind: 'emoji', tint: 'moss', emoji: '🌱' });
  assert.deepEqual(lookOf({ uuid: 'x', face: '🌱' }), { kind: 'emoji', tint: '', emoji: '🌱' });
  assert.deepEqual(lookOf({ uuid: 'x', face: '🌱', tint: 'mauve' }), { kind: 'emoji', tint: '', emoji: '🌱' });
  const plain = lookOf({ uuid: 'x' });
  assert.equal(plain.kind, 'mosaic');
  assert.equal(plain.tint, '');
  const coloured = lookOf({ uuid: 'x', face: '', tint: 'sky' });
  assert.equal(coloured.kind, 'mosaic');
  assert.equal(coloured.tint, 'sky');
  assert.notEqual(coloured.svg, plain.svg);
  // A folder with no ID yet (none is shown that way today) is drawn from its name.
  assert.equal(lookOf({ name: 'Work' }).svg, mosaicSvg('Work'));
  assert.equal(lookOf(undefined).kind, 'mosaic');
});
