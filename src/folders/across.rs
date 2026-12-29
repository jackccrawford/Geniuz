//! Addresses and search across every folder.

use super::*;
use crate::db::Searched;

/// Split an address like `13625F6B:3487B9B0` into folder and memory.
pub fn parse_address(text: &str) -> Option<(String, String)> {
    let (folder, memory) = text.trim().split_once(':')?;
    let hex8 = |s: &str| s.len() == SHORT_ID && s.chars().all(|c| c.is_ascii_hexdigit());
    (hex8(folder) && hex8(memory)).then(|| (folder.to_uppercase(), memory.to_uppercase()))
}

/// A memory's ID as it is typed: the 8 characters a list shows, or the whole of it.
pub fn is_memory_id(text: &str) -> bool {
    let s = text.trim();
    let b = s.as_bytes();
    match b.len() {
        SHORT_ID => b.iter().all(u8::is_ascii_hexdigit),
        36 => b.iter().enumerate().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { *c == b'-' } else { c.is_ascii_hexdigit() }),
        _ => false,
    }
}

impl Registry {
    /// The addresses of the memories with this ID, in whichever folders hold one. An ID names
    /// a memory as an address does, so finding it reads nothing nobody asked for. A folder
    /// that can't be read just now is passed over: the ID is then as good as not found. One
    /// that is archived is looked in where no folder in use holds it: it can be read by name.
    pub fn addresses_of(&self, id: &str) -> Vec<String> {
        if !is_memory_id(id) {
            return Vec::new();
        }
        let id = id.trim().to_uppercase();
        let found = self.holding(&self.scan().folders, &id);
        if found.is_empty() { self.holding(&self.archived(), &id) } else { found }
    }

    fn holding(&self, folders: &[Folder], id: &str) -> Vec<String> {
        let mut found = Vec::new();
        for f in folders {
            let Ok(conn) = open_read_only(&f.db_path) else { continue };
            let holds = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM memories WHERE substr(memory_uuid, 1, 8) = ?1 AND (length(?2) = 8 OR upper(memory_uuid) = ?2))",
                [&id[..SHORT_ID], id], |r| r.get::<_, bool>(0));
            if holds.unwrap_or(false) {
                found.push(format!("{}:{}", f.short_id(), &id[..SHORT_ID]));
            }
        }
        found
    }
}

impl Registry {
    /// The archived folder with this name or ID, where it is the only one.
    pub fn archived_called(&self, name: &str) -> Option<Folder> {
        let name = name.trim();
        let mut found = self.archived().into_iter().filter(|f| name_key(&f.name) == name_key(name) || f.short_id().eq_ignore_ascii_case(name) || f.uuid.eq_ignore_ascii_case(name));
        found.next().filter(|_| found.next().is_none())
    }

    /// Whether this file is an archived folder's.
    pub fn is_archived(&self, db_path: &std::path::Path) -> bool {
        let real = |p: &std::path::Path| std::fs::canonicalize(p).ok();
        real(db_path).is_some_and(|here| self.archived().iter().any(|f| real(&f.db_path).as_ref() == Some(&here)))
    }

    /// The folder a read names: one in use, or else an archived one. What has been put away
    /// can be looked into by whoever names it, as a directory called Archive can, and an
    /// address goes on opening its memory; a search that names no folder passes it by, and
    /// nothing is kept in it ([`Registry::find`] doesn't give it). A folder that is there and
    /// can't be used is never covered by an archived one of its name.
    pub fn find_to_read(&self, query: &str) -> Result<Folder, String> {
        self.find(query).or_else(|why| match self.archived_called(query) {
            Some(f) if why.starts_with("No folder called") => Ok(f),
            _ => Err(why),
        })
    }
}

/// What to look for across every folder.
pub enum Search<'a> {
    Recent,
    Keyword(&'a str),
    Semantic(&'a str, Option<&'a dyn EmbeddingBackend>),
}

/// One result, with the folder it came from.
pub struct Hit {
    pub folder: Folder,
    pub entry: MemoryEntry,
}

impl Hit {
    /// The address that opens this memory directly.
    pub fn address(&self) -> String {
        let memory: String = self.entry.memory_uuid.chars().take(SHORT_ID).collect();
        format!("{}:{}", self.folder.short_id(), memory.to_uppercase())
    }
}

