// api.js — typed wrappers around Tauri invoke calls.
// Every Tauri command the dashboard uses lives here as a named function.
// One file = one map between the JS frontend and the Rust commands in
// desktop/dashboard/src/lib.rs.

function invoke(cmd, args) {
  if (!window.__TAURI__) {
    return Promise.reject(new Error(`[api] Tauri not available; tried to call ${cmd}`));
  }
  return window.__TAURI__.core.invoke(cmd, args);
}

export const isTauri = () => !!window.__TAURI__;

export function getAppVersion() {
  return invoke('get_app_version');
}

/** { checked_at, newer: { version, url } | null } from the menu-bar app's last check, or null if it never checked. */
export function getUpdate() {
  return invoke('get_update');
}

export function bindCurrentFolder() {
  return invoke('bind_current_folder');
}

export function listFolders() {
  return invoke('list_folders');
}

/** Show this folder in this window, and change nothing else: looking
 *  is not choosing where memories go. */
export function viewFolder(uuid) {
  return invoke('view_folder', { uuid });
}

export function createFolder(name, description) {
  return invoke('create_folder', { name, description });
}

export function updateFolder(uuid, name, description) {
  return invoke('update_folder', { uuid, name, description });
}

export function addFolders(path) {
  return invoke('add_folders', { path });
}

export function moveFolder(uuid, to) {
  return invoke('move_folder', { uuid, to });
}

export function archiveFolder(uuid) {
  return invoke('archive_folder', { uuid });
}

export function restoreFolder(uuid) {
  return invoke('restore_folder', { uuid });
}
/** The faces laid out to choose from: { tints: [name], groups: [{ name, choices: [{ emoji, tint, words }] }] }. */
export function faceChoices() {
  return invoke('face_choices');
}

/**
 * Give a folder a face (one emoji), a colour (a name from faceChoices().tints), or
 * both. `null` leaves one as it is and '' clears it. Answers the folder list.
 */
export function setFolderLook(uuid, face = null, tint = null) {
  return invoke('set_folder_look', { uuid, face, tint });
}

/** { face, tint } picked for a folder from what it is for: the nth best, 0 first. Changes nothing. */
export function pickFolderLook(uuid, nth = 0) {
  return invoke('pick_folder_look', { uuid, nth });
}

export function resolveAddress(address) {
  return invoke('resolve_address', { address });
}

/** { running, older, unsure, command }: the Geniuz servers AI apps are running, those from before the last
    update, more that may be, and the geniuz command's version where that is older than this window. */
export function serversRunning() {
  return invoke('servers_running');
}

/** The other computer memories' words are sent to for search by meaning, where one was set up; else null. */
export function embedsElsewhere() {
  return invoke('embeds_elsewhere');
}

/** How the model that search by meaning needs is getting here: { state, bytes } (modelNote.js). */
export function searchModel() {
  return invoke('search_model');
}

/** True when a Geniuz has been installed over the one this window is running. */
export function windowOutdated() {
  return invoke('window_outdated');
}

/** Open the window again as the Geniuz installed over it. Doesn't answer when it does. */
export function reopenWindow() {
  return invoke('reopen_window');
}

/** { days: [{ date: "2026-12-21", count }], unread }: what was kept on each day, in every folder together. */
export function keptByDay(days = 372) {
  return invoke('kept_by_day', { days });
}

/** The same for one folder: [{ date, count }]. */
export function keptByDayIn(folder, days = 372) {
  return invoke('kept_by_day_in', { folder, days });
}

/** How many memories a folder holds that were kept after `at` (a stored time), and how many in all: { after, total }. */
export function placeInFolder(folder, at) {
  return invoke('place_in_folder', { folder, at });
}

/** How many memories have been kept after `at` (a memory's `created_at`), in every folder together. */
export function keptAfter(at) {
  return invoke('kept_after', { at });
}

export function takeStartupNav() {
  return invoke('take_startup_nav');
}

export function checkUpdateNow() {
  return invoke('check_update_now');
}

export function getShortcuts() {
  return invoke('get_shortcuts');
}

export function setShortcut(id, keys) {
  return invoke('set_shortcut', { id, keys });
}

export function refreshMenu(shortcuts = true) {
  return invoke('refresh_menu', { shortcuts });
}

/**
 * A folder's counts. A page gives its own folder's ID: the window may have gone on to
 * another folder while the page is still reading. With none, the folder the window shows.
 */
export function getFolderStats(folder = null) {
  return invoke('get_folder_stats', { folder });
}

/**
 * One page of a folder: `oldestFirst` reads from the oldest, `offset` memories in.
 * `folder` is the ID of the folder the page is of; with none, the one the window shows.
 */
export function getRecentMemories(limit = 24, offset = 0, oldestFirst = false, folder = null) {
  return invoke('get_recent_memories', { limit, offset, oldestFirst, folder });
}

