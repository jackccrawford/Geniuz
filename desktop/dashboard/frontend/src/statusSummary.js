// statusSummary.js — the one line at the top of Status: that all is well, or what isn't.
// No page in here, so it can be tested alone (desktop/dashboard/tests-js).

import { stillToCome } from './modelNote.js';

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
 * Why an app is still on the older Geniuz, by the two times that tell: someone who opened it
 * again just before the update would otherwise read that it hadn't worked. As the reader
 * writes times; a day other than today is named.
 *
 * @param {string} name
 * @param {{ opened: number, updated: number } | undefined} at  in seconds since 1970; left out where it isn't known
 * @param {boolean} sure  that it is the older one it uses
 */
export function whyOlder(name, at, sure, now = new Date(), locale = undefined) {
  if (!at) return `${name} ${sure ? 'is still' : 'may still be'} using the older Geniuz.`;
  const [opened, updated] = [at.opened, at.updated].map((s) => new Date(s * 1000));
  const clock = (d) => d.toLocaleTimeString(locale, { hour: 'numeric', minute: '2-digit' });
  const date = (d) => d.toLocaleDateString(locale, { month: 'short', day: 'numeric', ...(d.getFullYear() === now.getFullYear() ? {} : { year: 'numeric' }) });
  const today = (d) => d.toDateString() === now.toDateString();
  const when = today(updated) ? `at ${clock(updated)}` : `on ${date(updated)} at ${clock(updated)}`;
  const so = `so it ${sure ? 'is still' : 'may still be'} using the older one.`;
  // To the minute the two can be the same, and "since 12:52, updated at 12:52" explains nothing.
  if (Math.floor(at.opened / 60) === Math.floor(at.updated / 60)) return `${name} was opened just before Geniuz was updated ${when}, ${so}`;
  return `${name} has been open since ${today(opened) ? '' : `${date(opened)} at `}${clock(opened)}. Geniuz was updated ${when}, ${so}`;
}

/**
 * What is said of the AI apps that Geniuz serves: a row for each kind, and what needs
 * doing. An app goes on running the Geniuz it was opened with, and that one goes on
 * working. So one opened once and left (Claude Desktop, an editor) is asked for again,
 * and a session of Claude Code, of which there can be a dozen, is not: each has the
 * newer one when it is next opened.
 *
 * Claude Desktop has its row whether or not it is open, from its settings.
 *
 * @param {{ apps?: { name: string | null, open: number, older: number, unsure: number, older_in: string[] }[], late?: { app: string, opened: number, updated: number }[], command?: string } | null} servers  null where it couldn't be read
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
    needs.push({ state: 'warn', says: `${whyOlder(name, servers.late?.find((l) => l.app === name), older)} Quit it and open it again when it suits you.${dock}` });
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

/** How many memories can't be found by meaning yet. No memories, or no telling: none. */
export const waiting = (status) => (status?.memory_count && status.embedding_count != null ? Math.max(0, status.memory_count - status.embedding_count) : 0);

/**
 * What Status looks at again every few seconds while it is up, in one string: another one
 * means that the page is to be drawn again. While memories wait (`wait`), how many: they are
 * made ready one after another. With none waiting that isn't asked, since it reads the
 * whole data directory. Null where something couldn't be read.
 */
export const asItIs = (servers, model, wait) => JSON.stringify([servers, model, wait]);
export async function lookAgain(api, wait) {
  try {
    return asItIs(...await Promise.all([api.serversRunning(), api.searchModel(), wait ? api.getStatus().then(waiting) : 0]));
  } catch { return null; }
}

/**
 * Everything that needs a look, from what was read: what the Status page says at its top,
 * and what the mark beside Status in the sidebar stands for. In one place, so that the two
 * can't differ.
 *
 * @param {{ status: any, servers: any, model?: any, update?: any, list?: any, stale?: string | false, unread?: boolean, isMac?: boolean }} read
 *   `status` as get_status gives it, `servers` as servers_running does (null where it couldn't be read), `model` as
 *   search_model does, `update` a newer release, `list` the list of folders, `stale` what to say where this window is an older Geniuz.
 */
export function whatNeeds({ status, servers, model = null, update = null, list = null, stale = false, unread = false, isMac = false }) {
  const { memory_count: memories = null, embedding_count: found = null, indexed_pct: pct = null } = status || {};
  const configured = status?.claude_desktop_configured;
  const hasGeniuz = status?.claude_desktop_has_geniuz;
  const home = status?.claude_desktop_home ?? null;
  const dir = status?.data_dir ?? null;
  const apps = ofApps(servers, { configured, hasGeniuz }, isMac);
  // Every memory embedded is well; any that isn't can't be found by meaning, and most of
  // them not is worse. No memories: nothing to judge.
  const wait = waiting(status);
  // Nor while the model for it is still to come: that is Geniuz's to see to (modelNote.js).
  const coming = stillToCome(model);
  const indexed = !memories || found == null ? 'plain' : wait && coming ? 'none' : !wait ? 'ok' : pct < 50 ? 'bad' : 'warn';
  const folder = (list?.folders || []).find((f) => f.current)?.name || 'this folder';
  const needs = [
    (indexed === 'warn' || indexed === 'bad') && {
      state: indexed,
      says: `${wait.toLocaleString()} ${wait === 1 ? 'memory' : 'memories'} in ${folder} can't be found by meaning yet, only by words.`,
    },
    !status?.embedding_model && !!found && { state: 'warn', says: 'The model that finds by meaning isn\u2019t known.' },
    configured && !hasGeniuz && !apps.rows.some((a) => a.label === 'Claude Desktop' && a.state === 'ok') && { state: 'warn', says: 'Claude Desktop is here, and Geniuz isn\u2019t in its settings.' },
    configured && hasGeniuz && home && !(dir && samePath(home, dir)) && { state: 'warn', says: 'Claude Desktop is given another data location than the one this window shows.' },
    stale ? { state: 'warn', says: stale } : update && { state: 'warn', says: `Geniuz ${update.version} is available.` },
    ...apps.needs,
    ...ofFolders(list),
    unread && { state: 'warn', says: 'Some of what is below couldn\u2019t be read just now.' },
  ].filter(Boolean);
  return { needs, apps, wait, indexed };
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
