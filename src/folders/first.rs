//! The first folder, "My memory": the `memory.db` at the root of the data directory that
//! a Geniuz before 5.3.1 made, read when no folder is named. From 5.3.1 nothing makes
//! one, so a fresh data directory has none.
//!
//! One that is there gets a directory named by its ID, like every other folder: by itself
//! as the window or the MCP server starts ([`Registry::move_first_by_itself`]), on Windows
//! by the installer, or at once with `geniuz folder move-first` ([`Registry::move_first`]).
//! No scan or read ever starts that move. A Geniuz already released that opens the root path while the file
//! is being renamed goes on under the old name and writes a `-wal` there, which nothing
//! else reads: measured on 12 Dec 2026, when a move a scan made by itself lost keeps
//! that had said "Kept". Now the move is made only after a verified backup,
//! only while no other program is using the file, and with the root guarded (see
//! [`hold_alone`] and `guard_root`).
//!
//! On Mac and Linux, after the move, the root holds a link for older versions and three
//! guards (see `guard_root`), and they live exactly as long as each other: put up
//! together, taken down together, under the folders' lock, with no clock.
//!
//! What a scan does is keep that true and finish what a move left (see `tidy_root`):
//! the link and its guards for a moved folder; both taken away once the folder has gone
//! elsewhere; the guards of a move stopped before its new name taken away; a file under
//! two names given its link; an empty `memory.db` an older Geniuz left after the move
//! set aside. Never a move.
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

/// What a scan has to do about the root (see `tidy_root`).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Tidy {
    Nothing,
    /// Nothing at the root, the moved folder there: put up the link and its guards.
    Link,
    /// The link stands and a guard is missing.
    GuardsUp,
    /// The link leads nowhere now: take it and its guards away.
    LinkGone,
    /// One file under two names: put the link over the root name.
    FinishTwoNames,
    /// An empty root file an older Geniuz left after the move.
    SetAside,
    /// Guards with no link beside them.
    GuardsDown,
}

/// What is at the root of the data directory, for the line `folder list` adds.
#[derive(Debug, Clone, PartialEq)]
pub enum AtRoot {
    /// The first folder, as a Geniuz before 5.3.1 left it.
    FirstFolder(PathBuf),
    /// A file an older Geniuz made there after the first folder had moved.
    MadeAgain(PathBuf),
    /// An empty file an older Geniuz left after the first folder had moved, which a scan
    /// sets aside once it has stayed empty a few seconds.
    Empty(PathBuf),
}

/// Another Geniuz program running while the first folder is moved.
#[derive(Debug, Clone, PartialEq)]
pub struct Running {
    pub pid: u32,
    /// Its command line, or its name where that can't be read.
    pub program: String,
}

/// A program in the way of a move by itself, and why: `older` (this install, started
/// before it was updated: a restart of that program lets the move happen), `elsewhere`
/// (another install of Geniuz, which a restart starts again as it was), or `unknown`
/// (its start or file can't be read).
#[derive(Debug, Clone, PartialEq)]
pub struct InTheWay {
    pub pid: u32,
    pub program: String,
    pub why: &'static str,
}

