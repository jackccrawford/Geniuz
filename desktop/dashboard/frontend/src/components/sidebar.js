// sidebar.js — left navigation in Tool register.
// Compact rows, system-icon style, active state via subtle background + accent
// on the icon. Brand at top, footer signature at bottom.

import { OUTDATED, outdatedAdvice } from '../outdated.js';
import { navigate, subscribe, getState } from '../store.js';
import * as fmt from '../format.js';
import * as api from '../api.js';
import { faceTile } from '../face.js';
import { CHOICES, ORDERS, orderFrom, pressed } from '../folderOrder.js';
import * as su from '../stream-ui.js';
import { foldersWithNew, readSeen, thisLook } from '../whatsNew.js';
import { onWhatNeeds, statusWords } from '../statusMark.js';
import { openFolderDialog } from './folderDialog.js';

// Collapsing. Below this width the sidebar collapses to its
// icons on its own, so the window can narrow further. That automatic collapse
// never changes what the person chose: widen again and their choice returns.
const NARROW_BELOW = 900;
const PREF_KEY = 'geniuz.sidebarCollapsed';

function readPref() {
  try { return localStorage.getItem(PREF_KEY) === '1'; } catch { return false; }
}
function writePref(on) {
  try { localStorage.setItem(PREF_KEY, on ? '1' : '0'); } catch { /* still works this session */ }
}

const isMac = () => document.documentElement.classList.contains('os-mac');
const shortcutLabel = () => (isMac() ? '⌘B' : 'Ctrl+B');

/**
 * The toggle, and the state behind it. Wide: it sets and saves the choice.
 * Narrow: it opens the sidebar for now, without touching the saved choice.
 */
export function wireCollapse(shell, topbar) {
  let pref = readPref();
  let narrow = window.innerWidth < NARROW_BELOW;
  let openedWhileNarrow = false;
  // Wide, collapsed by choice, opened for a moment (All folders…): not saved.
  let shownForNow = false;

  const toggles = [];
  const collapsed = () => (narrow ? !openedWhileNarrow : pref && !shownForNow);
  const apply = () => {
    const on = collapsed();
    shell.classList.toggle('is-collapsed', on);
    const word = on ? 'Expand sidebar' : 'Collapse sidebar';
    for (const t of toggles) {
      t.dataset.tip = `${word}  ${shortcutLabel()}`;
      t.setAttribute('aria-label', word);
      t.setAttribute('aria-expanded', String(!on));
    }
  };
  const toggle = () => {
    if (narrow) {
      openedWhileNarrow = !openedWhileNarrow;
    } else if (shownForNow) {
      shownForNow = false; // back to the saved choice, which was collapsed
    } else {
      pref = !pref;
      writePref(pref);
    }
    apply();
  };
  // Open the sidebar for now, leaving the saved choice alone.
  toggle.reveal = () => {
    if (!collapsed()) return;
    if (narrow) openedWhileNarrow = true;
    else shownForNow = true;
    apply();
  };

  const makeToggle = (where, extraClass) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = `sidebar-toggle ${extraClass}`;
    b.innerHTML = ICONS.panel;
    b.addEventListener('click', toggle);
    toggles.push(b);
    where.appendChild(b);
  };
  // On a Mac the toggle sits in the header beside the window buttons. Windows
  // and Linux keep their own title bar, so it heads the sidebar instead.
  if (isMac()) {
    makeToggle(topbar, 'sidebar-toggle--header');
  } else {
    makeToggle(shell.querySelector('.sidebar-brand'), 'sidebar-toggle--brand');
  }

  window.addEventListener('resize', () => {
    const nowNarrow = window.innerWidth < NARROW_BELOW;
    if (nowNarrow !== narrow) {
      narrow = nowNarrow;
      openedWhileNarrow = false;
      shownForNow = false; // a moment's reveal ends with the width it was made in
      apply();
    }
  });
  apply();
  return toggle;
}

// Keep and Find are not pages to go to on their own. Keep needs a folder, so it is in
// each folder's menu (the three dots on its row). Find looks in every folder, so it is a
// box at the top of the sidebar, there on every page (Jack, 20 Dec 2026).
const NAV_ITEMS = [
  {
    label: 'Workspace',
    surfaces: [
      { id: 'status',   label: 'Status',         icon: 'check' },
      { id: 'data',     label: 'Data & export',  icon: 'database' },
      { id: 'settings', label: 'Settings',       icon: 'gear' },
    ],
  },
];

