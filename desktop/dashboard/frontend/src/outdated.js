// outdated.js — what a window says when the Geniuz it is running has been installed
// over while it stayed open. It goes on being the older one until it is opened again.
//
// No page in here, so the words can be tested alone (desktop/dashboard/tests-js).

/** What happened, in a line short enough for the sidebar. */
export const OUTDATED = 'Geniuz was installed again while this was open.';

/**
 * What to do about it. On a Mac, closing the window ends the program. On Windows
 * and Linux it only hides the window, and the program stays in the tray, so it has
 * to be quit from there.
 */
export function outdatedAdvice(isMac) {
  return isMac ? 'Close this window and open it again.' : 'Quit Geniuz from its tray icon and open it again.';
}
