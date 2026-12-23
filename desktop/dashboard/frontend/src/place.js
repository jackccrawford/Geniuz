// place.js — where a page is drawn.
//
// Each page (Memories, Find, Status and the rest) reads what it needs and then draws,
// and the reading takes a moment. A page asked for and then left before it had drawn
// used to finish its reading and draw all the same, over the page asked for after it:
// the window showed one page while the sidebar marked another. Every draw now gets a
// place of its own, put into the window as the draw starts. A page that was left goes
// on drawing into its place, which is no longer in the window, and what it listens to
// lets go once it finds its page is not there.

/**
 * Draws pages into `host`, each into a new place.
 *
 * @param {{ replaceChildren: (...nodes: any[]) => void }} host  what holds the place in the window
 * @param {() => any} makePlace  makes an empty place
 */
export function pageDrawer(host, makePlace) {
  let lastKey = null;
  let shown = null; // the place the person is looking at
  let draws = 0;
  return {
    /** The next draw happens whatever its key: for drawing the same page again. */
    forget() {
      lastKey = null;
    },

    /**
     * Draw the page `key` names, unless it is the one drawn last. Answers whether it drew.
     *
     * The place is in the window before `mount` is called, so a page can put the cursor
     * in a box it draws.
     *
     * With `keepLast`, the page on screen stays there until this one has drawn, and the
     * two change places in one step: no empty window and no "Loading…" between one
     * folder's list and the next. The new place is in the window but not shown while it
     * is drawn, and the one it will replace takes no clicks meanwhile: what it shows is
     * on its way out. A page that needs the cursor as it opens is drawn the plain way.
     *
     * @param {string} key
     * @param {(place: any) => any} mount
     * @param {{ keepLast?: boolean }} [how]
     */
    async draw(key, mount, { keepLast = false } = {}) {
      if (key === lastKey) return false;
      lastKey = key;
      const place = makePlace();
      const mine = (draws += 1);
      if (!keepLast || !shown) {
        host.replaceChildren(place);
        shown = place;
        await mount(place);
        return true;
      }
      const leaving = shown;
      place.hidden = true;
      leaving.inert = true;
      // Whatever an earlier draw was still drawing out of sight is dropped here.
      host.replaceChildren(leaving, place);
      try {
        await mount(place);
      } finally {
        // Only if no draw has started since: a later one has the window now, and has
        // already put the places as it wants them.
        if (mine === draws) {
          place.hidden = false;
          host.replaceChildren(place);
          shown = place;
        }
      }
      return true;
    },
  };
}
