// Geniuz dashboard — Tauri commands.
//
// All data access goes through the canonical geniuz library
// (`geniuz::db::DatabaseManager`). The dashboard does NOT open memory.db
// directly or maintain its own data layer. One source of truth for schema
// and query logic, used by the CLI, the MCP server, and this dashboard alike.

use geniuz::db::{DatabaseManager, MemoryEntry};
use geniuz::folders::{open_found, Folder, Found, Registry, Remembered};
use geniuz::settings::Settings;
use serde::{Deserialize, Serialize};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{Emitter, Manager};

mod faces;

/// The folder this window works in. Resolved every time, because a folder can
/// move while the window is open.
fn db_path() -> Result<String, String> {
    shown_folder().map(|f| f.path.to_string_lossy().into_owned())
}

/// The same, with the folder's ID, so that what is opened can be checked against it.
fn shown_folder() -> Result<Found, String> {
    let reg = Registry::from_env();
    let shown = SHOWN.lock().map_err(|_| "The app is in a bad state.".to_string())?.clone();
    match shown {
        // The path, afresh: the folder may have moved, but it's still the one on screen.
        Shown::Folder(uuid) => find_folder(&reg, &uuid).map(Found::from),
        Shown::Failed(why) => Err(why),
        // The folder a new window opens on (see `first_uuid`).
        Shown::NotYet => first_uuid(&reg).and_then(|u| find_folder(&reg, &u)).map(Found::from),
    }
}

/// A folder, by its ID or its name, looked up as the folder list is: a folder's file
/// is opened only when it has changed since it was last read (see `REMEMBERED`).
/// Everything a page shows looks its folder up first, and a plain lookup opens every
/// folder's file: with 270 folders that was a quarter of a second before each thing a
/// page asked for, and a search of every folder looked each one up that way in turn.
/// What is found is opened through `open_found`, which reads the file's own ID.
fn find_folder(reg: &Registry, query: &str) -> Result<Folder, String> {
    let mut kept = REMEMBERED.lock().unwrap_or_else(|e| e.into_inner());
    reg.find_remembering(query, kept.get_or_insert_with(Remembered::default))
}

/// The folders in use, read the same way.
fn folders_now(reg: &Registry) -> Vec<Folder> {
    let mut kept = REMEMBERED.lock().unwrap_or_else(|e| e.into_inner());
    reg.scan_remembering(kept.get_or_insert_with(Remembered::default)).folders
}

/// A folder chosen on the page, by its ID: opened only if it is that folder.
fn open_folder(uuid: &str) -> Result<DatabaseManager, String> {
    let reg = Registry::from_env();
    open_found(|| find_folder(&reg, uuid).map(Found::from))
}

/// The folder this window is showing, set when the page loads. Every read and
/// write goes to it, so if something else changes the current folder, a draft
/// can't land in a folder that isn't the one on screen.
static SHOWN: std::sync::Mutex<Shown> = std::sync::Mutex::new(Shown::NotYet);

/// The folder the person chose to look at in this window: the window's own state,
/// not the machine's. Keep here starts on the folder on screen and writes where its
/// pulldown says. Kept across page reloads; a new launch opens on the folder a read
/// would use (see `first_uuid`).
static VIEW: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// The folder a new window opens on, as its UUID: the one read when no folder is named
/// (My memory, where a Geniuz before 5.3.1 made one), else, only where there is no first
/// folder at all, the first in the list. A first folder that is there and can't be used
/// (damaged, two copies, from before 4.0, a link to a drive not plugged in) is not
/// passed over for another: the reason is shown, as it was before 5.3.1 too.
fn first_uuid(reg: &Registry) -> Result<String, String> {
    // Resolved first: a refusal is said without opening every folder, as in 5.3.0 (a
    // window in that state asks again every 15 seconds).
    match reg.resolve(None, None, None) {
        Ok(p) => {
            let using = std::fs::canonicalize(&p).unwrap_or(p);
            folders_now(reg).iter()
                .find(|f| std::fs::canonicalize(&f.db_path).unwrap_or_else(|_| f.db_path.clone()) == using)
                .map(|f| f.uuid.clone())
                .ok_or_else(|| "My memory isn't available.".to_string())
        }
        // The first in the order every list shows (pinned, then by name as Geniuz sorts
        // names), so a new window opens on the folder at the top of its own list.
        Err(e) if e == geniuz::folders::NO_FOLDER_NAMED => folders_now(reg).first()
            .map(|f| f.uuid.clone())
            .ok_or_else(|| NO_FOLDERS_YET.to_string()),
        Err(e) => Err(e),
    }
}

/// What a window with no folder to show says.
const NO_FOLDERS_YET: &str = "There are no folders yet. Make one to begin.";

/// The folder this window shows: the one chosen here, else the one a new window opens on.
fn shown_uuid(reg: &Registry) -> Option<String> {
    if let Ok(slot) = SHOWN.lock() {
        if let Shown::Folder(u) = &*slot { return Some(u.clone()); }
    }
    first_uuid(reg).ok()
}

#[derive(Clone)]
enum Shown {
    NotYet,
    Folder(String),
    /// Nothing may quietly follow the current folder after this.
    Failed(String),
}

fn open_db() -> Result<DatabaseManager, String> {
    // A folder that moves while it is opened is looked for again, and a file left in
    // its place is never taken for it.
    open_found(shown_folder)
}

// -------------------------------------------------------------------------
// Data shapes returned to the frontend
// -------------------------------------------------------------------------

#[derive(Serialize, Default)]
struct FolderStats {
    total_memories: usize,
    this_week: usize,
    storage_bytes: u64,
    daily_average_recent: f64,
    last_write_iso: Option<String>,
}

#[derive(Serialize)]
struct RecentMemory {
    uuid: String,
    gist: String,
    content: Option<String>,
    created_at: String,
    parent_uuid: Option<String>,
    /// Which folder it came from, when a search covered more than the one on screen.
    folder: Option<String>,
    folder_name: Option<String>,
    /// How many images it shows, so a list can say so without fetching them.
    images: usize,
    /// Their short IDs, in order, so a list row can show them small.
    image_ids: Vec<String>,
}

/// One matching line from an Exact search.
#[derive(Serialize)]
struct FindLine {
    uuid: String,
    created_at: String,
    line: String,
    folder: String,
    folder_name: String,
}

/// Where a pointer in the results can be opened.
#[derive(Serialize)]
struct PointerTarget {
    folder: String,
    uuid: String,
}

/// What Find shows: memories (Meaning) or lines (Exact), then where to go
/// next and what was searched (search features 4 and 5).
#[derive(Serialize)]
struct FindResult {
    memories: Vec<RecentMemory>,
    lines: Vec<FindLine>,
    names: Vec<String>,
    pointers: Vec<String>,
    /// The pointers a click can open, in the folders searched or by address in
    /// any folder. The rest may live elsewhere.
    pointer_targets: std::collections::HashMap<String, PointerTarget>,
    /// Nothing found is close to what was looked for; the nearest are here all the same.
    /// Said only where it is clear: false promises nothing.
    none_close: bool,
    /// How many memories were looked through; the page says so in its own words.
    searched: usize,
    /// The line the command line ends on.
    scope: String,
}

#[derive(Serialize)]
struct DailyCount {
    date: String,
    count: usize,
}

#[derive(Serialize)]
struct MemoryDetail {
    uuid: String,
    gist: String,
    content: Option<String>,
    created_at: String,
    parent_uuid: Option<String>,
    /// The images it shows, in order. Their bytes are asked for one at a time.
    images: Vec<ImageRef>,
    /// How many memories answer it directly, and the newest of them.
    replies: usize,
    newest_reply: Option<ReplyRef>,
    /// Where the thread went on below the direct replies: how many more, and the last of them.
    further_on: usize,
    last_further_on: Option<ReplyRef>,
}

#[derive(Serialize)]
struct ReplyRef {
    uuid: String,
    gist: String,
    created_at: String,
}

#[derive(Serialize)]
struct ImageRef {
    id: String,
    width: u32,
    height: u32,
    bytes: u64,
    /// When the folder's owner took it back or put another in its place, if they did.
    unavailable: bool,
    replaced_at: Option<String>,
}

#[derive(Serialize)]
struct StatusReport {
    memory_count: usize,
    embedding_count: usize,
    indexed_pct: f64,
    embedding_model: Option<String>,
    data_dir: String,
    data_dir_bytes: u64,
    /// The part of it that is the model memories are found by meaning with.
    models_bytes: u64,
    #[serde(flatten)]
    claude: ClaudeDesktop,
    /// True when the program this window runs from has been replaced on disk since it
    /// started: a newer Geniuz was installed, and this window is still the older one.
    replaced_since_start: bool,
}

/// Claude Desktop's settings, as far as they are about Geniuz.
#[derive(Serialize)]
struct ClaudeDesktop {
    claude_desktop_configured: bool,
    claude_desktop_has_geniuz: bool,
    claude_desktop_config_path: Option<String>,
    /// The data directory Claude Desktop's entry gives Geniuz (its GENIUZ_HOME), where
    /// it names one. Claude's Geniuz then keeps and finds there, which need not be
    /// the directory this window shows.
    claude_desktop_home: Option<String>,
}

/// What Claude Desktop's settings say of Geniuz: whether there is an entry for it,
/// and the data directory that entry names, if it names one. The entry is the one
/// called Geniuz, in any capitals, and one that starts a Geniuz on this computer before
/// one that leads elsewhere; a name that only contains the word is another program's.
fn claude_entry(config: &serde_json::Value) -> (bool, Option<String>) {
    let entry = geniuz::claude_entry::of(config, "geniuz");
    let home = entry
        .and_then(|e| e.get("env"))
        .and_then(|env| env.as_object())
        .and_then(|env| env.iter().find(|(k, _)| k.as_str() == "GENIUZ_HOME" || (cfg!(windows) && k.eq_ignore_ascii_case("GENIUZ_HOME"))))
        .and_then(|(_, v)| v.as_str())
        .filter(|v| !v.is_empty())
        .map(str::to_string);
    (entry.is_some(), home)
}

/// A file as it was at one moment: enough to tell that another has since taken its place.
#[derive(Clone, Debug, PartialEq)]
struct FileStamp {
    len: u64,
    modified: Option<std::time::SystemTime>,
    #[cfg(unix)]
    inode: u64,
}

fn file_stamp(path: &std::path::Path) -> Option<FileStamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some(FileStamp {
        len: meta.len(),
        modified: meta.modified().ok(),
        #[cfg(unix)]
        inode: std::os::unix::fs::MetadataExt::ino(&meta),
    })
}

/// The program this window was started from, as it was then. Installing a newer
/// Geniuz puts another file at that path while this window goes on running the old
/// one; the Status page says so, where it would otherwise call itself up to date.
static STARTED_FROM: std::sync::OnceLock<Option<(std::path::PathBuf, FileStamp)>> = std::sync::OnceLock::new();

fn note_started_from() {
    STARTED_FROM.get_or_init(|| {
        let path = started_path(std::env::var_os("APPIMAGE"), std::env::var_os("APPDIR"), std::env::current_exe().ok())?;
        let stamp = file_stamp(&path)?;
        Some((path, stamp))
    });
}

/// The file an install replaces: the program itself, except in an AppImage. There the
/// program runs from inside the image, mounted under a temporary directory, where
/// nothing is ever replaced; the image itself is what a newer one takes the place of,
/// and the system that runs it names it in APPIMAGE and its mount in APPDIR. Both are
/// handed down to every program started from the image, so they are believed only
/// where this program is itself inside that mount.
fn started_path(
    appimage: Option<std::ffi::OsString>,
    appdir: Option<std::ffi::OsString>,
    exe: Option<std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    let exe = exe?;
    match (appimage, appdir) {
        (Some(image), Some(mount)) if !image.is_empty() && !mount.is_empty() && exe.starts_with(&mount) => Some(image.into()),
        _ => Some(exe),
    }
}

/// Whether the file at `path` is no longer the one `then` describes: replaced, or gone.
fn replaced(path: &std::path::Path, then: &FileStamp) -> bool {
    file_stamp(path).as_ref() != Some(then)
}

fn replaced_since_start() -> bool {
    matches!(STARTED_FROM.get(), Some(Some((path, then))) if replaced(path, then))
}

/// Whether this window is running a Geniuz that has since been installed over: a
/// look at one file's date and size, cheap enough to ask whenever the page is drawn.
#[tauri::command]
fn window_outdated() -> bool {
    replaced_since_start()
}

#[derive(Deserialize)]
struct SettingsPatch {
    settings: Settings,
    /// The settings as the page read them, before any change made there.
    #[serde(default)]
    loaded: Option<Settings>,
}

// -------------------------------------------------------------------------
// Commands
// -------------------------------------------------------------------------

#[tauri::command]
fn get_app_version() -> String {
    version_shown(env!("CARGO_PKG_VERSION"), option_env!("GENIUZ_TEST_BUILD"))
}

/// The version as the window shows it. A build made to be tried names itself, by what
/// GENIUZ_TEST_BUILD held when it was compiled ("5.4.0 test5"): two of them are otherwise
/// the same to look at. A release is made without it. For showing only; nothing compares it.
fn version_shown(version: &str, test_build: Option<&str>) -> String {
    match test_build.map(str::trim).filter(|b| !b.is_empty()) {
        Some(b) => format!("{version} {b}"),
        None => version.to_string(),
    }
}

/// A newer release, if the last check found one. The Mac menu bar (or, on
/// Windows and Linux, this app's tray) asks GitHub and writes `update.json` in
/// the data directory; the pages only read it, so every surface agrees.
#[derive(serde::Serialize)]
struct UpdateInfo {
    version: String,
    url: String,
}

