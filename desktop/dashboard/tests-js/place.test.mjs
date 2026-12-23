// Run from the repository root:  node --test desktop/dashboard/tests-js/*.test.mjs
//
// Where the dashboard draws a page (frontend/src/place.js): a page that was left before
// it had drawn must not draw over the page asked for after it.

import test from 'node:test';
import assert from 'node:assert/strict';
import { pageDrawer } from '../frontend/src/place.js';

// The least of a window these need: something that holds one place, and places that
// hold what a page drew.
const windowOf = () => {
  const host = { held: [], replaceChildren(...nodes) { this.held = nodes; } };
  const made = [];
  const makePlace = () => { const place = { shows: null }; made.push(place); return place; };
  return { host, made, makePlace, showing: () => host.held.map((p) => p.shows) };
};

// A page that reads before it draws; `ready()` lets its reading finish.
const slowPage = (name) => {
  let ready;
  const read = new Promise((done) => { ready = done; });
  const mount = async (place) => {
    place.shows = `reading ${name}`;
    await read;
    place.shows = name;
  };
  return { mount, ready };
};

test('a page left before it had drawn does not draw over the page asked for after it', async () => {
  const w = windowOf();
  const pages = pageDrawer(w.host, w.makePlace);
  const memories = slowPage('Memories');
  const status = slowPage('Status');

  const first = pages.draw('recent', memories.mount);
  assert.deepEqual(w.showing(), ['reading Memories']);
  const second = pages.draw('status', status.mount);
  assert.deepEqual(w.showing(), ['reading Status']);

  // The page asked for last finishes first, then the one that was left.
  status.ready();
  await second;
  assert.deepEqual(w.showing(), ['Status']);
  memories.ready();
  await first;
  assert.deepEqual(w.showing(), ['Status'], 'the page that was left drew into a place no longer in the window');
  assert.equal(w.made[0].shows, 'Memories', 'it did draw, where nobody sees it');
});

test('in the other order too: the page that was left finishing first changes nothing', async () => {
  const w = windowOf();
  const pages = pageDrawer(w.host, w.makePlace);
  const memories = slowPage('Memories');
  const status = slowPage('Status');
  const first = pages.draw('recent', memories.mount);
  const second = pages.draw('status', status.mount);
  memories.ready();
  await first;
  assert.deepEqual(w.showing(), ['reading Status']);
  status.ready();
  await second;
  assert.deepEqual(w.showing(), ['Status']);
});

test('the place is in the window before the page starts, and each draw gets a new one', async () => {
  const w = windowOf();
  const pages = pageDrawer(w.host, w.makePlace);
  const seen = [];
  const mount = (place) => { seen.push(w.host.held.includes(place)); };
  await pages.draw('find', mount);
  await pages.draw('status', mount);
  assert.deepEqual(seen, [true, true]);
  assert.equal(w.made.length, 2);
  assert.notEqual(w.made[0], w.made[1]);
  assert.deepEqual(w.host.held, [w.made[1]], 'only the newest place is in the window');
});

test('the page drawn last is not drawn again, until it is forgotten', async () => {
  const w = windowOf();
  const pages = pageDrawer(w.host, w.makePlace);
  let drawn = 0;
  const mount = (place) => { drawn += 1; place.shows = `drawn ${drawn}`; };
  assert.equal(await pages.draw('recent|desc', mount), true);
  assert.equal(await pages.draw('recent|desc', mount), false);
  assert.equal(drawn, 1);
  assert.equal(await pages.draw('recent|asc', mount), true, 'another order is another page');
  assert.equal(await pages.draw('recent|desc', mount), true);
  pages.forget();
  assert.equal(await pages.draw('recent|desc', mount), true, 'Refresh draws the same page again');
  assert.equal(drawn, 4);
  assert.deepEqual(w.showing(), ['drawn 4']);
});

// ---- keepLast: the page on screen stays until the next has drawn -------------------

