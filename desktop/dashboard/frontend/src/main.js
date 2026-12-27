// main.js — entry point. Bootstraps the app, mounts sidebar, routes surfaces.

import * as api from './api.js';
import { sidebar, wireCollapse, keepSidebarPlace } from './components/sidebar.js';
import * as recent from './surfaces/recent.js';
import * as lately from './surfaces/lately.js';
import * as remember from './surfaces/remember.js';
import * as find from './surfaces/find.js';
import * as archived from './surfaces/archived.js';
import * as status from './surfaces/status.js';
import * as settings from './surfaces/settings.js';
import * as dataSurface from './surfaces/data.js';
import * as placeholder from './surfaces/placeholder.js';
import { subscribe, getState, setState, navigate } from './store.js';
import { openMemory } from './components/memoryModal.js';
import { openShortcuts } from './components/shortcutsDialog.js';

// Read once as the window opens, so the forms know the autocorrect setting when drawn.
api.getSettings().catch(() => {});

// A file dropped anywhere must never replace the window: left alone, the web view
// opens it like a browser would, with no way back. A surface that takes drops
// (the Keep form) handles its own; everything else is refused here.
// Only files are refused: dragging words into a text box still works.
const carriesFiles = (e) => [...(e.dataTransfer?.types || [])].includes('Files');
window.addEventListener('dragover', (e) => { if (carriesFiles(e)) e.preventDefault(); });
window.addEventListener('drop', (e) => { if (carriesFiles(e)) e.preventDefault(); });
import { openFolderDialog } from './components/folderDialog.js';
import { isNoFolders } from './components/noFolders.js';
import { pageDrawer } from './place.js';
import { folderSwitcher } from './folderSwitch.js';
import { leftOn, noteLeft, notePlace, handOver, takeBackHandover, whereToStart } from './whereabouts.js';
import { askWhen, lookAtStatus, lookNowAndThen, sayWhatNeeds } from './statusMark.js';
import { followModel } from './modelNote.js';
import { showClosingNote } from './closingNote.js';
import { openFacePicker } from './components/facePicker.js';

// Tag the document so CSS can target Tauri-specific rules.
if (window.__TAURI__) {
  document.documentElement.classList.add('is-tauri');
}
// A Mac draws our header under its window buttons; other systems keep their
// own title bar, so nothing here makes room for it.
if (/Mac/.test(navigator.platform)) {
  document.documentElement.classList.add('os-mac');
}

let toggleSidebar = () => {};
// The sidebar, once it is drawn: showing another folder draws its folders again.
let aside = null;

const SURFACE_MOUNTS = {
  lately: lately.mount,
  recent: recent.mount,
  remember: remember.mount,
  find: find.mount,
  archived: archived.mount,
  status: status.mount,
  settings: settings.mount,
  data: dataSurface.mount,
};