/// The line that says an answer came from an archived folder.
pub fn read_archived(name: &str) -> String {
    format!("read an archived folder: {name}")
}

/// The end of the line that says what was searched, where folders are archived: a memory in
/// one of them isn't found, and without this nothing would say that it was left out.
pub fn archived_left_out(n: usize) -> String {
    if n == 0 { String::new() } else { format!(" · {} not searched", crate::dig::count(n, "archived folder", "archived folders")) }
}

/// The result of searching every folder.
pub struct Across {
    pub hits: Vec<Hit>,
    pub searched: usize,
    pub memories: usize,
    /// Folders that couldn't be read, reported rather than quietly left out.
    pub skipped: Vec<String>,
    /// Folders known but not usable right now, each with the reason: see [`not_searched`].
    pub not_searched: Vec<(String, String)>,
    /// How many archived folders there are, which are read only by name.
    pub archived: usize,
    /// True where every folder that holds something could only be searched by the
    /// question's words: see [`crate::db::Searched`].
    pub by_words: bool,
    /// True where nothing found in any folder is close to what was asked: see
    /// [`crate::db::CLOSE`].
    pub none_close: bool,
}

/// Search every visible folder and merge: best score first, then those that hold a word as it
/// was typed, then newest.
pub fn search_across(reg: &Registry, search: &Search, window: &Window, limit: usize) -> Across {
    let scan = reg.scan();
    let mut out = Across { hits: Vec::new(), searched: 0, memories: 0, skipped: Vec::new(), not_searched: not_searched(&scan), archived: reg.archived().len(), by_words: false, none_close: false };
    let (mut by_words, mut by_meaning) = (false, false);
    let (mut none_close, mut some_close) = (false, false);
    // One allowance for all the folders together: each may hold memories that wait for
    // their vectors, and a search of hundreds must not stop to fill in every one.
    let started = std::time::Instant::now();
    let question = match search {
        Search::Semantic(q, Some(backend)) => Some(crate::embedding::ForOneQuestion::new(*backend, q)),
        _ => None,
    };
    // Each folder with its count: one that can't be read is skipped as a whole.
    let mut searched: Vec<((Folder, usize), Searched)> = Vec::new();
    for folder in scan.folders {
        let found = crate::db::DatabaseManager::open_existing(&folder.db_path.to_string_lossy()).and_then(|db| {
            let found = match search {
                Search::Recent => Searched { entries: db.recent_in(window, limit)?, ..Searched::default() },
                Search::Keyword(q) => db.keyword_search_knowing(q, window, limit, &Default::default())?,
                // As in one folder: failing to search by meaning falls back to words.
                Search::Semantic(q, _) => db
                    .search_filling(q, window, limit, question.as_ref().map(|q| q as &dyn EmbeddingBackend), crate::db::FILL_BUDGET.saturating_sub(started.elapsed()))
                    .or_else(|_| db.keyword_search_knowing(q, window, limit, &Default::default()))?,
            };
            Ok((found, db.count_in(window)?))
        });
        match found {
            Ok((found, count)) => searched.push(((folder, count), found)),
            Err(_) => out.skipped.push(folder.name),
        }
    }
    crate::db::spelt_alike(&mut searched, |(folder, _), known| {
        let db = crate::db::DatabaseManager::open_existing(&folder.db_path.to_string_lossy())?;
        match search {
            Search::Recent => Err("no words to spell".into()),
            Search::Keyword(q) => db.keyword_search_knowing(q, window, limit, known),
            Search::Semantic(q, _) => db
                .search_knowing(q, window, limit, question.as_ref().map(|q| q as &dyn EmbeddingBackend), None, known)
                .or_else(|_| db.keyword_search_knowing(q, window, limit, known)),
        }
    });
    // Each with whether it holds the words only with other accents: those come after.
    let mut hits: Vec<(bool, Hit)> = Vec::new();
    for ((folder, count), mut found) in searched {
        if let Ok(db) = crate::db::DatabaseManager::open_existing(&folder.db_path.to_string_lossy()) {
            db.mark_images(&mut found.entries);
            db.mark_replies(&mut found.entries);
        }
        none_close |= found.none_close;
        some_close |= !found.none_close && !found.entries.is_empty();
        by_words |= found.by_words && count > 0;
        by_meaning |= !found.by_words;
        out.searched += 1;
        out.memories += count;
        let after: Vec<bool> = (0..found.entries.len()).map(|i| found.only_other_accents(i)).collect();
        hits.extend(after.into_iter().zip(found.entries).map(|(after, entry)| (after, Hit { folder: folder.clone(), entry })));
    }
    hits.sort_by(|(a_after, a), (b_after, b)| {
        b.entry
            .score
            .unwrap_or(f32::MIN)
            .total_cmp(&a.entry.score.unwrap_or(f32::MIN))
            .then(a_after.cmp(b_after))
            .then_with(|| b.entry.created_at.cmp(&a.entry.created_at))
    });
    out.hits = hits.into_iter().map(|(_, hit)| hit).take(limit).collect();
    out.by_words = by_words && !by_meaning;
    out.none_close = none_close && !some_close;
    out
}

