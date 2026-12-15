//! The first folder, "My memory": the `memory.db` at the root of the data directory that
//! a Geniuz before 5.3.1 made, read when no folder is named. From 5.3.1 nothing makes
//! one, so a fresh data directory has none.
//!
//! One that is there stays where it is until the person moves it, with
//! `geniuz folder move-first` ([`Registry::move_first`]). No scan, start or read ever
//! starts that move. A Geniuz already released that opens the root path while the file
//! is being renamed goes on under the old name and writes a `-wal` there, which nothing
//! else reads: measured on 12 Dec 2026, when a move a scan made by itself lost keeps
//! that had said "Kept". Run by hand, the move is made only after a verified backup,
//! only while no other program has the file open, and with the root guarded (see
//! [`hold_alone`] and `guard_root`).
//!
//! What a scan does is finish what a move left: guards an hour old are taken away, a
//! move stopped before its rename has its guards taken away at once (the file is still
//! at the root, and they would keep everyone from writing to it), and a move stopped
//! after its rename gets the link for older versions. Nothing else.
//!
//! Once moved, the folder keeps its ID and every address into it; nothing is copied or
//! deleted. Reads that name no folder still go to it, through the note written here.

use super::*;
use std::io::Write as _;

/// The data directory's note of which folder is the first: its ID, on one line.
pub(super) const FIRST_FOLDER_FILE: &str = "first-folder";

/// The directory, in the data directory, that `folder move-first` puts its backups in.
/// A scan reads `memory.db` files one level down; a backup is never called that, so no
/// scan takes one for a folder.
pub const BACKUP_DIR: &str = "backups";

/// The command a person runs to move the first folder.
pub const MOVE_FIRST: &str = "geniuz folder move-first";

/// How long an empty root file must have stayed empty before it is set aside.
const EMPTY_FOR: std::time::Duration = std::time::Duration::from_secs(10);

/// The names SQLite gives a root `memory.db`'s log, shared memory and journal. While the
/// first folder moves, an empty directory is put at each (see `guard_root`).
pub(super) const GUARDS: [&str; 3] = ["memory.db-wal", "memory.db-shm", "memory.db-journal"];

/// How long the guards stay after a move. A program that opened the root path before the
/// move fails at its next statement, within a few seconds; an hour is ample.
pub(super) const GUARD_FOR: std::time::Duration = std::time::Duration::from_secs(3600);

/// What is at the root of the data directory, for the line `folder list` adds.
#[derive(Debug, Clone, PartialEq)]
pub enum AtRoot {
    /// The first folder, as a Geniuz before 5.3.1 left it.
    FirstFolder(PathBuf),
    /// A file an older Geniuz made there after the first folder had moved.
    MadeAgain(PathBuf),
}

/// Another Geniuz program running while the first folder is moved.
#[derive(Debug, Clone, PartialEq)]
pub struct Running {
    pub pid: u32,
    /// Its command line, or its name where that can't be read.
    pub program: String,
}

/// What `folder move-first` did.
#[derive(Debug, Clone, PartialEq)]
pub enum FirstMove {
    /// Moved into a directory named by its ID, after a verified backup.
    Moved {
        uuid: String,
        name: String,
        from: PathBuf,
        to: PathBuf,
        backup: PathBuf,
        memories: i64,
        /// Whether a link for older versions was left at the root.
        linked: bool,
    },
    /// An empty file at the root, left by an older Geniuz after the move, renamed to this.
    SetAside(PathBuf),
    /// Nothing at the root: no first folder.
    Nothing,
    /// The first folder already has a directory of its own.
    Already { uuid: String, at: PathBuf },
    /// Nothing was moved, with why. A backup made before the step that failed is named.
    Refused { why: String, backup: Option<PathBuf> },
}

/// The whole answer: what was done, and the other Geniuz programs seen running.
#[derive(Debug, Clone, PartialEq)]
pub struct MoveFirstReport {
    pub outcome: FirstMove,
    /// The other Geniuz programs running when it started, or why they couldn't be listed.
    pub running: Result<Vec<Running>, String>,
}

impl Registry {
    /// The first folder's ID, from the note, if the first folder has been moved (or a
    /// move of it was started).
    pub(super) fn first_noted(&self) -> Option<String> {
        let text = std::fs::read_to_string(self.home.join(FIRST_FOLDER_FILE)).ok()?;
        let id = text.trim().to_uppercase();
        is_folder_id(&id).then_some(id)
    }

    /// The first folder in this scan, with its ID where the scan knows it: with no note,
    /// the root `memory.db` if anything is there, a link whose file is gone included (the
    /// scan says why it can't be used); with a note, the folder it names, wherever it is
    /// (a copy of it blocked too, so the reason can be said). `None` for a data directory
    /// made by 5.3.1 or later, or when the noted folder isn't in reach.
    pub(super) fn first_folder_in(&self, scan: &Scan) -> Option<(PathBuf, Option<String>)> {
        let Some(id) = self.first_noted() else {
            let root = self.default_db();
            if absent(&root) {
                return None;
            }
            let at = canonical(&root);
            let uuid = scan.folders.iter().find(|f| canonical(&f.db_path) == at).map(|f| f.uuid.clone());
            return Some((root, uuid));
        };
        let found = scan.folders.iter().map(|f| (&f.uuid, &f.db_path));
        let blocked = scan.blocked.iter().map(|b| (&b.uuid, &b.db_path));
        found
            .chain(blocked)
            .find(|(uuid, _)| uuid.eq_ignore_ascii_case(&id))
            .map(|(uuid, db)| (db.clone(), Some(uuid.clone())))
    }

