// follow.js — how a list already on screen takes in what was kept since it was drawn.
//
// No page and no app in here, so it can be tested alone (desktop/dashboard/tests-js).
// The Memories page (surfaces/recent.js) asks these what to do and does it.

/**
 * A folder's count and a page of it that agree with each other.
 *
 * The two are separate reads, and a memory can be kept between them. So the count is
 * read before the page and again after it: the same both times, and nothing was kept
 * in between. Otherwise the page is read again, up to `tries` times. A folder still
 * being written to after that is taken with the count from before the last page: a
 * memory on the page and not yet counted is put right the next time the count is
 * looked at, where one counted and not on the page would never be shown.
 *
 * `readStats` gives an object with `total_memories`; `readPage` gives the page.
 */
export async function steadyRead(readStats, readPage, tries = 3) {
  let before = await readStats();
  for (let n = 1; ; n++) {
    const page = await readPage();
    const after = await readStats();
    if (after.total_memories === before.total_memories) return { stats: after, page, steady: true };
    if (n >= tries) return { stats: before, page, steady: false };
    before = after;
  }
}

/**
 * What a list does on hearing that its folder now holds `now` memories, when the
 * list accounts for `total`:
 *
 *   'nothing'  the folder holds no more than the list accounts for
 *   'count'    oldest first with pages still to come: the new memories are past
 *              them, where the pager will reach them, so only the count moves
 *   'tell'     someone is reading: say how many are new, and wait to be asked
 *   'show'     nobody is reading: take them in now
 *
 * Newest first or oldest first, a reader's list does not move by itself: a reply
 * moves its whole thread, in either order.
 */
export function onCount({ now, total, oldestFirst, more, reading }) {
  if (!(now > total)) return 'nothing';
  if (oldestFirst && more) return 'count';
  return reading ? 'tell' : 'show';
}

/**
 * Whether pages are still to come after one of `got` memories arrived. A full page
 * means so. Oldest first, so does having been handed fewer than the folder holds:
 * a memory kept while that page was on its way is past its end, and a short page
 * alone would call the list complete without it.
 *
 * An empty page ends the list whatever the count says. The count and the page are
 * read from the same place and should never disagree that way; if they ever did,
 * asking again would get the same empty page, without end.
 */
export function pagesRemain({ got, pageSize, oldestFirst, served, total }) {
  return got > 0 && (got === pageSize || (!!oldestFirst && served < total));
}

/**
 * The rows of a list that is read a page at a time, and where the next page starts.
 *
 * A page is asked for by how many rows stand before it, and the folder goes on being
 * written to meanwhile: rows land before the list's first, inside what it holds, after
 * what it holds (a computer whose clock was set back, memories brought in with old dates).
 * So the next page starts where the last one ended. Whatever has landed since can only have
 * pushed the rows not yet read further on, so none of them is passed over; a row the list
 * has is left out when it comes again; and every page starts further on than the one before
 * it, so one that brought nothing new is not asked for again.
 *
 * A list that starts from a day asks where that day stands before each page (`place`),
 * and never starts one before it: what is newer than the day would come into the list.
 * More can land between that answer and the page, so each row is looked at too (`belongs`).
 *
 * @param {{ first: { uuid: string }[], skipped?: number, total: number, pageSize: number, oldestFirst?: boolean,
 *   read: (at: number) => Promise<{ uuid: string }[]>, place?: (() => Promise<{ before: number, total: number }>) | null,
 *   belongs?: (row: any) => boolean }} how
 *   `first`: the first page; `skipped`: how many rows of the folder stand before the list's first
 */
export function pagedList({ first, skipped = 0, total, pageSize, oldestFirst = false, read, place = null, belongs = () => true }) {
  const list = {
    loaded: first,
    skipped,
    total,
    /** Where the last page ended: how many of the folder's rows are read, or stand before the list. */
    served: skipped + first.length,
    more: first.length === pageSize,

    /** The day stands elsewhere now, or the folder holds more. */
    placed({ before, total: now }) {
      list.skipped = before;
      list.total = now;
      list.served = Math.max(list.served, before);
      if (oldestFirst && list.served < now) list.more = true;
    },

    /**
     * Read the next page. False where it is no longer wanted (`still` says no once it has
     * arrived), and then the list is as it was.
     */
    async next(still = () => true) {
      if (place) list.placed(await place());
      const at = list.served;
      const page = await read(at);
      if (!still()) return false;
      const have = new Set(list.loaded.map((m) => m.uuid));
      list.loaded = list.loaded.concat(page.filter((m) => !have.has(m.uuid) && belongs(m)));
      // (Told meanwhile that the day has moved on past it: from there, then.)
      list.served = Math.max(at + page.length, list.skipped);
      list.more = pagesRemain({ got: page.length, pageSize, oldestFirst, served: list.served, total: list.total });
      return true;
    },

    /** The list starts from the folder's newest again, an unbroken run: its length is where the next page starts. */
    fromTheTop(loaded, now, more = list.more) {
      list.loaded = loaded;
      list.served = loaded.length;
      list.total = now;
      list.more = more;
    },

    /** Oldest first, what was kept since is after the last one, for the pages to bring. */
    grown(now) {
      list.total = now;
      list.more = list.served < now;
    },
  };
  return list;
}

/**
 * `loaded` is what the list holds, newest first, an unbroken run from the folder's
 * newest memory as it was when last read. `page` is the folder's newest page as it
 * is now, newest first.
 *
 * Returns the list as it should be now, how many memories are new to it, and whether
 * the list had to start again from the page.
 *
 * It starts again when no memory of the page is one already held: more arrived than
 * a page holds, so the page doesn't reach the list and joining the two would leave a
 * gap nobody could see. The pager reads on from the page.
 *
 * Otherwise the page leads and what it doesn't hold follows in the order it had. The
 * page is the truth for its own stretch, so a memory that lands inside it (one
 * brought in with an older date) takes its place too.
 */
export function takeNewest(loaded, page) {
  const have = new Set(loaded.map((m) => m.uuid));
  const added = page.filter((m) => !have.has(m.uuid)).length;
  if (!added) return { loaded, added: 0, restarted: false };
  if (added === page.length && loaded.length) {
    return { loaded: page.slice(), added, restarted: true };
  }
  const inPage = new Set(page.map((m) => m.uuid));
  return { loaded: page.concat(loaded.filter((m) => !inPage.has(m.uuid))), added, restarted: false };
}

/** "1 new memory", "13 new memories". */
export function newLabel(n) {
  return `${n} new ${n === 1 ? 'memory' : 'memories'}`;
}
