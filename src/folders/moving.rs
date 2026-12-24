//! Moving a folder or backing it up: writers held off, the copy verified, the original
//! retired, never deleted. Interrupted moves are finished on the next scan.

use super::*;

impl Registry {
    /// Move a folder to another directory, keeping every UUID. Writers are held
    /// off for the whole move, and on another drive the new copy is verified
    /// before the original is retired. Across drives the original is moved to
    /// `archive/` beside itself and is returned, for the person to delete once
    /// they are satisfied; Geniuz never deletes it.
    pub fn relocate(&self, query: &str, dest: &Path) -> Result<Relocated, String> {
        self.with_registry_lock(|| self.relocate_unlocked(query, dest))
    }

    pub(super) fn relocate_unlocked(&self, query: &str, dest: &Path) -> Result<Relocated, String> {
        let folder = self.find_now(query)?;
        let dir = folder
            .db_path
            .parent()
            .ok_or_else(|| "That folder has no parent directory.".to_string())?
            .to_path_buf();
        if canonical(&dir) == canonical(&self.home) {
            return Err("Your first folder stays where it is, because other folders live beside it.".into());
        }
        refuse_symlink(&dir)?;
        std::fs::create_dir_all(dest)
            .map_err(|e| format!("Couldn't create {}: {}", dest.display(), e))?;
        let dest = canonical(dest);
        if dir.parent().map(canonical).as_deref() == Some(dest.as_path()) {
            return Err(format!("\"{}\" is already in {}.", folder.name, dest.display()));
        }
        let known = dest == canonical(&self.home) || self.added().iter().any(|d| canonical(d) == dest);
        if !known && !candidates(&dest).is_empty() {
            return Err(format!(
                "{} already holds memory stores. Add it first with `geniuz folder add`.",
                dest.display()
            ));
        }
        let target = dest.join(&folder.uuid);
        if target.exists() {
            return Err(format!("{} already exists.", target.display()));
        }

        // Put the destination on the list first. If that fails, nothing has moved.
        // If a later step fails before anything reached the destination, it comes off
        // the list again when this move put it there: left on, empty, it reads as out of
        // reach. A copy left there keeps it on, so the next scan finds and sets it aside.
        let was_added_directly = self.added().iter().any(|d| canonical(d) == canonical(&dir));
        self.remember_added_unlocked(&dest)?;
        let staging = dest.join(format!("{}{}", MOVING_PREFIX, folder.uuid));
        let unlist = |e: String| {
            if !known && !staging.exists() && !target.exists() {
                let _ = self.remove_unlocked(&dest);
            }
            e
        };

        let lock = quiesce(&folder.db_path).map_err(unlist)?;
        let left_behind = match std::fs::rename(&dir, &target) {
            Ok(()) => {
                drop(lock);
                None
            }
            Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {
                Some(copy_then_retire(&dir, &dest, &folder, lock).map_err(unlist)?)
            }
            Err(_) => {
                // Windows won't rename a directory holding an open file. Nothing
                // has been lost, because the -wal file moves with the directory.
                drop(lock);
                std::fs::rename(&dir, &target)
                    .map_err(|e| unlist(format!("Couldn't move {}: {}{}", dir.display(), e, held_open_hint(&e, false))))?;
                None
            }
        };

        if was_added_directly {
            let _ = self.remove_unlocked(&dir);
        }
        // The directory it moved out of stays on the list only while it still
        // holds a folder, in use or archived. Otherwise the list keeps an empty
        // entry, which reads as "unavailable" the day someone deletes that directory.
        if let Some(old_parent) = dir.parent() {
            let listed = self.added().iter().any(|d| canonical(d) == canonical(old_parent));
            if listed && candidates(old_parent).is_empty() && super::archive::archived_in(old_parent, None).is_empty() {
                let _ = self.remove_unlocked(old_parent);
            }
        }
        Ok(Relocated { folder: self.find_now(&folder.uuid)?, left_behind })
    }
}

