// status.js — Status surface in Tool register.
//
// What can be well or unwell comes first, so that it is seen without scrolling: the AI
// apps that use Geniuz, a line for each kind, and this copy of it. Then the facts: all
// the folders together, the one last open, and where Claude Desktop's settings are.
// Each section uses .status-section / .status-row primitives from styles.css.
// A dot is a judgement (ok/warn/bad), so only a row that can be well or unwell has
// one: a count, a size or a path is a fact and has none. The one action here is
// downloading a newer release.

import * as api from '../api.js';
import * as fmt from '../format.js';
import { getState } from '../store.js';
import { noFoldersPage } from '../components/noFolders.js';
import { connecting } from '../components/sayToAI.js';
import { connectedApp } from '../talk.js';
import { OUTDATED, outdatedAdvice } from '../outdated.js';
import { asItIs, lookAgain, ofApps, samePath, statusSummary, whatNeeds } from '../statusSummary.js';
import { modelRow, notYet, stillToCome } from '../modelNote.js';
import { sayWhatNeeds } from '../statusMark.js';

// How often the page looks again whether an AI app still runs the older Geniuz: it is
// what is kept open while that is put right.
const LOOK_AGAIN = 4000;

/** `over`: the page on screen, to be drawn again in place, with nothing shown meanwhile. */
export async function mount(container, { over = null } = {}) {
  if (getState().noFolders) {
    await withoutFolders(container);
    return;
  }
  if (!over) container.innerHTML = `<div class="surface-loading">Reading status…</div>`;

  let status;
  try {
    status = await api.getStatus();
  } catch (e) {
    if (over) return false; // what is on screen was read; the next look may do better
    container.innerHTML = `
      <main class="main">
        <header class="main-header">
          <h1 class="main-header__title">Status</h1>
          <p class="main-header__sub">Where your memory lives and what it's connected to.</p>
        </header>
        <div class="main-body">
          <div class="surface-error">
            <h2>Couldn't read status.</h2>
            <p>${escapeHtml(e?.message || String(e))}</p>
            <p>The folders are in <code>${escapeHtml(getState().dataDir || '~/.geniuz')}</code>: one directory per folder, named by its ID, and My memory, where there is one, as <code>memory.db</code>.</p>
          </div>
        </div>
      </main>
    `;
    return;
  }

  const root = document.createElement('main');
  root.className = 'main';

  // ---- Header --------------------------------------------------------------
  const header = document.createElement('header');
  header.className = 'main-header';
  header.innerHTML = `
    <h1 class="main-header__title">Status</h1>
    <p class="main-header__sub">Where your memory lives and what it's connected to.</p>
  `;
  root.appendChild(header);

  const body = document.createElement('div');
  body.className = 'main-body';
  root.appendChild(body);

  // ---- What was read ----------------------------------------------------------
  const memCount = status?.memory_count ?? null;
  const embCount = status?.embedding_count ?? null;
  const indexedPct = status?.indexed_pct ?? null;
  const embedModel = status?.embedding_model ?? null;
  const dataDir = status?.data_dir ?? null;
  const dataBytes = status?.data_dir_bytes ?? null;
  const cdConfigured = status?.claude_desktop_configured;
  const cdHasGeniuz = status?.claude_desktop_has_geniuz;
  const cdPath = status?.claude_desktop_config_path ?? null;
  const cdHome = status?.claude_desktop_home ?? null;
  const size = (bytes) => {
    if (bytes === null || bytes === undefined) return '—';
    const [num, unit] = fmt.bytes(bytes);
    return `${num} ${unit}`;
  };
  const mono = (text) => `<code style="font-family:var(--font-mono);font-size:var(--fs-micro);color:var(--ink-2);">${escapeHtml(text)}</code>`;

  // ---- The folder last open: its numbers, read here and shown below -------------
  const folders = getState().folders?.folders || null;
  const folder = (folders || []).find((f) => f.current) || null;
  const folderBytes = await api.getFolderStats(folder?.uuid || null).then((st) => st.storage_bytes).catch(() => null);

  const [version, checked, servers, model] = await Promise.all([
    api.getAppVersion().catch(() => null),
    api.getUpdate().catch(() => null),
    api.serversRunning().catch(() => null),
    api.searchModel().catch(() => null),
  ]);
  // A newer Geniuz installed while this window was open: the window is still the
  // older one, and would otherwise call itself up to date.
  const stale = !!status?.replaced_since_start || !!getState().outdated;
  const update = checked?.newer || null;
  const list = getState().folders;
  // With one folder there is no whole to tell apart from it.
  const only = folders?.length === 1 && !list.archived?.length && !list.unavailable && !list.blocked && !list.unusable;
  const { needs, apps, wait, indexed: indexedDot } = whatNeeds({
    status, servers, model, update, list, isMac: /Mac/.test(navigator.platform),
    stale: stale && `${OUTDATED} ${outdatedAdvice(/Mac/.test(navigator.platform))}`,
    unread: [memCount, embCount, dataBytes, only ? 0 : folderBytes, folders, servers].some((x) => x === null || x === undefined),
  });

  const allMemories = folders ? folders.reduce((sum, f) => sum + (Number(f.memories) || 0), 0) : null;
  const modelSays = modelRow(model, allMemories);
  const embeddedValue =
    embCount === null || embCount === undefined || memCount === null || memCount === undefined
      ? '—'
      : !memCount ? '—' : !wait ? (memCount === 1 ? 'Yes' : 'All of them')
        : stillToCome(model) ? notYet(wait, model)
        : `${fmt.number(embCount)} of ${fmt.number(memCount)}${indexedPct === null || indexedPct === undefined ? '' : ` (${Math.min(99, Math.floor(indexedPct))}%)`}`;


  // ---- All folders ---------------------------------------------------------------
  const modelBytes = Number(status?.models_bytes) || 0;
  const where = [
    row('Data location', dataDir ? escapeHtml(dataDir) : '—', 'plain'),
    // The model is far larger than a new person's memories: said, or they wonder what grew.
    row('Size on disk', size(dataBytes) + (modelBytes && dataBytes ? ` · ${size(modelBytes)} of it is the search model` : ''), 'plain'),
  ];
  if (!only) {
    body.appendChild(section('All folders', [
      row('Folders', folders ? fmt.number(folders.length) : '—', 'plain'),
      row('Memories', allMemories === null ? '—' : fmt.number(allMemories), 'plain'),
      ...where,
    ]));
  }

  // ---- The folder last open, after the whole: Status may be reached from no folder at all ----
  body.appendChild(section(!folder ? 'The folder last open' : only ? folder.name : `${folder.name}, the folder last open`, [
    row('Memories', memCount === null || memCount === undefined ? '—' : fmt.number(memCount), 'plain'),
    row('Can be found by meaning', embeddedValue, indexedDot),
    // With nothing embedded yet there is no model to name, and nothing wrong.
    row('Search model', modelSays ? escapeHtml(modelSays) : embedModel ? escapeHtml(embedModel) : '—', modelSays || embedModel || !embCount ? 'plain' : 'warn'),
    ...(only ? where : [row('Size on disk', size(folderBytes), 'plain')]),
  ]));

  // ---- Version section -----------------------------------------------------
  // The menu-bar app checks for releases; this shows its last answer. The one
  // action on this page: a newer release opens in the browser.
  const connected = cdConfigured && cdHasGeniuz;
  const appsSection = aiApps(apps, servers, status);
  const when = checked?.checked_at ? new Date(checked.checked_at) : null;
  const lastCheck = when && !isNaN(when) ? when.toLocaleDateString(undefined, { month: 'short', day: 'numeric' }) : null;
  const versionSection = section('This copy of Geniuz', [
    row('Version',
      stale
        ? `${version ? escapeHtml(version) : '—'} · ${escapeHtml(OUTDATED)} ${escapeHtml(outdatedAdvice(/Mac/.test(navigator.platform)))}`
        : version ? escapeHtml(version) : '—',
      stale || update ? 'warn' : 'plain'),
    update
      ? row('Update available', `${escapeHtml(update.version)} · <button type="button" class="status-row__link" data-update>Download</button>`, 'warn')
      : row('Updates', lastCheck ? `Up to date (checked ${escapeHtml(lastCheck)})` : document.documentElement.classList.contains('os-mac') ? 'Not checked yet · the menu bar app checks' : 'Not checked yet', lastCheck ? 'ok' : 'none'),
  ]);
  versionSection.querySelector('[data-update]')?.addEventListener('click', () => {
    api.openUpdate().catch((e) => console.error('[geniuz] opening the update failed:', e));
  });
  body.prepend(appsSection, versionSection);

  // The entry can name a data directory of its own. Claude's Geniuz then keeps and
  // finds there, and when that is not the directory this window shows, what Claude
  // keeps will not appear here: say so, since nothing else would.
  const same = dataDir && cdHome && samePath(cdHome, dataDir);
  body.appendChild(section('Claude Desktop\u2019s settings', [
    row('Settings file', cdPath ? mono(cdPath) : '\u2014', 'plain'),
    connected && cdHome && row('Data location it is given', same ? escapeHtml(cdHome) : `${escapeHtml(cdHome)} · not the one this window shows`, same ? 'plain' : 'warn'),
  ].filter(Boolean)));

  // ---- The page in one line -------------------------------------------------
  const { state, head, says } = statusSummary(needs);
  const line = document.createElement('section');
  line.className = `status-summary is-${state}`;
  line.innerHTML = `<span class="status-row__dot${state === 'ok' ? '' : ` is-${state}`}" aria-hidden="true"></span>
    <div><p class="status-summary__head">${escapeHtml(head)}</p>${says.map((s) => `<p>${escapeHtml(s)}</p>`).join('')}</div>`;
  body.prepend(line);

  const scrolled = over?.querySelector('.main-body')?.scrollTop || 0;
  if (over && !over.isConnected) return; // gone to another page meanwhile
  sayWhatNeeds(needs.length > 0);
  if (over && over.innerHTML === root.innerHTML) return; // as it was: a press or words chosen on it stay
  container.innerHTML = '';
  container.appendChild(root);
  body.scrollTop = scrolled;

  // While it is up: a newer Geniuz installed, an AI app opened again, or the window come
  // back to from putting something right. Once this page is drawn again, its successor looks.
  let known = asItIs(servers, model, wait);
  let looking = false; // one look at a time, however slow the answer
  const again = () => { stop(); mount(container, { over: root }).then((read) => {
    if (read === false) known = ''; // so that the next look asks again
    if (root.isConnected) start();
  }); };
  const live = (f) => (ev) => { if (root.isConnected) f(ev); else stop(); };
  const onOutdated = live(again);
  const onFocus = live(again);
  // The counts the sidebar follows: the totals here are of the same folders.
  const onCounts = live((ev) => {
    const now = (ev.detail || []).reduce((sum, f) => sum + (Number(f.memories) || 0), 0);
    if (allMemories !== null && now !== allMemories) again();
  });
  let timer = null;
  const start = () => {
    if (!stale) document.addEventListener('geniuz:outdated', onOutdated);
    document.addEventListener('geniuz:folder-counts', onCounts);
    window.addEventListener('focus', onFocus);
    timer = setInterval(live(async () => {
      if (document.hidden || looking) return;
      looking = true;
      const now = await lookAgain(api, wait);
      looking = false;
      // (Stopped meanwhile: the page is being drawn again already.)
      if (!timer || !root.isConnected || !now || now === known) return;
      known = now; // where it changes no word on the page, it is not asked about again
      again();
    }), LOOK_AGAIN);
  };
  const stop = () => {
    document.removeEventListener('geniuz:outdated', onOutdated);
    document.removeEventListener('geniuz:folder-counts', onCounts);
    window.removeEventListener('focus', onFocus);
    clearInterval(timer);
    timer = null;
  };
  start();
}

