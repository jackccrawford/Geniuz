// statusSummary.js — the one line at the top of Status: that all is well, or what isn't.
// No page in here, so it can be tested alone (desktop/dashboard/tests-js).

const COUNTS = ['', 'One thing needs', 'Two things need', 'Three things need', 'Four things need', 'Five things need'];

/** "3 folders are" and "One folder is", for what is said of folders the window can't show. */
const folders = (n) => (n === 1 ? 'One folder is' : `${n} folders are`);
/** What the list of folders says isn't well: copies it refuses, and folders it can't reach. */
export const ofFolders = (list) => [
  list?.blocked > 0 && { state: 'warn', says: `${folders(list.blocked)} not shown: a copy of one that is here.` },
  list?.unavailable > 0 && { state: 'warn', says: `${folders(list.unavailable)} out of reach just now.` },
  list?.unusable > 0 && { state: 'bad', says: `${folders(list.unusable)} here and can\u2019t be opened. \u201cgeniuz folder list\u201d in a terminal says why.` },
];

/**
 * What is said of AI apps still running the Geniuz from before the last update: the
 * one at the top of the page, and the row's own words. No row where none is running.
 * Where the command itself is the older one (Linux), opening the app again changes nothing.
 * @param {{ running: number, older: number, unsure?: number, command?: string } | null} servers  null where it couldn't be read
 */
export function ofServers(servers, isMac = false) {
  if (!servers) return { need: null, row: { state: 'plain', says: '\u2014' } };
  const { running, older, unsure = 0, command } = servers;
  const all = running + unsure;
  if (command) {
    return {
      need: { state: 'warn', says: `The geniuz command is ${command}, older than this window. AI apps set up with it run that one. Run the install script again to update it, then open them again.` },
      row: all ? { state: 'warn', says: `${all === 1 ? 'One' : all}, ${unsure ? 'which may be running' : 'running'} Geniuz ${command} or older` } : null,
    };
  }
  if (!all) return { need: null, row: null };
  if (!older && !unsure) return { need: null, row: { state: 'ok', says: running === 1 ? 'One, running the installed Geniuz' : `${running}, all running the installed Geniuz` } };
  const many = older + unsure > 1;
  // Connections are what is counted, and one app can have two.
  const who = many ? 'One or more AI apps that were open during the last update' : 'An AI app that was open during the last update';
  const again = `Quit ${many ? 'each' : 'it'} and open it again when it suits you: Claude Desktop, or a Claude Code session.${
    // macOS can keep an app running after it is quit (macOS 27): these are its Dock's own words.
    isMac ? ' If an app\u2019s icon stays in the Dock after you quit it, Control-click it and choose Stop Running in Background first.' : ''}`;
  const count = all === 1 ? 'One' : all;
  const how = older === all ? `${all > 1 ? `${count}, all` : 'One,'} running the older Geniuz`
    : unsure === all ? `${count}, which may be running the older Geniuz`
      : older ? `${older} of ${all} ${older === 1 ? 'is' : 'are'} running the older Geniuz${unsure ? `, ${unsure} more may be` : ''}`
        : `${unsure} of ${all} may be running the older Geniuz`;
  return {
    need: { state: 'warn', says: `${who} ${older ? (many ? 'are' : 'is') : 'may be'} still using the older Geniuz. ${again}` },
    row: { state: 'warn', says: how },
  };
}

/**
 * @param {({ state: 'warn' | 'bad', says: string } | null | false)[]} needs  what isn't well, most pressing first
 * @returns {{ state: 'ok' | 'warn' | 'bad', head: string, says: string[] }}
 */
export function statusSummary(needs) {
  const all = needs.filter(Boolean);
  if (!all.length) return { state: 'ok', head: 'Nothing needs your attention', says: [] };
  return {
    state: all.some((n) => n.state === 'bad') ? 'bad' : 'warn',
    head: `${COUNTS[all.length] || `${all.length} things need`} your attention`,
    says: all.map((n) => n.says),
  };
}