/// "Access is denied" on Windows, when a folder's directory is renamed, most
/// often means some other program has a file in it open: Windows won't rename a
/// directory in use. `finishes_later` is for the step after the move is recorded,
/// where running the move again is not the remedy.
fn held_open_hint(e: &std::io::Error, finishes_later: bool) -> &'static str {
    if !(cfg!(windows) && e.kind() == std::io::ErrorKind::PermissionDenied) {
        ""
    } else if finishes_later {
        "\n  Most often this means another program has the folder open. Close the Geniuz window and any AI app connected to Geniuz; the move finishes the next time Geniuz runs after that."
    } else {
        "\n  Most often this means another program has the folder open. Close the Geniuz window and any AI app connected to Geniuz, then run the move again. If it still fails, check that you can write to both places."
    }
}

/// Write a complete backup of a live database to a new file: flush the `-wal`
/// file and hold off writers first, since a plain copy can miss what is in it.
/// The backup is a file to keep, not a folder to use: it carries the same UUIDs,
/// so `add` refuses it while the original is present.
///
/// Never over a file that is already there: a backup that replaced an older backup
/// by accident is worse than an error, and a copy onto a folder's own memory.db,
/// or another folder's, would empty or replace that folder.
pub fn backup_to(db: &Path, target: &Path) -> Result<u64, String> {
    // Take the name first, in one step that fails if anything is there: looking and
    // then copying would let a file that appeared in between be written over.
    match std::fs::OpenOptions::new().write(true).create_new(true).open(target) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(format!(
                "{} already exists, and an export never overwrites a file. Choose another name.",
                target.display()
            ))
        }
        Err(e) => return Err(format!("Couldn't write {}: {}", target.display(), e)),
    }
    // Copy beside it, and put the whole file in place only when it is complete, so a
    // copy that fails leaves nothing behind to block the next try.
    let partial = target.with_file_name(format!(
        ".{}.partial-{}",
        target.file_name().and_then(|n| n.to_str()).unwrap_or("export"),
        std::process::id()
    ));
    let done = copy_into_new(db, &partial).and_then(|bytes| {
        std::fs::rename(&partial, target).map(|_| bytes).map_err(|e| {
            let _ = std::fs::remove_file(&partial);
            format!("Couldn't finish {}: {}", target.display(), e)
        })
    });
    if done.is_err() {
        let _ = std::fs::remove_file(target);
    }
    done
}

/// Copy a database, with writers held off, into a file made new at `partial`, and
/// remove that file again if the copy fails. Made new, not opened: whatever is
/// already at that name, such as a link put there by another account, is neither
/// written through nor removed.
fn copy_into_new(db: &Path, partial: &Path) -> Result<u64, String> {
    let mut out = match made_new_and_private(partial) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(format!(
                "{} is already there. An export writes its copy under that name first, and never through a file that is already there.",
                partial.display()
            ))
        }
        Err(e) => return Err(format!("Couldn't write {}: {}", partial.display(), e)),
    };
    let copied = copy_held(db, &mut out);
    drop(out);
    if copied.is_err() {
        let _ = std::fs::remove_file(partial);
    }
    copied
}

fn copy_held(db: &Path, out: &mut std::fs::File) -> Result<u64, String> {
    let lock = quiesce(db)?;
    let failed = |e: std::io::Error| format!("Copy failed: {}", e);
    // As a plain copy does: the backup is as private as the folder.
    out.set_permissions(std::fs::metadata(db).map_err(failed)?.permissions()).map_err(failed)?;
    let bytes = copy_through(&lock, out).map_err(|e| format!("Copy failed: {}", e))?;
    out.sync_all().map_err(failed)?;
    drop(lock);
    Ok(bytes)
}