const ICONS = {
  archive:  '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="5" rx="1"/><path d="M5 9v10a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1V9"/><path d="M10 13h4"/></svg>',
  panel:    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4.5" width="18" height="15" rx="3"/><path d="M9 4.5v15"/></svg>',
  plus:     '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M12 5v14"/><path d="M5 12h14"/></svg>',
  search:   '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><circle cx="11" cy="11" r="7"/><path d="m21 21-4.35-4.35"/></svg>',
  clock:    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/></svg>',
  check:    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M22 11.08V12a10 10 0 1 1-5.93-9.14"/><polyline points="22 4 12 14.01 9 11.01"/></svg>',
  database: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><ellipse cx="12" cy="5" rx="9" ry="3"/><path d="M3 5v6c0 1.66 4 3 9 3s9-1.34 9-3V5"/><path d="M3 11v6c0 1.66 4 3 9 3s9-1.34 9-3v-6"/></svg>',
  gear:     '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1 0 2.83 2 2 0 0 1-2.83 0l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-2 2 2 2 0 0 1-2-2v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83 0 2 2 0 0 1 0-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1-2-2 2 2 0 0 1 2-2h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 0-2.83 2 2 0 0 1 2.83 0l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 2-2 2 2 0 0 1 2 2v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 0 2 2 0 0 1 0 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 2 2 2 2 0 0 1-2 2h-.09a1.65 1.65 0 0 0-1.51 1z"/></svg>',
  // Brand mark: the wall-mini — the miniaturized app icon (3x4 mosaic
  // on teal-navy ground, self-contained color tile). Final canonical form.
  wall:     '<svg viewBox="0 0 24 24" xmlns="http://www.w3.org/2000/svg"><defs><radialGradient id="geniuz-mark-grad" cx="28%" cy="18%" r="120%"><stop offset="0%" stop-color="#1E7D8C"/><stop offset="58%" stop-color="#134E5A"/><stop offset="100%" stop-color="#0E3540"/></radialGradient></defs><rect width="24" height="24" rx="5.5" fill="url(#geniuz-mark-grad)"/><rect x="3.97" y="3.97" width="4.73" height="3.31" rx="0.93" fill="#2F94A6"/><rect x="9.63" y="3.97" width="4.73" height="3.31" rx="0.93" fill="#2F94A6"/><rect x="15.30" y="3.97" width="4.73" height="3.31" rx="0.93" fill="#1A6E7C"/><rect x="3.97" y="8.22" width="4.73" height="3.31" rx="0.93" fill="#2F94A6"/><rect x="9.63" y="8.22" width="4.73" height="3.31" rx="0.93" fill="#F2EADA"/><rect x="15.30" y="8.22" width="4.73" height="3.31" rx="0.93" fill="#F2EADA"/><rect x="3.97" y="12.47" width="4.73" height="3.31" rx="0.93" fill="#1A6E7C"/><rect x="9.63" y="12.47" width="4.73" height="3.31" rx="0.93" fill="#F2EADA"/><rect x="15.30" y="12.47" width="4.73" height="3.31" rx="0.93" fill="#E0A43B"/><rect x="3.97" y="16.72" width="4.73" height="3.31" rx="0.93" fill="#1A6E7C"/><rect x="9.63" y="16.72" width="4.73" height="3.31" rx="0.93" fill="#1A6E7C"/><rect x="15.30" y="16.72" width="4.73" height="3.31" rx="0.93" fill="#1A6E7C"/></svg>',
};

const FILTER_FROM = 10;

/** On hover: what it's for, and whether it's alive. */
function folderTip(f) {
  const lines = [];
  if (f.description) lines.push(f.description);
  lines.push(f.last_written ? `Last written ${su.timeFull(f.last_written)}` : 'Nothing kept here yet');
  return lines.join('\n');
}

const SORT_KEY = 'geniuz.sidebar.sort';
// Held here as well as in storage, so the choice works where storage doesn't.
let sortNow = null;
function readSort() {
  if (sortNow) return sortNow;
  try { const k = localStorage.getItem(SORT_KEY); sortNow = orderFrom(k); } catch { sortNow = orderFrom(null); }
  return sortNow;
}
function writeSort(k) {
  sortNow = k;
  try { localStorage.setItem(SORT_KEY, k); } catch { /* the choice lasts this session */ }
}

