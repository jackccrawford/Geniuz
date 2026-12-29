//! Folders: the named memory stores Geniuz can see.
//!
//! A folder is a directory holding one `memory.db`, whose identity lives in
//! that file's `_meta` table. Geniuz looks in exactly two kinds of place: its
//! data directory, and the directories a person added on purpose (the allow
//! list). It never searches the disk. Each of those is read one level down,
//! so moving a folder into `archive/` is all it takes to retire it.
//!
//! The list decides what Geniuz shows. File permissions decide who can read,
//! so an unreadable file is left out of the folders, and named with the reason.
//!
//! A folder can be relocated but not copied. Its UUID and the UUID of every
//! memory in it are permanent, and addresses throughout other memories depend
//! on them, so nothing here may ever issue a new UUID to data that already has
//! one. Identity comes from `_meta`, not the directory name, so a copy under a
//! new directory name is still recognised as the same folder. `add` refuses a copy
//! outright. If one appears later, every copy is blocked until one is moved,
//! because nothing can tell which is the original, and guessing wrong would fork
//! the history. Nothing here ever deletes a file.
//!
//! `relocate` is the supported way to move a folder. Copying a live database by
//! hand can miss whatever is still in its `-wal` file, so relocating flushes
//! that file and holds off writers first.
//!
//! Reads use a read-only connection and never `DatabaseManager::new`, which
//! applies the schema on open: listing must not change a file it doesn't own.

use crate::db::MemoryEntry;
use crate::embedding::EmbeddingBackend;
use crate::window::Window;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

const DB_FILE: &str = "memory.db";
/// The file name before Geniuz 4.0: found only to say what to do with it.
const OLD_DB_FILE: &str = "station.db";
const ADDED_FILE: &str = "added-folders";
const PINNED_FILE: &str = "pinned-folders";
const ARCHIVE_DIR: &str = "archive";
const MOVED_MARK: &str = ".moved-";
const MOVING_PREFIX: &str = ".moving-";
const ABANDONED_MARK: &str = ".abandoned-";
const LOCK_FILE: &str = "registry.lock";
const FENCE_TRIGGER: &str = "geniuz_moved_away";
/// In a hidden copy: held locked by the process moving it, so a lock that can be
/// taken proves that process has stopped. The system releases it if the process dies.
const MOVE_OWNER: &str = "move-owner";
/// In a hidden copy: written once the original is fenced, as proof that the copy is
/// final. Without this or a fenced original, the copy may have fallen behind.
const MOVE_COMMITTED: &str = "move-committed";
/// A file in a hidden copy: one random word naming the move that is making it,
/// written before anything is copied.
const MOVE_TOKEN: &str = "move-token";
/// A `_meta` key in the original: the same word, written in the transaction that
/// closes it. So a closed original says which copy it was closed for.
const KEY_MOVING_TO: &str = "moving_to";
const DOTFILE: &str = ".geniuz-folder";
const DEFAULT_NAME: &str = "My memory";
const MAX_NAME: usize = 60;
const SHORT_ID: usize = 8;

const KEY_UUID: &str = "folder_uuid";
const KEY_NAME: &str = "folder_name";
const KEY_DESCRIPTION: &str = "folder_description";
const KEY_CREATED: &str = "folder_created";
const KEY_FACE: &str = "folder_face";
const KEY_TINT: &str = "folder_tint";

/// The colours a folder's face can be given, by name. A name and not a colour value:
/// each surface draws it in its own palette, in light and in dark, and one that knows
/// no colours (the command line, a Geniuz from before 5.4.0) shows the face as it
/// always has. A name not on this list, in a file written elsewhere, is read as none.
pub const TINTS: &[&str] = &["teal", "moss", "amber", "coral", "rose", "plum", "sky", "slate"];

#[derive(Debug, Clone, PartialEq)]
pub struct Folder {
    pub uuid: String,
    pub name: String,
    pub description: String,
    /// One emoji its writer chose to show beside its name. Empty when none was chosen.
    pub face: String,
    /// The colour of its face, one of [`TINTS`]. Empty when none was chosen.
    pub tint: String,
    pub created: String,
    pub db_path: PathBuf,
}

impl Folder {
    /// First eight characters, the form used in addresses like `13625F6B:3487B9B0`.
    pub fn short_id(&self) -> String {
        self.uuid.chars().take(SHORT_ID).collect::<String>().to_uppercase()
    }

