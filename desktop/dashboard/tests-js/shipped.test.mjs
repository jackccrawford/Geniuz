// Run from the repository root:  node --test desktop/dashboard/tests-js/*.test.mjs
//
// Everything under frontend/ is built into the program. A file no page loads is only there
// to be opened by something that shouldn't.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

test('every script that is shipped is one the page loads', () => {
  const src = path.join(import.meta.dirname, '../frontend/src');
  const loaded = new Set();
  const follow = (file) => {
    if (loaded.has(file)) return;
    loaded.add(file);
    for (const m of fs.readFileSync(file, 'utf8').matchAll(/(?:from|import)\s*\(?\s*['"](\.[^'"]+)['"]/g)) follow(path.resolve(path.dirname(file), m[1]));
  };
  follow(path.join(src, 'main.js'));
  const shipped = fs.readdirSync(src, { recursive: true }).filter((f) => f.endsWith('.js')).map((f) => path.join(src, f));
  assert.ok(loaded.size > 20);
  assert.deepEqual(shipped.filter((f) => !loaded.has(f)).map((f) => path.relative(src, f)), []);
});