/// Numeric, part by part ("5.0.10" > "5.0.9"); a pre-release suffix is ignored.
fn version_newer(candidate: &str, current: &str) -> bool {
    let parts = |v: &str| -> Vec<u64> {
        v.trim().trim_start_matches(['v', 'V']).split('-').next().unwrap_or("")
            .split('.').map(|p| p.parse().unwrap_or(0)).collect()
    };
    let (a, b) = (parts(candidate), parts(current));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

/// What the last check found: when it ran, and a newer release if there was one.
#[derive(serde::Serialize)]
struct UpdateStatus {
    checked_at: String,
    newer: Option<UpdateInfo>,
}

#[tauri::command]
fn get_update() -> Option<UpdateStatus> {
    let raw = std::fs::read_to_string(geniuz::data_dir().join("update.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let checked_at = v.get("checked_at")?.as_str()?.to_string();
    let newer = (|| {
        let latest = v.get("latest")?.as_str()?;
        let url = v.get("url")?.as_str()?;
        // Only a link to the project's own releases opens from here.
        if !url.starts_with("https://github.com/jackccrawford/Geniuz/releases/") {
            return None;
        }
        // The page of the latest release, never the address the check recorded:
        // that one names a single release, and a newer one may be out by now.
        version_newer(latest, env!("CARGO_PKG_VERSION"))
            .then(|| UpdateInfo { version: latest.to_string(), url: format!("{}latest", geniuz::update::RELEASES_PREFIX) })
    })();
    Some(UpdateStatus { checked_at, newer })
}

/// A page asked for from outside the window: the Mac menu bar app opens the
/// dashboard with `geniuz://settings`, or with a memory's address for one of its
/// rows. Kept until the page reads it, because on a cold start the link arrives
/// before the page is listening.
static PENDING_NAV: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Whether the page has started listening. Before that, a link is held for it;
/// after, it is delivered and not kept, so a later reload of the page doesn't
/// jump back to wherever the last link pointed.
static PAGE_LISTENING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What a `geniuz://` link asks for, as the id the page's navigation takes. Only
/// these: one of four pages, or one memory shown as the page shows any memory. A
/// link can't make the window do anything else, and it changes nothing.
///
/// Any program on the computer can open such a link, so a memory's link is taken
/// only in one shape, `geniuz://memory/<folder>/<memory>`, each part an ID as Geniuz
/// writes them (see `link_id`). Whether there is such a folder and such a memory is
/// the page's to find out, and it says so when there isn't.
fn nav_for_link(url: &str) -> Option<String> {
    let rest = url.strip_prefix("geniuz://")?;
    // Query and fragment off first, then the trailing slash: "settings/?x=1" is Settings.
    let path = rest.split(['?', '#']).next()?.trim_end_matches('/');
    let page = match path {
        "settings" => "tray_settings",
        "status" => "tray_status",
        "find" => "tray_find",
        "memories" => "tray_recent",
        _ => {
            let mut parts = path.strip_prefix("memory/")?.split('/');
            let (folder, memory) = (link_id(parts.next()?)?, link_id(parts.next()?)?);
            return parts.next().is_none().then(|| format!("memory:{folder}:{memory}"));
        }
    };
    Some(page.to_string())
}

/// An ID as a link may carry it: 8 to 36 characters, each a hexadecimal digit or a
/// hyphen. That is every folder's ID and every memory's ID Geniuz makes, whole or
/// as its first eight, and nothing a path, a query or a page could read as anything else.
fn link_id(part: &str) -> Option<&str> {
    ((8..=36).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')).then_some(part)
}

/// The page asked for before the window was ready, once. The page calls this
/// when it has started listening, and from then on links reach it directly.
#[tauri::command]
fn take_startup_nav() -> Option<String> {
    PAGE_LISTENING.store(true, std::sync::atomic::Ordering::SeqCst);
    PENDING_NAV.lock().ok()?.take()
}

/// Ask now whether a newer Geniuz is out, whatever the schedule says, and report
/// what the check found. Off the main thread: it waits on GitHub.
#[tauri::command(async)]
fn check_update_now() -> Result<Option<UpdateStatus>, String> {
    geniuz::update::check()?;
    Ok(get_update())
}

#[cfg(test)]
mod update_tests {
    use super::version_newer;
    #[test]
    fn compares_versions_by_number() {
        assert!(version_newer("5.0.10", "5.0.9"));
        assert!(version_newer("v5.1", "5.0.3"));
        assert!(!version_newer("5.0.3", "5.0.3"));
        assert!(!version_newer("5.0.2", "5.0.3"));
        assert!(!version_newer("5.0.3-rc.1", "5.0.3"));
    }
}

/// Persist a new memory. `gist` is required: the library refuses one that is
/// missing or blank, and stores it trimmed. Returns the short (8-char) UUID
/// prefix of the new memory.
///
/// Off the main thread (`async`): keeping embeds the words and prepares any
/// images, which takes long enough to freeze the window if it ran there, so the
/// Keep button could never show that it had been pressed.
#[tauri::command(async)]
fn remember_memory(
    gist: Option<String>,
    content: String,
    folder: Option<String>,
    parent: Option<String>,
    images: Option<Vec<String>>,
) -> Result<String, String> {
    // The folder chosen on the page, or the one on screen.
    let db = match folder {
        Some(uuid) => open_folder(&uuid)?,
        None => open_db()?,
    };
    // A reply goes under a memory in this same folder. db.keep refuses a parent
    // it can't find; looking it up here first gives the dashboard's own, plainer
    // message for that.
    let parent = match parent.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) => Some(
            db.get_by_uuid_prefix(p)?
                .ok_or_else(|| format!("No memory {} in this folder to reply to", p.chars().take(8).collect::<String>()))?
                .memory_uuid,
        ),
        None => None,
    };
    // Pasted or dropped images arrive as `data:` addresses. Each is prepared by the
    // same code the command line uses, before anything is kept.
    let images = images.unwrap_or_default();
    // Counted before any is decoded: a long list is refused without preparing one.
    if images.len() > geniuz::pictures::MAX_PER_MEMORY {
        return Err(format!(
            "A memory carries at most {} images; this one has {}. Keep the rest in a reply.",
            geniuz::pictures::MAX_PER_MEMORY, images.len()
        ));
    }
    let mut attach = Vec::new();
    for (n, url) in images.iter().enumerate() {
        let picture = geniuz::pictures::from_data_url(url)
            .and_then(|bytes| geniuz::pictures::prepare(&bytes))
            .map_err(|e| format!("Image {}: {}", n + 1, e))?;
        attach.push(geniuz::db::Attach::New(picture));
    }
    db.keep_with_images(content.trim(), gist.as_deref().unwrap_or(""), parent.as_deref(), &attach, None)
        .map(|r| r.uuid)
}

/// The folder a page names by its ID, else the one this window shows. A page names its
/// own: the window can have gone on to another folder while a page that is leaving, or
/// one not yet shown, is still reading, and what it read from "the folder on screen"
/// was then the next folder's, under this one's name.
fn named_or_shown(folder: Option<&str>) -> Result<Found, String> {
    match folder.map(str::trim).filter(|f| !f.is_empty()) {
        Some(id) => find_folder(&Registry::from_env(), id).map(Found::from),
        None => shown_folder(),
    }
}

#[tauri::command]
fn get_folder_stats(folder: Option<String>) -> Result<FolderStats, String> {
    // Where it was found is noted, so that its size is not a second look for it.
    let at = std::cell::RefCell::new(std::path::PathBuf::new());
    let db = open_found(|| named_or_shown(folder.as_deref()).inspect(|f| *at.borrow_mut() = f.path.clone()))?;
    let total_memories = db.count()?;
    let this_week = db.count_since_days(7)?;
    let recent_30 = db.count_since_days(30)?;
    let daily_average_recent = (recent_30 as f64) / 30.0;
    let last_write_iso = db.last_write_timestamp()?;
    let storage_bytes = std::fs::metadata(at.into_inner()).map(|m| m.len()).unwrap_or(0);

    Ok(FolderStats {
        total_memories,
        this_week,
        storage_bytes,
        daily_average_recent,
        last_write_iso,
    })
}

#[tauri::command]
fn get_recent_memories(
    limit: Option<u32>,
    offset: Option<u32>,
    oldest_first: Option<bool>,
    folder: Option<String>,
) -> Result<Vec<RecentMemory>, String> {
    let db = open_found(|| named_or_shown(folder.as_deref()))?;
    let mut entries = db.page(
        oldest_first.unwrap_or(false),
        offset.unwrap_or(0) as usize,
        limit.unwrap_or(24) as usize,
    )?;
    // A page holds gists only, and the list shows each memory's words in place.
    db.fill_words(&mut entries)?;
    db.mark_images(&mut entries);
    Ok(entries.into_iter().map(map_recent).collect())
}

/// What was kept lately, in every folder together.
#[derive(Serialize)]
struct Lately {
    /// Newest first, each with the folder it is in.
    memories: Vec<RecentMemory>,
    /// How many memories there are in all the folders.
    total: i64,
    /// How many folders hold one.
    folders: usize,
    /// Folders that hold memories and couldn't be read just now.
    unread: usize,
}

/// How much of a memory's words a row of the list is sent: a row shows a few lines, and
/// the whole is read when the memory is opened.
const LATELY_WORDS: usize = 600;

/// The newest `limit` memories of all the folders, or the `limit` after a page that
/// ended at `after`, read as the core reads them: when each folder was last written to
/// comes from what the folder list remembers, and a folder is opened only when it may
/// hold something newer than what has been found.
///
/// `REMEMBERED` is held only while the folders are listed. Every lookup in the window
/// waits on it, and most of them are commands that run on the window's own thread: held
/// while the folders were read, it kept the window from showing a folder or opening a
/// memory for as long as the read took (measured by a reviewer on 100 busy folders: 0.6 s
/// for the first page).
fn lately(reg: &Registry, limit: usize, after: Option<&geniuz::folders::After>) -> Lately {
    lately_with(reg, limit, after, |_| {})
}

/// The same, telling `each` the folder about to be read.
fn lately_with(reg: &Registry, limit: usize, after: Option<&geniuz::folders::After>, each: impl FnMut(&Folder)) -> Lately {
    let written = {
        let mut kept = REMEMBERED.lock().unwrap_or_else(|e| e.into_inner());
        geniuz::folders::last_written(reg, kept.get_or_insert_with(Remembered::default))
    };
    let newest = geniuz::folders::newest_of_with(&written, after, limit, LATELY_WORDS, each);
    Lately {
        memories: newest
            .hits
            .into_iter()
            .map(|h| RecentMemory { folder: Some(h.folder.uuid.clone()), folder_name: Some(h.folder.name.clone()), ..map_recent(h.entry) })
            .collect(),
        total: newest.memories,
        folders: newest.folders,
        unread: newest.skipped.len(),
    }
}

/// What the mosaic of days was last made from, so that only what has changed is read.
static DAYS: std::sync::Mutex<Option<geniuz::folders::DaysSeen>> = std::sync::Mutex::new(None);

/// What was kept day by day, and how many folders that count leaves out because they
/// couldn't be read just now.
#[derive(Serialize)]
struct KeptByDay {
    days: Vec<DailyCount>,
    unread: usize,
}

/// How many memories were kept on each of the last `days` days, in every folder
/// together, by this computer's own days; a day with none is left out. Off the main
/// thread: the first time, every folder written that lately is opened.
#[tauri::command(async)]
fn kept_by_day(days: Option<u32>) -> KeptByDay {
    let written = {
        let mut kept = REMEMBERED.lock().unwrap_or_else(|e| e.into_inner());
        geniuz::folders::last_written(&Registry::from_env(), kept.get_or_insert_with(Remembered::default))
    };
    let since = days_back(days);
    let mut seen = DAYS.lock().unwrap_or_else(|e| e.into_inner());
    let (by_day, unread) = geniuz::folders::kept_by_day(&written, &since, seen.get_or_insert_with(Default::default));
    KeptByDay { days: by_day.into_iter().map(|(date, n)| DailyCount { date, count: n as usize }).collect(), unread }
}

/// From the start of a day, so that what was read holds until the next.
fn days_back(days: Option<u32>) -> String {
    (chrono::Utc::now() - chrono::Duration::days(days.unwrap_or(183).clamp(1, 1100) as i64)).format("%Y-%m-%d 00:00:00").to_string()
}

/// How many memories were kept in one folder on each of the last `days` days, by this
/// computer's own days; a day with none is left out.
#[tauri::command(async)]
fn kept_by_day_in(folder: Option<String>, days: Option<u32>) -> Result<Vec<DailyCount>, String> {
    let kept = open_found(|| named_or_shown(folder.as_deref()))?.kept_by_local_day(&days_back(days))?;
    Ok(kept.into_iter().map(|(date, n)| DailyCount { date, count: n as usize }).collect())
}

#[derive(Serialize)]
struct Place {
    after: i64,
    total: usize,
}

/// Where a time falls among a folder's memories: how many were kept after it, of how many.
/// That is where its list starts, when it is to start from a day.
#[tauri::command(async)]
fn place_in_folder(folder: Option<String>, at: String) -> Result<Place, String> {
    let db = open_found(|| named_or_shown(folder.as_deref()))?;
    Ok(Place { after: db.kept_after(&at)?, total: db.count()? })
}

/// How many memories have been kept after `at` (a stored time), in every folder together.
#[tauri::command(async)]
fn kept_after(at: String) -> i64 {
    let written = {
        let mut kept = REMEMBERED.lock().unwrap_or_else(|e| e.into_inner());
        geniuz::folders::last_written(&Registry::from_env(), kept.get_or_insert_with(Remembered::default))
    };
    geniuz::folders::kept_after(&written, &at)
}

/// Open this window again as the Geniuz that has been installed over it. The page has
/// put aside what it was showing. Only then: a window that is not outdated has nothing
/// to be opened again for, and one whose program is gone for a moment (an install under
/// way) would close and not come back.
#[tauri::command(async)]
fn reopen_window(app: tauri::AppHandle) -> Result<(), String> {
    match STARTED_FROM.get() {
        Some(Some((path, then))) if replaced(path, then) => {
            if !path.is_file() {
                return Err("The new Geniuz isn't in place yet. Try again in a moment.".to_string());
            }
        }
        _ => return Err("This window is already the Geniuz that is installed.".to_string()),
    }
    app.request_restart();
    Ok(())
}

/// How many memories one page of the list can hold.
const LATELY_PAGE_AT_MOST: u32 = 200;

/// Off the main thread: several folders may be opened. `after_at` and `after_shown` say
/// where the last page ended (the time of its oldest memory, and the IDs of the memories
/// on it that were kept in that second); without them, the newest are given.
#[tauri::command(async)]
fn recent_everywhere(limit: Option<u32>, after_at: Option<String>, after_shown: Option<Vec<String>>) -> Lately {
    let shown = after_shown.unwrap_or_default();
    let after = after_at.as_deref().map(str::trim).filter(|at| !at.is_empty()).map(|at| geniuz::folders::After { at, shown: &shown });
    lately(&Registry::from_env(), limit.unwrap_or(40).clamp(1, LATELY_PAGE_AT_MOST) as usize, after.as_ref())
}

#[tauri::command]
fn get_activity(days: Option<u32>) -> Result<Vec<DailyCount>, String> {
    let db = open_db()?;
    let buckets = db.daily_activity(days.unwrap_or(14))?;
    Ok(buckets
        .into_iter()
        .map(|(date, count)| DailyCount { date, count })
        .collect())
}

#[tauri::command]
fn semantic_search(query: String, limit: Option<u32>) -> Result<Vec<RecentMemory>, String> {
    let db = open_db()?;
    let mut entries = db.semantic_search(&query, limit.unwrap_or(20) as usize)?;
    db.mark_images(&mut entries);
    Ok(entries.into_iter().map(map_recent).collect())
}

#[tauri::command]
fn keyword_search(query: String, limit: Option<u32>) -> Result<Vec<RecentMemory>, String> {
    let db = open_db()?;
    let mut entries = db.keyword_search(&query, limit.unwrap_or(20) as usize)?;
    db.mark_images(&mut entries);
    Ok(entries.into_iter().map(map_recent).collect())
}

/// Find, the dashboard's door to search: `mode` is "meaning" or "exact";
/// `since` is any window the CLI takes (24h, 7d, a date), or none.
///
/// Off the main thread (`async`): a search across many folders, and its closing
/// pointers looked for in every other folder, take long enough to freeze the window,
/// and the Remember page asks as you type. Both callers drop an answer that arrives
/// after a newer question.
#[tauri::command(async)]
fn find(
    query: String,
    mode: String,
    since: Option<String>,
    limit: Option<u32>,
    folders: Option<Vec<String>>,
) -> Result<FindResult, String> {
    use geniuz::{dig, window};
    let reg = Registry::from_env();
    let window = window::Window::parse(since.as_deref(), None)?;
    let limit = limit.unwrap_or(if mode == "exact" { 100 } else { 40 }) as usize;

    let targets: Vec<Folder> = match folders.filter(|f| !f.is_empty()) {
        // Read once, and each ID looked up in that: a search of every folder names them all.
        Some(ids) => {
            let all = folders_now(&reg);
            ids.iter()
                .map(|id| match all.iter().find(|f| f.uuid.eq_ignore_ascii_case(id.trim())) {
                    Some(f) => Ok(f.clone()),
                    // A short ID, a name, or a folder that can't be used: said as a lookup says it.
                    None => find_folder(&reg, id),
                })
                .collect::<Result<_, _>>()?
        }
        None => {
            let shown = std::fs::canonicalize(db_path()?).map_err(|e| e.to_string())?;
            folders_now(&reg)
                .into_iter()
                .filter(|f| std::fs::canonicalize(&f.db_path).ok().as_deref() == Some(shown.as_path()))
                .collect()
        }
    };
    let open = |f: &Folder| DatabaseManager::open_existing(&f.db_path.to_string_lossy());

    let mut pool = 0;
    let mut names: Vec<String> = Vec::new();
    let mut pointers: Vec<String> = Vec::new();
    let mut add_harvest = |h: &dig::Harvest| {
        for (n, _) in &h.names {
            if !names.contains(n) {
                names.push(n.clone());
            }
        }
        for p in &h.pointers {
            if !pointers.contains(p) {
                pointers.push(p.clone());
            }
        }
    };
    let mut memories: Vec<(MemoryEntry, &Folder)> = Vec::new();
    // Of each folder where something was found, whether any of it may be close.
    let mut close: Vec<bool> = Vec::new();
    let mut lines: Vec<FindLine> = Vec::new();
    let mode_text;

    if mode == "exact" {
        let terms = dig::Terms::parse(&dig::split_terms(&query))?;
        // What every folder found, counted together, so the scope line speaks for all.
        let mut all = dig::Dig::default();
        for f in &targets {
            let db = open(f)?;
            pool += db.count_in(&window).unwrap_or(0);
            let d = db.grep_in(&terms, &window, None, limit)?;
            all.lines += d.lines;
            all.memories += d.memories;
            all.hits.extend(d.hits.iter().cloned());
            let found: Vec<&str> = d.hits.iter().map(|h| h.line.as_str()).collect();
            let own: Vec<String> = d.hits.iter().map(|h| h.memory_uuid.clone()).collect();
            add_harvest(&dig::Harvest::of(&found, &query, &own));
            lines.extend(d.hits.iter().map(|h| FindLine {
                uuid: h.memory_uuid.clone(),
                created_at: h.created_at.clone(),
                line: h.line.clone(),
                folder: f.uuid.clone(),
                folder_name: f.name.clone(),
            }));
        }
        lines.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        lines.truncate(limit);
        // "(first N shown)" when the list, as it is returned, is shorter than what matched.
        all.hits.truncate(lines.len());
        mode_text = if targets.is_empty() { "exact".to_string() } else { all.mode(&terms) };
    } else {
        // One loaded model for every folder.
        let backend = geniuz::embedding::create_backend().ok();
        // The query's own names ("names first" on the scope line).
        let asked = dig::names(&query);
        // The model comes beside the search, which goes by words until it is here.
        if geniuz::embedding::waiting_for_model() {
            geniuz::later::when_the_model_is_here(None);
        }
        let mut found = Vec::new();
        let started = std::time::Instant::now();
        // The question is read once for all the folders, and the same answer serves when
        // some are asked again.
        let once = backend.as_deref().map(|b| geniuz::embedding::ForOneQuestion::new(b, &query));
        let once = once.as_ref().map(|q| q as &dyn geniuz::embedding::EmbeddingBackend);
        let mut searched = Vec::new();
        for f in &targets {
            let db = open(f)?;
            pool += db.count_in(&window).unwrap_or(0);
            let one = search_one(&db, &query, &window, limit, once, started)?;
            searched.push(((f, db), one));
        }
        geniuz::db::spelt_alike(&mut searched, |(_, db), known| {
            db.search_knowing(&query, &window, limit, once, None, known)
                .or_else(|_| db.keyword_search_knowing(&query, &window, limit, known))
        });
        for ((f, db), one) in searched {
            let after: Vec<bool> = (0..one.entries.len()).map(|i| one.only_other_accents(i)).collect();
            let geniuz::db::Searched { entries, none_close, .. } = one;
            if !entries.is_empty() {
                close.push(!none_close);
            }
            add_harvest(&db.harvest(&entries, &query));
            let mut entries = entries;
            db.mark_images(&mut entries);
            for (e, after) in entries.into_iter().zip(after) {
                // How many of the names it holds, read as the search reads them: only
                // needed to merge several folders' lists.
                let held = if targets.len() < 2 || asked.is_empty() {
                    0
                } else {
                    let body = db.get_full_content(&e.memory_uuid).ok().flatten().unwrap_or_default();
                    dig::names_in(&asked, &format!("{}\n{}", e.gist, body))
                };
                found.push((e, f, (held, after)));
            }
        }
        memories = in_find_order(found, targets.len(), limit);
        mode_text = dig::semantic_mode(&query);
    }

    // A bare ID opens in a folder searched. An address opens in its own folder.
    let mut pointer_targets = std::collections::HashMap::new();
    for p in &pointers {
        let found = match geniuz::folders::parse_address(p) {
            Some((folder, memory)) => find_folder(&reg, &folder).ok().and_then(|f| {
                let here = open(&f).ok()?.get_by_uuid_prefix(&memory).ok().flatten()?;
                Some(PointerTarget { folder: f.uuid, uuid: here.memory_uuid })
            }),
            None => targets.iter().find_map(|f| {
                let here = open(f).ok()?.get_by_uuid_prefix(p).ok().flatten()?;
                Some(PointerTarget { folder: f.uuid.clone(), uuid: here.memory_uuid })
            }),
        };
        if let Some(target) = found {
            pointer_targets.insert(p.clone(), target);
        }
    }

    let many = (targets.len() > 1).then(|| format!("{} folders", targets.len()));
    let scope = window::scope_line(many.as_deref(), pool, &window, &mode_text);
    Ok(FindResult {
        memories: memories
            .into_iter()
            .map(|(e, f)| RecentMemory {
                folder: Some(f.uuid.clone()),
                folder_name: Some(f.name.clone()),
                ..map_recent(e)
            })
            .collect(),
        lines,
        names,
        pointers,
        pointer_targets,
        none_close: !close.is_empty() && !close.contains(&true),
        searched: pool,
        scope,
    })
}

/// One folder's part of a search that began at `started`: what it found, and how. All the folders share one allowance for the memories that still wait
/// for their vectors, as on the command line: each may hold some, and a search of
/// hundreds must not stop at every one. By its words where it can't be searched by meaning.
fn search_one(
    db: &DatabaseManager, query: &str, window: &geniuz::window::Window, limit: usize,
    backend: Option<&dyn geniuz::embedding::EmbeddingBackend>, started: std::time::Instant,
) -> Result<geniuz::db::Searched, String> {
    let left = geniuz::db::FILL_BUDGET.saturating_sub(started.elapsed());
    db.search_filling(query, window, limit, backend, left)
        .or_else(|_| db.keyword_search_knowing(query, window, limit, &Default::default()))
}

/// What Find's search by meaning found, in the order it is shown, cut to `limit`.
/// Each entry carries how many of the query's names it holds, and whether it holds the
/// words only with other accents. One folder's list keeps the order its search gave, names
/// first; several are merged in that same order: more names first, then by score (none yet
/// comes after any), then those with a word as it was typed, then newest.
fn in_find_order(
    mut found: Vec<(MemoryEntry, &Folder, (usize, bool))>,
    folders: usize,
    limit: usize,
) -> Vec<(MemoryEntry, &Folder)> {
    if folders > 1 {
        found.sort_by(|a, b| {
            b.2.0.cmp(&a.2.0)
                .then_with(|| b.0.score.unwrap_or(f32::MIN).total_cmp(&a.0.score.unwrap_or(f32::MIN)))
                .then(a.2.1.cmp(&b.2.1))
                .then_with(|| b.0.created_at.cmp(&a.0.created_at))
        });
    }
    found.truncate(limit);
    found.into_iter().map(|(e, f, _)| (e, f)).collect()
}

#[tauri::command]
fn get_memory_detail(uuid: String, folder: Option<String>) -> Result<Option<MemoryDetail>, String> {
    let db = match folder {
        Some(id) => open_folder(&id)?,
        None => open_db()?,
    };
    let mut entry: Vec<MemoryEntry> = db.get_by_uuid_prefix(&uuid)?.into_iter().collect();
    db.mark_replies(&mut entry);
    Ok(entry.pop().map(|e| {
        let replies = e.replies;
        let newest_reply = db.newest_reply(&e.memory_uuid).ok().flatten()
            .map(|r| ReplyRef { uuid: r.memory_uuid, gist: r.gist, created_at: r.created_at });
        let (further_on, last_further_on) = db.further_on(&e.memory_uuid).ok().flatten()
            .map_or((0, None), |(n, r)| (n, Some(ReplyRef { uuid: r.memory_uuid, gist: r.gist, created_at: r.created_at })));
        let images = db
            .images_of(&e.memory_uuid)
            .unwrap_or_default()
            .into_iter()
            .map(|i| ImageRef {
                id: i.image_uuid.chars().take(8).collect(), width: i.width, height: i.height, bytes: i.bytes,
                unavailable: i.unavailable, replaced_at: i.replaced_at,
            })
            .collect();
        MemoryDetail { images, replies, newest_reply, further_on, last_further_on, ..map_detail(e) }
    }))
}

/// One image, as a `data:` address the page can show. The bytes never leave the
/// folder's file except into the window.
#[tauri::command]
fn get_image(id: String, folder: Option<String>) -> Result<String, String> {
    let db = match folder {
        Some(f) => open_folder(&f)?,
        None => open_db()?,
    };
    let (info, data) = db.image(&id)?.ok_or_else(|| format!("No image {} in this folder.", id.to_uppercase()))?;
    if info.unavailable {
        return Err("This image is unavailable.".to_string());
    }
    Ok(geniuz::pictures::data_url(&info.media_type, &data))
}

#[tauri::command]
fn get_thread_chain(uuid: String, limit: Option<u32>, folder: Option<String>) -> Result<Vec<RecentMemory>, String> {
    let db = open_found(|| named_or_shown(folder.as_deref()))?;
    // thread_in, not the memory_chains view: the view loses a thread whose
    // root names a parent that is not in this store.
    let mut thread = db.thread_in(&uuid, &geniuz::window::Window::all(), limit.unwrap_or(100) as usize)?;
    db.fill_words(&mut thread.entries)?;
    db.mark_images(&mut thread.entries);
    Ok(thread.entries.into_iter().map(map_recent).collect())
}

/// How many Geniuz servers AI apps are running, and how many are of the Geniuz from
/// before the last update. Off the main thread: it asks the system for its programs.
#[tauri::command]
async fn servers_running() -> Result<ServersRunning, String> {
    let now = geniuz::folders::servers_running()?;
    let late = now.late.into_iter().map(|l| LateApp { app: l.app, opened: l.opened, updated: l.updated }).collect();
    Ok(ServersRunning { servers: now.servers, late, command: older_command_here() })
}

#[derive(Serialize)]
struct ServersRunning {
    #[serde(flatten)]
    servers: geniuz::folders::Servers,
    late: Vec<LateApp>,
    /// The version of the `geniuz` command, where that is older than this window. AI apps
    /// run the command, and on Linux it and the window are installed each by itself.
    command: Option<String>,
}

/// The model that search by meaning needs: here, on its way, or not. A memory is kept and
/// found by its words without it, so the page only says so.
#[derive(Serialize)]
struct SearchModel {
    /// "ready", "fetching", "missing" or "failed" (frontend/src/modelNote.js). Ready, too,
    /// where nothing is to be said: the engine can't run here, or a service stands in.
    state: &'static str,
    /// A service the person set up does its work, since the model couldn't be had.
    stands_in: bool,
    /// What there is to fetch, once.
    bytes: u64,
}

/// The two files, as the engine pins them (its own numbers are not to be had from here).
const MODEL_BYTES: u64 = 127_493_916;

/// Asked as the window opens and for as long as the model isn't here: so this is where a
/// download that was cut short, or failed a while ago, begins again by itself, and where it
/// is seen that the model has come.
#[tauri::command(async)]
fn search_model() -> SearchModel {
    if !geniuz::embedding::waiting_for_model() {
        // Another program may have fetched it, and knows only the folders it was kept to by.
        if has_come(&WAS_AWAY, geniuz::embedding::model_is_here()) {
            std::thread::spawn(|| {
                while geniuz::later::is_running() {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
                backfill_in_background(&Registry::from_env());
            });
        }
        return SearchModel { state: "ready", stands_in: false, bytes: MODEL_BYTES };
    }
    WAS_AWAY.store(true, std::sync::atomic::Ordering::SeqCst);
    let dir = std::env::var_os("GENIUZ_MODELS_PATH").map(std::path::PathBuf::from).unwrap_or_else(|| geniuz::data_dir().join("models"));
    let left = on_its_way(&dir);
    let resting = geniuz::later::resting() || (left == "failed" && geniuz::embedding::fetch_failed_lately());
    let state = how_the_model_is(left, geniuz::later::is_running(), resting, begin_again);
    // The built-in model comes first. A service the person set up stands in only once it is
    // known that the model can't be had (`create_backend` tells), and tries go on beside it.
    let chosen = ["GENIUZ_EMBED_URL", "GENIUZ_EMBED_MODEL"].iter().any(|v| std::env::var_os(v).is_some());
    let stands_in = chosen && geniuz::embedding::create_backend().is_ok();
    SearchModel { state: if stands_in { "ready" } else { state }, stands_in, bytes: MODEL_BYTES }
}

/// Whether the model wasn't here when it was last asked about.
static WAS_AWAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the model has come since it was last asked about: true once, and then every
/// folder's waiting memories are given their vectors, as when a window opens. This
/// program's own fetch, if it made one, fills in what it knows of first.
fn has_come(was_away: &std::sync::atomic::AtomicBool, here: bool) -> bool {
    here && was_away.swap(false, std::sync::atomic::Ordering::SeqCst)
}

/// How the model is, by what a fetch left beside its files (`left`, see `on_its_way`), whether this
/// program is fetching it, and whether the last try failed too short a while ago for
/// another. Only where none of that settles it is one begun, for which folders are looked
/// through: `begin` is told whether the model has been wanted before, and says whether a
/// fetch is under way then, or None where nothing asked for one.
fn how_the_model_is(left: &'static str, running: bool, resting: bool, begin: impl FnOnce(bool) -> Option<bool>) -> &'static str {
    if left == "fetching" || running {
        return "fetching";
    }
    if resting {
        return "failed";
    }
    match begin(left == "failed") {
        Some(true) => "fetching",
        Some(false) => "failed",
        None => left,
    }
}

/// When the folders were last looked through for memories that wait: every folder's file is
/// opened for it, and the page can ask every few seconds.
static LOOKED_THROUGH: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

fn begin_again(wanted_before: bool) -> Option<bool> {
    let mut last = LOOKED_THROUGH.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(30)) {
        return None;
    }
    *last = Some(std::time::Instant::now());
    begin_for(&folders_waiting(), wanted_before, geniuz::later::when_the_model_is_here)
}

/// The files of the folders that hold memories without a vector: once the model is here,
/// each is filled in.
fn folders_waiting() -> Vec<String> {
    folders_now(&Registry::from_env()).iter()
        .map(|f| f.db_path.to_string_lossy().into_owned())
        .filter(|p| DatabaseManager::open_existing(p).and_then(|db| db.unembedded_count()).is_ok_and(|n| n > 0))
        .collect()
}

/// Have the model fetched for the folders that wait for it, and with `again` even for none:
/// it was wanted before, by a search perhaps. Whether a fetch is under way then, by `fetch`'s
/// own word; None where there was nothing to ask it for.
fn begin_for(waiting: &[String], again: bool, fetch: impl Fn(Option<&str>) -> bool) -> Option<bool> {
    if waiting.is_empty() {
        return again.then(|| fetch(None));
    }
    Some(waiting.iter().map(|p| fetch(Some(p))).fold(false, |any, now| any || now))
}

/// How a model that isn't in `dir` yet is getting on, by what the engine (src/embedding.rs)
/// leaves there: a file it holds locked for as long as it downloads, and a note where the
/// last try failed.
fn on_its_way(dir: &std::path::Path) -> &'static str {
    let held = std::fs::File::open(dir.join("download.lock")).is_ok_and(|f| matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock)));
    if held {
        "fetching"
    } else if dir.join("fetch.failed").exists() {
        "failed"
    } else {
        "missing"
    }
}

