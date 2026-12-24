// days.js — the mosaic of days on the Lately page: one tile for each day, laid out in
// weeks: half a year, or as much of the last year as there is room and memories for. Nothing here touches the page, so it can be tested
// alone (desktop/dashboard/tests-js).

const pad = (n) => String(n).padStart(2, '0');

/** A day on this computer, as the program names it: "2026-12-21". */
export const dayName = (d) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;

/** The day a name stands for, at noon, so no change of clocks moves it to another. */
export function dayOf(name) {
  const [y, m, d] = String(name).split('-').map(Number);
  return new Date(y, m - 1, d, 12);
}

/**
 * The day a week begins on where the reader is, as Date counts days (0 is Sunday): Sunday
 * in the United States, Monday in most of Europe. Sunday where it can't be told.
 */
export function weekBegins(locale = new Intl.DateTimeFormat().resolvedOptions().locale) {
  try {
    const l = new Intl.Locale(locale);
    return ((l.getWeekInfo?.() ?? l.weekInfo)?.firstDay ?? 7) % 7;
  } catch { return 0; }
}

/** How many days into its week a day is, in weeks that begin on `begins`. */
const intoWeek = (d, begins) => (d.getDay() - begins + 7) % 7;

/** The days named beside the mosaic, and the row each is in: every other one, as there is room for. */
export const daysBeside = (begins) => [1, 3, 5].map((day) => ({ row: (day - begins + 7) % 7, day })).sort((a, b) => a.row - b.row);

/** On fewer days than this, the busiest is not singled out: "the busiest, with 1" says nothing. */
const DAYS_ENOUGH = 7;

/**
 * How bright each day is, among the days that hold something: 1 for the quieter half,
 * 2 for most of the rest, 3 for the busy few and 4 for the busiest day of all, where
 * one day is that. A day's
 * place among the others, not its share of the most: one enormous day would otherwise
 * leave every other tile dark.
 */
export function levels(counts) {
  const kept = [...counts].filter(([, n]) => n > 0).sort((a, b) => a[1] - b[1] || (a[0] < b[0] ? -1 : 1));
  const out = new Map();
  const most = kept.at(-1)?.[1];
  const one = kept.length >= DAYS_ENOUGH && kept.at(-2)[1] < most;
  kept.forEach(([day, n]) => {
    // Days with the same count are equally bright.
    const at = kept.findIndex(([, other]) => other === n) / kept.length;
    out.set(day, one && n === most ? 4 : at < 0.5 ? 1 : at < 0.85 ? 2 : 3);
  });
  return out;
}

/**
 * The mosaic: `weeks` columns of seven days, the last one holding today. A week begins on
 * `begins`, a day of the week as Date counts them (0 is Sunday). Days still to come are null.
 *
 * @param {{ date: string, count: number }[]} counted
 * @param {Date} today
 * @returns {{ weeks: ({ day: string, count: number, level: number } | null)[][], total: number, busiest: { day: string, count: number } | null }}
 */
export function mosaicOfDays(counted, today, weeks = 26, begins = 0) {
  const names = [];
  const start = new Date(today.getFullYear(), today.getMonth(), today.getDate() - intoWeek(today, begins) - (weeks - 1) * 7, 12);
  for (let i = 0; i < weeks * 7; i += 1) {
    const d = new Date(start.getFullYear(), start.getMonth(), start.getDate() + i, 12);
    names.push(dayName(d));
  }
  const last = dayName(today);
  const said = new Map((counted || []).map((c) => [c.date, c.count]));
  const counts = new Map(names.filter((n) => n <= last).map((n) => [n, said.get(n) || 0]));
  const bright = levels(counts);
  const cells = names.map((day) => (counts.has(day) ? { day, count: counts.get(day), level: bright.get(day) || 0 } : null));
  const total = [...counts.values()].reduce((a, b) => a + b, 0);
  const top = [...bright].find(([, l]) => l === 4)?.[0];
  return {
    weeks: Array.from({ length: weeks }, (_, w) => cells.slice(w * 7, w * 7 + 7)),
    total,
    busiest: top ? { day: top, count: counts.get(top) } : null,
  };
}