/// What a move Geniuz makes by itself would do now: [`Registry::first_move_check`].
#[derive(Debug, Clone, PartialEq)]
pub enum FirstWait {
    /// No first folder at the root to move.
    Nothing,
    /// It would move at the next start of a Geniuz.
    Ready,
    /// Only these Geniuz programs are in the way, each with why.
    Programs(Vec<InTheWay>),
    /// Something else holds it back, said.
    Stays(String),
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
        /// Whether an older Geniuz made it after the first folder had moved.
        made_again: bool,
        /// Whether it is called "My memory" while another folder is too: one made again
        /// whose own name couldn't be written once it had moved, or two folders that had
        /// the name before.
        name_clash: bool,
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
        let meta = std::fs::symlink_metadata(&db).ok().filter(|m| m.is_file())?;
        if second_name_at_root(&self.home) {
            return None;
        }
        if meta.len() == 0 {
            // With no note, an empty file at the root is no folder at all, as on main:
            // the list says why it can't be read.
            return self.first_noted().map(|_| AtRoot::Empty(db));
        }
        Some(if self.moved_already() { AtRoot::MadeAgain(db) } else { AtRoot::FirstFolder(db) })
    }

    /// Whether the noted first folder has a file of its own, in its own directory.
    fn moved_already(&self) -> bool {
        self.first_noted()
            .is_some_and(|id| std::fs::symlink_metadata(self.home.join(&id).join(DB_FILE)).is_ok())
    }

    /// What every scan does about the root: finish what a move left and keep the link
    /// and its guards together, never start a move. With the old layout in place and no
    /// move ever tried, it only looks: nothing on disk changes, and no lock is taken.
    pub(super) fn tidy_root(&self) {
        let plan = self.root_plan();
        if plan == Tidy::Nothing {
            return;
        }
        // A scan made inside a change to the folders: this thread holds their lock, and a
        // second holder in the same program is refused. The tidy is left to a scan made
        // outside the change, as it always was. Asking would be refused, and with the
        // second try below would also hold the change up a tenth of a second each time.
        if self.holds_folders_lock() {
            return;
        }
        // One file under two names is finished before anything opens either name: a
        // moment's wait for the lock, which the move holds for microseconds there.
        //
        // Everything else gets a second try, a tenth of a second on. A refusal doesn't
        // always mean another program is changing the folders: a program being started
        // holds a copy of every file its parent has open until it is under way, the lock
        // file among them, so a lock this program let go a moment ago can still be held
        // for an instant by a child another thread is starting. With one try the tidy
        // was then skipped until the next scan, and the link stayed, or stayed away, that
        // long. Measured on a Mac: beside four threads starting programs, a try made
        // straight after letting go was refused about once in two hundred, and never with
        // no thread starting any; this module's test of the link and its guards, run 300
        // times beside those threads, failed 211 and 228 times with one try and not once
        // with two.
        let tries = if plan == Tidy::FinishTwoNames { 20 } else { 2 };
        let Some(lock) = self.folders_lock(tries) else { return };
        // Looked at again under the lock: another program may have done it meanwhile.
        match self.root_plan() {
            Tidy::Nothing => {}
            Tidy::Link => {
                self.put_guards_up();
                #[cfg(unix)]
                if let Some(first) = self.first_noted() {
                    let _ = self.link_over_root(&self.default_db(), &first);
                }
            }
            Tidy::GuardsUp => self.put_guards_up(),
            Tidy::LinkGone => {
                // The link first, then its guards: never a link without them.
                let _ = std::fs::remove_file(self.default_db());
                self.take_guards_down();
            }
            Tidy::FinishTwoNames => {
                self.put_guards_up();
                #[cfg(unix)]
                {
                    clear_stopped_links(&self.home);
                    if let Some(first) = self.first_noted() {
                        let _ = self.link_over_root(&self.default_db(), &first);
                    }
                }
            }
            Tidy::SetAside => {
                let _ = self.set_aside(&self.default_db());
            }
            Tidy::GuardsDown => self.take_guards_down(),
        }
        drop(lock);
    }

    /// What `tidy_root` has to do, from a few looks (no file is opened).
    fn root_plan(&self) -> Tidy {
        let db = self.default_db();
        let noted = self.first_noted();
        let noted_file = noted.as_ref().map(|id| self.home.join(id).join(DB_FILE));
        let noted_there = noted_file.as_ref().is_some_and(|p| p.is_file());
        let guards = self.guards_present();
        match std::fs::symlink_metadata(&db) {
            // Nothing at the root: the moved folder gets its link (and guards) back; with
            // no moved folder to lead to, no guards stand.
            Err(_) if noted_there && LINKS_FOR_OLDER => Tidy::Link,
            Err(_) if guards => Tidy::GuardsDown,
            Err(_) => Tidy::Nothing,
            Ok(m) if m.file_type().is_symlink() => {
                // Any link but the one this module makes is the person's own.
                if !is_link_for_older(&db) || noted.is_none() {
                    Tidy::Nothing
                } else if !db.exists() {
                    // The folder it led to has gone elsewhere (archived, or moved to
                    // another directory): an older Geniuz would find a first folder it
                    // can't open.
                    Tidy::LinkGone
                } else if !self.all_guards_up() {
                    Tidy::GuardsUp
                } else {
                    Tidy::Nothing
                }
            }
            Ok(m) if m.is_file() => {
                if noted_there && noted_file.as_ref().is_some_and(|f| same_file(&db, f)) {
                    // A move stopped between giving the file its new name and putting
                    // the link over the old one.
                    Tidy::FinishTwoNames
                } else if noted.is_some() && self.empty_left_by_older(&m) {
                    Tidy::SetAside
                } else if guards {
                    // Guards beside a plain file, with no link: a move stopped before the
                    // file's new name. They guard nothing (whoever opened this path opened
                    // this file, still here) and keep everyone from writing to it.
                    Tidy::GuardsDown
                } else {
                    Tidy::Nothing
                }
            }
            Ok(_) => Tidy::Nothing,
        }
    }

    /// Whether the root file is an empty one an older Geniuz left: no bytes, nothing in
    /// a `-wal` (SQLite writes a new file's first pages there), and left alone for
    /// [`EMPTY_FOR`]: one made a moment ago may be an older Geniuz's in the making.
    fn empty_left_by_older(&self, meta: &std::fs::Metadata) -> bool {
        let wal = self.home.join(format!("{}-wal", DB_FILE));
        // A directory there is a guard, not a log.
        let wal_empty = std::fs::metadata(&wal).map_or(true, |m| !m.is_file() || m.len() == 0);
        let old = meta.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age >= EMPTY_FOR);
        meta.len() == 0 && wal_empty && old
    }

    fn all_guards_up(&self) -> bool {
        !LINKS_FOR_OLDER || GUARDS.iter().all(|g| std::fs::symlink_metadata(self.home.join(g)).is_ok_and(|m| m.is_dir()))
    }

    /// Put up whichever guards are missing. A name something else already has is left
    /// as it is, and the link goes up all the same: with none, an older Geniuz would make
    /// a new memory.db beside that file and take it for its own log. Through the link,
    /// SQLite names its files after the file it leads to, and never looks at that one.
    fn put_guards_up(&self) {
        #[cfg(unix)]
        for name in GUARDS {
            let _ = std::fs::create_dir(self.home.join(name));
        }
    }

    /// Take the guards away. Only an empty directory is removed: anything else by one of
    /// these names is someone's.
    pub(super) fn take_guards_down(&self) {
        for name in GUARDS {
            let path = self.home.join(name);
            if std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) {
                let _ = std::fs::remove_dir(&path);
            }
        }
    }

    /// The folders' lock, trying `tries` times a tenth of a second apart.
    pub(super) fn folders_lock(&self, tries: usize) -> Option<std::fs::File> {
        for n in 0..tries {
            if let Some(l) = self.try_folders_lock() {
                return Some(l);
            }
            #[cfg(test)]
            WHEN_REFUSED.with(|told| {
                if let Some(tell) = told.borrow_mut().as_mut() {
                    tell();
                }
            });
            if n + 1 < tries {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
        None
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
        self.move_first_with(&other_geniuz_programs)
    }

    /// The same move, made by Geniuz itself: the window and the MCP server ask for it as
    /// they start, so My memory ends up in a directory named by its ID, like every other
    /// folder, with nobody asked. `None` where there is nothing to move; refused, with why,
    /// where it isn't moved now, and the next start asks again.
    ///
    /// `up_to` is the largest file, in bytes, this program moves: while it does, whoever
    /// wants the folder waits, and an MCP client may not wait long.
    ///
    /// Not on Windows: there the installer does it, and a person can tell it not to.
    pub fn move_first_by_itself(&self, up_to: u64) -> Option<FirstMove> {
        self.move_first_by_itself_if(up_to, &free_space, &others_are_current)
    }

    /// [`Registry::move_first_by_itself`], with the looks at the drive's free space and at
    /// the other Geniuz programs given.
    pub(super) fn move_first_by_itself_if(
        &self,
        up_to: u64,
        free: &dyn Fn(&Path) -> Option<u64>,
        others_current: &dyn Fn() -> Result<(), String>,
    ) -> Option<FirstMove> {
        if !LINKS_FOR_OLDER {
            return None;
        }
        // A data directory nothing can be written in: nothing to try, and nothing to say.
        if !can_write_in(&self.home) {
            return None;
        }
        // What a move that was stopped left is finished first, as any scan does: its own
        // guards would else be taken below for something else's.
        self.tidy_root();
        let Some(AtRoot::FirstFolder(db)) = self.at_root() else { return None };
        let not_now = |why: String| Some(FirstMove::Refused { why, backup: None });
        if let Some(why) = self.held_back(&db, up_to, free) {
            return not_now(why);
        }
        // An older program that is running goes on under the old path: its next write
        // would fail. It is left to finish, and the move to a later start.
        if let Err(why) = others_current() {
            return not_now(why);
        }
        Some(self.move_first_as(true, &|| Ok(Vec::new())).outcome)
    }

    /// What holds a move Geniuz makes by itself back, apart from the other programs
    /// running: shared by the move and by [`Registry::first_move_check`], so the two
    /// can't come to differ.
    fn held_back(&self, db: &Path, up_to: u64, free: &dyn Fn(&Path) -> Option<u64>) -> Option<String> {
        let size = std::fs::metadata(db).map(|m| m.len()).unwrap_or(0);
        if size > up_to {
            return Some(format!("at {} MB it takes a while to move. {} does it.", size / MB, MOVE_FIRST));
        }
        // What would refuse the move only after its backup is made is looked for first:
        // asked at every start, it would leave a backup each time.
        let taken = GUARDS.iter().any(|g| std::fs::symlink_metadata(self.home.join(g)).is_ok_and(|m| !m.is_file()));
        if taken {
            // Guards with My memory still at the root are most often another Geniuz's
            // move, under way at this moment: it holds the folders' lock while it moves.
            if self.change_under_way(std::time::Duration::ZERO) {
                return Some("another Geniuz is moving it at this moment.".to_string());
            }
            return Some(format!("something else has a name it needs in {}. {} says what.", self.home.display(), MOVE_FIRST));
        }
        if self.first_backups().max(self.tries()) >= TRIES_BY_ITSELF {
            return Some(format!("it has been tried {} times. {} says what stops it.", TRIES_BY_ITSELF, MOVE_FIRST));
        }
        // The backup is as large as the folder: it must not fill the drive, not even for
        // the moment before it fails.
        let needs = size + ROOM_LEFT;
        let has = free(&self.home)?;
        if has < needs {
            return Some(format!(
                "there isn't room on the drive for its backup. The move needs {} MB free (the backup, and {} MB to spare); {} MB are.",
                needs.div_ceil(MB),
                ROOM_LEFT / MB,
                has / MB
            ));
        }
        None
    }

    /// What a move Geniuz makes by itself would do at this moment, without doing it or
    /// changing anything. The menu asks this before offering to restart Claude. Unlike
    /// the move it doesn't first settle what a stopped move left (`tidy_root` writes);
    /// such a root reads as held back here, which only keeps the menu quiet.
    pub fn first_move_check(&self, up_to: u64) -> FirstWait {
        self.first_move_check_if(up_to, &free_space, &older_programs)
    }

    pub(super) fn first_move_check_if(
        &self,
        up_to: u64,
        free: &dyn Fn(&Path) -> Option<u64>,
        older: &dyn Fn() -> Result<Vec<InTheWay>, String>,
    ) -> FirstWait {
        if !LINKS_FOR_OLDER {
            return FirstWait::Stays("the installer does it on Windows.".to_string());
        }
        if !can_write_in(&self.home) {
            return FirstWait::Stays(format!("nothing can be written in {}.", self.home.display()));
        }
        let Some(AtRoot::FirstFolder(db)) = self.at_root() else { return FirstWait::Nothing };
        if let Some(why) = self.held_back(&db, up_to, free) {
            return FirstWait::Stays(why);
        }
        match older() {
            Err(why) => FirstWait::Stays(why),
            Ok(programs) if programs.is_empty() => FirstWait::Ready,
            Ok(programs) => FirstWait::Programs(programs),
        }
    }

    /// How many times Geniuz itself started a backup for this move, since the last move that was
    /// made: one that was stopped, or failed, leaves no backup to count.
    fn tries(&self) -> usize {
        std::fs::read_to_string(self.home.join(TRIES_FILE)).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0)
    }

    /// How many backups of a first folder are here.
    fn first_backups(&self) -> usize {
        std::fs::read_dir(self.home.join(BACKUP_DIR))
            .map(|entries| entries.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("first-folder-")).count())
            .unwrap_or(0)
    }

    /// [`Registry::move_first`], with the way to list the other Geniuz programs given:
    /// tests give it, so a Geniuz running on the computer that runs them changes nothing.
    /// It is asked once at the start and, where there is no link for older versions,
    /// again just before the rename.
    pub(super) fn move_first_with(&self, list: &dyn Fn() -> Result<Vec<Running>, String>) -> MoveFirstReport {
        self.move_first_as(false, list)
    }

    /// The move, made by Geniuz itself or asked for by a person.
    fn move_first_as(&self, by_itself: bool, list: &dyn Fn() -> Result<Vec<Running>, String>) -> MoveFirstReport {
        // What an earlier move left is finished first, as any scan does.
        self.tidy_root();
        let running = list();
        let outcome = self.move_first_checked(by_itself, &running, list);
        MoveFirstReport { outcome, running }
    }

    fn move_first_checked(
        &self,
        by_itself: bool,
        running: &Result<Vec<Running>, String>,
        list: &dyn Fn() -> Result<Vec<Running>, String>,
    ) -> FirstMove {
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
            if let Some(why) = others_in_the_way(running) {
                return refuse(why);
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
        let mut done = self.move_first_locked(by_itself, &db, list);
        drop(lock);
        // Read from a scan, as `folder list` reads it, so the two never disagree: a copy of
        // a folder blocks it, which is no clash of names and which no rename would end.
        if let FirstMove::Moved { to, name_clash, .. } = &mut done {
            let scan = self.scan();
            *name_clash = scan.first_name_clashes() && scan.has_the_first_name(to);
        }
        done
    }

    /// The first folder's place, when it already has a directory of its own.
    fn already(&self) -> Option<FirstMove> {
        let id = self.first_noted()?;
        let at = self.home.join(&id).join(DB_FILE);
        at.is_file().then_some(FirstMove::Already { uuid: id, at })
    }

    fn move_first_locked(&self, by_itself: bool, db: &Path, list: &dyn Fn() -> Result<Vec<Running>, String>) -> FirstMove {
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
        // start made it and stopped. A scan sets it aside (see `tidy_root`); here only one
        // made a moment ago is left, as one an older Geniuz may still be making.
        if meta.len() == 0 && self.first_noted().is_some() {
            if self.empty_left_by_older(&meta) {
                return self.set_aside(db);
            }
            return refuse(format!(
                "{} is an empty file made a moment ago, perhaps by an older Geniuz starting now. \
                 Nothing was moved; run this again in a few seconds.",
                db.display()
            ));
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
        // One made again is moved by the command whether or not it holds anything. Left
        // at the root while it is empty, as it was at first, it kept the first folder's
        // name beside the first folder, and a keep or a read that named "My memory" was
        // refused in every version, with nothing to say how to end that (seen on Windows
        // with the released 5.3.0). Moved, it has a directory and a name of its own. An
        // older Geniuz that starts again makes another, and the person is told so.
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
        // named for what it is, so the name still means one folder. Decided here and
        // written once the file has moved: written before it was held, a move that was
        // then refused left the folder renamed with "Nothing was moved" beside it; and
        // written through the held connection, SQLite would keep a -journal at the root,
        // where the guards go.
        let rename_to = (made_again && name_key(&name) == name_key(DEFAULT_NAME) && self.another_named(DEFAULT_NAME, db))
            .then(|| format!("{} (from an older Geniuz, {})", DEFAULT_NAME, folder.short_id()));
        // On Mac and Linux the move needs a second name for the file (see
        // `swap_in_link`). Asked before anything is written: on a drive without them
        // (exFAT, FAT, some network shares) nothing is copied or moved.
        #[cfg(unix)]
        if let Err(e) = self.can_hard_link() {
            return refuse(format!(
                "The drive that holds {} can't give a file a second name ({}), which the move needs. \
                 Nothing was copied or moved; your first folder stays where it is and works as before.",
                self.home.display(),
                e
            ));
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
            back_in_wal(&self.home, db, BUSY_WAIT);
            FirstMove::Refused { why, backup }
        };
        // Counted before the copy is started, so one that is stopped is counted too. Not
        // one a person asked for: they are told what became of it.
        if by_itself {
            let _ = std::fs::write(self.home.join(TRIES_FILE), format!("{}\n", self.tries() + 1));
        }
        let (backup, memories) = match self.back_up(&conn, db, &id) {
            Ok(done) => done,
            Err(why) => return give_up(conn, format!("The backup couldn't be made: {} Nothing was moved.", why), None),
        };
        let kept = Some(backup.clone());
        // Noted before anything moves: a move that stops between the two still knows
        // which folder is the first, wherever its file is. A note naming a folder that
        // has no file of its own any more (archived, say) is rewritten: the file at the
        // root is the first folder now, the one an older Geniuz reads.
        if self.first_noted().is_none() || !self.moved_already() {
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
        let unguard = || self.take_guards_down();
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
            // Asked again just before the rename: one started during the backup would
            // make a new first folder at the root once this one had gone.
            if let Some(why) = others_in_the_way(&list()) {
                if !empty_dir {
                    let _ = std::fs::remove_dir(&dir);
                }
                return give_up(conn, why, kept);
            }
            drop(conn);
            None::<Connection>
        };
        #[cfg(not(windows))]
        let _ = list;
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
                back_in_wal(&self.home, db, BUSY_WAIT);
                return FirstMove::Refused { why, backup: kept };
            }
            #[cfg(not(windows))]
            {
                return give_up(conn, why, kept);
            }
        }
        let _ = std::fs::remove_file(self.home.join(TRIES_FILE));
        // Said only if it is so: a link at the root that leads to a folder.
        let linked = std::fs::symlink_metadata(db).is_ok_and(|m| m.file_type().is_symlink()) && db.exists();
        drop(conn);
        // Back in WAL mode, under its new name.
        if let Ok(moved) = identity::open_read_write(&to) {
            let _ = moved.execute_batch("PRAGMA journal_mode=WAL;");
        }
        // And named for what it is, where that was decided above. If the name can't be
        // written the folder has still moved, and is reported under the name it has, with
        // the clash that leaves. A run stopped just here says nothing: `folder list` does.
        if let Some(new) = rename_to {
            if identity::replace_meta(&to, KEY_NAME, &new).is_ok() {
                name = new;
            }
        }
        // Whether the name is another folder's too is asked once the lock is let go.
        FirstMove::Moved { uuid: id, name, from: db.to_path_buf(), to, backup, memories, linked, made_again, name_clash: false }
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
            // A handle that can write: Windows flushes a file only through one (a read-only
            // handle is refused, "Access is denied"), where Mac and Linux take either.
            std::fs::OpenOptions::new()
                .write(true)
                .open(&partial)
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
        // Its own name, one nothing has: this runs under the folders' lock, and nothing
        // else writes in this directory. A rename, not a second name, so a drive without
        // those can still hold a backup. A copy whose name can't be given stays where it
        // is and is named: once checked, it is never removed.
        let name_it = |from: &Path, suffix: &str| -> Result<PathBuf, String> {
            let path = (1..100)
                .map(|n| if n == 1 { format!("{}{}.db", stem, suffix) } else { format!("{}-{}{}.db", stem, n, suffix) })
                .map(|name| dir.join(name))
                .find(|p| std::fs::symlink_metadata(p).is_err())
                .ok_or_else(|| format!("couldn't find a free name for the copy in {}", dir.display()))?;
            std::fs::rename(from, &path).map_err(|e| format!("couldn't name the copy {}: {}", path.display(), e))?;
            sync_dir(&dir);
            Ok(path)
        };
        match checked {
            Ok(()) => {
                // Marked as checked first: from here it is a backup, and never removed.
                let checked = dir.join(format!(".{}.db{}{}", stem, CHECKED, std::process::id()));
                if let Err(e) = std::fs::rename(&partial, &checked) {
                    let _ = std::fs::remove_file(&partial);
                    return Err(format!("couldn't keep the checked copy: {}", e));
                }
                name_it(&checked, "").map(|path| (path, memories)).map_err(|why| {
                    format!("{}; the checked copy is kept at {}", why, checked.display())
                })
            }
            Err(why) => Err(match name_it(&partial, "-not-verified") {
                Ok(kept) => format!("{}; it is kept at {}", why, kept.display()),
                Err(_) => why,
            }),
        }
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

    /// Whether the data directory's drive can give a file a second name: tried on a
    /// file of its own, which is taken away again.
    #[cfg(unix)]
    fn can_hard_link(&self) -> std::io::Result<()> {
        clear_stopped_probes(&self.home);
        let a = self.home.join(format!("{}{}", PROBE, std::process::id()));
        let b = self.home.join(format!("{}{}.2", PROBE, std::process::id()));
        let _ = std::fs::remove_file(&b);
        std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(&a)?;
        let linked = std::fs::hard_link(&a, &b);
        let _ = std::fs::remove_file(&b);
        let _ = std::fs::remove_file(&a);
        linked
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

    /// Give an empty root file, left by an older Geniuz after the first folder moved, a
    /// name nothing opens, beside where it was. Never deleted. Called under the folders'
    /// lock. Not opened: SQLite, taking even an empty transaction on an empty file, writes
    /// its first page and keeps a journal. A program that has it open and writes after
    /// this fails on the guards, where the link stands (see below).
    ///
    /// Where the moved first folder is there to lead to, the link for older versions
    /// (and its guards) takes the old name in the same step that the file leaves it, as
    /// in the move: there is never a moment with nothing at the root. With no folder to
    /// lead to, the root is left empty, as it should be.
    fn set_aside(&self, db: &Path) -> FirstMove {
        let left = |why: String| FirstMove::Refused { why, backup: None };
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let mut n = 1;
        let aside = loop {
            let name = if n == 1 { format!("{}.empty-{}", DB_FILE, stamp) } else { format!("{}.empty-{}-{}", DB_FILE, stamp, n) };
            let path = self.home.join(name);
            if std::fs::symlink_metadata(&path).is_err() {
                break path;
            }
            n += 1;
        };
        if !std::fs::symlink_metadata(db).is_ok_and(|m| m.is_file() && m.len() == 0) {
            return left(format!("{} is no longer empty, so it is left where it is.", db.display()));
        }
        let first = self.first_noted().filter(|id| self.home.join(id).join(DB_FILE).is_file());
        #[cfg(unix)]
        let done = std::fs::hard_link(db, &aside).and_then(|_| match &first {
            Some(id) => {
                // Up before the name changes: a program that opened the empty file
                // fails on them rather than writing into the file set aside.
                self.put_guards_up();
                self.link_over_root(db, id).inspect_err(|_| {
                    let _ = std::fs::remove_file(&aside);
                })
            }
            None => std::fs::remove_file(db),
        });
        #[cfg(not(unix))]
        let done = {
            let _ = &first;
            std::fs::rename(db, &aside)
        };
        match done {
            Ok(()) => FirstMove::SetAside(aside),
            Err(e) => left(format!("Couldn't rename the empty {} just now: {}", db.display(), e)),
        }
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
            .and_then(|_| crate::rename_over(&tmp, &path));
        if written.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        written.map_err(|e| format!("Couldn't note the first folder in {}: {}", path.display(), e))
    }
}

/// Put a root file a move gave up on back in WAL mode, as it was. Not where something
/// other than a file stands at a name SQLite gives its log or shared memory: in WAL mode
/// it couldn't be written at all, and as it is it still can. Waits up to `wait` for a
/// program that is using it, and then leaves it: the next keep or recall sets the mode,
/// and nothing is at risk meanwhile.
fn back_in_wal(home: &Path, db: &Path, wait: std::time::Duration) {
    let taken = GUARDS.iter().any(|g| std::fs::symlink_metadata(home.join(g)).is_ok_and(|m| !m.is_file()));
    if taken {
        return;
    }
    if let Ok(c) = identity::open_read_write(db) {
        let _ = c.busy_timeout(wait);
        let _ = c.execute_batch("PRAGMA journal_mode=WAL;");
    }
}

/// How long a move that gives up waits to put the file back in WAL mode.
const BUSY_WAIT: std::time::Duration = std::time::Duration::from_secs(30);
/// The same where another program is known to have the file. Short: the person is waiting
/// for a refusal, and SQLite keeps new readers out while it waits.
const BUSY_WAIT_IN_USE: std::time::Duration = std::time::Duration::from_secs(1);
/// How long the hold waits for the file once it is out of WAL mode.
const HOLD_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Whether a refusal may be another program's doing: one that has the folder open or
/// locked, is changing the folders, or is an older Geniuz just starting. Only then is a
/// list of the Geniuz programs running of any use beside it. It reads the refusals'
/// own words, and is kept beside them: a refusal it misses only goes without the list.
pub fn refused_as_in_use(why: &str) -> bool {
    ["another program", "Another program", "database is locked", "can't be held alone", "by an older Geniuz starting"]
        .iter()
        .any(|words| why.contains(words))
}

impl Scan {
    /// Whether "My memory" names more than one folder: so it is after an older Geniuz
    /// has made a first folder again, until one of the two has another name. The same
    /// answer [`Registry::find`] gives, which says a blocked folder of that name first.
    pub fn first_name_clashes(&self) -> bool {
        let first = name_key(DEFAULT_NAME);
        !self.blocked.iter().any(|b| name_key(&b.name) == first)
            && self.folders.iter().filter(|f| name_key(&f.name) == first).count() > 1
    }

    /// Whether the folder whose file is `db` is called "My memory".
    pub fn has_the_first_name(&self, db: &Path) -> bool {
        self.name_of(db).is_some_and(|name| name_key(name) == name_key(DEFAULT_NAME))
    }

    /// What the folder whose file is `db` is called, where this scan found it.
    pub fn name_of(&self, db: &Path) -> Option<&str> {
        self.folders.iter().find(|f| f.db_path == db).map(|f| f.name.as_str())
    }
}

/// How a refusal begins when it is the other programs running that stop the move, and
/// names them itself. Whoever prints the refusal then has no need to list them again.
pub const OTHERS_RUNNING: &str = "Other Geniuz programs are running";

/// Why the move can't go on with these other Geniuz programs running, where there is no
/// link for older versions; `None` when there are none and that is known.
fn others_in_the_way(running: &Result<Vec<Running>, String>) -> Option<String> {
    match running {
        Ok(list) if list.is_empty() => None,
        Ok(list) => Some(format!(
            "{}: {}. Quit them (Claude Desktop runs Geniuz for its tools, \
             and the Geniuz window and menu app are others), then run this again. Nothing was moved.",
            OTHERS_RUNNING,
            list.iter().map(|r| format!("{} (process {})", r.program, r.pid)).collect::<Vec<_>>().join(", ")
        )),
        Err(why) => Some(format!("Couldn't tell whether other Geniuz programs are running ({}), so nothing was moved.", why)),
    }
}

/// Make a directory's new names last, where the system can: on Mac and Linux by syncing
/// the directory. Windows opens no directory as a file this way, and its file system
/// keeps names by itself; nothing is done there.
fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    let _ = std::fs::File::open(dir).and_then(|d| d.sync_all());
    #[cfg(not(unix))]
    let _ = dir;
}

