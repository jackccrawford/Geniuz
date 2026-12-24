// talk.js — that Geniuz is used by talking to one's AI: what to say to it, and how to
// connect one. A window full of folders and a Keep button looks like a notebook to fill in
// by hand, so this is said wherever someone is starting. No page in here (tests-js).

/**
 * The app to talk to, as a person calls it, or null where none is connected that can be
 * seen. An agent that runs the command itself leaves nothing to see.
 *
 * @param {{ apps?: { name: string | null }[] } | null} servers  as servers_running gives it
 * @param {{ claude_desktop_has_geniuz?: boolean } | null} claude  as claude_desktop gives it
 */
export function connectedApp(servers, claude) {
  const names = (servers?.apps || []).map((a) => a.name);
  if (claude?.claude_desktop_has_geniuz || names.includes('Claude Desktop')) return 'Claude';
  const named = names.find((n) => n === 'Claude Code') || names.find(Boolean);
  return named ? named.replace(/ app$/, '') : names.length ? 'your AI app' : null;
}

/** Something true of the folder, to say as it stands, and something that suits any other. */
const OF = {
  work: 'that we moved the launch to May, so there is time to test',
  home: 'that the boiler was serviced today',
};
export function sentenceFor(folder) {
  const known = OF[String(folder || '').trim().toLowerCase()];
  return known ? `Remember in ${folder} ${known}.` : `Ask me a few things about ${folder}, and remember the answers there.`;
}

/**
 * What is said where no AI is seen to be connected. On Windows the programs that run
 * Geniuz can't be listed, so there only Claude Desktop is known of, from its settings, and
 * another may well be connected: `maybe`, and there is still something to say to it.
 */
export function noneSeen(isWindows) {
  return isWindows
    ? { says: 'You use Geniuz by talking to your AI. Claude Desktop isn\u2019t connected yet. If you use another AI app, it may be: Geniuz can\u2019t see that on Windows.', maybe: true }
    : { says: 'You use Geniuz by talking to your AI, and none is connected yet that Geniuz can see.', maybe: false };
}

/** How to connect an AI, a line for each kind; `say` is a sentence for the AI itself. */
export function howToConnect(isMac) {
  return [
    { with: 'Claude Desktop', how: isMac ? 'The Geniuz menu bar app connects it. Restart Claude once afterwards.' : 'Run \u201cgeniuz mcp install\u201d in a terminal, then restart Claude.' },
    { with: 'Claude Code, or another AI with a terminal', how: 'Say to it:', say: 'Run geniuz skill, and do as it says.' },
    { with: 'Another app that speaks MCP', how: 'Add the command \u201cgeniuz mcp serve\u201d to it.' },
  ];
}
