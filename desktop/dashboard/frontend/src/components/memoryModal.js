// memoryModal.js — reading one memory: click a memory in the tree and it opens
// here. The stream or Find stays exactly
// where it was behind it; closing returns there. Read-only: moving through a
// thread is the tree's job. Its one way out is Reply, which opens Keep pointed
// at this memory.

import * as api from '../api.js';
import * as su from '../stream-ui.js';
import { getState } from '../store.js';
import { replyTo } from '../surfaces/remember.js';

let dialog = null;

function closeDialog() {
  if (dialog?.open) dialog.close();
}

function ensureDialog() {
  if (dialog) return dialog;
  dialog = document.createElement('dialog');
  dialog.className = 'memory-modal';
  dialog.setAttribute('aria-label', 'Memory');
  // A click on the backdrop lands on the dialog itself, outside its panel.
  dialog.addEventListener('click', (ev) => {
    if (ev.target === dialog) closeDialog();
    const link = ev.target.closest('.slink');
    if (link) {
      ev.preventDefault();
      api.openLink(link.dataset.href).catch((e) => console.error(e));
    }
  });
  document.body.appendChild(dialog);
  return dialog;
}

function panel(inner) {
  return `<div class="memory-modal__panel">
    <button type="button" class="memory-modal__close" aria-label="Close" title="Close (esc)">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round"><path d="M6 6l12 12"/><path d="M18 6L6 18"/></svg>
    </button>
    ${inner}
  </div>`;
}

export async function openMemory(uuid, { onClose, folder = null } = {}) {
  const d = ensureDialog();
  d.onclose = () => { if (onClose) onClose(); };
  const wire = () => d.querySelector('.memory-modal__close').addEventListener('click', closeDialog);
  d.innerHTML = panel('<p class="memory-modal__status">Loading…</p>');
  wire();
  if (!d.open) d.showModal();

  let m;
  try {
    m = await api.getMemoryDetail(uuid, folder);
  } catch (e) {
    d.innerHTML = panel(`<p class="memory-modal__status">Couldn't load this memory. ${su.esc(e?.message || e)}</p>`);
    wire();
    return;
  }
  if (!m) {
    d.innerHTML = panel(`<p class="memory-modal__status">No memory ${su.esc(String(uuid).slice(0, 8))} here.</p>`);
    wire();
    return;
  }

  const text = su.bodyAfterGist(m.content, m.gist);
  // The full address works from any folder, so that's what gets copied.
  const folderId = folder || (getState().folders?.folders || []).find((f) => f.current)?.uuid || '';
  const id = `${String(folderId).slice(0, 8)}:${String(m.uuid).slice(0, 8)}`.toUpperCase();
  d.innerHTML = panel(`
    <header class="memory-modal__head">
      ${su.node(!!m.parent_uuid && String(m.parent_uuid).toUpperCase() !== String(m.uuid).toUpperCase())}
      <div class="memory-modal__titles">
        <h2 class="memory-modal__gist">${su.esc(m.gist || '(no gist)')}</h2>
      </div>
    </header>
    ${m.newest_reply ? `<button type="button" class="memory-modal__answered">
      <span class="memory-modal__answered-says">${Number(m.replies) > 1 ? `${Number(m.replies)} replies, the newest` : 'A reply'} from ${su.esc(su.timeFull(m.newest_reply.created_at))}</span>
      <span class="memory-modal__answered-gist">${su.esc(m.newest_reply.gist || '(no gist)')}</span>
    </button>` : ''}
    ${m.last_further_on ? `<button type="button" class="memory-modal__answered memory-modal__further">
      <span class="memory-modal__answered-says">${Number(m.further_on) > 1 ? `${Number(m.further_on)} more further on in this thread, the last` : 'One more further on in this thread,'} from ${su.esc(su.timeFull(m.last_further_on.created_at))}</span>
      <span class="memory-modal__answered-gist">${su.esc(m.last_further_on.gist || '(no gist)')}</span>
    </button>` : ''}
    <div class="memory-modal__text">${text ? su.renderText(text) : ''}</div>
    ${(m.images || []).length ? `<div class="memory-modal__images">${m.images.map((i) => i.unavailable ? `
      <figure class="memory-modal__image memory-modal__image--withdrawn">
        <figcaption>An image that was here is unavailable.</figcaption>
      </figure>` : `
      <figure class="memory-modal__image">
        <img data-image="${su.esc(i.id)}" width="${Number(i.width) || 0}" height="${Number(i.height) || 0}" alt="An image kept with this memory">
        <figcaption>image ${su.esc(i.id)} · ${Number(i.width) || 0} × ${Number(i.height) || 0}${i.replaced_at ? ` · replaced ${su.esc(su.timeFull(i.replaced_at))}` : ''}</figcaption>
      </figure>`).join('')}</div>` : ''}
    <footer class="memory-modal__foot">
      <span>${su.esc(su.timeFull(m.created_at))}</span>
      <span class="memory-modal__actions">
        <button type="button" class="memory-modal__reply" title="Keep a new memory in this thread">Reply</button>
        <button type="button" class="memory-modal__id" title="Copy this memory's address">${su.esc(id)}</button>
      </span>
    </footer>
  `);
  wire();
  // Each image is fetched on its own, so the words show at once and one that
  // fails says so without hiding the rest.
  d.querySelectorAll('img[data-image]').forEach(async (img) => {
    try {
      img.src = await api.getImage(img.dataset.image, folder || folderId || null);
    } catch (e) {
      img.closest('figure').querySelector('figcaption').textContent = `image ${img.dataset.image} couldn't be shown. ${e?.message || e}`;
      img.remove();
    }
  });
  d.querySelector('.memory-modal__reply').addEventListener('click', () => {
    closeDialog();
    replyTo({ uuid: m.uuid, folder: folderId, gist: m.gist });
  });
  // A memory can't be changed, so what puts it right is a reply: named above its words.
  d.querySelector('.memory-modal__answered:not(.memory-modal__further)')?.addEventListener('click', () => openMemory(m.newest_reply.uuid, { onClose, folder }));
  d.querySelector('.memory-modal__further')?.addEventListener('click', () => openMemory(m.last_further_on.uuid, { onClose, folder }));
  const idBtn = d.querySelector('.memory-modal__id');
  idBtn.addEventListener('click', async () => {
    try {
      await navigator.clipboard.writeText(id);
      idBtn.textContent = 'Copied';
      setTimeout(() => { idBtn.textContent = id; }, 1200);
    } catch (e) {
      console.error(e);
    }
  });
  d.querySelector('.memory-modal__panel').scrollTop = 0;
}