/// Whether this system gets the link for older versions at the root after a move.
const LINKS_FOR_OLDER: bool = cfg!(unix);

/// What the file the move makes to ask whether the drive can give a file a second name
/// is called: `.move-first-probe-<process ID>`, and its second name the same with `.2`.
#[cfg(unix)]
const PROBE: &str = ".move-first-probe-";

/// Remove the probes a move killed in that moment left. Called only under the folders'
/// lock; only empty files by those names are touched.
#[cfg(unix)]
fn clear_stopped_probes(home: &Path) {
    let Ok(entries) = std::fs::read_dir(home) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(rest) = name.to_str().and_then(|n| n.strip_prefix(PROBE)) else { continue };
        let pid = rest.strip_suffix(".2").unwrap_or(rest);
        let empty_file = entry.metadata().is_ok_and(|m| m.is_file() && m.len() == 0) && entry.file_type().is_ok_and(|t| t.is_file());
        if !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()) && empty_file {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Called, in tests only, each time a try for the folders' lock is refused. A test
    /// that holds the lock lets go here, at a point it knows, where a clock would decide
    /// the order differently on a busy computer.
    pub(super) static WHEN_REFUSED: std::cell::RefCell<Option<Box<dyn FnMut()>>> = const { std::cell::RefCell::new(None) };
}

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

