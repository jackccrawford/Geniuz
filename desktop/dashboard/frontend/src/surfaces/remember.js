// remember.js — author a new memory.
//
// Two-field form: Gist (single line) + Content (multi-line). Both are required: the gist is the headline every list and
// search shows, written by whoever keeps it. Submit calls `remember_memory` which
// wraps `db::keep()` — same write path as the CLI.
//
// Reply to: optional, the memory this one threads to. Empty
// starts a new thread, as before. Pick a memory by searching the chosen folder,
// by pasting an address, or with Reply on a memory's own window, which opens
// this page already pointed at it. A reply lives in the folder of the memory it
// answers, so changing the folder lets go of the choice.

import * as su from '../stream-ui.js';
import { byName } from '../folderOrder.js';
import { sayDone } from '../feedback.js';
import * as api from '../api.js';
import { dateTime } from '../format.js';
import { getState, navigate } from '../store.js';
import { noFoldersPage } from '../components/noFolders.js';

// A draft outlives leaving this page, and the reload that switching folder does.
// Nobody should lose what they typed to a click in the sidebar.
const DRAFT_KEY = 'geniuz.keepDraft';
function readDraft() {
  try { return JSON.parse(sessionStorage.getItem(DRAFT_KEY)) || {}; } catch { return {}; }
}
function writeDraft(draft) {
  try { sessionStorage.setItem(DRAFT_KEY, JSON.stringify(draft)); } catch { /* still works, without surviving */ }
}
function clearDraft() {
  try { sessionStorage.removeItem(DRAFT_KEY); } catch { /* nothing to clear */ }
}

const ADDRESS = /^([0-9a-f]{8}):([0-9a-f]{8})$/i;
const SHORT_ID = /^[0-9a-f]{8}$/i;

const address = (folder, uuid) => `${String(folder).slice(0, 8)}:${String(uuid).slice(0, 8)}`.toUpperCase();

// A gist exactly as written, nothing singled out, as everywhere in the app.
// It is written for the next reader, often an agent in thoughtform
// ("fix | auth_middleware | bug:token_refresh"), where every field carries
// weight. So it is shown whole, never parsed, sorted or filtered by.
function gistHtml(gist) {
  return gist ? su.esc(gist) : '(no gist)';
}

/**
 * Open Keep as a reply to this memory. Called from a memory's window. Whatever
 * is already typed stays; only what it answers changes.
 */
export function replyTo({ uuid, folder, gist }) {
  writeDraft({ ...readDraft(), folder, replyTo: { uuid, folder, gist }, asReply: true });
  // A reply goes where the memory is, whatever folder was asked for before it.
  askedFolder = null;
  // Keep may be the page underneath, which going to it doesn't draw again.
  takeReply?.({ uuid, folder, gist });
  navigate('remember');
}

// Lets go of the image previews of the form that was here before: a browser keeps
// each one until told otherwise, and a form left by going to another page never
// reaches Cancel or Keep.
let releasePreviews = null;
// Counts the times Keep is opened. A keep goes on after its page is left, and
// what it does to the draft afterwards must not undo a page opened since.
let mounts = 0;
// Keeps pressed and not yet settled, since the window last loaded. A draft marked
// as being prepared for keeping means something only while such a keep is alive:
// a reload ends the keep before anything was sent, and its words are a draft again.
let unsettled = 0;

// A folder Keep was asked to open on, from that folder's menu in the sidebar. The page
// takes it as it opens; if it is already open, it takes it at once.
let askedFolder = null;
let takeAsked = null;
let takeReply = null;
export function keepIn(uuid) {
  askedFolder = uuid;
  if (takeAsked) takeAsked();
}

/** Whether Keep holds what can't be put aside: images chosen, or a keep under way. */
export function holdsMore() {
  return unsettled > 0 || !!document.querySelector('.remember-image');
}

