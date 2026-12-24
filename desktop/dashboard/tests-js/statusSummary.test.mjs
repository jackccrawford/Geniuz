// Run from the repository root:  node --test desktop/dashboard/tests-js/*.test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import { asItIs, lookAgain, ofApps, ofFolders, samePath, statusSummary, whyOlder } from '../frontend/src/statusSummary.js';

test('all is well only when nothing needs a look', () => {
  assert.deepEqual(statusSummary([false, null, undefined, 0, '']), { state: 'ok', head: 'Nothing needs your attention', says: [] });
});
test('what needs a look is named, and the worst of it colours the line', () => {
  const warn = { state: 'warn', says: 'a' }, bad = { state: 'bad', says: 'b' };
  assert.deepEqual(statusSummary([warn]), { state: 'warn', head: 'One thing needs your attention', says: ['a'] });
  assert.deepEqual(statusSummary([warn, false, bad]), { state: 'bad', head: 'Two things need your attention', says: ['a', 'b'] });
  assert.equal(statusSummary(Array(7).fill(warn)).head, '7 things need your attention');
});
test('folders the window refuses or can\'t reach are named', () => {
  assert.equal(statusSummary(ofFolders({ blocked: 0, unavailable: 0 })).state, 'ok');
  assert.equal(statusSummary(ofFolders(null)).state, 'ok');
  assert.deepEqual(statusSummary(ofFolders({ blocked: 1, unavailable: 2 })).says, ['One folder is not shown: a copy of one that is here.', '2 folders are out of reach just now.']);
  assert.deepEqual(statusSummary(ofFolders({ blocked: 2 })).says, ['2 folders are not shown: copies of ones that are here.']);
});

test('a folder that is here and cannot be opened is said, as something wrong', () => {
  const { state, says } = statusSummary(ofFolders({ blocked: 0, unavailable: 0, unusable: 1 }));
  assert.equal(state, 'bad');
  assert.match(says[0], /^One folder is here and can\u2019t be opened/);
});

test('two spellings of one directory are the same, and two directories are not', () => {
  assert.ok(samePath('/Users/a/.geniuz/', '/Users/a/.geniuz'));
  assert.ok(!samePath('/Users/a/.geniuz', '/Users/A/.geniuz'), 'capitals can tell two apart here');
  assert.ok(!samePath('/a\\b', '/a/b'), 'a backslash is a letter here');
  assert.ok(samePath('C:\\Users\\a\\.geniuz', 'c:/users/A/.geniuz/'));
  assert.ok(samePath('\\\\server\\share\\g', '//SERVER/share/g\\'));
  assert.ok(!samePath('C:\\Users\\a\\.geniuz', 'D:\\Users\\a\\.geniuz'));
});

const app = (name, open, older = 0, unsure = 0, older_in = []) => ({ name, open, older, unsure, older_in });
const there = { configured: true, hasGeniuz: true };

test('each kind of AI app has a row, and nothing needs doing when all is well', () => {
  assert.deepEqual(ofApps({ apps: [] }, there), { needs: [], rows: [{ label: 'Claude Desktop', says: 'Connected', state: 'ok' }] });
  const { needs, rows } = ofApps({ apps: [app(null, 1), app('Cursor', 1), app('Claude Code', 7), app('Claude Desktop', 1), app('Codex', 1)] }, there);
  assert.deepEqual(needs, []);
  assert.deepEqual(rows.map((r) => `${r.label}: ${r.says} [${r.state}]`),
    ['Claude Desktop: Connected [ok]', 'Claude Code: 7 open sessions [ok]', 'Codex: 1 open session [ok]', 'Cursor: Connected [ok]', 'Other AI apps: 1 connected [ok]']);
});

test('sessions of Claude Code are not asked for again', () => {
  const says = (...a) => { const { needs, rows } = ofApps({ apps: [app('Claude Code', ...a)] }, there); assert.deepEqual(needs, []); assert.equal(rows[1].state, 'ok'); return rows[1]; };
  assert.equal(says(7, 6).says, '7 open sessions \u00b7 6 get the new version when next opened');
  assert.equal(says(6, 6).says, '6 open sessions \u00b7 each gets the new version when next opened');
  assert.equal(says(1, 1).says, '1 open session \u00b7 gets the new version when next opened');
  assert.equal(says(3, 0, 1, ['garden']).title, 'Opened before the last update: garden');
});

test('an app that is opened once and left is asked for', () => {
  const { needs, rows } = ofApps({ apps: [app('Claude Desktop', 1, 1), app('Cursor', 1, 0, 1)] }, there, true);
  assert.deepEqual(rows.map((r) => r.state), ['warn', 'warn']);
  assert.equal(rows[0].says, 'Connected, on the older Geniuz until it is opened again');
  assert.match(needs[0].says, /^Claude Desktop is still using the older Geniuz\. Quit it and open it again when it suits you\. If its icon stays in the Dock/);
  assert.match(needs[1].says, /^Cursor may still be using the older Geniuz\./);
  const elsewhere = ofApps({ apps: [app('Claude Desktop', 1, 1)] }, there).needs[0].says;
  assert.ok(!/Dock/.test(elsewhere), 'the Dock is the Mac\u2019s');
  assert.match(elsewhere, /Closing its window can leave it running: quit it from its icon in the tray\.$/);
});