/// What a copy is called once it has passed its check, for the moment before it gets its
/// own name: `.<its name>.checked-<process ID>`.
const CHECKED: &str = ".checked-";

/// Clear up what a copy that was stopped part way left in [`BACKUP_DIR`]. A copy not yet
/// checked (`.partial-`), and SQLite's journal for one, are removed. A checked copy
/// (`.checked-`) is never removed: it is given a name of its own, ending `-recovered`.
/// Called only under the folders' lock. Nothing else is touched: every backup's own
/// name begins without a dot.
fn clear_stopped_copies(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !name.starts_with(".first-folder-") || !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        if name.contains(PARTIAL) {
            let _ = std::fs::remove_file(entry.path());
        } else if name.contains(CHECKED) && !name.ends_with("-journal") {
            let stem = name.trim_start_matches('.').split(".db").next().unwrap_or("first-folder").to_string();
            let free = (1..100)
                .map(|n| if n == 1 { format!("{}-recovered.db", stem) } else { format!("{}-recovered-{}.db", stem, n) })
                .map(|n| dir.join(n))
                .find(|p| std::fs::symlink_metadata(p).is_err());
            if let Some(to) = free {
                let _ = std::fs::rename(entry.path(), to);
            }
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
/// Refused after 1, the file is put back in WAL mode, as every Geniuz sets it, if the
/// other program lets go of it within a moment.
///
/// `between` runs between 1 and 2: tests put another program's step there.
pub(super) fn hold_alone(db: &Path, between: impl FnOnce()) -> Result<Connection, String> {
    hold_alone_waiting(db, between, HOLD_WAIT, BUSY_WAIT_IN_USE)
}

/// [`hold_alone`], with its two waits given: for the file, and to put WAL mode back.
pub(super) fn hold_alone_waiting(
    db: &Path,
    between: impl FnOnce(),
    for_the_file: std::time::Duration,
    to_put_back: std::time::Duration,
) -> Result<Connection, String> {
    let in_use = || format!("{} is open in another program, so it is left where it is.", db.display());
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .map_err(|e| format!("Couldn't open {}: {}", db.display(), e))?;
    conn.busy_timeout(for_the_file).map_err(|e| format!("Couldn't open {}: {}", db.display(), e))?;
    let left_wal = conn.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get::<_, String>(0)).unwrap_or_default();
    if !left_wal.eq_ignore_ascii_case("delete") {
        return Err(in_use());
    }
    between();
    if let Err(why) = hold_out_of_wal(&conn, db) {
        drop(conn);
        back_in_wal(db.parent().unwrap_or(Path::new("")), db, to_put_back);
        return Err(why);
    }
    Ok(conn)
}

/// Steps 2 to 4 of [`hold_alone`], on a connection that has left WAL mode.
fn hold_out_of_wal(conn: &Connection, db: &Path) -> Result<(), String> {
    let in_use = || format!("{} is open in another program, so it is left where it is.", db.display());
    let mode = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, String>(0)).unwrap_or_default();
    if !mode("PRAGMA locking_mode=EXCLUSIVE").eq_ignore_ascii_case("exclusive") {
        return Err(format!("{} can't be held alone, so it is left where it is.", db.display()));
    }
    if conn.execute_batch("BEGIN EXCLUSIVE").is_err() {
        return Err(in_use());
    }
    if !mode("PRAGMA journal_mode").eq_ignore_ascii_case("delete") {
        return Err(format!(
            "{} was put back in WAL mode by another program while it was being taken, so it is left where it is.",
            db.display()
        ));
    }
    if conn.execute_batch("COMMIT").is_err() {
        return Err(in_use());
    }
    Ok(())
}