/**
 * Save a new memory. `gist` is required (one line; spaces alone don't count). Returns the short
 * (8-char) UUID prefix of the new memory.
 */
export function rememberMemory(gist, content, folder, parent = null, images = []) {
  return invoke('remember_memory', { gist: gist || null, content, folder: folder || null, parent: parent || null, images });
}

/**
 * { memories, total, folders, unread }: the newest memories of every folder together,
 * each with its folder. `after` is where the last page ended, { at, shown }: the time
 * of its oldest memory, and the IDs of those on it kept in that second.
 */
export function recentEverywhere(limit = 40, after = null) {
  return invoke('recent_everywhere', { limit, afterAt: after?.at ?? null, afterShown: after?.shown ?? null });
}

export function getActivity(days = 14) {
  return invoke('get_activity', { days });
}

export function semanticSearch(query, limit = 20) {
  return invoke('semantic_search', { query, limit });
}

export function keywordSearch(query, limit = 20) {
  return invoke('keyword_search', { query, limit });
}

/**
 * Find — mode 'meaning' | 'exact', since e.g. '7d' or null for all time.
 * Returns: { memories: [...], lines: [{ uuid, created_at, line }],
 *            names: [string], pointers: [string], scope: string }
 */
export function find(query, mode, since = null, limit = null, folders = null) {
  return invoke('find', { query, mode, since, limit, folders });
}

export function getDataDir() {
  return invoke('get_data_dir');
}

export function openPath(path) {
  return invoke('open_folder_dir', { path });
}

// -------------------------------------------------------------------------
// Phase 1 (Detail, Find, Status, Settings, Data&export support)
// -------------------------------------------------------------------------

/**
 * One image as a `data:` address the page can show.
 * Returns: string. Rejects if the image is unavailable or isn't in the folder.
 */
export function getImage(id, folder = null) {
  return invoke('get_image', { id, folder });
}

/**
 * Fetch full details for a single memory by UUID.
 * Returns: { uuid, gist, content, created_at, parent_uuid, images } | null
 */
export function getMemoryDetail(uuid, folder = null) {
  return invoke('get_memory_detail', { uuid, folder });
}

/**
 * Fetch all memories in the same thread as `uuid`, ordered oldest-first.
 * Returns: Array<{ uuid, gist, content, created_at, parent_uuid }>
 */
export function getThreadChain(uuid, limit = 100, folder = null) {
  return invoke('get_thread_chain', { uuid, limit, folder });
}

/**
 * Bundled health report for the Status surface.
 * Returns: {
 *   memory_count, embedding_count, indexed_pct, embedding_model,
 *   data_dir, data_dir_bytes,
 *   claude_desktop_configured, claude_desktop_has_geniuz, claude_desktop_config_path
 * }
 */
export function getStatus() {
  return invoke('get_status');
}

/** What Claude Desktop's settings say of Geniuz; with or without a folder. As in getStatus. */
export function claudeDesktop() {
  return invoke('claude_desktop');
}

/**
 * Current persisted settings. Returns the full Settings struct:
 * { version, launch_at_login, autoupdate_enabled,
 *   update_check_frequency (daily/weekly/manual),
 *   recent_memories_count }
 */
export function getSettings() {
  return invoke('get_settings').then((s) => { autocorrect = !!s?.autocorrect; return s; });
}

// Whether autocorrect is on, as last read. Kept here so a form can set its fields
// as it is drawn, without waiting: a form that waits can finish drawing after the
// person has moved on, and draw over what they moved on to. Read once when the
// window opens, and again whenever settings are read or saved. A change made from
// the command line while the window is open is not seen until then.
let autocorrect = false;
export function autocorrectOn() {
  return autocorrect;
}

/**
 * Save the settings the page edited. `loaded` is what the page read before it
 * changed anything: only the fields that differ from it are written, so a change
 * made elsewhere since then stays. Returns the settings as saved.
 */
export function updateSettings(settings, loaded) {
  return invoke('update_settings', { patch: { settings, loaded } }).then((s) => { autocorrect = !!s?.autocorrect; return s; });
}

/**
 * Copy memory.db to `target_path` (full path including filename).
 * Returns the number of bytes copied.
 */
/** Export one folder (its UUID; null means the one on screen) to `targetPath`. */
export function exportMemoryDbTo(targetPath, folder = null) {
  return invoke('export_memory_db_to', { targetPath, folder });
}

/** A folder's size on disk in bytes: its memory.db and its -wal. */
export function folderDiskBytes(folder) {
  return invoke('folder_disk_bytes', { folder });
}

/** Open a web link from a memory in the viewer's browser. */
/** Download the newest release: the installer on Windows, the release page elsewhere. */
export function openUpdate() {
  return invoke('open_update');
}

export function openLink(url) {
  return invoke('open_link', { url });
}