    /// How many memories it holds and when the last was written.
    pub fn stats(&self) -> Result<(i64, Option<String>), String> {
        let conn = open_read_only(&self.db_path)?;
        conn.query_row("SELECT COUNT(*), MAX(created_at) FROM memories", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .map_err(|e| format!("Couldn't read {}: {}", self.db_path.display(), e))
    }

    /// How many memories it holds, and how many of them search by meaning can find. The file
    /// is only read.
    pub fn searchable(&self) -> Result<(usize, usize), String> {
        let conn = open_read_only(&self.db_path)?;
        let cant = |e: rusqlite::Error| format!("Couldn't read {}: {}", self.db_path.display(), e);
        let table: i64 = conn
            .query_row("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'memory_embeddings'", [], |r| r.get(0))
            .map_err(cant)?;
        let found = if table == 0 { "0".to_string() } else {
            format!("(SELECT count(*) FROM memory_embeddings e JOIN memories m ON m.memory_uuid = e.memory_uuid WHERE {})", crate::db::usable_sql("e.embedding"))
        };
        conn.query_row(&format!("SELECT (SELECT count(*) FROM memories), {found}"), [], |r| Ok((r.get::<_, i64>(0)? as usize, r.get::<_, i64>(1)? as usize)))
            .map_err(cant)
    }

    /// How many images it holds that can be shown; `None` for a file from before images.
    pub fn images(&self) -> Result<Option<usize>, String> {
        let conn = open_read_only(&self.db_path)?;
        crate::db::image_totals(&conn)
            .map(|t| t.map(|(count, _, _)| count))
            .map_err(|e| format!("Couldn't read {}: {}", self.db_path.display(), e))
    }
}

/// A folder with more than one copy. Every copy is blocked until one is moved.
#[derive(Debug, Clone, PartialEq)]
pub struct Blocked {
    pub uuid: String,
    pub name: String,
    pub db_path: PathBuf,
    /// Where another copy is.
    pub other: PathBuf,
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct Scan {
    pub folders: Vec<Folder>,
    pub blocked: Vec<Blocked>,
    /// Added directories that can't be reached right now, such as an unplugged drive,
    /// or that are there but empty: see [`out_of_reach_why`]. One that is there but
    /// can't be listed is in `unreadable`, as a directory Geniuz can't look in.
    pub unavailable: Vec<PathBuf>,
    /// Why the first folder couldn't be opened, when it couldn't (a file from before
    /// Geniuz 4.0, say), so lists can say so rather than just "unavailable".
    pub first_folder_problem: Option<String>,
    /// Folders still in a pre-4.0 `station.db`: not opened, but named, so they
    /// don't vanish from lists without a word.
    pub old_format: Vec<PathBuf>,
    /// Interrupted moves whose original can't be reached, so can't be settled yet.
    pub pending_moves: Vec<PathBuf>,
    /// Folders whose file is there but can't be opened or read, or whose move is final
    /// but can't be finished yet, each with the reason, so they don't vanish from lists
    /// without a word. The first folder's is said in `first_folder_problem` instead.
    /// Directories Geniuz can't look in where a folder could be are here too.
    pub unreadable: Vec<(PathBuf, String)>,
}

impl Scan {
    /// Whether nothing at all was found: no folder, and nothing that may be one but can't
    /// be used. Only then is "there are no folders yet" true.
    pub fn is_empty(&self) -> bool {
        self.folders.is_empty()
            && self.blocked.is_empty()
            && self.unavailable.is_empty()
            && self.first_folder_problem.is_none()
            && self.old_format.is_empty()
            && self.pending_moves.is_empty()
            && self.unreadable.is_empty()
    }
}

/// What a command found to open: the file, and the ID of the folder it was found as,
/// where it is a folder (a file GENIUZ_DB names may be none).
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub path: PathBuf,
    pub uuid: Option<String>,
}

impl From<Folder> for Found {
    fn from(f: Folder) -> Self {
        Found { path: f.db_path, uuid: Some(f.uuid) }
    }
}

/// How many times [`open_found`] looks for a folder that moved while it was opened.
const OPEN_TRIES: usize = 3;

/// Open the folder `find` finds, and make sure it is that folder. Between finding a
/// file and opening it, another program can move the folder (`folder move`, or an
/// archive) and something else can be put at the place it left: a keep would then land
/// in a folder nobody named, and say it had been kept. So the file's ID is read, without
/// changing anything, before it is opened (opening brings a file's schema up to date and
/// sets its journal), and again through the opened file; if it differs, or the file is
/// gone, the folder is looked for again, a few times with a short pause, and then
/// refused. Never creates a store.
pub fn open_found(find: impl Fn() -> Result<Found, String>) -> Result<crate::db::DatabaseManager, String> {
    let mut found = find()?;
    let mut last = String::new();
    let moved = |want: &str| format!(
        "The folder {} was being moved by another program, and wasn't found where it went. \
         Nothing was changed; try again in a moment.",
        want.chars().take(SHORT_ID).collect::<String>().to_uppercase()
    );
    for n in 1..=OPEN_TRIES {
        // Something else at the path (another folder, or a file that is no folder) is
        // not opened at all. A missing file is opened, which changes nothing and says why.
        let other = match &found.uuid {
            Some(want) if !absent(&found.path) => {
                !identity::read_identity(&found.path).is_some_and(|f| f.uuid.eq_ignore_ascii_case(want))
            }
            _ => false,
        };
        let opened = if other {
            Err(None)
        } else {
            crate::db::DatabaseManager::open_existing(&found.path.to_string_lossy()).map_err(Some)
        };
        let failed = match opened {
            Err(None) => {
                last = moved(found.uuid.as_deref().unwrap_or_default());
                false
            }
            Ok(db) => match &found.uuid {
                None => return Ok(db),
                Some(want) if db.folder_uuid().is_some_and(|got| got.eq_ignore_ascii_case(want)) => return Ok(db),
                Some(want) => {
                    last = moved(want);
                    false
                }
            },
            Err(Some(e)) => {
                last = e;
                true
            }
        };
        if n == OPEN_TRIES {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        let again = find()?;
        // A file found again just where it was, that still can't be opened, says why at
        // once: that is no move.
        if failed && again == found && std::fs::symlink_metadata(&found.path).is_ok() {
            return Err(last);
        }
        found = again;
    }
    Err(last)
}

/// The result of a move. `left_behind` is set when it crossed drives.
#[derive(Debug)]
pub struct Relocated {
    pub folder: Folder,
    pub left_behind: Option<PathBuf>,
}

pub struct Registry {
    home: PathBuf,
}

/// How long a lookup waits for another program to finish changing the folders.
const CHANGE_WAIT: std::time::Duration = std::time::Duration::from_secs(if cfg!(test) { 2 } else { 10 });

impl Registry {
    pub fn new(home: impl Into<PathBuf>) -> Self {
        Self { home: home.into() }
    }

    /// The registry for this user's data directory.
    pub fn from_env() -> Self {
        Self::new(crate::data_dir())
    }

    /// The data directory this registry reads.
    pub fn home(&self) -> &Path {
        &self.home
    }

    fn added_path(&self) -> PathBuf {
        self.home.join(ADDED_FILE)
    }

    /// The database of the first folder.
    fn default_db(&self) -> PathBuf {
        self.home.join(DB_FILE)
    }

    /// Create a first folder at the root and give it an identity in place, as Geniuz
    /// before 5.3.1 did on every start. The file never moves, and older versions can
    /// still open it. Nothing but tests calls it now: from 5.3.1 nothing makes a first
    /// folder, and tests use it to make a data directory as an older Geniuz left it.
    pub fn ensure_default(&self) -> Result<PathBuf, String> {
        let db = self.default_db();
        // A first folder from before Geniuz 4.0 was station.db. Making a new, empty
        // memory.db beside it would hide its memories without a word, so it's refused
        // with the way forward instead.
        let old = self.home.join(OLD_DB_FILE);
        if !db.exists() && old.exists() && in_current_format(&old) {
            return Err(format!(
                "Your first folder is {}, under the name an older Geniuz gave it. It is already in the current \
                 format, so it needs only its new name: quit everything that has it open, then rename it memory.db, \
                 with its -wal and -shm files if they are there.",
                old.display()
            ));
        }
        if !db.exists() && old.exists() {
            return Err(format!(
                "Your first folder is {}, from a Geniuz before 4.0. Back it up and run {} on it, \
                 then rename it memory.db.",
                old.display(),
                crate::db::MIGRATION_SCRIPT
            ));
        }
        if !db.exists() {
            crate::db::DatabaseManager::new(&db.to_string_lossy())?;
        }
        stamp(&db, DEFAULT_NAME)?;
        Ok(db)
    }

    /// The first folder, where there is one, given an identity in place as before 5.3.1;
    /// or why it can't be read, when it is one from before Geniuz 4.0 and nothing has
    /// taken its place: said, so its memories don't vanish without a word. Makes no
    /// first folder where there is none.
    fn root_problem(&self) -> Result<(), String> {
        let db = self.default_db();
        // A second name of the moved first folder's file is not opened (see first.rs).
        if first::second_name_at_root(&self.home) {
            return Ok(());
        }
        // Anything there at all, a link whose file is gone (a drive not plugged in) too,
        // or a place that can't be looked in, is the first folder: said when it can't be
        // used, as before 5.3.1, never taken for there being none, which would hide its
        // memories without a word.
        if !absent(&db) {
            if !db.exists() {
                // What 5.3.0 said, trying to open it.
                crate::db::DatabaseManager::open_existing(&db.to_string_lossy())?;
            }
            return identity::stamp(&db, DEFAULT_NAME);
        }
        let old = self.home.join(OLD_DB_FILE);
        // Nothing at the root because the first folder has a directory of its own now:
        // a station.db beside it is named as one beside the first folder (see scan).
        if !old.exists() || self.first_noted().is_some() {
            return Ok(());
        }
        if in_current_format(&old) {
            return Err(format!(
                "Your first folder is {}, under the name an older Geniuz gave it. It is already in the current \
                 format, so it needs only its new name: quit everything that has it open, then rename it memory.db, \
                 with its -wal and -shm files if they are there.",
                old.display()
            ));
        }
        Err(format!(
            "Your first folder is {}, from a Geniuz before 4.0. Back it up and run {} on it, \
             then rename it memory.db.",
            old.display(),
            crate::db::MIGRATION_SCRIPT
        ))
    }

    /// The directories Geniuz reads, data directory first.
    pub fn added(&self) -> Vec<PathBuf> {
        std::fs::read_to_string(self.added_path())
            .map(|s| {
                s.lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(PathBuf::from)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Everything visible right now, resolving duplicates by list order.
    pub fn scan(&self) -> Scan {
        self.scan_with(None)
    }

    /// The same, for a program that asks again and again: a folder's file is opened
    /// only when it has changed since `seen` last read it. See [`Remembered`].
    pub fn scan_remembering(&self, seen: &mut Remembered) -> Scan {
        self.scan_with(Some(seen))
    }

    fn scan_with(&self, mut seen: Option<&mut Remembered>) -> Scan {
        let mut out = Scan::default();
        // A first folder made by a Geniuz before 5.3.1 is read where it is; none is made,
        // and none is moved: only what a move left is finished (see first.rs).
        self.tidy_root();
        if let Err(e) = self.root_problem() {
            out.unavailable.push(self.home.clone());
            out.first_folder_problem = Some(e);
        }

        let mut roots = vec![self.home.clone()];
        let mut unlisted = Vec::new();
        for dir in self.added() {
            // A directory on the list that holds nothing at all is most often a mount
            // point with its drive not mounted, which stays behind empty: out of reach,
            // not an empty place. (One emptied by a move leaves the list; see relocate.)
            let listing = std::fs::read_dir(&dir).map(|mut es| es.next().is_none());
            let empty = matches!(listing, Ok(true));
            // One that is there but can't be listed is a directory Geniuz can't look in:
            // named as one it can list but not search is, and still read for what can be.
            if let (true, Err(e)) = (dir.is_dir(), &listing) {
                unlisted.push((dir.clone(), format!("Couldn't look in {}: {}", dir.display(), e)));
            }
            if dir.is_dir() && !empty {
                roots.push(dir);
            } else {
                out.unavailable.push(dir);
            }
        }

        // A station.db with no memory.db beside it is a folder from before 4.0. The
        // first folder's is reported above; any other is listed here.
        for root in &roots {
            let mut dirs = vec![root.clone()];
            if let Ok(entries) = std::fs::read_dir(root) {
                dirs.extend(entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
            }
            for dir in dirs {
                if canonical(&dir) == canonical(&self.home) {
                    // One beside the first folder's memory.db holds memories that no
                    // list shows: an older Geniuz made that memory.db beside it, empty.
                    // It stays named once that memory.db has moved into its own directory.
                    if dir.join(OLD_DB_FILE).is_file() && (dir.join(DB_FILE).is_file() || self.first_noted().is_some()) {
                        out.old_format.push(dir.join(OLD_DB_FILE));
                    }
                    continue;
                }
                if dir.join(OLD_DB_FILE).is_file() && !dir.join(DB_FILE).exists() {
                    out.old_format.push(dir.join(OLD_DB_FILE));
                }
            }
        }

        let (found, paused, unreadable) = read_all(&roots, seen.as_deref_mut());
        let mut changed = false;
        let mut stuck = Vec::new();
        for root in &roots {
            changed |= finish_interrupted_moves(root, &found, &paused, &mut out.pending_moves, &mut stuck);
        }
        let (found, unreadable) = if changed {
            let (found, _, unreadable) = read_all(&roots, seen.as_deref_mut());
            (found, unreadable)
        } else {
            (found, unreadable)
        };
        let first = canonical(&self.default_db());
        out.unreadable = unreadable
            .into_iter()
            .filter(|(db, _)| out.first_folder_problem.is_none() || canonical(db) != first)
            .collect();
        out.unreadable.extend(unlisted);
        out.unreadable.extend(stuck);
        self.settle(&mut out, found);
        out
    }

    /// Sort what was found into usable folders and blocked copies.
    fn settle(&self, out: &mut Scan, found: Vec<Folder>) {
        let mut same_id: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for f in &found {
            same_id.entry(f.uuid.to_lowercase()).or_default().push(f.db_path.clone());
        }
        for folder in found {
            let paths = &same_id[&folder.uuid.to_lowercase()];
            if paths.len() > 1 {
                let other = paths.iter().find(|p| **p != folder.db_path).cloned().unwrap_or_default();
                let reason = if same_file(&folder.db_path, &other) {
                    // Each name would keep its own -wal file, which can corrupt the store.
                    "has two names for one file, which isn't safe"
                } else {
                    "has two copies, and nothing can tell which is the original"
                };
                out.blocked.push(Blocked {
                    reason: reason.to_string(),
                    uuid: folder.uuid,
                    name: folder.name,
                    db_path: folder.db_path,
                    other,
                });
            } else {
                out.folders.push(folder);
            }
        }
        // Pinned first, then by name, so every surface offers the same order.
        let pinned = self.pinned();
        out.folders.sort_by_key(|f| {
            (!pinned.iter().any(|p| p.eq_ignore_ascii_case(&f.uuid)), name_key(&f.name))
        });
    }

    /// The UUIDs of pinned folders. A pin outlives a rename or a move.
    pub fn pinned(&self) -> Vec<String> {
        std::fs::read_to_string(self.home.join(PINNED_FILE))
            .map(|s| s.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect())
            .unwrap_or_default()
    }

    /// Put a folder first in this list, or back in its place. The dashboard's sidebar has
    /// its own orders and holds nothing on top.
    pub fn set_pinned(&self, query: &str, on: bool) -> Result<Folder, String> {
        self.with_registry_lock(|| {
            let folder = self.find_now(query)?;
            let mut all = self.pinned();
            all.retain(|p| !p.eq_ignore_ascii_case(&folder.uuid));
            if on {
                all.push(folder.uuid.clone());
            }
            let body: String = all.iter().map(|p| format!("{}\n", p)).collect();
            write_atomic(&self.home.join(PINNED_FILE), &body)?;
            Ok(folder)
        })
    }

    /// Find a folder by name (ignoring case), UUID, or the first eight
    /// characters of its UUID. A name or UUID that matches nothing is an error:
    /// a typo must never send a memory somewhere else.
    pub fn find(&self, query: &str) -> Result<Folder, String> {
        self.find_with(query, None).map_err(|miss| {
            // One that is put away is said to be: it isn't gone, and a new one of its name
            // would stand in its way.
            let away = |f: &Folder| name_key(&f.name) == name_key(query) || f.short_id().eq_ignore_ascii_case(query.trim()) || f.uuid.eq_ignore_ascii_case(query.trim());
            match (&miss, self.archived().iter().find(|f| away(f))) {
                (Miss::Nowhere, Some(f)) => format!("No folder called \"{}\" is in use. {} ({}) is archived, with everything in it. To bring it back: geniuz folders {} --restore", query, f.name, f.short_id(), f.short_id()),
                _ => miss.asked_for(query),
            }
        })
    }

    /// The same, for a program that asks again and again (the desktop window looks its
    /// folder up for everything it shows): a folder's file is opened only when it has
    /// changed since `seen` last read it, as in [`Registry::scan_remembering`]. What is
    /// found is still to be opened through [`open_found`], which reads the file's own ID.
    pub fn find_remembering(&self, query: &str, seen: &mut Remembered) -> Result<Folder, String> {
        self.find_with(query, Some(seen)).map_err(|miss| miss.asked_for(query))
    }

    fn find_with(&self, query: &str, mut seen: Option<&mut Remembered>) -> Result<Folder, Miss> {
        let found = find_in(&self.scan_with(seen.as_deref_mut()), query);
        // Looked at in the instant it is moved, a folder is in neither place: told it
        // isn't here, an agent may make another of that name. So before that is said, a
        // change under way is waited for, and the folders are looked at again.
        if !matches!(found, Err(Miss::Nowhere)) {
            return found;
        }
        let changing = self.change_under_way(CHANGE_WAIT);
        find_in(&self.scan_with(seen), query).map_err(|miss| match miss {
            Miss::Nowhere if changing => Miss::Changing,
            other => other,
        })
    }

    /// Wait, for `at_most`, until no other program is changing the folders, and say
    /// whether one still is. Where the lock can't be opened there is nothing to wait for.
    fn change_under_way(&self, at_most: std::time::Duration) -> bool {
        let Ok(lock) = std::fs::File::open(self.home.join(LOCK_FILE)) else { return false };
        let until = std::time::Instant::now() + at_most;
        while matches!(lock.try_lock(), Err(std::fs::TryLockError::WouldBlock)) {
            if std::time::Instant::now() >= until {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        false
    }

    /// [`Registry::find`], as the folders are at this moment: for a change that holds the
    /// folders' lock itself, and would wait for its own.
    fn find_now(&self, query: &str) -> Result<Folder, String> {
        find_in(&self.scan(), query).map_err(|miss| miss.asked_for(query))
    }

    /// Which database a command reads. In order: the `--in` flag, the `GENIUZ_DB`
    /// file path, a `.geniuz-folder` file here or in a parent directory, then the
    /// first folder ("My memory"), where a data directory from before 5.3.1 has one. Writing doesn't use this: a keep goes only to the
    /// folder it names (see `get_db_to_keep` in main.rs, and the MCP keep tool).
    pub fn resolve(
        &self,
        flag: Option<&str>,
        env_db: Option<&str>,
        cwd: Option<&Path>,
    ) -> Result<PathBuf, String> {
        self.resolve_found(flag, env_db, cwd).map(|found| found.path)
    }

    /// The same, with the ID of the folder found, where it is a folder, so that what is
    /// opened can be checked against it: see [`open_found`].
    pub fn resolve_found(
        &self,
        flag: Option<&str>,
        env_db: Option<&str>,
        cwd: Option<&Path>,
    ) -> Result<Found, String> {
        match self.chosen(flag, env_db, cwd)? {
            Some(found) => Ok(found),
            None => self.first_folder(),
        }
    }

    /// The folder named, or set for this place, if one was.
    fn chosen(&self, flag: Option<&str>, env_db: Option<&str>, cwd: Option<&Path>) -> Result<Option<Found>, String> {
        if let Some(q) = flag {
            return self.find(q).map(|f| Some(f.into()));
        }
        if let Some(path) = env_db.filter(|s| !s.is_empty()) {
            let path = PathBuf::from(path);
            // GENIUZ_DB naming the first folder's old place, which it has left for a
            // directory of its own, with no link there: it means the first folder, not a
            // new, empty file there.
            if absent(&path) && self.is_root_path(&path) && self.first_noted().is_some() {
                return self.first_folder().map(Some);
            }
            return Ok(Some(Found { path, uuid: None }));
        }
        if let Some(dir) = cwd {
            // Someone meant one folder to be read here. Another in its stead, or every folder,
            // is no answer to a file that can't be used.
            match read_dotfile(dir) {
                Some((file, Ok(q))) => return self.find_with(&q, None).map(|f| Some(f.into())).map_err(|miss| miss.named_in(&file)),
                Some((file, Err(why))) => {
                    let file = on_one_line(&file.display().to_string());
                    return Err(format!("No folder was named, and {file} wasn't used because {why}. {ONLY_A_PLAIN_FILE}"));
                }
                None => {}
            }
        }
        Ok(None)
    }

    /// The first folder, for a read that names none, or why there is none to read.
    fn first_folder(&self) -> Result<Found, String> {
        let noted = self.first_noted().is_some();
        // Settled before any scan, as 5.3.0 did: a first folder that can't be used, or
        // none, is said without opening every folder (a window asks every few seconds).
        // Once the first folder has been moved (the note names it), the root is not it.
        if !noted {
            self.root_problem()?;
            if absent(&self.default_db()) {
                return Err(NO_FOLDER_NAMED.to_string());
            }
        }
        let mut scan = self.scan();
        let mut first = self.first_folder_in(&scan);
        // A note naming a folder the scan didn't hold: the scan may have run while
        // `folder move-first` was moving it. Looked for once more before saying so.
        if first.is_none() && noted {
            scan = self.scan();
            first = self.first_folder_in(&scan);
        }
        let Some((path, uuid)) = first else {
            // A station.db from before 4.0 with nothing in its place says what to do with it.
            return Err(scan.first_folder_problem.unwrap_or_else(|| NO_FOLDER_NAMED.to_string()));
        };
        // A file at the root that can't be identified is refused with the reason, as
        // before 5.3.1, rather than read, which would make it a folder.
        if canonical(&path) == canonical(&self.default_db()) {
            if let Some(why) = scan.first_folder_problem {
                return Err(why);
            }
        }
        if let Some(b) = scan.blocked.iter().find(|b| canonical(&b.db_path) == canonical(&path)) {
            return Err(format!(
                "Your first folder {}: {}. Move it out of Geniuz's reach first.",
                b.reason,
                b.other.display()
            ));
        }
        Ok(Found { path, uuid })
    }

    /// Whether `path` names the data directory's own `memory.db`, however it is written.
    fn is_root_path(&self, path: &Path) -> bool {
        let root = self.default_db();
        path == root
            || (path.file_name() == root.file_name()
                && path.parent().is_some_and(|p| canonical(p) == canonical(&self.home)))
    }

    /// Create a folder, in the data directory unless `at` names another place.
    /// A new place goes on the allow list so the folder can be seen.
    pub fn create(&self, name: &str, description: &str, at: Option<&Path>) -> Result<Folder, String> {
        self.with_registry_lock(|| self.create_unlocked(name, description, at))
    }

    fn create_unlocked(&self, name: &str, description: &str, at: Option<&Path>) -> Result<Folder, String> {
        let name = validate_name(name)?;
        let description = validate_description(description)?;
        self.check_name_free(&name, None)?;

        let parent = at.unwrap_or(&self.home);
        let uuid = uuid::Uuid::new_v4().to_string().to_uppercase();
        let db = parent.join(&uuid).join(DB_FILE);
        crate::db::DatabaseManager::new(&db.to_string_lossy())?;

        let conn = open_read_write(&db)?;
        set_meta(&conn, KEY_UUID, &uuid)?;
        set_meta(&conn, KEY_NAME, &name)?;
        set_meta(&conn, KEY_CREATED, &now())?;
        if !description.is_empty() {
            set_meta(&conn, KEY_DESCRIPTION, &description)?;
        }
        drop(conn);

        if at.is_some() {
            self.remember_added_unlocked(parent)?;
        }
        read_identity(&db).ok_or_else(|| format!("Couldn't read {} after creating it", db.display()))
    }

    /// Put a directory on the allow list. All or nothing: if anything in it
    /// would duplicate a folder already here, nothing is added or changed.
    ///
    /// A `memory.db` written by an older Geniuz gets an identity, named after
    /// its directory, unless it shares memories with a folder already here:
    /// that makes it a copy, and a new folder UUID would give the same memories
    /// two identities. A database from anything else has no identity and is
    /// left untouched, so adding a directory of them finds nothing.
    pub fn add(&self, dir: &Path) -> Result<Vec<Folder>, String> {
        self.with_registry_lock(|| self.add_unlocked(dir))
    }

    fn add_unlocked(&self, dir: &Path) -> Result<Vec<Folder>, String> {
        let dir = std::fs::canonicalize(dir)
            .map(plain_path)
            .map_err(|e| format!("Couldn't open {}: {}", dir.display(), e))?;
        if dir == canonical(&self.home) || self.added().iter().any(|d| canonical(d) == dir) {
            return Err(format!("{} is already added.", dir.display()));
        }

        let existing = self.scan();
        let mut uuids: HashMap<String, PathBuf> = existing
            .folders
            .iter()
            .map(|f| (f.uuid.to_lowercase(), f.db_path.clone()))
            .collect();
        uuids.extend(existing.blocked.iter().map(|b| (b.uuid.to_lowercase(), b.db_path.clone())));
        let mut shorts: HashMap<String, PathBuf> =
            uuids.iter().map(|(u, db)| (u.chars().take(SHORT_ID).collect(), db.clone())).collect();
        let mut names: HashMap<String, PathBuf> = existing
            .folders
            .iter()
            .map(|f| (name_key(&f.name), f.db_path.clone()))
            .collect();
        // Every memory ID already here. Copies can differ in identity and in their
        // oldest memories, so only comparing all of them can establish this.
        let mut memories: HashMap<String, PathBuf> = HashMap::new();
        for f in &existing.folders {
            for id in memory_ids(&f.db_path) {
                memories.insert(id, f.db_path.clone());
            }
        }

        // Check everything before writing anything.
        let mut to_stamp = Vec::new();
        let (mut found, mut inside_home) = (0, 0);
        for db in candidates(&dir) {
            if canonical(&db).starts_with(canonical(&self.home)) {
                inside_home += 1;
                continue;
            }
            let (uuid, name) = match read_identity(&db) {
                Some(f) if !is_folder_id(&f.uuid) => {
                    return Err(format!("Not added. {} has a folder ID Geniuz can't read.", db.display()));
                }
                Some(f) => (Some(f.uuid), f.name),
                None if is_geniuz_store(&db) => (None, directory_name(&db)),
                None => continue,
            };
            // Used where it is, so what the file defines runs inside Geniuz: nothing in it
            // may be of anyone else's making. Import makes a copy without its triggers and views.
            let conn = open_read_only(&db)?;
            let theirs = import::triggers_and_views_of_its_own(&conn).map_err(|e| format!("Not added. {}: {}", db.display(), e))?;
            if !theirs.is_empty() {
                let theirs: Vec<String> = theirs.iter().map(|n| n.escape_debug().to_string()).collect();
                return Err(format!(
                    "Not added. {} has triggers or views that Geniuz didn't write ({}), which would run inside Geniuz each time \
                     the folder is written to. To use its memories, import a copy, which leaves them out: geniuz folder import \"{}\"",
                    db.display(),
                    theirs.join(", "),
                    db.display()
                ));
            }
            if let Some(why) = import::table_rules_of_its_own(&conn).map_err(|e| format!("Not added. {}: {}", db.display(), e))? {
                return Err(format!(
                    "Not added. In {}, {}: a rule Geniuz didn't write, which could remove or drop memories as they are kept.",
                    db.display(),
                    why
                ));
            }
            if let Some(why) = import::schema_of_its_own(&conn).map_err(|e| format!("Not added. {}: {}", db.display(), e))? {
                return Err(format!(
                    "Not added. In {}, {}: something Geniuz never writes, which would change what Geniuz reads from the folder.",
                    db.display(),
                    why
                ));
            }
            drop(conn);
            for id in memory_ids(&db) {
                if let Some(other) = memories.insert(id, db.clone()) {
                    if other != db {
                        return Err(format!(
                            "Not added. {} holds memories that are also in {}. Copies aren't supported; move or retire one of them first.",
                            db.display(),
                            other.display()
                        ));
                    }
                }
            }
            if uuid.is_none() {
                to_stamp.push((db.clone(), name.clone()));
            }
            found += 1;
            if let Some(uuid) = uuid {
                if let Some(other) = uuids.insert(uuid.to_lowercase(), db.clone()) {
                    return Err(format!(
                        "Not added. {} is a copy of the folder at {}. Copies aren't supported; move or retire one of them first.",
                        db.display(),
                        other.display()
                    ));
                }
                let short: String = uuid.to_lowercase().chars().take(SHORT_ID).collect();
                if let Some(other) = shorts.insert(short.clone(), db.clone()) {
                    return Err(format!(
                        "Not added. The folder ID in {} begins with {}, as the one in {} does, and an address names a folder by those eight characters alone. Move or retire one of them first.",
                        db.display(),
                        short.to_uppercase(),
                        other.display()
                    ));
                }
            }
            if let Some(other) = names.insert(name_key(&name), db.clone()) {
                return Err(format!(
                    "Not added. {} uses the name \"{}\", already used by {}. Rename one of them first.",
                    db.display(),
                    name,
                    other.display()
                ));
            }
        }
        if found == 0 && inside_home > 0 && dir.starts_with(canonical(&self.home)) {
            return Err(format!(
                "{} is inside Geniuz's data directory, which Geniuz already reads: a folder there is listed without \
                 being added. A store there from before Geniuz 5.0 has no folder identity yet; to give it one, move its \
                 directory out of the data directory, then add it.",
                dir.display()
            ));
        }
        if found == 0 {
            let mut olds: Vec<PathBuf> = std::fs::read_dir(&dir)
                .map(|es| es.flatten().map(|e| e.path().join(OLD_DB_FILE)).filter(|p| p.is_file()).collect())
                .unwrap_or_default();
            olds.extend(Some(dir.join(OLD_DB_FILE)).filter(|p| p.is_file()));
            let old = !olds.is_empty();
            if old && olds.iter().all(|p| in_current_format(p)) {
                return Err(format!(
                    "No folders Geniuz opens in {}. Its station.db files are in the current format under an older name: \
                     rename each one to memory.db, with its -wal and -shm files, while nothing has it open, then add the directory again.",
                    dir.display()
                ));
            }
            if old {
                return Err(format!(
                    "No Geniuz folders from 4.0 or later in {}. Its station.db files are from an older Geniuz: back them up and run {} on each.",
                    dir.display(),
                    crate::db::MIGRATION_SCRIPT
                ));
            }
            return Err(format!("No Geniuz folders in {}.", dir.display()));
        }

        self.remember_added_unlocked(&dir)?;
        for (db, name) in &to_stamp {
            stamp(db, name)?;
        }

        let scan = self.scan();
        Ok(scan
            .folders
            .into_iter()
            .filter(|f| canonical(&f.db_path).starts_with(&dir))
            .collect())
    }

    /// Take a directory off the allow list. Its files aren't touched.
    pub fn remove(&self, dir: &Path) -> Result<(), String> {
        self.with_registry_lock(|| self.remove_unlocked(dir))
    }

    fn remove_unlocked(&self, dir: &Path) -> Result<(), String> {
        let target = canonical(dir);
        let current = self.added();
        let kept: Vec<_> = current.iter().filter(|d| canonical(d) != target).cloned().collect();
        if kept.len() == current.len() {
            return Err(format!("{} isn't on the list.", dir.display()));
        }
        self.write_added(&kept)
    }

    pub fn rename(&self, query: &str, new_name: &str) -> Result<Folder, String> {
        self.with_registry_lock(|| self.rename_unlocked(query, new_name))
    }

    fn rename_unlocked(&self, query: &str, new_name: &str) -> Result<Folder, String> {
        let folder = self.find_now(query)?;
        let name = validate_name(new_name)?;
        self.check_name_free(&name, Some(&folder.uuid))?;
        replace_meta(&folder.db_path, KEY_NAME, &name)?;
        self.find_now(&folder.uuid)
    }

    pub fn describe(&self, query: &str, description: &str) -> Result<Folder, String> {
        let description = validate_description(description)?;
        let folder = self.find(query)?;
        replace_meta(&folder.db_path, KEY_DESCRIPTION, &description)?;
        self.find(&folder.uuid)
    }

    /// Set the face shown beside a folder's name, or clear it with an empty one.
    /// Earlier faces are kept, as earlier names and descriptions are.
    pub fn set_face(&self, query: &str, face: &str) -> Result<Folder, String> {
        self.set_look(query, Some(face), None)
    }

    /// Set the colour of a folder's face, one of [`TINTS`], or clear it with an empty one.
    pub fn set_tint(&self, query: &str, tint: &str) -> Result<Folder, String> {
        self.set_look(query, None, Some(tint))
    }

    /// Set a folder's face, its colour, or both; `None` leaves one as it is. Both are
    /// checked before either is written, so a colour that is refused leaves the face
    /// unchanged too. Earlier ones are kept, as earlier names and descriptions are.
    pub fn set_look(&self, query: &str, face: Option<&str>, tint: Option<&str>) -> Result<Folder, String> {
        let face = face.map(validate_face).transpose()?;
        let tint = tint.map(validate_tint).transpose()?;
        // Under the lock, so a move or an archive can't take the folder from
        // under the write.
        self.with_registry_lock(|| {
            let folder = self.find_now(query)?;
            let face = face.filter(|f| *f != folder.face).map(|f| (KEY_FACE, f));
            let tint = tint.filter(|t| *t != folder.tint).map(|t| (KEY_TINT, t));
            // Together, so that one which can't be written leaves the other as it was.
            replace_all_meta(&folder.db_path, &face.into_iter().chain(tint).collect::<Vec<_>>())?;
            self.find_now(&folder.uuid)
        })
    }

    fn check_name_free(&self, name: &str, except_uuid: Option<&str>) -> Result<(), String> {
        let lower = name_key(name);
        let taken = self.scan().folders.iter().any(|f| {
            name_key(&f.name) == lower
                && except_uuid.map(|u| !f.uuid.eq_ignore_ascii_case(u)).unwrap_or(true)
        });
        if taken {
            return Err(format!("There's already a folder called \"{}\".", name));
        }
        Ok(())
    }

    #[cfg(test)]
    fn remember_added(&self, dir: &Path) -> Result<(), String> {
        self.with_registry_lock(|| self.remember_added_unlocked(dir))
    }

    fn remember_added_unlocked(&self, dir: &Path) -> Result<(), String> {
        let dir = canonical(dir);
        if dir == canonical(&self.home) {
            return Ok(());
        }
        let mut all = self.added();
        if all.iter().any(|d| canonical(d) == dir) {
            return Ok(());
        }
        all.push(dir);
        self.write_added(&all)
    }

    /// Every change to folders happens under this lock, across processes: the
    /// list, the current folder, creating, renaming, archiving, moving. A check
    /// and the change it allows must not have another change between them. Never
    /// nest it: a process waits on its own lock. Reading needs no lock.
    fn with_registry_lock<T>(&self, change: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        std::fs::create_dir_all(&self.home)
            .map_err(|e| format!("Couldn't create {}: {}", self.home.display(), e))?;
        let path = self.home.join(LOCK_FILE);
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(|e| format!("Couldn't open {}: {}", path.display(), e))?;
        lock.lock().map_err(|e| format!("Couldn't lock {}: {}", path.display(), e))?;
        // Noted for as long as the change runs, however it ends: a scan made inside the
        // change can't take this lock a second time, and doesn't wait to try.
        HOLDS.with(|held| *held.borrow_mut() = Some(self.home.clone()));
        let _noted = Held;
        change()
    }

    /// Whether this thread is inside a change to this data directory's folders, and so
    /// holds their lock. A lock is refused to a second holder in the same program, so
    /// whoever asks while this is true would only be refused.
    pub(super) fn holds_folders_lock(&self) -> bool {
        HOLDS.with(|held| held.borrow().as_deref() == Some(self.home.as_path()))
    }

    fn write_added(&self, dirs: &[PathBuf]) -> Result<(), String> {
        let body: String = dirs.iter().map(|d| format!("{}\n", d.display())).collect();
        write_atomic(&self.added_path(), &body)
    }
}

thread_local! {
    /// The data directory whose folders' lock this thread holds now, inside
    /// `with_registry_lock`. One at a time: the lock is never nested.
    static HOLDS: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Takes the note in [`HOLDS`] away when the change ends, by returning or by a panic.
struct Held;

impl Drop for Held {
    fn drop(&mut self) {
        HOLDS.with(|held| *held.borrow_mut() = None);
    }
}

/// How names are compared, everywhere: ignoring case, by Unicode rules, and ignoring
/// characters that show nothing, so a name with one added is the name it looks like.
fn name_key(name: &str) -> String {
    name.chars().filter(|c| !shows_nothing(*c)).collect::<String>().trim().to_lowercase()
}

/// Unicode's default-ignorable characters: zero-width spaces and joiners, direction
/// marks, invisible separators, variation selectors, tags.
fn shows_nothing(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}'
        | '\u{180B}'..='\u{180F}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{206F}' | '\u{3164}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}' | '\u{FFA0}'
        | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}' | '\u{E0000}'..='\u{E0FFF}')
}

/// Characters that change how the text around them is shown: controls (a terminal
/// acts on an escape sequence) and marks that reverse the direction of text.
fn rearranges_text(c: char) -> bool {
    c.is_control() || matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// Text read from a folder's file, as it is shown. Geniuz refuses these characters when
/// they are typed, but a file written elsewhere, or changed after it was added, can
/// still carry them: each is shown as U+FFFD, apart from those in `keep`. A memory's
/// words are stored as they were given, so the command line and the terminal app show
/// them through this too.
pub fn as_shown(text: &str, keep: &[char]) -> String {
    text.chars().map(|c| if rearranges_text(c) && !keep.contains(&c) { '\u{FFFD}' } else { c }).collect()
}

/// A description is shown beside the name, on more than one line if it likes. A
/// carriage return alone would send the terminal back over the start of its line.
fn validate_description(description: &str) -> Result<String, String> {
    let description = description.replace("\r\n", "\n");
    if description.chars().any(|c| rearranges_text(c) && !matches!(c, '\n' | '\t')) {
        return Err("A description can't contain control characters, or marks that change the direction of text.".into());
    }
    Ok(description.trim().to_string())
}

/// Why looking a folder up gave none. The words looked up are left out of it: whether
/// they are said depends on whose they are.
enum Miss {
    /// No folder has that name or ID.
    Nowhere,
    /// More than one folder's ID begins with it.
    SeveralIds,
    /// More than one folder has that name.
    SeveralNames,
    /// The folder can't be used, and why: said in its own name, from its own file.
    Blocked(String),
    /// No folder has it, while another program is changing the folders.
    Changing,
}

impl Miss {
    /// Said to whoever asked for the folder: in their own words.
    fn asked_for(self, query: &str) -> String {
        match self {
            Miss::Nowhere => format!("No folder called \"{}\". Run `geniuz folders` to see them.", query),
            Miss::SeveralIds => format!("\"{}\" matches more than one folder. Use its name.", query),
            Miss::SeveralNames => format!(
                "More than one folder is called \"{}\". Use an ID from `geniuz folders`, and rename one of them.",
                query
            ),
            Miss::Blocked(why) => why,
            Miss::Changing => format!(
                "The folders are being changed just now, so \"{}\" couldn't be looked up. Try again in a moment.",
                query.trim()
            ),
        }
    }

    /// Said of the `.geniuz-folder` that chose the folder: by where it is, never by what it
    /// says. Those aren't the words of whoever asked: the file comes with its directory,
    /// whoever wrote it.
    fn named_in(self, file: &Path) -> String {
        let file = on_one_line(&file.display().to_string());
        match self {
            Miss::Nowhere => format!("No folder was named, and {file} {NAMES_NONE_HERE}"),
            Miss::SeveralIds | Miss::SeveralNames => {
                format!("{file} names more than one folder on this computer. A folder's whole ID names one alone.")
            }
            Miss::Blocked(why) => format!("{why} (from {file})"),
            Miss::Changing => format!(
                "The folders are being changed just now, so the one {file} names couldn't be looked up. Try again in a moment."
            ),
        }
    }
}

/// How a read that a `.geniuz-folder` sends to no folder at all is refused: the last words
/// of what it is told. Each surface recognises them and adds the way to name one, in its
/// own terms, as with [`NO_FOLDER_NAMED`].
const NAMES_NONE_HERE: &str = "names no folder on this computer.";

/// The same for one that is a link, or holds more than a name.
pub const ONLY_A_PLAIN_FILE: &str = "Only a plain file that holds a folder's name or ID, alone on one line, is used.";

/// Whether a read was refused over what a `.geniuz-folder` is or says.
pub fn refused_over_a_place_file(e: &str) -> bool {
    e.ends_with(NAMES_NONE_HERE) || e.ends_with(ONLY_A_PLAIN_FILE)
}

/// Why a `.geniuz-folder` isn't used, where whoever put it there meant one folder: a read
/// that names none is refused then. The other reasons are passed over, as they always were:
/// another user's file in a directory above must not be able to stop a read.
const MEANT: [&str; 4] = [A_LINK, MORE_THAN_A_NAME, NOT_UTF8, UNREAD];
const A_LINK: &str = "it is a link";
const UNREAD: &str = "it couldn't be read";
/// As an older Windows PowerShell writes a name with `>`.
const NOT_UTF8: &str = "it isn't UTF-8 text";
const MORE_THAN_A_NAME: &str = "it holds something other than a folder's name or ID";

/// The folder `query` means among what a scan found: by name (ignoring case), UUID, or
/// the first eight characters of its UUID.
fn find_in(scan: &Scan, query: &str) -> Result<Folder, Miss> {
    let q = query.trim().to_lowercase();
    let id_hit = |uuid: &str| {
        let u = uuid.to_lowercase();
        u == q || (q.len() == SHORT_ID && u.starts_with(&q))
    };
    let blocked = |b: &Blocked| {
        Err(Miss::Blocked(format!(
            "\"{}\" {}: {} and {}. Move one of them out of Geniuz's reach first.",
            b.name,
            b.reason,
            b.db_path.display(),
            b.other.display()
        )))
    };
    // IDs first, the short form too: a persisted ID must always mean that folder,
    // whatever anything else is named. A name is read from its file, which anyone
    // who can write to an added directory can change.
    if let Some(b) = scan.blocked.iter().find(|b| id_hit(&b.uuid)) {
        return blocked(b);
    }
    if let Some(f) = scan.folders.iter().find(|f| f.uuid.to_lowercase() == q) {
        return Ok(f.clone());
    }
    if q.len() == SHORT_ID {
        let hits: Vec<_> = scan.folders.iter().filter(|f| f.uuid.to_lowercase().starts_with(&q)).collect();
        match hits.as_slice() {
            [one] => return Ok((*one).clone()),
            [] => {}
            _ => return Err(Miss::SeveralIds),
        }
    }
    if let Some(b) = scan.blocked.iter().find(|b| name_key(&b.name) == name_key(query)) {
        return blocked(b);
    }
    let named: Vec<_> = scan.folders.iter().filter(|f| name_key(&f.name) == name_key(query)).collect();
    match named.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(Miss::Nowhere),
        _ => Err(Miss::SeveralNames),
    }
}

/// A colour for a folder's face: one of [`TINTS`], in any case, or empty for none.
pub fn validate_tint(tint: &str) -> Result<String, String> {
    let tint = tint.trim().to_lowercase();
    if tint.is_empty() || TINTS.contains(&tint.as_str()) {
        return Ok(tint);
    }
    Err(format!("A folder's colour is one of: {}. Leave it out for none.", TINTS.join(", ")))
}

/// A colour as it is shown: one of [`TINTS`], or none. A file written elsewhere can
/// hold anything under the key, and what is read goes into a page's markup.
pub(super) fn shown_tint(stored: &str) -> String {
    let tint = stored.trim().to_lowercase();
    if TINTS.contains(&tint.as_str()) { tint } else { String::new() }
}

/// A face is one emoji. Letters are refused: a letter on a tile says nothing a
/// name doesn't, and the name is the place for words.
pub fn validate_face(face: &str) -> Result<String, String> {
    const NOT_A_FACE: &str = "A face is one emoji, with no letters.";
    let face = face.trim();
    if face.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("A face is one emoji, with no spaces or line breaks.".into());
    }
    if face.chars().any(rearranges_text) {
        return Err("A face is one emoji, with no marks that change the direction of text.".into());
    }
    // A digit is part of an emoji only in a keycap (1️⃣); a letter never is.
    let keycap = face.contains('\u{20E3}');
    if face.chars().any(|c| c.is_alphabetic() || (c.is_numeric() && !keycap)) {
        return Err(NOT_A_FACE.into());
    }
    // Two characters, or more only for what is visibly one thing built from
    // several code points: an emoji joined, styled or toned (a family, a
    // keycap, a skin tone, a flag made of tags).
    let joined = face.chars().any(|c| {
        matches!(c, '\u{200D}' | '\u{FE0F}' | '\u{20E3}' | '\u{1F3FB}'..='\u{1F3FF}' | '\u{E0020}'..='\u{E007F}')
    });
    if face.chars().count() > if joined { 12 } else { 2 } {
        return Err(NOT_A_FACE.into());
    }
    Ok(face.to_string())
}

/// A name is short, one line, and can't be mistaken for an address or a path.
pub fn validate_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name_key(name).is_empty() {
        return Err("A folder needs a name.".into());
    }
    if name.chars().any(|c| rearranges_text(c) && !matches!(c, '\n' | '\r')) {
        return Err("A folder name can't contain control characters, or marks that change the direction of text.".into());
    }
    if name.chars().count() > MAX_NAME {
        return Err(format!("Keep the name to {} characters. Longer notes belong in its description.", MAX_NAME));
    }
    if name.contains(['\n', '\r', '\u{2028}', '\u{2029}', '/', '\\', ':']) {
        return Err("A folder name can't contain line breaks, slashes or colons.".into());
    }
    if name.len() == SHORT_ID && name.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("\"{}\" looks like a folder ID. Choose a word.", name));
    }
    if uuid::Uuid::parse_str(name).is_ok() {
        return Err(format!("\"{}\" looks like a folder ID. Choose a word.", name));
    }
    Ok(name.to_string())
}

/// Whether this is a folder ID as Geniuz writes it: a UUID with hyphens, in either case.
/// Any other spelling (the short ID alone, no hyphens, a path) would pass for another
/// folder wherever IDs are compared as text, and a move builds a path from it.
fn is_folder_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).map(|u| u.hyphenated().to_string().eq_ignore_ascii_case(id)).unwrap_or(false)
}

/// Whether a station.db is already in the format Geniuz reads today: a Geniuz that used
/// one in place converted it, and kept its name. Read only; one that can't be read isn't.
fn in_current_format(old: &Path) -> bool {
    let Ok(conn) = open_read_only(old) else { return false };
    let has = |sql: &str| conn.query_row(sql, [], |_| Ok(())).optional().ok().flatten().is_some();
    has("SELECT 1 FROM pragma_table_info('memories') WHERE name = 'memory_uuid'")
        && !has("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'signals'")
}

/// Whether nothing at all is at `path`: not a file, not a link (even one whose file is
/// gone), and not a place that can't be looked in, which may hold something.
fn absent(path: &Path) -> bool {
    matches!(std::fs::symlink_metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

/// The databases directly in `root` and one level below it.
fn candidates(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    // The file at the root comes first, as it always has, except the link
    // `folder move-first` leaves for older versions: that comes last, so the folder it
    // leads to is found first at its own path, and one file reached by two paths is
    // counted once, as the first found.
    let at_root = root.join(DB_FILE);
    let root_last = first::is_link_for_older(&at_root);
    // A second name of the first folder's file, left by a stopped move, is not opened.
    if at_root.is_file() && !root_last && !first::second_name_at_root(root) {
        out.push(at_root.clone());
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        if at_root.is_file() && root_last {
            out.push(at_root);
        }
        return out;
    };
    let mut dirs: Vec<_> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && p.file_name()
                    .map(|n| n != ARCHIVE_DIR && !n.to_string_lossy().starts_with('.'))
                    .unwrap_or(false)
        })
        .collect();
    dirs.sort();
    for dir in dirs {
        let db = dir.join(DB_FILE);
        if db.is_file() {
            out.push(db);
        }
    }
    if at_root.is_file() && root_last {
        out.push(at_root);
    }
    out
}

/// The places [`candidates`] looks for a database but can't look in, such as a folder's
/// directory another user owns, each with the reason: each may hold a folder. Only the
/// root and directories named as Geniuz names a folder's are said, not every directory
/// someone isn't allowed into (lost+found at the root of a drive, say). A folder in a
/// directory with any other name, as `folder add` can find one, is left out without a
/// word when that directory can't be looked in. (A root that can't be listed at all is
/// named by the scan.)
fn unsearchable(root: &Path) -> Vec<(PathBuf, String)> {
    let Ok(entries) = std::fs::read_dir(root) else { return Vec::new() };
    let mut dirs = vec![root.to_path_buf()];
    dirs.extend(entries.flatten().map(|e| e.path()).filter(|p| {
        p.is_dir() && p.file_name().map(|n| is_folder_id(&n.to_string_lossy())).unwrap_or(false)
    }));
    dirs.into_iter()
        .filter_map(|dir| match std::fs::metadata(dir.join(DB_FILE)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound && e.kind() != std::io::ErrorKind::NotADirectory => {
                Some((dir.clone(), format!("Couldn't look in {}: {}", dir.display(), e)))
            }
            _ => None,
        })
        .collect()
}

/// Everything in these places: folders in use, those fenced mid-move, and files that
/// couldn't be opened or read, with the reason.
fn read_all(roots: &[PathBuf], mut seen: Option<&mut Remembered>) -> (Vec<Folder>, Vec<Folder>, Vec<(PathBuf, String)>) {
    let mut found_at = HashSet::new();
    let (mut found, mut paused, mut unreadable) = (Vec::new(), Vec::new(), Vec::new());
    for root in roots {
        for (dir, why) in unsearchable(root) {
            if found_at.insert(canonical(&dir)) {
                unreadable.push((dir, why));
            }
        }
        for db in candidates(root) {
            if !found_at.insert(canonical(&db)) {
                continue;
            }
            // A file that is as it was when last read is not opened again.
            let before = seen.is_some().then(|| remembered::Stamp::of(&db));
            if let (Some(seen), Some(before)) = (seen.as_deref(), &before) {
                if let Some(folder) = seen.folder(&db, before) {
                    found.push(folder);
                    continue;
                }
            }
            let one = read_one(&db, root);
            if let (Some(seen), Some(before)) = (seen.as_deref_mut(), before) {
                seen.keep_folder(&db, before, if let One::Found(f) = &one { Some(f) } else { None });
            }
            match one {
                One::Found(folder) => found.push(folder),
                One::Paused(folder) => paused.push(folder),
                One::Unreadable(why) => unreadable.push((db, why)),
                One::Nothing => {}
            }
        }
    }
    (found, paused, unreadable)
}

/// What one file in a place Geniuz reads turned out to be.
enum One {
    /// A folder in use.
    Found(Folder),
    /// A folder closed for a move: see [`fenced`].
    Paused(Folder),
    /// A file that may be a folder and can't be used, with the reason.
    Unreadable(String),
    /// Another program's database, which is no folder and says nothing.
    Nothing,
}

/// Open one file, read what it is, and close it again before returning.
fn read_one(db: &Path, root: &Path) -> One {
    let conn = match open_read_only(db) {
        Ok(conn) => conn,
        Err(e) => return One::Unreadable(e),
    };
    // Everything is asked in one look, and another program that has the file to itself is
    // waited for by the first question. If it were done between two of them, a folder like any
    // other would seem to have no identity. A file that can't be read at all may be a folder,
    // and is named.
    let look = conn.unchecked_transaction().and_then(|look| look.query_row("SELECT COUNT(*) FROM sqlite_master", [], |_| Ok(())).map(|()| look));
    let conn = match look {
        Ok(look) => look,
        Err(e) => return One::Unreadable(format!("Couldn't read {}: {}", db.display(), e)),
    };
    let Some(folder) = identity_from(&conn, db) else {
        // Another program's database is no folder and says nothing.
        if get_meta(&conn, "product").is_some_and(|p| crate::db::OWN_PRODUCTS.contains(&p.as_str())) {
            // A store from before folders had identities, which only `add` gives,
            // and `add` doesn't look inside the data directory, nor take a directory
            // already on the list again.
            let why = if db == root.join(DB_FILE) {
                format!(
                    "{} has no folder identity yet, as a store from before Geniuz 5.0 has none. `geniuz folder add` \
                     gives it one, and {} is already on the list: take it off with `geniuz folder remove`, then add it again.",
                    db.display(),
                    root.display()
                )
            } else {
                format!(
                    "{} has no folder identity yet, as a store from before Geniuz 5.0 has none. `geniuz folder add` \
                     gives it one: add the directory it is in, and if that is inside Geniuz's data directory, move it out first.",
                    db.display()
                )
            };
            return One::Unreadable(why);
        }
        return One::Nothing;
    };
    if !is_folder_id(&folder.uuid) {
        return One::Unreadable(format!("{} has a folder ID Geniuz can't read, so it isn't used.", db.display()));
    }
    if fenced(&conn) {
        One::Paused(folder)
    } else {
        One::Found(folder)
    }
}

/// Whether two paths are hard links to one file.
#[cfg(unix)]
fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
        _ => false,
    }
}

