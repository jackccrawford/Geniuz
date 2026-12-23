// faceSearch.js — finding a face among those on offer, and moving among them with
// the arrow keys. Nothing here touches the page.

/**
 * The choices whose words answer what was typed: every word typed must begin one of
 * a choice's words, in any case. Typing the emoji itself finds it too. In the order
 * they are offered.
 *
 * @param {{ name: string, choices: { emoji: string, tint: string, words: string }[] }[]} groups
 * @param {string} typed
 */
export function searchFaces(groups, typed) {
  const asked = String(typed || '').toLowerCase().split(/[\s-]+/).filter(Boolean);
  if (!asked.length) return [];
  const out = [];
  for (const g of groups || []) {
    for (const c of g.choices || []) {
      const words = `${c.words} ${g.name}`.toLowerCase().split(/[\s-]+/);
      if (c.emoji === typed.trim() || asked.every((a) => words.some((w) => w.startsWith(a)))) out.push(c);
    }
  }
  return out;
}

/**
 * Whether what was typed could be one emoji: no letters or digits, no spaces, nothing
 * that turns the direction of writing, one character as a person counts them, and no
 * longer than an emoji built from several parts. The program decides in the end
 * (`validate_face`); this only says whether to offer it.
 */
export function looksLikeEmoji(typed) {
  const t = String(typed || '').trim();
  if (!t || /\s/.test(t)) return false;
  const points = [...t];
  if (points.length > 12 || /[\p{Cc}\p{Bidi_Control}]/u.test(t)) return false;
  // (Where the page can't count characters that way, the program still refuses two.)
  if (typeof Intl.Segmenter === 'function' && [...new Intl.Segmenter().segment(t)].length > 1) return false;
  if (/[\p{L}\p{N}]/u.test(t.replace(/[0-9#*]\uFE0F?\u20E3/gu, ''))) return false;
  return /\p{Extended_Pictographic}|\p{Regional_Indicator}|\u20E3/u.test(t);
}

/**
 * Where an arrow key goes in rows of cells of unequal length, each row filled from
 * the left in lines of `columns`. `rows` holds how many cells each row has, `at` is
 * the cell's place counted through all of them. Answers the new place, the same
 * place where there is nowhere to go, or -1 for up out of the top line.
 */
export function nextCell(rows, at, key, columns) {
  const total = rows.reduce((a, b) => a + b, 0);
  if (at < 0 || at >= total) return total ? 0 : at;
  if (key === 'Home') return 0;
  if (key === 'End') return total - 1;
  if (key === 'ArrowLeft') return Math.max(0, at - 1);
  if (key === 'ArrowRight') return Math.min(total - 1, at + 1);
  // Lines: each row broken into lines of `columns`.
  const lines = [];
  let start = 0;
  for (const n of rows) {
    for (let i = 0; i < n; i += columns) lines.push([start + i, Math.min(columns, n - i)]);
    start += n;
  }
  const line = lines.findIndex(([s, n]) => at >= s && at < s + n);
  const col = at - lines[line][0];
  if (key === 'ArrowUp') {
    if (line === 0) return -1;
    const [s, n] = lines[line - 1];
    return s + Math.min(col, n - 1);
  }
  if (key === 'ArrowDown') {
    if (line === lines.length - 1) return at;
    const [s, n] = lines[line + 1];
    return s + Math.min(col, n - 1);
  }
  return at;
}