/// Whether the plain file at the root of `home` is a second name of the noted first
/// folder's file: a move stopped between the file's new name and the link (see
/// `swap_in_link`). Until a scan finishes it, nothing in this version opens the root
/// name: two names would mean two logs for one file. Cheap where there is no note.
pub(super) fn second_name_at_root(home: &Path) -> bool {
    let root = home.join(DB_FILE);
    if !std::fs::symlink_metadata(&root).is_ok_and(|m| m.is_file()) {
        return false;
    }
    let Ok(text) = std::fs::read_to_string(home.join(FIRST_FOLDER_FILE)) else { return false };
    let id = text.trim().to_uppercase();
    is_folder_id(&id) && same_file(&root, &home.join(&id).join(DB_FILE))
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

/// What a move Geniuz made by itself came to, for the log of the program that made it. A
/// refusal is said there too, and the next start asks again.
pub fn say_moved(outcome: Option<FirstMove>) {
    match outcome {
        Some(FirstMove::Moved { name, to, backup, .. }) => {
            eprintln!("[geniuz] {} now has a directory of its own, {}. A backup is at {}.", name, to.display(), backup.display())
        }
        Some(FirstMove::Refused { why, .. }) => eprintln!("[geniuz] The first folder stays where it is for now: {}", why),
        _ => {}
    }
}

/// A move Geniuz makes by itself is not tried again once it has made, or started, this
/// many backups: something keeps stopping it, and `folder move-first` says what.
const TRIES_BY_ITSELF: usize = 3;

/// Where the tries are counted, in the data directory, until a move is made.
pub(super) const TRIES_FILE: &str = "first-folder-tries";

pub(super) const MB: u64 = 1_000_000;

/// What a move Geniuz makes by itself leaves free on the drive, beside its backup.
pub(super) const ROOM_LEFT: u64 = 100 * MB;

/// The largest first folder the MCP server moves as it starts. Moving 4.2 GB took five
/// seconds on a fast drive, and a client's next message waits that long; this much is
/// done in about one. The window, and `folder move-first`, move any size.
pub const SERVER_MOVES_UP_TO: u64 = 500 * MB;

/// The bytes free, for this person, on the drive that holds `dir`. `None` if it can't be told.
#[cfg(target_os = "macos")]
pub(super) fn free_space(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    // Not statvfs: macOS counts its blocks in 32 bits, and a large drive would read as full.
    // SAFETY: all zeroes is a valid statfs, the path ends in a zero, and the result is read
    // only if the call says it filled it in.
    let mut fs: libc::statfs = unsafe { std::mem::zeroed() };
    (unsafe { libc::statfs(path.as_ptr(), &mut fs) } == 0).then(|| fs.f_bavail.saturating_mul(u64::from(fs.f_bsize)))
}

#[cfg(all(unix, not(target_os = "macos")))]
#[allow(clippy::unnecessary_cast)] // the fields' types differ between systems
pub(super) fn free_space(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    // SAFETY: all zeroes is a valid statvfs, the path ends in a zero, and the result is
    // read only if the call says it filled it in.
    let mut fs: libc::statvfs = unsafe { std::mem::zeroed() };
    (unsafe { libc::statvfs(path.as_ptr(), &mut fs) } == 0).then(|| (fs.f_bavail as u64).saturating_mul(fs.f_frsize as u64))
}

#[cfg(not(unix))]
pub(super) fn free_space(_dir: &Path) -> Option<u64> {
    None
}

/// Whether this person can make files in `dir`.
#[cfg(unix)]
fn can_write_in(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else { return false };
    // SAFETY: the path ends in a zero, and the call only reads it.
    unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
}

#[cfg(not(unix))]
fn can_write_in(_dir: &Path) -> bool {
    true
}

/// Whether every other Geniuz program this person is running is the one installed now:
/// the window, the menu app or an MCP server from the same installation as this program,
/// started after that was put in place. Replacing an app leaves what is running as it
/// was, under the same name and path: only when it started tells. Those three hold no
/// folder open between calls. Any other Geniuz program (`watch` follows a folder for as
/// long as it runs), one from elsewhere, or one that can't be told, is not, and is named.
#[cfg(unix)]
fn others_are_current() -> Result<(), String> {
    #[cfg(debug_assertions)]
    if std::env::var_os("GENIUZ_TEST_NO_OTHER_PROGRAMS").is_some_and(|v| v == "1") {
        return Ok(());
    }
    let own = std::env::current_exe().and_then(std::fs::canonicalize).map_err(|e| format!("this program's own file can't be found: {}.", e))?;
    let programs = other_geniuz_programs().map_err(|e| format!("the other programs running can't be listed: {}.", e))?;
    all_current(&programs, &owner_and_start, &|r, when| program_of(r.pid).is_some_and(|exe| is_current(&own, &exe, &r.program, when)))
}

/// Every other Geniuz program that [`others_are_current`] would find in the way, with why.
#[cfg(unix)]
fn older_programs() -> Result<Vec<InTheWay>, String> {
    #[cfg(debug_assertions)]
    if std::env::var_os("GENIUZ_TEST_NO_OTHER_PROGRAMS").is_some_and(|v| v == "1") {
        return Ok(Vec::new());
    }
    let own = std::env::current_exe().and_then(std::fs::canonicalize).map_err(|e| format!("this program's own file can't be found: {}.", e))?;
    let programs = other_geniuz_programs().map_err(|e| format!("the other programs running can't be listed: {}.", e))?;
    Ok(programs
        .into_iter()
        .filter(|r| in_the_way(r, &owner_and_start, &|r, when| program_of(r.pid).is_some_and(|exe| is_current(&own, &exe, &r.program, when))))
        .map(|r| {
            let why = match program_of(r.pid).and_then(|exe| std::fs::canonicalize(exe).ok()) {
                Some(exe) if exe == own => "older",
                Some(_) => "elsewhere",
                None => "unknown",
            };
            InTheWay { pid: r.pid, program: r.program, why }
        })
        .collect())
}

#[cfg(not(unix))]
fn older_programs() -> Result<Vec<InTheWay>, String> {
    Err("the installer does it on Windows.".to_string())
}

/// The MCP servers of this installation that this person's AI apps are running. None on
/// Windows, where the installer closes what is running first.
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Servers {
    pub running: usize,
    /// Of those, the ones started before it was last put in place: each goes on being the
    /// older Geniuz until the app that started it is opened again.
    pub older: usize,
    /// Besides those, servers that can't be placed: from before then, their file since
    /// moved or gone, or with no telling when they started. Most likely older ones.
    pub unsure: usize,
    /// The apps that run them all, each kind of app once.
    pub apps: Vec<AppServers>,
}

/// One kind of app, and how many of it have a server of this installation: programs, not
/// connections, of which one can have two.
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize)]
pub struct AppServers {
    /// As a person knows it: "Claude Desktop", "Claude Code". None where it can't be told.
    pub name: Option<String>,
    pub open: usize,
    /// Of those, the ones with a server from before the last update.
    pub older: usize,
    /// And the ones that may have one.
    pub unsure: usize,
    /// Where the older and unsure ones are, for an app that is opened in a directory:
    /// that directory's name.
    pub older_in: Vec<String>,
}

/// The servers, and for the apps on an older one the two times that explain it.
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ServersNow {
    #[serde(flatten)]
    pub servers: Servers,
    pub late: Vec<Late>,
}

/// When an app with an older server, or one that may be older, was opened, and when Geniuz
/// was updated: "still the older one" alone reads, to someone who opened the app again just
/// before the update, as if that had failed. In seconds since 1970. An app is only here
/// where both are known and in that order.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Late {
    pub app: String,
    /// The one opened first, where several are open.
    pub opened: i64,
    pub updated: i64,
}

/// An app as [`app_of`] finds it.
#[cfg(unix)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct AppFound {
    pub name: &'static str,
    /// The name, where it is not one known here: an app bundle's own.
    pub other: Option<String>,
    pub place: Option<String>,
}

#[cfg(unix)]
pub fn servers_running() -> Result<ServersNow, String> {
    let own = std::env::current_exe().and_then(std::fs::canonicalize).map_err(|e| format!("this program's own file can't be found: {}.", e))?;
    // Where install.sh puts the command line. On Linux the window is a package of its own,
    // somewhere else, and those are its servers; each is judged by its own file, so one
    // whose command line was not updated with the window passes for current. On a Mac the
    // app brings its own command line, and one left there is another, older installation.
    let bin = if cfg!(target_os = "linux") { std::fs::canonicalize(crate::data_dir().join("bin")).ok() } else { None };
    let servers = other_geniuz_programs()?;
    // After the servers: whatever started one of them is there to be found.
    let there = Everything::now()?;
    Ok(look_at_servers(&own, bin.as_deref(), &servers, &|pid| there.started(pid), &program_of, &|pid| app_of(pid, &|pid| there.parent(pid), &working_dir), &opened_at))
}

#[cfg(not(unix))]
pub fn servers_running() -> Result<ServersNow, String> {
    Ok(ServersNow::default())
}

/// [`look_at_servers`], without the times.
#[cfg(all(unix, test))]
pub(super) fn count_servers(
    own: &Path,
    bin: Option<&Path>,
    programs: &[Running],
    started: &dyn Fn(u32) -> Started,
    file_of: &dyn Fn(u32) -> Option<PathBuf>,
    app: &dyn Fn(u32) -> Option<(u32, Option<AppFound>)>,
) -> Servers {
    look_at_servers(own, bin, programs, started, file_of, app, &|_| None).servers
}