async function bootstrap() {
  // Back where it was, if it was loaded or opened again. A new window opens where the last
  // one was closed, or on Lately: where Settings says so, or that folder isn't there.
  let start = whereToStart(localStorage, sessionStorage);
  const left = !start.place && leftOn(localStorage);
  if (left && await api.getSettings().then((s) => s.open_where_left !== false, () => false)) start = left;
  if (start.place) setState(start.place);
  // Bootstrap meta first so the sidebar knows the version + counts.
  let version = '—';
  let dataDir = null;
  let stats = { total_memories: null };
  let folders = null;
  let noFolders = false;
  if (api.isTauri()) {
    // Known with or without a folder: a first launch, with none, still shows them.
    try {
      [version, dataDir] = await Promise.all([
        api.getAppVersion(),
        api.getDataDir(),
      ]);
    } catch (e) {
      console.error('[geniuz] bootstrap failed:', e);
    }
    try {
      // Gone since: the first one, on Lately, not on another folder's page.
      if (start.folder) await api.viewFolder(start.folder).catch(() => { if (start === left) setState({ currentSurface: 'lately' }); });
      folders = await api.bindCurrentFolder();
      stats = await api.getFolderStats();
    } catch (e) {
      // A first launch, before any folder is made, is not a failure: each page says so.
      noFolders = isNoFolders(e);
      if (!noFolders) console.error('[geniuz] bootstrap failed:', e);
      // None to show may still be some put away, or on a drive that isn't there: the pages
      // and the sidebar say which, so nobody is greeted as new whose folders are only hidden.
      else folders = await api.listFolders().catch(() => null); // null: said as unread
    }
  }
  setState({ appVersion: version, dataDir, folders, noFolders });
  // With no folder yet, the page that says how to make one.
  if (noFolders && getState().currentSurface === 'lately') setState({ currentSurface: 'recent' });
  // The menu lists folders, so it follows whatever this load found.
  if (api.isTauri()) api.refreshMenu(true).catch((e) => console.error('[geniuz] menu:', e));

  // Sidebar
  const appShell = document.getElementById('app-shell');
  appShell.innerHTML = '';
  aside = sidebar({
    version,
    folders,
    stats: {
      totalMemories: stats.total_memories ?? null,
      storageBytes: stats.storage_bytes ?? null,
    },
  });
  appShell.appendChild(aside);
  requestAnimationFrame(() => keepSidebarPlace(aside));

  // Main mount target
  const mainHost = document.createElement('div');
  mainHost.id = 'main-host';
  mainHost.style.flex = '1';
  mainHost.style.minWidth = '0';
  mainHost.style.display = 'flex';
  mainHost.style.flexDirection = 'column';
  appShell.appendChild(mainHost);

  // The strip across the top of a Mac window: drags it, and holds the toggle.
  const topbar = document.createElement('div');
  topbar.className = 'window-topbar';
  topbar.setAttribute('data-tauri-drag-region', '');
  document.querySelector('.window-frame').appendChild(topbar);
  toggleSidebar = wireCollapse(appShell, topbar);

  // Re-render whenever the surface changes, then render it. Subscribe
  // first: a surface that changes state while it mounts would otherwise
  // change it before anyone listened, and draw nothing.
  subscribe((s) => { notePlace(sessionStorage, s); noteLeft(localStorage, s); renderSurface(mainHost); });
  notePlace(sessionStorage, getState());
  noteLeft(localStorage, getState());
  if (api.isTauri()) {
    watchStatus();
    // A memory kept or looked for is what brings the model here, the first time.
    const { wanted } = followModel({ read: api.searchModel, say: (line) => aside.showModel(line) });
    document.addEventListener('geniuz:keeping', wanted);
    document.addEventListener('geniuz:find', (ev) => { if (ev.detail?.query) wanted(); });
  }
  await renderSurface(mainHost);
}

// Whether anything on Status needs attention, for the mark beside it in the sidebar.
function watchStatus() {
  const { ask } = lookNowAndThen({
    look: () => lookAtStatus(api, getState()),
    say: (needs) => sayWhatNeeds(needs),
    may: () => !document.hidden && getState().currentSurface !== 'status',
  });
  askWhen(ask, { win: window, doc: document, subscribe, state: getState });
}

// A Geniuz installed over the one this window is running: once seen, said in the
// sidebar for as long as the window stays open. Asked when a page is drawn, when the
// window comes to the front, and with the folders' counts.
let outdated = false;
async function checkOutdated() {
  if (outdated || !api.isTauri()) return;
  try {
    outdated = await api.windowOutdated();
  } catch (e) {
    console.error('[geniuz] asking whether this window is outdated failed:', e);
  }
  if (!outdated) return;
  // Said once, so it is kept as well: a page still being drawn isn't listening yet.
  setState({ outdated: true });
  for (const n of document.querySelectorAll('.sidebar-notice')) n.hidden = false;
  document.dispatchEvent(new CustomEvent('geniuz:outdated'));
}