#[cfg(not(unix))]
fn same_file(_: &Path, _: &Path) -> bool {
    false
}

/// What a read that names no folder is told where there is no first folder: a data
/// directory made by Geniuz 5.3.1 or later. True of every command that reads one folder;
/// each surface says more in its own terms (the command line where a command takes
/// --all, or there are no folders yet; the MCP server in its tools' terms), recognising
/// this text.
pub const NO_FOLDER_NAMED: &str = "No folder was named. Name one with --folder NAME; `geniuz folders` lists them.";

/// What `geniuz folder use` says since 5.0.8, which has no default folder. The
/// command stays so scripts and agents that learned it are told the new way.
/// (A `current` file left by an older version is no longer read, and is left alone.)
pub const NO_DEFAULT_FOLDER: &str = "Geniuz 5.0.8 has no default folder: every keep names its folder, with \
     --folder NAME. `geniuz folders` lists them.";

/// The nearest `.geniuz-folder` from `start` upward that counts: what it says, or why it
/// can't be used, which ends the walk too. Whoever put it there meant one folder, and one
/// named further up is another. Those that count for nothing (see [`MEANT`]) are passed over.
///
/// The file is opened here and closed again, and one of this user's own with a second
/// name is read like any other. That is safe only because of when this runs: a
/// program chooses its folder before it opens one, so no folder is open in it yet, and
/// closing a file gives up nothing (see `remembered` for what it would give up on Mac
/// and Linux otherwise). A program that kept a folder open between two choices, or
/// chose on one thread while another had a folder open, would need to ask
/// [`is_a_folders_own_file`] of this file first.
fn read_dotfile(start: &Path) -> Option<(PathBuf, Result<String, &'static str>)> {
    start.ancestors().map(|dir| dir.join(DOTFILE)).find_map(|file| match dotfile_says(&file) {
        Ok(Some(q)) => Some((file, Ok(q))),
        Err(why) if MEANT.contains(&why) => Some((file, Err(why))),
        _ => None,
    })
}

