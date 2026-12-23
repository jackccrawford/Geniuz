// surfaces/lately.js — what was kept lately, in every folder together.
//
// A folder's page shows one folder. This page is for the question asked on opening
// the window: what has been kept since I last looked? Memories from all the folders
// in one list, newest first, by day; inside a day, those that follow one another in
// one folder stand under that folder's face and name. New marks what was kept since
// this page was last looked at. A memory opens where it is; a folder's name goes to
// that folder.
//
// The program reads the folders newest first and opens only those that can hold
// something newer than what it has found (see `newest_across` in the core).

import * as api from '../api.js';
import * as fmt from '../format.js';
import * as su from '../stream-ui.js';
import { getState } from '../store.js';
import { openMemory } from '../components/memoryModal.js';
import { faceTile } from '../face.js';
import { welcomePage } from '../components/noFolders.js';
import { endOfDay } from '../days.js';
import { daysMosaic, unreadWords } from '../components/daysMosaic.js';
import { foldRun, groupLately, latelyCounts, newestOf, openingWords, pageAfter, withNextPage } from '../lately.js';
import { readSeen, thisLook, writeSeen } from '../whatsNew.js';

const PAGE = 40;

const el = (tag, className, text) => {
  const e = document.createElement(tag);
  if (className) e.className = className;
  if (text != null) e.textContent = text;
  return e;
};

/** "at 4:12 PM", "yesterday", "on Saturday, December 19": when the page was last looked at. */
function whenLooked(looked) {
  const d = looked ? new Date(looked) : null;
  if (!d || Number.isNaN(d.getTime())) return 'last';
  const start = (x) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const days = Math.round((start(new Date()) - start(d)) / 86400000);
  if (days <= 0) return `at ${d.toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' })}`;
  if (days === 1) return 'yesterday';
  const opts = { weekday: 'long', month: 'long', day: 'numeric' };
  if (d.getFullYear() !== new Date().getFullYear()) opts.year = 'numeric';
  return `on ${d.toLocaleDateString(undefined, opts)}`;
}