// The notice's button: the window opens again as the newer Geniuz, on the page and the
// folder it shows and with the words of a draft. Not over what can't be handed on.
document.addEventListener('geniuz:reopen', async (ev) => {
  const say = ev.detail || (() => {});
  if (remember.holdsMore() || document.querySelector('#main-host [data-busy]')) {
    say('Finish what is under way first.');
    return;
  }
  const s = getState();
  if (!handOver(localStorage, sessionStorage, s, (s.folders?.folders || []).find((f) => f.current)?.uuid)) {
    // Nowhere to put a draft: the person closes the window themselves, knowing it.
    say(null);
    return;
  }
  try {
    await api.reopenWindow();
  } catch (e) {
    takeBackHandover(localStorage);
    console.error('[geniuz] opening the window again failed:', e);
    say(String(e?.message || e));
  }
});

// Each page is drawn into a place of its own (see place.js), so one that was left
// while it was still reading can't draw over the page asked for after it.
let pages = null;
async function renderSurface(mainHost) {
  checkOutdated();
  pages ??= pageDrawer(mainHost, () => {
    const place = document.createElement('div');
    place.className = 'surface-place';
    return place;
  });
  const s = getState();
  // Re-render when surface OR a navigation input changes
  // (sortDirection for memory list ordering).
  // searchQuery is deliberately NOT in the key — find is now submit-based, so
  // typing should mirror to state without triggering a remount + re-search.
  // The folder on screen is part of it where the page is about that folder: another
  // folder is another page. The rest are left as they are when the folder changes under
  // them. Keep and Export name the folder they are for, and drawn again would name
  // another; Settings would lose a press or an answer, Lately its marks, and Find the
  // days it was narrowed to. The first folder of all does draw them again.
  const aboutNoFolder = ['remember', 'data', 'settings', 'lately', 'find'].includes(s.currentSurface);
  const folder = s.noFolders ? 'none' : aboutNoFolder ? '' : (s.folders?.folders || []).find((f) => f.current)?.uuid || '';
  const key = `${s.currentSurface}|${s.sortDirection || 'desc'}|${folder}`;
  const mounter = SURFACE_MOUNTS[s.currentSurface];
  // The list of memories takes the place of whatever is on screen only once it has
  // drawn: going from one folder to the next, or turning the order round, shows no
  // empty window in between. Other pages put the cursor in a box as they open, which
  // needs them on screen as they draw.
  await pages.draw(key, (place) => (mounter ? mounter(place) : placeholder.mount(place, s.currentSurface)), {
    keepLast: s.currentSurface === 'recent',
  });
}

// Show another folder in this window. The window is not loaded again, as it used to be:
// that emptied it, drew the sidebar from nothing and read everything a second time,
// and was the wait between one folder and the next. The program is told which folder
// this window shows now, the sidebar's folders are drawn again in place, and the list of
// memories is drawn by renderSurface, which keeps the list that was there until the new
// one is ready. A page always shows one folder's memories under that folder's own name:
// the name and the list are read together, after the program has been told.
// What was asked for last is what the window ends on (folderSwitch.js).
const showFolder = folderSwitcher({
  onScreen: () => (getState().folders?.folders || []).find((f) => f.current)?.uuid,
  surface: () => getState().currentSurface,
  asks: () => getState().asks,
  chosen: (uuid) => aside?.markChosen(uuid),
  read: async (uuid) => {
    await api.viewFolder(uuid);
    return api.bindCurrentFolder();
  },
  show: (folders, surface) => {
    aside?.showFolders(folders);
    api.refreshMenu(true).catch((e) => console.error('[geniuz] menu:', e));
    setState({ folders, noFolders: false, currentSurface: surface });
    // The size at the sidebar's foot is asked for last: nothing waits for it.
    const uuid = folders.folders.find((f) => f.current)?.uuid;
    api.getFolderStats(uuid).then((stats) => {
      if ((getState().folders?.folders || []).find((f) => f.current)?.uuid === uuid) aside?.showStorage(stats.storage_bytes ?? null);
    }).catch((e) => console.error('[geniuz] reading the folder\'s size failed:', e));
  },
  stay: () => navigate('recent'),
  failed: (e) => {
    // A folder that has gone, or anything else unexpected: load the window again, which
    // reads everything afresh and says what it finds.
    console.error('[geniuz] showing the folder failed:', e);
    location.reload();
  },
});
document.addEventListener('geniuz:show-folder', (ev) => { if (ev.detail) showFolder(ev.detail); });

