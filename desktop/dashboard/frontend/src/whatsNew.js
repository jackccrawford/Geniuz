// whatsNew.js — what has been kept since the Lately page was last looked at, for the
// New beside folders and the count beside Lately. A word, not a dot: the terracotta dot
// in the name is the name's own, and says nothing of what is new.
//
// No page in here, so it can be tested alone (desktop/dashboard/tests-js).

const SEEN_KEY = 'geniuz.lately.seen';
/** This window's look at Lately; whereabouts.js hands it to a window opened in this one's place. */
export const LOOK_KEY = 'geniuz.look';

/** The last look: `seen` the newest `created_at` shown, `looked` when that was; nulls before the first. */
export function readSeen() {
  try {
    const kept = JSON.parse(localStorage.getItem(SEEN_KEY) || 'null');
    if (kept && typeof kept.seen === 'string') return { seen: kept.seen, looked: typeof kept.looked === 'string' ? kept.looked : null };
  } catch { /* nothing is marked */ }
  return { seen: null, looked: null };
}

export function writeSeen(seen) {
  try { localStorage.setItem(SEEN_KEY, JSON.stringify({ seen, looked: new Date().toISOString() })); } catch { /* nothing is marked next time */ }
}

/**
 * The folders holding something kept after `since` that hasn't been looked at in the
 * folder itself: `opened` has, for each folder shown, its newest memory's time then.
 */
export function foldersWithNew(folders, since, opened = new Map()) {
  if (!since) return new Set();
  return new Set((folders || [])
    .filter((f) => f.last_written && f.last_written > since && !(f.last_written <= (opened.get(f.uuid) || '')))
    .map((f) => f.uuid));
}

/**
 * The look the window's marks are of: since when a memory is new, and the folders shown
 * since. It outlives the page being loaded again (a folder pinned or made), which is not
 * another look: `resume` gives it back once, to a Lately that is the first page drawn.
 */
export function windowLook(session) {
  let now = { since: null, looked: null, opened: [] };
  let resumed = null;
  try {
    const kept = JSON.parse(session.getItem(LOOK_KEY) || 'null');
    if (kept && typeof kept.since === 'string' && Array.isArray(kept.opened)) {
      // Only what could be a folder and a time: anything else would stop the window from opening.
      now = { ...kept, opened: kept.opened.filter((o) => Array.isArray(o) && typeof o[0] === 'string' && typeof o[1] === 'string') };
      resumed = now;
    }
  } catch { /* a look of its own */ }
  if (!now.since) now.since = readSeen().seen;
  const opened = new Map(now.opened);
  const keep = () => {
    try { session.setItem(LOOK_KEY, JSON.stringify({ since: now.since, looked: now.looked, opened: [...opened] })); } catch { /* until the next load */ }
  };
  return {
    get since() { return now.since; },
    opened,
    /** Lately has been drawn, marking what was kept after `since`. */
    lookedAt(since, looked) { now = { since, looked }; keep(); },
    /** A folder is on screen, up to its newest memory. */
    show(uuid, newest) { if (newest && !(newest <= (opened.get(uuid) || ''))) { opened.set(uuid, newest); keep(); } },
    /** Another page than Lately has been on screen, so the next Lately is a new look. */
    moveOn() { resumed = null; },
    resume() { const was = resumed; resumed = null; return was ? { seen: was.since, looked: was.looked } : null; },
  };
}

let look = null;
/** The one of this window, read when first asked for: a window opened again has been given its own by then. */
export const thisLook = () => (look ??= windowLook(sessionStorage));
