// lately.js — the shape of the "Lately" page: what was kept in every folder, newest
// first. Nothing here touches the page.

/**
 * Memories, newest first, as days and, inside a day, runs: memories that follow one
 * another in the same folder stand under that folder's name once, the way messages
 * from one person do. A memory is new when it was kept after `seenBefore`, the time of
 * the newest memory shown when this page was last looked at; with no such time (the
 * first look) nothing is marked.
 *
 * @param {{ uuid: string, created_at: string, folder: string }[]} memories
 * @param {string | null} seenBefore   a `created_at`, or null
 * @param {(at: string) => string} dayKey   which day a time falls on, on this computer
 * @returns {{ days: { at: string, runs: { folder: string, items: any[] }[] }[], fresh: number }}
 */
export function groupLately(memories, seenBefore, dayKey) {
  const days = [];
  let fresh = 0;
  for (const m of memories || []) {
    const isNew = !!seenBefore && m.created_at > seenBefore;
    if (isNew) fresh += 1;
    const key = dayKey(m.created_at);
    let day = days[days.length - 1];
    if (!day || day.key !== key) {
      day = { key, at: m.created_at, runs: [] };
      days.push(day);
    }
    let run = day.runs[day.runs.length - 1];
    if (!run || run.folder !== m.folder) {
      run = { folder: m.folder, items: [] };
      day.runs.push(run);
    }
    run.items.push({ ...m, isNew });
  }
  return { days: days.map(({ at, runs }) => ({ at, runs })), fresh };
}

/** "1,204 memories in 9 folders", in the reader's own way of writing numbers. */
export function latelyCounts(total, folders, number = (n) => String(n)) {
  if (!total) return 'Nothing has been kept yet.';
  const memories = `${number(total)} ${total === 1 ? 'memory' : 'memories'}`;
  return folders === 1 ? `${memories} in one folder` : `${memories} in ${number(folders)} folders`;
}

/**
 * Where the list so far ends, for asking for what comes after it: the time of its
 * oldest memory, and the IDs of the memories on it that were kept in that second
 * (others kept in the same second may not be on it yet). Null for an empty list.
 *
 * @param {{ uuid: string, created_at: string }[]} loaded   newest first
 * @returns {{ at: string, shown: string[] } | null}
 */
export function pageAfter(loaded) {
  const last = (loaded || [])[(loaded || []).length - 1];
  if (!last) return null;
  return { at: last.created_at, shown: loaded.filter((m) => m.created_at === last.created_at).map((m) => m.uuid) };
}

/** `loaded` with `next` after it, leaving out any memory already there. */
export function withNextPage(loaded, next) {
  const have = new Set((loaded || []).map((m) => m.uuid));
  return [...(loaded || []), ...(next || []).filter((m) => !have.has(m.uuid))];
}

/** The newest time among what is shown: what the next look counts as seen. */
export function newestOf(memories) {
  let newest = null;
  for (const m of memories || []) if (!newest || m.created_at > newest) newest = m.created_at;
  return newest;
}

/** A run of more than this many memories in one folder is folded to its first few. */
export const RUN_WHOLE = 4;
const RUN_SHOWN = 3;

/**
 * What of a run stands on the page: all of a short one, the newest few of a long one,
 * unless it has been opened. `rest` is how many more there are, `restNew` how many of
 * those are new.
 */
export function foldRun(items, opened = false) {
  if (opened || items.length <= RUN_WHOLE) return { shown: items, rest: 0, restNew: 0 };
  const rest = items.slice(RUN_SHOWN);
  return { shown: items.slice(0, RUN_SHOWN), rest: rest.length, restNew: rest.filter((m) => m.isNew).length };
}

const wordsOf = (s) => String(s || '').toLowerCase().match(/[\p{L}\p{M}\p{N}]+/gu) || [];

/**
 * The words that go under a headline in a list, where there is room for two lines: no
 * empty lines, no ruled ones, no heading marks, and no first line that says what the headline has
 * just said. A preview only: the memory opens as it was written.
 */
export function openingWords(body, gist) {
  // Inside a fence nothing is a heading: "# rm -rf build" there is a command someone turned
  // off, and must not read as one to run.
  let fenced = ''; // the marks the fence was opened with
  const lines = [];
  for (const raw of String(body || '').split('\n')) {
    const l = raw.trim();
    const marks = l.match(/^(`{3,}|~{3,})(.*)$/);
    // (Words with a backtick in them after backticks are code in a line, not a fence.)
    if (!fenced && marks && !(marks[1][0] === '`' && marks[2].includes('`'))) { fenced = marks[1]; continue; }
    // Closed by the same marks, as many or more, and nothing after them.
    if (fenced && marks && marks[1].startsWith(fenced) && !marks[2].trim()) { fenced = ''; continue; }
    if (!l) continue;
    if (fenced) lines.push(raw.trimEnd());
    else if (!/^([-=_*])(\s*\1){2,}$/.test(l)) lines.push(l.replace(/^#{1,6}\s+/, ''));
  }
  const said = new Set(wordsOf(gist));
  const first = wordsOf(lines[0]);
  // Every word of it, in a line long enough to be a repeat and not a chance.
  if (lines.length > 1 && first.length >= 3 && first.every((w) => said.has(w))) lines.shift();
  return lines.join('\n');
}
