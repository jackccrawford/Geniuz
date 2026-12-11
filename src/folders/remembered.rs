//! What a folder's file said the last time it was read, kept while the file has not
//! changed.
//!
//! A program that lists folders again and again (the desktop window does, every 15
//! seconds while it is open) would otherwise open every folder's file each time. A
//! file in SQLite's write-ahead mode has an index beside it, `memory.db-shm`, and a
//! connection to a file no other program has open rebuilds that index. So even a read
//! rewrites 32 KB per folder, and with a few hundred folders an idle window wrote more
//! than a megabyte a second.
//!
//! Nothing here is kept between runs, and nothing is used unless the caller asks:
//! [`Registry::scan`] reads every file, as it always has, and
//! [`Registry::scan_remembering`] reads the ones that may have changed. A file is
//! opened again when its stamp differs, when it was written in the last few seconds,
//! when what it held was anything but a folder in use (a folder closed for a move, a
//! file that couldn't be read, another program's database), and every [`AT_MOST`] at
//! the latest. The first folder's file is opened by every scan, to make sure it has
//! its identity.
//!
//! What it rests on, and where that ends. A change to a folder is a write to its file
//! or to its log, and a write moves the file's time. That is true of the file systems
//! Geniuz is tested on, read by the file's path: on Windows a directory listing can
//! go on giving a file's old time for as long as another program has the file open,
//! and the path does not (measured on NTFS). So a stamp is never taken from a
//! directory entry. A network share that answers with a time it remembered, or a
//! clock that is wrong, can still hide a write; the first bytes of both files are
//! compared too, which catches a log begun again and a commit to a file that is not
//! in write-ahead mode, and after [`AT_MOST`] everything is read again.

use super::*;
use std::io::Read;
use std::time::{Duration, SystemTime};

/// A file written this recently is read again next time, whatever its time says. Some
/// file systems keep a file's time to two seconds, and a second write inside the same
/// tick, to a log of the same length, would leave the stamp as it was.
const SETTLED: Duration = Duration::from_secs(3);

/// Whatever the files say, what was read from one is read again after this long.
const AT_MOST: Duration = Duration::from_secs(15 * 60);

/// What tells one state of a file from another without opening it as a database.
#[derive(Clone, Debug, PartialEq)]
struct FileStamp {
    len: u64,
    written: SystemTime,
    /// Which file this is and when anything about it last changed, where the system
    /// says: a file put in another's place, or one whose permissions changed, differs
    /// here even when its length and time are the same.
    which: Which,
    /// Its first bytes: SQLite's header. In a log, the salts there are new each time
    /// the log is begun again; in a file not in write-ahead mode, the change counter
    /// there moves with every commit. `None` when they couldn't be read.
    head: Option<Vec<u8>>,
}

#[cfg(unix)]
type Which = (u64, u64, i64, i64);
#[cfg(windows)]
type Which = u64;
#[cfg(not(any(unix, windows)))]
type Which = ();

#[cfg(unix)]
fn which(m: &std::fs::Metadata) -> Which {
    use std::os::unix::fs::MetadataExt;
    (m.dev(), m.ino(), m.ctime(), m.ctime_nsec())
}
#[cfg(windows)]
fn which(m: &std::fs::Metadata) -> Which {
    use std::os::windows::fs::MetadataExt;
    m.creation_time()
}
#[cfg(not(any(unix, windows)))]
fn which(_: &std::fs::Metadata) -> Which {}

impl FileStamp {
    /// By the file's path, never from a directory entry: see the module.
    fn of(path: &Path, head: usize) -> Option<FileStamp> {
        let m = std::fs::metadata(path).ok()?;
        // Only a file is read. A folder's directory can be one that others write in,
        // and a pipe left there under this name, with nobody writing to it, would hold
        // a reader for ever. One put there after the look above is caught by the open,
        // which doesn't wait, and by looking again at what was opened.
        let first = m.is_file().then(|| open_without_waiting(path)).flatten().and_then(|f| {
            if !f.metadata().ok()?.is_file() {
                return None;
            }
            let mut bytes = Vec::with_capacity(head);
            f.take(head as u64).read_to_end(&mut bytes).ok()?;
            Some(bytes)
        });
        Some(FileStamp { len: m.len(), written: m.modified().ok()?, which: which(&m), head: first })
    }
}