/// [`servers_running`], with the programs and the looks at each of them given.
#[cfg(unix)]
fn look_at_servers(
    own: &Path,
    bin: Option<&Path>,
    programs: &[Running],
    started: &dyn Fn(u32) -> Started,
    file_of: &dyn Fn(u32) -> Option<PathBuf>,
    app: &dyn Fn(u32) -> Option<(u32, Option<AppFound>)>,
    opened: &dyn Fn(u32) -> Option<i64>,
) -> ServersNow {
    let ours = |file: &Path| installation(file) == installation(own) || (bin.is_some() && file.parent() == bin);
    let mut found = Servers::default();
    // How each is: 0 current, 1 it can't be told, 2 older. When what it is older than was
    // put in place. The app it belongs to, last.
    let mut run_by: Vec<(u8, Option<i64>, Option<(u32, Option<AppFound>)>)> = Vec::new();
    for r in programs {
        let Some(named) = r.program.trim_end().strip_suffix(" mcp serve").map(Path::new) else { continue };
        let when = match started(r.pid) {
            Started::At(when) => Some(when),
            Started::Unknown => None,
            Started::Gone | Started::AnotherPersons => continue,
        };
        let (running, older, unsure) = (found.running, found.older, found.unsure);
        // By the path it was started with, where that is one. A program whose file was
        // replaced is found by the system where the old file went (an app moved aside, the
        // Trash), or nowhere, and would pass for another installation's (measured).
        let file = if named.is_absolute() { Some(named.to_path_buf()) } else { file_of(r.pid) };
        let mut updated = when.and_then(|_| placed_at(own));
        match file.and_then(|f| std::fs::canonicalize(f).ok()) {
            Some(file) if ours(&file) => match when {
                // Of its own installation, so that only its start is judged.
                Some(when) => {
                    found.running += 1;
                    found.older += usize::from(!is_current(&file, &file, &r.program, when));
                    updated = placed_at(&file);
                }
                None => found.unsure += 1,
            },
            // By name alone and not where this Geniuz is, or by a path where there is
            // nothing any more. One started since this was put in place is another
            // installation's; before, it may have been this one's.
            at if (at.is_none() || !named.is_absolute()) && when.is_none_or(|when| !is_current(own, own, " mcp serve", when)) => found.unsure += 1,
            _ => {}
        }
        if (found.running, found.unsure) != (running, unsure) {
            let how = if found.older > older { 2 } else if found.unsure > unsure { 1 } else { 0 };
            run_by.push((how, updated, app(r.pid)));
        }
    }
    // The older ones first, so that a program with one of each is an older one.
    run_by.sort_by_key(|(how, ..)| std::cmp::Reverse(*how));
    let mut seen = std::collections::HashSet::new();
    // For each kind of app with a late one: when each of those was opened and Geniuz updated.
    let mut times: Vec<(String, Vec<Option<(i64, i64)>>)> = Vec::new();
    for (how, updated, program) in run_by {
        if program.as_ref().is_some_and(|(pid, _)| !seen.insert(*pid)) {
            continue; // another connection of the same one
        }
        let since = if how > 0 { program.as_ref().and_then(|(pid, _)| opened(*pid)).zip(updated) } else { None };
        let app = program.and_then(|(_, app)| app);
        let name = app.as_ref().map(|a| a.other.clone().unwrap_or_else(|| a.name.to_string()));
        if let Some(name) = name.as_ref().filter(|_| how > 0) {
            match times.iter_mut().find(|(n, _)| n == name) {
                Some((_, all)) => all.push(since),
                None => times.push((name.clone(), vec![since])),
            }
        }
        let at = found.apps.iter().position(|a| a.name == name).unwrap_or_else(|| {
            found.apps.push(AppServers { name, ..AppServers::default() });
            found.apps.len() - 1
        });
        let kind = &mut found.apps[at];
        kind.open += 1;
        kind.older += usize::from(how == 2);
        kind.unsure += usize::from(how == 1);
        if how > 0 { kind.older_in.extend(app.and_then(|a| a.place)); }
    }
    // One that can't be told could be the oldest: then nothing is said.
    let late = times.into_iter().filter_map(|(app, all)| {
        let all = all.into_iter().collect::<Option<Vec<_>>>()?;
        let (opened, updated) = (all.iter().map(|t| t.0).min()?, all.iter().map(|t| t.1).max()?);
        (opened <= updated).then_some(Late { app, opened, updated })
    });
    ServersNow { late: late.collect(), servers: found }
}

/// When the program `file` was put where it is, in seconds since 1970: the change time
/// [`is_current`] goes by, which a package's build times don't reach. An app bundle unpacked
/// earlier and then moved into place keeps its files' times, so there the time the bundle
/// was added to its directory counts where it is later.
#[cfg(unix)]
fn placed_at(file: &Path) -> Option<i64> {
    use std::os::unix::fs::MetadataExt;
    let changed = std::fs::metadata(file).ok()?.ctime();
    #[cfg(target_os = "macos")]
    if let Some(added) = installation(file).filter(|p| p.extension().is_some_and(|e| e == "app")).and_then(|b| added_at(&b)) {
        return Some(changed.max(added));
    }
    Some(changed)
}

/// When macOS says something was added to the directory it is in (Finder's Date Added).
#[cfg(target_os = "macos")]
fn added_at(path: &Path) -> Option<i64> {
    use std::os::unix::ffi::OsStrExt;
    #[repr(C, packed(4))]
    struct Answer {
        length: u32,
        added: libc::timespec,
    }
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: all zeroes is a valid value of both. The path ends in a zero, the call is told
    // the answer's size, and what it wrote is read only where it says it wrote all of it.
    let mut asked: libc::attrlist = unsafe { std::mem::zeroed() };
    asked.bitmapcount = libc::ATTR_BIT_MAP_COUNT;
    asked.commonattr = libc::ATTR_CMN_ADDEDTIME;
    let mut answer: Answer = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<Answer>();
    let got = unsafe { libc::getattrlist(path.as_ptr(), (&raw mut asked).cast(), (&raw mut answer).cast(), size, 0) };
    let (length, added) = (answer.length, answer.added);
    (got == 0 && length as usize == size && added.tv_sec > 0).then_some(added.tv_sec)
}

/// When a program was started, in seconds since 1970, as the system keeps it: the same at
/// every look, where a time worked out from `ps`'s "how long ago" can differ by a second.
#[cfg(target_os = "macos")]
fn opened_at(pid: u32) -> Option<i64> {
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: all zeroes is a valid value of it, the call is told its size, and it is
    // read only where the whole of it was written.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let got = unsafe { libc::proc_pidinfo(pid as libc::c_int, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    (got == size && info.pbi_start_tvsec > 0).then_some(info.pbi_start_tvsec as i64)
}

#[cfg(target_os = "linux")]
fn opened_at(pid: u32) -> Option<i64> {
    // SAFETY: sysconf only answers.
    let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    started_in_proc(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?, &std::fs::read_to_string("/proc/stat").ok()?, ticks as i64)
}

/// A program's start from its `/proc/<pid>/stat` (field 22, in ticks since the computer was
/// started) and `/proc/stat` (`btime`, when that was). Its name, in brackets, can hold anything.
#[cfg(any(target_os = "linux", all(unix, test)))]
fn started_in_proc(stat: &str, system: &str, ticks: i64) -> Option<i64> {
    let after: i64 = stat.rsplit_once(')')?.1.split_whitespace().nth(19)?.parse().ok()?;
    let begun: i64 = system.lines().find_map(|l| l.strip_prefix("btime "))?.trim().parse().ok()?;
    (ticks > 0).then(|| begun + after / ticks)
}

#[cfg(all(unix, not(target_os = "linux"), not(target_os = "macos")))]
fn opened_at(_pid: u32) -> Option<i64> {
    None
}

/// The app that runs the program `pid`: which program that is, and its name as a person
/// knows it, where it is an app that can be named. Found among the programs that started it, one above the other: `up` gives a
/// program's parent and that parent's name or path, `place` the directory a program works
/// in. Only an app that is known for one is named: anything else (what runs a login, a
/// terminal, an interpreter, the system itself, which takes over what is left behind) has
/// no name here, since the name is given to be quit.
#[cfg(unix)]
pub(super) fn app_of(pid: u32, up: &dyn Fn(u32) -> Option<(u32, String)>, place: &dyn Fn(u32) -> Option<PathBuf>) -> Option<(u32, Option<AppFound>)> {
    // The outermost bundle a path is in: an app inside another's is opened with that one.
    fn bundle_of(name: &str) -> Option<&Path> {
        Path::new(name).ancestors().filter(|p| p.extension().is_some_and(|e| e == "app")).last()
    }
    const TERMINALS: [&str; 10] = ["Terminal", "iTerm", "iTerm2", "Ghostty", "Warp", "kitty", "Alacritty", "WezTerm", "Hyper", "Tabby"];
    let mut at = pid;
    for _ in 0..8 {
        let (parent, name) = up(at)?;
        if parent <= 1 {
            return None;
        }
        let bundle = bundle_of(&name).and_then(Path::file_stem).map(|b| b.to_string_lossy());
        // (Claude Code is in a bundle too, which it calls claude.app. One of its versions
        // is a file named for its number.)
        let base = Path::new(&name).file_name()?.to_string_lossy();
        let claude_code = base == "claude" || bundle.as_deref() == Some("claude") || name.contains("/claude/versions/");
        let named = |name: &'static str| Some(AppFound { name, other: None, place: None });
        let known = match (bundle.as_deref(), &*base) {
            // Many of these can be open at once, each in a directory of its own.
            _ if claude_code => Some(AppFound {
                name: "Claude Code",
                other: None,
                place: place(parent).and_then(|d| Some(d.file_name()?.to_string_lossy().into_owned())),
            }),
            (Some("Claude"), _) | (_, "claude-desktop") => named("Claude Desktop"),
            // An app one opens and leaves, and not the command of that name.
            (Some("Codex"), _) => named("Codex app"),
            // A bundle inside a framework is a runtime (Python.app), not an app one opens.
            (Some(app), _) if TERMINALS.contains(&app) || name.split(".app/").next().is_some_and(|before| before.contains(".framework/")) => return Some((parent, None)),
            (Some(app), _) => Some(AppFound { name: "", other: Some(app.to_string()), place: None }),
            (_, "codex") => named("Codex"),
            (_, "cursor") => named("Cursor"),
            (_, "windsurf") => named("Windsurf"),
            (_, "opencode") => named("OpenCode"),
            (_, "code") => named("Visual Studio Code"),
            _ => None,
        };
        if let Some(app) = known {
            // An app can start each server by a helper of its own: the app is the topmost
            // of its programs.
            let mut top = parent;
            let same = |its: &str| match (bundle_of(its), bundle_of(&name)) {
                (None, None) => Path::new(its).file_name() == Path::new(&name).file_name(),
                (its, ours) => its == ours,
            };
            while let Some((above, its)) = up(top).filter(|(above, its)| *above > 1 && !claude_code && same(its)) {
                (top, _) = (above, its);
            }
            return Some((top, Some(app)));
        }
        // What only passes a command on: a script, a package's own runner, or the helper
        // Claude Desktop starts each server by. (A login shell is written -zsh, and is a
        // person's.)
        let passes_on = ["sh", "bash", "zsh", "dash", "fish", "env", "geniuz", "npx", "uv", "uvx", "disclaimer"].contains(&&*base) || base.starts_with("npm ");
        if !passes_on {
            return Some((parent, None));
        }
        at = parent;
    }
    None
}

