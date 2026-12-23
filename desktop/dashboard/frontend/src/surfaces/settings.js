// settings.js — Settings surface in Tool register.
//
// macOS-style two-column form, centered max-width 720px. A change is shown and saved
// as it is made (liveSettings.js): there is no button to press, and nothing waits
// below the last section to be noticed. If a save fails, the control goes back to
// what is stored and the reason is said at the foot of the page, which stays in view.
//
// The controls are made once and then only told what to show. Made again on every
// change, the page lost clicks: a number typed is a change as the pointer goes down on
// a switch, and the switch it went down on was gone before it came up.
// No themes — the dashboard only has one register.

import * as api from '../api.js';
import { openShortcuts } from '../components/shortcutsDialog.js';
import { clearFeedback, showError } from '../feedback.js';
import { liveSettings } from '../liveSettings.js';

export async function mount(container) {
  container.innerHTML = `<div class="surface-loading">Loading settings…</div>`;

  let saved, appVersion, dataDir;
  try {
    [saved, appVersion, dataDir] = await Promise.all([
      api.getSettings(),
      api.getAppVersion(),
      api.getDataDir(),
    ]);
  } catch (e) {
    container.innerHTML = `
      <main class="main">
        <div class="surface-error">
          <h2>Couldn't load settings.</h2>
          <p>${escapeHtml(e?.message || String(e))}</p>
        </div>
      </main>
    `;
    return;
  }

  // ---- DOM scaffold --------------------------------------------------------
  const root = document.createElement('main');
  root.className = 'main';

  const header = document.createElement('header');
  header.className = 'main-header';
  header.innerHTML = `
    <h1 class="main-header__title">Settings</h1>
    <p class="main-header__sub">Your preferences, stored on this computer. Each change is saved as you make it.</p>
  `;
  root.appendChild(header);

  const body = document.createElement('div');
  body.className = 'main-body';
  root.appendChild(body);

  // Where a save that failed is said: a line along the foot of the page, which stays in
  // view however far the page is scrolled. Not above the settings: said there, it pushed
  // them down, and the switch just pressed was no longer under the pointer.
  const said = document.createElement('p');
  said.className = 'settings-said';
  said.setAttribute('role', 'status');
  said.setAttribute('aria-live', 'polite');
  said.hidden = true;
  const saidEl = document.createElement('span');
  said.appendChild(saidEl);
  root.appendChild(said);

  const shell = document.createElement('div');
  shell.className = 'settings-shell';
  body.appendChild(shell);

  // ---- saved as changed ----------------------------------------------------
  const live = liveSettings(saved, (next, base) => api.updateSettings(next, base), (_shown, error) => {
    showAll();
    // An earlier error is about an earlier attempt.
    if (error) showError(saidEl, `Couldn't save that change: ${error?.message || String(error)}`);
    else clearFeedback(saidEl);
    saidEl.parentElement.hidden = !error;
  });
  const update = (patch) => { live.change(patch); };

  // What each control does to show the settings as they now are.
  const shows = [];
  function showAll() {
    const settings = live.shown();
    for (const show of shows) show(settings);
    // A change on its way to the store: View > Refresh leaves the page as it is.
    root.toggleAttribute('data-busy', live.saving());
  }
  /** A switch for one setting. */
  const switchFor = (name) => {
    const t = toggle({ onChange: (v) => update({ [name]: v }) });
    shows.push((settings) => t.show(!!settings[name]));
    return t;
  };

  // ---- the controls, made once -----------------------------------------------
  function build() {

    // Startup
    shell.appendChild(section('Startup', [
      row({
        title: 'Launch Geniuz at login',
        help: document.documentElement.classList.contains('os-mac') ? 'Start the menu bar app when you sign in.' : 'Start Geniuz when you sign in.',
        control: switchFor('launch_at_login'),
      }),
    ]));

    // Display
    const countInput = document.createElement('input');
    countInput.type = 'number';
    countInput.className = 'input';
    countInput.min = '0';
    countInput.max = '20';
    countInput.style.width = '80px';
    // A number half typed is left alone; one that was entered shows what is stored.
    let typing = false;
    countInput.addEventListener('input', () => { typing = true; });
    shows.push((settings) => { if (!typing) countInput.value = String(settings.recent_memories_count ?? 5); });
    countInput.addEventListener('change', () => {
      typing = false;
      let n = parseInt(countInput.value, 10);
      if (Number.isNaN(n)) n = 0;
      n = Math.max(0, Math.min(20, n));
      countInput.value = String(n);
      update({ recent_memories_count: n });
    });

    // Only the macOS menubar app (desktop/Geniuz, Swift) reads
    // recent_memories_count. The Windows/Linux tray is a plain menu with no
    // memory list, so there the setting changed nothing — show it only
    // where it does something.
    if (/Macintosh|Mac OS X/.test(navigator.userAgent)) {
      shell.appendChild(section('Display', [
        row({
          title: 'Recent memories in the menu bar',
          help: 'How many memories the menu bar dropdown shows. 0 hides the section.',
          control: countInput,
        }),
      ]));
    }

    // Writing
    shell.appendChild(section('Writing', [
      row({
        title: 'Autocorrect as you type',
        help: 'Off, a memory is kept exactly as you typed it; the AI that reads it understands a typo. On, your computer may change words as you write, and on a Mac a pending correction takes the first click on Keep.',
        control: switchFor('autocorrect'),
      }),
    ]));

    // Updates
    const often = document.createElement('select');
    often.className = 'input';
    for (const [value, label] of [['daily', 'Daily'], ['weekly', 'Weekly'], ['manual', 'Only when I ask']]) {
      const o = document.createElement('option');
      o.value = value;
      o.textContent = label;
      often.appendChild(o);
    }
    shows.push((settings) => {
      often.value = settings.update_check_frequency || 'daily';
      often.disabled = !settings.autoupdate_enabled;
    });
    often.addEventListener('change', () => update({ update_check_frequency: often.value }));

    const checkWrap = document.createElement('div');
    checkWrap.className = 'update-check';
    const checkBtn = document.createElement('button');
    checkBtn.type = 'button';
    checkBtn.className = 'btn';
    checkBtn.textContent = 'Check now';
    const checkSaid = document.createElement('span');
    checkSaid.className = 'update-check__said';
    checkSaid.setAttribute('role', 'status');
    checkSaid.setAttribute('aria-live', 'polite');
    checkBtn.addEventListener('click', async () => {
      checkBtn.disabled = true;
      checkBtn.textContent = 'Checking…';
      try {
        const found = await api.checkUpdateNow();
        // The same words the Mac's About window uses, so one check never reads two
        // ways. Neither sentence ends on the version: "5.0.11." reads as a number
        // cut short (Jack, 10 Nov 2026).
        checkSaid.textContent = found?.newer
          ? `Geniuz ${found.newer.version} is available. Status has the download.`
          : `Geniuz ${appVersion || ''} is up to date.`.replace('  ', ' ');
      } catch (e) {
        checkSaid.textContent = `Couldn't check: ${e?.message || e}`;
      }
      checkBtn.textContent = 'Check now';
      checkBtn.disabled = false;
    });
    checkWrap.appendChild(checkSaid);
    checkWrap.appendChild(checkBtn);

    shell.appendChild(section('Updates', [
      row({
        title: 'Check for updates automatically',
        help: 'A check asks GitHub for the latest Geniuz release. GitHub sees this computer\'s internet address and the Geniuz version; none of your memories or folders are sent.',
        control: switchFor('autoupdate_enabled'),
      }),
      row({ title: 'How often', control: often }),
      row({ title: 'Check for a new version', help: 'Asks once, now, whatever is set above.', control: checkWrap }),
    ]));

    // Keyboard shortcuts: one row. The list itself is help that can be changed,
    // and lives in its own panel (also under Help in the menu).
    const showKeys = document.createElement('button');
    showKeys.type = 'button';
    showKeys.className = 'btn';
    showKeys.textContent = 'Show shortcuts';
    showKeys.addEventListener('click', () => openShortcuts());
    shell.appendChild(section('Keyboard', [
      row({
        title: 'Keyboard shortcuts',
        help: 'See them all, or change one. Also under Help in the menu.',
        control: showKeys,
      }),
    ]));

    // About
    const aboutSection = document.createElement('section');
    aboutSection.className = 'settings-section';
    const aboutLabel = document.createElement('div');
    aboutLabel.className = 'settings-section__label';
    aboutLabel.textContent = 'About';
    aboutSection.appendChild(aboutLabel);

    const kv = document.createElement('div');
    kv.className = 'kv-list';
    kv.innerHTML = `
      <div class="kv-list__row">
        <div class="kv-list__key">Settings version</div>
        <div class="kv-list__val" data-settings-version></div>
      </div>
      <div class="kv-list__row">
        <div class="kv-list__key">App version</div>
        <div class="kv-list__val">${escapeHtml(appVersion || '—')}</div>
      </div>
      <div class="kv-list__row">
        <div class="kv-list__key">Data directory</div>
        <div class="kv-list__val">${escapeHtml(dataDir || '—')}</div>
      </div>
    `;
    shows.push(() => { kv.querySelector('[data-settings-version]').textContent = String(live.stored().version ?? '—'); });
    aboutSection.appendChild(kv);
    shell.appendChild(aboutSection);
  }

  build();
  showAll();
  container.innerHTML = '';
  container.appendChild(root);
}