// Folders replace the Memories row. Choosing one shows it in place (main.js,
// showFolder); its page names its folder in every read it makes, so nothing on screen
// can be showing another folder's memories under its name.
// `held`: the order (folders' IDs) the list on screen has, when it is in use as it is drawn
// again; `underPointer`: that the pointer is on it.
function foldersSection(list, buttons, held = null, underPointer = false) {
  const sec = document.createElement('div');
  sec.className = 'sidebar-section sidebar-section--folders';

  const label = document.createElement('div');
  label.className = 'sidebar-section__label sidebar-folders__label';
  label.innerHTML = `<span>Folders</span>`;
  const add = document.createElement('button');
  add.type = 'button';
  add.className = 'sidebar-folders__add';
  add.setAttribute('aria-label', 'New folder');
  add.title = 'New folder';
  add.innerHTML = ICONS.plus;
  add.addEventListener('click', () => openFolderDialog());
  label.appendChild(add);
  sec.appendChild(label);

  const all = list?.folders || [];
  const rows = document.createElement('div');
  rows.className = 'sidebar-folders';
  // A long list needs finding things in, not just scrolling.
  if (all.length > FILTER_FROM) {
    const filter = document.createElement('input');
    filter.type = 'search';
    filter.className = 'sidebar-folders__filter';
    filter.placeholder = 'Filter folders';
    filter.setAttribute('aria-label', 'Filter folders');
    filter.addEventListener('input', () => {
      const q = filter.value.trim().toLowerCase();
      for (const row of rows.querySelectorAll('.sidebar-folder')) {
        row.hidden = !!q && !row.dataset.tip?.toLowerCase().includes(q);
      }
    });
    sec.appendChild(filter);
  }

  // One list, in the order the person chose. Nothing here sorts folders into kinds, or
  // holds some above the rest: with two dozen pinned ones on top, no order could be
  // followed.
  const made = all.map((f) => ({ f, btn: folderButton(f, buttons) }));
  const arrange = (by = ORDERS[readSort()].by) => {
    // Moving a row that's already in the list re-places it, so nothing is rebuilt.
    const held = rows.contains(document.activeElement) ? document.activeElement : null;
    for (const { btn } of made.sort((a, b) => by(a.f, b.f))) rows.appendChild(btn);
    if (held && document.activeElement !== held) held.focus({ preventScroll: true });
  };
  if (held) {
    const at = new Map(held.map((uuid, i) => [uuid, i]));
    const place = (f) => at.get(f.uuid) ?? held.length;
    arrange((a, b) => place(a) - place(b));
  } else arrange();
  // The order follows what is kept while the window is open, but not under a hand: a row
  // about to be pressed stays where it is until the pointer has left the list. The list
  // is drawn again when another folder is shown, and the one before stops listening then.
  let waiting = !!held;
  // Focus left behind by a click is no hand on the list; focus put there with the keyboard is.
  // Drawn under a pointer that may not count as over it until it moves: held until it is
  // known to be elsewhere.
  let under = underPointer;
  const left = () => { under = false; settle(); };
  const inUse = () => under || rows.matches(':hover') || !!rows.querySelector(':focus-visible') || !!rows.querySelector('.has-menu');
  const settle = () => { if (waiting && !inUse()) { waiting = false; arrange(); } };
  rows.addEventListener('mouseleave', left);
  // Such a list was never entered, so it may not be told it was left: the pointer being
  // anywhere else, or gone from the window, says so.
  document.addEventListener('mouseover', function away(ev) {
    if (!sec.isConnected) { document.removeEventListener('mouseover', away); return; }
    if (!rows.contains(ev.target)) left();
  });
  document.documentElement.addEventListener('mouseleave', function gone() {
    if (!sec.isConnected) { document.documentElement.removeEventListener('mouseleave', gone); return; }
    left();
  });
  rows.addEventListener('focusout', () => setTimeout(settle));
  document.addEventListener('geniuz:folder-counts', function follow(ev) {
    if (!sec.isConnected) { document.removeEventListener('geniuz:folder-counts', follow); return; }
    const row = new Map(made.map((m) => [m.f.uuid, m.f]));
    for (const { uuid, memories, last_written } of ev.detail || []) {
      const f = row.get(uuid);
      if (f && (f.memories !== memories || f.last_written !== last_written)) {
        Object.assign(f, { memories, last_written });
        waiting = true;
        const btn = made.find((m) => m.f === f)?.btn;
        if (btn) btn.title = folderTip(f);
      }
    }
    settle();
  });
  // The order matters as soon as there are two folders to order.
  if (all.length > 1) {
    const orders = document.createElement('div');
    orders.className = 'sidebar-folders__orders';
    orders.setAttribute('role', 'group');
    orders.setAttribute('aria-label', 'Order of the folders');
    const show = () => {
      const now = readSort();
      for (const b of orders.children) {
        const on = pressed(b.dataset.order, now) === ORDERS[now].turned;
        const o = ORDERS[on ? now : b.dataset.order];
        b.textContent = o.label;
        b.setAttribute('aria-pressed', String(on));
        b.title = on ? `Sorted ${o.says}. Click to turn it round` : `Sort ${o.says}`;
      }
    };
    for (const choice of CHOICES) {
      const b = document.createElement('button');
      b.type = 'button';
      b.dataset.order = choice;
      b.addEventListener('click', () => {
        writeSort(pressed(choice, readSort()));
        waiting = false;
        arrange();
        show();
        rows.scrollTop = 0;
      });
      orders.appendChild(b);
    }
    show();
    sec.appendChild(orders);
  }
  sec.appendChild(rows);
  return finishFoldersSection(sec, list, buttons);
}

