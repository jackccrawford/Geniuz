// daysMosaic.js — what was kept, day by day, as a mosaic: a tile for each day, lit by how
// much was kept on it. It stands at the top of Lately, for every folder together, and at
// the top of a folder's own page. A day pressed is where the list under it starts from.

import * as fmt from '../format.js';
import { mosaicOfDays, nextKept, dayName, dayOf, weeksToShow, spanWords, monthsUnder, weekBegins, daysBeside } from '../days.js';
import { TINTS, tintOf } from '../face.js';

const el = (tag, className, text) => {
  const e = document.createElement(tag);
  if (className) e.className = className;
  if (text != null) e.textContent = text;
  return e;
};

// As in styles.css: a tile and its gap, and the least the words beside the mosaic need.
const TILE_STEP = 16;
const WORDS_WIDE = 216;
// How long after one week the next is lit, and how long a tile takes, in milliseconds.
const LIT_APART = 14;
const LIT_TAKES = 420;

export const unreadWords = (n) => `${n === 1 ? 'one folder' : `${n} folders`} couldn't be read just now`;

/**
 * The last half year, or up to a year where it fits, as a mosaic: a tile for each day, in the colours of the mark. The
 * line beside it says what it holds, or the day under the pointer. `pressed` is told
 * the day that was pressed. `tint` is the colour it is drawn in, as a folder's face is.
 */