// ---- inline helpers --------------------------------------------------------

let rowIds = 0;

function section(label, rows) {
  const sec = document.createElement('section');
  sec.className = 'settings-section';
  const lbl = document.createElement('div');
  lbl.className = 'settings-section__label';
  lbl.textContent = label;
  sec.appendChild(lbl);
  for (const r of rows) sec.appendChild(r);
  return sec;
}

function row({ title, help, control }) {
  const r = document.createElement('div');
  r.className = 'settings-row';

  const main = document.createElement('div');
  main.className = 'settings-row__main';
  const t = document.createElement('div');
  t.className = 'settings-row__title';
  t.textContent = title;
  // The control is named by this title for anyone using a screen reader: a
  // switch or a menu beside a line of text is otherwise an unnamed control.
  t.id = `settings-row-${(rowIds += 1)}`;
  main.appendChild(t);
  if (help) {
    const h = document.createElement('div');
    h.className = 'settings-row__help';
    h.textContent = help;
    main.appendChild(h);
  }
  r.appendChild(main);

  const ctl = document.createElement('div');
  ctl.className = 'settings-row__control';
  // Switches, menus and number boxes say nothing of themselves; a button with
  // words on it ("Check now") already has its name.
  const unnamed = '[role="switch"], select, input';
  const named = control.matches?.(unnamed) ? control : control.querySelector?.(unnamed);
  if (named && !named.hasAttribute('aria-label') && !named.hasAttribute('aria-labelledby')) {
    named.setAttribute('aria-labelledby', t.id);
  }
  ctl.appendChild(control);
  r.appendChild(ctl);

  return r;
}

/** A switch; `show(on)` sets how it stands, and a press asks for the other way. */
function toggle({ onChange }) {
  const btn = document.createElement('button');
  let on = false;
  btn.type = 'button';
  btn.className = 'toggle';
  btn.setAttribute('role', 'switch');
  btn.show = (now) => {
    on = now;
    btn.classList.toggle('is-on', on);
    btn.setAttribute('aria-checked', String(on));
  };
  btn.show(false);
  btn.addEventListener('click', () => onChange(!on));
  return btn;
}

function select({ value, options, onChange }) {
  const sel = document.createElement('select');
  sel.className = 'select';
  for (const opt of options) {
    const o = document.createElement('option');
    o.value = opt.value;
    o.textContent = opt.label;
    if (opt.value === value) o.selected = true;
    sel.appendChild(o);
  }
  sel.addEventListener('change', () => onChange(sel.value));
  return sel;
}

function escapeHtml(s) {
  return String(s ?? '')
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}