/// The other computer that what is kept and looked for goes to, while the built-in model
/// can't be had, where the person set one up for it (GENIUZ_EMBED_URL): the page that says nothing
/// leaves this computer must not deny it. Only its name: an address can carry a password.
#[tauri::command]
fn embeds_elsewhere() -> Option<String> {
    elsewhere(&std::env::var("GENIUZ_EMBED_URL").ok()?)
}

fn elsewhere(url: &str) -> Option<String> {
    let url = tauri::Url::parse(url.trim()).ok()?;
    let host = url.host_str()?;
    let here = host == "localhost" || host.ends_with(".localhost") || host.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback());
    (!here).then(|| host.to_string())
}

/// When an app that is on the older Geniuz was opened, and when Geniuz was updated, in
/// seconds since 1970. Only where both are known.
#[derive(Serialize)]
struct LateApp {
    app: String,
    opened: i64,
    updated: i64,
}

/// Only on Linux: a Mac's command is the app's own, and Windows installs the two together.
fn older_command_here() -> Option<String> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let command = geniuz::data_dir().join("bin").join("geniuz");
    older_command(&said_within(&command, std::time::Duration::from_secs(3))?, env!("CARGO_PKG_VERSION"))
}

/// What `<command> --version` says, or nothing where it hasn't ended in time: Status
/// waits for it, and must not wait for good.
fn said_within(command: &std::path::Path, limit: std::time::Duration) -> Option<String> {
    use std::io::{BufRead, Read};
    let mut child = std::process::Command::new(command)
        .arg("--version")
        // From an AppImage this window has libraries of its own to look in first.
        .env_remove("LD_LIBRARY_PATH")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let end = std::time::Instant::now() + limit;
    // Read beside the wait, and only the line: a program left behind can hold the output
    // open for as long as it runs, whether or not anything was said.
    let out = child.stdout.take();
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut said = String::new();
        let read = out.map(|o| std::io::BufReader::new(o.take(4096)).read_line(&mut said));
        let _ = tell.send(matches!(read, Some(Ok(_))).then_some(said));
    });
    let said = told.recv_timeout(limit).ok().flatten();
    while child.try_wait().ok()?.is_none() {
        if std::time::Instant::now() >= end {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    said
}

/// "geniuz 5.3.0", as `geniuz --version` says it, where that is older than `window`.
fn older_command(said: &str, window: &str) -> Option<String> {
    let version = said.trim().strip_prefix("geniuz ")?.trim();
    (version.starts_with(|c: char| c.is_ascii_digit()) && version_newer(window, version)).then(|| version.to_string())
}

/// Whether Claude Desktop is connected, asked by itself: that needs no folder, and before
/// there is one it is the first thing to know.
#[tauri::command(async)]
fn claude_desktop() -> ClaudeDesktop {
    let config_path = geniuz::claude_desktop_config_path();
    let (claude_desktop_configured, claude_desktop_has_geniuz, claude_desktop_home, claude_desktop_config_path) =
        match &config_path {
            Some(p) => {
                let exists = p.exists();
                let (has_geniuz, home) = std::fs::read_to_string(p)
                    .ok()
                    .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                    .map(|v| claude_entry(&v))
                    .unwrap_or((false, None));
                // An entry that names no data location uses the usual one: worth saying when
                // this window is on another.
                let usual = geniuz::default_data_dir();
                let home = home.or_else(|| (has_geniuz && usual != geniuz::data_dir()).then(|| usual.to_string_lossy().into_owned()));
                (exists, has_geniuz, home, Some(p.to_string_lossy().into_owned()))
            }
            None => (false, false, None, None),
        };
    ClaudeDesktop { claude_desktop_configured, claude_desktop_has_geniuz, claude_desktop_config_path, claude_desktop_home }
}

/// Off the main thread: the window asks now and then by itself, for the mark beside Status,
/// and every file under the data directory is looked at.
#[tauri::command(async)]
fn get_status() -> Result<StatusReport, String> {
    let db = open_db()?;
    let memory_count = db.count()?;
    let embedding_count = db.embedding_count()?;
    let indexed_pct = if memory_count == 0 {
        0.0
    } else {
        (embedding_count as f64 / memory_count as f64) * 100.0
    };
    // Only `geniuz backfill` records the model; memories embedded as they were kept
    // never did, so every folder but the first showed "—" with a warning while search
    // worked (12 Nov 2026). The model searches use is this build's, so name it.
    let embedding_model = db
        .get_embedding_model()
        .ok()
        .flatten()
        .or_else(|| (embedding_count > 0).then(|| geniuz::embedding::model_id().to_string()));
    let data_dir = geniuz::data_dir().to_string_lossy().into_owned();
    let data_dir_bytes = dir_size(&geniuz::data_dir()).unwrap_or(0);

    let models_bytes = dir_size(&geniuz::data_dir().join("models")).unwrap_or(0);

    Ok(StatusReport {
        memory_count,
        embedding_count,
        indexed_pct,
        embedding_model,
        data_dir,
        data_dir_bytes,
        models_bytes,
        claude: claude_desktop(),
        replaced_since_start: replaced_since_start(),
    })
}

/// A settings file that exists but can't be read is reported, with its path, as the
/// command line reports it: shown as the defaults, it would pass for the person's settings.
#[tauri::command]
fn get_settings() -> Result<Settings, String> {
    Settings::load_strict()
}

#[tauri::command]
fn update_settings(patch: SettingsPatch) -> Result<Settings, String> {
    // A settings.json that exists but can't be read is not saved over, as the command
    // line, the tray and the menu bar also refuse.
    let now = Settings::load_strict()?;
    // Only what the page changed is written, over the file as it is now: a change made
    // elsewhere since the page read it (`geniuz settings set`, a hand edit) stays.
    let next = match &patch.loaded {
        Some(loaded) => changed_onto(now, loaded, &patch.settings)?,
        None => patch.settings,
    };
    next.save()?;
    Ok(Settings::load())
}

/// `now`, with each field that differs between `loaded` and `edited` set as `edited` has it.
fn changed_onto(now: Settings, loaded: &Settings, edited: &Settings) -> Result<Settings, String> {
    let fields = |s: &Settings| match serde_json::to_value(s) {
        Ok(serde_json::Value::Object(m)) => Ok(m),
        _ => Err("The settings couldn't be read as fields.".to_string()),
    };
    let (mut out, before, after) = (fields(&now)?, fields(loaded)?, fields(edited)?);
    for (key, value) in after {
        if before.get(&key) != Some(&value) {
            out.insert(key, value);
        }
    }
    serde_json::from_value(serde_json::Value::Object(out)).map_err(|e| format!("The settings couldn't be saved: {}", e))
}

/// Export one folder as a single complete file: the folder named, else the one
/// this window shows.
#[tauri::command]
fn export_memory_db_to(target_path: String, folder: Option<String>) -> Result<u64, String> {
    let source = match folder.as_deref().map(str::trim).filter(|f| !f.is_empty()) {
        Some(q) => find_folder(&Registry::from_env(), q)?.db_path,
        None => std::path::PathBuf::from(db_path()?),
    };
    geniuz::folders::backup_to(&source, std::path::Path::new(&target_path))
}

/// A folder's size on disk: its memory.db and the -wal beside it.
#[tauri::command]
fn folder_disk_bytes(folder: String) -> Result<u64, String> {
    let db = find_folder(&Registry::from_env(), &folder)?.db_path;
    let size = |p: std::path::PathBuf| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    Ok(size(db.clone()) + size(db.with_extension("db-wal")))
}

#[derive(Serialize)]
struct FolderRow {
    id: String,
    uuid: String,
    name: String,
    description: String,
    /// One emoji its writer chose, or empty.
    face: String,
    /// The colour of its face, by name (one of the core's `TINTS`), or empty.
    tint: String,
    memories: i64,
    last_written: Option<String>,
    location: String,
    /// The folder this window shows.
    current: bool,
    /// The first folder lives beside the others, so it stays where it is.
    fixed: bool,
    pinned: bool,
    /// "agents" when the folder sits in a directory named agents (each agent's
    /// own home), "folders" otherwise. Where a folder lives says what it is;
    /// nothing in it is read to decide.
    tree: &'static str,
}

#[derive(Serialize)]
struct FolderList {
    folders: Vec<FolderRow>,
    archived: Vec<FolderRow>,
    blocked: usize,
    unavailable: usize,
    /// There and can't be opened: damaged, unreadable, or from before Geniuz 4.0.
    unusable: usize,
}

fn folder_row(f: &Folder, current: Option<&str>, pinned: bool, seen: &mut Remembered) -> FolderRow {
    let canonical = |p: &std::path::Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let (memories, last_written) = seen.stats(f).unwrap_or((0, None));
    let dir = f.db_path.parent().unwrap_or(&f.db_path);
    FolderRow {
        id: f.short_id(),
        uuid: f.uuid.clone(),
        name: f.name.clone(),
        description: f.description.clone(),
        face: f.face.clone(),
        tint: f.tint.clone(),
        memories,
        last_written,
        location: dir.to_string_lossy().into_owned(),
        current: current.is_some_and(|c| c.eq_ignore_ascii_case(&f.uuid)),
        fixed: canonical(dir) == canonical(&geniuz::data_dir()),
        pinned,
        tree: tree_of(dir),
    }
}

/// Which tree a folder's directory belongs to (see FolderRow::tree).
fn tree_of(dir: &std::path::Path) -> &'static str {
    let parent = dir.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_lowercase());
    if parent.as_deref() == Some("agents") { "agents" } else { "folders" }
}

#[tauri::command]
fn list_folders() -> FolderList {
    let reg = Registry::from_env();
    let shown = shown_uuid(&reg);
    folder_list(&reg, shown.as_deref())
}

/// What the folder list last read from each folder's file. The page asks for the list
/// every 15 seconds while the window is open and visible, and opening a folder's file
/// rewrites the index beside it even to read it: with a few hundred folders that was
/// more than a megabyte written a second by a window nobody was touching. With this
/// a file is opened again only when it may have changed, and every file once in 15
/// minutes: see `geniuz::folders::Remembered`.
static REMEMBERED: std::sync::Mutex<Option<Remembered>> = std::sync::Mutex::new(None);

/// The list, with `current` marking exactly this folder.
fn folder_list(reg: &Registry, current: Option<&str>) -> FolderList {
    let mut kept = REMEMBERED.lock().unwrap_or_else(|e| e.into_inner());
    let seen = kept.get_or_insert_with(Remembered::default);
    let scan = reg.scan_remembering(seen);
    let pins = reg.pinned();
    let folders = scan
        .folders
        .iter()
        .map(|f| folder_row(f, current, pins.iter().any(|p| p.eq_ignore_ascii_case(&f.uuid)), seen))
        .collect();
    let archived = reg.archived_remembering(seen);
    FolderList {
        folders,
        archived: archived.iter().map(|f| folder_row(f, None, false, seen)).collect(),
        blocked: scan.blocked.len(),
        // A first folder with a problem is among these too, and is counted with those below.
        unavailable: (scan.unavailable.len() + scan.pending_moves.len()).saturating_sub(usize::from(scan.first_folder_problem.is_some())),
        unusable: scan.unreadable.len() + scan.old_format.len() + usize::from(scan.first_folder_problem.is_some()),
    }
}

/// Called once per page load: show the folder chosen in this window, else My
/// memory, and stay with it.
#[tauri::command]
fn bind_current_folder() -> Result<FolderList, String> {
    let reg = Registry::from_env();
    let viewed = VIEW.lock().ok().and_then(|v| v.clone()).and_then(|u| find_folder(&reg, &u).ok()).map(|f| f.uuid);
    if let Some(uuid) = viewed {
        let mut slot = SHOWN.lock().map_err(|_| "The app is in a bad state.".to_string())?;
        *slot = Shown::Folder(uuid.clone());
        return Ok(folder_list(&reg, Some(&uuid)));
    }
    // One decision: what's bound is exactly what the page is told it's showing.
    let chosen = first_uuid(&reg);
    let mut slot = SHOWN.lock().map_err(|_| "The app is in a bad state.".to_string())?;
    match chosen {
        Ok(uuid) => {
            *slot = Shown::Folder(uuid.clone());
            // Replace, not keep: a viewed folder that vanished must not pull the window
            // back when it returns.
            if let Ok(mut v) = VIEW.lock() { *v = Some(uuid.clone()); }
            Ok(folder_list(&reg, Some(&uuid)))
        }
        Err(why) => {
            *slot = Shown::Failed(why.clone());
            Err(why)
        }
    }
}

/// Show this folder in this window. Changes nothing anywhere else.
#[tauri::command]
fn view_folder(uuid: String) -> Result<(), String> {
    let f = find_folder(&Registry::from_env(), &uuid)?;
    *VIEW.lock().map_err(|_| "The app is in a bad state.".to_string())? = Some(f.uuid);
    Ok(())
}

/// A new folder opens in this window.
#[tauri::command]
fn create_folder(name: String, description: String) -> Result<(), String> {
    let reg = Registry::from_env();
    let f = reg.create(&name, &description, None)?;
    *VIEW.lock().map_err(|_| "The app is in a bad state.".to_string())? = Some(f.uuid);
    Ok(())
}

#[tauri::command]
fn update_folder(uuid: String, name: String, description: String) -> Result<(), String> {
    let reg = Registry::from_env();
    let f = find_folder(&reg, &uuid)?;
    if f.name != name.trim() {
        reg.rename(&uuid, &name)?;
    }
    if f.description != description.trim() {
        reg.describe(&uuid, &description)?;
    }
    Ok(())
}

#[tauri::command]
fn add_folders(path: String) -> Result<usize, String> {
    Registry::from_env()
        .add(std::path::Path::new(&path))
        .map(|found| found.len())
}

#[tauri::command]
fn move_folder(uuid: String, to: String) -> Result<Option<String>, String> {
    Registry::from_env()
        .relocate(&uuid, std::path::Path::new(&to))
        .map(|m| m.left_behind.map(|p| p.to_string_lossy().into_owned()))
}

#[tauri::command]
fn archive_folder(uuid: String) -> Result<String, String> {
    Registry::from_env()
        .archive(&uuid)
        .map(|p| p.to_string_lossy().into_owned())
}