/// The `.geniuz-folder` files that walk passes over before it comes to one that counts, each
/// with the reason, so that `geniuz status` can name them. They are opened and closed too, so
/// this is asked when no folder is open yet, like the choice itself.
pub fn dotfiles_passed_over(start: &Path) -> Vec<(PathBuf, &'static str)> {
    let mut passed = Vec::new();
    for file in start.ancestors().map(|dir| dir.join(DOTFILE)) {
        match dotfile_says(&file) {
            Ok(Some(_)) => break,
            Ok(None) => {}
            Err(why) if MEANT.contains(&why) => break,
            Err(why) => passed.push((file, why)),
        }
    }
    passed
}

/// What the `.geniuz-folder` at `file` says, where it could be a folder's name or ID;
/// `None` where there is no file; or why the one there is passed over.
fn dotfile_says(file: &Path) -> Result<Option<String>, &'static str> {
    // One name or ID; a few kilobytes is far more than that.
    const AT_MOST: u64 = 4096;
    // The thing itself is looked at, never what a link leads to.
    let Ok(there) = std::fs::symlink_metadata(file) else { return Ok(None) };
    #[cfg(unix)]
    let shared = file.parent().and_then(|d| std::fs::metadata(d).ok()).is_some_and(|d| {
        // Every account of a Mac is in the same group; on Linux each mostly has its own.
        let others = if cfg!(target_os = "macos") { 0o022 } else { 0o002 };
        !ours(&d) || std::os::unix::fs::MetadataExt::mode(&d) & others != 0
    });
    #[cfg(not(unix))]
    let shared = false;
    if let Some(why) = not_to_read(&there, shared) {
        return Err(why);
    }
    // Whoever can write to the directory can put something else there after the
    // check: on Unix it is opened without following a link and without waiting for a
    // pipe's writer, and what was opened is checked again before it is read. On Windows a
    // link put there in between is followed, and gains nothing on a file put there: what
    // is read is looked up, and never said.
    let mut open = std::fs::OpenOptions::new();
    open.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut open, libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let opened = open.open(file).map_err(|_| UNREAD)?;
    let meta = opened.metadata().map_err(|_| UNREAD)?;
    if let Some(why) = not_to_read(&meta, shared) {
        return Err(why);
    }
    if meta.len() > AT_MOST {
        return Err(MORE_THAN_A_NAME);
    }
    let mut body = String::new();
    std::io::Read::read_to_string(&mut std::io::Read::take(opened, AT_MOST), &mut body)
        .map_err(|e| if e.kind() == std::io::ErrorKind::InvalidData { NOT_UTF8 } else { UNREAD })?;
    match body.trim() {
        "" => Err("it is empty"),
        q if could_be_a_folder(q) => Ok(Some(q.to_string())),
        _ => Err(MORE_THAN_A_NAME),
    }
}