/// The newest memories of every folder together.
pub struct Newest {
    /// Newest first, each with its folder and as much of its words as was asked for.
    pub hits: Vec<Hit>,
    /// How many memories the folders hold between them.
    pub memories: i64,
    /// How many folders hold one.
    pub folders: usize,
    /// Folders that couldn't be read just now, by name: one whose count couldn't be
    /// read, and one that couldn't be opened as the folder it was listed as.
    pub skipped: Vec<String>,
}

/// The folders that hold a memory, each with the time of its newest, newest first:
/// what [`newest_of`] reads from. Made by [`last_written`].
pub struct Written {
    pub(super) folders: Vec<(Folder, String)>,
    /// How many memories each holds, by its ID.
    counts: HashMap<String, i64>,
    /// How many memories the folders hold between them.
    pub memories: i64,
    /// Folders whose count couldn't be read, by name.
    pub unread: Vec<String>,
}

impl Written {
    /// How many folders hold a memory.
    pub fn folders(&self) -> usize {
        self.folders.len()
    }
}

/// Where a page of the list ended, for asking for the page after it: the time of the
/// oldest memory shown, and the IDs of the memories shown that were kept in that second
/// (others kept in it may not have been shown yet).
pub struct After<'a> {
    pub at: &'a str,
    pub shown: &'a [String],
}

/// When each folder was last written to. Each folder's file says so, and `seen` keeps
/// it, reading a file again only when it has changed (see [`Remembered`]): this is all
/// of a look at the newest memories that needs `seen`, and it opens no folder that has
/// not changed. A program that keeps `seen` behind a lock holds the lock for this and
/// lets go before it reads with [`newest_of`], which can take a while.
pub fn last_written(reg: &Registry, seen: &mut Remembered) -> Written {
    let mut out = Written { folders: Vec::new(), counts: HashMap::new(), memories: 0, unread: Vec::new() };
    for folder in reg.scan_remembering(seen).folders {
        match seen.stats(&folder) {
            Ok((count, Some(last))) => {
                out.memories += count;
                out.counts.insert(folder.uuid.clone(), count);
                out.folders.push((folder, last));
            }
            // Nothing in it.
            Ok((_, None)) => {}
            // Said, not passed over: its memories are missing from the list and the count.
            Err(_) => out.unread.push(folder.name),
        }
    }
    out.folders.sort_by(|a, b| b.1.cmp(&a.1));
    out
}

/// The newest `limit` memories of the folders in `written`, or the `limit` after a
/// page that ended at `after`. The folders are read newest first, and the reading
/// stops at the first folder that can hold nothing newer than what has been found:
/// with a few hundred folders, a handful are opened. Each folder read costs one
/// connection for its memories and their words, and one for their images.
/// [`search_across`] opens every folder.
///
/// Each memory carries its words, cut to `words` characters with an ellipsis where
/// they were longer: a list shows a few lines, and the whole is read when one is opened.
pub fn newest_of(written: &Written, after: Option<&After>, limit: usize, words: usize) -> Newest {
    newest_of_with(written, after, limit, words, |_| {})
}