// Choose a folder's icon: from its page (the face beside its name) or from its menu in
// the sidebar. The chooser keeps each choice as it is made and paints the folder's
// face wherever it is on the page; the list is kept here for what is drawn next.
document.addEventListener('geniuz:choose-face', (ev) => {
  const { uuid, anchor } = ev.detail || {};
  const folder = (getState().folders?.folders || []).find((f) => f.uuid === uuid);
  if (!folder) return;
  const row = [...document.querySelectorAll('.sidebar-folder')].find((b) => b.dataset.folder === uuid);
  const at = anchor || row?.querySelector('.sidebar-face') || row || document.querySelector('.sidebar-find');
  if (!at) return;
  openFacePicker(folder, at, {
    opener: anchor || row?.querySelector('.sidebar-folder__more') || at,
    // Only the face: the list the program answers with can already name another folder
    // as the one on screen, if one was pressed meanwhile.
    onChange: (_list, kept) => {
      const now = getState().folders;
      if (!now) return;
      setState({ folders: { ...now, folders: now.folders.map((f) => (f.uuid === kept.uuid ? { ...f, face: kept.face, tint: kept.tint } : f)) } });
      document.dispatchEvent(new CustomEvent('geniuz:look', { detail: { uuid: kept.uuid, tint: kept.tint } }));
    },
  });
});

// Find is a box at the top of the sidebar. Asked for from the menu or by its keys, the
// cursor goes there; a sidebar that is narrow is opened first, since the box is not
// shown in it.
function focusFind() {
  if (document.querySelector('.is-collapsed')) (toggleSidebar.reveal || toggleSidebar)();
  requestAnimationFrame(() => {
    const box = document.querySelector('.sidebar-find__input');
    if (box) { box.focus(); box.select(); }
  });
}
document.addEventListener('geniuz:focus-find', focusFind);

// Something to find, from the sidebar's box (every folder) or a folder's menu (that
// folder, with nothing typed yet). The Find page is drawn again even if it is the page
// on screen, so it starts from what was asked.
document.addEventListener('geniuz:find', (ev) => {
  const { query = '', folders = null, since = null } = ev.detail || {};
  pages?.forget();
  navigate('find', { searchQuery: query, searchFolders: folders, searchSince: since });
  // Nothing typed yet: the cursor goes to the one box there is.
  if (!query) focusFind();
});

// Keep, in a folder chosen from that folder's menu. A draft already on the page stays;
// only the folder it will go to changes.
document.addEventListener('geniuz:keep', (ev) => {
  remember.keepIn(ev.detail || null);
  navigate('remember');
});

