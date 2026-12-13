// noFolders.js — what a page shows on a first launch, before there are any folders.
//
// Not an error: a fresh install has none until one is made. The page says so and
// offers the same New folder dialog as the sidebar's "+".

import { openFolderDialog } from './folderDialog.js';

// The start of what the app's backend says when there is no folder to show
// (NO_FOLDERS_YET in src/lib.rs).
const NO_FOLDERS_YET = 'There are no folders yet.';

export function isNoFolders(e) {
  return String(e?.message || e || '').startsWith(NO_FOLDERS_YET);
}

export function noFoldersPage(title) {
  const root = document.createElement('main');
  root.className = 'main';
  root.innerHTML = `
    <header class="main-header">
      <h1 class="main-header__title"></h1>
    </header>
    <div class="main-body">
      <div class="surface-empty">
        <p class="folder-welcome__title">There are no folders yet.</p>
        <p>Memories are kept in folders: one for a project, a team or an agent, or one for everything. Make one to begin.</p>
        <div class="folder-welcome__actions">
          <button type="button" class="btn btn--primary" data-action="new-folder">New folder</button>
        </div>
      </div>
    </div>
  `;
  root.querySelector('.main-header__title').textContent = title;
  root.querySelector('[data-action="new-folder"]').addEventListener('click', () => openFolderDialog());
  return root;
}
