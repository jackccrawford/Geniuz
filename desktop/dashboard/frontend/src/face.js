// face.js — what stands beside a folder's name.
//
// A folder's face is one emoji its writer chose, or else a small mosaic that is the
// folder's alone: nine tiles laid out from its ID, in the colours of the Geniuz mark.
// Either can be given one of eight colours, by name. The name is kept in the folder
// itself (see `TINTS` in the core); the colours it stands for are here, so that the
// sidebar, a folder's page and the chooser all draw a face the same way.
//
// Nothing in this file touches the page until `paintFace` is given an element, so the
// rest can be tested without one.

const CREAM = '#F2EADA';
const AMBER = '#E0A43B';
const VERMILION = '#CF5535';
const TEAL = '#2F94A6';

/**
 * Each colour: `a`, the colour itself; `b`, a deeper one beside it in a mosaic;
 * `ground`, what a mosaic's tiles lie on; `sparks`, the two tiles that are neither.
 * Teal is the mark's own, and is what a face with no colour is drawn in.
 */
export const TINTS = {
  teal:  { a: TEAL,      b: '#1A6E7C', ground: '#0E3540', sparks: [AMBER, VERMILION] },
  moss:  { a: '#6FA35B', b: '#4C7A3D', ground: '#1E3A1F', sparks: [AMBER, VERMILION] },
  amber: { a: AMBER,     b: '#B07A1E', ground: '#45300C', sparks: [TEAL, VERMILION] },
  coral: { a: VERMILION, b: '#9E3B22', ground: '#42170C', sparks: [AMBER, TEAL] },
  rose:  { a: '#D4648F', b: '#A2426A', ground: '#431A2D', sparks: [AMBER, TEAL] },
  plum:  { a: '#9B6CC4', b: '#72499A', ground: '#2C1A44', sparks: [AMBER, VERMILION] },
  sky:   { a: '#4E8FD8', b: '#3267A8', ground: '#13284A', sparks: [AMBER, VERMILION] },
  slate: { a: '#8894A1', b: '#5E6A77', ground: '#222A32', sparks: [AMBER, VERMILION] },
};

/** The names, in the order they are offered. */
export const TINT_NAMES = Object.keys(TINTS);

/** The colour a name stands for; a name that isn't one stands for none. */
export function tintOf(name) {
  return Object.hasOwn(TINTS, name) ? name : '';
}

/**
 * The tiles of a folder's mosaic: nine places, each 'a', 'b', 'light', 'spark1' or
 * 'spark2', drawn from the folder's ID. Most are the colour and a few are light, as in
 * the mark, so what the eye learns is where the light ones sit. The places never
 * change for a folder, whatever colour it is given: a folder keeps its pattern.
 */
const BAG = ['a', 'a', 'a', 'b', 'b', 'b', 'light', 'light', 'spark1', 'spark2'];
export function mosaicTiles(seed) {
  // FNV-1a over the ID, then a fresh draw for each tile.
  let h = 0x811c9dc5;
  for (const ch of String(seed)) h = Math.imul(h ^ ch.codePointAt(0), 0x01000193) >>> 0;
  const draw = () => {
    h ^= h << 13; h >>>= 0;
    h ^= h >>> 17;
    h ^= h << 5; h >>>= 0;
    return h;
  };
  const tiles = Array.from({ length: 9 }, () => BAG[draw() % BAG.length]);
  // A mosaic with no light tile reads as blank, so one is always lit.
  if (!tiles.some((t) => t !== 'a' && t !== 'b')) tiles[draw() % 9] = 'light';
  return tiles;
}

/** A folder's mosaic as an SVG, in a colour (teal when none is named). */
export function mosaicSvg(seed, tint = '') {
  const c = TINTS[tintOf(tint) || 'teal'];
  const fill = { a: c.a, b: c.b, light: CREAM, spark1: c.sparks[0], spark2: c.sparks[1] };
  const cells = mosaicTiles(seed)
    .map((t, i) => `<rect x="${2 + (i % 3) * 5}" y="${2 + Math.floor(i / 3) * 5}" width="4" height="4" rx="1" fill="${fill[t]}"/>`)
    .join('');
  return `<svg viewBox="0 0 18 18" xmlns="http://www.w3.org/2000/svg"><rect width="18" height="18" rx="4" fill="${c.ground}"/>${cells}</svg>`;
}

/**
 * How a folder's face is drawn: its emoji, bare or on a tile of its colour, or its
 * mosaic in that colour.
 *
 * @param {{ uuid?: string, name?: string, face?: string, tint?: string }} f
 * @returns {{ kind: 'emoji' | 'mosaic', tint: string, emoji?: string, svg?: string }}
 */
export function lookOf(f) {
  const tint = tintOf(f?.tint);
  if (f?.face) return { kind: 'emoji', tint, emoji: f.face };
  return { kind: 'mosaic', tint, svg: mosaicSvg(f?.uuid || f?.name || '', tint) };
}

/** Draw a folder's face into `el`, which keeps whatever other classes it has. */
export function paintFace(el, f) {
  const look = lookOf(f);
  el.classList.add('face');
  el.classList.toggle('is-emoji', look.kind === 'emoji');
  el.classList.toggle('is-mosaic', look.kind === 'mosaic');
  el.classList.toggle('has-tint', !!look.tint);
  if (look.tint) el.style.setProperty('--face-a', TINTS[look.tint].a);
  else el.style.removeProperty('--face-a');
  if (look.kind === 'emoji') el.textContent = look.emoji;
  else el.innerHTML = look.svg;
  if (f?.uuid) el.dataset.faceOf = f.uuid;
  return el;
}

/** A new element showing a folder's face. It says nothing to a screen reader: the name beside it does. */
export function faceTile(f, className = '') {
  const el = document.createElement('span');
  el.setAttribute('aria-hidden', 'true');
  if (className) el.className = className;
  return paintFace(el, f);
}

/** Every face of this folder that is on the page, drawn again as the folder is now. */
export function repaintFaces(f, root = document) {
  for (const el of root.querySelectorAll('[data-face-of]')) {
    if (el.dataset.faceOf === f.uuid) paintFace(el, f);
  }
}