/// Whether what a `.geniuz-folder` says has the shape of a folder's name or ID: one line,
/// without control characters, and no longer than a name may be (an ID is shorter).
fn could_be_a_folder(words: &str) -> bool {
    words.chars().count() <= MAX_NAME && !words.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
}

/// Why what is at a `.geniuz-folder`'s place isn't read, if it isn't: only a plain file
/// is, and on Unix only this user's (or the system's). A link is not followed, wherever it
/// leads: the file itself says which folder. A parent everyone can write to, such as
/// /tmp, can hold one another account put there to choose which of this user's folders
/// is read; a pipe would be waited on for ever, and a device read without end.
///
/// On Windows a link is what the standard library calls one: a symbolic link, a junction,
/// or anything else that stands for another file by name. A file kept in the cloud until
/// it is opened is none of these, and is read.
fn not_to_read(meta: &std::fs::Metadata, in_a_shared_directory: bool) -> Option<&'static str> {
    // Whose it is comes first: another user's link is no more than another user's file.
    #[cfg(unix)]
    if !ours(meta) {
        return Some("it belongs to another user of this computer");
    }
    // On a Mac anyone can give a file of yours or the system's a second name in a directory
    // they can write to, which makes theirs look like yours.
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::nlink(meta) > 1 && in_a_shared_directory {
        return Some("it has a second name, in a directory others can write to");
    }
    if meta.file_type().is_symlink() {
        return Some(A_LINK);
    }
    if !meta.is_file() {
        return Some("it isn't a plain file");
    }
    None
}

