// recent.js — home surface in Tool register.
//
// The header carries the two numbers a person uses: how many, and how lately.
// Memories render as dense rows grouped by Today / Yesterday / Earlier this
// week / Older. Click a row to open detail.
//
// Reference surface for the Tool register: parallel implementers of the other
// five surfaces should match this register (system font, dense layout, hairline
// dividers, hover at --bg-elevated, no decoration that doesn't earn its place).

import * as api from '../api.js';
import * as fmt from '../format.js';
import { navigate, getState, setState } from '../store.js';
import { openingWords } from '../lately.js';
import * as su from '../stream-ui.js';
import { openMemory } from '../components/memoryModal.js';
import { openFolderDialog } from '../components/folderDialog.js';
import { faceTile } from '../face.js';
import { welcomePage } from '../components/noFolders.js';
import { beforeDay, dayName, endOfDay } from '../days.js';
import { daysMosaic } from '../components/daysMosaic.js';
import { takeNewest, newLabel, steadyRead, onCount, nextFromDay, pagesRemain } from '../follow.js';

// Stops the last list's watchers when a new list is drawn, so a list that has been
// replaced holds nothing.
let stopThumbs = null;
let stopFollowing = null;
// The day the list was started from when its order was turned round: it stays that day.
let dayKept = null;

/**
 * `from`: the day the list starts from, pressed in the mosaic of days; null for its
 * beginning. `days`: the mosaic already on the page, which stays while the list under it
 * is read again.
 */
