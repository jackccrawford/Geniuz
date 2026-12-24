// closingNote.js — on Windows and Linux the window's X hides it, and Geniuz goes on in the
// tray. Said the first time, while the window is still there to say it in, and only then
// (src/lib.rs, close_to_tray, hides the window a few seconds later). Nothing to answer.

/** As long as the program waits before it hides the window. */
const STAYS = 10_000;

/**
 * What is said. On Windows the icon is there and opens the window with a click. On Linux
 * the click doesn't reach a program, and some desktops show no tray at all, which can't be
 * told from here: so it is worded to hold either way.
 */
export const closingWords = (isWindows) => (isWindows
  ? { head: 'Geniuz keeps running in the tray', says: 'This window closes in a moment. To open it again, click the Geniuz icon in the tray. To stop Geniuz, choose Quit Geniuz in that icon\u2019s menu.' }
  : { head: 'Geniuz keeps running', says: 'This window closes in a moment. Open Geniuz again and it comes back, or choose Open Dashboard in the menu of its tray icon, if your desktop shows one. To stop Geniuz, choose Quit Geniuz there or in this window\u2019s File menu.' });

export function showClosingNote() {
  if (document.querySelector('.closing-note')) return;
  const note = document.createElement('div');
  note.className = 'closing-note';
  note.setAttribute('role', 'status');
  // Over an open dialog too.
  note.setAttribute('popover', 'manual');
  document.body.appendChild(note);
  note.showPopover?.();
  // After it is on the page, so that a screen reader says it.
  const { head, says } = closingWords(/Win/.test(navigator.platform));
  note.innerHTML = '<p class="closing-note__head"></p><p></p>';
  note.firstChild.textContent = head;
  note.lastChild.textContent = says;
  setTimeout(() => note.remove(), STAYS + 500);
}
