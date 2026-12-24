//! What a keep leaves for afterwards. A memory is written first, whatever the network,
//! the search model or an embedding service does; where the model isn't on this computer
//! yet, a program that goes on running (the MCP server, the window) fetches it here, on
//! a thread of its own, and then gives the waiting memories their vectors.
//!
//! Whatever stops it (no network, the program ending) loses nothing: a memory without
//! vectors is found by its words, a later keep tries again, and a search gives vectors
//! to those still waiting once the model is here.

use crate::embedding::EmbeddingBackend;
use std::collections::BTreeSet;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long after a try that failed the next may begin. Each keep would otherwise begin
/// another, one after the next, on a network that lets nothing through.
const REST: Duration = Duration::from_secs(600);

struct Later {
    waiting: Mutex<Waiting>,
    fetch: fn() -> Result<(), String>,
    load: fn() -> Result<Box<dyn EmbeddingBackend>, String>,
}

struct Waiting {
    folders: BTreeSet<String>,
    running: bool,
    /// When a try last failed.
    failed: Option<Instant>,
}

impl Waiting {
    fn rests(&self) -> bool {
        self.failed.is_some_and(|at| at.elapsed() < REST)
    }
}

static LATER: Later = Later::new(crate::embedding::fetch_model, crate::embedding::create_backend);

/// Fetch the model, if nothing in this program is doing so already, and then fill in the
/// folder whose file is `db_path`, if one is given. Returns at once, and says whether that
/// is now under way: not where the last try failed a short while ago (see [`resting`]).
pub fn when_the_model_is_here(db_path: Option<&str>) -> bool {
    LATER.start(db_path)
}

/// Whether this program is fetching the model now, or filling folders in with it.
pub fn is_running() -> bool {
    LATER.lock().running
}

/// Whether this program's last try at fetching the model failed so short a while ago that
/// it doesn't try again yet. Known without the note a failed fetch leaves beside the
/// model's files, which can't be written where their directory can't be made.
pub fn resting() -> bool {
    let waiting = LATER.lock();
    !waiting.running && waiting.rests()
}

/// Whether the folder whose file is `db_path` is still to be filled in by this program.
pub fn is_waiting(db_path: &str) -> bool {
    LATER.lock().folders.contains(db_path)
}