export async function mount(container, { from = null, days = null } = {}) {
  const again = !!days;
  const letGo = () => {
    if (stopThumbs) { stopThumbs(); stopThumbs = null; }
    if (stopFollowing) { stopFollowing(); stopFollowing = null; }
  };
  // (A list that is to be read again goes on until the new one is here.)
  if (!again) letGo();
  const press = days?.asked;
  if (getState().noFolders) {
    container.innerHTML = '';
    container.appendChild(welcomePage());
    return;
  }
  if (!again) container.innerHTML = `<div class="surface-loading">Loading your memory…</div>`;

  // A page at a time, so a folder of thousands is all reachable. The first page
  // is read in the chosen order, so oldest first starts at the oldest memory.
  const PAGE = 100;
  // The count and the page are two reads, and a memory can be kept between them: read
  // so that they agree (follow.js, steadyRead), or the rows would be numbered one out.
  // Every read this page makes names its folder. The window can go on to another
  // folder while this page is still reading (as it leaves, or before it is shown), and
  // a read of "the folder on screen" would then bring the next folder's memories and
  // put them under this one's name.
  const mine = (getState().folders?.folders || []).find((f) => f.current)?.uuid || null;
  // (Newest first, today back is now, and that list follows the folder.)
  if (!again && dayKept?.folder === mine && !(dayKept.day === dayName(new Date()) && (getState().sortDirection || 'desc') === 'desc')) from = dayKept.day;
  dayKept = null;
  const readStats = () => api.getFolderStats(mine);
  // How many memories stand before the first one listed: none, unless it starts from a day.
  let skipped = 0;
  const placeOfDay = async (asc) => {
    const { after, total } = await api.placeInFolder(mine, asc ? beforeDay(from) : endOfDay(from));
    return { before: asc ? total - after : after, total };
  };
  let stats, recent, kept;
  try {
    const asc = (getState().sortDirection || 'desc') === 'asc';
    const readPage = async () => {
      if (from) skipped = (await placeOfDay(asc)).before;
      return api.getRecentMemories(PAGE, skipped, asc, mine);
    };
    // Without its days the page is still the page.
    const [read, byDay] = await Promise.all([
      steadyRead(readStats, readPage),
      days ? null : api.keptByDayIn(mine).catch((e) => { console.error('[geniuz] reading the days failed:', e); return null; }),
    ]);
    stats = read.stats;
    recent = read.page;
    kept = byDay;
  } catch (e) {
    if (again) throw e; // the list on the page stays, and the mosaic says so
    container.innerHTML = `
      <main class="main">
        <div class="surface-error">
          <h2>Couldn't read your memory.</h2>
          <p>${escapeHtml(e?.message || String(e))}</p>
        </div>
      </main>
    `;
    return;
  }

  if (again) {
    // Another day pressed since, or another folder shown: this is no longer asked for.
    const now = (getState().folders?.folders || []).find((f) => f.current)?.uuid || null;
    if (press !== days.asked || now !== mine || !container.isConnected || container.closest('[inert]')) return;
    letGo();
  }

  const root = document.createElement('main');
  root.className = 'main';

  const direction = getState().sortDirection || 'desc';
  const oldestFirst = direction === 'asc';
  const folder = (getState().folders?.folders || []).find((f) => f.current);

  // Header
  const header = document.createElement('header');
  header.className = 'main-header';
  header.innerHTML = `
    <div class="main-header__titles${folder ? ' has-face' : ''}">
      ${folder ? '<button type="button" class="folder-face" data-action="choose-face" aria-haspopup="dialog" aria-expanded="false" aria-label="Change icon" title="Change the icon"></button>' : ''}
      <h1 class="main-header__title">${escapeHtml(folder?.name || 'Your memory')}</h1>
      ${folder ? `<button type="button" class="folder-edit" data-action="edit-folder" aria-label="Edit folder" title="Edit the name and description"><svg viewBox="0 0 16 16" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M11.2 2.3a1.6 1.6 0 0 1 2.3 2.3L5.6 12.5 2.5 13.5l1-3.1z"/><path d="M10 3.5l2.5 2.5"/></svg></button>` : ''}
      ${folder && recent?.length ? '<button type="button" class="btn btn--primary folder-keep" title="Keep something in this folder">Keep something\u2026</button>' : ''}
    </div>
    ${folder?.description ? `<p class="folder-description">${escapeHtml(folder.description)}</p>` : ''}
    <p class="main-header__sub">${escapeHtml(countsLine(stats))}</p>
  `;
  header.querySelector('[data-action="edit-folder"]')?.addEventListener('click', () => openFolderDialog(folder));
  // An empty folder says it in the middle of its page instead.
  header.querySelector('.folder-keep')?.addEventListener('click', () => {
    document.dispatchEvent(new CustomEvent('geniuz:keep', { detail: folder.uuid }));
  });
  // The folder's face, large: pressed, it opens the chooser (main.js), which finds the
  // folder as it is now, not as it was when this page was drawn.
  const faceButton = header.querySelector('[data-action="choose-face"]');
  if (faceButton) {
    faceButton.appendChild(faceTile(folder, 'folder-face__tile'));
    faceButton.addEventListener('click', () => {
      document.dispatchEvent(new CustomEvent('geniuz:choose-face', { detail: { uuid: folder.uuid, anchor: faceButton } }));
    });
  }
  root.appendChild(header);

  // Body — scrolls beneath the fixed header + stats.
  const body = document.createElement('div');
  body.className = 'main-body';
  root.appendChild(body);

  // Memory list — grouped by day-section
  if (!from && (!recent || recent.length === 0)) {
    const empty = document.createElement('div');
    empty.className = 'surface-empty';
    empty.innerHTML = `
      <p class="folder-welcome__title">${escapeHtml(folder?.name || 'This folder')} is empty.</p>
      ${folder?.description ? '' : '<p>What should whoever comes here next know? Say so in its description.</p>'}
      <div class="folder-welcome__actions">
        <button type="button" class="btn btn--primary" data-action="go-remember">Keep something here</button>
        ${folder?.description ? '' : '<button type="button" class="btn btn--ghost" data-action="edit-folder">Add a description</button>'}
      </div>
    `;
    empty.querySelector('[data-action="edit-folder"]')?.addEventListener('click', () => openFolderDialog(folder));
    const goBtn = empty.querySelector('[data-action="go-remember"]');
    if (goBtn) goBtn.addEventListener('click', () => document.dispatchEvent(new CustomEvent('geniuz:keep', { detail: folder?.uuid || null })));
    body.appendChild(empty);
    container.innerHTML = '';
    container.appendChild(root);
    // There is no list here to follow the folder with, so this page listens for its
    // first memory itself and is drawn again when it has one. Not under an open dialog
    // (its description being written): the next count, 15 seconds on, asks again.
    const onFirst = (ev) => {
      if (!root.isConnected) { document.removeEventListener('geniuz:folder-counts', onFirst); return; }
      // On its way out, while the next folder's page is drawn: the program now reads
      // that folder, and nothing more is read into this one.
      if (root.closest('[inert]')) return;
      const now = (ev.detail || []).find((f) => f.uuid === folder?.uuid)?.memories;
      if (now > 0 && !document.querySelector('dialog[open]')) mount(container);
    };
    document.addEventListener('geniuz:folder-counts', onFirst);
    stopFollowing = () => document.removeEventListener('geniuz:folder-counts', onFirst);
    return;
  }

  // List controls — sort toggle. Sits above the day-grouped list.
  const controls = document.createElement('div');
  controls.className = 'list-controls';
  const sortBtn = document.createElement('button');
  sortBtn.type = 'button';
  sortBtn.className = 'sort-toggle';
  const arrowDown = `<svg class="sort-toggle__icon" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M6 2v8"/><path d="M3 7l3 3 3-3"/></svg>`;
  const arrowUp   = `<svg class="sort-toggle__icon" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M6 10V2"/><path d="M3 5l3-3 3 3"/></svg>`;
  sortBtn.innerHTML = direction === 'desc'
    ? `${arrowDown}<span>Newest first</span>`
    : `${arrowUp}<span>Oldest first</span>`;
  sortBtn.addEventListener('click', () => {
    if (from) dayKept = { folder: mine, day: from };
    setState({ sortDirection: direction === 'desc' ? 'asc' : 'desc' });
  });
  controls.appendChild(sortBtn);
  // Memories kept since this list was drawn, while someone is reading it: said here,
  // in the band that stays put, so nothing in the list moves until they ask.
  const newWrap = document.createElement('span');
  newWrap.className = 'list-controls__new';
  newWrap.setAttribute('role', 'status');
  const newBtn = document.createElement('button');
  newBtn.type = 'button';
  newBtn.className = 'new-memories';
  newBtn.title = 'Show them';
  newBtn.hidden = true;
  newWrap.appendChild(newBtn);
  controls.appendChild(newWrap);
  // Fixed in the header band (inserted before the scroll body) so the sort
  // toggle stays put instead of sliding up under the stats when scrolling.
  root.insertBefore(controls, body);

  // Memory "number": the oldest is #1 and the newest is the total, whichever way
  // the list runs, so a memory keeps its number when the order flips. Pages
  // arrive in the order shown, so a memory's number follows from its position.
  let total = stats.total_memories ?? recent.length;
  const numberAt = (i) => (direction === 'asc' ? skipped + i + 1 : total - skipped - i);
  let loaded = recent;
  let served = skipped + recent.length;
  let more = recent.length === PAGE;

  // The stream, with threads as a tree, like a file manager's folders.
  // The top level holds memories that answer nothing on screen,
  // ordered by their thread's latest activity; a thread folds under its first
  // memory behind a disclosure arrow, and opening it draws the whole thread
  // as a tree that folds at every level. What is open stays open.
  // Keyed by the whole ID: two memories can share its first 8 characters.
  const idKey = (u) => String(u || '').toUpperCase();
  const parentOf = (m) => { const p = idKey(m.parent_uuid); return p && p !== idKey(m.uuid) ? p : null; };
  // Rebuilt whenever a page arrives: what's loaded, who answers whom, the top level.
  let numbered, byKey, kids, top, numOf;
  function index() {
    numbered = loaded.map((m, i) => ({ ...m, _num: numberAt(i) }));
    byKey = new Map(numbered.map((m) => [idKey(m.uuid), m]));
    kids = new Map();
    for (const m of numbered) {
      const p = parentOf(m);
      if (p && byKey.has(p)) {
        if (!kids.has(p)) kids.set(p, []);
        kids.get(p).push(m);
      }
    }
    top = numbered.filter((m) => !(parentOf(m) && byKey.has(parentOf(m))));
    top.sort((a, b) => (direction === 'asc' ? 1 : -1) * activity(a).localeCompare(activity(b)));
    numOf = new Map(numbered.map((m) => [idKey(m.uuid), m._num]));
  }
  const subtree = (k, seen = new Set()) => {
    if (seen.has(k)) return [];
    seen.add(k);
    const out = [];
    for (const c of kids.get(k) || []) out.push(c, ...subtree(idKey(c.uuid), seen));
    return out;
  };
  /** The day a thread stands under in the list: that of its newest memory, not always its own. */
  const dayUnder = (m) => su.dayKey(activity(m));
  const activity = (m) => [m, ...subtree(idKey(m.uuid))].reduce((a, x) => (x.created_at > a ? x.created_at : a), m.created_at);
  index();

  const OPEN_KEY = 'geniuz.tree.open';
  const open = (() => { try { return new Set(JSON.parse(localStorage.getItem(OPEN_KEY) || '[]')); } catch { return new Set(); } })();
  const saveOpen = () => { try { localStorage.setItem(OPEN_KEY, JSON.stringify([...open].slice(-300))); } catch { /* a convenience */ } };

  // The memories whose words are shown whole, here in the list: kept across redraws.
  const wholes = new Set();
  // What was cut short on the page, by memory: its words as written, and how they begin in a few lines.
  const cut = new Map();
  const card = (m, { depth = 0, here = false, count = 0, opened = false, under = dayUnder(m) } = {}) => {
    const text = su.bodyAfterGist(m.content, m.gist);
    const num = numOf.get(idKey(m.uuid));
    const whole = wholes.has(idKey(m.uuid));
    cut.set(idKey(m.uuid), { text, brief: openingWords(text, m.gist) });
    // The gist as written, nothing singled out. Its first words are the writer's, not a category.
    const head = `<span class="smsg__gist">${su.esc(m.gist || '(no gist)')}</span>`;
    const twisty = count || depth === 0 && parentOf(m)
      ? `<button type="button" class="stwisty${opened ? ' is-open' : ''}" data-twisty="${su.esc(m.uuid)}" aria-expanded="${opened}" aria-label="${opened ? 'Fold' : 'Open'} this thread"><svg viewBox="0 0 12 12" width="12" height="12" aria-hidden="true"><path d="M4 2.5 8 6 4 9.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg></button>`
      : `<span class="stwisty stwisty--leaf"></span>`;
    return `
      <article class="smsg${depth ? ' smsg--child' : ''}${here ? ' is-here' : ''}" data-uuid="${su.esc(m.uuid)}" tabindex="0">
        <div class="smsg__gutter">${twisty}${su.node(!!parentOf(m))}</div>
        <div class="smsg__body">
          <div class="smsg__head">${head}
            <time datetime="${su.esc(m.created_at)}" title="${su.esc(su.timeFull(m.created_at))}">${su.esc(su.timeUnder(m.created_at, under))}</time>
            ${m.images ? `<span class="smsg__images" role="img" aria-label="${m.images === 1 ? 'Has an image' : `Has ${Number(m.images)} images`}" title="${m.images === 1 ? 'Has an image' : `Has ${Number(m.images)} images`}"><svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true"><rect x="1.5" y="2.5" width="13" height="11" rx="2" fill="none" stroke="currentColor" stroke-width="1.3"/><circle cx="5.3" cy="6.2" r="1.2" fill="currentColor"/><path d="M2.5 12 6.4 8.4l2.4 2.1 2-1.9 2.7 2.6" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/></svg>${m.images > 1 ? `<span>${Number(m.images)}</span>` : ''}</span>` : ''}
            ${num ? `<span class="smsg__num" title="Memory ${num} of this folder, counting from the first">#${num}</span>` : ''}</div>
          ${depth === 0 && parentOf(m) ? `<div class="smsg__re">↳ part of a thread that began earlier</div>` : ''}
          ${text && text !== (m.gist || '').trim() ? `<div class="smsg__text${whole ? ' is-whole' : ''}">${su.renderText(text)}</div><button type="button" class="smsg__more" data-more="${su.esc(m.uuid)}" aria-expanded="${whole}"${whole ? '' : ' hidden'}>${whole ? 'Show less' : 'Read all'}</button>` : ''}
          ${(m.image_ids || []).length ? `<div class="smsg__thumbs">${m.image_ids.slice(0, 5).map((id) => `<img class="smsg__thumb" data-thumb="${su.esc(id)}" alt="">`).join('')}</div>` : ''}
          ${count && !opened ? `<button type="button" class="smsg__replies" data-twisty="${su.esc(m.uuid)}">${count} ${count === 1 ? 'reply' : 'replies'}</button>` : ''}
        </div>
      </article>`;
  };

  // A whole thread as a tree: children under their parent, oldest first.
  const treeHtml = (entries, rootKey, hereKey, depth, under) => {
    const ch = new Map();
    for (const e of entries) {
      const p = parentOf(e);
      if (!p) continue;
      if (!ch.has(p)) ch.set(p, []);
      ch.get(p).push(e);
    }
    const walk = (k, d, seen) => {
      if (seen.has(k)) return '';
      seen.add(k);
      const list = (ch.get(k) || []).slice().sort((a, b) => a.created_at.localeCompare(b.created_at));
      if (!list.length) return '';
      return `<div class="stree" style="--d:${d}">${list.map((c) => {
        const ck = idKey(c.uuid);
        const n = (ch.get(ck) || []).length;
        const isOpen = !n || open.has(ck) || ck === hereKey || descends(ck, hereKey);
        return `<div class="stree__node">${card(c, { under, depth: d, here: ck === hereKey, count: n, opened: isOpen && n > 0 })}${n && isOpen ? walk(ck, d + 1, seen) : ''}</div>`;
      }).join('')}</div>`;
    };
    const parents = new Map(entries.map((e) => [idKey(e.uuid), parentOf(e)]));
    const descends = (anc, k) => { let x = parents.get(k); const seen = new Set(); while (x && !seen.has(x)) { if (x === anc) return true; seen.add(x); x = parents.get(x); } return false; };
    return walk(rootKey, depth, new Set());
  };

  const stream = document.createElement('div');
  // A memory's images, shown small in its row, so a picture is seen without opening
  // anything (Jack, 11 Nov 2026: "really need some indicator that there is an image").
  // Each is fetched as its row nears the screen, once, and kept while this list stands:
  // a new visit asks again, so an image its owner replaced is not shown stale for long.
  // At most THUMBS_KEPT are held; the oldest goes first, so a long scroll through a big
  // folder doesn't hold every picture it passed (a row already drawn keeps its own).
  const THUMBS_KEPT = 120;
  const thumbs = new Map();
  const dropThumb = (img) => {
    const row = img.parentElement;
    img.remove(); // one that can't be had leaves no empty box,
    if (row && !row.children.length) row.remove(); // and a row of none leaves no gap
  };
  const fetchThumb = (img) => {
    const id = img.dataset.thumb;
    api.getImage(id, mine).then((url) => {
      thumbs.set(id, url);
      if (thumbs.size > THUMBS_KEPT) thumbs.delete(thumbs.keys().next().value);
      if (img.isConnected) img.src = url;
    }).catch(() => dropThumb(img));
  };
  const nearScreen = new IntersectionObserver((seen) => {
    for (const s of seen) if (s.isIntersecting) { nearScreen.unobserve(s.target); fetchThumb(s.target); }
  }, { root: body, rootMargin: '400px 0px' });
  const newRows = new MutationObserver(() => {
    for (const img of stream.querySelectorAll('img[data-thumb]:not([data-seen])')) {
      img.dataset.seen = '1';
      const have = thumbs.get(img.dataset.thumb);
      if (have) img.src = have; else nearScreen.observe(img);
    }
  });
  newRows.observe(stream, { childList: true, subtree: true });
  stopThumbs = () => { nearScreen.disconnect(); newRows.disconnect(); thumbs.clear(); };
  stream.className = 'stream';
  // The memory last read, kept across redraws (another page, a tree opening).
  let readUuid = null;
  const markRead = () => {
    if (!readUuid) return;
    for (const x of stream.querySelectorAll(`.smsg[data-uuid="${CSS.escape(readUuid)}"]`)) x.classList.add('is-read');
  };
  // What is on the page, by day and by thread: what it was drawn from, and its element.
  let drawn = new Map();
  /**
   * Bring the list on the page to what `top` says, and answer with the threads drawn anew.
   * A row that is as it was stays where it is, open tree, "Read all" and all: drawing the
   * whole list again for each page of 100 took a second and more once a couple of thousand
   * memories were on it.
   */
  function drawStream() {
    const wanted = [];
    const days = new Map();
    let lastDay = '';
    for (const m of top) {
      const when = activity(m);
      const day = su.dayKey(when);
      if (day !== lastDay) {
        const label = su.dayLabel(when);
        const html = `<div class="s-day${label === 'Today' ? ' is-today' : ''}"><span>${su.esc(label)}</span></div>`;
        // A day can come round twice: a few old memories hold their time in another form, and sort by it.
        const nth = (days.get(day) || 0) + 1;
        days.set(day, nth);
        wanted.push({ key: `day ${day} ${nth}`, from: html, html });
        lastDay = day;
      }
      const k = idKey(m.uuid);
      const count = subtree(k).length;
      // All that a row can change by while it is on the page: a memory's own words can't, and
      // an image can be lost.
      // (The number of replies counts for an open thread too: its tree is then out of date.)
      wanted.push({ key: k, from: [day, count, open.has(k), wholes.has(k), numOf.get(k), m.gist, m.images, ...(m.image_ids || [])].join('\n'), m, count });
    }
    const anew = wanted.filter((w) => {
      const was = drawn.get(w.key);
      if (was?.from !== w.from) return true;
      w.el = was.el;
      return false;
    });
    const made = document.createElement('template');
    // The key is a memory's whole ID, which is whatever text its folder's file holds:
    // escaped here, and in every selector that looks for it.
    made.innerHTML = anew.map(({ html, key, m, count }) => html
      ?? `<div class="s-thread" data-key="${su.esc(key)}">${card(m, { count, opened: open.has(key) })}<div class="s-thread__tree"></div></div>`).join('');
    [...made.content.children].forEach((el, n) => { anew[n].el = el; });
    const keep = new Set(wanted.map((w) => w.el));
    for (const { el } of drawn.values()) if (!keep.has(el)) el.remove();
    let at = stream.firstChild;
    for (const { el } of wanted) {
      if (el === at) at = at.nextSibling;
      else stream.insertBefore(el, at);
    }
    drawn = new Map(wanted.map((w) => [w.key, w]));
    markRead();
    return anew.filter((w) => w.m).map((w) => w.el);
  }
  /** After drawing: what is cut says so, and the threads that are open have their trees. */
  function settle(threads) {
    clampCheck(threads);
    for (const t of threads) if (open.has(t.dataset.key)) drawTree(t);
  }
  const atFirst = drawStream();

  async function drawTree(threadEl) {
    const k = threadEl.dataset.key;
    const host = threadEl.querySelector('.s-thread__tree');
    const m = byKey.get(k);
    if (!open.has(k)) { host.innerHTML = ''; return; }
    // Whether this draw belongs to an Expand all, decided now, not after the wait.
    const all = expandingAll;
    let entries;
    try {
      entries = await api.getThreadChain(m.uuid, 500, mine);
    } catch (e) {
      host.innerHTML = `<p class="s-tree-err">${su.esc(e)}</p>`;
      return;
    }
    // Folded while this was loading (Collapse all, or a click): stay folded.
    if (!open.has(k)) { host.innerHTML = ''; return; }
    for (const e of entries) if (!numOf.has(idKey(e.uuid))) e._num = null;
    // Expand all reaches every depth: open each reply that has replies of its own.
    if (all) {
      const parentsHere = new Set(entries.map(parentOf).filter(Boolean));
      for (const e of entries) if (parentsHere.has(idKey(e.uuid))) open.add(idKey(e.uuid));
    }
    const rootEntry = entries.find((e) => !parentOf(e) || !entries.some((x) => idKey(x.uuid) === parentOf(e))) || entries[0];
    const rootKey = idKey(rootEntry.uuid);
    if (rootKey === k) {
      host.innerHTML = treeHtml(entries, k, null, 1, dayUnder(m));
      markRead();
    } else {
      // A reply whose thread began earlier: the whole tree from its first
      // memory, this one marked where it sits.
      host.innerHTML = `<div class="stree" style="--d:1"><div class="stree__node">${card(rootEntry, { under: dayUnder(m), depth: 1, count: 1, opened: true })}${treeHtml(entries, rootKey, k, 2, dayUnder(m))}</div></div>`;
      markRead();
    }
    clampCheck(host);
  }

  function toggle(uuid) {
    const k = idKey(uuid);
    if (open.has(k)) open.delete(k); else open.add(k);
    saveOpen();
    const threadEl = stream.querySelector(`.s-thread[data-key="${CSS.escape(k)}"]`);
    if (threadEl) {
      const head = threadEl.querySelector(':scope > .smsg');
      head.outerHTML = card(byKey.get(k), { count: subtree(k).length, opened: open.has(k) });
      markRead();
      clampCheck(threadEl);
      drawTree(threadEl);
    } else {
      // A fold inside an open tree: redraw that tree.
      const owner = stream.querySelector(`.smsg[data-uuid="${CSS.escape(uuid)}"]`)?.closest('.s-thread');
      if (owner) drawTree(owner);
    }
  }

  // Expand all / Collapse all: every thread loaded on screen,
  // at every depth. Folding one afterwards still works, since what's open is
  // the same set a single fold changes.
  let expandingAll = false;
  async function setAll(openEverything) {
    const threads = [...stream.querySelectorAll('.s-thread')];
    if (openEverything) {
      for (const t of threads) if (subtree(t.dataset.key).length) open.add(t.dataset.key);
    } else {
      open.clear();
    }
    for (const t of threads) {
      const k = t.dataset.key;
      t.querySelector(':scope > .smsg').outerHTML = card(byKey.get(k), { count: subtree(k).length, opened: open.has(k) });
      markRead();
    }
    // Re-drawn cards start with "Read all" hidden; show it where text is cut.
    clampCheck(stream);
    expandingAll = openEverything;
    try {
      await Promise.all(threads.map((t) => drawTree(t)));
    } finally {
      expandingAll = false;
      saveOpen();
    }
  }
  // There from the start and shown once a thread is on screen: a reply that arrives
  // while the list is open can make the first one.
  const allBtns = [['Expand all', true], ['Collapse all', false]].map(([label, everything]) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'sort-toggle list-controls__all';
    b.textContent = label;
    b.addEventListener('click', () => setAll(everything));
    controls.appendChild(b);
    return b;
  });
  const showAllBtns = () => {
    const any = top.some((m) => subtree(idKey(m.uuid)).length);
    for (const b of allBtns) b.hidden = !any;
  };
  showAllBtns();

  // The memory last read stays marked, so closing the modal leaves you placed.
  function read(card) {
    for (const x of stream.querySelectorAll('.smsg.is-read')) x.classList.remove('is-read');
    card.classList.add('is-read');
    readUuid = card.dataset.uuid;
    // In this page's folder, named: pressed in the moment the window goes on to another
    // folder, it would otherwise be looked for there.
    openMemory(card.dataset.uuid, { folder: mine });
  }

  /** "Read all" opens a memory's words where they are; pressed again, it folds them. */
  function readWhole(btn) {
    const k = idKey(btn.dataset.more);
    // As the button pressed says it, and everywhere the memory is on the page: a reply
    // can stand in the list and again in its thread.
    const on = btn.getAttribute('aria-expanded') !== 'true';
    if (on) wholes.add(k); else wholes.delete(k);
    for (const b of stream.querySelectorAll('[data-more]')) {
      if (idKey(b.dataset.more) !== k) continue;
      b.previousElementSibling.classList.toggle('is-whole', on);
      b.previousElementSibling.innerHTML = su.renderText(on ? cut.get(k).text : cut.get(k).brief);
      b.textContent = on ? 'Show less' : 'Read all';
      b.setAttribute('aria-expanded', String(on));
      if (on) b.hidden = false;
    }
    // Folding a long one can leave the reader far below it.
    const row = btn.closest('.smsg');
    if (!on && row.getBoundingClientRect().top < body.getBoundingClientRect().top) row.scrollIntoView({ block: 'start' });
  }

  stream.addEventListener('click', (ev) => {
    const link = ev.target.closest('.slink');
    if (link) {
      ev.preventDefault();
      api.openLink(link.dataset.href).catch((e) => console.error(e));
      return;
    }
    const more = ev.target.closest('[data-more]');
    if (more) {
      readWhole(more);
      return;
    }
    const tw = ev.target.closest('[data-twisty]');
    if (tw) {
      ev.stopPropagation();
      toggle(tw.dataset.twisty);
      return;
    }
    const c = ev.target.closest('.smsg');
    // Selecting words to copy them is not asking to open the memory.
    if (c && !String(window.getSelection() || '')) read(c);
  });
  stream.addEventListener('keydown', (ev) => {
    const c = ev.target.closest('.smsg');
    if (!c) return;
    // Enter on a button or a link in the row is that button's.
    if (ev.key === 'Enter' && !ev.target.closest('button, a')) read(c);
    const tw = c.querySelector('[data-twisty]');
    if (tw && ((ev.key === 'ArrowRight' && tw.getAttribute('aria-expanded') === 'false') || (ev.key === 'ArrowLeft' && tw.getAttribute('aria-expanded') === 'true'))) {
      ev.preventDefault();
      toggle(tw.dataset.twisty);
    }
  });
  // The days of this folder, above its list, where there is more than one to go to.
  const pressDay = async (day, toTop = false) => {
    // Newest first, the list from today back is the list from now, which follows the folder.
    const to = days.from === day || (!oldestFirst && day === dayName(new Date())) ? null : day;
    const list = days.root.nextElementSibling;
    list?.classList.add('is-leaving');
    const asked = (days.asked = (days.asked || 0) + 1);
    try {
      await mount(days.root.closest('main')?.parentElement || container, { from: to, days });
      if (toTop && asked === days.asked) days.root.closest('.main-body').scrollTop = 0;
    } catch (e) {
      if (asked !== days.asked) return;
      console.error('[geniuz] reading the folder from a day failed:', e);
      list?.classList.remove('is-leaving');
      days.failed();
    }
  };
  if (!days && kept && new Set(kept.map((d) => d.date)).size > 1) {
    days = daysMosaic((day) => days.press(day), { tint: folder?.tint });
    days.light(kept, 0);
  }
  if (days) {
    // The one on the page now answers the press.
    days.press = pressDay;
    days.from = from;
  }
  let litFor = stats.total_memories;
  const relight = () => days && api.keptByDayIn(mine).then((d) => { if (root.isConnected) days.light(d, 0); }).catch(() => {});
  body.appendChild(stream);

  // "Read all" only where the clamp actually cut something. There, the few lines there is
  // room for go to words: not to an empty line, nor to the headline said again. A short
  // memory stands as it was written.
  function clampCheck(scope) {
    const scopes = Array.isArray(scope) ? scope : [scope];
    requestAnimationFrame(() => {
      // Measured all together, then written all together: by turns, each row would have the
      // whole list laid out again, and a long one stood still for a second and a half.
      const over = (t) => t.scrollHeight > t.clientHeight + 2;
      const rows = scopes.flatMap((x) => [...x.querySelectorAll('.smsg__text')]).filter((t) => t.nextElementSibling.hidden && over(t));
      const maybeWhole = [];
      for (const t of rows) {
        const more = t.nextElementSibling;
        more.hidden = false;
        const { text, brief } = cut.get(idKey(more.dataset.more));
        if (brief === text) continue;
        t.innerHTML = su.renderText(brief);
        // Only empty lines were left out: if the rest fits, there is nothing more to read.
        if (brief === text.split('\n').map((l) => l.trim()).filter(Boolean).join('\n')) maybeWhole.push(t);
      }
      const whole = maybeWhole.filter((t) => !over(t));
      for (const t of whole) t.nextElementSibling.hidden = true;
    });
  }
  settle(atFirst);
  // Narrower, or in bigger letters, more is cut.
  let resized = 0;
  const watch = new ResizeObserver(() => {
    if (!root.isConnected) { watch.disconnect(); return; }
    clearTimeout(resized);
    resized = setTimeout(() => clampCheck(stream), 150);
  });
  watch.observe(stream);

  // The next page arrives as the end of the list comes into view. A memory written
  // while reading shifts the pages by one; one seen twice is kept once.
  const pager = document.createElement('div');
  pager.className = 'stream-pager';
  pager.setAttribute('role', 'status');
  const showPager = (text) => {
    pager.textContent = text ?? (more ? 'Loading more…' : from ? (oldestFirst ? 'That is the newest one' : 'That is the first one kept here') : (total > PAGE ? `All ${fmt.number(total)} memories shown` : ''));
  };
  showPager();
  body.appendChild(pager);
  let loading = false;
  // True while the list takes in what was kept since it was drawn (showNew, below).
  let following = false;
  let drawnOnce = false;
  /** The next page. True when one arrived; false when none was asked for, or it failed. */
  // This page is on its way out: another folder's is being drawn to take its place, and
  // the program already reads that folder. Nothing more is read into this list, so it
  // never holds one folder's memories under another's name.
  // (Or gone: a day was pressed, and another list stands in its place.)
  const leaving = () => drawnOnce && !root.isConnected || !!root.closest('[inert]');

  async function loadMore() {
    if (!more || loading || following || leaving()) return false;
    loading = true;
    try {
      // The offset counts rows the server has handed over, not rows kept: memories
      // written while reading shift the newest-first list, and counting only the
      // kept ones could ask for the same page forever.
      const askedAt = served;
      const next = await api.getRecentMemories(PAGE, askedAt, direction === 'asc', mine);
      // Left while it was read: nothing more is put on a page on its way out.
      if (leaving()) return false;
      const have = new Set(loaded.map((m) => m.uuid));
      const heldBefore = loaded.length;
      loaded = loaded.concat(next.filter((m) => !have.has(m.uuid)));
      served = from ? nextFromDay({ skipped, held: loaded.length, heldBefore, askedAt, got: next.length }) : served + next.length;
      more = pagesRemain({ got: next.length, pageSize: PAGE, oldestFirst, served, total });
      // Keep the reader's place by the thread they're looking at, not by pixels:
      // a reply arriving on this page can move its thread.
      const view = body.getBoundingClientRect();
      const anchor = [...stream.querySelectorAll('.s-thread')].find((t) => t.getBoundingClientRect().bottom > view.top);
      const anchorKey = anchor?.dataset.key;
      const anchorOffset = anchor ? anchor.getBoundingClientRect().top - view.top : 0;
      const y = body.scrollTop;
      index();
      const anew = drawStream();
      showAllBtns();
      const again = anchorKey && stream.querySelector(`.s-thread[data-key="${CSS.escape(anchorKey)}"]`);
      body.scrollTop = again ? body.scrollTop + (again.getBoundingClientRect().top - body.getBoundingClientRect().top) - anchorOffset : y;
      settle(anew);
      showPager();
    } catch (e) {
      showPager(`Couldn't load more: ${e?.message || e}`);
      loading = false;
      return false; // a failure must not retry in a loop
    } finally {
      loading = false;
    }
    // Replies fold under their threads, so a page can add little height and leave
    // the end still in view; the observer won't fire again by itself, so ask here.
    if (more && pager.getBoundingClientRect().top < body.getBoundingClientRect().bottom + 800) loadMore();
    return true;
  }
  new IntersectionObserver((seen) => { if (seen.some((x) => x.isIntersecting)) loadMore(); },
    { root: body, rootMargin: '0px 0px 800px 0px' }).observe(pager);
  const pagerNear = () => pager.getBoundingClientRect().top < body.getBoundingClientRect().bottom + 800;

  // ---- Following the folder ---------------------------------------------------
  // Agents and the command line keep memories while this list is open. main.js reads
  // every folder's count each 15 seconds and when the window comes to the front, and
  // says so with 'geniuz:folder-counts'. When this folder has more than the list
  // accounts for, follow.js (onCount) says what to do about it.
  //
  // Someone reading (scrolled down, a memory or a dialog open, words selected, a row
  // holding the keyboard) is told how many in the band above, and the list waits for
  // their click: nothing moves under their eyes, newest first or oldest first. With
  // nobody reading the list is made current, so a window left open shows what is
  // there when it is looked at again.
  //
  // Newest first, the new memories lead the list. Oldest first, they belong after
  // the last one: the pager brings them, and a click on the line goes there.
  const sub = header.querySelector('.main-header__sub');
  if (from) {
    sub.hidden = true;
    const line = document.createElement('p');
    line.className = 'main-header__sub lately-back';
    const says = document.createElement('span');
    says.setAttribute('role', 'status');
    says.textContent = oldestFirst ? `From ${su.dayLabel(endOfDay(from))} on` : `From ${su.dayLabel(endOfDay(from))} back`;
    const backBtn = document.createElement('button');
    backBtn.type = 'button';
    backBtn.className = 'lately-back__btn';
    backBtn.textContent = oldestFirst ? 'Back to the beginning' : 'Back to now';
    backBtn.addEventListener('click', () => pressDay(from, true));
    line.append(says, backBtn);
    header.appendChild(line);
  }
  const reading = () => body.scrollTop > 4
    || !!document.querySelector('dialog[open]')
    || !!String(window.getSelection() || '')
    || stream.contains(document.activeElement);
  const pause = (ms) => new Promise((done) => setTimeout(done, ms));

  /** Take in what was kept since the list was drawn. `asked`: someone clicked to see it. */
  async function showNew(asked = false) {
    if (following) return;
    following = true;
    try {
      // A page on its way would be joined to a list that has since changed: let it land.
      while (loading) await pause(50);
      if (oldestFirst) {
        // The whole folder was on screen, and what is new belongs after its last
        // memory: the count moves, and the pager has pages to bring again.
        const nowStats = await readStats();
        if (!root.isConnected || leaving()) return;
        total = nowStats.total_memories ?? total;
        sub.textContent = countsLine(nowStats);
        more = served < total;
      } else {
        const { stats: nowStats, page } = await steadyRead(readStats, () => api.getRecentMemories(PAGE, 0, false, mine));
        if (!root.isConnected || leaving()) return;
        const took = takeNewest(loaded, page);
        loaded = took.loaded;
        // The list is an unbroken run from the newest again, so its length is where the
        // next page starts.
        served = loaded.length;
        if (took.restarted) more = page.length === PAGE;
        total = nowStats.total_memories ?? total;
        sub.textContent = countsLine(nowStats);
        index();
        const anew = drawStream();
        showAllBtns();
        body.scrollTop = 0;
        settle(anew);
        // The open trees that stayed are read again: what is new may be in them, or have
        // moved their numbers on.
        const fresh = new Set(anew);
        for (const t of stream.querySelectorAll('.s-thread')) if (open.has(t.dataset.key) && !fresh.has(t)) drawTree(t);
      }
      newBtn.hidden = true;
      showPager();
    } catch (e) {
      // The next count, 15 seconds on, tries again.
      console.error('[geniuz] showing new memories failed:', e);
      return;
    } finally {
      following = false;
    }
    if (!root.isConnected) return;
    if (oldestFirst && asked) {
      // Asked for: bring every one of them, a page at a time, and go to where they are.
      while (more) {
        while (loading) await pause(50);
        if (!(await loadMore())) break;
      }
      body.scrollTop = body.scrollHeight;
    } else if (more && pagerNear()) {
      loadMore();
    }
  }
  newBtn.addEventListener('click', () => showNew(true));

  function onCounts(ev) {
    // Another page is showing now: this list is gone, and so is its interest.
    if (!root.isConnected) { document.removeEventListener('geniuz:folder-counts', onCounts); return; }
    if (leaving()) return;
    const now = (ev.detail || []).find((f) => f.uuid === folder?.uuid)?.memories;
    if (now > total && now !== litFor) { litFor = now; relight(); }
    // Starting from a day back, what is new is not in this part of the list: the places
    // move along by as many, and nothing on the page does.
    if (from) {
      if (!(now > total)) return;
      // Asked again, not worked out: one brought in with an old date stands elsewhere.
      placeOfDay(oldestFirst).then((place) => {
        if (leaving()) return;
        skipped = place.before;
        total = place.total;
        served = skipped + loaded.length;
        if (oldestFirst && served < total) { more = true; showPager(); if (pagerNear()) loadMore(); }
      }).catch((e) => console.error('[geniuz] finding the day\'s place failed:', e));
      return;
    }
    switch (onCount({ now, total, oldestFirst, more, reading: reading() })) {
      case 'count':
        // Past pages not yet read, so nothing on screen changes but the number.
        total = now;
        readStats()
          .then((s) => { if (root.isConnected && !leaving()) sub.textContent = countsLine(s); })
          .catch((e) => console.error('[geniuz] reading the folder\'s counts failed:', e));
        showPager();
        break;
      case 'show':
        showNew();
        break;
      case 'tell':
        // Pointing to where they are: the top of the list, or oldest first its end.
        newBtn.innerHTML = `${oldestFirst ? arrowDown : arrowUp}<span>${escapeHtml(newLabel(now - total))}</span>`;
        newBtn.hidden = false;
        break;
      default:
        break;
    }
  }
  document.addEventListener('geniuz:folder-counts', onCounts);
  // The mosaic is in the folder's colour, whenever that is chosen.
  const onLook = (ev) => { if (ev.detail?.uuid === mine) days?.colour(ev.detail.tint); };
  document.addEventListener('geniuz:look', onLook);
  stopFollowing = () => {
    document.removeEventListener('geniuz:folder-counts', onCounts);
    document.removeEventListener('geniuz:look', onLook);
  };

  if (days) {
    const held = days.root.contains(document.activeElement);
    const wasAt = again ? days.root.closest('.main-body')?.scrollTop || 0 : 0;
    body.prepend(days.root);
    container.replaceChildren(root);
    drawnOnce = true;
    days.drawn(from);
    // The tile just pressed stays under the pointer, and keeps the keyboard.
    body.scrollTop = wasAt;
    if (held || (again && !from && document.activeElement === document.body)) days.focus(from);
    return;
  }
  container.replaceChildren(root);
  drawnOnce = true;
}

// ---- helpers ---------------------------------------------------------------

/** "1,135 memories · 216 this week": how many, and how lately. */
function countsLine(s) {
  return `${fmt.number(s.total_memories)} ${s.total_memories === 1 ? 'memory' : 'memories'} · ${fmt.number(s.this_week)} this week`;
}

function escapeHtml(s) {
  return String(s ?? '')
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}
