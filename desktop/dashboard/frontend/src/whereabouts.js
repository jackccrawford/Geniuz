// whereabouts.js — what the window goes back to when it is loaded again, and when it is
// opened again as a newer Geniuz.
//
// Loaded again (a folder made or pinned), the window keeps its page: that is this
// session's storage. Opened again, it is another program: the page, the folder and the
// words of a draft are handed over once, in storage that outlives it. No page in here,
// and the storages are given, so it can be tested alone (desktop/dashboard/tests-js).

import { LOOK_KEY } from './whatsNew.js';

const PLACE = 'geniuz.place';
const HANDOVER = 'geniuz.reopen';
const DRAFT = 'geniuz.keepDraft';
/** A handover is for the window that opens next, not for one opened another day. */
const GOOD_FOR = 2 * 60 * 1000;
const PAGES = ['lately', 'recent', 'remember', 'find', 'archived', 'status', 'settings', 'data'];
const KEPT = ['currentSurface', 'searchQuery', 'searchFolders', 'searchSince', 'sortDirection'];

const read = (storage, key) => {
  try { return JSON.parse(storage.getItem(key) || 'null'); } catch { return null; }
};
const write = (storage, key, value) => {
  try { storage.setItem(key, JSON.stringify(value)); return true; } catch { return false; }
};
const pick = (state) => Object.fromEntries(KEPT.filter((k) => state[k] !== undefined).map((k) => [k, state[k]]));
const sound = (place) => (place && PAGES.includes(place.currentSurface) ? pick(place) : null);

export function notePlace(session, state) {
  write(session, PLACE, pick(state));
}

/** Go to this page the next time the window loads. */
export function landOn(session, surface) {
  write(session, PLACE, { ...(read(session, PLACE) || {}), currentSurface: surface });
}

/** Hand the window's place, folder and draft to the one that opens next. False where it can't be kept. */
export function handOver(local, session, state, folder, now = Date.now()) {
  return write(local, HANDOVER, { at: now, place: pick(state), folder: folder || null, draft: read(session, DRAFT), look: read(session, LOOK_KEY) });
}

export function takeBackHandover(local) {
  try { local.removeItem(HANDOVER); } catch { /* it is too old soon enough */ }
}

/**
 * Where the window starts: what was handed over, once; else the page it was on when it
 * was last loaded; else null, for the page a new window opens on.
 *
 * @returns {{ place: object | null, folder: string | null }}
 */
export function whereToStart(local, session, now = Date.now()) {
  const given = read(local, HANDOVER);
  takeBackHandover(local);
  // A window that has a place already is not the one it was handed to: it was to be
  // opened again and wasn't, and its own draft may have gone on since.
  const own = sound(read(session, PLACE));
  if (own) return { place: own, folder: null };
  if (given && now - given.at >= 0 && now - given.at < GOOD_FOR) {
    if (given.draft) write(session, DRAFT, given.draft);
    if (given.look) write(session, LOOK_KEY, given.look);
    return { place: sound(given.place), folder: typeof given.folder === 'string' ? given.folder : null };
  }
  return { place: null, folder: null };
}