export async function mount(container) {
  if (getState().noFolders) { container.replaceChildren(welcomePage()); return; }
  const root = el('main', 'main lately-page');
  const header = el('header', 'main-header');
  const titles = el('div', 'main-header__titles');
  titles.appendChild(el('h1', 'main-header__title', 'Lately'));
  // A memory is kept in a folder. With one there is no question which, and this is the page
  // someone new starts on; with more, it is asked for on the folder's own page.
  const all = getState().folders?.folders || [];
  if (all.length === 1) {
    const keep = el('button', 'btn btn--primary folder-keep', 'Keep something\u2026');
    keep.type = 'button';
    keep.title = `Keep something in ${all[0].name}`;
    keep.addEventListener('click', () => document.dispatchEvent(new CustomEvent('geniuz:keep', { detail: all[0].uuid })));
    titles.appendChild(keep);
  }
  header.appendChild(titles);
  header.appendChild(el('p', 'folder-description', 'What has been kept in every folder, newest first.'));
  const sub = el('p', 'main-header__sub', ' ');
  header.appendChild(sub);
  root.appendChild(header);

  // The band that stays put: memories kept while this page is open are said here, and
  // nothing in the list moves until they are asked for.
  const controls = el('div', 'list-controls lately-controls');
  const newWrap = el('span', 'list-controls__new');
  newWrap.setAttribute('role', 'status');
  const newBtn = el('button', 'new-memories');
  newBtn.type = 'button';
  newBtn.hidden = true;
  newWrap.appendChild(newBtn);
  controls.appendChild(newWrap);
  // Where the count stands while the list starts from a day: one takes the other's place,
  // so the tile just pressed stays under the pointer.
  const backWrap = el('p', 'main-header__sub lately-back');
  backWrap.hidden = true;
  const backSays = el('span', '');
  backSays.setAttribute('role', 'status');
  const backBtn = el('button', 'lately-back__btn', 'Back to now');
  backBtn.type = 'button';
  backBtn.addEventListener('click', async () => {
    const went = await draw(false, null);
    // The button is gone, so the cursor goes to the tiles, unless it has been put
    // somewhere else meanwhile.
    if (went === 'drawn' && [document.body, backBtn, null].includes(document.activeElement)) mosaic.focus();
  });
  backWrap.append(backSays, backBtn);
  header.appendChild(backWrap);
  root.appendChild(controls);

  const body = el('div', 'main-body');
  root.appendChild(body);

  // The mosaic of days, dark from the start and lit when the days have been read, so
  // nothing below it moves. A day pressed is where the list starts from.
  const mosaic = daysMosaic((day) => draw(false, from === day ? null : day));
  const listEl = el('div', '');
  body.append(mosaic.root, listEl);
  let from = null; // the day the list on the page starts from, or null for now
  const lightDays = () => api.keptByDay().then((days) => { if (root.isConnected) mosaic.light(days?.days || [], days?.unread || 0); })
    .catch((e) => console.error('[geniuz] reading the days failed:', e));
  container.replaceChildren(root);

  // What was seen the last time this page was looked at, and when that was. Kept on
  // this computer; without it (a first look, or storage that can't be used) nothing is
  // marked as new.
  // The window loaded again is the same look.
  let { seen: seenBefore, looked } = thisLook().resume() || readSeen();

  // What is on the page, newest first: a page of the newest, and each page asked for
  // after it. A page costs the same however far down the list it is.
  let loaded = [];
  let more = false;
  let drawnTotal = null;
  let countedLast = null; // how many memories there were when the new ones were last counted
  // The memories of the long runs that have been opened: a run grows when a memory is
  // kept, or an earlier page is read, and is still the one that was opened.
  const opened = new Set();
  // Counts the reads, so that of two under way only the last one asked for is drawn: the
  // earlier one read on from a list that is no longer there.
  let reads = 0;
  const folderOf = (uuid) => (getState().folders?.folders || []).find((f) => f.uuid === uuid);

  /**
   * Read the newest and draw them, or those from `day` back, or (with `further`) read on
   * from where the list ends. The page is of `day` only once its memories are here.
   * Answers 'drawn', 'failed' when it couldn't be read, or 'left' when a later read took its place.
   */
  async function draw(further = false, day = from) {
    const mine = (reads += 1);
    // A day far back can take a second: the list on the page is on its way out meanwhile.
    const leaving = (on) => { listEl.classList.toggle('is-leaving', on); listEl.inert = on; };
    if (!further) leaving(true);
    let lately;
    try {
      lately = await api.recentEverywhere(PAGE, further ? pageAfter(loaded) : day ? { at: endOfDay(day), shown: [] } : null);
    } catch (e) {
      console.error('[geniuz] reading what was kept lately failed:', e);
      // A list already on the page stays.
      if (mine === reads) leaving(false);
      if (mine === reads && !further && loaded.length) mosaic.failed();
      if (mine === reads && !loaded.length) listEl.replaceChildren(el('div', 'surface-empty', `Couldn't read the folders: ${e?.message || e}`));
      return mine === reads ? 'failed' : 'left';
    }
    if (!root.isConnected || mine !== reads) return 'left';
    leaving(false);
    if (!further) {
      from = day;
      mosaic.drawn(from);
      // The newest are on the page, so today's tile says so too.
      if (!from) lightDays();
    }
    const got = lately?.memories || [];
    const before = loaded.length;
    // What was asked for is not folded away: the run the list ended in is opened.
    if (further && loaded.length) opened.add(loaded.at(-1).uuid);
    // From a day back, the count of everything says nothing of where the list ends.
    const mayGoOn = from ? got.length >= PAGE : null;
    loaded = further ? withNextPage(loaded, got) : got;
    // Nothing came that was not already here: the list has reached its end, whatever the count says.
    more = (mayGoOn ?? loaded.length < (lately?.total || 0)) && (!further || loaded.length > before);
    if (!further && !from) { drawnTotal = lately?.total ?? 0; countedLast = null; }
    const { days, fresh } = groupLately(loaded, seenBefore, su.dayKey);

    const line = latelyCounts(lately?.total || 0, lately?.folders || 0, fmt.number);
    const missed = lately?.unread ? ` · ${unreadWords(lately.unread)}` : '';
    const say = (n) => { sub.textContent = `${line}${n ? ` · ${fmt.number(n)} new since you looked ${whenLooked(looked)}` : ''}${missed}`; };
    say(fresh);
    // When everything read so far is new, there may be more that are.
    if (fresh && fresh === loaded.length && more && !from) {
      api.keptAfter(seenBefore).then((n) => { if (mine === reads && n > fresh) say(n); }).catch(() => {});
    }
    backWrap.hidden = !from;
    sub.hidden = !!from;
    if (from) backSays.textContent = `From ${su.dayLabel(endOfDay(from))} back${missed}`;

    mosaic.root.hidden = !(lately?.total);
    if (!loaded.length) {
      const empty = el('div', 'surface-empty');
      empty.appendChild(el('p', 'folder-welcome__title', from ? 'Nothing was kept that early.' : 'Nothing has been kept yet.'));
      // Looked at, with nothing there: whatever is kept from now on is new.
      if (!from && !lately?.unread) sawUpTo(new Date().toISOString().slice(0, 19).replace('T', ' '));
      if (!from) empty.appendChild(el('p', '', 'What is kept in any folder shows here, newest first.'));
      listEl.replaceChildren(empty);
      return 'drawn';
    }

    const stream = el('div', 'stream lately');
    for (const day of days) {
      const sep = el('div', 's-day');
      sep.appendChild(el('span', '', su.dayLabel(day.at)));
      sep.classList.toggle('is-today', su.dayLabel(day.at) === 'Today');
      stream.appendChild(sep);
      for (const run of day.runs) {
        const folder = folderOf(run.folder) || { uuid: run.folder, name: run.items[0].folder_name || 'A folder' };
        const group = el('section', 'lately-run');
        const head = el('button', 'lately-folder');
        head.type = 'button';
        head.title = `Show ${folder.name}`;
        const gutter = el('span', 'lately-folder__gutter');
        gutter.appendChild(faceTile(folder, 'lately-folder__face'));
        head.append(gutter, el('span', 'lately-folder__name', folder.name));
        head.addEventListener('click', () => document.dispatchEvent(new CustomEvent('geniuz:show-folder', { detail: run.folder })));
        group.appendChild(head);
        fillRun(group, run, folder.name, more && run === days.at(-1).runs.at(-1));
        stream.appendChild(group);
      }
    }
    if (more) {
      const earlier = el('button', 'btn btn--ghost lately-more', 'Show earlier ones');
      earlier.type = 'button';
      earlier.addEventListener('click', async () => {
        earlier.disabled = true;
        const at = body.scrollTop;
        const went = await draw(true);
        if (went === 'drawn') body.scrollTop = at;
        // Whatever happened, a button still on the page can be pressed again.
        earlier.disabled = false;
        if (went === 'failed') earlier.textContent = 'Couldn\u2019t read them. Try again';
      });
      stream.appendChild(earlier);
    }
    listEl.replaceChildren(stream);
    if (!further && !from) newBtn.hidden = true;

    // What is on the page now is what the next look will count as seen.
    // Older days, looked at from the mosaic, say nothing of what is new.
    const newest = from ? null : newestOf(loaded);
    if (newest) sawUpTo(newest);
    return 'drawn';
  }

  /** This look has shown everything up to `at`: the next one marks what comes after it. */
  function sawUpTo(at) {
    writeSeen(at);
    // The sidebar's dots are of the same look. After a first one, what comes next is new.
    thisLook().lookedAt(seenBefore || at, looked);
    document.dispatchEvent(new CustomEvent('geniuz:looked'));
  }

  /** A run's rows; of a long one the newest few, and a button for the rest, which opens it where it stands. */
  function fillRun(group, run, name, endsList) {
    const { shown, rest, restNew } = foldRun(run.items, run.items.some((m) => opened.has(m.uuid)));
    for (const m of shown) group.appendChild(row(m));
    if (!rest) return;
    // The run the list ends in may go on past what has been read.
    const says = `${fmt.number(rest)}${endsList ? ' or more' : ' more'}${restNew ? `, ${restNew === rest ? 'all' : fmt.number(restNew)} new` : ''}`;
    const btn = el('button', 'lately-rest', says);
    btn.type = 'button';
    btn.setAttribute('aria-label', `Show ${says}, in ${name}`);
    btn.addEventListener('click', () => {
      for (const m of run.items) opened.add(m.uuid);
      const rows = run.items.slice(shown.length).map(row);
      btn.replaceWith(...rows);
      rows[0].focus({ preventScroll: true });
    });
    group.appendChild(btn);
  }

  function row(m) {
    const r = el('div', `smsg lately-row${m.isNew ? ' is-new' : ''}`);
    r.setAttribute('role', 'button');
    r.tabIndex = 0;
    const gutter = el('div', 'smsg__gutter');
    const main = el('div', 'lately-row__main');
    const head = el('div', 'smsg__head');
    head.appendChild(el('span', 'smsg__gist', m.gist || '(no gist)'));
    if (m.images) {
      // The same mark as on a folder's page: a small picture, with a count past one.
      const pics = el('span', 'smsg__images');
      const says = m.images === 1 ? 'Has an image' : `Has ${Number(m.images)} images`;
      pics.setAttribute('role', 'img');
      pics.setAttribute('aria-label', says);
      pics.title = says;
      pics.innerHTML = '<svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true"><rect x="1.5" y="2.5" width="13" height="11" rx="2" fill="none" stroke="currentColor" stroke-width="1.3"/><circle cx="5.3" cy="6.2" r="1.2" fill="currentColor"/><path d="M2.5 12 6.4 8.4l2.4 2.1 2-1.9 2.7 2.6" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/></svg>';
      if (m.images > 1) pics.appendChild(el('span', '', String(Number(m.images))));
      head.appendChild(pics);
    }
    if (m.isNew) {
      const tag = el('span', 'new-tag lately-row__new', 'New');
      tag.title = 'Kept since you last looked';
      head.appendChild(tag);
    }
    const time = el('time', '', su.timeShort(m.created_at));
    time.title = su.timeFull(m.created_at);
    head.appendChild(time);
    main.appendChild(head);
    const words = openingWords(su.bodyAfterGist(m.content, m.gist), m.gist);
    if (words) main.appendChild(el('div', 'smsg__text lately-row__text', words));
    r.append(gutter, main);
    const open = () => openMemory(m.uuid, { folder: m.folder });
    r.addEventListener('click', open);
    r.addEventListener('keydown', (ev) => {
      if (ev.key === 'Enter' || ev.key === ' ') { ev.preventDefault(); open(); }
    });
    return r;
  }

  // Memories kept while this page is open: said in the band, and shown when asked for.
  // Counted by the program, since a folder brought in or put back adds memories kept long ago.
  let asked = 0;
  const onCounts = async (ev) => {
    if (!root.isConnected) { document.removeEventListener('geniuz:folder-counts', onCounts); return; }
    if (drawnTotal == null) return;
    const now = (ev.detail || []).reduce((sum, f) => sum + (f.memories || 0), 0);
    if (now === (countedLast ?? drawnTotal)) return;
    const { seen } = readSeen();
    let more = now - drawnTotal;
    const mine = (asked += 1); // answers can come in another order than they were asked for
    if (seen) { try { more = await api.keptAfter(seen); } catch { return; } }
    if (mine !== asked || !root.isConnected || seen !== readSeen().seen) return;
    countedLast = now;
    if (more > 0) {
      newBtn.textContent = more === 1 ? 'One new memory · Show' : `${fmt.number(more)} new memories · Show`;
      newBtn.hidden = false;
    }
  };
  document.addEventListener('geniuz:folder-counts', onCounts);
  newBtn.addEventListener('click', async () => {
    // What was on the page is seen now; what arrives is new.
    const was = readSeen();
    if (was.seen) ({ seen: seenBefore, looked } = was);
    const went = await draw(false, null);
    if (went === 'drawn') body.scrollTop = 0;
    if (went === 'failed') newBtn.textContent = 'Couldn\u2019t read the new memories. Try again';
  });

  await draw();
}