/** Before there is a folder: whether an AI is connected, which comes first, and then the way to make one. */
async function withoutFolders(container) {
  const read = async () => {
    const [servers, claude] = await Promise.all([api.serversRunning().catch(() => null), api.claudeDesktop().catch(() => null)]);
    const apps = ofApps(servers, { configured: claude?.claude_desktop_configured, hasGeniuz: claude?.claude_desktop_has_geniuz }, /Mac/.test(navigator.platform));
    return aiApps(apps, servers, claude);
  };
  const page = noFoldersPage('Status');
  let apps = await read();
  page.querySelector('.main-body').prepend(apps);
  container.replaceChildren(page);
  // Come back to from connecting one.
  window.addEventListener('focus', async function again() {
    if (!page.isConnected) { window.removeEventListener('focus', again); return; }
    const now = await read();
    if (now.innerHTML === apps.innerHTML) return;
    apps.replaceWith(now);
    apps = now;
  });
}

// ---- helpers ---------------------------------------------------------------

/** The AI apps, a row for each kind; and where none is connected, how to connect one. */
function aiApps(apps, servers, claude) {
  const sec = section('AI apps', apps.rows.map((a) => row(a.label, a.title ? `<span title="${escapeHtml(a.title)}">${escapeHtml(a.says)}</span>` : escapeHtml(a.says), a.state)));
  if ((servers || claude) && !connectedApp(servers, claude)) sec.appendChild(connecting());
  return sec;
}