/// Copy a folder's file into `out`, byte for byte, reading it through the handle SQLite
/// itself has on it. `holding` is a connection to that file which holds writers off
/// with nothing in the log (see `quiesce`), so the file is the whole folder.
///
/// The file is never opened here. On Mac and Linux, closing a file gives up every lock
/// the program holds on it, SQLite's among them (see `remembered`): `holding` would
/// lose its own, before the step it holds the folder for, and so would any other
/// thread of this program that has the folder open. With the lock gone, another
/// program on an older SQLite that closes the folder removes the log, and what
/// `holding` commits after that is never seen (measured with SQLite 3.46: a move
/// closed its original off and the other program went on writing into it). Reading
/// through SQLite's own handle opens nothing and closes nothing.
fn copy_through(holding: &Connection, out: &mut std::fs::File) -> Result<u64, String> {
    use rusqlite::ffi;
    use std::io::Write;
    let refused = |what: &str, code: std::ffi::c_int| format!("SQLite couldn't {} the folder's file (code {})", what, code);
    // SAFETY: `holding` stays open, and nothing else uses it, for as long as this runs.
    // The handle SQLite gives for "main" lives as long as the connection does, and the
    // two methods called on it are the ones SQLite calls itself to measure and to read
    // the file; each is given a buffer at least as long as it is told.
    unsafe {
        let mut file: *mut ffi::sqlite3_file = std::ptr::null_mut();
        let code = ffi::sqlite3_file_control(
            holding.handle(),
            b"main\0".as_ptr().cast(),
            ffi::SQLITE_FCNTL_FILE_POINTER,
            (&mut file as *mut *mut ffi::sqlite3_file).cast(),
        );
        if code != ffi::SQLITE_OK {
            return Err(refused("give its handle on", code));
        }
        if file.is_null() || (*file).pMethods.is_null() {
            return Err("SQLite has no handle on the folder's file".into());
        }
        let methods = &*(*file).pMethods;
        let (Some(size_of), Some(read)) = (methods.xFileSize, methods.xRead) else {
            return Err("SQLite's handle on the folder's file can't be read".into());
        };
        let mut size: ffi::sqlite3_int64 = 0;
        let code = size_of(file, &mut size);
        if code != ffi::SQLITE_OK {
            return Err(refused("measure", code));
        }
        let mut buf = vec![0u8; 1 << 20];
        let mut at: ffi::sqlite3_int64 = 0;
        while at < size {
            let want = std::cmp::min(buf.len() as ffi::sqlite3_int64, size - at) as usize;
            // The length was asked a moment ago and writers are held off, so anything
            // but a whole read is an error, a short one included.
            let code = read(file, buf.as_mut_ptr().cast(), want as std::ffi::c_int, at);
            if code != ffi::SQLITE_OK {
                return Err(refused("read", code));
            }
            out.write_all(&buf[..want]).map_err(|e| e.to_string())?;
            at += want as ffi::sqlite3_int64;
        }
        Ok(size as u64)
    }
}

/// A folder's file copied into a file made new at `to`, as private as the original and
/// forced to disk. Read through `holding`, never opened: see [`copy_through`].
fn copy_folder_file(holding: &Connection, db: &Path, to: &Path) -> Result<(), String> {
    let io = |e: std::io::Error| e.to_string();
    let mut out = made_new_and_private(to).map_err(io)?;
    out.set_permissions(std::fs::metadata(db).map_err(io)?.permissions()).map_err(io)?;
    copy_through(holding, &mut out)?;
    out.sync_all().map_err(io)
}

/// A file made new for a copy of a folder, and private from its first moment. Made
/// with the usual permissions and closed down afterwards, it could be opened in
/// between by another account, which would then read whatever is written to it later:
/// permissions are looked at when a file is opened, not when it is read. The caller
/// gives it the folder's own permissions before anything is written.
pub(super) fn made_new_and_private(path: &Path) -> std::io::Result<std::fs::File> {
    let mut open = std::fs::OpenOptions::new();
    open.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
    open.open(path)
}

/// Whether two names lead to one file.
#[cfg(unix)]
fn leads_to_the_same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

/// Whether `path` leads, by any name, to the file of the folder at `db` or to the index
/// beside it. A program that has that folder open must not open such a path and close
/// it again: on Mac and Linux that gives up SQLite's locks on the folder (see
/// `remembered`). Always false on Windows, where a lock belongs to the handle.
pub fn is_a_folders_own_file(path: &Path, db: &Path) -> bool {
    #[cfg(unix)]
    {
        let mut index = db.as_os_str().to_owned();
        index.push("-shm");
        leads_to_the_same_file(path, db) || leads_to_the_same_file(path, Path::new(&index))
    }
    #[cfg(not(unix))]
    {
        let _ = (path, db);
        false
    }
}