/**
 * Some changes to the folders still load the window again (a folder made, renamed,
 * pinned or archived). Keep the sidebar's place across that: the list's scroll is saved
 * as the page goes and restored after. Call once the sidebar is in the document.
 * Choosing a folder no longer loads anything again; the list is drawn again in place
 * and keeps its scroll there (see `showFolders` below).
 */
const SCROLL_KEY = 'geniuz.sidebar.scroll';
export function keepSidebarPlace(aside) {
  // The list as it is when asked, since choosing a folder draws it again.
  const boxes = () => [...aside.querySelectorAll('.sidebar-folders')];
  const keyOf = () => 'list';
  try {
    const saved = JSON.parse(sessionStorage.getItem(SCROLL_KEY) || '{}');
    for (const b of boxes()) if (saved[keyOf(b)]) b.scrollTop = saved[keyOf(b)];
  } catch { /* a convenience */ }
  // The list is left where the person put it. It opens at the top.
  const save = () => {
    try {
      const out = {};
      for (const b of boxes()) out[keyOf(b)] = b.scrollTop;
      sessionStorage.setItem(SCROLL_KEY, JSON.stringify(out));
    } catch { /* a convenience */ }
  };
  window.addEventListener('beforeunload', save);
  window.addEventListener('pagehide', save);
}

/** A folder's face: the emoji its writer chose, or else its mosaic, in its colour (face.js). */
const folderFace = (f) => faceTile(f, 'sidebar-item__icon sidebar-face');

let openMenu = null;
function closeFolderMenu() {
  if (!openMenu) return;
  openMenu.menu.remove();
  openMenu.more.setAttribute('aria-expanded', 'false');
  openMenu.more.closest('.sidebar-folder')?.classList.remove('has-menu');
  openMenu = null;
}
document.addEventListener('click', (ev) => { if (openMenu && !openMenu.menu.contains(ev.target)) closeFolderMenu(); });
document.addEventListener('keydown', (ev) => {
  if (ev.key !== 'Escape' || !openMenu) return;
  const more = openMenu.more;
  closeFolderMenu();
  more.focus();
});
window.addEventListener('resize', closeFolderMenu);

/** What can be done with a folder, from its row. */
function openFolderMenu(f, more) {
  closeFolderMenu();
  const menu = document.createElement('div');
  menu.className = 'folder-menu';
  menu.setAttribute('role', 'menu');
  menu.setAttribute('aria-label', f.name);
  const item = (label, detail, run) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.setAttribute('role', 'menuitem');
    b.className = 'folder-menu__item';
    const text = document.createElement('span');
    text.textContent = label;
    b.appendChild(text);
    if (detail) {
      const d = document.createElement('span');
      d.className = 'folder-menu__detail';
      d.textContent = detail;
      b.appendChild(d);
    }
    b.addEventListener('click', async () => {
      closeFolderMenu();
      try { await run(); } catch (e) { console.error(`[geniuz] ${label} failed:`, e); }
    });
    menu.appendChild(b);
  };
  const ask = (name, detail) => document.dispatchEvent(new CustomEvent(name, { detail }));
  item('Keep in this folder…', '', () => ask('geniuz:keep', f.uuid));
  item('Find in this folder…', '', () => ask('geniuz:find', { query: '', folders: [f.uuid] }));
  // A thin line: above it, what is done in the folder; below it, what is done to it.
  const line = document.createElement('div');
  line.className = 'folder-menu__line';
  line.setAttribute('role', 'separator');
  menu.appendChild(line);
  item('Change icon…', '', () => ask('geniuz:choose-face', { uuid: f.uuid }));
  item('Edit…', '', () => openFolderDialog(f));
  item('Copy ID', f.id, () => navigator.clipboard.writeText(f.id));
  document.body.appendChild(menu);
  const r = more.getBoundingClientRect();
  menu.style.left = `${Math.max(8, Math.min(r.left, window.innerWidth - menu.offsetWidth - 8))}px`;
  menu.style.top = `${Math.max(8, Math.min(r.bottom + 4, window.innerHeight - menu.offsetHeight - 8))}px`;
  more.setAttribute('aria-expanded', 'true');
  more.closest('.sidebar-folder')?.classList.add('has-menu');
  openMenu = { menu, more };
  menu.querySelector('button')?.focus();
}