function section(label, rowsHtml) {
  const sec = document.createElement('section');
  sec.className = 'status-section';
  sec.innerHTML = `
    <div class="status-section__label">${escapeHtml(label)}</div>
    ${rowsHtml.join('')}
  `;
  return sec;
}

/**
 * `dotState`: 'ok', 'warn' or 'bad' for a row that can be well or unwell; 'none' (a
 * ring) for one with nothing to judge yet; 'plain' for a fact, which gets no dot,
 * only the room one would take so the values stay in line.
 */
function row(label, valueHtml, dotState) {
  const dotClass =
    dotState === 'warn' ? 'status-row__dot is-warn'
    : dotState === 'bad' ? 'status-row__dot is-bad'
    : dotState === 'none' ? 'status-row__dot is-none'
    : dotState === 'plain' ? 'status-row__dot is-plain'
    : 'status-row__dot';
  const said = { ok: 'All right', warn: 'Needs attention', bad: 'Not working' }[dotState];
  return `
    <div class="status-row">
      <span class="status-row__label">${escapeHtml(label)}</span>
      <span class="status-row__value">${valueHtml}</span>
      <span class="${dotClass}"${said ? ` role="img" aria-label="${said}"` : ''}></span>
    </div>
  `;
}

function escapeHtml(s) {
  return String(s ?? '')
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}