/// [`newest_of`], telling `each` the folder it is about to read: for a program that
/// shows what it is doing, and for a test that looks at what is held meanwhile.
pub fn newest_of_with(
    written: &Written, after: Option<&After>, limit: usize, words: usize, mut each: impl FnMut(&Folder),
) -> Newest {
    let mut out = Newest { hits: Vec::new(), memories: written.memories, folders: written.folders.len(), skipped: written.unread.clone() };
    if limit == 0 {
        return out;
    }
    let before = after.map(|a| a.at);
    let shown: &[String] = after.map_or(&[], |a| a.shown);
    let mut newest: Vec<(MemoryEntry, usize)> = Vec::new();
    for (i, (folder, last)) in written.folders.iter().enumerate() {
        // Full, and this folder's newest is older than the oldest found: so is the
        // newest of every folder after it. One kept in the same second is still read.
        let full = newest.len() >= limit;
        if full && newest[limit - 1].0.created_at.as_str() > last.as_str() {
            break;
        }
        each(folder);
        // Once full, only what is as new as the oldest found can take a place.
        let from = full.then(|| newest[limit - 1].0.created_at.clone());
        // Opened as the folder it was listed as: a file that took its place is not read.
        let read = open_found(|| Ok(Found::from(folder.clone()))).and_then(|db| {
            let mut entries = db.newest_with_words(limit + shown.len(), before, from.as_deref(), words)?;
            // Kept in the second the last page ended at, and already on it.
            entries.retain(|e| !shown.iter().any(|id| id.eq_ignore_ascii_case(&e.memory_uuid)));
            db.mark_images(&mut entries);
            Ok(entries)
        });
        match read {
            Ok(entries) => newest.extend(entries.into_iter().map(|e| (e, i))),
            Err(_) => out.skipped.push(folder.name.clone()),
        }
        // Newest first; of two kept in the same second, the folder read first.
        newest.sort_by(|a, b| b.0.created_at.cmp(&a.0.created_at).then(a.1.cmp(&b.1)));
        newest.truncate(limit);
    }
    out.hits = newest.into_iter().map(|(entry, i)| Hit { folder: written.folders[i].0.clone(), entry }).collect();
    out
}

/// What each folder held of each day when it was last read, for [`kept_by_day`].
#[derive(Default)]
pub struct DaysSeen {
    since: String,
    /// By folder: its count and the time of its newest memory then, and its days.
    folders: HashMap<String, (i64, String, Vec<(String, i64)>)>,
}

/// How many memories were kept on each day since `since` (a stored time), in all the
/// folders together, by this computer's own days, and how many folders couldn't be read.
/// A folder is opened only when it holds something that recent, and again only when its
/// count or its newest memory has changed since `seen` last read it.
pub fn kept_by_day(written: &Written, since: &str, seen: &mut DaysSeen) -> (BTreeMap<String, i64>, usize) {
    if seen.since != since {
        *seen = DaysSeen { since: since.to_string(), folders: HashMap::new() };
    }
    let mut days = BTreeMap::new();
    let mut unread = written.unread.len();
    // The folders come newest first, so the rest are older still.
    for (folder, last) in written.folders.iter().take_while(|(_, last)| last.as_str() >= since) {
        let count = written.counts.get(&folder.uuid).copied().unwrap_or(0);
        let known = seen.folders.get(&folder.uuid).is_some_and(|(n, at, _)| *n == count && at == last);
        if !known {
            let read = open_found(|| Ok(Found::from(folder.clone()))).and_then(|db| db.kept_by_local_day(since));
            match read {
                Ok(kept) => { seen.folders.insert(folder.uuid.clone(), (count, last.clone(), kept)); }
                Err(_) => { seen.folders.remove(&folder.uuid); unread += 1; continue; }
            }
        }
        for (day, n) in &seen.folders[&folder.uuid].2 {
            *days.entry(day.clone()).or_insert(0) += n;
        }
    }
    (days, unread)
}

/// How many memories were kept after `since` (a stored time), in all the folders together.
/// Counted, not worked out from how the totals grew: folders come and go, and memories
/// brought in with one were kept long before. Only folders written since are opened, and
/// one that can't be read just now adds nothing.
pub fn kept_after(written: &Written, since: &str) -> i64 {
    written.folders.iter().take_while(|(_, last)| last.as_str() > since)
        .filter_map(|(folder, _)| open_found(|| Ok(Found::from(folder.clone()))).and_then(|db| db.kept_after(since)).ok())
        .sum()
}

