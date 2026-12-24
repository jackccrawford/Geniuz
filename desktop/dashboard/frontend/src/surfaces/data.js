// data.js — Data & Export surface in Tool register.
//
// The statement-of-sovereignty page: where a folder lives and how to take a copy
// of it. A Folder pulldown (like Keep's) chooses which folder; it starts on the
// one the window shows. Two .data-cards, max-width 720px (the class supplies the cap).
// No destructive actions. No cloud. Just observation + safe export.

import { byName } from '../folderOrder.js';
import * as api from '../api.js';
import * as fmt from '../format.js';
import { faceTile } from '../face.js';
import { clearFeedback, showError, showNote } from '../feedback.js';

export async function mount(container) {
  container.innerHTML = `<div class="surface-loading">Loading your data…</div>`;

  let list;
  try {
    list = await api.listFolders();
  } catch (e) {
    container.innerHTML = `
      <main class="main">
        <div class="surface-error">
          <h2>Couldn't read your folders.</h2>
          <p>${escapeHtml(e?.message || String(e))}</p>
        </div>
      </main>
    `;
    return;
  }
  const folders = list?.folders || [];
  let chosen = folders.find((f) => f.current) || folders[0] || null;

  const root = document.createElement('main');
  root.className = 'main';

  // Header
  const header = document.createElement('header');
  header.className = 'main-header';
  header.innerHTML = `
    <h1 class="main-header__title">Data &amp; Export</h1>
    <p class="main-header__sub">Where your memory lives, and how to take it with you.</p>
  `;
  root.appendChild(header);

  const body = document.createElement('div');
  body.className = 'main-body';
  root.appendChild(body);

  // ---- Folder: which one this page is about (only when there's a choice) ----
  let folderSelect = null;
  if (folders.length > 1) {
    // The folder this page is about, as large as a folder's own page says it: its face
    // and name. The menu itself lies over them, unseen, so it opens as the system's does.
    const pick = document.createElement('label');
    pick.className = 'data-pick';
    pick.innerHTML = `
      <span class="data-pick__face"></span>
      <span class="data-pick__text">
        <span class="data-pick__name"></span>
        <span class="data-pick__hint">Choose another folder</span>
      </span>
      <svg class="data-pick__caret" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 6.5 8 3.5l3 3"/><path d="M5 9.5l3 3 3-3"/></svg>
      <select name="folder" aria-label="Folder">
        ${[...folders].sort(byName).map((f) => `<option value="${escapeHtml(f.uuid)}"${f === chosen ? ' selected' : ''}>${escapeHtml(f.name)}</option>`).join('')}
      </select>
    `;
    body.appendChild(pick);
    folderSelect = pick.querySelector('select');
  }

  // ---- Card 1: Where this folder lives --------------------------------------
  const locCard = document.createElement('section');
  locCard.className = 'data-card';
  locCard.innerHTML = `
    <h2 class="data-card__title">Where your memory lives</h2>
    <div class="data-card__body">
      <p>Your memories are on this computer. There\u2019s no account, and nothing you keep is sent to us. Geniuz goes online to look for a new version (at GitHub, and Settings can turn that off), and once to fetch what it needs to search by meaning (from Hugging Face).</p>
      <p class="data-elsewhere" hidden></p>
      <p class="data-loc-line"><span class="data-card__path data-loc-path"></span></p>
      <p class="data-loc-stats" style="color:var(--ink-3);font-size:var(--fs-micro);"></p>
    </div>
    <div class="data-card__actions">
      <button type="button" class="btn" data-action="reveal">${document.documentElement.classList.contains('os-mac') ? 'Reveal in Finder' : 'Open folder'}</button>
      <button type="button" class="btn btn--ghost" data-action="copy">Copy path</button>
      <span class="data-card__feedback" style="font-size:var(--fs-micro);color:var(--ink-3);align-self:center;"></span>
    </div>
  `;
  body.appendChild(locCard);

  // Set up by the person, to stand in for the built-in model where that can't be had: then
  // words do leave this computer.
  api.embedsElsewhere().then((host) => {
    if (!host) return;
    const p = locCard.querySelector('.data-elsewhere');
    p.textContent = `You have set up ${host} for search by meaning. While Geniuz can\u2019t do that here by itself, what you keep and look for is sent there.`;
    p.hidden = false;
  }).catch(() => {});

  const locPath = locCard.querySelector('.data-loc-path');
  const locStats = locCard.querySelector('.data-loc-stats');
  const revealBtn = locCard.querySelector('[data-action="reveal"]');
  const copyBtn = locCard.querySelector('[data-action="copy"]');
  const locFeedback = locCard.querySelector('.data-card__feedback');

  revealBtn.addEventListener('click', async () => {
    if (!chosen) return;
    try {
      await api.openPath(chosen.location);
    } catch (e) {
      showError(locFeedback, e?.message || String(e));
    }
  });

  copyBtn.addEventListener('click', async () => {
    if (!chosen) return;
    try {
      await navigator.clipboard.writeText(chosen.location);
      showNote(locFeedback, 'Copied.');
    } catch (e) {
      showError(locFeedback, `Couldn't copy: ${e?.message || String(e)}`);
    }
  });

  // ---- Card 2: Export ------------------------------------------------------
  const exportCard = document.createElement('section');
  exportCard.className = 'data-card';
  exportCard.innerHTML = `
    <h2 class="data-card__title">Export</h2>
    <div class="data-card__body">
      <p>Export makes one file with everything in <span class="data-export-name"></span>. Copy it, back it up, or move it to another computer.</p>
      <p style="color:var(--ink-3);font-size:var(--fs-micro);">It is a plain SQLite database, which any SQLite tool opens.</p>
    </div>
    <div class="data-card__actions">
      <button type="button" class="btn btn--primary" data-action="export"></button>
    </div>
    <div class="data-card__export-result" style="margin-top:var(--s-3);font-size:var(--fs-micro);"></div>
  `;
  body.appendChild(exportCard);

  const exportName = exportCard.querySelector('.data-export-name');
  const exportBtn = exportCard.querySelector('[data-action="export"]');
  const exportResult = exportCard.querySelector('.data-card__export-result');

  // Both cards describe the folder chosen above. The size is asked for separately;
  // a folder that changes while it's being asked for keeps only the newest answer.
  let asked = 0;
  let exporting = false; // the button stays disabled while an export runs, whatever is picked
  const show = async () => {
    if (!exporting) clearFeedback(exportResult);
    if (!chosen) {
      // Nowhere to open and nothing to export yet: what is said of a folder is still true.
      for (const el of [locCard.querySelector('.data-loc-line'), locStats, locCard.querySelector('.data-card__actions'), exportCard.querySelector('.data-card__actions')]) el.hidden = true;
      exportName.textContent = 'a folder, once there is one';
      return;
    }
    if (folderSelect) {
      body.querySelector('.data-pick__name').textContent = chosen.name;
      body.querySelector('.data-pick__face').replaceChildren(faceTile(chosen, 'data-pick__tile'));
    }
    locPath.textContent = chosen.location;
    exportName.innerHTML = `<strong>${escapeHtml(chosen.name)}</strong>`;
    exportBtn.textContent = `Export ${chosen.name}…`;
    exportBtn.disabled = exporting;
    const parts = (bytes) => [
      `${chosen.name}`,
      `${fmt.number(chosen.memories)} ${chosen.memories === 1 ? 'memory' : 'memories'}`,
      bytes == null ? null : fmt.bytes(bytes).join(' ') + ' on disk',
      chosen.last_written ? `last write ${fmt.ago(chosen.last_written)}` : null,
    ].filter(Boolean).join(' · ');
    locStats.textContent = parts(null);
    const mine = ++asked;
    try {
      const bytes = await api.folderDiskBytes(chosen.uuid);
      if (mine === asked) locStats.textContent = parts(bytes);
    } catch { /* the count and date are shown already */ }
  };

  folderSelect?.addEventListener('change', () => {
    chosen = folders.find((f) => f.uuid === folderSelect.value) || chosen;
    show();
  });

  exportBtn.addEventListener('click', async () => {
    if (!chosen) return;
    if (exporting) return;
    const folder = chosen;
    const suggested = await defaultExportPath(folder);

    // Native save dialog via tauri-plugin-dialog. window.prompt() is
    // unavailable in WKWebView, so we ask the OS for a Save As panel.
    let targetPath = null;
    try {
      const { save } = window.__TAURI__.dialog || {};
      if (typeof save === 'function') {
        targetPath = await save({
          defaultPath: suggested,
          title: `Export ${folder.name}`,
          filters: [{ name: 'SQLite database', extensions: ['db'] }],
        });
      }
    } catch (e) {
      exportResult.style.cssText = `margin-top:var(--s-3);font-size:var(--fs-micro);color:var(--status-bad);`;
      showError(exportResult, `Couldn't open save panel: ${e?.message || String(e)}`);
      return;
    }
    if (!targetPath) {
      // User cancelled or dialog unavailable.
      clearFeedback(exportResult);
      exportResult.style.cssText = 'margin-top:var(--s-3);font-size:var(--fs-micro);';
      return;
    }

    exporting = true;
    exportBtn.disabled = true;
    root.toggleAttribute('data-busy', true); // View > Refresh leaves the page as it is
    exportResult.style.cssText = 'margin-top:var(--s-3);font-size:var(--fs-micro);color:var(--ink-3);';
    clearFeedback(exportResult);
    exportResult.textContent = `Exporting ${folder.name}…`;

    try {
      const bytes = await api.exportMemoryDbTo(targetPath, folder.uuid);
      const [num, unit] = fmt.bytes(bytes);
      exportResult.style.cssText = 'margin-top:var(--s-3);font-size:var(--fs-micro);color:var(--ink-2);';
      exportResult.innerHTML = `<span class="done-dot" aria-hidden="true"></span>Exported ${escapeHtml(folder.name)}, ${escapeHtml(num)} ${escapeHtml(unit)} (${escapeHtml(String(bytes))} bytes), to <span class="data-card__path">${escapeHtml(targetPath)}</span>`;
    } catch (e) {
      exportResult.style.cssText = `margin-top:var(--s-3);font-size:var(--fs-micro);color:var(--status-bad);`;
      showError(exportResult, `Export failed: ${e?.message || String(e)}`);
    } finally {
      exporting = false;
      root.toggleAttribute('data-busy', false);
      exportBtn.disabled = !chosen;
    }
  });

  container.innerHTML = '';
  container.appendChild(root);
  show();
}

// ---- helpers --------------------------------------------------------------

// Suggest <Desktop>/geniuz-<NAME>-<ID>-<stamp>.db, so the file says which folder
// is inside. The Desktop comes from the system (Tauri's path API), wherever the
// folder itself lives; without it, the save panel opens on the file name alone.
async function defaultExportPath(folder) {
  let desktop = null;
  try { desktop = await window.__TAURI__?.path?.desktopDir?.(); } catch { desktop = null; }

  const now = new Date();
  const pad = (n) => String(n).padStart(2, '0');
  const stamp =
    `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}` +
    `-${pad(now.getHours())}${pad(now.getMinutes())}${pad(now.getSeconds())}`;
  // Letters, digits, dash and underscore only: a name can hold anything.
  const safe = (folder.name || 'folder').replace(/[^A-Za-z0-9_-]+/g, '-').replace(/^-+|-+$/g, '') || 'folder';
  const file = `geniuz-${safe}-${folder.id}-${stamp}.db`;

  if (!desktop) return file;
  try { return await window.__TAURI__.path.join(desktop, file); } catch { return file; }
}

function escapeHtml(s) {
  return String(s ?? '')
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}