/// Every program running, by one `ps`. Asked for each server and each program above it, it
/// was run a hundred times over for twenty servers, and Status asks every few seconds.
#[cfg(unix)]
struct Everything {
    /// Read before `ps` runs, as in [`owner_and_start`].
    at: std::time::SystemTime,
    /// Each program's parent, its owner, how long it has run, and its name or path.
    programs: std::collections::HashMap<u32, (u32, u32, String, String)>,
}

#[cfg(unix)]
impl Everything {
    fn now() -> Result<Everything, String> {
        let at = std::time::SystemTime::now();
        let out = std::process::Command::new("ps")
            .args(["-A", "-ww", "-o", "pid=", "-o", "ppid=", "-o", "uid=", "-o", "etime=", "-o", "comm="])
            .output()
            .map_err(|e| format!("ps couldn't be run: {}", e))?;
        if !out.status.success() {
            return Err(format!("ps failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
        let read = |line: &str| {
            let mut rest = line;
            // A name can hold spaces, so it is whatever follows the other four.
            let mut next = || {
                let (word, after) = rest.trim_start().split_once(char::is_whitespace)?;
                rest = after;
                Some(word)
            };
            let (pid, parent, owner, ago) = (next()?, next()?, next()?, next()?);
            Some((pid.parse().ok()?, (parent.parse().ok()?, owner.parse().ok()?, ago.to_string(), rest.trim().to_string())))
        };
        Ok(Everything { at, programs: String::from_utf8_lossy(&out.stdout).lines().filter_map(read).collect() })
    }

    fn started(&self, pid: u32) -> Started {
        let Some((_, owner, ago, _)) = self.programs.get(&pid) else { return Started::Gone };
        // SAFETY: geteuid takes nothing and can't fail.
        if *owner != unsafe { libc::geteuid() } {
            return Started::AnotherPersons;
        }
        parse_etime(ago).and_then(|ago| self.at.checked_sub(ago)).map_or(Started::Unknown, Started::At)
    }

    /// A program's parent, and the name or path that one runs under.
    fn parent(&self, pid: u32) -> Option<(u32, String)> {
        let parent = self.programs.get(&pid)?.0;
        self.programs.get(&parent).filter(|p| !p.3.is_empty()).map(|p| (parent, p.3.clone()))
    }
}

/// A program's parent, and the name or path that one runs under, by `ps`.
#[cfg(all(unix, test))]
pub(super) fn parent_of(pid: u32) -> Option<(u32, String)> {
    let ps = |what: &str, pid: u32| {
        let out = std::process::Command::new("ps").args(["-o", what, "-p", &pid.to_string()]).output().ok()?;
        let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (!said.is_empty()).then_some(said)
    };
    let parent = ps("ppid=", pid)?.parse().ok()?;
    Some((parent, ps("comm=", parent)?))
}

#[cfg(target_os = "linux")]
pub(super) fn working_dir(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

#[cfg(target_os = "macos")]
pub(super) fn working_dir(pid: u32) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
    // SAFETY: all zeroes is a valid value of it, the call is told its size, and it is
    // read only where the whole of it was written.
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let got = unsafe { libc::proc_pidinfo(pid as libc::c_int, libc::PROC_PIDVNODEPATHINFO, 0, (&raw mut info).cast(), size) };
    if got != size {
        return None;
    }
    let path: Vec<u8> = info.pvi_cdir.vip_path.iter().flatten().map(|c| *c as u8).take_while(|c| *c != 0).collect();
    (!path.is_empty()).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(&path)))
}

#[cfg(all(unix, not(target_os = "linux"), not(target_os = "macos")))]
pub(super) fn working_dir(_pid: u32) -> Option<PathBuf> {
    None
}

/// Whether one program keeps a move from being made: the rule [`all_current`] applies.
#[cfg(unix)]
fn in_the_way(r: &Running, started: &dyn Fn(u32) -> Started, current: &dyn Fn(&Running, std::time::SystemTime) -> bool) -> bool {
    match started(r.pid) {
        // Another person's program has a data directory of its own, unless the two were
        // given one to share: then the hold is what protects the file.
        Started::Gone | Started::AnotherPersons => false,
        Started::Unknown => true,
        Started::At(when) => !current(r, when),
    }
}

/// [`others_are_current`], with the programs and the looks at each of them given.
#[cfg(unix)]
pub(super) fn all_current(
    programs: &[Running],
    started: &dyn Fn(u32) -> Started,
    current: &dyn Fn(&Running, std::time::SystemTime) -> bool,
) -> Result<(), String> {
    match programs.iter().find(|r| in_the_way(r, started, current)) {
        None => Ok(()),
        Some(r) => Err(format!(
            "another Geniuz is running that may be an older one, or keeps a folder open ({}, process {}).",
            r.program, r.pid
        )),
    }
}

#[cfg(not(unix))]
fn others_are_current() -> Result<(), String> {
    Err("the installer does it on Windows.".to_string())
}

#[cfg(unix)]
pub(super) enum Started {
    At(std::time::SystemTime),
    AnotherPersons,
    Gone,
    Unknown,
}

/// Who runs a program and when it started, by `ps`, to the second.
#[cfg(unix)]
fn owner_and_start(pid: u32) -> Started {
    // Read before `ps` runs: any wait after that would make the program look younger.
    let now = std::time::SystemTime::now();
    let Ok(out) = std::process::Command::new("ps").args(["-o", "uid=", "-o", "etime=", "-p", &pid.to_string()]).output() else {
        return Started::Unknown;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut parts = text.split_whitespace();
    let (Some(uid), Some(etime)) = (parts.next(), parts.next()) else { return Started::Gone };
    // SAFETY: geteuid takes nothing and can't fail.
    if uid.parse::<u32>().ok() != Some(unsafe { libc::geteuid() }) {
        return Started::AnotherPersons;
    }
    match parse_etime(etime).and_then(|ago| now.checked_sub(ago)) {
        Some(when) => Started::At(when),
        None => Started::Unknown,
    }
}

/// `ps -o etime=`: `[[dd-]hh:]mm:ss`.
#[cfg(unix)]
pub(super) fn parse_etime(text: &str) -> Option<std::time::Duration> {
    let (days, clock) = match text.split_once('-') {
        Some((d, rest)) => (d.parse::<u64>().ok()?, rest),
        None => (0, text),
    };
    let parts: Vec<u64> = clock.split(':').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let (h, m, s) = match parts[..] {
        [m, s] => (0, m, s),
        [h, m, s] => (h, m, s),
        _ => return None,
    };
    Some(std::time::Duration::from_secs(((days * 24 + h) * 60 + m) * 60 + s))
}

/// The file a running program was started from. On Linux one that has been replaced
/// since reads as "… (deleted)", which is no file, and so is not current.
#[cfg(target_os = "linux")]
fn program_of(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/exe")).ok()
}

#[cfg(target_os = "macos")]
fn program_of(pid: u32) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the buffer is as long as it is said to be, and only what is written is read.
    let n = unsafe { libc::proc_pidpath(pid as libc::c_int, buf.as_mut_ptr().cast(), buf.len() as u32) };
    (n > 0).then(|| {
        buf.truncate(n as usize);
        PathBuf::from(std::ffi::OsString::from_vec(buf))
    })
}

#[cfg(all(unix, not(target_os = "linux"), not(target_os = "macos")))]
fn program_of(_pid: u32) -> Option<PathBuf> {
    None
}

/// Where a program's installation is: the outermost app bundle it is in, or its directory.
#[cfg(unix)]
fn installation(exe: &Path) -> Option<PathBuf> {
    let bundle = exe.ancestors().filter(|p| p.extension().is_some_and(|e| e == "app")).last();
    bundle.or_else(|| exe.parent()).map(Path::to_path_buf)
}

/// Whether the program at `exe`, with command line `args`, started at `when`, is one of
/// this installation that holds no folder open between calls (see `others_are_current`).
#[cfg(unix)]
pub(super) fn is_current(own: &Path, exe: &Path, args: &str, when: std::time::SystemTime) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(exe) = std::fs::canonicalize(exe) else { return false };
    let name = exe.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    // The menu app is `Geniuz`, the command line `geniuz`: told apart by their case.
    let quiet = name == "Geniuz" || name == "geniuz-dashboard" || args.trim_end().ends_with(" mcp serve");
    if !quiet || installation(&exe) != installation(own) {
        return false;
    }
    // When the file was put there: its change time, which a copy can't carry along as it
    // can the time of its contents. A start is known to the second, so one within two
    // seconds of it is not taken for later. Not the app bundle's own change time, which
    // would also tell of a bundle unpacked earlier and moved here: macOS writes to a
    // bundle when it is first opened, seconds after the menu app's start (measured), and
    // the menu app would then never be current.
    let Ok(meta) = std::fs::metadata(&exe) else { return false };
    let placed = std::time::UNIX_EPOCH + std::time::Duration::new(meta.ctime().max(0) as u64, 0);
    when >= placed + std::time::Duration::from_secs(2)
}