/// The newest `limit` memories of all the folders: [`last_written`], then [`newest_of`].
pub fn newest_across(reg: &Registry, seen: &mut Remembered, limit: usize, words: usize) -> Newest {
    newest_of(&last_written(reg, seen), None, limit, words)
}

/// Why a folder from before Geniuz 4.0 is left out, in the words folder list uses.
pub const OLD_FORMAT: &str = "is from a Geniuz before 4.0 and isn't opened";
/// Why a station.db already in the current format is left out: a Geniuz that used one
/// in place converted it, and kept its name.
pub const OLD_NAME: &str = "is in the current format under an older name, and isn't opened";

/// Why this station.db is left out, in the words folder list uses.
pub fn old_store_why(db: &Path) -> &'static str {
    if in_current_format(db) { OLD_NAME } else { OLD_FORMAT }
}

/// What to do with a station.db that isn't opened, in the words folder list uses.
pub fn old_store_advice(db: &Path) -> String {
    if db.with_file_name(DB_FILE).exists() && !in_current_format(db) {
        // Import refuses one from before 4.0 until the script has been run on it, and the
        // script's last step renames a station.db to memory.db: here, over a folder in use.
        format!(
            "it is an older store, separate from the memory.db beside it. To use its memories, copy it somewhere else \
             with sqlite3's .backup, or together with its -wal and -shm files, run {} on the copy and bring the copy in \
             with `geniuz folder import`, then move this file, with its -wal and -shm files, out of the data directory. \
             Renaming it memory.db here would replace the memory.db beside it, a folder in use",
            crate::db::MIGRATION_SCRIPT
        )
    } else if db.with_file_name(DB_FILE).exists() {
        // A memory.db beside it holds the name it would take.
        format!("to use its memories, import it, then move it out of the data directory: geniuz folder import \"{}\"", db.display())
    } else if in_current_format(db) {
        "it needs only renaming to memory.db, with its -wal and -shm files, while nothing has it open".to_string()
    } else {
        format!("back it up and run {} on it", crate::db::MIGRATION_SCRIPT)
    }
}

/// Why an added directory that is there holds nothing Geniuz can use: it is empty.
pub const EMPTY_DIR: &str = "is there but empty, as a mount point is with nothing mounted on it";

/// Why an added directory is out of reach, as it is seen right now: gone, there but
/// empty, or there but not to be listed.
pub fn out_of_reach_why(dir: &Path) -> String {
    match std::fs::read_dir(dir).map(|mut entries| entries.next().is_none()) {
        Ok(true) => EMPTY_DIR.to_string(),
        Err(e) if dir.is_dir() => format!("can't be listed: {}", e),
        _ => "can't be reached right now".to_string(),
    }
}

/// What Geniuz knows of but can't use right now, each with the reason: added
/// directories that can't be reached, a first folder that couldn't be opened, and
/// blocked copies. A command that works on
/// every folder names these, so that leaving them out doesn't read as all.
pub fn not_usable(scan: &Scan) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (i, dir) in scan.unavailable.iter().enumerate() {
        // The data directory comes first when the first folder couldn't be opened,
        // and it is there, so it is named with its own reason, as folder list does.
        match &scan.first_folder_problem {
            Some(_) if i == 0 && dir.join(OLD_DB_FILE).is_file() && !dir.join(DB_FILE).exists() => {
                out.push((dir.join(OLD_DB_FILE).display().to_string(), old_store_why(&dir.join(OLD_DB_FILE)).to_string()));
            }
            Some(why) if i == 0 => out.push((dir.display().to_string(), why.clone())),
            _ => out.push((dir.display().to_string(), out_of_reach_why(dir))),
        }
    }
    for b in &scan.blocked {
        out.push((b.name.clone(), b.reason.clone()));
    }
    out
}