export function daysMosaic(pressed, { tint = '' } = {}) {
  const root = el('section', 'days');
  const colour = (name) => {
    const c = TINTS[tintOf(name)];
    root.classList.toggle('has-tint', !!c);
    if (c) for (const [prop, value] of [['--day-a', c.a], ['--day-b', c.b], ['--day-ground', c.ground], ['--day-most', c.sparks[0]]]) root.style.setProperty(prop, value);
  };
  colour(tint);
  root.setAttribute('aria-label', 'What was kept, day by day');
  const tiles = el('div', 'days__tiles');
  const months = el('div', 'days__months');
  months.setAttribute('aria-hidden', 'true');
  // Every other day of the week beside its row. Each tile says its own day.
  const begins = weekBegins();
  const week = el('div', 'days__week');
  week.setAttribute('aria-hidden', 'true');
  week.append(...daysBeside(begins).map(({ row, day }) => {
    // (The 4th of January 2026 was a Sunday.)
    const d = el('span', '', new Date(2026, 0, 4 + day, 12).toLocaleDateString(undefined, { weekday: 'short' }));
    d.style.gridRow = row + 1;
    return d;
  }));
  const grid = el('div', 'days__grid');
  grid.append(week, tiles, months);
  const says = el('div', 'days__says');
  says.setAttribute('role', 'status');
  const big = el('span', 'days__big');
  const small = el('span', 'days__small');
  says.append(big, small);
  root.append(grid, says);
  const longDay = (day) => dayOf(day).toLocaleDateString(undefined, { weekday: 'long', month: 'long', day: 'numeric' });
  const words = (n) => `${n === 0 ? 'Nothing' : fmt.number(n)}${n === 0 ? '' : n === 1 ? ' memory' : ' memories'}`;
  let made = null;
  let counted = null; // the days as they were last read, to lay out again at another width
  let weeks = 0;
  let missed = '';
  let failure = false; // said until the next list is drawn
  let chosen = null;
  const say = (cell) => {
    if (cell) { big.textContent = words(cell.count); small.textContent = longDay(cell.day); return; }
    if (failure) { big.textContent = 'Couldn\u2019t read it'; small.textContent = 'The list is as it was. Try again in a moment.'; return; }
    big.textContent = made ? words(made.total) : '\u00a0';
    small.textContent = made?.busiest ? `${spanWords(weeks)}. The busiest day was ${longDay(made.busiest.day)}, with ${fmt.number(made.busiest.count)}.` : made ? `${spanWords(weeks)}. Each square is a day, and lights up when something is kept.` : '';
    if (missed) small.textContent += ` (${missed})`;
  };
  const mark = (day) => {
    chosen = day;
    for (const t of tiles.querySelectorAll('.days__tile')) {
      const on = !!day && t.dataset.day === day;
      t.classList.toggle('is-chosen', on);
      if (t.tagName === 'BUTTON') t.setAttribute('aria-pressed', String(on));
    }
    say(day ? made?.weeks.flat().find((c) => c?.day === day) : null);
  };
  // How many weeks fit beside the words, or across the page where the words go under.
  const fits = () => {
    const style = getComputedStyle(root);
    const room = root.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
    const beside = style.flexDirection === 'column' ? 0 : WORDS_WIDE + (parseFloat(style.columnGap) || 0);
    return (room - beside - (tiles.offsetLeft - grid.offsetLeft) + 3) / TILE_STEP;
  };
  const draw = (days, first) => {
    const today = new Date();
    counted = days;
    weeks = weeksToShow(days, today, fits(), begins);
    const laid = mosaicOfDays(days || [], today, weeks, begins);
    made = days ? laid : null;
    const cells = laid.weeks.flat();
    months.replaceChildren(...monthsUnder(laid.weeks).map(({ week, date }) => {
      const m = el('span', '', date.toLocaleDateString(undefined, { month: 'short' }));
      m.style.gridColumnStart = week + 1;
      return m;
    }));
    const held = tiles.contains(document.activeElement) ? document.activeElement.dataset.day : null;
    tiles.replaceChildren(...cells.map((c, i) => {
      if (!c) return el('span', 'days__tile is-ahead');
      const t = el(c.count ? 'button' : 'span', `days__tile is-${c.level}`);
      t.dataset.day = c.day;
      if (c.day === dayName(today)) t.classList.add('is-today');
      t.dataset.at = i;
      if (c.count) {
        t.type = 'button';
        t.tabIndex = -1;
        t.setAttribute('aria-label', `${longDay(c.day)}, ${words(c.count)}`);
      }
      // Lit a week at a time, from the oldest.
      if (first) t.style.animationDelay = `${Math.floor(i / 7) * LIT_APART}ms`;
      return t;
    }));
    tiles.classList.toggle('is-lighting', first);
    // One tile takes the Tab key: the last day that holds something.
    const last = [...tiles.querySelectorAll('button')].at(-1);
    if (last) last.tabIndex = 0;
    mark(chosen);
    if (held) (tiles.querySelector(`button[data-day="${held}"]`) || last)?.focus();
  };
  const cellOf = (t) => (t?.dataset.at ? made?.weeks.flat()[Number(t.dataset.at)] : null);
  const back = () => say(chosen && !failure ? made?.weeks.flat().find((c) => c?.day === chosen) : null);
  tiles.addEventListener('mouseover', (ev) => { const c = cellOf(ev.target.closest('.days__tile')); if (c) say(c); });
  tiles.addEventListener('mouseleave', back);
  tiles.addEventListener('focusin', (ev) => { const c = cellOf(ev.target); if (c) say(c); });
  tiles.addEventListener('focusout', back);
  tiles.addEventListener('click', (ev) => { const t = ev.target.closest('button.days__tile'); if (t) pressed(t.dataset.day); });
  tiles.addEventListener('keydown', (ev) => {
    const step = { ArrowLeft: -1, ArrowUp: -1, ArrowRight: 1, ArrowDown: 1 }[ev.key];
    if (!step || !made || !ev.target.dataset.at) return;
    ev.preventDefault();
    const to = tiles.children[nextKept(made.weeks.flat(), Number(ev.target.dataset.at), step)];
    ev.target.tabIndex = -1;
    to.tabIndex = 0;
    to.focus();
  });
  // Lit once. The class is taken off when the last tile is lit, or before, if the mosaic is
  // about to be moved to another page: moved with it on, every tile would be lit again.
  const lit = () => tiles.classList.remove('is-lighting');
  draw(null, false);
  // Another width may hold more weeks, or fewer. A day pressed that is no longer among
  // them stays what the list starts from.
  new ResizeObserver(() => {
    if (!root.clientWidth || weeksToShow(counted, new Date(), fits(), begins) === weeks) return;
    draw(counted, false);
  }).observe(root);
  return { root, colour, drawn: (day) => { failure = false; mark(day); }, light: (days, unread, already = false) => { missed = unread ? unreadWords(unread) : ''; const first = !made && !already; draw(days, first); if (first) setTimeout(lit, weeks * LIT_APART + LIT_TAKES); }, lit,
    failed: () => { failure = true; say(null); },
    focus: (day) => (tiles.querySelector(`button[data-day="${day}"]`) || tiles.querySelector('button[tabindex="0"]'))?.focus({ preventScroll: true }) };
}