#[cfg(unix)]
fn ours(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    let me = unsafe { libc::geteuid() };
    meta.uid() == me || meta.uid() == 0
}

fn directory_name(db: &Path) -> String {
    db.parent()
        .and_then(|d| d.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .and_then(|n| validate_name(&n).ok())
        .unwrap_or_else(|| "Added folder".to_string())
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).map(plain_path).unwrap_or_else(|_| path.to_path_buf())
}

/// Windows answers canonicalize with `\\\\?\\C:\\...`, which nobody should have to read.
/// A network path keeps its prefix: it isn't the same path without it.
fn plain_path(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with(r"UNC\") => PathBuf::from(rest),
        _ => path,
    }
}

fn now() -> String {
    chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

fn write_atomic(path: &Path, body: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Couldn't create {}: {}", parent.display(), e))?;
    }
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_extension(format!("tmp.{}.{}", std::process::id(), n));
    // On disk before the rename: on some file systems a crash after it could otherwise
    // bring the list back empty, and the folders it names would drop out of every list.
    std::fs::File::create(&tmp)
        .and_then(|mut f| {
            std::io::Write::write_all(&mut f, body.as_bytes())?;
            f.sync_all()
        })
        .map_err(|e| format!("Couldn't write {}: {}", tmp.display(), e))?;
    crate::rename_over(&tmp, path).map_err(|e| format!("Couldn't write {}: {}", path.display(), e))?;
    // The new name, on disk too.
    #[cfg(unix)]
    if let Some(dir) = path.parent().and_then(|p| std::fs::File::open(p).ok()) {
        let _ = dir.sync_all();
    }
    Ok(())
}

mod across;
mod archive;
mod check;
mod choose;
mod first;
mod identity;
pub(crate) use identity::open_read_only;
mod import;
mod moving;
mod remembered;

pub use across::*;
pub use check::{check_file, guards, not_checked, Checked, MOST_PROBLEMS};
pub use choose::{left_out, stored_as_utc, Choice, Choices, Reading, LISTED};
pub use identity::identity_at;
pub use first::{other_geniuz_programs, servers_running, AppServers, Servers, say_moved, AtRoot, FirstMove, FirstWait, InTheWay, MoveFirstReport, Running, refused_as_in_use, SERVER_MOVES_UP_TO, BACKUP_DIR, MOVE_FIRST, OTHERS_RUNNING};
pub use import::Imported;
pub use moving::{backup_to, is_a_folders_own_file};
pub use remembered::Remembered;
use identity::*;
use moving::*;

#[cfg(test)]
mod tests;
