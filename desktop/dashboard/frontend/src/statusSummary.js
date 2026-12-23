// statusSummary.js — the one line at the top of Status: that all is well, or what isn't.
// No page in here, so it can be tested alone (desktop/dashboard/tests-js).

const COUNTS = ['', 'One thing needs', 'Two things need', 'Three things need', 'Four things need', 'Five things need'];

/** "3 folders are" and "One folder is", for what is said of folders the window can't show. */
const folders = (n) => (n === 1 ? 'One folder is' : `${n} folders are`);
/** What the list of folders says isn't well: copies it refuses, and folders it can't reach. */
export const ofFolders = (list) => [
  list?.blocked > 0 && { state: 'warn', says: `${folders(list.blocked)} not shown: ${list.blocked === 1 ? 'a copy of one that is here' : 'copies of ones that are here'}.` },
  list?.unavailable > 0 && { state: 'warn', says: `${folders(list.unavailable)} out of reach just now.` },
  list?.unusable > 0 && { state: 'bad', says: `${folders(list.unusable)} here and can\u2019t be opened. \u201cgeniuz folder list\u201d in a terminal says why.` },
];

/**
 * Whether two paths name the same directory, however each ends. Windows takes either
 * slash and any capitals; a path that begins with a drive or a share is one of its.
 */
export function samePath(a, b) {
  const windows = /^([a-z]:[\\/]|[\\/]{2})/i;
  const tidy = (p) => {
    const s = String(p);
    return windows.test(s) ? s.replace(/[\\/]+/g, '\\').replace(/\\$/, '').toLowerCase() : s.replace(/\/+$/, '');
  };
  return tidy(a) === tidy(b);
}

/** Opened again many times a day, or left open for days on purpose: never asked for. */
const COME_AND_GO = ['Claude Code', 'Codex', 'OpenCode'];

/**
 * What is said of the AI apps that Geniuz serves: a row for each kind, and what needs
 * doing. An app goes on running the Geniuz it was opened with, and that one goes on
 * working. So one opened once and left (Claude Desktop, an editor) is asked for again,
 * and a session of Claude Code, of which there can be a dozen, is not: each has the
 * newer one when it is next opened.
 *
 * Claude Desktop has its row whether or not it is open, from its settings.
 *
 * @param {{ apps?: { name: string | null, open: number, older: number, unsure: number, older_in: string[] }[], command?: string } | null} servers  null where it couldn't be read
 * @param {{ configured?: boolean | null, hasGeniuz?: boolean }} claude  what Claude Desktop's settings say
 * @returns {{ needs: { state: 'warn', says: string }[], rows: { label: string, says: string, state: string, title?: string }[] }}
 */
export function ofApps(servers, claude, isMac = false) {
  const needs = [];
  const rows = [];
  // On Linux the command and the window are installed each by itself. Where the command is
  // the older one, opening an app again changes nothing, so no row says that it would.
  const apps = (servers?.apps || []).map((a) => (servers.command ? { ...a, older: 0, unsure: 0, older_in: [] } : a));
  const again = (name, older) => {
    // macOS can keep an app running after it is quit (macOS 27): these are its Dock's own words.
    // Elsewhere closing an app's window can leave it running in the tray, which looks the
    // same as having quit it (Claude Desktop on Linux).
    const dock = isMac ? ' If its icon stays in the Dock after you quit it, Control-click it and choose Stop Running in Background first.'
      : ' Closing its window can leave it running: quit it from its icon in the tray.';
    needs.push({ state: 'warn', says: `${name} ${older ? 'is still' : 'may still be'} using the older Geniuz. Quit it and open it again when it suits you.${dock}` });
    return older ? 'on the older Geniuz until it is opened again' : 'maybe on the older Geniuz until it is opened again';
  };

  const desktop = apps.find((a) => a.name === 'Claude Desktop');
  const connected = !!(claude.configured && claude.hasGeniuz);
  if (claude.configured === null || claude.configured === undefined) rows.push({ label: 'Claude Desktop', says: '\u2014', state: 'plain' });
  else if (connected || desktop) {
    const late = desktop && (desktop.older || desktop.unsure) ? again('Claude Desktop', desktop.older > 0) : '';
    rows.push({ label: 'Claude Desktop', says: late ? `Connected, ${late}` : 'Connected', state: late ? 'warn' : 'ok' });
  } else rows.push({ label: 'Claude Desktop', says: claude.configured ? 'Not connected: Geniuz is not in its settings' : 'No Claude Desktop settings found', state: claude.configured ? 'warn' : 'none' });

  // Those that come and go, then the rest by name, then what couldn't be named.
  const place = (a) => (COME_AND_GO.includes(a.name) ? COME_AND_GO.indexOf(a.name) : a.name ? 10 : 20);
  for (const a of apps.filter((x) => x !== desktop).sort((x, y) => place(x) - place(y) || (x.name || '').localeCompare(y.name || ''))) {
    const late = a.older + a.unsure;
    const calm = !a.name || COME_AND_GO.includes(a.name);
    if (!calm) {
      const says = late ? again(a.name, a.older > 0) : '';
      rows.push({ label: a.name, says: says ? `Connected, ${says}` : 'Connected', state: says ? 'warn' : 'ok' });
      continue;
    }
    const many = a.name ? `${a.open} open ${a.open === 1 ? 'session' : 'sessions'}` : `${a.open} connected`;
    const next = `${a.open === 1 ? 'gets' : late === a.open ? 'each gets' : late === 1 ? '1 gets' : `${late} get`} the new version when next opened`;
    rows.push({
      label: a.name || 'Other AI apps', state: 'ok', says: late ? `${many} \u00b7 ${next}` : many,
      title: a.older_in?.length ? `Opened before the last update: ${a.older_in.join(', ')}` : undefined,
    });
  }

  if (servers?.command) {
    needs.push({ state: 'warn', says: `The geniuz command is ${servers.command}, older than this window. AI apps set up with it run that one. Run the install script again to update it, then open them again.` });
    rows.push({ label: 'The geniuz command', says: `${servers.command}, older than this window`, state: 'warn' });
  }
  return { needs, rows };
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