/// The names Geniuz's programs run under: the command line (and the MCP server and
/// `watch` it runs), the window, and the menu app. Compared without case, so the menu
/// app's `Geniuz` is one. Linux shortens a process's name to 15 characters, and there
/// install.sh names the command line's program `geniuz.bin`, behind a small `geniuz`
/// launcher.
const PROGRAM_NAMES: [&str; 4] = ["geniuz", "geniuz.bin", "geniuz-dashboard", "geniuz-dashboar"];

/// Whether a program's file name is one of Geniuz's.
pub(super) fn is_geniuz_program(file_name: &str) -> bool {
    let name = file_name.strip_suffix(".exe").or_else(|| file_name.strip_suffix(".EXE")).unwrap_or(file_name);
    PROGRAM_NAMES.iter().any(|p| p.eq_ignore_ascii_case(name))
}

/// The other Geniuz programs running now, this one left out: by `ps` on Mac and Linux,
/// by `tasklist` on Windows. Whatever data directory each uses: that can't be read
/// from outside it.
pub fn other_geniuz_programs() -> Result<Vec<Running>, String> {
    // Only in a build made for testing, never in a release: the command-line tests run
    // the program several at a time, and on a computer where Geniuz itself may be
    // running. Each such test says, through this, that it has no other program to name.
    #[cfg(debug_assertions)]
    if std::env::var_os("GENIUZ_TEST_NO_OTHER_PROGRAMS").is_some_and(|v| v == "1") {
        return Ok(Vec::new());
    }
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

#[cfg(all(test, unix))]
mod times {
    use super::*;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    fn now() -> i64 {
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64
    }

    /// An app on an older server is given with when it was opened and when Geniuz was
    /// updated; the one opened first, where there are several; not at all where a time
    /// isn't known.
    #[test]
    fn a_late_app_has_the_two_times_that_explain_it() {
        let tmp = tempfile::tempdir().unwrap();
        let app = std::fs::canonicalize(tmp.path()).unwrap().join("Geniuz.app/Contents/Resources");
        std::fs::create_dir_all(&app).unwrap();
        let cli = app.join("geniuz");
        std::fs::write(&cli, "program").unwrap();
        let placed = placed_at(&cli).unwrap();
        assert!((now() - placed).abs() < 60);
        let serve = |pid| Running { pid, program: format!("{} mcp serve", cli.display()) };
        // 1 and 2 are two of Cursor's, 3 is Claude Desktop's, 4 one of its started since.
        let started = |pid: u32| Started::At(SystemTime::now() + Duration::from_secs(60) - Duration::from_secs(if pid == 4 { 0 } else { 600 }));
        let named = |pid: u32| {
            let (top, name) = if pid < 3 { (90 + pid, "Cursor") } else { (99, "Claude Desktop") };
            Some((top, Some(AppFound { name, other: None, place: None })))
        };
        let look = |programs: &[Running], opened: &dyn Fn(u32) -> Option<i64>| look_at_servers(&cli, None, programs, &started, &|_| None, &named, opened).late;
        let known = |pid: u32| Some(placed - i64::from(pid));
        assert_eq!(
            look(&[serve(1), serve(2), serve(3), serve(4)], &known),
            [Late { app: "Cursor".into(), opened: placed - 92, updated: placed }, Late { app: "Claude Desktop".into(), opened: placed - 99, updated: placed }]
        );
        assert_eq!(look(&[serve(4)], &known), [], "not late");
        assert_eq!(look(&[serve(1), serve(2)], &|pid| known(pid).filter(|_| pid == 91)), [], "the other could be the older");
        assert_eq!(look(&[serve(1)], &|_| Some(placed + 5)), [], "opened after the update: the two can't both be right");
    }

    /// On Linux the command and the window are installed each by itself: what a server is
    /// older than is its own file, not the window's.
    #[test]
    fn a_late_server_is_older_than_its_own_file() {
        let tmp = tempfile::tempdir().unwrap();
        let home = std::fs::canonicalize(tmp.path()).unwrap();
        let (window, bin) = (home.join("usr/geniuz-dashboard"), home.join("bin"));
        std::fs::create_dir_all(window.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(&window, "program").unwrap();
        std::thread::sleep(Duration::from_millis(2100));
        let command = bin.join("geniuz.bin");
        std::fs::write(&command, "program").unwrap();
        let (windows, own) = (placed_at(&window).unwrap(), placed_at(&command).unwrap());
        assert!(own >= windows + 2);
        let there = [Running { pid: 1, program: format!("{} mcp serve", command.display()) }];
        let named = |_: u32| Some((90, Some(AppFound { name: "Cursor", other: None, place: None })));
        let long_ago = |_: u32| Started::At(SystemTime::now() - Duration::from_secs(600));
        let look = |started: &dyn Fn(u32) -> Started| look_at_servers(&window, Some(&bin), &there, started, &|_| None, &named, &|_| Some(windows - 60)).late;
        assert_eq!(look(&long_ago), [Late { app: "Cursor".into(), opened: windows - 60, updated: own }]);
        assert_eq!(look(&|_| Started::AnotherPersons), [], "another person's app is not this person's to open again");
    }

    /// In a look at every program, another person's are told from one's own.
    #[test]
    fn another_persons_program_is_told_by_its_owner() {
        // SAFETY: geteuid takes nothing and can't fail.
        let me = unsafe { libc::geteuid() };
        let at = SystemTime::now();
        let one = |owner| (1, owner, "10:00".to_string(), "/usr/bin/geniuz".to_string());
        let there = Everything { at, programs: [(5, one(me)), (6, one(me + 1)), (7, (1, me, "?".into(), String::new()))].into() };
        assert!(matches!(there.started(5), Started::At(when) if when == at - Duration::from_secs(600)));
        assert!(matches!(there.started(6), Started::AnotherPersons));
        assert!(matches!(there.started(7), Started::Unknown));
        assert!(matches!(there.started(8), Started::Gone));
    }

    /// An app unpacked earlier and then moved into place was put there when it was moved.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_app_moved_into_place_was_put_there_then() {
        let tmp = tempfile::tempdir().unwrap();
        let (from, to) = (tmp.path().join("from"), tmp.path().join("to"));
        std::fs::create_dir_all(from.join("Geniuz.app")).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(from.join("Geniuz.app/geniuz"), "program").unwrap();
        let unpacked = placed_at(&from.join("Geniuz.app/geniuz")).unwrap();
        std::thread::sleep(Duration::from_millis(2100));
        std::fs::rename(from.join("Geniuz.app"), to.join("Geniuz.app")).unwrap();
        assert!(placed_at(&to.join("Geniuz.app/geniuz")).unwrap() >= unpacked + 2);
    }

    /// One look at everything says of each program what a look at that one says.
    #[test]
    fn one_look_at_every_program_says_what_a_look_at_each_does() {
        let mut child = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        let there = Everything::now().unwrap();
        for pid in [child.id(), std::process::id()] {
            assert_eq!(there.parent(pid), parent_of(pid), "{pid}");
            let (Started::At(one), Started::At(other)) = (there.started(pid), owner_and_start(pid)) else { panic!("{pid} is this person's, and running") };
            let apart = one.duration_since(other).or_else(|_| other.duration_since(one)).unwrap();
            assert!(apart < Duration::from_secs(10), "{apart:?}");
        }
        assert_eq!(there.parent(child.id()).unwrap().0, std::process::id());
        assert!(matches!(there.started(1), Started::AnotherPersons | Started::At(_)));
        assert!(matches!(there.started(u32::MAX - 1), Started::Gone));
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn a_programs_start_is_read_as_the_system_keeps_it() {
        // The name can hold spaces and brackets.
        let stat = "4242 (a (odd) name) S 1 4242 4242 0 -1 4194560 1 2 3 4 5 6 7 8 20 0 9 0 360150 123 456";
        assert_eq!(started_in_proc(stat, "cpu 1 2 3\nbtime 1798000000\nprocesses 9\n", 100), Some(1798003601));
        assert_eq!(started_in_proc("4242 (x) S 1", "btime 1798000000\n", 100), None);
        assert_eq!(started_in_proc(stat, "cpu 1\n", 100), None);
        let mut child = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        let opened = opened_at(child.id());
        let _ = child.kill();
        let _ = child.wait();
        if cfg!(any(target_os = "macos", target_os = "linux")) {
            assert!((now() - opened.unwrap()).abs() < 10, "{opened:?}");
        }
        assert_eq!(opened_at(u32::MAX - 1), None);
    }
}