    /// A plain `memory.db` file at the root, if there is one: the first folder still
    /// there, or one an older Geniuz made after it moved. A link is neither.
    pub fn at_root(&self) -> Option<AtRoot> {
        let db = self.default_db();
        if !std::fs::symlink_metadata(&db).is_ok_and(|m| m.is_file()) {
            return None;
        }
        Some(if self.moved_already() { AtRoot::MadeAgain(db) } else { AtRoot::FirstFolder(db) })
    }

    /// Whether the noted first folder has a file of its own, in its own directory.
    fn moved_already(&self) -> bool {
        self.first_noted()
            .is_some_and(|id| std::fs::symlink_metadata(self.home.join(&id).join(DB_FILE)).is_ok())
    }

    /// What every scan does about the root: finish what a move left, never start one.
    /// With the old layout in place and no move ever tried, it only looks: nothing on
    /// disk changes.
    pub(super) fn tidy_root(&self) {
        // Guards a move left, once they are an hour old.
        self.clear_guards(GUARD_FOR);
        let db = self.default_db();
        let Ok(meta) = std::fs::symlink_metadata(&db) else {
            // Nothing at the root: a move that stopped after its rename, or a link taken
            // away, gets the link for older versions (where the system has them).
            self.link_for_older(&db);
            return;
        };
        if meta.file_type().is_symlink() {
            // The link this module left, once the folder it leads to has gone elsewhere
            // (archived, or moved to another directory): an older Geniuz would find a
            // first folder it can't open. Any other link is the person's own.
            if is_link_for_older(&db) && self.first_noted().is_some() && !db.exists() {
                let _ = std::fs::remove_file(&db);
            }
            return;
        }
        // Guards beside a root file whose first folder never left the root (no note, or
        // the noted folder has no file of its own) are those of a move that stopped
        // before the rename. They guard nothing: whoever opened this path opened this
        // file, which is still here. And while they stay, nothing can write to it. Under
        // the folders' lock, so they are never a move's still under way.
        if meta.is_file() && self.guards_present() && !self.moved_already() {
            if let Some(lock) = self.try_folders_lock() {
                if !self.moved_already() && std::fs::symlink_metadata(&db).is_ok_and(|m| m.is_file()) {
                    self.clear_guards(std::time::Duration::ZERO);
                }
                drop(lock);
            }
        }
        // One file under two names, at the root and in the first folder's directory: a
        // move stopped between giving the file its new name and putting the link over
        // the old one. The link is put there now, as the move would have.
        #[cfg(unix)]
        if meta.is_file() {
            if let Some(first) = self.first_noted() {
                let noted = self.home.join(&first).join(DB_FILE);
                if same_file(&db, &noted) {
                    if let Some(lock) = self.try_folders_lock() {
                        clear_stopped_links(&self.home);
                        if same_file(&db, &noted) {
                            let _ = self.link_over_root(&db, &first);
                        }
                        drop(lock);
                    }
                }
            }
        }
    }

    fn guards_present(&self) -> bool {
        GUARDS.iter().any(|g| std::fs::symlink_metadata(self.home.join(g)).is_ok_and(|m| m.is_dir()))
    }