/// Open for reading without waiting for a writer, as opening a pipe would. For a file
/// it is an ordinary open.
#[cfg(unix)]
fn open_without_waiting(path: &Path) -> Option<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path).ok()
}
#[cfg(not(unix))]
fn open_without_waiting(path: &Path) -> Option<std::fs::File> {
    std::fs::File::open(path).ok()
}

/// A folder's file and its write-ahead log, each as [`FileStamp`] has it, or `None`
/// for one that isn't there. Every change to what a folder holds writes one of the
/// two. A folder moved or archived is at another path, and is read there as new.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Stamp {
    db: Option<FileStamp>,
    wal: Option<FileStamp>,
}

impl Stamp {
    pub(super) fn of(db: &Path) -> Stamp {
        let mut wal = db.as_os_str().to_owned();
        wal.push("-wal");
        // SQLite's header is the first 100 bytes of a database and the first 32 of a log.
        Stamp { db: FileStamp::of(db, 100), wal: FileStamp::of(Path::new(&wal), 32) }
    }

    /// Whether a later write will change this stamp, on a file system that gives a
    /// file's time honestly: the file is there, and neither it nor its log was
    /// written in the last few seconds (or, by a clock that has since gone back, in
    /// the future).
    fn settled(&self, now: SystemTime) -> bool {
        let old = |f: &Option<FileStamp>| {
            f.as_ref().is_none_or(|f| now.duration_since(f.written).is_ok_and(|age| age >= SETTLED))
        };
        self.db.is_some() && old(&self.db) && old(&self.wal)
    }
}

struct Kept<T> {
    stamp: Stamp,
    /// By the clock on the wall, which goes on while the computer sleeps.
    read: SystemTime,
    value: T,
}

/// What was read from each folder's file, by the file's path. See the module.
#[derive(Default)]
pub struct Remembered {
    folders: HashMap<PathBuf, Kept<Folder>>,
    /// Apart from `folders`: an archived folder is kept whatever state it is in, and
    /// must never be taken for one in use.
    archived: HashMap<PathBuf, Kept<Folder>>,
    stats: HashMap<PathBuf, Kept<(i64, Option<String>)>>,
}

impl Remembered {
    /// How many memories a folder holds and when the last was written, as
    /// [`Folder::stats`] gives them, read from the file only when it has changed.
    pub fn stats(&mut self, folder: &Folder) -> Result<(i64, Option<String>), String> {
        let before = Stamp::of(&folder.db_path);
        if let Some(known) = known(&self.stats, &folder.db_path, &before, SystemTime::now()) {
            return Ok(known.clone());
        }
        let read = folder.stats();
        keep(&mut self.stats, &folder.db_path, before, read.as_ref().ok().cloned());
        read
    }

    /// The folder in use this file was found to be, if the file is as it was then.
    pub(super) fn folder(&self, db: &Path, now: &Stamp) -> Option<Folder> {
        known(&self.folders, db, now, SystemTime::now()).cloned()
    }

    /// The archived folder this file was found to be, if the file is as it was then.
    pub(super) fn archived(&self, db: &Path, now: &Stamp) -> Option<Folder> {
        known(&self.archived, db, now, SystemTime::now()).cloned()
    }

    /// As [`Remembered::keep_folder`], for a file in an archive.
    pub(super) fn keep_archived(&mut self, db: &Path, before: Stamp, folder: Option<&Folder>) {
        keep(&mut self.archived, db, before, folder.cloned());
    }

    /// Keep what a read of this file found, or forget what was kept: `before` is the
    /// file's stamp from before the read, and `folder` is `None` for anything but a
    /// folder in use.
    pub(super) fn keep_folder(&mut self, db: &Path, before: Stamp, folder: Option<&Folder>) {
        keep(&mut self.folders, db, before, folder.cloned());
    }
}

/// What is kept for this file, if its stamp is the one it was read under and it was
/// read recently enough. A clock that has gone back since counts as long ago.
fn known<'a, T>(kept: &'a HashMap<PathBuf, Kept<T>>, db: &Path, stamp: &Stamp, now: SystemTime) -> Option<&'a T> {
    let k = kept.get(db)?;
    (k.stamp == *stamp && now.duration_since(k.read).is_ok_and(|age| age < AT_MOST)).then_some(&k.value)
}

