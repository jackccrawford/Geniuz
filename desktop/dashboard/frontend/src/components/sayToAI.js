// sayToAI.js — a sentence to say to one's AI, in quotes, with a button that copies it; or,
// where no AI is connected, the way to connect one (talk.js has the words).

import * as api from '../api.js';
import { navigate } from '../store.js';
import { connectedApp, howToConnect, noneSeen, sentenceFor } from '../talk.js';

const isWindows = () => /Win/.test(navigator.platform);
const isMac = () => document.documentElement.classList.contains('os-mac');

const el = (tag, className, text) => {
  const e = document.createElement(tag);
  if (className) e.className = className;
  if (text != null) e.textContent = text;
  return e;
};

/** The sentence, and Copy. What is copied is what is between the quotes. */
export function quoted(sentence) {
  const line = el('p', 'say__line');
  const copy = el('button', 'say__copy', 'Copy');
  copy.type = 'button';
  copy.setAttribute('aria-label', 'Copy what to say');
  let back = 0;
  copy.addEventListener('click', async () => {
    try { await navigator.clipboard.writeText(sentence); } catch { return; /* it can be read and typed */ }
    copy.textContent = 'Copied';
    clearTimeout(back);
    back = setTimeout(() => { copy.textContent = 'Copy'; }, 1600);
  });
  line.append(el('q', 'say__words', sentence), copy);
  return line;
}

/** Which AI is connected, by what can be read; undefined where nothing could be. */
export async function whichAI() {
  const [servers, claude] = await Promise.all([api.serversRunning().catch(() => null), api.claudeDesktop().catch(() => null)]);
  return servers || claude ? connectedApp(servers, claude) : undefined;
}

/** `lead`: what comes before "In Claude, say:". Filled in once it is known which AI is there. */
export function sayToAI(folder, lead = '') {
  const box = el('div', 'say');
  const sentence = (app, before = '') => [el('p', 'say__lead', `${before}${before ? ' ' : ''}In ${app || 'your AI app'}, say:`), quoted(sentenceFor(folder))];
  const draw = (app) => {
    if (app === null) {
      const { says, maybe } = noneSeen(isWindows());
      const p = el('p', 'say__lead', `${says} `);
      const to = el('button', 'say__link', 'How to connect one');
      to.type = 'button';
      to.addEventListener('click', () => navigate('status'));
      p.append(to);
      box.replaceChildren(p, ...(maybe ? sentence() : []));
    } else box.replaceChildren(...sentence(app, lead));
  };
  let said;
  const look = () => whichAI().then((app) => { if (box.childElementCount && app === said) return; said = app; draw(app); });
  look();
  // Come back to from connecting one, as Status is.
  window.addEventListener('focus', function again() {
    if (box.isConnected) look(); else window.removeEventListener('focus', again);
  });
  return box;
}

/** For Status, where no AI is connected: how to connect each kind. */
export function connecting() {
  const list = el('div', 'say say--how');
  if (isWindows()) list.append(el('p', 'say__lead', 'Of the apps on Windows, Geniuz can see only Claude Desktop. Another may be connected already.'));
  for (const { with: name, how, say } of howToConnect(isMac())) {
    const p = el('p', 'say__lead');
    p.append(el('strong', '', `${name}:`), ` ${how}`);
    list.append(p);
    if (say) list.append(quoted(say));
  }
  return list;
}
