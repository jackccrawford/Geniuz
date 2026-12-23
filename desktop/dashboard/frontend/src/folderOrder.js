// folderOrder.js — the orders the sidebar's folders can be put in. No page in here, so
// it can be tested alone (desktop/dashboard/tests-js).

// Names compare the way a person reads them: without regard to case, and "Finn 2"
// before "Finn 10". Names that read the same but for an accent or a capital still have an
// order, or the list turned round would leave them as they were.
export const byName = (a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: 'base', numeric: true })
  || a.name.localeCompare(b.name, undefined, { numeric: true })
  || (a.name < b.name ? -1 : a.name > b.name ? 1 : 0);
// A folder with nothing in it is last, whichever way round: it has no time to go by.
const byTime = (way) => (a, b) => {
  const [x, y] = [a.last_written || '', b.last_written || ''];
  if (!x || !y) return (x ? 0 : 1) - (y ? 0 : 1) || byName(a, b);
  return (x < y ? 1 : x > y ? -1 : 0) * way || byName(a, b);
};

/** `turned` is the same order the other way round. */
export const ORDERS = {
  recent: { label: 'Recent', turned: 'oldest', says: 'by when something was last kept, newest first', by: byTime(1) },
  oldest: { label: 'Oldest', turned: 'recent', says: 'by when something was last kept, longest ago first', by: byTime(-1) },
  az:     { label: 'A\u2013Z', turned: 'za', says: 'by name, A to Z', by: byName },
  za:     { label: 'Z\u2013A', turned: 'az', says: 'by name, Z to A', by: (a, b) => byName(b, a) },
  most:   { label: 'Largest', turned: 'fewest', says: 'by memories, most first', by: (a, b) => b.memories - a.memories || byName(a, b) },
  fewest: { label: 'Smallest', turned: 'most', says: 'by memories, fewest first', by: (a, b) => a.memories - b.memories || byName(a, b) },
};

/** The three a person picks from, each with its other way round. */
export const CHOICES = ['recent', 'az', 'most'];

export const orderFrom = (kept) => (Object.hasOwn(ORDERS, kept || '') ? kept : 'recent');
/** What pressing `choice` does while `now` is the order: takes it, or turns it round. */
export const pressed = (choice, now) => (now === choice || ORDERS[choice].turned === now ? ORDERS[now].turned : choice);