/// The faces laid out to choose from in the window, and the colours.
#[tauri::command]
fn face_choices() -> faces::FaceChoices {
    faces::choices()
}

/// A face and its colour.
#[derive(Serialize, Clone)]
struct Look {
    face: String,
    tint: String,
}

/// Give a folder a face, a colour, or both: what is left out stays as it is, and an
/// empty one clears it. Answers the folder list, so the page shows what the folder now
/// holds and not what it asked for.
#[tauri::command]
fn set_folder_look(uuid: String, face: Option<String>, tint: Option<String>) -> Result<FolderList, String> {
    let reg = Registry::from_env();
    reg.set_look(&uuid, face.as_deref(), tint.as_deref())?;
    let shown = shown_uuid(&reg);
    Ok(folder_list(&reg, shown.as_deref()))
}

/// The order last worked out for a folder, by its ID, name and description: asking
/// again for the next one doesn't load the search model again.
static PICKED: std::sync::Mutex<Option<(String, Vec<usize>)>> = std::sync::Mutex::new(None);

/// A face and colour picked for a folder from what it is for: the `nth` best (0 is the
/// best), so that asking again offers another. Changes nothing. Off the main thread:
/// the first time, the search model is loaded, which takes a moment. The model is
/// never fetched for this: without it, the folder's words choose.
#[tauri::command(async)]
fn pick_folder_look(uuid: String, nth: u32) -> Result<Look, String> {
    let f = find_folder(&Registry::from_env(), &uuid)?;
    let key = format!("{}\n{}\n{}", f.uuid, f.name, f.description);
    let kept = PICKED.lock().unwrap_or_else(|e| e.into_inner()).clone().filter(|(k, _)| *k == key);
    let order = match kept {
        Some((_, order)) => order,
        None => {
            let model = geniuz::embedding::create_backend_without_download().ok();
            let order = faces::ranked(&f.name, &f.description, &f.uuid, model.as_deref());
            *PICKED.lock().unwrap_or_else(|e| e.into_inner()) = Some((key, order.clone()));
            order
        }
    };
    let (face, tint, _) = faces::all()[order[nth as usize % order.len()]];
    Ok(Look { face: face.into(), tint: tint.into() })
}

/// Where an address points, so a click on one can open it from anywhere.
#[tauri::command]
fn resolve_address(address: String) -> Option<PointerTarget> {
    let (folder, memory) = geniuz::folders::parse_address(&address)?;
    let f = find_folder(&Registry::from_env(), &folder).ok()?;
    let db = DatabaseManager::open_existing(&f.db_path.to_string_lossy()).ok()?;
    let here = db.get_by_uuid_prefix(&memory).ok().flatten()?;
    Some(PointerTarget { folder: f.uuid, uuid: here.memory_uuid })
}

// ---- Keyboard shortcuts ----
//
// Their own file, not settings.json: the menubar app rewrites that file from a
// fixed list of fields, so anything else in it would be lost.

/// Every action with a shortcut: menu ID, what it's called, and its default.
const SHORTCUTS: [(&str, &str, &str); 13] = [
    ("menu_keep", "Keep", "CmdOrCtrl+N"),
    ("menu_find", "Find", "CmdOrCtrl+K"),
    ("menu_lately", "Lately", "CmdOrCtrl+L"),
    ("menu_recent", "Memories", "CmdOrCtrl+0"),
    ("menu_new_folder", "New folder", "CmdOrCtrl+Shift+N"),
    ("menu_sidebar", "Toggle sidebar", "CmdOrCtrl+B"),
    ("menu_status", "Status", "CmdOrCtrl+Shift+S"),
    ("menu_settings", "Settings", "CmdOrCtrl+,"),
    ("menu_export", "Export this folder", "CmdOrCtrl+Shift+E"),
    ("menu_refresh", "Refresh", "CmdOrCtrl+R"),
    ("menu_text_bigger", "Bigger text", "CmdOrCtrl+="),
    ("menu_text_smaller", "Smaller text", "CmdOrCtrl+-"),
    // Not CmdOrCtrl+0, which already opens Memories.
    ("menu_text_default", "Default text size", "CmdOrCtrl+Shift+0"),
];

// ---- Text size ---------------------------------------------------------------
// The whole window is scaled, as a browser's zoom does, so every piece of text
// grows together. The choice is kept in its own file, for the reason above.

const TEXT_SIZES: [f64; 9] = [0.8, 0.9, 1.0, 1.1, 1.25, 1.4, 1.6, 1.8, 2.0];

fn text_size_path() -> std::path::PathBuf {
    geniuz::data_dir().join("text-size")
}

/// The saved scale, or 1.0. Anything unreadable or out of range counts as 1.0.
fn saved_text_size() -> f64 {
    std::fs::read_to_string(text_size_path())
        .ok()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|z| (TEXT_SIZES[0]..=TEXT_SIZES[TEXT_SIZES.len() - 1]).contains(z))
        .unwrap_or(1.0)
}

/// The next size up or down from `now`, stopping at the ends.
fn step_text_size(now: f64, bigger: bool) -> f64 {
    let at = TEXT_SIZES.iter().position(|z| (z - now).abs() < 0.001);
    match (at, bigger) {
        (Some(i), true) => TEXT_SIZES[(i + 1).min(TEXT_SIZES.len() - 1)],
        (Some(i), false) => TEXT_SIZES[i.saturating_sub(1)],
        // A saved value that isn't one of the steps: move to the nearest step that way.
        (None, true) => TEXT_SIZES.iter().copied().find(|z| *z > now).unwrap_or(now),
        (None, false) => TEXT_SIZES.iter().rev().copied().find(|z| *z < now).unwrap_or(now),
    }
}

/// Apply a menu choice to the window and remember it.
fn change_text_size(app: &tauri::AppHandle, id: &str) {
    use tauri::Manager;
    let now = saved_text_size();
    let next = match id {
        "menu_text_bigger" => step_text_size(now, true),
        "menu_text_smaller" => step_text_size(now, false),
        _ => 1.0,
    };
    if let Some(window) = app.get_webview_window("main") {
        if let Err(e) = window.set_zoom(next) {
            eprintln!("[geniuz] text size not changed: {e}");
            return;
        }
    }
    if let Err(e) = std::fs::write(text_size_path(), next.to_string()) {
        eprintln!("[geniuz] text size not saved: {e}");
    }
}

fn shortcuts_path() -> std::path::PathBuf {
    geniuz::data_dir().join("shortcuts.json")
}

fn saved_shortcuts() -> std::collections::HashMap<String, String> {
    std::fs::read_to_string(shortcuts_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// The keys for this action, or none if the person cleared them. An action nobody
/// has set keys for has its default, unless the person gave those keys to another
/// action: an action that arrives with a new version (Lately, in 5.4.0) must not take
/// keys already in use, which would put two menu items on one key without a word.
/// It then has none, and the shortcuts list shows it so.
fn shortcut_for(saved: &std::collections::HashMap<String, String>, id: &str) -> Option<String> {
    let default = SHORTCUTS.iter().find(|s| s.0 == id).map(|s| s.2.to_string());
    match saved.get(id) {
        Some(keys) if keys.is_empty() => None,
        Some(keys) => Some(keys.clone()),
        None => default.filter(|d| !saved.iter().any(|(other, keys)| other != id && keys.eq_ignore_ascii_case(d))),
    }
}

#[derive(Serialize)]
struct ShortcutRow {
    id: String,
    label: String,
    keys: String,
    default_keys: String,
}

#[tauri::command]
fn get_shortcuts() -> Vec<ShortcutRow> {
    let saved = saved_shortcuts();
    SHORTCUTS
        .iter()
        .map(|(id, label, default)| ShortcutRow {
            id: id.to_string(),
            label: label.to_string(),
            keys: shortcut_for(&saved, id).unwrap_or_default(),
            default_keys: default.to_string(),
        })
        .collect()
}

/// Save one action's keys, and show them in the menu at once. Empty clears them.
/// Refused, with nothing changed, if another action has them or they aren't keys
/// the menu can use.
#[tauri::command]
fn set_shortcut(app: tauri::AppHandle, id: String, keys: String) -> Result<(), String> {
    if !SHORTCUTS.iter().any(|s| s.0 == id) {
        return Err("That isn't an action with a shortcut.".to_string());
    }
    let mut saved = saved_shortcuts();
    if !keys.is_empty() {
        let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        for (other, label, _) in SHORTCUTS {
            if other != id && shortcut_for(&saved, other).is_some_and(|k| same(&k, &keys)) {
                return Err(format!("{} already uses those keys.", label));
            }
        }
        if (1..=9).any(|n| same(&keys, &format!("CmdOrCtrl+{}", n))) {
            return Err("Those keys switch to your first nine folders.".to_string());
        }
    }
    let before = saved.clone();
    saved.insert(id, keys);
    let write = |map: &std::collections::HashMap<String, String>| -> Result<(), String> {
        let body = serde_json::to_string_pretty(map).map_err(|e| e.to_string())?;
        std::fs::write(shortcuts_path(), body).map_err(|e| format!("Couldn't save: {}", e))
    };
    write(&saved)?;
    match build_menu(&app, true) {
        Ok(menu) => app.set_menu(menu).map(|_| ()).map_err(|e| e.to_string()),
        Err(_) => {
            let _ = write(&before);
            Err("The menu can't use those keys. Try another combination.".to_string())
        }
    }
}

/// Rebuild the menu, for a change in the folders. While recording a new shortcut
/// the menu goes without any, or it would act on the keys being recorded.
#[tauri::command]
fn refresh_menu(app: tauri::AppHandle, shortcuts: bool) -> Result<(), String> {
    let menu = build_menu(&app, shortcuts).map_err(|e| e.to_string())?;
    app.set_menu(menu).map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
fn restore_folder(uuid: String) -> Result<(), String> {
    Registry::from_env().restore(&uuid).map(|_| ())
}

#[tauri::command]
fn get_data_dir() -> String {
    geniuz::data_dir().to_string_lossy().into_owned()
}

/// Whether `asked` (already canonical) is Geniuz's home or the directory of one of
/// its folders' databases. Hidden or not makes no difference.
fn is_geniuz_dir(asked: &std::path::Path, home: &std::path::Path, dbs: &[std::path::PathBuf]) -> bool {
    let same = |p: &std::path::Path| std::fs::canonicalize(p).map(|c| c == asked).unwrap_or(false);
    same(home) || dbs.iter().any(|db| db.parent().is_some_and(|d| same(d)))
}

/// Open a Geniuz folder's directory in the file manager. Done here, not through
/// the opener plugin's page-side command: that one is scoped to $HOME/**, a glob
/// that skips hidden directories, so a folder kept under any dot-directory but
/// ~/.geniuz was refused ("unable to open path", Jack, 12 Nov 2026). Only a
/// directory Geniuz itself knows is opened: its home, or one holding a folder.
#[tauri::command]
fn open_folder_dir(app: tauri::AppHandle, path: String) -> Result<(), String> {
    let asked = std::fs::canonicalize(&path).map_err(|_| format!("That folder isn't there any more: {path}"))?;
    let dbs: Vec<std::path::PathBuf> = folders_now(&Registry::from_env()).into_iter().map(|f| f.db_path).collect();
    if !is_geniuz_dir(&asked, &geniuz::data_dir(), &dbs) {
        return Err(format!("Not a Geniuz folder: {path}"));
    }
    use tauri_plugin_opener::OpenerExt;
    app.opener().open_path(asked.to_string_lossy(), None::<&str>).map_err(|e| format!("Couldn't open {path}: {e}"))
}

// -------------------------------------------------------------------------
// Helpers
// -------------------------------------------------------------------------

// No category is read out of a gist. Meaning is the writer's, in the words,
// and the app shows the gist whole.

fn map_recent(e: MemoryEntry) -> RecentMemory {
    RecentMemory {
        uuid: e.memory_uuid,
        gist: e.gist,
        content: e.content,
        created_at: e.created_at,
        parent_uuid: e.parent_uuid,
        folder: None,
        folder_name: None,
        images: e.images.len(),
        image_ids: e.images,
    }
}

fn map_detail(e: MemoryEntry) -> MemoryDetail {
    MemoryDetail {
        uuid: e.memory_uuid,
        gist: e.gist,
        content: e.content,
        created_at: e.created_at,
        parent_uuid: e.parent_uuid,
        images: Vec::new(),
        replies: 0,
        newest_reply: None,
        further_on: 0,
        last_further_on: None,
    }
}

fn dir_size(path: &std::path::Path) -> std::io::Result<u64> {
    let mut total = 0;
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        let meta = entry.metadata()?;
        if meta.is_file() {
            total += meta.len();
        } else if meta.is_dir() {
            total += dir_size(&entry.path()).unwrap_or(0);
        }
    }
    Ok(total)
}

// Build the native macOS / Windows / Linux menu bar.
// Menu items with `id` emit menu events that the frontend listens for via
// `tauri::Emitter`-relayed window events ("menu:<id>"). Predefined items
// (undo/redo/cut/copy/paste/etc.) work without any wiring.
fn build_menu(app: &tauri::AppHandle, shortcuts: bool) -> tauri::Result<Menu<tauri::Wry>> {
    let saved = saved_shortcuts();
    let keys = |id: &str| if shortcuts { shortcut_for(&saved, id) } else { None };
    let item = |id: &str, label: &str| MenuItem::with_id(app, id, label, true, keys(id));

    let mi_keep = item("menu_keep", "Keep…")?;
    let mi_find = item("menu_find", "Find…")?;
    let mi_lately = item("menu_lately", "Lately")?;
    let mi_recent = item("menu_recent", "Memories")?;
    let mi_status = item("menu_status", "Status")?;
    let mi_settings = item("menu_settings", "Settings…")?;
    let mi_export = item("menu_export", "Export This Folder…")?;

    let file_menu = Submenu::with_items(
        app,
        "File",
        true,
        &[
            &mi_keep,
            &mi_find,
            &mi_lately,
            &mi_recent,
            &mi_status,
            &PredefinedMenuItem::separator(app)?,
            &mi_settings,
            &mi_export,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::close_window(app, Some("Close"))?,
        ],
    )?;
    // On Windows and Linux, Close hides the window to the tray and the app keeps
    // running, so the window needs its own way to quit (Jack, 12 Nov 2026: quitting
    // from the dock left the tray icon behind). A plain item: the built-in Quit is
    // dropped on Linux. The Mac has Quit in the app menu.
    #[cfg(not(target_os = "macos"))]
    {
        file_menu.append(&PredefinedMenuItem::separator(app)?)?;
        file_menu.append(&MenuItem::with_id(app, "menu_quit", "Quit Geniuz", true, None::<&str>)?)?;
    }

    // Folders: by name, as the menu app has them, with the first nine a keystroke away.
    let list = list_folders();
    let folders_menu = Submenu::new(app, "Folders", true)?;
    folders_menu.append(&item("menu_new_folder", "New Folder…")?)?;
    folders_menu.append(&MenuItem::with_id(app, "menu_archived", "Archived", true, None::<&str>)?)?;
    folders_menu.append(&PredefinedMenuItem::separator(app)?)?;
    // With many folders a menu of all of them is a wall: show the one on screen,
    // and the week's (newest first, up to ten), then All Folders….
    const MENU_ALL_UP_TO: usize = 20;
    let shown: Vec<&FolderRow> = if list.folders.len() <= MENU_ALL_UP_TO {
        let mut all: Vec<&FolderRow> = list.folders.iter().collect();
        all.sort_by_key(|f| f.name.to_lowercase());
        all
    } else {
        let week_ago = (chrono::Utc::now() - chrono::Duration::days(7)).format("%Y-%m-%d %H:%M:%S").to_string();
        let mut recent: Vec<&FolderRow> = list.folders.iter()
            .filter(|f| f.last_written.as_deref().is_some_and(|w| w > week_ago.as_str()))
            .collect();
        recent.sort_by(|a, b| b.last_written.cmp(&a.last_written));
        let mut out: Vec<&FolderRow> = Vec::new();
        // The folder on screen first (what this window shows), then recent.
        for f in list.folders.iter().filter(|f| f.current)
            .chain(recent.into_iter().take(10))
        {
            if !out.iter().any(|o| o.uuid == f.uuid) { out.push(f); }
        }
        out
    };
    for (i, f) in shown.iter().enumerate() {
        let accel = (shortcuts && i < 9).then(|| format!("CmdOrCtrl+{}", i + 1));
        let label = if f.current { format!("✓ {}", f.name) } else { f.name.clone() };
        folders_menu.append(&MenuItem::with_id(app, format!("menu_folder:{}", f.uuid), label, true, accel)?)?;
    }
    if shown.len() < list.folders.len() {
        folders_menu.append(&PredefinedMenuItem::separator(app)?)?;
        folders_menu.append(&MenuItem::with_id(app, "menu_all_folders", format!("All {} Folders…", list.folders.len()), true, None::<&str>)?)?;
    }

    let edit_menu = Submenu::with_items(
        app,
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(app, None)?,
            &PredefinedMenuItem::redo(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::cut(app, None)?,
            &PredefinedMenuItem::copy(app, None)?,
            &PredefinedMenuItem::paste(app, None)?,
            &PredefinedMenuItem::select_all(app, None)?,
        ],
    )?;

    let view_menu = Submenu::with_items(
        app,
        "View",
        true,
        &[
            &item("menu_sidebar", "Toggle Sidebar")?,
            &item("menu_refresh", "Refresh")?,
            &PredefinedMenuItem::separator(app)?,
            &item("menu_text_default", "Default Text Size")?,
            &item("menu_text_bigger", "Bigger")?,
            &item("menu_text_smaller", "Smaller")?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::fullscreen(app, None)?,
        ],
    )?;

    let window_menu = Submenu::with_items(
        app,
        "Window",
        true,
        &[
            &PredefinedMenuItem::minimize(app, None)?,
            &PredefinedMenuItem::maximize(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::close_window(app, Some("Close Window"))?,
        ],
    )?;

    let help_menu = Submenu::with_items(
        app,
        "Help",
        true,
        &[
            &MenuItem::with_id(app, "menu_shortcuts", "Keyboard Shortcuts", true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "menu_about", "About Geniuz", true, None::<&str>)?,
            &MenuItem::with_id(app, "menu_website", "Visit geniuz.life", true, None::<&str>)?,
        ],
    )?;

    Menu::with_items(
        app,
        &[&file_menu, &edit_menu, &folders_menu, &view_menu, &window_menu, &help_menu],
    )
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
/// Open a link from a memory in the viewer's browser. Only web addresses:
/// a memory is words someone wrote, and a click must never run anything
/// local.
#[tauri::command]
fn open_link(app: tauri::AppHandle, url: String) -> Result<(), String> {
    let u = url.trim();
    if !(u.starts_with("https://") || u.starts_with("http://")) {
        return Err("Only web links open from a memory.".into());
    }
    use tauri_plugin_opener::OpenerExt;
    app.opener().open_url(u, None::<&str>).map_err(|e| e.to_string())
}

/// Download, from the Status page: the same as the tray's. On Windows that is
/// the installer itself when it answers, and the latest release's page when it
/// doesn't; elsewhere the page. Off the caller's thread, since it asks GitHub.
#[tauri::command]
fn open_update() {
    std::thread::spawn(|| {
        let link = geniuz::update::link_to_open(&geniuz::update::download_link());
        if let Err(e) = geniuz::update::open(&link) {
            eprintln!("[geniuz] opening the update failed: {e}");
        }
    });
}

// Folders from before 5.1.6 have no vectors for their gists. Make them while the
// window is open, in every folder, without asking (Jack, 17 Nov 2026: with so few
// installs, just backfill). The model is loaded only if some folder needs it. With the
// built-in model only, and only where it is here: these are memories kept earlier, and as in
// the engine none of those is sent to an embedding service without being asked.
fn backfill_in_background(reg: &Registry) {
    geniuz::folders::backfill_all_with(reg, built_in);
}

fn built_in() -> Result<Box<dyn geniuz::embedding::EmbeddingBackend>, String> {
    if !geniuz::embedding::model_is_here() {
        return Err(geniuz::embedding::NOT_HERE_YET.to_string());
    }
    geniuz::embedding::create_backend().and_then(|b| if b.name() == "ollama" { Err("The built-in search model can't run here".to_string()) } else { Ok(b) })
}

pub fn run() {
    // As in the command-line program: what Geniuz writes is its owner's alone, and a data
    // directory left open by an earlier version is closed.
    geniuz::private::by_default();
    // In the throwaway copy that checks the search engine, this runs the check and exits.
    geniuz::engine::answer_check_if_asked();
    note_started_from();
    let context = tauri::generate_context!();
    // As in the command-line program: a GENIUZ_HOME that is not a full path is refused
    // before anything is read or written under whatever directory this started in.
    if let Some(why) = geniuz::data_dir_refused() {
        eprintln!("[geniuz] {}", why);
        refuse_in_a_dialog(context, why);
    }
    // The first search or keep after an install would otherwise hold the window while the
    // search engine is checked (a couple of seconds, more on a slow computer). Done here
    // on a thread of its own; a search that arrives meanwhile waits for this one's answer.
    std::thread::spawn(geniuz::embedding::check_engine_ahead);
    match geniuz::private::data_dir() {
        geniuz::private::Found::Tightened(n) => eprintln!("[geniuz] Your notes were readable by other users of this computer. They are now private to you ({} files and directories changed).", n),
        geniuz::private::Found::StillOpen(note) => eprintln!("[geniuz] {}", note),
        _ => {}
    }
    std::thread::spawn(|| {
        let reg = Registry::from_env();
        // A first folder from before 5.3.1 gets a directory of its own, once.
        geniuz::folders::say_moved(reg.move_first_by_itself(u64::MAX));
        backfill_in_background(&reg);
    });
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            // Re-launch attempt: focus the existing window instead of
            // spawning a new process. Fixes the "taskbar click opens
            // another dashboard window" bug on Windows.
            use tauri::Manager;
            if let Some(window) = app.get_webview_window("main") {
                bring_forward(&window);
            }
        }))
        // The plugin is used from Rust only (open_folder_dir, open_link). Its own script
        // for the page, which opens links through a command the page is not granted, is
        // left out: one thing fewer runs in the window.
        .plugin(tauri_plugin_opener::Builder::new().open_js_links_on_click(false).build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_deep_link::init())
        .invoke_handler(tauri::generate_handler![
            open_link,
            open_folder_dir,
            open_update,
            check_update_now,
            take_startup_nav,
            window_outdated,
            servers_running,
            search_model,
            claude_desktop,
            embeds_elsewhere,
            reopen_window,
            kept_by_day,
            kept_by_day_in,
            place_in_folder,
            kept_after,
            get_image,
            get_app_version,
            get_update,
            view_folder,
            remember_memory,
            get_folder_stats,
            get_recent_memories,
            get_activity,
            semantic_search,
            keyword_search,
            find,
            get_memory_detail,
            get_thread_chain,
            get_status,
            get_settings,
            update_settings,
            export_memory_db_to,
            folder_disk_bytes,
            get_data_dir,
            list_folders,
            recent_everywhere,
            face_choices,
            set_folder_look,
            pick_folder_look,
            bind_current_folder,
            create_folder,
            update_folder,
            add_folders,
            move_folder,
            archive_folder,
            restore_folder,
            resolve_address,
            get_shortcuts,
            set_shortcut,
            refresh_menu,
        ])
        .setup(|app| {
            let handle = app.handle();
            let menu = build_menu(handle, true)?;
            app.set_menu(menu)?;

            // A link naming a page: go there, now if the page is up, else when it asks.
            {
                use tauri::{Emitter, Manager};
                use tauri_plugin_deep_link::DeepLinkExt;
                let go = handle.clone();
                let arrive = move |url: &str| {
                    let Some(id) = nav_for_link(url) else { return };
                    let listening = PAGE_LISTENING.load(std::sync::atomic::Ordering::SeqCst);
                    if !listening {
                        if let Ok(mut pending) = PENDING_NAV.lock() {
                            *pending = Some(id.clone());
                        }
                    }
                    if let Some(window) = go.get_webview_window("main") {
                        bring_forward(&window);
                        if listening {
                            let _ = window.emit("tray-nav", id.as_str());
                        }
                    }
                };
                if let Ok(Some(urls)) = app.deep_link().get_current() {
                    urls.iter().for_each(|u| arrive(u.as_str()));
                }
                app.deep_link().on_open_url(move |event| event.urls().iter().for_each(|u| arrive(u.as_str())));
            }

            // The text size chosen last time.
            let size = saved_text_size();
            if (size - 1.0).abs() > 0.001 {
                use tauri::Manager;
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.set_zoom(size);
                }
            }

            // Native vibrancy — the window is `transparent: true` in
            // tauri.conf.json; here we ask the OS to fill the chrome with
            // its own translucent material. The dashboard then sits inside
            // the system aesthetic instead of asserting a solid colour.
            //
            // Best-effort: if the OS API isn't available (older macOS,
            // unsupported Windows build), we trace the error and continue —
            // the dashboard still works, it just paints with the body
            // background colour the frontend specifies.
            if let Some(window) = app.get_webview_window("main") {
                #[cfg(target_os = "macos")]
                {
                    use window_vibrancy::{apply_vibrancy, NSVisualEffectMaterial, NSVisualEffectState};
                    // Sidebar material — denser than HudWindow (which read as
                    // too transparent), lighter than Menu/Popover. Sits
                    // "between menubar glass and full-translucent window" —
                    // what Finder and Mail use for their navigation panes.
                    if let Err(e) = apply_vibrancy(
                        &window,
                        NSVisualEffectMaterial::Sidebar,
                        Some(NSVisualEffectState::Active),
                        None,
                    ) {
                        eprintln!("[geniuz] vibrancy not applied: {e}");
                    }
                }
                #[cfg(target_os = "windows")]
                {
                    use window_vibrancy::apply_acrylic;
                    if let Err(e) = apply_acrylic(&window, Some((18, 18, 18, 125))) {
                        eprintln!("[geniuz] acrylic not applied: {e}");
                    }
                }
                #[cfg(target_os = "linux")]
                {
                    // No native vibrancy backend on Linux. Paint a
                    // medium-light gray (~Mac sidebar material solid
                    // equivalent) so the alpha-blended surfaces and
                    // hairlines the design relies on have something to
                    // contrast against. Pure white would make 4%-white
                    // surfaces and 8%-black hairlines invisible.
                    //
                    // The web view only, never the GTK window: the window's colour also
                    // paints the menu bar, and under a dark GTK theme its white labels
                    // vanished on this grey (galaxy, 12 Nov 2026). The window itself is
                    // opaque on Linux (tauri.linux.conf.json), so GTK draws the menu bar
                    // in the system's own light or dark.
                    use tauri::webview::Color;
                    let webview: &tauri::Webview<_> = window.as_ref();
                    if let Err(e) = webview.set_background_color(Some(Color(228, 228, 232, 255))) {
                        eprintln!("[geniuz] linux background not applied: {e}");
                    }
                    // Tag <html> with `os-linux` once the page is loaded
                    // so CSS can apply solid-color overrides for the
                    // surfaces and rows that lose contrast on a solid
                    // backdrop.
                    let _ = window.eval(
                        "document.documentElement.classList.add('os-linux');"
                    );
                }
            }

            // System tray. Disabled on macOS because the SwiftUI menubar app
            // (desktop/Geniuz/) owns the menubar surface; running a Tauri
            // tray on Mac would double the status item. On Windows + Linux
            // there is no menubar app, so this Tauri tray IS the always-on
            // surface — left-click brings the dashboard window forward,
            // right-click shows the menu.
            #[cfg(not(target_os = "macos"))]
            {
                use tauri::tray::TrayIconBuilder;

                let tray_open = MenuItem::with_id(handle, "tray_open", "Open Dashboard", true, None::<&str>)?;
                let tray_recent = MenuItem::with_id(handle, "tray_recent", "Memories", true, None::<&str>)?;
                let tray_find = MenuItem::with_id(handle, "tray_find", "Find…", true, None::<&str>)?;
                let tray_status = MenuItem::with_id(handle, "tray_status", "Status", true, None::<&str>)?;
                let tray_settings = MenuItem::with_id(handle, "tray_settings", "Settings…", true, None::<&str>)?;
                // A plain item, not PredefinedMenuItem::quit: the menu library has no
                // built-in Quit on Linux and drops it without a word, so the Linux tray
                // had no way out (seen on lunar, 11 Nov 2026). Handled below.
                let tray_quit = MenuItem::with_id(handle, "tray_quit", "Quit Geniuz", true, None::<&str>)?;

                let tray_menu = Menu::with_items(
                    handle,
                    &[
                        &tray_open,
                        &PredefinedMenuItem::separator(handle)?,
                        &tray_recent,
                        &tray_find,
                        &tray_status,
                        &tray_settings,
                        &PredefinedMenuItem::separator(handle)?,
                        &tray_quit,
                    ],
                )?;

                // "Update available": on Windows and Linux this tray does what the
                // Mac menu bar does. Every 5 minutes it asks whether a check is due
                // (daily or weekly, per settings; never when updates are off or set
                // to manual), and when a newer release is known, a line at the top
                // of the menu opens it in the browser. Nothing downloads or installs.
                {
                    let menu = tray_menu.clone();
                    let handle = handle.clone();
                    std::thread::spawn(move || {
                        let mut shown = false;
                        loop {
                            if let Ok(s) = geniuz::settings::Settings::load_strict() {
                                if geniuz::update::due(&s, chrono::Utc::now()) {
                                    let _ = geniuz::update::check();
                                }
                            }
                            if !shown {
                                if let Some(found) = geniuz::update::available() {
                                    // On Windows the link is the installer itself, so say "Download".
                                    let label = format!("Download Geniuz {} (update available)", found.version);
                                    let menu = menu.clone();
                                    let h = handle.clone();
                                    // Menus are changed on the main thread.
                                    let _ = handle.run_on_main_thread(move || {
                                        if let Ok(item) = MenuItem::with_id(&h, "tray_update", label, true, None::<&str>) {
                                            let _ = menu.insert(&item, 0);
                                            if let Ok(sep) = PredefinedMenuItem::separator(&h) {
                                                let _ = menu.insert(&sep, 1);
                                            }
                                        }
                                    });
                                    shown = true;
                                }
                            }
                            std::thread::sleep(std::time::Duration::from_secs(300));
                        }
                    });
                }

                let _tray = TrayIconBuilder::new()
                    .icon(app.default_window_icon().cloned().expect("default window icon"))
                    .tooltip("Geniuz")
                    .menu(&tray_menu)
                    .show_menu_on_left_click(false)
                    .on_menu_event(|app, event| {
                        let id = event.id().0.as_str();
                        if id == "tray_update" {
                            if let Some(found) = geniuz::update::available() {
                                // Checked off the menu's thread: it asks GitHub whether the installer is there.
                                std::thread::spawn(move || {
                                    let _ = geniuz::update::open(&geniuz::update::link_to_open(&found.url));
                                });
                            }
                            return;
                        }
                        if id == "tray_quit" {
                            app.exit(0);
                            return;
                        }
                        let Some(window) = app.get_webview_window("main") else { return };
                        match id {
                            "tray_open" => {
                                bring_forward(&window);
                            }
                            "tray_recent" | "tray_find" | "tray_status" | "tray_settings" => {
                                bring_forward(&window);
                                let _ = window.emit("tray-nav", id);
                            }
                            _ => {}
                        }
                    })
                    .on_tray_icon_event(|tray, event| {
                        use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
                        if let TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        } = event
                        {
                            let app = tray.app_handle();
                            if let Some(window) = app.get_webview_window("main") {
                                bring_forward(&window);
                            }
                        }
                    })
                    .build(app)?;
            }

            #[cfg(target_os = "macos")]
            let _ = handle; // silence unused warning when tray is disabled on Mac

            Ok(())
        })
        .on_menu_event(|app, event| {
            // Predefined items (undo/redo/cut/copy/paste) are handled by the
            // webview natively and never reach this handler.
            let id = event.id().0.as_str();
            match id {
                "menu_quit" => app.exit(0),
                // Help items act here, not in JS. The webview route did
                // nothing: window.alert() is not shown by the Tauri webview,
                // and opening the site went through open_path, which the
                // capability file scopes to $HOME paths, so it was denied.
                "menu_about" => {
                    use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
                    app.dialog()
                        .message(format!(
                            "Geniuz {}\n\nPersistent memory for AI agents.\nManaged Ventures LLC\nhttps://geniuz.life",
                            env!("CARGO_PKG_VERSION")
                        ))
                        .title("About Geniuz")
                        .kind(MessageDialogKind::Info)
                        .show(|_| {});
                }
                "menu_website" => {
                    use tauri_plugin_opener::OpenerExt;
                    if let Err(e) = app.opener().open_url("https://geniuz.life", None::<&str>) {
                        eprintln!("[geniuz] open website failed: {e}");
                    }
                }
                "menu_text_bigger" | "menu_text_smaller" | "menu_text_default" => change_text_size(app, id),
                // Everything else switches surfaces in the frontend.
                _ => {
                    if let Some(window) = app.get_webview_window("main") {
                        let _ = window.emit("menu", id);
                    }
                }
            }
        })
        .on_window_event(|window, event| {
            // On Windows and Linux the tray lives in this app, so closing the
            // window hides it instead of quitting: the tray, and its update
            // check, stay. "Quit Geniuz" in the tray quits; opening Geniuz again
            // brings the window back (see single_instance above).
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if cfg!(not(target_os = "macos")) && window.label() == "main" {
                    api.prevent_close();
                    close_to_tray(window);
                }
            }
        })
        .run(context)
        .expect("error while running geniuz-dashboard");
}

