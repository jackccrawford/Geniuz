// liveSettings.js — settings that are saved as they are changed.
//
// The Settings page used to keep changes to itself until "Save changes" was pressed, a
// button that sat below the last section. A switch could be flipped, look on, and have
// done nothing: launch at login was turned on that way and stayed off (Jack, 20 Dec
// 2026). Now a change is shown at once and saved at once; there is nothing to press.
//
// Saves go one at a time, in the order the changes were made, each over the settings as
// the save before it left them: two quick changes can't finish in the wrong order, and
// only the field that changed is written, so a change made elsewhere meanwhile stays.
// When a save fails, the page goes back to showing what is stored, and says why.

/**
 * @param {object} loaded  the settings as read from the store
 * @param {(next: object, base: object) => Promise<object>} save
 *        writes `next`, given `base` as what it was changed from; answers with the settings as stored
 * @param {(shown: object, error: unknown) => void} onChange
 *        called whenever what the page should show changes; `error` is why a save failed, or null
 */
export function liveSettings(loaded, save, onChange) {
  let stored = loaded;
  const waiting = []; // changes not yet stored, oldest first
  let saving = false;
  let saved = Promise.resolve(); // done once nothing is waiting any more

  const shown = () => waiting.reduce((settings, patch) => ({ ...settings, ...patch }), stored);

  async function saveWaiting() {
    saving = true;
    while (waiting.length) {
      let error = null;
      try {
        stored = await save({ ...stored, ...waiting[0] }, stored);
        waiting.shift();
      } catch (e) {
        // Whatever was asked for after it is given up with it: the page shows what is
        // stored, never a change that did not happen.
        waiting.length = 0;
        error = e;
      }
      if (!waiting.length) saving = false;
      onChange(shown(), error);
    }
    saving = false;
  }

  return {
    /** What the page shows: what is stored, with the changes still being saved over it. */
    shown,
    /** What the store last answered with. */
    stored: () => stored,
    /** Whether a change is still on its way to the store. */
    saving: () => saving,
    /** Show a change now and save it. The answer comes when it has been stored, or given up. */
    change(patch) {
      waiting.push(patch);
      // The save is started first, so the page is told of the change with `saving` true.
      if (!saving) saved = saveWaiting();
      onChange(shown(), null);
      return saved;
    },
  };
}
