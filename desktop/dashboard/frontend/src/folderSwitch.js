// folderSwitch.js — which folder the window ends on when several things are asked of it.
//
// Showing another folder takes a moment: the program is told, and the folder is read.
// Meanwhile a person can press another folder, the one they came from, or another page
// altogether. What was asked for last is what the window ends on. Nothing here touches
// the page, so it can be tested alone (desktop/dashboard/tests-js).

/**
 * @param {object} how
 * @param {() => string | undefined} how.onScreen  the ID of the folder on screen
 * @param {() => string} how.surface  the page on screen
 * @param {() => number} how.asks  how many times a page has been asked for, the one on screen included
 * @param {(uuid: string) => void} how.chosen  a folder was pressed: said before anything is read
 * @param {(uuid: string) => Promise<any>} how.read  tell the program, and read what is shown of the folder
 * @param {(read: any, surface: string) => void} how.show  put it on screen, on this page
 * @param {() => void} how.stay  the folder pressed is the one on screen: go to its list
 * @param {(error: unknown) => void} how.failed
 */
export function folderSwitcher({ onScreen, surface, asks, chosen, read, show, stay, failed }) {
  let asked = 0;
  let arriving = false;
  return async function showFolder(uuid) {
    // The folder on screen needs nothing read, unless another is on its way: then the
    // program has been told of that one, and has to be told again.
    if (uuid === onScreen() && !arriving) {
      stay();
      return;
    }
    const mine = (asked += 1);
    const before = asks();
    arriving = true;
    chosen(uuid);
    try {
      const got = await read(uuid);
      if (mine !== asked) return;
      arriving = false;
      // A page asked for since stays, the one the folder was pressed on too: the folder
      // changes under it.
      show(got, asks() === before ? 'recent' : surface());
    } catch (e) {
      if (mine !== asked) return;
      arriving = false;
      failed(e);
    }
  };
}