function folderButton(f, buttons) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = `sidebar-item sidebar-folder${f.current ? ' is-current' : ''}`;
    btn.dataset.tip = f.name;
    btn.title = folderTip(f);
    btn.setAttribute('aria-label', f.name);
    const name = document.createElement('span');
    name.className = 'sidebar-item__label';
    name.textContent = f.name;
    btn.appendChild(folderFace(f));
    btn.appendChild(name);
    // More: shown on hover. Pin, edit and copy the ID live behind it. A span,
    // because a button can't hold another button.
    const more = document.createElement('span');
    more.className = 'sidebar-folder__more';
    more.setAttribute('role', 'button');
    more.setAttribute('aria-haspopup', 'menu');
    more.setAttribute('aria-expanded', 'false');
    more.setAttribute('aria-label', `More for ${f.name}`);
    more.title = 'More';
    more.textContent = '···';
    more.tabIndex = 0;
    const toggleMenu = (ev) => {
      ev.stopPropagation();
      ev.preventDefault();
      if (openMenu?.more === more) closeFolderMenu();
      else openFolderMenu(f, more);
    };
    more.addEventListener('click', toggleMenu);
    // A span doesn't answer Enter or Space on its own, and must not pass them
    // to the row's button underneath.
    more.addEventListener('keydown', (ev) => { if (ev.key === 'Enter' || ev.key === ' ') toggleMenu(ev); });
    more.addEventListener('keyup', (ev) => { if (ev.key === ' ') { ev.stopPropagation(); ev.preventDefault(); } });
    btn.appendChild(more);
    const count = document.createElement('span');
    count.className = 'sidebar-item__count';
    count.textContent = f.memories;
    btn.appendChild(count);
    // So refreshFolderCounts can find this row when memories arrive.
    btn.dataset.folder = f.uuid;
    if (f.current) {
      btn.dataset.surface = 'recent';
      buttons.push(btn);
    }
    // The window shows it without loading again (main.js, showFolder): the sidebar
    // stays, and the list on screen stays until this folder's is ready. The folder on
    // screen asks too: pressed while another is on its way, it is the one wanted.
    btn.addEventListener('click', () => {
      document.dispatchEvent(new CustomEvent('geniuz:show-folder', { detail: f.uuid }));
    });
    return btn;
}

function finishFoldersSection(sec, list, buttons) {
  const archived = list?.archived || [];
  if (archived.length) {
    const row = document.createElement('button');
    row.type = 'button';
    row.className = 'sidebar-item sidebar-folders__archived';
    row.innerHTML = `<span class="sidebar-item__icon">${ICONS.archive}</span>
      <span class="sidebar-item__label">Archived</span>
      <span class="sidebar-item__count">${archived.length}</span>`;
    row.dataset.surface = 'archived';
    row.dataset.tip = 'Archived';
    row.setAttribute('aria-label', 'Archived');
    row.addEventListener('click', () => navigate('archived'));
    buttons.push(row);
    sec.appendChild(row);
  }

  const notes = [];
  if (list?.blocked) notes.push(`${list.blocked} blocked as ${list.blocked === 1 ? 'a copy' : 'copies'}`);
  if (list?.unavailable) notes.push(`${list.unavailable} out of reach`);
  if (notes.length) {
    const note = document.createElement('div');
    note.className = 'sidebar-folders__note';
    note.textContent = notes.join(' · ');
    sec.appendChild(note);
  }
  return sec;
}