test('an app on the older Geniuz is explained by when it was opened and when Geniuz was updated', () => {
  const now = new Date(2026, 11, 23, 15, 0);
  const at = (...a) => new Date(2026, 11, ...a).getTime() / 1000;
  const says = (opened, updated, sure = true, locale = 'en-GB') => whyOlder('Claude Desktop', { opened, updated }, sure, now, locale);
  assert.equal(says(at(23, 12, 51, 10), at(23, 12, 52, 25)), 'Claude Desktop has been open since 12:51. Geniuz was updated at 12:52, so it is still using the older one.');
  assert.match(says(at(23, 12, 51), at(23, 12, 52), true, 'en-US'), /open since 12:51.PM\. Geniuz was updated at 12:52.PM/);
  assert.equal(says(at(23, 12, 52, 2), at(23, 12, 52, 40)), 'Claude Desktop was opened just before Geniuz was updated at 12:52, so it is still using the older one.');
  assert.equal(says(at(21, 9, 5), at(23, 12, 52), false), 'Claude Desktop has been open since 21 Dec at 9:05. Geniuz was updated at 12:52, so it may still be using the older one.');
  assert.equal(says(at(21, 9, 5), at(22, 9, 5)), 'Claude Desktop has been open since 21 Dec at 9:05. Geniuz was updated on 22 Dec at 9:05, so it is still using the older one.');
  assert.match(says(new Date(2025, 11, 31, 9, 5).getTime() / 1000, at(23, 9, 5)), /since 31 Dec 2025 at 9:05\./);
  assert.equal(whyOlder('Cursor', undefined, false), 'Cursor may still be using the older Geniuz.', 'no time is guessed');
  // On the page: of the app they were read for, and no other.
  const { needs } = ofApps({ apps: [app('Claude Desktop', 1, 1), app('Cursor', 1, 1)], late: [{ app: 'Claude Desktop', opened: at(20, 1), updated: at(20, 2) }] }, there);
  assert.match(needs[0].says, /^Claude Desktop has been open since .* so it is still using the older one\. Quit it and open it again when it suits you\./);
  assert.match(needs[1].says, /^Cursor is still using the older Geniuz\. Quit it/);
});

test('Claude Desktop is told from its settings, open or not', () => {
  const row = (claude, servers = { apps: [] }) => { const r = ofApps(servers, claude).rows[0]; return `${r.says} [${r.state}]`; };
  assert.equal(row({ configured: true, hasGeniuz: false }), 'Not connected: Geniuz is not in its settings [warn]');
  assert.equal(row({ configured: false }), 'No Claude Desktop settings found [none]');
  assert.equal(row({ configured: null }), '\u2014 [plain]');
  assert.equal(row(there, null), 'Connected [ok]', 'where the programs running can\u2019t be read');
});

test('where the command itself is older, that is what is said', () => {
  const { needs, rows } = ofApps({ apps: [app('Claude Desktop', 1, 1), app('Claude Code', 2, 2)], command: '5.3.0' }, there);
  assert.equal(needs.length, 1);
  assert.deepEqual(rows.map((r) => r.says), ['Connected', '2 open sessions', '5.3.0, older than this window'], 'opening them again would change nothing');
  assert.match(needs[0].says, /^The geniuz command is 5\.3\.0, older than this window\..*install script/);
  assert.equal(rows.at(-1).state, 'warn');
});

test('Status looks again at how many memories wait while any do, and only then', async () => {
  const servers = { apps: [] };
  const model = { state: 'ready' };
  let found = 1;
  let read = 0;
  const api = { serversRunning: async () => servers, searchModel: async () => model, getStatus: async () => { read += 1; return { memory_count: 4, embedding_count: found }; } };
  const drawn = asItIs(servers, model, 3);
  assert.equal(await lookAgain(api, 3), drawn, 'nothing has changed');
  found = 2;
  assert.notEqual(await lookAgain(api, 3), drawn, 'one more is ready');
  found = 4;
  assert.equal(await lookAgain(api, 3), asItIs(servers, model, 0), 'all are');
  assert.equal(read, 3);
  assert.equal(await lookAgain(api, 0), asItIs(servers, model, 0));
  assert.equal(read, 3, 'none waited, so it wasn\u2019t read');
  assert.notEqual(await lookAgain({ ...api, searchModel: async () => ({ state: 'fetching' }) }, 0), asItIs(servers, model, 0));
  assert.equal(await lookAgain({ ...api, getStatus: async () => { throw new Error('no'); } }, 3), null);
});