/** The last second of a day on this computer, as the program stores times (UTC). */
export function endOfDay(name) {
  const d = dayOf(name);
  const end = new Date(d.getFullYear(), d.getMonth(), d.getDate() + 1, 0, 0, 0).getTime() - 1000;
  return new Date(end).toISOString().slice(0, 19).replace('T', ' ');
}

/** The last second before a day begins on this computer, as the program stores times (UTC). */
export function beforeDay(name) {
  const d = dayOf(name);
  return new Date(new Date(d.getFullYear(), d.getMonth(), d.getDate(), 0, 0, 0).getTime() - 1000).toISOString().slice(0, 19).replace('T', ' ');
}

/**
 * A list of a folder that starts from `day`: newest first the day and what came before it,
 * oldest first the day and what came after. Where it starts, asked each time since the
 * folder goes on being written to, and whether a memory is part of it.
 *
 * @param {string} day
 * @param {boolean} oldestFirst
 * @param {(at: string) => Promise<{ after: number, total: number }>} placeOf  how many of the folder's memories were kept after a time, and how many there are
 */
export function startingFrom(day, oldestFirst, placeOf) {
  const edge = oldestFirst ? beforeDay(day) : endOfDay(day);
  return {
    place: async () => {
      const { after, total } = await placeOf(edge);
      return { before: oldestFirst ? total - after : after, total };
    },
    // Compared as the program compares them, as text.
    belongs: (m) => (m.created_at > edge) === oldestFirst,
  };
}

/** The next day that holds something, going `step` (1 or -1) from the one at `at`; `at` where there is none. */
export function nextKept(cells, at, step) {
  for (let i = at + step; i >= 0 && i < cells.length; i += step) if (cells[i]?.count) return i;
  return at;
}

/** The mosaic is half a year at least, and a year at most. */
export const WEEKS_LEAST = 26;
export const WEEKS_MOST = 53;

/**
 * How many weeks to show: as many as fit, but none from before anything was kept, so
 * that someone who began last month doesn't see a year of empty tiles.
 */
export function weeksToShow(counted, today, fit, begins = 0) {
  const first = (counted || []).filter((c) => c.count > 0).reduce((a, c) => (!a || c.date < a ? c.date : a), null);
  const began = (d) => Date.UTC(d.getFullYear(), d.getMonth(), d.getDate() - intoWeek(d, begins));
  const held = first ? Math.round((began(today) - began(dayOf(first))) / (7 * 86400000)) + 1 : 0;
  return Math.max(WEEKS_LEAST, Math.min(WEEKS_MOST, Math.floor(fit) || 0, held));
}

const MONTHS_SAID = ['six', 'seven', 'eight', 'nine', 'ten', 'eleven'];
/** "in the last six months", "in the last nine months", "in the last year". */
export function spanWords(weeks) {
  const months = Math.round(weeks / (365.25 / 7 / 12));
  return months >= 12 ? 'in the last year' : `in the last ${MONTHS_SAID[Math.max(0, months - 6)]} months`;
}

/**
 * The months named under the mosaic: each at the first week that holds its first day.
 * The month the mosaic starts in is named too, when there is room before the next.
 *
 * @returns {{ week: number, date: Date }[]}
 */
export function monthsUnder(weeks) {
  const out = [];
  weeks.forEach((week, w) => {
    const first = week.find((c) => c && c.day.endsWith('-01'));
    if (first) out.push({ week: w, date: dayOf(first.day) });
  });
  const start = weeks[0]?.find(Boolean);
  if (start && (!out.length || out[0].week >= 3)) out.unshift({ week: 0, date: dayOf(start.day) });
  // One in the last column has no room for its name.
  return out.filter((m) => weeks.length - m.week >= 2);
}