/// Whether a file may be another name for one that SQLite has open: a symbolic link,
/// or a file with more than one name. A move copies the other files in a folder's
/// directory by opening them, and such a file could be the folder's own, the index
/// beside it, or another folder's: opened and closed, it would give up SQLite's locks
/// there (see `copy_through`). One that can't be looked at counts. Asked on Mac and
/// Linux; a lock on Windows belongs to the handle.
#[cfg(unix)]
fn may_be_another_name(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(path).map(|m| m.file_type().is_symlink() || m.nlink() > 1).unwrap_or(true)
}
#[cfg(not(unix))]
fn may_be_another_name(_: &Path) -> bool {
    false
}

/// Whether this is the name of one of the two files SQLite keeps beside the folder's
/// own: they are part of the database, which is copied through its connection. Any
/// other name that ends the same way is a file of the person's, and moves with the rest.
fn beside_the_database(name: &str) -> bool {
    name.strip_prefix(DB_FILE).is_some_and(|rest| rest == "-wal" || rest == "-shm")
}

/// The words in one of a move's own small files, in a directory others may write in.
/// Not read when it may be another name for a file SQLite has open (see
/// `may_be_another_name`): that is as if it couldn't be read.
pub(super) fn read_marker(path: &Path) -> Option<String> {
    if std::fs::symlink_metadata(path).is_ok() && may_be_another_name(path) {
        return None;
    }
    let mut open = std::fs::OpenOptions::new();
    open.read(true);
    // Nor through a link put there after that look, nor waiting on a pipe, which
    // would be read for ever: it is opened without waiting, and only a file is read.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut open, libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let mut file = open.open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut words = String::new();
    std::io::Read::read_to_string(&mut file, &mut words).ok()?;
    Some(words)
}

/// What a move says when it finds such a file.
fn another_name_refusal(dir: &Path, name: &str) -> String {
    format!(
        "{} holds {}, which is a link or has another name somewhere, so the folder wasn't moved. Geniuz copies the other files in a folder by opening them, and doesn't open one that may be the folder's own file under another name. Take it out of the folder, then move the folder.",
        dir.display(),
        name
    )
}

/// Flush the `-wal` file into the database and hold off writers. The returned
/// connection keeps them off until it is dropped.
pub(super) fn quiesce(db: &Path) -> Result<Connection, String> {
    let wal = PathBuf::from(format!("{}-wal", db.display()));
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        let conn = open_read_write(db)?;
        // A file this account can't write opens read-only, without a word, and every
        // attempt below would then fail as if something else were using it.
        if conn.is_readonly(rusqlite::MAIN_DB).unwrap_or(false) {
            return Err(format!(
                "Geniuz can't write to {} (its permissions, or a read-only disk). It writes there briefly first, to hold off other programs while it copies or moves the folder.",
                db.display()
            ));
        }
        conn.busy_timeout(std::time::Duration::from_secs(2))
            .map_err(|e| format!("Couldn't open {}: {}", db.display(), e))?;
        let busy: i64 = conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))
            .unwrap_or(1);
        if busy != 0 || conn.execute_batch("BEGIN IMMEDIATE").is_err() {
            continue;
        }
        // A writer may have slipped in between the flush and the lock.
        if std::fs::metadata(&wal).map(|m| m.len() == 0).unwrap_or(true) {
            return Ok(conn);
        }
    }
    Err("Something is using this folder right now. Close it there and try again.".into())
}

/// Whether a store has been fenced off because it moved to another drive.
pub(super) fn fenced(conn: &Connection) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'trigger' AND name = ?1",
        [format!("{}_memories_insert", FENCE_TRIGGER)],
        |_| Ok(()),
    )
    .is_ok()
}

