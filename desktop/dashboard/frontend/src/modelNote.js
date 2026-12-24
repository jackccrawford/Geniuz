// modelNote.js — what the window says while the model that search by meaning needs is on
// its way to this computer. It comes once, after the first memory is kept or looked for,
// and nothing waits for it: a memory is kept at once and found by its words meanwhile.
// So this is a line at the sidebar's foot and a row on Status, with nothing to press.

import { bytes, number } from './format.js';

/**
 * How the model is, as `search_model` says it:
 *   ready     on this computer; or it can't be had, and a service the person set up stands
 *             in for it (`stands_in`), while Geniuz goes on trying
 *   fetching  on its way
 *   missing   not here, and nothing waits for it
 *   failed    the last try didn't get it; there is another by itself
 *
 * @typedef {{ state: 'ready' | 'fetching' | 'missing' | 'failed', stands_in?: boolean, bytes: number }} Model
 */

/** "122 MB", as Status counts it, and without a tenth nobody needs. */
const size = (n) => { const [num, unit] = bytes(n); return `${Math.round(Number(num))} ${unit}`; };

/** The line at the sidebar's foot, or nothing: only while it is being fetched, or that has failed. */
export function modelLine(model) {
  if (model?.state === 'failed') return 'What search by meaning needs couldn\u2019t be fetched just now. Your memories are safe, and found by their words. Geniuz tries again by itself.';
  if (model?.state === 'fetching') return `Getting ready to search by meaning. This happens once (${size(model.bytes)}).`;
  return '';
}

/** What Status says of it in a row, or nothing where it is here. `memories`: how many there are. */
export function modelRow(model, memories = 0) {
  if (model?.stands_in) return 'Couldn\u2019t be fetched yet \u00b7 the service you set up stands in';
  return { fetching: `Getting ready \u00b7 ${size(model?.bytes ?? 0)}, once`, failed: 'Couldn\u2019t be fetched just now \u00b7 Geniuz tries again by itself', missing: `Comes with the ${memories ? 'next memory or search' : 'first memory'} \u00b7 ${size(model?.bytes ?? 0)}, once` }[model?.state] || '';
}

/**
 * Whether the model is still Geniuz's own to see to: on its way, or couldn't be fetched and
 * tried again by itself, a service standing in for it or not. Memories that wait for it are
 * told of, and never marked as needing attention: there is nothing for a person to do.
 */
export const stillToCome = (model) => !!model && (model.state !== 'ready' || !!model.stands_in);

/** How many memories can't be found by meaning yet, while the model is still to come. */
export function notYet(wait, model) {
  const tried = model?.state === 'failed' || model?.stands_in;
  return `${number(wait)} not yet \u00b7 ${tried ? 'Geniuz tries again by itself' : 'once the search model is here'}`;
}

const SOON = 3000;
const LATER = 30_000;

/**
 * Follows the model from when it is first wanted until it is here, and says each change.
 * Asking has the program begin a download that was cut short, and stops for good once the
 * model is there.
 *
 * @param {{ read: () => Promise<Model>, say: (line: string) => void }} how
 * @returns {{ wanted: () => void }}  to be called when something is kept or looked for
 */
export function followModel({ read, say }) {
  let done = false;
  let wanted = false;
  let timer = null;
  let asking = false;
  const ask = async () => {
    clearTimeout(timer);
    timer = null;
    if (done || asking) return;
    asking = true;
    const model = await read().catch(() => null);
    asking = false;
    if (model) say(modelLine(model));
    done = model?.state === 'ready';
    // Not here and not wanted yet: nothing to follow until it is.
    if (!done && (wanted || (model && model.state !== 'missing'))) timer = setTimeout(ask, model?.state === 'fetching' || model?.state === 'missing' ? SOON : LATER);
  };
  ask();
  return { wanted: () => { wanted = true; ask(); } };
}