/// Keep `value` only when it is sure to be what the file holds: the file's stamp is
/// the same after the read as before it, so nothing was written while it was read,
/// and the stamp is settled, so a later write will change it. Otherwise forget the
/// file, and the next listing reads it again.
fn keep<T>(kept: &mut HashMap<PathBuf, Kept<T>>, db: &Path, before: Stamp, value: Option<T>) {
    let after = Stamp::of(db);
    let now = SystemTime::now();
    match value {
        Some(value) if before == after && after.settled(now) => {
            // What is too old to be used is dropped here, so a folder that has gone
            // does not stay for as long as the program runs.
            kept.retain(|_, k| now.duration_since(k.read).is_ok_and(|age| age < AT_MOST));
            kept.insert(db.to_path_buf(), Kept { stamp: after, read: now, value });
        }
        _ => {
            kept.remove(db);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(dir: &Path, name: &str, age: Duration) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, b"x").unwrap();
        let f = std::fs::File::options().write(true).open(&path).unwrap();
        f.set_modified(SystemTime::now() - age).unwrap();
        path
    }

    /// A file written a moment ago may be written again inside the same tick of a
    /// coarse clock, so what was read from it is not kept; nor is anything read from a
    /// file with a time in the future. An older file's is.
    #[test]
    fn a_stamp_is_settled_only_when_its_files_were_written_a_while_ago() {
        let tmp = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let young = file(tmp.path(), "young.db", Duration::ZERO);
        assert!(!Stamp::of(&young).settled(now));
        let old = file(tmp.path(), "old.db", Duration::from_secs(60));
        assert!(Stamp::of(&old).settled(now));
        // Its log counts too.
        file(tmp.path(), "old.db-wal", Duration::ZERO);
        assert!(!Stamp::of(&old).settled(now));
        file(tmp.path(), "old.db-wal", Duration::from_secs(60));
        assert!(Stamp::of(&old).settled(now));
        // A clock that went back leaves a time in the future: not trusted.
        assert!(!Stamp::of(&old).settled(now - Duration::from_secs(3600)));
        // A file that isn't there holds nothing to keep.
        assert!(!Stamp::of(&tmp.path().join("none.db")).settled(now));
    }

    /// What was read is kept only when the file was the same after the read as before
    /// it; a write during the read, to the file or to its log, means it is read again.
    #[test]
    fn what_was_read_while_the_file_changed_is_not_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let db = file(tmp.path(), "memory.db", Duration::from_secs(60));
        let mut kept: HashMap<PathBuf, Kept<i64>> = HashMap::new();

        let before = Stamp::of(&db);
        keep(&mut kept, &db, before.clone(), Some(1));
        assert_eq!(known(&kept, &db, &Stamp::of(&db), SystemTime::now()), Some(&1));

        // The log appears between the stamp and the end of the read.
        let before = Stamp::of(&db);
        file(tmp.path(), "memory.db-wal", Duration::from_secs(60));
        keep(&mut kept, &db, before, Some(2));
        assert_eq!(known(&kept, &db, &Stamp::of(&db), SystemTime::now()), None, "the earlier value is forgotten too");

        // A read that failed keeps nothing.
        keep(&mut kept, &db, Stamp::of(&db), None::<i64>);
        assert!(kept.is_empty());
    }

    /// A folder that has gone is not kept for as long as the program runs: what is too
    /// old to be used is dropped when something else is kept.
    #[test]
    fn what_is_too_old_to_use_is_dropped() {
        let tmp = tempfile::tempdir().unwrap();
        let gone = file(tmp.path(), "gone.db", Duration::from_secs(60));
        let here = file(tmp.path(), "here.db", Duration::from_secs(60));
        let mut kept: HashMap<PathBuf, Kept<i64>> = HashMap::new();
        keep(&mut kept, &gone, Stamp::of(&gone), Some(1));
        kept.get_mut(&gone).unwrap().read = SystemTime::now() - AT_MOST - Duration::from_secs(1);
        keep(&mut kept, &here, Stamp::of(&here), Some(2));
        assert_eq!(kept.keys().collect::<Vec<_>>(), [&here]);
    }

    /// A kept value answers only for the stamp it was read under, and only for so long.
    #[test]
    fn a_kept_value_is_used_until_the_file_changes_or_it_grows_old() {
        let tmp = tempfile::tempdir().unwrap();
        let db = file(tmp.path(), "memory.db", Duration::from_secs(60));
        let mut kept: HashMap<PathBuf, Kept<i64>> = HashMap::new();
        keep(&mut kept, &db, Stamp::of(&db), Some(7));
        let stamp = Stamp::of(&db);
        let now = SystemTime::now();
        assert_eq!(known(&kept, &db, &stamp, now), Some(&7));
        assert_eq!(known(&kept, &db, &stamp, now + AT_MOST - Duration::from_secs(1)), Some(&7));
        assert_eq!(known(&kept, &db, &stamp, now + AT_MOST + Duration::from_secs(1)), None);
        // A clock that has gone back since the read: as if long ago, not as if just now.
        assert_eq!(known(&kept, &db, &stamp, now - Duration::from_secs(3600)), None);
        // The same length written again at another time is a change.
        file(tmp.path(), "memory.db", Duration::from_secs(30));
        assert_eq!(known(&kept, &db, &Stamp::of(&db), now), None);
    }

    /// Length and time are what the file system says. The first bytes are what was
    /// written: the same length at the same time with another header is a change.
    #[test]
    fn a_stamp_tells_two_files_apart_by_their_first_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let at = SystemTime::now() - Duration::from_secs(60);
        let write = |name: &str, bytes: &[u8]| {
            let path = tmp.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            std::fs::File::options().write(true).open(&path).unwrap().set_modified(at).unwrap();
            path
        };
        let db = write("memory.db", &[1u8; 200]);
        let one = Stamp::of(&db);
        write("memory.db", &[2u8; 200]);
        let two = Stamp::of(&db);
        let (a, b) = (one.db.as_ref().unwrap(), two.db.as_ref().unwrap());
        assert_eq!((a.len, a.written), (b.len, b.written), "the test means the same length and time");
        assert_eq!(a.head.as_ref().unwrap().len(), 100, "the database's header");
        assert_ne!(a.head, b.head);
        assert_ne!(one, two);
        // Beyond the header nothing is read: the log's is its first 32 bytes.
        let mut bytes = vec![7u8; 64];
        write("memory.db-wal", &bytes);
        let first = Stamp::of(&db);
        bytes[40] = 9;
        write("memory.db-wal", &bytes);
        assert_eq!(first.wal.as_ref().unwrap().head, Stamp::of(&db).wal.as_ref().unwrap().head);
        bytes[5] = 9;
        write("memory.db-wal", &bytes);
        assert_ne!(first.wal.as_ref().unwrap().head, Stamp::of(&db).wal.as_ref().unwrap().head);
    }

    /// A file whose permissions change, or one put in another's place, is another
    /// state even with the same length, time and bytes: what was read is read again.
    #[cfg(unix)]
    #[test]
    fn a_stamp_changes_when_the_file_is_replaced_or_its_permissions_change() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let at = SystemTime::now() - Duration::from_secs(60);
        let make = |name: &str| {
            let path = tmp.path().join(name);
            std::fs::write(&path, [1u8; 200]).unwrap();
            std::fs::File::options().write(true).open(&path).unwrap().set_modified(at).unwrap();
            path
        };
        let db = make("memory.db");
        let before = Stamp::of(&db);
        std::fs::set_permissions(&db, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        std::fs::set_permissions(&db, std::fs::Permissions::from_mode(0o640)).unwrap();
        let after = Stamp::of(&db);
        assert_eq!(before.db.as_ref().unwrap().written, after.db.as_ref().unwrap().written);
        assert_ne!(before, after, "new permissions");
        // Another file with the same length, time and bytes, moved into its place.
        let other = make("other.db");
        let before = Stamp::of(&db);
        std::fs::rename(&other, &db).unwrap();
        assert_ne!(before, Stamp::of(&db), "another file at the same path");
    }
}