/// What a listing across every folder leaves out: what [`not_usable`] names,
/// folders older than 4.0, which are never opened, unfinished moves that wait,
/// whose folder is in no list until the move can be settled, and files that can't be
/// opened or read. A move waits when its original can't be reached, and also when the
/// original is there but the copy can't yet be shown to be final, so the reason says
/// only that it can't be settled yet.
pub fn not_searched(scan: &Scan) -> Vec<(String, String)> {
    let mut out = not_usable(scan);
    out.extend(scan.old_format.iter().map(|db| (db.display().to_string(), old_store_why(db).to_string())));
    out.extend(scan.pending_moves.iter().map(|dir| {
        (dir.display().to_string(), "is an unfinished move that can't be settled yet".to_string())
    }));
    out.extend(scan.unreadable.iter().map(|(db, why)| (db.display().to_string(), unreadable_reason(db, why))));
    out
}

/// The reason a file can't be read, without its path, which is said beside it.
/// The reasons folder list shows are whole sentences that begin with the path or
/// name it, and the error from the database can end with it too; any other reason
/// is given whole.
pub fn unreadable_reason(db: &Path, why: &str) -> String {
    let path = db.display().to_string();
    let error = |e: &str| e.strip_suffix(&format!(": {}", path)).unwrap_or(e).to_string();
    why.strip_prefix(&format!("Couldn't open {}: ", path))
        .map(|e| format!("can't be opened: {}", error(e)))
        .or_else(|| why.strip_prefix(&format!("Couldn't read {}: ", path)).map(|e| format!("can't be read: {}", error(e))))
        .or_else(|| why.strip_prefix(&format!("Couldn't look in {}: ", path)).map(|e| format!("can't be listed: {}", error(e))))
        .or_else(|| why.strip_prefix(&format!("{} ", path)).map(|rest| rest.trim_end_matches('.').to_string()))
        .unwrap_or_else(|| why.to_string())
}

/// What [`backfill_all`] did in one folder.
pub struct Backfilled {
    pub name: String,
    pub bodies: usize,
    pub gists: usize,
    pub failed: usize,
    /// The reason the first failure gave, when there was one.
    pub why: Option<String>,
}

/// What [`backfill_all`] did: the folders it changed, and the ones it could not
/// read or finish, each with the reason. A caller that says "all done" must look
/// at `skipped` first.
#[derive(Default)]
pub struct BackfillReport {
    pub done: Vec<Backfilled>,
    pub skipped: Vec<(String, String)>,
}

/// Make every missing vector in every folder, loading the model once and only if
/// some folder needs it. A folder that can't be read is reported and passed by; the
/// rest still run. Only the model failing to load ends the run, since no folder
/// after that would fare better. Folders with nothing to do are left out.
pub fn backfill_all(reg: &Registry) -> BackfillReport {
    backfill_all_with(reg, crate::embedding::create_backend_fetching)
}

/// [`backfill_all`], with the model loaded by `load`: a program's background work
/// passes [`crate::embedding::create_backend_without_download`].
pub fn backfill_all_with(
    reg: &Registry, load: fn() -> Result<Box<dyn EmbeddingBackend>, String>,
) -> BackfillReport {
    let mut loaded: Option<std::rc::Rc<dyn EmbeddingBackend>> = None;
    let no_model = std::cell::RefCell::new(None::<String>);
    let mut backend = || -> Result<std::rc::Rc<dyn EmbeddingBackend>, String> {
        if let Some(b) = &loaded { return Ok(b.clone()); }
        match load() {
            Ok(b) => {
                let b: std::rc::Rc<dyn EmbeddingBackend> = std::rc::Rc::from(b);
                loaded = Some(b.clone());
                Ok(b)
            }
            Err(e) => {
                *no_model.borrow_mut() = Some(e.clone());
                Err(e)
            }
        }
    };
    let mut report = BackfillReport::default();
    let scan = reg.scan();
    report.skipped = not_searched(&scan);
    for f in scan.folders {
        let db = match crate::db::DatabaseManager::open_existing(&f.db_path.to_string_lossy()) {
            Ok(db) => db,
            Err(e) => { report.skipped.push((f.name, e)); continue; }
        };
        match db.backfill_with_reason(&mut backend) {
            Ok((0, 0, 0, _)) => {}
            Ok((bodies, gists, failed, why)) => report.done.push(Backfilled { name: f.name, bodies, gists, failed, why }),
            Err(e) => {
                let model_failed = no_model.borrow().is_some();
                report.skipped.push((f.name, e));
                if model_failed { break; }
            }
        }
    }
    report
}