/// Triggers that refuse every change to a store's contents, in the file itself.
/// Only tables the file has: one last opened by an older Geniuz has no image
/// tables yet, and a trigger on a missing table would stop the whole move.
///
/// Fails if the file can't be asked which tables it has: guessing "none" would
/// close off only part of it, and the retired original could still take writes.
pub(super) fn fence_sql(conn: &Connection) -> Result<String, String> {
    let mut sql = String::new();
    for table in ["memories", "memory_embeddings", "memory_gist_embeddings", "embedding_meta", "_meta", "images", "memory_images"] {
        let exists: i64 = conn
            .query_row("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1", [table], |r| r.get(0))
            .map_err(|e| format!("Couldn't read the folder's tables: {}", e))?;
        if exists == 0 {
            continue;
        }
        for op in ["insert", "update", "delete"] {
            sql.push_str(&format!(
                "CREATE TRIGGER {f}_{t}_{o} BEFORE {o} ON {t} BEGIN SELECT RAISE(ABORT, 'This folder has moved to another drive'); END;\n",
                f = FENCE_TRIGGER,
                t = table,
                o = op
            ));
        }
    }
    Ok(sql)
}

/// Move across drives. Every step can be interrupted without losing a memory or
/// leaving two live copies:
///
///  1. Make sure the original has somewhere to retire to.
///  2. Copy into a hidden directory, force it to disk, and verify it.
///  3. In the transaction already holding writers off, fence the original with
///     triggers. From here it refuses every change, durably, including from a
///     connection opened before the move or a writer waiting on the lock.
///     In that same transaction the original is told which copy it is being closed
///     for: the move's token, also written in the copy before step 2. An earlier
///     move's leftover copy carries another token, or none.
///  4. Record in the copy that it is final.
///  5. Retire the original, then put the copy in place.
///
/// If this stops partway, `finish_interrupted_moves` completes it or undoes it.
/// It leaves this alone while `MOVE_OWNER` is locked, which it is until this returns.
pub(super) fn copy_then_retire(dir: &Path, dest: &Path, folder: &Folder, lock: Connection) -> Result<PathBuf, String> {
    let expected: i64 = lock
        .query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0))
        .map_err(|e| format!("Couldn't read {}: {}", dir.display(), e))?;

    let parent = dir.parent().ok_or_else(|| "That folder has no parent directory.".to_string())?;
    let archive = parent.join(ARCHIVE_DIR);
    std::fs::create_dir_all(&archive)
        .map_err(|e| format!("Couldn't create {}: {}", archive.display(), e))?;

    // Three file names in the copy are Geniuz's own while a move is under way, and are
    // removed when it is done. A file of the person's with one of those names would be
    // written over and then removed, so the move is refused before anything is touched.
    for reserved in [MOVE_OWNER, MOVE_COMMITTED, MOVE_TOKEN] {
        if std::fs::symlink_metadata(dir.join(reserved)).is_ok() {
            return Err(format!(
                "{} holds a file called {}, a name Geniuz uses while moving a folder. Rename that file, then move the folder. Nothing was moved.",
                dir.display(),
                reserved
            ));
        }
    }
    // A folder is files only. Anything else is found before a copy is started, so the
    // refusal leaves nothing on the other drive.
    let entries = std::fs::read_dir(dir).map_err(|e| format!("Couldn't read {}: {}", dir.display(), e))?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !beside_the_database(&name) && !entry.path().is_file() {
            return Err(format!("{} holds something other than files, so it wasn't moved.", dir.display()));
        }
        // The other files are copied by opening them: see `may_be_another_name`.
        if !(name == DB_FILE || beside_the_database(&name)) && may_be_another_name(&entry.path()) {
            return Err(another_name_refusal(dir, &name));
        }
    }

    let staging = dest.join(format!("{}{}", MOVING_PREFIX, folder.uuid));
    // Made new, in one step that fails if anything is there. Looking first and making
    // it afterwards would let another account make it in between and own the names in
    // it, and the first file written there would be written through whatever they put
    // under its name.
    match std::fs::create_dir(&staging) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(format!("An earlier move left {} behind. Check it, then move it aside.", staging.display()))
        }
        Err(e) => return Err(format!("Couldn't create {}: {}", staging.display(), e)),
    }
    // Until the original is closed, a failure leaves it as it was, and a copy, whole or
    // part, on the other drive: said, since the next scan sets it aside without a word.
    let left = |e: String| {
        format!(
            "{} The original is untouched. What was copied is at {}; the next time Geniuz runs, it is set aside in {}, and never deleted.",
            e,
            staging.display(),
            dest.join(ARCHIVE_DIR).display()
        )
    };
    let owner = std::fs::File::create(staging.join(MOVE_OWNER))
        .map_err(|e| left(format!("Couldn't write in {}: {}.", staging.display(), e)))?;
    owner
        .lock()
        .map_err(|e| left(format!("Couldn't lock {}: {}.", staging.display(), e)))?;
    // This move's name, in the copy now and in the original when it is closed (step 3).
    let token = uuid::Uuid::new_v4().simple().to_string();
    // Written and forced to disk through one handle opened for writing: Windows
    // refuses to flush a file opened only to read (see the copy loop below).
    std::fs::File::create(staging.join(MOVE_TOKEN))
        .and_then(|mut f| {
            std::io::Write::write_all(&mut f, token.as_bytes())?;
            f.sync_all()
        })
        .map_err(|e| left(format!("Couldn't write in {}: {}.", staging.display(), e)))?;
    let entries = std::fs::read_dir(dir).map_err(|e| left(format!("Couldn't read {}: {}.", dir.display(), e)))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if beside_the_database(&name) {
            continue;
        }
        if !path.is_file() {
            return Err(left(format!("{} holds something other than files, so it wasn't moved.", dir.display())));
        }
        let copied = staging.join(entry.file_name());
        if name == DB_FILE {
            // The folder's own file is read through the connection that holds it, and
            // never opened: see `copy_through`.
            copy_folder_file(&lock, &path, &copied).map_err(|e| left(format!("Couldn't copy {}: {}.", path.display(), e)))?;
            continue;
        }
        // Looked at again here, a moment before it is opened: the directory can be one
        // that others write in, and the first look was before the copy began.
        if may_be_another_name(&path) {
            return Err(left(another_name_refusal(dir, &name)));
        }
        std::fs::copy(&path, &copied).map_err(|e| left(format!("Couldn't copy {}: {}.", path.display(), e)))?;
        // Windows refuses to flush a file opened only to read ("Access is denied"),
        // which stopped every move across drives there, so there it is opened for
        // writing. Elsewhere it is opened to read, as before: a read-only file in
        // the folder, which the copy keeps read-only, must not stop the move.
        let opened = if cfg!(windows) {
            std::fs::OpenOptions::new().write(true).open(&copied)
        } else {
            std::fs::File::open(&copied)
        };
        opened
            .and_then(|f| f.sync_all())
            .map_err(|e| left(format!("Couldn't save {}: {}.", copied.display(), e)))?;
    }

    verify_copy(&staging.join(DB_FILE), folder, expected).map_err(left)?;

    let fence = fence_sql(&lock).map_err(|e| left(format!("Couldn't close off the original: {}. The folder wasn't moved.", e)))?;
    // The token is letters and digits Geniuz made a moment ago, and goes in before the
    // triggers that close `_meta` with everything else.
    let named = format!("INSERT OR REPLACE INTO _meta (key, value) VALUES ('{}', '{}');\n", KEY_MOVING_TO, token);
    lock.execute_batch(&format!("{}{}COMMIT;", named, fence))
        .map_err(|e| left(format!("Couldn't close off the original: {}. The folder wasn't moved.", e)))?;
    drop(lock);
    let committed = staging.join(MOVE_COMMITTED);
    std::fs::File::create(&committed)
        .and_then(|f| f.sync_all())
        .map_err(|e| format!("Couldn't record the move in {}: {}. Geniuz will finish it next time it runs.", staging.display(), e))?;

    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    let retired = archive.join(format!("{}{}{}", folder.uuid, MOVED_MARK, stamp));
    std::fs::rename(dir, &retired)
        .map_err(|e| format!("Couldn't retire {}: {}. Geniuz will finish this next time it runs.{}", dir.display(), e, held_open_hint(&e, true)))?;
    drop(owner);
    publish(&staging, &dest.join(&folder.uuid))
        .map_err(|e| format!("{} Geniuz will finish this next time it runs.", e))?;
    Ok(retired)
}