// Wire native menu + tray events from Rust → surface navigation / actions.
// IDs match those declared in setup() in src/lib.rs.
async function wireMenuEvents() {
  if (!window.__TAURI__) return;
  const { listen } = window.__TAURI__.event;

  const handleNav = async (id) => {
    switch (id) {
      case 'menu_keep':
        navigate('remember');
        break;
      case 'menu_new_folder':
        openFolderDialog();
        break;
      case 'menu_archived':
        navigate('archived');
        break;
      case 'menu_lately':
        navigate('lately');
        break;
      case 'menu_recent':
      case 'tray_recent':
        navigate('recent');
        break;
      case 'menu_find':
      case 'tray_find':
        focusFind();
        break;
      case 'menu_status':
      case 'tray_status':
        navigate('status');
        break;
      case 'menu_settings':
      case 'tray_settings':
        navigate('settings');
        break;
      case 'menu_shortcuts':
        openShortcuts();
        break;
      case 'menu_export':
        navigate('data');
        break;
      case 'menu_sidebar':
        toggleSidebar();
        break;
      case 'menu_all_folders': {
        // The menu shows a shortlist; the sidebar's filter reaches the rest.
        // A collapsed sidebar hides the filter, so open it first.
        if (document.querySelector('.is-collapsed')) (toggleSidebar.reveal || toggleSidebar)();
        requestAnimationFrame(() => {
          const filter = document.querySelector('.sidebar-folders__filter');
          if (filter) { filter.focus(); filter.select(); }
        });
        break;
      }
      case 'menu_refresh':
        // Read the sidebar's counts again, and draw the page again from what is
        // stored now: the page draws only when its key changes, so forget the key.
        // Keep is left as it is: it holds a draft, its images, maybe a keep under way.
        // So is a page that marks itself busy (unsaved settings, an export under way).
        refreshFolderCounts().catch((e) => console.error('[geniuz] refreshing counts failed:', e));
        if (getState().currentSurface === 'remember') break;
        if (document.querySelector('#main-host [data-busy]')) break;
        pages?.forget();
        setState({ _refresh: Date.now() });
        break;
      // menu_about and menu_website are handled in Rust (src/lib.rs
      // on_menu_event) and never reach the frontend.
      default:
        if (id.startsWith('memory:')) {
          // One memory, asked for from outside the window (a row of the Mac menu):
          // shown as an address in a memory's text is, whichever folder it's in. The
          // window stays on the folder and the page it shows.
          const [, folder, uuid] = id.split(':');
          if (folder && uuid) openMemory(uuid, { folder });
          break;
        }
        if (id.startsWith('menu_folder:')) {
          showFolder(id.slice('menu_folder:'.length));
          break;
        }
        console.warn('[geniuz] unhandled nav event:', id);
    }
  };

  await listen('menu', (event) => handleNav(event.payload));
  await listen('tray-nav', (event) => handleNav(event.payload));
  await listen('closing', showClosingNote);
  // A page asked for before this was listening (the Mac menu bar's Settings).
  api.takeStartupNav().then((id) => { if (id) handleNav(id); }).catch(() => {});
}

// Memories arrive from agents and the command line while the window is open, so
// the sidebar's counts follow the folders instead of staying as they were at load.
async function refreshFolderCounts(list) {
  checkOutdated();
  const fresh = list || await api.listFolders();
  // A folder made, renamed, archived or moved elsewhere (the command line, an
  // agent) changes the list itself, and the menu lists folders too: reload for
  // that, unless a draft is open. Counts alone are updated in place.
  // A folder can show twice (Recent repeats it in its own group), so compare the
  // set of folders, not the rows.
  const rows = [...document.querySelectorAll('.sidebar-folder[data-folder]')];
  const shown = [...new Set(rows.map((r) => `${r.dataset.folder}:${r.getAttribute('aria-label')}`))].sort().join('|');
  const now = (fresh.folders || []).map((f) => `${f.uuid}:${f.name}:${f.tree || ''}`).sort().join('|');
  const was = (getState().folders?.folders || []).map((f) => `${f.uuid}:${f.name}:${f.tree || ''}`).sort().join('|');
  const listChanged = shown !== (fresh.folders || []).map((f) => `${f.uuid}:${f.name}`).sort().join('|') || (was && was !== now);
  // Never reload away work in progress: a draft, an open dialog (New/Edit folder), or a
  // page that says it is busy (Settings changed and not saved, an export under way).
  // This is where the menu's Refresh, the window coming to the front and the timer all
  // arrive, so the page's word is honoured here and not only for the menu.
  const busy = getState().currentSurface === 'remember' || document.querySelector('dialog[open]')
    || document.querySelector('#main-host [data-busy]');
  // The first folder made while the window had none (the command line, an agent, another
  // window) ends the "no folders yet" pages. Keep has no draft on its page then, but an
  // open dialog and a busy page (Settings changed and not saved) are still left alone:
  // the reload comes on a later pass, once they are done.
  if (getState().noFolders && (fresh.folders || []).length
    && !document.querySelector('dialog[open]') && !document.querySelector('#main-host [data-busy]')) {
    location.reload();
    return fresh;
  }
  if (rows.length && listChanged && !busy) {
    location.reload();
    return fresh;
  }
  for (const f of fresh.folders || []) {
    for (const el of document.querySelectorAll(`.sidebar-item[data-folder="${CSS.escape(f.uuid)}"] .sidebar-item__count`)) {
      if (el.textContent !== String(f.memories)) el.textContent = f.memories;
    }
  }
  // The sidebar re-sorts by count if that is the order the person chose.
  document.dispatchEvent(new CustomEvent('geniuz:folder-counts', { detail: fresh.folders || [] }));
  // And here, for the pages drawn from now on. After the event: the sidebar tells what has
  // changed from what it held, and holds the same folders until one's icon is changed.
  const held = new Map((getState().folders?.folders || []).map((f) => [f.uuid, f]));
  for (const { uuid, memories, last_written } of fresh.folders || []) {
    const f = held.get(uuid);
    if (f) Object.assign(f, { memories, last_written });
  }
  return fresh;
}