    /// The folders' lock, if no other program holds it now. Never waited for.
    fn try_folders_lock(&self) -> Option<std::fs::File> {
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.home.join(LOCK_FILE))
            .ok()?;
        lock.try_lock().ok()?;
        Some(lock)
    }

    /// Move the first folder, still at the root of the data directory as a Geniuz before
    /// 5.3.1 left it, into a directory named by its ID, like every other folder. First a
    /// backup, made by SQLite and checked; then the move, only while no other program has
    /// the file open. Anything in doubt and nothing moves. Safe to run again: with
    /// nothing at the root, or the folder moved already, it says so and changes nothing.
    pub fn move_first(&self) -> MoveFirstReport {
        self.move_first_given(other_geniuz_programs())
    }

    /// [`Registry::move_first`], with the other Geniuz programs already listed: tests
    /// give the list, so a Geniuz running on the computer that runs them changes nothing.
    pub(super) fn move_first_given(&self, running: Result<Vec<Running>, String>) -> MoveFirstReport {
        // What an earlier move left is finished first, as any scan does.
        self.tidy_root();
        let outcome = self.move_first_checked(&running);
        MoveFirstReport { outcome, running }
    }

    fn move_first_checked(&self, running: &Result<Vec<Running>, String>) -> FirstMove {
        let refuse = |why: String| FirstMove::Refused { why, backup: None };
        let db = self.default_db();
        match std::fs::symlink_metadata(&db) {
            Ok(m) if m.is_file() => {}
            Ok(m) if m.file_type().is_symlink() && is_link_for_older(&db) && db.exists() => {
                return self.already().unwrap_or(FirstMove::Nothing);
            }
            Ok(m) if m.file_type().is_symlink() => {
                return refuse(format!(
                    "{} is a link Geniuz didn't make, so it is left as it is. Nothing was moved.",
                    db.display()
                ))
            }
            Ok(_) => return refuse(format!("{} is not a plain file, so it is left as it is. Nothing was moved.", db.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return self.already().unwrap_or(FirstMove::Nothing);
            }
            Err(e) => return refuse(format!("Couldn't look at {}: {}. Nothing was moved.", db.display(), e)),
        }
        // Where there is no link for older versions, an older Geniuz still running would
        // make a new, empty first folder at the root once this one has gone: so there,
        // nothing moves while one runs, or while that can't be known.
        if !LINKS_FOR_OLDER {
            match running {
                Ok(list) if list.is_empty() => {}
                Ok(list) => {
                    return refuse(format!(
                        "Other Geniuz programs are running: {}. Quit them (Claude Desktop runs Geniuz for its tools, \
                         and the Geniuz window and menu app are others), then run this again. Nothing was moved.",
                        list.iter().map(|r| format!("{} (process {})", r.program, r.pid)).collect::<Vec<_>>().join(", ")
                    ))
                }
                Err(why) => {
                    return refuse(format!(
                        "Couldn't tell whether other Geniuz programs are running ({}), so nothing was moved.",
                        why
                    ))
                }
            }
        }
        if let Err(e) = std::fs::create_dir_all(&self.home) {
            return refuse(format!("Couldn't open {}: {}", self.home.display(), e));
        }
        // The folders' lock: a few tries, then refused. Another program changing the
        // folders is done within a moment.
        let mut lock = None;
        for n in 0..20 {
            if let Some(l) = self.try_folders_lock() {
                lock = Some(l);
                break;
            }
            if n < 19 {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
        let Some(lock) = lock else {
            return refuse("Another program is changing the folders just now. Nothing was moved; try again in a moment.".into());
        };
        let done = self.move_first_locked(&db);
        drop(lock);
        done
    }

    /// The first folder's place, when it already has a directory of its own.
    fn already(&self) -> Option<FirstMove> {
        let id = self.first_noted()?;
        let at = self.home.join(&id).join(DB_FILE);
        at.is_file().then_some(FirstMove::Already { uuid: id, at })
    }

    fn move_first_locked(&self, db: &Path) -> FirstMove {
        let refuse = |why: String| FirstMove::Refused { why, backup: None };
        #[cfg(unix)]
        clear_stopped_links(&self.home);
        let Ok(meta) = std::fs::symlink_metadata(db) else {
            return self.already().unwrap_or(FirstMove::Nothing);
        };
        if !meta.is_file() {
            return refuse(format!("{} changed while it was being looked at. Nothing was moved; try again.", db.display()));
        }
        // An empty file where the first folder was, after it moved: an older Geniuz's
        // start made it and stopped. It holds nothing, and as it is it is an error on
        // every list in every version, so it is renamed where nothing opens it. Never
        // deleted. One whose -wal holds something is not empty: SQLite writes a new
        // file's first pages there. One made a moment ago may be an older Geniuz's in the
        // making, which would go on writing to it under its new name.
        let wal = self.home.join(format!("{}-wal", DB_FILE));
        // A directory there is a move's guard, not a log.
        let wal_empty = std::fs::metadata(&wal).map_or(true, |m| !m.is_file() || m.len() == 0);
        if meta.len() == 0 && self.moved_already() && wal_empty {
            let young = meta.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age < EMPTY_FOR);
            if young {
                return refuse(format!(
                    "{} is an empty file made a moment ago, perhaps by an older Geniuz starting now. \
                     Nothing was moved; run this again in a few seconds.",
                    db.display()
                ));
            }
            return self.set_aside(db);
        }
        // One that can't be identified (empty, or not Geniuz's) is left where it is,
        // with the reason. One written by an older Geniuz may have no identity yet.
        if let Err(e) = identity::stamp(db, DEFAULT_NAME) {
            return refuse(format!("{} Nothing was moved.", e));
        }
        let Some(folder) = identity::read_identity(db) else {
            return refuse(format!("{} has no folder ID, so it is left where it is.", db.display()));
        };
        // The ID becomes a directory's name and the note's words: anything but a folder
        // ID would put the file where nothing looks for it.
        if !is_folder_id(&folder.uuid) {
            return refuse(format!("{} has a folder ID Geniuz can't read, so it is left where it is.", db.display()));
        }
        let id = folder.uuid.to_uppercase();
        let mut name = folder.name.clone();
        // The note names another folder: this one was made by an older Geniuz after the
        // first had moved.
        let made_again = self.first_noted().is_some_and(|first| !first.eq_ignore_ascii_case(&id)) && self.moved_already();
        if made_again {
            // While it is empty it stays where it is: moved away, the older Geniuz would
            // only make another, and another after that.
            if identity::try_memory_ids(db).is_some_and(|ids| ids.is_empty()) {
                return refuse(format!(
                    "{} was made by an older Geniuz after your first folder moved, and holds nothing, so it is left \
                     where it is. Nothing was moved.",
                    db.display()
                ));
            }
        }
        let dir = self.home.join(&id);
        // An empty directory by that name is one a move that stopped part way made: it
        // is used. Anything else there is someone's, and the file stays where it is.
        let empty_dir = std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir())
            && std::fs::read_dir(&dir).is_ok_and(|mut entries| entries.next().is_none());
        if std::fs::symlink_metadata(&dir).is_ok() && !empty_dir {
            return refuse(format!(
                "{} is already there, so the folder at {} stays where it is. Nothing was moved.",
                dir.display(),
                db.display()
            ));
        }
        // While another folder is called "My memory", one an older Geniuz made again is
        // named for what it is, so the name still means one folder. Before the file is
        // held: written through the held connection, SQLite would keep a -journal at the
        // root, where the guards go.
        if made_again && name_key(&name) == name_key(DEFAULT_NAME) && self.another_named(DEFAULT_NAME, db) {
            name = format!("{} (from an older Geniuz, {})", DEFAULT_NAME, folder.short_id());
            if let Err(e) = identity::replace_meta(db, KEY_NAME, &name) {
                return refuse(format!("{} Nothing was moved.", e));
            }
        }
        // The file is held alone from here to the end: no other program reads or writes
        // it while it is copied and moved (see `hold_alone`).
        let conn = match hold_alone(db, || {}) {
            Ok(c) => c,
            Err(why) => return refuse(format!("{} Nothing was moved.", why)),
        };
        // Let go without moving: back in WAL mode at the root, as every Geniuz sets it.
        let give_up = |conn: Connection, why: String, backup: Option<PathBuf>| {
            drop(conn);
            back_in_wal(&self.home, db);
            FirstMove::Refused { why, backup }
        };
        let (backup, memories) = match self.back_up(&conn, db, &id) {
            Ok(done) => done,
            Err(why) => return give_up(conn, format!("The backup couldn't be made: {} Nothing was moved.", why), None),
        };
        let kept = Some(backup.clone());
        // Noted before anything moves: a move that stops between the two still knows
        // which folder is the first, wherever its file is.
        if self.first_noted().is_none() {
            if let Err(e) = self.note_first(&id) {
                return give_up(conn, format!("{} Nothing was moved.", e), kept);
            }
        }
        // A program that opened the root path before this and is waiting for it would
        // carry on under that name once the file has gone: with the guards it fails, and
        // says so, rather than starting a log at the root that nothing reads.
        #[cfg(unix)]
        if let Err(why) = self.guard_root() {
            return give_up(conn, format!("{} Nothing was moved.", why), kept);
        }
        // From here, a move that doesn't happen takes its guards away: the file stays at
        // the root, and they would keep everyone from writing to it.
        let unguard = || {
            #[cfg(unix)]
            self.clear_guards(std::time::Duration::ZERO);
        };
        if !empty_dir {
            if let Err(e) = std::fs::create_dir(&dir) {
                unguard();
                return give_up(conn, format!("Couldn't create {}: {}. Nothing was moved.", dir.display(), e), kept);
            }
        }
        // Windows won't rename a file this program has open either. Let go of it, it is
        // renamed only if no other program opened it in the meantime: Windows refuses to
        // rename a file another program has open, as SQLite opens every file.
        #[cfg(windows)]
        let conn = {
            drop(conn);
            None::<Connection>
        };
        let to = dir.join(DB_FILE);
        // On Mac and Linux the root path is never empty, not even for a moment: an older
        // Geniuz starting in such a moment would make a new, empty first folder there
        // (measured: 1 trial in 300, before this). The file gets its new name beside its
        // old one, then the link replaces the old name in one step (see `swap_in_link`).
        #[cfg(unix)]
        let placed = self.swap_in_link(db, &to);
        #[cfg(not(unix))]
        let placed = std::fs::rename(db, &to);
        if let Err(e) = placed {
            if !empty_dir {
                let _ = std::fs::remove_dir(&dir);
            }
            unguard();
            let why = format!("Couldn't move {} just now: {}. Nothing was moved.", db.display(), e);
            #[cfg(windows)]
            {
                drop(conn);
                back_in_wal(&self.home, db);
                return FirstMove::Refused { why, backup: kept };
            }
            #[cfg(not(windows))]
            {
                return give_up(conn, why, kept);
            }
        }
        let linked = std::fs::symlink_metadata(db).is_ok_and(|m| m.file_type().is_symlink());
        drop(conn);
        // Back in WAL mode, under its new name.
        if let Ok(moved) = identity::open_read_write(&to) {
            let _ = moved.execute_batch("PRAGMA journal_mode=WAL;");
        }
        FirstMove::Moved { uuid: id, name, from: db.to_path_buf(), to, backup, memories, linked }
    }

    /// Copy the held file, with SQLite's own backup, into [`BACKUP_DIR`], and check the
    /// copy: SQLite's integrity check, the same folder ID, and as many memories as the
    /// original. Returns where it is and how many memories it holds.
    ///
    /// The copy is made under a hidden name and given its own only once it has been
    /// checked, so a file under a backup's name is always a whole, checked one. A copy
    /// that failed part way is taken away, and so is one a run that was stopped left
    /// (this runs under the folders' lock, so no other copy is being made). A whole copy
    /// that fails its check is kept, under a name that says so. None is ever removed.
    fn back_up(&self, conn: &Connection, db: &Path, id: &str) -> Result<(PathBuf, i64), String> {
        let count = |c: &Connection| {
            c.query_row("SELECT COUNT(*) FROM memories", [], |r| r.get::<_, i64>(0))
                .map_err(|e| format!("couldn't count its memories: {}", e))
        };
        let memories = count(conn)?;
        let dir = self.home.join(BACKUP_DIR);
        std::fs::create_dir_all(&dir).map_err(|e| format!("couldn't create {}: {}", dir.display(), e))?;
        clear_stopped_copies(&dir);
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let short: String = id.chars().take(SHORT_ID).collect();
        let stem = format!("first-folder-{}-{}", short, stamp);
        let partial = dir.join(format!(".{}.db{}{}", stem, PARTIAL, std::process::id()));
        // Made new: never through a file already there.
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&partial)
            .map_err(|e| format!("couldn't write {}: {}", partial.display(), e))?;
        // As private as the folder itself.
        if let Ok(m) = std::fs::metadata(db) {
            let _ = file.set_permissions(m.permissions());
        }
        drop(file);
        let copied = (|| {
            let mut to = Connection::open(&partial).map_err(|e| format!("couldn't open {}: {}", partial.display(), e))?;
            {
                let backup = rusqlite::backup::Backup::new(conn, &mut to)
                    .map_err(|e| format!("couldn't start the copy to {}: {}", partial.display(), e))?;
                backup
                    .run_to_completion(1024, std::time::Duration::ZERO, None)
                    .map_err(|e| format!("the copy to {} failed: {}", partial.display(), e))?;
            }
            to.close().map_err(|(_, e)| format!("couldn't finish {}: {}", partial.display(), e))?;
            std::fs::File::open(&partial)
                .and_then(|f| f.sync_all())
                .map_err(|e| format!("couldn't finish {}: {}", partial.display(), e))
        })();
        if let Err(why) = copied {
            let _ = std::fs::remove_file(&partial);
            return Err(why);
        }
        // Checked through a connection of its own, as anyone opening it later would.
        let checked = Connection::open_with_flags(&partial, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)
            .map_err(|e| format!("couldn't open the copy: {}", e))
            .and_then(|c| {
                let rows: Vec<String> = c
                    .prepare("PRAGMA integrity_check")
                    .and_then(|mut s| s.query_map([], |r| r.get::<_, String>(0))?.collect())
                    .map_err(|e| format!("couldn't check the copy: {}", e))?;
                if rows != ["ok"] {
                    return Err(format!(
                        "the copy failed SQLite's integrity check ({})",
                        rows.into_iter().take(3).collect::<Vec<_>>().join("; ")
                    ));
                }
                let got = count(&c)?;
                if got != memories {
                    return Err(format!("the copy holds {} memories, not {}", got, memories));
                }
                if !get_meta(&c, KEY_UUID).is_some_and(|u| u.eq_ignore_ascii_case(id)) {
                    return Err("the copy doesn't carry the folder's ID".to_string());
                }
                Ok(())
            });
        // Its own name, taken only if free: a link to it under that name, then the
        // hidden name let go.
        let name_it = |suffix: &str| -> Result<PathBuf, String> {
            for n in 1..100 {
                let name = if n == 1 { format!("{}{}.db", stem, suffix) } else { format!("{}-{}{}.db", stem, n, suffix) };
                let path = dir.join(name);
                match std::fs::hard_link(&partial, &path) {
                    Ok(()) => {
                        let _ = std::fs::remove_file(&partial);
                        let _ = std::fs::File::open(&dir).and_then(|d| d.sync_all());
                        return Ok(path);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(format!("couldn't name the copy {}: {}", path.display(), e)),
                }
            }
            Err(format!("couldn't find a free name for the copy in {}", dir.display()))
        };
        match checked {
            Ok(()) => name_it("").map(|path| (path, memories)).map_err(|why| {
                let _ = std::fs::remove_file(&partial);
                why
            }),
            Err(why) => Err(match name_it("-not-verified") {
                Ok(kept) => format!("{}; it is kept at {}", why, kept.display()),
                Err(_) => why,
            }),
        }
    }

    /// Leave a link at the root, where the first folder's file used to be, leading to
    /// where it is now. A Geniuz before 5.3.1 that is still running, or is run again,
    /// then finds its first folder as it always did: it reads it when no folder is
    /// named, keeps in it by name, and makes no new one. Every 5.x release counts one
    /// file reached by two paths as one folder, and SQLite keeps a linked file's `-wal`
    /// beside the file itself, not beside the link.
    ///
    /// Only where the system has such links without special rights: not on Windows.
    fn link_for_older(&self, db: &Path) {
        #[cfg(unix)]
        if let Some(first) = self.first_noted() {
            if self.home.join(&first).join(DB_FILE).is_file() {
                // If one is there already, or one can't be made, nothing is lost.
                let _ = std::os::unix::fs::symlink(Path::new(&first).join(DB_FILE), db);
            }
        }
        #[cfg(not(unix))]
        let _ = db;
    }

    /// Give the root file its new name `to` and put the link for older versions in its
    /// old place, with no moment in which nothing is at the root: first a second name,
    /// `to`, for the same file; then a link, made under a hidden name, renamed over the
    /// root name, which the system does in one step. The link leads to the first folder,
    /// which the note names: this file, or, for one an older Geniuz made again, the first.
    ///
    /// If either step fails, the second name is taken away again and the file is where it
    /// was. A move stopped between the two leaves one file under two names, which the
    /// next scan finishes (see `tidy_root`).
    #[cfg(unix)]
    fn swap_in_link(&self, db: &Path, to: &Path) -> std::io::Result<()> {
        std::fs::hard_link(db, to)?;
        let first = self.first_noted().unwrap_or_default();
        if let Err(e) = self.link_over_root(db, &first) {
            let _ = std::fs::remove_file(to);
            return Err(e);
        }
        Ok(())
    }

    /// Replace whatever is at the root name with a link to `<first>/memory.db`, in one
    /// step: made under a hidden name, then renamed over the root name.
    #[cfg(unix)]
    fn link_over_root(&self, db: &Path, first: &str) -> std::io::Result<()> {
        if !is_folder_id(first) {
            return Err(std::io::Error::other("no first folder is noted"));
        }
        let tmp = self.home.join(format!(".{}{}{}", DB_FILE, LINK_TMP, std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        std::os::unix::fs::symlink(Path::new(first).join(DB_FILE), &tmp)?;
        std::fs::rename(&tmp, db).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
    }

    /// Put an empty directory at each name in [`GUARDS`], at the root. A program that
    /// opened the root path before the move, and tries afterwards to start a log, a
    /// shared memory or a journal under it, gets an error from the system: they are
    /// directories. Its command fails and says so, rather than writing where nobody
    /// reads, for a file that is no longer there. A program that opens the root path
    /// after the move goes through the link, and SQLite names its files after the file
    /// the link leads to, so the guards are never in its way.
    ///
    /// Each is made new: if any of the names is already there, as anything, none is left
    /// made and the move is given up.
    #[cfg(unix)]
    pub(super) fn guard_root(&self) -> Result<(), String> {
        let mut made = Vec::new();
        for name in GUARDS {
            let path = self.home.join(name);
            if let Err(e) = std::fs::create_dir(&path) {
                for done in made {
                    let _ = std::fs::remove_dir(done);
                }
                return Err(format!(
                    "{} is already there ({}), so the first folder stays where it is.",
                    path.display(),
                    e
                ));
            }
            made.push(path);
        }
        Ok(())
    }

    /// Take away the guards that are at least `age` old. Only an empty directory is
    /// removed: anything else by one of these names is someone's, and is left alone.
    pub(super) fn clear_guards(&self, age: std::time::Duration) {
        for name in GUARDS {
            let path = self.home.join(name);
            let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
            if !meta.is_dir() {
                continue;
            }
            // A time in the future (a clock put back) counts as new: a guard taken away
            // too early lets a waiting program write where nobody reads.
            let old = age.is_zero() || meta.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a >= age);
            if old {
                let _ = std::fs::remove_dir(&path);
            }
        }
    }

    /// Whether a folder other than the file at `except` is called `name`, in any place
    /// Geniuz reads.
    fn another_named(&self, name: &str, except: &Path) -> bool {
        let mut roots = vec![self.home.clone()];
        roots.extend(self.added().into_iter().filter(|d| d.is_dir()));
        let except = canonical(except);
        let (found, paused, _) = read_all(&roots, None);
        found
            .iter()
            .chain(paused.iter())
            .any(|f| name_key(&f.name) == name_key(name) && canonical(&f.db_path) != except)
    }

    /// Rename an empty root file to a name nothing opens, beside where it was, and put
    /// the link for older versions back in its place.
    fn set_aside(&self, db: &Path) -> FirstMove {
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        // Under the folders' lock, so nothing else is naming one in the same second.
        let mut n = 1;
        let aside = loop {
            let name = if n == 1 { format!("{}.empty-{}", DB_FILE, stamp) } else { format!("{}.empty-{}-{}", DB_FILE, stamp, n) };
            let path = self.home.join(name);
            if std::fs::symlink_metadata(&path).is_err() {
                break path;
            }
            n += 1;
        };
        if let Err(e) = std::fs::rename(db, &aside) {
            return FirstMove::Refused {
                why: format!("Couldn't rename the empty {} just now: {}", db.display(), e),
                backup: None,
            };
        }
        self.link_for_older(db);
        FirstMove::SetAside(aside)
    }

    /// Write the note naming the first folder, whole or not at all.
    fn note_first(&self, uuid: &str) -> Result<(), String> {
        let path = self.home.join(FIRST_FOLDER_FILE);
        let tmp = self.home.join(format!(".{}.{}", FIRST_FOLDER_FILE, std::process::id()));
        // Written only under the folders' lock, which this program holds: any other
        // is a move's that stopped part way through writing it.
        clear_stopped_notes(&self.home);
        let written = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .and_then(|mut f| f.write_all(format!("{}\n", uuid).as_bytes()).and_then(|_| f.sync_all()))
            .and_then(|_| std::fs::rename(&tmp, &path));
        if written.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        written.map_err(|e| format!("Couldn't note the first folder in {}: {}", path.display(), e))
    }
}

/// Put a root file a move gave up on back in WAL mode, as it was. Not where something
/// other than a file stands at a name SQLite gives its log or shared memory: in WAL mode
/// it couldn't be written at all, and as it is it still can.
fn back_in_wal(home: &Path, db: &Path) {
    let taken = GUARDS.iter().any(|g| std::fs::symlink_metadata(home.join(g)).is_ok_and(|m| !m.is_file()));
    if taken {
        return;
    }
    if let Ok(c) = identity::open_read_write(db) {
        let _ = c.execute_batch("PRAGMA journal_mode=WAL;");
    }
}

/// Whether this system gets the link for older versions at the root after a move.
const LINKS_FOR_OLDER: bool = cfg!(unix);

/// What the link for older versions is called while it is made: `.memory.db.link-<process ID>`.
#[cfg(unix)]
const LINK_TMP: &str = ".link-";

/// Remove the links a move stopped part way left under their hidden name. Called only
/// under the folders' lock.
#[cfg(unix)]
fn clear_stopped_links(home: &Path) {
    let prefix = format!(".{}{}", DB_FILE, LINK_TMP);
    let Ok(entries) = std::fs::read_dir(home) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|n| n.strip_prefix(&prefix)) else { continue };
        if !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()) && entry.file_type().is_ok_and(|t| t.is_symlink()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// What a copy is called in [`BACKUP_DIR`] while it is being made: `.<its name>.partial-<process ID>`.
const PARTIAL: &str = ".partial-";

/// Remove what a copy that was stopped part way left in [`BACKUP_DIR`]: its hidden
/// file, and SQLite's journal for it. Called only under the folders' lock. Nothing else
/// is touched: every backup's own name begins without a dot.
fn clear_stopped_copies(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let ours = name.starts_with(".first-folder-") && name.contains(PARTIAL);
        if ours && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Remove the temporary notes, `.first-folder.<process ID>`, that a move stopped while
/// writing the note left behind. Called only under the folders' lock. Nothing else by
/// another name is touched.
pub(super) fn clear_stopped_notes(home: &Path) {
    let prefix = format!(".{}.", FIRST_FOLDER_FILE);
    let Ok(entries) = std::fs::read_dir(home) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|n| n.strip_prefix(&prefix)) else { continue };
        if !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()) && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Open the root file for its move and hold it, alone, until the connection is dropped.
/// Refused, with why, if any other program has it open or puts it back in WAL mode.
///
/// 1. Leave WAL mode. SQLite refuses that while any other connection has the file open,
///    in any program, and it empties and removes the `-wal` and `-shm`. A file in use is
///    left where it is; nothing waits. This comes before exclusive locking mode: in that
///    mode SQLite leaves the `-shm` and keeps a `-journal`, and the guards' names would
///    be taken.
/// 2. Exclusive locking mode, then `BEGIN EXCLUSIVE`: from here until the connection is
///    dropped, no other connection reads or writes the file. One that opens it meanwhile
///    waits, and then finds the file gone from under the name it opened.
/// 3. The mode is asked again, holding the lock. Between 1 and 2 another program may
///    have opened the file and put it back in WAL mode: then it is not moved.
/// 4. The transaction is committed, having changed nothing. In exclusive locking mode
///    SQLite keeps the file's lock after it (measured with 3.54: another connection still
///    can't read), and this connection can then be the source of a backup, which SQLite
///    refuses from a connection in the middle of a write transaction.
///
/// `between` runs between 1 and 2: tests put another program's step there.
pub(super) fn hold_alone(db: &Path, between: impl FnOnce()) -> Result<Connection, String> {
    let in_use = || format!("{} is open in another program, so it is left where it is.", db.display());
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .map_err(|e| format!("Couldn't open {}: {}", db.display(), e))?;
    let mode = |conn: &Connection, sql: &str| conn.query_row(sql, [], |r| r.get::<_, String>(0)).unwrap_or_default();
    if !mode(&conn, "PRAGMA journal_mode=DELETE").eq_ignore_ascii_case("delete") {
        return Err(in_use());
    }
    between();
    if !mode(&conn, "PRAGMA locking_mode=EXCLUSIVE").eq_ignore_ascii_case("exclusive") {
        return Err(format!("{} can't be held alone, so it is left where it is.", db.display()));
    }
    if conn.execute_batch("BEGIN EXCLUSIVE").is_err() {
        return Err(in_use());
    }
    if !mode(&conn, "PRAGMA journal_mode").eq_ignore_ascii_case("delete") {
        return Err(format!(
            "{} was put back in WAL mode by another program while it was being taken, so it is left where it is.",
            db.display()
        ));
    }
    if conn.execute_batch("COMMIT").is_err() {
        return Err(in_use());
    }
    Ok(conn)
}

/// Whether the link at `db` is one [`Registry::link_for_older`] makes: it leads to
/// `<a folder's ID>/memory.db`, beside itself.
pub(super) fn is_link_for_older(db: &Path) -> bool {
    let Ok(target) = std::fs::read_link(db) else { return false };
    let mut parts = target.components();
    let (Some(std::path::Component::Normal(id)), Some(std::path::Component::Normal(file)), None) =
        (parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    file == DB_FILE && id.to_str().is_some_and(is_folder_id)
}

/// The names Geniuz's programs run under: the command line (and the MCP server and
/// `watch` it runs), the window, and the menu app. Compared without case, so the menu
/// app's `Geniuz` is one. Linux shortens a process's name to 15 characters.
const PROGRAM_NAMES: [&str; 3] = ["geniuz", "geniuz-dashboard", "geniuz-dashboar"];

/// Whether a program's file name is one of Geniuz's.
pub(super) fn is_geniuz_program(file_name: &str) -> bool {
    let name = file_name.strip_suffix(".exe").or_else(|| file_name.strip_suffix(".EXE")).unwrap_or(file_name);
    PROGRAM_NAMES.iter().any(|p| p.eq_ignore_ascii_case(name))
}

/// The other Geniuz programs running now, this one left out: by `ps` on Mac and Linux,
/// by `tasklist` on Windows. Whatever data directory each uses: that can't be read
/// from outside it.
pub fn other_geniuz_programs() -> Result<Vec<Running>, String> {
    let me = std::process::id();
    let mut found = list_programs()?;
    found.retain(|r| r.pid != me);
    Ok(found)
}

#[cfg(unix)]
fn list_programs() -> Result<Vec<Running>, String> {
    let run = |args: &[&str]| {
        std::process::Command::new("ps")
            .args(args)
            .output()
            .map_err(|e| format!("ps couldn't be run: {}", e))
            .and_then(|o| {
                if o.status.success() {
                    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
                } else {
                    Err(format!("ps failed: {}", String::from_utf8_lossy(&o.stderr).trim()))
                }
            })
    };
    let names = run(&["-A", "-o", "pid=", "-o", "comm="])?;
    let pids = parse_ps(&names);
    if pids.is_empty() {
        return Ok(Vec::new());
    }
    // Each one's whole command line, which says what it is ("geniuz mcp serve").
    let list = pids.iter().map(|(p, _)| p.to_string()).collect::<Vec<_>>().join(",");
    let lines = run(&["-ww", "-o", "pid=", "-o", "args=", "-p", &list]).unwrap_or_default();
    Ok(pids
        .into_iter()
        .map(|(pid, name)| {
            let args = lines.lines().find_map(|l| {
                let l = l.trim_start();
                let (p, rest) = l.split_once(char::is_whitespace)?;
                (p.parse::<u32>().ok()? == pid).then(|| rest.trim().to_string())
            });
            Running { pid, program: args.filter(|a| !a.is_empty()).unwrap_or(name) }
        })
        .collect())
}

/// `ps -o pid= -o comm=`: each line a process ID and its program, a path where the
/// system gives one. The Geniuz programs among them.
#[cfg(unix)]
pub(super) fn parse_ps(text: &str) -> Vec<(u32, String)> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim_start();
            let (pid, comm) = l.split_once(char::is_whitespace)?;
            let pid = pid.parse::<u32>().ok()?;
            let comm = comm.trim();
            let file = Path::new(comm).file_name()?.to_str()?;
            is_geniuz_program(file).then(|| (pid, comm.to_string()))
        })
        .collect()
}

#[cfg(windows)]
fn list_programs() -> Result<Vec<Running>, String> {
    let out = std::process::Command::new("tasklist")
        .args(["/FO", "CSV", "/NH"])
        .output()
        .map_err(|e| format!("tasklist couldn't be run: {}", e))?;
    if !out.status.success() {
        return Err(format!("tasklist failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(parse_tasklist(&String::from_utf8_lossy(&out.stdout)))
}

/// `tasklist /FO CSV /NH`: `"geniuz.exe","1234","Console","1","12,345 K"` per line.
#[cfg(any(windows, test))]
pub(super) fn parse_tasklist(text: &str) -> Vec<Running> {
    text.lines()
        .filter_map(|l| {
            let mut fields = l.trim().trim_start_matches('"').split("\",\"");
            let name = fields.next()?.to_string();
            let pid = fields.next()?.trim_matches('"').parse::<u32>().ok()?;
            is_geniuz_program(&name).then_some(Running { pid, program: name })
        })
        .collect()
}
