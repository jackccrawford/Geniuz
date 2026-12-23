// facePicker.js — choose what stands beside a folder's name.
//
// A small sheet of paper, like a folder's menu, anchored to the face it changes: a
// row of colours, a box to search in, the folder's own mosaic and then emoji in
// groups, with "Pick for me" and "Reset". Each choice is kept as it is made, and the
// folder's face changes everywhere it is on the page; there is nothing to save.
//
// What is offered, and what "Pick for me" picks, come from the program (faces.rs);
// how a face is drawn is face.js.

import * as api from '../api.js';
import { TINTS, paintFace, repaintFaces } from '../face.js';
import { getState, subscribe } from '../store.js';
import { searchFaces, looksLikeEmoji, nextCell } from '../faceSearch.js';

const COLUMNS = 8;
let choices = null; // asked for once: it is the same for as long as the window is open
let open = null;

export function closeFacePicker() {
  if (!open) return;
  const { sheet, opener, off } = open;
  open = null;
  off();
  sheet.remove();
  opener?.setAttribute?.('aria-expanded', 'false');
}

const el = (tag, className, text) => {
  const e = document.createElement(tag);
  if (className) e.className = className;
  if (text != null) e.textContent = text;
  return e;
};
const sentence = (word) => word.charAt(0).toUpperCase() + word.slice(1);

/**
 * Open the chooser for `folder`, beside `anchor`. `onChange(list, folder)` is told
 * each time the folder's look has been kept, with the folder list as it now is.
 *
 * @param {{ uuid: string, name: string, face: string, tint: string }} folder
 * @param {Element} anchor   what the sheet is placed against
 * @param {{ opener?: Element, onChange?: (list: any, folder: any) => void }} [how]
 */