/// True while the page says that the window is about to be hidden.
static HIDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// How long that is said before the window goes (frontend/src/closingNote.js).
const HIDES_AFTER: std::time::Duration = std::time::Duration::from_secs(10);

/// The window's X, on Windows and Linux: the window is hidden and Geniuz goes on in the
/// tray. Someone who isn't told takes it for closed, so the first time the page says so
/// before the window goes. Pressed again meanwhile, it goes at once; opened again from the
/// tray, it stays.
fn close_to_tray(window: &tauri::Window) {
    use std::sync::atomic::Ordering::SeqCst;
    use tauri::Emitter;
    let say = !HIDING.swap(false, SeqCst) && PAGE_LISTENING.load(SeqCst) && first_time(&geniuz::data_dir().join("tray-explained"), &SAID_NOW);
    // Closed from the taskbar while it was minimized: shown first, or it is said to nobody.
    if say && window.is_minimized().unwrap_or(false) {
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
    if !say || window.emit("closing", ()).is_err() {
        let _ = window.hide();
        return;
    }
    HIDING.store(true, SeqCst);
    let window = window.clone();
    std::thread::spawn(move || {
        std::thread::sleep(HIDES_AFTER);
        if HIDING.swap(false, SeqCst) {
            let _ = window.hide();
        }
    });
}

/// Whether the closing has been said since this program started.
static SAID_NOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether this is the first time, which it is once: an empty file at `mark` remembers.
/// Where none can be made (before there is a data directory, or one that can't be written
/// to) it is once for as long as this program runs, which `said` remembers.
fn first_time(mark: &std::path::Path, said: &std::sync::atomic::AtomicBool) -> bool {
    let already = said.swap(true, std::sync::atomic::Ordering::SeqCst);
    match std::fs::OpenOptions::new().write(true).create_new(true).open(mark) {
        Ok(_) => !already,
        Err(e) => e.kind() != std::io::ErrorKind::AlreadyExists && !already,
    }
}

/// Show the window and bring it to the front, and keep it there if it was about to go.
fn bring_forward(window: &tauri::WebviewWindow) {
    HIDING.store(false, std::sync::atomic::Ordering::SeqCst);
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
}

/// Why the dashboard won't start, said where a person sees it: started from a launcher
/// or (on Windows) with no console, nobody reads what it writes to stderr. Only the
/// dialog: no window, no tray, nothing read or written. Exits 1 once it is closed.
fn refuse_in_a_dialog(mut context: tauri::Context, why: String) -> ! {
    context.config_mut().app.windows.clear();
    let shown = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
            app.dialog()
                .message(why)
                .title("Geniuz can't start")
                .kind(MessageDialogKind::Error)
                .show(|_| std::process::exit(1));
            Ok(())
        })
        .run(context);
    if let Err(e) = shown {
        eprintln!("[geniuz] {}", e);
    }
    std::process::exit(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window's settings, as they are built into the program.
    fn window_settings() -> serde_json::Value {
        serde_json::from_str(include_str!("../tauri.conf.json")).unwrap()
    }

    /// The page shows what agents wrote, which may hold anything they read. If any of it
    /// were ever taken for markup, the policy is what keeps it from running: only the
    /// program's own script files run, nothing written into the page does, and nothing
    /// is fetched from anywhere but the program itself.
    #[test]
    fn the_window_runs_only_its_own_scripts() {
        let conf = window_settings();
        let csp = conf["app"]["security"]["csp"].as_object().expect("a policy is set, directive by directive");
        let sources = |directive: &str| -> Vec<&str> {
            csp.get(directive).and_then(|v| v.as_str()).unwrap_or_else(|| panic!("{directive} is set")).split_whitespace().collect()
        };
        assert_eq!(sources("default-src"), ["'self'"]);
        assert_eq!(sources("script-src"), ["'self'"], "no script written into the page, and none from elsewhere");
        assert_eq!(sources("object-src"), ["'none'"]);
        assert_eq!(sources("frame-src"), ["'none'"]);
        assert_eq!(sources("base-uri"), ["'none'"]);
        assert_eq!(sources("form-action"), ["'none'"], "a form in a memory's text can't send anything anywhere");
        // Commands go to the program over Tauri's own channel, on a Mac and on Windows.
        assert_eq!(sources("connect-src"), ["ipc:", "http://ipc.localhost"]);
        // A memory's pictures arrive as data: addresses, and a picture about to be kept is a blob:.
        assert_eq!(sources("img-src"), ["'self'", "data:", "blob:"]);
        assert_eq!(sources("font-src"), ["'self'"]);
        for (directive, value) in csp {
            let value = value.as_str().unwrap_or_default();
            assert!(!value.contains("unsafe-eval"), "{directive}: {value}");
            assert!(!value.contains('*') && !value.contains("https:"), "{directive} reaches the network: {value}");
            if directive != "connect-src" {
                assert!(!value.contains("http:"), "{directive} reaches the network: {value}");
            }
            // Style attributes are written into the page in a few places; scripts never.
            assert!(!value.contains("unsafe-inline") || directive == "style-src", "{directive}: {value}");
        }
    }

    /// The page may ask Tauri for its window, its events and paths, and the two file
    /// dialogs. Opening a folder or a link goes through Geniuz's own commands, which check
    /// what they are given: the page is granted nothing of the opener plugin, which would
    /// open any file under the home directory with whatever program is set for it.
    #[test]
    fn the_page_is_granted_only_what_it_uses() {
        let capability: serde_json::Value = serde_json::from_str(include_str!("../capabilities/default.json")).unwrap();
        let granted: Vec<String> = capability["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p.as_str().or_else(|| p["identifier"].as_str()).unwrap().to_string())
            .collect();
        assert_eq!(granted, ["core:default", "core:window:allow-start-dragging", "dialog:allow-save", "dialog:allow-open"]);
        assert_eq!(capability["windows"], serde_json::json!(["main"]));
    }

    #[test]
    fn what_is_said_the_first_time_is_said_once() {
        let dir = std::env::temp_dir().join(format!("geniuz-first-time-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let now = || std::sync::atomic::AtomicBool::new(false);
        assert!(first_time(&dir.join("said"), &now()));
        assert!(!first_time(&dir.join("said"), &now()), "another day");
        // Before there is a data directory: said, once while the program runs, and
        // remembered as soon as there is somewhere to.
        let run = now();
        assert!(first_time(&dir.join("nowhere/said"), &run));
        assert!(!first_time(&dir.join("nowhere/said"), &run));
        std::fs::create_dir_all(dir.join("nowhere")).unwrap();
        assert!(!first_time(&dir.join("nowhere/said"), &run), "told already, and now remembered");
        assert!(!first_time(&dir.join("nowhere/said"), &now()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_model_on_its_way_is_told_from_one_that_failed_and_one_nobody_fetches() {
        let dir = std::env::temp_dir().join(format!("geniuz-model-state-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(on_its_way(&dir.join("nowhere")), "missing");
        let lock = std::fs::File::create(dir.join("download.lock")).unwrap();
        assert_eq!(on_its_way(&dir), "missing", "left by an earlier download");
        lock.try_lock().unwrap();
        assert_eq!(on_its_way(&dir), "fetching");
        std::fs::write(dir.join("fetch.failed"), "no network").unwrap();
        assert_eq!(on_its_way(&dir), "fetching", "trying again");
        lock.unlock().unwrap();
        assert_eq!(on_its_way(&dir), "failed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_model_is_fetched_for_every_folder_that_waits_and_for_none_only_again() {
        let asked = |waiting: &[&str], again, under_way| {
            let all = std::cell::RefCell::new(Vec::new());
            let waiting: Vec<String> = waiting.iter().map(|w| w.to_string()).collect();
            let begun = begin_for(&waiting, again, |p| { all.borrow_mut().push(p.map(String::from)); under_way });
            (begun, all.into_inner())
        };
        assert_eq!(asked(&["a", "b"], false, true), (Some(true), vec![Some("a".into()), Some("b".into())]));
        assert_eq!(asked(&["a"], true, true), (Some(true), vec![Some("a".into())]));
        assert_eq!(asked(&["a", "b"], false, false).0, Some(false), "declined, however many wait");
        assert_eq!(asked(&[], false, true), (None, vec![]), "nothing waits, and nobody has wanted it");
        assert_eq!(asked(&[], true, true), (Some(true), vec![None]));
    }

    #[test]
    fn the_folders_are_filled_in_once_when_the_model_has_come() {
        let away = std::sync::atomic::AtomicBool::new(false);
        assert!(!has_come(&away, true), "here all along: the window saw to it as it opened");
        away.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(!has_come(&away, false), "it can't run here, so there is nothing to fill in with");
        assert!(has_come(&away, true));
        assert!(!has_come(&away, true), "once");
    }

    #[test]
    fn the_model_is_said_to_be_on_its_way_only_while_it_is() {
        let never = |_| -> Option<bool> { panic!("the folders were looked through") };
        assert_eq!(how_the_model_is("fetching", false, true, never), "fetching", "another program's");
        assert_eq!(how_the_model_is("missing", true, false, never), "fetching", "this one's");
        for left in ["missing", "failed"] {
            assert_eq!(how_the_model_is(left, false, true, never), "failed", "with a note of it or without");
            assert_eq!(how_the_model_is(left, false, false, |_| Some(false)), "failed", "declined");
            assert_eq!(how_the_model_is(left, false, false, |again| { assert_eq!(again, left == "failed"); Some(true) }), "fetching");
            assert_eq!(how_the_model_is(left, false, false, |_| None), left);
        }
    }

    #[test]
    fn an_embedding_service_on_another_computer_is_named_without_its_password() {
        assert_eq!(elsewhere("http://sam:secret@studio.local:11434/api/embed").as_deref(), Some("studio.local"));
        assert_eq!(elsewhere(" https://10.0.0.7/api/embed ").as_deref(), Some("10.0.0.7"));
        for here in ["http://localhost:11434/api/embed", "http://127.0.0.1:11434", "http://127.0.0.2/", "http://[::1]:11434/", "", "not an address"] {
            assert_eq!(elsewhere(here), None, "{here}");
        }
    }

    /// Everything under the frontend directory is built into the program and can be
    /// opened in the window. Older pages were among it, with the window's permissions
    /// and none of its care: they are kept outside it.
    #[test]
    fn only_the_page_itself_is_built_into_the_program() {
        let conf = window_settings();
        assert_eq!(conf["build"]["frontendDist"], "frontend");
        let frontend = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("frontend");
        let mut here: Vec<String> = std::fs::read_dir(&frontend).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        here.sort();
        assert_eq!(here, ["assets", "index.html", "src", "styles", "styles.css"]);
        // One page, and it loads its script from a file: nothing runs from inside the page.
        let page = std::fs::read_to_string(frontend.join("index.html")).unwrap();
        assert_eq!(page.matches("<script").count(), 1, "{page}");
        // And no <style> element. Tauri would give one a nonce and add it to the policy,
        // and with a nonce there a browser ignores 'unsafe-inline': every style attribute
        // the page writes would stop applying, with nothing to say why.
        assert!(!page.contains("<style"), "{page}");
        assert!(page.contains(r#"<script type="module" src="src/main.js"></script>"#), "{page}");
    }

    #[test]
    fn a_folder_under_a_hidden_directory_opens_and_a_stranger_does_not() {
        let tmp = std::env::temp_dir().join(format!("geniuz-open-dir-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let home = tmp.join(".geniuz");
        let hidden = tmp.join(".relay-to-geniuz").join("agents").join("96A3AC4E");
        let other = tmp.join("Documents");
        for d in [&home, &hidden, &other] {
            std::fs::create_dir_all(d).unwrap();
        }
        let dbs = vec![hidden.join("memory.db")];
        let canon = |p: &std::path::Path| std::fs::canonicalize(p).unwrap();
        assert!(is_geniuz_dir(&canon(&hidden), &home, &dbs), "a folder kept under a dot-directory");
        assert!(is_geniuz_dir(&canon(&home), &home, &dbs), "Geniuz's own home");
        assert!(!is_geniuz_dir(&canon(&other), &home, &dbs), "a directory Geniuz doesn't know");
        assert!(!is_geniuz_dir(&canon(&tmp), &home, &dbs), "a parent of a folder is not the folder");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// The page asks for the folder list every 15 seconds. A folder that has not
    /// changed is not opened again, so the index beside its file is not rewritten; one
    /// that has changed shows its change in the next list.
    #[test]
    fn the_folder_list_leaves_an_unchanged_folders_index_unwritten_and_shows_a_rename() {
        let tmp = std::env::temp_dir().join(format!("geniuz-list-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let reg = Registry::new(tmp.join("home"));
        let work = reg.create("Work", "", None).unwrap();
        reg.create("Play", "", None).unwrap();
        // Used where the index is looked at, which is on Unix (below).
        #[cfg_attr(not(unix), allow(unused_variables))]
        let beside = |ext: &str| std::path::PathBuf::from(format!("{}{}", work.db_path.display(), ext));
        let names = |l: &FolderList| l.folders.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
        // A file written a moment ago is read again each time, by design: a minute passes.
        let a_minute_passes = || {
            for f in reg.scan().folders {
                for p in [f.db_path.clone(), std::path::PathBuf::from(format!("{}-wal", f.db_path.display()))] {
                    if let Ok(file) = std::fs::File::options().write(true).open(&p) {
                        file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60)).unwrap();
                    }
                }
            }
        };
        let first = folder_list(&reg, None);
        assert_eq!(names(&first), ["Play", "Work"], "5.3.1 makes no first folder");
        for _ in 0..2 {
            a_minute_passes();
            assert_eq!(names(&folder_list(&reg, None)), names(&first));
        }
        // The index is a file where SQLite maps one (not on every system). Its time is
        // set a minute back, so that a rewrite shows whatever the file system's clock.
        #[cfg(unix)]
        {
            let shm = beside("-shm");
            let written = |p: &std::path::Path| std::fs::metadata(p).and_then(|m| m.modified()).unwrap();
            let then = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
            std::fs::File::options().write(true).open(&shm).expect("an index beside the file").set_modified(then).unwrap();
            let before = written(&shm);
            folder_list(&reg, None);
            assert_eq!(written(&shm), before, "the index beside an unchanged folder was rewritten");
            reg.scan();
            assert_ne!(written(&shm), before, "the plain scan no longer rewrites the index: this test proves nothing");
        }
        reg.rename("Play", "Rest").unwrap();
        assert_eq!(names(&folder_list(&reg, None)), ["Rest", "Work"]);
        assert_eq!(folder_list(&reg, None).unusable, 0);
        // The only folder is damaged: counted, or the page would take it for a first start.
        let alone = Registry::new(tmp.join("alone"));
        let hurt = alone.create("Hurt", "", None).unwrap();
        std::fs::write(&hurt.db_path, "not a database, and long enough to be read as one".repeat(20)).unwrap();
        for ext in ["-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{}", hurt.db_path.display(), ext));
        }
        let list = folder_list(&alone, None);
        assert_eq!((list.folders.len(), list.unusable), (0, 1));
        // A damaged first folder is one thing wrong, not two.
        let first = Registry::new(tmp.join("first"));
        first.create("Good", "", None).unwrap();
        std::fs::write(tmp.join("first/memory.db"), "not a database, and long enough to be read as one".repeat(20)).unwrap();
        let list = folder_list(&first, None);
        assert_eq!((list.folders.len(), list.unavailable, list.unusable), (1, 0, 1));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Everything a page shows looks its folder up first. A lookup opens a folder's file
    /// only when the file has changed, so the index beside an unchanged one is not
    /// rewritten; a rename, and a move to another place, are found at the next lookup.
    #[test]
    fn a_lookup_leaves_an_unchanged_folders_index_unwritten_and_finds_a_rename_and_a_move() {
        let tmp = std::env::temp_dir().join(format!("geniuz-lookup-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let reg = Registry::new(tmp.join("home"));
        let work = reg.create("Work", "", None).unwrap();
        let play = reg.create("Play", "", None).unwrap();
        let a_minute_passes = || {
            for f in reg.scan().folders {
                for p in [f.db_path.clone(), std::path::PathBuf::from(format!("{}-wal", f.db_path.display()))] {
                    if let Ok(file) = std::fs::File::options().write(true).open(&p) {
                        file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60)).unwrap();
                    }
                }
            }
        };
        a_minute_passes();
        assert_eq!(find_folder(&reg, &work.uuid).unwrap(), work);
        assert_eq!(find_folder(&reg, &work.short_id()).unwrap(), work);
        assert_eq!(find_folder(&reg, "work").unwrap(), work);
        #[cfg(unix)]
        {
            let shm = std::path::PathBuf::from(format!("{}-shm", play.db_path.display()));
            let written = |p: &std::path::Path| std::fs::metadata(p).and_then(|m| m.modified()).unwrap();
            let then = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
            std::fs::File::options().write(true).open(&shm).expect("an index beside the file").set_modified(then).unwrap();
            let before = written(&shm);
            for q in [&work.uuid, &play.uuid, &play.short_id()] {
                find_folder(&reg, q).unwrap();
            }
            assert_eq!(folders_now(&reg).len(), 2);
            assert_eq!(written(&shm), before, "the index beside an unchanged folder was rewritten by a lookup");
            reg.find(&work.uuid).unwrap();
            assert_ne!(written(&shm), before, "the plain lookup no longer rewrites the index: this test proves nothing");
        }
        // What changed is read again: a new name is found and the old one is not.
        reg.rename("Play", "Rest").unwrap();
        assert_eq!(find_folder(&reg, "Rest").unwrap().uuid, play.uuid);
        assert!(find_folder(&reg, "Play").unwrap_err().starts_with("No folder called"));
        // A folder that moved is found where it went, and opens as itself.
        let away = tmp.join("elsewhere");
        std::fs::create_dir_all(&away).unwrap();
        reg.relocate(&work.uuid, &away).unwrap();
        let moved = find_folder(&reg, &work.uuid).unwrap();
        assert_ne!(moved.db_path, work.db_path);
        assert!(moved.db_path.starts_with(std::fs::canonicalize(&away).unwrap()) || moved.db_path.starts_with(&away));
        let opened = open_found(|| find_folder(&reg, &work.uuid).map(Found::from)).unwrap();
        assert!(opened.folder_uuid().is_some_and(|u| u.eq_ignore_ascii_case(&work.uuid)));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_link_names_one_of_four_pages_and_nothing_else() {
        let nav = |url: &str| nav_for_link(url);
        assert_eq!(nav("geniuz://settings").as_deref(), Some("tray_settings"));
        assert_eq!(nav("geniuz://settings/").as_deref(), Some("tray_settings"));
        assert_eq!(nav("geniuz://status?x=1").as_deref(), Some("tray_status"));
        assert_eq!(nav("geniuz://settings/?x=1").as_deref(), Some("tray_settings"));
        assert_eq!(nav("geniuz://find/#top").as_deref(), Some("tray_find"));
        assert_eq!(nav("geniuz://memories").as_deref(), Some("tray_recent"));
        for other in ["geniuz://", "geniuz://delete", "geniuz://settings/../x", "https://settings", "settings"] {
            assert_eq!(nav(other), None, "{other}");
        }
    }

    #[test]
    fn claudes_entry_is_the_one_called_geniuz_and_gives_the_folder_it_names() {
        let read = |json: &str| claude_entry(&serde_json::from_str(json).unwrap());
        assert_eq!(read(r#"{}"#), (false, None));
        assert_eq!(read(r#"{"mcpServers": {}}"#), (false, None));
        assert_eq!(read(r#"{"mcpServers": "not a list"}"#), (false, None));
        assert_eq!(read(r#"{"mcpServers": {"Geniuz": {"command": "geniuz"}}}"#), (true, None));
        assert_eq!(read(r#"{"mcpServers": {"geniuz": {"command": "geniuz"}}}"#), (true, None), "as older versions named it");
        // Another program whose name holds the word is not Geniuz.
        assert_eq!(read(r#"{"mcpServers": {"geniuz-team": {"env": {"GENIUZ_HOME": "/team"}}}}"#), (false, None));
        assert_eq!(
            read(r#"{"mcpServers": {"Geniuz": {"env": {"GENIUZ_HOME": "/Users/someone/work-notes"}}}}"#),
            (true, Some("/Users/someone/work-notes".to_string()))
        );
        // Its own name first, where an older spelling is there too.
        assert_eq!(
            read(r#"{"mcpServers": {"geniuz": {"env": {"GENIUZ_HOME": "/old"}}, "Geniuz": {"env": {"GENIUZ_HOME": "/new"}}}}"#),
            (true, Some("/new".to_string()))
        );
        // Its own name comes first whatever the order they stand in: "GENIUZ" sorts
        // before "Geniuz", so taking the first spelling met would give the wrong one here.
        assert_eq!(
            read(r#"{"mcpServers": {"GENIUZ": {"env": {"GENIUZ_HOME": "/shout"}}, "Geniuz": {"env": {"GENIUZ_HOME": "/own"}}}}"#),
            (true, Some("/own".to_string()))
        );
        // One that leads to a Geniuz elsewhere doesn't stand in for the one here.
        assert_eq!(
            read(r#"{"mcpServers": {"Geniuz": {"command": "ssh", "env": {"GENIUZ_HOME": "/theirs"}}, "geniuz": {"command": "/x/geniuz", "env": {"GENIUZ_HOME": "/here"}}}}"#),
            (true, Some("/here".to_string()))
        );
        // Nothing usable named: an empty value, one that is not text, no env at all.
        for env in [r#"{"GENIUZ_HOME": ""}"#, r#"{"GENIUZ_HOME": 7}"#, r#"{"OTHER": "/x"}"#, r#""not a list""#] {
            assert_eq!(read(&format!(r#"{{"mcpServers": {{"Geniuz": {{"env": {env}}}}}}}"#)), (true, None), "{env}");
        }
    }

    #[test]
    fn a_file_that_took_anothers_place_is_told_from_it() {
        let dir = std::env::temp_dir().join(format!("geniuz-stamp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("program");
        std::fs::write(&program, b"the one this window started from").unwrap();
        let then = file_stamp(&program).expect("a file that is there has a stamp");
        assert!(!replaced(&program, &then), "the same file, untouched");

        // Another file put in its place that is the same length and carries the same date,
        // as a build made twice from the same source can: it is still another file.
        #[cfg(unix)]
        {
            let twin = dir.join("twin");
            std::fs::write(&twin, b"the one this window started FROM").unwrap();
            std::fs::File::options().write(true).open(&twin).unwrap().set_modified(then.modified.unwrap()).unwrap();
            std::fs::rename(&twin, &program).unwrap();
            let now = file_stamp(&program).unwrap();
            assert_eq!((now.len, now.modified), (then.len, then.modified), "the same in all but which file it is");
            assert!(replaced(&program, &then));
        }

        // A newer one is put in its place, as an installer does: another file, the same path.
        let newer = dir.join("newer");
        std::fs::write(&newer, b"the one installed since, which is longer").unwrap();
        std::fs::rename(&newer, &program).unwrap();
        assert!(replaced(&program, &then));

        // And one that is gone is no longer it either.
        std::fs::remove_file(&program).unwrap();
        assert!(replaced(&program, &then));
        assert_eq!(file_stamp(&program), None);
        let _ = std::fs::remove_dir(&dir);
    }

    /// In an AppImage the file an install replaces is the image, not the program inside
    /// its mount. The two names the image's runner gives are handed down to whatever is
    /// started from it, so another program's are not taken for this one's.
    #[test]
    fn the_file_an_install_replaces_is_the_image_in_an_appimage() {
        let os = |s: &str| Some(std::ffi::OsString::from(s));
        let exe = |s: &str| Some(std::path::PathBuf::from(s));
        let inside = "/tmp/.mount_GeniuzAbC123/usr/bin/geniuz-dashboard";
        assert_eq!(
            started_path(os("/home/pat/Apps/Geniuz.AppImage"), os("/tmp/.mount_GeniuzAbC123"), exe(inside)),
            exe("/home/pat/Apps/Geniuz.AppImage")
        );
        // Installed as a package, or on a Mac: the program itself.
        assert_eq!(started_path(None, None, exe("/usr/bin/geniuz-dashboard")), exe("/usr/bin/geniuz-dashboard"));
        // Started from a terminal that is itself an AppImage: its names, not ours.
        assert_eq!(
            started_path(os("/home/pat/Apps/Terminal.AppImage"), os("/tmp/.mount_TermXyZ"), exe("/usr/bin/geniuz-dashboard")),
            exe("/usr/bin/geniuz-dashboard")
        );
        assert_eq!(started_path(os(""), os(""), exe(inside)), exe(inside));
        assert_eq!(started_path(os("/home/pat/Apps/Geniuz.AppImage"), None, exe(inside)), exe(inside));
        assert_eq!(started_path(os("/home/pat/Apps/Geniuz.AppImage"), os("/tmp/.mount_GeniuzAbC123"), None), None);
    }

    #[test]
    fn a_link_shows_one_memory_by_its_two_ids_and_nothing_else() {
        let (folder, memory) = ("6E29C04F-E1F1-40A8-8191-FB76596CB50C", "FE2A3782-0B1C-4D5E-8F90-A1B2C3D4E5F6");
        let whole = format!("memory:{folder}:{memory}");
        assert_eq!(nav_for_link(&format!("geniuz://memory/{folder}/{memory}")), Some(whole.clone()));
        assert_eq!(nav_for_link(&format!("geniuz://memory/{folder}/{memory}/?x=1#top")), Some(whole), "as the pages' links are read");
        // By their first eight, and in the case they were written in.
        assert_eq!(nav_for_link("geniuz://memory/6e29c04f/fe2a3782").as_deref(), Some("memory:6e29c04f:fe2a3782"));

        for other in [
            "geniuz://memory",
            "geniuz://memory/",
            "geniuz://memory/6E29C04F",
            "geniuz://memory/6E29C04F/",
            "geniuz://memory//FE2A3782",
            "geniuz://memory/6E29C04F/FE2A3782/more",
            "geniuz://memory/6E29C04/FE2A3782",                       // seven characters
            "geniuz://memory/6E29C04F/FE2A378",
            "geniuz://memory/6E29C04F-E1F1-40A8-8191-FB76596CB50C0/FE2A3782", // thirty-seven
            "geniuz://memory/6E29C04G/FE2A3782",                      // not hexadecimal
            "geniuz://memory/6E29C04F/FE2A3782:x",
            "geniuz://memory/6E29C04F/FE2A%3782",
            "geniuz://memory/6E29C04F/..",
            "geniuz://memory/../settings/FE2A3782",
            "geniuz://memory/6E29C04F/FE2A 3782",
            "geniuz://memories/6E29C04F/FE2A3782",
            "geniuz://Memory/6E29C04F/FE2A3782",
        ] {
            assert_eq!(nav_for_link(other), None, "{other}");
        }
        // What the page is handed has exactly three parts, whatever the link held.
        let id = nav_for_link("geniuz://memory/6E29C04F/FE2A3782").unwrap();
        assert_eq!(id.split(':').collect::<Vec<_>>(), ["memory", "6E29C04F", "FE2A3782"]);
    }

    #[test]
    fn text_size_steps_up_and_down_and_stops_at_the_ends() {
        assert_eq!(step_text_size(1.0, true), 1.1);
        assert_eq!(step_text_size(1.0, false), 0.9);
        assert_eq!(step_text_size(2.0, true), 2.0, "no bigger than the biggest");
        assert_eq!(step_text_size(0.8, false), 0.8, "no smaller than the smallest");
        // A value between steps moves to the next step in that direction.
        assert_eq!(step_text_size(1.3, true), 1.4);
        assert_eq!(step_text_size(1.3, false), 1.25);
        // Nine clicks up from the smallest reach the biggest, never past it.
        let mut z = 0.8;
        for _ in 0..12 { z = step_text_size(z, true); }
        assert_eq!(z, 2.0);
    }

    /// A default gives way to keys a person saved for another action, in any case of
    /// letters; nothing else about it changes.
    #[test]
    fn a_default_shortcut_gives_way_to_keys_saved_for_another_action() {
        let saved = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<std::collections::HashMap<_, _>>();
        let lately = |s: &std::collections::HashMap<String, String>| shortcut_for(s, "menu_lately");
        assert_eq!(lately(&saved(&[])).as_deref(), Some("CmdOrCtrl+L"));
        // Before 5.4.0 nothing used these keys, and someone put Status on them.
        let taken = saved(&[("menu_status", "CmdOrCtrl+L")]);
        assert_eq!(lately(&taken), None, "two menu items on one key");
        assert_eq!(shortcut_for(&taken, "menu_status").as_deref(), Some("CmdOrCtrl+L"));
        assert_eq!(lately(&saved(&[("menu_status", "cmdorctrl+l")])), None, "in any case of letters");
        // Every action then has keys of its own, or none.
        let all: Vec<String> = SHORTCUTS.iter().filter_map(|s| shortcut_for(&taken, s.0)).map(|k| k.to_lowercase()).collect();
        let mut once = all.clone();
        once.sort();
        once.dedup();
        assert_eq!(once.len(), all.len(), "{all:?}");
        // Its own saved keys are its own, and other actions' other keys change nothing.
        assert_eq!(lately(&saved(&[("menu_lately", "CmdOrCtrl+J")])).as_deref(), Some("CmdOrCtrl+J"));
        assert_eq!(lately(&saved(&[("menu_lately", "CmdOrCtrl+L")])).as_deref(), Some("CmdOrCtrl+L"));
        assert_eq!(lately(&saved(&[("menu_status", "CmdOrCtrl+J")])).as_deref(), Some("CmdOrCtrl+L"));
        assert_eq!(lately(&saved(&[("menu_lately", "")])), None, "cleared by the person");
        // Keys someone cleared from another action are free.
        assert_eq!(lately(&saved(&[("menu_status", "")])).as_deref(), Some("CmdOrCtrl+L"));
    }

    #[test]
    fn every_shortcut_default_is_different() {
        let mut seen = std::collections::HashSet::new();
        for (id, _, keys) in SHORTCUTS {
            assert!(seen.insert(keys.to_lowercase()), "{id} reuses {keys}");
        }
    }

    /// Export copies the folder picked on the page, not whichever the window shows.
    /// Shares GENIUZ_HOME with the other test here, so both run in one test.
    fn export_takes_the_folder_picked(dir: &std::path::Path) {
        let reg = Registry::from_env();
        let work = reg.create("Work", "", None).unwrap();
        DatabaseManager::open_existing(&work.db_path.to_string_lossy()).unwrap().keep("in work", "w", None).unwrap();
        let out = dir.join("export.db");
        export_memory_db_to(out.to_string_lossy().into_owned(), Some(work.short_id())).unwrap();
        let copy = geniuz::folders::identity_at(&out).unwrap();
        assert_eq!(copy.uuid, work.uuid, "the export is the folder picked");
        assert!(folder_disk_bytes(work.uuid.clone()).unwrap() > 0);
        export_never_writes_over_a_folder(&work);
    }

    /// Search by meaning puts memories holding the query's names first, as the scope
    /// line says. Find keeps that order for one folder, and keeps it when it merges
    /// several: a name hit with a low score, or with none yet, is not pushed down or cut.
    #[test]
    fn find_keeps_names_first_in_one_folder_and_across_folders() {
        let folder = |n: &str| Folder {
            uuid: format!("{n}-uuid"), name: n.into(), description: String::new(),
            face: String::new(), tint: String::new(), created: String::new(), db_path: std::path::PathBuf::new(),
        };
        let entry = |id: &str, score: Option<f32>, at: &str| MemoryEntry {
            memory_uuid: id.into(), gist: id.into(), created_at: at.into(), parent_uuid: None,
            content: None, score, images: Vec::new(), images_unavailable: 0, replies: 0,
        };
        let ids = |v: &[(MemoryEntry, &Folder)]| v.iter().map(|(e, _)| e.memory_uuid.clone()).collect::<Vec<_>>();
        let (a, b) = (folder("A"), folder("B"));

        // One folder, in the order its search gave: two name hits (one not yet
        // embedded), then meaning.
        let one = vec![
            (entry("named-low", Some(0.4), "2026-01-01"), &a, (1, false)),
            (entry("named-unembedded", None, "2026-01-02"), &a, (1, false)),
            (entry("meaning-high", Some(0.9), "2026-01-03"), &a, (0, false)),
            (entry("meaning-mid", Some(0.7), "2026-01-04"), &a, (0, false)),
        ];
        assert_eq!(ids(&in_find_order(one, 1, 40)), ["named-low", "named-unembedded", "meaning-high", "meaning-mid"]);

        // Two folders, each full to the limit: the name hits stay, and come first.
        let two = vec![
            (entry("a-named-low", Some(0.3), "2026-01-01"), &a, (1, false)),
            (entry("a-meaning", Some(0.95), "2026-01-02"), &a, (0, false)),
            (entry("b-named-unembedded", None, "2026-01-03"), &b, (1, false)),
            (entry("b-meaning", Some(0.9), "2026-01-04"), &b, (0, false)),
        ];
        assert_eq!(ids(&in_find_order(two, 2, 3)), ["a-named-low", "b-named-unembedded", "a-meaning"]);

        // By words alone nothing has a score: a word as typed comes before a newer accented one.
        let words = vec![(entry("accented", None, "2026-01-09"), &a, (0, true)), (entry("typed", None, "2026-01-01"), &b, (0, false))];
        assert_eq!(ids(&in_find_order(words, 2, 1)), ["typed"]);
    }

    /// Exact over several folders counts the lines of every folder, and says when the
    /// list was cut, whichever folder the lines came from.
    fn exact_find_counts_every_folder() {
        let reg = Registry::from_env();
        let a = reg.create("Alpha", "", None).unwrap();
        let b = reg.create("Beta", "", None).unwrap();
        let open = |f: &Folder| DatabaseManager::open_existing(&f.db_path.to_string_lossy()).unwrap();
        open(&a).keep("nothing here", "a", None).unwrap();
        for i in 0..5 {
            open(&b).keep(&format!("Zorbex line {i}"), "b", None).unwrap();
        }
        let both = || Some(vec![a.short_id(), b.short_id()]);
        let r = find("Zorbex".into(), "exact".into(), None, Some(40), both()).unwrap();
        assert_eq!(r.lines.len(), 5);
        assert!(r.scope.ends_with("grep \"Zorbex\" · 5 lines in 5 memories"), "{}", r.scope);

        for i in 0..3 {
            open(&a).keep(&format!("Quuxle a{i}"), "a", None).unwrap();
        }
        for i in 0..6 {
            open(&b).keep(&format!("Quuxle b{i}"), "b", None).unwrap();
        }
        // One folder alone has more than the limit.
        let r = find("Quuxle".into(), "exact".into(), None, Some(4), both()).unwrap();
        assert_eq!(r.lines.len(), 4);
        assert!(r.scope.ends_with("9 lines in 9 memories (first 4 shown)"), "{}", r.scope);
        // Each folder alone fits, both together don't.
        let r = find("Quuxle".into(), "exact".into(), None, Some(7), both()).unwrap();
        assert_eq!(r.lines.len(), 7);
        assert!(r.scope.ends_with("9 lines in 9 memories (first 7 shown)"), "{}", r.scope);
    }

    /// The window's list of what was kept lately: the newest of every folder, each with
    /// its folder, as many as asked for and never none or more than 400; the count is of
    /// everything. Runs after `exact_find_counts_every_folder`, which kept 5 and 9
    /// memories in Alpha and Beta.
    fn lately_is_the_newest_of_every_folder_with_each_ones_folder() {
        let reg = Registry::from_env();
        let names: Vec<String> = reg.scan().folders.iter().map(|f| f.name.clone()).collect();
        let all = recent_everywhere(None, None, None);
        assert!(all.memories.len() >= 15, "{} memories", all.memories.len());
        assert_eq!(all.total as usize, all.memories.len(), "fewer than a page: all of them are shown");
        assert_eq!(all.unread, 0);
        assert!(all.folders >= 2 && all.folders <= names.len());
        for m in &all.memories {
            let folder = reg.find(m.folder.as_deref().expect("its folder's ID")).unwrap();
            assert_eq!(m.folder_name.as_deref(), Some(folder.name.as_str()));
            assert!(m.content.as_deref().is_some_and(|c| !c.is_empty()), "its words come with it");
        }
        let times: Vec<&str> = all.memories.iter().map(|m| m.created_at.as_str()).collect();
        assert!(times.windows(2).all(|w| w[0] >= w[1]), "newest first: {times:?}");
        // The mosaic of days counts the same memories.
        let KeptByDay { days, unread } = kept_by_day(Some(1000));
        assert_eq!(unread, 0);
        assert_eq!(days.iter().map(|d| d.count).sum::<usize>(), all.memories.len());
        assert!(days.windows(2).all(|w| w[0].date < w[1].date));
        // As many as asked for, and the count is still of everything.
        let three = recent_everywhere(Some(3), None, None);
        assert_eq!(three.memories.len(), 3);
        assert_eq!(three.total, all.total);
        assert_eq!(three.memories[0].uuid, all.memories[0].uuid);
        assert_eq!(recent_everywhere(Some(0), None, None).memories.len(), 1, "never none");
        assert_eq!(recent_everywhere(Some(100_000), None, None).memories.len(), all.memories.len());

        // The page after a page goes on from where it ended: asked for three at a time,
        // every memory comes once, in the order the whole list has them.
        let mut walked: Vec<RecentMemory> = Vec::new();
        for page in 0.. {
            assert!(page < 40, "the pages never end");
            let at = walked.last().map(|m| m.created_at.clone());
            let shown: Vec<String> = walked.iter().filter(|m| Some(&m.created_at) == at.as_ref()).map(|m| m.uuid.clone()).collect();
            let next = recent_everywhere(Some(3), at, Some(shown));
            assert_eq!(next.total, all.total);
            if next.memories.is_empty() {
                break;
            }
            walked.extend(next.memories);
        }
        let ids = |ms: &[RecentMemory]| { let mut v: Vec<String> = ms.iter().map(|m| m.uuid.clone()).collect(); v.sort(); v };
        assert_eq!(ids(&walked), ids(&all.memories), "each memory once, none left out");
        // An empty time is no page to go on from: the newest are given.
        assert_eq!(recent_everywhere(Some(3), Some("  ".into()), None).memories[0].uuid, all.memories[0].uuid);

        // The lock every lookup in the window waits on is free while the folders are
        // read: it is held only while they are listed.
        let mut read = 0;
        lately_with(&reg, 3, None, |_| {
            assert!(REMEMBERED.try_lock().is_ok(), "the folders are read with the window's lock held");
            read += 1;
        });
        assert!(read >= 1, "no folder was read, so nothing was looked at");
        // Long words are sent cut, with a mark that they were.
        let long = "word ".repeat(400);
        DatabaseManager::open_existing(&reg.find("Alpha").unwrap().db_path.to_string_lossy()).unwrap().keep(&long, "a long one", None).unwrap();
        let newest = recent_everywhere(Some(1), None, None);
        assert_eq!(newest.memories[0].gist, "a long one");
        let sent = newest.memories[0].content.clone().unwrap();
        assert_eq!(sent.chars().count(), LATELY_WORDS + 1);
        assert!(sent.ends_with('…'));
    }

    /// A page names the folder it reads, and is given that folder whatever the window
    /// shows by then: its memories, its counts and its threads. Naming none, it is given
    /// the folder the window shows, as before. Runs after
    /// `exact_find_counts_every_folder`, which kept memories with the gist "a" in Alpha
    /// and "b" in Beta; the window shows Alpha, the first folder by name.
    fn a_page_is_given_the_folder_it_names_whatever_the_window_shows() {
        let reg = Registry::from_env();
        let (alpha, beta, desk) = (reg.find("Alpha").unwrap(), reg.find("Beta").unwrap(), reg.find("Desk").unwrap());
        let gists = |ms: &[RecentMemory]| ms.iter().map(|m| m.gist.clone()).collect::<Vec<_>>();
        let count = |f: &Folder| DatabaseManager::open_existing(&f.db_path.to_string_lossy()).unwrap().count().unwrap();
        let shown = get_recent_memories(Some(100), None, None, None).unwrap();
        assert!(!shown.is_empty() && gists(&shown).iter().all(|g| g == "a"), "the window shows Alpha: {:?}", gists(&shown));
        let named = get_recent_memories(Some(100), None, None, Some(beta.uuid.clone())).unwrap();
        assert!(!named.is_empty() && gists(&named).iter().all(|g| g == "b"), "{:?}", gists(&named));
        assert_eq!(named.len(), count(&beta));
        assert!(gists(&get_recent_memories(Some(100), None, None, Some(desk.uuid.clone())).unwrap()).contains(&"reviews".to_string()));
        // By its short ID too, and oldest first within the folder named.
        let oldest = get_recent_memories(Some(1), None, Some(true), Some(beta.short_id())).unwrap();
        assert_eq!(oldest[0].uuid, named[named.len() - 1].uuid);
        // Its counts are its own.
        let of_beta = get_folder_stats(Some(beta.uuid.clone())).unwrap();
        let of_shown = get_folder_stats(None).unwrap();
        assert_eq!(of_beta.total_memories, count(&beta));
        assert_eq!(of_shown.total_memories, count(&alpha));
        assert_ne!(of_beta.total_memories, of_shown.total_memories);
        assert!(of_beta.storage_bytes > 0);
        assert_eq!(get_folder_stats(Some("  ".into())).unwrap().total_memories, of_shown.total_memories, "an empty name is none");
        // A thread is read in the folder named, and isn't found in the one the window shows.
        let first = &named[named.len() - 1];
        let thread = get_thread_chain(first.uuid.clone(), None, Some(beta.uuid.clone())).unwrap();
        assert!(thread.iter().any(|m| m.uuid == first.uuid));
        let elsewhere = get_thread_chain(first.uuid.clone(), None, None);
        assert!(elsewhere.map(|t| t.iter().all(|m| m.uuid != first.uuid)).unwrap_or(true), "Alpha has no such memory");
        // A folder that isn't there is refused, never answered from another.
        let gone = "00000000-0000-4000-8000-000000000000".to_string();
        assert!(get_recent_memories(Some(10), None, None, Some(gone.clone())).is_err());
        assert!(get_folder_stats(Some(gone.clone())).is_err());
        assert!(get_thread_chain(first.uuid.clone(), None, Some(gone)).is_err());
    }

    /// A search of some folders opens those, and no other: each ID is looked up in one
    /// reading of the folders, which opens no file that hasn't changed. (Each used to be
    /// looked up by opening every folder's file, so a search of all of 270 folders
    /// opened 72,900 files before it began.) Runs after `exact_find_counts_every_folder`,
    /// which made Alpha and Beta.
    #[cfg(unix)]
    fn a_search_opens_only_the_folders_it_searches() {
        let reg = Registry::from_env();
        let (a, b) = (reg.find("Alpha").unwrap(), reg.find("Beta").unwrap());
        let aside = reg.create("Gamma", "", None).unwrap();
        for f in reg.scan().folders {
            for p in [f.db_path.clone(), std::path::PathBuf::from(format!("{}-wal", f.db_path.display()))] {
                if let Ok(file) = std::fs::File::options().write(true).open(&p) {
                    file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60)).unwrap();
                }
            }
        }
        // The window has listed its folders, as it does when it opens.
        assert!(folders_now(&reg).iter().any(|f| f.uuid == aside.uuid));
        let shm = std::path::PathBuf::from(format!("{}-shm", aside.db_path.display()));
        let written = |p: &std::path::Path| std::fs::metadata(p).and_then(|m| m.modified()).unwrap();
        let then = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        std::fs::File::options().write(true).open(&shm).expect("an index beside the file").set_modified(then).unwrap();
        let before = written(&shm);
        for ids in [vec![a.uuid.clone(), b.uuid.clone()], vec![a.short_id(), b.uuid.to_uppercase()]] {
            let r = find("Zorbex".into(), "exact".into(), None, Some(40), Some(ids)).unwrap();
            assert_eq!(r.lines.len(), 5);
        }
        assert_eq!(written(&shm), before, "a search of Alpha and Beta opened Gamma");
        // A folder that isn't there is still refused, by ID and by name.
        let gone = "00000000-0000-4000-8000-000000000000".to_string();
        assert!(find("Zorbex".into(), "exact".into(), None, None, Some(vec![a.uuid.clone(), gone])).is_err());
        assert!(find("Zorbex".into(), "exact".into(), None, None, Some(vec!["No such folder".into()])).is_err());
        reg.find(&a.uuid).unwrap();
        assert_ne!(written(&shm), before, "the plain lookup no longer opens every folder: this test proves nothing");
    }

    /// A folder's face and colour are set from the window, together or one at a time,
    /// and the list that comes back shows what the folder holds. One is picked for a
    /// folder from what it is for, the next best each time it is asked, without changing
    /// anything. Runs after `exact_find_counts_every_folder`, which made Alpha and Beta.
    fn a_folders_look_is_set_from_the_window_and_picked_for_it() {
        let reg = Registry::from_env();
        let alpha = reg.find("Alpha").unwrap();
        let look = |list: &FolderList, uuid: &str| {
            let row = list.folders.iter().find(|f| f.uuid == uuid).expect("the folder in the list");
            (row.face.clone(), row.tint.clone())
        };
        let list = set_folder_look(alpha.uuid.clone(), Some("🌱".into()), Some("moss".into())).unwrap();
        assert_eq!(look(&list, &alpha.uuid), ("🌱".into(), "moss".into()));
        // One at a time: what is left out stays, and an empty one clears.
        let list = set_folder_look(alpha.uuid.clone(), None, Some("sky".into())).unwrap();
        assert_eq!(look(&list, &alpha.uuid), ("🌱".into(), "sky".into()));
        let list = set_folder_look(alpha.short_id(), Some(String::new()), None).unwrap();
        assert_eq!(look(&list, &alpha.uuid), (String::new(), "sky".into()));
        // A refusal changes nothing, and no other folder is touched by any of it.
        assert!(set_folder_look(alpha.uuid.clone(), Some("A".into()), Some("moss".into())).is_err());
        assert!(set_folder_look(alpha.uuid.clone(), Some("🌱".into()), Some("mauve".into())).is_err());
        assert!(set_folder_look("00000000-0000-4000-8000-000000000000".into(), Some("🌱".into()), None).is_err());
        let list = list_folders();
        assert_eq!(look(&list, &alpha.uuid), (String::new(), "sky".into()));
        let beta = reg.find("Beta").unwrap();
        assert_eq!(look(&list, &beta.uuid), (String::new(), String::new()));

        // Picked: a face on offer, in the colour it is offered in; the next is another;
        // asked the same again, the same; and the folder is as it was.
        reg.rename(&beta.uuid, "Garden").unwrap();
        let first = pick_folder_look(beta.uuid.clone(), 0).unwrap();
        assert_eq!((first.face.as_str(), first.tint.as_str()), ("🌱", "moss"));
        let second = pick_folder_look(beta.uuid.clone(), 1).unwrap();
        assert_ne!(second.face, first.face);
        assert!(faces::all().iter().any(|(e, t, _)| *e == second.face && *t == second.tint));
        assert_eq!(pick_folder_look(beta.uuid.clone(), 0).unwrap().face, first.face);
        let n = faces::all().len() as u32;
        assert_eq!(pick_folder_look(beta.uuid.clone(), n).unwrap().face, first.face, "past the last, round to the first");
        // Renamed, it is picked for afresh: the order kept was for the old name.
        reg.rename(&beta.uuid, "Beta").unwrap();
        // (Not "another than 🌱": nothing tells the faces apart for this name, so the first
        // is drawn from the folder's ID, and is that one once in as many runs as there are.)
        let afresh = faces::all()[faces::ranked("Beta", "", &beta.uuid, None)[0]].0;
        assert_eq!(pick_folder_look(beta.uuid.clone(), 0).unwrap().face, afresh);
        assert_eq!(look(&list_folders(), &beta.uuid), (String::new(), String::new()), "picking changes nothing");
        assert!(pick_folder_look("No such folder".into(), 0).is_err());
        assert!(!geniuz::embedding::model_is_here(), "and picking fetched no model");
        // Left as they were found, for the checks that follow.
        set_folder_look(alpha.uuid.clone(), None, Some(String::new())).unwrap();
        let offered = face_choices();
        assert_eq!(offered.tints, geniuz::folders::TINTS);
    }

    /// Keep writes to the folder picked on the page, else to the one the window shows,
    /// and to nothing when the window couldn't find its folder: never to My memory in
    /// its place, since a memory can't be moved once kept. Shares GENIUZ_HOME and the
    /// window's folder with the other test here, so it runs in it and puts both back.
    fn a_keep_goes_to_the_folder_picked_or_shown_and_nowhere_else() {
        let reg = Registry::from_env();
        let mine = reg.find(&first_uuid(&reg).unwrap()).unwrap();
        let side = reg.create("Side", "", None).unwrap();
        let count = |f: &Folder| DatabaseManager::open_existing(&f.db_path.to_string_lossy()).unwrap().count().unwrap();
        let in_mine = count(&mine);
        remember_memory(Some("picked".into()), "kept in the folder picked".into(), Some(side.short_id()), None, None).unwrap();
        assert_eq!((count(&side), count(&mine)), (1, in_mine), "the folder picked on the page");
        *SHOWN.lock().unwrap() = Shown::Folder(side.uuid.clone());
        remember_memory(Some("shown".into()), "kept in the folder shown".into(), None, None, None).unwrap();
        assert_eq!((count(&side), count(&mine)), (2, in_mine), "no folder picked: the one the window shows");
        *SHOWN.lock().unwrap() = Shown::Failed("The folder this window showed can't be found.".into());
        let r = remember_memory(Some("lost".into()), "kept nowhere".into(), None, None, None);
        assert!(r.is_err(), "kept with the window's folder unknown: {r:?}");
        assert_eq!((count(&side), count(&mine)), (2, in_mine), "nothing was kept anywhere");
        *SHOWN.lock().unwrap() = Shown::NotYet;
    }

    /// The save panel asks "Replace?" itself and then hands over the path. Picking
    /// the folder's own memory.db, or another folder's, is refused and changes nothing.
    fn export_never_writes_over_a_folder(work: &geniuz::folders::Folder) {
        let other = Registry::from_env().create("Other", "", None).unwrap();
        for target in [&work.db_path, &other.db_path] {
            let before = std::fs::read(target).unwrap();
            let r = export_memory_db_to(target.to_string_lossy().into_owned(), Some(work.short_id()));
            assert_eq!(std::fs::read(target).unwrap(), before, "{} was changed: {r:?}", target.display());
            assert!(r.unwrap_err().contains("never overwrites"));
        }
        let still = geniuz::folders::identity_at(&other.db_path).unwrap();
        assert_eq!(still.uuid, other.uuid, "the other folder is still itself");
    }

    /// An embedding service on this computer that answers as Ollama does, with the
    /// 384 numbers Geniuz's index holds. Returns its embedding address.
    fn embedding_service_here() -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { continue };
                let (mut got, mut buf) = (Vec::new(), [0u8; 4096]);
                let head_end = loop {
                    match s.read(&mut buf) {
                        Ok(0) | Err(_) => break None,
                        Ok(n) => got.extend_from_slice(&buf[..n]),
                    }
                    if let Some(i) = got.windows(4).position(|w| w == b"\r\n\r\n") { break Some(i + 4); }
                };
                let Some(head_end) = head_end else { continue };
                let head = String::from_utf8_lossy(&got[..head_end]).to_lowercase();
                let len = head.lines().find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
                while got.len() < head_end + len {
                    match s.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => got.extend_from_slice(&buf[..n]),
                    }
                }
                let body = if head.starts_with("post") {
                    format!("{{\"embeddings\":[[{}]]}}", vec!["0.1"; 384].join(","))
                } else {
                    "{\"models\":[]}".to_string()
                };
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
            }
        });
        format!("http://{}/api/embed", addr)
    }

    /// Nothing these tests do reaches a network: whatever isn't on this computer is asked for
    /// through a proxy that takes the connection and says nothing, until it is let go and
    /// closes each. What it returns lets go.
    fn no_network() -> impl Fn() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy = format!("http://{}", listener.local_addr().unwrap());
        let open = std::sync::Arc::new(std::sync::Mutex::new(Some(Vec::new())));
        let held = open.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if let Some(held) = held.lock().unwrap().as_mut() { held.push(stream); }
            }
        });
        for name in ["no_proxy", "all_proxy", "https_proxy", "http_proxy"] {
            std::env::remove_var(name);
        }
        for name in ["ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY"] {
            std::env::set_var(name, &proxy);
        }
        std::env::set_var("NO_PROXY", "127.0.0.1,localhost");
        move || drop(open.lock().unwrap().take())
    }

    /// The model comes first, as in the engine: memories kept without it wait for it, and
    /// none is sent to an embedding service, set up or not. What the page is told is what is
    /// so: that it is being fetched, that it failed, or nothing where a service stands in.
    /// Shares GENIUZ_HOME with the test below; run first, before anything there keeps.
    fn memories_wait_for_the_model_and_go_to_no_service(dir: &std::path::Path, let_go: impl Fn()) {
        struct Down;
        impl geniuz::embedding::EmbeddingBackend for Down {
            fn embed(&self, _: &str) -> Result<Vec<f32>, String> { Err("nothing can embed just now".into()) }
            fn name(&self) -> &str { "down" }
        }
        let until = |what: &str, is: &dyn Fn() -> bool| {
            let started = std::time::Instant::now();
            while !is() {
                assert!(started.elapsed() < std::time::Duration::from_secs(60), "never: {what}");
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        };
        assert!(!geniuz::embedding::model_is_here(), "a scratch home has no model");
        let reg = Registry::from_env();
        let notes = reg.create("Notes", "", None).unwrap();
        let db = DatabaseManager::open_existing(&notes.db_path.to_string_lossy()).unwrap();
        db.keep_with_backend("kept while nothing could embed it", "unembedded", None, Some(&Down)).unwrap();
        let waits = |when: &str| {
            assert_eq!(db.unembedded_memories().unwrap().len(), 1, "{when}: a memory kept earlier was sent to the service");
        };
        assert_eq!(folders_waiting(), [notes.db_path.to_string_lossy()], "the folder with a memory that waits, and no other");

        // A service is set up, and answers. The model could still be fetched: it is.
        std::env::set_var("GENIUZ_EMBED_URL", embedding_service_here());
        backfill_in_background(&reg);
        waits("as the window opens");
        let now = search_model();
        assert_eq!((now.state, now.stands_in), ("fetching", false));
        assert!(WAS_AWAY.load(std::sync::atomic::Ordering::SeqCst), "so that its coming is seen");
        until("the download is under way", &|| on_its_way(&dir.join("models")) == "fetching");
        assert_eq!(search_model().state, "fetching");

        // It fails: the service stands in for what is kept and looked for from now on, and
        // there is nothing to say. The memory from before still waits.
        let_go();
        until("it has failed", &|| geniuz::later::resting());
        let now = search_model();
        assert_eq!((now.state, now.stands_in), ("ready", true));
        backfill_in_background(&reg);
        waits("with the service standing in");

        // With no service it is said that it failed.
        std::env::remove_var("GENIUZ_EMBED_URL");
        assert_eq!(search_model().state, "failed");
        assert!(dir.join("models/fetch.failed").exists(), "there is a note of it");
        // And where the models can't have a directory (a drive that isn't there, one that can't be
        // written to) there is no note, and no more is said to be on its way.
        let file = dir.join("in-the-way");
        std::fs::write(&file, "").unwrap();
        std::env::set_var("GENIUZ_MODELS_PATH", file.join("models"));
        *LOOKED_THROUGH.lock().unwrap() = None;
        for _ in 0..3 {
            assert_eq!(on_its_way(&file.join("models")), "missing");
            assert_eq!(search_model().state, "failed");
        }
        assert!(LOOKED_THROUGH.lock().unwrap().is_none(), "and no folder's file is opened to find that out");
        std::env::remove_var("GENIUZ_MODELS_PATH");
        assert!(!geniuz::embedding::model_is_here(), "and no model was downloaded");
    }

    /// Folders searched together have one allowance for the memories that wait for their
    /// vectors: once it is spent, the folders after it are searched as they are.
    /// Shares GENIUZ_HOME with the test below, so it runs in it.
    fn folders_searched_together_share_one_allowance() {
        struct Down;
        impl geniuz::embedding::EmbeddingBackend for Down {
            fn embed(&self, _: &str) -> Result<Vec<f32>, String> { Err("nothing can embed just now".into()) }
            fn name(&self) -> &str { "down" }
        }
        struct Up;
        impl geniuz::embedding::EmbeddingBackend for Up {
            fn embed(&self, _: &str) -> Result<Vec<f32>, String> { Ok((0..384).map(|i| if i == 0 { 1.0 } else { 0.0 }).collect()) }
            fn name(&self) -> &str { "up" }
        }
        let reg = Registry::from_env();
        let waiting = |name: &str| {
            let db = DatabaseManager::open_existing(&reg.create(name, "", None).unwrap().db_path.to_string_lossy()).unwrap();
            db.keep_with_backend("the harbor plan", "harbor", None, Some(&Down)).unwrap();
            assert_eq!(db.unembedded_count().unwrap(), 1);
            db
        };
        let all = geniuz::window::Window::all();
        let (first, last) = (waiting("Searched first"), waiting("Searched last"));
        // Once they are made, which can take a busy computer longer than the allowance.
        let begun = std::time::Instant::now();
        let late = begun.checked_sub(geniuz::db::FILL_BUDGET + std::time::Duration::from_secs(1)).unwrap();
        let geniuz::db::Searched { entries: found, .. } = search_one(&first, "harbor", &all, 5, Some(&Up), begun).unwrap();
        assert_eq!((found.len(), first.unembedded_count().unwrap()), (1, 0), "within it, the memory gets its vector");
        let geniuz::db::Searched { entries: found, none_close, .. } = search_one(&last, "harbor", &all, 5, Some(&Up), late).unwrap();
        assert_eq!((found.len(), last.unembedded_count().unwrap()), (1, 1), "after it, it is found by its words and goes on waiting");
        assert!(!none_close);
    }

    /// A settings file that can't be read is reported on the page, with its path, not
    /// shown as the defaults. Shares GENIUZ_HOME with the test below, so it runs in it.
    fn a_damaged_settings_file_is_not_shown_as_defaults(dir: &std::path::Path) {
        let path = dir.join("settings.json");
        std::fs::write(&path, r#"{"autoupdate_enabled": false, "update_check_frequency": "manual",}"#).unwrap();
        let err = get_settings().expect_err("a damaged file is not shown as the defaults");
        assert!(err.contains(&path.display().to_string()), "{err}");
        std::fs::remove_file(&path).unwrap();
        assert_eq!(get_settings().unwrap(), Settings::default(), "with no file, the defaults are the settings");
    }

    /// Saving the settings page changes what was changed there, and leaves a change
    /// made elsewhere since the page was read (`geniuz settings set`, another program)
    /// as it is. Shares GENIUZ_HOME with the test below, so it runs in it.
    fn saving_the_settings_page_keeps_a_change_made_elsewhere() {
        let page = get_settings().unwrap();
        let mut elsewhere = Settings::load_strict().unwrap();
        elsewhere.set("autoupdate_enabled", "false").unwrap();
        elsewhere.extra.insert("added_later".into(), serde_json::json!(1));
        elsewhere.save().unwrap();
        let mut edited = page.clone();
        edited.autocorrect = !page.autocorrect;
        let shown = update_settings(SettingsPatch { settings: edited, loaded: Some(page.clone()) }).unwrap();
        assert_eq!(shown.autocorrect, !page.autocorrect, "the change made on the page");
        assert!(!shown.autoupdate_enabled, "the change made elsewhere is still there");
        assert_eq!(shown.extra.get("added_later"), Some(&serde_json::json!(1)), "and so is a field added elsewhere");
        assert_eq!(Settings::load_strict().unwrap(), shown, "as saved");
    }

    /// A window opens on the first folder where there is one, and on the first by name
    /// only where there is none. A first folder that is there and can't be used is not
    /// passed over in silence for another: as in 5.3.0, its reason is what the window shows.
    #[test]
    fn a_window_opens_on_another_folder_only_when_there_is_no_first_folder() {
        let tmp = std::env::temp_dir().join(format!("geniuz-first-uuid-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let home = |name: &str| {
            let h = tmp.join(name);
            std::fs::create_dir_all(&h).unwrap();
            let reg = Registry::new(&h);
            let work = reg.create("Work", "", None).unwrap();
            (reg, work)
        };
        // No first folder: the first in the list, as every list orders it (pinned first).
        let (reg, work) = home("fresh");
        assert_eq!(first_uuid(&reg).unwrap(), work.uuid);
        let zeta = reg.create("Zeta", "", None).unwrap();
        assert_eq!(first_uuid(&reg).unwrap(), work.uuid, "by name");
        reg.set_pinned("Zeta", true).unwrap();
        assert_eq!(first_uuid(&reg).unwrap(), zeta.uuid, "pinned first, as in the list");
        assert_eq!(first_uuid(&reg).unwrap(), reg.scan().folders[0].uuid);
        // A first folder: it, though another comes first by name.
        let (reg, _) = home("upgraded");
        reg.ensure_default().unwrap();
        assert_eq!(first_uuid(&reg).unwrap(), reg.find("My memory").unwrap().uuid);
        // A first folder that can't be used: its reason, not Work.
        let (reg, _) = home("damaged");
        std::fs::write(reg.home().join("memory.db"), b"").unwrap();
        let why = first_uuid(&reg).unwrap_err();
        assert!(why.contains("Couldn't identify"), "{why}");
        #[cfg(unix)]
        {
            let (reg, _) = home("unplugged");
            std::os::unix::fs::symlink(tmp.join("not-there").join("memory.db"), reg.home().join("memory.db")).unwrap();
            let why = first_uuid(&reg).unwrap_err();
            assert!(why.contains("unable to open database file"), "{why}");
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_build_made_to_be_tried_names_itself() {
        assert_eq!(version_shown("5.4.0", Some("test5")), "5.4.0 test5");
        for none in [None, Some(""), Some(" ")] {
            assert_eq!(version_shown("5.4.0", none), "5.4.0", "a release");
        }
    }

    #[test]
    fn an_older_command_is_told_from_one_of_this_version() {
        assert_eq!(older_command("geniuz 5.3.0\n", "5.4.0").as_deref(), Some("5.3.0"));
        assert_eq!(older_command("geniuz 5.4.0\n", "5.4.0"), None);
        assert_eq!(older_command("geniuz 5.10.0\n", "5.9.0"), None, "a newer one");
        for odd in ["", "geniuz", "geniuz \n", "error while loading shared libraries", "geniuz: not found"] {
            assert_eq!(older_command(odd, "5.4.0"), None, "{odd:?}");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir = std::env::temp_dir().join(format!("geniuz-said-test-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let program = |name: &str, body: &str| {
                let p = dir.join(name);
                std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
                p
            };
            let within = |p: &std::path::Path, ms| said_within(p, std::time::Duration::from_millis(ms));
            assert_eq!(within(&program("quick", "echo \"geniuz 5.3.0 $1\""), 5000).as_deref(), Some("geniuz 5.3.0 --version\n"));
            let began = std::time::Instant::now();
            assert_eq!(within(&program("stuck", "exec sleep 30"), 200), None);
            assert!(began.elapsed() < std::time::Duration::from_secs(10), "it was waited for");
            assert!(began.elapsed() < std::time::Duration::from_secs(10));
            assert_eq!(within(&program("leaves", "sleep 30 &\necho geniuz 5.3.0"), 5000).as_deref(), Some("geniuz 5.3.0\n"));
            assert!(began.elapsed() < std::time::Duration::from_secs(20), "what it left behind was waited for");
            // Left behind with nothing said: as long as the limit, and no longer.
            let began = std::time::Instant::now();
            assert_eq!(within(&program("silent", "sleep 15 &"), 300), None);
            assert!(began.elapsed() < std::time::Duration::from_secs(10), "what it left behind was waited for");
            assert_eq!(within(&dir.join("none"), 200), None);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// A first launch, before any folder is made, is told there are none, in the words
    /// the page knows (frontend/src/components/noFolders.js) and answers with its empty
    /// state and New folder button, not an error page.
    fn a_first_launch_with_no_folders_is_told_so() {
        assert!(Registry::from_env().scan().folders.is_empty());
        let said = bind_current_folder().err().unwrap();
        assert!(said.starts_with("There are no folders yet."), "{said}");
        assert!(open_db().err().unwrap().starts_with("There are no folders yet."));
        // As a launch that hasn't looked yet, for what the other tests here do.
        *SHOWN.lock().unwrap() = Shown::NotYet;
    }

    /// Find's Exact mode returns lines, the harvest and the scope, from the
    /// data folder GENIUZ_HOME names (a scratch one here, never a real one).
    #[test]
    fn find_exact_returns_lines_harvest_and_scope() {
        let dir = std::env::temp_dir().join(format!("geniuz-find-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("GENIUZ_HOME", &dir);
        // No keep here reaches the search helper of the person running the tests: on
        // Linux it listens under XDG_RUNTIME_DIR, and on Windows on a pipe named for the
        // user, wherever GENIUZ_HOME is. These tests' helper has a name of its own.
        std::env::set_var("GENIUZ_EMBED_SOCKET", format!("dashboard-test-{}", std::process::id()));
        std::env::remove_var("XDG_RUNTIME_DIR");
        // Before a download the engine is tried in a throwaway copy of the program, which
        // here is this test runner: it would run every test once more first, for longer, on a
        // busy computer, than the minute the download is waited for. This says not to.
        std::env::set_var("GENIUZ_ENGINE_CHECK", "1");
        let let_go = no_network();
        a_first_launch_with_no_folders_is_told_so();
        memories_wait_for_the_model_and_go_to_no_service(&dir, let_go);
        folders_searched_together_share_one_allowance();
        // Every keep below embeds with the service here: the built-in model's directory
        // can't be made (a file stands where it would go), so nothing is downloaded.
        let no_models = dir.join("no-models");
        std::fs::write(&no_models, "").unwrap();
        std::env::set_var("GENIUZ_MODELS_PATH", no_models.join("models"));
        std::env::set_var("GENIUZ_EMBED_URL", embedding_service_here());
        // A data directory made by 5.3.1 has no first folder: the window opens on the first
        // by name, this one, not the Notes the backfill check above kept in.
        let _ = Registry::from_env().create("Desk", "", None);
        let db = open_db().unwrap();
        db.keep("Roundup\nCubic reviewed the PR; see 13625F6B:D824ADA7.\nDevin filed issues.", "reviews", None).unwrap();
        db.keep("Asked Devin to retest.", "follow-up", None).unwrap();

        let r = find("Devin".into(), "exact".into(), Some("24h".into()), None, None).unwrap();
        let lines: Vec<&str> = r.lines.iter().map(|l| l.line.as_str()).collect();
        assert_eq!(lines, ["Asked Devin to retest.", "Devin filed issues."]);
        assert!(r.memories.is_empty());
        assert_eq!(r.searched, 2);
        assert_eq!(r.scope, "searched: 2 memories · since 24h · grep \"Devin\" · 2 lines in 2 memories");

        let r = find("\"the PR\" Cubic".into(), "exact".into(), None, None, None).unwrap();
        assert_eq!(r.lines.len(), 1);
        assert_eq!(r.pointers, ["13625F6B:D824ADA7"]);
        assert!(find("x".into(), "exact".into(), Some("someday".into()), None, None).is_err());
        exact_find_counts_every_folder();
        a_page_is_given_the_folder_it_names_whatever_the_window_shows();
        lately_is_the_newest_of_every_folder_with_each_ones_folder();
        a_folders_look_is_set_from_the_window_and_picked_for_it();
        #[cfg(unix)]
        a_search_opens_only_the_folders_it_searches();
        export_takes_the_folder_picked(&dir);
        a_keep_goes_to_the_folder_picked_or_shown_and_nowhere_else();
        a_damaged_settings_file_is_not_shown_as_defaults(&dir);
        saving_the_settings_page_keeps_a_change_made_elsewhere();
        std::fs::remove_dir_all(&dir).ok();
    }
}