// The window keeps showing the folder chosen here. A reload here only follows a
// folder that vanished.
window.addEventListener('focus', async () => {
  if (!api.isTauri()) return;
  try {
    const fresh = await refreshFolderCounts();
    // Don't reload away a draft. It's bound to the folder it names, so it stays right.
    if (getState().currentSurface === 'remember') return;
    // Nor a page that says it is busy (Settings changed and not saved, an export
    // under way): the reload follows once it no longer is.
    if (document.querySelector('#main-host [data-busy]')) return;
    const shown = (getState().folders?.folders || []).find((f) => f.current)?.uuid;
    const now = fresh.folders.find((f) => f.current)?.uuid;
    if (shown && now && shown !== now) location.reload();
  } catch (e) {
    console.error('[geniuz] checking the folder failed:', e);
  }
});

// And while the window stays open and visible, every 15 seconds.
setInterval(() => {
  if (!api.isTauri() || document.hidden) return;
  refreshFolderCounts().catch((e) => console.error('[geniuz] refreshing counts failed:', e));
}, 15_000);

// An address in any memory's text opens that memory, whichever folder it's in.
document.addEventListener('click', async (ev) => {
  const chip = ev.target.closest?.('.sptr');
  if (!chip) return;
  ev.stopPropagation();
  ev.preventDefault();
  try {
    const target = await api.resolveAddress(chip.textContent.trim());
    if (target) {
      openMemory(target.uuid, { folder: target.folder });
    } else {
      chip.classList.add('is-missing');
      chip.title = 'No memory at this address in your folders';
      // Say so where they clicked: a faded pill alone read as a dead click.
      noteUnderChip(chip, `Not in your folders: ${chip.textContent.trim()}`);
    }
  } catch (e) {
    console.error('[geniuz] opening an address failed:', e);
  }
}, true);

/** A short note just under a pill, gone after a few seconds or on the next click. */
function noteUnderChip(chip, text) {
  document.querySelector('.sptr-note')?.remove();
  const note = document.createElement('div');
  note.className = 'sptr-note';
  note.setAttribute('role', 'status');
  note.textContent = text;
  const r = chip.getBoundingClientRect();
  note.style.left = `${Math.max(8, Math.min(r.left, window.innerWidth - 320))}px`;
  note.style.top = `${r.bottom + 6}px`;
  document.body.appendChild(note);
  const gone = () => {
    note.remove();
    document.removeEventListener('scroll', gone, true);
    document.removeEventListener('mousedown', gone, true);
  };
  setTimeout(gone, 3500);
  document.addEventListener('scroll', gone, true);
  // The next click anywhere dismisses it; added after this click has finished.
  setTimeout(() => document.addEventListener('mousedown', gone, true), 0);
}

bootstrap();
wireMenuEvents();