export async function openFacePicker(folder, anchor, { opener = anchor, onChange } = {}) {
  closeFacePicker();
  let now = { uuid: folder.uuid, name: folder.name, face: folder.face || '', tint: folder.tint || '' };
  let asked = 0; // how many times "Pick for me" has been pressed since the sheet opened

  const sheet = el('div', 'face-picker');
  sheet.setAttribute('role', 'dialog');
  sheet.setAttribute('aria-label', `Icon for ${folder.name}`);

  // What it is being made into.
  const top = el('div', 'face-picker__top');
  const preview = el('span', 'face-picker__preview');
  preview.setAttribute('aria-hidden', 'true');
  const title = el('span', 'face-picker__name', folder.name);
  const pick = el('button', 'face-picker__pick');
  pick.type = 'button';
  pick.innerHTML = '<svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true"><path d="M8 1.5l1.5 4 4 1.5-4 1.5L8 12.5 6.5 8.5l-4-1.5 4-1.5z" fill="currentColor"/><path d="M13 11l.6 1.4L15 13l-1.4.6L13 15l-.6-1.4L11 13l1.4-.6z" fill="currentColor"/></svg><span>Pick for me</span>';
  pick.title = 'Choose one that suits what this folder is for. Press again for another.';
  const reset = el('button', 'face-picker__reset', 'Reset');
  reset.type = 'button';
  reset.title = 'Back to this folder’s own mosaic';
  top.append(preview, title);
  sheet.appendChild(top);

  const colours = el('div', 'face-picker__colours');
  colours.setAttribute('role', 'radiogroup');
  colours.setAttribute('aria-label', 'Colour');
  sheet.appendChild(colours);

  const search = el('input', 'face-picker__search');
  search.type = 'text';
  search.placeholder = 'Search, or paste any emoji';
  search.setAttribute('aria-label', 'Search icons, or paste any emoji');
  search.autocomplete = 'off';
  search.spellcheck = false;
  sheet.appendChild(search);

  const grid = el('div', 'face-picker__grid');
  sheet.appendChild(grid);

  const said = el('p', 'face-picker__said');
  said.setAttribute('role', 'alert');
  said.hidden = true;
  sheet.appendChild(said);

  // The two that choose for you stay in view below the grid, which scrolls.
  const foot = el('div', 'face-picker__foot');
  foot.append(pick, reset);
  sheet.appendChild(foot);

  const say = (text) => {
    said.textContent = text || '';
    said.hidden = !text;
  };

  // ---- Drawing -----------------------------------------------------------------
  const drawPreview = () => paintFace(preview, now);

  const drawColours = () => {
    colours.replaceChildren();
    for (const name of ['', ...(choices?.tints || [])]) {
      if (name && !TINTS[name]) continue; // a colour this page can't draw is not offered
      const b = el('button', 'face-picker__colour');
      b.type = 'button';
      b.setAttribute('role', 'radio');
      const chosen = now.tint === name;
      b.setAttribute('aria-checked', chosen ? 'true' : 'false');
      b.tabIndex = chosen ? 0 : -1;
      b.setAttribute('aria-label', name ? sentence(name) : 'No colour');
      b.title = name ? sentence(name) : 'No colour';
      b.dataset.tint = name;
      if (name) b.style.setProperty('--face-a', TINTS[name].a);
      else b.classList.add('is-none');
      b.addEventListener('click', () => keep(null, name, b));
      colours.appendChild(b);
    }
  };

  /** One thing to choose: drawn as `look`, in use when `chosen`, and kept by `choose`. */
  const cell = (look, label, title, chosen, choose) => {
    const b = el('button', 'face-picker__cell');
    b.type = 'button';
    b.setAttribute('aria-label', label);
    b.title = title;
    b.tabIndex = -1;
    const face = el('span', 'face-picker__face');
    face.setAttribute('aria-hidden', 'true');
    paintFace(face, look);
    b.appendChild(face);
    b.setAttribute('aria-pressed', chosen ? 'true' : 'false');
    b.addEventListener('click', () => choose(b));
    return b;
  };
  // An emoji is shown bare, whatever the folder's colour: a hundred coloured tiles
  // are harder to look through, and the top of the sheet shows the two together.
  const emojiCell = (emoji, label, title) => cell({ face: emoji }, label, title, emoji === now.face, (b) => keep(emoji, null, b));
  const offered = (c) => emojiCell(c.emoji, c.words, sentence(c.words.split(' ')[0]));
  // The folder's own mosaic in each colour: one press gives it that, with no emoji.
  const mosaicCell = (name) => cell(
    { uuid: now.uuid, name: now.name, face: '', tint: name },
    `This folder’s mosaic in ${name}`, `Mosaic, ${name}`,
    !now.face && (now.tint || 'teal') === name,
    (b) => keep('', name, b),
  );
  const row = () => el('div', 'face-picker__row');
  const fill = (cells) => {
    const r = row();
    r.append(...cells);
    return r;
  };

  const drawGrid = () => {
    const q = search.value.trim();
    grid.replaceChildren();
    if (!choices) return;
    if (!q) {
      // First the folder's own mosaic, which is what it has when nobody chooses.
      grid.append(el('p', 'face-picker__group', 'Mosaic'));
      grid.append(fill((choices.tints || []).filter((name) => TINTS[name]).map(mosaicCell)));
      for (const g of choices.groups) {
        grid.append(el('p', 'face-picker__group', g.name));
        grid.append(fill(g.choices.map(offered)));
      }
    } else {
      const found = searchFaces(choices.groups, q);
      const cells = found.map(offered);
      // Anything typed or pasted that is an emoji can be used, on offer here or not.
      if (looksLikeEmoji(q) && !found.some((c) => c.emoji === q)) {
        cells.unshift(emojiCell(q, `Use ${q}`, `Use ${q}`));
      }
      if (cells.length) grid.append(fill(cells));
      else grid.append(el('p', 'face-picker__none', 'Nothing by that name. Any emoji can be pasted here.'));
    }
    // One cell takes the Tab key: the one in use, else the first.
    const all = [...grid.querySelectorAll('.face-picker__cell')];
    (all.find((b) => b.getAttribute('aria-pressed') === 'true') || all[0])?.setAttribute('tabindex', '0');
  };

  const draw = () => {
    drawPreview();
    drawColours();
    drawGrid();
  };

  // ---- Keeping -----------------------------------------------------------------
  let keeping = 0;
  let before = Promise.resolve();
  /**
   * Keep a face, a colour, or both (null leaves one as it is), then show what the folder
   * holds. One at a time, in the order they were chosen: the last chosen is the one kept.
   */
  function keep(face, tint, from) {
    const mine = (keeping += 1);
    before = before.then(() => keepNow(mine, face, tint, from));
    return before;
  }
  async function keepNow(mine, face, tint, from) {
    say('');
    try {
      const list = await api.setFolderLook(now.uuid, face, tint);
      const fresh = (list?.folders || []).find((f) => f.uuid === now.uuid);
      if (!fresh) throw new Error('That folder isn’t there any more.');
      // It is kept, so the page shows it, whether or not the sheet is still open.
      now = { ...now, face: fresh.face || '', tint: fresh.tint || '' };
      repaintFaces(fresh);
      onChange?.(list, fresh);
      if (mine !== keeping || !sheet.isConnected) return;
      const at = from && grid.contains(from) ? [...grid.querySelectorAll('.face-picker__cell')].indexOf(from) : -1;
      const colourAt = from && colours.contains(from) ? from.dataset.tint : null;
      draw();
      // The cursor stays where it was, on the cell or the colour just chosen.
      if (at >= 0) grid.querySelectorAll('.face-picker__cell')[at]?.focus();
      else if (colourAt != null) [...colours.children].find((b) => b.dataset.tint === colourAt)?.focus();
    } catch (e) {
      console.error('[geniuz] keeping an icon failed:', e);
      if (mine === keeping) say(String(e?.message || e));
    }
  }

  pick.addEventListener('click', async () => {
    pick.disabled = true;
    pick.classList.add('is-busy');
    say('');
    try {
      const look = await api.pickFolderLook(now.uuid, asked);
      asked += 1;
      if (look) await keep(look.face, look.tint, null);
    } catch (e) {
      say(String(e?.message || e));
    } finally {
      pick.disabled = false;
      pick.classList.remove('is-busy');
      if (sheet.isConnected) pick.focus();
    }
  });
  reset.addEventListener('click', async () => {
    asked = 0;
    await keep('', '', null);
    if (sheet.isConnected) reset.focus();
  });
  search.addEventListener('input', drawGrid);

  // ---- Keys --------------------------------------------------------------------
  sheet.addEventListener('keydown', (ev) => {
    if (ev.key === 'Escape') {
      ev.stopPropagation();
      ev.preventDefault();
      closeFacePicker();
      opener?.focus?.();
      return;
    }
    const arrows = ['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Home', 'End'];
    if (ev.target === search && ev.key === 'ArrowDown') {
      ev.preventDefault();
      (grid.querySelector('.face-picker__cell[tabindex="0"]') || grid.querySelector('.face-picker__cell'))?.focus();
      return;
    }
    if (ev.target === search && ev.key === 'Enter') {
      // Enter in the box takes the first thing found.
      ev.preventDefault();
      if (search.value.trim()) grid.querySelector('.face-picker__cell')?.click();
      return;
    }
    if (colours.contains(ev.target) && arrows.includes(ev.key)) {
      ev.preventDefault();
      const all = [...colours.children];
      const to = nextCell([all.length], all.indexOf(ev.target), ev.key === 'ArrowUp' ? 'ArrowLeft' : ev.key === 'ArrowDown' ? 'ArrowRight' : ev.key, all.length);
      // The arrows move along the colours; Enter or Space takes one. Each one taken is
      // written to the folder, so passing over a colour doesn't take it.
      for (const b of all) b.tabIndex = -1;
      if (all[to]) { all[to].tabIndex = 0; all[to].focus(); }
      return;
    }
    if (grid.contains(ev.target) && arrows.includes(ev.key)) {
      ev.preventDefault();
      const rows = [...grid.querySelectorAll('.face-picker__row')].map((r) => r.children.length);
      const all = [...grid.querySelectorAll('.face-picker__cell')];
      const at = all.indexOf(ev.target);
      const to = nextCell(rows, at, ev.key, COLUMNS);
      if (to === -1) { search.focus(); return; }
      for (const b of all) b.tabIndex = -1;
      all[to].tabIndex = 0;
      all[to].focus();
      return;
    }
    if (ev.key === 'Tab') {
      // The sheet keeps the Tab key while it is open: it is a dialog, with the page behind it.
      const stops = [...sheet.querySelectorAll('button:not([disabled]):not([tabindex="-1"]), input')];
      const at = stops.indexOf(document.activeElement);
      const to = ev.shiftKey ? (at <= 0 ? stops.length - 1 : at - 1) : (at === stops.length - 1 ? 0 : at + 1);
      ev.preventDefault();
      stops[to]?.focus();
    }
  });

  // ---- On the page -------------------------------------------------------------
  const outside = (ev) => { if (!sheet.contains(ev.target) && ev.target !== opener && !opener?.contains?.(ev.target)) closeFacePicker(); };
  const gone = () => closeFacePicker();
  document.addEventListener('mousedown', outside, true);
  window.addEventListener('resize', gone);
  document.addEventListener('geniuz:show-folder', gone);
  // It belongs to the page it was opened on, and goes when that page does.
  // The folder on screen counts: another one arriving is another page.
  const pageOf = (s) => `${s.currentSurface}|${(s.folders?.folders || []).find((f) => f.current)?.uuid || ''}`;
  const openedOn = pageOf(getState());
  const stopWatching = subscribe((s) => { if (pageOf(s) !== openedOn) gone(); });
  const off = () => {
    stopWatching();
    document.removeEventListener('mousedown', outside, true);
    window.removeEventListener('resize', gone);
    document.removeEventListener('geniuz:show-folder', gone);
  };
  open = { sheet, opener, off };
  opener?.setAttribute?.('aria-expanded', 'true');

  drawPreview();
  document.body.appendChild(sheet);
  const place = () => {
    const r = anchor.getBoundingClientRect();
    const w = sheet.offsetWidth, h = sheet.offsetHeight;
    const left = Math.max(8, Math.min(r.left, window.innerWidth - w - 8));
    const below = r.bottom + 6;
    const top = below + h <= window.innerHeight - 8 ? below : Math.max(8, Math.min(r.top - h - 6, window.innerHeight - h - 8));
    sheet.style.left = `${left}px`;
    sheet.style.top = `${Math.max(8, top)}px`;
  };
  place();
  search.focus();

  try {
    choices ??= await api.faceChoices();
  } catch (e) {
    say(String(e?.message || e));
  }
  if (open?.sheet !== sheet) return;
  draw();
  place();
}