test('with keepLast the page on screen stays until the next one has drawn, then they change places', async () => {
  const w = windowOf();
  const pages = pageDrawer(w.host, w.makePlace);
  await pages.draw('recent|garden', (place) => { place.shows = 'Garden'; });
  assert.deepEqual(w.showing(), ['Garden']);

  const workshop = slowPage('Workshop');
  const drawing = pages.draw('recent|workshop', workshop.mount, { keepLast: true });
  const [garden, coming] = w.host.held;
  assert.equal(garden.shows, 'Garden', 'the list that was there is still there');
  assert.notEqual(garden.hidden, true);
  assert.equal(garden.inert, true, 'and takes no clicks: it is on its way out');
  assert.equal(coming.hidden, true, 'the next is in the window, out of sight, while it is drawn');
  assert.equal(coming.shows, 'reading Workshop');

  workshop.ready();
  await drawing;
  assert.deepEqual(w.showing(), ['Workshop']);
  assert.equal(w.host.held[0].hidden, false);
  assert.notEqual(w.host.held[0].inert, true);
});

test('with keepLast and nothing on screen yet, the page is drawn the plain way', async () => {
  const w = windowOf();
  const pages = pageDrawer(w.host, w.makePlace);
  const first = slowPage('Garden');
  const drawing = pages.draw('recent|garden', first.mount, { keepLast: true });
  assert.deepEqual(w.showing(), ['reading Garden'], 'there is nothing to keep, so it shows as it loads');
  first.ready();
  await drawing;
  assert.deepEqual(w.showing(), ['Garden']);
});

test('a folder chosen while another is still being drawn out of sight takes its place', async () => {
  const w = windowOf();
  const pages = pageDrawer(w.host, w.makePlace);
  await pages.draw('recent|garden', (place) => { place.shows = 'Garden'; });
  const workshop = slowPage('Workshop');
  const notes = slowPage('Notes');
  const first = pages.draw('recent|workshop', workshop.mount, { keepLast: true });
  const second = pages.draw('recent|notes', notes.mount, { keepLast: true });
  assert.deepEqual(w.host.held.map((p) => p.shows), ['Garden', 'reading Notes'], 'the one given up is no longer in the window');

  // The one given up finishes first, and changes nothing.
  workshop.ready();
  await first;
  assert.deepEqual(w.host.held.map((p) => p.shows), ['Garden', 'reading Notes']);
  notes.ready();
  await second;
  assert.deepEqual(w.showing(), ['Notes']);
});

test('a page asked for the plain way while one is drawn out of sight wins, and the other never shows', async () => {
  const w = windowOf();
  const pages = pageDrawer(w.host, w.makePlace);
  await pages.draw('recent|garden', (place) => { place.shows = 'Garden'; });
  const workshop = slowPage('Workshop');
  const kept = pages.draw('recent|workshop', workshop.mount, { keepLast: true });
  await pages.draw('status', (place) => { place.shows = 'Status'; });
  assert.deepEqual(w.showing(), ['Status']);
  workshop.ready();
  await kept;
  assert.deepEqual(w.showing(), ['Status'], 'the folder left behind does not come up over the page asked for since');

  // And the next kept draw keeps Status, the page now on screen.
  const notes = slowPage('Notes');
  const next = pages.draw('recent|notes', notes.mount, { keepLast: true });
  assert.deepEqual(w.host.held.map((p) => p.shows), ['Status', 'reading Notes']);
  notes.ready();
  await next;
  assert.deepEqual(w.showing(), ['Notes']);
});

test('a kept draw whose page fails still takes its place, so the failure is seen', async () => {
  const w = windowOf();
  const pages = pageDrawer(w.host, w.makePlace);
  await pages.draw('recent|garden', (place) => { place.shows = 'Garden'; });
  await assert.rejects(pages.draw('recent|workshop', (place) => {
    place.shows = 'what went wrong';
    throw new Error('the folder could not be read');
  }, { keepLast: true }));
  assert.deepEqual(w.showing(), ['what went wrong']);
  assert.equal(w.host.held[0].hidden, false);
});