export async function mount(container) {
  if (releasePreviews) { releasePreviews(); releasePreviews = null; }
  const mine = ++mounts;
  // Known already, not waited for: waiting here let this form draw over a page the
  // person had since moved to.
  const autocorrect = api.autocorrectOn();
  const root = document.createElement('main');
  root.className = 'main';

  // Nowhere to keep anything yet: the way to make somewhere, not a form that fails on Save.
  if (getState().noFolders) {
    container.innerHTML = '';
    container.appendChild(noFoldersPage('Keep'));
    return;
  }
  const folders = getState().folders?.folders || [];
  const shown = folders.find((f) => f.current);
  const header = document.createElement('header');
  header.className = 'main-header';
  header.innerHTML = `
    <h1 class="main-header__title">Keep</h1>
    <p class="main-header__sub">Something to keep for later, for you or for an AI that reads this folder. The gist is the short line it will be found by; the content is the rest.</p>
  `;
  root.appendChild(header);

  const body = document.createElement('div');
  body.className = 'main-body';
  root.appendChild(body);

  const form = document.createElement('form');
  form.className = 'remember-form';
  // The form keeps its measure, not the box around it: that is what scrolls, at the window's edge.
  form.style.maxWidth = '656px';
  const folderField = folders.length > 1
    ? `<label class="remember-field">
      <span class="remember-field__label">Folder</span>
      <select class="remember-field__input remember-field__select" name="folder">
        ${[...folders].sort(byName).map((f) => `<option value="${su.esc(f.uuid)}"${f.current ? ' selected' : ''}>${su.esc(f.name)}</option>`).join('')}
      </select>
    </label>`
    : '';
  // autocorrect is off on Gist and Content unless Settings turns it on: what is
  // typed is what is kept. With it on, the Mac rewrites the last word on the click
  // meant for Keep and swallows that click, so Keep needed two (Jack, 10 Nov 2026).
  form.innerHTML = `
    ${folderField}
    <label class="remember-field">
      <span class="remember-field__label">Gist <span class="remember-field__hint gist-hint"></span></span>
      <input
        type="text"
        class="remember-field__input"
        name="gist"
        autocomplete="off"
        autocorrect="off"
        required
        placeholder="The roof quote came in at $18,400"
      />
    </label>
    <label class="remember-field">
      <span class="remember-field__label">Content</span>
      <textarea
        class="remember-field__textarea"
        name="content"
        autocorrect="off"
        rows="10"
        placeholder="What you learned, decided, or discovered."
      ></textarea>
    </label>
    <div class="remember-field reply-field">
      <label class="remember-field__label" for="reply-search">Reply to <span class="remember-field__hint">· optional. Leave empty to start a new thread</span></label>
      <div class="reply-chosen" role="button" tabindex="0" title="Reply to a different memory" hidden>
        <span class="reply-chosen__arrow" aria-hidden="true">↳</span>
        <span class="reply-chosen__gist"></span>
        <span class="reply-chosen__id"></span>
        <svg class="reply-chosen__caret" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 6.5 8 3.5l3 3"/><path d="M5 9.5l3 3 3-3"/></svg>
        <button type="button" class="reply-chosen__clear" aria-label="Don't reply to this memory" title="Start a new thread instead">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round"><path d="M6 6l12 12"/><path d="M18 6L6 18"/></svg>
        </button>
      </div>
      <div class="reply-search">
        <input
          type="text"
          id="reply-search"
          class="remember-field__input"
          autocomplete="off"
          spellcheck="false"
          role="combobox"
          aria-expanded="false"
          aria-controls="reply-results"
          placeholder="Search this folder, or paste an address"
        />
        <svg class="reply-search__caret" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 6.5 8 3.5l3 3"/><path d="M5 9.5l3 3 3-3"/></svg>
        <div class="reply-results" id="reply-results" role="listbox" tabindex="-1" hidden></div>
      </div>
    </div>
    <div class="remember-field remember-images">
      <span class="remember-field__label">Images <span class="remember-field__hint">· optional, up to 5 images. Paste a screenshot, drop one here, or <button type="button" class="remember-images__pick">choose a file</button></span></span>
      <input type="file" class="remember-images__file" accept="image/*" multiple hidden />
      <ul class="remember-images__list" aria-label="Images to keep with this memory"></ul>
      <p class="remember-images__msg" role="status" aria-live="polite" hidden></p>
      <p class="remember-images__note" hidden>Kept with the memory, at screen size. Say in the words what an image shows: that's how it's found later. An image stays, so look at what else is in it first.</p>
    </div>
    <div class="remember-actions">
      <p class="remember-actions__stays">Once kept, a memory can't be changed or removed. You can always reply to it.</p>
      <button type="button" class="remember-actions__cancel" data-action="cancel">Cancel</button>
      <button type="submit" class="remember-actions__submit" disabled>Keep</button>
    </div>
    <div class="remember-status" aria-live="polite"></div>
  `;
  body.appendChild(form);

  container.innerHTML = '';
  container.appendChild(root);

  const gistInput = form.querySelector('input[name="gist"]');
  const contentInput = form.querySelector('textarea[name="content"]');
  const submitBtn = form.querySelector('button[type="submit"]');
  const cancelBtn = form.querySelector('button[data-action="cancel"]');
  const status = form.querySelector('.remember-status');
  const folderSelect = form.querySelector('select[name="folder"]');
  const replySearch = form.querySelector('#reply-search');
  const replyBox = form.querySelector('.reply-search');
  const replyResults = form.querySelector('.reply-results');
  const replyChosen = form.querySelector('.reply-chosen');

  // The title says where, since what is kept stays there. Called wherever the folder changes.
  const sayWhere = () => {
    const into = folders.find((f) => f.uuid === chosenFolder());
    header.querySelector('.main-header__title').textContent = into ? `Keep in ${into.name}` : 'Keep';
    // In a folder with nothing in it there is nothing to reply to.
    form.querySelector('.reply-field').hidden = into?.memories === 0 && !reply;
  };

  // What a reply answers is read before it is written; a new memory starts with its words.
  let asReply = false; // opened with Reply, not a memory picked from the list here
  const placeReply = (first) => {
    asReply = first;
    const field = form.querySelector('.reply-field');
    if (first) gistInput.closest('.remember-field').before(field);
    else form.querySelector('.remember-images').before(field);
  };

  const chosenFolder = () => folderSelect?.value || shown?.uuid || null;

  // True from the press of Keep until the keep is done or has failed.
  let keeping = false;
  // What the saved draft says of these words while a keep has them: 'preparing'
  // from the press until they are handed over to be kept, then 'sent'; false when
  // no keep has them. A window reloaded after 'sent' doesn't offer them as never
  // kept; one reloaded before it does, because nothing was sent.
  let sending = false;
  // True for a draft a keep had when this page opened: it may be kept already, or
  // is about to be, so Keep waits until the words are changed.
  let held = false;
  // Keep needs both a gist and content (spaces alone don't count), and waits
  // while a keep is under way: a second press would keep a second memory.
  const updateSubmitState = () => {
    submitBtn.disabled = keeping || held || !contentInput.value.trim() || !gistInput.value.trim();
  };
  const edited = () => {
    // New words are not the ones that were kept.
    if (held || status.querySelector('.done-dot')) { held = false; status.textContent = ''; }
    updateSubmitState();
  };
  contentInput.addEventListener('input', edited);

  // Autocorrect is off in the markup; a person can turn it on in Settings. The
  // setting is the one read when the window opened or Settings was last saved.
  if (autocorrect) [gistInput, contentInput].forEach((el) => el.setAttribute('autocorrect', 'on'));

  // ---- Images ------------------------------------------------------------
  // Each is shown before anything is kept, with a way to take it off: an image
  // is hard to take back afterwards.
  const MAX_IMAGES = 5; // as pictures::MAX_PER_MEMORY
  const picked = []; // { file, url }
  const imageList = form.querySelector('.remember-images__list');
  const imageNote = form.querySelector('.remember-images__note');
  const imageFile = form.querySelector('.remember-images__file');
  const imagePick = form.querySelector('.remember-images__pick');
  const imageMsg = form.querySelector('.remember-images__msg');
  const drawImages = () => {
    imageList.innerHTML = picked.map((p, i) => `
      <li class="remember-image">
        <img src="${p.url}" alt="Image ${i + 1} to keep">
        <button type="button" class="remember-image__remove" data-remove="${i}" aria-label="Don't keep image ${i + 1}" title="Don't keep this image">
          <svg viewBox="0 0 12 12" width="10" height="10" aria-hidden="true"><path d="M2.5 2.5l7 7m0-7l-7 7" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/></svg>
        </button>
      </li>`).join('');
    imageNote.hidden = !picked.length;
    // At the limit there is nothing more to choose.
    const full = picked.length >= MAX_IMAGES;
    imagePick.disabled = full;
    imagePick.title = full ? `A memory carries at most ${MAX_IMAGES} images` : '';
  };
  const sayImages = (text) => {
    imageMsg.textContent = text || '';
    imageMsg.hidden = !text;
  };
  // Takes what it can and says, beside the images, why anything was left out.
  // Returns whether there were files at all, so a paste of plain words is left alone.
  const addImages = (files) => {
    const all = [...files];
    if (!all.length) return false;
    const images = all.filter((f) => f.type.startsWith('image/'));
    const others = all.length - images.length;
    let over = 0;
    for (const file of images) {
      if (picked.length >= MAX_IMAGES) { over += 1; continue; }
      picked.push({ file, url: URL.createObjectURL(file) });
    }
    const said = [];
    if (others) said.push(others === 1 ? "That isn't an image, so it wasn't added. Only images can be kept with a memory." : `${others} of those aren't images, so they weren't added. Only images can be kept with a memory.`);
    if (over) said.push(`A memory carries at most ${MAX_IMAGES} images, so ${over === 1 ? "one wasn't" : `${over} weren't`} added. Keep the rest in a reply.`);
    sayImages(said.join(' '));
    drawImages();
    return true;
  };
  const clearImages = () => {
    picked.forEach((p) => URL.revokeObjectURL(p.url));
    picked.length = 0;
    sayImages('');
    drawImages();
  };
  releasePreviews = () => picked.forEach((p) => URL.revokeObjectURL(p.url));
  const asDataUrl = (file) => new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(r.result);
    r.onerror = () => reject(new Error(`Couldn't read ${file.name || 'that image'}`));
    r.readAsDataURL(file);
  });
  imageList.addEventListener('click', (e) => {
    const b = e.target.closest('[data-remove]');
    if (!b) return;
    const [gone] = picked.splice(Number(b.dataset.remove), 1);
    if (gone) URL.revokeObjectURL(gone.url);
    sayImages('');
    drawImages();
  });
  imagePick.addEventListener('click', () => imageFile.click());
  imageFile.addEventListener('change', () => { addImages(imageFile.files); imageFile.value = ''; });
  // Pasting words works as it always did: this only takes a clipboard that holds an image.
  form.addEventListener('paste', (e) => {
    if (addImages(e.clipboardData?.files || [])) e.preventDefault();
  });
  form.addEventListener('dragover', (e) => {
    if ([...(e.dataTransfer?.types || [])].includes('Files')) { e.preventDefault(); form.classList.add('is-dropping'); }
  });
  form.addEventListener('dragleave', () => form.classList.remove('is-dropping'));
  form.addEventListener('drop', (e) => {
    form.classList.remove('is-dropping');
    // Files are ours, taken or not: one the form doesn't take must not reach the
    // web view. Dragged text is left alone, so it still lands in a field.
    if (![...(e.dataTransfer?.types || [])].includes('Files')) return;
    e.preventDefault();
    addImages(e.dataTransfer?.files || []);
  });
  gistInput.addEventListener('input', edited);

  // ---- Reply to ----------------------------------------------------------

  let reply = null; // { uuid, folder, gist } or null
  let picks = [];   // the memories the results list offers
  let active = -1;  // which of them the arrow keys are on
  let searchToken = 0;
  let searchTimer = null;

  const closeResults = () => {
    replyResults.hidden = true;
    replyResults.innerHTML = '';
    replySearch.setAttribute('aria-expanded', 'false');
    picks = [];
    active = -1;
  };

  const showResults = (items, note = '', heading = '') => {
    picks = items;
    active = items.length ? 0 : -1;
    const head = heading && items.length ? `<p class="reply-results__heading">${su.esc(heading)}</p>` : '';
    replyResults.innerHTML = items.length
      ? head + items.map((m, i) => `
        <button type="button" class="reply-result${i === active ? ' is-active' : ''}" role="option" data-i="${i}" tabindex="-1">
          <span class="reply-result__gist">${gistHtml(m.gist)}</span>
          ${m.excerpt ? `<span class="reply-result__excerpt">${su.esc(m.excerpt)}</span>` : ''}
          <span class="reply-result__meta">${su.esc(dateTime(m.created_at))} · ${su.esc(address(m.folder, m.uuid))}</span>
        </button>`).join('')
      : `<p class="reply-results__note">${su.esc(note || 'Nothing here matches.')}</p>`;
    replyResults.hidden = false;
    replyResults.scrollIntoView({ block: 'nearest' });
    replySearch.setAttribute('aria-expanded', 'true');
  };

  const markActive = () => {
    replyResults.querySelectorAll('.reply-result').forEach((el, i) => el.classList.toggle('is-active', i === active));
    replyResults.querySelector('.reply-result.is-active')?.scrollIntoView({ block: 'nearest' });
  };

  // The gist is the short line a memory is found by (the glossary's words), whoever
  // looks for it: said that way, with an example anyone might keep. A reply's gist is
  // its answer in a line.
  const gistHint = form.querySelector('.gist-hint');
  const setGistHint = () => {
    gistHint.textContent = reply
      ? '· your answer in a line'
      : '· one line that says it by itself. Lists and searches show this line, for you and for your AI';
  };

  const setReply = (m) => {
    reply = m ? { uuid: m.uuid, folder: m.folder, gist: m.gist || '' } : null;
    replyChosen.hidden = !reply;
    replyBox.hidden = !!reply;
    setGistHint();
    if (!reply && asReply) placeReply(false);
    if (reply) {
      form.querySelector('.reply-field').hidden = false;
      replyChosen.querySelector('.reply-chosen__gist').innerHTML = gistHtml(reply.gist);
      replyChosen.querySelector('.reply-chosen__gist').title = reply.gist || '';
      replyChosen.querySelector('.reply-chosen__id').textContent = address(reply.folder, reply.uuid);
    }
    replySearch.value = '';
    closeResults();
  };

  const pick = (i) => {
    const m = picks[i];
    if (!m) return;
    setReply(m);
    // A pasted address can name a memory in another folder. The reply is kept
    // there, so the folder follows it, as Reply on a memory's window does.
    if (folderSelect && m.folder !== folderSelect.value && folders.some((f) => f.uuid === m.folder)) {
      folderSelect.value = m.folder;
      sayWhere();
      const name = folders.find((f) => f.uuid === m.folder)?.name || 'its folder';
      status.textContent = `A reply is kept in the folder of the memory it answers, so this one will be kept in ${name}.`;
    }
    saveDraft();
    // Never to Keep itself: a second Enter would keep it, and that can't be taken back.
    (gistInput.value.trim() ? contentInput : gistInput).focus();
  };

  // What the box offers: an address or ID opens that memory; words search the
  // chosen folder by meaning; nothing at all lists the newest in this folder.
  const search = async () => {
    const q = replySearch.value.trim();
    const folder = chosenFolder();
    const token = ++searchToken;
    let items = [];
    let note = '';
    let heading = '';
    try {
      const addr = q.match(ADDRESS);
      if (addr) {
        const target = await api.resolveAddress(q);
        if (!target) note = `No memory at ${q.toUpperCase()}.`;
        else if (!folders.some((f) => f.uuid === target.folder)) note = 'That memory is in a folder that isn\'t in the list.';
        else {
          const m = await api.getMemoryDetail(target.uuid, target.folder);
          if (m) items = [{ ...m, folder: target.folder }];
        }
      } else if (SHORT_ID.test(q)) {
        const m = await api.getMemoryDetail(q, folder);
        if (m) items = [{ ...m, folder }];
        else note = `No memory ${q.toUpperCase()} in this folder.`;
      } else if (q) {
        // Both ways at once, as Find does: exact first, for names and numbers
        // ("Dana", "2024"); then by meaning, for what you can't quite name.
        const scope = folder ? [folder] : null;
        const [exact, meaning] = await Promise.all([
          api.find(q, 'exact', null, 30, scope).catch(() => null),
          api.find(q, 'meaning', null, 8, scope),
        ]);
        // Both read the whole memory, not just the gist, so each row shows the
        // words it was found by: the matching line, or how the memory begins.
        const matched = new Map(); // memory → every line that matched, in order
        for (const l of exact?.lines || []) {
          if (!matched.has(l.uuid)) matched.set(l.uuid, []);
          matched.get(l.uuid).push(l.line);
        }
        const exactIds = [...matched.keys()].slice(0, 4);
        const seen = new Set(exactIds);
        const meaningIds = (meaning.memories || []).map((m) => m.uuid).filter((id) => !seen.has(id));
        const ids = [...exactIds, ...meaningIds].slice(0, 8);
        const details = await Promise.all(ids.map((id) => api.getMemoryDetail(id, folder).catch(() => null)));
        items = details.filter(Boolean).map((m) => {
          const body = su.bodyAfterGist(m.content, m.gist) || '';
          // A matching line from the body says more than the gist row above it.
          const hit = (matched.get(m.uuid) || []).find((line) => line.trim() !== (m.gist || '').trim());
          const excerpt = (hit || body).replace(/\s+/g, ' ').trim();
          return { ...m, folder, excerpt };
        });
      } else if (folder && folder === shown?.uuid) {
        items = (await api.getRecentMemories(6, 0, false, folder)).map((m) => ({ ...m, folder }));
        note = 'Nothing kept here yet.';
        const total = folders.find((f) => f.uuid === folder)?.memories || 0;
        if (total > items.length) heading = `Newest of ${total.toLocaleString()} · type to search them all`;
      } else {
        closeResults();
        return;
      }
    } catch (e) {
      note = `Couldn't search: ${e?.message || e}`;
    }
    if (token !== searchToken) return; // a newer search is on its way
    if (!replyBox.contains(document.activeElement)) return; // gone on to something else
    showResults(items, note, heading);
  };

  replySearch.addEventListener('input', () => {
    clearTimeout(searchTimer);
    searchTimer = setTimeout(search, 220);
  });
  // The list opens when it is asked for, by a click or an arrow. Not by the Tab key passing
  // through: it would lie over the images and Keep.
  const offer = () => { if (replyResults.hidden) search(); };
  replySearch.addEventListener('click', offer);

  // A chosen reply is a pulldown too: click it to pick a different memory.
  // Until a new one is picked, the old choice stands, and Esc or clicking
  // away brings it back. Only the × starts a new thread.
  const keepChoice = () => {
    replySearch.value = '';
    closeResults();
    setReply(reply);
  };
  const changeChoice = () => {
    replyChosen.hidden = true;
    replyBox.hidden = false;
    replySearch.focus();
    offer();
  };
  replyChosen.addEventListener('click', (e) => {
    if (!e.target.closest('.reply-chosen__clear')) changeChoice();
  });
  replyChosen.addEventListener('keydown', (e) => {
    if ((e.key === 'Enter' || e.key === ' ' || e.key === 'ArrowDown') && e.target === replyChosen) {
      e.preventDefault();
      changeChoice();
    }
  });

  replySearch.addEventListener('blur', () => {
    // Let a click on a result land before the list goes.
    setTimeout(() => {
      if (replyBox.contains(document.activeElement)) return;
      if (reply) keepChoice();
      else closeResults();
    }, 150);
  });
  replySearch.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && reply) {
      e.preventDefault();
      keepChoice();
      replyChosen.focus();
      return;
    }
    if (replyResults.hidden) { if (e.key === 'ArrowDown') { e.preventDefault(); offer(); } return; }
    if (e.key === 'ArrowDown' && picks.length) { e.preventDefault(); active = (active + 1) % picks.length; markActive(); }
    else if (e.key === 'ArrowUp' && picks.length) { e.preventDefault(); active = (active - 1 + picks.length) % picks.length; markActive(); }
    else if (e.key === 'Enter' && !(e.metaKey || e.ctrlKey)) {
      // Enter here picks a memory; it doesn't send the form.
      e.preventDefault();
      if (active >= 0) pick(active);
    } else if (e.key === 'Escape') { e.preventDefault(); closeResults(); }
  });
  replyResults.addEventListener('mousedown', (e) => e.preventDefault()); // keep focus in the box
  // One highlighted row: the mouse moves it just as the arrow keys do.
  replyResults.addEventListener('mousemove', (e) => {
    const btn = e.target.closest('.reply-result');
    if (btn && Number(btn.dataset.i) !== active) { active = Number(btn.dataset.i); markActive(); }
  });
  replyResults.addEventListener('click', (e) => {
    const btn = e.target.closest('.reply-result');
    if (btn) pick(Number(btn.dataset.i));
  });
  replyChosen.querySelector('.reply-chosen__clear').addEventListener('click', () => {
    setReply(null);
    saveDraft();
    replySearch.focus();
  });

  // ---- Draft -------------------------------------------------------------

  const draft = readDraft();
  gistInput.value = draft.gist || '';
  contentInput.value = draft.content || '';
  // A choice made for this draft stands, if that folder is still there.
  // With nothing written there is no draft to choose for, and Keep opens on the folder
  // the window shows.
  const written = !!((draft.gist || '').trim() || (draft.content || '').trim() || draft.replyTo);
  if (written && folderSelect && folders.some((f) => f.uuid === draft.folder)) folderSelect.value = draft.folder;
  sayWhere();
  // Unless a folder was just chosen for it from that folder's own menu: the words of
  // the draft stay, and the folder they go to is the one asked for.
  takeAsked = () => {
    // A page no longer on screen leaves what was asked to the one drawn next. While a keep
    // has these words, the folder it was pressed for stands, and what was asked waits.
    if (!form.isConnected || keeping) return;
    const to = askedFolder;
    askedFolder = null;
    if (!to || !folderSelect || !folders.some((f) => f.uuid === to)) return;
    if (folderSelect.value !== to) {
      folderSelect.value = to;
      folderSelect.dispatchEvent(new Event('change'));
    }
    // Asked for, even where the form already showed it: the draft goes there, whatever
    // folder the window shows when Keep is next opened.
    writeDraft({ ...readDraft(), folder: to });
  };
  setGistHint();
  if (draft.replyTo && draft.replyTo.folder === chosenFolder()) { setReply(draft.replyTo); if (draft.asReply) placeReply(true); }
  // These words had been handed over to be kept when the page was left or the
  // window reloaded (a folder switch, a pin): the keep goes on without the page, so
  // it has most likely happened. Or a keep still alive in this window is preparing
  // them, and will send them. A draft marked as being prepared with no keep alive
  // is from before a reload, which ended that keep with nothing sent: it is offered
  // as the draft it is.
  if (draft.sending === 'preparing' ? unsettled > 0 : draft.sending) {
    held = true;
    status.textContent = 'These words were being kept when this page was left or the window reloaded, so they may be kept already. Look in the folder before keeping them again. Keep is available again once the words are changed.';
  }
  updateSubmitState();

  function saveDraft() {
    // A page that is held saves the words with the mark they carry now, which the
    // keep that has them goes on bringing up to date: still being prepared (so that
    // a reload before they are sent leaves a draft), or sent. Once that keep is done
    // the mark is gone, and the words are saved as sent: they must not read as never kept.
    const mark = sending || (held ? (readDraft().sending || 'sent') : false);
    writeDraft({ gist: gistInput.value, content: contentInput.value, folder: folderSelect?.value, replyTo: reply, ...(asReply ? { asReply } : {}), ...(mark ? { sending: mark } : {}) });
  }
  gistInput.addEventListener('input', saveDraft);
  contentInput.addEventListener('input', saveDraft);
  folderSelect?.addEventListener('change', () => {
    sayWhere();
    if (reply && reply.folder !== folderSelect.value) {
      setReply(null);
      const why = 'A reply stays in the folder of the memory it answers, so this one will start a new thread.';
      // Why Keep is waiting is still said, or its button is off with no reason in sight.
      status.textContent = held ? `${status.textContent} ${why}` : why;
    }
    saveDraft();
  });
  // Now that a change of folder is listened for, and a draft a keep has is marked so.
  takeAsked();
  // A reply asked for from a memory opened over this page. Not while a keep has the words.
  takeReply = (to) => {
    if (!form.isConnected || keeping) return;
    if (folderSelect && folders.some((f) => f.uuid === to.folder)) folderSelect.value = to.folder;
    sayWhere();
    setReply(to);
    placeReply(true);
    saveDraft();
    setTimeout(() => contentInput.focus(), 0);
  };

  // Focus where the writing starts: the gist, or the words of a reply.
  setTimeout(() => (reply ? contentInput : gistInput).focus(), 0);

  cancelBtn.addEventListener('click', () => {
    clearImages(); // lets go of the previews, which a browser otherwise holds until the window closes
    clearDraft();
    navigate('recent');
  });

  // ---- Keep --------------------------------------------------------------

  form.addEventListener('submit', async (e) => {
    e.preventDefault();
    const gist = gistInput.value.trim();
    const content = contentInput.value.trim();
    if (keeping || !content || !gist) return;
    keeping = true;
    document.dispatchEvent(new CustomEvent('geniuz:keeping'));
    // Marked before the first wait below: the page can be left during any of them
    // (preparing images takes a while), and a Keep opened then must not offer these
    // words as never kept. A keep that fails takes the mark off again.
    sending = 'preparing';
    unsettled += 1;
    saveDraft();
    // The saved draft, if it is still the words this keep took and still marked as a
    // keep's: nobody has opened Keep and changed them since.
    const stillThese = () => {
      const saved = readDraft();
      return saved.sending && (saved.gist || '').trim() === gist && (saved.content || '').trim() === content ? saved : null;
    };
    submitBtn.disabled = true;
    // The words are held as sent until the keep is done: an edit made now would
    // be in neither the memory kept nor the form afterwards.
    gistInput.readOnly = true;
    contentInput.readOnly = true;
    // Cancel waits too: pressed mid-keep, it would clear the form and leave, and the
    // memory would be kept all the same.
    cancelBtn.disabled = true;
    submitBtn.textContent = 'Keeping…';
    status.textContent = picked.length ? 'Keeping, and preparing the images…' : 'Keeping…';
    // Let the window draw the pressed button before the work starts.
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
    const idle = () => {
      keeping = false;
      gistInput.readOnly = false;
      contentInput.readOnly = false;
      submitBtn.textContent = 'Keep';
      cancelBtn.disabled = false;
      takeAsked(); // a folder asked for meanwhile
    };
    try {
      const chosen = chosenFolder();
      // A reply never quietly becomes a new thread somewhere else.
      if (reply && reply.folder !== chosen) {
        throw new Error('the memory this replies to is in another folder, and a reply is kept in the folder of the memory it answers. Choose that folder, or start a new thread.');
      }
      const parent = reply && reply.folder === chosen ? reply.uuid : null;
      // Exactly these are sent, and exactly these are taken off afterwards: one
      // added while this was keeping stays in the form for the next memory.
      const sent = picked.slice();
      const images = await Promise.all(sent.map((p) => asDataUrl(p.file)));
      // Handed over from here on: the keep goes on even if the window reloads. If
      // Keep has been opened again since, that page's draft is its own, and is
      // marked only if it is still these words.
      sending = 'sent';
      if (mine === mounts) {
        saveDraft();
      } else {
        const saved = stillThese();
        if (saved) writeDraft({ ...saved, sending: 'sent' });
      }
      const shortUuid = await api.rememberMemory(gist || null, content, chosen, parent, images);
      sending = false;
      unsettled -= 1;
      if (mine !== mounts) {
        // Keep has been opened again since, and that page's fields and draft are its
        // own: words typed there are not these. The saved draft is done with only if
        // it is still the words this keep sent, still marked. Nothing on screen is
        // this page's to change, and the person is not sent anywhere.
        if (stillThese()) clearDraft();
        return;
      }
      for (const p of sent) {
        const at = picked.indexOf(p);
        if (at >= 0) picked.splice(at, 1);
        URL.revokeObjectURL(p.url);
      }
      sayImages('');
      drawImages();
      const answered = parent ? `, a reply to ${String(parent).slice(0, 8).toUpperCase()}` : '';
      clearDraft();
      // The folder on screen now: another can have been shown since this page opened.
      const onScreen = (getState().folders?.folders || []).find((f) => f.current)?.uuid || shown?.uuid;
      if ((chosen && chosen !== onScreen) || askedFolder) {
        // It went elsewhere, so the list here won't show it; or Keep was asked for again,
        // for another folder, while this was being kept. Say so, and stay.
        const name = folders.find((f) => f.uuid === chosen)?.name || 'that folder';
        sayDone(status, `Kept in ${name} · ${shortUuid}${answered}`);
        gistInput.value = '';
        contentInput.value = '';
        if (folderSelect) folderSelect.value = onScreen;
        sayWhere();
        setReply(null);
        idle();
        updateSubmitState();
        gistInput.focus();
        return;
      }
      sayDone(status, `Kept · ${shortUuid}${answered}`);
      // Navigate to Recent and select the new memory
      // Only if the person is still here: they may have gone to another page meanwhile.
      setTimeout(() => { if (getState().currentSurface === 'remember') navigate('recent'); }, 300);
    } catch (err) {
      status.textContent = `Couldn't keep it: ${err?.message || err}`;
      // Not kept, so the draft is an ordinary one again. If Keep has been opened
      // since, its draft is its own: the mark comes off only if it is still these words.
      if (sending) {
        sending = false;
        unsettled -= 1;
        if (mine === mounts) {
          saveDraft();
        } else {
          const saved = stillThese();
          if (saved) {
            delete saved.sending;
            writeDraft(saved);
          }
        }
      }
      idle();
      submitBtn.disabled = false;
    }
  });

  // Cmd-Enter / Ctrl-Enter submits from any field
  const submitOnHotkey = (e) => {
    if ((e.metaKey || e.ctrlKey) && e.key === 'Enter') {
      e.preventDefault();
      if (!submitBtn.disabled) form.requestSubmit();
    }
  };
  folderSelect?.addEventListener('keydown', submitOnHotkey);
  replySearch.addEventListener('keydown', submitOnHotkey);
  gistInput.addEventListener('keydown', submitOnHotkey);
  contentInput.addEventListener('keydown', submitOnHotkey);
}