export function sidebar({ version, stats, folders }) {
  const aside = document.createElement('aside');
  aside.className = 'sidebar';

  const brand = document.createElement('div');
  brand.className = 'sidebar-brand';
  brand.innerHTML = `
    <span class="sidebar-brand__mark">${ICONS.wall}</span>
    <span class="sidebar-brand__name">Geniuz</span>
    <span class="sidebar-brand__version">${version ? `v${version}` : ''}</span>
  `;
  aside.appendChild(brand);

  // Said here, where it is seen, when a Geniuz has been installed over the one this
  // window is running (main.js asks, and shows it), with the button that opens it again.
  // Status says the same beside the version.
  const notice = document.createElement('div');
  notice.className = 'sidebar-notice';
  notice.setAttribute('role', 'status');
  notice.hidden = true;
  notice.innerHTML = `<span class="sidebar-notice__dot" aria-hidden="true"></span><span class="sidebar-notice__body"><span class="sidebar-notice__text">${OUTDATED}</span><button type="button" class="sidebar-notice__reopen">Reopen</button></span>`;
  const reopen = notice.querySelector('.sidebar-notice__reopen');
  reopen.title = 'Open this window again as the new Geniuz, where it is now';
  reopen.addEventListener('click', () => {
    reopen.disabled = true;
    // Answered only when it didn't happen: with why, or null where the person has to do it.
    document.dispatchEvent(new CustomEvent('geniuz:reopen', { detail: (why) => {
      reopen.disabled = false;
      notice.querySelector('.sidebar-notice__text').textContent = why || `${OUTDATED} ${outdatedAdvice(/Mac/.test(navigator.platform))}`;
    } }));
  });
  aside.appendChild(notice);

  // Find, in every folder: a box that is open on every page. Return shows what was
  // found on the Find page, where a folder or a span of days narrows it. With the
  // sidebar narrow there is no room for a box; the glass alone opens the sidebar and
  // puts the cursor in it.
  const find = document.createElement('form');
  find.className = 'sidebar-find';
  find.setAttribute('role', 'search');
  find.innerHTML = `
    <button type="button" class="sidebar-find__glass" aria-label="Find in every folder" data-tip="Find">${ICONS.search}</button>
    <input type="search" class="sidebar-find__input" placeholder="Find in every folder" aria-label="Find in every folder"
      autocomplete="off" autocorrect="off" autocapitalize="off" spellcheck="false">
  `;
  const findInput = find.querySelector('input');
  findInput.value = getState().searchQuery || '';
  find.addEventListener('submit', (ev) => {
    ev.preventDefault();
    // On the Find page the folders and the days chosen there still hold; from anywhere
    // else it is every folder and any time.
    const { currentSurface, searchFolders, searchSince } = getState();
    const here = currentSurface === 'find';
    document.dispatchEvent(new CustomEvent('geniuz:find', { detail: { query: findInput.value.trim(), folders: here ? searchFolders : null, since: here ? searchSince : null } }));
  });
  // The glass looks for what is typed, as it does everywhere else. With nothing typed, or no
  // room for the box, it leads to the box.
  find.querySelector('.sidebar-find__glass').addEventListener('click', () => {
    if (findInput.value.trim() && findInput.offsetWidth) { find.requestSubmit(); return; }
    document.dispatchEvent(new CustomEvent('geniuz:focus-find'));
  });
  // What is looked for shows here when it changes, and
  // words typed and not yet asked are left alone. The box says where it looks.
  let askedFor = getState().searchQuery || '';
  // Whoever asks, the box shows what was asked for, over words typed and not sent.
  document.addEventListener('geniuz:find', (ev) => {
    askedFor = ev.detail?.query || '';
    findInput.value = askedFor;
  });
  subscribe((st) => {
    if ((st.searchQuery || '') !== askedFor) {
      askedFor = st.searchQuery || '';
      findInput.value = askedFor;
    }
    const all = st.folders?.folders || [];
    const chosen = st.currentSurface === 'find' && st.searchFolders ? all.filter((f) => st.searchFolders.includes(f.uuid)) : all;
    const where = !chosen.length || chosen.length === all.length ? 'Find in every folder'
      : chosen.length === 1 ? `Find in ${chosen[0].name}` : `Find in ${chosen.length} folders`;
    findInput.placeholder = where;
    findInput.setAttribute('aria-label', where);
  });
  aside.appendChild(find);

  // Lately: what was kept in every folder, newest first. Above the folders, because it
  // is about all of them.
  const everywhere = document.createElement('div');
  everywhere.className = 'sidebar-section sidebar-section--lately';
  const latelyBtn = document.createElement('button');
  latelyBtn.type = 'button';
  latelyBtn.className = 'sidebar-item';
  latelyBtn.dataset.surface = 'lately';
  latelyBtn.dataset.tip = 'Lately';
  latelyBtn.setAttribute('aria-label', 'Lately');
  latelyBtn.title = 'What was kept in every folder, newest first';
  latelyBtn.innerHTML = `<span class="sidebar-item__icon">${ICONS.clock}</span><span class="sidebar-item__label">Lately</span>`;
  latelyBtn.addEventListener('click', () => navigate('lately'));
  everywhere.appendChild(latelyBtn);
  aside.appendChild(everywhere);

  // Track all rendered button elements so we can update active state on
  // store changes without re-rendering the DOM. The folders' own are kept apart:
  // their list is drawn again whenever another folder is shown.
  const buttons = [];
  let folderButtons = [];
  const drawFolders = (list, held, under) => {
    folderButtons = [];
    return foldersSection(list, folderButtons, held, under);
  };
  let foldersSec = drawFolders(folders);
  aside.appendChild(foldersSec);

  buttons.push(latelyBtn);
  for (const section of NAV_ITEMS) {
    const sec = document.createElement('div');
    sec.className = 'sidebar-section';
    if (section.label) {
      const lbl = document.createElement('div');
      lbl.className = 'sidebar-section__label';
      lbl.textContent = section.label;
      sec.appendChild(lbl);
    }
    for (const item of section.surfaces) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'sidebar-item';
      btn.dataset.surface = item.id;
      btn.dataset.tip = item.label;
      btn.setAttribute('aria-label', item.label);
      const count = item.count ? item.count(stats || {}) : null;
      btn.innerHTML = `
        <span class="sidebar-item__icon">${ICONS[item.icon] || ''}</span>
        <span class="sidebar-item__label">${item.label}</span>
        ${count != null ? `<span class="sidebar-item__count">${count}</span>` : ''}
      `;
      btn.addEventListener('click', () => navigate(item.id));
      buttons.push(btn);
      sec.appendChild(btn);
    }
    aside.appendChild(sec);
  }

  // Footer: always-on storage line. Replaced the "local · private · yours"
  // tagline (a hosted brand promise, out of place in the open-source app) and
  // its green status dot (which competed with the wordmark's clay dot).
  const footer = document.createElement('div');
  footer.className = 'sidebar-footer';
  const sayStorage = (of) => {
    const [storageNum, storageUnit] = fmt.bytes(of?.storageBytes);
    footer.textContent = storageUnit ? `${storageNum} ${storageUnit} \u00b7 this folder` : '';
  };
  sayStorage(stats);
  // While the model that search by meaning needs is on its way (modelNote.js).
  const coming = document.createElement('p');
  coming.className = 'sidebar-model';
  coming.setAttribute('role', 'status');
  coming.hidden = true;
  aside.showModel = (line) => { if (coming.textContent !== line) coming.textContent = line; coming.hidden = !line; };
  aside.append(coming, footer);

  const applyActive = (currentSurface) => {
    for (const b of [...folderButtons, ...buttons]) {
      b.classList.toggle('is-active', b.dataset.surface === currentSurface);
    }
  };
  applyActive(getState().currentSurface);
  subscribe((s) => applyActive(s.currentSurface));
  // The size said at the foot is one folder's. On Lately, which is every folder's page,
  // it would be said of a folder that isn't on screen, so it isn't said.
  // Beside the folder it is the size of, and nowhere else: under Status, which has the size of
  // everything, it read as another count of the same.
  const footerFor = (surface) => { footer.hidden = surface !== 'recent'; };
  footerFor(getState().currentSurface);
  subscribe((s) => footerFor(s.currentSurface));

  // Something on Status needs attention (statusMark.js): said beside it, in the page's own
  // sign and in words, until it is put right.
  const statusBtn = buttons.find((b) => b.dataset.surface === 'status');
  const mark = document.createElement('span');
  mark.className = 'status-row__dot is-warn sidebar-item__mark';
  mark.setAttribute('aria-hidden', 'true');
  mark.hidden = true;
  statusBtn.appendChild(mark);
  onWhatNeeds((needs) => {
    const { label, tip, title } = statusWords(needs);
    mark.hidden = !needs;
    statusBtn.setAttribute('aria-label', label);
    statusBtn.dataset.tip = tip;
    statusBtn.title = title;
  }, () => aside.isConnected);

  // What is new: a folder holding something kept since Lately was last looked at says
  // New until it is shown, where its menu's dots appear under the pointer; Lately says how many.
  const pill = document.createElement('span');
  pill.className = 'new-tag sidebar-item__new';
  latelyBtn.appendChild(pill);
  const paintNew = () => {
    const { currentSurface } = getState();
    const shown = counted.find((f) => f.uuid === getState().folders?.folders?.find((x) => x.current)?.uuid);
    const look = thisLook();
    if (currentSurface !== 'lately') look.moveOn();
    if (currentSurface === 'recent' && shown) look.show(shown.uuid, shown.last_written);
    const fresh = foldersWithNew(counted, look.since, look.opened);
    for (const row of foldersSec.querySelectorAll('.sidebar-folder[data-folder]')) {
      const on = fresh.has(row.dataset.folder);
      if (row.classList.contains('has-new') === on) continue;
      row.classList.toggle('has-new', on);
      if (on) row.setAttribute('aria-description', 'Something new'); else row.removeAttribute('aria-description');
      row.querySelector('.sidebar-folder__new')?.remove();
      if (on) {
        const tag = document.createElement('span');
        tag.className = 'new-tag sidebar-folder__new';
        tag.textContent = 'New';
        tag.setAttribute('aria-hidden', 'true');
        row.querySelector('.sidebar-item__label').after(tag);
      }
    }
    sayMore();
  };
  // Asked of the program when something has been written since; of two answers under way
  // only the last asked for is said.
  let asked = '';
  const sayCount = (n) => {
    pill.textContent = `${n > 999 ? '999+' : n} new`;
    pill.hidden = !(n > 0);
    latelyBtn.setAttribute('aria-label', n > 0 ? `Lately, ${n} new` : 'Lately');
  };
  const sayMore = async () => {
    const { seen } = readSeen();
    const newest = counted.reduce((a, f) => (f.last_written > a ? f.last_written : a), '');
    const here = getState().currentSurface === 'lately' || !seen || !(newest > seen);
    const ask = here ? '' : `${seen} ${newest} ${counted.reduce((n, f) => n + f.memories, 0)}`;
    if (ask && ask === asked) return;
    asked = ask;
    if (!ask) { sayCount(0); return; }
    try {
      const n = await api.keptAfter(seen);
      if (asked === ask) sayCount(n);
    } catch { if (asked === ask) asked = ''; }
  };
  let counted = getState().folders?.folders || folders?.folders || [];
  document.addEventListener('geniuz:folder-counts', function follow(ev) {
    if (!aside.isConnected) { document.removeEventListener('geniuz:folder-counts', follow); return; }
    counted = ev.detail || [];
    paintNew();
  });
  document.addEventListener('geniuz:looked', function follow() {
    if (!aside.isConnected) { document.removeEventListener('geniuz:looked', follow); return; }
    paintNew();
  });
  subscribe(paintNew);
  paintNew();

  /**
   * Another folder is the one on screen: the folders' list and the size line are drawn
   * again from `list`, and everything else in the sidebar stays as it is. The
   * list keeps its scroll and whatever was typed into its filter.
   */
  aside.showFolders = (list) => {
    const was = foldersSec.querySelector('.sidebar-folders');
    const at = was ? was.scrollTop : 0;
    const typed = foldersSec.querySelector('.sidebar-folders__filter')?.value || '';
    // A folder pressed is still under the pointer, and the next one down where it was.
    const under = !!was?.matches(':hover');
    const held = under || was?.querySelector(':focus-visible') ? [...was.querySelectorAll('.sidebar-folder')].map((b) => b.dataset.folder) : null;
    const next = drawFolders(list, held, under);
    // Chosen with the keyboard, the folder's row goes on having the cursor.
    const from = was?.contains(document.activeElement) ? document.activeElement.closest('.sidebar-folder')?.dataset.folder : null;
    foldersSec.replaceWith(next);
    foldersSec = next;
    if (from) next.querySelector(`.sidebar-folder[data-folder="${CSS.escape(from)}"]`)?.focus({ preventScroll: true });
    const filter = next.querySelector('.sidebar-folders__filter');
    if (filter && typed) {
      filter.value = typed;
      filter.dispatchEvent(new Event('input'));
    }
    const rows = next.querySelector('.sidebar-folders');
    if (rows) rows.scrollTop = at;
    sayStorage(null, list);
    applyActive(getState().currentSurface);
    // Painted by the change of state that follows, when the page is the new folder's: now, the
    // folder being left would count as shown up to a memory it never drew.
    counted = list?.folders || counted;
  };

  /** The size of the folder on screen, once it has been read. */
  aside.showStorage = (storageBytes) => sayStorage({ storageBytes });

  /**
   * A folder was chosen: its row says so at once, before anything about the folder has
   * been read, so that a click is answered when it is made. The list is drawn again
   * when the folder is ready (showFolders), or the window loads again if it can't be.
   */
  aside.markChosen = (uuid) => {
    for (const b of aside.querySelectorAll('.sidebar-item')) {
      b.classList.toggle('is-active', b.dataset.folder === uuid);
    }
  };

  return aside;
}
