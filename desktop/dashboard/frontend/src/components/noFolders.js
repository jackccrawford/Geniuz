// noFolders.js — what a page shows on a first launch, before there are any folders.
//
// Not an error: a fresh install has none until one is made. The page says so and
// offers the same New folder dialog as the sidebar's "+".

import { openFolderDialog } from './folderDialog.js';
import { sayToAI } from './sayToAI.js';
import { getState, navigate } from '../store.js';

// The start of what the app's backend says when there is no folder to show
// (NO_FOLDERS_YET in src/lib.rs).
const NO_FOLDERS_YET = 'There are no folders yet.';

export function isNoFolders(e) {
  return String(e?.message || e || '').startsWith(NO_FOLDERS_YET);
}

// Somewhere to begin. The description is what an AI reads to know what belongs in a folder,
// so each has one that says it; all of it can be changed before the folder is made.
const BEGINNINGS = [
  { emoji: '💼', name: 'Work', says: 'Decisions and why, who people are, what to pick up next.',
    description: 'My work: decisions and why they were made, who people are, how I like things done, and what to pick up next.' },
  { emoji: '🏡', name: 'Home', says: 'The house, the family, plans and appointments.',
    description: 'Home and family: the house, plans and appointments, who does what, and what we decided.' },
  { emoji: '🧩', name: 'A project', says: 'One thing, from start to finish.', ask: true,
    description: 'This project: what it is for, what has been decided and why, where it stands, and what comes next.' },
];

/** What there is when no folder can be shown: null for nothing at all, a first start. */
export function hiddenFolders(list) {
  if (!list) return { says: ['The list of folders couldn\u2019t be read just now. Nothing has been changed.'], archived: false };
  const { archived = [], unavailable = 0, blocked = 0, unusable = 0 } = list;
  const n = (k, one, many) => (k === 1 ? one : many.replace('#', k));
  const says = [
    archived.length && n(archived.length, 'Your folder is archived. It is as it was, and can be put back.', '# folders are archived. They are as they were, and can be put back.'),
    unavailable && n(unavailable, 'A folder is out of reach just now, on a drive that isn\u2019t connected, perhaps. It shows again once it can be reached.', '# folders are out of reach just now, on a drive that isn\u2019t connected, perhaps. They show again once they can be reached.'),
    unusable && n(unusable, 'A folder is here and can\u2019t be opened. \u201cgeniuz folder list\u201d in a terminal says why.', '# folders are here and can\u2019t be opened. \u201cgeniuz folder list\u201d in a terminal says why.'),
    blocked && n(blocked, 'A folder isn\u2019t shown because it is one of two copies.', '# folders aren\u2019t shown because they are copies of one another.'),
  ].filter(Boolean);
  return says.length ? { says, archived: archived.length > 0 } : null;
}

/** For someone whose folders are only put away or out of reach. */
function hiddenPage(title, { says, archived }) {
  const root = document.createElement('main');
  root.className = 'main';
  root.innerHTML = `
    <header class="main-header"><h1 class="main-header__title"></h1></header>
    <div class="main-body"><div class="surface-empty">
      <p class="folder-welcome__title">No folder to show just now.</p>
      <div class="folder-welcome__actions">
        ${archived ? '<button type="button" class="btn btn--primary" data-action="archived">Show archived folders</button>' : ''}
        <button type="button" class="btn${archived ? '' : ' btn--primary'}" data-action="new-folder">New folder</button>
      </div>
    </div></div>
  `;
  root.querySelector('.main-header__title').textContent = title;
  const actions = root.querySelector('.folder-welcome__actions');
  for (const line of says) {
    const p = document.createElement('p');
    p.textContent = line;
    actions.before(p);
  }
  root.querySelector('[data-action="archived"]')?.addEventListener('click', () => navigate('archived'));
  root.querySelector('[data-action="new-folder"]').addEventListener('click', () => openFolderDialog());
  return root;
}

/** The first thing Geniuz says to someone new. */
export function welcomePage() {
  const hidden = hiddenFolders(getState().folders);
  if (hidden) return hiddenPage('Your memory', hidden);
  const root = document.createElement('main');
  root.className = 'main';
  root.innerHTML = `
    <div class="main-body">
      <div class="welcome">
        <h1 class="welcome__title">Welcome to Geniuz</h1>
        <p class="welcome__lead">When a conversation with your AI ends, most of it is forgotten. Geniuz keeps what matters, so the next one can pick up where you left off. Your memories are stored on this computer.</p>
        <h2 class="welcome__ask">What would you like it to remember first?</h2>
        <div class="welcome__choices"></div>
        <p class="welcome__other">Or <button type="button" class="welcome__own">make a folder of your own</button>. You can have as many as you like, and change them later.</p>
        <h2 class="welcome__ask">Then talk to your AI</h2>
      </div>
    </div>
  `;
  const choices = root.querySelector('.welcome__choices');
  for (const { emoji, name, says, description, ask } of BEGINNINGS) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'welcome__choice';
    b.innerHTML = '<span class="welcome__face" aria-hidden="true"></span><span class="welcome__name"></span><span class="welcome__says"></span>';
    b.querySelector('.welcome__face').textContent = emoji;
    b.querySelector('.welcome__name').textContent = name;
    b.querySelector('.welcome__says').textContent = says;
    // A project has a name of its own, for the person to give.
    b.addEventListener('click', () => openFolderDialog(null, { name: ask ? '' : name, description }));
    choices.appendChild(b);
  }
  root.querySelector('.welcome').append(sayToAI('Work', 'That is how Geniuz is used: it remembers what you ask it to, and what matters as you go.'));
  root.querySelector('.welcome__own').addEventListener('click', () => openFolderDialog());
  return root;
}

export function noFoldersPage(title) {
  const hidden = hiddenFolders(getState().folders);
  if (hidden) return hiddenPage(title, hidden);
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