impl Later {
    const fn new(fetch: fn() -> Result<(), String>, load: fn() -> Result<Box<dyn EmbeddingBackend>, String>) -> Self {
        Later { waiting: Mutex::new(Waiting { folders: BTreeSet::new(), running: false, failed: None }), fetch, load }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn start(&'static self, db_path: Option<&str>) -> bool {
        let mut waiting = self.lock();
        waiting.folders.extend(db_path.map(String::from));
        if !waiting.running && !waiting.rests() {
            waiting.running = std::thread::Builder::new().name("geniuz-later".into()).spawn(|| self.fetch_and_fill()).is_ok();
        }
        waiting.running
    }

    fn fetch_and_fill(&self) {
        // However this ends, a later keep can start it again.
        struct Done<'a>(&'a Later);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.lock().running = false;
            }
        }
        let done = Done(self);
        if let Err(e) = (self.fetch)() {
            // The folders stay on the list for the next try.
            self.lock().failed = Some(Instant::now());
            eprintln!("[geniuz] The search model couldn't be fetched: {}", e);
            return;
        }
        let backend = match (self.load)() {
            Ok(b) => b,
            Err(e) => {
                eprintln!("[geniuz] The search model couldn't load: {}", e);
                return;
            }
        };
        loop {
            let next = {
                let mut waiting = self.lock();
                let next = waiting.folders.first().cloned();
                // Said while the list is held, so a keep made this moment starts another.
                waiting.running = next.is_some();
                next
            };
            let Some(path) = next else {
                std::mem::forget(done);
                return;
            };
            // Off the list first: a memory kept while this folder is filled puts it back.
            self.lock().folders.remove(&path);
            // A folder that has been moved or archived meanwhile is passed by: its
            // memories get their vectors from a search where they are now.
            if let Ok(db) = crate::db::DatabaseManager::open_existing(&path) {
                db.fill_in(backend.as_ref(), Duration::MAX);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::DatabaseManager;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Reads;
    impl EmbeddingBackend for Reads {
        fn embed(&self, _: &str) -> Result<Vec<f32>, String> { Ok(vec![1.0; 384]) }
        fn name(&self) -> &str { "reads" }
    }
    fn reads() -> Result<Box<dyn EmbeddingBackend>, String> { Ok(Box::new(Reads)) }

    fn folder(dir: &std::path::Path, name: &str) -> DatabaseManager {
        let db = DatabaseManager::new(&dir.join(name).to_string_lossy()).unwrap();
        db.keep_words("the harbor plan", "harbor", None, &[]).unwrap();
        db
    }

    fn until(what: &str, is: impl Fn() -> bool) {
        let started = Instant::now();
        while !is() {
            assert!(started.elapsed() < Duration::from_secs(60), "never: {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Every folder kept to while the model was on its way is filled in once it is here,
    /// by one thread and one fetch, however many keeps there were.
    #[test]
    fn folders_kept_to_meanwhile_are_filled_in_by_one_fetch() {
        static FETCHES: AtomicUsize = AtomicUsize::new(0);
        static HERE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        fn fetch() -> Result<(), String> {
            FETCHES.fetch_add(1, Ordering::SeqCst);
            while !HERE.load(Ordering::SeqCst) { std::thread::sleep(Duration::from_millis(5)); }
            Ok(())
        }
        static ONE: Later = Later::new(fetch, reads);
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (folder(dir.path(), "a.db"), folder(dir.path(), "b.db"));
        for path in [&a.db_path, &b.db_path, &a.db_path] {
            ONE.start(Some(path));
        }
        until("the fetch begins", || FETCHES.load(Ordering::SeqCst) > 0);
        ONE.start(None);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(FETCHES.load(Ordering::SeqCst), 1, "a second fetch was begun beside the first");
        assert_eq!((a.unembedded_count(), b.unembedded_count()), (Ok(1), Ok(1)), "filled in before the model was here");
        HERE.store(true, Ordering::SeqCst);
        until("both are filled in", || a.unembedded_count() == Ok(0) && b.unembedded_count() == Ok(0));
        until("it ends", || !ONE.lock().running);
        assert!(a.ungisted_memories().unwrap().is_empty() && ONE.lock().folders.is_empty());

        // Another keep, later, starts another.
        a.keep_words("one more", "more", None, &[]).unwrap();
        ONE.start(Some(&a.db_path));
        until("the later one is filled in", || a.unembedded_count() == Ok(0));
    }

    /// A try that failed is not followed at once by another, and its folders still wait.
    #[test]
    fn after_a_fetch_that_failed_the_folders_wait() {
        static FETCHES: AtomicUsize = AtomicUsize::new(0);
        fn fetch() -> Result<(), String> { FETCHES.fetch_add(1, Ordering::SeqCst); Err("no network".into()) }
        static ONE: Later = Later::new(fetch, reads);
        let dir = tempfile::tempdir().unwrap();
        let a = folder(dir.path(), "a.db");
        assert!(ONE.start(Some(&a.db_path)), "under way");
        until("it failed and ended", || { let w = ONE.lock(); w.failed.is_some() && !w.running });
        assert!(!ONE.start(Some(&a.db_path)), "declined, and said so");
        assert!(ONE.lock().rests() && !ONE.lock().running);
        assert_eq!(FETCHES.load(Ordering::SeqCst), 1);
        assert!(ONE.lock().folders.contains(&a.db_path));
    }

    /// A folder moved away while it is filled in is left where it now is, whole, and no
    /// file appears where it was.
    #[test]
    fn a_folder_moved_away_while_it_is_filled_in_is_left_whole() {
        struct Moves(std::path::PathBuf, std::path::PathBuf);
        impl EmbeddingBackend for Moves {
            fn embed(&self, _: &str) -> Result<Vec<f32>, String> {
                let _ = std::fs::rename(&self.0, &self.1);
                Ok(vec![1.0; 384])
            }
            fn name(&self) -> &str { "moves" }
        }
        let dir = tempfile::tempdir().unwrap();
        let (was, now) = (dir.path().join("work"), dir.path().join("archived"));
        std::fs::create_dir(&was).unwrap();
        let db = folder(&was, "memory.db");
        for n in 0..3 { db.keep_words(&format!("more {n}"), "more", None, &[]).unwrap(); }
        db.fill_in(&Moves(was.clone(), now.clone()), Duration::MAX);
        // Windows doesn't move a directory with an open file in it.
        if now.exists() {
            assert!(!was.exists(), "something was made where the folder had been");
            let db = DatabaseManager::open_existing(&now.join("memory.db").to_string_lossy()).unwrap();
            assert_eq!(db.count(), Ok(4));
            db.fill_in(&Reads, Duration::MAX);
            assert_eq!(db.unembedded_count(), Ok(0));
        }
    }
}
