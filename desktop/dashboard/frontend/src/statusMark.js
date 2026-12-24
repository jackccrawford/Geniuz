// statusMark.js — when to look whether something on Status needs attention, what the look
// finds, and the mark beside Status in the sidebar that says so.
//
// A look asks the system for its programs and reads the folder on screen: a fifth of a
// second of other programs' work, so it is not done on a clock that anyone would notice. It
// is done a moment after the window opens, when the window comes to the front (which is what
// it does after an app was opened again), when another folder is shown, when Status is left,
// and now and then while the window can be seen: sooner while there is a mark, which must
// not outlast what it stands for. While Status is on screen it looks for itself, and says
// what it finds here.

import { OUTDATED } from './outdated.js';
import { whatNeeds } from './statusSummary.js';

const SAID = 'geniuz:status-needs';

/** Said by whoever looked: whether anything on Status needs attention. */
export const sayWhatNeeds = (needs, doc = document) => doc.dispatchEvent(new CustomEvent(SAID, { detail: !!needs }));

/** `mark` is told each time it is said, for as long as `there` says that the mark is on the page. */
export function onWhatNeeds(mark, there, doc = document) {
  doc.addEventListener(SAID, function follow(ev) {
    if (!there()) { doc.removeEventListener(SAID, follow); return; }
    mark(ev.detail);
  });
}

/** What Status in the sidebar is called, with the mark and without: never by its colour alone. */
export const statusWords = (needs) => (needs
  ? { label: 'Status, something needs your attention', tip: 'Status \u00b7 needs your attention', title: 'Something needs your attention' }
  : { label: 'Status', tip: 'Status', title: '' });

/**
 * One look: true where something needs attention, null where that couldn't be told. By the
 * page's own list, so the two agree.
 *
 * @param {{ getStatus: Function, serversRunning: Function, getUpdate: Function, searchModel: Function }} api
 */
export async function lookAtStatus(api, { noFolders = false, folders: list = null, outdated = false } = {}) {
  if (noFolders) return false; // the page has nothing then that can be unwell
  try {
    const [status, servers, checked, model] = await Promise.all([
      api.getStatus(), api.serversRunning(), api.getUpdate().catch(() => null), api.searchModel().catch(() => null),
    ]);
    if (!status || !servers) return null;
    return whatNeeds({ status, servers, model, list, update: checked?.newer || null, stale: (outdated || status.replaced_since_start) && OUTDATED }).needs.length > 0;
  } catch { return null; }
}

/** After the window opens, so that it is not in the way of the first page. */
export const FIRST_LOOK = 2000;
/** Going back and forth between two windows asks no oftener than this. */
export const APART = 10_000;
/** With nothing else to ask for one. */
export const NOW_AND_THEN = 5 * 60_000;
/** The same, while there is a mark. */
export const WHILE_MARKED = 60_000;

/**
 * Looks when asked, one at a time and not too close together; one asked for too soon is
 * done as soon as it may be, so that nothing put right is missed.
 *
 * @param {{ look: () => Promise<boolean | null>, say: (needs: boolean) => void, may?: () => boolean }} how
 *   `look` answers null where it couldn't be told, and then what was said stands; `may` says
 *   whether a look is wanted when its time comes (not while the window is hidden), and
 *   whether its answer still is.
 * @returns {{ ask: () => void }}
 */
export function lookNowAndThen({ look, say, may = () => true }) {
  let last = -Infinity;
  let timer = null;
  let due = Infinity;
  let looking = false;
  let marked = false;
  const ask = (wait = 0) => {
    // (A clock set back would leave the last look in the future, and the next long after it.)
    const now = Date.now();
    const at = Math.max(now + wait, Math.min(last, now) + APART);
    if (timer && due <= at) return;
    clearTimeout(timer);
    due = at;
    timer = setTimeout(async () => {
      timer = null;
      due = Infinity;
      if (looking) { ask(APART); return; }
      if (may()) {
        looking = true;
        const needs = await look().catch(() => null);
        looking = false;
        last = Date.now();
        if (needs !== null && may()) { marked = needs; say(needs); }
      }
      ask(marked ? WHILE_MARKED : NOW_AND_THEN);
    }, at - now);
  };
  ask(FIRST_LOOK);
  return { ask: () => ask() };
}

/**
 * What asks for a look: the window coming to the front, a newer Geniuz installed, another
 * folder shown (part of what Status says is about the one on screen), and Status left.
 */
export function askWhen(ask, { win, doc, subscribe, state }) {
  win.addEventListener('focus', () => ask());
  doc.addEventListener('geniuz:outdated', () => ask());
  const shown = (s) => (s.folders?.folders || []).find((f) => f.current)?.uuid;
  let folder = shown(state());
  let page = state().currentSurface;
  subscribe((s) => {
    const wanted = shown(s) !== folder || (page === 'status' && s.currentSurface !== 'status');
    folder = shown(s);
    page = s.currentSurface;
    if (wanted) ask();
  });
}