/// Put a finished copy in place, without the two files that tracked the move.
pub(super) fn publish(staging: &Path, target: &Path) -> Result<(), String> {
    std::fs::rename(staging, target)
        .map_err(|e| format!("Couldn't finish the move to {}: {}.", target.display(), e))?;
    for name in [MOVE_OWNER, MOVE_COMMITTED, MOVE_TOKEN] {
        let _ = std::fs::remove_file(target.join(name));
    }
    Ok(())
}

/// Finish or undo a move across drives that was interrupted. Returns whether
/// anything changed. A move still running is left alone. A copy whose original
/// still accepts writes may be out of date, so it is set aside. A copy can only
/// be published with proof that it is final: its original is fenced, or the copy
/// records that it was. If neither can be seen, it waits, because a sound file
/// isn't proof: the original may hold newer memories on a drive that's unplugged.
/// A move that is final but can't be finished yet goes in `stuck`, with the reason:
/// until it is, the folder is in no list of its own.
pub(super) fn finish_interrupted_moves(
    root: &Path, live: &[Folder], paused: &[Folder], pending: &mut Vec<PathBuf>, stuck: &mut Vec<(PathBuf, String)>,
) -> bool {
    let Ok(entries) = std::fs::read_dir(root) else { return false };
    let mut changed = false;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(uuid) = name.strip_prefix(MOVING_PREFIX) else { continue };
        let staging = entry.path();
        // A stopped move is a directory Geniuz made, not a link to one.
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }

        // A lock that can be taken means the process moving this has stopped.
        //
        // This marker is opened and closed on every listing, the window's every 15
        // seconds among them, in a directory others may write in. One that is a
        // symbolic link, or has another name somewhere, may be a folder's own file:
        // opened and closed, it would give up SQLite's locks on that folder (see
        // `may_be_another_name`). A move makes its marker a plain file of one name, so
        // one that is anything else is passed over, and what is beside it waits.
        let marker = staging.join(MOVE_OWNER);
        if std::fs::symlink_metadata(&marker).is_ok() && may_be_another_name(&marker) {
            continue;
        }
        let mut open = std::fs::OpenOptions::new();
        open.create(true).truncate(false).write(true);
        // Nor through a link put there after that look, nor waiting on a pipe. A pipe
        // is neither a link nor a second name, and one opened for writing with nobody
        // reading it is waited on for ever: this listing would never come back, nor
        // any after it in the same program. Opened without waiting, it is refused.
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::custom_flags(&mut open, libc::O_NOFOLLOW | libc::O_NONBLOCK);
        let Ok(owner) = open.open(&marker) else { continue };
        // And only a file is a marker, whatever was opened.
        if !owner.metadata().is_ok_and(|m| m.is_file()) {
            continue;
        }
        if owner.try_lock().is_err() {
            continue;
        }

        let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
        if live.iter().any(|f| f.uuid.eq_ignore_ascii_case(uuid)) {
            let archive = root.join(ARCHIVE_DIR);
            let _ = std::fs::create_dir_all(&archive);
            let aside = archive.join(format!("{}{}{}", uuid, ABANDONED_MARK, stamp));
            // Windows refuses to rename a directory while any file in it is open, and the
            // lock just taken is a file in this one: held, the rename failed on every
            // scan and nothing said so (found by SSH on orbit, 18 Nov 2026). So there,
            // and only there, it is let go first. Everywhere else it is held through the
            // rename, as it always was, so no other scan can pick this copy up in between.
            // What another scan could do with it in that moment on Windows is bounded
            // below: a copy that lacks any memory its original holds is never published.
            #[cfg(windows)]
            drop(owner);
            changed |= std::fs::rename(&staging, aside).is_ok();
            continue;
        }
        let original = paused.iter().find(|f| f.uuid.eq_ignore_ascii_case(uuid));
        let committed = staging.join(MOVE_COMMITTED).exists();
        if original.is_none() && !committed {
            pending.push(staging);
            continue;
        }
        // A closed original was taken as proof that this copy is final. It is proof
        // only if it was closed for this copy: a later move of the same folder, to
        // somewhere else, closes the original too, and a copy an earlier move left
        // here would then be put in place without the memories kept since. Without
        // the record that this copy is final, it must hold every memory its original
        // holds, or it waits. (Raised by cubic on #68; the gap was older than that change.)
        if let (false, Some(original)) = (committed, original) {
            // Which copy the original was closed for, when it says. A copy with another
            // name, or with none when the original names one, is not that copy, whatever
            // it holds: it may be behind in the folder's name, description or face.
            // (Lemonade's read of this change. An original closed by a Geniuz before
            // 5.1.7 names no copy, and the memories alone decide, below.)
            // Only a read that succeeds and finds no name means "closed before 5.1.7".
            // A read that fails is not that: it waits.
            let closed_for = open_read_only(&original.db_path).and_then(|c| {
                c.query_row("SELECT value FROM _meta WHERE key = ?1", [KEY_MOVING_TO], |r| r.get::<_, Option<String>>(0))
                    .optional()
                    .map(Option::flatten)
                    .map_err(|e| e.to_string())
            });
            let Ok(closed_for) = closed_for else {
                pending.push(staging);
                continue;
            };
            let this_copy = read_marker(&staging.join(MOVE_TOKEN)).map(|t| t.trim().to_string());
            if closed_for.is_some() && closed_for != this_copy {
                pending.push(staging);
                continue;
            }
            // Either side unreadable is not "nothing missing": it waits.
            let safe = match (try_memory_ids(&staging.join(DB_FILE)), try_memory_ids(&original.db_path)) {
                (Some(copy), Some(theirs)) => {
                    let held: HashSet<String> = copy.into_iter().collect();
                    theirs.iter().all(|id| held.contains(id))
                }
                _ => false,
            };
            if !safe {
                pending.push(staging);
                continue;
            }
        }

        // Only something that really is this folder, complete and readable.
        let db = staging.join(DB_FILE);
        let is_it = read_identity(&db).is_some_and(|f| f.uuid.eq_ignore_ascii_case(uuid));
        let sound = open_read_only(&db)
            .and_then(|c| c.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0)).map_err(|e| e.to_string()))
            .is_ok_and(|r| r == "ok");
        if !is_it || !sound {
            pending.push(staging);
            continue;
        }
        if let Some(original) = original {
            let Some(dir) = original.db_path.parent() else { continue };
            let Some(parent) = dir.parent() else { continue };
            let archive = parent.join(ARCHIVE_DIR);
            let _ = std::fs::create_dir_all(&archive);
            let retired = archive.join(format!("{}{}{}", uuid, MOVED_MARK, stamp));
            if let Err(e) = std::fs::rename(dir, retired) {
                stuck.push((original.db_path.clone(), format!(
                    "\"{}\" was copied to {}, but its original at {} couldn't be moved into {} yet: {}. Until it is, the folder isn't listed; Geniuz tries again each time it runs.{}",
                    original.name,
                    root.display(),
                    dir.display(),
                    archive.display(),
                    e,
                    held_open_hint(&e, true)
                )));
                continue;
            }
        }
        drop(owner);
        match publish(&staging, &root.join(uuid)) {
            Ok(()) => changed = true,
            Err(e) => {
                let name = read_identity(&db).map(|f| f.name).unwrap_or_default();
                stuck.push((db, format!(
                    "\"{}\" was moved, but its copy at {} couldn't be put in place yet. {} Until it is, the folder isn't listed; Geniuz tries again each time it runs.",
                    name,
                    staging.display(),
                    e
                )));
            }
        }
    }
    changed
}

pub(super) fn refuse_symlink(dir: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(dir) {
        Ok(m) if m.file_type().is_symlink() => Err(format!(
            "{} is a link to a folder elsewhere. Move the folder itself, or remove the link.",
            dir.display()
        )),
        _ => Ok(()),
    }
}

pub(super) fn verify_copy(db: &Path, folder: &Folder, expected: i64) -> Result<(), String> {
    let conn = open_read_only(db)?;
    let check: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .map_err(|e| format!("Couldn't check the copy: {}.", e))?;
    if check != "ok" {
        return Err(format!("The copy failed its integrity check: {}.", check));
    }
    if get_meta(&conn, KEY_UUID).as_deref() != Some(folder.uuid.as_str()) {
        return Err("The copy has a different identity.".into());
    }
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0))
        .map_err(|e| format!("Couldn't check the copy: {}.", e))?;
    if count != expected {
        return Err(format!("The copy holds {} memories, not {}.", count, expected));
    }
    Ok(())
}
